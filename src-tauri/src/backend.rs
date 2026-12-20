//! Desktop and command-line entry points for inspecting Kiro sessions.

mod analysis;
mod commands;
mod mcp;
mod parallel;
#[cfg(unix)]
#[cfg(test)]
mod performance;
mod search;
mod sessions;

#[cfg(test)]
mod test_support;

use std::env;
use std::ffi::OsStr;
use std::io;
use std::io::Write as _;

use tauri::Manager as _;
use tauri::WindowEvent;
use tauri::async_runtime::spawn;
use tauri::async_runtime::spawn_blocking;
use tauri::image::Image;
use tauri::menu::Menu;
use tauri::menu::MenuItem;
use tauri::tray::MouseButton;
use tauri::tray::TrayIconBuilder;
use tauri::tray::TrayIconEvent;

use crate::Invocation;

impl Invocation<'_> {
  /// Write only the requested payload to stdout. The launcher reports errors separately.
  pub(super) fn execute(self) -> Result<(), String> {
    let period = |window: &str| analysis::Window::parse(window).unwrap_or(analysis::Window::Week);
    let response = match self {
      Self::Server => return mcp::serve(io::stdin().lock(), io::stdout().lock()).map_err(|error| error.to_string()),
      Self::Desktop => return desktop().map_err(|error| format!("error while building tauri application: {error}")),
      Self::Stats(window) => {
        let summary = analysis::compute_overview(&sessions::paths::resolve(), period(window));
        serde_json::to_string_pretty(&summary).map_err(|error| format!("could not serialize statistics: {error}"))?
      }
      Self::Analyze {
        window,
        cli_path,
      } => {
        analysis::orchestrator::run(period(window), None, cli_path)
          .map_err(|error| format!("analysis failed: {error}"))?
          .html_path
      }
    };
    writeln!(io::stdout().lock(), "{response}").map_err(|error| format!("could not write output: {error}"))
  }
}

/// Keep the window recoverable on Linux desktops without a WSL tray.
#[allow(
  clippy::single_call_fn,
  reason = "This platform decision controls both tray installation and close handling."
)]
fn should_use_tray(os: &str, wsl_distro_name: Option<&OsStr>) -> bool {
  // WSLg can display the window without providing a tray icon to restore it.
  os != "linux" || wsl_distro_name.is_none()
}

/// Desktop requests that can arrive even while the main window is hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayAction {
  /// Restore and focus the window regardless of its current visibility.
  Show,
  /// A left click hides a visible window and restores a hidden one.
  Toggle,
  /// Exit even if the main window is unavailable.
  Quit,
}

impl<'a> TryFrom<&'a str> for TrayAction {
  type Error = &'a str;

  fn try_from(id: &'a str) -> Result<Self, Self::Error> {
    match id {
      "show" => Ok(Self::Show),
      "quit" => Ok(Self::Quit),
      _ => Err(id),
    }
  }
}

impl TrayAction {
  /// Only a toggle requests a visibility check from the desktop.
  fn should_hide(self, visible: impl FnOnce() -> bool) -> bool {
    self == Self::Toggle && visible()
  }

  /// Apply the selected action to the running app.
  fn apply(self, app: &tauri::AppHandle) {
    match self {
      Self::Quit => app.exit(0),
      Self::Show | Self::Toggle => {
        let Some(window) = app.get_webview_window("main") else { return };
        let result = if self.should_hide(|| window.is_visible().unwrap_or(false)) {
          window.hide()
        } else {
          window.show().and_then(|()| window.set_focus())
        };
        if let Err(error) = result {
          log::warn!("Could not update the main window: {error}");
        }
      }
    }
  }
}

/// Register the menu and icon with the desktop app.
#[allow(
  clippy::single_call_fn,
  reason = "Tray setup owns the menu, icon, and callbacks for supported desktops."
)]
fn install_tray(app: &tauri::App) -> tauri::Result<()> {
  let show_item = MenuItem::with_id(app, "show", "Show Window", true, None::<&str>)?;
  let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
  let tray_menu = Menu::with_items(app, &[&show_item, &quit_item])?;

  TrayIconBuilder::new()
    .icon_templated(Image::from_bytes(include_bytes!("../icons/tray.png"))?)
    .tooltip("Kiro Sessions Inspector")
    .menu(&tray_menu)
    .show_menu_on_left_click(false)
    .on_menu_event(|handle, event| {
      if let Ok(action) = TrayAction::try_from(event.id.as_ref()) {
        action.apply(handle);
      }
    })
    .on_tray_icon_event(|tray, event| {
      if let TrayIconEvent::Click {
        button: MouseButton::Left,
        ..
      } = event
      {
        TrayAction::Toggle.apply(tray.app_handle());
      }
    })
    .build(app)
    .map(drop)
}

/// Warm the session cache and search index off the UI thread.
#[allow(
  clippy::single_call_fn,
  reason = "The startup worker handles both indexing errors and worker failures."
)]
async fn warm_index(app: tauri::AppHandle) {
  let result = spawn_blocking(move || search::indexer::refresh_desktop(&app, false, false)).await;
  match result {
    Ok(Ok(_)) => {}
    Ok(Err(error)) => log::warn!("Startup search indexing failed: {error}"),
    Err(error) => log::warn!("Session indexing task failed: {error}"),
  }
}

/// Start the desktop application and its session index.
#[allow(
  clippy::single_call_fn,
  reason = "Desktop initialization owns the Tauri runtime and must stay separate from headless commands."
)]
fn desktop() -> tauri::Result<()> {
  let use_tray = should_use_tray(env::consts::OS, env::var_os("WSL_DISTRO_NAME").as_deref());
  #[expect(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "Tauri reports a panic in its generated context worker with eprintln! and process::exit(101)."
  )]
  let context = tauri::generate_context!();
  let builder = tauri::Builder::default()
    .plugin(tauri_plugin_process::init())
    .plugin(tauri_plugin_updater::Builder::new().build())
    .setup(move |app| {
      if cfg!(debug_assertions) {
        app
          .handle()
          .plugin(tauri_plugin_log::Builder::default().level(log::LevelFilter::Info).build())?;
      }

      if use_tray {
        install_tray(app)?;
      }

      drop(spawn(warm_index(app.handle().clone())));

      Ok(())
    })
    .on_window_event(move |window, event| {
      if use_tray
        && let WindowEvent::CloseRequested {
          ref api, ..
        } = *event
      {
        match window.hide() {
          Ok(()) => api.prevent_close(),
          Err(error) => log::warn!("Could not hide the window: {error}"),
        }
      }
    })
    .invoke_handler(tauri::generate_handler![
      commands::list_workspaces,
      commands::inspect_changes,
      commands::window_action,
      commands::get_session_detail,
      commands::get_subagent_session,
      commands::get_dashboard,
      commands::get_unified_dashboard,
      commands::get_workspace_dashboard,
      commands::run_analysis,
      analysis::store::list_analyses,
      analysis::store::open_analysis,
      analysis::store::delete_analysis,
      commands::search_sessions,
      commands::search_tools,
      commands::reindex_sessions,
      commands::search_index_stats,
      commands::archived_sessions,
    ]);
  let app = builder.build(context)?;

  app.run(|_app_handle, _event| {
    // Restore the hidden window when the user clicks the Dock icon on macOS.
    #[cfg(target_os = "macos")]
    if let tauri::RunEvent::Reopen {
      ..
    } = _event
    {
      TrayAction::Show.apply(_app_handle);
    }
  });
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;

  #[test]
  fn only_a_left_click_can_hide_a_visible_window() -> TestResult {
    let show = TrayAction::try_from("show")?;
    equal(show, TrayAction::Show)?;
    equal(show.should_hide(|| true), false)?;
    equal(TrayAction::Toggle.should_hide(|| true), true)?;
    equal(TrayAction::Toggle.should_hide(|| false), false)?;
    equal(TrayAction::try_from("quit"), Ok(TrayAction::Quit))?;
    equal(TrayAction::try_from("unrelated"), Err("unrelated"))
  }

  #[test]
  fn wsl_disables_the_tray() -> TestResult {
    equal(should_use_tray("linux", Some(OsStr::new("Ubuntu"))), false)
  }

  #[test]
  fn native_linux_keeps_the_tray() -> TestResult {
    equal(should_use_tray("linux", None), true)
  }

  #[test]
  fn other_platforms_ignore_the_wsl_environment_variable() -> TestResult {
    for os in ["windows", "macos"] {
      equal(should_use_tray(os, Some(OsStr::new("Ubuntu"))), true)?;
    }
    Ok(())
  }
}

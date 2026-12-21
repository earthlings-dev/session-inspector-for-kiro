//! Run the Kiro analyst with the session MCP tools and store its HTML report.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::process;
use std::process::Command;

use serde_json::json;

use crate::backend::analysis;
use crate::backend::analysis::Selection;
use crate::backend::analysis::Window;
use crate::backend::analysis::store;
use crate::backend::mcp::REPORT_DIR_ENV;
use crate::backend::mcp::SELECTION_ENV;
use crate::backend::sessions::paths;

/// Name used for the workspace agent file and CLI selection.
const AGENT_NAME: &str = "kiro-session-analyst";
/// Suggested base name for the HTML file.
const REPORT_NAME: &str = "report";
/// Instructions shared by every voice and time window.
const PROMPT: &str = include_str!("analyst-prompt.md");

/// Resolve the CLI executable and its helper search path together for desktop launches.
#[allow(
  clippy::single_call_fn,
  reason = "Desktop launches need a search path for both the chosen CLI and its child processes."
)]
fn cli_paths(override_path: Option<&str>) -> Result<(PathBuf, OsString), String> {
  let local = dirs::home_dir().unwrap_or_default().join(".local/bin");
  let candidate = local.join("kiro-cli");
  let executable = override_path.map(str::trim).filter(|path| !path.is_empty()).map_or_else(
    || {
      if candidate.exists() {
        candidate
      } else {
        PathBuf::from("kiro-cli")
      }
    },
    PathBuf::from,
  );
  let mut directories = vec![local];
  #[cfg(unix)]
  directories.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"].map(PathBuf::from));
  if let Some(existing) = env::var_os("PATH") {
    for directory in env::split_paths(&existing) {
      if !directory.as_os_str().is_empty() && !directories.contains(&directory) {
        directories.push(directory);
      }
    }
  }
  let search_path = env::join_paths(directories).map_err(|error| format!("invalid CLI search path: {error}"))?;
  Ok((executable, search_path))
}

/// Register the session tools and pass the output directory directly to the MCP server.
#[allow(
  clippy::single_call_fn,
  reason = "The agent file defines which tools and report directory the subprocess can use."
)]
fn write_agent(work_dir: &Path, report_dir: &Path, voice: Option<&str>, selection: Option<&Selection>) -> Result<(), String> {
  let exe = env::current_exe().map_err(|error| format!("cannot resolve current exe: {error}"))?;
  let agents_dir = work_dir.join(".kiro/agents");
  fs::create_dir_all(&agents_dir).map_err(|error| error.to_string())?;

  let tone = match voice.map(str::to_lowercase).as_deref() {
    Some("blunt") => "blunt and critical; no praise, no hedging.",
    Some("neutral") => "neutral and analytical; just the facts.",
    _ => "direct, specific, second-person (\"you\"); encouraging but honest about failures.",
  };
  let mut config = json!({
      "name": AGENT_NAME,
      "description": "Read-only analyst over local Kiro session stats.",
      "prompt": PROMPT.replace("{{VOICE}}", tone),
      "mcpServers": {
          "sessions": {
              "command": exe.to_string_lossy(),
              "args": ["mcp-server"],
              "env": {
                  REPORT_DIR_ENV: report_dir.to_string_lossy()
              },
              "timeout": 120_000,
              "disabled": false
          }
      },
      "tools": ["@sessions", "thinking"],
      "allowedTools": ["@sessions", "thinking"],
      "toolAliases": {},
      "resources": [],
      "hooks": {},
      "toolsSettings": {},
      "useLegacyMcpJson": false
  });

  if let Some(scope) = selection {
    let file = work_dir.join("selection.json");
    fs::write(&file, serde_json::to_vec(scope).map_err(|error| error.to_string())?).map_err(|error| error.to_string())?;
    let env = config
      .pointer_mut("/mcpServers/sessions/env")
      .and_then(serde_json::Value::as_object_mut)
      .ok_or("Missing analyst environment")?;
    env.extend([(SELECTION_ENV.into(), json!(file))]);
  }
  let path = agents_dir.join(format!("{AGENT_NAME}.json"));
  fs::write(&path, serde_json::to_string_pretty(&config).map_err(|error| error.to_string())?).map_err(|error| error.to_string())?;
  Ok(())
}

/// Select the newest HTML report even if the analyst changed the file name.
#[allow(
  clippy::single_call_fn,
  reason = "Report discovery selects the newest HTML file regardless of the proposed name."
)]
fn read_first_html(report_dir: &Path) -> Option<String> {
  let path = fs::read_dir(report_dir)
    .ok()?
    .flatten()
    .map(|entry| entry.path())
    .filter(|location| location.extension().and_then(|extension| extension.to_str()) == Some("html"))
    .max_by_key(|location| fs::metadata(location).and_then(|metadata| metadata.modified()).ok())?;
  fs::read_to_string(&path).ok()
}

/// Run the analyst and persist the resulting HTML report.
pub(in crate::backend) fn run(window: Window, voice: Option<&str>, cli_path: Option<&str>) -> Result<store::AnalysisRecord, String> {
  let paths = paths::resolve();

  let overview = analysis::compute_overview(&paths, window);
  let seed = serde_json::to_string_pretty(&overview).map_err(|error| error.to_string())?;
  launch(window.as_str(), voice, cli_path, &seed, None)
}

/// Run a desktop report only after its scope has been checked.
#[allow(
  clippy::single_call_fn,
  reason = "The desktop validates its selected sessions before starting the analyst."
)]
pub(in crate::backend) fn selected(
  scope: &Selection,
  voice: Option<&str>,
  cli_path: Option<&str>,
) -> Result<store::AnalysisRecord, String> {
  if scope.sessions.is_empty() || scope.to <= scope.from {
    return Err("Choose at least one on-disk session in a valid interval".into());
  }
  let seed = serde_json::to_string(&scope.overview(&paths::resolve())).map_err(|error| error.to_string())?;
  launch(&scope.label, voice, cli_path, &seed, Some(scope))
}

/// Give each invocation its own configuration, selection, and output directory.
fn launch(
  window: &str,
  voice: Option<&str>,
  cli_path: Option<&str>,
  seed: &str,
  selection: Option<&Selection>,
) -> Result<store::AnalysisRecord, String> {
  let (executable, search_path) = cli_paths(cli_path)?;
  let work_dir = env::temp_dir().join(format!("kiro-analyst-{}-{}", process::id(), chrono::Utc::now().timestamp_micros()));
  // The MCP server gets a separate output directory for this run.
  let report_dir = work_dir.join("report-out");
  fs::create_dir_all(&report_dir).map_err(|error| error.to_string())?;

  write_agent(&work_dir, &report_dir, voice, selection)?;

  let period = if selection.is_some() {
    format!("the selected interval ({window})")
  } else {
    format!("the last {window}")
  };
  let message = format!(
    "Analyze my Kiro usage for {period}.\n\nHere is the seed get_overview payload for this window (call the tools to dig \
     deeper):\n\n```json\n{seed}\n```\n\nWrite the complete HTML report using the write_report tool with name=\"{REPORT_NAME}\" (call it \
     repeatedly with that same name to append chunks for a large document).\n\nAfter the file is fully written, reply with just `done`.",
  );

  // The agent configuration limits automatic approval to the session tools and thinking.
  let result = Command::new(&executable)
    .env("PATH", search_path)
    .current_dir(&work_dir)
    .arg("chat")
    .arg("--no-interactive")
    .arg("--agent")
    .arg(AGENT_NAME)
    .arg("--trust-all-tools")
    .arg(&message)
    .output();

  // Read the output before removing the working directory.
  let file_html = read_first_html(&report_dir);
  if let Err(error) = fs::remove_dir_all(&work_dir) {
    log::warn!("Could not remove the analysis working directory: {error}");
  }

  let output = result.map_err(|error| format!("failed to spawn kiro-cli (\"{}\"): {error}", executable.display()))?;
  let stdout = String::from_utf8_lossy(&output.stdout);

  // Prefer the file Kiro wrote when it's a complete document; this is the
  // normal, truncation-proof path.
  let complete = file_html
    .as_deref()
    .filter(|document| document.to_ascii_lowercase().contains("</html>"));
  if let Some(html) = complete {
    return store::save(window, voice.unwrap_or("default"), html);
  }

  if !output.status.success() {
    let stderr = String::from_utf8_lossy(&output.stderr);
    // Surface both streams: kiro-cli prints the real failure to stderr, but
    // partial/interleaved report content lands on stdout. Also note the
    // resolved binary path, since a misconfigured custom path is a common
    // cause of a spawn/exec failure here.
    let tail = |stream: &str| {
      let trimmed = stream.trim();
      if let Some((start, _)) = trimmed.char_indices().rev().nth(1200) {
        format!("\u{2026}{}", trimmed.get(start..).unwrap_or(trimmed))
      } else {
        trimmed.to_owned()
      }
    };
    return Err(format!(
      "kiro-cli exited with {}.\nstderr: {}\nstdout: {}",
      output.status,
      tail(&stderr),
      tail(&stdout)
    ));
  }

  // Fallback: the model printed HTML to the chat instead of writing the file.
  // store::save extracts the document (or wraps raw text) as needed.
  store::save(window, voice.unwrap_or("default"), &stdout)
}

#[cfg(test)]
mod tests {
  use std::time::Duration;
  use std::time::UNIX_EPOCH;

  use serde_json::Value;

  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  use crate::backend::test_support::session_paths;

  #[test]
  fn agent_configuration_selects_the_voice_and_confines_report_writes() -> TestResult {
    let paths = session_paths();
    let work = &paths.global_storage;
    let directory = work.join("output");
    for (voice, expected) in [
      (Some("BLUNT"), "blunt and critical"),
      (Some("neutral"), "neutral and analytical"),
      (None, "encouraging but honest"),
    ] {
      write_agent(work, &directory, voice, None)?;
      let config: Value = serde_json::from_slice(&fs::read(work.join(".kiro/agents/kiro-session-analyst.json"))?)?;
      let prompt = config.get("prompt").and_then(Value::as_str).ok_or("missing analyst prompt")?;
      equal((voice, prompt.contains(expected)), (voice, true))?;
      equal(prompt.contains("{{VOICE}}"), false)?;
      equal(config.pointer("/mcpServers/sessions/args"), Some(&json!(["mcp-server"])))?;
      equal(
        config.pointer("/mcpServers/sessions/env/KIRO_INSPECTOR_REPORT_DIR"),
        Some(&json!(directory)),
      )?;
      equal(config.get("allowedTools"), Some(&json!(["@sessions", "thinking"])))?;
    }
    Ok(())
  }

  #[test]
  fn discovery_chooses_the_newest_html_file_and_ignores_other_extensions() -> TestResult {
    let paths = session_paths();
    let directory = &paths.global_storage;
    fs::create_dir_all(directory)?;
    for (name, seconds) in [("new.html", 20), ("old.html", 10), ("notes.txt", 30)] {
      let file = directory.join(name);
      fs::write(&file, name)?;
      let modified = UNIX_EPOCH
        .checked_add(Duration::from_secs(seconds))
        .ok_or("invalid file time")?;
      fs::File::options().write(true).open(file)?.set_modified(modified)?;
    }
    equal(read_first_html(directory).as_deref(), Some("new.html"))
  }

  /// Keep the default CLI path present but nonexecutable if the explicit override is lost.
  #[cfg(unix)]
  fn reserve_local_cli(root: &Path) -> TestResult {
    let local = root.join(".local/bin");
    fs::create_dir_all(&local)?;
    fs::write(local.join("kiro-cli"), [])?;
    Ok(())
  }

  #[cfg(unix)]
  #[test]
  fn cli_resolution_preserves_unique_nonempty_directories_and_explicit_overrides() -> TestResult {
    use crate::backend::test_support::in_test_home;

    in_test_home(|root| {
      reserve_local_cli(root)?;
      let (default, search) = cli_paths(Some(" "))?;
      equal(default, root.join(".local/bin/kiro-cli"))?;
      let directories: Vec<_> = env::split_paths(&search).collect();
      equal(directories.first(), Some(&root.join(".local/bin")))?;
      equal(directories.iter().any(|entry| entry.as_os_str().is_empty()), false)?;
      let inherited = root.join("bin");
      equal(directories.iter().filter(|entry| **entry == inherited).count(), 1)?;
      equal(cli_paths(Some("  /custom/cli  "))?.0, Path::new("/custom/cli"))
    })
  }

  #[cfg(unix)]
  #[test]
  fn selected_reports_require_sessions_and_a_nonempty_interval_before_launch() -> TestResult {
    use std::collections::BTreeMap;

    use tauri::async_runtime::block_on;

    use crate::backend::test_support::in_test_home;
    use crate::backend::test_support::write_ide;

    in_test_home(|root| {
      reserve_local_cli(root)?;
      write_ide(&paths::resolve(), "project", 10, &json!({"sessionId":"chosen"}))?;
      let mut scope = Selection {
        hidden_results: Vec::new(),
        from:           10,
        to:             11,
        label:          "Selected day".into(),
        sessions:       BTreeMap::new(),
      };
      let run_report = |chosen: &Selection| selected(chosen, None, Some("/bin/echo"));
      let rejection = Some("Choose at least one on-disk session in a valid interval");
      equal(run_report(&scope).err().as_deref(), rejection)?;
      scope.sessions.extend([("chosen".into(), "ide:project".into())]);
      for end in [10, 9] {
        scope.to = end;
        equal(run_report(&scope).err().as_deref(), rejection)?;
      }
      equal(block_on(store::list_analyses())?.is_empty(), true)?;
      scope.to = 11;
      equal(run_report(&scope)?.window, scope.label)
    })
  }

  #[cfg(unix)]
  #[test]
  fn unsuccessful_exit_does_not_publish_a_report_from_stdout() -> TestResult {
    use tauri::async_runtime::block_on;

    use crate::backend::test_support::in_test_home;

    in_test_home(|root| {
      reserve_local_cli(root)?;
      let failure = run(Window::Day, None, Some("/usr/bin/false"))
        .err()
        .ok_or("accepted a failed analysis")?;
      equal(failure.starts_with("kiro-cli exited with "), true)?;
      equal(block_on(store::list_analyses())?.is_empty(), true)?;
      let saved = run(Window::Month, Some("neutral"), Some("/bin/echo"))?;
      equal(saved.window, "month")?;
      equal(saved.voice, "neutral")?;
      equal(
        fs::read_to_string(saved.html_path)?.contains("Analyze my Kiro usage for the last month."),
        true,
      )?;
      equal(block_on(store::list_analyses())?.len(), 1)
    })
  }
}

//! Dispatch headless commands before starting the desktop runtime.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::env;
use std::process::ExitCode;

/// The first positional window can be overridden by an explicit option.
#[derive(Debug, Default, PartialEq, Eq)]
struct AnalysisArgs {
  /// Requested period, if the caller supplied one.
  window:   Option<String>,
  /// Path to the Kiro executable selected for this run.
  cli_path: Option<String>,
}

impl FromIterator<String> for AnalysisArgs {
  fn from_iter<T: IntoIterator<Item = String>>(arguments: T) -> Self {
    let mut options = Self::default();
    let mut rest = arguments.into_iter().peekable();
    while let Some(arg) = rest.next() {
      match arg.as_str() {
        "--window" if rest.peek().is_some() => options.window = rest.next(),
        "--kiro-cli-path" if rest.peek().is_some() => options.cli_path = rest.next(),
        _ if options.window.is_none() => options.window = Some(arg),
        _ => {}
      }
    }
    options
  }
}

/// Share one executable between the MCP server, analysis commands, and desktop app.
fn main() -> ExitCode {
  let mut args = env::args().skip(1);
  match args.next().as_deref() {
    Some("mcp-server") => {
      app_lib::run_mcp_server();
      ExitCode::SUCCESS
    }
    Some("stats") => {
      let first = args.next();
      let window = if first.as_deref() == Some("--window") {
        args.next()
      } else {
        first
      };
      app_lib::print_stats(window.as_deref().unwrap_or("week"))
    }
    Some("analyze") => {
      let options: AnalysisArgs = args.collect();
      app_lib::run_analysis_cli(options.window.as_deref().unwrap_or("week"), options.cli_path.as_deref())
    }
    _ => app_lib::run(),
  }
}

#[cfg(test)]
mod tests {
  use super::AnalysisArgs;

  #[test]
  fn analyze_preserves_complete_options_and_uses_only_the_first_positional_window() -> Result<(), String> {
    for (arguments, window, path) in [
      ([].as_slice(), None, None),
      (&["day", "month"], Some("day"), None),
      (&["day", "--window", "month", "--window"], Some("month"), None),
      (&["--kiro-cli-path", "my cli", "7d", "--kiro-cli-path"], Some("7d"), Some("my cli")),
      (&["--window", "1d", "--kiro-cli-path", "kiro"], Some("1d"), Some("kiro")),
    ] {
      let options: AnalysisArgs = arguments.iter().copied().map(str::to_owned).collect();
      let expected = AnalysisArgs {
        window:   window.map(str::to_owned),
        cli_path: path.map(str::to_owned),
      };
      if options != expected {
        return Err(format!("{arguments:?} produced {options:?}, expected {expected:?}"));
      }
    }
    Ok(())
  }
}

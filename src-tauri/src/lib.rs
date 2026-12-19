//! Desktop and command-line entry points for inspecting Kiro sessions.

mod backend;

use std::io;
use std::io::Write as _;
use std::process::ExitCode;
use std::process::Termination;

/// Select one mode before initializing the desktop runtime.
enum Invocation<'a> {
  /// Exchange MCP requests over standard I/O.
  Server,
  /// Print a summary for the requested time window.
  Stats(&'a str),
  /// Generate an HTML report with an optional executable override.
  Analyze {
    /// Rolling time window.
    window:   &'a str,
    /// User-selected Kiro executable.
    cli_path: Option<&'a str>,
  },
  /// Start the interactive session viewer.
  Desktop,
}

impl Termination for Invocation<'_> {
  fn report(self) -> ExitCode {
    match self.execute() {
      Ok(()) => ExitCode::SUCCESS,
      Err(message) => {
        if let Err(error) = writeln!(io::stderr().lock(), "{message}") {
          log::warn!("Could not report the failure: {error}");
        }
        ExitCode::FAILURE
      }
    }
  }
}

/// Run the stdio MCP server that `kiro-cli` starts.
pub fn run_mcp_server() {
  if let Err(error) = Invocation::Server.execute() {
    log::warn!("MCP server failed: {error}");
  }
}

/// Print the overview JSON for a time window.
pub fn print_stats(window: &str) -> ExitCode {
  Invocation::Stats(window).report()
}

/// Run `kiro-cli`, save the HTML report, and print its path.
pub fn run_analysis_cli(window: &str, cli_path: Option<&str>) -> ExitCode {
  Invocation::Analyze {
    window,
    cli_path,
  }
  .report()
}

/// Start the desktop application and its session index.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() -> ExitCode {
  Invocation::Desktop.report()
}

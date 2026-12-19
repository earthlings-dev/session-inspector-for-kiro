//! Locate Kiro's platform-specific storage and session directories.

use std::path::PathBuf;

/// Root directories shared by the session readers and the indexer.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(in crate::backend) struct Paths {
  /// Kiro's IDE extension storage.
  pub global_storage:      PathBuf,
  /// IDE workspaces grouped by encoded path.
  pub sessions_dir:        PathBuf,
  /// Legacy CLI session files.
  pub cli_sessions_dir:    PathBuf,
  /// Unified workspace directories, including workflow state.
  pub cli_v3_sessions_dir: PathBuf,
}

/// Resolve paths without creating directories on disk.
pub(in crate::backend) fn resolve() -> Paths {
  #[cfg(target_os = "macos")]
  let config = dirs::home_dir().unwrap_or_default().join("Library/Application Support");
  #[cfg(not(target_os = "macos"))]
  let config = dirs::config_dir().unwrap_or_default();
  let global_storage = config.join("Kiro/User/globalStorage/kiro.kiroagent");
  let sessions_dir = global_storage.join("workspace-sessions");
  let cli_v3_sessions_dir = dirs::home_dir().unwrap_or_default().join(".kiro/sessions");
  let cli_sessions_dir = cli_v3_sessions_dir.join("cli");
  Paths {
    global_storage,
    sessions_dir,
    cli_sessions_dir,
    cli_v3_sessions_dir,
  }
}

//! Fallible comparisons for the session, search, and desktop tests.

use std::env;
use std::error::Error;
use std::fmt::Debug;
use std::fs;
use std::io::ErrorKind;
use std::ops::Deref;
use std::panic::Location;
use std::path::Path;
use std::path::PathBuf;
use std::process;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use chrono::Utc;
use serde_json::Value;
use serde_json::json;

use crate::backend::sessions::paths::Paths;

/// Own the temporary session tree until the last assertion finishes.
pub(super) struct SessionFiles {
  /// Common parent of the IDE and CLI trees.
  root:  PathBuf,
  /// Locations used by the production readers.
  paths: Paths,
}

impl Deref for SessionFiles {
  type Target = Paths;

  fn deref(&self) -> &Self::Target {
    &self.paths
  }
}

impl Drop for SessionFiles {
  fn drop(&mut self) {
    if let Err(error) = fs::remove_dir_all(&self.root)
      && error.kind() != ErrorKind::NotFound
    {
      log::warn!("Could not remove the session fixture: {error}");
    }
  }
}

/// Give each reader test its own storage and session directories.
pub(super) fn session_paths() -> SessionFiles {
  let root = temporary_path("sessions");
  SessionFiles {
    paths: Paths {
      global_storage:      root.join("gs"),
      sessions_dir:        root.join("gs/ws"),
      cli_sessions_dir:    root.join("v3/cli"),
      cli_v3_sessions_dir: root.join("v3"),
    },
    root,
  }
}

/// Assign distinct fixtures to tests running in the same process.
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// Keep a separate fixture path for every test process and invocation.
pub(super) fn temporary_path(suite: &str) -> PathBuf {
  let serial = NEXT_ID.fetch_add(1, Ordering::Relaxed);
  env::temp_dir().join(format!(
    "kiro-{suite}-test-{}-{}-{serial}",
    process::id(),
    Utc::now().timestamp_subsec_nanos()
  ))
}

/// Run the same test in a child so directory discovery and SQLite use only its files.
#[cfg(unix)]
pub(super) fn in_test_home(run: impl FnOnce(&Path) -> TestResult) -> TestResult {
  use std::process::Command;
  use std::thread;

  const CHILD_HOME: &str = "INSPECTOR_TEST_HOME";
  const COMPLETED: &str = "completed";
  if let Some(home) = env::var_os(CHILD_HOME) {
    let root = PathBuf::from(home);
    equal(dirs::home_dir().as_deref(), Some(root.as_path()))?;
    for directory in [dirs::data_dir(), dirs::config_dir(), Some(env::temp_dir())] {
      equal(directory.ok_or("missing application directory")?.starts_with(&root), true)?;
    }
    run(&root)?;
    fs::write(root.join(COMPLETED), [])?;
    return Ok(());
  }

  let current = thread::current();
  let name = current.name().ok_or("missing test name")?;
  let root = temporary_path("home");
  fs::create_dir_all(&root)?;
  let bin = root.join("bin");
  let path = env::join_paths([bin.as_path(), Path::new(""), bin.as_path()])?;
  let output = Command::new(env::current_exe()?)
    .args(["--exact", name, "--nocapture"])
    .current_dir(&root)
    .env(CHILD_HOME, &root)
    .env("HOME", &root)
    .env("XDG_CONFIG_HOME", &root)
    .env("XDG_DATA_HOME", &root)
    .env("TMPDIR", &root)
    .env("PATH", path)
    .output();
  let completed = root.join(COMPLETED).is_file();
  fs::remove_dir_all(root)?;
  let result = output?;
  if env::var_os("KIRO_BENCH_SESSIONS").is_some() {
    use std::io;
    use std::io::Write as _;
    io::stderr().write_all(&result.stderr)?;
  }
  if !result.status.success() || !completed {
    return Err(
      format!(
        "child test {name} exited with {}\n{}{}",
        result.status,
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
      )
      .into(),
    );
  }
  Ok(())
}

/// Store each event in a complete JSONL record so search and transcript readers share the input.
pub(super) fn write_trace(file: &Path, events: &[Value]) -> TestResult {
  use std::io::Write as _;

  let mut output = fs::File::create(file)?;
  for payload in events {
    writeln!(output, "{}", json!({"payload":payload}))?;
  }
  Ok(())
}

/// Write a unified header and its event stream under a workspace.
pub(super) fn write_unified(directory: &Path, header: &Value, events: &[Value]) -> TestResult {
  fs::create_dir_all(directory)?;
  fs::write(directory.join("session.json"), serde_json::to_vec(header)?)?;
  write_trace(&directory.join("messages.jsonl"), events)
}

/// Store a single IDE session together with its sidebar entry.
pub(super) fn write_ide(paths: &Paths, workspace: &str, created: i64, body: &Value) -> TestResult {
  let directory = paths.sessions_dir.join(workspace);
  fs::create_dir_all(&directory)?;
  let id = body.get("sessionId").and_then(Value::as_str).ok_or("missing session id")?;
  let headers = json!([{"sessionId":id,"dateCreated":created,"title":body.get("title")}]);
  fs::write(directory.join("sessions.json"), serde_json::to_vec(&headers)?)?;
  let file = directory.join(format!("{id}.json"));
  fs::write(&file, serde_json::to_vec(body)?)?;
  Ok(())
}

/// Keep the underlying I/O, parser, or comparison failure in the test report.
pub(super) type TestResult<Output = ()> = Result<Output, Box<dyn Error>>;

/// Report the caller and both operands when a comparison fails.
#[track_caller]
pub(super) fn equal<Actual, Expected>(actual: Actual, expected: Expected) -> TestResult
where
  Actual: PartialEq<Expected> + Debug,
  Expected: Debug,
{
  match (actual, expected) {
    (observed, wanted) if observed == wanted => Ok(()),
    (observed, wanted) => Err(format!("{} expected {wanted:?}, got {observed:?}", Location::caller()).into()),
  }
}

//! Poll file metadata and send only changed session measurements to the desktop.

use std::collections::HashMap;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::io::ErrorKind;
use std::path::Path;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::SystemTime;

use parking_lot::Mutex;
use serde::Serialize;

use super::catalog;
use super::catalog::Catalog;
use super::cli::get_cli_session;
use super::ide::get_ide_session;
use super::insights::Facts;
use super::paths::Paths;
use super::types::SessionDetail;
use super::types::Source;
use super::types::Workspace;
use super::util::is_safe_path_component;
use super::util::sha256_hex_prefix;
use crate::backend::parallel;

/// File names stay local to the watcher.
type Inventory = HashMap<PathBuf, (SystemTime, u64)>;

/// Only the caller holding the last published revision can consume a delta.
#[derive(Default)]
pub(in crate::backend) struct Watch {
  /// Last set of modification times and sizes.
  files:    Inventory,
  /// Revision delivered to the client.
  revision: u64,
}

/// Serialize refreshes so a focus event cannot overtake a poll.
pub(in crate::backend) static WATCH: LazyLock<Mutex<Watch>> = LazyLock::new(|| Mutex::new(Watch::default()));

/// A session without raw messages or tool arguments.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::backend) struct Measurement {
  /// Workspace that opens the session.
  workspace_id: String,
  /// Source ID within the workspace.
  id:           String,
  /// Selected model.
  model:        String,
  /// Event measurements.
  facts:        Facts,
  /// Elapsed or recorded active duration.
  duration_ms:  Option<i64>,
}

/// One complete header listing and its changed usage rows.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::backend) struct Revision {
  /// New revision for the next poll.
  #[serde(rename = "revision")]
  pub sequence:   u64,
  /// Replace the entire local measurement map.
  pub full:       bool,
  /// Grouped headers including workflow-only projects.
  pub workspaces: Vec<Workspace>,
  /// Changed usage records.
  pub changes:    Vec<Measurement>,
  /// Files without a readable header.
  pub invalid:    usize,
}

/// A session directory can disappear between listing it and reading its entries.
fn present<T>(result: io::Result<T>) -> Result<Option<T>, String> {
  match result {
    Ok(entry) => Ok(Some(entry)),
    Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
    Err(error) => Err(format!("Cannot inspect session files ({})", error.kind())),
  }
}

/// Bound the walk to the session layouts and skip symbolic links.
fn collect(root: &Path, depth: u8, files: &mut Inventory) -> Result<(), String> {
  let Some(entries) = present(fs::read_dir(root))? else {
    return Ok(());
  };
  for found in entries {
    let Some(entry) = present(found)? else { continue };
    let Some(metadata) = present(entry.metadata())? else { continue };
    if metadata.is_file() {
      files.extend([(
        entry.path(),
        (metadata.modified().map_err(|error| error.to_string())?, metadata.len()),
      )]);
    }
    if metadata.is_dir() && depth > 0 {
      collect(&entry.path(), depth.saturating_sub(1), files)?;
    }
  }
  Ok(())
}

/// Resolve a transcript using the selected workspace instead of a display alias.
pub(in crate::backend) fn detail(paths: &Paths, snapshot: &Catalog, workspace: &str, id: &str) -> Result<SessionDetail, String> {
  if let Some(directory) = workspace.strip_prefix("ide:") {
    let mut session = get_ide_session(paths, directory, id)?;
    if session.facts.created == 0 {
      session.facts.created = snapshot
        .ide
        .iter()
        .find(|ws| ws.id == workspace)
        .and_then(|ws| ws.sessions.iter().find(|header| header.id == id))
        .map_or(0, |summary| summary.date);
    }
    Ok(session)
  } else {
    let header = snapshot.find(id).ok_or("Session no longer present")?;
    if catalog::workspace_key(Source::for_cli_version(header.version), &header.cwd) != workspace {
      return Err("Session is outside the selected workspace".into());
    }
    get_cli_session(paths, snapshot, id)
  }
}

/// Recompute each changed source once. A transient read failure never publishes invented
/// measurements.
#[allow(
  clippy::single_call_fn,
  reason = "One worker reduces each changed session to its display measurements."
)]
fn measure(paths: &Paths, snapshot: &Catalog, ws: &Workspace, id: &str) -> Measurement {
  let mut result = Measurement {
    workspace_id: ws.id.clone(),
    id:           id.into(),
    model:        String::new(),
    facts:        Facts::default(),
    duration_ms:  None,
  };
  match detail(paths, snapshot, &ws.id, id) {
    Ok(session) => {
      result.model = session.model;
      result.duration_ms = session.duration_ms;
      result.facts = session.facts;
    }
    Err(_error) => result.facts.unreadable = 1,
  }
  result
}

/// Find changes to session files, IDE executions, workflows, and child traces.
#[allow(
  clippy::single_call_fn,
  reason = "Track changed files and their owning directories in one pass."
)]
fn dirty_paths(previous: &Inventory, files: &Inventory) -> HashSet<PathBuf> {
  let mut changed = HashSet::new();
  for path in files.keys().chain(previous.keys()) {
    if previous.get(path) != files.get(path) {
      changed.extend(path.ancestors().take(4).map(Path::to_owned));
    }
  }
  changed
}

/// Select affected sessions before opening their transcripts.
#[allow(
  clippy::single_call_fn,
  reason = "The watcher resolves changed files across three session layouts."
)]
fn pending_sessions<'a>(
  paths: &Paths,
  snapshot: &Catalog,
  workspaces: &'a [Workspace],
  dirty: &HashSet<PathBuf>,
  full: bool,
) -> Vec<(&'a Workspace, &'a String)> {
  let mut pending = Vec::new();
  for ws in workspaces {
    let ide = ws.id.strip_prefix("ide:").map(|directory| paths.sessions_dir.join(directory));
    let refresh_ide = ide.as_ref().is_some_and(|dir| {
      dirty.contains(&dir.join("sessions.json")) || dirty.contains(&paths.global_storage.join(sha256_hex_prefix(&ws.path, 32)))
    });
    for session in &ws.sessions {
      let id = &session.id;
      if !is_safe_path_component(id) {
        continue;
      }
      let changed = full
        || match ws.source {
          Source::Ide => refresh_ide || ide.as_ref().is_some_and(|dir| dirty.contains(&dir.join(format!("{id}.json")))),
          Source::Cli => ["json", "jsonl"]
            .iter()
            .any(|ext| dirty.contains(&paths.cli_sessions_dir.join(format!("{id}.{ext}")))),
          Source::Unified => snapshot
            .find(id)
            .and_then(|header| header.v3_dir.as_ref())
            .is_some_and(|dir| dirty.contains(dir)),
        };
      if changed {
        pending.push((ws, id));
      }
    }
  }

  pending
}

impl Watch {
  /// Reconcile the source tree after a burst of writes or a manual refresh.
  pub(in crate::backend) fn poll(&mut self, paths: &Paths, revision: u64, force: bool) -> Result<Option<Revision>, String> {
    let mut files = Inventory::new();
    collect(&paths.cli_v3_sessions_dir, 3, &mut files)?;
    collect(&paths.global_storage, 2, &mut files)?;
    let full = force || revision == 0 || revision != self.revision;
    if !full && files == self.files {
      return Ok(None);
    }
    let dirty = dirty_paths(&self.files, &files);
    catalog::invalidate(paths);
    let snapshot = catalog::get(paths);
    let workspaces = snapshot.groups(paths);
    let pending = pending_sessions(paths, &snapshot, &workspaces, &dirty, full);
    let changes = parallel::map(&pending, |entry| measure(paths, &snapshot, entry.0, entry.1));
    self.files = files;
    self.revision = self.revision.saturating_add(1);
    Ok(Some(Revision {
      sequence: self.revision,
      full,
      workspaces,
      changes,
      invalid: snapshot.invalid_cli_headers,
    }))
  }
}

#[cfg(test)]
mod tests {
  use std::io::Write as _;

  use serde_json::json;

  use super::*;
  use crate::backend::analysis::Selection;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  use crate::backend::test_support::session_paths;
  use crate::backend::test_support::write_ide;
  use crate::backend::test_support::write_unified;

  #[test]
  fn inventory_stops_at_the_layout_boundary_and_reports_unexpected_errors() -> TestResult {
    let paths = session_paths();
    let mut files = Inventory::new();
    let root = &paths.global_storage;
    collect(root, 1, &mut files)?;
    equal(files.is_empty(), true)?;
    let directory = root.join("agent");
    fs::create_dir_all(directory.join("nested"))?;
    let file = directory.join("execution");
    fs::write(&file, "data")?;
    fs::write(directory.join("nested/ignored"), "ignored")?;
    collect(root, 1, &mut files)?;
    equal((files.len(), files.get(&file).map(|entry| entry.1)), (1, Some(4)))?;
    equal(collect(&file, 1, &mut files).is_err(), true)
  }

  #[test]
  fn unreadable_header_counts_follow_catalog_discovery() -> TestResult {
    let paths = session_paths();
    let unified = paths.cli_v3_sessions_dir.join("ws/sess_bad");
    let legacy = paths.cli_sessions_dir.join("bad.json");
    fs::create_dir_all(&unified)?;
    fs::create_dir_all(&paths.cli_sessions_dir)?;
    fs::create_dir_all(paths.cli_v3_sessions_dir.join("ws/sess_incomplete"))?;
    fs::write(unified.join("session.json"), "{")?;
    fs::write(&legacy, "broken")?;
    fs::write(paths.cli_sessions_dir.join("bad.jsonl"), "trace")?;
    write_ide(&paths, "L3Byb2o", 10, &json!({"sessionId":"session"}))?;
    let empty = paths.sessions_dir.join("empty");
    fs::create_dir_all(&empty)?;
    fs::write(empty.join("sessions.json"), "[]")?;
    let mut watch = Watch::default();
    let initial = watch.poll(&paths, 0, false)?.ok_or("missing initial inventory")?;
    equal((initial.invalid, initial.changes.len()), (2, 1))?;
    fs::write(&legacy, r#"{"session_id":"bad","cwd":"/work"}"#)?;
    let repaired = watch.poll(&paths, initial.sequence, false)?.ok_or("missed header repair")?;
    equal((repaired.invalid, repaired.changes.len()), (1, 1))?;
    equal(repaired.changes.first().map(|change| change.id.as_str()), Some("bad"))
  }

  #[test]
  fn ide_updates_refresh_only_sessions_in_the_changed_workspace() -> TestResult {
    let paths = session_paths();
    let workspace = "L3Byb2o";
    write_ide(&paths, workspace, 100, &json!({"sessionId":"first","workspaceDirectory":"/proj"}))?;
    write_ide(&paths, "other", 300, &json!({"sessionId":"another","timestamp":399}))?;
    let directory = paths.sessions_dir.join(workspace);
    let headers = directory.join("sessions.json");
    fs::write(
      &headers,
      r#"[{"sessionId":"first","dateCreated":100},{"sessionId":"second","dateCreated":200}]"#,
    )?;
    let body = directory.join("second.json");
    fs::write(
      &body,
      r#"{"sessionId":"second","workspaceDirectory":"/proj","history":[{"executionId":"work","message":{"role":"assistant"}}]}"#,
    )?;
    let mut watch = Watch::default();
    let initial = watch.poll(&paths, 0, false)?.ok_or("missing IDE sessions")?;
    let by_id = |revision: &Revision, id: &str| revision.changes.iter().find(|row| row.id == id).map(|row| row.facts.created);
    equal(
      (by_id(&initial, "first"), by_id(&initial, "second"), by_id(&initial, "another")),
      (Some(100), Some(200), Some(399)),
    )?;
    let executions = paths.global_storage.join(sha256_hex_prefix("/proj", 32)).join("agent");
    fs::create_dir_all(&executions)?;
    let record =
      json!({"executionId":"work","startTime":250,"usageSummary":[{"usage":1.25}],"actions":[{"actionType":"shell","emittedAt":270}]});
    fs::write(executions.join(sha256_hex_prefix("work", 32)), serde_json::to_vec(&record)?)?;
    let charged = watch.poll(&paths, initial.sequence, false)?.ok_or("missed IDE execution")?;
    equal((charged.full, charged.changes.len(), by_id(&charged, "another")), (false, 2, None))?;
    let credits = charged
      .changes
      .iter()
      .flat_map(|row| &row.facts.samples)
      .filter_map(|sample| sample.credits)
      .collect::<Vec<_>>();
    equal(credits, [1.25])?;
    fs::write(&body, r#"{"sessionId":"second","timestamp":420}"#)?;
    let edited = watch.poll(&paths, charged.sequence, false)?.ok_or("missed IDE session edit")?;
    equal((edited.changes.len(), by_id(&edited, "second")), (1, Some(420)))?;
    fs::write(&headers, r#"[{"sessionId":"first","dateCreated":500}]"#)?;
    let remaining = watch.poll(&paths, edited.sequence, false)?.ok_or("missed IDE header edit")?;
    equal((remaining.changes.len(), by_id(&remaining, "first")), (1, Some(500)))
  }

  #[test]
  fn unchanged_headers_allow_live_appends_and_missing_files_retire_rows() -> TestResult {
    let paths = session_paths();
    let mut watch = Watch::default();
    for id in ["sess_first", "sess_second"] {
      write_unified(
        &paths.cli_v3_sessions_dir.join("ws").join(id),
        &json!({"id":id,"workspacePaths":["/work"]}),
        &[],
      )?;
    }
    let first = watch.poll(&paths, 0, false)?.ok_or("missing first load")?;
    equal((first.full, first.changes.len()), (true, 2))?;
    equal(watch.poll(&paths, first.sequence, false)?.is_none(), true)?;
    let directory = paths.cli_v3_sessions_dir.join("ws/sess_first");
    let trace = directory.join("messages.jsonl");
    let mut output = fs::OpenOptions::new().append(true).open(&trace)?;
    writeln!(
      output,
      "{}",
      json!({"timestamp":200,"payload":{"type":"usage_summary","executionId":"turn","promptTurnSummaries":[{"usage":2.5}]}})
    )?;
    let before = fs::read(&trace)?;
    let update = watch.poll(&paths, first.sequence, false)?.ok_or("missed trace append")?;
    let [ref changed] = *update.changes.as_slice() else {
      return Err("expected one changed session".into());
    };
    equal((update.full, changed.id.as_str()), (false, "sess_first"))?;
    equal(changed.facts.samples.first().and_then(|sample| sample.credits), Some(2.5))?;
    equal(fs::read(&trace)?, before)?;
    drop(output);
    fs::remove_dir_all(directory)?;
    let deleted = watch.poll(&paths, update.sequence, false)?.ok_or("missing deletion")?;
    equal(deleted.workspaces.first().map(|ws| ws.session_count), Some(1))?;
    let recovered = watch.poll(&paths, first.sequence, false)?.ok_or("missing recovery")?;
    equal((recovered.full, recovered.changes.len()), (true, 1))
  }

  #[test]
  fn reports_enforce_the_selected_sessions_and_half_open_message_interval() -> TestResult {
    let paths = session_paths();
    let directory = paths.cli_v3_sessions_dir.join("ws/sess_one");
    write_unified(&directory, &json!({"id":"sess_one","workspacePaths":["/work"]}), &[])?;
    let mut trace = fs::File::create(directory.join("messages.jsonl"))?;
    for at in [9, 10, 19, 20] {
      writeln!(
        trace,
        "{}",
        json!({"timestamp":at,"payload":{"type":"user","content":at.to_string()}})
      )?;
    }
    let scope = Selection {
      from:     10,
      to:       20,
      label:    "Sample".into(),
      sessions: [("sess_one".into(), "unified:L3dvcms".into())].into(),
    };
    equal(scope.read(&paths, "sess_excluded").is_err(), true)?;
    let detail = scope.read(&paths, "sess_one")?;
    equal(detail.history.iter().map(|turn| turn.content.as_str()).collect::<Vec<_>>(), [
      "10", "19",
    ])?;
    equal(serde_json::to_value(scope.overview(&paths))?.get("totalMessages"), Some(&json!(2)))
  }
}

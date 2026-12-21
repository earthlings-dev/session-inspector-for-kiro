//! Poll file metadata and send only changed session measurements to the desktop.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::io::ErrorKind;
use std::mem;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::LazyLock;
use std::time::SystemTime;

use notify::EventKind;
use notify::RecursiveMode;
use notify::Watcher as _;
use parking_lot::Mutex;
use serde::Serialize;
use tauri::Emitter as _;
use tauri::Manager as _;
use tauri::async_runtime::spawn_blocking;

use super::catalog;
use super::catalog::Catalog;
use super::cli::get_cli_session;
use super::ide::read_session;
use super::insights::Facts;
use super::metrics;
use super::paths;
use super::paths::Paths;
use super::types::SessionDetail;
use super::types::Source;
use super::types::Workspace;
use super::util::is_safe_path_component;
use super::util::sha256_hex_prefix;
use crate::backend::search::db;
use crate::backend::search::progress;

/// File names stay local to the watcher.
pub(super) type Inventory = BTreeMap<PathBuf, (SystemTime, u64)>;

/// Only the caller holding the last published revision can consume a delta.
#[derive(Default)]
pub(in crate::backend) struct Watch {
  /// Last set of modification times and sizes.
  files:    Inventory,
  /// Revision delivered to the client.
  revision: u64,
  /// Retain the header generation for appends to known CLI transcripts.
  snapshot: Option<Arc<Catalog>>,
}

/// Serialize refreshes so a focus event cannot overtake a poll.
pub(in crate::backend) static WATCH: LazyLock<Mutex<Watch>> = LazyLock::new(|| Mutex::new(Watch::default()));

/// A session without raw messages or tool arguments.
#[derive(Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::backend) struct Measurement {
  /// Workspace that opens the session.
  pub(super) workspace_id: String,
  /// Source ID within the workspace.
  pub(super) id:           String,
  /// Selected model.
  model:                   String,
  /// Event measurements.
  pub(super) facts:        Facts,
  /// Elapsed or recorded active duration.
  duration_ms:             Option<i64>,
}

/// One complete header listing and its changed usage rows.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::backend) struct Revision {
  /// New revision for the next poll.
  #[serde(rename = "revision")]
  pub sequence:     u64,
  /// Replace the entire local measurement map.
  pub full:         bool,
  /// Grouped headers including workflow-only projects.
  pub workspaces:   Vec<Workspace>,
  /// Changed usage records.
  pub changes:      Vec<Measurement>,
  /// Files without a readable header.
  pub invalid:      usize,
  /// Changed child traces keyed by their root session.
  pub children:     Vec<(String, String)>,
  /// A shorter fallback interval is appropriate when native monitoring is unavailable.
  pub monitoring:   Option<&'static str>,
  /// The frontend can keep its previous headers when only a known trace changed.
  pub same_headers: bool,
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
  read(paths, snapshot, workspace, id, false)
}

/// Resolve one native session for either the transcript or the live measurement cache.
fn read(paths: &Paths, snapshot: &Catalog, workspace: &str, id: &str, compact: bool) -> Result<SessionDetail, String> {
  if let Some(directory) = workspace.strip_prefix("ide:") {
    let mut session = read_session(paths, directory, id, compact)?;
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
    if compact {
      super::cli::measure_cli(paths, snapshot, id)
    } else {
      get_cli_session(paths, snapshot, id)
    }
  }
}

/// Report unreadable sessions without inventing measurements.
#[allow(
  clippy::single_call_fn,
  reason = "One worker reduces each changed session to its display measurements."
)]
pub(super) fn measure(paths: &Paths, snapshot: &Catalog, ws: &Workspace, id: &str) -> Measurement {
  let mut result = Measurement {
    workspace_id: ws.id.clone(),
    id:           id.into(),
    model:        String::new(),
    facts:        Facts::default(),
    duration_ms:  None,
  };
  match read(paths, snapshot, &ws.id, id, true) {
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

/// Coalesce event paths until the client consumes them.
#[derive(Default)]
struct Journal {
  /// Candidate changes since the last check.
  paths:    BTreeSet<PathBuf>,
  /// Force reconciliation after notification loss.
  rescan:   bool,
  /// All known roots have native watches.
  watching: bool,
}
/// Only the watcher callback and the desktop command use this journal.
static EVENTS: LazyLock<Mutex<Journal>> = LazyLock::new(|| Mutex::new(Journal::default()));

impl Journal {
  /// Signal the desktop once while a batch of changes is pending.
  fn record(&mut self, event: notify::Result<notify::Event>) -> bool {
    let signal = self.paths.is_empty() && !self.rescan;
    match event {
      Ok(record) if record.need_rescan() => self.rescan = true,
      Ok(record) if matches!(record.kind, EventKind::Access(_)) => return false,
      Ok(record) if !record.paths.is_empty() => self.paths.extend(record.paths),
      _ => self.rescan = true,
    }
    signal
  }

  /// Drain changes while preserving the native watch status for the next batch.
  fn take(&mut self) -> Self {
    Self {
      paths:    mem::take(&mut self.paths),
      rescan:   mem::take(&mut self.rescan),
      watching: self.watching,
    }
  }
}

/// Keep native handles alive while the desktop periodically checks for missed events.
#[allow(
  clippy::single_call_fn,
  reason = "Desktop setup starts one file monitor for all views."
)]
pub(in crate::backend) fn monitor(application: &tauri::AppHandle) {
  let app = application.clone();
  drop(spawn_blocking(move || {
    let handle = app.clone();
    let Ok(mut watcher) = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
      let signal = EVENTS.lock().record(event);
      if signal && let Err(error) = handle.emit("sessions-changed", ()) {
        log::warn!("Cannot signal a session change. {error}");
      }
    }) else {
      return;
    };
    let roots = paths::resolve();
    let mut watching = true;
    for root in [roots.cli_v3_sessions_dir, roots.global_storage] {
      if watcher.watch(&root, RecursiveMode::Recursive).is_err() {
        watching = false;
      }
    }
    EVENTS.lock().watching = watching;
    let _registered = app.manage(Mutex::new(watcher));
  }));
}

impl Watch {
  /// Schedule one search pass per revision. A removed file requires a full inventory for archives.
  pub(in crate::backend) fn desktop(
    &mut self,
    app: &tauri::AppHandle,
    revision: u64,
    force: bool,
    notifications: bool,
    priority: Vec<String>,
  ) -> Result<Option<Revision>, String> {
    let events = EVENTS.lock().take();
    self.update(&paths::resolve(), revision, force, notifications, &events, |request| {
      progress::enqueue(app.clone(), request, priority);
    })
  }

  /// Use a delta only when the desktop has the previous revision.
  const fn needs_snapshot(&self, revision: u64, force: bool) -> bool {
    force || revision == 0 || revision != self.revision
  }

  /// Reconcile the inventory if a notification cannot account for every changed file.
  fn update(
    &mut self,
    paths: &Paths,
    revision: u64,
    force: bool,
    notifications: bool,
    events: &Journal,
    enqueue: impl FnOnce(progress::Request),
  ) -> Result<Option<Revision>, String> {
    let mut targeted = false;
    let mut result = if notifications
      && !events.rescan
      && !self.needs_snapshot(revision, force)
      && let Some(dirty) = self.apply_changes(&events.paths)?
    {
      if dirty.is_empty() {
        return Ok(None);
      }
      let trace_only = events
        .paths
        .iter()
        .all(|path| path.starts_with(&paths.cli_v3_sessions_dir) && path.extension().is_some_and(|ext| ext == "jsonl"));
      // A changed header can remove a session even when the file count stays the same.
      targeted = trace_only
        || events
          .paths
          .iter()
          .all(|path| path.starts_with(&paths.global_storage) && path.file_name().is_some_and(|name| name != "sessions.json"));
      Some(self.publish(paths, &dirty, false, trace_only))
    } else {
      self.poll(paths, revision, force)?
    };
    if let Some(update) = result.as_mut() {
      update.monitoring = events.watching.then_some("native");
      if update.same_headers && update.changes.is_empty() {
        return Ok(result);
      }
      enqueue(progress::Request::Live(
        targeted.then(|| update.changes.iter().map(|row| row.id.clone()).collect()),
      ));
    }
    Ok(result)
  }

  /// A file can disappear after the native event arrives. Reconcile directories if that happens.
  fn apply_changes(&mut self, changes: &BTreeSet<PathBuf>) -> Result<Option<HashSet<PathBuf>>, String> {
    let mut dirty = HashSet::new();
    let mut stamps = Vec::new();
    for file in changes {
      let Some(previous) = self.files.get(file) else {
        return Ok(None);
      };
      let Some(metadata) = present(fs::symlink_metadata(file))?.filter(fs::Metadata::is_file) else {
        return Ok(None);
      };
      let stamp = (metadata.modified().map_err(|error| error.to_string())?, metadata.len());
      if *previous != stamp {
        dirty.extend(file.ancestors().take(4).map(Path::to_owned));
        stamps.push((file.clone(), stamp));
      }
    }
    self.files.extend(stamps);
    Ok(Some(dirty))
  }

  /// Reconcile the source tree after a burst of writes or a manual refresh.
  pub(in crate::backend) fn poll(&mut self, paths: &Paths, revision: u64, force: bool) -> Result<Option<Revision>, String> {
    let mut files = Inventory::new();
    collect(&paths.cli_v3_sessions_dir, 3, &mut files)?;
    collect(&paths.global_storage, 2, &mut files)?;
    let full = self.needs_snapshot(revision, force);
    if !full && files == self.files {
      return Ok(None);
    }
    let dirty = dirty_paths(&self.files, &files);
    self.files = files;
    Ok(Some(self.publish(paths, &dirty, full, false)))
  }
  /// Resolve the affected files without regrouping the entire catalog.
  #[cfg(all(test, unix))]
  pub(in crate::backend) fn notify_append(&mut self, paths: &Paths, body: &Path) -> Result<Revision, String> {
    let events = Journal {
      paths: [body.to_owned()].into(),
      ..Journal::default()
    };
    self
      .update(paths, self.revision, false, true, &events, drop)?
      .ok_or_else(|| "Missing append".into())
  }

  /// Update the measurements and header list from the same catalog generation.
  fn publish(&mut self, paths: &Paths, dirty: &HashSet<PathBuf>, full: bool, trace_only: bool) -> Revision {
    let cached = self.snapshot.as_ref().filter(|_| trace_only);
    let snapshot = cached.map_or_else(
      || {
        if self.revision != 0 {
          catalog::invalidate(paths);
        }
        catalog::get(paths)
      },
      Arc::clone,
    );
    self.snapshot = Some(Arc::clone(&snapshot));
    let mut children: Vec<_> = dirty
      .iter()
      .filter_map(|path| {
        if path.parent()?.file_name()? != "sub-executions" {
          return None;
        }
        let header = snapshot.owner(path)?;
        Some((header.session_id.clone(), path.file_stem()?.to_string_lossy().into_owned()))
      })
      .collect();
    children.sort();
    let mut pending = Vec::new();
    let mut workspaces = Vec::new();
    if trace_only {
      let mut ids = Vec::new();
      let mut ordered: Vec<_> = dirty
        .iter()
        .filter(|path| {
          path.extension().is_some_and(|ext| ext == "jsonl")
            && path
              .parent()
              .and_then(Path::file_name)
              .is_none_or(|name| name != "sub-executions")
        })
        .collect();
      ordered.sort();
      for header in ordered.into_iter().filter_map(|file| snapshot.owner(file)) {
        let source = Source::for_cli_version(header.version);
        ids.push(&header.session_id);
        workspaces.push(Workspace {
          id: catalog::workspace_key(source, &header.cwd),
          source,
          path: header.cwd.clone(),
          name: String::new(),
          session_count: 0,
          sessions: Vec::new(),
          workflows: Vec::new(),
        });
      }
      pending.extend(workspaces.iter().zip(ids));
    } else {
      workspaces = snapshot.groups(paths);
      pending = pending_sessions(paths, &snapshot, &workspaces, dirty, full);
    }
    let cache = if paths == &paths::resolve() {
      db::open().ok()
    } else {
      None
    };
    let changes = metrics::collect(cache.as_ref(), paths, &snapshot, &pending, &self.files);

    self.revision = self.revision.saturating_add(1);
    Revision {
      sequence: self.revision,
      full,
      workspaces: if trace_only { Vec::new() } else { workspaces },
      changes,
      children,
      monitoring: None,
      same_headers: trace_only,
      invalid: snapshot.invalid_cli_headers,
    }
  }
}

#[cfg(test)]
mod tests {
  use std::io::Write as _;

  use notify::Event;
  use notify::event::AccessKind;
  use notify::event::Flag;
  use serde_json::json;

  use super::*;
  use crate::backend::analysis::Selection;
  use crate::backend::search::progress::Request;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  use crate::backend::test_support::session_paths;
  use crate::backend::test_support::write_ide;
  use crate::backend::test_support::write_unified;

  #[test]
  fn the_journal_signals_once_until_the_desktop_drains_the_batch() -> TestResult {
    let mut events = Journal {
      watching: true,
      ..Journal::default()
    };
    let change = |path: &str| Event::new(EventKind::Any).add_path(path.into());
    equal(events.record(Ok(Event::new(EventKind::Access(AccessKind::Any)))), false)?;
    equal(events.record(Ok(change("first"))), true)?;
    equal(events.record(Ok(change("first"))), false)?;
    equal(events.record(Ok(change("second"))), false)?;
    let batch = events.take();
    equal((batch.rescan, batch.watching, events.watching), (false, true, true))?;
    equal(
      batch.paths,
      [PathBuf::from("first"), PathBuf::from("second")]
        .into_iter()
        .collect::<BTreeSet<_>>(),
    )?;
    for lost in [
      Ok(Event::new(EventKind::Any)),
      Ok(change("overflow").set_flag(Flag::Rescan)),
      Err(notify::Error::generic("watch unavailable")),
    ] {
      equal(events.record(lost), true)?;
      equal(events.paths.is_empty(), true)?;
      equal(events.record(Ok(change("third"))), false)?;
      equal(events.take().rescan, true)?;
      equal((events.paths.is_empty(), events.rescan), (true, false))?;
    }
    Ok(())
  }

  #[test]
  fn only_current_notifications_for_existing_traces_can_reuse_headers() -> TestResult {
    let roots = session_paths();
    let directory = roots.cli_v3_sessions_dir.join("ws/sess_active");
    let body = directory.join("messages.jsonl");
    write_unified(&directory, &json!({"id":"active","workspacePaths":["/example"]}), &[])?;
    let mut watch = Watch::default();
    let mut events = Journal {
      watching: true,
      ..Journal::default()
    };
    for (notifications, rescan, force, stale, full, targeted) in [
      (true, false, false, false, true, false),
      (true, false, false, false, false, true),
      (true, true, false, false, false, false),
      (false, false, false, false, false, false),
      (true, false, true, false, true, false),
      (true, false, false, true, true, false),
    ] {
      let revision = if stale { 1 } else { watch.revision };
      let mut file = fs::OpenOptions::new().append(true).open(&body)?;
      writeln!(file, "{}", json!({"payload":{"type":"user","content":"more"}}))?;
      events.rescan = rescan;
      events.paths.extend([body.clone()]);
      let mut requests = Vec::new();
      let update = watch
        .update(&roots, revision, force, notifications, &events.take(), |request| {
          requests.push(request);
        })?
        .ok_or("Missing revision")?;
      equal(
        (update.full, update.same_headers, update.monitoring),
        (full, targeted, Some("native")),
      )?;
      equal(update.changes.len(), 1)?;
      equal(requests, [Request::Live(targeted.then(|| vec!["active".into()]))])?;
    }
    let mut requests = Vec::new();
    let mut signal = |path: &Path| {
      events.paths.extend([path.to_owned()]);
      watch.update(&roots, watch.revision, false, true, &events.take(), |request| {
        requests.push(request);
      })
    };
    equal(signal(&body)?.is_none(), true)?;
    let new = roots.cli_v3_sessions_dir.join("ws/sess_new");
    write_unified(&new, &json!({"id":"new","workspacePaths":["/example"]}), &[])?;
    let added = signal(&new.join("messages.jsonl"))?.ok_or("Missing new session")?;
    equal((added.same_headers, added.changes.len()), (false, 1))?;
    fs::remove_dir_all(&directory)?;
    let removed = signal(&body)?.ok_or("Missing removal")?;
    equal(removed.workspaces.first().map(|ws| ws.session_count), Some(1))?;
    equal(requests, [Request::Live(None), Request::Live(None)])
  }

  #[test]
  fn workspace_headers_reconcile_archives_while_execution_edits_target_their_owner() -> TestResult {
    let roots = session_paths();
    write_ide(&roots, "L3Byb2o", 100, &json!({"sessionId":"first","workspaceDirectory":"/proj"}))?;
    let directory = roots.sessions_dir.join("L3Byb2o");
    let headers = directory.join("sessions.json");
    let executions = roots.global_storage.join(sha256_hex_prefix("/proj", 32)).join("agent");
    fs::create_dir_all(&executions)?;
    let execution = executions.join("captured.jsonl");
    fs::write(&execution, "")?;
    let mut watch = Watch::default();
    let _initial = watch.poll(&roots, 0, false)?;
    let mut requests = Vec::new();
    for (path, contents) in [(&execution, "{}"), (&headers, "[]")] {
      fs::write(path, contents)?;
      let batch = Journal {
        paths: [path.clone()].into(),
        ..Journal::default()
      };
      let update = watch
        .update(&roots, watch.revision, false, true, &batch, |request| requests.push(request))?
        .ok_or("Missing IDE update")?;
      equal((update.same_headers, update.monitoring), (false, None))?;
    }
    equal(requests, [Request::Live(Some(vec!["first".into()])), Request::Live(None)])
  }

  #[cfg(unix)]
  #[test]
  fn only_readable_measurements_with_matching_ids_are_reused_in_the_app_database() -> TestResult {
    use rusqlite::params;

    use crate::backend::test_support::in_test_home;

    in_test_home(|_| {
      let roots = paths::resolve();
      let db = db::open()?;
      let count = || db.query_row("SELECT count(*) FROM session_metrics", [], |row| row.get::<_, i64>(0));
      let fixture = session_paths();
      write_ide(&fixture, "other", 5, &json!({"sessionId":"outside"}))?;
      let _unrelated = Watch::default().poll(&fixture, 0, false)?;
      equal(count()?, 0)?;
      write_ide(&roots, "project", 10, &json!({"sessionId":"record"}))?;
      let mut watch = Watch::default();
      let mut reload = || -> TestResult<Measurement> {
        let mut revision = watch.poll(&roots, 0, false)?.ok_or("No revision")?;
        equal(revision.changes.len(), 1)?;
        revision.changes.pop().ok_or_else(|| "No measurement".into())
      };
      let mut cached = reload()?;
      equal((cached.facts.created, count()?), (10, 1))?;
      cached.facts.created = 20;
      for (id, workspace, expected) in [
        ("record", "ide:project", 20),
        ("other", "ide:project", 10),
        ("record", "ide:elsewhere", 10),
      ] {
        cached.id = id.into();
        cached.workspace_id = workspace.into();
        equal(
          db.execute("UPDATE session_metrics SET data=?1", params![serde_json::to_vec(&cached)?])?,
          1,
        )?;
        let row = reload()?;
        equal(
          (row.id.as_str(), row.workspace_id.as_str(), row.facts.created),
          ("record", "ide:project", expected),
        )?;
      }
      let before: Vec<u8> = db.query_row("SELECT data FROM session_metrics", [], |row| row.get(0))?;
      fs::write(roots.sessions_dir.join("project/record.json"), "{")?;
      equal(reload()?.facts.unreadable, 1)?;
      equal(
        db.query_row("SELECT data FROM session_metrics", [], |row| row.get::<_, Vec<u8>>(0))?,
        before,
      )?;
      write_ide(&roots, "project", 10, &json!({"sessionId":"record","timestamp":30}))?;
      equal(reload()?.facts.created, 30)
    })
  }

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
  fn notification_batches_target_the_changed_root_or_child_only() -> TestResult {
    let roots = session_paths();
    let mut watch = Watch::default();
    let directory = roots.cli_v3_sessions_dir.join("ws/sess_a");
    let child = directory.join("sub-executions/id.jsonl");
    write_unified(&directory, &json!({"id":"sess_a","workspacePaths":["/example"]}), &[])?;
    fs::create_dir_all(directory.join("sub-executions"))?;
    fs::write(&child, "")?;
    let _initial = watch.poll(&roots, 0, false)?;
    fs::write(&child, "{}\n")?;
    let mut requests = Vec::new();
    let mut notify = |file| {
      let events = Journal {
        paths: [file].into(),
        ..Journal::default()
      };
      watch.update(&roots, watch.revision, false, true, &events, |request| requests.push(request))
    };
    let child_update = notify(child)?.ok_or("Missing child event")?;
    equal(child_update.children, vec![("sess_a".to_owned(), "id".to_owned())])?;
    equal(
      (child_update.changes.len(), child_update.workspaces.len(), child_update.same_headers),
      (0, 0, true),
    )?;
    let body = directory.join("messages.jsonl");
    let event = json!({"payload":{"type":"user","content":"hello"}});
    fs::write(&body, format!("{event}\n"))?;
    let update = notify(body)?.ok_or("Missing message event")?;
    equal(update.changes.len(), 1)?;
    equal(update.changes.first().and_then(|row| row.facts.samples.first()?.prompt), Some(true))?;
    fs::write(directory.join("session.json"), r#"{"id":"sess_a","workspacePaths":["/new"]}"#)?;
    let moved = notify(directory.join("session.json"))?.ok_or("Missing header change")?;
    equal(moved.workspaces.first().map(|ws| ws.path.as_str()), Some("/new"))?;
    equal(requests, [Request::Live(Some(vec!["sess_a".into()])), Request::Live(None)])
  }

  #[cfg(target_os = "linux")]
  #[test]
  fn native_watch_reports_an_append_in_a_nested_session_directory() -> TestResult {
    use std::sync::mpsc;
    use std::time::Duration;
    let roots = session_paths();
    let directory = roots.cli_v3_sessions_dir.join("workspace/sess_event");
    write_unified(&directory, &json!({"id":"sess_event","workspacePaths":["/example"]}), &[])?;
    let body = directory.join("messages.jsonl");
    let (sender, receiver) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(sender)?;
    watcher.watch(&roots.cli_v3_sessions_dir, RecursiveMode::Recursive)?;
    fs::OpenOptions::new().append(true).open(&body)?.write_all(b"{}\n")?;
    for _ in 0..8 {
      let event = receiver.recv_timeout(Duration::from_secs(3))??;
      if !matches!(event.kind, EventKind::Access(_)) && event.paths.contains(&body) {
        return equal(event.need_rescan(), false);
      }
    }
    Err("No native update for the appended transcript".into())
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
      hidden_results: Vec::new(),
      from:           10,
      to:             20,
      label:          "Sample".into(),
      sessions:       [("sess_one".into(), "unified:L3dvcms".into())].into(),
    };
    equal(scope.read(&paths, "sess_excluded").is_err(), true)?;
    let detail = scope.read(&paths, "sess_one")?;
    equal(detail.history.iter().map(|turn| turn.content.as_str()).collect::<Vec<_>>(), [
      "10", "19",
    ])?;
    equal(serde_json::to_value(scope.overview(&paths))?.get("totalMessages"), Some(&json!(2)))
  }
}

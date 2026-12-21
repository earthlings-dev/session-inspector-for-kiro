//! Share one index queue across startup, file notifications, and manual refresh requests.
use std::collections::BTreeMap;
use std::collections::HashSet;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;
use std::time::Instant;

use parking_lot::Condvar;
use parking_lot::Mutex;
use serde::Serialize;
use tauri::Emitter as _;
use tauri::async_runtime::spawn_blocking;

use super::IndexStats;
use super::indexer;
use crate::backend::sessions::catalog;
use crate::backend::sessions::paths;
use crate::backend::sessions::types::Source;

/// Only source read failures are eligible for file management. Database errors never qualify.
pub(super) type Failures = BTreeMap<String, (Source, PathBuf, String)>;

/// A full inventory supersedes pending changes. Only an explicit rebuild may remove archives.
#[derive(Default)]
pub(super) struct Work {
  /// Replace the database contents on explicit request.
  pub rebuild:  bool,
  /// Reconcile every discovered session and mark missing sessions archived.
  pub scan:     bool,
  /// Revisit files that changed during a running pass.
  pub ids:      HashSet<String>,
  /// Original workspace paths to process first.
  pub priority: HashSet<String>,
}

/// Values for the current run and the recent history menu.
#[derive(Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::backend) struct Progress {
  /// Operation shown while waiting for results.
  pub phase:          &'static str,
  /// Monotonic time since the start of this run.
  pub elapsed_ms:     u64,
  /// Start time for the history list.
  pub started_at:     i64,
  /// Number of sessions in this pass.
  pub total:          usize,
  /// Number of sessions processed through the last commit.
  pub done:           usize,
  /// Sessions with a new cursor.
  pub added:          usize,
  /// Sessions with a prior cursor.
  pub updated:        usize,
  /// Sessions with unchanged fingerprints.
  pub unchanged:      usize,
  /// Number of extraction or write failures.
  pub failed:         usize,
  /// First few failures for display.
  pub errors:         Vec<String>,
  /// Bytes consumed from transcript bodies.
  pub bytes:          u64,
  /// Message rows written.
  pub messages:       usize,
  /// Actual reader slots used in this pass.
  pub readers:        usize,
  /// Migrated search rows.
  pub migrated:       u64,
  /// Database footprint.
  pub database_bytes: u64,
  /// Elapsed time through discovery and scheduling.
  pub discovery_ms:   u64,
  /// Cumulative writer time.
  pub write_ms:       u64,
  /// Cumulative reader time across workers.
  pub read_ms:        u64,
  /// Time waiting for extraction.
  pub wait_ms:        u64,
  /// Number of pending sessions.
  pub pending:        usize,
  /// Whether readers should wait.
  pub paused:         bool,
  /// Run completion flag.
  pub active:         bool,
  /// Last committed database counts.
  pub stats:          Option<IndexStats>,
}

/// Completed passes stay in memory for this application lifetime.
#[derive(Default)]
struct Queue {
  /// Files retained for review across partial refreshes.
  failures: Failures,
  /// Published snapshot.
  state:    Progress,
  /// Coalesced changes.
  next:     Option<Work>,
  /// Failed reads that can be retried.
  failed:   HashSet<String>,
  /// Most recent finished runs.
  history:  VecDeque<Progress>,
}

/// Protect scheduling and status together so a completion cannot discard a pending request.
static QUEUE: LazyLock<Mutex<Queue>> = LazyLock::new(|| Mutex::new(Queue::default()));
/// Wake workers when the user resumes indexing.
static RESUME: Condvar = Condvar::new();

/// The worker checks for pauses between sessions.
pub(super) fn wait() {
  let mut queue = QUEUE.lock();
  while queue.state.paused {
    RESUME.wait(&mut queue);
  }
}

/// Control or inspect the queue without initiating a refresh.
#[allow(
  clippy::single_call_fn,
  reason = "Tauri dispatches pause, resume, and status requests through this command."
)]
#[tauri::command]
pub(in crate::backend) fn index_status(paused: Option<bool>) -> (Progress, VecDeque<Progress>) {
  let mut queue = QUEUE.lock();
  if let Some(pause) = paused {
    queue.state.paused = pause;
    if !pause {
      let _woken = RESUME.notify_all();
    }
  }
  (queue.state.clone(), queue.history.clone())
}

/// Convert monotonic elapsed time to milliseconds for the desktop.
pub(super) fn millis(time: Duration) -> u64 {
  u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

/// Deliver a snapshot to the desktop or a local observer.
type Listener<'a> = &'a dyn Fn(&Progress);

/// Accumulate a pass independently of desktop event delivery.
pub(super) struct Run<'a> {
  /// Descriptors that failed before the database write.
  pub failures:   Failures,
  /// A fresh database has no saved cursors.
  pub rebuilding: bool,
  /// Counters for the current pass.
  pub state:      Progress,
  /// Failures for a targeted retry.
  pub failed:     HashSet<String>,
  /// Optional delivery target for desktop progress.
  pub notify:     Option<Listener<'a>>,
  /// Start of the pass.
  pub start:      Instant,
  /// Limit IPC traffic on fast disks.
  pub last:       Option<Instant>,
}

impl<'a> Run<'a> {
  /// Start measuring before catalog discovery.
  #[allow(
    clippy::single_call_fn,
    reason = "Each pass has an independent clock and optional desktop event target."
  )]
  pub(super) fn new(notify: Option<Listener<'a>>) -> Self {
    Self {
      state: Progress {
        active: true,
        started_at: chrono::Utc::now().timestamp_millis(),
        ..Progress::default()
      },
      notify,
      start: Instant::now(),
      last: None,
      failed: HashSet::new(),
      failures: Failures::new(),
      rebuilding: false,
    }
  }
  /// Count a failure once even when a session contains many messages.
  pub(super) fn fail(&mut self, id: &str, error: &str) {
    if !self.failed.insert(id.to_owned()) {
      return;
    }
    self.state.failed = self.failed.len();
    if self.state.errors.len() < 20 {
      self.state.errors.push(format!("{id} · {error}"));
    }
  }
  /// Emit progress from the writer after a commit or while waiting for the next job.
  pub(super) fn publish(&mut self, phase: &'static str, force: bool) {
    self.publish_at(phase, force, Instant::now());
  }

  /// Limit routine updates to five per second. Phase changes can publish immediately.
  fn publish_at(&mut self, phase: &'static str, force: bool, now: Instant) {
    self.state.phase = phase;
    self.state.elapsed_ms = millis(now.duration_since(self.start));
    let Some(notify) = self.notify else { return };
    if !force && self.last.is_some_and(|at| now.duration_since(at) < Duration::from_millis(200)) {
      return;
    }
    self.last = Some(now);
    QUEUE.lock().record(&mut self.state);
    notify(&self.state);
  }
}

/// File changes, repairs, and full rebuilds have different archival behavior.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::backend) enum Request {
  /// A complete or incremental inventory supplied by the watcher.
  Live(Option<Vec<String>>),
  /// Revalidate the catalog and update changed files.
  Refresh,
  /// Retry the failed IDs from earlier passes.
  Retry,
  /// Drop all indexed text after explicit confirmation.
  Rebuild,
}

impl Queue {
  /// Combine pending requests and return whether the caller must start the writer.
  fn schedule(&mut self, request: Request, priority: Vec<String>, invalidate: impl FnOnce()) -> bool {
    if self.state.active && matches!(request, Request::Refresh) {
      return false;
    }
    let rebuild = matches!(request, Request::Rebuild);
    if !matches!(request, Request::Live(_)) {
      invalidate();
    }
    let targets = match request {
      Request::Retry => Some(self.failed.iter().cloned().collect()),
      Request::Live(ids) => ids,
      Request::Refresh | Request::Rebuild => None,
    };
    let work = self.next.get_or_insert_default();
    work.rebuild |= rebuild;
    work.scan |= targets.is_none();
    work.ids.extend(targets.into_iter().flatten());
    work.priority.extend(priority);
    let start = !self.state.active;
    self.state.active = true;
    start
  }

  /// Include pause requests and queued work that arrived since the last report.
  fn record(&mut self, state: &mut Progress) {
    state.paused = self.state.paused;
    state.pending = self.next.as_ref().map_or(0, |queued| queued.ids.len().max(1));
    self.state = state.clone();
  }

  /// Clear prior failures only for sessions covered by a successful pass.
  fn finish(&mut self, work: &Work, run: &mut Run<'_>, result: Result<IndexStats, String>) {
    match result {
      Ok(stats) => {
        run.state.stats = Some(stats);
        if work.scan {
          self.failed.clear();
          self.failures.clear();
        } else {
          self.failed.retain(|id| !work.ids.contains(id));
          self.failures.retain(|id, _| !work.ids.contains(id));
        }
        self.failures.append(&mut run.failures);
      }
      Err(error) => run.state.errors.push(error),
    }
    self.failed.extend(run.failed.drain());
    run.state.failed = self.failed.len();
    run.state.active = self.next.is_some();
    run.state.elapsed_ms = millis(run.start.elapsed());
    run.state.phase = match (run.state.stats.is_some(), self.failed.is_empty()) {
      (false, _) => "Failed",
      (true, false) => "Needs attention",
      (true, true) => "Up to date",
    };
    self.record(&mut run.state);
    self.history.push_front(run.state.clone());
    self.history.truncate(12);
  }
}

/// Hold off new scheduling while the idle writer's failure list is being reconciled with disk.
pub(super) fn review<T>(apply: impl FnOnce(&Failures) -> Result<T, String>) -> Result<T, String> {
  let queue = QUEUE.lock();
  if queue.state.active {
    return Err("Wait for indexing to finish before managing failed sessions.".into());
  }
  apply(&queue.failures)
}

/// Start a worker only when the previous worker has released the queue.
pub(in crate::backend) fn enqueue(app: tauri::AppHandle, request: Request, priority: Vec<String>) {
  let start = QUEUE
    .lock()
    .schedule(request, priority, || catalog::invalidate(&paths::resolve()));
  if start {
    let notify = move |state: &Progress| {
      if let Err(error) = app.emit("index-progress", state) {
        log::warn!("Cannot send index result. {error}");
      }
    };
    drop(spawn_blocking(move || drain(&notify)));
  }
}

/// Drop the queue lock during I/O and claim the next job before reporting idle.
#[allow(
  clippy::single_call_fn,
  reason = "A dedicated worker drains all the requests that arrived during indexing."
)]
fn drain(notify: Listener<'_>) {
  let paths = paths::resolve();
  let mut next = QUEUE.lock().next.take();
  while let Some(work) = next {
    let mut run = Run::new(Some(notify));
    run.publish("Discovery", true);
    let result = indexer::refresh_with(&paths, &work, &mut run);
    let mut queue = QUEUE.lock();
    queue.finish(&work, &mut run, result);
    notify(&run.state);
    next = queue.next.take();
  }
}

#[cfg(test)]
mod tests {
  use std::cell::Cell;

  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  #[cfg(unix)]
  use crate::backend::test_support::in_test_home;

  #[test]
  fn coalescing_preserves_rebuilds_priorities_and_the_single_writer() -> TestResult {
    let mut queue = Queue::default();
    let invalidations = Cell::new(0_u32);
    let invalidate = || invalidations.set(invalidations.get().saturating_add(1));
    equal(queue.schedule(Request::Refresh, vec!["selected".into()], invalidate), true)?;
    let initial = queue.next.take().ok_or("Missing refresh")?;
    equal((initial.scan, initial.rebuild), (true, false))?;
    equal(initial.priority, ["selected".to_owned()].into())?;
    equal(queue.schedule(Request::Refresh, vec![], invalidate), false)?;
    equal(queue.next.is_none(), true)?;
    let changes = || Request::Live(Some(vec!["one".into(), "two".into()]));
    equal(queue.schedule(changes(), vec!["first".into()], invalidate), false)?;
    equal(invalidations.get(), 1)?;
    let pending = queue.next.as_ref().ok_or("Missing live update")?;
    equal((pending.scan, pending.rebuild, pending.ids.len()), (false, false, 2))?;
    equal(queue.schedule(Request::Rebuild, vec!["second".into()], invalidate), false)?;
    equal(queue.schedule(changes(), vec![], invalidate), false)?;
    equal(invalidations.get(), 2)?;
    let combined = queue.next.take().ok_or("Missing rebuild")?;
    equal((combined.scan, combined.rebuild, combined.ids.len()), (true, true, 2))?;
    equal(combined.priority, ["first".to_owned(), "second".to_owned()].into())?;
    equal(queue.schedule(Request::Live(None), vec![], invalidate), false)?;
    let inventory = queue.next.take().ok_or("Missing inventory")?;
    equal((inventory.scan, inventory.rebuild, invalidations.get()), (true, false, 2))
  }

  #[test]
  fn failure_details_are_bounded_but_every_failed_session_can_be_retried() -> TestResult {
    let mut run = Run::new(None);
    let mut queue = Queue::default();
    for id in 0..22 {
      run.fail(&id.to_string(), "unreadable");
      run.fail(&id.to_string(), "duplicate");
    }
    let remaining = (Source::Cli, PathBuf::from("3.jsonl"), "missing".to_owned());
    run.failures.extend([
      ("2".into(), (Source::Cli, PathBuf::from("2.jsonl"), "invalid".into())),
      ("3".into(), remaining.clone()),
    ]);
    equal((run.state.failed, run.state.errors.len()), (22, 20))?;
    equal(run.state.errors.last().map(String::as_str), Some("19 \u{b7} unreadable"))?;
    let scan = Work {
      scan: true,
      ..Work::default()
    };
    queue.finish(&scan, &mut run, Ok(IndexStats::default()));
    equal((queue.state.phase, queue.state.failed), ("Needs attention", 22))?;
    equal(queue.schedule(Request::Retry, vec![], || {}), true)?;
    let retry = queue.next.take().ok_or("No retry scheduled")?;
    equal((retry.scan, retry.rebuild), (false, false))?;
    equal(&retry.ids, &(0..22).map(|id| id.to_string()).collect::<HashSet<_>>())?;
    queue.finish(&retry, &mut Run::new(None), Err("database busy".into()));
    equal((queue.state.phase, queue.state.failed), ("Failed", 22))?;
    equal(queue.state.errors.as_slice(), ["database busy"])?;
    equal(&queue.failed, &retry.ids)?;
    equal(queue.failures.len(), 2)?;
    let one = Work {
      ids: ["2".into()].into(),
      ..Work::default()
    };
    queue.finish(&one, &mut Run::new(None), Ok(IndexStats::default()));
    equal((queue.state.phase, queue.state.failed), ("Needs attention", 21))?;
    equal(queue.failed.contains("2"), false)?;
    equal(&queue.failures, &Failures::from([("3".into(), remaining)]))?;
    queue.finish(&scan, &mut Run::new(None), Err("read failed".into()));
    equal((queue.state.phase, queue.state.failed), ("Failed", 21))?;
    queue.finish(&scan, &mut Run::new(None), Ok(IndexStats::default()));
    equal((queue.state.phase, queue.state.failed), ("Up to date", 0))?;
    equal(queue.failures.is_empty(), true)?;
    equal(queue.history.len(), 5)?;
    equal(queue.history.get(1).map(|state| state.phase), Some("Failed"))
  }

  #[cfg(unix)]
  #[test]
  fn routine_reports_wait_200_ms_after_the_last_delivery_including_forced_updates() -> TestResult {
    in_test_home(|_| {
      let sent = Mutex::new(Vec::new());
      let notify = |state: &Progress| sent.lock().push((state.phase, state.elapsed_ms));
      let mut run = Run::new(Some(&notify));
      for (ms, phase, force) in [
        (0, "Initial", false),
        (199, "Waiting", false),
        (200, "Reading", false),
        (201, "Writing", true),
        (400, "Checking", false),
        (401, "Last", false),
      ] {
        let now = run.start.checked_add(Duration::from_millis(ms)).ok_or("Invalid clock")?;
        run.publish_at(phase, force, now);
      }
      equal(sent.into_inner(), [
        ("Initial", 0),
        ("Reading", 200),
        ("Writing", 201),
        ("Last", 401),
      ])?;
      let (state, history) = index_status(None);
      equal((state.phase, state.elapsed_ms, history.len()), ("Last", 401, 0))
    })
  }

  #[cfg(unix)]
  #[test]
  fn paused_readers_resume_only_after_the_desktop_releases_them() -> TestResult {
    use std::sync::mpsc::RecvTimeoutError;
    use std::sync::mpsc::channel;
    use std::thread;

    in_test_home(|_| {
      equal(index_status(Some(true)).0.paused, true)?;
      let (sender, receiver) = channel();
      let worker = thread::spawn(move || {
        let _started = sender.send("starting");
        wait();
        let _completed = sender.send("resumed");
      });
      let start = receiver.recv_timeout(Duration::from_secs(2));
      let paused = receiver.recv_timeout(Duration::from_millis(50));
      let resumed = index_status(Some(false)).0;
      let completion = receiver.recv_timeout(Duration::from_secs(2));
      let _cleanup = RESUME.notify_all();
      worker.join().map_err(|_panic| "Reader failed")?;
      equal(start?, "starting")?;
      equal(paused, Err(RecvTimeoutError::Timeout))?;
      equal(resumed.paused, false)?;
      equal(completion?, "resumed")
    })
  }

  #[cfg(unix)]
  #[test]
  fn changes_arriving_during_discovery_run_before_the_writer_reports_idle() -> TestResult {
    use serde_json::json;

    use crate::backend::test_support::write_unified;
    let sent = Mutex::new(Vec::new());
    let scheduled = Cell::new(None);
    let submit = |request| QUEUE.lock().schedule(request, vec![], || {});
    let notify = |state: &Progress| {
      if state.phase == "Discovery" && scheduled.get().is_none() {
        let request = Request::Live(Some(vec!["live".into()]));
        scheduled.set(Some(submit(request)));
      }
      sent.lock().push((state.phase, state.active, state.pending));
    };
    in_test_home(|_| {
      let roots = paths::resolve();
      write_unified(&roots.cli_v3_sessions_dir.join("ws/sess_live"), &json!({"id":"live"}), &[
        json!({"type":"user","content":"searchable"}),
      ])?;
      equal(submit(Request::Refresh), true)?;
      drain(&notify);
      equal(scheduled.get(), Some(false))?;
      let (state, history) = index_status(None);
      equal((state.active, state.pending, history.len()), (false, 0, 2))?;
      equal(history.front().map(|pass| (pass.unchanged, pass.added)), Some((1, 0)))?;
      equal(
        history.back().map(|pass| (pass.added, pass.active, pass.pending)),
        Some((1, true, 1)),
      )?;
      equal(state.stats.map(|stats| stats.message_count), Some(1))?;
      let reports = sent.lock();
      equal(reports.contains(&("Preparing readers", true, 1)), true)?;
      equal(reports.last(), Some(&("Up to date", false, 0)))
    })
  }
}

//! Share one generation of session headers and reconciled workflows across readers.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fs;
use std::mem;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::OnceLock;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use parking_lot::Mutex;

use super::cli::CliSessionMeta;
use super::ide;
use super::paths::Paths;
use super::types::SessionSummary;
use super::types::Source;
use super::types::WorkflowRun;
use super::types::Workspace;
use super::workflow::load_workflow_runs;
use crate::backend::parallel;

/// Header identity and its position in the corresponding collection.
struct Header {
  /// Size and modification time of the source header.
  stamp: (u64, SystemTime),
  /// Index within CLI or IDE headers.
  index: usize,
}

/// Immutable collections with separately initialized usage and workflow data.
#[derive(Default)]
pub(in crate::backend) struct Catalog {
  /// Legacy headers precede unified headers for duplicate ID resolution.
  pub(in crate::backend) cli: Vec<CliSessionMeta>,
  /// Existing legacy and unified session headers that failed to load.
  pub(super) invalid_cli_headers: usize,
  /// IDE session lists in directory order.
  pub(in crate::backend) ide: Vec<Workspace>,
  /// First matching CLI header for transcript requests.
  ids: HashMap<String, usize>,
  /// Header positions by workspace for scoped dashboards.
  workspaces: HashMap<String, Vec<usize>>,
  /// Source file identities from the last successful parse.
  headers: HashMap<PathBuf, Header>,
  /// Each run is paired with its resolved workspace.
  workflows: OnceLock<Vec<(String, WorkflowRun)>>,
}

/// Read each directory once, keeping the existing legacy-first order.
#[allow(
  clippy::single_call_fn,
  reason = "Discovery defines the eligible file layouts before any parallel parsing."
)]
fn discover(paths: &Paths) -> Vec<(Source, PathBuf)> {
  let entries = |root: &Path| fs::read_dir(root).into_iter().flatten().flatten().map(|entry| entry.path());
  let mut files: Vec<_> = entries(&paths.cli_sessions_dir)
    .filter(|file| file.extension().is_some_and(|ext| ext == "json"))
    .map(|file| (Source::Cli, file))
    .collect();
  for workspace in entries(&paths.cli_v3_sessions_dir) {
    if workspace == paths.cli_sessions_dir || !workspace.is_dir() {
      continue;
    }
    files.extend(
      entries(&workspace)
        .filter(|path| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("sess_")) && path.is_dir())
        .map(|path| (Source::Unified, path.join("session.json"))),
    );
  }
  files.extend(
    entries(&paths.sessions_dir)
      .filter(|path| path.is_dir())
      .map(|path| (Source::Ide, path.join("sessions.json"))),
  );
  files
}

/// Keep the parser-specific result until it can be placed in discovery order.
enum Parsed {
  /// IDE workspace with its list of sessions.
  Ide(Workspace),
  /// One legacy or unified header.
  Cli(Box<CliSessionMeta>),
}

impl Parsed {
  /// Header reuse never carries over usage derived from a different trace generation.
  #[allow(
    clippy::single_call_fn,
    reason = "Header freshness is checked independently of trace usage and workflow state."
  )]
  fn load(source: Source, file: &Path, prior: Option<(&Catalog, usize)>) -> Option<Self> {
    if source == Source::Ide {
      return prior
        .and_then(|(old, index)| old.ide.get(index).cloned())
        .or_else(|| ide::read_workspace(file.parent()?))
        .map(Self::Ide);
    }
    let mut header = prior.and_then(|(old, index)| old.cli.get(index).cloned()).or_else(|| {
      if source == Source::Cli {
        CliSessionMeta::legacy(file).map(|pair| pair.0)
      } else {
        CliSessionMeta::unified(file.parent()?)
      }
    })?;
    if source == Source::Unified {
      header.usage = OnceLock::new();
    }
    (!header.session_id.is_empty()).then_some(Self::Cli(Box::new(header)))
  }
}

impl Catalog {
  /// Revalidate only header files. Usage has a separate trace fingerprint.
  #[allow(
    clippy::single_call_fn,
    reason = "Each generation publishes its lookup indexes together with the parsed headers."
  )]
  fn scan(paths: &Paths, previous: Option<&Self>) -> Self {
    let files = discover(paths);
    let parsed = parallel::map(&files, |entry| {
      let file = &entry.1;
      let metadata = fs::metadata(file).ok()?;
      let stamp = (metadata.len(), metadata.modified().ok()?);
      let matching = previous.and_then(|prior| {
        let header = prior.headers.get(file)?;
        (header.stamp == stamp).then_some((prior, header.index))
      });
      Some((Parsed::load(entry.0, file, matching)?, stamp))
    });
    let mut snapshot = Self::default();
    for ((source, file), result) in files.into_iter().zip(parsed) {
      let Some((contents, stamp)) = result else {
        let invalid = source != Source::Ide && file.is_file();
        snapshot.invalid_cli_headers = snapshot.invalid_cli_headers.saturating_add(usize::from(invalid));
        continue;
      };
      let index = match contents {
        Parsed::Ide(group) => {
          let pos = snapshot.ide.len();
          snapshot.ide.push(group);
          pos
        }
        Parsed::Cli(session) => {
          let pos = snapshot.cli.len();
          snapshot.cli.push(*session);
          pos
        }
      };
      snapshot.headers.extend([(file, Header {
        stamp,
        index,
      })]);
    }
    for (pos, session) in snapshot.cli.iter().enumerate() {
      if let Entry::Vacant(key) = snapshot.ids.entry(session.session_id.clone()) {
        let _position = key.insert(pos);
        snapshot.workspaces.entry(session.cwd.clone()).or_default().push(pos);
      }
    }
    snapshot
  }

  /// The reader, index, and reports must agree on the one header that owns each session ID.
  pub(in crate::backend) fn distinct(&self) -> impl Iterator<Item = &CliSessionMeta> {
    self
      .cli
      .iter()
      .enumerate()
      .filter_map(|(position, session)| (self.ids.get(&session.session_id) == Some(&position)).then_some(session))
  }

  /// Lookup uses the first header across both CLI formats.
  pub(in crate::backend) fn find(&self, id: &str) -> Option<&CliSessionMeta> {
    self.cli.get(*self.ids.get(id)?)
  }

  /// Resolve the header associated with one changed CLI trace.
  pub(super) fn owner(&self, file: &Path) -> Option<&CliSessionMeta> {
    let directory = file.parent()?;
    let folder = if directory.file_name()? == "sub-executions" {
      directory.parent()?
    } else {
      directory
    };
    let header = folder.join("session.json");
    let entry = self
      .headers
      .get(&header)
      .or_else(|| self.headers.get(&file.with_extension("json")))?;
    self.cli.get(entry.index)
  }

  /// Apply workspace selection before opening traces.
  #[allow(
    clippy::single_call_fn,
    reason = "Workspace membership is indexed when the catalog is constructed."
  )]
  pub(super) fn selected(&self, path: Option<&str>) -> Vec<&CliSessionMeta> {
    path.map_or_else(
      || self.distinct().collect(),
      |key| {
        self
          .workspaces
          .get(key)
          .into_iter()
          .flatten()
          .filter_map(|&pos| self.cli.get(pos))
          .collect()
      },
    )
  }

  /// Resolve untagged and orphaned steps once, after all headers are available.
  pub(super) fn runs(&self, paths: &Paths) -> &[(String, WorkflowRun)] {
    self.workflows.get_or_init(|| load_workflow_runs(paths, &self.cli))
  }
  /// Group the same snapshot that supplies the desktop metrics.
  pub(super) fn groups(&self, paths: &Paths) -> Vec<Workspace> {
    let snapshot = self;
    let mut groups: HashMap<_, Group<'_>> = HashMap::new();
    for entry in snapshot.runs(paths) {
      groups
        .entry((Source::Unified, entry.0.as_str()))
        .or_default()
        .workflows
        .push(entry.1.clone());
    }
    for session in snapshot.distinct() {
      let source = Source::for_cli_version(session.version);
      let path = if session.cwd.is_empty() {
        "(unknown)"
      } else {
        session.cwd.as_str()
      };
      groups.entry((source, path)).or_default().headers.push(session);
    }
    let mut result = snapshot.ide.clone();
    let mut cli: Vec<_> = groups
      .into_iter()
      .map(|((source, path), mut group)| {
        group.headers.sort_by_key(|session| Reverse(session.updated_at));
        group.workflows.sort_by_key(|run| Reverse(run.last_activity_at));
        Workspace {
          id: workspace_key(source, path),
          source,
          name: path.rsplit('/').find(|part| !part.is_empty()).unwrap_or(path).to_owned(),
          path: path.to_owned(),
          session_count: group.headers.len(),
          sessions: group
            .headers
            .into_iter()
            .map(|session| SessionSummary {
              date: session.activity(),
              id: session.session_id.clone(),
              title: session.title.clone(),
              source,
              workflow_id: session.workflow.as_ref().map(|step| step.workflow_id.clone()),
            })
            .collect(),
          workflows: group.workflows,
        }
      })
      .collect();
    cli.sort_by_key(|workspace| Reverse(workspace.session_count));
    result.extend(cli);
    result
  }
}

/// Use the same original workspace key for listing, indexing, and scoped reads.
pub(in crate::backend) fn workspace_key(source: Source, path: &str) -> String {
  let key = if path.is_empty() { "(unknown)" } else { path };
  format!("{}:{}", source.as_str(), URL_SAFE_NO_PAD.encode(key))
}

/// Per-source workspace contents before sorting and building the sidebar response.
#[derive(Default)]
struct Group<'a> {
  /// Shared session headers from one generation.
  headers:   Vec<&'a CliSessionMeta>,
  /// Runs can exist even without a remaining session.
  workflows: Vec<WorkflowRun>,
}

/// Build the whole sidebar from one generation, even if a refresh starts during grouping.
#[allow(
  clippy::single_call_fn,
  reason = "Sidebar grouping combines IDE headers, both CLI formats, and workflows without sessions."
)]
pub(in crate::backend) fn workspaces(paths: &Paths) -> Vec<Workspace> {
  let snapshot = get(paths);
  snapshot.groups(paths)
}

/// Concurrent readers wait on their generation without locking other roots.
#[derive(Default)]
struct Generation {
  /// Completion time and published result.
  loaded:   OnceLock<(Instant, Arc<Catalog>)>,
  /// Transfer the last completed generation to the next initializer.
  previous: Mutex<Option<Arc<Catalog>>>,
}

impl Generation {
  /// Detach an in-flight scan without letting it replace a fresher generation.
  fn renew(slot: &mut Arc<Self>) {
    let old = mem::take(slot);
    *slot.previous.lock() = old.loaded.get().map(|pair| Arc::clone(&pair.1));
  }
  /// Expiration is relative to completion, so a slow scan is never itself stale.
  fn expired(&self, now: Instant) -> bool {
    self
      .loaded
      .get()
      .is_some_and(|pair| now.duration_since(pair.0) >= Duration::from_secs(30))
  }
}

/// Roots are part of the key, including distinct legacy and unified directories.
type Roots = HashMap<Paths, Arc<Generation>>;

/// Only swaps of the generation handle require the global lock.
static CACHE: LazyLock<Mutex<Roots>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Force a new generation even within the automatic refresh interval.
pub(in crate::backend) fn invalidate(paths: &Paths) {
  if let Some(slot) = CACHE.lock().get_mut(paths) {
    Generation::renew(slot);
  }
}

/// A failed initializer leaves its slot available for the next caller.
pub(in crate::backend) fn get(paths: &Paths) -> Arc<Catalog> {
  let mut cache = CACHE.lock();
  let slot = cache.entry(paths.clone()).or_default();
  if slot.expired(Instant::now()) {
    Generation::renew(slot);
  }
  let generation = Arc::clone(slot);
  drop(cache);
  let result = generation.loaded.get_or_init(|| {
    let prior = generation.previous.lock().take();
    let snapshot = Arc::new(Catalog::scan(paths, prior.as_deref()));
    (Instant::now(), snapshot)
  });
  Arc::clone(&result.1)
}

#[cfg(test)]
mod tests {
  use std::slice;
  use std::thread;

  use serde_json::json;

  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  use crate::backend::test_support::session_paths;
  use crate::backend::test_support::write_trace;
  use crate::backend::test_support::write_unified;

  #[test]
  fn expiry_and_storage_roots_define_the_generation() -> TestResult {
    let paths = session_paths();
    let initial = get(&paths);
    let start = Instant::now();
    let generation = Generation {
      loaded:   OnceLock::from((start, Arc::clone(&initial))),
      previous: Mutex::default(),
    };
    for (millis, fresh) in [(0, true), (29_999, true), (30_000, false), (30_001, false)] {
      let now = start.checked_add(Duration::from_millis(millis)).ok_or("invalid cache time")?;
      equal((millis, !generation.expired(now)), (millis, fresh))?;
    }
    let mut other = paths.clone();
    other.cli_sessions_dir.push("different");
    equal(Arc::ptr_eq(&initial, &get(&other)), false)?;
    other.clone_from(&paths);
    other.cli_v3_sessions_dir.push("different");
    equal(Arc::ptr_eq(&initial, &get(&other)), false)
  }

  #[test]
  fn refresh_retries_malformed_headers_and_uses_legacy_first_for_duplicate_ids() -> TestResult {
    let paths = session_paths();
    let directory = paths.cli_v3_sessions_dir.join("ws/sess_other");
    fs::create_dir_all(&directory)?;
    fs::write(directory.join("session.json"), "{")?;
    equal(get(&paths).find("same").is_none(), true)?;
    write_unified(&directory, &json!({"id":"same","title":"Recovered"}), &[])?;
    invalidate(&paths);
    let recovered = get(&paths);
    equal(recovered.find("same").map(|meta| meta.title.as_str()), Some("Recovered"))?;
    fs::create_dir_all(&paths.cli_sessions_dir)?;
    fs::write(
      paths.cli_sessions_dir.join("same.json"),
      r#"{"session_id":"same","title":"Legacy"}"#,
    )?;
    invalidate(&paths);
    let refreshed = get(&paths);
    equal(refreshed.find("same").map(|meta| meta.title.as_str()), Some("Legacy"))?;
    equal(refreshed.cli.len(), 2)?;
    equal(refreshed.selected(None).len(), 1)?;
    equal(refreshed.groups(&paths).iter().map(|ws| ws.sessions.len()).sum::<usize>(), 1)
  }

  #[test]
  fn refresh_reloads_usage_for_reused_headers_and_reindexes_changed_headers() -> TestResult {
    let paths = session_paths();
    let directory = paths.cli_v3_sessions_dir.join("ws/sess_one");
    let header = json!({"id":"one","title":"First","workspacePaths":["/first"]});
    let turn = json!({"type":"turn_start"});
    write_unified(&directory, &header, slice::from_ref(&turn))?;
    let original = get(&paths);
    let session = original.find("one").ok_or("missing original header")?;
    equal(session.usage().turn_count, 1)?;

    write_trace(&directory.join("messages.jsonl"), &[turn.clone(), turn])?;
    invalidate(&paths);
    let refreshed = get(&paths);
    let updated = refreshed.find("one").ok_or("missing reused header")?;
    equal((updated.title.as_str(), updated.usage().turn_count), ("First", 2))?;
    equal(session.usage().turn_count, 1)?;

    let moved = json!({"id":"one","title":"Moved session","workspacePaths":["/second"]});
    fs::write(directory.join("session.json"), serde_json::to_vec(&moved)?)?;
    invalidate(&paths);
    let latest = get(&paths);
    equal(latest.selected(Some("/first")).is_empty(), true)?;
    let selected = latest.selected(Some("/second"));
    let [moved_session] = *selected.as_slice() else {
      return Err("expected one session in the new workspace".into());
    };
    equal(
      (moved_session.session_id.as_str(), moved_session.title.as_str()),
      ("one", "Moved session"),
    )?;
    equal(updated.cwd.as_str(), "/first")
  }

  #[test]
  fn simultaneous_readers_share_headers_and_refresh_does_not_mutate_old_handles() -> TestResult {
    let paths = session_paths();
    let directory = paths.cli_v3_sessions_dir.join("ws/sess_one");
    write_unified(&directory, &json!({"id":"one"}), &[])?;
    let (first, second) = thread::scope(|scope| {
      let reader = scope.spawn(|| get(&paths));
      (get(&paths), reader.join())
    });
    equal(Arc::ptr_eq(&first, &second.map_err(|_panic| "catalog reader failed")?), true)?;
    equal(first.find("one").ok_or("missing header")?.usage.get().is_none(), true)?;
    fs::remove_dir_all(directory)?;
    invalidate(&paths);
    equal(get(&paths).cli.is_empty(), true)?;
    equal(first.find("one").is_some(), true)
  }
}

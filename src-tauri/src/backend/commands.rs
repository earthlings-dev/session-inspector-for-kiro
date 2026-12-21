//! Tauri commands exposed to the desktop views.

use std::io;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use parking_lot::Mutex;
use serde_json::Value;
use serde_json::json;

use crate::backend::analysis::Selection;
use crate::backend::analysis::Window;
use crate::backend::analysis::orchestrator;
use crate::backend::analysis::store::AnalysisRecord;
use crate::backend::parallel::blocking;
use crate::backend::parallel::map;
use crate::backend::search::IndexStats;
use crate::backend::search::SearchFilters;
use crate::backend::search::SearchHit;
use crate::backend::search::SearchResults;
use crate::backend::search::Snippet;
use crate::backend::search::db;
#[cfg(test)]
use crate::backend::search::indexer;
use crate::backend::search::progress;
use crate::backend::search::query;
use crate::backend::sessions::catalog;
use crate::backend::sessions::cli::CliSessionMeta;
use crate::backend::sessions::cli::get_cli_session;
use crate::backend::sessions::cli::get_subagent_trace;
use crate::backend::sessions::dashboard::compute_dashboard;
use crate::backend::sessions::ide::get_ide_session;
use crate::backend::sessions::live;
use crate::backend::sessions::paths;
use crate::backend::sessions::types::DashboardData;
use crate::backend::sessions::types::SessionDetail;
use crate::backend::sessions::types::Source;
use crate::backend::sessions::types::Workspace;

/// Return the changed session metrics and the current project list together.
#[allow(
  clippy::single_call_fn,
  reason = "Tauri supplies the inspect_changes arguments through its generated handler."
)]
#[tauri::command]
pub(super) async fn inspect_changes(
  app: tauri::AppHandle,
  revision: u64,
  force: bool,
  notifications: Option<bool>,
  priority: Option<Vec<String>>,
) -> Result<Option<live::Revision>, String> {
  blocking(move || {
    live::WATCH.lock().desktop(
      &app,
      revision,
      force,
      notifications.unwrap_or_default(),
      priority.unwrap_or_default(),
    )
  })
  .await
}

/// Native operations available to the titlebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowOperation<'a> {
  /// Hide the system titlebar.
  Integrate,
  /// Start moving the window.
  Drag,
  /// Minimize the window.
  Minimize,
  /// Maximize the window.
  Maximize,
  /// Return to the previous window size.
  Restore,
  /// Request a close through the native event handler.
  Close,
  /// Start resizing from the named edge.
  Resize(&'a str),
}

/// Read the current window state before toggling and after each operation except close.
#[allow(
  clippy::single_call_fn,
  reason = "The titlebar tests exercise window operations without opening a desktop window."
)]
fn dispatch_window_action<'a>(
  action: &'a str,
  maximized: impl Fn() -> tauri::Result<bool>,
  apply: impl FnOnce(WindowOperation<'a>) -> tauri::Result<()>,
) -> tauri::Result<bool> {
  let operation = match action {
    "integrate" => WindowOperation::Integrate,
    "drag" => WindowOperation::Drag,
    "minimize" => WindowOperation::Minimize,
    "maximize" => {
      if maximized()? {
        WindowOperation::Restore
      } else {
        WindowOperation::Maximize
      }
    }
    "close" => {
      apply(WindowOperation::Close)?;
      return Ok(false);
    }
    "status" => return maximized(),
    _ => WindowOperation::Resize(
      action
        .strip_prefix("resize-")
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Unknown window action"))?,
    ),
  };
  apply(operation)?;
  maximized()
}

/// Limit desktop window actions to the calling window.
#[allow(
  clippy::single_call_fn,
  clippy::needless_pass_by_value,
  reason = "Tauri supplies the window_action arguments through its generated handler."
)]
#[tauri::command]
pub(super) fn window_action(window: tauri::Window, action: &str) -> Result<bool, String> {
  dispatch_window_action(
    action,
    || window.is_maximized(),
    |operation| match operation {
      WindowOperation::Integrate => window.set_decorations(false),
      WindowOperation::Drag => window.start_dragging(),
      WindowOperation::Minimize => window.minimize(),
      WindowOperation::Maximize => window.maximize(),
      WindowOperation::Restore => window.unmaximize(),
      WindowOperation::Close => window.close(),
      WindowOperation::Resize(edge) => window.start_resize_dragging(serde_json::from_value(Value::String(edge.to_owned()))?),
    },
  )
  .map_err(|error| error.to_string())
}

/// List both legacy and unified workspaces in the sidebar.
#[allow(
  clippy::single_call_fn,
  reason = "The sidebar invokes list_workspaces through Tauri's generated handler."
)]
#[tauri::command]
pub(super) async fn list_workspaces(refresh: Option<bool>) -> Result<Vec<Workspace>, String> {
  blocking(move || {
    let paths = paths::resolve();
    if refresh.unwrap_or_default() {
      catalog::invalidate(&paths);
    }
    Ok(catalog::workspaces(&paths))
  })
  .await
}

/// Select the transcript reader from the workspace prefix.
#[allow(
  clippy::single_call_fn,
  reason = "The transcript view calls get_session_detail through Tauri."
)]
#[tauri::command]
pub(super) async fn get_session_detail(workspace_id: String, session_id: String) -> Result<SessionDetail, String> {
  blocking(move || {
    let paths = paths::resolve();
    // Both legacy CLI (v2) and Unified (v3) sessions are parsed by the
    // CLI-family loader, which locates the session by id across formats.
    if workspace_id.starts_with("cli:") || workspace_id.starts_with("unified:") {
      get_cli_session(&paths, &catalog::get(&paths), &session_id)
    } else {
      let raw_id = workspace_id.strip_prefix("ide:").unwrap_or(&workspace_id);
      get_ide_session(&paths, raw_id, &session_id)
    }
  })
  .await
}

/// Load a subagent transcript on demand when the user expands its action.
#[allow(
  clippy::single_call_fn,
  reason = "Expanding a subagent invokes get_subagent_session separately from the parent transcript."
)]
#[tauri::command]
pub(super) async fn get_subagent_session(session_id: String, sub_session_id: String) -> Result<SessionDetail, String> {
  blocking(move || {
    let mut detail = get_subagent_trace(&paths::resolve(), &session_id, &sub_session_id)?;
    super::reader::annotate(&mut detail.history);
    Ok(detail)
  })
  .await
}

/// Aggregate usage across every session source.
#[allow(
  clippy::single_call_fn,
  reason = "The global dashboard requests get_dashboard without filters through Tauri."
)]
#[tauri::command]
pub(super) async fn get_dashboard() -> Result<DashboardData, String> {
  blocking(|| Ok(compute_dashboard(&paths::resolve(), None, None))).await
}

/// Dashboard scoped to Unified (shared IDE+CLI format) sessions only.
#[allow(
  clippy::single_call_fn,
  reason = "The unified dashboard has its own get_unified_dashboard IPC endpoint."
)]
#[tauri::command]
pub(super) async fn get_unified_dashboard() -> Result<DashboardData, String> {
  blocking(|| Ok(compute_dashboard(&paths::resolve(), None, Some(Source::Unified)))).await
}

/// Per-workspace dashboard, scoped to a single workspace path (covers IDE and
/// CLI-family sessions for that path). Pass `source: "unified"` to further
/// restrict it to Unified sessions only.
#[allow(
  clippy::single_call_fn,
  reason = "The workspace view supplies its path to get_workspace_dashboard through Tauri."
)]
#[tauri::command]
pub(super) async fn get_workspace_dashboard(path: String, source: Option<String>) -> Result<DashboardData, String> {
  blocking(move || {
    let paths = paths::resolve();
    let source_filter = source.and_then(|name| {
      [Source::Ide, Source::Cli, Source::Unified]
        .into_iter()
        .find(|candidate| candidate.as_str() == name)
    });
    Ok(compute_dashboard(&paths, Some(&path), source_filter))
  })
  .await
}

/// Run a headless Kiro analysis of the user's session history over `window`
/// ("day" | "week" | "month"). Spawns kiro-cli with a generated agent that
/// exposes this binary as a read-only stats MCP server, persists the resulting
/// HTML report, and returns its stored record. Blocks until kiro-cli finishes,
/// so callers should treat it as a long-running command.
#[allow(
  clippy::single_call_fn,
  reason = "The desktop invokes run_analysis asynchronously and expects a stored report record."
)]
#[tauri::command]
pub(super) async fn run_analysis(
  window: String,
  voice: Option<String>,
  cli_path: Option<String>,
  selection: Option<Selection>,
) -> Result<AnalysisRecord, String> {
  if let Some(scope) = selection {
    return blocking(move || orchestrator::selected(&scope, voice.as_deref(), cli_path.as_deref())).await;
  }
  let win = Window::parse(&window).ok_or_else(|| format!("invalid window: {window} (use day|week|month)"))?;
  blocking(move || orchestrator::run(win, voice.as_deref(), cli_path.as_deref())).await
}

/// A caller may send IDs directly or reuse the selection registered for this view.
#[derive(serde::Deserialize)]
#[serde(untagged)]
pub(super) enum SearchScope {
  /// Original search request with IDs and half-open time bounds.
  Direct(Vec<String>, [i64; 2]),
  /// Opaque handle returned by the scope registration command.
  Cached(u64),
}

/// Reject stale handles after a filter change.
type Registered = (u64, String, [i64; 2]);
/// Keep one bounded registration for the desktop search view.
static SCOPE: Mutex<Option<Registered>> = Mutex::new(None);
/// A new view can retire a query while SQLite is computing rank.
static SEARCH: Mutex<Option<rusqlite::InterruptHandle>> = Mutex::new(None);
/// Cancel file scans between independent reads.
static EPOCH: AtomicU64 = AtomicU64::new(0);

/// Store the serialized selection once per filter change.
#[allow(
  clippy::single_call_fn,
  reason = "Tauri registers this command for repeated search scope changes."
)]
#[tauri::command]
pub(super) fn register_search_scope(ids: Vec<String>, bounds: [i64; 2]) -> Result<u64, String> {
  let encoded = serde_json::to_string(&ids).map_err(|error| error.to_string())?;
  drop(ids);
  let mut cached = SCOPE.lock();
  let key = cached.as_ref().map_or(1, |record| record.0.saturating_add(1));
  *cached = Some((key, encoded, bounds));
  drop(cached);
  Ok(key)
}

/// Abandon stale work when the term, role, selection, or page changes.
#[allow(
  clippy::single_call_fn,
  reason = "The search view invokes cancellation independently of the next request."
)]
#[tauri::command]
pub(super) fn cancel_search() {
  let _previous = EPOCH.fetch_add(1, Ordering::Relaxed);
  let previous = SEARCH.lock().take();
  if let Some(handle) = previous {
    handle.interrupt();
  }
}

/// Free-text search across indexed sessions. Results are grouped per session
/// with highlighted snippets and ranked by BM25. Sessions deleted from disk
/// after indexing remain searchable (flagged `onDisk: false`).
#[allow(
  clippy::single_call_fn,
  reason = "The search view invokes search_sessions with filters and paging arguments."
)]
#[tauri::command]
pub(super) async fn search_sessions(
  query: String,
  scope: Option<SearchScope>,
  role: Option<String>,
  source: Option<String>,
  workspace_path: Option<String>,
  limit: Option<u32>,
  offset: Option<u32>,
) -> Result<SearchResults, String> {
  let epoch = EPOCH.load(Ordering::Relaxed);
  blocking(move || {
    let (ids, interval) = match scope {
      None => (None, None),
      Some(SearchScope::Direct(ids, bounds)) => (Some(serde_json::to_string(&ids).map_err(|error| error.to_string())?), Some(bounds)),
      Some(SearchScope::Cached(key)) => {
        let record = SCOPE
          .lock()
          .clone()
          .filter(|record| record.0 == key)
          .ok_or("The search scope changed")?;
        (Some(record.1), Some(record.2))
      }
    };
    let filters = SearchFilters {
      interval,
      ids,
      role,
      source,
      workspace_path,
    };
    let conn = db::open()?;
    let mut handle = SEARCH.lock();
    if epoch != EPOCH.load(Ordering::Relaxed) {
      return Ok(SearchResults::default());
    }
    *handle = Some(conn.get_interrupt_handle());
    drop(handle);
    query::search(&conn, &query, &filters, limit.unwrap_or(50), offset.unwrap_or(0))
  })
  .await
}

/// Incrementally bring the search index up to date, or fully rebuild it when
/// `full` is true. The queue publishes progress and committed statistics.
#[allow(
  clippy::single_call_fn,
  reason = "The reindex_sessions IPC endpoint runs indexing off the UI thread."
)]
#[tauri::command]
pub(super) fn reindex_sessions(app: tauri::AppHandle, full: Option<bool>, retry: Option<bool>, priority: Option<Vec<String>>) {
  let request = if full.unwrap_or_default() {
    progress::Request::Rebuild
  } else if retry.unwrap_or_default() {
    progress::Request::Retry
  } else {
    progress::Request::Refresh
  };
  progress::enqueue(app, request, priority.unwrap_or_default());
}

/// Current search index statistics (session/message counts, last-indexed time).
#[allow(
  clippy::single_call_fn,
  reason = "The search view calls search_index_stats without starting an indexing pass."
)]
#[tauri::command]
pub(super) async fn search_index_stats() -> Result<IndexStats, String> {
  blocking(|| query::index_stats(&db::open()?)).await
}

/// Keep only the first three matching operation names.
#[allow(
  clippy::single_call_fn,
  reason = "Tool search never copies argument text into a result."
)]
fn tool_matches(session: &SessionDetail, selection: &Selection, fallback: i64, term: &str) -> Option<(Vec<Snippet>, u32)> {
  let mut snippets = Vec::new();
  let mut count = 0_u32;
  for (position, msg) in session.history.iter().enumerate() {
    if !(selection.from..selection.to).contains(&msg.at.unwrap_or(fallback)) {
      continue;
    }
    for action in &msg.actions {
      if !selection.includes_action(action) {
        continue;
      }
      let name = action.raw_tool_name.as_ref().unwrap_or(&action.kind);
      if !(name.to_lowercase().contains(term)
        || action
          .input
          .as_ref()
          .is_some_and(|input| input.to_string().to_lowercase().contains(term)))
      {
        continue;
      }
      count = count.saturating_add(1);
      if snippets.len() < 3 {
        snippets.push(Snippet {
          position: i64::try_from(position).ok()?,
          role:     "tool".into(),
          text:     name.clone(),
        });
      }
    }
  }

  Some((snippets, count))
}

/// Inspect selected tool calls on demand without copying arguments into the search database.
#[allow(
  clippy::single_call_fn,
  reason = "Tauri supplies the search_tools arguments through its generated handler."
)]
#[tauri::command]
pub(super) async fn search_tools(query: String, selection: Selection, limit: usize, offset: usize) -> Result<SearchResults, String> {
  let epoch = EPOCH.load(Ordering::Relaxed);
  blocking(move || {
    let paths = paths::resolve();
    let term = query.trim().to_lowercase();
    if term.is_empty() {
      return Ok(SearchResults::default());
    }
    let pairs: Vec<_> = selection.sessions.iter().collect();
    let snapshot = catalog::get(&paths);
    let matches = map(&pairs, |pair| {
      if epoch != EPOCH.load(Ordering::Relaxed) {
        return None;
      }
      let (id, workspace) = *pair;
      let session = live::detail(&paths, &snapshot, workspace, id).ok()?;
      let fallback = snapshot.find(id).map_or(session.facts.created, CliSessionMeta::activity);
      let (snippets, count) = tool_matches(&session, &selection, fallback, &term)?;
      (!snippets.is_empty()).then(|| SearchHit {
        session_id: id.clone(),
        workspace_id: workspace.clone(),
        workspace_path: session.workspace_path,
        source: session.source.as_str().into(),
        title: session.title,
        model: session.model,
        date: fallback,
        on_disk: true,
        score: 0.0,
        match_count: count,
        snippets,
      })
    });
    let total = u32::try_from(matches.iter().flatten().count()).unwrap_or(u32::MAX);
    Ok(SearchResults {
      total,
      query,
      hits: matches.into_iter().flatten().skip(offset).take(limit.min(100)).collect(),
    })
  })
  .await
}

/// Archived text remains searchable without a live session file.
#[allow(
  clippy::single_call_fn,
  reason = "Tauri supplies the archived_sessions arguments through its generated handler."
)]
#[tauri::command]
pub(super) async fn archived_sessions() -> Result<Vec<Value>, String> {
  blocking(|| {
    let conn = db::open()?;
    let mut statement = conn
      .prepare("SELECT session_id,workspace_id,workspace_path,title,source,model,date,message_count FROM sessions WHERE on_disk=0")
      .map_err(|error| error.to_string())?;
    statement
      .query_map([], |row| {
        Ok(json!({
          "id":row.get::<_,String>(0)?,"workspaceId":row.get::<_,Option<String>>(1)?.unwrap_or_default(),
          "path":row.get::<_,Option<String>>(2)?.unwrap_or_default(),"title":row.get::<_,Option<String>>(3)?.unwrap_or_default(),
          "source":row.get::<_,String>(4)?,"model":row.get::<_,Option<String>>(5)?.unwrap_or_default(),
          "date":row.get::<_,Option<i64>>(6)?.unwrap_or_default(),"messageCount":row.get::<_,i64>(7)?
        }))
      })
      .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
      .map_err(|error| error.to_string())
  })
  .await
}

#[cfg(test)]
mod titlebar_tests {
  use std::cell::Cell;

  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;

  #[test]
  fn titlebar_actions_apply_once_and_report_the_resulting_window_state() -> TestResult {
    let maximized = Cell::new(false);
    let closed = Cell::new(false);
    let status = || {
      if closed.get() {
        return Err(io::Error::other("read a closed window").into());
      }
      Ok(maximized.get())
    };
    for (name, expected, state) in [
      ("integrate", Some(WindowOperation::Integrate), false),
      ("drag", Some(WindowOperation::Drag), false),
      ("resize-NorthWest", Some(WindowOperation::Resize("NorthWest")), false),
      ("maximize", Some(WindowOperation::Maximize), true),
      ("status", None, true),
      ("maximize", Some(WindowOperation::Restore), false),
      ("minimize", Some(WindowOperation::Minimize), false),
      ("close", Some(WindowOperation::Close), false),
    ] {
      let mut applied = None;
      let result = dispatch_window_action(name, status, |operation| {
        applied = Some(operation);
        closed.set(operation == WindowOperation::Close);
        maximized.set(operation == WindowOperation::Maximize);
        Ok(())
      })?;
      equal((name, applied, result), (name, expected, state))?;
    }
    equal(dispatch_window_action("unknown", || Ok(true), |_| Ok(())).is_err(), true)
  }
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
  use std::fs;

  use serde_json::json;
  use tauri::async_runtime::block_on;

  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  use crate::backend::test_support::in_test_home;
  use crate::backend::test_support::write_ide;
  use crate::backend::test_support::write_unified;

  #[test]
  fn dashboard_commands_apply_both_source_and_path_to_sessions_and_workflows() -> TestResult {
    in_test_home(|_| {
      let locations = paths::resolve();
      write_ide(
        &locations,
        "L3Byb2o",
        1000,
        &json!({"sessionId":"editor","workspaceDirectory":"/proj"}),
      )?;
      fs::create_dir_all(&locations.cli_sessions_dir)?;
      fs::write(locations.cli_sessions_dir.join("old.json"), r#"{"session_id":"old","cwd":"/proj"}"#)?;
      for (id, path) in [("sess_new", "/proj"), ("sess_other", "/other")] {
        let header = json!({
          "id":id, "workspacePaths":[path], "createdAt":"1970-01-01T00:00:02Z",
          "_meta":{"kiro":{"workflow":{"workflowId":id,"nodeId":"step"}}}
        });
        write_unified(&locations.cli_v3_sessions_dir.join("ws").join(id), &header, &[])?;
      }
      for (workspace, id, source) in [
        ("ide:L3Byb2o", "editor", Source::Ide),
        ("cli:L3Byb2o", "old", Source::Cli),
        ("unified:L3Byb2o", "sess_new", Source::Unified),
      ] {
        let detail = block_on(get_session_detail(workspace.into(), id.into()))?;
        equal(detail.session_id, id)?;
        equal(detail.source, source)?;
      }
      let scoped = |path: &str, source: Option<&str>| block_on(get_workspace_dashboard(path.into(), source.map(str::to_owned)));
      for (dashboard, sessions, workflows) in [
        (block_on(get_dashboard())?, 4, 2),
        (block_on(get_unified_dashboard())?, 2, 2),
        (scoped("/proj", None)?, 3, 1),
        (scoped("/proj", Some("unified"))?, 1, 1),
        (scoped("/proj", Some("ide"))?, 1, 0),
        (scoped("/proj", Some("cli"))?, 1, 0),
        (scoped("/missing", None)?, 0, 0),
      ] {
        let payload = serde_json::to_value(dashboard)?;
        equal(payload.get("totalSessions"), Some(&json!(sessions)))?;
        equal(payload.get("totalWorkflows"), Some(&json!(workflows)))?;
      }
      Ok(())
    })
  }

  #[test]
  fn tool_search_counts_all_matches_but_returns_only_three_names_in_scope() -> TestResult {
    in_test_home(|_| {
      let locations = paths::resolve();
      write_ide(&locations, "project", 100, &json!({"sessionId":"quiet","history":[]}))?;
      let directory = locations.cli_v3_sessions_dir.join("ws/sess_calls");
      write_unified(&directory, &json!({"id":"sess_calls","workspacePaths":["/proj"]}), &[])?;
      let records = [
        (9, "FindEarly", ""),
        (10, "FindFile", ""),
        (12, "shell", "private FIND argument"),
        (13, "skip", "no match"),
        (14, "FindLine", ""),
        (16, "findMore", "find"),
        (20, "FindLate", ""),
      ]
      .map(|(timestamp, name, argument)| {
        json!({
          "timestamp":timestamp,
          "payload":{"type":"tool_call","executionId":name,"toolName":name,"args":{"command":argument}}
        })
        .to_string()
      });
      fs::write(directory.join("messages.jsonl"), records.join("\n"))?;
      let selection = Selection {
        hidden_results: Vec::new(),
        from:           10,
        to:             20,
        label:          "Sample".into(),
        sessions:       [
          ("sess_calls".into(), "unified:L3Byb2o".into()),
          ("quiet".into(), "ide:project".into()),
        ]
        .into(),
      };
      let results = block_on(search_tools("  FiNd ".into(), selection, 10, 0))?;
      let [ref hit] = *results.hits.as_slice() else {
        return Err("expected only the session with matching calls".into());
      };
      equal((results.total, hit.session_id.as_str(), hit.match_count), (1, "sess_calls", 4))?;
      equal(
        hit
          .snippets
          .iter()
          .map(|snippet| (snippet.position, snippet.role.as_str(), snippet.text.as_str()))
          .collect::<Vec<_>>(),
        [(1, "tool", "FindFile"), (2, "tool", "shell"), (4, "tool", "FindLine")],
      )
    })
  }

  #[test]
  fn cancellation_interrupts_an_active_cursor_and_retires_pending_scans() -> TestResult {
    in_test_home(|_| {
      let conn = rusqlite::Connection::open_in_memory()?;
      let mut statement = conn.prepare("SELECT 1 UNION ALL SELECT 2")?;
      let mut rows = statement.query([])?;
      equal(rows.next()?.ok_or("Missing first row")?.get::<_, i64>(0)?, 1)?;
      *SEARCH.lock() = Some(conn.get_interrupt_handle());
      let previous = EPOCH.load(Ordering::Relaxed);
      cancel_search();
      equal(EPOCH.load(Ordering::Relaxed), previous.saturating_add(1))?;
      equal(SEARCH.lock().is_none(), true)?;
      equal(
        rows.next().err().and_then(|error| error.sqlite_error_code()),
        Some(rusqlite::ErrorCode::OperationInterrupted),
      )
    })
  }

  #[test]
  fn search_commands_report_the_indexed_transcript_across_connections() -> TestResult {
    in_test_home(|_| {
      let locations = paths::resolve();
      let directory = locations.cli_v3_sessions_dir.join("ws/sess_search");
      write_unified(&directory, &json!({"id":"sess_search","workspacePaths":["/proj"]}), &[
        json!({"type":"user","content":"search needle"}),
        json!({"type":"assistant","content":"found it"}),
      ])?;
      equal(block_on(search_index_stats())?.session_count, 0)?;
      let updated = indexer::refresh(&locations, false)?;
      let stats = block_on(search_index_stats())?;
      equal(
        (stats.session_count, stats.message_count, stats.on_disk_count, stats.archived_count),
        (1, 2, 1, 0),
      )?;
      equal(stats.last_indexed_at, updated.last_indexed_at)?;
      let matches = block_on(search_sessions(
        "needle".into(),
        None,
        None,
        Some("unified".into()),
        Some("/proj".into()),
        None,
        None,
      ))?;
      let [ref hit] = *matches.hits.as_slice() else {
        return Err("expected a single indexed unified transcript".into());
      };
      equal(hit.session_id.as_str(), "sess_search")?;
      equal(hit.workspace_id.as_str(), "unified:L3Byb2o")?;
      equal(hit.source.as_str(), "unified")?;
      let search = |key| {
        block_on(search_sessions(
          "needle".into(),
          Some(SearchScope::Cached(key)),
          None,
          None,
          None,
          None,
          None,
        ))
      };
      let dates = [i64::MIN, i64::MAX];
      let included = register_search_scope(vec![hit.session_id.clone()], dates)?;
      equal(search(included)?.total, 1)?;
      let excluded = register_search_scope(vec!["another".into()], dates)?;
      equal(search(excluded)?.total, 0)?;
      equal(search(included).err().as_deref(), Some("The search scope changed"))?;
      let expired = register_search_scope(vec![hit.session_id.clone()], [i64::MIN, hit.date])?;
      equal(search(expired)?.total, 0)
    })
  }
}

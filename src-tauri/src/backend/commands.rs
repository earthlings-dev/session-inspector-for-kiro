//! Tauri commands exposed to the desktop views.

use crate::backend::analysis::Window;
use crate::backend::analysis::orchestrator;
use crate::backend::analysis::store::AnalysisRecord;
use crate::backend::parallel::blocking;
use crate::backend::search::IndexStats;
use crate::backend::search::SearchFilters;
use crate::backend::search::SearchResults;
use crate::backend::search::db;
use crate::backend::search::indexer;
use crate::backend::search::query;
use crate::backend::sessions::catalog;
use crate::backend::sessions::cli::get_cli_session;
use crate::backend::sessions::cli::get_subagent_trace;
use crate::backend::sessions::dashboard::compute_dashboard;
use crate::backend::sessions::ide::get_ide_session;
use crate::backend::sessions::paths;
use crate::backend::sessions::types::DashboardData;
use crate::backend::sessions::types::SessionDetail;
use crate::backend::sessions::types::Source;
use crate::backend::sessions::types::Workspace;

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
  blocking(move || get_subagent_trace(&paths::resolve(), &session_id, &sub_session_id)).await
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
pub(super) async fn run_analysis(window: String, voice: Option<String>, cli_path: Option<String>) -> Result<AnalysisRecord, String> {
  let win = Window::parse(&window).ok_or_else(|| format!("invalid window: {window} (use day|week|month)"))?;
  blocking(move || orchestrator::run(win, voice.as_deref(), cli_path.as_deref())).await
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
  source: Option<String>,
  workspace_path: Option<String>,
  limit: Option<u32>,
  offset: Option<u32>,
) -> Result<SearchResults, String> {
  blocking(move || {
    let filters = SearchFilters {
      source,
      workspace_path,
    };
    query::search(&db::open()?, &query, &filters, limit.unwrap_or(50), offset.unwrap_or(0))
  })
  .await
}

/// Incrementally bring the search index up to date, or fully rebuild it when
/// `full` is true. Returns the resulting index statistics.
#[allow(
  clippy::single_call_fn,
  reason = "The reindex_sessions IPC endpoint runs indexing off the UI thread."
)]
#[tauri::command]
pub(super) async fn reindex_sessions(app: tauri::AppHandle, full: Option<bool>) -> Result<IndexStats, String> {
  blocking(move || indexer::refresh_desktop(&app, full.unwrap_or_default(), true)).await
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
      equal(hit.source.as_str(), "unified")
    })
  }
}

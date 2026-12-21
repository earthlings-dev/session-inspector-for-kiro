//! Search session text with SQLite FTS5 and retain snippets from deleted sessions.

pub(super) mod checkpoint;
pub(super) mod cleanup;
pub(super) mod db;
pub(super) mod indexer;
pub(super) mod progress;
pub(super) mod query;

use serde::Serialize;

/// The best matching message and excerpts for one session.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SearchHit {
  /// Id used to open the transcript.
  pub session_id:     String,
  /// Sidebar key for the containing workspace.
  pub workspace_id:   String,
  /// Session format recorded in the index.
  pub source:         String,
  /// Project directory used by the workspace filter.
  pub workspace_path: String,
  /// Title at the last index update.
  pub title:          String,
  /// Model used for this session.
  pub model:          String,
  /// Activity timestamp in Unix milliseconds.
  pub date:           i64,
  /// Whether the original session is still available.
  pub on_disk:        bool,
  /// Best BM25 score. Lower scores rank first.
  pub score:          f64,
  /// Matching messages in the ranked window.
  pub match_count:    u32,
  /// Highest-ranked excerpts in score order.
  pub snippets:       Vec<Snippet>,
}

/// A matching part of a transcript message.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Snippet {
  /// Indexed message position for navigation.
  pub position: i64,
  /// Speaker that produced the message.
  pub role:     String,
  /// Excerpt with hits delimited by `<mark>` tags.
  pub text:     String,
}

/// One page of distinct matching sessions.
#[derive(Debug, Clone, Serialize, Default)]
pub(super) struct SearchResults {
  /// Sessions in best-first order.
  pub hits:  Vec<SearchHit>,
  /// Distinct sessions before pagination.
  pub total: u32,
  /// Effective FTS5 expression, empty for blank input.
  pub query: String,
}

/// Counts reported after an index refresh.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct IndexStats {
  /// Sessions in the database, including archived ones.
  pub session_count:   u64,
  /// Indexed messages across all sessions.
  pub message_count:   u64,
  /// Sessions still present on disk.
  pub on_disk_count:   u64,
  /// Missing sessions whose text remains searchable.
  pub archived_count:  u64,
  /// Last successful update in Unix milliseconds.
  pub last_indexed_at: Option<i64>,
}

/// Optional restrictions on session metadata.
#[derive(Debug, Clone, Default)]
pub(super) struct SearchFilters {
  /// Inclusive and exclusive bounds for indexed message times.
  pub interval:       Option<[i64; 2]>,
  /// JSON array of allowed session IDs.
  pub ids:            Option<String>,
  /// Optional speaker.
  pub role:           Option<String>,
  /// Match the stored session format.
  pub source:         Option<String>,
  /// Match the exact working directory.
  pub workspace_path: Option<String>,
}

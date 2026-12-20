//! SQLite connection + schema for the free-text session search index.
//!
//! The app stores the SQLite database alongside the analysis reports.
//!
//! - On macOS, use `Application Support/dev.kiro.sessions-inspector/search/index.sqlite` in the
//!   user's Library folder.
//! - On Linux, use `dev.kiro.sessions-inspector/search/index.sqlite` in the user data directory.
//! - On Windows, use `%APPDATA%\dev.kiro.sessions-inspector\search\index.sqlite`.
//!
//! Because sessions may be deleted from disk *after* they have been indexed,
//! the index stores the message text itself (a content-full FTS5 table, not a
//! `content=''` external-content table). That keeps previously-indexed
//! sessions searchable even once their source files are gone.

use std::fs;
use std::time::Duration;

use rusqlite::Connection;

/// Open a separate WAL connection so searches can run while the indexer writes.
pub(in crate::backend) fn open() -> Result<Connection, String> {
  let base = dirs::data_dir()
    .ok_or("cannot resolve application-support directory")?
    .join("dev.kiro.sessions-inspector")
    .join("search");
  fs::create_dir_all(&base).map_err(|error| format!("cannot create {}: {error}", base.display()))?;
  let path = base.join("index.sqlite");
  let conn = Connection::open(&path).map_err(|error| format!("cannot open index db: {error}"))?;
  // WAL: concurrent reads during indexing. busy_timeout: wait out a
  // concurrent writer rather than failing with SQLITE_BUSY.
  conn
    .pragma_update(None, "journal_mode", "WAL")
    .map_err(|error| format!("pragma journal_mode: {error}"))?;
  conn
    .pragma_update(None, "synchronous", "NORMAL")
    .map_err(|error| format!("pragma synchronous: {error}"))?;
  conn
    .busy_timeout(Duration::from_secs(10))
    .map_err(|error| format!("busy_timeout: {error}"))?;
  migrate(&conn)?;
  Ok(conn)
}

/// Open an in-memory index DB (used by tests).
#[cfg(test)]
pub(super) fn open_in_memory() -> Result<Connection, String> {
  let conn = Connection::open_in_memory().map_err(|error| error.to_string())?;
  migrate(&conn)?;
  Ok(conn)
}

/// Create tables if they don't exist. Idempotent; safe to run on every open.
#[allow(
  clippy::single_call_fn,
  reason = "Schema creation is shared by the persistent and in-memory search databases."
)]
fn migrate(conn: &Connection) -> Result<(), String> {
  conn
    .execute_batch(
      "
        -- Per-session metadata: the source of truth for listing/filtering
        -- results. `on_disk` flips to 0 once a session's files disappear, but
        -- the row (and its FTS content) is retained so it stays searchable.
        CREATE TABLE IF NOT EXISTS sessions (
            session_id     TEXT PRIMARY KEY,
            source         TEXT NOT NULL,
            workspace_id   TEXT,
            workspace_path TEXT,
            title          TEXT,
            model          TEXT,
            date           INTEGER,
            updated_at     INTEGER,
            message_count  INTEGER NOT NULL DEFAULT 0,
            total_cost     REAL NOT NULL DEFAULT 0,
            on_disk        INTEGER NOT NULL DEFAULT 1,
            indexed_at     INTEGER
        );

        CREATE INDEX IF NOT EXISTS idx_sessions_source ON sessions(source);
        CREATE INDEX IF NOT EXISTS idx_sessions_workspace ON sessions(workspace_path);
        CREATE TABLE IF NOT EXISTS message_times (
          session_id TEXT NOT NULL,
          msg_index INTEGER NOT NULL,
          recorded_at INTEGER NOT NULL,
          PRIMARY KEY(session_id,msg_index)
        ) WITHOUT ROWID;

        -- Incremental bookkeeping per session's primary file. For JSONL-backed
        -- CLI sources, `byte_offset` tracks how many bytes of complete lines
        -- we've consumed so appended content can be read without re-parsing
        -- the whole file (append-only fast path). For IDE, `fingerprint`
        -- (size+mtime) detects change and we re-extract fully.
        CREATE TABLE IF NOT EXISTS index_state (
            session_id  TEXT PRIMARY KEY,
            file_path   TEXT,
            byte_offset INTEGER NOT NULL DEFAULT 0,
            file_size   INTEGER NOT NULL DEFAULT 0,
            mtime_ms    INTEGER NOT NULL DEFAULT 0,
            msg_count   INTEGER NOT NULL DEFAULT 0,
            fingerprint TEXT
        );

        -- Full-text index at message granularity. Content-full (stores the
        -- text) so deleted sessions remain searchable.
        CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
            session_id UNINDEXED,
            role       UNINDEXED,
            msg_index  UNINDEXED,
            content,
            tokenize = 'unicode61 remove_diacritics 2'
        );
        ",
    )
    .map_err(|error| format!("migrate index db: {error}"))
}

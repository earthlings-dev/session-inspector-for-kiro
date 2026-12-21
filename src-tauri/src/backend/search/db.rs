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
  conn
    .busy_timeout(Duration::from_secs(10))
    .map_err(|error| format!("busy_timeout: {error}"))?;
  // WAL: concurrent reads during indexing. busy_timeout: wait out a
  // concurrent writer rather than failing with SQLITE_BUSY.
  conn
    .pragma_update(None, "journal_mode", "WAL")
    .map_err(|error| format!("pragma journal_mode: {error}"))?;
  conn
    .pragma_update(None, "synchronous", "NORMAL")
    .map_err(|error| format!("pragma synchronous: {error}"))?;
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

/// Recreate the full-text index without tokenizing every old message for deletion.
pub(super) const TEXT_SCHEMA: &str = "CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
            session_id UNINDEXED,
            role       UNINDEXED,
            msg_index  UNINDEXED,
            content,
            tokenize = 'unicode61 remove_diacritics 2'
        );";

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

        CREATE TABLE IF NOT EXISTS message_rows (
          session_id TEXT NOT NULL,
          msg_index INTEGER NOT NULL,
          fts_id INTEGER NOT NULL,
          PRIMARY KEY(session_id,msg_index)
        ) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS session_metrics (
          session_id TEXT NOT NULL,
          workspace_id TEXT NOT NULL,
          stamp TEXT NOT NULL,
          data BLOB NOT NULL,
          PRIMARY KEY(session_id,workspace_id)
        ) WITHOUT ROWID;
        -- Restore locations survive a full rebuild. No transcript content is copied here.
        CREATE TABLE IF NOT EXISTS pruned_sessions (
          session_id TEXT PRIMARY KEY,
          source TEXT NOT NULL,
          folder TEXT NOT NULL
        ) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS index_capabilities (
          feature TEXT PRIMARY KEY,
          cursor INTEGER NOT NULL,
          complete INTEGER NOT NULL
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
        ",
    )
    .and_then(|()| conn.execute_batch(TEXT_SCHEMA))
    .map_err(|error| format!("migrate index db: {error}"))
}

/// Resume a schema upgrade at the last committed row. No session file is needed for archived text.
#[allow(
  clippy::single_call_fn,
  reason = "Only the index writer can migrate rows. Opening a reader must never start the migration."
)]
pub(super) fn backfill_rows(conn: &Connection, mut progress: impl FnMut(u64)) -> Result<(), String> {
  loop {
    let (cursor, done) = conn
      .query_row(
        "SELECT COALESCE(MAX(cursor),0), COALESCE(MAX(complete),0) FROM index_capabilities WHERE feature='rows_v1'",
        [],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, bool>(1)?)),
      )
      .map_err(|error| error.to_string())?;
    if done {
      return Ok(());
    }
    progress(cursor.unsigned_abs());
    let tx = conn.unchecked_transaction().map_err(|error| error.to_string())?;
    let last: Option<i64> = tx
      .query_row(
        "SELECT MAX(rowid) FROM (SELECT rowid FROM messages_fts WHERE rowid>?1 ORDER BY rowid LIMIT 8192)",
        [cursor],
        |row| row.get(0),
      )
      .map_err(|error| error.to_string())?;
    if let Some(end) = last {
      let _saved = tx
        .execute(
          "INSERT OR REPLACE INTO message_rows SELECT session_id,msg_index,rowid FROM messages_fts WHERE rowid>?1 AND rowid<=?2",
          [cursor, end],
        )
        .map_err(|error| format!("Cannot upgrade the message lookup. {error}"))?;
    }
    let _saved = tx
      .execute(
        "INSERT OR REPLACE INTO index_capabilities VALUES ('rows_v1',?1,?2)",
        rusqlite::params![last.unwrap_or(cursor), last.is_none()],
      )
      .map_err(|error| error.to_string())?;
    tx.commit().map_err(|error| error.to_string())?;
    if last.is_none() {
      return Ok(());
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  #[test]
  fn migration_resumes_after_an_interrupted_batch_and_keeps_archived_rows() -> TestResult {
    let conn = open_in_memory()?;
    conn.execute_batch(
      "INSERT INTO sessions(session_id,source,on_disk) VALUES ('old','ide',0);
      WITH RECURSIVE n(i) AS (VALUES (1) UNION ALL SELECT i+1 FROM n WHERE i<9000)
      INSERT INTO messages_fts SELECT 'old','user',i,'retained' FROM n;
      INSERT INTO message_rows SELECT session_id,msg_index,rowid FROM messages_fts WHERE rowid<=100;
      INSERT INTO index_capabilities VALUES('rows_v1',100,0);",
    )?;
    let mut offsets = Vec::new();
    backfill_rows(&conn, |offset| offsets.push(offset))?;
    equal(offsets, vec![100, 8292, 9000])?;
    let reads = conn.total_changes();
    backfill_rows(&conn, |_| {})?;
    equal(conn.total_changes(), reads)?;
    equal(
      conn.query_row("SELECT count(*) FROM messages_fts WHERE messages_fts MATCH 'retained'", [], |row| {
        row.get::<_, i64>(0)
      })?,
      9000,
    )?;
    equal(
      conn.query_row(
        "SELECT count(*) FROM messages_fts f JOIN message_rows r ON f.rowid=r.fts_id JOIN sessions s ON s.session_id=r.session_id WHERE \
         on_disk=0 AND f.msg_index=r.msg_index",
        [],
        |row| row.get::<_, i64>(0),
      )?,
      9000,
    )
  }
}

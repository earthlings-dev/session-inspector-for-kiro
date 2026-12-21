//! Cache derived measurements by the header, transcript, and IDE execution stamps that supplied
//! them.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::SystemTime;

use rusqlite::Connection;
use rusqlite::params;

use super::catalog::Catalog;
use super::live::Inventory;
use super::live::Measurement;
use super::live::measure;
use super::paths::Paths;
use super::types::Workspace;
use super::util::sha256_hex_prefix;
use crate::backend::parallel;

/// File iteration follows the inventory's path order, so the same executions give the same digest.
type DirectoryFiles<'a> = BTreeMap<PathBuf, Vec<(&'a PathBuf, &'a (SystemTime, u64))>>;

/// One changed IDE execution invalidates its own workspace.
#[allow(
  clippy::single_call_fn,
  reason = "Collect IDE execution stamps once for the entire set of pending sessions."
)]
fn stamps<'a>(paths: &Paths, files: &'a Inventory) -> DirectoryFiles<'a> {
  let mut folders = DirectoryFiles::new();
  for (file, metadata) in files {
    if let Ok(relative) = file.strip_prefix(&paths.global_storage)
      && let Some(root) = relative.iter().next()
    {
      folders
        .entry(paths.global_storage.join(root))
        .or_default()
        .push((file, metadata));
    }
  }
  folders
}

/// Read only requested rows. Failed or stale cache entries fall back to the native session parser.
#[allow(
  clippy::single_call_fn,
  reason = "The cache resolves the inputs for each layout before scheduling any file reads."
)]
pub(super) fn collect(
  conn: Option<&Connection>,
  paths: &Paths,
  snapshot: &Catalog,
  pending: &[(&Workspace, &String)],
  files: &Inventory,
) -> Vec<Measurement> {
  let mut ide = BTreeMap::new();
  if pending.iter().any(|entry| entry.0.id.starts_with("ide:")) {
    for (root, entries) in stamps(paths, files) {
      let digest = sha256_hex_prefix(&format!("{entries:?}"), 32);
      ide.extend([(root, digest)]);
    }
  }
  let mut statement = conn.and_then(|db| {
    db.prepare_cached("SELECT data FROM session_metrics WHERE session_id=?1 AND workspace_id=?2 AND stamp=?3")
      .ok()
  });
  let mut changes = Vec::with_capacity(pending.len());
  let mut missing = Vec::new();
  for &(ws, id) in pending {
    let (header, body, extra) = ws.id.strip_prefix("ide:").map_or_else(
      || {
        snapshot.find(id).and_then(|meta| meta.v3_dir.as_ref()).map_or_else(
          || {
            (
              paths.cli_sessions_dir.join(format!("{id}.json")),
              paths.cli_sessions_dir.join(format!("{id}.jsonl")),
              None,
            )
          },
          |folder| (folder.join("session.json"), folder.join("messages.jsonl"), None),
        )
      },
      |dir| {
        let directory = paths.sessions_dir.join(dir);
        (
          directory.join("sessions.json"),
          directory.join(format!("{id}.json")),
          ide.get(&paths.global_storage.join(sha256_hex_prefix(&ws.path, 32))),
        )
      },
    );
    let stamp = format!("2:{:?}:{:?}:{extra:?}", files.get(&header), files.get(&body));
    if let Some(hit) = statement
      .as_mut()
      .and_then(|query| query.query_row(params![id, ws.id, stamp], |row| row.get::<_, Vec<u8>>(0)).ok())
      .and_then(|bytes| serde_json::from_slice::<Measurement>(&bytes).ok())
      && hit.workspace_id == ws.id
      && hit.id == *id
    {
      changes.push(hit);
    } else {
      missing.push((ws, id, stamp));
    }
  }
  drop(statement);
  let rows = parallel::map(&missing, |task| measure(paths, snapshot, task.0, task.1));
  if !rows.is_empty()
    && let Some(db) = conn
  {
    persist(db, &rows, &missing);
  }
  changes.extend(rows);
  changes
}

/// A cache write failure must leave the in-memory measurements available.
#[allow(
  clippy::single_call_fn,
  reason = "The optional cache transaction must finish before the revision is returned."
)]
fn persist(db: &Connection, rows: &[Measurement], missing: &[(&Workspace, &String, String)]) {
  let Ok(tx) = db.unchecked_transaction() else { return };
  if let Ok(mut write) = tx.prepare_cached("INSERT OR REPLACE INTO session_metrics VALUES(?1,?2,?3,?4)") {
    for (row, task) in rows.iter().zip(missing) {
      let stamp = &task.2;
      if row.facts.unreadable == 0
        && let Ok(bytes) = serde_json::to_vec(row)
      {
        let _saved = write.execute(params![row.id, row.workspace_id, stamp, bytes]);
      }
    }
  }
  if let Err(error) = tx.commit() {
    log::warn!("Cannot cache the session measurements. {error}");
  }
}

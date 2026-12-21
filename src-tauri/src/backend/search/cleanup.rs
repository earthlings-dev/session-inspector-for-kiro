//! Manage failed session pairs. Only the idle index queue can supply source locations.
//! Review keys bind a confirmation to the specific files the user saw, including absent logs.
use std::collections::HashSet;
use std::fs;
use std::io;
use std::io::Write as _;
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;

use rusqlite::Connection;
use rusqlite::params;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use super::db;
use super::indexer::REMOVE_TEXT;
use super::progress;
use crate::backend::parallel::blocking;
use crate::backend::sessions::catalog;
use crate::backend::sessions::live::WATCH;
use crate::backend::sessions::paths;
use crate::backend::sessions::paths::Paths;
use crate::backend::sessions::text_field;
use crate::backend::sessions::types::Source;
use crate::backend::sessions::util::is_safe_path_component;
use crate::backend::sessions::util::sha256_hex_prefix;

/// Only these operations are available from the data health panel.
#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(in crate::backend) enum Operation {
  /// Move out of discovery.
  Prune,
  /// Put back without overwriting a newer session.
  Restore,
  /// Permanently remove just the reviewed files.
  Delete,
}

/// A session pair reconstructed from the native layout, never from a frontend path.
struct Pair {
  /// Native session identity.
  id:           String,
  /// Layout of the header and body.
  source:       Source,
  /// One workspace component, empty for legacy sessions.
  folder:       String,
  /// Metadata file or shared IDE listing.
  header:       PathBuf,
  /// Expected transcript, even when missing.
  body:         PathBuf,
  /// Separate header location used for recovery.
  saved_header: PathBuf,
  /// Separate log location used for recovery.
  saved_body:   PathBuf,
}

/// Show root-relative paths, including which of the two files is missing.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::backend) struct Preview {
  /// A change to either file requires a new confirmation.
  key:            String,
  /// Session identifier as shown in the failure list.
  id:             String,
  /// Native format.
  source:         Source,
  /// Original header name.
  metadata:       String,
  /// Original message file name.
  transcript:     String,
  /// A missing transcript leaves a removable header.
  has_transcript: bool,
  /// Whether this session is already out of discovery.
  pruned:         bool,
  /// Last reason reported by the reader.
  reason:         String,
}

/// Preserve each successful result and each individual failure in a bulk operation.
#[derive(Default, Serialize)]
pub(in crate::backend) struct Review {
  /// Eligible for explicit confirmation.
  items:     Vec<Preview>,
  /// Identities already handled.
  completed: Vec<String>,
  /// Files that need another review or retry.
  issues:    Vec<String>,
}

/// Reject symbolic links, directories, and inaccessible files instead of treating them as absent.
fn stamp(path: &Path) -> io::Result<Option<(SystemTime, u64)>> {
  match fs::symlink_metadata(path) {
    Ok(md) if md.is_file() => Ok(Some((md.modified()?, md.len()))),
    Ok(_) => Err(io::Error::other("Expected a regular session file")),
    Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
    Err(error) => Err(error),
  }
}

/// A hard link claims the destination exclusively, including on systems where rename overwrites.
fn move_file(from: &Path, to: &Path) -> io::Result<()> {
  fs::hard_link(from, to)?;
  if let Err(reason) = fs::remove_file(from) {
    fs::remove_file(to).map_err(|rollback| io::Error::other(format!("{reason}. Cannot undo the new link. {rollback}")))?;
    return Err(reason);
  }
  Ok(())
}

/// Replace only the reviewed generation of a shared IDE listing.
fn replace_list(path: &Path, before: &[u8], rows: &[Value]) -> io::Result<()> {
  let temporary = path.with_added_extension("inspector-update");
  let mut output = fs::File::create_new(&temporary)?;
  let result = (|| {
    output.set_permissions(fs::metadata(path)?.permissions())?;
    output.write_all(&serde_json::to_vec(rows)?)?;
    output.sync_all()?;
    drop(output);
    if fs::read(path)? != before {
      return Err(io::Error::other("The IDE updated the session list. Review it again."));
    }
    fs::rename(&temporary, path)
  })();
  if result.is_err() {
    fs::remove_file(temporary)?;
  }
  result
}

impl Pair {
  /// Accept only the three on-disk shapes. Reject ambiguous IDs and linked directories.
  #[allow(
    clippy::single_call_fn,
    reason = "Resolution validates every component before constructing the four session file names."
  )]
  fn resolve(paths: &Paths, source: Source, folder: &str, id: &str) -> io::Result<Self> {
    let safe = |name: &str| is_safe_path_component(name) && !name.contains(['/', '\\', ':']);
    if !safe(id) || (source != Source::Cli && !safe(folder)) || (source == Source::Ide && id.eq_ignore_ascii_case("sessions")) {
      return Err(io::Error::other("Invalid session identity"));
    }
    let (directory, header_name, body_name) = match source {
      Source::Cli => (paths.cli_sessions_dir.clone(), format!("{id}.json"), format!("{id}.jsonl")),
      Source::Unified if id.starts_with("sess_") && folder != "cli" => (
        paths.cli_v3_sessions_dir.join(folder).join(id),
        "session.json".into(),
        "messages.jsonl".into(),
      ),
      Source::Unified => return Err(io::Error::other("Unrecognized unified session directory")),
      Source::Ide => (paths.sessions_dir.join(folder), "sessions.json".into(), format!("{id}.json")),
    };
    for parent in directory.ancestors() {
      if !fs::symlink_metadata(parent)?.is_dir() {
        return Err(io::Error::other("Linked session directories cannot be modified"));
      }
      if parent == paths.cli_v3_sessions_dir || parent == paths.sessions_dir {
        break;
      }
    }
    let body = directory.join(body_name);
    let header = directory.join(header_name);
    let saved_header = if source == Source::Ide {
      body.with_added_extension("metadata.inspector-pruned")
    } else {
      header.with_added_extension("inspector-pruned")
    };
    Ok(Self {
      id: id.to_owned(),
      source,
      folder: folder.to_owned(),
      header,
      saved_header,
      saved_body: body.with_added_extension("inspector-pruned"),
      body,
    })
  }

  /// Validate ownership even when a corrupt header points at a different session.
  fn preview(&self, paths: &Paths, pruned: bool, reason: String) -> io::Result<Preview> {
    let (header, body) = if pruned {
      (&self.saved_header, &self.saved_body)
    } else {
      (&self.header, &self.body)
    };
    let head = stamp(header)?.ok_or_else(|| io::Error::other("Metadata is missing. Refresh the index."))?;
    let trace = stamp(body)?;
    let record: Value = serde_json::from_slice(&fs::read(header)?)?;
    let field = match self.source {
      Source::Cli => "session_id",
      Source::Unified => "id",
      Source::Ide => "sessionId",
    };
    let owns = |row: &Value| text_field(row, field) == Some(self.id.as_str());
    let shared = self.source == Source::Ide && !pruned;
    let entry = if shared {
      let mut entries = record.as_array().into_iter().flatten().filter(|row| owns(row));
      let first = entries.next();
      first.filter(|_| entries.next().is_none())
    } else {
      Some(&record).filter(|row| owns(row))
    }
    .ok_or_else(|| io::Error::other("Missing or ambiguous metadata identity"))?;
    // Shared list siblings can be pruned independently. Bind to just this row in that case.
    let generation = (!shared).then_some(head);
    let key = sha256_hex_prefix(&format!("{}:{generation:?}:{entry}:{trace:?}", header.display()), 64);
    if !pruned && trace.is_some() && self.readable()? {
      return Err(io::Error::other("Transcript is readable. Retry indexing before taking action."));
    }
    let label = |path: &Path| {
      let (root, name) = if self.source == Source::Ide {
        (&paths.sessions_dir, "workspace-sessions")
      } else {
        (&paths.cli_v3_sessions_dir, ".kiro/sessions")
      };
      format!("{name}/{}", path.strip_prefix(root).unwrap_or(path).display())
    };
    Ok(Preview {
      key,
      id: self.id.clone(),
      source: self.source,
      metadata: label(header),
      transcript: label(body),
      has_transcript: trace.is_some(),
      pruned,
      reason,
    })
  }

  /// A newly created transcript is never a cleanup target. Require a persistent parse failure.
  fn readable(&self) -> io::Result<bool> {
    use std::io::BufRead as _;
    let file = fs::File::open(&self.body)?;
    if self.source == Source::Ide {
      return Ok(serde_json::from_reader::<_, Value>(io::BufReader::new(file)).is_ok());
    }
    let mut invalid = false;
    let mut reader = io::BufReader::new(file);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? != 0 {
      if !line.ends_with(b"\n") || serde_json::from_slice::<Value>(&line).is_ok() {
        return Ok(true);
      }
      invalid = true;
      line.clear();
    }
    Ok(!invalid)
  }

  /// Keep every unrelated IDE entry and all of its original fields.
  fn transfer_header(&self, restore: bool) -> io::Result<()> {
    if self.source != Source::Ide {
      return if restore {
        move_file(&self.saved_header, &self.header)
      } else {
        move_file(&self.header, &self.saved_header)
      };
    }
    let _stamp = stamp(&self.header)?.ok_or_else(|| io::Error::other("Shared IDE list is missing"))?;
    let before = fs::read(&self.header)?;
    let mut rows: Vec<Value> = serde_json::from_slice(&before)?;
    let position = rows
      .iter()
      .position(|row| text_field(row, "sessionId") == Some(self.id.as_str()));
    if restore {
      if position.is_some() {
        return Err(io::Error::other("An IDE session already has this ID"));
      }
      rows.push(serde_json::from_slice(&fs::read(&self.saved_header)?)?);
      replace_list(&self.header, &before, &rows)?;
      fs::remove_file(&self.saved_header)
    } else {
      let row = position
        .and_then(|index| rows.get(index))
        .cloned()
        .ok_or_else(|| io::Error::other("IDE metadata changed"))?;
      rows.retain(|other| text_field(other, "sessionId") != Some(self.id.as_str()));
      let mut saved = fs::File::create_new(&self.saved_header)?;
      let result = saved
        .write_all(&serde_json::to_vec(&row)?)
        .and_then(|()| saved.sync_all())
        .and_then(|()| replace_list(&self.header, &before, &rows));
      if result.is_err() {
        fs::remove_file(&self.saved_header)?;
      }
      result
    }
  }

  /// Transfer the transcript first. If publication fails, return it to its starting location.
  fn transfer(&self, restore: bool, has_body: bool) -> io::Result<()> {
    let (from, to) = if restore {
      (&self.saved_body, &self.body)
    } else {
      (&self.body, &self.saved_body)
    };
    if stamp(to)?.is_some() || stamp(from)?.is_some() != has_body {
      return Err(io::Error::other("Transcript changed or destination occupied. Review again."));
    }
    if has_body {
      move_file(from, to)?;
    }
    if let Err(error) = self.transfer_header(restore) {
      if has_body {
        move_file(to, from).map_err(|rollback| io::Error::other(format!("{error}. Transcript rollback failed. {rollback}")))?;
      }
      return Err(error);
    }
    Ok(())
  }

  /// Retire stale search rows with the recovery locator. Never turn a pruned entry into an archive.
  fn change(&self, conn: &Connection, preview: &Preview, action: Operation) -> Result<(), String> {
    let id = self.id.as_str();
    if !preview.pruned && action == Operation::Restore || preview.pruned && action == Operation::Prune {
      return Err("The session is no longer eligible for that action.".into());
    }
    if !preview.pruned || action == Operation::Restore {
      let restore = action == Operation::Restore;
      let tx = conn.unchecked_transaction().map_err(|error| error.to_string())?;
      if restore {
        let _deleted = tx
          .execute("DELETE FROM pruned_sessions WHERE session_id=?1", [id])
          .map_err(|error| error.to_string())?;
      } else {
        let _saved = tx
          .execute("INSERT INTO pruned_sessions VALUES(?1, ?2, ?3)", params![
            id,
            self.source.as_str(),
            self.folder
          ])
          .map_err(|error| error.to_string())?;
        let statements = [
          REMOVE_TEXT,
          "DELETE FROM message_rows WHERE session_id=?1",
          "DELETE FROM message_times WHERE session_id=?1",
          "DELETE FROM index_state WHERE session_id=?1",
          "DELETE FROM session_metrics WHERE session_id=?1",
          "DELETE FROM sessions WHERE session_id=?1",
        ];
        statements
          .into_iter()
          .try_for_each(|sql| tx.execute(sql, [id]).map(drop))
          .map_err(|error| error.to_string())?;
      }
      self
        .transfer(restore, preview.has_transcript)
        .map_err(|error| error.to_string())?;
      if let Err(error) = tx.commit() {
        self
          .transfer(!restore, preview.has_transcript)
          .map_err(|rollback| format!("{error}. File rollback failed. {rollback}"))?;
        return Err(error.to_string());
      }
    }
    if action == Operation::Delete {
      if preview.has_transcript {
        fs::remove_file(&self.saved_body).map_err(|error| format!("Session pruned, but deleting the transcript failed. {error}"))?;
      }
      fs::remove_file(&self.saved_header).map_err(|error| format!("Pruned metadata remains. {error}"))?;
      let _deleted = conn
        .execute("DELETE FROM pruned_sessions WHERE session_id=?1", [id])
        .map_err(|error| format!("Files deleted, but the restore record remains. {error}"))?;
    }
    Ok(())
  }
}

/// Resolve the idle queue and saved locators again immediately before applying each confirmation.
fn process(
  paths: &Paths,
  conn: &Connection,
  failures: &progress::Failures,
  action: Option<Operation>,
  mut selected: HashSet<String>,
) -> Result<Review, String> {
  let mut report = Review::default();
  let mut query = conn
    .prepare("SELECT session_id,source,folder FROM pruned_sessions")
    .map_err(|error| error.to_string())?;
  let saved = query
    .query_map([], |row| {
      Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
    })
    .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
    .map_err(|error| error.to_string())?;
  drop(query);
  let mut visit = |id: &str, source, folder: &str, primary: Option<&Path>, reason| {
    let result = (|| {
      let pair = Pair::resolve(paths, source, folder, id).map_err(|error| error.to_string())?;
      if primary.is_some_and(|file| file != pair.body) {
        return Err("The session location does not match its ID.".to_owned());
      }
      let preview = pair
        .preview(paths, primary.is_none(), reason)
        .map_err(|error| error.to_string())?;
      let Some(op) = action else {
        report.items.push(preview);
        return Ok(());
      };
      if selected.remove(&preview.key) {
        pair.change(conn, &preview, op)?;
        report.completed.push(id.to_owned());
      }
      Ok(())
    })();
    if let Err(error) = result {
      report.issues.push(format!("{id} · {error}"));
    }
  };
  for (id, &(source, ref path, ref reason)) in failures {
    let folder = match source {
      Source::Cli => None,
      Source::Unified => path.parent().and_then(Path::parent),
      Source::Ide => path.parent(),
    };
    visit(
      id,
      source,
      folder
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .unwrap_or_default(),
      Some(path),
      reason.clone(),
    );
  }
  for (id, kind, folder) in saved {
    let source = match kind.as_str() {
      "ide" => Source::Ide,
      "cli" => Source::Cli,
      "unified" => Source::Unified,
      _ => return Err("Invalid recovery record".into()),
    };
    visit(&id, source, &folder, None, String::new());
  }
  if !selected.is_empty() {
    report
      .issues
      .push("The selected files changed. Refresh and review them again.".into());
  }
  report.items.sort_by(|left, right| left.id.cmp(&right.id));
  Ok(report)
}

/// Inspect the failure list without trusting caller-supplied paths or modifying source files.
#[allow(
  clippy::single_call_fn,
  reason = "Tauri dispatches read-only failure review separately from file changes."
)]
#[tauri::command]
pub(in crate::backend) async fn review_sessions() -> Result<Review, String> {
  blocking(|| progress::review(|failures| process(&paths::resolve(), &db::open()?, failures, None, HashSet::new()))).await
}

/// Explicit desktop action. Serialize with the watcher and writer in their existing lock order.
#[allow(
  clippy::single_call_fn,
  reason = "Tauri dispatches confirmed file changes through this command."
)]
#[tauri::command]
pub(in crate::backend) async fn manage_failed_sessions(action: Operation, keys: HashSet<String>) -> Result<Review, String> {
  blocking(move || {
    let paths = paths::resolve();
    let _watch = WATCH.lock();
    let result = progress::review(|failures| process(&paths, &db::open()?, failures, Some(action), keys));
    catalog::invalidate(&paths);
    result
  })
  .await
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  use crate::backend::test_support::session_paths;
  use crate::backend::test_support::write_ide;

  #[test]
  fn only_persistently_malformed_cli_transcripts_are_cleanup_candidates() -> TestResult {
    let roots = session_paths();
    fs::create_dir_all(&roots.cli_sessions_dir)?;
    let pair = Pair::resolve(&roots, Source::Cli, "", "broken")?;
    fs::write(&pair.header, r#"{"session_id":"broken"}"#)?;
    let review = || pair.preview(&roots, false, "invalid".into());
    for protected in ["", "invalid\n{\"payload\":", "invalid\n{}\n", "{}\ninvalid\n"] {
      fs::write(&pair.body, protected)?;
      equal((protected, review().is_err()), (protected, true))?;
      equal(fs::read(&pair.body)?, protected.as_bytes())?;
    }
    fs::write(&pair.body, "invalid\nstill broken\n")?;
    let failed = review()?;
    equal((failed.has_transcript, failed.pruned), (true, false))
  }

  #[test]
  fn stale_ide_confirmation_cannot_delete_an_updated_or_repaired_document() -> TestResult {
    let roots = session_paths();
    let conn = db::open_in_memory()?;
    let valid = json!({"sessionId":"one","history":[]});
    write_ide(&roots, "ws", 1000, &valid)?;
    let pair = Pair::resolve(&roots, Source::Ide, "ws", "one")?;
    let initial = fs::read(&pair.header)?;
    let failures = [("one".into(), (Source::Ide, pair.body.clone(), "malformed".into()))].into();
    let review = || process(&roots, &conn, &failures, None, HashSet::new());
    fs::write(&pair.body, "not JSON")?;
    let mut offered = review()?;
    let original = offered.items.pop().ok_or("missing IDE document")?;
    equal(original.has_transcript, true)?;
    let delete = |key| process(&roots, &conn, &failures, Some(Operation::Delete), [key].into());
    fs::write(&pair.body, "different malformed document")?;
    let stale = delete(original.key)?;
    equal((stale.completed.len(), stale.issues.len()), (0, 1))?;
    equal(fs::read(&pair.body)?, b"different malformed document")?;
    let updated = review()?.items.pop().ok_or("missing updated document")?;
    fs::write(&pair.body, serde_json::to_vec_pretty(&valid)?)?;
    let repaired = review()?;
    equal((repaired.items.len(), repaired.issues.len()), (0, 1))?;
    equal(delete(updated.key)?.completed.is_empty(), true)?;
    equal(serde_json::from_slice::<Value>(&fs::read(&pair.body)?)?, valid)?;
    equal(fs::read(&pair.header)?, initial)
  }

  #[test]
  fn failed_commit_returns_both_files_and_preserves_the_original_index_entry() -> TestResult {
    let roots = session_paths();
    fs::create_dir_all(&roots.cli_sessions_dir)?;
    let pair = Pair::resolve(&roots, Source::Cli, "", "old")?;
    let metadata = br#"{"session_id":"old"}"#;
    fs::write(&pair.header, metadata)?;
    fs::write(&pair.body, b"bad\n")?;
    let candidate = pair.preview(&roots, false, "invalid".into())?;
    let conn = db::open_in_memory()?;
    // A deferred constraint lets the transfer finish before SQLite rejects the commit.
    conn.execute_batch(
      "PRAGMA foreign_keys=ON;
       INSERT INTO sessions(session_id, source) VALUES('old', 'cli');
       CREATE TABLE retained(id TEXT REFERENCES sessions(session_id) DEFERRABLE INITIALLY DEFERRED);
       INSERT INTO retained VALUES('old');",
    )?;
    let prune = || pair.change(&conn, &candidate, Operation::Prune);
    let inventory = || {
      conn.query_row(
        "SELECT (SELECT count(*) FROM sessions), (SELECT count(*) FROM pruned_sessions)",
        [],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
      )
    };
    equal(prune().is_err(), true)?;
    equal(inventory()?, (1, 0))?;
    equal(fs::read(&pair.header)?, metadata)?;
    equal(fs::read(&pair.body)?, b"bad\n")?;
    equal((pair.saved_header.exists(), pair.saved_body.exists()), (false, false))?;
    conn.execute_batch("DELETE FROM retained")?;
    prune()?;
    equal(inventory()?, (0, 1))?;
    equal((pair.header.exists(), pair.body.exists()), (false, false))?;
    equal(fs::read(&pair.saved_header)?, metadata)?;
    equal(fs::read(&pair.saved_body)?, b"bad\n")
  }

  #[test]
  fn failed_pairs_are_revalidated_and_only_the_selected_ide_row_moves() -> TestResult {
    let paths = session_paths();
    let conn = db::open_in_memory()?;
    let directory = paths.sessions_dir.join("workspace");
    fs::create_dir_all(&directory)?;
    let list = directory.join("sessions.json");
    let missing = directory.join("missing.json");
    let good = json!({"sessionId":"good", "keep":[1,2,3]});
    let failed = json!({"sessionId":"missing", "keep":"full row"});
    fs::write(&list, serde_json::to_vec(&json!([good, failed]))?)?;
    let issues = [("missing".to_owned(), (Source::Ide, missing.clone(), "not found".into()))].into();
    let review = || process(&paths, &conn, &issues, None, HashSet::new());
    let preview = review()?;
    let candidate = preview.items.first().ok_or("missing row")?;
    equal(candidate.has_transcript, false)?;
    equal(
      Path::new(&candidate.metadata),
      Path::new("workspace-sessions/workspace/sessions.json"),
    )?;
    equal(
      Path::new(&candidate.transcript),
      Path::new("workspace-sessions/workspace/missing.json"),
    )?;
    let change = |op| process(&paths, &conn, &issues, Some(op), [candidate.key.clone()].into());
    let ineligible = "missing \u{b7} The session is no longer eligible for that action.";
    let active = change(Operation::Restore)?;
    equal(active.completed.is_empty(), true)?;
    equal(active.issues, [ineligible])?;
    fs::write(&missing, "{}")?;
    let denied = change(Operation::Delete)?;
    equal((denied.completed.len(), denied.issues.is_empty()), (0, false))?;
    equal(fs::read(&missing)?, b"{}")?;
    fs::remove_file(&missing)?;
    let pruned = change(Operation::Prune)?;
    equal(pruned.completed, ["missing"])?;
    equal(pruned.issues.is_empty(), true)?;
    equal(serde_json::from_slice::<Value>(&fs::read(&list)?)?, json!([good]))?;
    let clean = progress::Failures::new();
    let saved = process(&paths, &conn, &clean, None, HashSet::new())?;
    let restore = saved.items.first().ok_or("missing restore record")?;
    equal(restore.pruned, true)?;
    let row = "workspace-sessions/workspace/missing.json.metadata.inspector-pruned";
    equal(Path::new(&restore.metadata), Path::new(row))?;
    let repeated = process(&paths, &conn, &clean, Some(Operation::Prune), [restore.key.clone()].into())?;
    equal(repeated.completed.is_empty(), true)?;
    equal(repeated.issues, [ineligible])?;
    let result = process(&paths, &conn, &clean, Some(Operation::Restore), [restore.key.clone()].into())?;
    equal(result.completed, ["missing"])?;
    equal(serde_json::from_slice::<Value>(&fs::read(&list)?)?, json!([good, failed]))?;
    equal(change(Operation::Delete)?.completed, ["missing"])?;
    equal(serde_json::from_slice::<Value>(&fs::read(&list)?)?, json!([good]))?;
    equal(process(&paths, &conn, &clean, None, HashSet::new())?.items.len(), 0)
  }

  #[cfg(unix)]
  #[test]
  fn rebuild_rediscovers_orphan_headers_until_pruned_and_restores_without_overwriting() -> TestResult {
    use tauri::async_runtime::block_on;

    use crate::backend::search::indexer;
    use crate::backend::search::progress::Run;
    use crate::backend::search::progress::Work;
    use crate::backend::test_support::in_test_home;
    use crate::backend::test_support::write_unified;
    in_test_home(|_| {
      let paths = paths::resolve();
      let conn = db::open()?;
      let dir = paths.cli_v3_sessions_dir.join("workspace/sess_orphan");
      let header = dir.join("session.json");
      write_unified(&dir, &json!({"id":"sess_orphan"}), &[json!({"type":"user","content":"private"})])?;
      fs::create_dir_all(&paths.cli_sessions_dir)?;
      let legacy = paths.cli_sessions_dir.join("old.json");
      let trace = legacy.with_extension("jsonl");
      fs::write(&legacy, r#"{"session_id":"old"}"#)?;
      fs::write(&trace, "invalid\n")?;
      let rebuild = || -> TestResult<progress::Failures> {
        catalog::invalidate(&paths);
        let mut run = Run::new(None);
        let _stats = indexer::refresh_with(
          &paths,
          &Work {
            scan: true,
            rebuild: true,
            ..Work::default()
          },
          &mut run,
        )?;
        Ok(run.failures)
      };
      equal(rebuild()?.len(), 1)?;
      fs::remove_file(dir.join("messages.jsonl"))?;
      let failures = rebuild()?;
      equal(failures.len(), 2)?;
      let review = process(&paths, &conn, &failures, None, HashSet::new())?;
      equal(
        review
          .items
          .iter()
          .map(|candidate| (candidate.id.as_str(), candidate.has_transcript))
          .collect::<Vec<_>>(),
        [("old", true), ("sess_orphan", false)],
      )?;
      let keys = review.items.into_iter().map(|candidate| candidate.key).collect();
      equal(process(&paths, &conn, &failures, Some(Operation::Prune), keys)?.completed.len(), 2)?;
      equal((legacy.exists(), trace.exists(), header.exists()), (false, false, false))?;
      let clean = rebuild()?;
      equal(clean.len(), 0)?;
      let saved = block_on(review_sessions())?;
      equal(saved.issues.is_empty(), true)?;
      let [ref log, ref orphan] = *saved.items.as_slice() else {
        return Err("missing pruned pairs".into());
      };
      equal(Path::new(&log.metadata), Path::new(".kiro/sessions/cli/old.json.inspector-pruned"))?;
      equal(
        Path::new(&orphan.transcript),
        Path::new(".kiro/sessions/workspace/sess_orphan/messages.jsonl.inspector-pruned"),
      )?;
      let restore = || process(&paths, &conn, &clean, Some(Operation::Restore), [orphan.key.clone()].into());
      let new_log = dir.join("messages.jsonl");
      fs::write(&new_log, "new transcript")?;
      equal(restore()?.completed.len(), 0)?;
      equal(header.exists(), false)?;
      equal(fs::read(&new_log)?, b"new transcript")?;
      fs::remove_file(new_log)?;
      fs::write(&header, "newer")?;
      equal(restore()?.completed.len(), 0)?;
      equal(fs::read(&header)?, b"newer")?;
      fs::remove_file(&header)?;
      equal(restore()?.completed, ["sess_orphan"])?;
      equal(serde_json::from_slice::<Value>(&fs::read(header)?)?, json!({"id":"sess_orphan"}))?;
      equal(
        process(&paths, &conn, &clean, Some(Operation::Delete), [log.key.clone()].into())?.completed,
        ["old"],
      )?;
      equal(fs::read_dir(&paths.cli_sessions_dir)?.count(), 0)?;
      equal(rebuild()?.len(), 1)
    })
  }

  #[test]
  fn unsafe_paths_and_mismatched_headers_are_never_offered_for_cleanup() -> TestResult {
    let roots = session_paths();
    fs::create_dir_all(&roots.cli_sessions_dir)?;
    fs::create_dir_all(roots.sessions_dir.join("ws"))?;
    fs::create_dir_all(roots.cli_v3_sessions_dir.join("ws/other"))?;
    fs::create_dir_all(roots.cli_sessions_dir.join("sess_one"))?;
    fs::write(roots.cli_sessions_dir.join("one.json"), r#"{"session_id":"two"}"#)?;
    for (source, folder, id) in [
      (Source::Cli, "", "../two"),
      (Source::Cli, "", "one:stream"),
      (Source::Ide, "ws", "sessions"),
      (Source::Ide, "ws", "SESSIONS"),
      (Source::Ide, "..", "one"),
      (Source::Unified, "ws", "other"),
      (Source::Unified, "cli", "sess_one"),
    ] {
      equal(
        (source, folder, id, Pair::resolve(&roots, source, folder, id).is_err()),
        (source, folder, id, true),
      )?;
    }
    let legacy = Pair::resolve(&roots, Source::Cli, "", "sessions")?;
    equal(legacy.header, roots.cli_sessions_dir.join("sessions.json"))?;
    let pair = Pair::resolve(&roots, Source::Cli, "", "one")?;
    equal(pair.preview(&roots, false, String::new()).is_err(), true)?;
    Ok(())
  }

  #[cfg(unix)]
  #[test]
  fn cleanup_checks_each_directory_up_to_and_including_the_session_root() -> TestResult {
    use std::os::unix::fs::symlink;

    let roots = session_paths();
    let workspace = roots.cli_v3_sessions_dir.join("workspace");
    fs::create_dir_all(workspace.join("sess_one"))?;
    symlink(&workspace, roots.cli_v3_sessions_dir.join("redirect"))?;
    equal(Pair::resolve(&roots, Source::Unified, "redirect", "sess_one").is_err(), true)?;
    // A linked application storage directory can contain a regular session root.
    symlink(&roots.cli_v3_sessions_dir, &roots.global_storage)?;
    fs::create_dir_all(roots.sessions_dir.join("workspace"))?;
    let pair = Pair::resolve(&roots, Source::Ide, "workspace", "one")?;
    equal(pair.body, roots.sessions_dir.join("workspace/one.json"))?;
    let linked = Paths {
      sessions_dir: roots.global_storage.clone(),
      ..roots.clone()
    };
    equal(Pair::resolve(&linked, Source::Ide, "workspace", "one").is_err(), true)
  }

  #[cfg(unix)]
  #[test]
  fn linked_transcripts_cannot_be_managed() -> TestResult {
    use std::os::unix::fs::symlink;
    let roots = session_paths();
    fs::create_dir_all(&roots.cli_sessions_dir)?;
    let pair = Pair::resolve(&roots, Source::Cli, "", "one")?;
    fs::write(&pair.header, r#"{"session_id":"one"}"#)?;
    symlink(&pair.header, &pair.body)?;
    equal(stamp(&pair.body).is_err(), true)?;
    equal(pair.preview(&roots, false, String::new()).is_err(), true)
  }
}

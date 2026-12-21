//! Index complete CLI records incrementally and refresh IDE sessions when the file changes.

pub(in crate::backend) mod replay;
use std::cmp::Reverse;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Read as _;
use std::io::Seek as _;
use std::io::SeekFrom;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::mpsc::sync_channel;
use std::thread;
use std::time::Duration;
use std::time::Instant;

use chrono::Utc;
#[cfg(test)]
use parking_lot::Mutex;
use rusqlite::Connection;
use rusqlite::OptionalExtension as _;
use rusqlite::params;
use serde_json::Value;

use super::IndexStats;
use super::checkpoint;
use super::checkpoint::Checkpoint;
use super::db;
use super::progress;
use super::progress::Run;
use super::progress::Work;
use super::progress::millis;
use super::query;
use crate::backend::parallel;
use crate::backend::sessions::catalog;
use crate::backend::sessions::cli::CliSessionMeta;
use crate::backend::sessions::cli::Usage;
use crate::backend::sessions::cli::trace;
use crate::backend::sessions::entries;
use crate::backend::sessions::ide::get_ide_session_text;
use crate::backend::sessions::insights::timestamp;
use crate::backend::sessions::modified_ms;
#[cfg(test)]
use crate::backend::sessions::paths;
use crate::backend::sessions::paths::Paths;
use crate::backend::sessions::text_field;
use crate::backend::sessions::types::Source;

/// The FTS table stores session IDs as unindexed metadata. Resolve them through the primary key.
pub(super) const REMOVE_TEXT: &str = "DELETE FROM messages_fts WHERE rowid IN (SELECT fts_id FROM message_rows WHERE session_id=?1)";

/// Limit the indexed prefix to this many UTF-8 bytes.
const MAX_MSG_BYTES: usize = 100_000;

/// Complete JSONL bytes per parsed trace in the isolated benchmark process.
#[cfg(all(test, unix))]
pub(in crate::backend) static TRACE_READS: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// Session metadata and the file that determines when the index needs a refresh.
struct Descriptor {
  /// Primary key shared by the metadata, message, and offset tables.
  session_id:     String,
  /// File format used to extract text.
  source:         Source,
  /// Workspace key recognized by the UI.
  workspace_id:   String,
  /// Directory used by the workspace filter.
  workspace_path: String,
  /// Sidebar title at index time.
  title:          String,
  /// Model from the header or IDE session body.
  model:          String,
  /// Sort time in Unix milliseconds.
  date:           i64,
  /// Last update time recorded by the session.
  updated_at:     i64,
  /// Credits reported in the session header.
  total_cost:     f64,
  /// JSONL trace or IDE session file.
  primary_file:   PathBuf,
}

/// Read the headers without opening IDE execution files.
#[allow(
  clippy::single_call_fn,
  reason = "Session discovery selects a primary file for each supported storage format."
)]
fn enumerate(paths: &Paths, snapshot: &catalog::Catalog) -> impl Iterator<Item = Descriptor> {
  let cli = snapshot.distinct().filter_map(|metadata| cli_descriptor(paths, metadata));
  cli.chain(ide_descriptors(paths, snapshot))
}

/// Construct one descriptor without listing unrelated sessions.
fn cli_descriptor(paths: &Paths, metadata: &CliSessionMeta) -> Option<Descriptor> {
  let source = Source::for_cli_version(metadata.version);
  let primary_file = if source == Source::Unified {
    metadata.v3_dir.as_ref()?.join("messages.jsonl")
  } else {
    paths.cli_sessions_dir.join(format!("{}.jsonl", metadata.session_id))
  };
  Some(Descriptor {
    date: metadata.activity(),
    session_id: metadata.session_id.clone(),
    source,
    workspace_id: catalog::workspace_key(source, &metadata.cwd),
    workspace_path: metadata.cwd.clone(),
    title: metadata.title.clone(),
    model: metadata.model.clone(),
    updated_at: metadata.updated_at,
    total_cost: metadata.usage.get().map_or(0.0, |usage| usage.total_cost),
    primary_file,
  })
}
/// IDE sessions use one JSON file per conversation.
fn ide_descriptors(paths: &Paths, snapshot: &catalog::Catalog) -> impl Iterator<Item = Descriptor> {
  snapshot.ide.iter().flat_map(|workspace| {
    let directory = paths
      .sessions_dir
      .join(workspace.id.strip_prefix("ide:").unwrap_or(&workspace.id));
    workspace
      .sessions
      .iter()
      .filter(|session| !session.id.is_empty())
      .map(move |session| Descriptor {
        primary_file:   directory.join(format!("{}.json", session.id)),
        session_id:     session.id.clone(),
        source:         Source::Ide,
        workspace_id:   workspace.id.clone(),
        workspace_path: workspace.path.clone(),
        title:          session.title.clone(),
        model:          String::new(),
        date:           session.date,
        updated_at:     session.date,
        total_cost:     0.0,
      })
  })
}

/// A searchable speaker and text pair. Tool inputs and outputs stay out of the index.
#[derive(Debug, PartialEq, Eq)]
struct MsgRow {
  /// Time assigned by the source.
  at:   Option<i64>,
  /// Transcript speaker.
  role: String,
  /// Searchable prefix ending on a character boundary.
  text: String,
}

impl MsgRow {
  /// Omit empty messages and cap large bodies without splitting a code point.
  fn from_text(role: &str, content: &str) -> Option<Self> {
    if content.trim().is_empty() {
      return None;
    }
    Some(Self {
      at:   None,
      role: role.to_owned(),
      text: content.get(..content.floor_char_boundary(MAX_MSG_BYTES))?.to_owned(),
    })
  }

  /// Extract only prompts and assistant replies from the two CLI layouts.
  #[allow(
    clippy::single_call_fn,
    reason = "The search projection excludes tool events from both trace formats."
  )]
  fn from_event(record: &Value, source: Source) -> Option<Self> {
    match source {
      Source::Unified => {
        let payload = record.get("payload")?;
        let role = text_field(payload, "type")?;
        if !matches!(role, "user" | "assistant") {
          return None;
        }
        Self::from_text(role, text_field(payload, "content")?)
      }
      Source::Cli => {
        let role = match text_field(record, "kind")? {
          "Prompt" => "user",
          "AssistantMessage" => "assistant",
          _ => return None,
        };
        Self::from_text(role, &trace::legacy_text(entries(record.get("data")?, "content")))
      }
      Source::Ide => None,
    }
  }
}

/// Resume position and file identity stored together after each update.
#[derive(Debug, Default, PartialEq, Eq)]
struct State {
  /// First byte not covered by the last complete record.
  byte_offset: i64,
  /// Length of the last observed file in bytes.
  file_size:   i64,
  /// File modification time in Unix milliseconds.
  mtime_ms:    i64,
  /// Number of rows already in the search index.
  msg_count:   i64,
  /// IDE file stamp or a CLI checkpoint with a validated resume boundary.
  fingerprint: Option<String>,
}

impl State {
  /// Read a previous offset, distinguishing a missing row from an invalid offset.
  #[allow(
    clippy::single_call_fn,
    reason = "State decoding validates stored offsets before incremental indexing."
  )]
  fn load(conn: &Connection, id: &str) -> Result<Option<Self>, String> {
    conn
      .prepare_cached("SELECT byte_offset, file_size, mtime_ms, msg_count, fingerprint FROM index_state WHERE session_id = ?1")
      .map_err(|error| error.to_string())?
      .query_row([id], |row| {
        Ok(Self {
          byte_offset: row.get(0)?,
          file_size:   row.get(1)?,
          mtime_ms:    row.get(2)?,
          msg_count:   row.get(3)?,
          fingerprint: row.get(4)?,
        })
      })
      .optional()
      .map_err(|error| format!("read index state: {error}"))
  }

  /// Save the file identity with the offsets of the messages just indexed.
  #[allow(
    clippy::single_call_fn,
    reason = "This write persists the file fingerprint and resume offset together."
  )]
  fn save(&self, conn: &Connection, session: &Descriptor) -> Result<(), String> {
    conn
      .prepare_cached(
        "INSERT INTO index_state (session_id, file_path, byte_offset, file_size, mtime_ms, msg_count, fingerprint)
         VALUES (?1,?2,?3,?4,?5,?6,?7)
         ON CONFLICT(session_id) DO UPDATE SET
            file_path=excluded.file_path, byte_offset=excluded.byte_offset, file_size=excluded.file_size,
            mtime_ms=excluded.mtime_ms, msg_count=excluded.msg_count, fingerprint=excluded.fingerprint",
      )
      .and_then(|mut statement| {
        statement.execute(params![
          session.session_id,
          session.primary_file.to_string_lossy(),
          self.byte_offset,
          self.file_size,
          self.mtime_ms,
          self.msg_count,
          self.fingerprint
        ])
      })
      .map(drop)
      .map_err(|error| format!("upsert state: {error}"))
  }
}

/// Update the header without losing a previously extracted model when the new one is empty.
#[allow(
  clippy::single_call_fn,
  reason = "The metadata upsert preserves an existing model when a header omits it."
)]
fn upsert_session(conn: &Connection, session: &Descriptor, model: &str, message_count: i64, cost: f64) -> Result<(), String> {
  conn
    .prepare_cached(
      "INSERT INTO sessions
      (session_id, source, workspace_id, workspace_path, title, model, date, updated_at, message_count, total_cost, on_disk, indexed_at)
      VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,1,?11)
      ON CONFLICT(session_id) DO UPDATE SET
        source=excluded.source, workspace_id=excluded.workspace_id, workspace_path=excluded.workspace_path, title=excluded.title,
        model=CASE WHEN excluded.model != '' THEN excluded.model ELSE sessions.model END,
        date=excluded.date, updated_at=excluded.updated_at, message_count=excluded.message_count,
        total_cost=excluded.total_cost, on_disk=1, indexed_at=excluded.indexed_at",
    )
    .and_then(|mut statement| {
      statement.execute(params![
        session.session_id,
        session.source.as_str(),
        session.workspace_id,
        session.workspace_path,
        session.title,
        model,
        session.date,
        session.updated_at,
        message_count,
        cost,
        Utc::now().timestamp_millis()
      ])
    })
    .map(drop)
    .map_err(|error| format!("upsert session: {error}"))
}

/// A worker produces rows and their new resume state together.
struct Update {
  /// Discard previously indexed text for changed or truncated files.
  replace:  bool,
  /// First row number to append.
  first:    i64,
  /// Text extracted from complete records.
  messages: Vec<MsgRow>,
  /// State corresponding to exactly these rows.
  state:    State,
  /// Effective session model.
  model:    String,
  /// Credits reported through the new cursor.
  cost:     f64,
}

impl Update {
  /// The caller holds a transaction covering text, header, and cursor.
  fn write(&self, conn: &Connection, session: &Descriptor) -> Result<(), String> {
    if self.replace {
      write_result(
        conn.execute("DELETE FROM message_times WHERE session_id=?1", [&session.session_id]),
        "delete timestamps",
      )?;
      write_result(conn.execute(REMOVE_TEXT, [&session.session_id]), "delete messages")?;
      write_result(
        conn.execute("DELETE FROM message_rows WHERE session_id=?1", [&session.session_id]),
        "delete message lookup",
      )?;
    }
    if !self.messages.is_empty() {
      self.write_messages(conn, session)?;
    }
    upsert_session(conn, session, &self.model, self.state.msg_count, self.cost)?;
    self.state.save(conn, session)
  }

  /// Pair each indexed message with its event time in the same transaction.
  #[allow(
    clippy::single_call_fn,
    reason = "Prepare both insert statements once per batch of messages."
  )]
  fn write_messages(&self, conn: &Connection, session: &Descriptor) -> Result<(), String> {
    let mut stamp = conn
      .prepare_cached("INSERT INTO message_times(session_id,msg_index,recorded_at) VALUES (?1,?2,?3)")
      .map_err(|error| error.to_string())?;
    let mut lookup = conn
      .prepare_cached("INSERT INTO message_rows VALUES (?1,?2,?3)")
      .map_err(|error| error.to_string())?;
    let mut insert = conn
      .prepare_cached("INSERT INTO messages_fts (session_id, role, msg_index, content) VALUES (?1, ?2, ?3, ?4)")
      .map_err(|error| format!("prepare insert: {error}"))?;
    for (index, message) in (self.first..self.state.msg_count).zip(&self.messages) {
      if let Some(at) = message.at {
        write_result(stamp.execute(params![session.session_id, index, at]), "index timestamp")?;
      }
      write_result(
        insert.execute(params![session.session_id, message.role, index, message.text]),
        "insert message",
      )?;
      write_result(
        lookup.execute(params![session.session_id, index, conn.last_insert_rowid()]),
        "insert message lookup",
      )?;
    }
    Ok(())
  }
}

/// A complete record advances the cursor even when it carries no searchable text.
#[allow(
  clippy::single_call_fn,
  reason = "Complete-line parsing determines both the searchable rows and the resume offset."
)]
fn extract_jsonl(input: impl BufRead, source: Source, usage: &mut Usage) -> io::Result<(Vec<MsgRow>, u64)> {
  let range = parse_lines(input, source, usage, |_| {})?;
  let rows = range
    .rows
    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "No readable records in the complete lines"))?;
  Ok((rows, range.consumed))
}

/// Index eligibility belongs to the current byte range, independently of older events.
struct ParsedRange {
  /// Bytes up to the last complete record, including malformed lines.
  consumed: u64,
  /// Only an entirely malformed range is ineligible. A partial line can wait for an append.
  rows:     Option<Vec<MsgRow>>,
}

/// Feed complete records to the search and measurement projections in a single pass.
fn parse_lines(
  mut input: impl BufRead,
  source: Source,
  usage: &mut Usage,
  mut observe: impl FnMut(Option<Value>),
) -> io::Result<ParsedRange> {
  let mut line = Vec::new();
  let mut consumed = 0_u64;
  let mut messages = Vec::new();
  let mut valid = false;
  loop {
    line.clear();
    let length = input.read_until(b'\n', &mut line)?;
    let Some(body) = line.strip_suffix(b"\n") else {
      break;
    };
    consumed = consumed
      .checked_add(u64::try_from(length).map_err(|_error| io::ErrorKind::InvalidData)?)
      .ok_or(io::ErrorKind::InvalidData)?;
    let Ok(record) = serde_json::from_str::<Value>(&String::from_utf8_lossy(body)) else {
      observe(None);
      continue;
    };
    valid = true;
    if source == Source::Unified
      && let Some(payload) = record.get("payload")
    {
      usage.record(payload);
    }
    if let Some(mut message) = MsgRow::from_event(&record, source) {
      message.at = timestamp(&record);
      messages.push(message);
    }
    observe(Some(record));
  }
  Ok(ParsedRange {
    consumed,
    rows: (valid || consumed == 0).then_some(messages),
  })
}

/// Resume only when file identity and the indexed prefix agree.
#[allow(
  clippy::single_call_fn,
  reason = "Trace resume validation and read limits share a single file handle."
)]
fn read_trace(session: &Descriptor, metadata: &fs::Metadata, prior: Option<&State>, update: &mut Update) -> Result<bool, String> {
  let identity = checkpoint::identity(&session.primary_file, metadata);
  let saved = prior
    .and_then(|state| Checkpoint::decode(state.fingerprint.as_deref()?))
    .filter(|saved| saved.identity == identity);
  if saved.is_some() && prior.is_some_and(|state| state.file_size == update.state.file_size && state.mtime_ms == update.state.mtime_ms) {
    return Ok(false);
  }
  let mut file = fs::File::open(&session.primary_file).map_err(|error| error.to_string())?;
  let mut offset = 0;
  let mut usage = Usage::default();
  if let (Some(state), Some(checkpoint)) = (prior, saved) {
    let cursor = u64::try_from(state.byte_offset).map_err(|error| format!("invalid index offset: {error}"))?;
    if metadata.len() >= cursor
      && update.state.file_size > state.file_size
      && checkpoint.matches(&mut file, cursor).map_err(|error| error.to_string())?
    {
      offset = cursor;
      update.first = state.msg_count;
      update.replace = false;
      usage = checkpoint.usage;
    }
  }
  let position = file.seek(SeekFrom::Start(offset)).map_err(|error| error.to_string())?;
  if position != offset {
    return Err("could not resume at saved offset".into());
  }
  let reader = BufReader::new((&mut file).take(metadata.len().saturating_sub(offset)));
  let (rows, consumed) = match replay::take(&session.primary_file, metadata, offset, &mut usage) {
    Some(found) => found,
    None => extract_jsonl(reader, session.source, &mut usage).map_err(|error| error.to_string())?,
  };
  #[cfg(all(test, unix))]
  TRACE_READS.lock().push(consumed);
  let end = offset.checked_add(consumed).ok_or("index offset overflow")?;
  update.state.byte_offset = i64::try_from(end).map_err(|error| error.to_string())?;
  if session.source == Source::Unified {
    update.cost = usage.total_cost;
  }
  update.state.fingerprint = Some(Checkpoint::encode(&mut file, identity, end, &usage)?);
  update.messages = rows;
  Ok(true)
}

/// Filesystem work runs on workers without sharing the writer connection.
#[allow(
  clippy::single_call_fn,
  reason = "Extraction selects the format and validates the resulting file state before publication."
)]
fn extract(paths: &Paths, session: &Descriptor, metadata: &fs::Metadata, previous: Option<&State>) -> Result<Option<Update>, String> {
  let size = i64::try_from(metadata.len()).map_err(|error| error.to_string())?;
  let modified = modified_ms(metadata);
  let mut update = Update {
    replace:  previous.is_some(),
    first:    0,
    messages: Vec::new(),
    state:    State {
      file_size: size,
      mtime_ms: modified,
      ..State::default()
    },
    model:    session.model.clone(),
    cost:     session.total_cost,
  };
  match session.source {
    Source::Ide => {
      let fingerprint = format!("v2:{size}:{modified}");
      if previous.and_then(|prior| prior.fingerprint.as_ref()) == Some(&fingerprint) {
        return Ok(None);
      }
      let directory = session.workspace_id.strip_prefix("ide:").unwrap_or(&session.workspace_id);
      let (selected, history) = get_ide_session_text(paths, directory, &session.session_id)?;
      if !selected.is_empty() {
        update.model = selected;
      }
      update.messages = history
        .iter()
        .filter_map(|entry| {
          let mut row = MsgRow::from_text(&entry.0, &entry.1)?;
          row.at = entry.2;
          Some(row)
        })
        .collect();
      update.state.byte_offset = size;
      update.state.fingerprint = Some(fingerprint);
    }
    Source::Cli | Source::Unified => {
      if !read_trace(session, metadata, previous, &mut update)? {
        return Ok(None);
      }
    }
  }
  let after = fs::metadata(&session.primary_file).map_err(|error| error.to_string())?;
  if metadata.len() != after.len() || metadata.modified().ok() != after.modified().ok() {
    return Err("session changed while being indexed".into());
  }
  let added = i64::try_from(update.messages.len()).map_err(|error| error.to_string())?;
  update.state.msg_count = update.first.checked_add(added).ok_or("message count overflow")?;
  Ok(Some(update))
}

/// Label a database write failure with the operation that failed.
fn write_result(result: rusqlite::Result<usize>, operation: &str) -> Result<(), String> {
  result.map(drop).map_err(|error| format!("{operation}: {error}"))
}

/// Keep indexed messages available after their session disappears.
#[allow(
  clippy::single_call_fn,
  reason = "Archival reconciles the index with the full set of observed ids."
)]
fn mark_archived(conn: &Connection, seen: &HashSet<String>) -> Result<(), String> {
  let mut select = conn
    .prepare("SELECT session_id,on_disk FROM sessions")
    .map_err(|error| format!("select on_disk: {error}"))?;
  let ids = select
    .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?)))
    .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
    .map_err(|error| format!("query on_disk: {error}"))?;
  drop(select);
  let changes = conn.unchecked_transaction().map_err(|error| error.to_string())?;
  for (id, active) in ids {
    let present = seen.contains(&id);
    if active != present {
      write_result(
        changes.execute("UPDATE sessions SET on_disk = ?2 WHERE session_id = ?1", params![id, present]),
        "mark archived",
      )?;
    }
  }
  changes.commit().map_err(|error| error.to_string())
}

/// Limit both queued results and the size of each writer transaction.
const BATCH_SIZE: usize = 128;
/// Flush large payloads before accepting additional messages.
const MAX_BATCH_BYTES: usize = 4 * 1024 * 1024;

/// Serialize test refreshes that share a database.
#[cfg(test)]
static INDEX_LOCK: Mutex<()> = Mutex::new(());

/// Publish the header, timestamps, lookup, messages, and cursor together.
#[allow(
  clippy::single_call_fn,
  reason = "The savepoint isolates a failed session from the other sessions in the transaction."
)]
fn write_update(tx: &mut rusqlite::Transaction<'_>, session: &Descriptor, update: &Update) -> Result<(), String> {
  let savepoint = tx.savepoint().map_err(|error| error.to_string())?;
  if let Err(error) = update.write(&savepoint, session) {
    savepoint
      .finish()
      .map_err(|reason| format!("{error}, rollback failed. {reason}"))?;
    return Err(error);
  }
  savepoint.commit().map_err(|error| error.to_string())
}

/// A completed extraction stays with its old cursor until the transaction commits.
struct Ready<'a> {
  /// Session that owns these messages.
  session:  &'a Descriptor,
  /// Distinguish updates from first visits.
  previous: Option<i64>,
  /// Unchanged files have no pending writes.
  result:   Result<Option<Update>, String>,
  /// Time spent reading the file.
  elapsed:  Duration,
  /// Worker that parsed this session.
  reader:   thread::ThreadId,
}

/// Stream completed reads through a bounded channel to limit memory use.
#[allow(
  clippy::single_call_fn,
  reason = "The thread scope owns reader lifetimes independently of archive reconciliation."
)]
fn pipeline(conn: &Connection, paths: &Paths, batch: &[Descriptor], run: &mut Run<'_>) -> Result<(), String> {
  let pending = batch
    .iter()
    .map(|session| {
      let state = if run.rebuilding {
        Ok(None)
      } else {
        State::load(conn, &session.session_id)
      };
      state.map(|prior| (session, prior))
    })
    .collect::<Result<Vec<_>, _>>()?;
  run.publish("Reading files", true);
  thread::scope(|scope| {
    let (send, receive) = sync_channel(parallel::readers().min(batch.len()).min(BATCH_SIZE));
    let jobs = &pending;
    let _producer = scope.spawn(move || {
      parallel::background(jobs, progress::wait, |&(session, ref previous)| {
        let start = Instant::now();
        let file = session.primary_file.file_name().unwrap_or_default().to_string_lossy();
        let result = fs::metadata(&session.primary_file)
          .map_err(|error| format!("Cannot read {file}. {error}"))
          .and_then(|md| extract(paths, session, &md, previous.as_ref()));
        let _sent = send.send(Ready {
          session,
          previous: previous.as_ref().map(|state| state.byte_offset),
          result,
          elapsed: start.elapsed(),
          reader: thread::current().id(),
        });
      });
    });
    consume(conn, &receive, run)
  })
}

/// Drain complete sessions without holding SQLite locks while waiting for readers.
#[allow(
  clippy::single_call_fn,
  reason = "The receiver owns the wait loop and tracks worker activity across transactions."
)]
fn consume(conn: &Connection, receive: &Receiver<Ready<'_>>, run: &mut Run<'_>) -> Result<(), String> {
  let mut readers = HashSet::new();
  let mut ended = false;
  while !ended {
    let start = Instant::now();
    let completed = receive_batch(receive, &mut ended, || start.elapsed());
    run.state.wait_ms = run.state.wait_ms.saturating_add(millis(start.elapsed()));
    if completed.is_empty() {
      run.publish("Reading files", false);
      continue;
    }
    commit_batch(conn, completed, run, &mut readers)?;
  }
  Ok(())
}

/// Stop collecting after the latency or payload limit, whichever comes first.
#[allow(
  clippy::single_call_fn,
  reason = "The receiver enforces both memory and latency limits before opening a transaction."
)]
fn receive_batch<'a>(receive: &Receiver<Ready<'a>>, ended: &mut bool, elapsed: impl Fn() -> Duration) -> Vec<Ready<'a>> {
  let mut completed = Vec::with_capacity(BATCH_SIZE);
  let mut bytes = 0_usize;
  loop {
    let timeout = if completed.is_empty() { 200 } else { 4 };
    match receive.recv_timeout(Duration::from_millis(timeout)) {
      Ok(ready) => {
        if let Ok(Some(ref update)) = ready.result {
          bytes = update
            .messages
            .iter()
            .fold(bytes, |bytes_so_far, message| bytes_so_far.saturating_add(message.text.len()));
        }
        completed.push(ready);
        if completed.len() >= BATCH_SIZE || bytes >= MAX_BATCH_BYTES || elapsed() >= Duration::from_millis(50) {
          break;
        }
      }
      Err(RecvTimeoutError::Timeout) => break,
      Err(RecvTimeoutError::Disconnected) => {
        *ended = true;
        break;
      }
    }
  }

  completed
}

/// Do not open a write transaction for a batch of unchanged files.
#[allow(
  clippy::single_call_fn,
  reason = "One transaction publishes the counters and writes for a complete batch."
)]
fn commit_batch(
  conn: &Connection,
  completed: Vec<Ready<'_>>,
  run: &mut Run<'_>,
  readers: &mut HashSet<thread::ThreadId>,
) -> Result<(), String> {
  let started = Instant::now();
  // FTS5 flushes pending terms at savepoint boundaries. Keep a whole healthy batch together.
  // If any statement fails, roll back before retrying this batch with per-session isolation.
  let writes = completed
    .iter()
    .filter_map(|ready| ready.result.as_ref().ok()?.as_ref().map(|update| (ready.session, update)));
  let mut isolated = None;
  let wrote = writes.clone().next().is_some();
  if wrote {
    let tx = conn.unchecked_transaction().map_err(|error| error.to_string())?;
    if let Err(reason) = writes.clone().try_for_each(|(session, update)| update.write(&tx, session)) {
      tx.rollback()
        .map_err(|error| format!("{reason}, batch rollback failed. {error}"))?;
      isolated = Some(conn.unchecked_transaction().map_err(|error| error.to_string())?);
    } else {
      tx.commit().map_err(|error| format!("Cannot commit index updates. {error}"))?;
    }
  }
  for ready in completed {
    let id = &ready.session.session_id;
    let _new = readers.insert(ready.reader);
    run.state.readers = readers.len();
    run.state.read_ms = run.state.read_ms.saturating_add(millis(ready.elapsed));
    run.state.done = run.state.done.saturating_add(1);
    match ready.result {
      Ok(Some(update)) => {
        if let Some(writer) = isolated.as_mut()
          && let Err(error) = write_update(writer, ready.session, &update)
        {
          run.fail(id, &error);
          continue;
        }
        let offset = if update.replace {
          0
        } else {
          ready.previous.unwrap_or_default()
        };
        run.state.bytes = run
          .state
          .bytes
          .saturating_add(update.state.byte_offset.saturating_sub(offset).unsigned_abs());
        run.state.messages = run.state.messages.saturating_add(update.messages.len());
        if ready.previous.is_some() {
          run.state.updated = run.state.updated.saturating_add(1);
        } else {
          run.state.added = run.state.added.saturating_add(1);
        }
      }
      Ok(None) => run.state.unchanged = run.state.unchanged.saturating_add(1),
      Err(error) => {
        run.fail(id, &error);
        run
          .failures
          .extend([(id.clone(), (ready.session.source, ready.session.primary_file.clone(), error))]);
      }
    }
  }
  if let Some(writer) = isolated {
    writer
      .commit()
      .map_err(|reason| format!("Cannot commit index updates. {reason}"))?;
  }
  if wrote {
    run.state.write_ms = run.state.write_ms.saturating_add(millis(started.elapsed()));
    run.publish("Writing messages", false);
  } else {
    run.publish("Checking files", false);
  }
  Ok(())
}

/// Exercise the production writer on a supplied database.
#[cfg(test)]
fn index_batch(conn: &Connection, paths: &Paths, batch: &[Descriptor], _force: bool) -> Result<(), String> {
  db::backfill_rows(conn, |_| {})?;
  pipeline(conn, paths, batch, &mut Run::new(None))
}

/// Exercise search indexing without starting Tauri.
#[cfg(test)]
pub(in crate::backend) fn refresh(paths: &Paths, force: bool) -> Result<IndexStats, String> {
  let _guard = INDEX_LOCK.lock();
  refresh_with(
    paths,
    &Work {
      scan: true,
      rebuild: force,
      ..Work::default()
    },
    &mut Run::new(None),
  )
}

/// Exercise one notification through the normal writer without starting a desktop queue.
#[cfg(all(test, unix))]
#[allow(
  clippy::single_call_fn,
  reason = "The isolated benchmark measures a targeted append separately from full reconciliation."
)]
pub(in crate::backend) fn targeted(paths: &Paths, id: &str) -> Result<IndexStats, String> {
  let pass = Work {
    ids: [id.to_owned()].into(),
    ..Work::default()
  };
  refresh_with(paths, &pass, &mut Run::new(None))
}

/// Only a complete discovery can prove that a session has disappeared.
#[allow(
  clippy::single_call_fn,
  reason = "The writer handles both one-file updates and full inventory reconciliation."
)]
pub(super) fn refresh_with(paths: &Paths, work: &Work, run: &mut Run<'_>) -> Result<IndexStats, String> {
  let conn = db::open()?;
  conn
    .execute_batch("PRAGMA cache_size=-65536; PRAGMA wal_autocheckpoint=8192;")
    .map_err(|error| error.to_string())?;
  run.rebuilding = work.rebuild;
  if work.rebuild {
    run.publish("Rebuilding", true);
    let clear = conn.unchecked_transaction().map_err(|error| error.to_string())?;
    clear
      .execute_batch(
        "DROP TABLE messages_fts; DELETE FROM message_rows; DELETE FROM message_times; DELETE FROM index_state; DELETE FROM sessions;",
      )
      .and_then(|()| clear.execute_batch(db::TEXT_SCHEMA))
      .map_err(|error| error.to_string())?;
    clear.commit().map_err(|error| error.to_string())?;
  }
  run.publish("Checking message lookup", true);
  db::backfill_rows(&conn, |offset| {
    progress::wait();
    run.state.migrated = offset;
    run.publish("Upgrading message lookup", false);
  })?;
  let discovery = Instant::now();
  run.publish("Discovering sessions", true);
  let snapshot = catalog::get(paths);
  let (batch, seen) = schedule(paths, &snapshot, work);
  run.state.total = batch.len();
  run.publish("Preparing readers", true);
  run.state.discovery_ms = millis(discovery.elapsed());
  pipeline(&conn, paths, &batch, run)?;
  if work.scan {
    mark_archived(&conn, &seen)?;
  }
  run.state.database_bytes = conn
    .query_row("SELECT page_count*page_size FROM pragma_page_count,pragma_page_size", [], |row| {
      row.get::<_, i64>(0)
    })
    .map_err(|error| error.to_string())?
    .unsigned_abs();
  query::index_stats(&conn)
}

/// Select one file per session and put the active workspaces first.
#[allow(
  clippy::single_call_fn,
  reason = "Determine the archive inventory and read order before the writer starts processing files."
)]
fn schedule(paths: &Paths, snapshot: &catalog::Catalog, work: &Work) -> (Vec<Descriptor>, HashSet<String>) {
  let mut seen = HashSet::new();
  let mut batch: Vec<_> = if work.scan {
    enumerate(paths, snapshot)
      .filter(|descriptor| seen.insert(descriptor.session_id.clone()))
      .collect()
  } else {
    let mut requests: Vec<_> = work
      .ids
      .iter()
      .filter_map(|id| cli_descriptor(paths, snapshot.find(id)?))
      .collect();
    if requests.len() != work.ids.len() {
      requests.extend(
        ide_descriptors(paths, snapshot)
          .filter(|descriptor| work.ids.contains(&descriptor.session_id) && snapshot.find(&descriptor.session_id).is_none())
          .filter(|descriptor| seen.insert(descriptor.session_id.clone())),
      );
    }
    requests
  };
  batch.sort_by(|left, right| {
    (!work.priority.contains(&left.workspace_path), Reverse(left.date), &left.session_id).cmp(&(
      !work.priority.contains(&right.workspace_path),
      Reverse(right.date),
      &right.session_id,
    ))
  });
  (batch, seen)
}

#[cfg(test)]
mod tests {
  use std::io::Write as _;
  use std::slice;
  use std::time::Duration;

  use serde_json::json;

  use super::*;
  use crate::backend::search::SearchFilters;
  use crate::backend::search::SearchHit;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  use crate::backend::test_support::session_paths;
  use crate::backend::test_support::temporary_path;
  use crate::backend::test_support::write_ide;
  use crate::backend::test_support::write_unified;

  #[test]
  fn targeted_reads_prioritize_selected_workspaces_and_resolve_duplicate_ids_once() -> TestResult {
    let roots = session_paths();
    for (workspace, id, date) in [
      ("L3Byb2o", "older", 1),
      ("L3Byb2ov", "omitted", 4),
      ("L290aGVy", "recent", 3),
      ("duplicate", "shared", 8),
      ("another", "recent", 3),
    ] {
      write_ide(&roots, workspace, date, &json!({"sessionId":id}))?;
    }
    write_unified(
      &roots.cli_v3_sessions_dir.join("ws/sess_shared"),
      &json!({"id":"shared","workspacePaths":["/proj"],"createdAt":"1970-01-01T00:00:01Z"}),
      &[],
    )?;
    let snapshot = catalog::get(&roots);
    let mut work = Work {
      ids: ["shared".into(), "older".into(), "recent".into(), "missing".into()].into(),
      priority: ["/proj".into()].into(),
      ..Work::default()
    };
    let (batch, _) = schedule(&roots, &snapshot, &work);
    equal(
      batch
        .iter()
        .map(|job| (job.session_id.as_str(), job.source))
        .collect::<Vec<_>>(),
      [("shared", Source::Unified), ("older", Source::Ide), ("recent", Source::Ide)],
    )?;
    work.scan = true;
    work.priority.clear();
    let (all, seen) = schedule(&roots, &snapshot, &work);
    equal(seen.len(), 4)?;
    equal(all.iter().map(|job| job.session_id.as_str()).collect::<Vec<_>>(), [
      "shared", "omitted", "recent", "older",
    ])
  }

  #[test]
  fn writer_keeps_the_next_session_queued_at_each_batch_limit() -> TestResult {
    use std::sync::mpsc::channel;

    let roots = session_paths();
    write_ide(&roots, "workspace", 1, &json!({"sessionId":"batch"}))?;
    let snapshot = catalog::get(&roots);
    let session = enumerate(&roots, &snapshot).next().ok_or("Missing batch descriptor")?;
    let check = |sizes: &[usize], elapsed, expected| -> TestResult {
      let (send, receive) = channel();
      for &size in sizes {
        let update = Update {
          replace:  false,
          first:    0,
          messages: vec![MsgRow {
            at:   None,
            role: "user".into(),
            text: "a".repeat(size),
          }],
          state:    State::default(),
          model:    String::new(),
          cost:     0.0,
        };
        send
          .send(Ready {
            session:  &session,
            previous: None,
            result:   Ok(Some(update)),
            elapsed:  Duration::ZERO,
            reader:   thread::current().id(),
          })
          .map_err(|_closed| "Writer channel closed")?;
      }
      drop(send);
      let mut ended = false;
      let first = receive_batch(&receive, &mut ended, || Duration::from_millis(elapsed));
      equal((first.len(), ended), (expected, false))?;
      let tail = receive_batch(&receive, &mut ended, || Duration::ZERO);
      equal((tail.len(), ended), (1, true))
    };
    check(&[1; 129], 0, 128)?;
    check(&[4_194_303, 1, 2], 49, 2)?;
    check(&[4_194_305, 2], 0, 1)?;
    check(&[1, 2], 50, 1)
  }

  /// Exercise a single descriptor through the same batch transaction as a refresh.
  fn index_one(conn: &Connection, paths: &Paths, session: &Descriptor, force: bool) -> Result<(), String> {
    index_batch(conn, paths, slice::from_ref(session), force)
  }

  /// Compare all text and roles to catch any tool inputs or outputs in the index.
  fn check_rows(raw: &str, source: Source, expected: &[(&str, &str)]) -> TestResult {
    let (rows, consumed) = extract_jsonl(raw.as_bytes(), source, &mut Usage::default())?;
    equal(consumed, u64::try_from(raw.len())?)?;
    equal(
      rows
        .iter()
        .map(|row| (row.role.as_str(), row.text.as_str()))
        .collect::<Vec<_>>(),
      expected,
    )
  }

  #[test]
  fn tool_calls_and_results_are_not_indexed() -> TestResult {
    let raw = r#"{"payload":{"type":"user","content":"run the build"}}
{"payload":{"type":"tool_call","toolName":"execute_bash","args":{"command":"cargo build"}}}
{"payload":{"type":"tool_result","toolCallId":"t1","content":"compiled ok"}}
{"payload":{"type":"assistant","content":"the build passed"}}
"#;
    check_rows(raw, Source::Unified, &[
      ("user", "run the build"),
      ("assistant", "the build passed"),
    ])
  }

  #[test]
  fn v2_tool_use_and_results_are_not_indexed() -> TestResult {
    let raw = r#"{"kind":"Prompt","data":{"content":[{"kind":"text","data":"list files"}]}}
{"kind":"AssistantMessage","data":{"content":[{"kind":"text","data":"sure"},{"kind":"toolUse","data":{"name":"fs_read","input":{"path":"/etc"}}}]}}
{"kind":"ToolResults","data":{"content":[{"kind":"toolResult","data":{"content":[{"kind":"text","data":"secret.txt"}]}}]}}
"#;
    check_rows(raw, Source::Cli, &[("user", "list files"), ("assistant", "sure")])
  }

  #[test]
  fn empty_and_unterminated_traces_leave_the_cursor_and_usage_unchanged() -> TestResult {
    check_rows("", Source::Cli, &[])?;
    let turn = r#"{"payload":{"type":"turn_start"}}"#;
    let mut usage = Usage::default();
    let partial = extract_jsonl(turn.as_bytes(), Source::Unified, &mut usage)?;
    equal(partial, (Vec::new(), 0))?;
    equal(usage.turn_count, 0)?;
    let complete = format!("{turn}\r\n");
    let resumed = extract_jsonl(complete.as_bytes(), Source::Unified, &mut usage)?;
    equal(resumed, (Vec::new(), u64::try_from(complete.len())?))?;
    equal(usage.turn_count, 1)
  }

  #[test]
  fn extract_jsonl_only_consumes_complete_lines() -> TestResult {
    let first = "{\"payload\":{\"type\":\"user\",\"content\":\"hello there\"}}\n";
    let raw = format!("{first}{{\"payload\":{{\"type\":\"assistant\",\"content\":\"general kenobi\"}}}}");
    let (messages, consumed) = extract_jsonl(raw.as_bytes(), Source::Unified, &mut Usage::default())?;
    equal(consumed, u64::try_from(first.len())?)?;
    equal(messages, vec![MsgRow {
      at:   None,
      role: "user".into(),
      text: "hello there".into(),
    }])
  }

  #[test]
  fn message_cap_preserves_utf8_boundaries() -> TestResult {
    let prefix = "a".repeat(MAX_MSG_BYTES.saturating_sub(1));
    let body = format!("{prefix}\u{1f310}");
    equal(MsgRow::from_text("user", &body).map(|row| row.text), Some(prefix))
  }

  /// Index an on-disk unified trace into an isolated SQLite database.
  fn indexed(id: &str, contents: &str) -> TestResult<(Connection, Descriptor)> {
    let file = temporary_path("search").with_extension("jsonl");
    fs::write(&file, contents)?;
    let session = Descriptor {
      session_id:     id.to_owned(),
      source:         Source::Unified,
      workspace_id:   "unified:test".into(),
      workspace_path: "/tmp/ws".into(),
      title:          "Test session".into(),
      model:          "auto".into(),
      date:           1000,
      updated_at:     1000,
      total_cost:     0.0,
      primary_file:   file,
    };
    let conn = db::open_in_memory()?;
    index_one(&conn, &paths::resolve(), &session, false)?;
    Ok((conn, session))
  }

  /// Fetch the only matching session.
  fn hit(conn: &Connection, term: &str) -> TestResult<SearchHit> {
    let mut results = query::search(conn, term, &SearchFilters::default(), 10, 0)?;
    equal(results.hits.len(), 1)?;
    results.hits.pop().ok_or_else(|| format!("no match for {term}").into())
  }

  #[test]
  #[cfg(unix)]
  fn search_reads_committed_rows_while_another_connection_has_pending_writes() -> TestResult {
    use crate::backend::test_support::in_test_home;
    in_test_home(|_| {
      let roots = paths::resolve();
      let directory = roots.cli_v3_sessions_dir.join("project/sess_one");
      write_unified(&directory, &json!({"id":"one"}), &[json!({"type":"user","content":"first"})])?;
      equal(refresh(&roots, false)?.message_count, 1)?;
      let writer = db::open()?;
      let transaction = writer.unchecked_transaction()?;
      equal(
        transaction.execute("UPDATE sessions SET title='pending' WHERE session_id='one'", [])?,
        1,
      )?;
      let reader = db::open()?;
      equal(hit(&reader, "first")?.title, "")?;
      transaction.commit()?;
      equal(hit(&reader, "first")?.title, "pending")?;
      mark_archived(&writer, &HashSet::new())?;
      equal(hit(&reader, "first")?.on_disk, false)?;
      equal(refresh(&roots, false)?.on_disk_count, 1)?;
      equal(hit(&reader, "first")?.on_disk, true)
    })
  }

  #[test]
  fn failed_cursor_write_rolls_back_inserted_text_and_header_before_retry() -> TestResult {
    let (conn, session) = indexed("atomic", "{\"payload\":{\"type\":\"user\",\"content\":\"before\"}}\n")?;
    let previous = State::load(&conn, "atomic")?;
    fs::OpenOptions::new()
      .append(true)
      .open(&session.primary_file)?
      .write_all(b"{\"payload\":{\"type\":\"assistant\",\"content\":\"later\"}}\n")?;
    conn.execute_batch("CREATE TRIGGER reject_cursor BEFORE UPDATE ON index_state BEGIN SELECT RAISE(ABORT, 'test failure'); END;")?;
    let roots = session_paths();
    index_one(&conn, &roots, &session, false)?;
    equal(State::load(&conn, "atomic")?, previous)?;
    equal(query::index_stats(&conn)?.message_count, 1)?;
    equal(query::search(&conn, "later", &SearchFilters::default(), 10, 0)?.total, 0)?;
    conn.execute_batch("DROP TRIGGER reject_cursor")?;
    index_one(&conn, &roots, &session, false)?;
    equal(hit(&conn, "later")?.match_count, 1)?;
    equal(query::index_stats(&conn)?.message_count, 2)?;
    fs::remove_file(session.primary_file)?;
    Ok(())
  }

  #[test]
  fn larger_replacement_and_partial_append_have_distinct_resume_rules() -> TestResult {
    let (conn, session) = indexed("changed", "{\"payload\":{\"type\":\"user\",\"content\":\"original\"}}\n")?;
    let roots = session_paths();
    fs::write(
      &session.primary_file,
      "{\"payload\":{\"type\":\"user\",\"content\":\"replacement\"}}\n{\"payload\":",
    )?;
    index_one(&conn, &roots, &session, false)?;
    equal(hit(&conn, "replacement")?.match_count, 1)?;
    equal(query::search(&conn, "original", &SearchFilters::default(), 10, 0)?.total, 0)?;
    fs::OpenOptions::new()
      .append(true)
      .open(&session.primary_file)?
      .write_all(b"{\"type\":\"assistant\",\"content\":\"continuation\"}}\n")?;
    index_one(&conn, &roots, &session, false)?;
    equal(hit(&conn, "continuation")?.match_count, 1)?;
    equal(query::index_stats(&conn)?.message_count, 2)?;
    fs::remove_file(session.primary_file)?;
    Ok(())
  }

  #[test]
  fn same_size_edit_between_the_checkpoint_blocks_replaces_searchable_text() -> TestResult {
    let padding = " ".repeat(2048);
    let record = |word: &str| {
      let contents = json!({"payload":{"type":"user","content":format!("{padding}{word}{padding}")}});
      format!("{contents}\n")
    };
    let (conn, session) = indexed("edited", &record("before"))?;
    let original = fs::metadata(&session.primary_file)?;
    equal(hit(&conn, "before")?.match_count, 1)?;
    fs::write(&session.primary_file, record("edited"))?;
    let file = fs::File::options().write(true).open(&session.primary_file)?;
    file.set_modified(
      original
        .modified()?
        .checked_add(Duration::from_secs(60))
        .ok_or("invalid file time")?,
    )?;
    equal(file.metadata()?.len(), original.len())?;
    drop(file);
    index_one(&conn, &session_paths(), &session, false)?;
    equal(hit(&conn, "edited")?.match_count, 1)?;
    equal(query::search(&conn, "before", &SearchFilters::default(), 10, 0)?.total, 0)?;
    fs::remove_file(session.primary_file)?;
    Ok(())
  }

  #[test]
  fn extraction_rejects_a_change_to_either_length_or_modification_time() -> TestResult {
    let (conn, session) = indexed("changing", "{\"payload\":{\"type\":\"user\",\"content\":\"first\"}}\n")?;
    let paths = session_paths();
    let mut file = fs::File::options().append(true).open(&session.primary_file)?;
    let initial = file.metadata()?;
    let start = initial.modified()?;
    let read = || extract(&paths, &session, &initial, None).map(|update| update.map(|result| result.state.msg_count));
    equal(read()?, Some(1))?;
    file.set_modified(start.checked_add(Duration::from_secs(60)).ok_or("invalid file time")?)?;
    equal(read(), Err("session changed while being indexed".to_owned()))?;
    file.write_all(b"{\"payload\":{\"type\":\"assistant\",\"content\":\"second\"}}\n")?;
    file.set_modified(start)?;
    equal(file.metadata()?.modified()?, start)?;
    equal(read(), Err("session changed while being indexed".to_owned()))?;
    drop(file);
    index_one(&conn, &paths, &session, false)?;
    equal(hit(&conn, "second")?.match_count, 1)?;
    equal(query::index_stats(&conn)?.message_count, 2)?;
    fs::remove_file(session.primary_file)?;
    Ok(())
  }

  #[test]
  fn index_uses_legacy_header_costs_and_cumulative_unified_trace_costs() -> TestResult {
    let paths = session_paths();
    let legacy = json!({
      "session_id":"legacy",
      "session_state":{"conversation_metadata":{"user_turn_metadatas":[{"metering_usage":[{"value":0.75}]}]}}
    });
    fs::create_dir_all(&paths.cli_sessions_dir)?;
    fs::write(paths.cli_sessions_dir.join("legacy.json"), serde_json::to_vec(&legacy)?)?;
    fs::write(paths.cli_sessions_dir.join("legacy.jsonl"), [])?;
    let directory = paths.cli_v3_sessions_dir.join("ws/sess_unified");
    let charge = |credits: f64| json!({"type":"usage_summary","promptTurnSummaries":[{"usage":credits}]});
    write_unified(&directory, &json!({"id":"unified"}), &[charge(1.25)])?;
    let conn = db::open_in_memory()?;
    let sessions: Vec<_> = enumerate(&paths, &catalog::get(&paths)).collect();
    let cost = |id: &str| {
      conn.query_row("SELECT total_cost FROM sessions WHERE session_id=?1", [id], |row| {
        row.get::<_, f64>(0)
      })
    };
    index_batch(&conn, &paths, &sessions, false)?;
    equal((cost("legacy")?, cost("unified")?), (0.75, 1.25))?;
    let mut file = fs::OpenOptions::new().append(true).open(directory.join("messages.jsonl"))?;
    writeln!(file, "{}", json!({"payload":charge(0.5)}))?;
    index_batch(&conn, &paths, &sessions, false)?;
    equal((cost("legacy")?, cost("unified")?), (0.75, 1.75))
  }

  #[test]
  fn malformed_append_preserves_the_index_cursor_with_and_without_live_measurements() -> TestResult {
    for measured in [false, true] {
      let roots = session_paths();
      let directory = roots.cli_v3_sessions_dir.join("ws/sess_active");
      write_unified(&directory, &json!({"id":"sess_active"}), &[
        json!({"type":"user","content":"original"}),
      ])?;
      let conn = db::open_in_memory()?;
      let session = enumerate(&roots, &catalog::get(&roots)).next().ok_or("missing header")?;
      let path = &session.primary_file;
      let observe = || replay::measure(path, session.source, |events, invalid| (events.len(), invalid));
      if measured {
        equal(observe()?, (1, 0))?;
      }
      index_one(&conn, &roots, &session, false)?;
      let before = State::load(&conn, &session.session_id)?.ok_or("missing initial cursor")?;
      let mut file = fs::OpenOptions::new().append(true).open(path)?;
      file.write_all(b"invalid\n")?;
      if measured {
        equal(observe()?, (1, 1))?;
      }
      let mut run = Run::new(None);
      pipeline(&conn, &roots, slice::from_ref(&session), &mut run)?;
      equal(
        run.failures.get(&session.session_id).map(|failure| (failure.0, &failure.1)),
        Some((Source::Unified, path)),
      )?;
      equal(State::load(&conn, &session.session_id)?, Some(before))?;
      equal(hit(&conn, "original")?.match_count, 1)?;
      writeln!(file, "{}", json!({"payload":{"type":"assistant","content":"recovered"}}))?;
      index_one(&conn, &roots, &session, false)?;
      equal(hit(&conn, "recovered")?.match_count, 1)?;
      equal(query::index_stats(&conn)?.message_count, 2)?;
    }
    Ok(())
  }

  #[test]
  fn incremental_append_indexes_only_new_lines() -> TestResult {
    let (conn, session) = indexed("sess-1", "{\"payload\":{\"type\":\"user\",\"content\":\"hello there\"}}\n")?;
    let before = State::load(&conn, &session.session_id)?.ok_or("missing initial offset")?;
    equal(before.msg_count, 1)?;
    equal(before.byte_offset > 0, true)?;
    fs::OpenOptions::new()
      .append(true)
      .open(&session.primary_file)?
      .write_all(b"{\"payload\":{\"type\":\"assistant\",\"content\":\"world domination\"}}\n")?;
    index_one(&conn, &paths::resolve(), &session, false)?;
    let after = State::load(&conn, &session.session_id)?.ok_or("missing new offset")?;
    equal(after.msg_count, 2)?;
    equal(after.byte_offset > before.byte_offset, true)?;
    equal(hit(&conn, "hello")?.on_disk, true)?;
    let appended = hit(&conn, "domination")?;
    equal(appended.match_count, 1)?;
    equal(appended.snippets.is_empty(), false)?;
    fs::remove_file(session.primary_file)?;
    Ok(())
  }

  #[test]
  fn unchanged_file_is_skipped() -> TestResult {
    let (conn, session) = indexed("sess-skip", "{\"payload\":{\"type\":\"user\",\"content\":\"cached content\"}}\n")?;
    let before = State::load(&conn, &session.session_id)?.ok_or("missing initial state")?;
    let metadata = fs::metadata(&session.primary_file)?;
    equal(before.file_size, i64::try_from(metadata.len())?)?;
    equal(before.mtime_ms, modified_ms(&metadata))?;
    let writes = conn.total_changes();
    index_one(&conn, &paths::resolve(), &session, false)?;
    equal(conn.total_changes(), writes)?;
    equal(State::load(&conn, &session.session_id)?, Some(before))?;
    fs::remove_file(session.primary_file)?;
    Ok(())
  }

  #[test]
  fn changed_size_or_timestamp_refreshes_the_resume_point_even_at_eof() -> TestResult {
    use std::time::UNIX_EPOCH;

    let complete = "{\"payload\":{\"type\":\"user\",\"content\":\"hello\"}}\n";
    let (conn, session) = indexed("sess-partial", &format!("{complete}{{"))?;
    let original = State::load(&conn, &session.session_id)?.ok_or("missing initial state")?;
    let file = fs::File::options().write(true).open(&session.primary_file)?;
    let time = file.metadata()?.modified()?;
    file.set_len(u64::try_from(complete.len())?)?;
    file.set_modified(time)?;
    let paths = session_paths();
    index_one(&conn, &paths, &session, false)?;
    let at_end = State::load(&conn, &session.session_id)?.ok_or("missing state after partial line removal")?;
    equal(at_end.file_size, i64::try_from(complete.len())?)?;
    equal(at_end.byte_offset, at_end.file_size)?;
    equal(at_end.mtime_ms, original.mtime_ms)?;
    equal(at_end.msg_count, 1)?;
    file.set_modified(UNIX_EPOCH.checked_add(Duration::from_secs(123)).ok_or("invalid file time")?)?;
    drop(file);
    index_one(&conn, &paths, &session, false)?;
    equal(
      State::load(&conn, &session.session_id)?,
      Some(State {
        mtime_ms: 123_000,
        ..at_end
      }),
    )?;
    equal(hit(&conn, "hello")?.match_count, 1)?;
    fs::remove_file(session.primary_file)?;
    Ok(())
  }

  #[test]
  fn ide_index_replaces_changed_text_and_skips_identical_fingerprints() -> TestResult {
    let paths = session_paths();
    let body = |text: &str, model: &str| {
      json!({
        "sessionId":"editor","selectedModel":model,"history":[{"message":{"role":"user","content":text}}]
      })
    };
    write_ide(&paths, "L3Byb2o", 1000, &body("original", "model-a"))?;
    let sessions: Vec<_> = enumerate(&paths, &catalog::get(&paths)).collect();
    let [ref session] = *sessions.as_slice() else {
      return Err("expected a single IDE session".into());
    };
    let conn = db::open_in_memory()?;
    index_one(&conn, &paths, session, false)?;
    let first = hit(&conn, "original")?;
    equal(first.source, "ide")?;
    equal(first.model, "model-a")?;
    let writes = conn.total_changes();
    index_one(&conn, &paths, session, false)?;
    equal(conn.total_changes(), writes)?;
    write_ide(&paths, "L3Byb2o", 1000, &body("replacement message", ""))?;
    index_one(&conn, &paths, session, false)?;
    equal(query::search(&conn, "original", &SearchFilters::default(), 10, 0)?.total, 0)?;
    equal(hit(&conn, "replacement")?.model, "model-a")?;
    equal(query::index_stats(&conn)?.message_count, 1)
  }

  #[test]
  fn deleted_session_is_archived_but_searchable() -> TestResult {
    let (conn, session) = indexed("sess-del", "{\"payload\":{\"type\":\"user\",\"content\":\"persistent memory\"}}\n")?;
    fs::remove_file(session.primary_file)?;
    mark_archived(&conn, &HashSet::new())?;
    equal(hit(&conn, "persistent")?.on_disk, false)?;
    let stats = query::index_stats(&conn)?;
    equal(stats.archived_count, 1)?;
    equal(stats.on_disk_count, 0)
  }

  #[test]
  fn replacement_reads_only_the_mapped_rows_in_an_upgraded_index() -> TestResult {
    use std::env;

    use rusqlite::StatementStatus;
    let size = env::var("KIRO_BENCH_MESSAGES")
      .map_or(Ok(20000), |raw| raw.parse::<i64>())?
      .max(20000);
    let conn = db::open_in_memory()?;
    equal(
      i64::try_from(conn.execute(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<?1)
      INSERT INTO messages_fts SELECT 's'||(i/10),'user',i,'example' FROM n",
        [size],
      )?)?,
      size,
    )?;
    db::backfill_rows(&conn, |_| {})?;
    let mut delete = conn.prepare(REMOVE_TEXT)?;
    equal(delete.execute(["s14"])?, 10)?;
    equal(delete.get_status(StatementStatus::VmStep) < 1000, true)?;
    equal(
      conn.query_row("SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH 'example'", [], |row| {
        row.get::<_, i64>(0)
      })?,
      size.saturating_sub(10),
    )
  }

  #[test]
  fn truncation_triggers_full_reindex() -> TestResult {
    let (conn, session) = indexed(
      "sess-trunc",
      "{\"payload\":{\"type\":\"user\",\"content\":\"alpha\"}}\n{\"payload\":{\"type\":\"assistant\",\"content\":\"beta\"}}\n",
    )?;
    equal(
      State::load(&conn, &session.session_id)?
        .ok_or("missing original state")?
        .msg_count,
      2,
    )?;
    fs::write(&session.primary_file, "{\"payload\":{\"type\":\"user\",\"content\":\"gamma\"}}\n")?;
    index_one(&conn, &paths::resolve(), &session, false)?;
    equal(State::load(&conn, &session.session_id)?.ok_or("missing new state")?.msg_count, 1)?;
    equal(query::search(&conn, "alpha", &SearchFilters::default(), 10, 0)?.hits.len(), 0)?;
    equal(query::search(&conn, "gamma", &SearchFilters::default(), 10, 0)?.hits.len(), 1)?;
    fs::remove_file(session.primary_file)?;
    Ok(())
  }
}

//! Share a single CLI trace read between live measurements and search.
use std::collections::HashMap;
use std::collections::VecDeque;
use std::fs;
use std::fs::File;
use std::fs::Metadata;
use std::io::BufReader;
use std::io::Read as _;
use std::io::Seek as _;
use std::io::SeekFrom;
use std::path::Path;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::SystemTime;

use parking_lot::Mutex;
use serde_json::Value;

use super::Checkpoint;
use super::MsgRow;
use super::Source;
use super::Usage;
use super::checkpoint;
use super::parse_lines;
use super::text_field;
use crate::backend::sessions::retain_command;

/// Limit retained replay inputs even when history contains thousands of large tool calls.
const LIMIT: u64 = 64 * 1024 * 1024;

/// Data tied to one complete JSONL boundary.
struct Replay {
  /// File time and size at the end of the read.
  stamp:      (SystemTime, u64),
  /// First byte after the last newline.
  end:        u64,
  /// Prefix checks and accumulated usage.
  checkpoint: Checkpoint,
  /// Metadata for matching late usage and tool results.
  events:     Vec<Value>,
  /// Invalid complete lines.
  invalid:    u64,
  /// Text rows not yet handed to the index writer.
  text:       Option<(u64, Vec<MsgRow>)>,
  /// Conservative memory budget including decoded event overhead.
  weight:     u64,
}

/// Use both the time and size to distinguish retained generations.
type Stamp = (SystemTime, u64);

/// Limit eviction work to the oldest entries.
#[derive(Default)]
struct Buffer {
  /// Total weight of retained replays.
  weight:  u64,
  /// The most recent replay for each trace.
  entries: HashMap<PathBuf, Replay>,
  /// Insertion order including the stamp to skip stale entries.
  order:   VecDeque<(PathBuf, Stamp)>,
}
/// Cache only local files. A missing entry falls back to the normal streaming reader.
static BUFFER: LazyLock<Mutex<Buffer>> = LazyLock::new(|| Mutex::new(Buffer::default()));

impl Buffer {
  /// Transfer the entry to the updating reader.
  fn pop(&mut self, path: &Path) -> Option<Replay> {
    let replay = self.entries.remove(path)?;
    self.weight = self.weight.saturating_sub(replay.weight);
    Some(replay)
  }
  /// A single very large file can be streamed without evicting the entire working set.
  fn retain(&mut self, path: &Path, replay: Replay) {
    if replay.weight > LIMIT {
      return;
    }
    drop(self.pop(path));
    while self.weight.saturating_add(replay.weight) > LIMIT || self.order.len() >= 32768 {
      let Some((old, stamp)) = self.order.pop_front() else { break };
      if self.entries.get(&old).is_some_and(|prior| prior.stamp == stamp) {
        drop(self.pop(&old));
      }
    }
    self.weight = self.weight.saturating_add(replay.weight);
    self.order.push_back((path.to_owned(), replay.stamp));
    self.entries.extend([(path.to_owned(), replay)]);
  }
}

/// Keep only fields needed to reconstruct measurements. Successful tool output is never cached.
#[allow(
  clippy::single_call_fn,
  reason = "Project both CLI layouts before retaining any events for replay."
)]
fn slim(mut event: Value) -> Value {
  if let Some(payload) = event.get_mut("payload") {
    let prompt = text_field(payload, "type") == Some("user") && text_field(payload, "content").is_some_and(|body| !body.trim().is_empty());
    if payload.get("success").and_then(Value::as_bool) != Some(false)
      && let Some(content) = payload.get_mut("content")
    {
      *content = if prompt { Value::String(".".into()) } else { Value::Null };
    }
    retain_command(payload.get_mut("args"));
    if let Some(fields) = payload.as_object_mut() {
      drop(fields.remove("response"));
      drop(fields.remove("prompt"));
    }
    return event;
  }
  if let Some(parts) = event.pointer_mut("/data/content").and_then(Value::as_array_mut) {
    parts.retain(|part| text_field(part, "kind") != Some("text"));
    for part in parts {
      retain_command(part.pointer_mut("/data/input"));
      if part.pointer("/data/status").and_then(Value::as_str) == Some("success")
        && let Some(content) = part.pointer_mut("/data/content")
      {
        *content = Value::Null;
      }
    }
  }
  event
}

/// Seek only after confirming the previous boundary and file identity.
#[allow(
  clippy::single_call_fn,
  reason = "File identity, offset validation, and projection use the same open file."
)]
pub(in crate::backend) fn measure<T>(path: &Path, source: Source, reduce: impl FnOnce(&[Value], u64) -> T) -> Result<T, String> {
  let mut file = File::open(path).map_err(|error| error.to_string())?;
  let metadata = file.metadata().map_err(|error| error.to_string())?;
  let stamp = (metadata.modified().map_err(|error| error.to_string())?, metadata.len());
  let identity = checkpoint::identity(path, &metadata);
  let cached = BUFFER.lock().pop(path);
  let old = cached.filter(|entry| {
    entry.checkpoint.identity == identity && entry.stamp.1 < stamp.1 && entry.checkpoint.matches(&mut file, entry.end).unwrap_or_default()
  });
  let (start, mut events, mut usage, mut invalid) = old.map_or_else(
    || (0, Vec::new(), Usage::default(), 0),
    |prior| (prior.end, prior.events, prior.checkpoint.usage, prior.invalid),
  );
  file.seek(SeekFrom::Start(start)).map_err(|error| error.to_string()).map(drop)?;
  let reader = BufReader::new((&mut file).take(stamp.1.saturating_sub(start)));
  let range = parse_lines(reader, source, &mut usage, |parsed| match parsed {
    Some(record) => events.push(slim(record)),
    None => invalid = invalid.saturating_add(1),
  })
  .map_err(|error| error.to_string())?;
  let end = start.saturating_add(range.consumed);
  let result = reduce(&events, invalid);
  let weight = end.saturating_add(u64::try_from(events.len()).unwrap_or(u64::MAX).saturating_mul(1536));
  if weight <= LIMIT && fs::metadata(path).is_ok_and(|fresh| fresh.len() == stamp.1 && fresh.modified().ok() == Some(stamp.0)) {
    let encoded = Checkpoint::encode(&mut file, identity, end, &usage)?;
    if let Some(saved) = Checkpoint::decode(&encoded) {
      BUFFER.lock().retain(path, Replay {
        stamp,
        end,
        checkpoint: saved,
        events,
        invalid,
        text: range.rows.map(|rows| (start, rows)),
        weight,
      });
    }
  }
  Ok(result)
}

/// Reuse only the exact byte range the index writer requested.
#[allow(
  clippy::single_call_fn,
  reason = "The index writer consumes pending text while replay retains compact events."
)]
pub(super) fn take(path: &Path, metadata: &Metadata, offset: u64, usage: &mut Usage) -> Option<(Vec<MsgRow>, u64)> {
  let mut cache = BUFFER.lock();
  let stored = cache.entries.get_mut(path)?;
  if stored.stamp != (metadata.modified().ok()?, metadata.len()) || stored.checkpoint.identity != checkpoint::identity(path, metadata) {
    return None;
  }
  if offset != stored.text.as_ref()?.0 {
    return None;
  }
  let (from, rows) = stored.text.take()?;
  *usage = stored.checkpoint.usage;
  let consumed = stored.end.saturating_sub(from);
  drop(cache);
  Some((rows, consumed))
}

#[cfg(test)]
mod tests {
  use std::io::Write as _;
  use std::time::Duration;
  use std::time::UNIX_EPOCH;

  use serde_json::json;

  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  use crate::backend::test_support::session_paths;
  use crate::backend::test_support::write_trace;

  /// Model the memory cost without allocating the retained payload.
  fn entry(weight: u64, generation: u64) -> Replay {
    Replay {
      stamp: (UNIX_EPOCH, generation),
      end: generation,
      checkpoint: Checkpoint {
        identity: String::new(),
        boundary: String::new(),
        usage:    Usage::default(),
      },
      events: Vec::new(),
      invalid: 0,
      text: None,
      weight,
    }
  }

  #[test]
  fn eviction_skips_replaced_entries_and_admits_exactly_64_mib() -> TestResult {
    let mut cache = Buffer::default();
    let active = Path::new("active");
    let older = Path::new("older");
    let newest = Path::new("newest");
    cache.retain(active, entry(1, 1));
    cache.retain(older, entry(8, 1));
    cache.retain(active, entry(67_108_856, 2));
    equal((cache.weight, cache.entries.len()), (67_108_864, 2))?;
    cache.retain(newest, entry(67_108_865, 1));
    equal((cache.weight, cache.entries.len()), (67_108_864, 2))?;
    cache.retain(newest, entry(8, 2));
    equal(cache.entries.contains_key(older), false)?;
    equal(cache.entries.get(active).map(|replay| replay.end), Some(2))?;
    equal((cache.weight, cache.order.len()), (67_108_864, 2))?;
    cache.retain(older, entry(67_108_864, 2));
    equal((cache.weight, cache.entries.len()), (67_108_864, 1))?;
    equal(cache.pop(older).map(|replay| replay.weight), Some(67_108_864))?;
    equal(cache.weight, 0)
  }

  #[test]
  fn frequent_replacements_bound_the_eviction_queue_even_for_tiny_files() -> TestResult {
    let mut cache = Buffer::default();
    let key = Path::new("frequent");
    for revision in 0..32_769 {
      cache.retain(key, entry(1, revision));
    }
    equal((cache.order.len(), cache.weight), (32_768, 1))?;
    equal(cache.order.front().map(|item| item.1.1), Some(1))?;
    equal(cache.pop(key).map(|replay| replay.end), Some(32_768))
  }

  #[test]
  fn legacy_replay_discards_display_text_and_retains_failure_evidence() -> TestResult {
    let legacy = |parts: Value| json!({"data":{"content":parts}});
    let record = legacy(json!([
      {"kind":"text","data":"reply"},
      {"kind":"toolUse","data":{"input":{"cmd":"test","directory":"private"}}},
      {"kind":"toolResult","data":{"status":"success","content":["listing"]}},
      {"kind":"toolResult","data":{"status":"error","content":["no access"]}}
    ]));
    equal(
      slim(record),
      legacy(json!([
        {"kind":"toolUse","data":{"input":{"cmd":"test"}}},
        {"kind":"toolResult","data":{"status":"success","content":null}},
        {"kind":"toolResult","data":{"status":"error","content":["no access"]}}
      ])),
    )
  }

  /// Measure the complete records and leave their text for the index writer.
  fn read(path: &Path) -> TestResult<(usize, u64)> {
    Ok(measure(path, Source::Unified, |events, invalid| (events.len(), invalid))?)
  }

  #[test]
  fn replay_leaves_partial_lines_pending_and_rejects_malformed_complete_lines() -> TestResult {
    let roots = session_paths();
    fs::create_dir_all(&roots.cli_sessions_dir)?;
    let path = roots.cli_sessions_dir.join("partial.jsonl");
    let mut file = File::create(&path)?;
    let mut usage = Usage::default();
    file.write_all(b"{\"payload\":")?;
    equal(read(&path)?, (0, 0))?;
    equal(take(&path, &file.metadata()?, 0, &mut usage), Some((Vec::new(), 0)))?;
    file.write_all(b"bad}\n")?;
    equal(read(&path)?, (0, 1))?;
    equal(take(&path, &file.metadata()?, 0, &mut usage), None)
  }

  #[test]
  fn appended_text_is_available_once_at_the_matching_cursor_and_file_stamp() -> TestResult {
    let roots = session_paths();
    fs::create_dir_all(&roots.cli_sessions_dir)?;
    let path = roots.cli_sessions_dir.join("active.jsonl");
    write_trace(&path, &[json!({"type":"turn_start"}), json!({"type":"user","content":"first"})])?;
    let mut file = File::options().append(true).open(&path)?;
    let start = file.metadata()?.len();
    file.write_all(b"bad\n{\"payload\":")?;
    equal(read(&path)?, (2, 1))?;
    let stale = file.metadata()?;
    file.write_all(b"{\"type\":\"assistant\",\"content\":\"next\"}}\n")?;
    equal(read(&path)?, (3, 1))?;
    let current = file.metadata()?;
    let offset = start.saturating_add(4);
    let mut usage = Usage::default();
    equal(take(&path, &stale, offset, &mut usage), None)?;
    equal(take(&path, &current, 0, &mut usage), None)?;
    equal(usage.turn_count, 0)?;
    let (rows, bytes) = take(&path, &current, offset, &mut usage).ok_or("Missing appended text")?;
    equal((usage.turn_count, offset.saturating_add(bytes)), (1, current.len()))?;
    equal(rows, [MsgRow {
      at:   None,
      role: "assistant".into(),
      text: "next".into(),
    }])?;
    equal(take(&path, &current, offset, &mut usage), None)
  }

  #[test]
  fn unchanged_size_or_a_changed_prefix_requires_a_complete_read() -> TestResult {
    let roots = session_paths();
    fs::create_dir_all(&roots.cli_sessions_dir)?;
    let path = roots.cli_sessions_dir.join("edited.jsonl");
    let write = |text: &str| write_trace(&path, &[json!({"type":"user","content":text})]);
    write("same")?;
    equal(read(&path)?, (1, 0))?;
    for expected in ["same", "longer replacement", "short"] {
      write(expected)?;
      equal(read(&path)?, (1, 0))?;
      let md = fs::metadata(&path)?;
      let (rows, bytes) = take(&path, &md, 0, &mut Usage::default()).ok_or("Missing full trace")?;
      equal((rows.first().map(|row| row.text.as_str()), bytes), (Some(expected), md.len()))?;
    }
    Ok(())
  }

  #[cfg(unix)]
  #[test]
  fn a_replacement_file_with_the_same_prefix_cannot_reuse_the_old_identity() -> TestResult {
    use std::slice;

    let roots = session_paths();
    fs::create_dir_all(&roots.cli_sessions_dir)?;
    let path = roots.cli_sessions_dir.join("active.jsonl");
    let old = path.with_extension("old");
    let prompt = json!({"type":"user","content":"first"});
    write_trace(&path, slice::from_ref(&prompt))?;
    equal(read(&path)?, (1, 0))?;
    let prior = fs::metadata(&path)?;
    fs::rename(&path, old)?;
    write_trace(&path, slice::from_ref(&prompt))?;
    let mut file = File::options().append(true).open(&path)?;
    file.set_modified(prior.modified()?)?;
    equal(take(&path, &file.metadata()?, 0, &mut Usage::default()), None)?;
    file.write_all(b"{\"payload\":{\"type\":\"turn_start\"}}\n")?;
    equal(read(&path)?, (2, 0))?;
    let (rows, bytes) = take(&path, &file.metadata()?, 0, &mut Usage::default()).ok_or("Replacement skipped its prefix")?;
    equal((rows.len(), bytes), (1, file.metadata()?.len()))
  }

  #[test]
  fn changing_either_file_stamp_during_measurement_prevents_reuse() -> TestResult {
    let roots = session_paths();
    fs::create_dir_all(&roots.cli_sessions_dir)?;
    let path = roots.cli_sessions_dir.join("changing.jsonl");
    let check = |change: fn(&mut File, SystemTime) -> TestResult| -> TestResult {
      write_trace(&path, &[json!({"type":"turn_start"})])?;
      let mut file = File::options().append(true).open(&path)?;
      let before = file.metadata()?;
      let timestamp = before.modified()?;
      measure(&path, Source::Unified, |events, _| -> TestResult {
        equal(events.len(), 1)?;
        change(&mut file, timestamp)
      })??;
      equal(take(&path, &before, 0, &mut Usage::default()), None)
    };
    check(|file, timestamp| {
      file.write_all(b"{}\n")?;
      file.set_modified(timestamp)?;
      Ok(())
    })?;
    check(|file, timestamp| {
      file.set_modified(timestamp.checked_add(Duration::from_secs(10)).ok_or("Invalid time")?)?;
      Ok(())
    })
  }
}

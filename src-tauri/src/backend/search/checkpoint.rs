//! Keep unified usage and the search cursor on the same complete JSONL boundary.

use std::collections::HashMap;
use std::fs;
use std::fs::File;
use std::fs::Metadata;
use std::io;
use std::io::Read as _;
use std::io::Seek as _;
use std::io::SeekFrom;
use std::path::Path;
use std::time::UNIX_EPOCH;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest as _;
use sha2::Sha256;

use super::db;
use crate::backend::sessions::cli::CliSessionMeta;
use crate::backend::sessions::cli::Usage;
use crate::backend::sessions::modified_ms;

/// A versioned fingerprint fits in the existing index state column.
#[derive(Serialize, Deserialize)]
pub(super) struct Checkpoint {
  /// Platform file identity and storage path.
  pub identity: String,
  /// Hash of the first and last blocks of the indexed prefix.
  pub boundary: String,
  /// Only usage derived from complete lines belongs to this offset.
  pub usage:    Usage,
}

/// Distinguish replacement by rename from appending to the same file.
pub(super) fn identity(path: &Path, metadata: &Metadata) -> String {
  #[cfg(unix)]
  let file_id = {
    use std::os::unix::fs::MetadataExt as _;
    format!("{}-{}", metadata.dev(), metadata.ino())
  };
  #[cfg(not(unix))]
  let file_id = String::new();
  let created = metadata
    .created()
    .ok()
    .and_then(|stamp| stamp.duration_since(UNIX_EPOCH).ok())
    .map_or(0, |duration| duration.as_nanos());
  format!("v1:{file_id}:{created}:{}", path.display())
}

/// Check a bounded amount of the prefix rather than rereading a large trace.
fn boundary(file: &mut File, offset: u64) -> io::Result<String> {
  const WIDTH: u64 = 1024;
  let mut digest = Sha256::new();
  for start in [0, offset.saturating_sub(WIDTH)] {
    if file.seek(SeekFrom::Start(start))? != start {
      return Err(io::ErrorKind::InvalidData.into());
    }
    let mut part = Vec::new();
    let length = WIDTH.min(offset.saturating_sub(start));
    if file.take(length).read_to_end(&mut part)? != usize::try_from(length).map_err(|_error| io::ErrorKind::InvalidData)? {
      return Err(io::ErrorKind::UnexpectedEof.into());
    }
    digest.update(part);
  }
  Ok(STANDARD.encode(digest.finalize()))
}

impl Checkpoint {
  /// Older index formats and malformed summaries require a fresh extraction.
  pub(super) fn decode(raw: &str) -> Option<Self> {
    let checkpoint: Self = serde_json::from_str(raw).ok()?;
    checkpoint.identity.starts_with("v1:").then_some(checkpoint)
  }

  /// Confirm that the complete prefix still ends where the saved cursor says it does.
  #[allow(
    clippy::single_call_fn,
    reason = "Only incremental appends must verify the saved prefix before seeking."
  )]
  pub(super) fn matches(&self, file: &mut File, offset: u64) -> io::Result<bool> {
    Ok(self.boundary == boundary(file, offset)?)
  }

  /// Commit the new guard and summary alongside the new offset.
  #[allow(
    clippy::single_call_fn,
    reason = "The checkpoint format binds the cursor guard to the exact usage prefix."
  )]
  pub(super) fn encode(file: &mut File, identity: String, offset: u64, usage: &Usage) -> Result<String, String> {
    let guard = boundary(file, offset).map_err(|error| error.to_string())?;
    serde_json::to_string(&Self {
      identity,
      boundary: guard,
      usage: *usage,
    })
    .map_err(|error| error.to_string())
  }
}

/// Only completed traces can supply an entire dashboard summary.
#[derive(Default)]
pub(in crate::backend) struct Summaries {
  /// Length, modification time, and encoded checkpoint by session id.
  entries: HashMap<String, (i64, i64, String)>,
}

impl Summaries {
  /// Limit disk cache reads to the dashboard's scope.
  #[allow(
    clippy::single_call_fn,
    reason = "This query selects complete unified traces while leaving partial records to the session reader."
  )]
  pub(in crate::backend) fn load(workspace: Option<&str>) -> Result<Self, String> {
    let conn = db::open()?;
    let mut query = conn
      .prepare(
        "SELECT i.session_id, i.file_size, i.mtime_ms, i.fingerprint FROM index_state i
       JOIN sessions s USING(session_id) WHERE s.source='unified' AND s.on_disk=1
       AND i.byte_offset=i.file_size AND i.fingerprint IS NOT NULL AND (?1 IS NULL OR s.workspace_path=?1)",
      )
      .map_err(|error| error.to_string())?;
    let entries = query
      .query_map([workspace], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?, row.get(3)?))))
      .and_then(Iterator::collect::<rusqlite::Result<HashMap<_, _>>>)
      .map_err(|error| error.to_string())?;
    Ok(Self {
      entries,
    })
  }

  /// Validate identity before publishing a persisted summary into this generation.
  #[allow(
    clippy::single_call_fn,
    reason = "Each dashboard worker checks the actual trace before accepting an index snapshot."
  )]
  pub(in crate::backend) fn get(&self, session: &CliSessionMeta) -> Option<Usage> {
    let &(size, modified, ref raw) = self.entries.get(&session.session_id)?;
    let file = session.v3_dir.as_ref()?.join("messages.jsonl");
    let metadata = fs::metadata(&file).ok()?;
    if i64::try_from(metadata.len()).ok()? != size || modified_ms(&metadata) != modified {
      return None;
    }
    let saved = Checkpoint::decode(raw)?;
    (saved.identity == identity(&file, &metadata)).then_some(saved.usage)
  }
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
  use std::io::Write as _;
  use std::time::Duration;

  use serde_json::json;

  use super::*;
  use crate::backend::search::indexer;
  use crate::backend::sessions::catalog;
  use crate::backend::sessions::paths;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  use crate::backend::test_support::in_test_home;
  use crate::backend::test_support::write_unified;

  #[test]
  fn cached_usage_requires_matching_workspace_identity_and_complete_trace() -> TestResult {
    in_test_home(|_| {
      let roots = paths::resolve();
      let directory = roots.cli_v3_sessions_dir.join("sample/sess_one");
      write_unified(&directory, &json!({"id":"one","workspacePaths":["/example"]}), &[
        json!({"type":"turn_start"}),
        json!({"type":"usage_summary","promptTurnSummaries":[{"usage":1.25}]}),
      ])?;
      equal(indexer::refresh(&roots, false)?.session_count, 1)?;
      catalog::invalidate(&roots);
      let snapshot = catalog::get(&roots);
      let session = snapshot.find("one").ok_or("missing header")?;
      equal(Summaries::load(Some("/other"))?.get(session).is_none(), true)?;
      let cache = Summaries::load(Some("/example"))?;
      equal(cache.get(session).map(|usage| usage.total_cost), Some(1.25))?;
      let mut file = fs::OpenOptions::new().append(true).open(directory.join("messages.jsonl"))?;
      let original = file.metadata()?.modified()?;
      file.set_modified(original.checked_add(Duration::from_secs(60)).ok_or("invalid file time")?)?;
      equal(cache.get(session).is_none(), true)?;
      file.set_modified(original)?;
      equal(cache.get(session).map(|usage| usage.turn_count), Some(1))?;
      file.write_all(b"{\"payload\":{\"type\":\"turn_start\"}}")?;
      file.set_modified(original)?;
      equal(cache.get(session).is_none(), true)?;
      equal(indexer::refresh(&roots, false)?.session_count, 1)?;
      equal(Summaries::load(None)?.get(session).is_none(), true)?;
      file.write_all(b"\n")?;
      equal(indexer::refresh(&roots, false)?.session_count, 1)?;
      let updated = Summaries::load(None)?.get(session).ok_or("missing updated summary")?;
      equal((updated.turn_count, updated.total_cost), (2, 1.25))?;
      db::open()?.execute_batch("UPDATE index_state SET fingerprint='corrupt'")?;
      equal(Summaries::load(None)?.get(session).is_none(), true)?;
      equal(session.usage().turn_count, 2)
    })
  }
}

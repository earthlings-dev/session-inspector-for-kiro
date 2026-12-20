//! Cache IDE execution summaries in the search database to avoid rereading unchanged tool logs.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use parking_lot::Mutex;
use rusqlite::Connection;
use rusqlite::params;
use serde::Deserialize;

use super::ide;
use super::modified_ms;
use crate::backend::search::db;

/// Aggregate fields needed to chart one IDE execution.
#[derive(Debug, Default)]
pub(super) struct ExecSummary {
  /// Credits charged by the execution.
  pub cost:          f64,
  /// Start time in Unix milliseconds.
  pub start_time:    i64,
  /// Milliseconds through the last action.
  pub active_ms:     i64,
  /// Model used for this turn.
  pub model:         String,
  /// Visible tool calls by category.
  pub action_counts: BTreeMap<String, u64>,
}

/// Deserialize the fields used by the dashboard and skip large tool payloads.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawExec {
  /// Require an execution id to exclude unrelated JSON files.
  #[serde(rename = "executionId")]
  _id:           String,
  /// Per-request charges.
  usage_summary: Option<Vec<RawUsage>>,
  /// Start of active time.
  start_time:    Option<i64>,
  /// Events used to determine counts and the end of active time.
  actions:       Vec<RawAction>,
  /// Request that identifies the model.
  input:         Option<RawInput>,
}

/// One charge in the usage summary.
#[derive(Deserialize)]
struct RawUsage {
  /// Explicit meter unit, when present.
  unit:  Option<String>,
  /// Credits charged for this request.
  usage: Option<f64>,
}

/// Timing and classification of a single action.
#[derive(Deserialize)]
struct RawAction {
  /// Chart category when present.
  #[serde(rename = "actionType")]
  kind:       Option<String>,
  /// Time the agent emitted this action.
  #[serde(rename = "emittedAt")]
  emitted_at: Option<i64>,
}

/// Model selection from the execution input.
#[derive(Deserialize)]
struct RawInput {
  /// Model name reported by Kiro.
  model: Option<String>,
}

impl From<RawExec> for ExecSummary {
  fn from(raw: RawExec) -> Self {
    let start_time = raw.start_time.unwrap_or_default();
    let active_ms = ide::active_ms(start_time, raw.actions.iter().filter_map(|event| event.emitted_at));
    let mut action_counts = BTreeMap::<String, u64>::new();
    for kind in raw
      .actions
      .into_iter()
      .filter_map(|event| event.kind)
      .filter(|name| ide::visible_action(name))
    {
      let calls = action_counts.entry(kind).or_default();
      *calls = calls.saturating_add(1);
    }
    Self {
      cost: raw
        .usage_summary
        .into_iter()
        .flatten()
        .filter(|charge| charge.unit.as_deref().is_none_or(super::insights::is_credit))
        .filter_map(|charge| charge.usage)
        .sum(),
      start_time,
      active_ms,
      model: raw.input.and_then(|input| input.model).unwrap_or_else(|| "unknown".to_owned()),
      action_counts,
    }
  }
}

/// Compare both file attributes before reusing a summary.
struct CachedEntry {
  /// Modification time in Unix milliseconds.
  mtime_ms:  i64,
  /// Length in bytes.
  file_size: i64,
  /// Parsed dashboard fields.
  summary:   Arc<ExecSummary>,
}

/// Keep one in-memory view per dashboard request and batch the changed rows.
#[derive(Default)]
pub(super) struct Cache {
  /// Cached records by absolute file path.
  rows:    Mutex<HashMap<String, CachedEntry>>,
  /// Paths requiring an upsert at the end of the scan.
  changed: Mutex<Vec<String>>,
}

impl Cache {
  /// Ensure that the cache schema exists before reading or writing.
  fn open() -> Result<Connection, String> {
    let conn = db::open()?;
    conn
      .execute_batch(
        "CREATE TABLE IF NOT EXISTS ide_exec_cache (
      file_path TEXT PRIMARY KEY, mtime_ms INTEGER NOT NULL, file_size INTEGER NOT NULL,
      cost REAL NOT NULL DEFAULT 0, start_time INTEGER NOT NULL DEFAULT 0,
      active_ms INTEGER NOT NULL DEFAULT 0, model TEXT NOT NULL DEFAULT '', actions_json TEXT NOT NULL DEFAULT '{}');",
      )
      .map_err(|error| format!("migrate ide_exec_cache: {error}"))?;
    Ok(conn)
  }

  /// Read all cached entries in one query. A failed read leaves the dashboard free to rescan.
  #[allow(
    clippy::single_call_fn,
    reason = "The cache loads in one query before the dashboard begins its filesystem scan."
  )]
  pub(super) fn load(root: Option<&Path>) -> Result<Self, String> {
    let conn = Self::open()?;
    let mut statement = conn
      .prepare(
        "SELECT file_path, mtime_ms, file_size, cost, start_time, active_ms, model, actions_json FROM ide_exec_cache
                WHERE ?1 IS NULL OR substr(file_path, 1, length(?1)) = ?1",
      )
      .map_err(|error| error.to_string())?;
    let rows = statement
      .query_map([root.map(Path::to_string_lossy)], |row| {
        let categories: String = row.get(7)?;
        Ok((row.get(0)?, CachedEntry {
          mtime_ms:  row.get(1)?,
          file_size: row.get(2)?,
          summary:   Arc::new(ExecSummary {
            cost:          row.get(3)?,
            start_time:    row.get(4)?,
            active_ms:     row.get(5)?,
            model:         row.get(6)?,
            action_counts: serde_json::from_str(&categories).unwrap_or_default(),
          }),
        }))
      })
      .map_err(|error| error.to_string())?;
    Ok(Self {
      rows:    Mutex::new(rows.flatten().collect()),
      changed: Mutex::default(),
    })
  }

  /// Parse a file only when the cached size or modification time has changed.
  #[allow(
    clippy::single_call_fn,
    reason = "Freshness checks and pending writes must use the same file metadata."
  )]
  pub(super) fn summary(&self, path: &Path) -> Option<Arc<ExecSummary>> {
    let metadata = ide::execution_metadata(path)?;
    let file_size = i64::try_from(metadata.len()).ok()?;
    let mtime_ms = modified_ms(&metadata);
    let key = path.to_string_lossy();
    if let Some(cached) = self.rows.lock().get(key.as_ref())
      && cached.mtime_ms == mtime_ms
      && cached.file_size == file_size
    {
      return Some(Arc::clone(&cached.summary));
    }
    let raw: RawExec = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let summary = Arc::new(ExecSummary::from(raw));
    self.rows.lock().extend([(key.to_string(), CachedEntry {
      mtime_ms,
      file_size,
      summary: Arc::clone(&summary),
    })]);
    self.changed.lock().push(key.into_owned());
    Some(summary)
  }

  /// Write all changes in one transaction, retaining successful rows if a single file fails.
  #[allow(
    clippy::single_call_fn,
    reason = "The cache transaction spans the entire dashboard scan."
  )]
  pub(super) fn save(&mut self) -> Result<(), String> {
    if self.changed.get_mut().is_empty() {
      return Ok(());
    }
    let mut conn = Self::open()?;
    let transaction = conn.transaction().map_err(|error| error.to_string())?;
    let mut statement = transaction
      .prepare(
        "INSERT INTO ide_exec_cache (file_path,mtime_ms,file_size,cost,start_time,active_ms,model,actions_json)
       VALUES (?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(file_path) DO UPDATE SET
       mtime_ms=excluded.mtime_ms,file_size=excluded.file_size,cost=excluded.cost,start_time=excluded.start_time,
       active_ms=excluded.active_ms,model=excluded.model,actions_json=excluded.actions_json",
      )
      .map_err(|error| error.to_string())?;
    for path in self.changed.get_mut().iter() {
      let cached = self.rows.get_mut().get(path).ok_or("missing execution cache entry")?;
      let summary = &cached.summary;
      let categories = serde_json::to_string(&summary.action_counts).map_err(|error| error.to_string())?;
      if let Err(error) = statement.execute(params![
        path, cached.mtime_ms, cached.file_size, summary.cost, summary.start_time, summary.active_ms, summary.model, categories
      ]) {
        log::warn!("Could not cache {path}: {error}");
      }
    }
    drop(statement);
    transaction.commit().map_err(|error| error.to_string())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  use crate::backend::test_support::temporary_path;

  #[cfg(unix)]
  #[test]
  fn persisted_summaries_are_reused_until_either_file_attribute_changes() -> TestResult {
    use std::time::Duration;
    use std::time::UNIX_EPOCH;

    use crate::backend::test_support::in_test_home;

    in_test_home(|root| {
      let file = root.join("execution");
      let write = |cost: &str, width: usize, seconds: u64| -> TestResult {
        let raw = format!(r#"{{"executionId":"one","actions":[],"usageSummary":[{{"usage":{cost}}}]}}"#);
        fs::write(&file, format!("{raw:<width$}"))?;
        let timestamp = UNIX_EPOCH
          .checked_add(Duration::from_secs(seconds))
          .ok_or("invalid fixture time")?;
        fs::File::options().write(true).open(&file)?.set_modified(timestamp)?;
        Ok(())
      };
      let mut initial = Cache::load(None)?;
      write("1.5", 99, 10)?;
      equal(initial.summary(&file).is_none(), true)?;
      write("1.5", 100, 10)?;
      equal(initial.summary(&file).map(|entry| entry.cost), Some(1.5))?;
      initial.save()?;

      let mut restored = Cache::load(Some(root))?;
      equal(restored.summary(&file).map(|entry| entry.cost), Some(1.5))?;
      equal(restored.changed.lock().is_empty(), true)?;
      write("2.5", 100, 20)?;
      equal(restored.summary(&file).map(|entry| entry.cost), Some(2.5))?;
      write("3.5", 101, 20)?;
      equal(restored.summary(&file).map(|entry| entry.cost), Some(3.5))?;
      restored.save()?;
      let latest = Cache::load(None)?;
      equal(latest.summary(&file).map(|entry| entry.cost), Some(3.5))?;
      equal(latest.changed.lock().is_empty(), true)
    })
  }

  #[test]
  fn cache_reuses_unchanged_executions_and_refreshes_changed_ones() -> TestResult {
    let path = temporary_path("execution");
    let raw = r#"{"executionId":"one","usageSummary":[{"usage":1.5}],"startTime":10,"actions":[{"actionType":"model","emittedAt":20},{"actionType":"read","emittedAt":15}]}"#;
    let cache = Cache::default();
    fs::write(&path, raw)?;
    let summary = cache.summary(&path).ok_or("missing initial summary")?;
    equal(summary.active_ms, 10)?;
    equal(&summary.action_counts, &BTreeMap::from([("read".to_owned(), 1)]))?;
    equal(cache.summary(&path).map(|entry| entry.cost), Some(1.5))?;
    equal(cache.changed.lock().len(), 1)?;
    fs::write(&path, raw.replace("1.5", "10.25"))?;
    equal(cache.summary(&path).map(|entry| entry.cost), Some(10.25))?;
    fs::remove_file(path)?;
    Ok(())
  }
}

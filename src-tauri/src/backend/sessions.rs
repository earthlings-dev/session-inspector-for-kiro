//! Load session files and build the workspace, transcript, and dashboard views.

pub(super) mod catalog;
pub(super) mod cli;
pub(super) mod dashboard;
mod exec_cache;
pub(super) mod ide;
pub(super) mod insights;
pub(super) mod live;
mod metrics;
pub(super) mod paths;
pub(super) mod types;
pub(super) mod util;
mod workflow;

use std::fs::Metadata;
use std::iter::once;
use std::time::UNIX_EPOCH;

use serde_json::Value;

/// Read an optional text field without coercing numbers or objects.
pub(super) fn text_field<'a>(record: &'a Value, key: &str) -> Option<&'a str> {
  record.get(key)?.as_str()
}

/// Keep the command fields that identify repeated calls in the activity timeline.
pub(super) fn retain_command(input: Option<&mut Value>) {
  if let Some(fields) = input.and_then(Value::as_object_mut) {
    fields.retain(|key, _| matches!(key.as_str(), "command" | "cmd"));
  }
}

/// Missing and malformed collections contain no usable records.
pub(super) fn entries<'a>(record: &'a Value, key: &str) -> &'a [Value] {
  record.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// Use the same timestamp resolution for the file index and the dashboard cache.
pub(super) fn modified_ms(metadata: &Metadata) -> i64 {
  metadata
    .modified()
    .ok()
    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
    .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
    .unwrap_or_default()
}

/// Count records in the unsigned range used by the dashboard and analysis reports.
pub(super) fn count(length: usize) -> u64 {
  u64::try_from(length).unwrap_or(u64::MAX)
}

/// Accumulate charges in arrival order, including batches from a single usage record.
pub(super) fn accrue(balance: &mut f64, charges: impl IntoIterator<Item = f64>) {
  *balance = once(*balance).chain(charges).sum();
}

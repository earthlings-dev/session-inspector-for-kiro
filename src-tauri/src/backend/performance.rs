//! Exercise local browsing, statistics, and incremental indexing on the same isolated files.

use std::env;
use std::fs;
use std::io;
use std::io::Write as _;
use std::mem;
use std::time::Instant;

use chrono::Utc;
use serde_json::Value;
use serde_json::json;

use super::analysis;
use super::search::SearchFilters;
use super::search::db;
use super::search::indexer;
use super::search::query;
use super::sessions::catalog;
use super::sessions::cli;
use super::sessions::dashboard;
use super::sessions::live::Watch;
use super::sessions::paths;
use super::test_support::TestResult;
use super::test_support::equal;
use super::test_support::in_test_home;
use super::test_support::write_ide;
use super::test_support::write_unified;

/// Use physical session files, including a long conversation and a workflow step.
#[allow(
  clippy::single_call_fn,
  reason = "Fixture setup must complete before the timed operations begin."
)]
fn populate(roots: &paths::Paths, count: usize) -> TestResult {
  let now = Utc::now();
  fs::create_dir_all(&roots.cli_sessions_dir)?;
  let turn = [
    json!({"type":"turn_start"}),
    json!({"type":"user","content":"find the sample"}),
    json!({"type":"assistant","executionId":"a","content":"found"}),
    json!({"type":"tool_call","executionId":"a","toolName":"read","toolCallId":"t"}),
    json!({"type":"tool_result","toolCallId":"t","success":true,"content":"x".repeat(1024)}),
    json!({"type":"usage_summary","executionId":"a","promptTurnSummaries":[{"usage":0.25}]}),
  ];
  for i in 0..count {
    let name = format!("sess_{i}");
    match i.checked_rem(10) {
      Some(1) => {
        write_ide(
          roots,
          &format!("project-{i}"),
          now.timestamp_millis(),
          &json!({
            "sessionId":name, "history":[{"message":{"role":"user","content":"sample"}}]
          }),
        )?;
      }
      Some(2) => {
        let header = json!({"session_id":name, "created_at":now.to_rfc3339(), "cwd":"/project"});
        fs::write(roots.cli_sessions_dir.join(format!("{name}.json")), serde_json::to_vec(&header)?)?;
        fs::write(
          roots.cli_sessions_dir.join(format!("{name}.jsonl")),
          "{\"kind\":\"Prompt\",\"data\":{\"content\":[{\"kind\":\"text\",\"data\":\"sample\"}]}}\n",
        )?;
      }
      _ => {
        let mut header = json!({"id":name, "workspacePaths":["/project"], "createdAt":now.to_rfc3339()});
        if i == 3 {
          let fields = header.as_object_mut().ok_or("invalid fixture")?;
          drop(fields.insert("_meta".into(), json!({"kiro":{"workflow":{"workflowId":"run","nodeId":"step"}}})));
        }
        let directory = roots.cli_v3_sessions_dir.join("project").join(name);
        if i == 0 {
          let long: Vec<_> = turn.iter().cycle().take(1200).cloned().collect();
          write_unified(&directory, &header, &long)?;
        } else {
          write_unified(&directory, &header, &turn)?;
        }
      }
    }
  }
  Ok(())
}

/// Report elapsed time and index work without logging session content.
fn measure<T>(operation: &str, run: impl FnOnce() -> T) -> io::Result<T> {
  let start = Instant::now();
  let result = run();
  let elapsed = start.elapsed();
  if env::var_os("KIRO_BENCH_SESSIONS").is_some() {
    writeln!(io::stderr(), "{operation} {} us", elapsed.as_micros())?;
    if matches!(operation, "rebuild" | "unchanged" | "append") {
      let reads = indexer::TRACE_READS.lock();
      let files = reads.len();
      let bytes: u64 = reads.iter().sum();
      drop(reads);
      writeln!(io::stderr(), "{operation} parsed {files} traces, {bytes} complete JSONL bytes")?;
    }
  }
  Ok(result)
}

#[test]
fn mixed_history() -> TestResult {
  in_test_home(|_| {
    let roots = paths::resolve();
    let count = env::var("KIRO_BENCH_SESSIONS").map_or(Ok(10), |input| input.parse::<usize>())?;
    if env::var_os("KIRO_BENCH_SESSIONS").is_some() {
      writeln!(
        io::stderr(),
        "Backend benchmark: {count} fictional Kiro sessions in temporary storage. No user history or desktop UI."
      )?;
    }
    populate(&roots, count)?;
    for label in ["sidebar_cold", "sidebar_warm"] {
      let groups = measure(label, || catalog::workspaces(&roots))?;
      equal(groups.iter().map(|group| group.sessions.len()).sum::<usize>(), count)?;
    }
    for label in ["dashboard_cold", "dashboard_warm"] {
      let report = measure(label, || dashboard::compute_dashboard(&roots, None, None))?;
      equal(serde_json::to_value(report)?.get("totalSessions"), Some(&json!(count)))?;
    }
    let session = measure("open", || cli::get_cli_session(&roots, &catalog::get(&roots), "sess_0"))??;
    equal(session.message_count, 400)?;
    let mut watch = Watch::default();
    let initial = measure("live_initial", || watch.poll(&roots, 0, false))??.ok_or("missing initial measurements")?;
    equal(initial.changes.len(), count)?;
    let revision = initial.sequence;
    let payload = measure("serialize_measurements", || serde_json::to_vec(&initial))??;
    equal(payload.is_empty(), false)?;
    drop(payload);
    drop(initial);
    equal(measure("live_idle", || watch.poll(&roots, revision, false))??.is_none(), true)?;
    if env::var_os("KIRO_BENCH_SESSIONS").is_some() {
      let mut warm_watch = Watch::default();
      let restored = measure("live_cached_startup", || warm_watch.poll(&roots, 0, false))??.ok_or("missing cached measurements")?;
      equal(restored.changes.len(), count)?;
    }
    let stats = measure("rebuild", || indexer::refresh(&roots, true))??;
    equal(stats.session_count, u64::try_from(count)?)?;
    let traces = mem::take(&mut *indexer::TRACE_READS.lock());
    equal(traces.len(), catalog::get(&roots).cli.len())?;
    equal(traces.iter().all(|&bytes| bytes > 0), true)?;
    drop(traces);
    if env::var_os("KIRO_BENCH_SESSIONS").is_some() {
      let conn = db::open()?;
      conn.execute_batch("DELETE FROM message_rows; DELETE FROM index_capabilities; UPDATE index_state SET fingerprint='old'")?;
      let upgraded = measure("legacy_index_upgrade", || indexer::refresh(&roots, false))??;
      equal(upgraded.message_count, stats.message_count)?;
      indexer::TRACE_READS.lock().clear();
    }
    let warm = measure("unchanged", || indexer::refresh(&roots, false))??;
    equal(warm.message_count, stats.message_count)?;
    equal(indexer::TRACE_READS.lock().is_empty(), true)?;
    let trace = roots.cli_v3_sessions_dir.join("project/sess_0/messages.jsonl");
    let line = b"{\"payload\":{\"type\":\"user\",\"content\":\"newtoken\"}}\n";
    let mut output = fs::OpenOptions::new().append(true).open(&trace)?;
    output.write_all(line)?;
    let delta = measure("live_after_append", || watch.poll(&roots, revision, false))??.ok_or("missed append")?;
    equal(delta.changes.len(), 1)?;
    let appended = measure("append", || indexer::refresh(&roots, false))??;
    equal(appended.message_count, stats.message_count.saturating_add(1))?;
    equal(indexer::TRACE_READS.lock().as_slice(), [u64::try_from(line.len())?])?;
    if env::var_os("KIRO_BENCH_SESSIONS").is_some() {
      output.write_all(line)?;
      let notification = measure("native_event", || watch.notify_append(&roots, &trace))??;
      equal(notification.changes.len(), 1)?;
      let latest = measure("targeted_index", || indexer::targeted(&roots, "sess_0"))??;
      equal(latest.message_count, appended.message_count.saturating_add(1))?;
    }
    let results = measure("search", || {
      query::search(&db::open()?, "newtoken", &SearchFilters::default(), 50, 0)
    })??;
    equal(results.total, 1)?;
    let report = measure("overview", || analysis::compute_overview(&roots, analysis::Window::Week))?;
    let overview: Value = serde_json::to_value(report)?;
    equal(overview.get("analyzedSessions"), Some(&json!(count)))
  })
}

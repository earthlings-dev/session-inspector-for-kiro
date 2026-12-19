//! Store HTML reports next to their JSON metadata in the platform data directory.

use std::cmp::Reverse;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::Command;

use chrono::Utc;
use serde::Deserialize;
use serde::Serialize;

use crate::backend::parallel::blocking;

/// Metadata saved alongside each report and returned to the desktop view.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::backend) struct AnalysisRecord {
  /// Base name shared by the two files.
  pub id:           String,
  /// Time period requested by the user.
  pub window:       String,
  /// Selected writing style.
  pub voice:        String,
  /// Creation time in Unix milliseconds.
  pub created_at:   i64,
  /// Location of the rendered report.
  pub html_path:    String,
  /// Size of the HTML document in bytes.
  pub report_bytes: usize,
}

/// Create the report directory on first use.
fn analyses_dir() -> Result<PathBuf, String> {
  let base = dirs::data_dir()
    .ok_or("cannot resolve application-support directory")?
    .join("dev.kiro.sessions-inspector")
    .join("analyses");
  fs::create_dir_all(&base).map_err(|error| format!("cannot create {}: {error}", base.display()))?;
  Ok(base)
}

/// Check the id before constructing either report path.
fn html_path(id: &str) -> Result<PathBuf, String> {
  if id.is_empty()
    || !id
      .chars()
      .all(|symbol| symbol.is_ascii_alphanumeric() || matches!(symbol, '-' | '_'))
  {
    return Err(format!("invalid analysis id: {id}"));
  }
  Ok(analyses_dir()?.join(format!("{id}.html")))
}

/// Strip terminal escape sequences emitted by the CLI.
#[allow(
  clippy::single_call_fn,
  reason = "Terminal escape handling precedes HTML detection and escaping."
)]
fn strip_ansi(raw: &str) -> String {
  let mut escaped = false;
  raw
    .chars()
    .filter(|symbol| {
      if escaped {
        escaped = !symbol.is_ascii_alphabetic();
        false
      } else {
        escaped = *symbol == '\u{1b}';
        !escaped
      }
    })
    .collect()
}

/// Keep the original UTF-8 offsets when locating case-insensitive HTML tags.
#[allow(
  clippy::single_call_fn,
  reason = "Report extraction accepts complete HTML and safely renders plain CLI output."
)]
fn extract_html(raw: &str) -> String {
  let clean = strip_ansi(raw);
  let lower = clean.to_ascii_lowercase();
  let start = lower.find("<!doctype html").or_else(|| lower.find("<html"));
  if let Some(begin) = start
    && let Some(tail) = lower.get(begin..)
    && let Some(end) = tail.rfind("</html>").and_then(|offset| offset.checked_add("</html>".len()))
    && let Some(document) = clean.get(begin..).and_then(|body| body.get(..end))
  {
    return document.to_owned();
  }
  let escaped = clean.trim().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
  format!(
    "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Kiro Session Insights</title></head><body><pre \
     style=\"white-space:pre-wrap;font-family:ui-monospace,monospace;padding:24px\">{escaped}</pre></body></html>"
  )
}

/// Save the HTML before publishing its metadata in the analysis list.
pub(super) fn save(window: &str, voice: &str, raw_report: &str) -> Result<AnalysisRecord, String> {
  let now = Utc::now();
  let created_at = now.timestamp_millis();
  let id = format!("analysis-{created_at}-{:09}", now.timestamp_subsec_nanos());
  let html = extract_html(raw_report);
  let file = html_path(&id)?;
  fs::write(&file, &html).map_err(|error| format!("cannot write {}: {error}", file.display()))?;
  let record = AnalysisRecord {
    id,
    window: window.to_owned(),
    voice: voice.to_owned(),
    created_at,
    html_path: file.to_string_lossy().into_owned(),
    report_bytes: html.len(),
  };
  let metadata = file.with_extension("json");
  fs::write(&metadata, serde_json::to_vec_pretty(&record).map_err(|error| error.to_string())?)
    .map_err(|error| format!("cannot write {}: {error}", metadata.display()))?;
  Ok(record)
}

/// List readable metadata records in reverse chronological order.
#[allow(
  clippy::single_call_fn,
  reason = "The history view invokes list_analyses through Tauri to read report metadata."
)]
#[tauri::command]
pub(in crate::backend) async fn list_analyses() -> Result<Vec<AnalysisRecord>, String> {
  blocking(|| {
    let directory = analyses_dir()?;
    let mut reports: Vec<AnalysisRecord> = fs::read_dir(directory)
      .into_iter()
      .flatten()
      .flatten()
      .map(|entry| entry.path())
      .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
      .filter_map(|path| serde_json::from_slice(&fs::read(path).ok()?).ok())
      .collect();
    reports.sort_by_key(|record| Reverse(record.created_at));
    Ok(reports)
  })
  .await
}

/// Delete both files even if one has already disappeared.
#[allow(
  clippy::single_call_fn,
  reason = "The delete_analysis IPC endpoint removes the metadata and HTML files together."
)]
#[tauri::command]
pub(in crate::backend) async fn delete_analysis(id: String) -> Result<(), String> {
  blocking(move || {
    let html = html_path(&id)?;
    for file in [html.with_extension("json"), html] {
      if let Err(error) = fs::remove_file(&file)
        && error.kind() != ErrorKind::NotFound
      {
        return Err(format!("cannot delete {}: {error}", file.display()));
      }
    }
    Ok(())
  })
  .await
}

/// Open an existing report with the platform's HTML handler.
#[allow(
  clippy::single_call_fn,
  reason = "The history view calls open_analysis through Tauri to launch the HTML handler."
)]
#[tauri::command]
pub(in crate::backend) async fn open_analysis(id: String) -> Result<(), String> {
  blocking(move || {
    let path = html_path(&id)?;
    if !path.exists() {
      return Err(format!("report file not found for {id}"));
    }
    let result = if cfg!(target_os = "macos") {
      Command::new("open").arg(path).spawn()
    } else if cfg!(target_os = "windows") {
      Command::new("cmd").args(["/C", "start", ""]).arg(path).spawn()
    } else {
      Command::new("xdg-open").arg(path).spawn()
    };
    result
      .map(drop)
      .map_err(|error| format!("failed to open report in browser: {error}"))
  })
  .await
}

#[cfg(test)]
mod tests {
  #[cfg(unix)]
  use tauri::async_runtime::block_on;

  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;

  #[cfg(unix)]
  #[test]
  fn report_ids_are_single_safe_stems_and_missing_reports_do_not_launch_a_browser() -> TestResult {
    use crate::backend::test_support::in_test_home;

    in_test_home(|_| {
      let directory = dirs::data_dir()
        .ok_or("missing data directory")?
        .join("dev.kiro.sessions-inspector/analyses");
      for id in ["", "../traversal", "a/b", "a.b", "a b", "\u{e9}"] {
        equal(html_path(id).err(), Some(format!("invalid analysis id: {id}")))?;
      }
      equal(directory.exists(), false)?;
      equal(html_path("Run_1-x")?, directory.join("Run_1-x.html"))?;
      equal(directory.is_dir(), true)?;
      equal(
        block_on(open_analysis("Run_1-x".into())),
        Err("report file not found for Run_1-x".to_owned()),
      )
    })
  }

  #[cfg(unix)]
  #[test]
  fn history_reads_json_metadata_and_deletes_only_the_requested_pair() -> TestResult {
    use std::path::Path;

    use crate::backend::test_support::in_test_home;

    in_test_home(|_| {
      let document = "<html>\u{2713}</html>";
      let saved = save("day", "blunt", document)?;
      let html = Path::new(&saved.html_path);
      let metadata = html.with_extension("json");
      equal(fs::read_to_string(html)?, document)?;
      equal(saved.report_bytes, document.len())?;
      let directory = analyses_dir()?;
      let mut older = saved.clone();
      older.id = "previous".into();
      older.created_at = 1;
      older.html_path = directory.join("previous.html").to_string_lossy().into_owned();
      fs::write(directory.join("previous.json"), serde_json::to_vec(&older)?)?;
      fs::write(directory.join("backup.txt"), serde_json::to_vec(&saved)?)?;
      fs::write(directory.join("broken.json"), "{")?;
      let entries = block_on(list_analyses())?;
      let [ref latest, ref previous] = *entries.as_slice() else {
        return Err("expected exactly two valid report records".into());
      };
      equal(latest.id.as_str(), saved.id.as_str())?;
      equal(latest.html_path.as_str(), saved.html_path.as_str())?;
      equal(latest.window.as_str(), "day")?;
      equal(latest.voice.as_str(), "blunt")?;
      equal(previous.id.as_str(), "previous")?;
      block_on(delete_analysis("previous".into()))?;
      equal(block_on(list_analyses())?.len(), 1)?;
      equal(html.is_file(), true)?;
      block_on(delete_analysis(saved.id.clone()))?;
      equal((html.exists(), metadata.exists()), (false, false))?;
      block_on(delete_analysis(saved.id))?;
      equal(block_on(list_analyses())?.is_empty(), true)?;
      equal(directory.join("backup.txt").is_file(), true)?;
      fs::create_dir_all(directory.join("blocked.json"))?;
      equal(block_on(delete_analysis("blocked".into())).is_err(), true)
    })
  }

  #[test]
  fn escape_sequences_leave_the_surrounding_report_text_intact() -> TestResult {
    equal(strip_ansi("start [1] \u{1b}[31mreport\u{1b}[0m end\u{1b}["), "start [1] report end")
  }

  #[test]
  fn unicode_before_html_preserves_the_document_offsets() -> TestResult {
    equal(extract_html("\u{130}<HTML>report</HTML>trailer"), "<HTML>report</HTML>")?;
    equal(
      extract_html("</html><html>incomplete").contains("&lt;/html&gt;&lt;html&gt;incomplete"),
      true,
    )?;
    equal(extract_html("x < y & z").contains("x &lt; y &amp; z"), true)
  }
}

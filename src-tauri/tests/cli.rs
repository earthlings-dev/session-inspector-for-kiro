//! Verify headless requests through the desktop executable.

// Unix resolves these directories through the child environment.
#[cfg(unix)]
#[cfg(test)]
mod tests {
  use std::env;
  use std::error::Error;
  use std::fs;
  use std::process;
  use std::process::Command;
  use std::process::Output;

  use chrono::Utc;
  use serde_json::Value;
  use serde_json::json;

  /// Exercise the real argument parser with isolated session and report directories.
  fn run(name: &str, arguments: &[&str]) -> Result<Output, Box<dyn Error>> {
    let root = env::temp_dir().join(format!("kiro-cli-{name}-{}-{}", process::id(), Utc::now().timestamp_subsec_nanos()));
    let directory = root.join(".kiro/sessions/workspace/sess_sample");
    fs::create_dir_all(&directory)?;
    // A lost executable override must never fall through to an installed Kiro CLI.
    let local = root.join(".local/bin");
    fs::create_dir_all(&local)?;
    fs::write(local.join("kiro-cli"), [])?;
    let header = json!({"id":"sess_sample","title":"Sample","createdAt":Utc::now().to_rfc3339(),"workspacePaths":["/project"]});
    fs::write(directory.join("session.json"), serde_json::to_vec(&header)?)?;
    let events = [
      json!({"type":"user","content":"private user message"}),
      json!({"type":"tool_call","toolName":"fs_read","executionId":"first","toolCallId":"one","args":{"path":"private input"}}),
      json!({"type":"tool_result","toolCallId":"one","success":false,"content":"permission denied in private output"}),
      json!({"type":"usage_summary","executionId":"first","promptTurnSummaries":[{"usage":0.5},{"usage":0.75}]}),
      json!({"type":"session_metadata","key":"contextUsage","value":{"usagePercentage":12.5}}),
    ];
    let lines = events.map(|payload| json!({"payload":payload}).to_string()).join("\n");
    fs::write(directory.join("messages.jsonl"), lines)?;
    let result = Command::new(env!("CARGO_BIN_EXE_app"))
      .current_dir(&root)
      .env("HOME", &root)
      .env("XDG_CONFIG_HOME", &root)
      .env("XDG_DATA_HOME", &root)
      .env("TMPDIR", &root)
      .args(arguments)
      .output();
    fs::remove_dir_all(root)?;
    Ok(result?)
  }

  #[test]
  fn stats_prints_numeric_totals_without_raw_tool_payloads() -> Result<(), Box<dyn Error>> {
    let output = run("stats", &["stats", "--window", "1d"])?;
    if !output.status.success() {
      return Err(format!("stats failed with {}", output.status).into());
    }
    let text = str::from_utf8(&output.stdout)?;
    let report: Value = serde_json::from_str(text)?;
    for (field, expected) in [
      ("/window", json!("day")),
      ("/totalSessions", json!(1)),
      ("/analyzedSessions", json!(1)),
      ("/totalMessages", json!(2)),
      ("/totalCost", json!(1.25)),
      ("/contextUsageAvg", json!(12.5)),
      ("/overallFailureRate", json!(1.0)),
      ("/toolUsage/readFiles/error", json!(1)),
      ("/errorCategories/permission_denied", json!(1)),
      ("/notableSessions/0/id", json!("sess_sample")),
    ] {
      if report.pointer(field) != Some(&expected) {
        return Err(format!("expected {field} to be {expected} in {report}").into());
      }
    }
    if text.contains("private") {
      return Err("the overview exposed session content".into());
    }
    Ok(())
  }

  #[test]
  fn analyze_returns_failure_when_the_selected_executable_is_missing() -> Result<(), Box<dyn Error>> {
    let output = run("analyze", &["analyze", "week", "--kiro-cli-path", "./missing-kiro-executable"])?;
    let diagnostic = str::from_utf8(&output.stderr)?;
    if output.status.code() != Some(1)
      || !output.stdout.is_empty()
      || !diagnostic.contains("analysis failed: failed to spawn kiro-cli")
      || !diagnostic.contains("missing-kiro-executable")
    {
      return Err(format!("unexpected analysis result with {} and stderr {diagnostic}", output.status).into());
    }
    Ok(())
  }
}

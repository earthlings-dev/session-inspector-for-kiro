//! Serve newline-delimited JSON-RPC over standard I/O.
//! The analyst can append report chunks only in the directory supplied by the launcher.

use std::env;
use std::fs::OpenOptions;
use std::fs::read;
use std::io;
use std::io::BufRead;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;

use chrono::Utc;
use serde_json::Value;
use serde_json::json;

use crate::backend::analysis;
use crate::backend::analysis::SessionStats;
use crate::backend::analysis::UserPrompts;
use crate::backend::analysis::Window;
use crate::backend::sessions::paths;
use crate::backend::sessions::text_field;

/// The launcher selects the output directory before starting the MCP process.
pub(super) const REPORT_DIR_ENV: &str = "KIRO_INSPECTOR_REPORT_DIR";
/// Required allowlist file for desktop reports.
pub(super) const SELECTION_ENV: &str = "KIRO_INSPECTOR_SELECTION";

/// Respond to one request per line until the client closes the stream.
#[allow(
  clippy::single_call_fn,
  reason = "The stdio transport owns line framing, notification handling, and response flushing."
)]
pub(super) fn serve(input: impl BufRead, mut output: impl Write) -> io::Result<()> {
  let locations = paths::resolve();
  let selection = env::var_os(SELECTION_ENV).map(PathBuf::from);
  for incoming in input.lines() {
    let line = incoming?;
    if line.trim().is_empty() {
      continue;
    }
    let request: Value = match serde_json::from_str(&line) {
      Ok(parsed) => parsed,
      Err(error) => {
        write_message(&mut output, &error_response(&Value::Null, -32700, &format!("Parse error: {error}")));
        continue;
      }
    };
    let id = request.get("id");
    let result = match text_field(&request, "method").unwrap_or_default() {
      "initialize" => json!({
        "protocolVersion":"2024-11-05","capabilities":{"tools":{}},
        "serverInfo":{"name":"kiro-sessions-analyst","version":env!("CARGO_PKG_VERSION")},
        "instructions":"Read-only Kiro session analytics. Tools return aggregated, privacy-preserving signals (tool success/failure counts and coarse error categories) \u{2014} never raw tool inputs/outputs. Start with get_overview(window), then drill into notable sessions with get_session_stats and quote the user via get_user_prompts."
      }),
      "notifications/initialized" | "initialized" => continue,
      "ping" => json!({}),
      "tools/list" => json!({"tools":tool_specs()}),
      "tools/call" => match handle_tool_call(request.get("params").unwrap_or(&Value::Null), &locations, selection.as_deref()) {
        Ok(content) => json!({"content":[{"type":"text","text":content}]}),
        Err(message) => json!({"content":[{"type":"text","text":message}],"isError":true}),
      },
      method => {
        if let Some(key) = id {
          write_message(&mut output, &error_response(key, -32601, &format!("Method not found: {method}")));
        }
        continue;
      }
    };
    write_message(&mut output, &json!({"jsonrpc":"2.0","id":id,"result":result}));
  }
  Ok(())
}

/// Keep protocol failures distinct from tools that return an error result.
fn error_response(id: &Value, code: i64, message: &str) -> Value {
  json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

/// Flush each response before waiting for the next request.
fn write_message(output: &mut impl Write, response: &Value) {
  if let Err(error) = writeln!(output, "{response}").and_then(|()| output.flush()) {
    log::warn!("Could not write the MCP response: {error}");
  }
}

/// Describe the tools and their input schemas for discovery.
#[allow(
  clippy::single_call_fn,
  reason = "The tool catalog defines the MCP schemas independently of request dispatch."
)]
fn tool_specs() -> Value {
  let window_prop = json!({
      "type": "string",
      "enum": ["day", "week", "month"],
      "description": "Time window to analyze: last day, week (7d) or month (30d)."
  });
  json!([
      {
          "name": "get_overview",
          "description": "Aggregate optimized stats for the window: session/message/turn counts, active days, cost, per-tool success/failure counts, error-category frequencies, models, autonomy modes, and the most failure-heavy sessions. No raw tool inputs/outputs.",
          "inputSchema": {
              "type": "object",
              "properties": { "window": window_prop },
              "required": ["window"]
          }
      },
      {
          "name": "list_sessions",
          "description": "Lightweight per-session rows for the window (id, title, workspace, date, turns, cost, tool calls/failures, failure rate, top tools, error categories). No raw content.",
          "inputSchema": {
              "type": "object",
              "properties": { "window": window_prop },
              "required": ["window"]
          }
      },
      {
          "name": "get_session_stats",
          "description": "Full per-tool success/failure breakdown and error categories for a single session id. Use to dig into a pattern surfaced by get_overview. No raw content.",
          "inputSchema": {
              "type": "object",
              "properties": {
                  "sessionId": { "type": "string", "description": "Session id from get_overview/list_sessions." }
              },
              "required": ["sessionId"]
          }
      },
      {
          "name": "get_user_prompts",
          "description": "The user's own prompt text for one session (never tool call/result data), so you can quote directives verbatim. Each prompt is truncated to maxChars.",
          "inputSchema": {
              "type": "object",
              "properties": {
                  "sessionId": { "type": "string" },
                  "maxChars": { "type": "integer", "description": "Max characters per prompt (default 500, capped 2000)." }
              },
              "required": ["sessionId"]
          }
      },
      {
          "name": "write_report",
          "description": "Append content to the analysis report for this run. Takes ONLY a report `name` and a `content` chunk \u{2014} there is no path/destination argument. `name` is sanitized to a bare filename (any path structure is stripped, unsafe characters are dropped) and a `.html` extension is applied automatically. Call this repeatedly with the SAME `name` to build up a large document across multiple calls (each call appends); the first call creates the file. Writes exclusively inside a fixed directory this app created for this run \u{2014} it is not possible to write anywhere else on disk.",
          "inputSchema": {
              "type": "object",
              "properties": {
                  "name": {
                      "type": "string",
                      "description": "Report name, e.g. \"report\". Used only to derive the output filename (sanitized; `.html` added automatically) \u{2014} not a path."
                  },
                  "content": {
                      "type": "string",
                      "description": "HTML content to append to the report file."
                  }
              },
              "required": ["name", "content"]
          }
      }
  ])
}

/// Validate tool-specific arguments and serialize the result as MCP text.
#[allow(
  clippy::single_call_fn,
  reason = "MCP tool errors must be returned as content instead of protocol errors."
)]
fn handle_tool_call(params: &Value, locations: &paths::Paths, selection: Option<&Path>) -> Result<String, String> {
  let method = text_field(params, "name").ok_or("missing tool name")?;
  let args = params.get("arguments").unwrap_or(&Value::Null);
  let scope: Option<analysis::Selection> = selection
    .map(|path| {
      let body = read(path).map_err(|error| error.to_string())?;
      serde_json::from_slice(&body).map_err(|error| error.to_string())
    })
    .transpose()?;
  let read = |id: &str| {
    scope
      .as_ref()
      .map_or_else(|| analysis::session_by_id(locations, id), |selected| selected.read(locations, id))
  };
  let window = || {
    let period = text_field(args, "window").ok_or("missing window (day|week|month)")?;
    Window::parse(period).ok_or_else(|| format!("invalid window: {period} (use day|week|month)"))
  };
  let response = match (method, scope.as_ref()) {
    ("get_overview", Some(selected)) => serde_json::to_string_pretty(&selected.overview(locations)),
    ("list_sessions", Some(selected)) => {
      serde_json::to_string_pretty(&selected.stats(locations).into_iter().map(|stat| stat.row).collect::<Vec<_>>())
    }
    ("get_overview", None) => serde_json::to_string_pretty(&analysis::compute_overview(locations, window()?)),
    ("list_sessions", None) => serde_json::to_string_pretty(&analysis::list_session_rows(locations, window()?)),
    ("get_session_stats", _) => {
      let id = text_field(args, "sessionId").ok_or("missing sessionId")?;
      let detail = read(id)?;
      serde_json::to_string_pretty(&SessionStats::summarize(&detail, Utc::now().timestamp_millis()))
    }
    ("get_user_prompts", _) => {
      let limit = args.get("maxChars").and_then(Value::as_u64).unwrap_or_default().min(2000);
      let max_chars = usize::try_from(limit).map_err(|error| error.to_string())?;
      let id = text_field(args, "sessionId").ok_or("missing sessionId")?;
      serde_json::to_string_pretty(&UserPrompts::from((read(id)?, max_chars)))
    }
    ("write_report", _) => {
      let name = text_field(args, "name").ok_or("missing name")?;
      let content = text_field(args, "content").ok_or("missing content")?;
      let file = write_report(name, content)?;
      serde_json::to_string_pretty(&json!({"fileName":file,"bytesWritten":content.len()}))
    }
    (other, _) => return Err(format!("unknown tool: {other}")),
  };
  response.map_err(|error| error.to_string())
}

/// Keep only a bounded, portable file stem from the last path component.
#[allow(
  clippy::single_call_fn,
  reason = "Report names cross the boundary from model output to a local filename."
)]
fn sanitize_report_name(raw: &str) -> String {
  let base = Path::new(raw).file_name().and_then(|name| name.to_str()).unwrap_or_default();
  let mut stem = String::with_capacity(base.len());
  for symbol in base.chars() {
    match symbol {
      safe if safe.is_ascii_alphanumeric() || matches!(safe, '-' | '_') => stem.push(safe),
      _ if !stem.is_empty() && !stem.ends_with('-') => stem.push('-'),
      _ => {}
    }
  }
  let trimmed = stem.trim_matches('-');
  if trimmed.is_empty() {
    "report".to_owned()
  } else {
    trimmed.chars().take(120).collect()
  }
}

/// Append one chunk to the report under the directory configured by the launcher.
#[allow(
  clippy::single_call_fn,
  reason = "This is the only MCP operation permitted to write a file."
)]
fn write_report(name: &str, content: &str) -> Result<String, String> {
  let configured = env::var(REPORT_DIR_ENV).map_err(|error| match error {
    env::VarError::NotPresent => "write_report is not available in this context (no report directory configured)",
    env::VarError::NotUnicode(_) => "configured report directory is not valid Unicode",
  })?;
  let directory = PathBuf::from(configured);
  if !directory.is_dir() {
    return Err("configured report directory does not exist".into());
  }
  let filename = format!("{}.html", sanitize_report_name(name));
  let path = directory.join(&filename);
  if path.parent() != Some(directory.as_path()) {
    return Err("resolved report path escaped the report directory".into());
  }
  OpenOptions::new()
    .create(true)
    .append(true)
    .open(&path)
    .and_then(|mut file| file.write_all(content.as_bytes()))
    .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
  Ok(filename)
}

#[cfg(test)]
mod tests {
  use std::fs;

  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  use crate::backend::test_support::session_paths;
  use crate::backend::test_support::write_ide;

  #[test]
  fn report_tools_use_the_saved_selection_even_when_the_request_names_another_window() -> TestResult {
    let locations = session_paths();
    write_ide(
      &locations,
      "archive",
      1000,
      &json!({
        "sessionId":"old","history":[
          {"timestamp":1000,"message":{"role":"user","content":"selected"}},
          {"timestamp":2000,"message":{"role":"user","content":"later"}}
        ]
      }),
    )?;
    write_ide(&locations, "current", Utc::now().timestamp_millis(), &json!({"sessionId":"recent"}))?;
    let file = locations.global_storage.join("selection.json");
    fs::write(
      &file,
      serde_json::to_vec(&json!({
        "from":1000,"to":2000,"label":"Archive","sessions":{"old":"ide:archive"}
      }))?,
    )?;
    let call = |method: &str, selection: Option<&Path>| -> TestResult<Value> {
      let request = json!({"name":method,"arguments":{"window":"day","sessionId":"old"}});
      Ok(serde_json::from_str(&handle_tool_call(&request, &locations, selection)?)?)
    };
    let selected = Some(file.as_path());
    let overview = call("get_overview", selected)?;
    equal(overview.get("window"), Some(&json!("Archive")))?;
    equal(overview.get("totalMessages"), Some(&json!(1)))?;
    equal(call("get_overview", None)?.get("window"), Some(&json!("day")))?;
    for (scope, expected) in [(selected, "old"), (None, "recent")] {
      let rows = call("list_sessions", scope)?;
      equal(rows.as_array().map(Vec::len), Some(1))?;
      equal(rows.pointer("/0/id"), Some(&json!(expected)))?;
    }
    equal(call("get_session_stats", selected)?.get("messages"), Some(&json!(1)))?;
    equal(call("get_user_prompts", selected)?.get("prompts"), Some(&json!(["selected"])))?;
    for name in ["get_user_prompts", "get_session_stats"] {
      let request = json!({"name":name,"arguments":{"sessionId":"recent"}});
      equal(
        handle_tool_call(&request, &locations, selected).err().as_deref(),
        Some("Session outside this analysis"),
      )?;
    }
    fs::remove_file(&file)?;
    equal(call("get_overview", selected).is_err(), true)
  }

  #[test]
  fn discovery_exposes_the_analyst_tools_and_their_required_inputs() -> TestResult {
    let mut output = Vec::new();
    serve(b"{\"method\":\"tools/list\",\"id\":9}\n".as_slice(), &mut output)?;
    let response: Value = serde_json::from_slice(&output)?;
    equal(response.get("id"), Some(&json!(9)))?;
    let tools = response
      .pointer("/result/tools")
      .and_then(Value::as_array)
      .ok_or("missing tools")?;
    let expected = [
      ("get_overview", json!(["window"])),
      ("list_sessions", json!(["window"])),
      ("get_session_stats", json!(["sessionId"])),
      ("get_user_prompts", json!(["sessionId"])),
      ("write_report", json!(["name", "content"])),
    ];
    equal(tools.len(), expected.len())?;
    for (name, required) in expected {
      let tool = tools.iter().find(|entry| text_field(entry, "name") == Some(name)).ok_or(name)?;
      equal(tool.pointer("/inputSchema/required"), Some(&required))?;
      if matches!(name, "get_overview" | "list_sessions") {
        equal(
          tool.pointer("/inputSchema/properties/window/enum"),
          Some(&json!(["day", "week", "month"])),
        )?;
      }
    }
    Ok(())
  }

  #[test]
  fn sanitize_report_name_strips_traversal() -> TestResult {
    equal(sanitize_report_name("../../etc/passwd"), "passwd")?;
    equal(sanitize_report_name("/etc/passwd"), "passwd")?;
    equal(sanitize_report_name("a/b/../../c"), "c")
  }

  #[test]
  fn sanitize_report_name_drops_unsafe_chars_and_extensions() -> TestResult {
    equal(sanitize_report_name("report.html"), "report-html")?;
    equal(sanitize_report_name("my report!!"), "my-report")?;
    equal(sanitize_report_name("<script>alert(1)</script>"), "script")?;
    equal(sanitize_report_name("weird<>name"), "weird-name")
  }

  #[test]
  fn sanitize_report_name_falls_back_when_empty() -> TestResult {
    for input in ["", "../", "***"] {
      equal(sanitize_report_name(input), "report")?;
    }
    Ok(())
  }

  #[test]
  fn sanitize_report_name_preserves_safe_names() -> TestResult {
    equal(sanitize_report_name("report"), "report")?;
    equal(sanitize_report_name("kiro-insights_v2"), "kiro-insights_v2")
  }

  #[test]
  fn server_recovers_from_invalid_json_and_skips_notifications() -> TestResult {
    let input = concat!(
      "invalid\n",
      r#"{"method":"initialized"}"#,
      "\n",
      r#"{"method":"missing","id":7}"#,
      "\n",
      r#"{"method":"ping","id":8}"#,
      "\n"
    );
    let mut output = Vec::new();
    serve(input.as_bytes(), &mut output)?;
    let responses = str::from_utf8(&output)?
      .lines()
      .map(serde_json::from_str::<Value>)
      .collect::<Result<Vec<_>, _>>()?;
    let [ref invalid, ref missing, ref ping] = *responses.as_slice() else {
      return Err("expected exactly three responses".into());
    };
    equal(invalid.pointer("/error/code"), Some(&json!(-32700)))?;
    equal(missing.pointer("/error/code"), Some(&json!(-32601)))?;
    equal(missing.get("id"), Some(&json!(7)))?;
    equal(ping, &json!({"id":8,"jsonrpc":"2.0","result":{}}))
  }
}

//! Reconstruct assistant turns, tool results, and subagent calls from CLI traces.

use std::collections::HashMap;
use std::fs::File;
use std::io::BufRead as _;
use std::io::BufReader;
use std::path::Path;

use serde_json::Value;
use serde_json::json;

use super::Usage;

/// Count malformed records without retaining their text.
pub(super) fn read_events<'a>(path: &Path, unreadable: &'a mut u64) -> impl Iterator<Item = Value> + use<'a> {
  let input = File::open(path);
  if input.is_err() {
    *unreadable = unreadable.saturating_add(1);
  }
  input
    .into_iter()
    .flat_map(|file| BufReader::new(file).lines())
    .filter_map(move |line| {
      let record = line.ok().and_then(|text| serde_json::from_str(&text).ok());
      if record.is_none() {
        *unreadable = unreadable.saturating_add(1);
      }
      record
    })
}

use crate::backend::sessions::accrue;
use crate::backend::sessions::entries;
use crate::backend::sessions::insights::Events;
use crate::backend::sessions::insights::Facts;
use crate::backend::sessions::insights::credit;
use crate::backend::sessions::insights::timestamp;
use crate::backend::sessions::text_field;
use crate::backend::sessions::types::Action;
use crate::backend::sessions::types::HistoryMsg;

/// Read each reported charge without copying the usage record.
pub(super) fn credits(payload: &Value) -> impl Iterator<Item = f64> {
  entries(payload, "promptTurnSummaries").iter().filter_map(credit)
}

/// A call id identifies a particular action in a particular turn.
type Pending = HashMap<String, (usize, usize)>;

/// Messages under construction and references to their unanswered calls.
#[derive(Default)]
struct Transcript {
  /// Messages in display order.
  history:   Vec<HistoryMsg>,
  /// Calls awaiting a tool result.
  tools:     Pending,
  /// Subagents awaiting completion, keyed separately from tools.
  subagents: Pending,
}

impl Transcript {
  /// Start a user turn and end any ongoing assistant response.
  fn prompt(&mut self, content: String, at: Option<i64>) {
    self.history.push(HistoryMsg {
      at,
      role: "user".to_owned(),
      content,
      ..Default::default()
    });
  }

  /// Merge adjacent fragments of one execution and charge only its first message.
  fn assistant<'a>(
    history: &'a mut Vec<HistoryMsg>,
    execution: Option<&str>,
    charge: impl FnOnce() -> f64,
  ) -> Option<(usize, &'a mut HistoryMsg)> {
    if history
      .last()
      .is_none_or(|previous| previous.role != "assistant" || previous.execution_id.as_deref() != execution)
    {
      history.push(HistoryMsg {
        role: "assistant".to_owned(),
        execution_id: execution.map(str::to_owned),
        cost: charge(),
        ..Default::default()
      });
    }
    history.iter_mut().enumerate().next_back()
  }
}

/// Consume each pending id once so duplicate results cannot replace an earlier result.
fn take_call<'a>(pending: &mut Pending, history: &'a mut [HistoryMsg], id: Option<&str>) -> Option<&'a mut Action> {
  let (message, index) = pending.remove(id?)?;
  history.get_mut(message)?.actions.get_mut(index)
}

/// Preserve display order for every action and track only calls with a result id.
fn record_action(pending: &mut Pending, message: &mut HistoryMsg, index: usize, id: Option<&str>, action: Action) {
  let position = message.push_action(action);
  if let Some(key) = id {
    pending.extend([(key.to_owned(), (index, position))]);
  }
}

/// Read the tool name and arguments from either CLI format.
fn tool(call: &Value, name_field: &str, input_field: &str) -> Action {
  let name = text_field(call, name_field).unwrap_or_default();
  let key: String = name
    .chars()
    .filter(char::is_ascii_alphanumeric)
    .map(|symbol| symbol.to_ascii_lowercase())
    .collect();
  let kind = match key.as_str() {
    "" if name.is_empty() => "tool",
    "shell" | "bash" | "execcommand" | "executebash" | "runcommand" | "commandexecution" => "runCommand",
    "read" | "fsread" | "readfile" | "readfiles" | "readmultiplefiles" => "readFiles",
    "write" | "fswrite" | "writefile" => "write",
    "replace" | "strreplace" => "replace",
    "create" => "create",
    "knowledge" => "knowledge",
    "invokesubagent" => "subagent",
    _ if matches!(key.as_str(), "listdirectory" | "grep") || key.contains("search") => "search",
    _ => name,
  };
  Action {
    kind: kind.to_owned(),
    raw_tool_name: Some(name.to_owned()),
    state: Some("Pending".to_owned()),
    input: Some(call.get(input_field).cloned().unwrap_or_else(|| json!({}))),
    ..Default::default()
  }
}

/// Use the same completion labels for tools and subagents.
fn outcome(failed: bool) -> String {
  if failed { "Error" } else { "Success" }.to_owned()
}

/// Flatten a single legacy result and preserve non-text records in a mixed response.
#[allow(
  clippy::single_call_fn,
  reason = "Legacy results have distinct representations for single and mixed payloads."
)]
fn result_body(parts: &[Value]) -> Option<Value> {
  match *parts {
    [] => None,
    [ref only] if matches!(text_field(only, "kind"), Some("text" | "json")) => only.get("data").cloned(),
    [ref only] => Some(only.clone()),
    _ => Some(Value::Array(
      parts
        .iter()
        .map(|part| {
          if text_field(part, "kind") == Some("text") {
            part.get("data").cloned().unwrap_or_default()
          } else {
            part.clone()
          }
        })
        .collect(),
    )),
  }
}

/// Join text fragments from a legacy prompt or assistant message.
pub(in crate::backend) fn legacy_text(parts: &[Value]) -> String {
  parts
    .iter()
    .filter(|part| text_field(part, "kind") == Some("text"))
    .filter_map(|part| text_field(part, "data"))
    .collect::<Vec<_>>()
    .join("\n")
}

/// Attach the next turn charge only when a new assistant message begins.
#[allow(
  clippy::single_call_fn,
  reason = "Legacy transcripts pair charges by turn position instead of execution id."
)]
pub(super) fn legacy_history(events: impl Iterator<Item = Value>, charges: Vec<f64>) -> Vec<HistoryMsg> {
  let mut turns = charges.into_iter();
  let mut transcript = Transcript::default();
  for record in events {
    let at = timestamp(&record);
    let body = record.get("data").unwrap_or(&Value::Null);
    let parts = entries(body, "content");
    let kind = text_field(&record, "kind");
    if kind == Some("Prompt") {
      transcript.prompt(legacy_text(parts), at);
      continue;
    }
    if kind == Some("AssistantMessage") {
      let Some((index, message)) = Transcript::assistant(&mut transcript.history, None, || turns.next().unwrap_or_default()) else {
        continue;
      };
      message.at = message.at.or(at);
      for part in parts {
        let content = part.get("data").unwrap_or(&Value::Null);
        match text_field(part, "kind") {
          Some("text") => message.push_text(content.as_str().unwrap_or_default()),
          Some("toolUse") => record_action(&mut transcript.tools, message, index, text_field(content, "toolUseId"), Action {
            at,
            ..tool(content, "name", "input")
          }),
          _ => (),
        }
      }
      continue;
    }
    if kind != Some("ToolResults") {
      continue;
    }
    for result in parts
      .iter()
      .filter(|part| text_field(part, "kind") == Some("toolResult"))
      .filter_map(|part| part.get("data"))
    {
      let Some(action) = take_call(&mut transcript.tools, &mut transcript.history, text_field(result, "toolUseId")) else {
        continue;
      };
      action.duration_ms = elapsed(action.at, at);
      action.state = Some(match text_field(result, "status").unwrap_or_default() {
        "success" => outcome(false),
        "error" => outcome(true),
        other => other.to_owned(),
      });
      action.output = result_body(entries(result, "content"));
    }
  }
  transcript.history
}

/// Parse both top-level and subagent traces with the same event ordering rules.
pub(super) fn unified_history(path: &Path, facts: &mut Facts) -> (Vec<HistoryMsg>, Usage) {
  let mut unreadable = 0;
  let mut timeline = Events::new(facts);
  let result = parse_v3_records(read_events(path, &mut unreadable).inspect(|event| {
    if let Some(payload) = event.get("payload") {
      timeline.record(payload, timestamp(event));
    }
  }));
  facts.unreadable = unreadable;
  result
}

/// Ignore durations when the source clock ran backward.
fn elapsed(start: Option<i64>, end: Option<i64>) -> Option<i64> {
  end?.checked_sub(start?).filter(|duration| *duration >= 0)
}

/// Prefer the measured duration when the source records it.
fn call_duration(payload: &Value, start: Option<i64>, end: Option<i64>) -> Option<i64> {
  payload
    .get("durationMs")
    .and_then(Value::as_i64)
    .filter(|duration| *duration >= 0)
    .or_else(|| elapsed(start, end))
}

/// Resolve late charges against the first reply for each execution after reading the stream.
#[allow(
  clippy::single_call_fn,
  reason = "The unified parser resolves execution ids and tool results independently of file I/O."
)]
pub(super) fn parse_v3_records(events: impl Iterator<Item = Value>) -> (Vec<HistoryMsg>, Usage) {
  let mut charges = HashMap::<String, f64>::new();
  let mut usage = Usage::default();
  let mut transcript = Transcript::default();
  for mut record in events {
    let at = timestamp(&record);
    let Some(payload) = record.get_mut("payload") else { continue };
    usage.record(payload);
    let event = text_field(payload, "type").unwrap_or_default();
    match event {
      "usage_summary" => {
        if let Some(id) = text_field(payload, "executionId") {
          accrue(charges.entry(id.to_owned()).or_default(), credits(payload));
        }
      }
      "user" => {
        if let Some(content) = text_field(payload, "content").filter(|text| !text.trim().is_empty()) {
          transcript.prompt(content.to_owned(), at);
        }
      }
      "assistant" | "tool_call" | "sub_agent_start" => {
        let execution = text_field(payload, "executionId");
        let parent = if event == "sub_agent_start" {
          text_field(payload, "parentExecutionId").or(execution)
        } else {
          execution
        };
        let Some((index, message)) = Transcript::assistant(&mut transcript.history, parent, f64::default) else {
          continue;
        };
        message.at = message.at.or(at);
        match event {
          "tool_call" => {
            let call = Action {
              at,
              ..tool(payload, "toolName", "args")
            };
            record_action(&mut transcript.tools, message, index, text_field(payload, "toolCallId"), call);
          }
          "sub_agent_start" => {
            let id = text_field(payload, "subSessionId");
            let name = text_field(payload, "subAgentName")
              .filter(|name| !name.is_empty())
              .unwrap_or("invoke_sub_agent");
            let call = Action {
              at,
              kind: "subagent".to_owned(),
              raw_tool_name: Some(name.to_owned()),
              state: Some("Pending".to_owned()),
              input: Some(json!({"subAgentName":payload.get("subAgentName"),"prompt":payload.get("prompt")})),
              sub_session_id: id.map(str::to_owned),
              ..Action::default()
            };
            record_action(&mut transcript.subagents, message, index, id, call);
          }
          _ => message.push_text(text_field(payload, "content").unwrap_or_default()),
        }
      }
      "tool_result" => {
        let Some(action) = take_call(&mut transcript.tools, &mut transcript.history, text_field(payload, "toolCallId")) else {
          continue;
        };
        let failed = payload.get("success").and_then(Value::as_bool) == Some(false);
        action.duration_ms = call_duration(payload, action.at, at);
        action.state = Some(outcome(failed));
        let body = payload.get_mut("content").map_or(Value::Null, Value::take);
        action.output = Some(body.as_str().and_then(|text| serde_json::from_str(text).ok()).unwrap_or(body));
      }
      "sub_agent_complete" => {
        let Some(action) = take_call(
          &mut transcript.subagents,
          &mut transcript.history,
          text_field(payload, "subSessionId"),
        ) else {
          continue;
        };
        action.duration_ms = call_duration(payload, action.at, at);
        action.state = Some(outcome(text_field(payload, "status") == Some("error")));
        action.output = Some(json!({"response":payload.get("response"),"errorMessage":payload.get("errorMessage")}));
      }
      _ => {}
    }
  }
  for message in &mut transcript.history {
    if let Some(id) = message.execution_id.as_ref() {
      message.cost = charges.remove(id).unwrap_or_default();
    }
  }
  (transcript.history, usage)
}

#[cfg(test)]
mod tests {
  use std::slice;

  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;

  #[test]
  fn tool_names_preserve_the_original_spelling_and_pending_arguments() -> TestResult {
    for (name, kind) in [
      ("", "tool"),
      ("---", "---"),
      ("execute_bash", "runCommand"),
      ("fs_read", "readFiles"),
      ("FS-Write", "write"),
      ("str_replace", "replace"),
      ("Create", "create"),
      ("Knowledge", "knowledge"),
      ("invoke_subagent", "subagent"),
      ("list_directory", "search"),
      ("grep", "search"),
      ("CodeSearch", "search"),
      ("my_custom_tool", "my_custom_tool"),
    ] {
      let call = json!({"toolName":name,"args":{"line":42}});
      let action = tool(&call, "toolName", "args");
      equal((name, action.kind.as_str()), (name, kind))?;
      equal(action.raw_tool_name.as_deref(), Some(name))?;
      equal(action.state.as_deref(), Some("Pending"))?;
      equal(action.input, Some(json!({"line":42})))?;
      equal(action.output, None)?;
    }
    Ok(())
  }

  #[test]
  fn legacy_results_keep_non_text_parts_and_unwrap_standalone_data() -> TestResult {
    let text = json!({"kind":"text","data":"line"});
    let object = json!({"kind":"json","data":{"count":3}});
    let image = json!({"kind":"image","data":"encoded"});
    equal(result_body(&[]), None)?;
    for (part, expected) in [(&text, json!("line")), (&object, json!({"count":3})), (&image, image.clone())] {
      equal(result_body(slice::from_ref(part)), Some(expected))?;
    }
    equal(
      result_body(&[text, object, image]),
      Some(json!([
        "line", {"kind":"json","data":{"count":3}}, {"kind":"image","data":"encoded"}
      ])),
    )
  }

  #[test]
  fn running_subagent_keeps_its_own_start_and_has_no_result_until_completion() -> TestResult {
    let events = [
      json!({"timestamp":1000,"payload":{"type":"assistant","executionId":"parent","content":"starting"}}),
      json!({"timestamp":1250,"payload":{"type":"sub_agent_start","parentExecutionId":"parent",
        "subSessionId":"child","subAgentName":"review","prompt":"inspect"}}),
    ];
    let (history, _) = parse_v3_records(events.into_iter());
    let [ref parent] = *history.as_slice() else {
      return Err("expected one parent turn".into());
    };
    equal(parent.at, Some(1000))?;
    equal(parent.actions.as_slice(), [Action {
      at:             Some(1250),
      duration_ms:    None,
      kind:           "subagent".into(),
      raw_tool_name:  Some("review".into()),
      state:          Some("Pending".into()),
      input:          Some(json!({"subAgentName":"review","prompt":"inspect"})),
      output:         None,
      sub_session_id: Some("child".into()),
      terminal:       None,
      result:         None,
    }])
  }

  #[test]
  fn subagents_join_the_parent_turn_and_complete_by_session_id() -> TestResult {
    let events = [
      json!({"type":"user","content":"delegate"}),
      json!({"type":"assistant","executionId":"parent","content":"starting"}),
      json!({"type":"sub_agent_start","executionId":"child","parentExecutionId":"parent","subSessionId":"a","subAgentName":"review","prompt":"inspect"}),
      json!({"type":"sub_agent_start","executionId":"other","parentExecutionId":"parent","subSessionId":"b","subAgentName":""}),
      json!({"type":"assistant","executionId":"next","content":"waiting"}),
      json!({"type":"sub_agent_complete","subSessionId":"b","status":"error","errorMessage":"stopped"}),
      json!({"type":"sub_agent_complete","subSessionId":"a","status":"success","response":"done"}),
      json!({"type":"usage_summary","executionId":"parent","promptTurnSummaries":[{"usage":1.5}]}),
    ];
    let (history, _) = parse_v3_records(events.into_iter().map(|payload| json!({"payload":payload})));
    let [ref prompt, ref parent, ref next] = *history.as_slice() else {
      return Err("expected a user prompt and two distinct executions".into());
    };
    equal(prompt.role.as_str(), "user")?;
    equal(parent.execution_id.as_deref(), Some("parent"))?;
    equal(parent.cost, 1.5)?;
    equal(next.execution_id.as_deref(), Some("next"))?;
    equal(next.actions.is_empty(), true)?;
    let [ref review, ref unnamed] = *parent.actions.as_slice() else {
      return Err("expected two subagents in the parent execution".into());
    };
    equal(review.kind.as_str(), "subagent")?;
    equal(review.sub_session_id.as_deref(), Some("a"))?;
    equal(review.raw_tool_name.as_deref(), Some("review"))?;
    equal(review.state.as_deref(), Some("Success"))?;
    equal(&review.input, &Some(json!({"subAgentName":"review","prompt":"inspect"})))?;
    equal(&review.output, &Some(json!({"response":"done","errorMessage":null})))?;
    equal(unnamed.sub_session_id.as_deref(), Some("b"))?;
    equal(unnamed.raw_tool_name.as_deref(), Some("invoke_sub_agent"))?;
    equal(unnamed.state.as_deref(), Some("Error"))?;
    equal(&unnamed.output, &Some(json!({"response":null,"errorMessage":"stopped"})))
  }

  #[test]
  fn tool_timing_falls_back_to_elapsed_time_only_for_ordered_timestamps() -> TestResult {
    let invalid = json!({"durationMs":-1});
    equal(call_duration(&invalid, Some(10), Some(30)), Some(20))?;
    equal(call_duration(&invalid, Some(10), Some(9)), None)?;
    equal(call_duration(&invalid, None, Some(30)), None)?;
    equal(call_duration(&json!({"durationMs":0}), Some(10), Some(30)), Some(0))
  }

  #[test]
  fn legacy_turn_retains_interleaving_and_resolves_its_result() -> TestResult {
    let raw = r#"{"kind":"Prompt","data":{"content":[{"kind":"text","data":"help"}]}}
{"kind":"AssistantMessage","data":{"meta":{"timestamp":2},"content":[{"kind":"text","data":"first"},{"kind":"toolUse","data":{"name":"fs_read","toolUseId":"a"}}]}}
{"kind":"ToolResults","data":{"meta":{"timestamp":5},"content":[{"kind":"toolResult","data":{"toolUseId":"a","status":"success","content":[{"kind":"text","data":"read"}]}}]}}
{"kind":"AssistantMessage","data":{"content":[{"kind":"text","data":"last"}]}}"#;
    let records = raw
      .lines()
      .map(serde_json::from_str)
      .collect::<serde_json::Result<Vec<Value>>>()?;
    let history = legacy_history(records.into_iter(), vec![1.5, 2.0]);
    let [ref user, ref reply] = *history.as_slice() else {
      return Err("expected a prompt and one assistant turn".into());
    };
    equal(user.content.as_str(), "help")?;
    equal(user.role.as_str(), "user")?;
    equal(reply.content.as_str(), "first\nlast")?;
    equal(reply.cost, 1.5)?;
    let call = reply.actions.first().ok_or("missing legacy call")?;
    equal((call.at, call.duration_ms), (Some(2000), Some(3000)))?;
    let serialized = serde_json::to_value(reply)?;
    equal(serialized.get("blocks").and_then(Value::as_array).map(Vec::len), Some(3))?;
    equal(serialized.pointer("/blocks/1/actionState"), Some(&json!("Success")))?;
    equal(serialized.pointer("/blocks/1/actionType"), Some(&json!("readFiles")))?;
    equal(serialized.pointer("/blocks/1/output"), Some(&json!("read")))
  }
}

//! Page the open transcript. Every page and output belongs to an immutable revision.
use std::collections::HashMap;
use std::collections::VecDeque;
use std::mem;
use std::sync::Arc;
use std::sync::LazyLock;

use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;

use super::analysis::ToolState;
use super::parallel::blocking;
use super::sessions::catalog;
use super::sessions::live;
use super::sessions::paths;
use super::sessions::types::HistoryMsg;
use super::sessions::types::SessionDetail;
use super::sessions::types::Terminal;

/// Tie the session identity to a generation and its immutable transcript.
type Generation = (u64, String, Arc<[HistoryMsg]>);

/// Two older generations let pending requests finish while a new snapshot arrives.
#[derive(Default)]
struct Cache {
  /// Last issued generation.
  next:     u64,
  /// Recent session histories.
  sessions: VecDeque<Generation>,
}
/// Hold only open transcripts in process memory.
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(|| Mutex::new(Cache::default()));

/// Read only transport fields before the command's own output begins.
fn terminal_id(record: &Value) -> Option<u64> {
  if let Some(id) = record.get("session_id") {
    return id.as_u64().or_else(|| id.as_str()?.parse().ok());
  }
  let text = record.as_str()?;
  if text.starts_with('{') {
    return serde_json::from_str::<Value>(text)
      .ok()
      .filter(Value::is_object)
      .as_ref()
      .and_then(terminal_id);
  }
  text
    .lines()
    .take_while(|line| *line != "Output:")
    .find_map(|line| line.strip_prefix("Process running with session ID ")?.trim().parse().ok())
}

/// Keep calls in their original position, linking only explicitly matching terminal IDs.
pub(super) fn annotate(history: &mut [HistoryMsg]) {
  let mut active = HashMap::new();
  let exited = |out: &Value| {
    out.get("exit_code").is_some_and(Value::is_number)
      || out.as_str().is_some_and(|text| {
        text
          .lines()
          .take_while(|line| *line != "Output:")
          .any(|line| line.starts_with("Process exited with code "))
      })
  };
  for (message, entry) in history.iter_mut().enumerate() {
    for (action, call) in entry.actions.iter_mut().enumerate() {
      call.result = Some(ToolState::from(&*call).label());
      let name = call.raw_tool_name.as_deref().unwrap_or(&call.kind);
      if name == "exec_command"
        && let Some(id) = call.output.as_ref().and_then(terminal_id)
      {
        let terminal = Terminal {
          id,
          message,
          action,
        };
        active.extend([(id, terminal)]);
        call.terminal = Some(terminal);
      }
      if name != "write_stdin" {
        continue;
      }
      let Some(id) = call.input.as_ref().and_then(terminal_id) else {
        continue;
      };
      call.terminal = active.get(&id).copied();
      if call.output.as_ref().is_some_and(exited) {
        let _finished = active.remove(&id);
      }
    }
  }
}

/// Resolve a page against its original generation.
fn load(handle: u64) -> Result<Arc<[HistoryMsg]>, String> {
  CACHE
    .lock()
    .sessions
    .iter()
    .find(|entry| entry.0 == handle)
    .map(|entry| Arc::clone(&entry.2))
    .ok_or_else(|| "Session changed. Reopen it to load this page.".into())
}

/// Return the smallest ordered suffix that can replace the old outline.
#[derive(Serialize)]
pub(super) struct Outline {
  /// Session summary with the history removed.
  meta:    SessionDetail,
  /// Message descriptors with fields for filtering and jump controls.
  entries: Vec<Value>,
  /// Messages that retain their old content and expansion state.
  prefix:  usize,
  /// Reader generation for page requests.
  handle:  u64,
}

/// Keep large message bodies in Rust until a visible page requests them.
#[allow(
  clippy::single_call_fn,
  reason = "The cache publishes each message outline together with its generation."
)]
fn outline(mut meta: SessionDetail, workspace: &str, previous: Option<u64>) -> Outline {
  annotate(&mut meta.history);
  let history: Arc<[HistoryMsg]> = mem::take(&mut meta.history).into();
  let key = format!("{}:{workspace}:{}", workspace.len(), meta.session_id);
  let mut cache = CACHE.lock();
  let earlier = cache
    .sessions
    .iter()
    .find(|entry| Some(entry.0) == previous && entry.1 == key)
    .map(|entry| Arc::clone(&entry.2));
  let handle = cache.next.saturating_add(1);
  cache.next = handle;
  cache.sessions.push_front((handle, key, Arc::clone(&history)));
  cache.sessions.truncate(3);
  drop(cache);
  let prefix = earlier.map_or(0, |old| old.iter().zip(history.iter()).take_while(|pair| pair.0 == pair.1).count());
  let entries=history.iter().skip(prefix).map(|message|json!({
    "role":message.role,"at":message.at,"content":"","hasText":!message.content.is_empty(),"deferred":true,
    "actions":message.actions.iter().map(|action|json!({"actionType":action.kind,"actionState":action.state,"subSessionId":action.sub_session_id,"hasOutput":action.output.is_some(),"result":action.result,"terminal":action.terminal})).collect::<Vec<_>>()
  })).collect();
  Outline {
    meta,
    entries,
    prefix,
    handle,
  }
}

/// Load a validated root session for paged reading.
#[allow(
  clippy::single_call_fn,
  reason = "Tauri dispatches transcript requests through this command."
)]
#[tauri::command]
pub(super) async fn conversation(workspace_id: String, session_id: String, previous: Option<u64>) -> Result<Outline, String> {
  blocking(move || {
    let roots = paths::resolve();
    let detail = live::detail(&roots, &catalog::get(&roots), &workspace_id, &session_id)?;
    Ok(outline(detail, &workspace_id, previous))
  })
  .await
}

/// Output indexes refer to the unfiltered action array.
#[allow(
  clippy::single_call_fn,
  reason = "The page projection omits deferred outputs without changing the cached transcript."
)]
fn page_entry(history: &[HistoryMsg], i: usize) -> Result<Value, String> {
  let entry = history.get(i).ok_or("Message outside the transcript")?;
  let mut actions = Vec::new();
  let mut outputs = Vec::new();
  for (index, action) in entry.actions.iter().enumerate() {
    let mut projected = super::sessions::types::Action {
      result:         action.result,
      terminal:       action.terminal,
      at:             action.at,
      duration_ms:    action.duration_ms,
      kind:           action.kind.clone(),
      raw_tool_name:  action.raw_tool_name.clone(),
      state:          action.state.clone(),
      input:          action.input.clone(),
      sub_session_id: action.sub_session_id.clone(),
      output:         None,
    };
    if matches!(action.kind.as_str(), "say" | "reasoning" | "subagent") {
      projected.output.clone_from(&action.output);
    }
    if projected.output.is_none() && action.output.is_some() {
      outputs.push(index);
    }
    actions.push(projected);
  }
  let projected = entry.project(actions);
  Ok(json!({"index":i,"entry":projected,"outputs":outputs}))
}

/// Fetch only the requested visible rows. Large outputs stay behind individual disclosure controls.
#[allow(
  clippy::single_call_fn,
  reason = "Tauri dispatches each visible page through this command."
)]
#[tauri::command]
pub(super) async fn message_page(handle: u64, positions: Vec<usize>) -> Result<Vec<Value>, String> {
  blocking(move || {
    let history = load(handle)?;
    positions.into_iter().take(64).map(|i| page_entry(&history, i)).collect()
  })
  .await
}

/// Look up the tool result in the same revision used for its input.
#[allow(
  clippy::single_call_fn,
  reason = "A tool disclosure requests its output through Tauri."
)]
#[tauri::command]
pub(super) async fn tool_output(handle: u64, position: usize, action: usize) -> Result<Value, String> {
  blocking(move || {
    load(handle)?
      .get(position)
      .and_then(|message| message.actions.get(action))
      .and_then(|tool| tool.output.clone())
      .ok_or_else(|| "Tool result unavailable".to_owned())
  })
  .await
}

/// Find matches without transferring every tool argument or result to the webview.
#[allow(
  clippy::single_call_fn,
  reason = "The Find field invokes this command through Tauri."
)]
#[tauri::command]
pub(super) async fn find_messages(
  handle: u64,
  query: String,
  types: Vec<String>,
  errors: bool,
  hidden_results: Option<Vec<String>>,
) -> Result<Vec<usize>, String> {
  blocking(move || search(handle, &query, &types, errors, &hidden_results.unwrap_or_default())).await
}

/// Search in-memory actions independently of the visible page.
#[allow(
  clippy::single_call_fn,
  reason = "The synchronous search borrows the query while its Tauri caller owns the request."
)]
fn search(handle: u64, query: &str, types: &[String], errors: bool, hidden: &[String]) -> Result<Vec<usize>, String> {
  let text = query.to_lowercase().replace('"', "");
  let tokens: Vec<_> = text.split_whitespace().collect();
  let show = |name: &str| types.iter().any(|kind| kind == name);
  let matches = |body: &str| {
    let lower = body.to_lowercase();
    tokens.iter().all(|term| lower.contains(term))
  };
  let history = load(handle)?;
  if tokens.is_empty() {
    return Ok(Vec::new());
  }
  Ok(
    history
      .iter()
      .enumerate()
      .filter_map(|(index, msg)| {
        let role = if msg.role == "user" { "Prompts" } else { "Replies" };
        let hit = (!errors && show(role) && matches(&msg.content))
          || msg.actions.iter().any(|action| {
            if action
              .result
              .is_some_and(|result| hidden.iter().any(|category| category == result))
            {
              return false;
            }
            if errors && action.state.as_deref() != Some("Error") {
              return false;
            }
            let category = match action.kind.as_str() {
              "subagent" => "Subagents",
              "reasoning" => "Thinking",
              "say" => "Replies",
              _ => "Tool calls",
            };
            show(category)
              && (matches(action.raw_tool_name.as_deref().unwrap_or(&action.kind))
                || action.input.as_ref().is_some_and(|payload| matches(&payload.to_string())))
              || (if category == "Tool calls" {
                show("Tool results")
              } else {
                show(category)
              }) && action.output.as_ref().is_some_and(|payload| matches(&payload.to_string()))
          });
        hit.then_some(index)
      })
      .collect(),
  )
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
  use tauri::async_runtime::block_on;

  use super::*;
  use crate::backend::sessions::types::Action;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  use crate::backend::test_support::in_test_home;
  use crate::backend::test_support::write_unified;

  #[test]
  fn terminal_links_follow_sessions_across_messages_and_ignore_output_lookalikes() -> TestResult {
    let call = |name: &str, input, output| Action {
      kind: name.into(),
      input: Some(input),
      output: Some(output),
      ..Action::default()
    };
    let mut history = [
      HistoryMsg::default().project(vec![
        call("exec_command", json!({}), json!("Process running with session ID 77\nOutput:\nhi")),
        call("exec_command", json!({}), json!({"session_id":81})),
        call(
          "exec_command",
          json!({}),
          json!("Process exited with code 0\nOutput:\nProcess running with session ID 5"),
        ),
      ]),
      HistoryMsg::default().project(vec![
        call("write_stdin", json!({"session_id":81}), json!({"exit_code":1})),
        call(
          "write_stdin",
          json!({"session_id":77}),
          json!("Output:\nProcess exited with code 0"),
        ),
        call("write_stdin", json!({"session_id":81}), json!("closed")),
        call("write_stdin", json!({"session_id":5}), json!("unrelated")),
        call(
          "write_stdin",
          json!({"session_id":77}),
          json!("Process exited with code 0\nOutput:\nfinished"),
        ),
        call("write_stdin", json!({"session_id":77}), json!("closed")),
      ]),
    ];
    annotate(&mut history);
    let [ref roots, ref next] = history;
    let links = |msg: &HistoryMsg| msg.actions.iter().map(|action| action.terminal).collect::<Vec<_>>();
    let left = Some(Terminal {
      id:      77,
      message: 0,
      action:  0,
    });
    let right = Some(Terminal {
      id:      81,
      message: 0,
      action:  1,
    });
    equal(links(roots), [left, right, None])?;
    equal(links(next), [right, left, None, None, left, None])
  }
  #[test]
  fn find_respects_the_selected_speaker_action_and_result_state() -> TestResult {
    in_test_home(|_| {
      let roots = paths::resolve();
      let directory = roots.cli_v3_sessions_dir.join("workspace/sess_find");
      write_unified(&directory, &json!({"id":"sess_find","workspacePaths":["/example"]}), &[
        json!({"type":"user","content":"first request"}),
        json!({"type":"assistant","executionId":"one","content":"first reply"}),
        json!({"type":"tool_call","executionId":"one","toolCallId":"fail","toolName":"shell","args":{"command":"cargo check"}}),
        json!({"type":"tool_result","toolCallId":"fail","success":false,"content":"build failed"}),
        json!({"type":"sub_agent_start","parentExecutionId":"one","subSessionId":"child","subAgentName":"Reviewer"}),
        json!({"type":"sub_agent_complete","subSessionId":"child","response":"looks good"}),
        json!({"type":"tool_call","executionId":"one","toolName":"pending","toolCallId":"unfinished"}),
      ])?;
      let key = "unified:L2V4YW1wbGU";
      let mut detail = live::detail(&roots, &catalog::get(&roots), key, "sess_find")?;
      let reply = detail.history.get_mut(1).ok_or("Missing assistant reply")?;
      for (kind, output) in [("reasoning", "consider options"), ("say", "finished reviewing")] {
        reply.actions.push(Action {
          kind: kind.into(),
          output: Some(json!(output)),
          ..Action::default()
        });
      }
      let handle = outline(detail, key, None).handle;
      equal(
        search(handle, "build", &["Tool results".into()], true, &["other_error".into()])?,
        Vec::<usize>::new(),
      )?;
      let page = block_on(message_page(handle, vec![1]))?;
      let message = page.first().ok_or("Missing reply page")?;
      equal(message.get("outputs"), Some(&json!([0])))?;
      equal(message.pointer("/entry/actions/1/output/response"), Some(&json!("looks good")))?;
      equal(message.pointer("/entry/actions/3/output"), Some(&json!("consider options")))?;
      equal(message.pointer("/entry/actions/4/output"), Some(&json!("finished reviewing")))?;
      for (category, query, errors, expected) in [
        ("Prompts", "first", false, Some(0)),
        ("Replies", "first", false, Some(1)),
        ("Replies", "first", true, None),
        ("Replies", "finished", false, Some(1)),
        ("Thinking", "consider", false, Some(1)),
        ("Subagents", "Reviewer", false, Some(1)),
        ("Subagents", "looks good", true, None),
        ("Tool calls", "reviewer", false, None),
        ("Tool calls", "shell", true, Some(1)),
        ("Tool calls", "CHECK cargo", false, Some(1)),
        ("Tool calls", "build", false, None),
        ("Tool results", "cargo", false, None),
        ("Tool results", "failed", true, Some(1)),
        ("Tool calls", "pending", true, None),
        ("Tool calls", "absent", false, None),
        ("Replies", " \"\" ", false, None),
      ] {
        let found = search(handle, query, &[category.to_owned()], errors, &[])?;
        equal((category, query, found.as_slice()), (category, query, expected.as_slice()))?;
      }
      Ok(())
    })
  }

  #[test]
  fn pages_defer_results_and_keep_message_ids_after_appends() -> TestResult {
    in_test_home(|_| {
      let roots = paths::resolve();
      let directory = roots.cli_v3_sessions_dir.join("workspace/sess_reader");
      let header = json!({"id":"sess_reader","workspacePaths":["/example"]});
      let mut records = vec![
        json!({"type":"user","content":"start"}),
        json!({"type":"assistant","executionId":"one","content":"keep this"}),
        json!({"type":"tool_call","executionId":"one","toolName":"read","toolCallId":"read1"}),
        json!({"type":"tool_result","toolCallId":"read1","success":true,"content":"large response"}),
      ];
      write_unified(&directory, &header, &records)?;
      let open = |previous| block_on(conversation("unified:L2V4YW1wbGU".into(), "sess_reader".into(), previous));
      let first = open(None)?;
      equal((first.prefix, first.entries.len(), first.meta.history.len()), (0, 2, 0))?;
      equal(
        first.entries.get(1).and_then(|entry| entry.get("hasText")),
        Some(&Value::Bool(true)),
      )?;
      let page = block_on(message_page(first.handle, vec![1]))?;
      let reply = page.first().ok_or("Missing reply")?;
      equal(reply.get("outputs"), Some(&json!([0])))?;
      equal(reply.pointer("/entry/blocks/1/output"), None)?;
      equal(reply.pointer("/entry/blocks/0/text"), Some(&json!("keep this")))?;
      equal(block_on(tool_output(first.handle, 1, 0))?, json!("large response"))?;
      for (kind, expected) in [("Replies", vec![]), ("Tool results", vec![1])] {
        equal(
          block_on(find_messages(first.handle, "response".into(), vec![kind.into()], false, None))?,
          expected,
        )?;
      }
      records.push(json!({"type":"user","content":"next"}));
      write_unified(&directory, &header, &records)?;
      let next = open(Some(first.handle))?;
      equal((next.prefix, next.entries.len()), (2, 1))?;
      let reopened = open(None)?;
      equal((reopened.prefix, reopened.entries.len()), (0, 3))?;
      let detail = live::detail(&roots, &catalog::get(&roots), "unified:L2V4YW1wbGU", "sess_reader")?;
      let unrelated = outline(detail, "another workspace", Some(next.handle));
      equal((unrelated.prefix, unrelated.entries.len()), (0, 3))?;
      equal(load(first.handle).is_err(), true)?;
      equal(block_on(message_page(next.handle, vec![10])).is_err(), true)
    })
  }
}

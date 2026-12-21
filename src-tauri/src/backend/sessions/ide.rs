//! Read legacy IDE sessions and fetch the execution records referenced by each transcript.

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::fs;
use std::fs::Metadata;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::LazyLock;

use parking_lot::Mutex;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde::de::IgnoredAny;
use serde_json::Value;

use super::entries;
use super::insights::Facts;
use super::insights::Sample;
use super::insights::credit;
use super::insights::timestamp;
use super::modified_ms;
use super::paths::Paths;
use super::retain_command;
use super::text_field;
use super::types::Action;
use super::types::HistoryMsg;
use super::types::SessionDetail;
use super::types::SessionSummary;
use super::types::Source;
use super::types::Workspace;
use super::util::is_safe_path_component;
use super::util::sha256_hex_prefix;
use super::util::try_decode;
use crate::backend::parallel;

/// Apply the same minimum size to direct lookups, fallback scans, and cached summaries.
pub(super) fn execution_metadata(path: &Path) -> Option<Metadata> {
  let metadata = fs::metadata(path).ok()?;
  (metadata.is_file() && metadata.len() >= 100).then_some(metadata)
}

/// Read either the lookup header or the full execution from an eligible file.
fn execution_record<T: DeserializeOwned>(path: &Path) -> Option<T> {
  execution_metadata(path).and_then(|_| serde_json::from_slice(&fs::read(path).ok()?).ok())
}

/// Verify the id even when the file has the expected hashed name.
fn read_execution(path: &Path, id: &str, compact: bool) -> Option<Value> {
  let mut record: Value = execution_record(path)?;
  if text_field(&record, "executionId") != Some(id) || record.get("actions").is_none() {
    return None;
  }
  if compact && let Some(actions) = record.get_mut("actions").and_then(Value::as_array_mut) {
    for action in actions {
      retain_command(action.get_mut("input"));
      if text_field(action, "actionState") == Some("Success")
        && let Some(output) = action.get_mut("output")
      {
        *output = Value::Null;
      }
    }
  }

  Some(record)
}

/// Skip the action contents while building the filename index.
#[derive(Deserialize)]
struct ExecIdOnly {
  /// Lookup key from the execution header.
  #[serde(rename = "executionId")]
  execution_id: String,
  /// Require the action field to distinguish execution files from other JSON.
  #[serde(rename = "actions")]
  _actions:     IgnoredAny,
}

/// File locations for records that do not use the expected hashed name.
#[derive(Default)]
struct ExecIdIndex {
  /// Directory modification times at the last scan.
  subdirs: Vec<(PathBuf, i64)>,
  /// File path for each execution id.
  ids:     HashMap<String, PathBuf>,
}

/// A fallback scan only holds the lock for its own workspace.
type WorkspaceIndexes = HashMap<PathBuf, Arc<Mutex<ExecIdIndex>>>;
/// Cache only ids and paths so tool outputs can be released with the session.
static EXEC_ID_INDEX: LazyLock<Mutex<WorkspaceIndexes>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Walk the workspace's execution subdirectories without following any deeper directories.
pub(super) fn execution_files(directory: &Path) -> impl Iterator<Item = PathBuf> {
  fs::read_dir(directory)
    .into_iter()
    .flatten()
    .flatten()
    .map(|entry| entry.path())
    .filter(|path| path.is_dir())
    .filter_map(|subdir| fs::read_dir(subdir).ok())
    .flatten()
    .flatten()
    .map(|file| file.path())
}

/// Resolve files by hash first, then use the workspace index for any remaining ids.
#[allow(
  clippy::single_call_fn,
  reason = "Execution lookup owns the hash lookup and fallback cache for the IDE reader."
)]
fn load_executions(paths: &Paths, workspace: &str, ids: &BTreeSet<&str>, compact: bool) -> HashMap<String, Value> {
  let mut loaded = HashMap::new();
  if ids.is_empty() {
    return loaded;
  }
  let root = paths.global_storage.join(sha256_hex_prefix(workspace, 32));
  let mut subdirs: Vec<_> = fs::read_dir(&root)
    .into_iter()
    .flatten()
    .flatten()
    .filter_map(|entry| {
      let metadata = fs::metadata(entry.path()).ok()?;
      metadata.is_dir().then(|| (entry.path(), modified_ms(&metadata)))
    })
    .collect();
  subdirs.sort();
  let mut missing = Vec::new();
  let keys: Vec<_> = ids.iter().copied().collect();
  let records = parallel::map(&keys, |id| {
    let name = sha256_hex_prefix(id, 32);
    subdirs
      .iter()
      .find_map(|entry| read_execution(&entry.0.join(&name), id, compact))
  });
  for (id, result) in keys.into_iter().zip(records) {
    if let Some(record) = result {
      loaded.extend([(id.to_owned(), record)]);
    } else {
      missing.push(id);
    }
  }
  if missing.is_empty() {
    return loaded;
  }
  let cache = Arc::clone(EXEC_ID_INDEX.lock().entry(root.clone()).or_default());
  let mut index = cache.lock();
  if index.subdirs != subdirs {
    let files = execution_files(&root)
      .filter_map(|path| {
        let header: ExecIdOnly = execution_record(&path)?;
        Some((header.execution_id, path))
      })
      .collect();
    *index = ExecIdIndex {
      subdirs,
      ids: files,
    };
  }
  let found: Vec<_> = missing
    .into_iter()
    .filter_map(|id| index.ids.get(id).map(|path| (id, path.clone())))
    .collect();
  drop(index);
  loaded.extend(
    parallel::map(&found, |entry| {
      read_execution(&entry.1, entry.0, compact).map(|record| (entry.0.to_owned(), record))
    })
    .into_iter()
    .flatten(),
  );
  loaded
}

/// Exclude internal events from both the transcript and the dashboard counts.
pub(super) fn visible_action(kind: &str) -> bool {
  !matches!(kind, "intentClassification" | "model")
}

/// Read the available session headers and resolve the encoded workspace name.
#[allow(
  clippy::single_call_fn,
  reason = "The catalog delegates the IDE sessions.json schema to the IDE reader."
)]
pub(super) fn read_workspace(directory: &Path) -> Option<Workspace> {
  let headers: Vec<Value> = serde_json::from_slice(&fs::read(directory.join("sessions.json")).ok()?).ok()?;
  if headers.is_empty() {
    return None;
  }
  let encoded = directory.file_name()?.to_string_lossy().into_owned();
  // Some workspace ids have a trailing suffix outside the encoded path.
  let path = try_decode(&encoded)
    .or_else(|| try_decode(encoded.strip_suffix(encoded.chars().next_back()?)?))
    .unwrap_or_else(|| encoded.clone());
  let sessions: Vec<_> = headers
    .iter()
    .map(|header| SessionSummary {
      id:          text_field(header, "sessionId").unwrap_or_default().to_owned(),
      title:       text_field(header, "title").unwrap_or_default().to_owned(),
      date:        text_field(header, "dateCreated")
        .and_then(|stamp| stamp.parse().ok())
        .or_else(|| header.get("dateCreated").and_then(Value::as_i64))
        .unwrap_or_default(),
      source:      Source::Ide,
      workflow_id: None,
    })
    .collect();
  Some(Workspace {
    id: format!("ide:{encoded}"),
    source: Source::Ide,
    name: path
      .rsplit('/')
      .find(|segment| !segment.is_empty())
      .unwrap_or(&encoded)
      .to_owned(),
    path,
    session_count: sessions.len(),
    sessions,
    workflows: Vec::new(),
  })
}

/// Validate both ids before joining a session path supplied over IPC.
pub(super) fn read_ide_session_file(paths: &Paths, workspace: &str, id: &str) -> Result<Value, String> {
  if !is_safe_path_component(workspace) {
    return Err(format!("invalid workspace id: {workspace}"));
  }
  if !is_safe_path_component(id) {
    return Err(format!("invalid session id: {id}"));
  }
  let file = paths.sessions_dir.join(workspace).join(format!("{id}.json"));
  let bytes = fs::read(file).map_err(|error| error.to_string())?;
  serde_json::from_slice(&bytes).map_err(|error| error.to_string())
}

/// Prefer an explicit model selection over the workspace default.
pub(super) fn session_model(record: &Value) -> Option<&str> {
  text_field(record, "selectedModel").or_else(|| text_field(record, "defaultModelTitle"))
}

/// Extract text and speaker without loading any tool payloads.
fn history_entry_text(entry: &Value, compact: bool) -> (String, String) {
  let message = entry.get("message").unwrap_or(&Value::Null);
  let role = text_field(message, "role").unwrap_or("unknown").to_owned();
  if compact {
    return (role, String::new());
  }
  let content = text_field(message, "content").map_or_else(
    || {
      entries(message, "content")
        .iter()
        .filter(|part| text_field(part, "type") == Some("text"))
        .filter_map(|part| text_field(part, "text"))
        .collect::<Vec<_>>()
        .join("\n")
    },
    str::to_owned,
  );
  (role, content)
}

/// Model and searchable speaker/text pairs from a single IDE session file.
pub(in crate::backend) type SessionText = (String, Vec<(String, String, Option<i64>)>);

/// Read only the session file for indexing, even when large execution logs exist.
#[allow(
  clippy::single_call_fn,
  reason = "The search index reads text without fetching tool inputs or outputs."
)]
pub(in crate::backend) fn get_ide_session_text(paths: &Paths, workspace: &str, id: &str) -> Result<SessionText, String> {
  let record = read_ide_session_file(paths, workspace, id)?;
  Ok((
    session_model(&record).unwrap_or_default().to_owned(),
    entries(&record, "history")
      .iter()
      .map(|entry| {
        let (role, body) = history_entry_text(entry, false);
        (role, body, timestamp(entry))
      })
      .collect(),
  ))
}

/// Measure agent work through the last emitted action, excluding later background activity.
pub(super) fn active_ms(start: i64, emissions: impl Iterator<Item = i64>) -> i64 {
  emissions.fold(start, i64::max).saturating_sub(start)
}

/// Load the transcript, adding tool calls after each message's text.
pub(in crate::backend) fn get_ide_session(paths: &Paths, workspace: &str, id: &str) -> Result<SessionDetail, String> {
  read_session(paths, workspace, id, false)
}

/// Retain the same turn order for live measurements while omitting display text and successful
/// results.
pub(super) fn read_session(paths: &Paths, workspace: &str, id: &str, compact: bool) -> Result<SessionDetail, String> {
  let record = read_ide_session_file(paths, workspace, id)?;
  let workspace_path = text_field(&record, "workspaceDirectory").unwrap_or_default();
  let transcript = entries(&record, "history");
  let ids = transcript.iter().filter_map(|entry| text_field(entry, "executionId")).collect();
  let executions = load_executions(paths, workspace_path, &ids, compact);
  let mut history = Vec::new();
  let mut facts = Facts::header(&record, timestamp(&record).unwrap_or_default());
  let mut charged = BTreeSet::new();
  for entry in transcript {
    let (role, content) = history_entry_text(entry, compact);
    let execution = text_field(entry, "executionId");
    let mut message = HistoryMsg {
      at: timestamp(entry),
      role,
      execution_id: execution.map(str::to_owned),
      ..Default::default()
    };
    message.push_text(&content);
    if let Some(details) = execution.filter(|key| charged.insert(*key)).and_then(|key| executions.get(key)) {
      message.at = message.at.or_else(|| timestamp(details));
      let mut sample = Sample {
        at: message.at,
        turns: 1,
        message: Some(history.len()),
        model: details.pointer("/input/model").and_then(Value::as_str).map(str::to_owned),
        ..Sample::default()
      };
      sample.meter(details, entries(details, "usageSummary"));
      if let Some(start) = message.at {
        sample.duration_ms = Some(active_ms(
          start,
          entries(details, "actions")
            .iter()
            .filter_map(|event| event.get("emittedAt")?.as_i64()),
        ));
      }
      facts.samples.push(sample);
      message.cost = entries(details, "usageSummary").iter().filter_map(credit).sum();
      message.extend_actions(entries(details, "actions").iter().filter_map(|event| {
        let kind = text_field(event, "actionType").filter(|name| visible_action(name))?;
        Some(Action {
          at: timestamp(event),
          duration_ms: event.get("durationMs").and_then(Value::as_i64),
          kind: kind.to_owned(),
          state: text_field(event, "actionState").map(str::to_owned),
          input: event.get("input").cloned(),
          output: event.get("output").cloned(),
          ..Default::default()
        })
      }));
    }
    history.push(message);
  }
  // Each id contributes once even when several messages reference the same execution.
  let duration = executions
    .values()
    .filter_map(|execution| {
      let start = execution.get("startTime")?.as_i64()?;
      Some(active_ms(
        start,
        entries(execution, "actions")
          .iter()
          .filter_map(|event| event.get("emittedAt")?.as_i64()),
      ))
    })
    .fold(0, i64::saturating_add);
  facts.finish(&history);
  Ok(SessionDetail {
    source: Source::Ide,
    session_id: text_field(&record, "sessionId").unwrap_or_default().to_owned(),
    title: text_field(&record, "title").unwrap_or_default().to_owned(),
    model: session_model(&record).unwrap_or_default().to_owned(),
    autonomy_mode: facts.mode(),
    facts,
    session_type: text_field(&record, "sessionType").unwrap_or_default().to_owned(),
    context_usage: record.get("contextUsagePercentage").and_then(Value::as_f64).unwrap_or_default(),
    workspace_path: workspace_path.to_owned(),
    message_count: history.len(),
    total_cost: history.iter().map(|turn| turn.cost).sum(),
    duration_ms: Some(duration),
    cli_version: None,
    history,
  })
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;
  use crate::backend::sessions::catalog;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  use crate::backend::test_support::session_paths;
  use crate::backend::test_support::write_ide;

  /// Directory recorded in the session header.
  const WS_PATH: &str = "/tmp/project";
  /// Fixture directory for the encoded workspace.
  const WS_DIR_NAME: &str = "ws";

  /// Write a prompt and one assistant turn per execution id.
  fn write_session(paths: &Paths, ids: &[&str]) -> TestResult {
    let mut history = vec![json!({"message":{"role":"user","content":"hello there"}})];
    for id in ids {
      history.push(json!({"message":{"role":"assistant","content":[
        {"type":"text","text":format!("reply {id}")},{"type":"toolResult","text":"private"}
      ]},"executionId":id}));
    }
    let session = json!({"sessionId":"s1","title":"Test","selectedModel":"claude","workspaceDirectory":WS_PATH,"history":history});
    write_ide(paths, WS_DIR_NAME, 1000, &session)
  }

  #[test]
  fn execution_lookup_requires_a_complete_file_with_the_requested_id_and_actions() -> TestResult {
    let paths = session_paths();
    let directory = paths.global_storage.join(sha256_hex_prefix(WS_PATH, 32)).join("agent");
    fs::create_dir_all(&directory)?;
    equal(execution_metadata(&directory).is_none(), true)?;
    let file = directory.join("execution");
    let record = json!({"executionId":"correct","actions":[]});
    let raw = record.to_string();
    fs::write(&file, format!("{raw:<99}"))?;
    equal(read_execution(&file, "correct", false), None)?;
    fs::write(&file, format!("{raw:<100}"))?;
    equal(read_execution(&file, "wrong", false), None)?;
    equal(read_execution(&file, "correct", false).as_ref(), Some(&record))?;
    let loaded = load_executions(&paths, WS_PATH, &BTreeSet::from(["correct"]), false);
    equal(loaded.get("correct"), Some(&record))?;
    let missing = json!({"executionId":"correct"}).to_string();
    fs::write(&file, format!("{missing:<101}"))?;
    equal(read_execution(&file, "correct", false), None)
  }

  #[test]
  fn compact_executions_keep_commands_and_failed_output_only() -> TestResult {
    let paths = session_paths();
    fs::create_dir_all(&paths.global_storage)?;
    let file = paths.global_storage.join("execution");
    let record = json!({"executionId":"run","actions":[
      {"actionState":"Success","input":{"command":"ls","path":"private"},"output":"file list"},
      {"actionState":"Error","input":{"cmd":"cat","path":"missing"},"output":"no file"}
    ]});
    fs::write(&file, serde_json::to_vec(&record)?)?;
    let compact = read_execution(&file, "run", true).ok_or("Missing compact execution")?;
    equal(
      compact.get("actions"),
      Some(&json!([
        {"actionState":"Success","input":{"command":"ls"},"output":null},
        {"actionState":"Error","input":{"cmd":"cat"},"output":"no file"}
      ])),
    )?;
    equal(read_execution(&file, "run", false), Some(record))
  }

  #[test]
  fn sidebar_uses_the_last_nonempty_path_segment_and_header_timestamp() -> TestResult {
    let paths = session_paths();
    write_ide(&paths, "L3Byb2ov", 1234, &json!({"sessionId":"s1","title":"Test"}))?;
    fs::write(paths.sessions_dir.join("file"), "unrelated")?;
    let workspaces = catalog::workspaces(&paths);
    let [ref project] = *workspaces.as_slice() else {
      return Err("expected one IDE workspace".into());
    };
    equal(project.id.as_str(), "ide:L3Byb2ov")?;
    equal(project.path.as_str(), "/proj/")?;
    equal(project.name.as_str(), "proj")?;
    equal(project.sessions.first().map(|header| header.date), Some(1234))
  }

  /// Store the execution under either its expected hash or a fallback name.
  fn write_execution(paths: &Paths, name: &str, id: &str, cost: f64) -> TestResult {
    let directory = paths.global_storage.join(sha256_hex_prefix(WS_PATH, 32)).join("agent");
    fs::create_dir_all(&directory)?;
    let execution = json!({"executionId":id,"startTime":1000,"input":{"model":"model-a"},"usageSummary":[{"usage":cost}],
      "actions":[{"actionType":"readFiles","actionState":"Success","timestamp":1200,"durationMs":255,"emittedAt":1500,
        "input":{"path":"src/main.rs"},"output":{"padding":"x".repeat(100)}}]});
    fs::write(directory.join(name), execution.to_string())?;
    Ok(())
  }

  #[test]
  fn a_shared_execution_charges_only_the_first_message_that_references_it() -> TestResult {
    let paths = session_paths();
    write_ide(
      &paths,
      WS_DIR_NAME,
      500,
      &json!({
        "sessionId":"shared","workspaceDirectory":WS_PATH,"history":[
          {"timestamp":700,"message":{"role":"user","content":"inspect"}},
          {"timestamp":800,"message":{"role":"assistant","content":"starting"}},
          {"executionId":"work","message":{"role":"assistant","content":"reading"}},
          {"executionId":"work","timestamp":1600,"message":{"role":"assistant","content":"done"}}
        ]
      }),
    )?;
    write_execution(&paths, &sha256_hex_prefix("work", 32), "work", 1.25)?;
    let detail = get_ide_session(&paths, WS_DIR_NAME, "shared")?;
    let compact = read_session(&paths, WS_DIR_NAME, "shared", true)?;
    equal(serde_json::to_value(&compact.facts)?, serde_json::to_value(&detail.facts)?)?;
    equal(compact.history.iter().all(|msg| msg.content.is_empty()), true)?;
    equal(detail.history.iter().map(|msg| msg.at).collect::<Vec<_>>(), [
      Some(700),
      Some(800),
      Some(1000),
      Some(1600),
    ])?;
    let mut turns = detail.facts.samples.iter().filter(|sample| sample.credits.is_some());
    let turn = turns.next().ok_or("missing execution charge")?;
    equal(turns.next().is_none(), true)?;
    equal((turn.message, turn.turns, turn.model.as_deref()), (Some(2), 1, Some("model-a")))?;
    equal((turn.at, turn.duration_ms, turn.credits), (Some(1000), Some(500), Some(1.25)))?;
    let call = detail
      .history
      .get(2)
      .and_then(|msg| msg.actions.first())
      .ok_or("missing read action")?;
    equal((call.at, call.duration_ms), (Some(1200), Some(255)))?;
    equal(detail.total_cost, 1.25)
  }

  #[test]
  fn loads_executions_by_hashed_file_name() -> TestResult {
    let paths = session_paths();
    write_session(&paths, &["e1", "e2"])?;
    for (id, cost) in [("e1", 1.5), ("e2", 2.0), ("other", 9.0)] {
      write_execution(&paths, &sha256_hex_prefix(id, 32), id, cost)?;
    }
    let detail = get_ide_session(&paths, WS_DIR_NAME, "s1")?;
    equal(detail.history.len(), 3)?;
    equal(detail.total_cost, 3.5)?;
    let reply = detail.history.get(1).ok_or("missing assistant turn")?;
    equal(reply.execution_id.as_deref(), Some("e1"))?;
    equal(reply.content.as_str(), "reply e1")?;
    equal(reply.actions.len(), 1)?;
    let action = reply.actions.first().ok_or("missing read action")?;
    equal(action.kind.as_str(), "readFiles")?;
    equal(action.state.as_deref(), Some("Success"))?;
    equal(action.input.as_ref(), Some(&json!({"path":"src/main.rs"})))?;
    equal(action.output.as_ref(), Some(&json!({"padding":"x".repeat(100)})))?;
    equal(detail.duration_ms, Some(1000))
  }

  #[test]
  fn falls_back_to_id_scan_when_file_name_does_not_match() -> TestResult {
    let paths = session_paths();
    write_session(&paths, &["e1", "missing"])?;
    write_execution(&paths, "not-the-hashed-name", "e1", 1.25)?;
    let detail = get_ide_session(&paths, WS_DIR_NAME, "s1")?;
    equal(detail.total_cost, 1.25)?;
    equal(detail.history.get(1).map(|turn| turn.actions.len()), Some(1))?;
    equal(detail.history.get(2).map(|turn| turn.actions.len()), Some(0))
  }

  #[test]
  fn session_text_matches_full_loader_without_executions() -> TestResult {
    let paths = session_paths();
    write_session(&paths, &["e1"])?;
    write_execution(&paths, &sha256_hex_prefix("e1", 32), "e1", 1.0)?;
    let (model, messages) = get_ide_session_text(&paths, WS_DIR_NAME, "s1")?;
    let detail = get_ide_session(&paths, WS_DIR_NAME, "s1")?;
    equal(model, detail.model)?;
    equal(
      messages,
      detail
        .history
        .into_iter()
        .map(|turn| (turn.role, turn.content, None))
        .collect::<Vec<_>>(),
    )
  }

  #[test]
  fn session_text_rejects_traversal() -> TestResult {
    let paths = session_paths();
    equal(
      get_ide_session_text(&paths, "..", "s1").err().as_deref(),
      Some("invalid workspace id: .."),
    )?;
    equal(
      get_ide_session_text(&paths, WS_DIR_NAME, "../s1").err().as_deref(),
      Some("invalid session id: ../s1"),
    )
  }
}

//! Read legacy CLI and unified sessions and group them by working directory.

pub(in crate::backend) mod trace;

use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::OnceLock;

use chrono::DateTime;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use super::accrue;
use super::catalog;
use super::count;
use super::entries;
use super::insights::Facts;
use super::insights::credit;
use super::paths::Paths;
use super::text_field;
use super::types::HistoryMsg;
use super::types::SessionDetail;
use super::types::Source;
use super::util::is_safe_path_component;
use crate::backend::search::indexer::replay;

/// Usage is independent of the sidebar header and can be reconstructed from a trace.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub(in crate::backend) struct Usage {
  /// Percentage recorded in the last context update.
  pub context_percent: f64,
  /// Credits in event order.
  pub total_cost:      f64,
  /// Number of user turns.
  pub turn_count:      u64,
}

impl Usage {
  /// Fold usage into the same accumulator for full scans and incremental reads.
  pub(in crate::backend) fn record(&mut self, payload: &Value) {
    match text_field(payload, "type") {
      Some("turn_start") => self.turn_count = self.turn_count.saturating_add(1),
      Some("usage_summary") => accrue(&mut self.total_cost, trace::credits(payload)),
      Some("session_metadata") if text_field(payload, "key") == Some("contextUsage") => {
        self.context_percent = payload
          .pointer("/value/usagePercentage")
          .and_then(Value::as_f64)
          .unwrap_or(self.context_percent);
      }
      _ => {}
    }
  }
}

/// Metadata shared by the dashboard, indexer, and transcript readers.
#[derive(Debug, Clone, Default)]
pub(in crate::backend) struct CliSessionMeta {
  /// Header measurements for the desktop timeline.
  pub(in crate::backend) facts:      Facts,
  /// Id shared by the metadata and trace.
  pub(in crate::backend) session_id: String,
  /// Title from the session file.
  pub(in crate::backend) title:      String,
  /// First workspace path for unified sessions.
  pub(in crate::backend) cwd:        String,
  /// Creation time in Unix milliseconds.
  pub(super) created_at:             i64,
  /// Last activity in Unix milliseconds.
  pub(in crate::backend) updated_at: i64,
  /// Selected model or automatic selection.
  pub(in crate::backend) model:      String,
  /// CLI agent or unified supervision mode.
  pub(super) agent_name:             String,
  /// Populated from legacy metadata or lazily from the unified trace.
  pub(in crate::backend) usage:      OnceLock<Usage>,
  /// File format version.
  pub(in crate::backend) version:    u8,
  /// Directory containing the unified metadata and trace.
  pub(in crate::backend) v3_dir:     Option<PathBuf>,
  /// Step that owns this session, if any.
  pub(super) workflow:               Option<WorkflowStepRef>,
}

/// Link from a unified session to its workflow step.
#[derive(Debug, Clone)]
pub(super) struct WorkflowStepRef {
  /// Run id from the session metadata.
  pub workflow_id:      String,
  /// Name used when the workflow definition is missing.
  pub workflow_name:    String,
  /// Id of the step that created this session.
  pub node_id:          String,
  /// Session that launched the workflow.
  pub owner_session_id: Option<String>,
}

/// Read the workflow link even when the parent id uses the legacy key.
#[allow(
  clippy::single_call_fn,
  reason = "Workflow links have their own optional schema and parent id fallback."
)]
pub(super) fn parse_workflow_step_ref(record: &Value) -> Option<WorkflowStepRef> {
  let kiro = record.pointer("/_meta/kiro")?;
  let workflow = kiro.get("workflow")?;
  Some(WorkflowStepRef {
    workflow_id:      text_field(workflow, "workflowId").filter(|id| !id.is_empty())?.to_owned(),
    workflow_name:    text_field(workflow, "workflowName").unwrap_or_default().to_owned(),
    node_id:          text_field(workflow, "nodeId").unwrap_or_default().to_owned(),
    owner_session_id: kiro
      .pointer("/serverSession/ownerSessionId")
      .and_then(Value::as_str)
      .or_else(|| text_field(record, "rootConversationId"))
      .map(str::to_owned),
  })
}

/// Use zero for timestamps Kiro omitted or could not parse.
pub(super) fn parse_iso_ms(timestamp: &str) -> i64 {
  DateTime::parse_from_rfc3339(timestamp).map_or(0, |parsed| parsed.timestamp_millis())
}

impl CliSessionMeta {
  /// Read v2 metadata once and retain the per-turn charges for transcript assembly.
  pub(super) fn legacy(file: &Path) -> Option<(Self, Vec<f64>)> {
    let record: Value = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    let turns: &[Value] = record
      .pointer("/session_state/conversation_metadata/user_turn_metadatas")
      .and_then(Value::as_array)
      .map_or(&[], Vec::as_slice);
    let usage = |turn: &Value| entries(turn, "metering_usage").iter().filter_map(credit).sum::<f64>();
    let charges: Vec<_> = turns.iter().map(usage).collect();
    let created_at = text_field(&record, "created_at").map_or(0, parse_iso_ms);
    let context_usage = record
      .pointer("/session_state/rts_model_state/context_usage_percentage")
      .and_then(Value::as_f64)
      .or_else(|| {
        turns
          .iter()
          .rev()
          .find_map(|turn| turn.get("context_usage_percentage")?.as_f64())
      })
      .unwrap_or_default();
    let metadata = Self {
      facts: Facts::header(&record, created_at),
      session_id: text_field(&record, "session_id").unwrap_or_default().to_owned(),
      title: text_field(&record, "title").unwrap_or_default().to_owned(),
      cwd: text_field(&record, "cwd").unwrap_or_default().to_owned(),
      created_at,
      updated_at: text_field(&record, "updated_at").map_or(created_at, parse_iso_ms),
      model: record
        .pointer("/session_state/rts_model_state/model_info/model_id")
        .and_then(Value::as_str)
        .unwrap_or("auto")
        .to_owned(),
      agent_name: record
        .pointer("/session_state/agent_name")
        .and_then(Value::as_str)
        .unwrap_or("kiro_default")
        .to_owned(),
      usage: OnceLock::from(Usage {
        context_percent: context_usage,
        total_cost:      charges.iter().sum(),
        turn_count:      count(turns.len()),
      }),
      version: 2,
      v3_dir: None,
      workflow: None,
    };
    Some((metadata, charges))
  }

  /// Discover a unified header independently of the trace.
  #[allow(
    clippy::single_call_fn,
    reason = "The catalog delegates the v3 header and workflow link schema to the unified reader."
  )]
  pub(super) fn unified(directory: &Path) -> Option<Self> {
    let record: Value = serde_json::from_slice(&fs::read(directory.join("session.json")).ok()?).ok()?;
    let created_at = text_field(&record, "createdAt").map_or(0, parse_iso_ms);
    let agent = if record.get("autopilot").and_then(Value::as_bool) == Some(true) {
      "Autopilot"
    } else {
      text_field(&record, "agentMode").unwrap_or("Supervised")
    };
    let metadata = Self {
      facts: Facts::header(&record, created_at),
      session_id: text_field(&record, "id")?.to_owned(),
      title: text_field(&record, "title").unwrap_or_default().to_owned(),
      cwd: record
        .pointer("/workspacePaths/0")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned(),
      created_at,
      updated_at: text_field(&record, "lastModifiedAt").map_or(created_at, parse_iso_ms),
      model: text_field(&record, "modelId").unwrap_or("auto").to_owned(),
      agent_name: agent.to_owned(),
      version: 3,
      v3_dir: Some(directory.to_owned()),
      workflow: parse_workflow_step_ref(&record),
      usage: OnceLock::new(),
    };
    Some(metadata)
  }

  /// Workflows need usage only when a step has no recorded credit total.
  pub(in crate::backend) fn usage(&self) -> Usage {
    *self.usage.get_or_init(|| {
      let Some(dir) = self.v3_dir.as_ref() else { return Usage::default() };
      let mut usage = Usage::default();
      let mut invalid = 0;
      for event in trace::read_events(&dir.join("messages.jsonl"), &mut invalid) {
        usage.record(event.get("payload").unwrap_or(&Value::Null));
      }
      usage
    })
  }

  /// Use the creation time when Kiro omitted the last update.
  pub(in crate::backend) const fn activity(&self) -> i64 {
    if self.updated_at == 0 {
      self.created_at
    } else {
      self.updated_at
    }
  }

  /// Join the session header with the parsed messages.
  fn detail(mut self, history: Vec<HistoryMsg>, usage: &Usage) -> SessionDetail {
    self.facts.finish(&history);
    let source = Source::for_cli_version(self.version);
    SessionDetail {
      source,
      session_id: self.session_id,
      title: self.title,
      model: self.model,
      autonomy_mode: self.facts.mode(),
      facts: self.facts,
      session_type: source.as_str().to_owned(),
      context_usage: usage.context_percent,
      workspace_path: self.cwd,
      message_count: history.len(),
      total_cost: usage.total_cost,
      duration_ms: Some(self.updated_at.saturating_sub(self.created_at).max(0)),
      cli_version: (source == Source::Cli).then_some(2),
      history,
    }
  }
}

/// Validate the id and resolve the transcript in the same generation as its header.
pub(in crate::backend) fn get_cli_session(paths: &Paths, snapshot: &catalog::Catalog, session_id: &str) -> Result<SessionDetail, String> {
  if !is_safe_path_component(session_id) {
    return Err(format!("invalid session id: {session_id}"));
  }
  if let Some(metadata) = snapshot.find(session_id)
    && let Some(directory) = metadata.v3_dir.as_ref()
  {
    let mut header = metadata.clone();
    let (history, usage) = trace::unified_history(&directory.join("messages.jsonl"), &mut header.facts);
    return Ok(header.detail(history, &usage));
  }
  let (mut metadata, charges) = CliSessionMeta::legacy(&paths.cli_sessions_dir.join(format!("{session_id}.json"))).ok_or("not found")?;
  let usage = metadata.usage();
  let events = trace::read_events(
    &paths.cli_sessions_dir.join(format!("{session_id}.jsonl")),
    &mut metadata.facts.unreadable,
  );
  let history = trace::legacy_history(events, charges);
  Ok(metadata.detail(history, &usage))
}

/// Retain only operation outcomes, execution links, and timing while measuring CLI activity.
#[allow(
  clippy::single_call_fn,
  reason = "The live view uses the CLI readers without constructing display text."
)]
pub(super) fn measure_cli(paths: &Paths, snapshot: &catalog::Catalog, id: &str) -> Result<SessionDetail, String> {
  let mut header = snapshot.find(id).ok_or("Missing session header")?.clone();
  let unified = header.v3_dir.is_some();
  let file = header.v3_dir.as_ref().map_or_else(
    || paths.cli_sessions_dir.join(format!("{id}.jsonl")),
    |dir| dir.join("messages.jsonl"),
  );
  if !file.is_file() {
    header.facts.unreadable = 1;
    return Ok(header.detail(Vec::new(), &Usage::default()));
  }
  replay::measure(&file, Source::for_cli_version(header.version), |records, invalid| {
    let mut timeline = super::insights::Events::new(&mut header.facts);
    let events = records
      .iter()
      .inspect(|record| {
        if unified && let Some(payload) = record.get("payload") {
          timeline.record(payload, super::insights::timestamp(record));
        }
      })
      .cloned();
    let history = if unified {
      trace::parse_v3_records(events).0
    } else {
      trace::legacy_history(events, Vec::new())
    };
    header.facts.unreadable = invalid;
    header.detail(history, &Usage::default())
  })
}

/// Load a subagent's separate transcript and account only for its own charges.
#[allow(
  clippy::single_call_fn,
  reason = "Subagent traces have their own path validation and cost calculation."
)]
pub(in crate::backend) fn get_subagent_trace(paths: &Paths, session_id: &str, sub_session_id: &str) -> Result<SessionDetail, String> {
  if !is_safe_path_component(session_id) {
    return Err(format!("invalid session id: {session_id}"));
  }
  if !is_safe_path_component(sub_session_id) {
    return Err(format!("invalid sub-session id: {sub_session_id}"));
  }
  let snapshot = catalog::get(paths);
  let metadata = snapshot
    .find(session_id)
    .ok_or_else(|| format!("session not found: {session_id}"))?;
  let directory = metadata
    .v3_dir
    .as_ref()
    .ok_or("sub-agent traces only exist for Unified (v3) sessions")?;
  let path = directory.join("sub-executions").join(format!("{sub_session_id}.jsonl"));
  if !path.exists() {
    return Err(format!("sub-agent trace not found: {}", path.display()));
  }
  let mut facts = Facts {
    agent: metadata.facts.agent.clone(),
    interaction: metadata.facts.interaction.clone(),
    permission: "Unknown".to_owned(),
    ..Facts::default()
  };
  let (history, _) = trace::unified_history(&path, &mut facts);
  facts.finish(&history);
  Ok(SessionDetail {
    source: Source::Unified,
    session_id: sub_session_id.to_owned(),
    title: format!("Sub-agent of {}", metadata.title),
    model: metadata.model.clone(),
    autonomy_mode: facts.mode(),
    facts,
    session_type: "unified".to_owned(),
    context_usage: 0.0,
    workspace_path: metadata.cwd.clone(),
    message_count: history.len(),
    total_cost: history.iter().map(|message| message.cost).sum(),
    duration_ms: None,
    cli_version: None,
    history,
  })
}

#[cfg(test)]
mod tests {

  use serde_json::json;

  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  use crate::backend::test_support::session_paths;
  use crate::backend::test_support::write_trace;
  use crate::backend::test_support::write_unified;

  #[test]
  fn legacy_credits_come_only_from_metering_even_with_embedded_usage_records() -> TestResult {
    let paths = session_paths();
    fs::create_dir_all(&paths.cli_sessions_dir)?;
    let header = json!({"session_id":"meter","session_state":{"conversation_metadata":{"user_turn_metadatas":[
      {"metering_usage":[{"unit":"credit","value":1.25},{"unit":"token","value":2345}]}
    ]}}});
    fs::write(paths.cli_sessions_dir.join("meter.json"), serde_json::to_vec(&header)?)?;
    let fake = json!({"type":"usage_summary","promptTurnSummaries":[{"unit":"credit","usage":99999}]});
    let event = json!({"kind":"Prompt","payload":fake,"data":{"content":[{"kind":"text","data":fake.to_string()}]}});
    fs::write(paths.cli_sessions_dir.join("meter.jsonl"), format!("{event}\n"))?;
    let snapshot = catalog::get(&paths);
    let detail = get_cli_session(&paths, &snapshot, "meter")?;
    let measured = measure_cli(&paths, &snapshot, "meter")?;
    equal(detail.total_cost, 1.25)?;
    equal(measured.facts.samples.iter().filter_map(|row| row.credits).collect::<Vec<_>>(), [
      1.25,
    ])
  }

  #[test]
  fn discovery_separates_legacy_files_from_unified_directories() -> TestResult {
    let paths = session_paths();
    fs::create_dir_all(&paths.cli_sessions_dir)?;
    for (file, id) in [("old.json", "old"), ("skip.jsonl", "skip")] {
      let legacy = json!({"session_id":id,"cwd":"/work/project/","title":"Legacy"});
      fs::write(paths.cli_sessions_dir.join(file), serde_json::to_vec(&legacy)?)?;
    }
    for directory in ["cli/sess_misplaced", "workspace/draft"] {
      write_unified(&paths.cli_v3_sessions_dir.join(directory), &json!({"id":"decoy"}), &[])?;
    }
    let directory = paths.cli_v3_sessions_dir.join("workspace/sess_new");
    write_unified(
      &directory,
      &json!({
        "id":"sess_new","workspacePaths":["/work/project/"],"title":"Current","modelId":"model-2",
        "createdAt":"1970-01-01T00:00:01Z","lastModifiedAt":"1970-01-01T00:00:04Z","autopilot":true
      }),
      &[
        json!({"type":"turn_start"}),
        json!({"type":"session_metadata","key":"contextUsage","value":{"usagePercentage":12.5}}),
        json!({"type":"session_metadata","key":"other","value":{"usagePercentage":99}}),
        json!({"type":"turn_start"}),
      ],
    )?;

    let snapshot = catalog::get(&paths);
    let headers = &snapshot.cli;
    equal(headers.len(), 2)?;
    let header = headers
      .iter()
      .find(|entry| entry.session_id == "sess_new")
      .ok_or("missing unified header")?;
    equal(header.title.as_str(), "Current")?;
    equal(header.model.as_str(), "model-2")?;
    equal(header.agent_name.as_str(), "Autopilot")?;
    equal((header.created_at, header.updated_at, header.activity()), (1000, 4000, 4000))?;
    equal(header.usage().context_percent, 12.5)?;
    equal(header.usage().turn_count, 2)?;
    let legacy = get_cli_session(&paths, &snapshot, "old")?;
    equal(legacy.cli_version, Some(2))?;
    equal(legacy.session_type, "cli")?;
    let current = get_cli_session(&paths, &snapshot, "sess_new")?;
    equal(current.cli_version, None)?;
    equal(current.duration_ms, Some(3000))?;
    equal(current.session_type, "unified")?;
    let workspaces = catalog::workspaces(&paths);
    equal(workspaces.len(), 2)?;
    for workspace in workspaces {
      equal(workspace.name, "project")?;
      equal(workspace.session_count, 1)?;
    }
    Ok(())
  }

  #[test]
  fn compact_measurements_match_the_reader_after_a_late_tool_failure() -> TestResult {
    use std::io::Write as _;
    let roots = session_paths();
    let directory = roots.cli_v3_sessions_dir.join("project/sess_live");
    let header = json!({"id":"sess_live","workspacePaths":["/example"],"autopilot":true});
    write_unified(&directory, &header, &[
      json!({"type":"user","content":"prompt"}),
      json!({"type":"assistant","executionId":"one","content":"reply"}),
      json!({"type":"tool_call","executionId":"one","toolName":"shell","toolCallId":"first","args":{"command":"build"}}),
      json!({"type":"tool_result","toolCallId":"first","success":true,"content":"a".repeat(150_000)}),
      json!({"type":"tool_call","executionId":"one","toolName":"shell","toolCallId":"second","args":{"command":"build"}}),
      json!({"type":"usage_summary","executionId":"one","totalTokens":140,"promptTurnSummaries":[{"usage":1.25}]}),
    ])?;
    let snapshot = catalog::get(&roots);
    let compare = || -> TestResult {
      let compact = measure_cli(&roots, &snapshot, "sess_live")?;
      let complete = get_cli_session(&roots, &snapshot, "sess_live")?;
      equal(serde_json::to_value(&compact.facts)?, serde_json::to_value(&complete.facts)?)?;
      equal(compact.facts.total_tokens(), Some(140))?;
      equal(
        compact
          .history
          .iter()
          .flat_map(|msg| &msg.actions)
          .next()
          .and_then(|action| action.output.as_ref()),
        Some(&Value::Null),
      )
    };
    compare()?;
    let mut stream = fs::OpenOptions::new().append(true).open(directory.join("messages.jsonl"))?;
    writeln!(
      stream,
      "{}",
      json!({"payload":{"type":"tool_result","toolCallId":"second","success":false,"content":{"exit_status":2}}})
    )?;
    compare()
  }

  #[test]
  fn subagent_trace_requires_safe_ids_and_uses_only_the_childs_usage() -> TestResult {
    let paths = session_paths();
    let directory = paths.cli_v3_sessions_dir.join("workspace/sess_parent");
    write_unified(
      &directory,
      &json!({
        "id":"sess_parent","title":"Parent","agentName":"reviewer","agentMode":"Review","autopilot":true,
        "createdAt":"1970-01-01T00:00:02Z","lastModifiedAt":"invalid"
      }),
      &[json!({"type":"usage_summary","promptTurnSummaries":[{"usage":5}]})],
    )?;
    let traces = directory.join("sub-executions");
    fs::create_dir_all(&traces)?;
    write_trace(&traces.join("child.jsonl"), &[
      json!({"type":"assistant","executionId":"work","content":"finished"}),
      json!({"type":"usage_summary","executionId":"work","promptTurnSummaries":[{"usage":0.75}]}),
    ])?;
    let snapshot = catalog::get(&paths);
    let parent = snapshot.find("sess_parent").ok_or("missing parent")?;
    equal(parent.activity(), 2000)?;
    equal(parent.usage().total_cost, 5.0)?;
    let child = get_subagent_trace(&paths, "sess_parent", "child")?;
    equal(child.session_id, "child")?;
    equal(child.title, "Sub-agent of Parent")?;
    equal(child.facts.agent, "reviewer")?;
    equal(parent.facts.permission.as_str(), "Accept edits")?;
    equal(child.facts.permission, "Unknown")?;
    equal(child.facts.interaction, "Review")?;
    equal(child.autonomy_mode, "Unknown")?;
    equal(child.message_count, 1)?;
    equal(child.total_cost, 0.75)?;
    equal(
      get_subagent_trace(&paths, "..", "child").err().as_deref(),
      Some("invalid session id: .."),
    )?;
    equal(
      get_subagent_trace(&paths, "sess_parent", "../child").err().as_deref(),
      Some("invalid sub-session id: ../child"),
    )?;
    let missing = get_subagent_trace(&paths, "sess_parent", "absent")
      .err()
      .ok_or("missing trace succeeded")?;
    equal(
      missing,
      format!("sub-agent trace not found: {}", traces.join("absent.jsonl").display()),
    )
  }

  #[test]
  fn repeated_execution_charges_once_and_keeps_the_first_tool_result() -> TestResult {
    let records = [
      json!({"timestamp":100,"payload": {"type": "tool_call", "executionId": "a", "toolCallId": "call", "toolName": "fs_read"}}),
      json!({"timestamp":180,"payload": {"type": "tool_result", "toolCallId": "call", "success": true, "content": "first", "durationMs":75}}),
      json!({"payload": {"type": "tool_result", "toolCallId": "call", "success": false, "content": "duplicate"}}),
      json!({"payload": {"type": "user", "content": "continue"}}),
      json!({"payload": {"type": "assistant", "executionId": "a", "content": "done"}}),
      json!({"payload": {"type": "usage_summary", "executionId": "a", "promptTurnSummaries": [{"usage": 2}, {"usage": 3}]}}),
    ];
    let (history, _) = trace::parse_v3_records(records.into_iter());
    let [ref first, _, ref resumed] = *history.as_slice() else {
      return Err("expected two assistant messages around a user message".into());
    };
    equal(first.cost, 5.0)?;
    equal(resumed.cost, 0.0)?;
    let [ref action] = *first.actions.as_slice() else {
      return Err("expected one tool call".into());
    };
    equal(action.state.as_deref(), Some("Success"))?;
    equal((action.at, action.duration_ms), (Some(100), Some(75)))?;
    equal(action.output.as_ref().and_then(Value::as_str), Some("first"))
  }

  #[test]
  fn workflow_without_sessions_still_gets_a_workspace() -> TestResult {
    let paths = session_paths();
    let root = paths.cli_v3_sessions_dir.join("project");
    let session = root.join("sess_1");
    write_unified(&session, &json!({"id":"sess_1","workspacePaths":["/proj"]}), &[])?;
    for (id, workspace, step) in [("wf_only", "/only-wf", None), ("wf_proj", "/elsewhere", Some("sess_1"))] {
      let directory = root.join("workflows").join(id);
      fs::create_dir_all(&directory)?;
      let state = json!({"workflowId":id,"workspacePath":workspace,"status":"pending",
        "root":{"children":[{"nodeId":"s","type":"step","sessionId":step}]}});
      fs::write(directory.join("workflow-state.json"), serde_json::to_vec(&state)?)?;
    }
    let workspaces = catalog::workspaces(&paths);
    equal(workspaces.len(), 2)?;
    let only = workspaces
      .iter()
      .find(|workspace| workspace.path == "/only-wf")
      .ok_or("missing workflow-only workspace")?;
    equal(only.source, Source::Unified)?;
    equal(only.session_count, 0)?;
    equal(only.workflows.len(), 1)?;
    equal(only.workflows.first().map(|run| run.id.as_str()), Some("wf_only"))?;
    let project = workspaces
      .iter()
      .find(|workspace| workspace.path == "/proj")
      .ok_or("missing project")?;
    equal(project.session_count, 1)?;
    equal(project.workflows.first().map(|run| run.id.as_str()), Some("wf_proj"))
  }
}

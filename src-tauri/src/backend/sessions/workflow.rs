//! Recover workflow runs from state, definitions, session links, and surviving step metadata.

use std::collections::HashMap;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

use serde_json::Value;

use super::accrue;
use super::cli::CliSessionMeta;
use super::cli::parse_iso_ms;
use super::entries;
use super::paths::Paths;
use super::text_field;
use super::types::WorkflowNode;
use super::types::WorkflowRun;
use crate::backend::parallel;

/// Ignore blank strings when choosing a fallback field.
fn str_field(record: &Value, key: &str) -> Option<String> {
  text_field(record, key).filter(|text| !text.is_empty()).map(str::to_owned)
}

/// Omit missing or invalid workflow timestamps.
fn ts_field(record: &Value, key: &str) -> Option<i64> {
  text_field(record, key).map(parse_iso_ms).filter(|&timestamp| timestamp > 0)
}

/// A missing or malformed file still permits recovery from the other files.
fn read_json(path: &Path) -> Option<Value> {
  serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

/// Every `workflows/*/` directory under the v3 session root that holds any
/// of the run files (`workflow-state.json`, `workflow-definition.json`,
/// `sessions.json`).
#[allow(
  clippy::single_call_fn,
  reason = "Workflow discovery accepts any one of the three recovery files."
)]
fn find_workflow_dirs(v3_root: &Path) -> Vec<PathBuf> {
  let mut out = Vec::new();
  let Ok(ws_dirs) = fs::read_dir(v3_root) else {
    return out;
  };
  for wd in ws_dirs.flatten() {
    if wd.file_name() == "cli" {
      continue; // legacy v2 sessions
    }
    let Ok(entries) = fs::read_dir(wd.path().join("workflows")) else {
      continue;
    };
    for entry in entries.flatten() {
      let directory = entry.path();
      if ["workflow-state.json", "workflow-definition.json", "sessions.json"]
        .iter()
        .any(|f| directory.join(f).is_file())
      {
        out.push(directory);
      }
    }
  }
  out
}

/// Recover nested nodes from either the live tree or the planned steps.
fn parse_node(record: &Value, session_by_node: &HashMap<String, String>) -> WorkflowNode {
  let node_id = str_field(record, "nodeId")
    .or_else(|| str_field(record, "id"))
    .unwrap_or_default();
  let credits = entries(record, "credits")
    .iter()
    .filter_map(|credit| credit.get("usage")?.as_f64())
    .sum();
  let child_key = if record.get("children").is_some() {
    "children"
  } else {
    "steps"
  };
  let children = entries(record, child_key)
    .iter()
    .map(|child| parse_node(child, session_by_node))
    .collect();
  WorkflowNode {
    node_type: str_field(record, "type").unwrap_or_else(|| "step".to_owned()),
    status: str_field(record, "status"),
    agent_name: str_field(record, "agentName").or_else(|| str_field(record, "agent")),
    model_id: str_field(record, "modelId"),
    effort_level: str_field(record, "effortLevel"),
    session_id: str_field(record, "sessionId").or_else(|| session_by_node.get(&node_id).cloned()),
    started_at: ts_field(record, "startedAt"),
    ended_at: ts_field(record, "endedAt"),
    credits,
    children,
    node_id,
  }
}

/// Prefer the state tree, then the definition, then the links in `sessions.json`.
/// Use the definition name only if neither the run nor its sessions provide one.
#[allow(
  clippy::single_call_fn,
  reason = "Each directory has its own precedence rules for state, definitions, and session links."
)]
fn load_workflow_dir(dir: &Path) -> Option<(WorkflowRun, Option<String>)> {
  let state_file = read_json(&dir.join("workflow-state.json"));
  let definition = read_json(&dir.join("workflow-definition.json"));
  let sessions_file = read_json(&dir.join("sessions.json"));
  if state_file.is_none() && definition.is_none() && sessions_file.is_none() {
    return None;
  }
  let state = state_file.unwrap_or_default();

  // Keep the first position and the last session id for each node.
  let session_entries: Vec<_> = sessions_file
    .iter()
    .flat_map(|file| entries(file, "sessions"))
    .filter_map(|link| Some((str_field(link, "nodeId")?, str_field(link, "sessionId")?)))
    .collect();
  let session_by_node: HashMap<String, String> = session_entries.iter().cloned().collect();

  let tree = state
    .get("root")
    .and_then(|reference| reference.get("children"))
    .and_then(Value::as_array)
    .filter(|nodes| !nodes.is_empty())
    .or_else(|| {
      definition
        .as_ref()
        .and_then(|directory| directory.get("steps"))
        .and_then(Value::as_array)
        .filter(|nodes| !nodes.is_empty())
    });
  let steps = tree.map_or_else(
    || {
      let mut seen = HashSet::new();
      session_entries
        .iter()
        .filter(|pair| seen.insert(pair.0.as_str()))
        .map(|pair| WorkflowNode {
          node_id: pair.0.clone(),
          node_type: "step".to_owned(),
          session_id: session_by_node.get(&pair.0).cloned(),
          ..Default::default()
        })
        .collect()
    },
    |nodes| nodes.iter().map(|node| parse_node(node, &session_by_node)).collect(),
  );

  let id = str_field(&state, "workflowId")
    .or_else(|| sessions_file.as_ref().and_then(|record| str_field(record, "workflowId")))
    .or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()))?;
  let fallback_name = str_field(&state, "workflowName").or_else(|| definition.as_ref().and_then(|directory| str_field(directory, "name")));

  let run = WorkflowRun {
    name: str_field(&state, "runLabel").unwrap_or_default(),
    status: str_field(&state, "status"),
    workspace_path: str_field(&state, "workspacePath").unwrap_or_default(),
    parent_session_id: str_field(&state, "parentSessionId").or_else(|| str_field(&state, "rootConversationId")),
    created_at: ts_field(&state, "createdAt").unwrap_or(0),
    last_activity_at: 0,
    total_credits: 0.0,
    steps,
    id,
  };
  Some((run, fallback_name))
}

/// Visit parents before their nested steps.
fn visit_nodes<'nodes>(nodes: &'nodes [WorkflowNode], f: &mut impl FnMut(&'nodes WorkflowNode)) {
  for n in nodes {
    f(n);
    visit_nodes(&n.children, f);
  }
}

/// Update each node and include its descendants in the same pass.
fn visit_nodes_mut(nodes: &mut [WorkflowNode], f: &mut impl FnMut(&mut WorkflowNode)) {
  for n in nodes {
    f(n);
    visit_nodes_mut(&mut n.children, f);
  }
}

/// Ids of every step session referenced anywhere in the run's node tree.
fn run_session_ids(run: &WorkflowRun) -> Vec<&str> {
  let mut ids = Vec::new();
  visit_nodes(&run.steps, &mut |n| {
    if let Some(id) = n.session_id.as_deref() {
      ids.push(id);
    }
  });
  ids
}

/// Fill gaps in the run tree from linked sessions, append unreferenced steps, and total their
/// usage. The id lookup includes unified sessions without the workflow tag.
fn reconcile(run: &mut WorkflowRun, steps: &[&CliSessionMeta], all_by_id: &HashMap<&str, &CliSessionMeta>, fallback_name: Option<String>) {
  if run.name.is_empty() {
    run.name = steps
      .iter()
      .filter_map(|session| session.workflow.as_ref())
      .map(|link| link.workflow_name.clone())
      .find(|n| !n.is_empty())
      .or(fallback_name)
      .unwrap_or_else(|| run.id.clone());
  }
  if run.parent_session_id.is_none() {
    run.parent_session_id = steps
      .iter()
      .find_map(|session| session.workflow.as_ref().and_then(|link| link.owner_session_id.clone()));
  }
  if run.workspace_path.is_empty()
    && let Some(step) = steps.iter().find(|step| !step.cwd.is_empty())
  {
    run.workspace_path.clone_from(&step.cwd);
  }

  let referenced: HashSet<String> = run_session_ids(run).into_iter().map(str::to_owned).collect();
  let mut extra: Vec<&CliSessionMeta> = steps
    .iter()
    .copied()
    .filter(|session| !referenced.contains(&session.session_id))
    .collect();
  extra.sort_by_key(|session| session.created_at);
  for session in extra {
    run.steps.push(WorkflowNode {
      node_id: session.workflow.as_ref().map_or_else(String::new, |link| link.node_id.clone()),
      node_type: "step".to_owned(),
      session_id: Some(session.session_id.clone()),
      started_at: Some(session.created_at).filter(|&time| time > 0),
      ..Default::default()
    });
  }

  let mut last = run.created_at;
  let mut total = 0.0;
  visit_nodes_mut(&mut run.steps, &mut |n| {
    if let Some(session) = n.session_id.as_deref().and_then(|id| all_by_id.get(id)) {
      if n.credits == 0.0 {
        n.credits = session.usage().total_cost;
      }
      if n.model_id.is_none() && !session.model.is_empty() {
        n.model_id = Some(session.model.clone());
      }
      if n.agent_name.is_none() && !session.agent_name.is_empty() {
        n.agent_name = Some(session.agent_name.clone());
      }
      last = last.max(session.updated_at);
    }
    last = last.max(n.started_at.unwrap_or(0)).max(n.ended_at.unwrap_or(0));
    accrue(&mut total, [n.credits]);
  });
  run.last_activity_at = last;
  run.total_credits = total;
}

/// All workflow runs on disk, reconciled with the given CLI-family session
/// metadata (only v3 sessions with `_meta.kiro.workflow` are used).
#[allow(
  clippy::single_call_fn,
  reason = "Reconciliation includes orphaned step sessions as well as saved workflow runs."
)]
pub(super) fn load_workflow_runs(paths: &Paths, sessions: &[CliSessionMeta]) -> Vec<(String, WorkflowRun)> {
  // Keep the first directory for each run ID when there are duplicates.
  let directories = find_workflow_dirs(&paths.cli_v3_sessions_dir);
  let runs: HashMap<_, _> = parallel::map(&directories, |dir| load_workflow_dir(dir))
    .into_iter()
    .rev()
    .flatten()
    .map(|(run, fallback)| (run.id.clone(), (run, fallback)))
    .collect();

  let mut steps_by_run: HashMap<&str, Vec<&CliSessionMeta>> = HashMap::new();
  for step in sessions {
    if let Some(link) = step.workflow.as_ref() {
      steps_by_run.entry(link.workflow_id.as_str()).or_default().push(step);
    }
  }
  if runs.is_empty() && steps_by_run.is_empty() {
    return Vec::new();
  }
  let all_by_id: HashMap<&str, &CliSessionMeta> = sessions
    .iter()
    .filter(|step| step.version == 3)
    .map(|step| (step.session_id.as_str(), step))
    .collect();
  let mut reconciled: Vec<_> = runs
    .into_values()
    .map(|(mut run, fallback)| {
      let steps = steps_by_run.remove(run.id.as_str()).unwrap_or_default();
      reconcile(&mut run, &steps, &all_by_id, fallback);
      (run_workspace_path(&run, &all_by_id), run)
    })
    .collect();

  // Recover runs whose step sessions survived the removal of their workflow directory.
  reconciled.extend(steps_by_run.into_iter().map(|(id, steps)| {
    let mut run = WorkflowRun {
      id:                id.to_owned(),
      name:              String::new(),
      status:            None,
      workspace_path:    String::new(),
      parent_session_id: None,
      created_at:        0,
      last_activity_at:  0,
      total_credits:     0.0,
      steps:             Vec::new(),
    };
    reconcile(&mut run, &steps, &all_by_id, None);
    (run_workspace_path(&run, &all_by_id), run)
  }));
  reconciled
}

/// The workspace path a run is listed under: the cwd of its first step (or
/// parent) session that is known, else the run's own recorded path.
fn run_workspace_path(run: &WorkflowRun, by_session: &HashMap<&str, &CliSessionMeta>) -> String {
  let cwd = run_session_ids(run)
    .into_iter()
    .chain(run.parent_session_id.as_deref())
    .find_map(|id| by_session.get(id).map(|session| session.cwd.as_str()))
    .unwrap_or(run.workspace_path.as_str());
  if cwd.is_empty() { "(unknown)" } else { cwd }.to_owned()
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;
  use crate::backend::sessions::cli::parse_workflow_step_ref;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  use crate::backend::test_support::session_paths;

  /// Run id shared by the state, definition, and session files.
  const WF: &str = "wf_test1";

  /// Require exactly one recovered run.
  fn one_run(paths: &Paths, metadata: &[CliSessionMeta]) -> TestResult<WorkflowRun> {
    let mut runs = load_workflow_runs(paths, metadata);
    equal(runs.len(), 1)?;
    runs.pop().map(|(_, run)| run).ok_or_else(|| "missing workflow run".into())
  }

  /// Create the workspace layout expected by workflow discovery.
  fn wf_dir(paths: &Paths) -> TestResult<PathBuf> {
    let directory = paths.cli_v3_sessions_dir.join("abc123/workflows").join(WF);
    fs::create_dir_all(&directory)?;
    Ok(directory)
  }

  /// Associate a unified session with a step and its parent.
  fn step_meta(id: &str, node: &str, cost: f64, created: i64, updated: i64) -> CliSessionMeta {
    let header = json!({
        "id": id,
        "_meta": {"kiro": {
            "workflow": {"workflowId": WF, "workflowName": "my-run", "nodeId": node, "type": "step"},
            "serverSession": {"role": "workflow-step", "ownerSessionId": "sess_parent"}
        }}
    });
    CliSessionMeta {
      facts:      super::super::insights::Facts::default(),
      session_id: id.to_owned(),
      title:      format!("my-run \u{b7} {node}"),
      cwd:        "/tmp/proj".to_owned(),
      created_at: created,
      updated_at: updated,
      model:      "model-x".to_owned(),
      agent_name: "wf-coder".to_owned(),
      usage:      super::super::cli::Usage {
        context_percent: 0.0,
        total_cost:      cost,
        turn_count:      1,
      }
      .into(),
      version:    3,
      v3_dir:     None,
      workflow:   parse_workflow_step_ref(&header),
    }
  }

  /// Write a partially completed run with one missing session link in the tree.
  fn write_state(paths: &Paths) -> TestResult {
    let state = json!({
        "workflowId": WF,
        "workflowName": "workflow-from-prompt",
        "runLabel": "my-run",
        "status": "running",
        "createdAt": "2026-01-01T10:00:00.000Z",
        "parentSessionId": "sess_parent",
        "workspacePath": "/tmp/proj",
        "root": {"nodeId": WF, "type": "sequence", "status": "running", "children": [
            {"nodeId": "a", "type": "step", "status": "completed", "agentName": "wf-coder",
             "modelId": "model-x", "sessionId": "sess_a",
             "startedAt": "2026-01-01T10:00:00.000Z", "endedAt": "2026-01-01T10:01:30.000Z",
             "credits": [{"usage": 1.5}, {"usage": 0.5}]},
            {"nodeId": "b", "type": "step", "status": "running", "agentName": "wf-coder",
             "startedAt": "2026-01-01T10:01:30.000Z"},
            {"nodeId": "loop", "type": "repeat", "status": "pending"},
            {"nodeId": "c", "type": "step", "status": "pending", "agentName": "wf-coder"}
        ]}
    });
    let directory = wf_dir(paths)?;
    fs::write(directory.join("workflow-state.json"), state.to_string())?;
    let sessions = json!({"workflowId": WF, "sessions": [
        {"nodeId": "a", "sessionId": "sess_a"}, {"nodeId": "b", "sessionId": "sess_b"}
    ]});
    fs::write(directory.join("sessions.json"), sessions.to_string())?;
    Ok(())
  }

  #[test]
  fn parses_step_ref_from_session_meta() -> TestResult {
    let reference = step_meta("sess_a", "a", 0.0, 0, 0).workflow.ok_or("missing workflow")?;
    equal(reference.workflow_id, WF)?;
    equal(reference.workflow_name, "my-run")?;
    equal(reference.node_id, "a")?;
    equal(reference.owner_session_id.as_deref(), Some("sess_parent"))?;
    equal(parse_workflow_step_ref(&json!({"id": "x"})).is_none(), true)
  }

  #[test]
  fn builds_run_from_state_file() -> TestResult {
    let paths = session_paths();
    write_state(&paths)?;
    let mut first_header = step_meta("sess_a", "a", 9.0, 1, 2);
    first_header.model = "later-model".into();
    first_header.agent_name = "later-agent".into();
    let metas = vec![first_header, step_meta("sess_b", "b", 3.0, 3, 1_900_000_000_000)];
    let run = one_run(&paths, &metas)?;
    equal(run.name, "my-run")?;
    equal(run.status.as_deref(), Some("running"))?;
    equal(run.parent_session_id.as_deref(), Some("sess_parent"))?;
    equal(run.steps.len(), 4)?;

    let [ref first, ref second, ref repeated, ref pending] = *run.steps.as_slice() else {
      return Err("expected four steps".into());
    };
    equal(first.status.as_deref(), Some("completed"))?;
    equal(first.model_id.as_deref(), Some("model-x"))?;
    equal(first.agent_name.as_deref(), Some("wf-coder"))?;
    equal(
      first
        .ended_at
        .ok_or("missing end")?
        .checked_sub(first.started_at.ok_or("missing start")?),
      Some(90_000),
    )?;
    equal(first.credits, 2.0)?;
    equal(second.session_id.as_deref(), Some("sess_b"))?;
    equal(second.credits, 3.0)?;
    equal(second.model_id.as_deref(), Some("model-x"))?;
    equal(repeated.node_type.as_str(), "repeat")?;
    equal(pending.session_id.as_deref(), None)?;
    equal(run.total_credits, 5.0)?;
    equal(run.last_activity_at, 1_900_000_000_000)
  }

  #[test]
  fn appends_step_sessions_missing_from_tree() -> TestResult {
    let paths = session_paths();
    write_state(&paths)?;
    let metas = vec![step_meta("sess_a", "a", 0.0, 1, 1), step_meta("sess_z", "z", 0.0, 5, 5)];
    let run = one_run(&paths, &metas)?;
    let last = run.steps.last().ok_or("missing last step")?;
    equal(last.node_id.as_str(), "z")?;
    equal(last.node_type.as_str(), "step")?;
    equal(last.started_at, Some(5))?;
    equal(last.session_id.as_deref(), Some("sess_z"))
  }

  #[test]
  fn recovered_steps_omit_unknown_times_and_empty_session_fields() -> TestResult {
    let paths = session_paths();
    let mut linked = step_meta("sess_linked", "linked", 1.0, 0, 0);
    linked.model.clear();
    linked.agent_name.clear();
    let directory = wf_dir(&paths)?;
    let state = json!({"workflowId":WF, "root":{"children":[
      {"nodeId":"planned","startedAt":"not-a-timestamp","endedAt":"1970-01-01T00:00:00Z"}
    ]}});
    fs::write(directory.join("workflow-state.json"), serde_json::to_vec(&state)?)?;
    let run = one_run(&paths, &[linked])?;
    let [ref planned, ref recovered] = *run.steps.as_slice() else {
      return Err("expected a planned step and a recovered step".into());
    };
    equal((planned.started_at, planned.ended_at), (None, None))?;
    equal(recovered.started_at, None)?;
    equal(recovered.model_id.as_deref(), None)?;
    equal(recovered.agent_name.as_deref(), None)
  }

  #[test]
  fn falls_back_to_session_meta_without_state_file() -> TestResult {
    let paths = session_paths();
    let metas = vec![step_meta("sess_b", "b", 1.0, 20, 30), step_meta("sess_a", "a", 2.0, 10, 15)];
    let run = one_run(&paths, &metas)?;
    equal(run.name, "my-run")?;
    equal(run.status.as_deref(), None)?;
    equal(run.parent_session_id.as_deref(), Some("sess_parent"))?;
    equal(run.workspace_path, "/tmp/proj")?;
    let ids: Vec<&str> = run.steps.iter().map(|n| n.node_id.as_str()).collect();
    equal(ids, ["a", "b"])?;
    equal(run.steps.first().and_then(|step| step.agent_name.as_deref()), Some("wf-coder"))?;
    equal(run.total_credits, 3.0)
  }

  #[test]
  fn corrupt_state_file_uses_definition_or_sessions() -> TestResult {
    let paths = session_paths();
    let directory = wf_dir(&paths)?;
    fs::write(directory.join("workflow-state.json"), "{not json")?;
    let def = json!({"name": "def-name", "steps": [
        {"type": "step", "id": "a", "agent": "wf-coder"},
        {"type": "repeat", "id": "loop", "steps": [{"type": "step", "id": "inner"}]}
    ]});
    fs::write(directory.join("workflow-definition.json"), def.to_string())?;
    let run = one_run(&paths, &[])?;
    equal(run.id, WF)?;
    equal(run.name, "def-name")?;
    equal(run.steps.first().and_then(|node| node.agent_name.as_deref()), Some("wf-coder"))?;
    equal(
      run
        .steps
        .get(1)
        .and_then(|node| node.children.first())
        .map(|child| child.node_id.as_str()),
      Some("inner"),
    )
  }

  #[test]
  fn sessions_json_alone_recovers_run_and_links_untagged_sessions() -> TestResult {
    let paths = session_paths();
    let directory = wf_dir(&paths)?;
    fs::write(directory.join("workflow-state.json"), "{not json")?;
    fs::write(directory.join("workflow-definition.json"), "[]")?;
    let sessions = json!({"workflowId": WF, "sessions": [
        {"nodeId": "a", "sessionId": "sess_a1"},
        {"nodeId": "b", "sessionId": "sess_b"},
        {"nodeId": "a", "sessionId": "sess_a2"}
    ]});
    fs::write(directory.join("sessions.json"), sessions.to_string())?;
    let mut untagged = step_meta("sess_b", "b", 4.0, 1, 7);
    untagged.workflow = None;

    let run = one_run(&paths, &[untagged])?;
    equal(run.id, WF)?;
    let steps: Vec<(&str, Option<&str>)> = run
      .steps
      .iter()
      .map(|n| (n.node_id.as_str(), n.session_id.as_deref()))
      .collect();
    equal(steps, [("a", Some("sess_a2")), ("b", Some("sess_b"))])?;
    for step in &run.steps {
      equal(step.node_type.as_str(), "step")?;
    }
    let linked = run.steps.get(1).ok_or("missing linked session")?;
    equal(linked.credits, 4.0)?;
    equal(linked.model_id.as_deref(), Some("model-x"))?;
    equal(run.last_activity_at, 7)
  }

  #[test]
  fn workspace_path_prefers_step_session_cwd() -> TestResult {
    let run = WorkflowRun {
      id:                WF.into(),
      name:              String::new(),
      status:            None,
      workspace_path:    "/recorded".into(),
      parent_session_id: Some("p".into()),
      created_at:        0,
      last_activity_at:  0,
      total_credits:     0.0,
      steps:             vec![WorkflowNode {
        session_id: Some("s".into()),
        ..Default::default()
      }],
    };
    let parent = CliSessionMeta {
      cwd: "/parent".to_owned(),
      ..Default::default()
    };
    let step = CliSessionMeta {
      cwd: "/step".to_owned(),
      ..Default::default()
    };
    equal(run_workspace_path(&run, &HashMap::new()), "/recorded")?;
    equal(run_workspace_path(&run, &HashMap::from([("p", &parent)])), "/parent")?;
    equal(run_workspace_path(&run, &HashMap::from([("p", &parent), ("s", &step)])), "/step")
  }
}

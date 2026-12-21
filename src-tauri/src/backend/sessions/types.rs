//! Shared session models and the JSON fields the desktop views consume.

use std::collections::HashMap;
use std::ops::Range;

use serde::Serialize;
use serde::Serializer;
use serde::ser::SerializeStruct as _;
use serde_json::Value;

use super::insights::Facts;

/// The session format determines the source shown in the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub(in crate::backend) enum Source {
  /// Legacy IDE histories with separate execution files.
  Ide,
  /// Version 2 CLI sessions.
  Cli,
  /// Version 3 sessions shared by the CLI and IDE.
  Unified,
}

impl Source {
  /// Map the CLI file version to its UI source.
  pub(in crate::backend) const fn for_cli_version(version: u8) -> Self {
    if version == 3 { Self::Unified } else { Self::Cli }
  }

  /// Return the source prefix used in workspace ids and filters.
  pub(in crate::backend) const fn as_str(self) -> &'static str {
    match self {
      Self::Ide => "ide",
      Self::Cli => "cli",
      Self::Unified => "unified",
    }
  }
}

/// A session in the workspace sidebar.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::backend) struct SessionSummary {
  /// Id used to open the transcript.
  pub id:          String,
  /// Title shown in the sidebar.
  pub title:       String,
  /// Sort timestamp in Unix milliseconds.
  pub date:        i64,
  /// Format used to read the session.
  pub source:      Source,
  /// Run that owns this step, if any.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub workflow_id: Option<String>,
}

/// Sessions and workflow runs grouped under a project.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::backend) struct Workspace {
  /// Source prefix and encoded workspace key.
  pub(in crate::backend) id:       String,
  /// Format of the sessions in this group.
  pub(super) source:               Source,
  /// Decoded project directory.
  pub(in crate::backend) path:     String,
  /// Short project name for display.
  pub(super) name:                 String,
  /// Number of sessions in the workspace.
  pub(super) session_count:        usize,
  /// Session rows in display order.
  pub(in crate::backend) sessions: Vec<SessionSummary>,
  /// Runs associated with this unified workspace.
  pub(super) workflows:            Vec<WorkflowRun>,
}

/// One Kiro workflow reconstructed from its state file or its step sessions.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct WorkflowRun {
  /// Run id shared by all step sessions.
  pub id:                String,
  /// Workflow name from Kiro.
  pub name:              String,
  /// Status as recorded by Kiro.
  pub status:            Option<String>,
  /// Directory where the workflow ran.
  pub workspace_path:    String,
  /// Session that launched the run.
  pub parent_session_id: Option<String>,
  /// Creation time in Unix milliseconds.
  pub created_at:        i64,
  /// Latest activity across the run and its sessions in Unix milliseconds.
  pub last_activity_at:  i64,
  /// Credits charged across all steps.
  pub total_credits:     f64,
  /// Top-level steps in execution order.
  pub steps:             Vec<WorkflowNode>,
}

/// A workflow step or a container for nested steps.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct WorkflowNode {
  /// Key used to join a step to its session.
  pub node_id:      String,
  /// Node kind such as step, repeat, or sequence.
  #[serde(rename = "type")]
  pub node_type:    String,
  /// Last execution state recorded for this node.
  pub status:       Option<String>,
  /// Agent assigned to this step.
  pub agent_name:   Option<String>,
  /// Model selected for the agent.
  pub model_id:     Option<String>,
  /// Reasoning effort configured for this step.
  pub effort_level: Option<String>,
  /// Transcript that contains the step's messages.
  pub session_id:   Option<String>,
  /// Start time in Unix milliseconds.
  pub started_at:   Option<i64>,
  /// Completion time in Unix milliseconds.
  pub ended_at:     Option<i64>,
  /// Credits attributed to this node.
  pub credits:      f64,
  /// Steps nested under a repeat or sequence.
  pub children:     Vec<Self>,
}

/// An explicit terminal session and the action that opened it within this transcript.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub(in crate::backend) struct Terminal {
  /// Terminal identifier from the running process record.
  pub id:      u64,
  /// Original message position.
  pub message: usize,
  /// Original action position.
  pub action:  usize,
}

/// A tool call or reasoning step within an assistant turn.
#[derive(Debug, Clone, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(in crate::backend) struct Action {
  /// Derived before the reader defers the tool output.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub result:         Option<&'static str>,
  /// Matched shell and input stream within one conversation.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub terminal:       Option<Terminal>,
  /// Time when the call started.
  pub at:             Option<i64>,
  /// Measured time to the matching result.
  pub duration_ms:    Option<i64>,
  /// Normalized category shared by the CLI and IDE.
  #[serde(rename = "actionType")]
  pub kind:           String,
  /// Original tool name before normalization.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub raw_tool_name:  Option<String>,
  /// Outcome reported by the matching tool result.
  #[serde(rename = "actionState", skip_serializing_if = "Option::is_none")]
  pub state:          Option<String>,
  /// Arguments sent to the tool.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub input:          Option<Value>,
  /// Payload returned by the tool.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub output:         Option<Value>,
  /// Id used to fetch a subagent transcript on demand.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub sub_session_id: Option<String>,
}

/// One part of a turn in the order the assistant emitted it.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Block<'a> {
  /// Adjacent text fragments.
  Text {
    /// Content between tool calls.
    text: &'a str,
  },
  /// A tool call with its final result.
  Action {
    /// Inline the action fields in the block.
    #[serde(flatten)]
    action: &'a Action,
  },
}

/// Keep the action index until later tool results have updated the action.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum BlockOrder {
  /// Text accumulated since the last action.
  Text(Range<usize>),
  /// Position in the message's action list.
  ActionIdx(usize),
}

/// One turn with flattened content for search and ordered blocks for display.
#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::backend) struct HistoryMsg {
  /// First event time in Unix milliseconds.
  pub(in crate::backend) at:      Option<i64>,
  /// Speaker in the transcript.
  pub(in crate::backend) role:    String,
  /// Text fragments joined by newlines.
  pub(in crate::backend) content: String,
  /// Execution that produced the turn.
  pub(super) execution_id:        Option<String>,
  /// Tool calls for analysis and search.
  pub(in crate::backend) actions: Vec<Action>,
  /// Credits charged for this turn.
  pub(in crate::backend) cost:    f64,
  /// Serialization resolves these references after all results have arrived.
  pub(super) block_order:         Vec<BlockOrder>,
}

impl HistoryMsg {
  /// Retain interleaved text and action positions when a page omits tool results.
  pub(in crate::backend) fn project(&self, actions: Vec<Action>) -> Self {
    Self {
      role: self.role.clone(),
      at: self.at,
      content: self.content.clone(),
      cost: self.cost,
      actions,
      block_order: self.block_order.clone(),
      execution_id: self.execution_id.clone(),
    }
  }
  /// Merge adjacent text fragments while preserving tool boundaries.
  pub(super) fn push_text(&mut self, text: &str) {
    if text.is_empty() {
      return;
    }
    if !self.content.is_empty() {
      self.content.push('\n');
    }
    let start = self.content.len();
    self.content.push_str(text);
    if let Some(&mut BlockOrder::Text(ref mut previous)) = self.block_order.last_mut() {
      previous.end = self.content.len();
    } else {
      self.block_order.push(BlockOrder::Text(start..self.content.len()));
    }
  }

  /// Return the position that a later tool result will update.
  pub(super) fn push_action(&mut self, action: Action) -> usize {
    let index = self.actions.len();
    self.extend_actions([action]);
    index
  }

  /// Append actions in display order.
  pub(super) fn extend_actions(&mut self, actions: impl IntoIterator<Item = Action>) {
    let start = self.actions.len();
    self.actions.extend(actions);
    self.block_order.extend((start..self.actions.len()).map(BlockOrder::ActionIdx));
  }
}

impl Serialize for HistoryMsg {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    let blocks: Vec<_> = self
      .block_order
      .iter()
      .filter_map(|part| match *part {
        BlockOrder::Text(ref span) => self.content.get(span.clone()).map(|text| Block::Text {
          text,
        }),
        BlockOrder::ActionIdx(index) => self.actions.get(index).map(|action| Block::Action {
          action,
        }),
      })
      .collect();
    let mut turn = serializer.serialize_struct("HistoryMsg", if self.execution_id.is_some() { 7 } else { 6 })?;
    turn.serialize_field("at", &self.at)?;
    turn.serialize_field("role", &self.role)?;
    turn.serialize_field("content", &self.content)?;
    if let Some(ref id) = self.execution_id {
      turn.serialize_field("executionId", id)?;
    }
    turn.serialize_field("actions", &self.actions)?;
    turn.serialize_field("cost", &self.cost)?;
    turn.serialize_field("blocks", &blocks)?;
    turn.end()
  }
}

/// Full transcript returned when the user opens a session.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::backend) struct SessionDetail {
  /// Measurements and recorded provenance without transcript contents.
  pub facts:          Facts,
  /// Storage format of the transcript.
  pub source:         Source,
  /// Key shared with the sidebar and search index.
  pub session_id:     String,
  /// Display title from the session metadata.
  pub title:          String,
  /// Model used by the assistant.
  pub model:          String,
  /// Permission policy recorded for this session.
  pub autonomy_mode:  String,
  /// Interaction mode reported by Kiro.
  pub session_type:   String,
  /// Reported usage of the model context window.
  pub context_usage:  f64,
  /// Working directory of the session.
  pub workspace_path: String,
  /// Number of messages in the transcript.
  pub message_count:  usize,
  /// Total credits charged to the session.
  pub total_cost:     f64,
  /// Active or elapsed time in milliseconds when available.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub duration_ms:    Option<i64>,
  /// CLI storage version for CLI and unified sessions.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub cli_version:    Option<u8>,
  /// Messages in chronological order.
  pub history:        Vec<HistoryMsg>,
}

/// Dashboard activity for one UTC day.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct DailyStats {
  /// Calendar day in YYYY-MM-DD form.
  pub date:               String,
  /// Sessions created on this day.
  pub sessions:           u64,
  /// Credits across sources.
  pub cost:               f64,
  /// IDE executions and CLI turns.
  pub executions:         u64,
  /// Legacy IDE sessions created.
  pub ide_sessions:       u64,
  /// Legacy CLI sessions created.
  pub cli_sessions:       u64,
  /// Credits from IDE executions.
  pub ide_cost:           f64,
  /// Credits from legacy CLI sessions.
  pub cli_cost:           f64,
  /// Executions started in the IDE.
  pub ide_executions:     u64,
  /// Turns in legacy CLI sessions.
  pub cli_executions:     u64,
  /// Unified sessions created.
  pub unified_sessions:   u64,
  /// Credits from unified sessions.
  pub unified_cost:       f64,
  /// Turns in unified sessions.
  pub unified_executions: u64,
  /// IDE tool counts by category.
  pub actions:            HashMap<String, u64>,
}

/// Usage grouped by project name and source.
#[derive(Debug, Clone, Serialize)]
pub(super) struct WorkspaceStat {
  /// Last component of the working directory.
  pub name:       String,
  /// Credits spent in this project.
  pub cost:       f64,
  /// Session count for the project.
  pub sessions:   u64,
  /// Turns or IDE executions.
  pub executions: u64,
  /// Active or elapsed milliseconds.
  pub duration:   i64,
  /// Session format for this project row.
  pub source:     Source,
}

/// Usage totals for a single session format.
#[derive(Debug, Clone, Serialize, Default)]
pub(super) struct SourceStat {
  /// Sessions in scope.
  pub sessions:   u64,
  /// Turns or IDE executions.
  pub executions: u64,
  /// Credits spent across these sessions.
  pub cost:       f64,
}

/// Aggregates returned by all three dashboard commands.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(in crate::backend) struct DashboardData {
  /// Credits across all matching workspaces.
  pub(super) total_cost:       f64,
  /// Sessions included by the filters.
  pub(super) total_sessions:   u64,
  /// Turns and IDE executions combined.
  pub(super) total_executions: u64,
  /// Active or elapsed milliseconds across projects.
  pub(super) total_duration:   i64,
  /// Workflow runs in scope.
  pub(super) total_workflows:  u64,
  /// Daily activity sorted by date.
  pub(super) daily:            Vec<DailyStats>,
  /// Credits by model.
  pub(super) model_usage:      HashMap<String, f64>,
  /// Sessions by model.
  pub(super) model_sessions:   HashMap<String, u64>,
  /// Session counts by interaction mode.
  pub(super) session_types:    HashMap<String, u64>,
  /// Session counts by agent or permission mode.
  pub(super) autonomy_modes:   HashMap<String, u64>,
  /// Projects sorted by descending cost.
  pub(super) workspaces:       Vec<WorkspaceStat>,
  /// Totals for each source, including empty ones.
  pub(super) source_stats:     HashMap<Source, SourceStat>,
}

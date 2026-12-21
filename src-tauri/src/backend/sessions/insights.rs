//! Preserve measured usage and provenance independently of the conversation text.

use std::collections::HashMap;
use std::collections::HashSet;

use serde::Serialize;
use serde_json::Value;

use super::cli::parse_iso_ms;
use super::entries;
use super::text_field;
use super::types::HistoryMsg;
use crate::backend::analysis::ToolState;

/// Read a time from a legacy event, an IDE message, or a unified envelope.
pub(in crate::backend) fn timestamp(record: &Value) -> Option<i64> {
  let time = record
    .get("timestamp")
    .or_else(|| record.pointer("/data/meta/timestamp"))
    .or_else(|| record.get("startTime"))?;
  if let Some(raw) = time.as_str() {
    let instant = parse_iso_ms(raw);
    return (instant > 0).then_some(instant);
  }
  let millis = time.as_i64()?;
  if record.pointer("/data/meta/timestamp").is_some() {
    millis.checked_mul(1000)
  } else {
    Some(millis)
  }
}

/// Recognize singular and plural credit units.
pub(super) const fn is_credit(unit: &str) -> bool {
  unit.eq_ignore_ascii_case("credit") || unit.eq_ignore_ascii_case("credits")
}

/// Older records omit the unit on a credit charge.
pub(super) fn credit(record: &Value) -> Option<f64> {
  if record.get("unit").is_some_and(|unit| !unit.as_str().is_some_and(is_credit)) {
    return None;
  }
  record.get("usage").or_else(|| record.get("value"))?.as_f64()
}

/// Preserve an absent measurement and an explicit zero as distinct values.
fn amount(record: &Value, keys: &[&str]) -> Option<u64> {
  keys.iter().find_map(|key| record.get(key)?.as_u64())
}

/// Only explicit approval policies determine the displayed permission.
fn policy(record: &Value) -> Option<&'static str> {
  let raw = ["permissionMode", "permission_mode", "autonomyMode", "approvalMode"]
    .iter()
    .find_map(|key| text_field(record, key))
    .or_else(|| record.as_str())?;
  match raw.to_ascii_lowercase().replace(['-', '_', ' '], "").as_str() {
    "auto" | "approveforme" | "trustall" | "yolo" => Some("Auto"),
    "acceptedits" | "acceptfilechanges" | "autopilot" => Some("Accept edits"),
    "manual" | "supervised" | "alwaysask" => Some("Manual"),
    _ => None,
  }
}

/// A locally aggregated operation. Arguments and output stay in the transcript.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::backend) struct Operation {
  /// Tool name as reported by the agent.
  name:        String,
  /// Completed, failed, or unresolved status.
  state:       String,
  /// Coarse failure class.
  error:       Option<String>,
  /// Duration recorded by the source.
  duration_ms: Option<i64>,
  /// The same command has already appeared in this session.
  repeated:    bool,
}

/// Optional token counters. Cached and reasoning tokens can be subsets of input and output.
#[derive(Debug, Default, Clone, Copy, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::backend) struct Tokens {
  /// Inclusive prompt tokens.
  input:       Option<u64>,
  /// Inclusive response tokens.
  output:      Option<u64>,
  /// Input served from cache.
  cached:      Option<u64>,
  /// Input written to cache.
  cache_write: Option<u64>,
  /// Reported reasoning tokens.
  reasoning:   Option<u64>,
  /// Explicit total when a source omits the breakdown.
  total:       Option<u64>,
  /// At least one component was estimated.
  estimated:   bool,
}

impl Tokens {
  /// Combine independent request counters without turning missing fields into zeroes.
  fn combine(self, other: Self) -> Self {
    let add = |left: Option<u64>, right: Option<u64>| left.into_iter().chain(right).reduce(u64::saturating_add);
    Self {
      input:       add(self.input, other.input),
      output:      add(self.output, other.output),
      cached:      add(self.cached, other.cached),
      cache_write: add(self.cache_write, other.cache_write),
      reasoning:   add(self.reasoning, other.reasoning),
      total:       add(self.total, other.total),
      estimated:   self.estimated || other.estimated,
    }
  }

  /// Read optional counters from a session turn or an execution usage summary.
  fn read(record: &Value) -> Option<Self> {
    let cached = amount(record, &[
      "cachedInputTokens", "cacheReadInputTokens", "cache_read_input_tokens", "cached_input_tokens",
    ]);
    let cache_write = amount(record, &[
      "cacheWriteTokens", "cacheCreationInputTokens", "cache_creation_input_tokens", "cacheWriteInputTokens",
    ]);
    let input = amount(record, &[
      "inputTokens", "input_tokens", "promptTokens", "inputTokenCount", "input_token_count",
    ]);
    let output = amount(record, &[
      "outputTokens", "output_tokens", "completionTokens", "outputTokenCount", "output_token_count",
    ]);
    let total = amount(record, &["totalTokens", "total_tokens"])
      .or_else(|| input?.checked_add(output?))
      .or_else(|| match text_field(record, "unit")? {
        "tokens" | "token" => amount(record, &["usage", "value"]),
        _ => None,
      });
    let reasoning = amount(record, &["reasoningTokens", "reasoningOutputTokens", "reasoning_output_tokens"]);
    if [input, output, cached, cache_write, reasoning, total]
      .iter()
      .all(Option::is_none)
    {
      return None;
    }
    Some(Self {
      input,
      output,
      cached,
      cache_write,
      reasoning,
      total,
      estimated: ["tokensEstimated", "inputEstimated", "outputEstimated"]
        .iter()
        .any(|key| record.get(key).and_then(Value::as_bool) == Some(true)),
    })
  }
}

/// An observation on the session timeline. Missing times use the session activity date in the UI.
#[derive(Debug, Default, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::backend) struct Sample {
  /// Event time in milliseconds.
  pub at:                Option<i64>,
  /// Position of the corresponding message.
  pub message:           Option<usize>,
  /// This message came from the user.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub prompt:            Option<bool>,
  /// Inclusive counters for this execution.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub tokens:            Option<Tokens>,
  /// Kiro charges, independent of token counts.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub credits:           Option<f64>,
  /// The source estimated the charge.
  pub credits_estimated: bool,
  /// Context occupancy in percent.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub context:           Option<f64>,
  /// Estimated occupancy.
  pub context_estimated: bool,
  /// Explicit permission change.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub permission:        Option<String>,
  /// Estimated throughput is not a billed input or output counter.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub stream_estimate:   Option<u64>,
  /// Model recorded on the turn.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub model:             Option<String>,
  /// Recorded execution time.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub duration_ms:       Option<i64>,
  /// Context compactions.
  pub compactions:       u64,
  /// Context resets.
  pub context_resets:    u64,
  /// Number of executions.
  pub turns:             u64,
  /// Tool calls made by this message.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub tools:             Vec<Operation>,
  /// ID used to associate later measurements with their turn.
  #[serde(skip)]
  pub execution:         Option<String>,
}

impl Sample {
  /// Keep token counters on the turn even when its credit record arrives later.
  pub(super) fn meter(&mut self, record: &Value, charges: &[Value]) {
    let mut amounts = charges.iter().filter_map(credit).peekable();
    if amounts.peek().is_some() {
      self.credits = Some(self.credits.into_iter().chain(amounts).sum());
    }
    self.stream_estimate = record.pointer("/throughput/estimatedTokens").and_then(Value::as_u64);
    self.context = record
      .pointer("/contextBreakdown/window/usagePercentage")
      .and_then(Value::as_f64)
      .or(self.context);
    self.permission = policy(record).map(str::to_owned).or_else(|| self.permission.take());
    let counters =
      Tokens::read(record.get("tokenUsage").unwrap_or(record)).or_else(|| charges.iter().filter_map(Tokens::read).reduce(Tokens::combine));
    self.tokens = self.tokens.take().into_iter().chain(counters).reduce(Tokens::combine);
    self.credits_estimated = record.get("creditsEstimated").and_then(Value::as_bool) == Some(true);
    self.context_estimated = record.get("contextEstimated").and_then(Value::as_bool) == Some(true);
    self.duration_ms = record.get("elapsedTime").and_then(Value::as_i64).or(self.duration_ms);
  }
}

/// The same measurements feed sidebar sorting, the dashboard, and the session view.
#[derive(Debug, Default, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::backend) struct Facts {
  /// Earliest recorded session time.
  pub created:     i64,
  /// Originating tool, independent of storage format.
  pub agent:       String,
  /// Custom agent configuration.
  pub profile:     String,
  /// Interaction style such as vibe or spec.
  pub interaction: String,
  /// Initial permission policy.
  pub permission:  String,
  /// Explicit source status when present.
  pub status:      String,
  /// Messages and usage in time order.
  pub samples:     Vec<Sample>,
  /// Count of malformed or interrupted source records.
  pub unreadable:  u64,
}

impl Facts {
  /// Sum only measured totals. Cache and reasoning counters remain breakdowns.
  pub(in crate::backend) fn total_tokens(&self) -> Option<u64> {
    self
      .samples
      .iter()
      .filter_map(|sample| sample.tokens.as_ref()?.total)
      .reduce(u64::saturating_add)
  }

  /// Keep policy changes distinct from agent and model selections.
  pub(in crate::backend) fn mode(&self) -> String {
    let mut modes: HashSet<_> = self.samples.iter().filter_map(|sample| sample.permission.as_deref()).collect();
    if self.permission != "Unknown" && !self.permission.is_empty() {
      modes.extend([self.permission.as_str()]);
    }
    if modes.len() > 1 {
      "Mixed".into()
    } else {
      modes.into_iter().next().unwrap_or("Unknown").into()
    }
  }

  /// Read provenance from both sidecar formats and IDE records.
  pub(super) fn header(record: &Value, created: i64) -> Self {
    let state = record.get("session_state").unwrap_or(record);
    let agent_name = text_field(state, "agent_name")
      .or_else(|| text_field(record, "agentName"))
      .unwrap_or_default();
    let permission = policy(record).or_else(|| policy(state)).or_else(|| {
      record
        .get("autopilot")
        .and_then(Value::as_bool)
        .map(|enabled| if enabled { "Accept edits" } else { "Manual" })
    });
    let mut facts = Self {
      created,
      agent: text_field(record, "agent")
        .or_else(|| (!agent_name.is_empty()).then_some(agent_name))
        .unwrap_or("Kiro")
        .to_owned(),
      profile: agent_name.to_owned(),
      interaction: text_field(record, "agentMode")
        .or_else(|| text_field(record, "sessionType"))
        .unwrap_or_default()
        .to_owned(),
      permission: permission.unwrap_or("Unknown").to_owned(),
      status: text_field(record, "status").unwrap_or_default().to_owned(),
      ..Self::default()
    };
    for turn in entries(state.get("conversation_metadata").unwrap_or(&Value::Null), "user_turn_metadatas") {
      let start = text_field(turn, "start_timestamp").map(parse_iso_ms).filter(|time| *time > 0);
      let end = text_field(turn, "end_timestamp").map(parse_iso_ms).filter(|time| *time > 0);
      let mut sample = Sample {
        at: start.or(end),
        turns: 1,
        context: turn.get("context_usage_percentage").and_then(Value::as_f64),
        model: text_field(turn, "model").map(str::to_owned),
        duration_ms: turn
          .pointer("/turn_duration/secs")
          .and_then(Value::as_i64)
          .and_then(|seconds| seconds.checked_mul(1000))
          .and_then(|millis| {
            millis.checked_add(
              turn
                .pointer("/turn_duration/nanos")
                .and_then(Value::as_i64)
                .unwrap_or_default()
                .div_euclid(1_000_000),
            )
          })
          .or_else(|| start.zip(end).map(|(begin, finish)| finish.saturating_sub(begin).max(0))),
        ..Sample::default()
      };
      sample.meter(turn, entries(turn, "metering_usage"));
      facts.samples.push(sample);
    }
    facts
  }

  /// Attach each turn to its first reply and flag repeated commands.
  pub(super) fn finish(&mut self, history: &[HistoryMsg]) {
    let mut commands = HashSet::new();
    let mut positions = HashMap::new();
    let mut replies = Vec::new();
    for (index, message) in history.iter().enumerate() {
      if message.role == "assistant" {
        replies.push(index);
      }
      if let Some(ref id) = message.execution_id {
        let _first = positions.entry(id).or_insert(index);
      }
      let mut sample = Sample {
        at: message.at,
        message: Some(index),
        prompt: (message.role == "user").then_some(true),
        ..Sample::default()
      };
      for action in &message.actions {
        let (state, error) = match ToolState::from(action) {
          ToolState::Success => ("success", None),
          ToolState::Error(category) => ("error", Some(category)),
          ToolState::Pending => ("pending", None),
          ToolState::Unknown => ("unknown", None),
        };
        let repeated = action
          .input
          .as_ref()
          .and_then(|input| text_field(input, "command").or_else(|| text_field(input, "cmd")))
          .is_some_and(|cmd| !commands.insert(cmd));
        sample.tools.push(Operation {
          name: action.raw_tool_name.as_ref().unwrap_or(&action.kind).clone(),
          state: state.into(),
          error: error.map(str::to_owned),
          duration_ms: action.duration_ms,
          repeated,
        });
      }
      self.samples.push(sample);
    }
    let mut replies_by_turn = replies.into_iter();
    for sample in &mut self.samples {
      if sample.message.is_none() && sample.turns > 0 {
        let next_reply = replies_by_turn.next();
        sample.message = sample.execution.as_ref().map_or(next_reply, |id| positions.get(id).copied());
        sample.at = sample.at.or_else(|| history.get(sample.message?)?.at);
      }
    }
    self.samples.sort_by_key(|sample| sample.at);
  }
}

/// Keep a separate execution index while replaying a unified trace.
pub(super) struct Events<'a> {
  /// Parsed header and accumulated observations.
  facts:   &'a mut Facts,
  /// Execution positions in the timeline.
  indices: HashMap<String, usize>,
}

impl<'a> Events<'a> {
  /// Index executions as they arrive.
  #[allow(clippy::single_call_fn, reason = "Build the execution index once per trace.")]
  pub(super) fn new(facts: &'a mut Facts) -> Self {
    Self {
      facts,
      indices: HashMap::new(),
    }
  }

  /// Record only usage, policy, context, and turn events.
  pub(super) fn record(&mut self, payload: &Value, at: Option<i64>) {
    let kind = text_field(payload, "type").unwrap_or_default();
    let key = text_field(payload, "key")
      .or_else(|| text_field(payload, "category"))
      .unwrap_or(kind);
    let mut sample = Sample {
      at,
      ..Sample::default()
    };
    if matches!(kind, "turn_start" | "usage_summary" | "turn_end") || key == "contextUsage" {
      let id = text_field(payload, "executionId").unwrap_or_default();
      if kind == "turn_start" && id.is_empty() {
        let _prior = self.indices.remove(id);
      }
      let position = *self.indices.entry(id.to_owned()).or_insert_with(|| {
        self.facts.samples.push(Sample {
          execution: (!id.is_empty()).then(|| id.to_owned()),
          ..Sample::default()
        });
        self.facts.samples.len().saturating_sub(1)
      });
      let Some(turn) = self.facts.samples.get_mut(position) else { return };
      turn.at = turn.at.or(at);
      if kind == "turn_start" {
        turn.turns = 1;
        turn.permission = policy(payload).map(str::to_owned).or_else(|| turn.permission.take());
        turn.model = turn.model.take().or_else(|| text_field(payload, "modelId").map(str::to_owned));
      } else if kind == "usage_summary" {
        turn.turns = 1;
        turn.meter(payload, entries(payload, "promptTurnSummaries"));
      } else if key == "contextUsage" {
        turn.context = payload.pointer("/value/usagePercentage").and_then(Value::as_f64);
      } else {
        turn.duration_ms = turn.duration_ms.or_else(|| at?.checked_sub(turn.at?).filter(|ms| *ms >= 0));
      }
      return;
    }
    match key {
      "permissionMode" | "permission_mode" | "autonomyMode" | "permission_change" => {
        sample.permission = payload
          .get("value")
          .and_then(policy)
          .or_else(|| policy(payload))
          .map(str::to_owned);
      }
      "tombstone" if text_field(payload, "kind") == Some("summarization") => sample.compactions = 1,
      "mode_change" => sample.permission = payload.get("toMode").and_then(policy).map(str::to_owned),
      "compaction" | "context_compaction" | "contextCompaction" | "summarization_completed" => sample.compactions = 1,
      "context_reset" | "contextReset" => sample.context_resets = 1,
      _ => return,
    }
    self.facts.samples.push(sample);
  }
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;
  use crate::backend::sessions::types::Action;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;

  #[test]
  fn timestamps_keep_the_units_of_each_session_format() -> TestResult {
    for (record, expected) in [
      (json!({"timestamp":"1970-01-01T01:00:02.125+01:00"}), Some(2125)),
      (json!({"timestamp":"invalid"}), None),
      (json!({"timestamp":2125}), Some(2125)),
      (json!({"data":{"meta":{"timestamp":2}}}), Some(2000)),
      (json!({"startTime":125}), Some(125)),
    ] {
      equal(timestamp(&record), expected)?;
    }
    Ok(())
  }

  #[test]
  fn permissions_never_come_from_an_agent_name_or_interaction_mode() -> TestResult {
    for (record, expected) in [
      (json!({"agentMode":"vibe","agentName":"auto"}), "Unknown"),
      (json!({"agentMode":"Review","autopilot":true}), "Accept edits"),
      (json!({"permissionMode":"acceptEdits"}), "Accept edits"),
      (json!({"autonomyMode":"Supervised"}), "Manual"),
      (json!({"permissionMode":"approve-for-me","autopilot":false}), "Auto"),
      (json!({"session_state":{"agent_name":"custom"}}), "Unknown"),
    ] {
      equal(Facts::header(&record, 1).permission, expected)?;
    }
    Ok(())
  }

  #[test]
  fn only_distinct_known_policies_make_the_permission_mixed() -> TestResult {
    let mut facts = Facts::header(&json!({"agentName":"reviewer","status":"running"}), 100);
    equal(
      (facts.agent.as_str(), facts.profile.as_str(), facts.status.as_str()),
      ("reviewer", "reviewer", "running"),
    )?;
    equal(facts.mode(), "Unknown")?;
    for mode in ["auto", "approve-for-me"] {
      Events::new(&mut facts).record(&json!({"type":"permission_change","value":mode}), Some(105));
      equal(facts.mode(), "Auto")?;
    }
    facts.permission = "Manual".into();
    equal(facts.mode(), "Mixed")?;
    let default_agent = Facts::header(&json!({"autopilot":false}), 1);
    equal(default_agent.agent.as_str(), "Kiro")?;
    equal(default_agent.mode(), "Manual")
  }

  #[test]
  fn legacy_turns_use_a_valid_end_time_when_the_start_is_unreadable() -> TestResult {
    let facts = Facts::header(
      &json!({"session_state":{"conversation_metadata":{"user_turn_metadatas":[
        {"start_timestamp":"invalid","end_timestamp":"1970-01-01T00:00:03Z","model":"small","context_usage_percentage":18.5},
        {"start_timestamp":"1970-01-01T00:00:04Z","end_timestamp":"invalid"}
      ]}}}),
      1,
    );
    let [ref first, ref last] = *facts.samples.as_slice() else {
      return Err("expected two legacy turns".into());
    };
    equal(
      (first.at, first.turns, first.model.as_deref(), first.context),
      (Some(3000), 1, Some("small"), Some(18.5)),
    )?;
    equal((first.duration_ms, last.at, last.duration_ms), (None, Some(4000), None))
  }

  #[test]
  fn a_legacy_turn_separates_usage_units_and_keeps_zero_cache_reads() -> TestResult {
    let header = json!({"session_state":{"agent_name":"custom","conversation_metadata":{"user_turn_metadatas":[{
      "start_timestamp":"2026-01-01T00:00:00Z","end_timestamp":"2026-01-01T00:00:04Z",
      "metering_usage":[{"unit":"credit","value":0.75},{"unit":"other","value":15}],
      "input_tokens":100,"output_tokens":20,"cached_input_tokens":0,"reasoning_output_tokens":7
    }]}}});
    let facts = Facts::header(&header, 0);
    let turn = facts.samples.first().ok_or("missing turn")?;
    let tokens = turn.tokens.as_ref().ok_or("missing counters")?;
    equal(
      (tokens.total, tokens.cached, tokens.reasoning, tokens.cache_write),
      (Some(120), Some(0), Some(7), None),
    )?;
    equal((turn.credits, turn.duration_ms), (Some(0.75), Some(4000)))?;
    equal(
      (tokens.estimated, turn.credits_estimated, turn.context_estimated),
      (false, false, false),
    )?;
    equal(facts.total_tokens(), Some(120))
  }

  #[test]
  fn token_meters_add_totals_and_preserve_estimates_independently_of_charges() -> TestResult {
    let mut facts = Facts::default();
    let mut stream = Events::new(&mut facts);
    stream.record(
      &json!({
        "type":"usage_summary","executionId":"a","creditsEstimated":true,"contextEstimated":true,
        "contextBreakdown":{"window":{"usagePercentage":25}},
        "promptTurnSummaries":[
          {"unit":"tokens","usage":65,"tokensEstimated":true},
          {"unit":"token","value":15},
          {"unit":"credits","usage":1.25}
        ]
      }),
      Some(100),
    );
    stream.record(
      &json!({"type":"usage_summary","executionId":"b","tokenUsage":{"inputTokens":12,"outputTokens":3}}),
      Some(200),
    );
    let first = facts.samples.first().ok_or("missing token meters")?;
    let tokens = first.tokens.ok_or("missing token total")?;
    equal((tokens.total, tokens.estimated, first.credits), (Some(80), true, Some(1.25)))?;
    equal((first.credits_estimated, first.context_estimated), (true, true))?;
    equal(facts.total_tokens(), Some(95))
  }

  #[test]
  fn timeline_keeps_message_times_and_marks_only_repeated_commands() -> TestResult {
    let mut facts = Facts::default();
    let history = ["user", "assistant", "assistant"]
      .into_iter()
      .zip([100, 101, 102])
      .map(|(role, at)| {
        let mut message = HistoryMsg {
          role: role.into(),
          at: Some(at),
          ..HistoryMsg::default()
        };
        if role == "assistant" {
          message.extend_actions([Action {
            kind: "shell".into(),
            input: Some(json!({"command":"build"})),
            ..Action::default()
          }]);
        }
        message
      })
      .collect::<Vec<_>>();
    let mut stream = Events::new(&mut facts);
    stream.record(&json!({"type":"compaction"}), Some(99));
    for _ in 0..2 {
      stream.record(&json!({"type":"turn_start"}), None);
    }
    facts.finish(&history);
    let summary: Vec<_> = facts
      .samples
      .iter()
      .map(|sample| (sample.at, sample.message, sample.turns))
      .collect();
    equal(summary, [
      (Some(99), None, 0),
      (Some(100), Some(0), 0),
      (Some(101), Some(1), 1),
      (Some(101), Some(1), 0),
      (Some(102), Some(2), 1),
      (Some(102), Some(2), 0),
    ])?;
    equal(
      facts
        .samples
        .iter()
        .flat_map(|sample| &sample.tools)
        .map(|operation| operation.repeated)
        .collect::<Vec<_>>(),
      [false, true],
    )
  }

  #[test]
  fn execution_ids_attach_out_of_order_usage_to_the_right_reply() -> TestResult {
    let mut facts = Facts::default();
    let mut stream = Events::new(&mut facts);
    for id in ["b", "a"] {
      stream.record(&json!({"type":"usage_summary","executionId":id,"totalTokens":12}), None);
    }
    let history = [("a", 10), ("b", 20)].map(|(id, at)| HistoryMsg {
      role: "assistant".into(),
      execution_id: Some(id.into()),
      at: Some(at),
      ..HistoryMsg::default()
    });
    facts.finish(&history);
    let turns = facts
      .samples
      .iter()
      .filter(|sample| sample.tokens.is_some())
      .map(|sample| (sample.execution.as_deref(), sample.message, sample.at))
      .collect::<Vec<_>>();
    equal(turns, [(Some("a"), Some(0), Some(10)), (Some("b"), Some(1), Some(20))])
  }

  #[test]
  fn anonymous_turns_keep_their_own_context_and_nonnegative_duration() -> TestResult {
    let mut facts = Facts::default();
    let mut stream = Events::new(&mut facts);
    for (start, end, percent) in [(100, 140, 10), (200, 199, 30)] {
      stream.record(&json!({"type":"turn_start"}), Some(start));
      stream.record(
        &json!({"type":"session_metadata","key":"contextUsage","value":{"usagePercentage":percent}}),
        Some(start),
      );
      stream.record(&json!({"type":"turn_end"}), Some(end));
    }
    let [ref first, ref last] = *facts.samples.as_slice() else {
      return Err("expected two anonymous turns".into());
    };
    equal((first.at, first.context, first.duration_ms), (Some(100), Some(10.0), Some(40)))?;
    equal((last.at, last.context, last.duration_ms), (Some(200), Some(30.0), None))
  }

  #[test]
  fn context_events_keep_their_times_and_ignore_unrelated_tombstones() -> TestResult {
    let mut facts = Facts::default();
    let mut stream = Events::new(&mut facts);
    for (at, event) in [
      (10, json!({"type":"tombstone","kind":"removed"})),
      (20, json!({"type":"context_compaction"})),
      (30, json!({"type":"context_reset"})),
      (40, json!({"type":"session_metadata","key":"permissionMode","value":"acceptEdits"})),
    ] {
      stream.record(&event, Some(at));
    }
    let events = facts
      .samples
      .iter()
      .map(|sample| (sample.at, sample.compactions, sample.context_resets, sample.permission.as_deref()))
      .collect::<Vec<_>>();
    equal(events, [
      (Some(20), 1, 0, None),
      (Some(30), 0, 1, None),
      (Some(40), 0, 0, Some("Accept edits")),
    ])?;
    equal(facts.total_tokens(), None)
  }

  #[test]
  fn unified_stream_estimates_and_compaction_are_independent_of_credits() -> TestResult {
    let mut facts = Facts::default();
    let mut stream = Events::new(&mut facts);
    for (time, payload) in [
      (100, json!({"type":"turn_start","executionId":"reply"})),
      (
        140,
        json!({"type":"usage_summary","executionId":"reply","throughput":{"estimatedTokens":55},"elapsedTime":40,
        "contextBreakdown":{"window":{"usagePercentage":22.5}},"promptTurnSummaries":[{"unit":"credit","usage":1.5},{"unit":"other","usage":120}]}),
      ),
      (145, json!({"type":"tombstone","kind":"summarization"})),
      (150, json!({"type":"mode_change","toMode":"supervised"})),
    ] {
      stream.record(&payload, Some(time));
    }
    let [ref turn, ref compact, ref permission] = *facts.samples.as_slice() else {
      return Err("unexpected timeline".into());
    };
    equal((turn.at, turn.duration_ms, turn.context), (Some(100), Some(40), Some(22.5)))?;
    equal(
      (turn.stream_estimate, turn.tokens.is_none(), turn.credits),
      (Some(55), true, Some(1.5)),
    )?;
    equal((compact.compactions, permission.permission.as_deref()), (1, Some("Manual")))
  }
}

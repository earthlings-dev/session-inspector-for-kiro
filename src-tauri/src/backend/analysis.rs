//! Summarize session activity without exposing tool inputs or outputs.
//! Only the prompt tool returns message text, and only for the user's own messages.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::collections::HashSet;
use std::iter::once;

use chrono::DateTime;
use chrono::Utc;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

pub(super) mod orchestrator;
pub(super) mod store;

use crate::backend::parallel;
use crate::backend::sessions::accrue;
use crate::backend::sessions::catalog;
use crate::backend::sessions::cli::get_cli_session;
use crate::backend::sessions::count;
use crate::backend::sessions::ide::get_ide_session;
use crate::backend::sessions::live;
use crate::backend::sessions::paths::Paths;
use crate::backend::sessions::types::Action;
use crate::backend::sessions::types::SessionDetail;

/// The desktop freezes the allowed workspace and session pairs when the user starts a report.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Selection {
  /// Inclusive start time.
  pub from:           i64,
  /// Exclusive end time.
  pub to:             i64,
  /// Display name of the reporting period.
  pub label:          String,
  /// Original workspace and session identities.
  pub sessions:       BTreeMap<String, String>,
  /// Result categories excluded by the desktop at the start of the analysis.
  #[serde(default, rename = "hiddenResults")]
  pub hidden_results: Vec<String>,
}

impl Selection {
  /// Apply the same scope to both aggregate tools and direct prompt requests.
  pub(super) fn read(&self, paths: &Paths, id: &str) -> Result<SessionDetail, String> {
    let workspace = self.sessions.get(id).ok_or("Session outside this analysis")?;
    let snapshot = catalog::get(paths);
    let mut detail = live::detail(paths, &snapshot, workspace, id)?;
    let activity = snapshot
      .find(id)
      .map_or(detail.facts.created, super::sessions::cli::CliSessionMeta::activity);
    let includes = |time: Option<i64>| (self.from..self.to).contains(&time.unwrap_or(activity));
    detail.facts.samples.retain(|sample| includes(sample.at));
    detail.history.retain(|msg| includes(msg.at));
    if !self.hidden_results.is_empty() {
      for message in &mut detail.history {
        message.actions.retain(|action| self.includes_action(action));
      }
    }
    detail.total_cost = detail.facts.samples.iter().filter_map(|sample| sample.credits).sum();
    detail.duration_ms = Some(
      detail
        .facts
        .samples
        .iter()
        .filter_map(|sample| sample.duration_ms)
        .fold(0_i64, i64::saturating_add),
    );
    detail.message_count = detail.history.len();
    detail.context_usage = detail
      .facts
      .samples
      .iter()
      .rev()
      .find_map(|sample| sample.context)
      .unwrap_or_default();
    Ok(detail)
  }

  /// Scope local calculations before giving the analyst any summary.
  pub(super) fn stats(&self, paths: &Paths) -> Vec<SessionStats> {
    let ids: Vec<_> = self.sessions.keys().collect();
    parallel::map(&ids, |id| {
      let detail = self.read(paths, id).ok()?;
      let at = detail
        .facts
        .samples
        .iter()
        .filter_map(|sample| sample.at)
        .max()
        .unwrap_or(detail.facts.created);
      Some(SessionStats::summarize(&detail, at))
    })
    .into_iter()
    .flatten()
    .collect()
  }

  /// Tool search and report generation share the same recorded result categories.
  pub(super) fn includes_action(&self, action: &Action) -> bool {
    if self.hidden_results.is_empty() {
      return true;
    }
    let category = ToolState::from(action).label();
    !self.hidden_results.iter().any(|hidden| hidden == category)
  }

  /// Keep the seed and MCP overview on the same interval.
  pub(super) fn overview(&self, paths: &Paths) -> Overview {
    let overview = Overview {
      window: self.label.clone(),
      from: iso(self.from),
      to: iso(self.to),
      total_sessions: count(self.sessions.len()),
      ..Overview::default()
    };
    combine(overview, self.stats(paths).into_iter())
  }
}

/// Rolling period selected in the desktop app or on the command line.
#[derive(Debug, Clone, Copy)]
pub(super) enum Window {
  /// Most recent 24 hours.
  Day,
  /// Most recent seven days.
  Week,
  /// Most recent 30 days.
  Month,
}

impl Window {
  /// Accept the UI labels and CLI abbreviations.
  pub(super) fn parse(input: &str) -> Option<Self> {
    match input.trim().to_ascii_lowercase().as_str() {
      "day" | "1d" | "today" => Some(Self::Day),
      "week" | "7d" => Some(Self::Week),
      "month" | "30d" => Some(Self::Month),
      _ => None,
    }
  }

  /// Canonical label for the report and its metadata.
  pub(super) const fn as_str(self) -> &'static str {
    match self {
      Self::Day => "day",
      Self::Week => "week",
      Self::Month => "month",
    }
  }

  /// Use elapsed days so daylight saving changes do not move the cutoff.
  const fn cutoff(self, now: i64) -> i64 {
    let days: i64 = match self {
      Self::Day => 1,
      Self::Week => 7,
      Self::Month => 30,
    };
    now.saturating_sub(days.saturating_mul(86_400_000))
  }
}

/// Format a Unix timestamp for the report.
fn iso(millis: i64) -> String {
  DateTime::<Utc>::from_timestamp_millis(millis).map_or_else(String::new, |timestamp| timestamp.to_rfc3339())
}

/// A session header inside the selected time window.
#[derive(Clone, Copy)]
struct Located<'a> {
  /// Id used to load the full transcript.
  session_id:   &'a str,
  /// Encoded workspace directory for IDE sessions.
  workspace_id: Option<&'a str>,
  /// Activity time in Unix milliseconds.
  activity:     i64,
}

/// Select session headers before reading large transcripts.
fn located_since(snapshot: &catalog::Catalog, cutoff: i64) -> Vec<Located<'_>> {
  let mut selected = Vec::new();
  for metadata in snapshot.distinct() {
    let activity = metadata.activity();
    if activity >= cutoff {
      selected.push(Located {
        session_id: &metadata.session_id,
        workspace_id: None,
        activity,
      });
    }
  }
  for workspace in &snapshot.ide {
    let directory = workspace.id.strip_prefix("ide:").unwrap_or(&workspace.id);
    for header in &workspace.sessions {
      if header.date >= cutoff {
        selected.push(Located {
          session_id:   &header.id,
          workspace_id: Some(directory),
          activity:     header.date,
        });
      }
    }
  }
  selected
}

/// Read the transcript using the format selected during the header scan.
fn summarize(paths: &Paths, snapshot: &catalog::Catalog, headers: &[Located<'_>]) -> impl Iterator<Item = Option<SessionStats>> {
  let (groups, tail) = headers.as_chunks::<512>();
  groups
    .iter()
    .map(<[_; 512]>::as_slice)
    .chain(once(tail))
    .flat_map(move |group| {
      parallel::map(group, |header| {
        let detail = header
          .workspace_id
          .map_or_else(
            || get_cli_session(paths, snapshot, header.session_id),
            |directory| get_ide_session(paths, directory, header.session_id),
          )
          .ok()?;
        Some(SessionStats::summarize(&detail, header.activity))
      })
    })
}

/// Coarse action outcome shared by all storage formats.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ToolState {
  /// The action finished successfully.
  Success,
  /// Only the category can leave the local process.
  Error(&'static str),
  /// The action was still in progress.
  Pending,
  /// No recognizable status was recorded.
  Unknown,
}

impl From<&Action> for ToolState {
  fn from(action: &Action) -> Self {
    let state = action.state.as_deref().unwrap_or_default().to_lowercase();
    let contains = |words: &[&str]| words.iter().any(|&word| state.contains(word));
    if contains(&["error", "fail", "denied", "reject"]) {
      Self::Error(categorize_error(action.output.as_ref()))
    } else if contains(&["success", "complete", "done", "ok"]) {
      Self::Success
    } else if contains(&["pending", "running", "progress"]) {
      Self::Pending
    } else {
      Self::Unknown
    }
  }
}

impl ToolState {
  /// Stable result key used by the desktop and scoped tools.
  pub(super) const fn label(&self) -> &'static str {
    match *self {
      Self::Success => "success",
      Self::Error(class) => class,
      Self::Pending => "pending",
      Self::Unknown => "unknown",
    }
  }
}

/// Prefer structured exit codes to text matches. Return only a predefined category.
#[allow(
  clippy::single_call_fn,
  reason = "This classifier keeps raw tool output out of the report."
)]
fn categorize_error(output: Option<&Value>) -> &'static str {
  let Some(payload) = output else { return "other_error" };
  let nonzero = ["exit_status", "exitStatus", "exitCode", "exit_code"]
    .into_iter()
    .filter_map(|key| payload.get(key))
    .any(|code| code.as_i64().is_some_and(|status| status != 0) || code.as_str().is_some_and(|status| status != "0" && !status.is_empty()));
  if nonzero {
    return "nonzero_exit";
  }
  let text = payload.to_string().to_lowercase();
  let checks: &[(&str, &[&str])] = &[
    ("http_forbidden", &["403", "forbidden"]),
    ("http_unauthorized", &["401", "unauthorized", "credential"]),
    ("rate_limited", &["429", "rate limit", "too many requests"]),
    ("http_not_found", &["404"]),
    ("permission_denied", &["permission denied", "eacces", "operation not permitted"]),
    ("not_found", &["no such file", "enoent", "not found", "does not exist"]),
    ("timeout", &["timed out", "timeout", "deadline exceeded"]),
    ("connection_error", &["connection refused", "connection reset", "econnrefused"]),
    ("syntax_error", &["syntax error", "parse error", "unexpected token"]),
    ("already_exists", &["already exists", "eexist"]),
    ("no_match", &["no matches found", "no results", "pattern not found"]),
  ];
  for &(category, patterns) in checks {
    if patterns.iter().any(|&pattern| text.contains(pattern)) {
      return category;
    }
  }
  "other_error"
}

/// Tool calls grouped by outcome.
#[derive(Debug, Default, Serialize)]
struct ToolStat {
  /// Calls in all states.
  calls:   u64,
  /// Calls that completed successfully.
  success: u64,
  /// Failed or denied calls.
  error:   u64,
  /// Calls still in progress.
  pending: u64,
  /// Calls with no recognized status.
  unknown: u64,
}

/// Usage of one storage format in the selected window.
#[derive(Debug, Default, Serialize)]
struct SourceCount {
  /// Sessions whose transcripts were readable.
  sessions: u64,
  /// Assistant responses in those sessions.
  turns:    u64,
  /// Credits charged by Kiro.
  cost:     f64,
}

/// Summary sent to the analyst and returned by the overview tool.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Overview {
  /// Selected period.
  window: String,
  /// Earliest activity included.
  from: String,
  /// Time of the scan.
  to: String,
  /// Headers in the selected window.
  total_sessions: u64,
  /// Successfully loaded transcripts.
  analyzed_sessions: u64,
  /// Messages across loaded transcripts.
  total_messages: u64,
  /// Distinct UTC dates with activity.
  active_days: u64,
  /// Messages per day with activity.
  avg_messages_per_active_day: f64,
  /// Assistant responses.
  total_turns: u64,
  /// Credits spent on all sessions in scope.
  total_cost: f64,
  /// Combined duration reported by the session readers.
  total_duration_ms: i64,
  /// Tool invocations across all outcomes.
  tool_calls: u64,
  /// Failed or denied tool invocations.
  tool_failures: u64,
  /// Fraction of calls that failed.
  overall_failure_rate: f64,
  /// Usage by session format.
  by_source: BTreeMap<String, SourceCount>,
  /// Sessions per model.
  models: BTreeMap<String, u64>,
  /// Sessions by originating agent.
  agents: BTreeMap<String, u64>,
  /// Reported tokens across measured sessions.
  total_tokens: Option<u64>,
  /// Number of sessions with a reported total.
  token_sessions: u64,
  /// Sessions by recorded permission policy.
  autonomy_modes: BTreeMap<String, u64>,
  /// Outcomes by normalized tool name.
  tool_usage: BTreeMap<String, ToolStat>,
  /// Counts by coarse failure category.
  error_categories: BTreeMap<String, u64>,
  /// Mean context usage across readable sessions.
  context_usage_avg: f64,
  /// Greatest context usage reported by any session.
  context_usage_max: f64,
  /// Up to ten sessions ranked by failure count and then failure rate.
  notable_sessions: Vec<SessionRow>,
}

/// Transcript summary that excludes raw messages and tool arguments.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SessionRow {
  /// Session identifier for follow-up queries.
  id:               String,
  /// Display title.
  title:            String,
  /// Storage format.
  source:           &'static str,
  /// Short project name.
  workspace:        String,
  /// Activity timestamp in RFC 3339 format.
  date:             String,
  /// Assistant messages in this session.
  turns:            u64,
  /// Messages from all speakers.
  messages:         u64,
  /// Messages submitted by the user.
  user_messages:    u64,
  /// Agent name separate from permission policy.
  agent:            String,
  /// Permission policy in the selected interval.
  permission:       String,
  /// Reported tokens in this session.
  tokens:           Option<u64>,
  /// Session credits.
  cost:             f64,
  /// Elapsed or active time in milliseconds.
  duration_ms:      i64,
  /// Last context usage percentage.
  context_usage:    f64,
  /// Model selected for this session.
  model:            String,
  /// Calls across all tools.
  tool_calls:       u64,
  /// Calls with an error outcome.
  tool_failures:    u64,
  /// Fraction of tool calls that failed.
  failure_rate:     f64,
  /// The five most frequently used tools.
  top_tools:        Vec<ToolCount>,
  /// Failures grouped by category.
  error_categories: BTreeMap<String, u64>,
}

/// Counts shown in a session's most-used tools.
#[derive(Debug, Serialize)]
struct ToolCount {
  /// Normalized category.
  name:     String,
  /// Total invocations.
  calls:    u64,
  /// Failed invocations.
  failures: u64,
}

/// Detailed tool breakdown for the single-session MCP tool.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SessionStats {
  /// Fields shared with the session list.
  #[serde(flatten)]
  pub(super) row: SessionRow,
  /// All tool outcomes, including tools outside the top five.
  tool_usage:     BTreeMap<String, ToolStat>,
}

/// Convert both halves of a counter exactly before rounding the combined result to binary64.
fn report_number(counter: u64) -> f64 {
  let [high0, high1, high2, high3, low0, low1, low2, low3] = counter.to_be_bytes();
  let high = u32::from_be_bytes([high0, high1, high2, high3]);
  let low = u32::from_be_bytes([low0, low1, low2, low3]);
  f64::from(high).mul_add(4_294_967_296.0, f64::from(low))
}

/// Preserve the whole part of a count ratio and scale only its remainder.
fn rate(numerator: u64, denominator: u64) -> f64 {
  let Some(whole) = numerator.checked_div(denominator) else {
    return 0.0;
  };
  let fraction = numerator.checked_rem(denominator).unwrap_or_default();
  report_number(fraction).mul_add(report_number(denominator).recip(), report_number(whole))
}

/// Add occurrences to one category without overflowing the counter.
fn tally(totals: &mut BTreeMap<String, u64>, name: String, occurrences: u64) {
  let counter = totals.entry(name).or_default();
  *counter = counter.saturating_add(occurrences);
}

impl SessionStats {
  /// Reduce one transcript to counts and categories before releasing its contents.
  pub(super) fn summarize(detail: &SessionDetail, activity: i64) -> Self {
    let mut tool_usage = BTreeMap::<String, ToolStat>::new();
    let mut error_categories = BTreeMap::new();
    for action in detail.history.iter().flat_map(|message| &message.actions) {
      let name = if action.kind.is_empty() {
        "tool".to_owned()
      } else {
        action.kind.clone()
      };
      let stat = tool_usage.entry(name).or_default();
      stat.calls = stat.calls.saturating_add(1);
      let outcome = match ToolState::from(action) {
        ToolState::Success => &mut stat.success,
        ToolState::Error(category) => {
          tally(&mut error_categories, category.to_owned(), 1);
          &mut stat.error
        }
        ToolState::Pending => &mut stat.pending,
        ToolState::Unknown => &mut stat.unknown,
      };
      *outcome = outcome.saturating_add(1);
    }
    let mut top_tools: Vec<_> = tool_usage
      .iter()
      .map(|(name, stat)| ToolCount {
        name:     name.clone(),
        calls:    stat.calls,
        failures: stat.error,
      })
      .collect();
    let tool_calls = top_tools.iter().map(|tool| tool.calls).fold(0, u64::saturating_add);
    let tool_failures = top_tools.iter().map(|tool| tool.failures).fold(0, u64::saturating_add);
    top_tools.sort_by_key(|tool| Reverse(tool.calls));
    top_tools.truncate(5);
    let messages_by = |role: &str| count(detail.history.iter().filter(|message| message.role == role).count());
    let row = SessionRow {
      id: detail.session_id.clone(),
      title: detail.title.clone(),
      source: detail.source.as_str(),
      workspace: detail
        .workspace_path
        .rsplit('/')
        .find(|segment| !segment.is_empty())
        .unwrap_or(&detail.workspace_path)
        .to_owned(),
      date: iso(activity),
      turns: messages_by("assistant"),
      messages: count(detail.message_count),
      user_messages: messages_by("user"),
      agent: detail.facts.agent.clone(),
      permission: detail.facts.mode(),
      tokens: detail.facts.total_tokens(),
      cost: detail.total_cost,
      duration_ms: detail.duration_ms.unwrap_or_default(),
      context_usage: detail.context_usage,
      model: detail.model.clone(),
      tool_calls,
      tool_failures,
      failure_rate: rate(tool_failures, tool_calls),
      top_tools,
      error_categories,
    };
    Self {
      row,
      tool_usage,
    }
  }
}

/// Build the same overview for inline reports and MCP requests.
pub(super) fn compute_overview(paths: &Paths, window: Window) -> Overview {
  let now = Utc::now().timestamp_millis();
  let cutoff = window.cutoff(now);
  let snapshot = catalog::get(paths);
  let headers = located_since(&snapshot, cutoff);
  let overview = Overview {
    window: window.as_str().to_owned(),
    from: iso(cutoff),
    to: iso(now),
    total_sessions: count(headers.len()),
    ..Overview::default()
  };
  combine(overview, summarize(paths, &snapshot, &headers).flatten())
}

/// Apply the same accounting to CLI windows and desktop selections.
fn combine(mut overview: Overview, summaries: impl Iterator<Item = SessionStats>) -> Overview {
  let mut days = HashSet::new();
  let mut samples = Vec::new();
  let mut rows = Vec::new();
  for session_stats in summaries {
    let SessionStats {
      row,
      tool_usage,
    } = session_stats;
    days.extend(row.date.get(..10).map(str::to_owned));
    if let Some(tokens) = row.tokens {
      overview.total_tokens = Some(overview.total_tokens.unwrap_or_default().saturating_add(tokens));
      overview.token_sessions = overview.token_sessions.saturating_add(1);
    }
    overview.total_messages = overview.total_messages.saturating_add(row.messages);
    overview.total_turns = overview.total_turns.saturating_add(row.turns);
    overview.total_duration_ms = overview.total_duration_ms.saturating_add(row.duration_ms);
    overview.tool_calls = overview.tool_calls.saturating_add(row.tool_calls);
    overview.tool_failures = overview.tool_failures.saturating_add(row.tool_failures);
    overview.context_usage_max = overview.context_usage_max.max(row.context_usage);
    let source = overview.by_source.entry(row.source.to_owned()).or_default();
    source.sessions = source.sessions.saturating_add(1);
    source.turns = source.turns.saturating_add(row.turns);
    accrue(&mut source.cost, [row.cost]);
    if !row.model.is_empty() {
      tally(&mut overview.models, row.model.clone(), 1);
    }
    tally(&mut overview.agents, row.agent.clone(), 1);
    tally(&mut overview.autonomy_modes, row.permission.clone(), 1);
    for (name, stats) in tool_usage {
      let total = overview.tool_usage.entry(name).or_default();
      total.calls = total.calls.saturating_add(stats.calls);
      total.success = total.success.saturating_add(stats.success);
      total.error = total.error.saturating_add(stats.error);
      total.pending = total.pending.saturating_add(stats.pending);
      total.unknown = total.unknown.saturating_add(stats.unknown);
    }
    for (category, occurrences) in &row.error_categories {
      tally(&mut overview.error_categories, category.clone(), *occurrences);
    }
    samples.push((row.cost, row.context_usage));
    if row.tool_failures > 0 {
      rows.push(row);
    }
  }
  overview.analyzed_sessions = count(samples.len());
  overview.total_cost = samples.iter().map(|sample| sample.0).sum();
  overview.active_days = count(days.len());
  overview.overall_failure_rate = rate(overview.tool_failures, overview.tool_calls);
  overview.avg_messages_per_active_day = rate(overview.total_messages, overview.active_days);
  if !samples.is_empty() {
    let weight = report_number(overview.analyzed_sessions).recip();
    overview.context_usage_avg = samples.iter().fold(0.0, |mean, sample| sample.1.mul_add(weight, mean));
  }
  rows.sort_by(|left, right| {
    right
      .tool_failures
      .cmp(&left.tool_failures)
      .then_with(|| right.failure_rate.total_cmp(&left.failure_rate))
  });
  rows.truncate(10);
  overview.notable_sessions = rows;
  overview
}

/// Return the window's session rows in reverse chronological order.
#[allow(
  clippy::single_call_fn,
  reason = "The session list has its own date ordering and omits the detailed tool breakdown."
)]
pub(super) fn list_session_rows(paths: &Paths, window: Window) -> Vec<SessionRow> {
  let snapshot = catalog::get(paths);
  let headers = located_since(&snapshot, window.cutoff(Utc::now().timestamp_millis()));
  let mut rows: Vec<_> = summarize(paths, &snapshot, &headers).flatten().map(|stats| stats.row).collect();
  rows.sort_by(|left, right| right.date.cmp(&left.date));
  rows
}

/// Fetch a transcript for MCP requests that supply only a session id.
#[allow(
  clippy::single_call_fn,
  reason = "The unscoped CLI server resolves IDs across all formats."
)]
pub(super) fn session_by_id(paths: &Paths, id: &str) -> Result<SessionDetail, String> {
  let snapshot = catalog::get(paths);
  get_cli_session(paths, &snapshot, id)
    .ok()
    .or_else(|| {
      snapshot
        .ide
        .iter()
        .filter(|group| group.sessions.iter().any(|header| header.id == id))
        .find_map(|group| get_ide_session(paths, group.id.strip_prefix("ide:").unwrap_or(&group.id), id).ok())
    })
    .ok_or_else(|| format!("session not found: {id}"))
}

/// Excerpts returned only when the analyst requests the user's own messages.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct UserPrompts {
  /// Requested session.
  id:           String,
  /// Display title.
  title:        String,
  /// Number of nonempty user prompts returned.
  prompt_count: usize,
  /// Trimmed prompts with a per-message character limit.
  prompts:      Vec<String>,
}

impl From<(SessionDetail, usize)> for UserPrompts {
  fn from((detail, max_chars): (SessionDetail, usize)) -> Self {
    let limit = if max_chars == 0 { 500 } else { max_chars.min(2000) };
    let prompts: Vec<_> = detail
      .history
      .iter()
      .filter(|message| message.role == "user")
      .map(|message| message.content.trim())
      .filter(|text| !text.is_empty())
      .map(|text| {
        let mut chars = text.chars();
        let mut excerpt: String = chars.by_ref().take(limit).collect();
        if chars.next().is_some() {
          excerpt.push('\u{2026}');
        }
        excerpt
      })
      .collect();
    Self {
      id: detail.session_id,
      title: detail.title,
      prompt_count: prompts.len(),
      prompts,
    }
  }
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;
  use crate::backend::test_support::session_paths;
  use crate::backend::test_support::write_ide;
  use crate::backend::test_support::write_unified;

  #[test]
  fn window_aliases_select_rolling_intervals_and_reject_unknown_periods() -> TestResult {
    for (label, window, duration) in [
      ("today", "day", 86_400_000),
      (" week ", "week", 604_800_000),
      ("7D", "week", 604_800_000),
      ("30d", "month", 2_592_000_000),
    ] {
      let parsed = Window::parse(label).ok_or(label)?;
      equal(parsed.as_str(), window)?;
      equal(parsed.cutoff(duration), 0)?;
    }
    equal(Window::parse("year").is_none(), true)
  }

  #[test]
  fn ide_lookup_includes_the_cutoff_and_releases_only_nonempty_user_prompts() -> TestResult {
    let paths = session_paths();
    let message = "\u{1f310}".repeat(2001);
    write_ide(
      &paths,
      "project",
      1000,
      &json!({
        "sessionId":"chosen","title":"Session","workspaceDirectory":"/projects/tools/",
        "history":[
          {"message":{"role":"user","content":"  try this  "}},
          {"message":{"role":"assistant","content":"private assistant response"}},
          {"message":{"role":"user","content":"  "}},
          {"message":{"role":"user","content":message}}
        ]
      }),
    )?;
    write_ide(&paths, "older", 999, &json!({"sessionId":"old"}))?;
    let snapshot = catalog::get(&paths);
    let selected = located_since(&snapshot, 1000);
    let [ref header] = *selected.as_slice() else {
      return Err("only the session on the cutoff should be selected".into());
    };
    equal(header.session_id, "chosen")?;
    equal(header.workspace_id, Some("project"))?;
    equal(
      session_by_id(&paths, "missing").err().as_deref(),
      Some("session not found: missing"),
    )?;
    let session = session_by_id(&paths, "chosen")?;
    let row = SessionStats::summarize(&session, header.activity).row;
    equal(row.workspace, "tools")?;
    equal(row.source, "ide")?;
    equal((row.turns, row.user_messages, row.messages), (1, 3, 4))?;
    for (requested, expected) in [(0, 500), (8, 8), (3000, 2000)] {
      let prompts = UserPrompts::from((session.clone(), requested));
      equal(prompts.id, "chosen")?;
      equal(prompts.title, "Session")?;
      equal(prompts.prompt_count, 2)?;
      let excerpt = format!("{}\u{2026}", "\u{1f310}".repeat(expected));
      equal(prompts.prompts, ["try this", excerpt.as_str()])?;
    }
    Ok(())
  }

  #[test]
  fn overview_reports_the_interval_and_skips_empty_categories_and_failure_free_sessions() -> TestResult {
    let paths = session_paths();
    let now = Utc::now().timestamp_millis();
    write_ide(
      &paths,
      "project",
      now,
      &json!({"sessionId":"quiet","selectedModel":"","autonomyMode":""}),
    )?;
    write_unified(
      &paths.cli_v3_sessions_dir.join("ws/sess_active"),
      &json!({
        "id":"sess_active","createdAt":iso(now),"modelId":"model-a","agentMode":"Review"
      }),
      &[
        json!({"type":"tool_call","toolCallId":"call","toolName":"shell"}),
        json!({"type":"tool_result","toolCallId":"call","success":false,"content":{"exitCode":"2"}}),
      ],
    )?;
    let report = compute_overview(&paths, Window::Week);
    let start = DateTime::parse_from_rfc3339(&report.from)?;
    let end = DateTime::parse_from_rfc3339(&report.to)?;
    equal(end.signed_duration_since(start).num_milliseconds(), 604_800_000)?;
    equal((report.total_sessions, report.analyzed_sessions), (2, 2))?;
    equal(report.models, BTreeMap::from([("model-a".into(), 1)]))?;
    equal(report.autonomy_modes, BTreeMap::from([("Unknown".into(), 2)]))?;
    equal(report.error_categories.get("nonzero_exit"), Some(&1))?;
    let [ref notable] = *report.notable_sessions.as_slice() else {
      return Err("only the failing session belongs in the notable list".into());
    };
    equal(notable.id.as_str(), "sess_active")
  }

  #[test]
  fn selected_report_filters_only_matching_tool_results_and_preserves_charges() -> TestResult {
    let paths = session_paths();
    let id = "sess_results";
    write_unified(
      &paths.cli_v3_sessions_dir.join("ws").join(id),
      &json!({"id":id,"workspacePaths":["/work"],"createdAt":"1970-01-01T00:00:01Z"}),
      &[
        json!({"type":"tool_call","toolCallId":"one","toolName":"fetch"}),
        json!({"type":"tool_result","toolCallId":"one","success":false,"content":"HTTP 403"}),
        json!({"type":"tool_call","toolCallId":"two","toolName":"fetch"}),
        json!({"type":"tool_result","toolCallId":"two","success":false,"content":"HTTP 401"}),
        json!({"type":"tool_call","toolCallId":"three","toolName":"fetch"}),
        json!({"type":"tool_result","toolCallId":"three","success":false,"content":"timeout"}),
        json!({"type":"tool_call","toolCallId":"four","toolName":"fetch"}),
        json!({"type":"tool_result","toolCallId":"four","success":true,"content":"ok"}),
        json!({"type":"usage_summary","promptTurnSummaries":[{"unit":"credit","usage":1.25}]}),
      ],
    )?;
    let mut scope = Selection {
      from:           1000,
      to:             2000,
      label:          "Selected".into(),
      sessions:       [(id.into(), "unified:L3dvcms".into())].into(),
      hidden_results: vec!["http_forbidden".into(), "http_unauthorized".into()],
    };
    let filtered = scope.overview(&paths);
    equal((filtered.tool_calls, filtered.tool_failures, filtered.total_cost), (2, 1, 1.25))?;
    equal(filtered.error_categories, BTreeMap::from([("timeout".into(), 1)]))?;
    let fetch = filtered.tool_usage.get("fetch").ok_or("missing visible calls")?;
    equal((fetch.calls, fetch.success, fetch.error), (2, 1, 1))?;
    scope.hidden_results.clear();
    let all = scope.overview(&paths);
    equal((all.tool_calls, all.tool_failures, all.total_cost), (4, 3, 1.25))
  }

  #[test]
  fn selected_overview_counts_measured_zeroes_and_skips_missing_token_totals() -> TestResult {
    let paths = session_paths();
    let mut scope = Selection {
      hidden_results: Vec::new(),
      from:           1000,
      to:             2000,
      label:          "Custom range".into(),
      sessions:       BTreeMap::new(),
    };
    for (id, usage) in [
      ("sess_measured", json!({"inputTokens":72,"outputTokens":8,"cachedInputTokens":10})),
      ("sess_zero", json!({"totalTokens":0})),
      ("sess_unknown", Value::Null),
    ] {
      write_unified(
        &paths.cli_v3_sessions_dir.join("ws").join(id),
        &json!({"id":id,"workspacePaths":["/work"],"createdAt":"1970-01-01T00:00:01Z"}),
        &[
          json!({"type":"usage_summary","tokenUsage":usage,"throughput":{"estimatedTokens":90},
          "promptTurnSummaries":[{"unit":"credit","usage":0.5}]}),
        ],
      )?;
      scope.sessions.extend([(id.into(), "unified:L3dvcms".into())]);
    }
    scope.sessions.extend([("sess_removed".into(), "unified:L3dvcms".into())]);
    let report = scope.overview(&paths);
    equal((report.total_sessions, report.analyzed_sessions), (4, 3))?;
    equal((report.total_tokens, report.token_sessions, report.total_cost), (Some(80), 2, 1.5))?;
    equal(report.window, scope.label)?;
    equal(DateTime::parse_from_rfc3339(&report.from)?.timestamp_millis(), scope.from)?;
    equal(DateTime::parse_from_rfc3339(&report.to)?.timestamp_millis(), scope.to)
  }

  #[test]
  fn rates_handle_missing_samples_and_wide_counts() -> TestResult {
    equal(rate(1, 0), 0.0)?;
    equal(rate(3, 2), 1.5)?;
    equal(rate(1, 4), 0.25)?;
    equal(rate(4_294_967_297, 2), 2_147_483_648.5)?;
    equal(rate(u64::MAX, u64::MAX), 1.0)
  }

  #[test]
  fn empty_window_returns_numeric_zeroes() -> TestResult {
    let report = compute_overview(&session_paths(), Window::Day);
    equal(report.overall_failure_rate, 0.0)?;
    equal(report.avg_messages_per_active_day, 0.0)?;
    equal(report.context_usage_avg, 0.0)?;
    equal(report.notable_sessions.is_empty(), true)
  }

  #[test]
  fn structured_exit_codes_take_priority_over_error_text() -> TestResult {
    let action = Action {
      state: Some("failed".into()),
      output: Some(json!({"exitCode":1,"details":"403"})),
      ..Action::default()
    };
    equal(ToolState::from(&action), ToolState::Error("nonzero_exit"))?;
    equal(categorize_error(Some(&json!({"exit_status":"","details":"403"}))), "http_forbidden")?;
    equal(categorize_error(Some(&json!({"exit_code":"1","details":"403"}))), "nonzero_exit")?;
    equal(categorize_error(Some(&json!({"exitCode":"0","details":"403"}))), "http_forbidden")?;
    equal(categorize_error(Some(&json!("private text"))), "other_error")
  }
}

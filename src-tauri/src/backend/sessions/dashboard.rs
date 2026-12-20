//! Aggregate session headers and cached IDE usage for the desktop dashboards.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::Arc;

use chrono::DateTime;
use chrono::NaiveDate;
use chrono::Utc;

use super::accrue;
use super::catalog;
use super::cli::CliSessionMeta;
use super::cli::Usage;
use super::count;
use super::exec_cache::Cache;
use super::exec_cache::ExecSummary;
use super::ide::execution_files;
use super::ide::read_ide_session_file;
use super::ide::session_model;
use super::paths::Paths;
use super::text_field;
use super::types::DailyStats;
use super::types::DashboardData;
use super::types::Source;
use super::types::SourceStat;
use super::types::Workspace;
use super::types::WorkspaceStat;
use super::util::sha256_hex_prefix;
use crate::backend::parallel;
use crate::backend::search::checkpoint::Summaries;

/// Model, session type, and autonomy mode extracted from an IDE header.
type Modes = (String, String, String);

/// Collect daily records in date order and combine CLI sessions by project name.
#[derive(Default)]
struct Dashboard {
  /// Completed totals and metadata counts.
  report:   DashboardData,
  /// Usage grouped by UTC day.
  days:     BTreeMap<NaiveDate, DailyStats>,
  /// Project rows keyed by source and display name.
  projects: HashMap<(Source, String), WorkspaceStat>,
}

/// Add counts without wrapping on an unusually large history.
const fn increment(counter: &mut u64, additional: u64) {
  *counter = counter.saturating_add(additional);
}

impl Dashboard {
  /// Use the current UTC date when a timestamp falls outside the calendar.
  fn day(&mut self, millis: i64) -> &mut DailyStats {
    let day = DateTime::<Utc>::from_timestamp_millis(millis)
      .unwrap_or_else(Utc::now)
      .date_naive();
    self.days.entry(day).or_insert_with(|| DailyStats {
      date: day.to_string(),
      ..Default::default()
    })
  }

  /// Count a session on its creation day even if the body is unavailable.
  fn session(&mut self, source: Source, created: i64) {
    increment(&mut self.report.total_sessions, 1);
    increment(&mut self.report.source_stats.entry(source).or_default().sessions, 1);
    let bucket = self.day(created);
    increment(&mut bucket.sessions, 1);
    let sessions = match source {
      Source::Ide => &mut bucket.ide_sessions,
      Source::Cli => &mut bucket.cli_sessions,
      Source::Unified => &mut bucket.unified_sessions,
    };
    increment(sessions, 1);
  }

  /// Count only the model and modes recorded in readable session headers.
  fn modes(&mut self, model: &str, kind: &str, mode: &str) {
    increment(self.report.model_sessions.entry(model.to_owned()).or_default(), 1);
    increment(self.report.session_types.entry(kind.to_owned()).or_default(), 1);
    increment(self.report.autonomy_modes.entry(mode.to_owned()).or_default(), 1);
  }

  /// Charge usage to the execution day for IDE records and the last activity day for CLI records.
  fn usage(&mut self, source: Source, updated: i64, turns: u64, cost: f64, model: &str, actions: Option<&BTreeMap<String, u64>>) {
    increment(&mut self.report.total_executions, turns);
    accrue(&mut self.report.total_cost, [cost]);
    let totals = self.report.source_stats.entry(source).or_default();
    increment(&mut totals.executions, turns);
    accrue(&mut totals.cost, [cost]);
    accrue(self.report.model_usage.entry(model.to_owned()).or_default(), [cost]);
    let bucket = self.day(updated);
    increment(&mut bucket.executions, turns);
    accrue(&mut bucket.cost, [cost]);
    let (executions, credits) = match source {
      Source::Ide => (&mut bucket.ide_executions, &mut bucket.ide_cost),
      Source::Cli => (&mut bucket.cli_executions, &mut bucket.cli_cost),
      Source::Unified => (&mut bucket.unified_executions, &mut bucket.unified_cost),
    };
    increment(executions, turns);
    accrue(credits, [cost]);
    if let Some(counts) = actions {
      for (kind, calls) in counts {
        increment(bucket.actions.entry(kind.clone()).or_default(), *calls);
      }
    }
  }

  /// Keep IDE session counts separate from execution file counts.
  #[allow(
    clippy::single_call_fn,
    reason = "The IDE dashboard joins session headers to separately stored execution summaries."
  )]
  fn ide_workspace(&mut self, workspace: &Workspace, modes: Vec<Option<Modes>>, executions: Vec<Option<Arc<ExecSummary>>>) {
    for (header, mode) in workspace.sessions.iter().zip(modes) {
      self.session(Source::Ide, header.date);
      if let Some((model, kind, autonomy)) = mode {
        self.modes(&model, &kind, &autonomy);
      }
    }
    let mut project = WorkspaceStat {
      name:       workspace.name.clone(),
      cost:       0.0,
      sessions:   count(workspace.session_count),
      executions: 0,
      duration:   0,
      source:     Source::Ide,
    };
    for summary in executions.into_iter().flatten() {
      increment(&mut project.executions, 1);
      accrue(&mut project.cost, [summary.cost]);
      project.duration = project.duration.saturating_add(summary.active_ms);
      self.usage(
        Source::Ide,
        summary.start_time,
        1,
        summary.cost,
        &summary.model,
        Some(&summary.action_counts),
      );
    }
    self.report.total_duration = self.report.total_duration.saturating_add(project.duration);
    self.projects.extend([((Source::Ide, project.name.clone()), project)]);
  }

  /// Group legacy and unified sessions separately, even for the same project.
  #[allow(
    clippy::single_call_fn,
    reason = "CLI usage has separate creation and billing dates and uses turn counts."
  )]
  fn cli_session(&mut self, session: &CliSessionMeta, source: Source, usage: &Usage) {
    let created = match (session.created_at, session.updated_at) {
      (0, 0) => Utc::now().timestamp_millis(),
      (0, updated) => updated,
      (start, _) => start,
    };
    let updated = if session.updated_at == 0 {
      created
    } else {
      session.updated_at
    };
    self.session(source, created);
    self.modes(&session.model, source.as_str(), &session.facts.permission);
    self.usage(source, updated, usage.turn_count, usage.total_cost, &session.model, None);
    let name = session
      .cwd
      .rsplit('/')
      .find(|segment| !segment.is_empty())
      .unwrap_or("(unknown)");
    let duration = session.updated_at.saturating_sub(session.created_at).max(0);
    self.report.total_duration = self.report.total_duration.saturating_add(duration);
    let project = self.projects.entry((source, name.to_owned())).or_insert_with(|| WorkspaceStat {
      name: name.to_owned(),
      source,
      cost: 0.0,
      sessions: 0,
      executions: 0,
      duration: 0,
    });
    increment(&mut project.sessions, 1);
    increment(&mut project.executions, usage.turn_count);
    accrue(&mut project.cost, [usage.total_cost]);
    project.duration = project.duration.saturating_add(duration);
  }
}

/// Apply the selected workspace and format to both the usage totals and workflow count.
pub(in crate::backend) fn compute_dashboard(paths: &Paths, filter_path: Option<&str>, source_filter: Option<Source>) -> DashboardData {
  let mut dashboard = Dashboard::default();
  dashboard
    .report
    .source_stats
    .extend([Source::Ide, Source::Cli, Source::Unified].map(|source| (source, SourceStat::default())));
  let snapshot = catalog::get(paths);
  if source_filter.is_none_or(|source| source == Source::Ide) && !snapshot.ide.is_empty() {
    let scoped_root = filter_path.map(|path| paths.global_storage.join(sha256_hex_prefix(path, 32)));
    let mut cache = Cache::load(scoped_root.as_deref()).unwrap_or_else(|error| {
      log::warn!("Could not load execution summaries: {error}");
      Cache::default()
    });
    let selected: Vec<_> = snapshot
      .ide
      .iter()
      .filter(|ws| filter_path.is_none_or(|path| ws.path == path))
      .collect();
    let prepare = |ws: &&Workspace| {
      let directory = ws.id.strip_prefix("ide:").unwrap_or(&ws.id);
      let modes = parallel::map(&ws.sessions, |header| {
        let body = read_ide_session_file(paths, directory, &header.id).ok()?;
        Some((
          session_model(&body).unwrap_or("unknown").to_owned(),
          text_field(&body, "sessionType").unwrap_or("unknown").to_owned(),
          super::insights::Facts::header(&body, header.date).permission,
        ))
      });
      let root = paths.global_storage.join(sha256_hex_prefix(&ws.path, 32));
      let files: Vec<_> = execution_files(&root).collect();
      (modes, parallel::map(&files, |file| cache.summary(file)))
    };
    let summaries = if let [single] = *selected.as_slice() {
      vec![prepare(&single)]
    } else {
      parallel::map(&selected, prepare)
    };
    for (workspace, (modes, executions)) in selected.into_iter().zip(summaries) {
      dashboard.ide_workspace(workspace, modes, executions);
    }
    if let Err(error) = cache.save() {
      log::warn!("Could not save execution summaries: {error}");
    }
  }
  let selected: Vec<_> = snapshot
    .selected(filter_path)
    .into_iter()
    .filter(|session| source_filter.is_none_or(|source| source == Source::for_cli_version(session.version)))
    .collect();
  let amounts = if selected.iter().any(|session| session.usage.get().is_none()) {
    let persisted = Summaries::load(filter_path).unwrap_or_else(|error| {
      log::warn!("Could not read indexed usage: {error}");
      Summaries::default()
    });
    parallel::map(&selected, |session| {
      if let Some(summary) = session.usage.get() {
        return *summary;
      }
      if let Some(summary) = persisted.get(session) {
        return *session.usage.get_or_init(|| summary);
      }
      session.usage()
    })
  } else {
    selected.iter().map(|session| session.usage()).collect()
  };
  for (session, usage) in selected.into_iter().zip(amounts) {
    dashboard.cli_session(session, Source::for_cli_version(session.version), &usage);
  }
  if source_filter.is_none_or(|source| source == Source::Unified) {
    dashboard.report.total_workflows = count(
      snapshot
        .runs(paths)
        .iter()
        .filter(|entry| filter_path.is_none_or(|path| entry.0 == path))
        .count(),
    );
  }
  dashboard.report.daily = dashboard.days.into_values().collect();
  dashboard.report.workspaces = dashboard.projects.into_values().collect();
  dashboard
    .report
    .workspaces
    .sort_by(|left, right| right.cost.total_cmp(&left.cost));
  dashboard.report
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;

  #[test]
  fn unified_turns_and_cost_follow_last_activity_while_sessions_follow_creation() -> TestResult {
    let mut dashboard = Dashboard::default();
    let header = CliSessionMeta {
      cwd: "/workspace/project/".into(),
      created_at: 1,
      updated_at: 86_400_001,
      model: "selected".into(),
      ..Default::default()
    };
    dashboard.cli_session(&header, Source::Unified, &Usage {
      total_cost:      1.25,
      turn_count:      3,
      context_percent: 0.0,
    });
    let mut days = dashboard.days.values();
    let created = days.next().ok_or("missing creation date")?;
    let updated = days.next().ok_or("missing last activity")?;
    equal(days.len(), 0)?;
    equal(created.date.as_str(), "1970-01-01")?;
    equal(updated.date.as_str(), "1970-01-02")?;
    let project = dashboard
      .projects
      .get(&(Source::Unified, "project".into()))
      .ok_or("missing unified project")?;
    equal(project.name.as_str(), "project")?;
    equal(dashboard.report.session_types.get("unified"), Some(&1))?;
    equal((created.unified_sessions, created.unified_executions), (1, 0))?;
    equal((updated.unified_sessions, updated.unified_executions), (0, 3))?;
    equal(updated.unified_cost, 1.25)?;
    equal(dashboard.report.total_duration, 86_400_000)?;
    equal(dashboard.report.model_usage.get("selected"), Some(&1.25))
  }
}

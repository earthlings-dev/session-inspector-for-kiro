import { createEffect, createSignal, Show } from "solid-js";
import {
  Activity,
  Clock,
  Coins,
  FolderOpen,
  Layers,
  LoaderCircle,
  TrendingUp,
  Workflow,
} from "@lucide/solid";
import { assignInlineVars } from "@vanilla-extract/dynamic";
import { getDashboard, getUnifiedDashboard, getWorkspaceDashboard, isDesktop } from "../lib/api";
import { useApplication } from "../lib/application";
import { useLatestRequest } from "../lib/useLatestRequest";
import { formatCount, formatDuration } from "../lib/format";
import { ALL_SOURCES, SOURCE_DISPLAY_NAMES, SOURCE_LABELS, type Source } from "../lib/source";
import { SourceIcon } from "./SourceIcon";
import { ActivityHeatmap } from "./ActivityHeatmap";
import * as s from "../styles/dashboard.css.ts";
import * as ui from "../styles/base.css.ts";

interface DailyStats {
  date: string;
  sessions: number;
  cost: number;
  executions: number;
  ideSessions: number;
  cliSessions: number;
  ideCost: number;
  cliCost: number;
  ideExecutions: number;
  cliExecutions: number;
  unifiedSessions: number;
  unifiedCost: number;
  unifiedExecutions: number;
  actions: Record<string, number>;
}

const BLANK_DAY: Omit<DailyStats, "date"> = {
  sessions: 0,
  cost: 0,
  executions: 0,
  ideSessions: 0,
  cliSessions: 0,
  ideCost: 0,
  cliCost: 0,
  ideExecutions: 0,
  cliExecutions: 0,
  unifiedSessions: 0,
  unifiedCost: 0,
  unifiedExecutions: 0,
  actions: {},
};

function costFor(d: DailyStats, source: Source): number {
  if (source === "ide") return d.ideCost;
  if (source === "cli") return d.cliCost;
  return d.unifiedCost;
}

interface DashboardData {
  totalCost: number;
  totalSessions: number;
  totalExecutions: number;
  totalDuration: number;
  totalWorkflows: number;
  daily: DailyStats[];
  modelUsage: Record<string, number>;
  modelSessions: Record<string, number>;
  sessionTypes: Record<string, number>;
  autonomyModes: Record<string, number>;
  workspaces: {
    name: string;
    cost: number;
    sessions: number;
    executions: number;
    duration: number;
    source: Source;
  }[];
  sourceStats: Record<Source, { sessions: number; executions: number; cost: number }>;
}

interface DashboardProps {
  revision?: number;
  /** When set, the dashboard is scoped to a single workspace path. */
  workspacePath?: string;
  /** Display name for the scoped workspace (used in the heading). */
  workspaceName?: string;
}

export function Dashboard(props: DashboardProps) {
  const { settings } = useApplication();
  const [report, setReport] = createSignal<DashboardData | null>(null);
  const [error, setError] = createSignal("");
  const request = useLatestRequest();
  if (!isDesktop()) return <div class={ui.empty}>Open the desktop app to see local session statistics.</div>;

  createEffect(
    () => ({ path: props.workspacePath, all: settings.showNonUnified(), revision: props.revision }),
    ({ path, all }, previous) => {
      if (!previous || previous.path !== path || previous.all !== all) setReport(null);
      setError("");
      void request.run(
        () =>
          path
            ? getWorkspaceDashboard<DashboardData>(path, all ? undefined : "unified")
            : all
              ? getDashboard<DashboardData>()
              : getUnifiedDashboard<DashboardData>(),
        setReport,
        setError,
      );
    },
  );
  const title = () => (props.workspaceName ? props.workspaceName + " — Dashboard" : "Usage Dashboard");
  return (
    <>
      <Show when={error()}>
        <p role="alert" class={ui.error}>
          {error()}
        </p>
      </Show>
      <Show
        when={report()}
        keyed
        fallback={
          !error() && (
            <div class={ui.empty}>
              <LoaderCircle class={ui.spinner} size={16} /> Loading dashboard…
            </div>
          )
        }
      >
        {(reportData) =>
          !settings.showNonUnified() && reportData.totalSessions === 0 ? (
            <section class={ui.page}>
              <h2 class={ui.title}>{title()}</h2>
              <p class={ui.subtitle}>No unified sessions yet.</p>
            </section>
          ) : (
            <Charts data={reportData} title={title()} showNonUnified={settings.showNonUnified()} />
          )
        }
      </Show>
    </>
  );
}

function Charts({
  data,
  title,
  showNonUnified,
}: {
  data: DashboardData;
  title: string;
  showNonUnified: boolean;
}) {
  // Sources present in this dataset, in a stable order — drives the source
  // cards, chart legends, and stacked bars below.
  const presentSources = ALL_SOURCES.filter((s) => (data.sourceStats?.[s]?.sessions ?? 0) > 0);

  const last30 = (() => {
    const days: DailyStats[] = [];
    const byDate = new Map(data.daily.map((day) => [day.date, day]));
    const today = new Date();
    for (let i = 29; i >= 0; i--) {
      const d = new Date(today);
      d.setDate(today.getDate() - i);
      const key = d.toISOString().slice(0, 10);
      const existing = byDate.get(key);
      days.push(existing || { date: key, ...BLANK_DAY });
    }
    return days;
  })();
  const maxCost = Math.max(...last30.map((d) => d.cost), 0.01);

  // Weekly aggregation
  interface WeeklyStats {
    week: string;
    cost: number;
    sessions: number;
    executions: number;
    costBySource: Record<Source, number>;
  }
  const weeks: WeeklyStats[] = [];
  const weekMap = new Map<string, WeeklyStats>();
  for (const d of data.daily) {
    const date = new Date(d.date);
    const weekStart = new Date(date);
    weekStart.setDate(date.getDate() - date.getDay());
    const key = weekStart.toISOString().slice(0, 10);
    const existing =
      weekMap.get(key) ||
      ({
        week: key,
        cost: 0,
        sessions: 0,
        executions: 0,
        costBySource: { ide: 0, cli: 0, unified: 0 },
      } as WeeklyStats);
    existing.cost += d.cost;
    existing.sessions += d.sessions;
    existing.executions += d.executions;
    for (const s of ALL_SOURCES) existing.costBySource[s] += costFor(d, s);
    weekMap.set(key, existing);
  }
  for (const stats of weekMap.values()) {
    weeks.push(stats);
  }
  weeks.sort((a, b) => a.week.localeCompare(b.week));

  const recent = weeks.slice(-8);
  const peak = Math.max(0.01, ...recent.map((week) => week.cost));
  const metrics = [
    [Coins, "Total Credits", data.totalCost.toFixed(1)],
    [Layers, "Sessions", data.totalSessions],
    [Workflow, "Workflows", data.totalWorkflows],
    [Activity, "Executions", data.totalExecutions],
    [Clock, "Total Time", formatDuration(data.totalDuration)],
    [TrendingUp, "Avg/Session", (data.totalCost / Math.max(data.totalSessions, 1)).toFixed(2)],
  ] as const;
  const legend = () =>
    showNonUnified && (
      <div class={s.legend}>
        {presentSources.map((source) => (
          <span class={ui.sourceText[source]}>● {SOURCE_LABELS[source]}</span>
        ))}
      </div>
    );
  return (
    <div class={ui.page}>
      <h2 class={ui.title}>{title}</h2>
      <div class={s.metrics}>
        {metrics.map(([Icon, label, value]) => (
          <div class={s.metric}>
            <span class={s.label}>
              <Icon size={15} /> {label}
            </span>
            <strong class={s.number}>{value}</strong>
          </div>
        ))}
      </div>
      <div class={s.groups}>
        {presentSources.map((source) => {
          const stats = data.sourceStats[source];
          return (
            <section class={s.source[source]}>
              {showNonUnified && (
                <strong class={ui.sourceText[source]}>
                  <SourceIcon source={source} /> {SOURCE_DISPLAY_NAMES[source]}
                </strong>
              )}
              <div class={s.breakdown}>
                <span>
                  {stats.sessions}
                  <small class={s.annotation}>Sessions ({percent(stats.sessions, data.totalSessions)})</small>
                </span>
                <span>
                  {stats.executions}
                  <small class={s.annotation}>Executions</small>
                </span>
                <span>
                  {stats.cost.toFixed(1)}
                  <small class={s.annotation}>Credits ({percent(stats.cost, data.totalCost)})</small>
                </span>
              </div>
            </section>
          );
        })}
      </div>
      <ActivityHeatmap daily={data.daily} />
      <section class={s.chart}>
        <header class={ui.sectionHeader}>
          <h3 class={ui.sectionTitle}>Daily Activity (Last 30 Days)</h3>
          {legend()}
        </header>
        <div class={s.daily}>
          {last30.map((day) => {
            const height = day.cost > 0 ? Math.max(4, Math.round((day.cost / maxCost) * 120)) : 0;
            const amounts = presentSources.map(
              (source) => `${costFor(day, source).toFixed(2)} ${SOURCE_LABELS[source]}`,
            );
            return (
              <div class={s.day} title={`${day.date} · ${day.cost.toFixed(2)} cr (${amounts.join(" · ")})`}>
                <div class={s.bars} style={assignInlineVars({ [s.barHeight]: height + "px" })}>
                  {presentSources.map((source) => (
                    <div class={s.dailyPart[source]} style={share(costFor(day, source), day.cost)} />
                  ))}
                </div>
                {"SMTWTFS"[new Date(day.date).getUTCDay()]}
              </div>
            );
          })}
        </div>
      </section>
      <section class={s.chart}>
        <header class={ui.sectionHeader}>
          <h3 class={ui.sectionTitle}>Weekly Spend</h3>
          {legend()}
        </header>
        {recent.map((week) => (
          <div class={s.week}>
            <span>{week.week}</span>
            <div class={s.track}>
              {presentSources.map((source) => (
                <span
                  class={s.weekly[source]}
                  style={share(week.costBySource[source], peak)}
                  title={`${SOURCE_LABELS[source]} ${week.costBySource[source].toFixed(2)} cr`}
                />
              ))}
            </div>
            <span class={s.amount}>{week.cost.toFixed(1)} cr</span>
          </div>
        ))}
      </section>
      <div class={s.groups}>
        {showNonUnified && (
          <Distribution title="Session Type" counts={data.sessionTypes} total={data.totalSessions} />
        )}
        <Distribution title="Autonomy Mode" counts={data.autonomyModes} total={data.totalSessions} />
        <Distribution title="Model Usage" counts={data.modelSessions} total={data.totalSessions} />
      </div>
      <section class={s.chart}>
        <h3 class={ui.sectionTitle}>Top Workspaces by Spend</h3>
        {data.workspaces.slice(0, 10).map((ws) => (
          <div class={s.project}>
            {ws.source === "ide" ? <FolderOpen size={15} /> : <SourceIcon source={ws.source} />}
            <span class={s.name}>{ws.name}</span>
            {showNonUnified && <span class={ui.badge[ws.source]}>{ws.source}</span>}
            <span class={s.annotation}>{formatCount(ws.sessions, "session")}</span>
            <span class={s.annotation}>{formatCount(ws.executions, "exec")}</span>
            <strong class={s.amount}>{ws.cost.toFixed(1)} cr</strong>
          </div>
        ))}
      </section>
    </div>
  );
}

function percent(amount: number, total: number, digits = 0) {
  return (total ? (amount / total) * 100 : 0).toFixed(digits) + "%";
}

function share(amount: number, total: number) {
  return assignInlineVars({ [s.share]: percent(amount, total, 4) });
}

function Distribution({
  title,
  counts,
  total,
}: {
  title: string;
  counts: Record<string, number>;
  total: number;
}) {
  return (
    <section class={s.chart}>
      <h3 class={ui.sectionTitle}>{title}</h3>
      {Object.entries(counts)
        .sort((a, b) => b[1] - a[1])
        .map(([name, count]) => (
          <div class={s.distribution}>
            <div class={s.summary}>
              <span class={s.name}>{name}</span>
              <span>
                {count} ({percent(count, total)})
              </span>
            </div>
            <div class={s.track}>
              <span class={s.ratio} style={share(count, total)} />
            </div>
          </div>
        ))}
    </section>
  );
}

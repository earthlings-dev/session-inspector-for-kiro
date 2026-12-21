/** Apply one date window and path policy to session samples before grouping and sorting the sidebar and dashboards. */
import type { Source, Workspace, WorkflowRun } from "../App";
export { count } from "./format";

/** Null means the source supplied no count. Cache and reasoning fields never increase the reported total. */
export interface Tokens {
  total: number | null;
  input: number | null;
  output: number | null;
  cached: number | null;
  cacheWrite: number | null;
  reasoning: number | null;
  estimated: boolean;
}
export interface Operation {
  name: string;
  state: "success" | "pending" | "unknown" | "error";
  error: string | null;
  durationMs: number | null;
  repeated: boolean;
}
/** A message or an execution measurement. Times are Unix milliseconds, and missing times fall back to session activity. */
export interface Sample {
  at: number | null;
  message?: number | null;
  prompt?: boolean;
  tokens?: Tokens;
  credits?: number;
  streamEstimate?: number;
  creditsEstimated?: boolean;
  durationMs?: number;
  permission?: string;
  context?: number;
  contextEstimated?: boolean;
  compactions?: number;
  contextResets?: number;
  model?: string;
  turns?: number;
  tools?: Operation[];
}
export interface Facts {
  agent: string;
  profile: string;
  permission: string;
  interaction: string;
  created: number;
  status: string;
  samples: Sample[];
  unreadable: number;
}
export interface Measurement {
  workspaceId: string;
  id: string;
  model: string;
  facts: Facts;
  durationMs: number | null;
}
export interface Revision {
  full: boolean;
  revision: number;
  workspaces: Workspace[];
  changes: Measurement[];
  invalid: number;
  children?: [string, string][];
  monitoring?: string | null;
  sameHeaders?: boolean;
}
export interface Archive {
  id: string;
  title: string;
  path: string;
  date: number;
  source: Source;
  workspaceId: string;
  model: string;
  messageCount: number;
}
/** Inclusion rules form a union. An enabled exclusion takes precedence over every inclusion. */
export interface Rule {
  action: "include" | "exclude";
  operator: "directory" | "exact" | "prefix" | "contains" | "glob";
  value: string;
  enabled: boolean;
}
export interface Group {
  name: string;
  paths: string[];
}
export const periods = {
  today: "Today",
  day: "Last 24 hours",
  week: "Last week",
  month: "Last month",
  quarter: "Last 3 months",
  half: "Last 6 months",
  year: "Last year",
  all: "All time",
  custom: "Custom",
};
export type Period = keyof typeof periods;
export type Sort =
  "date" | "created" | "name" | "sessions" | "credits" | "tokens" | "duration" | "messages" | "failures";
export type Order = { by: Sort; asc: boolean };
export const limits = ["credits", "tokens", "minutes"] as const;
export interface Filters {
  period: Period;
  offset: number;
  start: string;
  end: string;
  hour?: number | null;
  rules: Rule[];
  resultRules?: Rule[];
  paths: string[];
  source: string;
  model: string;
  permission: string;
  agent: string;
  status: string;
  failure: boolean;
  workflow: boolean;
  subagent: boolean;
  missingTokens: boolean;
  tool: string;
  limits: Record<(typeof limits)[number], [string, string]>;
}
export function defaults(): Filters {
  return {
    period: "all",
    offset: 0,
    start: "",
    end: "",
    rules: [],
    resultRules: [],
    paths: [],
    source: "",
    model: "",
    permission: "",
    agent: "",
    status: "",
    failure: false,
    workflow: false,
    subagent: false,
    missingTokens: false,
    tool: "",
    limits: { credits: ["", ""], tokens: ["", ""], minutes: ["", ""] },
  };
}
export const dateKey = (time: number) => {
  const d = new Date(time);
  return [
    d.getFullYear(),
    String(d.getMonth() + 1).padStart(2, "0"),
    String(d.getDate()).padStart(2, "0"),
  ].join("-");
};
export function addDays(time: number, days: number) {
  const d = new Date(time);
  return d.setDate(d.getDate() + days);
}
export function midnight(time: number) {
  return new Date(time).setHours(0, 0, 0, 0);
}
function shiftMonth(time: number, months: number) {
  const d = new Date(time);
  const day = d.getDate();
  d.setDate(1);
  d.setMonth(d.getMonth() + months);
  const last = new Date(d.getFullYear(), d.getMonth() + 1, 0).getDate();
  return d.setDate(Math.min(day, last));
}
/** Local calendar bounds expressed as an inclusive start and exclusive end in Unix milliseconds. */
export interface Range {
  from: number;
  to: number;
}
export function interval(f: Filters, now: number, previous = 0): Range {
  const offset = f.offset - previous;
  if (f.period === "all") return { from: 0, to: addDays(midnight(now), 1) };
  if (f.period === "day") return { from: now + 1 + (offset - 1) * 86400000, to: now + 1 + offset * 86400000 };
  if (f.period === "custom") {
    if (f.hour != null) return { from: f.hour + offset * 3600000, to: f.hour + (offset + 1) * 3600000 };
    const from = Date.parse(f.start + "T00:00:00");
    const end = Date.parse(f.end + "T00:00:00");
    if (!(end >= from)) return { from: 0, to: 0 };
    const n = Math.round((end - from) / 86400000) + 1;
    return { from: addDays(from, n * offset), to: addDays(from, n * (offset + 1)) };
  }
  const tomorrow = addDays(midnight(now), 1);
  if (f.period === "week" || f.period === "today") {
    const days = f.period === "week" ? 7 : 1;
    return { from: addDays(tomorrow, (offset - 1) * days), to: addDays(tomorrow, offset * days) };
  }
  const months = { month: 1, quarter: 3, half: 6, year: 12 }[f.period];
  return { from: shiftMonth(tomorrow, months * (offset - 1)), to: shiftMonth(tomorrow, months * offset) };
}
export function rangeLabel(range: Range) {
  if (!range.to) return "Choose valid dates";
  if (!range.from) return "All time";
  if (
    (range.to - range.from <= 86400000 && new Date(range.from).getHours() !== 0) ||
    range.to - range.from === 3600000
  ) {
    const options: Intl.DateTimeFormatOptions = {
      month: "short",
      day: "numeric",
      hour: "numeric",
      minute: "2-digit",
    };
    return (
      new Date(range.from).toLocaleString(undefined, options) +
      " – " +
      new Date(range.to - 1).toLocaleString(undefined, options)
    );
  }
  const format = (n: number) =>
    new Date(n).toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
  const from = format(range.from),
    to = format(range.to - 1);
  return from === to ? from : from + " – " + to;
}
export function normalize(path: string) {
  return path
    .replaceAll("\\", "/")
    .replace(/\/+/g, "/")
    .replace(/(.+)\/$/, "$1");
}
/** Match directory boundaries after normalizing separators. Glob stars stay inside a segment unless the entire segment is a double star. */
export function matches(path: string, rule: Rule) {
  const key = normalize(path);
  const value = normalize(rule.value.trim());
  if (!value) return false;
  switch (rule.operator) {
    case "exact":
      return key === value;
    case "prefix":
      return key.startsWith(value);
    case "contains":
      return key.includes(value);
    case "directory":
      return key === value || key.startsWith(value === "/" ? "/" : value + "/");
    case "glob": {
      const parts = value.split("/");
      const segments = key.split("/");
      let reachable = new Set([0]);
      for (const part of parts) {
        if (part === "**") {
          const start = Math.min(...reachable);
          for (let i = start; i <= segments.length; i++) reachable.add(i);
        } else {
          const next = new Set<number>();
          for (const i of reachable) {
            const segment = segments[i];
            if (segment === undefined) continue;
            let pos = 0,
              wildcard = -1,
              back = 0,
              j = 0;
            while (j < segment.length) {
              if (part[pos] === "*") {
                wildcard = pos++;
                back = j;
              } else if (part[pos] === "?" || part[pos] === segment[j]) {
                pos++;
                j++;
              } else if (wildcard !== -1) {
                pos = wildcard + 1;
                j = ++back;
              } else break;
            }
            if (j === segment.length && /^\**$/.test(part.slice(pos))) next.add(i + 1);
          }
          reachable = next;
        }
      }
      return reachable.has(segments.length);
    }
  }
}
export function eligible(path: string, rules: Rule[]) {
  let included = false,
    restricted = false;
  for (const rule of rules) {
    if (!rule.enabled || !rule.value.trim()) continue;
    if (rule.action === "include") {
      restricted = true;
      included ||= matches(path, rule);
    } else if (matches(path, rule)) return false;
  }
  return !restricted || included;
}
export const sessionKey = (workspaceId: string, id: string) => JSON.stringify([workspaceId, id]);
export const labelPath = (path: string) => normalize(path).split("/").pop() || path || "Unknown";
export const inRange = (time: number, r: Range) => time >= r.from && time < r.to;
/** Compare raw values and keep unavailable measurements at the end in either direction. */
export type Cell = string | number | null | undefined;
const names = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
export function compareCells(a: Cell, b: Cell, asc: boolean) {
  if (a == null || b == null) return Number(a == null) - Number(b == null);
  const delta = typeof a === "number" && typeof b === "number" ? a - b : names.compare(String(a), String(b));
  return asc ? delta : -delta;
}

export function resultLabel(value: string) {
  return value.trim().toLowerCase().replace(/[_\s-]+/g, " ");
}
/** Match the same error classes the reliability report shows, without reading private tool output. */
export function resultFilter(rules: Rule[] = []) {
  const active = rules.filter((r) => r.enabled && r.value.trim()).map((r) => ({ ...r, value: resultLabel(r.value) }));
  if (!active.length) return undefined;
  const cache = new Map<string, boolean>();
  return (result: string) => {
    if (!cache.has(result)) cache.set(result, eligible(resultLabel(result), active));
    return cache.get(result)!;
  };
}
export function filterSamples(samples: Sample[], accept: ReturnType<typeof resultFilter>) {
  if (!accept) return samples;
  return samples.map((sample) => sample.tools?.length
    ? { ...sample, tools: sample.tools.filter((t) => accept(t.error || t.state)) }
    : sample);
}
export function sum(values: (number | null | undefined)[]) {
  let result: number | null = null;
  for (const value of values) if (value != null) result = (result ?? 0) + value;
  return result;
}
export function median(values: number[]) {
  values.sort((a, b) => a - b);
  const half = values.length / 2;
  return values.length ? (values[Math.ceil(half) - 1]! + values[Math.floor(half)]!) / 2 : null;
}

/** Count simultaneous execution intervals once, leaving undated work out of the union. */
export function activeTime(rows: Row[], range: Range) {
  const intervals = rows.flatMap((row) =>
    row.samples.flatMap((sample) =>
      sample.at != null && sample.durationMs != null
        ? [{ start: Math.max(sample.at, range.from), end: Math.min(range.to, sample.at + sample.durationMs) }]
        : [],
    ),
  );
  if (!intervals.length) return null;
  intervals.sort((left, right) => left.start - right.start);
  let end = range.from,
    elapsed = 0;
  for (const interval of intervals) {
    elapsed += Math.max(interval.end - Math.max(end, interval.start), 0);
    end = Math.max(end, interval.end);
  }
  return elapsed;
}

export function summarize(samples: Sample[]) {
  const tools = samples.flatMap((s) => s.tools ?? []);
  const tokens = samples.flatMap((s) => (s.tokens ? [s.tokens] : []));
  const messages = new Set(samples.flatMap((s) => (s.message == null ? [] : [s.message])));
  const contexts = samples.flatMap((s) => (s.context == null ? [] : [s.context]));
  return {
    samples,
    tools,
    messages: messages.size,
    prompts: samples.filter((s) => s.prompt).length,
    tokens: sum(tokens.map((t) => t.total)),
    input: sum(tokens.map((t) => t.input)),
    output: sum(tokens.map((t) => t.output)),
    cached: sum(tokens.map((t) => t.cached)),
    cacheWrite: sum(tokens.map((t) => t.cacheWrite)),
    reasoning: sum(tokens.map((t) => t.reasoning)),
    eligibleInput: sum(tokens.filter((t) => t.cached != null).map((t) => t.input)),
    cacheHits: sum(tokens.filter((t) => t.input != null).map((t) => t.cached)),
    streamEstimate: sum(samples.map((s) => s.streamEstimate)),
    estimated: tokens.some((t) => t.estimated),
    creditsEstimated: samples.some((s) => s.creditsEstimated),
    credits: sum(samples.map((s) => s.credits)),
    active: sum(samples.map((s) => s.durationMs)),
    turns: sum(samples.map((s) => s.turns)) ?? 0,
    failures: tools.filter((t) => t.state === "error").length,
    peak: contexts.length ? contexts.reduce((a, b) => Math.max(a, b)) : null,
    compactions: sum(samples.map((s) => s.compactions)) ?? 0,
    resets: sum(samples.map((s) => s.contextResets)) ?? 0,
    subagents: tools.filter((t) => /sub_?agent/i.test(t.name)).length,
  };
}
export type Totals = ReturnType<typeof summarize>;
export type Row = Totals & {
  id: string;
  key: string;
  workspaceId: string;
  path: string;
  project: string;
  title: string;
  date: number;
  created: number;
  model: string;
  agent: string;
  permission: string;
  source: Source;
  workflowId?: string | undefined;
  archived: boolean;
  status: string;
  duration: number | null;
  fallback: boolean;
  unreadable: number;
  profile: string;
  interaction: string;
};
export interface Project {
  key: string;
  name: string;
  paths: string[];
  rows: Row[];
  workflows: { workspaceId: string; run: WorkflowRun }[];
  stats: ReturnType<typeof aggregate>;
}
export function aggregate(rows: Row[]) {
  const stats = summarize(rows.flatMap((r) => r.samples));
  return {
    ...stats,
    sessions: rows.length,
    messages: rows.reduce((n, r) => n + r.messages, 0),
    date: rows.reduce((n, r) => Math.max(n, r.date), 0),
    created: rows.reduce((n, r) => (r.created ? Math.min(n, r.created) : n), Infinity),
    duration: sum(rows.map((r) => r.duration)),
    coverage: rows.filter((r) => r.tokens != null).length,
    median: median(rows.flatMap((r) => (r.tokens == null ? [] : [r.tokens]))),
  };
}
export function compare(a: Row | Project, b: Row | Project, order: Order) {
  const value = (item: Row | Project) => {
    const key = order.by;
    if (key === "name") return "name" in item ? item.name : item.title;
    if (key === "sessions") return "stats" in item ? item.stats.sessions : 1;
    return ("stats" in item ? item.stats : item)[key];
  };
  const left = value(a),
    right = value(b);
  return compareCells(left, right, order.asc) || a.key.localeCompare(b.key);
}
export interface HistoryData {
  workspaces: Workspace[];
  measurements: Map<string, Measurement>;
  archives: Archive[];
}
/** Keep only measurements whose original workspace and session still appear in the complete listing. */
export function updateData(old: HistoryData, revision: Revision): HistoryData {
  const measurements = new Map(revision.full ? [] : old.measurements);
  if (!revision.sameHeaders) {
    const live = new Set(
      revision.workspaces.flatMap((ws) => ws.sessions.map((s) => sessionKey(ws.id, s.id))),
    );
    for (const key of measurements.keys()) if (!live.has(key)) measurements.delete(key);
  }
  for (const m of revision.changes) measurements.set(sessionKey(m.workspaceId, m.id), m);
  return { ...old, measurements, workspaces: revision.sameHeaders ? old.workspaces : revision.workspaces };
}

function withinLimits(row: Row, f: Filters) {
  if (
    (f.failure && !row.failures) ||
    (f.subagent && !row.subagents) ||
    (f.workflow && !row.workflowId) ||
    (f.missingTokens && row.tokens != null)
  )
    return false;
  if (f.status && row.status !== f.status) return false;
  if (f.tool && !row.tools.some((t) => t.name === f.tool)) return false;
  if (
    (f.agent && row.agent !== f.agent) ||
    (f.model && row.model !== f.model) ||
    (f.permission && row.permission !== f.permission)
  )
    return false;
  return limits.every((key) => {
    const [low, high] = f.limits[key];
    const value = key === "minutes" ? (row.duration == null ? null : row.duration / 60000) : row[key];
    return (
      (!low && !high) || (value != null && (!low || value >= Number(low)) && (!high || value <= Number(high)))
    );
  });
}
// Reuse unmodified observations across revisions. The prior period has its own cache.
export type MeasurementCache = WeakMap<
  Measurement,
  Range & {
    date: number;
    totals: Totals;
    row: Row;
    header: Workspace["sessions"][number];
    filters: Filters;
    alias: Group | undefined;
  }
>;
interface PriorScope {
  sessionOrder: Order;
  projects: Project[];
  selected: Project[];
  rows: Row[];
  stats: ReturnType<typeof aggregate>;
  range: Range;
}
const identical = <T>(left: T[], right: T[]) =>
  left.length === right.length && left.every((entry, i) => entry === right[i]);
/** Keep other eligible projects available for selection while limiting the main view to checked projects. Empty selection includes every eligible project. */
export function projectView(
  data: HistoryData,
  f: Filters,
  groups: Group[],
  pins: string[],
  range: Range,
  projectOrder: Order,
  sessionOrder: Order,
  measurements: MeasurementCache = new WeakMap(),
  previous?: PriorScope,
) {
  const oldProjects = new Map(previous?.projects.map((p) => [p.key, p]));
  const aliases = new Map<string, Group>();
  for (const group of groups) for (const path of group.paths) aliases.set(path, group);
  const projects = new Map<string, Project>();
  const checked = new Set(f.paths);
  const accept = resultFilter(f.resultRules);
  const makeProject = (path: string) => {
    const alias = aliases.get(path);
    const key = alias ? JSON.stringify(alias.paths) : path;
    let project = projects.get(key);
    if (!project) {
      project = {
        key,
        name: alias?.name ?? labelPath(path),
        paths: alias?.paths ?? [path],
        rows: [],
        workflows: [],
        stats: aggregate([]),
      };
      projects.set(key, project);
    }
    return project;
  };
  const liveIds = new Set<string>();
  const add = (path: string, workspaceId: string, s: Workspace["sessions"][number], archive?: Archive) => {
    const key = sessionKey(workspaceId, s.id);
    const m = data.measurements.get(key);
    const facts = m?.facts;
    const created = facts?.created || s.date;
    const all = facts?.samples ?? [];
    const prior = m && measurements.get(m);
    const reuse = prior?.from === range.from && prior.to === range.to && prior.date === s.date &&
      prior.filters.resultRules === f.resultRules;
    if (
      reuse &&
      prior.header === s &&
      prior.filters === f &&
      prior.alias === aliases.get(path) &&
      prior.row.path === path
    ) {
      if (withinLimits(prior.row, f)) makeProject(path).rows.push(prior.row);
      return;
    }
    const samples = reuse ? prior.totals.samples : filterSamples(all.filter((point) => inRange(point.at ?? s.date, range)), accept);
    if (!samples.length && !inRange(created, range) && !inRange(s.date, range)) return;
    const totals = reuse ? prior.totals : summarize(samples);
    const date = samples.reduce(
      (last, p) => Math.max(last, p.at ?? s.date),
      inRange(s.date, range) ? s.date : inRange(created, range) ? created : 0,
    );
    const mode = new Set(samples.flatMap((p) => (p.permission ? [p.permission] : [])));
    const initial = facts?.permission || "Unknown";
    if (initial !== "Unknown") mode.add(initial);
    const agent = facts?.agent || "Unknown";
    const models = new Set(samples.flatMap((p) => (p.model ? [p.model] : [])));
    const model =
      (models.size > 1 ? "Mixed" : models.size === 1 ? [...models][0] : undefined) ||
      m?.model ||
      archive?.model ||
      "Unknown";
    const row: Row = {
      ...totals,
      key,
      id: s.id,
      workspaceId,
      path,
      project: aliases.get(path)?.name ?? labelPath(path),
      title: s.title || "Untitled session",
      date,
      created,
      agent,
      source: s.source,
      model,
      permission: mode.size > 1 ? "Mixed" : ([...mode][0] ?? initial),
      messages: archive?.messageCount ?? totals.messages,
      archived: !!archive,
      workflowId: s.workflowId,
      duration: all.length === samples.length ? (m?.durationMs ?? totals.active) : totals.active,
      status: archive
        ? "archived"
        : /^(running|active|in_progress)$/.test(facts?.status ?? "") ||
            totals.tools.some((t) => t.state === "pending")
          ? "active"
          : "historical",
      fallback: samples.some((p) => p.at == null),
      unreadable: facts?.unreadable ?? 0,
      profile: facts?.profile ?? "",
      interaction: facts?.interaction ?? "",
    };
    if (f.permission && mode.has(f.permission)) row.permission = f.permission;
    if (f.model && models.has(f.model)) row.model = f.model;
    if (m)
      measurements.set(m, {
        ...range,
        date: s.date,
        totals,
        row,
        header: s,
        filters: f,
        alias: aliases.get(path),
      });
    if (withinLimits(row, f)) makeProject(path).rows.push(row);
  };
  for (const ws of data.workspaces) {
    const path = normalize(ws.path || ws.name);
    for (const s of ws.sessions) liveIds.add(s.id);
    if ((f.source && ws.source !== f.source) || !eligible(path, f.rules)) continue;
    for (const s of ws.sessions) add(path, ws.id, s);
    for (const run of ws.workflows) {
      if (f.status === "archived") continue;
      const project = makeProject(path);
      const ids = new Set(project.rows.filter((row) => row.workspaceId === ws.id).map((row) => row.id));
      const prune = (nodes: WorkflowRun["steps"]): WorkflowRun["steps"] =>
        nodes.flatMap((node) => {
          const children = prune(node.children);
          return node.sessionId && !ids.has(node.sessionId) && !children.length
            ? []
            : [
                {
                  ...node,
                  sessionId: node.sessionId && ids.has(node.sessionId) ? node.sessionId : null,
                  children,
                },
              ];
        });
      const steps = prune(run.steps);
      if (
        project.rows.some((row) => row.workflowId === run.id) ||
        ((inRange(run.lastActivityAt, range) || inRange(run.createdAt, range)) &&
          !f.model &&
          !f.agent &&
          !f.permission &&
          !f.failure &&
          !f.subagent &&
          !f.tool &&
          !f.status &&
          !f.missingTokens &&
          !limits.some((key) => f.limits[key].some(Boolean)))
      ) {
        project.workflows.push({ workspaceId: ws.id, run: { ...run, steps } });
      }
    }
  }
  if (!f.status || f.status === "archived")
    for (const item of data.archives) {
      const path = normalize(item.path);
      if (!liveIds.has(item.id) && (!f.source || item.source === f.source) && eligible(path, f.rules))
        add(path, item.workspaceId, item, item);
    }
  const eligibleProjects = [...projects.values()].filter((p) => p.rows.length || p.workflows.length);
  for (const [index, p] of eligibleProjects.entries()) {
    p.rows.sort((a, b) => compare(a, b, sessionOrder));
    const before = oldProjects.get(p.key);
    if (
      before &&
      before.name === p.name &&
      !before.workflows.length &&
      !p.workflows.length &&
      identical(before.rows, p.rows)
    ) {
      eligibleProjects[index] = before;
      continue;
    }
    p.stats = aggregate(p.rows);
    for (const { run } of p.workflows)
      if (inRange(run.lastActivityAt, range)) p.stats.date = Math.max(p.stats.date, run.lastActivityAt);
  }
  eligibleProjects.sort(
    (a, b) =>
      Number(b.paths.some((path) => pins.includes(path))) -
        Number(a.paths.some((path) => pins.includes(path))) || compare(a, b, projectOrder),
  );
  // A group can contain a subset of the paths in a saved view. Keep the full group in the sidebar.
  const selected = !checked.size
    ? eligibleProjects
    : eligibleProjects.flatMap((p) => {
        const paths = p.paths.filter((path) => checked.has(path));
        if (!paths.length) return [];
        if (paths.length === p.paths.length) return [p];
        const rows = p.rows.filter((row) => checked.has(row.path));
        const workflows = p.workflows.filter(({ run }) => checked.has(normalize(run.workspacePath)));
        return rows.length || workflows.length
          ? [{ ...p, rows, paths, workflows, stats: aggregate(rows) }]
          : [];
      });
  const unchanged =
    previous &&
    previous.sessionOrder.by === sessionOrder.by &&
    previous.sessionOrder.asc === sessionOrder.asc &&
    previous.range.from === range.from &&
    previous.range.to === range.to &&
    identical(selected, previous.selected);
  const rows = unchanged
    ? previous.rows
    : selected.flatMap((p) => p.rows).sort((a, b) => compare(a, b, sessionOrder));
  return {
    sessionOrder,
    projects: eligibleProjects,
    selected,
    rows,
    stats: unchanged ? previous.stats : aggregate(rows),
    range,
    workflows: selected.flatMap((p) => p.workflows),
  };
}
export type Scope = ReturnType<typeof projectView>;

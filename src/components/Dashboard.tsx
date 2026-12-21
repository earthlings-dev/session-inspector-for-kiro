/** Overview and Tokens share the same filtered rows. Every drill-down preserves original session identities and independent measurement coverage. */
import { For, Show, createMemo, createSignal, Switch, Match } from "solid-js";
import { Coins, Layers, CalendarDays, Code, SlidersHorizontal, ArrowLeft } from "@lucide/solid";
import { Efficiency } from "./Efficiency";
import { ActivityHeatmap, Trend } from "./ActivityHeatmap";
import { tableOrder, type Columns } from "./Table";
import { useInspector } from "../lib/inspector";
import {
  activeTime,
  aggregate,
  count,
  rangeLabel,
  sum,
  type Row,
} from "../lib/scope";
import { calendar, formatDay } from "../lib/activity";
import { formatCount, formatDuration } from "../lib/format";
import { statusLabel } from "../lib/workflow";

const percent = (a: number | null, b: number | null) => (a == null || !b ? "—" : count((a * 100) / b) + "%");
const ratio = (a: number | null, b: number) => (a == null || !b ? "—" : count(a / b));
const colors = ["#a78bfa", "#34d399", "#8895ac", "#fbbf24", "#60a5fa"];
function change(value: number | null, previous: number | null) {
  if (value == null || previous == null) return "—";
  if (!previous) return value ? "New" : "No change";
  const delta = ((value - previous) / previous) * 100;
  return (delta > 0 ? "+" : "") + count(delta) + "%";
}
function inspect(rows: Row[], name: string) {
  return { rows, name, stats: aggregate(rows) };
}
type Breakdown = "project" | "agent" | "model" | "permission" | "source" | "profile" | "interaction";
function grouped(rows: Row[], key: Breakdown) {
  const groups = new Map<string, Row[]>();
  for (const r of rows) {
    const name = r[key] || "Unknown";
    const list = groups.get(name) ?? [];
    list.push(r);
    groups.set(name, list);
  }
  return [...groups].map(([name, items]) => inspect(items, name));
}
function DataNote() {
  const x = useInspector();
  const stats = () => x.report().stats;
  const missing = () => stats().sessions - stats().coverage;
  const fallback = () => x.report().rows.filter((r) => r.fallback).length;
  return (
    <div class="pills muted">
      <Show when={x.hasTokens()}>
      <span>
        {count(stats().coverage)} of {count(stats().sessions)} sessions report tokens
      </span>
      <Show when={missing()}>
        <button
          class="link"
          onClick={() => {
            x.filter({ missingTokens: true });
            x.showSessions();
          }}
        >
          View {count(missing())} missing
        </button>
      </Show>
      {stats().estimated && <span class="warning">Includes estimated tokens</span>}
      </Show>
      <span title="Sum of recorded metering entries. Session text and tool output are never priced by the inspector.">
        {formatCount(x.report().rows.filter((r) => r.credits != null).length, "session")} with recorded credits
      </span>
      {stats().creditsEstimated && <span class="warning">Includes estimated credits</span>}
      {fallback() > 0 && <span>{count(fallback())} sessions include activity dated by session metadata</span>}
    </div>
  );
}
function Indicators(props: { tokens: boolean }) {
  const x = useInspector(),
    current = () => x.report(),
    prior = x.previous;
  const list = createMemo(() => {
    const a = current().stats,
      b = prior()?.stats;
    if (props.tokens)
      return [
        {
          title: "Total tokens",
          value: a.tokens,
          prev: b?.tokens,
          icon: Code,
          detail: a.estimated ? "Includes estimates" : "Reported totals",
        },
        {
          title: "Input",
          value: a.input,
          prev: b?.input,
          icon: ArrowLeft,
          detail: count(a.cached) + " cached",
        },
        {
          title: "Output",
          value: a.output,
          prev: b?.output,
          icon: Code,
          detail: count(a.reasoning) + " reasoning",
        },
        {
          title: "Cache writes",
          value: a.cacheWrite,
          prev: b?.cacheWrite,
          icon: Layers,
          detail: percent(a.cacheHits, a.eligibleInput) + " read hit rate",
        },
      ];
    const old = prior();
    return [
      {
        title: "Sessions",
        value: a.sessions,
        prev: b?.sessions,
        icon: Layers,
        detail:
          count(
            current().rows.filter((r) => r.created >= current().range.from && r.created < current().range.to)
              .length,
          ) + " started",
      },
      {
        title: "Tokens",
        value: a.tokens,
        prev: b?.tokens,
        icon: Code,
        detail: count(a.coverage) + " with totals",
      },
      {
        title: "Credits",
        value: a.credits,
        prev: b?.credits,
        icon: Coins,
        detail: ratio(a.credits, current().rows.filter((r) => r.credits != null).length) + " per session",
      },
      {
        title: "Active days",
        value: calendar(current().rows, current().range).active,
        prev: old ? calendar(old.rows, old.range).active : undefined,
        icon: CalendarDays,
        detail: formatCount(a.turns, "execution"),
      },
    ].filter((item) => item.title !== "Tokens" || x.hasTokens());
  });
  return (
    <div class="kpis">
      <For each={list()}>
        {(entry) => {
          const Icon = entry.icon;
          return (
            <button
              class="kpi"
              title={entry.title + " · " + count(entry.value)}
              onClick={() => {
                if (entry.title === "Tokens") x.navigate("tokens");
                else if (entry.title === "Sessions") x.showSessions();
                else
                  x.save({
                    metric: entry.title === "Credits" ? "Credits" : props.tokens ? "Tokens" : "Sessions",
                  });
              }}
            >
              <span class="line">
                <Icon size={15} />
                {entry.title}
              </span>
              <strong>{count(entry.value)}</strong>
              <small>{entry.detail}</small>
              {entry.prev !== undefined && <small>{change(entry.value, entry.prev)} vs. prior period</small>}
            </button>
          );
        }}
      </For>
    </div>
  );
}
const sessionColumns: Columns<Row> = {
  Session: (r) => r.title, Project: (r) => r.project, Activity: (r) => r.date || null,
  Input: (r) => r.input, Output: (r) => r.output, Tokens: (r) => r.tokens,
  Credits: (r) => r.credits, Duration: (r) => r.duration, Failures: (r) => r.failures,
};
const columnsFor = <T,>(columns: Columns<T>, tokens: boolean) =>
  Object.keys(columns).filter((k) => tokens || !["Input", "Output", "Tokens", "Median"].includes(k));
export function SessionTable(props: { rows: Row[]; title?: string; limit?: number }) {
  const x = useInspector();
  const [extra, setExtra] = createSignal(0);
  const size = () => props.limit ? props.limit + extra() : x.pageSize();
  const table = tableOrder(props.limit ? "Credits" : "Activity");
  const ordered = createMemo(() => table.sort(props.rows, sessionColumns));
  const pick = (r: Row) => {
    if (!r.archived) x.open(r.workspaceId, r.id);
  };
  return (
    <section class="card">
      <div class="between">
        <h3>
          {props.title ?? "Sessions"} · {count(props.rows.length)}
        </h3>
      </div>
      <div class="tableWrap">
        <table>
          <table.Headers names={columnsFor(sessionColumns, x.hasTokens())} text={["Session", "Project"]} />
          <tbody>
            <For each={ordered().slice(0, size())}>
              {(r) => (
                <tr class="clickable" onClick={() => pick(r)}>
                  <td>
                    <button class="link" disabled={r.archived} title={r.path + " · " + r.title}>
                      {r.title}
                    </button>
                    <small>
                      {r.archived
                        ? "Archived"
                        : "Agent " +
                          r.agent +
                          " · Model " +
                          r.model +
                          " · Permission " +
                          (r.permission === "Unknown" ? "Not recorded" : r.permission)}
                    </small>
                    {props.limit && (
                      <span class="pill">{percent(r.credits, x.report().stats.credits)} of credits</span>
                    )}
                  </td>
                  <td title={r.path}>{r.project}</td>
                  <td title={new Date(r.date).toLocaleString()}>{r.date ? formatDay(r.date) : "—"}</td>
                  <Show when={x.hasTokens()}>
                  <td>{count(r.input)}</td>
                  <td>{count(r.output)}</td>
                  <td title={count(r.tokens)}>
                    {r.estimated ? "≈" : ""}
                    {count(r.tokens)}
                  </td>
                  </Show>
                  <td>
                    {r.creditsEstimated ? "≈" : ""}
                    {count(r.credits)}
                  </td>
                  <td>{r.duration != null ? formatDuration(r.duration) : "—"}</td>
                  <td class={r.failures ? "bad" : ""}>{count(r.failures)}</td>
                </tr>
              )}
            </For>
          </tbody>
        </table>
      </div>
      <Show when={size() < ordered().length}>
        <button class="link" onClick={() => (props.limit ? setExtra : x.setPageSize)((n) => n + 50)}>
          Show more sessions
        </button>
      </Show>
    </section>
  );
}
function BreakdownTable(props: { project?: boolean }) {
  const x = useInspector();
  const [dimension, setDimension] = createSignal<Breakdown>(props.project ? "project" : "model");
  const table = tableOrder("Credits");
  const columns: Columns<ReturnType<typeof inspect>> = {
    Name: (r) => r.name, Sessions: (r) => r.stats.sessions,
    Input: (r) => r.stats.input, Output: (r) => r.stats.output, Tokens: (r) => r.stats.tokens,
    Median: (r) => r.stats.median, Credits: (r) => r.stats.credits,
    "Credit share": (r) => x.report().stats.credits ? r.stats.credits : null,
    "Failure rate": (r) => r.stats.tools.length ? r.stats.failures / r.stats.tools.length : null,
  };
  const [expanded, setExpanded] = createSignal(false);
  const entries = createMemo(() => {
    const data =
      dimension() === "project"
        ? x.report().selected.map((p) => ({ ...inspect(p.rows, p.name), paths: p.paths }))
        : grouped(x.report().rows, dimension());
    return table.sort(data, columns);
  });
  function show(entry: ReturnType<typeof inspect>) {
    if (dimension() === "project") {
      x.showProject((entry as typeof entry & { paths: string[] }).paths);
      return;
    }
    if (dimension() === "profile" || dimension() === "interaction") {
      x.setDrill(dimension() + " · " + entry.name);
      return;
    }
    x.filter({ [dimension()]: entry.name });
    x.showSessions();
  }
  return (
    <section class="card">
      <div class="between">
        {props.project ? (
          <h3>Project comparison</h3>
        ) : (
          <select
            aria-label="Compare by"
            value={dimension()}
            onChange={(e) => {
              setDimension(e.currentTarget.value as Breakdown);
              x.setDrill("");
            }}
          >
            <option value="model">Model usage</option>
            <option value="agent">Agents</option>
            <option value="permission">Permission modes</option>
            <option value="source">Storage formats</option>
            <option value="profile">Profiles</option>
            <option value="interaction">Interaction modes</option>
          </select>
        )}
      </div>
      <div class="tableWrap">
        <table>
          <table.Headers names={columnsFor(columns, x.hasTokens())} text={["Name"]} />
          <tbody>
            <For each={entries().slice(0, expanded() ? undefined : 6)}>
              {(entry) => (
                <tr>
                  <td>
                    <button class="link" title={entry.rows[0]?.path} onClick={() => show(entry)}>
                      {entry.name}
                    </button>
                  </td>
                  <td>{count(entry.stats.sessions)}</td>
                  <Show when={x.hasTokens()}>
                    <td>{count(entry.stats.input)}</td>
                    <td>{count(entry.stats.output)}</td>
                    <td>{count(entry.stats.tokens)}</td>
                    <td>{count(entry.stats.median)}</td>
                  </Show>
                  <td>{count(entry.stats.credits)}</td>
                  <td>{percent(entry.stats.credits, x.report().stats.credits)}</td>
                  <td>{percent(entry.stats.failures, entry.stats.tools.length)}</td>
                </tr>
              )}
            </For>
          </tbody>
        </table>
      </div>
      {entries().length > 6 && (
        <button class="link" onClick={() => setExpanded(!expanded())}>
          {expanded() ? "Show fewer" : "Show all " + count(entries().length)}
        </button>
      )}
      <For each={entries().filter((entry) => x.drill() === dimension() + " · " + entry.name)}>
        {(entry) => <SessionTable rows={entry.rows} title={entry.name} />}
      </For>
    </section>
  );
}
function Permissions() {
  const x = useInspector();
  const list = createMemo(() =>
    grouped(x.report().rows, "permission").sort((a, b) => b.rows.length - a.rows.length),
  );
  return (
    <section class="card">
      <h3>Permission mode</h3>
      <div class="segments">
        <For each={list()}>
          {(item, i) => (
            <button
              title={item.name}
              aria-label={item.name}
              style={{ background: colors[i()], width: percent(item.rows.length, x.report().rows.length) }}
              onClick={() => x.filter({ permission: item.name })}
            />
          )}
        </For>
      </div>
      <div class="pills">
        <For each={list()}>
          {(item, i) => (
            <button class="line" onClick={() => x.filter({ permission: item.name })}>
              <span class="dot" style={{ background: colors[i()] }} />
              {item.name}
              <small>
                {percent(item.rows.length, x.report().rows.length)} · {count(item.rows.length)}
              </small>
            </button>
          )}
        </For>
      </div>
    </section>
  );
}
export function Tools() {
  const x = useInspector();
  const table = tableOrder("Calls");
  const [expanded, setExpanded] = createSignal(false);
  const summary = createMemo(() => {
    const map = new Map<string, {
      name: string; calls: number; success: number; error: number; pending: number; unknown: number;
      repeated: number; duration: number | null;
    }>();
    const categories = new Map<string, number>();
    for (const op of x.report().stats.tools) {
      let row = map.get(op.name);
      if (!row) {
        row = { name: op.name, calls: 0, success: 0, error: 0, pending: 0, unknown: 0, repeated: 0, duration: null };
        map.set(op.name, row);
      }
      row.calls++;
      row[op.state]++;
      if (op.repeated) row.repeated++;
      if (op.durationMs != null) row.duration = (row.duration ?? 0) + op.durationMs;
      if (op.error) categories.set(op.error, (categories.get(op.error) ?? 0) + 1);
    }
    return { groups: [...map.values()], categories: [...categories].sort((a,b) => b[1] - a[1]) };
  });
  const groups = () => summary().groups;
  const columns: Columns<ReturnType<typeof groups>[number]> = {
    Tool: (r) => r.name, Calls: (r) => r.calls, Success: (r) => r.success, Failures: (r) => r.error,
    Pending: (r) => r.pending, Unknown: (r) => r.unknown, Repeated: (r) => r.repeated, "Wait time": (r) => r.duration,
  };
  const ordered = createMemo(() => table.sort(groups(), columns));
  const failures = createMemo(() =>
    x
      .scope()
      .rows.filter((row) => row.failures)
      .sort((a, b) => b.failures - a.failures),
  );
  return (
    <section class="card">
      <div class="between">
        <h3>Tool reliability</h3>
        <button
          class="link"
          onClick={() => {
            x.filter({ failure: true });
            x.showSessions();
          }}
        >
          {count(x.report().stats.failures)} failures ·{" "}
          {percent(x.report().stats.failures, x.report().stats.tools.length)}
        </button>
      </div>
      <div class="tableWrap">
        <table>
          <table.Headers names={Object.keys(columns)} text={["Tool"]} />
          <tbody>
            <For each={ordered().slice(0, expanded() ? undefined : 6)}>
              {({name, calls, duration, success, error, pending, unknown, repeated}) => {
                return (
                  <tr>
                    <td>
                      <button
                        class="link"
                        onClick={() => {
                          x.filter({ tool: name });
                          x.showSessions();
                        }}
                      >
                        {name}
                      </button>
                    </td>
                    {[calls, success, error, pending, unknown, repeated].map((value) => <td>{count(value)}</td>)}
                    <td>{duration == null ? "—" : formatDuration(duration)}</td>
                  </tr>
                );
              }}
            </For>
          </tbody>
        </table>
      </div>
      {groups().length > 6 && (
        <button class="link" onClick={() => setExpanded(!expanded())}>
          {expanded() ? "Show fewer" : "All tools"}
        </button>
      )}
      <div class="pills">
        {summary().categories.map(([category, occurrences]) => (
          <button class="pill" onClick={() => x.setDrill(category)}>
            {category.replaceAll("_", " ")} ·{" "}
            {count(occurrences)}
          </button>
        ))}
      </div>
      <For
        each={failures()
          .filter((r) => !x.drill() || r.tools.some((t) => t.error === x.drill()))
          .slice(0, 5)}
      >
        {(r) => (
          <button
            class="between link"
            onClick={() =>
              x.open(
                r.workspaceId,
                r.id,
                "",
                r.samples.find((p) =>
                  p.tools?.some((t) => t.state === "error" && (!x.drill() || t.error === x.drill())),
                )?.message ?? null,
              )
            }
          >
            {r.title}
            <small>{count(r.failures)} failures</small>
          </button>
        )}
      </For>
      {x.drill() && (
        <button class="quiet" onClick={() => x.setDrill("")}>
          Clear drill-down
        </button>
      )}
    </section>
  );
}
function Context() {
  const x = useInspector(),
    stats = () => x.report().stats;
  const elapsed = createMemo(() => activeTime(x.report().rows, x.report().range));
  const spans = createMemo(() =>
    sum(
      x
        .scope()
        .rows.filter((row) => row.source !== "ide")
        .map((row) => row.duration),
    ),
  );
  const highest = createMemo(() =>
    x
      .scope()
      .rows.filter((r) => r.peak != null)
      .sort((a, b) => b.peak! - a.peak!)
      .slice(0, 5),
  );
  return (
    <section class="card">
      <h3>Context and duration</h3>
      <div class="pills">
        <span>Peak {stats().peak == null ? "—" : count(stats().peak) + "%"}</span>
        <span>· {count(stats().compactions)} compactions</span>
        <span>· {count(stats().resets)} resets</span>
      </div>
      <span class="muted">
        Recorded execution time · {stats().active == null ? "—" : formatDuration(stats().active!)} · Active
        without overlap · {elapsed() == null ? "—" : formatDuration(elapsed()!)}
      </span>
      <span class="muted">
        Combined CLI and Unified session spans · {spans() == null ? "—" : formatDuration(spans()!)} · Includes
        idle time and overlapping sessions.
      </span>
      <For each={highest()}>
        {(row) => (
          <button class="between link" onClick={() => x.open(row.workspaceId, row.id)}>
            {row.title}
            <small>{count(row.peak)}% peak</small>
          </button>
        )}
      </For>
    </section>
  );
}
export function Dashboard() {
  const x = useInspector(),
    scope = x.report;
  const tokens = () => x.view() === "tokens" && x.hasTokens();
  const enabled = (name: string) => x.prefs().panels.includes(name);
  const dates = createMemo(() => calendar(scope().rows, scope().range));
  const summary = () => scope().stats;
  const turnCount = () => summary().samples.filter((p) => p.tokens?.total != null).length;
  return (
    <div class="page">
      <header class="between">
        <h2>
          {tokens()
            ? "Token usage"
            : scope().selected.length === 1
              ? scope().selected[0]?.name + " · Overview"
              : "Usage overview"}
        </h2>
        <div class="pills muted">
          {rangeLabel(scope().range)}
          {x.filters().period !== "all" && (
            <label class="line">
              <input
                type="checkbox"
                checked={x.prefs().compare}
                onChange={(e) => x.save({ compare: e.currentTarget.checked })}
              />
              Compare prior
            </label>
          )}
          <button class="control" onClick={() => x.setPanel("layout")}>
            <SlidersHorizontal size={14} />
            Customize
          </button>
        </div>
      </header>
      <Switch>
        <Match when={!scope().rows.length && !scope().workflows.length}>
          <section class="card">
            <h3>{x.pending() ? "Reading local sessions…" : "No matching sessions"}</h3>
            <p class="muted">
              {x.error() || "Change the date range or review the project and path filters."}
            </p>
            <button class="link" onClick={() => x.setPanel("rules")}>
              Review path rules
            </button>
          </section>
        </Match>
        <Match when={true}>
          <Indicators tokens={tokens()} />
          <DataNote />
          <Show when={tokens()}>
            <Efficiency />
            <div class="pills muted">
              Average per measured session · {ratio(summary().tokens, summary().coverage)} · Median ·{" "}
              {count(summary().median)} · Per measured turn · {ratio(summary().tokens, turnCount())} · Cached
              input · {count(summary().cached)}
            </div>
            <Show when={!summary().coverage}>
              <p class="warning">
                These sessions have no reported token totals. Credits and context percentages cannot supply
                the missing counts.
              </p>
            </Show>
            <Show when={summary().streamEstimate != null}>
              <span class="muted">
                Kiro estimates {count(summary().streamEstimate)} streamed tokens. These are separate from
                reported token totals.
              </span>
            </Show>
            <small class="muted">
              Missing counters are shown as —. Cache and reasoning details are never added to reported totals.
            </small>
          </Show>
          <Show when={!tokens() && enabled("Activity")}>
            <ActivityHeatmap calendar={dates()} />
          </Show>
          <Show when={enabled("Trends")}>
            <Show when={x.view()} keyed>
              {(view) => <Trend calendar={dates()} tokens={view === "tokens"} />}
            </Show>
          </Show>
          <Show when={enabled("Projects") && scope().selected.length > 1}>
            <BreakdownTable project />
          </Show>
          <Show when={tokens() || (enabled("Projects") && scope().selected.length === 1)}>
            <SessionTable
              rows={scope().rows}
              title="Sessions"
              {...(tokens() ? {} : { limit: 6 })}
            />
          </Show>
          <Show when={enabled("Permissions") && !tokens()}>
            <Permissions />
          </Show>
          <Show when={enabled("Breakdowns")}>
            <BreakdownTable />
          </Show>
          <Show when={enabled("Tools") && !tokens() && summary().tools.length > 0}>
            <Tools />
          </Show>
          <Show when={enabled("Context")}>
            <Context />
          </Show>
          <Show when={enabled("Workflows") && !tokens()}>
            <section class="card">
              <h3>Workflows and subagents</h3>
              <p>
                {count(scope().workflows.length)} runs · {count(summary().subagents)} subagent calls
              </p>
              <For each={scope().workflows}>
                {(entry) => (
                  <div class="between">
                    <span>{entry.run.name}</span>
                    <small>
                      {statusLabel(entry.run.status)} · {count(entry.run.totalCredits)} lifetime credits
                    </small>
                  </div>
                )}
              </For>
            </section>
          </Show>
        </Match>
      </Switch>
    </div>
  );
}

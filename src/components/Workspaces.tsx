/** Compare original working directories or their local groups. Navigation always uses recorded paths. */
import { createMemo, createSignal, For, Show } from "solid-js";
import { aggregate, count, labelPath, normalize, type Row, type Scope } from "../lib/scope";
import { useInspector } from "../lib/inspector";
import { Dashboard, SessionTable } from "./Dashboard";
import { amount, calendar, series, formatDay } from "../lib/activity";

function partition(scope: Scope, groups: boolean) {
  if (groups) return scope.selected;
  const sets = new Map<string, Row[]>();
  for (const r of scope.rows) {
    const list = sets.get(r.path) ?? [];
    list.push(r);
    sets.set(r.path, list);
  }
  for (const { run } of scope.workflows) {
    const path = normalize(run.workspacePath);
    if (!sets.has(path)) sets.set(path, []);
  }
  return [...sets].map(([path, rows]) => ({
    key: path,
    name: labelPath(path),
    paths: [path],
    rows,
    stats: aggregate(rows),
  }));
}
const columns = {
  name: "Workspace",
  sessions: "Sessions",
  turns: "Executions",
  tokens: "Tokens",
  credits: "Credits",
  failures: "Failures",
  date: "Last active",
};
type Column = keyof typeof columns;
const ratio = (a: number | null, b: number) => (a == null || !b ? "—" : count(a / b, true));

/** Selecting an individual directory reuses the filtered dashboard and its drill-downs. */
export function Workspaces() {
  const x = useInspector();
  const [sort, setSort] = createSignal<{ key: Column; asc: boolean }>({ key: "date", asc: false });
  const [limit, setLimit] = createSignal(50);
  const groups = () => x.workMode() === "groups";
  const items = createMemo(() => {
    const { key, asc } = sort();
    return [...partition(x.scope(), groups())].sort((a, b) => {
      if (key === "name") return a.name.localeCompare(b.name) * (asc ? 1 : -1);
      const left = a.stats[key],
        right = b.stats[key];
      if (left == null || right == null) return Number(left == null) - Number(right == null);
      return (left - right) * (asc ? 1 : -1);
    });
  });
  const old = createMemo(
    () => new Map((x.previous() ? partition(x.previous()!, groups()) : []).map((p) => [p.key, p.stats])),
  );
  const single = () => x.filters().paths.length > 0 && items().length === 1;
  const lines = createMemo(() => {
    if (x.filters().paths.length === 0 || items().length < 2 || !x.scope().rows.length) return [];
    const colors = ["#34d399", "#a78bfa", "#60a5fa", "#fbbf24", "#fb7185", "#5eead4"];
    const daily = calendar(x.scope().rows, x.scope().range).daily;
    const range = { from: daily[0]?.from ?? 0, to: x.scope().range.to };
    const rows = items()
      .slice(0, 6)
      .map((p, i) => ({
        p,
        color: colors[i]!,
        points: series(calendar(p.rows, range).daily).buckets.map((b) => ({
          n: amount(b, "Sessions") ?? 0,
          date: b.from,
        })),
      }));
    const max = Math.max(1, ...rows.map((row) => Math.max(...row.points.map((pt) => pt.n))));
    return rows.map((row) => ({
      ...row,
      coords: row.points
        .map((pt, i) => [(i * 600) / Math.max(1, row.points.length - 1), 100 - (pt.n * 96) / max].join(","))
        .join(" "),
    }));
  });
  return (
    <>
      <div class="page workspacePage">
        <header class="between">
          <h2>Workspaces</h2>
          <div class="pills">
            {(["paths", "groups"] as const).map((mode) => (
              <button
                class="control"
                aria-pressed={x.workMode() === mode ? "true" : "false"}
                onClick={() => {
                  x.record();
                  x.setWorkMode(mode);
                }}
              >
                {mode === "paths" ? "Directories" : "Combined projects"}
              </button>
            ))}
            <Show when={x.filters().paths.length}>
              <button class="link" onClick={() => x.selectPaths([])}>
                All workspaces
              </button>
            </Show>
          </div>
        </header>
        <Show when={x.scope().selected.length === 1 && x.scope().selected[0]!.paths.length > 1}>
          <div class="pills">
            <For each={x.scope().selected[0]!.paths}>
              {(path) => (
                <button class="pill" onClick={() => x.showProject([path])}>
                  {path}
                </button>
              )}
            </For>
          </div>
        </Show>
        <Show when={!single()}>
          <section class="card">
            <div class="between">
              <h3>
                {items().length}{" "}
                {groups()
                  ? items().length === 1
                    ? "project"
                    : "projects"
                  : items().length === 1
                    ? "directory"
                    : "directories"}
              </h3>
              <small>Check projects in the sidebar to compare them</small>
            </div>
            <div class="tableWrap">
              <table>
                <thead>
                  <tr>
                    {(Object.keys(columns) as Column[]).map((key) => (
                      <th>
                        <button
                          onClick={() =>
                            setSort({ key, asc: sort().key === key ? !sort().asc : key === "name" })
                          }
                        >
                          {columns[key]}
                          {sort().key === key ? (sort().asc ? " ↑" : " ↓") : ""}
                        </button>
                      </th>
                    ))}
                    <th>Credit share</th>
                    <th>Tokens / session</th>
                    <th>Credits / session</th>
                    <th>Failure rate</th>
                    <th>Prior credits</th>
                    <th>Change in credits</th>
                    <th>Change in tokens</th>
                    <th>Models</th>
                    <th>Permissions</th>
                  </tr>
                </thead>
                <tbody>
                  <For each={items().slice(0, limit())}>
                    {(item) => {
                      const s = item.stats;
                      return (
                        <tr>
                          <td>
                            <button class="link" onClick={() => x.showProject(item.paths)}>
                              {item.name}
                            </button>
                            <small class="pathText">{item.paths.join(" · ")}</small>
                          </td>
                          <td>{count(s.sessions)}</td>
                          <td>{count(s.turns)}</td>
                          <td>{count(s.tokens, true)}</td>
                          <td>{count(s.credits)}</td>
                          <td>{count(s.failures)}</td>
                          <td>{s.date ? new Date(s.date).toLocaleString() : "—"}</td>
                          <td>
                            {s.credits != null && x.scope().stats.credits
                              ? count((s.credits * 100) / x.scope().stats.credits!) + "%"
                              : "—"}
                          </td>
                          <td>{ratio(s.tokens, s.coverage)}</td>
                          <td>{ratio(s.credits, item.rows.filter((r) => r.credits != null).length)}</td>
                          <td>{s.tools.length ? ratio(s.failures * 100, s.tools.length) + "%" : "—"}</td>
                          <td>{count(old().get(item.key)?.credits)}</td>
                          {(["credits", "tokens"] as const).map((metric) => {
                            const earlier = old().get(item.key)?.[metric],
                              current = s[metric];
                            return (
                              <td>
                                {earlier == null || current == null
                                  ? "—"
                                  : (current > earlier ? "+" : "") + count(current - earlier, true)}
                              </td>
                            );
                          })}
                          <td>{[...new Set(item.rows.map((r) => r.model))].join(", ")}</td>
                          <td>{[...new Set(item.rows.map((r) => r.permission))].join(", ")}</td>
                        </tr>
                      );
                    }}
                  </For>
                </tbody>
              </table>
            </div>
            <Show when={items().length > limit()}>
              <button class="link" onClick={() => setLimit((n) => n + 50)}>
                Show more
              </button>
            </Show>
          </section>
          <Show when={lines().length}>
            <section class="card">
              <h3>Session trends · first {lines().length} in table order</h3>
              <svg viewBox="-2 0 604 104" class="comparison" aria-label="Sessions per period by workspace">
                <For each={lines()}>
                  {(row) => (
                    <polyline fill="none" stroke={row.color} stroke-width={2} points={row.coords}>
                      <title>{row.p.name}</title>
                    </polyline>
                  )}
                </For>
              </svg>
              <div class="between muted">
                {formatDay(lines()[0]!.points[0]!.date)}
                <span>{formatDay(lines()[0]!.points.at(-1)!.date)}</span>
              </div>
              <div class="pills">
                <For each={lines()}>
                  {(row) => (
                    <button
                      class="link"
                      style={{ color: row.color }}
                      title={row.points.map((pt) => formatDay(pt.date) + " · " + pt.n).join(" · ")}
                      onClick={() => x.showProject(row.p.paths)}
                    >
                      {row.p.name}
                    </button>
                  )}
                </For>
              </div>
            </section>
          </Show>
        </Show>
      </div>
      <Show when={single()}>
        <Dashboard />
        <div class="page">
          <SessionTable
            title="Recent sessions"
            rows={[...x.scope().rows].sort((a, b) => b.date - a.date).slice(0, 12)}
          />
        </div>
      </Show>
    </>
  );
}

import { expect, test } from "bun:test";
import {
  activeTime,
  compareCells,
  count,
  addDays,
  dateKey,
  defaults,
  eligible,
  interval,
  matches,
  projectView,
  sessionKey,
  summarize,
  updateData,
  type Filters,
  type Group,
  type HistoryData,
  type Rule,
  type Sample,
} from "../src/lib/scope";
import { amount, calendar, combine, series, zoom } from "../src/lib/activity";

const today = new Date(2026, 2, 31, 9).getTime();
const weekAgo = addDays(today, -8);

test("hourly drill-down selects only activity in the chosen hour", () => {
  const history = data(["/first", "/second"]);
  history.measurements
    .get(sessionKey("w1", "s1"))!
    .facts.samples.push({ at: today + 3600000, credits: 42, turns: 1 });
  const week = scope(history, { period: "week" });
  const chart = calendar(week.rows, week.range);
  expect(chart.hourly.length).toBe(168);
  const ten = chart.hourly.find((bucket) => bucket.from === today + 3600000)!;
  const hour = scope(history, zoom(ten));
  expect(hour.stats.sessions).toBe(1);
  expect(hour.stats.credits).toBe(42);
  expect(hour.rows[0]?.id).toBe("s1");
});

test("overlapping activity and intervals crossing the cutoff count once", () => {
  const result = scope(data(["/first", "/second"]));
  const rows = result.rows.map((row, i) => ({
    ...row,
    samples: [{ at: today + i * 500, durationMs: 1000 }],
  }));
  expect(activeTime(rows, { from: today, to: today + 2000 })).toBe(1500);
  expect(activeTime(rows, { from: today, to: today + 1200 })).toBe(1200);
  expect(activeTime(result.rows, result.range)).toBeNull();
});

test("unavailable token counters stay outside minimum and maximum filters", () => {
  const history = data(["/first", "/second"]);
  history.measurements.get(sessionKey("w1", "s1"))!.facts.samples = [
    { at: today, credits: 19, streamEstimate: 40 },
  ];
  expect(scope(history, { missingTokens: true }).rows.map((r) => r.id)).toEqual(["s1"]);
  expect(
    scope(history, { limits: { ...defaults().limits, tokens: ["0", "120"] } }).rows.map((r) => r.id),
  ).toEqual(["s0"]);
  expect(scope(history).stats.coverage).toBe(1);
});
const rule: Rule = { action: "exclude", operator: "directory", enabled: true, value: "/xdg/" };
function data(paths: string[]): HistoryData {
  const source = "unified" as const;
  const workspaces = paths.map((path, index) => ({
    id: "w" + index,
    path,
    name: path.split("/").at(-1)!,
    source,
    sessionCount: 1,
    workflows: [],
    sessions: [{ id: "s" + index, title: "Test " + index, source, date: today }],
  }));
  const changes = workspaces.map((ws, index) => {
    const samples: Sample[] = [
      { at: weekAgo, message: 0, credits: index === 0 ? 750 : 1, turns: 1, permission: "Manual" },
      {
        at: today,
        message: 1,
        credits: index + 1,
        turns: 1,
        permission: "Auto",
        tokens: {
          input: 100,
          cached: 40,
          output: 20,
          cacheWrite: 12,
          reasoning: 10,
          total: 120,
          estimated: false,
        },
      },
    ];
    return {
      workspaceId: ws.id,
      id: ws.sessions[0]!.id,
      model: "agent model",
      durationMs: 7000,
      facts: {
        created: weekAgo,
        agent: "Kiro",
        profile: "",
        interaction: "vibe",
        permission: "Unknown",
        samples,
        status: "idle",
        unreadable: 0,
      },
    };
  });
  return updateData(
    { measurements: new Map(), workspaces: [], archives: [] },
    { revision: 1, full: true, workspaces, changes, invalid: 0 },
  );
}
const order = { by: "credits" as const, asc: false };
test("numeric displays group thousands while sorting raw values and keeping missing values last", () => {
  expect([count(1000), count(-1234567.895), count(null), count(0)]).toEqual(["1,000", "-1,234,567.9", "—", "0"]);
  const values = [1234, 21, 101, null, 0];
  expect(values.toSorted((a,b) => compareCells(a,b,true))).toEqual([0,21,101,1234,null]);
  expect(values.toSorted((a,b) => compareCells(a,b,false))).toEqual([1234,101,21,0,null]);
  expect(compareCells("Item 3", "Item 12", true)).toBeLessThan(0);
});
test("tool result rules change calls, rates, and matching sessions without changing the meter", () => {
  const history = data(["/one"]);
  const sample = history.measurements.get(sessionKey("w0", "s0"))!.facts.samples[1]!;
  sample.tools = ["http_forbidden", "http_unauthorized", "timeout"].map((error) => ({
    name: "fetch", state: "error", error, repeated: false, durationMs: 5,
  }));
  const resultRules: Rule[] = [
    { ...rule, operator: "exact", value: "HTTP forbidden" },
    { ...rule, operator: "contains", value: "unauthorized" },
  ];
  const filtered = scope(history, { resultRules, period: "week" });
  expect(filtered.stats.failures).toBe(1);
  expect(filtered.projects[0]?.stats.tools.map((t) => t.error)).toEqual(["timeout"]);
  expect(filtered.stats.credits).toBe(1);
  expect(scope(history, { resultRules: [...resultRules, { ...rule, action: "include", operator: "prefix", value: "http" }], failure: true }).rows).toHaveLength(0);
  expect(scope(history).stats.failures).toBe(3);
});
function scope(history: HistoryData, patch: Partial<Filters> = {}, groups: Group[] = []) {
  const filters = { ...defaults(), ...patch };
  return projectView(history, filters, groups, [], interval(filters, today), order, order);
}

test("directory rules stop at segment boundaries and exclusions take precedence", () => {
  expect(["/xdg", "/xdg/cache", "/xdg-other", "/work/xdg"].map((p) => eligible(p, [rule]))).toEqual([
    false,
    false,
    true,
    true,
  ]);
  const include = { ...rule, action: "include" as const, value: "/work" };
  expect(eligible("/work/a", [include, { ...rule, value: "/work/a", operator: "exact" }])).toBe(false);
  expect(eligible("/other", [include])).toBe(false);
  expect(eligible("/other", [{ ...include, value: "/other" }, include])).toBe(true);
  expect(eligible("/xdg", [{ ...rule, enabled: false }])).toBe(true);
  expect(matches("/work/lib/build/a", { ...rule, value: "**/build/**", operator: "glob" })).toBe(true);
  expect(matches("/work/lib/builder/a", { ...rule, value: "**/build/**", operator: "glob" })).toBe(false);
  expect(matches("C:\\work\\app", { ...rule, value: "C:/work", operator: "directory" })).toBe(true);
});
test("project merging preserves scope, identities, and the original data", () => {
  const history = data(["/one/app", "/two/app", "/xdg/temp"]);
  const original = structuredClone(history);
  const alias = { name: "Combined", paths: ["/one/app", "/two/app", "/xdg/temp"] };
  expect(scope(history).projects).toHaveLength(3);
  const result = scope(history, { paths: alias.paths, rules: [rule] }, [alias]);
  expect(result.projects).toHaveLength(1);
  expect(result.stats.sessions).toBe(2);
  expect(result.rows.map((r) => r.key)).toEqual([sessionKey("w0", "s0"), sessionKey("w1", "s1")]);
  expect(scope(history, {}, []).rows).toHaveLength(3);
  expect(history).toEqual(original);
});
test("period filters sort by event charges and count continuing sessions once", () => {
  const history = data(["/old", "/new"]);
  const week = scope(history, { period: "week" });
  expect(week.rows.map((r) => r.id)).toEqual(["s1", "s0"]);
  expect(week.projects[0]?.name).toBe("new");
  expect(week.stats.credits).toBe(3);
  expect(week.stats.sessions).toBe(2);
  expect(week.rows[0]?.permission).toBe("Auto");
  expect(scope(history).rows[0]?.permission).toBe("Mixed");
  expect(scope(history, { period: "week", offset: -1 }).stats.credits).toBe(751);
  const days = calendar(week.rows, week.range);
  expect(days.daily).toHaveLength(7);
  expect(days.active).toBe(1);
  expect(amount(days.daily.at(-1)!, "Tokens")).toBe(240);
  expect(series(days.daily).by).toBe("day");
  expect(combine(days.daily, "month").at(-1)?.sessions.size).toBe(2);
});
test("cache and reasoning details do not inflate token totals", () => {
  const stats = scope(data(["/a"])).stats;
  expect([stats.tokens, stats.input, stats.output, stats.cached, stats.cacheWrite, stats.reasoning]).toEqual([
    120, 100, 20, 40, 12, 10,
  ]);
  expect(summarize([{ at: today, credits: 0, streamEstimate: 500 }]).tokens).toBeNull();
  expect(summarize([{ at: today, credits: 0 }]).credits).toBe(0);
  expect(summarize([]).credits).toBeNull();
});
test("custom and rolling calendar ranges handle month boundaries", () => {
  const f = defaults();
  const range = interval({ ...f, period: "custom", start: "2024-02-29", end: "2024-02-29" }, today);
  expect(dateKey(range.to)).toBe("2024-03-01");
  const week = interval({ ...f, period: "week" }, today);
  expect(dateKey(week.from)).toBe("2026-03-25");
  expect(interval({ ...f, period: "week", offset: -1 }, today).to).toBe(week.from);
  expect(dateKey(interval({ ...f, period: "month" }, new Date(2026, 2, 30).getTime()).from)).toBe(
    "2026-02-28",
  );
});
test("an incremental update retains unchanged measurements and retires missing sessions", () => {
  const history = data(["/a", "/b", "/c"]);
  const sample = history.measurements.get(sessionKey("w1", "s1"))!;
  const next = updateData(history, {
    full: false,
    revision: 2,
    workspaces: history.workspaces.slice(1),
    invalid: 0,
    changes: [
      {
        ...sample,
        facts: { ...sample.facts, samples: [...sample.facts.samples, { at: today, credits: 10 }] },
      },
    ],
  });
  expect(next.measurements.has(sessionKey("w0", "s0"))).toBeFalse();
  expect(next.measurements.get(sessionKey("w2", "s2"))).toBe(
    history.measurements.get(sessionKey("w2", "s2")),
  );
  expect(scope(next, { period: "week" }).stats.credits).toBe(15);
});
test("large selections retain all sessions across project filters", () => {
  const history = data(Array.from({ length: 15000 }, (_, i) => "/p/" + (i % 250)));
  const selection = scope(history, { period: "week", paths: ["/p/5", "/p/8"] });
  expect(selection.projects).toHaveLength(250);
  expect(selection.stats.sessions).toBe(120);
  expect(selection.stats.tokens).toBe(14400);
}, 15000);

test("selecting one original path before a merge keeps just that path in reports and saved views", () => {
  const history = data(["/one/app", "/two/app", "/another"]);
  const selection = { paths: ["/one/app"] };
  const before = scope(history, selection);
  const grouped = scope(history, selection, [{ name: "Combined", paths: ["/one/app", "/two/app"] }]);
  expect(grouped.projects.find((p) => p.name === "Combined")?.stats.sessions).toBe(2);
  expect(grouped.selected[0]?.paths).toEqual(selection.paths);
  expect(grouped.stats).toEqual(before.stats);
  expect(grouped.rows.map((r) => r.path)).toEqual(selection.paths);
  expect(scope(history, selection, []).stats).toEqual(before.stats);
});
test("a notification with unchanged headers preserves other measurements", () => {
  const history = data(["/one", "/two"]);
  const next = updateData(history, {
    revision: 4,
    full: false,
    workspaces: [],
    changes: [],
    invalid: 0,
    sameHeaders: true,
    children: [["s0", "child"]],
  });
  expect(next.workspaces).toBe(history.workspaces);
  expect(next.measurements).toEqual(history.measurements);
});
test("time of week counts a session once and keeps each contributing date", () => {
  const history = data(["/one"]);
  const result = scope(history);
  const row = result.rows[0]!;
  const samples = [
    { at: today, turns: 1 },
    { at: addDays(today, -7), turns: 2 },
  ];
  const dates = calendar([{ ...row, samples }], result.range);
  const cell = dates.weekly[new Date(today).getDay() * 24 + 9]!;
  expect(cell.sessions.size).toBe(1);
  expect(amount(cell, "Executions")).toBe(3);
  expect(cell.dates.size).toBe(2);
});

test("an unrelated append preserves selected totals without freezing the global session sort", () => {
  const original = data(["/one", "/two", "/three"]);
  const f = { ...defaults(), paths: ["/one", "/two"] };
  const cache: import("../src/lib/scope").MeasurementCache = new WeakMap();
  const order = { by: "name", asc: true } as const,
    range = interval(f, today);
  const before = projectView(original, f, [], [], range, order, order, cache);
  const next = updateData(original, {
    revision: 2,
    full: false,
    sameHeaders: true,
    workspaces: [],
    changes: [structuredClone(original.measurements.get(sessionKey("w2", "s2"))!)],
    invalid: 0,
  });
  const changed = projectView(next, f, [], [], range, order, order, cache, before);
  expect(changed.stats).toBe(before.stats);
  expect(changed.rows).toBe(before.rows);
  const sorted = projectView(next, f, [], [], range, order, { ...order, asc: false }, cache, changed);
  expect(sorted.rows.map((r) => r.title)).toEqual(["Test 1", "Test 0"]);
});

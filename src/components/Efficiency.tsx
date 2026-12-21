/** Derive efficiency only from rows with both measurements. Each outlier links to the original conversation. */
import { createMemo, createSignal, For, Show } from "solid-js";
import { count, sum, type Row } from "../lib/scope";
import { useInspector } from "../lib/inspector";

function rate(
  rows: Row[],
  numerator: "tokens" | "credits" | "input",
  denominator: "turns" | "prompts" | "tokens" | "active" | "output",
  scale = 1,
) {
  const paired = rows.filter((r) => r[numerator] != null && (r[denominator] ?? 0) > 0);
  const n = sum(paired.map((r) => r[numerator])),
    d = sum(paired.map((r) => r[denominator]));
  return d && n != null ? count((n * scale) / d) : "—";
}
function threshold(values: number[]) {
  const sorted = values.sort((a, b) => a - b);
  return sorted.length < 5 ? Infinity : sorted[Math.ceil(sorted.length * 0.95) - 1]!;
}
function reasons(row: Row, limits: { tokens: number; duration: number; cost: number }) {
  const notes: string[] = [];
  if (row.tokens && row.tokens >= limits.tokens) notes.push("High tokens");
  if (row.turns && row.credits && row.credits / row.turns >= limits.cost)
    notes.push("High credits per execution");
  if (row.failures >= 2) notes.push(count(row.failures) + " failed calls");
  const repeats = row.tools.filter((t) => t.repeated).length;
  if (repeats >= 2) notes.push(count(repeats) + " repeated commands");
  if (row.compactions >= 2) notes.push(count(row.compactions) + " compactions");
  if ((row.peak ?? 0) >= 90) notes.push(count(row.peak) + "% peak context");
  if (
    row.duration &&
    row.duration >= limits.duration &&
    row.active != null &&
    row.active / row.duration < 0.2
  )
    notes.push("Long span · under 20% recorded active");
  return notes;
}
/** Show the paired denominators, compaction boundaries, and unusually costly sessions in the current scope. */
export function Efficiency() {
  const x = useInspector(),
    rows = () => x.report().rows;
  const [limit, setLimit] = createSignal(20);
  const extremes = createMemo(() => {
    const live = rows().filter((r) => !r.archived);
    const tokens = threshold(live.flatMap((r) => (r.tokens == null ? [] : [r.tokens])));
    const duration = threshold(live.flatMap((r) => (r.duration == null ? [] : [r.duration])));
    const costs = new Map<string, number[]>();
    for (const row of live)
      if (row.turns && row.credits != null) {
        const group = costs.get(row.model) ?? [];
        group.push(row.credits / row.turns);
        costs.set(row.model, group);
      }
    const limits = new Map([...costs].map(([name, values]) => [name, threshold(values)]));
    return live
      .flatMap((row) => {
        const flags = reasons(row, { tokens, duration, cost: limits.get(row.model) ?? Infinity });
        return flags.length ? [{ row, flags }] : [];
      })
      .sort((a, b) => b.flags.length - a.flags.length);
  });
  const compacted = createMemo(() =>
    rows().flatMap((row) => {
      if (!row.compactions || row.archived) return [];
      const at = row.samples.findIndex((s) => s.compactions);
      return [
        {
          row,
          before: sum(row.samples.slice(0, at).map((s) => s.tokens?.total)),
          after: sum(row.samples.slice(at + 1).map((s) => s.tokens?.total)),
        },
      ];
    }),
  );
  const metrics = createMemo(() => [
    ["Tokens / prompt", rate(rows(), "tokens", "prompts")],
    ["Tokens / execution", rate(rows(), "tokens", "turns")],
    ["Tokens / active minute", rate(rows(), "tokens", "active", 60000)],
    ["Credits / execution", rate(rows(), "credits", "turns")],
    ["Credits / million tokens", rate(rows(), "credits", "tokens", 1000000)],
    ["Input / output", rate(rows(), "input", "output")],
  ]);
  return (
    <section class="card">
      <div class="between">
        <h3>Efficiency</h3>
        <small>Only sessions reporting both measurements contribute</small>
      </div>
      <div class="pills">
        <For each={metrics()}>
          {(pair) => (
            <span class="pill">
              {pair[0]} · {pair[1]}
            </span>
          )}
        </For>
      </div>
      <Show when={compacted().length}>
        <details>
          <summary>Tokens before and after the first compaction · {count(compacted().length)} sessions</summary>
          <For each={compacted()}>
            {(entry) => (
              <button class="between link" onClick={() => x.open(entry.row.workspaceId, entry.row.id)}>
                {entry.row.title} · {count(entry.before)} → {count(entry.after)}
              </button>
            )}
          </For>
        </details>
      </Show>
      <details open={!!extremes().length}>
        <summary>Sessions to review · {count(extremes().length)}</summary>
        <small>
          High consumption and long spans start at the 95th percentile of at least five observations. Credit
          rates compare sessions using the same model.
        </small>
        <For each={extremes().slice(0, limit())}>
          {(entry) => (
            <div class="between">
              <button class="link" onClick={() => x.open(entry.row.workspaceId, entry.row.id)}>
                {entry.row.title}
              </button>
              <small>{entry.flags.join(" · ")}</small>
            </div>
          )}
        </For>
        <Show when={extremes().length > limit()}>
          <button class="link" onClick={() => setLimit((n) => n + 50)}>
            Show more sessions
          </button>
        </Show>
      </details>
    </section>
  );
}

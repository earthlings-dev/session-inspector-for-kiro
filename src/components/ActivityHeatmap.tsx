/** Use the selected time range for both charts. Calendar cells zoom into sessions while trend columns use wider intervals for long histories. */
import { createMemo, createSignal, For, Show } from "solid-js";
import { CalendarDays } from "@lucide/solid";
import { amount, formatDay, series, zoom, type Bucket, type CalendarData } from "../lib/activity";
import { count } from "../lib/scope";
import { metrics, useInspector } from "../lib/inspector";
import { formatDuration } from "../lib/format";

const palette = ["#202132", "#115244", "#057c60", "#0cb884", "#4de7b0"];
function description(bucket: Bucket, metric: string) {
  const value = amount(bucket, metric);
  const time =
    bucket.to - bucket.from === 3600000
      ? " · " + new Date(bucket.from).toLocaleTimeString(undefined, { hour: "numeric", minute: "numeric" })
      : "";
  return (
    formatDay(bucket.from) +
    (bucket.to - bucket.from > 90000000 ? " – " + formatDay(bucket.to - 1) : "") +
    " · " +
    new Date(bucket.from).getFullYear() +
    time +
    " · " +
    (metric === "Active time" && value !== null ? formatDuration(value) : count(value)) +
    " " +
    metric.toLowerCase() +
    (metric === "Sessions" ? "" : " · " + count(bucket.sessions.size) + " sessions")
  );
}
function drill(bucket: Bucket, x: ReturnType<typeof useInspector>) {
  x.filter(zoom(bucket));
  x.showSessions();
}
export function ActivityHeatmap(props: { calendar: CalendarData }) {
  const x = useInspector();
  const metric = () => x.prefs().metric === "Tokens" && !x.hasTokens() ? "Sessions" : x.prefs().metric;
  const [detail, setDetail] = createSignal("");
  const [pattern, setPattern] = createSignal(false);
  const [chosen, choose] = createSignal<number | null>(null);
  const days = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
  const layout = createMemo(() => {
    const { daily, hourly, weekly, length } = props.calendar;
    const first = new Date(daily[0]?.from ?? 0).getDay();
    const grid = pattern() || hourly.length > 0;
    const rows = pattern() || !grid ? days : daily.map((b) => days[new Date(b.from).getDay()]!);
    const marks: { column: number; label: string }[] = [];
    if (grid)
      for (let h = 0; h < 24; h += 3) marks.push({ column: h, label: String(h).padStart(2, "0") + "h" });
    else {
      let last = -5,
        month = -1;
      daily.forEach((b, i) => {
        const d = new Date(b.from),
          column = Math.floor((i + first) / 7);
        if (i > 0 && d.getDay() !== 0) return;
        const short = length <= 100;
        if (column - last < (short ? 2 : 3) || (!short && d.getMonth() === month)) return;
        last = column;
        month = d.getMonth();
        marks.push({
          column,
          label: short
            ? formatDay(b.from)
            : d.toLocaleDateString(undefined, {
                month: "short",
                ...(month === 0 || i === 0 ? { year: "2-digit" } : {}),
              }),
        });
      });
    }
    const buckets = pattern() ? weekly : grid ? hourly : daily;
    const cells = buckets.map((b, i) => {
      const d = new Date(b.from);
      const col = pattern() ? i % 24 : grid ? d.getHours() : Math.floor((i + first) / 7);
      const row = pattern()
        ? Math.floor(i / 24)
        : grid
          ? daily.findIndex((day) => b.from >= day.from && b.from < day.to)
          : d.getDay();
      const value = amount(b, metric());
      return { b, i, col, row, value };
    });
    const max = cells.reduce((n, item) => Math.max(n, item.value ?? 0), 0);
    return {
      cells,
      marks,
      rows,
      max,
      columns: grid ? 24 : Math.ceil((daily.length + first) / 7),
      size: grid ? 25 : length <= 100 ? 29 : 17,
    };
  });
  function title(b: Bucket, row: number, col: number) {
    const when = pattern()
      ? days[row] + " · " + col.toString().padStart(2, "0") + ":00"
      : description(b, metric());
    return (
      when +
      (pattern() ? " · " + count(b.sessions.size) + " sessions" : "") +
      " · " +
      count(b.messages ?? 0) +
      " messages · " +
      ["Executions", "Tokens", "Credits", "Failures"]
        .filter((m) => (m !== "Tokens" || x.hasTokens()) && (pattern() || m !== metric()))
        .map((m) => count(amount(b, m)) + " " + m.toLowerCase())
        .join(" · ")
    );
  }
  return (
    <section class="card">
      <div class="between">
        <h3 class="line">
          <CalendarDays size={16} />
          Activity
        </h3>
        <div class="line">
          <select
            aria-label="Calendar layout"
            value={pattern() ? "week" : "calendar"}
            onChange={(e) => {
              setPattern(e.currentTarget.value === "week");
              choose(null);
              setDetail("");
            }}
          >
            <option value="calendar">Calendar</option>
            <option value="week">Time of week</option>
          </select>
          <select
            aria-label="Activity metric"
            value={metric()}
            onChange={(e) => {
              x.save({ metric: e.currentTarget.value });
              setDetail("");
            }}
          >
            {metrics.filter((m) => m !== "Tokens" || x.hasTokens()).map((m) => (
              <option>{m}</option>
            ))}
          </select>
        </div>
      </div>
      <div
        class="calendar"
        style={{
          "grid-template-columns":
            "40px repeat(" + Math.max(1, layout().columns) + ", minmax(13px," + layout().size + "px))",
          "grid-template-rows": "18px repeat(" + layout().rows.length + ", auto)",
        }}
      >
        <For each={layout().marks}>
          {(m) => <small style={{ "grid-column": String(m.column + 2), "grid-row": "1" }}>{m.label}</small>}
        </For>
        <For each={layout().rows}>
          {(day, i) => (
            <small class="dayLabel" style={{ "grid-column": "1", "grid-row": String(i() + 2) }}>
              {day}
            </small>
          )}
        </For>
        <For each={layout().cells}>
          {(cell) => {
            const label = () => title(cell.b, cell.row, cell.col);
            return (
              <button
                aria-label={label()}
                title={label()}
                class={cell.value == null && cell.b.sessions.size ? "unmeasured" : ""}
                style={{
                  "grid-column": String(cell.col + 2),
                  "grid-row": String(cell.row + 2),
                  "background-color":
                    palette[Math.ceil(Math.sqrt((cell.value ?? 0) / Math.max(layout().max, 1)) * 4)],
                }}
                onFocus={() => setDetail(label())}
                onMouseEnter={() => setDetail(label())}
                onClick={() => (pattern() ? choose(cell.i) : drill(cell.b, x))}
              />
            );
          }}
        </For>
      </div>
      <Show when={chosen() != null && pattern()}>
        <div class="pills">
          <For
            each={[...props.calendar.weekly[chosen()!]!.dates.values()]}
            fallback={<small>No recorded activity in this hour</small>}
          >
            {(b) => (
              <button class="pill" onClick={() => drill(b, x)}>
                {new Date(b.from).toLocaleString()}
              </button>
            )}
          </For>
        </div>
      </Show>
      <div class="between muted">
        <span>{detail() || "Select a cell to inspect sessions"}</span>
        <span class="line">
          0{" "}
          {palette.map((color) => (
            <span class="dot" style={{ background: color }} />
          ))}{" "}
          {metric() === "Active time" ? formatDuration(layout().max) : count(layout().max)} · Hatched =
          missing
        </span>
      </div>
    </section>
  );
}
export function Trend(props: { calendar: CalendarData; tokens: boolean }) {
  const x = useInspector();
  const [hint, setHint] = createSignal("");
  const [chosen, setChoice] = createSignal("");
  const choice = () =>
    chosen() ||
    (props.tokens
      ? x.scope().stats.input != null || x.scope().stats.output != null
        ? "Input / output"
        : x.scope().stats.streamEstimate != null
          ? "Stream estimate"
          : "Tokens"
      : "Credits");
  const names = () => (choice() === "Input / output" ? ["Input", "Output"] : [choice()]);
  const timeline = createMemo(() => series(props.calendar.daily));
  const available = () => timeline().buckets.some((b) => names().some((name) => amount(b, name) != null));
  const peak = createMemo(() =>
    timeline().buckets.reduce((max, b) => Math.max(max, ...names().map((name) => amount(b, name) ?? 0)), 0),
  );
  return (
    <section class="card">
      <div class="between">
        <h3>
          {choice()} by {timeline().by}
        </h3>
        <div class="line">
          <For each={names()}>
            {(name, i) => (
              <small class="line">
                <span class="dot" style={{ background: i() ? "#a78bfa" : "#34d399" }} />
                {name}
              </small>
            )}
          </For>
          <select
            value={choice()}
            aria-label="Trend metric"
            onChange={(e) => {
              setChoice(e.currentTarget.value);
              setHint("");
            }}
          >
            {["Input / output", ...metrics, "Cache", "Stream estimate"].filter((name) =>
              name === "Stream estimate" ? !!x.report().stats.streamEstimate :
                x.hasTokens() || !["Tokens", "Input / output", "Cache"].includes(name)).map((name) => (
              <option>{name}</option>
            ))}
          </select>
        </div>
      </div>
      <Show
        when={available()}
        fallback={
          <p class="muted">
            No {choice().toLowerCase()} measurements in this range. Choose a different metric or period.
          </p>
        }
      >
        <small>
          {hint() || "Peak · " + (choice() === "Active time" ? formatDuration(peak()) : count(peak()))}
        </small>
        <div class="chartBars">
          <For each={timeline().buckets}>
            {(b) => {
              const label = () =>
                names()
                  .map((name) => description(b, name))
                  .join("   ");
              return (
                <button
                  class="barPair"
                  onClick={() => drill(b, x)}
                  onMouseEnter={() => setHint(label())}
                  onFocus={() => setHint(label())}
                  title={label()}
                  aria-label={label()}
                >
                  <For each={names()}>
                    {(name, i) => (
                      <span
                        style={{
                          height: ((amount(b, name) ?? 0) / Math.max(peak(), Number.EPSILON)) * 100 + "%",
                          background: i() ? "#a78bfa" : "#34d399",
                        }}
                      />
                    )}
                  </For>
                </button>
              );
            }}
          </For>
        </div>
        <div
          class="ticks muted"
          style={{
            "grid-template-columns": "repeat(" + Math.max(1, timeline().buckets.length) + ", minmax(0,1fr))",
          }}
        >
          <For each={timeline().buckets}>
            {(b, i) => (
              <span>
                {i() % Math.ceil(timeline().buckets.length / 7) === 0
                  ? timeline().by === "year"
                    ? new Date(b.from).getFullYear()
                    : timeline().by === "month"
                      ? new Date(b.from).toLocaleDateString(undefined, { month: "short", year: "2-digit" })
                      : formatDay(b.from)
                  : ""}
              </span>
            )}
          </For>
        </div>
      </Show>
    </section>
  );
}

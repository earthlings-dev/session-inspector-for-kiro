/** Use the selected time range for both charts. Calendar cells zoom into sessions while trend columns use wider intervals for long histories. */
import { createMemo, createSignal, For, Show } from "solid-js";
import { CalendarDays } from "@lucide/solid";
import { amount, combine, formatDay, series, zoom, type Bucket, type CalendarData } from "../lib/activity";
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
    " · " +
    bucket.sessions.size +
    " sessions"
  );
}
function drill(bucket: Bucket, x: ReturnType<typeof useInspector>) {
  x.filter(zoom(bucket));
  x.showSessions();
}
export function ActivityHeatmap(props: { calendar: CalendarData }) {
  const x = useInspector();
  const metric = () => x.prefs().metric;
  const [detail, setDetail] = createSignal("");
  const layout = createMemo(() => {
    const { daily, length, hourly } = props.calendar;
    const months = length > 370;
    const strip = length <= 31;
    const cells = hourly.length ? hourly : months ? combine(daily, length > 3650 ? "year" : "month") : daily;
    const pad = strip || months ? 0 : new Date(cells[0]?.from ?? 0).getDay();
    const rows = hourly.length ? 24 : strip || months ? 1 : 7;
    const columns = Math.ceil((cells.length + pad) / rows);
    const max = cells.reduce((max, c) => Math.max(max, amount(c, metric()) ?? 0), 1);
    const marks: { column: number; label: string }[] = [];
    let prev = "",
      last = -99;
    cells.forEach((b, i) => {
      const d = new Date(b.from),
        column = Math.floor((i + pad) / rows);
      const label = months
        ? String(d.getFullYear())
        : strip
          ? length <= 7
            ? d.toLocaleDateString(undefined, { weekday: "short", day: "numeric" })
            : formatDay(b.from)
          : d.toLocaleDateString(undefined, {
              month: "short",
              ...(d.getMonth() === 0 ? { year: "2-digit" } : {}),
            });
      if (label !== prev && column - last >= Math.ceil(columns / (strip ? 7 : 13))) {
        marks.push({ column, label });
        last = column;
        prev = label;
      }
    });
    return { cells, marks, pad, rows, columns, max };
  });
  return (
    <section class="card">
      <div class="between">
        <h3 class="line">
          <CalendarDays size={16} />
          Activity
        </h3>
        <select
          aria-label="Activity metric"
          value={metric()}
          onChange={(e) => x.save({ metric: e.currentTarget.value })}
        >
          {metrics.map((m) => (
            <option>{m}</option>
          ))}
        </select>
      </div>
      <div
        class="calendar"
        style={{
          "grid-template-columns": "34px repeat(" + Math.max(1, layout().columns) + ",minmax(7px,1fr))",
        }}
      >
        <For each={layout().marks}>
          {(mark) => (
            <small style={{ "grid-row": "1", "grid-column": String(mark.column + 2) }}>{mark.label}</small>
          )}
        </For>
        <Show when={layout().rows === 7}>
          {["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].map((day, i) => (
            <small style={{ "grid-column": "1", "grid-row": String(i + 2) }}>{i % 2 ? day : ""}</small>
          ))}
        </Show>
        <Show when={layout().rows === 24}>
          {Array.from({ length: 8 }, (_, i) => (
            <small style={{ "grid-column": "1", "grid-row": String(i * 3 + 2) }}>{i * 3}h</small>
          ))}
        </Show>
        <For each={layout().cells}>
          {(b, i) => {
            const value = () => amount(b, metric());
            const title = () => description(b, metric());
            return (
              <button
                aria-label={title()}
                title={title()}
                style={{
                  "grid-column": String(2 + Math.floor((i() + layout().pad) / layout().rows)),
                  "grid-row": String(2 + ((i() + layout().pad) % layout().rows)),
                  height: layout().rows === 1 ? "48px" : "17px",
                  background: palette[Math.ceil(Math.sqrt(Math.max(value() ?? 0, 0) / layout().max) * 4)],
                }}
                onFocus={() => setDetail(title())}
                onMouseEnter={() => setDetail(title())}
                onClick={() => drill(b, x)}
              />
            );
          }}
        </For>
      </div>
      <div class="between muted">
        <span>{detail() || "Select a cell to inspect sessions"}</span>
        <span class="line">
          Low{" "}
          {palette.map((color) => (
            <span class="dot" style={{ background: color }} />
          ))}{" "}
          High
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
            {["Input / output", ...metrics, "Cache", "Stream estimate"].map((name) => (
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
          {hint() || "Peak · " + (choice() === "Active time" ? formatDuration(peak()) : count(peak(), true))}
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

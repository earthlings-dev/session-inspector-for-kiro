import { createMemo, createSignal, For } from "solid-js";
import { Calendar } from "@lucide/solid";
import { formatCount } from "../lib/format";
import * as s from "../styles/dashboard.css.ts";
import * as ui from "../styles/base.css.ts";

interface DayStat {
  date: string;
  sessions: number;
  executions: number;
  cost: number;
}

interface Cell {
  date: string;
  dow: number;
  inRange: boolean;
  sessions: number;
  executions: number;
  cost: number;
  value: number;
}

const RANGE_OPTIONS = [3, 6, 12] as const;
type RangeMonths = (typeof RANGE_OPTIONS)[number];

const WEEKDAY_LABELS: Record<number, string> = { 1: "Mon", 3: "Wed", 5: "Fri" };

/**
 * Format a Date as a local YYYY-MM-DD key. `toISOString().slice(0, 10)`
 * converts through UTC first, which shifts the date across a DST boundary
 * (e.g. in Europe/London, local midnight on the day clocks spring forward
 * lands on the *previous* UTC day) — producing a duplicated/skipped day.
 * Building the key from local Y/M/D components avoids that entirely.
 */
function localDateKey(d: Date): string {
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

function levelFor(value: number, max: number): number {
  if (value <= 0) return 0;
  const ratio = value / max;
  if (ratio > 0.75) return 4;
  if (ratio > 0.5) return 3;
  if (ratio > 0.25) return 2;
  return 1;
}

/** GitHub-style activity heatmap: one column per week, one row per weekday. */
export function ActivityHeatmap({ daily }: { daily: DayStat[] }) {
  const [months, setMonths] = createSignal<RangeMonths>(6);

  const calendar = createMemo(() => {
    const byDate = new Map(daily.map((d) => [d.date, d]));

    const today = new Date();
    today.setHours(0, 0, 0, 0);
    const rangeStart = new Date(today);
    rangeStart.setMonth(rangeStart.getMonth() - months());
    // Align to the start of the week (Sunday) so full columns line up.
    const start = new Date(rangeStart);
    start.setDate(start.getDate() - start.getDay());

    const cells: Cell[] = [];
    let cur = new Date(start);
    while (cur <= today) {
      const key = localDateKey(cur);
      const stat = byDate.get(key);
      const sessions = stat?.sessions ?? 0;
      const executions = stat?.executions ?? 0;
      const cost = stat?.cost ?? 0;
      cells.push({
        date: key,
        dow: cur.getDay(),
        inRange: cur >= rangeStart,
        sessions,
        executions,
        cost,
        value: sessions + executions,
      });
      cur = new Date(cur.getFullYear(), cur.getMonth(), cur.getDate() + 1);
    }

    const weeks: Cell[][] = [];
    for (let i = 0; i < cells.length; i += 7) {
      weeks.push(cells.slice(i, i + 7));
    }
    const max = Math.max(...cells.map((c) => c.value), 1);
    return { weeks, max };
  });
  return (
    <section class={s.chart}>
      <header class={ui.sectionHeader}>
        <h3 class={ui.sectionTitle}>
          <Calendar size={14} /> Activity Heat Map
        </h3>
        <div class={s.legend}>
          {RANGE_OPTIONS.map((range) => (
            <button class={ui.option({ active: months() === range })} onClick={() => setMonths(range)}>
              {range}mo
            </button>
          ))}
          Less{" "}
          {Object.values(s.level).map((name) => (
            <span class={name} />
          ))}{" "}
          More
        </div>
      </header>
      <div class={s.calendar}>
        <div class={s.column}>
          {Array.from({ length: 7 }, (_, day) => (
            <div class={s.dayLabel}>{WEEKDAY_LABELS[day] ?? ""}</div>
          ))}
        </div>
        <For each={calendar().weeks}>
          {(week) => (
            <div class={s.column}>
              {week.map((cell) =>
                cell.inRange ? (
                  <div
                    class={s.level[levelFor(cell.value, calendar().max)]}
                    title={`${cell.date} · ${formatCount(cell.sessions, "session")}, ${formatCount(cell.executions, "exec")}, ${cell.cost.toFixed(2)} cr`}
                  />
                ) : (
                  <div class={s.space} />
                ),
              )}
            </div>
          )}
        </For>
      </div>
    </section>
  );
}

/** Bucket local calendar activity once for both the overview heatmap and the consumption charts. */
import { addDays, dateKey, midnight, sum, type Range, type Row, type Sample } from "./scope";

export interface Bucket {
  from: number;
  to: number;
  sessions: Set<string>;
  samples: Sample[];
}
export const formatDay = (time: number) =>
  new Date(time).toLocaleDateString(undefined, { month: "short", day: "numeric" });
export function amount(b: Bucket, metric: string) {
  const values = b.samples;
  switch (metric) {
    case "Sessions":
      return b.sessions.size;
    case "Executions":
      return sum(values.map((s) => s.turns));
    case "Input":
      return sum(values.map((s) => s.tokens?.input));
    case "Output":
      return sum(values.map((s) => s.tokens?.output));
    case "Tokens":
      return sum(values.map((s) => s.tokens?.total));
    case "Cache":
      return sum(values.map((s) => s.tokens?.cached));
    case "Stream estimate":
      return sum(values.map((s) => s.streamEstimate));
    case "Credits":
      return sum(values.map((s) => s.credits));
    case "Active time":
      return sum(values.map((s) => s.durationMs));
    default:
      return values.reduce((n, s) => n + (s.tools?.filter((t) => t.state === "error").length ?? 0), 0);
  }
}
/** Deduplicate sessions per day while preserving individual charges and explicit hourly timestamps. */
export function calendar(rows: Row[], range: Range) {
  const days = new Map<string, Bucket>();
  const hours = new Map<string, Bucket>();
  const add = (row: Row, time: number, sample?: Sample) => {
    if (time <= 0 || time < range.from || time >= range.to) return;
    const key = dateKey(time);
    let bucket = days.get(key);
    if (!bucket) {
      const start = midnight(time);
      bucket = { from: start, to: addDays(start, 1), sessions: new Set(), samples: [] };
      days.set(key, bucket);
    }
    bucket.sessions.add(row.key);
    if (sample) bucket.samples.push(sample);
    if (sample?.at != null && range.from > 0 && range.to - range.from <= 8 * 86400000) {
      const start = new Date(time).setMinutes(0, 0, 0);
      const hour = key + "-" + new Date(time).getHours();
      const hourly = hours.get(hour) ?? {
        from: start,
        to: start + 3600000,
        sessions: new Set<string>(),
        samples: [] as Sample[],
      };
      hourly.sessions.add(row.key);
      hourly.samples.push(sample);
      hours.set(hour, hourly);
    }
  };
  for (const row of rows) {
    add(row, row.created);
    add(row, row.date);
    for (const sample of row.samples) add(row, sample.at ?? row.date, sample);
  }
  const first = range.from || [...days.values()].reduce((min, b) => Math.min(min, b.from), range.to - 1);
  const start = midnight(first),
    end = midnight(range.to - 1);
  const length = Math.round((end - start) / 86400000) + 1;
  const daily: Bucket[] = [];
  if (!range.to) return { daily, hourly: [], active: 0, length: 0 };
  for (let t = start; t <= end; t = addDays(t, 1))
    daily.push(days.get(dateKey(t)) ?? { from: t, to: addDays(t, 1), sessions: new Set(), samples: [] });
  const hourly = hours.size
    ? daily.flatMap((day) =>
        Array.from({ length: 24 }, (_, hour) => {
          const from = new Date(day.from).setHours(hour);
          return (
            hours.get(dateKey(day.from) + "-" + hour) ?? {
              from,
              to: from + 3600000,
              sessions: new Set<string>(),
              samples: [] as Sample[],
            }
          );
        }),
      )
    : [];
  return { daily, hourly, active: days.size, length };
}
/** Coarser buckets union session IDs because a conversation can cross several days. */
export function combine(daily: Bucket[], by: "week" | "month" | "year" | "day") {
  if (by === "day") return daily;
  const groups = new Map<string, Bucket>();
  for (const b of daily) {
    const key =
      by === "week"
        ? dateKey(addDays(b.from, -new Date(b.from).getDay()))
        : dateKey(b.from).slice(0, by === "year" ? 4 : 7);
    const group = groups.get(key) ?? {
      from: b.from,
      to: b.to,
      sessions: new Set<string>(),
      samples: [] as Sample[],
    };
    for (const id of b.sessions) group.sessions.add(id);
    for (const s of b.samples) group.samples.push(s);
    group.to = b.to;
    groups.set(key, group);
  }
  return [...groups.values()];
}
export function zoom(b: Bucket) {
  return {
    period: "custom" as const,
    start: dateKey(b.from),
    end: dateKey(b.to - 1),
    hour: b.to - b.from === 3600000 ? b.from : null,
    offset: 0,
  };
}
export function series(daily: Bucket[]) {
  const by = daily.length > 1096 ? "year" : daily.length > 186 ? "month" : daily.length > 35 ? "week" : "day";
  return { by, buckets: combine(daily, by) };
}
export type CalendarData = ReturnType<typeof calendar>;

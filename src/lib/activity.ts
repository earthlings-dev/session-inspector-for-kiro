/** Bucket local calendar activity once for both the overview heatmap and the consumption charts. */
import { addDays, dateKey, midnight, sum, type Range, type Row, type Sample } from "./scope";

export interface Bucket {
  from: number;
  to: number;
  sessions: Set<string>;
  samples: Sample[];
  messages?: number;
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
  const hours = new Map<number, Bucket>();
  const weekly = Array.from({ length: 7 * 24 }, () => ({
    from: 0,
    to: 0,
    sessions: new Set<string>(),
    samples: [] as Sample[],
    dates: new Map<number, Bucket>(),
  }));
  const seen = new Map<Bucket, Set<number>>();
  function include(bucket: Bucket, row: Row, sample?: Sample) {
    bucket.sessions.add(row.key);
    if (!sample) return;
    bucket.samples.push(sample);
    if (sample.message == null) return;
    const ids = seen.get(bucket) ?? new Set<number>();
    if (!ids.has(sample.message)) bucket.messages = (bucket.messages ?? 0) + 1;
    ids.add(sample.message);
    seen.set(bucket, ids);
  }
  const add = (row: Row, time: number, sample?: Sample) => {
    if (time <= 0 || time < range.from || time >= range.to) return;
    const key = dateKey(time);
    let bucket = days.get(key);
    if (!bucket) {
      const start = midnight(time);
      bucket = { from: start, to: addDays(start, 1), sessions: new Set(), samples: [] };
      days.set(key, bucket);
    }
    include(bucket, row, sample);
    if (sample && sample.at == null) return;
    const d = new Date(time);
    const start = time - d.getMinutes() * 60000 - d.getSeconds() * 1000 - d.getMilliseconds();
    const hour = d.getHours();
    const slot = weekly[d.getDay() * 24 + hour]!;
    const hourly = hours.get(start) ?? {
      from: start,
      to: start + 3600000,
      sessions: new Set<string>(),
      samples: [] as Sample[],
    };
    hours.set(start, hourly);
    slot.dates.set(start, hourly);
    include(slot, row, sample);
    include(hourly, row, sample);
  };
  for (const row of rows) {
    seen.clear();
    add(row, row.created);
    add(row, row.date);
    for (const sample of row.samples) add(row, sample.at ?? row.date, sample);
  }
  const first = range.from || [...days.values()].reduce((min, b) => Math.min(min, b.from), range.to - 1);
  const start = midnight(first),
    end = midnight(range.to - 1);
  const length = Math.round((end - start) / 86400000) + 1;
  const daily: Bucket[] = [];
  if (!range.to) return { daily, hourly: [], weekly, active: 0, length: 0 };
  for (let t = start; t <= end; t = addDays(t, 1))
    daily.push(days.get(dateKey(t)) ?? { from: t, to: addDays(t, 1), sessions: new Set(), samples: [] });
  const hourly: Bucket[] = [];
  if (length <= 7 && range.from > 0) {
    for (let t = start; t < range.to; t += 3600000)
      if (t + 3600000 > range.from)
        hourly.push(hours.get(t) ?? { from: t, to: t + 3600000, sessions: new Set(), samples: [] });
  }
  return { daily, hourly, weekly, active: days.size, length };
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

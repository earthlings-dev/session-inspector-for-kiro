/** Some desktop webviews use the C locale, which disables digit grouping. */
const numbers = new Intl.NumberFormat("en-US", { useGrouping: true, maximumFractionDigits: 2 });
export function count(n: number | null | undefined) {
  return n == null ? "—" : numbers.format(n);
}

/** Label a count with its singular or plural form. */
export function formatCount(count: number, label: string, plural = label + "s"): string {
  return `${numbers.format(count)} ${count === 1 ? label : plural}`;
}

/** Format a millisecond duration as a compact human string (e.g. "2h 14m", "45m 12s", "1d 3h"). */
export function formatDuration(ms: number): string {
  if (!ms || ms <= 0) return "0m";
  if (ms < 1000) return ms + "ms";
  const totalSec = Math.floor(ms / 1000);
  const days = Math.floor(totalSec / 86400);
  const hours = Math.floor((totalSec % 86400) / 3600);
  const minutes = Math.floor((totalSec % 3600) / 60);
  const seconds = totalSec % 60;

  if (days > 0) return `${count(days)}d ${hours}h`;
  if (hours > 0) return `${hours}h ${minutes}m`;
  if (minutes > 0) return `${minutes}m ${seconds}s`;
  return `${seconds}s`;
}

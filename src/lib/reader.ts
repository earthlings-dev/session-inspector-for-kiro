/** Filter individual ordered blocks while preserving the original message positions for cross-view links. */
import type { Action, SessionDetail } from "../App";
import type { Sample } from "./scope";

export const kinds = [
  "Prompts",
  "Replies",
  "Tool calls",
  "Tool results",
  "Thinking",
  "Subagents",
  "System events",
];
export const presets: Record<string, string[]> = {
  Conversation: ["Prompts", "Replies", "Subagents"],
  "All activity": kinds,
  "Prompts only": ["Prompts"],
  Tools: ["Tool calls", "Tool results"],
  Failures: ["Tool calls", "Tool results", "Subagents"],
  "Agent activity": ["Replies", "Tool calls", "Tool results", "Subagents"],
};
export type Entry = SessionDetail["history"][number];
type Accept = ((result: string) => boolean) | undefined;

/** Keep the full source for Find and Copy. Avoid parsing a full code dump just to show its start. */
export function previewText(text: string) {
  let end = Math.min(2400, text.length);
  let start = 0;
  for (let i = 0; i < 24; i++) {
    const next = text.indexOf("\n", start);
    if (next < 0 || next >= end) break;
    if (i === 23) end = next;
    start = next + 1;
  }
  if (end === text.length) return text;
  if (/[\uD800-\uDBFF]/.test(text[end - 1] ?? "")) end--;
  return text.slice(0, end) + "…";
}
/** Outline actions and fully loaded blocks use the same categories. */
export function actionKind(action: Action) {
  switch (action.actionType) {
    case "reasoning":
      return "Thinking";
    case "say":
      return "Replies";
    case "subagent":
      return "Subagents";
    default:
      return "Tool calls";
  }
}
export function showAction(action: Action, types: string[], errors: boolean, accept?: Accept) {
  if (accept && action.result && !accept(action.result)) return false;
  if (errors && action.actionState !== "Error") return false;
  const kind = actionKind(action);
  return (
    types.includes(kind) ||
    (kind === "Tool calls" && types.includes("Tool results") && (action.hasOutput || action.output != null))
  );
}
/** Use the legacy action array only when the source has no interleaved blocks. */
export function actions(entry: Entry): Action[] {
  return entry.blocks?.length
    ? entry.blocks.flatMap((b) => (b.type === "action" ? [b] : []))
    : (entry.actions ?? []);
}
export function showText(entry: Entry, types: string[], errors: boolean) {
  return !errors && types.includes(entry.role === "user" ? "Prompts" : "Replies");
}
export function visibleEntry(entry: Entry, types: string[], errors: boolean, accept?: Accept) {
  return (
    (showText(entry, types, errors) && (entry.hasText ?? !!entry.content)) ||
    actions(entry).some((a) => showAction(a, types, errors, accept))
  );
}
/** Child transcripts already reside in memory, so Find can inspect the visible parts directly. */
export function matchEntry(entry: Entry, query: string, types: string[], errors: boolean, accept?: Accept) {
  const terms = query.toLowerCase().replaceAll('"', "").split(/\s+/).filter(Boolean);
  const parts = showText(entry, types, errors) ? [entry.content] : [];
  for (const a of actions(entry)) {
    if (!showAction(a, types, errors, accept)) continue;
    if (types.includes(actionKind(a)))
      parts.push(a.rawToolName ?? a.actionType, JSON.stringify(a.input ?? ""));
    if (types.includes("Tool results") || actionKind(a) !== "Tool calls")
      parts.push(JSON.stringify(a.output ?? ""));
  }
  return !!terms.length && parts.some((text) => terms.every((t) => text.toLowerCase().includes(t)));
}
export function eventName(sample: Sample) {
  if (sample.compactions) return "Context compacted";
  if (sample.contextResets) return "Context reset";
  if (sample.permission) return "Permission · " + sample.permission;
  return "";
}

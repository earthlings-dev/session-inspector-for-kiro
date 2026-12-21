import { test, expect } from "bun:test";
import { actions, matchEntry, showAction, visibleEntry, showText, type Entry } from "../src/lib/reader";

const entry: Entry = {
  role: "assistant",
  content: "response",
  blocks: [
    { type: "text", text: "response" },
    { type: "action", actionType: "readFiles", input: { path: "notes.md" }, output: "secret result" },
    { type: "action", actionType: "subagent", subSessionId: "child", actionState: "Error" },
    { type: "action", actionType: "reasoning", output: { message: "plan" } },
  ],
};
test("a mixed assistant message exposes only checked blocks", () => {
  expect(showText(entry, ["Tool calls"], false)).toBe(false);
  expect(visibleEntry(entry, ["Replies"], false)).toBe(true);
  expect(visibleEntry(entry, ["Prompts"], false)).toBe(false);
  expect(
    actions(entry)
      .filter((a) => showAction(a, ["Tool calls"], false))
      .map((a) => a.actionType),
  ).toEqual(["readFiles"]);
  expect(
    actions(entry)
      .filter((a) => showAction(a, ["Subagents", "Tool calls"], true))
      .map((a) => a.subSessionId),
  ).toEqual(["child"]);
});
test("finding tool inputs and outputs respects independent visibility", () => {
  for (const [query, kind] of [
    ["notes.md", "Tool calls"],
    ["secret", "Tool results"],
    ["plan", "Thinking"],
    ["response", "Replies"],
  ] as const) {
    expect(matchEntry(entry, query, [kind], false)).toBe(true);
    expect(matchEntry(entry, query, ["Subagents"], false)).toBe(false);
  }
});

import { test, expect } from "bun:test";
import { actions, matchEntry, previewText, showAction, visibleEntry, showText, type Entry } from "../src/lib/reader";

test("message previews leave full text searchable and avoid splitting emoji", () => {
  const text = "a".repeat(2399) + "🤗 hidden";
  expect(previewText(text)).toBe("a".repeat(2399) + "…");
  expect(previewText("short")).toBe("short");
  expect(previewText("line\n".repeat(25)).split("\n")).toHaveLength(24);
  expect(matchEntry({role:"user",content:text}, "hidden", ["Prompts"], false)).toBe(true);
});
test("tool exclusions apply to deferred outlines and child transcript search", () => {
  const item = {role:"assistant",content:"",actions:[{actionType:"read",actionState:"Error",output:"denied",result:"http_forbidden"}]};
  const allow = (code:string) => code !== "http_forbidden";
  expect(visibleEntry(item, ["Tool results"], true, allow)).toBe(false);
  expect(matchEntry(item, "denied", ["Tool results"], true, allow)).toBe(false);
  expect(matchEntry(item, "denied", ["Tool results"], true)).toBe(true);
});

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

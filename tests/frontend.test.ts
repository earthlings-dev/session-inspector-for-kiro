import { expect, test } from "bun:test";
import { createLatestRequest } from "../src/lib/useLatestRequest";
import { workflowIndex } from "../src/lib/workflow";

test("a late session or error cannot settle the active request", async () => {
  const request = createLatestRequest();
  const previous = Promise.withResolvers<string>();
  const current = Promise.withResolvers<string>();
  const changes: string[] = [];
  const dispatch = (response: Promise<string>) =>
    request.run(
      () => response,
      (result) => changes.push(result),
      (error) => changes.push(error),
      () => changes.push("finished"),
    );
  const first = dispatch(previous.promise);
  const second = dispatch(current.promise);
  previous.reject(new Error("obsolete"));
  await first;
  expect(changes).toEqual([]);
  current.resolve("chosen");
  await second;
  expect(changes).toEqual(["chosen", "finished"]);
  const late = dispatch(Promise.resolve("stale"));
  request.invalidate();
  await late;
  expect(changes).toEqual(["chosen", "finished"]);
  await dispatch(Promise.reject(new Error("missing")));
  expect(changes.slice(2)).toEqual(["missing", "finished"]);
});

test("workflow lookup resolves nested steps and preserves the first parent and run", () => {
  const node = {
    nodeId: "child",
    type: "step",
    agentName: null,
    modelId: null,
    status: null,
    effortLevel: null,
    sessionId: "step",
    startedAt: null,
    endedAt: null,
    credits: 0,
    children: [],
  };
  const run = {
    id: "one",
    parentSessionId: "parent",
    name: "Build",
    status: null,
    workspacePath: "/project",
    createdAt: 1,
    lastActivityAt: 2,
    totalCredits: 0,
    steps: [{ ...node, sessionId: null, children: [node] }],
  };
  const workspace = { name: "Work", path: "/project", source: "unified" as const, sessionCount: 1 };
  const parent = { id: "parent", source: "unified" as const, date: 1 };
  const steps = workflowIndex([
    { ...workspace, id: "project", sessions: [], workflows: [run, { ...run, id: "two" }] },
    { ...workspace, id: "launch", sessions: [{ ...parent, title: "first" }], workflows: [] },
    { ...workspace, id: "other", sessions: [{ ...parent, title: "duplicate" }], workflows: [] },
  ]);
  expect(steps.get("step")).toEqual({
    run,
    workspaceId: "project",
    parent: { workspaceId: "launch", title: "first" },
  });
  expect(steps.has("parent")).toBe(false);
});

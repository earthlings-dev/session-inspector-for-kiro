/** Browser-only fixture. All Tauri responses are fictional, including update checks. */
import { mockIPC } from "@tauri-apps/api/mocks";
import type { SessionDetail, Workspace } from "../src/App";

const workspace: Workspace = {
  id: "unified:example",
  source: "unified",
  path: "/example",
  name: "Example",
  sessionCount: 1,
  workflows: [],
  sessions: [{ id: "sample", title: "Long conversation", date: 1, source: "unified" }],
};

const session: SessionDetail = {
  source: "unified",
  sessionId: "sample",
  title: "Long conversation",
  model: "Example model",
  autonomyMode: "Supervised",
  sessionType: "unified",
  contextUsage: 32,
  workspacePath: workspace.path,
  messageCount: 1000,
  totalCost: 2.5,
  history: Array.from({ length: 1000 }, (_, i) => ({
    role: i % 2 ? "assistant" : "user",
    content: `Message ${i + 1}`,
  })),
};
session.history[1] = {
  role: "assistant",
  content: "Inspect the package",
  blocks: [
    { type: "text", text: "Inspect the package" },
    { type: "action", actionType: "readFiles", input: { path: "package.json" }, output: "File contents" },
    {
      type: "action",
      actionType: "subagent",
      actionState: "Success",
      subSessionId: "child",
      input: { subAgentName: "Review" },
    },
  ],
};
const usage = { sessions: 1, executions: 3, cost: 2.5 };
const dashboard = {
  totalCost: 2.5,
  totalSessions: 1,
  totalDuration: 3000,
  totalWorkflows: 0,
  totalExecutions: 3,
  modelSessions: { "Example model": 1 },
  sessionTypes: { unified: 1 },
  autonomyModes: { Supervised: 1 },
  sourceStats: { unified: usage },
  workspaces: [{ ...usage, name: workspace.name, source: workspace.source }],
  daily: [{ ...usage, date: new Date().toISOString().slice(0, 10), unifiedCost: usage.cost }],
};

mockIPC(
  (command) => {
    switch (command) {
      case "list_workspaces":
        return [workspace];
      case "get_dashboard":
      case "get_unified_dashboard":
      case "get_workspace_dashboard":
        return dashboard;
      case "get_session_detail":
        return session;
      case "get_subagent_session":
        return {
          ...session,
          sessionId: "child",
          history: [{ role: "assistant", content: "Review complete" }],
        };
      case "search_index_stats":
      case "reindex_sessions":
        return { sessionCount: 1, archivedCount: 0, lastIndexedAt: null };
      case "search_sessions":
        return {
          total: 1,
          hits: [
            {
              title: session.title,
              sessionId: session.sessionId,
              workspaceId: workspace.id,
              workspacePath: workspace.path,
              source: session.source,
              onDisk: true,
              matchCount: 1,
              snippets: [{ role: "user", text: "<mark>Message</mark> <example>" }],
            },
          ],
        };
      case "list_analyses":
        return [];
      case "plugin:app|version":
        return "0.3.0";
      case "plugin:updater|check":
        return null;
      default:
        throw new Error("Unsupported fixture command " + command);
    }
  },
  { shouldMockEvents: true },
);

performance.mark("start");
const observer = new MutationObserver(() => {
  if (document.querySelector("main h2")) {
    performance.measure("Dashboard ready", "start");
    observer.disconnect();
  }
});
observer.observe(document.body, { childList: true, subtree: true });
await import("../src/main");

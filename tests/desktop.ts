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
const date = Date.now();
workspace.sessions[0]!.date = date;
session.facts = {
  created: date - 86400000,
  status: "active",
  permission: "Auto",
  agent: "Example",
  interaction: "Vibe",
  profile: "",
  unreadable: 0,
  samples: [
    { at: date - 86400000, message: 0 },
    {
      at: date,
      message: 1,
      turns: 1,
      credits: 2.5,
      context: 32,
      durationMs: 3000,
      permission: "Auto",
      tokens: {
        input: 1200,
        output: 300,
        cached: 400,
        total: 1500,
        reasoning: 70,
        cacheWrite: null,
        estimated: false,
      },
      tools: [{ name: "readFiles", error: null, repeated: false, state: "success", durationMs: 23 }],
    },
  ],
};
session.history[0]!.content =
  "## Inspect the package\n\nCheck **all** files.\n\n- Review changes\n- Run tests";
const other = {
  ...workspace,
  id: "cli:demo",
  path: "/demo",
  name: "Demo",
  source: "cli" as const,
  sessions: [{ id: "demo", date, title: "Other conversation", source: "cli" as const }],
};
const revision = {
  full: true,
  revision: 1,
  workspaces: [workspace, other],
  invalid: 0,
  changes: [
    {
      workspaceId: workspace.id,
      id: session.sessionId,
      model: session.model,
      facts: session.facts,
      durationMs: 3000,
    },
    {
      workspaceId: other.id,
      id: "demo",
      model: "Demo",
      facts: { ...session.facts, permission: "Unknown", samples: [{ at: date, turns: 1, credits: 1.25 }] },
      durationMs: null,
    },
  ],
};

mockIPC(
  (command, args) => {
    switch (command) {
      case "list_workspaces":
        return revision.workspaces;
      case "inspect_changes": {
        const request = args as { revision: number; force: boolean };
        if (request.force) {
          const at = Date.now();
          session.history = [
            ...session.history,
            { role: "assistant", content: "Live reply " + session.history.length, at },
          ];
          session.messageCount = session.history.length;
          session.facts?.samples.push({ at, message: session.history.length - 1 });
          revision.revision++;
        }
        return request.revision === revision.revision ? null : structuredClone(revision);
      }
      case "window_action":
        return false;
      case "archived_sessions":
        return [];
      case "get_session_detail":
        return structuredClone(session);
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
      case "search_tools":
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
              snippets: [{ role: "user", position: 2, text: "<mark>Message</mark> <example>" }],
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

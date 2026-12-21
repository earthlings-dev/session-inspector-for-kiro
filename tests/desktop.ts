/** Browser-only fixture. All Tauri responses are fictional, including update checks. */
import { emit } from "@tauri-apps/api/event";
import { mockIPC } from "@tauri-apps/api/mocks";
import type { SessionDetail, Workspace } from "../src/App";
import { matchEntry } from "../src/lib/reader";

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
    { at: date - 86400000, message: 0, prompt: true },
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

let paused = false;
window.addEventListener("fixture-append", () => void emit("sessions-changed"));
mockIPC(
  (command, args) => {
    switch (command) {
      case "list_workspaces":
        return revision.workspaces;
      case "inspect_changes": {
        const request = args as { revision: number; force: boolean; notifications: boolean };
        if (request.force || request.notifications) {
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
      case "conversation": {
        const prefix = (args as { previous?: number }).previous ?? 0;
        return structuredClone({
          meta: { ...session, history: [] },
          entries: session.history.slice(prefix).map((entry) => ({ ...entry, deferred: true })),
          prefix,
          handle: session.history.length,
        });
      }
      case "message_page":
        return (args as { positions: number[] }).positions.map((index) => ({
          index,
          entry: session.history[index],
          outputs: [],
        }));
      case "find_messages": {
        const { query, types, errors } = args as { query: string; types: string[]; errors: boolean };
        return session.history.flatMap((entry, i) => (matchEntry(entry, query, types, errors) ? [i] : []));
      }
      case "index_status":
        paused = (args as { paused?: boolean }).paused ?? paused;
        return [
          {
            paused,
            phase: "Up to date",
            startedAt: date,
            active: false,
            done: 2,
            total: 2,
            errors: [],
            failed: 0,
            elapsedMs: 500,
            readers: 2,
            added: 2,
            unchanged: 0,
            updated: 0,
            bytes: 1442,
            writeMs: 30,
            waitMs: 50,
            readMs: 200,
            discoveryMs: 20,
            databaseBytes: 400000,
            messages: 1001,
            pending: 0,
          },
          [],
        ];
      case "get_session_detail":
        return structuredClone(session);
      case "get_subagent_session":
        performance.mark("child-request");
        return {
          ...session,
          sessionId: "child",
          facts: { ...session.facts, samples: [] },
          history: [{ role: "assistant", content: "Review complete" }],
        };
      case "reindex_sessions":
        performance.mark("index-request");
        return;
      case "search_index_stats":
        return {
          sessionCount: 2,
          messageCount: session.history.length + 1,
          archivedCount: 0,
          lastIndexedAt: date,
        };
      case "cancel_search":
        return;
      case "register_search_scope":
        return 1;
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

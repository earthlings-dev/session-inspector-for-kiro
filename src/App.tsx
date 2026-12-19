import { createMemo, createSignal, Match, onSettled, Show, Switch } from "solid-js";
import { LoaderCircle } from "@lucide/solid";
import * as s from "./styles/shell.css.ts";
import * as ui from "./styles/base.css.ts";
import { listen } from "@tauri-apps/api/event";
import { Sidebar } from "./components/Sidebar";
import { SessionView } from "./components/SessionView";
import { Dashboard } from "./components/Dashboard";
import { AnalyzeView } from "./components/AnalyzeView";
import { SearchView } from "./components/SearchView";
import { SettingsView } from "./components/SettingsView";
import { Tabs } from "./components/Tabs";
import { UpdateBanner } from "./components/UpdateBanner";
import type { Source } from "./lib/source";
import { listWorkspaces, getSessionDetail, isDesktop } from "./lib/api";
import { workflowIndex } from "./lib/workflow";
import { useLatestRequest } from "./lib/useLatestRequest";

export type { Source };

export type View = "dashboard" | "session" | "workspace" | "search" | "analyze" | "settings";

export interface Workspace {
  id: string;
  source: Source;
  path: string;
  name: string;
  sessionCount: number;
  sessions: {
    id: string;
    title: string;
    date: number;
    source: Source;
    /** Set when the session is a step of a Kiro workflow run. */
    workflowId?: string;
  }[];
  /** Kiro workflow runs in this workspace (Unified workspaces only). */
  workflows: WorkflowRun[];
}

/** One node of a workflow run: a step, or a group such as `repeat`. */
export interface WorkflowNode {
  nodeId: string;
  type: string;
  /** Kiro's own status, e.g. "completed", "running", "pending". */
  status: string | null;
  agentName: string | null;
  modelId: string | null;
  effortLevel: string | null;
  /** The step's own session; absent for steps that haven't started. */
  sessionId: string | null;
  startedAt: number | null;
  endedAt: number | null;
  credits: number;
  children: WorkflowNode[];
}

/** One execution of a Kiro workflow. */
export interface WorkflowRun {
  id: string;
  name: string;
  status: string | null;
  workspacePath: string;
  /** The session that launched the run. */
  parentSessionId: string | null;
  createdAt: number;
  lastActivityAt: number;
  totalCredits: number;
  steps: WorkflowNode[];
}

export interface Action {
  actionType: string;
  rawToolName?: string;
  actionState?: string;
  input?: Record<string, unknown>;
  output?: unknown;
  /** Present only for `actionType: "subagent"` — id of the sub-agent's own
   * session; fetch its transcript via `getSubagentSession`. */
  subSessionId?: string;
}

/** One ordered unit of an assistant turn — a text chunk or a tool call/
 * reasoning step, in the order they actually happened. Renders from this
 * instead of `content`/`actions` (which are flattened, order-independent
 * views of the same data) so interleaved text/tool-call turns display in
 * their original order rather than all text followed by all tool calls. */
export type Block = { type: "text"; text: string } | ({ type: "action" } & Action);

export interface SessionDetail {
  source: Source;
  sessionId: string;
  title: string;
  model: string;
  autonomyMode: string;
  sessionType: string;
  contextUsage: number;
  workspacePath: string;
  messageCount: number;
  totalCost: number;
  /** Wall-clock duration from session start to last activity, in ms. */
  durationMs?: number;
  /** Legacy CLI (v2) session format version. Absent for IDE/Unified sessions. */
  cliVersion?: number;
  history: {
    role: string;
    content: string;
    executionId?: string;
    actions?: Action[];
    /** Ordered view of this turn's blocks — see `Block`. Empty for turns
     * that don't carry any (plain user messages) or for sources whose
     * on-disk format doesn't preserve interleaving. */
    blocks?: Block[];
    cost?: number;
  }[];
}

function IndexProgress() {
  const [progress, setProgress] = createSignal<[number, number]>([0, 0]);
  onSettled(() => {
    if (!isDesktop()) return undefined;
    const listener = listen<[number, number]>("index-progress", ({ payload }) => setProgress(payload));
    return () => {
      void listener.then((stop) => stop());
    };
  });
  return (
    <Show when={progress()[1]}>
      <div role="status" class={s.indexStatus}>
        Updating search index · {progress()[0].toLocaleString()} / {progress()[1].toLocaleString()} sessions
      </div>
    </Show>
  );
}

function App() {
  const [workspaces, setWorkspaces] = createSignal<Workspace[]>([]);
  const [selected, setSelected] = createSignal<{ workspaceId: string; sessionId: string } | null>(null);
  const [workspaceId, setWorkspaceId] = createSignal<string | null>(null);
  const [session, setSession] = createSignal<SessionDetail | null>(null);
  const [loading, setLoading] = createSignal(false);
  const [view, setView] = createSignal<View>("dashboard");
  const [refreshing, setRefreshing] = createSignal(false);
  const [workspaceError, setWorkspaceError] = createSignal("");
  const [sessionError, setSessionError] = createSignal("");
  const [revision, setRevision] = createSignal(0);
  const workflows = createMemo(() => workflowIndex(workspaces()));
  const workspace = createMemo(() => workspaces().find((group) => group.id === workspaceId()));
  const listing = useLatestRequest();
  const transcript = useLatestRequest();

  function load(refresh = false) {
    if (!isDesktop()) return;
    setRefreshing(true);
    void listing.run(
      () => listWorkspaces(refresh),
      (groups) => {
        setWorkspaces(groups);
        setWorkspaceError("");
        if (refresh) setRevision((n) => n + 1);
      },
      setWorkspaceError,
      () => setRefreshing(false),
    );
  }

  function openSession(id: string, sessionId: string) {
    setSelected({ workspaceId: id, sessionId });
    setWorkspaceId(id);
    setView("session");
    setLoading(true);
    setSessionError("");
    setSession(null);
    void transcript.run(
      () => getSessionDetail(id, sessionId),
      setSession,
      setSessionError,
      () => setLoading(false),
    );
  }

  onSettled(() => load());
  return (
    <div class={s.window}>
      <UpdateBanner />
      <div class={s.body}>
        <Sidebar
          workspaces={workspaces()}
          selectedSession={selected()}
          selectedWorkspaceId={workspaceId()}
          onSelect={openSession}
          onSelectWorkspace={(id) => {
            setWorkspaceId(id);
            setView("workspace");
          }}
          onRefresh={() => load(true)}
          refreshing={refreshing()}
        />
        <main class={s.main}>
          <Tabs view={view()} onViewChange={setView} />
          <IndexProgress />
          <Show when={workspaceError()}>
            <p role="alert" class={ui.error}>
              {workspaceError()}
            </p>
          </Show>
          <div class={s.content({ transcript: view() === "session" && !!session() })}>
            <Switch>
              <Match when={view() === "dashboard"}>
                <Dashboard revision={revision()} />
              </Match>
              <Match when={view() === "search"}>
                <SearchView onOpenSession={openSession} />
              </Match>
              <Match when={view() === "analyze"}>
                <AnalyzeView />
              </Match>
              <Match when={view() === "settings"}>
                <SettingsView />
              </Match>
              <Match when={view() === "workspace"}>
                <Show
                  when={workspace()}
                  fallback={<div class={ui.empty}>Select a workspace or session to see its dashboard</div>}
                >
                  {(active) => (
                    <Dashboard
                      revision={revision()}
                      workspacePath={active().path}
                      workspaceName={active().name}
                    />
                  )}
                </Show>
              </Match>
              <Match when={loading()}>
                <div class={ui.empty}>
                  <LoaderCircle class={ui.spinner} size={16} /> Loading session…
                </div>
              </Match>
              <Match when={sessionError()}>
                <p role="alert" class={ui.error}>
                  {sessionError()}
                </p>
              </Match>
              <Match when={session()} keyed>
                {(detail) => (
                  <SessionView
                    session={detail}
                    workflow={workflows().get(detail.sessionId)}
                    onOpenSession={openSession}
                  />
                )}
              </Match>
              <Match when={true}>
                <div class={ui.empty}>Select a session from the sidebar to inspect</div>
              </Match>
            </Switch>
          </div>
        </main>
      </div>
    </div>
  );
}

export default App;

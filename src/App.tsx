import { createMemo, Match, Show, Switch } from "solid-js";
import { Sidebar } from "./components/Sidebar";
import { SessionView } from "./components/SessionView";
import { Dashboard, SessionTable } from "./components/Dashboard";
import { AnalyzeView } from "./components/AnalyzeView";
import { SearchView } from "./components/SearchView";
import { SettingsView } from "./components/SettingsView";
import { Tabs } from "./components/Tabs";
import { Filters } from "./components/Filters";
import { Workspaces } from "./components/Workspaces";
import { ScrollIndicator } from "./components/ScrollIndicator";
import { ProjectsView } from "./components/ProjectsView";
import { UpdateBanner } from "./components/UpdateBanner";
import type { Source } from "./lib/source";
import type { Facts } from "./lib/scope";
import { count } from "./lib/format";
import { workflowIndex } from "./lib/workflow";
import { Inspector, buildInspector, useInspector } from "./lib/inspector";
import * as s from "./styles/shell.css.ts";
import * as ui from "./styles/base.css.ts";
import "./styles/inspector.css.ts";

export type { Source };
export type View =
  "dashboard" | "workspaces" | "projects" | "session" | "tokens" | "search" | "analyze" | "settings";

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
  at?: number | null;
  durationMs?: number | null;
  actionType: string;
  result?: string;
  terminal?: { id: number; message: number; action: number };
  hasOutput?: boolean;
  outputKey?: { position: number; action: number };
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
  handle?: number;
  facts?: Facts;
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
    at?: number | null;
    role: string;
    content: string;
    deferred?: boolean;
    hasText?: boolean;
    executionId?: string;
    actions?: Action[];
    /** Ordered view of this turn's blocks — see `Block`. Empty for turns
     * that don't carry any (plain user messages) or for sources whose
     * on-disk format doesn't preserve interleaving. */
    blocks?: Block[];
    cost?: number;
  }[];
}

function Body() {
  const x = useInspector();
  const workflows = createMemo(() => workflowIndex(x.data().workspaces));
  const detail = () => x.view() === "session" && !!x.selected();
  const errors = () => [x.error(), x.indexError(), x.storageError()].filter(Boolean).join(" · ");
  return (
    <>
      <Tabs />
      <UpdateBanner />
      <Filters />
      <Show when={errors()}>
        <div role="alert" class={ui.error}>
          {errors()}{" "}
          <button class="control" onClick={() => (x.indexError() ? void x.reindex() : void x.refresh(true))}>
            Retry
          </button>
        </div>
      </Show>
      <div class={s.body}>
        <Show when={!x.prefs().collapsed}>
          <Sidebar />
        </Show>
        <main class={s.main}>
          <div class={s.content({ transcript: detail() })} ref={x.attach}>
            <Show when={!detail()}><ScrollIndicator /></Show>
            <Switch>
              <Match when={x.view() === "workspaces"}>
                <Workspaces />
              </Match>
              <Match when={x.view() === "dashboard" || x.view() === "tokens"}>
                <Dashboard />
              </Match>
              <Match when={x.view() === "search"}>
                <SearchView />
              </Match>
              <Match when={x.view() === "projects"}>
                <ProjectsView />
              </Match>
              <Match when={x.view() === "analyze"}>
                <AnalyzeView />
              </Match>
              <Match when={x.view() === "settings"}>
                <SettingsView />
              </Match>
              <Match when={!x.selected()}>
                <section class="page">
                  <header class="between">
                    <h2>Sessions</h2>
                    <span class="muted">{count(x.scope().rows.length)} in view</span>
                  </header>
                  <SessionTable rows={x.scope().rows} />
                </section>
              </Match>
              <Match when={x.sessionError()}>
                <div role="alert" class={ui.error}>
                  {x.sessionError()}{" "}
                  <button class="control" onClick={x.back}>
                    Back
                  </button>
                </div>
              </Match>
              <Match when={x.session()}>
                <Show when={x.selectionKey()} keyed>
                  {(key) =>
                    key && (
                      <SessionView
                        session={x.session()!}
                        workflow={workflows().get(x.session()!.sessionId)}
                        onOpenSession={x.open}
                      />
                    )
                  }
                </Show>
              </Match>
              <Match when={true}>
                <div class={ui.empty}>Loading session…</div>
              </Match>
            </Switch>
          </div>
        </main>
      </div>
    </>
  );
}
export default function App() {
  const inspector = buildInspector();
  return (
    <Inspector value={inspector}>
      <div class={s.window + " inspector"}>
        <Body />
      </div>
    </Inspector>
  );
}

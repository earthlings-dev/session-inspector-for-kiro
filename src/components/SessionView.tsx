import {
  Bot,
  User,
  Gauge,
  Zap,
  Layers,
  Terminal,
  FileText,
  Search,
  PenLine,
  Brain,
  MessageSquare,
  ChevronDown,
  ChevronRight,
  Coins,
  BookOpen,
  Clock,
  Copy,
  Check,
  LoaderCircle,
  X,
  ChevronLeft,
  Workflow,
} from "@lucide/solid";
import { createContext, createSignal, onSettled, Show, useContext } from "solid-js";
import { assignInlineVars } from "@vanilla-extract/dynamic";
import type { SessionDetail, Action, Source, WorkflowRun } from "../App";
import { formatCount, formatDuration } from "../lib/format";
import { SOURCE_DISPLAY_NAMES } from "../lib/source";
import { SourceIcon } from "./SourceIcon";
import { WorkflowStatusIcon } from "./WorkflowStatusIcon";
import { useApplication } from "../lib/application";
import { getSubagentSession } from "../lib/api";
import { useLatestRequest } from "../lib/useLatestRequest";
import { flattenNodes, leafNodes, statusLabel } from "../lib/workflow";
import * as s from "../styles/transcript.css.ts";
import * as ui from "../styles/base.css.ts";

interface Props {
  session: SessionDetail;
  workflow: SessionWorkflowContext | undefined;
  onOpenSession: (workspaceId: string, sessionId: string) => void;
}

export interface SessionWorkflowContext {
  run: WorkflowRun;
  workspaceId: string;
  parent: { workspaceId: string; title: string } | null;
}

function WorkflowBar(props: {
  sessionId: string;
  workflow: SessionWorkflowContext;
  open: Props["onOpenSession"];
}) {
  const { run, workspaceId, parent } = props.workflow;
  const leaves = leafNodes(run.steps);
  const position = leaves.findIndex((node) => node.sessionId === props.sessionId);
  const steps = flattenNodes(run.steps).filter((node) => node.sessionId);
  const index = steps.findIndex((node) => node.sessionId === props.sessionId);
  const previous = index > 0 ? steps[index - 1] : undefined;
  const next = index >= 0 ? steps[index + 1] : undefined;
  const owner = run.parentSessionId;
  return (
    <div class={s.trail}>
      <Workflow size={13} /> <strong>{run.name}</strong>
      {run.status && (
        <>
          <WorkflowStatusIcon status={run.status} />
          {statusLabel(run.status)}
        </>
      )}
      {position >= 0 && (
        <span>
          Step {position + 1} of {leaves.length}
        </span>
      )}
      {owner && (
        <span>
          Created by{" "}
          {parent ? (
            <button
              class={ui.action({ intent: "subtle" })}
              onClick={() => props.open(parent.workspaceId, owner)}
            >
              {parent.title || "Untitled session"}
            </button>
          ) : (
            owner
          )}
        </span>
      )}
      <button
        class={ui.action()}
        disabled={!previous}
        title={previous?.nodeId ?? "No previous step"}
        onClick={() => {
          if (previous?.sessionId) props.open(workspaceId, previous.sessionId);
        }}
      >
        <ChevronLeft size={12} /> Prev
      </button>
      <button
        class={ui.action()}
        disabled={!next}
        title={next?.nodeId ?? "No next step"}
        onClick={() => {
          if (next?.sessionId) props.open(workspaceId, next.sessionId);
        }}
      >
        Next <ChevronRight size={12} />
      </button>
    </div>
  );
}

interface SubagentSelection {
  action: Action;
  subSessionId: string;
}

const Selection = createContext<{
  selected: () => SubagentSelection | null;
  select: (selection: SubagentSelection) => void;
}>();

const icons: Record<string, typeof Zap> = {
  reasoning: Brain,
  say: MessageSquare,
  runCommand: Terminal,
  readFiles: FileText,
  search: Search,
  replace: PenLine,
  write: PenLine,
  create: PenLine,
  knowledge: BookOpen,
  subagent: Layers,
};

type UnknownRecord = Record<string, unknown>;

/** Narrows a tool input/output value to a plain object, if it is one. */
function asRecord(value: unknown): UnknownRecord | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as UnknownRecord)
    : undefined;
}

/** First truthy value as a string (mirrors `a || b || ...` on loosely typed
 * tool payloads), or `undefined` when none is truthy. */
function firstText(...values: unknown[]): string | undefined {
  for (const v of values) if (v) return String(v);
  return undefined;
}

function describeAction(action: Action): string {
  const { actionType, input } = action;
  const { command, cmd, files, operations, path, query, searchQuery, file, paths, subAgentName } =
    input ?? {};
  switch (actionType) {
    case "runCommand":
      return firstText(command, cmd) ?? "command";
    case "readFiles": {
      // IDE: files[].path ; CLI read tool: operations[].path
      if (Array.isArray(files)) return files.map((f: unknown) => asRecord(f)?.["path"]).join(", ");
      if (Array.isArray(operations))
        return (
          operations
            .map((o: unknown) => {
              const r = asRecord(o);
              return firstText(r?.["path"], r?.["target"]) ?? "";
            })
            .filter(Boolean)
            .join(", ") || "read"
        );
      if (path) return String(path);
      return "read";
    }
    case "search":
      return firstText(query, searchQuery) ?? "search";
    case "replace":
    case "write":
    case "create":
      return firstText(file, path) ?? actionType;
    case "getDiagnostics":
      return Array.isArray(paths) ? paths.join(", ") : "diagnostics";
    case "knowledge":
      return firstText(command, query) ?? "knowledge";
    case "subagent":
      return firstText(subAgentName) ?? "sub-agent";
    default:
      return actionType;
  }
}

function Output({ output }: { output: unknown }) {
  const shell = asRecord(output);
  if (shell && (shell["stdout"] !== undefined || shell["stderr"] !== undefined)) {
    return (
      <>
        {shell["exit_status"] != null && <span>Exit status {String(shell["exit_status"])}</span>}
        {!!shell["stdout"] && <pre class={s.output}>{String(shell["stdout"])}</pre>}
        {!!shell["stderr"] && <pre class={s.stderr}>{String(shell["stderr"])}</pre>}
      </>
    );
  }
  return <pre class={s.output}>{typeof output === "string" ? output : JSON.stringify(output, null, 2)}</pre>;
}

function ActionBlock({ action }: { action: Action }) {
  const context = useContext(Selection);
  const [expanded, setExpanded] = createSignal(false);
  const thinking = action.actionType === "reasoning";
  const text = firstText(asRecord(action.output)?.["message"]);
  const child = action.subSessionId;
  if (action.actionType === "say" && text) return <div class={s.text}>{text}</div>;
  if (action.actionType === "subagent" && child) {
    return (
      <button
        class={s.childLink({ selected: context.selected()?.subSessionId === child })}
        onClick={() => context.select({ action, subSessionId: child })}
      >
        <Layers size={12} />
        <span class={s.label}>{describeAction(action)}</span>
        {action.actionState === "Error" && <span class={s.status.Error}>Error</span>}
        {(!action.actionState || action.actionState === "Pending") && (
          <span class={s.status.Pending}>Pending</span>
        )}
        <ChevronRight size={12} />
      </button>
    );
  }
  const Icon = icons[action.actionType] ?? Zap;
  return (
    <div>
      <button
        class={s.action}
        aria-expanded={expanded() ? "true" : "false"}
        onClick={() => setExpanded((was) => !was)}
      >
        {expanded() ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
        <Icon size={12} />
        <span class={s.label}>{thinking ? "Thinking" : describeAction(action)}</span>
        {action.rawToolName && action.rawToolName !== action.actionType && (
          <small>[{action.rawToolName}]</small>
        )}
        {action.actionState && action.actionState !== "Success" && (
          <span class={action.actionState === "Error" ? s.status.Error : s.status.Pending}>
            {action.actionState}
          </span>
        )}
      </button>
      <Show when={expanded()}>
        <div class={s.details}>
          {thinking ? (
            <div class={s.text}>{text}</div>
          ) : (
            <>
              {action.input && <pre class={s.output}>{JSON.stringify(action.input, null, 2)}</pre>}
              {action.output != null && <Output output={action.output} />}
            </>
          )}
        </div>
      </Show>
    </div>
  );
}

function Message({ entry, source }: { entry: SessionDetail["history"][number]; source: Source }) {
  const user = entry.role === "user";
  return (
    <article class={s.message({ author: user ? "user" : source })}>
      <header class={s.speaker}>
        {user ? <User size={12} /> : <Bot size={12} class={ui.sourceText[source]} />}
        {entry.role}
        {!!entry.cost && <span class={s.cost}>{entry.cost.toFixed(2)} credits</span>}
      </header>
      {entry.blocks?.length ? (
        entry.blocks.map((block) =>
          block.type === "text" ? <div class={s.text}>{block.text}</div> : <ActionBlock action={block} />,
        )
      ) : (
        <>
          {entry.content && <div class={s.text}>{entry.content}</div>}
          {entry.actions?.map((action) => (
            <ActionBlock action={action} />
          ))}
          {!entry.content && !entry.actions?.length && <em>(empty)</em>}
        </>
      )}
    </article>
  );
}

const PAGE_SIZE = 20;

// Keep an expanded action or text selection mounted as it scrolls out of view.
function TranscriptPage(props: { entries: SessionDetail["history"]; source: Source; first: boolean }) {
  let page!: HTMLDivElement;
  const [height, setHeight] = createSignal(props.first ? 0 : props.entries.length * 136);
  onSettled(() => {
    const element = page;
    if (typeof IntersectionObserver === "undefined") {
      setHeight(0);
      return undefined;
    }
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (!entry) return;
        if (entry.isIntersecting) {
          setHeight(0);
        } else if (
          !element.matches(":focus-within") &&
          !element.querySelector('[aria-expanded="true"]') &&
          !window.getSelection()?.containsNode(element, true)
        ) {
          setHeight(element.getBoundingClientRect().height);
        }
      },
      { root: element.closest("[data-transcript]"), rootMargin: "1200px 0px" },
    );
    observer.observe(element);
    return () => observer.disconnect();
  });
  return (
    <div
      ref={(element) => {
        page = element;
      }}
    >
      <Show
        when={!height()}
        fallback={
          <div class={s.placeholder} style={assignInlineVars({ [s.measuredHeight]: height() + "px" })} />
        }
      >
        <div class={s.messages}>
          {props.entries.map((entry) => (
            <Message entry={entry} source={props.source} />
          ))}
        </div>
      </Show>
    </div>
  );
}

function MessageList({ session }: { session: SessionDetail }) {
  const history = session.history;
  return (
    <div class={s.messages}>
      {history.length <= PAGE_SIZE * 3
        ? history.map((entry) => <Message entry={entry} source={session.source} />)
        : Array.from({ length: Math.ceil(history.length / PAGE_SIZE) }, (_, i) => (
            <TranscriptPage
              entries={history.slice(i * PAGE_SIZE, (i + 1) * PAGE_SIZE)}
              first={!i}
              source={session.source}
            />
          ))}
    </div>
  );
}

function SubAgentPane(props: {
  sessionId: string;
  selection: SubagentSelection;
  close: () => void;
  width: number;
}) {
  const { action, subSessionId } = props.selection;
  const [trace, setTrace] = createSignal<SessionDetail | null>(null);
  const [error, setError] = createSignal("");
  const request = useLatestRequest();
  void request.run(() => getSubagentSession(props.sessionId, subSessionId), setTrace, setError);
  const prompt = firstText(action.input?.["prompt"]);
  const failure = firstText(asRecord(action.output)?.["errorMessage"]);
  return (
    <aside class={s.pane} style={assignInlineVars({ [s.paneWidth]: props.width + "px" })}>
      <header class={s.paneHeader}>
        <div class={ui.sectionHeader}>
          <h3 class={ui.sectionTitle}>
            <Layers size={14} /> {describeAction(action)}
          </h3>
          <button
            class={ui.action({ intent: "subtle" })}
            aria-label="Close sub-agent pane"
            onClick={props.close}
          >
            <X size={14} />
          </button>
        </div>
        <div class={action.actionState === "Error" ? s.status.Error : ui.subtitle}>
          {action.actionState === "Error" || action.actionState === "Pending"
            ? action.actionState
            : "Sub-agent transcript"}
        </div>
        {prompt && <div class={s.prompt}>{prompt}</div>}
        {failure && <div class={ui.error}>{failure}</div>}
      </header>
      <div class={s.scroll} data-transcript="">
        <Show when={error()}>
          <p role="alert" class={ui.error}>
            {error()}
          </p>
        </Show>
        <Show
          when={trace()}
          keyed
          fallback={
            !error() && (
              <div class={ui.empty}>
                <LoaderCircle class={ui.spinner} size={14} /> Loading sub-agent transcript…
              </div>
            )
          }
        >
          {(child) => (
            <div class={s.transcript}>
              {child.history.length ? <MessageList session={child} /> : <em>(no transcript recorded)</em>}
            </div>
          )}
        </Show>
      </div>
    </aside>
  );
}

/** Builds the shell command to resume this session from its workspace. */
function resumeCommand(session: SessionDetail, cliPath: string): string {
  const flags = session.source === "unified" ? "--v3 " : "";
  const bin = cliPath.trim() || "kiro-cli";
  return `cd ${session.workspacePath} && ${bin} ${flags}--resume-id ${session.sessionId}`;
}

async function copyToClipboard(text: string) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    // Clipboard API unavailable — fall back to a hidden textarea + execCommand.
    const el = document.createElement("textarea");
    el.value = text;
    el.style.position = "fixed";
    el.style.opacity = "0";
    document.body.appendChild(el);
    el.select();
    document.execCommand("copy");
    document.body.removeChild(el);
  }
}

function SessionIdCopy({ session }: { session: SessionDetail }) {
  const { settings } = useApplication();
  const [open, setOpen] = createSignal(false);
  const [copied, setCopied] = createSignal(false);
  let root!: HTMLDivElement;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const outside = (event: MouseEvent) => {
    if (event.target instanceof Node && !root.contains(event.target)) setOpen(false);
  };
  onSettled(() => {
    document.addEventListener("mousedown", outside);
    return () => {
      document.removeEventListener("mousedown", outside);
      clearTimeout(timer);
    };
  });
  async function copy(text: string) {
    await copyToClipboard(text);
    setOpen(false);
    setCopied(true);
    clearTimeout(timer);
    timer = setTimeout(() => setCopied(false), 1500);
  }
  return (
    <div
      ref={(element) => {
        root = element;
      }}
      class={s.copy}
    >
      <button
        class={ui.action({ intent: "subtle" })}
        aria-expanded={open() ? "true" : "false"}
        title="Copy session ID or resume command"
        onClick={() => setOpen((was) => !was)}
      >
        {copied() ? (
          <>
            <Check size={12} /> Copied
          </>
        ) : (
          <>
            {session.sessionId} <ChevronDown size={11} />
          </>
        )}
      </button>
      <Show when={open()}>
        <div class={s.menu}>
          <button class={ui.action({ intent: "subtle" })} onClick={() => copy(session.sessionId)}>
            <Copy size={12} /> Copy session ID
          </button>
          <button
            class={ui.action({ intent: "subtle" })}
            onClick={() => copy(resumeCommand(session, settings.kiroCliPath()))}
          >
            <Terminal size={12} /> Copy resume command
          </button>
        </div>
      </Show>
    </div>
  );
}

export function SessionView(props: Props) {
  const { settings } = useApplication();
  const session = props.session;
  const [selected, select] = createSignal<SubagentSelection | null>(null);
  const [width, setWidth] = createSignal<number | null>(null);
  let container!: HTMLDivElement;
  function resize(next: number) {
    setWidth(Math.max(280, Math.min(next, container.clientWidth - 360)));
  }
  const selection = {
    selected,
    select(child: SubagentSelection) {
      if (width() === null) resize(container.clientWidth / 2);
      select(child);
    },
  };

  return (
    <Selection value={selection}>
      <div
        ref={(element) => {
          container = element;
        }}
        class={s.split}
      >
        <div class={s.scroll} data-transcript="">
          <div class={s.transcript}>
            <Show when={props.workflow} keyed>
              {(workflow) => (
                <WorkflowBar workflow={workflow} sessionId={session.sessionId} open={props.onOpenSession} />
              )}
            </Show>
            <header>
              <div class={s.title}>
                {(settings.showNonUnified() || session.source !== "unified") && (
                  <span class={ui.badge[session.source]}>
                    <SourceIcon source={session.source} size={10} />
                    {SOURCE_DISPLAY_NAMES[session.source]}
                  </span>
                )}
                {session.source === "cli" && session.cliVersion != null && (
                  <small>v{session.cliVersion}</small>
                )}
                <h2 class={ui.title}>{session.title || "Untitled session"}</h2>
              </div>
              <div class={s.metadata}>
                <span class={s.path}>{session.workspacePath}</span>
                <SessionIdCopy session={session} />
              </div>
              <div class={s.metadata}>
                <span>
                  <Bot size={12} /> {session.model}
                </span>
                <span>
                  <Zap size={12} /> {session.source === "cli" ? "agent:" : ""}
                  {session.autonomyMode}
                </span>
                <span>
                  <Gauge size={12} /> {session.contextUsage.toFixed(1)}% context
                </span>
                <span>{formatCount(session.messageCount, "message")}</span>
                {!!session.durationMs && (
                  <span>
                    <Clock size={12} /> {formatDuration(session.durationMs)}
                  </span>
                )}
                {session.totalCost > 0 && (
                  <span>
                    <Coins size={12} /> {session.totalCost.toFixed(2)} credits
                  </span>
                )}
              </div>
            </header>
            <MessageList session={session} />
          </div>
        </div>
        <Show when={selected()} keyed>
          {(child) => (
            <>
              <div
                role="separator"
                aria-orientation="vertical"
                aria-label="Resize sub-agent pane"
                class={s.handle}
                tabindex={0}
                onPointerDown={(e) => e.currentTarget.setPointerCapture(e.pointerId)}
                onPointerMove={(e) => {
                  if (e.currentTarget.hasPointerCapture(e.pointerId))
                    resize(container.getBoundingClientRect().right - e.clientX);
                }}
                onKeyDown={(e) => {
                  if (e.key === "ArrowLeft" || e.key === "ArrowRight")
                    resize((width() ?? 420) + (e.key === "ArrowLeft" ? 20 : -20));
                }}
              />
              <SubAgentPane
                sessionId={session.sessionId}
                selection={child}
                width={width() ?? 420}
                close={() => select(null)}
              />
            </>
          )}
        </Show>
      </div>
    </Selection>
  );
}

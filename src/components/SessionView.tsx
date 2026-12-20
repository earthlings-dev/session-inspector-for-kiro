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
import {
  createContext,
  createSignal,
  createMemo,
  createEffect,
  For,
  onSettled,
  Show,
  useContext,
} from "solid-js";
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
import { Markdown, CopyText, copyText } from "./Markdown";
import { useInspector } from "../lib/inspector";
import { count, summarize, type Sample } from "../lib/scope";
import { labels } from "./Tabs";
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
  const reader = useContext(Reader);
  const [expanded, setExpanded] = createSignal(reader?.all() ?? false);
  createEffect(
    () => reader?.expansion(),
    () => {
      setExpanded(reader?.all() ?? false);
    },
  );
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
        <span class={s.label} title={describeAction(action)}>
          {thinking ? "Thinking" : describeAction(action)}
        </span>
        {action.rawToolName && action.rawToolName !== action.actionType && (
          <small>[{action.rawToolName}]</small>
        )}
        {action.durationMs != null && (
          <small>
            {action.durationMs < 1000 ? action.durationMs + "ms" : formatDuration(action.durationMs)}
          </small>
        )}
        {action.actionState && (
          <span
            class={
              action.actionState === "Error"
                ? s.status.Error
                : action.actionState === "Success"
                  ? s.status.Success
                  : s.status.Pending
            }
          >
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

type Entry = SessionDetail["history"][number];
const Reader = createContext<{
  raw: () => boolean;
  all: () => boolean;
  expansion: () => number;
  target: () => number;
}>();
function Message(props: {
  entry: Entry;
  source: Source;
  index: number;
  sample: Sample | undefined;
  previous: Entry | undefined;
}) {
  const reader = useContext(Reader);
  const entry = props.entry;
  const user = entry.role === "user";
  const delta = () => (entry.at && props.previous?.at ? entry.at - props.previous.at : 0);
  const render = (text: string) => <Markdown text={text} raw={reader?.raw() ?? false} />;
  return (
    <article
      class={s.message({ author: user ? "user" : props.source })}
      data-position={props.index}
      data-current={reader?.target() === props.index ? "true" : "false"}
    >
      <header class={s.speaker}>
        {user ? <User size={13} /> : <Bot size={13} class={ui.sourceText[props.source]} />}
        {entry.role}
        {entry.at != null && (
          <time title={new Date(entry.at).toLocaleString()}>{new Date(entry.at).toLocaleTimeString()}</time>
        )}
        {delta() > 0 && <span>+{formatDuration(delta())}</span>}
        <span class={s.cost}>
          {props.sample?.tokens && (
            <span>
              {count(props.sample.tokens.input)} in · {count(props.sample.tokens.output)} out ·{" "}
              {count(props.sample.tokens.cached)} cached ·{" "}
            </span>
          )}
          {props.sample?.durationMs != null && formatDuration(props.sample.durationMs) + " · "}
          {props.sample?.credits != null || !!entry.cost
            ? count(props.sample?.credits ?? entry.cost) + " cr"
            : ""}
        </span>
        <CopyText text={entry.content} label="Copy original message" />
      </header>
      {entry.blocks?.length ? (
        entry.blocks.map((block) =>
          block.type === "text" ? render(block.text) : <ActionBlock action={block} />,
        )
      ) : (
        <>
          {entry.content && render(entry.content)}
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
interface Indexed {
  entry: Entry;
  index: number;
  sample: Sample | undefined;
  previous: Entry | undefined;
}
function TranscriptPage(props: { entries: Indexed[]; source: Source; first: boolean }) {
  const reader = useContext(Reader);
  const selected = () => props.entries.some((item) => item.index === reader?.target());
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
        when={!height() || selected() || reader?.all()}
        fallback={
          <div class={s.placeholder} style={assignInlineVars({ [s.measuredHeight]: height() + "px" })} />
        }
      >
        <div class={s.messages}>
          <For each={props.entries} keyed={(item) => item.entry}>
            {(item) => (
              <Message
                entry={item().entry}
                index={item().index}
                previous={item().previous}
                sample={item().sample}
                source={props.source}
              />
            )}
          </For>
        </div>
      </Show>
    </div>
  );
}

function rows(session: SessionDetail) {
  const samples = new Map(
    (session.facts?.samples ?? [])
      .filter((s) => s.message != null && (s.tokens || s.credits != null || s.turns))
      .map((s) => [s.message, s]),
  );
  return session.history.map((entry, index) => ({
    entry,
    index,
    sample: samples.get(index),
    previous: session.history[index - 1],
  }));
}
function MessageList(props: { session: SessionDetail; entries?: Indexed[] }) {
  const pages = createMemo(() => {
    const list = props.entries ?? rows(props.session);
    return Array.from({ length: Math.ceil(list.length / PAGE_SIZE) }, (_, i) =>
      list.slice(i * PAGE_SIZE, (i + 1) * PAGE_SIZE),
    );
  });
  return (
    <div class={s.messages}>
      <For each={pages()} keyed={false}>
        {(page, i) => <TranscriptPage entries={page()} first={!i} source={props.session.source} />}
      </For>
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
  const x = useInspector();
  createEffect(
    () => x.revision(),
    () => {
      void request.run(
        () => getSubagentSession(props.sessionId, subSessionId),
        (next) => {
          setTrace(next);
          setError("");
        },
        setError,
      );
    },
  );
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
              {child().history.length ? <MessageList session={child()} /> : <em>(no transcript recorded)</em>}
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

function SessionIdCopy(props: { session: SessionDetail }) {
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
    await copyText(text);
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
            {props.session.sessionId} <ChevronDown size={11} />
          </>
        )}
      </button>
      <Show when={open()}>
        <div class={s.menu}>
          <button class={ui.action({ intent: "subtle" })} onClick={() => copy(props.session.sessionId)}>
            <Copy size={12} /> Copy session ID
          </button>
          <button
            class={ui.action({ intent: "subtle" })}
            onClick={() => copy(resumeCommand(props.session, settings.kiroCliPath()))}
          >
            <Terminal size={12} /> Copy resume command
          </button>
        </div>
      </Show>
    </div>
  );
}

export function SessionView(props: Props) {
  const session = () => props.session;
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
        <Conversation session={session()} workflow={props.workflow} onOpenSession={props.onOpenSession} />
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
                sessionId={session().sessionId}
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

function Conversation(props: Props) {
  const x = useInspector(),
    { settings } = useApplication();
  const session = () => props.session;
  const [raw, setRaw] = createSignal(false);
  const [all, setAll] = createSignal(false);
  const [expansion, setExpansion] = createSignal(0);
  const [find, setFind] = createSignal(x.selected()?.term ?? "");
  const [type, setType] = createSignal("");
  const [target, setTarget] = createSignal(-1);
  const [unread, setUnread] = createSignal(0);
  const [timeline, toggleTimeline] = createSignal(false);
  let scroll!: HTMLDivElement;
  let following = false;
  const facts = () => session().facts;
  const scoped = createMemo(() => x.scope().rows.find((r) => r.key === x.selectionKey()));
  const stats = createMemo(() => summarize(facts()?.samples ?? []));
  const entries = createMemo(() => rows(session()));
  const fails = (entry: Entry) =>
    entry.actions?.some((a) => a.actionState === "Error") ||
    entry.blocks?.some((b) => b.type === "action" && b.actionState === "Error");
  const hasTool = (entry: Entry) => !!entry.actions?.length || entry.blocks?.some((b) => b.type === "action");
  const visible = createMemo(() =>
    entries().filter(({ entry }) => {
      switch (type()) {
        case "tool":
          return hasTool(entry);
        case "error":
          return fails(entry);
        case "user":
        case "assistant":
          return entry.role === type();
        default:
          return true;
      }
    }),
  );
  const matches = createMemo(() => {
    const tokens = find().toLowerCase().replaceAll('"', "").split(/\s+/).filter(Boolean);
    if (!tokens.length) return [];
    return visible().filter(({ entry }) => {
      const text = (
        entry.content +
        " " +
        (entry.actions
          ?.map((a) => a.rawToolName + " " + describeAction(a) + " " + JSON.stringify(a.input))
          .join(" ") ?? "")
      ).toLowerCase();
      return tokens.every((t) => text.includes(t));
    });
  });
  const failures = createMemo(() => visible().filter((r) => fails(r.entry)));
  const prompts = createMemo(() => visible().filter((r) => r.entry.role === "user"));
  function go(index: number) {
    setTarget(index);
    requestAnimationFrame(() =>
      scroll.querySelector('[data-position="' + index + '"]')?.scrollIntoView({ block: "center" }),
    );
  }
  function jump(list: Indexed[], reverse = false) {
    const next = reverse
      ? ([...list].reverse().find((item) => item.index < target()) ?? list.at(-1))
      : (list.find((item) => item.index > target()) ?? list[0]);
    if (next) go(next.index);
  }
  function latest() {
    scroll.scrollTop = scroll.scrollHeight;
    following = true;
    setUnread(0);
  }
  onSettled(() => {
    const position = x.selected()?.position;
    if (position != null) {
      const best = matches().find((r) => r.index === position) ?? matches()[0];
      go(best?.index ?? position);
    }
    return undefined;
  });
  createEffect(
    () => session().history.length,
    (length, before) => {
      if (before === undefined || length <= before) return;
      if (following) requestAnimationFrame(latest);
      else setUnread((n) => n + length - before);
    },
  );
  const jumpControls = (name: string, items: Indexed[]) => (
    <span class="line">
      <button
        class="icon"
        aria-label={"Previous " + name}
        disabled={!items.length}
        onClick={() => jump(items, true)}
      >
        <ChevronLeft size={14} />
      </button>
      {items.length} {name}
      {items.length === 1 ? "" : name === "match" ? "es" : "s"}
      <button class="icon" aria-label={"Next " + name} disabled={!items.length} onClick={() => jump(items)}>
        <ChevronRight size={14} />
      </button>
    </span>
  );
  const events = createMemo(() => {
    let subtotal = 0;
    return (facts()?.samples ?? [])
      .filter((s) => s.turns || s.compactions || s.contextResets || s.permission || s.context != null)
      .map((s) => {
        subtotal += s.tokens?.total ?? 0;
        const cumulative = subtotal;
        if (s.compactions || s.contextResets) subtotal = 0;
        return { s, cumulative };
      });
  });
  const modes = () => [
    ...new Set(
      [facts()?.permission, ...events().map((e) => e.s.permission)].filter((m) => m && m !== "Unknown"),
    ),
  ];
  return (
    <Reader value={{ raw, all, expansion, target }}>
      <div class="sessionBody">
        <div class="sessionHeader">
          <div class="between">
            <button class="link line" onClick={x.back}>
              <ChevronLeft size={15} /> Back to {labels[x.selected()?.origin ?? "session"]}
            </button>
            <div class="line">
              {["Rendered", "Raw"].map((label, i) => (
                <button class={ui.option({ active: raw() === !!i })} onClick={() => setRaw(!!i)}>
                  {label}
                </button>
              ))}
            </div>
          </div>
          <Show when={props.workflow} keyed>
            {(workflow) => (
              <WorkflowBar workflow={workflow} sessionId={session().sessionId} open={props.onOpenSession} />
            )}
          </Show>
          <div class="between">
            <h2>{session().title || "Untitled session"}</h2>
            <SessionIdCopy session={session()} />
          </div>
          <Show when={!scoped()}>
            <p class="warning">
              This conversation is outside the current filters.{" "}
              <button class="link" onClick={x.back}>
                Return to selection
              </button>
            </p>
          </Show>
          <Show when={scoped() && x.filters().period !== "all"}>
            <small class="muted">
              In range · {count(scoped()?.tokens)} tokens · {count(scoped()?.credits)} credits. Full session
              below.
            </small>
          </Show>
          <div class="pills muted">
            {(settings.showNonUnified() || session().source !== "unified") && (
              <span class="line">
                <SourceIcon source={session().source} />
                {SOURCE_DISPLAY_NAMES[session().source]}
                {session().cliVersion ? " v" + session().cliVersion : ""}
              </span>
            )}
            <span class="pill">{facts()?.agent || "Kiro"}</span>
            <span class="pill">{session().model}</span>
            <span class="pill">{modes().join(" → ") || "Unknown"}</span>
            <span class={s.path} title={session().workspacePath}>
              {session().workspacePath}
            </span>
          </div>
          <div class="pills muted">
            <MessageSquare size={13} />
            {formatCount(session().messageCount, "message")}
            <Gauge size={13} />
            {count(session().contextUsage)}% context
            <Clock size={13} />
            {session().durationMs != null ? formatDuration(session().durationMs!) : "—"}{" "}
            {session().source === "ide" ? "active" : "elapsed"}
            <Coins size={13} />
            {count(stats().credits)} credits
            <span>
              {count(stats().tokens)} tokens · {count(stats().input)} in · {count(stats().output)} out
            </span>
            <button class="link" onClick={() => toggleTimeline(!timeline())}>
              {timeline() ? "Hide timeline" : "Timeline"}
            </button>
          </div>
          <Show when={timeline()}>
            <div class="tableWrap" style={{ "max-height": "185px" }}>
              <table>
                <thead>
                  <tr>
                    {["Event", "Time", "Tokens", "Since compaction", "Context", "Permission", "Failures"].map(
                      (t) => (
                        <th>{t}</th>
                      ),
                    )}
                  </tr>
                </thead>
                <tbody>
                  <For each={events()}>
                    {({ s: sample, cumulative }, i) => (
                      <tr>
                        <td>
                          <button
                            class="link"
                            disabled={sample.message == null}
                            onClick={() => go(sample.message!)}
                          >
                            {sample.compactions
                              ? "Compaction"
                              : sample.contextResets
                                ? "Reset"
                                : "Event " + (i() + 1)}
                          </button>
                        </td>
                        <td>{sample.at ? new Date(sample.at).toLocaleTimeString() : "—"}</td>
                        <td>{count(sample.tokens?.total)}</td>
                        <td>{stats().tokens == null ? "—" : count(cumulative)}</td>
                        <td>{sample.context != null ? count(sample.context) + "%" : "—"}</td>
                        <td>{sample.permission ?? "—"}</td>
                        <td>
                          {facts()
                            ?.samples.find((p) => p.message === sample.message && p.tools?.length)
                            ?.tools?.filter((t) => t.state === "error").length ?? 0}
                        </td>
                      </tr>
                    )}
                  </For>
                </tbody>
              </table>
            </div>
          </Show>
          <div class="pills muted">
            <input
              type="search"
              class={ui.input}
              aria-label="Find in session"
              placeholder="Find in session"
              value={find()}
              onInput={(e) => setFind(e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") jump(matches(), e.shiftKey);
              }}
            />
            {find() && jumpControls("match", matches())}
            <select aria-label="Message type" value={type()} onChange={(e) => setType(e.currentTarget.value)}>
              <option value="">All messages</option>
              <option value="user">Prompts</option>
              <option value="assistant">Replies</option>
              <option value="tool">With tools</option>
              <option value="error">With errors</option>
            </select>
            {jumpControls("prompt", prompts())}
            <span class={failures().length ? "warning" : ""}>{jumpControls("error", failures())}</span>
            <button
              class="control"
              onClick={() => {
                setAll(!all());
                setExpansion((n) => n + 1);
              }}
            >
              {all() ? "Collapse tools" : "Expand tools"}
            </button>
          </div>
        </div>
        <div
          class={s.scroll}
          data-transcript=""
          ref={(el) => {
            scroll = el;
          }}
          onScroll={() => {
            following = scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 36;
            if (following) setUnread(0);
          }}
        >
          <div class={s.transcript}>
            <MessageList session={session()} entries={visible()} />
          </div>
        </div>
        <Show when={unread()}>
          {" "}
          <button class="primary newMessages" onClick={latest}>
            ↓ {formatCount(unread(), "new message")}
          </button>
        </Show>
      </div>
    </Reader>
  );
}

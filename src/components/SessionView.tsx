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
import { invoke } from "@tauri-apps/api/core";
import {
  actions,
  visibleEntry,
  showAction,
  showText,
  matchEntry,
  previewText,
  eventName,
  presets,
  kinds,
  type Entry,
} from "../lib/reader";
import { ScrollIndicator } from "./ScrollIndicator";
import { getSubagentSession, messagePage } from "../lib/api";
import { useLatestRequest } from "../lib/useLatestRequest";
import { flattenNodes, leafNodes, statusLabel } from "../lib/workflow";
import { Markdown, CopyText, copyText } from "./Markdown";
import { useInspector } from "../lib/inspector";
import { count, filterSamples, summarize, type Sample } from "../lib/scope";
import { tableOrder, type Columns } from "./Table";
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
          Step {count(position + 1)} of {count(leaves.length)}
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

/** Cache nested traces by their root and changed file revision. */
const traces = new Map<string, { version: number; promise: Promise<SessionDetail> }>();
function childTrace(x: ReturnType<typeof useInspector>, root: string, id: string) {
  const key = JSON.stringify([root, id]),
    version = x.childChanges().get(key) ?? 0;
  const cached = traces.get(key);
  if (cached?.version === version) return cached.promise;
  const promise = getSubagentSession(root, id);
  if (traces.size >= 32) traces.delete(traces.keys().next().value!);
  traces.set(key, { version, promise });
  void promise.catch(() => {
    if (traces.get(key)?.promise === promise) traces.delete(key);
  });
  return promise;
}
interface Hit {
  index: number;
  trail: string[];
  childIndex?: number;
}
// Side-by-side threads share message expansion preferences but have their own viewport.
const Reader = createContext<null | {
  updates: () => Map<string, NonNullable<Action["terminal"]>[]>;
  terminal: (origin: NonNullable<Action["terminal"]>) => void;
  raw: () => boolean;
  all: () => boolean;
  target: () => number;
  types: () => string[];
  errors: () => boolean;
  hit: () => Hit | undefined;
  query: () => string;
  reveal: () => boolean;
}>(null);
function ChildThread(props: { id: string; trail: string[] }) {
  const x = useInspector(),
    request = useLatestRequest();
  const [trace, setTrace] = createSignal<SessionDetail | null>(null),
    [error, setError] = createSignal("");
  const root = () => x.session()!.sessionId;
  createEffect(
    () => x.childChanges().get(JSON.stringify([root(), props.id])),
    () => {
      void request.run(
        () => childTrace(x, root(), props.id),
        (value) => {
          setTrace(value);
          setError("");
        },
        setError,
      );
    },
  );
  return (
    <div class="childThread">
      <Show when={error()}>
        <p class="bad">{error()}</p>
      </Show>
      <Show when={trace()} fallback={!error() && <span class="muted">Loading thread…</span>}>
        {(child) => (
          <>
            <small class="muted">
              {formatCount(child().history.length, "message")} ·{" "}
              {x.hasTokens() && count(summarize(child().facts?.samples ?? []).tokens) + " tokens · "}
              {count(summarize(child().facts?.samples ?? []).credits)} credits
            </small>
            <MessageList session={child()} trail={[...props.trail, props.id]} />
          </>
        )}
      </Show>
    </div>
  );
}

function ActionBlock(props: { action: Action; trail: string[]; id: string; position: number; index: number }) {
  const action = props.action,
    context = useContext(Selection),
    reader = useContext(Reader),
    x = useInspector();
  const thinking = action.actionType === "reasoning";
  const text = firstText(asRecord(action.output)?.["message"]);
  const child = action.subSessionId;
  const continuation = (action.rawToolName ?? action.actionType) === "write_stdin";
  const updates = () => reader?.updates().get(props.position + ":" + props.index);
  const picked = () =>
    props.trail.length > 0
      ? reader?.hit()?.trail.at(-1) === props.trail.at(-1) && reader?.hit()?.childIndex === props.position
      : reader?.hit()?.index === props.position;
  const showTypes = () => (picked() && reader?.reveal() ? kinds : (reader?.types() ?? kinds));
  const key = child ? JSON.stringify([...props.trail, child]) : props.id;
  const auto = () =>
    child ? reader?.hit()?.trail.includes(child) : reader?.all() || !!(reader?.query() && picked());
  const expanded = () =>
    !!(child && reader?.hit()?.trail.includes(child)) ||
    !!(reader?.reveal() && picked()) ||
    x.reader().expanded.has(key) ||
    (!!auto() && !x.reader().expanded.has("-" + key));
  function toggle() {
    const next = new Set(x.reader().expanded);
    if (expanded()) {
      next.delete(key);
      next.add("-" + key);
    } else {
      next.add(key);
      next.delete("-" + key);
    }
    x.setReader((old) => ({ ...old, expanded: next }));
  }
  const [output, setOutput] = createSignal<unknown>(action.output);
  const request = useLatestRequest();
  createEffect(
    () =>
      expanded() && showTypes().includes("Tool results") && action.outputKey
        ? x.session()?.handle
        : undefined,
    (handle) => {
      if (handle != null && action.outputKey)
        void request.run(
          () => invoke("tool_output", { handle, ...action.outputKey }),
          (value) => setOutput(() => value),
          setOutput,
        );
    },
  );
  if (action.actionType === "say" && text) return <MessageText text={text} id={props.id} picked={picked()} />;
  if (action.actionType === "subagent" && child) {
    if (props.trail.includes(child)) return <small class="warning">Thread already shown above</small>;
    return (
      <div class="nestedAgent">
        <div class="between">
          <button
            class={s.childLink({ selected: expanded() }) + " threadToggle"}
            aria-expanded={expanded() ? "true" : "false"}
            onClick={toggle}
          >
            {expanded() ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
            <Layers size={13} />
            <span class={s.label}>Subagent · {describeAction(action)}</span>
            <Show when={action.durationMs != null}>{formatDuration(action.durationMs!)}</Show>
            <span class={action.actionState === "Error" ? "bad" : "muted"}>
              {action.actionState || "Pending"}
            </span>
          </button>
          <button class="link" onClick={() => context.select({ action, subSessionId: child })}>
            Side by side
          </button>
        </div>
        <Show when={expanded()}>
          <Show when={firstText(action.input?.["prompt"])}>
            {(prompt) => <div class={s.prompt}>{prompt()}</div>}
          </Show>
          <ChildThread id={child} trail={props.trail} />
          <Show
            when={firstText(asRecord(action.output)?.["errorMessage"], asRecord(action.output)?.["response"])}
          >
            {(result) => <div class={s.text}>{result()}</div>}
          </Show>
        </Show>
      </div>
    );
  }
  const Icon = icons[action.actionType] ?? Zap;
  return (
    <div class={action.terminal && continuation ? "streamPart" : ""}
      data-call={props.index}>
      <Show when={action.terminal}>
        {(origin) => (
          <div class="line muted">
            <Terminal size={12} /> Terminal {origin().id}
            {continuation && !props.trail.length ? (
              <button class="link" onClick={() => reader?.terminal(origin())}>
                ↳ Go to exec_command · message {count(origin().message + 1)}
              </button>
            ) : continuation ? " · continued output" : " · command"}
            <Show when={!props.trail.length && updates()?.[0]}>
              {(next) => (
                <button class="link" onClick={() => reader?.terminal(next())}>
                  {continuation ? "Next update" : formatCount(updates()!.length, "update")} →
                </button>
              )}
            </Show>
          </div>
        )}
      </Show>
      <button class={s.action} aria-expanded={expanded() ? "true" : "false"} onClick={toggle}>
        {expanded() ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
        <Icon size={12} />
        <span
          class={s.label}
          title={showTypes().includes("Tool calls") ? describeAction(action) : action.rawToolName}
        >
          {thinking
            ? "Thinking"
            : showTypes().includes("Tool calls")
              ? describeAction(action)
              : "Result · " + (action.rawToolName || action.actionType)}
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
              {showTypes().includes("Tool calls") && action.input && (
                <pre class={s.output}>{JSON.stringify(action.input, null, 2)}</pre>
              )}
              <Show when={showTypes().includes("Tool results") && output() != null}>
                <Output output={output()} />
              </Show>
            </>
          )}
        </div>
      </Show>
    </div>
  );
}

function MessageText(props: { text: string; id: string; picked: boolean }) {
  const reader = useContext(Reader);
  const x = useInspector();
  const preview = createMemo(() => previewText(props.text));
  const open = () => x.reader().messageOverrides.get(props.id) ??
    (x.reader().expandMessages || !!(props.picked && reader?.query()));
  return (
    <div>
      <Markdown text={open() ? props.text : preview()} raw={reader?.raw() ?? false} />
      <Show when={preview() !== props.text}>
        <button class="link messageToggle" aria-expanded={open() ? "true" : "false"}
          onClick={() => {
            const next = new Map(x.reader().messageOverrides).set(props.id, !open());
            x.setReader((old) => ({ ...old, messageOverrides: next }));
          }}>
          {open() ? "Collapse message" : "Expand message · " + count(props.text.length) + " characters"}
        </button>
      </Show>
    </div>
  );
}

function Message(props: {
  entry: Entry;
  trail: string[];
  events: Sample[];
  source: Source;
  index: number;
  sample: Sample | undefined;
  previous: Entry | undefined;
}) {
  const reader = useContext(Reader);
  const x = useInspector();
  const entry = props.entry;
  const user = entry.role === "user";
  const picked = () =>
    props.trail.length
      ? reader?.hit()?.trail.at(-1) === props.trail.at(-1) && reader?.hit()?.childIndex === props.index
      : reader?.target() === props.index;
  const types = () => (picked() && reader?.reveal() ? kinds : (reader?.types() ?? kinds));
  const errors = () => !(picked() && reader?.reveal()) && !!reader?.errors();
  const showBody = () => showText(entry, types(), errors());
  const blockList = entry.blocks?.length
    ? entry.blocks
    : [
        ...(entry.content ? [{ type: "text" as const, text: entry.content }] : []),
        ...(entry.actions ?? []).map((a) => ({ ...a, type: "action" as const })),
      ];
  const delta = () => (entry.at && props.previous?.at ? entry.at - props.previous.at : 0);
  let actionIndex = 0;
  const indices = blockList.map((block) => block.type === "action" ? actionIndex++ : -1);
  return (
    <article
      class={s.message({ author: user ? "user" : props.source })}
      data-position={props.trail.length ? undefined : props.index}
      data-child={props.trail.at(-1)}
      data-row={props.index}
      data-current={picked() ? "true" : "false"}
    >
      <header class={s.speaker}>
        {user ? <User size={13} /> : <Bot size={13} class={ui.sourceText[props.source]} />}
        {entry.role}
        {entry.at != null && (
          <time title={new Date(entry.at).toLocaleString()}>{new Date(entry.at).toLocaleTimeString()}</time>
        )}
        {delta() > 0 && <span>+{formatDuration(delta())}</span>}
        <span class={s.cost}>
          {x.hasTokens() && props.sample?.tokens && (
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
      <Show when={types().includes("System events")}>
        <For each={props.events}>{(sample) => <span class="muted">{eventName(sample)}</span>}</For>
      </Show>
      {blockList.map((block, i) =>
        block.type === "text" ? (
          <Show when={showBody()}>
            <MessageText text={block.text} id={JSON.stringify([props.trail, props.index, i])} picked={picked()} />
          </Show>
        ) : (
          <Show
            when={
              showAction(block, types(), errors(), x.acceptResult()) ||
              (!!block.subSessionId && reader?.hit()?.trail.includes(block.subSessionId))
            }
          >
            <ActionBlock
              action={block}
              index={indices[i]!}
              position={props.index}
              trail={props.trail}
              id={JSON.stringify([props.trail, props.index, i])}
            />
          </Show>
        ),
      )}
    </article>
  );
}

const PAGE_SIZE = 20;

// Preserve focus and selected text when a page leaves the viewport.
interface Indexed {
  events: Sample[];
  entry: Entry;
  index: number;
  sample: Sample | undefined;
  previous: Entry | undefined;
}
function TranscriptPage(props: {
  entries: Indexed[];
  source: Source;
  first: boolean;
  handle: number | undefined;
  trail: string[];
}) {
  const reader = useContext(Reader);
  const selected = () =>
    props.entries.some(
      (item) => item.index === (props.trail.length ? reader?.hit()?.childIndex : reader?.target()),
    );
  const request = useLatestRequest();
  const [loaded, setLoaded] = createSignal(new Map<Entry, Entry>()),
    [issue, setIssue] = createSignal("");
  let page!: HTMLDivElement;
  const [height, setHeight] = createSignal(props.first ? 0 : props.entries.length * 136);
  createEffect(
    () => ({ items: props.entries, handle: props.handle, visible: !height() || selected() }),
    ({ items, handle, visible }) => {
      if (!visible) {
        request.invalidate();
        setLoaded(new Map());
        return;
      }
      if (!handle) return;
      const needed = items.filter((item) => item.entry.deferred && !loaded().has(item.entry));
      if (!needed.length) return;
      void request.run(
        () =>
          messagePage(
            handle,
            needed.map((item) => item.index),
          ),
        (page) => {
          const map = new Map(loaded());
          for (const r of page) {
            const item = items.find((obj) => obj.index === r.index);
            if (item) map.set(item.entry, r.entry);
          }
          setLoaded(map);
          setIssue("");
        },
        setIssue,
      );
    },
  );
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
        } else if (!element.matches(":focus-within") && !window.getSelection()?.containsNode(element, true)) {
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
        when={!height() || selected()}
        fallback={
          <div class={s.placeholder} style={assignInlineVars({ [s.measuredHeight]: height() + "px" })} />
        }
      >
        <div class={s.messages}>
          <Show when={issue()}>
            <span class="bad">{issue()}</span>
          </Show>
          <For each={props.entries} keyed={(item) => item.entry}>
            {(item) => (
              <Show
                when={item().entry.deferred ? loaded().get(item().entry) : item().entry}
                keyed
                fallback={<div class="messageSkeleton">Loading message…</div>}
              >
                {(entry) => (
                  <Message
                    trail={props.trail}
                    events={item().events}
                    entry={entry}
                    index={item().index}
                    previous={item().previous}
                    sample={item().sample}
                    source={props.source}
                  />
                )}
              </Show>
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
  const events = new Map<number, Sample[]>();
  let position = 0;
  for (const sample of session.facts?.samples ?? []) {
    if (sample.message != null) position = sample.message;
    if (!eventName(sample)) continue;
    const list = events.get(position) ?? [];
    list.push(sample);
    events.set(position, list);
  }
  return session.history.map((entry, index) => ({
    events: events.get(index) ?? [],
    entry,
    index,
    sample: samples.get(index),
    previous: session.history[index - 1],
  }));
}
function MessageList(props: { session: SessionDetail; entries?: Indexed[]; trail?: string[] }) {
  const reader = useContext(Reader);
  const x = useInspector();
  const pages = createMemo(() => {
    const list =
      props.entries ??
      rows(props.session).filter(
        (item) =>
          visibleEntry(item.entry, reader?.types() ?? kinds, reader?.errors() ?? false, x.acceptResult()) ||
          reader?.hit()?.trail.includes(props.session.sessionId) ||
          (reader?.types().includes("System events") && item.events.length),
      );
    return Array.from({ length: Math.ceil(list.length / PAGE_SIZE) }, (_, i) =>
      list.slice(i * PAGE_SIZE, (i + 1) * PAGE_SIZE),
    );
  });
  return (
    <div class={s.messages}>
      <For each={pages()} keyed={false}>
        {(page, i) => (
          <TranscriptPage
            entries={page()}
            first={!i}
            source={props.session.source}
            handle={props.session.handle}
            trail={props.trail ?? []}
          />
        )}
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
    () => x.childChanges().get(JSON.stringify([props.sessionId, subSessionId])),
    () => {
      void request.run(
        () => childTrace(x, props.sessionId, subSessionId),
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
        <ScrollIndicator />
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
              {child().history.length ? (
                <MessageList session={child()} trail={[subSessionId]} />
              ) : (
                <em>(no transcript recorded)</em>
              )}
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
  const x = useInspector();
  const session = () => props.session;
  const raw = createMemo(() => x.reader().raw),
    find = createMemo(() => x.reader().find),
    expanded = createMemo(() => x.reader().expanded),
    target = createMemo(() => x.reader().target),
    timeline = createMemo(() => x.reader().timeline);
  const setRaw = (raw: boolean) => x.setReader((old) => ({ ...old, raw }));
  const setFind = (find: string) => x.setReader((old) => ({ ...old, find }));
  const toggleTimeline = (timeline: boolean) => x.setReader((old) => ({ ...old, timeline }));
  const [all, setAll] = createSignal(false);
  const [showMarkers, setShowMarkers] = createSignal(false);
  const [errors, setErrors] = createSignal(false);
  const [hidden, setHidden] = createSignal(!!x.selected()?.term);
  const types = createMemo(() => x.prefs().messageTypes);
  const preset = (name: string) => {
    x.save({ messageTypes: presets[name] ?? ["Prompts", "Replies", "Tool calls", "Subagents"] });
    setErrors(name === "Failures");
  };
  const [matches, setMatches] = createSignal<Hit[]>([]);
  const [current, setCurrent] = createSignal(-1);
  const [problem, setProblem] = createSignal("");
  const hit = () => matches()[current()];
  const reveal = () => !!find().trim() && hidden();
  const search = useLatestRequest();
  const [unread, setUnread] = createSignal(0);
  let scroll!: HTMLDivElement;
  let following = false;
  const facts = () => session().facts;
  const scoped = createMemo(() => x.scope().rows.find((r) => r.key === x.selectionKey()));
  const stats = createMemo(() => summarize(filterSamples(facts()?.samples ?? [], x.acceptResult())));
  const tokens = () => (stats().tokens ?? 0) > 0 || (stats().input ?? 0) > 0 || (stats().output ?? 0) > 0;
  const entries = createMemo(() => rows(session()));
  const updates = createMemo(() => {
    const links = new Map<string, NonNullable<Action["terminal"]>[]>();
    const accept = x.acceptResult();
    for (const { entry, index } of entries()) {
      for (const [action, call] of actions(entry).entries()) {
        const root = call.terminal;
        if (!root || (root.message === index && root.action === action) ||
            (accept && call.result && !accept(call.result))) continue;
        const key = root.message + ":" + root.action;
        const list = links.get(key) ?? [];
        const last = list.at(-1);
        const location = { id: root.id, message: index, action };
        if (last) links.set(last.message + ":" + last.action, [location]);
        list.push(location);
        links.set(key, list);
      }
    }
    return links;
  });
  const fails = (entry: Entry) => actions(entry).some((a) => showAction(a, kinds, true, x.acceptResult()));
  const visible = createMemo(() =>
    entries().filter(
      ({ entry, index, events }) =>
        visibleEntry(entry, types(), errors(), x.acceptResult()) ||
        (types().includes("System events") && events.length && !errors()) ||
        hit()?.index === index ||
        (index === target() && x.selected()?.position != null && !!find()),
    ),
  );
  const failures = createMemo(() => visible().filter((r) => fails(r.entry)));
  const prompts = createMemo(() => visible().filter((r) => r.entry.role === "user"));
  const toolCounts = createMemo(
    () =>
      new Map(
        stats().samples
          .filter((s) => s.message != null && s.tools?.length)
          .map((s) => [s.message, s.tools!.filter((t) => t.state === "error").length]),
      ),
  );
  let jumpId = 0;
  function go(index: number, match?: Hit, action?: number) {
    x.setReader((old) => ({ ...old, target: index }));
    const id = ++jumpId;
    let retry = 0;
    const focus = () => {
      if (id !== jumpId || !scroll.isConnected) return;
      const parent = scroll.querySelector('[data-position="' + index + '"]');
      const el = action != null ? parent?.querySelector(':scope > [data-call="' + action + '"]') :
        match?.trail.length ? parent?.querySelector('[data-current="true"][data-child]') : parent;
      if (el) el.scrollIntoView({ block: "center" });
      else if (retry++ < 100) requestAnimationFrame(focus);
    };
    requestAnimationFrame(focus);
  }
  function terminal(origin: NonNullable<Action["terminal"]>) {
    const entry = session().history[origin.message];
    const root = entry && actions(entry)[origin.action];
    if (root?.result && x.acceptResult()?.(root.result) === false) {
      setProblem("The command is excluded by your tool result rules.");
      return;
    }
    setErrors(false);
    if (!types().includes("Tool calls")) x.save({ messageTypes: [...types(), "Tool calls"] });
    go(origin.message, undefined, origin.action);
  }
  function jump(list: Indexed[], reverse = false) {
    const next = reverse
      ? ([...list].reverse().find((item) => item.index < target()) ?? list.at(-1))
      : (list.find((item) => item.index > target()) ?? list[0]);
    if (next) {
      setCurrent(-1);
      go(next.index);
    }
  }
  function pickMatch(i: number, list = matches()) {
    if (!list.length) return;
    const next = (i + list.length) % list.length;
    const match = list[next]!;
    setCurrent(next);
    go(match.index, match);
  }
  let searchEpoch = 0;
  async function findHits(
    detail: SessionDetail,
    query: string,
    show: string[],
    failed: boolean,
    deep: boolean,
    expanded: Set<string>,
    epoch: number,
  ) {
    const hits: Hit[] = [];
    const positions = detail.handle
      ? await invoke<number[]>("find_messages", { handle: detail.handle, query, types: show, errors: failed, hiddenResults: x.hiddenResults() })
      : detail.history.flatMap((e, i) => (matchEntry(e, query, show, failed, x.acceptResult()) ? [i] : []));
    const found = new Set(positions);
    const seen = new Set<string>();
    async function visit(entry: Entry, index: number, trail: string[]) {
      for (const a of actions(entry)) {
        const id = a.subSessionId;
        if (epoch !== searchEpoch) return;
        if (!id || seen.has(id) || (a.result && x.acceptResult()?.(a.result) === false) || (!deep && !expanded.has(JSON.stringify([...trail, id])))) continue;
        seen.add(id);
        const child = await childTrace(x, detail.sessionId, id).catch(() => null);
        if (!child) continue;
        const path = [...trail, id];
        for (const [childIndex, item] of child.history.entries()) {
          if (matchEntry(item, query, show, failed, x.acceptResult())) hits.push({ index, trail: path, childIndex });
          await visit(item, index, path);
        }
      }
    }
    for (const [index, entry] of detail.history.entries()) {
      if (found.has(index)) hits.push({ index, trail: [] });
      if ((deep || show.includes("Subagents")) && actions(entry).some((a) => a.subSessionId))
        await visit(entry, index, []);
    }
    return hits;
  }
  createEffect(
    () => ({
      detail: session(),
      query: find().trim(),
      deep: hidden(),
      types: types(),
      failed: errors(),
      results: x.hiddenResults(),
      children: x.childChanges(),
      expanded: expanded(),
    }),
    (state, before) => {
      const epoch = ++searchEpoch;
      search.invalidate();
      if (!state.query) {
        setMatches([]);
        setCurrent(-1);
        return;
      }
      const changed =
        !before ||
        before.query !== state.query ||
        state.deep !== before.deep ||
        state.types !== before.types ||
        state.failed !== before.failed || state.results !== before.results;
      const timer = setTimeout(
        () =>
          void search.run(
            () =>
              findHits(
                state.detail,
                state.query,
                state.deep ? kinds : state.types,
                !state.deep && state.failed,
                state.deep,
                state.expanded,
                epoch,
              ),
            (list) => {
              setMatches(list);
              setProblem("");
              if (!list.length) {
                setCurrent(-1);
                return;
              }
              if (changed || current() < 0 || current() >= list.length) {
                const want = before ? 0 : list.findIndex((h) => h.index === target());
                pickMatch(Math.max(0, want), list);
              }
            },
            setProblem,
          ),
        100,
      );
      return () => clearTimeout(timer);
    },
  );
  // Highlight visible text ranges without rewriting Markdown nodes or the user's text selection.
  createEffect(
    () => [find(), current(), visible()],
    () => {
      if (typeof Highlight === "undefined" || !CSS.highlights) return;
      const paint = () => {
        const terms = find().replaceAll('"', "").toLowerCase().split(/\s+/).filter(Boolean);
        const ranges: Range[] = [];
        if (terms.length) {
          const walker = document.createTreeWalker(scroll, NodeFilter.SHOW_TEXT);
          let node = walker.nextNode();
          while (node) {
            const body = node.textContent?.toLowerCase() ?? "";
            for (const word of terms)
              for (let i = body.indexOf(word); i >= 0; i = body.indexOf(word, i + word.length)) {
                if (i + word.length > (node.textContent?.length ?? 0)) continue;
                const range = new Range();
                range.setStart(node, i);
                range.setEnd(node, i + word.length);
                ranges.push(range);
              }
            node = walker.nextNode();
          }
        }
        CSS.highlights.set("session-search", new Highlight(...ranges));
      };
      const observer = new MutationObserver(paint);
      observer.observe(scroll, { childList: true, subtree: true });
      paint();
      return () => {
        observer.disconnect();
        CSS.highlights.delete("session-search");
      };
    },
  );
  function latest() {
    scroll.scrollTop = scroll.scrollHeight;
    following = true;
    setUnread(0);
  }
  onSettled(() => {
    if (x.reader().scroll)
      requestAnimationFrame(() => {
        scroll.scrollTop = x.reader().scroll;
      });
    else if (target() >= 0) go(target());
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
      {count(items.length)} {name}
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
      .map((s, index) => {
        subtotal += s.tokens?.total ?? 0;
        const cumulative = subtotal;
        if (s.compactions || s.contextResets) subtotal = 0;
        return { s, cumulative, index };
      });
  });
  const table = tableOrder("Event", true);
  const columns: Columns<ReturnType<typeof events>[number]> = {
    Event: (e) => e.index, Time: (e) => e.s.at, Credits: (e) => e.s.credits, Tokens: (e) => e.s.tokens?.total,
    "Since compaction": (e) => e.cumulative, Context: (e) => e.s.context, Permission: (e) => e.s.permission,
    Failures: (e) => toolCounts().get(e.s.message) ?? 0,
  };
  const markers = createMemo(() => {
    const bins = new Map<
      number,
      { top: number; label: string; index: number; color: string; match: number }
    >();
    const hits = new Map(matches().map((hit, i) => [hit.index, i]));
    for (const { entry, index } of visible()) {
      const match = hits.get(index) ?? -1;
      const label =
        match >= 0
          ? "Match"
          : fails(entry)
            ? "Failure"
            : entry.role === "user"
              ? "Prompt"
              : actions(entry).some((a) => a.subSessionId)
                ? "Subagent"
                : "";
      if (!label) continue;
      const top = (98 * index) / Math.max(1, entries().length - 1),
        key = Math.round(top * 2);
      if (bins.has(key) && label === "Prompt") continue;
      const color =
        label === "Match"
          ? "#fbbf24"
          : label === "Failure"
            ? "#f87171"
            : label === "Prompt"
              ? "#818cf8"
              : "#34d399";
      bins.set(key, { top, label: label + " · message " + count(index + 1), index, color, match });
    }
    return [...bins.values()];
  });
  const modes = () =>
    [facts()?.permission, ...events().map((e) => e.s.permission)]
      .filter((m): m is string => !!m && m !== "Unknown")
      .filter((m, i, list) => m !== list[i - 1]);
  return (
    <Reader value={{ raw, all, target, types, errors, hit, query: find, reveal, updates, terminal }}>
      <div class="sessionBody">
        <div class={"sessionHeader" + (x.prefs().compactHeader ? " compact" : "")}>
          <div class="between">
            <button class="link line" onClick={x.back}>
              <ChevronLeft size={15} /> Back to {labels[x.selected()?.origin ?? "session"]}
            </button>
            <div class="line">
              <button class="link" onClick={() => x.save({ compactHeader: !x.prefs().compactHeader })}>
                {x.prefs().compactHeader ? "Show details" : "Collapse details"}
              </button>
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
          <Show when={!x.prefs().compactHeader && scoped() && x.filters().period !== "all"}>
            <small class="muted">
              In range · {x.hasTokens() ? count(scoped()?.tokens) + " tokens · " : ""}{count(scoped()?.credits)} credits. Full session
              below.
            </small>
          </Show>
          <div class="pills metaValues">
            <span>
              <small>Format</small>
              <SourceIcon source={session().source} />
              {SOURCE_DISPLAY_NAMES[session().source]}
              {session().source === "unified"
                ? " v3"
                : session().cliVersion
                  ? " v" + session().cliVersion
                  : ""}
            </span>
            <span>
              <small>Agent</small>
              {facts()?.agent || "Not recorded"}
            </span>
            <span>
              <small>Model</small>
              {session().model || "Not recorded"}
            </span>
            <button onClick={() => toggleTimeline(!timeline())}>
              <small>Permission mode</small>
              {modes().join(" → ") || "Not recorded"}
            </button>
            <Show when={!x.prefs().compactHeader}>
              <span>
                <small>Agent profile</small>
                {facts()?.profile || "Not recorded"}
              </span>
              <span>
                <small>Interaction</small>
                {facts()?.interaction || "Not recorded"}
              </span>
              <span>
                <small>Project</small>
                {scoped()?.project ?? "Outside scope"}
              </span>
              <span class="pathText">
                <small>Workspace</small>
                {session().workspacePath || "Not recorded"}
                <CopyText text={session().workspacePath} label="Copy workspace path" />
              </span>
              <span>
                <small>Started</small>
                {facts()?.created ? new Date(facts()!.created).toLocaleString() : "Not recorded"}
              </span>
              <span>
                <small>Executions</small>
                {count(stats().turns)}
              </span>
              <span>
                <small>Failed tools</small>
                {count(stats().failures)}
              </span>
            </Show>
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
            {count(stats().credits)} recorded credits
            <Show when={tokens()}><span>
              {count(stats().tokens)} tokens · {count(stats().input)} in · {count(stats().output)} out
            </span></Show>
            <button class="link" onClick={() => toggleTimeline(!timeline())}>
              {timeline() ? "Hide timeline" : "Timeline"}
            </button>
          </div>
          <Show when={timeline()}>
            <div class="tableWrap" style={{ "max-height": "185px" }}>
              <table>
                <table.Headers text={["Permission", "Event"]} names={Object.keys(columns).filter((name) =>
                  tokens() || !["Tokens", "Since compaction"].includes(name))} />
                <tbody>
                  <For each={table.sort(events(), columns)}>
                    {({ s: sample, cumulative, index }) => (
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
                                : "Event " + count(index + 1)}
                          </button>
                        </td>
                        <td>{sample.at ? new Date(sample.at).toLocaleTimeString() : "—"}</td>
                        <td>{count(sample.credits)}</td>
                        <Show when={tokens()}>
                          <td>{count(sample.tokens?.total)}</td>
                          <td>{stats().tokens == null ? "—" : count(cumulative)}</td>
                        </Show>
                        <td>{sample.context != null ? count(sample.context) + "%" : "—"}</td>
                        <td>{sample.permission ?? "—"}</td>
                        <td>{count(toolCounts().get(sample.message) ?? 0)}</td>
                      </tr>
                    )}
                  </For>
                </tbody>
              </table>
            </div>
          </Show>
          <div class="pills messageTypes" role="group" aria-label="Show message types">
            <strong>Show</strong>
            {kinds.map((kind) => (
              <label class="line">
                <input
                  type="checkbox"
                  checked={types().includes(kind)}
                  onChange={(e) =>
                    x.save({
                      messageTypes: e.currentTarget.checked
                        ? [...types(), kind]
                        : types().filter((k) => k !== kind),
                    })
                  }
                />
                {kind}
              </label>
            ))}
            <label class="line warning">
              <input
                type="checkbox"
                checked={errors()}
                onChange={(e) => setErrors(e.currentTarget.checked)}
              />
              Errors only
            </label>
          </div>
          <div class="pills quickPresets">
            {Object.keys(presets).map((name) => (
              <button class="pill" onClick={() => preset(name)}>
                {name}
              </button>
            ))}
            <button class="link" onClick={() => preset("Reset")}>
              Reset
            </button>
          </div>
        </div>
        <div class="pills muted findRow">
          <input
            type="search"
            class={ui.input}
            aria-label="Find in session"
            placeholder="Find in conversation"
            value={find()}
            onInput={(e) => setFind(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") pickMatch(current() + (e.shiftKey ? -1 : 1));
              if (e.key === "Escape") {
                setFind("");
                e.currentTarget.blur();
              }
            }}
          />
          <Show when={find()}>
            <span role="status">
              {count(current() + 1)} of {count(matches().length)}
            </span>
            <button class="icon" aria-label="Previous match" onClick={() => pickMatch(current() - 1)}>
              <ChevronLeft size={14} />
            </button>
            <button class="icon" aria-label="Next match" onClick={() => pickMatch(current() + 1)}>
              <ChevronRight size={14} />
            </button>
            <label class="line">
              <input
                type="checkbox"
                checked={hidden()}
                onChange={(e) => setHidden(e.currentTarget.checked)}
              />
              Include hidden and nested
            </label>
          </Show>
          {jumpControls("prompt", prompts())}
          {jumpControls("error", failures())}
          <button
            class="control"
            onClick={() => {
              setAll(!all());
              x.setReader((old) => ({ ...old, expanded: new Set() }));
            }}
          >
            {all() ? "Collapse tools" : "Expand tools"}
          </button>
          <button class="control" onClick={() => {
            x.setReader((old) => ({ ...old, expandMessages: !old.expandMessages, messageOverrides: new Map() }));
          }}>
            {x.reader().expandMessages ? "Collapse messages" : "Expand messages"}
          </button>
          <button class="control" aria-pressed={showMarkers() ? "true" : "false"}
            onClick={() => setShowMarkers(!showMarkers())}>
            {showMarkers() ? "Hide markers" : "Show markers"}
          </button>
          <Show when={problem()}>
            <span class="bad">{problem()}</span>
          </Show>
        </div>
        <div class="readerArea">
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
            <ScrollIndicator />
            <div class={s.transcript}>
              <Show when={!visible().length}>
                <p class="muted">
                  No blocks match the selected message types.{" "}
                  <button class="link" onClick={() => preset("Reset")}>
                    Reset
                  </button>
                </p>
              </Show>
              <MessageList session={session()} entries={visible()} />
            </div>
          </div>
          <Show when={showMarkers()}>
          <aside class="miniMap" aria-label="Transcript overview">
            <For each={markers()}>
              {(m) => (
                <button
                  title={m.label}
                  aria-label={m.label}
                  style={{ top: m.top + "%", background: m.color }}
                  onClick={() => (m.match >= 0 ? pickMatch(m.match) : go(m.index))}
                />
              )}
            </For>
          </aside>
          </Show>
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

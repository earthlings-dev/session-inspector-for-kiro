import { createMemo, createSignal, For, Show } from "solid-js";
import { ChevronRight, FolderOpen, RefreshCw, Workflow } from "@lucide/solid";
import type { WorkflowNode, WorkflowRun, Workspace } from "../App";
import { ALL_SOURCES, SOURCE_LABELS, type Source } from "../lib/source";
import { SourceIcon } from "./SourceIcon";
import { WorkflowStatusIcon } from "./WorkflowStatusIcon";
import { useApplication } from "../lib/application";
import * as s from "../styles/sidebar.css.ts";
import * as ui from "../styles/base.css.ts";
import { formatCount, formatDuration } from "../lib/format";
import { isCompleted, leafNodes, nodeDuration, runSessionIds, statusLabel } from "../lib/workflow";

interface Props {
  workspaces: Workspace[];
  selectedSession: { workspaceId: string; sessionId: string } | null;
  selectedWorkspaceId: string | null;
  onSelect: (workspaceId: string, sessionId: string) => void;
  onSelectWorkspace: (workspaceId: string) => void;
  onRefresh?: () => void;
  refreshing?: boolean;
}

type SourceFilter = "all" | Source;

/** A session as shown in the sidebar, tagged with the specific per-source
 * workspace id needed to load it (a single real-world workspace can have
 * sessions from more than one source — IDE, legacy CLI, Unified — each
 * with its own backing workspace id). */
interface SidebarSession {
  id: string;
  title: string;
  date: number;
  source: Source;
  workspaceId: string;
}

/** One real-world workspace (grouped by path), merged across every source
 * that has sessions in it. */
interface MergedWorkspace {
  key: string;
  latest: number;
  path: string;
  name: string;
  /** Every underlying per-source workspace id folded into this group —
   * used to resolve "is this group the selected one" and as a stand-in id
   * when the dashboard is opened for the whole group. */
  ids: string[];
  sessions: SidebarSession[];
  /** Workflow runs in this workspace, each tagged with the (Unified)
   * workspace id its step sessions load through. */
  workflows: { run: WorkflowRun; workspaceId: string }[];
}

/** Group raw (per-source) workspaces into one entry per real-world path, so
 * a project visited via more than one source shows as a single workspace
 * with each session tagged by its own source instead of as separate
 * per-source workspace entries. Sorted by most recently active first. */
function mergeWorkspaces(workspaces: Workspace[]): MergedWorkspace[] {
  const byPath = new Map<string, MergedWorkspace>();
  for (const ws of workspaces) {
    const key = ws.path || ws.name;
    let merged = byPath.get(key);
    if (!merged) {
      merged = { key, latest: 0, path: ws.path, name: ws.name, ids: [], sessions: [], workflows: [] };
      byPath.set(key, merged);
    }
    merged.ids.push(ws.id);
    for (const s of ws.sessions) {
      merged.latest = Math.max(merged.latest, s.date);
      merged.sessions.push({ ...s, workspaceId: ws.id });
    }
    for (const run of ws.workflows ?? []) {
      merged.latest = Math.max(merged.latest, run.lastActivityAt);
      merged.workflows.push({ run, workspaceId: ws.id });
    }
  }
  return Array.from(byPath.values()).sort((a, b) => b.latest - a.latest);
}

type WorkspaceRow =
  | { kind: "session"; date: number; session: SidebarSession; launchedWorkflow: boolean }
  | { kind: "workflow"; date: number; run: WorkflowRun; workspaceId: string };

/** A workspace's sidebar rows, newest first: its workflow runs, plus every
 * session that isn't a step of one of those runs (steps are listed inside
 * their run instead). */
function workspaceRows(ws: MergedWorkspace): WorkspaceRow[] {
  const stepIds = new Set<string>();
  const parentIds = new Set<string>();
  for (const { run } of ws.workflows) {
    for (const id of runSessionIds(run)) stepIds.add(id);
    if (run.parentSessionId) parentIds.add(run.parentSessionId);
  }
  const rows: WorkspaceRow[] = [
    ...ws.workflows.map(({ run, workspaceId }) => ({
      kind: "workflow" as const,
      date: run.lastActivityAt,
      run,
      workspaceId,
    })),
    ...ws.sessions
      .filter((s) => !stepIds.has(s.id))
      .map((s) => ({
        kind: "session" as const,
        date: s.date,
        session: s,
        launchedWorkflow: parentIds.has(s.id),
      })),
  ];
  return rows.sort((a, b) => b.date - a.date);
}

interface WorkflowProps {
  workspaceId: string;
  selected: string | undefined;
  onSelect: Props["onSelect"];
}

function Steps(props: WorkflowProps & { nodes: WorkflowNode[] }) {
  return (
    <div class={s.tree}>
      <For each={props.nodes}>
        {(node) => {
          const duration = nodeDuration(node);
          const detail = [node.modelId, node.agentName].filter(Boolean).join(" · ");
          return (
            <>
              <button
                disabled={!node.sessionId}
                title={statusLabel(node.status) || "Workflow step"}
                class={node.sessionId && node.sessionId === props.selected ? s.selected.unified : s.item}
                onClick={() => {
                  if (node.sessionId) props.onSelect(props.workspaceId, node.sessionId);
                }}
              >
                <WorkflowStatusIcon status={node.status} />
                <span class={s.label}>
                  {node.nodeId || "step"} {node.type !== "step" && <small>{node.type}</small>}
                  {detail && <span class={s.step}>{detail}</span>}
                </span>
                {duration !== null && <span class={s.number}>{formatDuration(duration)}</span>}
              </button>
              {node.children.length > 0 && (
                <Steps
                  nodes={node.children}
                  workspaceId={props.workspaceId}
                  selected={props.selected}
                  onSelect={props.onSelect}
                />
              )}
            </>
          );
        }}
      </For>
    </div>
  );
}

function WorkflowRow(
  props: WorkflowProps & { run: WorkflowRun; open: boolean | undefined; toggle: (open: boolean) => void },
) {
  const leaves = leafNodes(props.run.steps);
  const completed = leaves.filter((leaf) => isCompleted(leaf.status)).length;
  const ids = runSessionIds(props.run);
  const expanded = () => props.open ?? (!!props.selected && ids.has(props.selected));
  return (
    <>
      <button
        class={s.item}
        aria-expanded={expanded() ? "true" : "false"}
        onClick={() => props.toggle(!expanded())}
        title={`Workflow run · ${statusLabel(props.run.status)} · ${completed}/${leaves.length} steps completed`}
      >
        <ChevronRight size={12} class={s.disclosure({ open: expanded() })} />
        <Workflow size={12} class={ui.sourceText.unified} />
        <span class={s.label}>{props.run.name}</span>
        <span class={s.number}>
          {completed}/{leaves.length}
        </span>
        <WorkflowStatusIcon status={props.run.status} />
      </button>
      <Show when={expanded()}>
        <Steps
          nodes={props.run.steps}
          workspaceId={props.workspaceId}
          selected={props.selected}
          onSelect={props.onSelect}
        />
      </Show>
    </>
  );
}

export function Sidebar(props: Props) {
  const { settings } = useApplication();
  const [expanded, setExpanded] = createSignal(new Set<string>());
  const [filter, setFilter] = createSignal<SourceFilter>("all");
  const [runs, setRuns] = createSignal(new Map<string, boolean>());
  const counts = createMemo(() => {
    const totals = { ide: 0, cli: 0, unified: 0 };
    for (const group of props.workspaces) totals[group.source] += group.sessionCount;
    return totals;
  });
  const groups = createMemo(() =>
    mergeWorkspaces(
      settings.showNonUnified()
        ? props.workspaces
        : props.workspaces.filter((group) => group.source === "unified"),
    ),
  );
  const visible = createMemo(() => {
    const source = filter();
    if (!settings.showNonUnified() || source === "all") return groups();
    return groups()
      .map((group) => ({
        ...group,
        sessions: group.sessions.filter((session) => session.source === source),
        workflows: source === "unified" ? group.workflows : [],
      }))
      .filter((group) => group.sessions.length || group.workflows.length);
  });
  function toggle(key: string) {
    setExpanded((previous) => {
      const next = new Set(previous);
      if (!next.delete(key)) next.add(key);
      return next;
    });
  }

  return (
    <aside class={s.sidebar}>
      <header class={s.header}>
        <div class={ui.sectionHeader}>
          <h1 class={s.title}>Sessions Inspector</h1>
          <button
            class={ui.action({ intent: "subtle" })}
            title="Refresh sessions"
            aria-label="Refresh sessions"
            disabled={props.refreshing}
            onClick={() => props.onRefresh?.()}
          >
            <RefreshCw size={13} class={props.refreshing ? ui.spinner : ""} />
          </button>
        </div>
        <p class={s.counts}>
          {formatCount(visible().length, "workspace")} ·{" "}
          {formatCount(
            visible().reduce((sum, group) => sum + group.sessions.length, 0),
            "session",
          )}
        </p>
        <Show when={settings.showNonUnified()}>
          <div class={s.counts}>
            {ALL_SOURCES.map((source) => (
              <span>
                <SourceIcon source={source} size={10} /> {SOURCE_LABELS[source]} {counts()[source]}
              </span>
            ))}
          </div>
        </Show>
      </header>
      <Show when={settings.showNonUnified()}>
        <div class={s.filters}>
          {(["all", ...ALL_SOURCES] as const).map((source) => (
            <button class={ui.option({ active: source === filter() })} onClick={() => setFilter(source)}>
              {source === "all" ? (
                "All"
              ) : (
                <>
                  <SourceIcon source={source} size={10} />
                  {SOURCE_LABELS[source]}
                </>
              )}
            </button>
          ))}
        </div>
      </Show>
      <div class={s.list}>
        <For
          each={visible()}
          fallback={
            <div class={ui.empty}>
              {props.refreshing ? "Loading sessions…" : "No workspaces for this filter."}
            </div>
          }
        >
          {(group) => {
            const isOpen = createMemo(() => expanded().has(group.key));
            const sources = ALL_SOURCES.filter((source) =>
              group.sessions.some((item) => item.source === source),
            );
            const rows = createMemo(() => (isOpen() ? workspaceRows(group) : []));
            return (
              <>
                <div class={s.project({ selected: group.ids.includes(props.selectedWorkspaceId ?? "") })}>
                  <button
                    aria-label="Toggle sessions"
                    aria-expanded={isOpen() ? "true" : "false"}
                    onClick={() => toggle(group.key)}
                  >
                    <ChevronRight size={14} class={s.disclosure({ open: isOpen() })} />
                  </button>
                  <button
                    class={s.projectLink}
                    title="Show workspace dashboard"
                    onClick={() => {
                      const id = group.ids[0];
                      if (id) props.onSelectWorkspace(id);
                    }}
                  >
                    <FolderOpen size={14} />
                    <span class={s.label}>{group.name}</span>
                    {settings.showNonUnified() && (
                      <span class={s.sources}>
                        {sources.map((source) => (
                          <SourceIcon source={source} size={10} />
                        ))}
                      </span>
                    )}
                    <span class={s.number}>{group.sessions.length}</span>
                  </button>
                </div>
                <Show when={isOpen()}>
                  <div class={s.tree}>
                    <For each={rows()}>
                      {(entry) => {
                        if (entry.kind === "workflow")
                          return (
                            <WorkflowRow
                              run={entry.run}
                              workspaceId={entry.workspaceId}
                              selected={props.selectedSession?.sessionId}
                              open={runs().get(entry.run.id)}
                              toggle={(open) =>
                                setRuns((previous) => new Map(previous).set(entry.run.id, open))
                              }
                              onSelect={props.onSelect}
                            />
                          );
                        const { session } = entry;
                        return (
                          <button
                            class={
                              props.selectedSession?.sessionId === session.id &&
                              props.selectedSession.workspaceId === session.workspaceId
                                ? s.selected[session.source]
                                : s.item
                            }
                            title={SOURCE_LABELS[session.source] + " session"}
                            onClick={() => props.onSelect(session.workspaceId, session.id)}
                          >
                            <SourceIcon source={session.source} size={12} />
                            <span class={s.label}>{session.title || "Untitled session"}</span>
                            {entry.launchedWorkflow && (
                              <span title="Launched a workflow run">
                                <Workflow size={11} class={ui.sourceText.unified} />
                              </span>
                            )}
                          </button>
                        );
                      }}
                    </For>
                  </div>
                </Show>
              </>
            );
          }}
        </For>
      </div>
    </aside>
  );
}

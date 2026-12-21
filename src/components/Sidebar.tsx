/** Navigation uses the filtered project list. Expanding a folder never changes the selection, and each session opens through its original workspace. */
import { createMemo, createSignal, For, Show } from "solid-js";
import { ChevronDown, ChevronRight, Folder, Workflow, MoreHorizontal, ArrowDown, ArrowUp, Pin } from "@lucide/solid";
import type { WorkflowNode, WorkflowRun } from "../App";
import { ScrollIndicator } from "./ScrollIndicator";
import { CopyText } from "./Markdown";
import { WorkflowStatusIcon } from "./WorkflowStatusIcon";
import { SourceIcon } from "./SourceIcon";
import { useInspector } from "../lib/inspector";
import { count, type Project, type Order, type Row, type Sort } from "../lib/scope";
import * as s from "../styles/sidebar.css.ts";
import * as ui from "../styles/base.css.ts";
import { formatDuration } from "../lib/format";
import { isCompleted, leafNodes, nodeDuration, runSessionIds, statusLabel } from "../lib/workflow";

interface WorkflowProps {
  workspaceId: string;
  selected: string | undefined;
  onSelect: (workspaceId: string, sessionId: string) => void;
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
        title={`Workflow run · ${statusLabel(props.run.status)} · ${count(completed)}/${count(leaves.length)} steps completed`}
      >
        <ChevronRight size={12} class={s.disclosure({ open: expanded() })} />
        <Workflow size={12} class={ui.sourceText.unified} />
        <span class={s.label}>{props.run.name}</span>
        <span class={s.number}>
          {count(completed)}/{count(leaves.length)}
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

const sortNames: Record<Sort, string> = {
  date: "Activity",
  created: "Created",
  name: "Name",
  sessions: "Sessions",
  credits: "Credits",
  tokens: "Tokens",
  duration: "Duration",
  messages: "Messages",
  failures: "Failures",
};
function sortValue(row: Project | Row, key: Sort) {
  const stats = "stats" in row ? row.stats : row;
  switch (key) {
    case "date":
    case "created":
      return Number.isFinite(stats[key]) && stats[key]
        ? new Date(stats[key]).toLocaleDateString(undefined, { month: "short", day: "numeric" })
        : "—";
    case "duration":
      return stats.duration == null ? "—" : formatDuration(stats.duration);
    case "sessions":
    case "name":
      return "stats" in row
        ? count(row.stats.sessions) + (row.stats.sessions === 1 ? " session" : " sessions")
        : count(stats.messages) + " msgs";
    case "credits":
      return count(stats.credits) + " cr";
    case "tokens":
      return count(stats.tokens) + " tok";
    case "messages":
      return count(stats.messages) + " msgs";
    case "failures":
      return count(stats.failures) + " failed";
  }
}
export function SortControl(props: { which: "projects" | "sessions" }) {
  const x = useInspector();
  const order = () => x.prefs()[props.which];
  const update = (next: Order) => x.save({ [props.which]: next });
  return (
    <div class="line sort">
      <select
        aria-label={"Sort " + props.which}
        value={order().by}
        onChange={(e) => update({ ...order(), by: e.currentTarget.value as Sort })}
      >
        {Object.entries(sortNames)
          .filter(([key]) => (props.which === "projects" || key !== "sessions") &&
            (key !== "tokens" || x.hasTokens() || order().by === key))
          .map(([key, label]) => (
            <option value={key}>{label}</option>
          ))}
      </select>
      <button
        class="icon"
        aria-label={"Reverse " + props.which + " sort"}
        onClick={() => update({ ...order(), asc: !order().asc })}
      >
        {order().asc ? <ArrowUp size={14} /> : <ArrowDown size={14} />}
      </button>
    </div>
  );
}
function ProjectRow(props: { item: Project; choose: (e: MouseEvent, checkbox: boolean) => void }) {
  const x = useInspector(),
    p = () => props.item;
  let menu!: HTMLDivElement;
  function showMenu(left: number, top: number) {
    if (!menu.isConnected) return;
    if (!menu.matches(":popover-open")) menu.showPopover();
    menu.style.left = Math.max(6, Math.min(left, window.innerWidth - menu.offsetWidth - 8)) + "px";
    menu.style.top = Math.max(6, Math.min(top, window.innerHeight - menu.offsetHeight - 8)) + "px";
  }
  const [limit, setLimit] = createSignal(100);
  const open = () => x.expanded().has(p().key);
  const selection = createMemo(() => p().paths.filter((path) => x.filters().paths.includes(path)));
  const checked = () => selection().length === p().paths.length,
    partial = () => selection().length > 0 && !checked();
  const pinned = () => p().paths.some((path) => x.prefs().pins.includes(path));
  const alias = () => x.groups().find((g) => g.paths.some((path) => p().paths.includes(path)));
  const toggle = () => {
    const copy = new Set(x.expanded());
    if (!copy.delete(p().key)) copy.add(p().key);
    x.setExpanded(copy);
  };
  const children = createMemo(() => {
    const steps = new Set(p().workflows.flatMap(({ run }) => [...runSessionIds(run)]));
    return p().rows.filter((row) => !steps.has(row.id));
  });
  return (
    <div>
      <div class={"projectRow" + (checked() || partial() ? " checked" : "")}
        onPointerUp={(e) => {
          // On Linux the contextmenu event can precede the release that dismisses a popover.
          if (e.button === 2) requestAnimationFrame(() => showMenu(e.clientX, e.clientY));
        }}
        onContextMenu={(e) => {
          e.preventDefault();
          if (!(e.buttons & 2)) showMenu(e.clientX, e.clientY);
        }}>
        <button
          class="icon"
          aria-expanded={open() ? "true" : "false"}
          aria-label={(open() ? "Collapse " : "Expand ") + p().name}
          onClick={toggle}
        >
          {open() ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
        </button>
        <input
          aria-label={"Select " + p().name}
          type="checkbox"
          prop:indeterminate={partial()}
          aria-checked={partial() ? "mixed" : checked() ? "true" : "false"}
          checked={checked()}
          onClick={(e) => props.choose(e, true)}
        />
        <button class="line projectLink" title={p().paths.join("\n")} onClick={(e) => props.choose(e, false)}>
          {pinned() ? <Pin size={14} /> : <Folder size={15} />}
          <strong>{p().name}</strong>
          <small class="projectPath">
            {p().paths.length === 1
              ? p().paths[0]
              : count(p().paths.length) +
                " directories" +
                (selection().length ? " · " + count(selection().length) + " selected" : "")}
          </small>
          <span class="figure">{sortValue(p(), x.prefs().projects.by)}</span>
        </button>
        <Show when={p().paths.length === 1}>
          <span class="pathCopy">
            <CopyText text={p().paths[0]!} label="Copy path" />
          </span>
        </Show>
        <button class="icon" aria-label={"Organize " + p().name} aria-haspopup="true" onClick={(e) => {
          const bounds = e.currentTarget.getBoundingClientRect();
          showMenu(bounds.left, bounds.bottom);
        }}>
          <MoreHorizontal size={14} />
        </button>
      </div>
        <div ref={(el) => { menu = el; }} popover="auto" class="projectMenu settingsMenu"
          onClick={() => menu.hidePopover()}>
          <strong>{p().name}</strong>
          <button onClick={() => x.organize(null, [...new Set([...x.filters().paths, ...p().paths])])}>
            {x.filters().paths.length ? "Merge with selection…" : "Merge with…"}
          </button>
          <button onClick={() => x.organize(alias() ?? { name: p().name, paths: p().paths })}>
            Rename…
          </button>
          <button
            onClick={() => {
              x.save({
                pins: pinned()
                  ? x.prefs().pins.filter((path) => !p().paths.includes(path))
                  : [...x.prefs().pins, ...p().paths],
              });
            }}
          >
            {pinned() ? "Unpin" : "Pin to top"}
          </button>
          <button
            onClick={() => {
              x.navigate("projects");
              x.setManagement((v) => ({ ...v, term: p().name, scoped: selection().length > 0 }));
            }}
          >
            Manage project
          </button>
          <button
            onClick={() =>
              x.filter({
                rules: [
                  ...x.filters().rules,
                  ...p().paths.map((value) => ({
                    value,
                    enabled: true,
                    operator: "exact" as const,
                    action: "exclude" as const,
                  })),
                ],
              })
            }
          >
            Exclude project
          </button>
        </div>
      <Show when={open()}>
        <div class={s.tree}>
          <Show when={p().paths.length > 1}>
            <For each={p().paths}>
              {(path) => (
                <div class="line pathText">
                  <label class="line muted">
                    <input
                      type="checkbox"
                      checked={x.filters().paths.includes(path)}
                      onChange={(e) =>
                        x.selectPaths(
                          e.currentTarget.checked
                            ? [...x.filters().paths, path]
                            : x.filters().paths.filter((v) => v !== path),
                        )
                      }
                    />
                    {path}
                  </label>
                  <CopyText text={path} label="Copy path" />
                </div>
              )}
            </For>
          </Show>
          <For each={p().workflows}>
            {(entry) => (
              <WorkflowRow
                run={entry.run}
                workspaceId={entry.workspaceId}
                selected={x.selected()?.sessionId}
                onSelect={x.open}
                open={x.expandedRuns().get(entry.run.id)}
                toggle={(value) => x.setExpandedRuns((old) => new Map(old).set(entry.run.id, value))}
              />
            )}
          </For>
          <For each={children().slice(0, limit())}>
            {(row) => (
              <button
                class={x.selectionKey() === row.key ? s.selected[row.source] : s.item}
                disabled={row.archived}
                title={row.title + " · " + row.path}
                onClick={() => x.open(row.workspaceId, row.id)}
              >
                <SourceIcon source={row.source} size={10} />
                <span class={s.label}>{row.title}</span>
                {p().workflows.some(({ run }) => run.parentSessionId === row.id) && <Workflow size={12} />}
                <span class="figure">
                  {row.archived ? "Archived" : sortValue(row, x.prefs().sessions.by)}
                </span>
              </button>
            )}
          </For>
          <Show when={children().length > limit()}>
            <button class="link" onClick={() => setLimit((n) => n + 100)}>
              Show more
            </button>
          </Show>
        </div>
      </Show>
    </div>
  );
}
export function Sidebar() {
  const x = useInspector();
  const [limit, setLimit] = createSignal(150);
  let anchor: string | undefined;
  const [frozen, freeze] = createSignal<Map<string, number> | null>(null);
  const filtered = createMemo(() =>
    x
      .scope()
      .projects.filter((p) =>
        [p.name, ...p.paths].some((v) => v.toLowerCase().includes(x.projectQuery().trim().toLowerCase())),
      ),
  );
  const visible = createMemo(() => {
    const order = frozen();
    return order
      ? [...filtered()].sort((a, b) => (order.get(a.key) ?? Infinity) - (order.get(b.key) ?? Infinity))
      : filtered();
  });
  function choose(event: MouseEvent, p: Project, checkbox: boolean) {
    const selected = x.filters().paths;
    if (event.shiftKey && anchor) {
      const start = visible().findIndex((item) => item.key === anchor),
        end = visible().findIndex((item) => item.key === p.key);
      if (start >= 0) {
        x.selectPaths([
          ...selected,
          ...visible()
            .slice(Math.min(start, end), Math.max(start, end) + 1)
            .flatMap((item) => item.paths),
        ]);
        return;
      }
    }
    anchor = p.key;
    if (checkbox || event.ctrlKey || event.metaKey)
      x.selectPaths(
        p.paths.every((path) => selected.includes(path))
          ? selected.filter((path) => !p.paths.includes(path))
          : [...selected, ...p.paths],
      );
    else x.showProject(p.paths);
  }
  function resize(value: number) {
    x.save({ width: Math.min(Math.max(248, value), Math.min(window.innerWidth - 560, 560)) });
  }
  return (
    <aside class="sidebar" style={{ width: x.prefs().width + "px" }}>
      <header class="stack">
        <div class="between">
          <h3>Projects</h3>
          <SortControl which="projects" />
        </div>
        <input
          class={ui.input}
          type="search"
          placeholder="Find a project"
          aria-label="Find a project"
          value={x.projectQuery()}
          onInput={(e) => x.setProjectQuery(e.currentTarget.value)}
        />
        <div class="between muted">
          <button
            class="link"
            disabled={!visible().length}
            onClick={() => x.selectPaths(visible().flatMap((p) => p.paths))}
          >
            Select {count(visible().length)} matching
          </button>
          <Show when={x.filters().paths.length}>
            <button class="quiet" onClick={() => x.selectPaths([])}>
              Clear selection
            </button>
          </Show>
        </div>
        <div class="between muted">
          <span>
            {x.filters().paths.length
              ? count(x.scope().selected.length) + " selected"
              : count(x.scope().projects.length) + (x.scope().projects.length === 1 ? " project" : " projects")}{" "}
            · {count(x.scope().rows.length)} {x.scope().rows.length === 1 ? "session" : "sessions"}
          </span>
          <button class="control" onClick={() => x.navigate("projects")}>
            Manage
          </button>
        </div>
        <Show when={x.filters().paths.length > 1}>
          <button class="control" onClick={() => x.organize(null, x.filters().paths)}>Merge selected projects…</button>
        </Show>
        <div class="between muted">
          Session order
          <SortControl which="sessions" />
        </div>
      </header>
      <div
        class={s.list + " projectList " + x.prefs().density}
        onScroll={(event) => {
          const list = event.currentTarget;
          if (limit() < visible().length && list.scrollHeight - list.scrollTop - list.clientHeight < 500)
            setLimit((n) => n + 150);
        }}
        onPointerEnter={() => freeze(new Map(visible().map((p, i) => [p.key, i])))}
        onPointerLeave={() => freeze(null)}
      >
        <ScrollIndicator />
        <For
          each={visible().slice(0, limit())}
          keyed={(p) => p.key}
          fallback={<div class={ui.empty}>{x.pending() ? "Loading sessions…" : "No projects match."}</div>}
        >
          {(p) => <ProjectRow item={p()} choose={(e, box) => choose(e, p(), box)} />}
        </For>
        <Show when={limit() < visible().length}>
          <button class="link" onClick={() => setLimit((n) => n + 150)}>
            Show more projects
          </button>
        </Show>
      </div>
      <div
        role="separator"
        aria-label="Resize sidebar"
        aria-orientation="vertical"
        tabindex={0}
        class="divider"
        onPointerDown={(e) => e.currentTarget.setPointerCapture(e.pointerId)}
        onPointerMove={(e) => {
          if (e.currentTarget.hasPointerCapture(e.pointerId)) resize(e.clientX);
        }}
        onKeyDown={(e) => {
          if (e.key === "ArrowRight" || e.key === "ArrowLeft")
            resize(x.prefs().width + (e.key === "ArrowRight" ? 20 : -20));
        }}
      />
    </aside>
  );
}

/** Keep the toolbar visible across views. A draft rule can preview matches before changing the active report or search. */
import { createSignal, createMemo, For, Show, Switch, Match, onSettled } from "solid-js";
import {
  Bookmark,
  ChevronLeft,
  ChevronRight,
  Folder,
  SlidersHorizontal,
  X,
  Plus,
  CalendarDays,
} from "@lucide/solid";
import { useInspector, panelNames } from "../lib/inspector";
import {
  count,
  dateKey,
  defaults,
  limits,
  matches,
  normalize,
  periods,
  rangeLabel,
  resultFilter,
  resultLabel,
  type Period,
  type Rule,
} from "../lib/scope";
import { labels } from "./Tabs";
import { formatCount } from "../lib/format";
import { eligible, type Filters as Criteria } from "../lib/scope";
import { ALL_SOURCES, SOURCE_LABELS } from "../lib/source";
import * as ui from "../styles/base.css.ts";

const permissions = ["Auto", "Accept edits", "Manual", "Mixed", "Unknown"];
const titles = {
  rules: "Project path rules",
  results: "Tool result rules",
  filters: "More filters",
  projects: "Select projects",
  organize: "Organize projects",
  save: "Saved views",
  layout: "Dashboard sections",
  search: "Saved searches",
  palette: "Command palette",
};
function Rules() {
  const x = useInspector();
  const results = x.panel() === "results";
  const blank = (): Rule => ({ action: "exclude", operator: results ? "exact" : "directory", value: "", enabled: true });
  const original = results ? x.filters().resultRules ?? [] : x.filters().rules;
  const [draft, setDraft] = createSignal(original.length ? original : [blank()]);
  const classes = createMemo(() => [...x.resultClasses()].sort((a,b) => b[1] - a[1]));
  function matching(rules: Rule[]) {
    const accept = resultFilter(rules);
    return classes().reduce((n, [key, amount]) => n + (!accept || accept(key) ? amount : 0), 0);
  }
  const patch = (i: number, p: Partial<Rule>) =>
    setDraft((rows) => rows.map((r, j) => (i === j ? { ...r, ...p } : r)));
  const operators = {
    directory: "Directory and descendants",
    exact: results ? "Exact result" : "Exact path",
    prefix: "Starts with",
    contains: "Contains",
    glob: "Glob pattern",
  };
  const previewTotal = createMemo(() =>
    x.data().workspaces.reduce((n, w) => n + (eligible(w.path, draft()) ? w.sessions.length : 0), 0),
  );
  const add = () => setDraft((rows) => [...rows, blank()]);
  return (
    <>
      <p class="muted">
        {results ? "Match result categories across reports, tool search, and conversations. Exclusions win. Other calls and recorded charges stay in the session."
          : "Include any matching directory, then apply exclusions to the original paths. Disabled rules stay saved."}
      </p>
      <Show when={results}>
        <div class="pills">
          <For each={classes()}>{([key, amount]) => (
            <button class="pill" title="Exclude this result" onClick={() =>
              setDraft((rows) => [...rows.filter((r) => r.value.trim()), { ...blank(), value: resultLabel(key) }])}>
              − {resultLabel(key)} · {count(amount)}
            </button>
          )}</For>
        </div>
      </Show>
      <For each={draft()} keyed={false}>
        {(rule, i) => {
          const preview = createMemo(() => x.data().workspaces.filter((w) => matches(w.path, rule())));
          return (
            <div class="stack rule">
              <div class="line">
                <input
                  type="checkbox"
                  aria-label="Enable rule"
                  checked={rule().enabled}
                  onChange={(e) => patch(i, { enabled: e.currentTarget.checked })}
                />
                <select
                  aria-label="Action"
                  value={rule().action}
                  onChange={(e) => patch(i, { action: e.currentTarget.value as Rule["action"] })}
                >
                  <option value="exclude">Exclude</option>
                  <option value="include">Include</option>
                </select>
                <select
                  aria-label="Match"
                  value={rule().operator}
                  onChange={(e) => patch(i, { operator: e.currentTarget.value as Rule["operator"] })}
                >
                  {Object.entries(operators).filter(([k]) => !results || k !== "directory").map(([k, v]) => (
                    <option value={k}>{v}</option>
                  ))}
                </select>
                <button
                  class="icon"
                  aria-label="Remove rule"
                  onClick={() => setDraft((old) => old.filter((_, j) => i !== j))}
                >
                  <X size={16} />
                </button>
              </div>
              <input
                class={ui.input}
                aria-label={results ? "Tool result category" : "Project path"}
                list="path-options"
                value={rule().value}
                placeholder={results ? "http forbidden" : rule().operator === "glob" ? "**/build/**" : "/projects/example"}
                onInput={(e) => patch(i, { value: e.currentTarget.value })}
              />
              <span class="muted">
                {results ? count(rule().value.trim() ? matching([{ ...rule(), action: "include", enabled: true }]) : 0) + " results match"
                  : count(new Set(preview().map((w) => normalize(w.path))).size) + " projects · " +
                    count(preview().reduce((n, w) => n + w.sessions.length, 0)) + " sessions match"}
              </span>
            </div>
          );
        }}
      </For>
      <small class="muted">{results ? formatCount(matching(draft()), "result") + " after combining rules" : formatCount(previewTotal(), "session") + " after combining path rules"}</small>
      <datalist id="path-options">
        {(results ? classes().map(([key]) => resultLabel(key)) : x.paths()).map((path) => (
          <option value={path} />
        ))}
      </datalist>
      <div class="between">
        <button class="control" onClick={add}>
          <Plus size={14} /> Add rule
        </button>
        <button
          class="primary"
          onClick={() => {
            const rules = draft().filter((r) => r.value.trim());
            x.filter(results ? { resultRules: rules } : { rules });
            x.setPanel(null);
          }}
        >
          Apply rules
        </button>
      </div>
    </>
  );
}
function More() {
  const x = useInspector(),
    f = x.filters;
  const options = createMemo(() => {
    const measurements = [...x.data().measurements.values()];
    return {
      agent: [...new Set(measurements.map((m) => m.facts.agent || "Unknown"))].sort(),
      model: [
        ...new Set(
          measurements.flatMap((m) => [
            m.model || "Unknown",
            ...m.facts.samples.flatMap((s) => (s.model ? [s.model] : [])),
          ]),
        ),
      ].sort(),
      tool: [
        ...new Set(
          measurements.flatMap((m) => m.facts.samples.flatMap((s) => s.tools?.map((t) => t.name) ?? [])),
        ),
      ].sort(),
      status: ["active", "historical", "archived"],
    };
  });
  const switches = {
    failure: "Has failures",
    workflow: "Workflow steps",
    subagent: "With subagents",
    missingTokens: "Missing token measurements",
  };
  return (
    <>
      <div class="pairs">
        {(["agent", "model", "status", "tool"] as const).map((key) => (
          <label class="stack capitalize">
            {key}
            <select value={f()[key]} onChange={(e) => x.filter({ [key]: e.currentTarget.value })}>
              <option value="">All</option>
              <For each={options()[key]}>{(name) => <option value={name}>{name}</option>}</For>
            </select>
          </label>
        ))}
      </div>
      {limits.filter((key) => key !== "tokens" || x.hasTokens() || f().limits.tokens.some(Boolean)).map((key) => (
        <div class="line rule">
          <strong class="capitalize grow">{key}</strong>
          {(["Min", "Max"] as const).map((label, i) => (
            <input
              class={ui.input}
              aria-label={label + " " + key}
              type="number"
              min="0"
              placeholder={label}
              value={f().limits[key][i]}
              onInput={(e) => {
                const values: [string, string] = [...f().limits[key]];
                values[i] = e.currentTarget.value;
                x.filter({ limits: { ...f().limits, [key]: values } });
              }}
            />
          ))}
        </div>
      ))}
      <div class="pairs">
        {(Object.keys(switches) as (keyof typeof switches)[]).filter((key) =>
          key !== "missingTokens" || x.hasTokens() || f().missingTokens).map((key) => (
          <label class="line">
            <input
              type="checkbox"
              checked={f()[key]}
              onChange={(e) => x.filter({ [key]: e.currentTarget.checked })}
            />
            {switches[key]}
          </label>
        ))}
      </div>
      <div class="between">
        <span class="muted">{count(x.scope().rows.length)} matching sessions</span>
        <button class="primary" onClick={() => x.setPanel(null)}>
          Done
        </button>
      </div>
    </>
  );
}
function Projects(props: { merge: boolean }) {
  const x = useInspector();
  const [name, setName] = createSignal(x.editing()?.name ?? "");
  const [members, setMembers] = createSignal(props.merge ? x.draftPaths() : x.filters().paths);
  const [query, setQuery] = createSignal("");
  const available = createMemo(() =>
    [...new Set([...x.paths(), ...members()])].filter((p) => p.toLowerCase().includes(query().toLowerCase())),
  );
  return (
    <>
      <Show when={props.merge}>
        <input
          class={ui.input}
          aria-label="Group name"
          placeholder="Display name"
          value={name()}
          onInput={(e) => setName(e.currentTarget.value)}
        />
        <p class="muted">
          This changes the local display only. Paths can belong to one group at a time. Sessions keep their
          original locations.
        </p>
      </Show>
      <input
        class={ui.input}
        type="search"
        placeholder="Find a project by path"
        value={query()}
        onInput={(e) => setQuery(e.currentTarget.value)}
      />
      <div class="between">
        <span>{count(members().length)} selected</span>
        <div class="line">
          <button class="control" onClick={() => setMembers(available())}>
            Select visible
          </button>
          <button
            class="control"
            onClick={() => {
              setQuery("");
              setMembers([]);
            }}
          >
            Clear
          </button>
        </div>
      </div>
      <div class="pathList">
        <For each={available()}>
          {(path) => (
            <label class="line">
              <input
                type="checkbox"
                checked={members().includes(path)}
                onChange={(e) =>
                  setMembers(
                    e.currentTarget.checked ? [...members(), path] : members().filter((p) => p !== path),
                  )
                }
              />
              {path}
            </label>
          )}
        </For>
      </div>
      <div class="between">
        <Show when={props.merge && x.editing()} fallback={<span />}>
          <button class="control" onClick={() => x.storeGroup(null)}>
            Ungroup
          </button>
        </Show>
        <button
          class="primary"
          disabled={props.merge && (!name().trim() || !members().length)}
          onClick={() => {
            if (props.merge) x.storeGroup({ name: name().trim(), paths: members() });
            else x.selectPaths(members());
            x.setPanel(null);
          }}
        >
          {props.merge ? "Save project" : "View selection"}
        </button>
      </div>
    </>
  );
}
function Views() {
  const x = useInspector();
  const [name, setName] = createSignal("");
  return (
    <>
      <div class="line">
        <input
          class={ui.input}
          placeholder="Name this view"
          value={name()}
          onInput={(e) => setName(e.currentTarget.value)}
        />
        <button class="primary" disabled={!name().trim()} onClick={() => x.saveView(name().trim())}>
          Save view
        </button>
      </div>
      <For each={x.prefs().saved}>
        {(item) => (
          <div class="between">
            <button
              class="link"
              onClick={() => {
                x.applyView(item);
              }}
            >
              {item.name}
            </button>
            <button
              class="icon"
              aria-label="Delete saved view"
              onClick={() => x.save({ saved: x.prefs().saved.filter((v) => v !== item) })}
            >
              <X size={15} />
            </button>
          </div>
        )}
      </For>
      <h3>Recent filters</h3>
      <For each={x.recent()}>
        {(f) => (
          <button
            class="control"
            onClick={() => {
              x.filter(f);
              x.setPanel(null);
            }}
          >
            {f.period === "custom" ? f.start + " – " + f.end : periods[f.period]} · {f.paths.length ? count(f.paths.length) : "All"} paths · {count(f.rules.length + (f.resultRules?.length ?? 0))} rules ·{" "}
            {f.model || f.agent || f.permission || f.source || "All formats"}
          </button>
        )}
      </For>
      <h3>Project groups and aliases</h3>
      <For each={x.groups()} fallback={<span class="muted">No custom groups yet.</span>}>
        {(group) => (
          <button class="control" onClick={() => x.organize(group)}>
            {group.name} · {count(group.paths.length)} paths
          </button>
        )}
      </For>
      <button class="control" onClick={() => x.organize(null)}>
        New project group
      </button>
    </>
  );
}
function Overlay() {
  const x = useInspector();
  let dialog!: HTMLDialogElement;
  onSettled(() => {
    dialog.showModal();
    return () => dialog.close();
  });
  return (
    <dialog
      ref={(el) => {
        dialog = el;
      }}
      class="overlay"
      onCancel={() => x.setPanel(null)}
      onClick={(e) => {
        if (e.target === dialog) x.setPanel(null);
      }}
    >
      <section class="stack">
        <header class="between">
          <h2>{titles[x.panel()!]}</h2>
          <button aria-label="Close dialog" class="icon" onClick={() => x.setPanel(null)}>
            <X size={18} />
          </button>
        </header>
        <Switch>
          <Match when={x.panel() === "palette"}>
            <Palette />
          </Match>
          <Match when={x.panel() === "rules" || x.panel() === "results"}>
            <Rules />
          </Match>
          <Match when={x.panel() === "filters"}>
            <More />
          </Match>
          <Match when={x.panel() === "projects" || x.panel() === "organize"}>
            <Projects merge={x.panel() === "organize"} />
          </Match>
          <Match when={x.panel() === "save"}>
            <Views />
          </Match>
          <Match when={x.panel() === "layout"}>
            {panelNames.map((name) => (
              <label class="line">
                <input
                  type="checkbox"
                  checked={x.prefs().panels.includes(name)}
                  onChange={(e) =>
                    x.save({
                      panels: e.currentTarget.checked
                        ? [...x.prefs().panels, name]
                        : x.prefs().panels.filter((n) => n !== name),
                    })
                  }
                />
                {name}
              </label>
            ))}
          </Match>
        </Switch>
      </section>
    </dialog>
  );
}
function Palette() {
  const x = useInspector(),
    [text, setText] = createSignal("");
  const options = createMemo(() => {
    const q = text().toLowerCase().trim();
    return [
      ...Object.entries(labels).filter(([key]) => key !== "tokens" || x.hasTokens()).map(([label, name]) => ({
        name,
        go: () => (label === "session" ? x.showSessions() : x.navigate(label as keyof typeof labels)),
      })),
      ...x.prefs().saved.map((item) => ({ name: "View · " + item.name, go: () => x.applyView(item) })),
      ...x
        .scope()
        .projects.map((p) => ({
          name: p.name + " · " + p.paths.join(", "),
          go: () => x.showProject(p.paths),
        })),
      ...x
        .scope()
        .rows.filter((r) => !r.archived)
        .map((r) => ({ name: r.title + " · " + r.path, go: () => x.open(r.workspaceId, r.id) })),
    ]
      .filter((entry) => entry.name.toLowerCase().includes(q))
      .slice(0, 30);
  });
  return (
    <>
      <input
        class={ui.input}
        autofocus
        aria-label="Find a command"
        placeholder="View, project, or session"
        onInput={(e) => setText(e.currentTarget.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            x.setPanel(null);
            options()[0]?.go();
          }
        }}
      />
      <For each={options()}>
        {(item) => (
          <button
            class="link"
            onClick={() => {
              x.setPanel(null);
              item.go();
            }}
          >
            {item.name}
          </button>
        )}
      </For>
    </>
  );
}
function ActiveFilters() {
  const x = useInspector();
  const chips = createMemo(() => {
    const f = x.filters(),
      items: { title: string; patch: Partial<Criteria> }[] = [];
    if (f.paths.length)
      items.push({
        title: count(f.paths.length) + (f.paths.length === 1 ? " path" : " paths"),
        patch: { paths: [] },
      });
    if (f.rules.some((r) => r.enabled))
      items.push({ title: "Path rules", patch: { rules: f.rules.map((r) => ({ ...r, enabled: false })) } });
    for (const rule of f.resultRules ?? []) if (rule.enabled)
      items.push({ title: rule.action + " · " + rule.value, patch: {
        resultRules: f.resultRules!.map((r) => r === rule ? { ...r, enabled: false } : r),
      } });
    for (const key of ["model", "agent", "permission", "status", "tool", "source"] as const)
      if (f[key]) items.push({ title: key + " · " + f[key], patch: { [key]: "" } });
    for (const key of ["failure", "workflow", "subagent", "missingTokens"] as const)
      if (f[key])
        items.push({
          title: {
            failure: "Failures",
            workflow: "Workflow steps",
            subagent: "Subagents",
            missingTokens: "Missing tokens",
          }[key],
          patch: { [key]: false },
        });
    for (const key of limits)
      if (f.limits[key].some(Boolean))
        items.push({
          title: key + " " + f.limits[key].map((v) => v ? count(Number(v)) : "").join("–"),
          patch: { limits: { ...f.limits, [key]: ["", ""] } },
        });
    return items;
  });
  const saved = () => x.prefs().saved.find((v) => v.name === x.savedName());
  const changed = () => {
    const item = saved();
    return (
      item &&
      JSON.stringify([item.filters, item.projects, item.sessions, item.panels, item.metric]) !==
        JSON.stringify([
          x.filters(),
          x.prefs().projects,
          x.prefs().sessions,
          x.prefs().panels,
          x.prefs().metric,
        ])
    );
  };
  return (
    <Show when={x.view() !== "projects" && x.view() !== "settings"}>
      <div class="pills scopeSummary">
        <For each={chips()}>
          {(chip) => (
            <button class="pill" onClick={() => x.filter(chip.patch)}>
              {chip.title} ×
            </button>
          )}
        </For>
        <span class="muted">
          {count(x.scope().rows.length)} of{" "}
          {count(
            x.data().workspaces.reduce((n, w) => n + w.sessions.length, 0) + x.data().archives.length
          )}{" "}
          sessions · {count(x.scope().selected.length)} {x.scope().selected.length === 1 ? "project" : "projects"}
        </span>
        <Show when={saved()}>
          <span>
            {x.savedName()}
            {changed() ? " · Modified" : ""}
          </span>
        </Show>
        <Show when={x.undoFilter()}>
          <button class="link" onClick={() => x.filter(x.undoFilter()!)}>
            Undo filter
          </button>
        </Show>
        <Show when={!x.pending() && !x.scope().rows.length}>
          <span class="warning">
            No sessions match this period and selection. Try removing a filter or widening the dates.
          </span>
        </Show>
      </div>
    </Show>
  );
}
/** Global scope controls stay independent of the manager search and message visibility. */
export function Filters() {
  const x = useInspector(),
    f = x.filters;
  const active = () =>
    [
      f().agent,
      f().model,
      f().status,
      f().tool,
      f().failure,
      f().workflow,
      f().subagent,
      f().missingTokens,
      ...Object.values(f().limits).flat(),
    ].filter(Boolean).length;
  const setPeriod = (period: Period) =>
    x.filter({
      period,
      offset: 0,
      hour: null,
      start: f().start || dateKey(Date.now() - 6 * 86400000),
      end: f().end || dateKey(Date.now()),
    });
  return (
    <>
      <div class="filters">
        <div class="line">
          <button
            class="icon"
            disabled={f().period === "all"}
            aria-label="Previous period"
            onClick={() => x.filter({ offset: f().offset - 1 })}
          >
            <ChevronLeft size={14} />
          </button>
          <label class="control">
            <CalendarDays size={15} />
            <select
              aria-label="Date range"
              value={f().period}
              onChange={(e) => setPeriod(e.currentTarget.value as Period)}
            >
              {Object.entries(periods).map(([value, label]) => (
                <option value={value}>{label}</option>
              ))}
            </select>
          </label>
          <button
            class="icon"
            disabled={f().offset >= 0}
            aria-label="Next period"
            onClick={() => x.filter({ offset: f().offset + 1 })}
          >
            <ChevronRight size={14} />
          </button>
        </div>
        <button class="control" onClick={() => x.setPanel("projects")}>
          <Folder size={14} />
          {f().paths.length ? count(x.scope().selected.length) + " selected" : "All projects"}
        </button>
        <select
          aria-label="Session format"
          value={f().source}
          onChange={(e) => x.filter({ source: e.currentTarget.value })}
        >
          <option value="">All sources</option>
          {ALL_SOURCES.map((s) => (
            <option value={s}>{SOURCE_LABELS[s]}</option>
          ))}
        </select>
        <select
          aria-label="Permission mode"
          value={f().permission}
          onChange={(e) => x.filter({ permission: e.currentTarget.value })}
        >
          <option value="">All permissions</option>
          {permissions.map((mode) => (
            <option>{mode}</option>
          ))}
        </select>
        <button class="control" onClick={() => x.setPanel("rules")}>
          Path rules · {count(f().rules.filter((r) => r.enabled).length)}
        </button>
        <button class="control" onClick={() => x.setPanel("results")}>
          Tool results · {count(f().resultRules?.filter((r) => r.enabled).length ?? 0)}
        </button>
        <button class="control" onClick={() => x.setPanel("filters")}>
          <SlidersHorizontal size={14} />
          More{active() ? " · " + active() : ""}
        </button>
        <button class="control" onClick={() => x.setPanel("save")}>
          <Bookmark size={14} />
          Views
        </button>
        <button class="quiet" onClick={() => x.filter(defaults())}>
          Reset
        </button>
        <Show when={f().period === "custom"}>
          {(["start", "end"] as const).map((key) => (
            <label class="line capitalize">
              {key}
              <input
                type="date"
                value={f()[key]}
                onChange={(e) => x.filter({ [key]: e.currentTarget.value, hour: null, offset: 0 })}
              />
            </label>
          ))}
        </Show>
        <Show when={f().hour != null}>
          <button class="pill" onClick={() => x.filter({ hour: null, offset: 0 })}>
            {rangeLabel(x.scope().range)} ×
          </button>
        </Show>
        <Show when={f().offset !== 0}>
          <button class="link" onClick={() => x.filter({ offset: 0 })}>
            {rangeLabel(x.scope().range)} ×
          </button>
        </Show>
      </div>
      <ActiveFilters />
      <Show when={x.panel()}>
        <Overlay />
      </Show>
    </>
  );
}

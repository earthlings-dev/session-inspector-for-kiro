/** Edit path memberships separately from navigation. Only the inspector preferences change when a group splits. */
import { For, Show, createMemo } from "solid-js";
import { Folder, Pin, Split, Merge } from "@lucide/solid";
import { useInspector } from "../lib/inspector";
import { eligible, labelPath, count, type Group } from "../lib/scope";
import { formatCount } from "../lib/format";
import * as ui from "../styles/base.css.ts";

export function ProjectsView() {
  const x = useInspector();
  const chosen = () => x.management().chosen,
    term = () => x.management().term;
  const setChosen = (chosen: string[]) => x.setManagement((v) => ({ ...v, chosen }));
  const setTerm = (term: string) => x.setManagement((v) => ({ ...v, term }));
  const clear = () => x.setManagement((v) => ({ ...v, term: "", chosen: [] }));
  const items = createMemo(() => {
    const known = new Set(x.groups().flatMap((g) => g.paths));
    const groups = [
      ...x.groups(),
      ...x
        .paths()
        .filter((p) => !known.has(p))
        .map((path) => ({ name: labelPath(path), paths: [path] })),
    ];
    const visible = new Map(x.scope().selected.flatMap((p) => p.paths.map((path) => [path, p] as const)));
    return groups
      .flatMap((group) => {
        const project = group.paths.map((p) => visible.get(p)).find(Boolean);
        if (x.management().scoped && !project) return [];
        if (
          ![group.name, ...group.paths].some((name) =>
            name.toLowerCase().includes(term().trim().toLowerCase()),
          )
        )
          return [];
        return [
          {
            group,
            members: x.management().scoped
              ? group.paths.filter((path) => visible.has(path) && eligible(path, x.filters().rules))
              : group.paths,
            project,
            pinned: group.paths.some((p) => x.prefs().pins.includes(p)),
            saved: x.groups().includes(group),
          },
        ];
      })
      .sort((a, b) => Number(b.pinned) - Number(a.pinned) || a.group.name.localeCompare(b.group.name));
  });
  const visiblePaths = createMemo(() => items().flatMap((e) => e.members));
  const hidden = createMemo(() => {
    const visible = new Set(visiblePaths());
    return chosen().filter((p) => !visible.has(p)).length;
  });
  function pin(paths: string[], value: boolean) {
    const pins = new Set(x.prefs().pins);
    for (const p of paths)
      if (value) pins.add(p);
      else pins.delete(p);
    x.organizeChange({ pins: [...pins] });
  }
  function split(group: Group, paths: string[]) {
    const others = x.groups().filter((g) => g !== group),
      remaining = group.paths.filter((p) => !paths.includes(p));
    if (remaining.length) others.push({ ...group, paths: remaining });
    x.organizeChange({ groups: others });
    setChosen([]);
  }
  return (
    <div class="page">
      <header class="between">
        <h2>Manage Projects</h2>
        <div class="line">
          <Show when={x.undoGroup()}>
            <button class="link" onClick={x.undoOrganization}>
              Undo
            </button>
          </Show>
          <button class="control" onClick={() => x.organize(null)}>
            New group
          </button>
          <button
            class="primary"
            disabled={chosen().length < 2}
            onClick={() => {
              x.organize(null, chosen());
            }}
          >
            <Merge size={14} /> Merge {chosen().length ? count(chosen().length) : ""}
          </button>
        </div>
      </header>
      <p class="muted">
        Organize original paths locally. Renames and merges keep your logs and resume locations intact. Select
        individual paths to split them into another group.
      </p>
      <div class="line">
        <input
          aria-label="Search project names or paths"
          class={ui.input}
          type="search"
          placeholder="Search names and original paths"
          value={term()}
          onInput={(e) => setTerm(e.currentTarget.value)}
        />
        <button class="icon" aria-label="Clear project search" onClick={() => setTerm("")}>
          ×
        </button>
        <label class="control">
          <input
            type="checkbox"
            checked={x.management().scoped}
            onChange={(e) => x.setManagement({ ...x.management(), scoped: e.currentTarget.checked })}
          />{" "}
          Current scope only
        </label>
        <button class="control" onClick={clear}>
          Clear all
        </button>
      </div>
      <div class="pills">
        <button class="control" onClick={() => setChosen([...new Set([...chosen(), ...visiblePaths()])])}>
          Select visible
        </button>
        <span role="status">
          {count(chosen().length)} selected · {count(hidden())} hidden by search or scope
        </span>
        <Show when={chosen().length}>
          <button class="control" onClick={() => pin(chosen(), true)}>
            Pin selected
          </button>
          <button class="control" onClick={() => pin(chosen(), false)}>
            Unpin selected
          </button>
          <button
            class="control"
            onClick={() => {
              x.filter({
                rules: [
                  ...x.filters().rules,
                  ...chosen().map((value) => ({
                    value,
                    enabled: true,
                    action: "exclude" as const,
                    operator: "exact" as const,
                  })),
                ],
              });
              clear();
            }}
          >
            Exclude from reports
          </button>
        </Show>
      </div>
      <For each={items()} fallback={<p>No projects match. Clear search or turn off Current scope only.</p>}>
        {(entry) => {
          const g = entry.group;
          return (
            <section class="card" data-member={g.paths[0]}>
              <div class="between">
                <div class="line">
                  <Folder size={17} />
                  <strong>{g.name}</strong>
                  <button class="link" onClick={() => x.showProject(g.paths)}>
                    View
                  </button>
                </div>
                <div class="line">
                  <span class="muted">
                    {entry.project
                      ? formatCount(entry.project.stats.sessions, "session") +
                        " · " +
                        (x.hasTokens() ? count(entry.project.stats.tokens) + " tokens · " : "") +
                        count(entry.project.stats.credits) +
                        " cr"
                      : "Outside current filters"}
                  </span>
                  <button class="control" onClick={() => pin(g.paths, !entry.pinned)}>
                    <Pin size={13} />
                    {entry.pinned ? "Unpin" : "Pin"}
                  </button>
                  <button class="control" onClick={() => x.organize(g)}>
                    Rename / edit
                  </button>
                  <Show when={entry.saved}>
                    <button class="control" onClick={() => split(g, g.paths)}>
                      <Split size={13} />
                      {g.paths.length > 1 ? "Split all" : "Reset name"}
                    </button>
                  </Show>
                </div>
              </div>
              <For each={entry.members}>
                {(path) => (
                  <div class="between">
                    <label class="line muted">
                      <input
                        type="checkbox"
                        checked={chosen().includes(path)}
                        onChange={(e) =>
                          setChosen(
                            e.currentTarget.checked
                              ? [...chosen(), path]
                              : chosen().filter((p) => p !== path),
                          )
                        }
                      />
                      <code>{path}</code>
                      {!eligible(path, x.filters().rules) && " · excluded"}
                    </label>
                    {g.paths.length > 1 && (
                      <button class="link" onClick={() => split(g, [path])}>
                        Detach
                      </button>
                    )}
                  </div>
                )}
              </For>
            </section>
          );
        }}
      </For>
    </div>
  );
}

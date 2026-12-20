/** Edit path memberships separately from navigation. Only the inspector preferences change when a group splits. */
import { For, Show, createMemo, createSignal } from "solid-js";
import { Folder, Pin, Split, Merge } from "@lucide/solid";
import { useInspector } from "../lib/inspector";
import { eligible, labelPath, count, type Group } from "../lib/scope";
import { formatCount } from "../lib/format";
import * as ui from "../styles/base.css.ts";

export function ProjectsView() {
  const x = useInspector();
  const [chosen, setChosen] = createSignal<string[]>(x.filters().paths);
  const [term, setTerm] = createSignal("");
  const [all, setAll] = createSignal(false);
  const [undo, setUndo] = createSignal<{ groups: Group[]; pins: string[]; paths: string[] } | null>(null);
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
        const project = visible.get(group.paths[0]!);
        if (!all() && !project) return [];
        if (
          ![group.name, ...group.paths].some((name) =>
            name.toLowerCase().includes(term().trim().toLowerCase()),
          )
        )
          return [];
        return [
          {
            group,
            project,
            pinned: group.paths.some((p) => x.prefs().pins.includes(p)),
            saved: x.groups().includes(group),
          },
        ];
      })
      .sort((a, b) => Number(b.pinned) - Number(a.pinned) || a.group.name.localeCompare(b.group.name));
  });
  function remember() {
    setUndo({ groups: x.groups(), pins: x.prefs().pins, paths: x.filters().paths });
  }
  function split(group: Group, paths: string[]) {
    remember();
    const others = x.groups().filter((g) => g !== group),
      remaining = group.paths.filter((p) => !paths.includes(p));
    if (remaining.length) others.push({ ...group, paths: remaining });
    x.save({ groups: others });
    setChosen([]);
  }
  return (
    <div class="page">
      <header class="between">
        <h2>Projects</h2>
        <div class="line">
          <Show when={undo()}>
            {(value) => (
              <button
                class="link"
                onClick={() => {
                  const { groups, pins, paths } = value();
                  x.save({ groups, pins, filters: { ...x.filters(), paths } });
                  setUndo(null);
                }}
              >
                Undo
              </button>
            )}
          </Show>
          <button
            class="primary"
            disabled={chosen().length < 2}
            onClick={() => {
              remember();
              x.organize(null, chosen());
            }}
          >
            <Merge size={14} /> Merge {chosen().length || ""}
          </button>
        </div>
      </header>
      <p class="muted">
        Organize original paths locally. Renames and merges keep your logs and resume locations intact. Select
        individual paths to split them into another group.
      </p>
      <div class="line">
        <input
          class={ui.input}
          type="search"
          placeholder="Search names and original paths"
          value={term()}
          onInput={(e) => setTerm(e.currentTarget.value)}
        />
        <label class="control">
          <input type="checkbox" checked={all()} onChange={(e) => setAll(e.currentTarget.checked)} /> Show
          filtered-out projects
        </label>
        <button class="control" onClick={() => setChosen([])}>
          Clear
        </button>
      </div>
      <For
        each={items()}
        fallback={<p>No projects match. Show filtered-out projects to manage hidden groups.</p>}
      >
        {(entry) => {
          const g = entry.group;
          return (
            <section class="card">
              <div class="between">
                <button class="link line" onClick={() => x.showProject(g.paths)}>
                  <Folder size={17} />
                  <strong>{g.name}</strong>
                </button>
                <div class="line">
                  <span class="muted">
                    {entry.project
                      ? formatCount(entry.project.stats.sessions, "session") +
                        " · " +
                        count(entry.project.stats.tokens, true) +
                        " tokens · " +
                        count(entry.project.stats.credits, true) +
                        " cr"
                      : "Outside current filters"}
                  </span>
                  <button
                    class="control"
                    onClick={() => {
                      remember();
                      x.save({
                        pins: entry.pinned
                          ? x.prefs().pins.filter((p) => !g.paths.includes(p))
                          : [...x.prefs().pins, ...g.paths],
                      });
                    }}
                  >
                    <Pin size={13} />
                    {entry.pinned ? "Unpin" : "Pin"}
                  </button>
                  <button
                    class="control"
                    onClick={() => {
                      remember();
                      x.organize(g);
                    }}
                  >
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
              <For each={g.paths}>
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

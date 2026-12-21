/** Search the committed index after applying the active scope. Tool search is opt-in and reads only matching on-disk conversations. */
import { createEffect, createSignal, For, Show } from "solid-js";
import { Archive, LoaderCircle, Search, X } from "@lucide/solid";
import { invoke } from "@tauri-apps/api/core";
import { useLatestRequest } from "../lib/useLatestRequest";
import { searchSessions, type SearchResults } from "../lib/api";
import { useInspector } from "../lib/inspector";
import { count } from "../lib/scope";
import { formatCount } from "../lib/format";
import { SourceIcon } from "./SourceIcon";
import * as s from "../styles/search.css.ts";
import * as ui from "../styles/base.css.ts";

const size = 50;
function Snippet(props: { text: string }) {
  return (
    <>
      {props.text
        .split(/(<mark>.*?<\/mark>)/gs)
        .map((part, i) => (i % 2 === 1 ? <mark>{part.slice(6, -7)}</mark> : part))}
    </>
  );
}
export function SearchView() {
  const x = useInspector();
  const [matches, setMatches] = createSignal<SearchResults | null>(null);
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal("");
  const results = useLatestRequest();
  let cached: ReturnType<typeof x.scope> | undefined, key: Promise<number> | undefined;
  const [lastTerm, setLastTerm] = createSignal("");
  const term = () => x.query().trim();
  const save = () => {
    const value = { term: term(), role: x.role(), filters: x.filters() };
    x.save({
      searches: [
        value,
        ...x.prefs().searches.filter((item) => item.term !== term() || item.role !== x.role()),
      ],
    });
  };
  createEffect(
    () => ({ query: term(), scope: x.report(), role: x.role(), page: x.page(), revision: x.indexRevision() }),
    (options, old) => {
      results.invalidate();
      setError("");
      const { query, role, scope, page } = options;
      const offset = page * size;
      if (
        !old ||
        query.length < 2 ||
        scope.range !== old.scope.range ||
        scope.rows.length !== old.scope.rows.length ||
        scope.rows.some((row, i) => row.key !== old.scope.rows[i]?.key)
      )
        setMatches(null);
      setLoading(query.length >= 2);
      if (query.length < 2) return undefined;
      const timer = setTimeout(() => {
        if (role !== "tool" && (!key || cached !== scope)) {
          cached = scope;
          key = invoke<number>("register_search_scope", {
            ids: scope.rows.map((r) => r.id),
            bounds: [scope.range.from, scope.range.to],
          });
        }
        const selection =
          role !== "tool"
            ? null
            : {
                ...scope.range,
                label: "Tool search",
                hiddenResults: x.hiddenResults(),
                sessions: Object.fromEntries(
                  scope.rows.filter((r) => !r.archived).map((r) => [r.id, r.workspaceId]),
                ),
              };
        void results.run(
          () =>
            role === "tool"
              ? invoke<SearchResults>("search_tools", { query, selection, limit: size, offset })
              : key!.then((handle) =>
                  searchSessions(query, {
                    role,
                    scope: handle,
                    limit: size,
                    offset,
                  }),
                ),
          (found) => {
            if (page > 0 && offset >= found.total) x.setPage(0);
            setLastTerm(query);
            setMatches(found);
            if (!old) x.restorePosition("search");
          },
          setError,
          () => setLoading(false),
        );
      }, 220);
      return () => {
        clearTimeout(timer);
        void invoke("cancel_search").catch(() => undefined);
      };
    },
  );
  return (
    <section class="page">
      <div class="between">
        <h2 class="line">
          <Search size={20} />
          Search sessions
        </h2>
        <span class="muted">
          {count(x.report().rows.length)} in scope · {count(x.stats()?.archivedCount)} archived in index
        </span>
      </div>
      <div class="line">
        <input
          autofocus
          type="search"
          class={ui.input}
          aria-label="Search sessions"
          placeholder={
            x.role() === "tool"
              ? "Search tool names and arguments locally…"
              : "Search messages or use quotes for a phrase…"
          }
          value={x.query()}
          onInput={(e) => {
            x.setQuery(e.currentTarget.value);
            x.setPage(0);
          }}
        />
        <select
          aria-label="Search within"
          value={x.role()}
          onChange={(e) => {
            x.setRole(e.currentTarget.value);
            x.setPage(0);
          }}
        >
          <option value="">All messages</option>
          <option value="user">User prompts</option>
          <option value="assistant">Assistant replies</option>
          <option value="tool">Tool calls</option>
        </select>
        <button class="control" disabled={term().length < 2} onClick={save}>
          Save search
        </button>
      </div>
      <Show when={x.prefs().searches.length}>
        <div class="pills">
          <For each={x.prefs().searches}>
            {(item) => (
              <div class="pill line">
                <button
                  onClick={() => {
                    x.filter(item.filters);
                    x.setRole(item.role);
                    x.setQuery(item.term);
                  }}
                >
                  {item.term} · {item.role || "all"}
                </button>
                <button
                  aria-label="Forget search"
                  class="icon"
                  onClick={() => x.save({ searches: x.prefs().searches.filter((v) => v !== item) })}
                >
                  <X size={12} />
                </button>
              </div>
            )}
          </For>
        </div>
      </Show>
      <p class="muted">
        {x.role() === "tool"
          ? "Scans selected on-disk sessions. Tool inputs stay out of the index."
          : "Searches indexed conversations in the selected scope. Archived matches have excerpts only."}
      </p>
      <Show when={error()}>
        <p role="alert" class={ui.error}>
          {error()}
        </p>
      </Show>
      <Show when={loading()}>
        <span class="line muted">
          <LoaderCircle class={ui.spinner} size={16} />
          Searching…
        </span>
      </Show>
      <Show when={matches()}>
        {(found) => (
          <>
            <div class="between">
              <strong>{formatCount(found().total, "matching session")}</strong>
              <div class="line">
                <button class="control" disabled={!x.page()} onClick={() => x.setPage((p) => p - 1)}>
                  Previous
                </button>
                Page {count(x.page() + 1)} / {count(Math.max(1, Math.ceil(found().total / size)))}
                <button
                  class="control"
                  disabled={(x.page() + 1) * size >= found().total}
                  onClick={() => x.setPage((p) => p + 1)}
                >
                  Next
                </button>
              </div>
            </div>
            <div class={s.results}>
              <For each={found().hits}>
                {(hit) => (
                  <div class={s.hit}>
                    <span class={s.heading}>
                      <SourceIcon source={hit.source} size={12} />
                      <strong class={s.title}>{hit.title || "Untitled session"}</strong>
                      {!hit.onDisk && (
                        <span class="line muted">
                          <Archive size={12} /> Archived
                        </span>
                      )}
                      <span class="muted">{formatCount(hit.matchCount, "match", "matches")}</span>
                    </span>
                    <span class={s.path}>{hit.workspacePath}</span>
                    <For each={hit.snippets}>
                      {(snippet) => (
                        <button
                          class={s.snippet + " link"}
                          disabled={!hit.onDisk}
                          onClick={() => x.open(hit.workspaceId, hit.sessionId, lastTerm(), snippet.position)}
                        >
                          <span class={s.role}>
                            {snippet.role === "assistant"
                              ? "Reply"
                              : snippet.role === "tool"
                                ? "Tool call"
                                : "Prompt"}
                          </span>
                          <Snippet text={snippet.text} />
                        </button>
                      )}
                    </For>
                  </div>
                )}
              </For>
            </div>
          </>
        )}
      </Show>
    </section>
  );
}

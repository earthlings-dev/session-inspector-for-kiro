import { createEffect, createSignal, For, Show } from "solid-js";
import { Archive, Database, LoaderCircle, RefreshCw, Search, TriangleAlert } from "@lucide/solid";
import { useLatestRequest } from "../lib/useLatestRequest";
import { formatCount } from "../lib/format";
import {
  isDesktop,
  searchSessions,
  reindexSessions,
  searchIndexStats,
  type SearchResults,
  type IndexStats,
} from "../lib/api";
import { ALL_SOURCES, SOURCE_LABELS, type Source } from "../lib/source";
import { SourceIcon } from "./SourceIcon";
import * as s from "../styles/search.css.ts";
import * as ui from "../styles/base.css.ts";

interface Props {
  /** Open an on-disk session in the Session view. */
  onOpenSession: (workspaceId: string, sessionId: string) => void;
}

type SourceFilter = "all" | Source;

const DEBOUNCE_MS = 200;

/**
 * Minimum query length before searching. A single character is both a very
 * broad match (slow, unhelpful) and rarely what the user wants.
 */
const MIN_QUERY_LEN = 2;

function relativeTime(ms: number | null): string {
  if (!ms) return "never";
  const diff = Date.now() - ms;
  const min = Math.round(diff / 60000);
  if (min < 1) return "just now";
  if (min < 60) return `${min}m ago`;
  const hr = Math.round(min / 60);
  if (hr < 24) return `${hr}h ago`;
  return `${Math.round(hr / 24)}d ago`;
}

/** Only the two FTS markers have special meaning. All other text stays text. */
function Snippet(props: { text: string }) {
  return (
    <>
      {props.text
        .split(/(<mark>.*?<\/mark>)/gs)
        .map((part, i) => (i % 2 === 1 ? <mark>{part.slice(6, -7)}</mark> : part))}
    </>
  );
}

export function SearchView(props: Props) {
  if (!isDesktop())
    return (
      <p class={ui.warning}>
        <TriangleAlert size={14} /> Full-text search uses the local index in the desktop app.
      </p>
    );
  const [query, setQuery] = createSignal("");
  const [source, setSource] = createSignal<SourceFilter>("all");
  const [matches, setMatches] = createSignal<SearchResults | null>(null);
  const [loading, setLoading] = createSignal(false);
  const [searchError, setSearchError] = createSignal("");
  const [indexError, setIndexError] = createSignal("");
  const [stats, setStats] = createSignal<IndexStats | null>(null);
  const [reindexing, setReindexing] = createSignal(false);
  const [revision, setRevision] = createSignal(0);
  const results = useLatestRequest();
  const index = useLatestRequest();

  void index.run(searchIndexStats, setStats, setIndexError);
  createEffect(
    () => ({ term: query().trim(), filter: source(), revision: revision() }),
    ({ term, filter }) => {
      results.invalidate();
      setSearchError("");
      setMatches(null);
      setLoading(term.length >= MIN_QUERY_LEN);
      if (term.length < MIN_QUERY_LEN) return undefined;
      const timer = setTimeout(() => {
        const opts = filter === "all" ? { limit: 50 } : { limit: 50, source: filter };
        void results.run(
          () => searchSessions(term, opts),
          setMatches,
          setSearchError,
          () => setLoading(false),
        );
      }, DEBOUNCE_MS);
      return () => clearTimeout(timer);
    },
  );

  function reindex(full: boolean) {
    setReindexing(true);
    setIndexError("");
    void index.run(
      () => reindexSessions(full),
      (updated) => {
        setStats(updated);
        setRevision((n) => n + 1);
      },
      setIndexError,
      () => setReindexing(false),
    );
  }

  return (
    <section class={ui.page}>
      <header>
        <h2 class={ui.title}>
          <Search size={18} /> Search Sessions
        </h2>
        <p class={ui.subtitle}>
          Search all indexed sessions. Archived sessions remain searchable after their files are deleted.
        </p>
      </header>
      <div class={s.query}>
        <input
          autofocus
          type="search"
          class={ui.input}
          aria-label="Search sessions"
          autocomplete="off"
          spellcheck={false}
          placeholder={'Search prompts and responses… use "quotes" for a phrase'}
          value={query()}
          onInput={(event) => setQuery(event.currentTarget.value)}
        />
        <Show when={loading()}>
          <span class={s.indicator}>
            <LoaderCircle size={16} class={ui.spinner} />
          </span>
        </Show>
      </div>
      <div class={s.toolbar}>
        <div class={s.controls}>
          {(["all", ...ALL_SOURCES] as const).map((filter) => (
            <button class={ui.option({ active: source() === filter })} onClick={() => setSource(filter)}>
              {filter === "all" ? (
                "All"
              ) : (
                <>
                  <SourceIcon source={filter} size={10} /> {SOURCE_LABELS[filter]}
                </>
              )}
            </button>
          ))}
        </div>
        <div class={s.controls}>
          <Show when={stats()}>
            {(indexStats) => (
              <>
                <Database size={12} /> {formatCount(indexStats().sessionCount, "session")}
                {indexStats().archivedCount > 0 && (
                  <span>
                    <Archive size={10} /> {indexStats().archivedCount} archived
                  </span>
                )}
                <span>Indexed {relativeTime(indexStats().lastIndexedAt)}</span>
              </>
            )}
          </Show>
          <button
            class={ui.action()}
            disabled={reindexing()}
            title="Incrementally update the index"
            onClick={() => reindex(false)}
          >
            <RefreshCw class={reindexing() ? ui.spinner : ""} size={12} /> Reindex
          </button>
          <button
            class={ui.action()}
            disabled={reindexing()}
            title="Rebuild the entire index from scratch"
            onClick={() => reindex(true)}
          >
            Rebuild
          </button>
        </div>
      </div>
      <Show when={searchError() || indexError()}>
        <p class={ui.error} role="alert">
          {searchError() || indexError()}
        </p>
      </Show>
      <Show when={matches()} keyed>
        {(found) => (
          <>
            <p class={ui.subtitle}>
              {formatCount(found.total, "session")} matched
              {found.total > found.hits.length && ` (showing first ${found.hits.length})`}
            </p>
            <div class={s.results}>
              <For
                each={found.hits}
                fallback={<div class={ui.empty}>No sessions matched “{query().trim()}”.</div>}
              >
                {(hit) => (
                  <button
                    class={s.hit}
                    disabled={!hit.onDisk}
                    onClick={() => props.onOpenSession(hit.workspaceId, hit.sessionId)}
                  >
                    <span class={s.heading}>
                      <span class={ui.badge[hit.source]}>
                        <SourceIcon source={hit.source} size={9} />
                        {SOURCE_LABELS[hit.source]}
                      </span>
                      <span class={s.title}>{hit.title || "Untitled session"}</span>
                      {!hit.onDisk && (
                        <span title="Files deleted from disk">
                          <Archive size={10} /> archived
                        </span>
                      )}
                      <span class={s.role}>{formatCount(hit.matchCount, "match", "matches")}</span>
                    </span>
                    {hit.workspacePath && <span class={s.path}>{hit.workspacePath}</span>}
                    <For each={hit.snippets}>
                      {(snippet) => (
                        <span class={s.snippet}>
                          <span class={s.role}>{snippet.role}</span>
                          <Snippet text={snippet.text} />
                        </span>
                      )}
                    </For>
                  </button>
                )}
              </For>
            </div>
          </>
        )}
      </Show>
    </section>
  );
}

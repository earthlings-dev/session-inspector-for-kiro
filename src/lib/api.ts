/**
 * The desktop views use Tauri's `invoke()` to call the commands registered in `src-tauri/src/backend.rs`.
 */
import { invoke } from "@tauri-apps/api/core";
import type { Workspace, SessionDetail, Source } from "../App";

/**
 * True when running inside the Tauri desktop shell. The app is desktop-only,
 * but the UI can still be loaded in a plain browser via `bun run dev` or `bun run preview`
 * where the Tauri APIs are absent — features that call native commands guard
 * on this to fail gracefully instead of throwing.
 */
export function isDesktop(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export async function listWorkspaces(refresh = false): Promise<Workspace[]> {
  return invoke<Workspace[]>("list_workspaces", { refresh });
}

/** A live revision can reuse an unchanged prefix by reference, including any expanded tools. */
export async function getSessionDetail(
  workspaceId: string,
  sessionId: string,
  previous?: SessionDetail | null,
): Promise<SessionDetail> {
  const { meta, entries, handle, prefix } = await invoke<{
    meta: SessionDetail;
    entries: SessionDetail["history"];
    prefix: number;
    handle: number;
  }>("conversation", { workspaceId, sessionId, previous: previous?.handle });
  return { ...meta, handle, history: [...(previous?.history.slice(0, prefix) ?? []), ...entries] };
}
/** Resolve actions in their original order. A deferred output refers to its owning message and action. */
export async function messagePage(handle: number, positions: number[]) {
  const rows = await invoke<{ index: number; entry: SessionDetail["history"][number]; outputs: number[] }[]>(
    "message_page",
    { handle, positions },
  );
  for (const { index, entry, outputs } of rows) {
    let i = 0;
    for (const action of outputs) {
      const call = entry.actions?.[action];
      if (call) {
        call.hasOutput = true;
        call.outputKey = { position: index, action };
      }
    }
    for (const block of entry.blocks ?? [])
      if (block.type === "action") {
        if (outputs.includes(i)) {
          block.hasOutput = true;
          block.outputKey = { position: index, action: i };
        }
        i++;
      }
  }
  return rows;
}

/**
 * Loads a sub-agent's own transcript — dispatched from a "subagent" Action's
 * `subSessionId` (see `Block`/`Action` in App.tsx). Only Unified (v3)
 * sessions can have these.
 */
export async function getSubagentSession(sessionId: string, subSessionId: string): Promise<SessionDetail> {
  return invoke<SessionDetail>("get_subagent_session", {
    sessionId,
    subSessionId,
  });
}

/** Map session IDs to their original workspace IDs for one bounded analyst run. */
export interface ReportSelection {
  hiddenResults?: string[];
  sessions: Record<string, string>;
  from: number;
  to: number;
  label: string;
}

/**
 * A stored analysis (metadata). The HTML report lives on disk at `htmlPath`
 * and is opened in the browser via `openAnalysis`.
 */
export interface AnalysisRecord {
  id: string;
  window: string;
  voice: string;
  createdAt: number;
  htmlPath: string;
  reportBytes: number;
}

/** Freeze the selected sessions and dates for one explicitly requested analysis. */
export async function runAnalysis(
  selection: ReportSelection,
  voice?: "default" | "blunt" | "neutral",
  cliPath?: string,
): Promise<AnalysisRecord> {
  return invoke<AnalysisRecord>("run_analysis", { window: selection.label, selection, voice, cliPath });
}

/** List all stored analyses, newest first. */
export async function listAnalyses(): Promise<AnalysisRecord[]> {
  return invoke<AnalysisRecord[]>("list_analyses");
}

/** Open a stored analysis's HTML report in the default browser. */
export async function openAnalysis(id: string): Promise<void> {
  return invoke<void>("open_analysis", { id });
}

/** Delete a stored analysis (HTML + metadata) by id. */
export async function deleteAnalysis(id: string): Promise<void> {
  return invoke<void>("delete_analysis", { id });
}

/** One highlighted snippet from a matching message (HTML `<mark>` markers). */
export interface SearchSnippet {
  position: number;
  role: string;
  text: string;
}

/** A single search result, grouped per session. */
export interface SearchHit {
  sessionId: string;
  workspaceId: string;
  source: Source;
  workspacePath: string;
  title: string;
  model: string;
  date: number;
  /** False when the session's files were deleted from disk after indexing. */
  onDisk: boolean;
  /** BM25 score (lower is a better match). */
  score: number;
  matchCount: number;
  snippets: SearchSnippet[];
}

export interface SearchResults {
  hits: SearchHit[];
  total: number;
  query: string;
}

export interface IndexStats {
  sessionCount: number;
  messageCount: number;
  onDiskCount: number;
  archivedCount: number;
  lastIndexedAt: number | null;
}

/**
 * Free-text search across indexed sessions. Results are grouped per session,
 * ranked by relevance, with highlighted snippets. Sessions deleted from disk
 * after indexing remain searchable (`onDisk: false`).
 */
export async function searchSessions(
  query: string,
  opts: {
    source?: Source;
    workspacePath?: string;
    scope?: number | [string[], [number, number]];
    role?: string;
    limit?: number;
    offset?: number;
  } = {},
): Promise<SearchResults> {
  return invoke<SearchResults>("search_sessions", {
    query,
    source: opts.source,
    workspacePath: opts.workspacePath,
    scope: opts.scope,
    role: opts.role || undefined,
    limit: opts.limit,
    offset: opts.offset,
  });
}

/** Index counts reflect committed work. Timings are milliseconds and read time sums concurrent readers. */
export interface IndexProgress {
  phase: string;
  startedAt: number;
  elapsedMs: number;
  active: boolean;
  paused: boolean;
  readers: number;
  done: number;
  total: number;
  added: number;
  updated: number;
  unchanged: number;
  failed: number;
  errors: string[];
  messages: number;
  pending: number;
  bytes: number;
  migrated: number;
  databaseBytes: number;
  discoveryMs: number;
  readMs: number;
  waitMs: number;
  writeMs: number;
  stats: IndexStats | null;
}
/** Read the current run and recent outcomes. Only a supplied pause value changes the worker state. */
export const indexStatus = (paused?: boolean) =>
  invoke<[IndexProgress, IndexProgress[]]>("index_status", { paused });
/**
 * Bring the search index up to date (incremental), or fully rebuild it when
 * `full` is true. Completion arrives through the index-progress event.
 */
export async function reindexSessions(full = false, retry = false, priority: string[] = []): Promise<void> {
  return invoke<void>("reindex_sessions", { full, retry, priority });
}

/** Current search index statistics. */
export async function searchIndexStats(): Promise<IndexStats> {
  return invoke<IndexStats>("search_index_stats");
}

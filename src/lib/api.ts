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

export async function getSessionDetail(workspaceId: string, sessionId: string): Promise<SessionDetail> {
  return invoke<SessionDetail>("get_session_detail", {
    workspaceId,
    sessionId,
  });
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
    scope?: [string[], [number, number]];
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

/**
 * Bring the search index up to date (incremental), or fully rebuild it when
 * `full` is true. Returns the resulting index statistics.
 */
export async function reindexSessions(full = false): Promise<IndexStats> {
  return invoke<IndexStats>("reindex_sessions", { full });
}

/** Current search index statistics. */
export async function searchIndexStats(): Promise<IndexStats> {
  return invoke<IndexStats>("search_index_stats");
}

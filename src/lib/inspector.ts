/** Own desktop revisions, view preferences, and in-flight requests above the page switcher. Losing this state on navigation can apply a late reply to another conversation. */
import { createContext, createMemo, createSignal, onSettled, useContext } from "solid-js";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { View, SessionDetail } from "../App";
import { message, useApplication } from "./application";
import { getSessionDetail, isDesktop, listWorkspaces, reindexSessions, type IndexStats } from "./api";
import { createLatestRequest } from "./useLatestRequest";
import {
  defaults,
  interval,
  normalize,
  projectView,
  sessionKey,
  updateData,
  type Archive,
  type Filters,
  type Group,
  type HistoryData,
  type Order,
  type Revision,
} from "./scope";

export type Panel = "rules" | "filters" | "projects" | "organize" | "save" | "layout" | "search";
interface SavedView {
  name: string;
  filters: Filters;
  projects: Order;
  sessions: Order;
  panels: string[];
  metric: string;
}
interface Preferences extends SavedView {
  groups: Group[];
  pins: string[];
  saved: SavedView[];
  width: number;
  collapsed: boolean;
  compare: boolean;
  searches: { term: string; role: string; filters: Filters }[];
}
export const panelNames = [
  "Activity",
  "Trends",
  "Projects",
  "Permissions",
  "Breakdowns",
  "Tools",
  "Context",
  "Workflows",
];
export const metrics = ["Sessions", "Executions", "Tokens", "Credits", "Active time", "Failures"];
interface Selection {
  workspaceId: string;
  sessionId: string;
  term: string;
  position: number | null;
  origin: View;
}
function initial(unified: boolean): Preferences {
  const order: Order = { by: "date", asc: false };
  const base: Preferences = {
    name: "",
    filters: { ...defaults(), source: unified ? "unified" : "" },
    projects: order,
    sessions: order,
    panels: panelNames,
    groups: [],
    pins: [],
    saved: [],
    searches: [],
    width: 310,
    collapsed: false,
    compare: true,
    metric: "Sessions",
  };
  try {
    return { ...base, ...JSON.parse(localStorage.getItem("inspector.v1") ?? "{}") };
  } catch {
    return base;
  }
}
/** Start polling after mount. The backend sends complete headers, incremental measurements, or null for an unchanged tree. */
export function buildInspector() {
  const { settings } = useApplication();
  const [prefs, setPrefs] = createSignal(initial(!settings.showNonUnified()));
  const [view, setView] = createSignal<View>("dashboard");
  const [now, setNow] = createSignal(Date.now());
  const [data, setData] = createSignal<HistoryData>({
    workspaces: [],
    measurements: new Map(),
    archives: [],
  });
  const [panel, setPanel] = createSignal<Panel | null>(null);
  const [editing, setEditing] = createSignal<Group | null>(null);
  const [draftPaths, setDraftPaths] = createSignal<string[]>([]);
  const [selected, select] = createSignal<Selection | null>(null);
  const [session, setSession] = createSignal<SessionDetail | null>(null);
  const [sessionError, setSessionError] = createSignal("");
  const [error, setError] = createSignal("");
  const [storageError, setStorageError] = createSignal("");
  const [indexError, setIndexError] = createSignal("");
  const [stats, setStats] = createSignal<IndexStats | null>(null);
  const [progress, setProgress] = createSignal<[number, number]>([0, 0]);
  const [pending, setPending] = createSignal(true);
  const [indexing, setIndexing] = createSignal(false);
  const [invalid, setInvalid] = createSignal(0);
  const [last, setLast] = createSignal(0);
  const [revision, setRevision] = createSignal(0);
  const [indexRevision, setIndexRevision] = createSignal(0);
  const [query, setQuery] = createSignal("");
  const [role, setRole] = createSignal("");
  const [page, setPage] = createSignal(0);
  const [projectQuery, setProjectQuery] = createSignal("");
  const [expanded, setExpanded] = createSignal(new Set<string>());
  const [expandedRuns, setExpandedRuns] = createSignal(new Map<string, boolean>());
  const [drill, setDrill] = createSignal("");
  const [analysesVersion, setAnalysesVersion] = createSignal(0);
  const filters = createMemo(() => prefs().filters);
  const groups = createMemo(() => prefs().groups);
  const pins = createMemo(() => prefs().pins);
  const projects = createMemo(() => prefs().projects);
  const sessions = createMemo(() => prefs().sessions);
  const period = (offset: number) =>
    createMemo(() => interval(filters(), now(), offset), {
      equals: (a, b) => a.from === b.from && a.to === b.to,
    });
  const current = period(0),
    prior = period(1);
  const makeScope = (range: ReturnType<typeof interval>) =>
    projectView(data(), filters(), groups(), pins(), range, projects(), sessions());
  const scope = createMemo(() => makeScope(current()));
  const previous = createMemo(() =>
    prefs().compare && filters().period !== "all" ? makeScope(prior()) : null,
  );
  const paths = createMemo(() =>
    [
      ...new Set([
        ...data().workspaces.map((w) => normalize(w.path || w.name)),
        ...data().archives.map((w) => normalize(w.path)),
      ]),
    ].sort(),
  );
  const transcript = createLatestRequest();
  const positions = new Map<View, number>();
  let area: HTMLElement | undefined;
  let inFlight = false,
    queued = false,
    refreshIndex = false,
    disposed = false;
  function attach(el: HTMLElement) {
    area = el;
  }
  function restorePosition(next: View) {
    requestAnimationFrame(() => {
      if (area && view() === next) area.scrollTop = positions.get(next) ?? 0;
    });
  }
  function navigate(next: View) {
    if (view() === next) return;
    positions.set(view(), area?.scrollTop ?? 0);
    setView(next);
    restorePosition(next);
  }
  function save(patch: Partial<Preferences>) {
    const next = { ...prefs(), ...patch };
    setPrefs(next);
    try {
      localStorage.setItem("inspector.v1", JSON.stringify(next));
      setStorageError("");
    } catch {
      setStorageError("Could not save local preferences.");
    }
  }
  function filter(patch: Partial<Filters>) {
    save({ filters: { ...filters(), ...patch } });
    setPage(0);
    setDrill("");
  }
  function selectPaths(values: string[]) {
    filter({ paths: [...new Set(values)] });
    if (view() === "session" && selected()) back();
  }
  function showProject(paths: string[]) {
    filter({ paths });
    navigate("dashboard");
  }
  function organize(group: Group | null, paths = group?.paths ?? filters().paths) {
    setEditing(group);
    setDraftPaths(paths);
    setPanel("organize");
  }
  function storeGroup(group: Group | null) {
    const old = editing();
    const used = new Set(group?.paths);
    const updated = groups()
      .filter((g) => g !== old)
      .map((g) => ({ ...g, paths: g.paths.filter((p) => !used.has(p)) }))
      .filter((g) => g.paths.length);
    if (group) updated.push(group);
    save({ groups: updated, filters: { ...filters(), paths: group?.paths ?? old?.paths ?? [] } });
    setPanel(null);
  }
  function saveView(name: string) {
    const value = {
      name,
      filters: filters(),
      projects: projects(),
      sessions: sessions(),
      panels: prefs().panels,
      metric: prefs().metric,
    };
    save({ saved: [...prefs().saved.filter((v) => v.name !== name), value] });
    setPanel(null);
  }
  function loadTranscript(target: Selection, initialLoad = false) {
    if (initialLoad) setSession(null);
    setSessionError("");
    void transcript.run(
      () => getSessionDetail(target.workspaceId, target.sessionId),
      (next) => {
        const old = session();
        // Stable message identities keep expanded tools and selections mounted across appends.
        if (old && old.sessionId === next.sessionId) {
          for (let index = 0; index < next.history.length; index++) {
            const before = old.history[index];
            if (before && JSON.stringify(before) === JSON.stringify(next.history[index]))
              next.history[index] = before;
          }
        }
        setSession(next);
      },
      setSessionError,
    );
  }
  function open(workspaceId: string, sessionId: string, term = "", position: number | null = null) {
    const origin = view() === "session" ? (selected()?.origin ?? "session") : view();
    const target = { workspaceId, sessionId, term, position, origin };
    if (view() === "session" && !selected()) positions.set("session", area?.scrollTop ?? 0);
    select(target);
    navigate("session");
    loadTranscript(target, true);
  }
  function closeSession() {
    transcript.invalidate();
    select(null);
    setSession(null);
    setSessionError("");
  }
  function back() {
    const origin = selected()?.origin ?? "session";
    closeSession();
    if (origin === "session") restorePosition(origin);
    else navigate(origin);
  }
  function showSessions() {
    closeSession();
    navigate("session");
  }
  async function reindex(full = false) {
    if (indexing()) {
      refreshIndex = true;
      return;
    }
    setIndexing(true);
    try {
      const result = await reindexSessions(full);
      if (disposed) return;
      setStats(result);
      const archives = await invoke<Archive[]>("archived_sessions");
      if (disposed) return;
      if (JSON.stringify(data().archives) !== JSON.stringify(archives))
        setData((old) => ({ ...old, archives }));
      setIndexError("");
      setIndexRevision((n) => n + 1);
    } catch (cause) {
      setIndexError(message(cause));
    } finally {
      setIndexing(false);
      if (refreshIndex && !disposed) {
        refreshIndex = false;
        void reindex();
      }
    }
  }
  async function refresh(force = false) {
    if (!isDesktop()) return;
    if (inFlight) {
      queued ||= force;
      return;
    }
    inFlight = true;
    if (force) setPending(true);
    try {
      const update = await invoke<Revision | null>("inspect_changes", { revision: revision(), force });
      if (disposed) return;
      if (update) {
        setNow(Date.now());
        setData((old) => updateData(old, update));
        setInvalid(update.invalid);
        setRevision(update.revision);
        const target = selected();
        if (target) {
          if (
            !update.workspaces.some(
              (w) => w.id === target.workspaceId && w.sessions.some((s) => s.id === target.sessionId),
            )
          ) {
            transcript.invalidate();
            setSessionError("This session is no longer on disk.");
          } else if (
            update.changes.some((m) => m.workspaceId === target.workspaceId && m.id === target.sessionId)
          )
            loadTranscript(target);
        }
        void reindex();
      }
      setLast(Date.now());
      setError("");
    } catch (cause) {
      setError(message(cause));
    } finally {
      setPending(false);
      inFlight = false;
      if (queued && !disposed) {
        queued = false;
        void refresh(true);
      }
    }
  }
  onSettled(() => {
    if (!isDesktop()) {
      setPending(false);
      return undefined;
    }
    const listener = listen<[number, number]>("index-progress", (event) => setProgress(event.payload));
    void listWorkspaces()
      .then((workspaces) => {
        if (!revision() && !disposed) setData((old) => ({ ...old, workspaces }));
      })
      .catch((cause) => setError(message(cause)));
    void refresh();
    const focus = () => {
      setNow(Date.now());
      void refresh();
      setAnalysesVersion((n) => n + 1);
    };
    window.addEventListener("focus", focus);
    const timer = setInterval(() => {
      if (!document.hidden) void refresh();
    }, 1500);
    const clock = setInterval(() => {
      setNow(Date.now());
      setAnalysesVersion((n) => n + 1);
    }, 15000);
    return () => {
      disposed = true;
      transcript.invalidate();
      clearInterval(clock);
      clearInterval(timer);
      window.removeEventListener("focus", focus);
      void listener.then((stop) => stop());
    };
  });
  return {
    prefs,
    save,
    scope,
    previous,
    filters,
    filter,
    paths,
    data,
    groups,
    view,
    navigate,
    attach,
    open,
    back,
    showSessions,
    restorePosition,
    selected,
    session,
    sessionError,
    now,
    panel,
    setPanel,
    editing,
    draftPaths,
    organize,
    storeGroup,
    saveView,
    selectPaths,
    showProject,
    refresh,
    reindex,
    stats,
    progress,
    pending,
    indexing,
    error,
    indexError,
    storageError,
    revision,
    indexRevision,
    invalid,
    last,
    query,
    setQuery,
    role,
    setRole,
    page,
    setPage,
    projectQuery,
    setProjectQuery,
    expanded,
    setExpanded,
    expandedRuns,
    setExpandedRuns,
    drill,
    setDrill,
    analysesVersion,
    selectionKey: () => {
      const target = selected();
      return target ? sessionKey(target.workspaceId, target.sessionId) : "";
    },
  };
}
export const Inspector = createContext<ReturnType<typeof buildInspector>>();
export const useInspector = () => useContext(Inspector);

/** Own desktop revisions, view preferences, and in-flight requests above the page switcher. Losing this state on navigation can apply a late reply to another conversation. */
import { createContext, createMemo, createSignal, onSettled, useContext } from "solid-js";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { View, SessionDetail } from "../App";
import { message, useApplication } from "./application";
import {
  getSessionDetail,
  isDesktop,
  listWorkspaces,
  reindexSessions,
  indexStatus,
  searchIndexStats,
  type IndexProgress,
  type IndexStats,
} from "./api";
import { createLatestRequest } from "./useLatestRequest";
import {
  defaults,
  interval,
  normalize,
  projectView,
  resultFilter,
  sessionKey,
  updateData,
  type Archive,
  type Filters,
  type Group,
  type MeasurementCache,
  type HistoryData,
  type Order,
  type Revision,
} from "./scope";

export type Panel = "rules" | "results" | "filters" | "projects" | "organize" | "save" | "layout" | "search" | "palette";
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
  density: "Compact" | "Comfortable" | "Detailed";
  messageTypes: string[];
  compactHeader: boolean;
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
    density: "Comfortable",
    compactHeader: window.innerHeight < 800,
    messageTypes: ["Prompts", "Replies", "Tool calls", "Subagents"],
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
  const [destination, setView] = createSignal<View>("dashboard");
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
  const [progress, setProgress] = createSignal<IndexProgress>();
  const [runs, setRuns] = createSignal<IndexProgress[]>([]);
  const [childChanges, setChildChanges] = createSignal(new Map<string, number>());
  const [watching, setWatching] = createSignal(false);
  const indexing = () => !!progress()?.active;
  const [pending, setPending] = createSignal(true);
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
  const resultRules = createMemo(() => filters().resultRules);
  const acceptResult = createMemo(() => resultFilter(resultRules()));
  const resultClasses = createMemo(() => {
    const classes = new Map<string, number>();
    for (const measurement of data().measurements.values())
      for (const sample of measurement.facts.samples)
        for (const tool of sample.tools ?? []) {
          const key = tool.error || tool.state;
          classes.set(key, (classes.get(key) ?? 0) + 1);
        }
    return classes;
  });
  const hiddenResults = createMemo(() => {
    const accept = acceptResult();
    return accept ? [...resultClasses().keys()].filter((key) => !accept(key)) : [];
  });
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
  function buildScope(range: typeof current) {
    const cache: MeasurementCache = new WeakMap();
    let lastScope: ReturnType<typeof projectView> | undefined;
    return createMemo(() => {
      lastScope = projectView(
        data(),
        filters(),
        groups(),
        pins(),
        range(),
        projects(),
        sessions(),
        cache,
        lastScope,
      );
      return lastScope;
    });
  }
  const scope = buildScope(current),
    compare = buildScope(prior);
  // A sidebar change outside the selection should not invalidate charts or restart search.
  const report = createMemo(scope, { equals: (a, b) => a.rows === b.rows && a.range === b.range });
  const hasTokens = createMemo(() => {
    const stats = report().stats;
    return [stats.tokens, stats.input, stats.output].some((v) => v != null && v > 0);
  });
  const view = createMemo<View>(() => destination() === "tokens" && !hasTokens() ? "dashboard" : destination());
  const compareEnabled = createMemo(() => prefs().compare);
  const previous = createMemo(() => (compareEnabled() && filters().period !== "all" ? compare() : null));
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
    notified = false,
    disposed = false;
  function attach(el: HTMLElement) {
    area = el;
  }
  function restorePosition(next: View) {
    requestAnimationFrame(() => {
      if (area && view() === next) area.scrollTop = positions.get(next) ?? 0;
    });
  }
  const [management, setManagement] = createSignal({ term: "", chosen: [] as string[], scoped: false });
  const [undoGroup, setUndoGroup] = createSignal<Pick<Preferences, "groups" | "pins"> | null>(null);
  function organizeChange(patch: Partial<Pick<Preferences, "groups" | "pins">>) {
    setUndoGroup({ groups: groups(), pins: pins() });
    save(patch);
  }
  function undoOrganization() {
    const old = undoGroup();
    if (old) save(old);
    setUndoGroup(null);
  }
  const [savedName, setSavedName] = createSignal("");
  const [undoFilter, setUndoFilter] = createSignal<Filters | null>(null);
  const [recent, setRecent] = createSignal<Filters[]>([]);
  const readerState = (find = "", target = -1) => ({
    find,
    target,
    scroll: 0,
    expanded: new Set<string>(),
    expandMessages: false,
    messageOverrides: new Map<string, boolean>(),
    raw: false,
    timeline: false,
  });
  const [reader, setReader] = createSignal(readerState());
  const [workMode, setWorkMode] = createSignal<"paths" | "groups">("paths");
  const [pageSize, setPageSize] = createSignal(50);
  function capture() {
    return {
      view: view(),
      filters: filters(),
      projects: projects(),
      sessions: sessions(),
      selected: selected(),
      query: query(),
      role: role(),
      page: page(),
      sidebar: projectQuery(),
      expanded: expanded(),
      runs: expandedRuns(),
      drill: drill(),
      top: area?.scrollTop ?? 0,
      sideTop: document.querySelector(".projectList")?.scrollTop ?? 0,
      reader: { ...reader(), scroll: area?.querySelector("[data-transcript]")?.scrollTop ?? reader().scroll },
      workMode: workMode(),
      pageSize: pageSize(),
      savedName: savedName(),
    };
  }
  type Location = ReturnType<typeof capture>;
  const [past, setPast] = createSignal<Location[]>([]),
    [future, setFuture] = createSignal<Location[]>([]);
  let recording = false;
  /** One gesture can change the date, project, and tab together. Back reverses the whole gesture. */
  function record() {
    if (recording) return;
    recording = true;
    queueMicrotask(() => {
      recording = false;
    });
    setPast((list) => [...list.slice(-49), capture()]);
    setFuture([]);
  }
  function travel(forward = false) {
    const source = forward ? future() : past(),
      target = source.at(-1);
    if (!target) return;
    (forward ? setPast : setFuture)((list) => [...list, capture()]);
    (forward ? setFuture : setPast)(source.slice(0, -1));
    const { filters, projects, sessions, selected: sel, view: tab } = target;
    setPanel(null);
    save({ filters, projects, sessions });
    setSavedName(target.savedName);
    setWorkMode(target.workMode);
    setQuery(target.query);
    setPage(target.page);
    setRole(target.role);
    setExpanded(target.expanded);
    setExpandedRuns(target.runs);
    setProjectQuery(target.sidebar);
    setDrill(target.drill);
    setPageSize(target.pageSize);
    closeSession();
    setReader(target.reader);
    select(sel);
    setView(tab);
    if (sel && tab === "session") loadTranscript(sel, true);
    positions.set(tab, target.top);
    restorePosition(tab);
    requestAnimationFrame(() => {
      const list = document.querySelector(".projectList");
      if (list) list.scrollTop = target.sideTop;
    });
  }
  function navigate(next: View) {
    if (next === "projects") setManagement((v) => ({ ...v, scoped: filters().paths.length > 0, term: "" }));
    if (destination() === next) return;
    record();
    positions.set(view(), area?.scrollTop ?? 0);
    if (view() === "session" && selected()) closeSession();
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
    record();
    const old = filters();
    setUndoFilter(old);
    setRecent((list) => [old, ...list.filter((f) => f !== old)].slice(0, 6));
    save({ filters: { ...old, ...patch } });
    if (patch.paths) setManagement((v) => ({ ...v, scoped: !!patch.paths?.length }));
    setPageSize(50);
    setPage(0);
    setDrill("");
  }
  function selectPaths(values: string[]) {
    filter({ paths: [...new Set(values)] });
    if (view() === "session" && selected()) showSessions();
  }
  function showProject(paths: string[]) {
    filter({ paths });
    if (paths.length > 1) setWorkMode("groups");
    navigate("workspaces");
  }
  function organize(group: Group | null, paths = group?.paths ?? []) {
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
    organizeChange({ groups: updated });
    setManagement((v) => ({ ...v, term: "", chosen: [] }));
    if (group)
      requestAnimationFrame(() =>
        Array.from(document.querySelectorAll<HTMLElement>("[data-member]"))
          .find((el) => el.dataset["member"] === group.paths[0])
          ?.scrollIntoView({ block: "center" }),
      );
    setPanel(null);
  }
  function applyView(item: SavedView) {
    record();
    setSavedName(item.name);
    save(item);
    setPage(0);
    setPanel(null);
  }
  function saveView(name: string) {
    setSavedName(name);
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
    const base = initialLoad ? null : session();
    if (initialLoad) setSession(null);
    setSessionError("");
    void transcript.run(
      () => getSessionDetail(target.workspaceId, target.sessionId, base),
      (next) => setSession(next),
      setSessionError,
    );
  }
  function open(workspaceId: string, sessionId: string, term = "", position: number | null = null) {
    record();
    setReader(readerState(term, position ?? -1));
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
    if (past().length) {
      travel();
      return;
    }
    const origin = selected()?.origin ?? "session";
    closeSession();
    if (origin === "session") restorePosition(origin);
    else navigate(origin);
  }
  function showSessions() {
    if (selected()) record();
    closeSession();
    navigate("session");
  }
  async function reindex(full = false, retry = false) {
    try {
      await reindexSessions(full, retry, filters().paths);
      setIndexError("");
      await readStatus();
    } catch (cause) {
      setIndexError(message(cause));
    }
  }
  async function readStatus(paused?: boolean) {
    try {
      const [state, history] = await indexStatus(paused);
      if (!disposed) {
        setProgress(state);
        setRuns(history);
      }
    } catch (cause) {
      setIndexError(message(cause));
    }
  }
  async function loadIndex(stats?: IndexStats | null) {
    try {
      const [next, archives] = await Promise.all([
        stats ?? searchIndexStats(),
        invoke<Archive[]>("archived_sessions"),
      ]);
      if (disposed) return;
      setStats(next);
      if (JSON.stringify(archives) !== JSON.stringify(data().archives))
        setData((old) => ({ ...old, archives }));
      setIndexRevision((n) => n + 1);
    } catch (cause) {
      setIndexError(message(cause));
    }
  }
  async function refresh(force = false, notifications = false) {
    if (!isDesktop()) return;
    if (inFlight) {
      queued ||= force;
      notified ||= notifications;
      return;
    }
    inFlight = true;
    if (force) setPending(true);
    try {
      const update = await invoke<Revision | null>("inspect_changes", {
        revision: revision(),
        force,
        notifications,
        priority: filters().paths,
      });
      if (disposed) return;
      if (update) {
        setNow(Date.now());
        if (!update.sameHeaders || update.changes.length) setData((old) => updateData(old, update));
        setInvalid(update.invalid);
        setRevision(update.revision);
        const target = selected();
        if (target) {
          if (
            !update.sameHeaders &&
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
        setWatching(!!update.monitoring);
        if (update.children?.length)
          setChildChanges((old) => {
            const next = new Map(old);
            for (const pair of update.children!) next.set(JSON.stringify(pair), update.revision);
            return next;
          });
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
      } else if (notified && !disposed) {
        notified = false;
        void refresh(false, true);
      }
    }
  }
  onSettled(() => {
    if (!isDesktop()) {
      setPending(false);
      return undefined;
    }
    let changeTimer: ReturnType<typeof setTimeout> | undefined,
      lastPublish = 0;
    const notices = listen("sessions-changed", () => {
      if (changeTimer !== undefined) return;
      changeTimer = setTimeout(() => {
        changeTimer = undefined;
        void refresh(false, true);
      }, 180);
    });
    const listener = listen<IndexProgress>("index-progress", ({ payload }) => {
      if (disposed) return;
      setProgress(payload);
      if (payload.stats || !payload.active) {
        void loadIndex(payload.stats);
        void readStatus();
        setIndexError(payload.phase === "Failed" ? payload.errors.join(" · ") : "");
      } else if (payload.messages && Date.now() - lastPublish > 1200) {
        lastPublish = Date.now();
        setIndexRevision((n) => n + 1);
      }
    });
    void readStatus();
    void loadIndex();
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
    let delay = 1500;
    let timer: ReturnType<typeof setTimeout>;
    const check = async () => {
      const before = revision();
      if (!document.hidden) await refresh();
      delay = watching() ? 30000 : before === revision() ? Math.min(8000, delay * 1.5) : 1500;
      if (!disposed) timer = setTimeout(() => void check(), delay);
    };
    timer = setTimeout(() => void check(), delay);
    const clock = setInterval(() => {
      setNow(Date.now());
      setAnalysesVersion((n) => n + 1);
    }, 15000);
    return () => {
      disposed = true;
      transcript.invalidate();
      clearInterval(clock);
      clearTimeout(timer);
      clearTimeout(changeTimer);
      void notices.then((stop) => stop());
      window.removeEventListener("focus", focus);
      void listener.then((stop) => stop());
    };
  });
  return {
    management,
    hasTokens,
    acceptResult,
    resultClasses,
    hiddenResults,
    setManagement,
    undoGroup,
    undoOrganization,
    organizeChange,
    record,
    travel,
    past,
    future,
    undoFilter,
    recent,
    savedName,
    applyView,
    reader,
    setReader,
    workMode,
    setWorkMode,
    pageSize,
    setPageSize,
    prefs,
    save,
    scope,
    report,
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
    runs,
    readStatus,
    childChanges,
    watching,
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

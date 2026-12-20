import { createContext, createSignal, onSettled, useContext } from "solid-js";
import type { Update } from "@tauri-apps/plugin-updater";
import { isDesktop, runAnalysis, type AnalysisRecord, type ReportSelection } from "./api";

export type AnalysisVoice = "default" | "blunt" | "neutral";

function settings() {
  const [showNonUnified, show] = createSignal(localStorage.getItem("showNonUnifiedSessions") !== "false");
  const [kiroCliPath, path] = createSignal(localStorage.getItem("kiroCliPath") ?? "");
  return {
    showNonUnified,
    kiroCliPath,
    setShowNonUnified(value: boolean) {
      localStorage.setItem("showNonUnifiedSessions", String(value));
      show(value);
    },
    setKiroCliPath(value: string) {
      localStorage.setItem("kiroCliPath", value);
      path(value);
    },
  };
}

export const message = (error: unknown) => (error instanceof Error ? error.message : String(error));

// The job belongs to the app so navigation cannot drop its result or start a second run.
function analysis(path: () => string) {
  const [started, setStarted] = createSignal(0);
  const [scope, setScope] = createSignal("");
  const [voice, setVoice] = createSignal<AnalysisVoice>("default");
  const [result, setResult] = createSignal<AnalysisRecord | null>(null);
  const [error, setError] = createSignal("");
  const [running, setRunning] = createSignal(false);
  let pending = false;
  async function run(selection: ReportSelection) {
    if (pending) return;
    pending = true;
    setRunning(true);
    setError("");
    setResult(null);
    try {
      setStarted(Date.now());
      setScope(selection.label);
      setResult(await runAnalysis(selection, voice(), path() || undefined));
    } catch (cause) {
      setError(message(cause));
    } finally {
      pending = false;
      setRunning(false);
    }
  }
  return { started, scope, voice, setVoice, result, error, running, run };
}

type UpdateStatus = "idle" | "checking" | "available" | "uptodate" | "downloading" | "installing" | "error";

function updater() {
  const [status, setStatus] = createSignal<UpdateStatus>("idle");
  const [version, setVersion] = createSignal("");
  const [available, setAvailable] = createSignal("");
  const [progress, setProgress] = createSignal<number | null>(null);
  const [error, setError] = createSignal("");
  let current: Update | null = null;
  let busy = false;
  let disposed = false;

  async function check(manual = true) {
    if (!isDesktop() || busy) return;
    busy = true;
    setStatus("checking");
    setError("");
    try {
      const plugin = await import("@tauri-apps/plugin-updater");
      const next = await plugin.check();
      if (disposed) return void next?.close();
      void current?.close();
      current = next;
      setAvailable(next?.version ?? "");
      setStatus(next ? "available" : manual ? "uptodate" : "idle");
    } catch (cause) {
      setError(message(cause));
      setStatus(manual ? "error" : "idle");
    } finally {
      busy = false;
    }
  }

  async function install() {
    if (!current || busy) return;
    busy = true;
    setError("");
    setProgress(null);
    setStatus("downloading");
    try {
      let total = 0;
      let downloaded = 0;
      await current.downloadAndInstall((event) => {
        switch (event.event) {
          case "Started":
            total = event.data.contentLength ?? 0;
            break;
          case "Progress":
            downloaded += event.data.chunkLength;
            if (total) setProgress(Math.round((downloaded / total) * 100));
            break;
          case "Finished":
            setStatus("installing");
            break;
        }
      });
      const { relaunch } = await import("@tauri-apps/plugin-process");
      await relaunch();
    } catch (cause) {
      setError(message(cause));
      setStatus("error");
    } finally {
      busy = false;
    }
  }

  onSettled(() => {
    if (!isDesktop()) return undefined;
    void import("@tauri-apps/api/app")
      .then((app) => app.getVersion())
      .then(setVersion)
      .catch(() => setVersion(""));
    void check(false);
    return () => {
      disposed = true;
      void current?.close();
    };
  });
  const installing = () => status() === "downloading" || status() === "installing";
  const description = () =>
    status() === "installing"
      ? "Installing update… the app will restart"
      : `Downloading update…${progress() === null ? "" : " " + progress() + "%"}`;
  return { status, version, available, error, installing, description, check, install };
}

export function createApplication() {
  const preferences = settings();
  return { settings: preferences, analysis: analysis(preferences.kiroCliPath), updater: updater() };
}

export const Application = createContext<ReturnType<typeof createApplication>>();
export const useApplication = () => useContext(Application);

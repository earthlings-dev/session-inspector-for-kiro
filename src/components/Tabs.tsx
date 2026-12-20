/** Keep native decorations until the calling window accepts custom controls. The browser fixture simulates the window commands. */
import { For, Show, createSignal, onSettled } from "solid-js";
import { Layers, PanelLeft, Settings, RefreshCw, Minus, Square, Copy, X } from "@lucide/solid";
import { invoke } from "@tauri-apps/api/core";
import type { View } from "../App";
import { isDesktop } from "../lib/api";
import { useInspector } from "../lib/inspector";
import * as ui from "../styles/base.css.ts";

export const labels: Record<View, string> = {
  dashboard: "Overview",
  projects: "Projects",
  session: "Sessions",
  tokens: "Tokens",
  search: "Search",
  analyze: "Analyze",
  settings: "Settings",
};
const views = Object.keys(labels) as View[];
const edges = ["North", "South", "East", "West", "NorthEast", "NorthWest", "SouthEast", "SouthWest"];
export function Tabs() {
  const x = useInspector();
  const [integrated, setIntegrated] = createSignal(false);
  const [maximized, setMaximized] = createSignal(false);
  const [problem, setProblem] = createSignal("");
  async function action(name: string) {
    if (!isDesktop()) return;
    try {
      const result = await invoke<boolean>("window_action", { action: name });
      if (name === "integrate") setIntegrated(true);
      setMaximized(result);
      setProblem("");
    } catch (cause) {
      if (name !== "integrate") setProblem(String(cause));
    }
  }
  onSettled(() => {
    void action("integrate");
    const resize = () => {
      if (integrated()) void action("status");
    };
    window.addEventListener("resize", resize);
    return () => window.removeEventListener("resize", resize);
  });
  const status = () =>
    x.error() || x.indexError()
      ? "Retry"
      : x.pending()
        ? "Updating"
        : x.progress()[1]
          ? "Indexing " + x.progress().join(" / ")
          : x.indexing()
            ? "Indexing"
            : x.last()
              ? "Live"
              : "Offline";
  const mac = /Mac/.test(navigator.platform);
  return (
    <>
      <header
        class={"titlebar" + (mac ? " mac" : "")}
        onMouseDown={(event) => {
          if (event.button !== 0 || event.target.closest("button")) return;
          void action(event.detail === 2 ? "maximize" : "drag");
        }}
      >
        <div class="brand">
          <button
            aria-label="Toggle sidebar"
            class="icon"
            onClick={() => x.save({ collapsed: !x.prefs().collapsed })}
          >
            <PanelLeft size={16} />
          </button>
          <Layers size={22} /> <strong>Sessions Inspector</strong>
        </div>
        <nav aria-label="Views" class="tabs">
          <For each={views.filter((v) => v !== "settings")}>
            {(v) => (
              <button
                aria-current={x.view() === v ? "page" : undefined}
                onClick={() => (v === "session" ? x.showSessions() : x.navigate(v))}
              >
                {labels[v]}
              </button>
            )}
          </For>
        </nav>
        <div class="line actions">
          <button
            class="line live"
            onClick={() => void x.refresh(true)}
            title={"Refresh · Last check " + (x.last() ? new Date(x.last()).toLocaleTimeString() : "pending")}
          >
            <span class={x.error() || x.indexError() ? "bad" : "good"}>●</span>
            <span role="status">{status()}</span>
            <RefreshCw size={12} class={x.pending() ? ui.spinner : ""} />
          </button>
          <button
            class="icon"
            aria-label="Settings"
            aria-pressed={x.view() === "settings" ? "true" : "false"}
            onClick={() => x.navigate("settings")}
          >
            <Settings size={17} />
          </button>
        </div>
        <Show when={integrated()}>
          <div class="windowControls">
            <button aria-label="Minimize" onClick={() => void action("minimize")}>
              <Minus size={16} />
            </button>
            <button aria-label={maximized() ? "Restore" : "Maximize"} onClick={() => void action("maximize")}>
              {maximized() ? <Copy size={14} /> : <Square size={14} />}
            </button>
            <button aria-label="Close" onClick={() => void action("close")}>
              <X size={17} />
            </button>
          </div>
          <Show when={!maximized()}>
            {edges.map((edge) => (
              <div
                class={"edge " + edge}
                onPointerDown={(event) => {
                  event.stopPropagation();
                  void action("resize-" + edge);
                }}
              />
            ))}
          </Show>
        </Show>
      </header>
      <Show when={problem()}>
        <div role="alert" class={ui.error}>
          {problem()}
        </div>
      </Show>
    </>
  );
}

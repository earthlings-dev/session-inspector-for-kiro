/** Keep native decorations until the calling window accepts custom controls. The browser fixture simulates the window commands. */
import { For, Show, createSignal, onSettled } from "solid-js";
import { IndexPanel } from "./IndexPanel";
import {
  ArrowLeft,
  ArrowRight,
  ChevronDown,
  Layers,
  PanelLeft,
  Settings,
  RefreshCw,
  Minus,
  Square,
  Copy,
  X,
} from "@lucide/solid";
import { invoke } from "@tauri-apps/api/core";
import type { View } from "../App";
import { isDesktop } from "../lib/api";
import { useInspector } from "../lib/inspector";
import { count } from "../lib/format";
import * as ui from "../styles/base.css.ts";

export const labels: Record<View, string> = {
  dashboard: "Overview",
  workspaces: "Workspaces",
  session: "Sessions",
  search: "Search",
  analyze: "Analyze",
  tokens: "Tokens",
  projects: "Manage Projects",
  settings: "Settings",
};
export const views = (Object.keys(labels) as View[]).filter((v) => v !== "settings" && v !== "projects");
const edges = ["North", "South", "East", "West", "NorthEast", "NorthWest", "SouthEast", "SouthWest"];
/** Search the rendered text of pages that have no dedicated search field. */
function PageFind(props: { close: () => void }) {
  const [stats, setStats] = createSignal("");
  let field!: HTMLInputElement;
  let cursor = -1;
  function seek(reverse = false) {
    const query = field.value.toLowerCase(),
      main = document.querySelector("main");
    if (!query || !main) {
      setStats("");
      window.getSelection()?.removeAllRanges();
      return;
    }
    const matches: Range[] = [];
    const walk = document.createTreeWalker(main, NodeFilter.SHOW_TEXT);
    for (let node = walk.nextNode(); node; node = walk.nextNode()) {
      if (!node.parentElement?.getClientRects().length || node.parentElement.closest("select")) continue;
      const text = node.textContent?.toLowerCase() ?? "";
      const offset = text.indexOf(query);
      if (offset < 0 || offset + query.length > (node.textContent?.length ?? 0)) continue;
      const range = new Range();
      range.setStart(node, offset);
      range.setEnd(node, offset + query.length);
      matches.push(range);
    }
    if (!matches.length) {
      setStats("No matches");
      window.getSelection()?.removeAllRanges();
      return;
    }
    cursor = (cursor + (reverse ? -1 : 1) + matches.length) % matches.length;
    const target = matches[cursor]!;
    target.startContainer.parentElement?.scrollIntoView({ block: "center" });
    window.getSelection()?.removeAllRanges();
    window.getSelection()?.addRange(target);
    setStats(count(cursor + 1) + " of " + count(matches.length));
  }
  onSettled(() => {
    field.focus();
    return () => window.getSelection()?.removeAllRanges();
  });
  return (
    <div class="pills pageFind">
      <input
        class={ui.input}
        aria-label="Find on page"
        type="search"
        ref={(el) => {
          field = el;
        }}
        onInput={() => {
          cursor = -1;
          seek();
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter") seek(e.shiftKey);
        }}
      />
      <small role="status">{stats()}</small>
      <button class="link" onClick={() => seek(true)}>
        Previous
      </button>
      <button class="link" onClick={() => seek()}>
        Next
      </button>
      <button class="icon" aria-label="Close Find" onClick={props.close}>
        <X size={14} />
      </button>
    </div>
  );
}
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
  const [finding, setFinding] = createSignal<View | null>(null);
  const [popup, setPopup] = createSignal<"settings" | "index" | null>(null);
  const close = () => setPopup(null);
  const open = (name: "index" | "settings") => {
    const next = popup() === name ? null : name;
    setPopup(next);
    if (next === "index") void x.readStatus();
  };
  let hover: ReturnType<typeof setTimeout> | undefined;
  const status = () => {
    const p = x.progress();
    if (p?.paused) return "Paused";
    if (x.indexError() || p?.failed) return "Index issue";
    if (!p?.startedAt && !x.stats()?.lastIndexedAt) return "Waiting";
    if (!p?.active) return "Indexed";
    return p.total
      ? "Indexing " + count(p.done) + " / " + count(p.total)
      : p.phase || "Indexing";
  };
  function settings(about = false) {
    close();
    x.navigate("settings");
    requestAnimationFrame(() => document.querySelector(about ? "#about" : "main h2")?.scrollIntoView());
  }
  onSettled(() => {
    const away = (e: Event) => {
      if (!(e.target instanceof Element && e.target.closest(".actions"))) close();
    };
    const handle = (e: KeyboardEvent) => {
      const key = e.key.toLowerCase(),
        mod = e.ctrlKey || e.metaKey;
      if (key === "escape") {
        close();
        setFinding(null);
        return;
      }
      if (x.panel()) return;
      const dest = views.filter((v) => v !== "tokens" || x.hasTokens())[Number(key) - 1];
      if (e.altKey && (key === "arrowleft" || key === "arrowright")) x.travel(key === "arrowright");
      else if (mod && key === "k") x.setPanel("palette");
      else if (mod && key === "b") x.save({ collapsed: !x.prefs().collapsed });
      else if (mod && dest) {
        if (dest === "session") x.showSessions();
        else x.navigate(dest);
      } else if (
        mod &&
        key === "z" &&
        x.view() === "projects" &&
        x.undoGroup() &&
        !(e.target instanceof HTMLInputElement)
      )
        x.undoOrganization();
      else if (mod && key === "f") {
        if (e.shiftKey) {
          setFinding(null);
          x.navigate("search");
        }
        requestAnimationFrame(() => {
          const field = document.querySelector<HTMLInputElement>(
            'main input[type="search"], .pageFind input',
          );
          if (field) {
            field.focus();
            field.select();
          } else setFinding(x.view());
        });
      } else return;
      close();
      e.preventDefault();
    };
    document.addEventListener("pointerdown", away);
    window.addEventListener("keydown", handle);
    return () => {
      clearTimeout(hover);
      document.removeEventListener("pointerdown", away);
      window.removeEventListener("keydown", handle);
    };
  });
  const mac = /Mac/.test(navigator.platform);
  return (
    <>
      <header
        class={"titlebar" + (mac ? " mac" : "")}
        onMouseDown={(event) => {
          if (event.button !== 0 || event.target.closest("button,.actions")) return;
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
          <button class="icon" aria-label="Back" disabled={!x.past().length} onClick={() => x.travel()}>
            <ArrowLeft size={15} />
          </button>
          <button
            class="icon"
            aria-label="Forward"
            disabled={!x.future().length}
            onClick={() => x.travel(true)}
          >
            <ArrowRight size={15} />
          </button>
          <Layers size={22} /> <strong>Sessions Inspector</strong>
        </div>
        <nav aria-label="Views" class="tabs">
          <For each={views.filter((v) => v !== "tokens" || x.hasTokens())}>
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
          <span
            class={x.error() ? "bad live" : "good live"}
            title={x.last() ? new Date(x.last()).toLocaleTimeString() : "Waiting"}
          >
            ● <span>{x.error() ? "Offline" : x.pending() ? "Updating" : "Live"}</span>
          </span>
          <button
            class="line live"
            aria-label="Index progress"
            aria-expanded={popup() === "index" ? "true" : "false"}
            onClick={() => open("index")}
          >
            <span role="status">{status()}</span>
            <ChevronDown size={12} />
          </button>
          <button
            class="icon"
            title="Refresh search index"
            aria-label="Refresh search index"
            onClick={() => void x.reindex()}
          >
            <RefreshCw size={15} class={x.indexing() && !x.progress()?.paused ? ui.spinner : ""} />
          </button>
          <Show when={popup() === "index"}>
            <div class="flyout">
              <IndexPanel close={close} />
            </div>
          </Show>
          <div
            class="gear"
            onPointerEnter={() => {
              if (!popup()) hover = setTimeout(() => setPopup("settings"), 320);
            }}
            onPointerLeave={() => clearTimeout(hover)}
          >
            <button
              class="icon"
              aria-label="Settings"
              aria-expanded={popup() === "settings" ? "true" : "false"}
              onClick={() => {
                clearTimeout(hover);
                open("settings");
              }}
            >
              <Settings size={17} />
            </button>
            <Show when={popup() === "settings"}>
              <div class="flyout settingsMenu">
                <button
                  onClick={() => {
                    close();
                    x.navigate("projects");
                  }}
                >
                  Manage Projects
                </button>
                <button
                  onClick={() => {
                    close();
                    x.setPanel("save");
                  }}
                >
                  Saved Views
                </button>
                <button
                  onClick={() => {
                    close();
                    x.setPanel("rules");
                  }}
                >
                  Path Rules
                </button>
                <button onClick={() => settings()}>Index &amp; Data Health</button>
                <button onClick={() => settings()}>Preferences</button>
                <button
                  onClick={() => {
                    close();
                    x.setPanel("palette");
                  }}
                >
                  Command palette
                </button>
                <button onClick={() => settings(true)}>About</button>
              </div>
            </Show>
          </div>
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
      <Show when={finding() === x.view() && !x.selected()}>
        <PageFind close={() => setFinding(null)} />
      </Show>
      <Show when={problem()}>
        <div role="alert" class={ui.error}>
          {problem()}
        </div>
      </Show>
    </>
  );
}

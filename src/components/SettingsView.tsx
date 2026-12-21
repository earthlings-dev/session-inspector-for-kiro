import { ArrowUpCircle, Download, LoaderCircle, Settings, SlidersHorizontal, Terminal } from "@lucide/solid";
import { Show } from "solid-js";
import { IndexPanel } from "./IndexPanel";
import { Toggle } from "./Toggle";
import { useApplication } from "../lib/application";
import { useInspector } from "../lib/inspector";
import { count } from "../lib/scope";
import { isDesktop } from "../lib/api";
import * as s from "../styles/tools.css.ts";
import * as ui from "../styles/base.css.ts";

export function SettingsView() {
  const x = useInspector();
  const rows = () => x.scope().rows;
  const { settings, updater } = useApplication();
  const busy = () => updater.status() === "checking" || updater.installing();
  function updateLabel() {
    if (!isDesktop()) return "Updates are only available in the desktop app.";
    switch (updater.status()) {
      case "available":
        return `Version ${updater.available()} is available.`;
      case "uptodate":
        return "You’re on the latest version.";
      case "checking":
        return "Checking for updates…";
      case "installing":
      case "downloading":
        return updater.description();
      case "error":
        return "Update failed.";
      default:
        return "Automatically checks on launch.";
    }
  }
  return (
    <div class={s.preferences}>
      <header>
        <h2 class={ui.title}>
          <Settings size={18} /> Settings
        </h2>
        <p class={ui.subtitle}>Preferences are stored locally on this machine.</p>
      </header>
      <section class={s.field}>
        <h3>Index &amp; Data Health</h3>
        <IndexPanel details />
        <p>Last check · {x.last() ? new Date(x.last()).toLocaleTimeString() : "Waiting"}</p>
        <div class="pairs">
          <span>{count(x.data().workspaces.reduce((n, w) => n + w.sessions.length, 0))} discovered</span>
          <span>{count(x.stats()?.sessionCount)} indexed</span>
          <span>{count(x.stats()?.archivedCount)} archived</span>
          <span>{count(x.invalid())} unreadable headers</span>
          <span>
            {count([...x.data().measurements.values()].reduce((n, m) => n + m.facts.unreadable, 0))}{" "}
            interrupted or unreadable records
          </span>
          <span>
            {count(rows().filter((r) => r.permission === "Unknown").length)} unknown permissions in scope
          </span>
          <Show when={x.hasTokens()}>
            <span>{count(rows().filter((r) => r.tokens == null).length)} missing token totals in scope</span>
            <span>{count(rows().filter((r) => r.estimated).length)} estimated token counts in scope</span>
          </Show>
        </div>
        <p class="muted">
          Detected sources · {[...new Set(x.data().workspaces.map((w) => w.source))].join(", ") || "None"} ·
          Last index write{" "}
          {x.stats()?.lastIndexedAt ? new Date(x.stats()!.lastIndexedAt!).toLocaleString() : "pending"}
        </p>
        <div class="pills">
          <button class="control" disabled={x.pending()} onClick={() => void x.refresh(true)}>
            Refresh
          </button>
          <button class="control" disabled={x.indexing()} onClick={() => void x.reindex()}>
            Update search index
          </button>
          <button
            class="control"
            disabled={x.indexing()}
            onClick={() => {
              if (window.confirm("Rebuilding permanently drops archived search results. Continue?"))
                void x.reindex(true);
            }}
          >
            Rebuild index
          </button>
          <button class="link" onClick={() => x.navigate("projects")}>
            Manage projects
          </button>
        </div>
      </section>
      <section class={s.field}>
        <h3 class={ui.sectionTitle}>Display</h3>
        <div class={s.setting}>
          <SlidersHorizontal size={15} />
          <div class={s.description}>
            Show non-unified sessions
            <p class={s.detail}>Changes the global session format filter.</p>
          </div>
          <Toggle
            checked={x.filters().source !== "unified"}
            onChange={(value) => {
              settings.setShowNonUnified(value);
              x.filter({ source: value ? "" : "unified" });
            }}
            label="Show non-unified sessions"
          />
        </div>
      </section>
      <section class={s.field}>
        <h3 class={ui.sectionTitle}>kiro-cli</h3>
        <label for="kiro-cli-path">
          <Terminal size={14} /> Binary path
        </label>
        <input
          id="kiro-cli-path"
          type="text"
          value={settings.kiroCliPath()}
          onInput={(e) => settings.setKiroCliPath(e.currentTarget.value)}
          placeholder="kiro-cli"
          spellcheck={false}
          class={ui.input}
        />
        <p class={s.detail}>
          Used for resume commands and analyses. Leave empty to search your <code>PATH</code> and the local
          Kiro installation.
        </p>
      </section>
      <section class={s.field}>
        <h3 id="about" class={ui.sectionTitle}>
          About &amp; updates
        </h3>
        <div class={s.setting}>
          <ArrowUpCircle size={15} />
          <div class={s.description}>
            Current version {updater.version() && `v${updater.version()}`}
            <p class={s.detail}>{updateLabel()}</p>
          </div>
          {isDesktop() &&
            (updater.status() === "available" ? (
              <button class={ui.action({ intent: "primary" })} onClick={updater.install}>
                <Download size={13} /> Install &amp; restart
              </button>
            ) : (
              <button class={ui.action()} disabled={busy()} onClick={() => updater.check()}>
                {busy() && <LoaderCircle size={13} class={ui.spinner} />} Check for updates
              </button>
            ))}
        </div>
        <Show when={updater.error()}>
          <p role="alert" class={ui.error}>
            {updater.error()}
          </p>
        </Show>
      </section>
    </div>
  );
}

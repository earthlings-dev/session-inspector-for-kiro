import { ArrowUpCircle, Download, LoaderCircle, Settings, SlidersHorizontal, Terminal } from "@lucide/solid";
import { Show } from "solid-js";
import { Toggle } from "./Toggle";
import { useApplication } from "../lib/application";
import { isDesktop } from "../lib/api";
import * as s from "../styles/tools.css.ts";
import * as ui from "../styles/base.css.ts";

export function SettingsView() {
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
        <h3 class={ui.sectionTitle}>Display</h3>
        <div class={s.setting}>
          <SlidersHorizontal size={15} />
          <div class={s.description}>
            Show non-unified sessions
            <p class={s.detail}>Turn this off to show only Unified sessions in the sidebar and dashboards.</p>
          </div>
          <Toggle
            checked={settings.showNonUnified()}
            onChange={settings.setShowNonUnified}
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
        <h3 class={ui.sectionTitle}>Updates</h3>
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

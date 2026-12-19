import { ArrowUpCircle, Download, LoaderCircle, X } from "@lucide/solid";
import { createSignal, Show } from "solid-js";
import { useApplication } from "../lib/application";
import * as s from "../styles/shell.css.ts";
import * as ui from "../styles/base.css.ts";

export function UpdateBanner() {
  const { updater } = useApplication();
  const [dismissed, dismiss] = createSignal(false);
  return (
    <Show when={updater.installing() || (updater.status() === "available" && !dismissed())}>
      <div class={s.banner}>
        <ArrowUpCircle size={16} />
        {updater.installing() ? (
          <span class={s.announcement}>
            <LoaderCircle size={14} class={ui.spinner} />
            {updater.description()}
          </span>
        ) : (
          <>
            <span class={s.announcement}>
              A new version <strong>v{updater.available()}</strong> is available.
            </span>
            <button class={ui.action({ intent: "primary" })} onClick={updater.install}>
              <Download size={13} /> Install &amp; restart
            </button>
            <button
              class={ui.action({ intent: "subtle" })}
              aria-label="Dismiss"
              onClick={() => dismiss(true)}
            >
              <X size={14} />
            </button>
          </>
        )}
      </div>
    </Show>
  );
}

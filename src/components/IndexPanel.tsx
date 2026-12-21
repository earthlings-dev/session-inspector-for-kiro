/** Render committed progress for the titlebar and data health screen. Reading status never starts work. */
import { For, Show } from "solid-js";
import { useInspector } from "../lib/inspector";
import { count } from "../lib/scope";
import { formatDuration } from "../lib/format";

/** The detailed version includes run history and stage timing. */
export function IndexPanel(props: { details?: boolean; close?: () => void }) {
  const x = useInspector();
  const rate = () => {
    const r = x.progress();
    return r && r.elapsedMs && r.done ? (r.done * 1000) / r.elapsedMs : null;
  };
  return (
    <div class="stack indexPanel">
      <header class="between">
        <strong>Search index</strong>
        <span>{x.progress()?.paused ? "Paused" : x.progress()?.phase || "Waiting"}</span>
      </header>
      <Show when={x.progress()}>
        {(r) => (
          <>
            <Show when={r().total}>
              <progress value={r().done} max={r().total} aria-label="Sessions checked" />
            </Show>
            <div class="pairs">
              <span>
                {count(r().done)} / {count(r().total)} checked
              </span>
              <span>{count(r().pending)} pending</span>
              <span>{count(r().messages)} messages written</span>
              <span>{count(x.stats()?.messageCount)} in index</span>
              <span>{count(r().unchanged)} unchanged</span>
              <span>
                {count(r().added)} new · {count(r().updated)} updated
              </span>
              <span class={r().failed ? "bad" : ""}>{r().failed} failed</span>
              <span>{r().readers} readers used</span>
              <span>{count(rate())} sessions/s</span>
              <span>{formatDuration(r().elapsedMs)} elapsed</span>
              <span>
                {rate() && r().active && !r().paused
                  ? formatDuration(Math.round(((r().total - r().done) * 1000) / rate()!)) + " remaining"
                  : "—"}
              </span>
              <Show when={r().migrated}>
                <span>{count(r().migrated)} rows migrated</span>
              </Show>
            </div>
            <span class="muted">
              Last write ·{" "}
              {x.stats()?.lastIndexedAt ? new Date(x.stats()!.lastIndexedAt!).toLocaleString() : "Pending"}
            </span>
            <div class="pills">
              <button class="control" onClick={() => void x.readStatus(!r().paused)}>
                {r().paused ? "Resume" : "Pause"}
              </button>
              <button class="control" disabled={!r().failed} onClick={() => void x.reindex(false, true)}>
                Retry failed
              </button>
              {!props.details && (
                <button
                  class="link"
                  onClick={() => {
                    props.close?.();
                    x.navigate("settings");
                  }}
                >
                  Details
                </button>
              )}
            </div>
            <Show when={props.details}>
              <p>
                {count(r().databaseBytes / 1048576)} MiB database · {count(r().bytes)} bytes read ·{" "}
                {x.watching() ? "Native file notifications" : "Adaptive polling"}
              </p>
              <p class="muted">
                Discovery {r().discoveryMs} ms · Readers {r().readMs} ms combined · Writer {r().writeMs} ms ·
                Waiting {r().waitMs} ms
              </p>
              <For each={r().errors}>{(err) => <span class="bad pathText">{err}</span>}</For>
              <details>
                <summary>Recent passes ({x.runs().length})</summary>
                <For each={x.runs()}>
                  {(run) => (
                    <div class="muted">
                      {new Date(run.startedAt).toLocaleTimeString()} · {run.phase} · {run.done} checked ·{" "}
                      {run.failed} failed · {run.elapsedMs} ms
                      <For each={run.errors}>{(err) => <div class="bad">{err}</div>}</For>
                    </div>
                  )}
                </For>
              </details>
            </Show>
          </>
        )}
      </Show>
    </div>
  );
}

/** Render committed progress for the titlebar and data health screen. Reading status never starts work. */
import { createSignal, For, Show } from "solid-js";
import { invoke } from "@tauri-apps/api/core";
import { message } from "../lib/application";
import { useInspector } from "../lib/inspector";
import { count } from "../lib/scope";
import { formatDuration } from "../lib/format";

interface Candidate {
  id: string;
  key: string;
  source: string;
  metadata: string;
  transcript: string;
  hasTranscript: boolean;
  pruned: boolean;
  reason: string;
}
interface Review {
  items: Candidate[];
  completed: string[];
  issues: string[];
}
type Action = "prune" | "restore" | "delete";
const labels = { prune: "Prune", restore: "Restore", delete: "Delete permanently" };

/** File management is a separate, explicit operation on an idle index. */
function Recovery() {
  const x = useInspector();
  const [items, setItems] = createSignal<Candidate[]>();
  const [chosen, setChosen] = createSignal(new Set<string>());
  const [busy, setBusy] = createSignal(false);
  const [issues, setIssues] = createSignal<string[]>([]);
  const [notice, setNotice] = createSignal("");
  const [confirming, setConfirming] = createSignal<Action>();
  const [confirmation, setConfirmation] = createSignal("");
  const disabled = () => busy() || x.indexing();
  const selected = () => items()?.filter((item) => chosen().has(item.key)) ?? [];
  function reset() {
    setConfirmation("");
    setConfirming(undefined);
  }
  async function manage(action?: Action) {
    if (disabled()) return;
    setBusy(true);
    setIssues([]);
    setNotice("");
    try {
      const report = action
        ? await invoke<Review>("manage_failed_sessions", { action, keys: [...chosen()] })
        : await invoke<Review>("review_sessions");
      if (action) {
        setNotice(labels[action] + " · " + count(report.completed.length) + " completed");
        setItems(undefined);
        await x.refresh(true);
      } else {
        setItems(report.items);
      }
      setIssues(report.issues);
      setChosen(new Set<string>());
    } catch (error) {
      setIssues([message(error)]);
    } finally {
      reset();
      setBusy(false);
    }
  }
  return (
    <div class="stack recovery">
      <div class="between">
        <strong>Failed and pruned sessions</strong>
        <button class="control" disabled={disabled()} onClick={() => void manage()}>
          {busy() ? "Working…" : items() ? "Review again" : "Review files"}
        </button>
      </div>
      <small class="muted">
        {x.indexing() ? "Review is available when indexing finishes." :
          "Retry failed reads first. A rebuild finds any remaining metadata even if the transcript is missing."}
      </small>
      <Show when={notice()}><span role="status">{notice()}</span></Show>
      <For each={issues()}>{(issue) => <span role="alert" class="bad pathText">{issue}</span>}</For>
      <Show when={items()}>
        {(list) => (
          <Show when={list().length} fallback={<span>No eligible files.</span>}>
            <Show when={!confirming()}>
              <div class="pills">
                <For each={[false, true]}>{(pruned) => (
                  <button class="link" disabled={disabled() || !list().some((v) => v.pruned === pruned)}
                    onClick={() => setChosen(new Set(list().filter((v) => v.pruned === pruned).map((v) => v.key)))}>
                    {pruned ? "Select pruned" : "Select failed"}
                  </button>
                )}</For>
                <button class="quiet" onClick={() => setChosen(new Set<string>())}>Clear</button>
              </div>
            </Show>
            <div class="pathList">
              <For each={confirming() ? selected() : list()}>{(item) => (
                <label class="line">
                  <input type="checkbox" checked={chosen().has(item.key)} disabled={disabled() || !!confirming()}
                    onChange={(e) => {
                      const next = new Set(chosen());
                      if (e.currentTarget.checked) next.add(item.key);
                      else next.delete(item.key);
                      setChosen(next);
                    }} />
                  <span>
                    <strong>{item.pruned ? "Pruned" : "Failed"} · {item.id}</strong>
                    <small>{item.reason}</small>
                    <small>{item.source === "ide" && !item.pruned ? "Shared metadata · selected row only" : "Metadata"} · {item.metadata}</small>
                    <small>{item.hasTranscript ? "Transcript" : "Missing transcript"} · {item.transcript}</small>
                  </span>
                </label>
              )}</For>
            </div>
            <Show when={confirming()} fallback={
              <div class="pills">
                <span>{count(chosen().size)} selected</span>
                <For each={["prune", "restore", "delete"] as const}>{(action) => (
                  <button class={action === "delete" ? "control bad" : "control"}
                    disabled={disabled() || !chosen().size || (action !== "delete" && selected().some((item) => item.pruned !== (action === "restore")))}
                    onClick={() => setConfirming(action)}>{labels[action]}…</button>
                )}</For>
              </div>
            }>
              {(action) => (
                <div class="stack">
                  <p>{action() === "delete"
                    ? "Permanently delete the listed metadata, any remaining transcripts, and indexed copies. This cannot be undone."
                    : action() === "restore" ? "Return the selected files to Kiro. Missing logs can cause indexing errors again."
                    : "Move the selected metadata and remaining transcripts out of Kiro discovery and clear their indexed copies. You can restore them here."}</p>
                  <Show when={action() === "delete"}>
                    <label>Type DELETE to confirm <input aria-label="Confirm permanent deletion" class="control"
                      value={confirmation()} onInput={(e) => setConfirmation(e.currentTarget.value)} /></label>
                  </Show>
                  <div class="pills">
                    <button class="control" disabled={busy()} onClick={reset}>Cancel</button>
                    <button class={action() === "delete" ? "control bad" : "primary"}
                      disabled={disabled() || (action() === "delete" && confirmation() !== "DELETE")}
                      onClick={() => void manage(action())}>{labels[action()]} · {count(chosen().size)}</button>
                  </div>
                </div>
              )}
            </Show>
          </Show>
        )}
      </Show>
    </div>
  );
}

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
              <span class={r().failed ? "bad" : ""}>{count(r().failed)} failed</span>
              <span>{count(r().readers)} readers used</span>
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
                {r().active && !r().databaseBytes ? "Database size pending" : count(r().databaseBytes / 1048576) + " MiB database"} · {count(r().bytes)} bytes read ·{" "}
                {x.watching() ? "Native file notifications" : "Adaptive polling"}
              </p>
              <p class="muted">
                Discovery {count(r().discoveryMs)} ms · Readers {count(r().readMs)} ms combined · Writer {count(r().writeMs)} ms ·
                Waiting {count(r().waitMs)} ms
              </p>
              <For each={r().errors}>{(err) => <span class="bad pathText">{err}</span>}</For>
              <details>
                <summary>Recent passes ({count(x.runs().length)})</summary>
                <For each={x.runs()}>
                  {(run) => (
                    <div class="muted">
                      {new Date(run.startedAt).toLocaleTimeString()} · {run.phase} · {count(run.done)} checked ·{" "}
                      {count(run.failed)} failed · {count(run.elapsedMs)} ms
                      <For each={run.errors}>{(err) => <div class="bad">{err}</div>}</For>
                    </div>
                  )}
                </For>
              </details>
              <Recovery />
            </Show>
          </>
        )}
      </Show>
    </div>
  );
}

import { createEffect, createSignal, For, Show } from "solid-js";
import { History, ExternalLink, LoaderCircle, RefreshCw, Trash2 } from "@lucide/solid";
import { message } from "../lib/application";
import { count } from "../lib/format";
import { useLatestRequest } from "../lib/useLatestRequest";
import * as s from "../styles/tools.css.ts";
import * as ui from "../styles/base.css.ts";
import { listAnalyses, openAnalysis, deleteAnalysis, isDesktop, type AnalysisRecord } from "../lib/api";

const WINDOW_LABEL: Record<string, string> = {
  day: "Last day",
  week: "Last week",
  month: "Last month",
};

function formatDate(ms: number): string {
  try {
    return new Date(ms).toLocaleString(undefined, {
      year: "numeric",
      month: "short",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return new Date(ms).toISOString();
  }
}

function formatBytes(n: number): string {
  if (n < 1024) return count(n) + " B";
  if (n < 1024 * 1024) return count(n / 1024) + " KB";
  return count(n / (1024 * 1024)) + " MB";
}

export function AnalysesView(props: { reloadKey: string | undefined }) {
  const [items, setItems] = createSignal<AnalysisRecord[]>([]);
  const [loading, setLoading] = createSignal(false);
  const [busy, setBusy] = createSignal("");
  const [error, setError] = createSignal("");
  const request = useLatestRequest();

  function refresh() {
    if (!isDesktop()) return;
    setLoading(true);
    setError("");
    void request.run(listAnalyses, setItems, setError, () => setLoading(false));
  }
  createEffect(() => props.reloadKey ?? "", refresh);

  async function act(id: string, remove = false) {
    setError("");
    setBusy(id);
    try {
      if (remove) {
        await deleteAnalysis(id);
        request.invalidate();
        setLoading(false);
        setItems((records) => records.filter((record) => record.id !== id));
      } else {
        await openAnalysis(id);
      }
    } catch (cause) {
      setError(message(cause));
    } finally {
      setBusy("");
    }
  }

  return (
    <section class={s.history}>
      <header class={ui.sectionHeader}>
        <h3 class={ui.sectionTitle}>
          <History size={15} /> Past Analyses
        </h3>
        <button class={ui.action()} onClick={refresh} disabled={!isDesktop() || loading()}>
          <RefreshCw size={12} /> Refresh
        </button>
      </header>
      <Show when={error()}>
        <div role="alert" class={ui.error}>
          {error()}
        </div>
      </Show>
      <For
        each={items()}
        fallback={
          <div class={ui.empty}>
            {loading()
              ? "Loading…"
              : isDesktop()
                ? "No analyses yet. Run one above."
                : "History is available in the desktop app."}
          </div>
        }
      >
        {(record) => (
          <div class={s.report}>
            <div class={s.description}>
              <strong>{WINDOW_LABEL[record.window as keyof typeof WINDOW_LABEL] ?? record.window}</strong>{" "}
              <span class={s.voice}>{record.voice}</span>
              <p class={s.detail}>
                {formatDate(record.createdAt)} · {formatBytes(record.reportBytes)}
              </p>
            </div>
            <button
              class={ui.action({ intent: "primary" })}
              disabled={!!busy()}
              onClick={() => act(record.id)}
            >
              <ExternalLink size={13} /> Open
            </button>
            <button
              class={ui.action({ intent: "danger" })}
              disabled={!!busy()}
              title="Delete analysis"
              aria-label="Delete analysis"
              onClick={() => act(record.id, true)}
            >
              {busy() === record.id ? <LoaderCircle class={ui.spinner} size={14} /> : <Trash2 size={14} />}
            </button>
          </div>
        )}
      </For>
    </section>
  );
}

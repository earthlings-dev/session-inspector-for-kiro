import {
  Sparkles,
  Play,
  TriangleAlert,
  LoaderCircle,
  Calendar,
  ExternalLink,
  CircleCheck,
} from "@lucide/solid";
import { createSignal, Show } from "solid-js";
import { isDesktop, openAnalysis } from "../lib/api";
import { useApplication, message, type AnalysisVoice } from "../lib/application";
import { AnalysesView } from "./AnalysesView";
import * as s from "../styles/tools.css.ts";
import * as ui from "../styles/base.css.ts";

import { useInspector } from "../lib/inspector";
import { rangeLabel, count } from "../lib/scope";
import { Tools } from "./Dashboard";

const VOICES: { value: AnalysisVoice; label: string }[] = [
  { value: "default", label: "Direct & encouraging" },
  { value: "blunt", label: "Blunt / no praise" },
  { value: "neutral", label: "Neutral / analytical" },
];

export function AnalyzeView() {
  const x = useInspector();
  const live = () => x.scope().rows.filter((r) => !r.archived);
  const label = () => rangeLabel(x.scope().range) + " · " + count(live().length) + " sessions";
  const { analysis } = useApplication();
  const [openError, setOpenError] = createSignal("");
  const [opened, setOpened] = createSignal("");
  async function open(id: string) {
    setOpenError("");
    try {
      await openAnalysis(id);
      setOpened(id);
    } catch (error) {
      setOpenError(message(error));
    }
  }
  return (
    <div class={ui.page}>
      <header>
        <h2 class={ui.title}>
          <Sparkles size={18} /> Analyze Sessions
        </h2>
        <p class={ui.subtitle}>
          Kiro CLI uses its model service to create a local HTML report. It receives usage and tool statistics
          and can request your prompts through MCP. Raw tool inputs and outputs stay local. Analysis may use
          credits.
        </p>
      </header>
      <section class={s.field}>
        <h3 class={ui.sectionTitle}>
          <Calendar size={13} /> {analysis.running() ? analysis.scope() : label()}
        </h3>
        <p class="muted">
          The global filters select sessions for this report. Archived snippets stay out of reports.{" "}
          {x.hasTokens() ? count(x.scope().stats.tokens) + " tokens · " : ""}{count(x.scope().stats.credits)} credits.
        </p>
        <h3 class={ui.sectionTitle}>Voice</h3>
        <div class={s.choices}>
          {VOICES.map((option) => (
            <button
              class={s.choice}
              disabled={analysis.running()}
              aria-pressed={analysis.voice() === option.value ? "true" : "false"}
              onClick={() => analysis.setVoice(option.value)}
            >
              {option.label}
            </button>
          ))}
        </div>
        <button
          class={ui.action({ intent: "primary" })}
          disabled={analysis.running() || !isDesktop() || !live().length}
          onClick={() =>
            void analysis.run({
              ...x.scope().range,
              to: Math.min(x.scope().range.to, Date.now() + 1),
              label: label(),
              sessions: Object.fromEntries(live().map((r) => [r.id, r.workspaceId])),
              hiddenResults: x.hiddenResults(),
            })
          }
        >
          {analysis.running() ? (
            <>
              <LoaderCircle size={16} class={ui.spinner} /> Analyzing…{" "}
              {Math.max(0, Math.floor((x.now() - analysis.started()) / 1000))}s
            </>
          ) : (
            <>
              <Play size={16} /> Run analysis
            </>
          )}
        </button>
        {!isDesktop() && (
          <p class={ui.warning}>
            <TriangleAlert size={14} /> Analysis requires the desktop app and Kiro CLI.
          </p>
        )}
      </section>
      <Show when={analysis.error()}>
        <div class={ui.error} role="alert">
          Analysis failed<p>{analysis.error()}</p>
        </div>
      </Show>
      <Show when={analysis.result()} keyed>
        {(record) => (
          <Show when={record.id !== opened()}>
            <div class={s.ready}>
              <CircleCheck size={16} /> Report ready
              <button class={ui.action({ intent: "primary" })} onClick={() => open(record.id)}>
                <ExternalLink size={14} /> Open report in browser
              </button>
              <Show when={openError()}>
                <p class={ui.error}>{openError()}</p>
              </Show>
            </div>
          </Show>
        )}
      </Show>
      <Tools />
      <AnalysesView reloadKey={(analysis.result()?.id ?? "") + "-" + x.analysesVersion()} />
    </div>
  );
}

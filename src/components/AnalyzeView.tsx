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
import { useApplication, message, type AnalysisWindow, type AnalysisVoice } from "../lib/application";
import { AnalysesView } from "./AnalysesView";
import * as s from "../styles/tools.css.ts";
import * as ui from "../styles/base.css.ts";

const WINDOWS: { value: AnalysisWindow; label: string; hint: string }[] = [
  { value: "day", label: "Last Day", hint: "24h" },
  { value: "week", label: "Last Week", hint: "7d" },
  { value: "month", label: "Last Month", hint: "30d" },
];

const VOICES: { value: AnalysisVoice; label: string }[] = [
  { value: "default", label: "Direct & encouraging" },
  { value: "blunt", label: "Blunt / no praise" },
  { value: "neutral", label: "Neutral / analytical" },
];

export function AnalyzeView() {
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
          <Calendar size={13} /> Time window
        </h3>
        <div class={s.choices}>
          {WINDOWS.map((option) => (
            <button
              class={s.choice}
              disabled={analysis.running()}
              aria-pressed={analysis.period() === option.value ? "true" : "false"}
              onClick={() => analysis.setPeriod(option.value)}
            >
              {option.label} <small>{option.hint}</small>
            </button>
          ))}
        </div>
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
          disabled={analysis.running() || !isDesktop()}
          onClick={analysis.run}
        >
          {analysis.running() ? (
            <>
              <LoaderCircle size={16} class={ui.spinner} /> Analyzing…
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
      <AnalysesView reloadKey={analysis.result()?.id} />
    </div>
  );
}

import { Check, Circle, CircleSlash, LoaderCircle, X } from "@lucide/solid";
import { isCompleted } from "../lib/workflow";
import * as ui from "../styles/base.css.ts";

export function WorkflowStatusIcon(props: { status: string | null; size?: number }) {
  const size = () => props.size ?? 12;
  const glyph = () => {
    if (isCompleted(props.status)) return <Check size={size()} class={ui.sourceText.cli} />;
    switch (props.status) {
      case "running":
      case "in_progress":
        return <LoaderCircle size={size()} class={ui.spinner} />;
      case "failed":
      case "error":
        return <X size={size()} class={ui.failure} />;
      case "cancelled":
      case "canceled":
      case "stopped":
      case "aborted":
      case "skipped":
        return <CircleSlash size={size()} />;
      default:
        return <Circle size={Math.max(size() - 3, 6)} />;
    }
  };
  return <span title={props.status ?? undefined}>{glyph()}</span>;
}

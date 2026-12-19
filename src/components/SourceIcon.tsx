import { Terminal, MonitorDot, GitMerge, MessagesSquare } from "@lucide/solid";
import { useApplication } from "../lib/application";
import type { Source } from "../lib/source";
import { sourceText } from "../styles/base.css.ts";

export function SourceIcon(props: { source: Source; size?: number }) {
  const { settings } = useApplication();
  const icon = () =>
    props.source === "cli"
      ? Terminal
      : props.source === "ide"
        ? MonitorDot
        : settings.showNonUnified()
          ? GitMerge
          : MessagesSquare;
  return (
    <>
      {(() => {
        const Icon = icon();
        return <Icon size={props.size ?? 14} class={sourceText[props.source]} />;
      })()}
    </>
  );
}

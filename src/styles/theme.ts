import { createGlobalThemeContract } from "@vanilla-extract/css";

export const colors = {
  canvas: "#0a0a0f",
  panel: "#12121a",
  surface: "#1a1a2e",
  line: "#27272a",
  text: "#e4e4e7",
  muted: "#a1a1aa",
  accent: "#818cf8",
  primary: "#6366f1",
  hover: "#4f46e5",
  positive: "#34d399",
  critical: "#f87171",
  warning: "#fbbf24",
  violet: "#a78bfa",
  lavender: "#c4b5fd",
  mint: "#6ee7b7",
  sky: "#60a5fa",
};
export const tone = createGlobalThemeContract(colors, (_, path) => `kiro-${path.join("-")}`);
export const line = `1px solid ${tone.line}`;
export const surface = { background: tone.panel, border: line, borderRadius: 8, padding: 16 };
export const caption = { color: tone.muted, fontSize: 12 };
export const ellipsis = { overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" } as const;
export const prose = { whiteSpace: "pre-wrap", overflowWrap: "anywhere" } as const;
export const mono = "ui-monospace, SFMono-Regular, Consolas, monospace";
export const row = { display: "flex", alignItems: "center", gap: 8 };
export const heading = { ...row, justifyContent: "space-between" };
export const stack = { display: "flex", flexDirection: "column" } as const;
export const control = {
  ...row,
  display: "inline-flex",
  justifyContent: "center",
  gap: 6,
  borderRadius: 6,
  fontSize: 12,
  fontWeight: 500,
  padding: "6px 12px",
  transition: "background .15s, color .15s",
};
export const accents = { ide: tone.accent, cli: tone.positive, unified: tone.violet };
export const tint = (color: string, percent = 14) => `color-mix(in srgb, ${color} ${percent}%, transparent)`;

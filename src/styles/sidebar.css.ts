import { style, styleVariants } from "@vanilla-extract/css";
import { recipe } from "@vanilla-extract/recipes";
import { accents, caption, ellipsis, line, row, stack, tint, tone } from "./theme";

export const sidebar = style({
  ...stack,
  width: 320,
  minWidth: 230,
  height: "100%",
  borderRight: line,
  background: tone.panel,
});
export const header = style({ ...stack, gap: 6, padding: 16, borderBottom: line });
export const title = style({
  fontSize: 14,
  fontWeight: 600,
  letterSpacing: ".04em",
  textTransform: "uppercase",
  color: tone.accent,
});
export const counts = style({ ...caption, ...row, flexWrap: "wrap" });
export const filters = style({ ...row, gap: 4, padding: 8, borderBottom: line, flexWrap: "wrap" });
export const list = style({ flex: 1, padding: 8, overflowY: "auto" });
export const project = recipe({
  base: { ...row, padding: "6px 8px", borderRadius: 6, fontSize: 14, ":hover": { background: tone.surface } },
  variants: { selected: { true: { background: tone.surface } } },
});
export const projectLink = style({ ...row, minWidth: 0, flex: 1, textAlign: "left" });
export const disclosure = recipe({
  base: { transition: "transform .15s", color: tone.muted },
  variants: { open: { true: { transform: "rotate(90deg)" } } },
});
export const tree = style({ borderLeft: line, paddingLeft: 8, marginLeft: 15, marginTop: 2 });
const entry = {
  ...row,
  width: "100%",
  textAlign: "left",
  fontSize: 12,
  padding: "6px 8px",
  borderRadius: 6,
  color: tone.muted,
} as const;
export const item = style({ ...entry, ":hover": { background: tone.surface } });
export const selected = styleVariants(accents, (color) => ({ ...entry, background: tint(color), color }));
export const label = style({ ...ellipsis, flex: 1 });
export const number = style({ ...caption, fontVariantNumeric: "tabular-nums", fontSize: 11 });
export const step = style({ ...ellipsis, display: "block", opacity: 0.75, fontSize: 10 });
export const sources = style({ ...row, gap: 3 });

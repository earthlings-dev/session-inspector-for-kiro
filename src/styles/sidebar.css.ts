import { style, styleVariants } from "@vanilla-extract/css";
import { recipe } from "@vanilla-extract/recipes";
import { accents, caption, ellipsis, line, row, tint, tone } from "./theme";

export const list = style({ flex: 1, padding: 8, overflowY: "auto" });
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

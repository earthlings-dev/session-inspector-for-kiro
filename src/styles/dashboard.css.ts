import { createVar, style, styleVariants } from "@vanilla-extract/css";
import { accents, caption, ellipsis, heading, row, stack, surface, tint, tone } from "./theme";

export const metrics = style({
  display: "grid",
  gap: 10,
  gridTemplateColumns: "repeat(auto-fit, minmax(112px, 1fr))",
});
export const metric = style({ ...surface, ...stack, gap: 6, padding: 13, minWidth: 0 });
export const label = style({ ...caption, ...row, gap: 5 });
export const number = style({ fontSize: 19, fontVariantNumeric: "tabular-nums", letterSpacing: "-.3px" });
export const groups = style({
  display: "grid",
  gridTemplateColumns: "repeat(auto-fit, minmax(205px, 1fr))",
  gap: 14,
});
export const source = styleVariants(accents, (color) => ({
  ...surface,
  ...stack,
  gap: 10,
  background: tint(color, 6),
  borderColor: tint(color, 30),
}));
export const breakdown = style({
  ...row,
  justifyContent: "space-around",
  textAlign: "center",
  flexWrap: "wrap",
});
export const annotation = style({ ...caption, display: "block" });
export const chart = style({ ...surface, ...stack, gap: 12, minWidth: 0 });
export const legend = style({ ...caption, ...row, gap: 12 });
export const daily = style({ display: "flex", gap: 3, alignItems: "end", height: 148 });
export const day = style({
  ...stack,
  alignItems: "stretch",
  minWidth: 0,
  flex: 1,
  gap: 5,
  textAlign: "center",
  ...caption,
  fontSize: 10,
});
export const barHeight = createVar();
export const bars = style({
  ...stack,
  flexDirection: "column-reverse",
  height: barHeight,
  overflow: "hidden",
  borderRadius: "4px 4px 0 0",
  opacity: 0.85,
  ":hover": { opacity: 1 },
});
export const week = style({ ...row, ...caption, fontVariantNumeric: "tabular-nums" });
export const track = style({
  flex: 1,
  display: "flex",
  background: tone.surface,
  height: 10,
  borderRadius: 4,
  overflow: "hidden",
});
export const share = createVar();
export const weekly = styleVariants(accents, (color) => ({ width: share, background: color }));
export const dailyPart = styleVariants(accents, (color) => ({ height: share, background: color }));
export const ratio = style({ width: share, background: tone.primary, borderRadius: 3 });
export const distribution = style({ ...stack, gap: 5 });
export const summary = style({ ...heading, fontSize: 12, fontVariantNumeric: "tabular-nums" });
export const project = style({ ...row, fontSize: 13 });
export const name = style({ ...ellipsis, flex: 1 });
export const amount = style({ width: 80, textAlign: "right", fontVariantNumeric: "tabular-nums" });
export const calendar = style({ display: "flex", gap: 3, overflowX: "auto", paddingBottom: 4 });
export const column = style({ ...stack, gap: 3, flexShrink: 0 });
export const dayLabel = style({ ...caption, fontSize: 10, width: 32, height: 10, lineHeight: "10px" });
const square = { height: 10, width: 10, borderRadius: 2 };
export const space = style(square);
export const level = [tone.surface, "#064e3b", "#047857", "#10b981", "#34d399"].map((color) =>
  style({ ...square, background: color }),
);

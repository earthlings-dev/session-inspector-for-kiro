import { createVar, style, styleVariants } from "@vanilla-extract/css";
import { recipe } from "@vanilla-extract/recipes";
import { accents, caption, ellipsis, line, mono, prose, row, stack, surface, tint, tone } from "./theme";

export const split = style({ display: "flex", height: "100%" });
export const scroll = style({ flex: 1, overflowY: "auto", minWidth: 0 });
export const transcript = style({ ...stack, gap: 20, padding: "16px 22px", width: "100%", minWidth: 0 });
export const paneWidth = createVar();
export const pane = style({
  ...stack,
  background: tone.panel,
  width: paneWidth,
  maxWidth: "65%",
  minWidth: 220,
});
export const handle = style({
  width: 5,
  background: tone.line,
  cursor: "col-resize",
  touchAction: "none",
  ":hover": { background: tone.primary },
});
export const paneHeader = style({ ...stack, gap: 8, padding: 16, borderBottom: line });
export const prompt = style({
  ...caption,
  ...prose,
  maxHeight: 96,
  overflowY: "auto",
  padding: 8,
  background: tone.surface,
  borderRadius: 6,
});
export const title = style({ ...row, flexWrap: "wrap" });
export const metadata = style({ ...caption, ...row, flexWrap: "wrap", marginTop: 8, gap: 11 });
export const path = style({ ...caption, ...ellipsis, fontFamily: mono });
export const trail = style({
  ...row,
  ...caption,
  flexWrap: "wrap",
  background: tint(tone.violet, 8),
  borderRadius: 6,
  padding: 8,
});
export const label = style({ ...ellipsis, flex: 1, minWidth: 0 });
export const copy = style({ position: "relative" });
export const menu = style({
  ...surface,
  ...stack,
  padding: 4,
  position: "absolute",
  top: "100%",
  zIndex: 2,
  minWidth: 182,
  boxShadow: "0 6px 20px #0006",
});
export const messages = style({ ...stack, gap: 16 });
export const measuredHeight = createVar();
export const placeholder = style({ height: measuredHeight });
export const message = recipe({
  base: { ...surface, ...stack, gap: 7, fontSize: 14, lineHeight: 1.625 },
  variants: {
    author: {
      user: { background: tone.surface },
      cli: { background: tint(accents.cli, 5), borderColor: tint(accents.cli) },
      unified: { background: tint(accents.unified, 5), borderColor: tint(accents.unified) },
      ide: { background: tone.panel },
    },
  },
});
export const speaker = style({
  ...row,
  ...caption,
  fontWeight: 500,
  textTransform: "uppercase",
  letterSpacing: ".04em",
});
export const cost = style({ marginLeft: "auto", textTransform: "none", fontVariantNumeric: "tabular-nums" });
export const text = style(prose);
export const action = style({
  ...row,
  ...caption,
  minWidth: 0,
  width: "100%",
  textAlign: "left",
  fontFamily: mono,
  ":hover": { color: tone.text },
});
export const childLink = recipe({
  base: {
    ...row,
    color: tone.accent,
    padding: 6,
    borderRadius: 5,
    textAlign: "left",
    fontSize: 12,
    fontFamily: mono,
    width: "100%",
  },
  variants: {
    selected: {
      true: { background: tint(tone.primary, 22) },
      false: { ":hover": { background: tint(tone.primary, 10) } },
    },
  },
});
export const status = styleVariants(
  { Error: tone.critical, Pending: tone.warning, Success: tone.positive },
  (color) => ({ color, fontSize: 12 }),
);
export const details = style({
  ...stack,
  ...caption,
  gap: 8,
  margin: "5px 0 4px 18px",
  padding: 10,
  background: tone.surface,
  borderRadius: 5,
});
export const output = style({ ...prose, overflow: "auto", maxHeight: 384, fontSize: 12 });
export const stderr = style({ ...prose, color: tone.critical, overflow: "auto", maxHeight: 384 });

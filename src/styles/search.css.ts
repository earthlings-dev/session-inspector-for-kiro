import { globalStyle, style } from "@vanilla-extract/css";
import { caption, ellipsis, mono, prose, row, stack, surface, tint, tone } from "./theme";

export const toolbar = style({ ...row, flexWrap: "wrap", justifyContent: "space-between" });
export const controls = style({ ...row, ...caption, flexWrap: "wrap" });
export const query = style({ ...row, position: "relative" });
export const indicator = style({ position: "absolute", right: 12, color: tone.muted });
export const results = style({ ...stack, gap: 10 });
export const hit = style({
  ...surface,
  ...stack,
  gap: 6,
  textAlign: "left",
  width: "100%",
  selectors: { "&:enabled:hover": { borderColor: tone.primary }, "&:disabled": { opacity: 0.8 } },
});
export const heading = style({ ...row, width: "100%", fontSize: 14 });
export const title = style({ ...ellipsis, flex: 1, fontWeight: 600 });
export const path = style({ ...caption, ...ellipsis, fontFamily: mono, maxWidth: "100%" });
export const snippet = style({ ...prose, color: tone.text, fontSize: 13 });
export const role = style({ ...caption, textTransform: "uppercase", marginRight: 8, fontSize: 10 });
globalStyle(`${snippet} mark`, {
  background: tint(tone.primary, 36),
  color: tone.text,
  borderRadius: 3,
  padding: "0 2px",
});

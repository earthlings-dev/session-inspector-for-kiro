import { style } from "@vanilla-extract/css";
import { caption, control, heading, line, row, stack, surface, tint, tone } from "./theme";

export const preferences = style({ ...stack, maxWidth: 688, gap: 22, padding: 24, margin: "0 auto" });
export const field = style({ ...surface, ...stack, gap: 12, fontSize: 14 });
export const setting = style({ ...row, alignItems: "flex-start", gap: 12 });
export const description = style({ minWidth: 0, flex: 1 });
export const detail = style({ ...caption, marginTop: 3 });
export const choices = style({ display: "grid", gridTemplateColumns: "repeat(3, 1fr)", gap: 8 });
export const choice = style({
  ...control,
  border: line,
  color: tone.muted,
  padding: "9px 6px",
  ":hover": { color: tone.text },
  selectors: {
    '&[aria-pressed="true"]': {
      color: tone.accent,
      borderColor: tint(tone.primary, 55),
      background: tint(tone.primary),
    },
  },
});
export const report = style({ ...surface, ...heading, fontSize: 14, gap: 14 });
export const history = style({ ...stack, gap: 10 });
export const voice = style({
  ...caption,
  background: tone.surface,
  padding: "2px 6px",
  borderRadius: 4,
  textTransform: "uppercase",
  fontSize: 10,
});
export const ready = style({
  ...surface,
  ...row,
  color: tone.positive,
  background: tint(tone.positive, 8),
  flexWrap: "wrap",
});

import { style } from "@vanilla-extract/css";
import { recipe } from "@vanilla-extract/recipes";
import { line, row, stack, tint, tone } from "./theme";

export const window = style({ ...stack, height: "100vh", overflow: "hidden" });
export const body = style({ display: "flex", flex: 1, overflow: "hidden" });
export const main = style({ ...stack, flex: 1, minWidth: 0, overflow: "hidden" });
export const content = recipe({
  base: { flex: 1, overflowY: "auto" },
  variants: { transcript: { true: { overflow: "hidden" } } },
});
export const banner = style({
  ...row,
  gap: 12,
  background: tint(tone.primary),
  borderBottom: line,
  padding: "8px 16px",
  fontSize: 14,
});
export const announcement = style({ ...row, flex: 1 });
export const toggle = recipe({
  base: {
    display: "inline-flex",
    alignItems: "center",
    width: 30,
    height: 18,
    flexShrink: 0,
    borderRadius: 12,
    transition: "background .15s",
  },
  variants: {
    checked: {
      true: { background: tone.primary },
      false: { background: tone.surface, boxShadow: `inset 0 0 0 1px ${tone.line}` },
    },
  },
});
export const thumb = style({
  background: "white",
  borderRadius: "50%",
  width: 14,
  height: 14,
  transform: "translateX(2px)",
  transition: "transform .15s",
  selectors: { '[aria-checked="true"] &': { transform: "translateX(14px)" } },
});

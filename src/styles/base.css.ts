import { createGlobalTheme, globalStyle, keyframes, style, styleVariants } from "@vanilla-extract/css";
import { recipe } from "@vanilla-extract/recipes";
import {
  accents,
  caption,
  colors,
  control,
  heading,
  line,
  mono,
  prose,
  row,
  stack,
  surface,
  tint,
  tone,
} from "./theme";

createGlobalTheme(":root", tone, colors);
globalStyle("*", {
  boxSizing: "border-box",
  scrollbarWidth: "thin",
  scrollbarColor: `${tone.line} transparent`,
});
globalStyle("html", { colorScheme: "dark", fontFamily: "Inter, system-ui, sans-serif", lineHeight: 1.5 });
globalStyle("body", { color: tone.text, background: tone.canvas, margin: 0 });
globalStyle("h1, h2, h3, h4, p, pre, ul", { margin: 0 });
globalStyle("button, input, select", {
  font: "inherit",
  color: "inherit",
  padding: 0,
  background: "none",
  border: 0,
});
globalStyle("button", { cursor: "pointer" });
globalStyle("button:disabled", { cursor: "default", opacity: 0.55 });
globalStyle("button:focus-visible, input:focus-visible, select:focus-visible", {
  outline: `2px solid ${tone.primary}`,
  outlineOffset: 2,
});
globalStyle("svg", { flexShrink: 0, verticalAlign: "middle" });
globalStyle("code, pre", { fontFamily: mono });
globalStyle("::-webkit-scrollbar", { width: 8, height: 8 });
globalStyle("::-webkit-scrollbar-thumb", { background: tone.line, borderRadius: 6 });
const turn = keyframes({ to: { transform: "rotate(360deg)" } });
export const failure = style({ color: tone.critical });
export const spinner = style({ animation: `${turn} 1s linear infinite` });
export const page = style({ ...stack, margin: "0 auto", maxWidth: 1024, gap: 20, padding: 24 });
export const panel = style(surface);
export const sectionHeader = style(heading);
export const title = style({ ...row, fontSize: 20, fontWeight: 600 });
export const subtitle = style({ ...caption, fontSize: 14, marginTop: 4 });
export const sectionTitle = style({ ...row, fontSize: 14, fontWeight: 500, color: tone.muted });
export const empty = style({
  ...row,
  justifyContent: "center",
  height: "100%",
  textAlign: "center",
  padding: 32,
  color: tone.muted,
});
export const error = style({
  ...prose,
  color: tone.critical,
  padding: 12,
  fontSize: 13,
  background: tint(tone.critical, 8),
  borderRadius: 6,
});
export const warning = style({ ...row, fontSize: 14, padding: 16, color: tone.warning });
export const action = recipe({
  base: control,
  variants: {
    intent: {
      primary: { background: tone.primary, color: "white", ":hover": { background: tone.hover } },
      normal: { background: tone.surface, ":hover": { color: tone.accent } },
      subtle: { color: tone.muted, padding: 5, ":hover": { color: tone.text, background: tone.surface } },
      danger: {
        color: tone.muted,
        padding: 5,
        ":hover": { color: tone.critical, background: tint(tone.critical) },
      },
    },
  },
  defaultVariants: { intent: "normal" },
});
export const option = recipe({
  base: { ...control, padding: "4px 9px", color: tone.muted, ":hover": { color: tone.text } },
  variants: { active: { true: { color: "white", background: tone.primary } } },
});
export const input = style({
  background: tone.surface,
  border: line,
  borderRadius: 7,
  width: "100%",
  padding: "9px 12px",
  fontSize: 14,
});
export const sourceText = styleVariants(accents, (color) => ({ color }));
export const sourceFill = styleVariants(accents, (color) => ({ background: color }));
export const badge = styleVariants(accents, (color) => ({
  display: "inline-flex",
  alignItems: "center",
  gap: 4,
  padding: "1px 6px",
  fontSize: 10,
  fontWeight: 600,
  textTransform: "uppercase",
  color,
  background: tint(color),
  border: `1px solid ${tint(color, 30)}`,
  borderRadius: 5,
}));

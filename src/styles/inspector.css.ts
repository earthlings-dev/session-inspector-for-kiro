import { globalStyle as css } from "@vanilla-extract/css";
import { row, stack, tone, tint, caption, line, surface, ellipsis, mono } from "./theme";

css(".ticks", { display: "grid", gap: 4, textAlign: "center", whiteSpace: "nowrap" });
css(".ticks span", { display: "flex", justifyContent: "center" });
css(".ticks span:first-child", { justifyContent: "start" });
css(".ticks span:last-child", { justifyContent: "end" });
css(".inspector", { fontSize: 14, fontVariantNumeric: "tabular-nums" });
css(".inspector h2", { fontSize: 23, fontWeight: 600, letterSpacing: "-.02em" });
css(".inspector h3", { fontSize: 16, fontWeight: 570 });
css(".inspector h4", { margin: 0, fontSize: 13, fontWeight: 550 });
css(
  ".line,.between,.filters,.titlebar,.brand,.tabs,.windowControls,.projectRow,.sort,.control,.primary,.icon",
  { ...row, minWidth: 0 },
);
css(".between", { justifyContent: "space-between", flexWrap: "wrap" });
css(".stack,.page,.card,.sidebar", { ...stack, minWidth: 0, gap: 12 });
css(".grow,.projectLink", { flex: 1, minWidth: 0 });
css(".muted,.quiet,.figure", { ...caption });
css(".quiet:hover,.icon:hover,.tabs button:hover", { color: tone.text, background: tone.surface });
css(".link", { color: tone.accent, fontSize: 13, textAlign: "left" });
css(".link:hover", { textDecoration: "underline" });
css(".icon,.quiet", {
  justifyContent: "center",
  padding: 5,
  borderRadius: 5,
  color: tone.muted,
  flexShrink: 0,
});
css(".control,.primary,.inspector select,.inspector input[type=date]", {
  background: tone.panel,
  border: line,
  borderRadius: 7,
  padding: "6px 10px",
  fontSize: 13,
  minWidth: 0,
  maxWidth: "100%",
  whiteSpace: "nowrap",
});
css(".inspector select", { cursor: "pointer" });
css(".inspector .control select,.sort select", { border: 0, padding: 0, background: "transparent" });
css(".inspector option", { background: tone.panel, color: tone.text });
css(".control:hover,.inspector select:hover", { borderColor: tone.accent });
css(".primary", { background: tone.primary, color: "white", fontWeight: 600 });
css(".primary:hover", { background: tone.hover });
css(".inspector input[type=checkbox]", {
  accentColor: tone.primary,
  cursor: "pointer",
  width: 15,
  height: 15,
  flexShrink: 0,
  margin: 0,
});
css(".inspector button:disabled", { opacity: 0.45 });
css(".inspector .good", { color: tone.positive });
css(".inspector .bad", { color: tone.critical });
css(".inspector .warning", { color: tone.warning });
css(".inspector .capitalize", { textTransform: "capitalize" });
css(".titlebar,.filters", { padding: "0 14px", flexShrink: 0, borderBottom: line, background: tone.panel });
css(".titlebar", { height: 49, userSelect: "none", gap: 16, paddingRight: 4 });
css(".brand", { color: tone.violet, flex: "1 1 20%", fontSize: 16, whiteSpace: "nowrap" });
css(".brand strong", { color: tone.text, letterSpacing: "-.02em" });
css(".tabs,.windowControls", { height: "100%", gap: 0, flexShrink: 0 });
css(".tabs button,.windowControls button", {
  color: tone.muted,
  height: "100%",
  padding: "0 14px",
  borderBottom: "2px solid transparent",
});
css('.tabs button[aria-current="page"]', { color: tone.text, borderColor: tone.violet });
css(".actions", { justifyContent: "end", flex: "1 1 10%" });
css(".live", { fontSize: 12, ...ellipsis });
css(".live span", { ...ellipsis });
css(".windowControls", { borderLeft: line });
css(".windowControls button", { display: "grid", placeItems: "center", padding: "0 12px" });
css(".windowControls button:hover", { background: tone.surface, color: tone.text });
css('.windowControls button[aria-label="Close"]:hover', { background: "#ae2a38", color: "white" });
css(".mac .windowControls", { order: -1, flexDirection: "row-reverse", borderLeft: 0 });
css(".edge", { position: "fixed", zIndex: 50 });
for (const [name, direction] of [
  ["North", "n"],
  ["South", "s"],
  ["East", "e"],
  ["West", "w"],
  ["NorthWest", "nw"],
  ["SouthWest", "sw"],
  ["NorthEast", "ne"],
  ["SouthEast", "se"],
] as const) {
  const corner = direction.length === 2;
  css(".edge." + name, {
    top: direction.includes("s") ? "auto" : 0,
    bottom: direction.includes("n") ? "auto" : 0,
    left: direction.includes("e") ? "auto" : 0,
    right: direction.includes("w") ? "auto" : 0,
    width: corner ? 8 : direction === "e" || direction === "w" ? 4 : "auto",
    height: corner ? 8 : direction === "s" || direction === "n" ? 4 : "auto",
    cursor: (direction + "-resize") as "n-resize",
  });
}
css(".filters", { padding: "9px 15px", gap: 9, flexWrap: "wrap", background: tone.canvas, fontSize: 13 });
css(".filters .line,.sort", { gap: 3 });
css(".sidebar", {
  position: "relative",
  background: tone.panel,
  borderRight: line,
  minWidth: 240,
  maxWidth: "43%",
  flexShrink: 0,
  gap: 2,
});
css(".sidebar>header", { padding: "14px 15px 10px", borderBottom: line, gap: 9 });
css(".sidebar .sort select", { fontSize: 12, color: tone.muted });
css(".sidebar .control", { padding: "3px 8px", fontSize: 12 });
css(".sort .icon", { padding: 1 });
css(".projectRow", { padding: "5px 4px 5px 0", borderRadius: 6, gap: 6, minHeight: 36 });
css(".projectRow:hover,.menu", { background: tone.surface });
css(".projectRow.checked", { background: tint(tone.primary, 16) });
css(".projectRow .icon", { padding: 3 });
css(".projectLink", { textAlign: "left", fontSize: 13 });
css(".projectLink svg", { flexShrink: 0, color: tone.muted });
css(".projectRow.checked .projectLink svg", { color: tone.violet });
css(".divider", {
  position: "absolute",
  right: -3,
  top: 0,
  width: 6,
  height: "100%",
  cursor: "col-resize",
  touchAction: "none",
  zIndex: 1,
});
css(".divider:hover", { background: tone.primary });
css(".overlay", {
  margin: "auto",
  padding: 0,
  background: tone.panel,
  color: tone.text,
  border: line,
  borderRadius: 13,
  width: 550,
  maxWidth: "95vw",
  maxHeight: "86vh",
  boxShadow: "0 12px 60px #0009",
});
css(".overlay::backdrop", { background: "#0009" });
css(".overlay>section", { padding: 22, gap: 18 });
css(".rule,.menu", { padding: 12, borderRadius: 8, background: tone.canvas, overflowWrap: "anywhere" });
css(".rule input[type=number]", { width: "30%" });
css(".pairs,.grid", { display: "grid", gridTemplateColumns: "repeat(2,minmax(0,1fr))", gap: 12 });
css(".pathList", { maxHeight: "45vh", overflow: "auto", overflowWrap: "anywhere" });
css(".pathList label", { padding: 7 });
css(".pathList label:hover", { background: tone.surface });
css(".page", { padding: "22px 26px 52px", maxWidth: 1500, margin: "0 auto", gap: 18 });
css(".card", { ...surface, gap: 14 });
css(".card small,.kpi small", { fontSize: 12, color: tone.muted });
css(".kpis", { display: "grid", gridTemplateColumns: "repeat(4,minmax(0,1fr))", gap: 12 });
css(".page", { containerType: "inline-size" });
css(".kpis", { "@container": { "(max-width: 580px)": { gridTemplateColumns: "repeat(2,minmax(0,1fr))" } } });
css(".kpi", { ...surface, ...stack, alignItems: "start", gap: 6, textAlign: "left", minWidth: 0 });
css(".kpi strong", {
  fontSize: "clamp(19px,1.8vw,28px)",
  letterSpacing: "-.035em",
  overflowWrap: "anywhere",
});
css(".kpi .line", { color: tone.muted, fontSize: 13 });
css(".kpi:hover,.clickable:hover", { background: tint(tone.primary, 9) });
css(".tableWrap", { overflowX: "auto", minWidth: 0 });
css(".inspector table", { borderCollapse: "collapse", fontSize: 13, width: "100%", textAlign: "right" });
css(".inspector th,.inspector td", { padding: "10px 9px", whiteSpace: "nowrap", borderBottom: line });
css(".inspector th", { color: tone.muted, fontSize: 12, fontWeight: 500 });
css(".inspector tr:last-child td", { borderBottom: 0 });
css(".inspector th:first-child,.inspector td:first-child", { textAlign: "left" });
css(".inspector td .link", { ...ellipsis, display: "block", maxWidth: 340 });
css(".clickable", { cursor: "pointer" });
css(".pill", { ...caption, border: line, borderRadius: 6, background: tone.panel, padding: "3px 8px" });
css(".pills", { ...row, flexWrap: "wrap" });
css(".segments", {
  display: "flex",
  height: 12,
  gap: 2,
  borderRadius: 4,
  overflow: "hidden",
  background: tone.surface,
});
css(".segments button", { height: "100%" });
css(".dot", { display: "inline-block", width: 9, height: 9, borderRadius: 2 });
css(".calendar", { display: "grid", gap: 3, width: "100%", rowGap: 4, overflowX: "auto", paddingBottom: 4 });
css(".calendar small,.chartLabel", { fontSize: 11, color: tone.muted, whiteSpace: "nowrap" });
css(".calendar button", { borderRadius: 3, minHeight: 14, height: "100%", minWidth: 6 });
css(".calendar button:hover,.calendar button:focus-visible", { outline: "1px solid " + tone.text });
css(".chartBars", {
  display: "flex",
  alignItems: "stretch",
  gap: 4,
  height: 170,
  borderBottom: line,
  paddingTop: 10,
  background: "repeating-linear-gradient(0deg, transparent,transparent 39px," + tone.line + " 40px)",
});
css(".barPair", {
  flex: 1,
  minWidth: 0,
  display: "flex",
  alignItems: "end",
  justifyContent: "center",
  gap: 2,
});
css(".barPair:hover", { background: tone.surface });
css(".barPair span", { flex: 1, maxWidth: 48, borderRadius: "3px 3px 0 0" });
css(".sessionHeader", {
  ...stack,
  gap: 10,
  padding: "14px 20px",
  background: tone.canvas,
  borderBottom: line,
});
css(".sessionBody", { ...stack, flex: 1, minWidth: 0, position: "relative" });
css(".sessionBody input[type=search]", { width: "min(42%,340px)" });
css(".newMessages", {
  position: "absolute",
  bottom: 18,
  left: "50%",
  transform: "translateX(-50%)",
  boxShadow: "0 3px 16px #0008",
});
css(".markdown", { overflowWrap: "anywhere", whiteSpace: "normal" });
css(".markdown p", { whiteSpace: "pre-wrap" });
css(".markdown>*+*", { marginTop: "0.65em" });
css(".markdown pre", {
  padding: 12,
  maxHeight: 460,
  background: tone.canvas,
  overflow: "auto",
  fontSize: 13,
  borderRadius: 7,
});
css(".markdown code", { fontFamily: mono, color: tone.lavender });
css(".markdown th,.markdown td", { whiteSpace: "normal", textAlign: "left" });
css(".markdown blockquote", {
  marginLeft: 0,
  borderLeft: "3px solid " + tone.primary,
  paddingLeft: 14,
  color: tone.muted,
});
css(".markdown .keyword", { color: tone.violet });
css(".markdown .literal", { color: tone.mint });
css(".markdown .number", { color: tone.sky });
css(".markdown .comment", { color: tone.muted });
css(".inspector mark", { background: tint(tone.warning, 30), color: tone.text });
css(".brand strong", { "@media": { "(max-width: 1120px)": { display: "none" } } });
css(".tabs button", { "@media": { "(max-width: 1180px)": { padding: "0 9px" } } });
css(".grid", { "@media": { "(max-width: 1140px)": { gridTemplateColumns: "minmax(0,1fr)" } } });

css('.inspector [data-current="true"]', { outline: "1px solid " + tone.violet, outlineOffset: 3 });
css(".inspector .sessionBody h2", { fontSize: 20 });

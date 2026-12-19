/**
 * Session source. Kiro CLI v3 and the new IDE share the same session format
 * and storage, so those sessions are surfaced as "unified" rather than
 * "CLI v3" — a distinct source alongside the legacy `ide` and `cli` (v2)
 * sources. Mirrors `SessionSource` in the macOS Swift app.
 */
export type Source = "ide" | "cli" | "unified";

export const ALL_SOURCES: Source[] = ["ide", "cli", "unified"];

export const SOURCE_LABELS: Record<Source, string> = {
  ide: "IDE",
  cli: "CLI",
  unified: "Unified",
};

export const SOURCE_DISPLAY_NAMES: Record<Source, string> = {
  ide: "Kiro IDE",
  cli: "Kiro CLI",
  unified: "Kiro Unified",
};

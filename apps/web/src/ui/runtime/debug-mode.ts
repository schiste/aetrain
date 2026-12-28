// Developer-only controls (HUD / LOG / ENGINE toggles) must not appear for
// ordinary visitors. They are shown only when the URL carries `?debug=1`
// (everything) or `?perf=1` (the perf HUD, as before). A stored preference
// from an earlier debug session is honoured only while debug mode is on, so a
// leftover localStorage flag can never resurrect an overlay nobody can turn
// off in production.

export interface DebugModeFlags {
  /** Show the HUD / LOG / ENGINE toggle strip. */
  controls: boolean;
  /** `?perf=1` (or `?perf=0`) forced the HUD; null when the URL is silent. */
  perfFromQuery: boolean | null;
}

export function parseDebugMode(search: string): DebugModeFlags {
  let params: URLSearchParams;
  try {
    params = new URLSearchParams(search);
  } catch {
    return { controls: false, perfFromQuery: null };
  }
  const debug = params.get("debug");
  const perf = params.get("perf");
  const perfFromQuery = perf === "1" ? true : perf === "0" ? false : null;
  return {
    controls: debug === "1" || perf === "1",
    perfFromQuery
  };
}

export function currentDebugMode(): DebugModeFlags {
  return parseDebugMode(typeof location === "undefined" ? "" : location.search);
}

export function isDebugControlsVisible(): boolean {
  return currentDebugMode().controls;
}

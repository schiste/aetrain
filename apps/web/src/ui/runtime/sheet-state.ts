// Shared bottom-sheet state for the mobile layout. Lives in its own module so
// <ae-search> can ask the sheet to expand (for its results list) without
// importing <ae-sidebar>, which itself imports <ae-search>.

import { signal } from "./signal.ts";

export type SheetState = "peek" | "expanded";

/** Mobile starts in `peek` (search + actions visible, map mostly visible). */
export const sheetState = signal<SheetState>("peek");

/** True while the user is actively searching (input focused / list open). */
export const searchActive = signal<boolean>(false);

// Whether the sheet is open only because a search started in `peek`. Only an
// auto-expanded sheet is folded back when the search ends; a sheet the user
// opened (or closed) by hand is left alone.
let autoExpanded = false;

/** Search began: show results by lifting the sheet out of `peek`. */
export function beginSearchSession(): void {
  searchActive.set(true);
  if (sheetState.peek() === "peek") {
    autoExpanded = true;
    sheetState.set("expanded");
  }
}

/**
 * Search ended. With `restore`, an auto-expanded sheet folds back to `peek` so
 * the map is visible again (after picking a result or pressing Escape). A plain
 * blur leaves the sheet open: the user may be tapping elsewhere in the panel.
 */
export function endSearchSession(restore = false): void {
  searchActive.set(false);
  if (restore && autoExpanded && sheetState.peek() === "expanded") {
    sheetState.set("peek");
  }
  autoExpanded = false;
}

/** The user toggled the sheet themselves: stop managing it. */
export function toggleSheetByUser(): void {
  autoExpanded = false;
  sheetState.set(sheetState.peek() === "expanded" ? "peek" : "expanded");
}

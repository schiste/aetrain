// Composes the sidebar building blocks (header, dataset meta, stats,
// filters, search, trip list, action footer). The previous markup had a
// single inline structure; here we delegate to the individual custom
// elements so they own their lifecycle.
//
// IMPORTANT: this component renders its structure once (it depends only on the
// app context appearing). Everything that changes afterwards (sheet state,
// button labels, dataset blurb, share announcements) is applied to the live DOM
// by effects. Re-rendering the whole <aside> would replace the <ae-search>
// element and steal focus from the search input mid-typing.

import "./ae-stats.ts";
import "./ae-filters.ts";
import "./ae-search.ts";
import "./ae-trip-list.ts";
import "./ae-trip-timeline.ts";

import { defineComponent } from "../runtime/component.ts";
import { html } from "../runtime/html.ts";
import { peekAppContext, tryUseAppContext } from "../runtime/context.ts";
import { effect } from "../runtime/signal.ts";
import { searchActive, sheetState, toggleSheetByUser, type SheetState } from "../runtime/sheet-state.ts";

// Bottom-sheet collapse state for the mobile layout. Persisted via the
// `data-sheet-state` attribute on #side; CSS reacts via the
// `@media (max-width: 800px)` rules in tokens.css. On desktop the
// attribute is set but no styles consume it.
function applySheetState(host: HTMLElement, state: SheetState, searching: boolean): void {
  const side = host.querySelector<HTMLElement>("#side");
  if (!side) return;
  side.setAttribute("data-sheet-state", state);
  side.setAttribute("data-searching", searching ? "true" : "false");
  // The shell's overlays (attribution, city counter) position themselves
  // against the sheet height, which they read from the #app host.
  const app = document.getElementById("app");
  if (app) app.dataset.sheetState = state;
  const handle = host.querySelector<HTMLButtonElement>(".sheet-handle");
  if (handle) {
    handle.setAttribute("aria-expanded", state === "expanded" ? "true" : "false");
    handle.setAttribute(
      "aria-label",
      state === "expanded" ? "Collapse trip panel" : "Expand trip panel"
    );
  }
}

defineComponent("ae-sidebar", (host) => {
  const stopEffects = [
    effect(() => {
      applySheetState(host, sheetState(), searchActive());
    }),
    effect(() => {
      const ctx = tryUseAppContext();
      const trip = ctx?.state().trip ?? [];
      const side = host.querySelector<HTMLElement>("#side");
      if (side) {
        const empty = trip.length === 0;
        side.toggleAttribute("data-empty", empty);
        document.getElementById("app")?.toggleAttribute("data-empty", empty);
        const summary = side.querySelector(".sheet-summary");
        const last = ctx?.graph.cityMap[trip.at(-1) ?? ""];
        const text = empty ? "Plan a rail trip" : `${trip.length} ${trip.length === 1 ? "stop" : "stops"} · ${last?.name ?? ""}`;
        if (summary && summary.textContent !== text) summary.textContent = text;
      }
      const copyLabel = ctx ? ctx.copyButtonLabel() : "Copy summary";
      const shareLabel = ctx ? ctx.shareButtonLabel() : "Share link";
      const announcement = ctx ? ctx.announcement() : "";
      const datasetMeta = ctx ? ctx.datasetMeta() : "Loading dataset…";
      const copyBtn = host.querySelector<HTMLElement>("#copyBtn");
      if (copyBtn && copyBtn.textContent !== copyLabel) copyBtn.textContent = copyLabel;
      const shareBtn = host.querySelector<HTMLElement>("#shareBtn");
      if (shareBtn && shareBtn.textContent !== shareLabel) shareBtn.textContent = shareLabel;
      const live = host.querySelector<HTMLElement>("#action-status");
      if (live && live.textContent !== announcement) live.textContent = announcement;
      const meta = host.querySelector<HTMLElement>("#source-meta");
      if (meta && meta.textContent !== datasetMeta) meta.textContent = datasetMeta;
    })
  ];

  return {
    render() {
      // The effects above update labels. Subscribing here would replace the
      // focused search field when the planner finishes loading.
      const ctx = peekAppContext();

      const onClear = (event: Event) => {
        event.preventDefault();
        peekAppContext()?.onClearTrip();
      };
      const onCopy = (event: Event) => {
        event.preventDefault();
        void peekAppContext()?.onShareTrip();
      };
      const onShareLink = (event: Event) => {
        event.preventDefault();
        void peekAppContext()?.onShareLink();
      };
      const onToggleSheet = (event: Event) => {
        event.preventDefault();
        toggleSheetByUser();
      };

      const currentSheetState = sheetState.peek();

      const fragment = html`
        <aside
          id="side"
          role="complementary"
          aria-label="Trip planner"
          data-sheet-state=${currentSheetState}
          data-searching="false"
        >
          <button
            class="sheet-handle"
            type="button"
            aria-label=${currentSheetState === "expanded" ? "Collapse trip panel" : "Expand trip panel"}
            aria-expanded=${currentSheetState === "expanded" ? "true" : "false"}
            aria-controls="side"
            onclick=${onToggleSheet}
          >
            <span class="wordmark">Aetrain</span>
            <span class="sheet-summary">Plan a rail trip</span>
            <span class="grip" aria-hidden="true"></span>
          </button>
          <div class="side-main">
            <div class="sh">
              <h1 class="wordmark">Aetrain</h1>
              <h2 class="start-title">Where to?</h2>
            </div>
            <ae-search></ae-search>
            <ae-filters></ae-filters>
            <ae-stats></ae-stats>
            <ae-trip-list></ae-trip-list>
            <ae-trip-timeline></ae-trip-timeline>
            <div class="source-meta" id="source-meta">${ctx ? ctx.datasetMeta.peek() : "Loading dataset…"}</div>
          </div>
          <div class="actions" role="group" aria-label="Trip actions">
            <button
              class="btn bd"
              type="button"
              data-action="clear-trip"
              aria-label="Clear all trip stops"
              onclick=${onClear}
            >Clear</button>
            <button
              class="btn bg"
              type="button"
              id="copyBtn"
              data-action="share-trip"
              title="Copy a readable summary of your trip (stops, travel times, link)"
              onclick=${onCopy}
            >${ctx ? ctx.copyButtonLabel.peek() : "Copy summary"}</button>
            <button
              class="btn bp"
              type="button"
              id="shareBtn"
              data-action="share-link"
              title="Copy a link that reopens this exact trip"
              onclick=${onShareLink}
            >${ctx ? ctx.shareButtonLabel.peek() : "Share link"}</button>
          </div>
          <div class="sr-only" id="action-status" role="status" aria-live="polite" aria-atomic="true"></div>
        </aside>
      `;
      queueMicrotask(() => applySheetState(host, sheetState.peek(), searchActive.peek()));
      return fragment;
    },
    dispose() {
      for (const stop of stopEffects) stop();
    }
  };
});

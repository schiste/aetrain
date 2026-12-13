// Trip stop list with inline suggestions. Reads trip + suggestions from
// the AppContext; calls store.removeStop / store.addStopAfter on click.

import { createDiagnostics, summarizeError } from "../../app-shell/diagnostics.ts";
import { sheetState } from "../runtime/sheet-state.ts";
import { defineComponent } from "../runtime/component.ts";
import { html } from "../runtime/html.ts";
import { tryUseAppContext } from "../runtime/context.ts";
import { populationFact } from "../runtime/city-facts.ts";
import { formatMinutes } from "../runtime/format.ts";
import { transitDirections } from "../runtime/coverage.ts";
import { summarizeVia } from "../runtime/trip-copy.ts";
import { buildLegViewModel } from "../../data/itinerary.ts";
import { renderLegCard } from "./leg-card.ts";
import type { ItineraryIndex } from "../../data/itinerary.ts";
import { journeyStarters } from "../../journey/starters.ts";
import type { PlannerSegment, PlannerSuggestion } from "../../types/planner-engine.ts";

const diagnostics = createDiagnostics("web/ui/trip-list");

defineComponent("ae-trip-list", (host) => {
  // Mark the host element as a polite live region so screen readers
  // announce stops being added or removed without stealing focus.
  host.setAttribute("aria-live", "polite");
  host.setAttribute("aria-relevant", "additions removals");
  host.setAttribute("aria-label", "Trip itinerary");
  // The first render produces children; mark it as ready so CSS can
  // run a one-shot fade-in keyframe on each suggestion as it appears.
  queueMicrotask(() => {
    host.dataset.revealed = "true";
  });

  // Drag-reorder state, kept across renders so the dragstart →
  // dragover → drop sequence survives any reactive re-render that
  // might fire mid-gesture.
  let dragFromIndex: number | null = null;
  let previousSegments: (PlannerSegment | null)[] | undefined;
  let previousItinerary: ItineraryIndex | null = null;

  // Legs whose full intermediate-stop list the user expanded. Kept across
  // re-renders (the list is rebuilt on every state change) and keyed by the
  // leg's endpoints so it survives reordering of other stops.
  const expandedVia = new Set<string>();

  function tripStopAt(target: EventTarget | null): HTMLElement | null {
    if (!(target instanceof Element)) return null;
    const stop = target.closest<HTMLElement>(".ts[data-trip-index]");
    return stop;
  }

  function setDropTarget(stop: HTMLElement | null, position: "before" | "after" | null): void {
    // Clear any previous drop indicator before applying a new one.
    host.querySelectorAll<HTMLElement>(".ts.drag-over-before, .ts.drag-over-after").forEach((node) => {
      node.classList.remove("drag-over-before", "drag-over-after");
    });
    if (!stop || !position) return;
    stop.classList.add(`drag-over-${position}`);
  }

  host.addEventListener("dragstart", (event) => {
    const stop = tripStopAt(event.target);
    if (!stop || !event.dataTransfer) return;
    const indexAttr = stop.dataset.tripIndex;
    if (indexAttr === undefined) return;
    dragFromIndex = Number.parseInt(indexAttr, 10);
    if (!Number.isFinite(dragFromIndex)) {
      dragFromIndex = null;
      return;
    }
    event.dataTransfer.effectAllowed = "move";
    // Firefox requires setData() to actually start a drag; the payload
    // itself is unused (we read dragFromIndex from closure).
    event.dataTransfer.setData("text/plain", indexAttr);
    stop.classList.add("dragging");
    diagnostics.debug("drag start", { from_index: dragFromIndex });
  });

  host.addEventListener("dragover", (event) => {
    if (dragFromIndex === null) return;
    const stop = tripStopAt(event.target);
    if (!stop) {
      setDropTarget(null, null);
      return;
    }
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = "move";
    // Show the drop indicator above or below the hovered stop based on
    // the pointer's vertical position within the stop's bounding box.
    const rect = stop.getBoundingClientRect();
    const above = event.clientY < rect.top + rect.height / 2;
    setDropTarget(stop, above ? "before" : "after");
  });

  host.addEventListener("dragleave", (event) => {
    // dragleave fires when the pointer enters a child element; only
    // clear if it's actually leaving the trip list root.
    if (event.relatedTarget instanceof Node && host.contains(event.relatedTarget)) return;
    setDropTarget(null, null);
  });

  host.addEventListener("drop", (event) => {
    if (dragFromIndex === null) return;
    const stop = tripStopAt(event.target);
    if (!stop) return;
    event.preventDefault();
    const indexAttr = stop.dataset.tripIndex;
    if (indexAttr === undefined) return;
    const overIndex = Number.parseInt(indexAttr, 10);
    if (!Number.isFinite(overIndex)) return;
    const rect = stop.getBoundingClientRect();
    const above = event.clientY < rect.top + rect.height / 2;
    const toIndex = above ? overIndex : overIndex + 1;
    const fromIndex = dragFromIndex;
    setDropTarget(null, null);
    dragFromIndex = null;
    if (fromIndex === toIndex || fromIndex + 1 === toIndex) return;
    const ctx = tryUseAppContext();
    if (!ctx) return;
    diagnostics.info("reorder requested", { from_index: fromIndex, to_index: toIndex });
    void ctx.store.reorderTrip(fromIndex, toIndex).catch((error: unknown) => {
      diagnostics.error("reorderTrip failed", { error: summarizeError(error) });
    });
  });

  host.addEventListener("dragend", () => {
    setDropTarget(null, null);
    host.querySelectorAll<HTMLElement>(".ts.dragging").forEach((node) => node.classList.remove("dragging"));
    dragFromIndex = null;
  });

  // Keyboard-driven reorder. Mirrors the drag-reorder gesture: the user
  // tabs to a trip stop (tabindex=0 on the row), then presses
  // Alt+ArrowUp / Alt+ArrowDown to swap with its neighbour. Plain Up/Down
  // is left alone so users can still tab through the list normally;
  // requiring Alt is the same shortcut convention as Trello/Notion's
  // keyboard reorder. After the reorder we re-focus the row at its new
  // index so chained keystrokes "carry" the stop along the list.
  host.addEventListener("keydown", (event: KeyboardEvent) => {
    if (!event.altKey) return;
    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    const stop = tripStopAt(event.target);
    if (!stop) return;
    const indexAttr = stop.dataset.tripIndex;
    if (indexAttr === undefined) return;
    const fromIndex = Number.parseInt(indexAttr, 10);
    if (!Number.isFinite(fromIndex)) return;
    const ctx = tryUseAppContext();
    if (!ctx) return;

    const tripLen = ctx.state().trip.length;
    const direction = event.key === "ArrowUp" ? -1 : 1;
    const targetSlot = fromIndex + direction;
    if (targetSlot < 0 || targetSlot >= tripLen) return;
    event.preventDefault();

    // reorderTrip uses splice-then-insert semantics; targetSlot is the
    // final position we want the stop to occupy. Translate to the
    // splice-target index (the index BEFORE the removal). For a swap
    // with the next neighbour we want to land on (targetSlot + 1) so
    // that after the splice-removal of fromIndex the moved element ends
    // up at targetSlot.
    const spliceTarget = direction === 1 ? targetSlot + 1 : targetSlot;
    diagnostics.info("keyboard reorder requested", {
      from_index: fromIndex,
      to_index: spliceTarget,
      direction: direction === -1 ? "up" : "down"
    });
    void ctx.store
      .reorderTrip(fromIndex, spliceTarget)
      .then((changed) => {
        if (!changed) return;
        // After re-render, re-focus the row at its new index so the
        // user can keep nudging without re-finding it. queueMicrotask
        // gives the signal-driven render a chance to flush.
        queueMicrotask(() => {
          const moved = host.querySelector<HTMLElement>(
            `.ts[data-trip-index="${String(targetSlot)}"]`
          );
          moved?.focus();
        });
      })
      .catch((error: unknown) => {
        diagnostics.error("reorderTrip failed", { error: summarizeError(error) });
      });
  });

  return {
  render() {
    const ctx = tryUseAppContext();
    if (!ctx) {
      return null;
    }

    const state = ctx.state();
    if (state.trip.length === 0) {
      previousSegments = undefined;
      if (host.querySelector("#empty")) return null;
      const { cities: options, pairs: examples } = journeyStarters(ctx.cities);
      return html`<div id="tl"><div id="empty">
        ${options.length ? html`<h3>Start in a city</h3>` : null}
        <div class="starter-list">
          ${options.map(city => html`
            <button type="button" class="starter" aria-label=${"Start in " + city.name + ", " + city.country}
              onclick=${() => ctx.search.onSelectResult(city.id)}>
              <strong>${city.name}</strong><span>${city.country}</span><b aria-hidden="true">+</b>
            </button>`)}
        </div>
        ${examples.length ? html`<h3>Try a route</h3>` : null}
        ${examples.map(pair => html`
          <button type="button" class="example-route"
            aria-label=${"Plan " + pair[0]!.name + " to " + pair[1]!.name}
            onclick=${async () => {
              if (await ctx.store.startTrip(pair.map(c => c.id))) {
                sheetState.set("peek");
                requestAnimationFrame(() => ctx.fitTrip?.());
              }
            }}>
            ${pair[0]!.name}<i aria-hidden="true"></i>${pair[1]!.name}
          </button>`)}
      </div></div>`;
    }

    const segments = ctx.segmentsOf(state);
    // Every trip edit replaces the segment array. Searches, zoom filters
    // and days-in-city edits leave it alone. Preserve focus and drag state.
    const itinerary = ctx.itinerary();
    if (segments === previousSegments && itinerary === previousItinerary) return null;
    previousSegments = segments;
    previousItinerary = itinerary;
    const suggestions = ctx.suggestionsOf(state);

    const onRemove = (index: number) => () => {
      // Capture the city name BEFORE removing so the undo toast can
      // restore the right stop — once removeStop resolves, ctx.state()
      // has already shifted indexes.
      const stateBeforeRemoval = ctx.state();
      const removedId = stateBeforeRemoval.trip[index];
      diagnostics.info("remove stop requested", {
        index,
        city_id: removedId ?? null
      });
      void ctx.store
        .removeStop(index)
        .then((changed) => {
          if (!changed || !removedId) return;
          document.dispatchEvent(
            new CustomEvent("aetrain:request-undo-toast", {
              detail: { cityId: removedId, index }
            })
          );
        })
        .catch((error: unknown) => {
          diagnostics.error("removeStop failed", { error: summarizeError(error) });
        });
    };
    const onAddAfter = (index: number, cityId: string) => () => {
      diagnostics.info("add stop requested", { index, city_id: cityId });
      void ctx.store.addStopAfter(index, cityId).catch((error: unknown) => {
        diagnostics.error("addStopAfter failed", { error: summarizeError(error) });
      });
    };
    const onInsertBetween = (insertAt: number) => () => {
      diagnostics.info("insert between stops requested", { insert_at: insertAt });
      ctx.search.requestInsertAt(insertAt);
    };

    const items: DocumentFragment[] = [];
    for (let index = 0; index < state.trip.length; index += 1) {
      const cityId = state.trip[index];
      if (cityId === undefined) continue;
      const city = ctx.graph.cityMap[cityId];
      const cityName = city?.name ?? cityId;
      const nameOf = (id: string): string => ctx.graph.cityMap[id]?.name ?? id;
      const segment = index > 0 ? segments[index - 1] : null;
      const intermediateStops =
        segment?.path && segment.path.length > 2
          ? segment.path.slice(1, -1).map(nameOf)
          : [];

      let badge: DocumentFragment | null = null;
      if (segment?.time) {
        const previousStop = nameOf(state.trip[index - 1] ?? "");
        const previousId = state.trip[index - 1] ?? "";
        const legCard =
          segment.hops && segment.hops.length > 0
            ? renderLegCard(
                buildLegViewModel(
                  {
                    from: previousId,
                    to: cityId,
                    fromName: previousStop,
                    toName: cityName,
                    minutes: segment.time,
                    hops: segment.hops
                  },
                  itinerary
                )
              )
            : null;
        badge = html`<div class="tt">${`🚂 ${formatMinutes(segment.time)} from ${previousStop}`}</div>${legCard}`;
      } else if (segment === undefined) {
        badge = html`<div class="tt pending" role="status">Finding a route…</div>`;
      } else if (index > 0) {
        const previous = ctx.graph.cityMap[state.trip[index - 1] ?? ""];
        const link = previous && city
          ? transitDirections([city.name, city.country].join(", "), [previous.name, previous.country].join(", "))
          : null;
        badge = html`<div class="tt err">No route in this dataset</div>
          ${link ? html`<a class="transit-link" href=${link} target="_blank" rel="noopener noreferrer">Check public transport on Google Maps ↗</a>` : null}`;
      }

      // Derived population / near-constant interest are not shown as facts.
      const popLabel = city ? populationFact(city) : null;
      const meta = city
        ? html`${city.country}${ctx.showInterest && city.wiki !== null ? ` · Interest ${String(city.interest)}/10` : ""}`
        : html``;

      const via = summarizeVia(intermediateStops);
      const legKey = `${state.trip[index - 1] ?? ""}>${cityId}`;
      const viaExpanded = via.hidden > 0 && expandedVia.has(legKey);
      const viaListId = `via-list-${String(index)}`;
      const onToggleVia = (event: Event) => {
        event.preventDefault();
        const button = event.currentTarget;
        if (!(button instanceof HTMLElement)) return;
        const wrapper = button.closest(".via");
        const list = wrapper?.querySelector<HTMLElement>(".via-all");
        const summary = wrapper?.querySelector<HTMLElement>(".via-names");
        const expand = button.getAttribute("aria-expanded") !== "true";
        button.setAttribute("aria-expanded", expand ? "true" : "false");
        button.textContent = expand ? "hide stops" : `+${String(via.hidden)} stops`;
        if (list) list.hidden = !expand;
        if (summary) summary.hidden = expand;
        if (expand) expandedVia.add(legKey);
        else expandedVia.delete(legKey);
      };

      const tripStopAriaLabel = city
        ? `Stop ${index + 1}: ${cityName}, ${city.country}`
        : `Stop ${index + 1}: ${cityName}`;

      items.push(html`
        <div
          class="ts"
          role="listitem"
          aria-label=${tripStopAriaLabel}
          aria-description="Use Alt+Up or Alt+Down to reorder"
          tabindex="0"
          draggable="true"
          data-trip-index=${String(index)}
        >
          ${index > 0 ? html`<div class="tcon"></div>` : null}
          <span class="drag-grip" aria-hidden="true" title="Drag to reorder">⋮⋮</span>
          <div
            class="tn drag-handle"
            aria-hidden="true"
            title="Drag to reorder"
          >${String(index + 1)}</div>
          <div class="ti">
            <div class="cn">
              ${cityName}
              ${popLabel
                ? html`<span class="ti-pop"> ${popLabel}</span>`
                : null}
            </div>
            <div class="cc">${meta}</div>
            ${city && city.wiki !== undefined
              ? html`<button class="stop-guide" type="button" aria-haspopup="dialog"
                  aria-label=${"Things to do in " + city.name}
                  onclick=${() => host.closest("ae-app")?.querySelector("ae-journey")
                    ?.dispatchEvent(new CustomEvent("show-places", { detail: city.id }))}>
                  ${city.wiki?.[2] ? city.wiki[2] + (city.wiki[2] === 1 ? " nearby sight" : " nearby sights") : "Things to do"} ↗
                </button>`
              : null}
            ${badge}
            ${intermediateStops.length > 0
              ? html`
                <div class="via">
                  <span class="via-k">via</span>
                  <span class="via-names" ?hidden=${viaExpanded}>${via.hidden > 0 ? via.shown.join(", ") : via.shown.join(" · ")}</span>
                  ${via.hidden > 0
                    ? html`<button
                        type="button"
                        class="via-toggle"
                        aria-expanded=${viaExpanded ? "true" : "false"}
                        aria-controls=${viaListId}
                        title="Show or hide every station on this leg"
                        onclick=${onToggleVia}
                      >${viaExpanded ? "hide stops" : `+${String(via.hidden)} stops`}</button>
                      <div class="via-all" id=${viaListId} ?hidden=${!viaExpanded}>${intermediateStops.join(" · ")}</div>`
                    : null}
                </div>
              `
              : null}
          </div>
          <button
            class="tx"
            type="button"
            data-action="remove-stop"
            data-index=${String(index)}
            title="Remove"
            aria-label=${`Remove stop ${index + 1}: ${cityName}`}
            onclick=${onRemove(index)}
          >×</button>
        </div>
      `);

      // Inserter affordance between this stop and the next (skip after
       // the last stop — appending a new final stop is the job of
       // search / clicking on a city on the map). Slotting it between
       // the trip stop and the AI-driven suggestions keeps the visual
       // order: stop → "+ Insert stop" → suggested cities for this gap.
      if (index < state.trip.length - 1) {
        const insertAt = index + 1;
        const nextStop = nameOf(state.trip[insertAt] ?? "");
        const insertLabel = `Insert a stop between ${cityName} and ${nextStop}`;
        items.push(html`
          <div
            class="insert-gap"
            role="button"
            tabindex="0"
            data-insert-at=${String(insertAt)}
            aria-label=${insertLabel}
            onclick=${onInsertBetween(insertAt)}
            onkeydown=${onSuggestionKeydown(onInsertBetween(insertAt))}
          >
            <span class="rail" aria-hidden="true"></span>
            <span class="label"><span aria-hidden="true">＋</span> Insert stop here</span>
            <span class="rail" aria-hidden="true"></span>
          </div>
        `);
      }

      const segmentSuggestions = suggestions
        .filter((suggestion: PlannerSuggestion) => suggestion.afterStop === index)
        .slice(0, 2);
      for (const suggestion of segmentSuggestions) {
        const detourLabel =
          suggestion.detourMin > 0
            ? `+${formatMinutes(suggestion.detourMin)} detour`
            : "on your route";
        const suggestionLabel = `Add ${suggestion.city.name} after stop ${index + 1}`;
        items.push(html`
          <div
            class="suggest"
            data-action="add-stop"
            data-index=${String(index)}
            data-city=${encodeURIComponent(suggestion.city.name)}
            data-city-id=${suggestion.id}
            role="button"
            tabindex="0"
            aria-label=${suggestionLabel}
            onclick=${onAddAfter(index, suggestion.id)}
            onkeydown=${onSuggestionKeydown(onAddAfter(index, suggestion.id))}
          >
            <span aria-hidden="true">💎</span>
            <span class="sg-n">${suggestion.city.name}</span>
            <span class="sg-c">${suggestion.city.country}</span>
            <span class="sg-i">${ctx.showInterest && suggestion.city.wiki !== null ? `★${String(suggestion.city.interest)} · ${detourLabel}` : detourLabel}</span>
          </div>
        `);
      }
    }

    return html`<div id="tl" role="list" aria-label="Trip stops">${items}</div>`;
  }
  };
});

function onSuggestionKeydown(
  trigger: () => void
): (event: KeyboardEvent) => void {
  return (event: KeyboardEvent) => {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      trigger();
    }
  };
}

// Trip timeline: totals for the whole trip (travel time, legs, nights on
// trains) plus a "days in city" input per stop. Days live in the planner
// store and the URL (`d=`); this component only reads state and calls
// store.setDaysInCity.

import type { PlannerState } from "../../state/planner-store.ts";
import { defineComponent } from "../runtime/component.ts";
import { html } from "../runtime/html.ts";
import { tryUseAppContext } from "../runtime/context.ts";
import { formatMinutes } from "../runtime/format.ts";
import { MAX_DAYS_IN_CITY } from "../../state/planner-url-state.ts";
import { summarizeTimeline } from "../../data/itinerary.ts";

defineComponent("ae-trip-timeline", (host) => {
  host.setAttribute("aria-label", "Trip timeline");

  // A commit re-renders the whole component, which would drop focus from the
  // input the user just tabbed into. Remember which stop should keep focus.
  let refocusCityIndex: number | null = null;
  let lastSegments: PlannerState["segments"] | undefined;
  let lastDays: number[] = [];

  host.addEventListener("change", (event) => {
    const target = event.target;
    if (!(target instanceof HTMLInputElement) || !target.dataset.cityId) {
      return;
    }
    const ctx = tryUseAppContext();
    if (!ctx) return;
    const active = document.activeElement;
    const focusedIndex =
      active instanceof HTMLElement && host.contains(active) && active !== target
        ? active.dataset.stopIndex
        : undefined;
    refocusCityIndex = focusedIndex === undefined ? null : Number.parseInt(focusedIndex, 10);
    ctx.store.setDaysInCity(target.dataset.cityId, target.value);
    if (refocusCityIndex !== null) {
      const index = refocusCityIndex;
      refocusCityIndex = null;
      queueMicrotask(() => {
        host.querySelector<HTMLInputElement>(`input[data-stop-index="${String(index)}"]`)?.focus();
      });
    }
  });

  return {
    render() {
      const ctx = tryUseAppContext();
      if (!ctx) return html``;
      const state = ctx.state();
      if (state.trip.length < 2 || state.segments.length < state.trip.length - 1) {
        return html``;
      }

      const days = state.trip.map((id) => state.daysInCity?.[id] ?? 0);
      if (lastSegments === state.segments && days.every((d, index) => d === lastDays[index])) return null;
      lastSegments = state.segments;
      lastDays = days;
      const legs = ctx.segmentsOf(state).map((segment) =>
        segment
          ? { minutes: segment.time, night: segment.hops?.some((hop) => hop.night) === true }
          : null
      );
      const summary = summarizeTimeline(legs, days);

      const stats: [string, string][] = [
        ["Travel time", formatMinutes(summary.totalMinutes)],
        ["Legs", String(summary.legCount)],
        ["Nights on trains", String(summary.nightsOnTrains)]
      ];
      if (summary.daysInCities > 0) {
        stats.push(["Days in cities", String(summary.daysInCities)]);
        stats.push([
          summary.daysInCities > 0 && days.some((value) => value === 0)
            ? "Trip length (at least)"
            : "Trip length",
          `${summary.tripDays} days`
        ]);
      }

      return html`
        <section class="tl-summary" aria-labelledby="tl-heading">
          <h2 id="tl-heading" class="tl-heading">Trip timeline</h2>
          <dl class="tl-stats">
            ${stats.map(
              ([label, value]) => html`<div class="tl-stat"><dt>${label}</dt><dd>${value}</dd></div>`
            )}
          </dl>
          ${summary.unroutedLegs > 0
            ? html`<p class="tl-warn" role="status">${`${summary.unroutedLegs} ${
                summary.unroutedLegs === 1 ? "leg has" : "legs have"
              } no rail route. Travel time excludes missing legs.`}</p>`
            : null}
          <ol class="tl-days" aria-label="Days in each city">
            ${state.trip.map((id, index) => {
              const name = ctx.graph.cityMap[id]?.name ?? id;
              const inputId = `tl-days-${String(index)}`;
              return html`
                <li class="tl-day">
                  <label for=${inputId}>${name}</label>
                  <input
                    id=${inputId}
                    class="tl-days-input"
                    type="number"
                    inputmode="numeric"
                    min="0"
                    max=${String(MAX_DAYS_IN_CITY)}
                    step="1"
                    placeholder="0"
                    data-city-id=${id}
                    data-stop-index=${String(index)}
                    .value=${days[index] ? String(days[index]) : ""}
                    aria-label=${`Days in ${name}`}
                  />
                  <span class="tl-unit" aria-hidden="true">days</span>
                </li>
              `;
            })}
          </ol>
        </section>
      `;
    }
  };
});

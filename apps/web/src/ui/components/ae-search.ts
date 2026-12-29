// City search input + results dropdown.
//
// The input is built imperatively once and reused across renders so that
// typing in it does not blow away the focused element on every keystroke.
// Only the dropdown re-renders reactively when search results, the open
// flag, or the query change.
//
// The dropdown never goes silently blank: results show as a listbox, an
// in-flight search shows "Searching…" (after a short grace period so fast
// answers do not flicker), and an answered-but-empty search explains itself
// ("No station found for 'Lisbon'. Portugal isn't covered yet.").

import "./ae-search.css";
import { createDiagnostics, summarizeError } from "../../app-shell/diagnostics.ts";
import { defineComponent } from "../runtime/component.ts";
import { html } from "../runtime/html.ts";
import { tryUseAppContext } from "../runtime/context.ts";
import { populationFact } from "../runtime/city-facts.ts";
import { explainNoResult, formatCountryList, normalizeForCoverage, transitDirections } from "../runtime/coverage.ts";
import { beginSearchSession, endSearchSession, searchActive } from "../runtime/sheet-state.ts";
import { signal } from "../runtime/signal.ts";
import type { PlannerCity } from "../../types/planner-dataset.ts";
import { createBlurCloseGuard } from "./search-blur-guard.ts";

const diagnostics = createDiagnostics("web/ui/search");

const LISTBOX_ID = "sr";
const OPTION_ID_PREFIX = "sr-opt-";

// Debounce window for keystroke → planner.searchCities. The store's
// searchVersion counter already discards stale results, so the user-
// visible behaviour is correct without this; the debounce is hygiene
// — it stops the worker burning CPU on transient queries the user
// will overwrite within 100ms (e.g. typing "Berlin" used to fire 6
// round-trips; with the debounce that's 1).
//
const SEARCH_DEBOUNCE_MS = 32;

// How long a search may be in flight before we say "Searching…". Longer than a
// normal answer (a few ms) so the note does not flash on every keystroke, short
// enough that a worker busy merging geometry never looks like an empty result.
const SEARCHING_NOTE_DELAY_MS = 250;

defineComponent("ae-search", (host) => {
  // An exact request for Tirana must still offer the Albanian track map
  // when the fuzzy search finds Sartirana in Italy. Keep keyboard and
  // pointer selection on the same visible result set.
  let visibleMatches: readonly PlannerCity[] = [];
  let inputNode: HTMLInputElement | null = null;
  let dropdownNode: HTMLDivElement | null = null;
  let noteNode: HTMLDivElement | null = null;
  let liveNode: HTMLDivElement | null = null;
  let initialized = false;
  // Index of the currently aria-activedescendant-highlighted option.
  // -1 means "no highlight"; the input still owns DOM focus.
  let activeIndex = -1;
  let lastResultsKey = "";
  let lastNoteKey = "";
  let typedDuringBoot = false;
  let pendingSearchTimeoutId = 0;
  let pendingSearchValue: string | null = null;
  let searchingTimerId = 0;
  // Flips true once a search has been in flight longer than the grace period.
  const searchingVisible = signal(false);

  function syncActiveDescendant(): void {
    if (!inputNode || !dropdownNode) return;
    if (activeIndex < 0) {
      inputNode.removeAttribute("aria-activedescendant");
    } else {
      inputNode.setAttribute(
        "aria-activedescendant",
        `${OPTION_ID_PREFIX}${activeIndex}`
      );
    }
    const options = dropdownNode.querySelectorAll<HTMLDivElement>(".sri");
    options.forEach((option, index) => {
      if (index === activeIndex) {
        option.setAttribute("aria-selected", "true");
        option.classList.add("kbnav");
        option.scrollIntoView({ block: "nearest" });
      } else {
        option.setAttribute("aria-selected", "false");
        option.classList.remove("kbnav");
      }
    });
  }

  function moveActive(delta: number, count: number): void {
    if (count === 0) {
      activeIndex = -1;
    } else if (activeIndex < 0) {
      activeIndex = delta > 0 ? 0 : count - 1;
    } else {
      activeIndex = (activeIndex + delta + count) % count;
    }
    syncActiveDescendant();
  }

  function enterChoice(value: string) {
    if (activeIndex >= 0) return visibleMatches[activeIndex];
    if (visibleMatches.length === 1) return visibleMatches[0];
    const query = normalizeForCoverage(value);
    const exact = visibleMatches.filter(city => normalizeForCoverage(city.name) === query);
    return exact.length === 1 ? exact[0] : undefined;
  }

  const blurGuard = createBlurCloseGuard({
    close: () => {
      tryUseAppContext()?.search.setOpen(false);
      endSearchSession();
    },
    isFocused: () => host.contains(document.activeElement)
  });

  function ensureScaffolding(): void {
    if (initialized) return;

    const wrapper = document.createElement("div");
    wrapper.className = "sb";

    const input = document.createElement("input");
    input.id = "sinput";
    input.type = "text";
    input.placeholder = "Search for a starting city";
    input.autocomplete = "off";
    input.setAttribute("role", "combobox");
    input.setAttribute("aria-autocomplete", "list");
    input.setAttribute("aria-controls", LISTBOX_ID);
    input.setAttribute("aria-expanded", "false");
    input.setAttribute("aria-label", "Search for a city to add to your trip");

    wrapper.addEventListener("focusout", () => blurGuard.onBlur());
    const clear = document.createElement("button");
    clear.type = "button";
    clear.className = "search-clear";
    clear.setAttribute("aria-label", "Clear search");
    clear.textContent = "×";
    clear.addEventListener("mousedown", event => event.preventDefault());
    clear.addEventListener("click", () => {
      input.focus();
      input.value = "";
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });

    input.addEventListener("focus", () => {
      blurGuard.cancel();
      // On the mobile bottom sheet this lifts the sheet so results have room.
      beginSearchSession();
    });
    input.addEventListener("input", () => {
      const liveCtx = tryUseAppContext();
      if (!liveCtx) {
        typedDuringBoot = true;
        return;
      }
      typedDuringBoot = false;
      blurGuard.cancel();
      if (!searchActive.peek()) beginSearchSession();
      activeIndex = -1;
      // Invalidate actions immediately, even while the next query is
      // debounced. A rapid tap must never open the previous country's map.
      pendingSearchValue = input.value;
      visibleMatches = [];
      if (noteNode) noteNode.style.display = "none";
      if (dropdownNode) dropdownNode.style.display = "none";
      input.setAttribute("aria-expanded", "false");
      input.removeAttribute("aria-activedescendant");
      liveCtx.search.setOpen(true);
      diagnostics.debug("search input changed", { query: input.value });
      window.clearTimeout(pendingSearchTimeoutId);
      const publish = () => {
        const query = pendingSearchValue ?? "";
        pendingSearchValue = null;
        pendingSearchTimeoutId = 0;
        void liveCtx.store.setSearchQuery(query).catch((error: unknown) => {
          diagnostics.error("setSearchQuery failed", { error: summarizeError(error) });
        });
      };
      // Clearing bumps the store's search version before a late answer can land.
      if (!input.value) publish();
      else pendingSearchTimeoutId = window.setTimeout(publish, SEARCH_DEBOUNCE_MS);
    });
    input.addEventListener("keydown", (event: KeyboardEvent) => {
      // Some IMEs finish composition just before the confirming keydown.
      if (event.isComposing || event.keyCode === 229) return;
      const liveCtx = tryUseAppContext();
      if (!liveCtx) return;
      const matches = visibleMatches;
      if (event.key === "ArrowDown") {
        if (matches.length === 0) return;
        event.preventDefault();
        liveCtx.search.setOpen(true);
        moveActive(1, matches.length);
        return;
      }
      if (event.key === "ArrowUp") {
        if (matches.length === 0) return;
        event.preventDefault();
        liveCtx.search.setOpen(true);
        moveActive(-1, matches.length);
        return;
      }
      if (event.key === "Enter") {
        const picked = enterChoice(input.value);
        if (!picked) return;
        event.preventDefault();
        diagnostics.info("selected search result via keyboard", {
          city_id: picked.id,
          city_name: picked.name
        });
        input.value = "";
        liveCtx.search.onSelectResult(picked.id);
        endSearchSession(true);
        activeIndex = -1;
        return;
      }
      if (event.key === "Escape") {
        liveCtx.search.setOpen(false);
        activeIndex = -1;
        syncActiveDescendant();
        input.blur();
        endSearchSession(true);
      }
    });

    const dropdown = document.createElement("div");
    dropdown.id = LISTBOX_ID;
    dropdown.style.display = "none";
    dropdown.setAttribute("role", "listbox");
    dropdown.setAttribute("aria-label", "Search results");
    dropdown.addEventListener("click", (event: Event) => {
      const liveCtx = tryUseAppContext();
      if (!liveCtx) return;
      const target = event.target;
      if (!(target instanceof Element)) return;
      const item = target.closest(".sri");
      if (!item) return;
      // data-city is the display name (kept for tests/selectors); the
      // canonical id travels in data-city-id.
      const cityId = item.getAttribute("data-city-id");
      if (cityId === null) return;
      diagnostics.info("selected search result", { city_id: cityId });
      input.value = "";
      liveCtx.search.onSelectResult(cityId);
      endSearchSession(true);
    });

    // Explanatory panel for the "searching" and "nothing found" states. It is
    // positioned exactly like the listbox but is not part of it (a listbox may
    // only contain options). Announced via the sr-only live region below.
    const note = document.createElement("div");
    note.className = "sr-note";
    note.id = "sr-note";
    note.style.display = "none";

    const live = document.createElement("div");
    live.className = "sr-only";
    live.setAttribute("role", "status");
    live.setAttribute("aria-live", "polite");
    live.setAttribute("aria-atomic", "true");
    live.id = "sr-live";

    const field = document.createElement("div");
    field.className = "search-field";
    field.append(input);
    wrapper.append(field, dropdown, note, live, clear);
    host.replaceChildren(wrapper);
    inputNode = input;
    dropdownNode = dropdown;
    noteNode = note;
    liveNode = live;
    initialized = true;
  }

  function setSearchingTimer(active: boolean): void {
    if (!active) {
      window.clearTimeout(searchingTimerId);
      searchingTimerId = 0;
      searchingVisible.set(false);
      return;
    }
    if (searchingTimerId !== 0 || searchingVisible.peek()) return;
    searchingTimerId = window.setTimeout(() => {
      searchingTimerId = 0;
      searchingVisible.set(true);
    }, SEARCHING_NOTE_DELAY_MS);
  }

  return {
    dispose() {
      blurGuard.cancel();
      window.clearTimeout(pendingSearchTimeoutId);
      pendingSearchValue = null;
      setSearchingTimer(false);
    },
    render() {
      ensureScaffolding();
      const ctx = tryUseAppContext();
      if (!ctx || !inputNode || !dropdownNode || !noteNode || !liveNode) {
        return null;
      }

      if (typedDuringBoot) {
        typedDuringBoot = false;
        if (inputNode.value && document.activeElement === inputNode) {
          inputNode.dispatchEvent(new Event("input", { bubbles: true }));
        }
      }
      const state = ctx.state();
      const isOpen = ctx.search.isOpen();
      const insertAt = ctx.search.pendingInsertAt();
      const searchingNoteAllowed = searchingVisible();

      // When the user clicks "Insert stop here" between two trip stops
      // we open the search panel and ask the input to take focus. The
      // placeholder also flips to give context — the user came in from
      // a gap-insert affordance, not a generic search.
      const beforeId = insertAt !== null ? state.trip[insertAt - 1] : undefined;
      const afterId = insertAt !== null ? state.trip[insertAt] : undefined;
      if (beforeId && afterId) {
        const beforeStop = ctx.graph.cityMap[beforeId]?.name ?? beforeId;
        const afterStop = ctx.graph.cityMap[afterId]?.name ?? afterId;
        inputNode.placeholder = `Insert a city between ${beforeStop} and ${afterStop}…`;
      } else {
        inputNode.placeholder = state.trip.length ? "Add another city" : "Search for a starting city";
      }
      if (insertAt !== null && !host.contains(document.activeElement)) inputNode.focus();

      // Sync input value without disturbing focus/cursor.
      if (pendingSearchValue === null && inputNode !== document.activeElement && inputNode.value !== state.searchQuery) {
        inputNode.value = state.searchQuery;
      }

      const query = state.searchQuery.trim();
      const wantOpen = isOpen && pendingSearchValue === null && query.length >= 1;
      const explanation = wantOpen && !state.searchPending && state.searchSettledQuery === query
        ? explainNoResult(query, ctx.coveredCountries) : null;
      const country = explanation?.country;
      const trackCountry = ctx.showInfrastructure && country &&
        (ctx.hasInfrastructure?.(country) ?? ["Albania", "Belarus", "Russia"].includes(country)) &&
        !state.searchResults.some(city => normalizeForCoverage(city.name) === normalizeForCoverage(query) ||
          (ctx.hasInfrastructure && city.country === country && explanation.kind === "partial-country"))
        ? country : null;
      const matches = !explanation || trackCountry ? [] : state.searchResults;
      visibleMatches = matches;
      const showDropdown = wantOpen && matches.length > 0;

      // Tile arrivals and filter changes can re-render the shell between
      // pointerdown and click. Keep unchanged options mounted and focusable.
      const resultsKey = matches.map(city =>
        city.id + (state.trip.includes(city.id) ? "*" : "")
      ).join("|");
      if (resultsKey !== lastResultsKey) {
        lastResultsKey = resultsKey;
        activeIndex = -1;
        dropdownNode.replaceChildren(
          ...matches.map((city, index) =>
            renderResult(city, state.trip.includes(city.id), index, ctx.showInterest)
          )
        );
      }
      dropdownNode.style.display = showDropdown ? "block" : "none";
      inputNode.setAttribute("aria-expanded", showDropdown ? "true" : "false");
      syncActiveDescendant();

      // Explanatory note when there is nothing to list.
      const waiting = wantOpen && !state.searchError && matches.length === 0 && (state.searchPending || state.searchSettledQuery !== query);
      setSearchingTimer(waiting);

      let liveText = "";
      if (wantOpen && state.searchError) {
        lastNoteKey = "";
        liveText = state.searchError;
        noteNode.replaceChildren(html`<p class="sr-note-title">${liveText}</p>`);
        noteNode.style.display = "block";
      } else if (explanation && matches.length === 0) {
        const previous = ctx.graph.cityMap[state.trip[(insertAt ?? state.trip.length) - 1] ?? ""];
        const from = previous ? [previous.name, previous.country].join(", ") : undefined;
        const to = explanation.country && explanation.kind !== "uncovered-country"
          ? [query, explanation.country].join(", ") : query;
        const href = transitDirections(to, from);
        const showTracks = ctx.showInfrastructure;
        const stations = ctx.mappedStations?.(query, trackCountry ?? undefined) ?? [];
        const noteKey = href + explanation.message + stations.map(s => s.name).join();
        if (noteKey !== lastNoteKey) {
          lastNoteKey = noteKey;
          const operatorCountry = trackCountry ?? stations[0]?.country;
          const timetable = operatorCountry && ctx.operatorTimetable?.(operatorCountry);
          const tracks = showTracks && trackCountry
            ? html`<button type="button" class="track-map-link" onclick=${() => {
                ctx.search.setOpen(false);
                endSearchSession(true);
                showTracks(trackCountry);
              }}>View railway tracks only</button>` : null;
          noteNode.replaceChildren(
            html`
              <p class="sr-note-title">${stations.length ? "Mapped stations · no train times here" : explanation.message}</p>
              ${stations.map(station => html`<button class="track-map-link" type="button" onclick=${() => {
                ctx.search.setOpen(false);
                endSearchSession(true);
                ctx.locateStation?.(station);
              }}>Locate ${station.name} · ${station.country}</button>`)}
              ${tracks}
              ${timetable ? html`<a class="transit-link" href=${timetable} target="_blank" rel="noopener noreferrer">Check operator timetable ↗</a>` : null}
              <a class="transit-link" href=${href} target="_blank" rel="noopener noreferrer">Check public transport on Google Maps ↗</a>
              <p class="sr-note-hint">Stops in this dataset: ${formatCountryList(ctx.coveredCountries)}.</p>
            `
          );
        }
        noteNode.style.display = "block";
        liveText = `${explanation.message} Stops in this dataset: ${formatCountryList(ctx.coveredCountries)}.`;
      } else if (waiting && searchingNoteAllowed) {
        lastNoteKey = "";
        noteNode.replaceChildren(html`<p class="sr-note-title">Searching…</p>`);
        noteNode.style.display = "block";
        liveText = "Searching";
      } else {
        noteNode.style.display = "none";
        if (showDropdown) {
          liveText = `${matches.length} ${matches.length === 1 ? "result" : "results"} available`;
        }
      }
      if (liveNode.textContent !== liveText) {
        liveNode.textContent = liveText;
      }

      return null;
    }
  };
});

function renderResult(
  city: PlannerCity,
  isActive: boolean,
  index: number,
  showInterest: boolean
): DocumentFragment {
  const dots: DocumentFragment[] = [];
  if (showInterest && city.wiki !== null) {
    const filled = Math.ceil(city.interest / 2);
    for (let i = 0; i < 5; i += 1) {
      const on = i < filled;
      dots.push(html`<i class=${on ? "on" : ""}></i>`);
    }
  }
  // Only real population data is shown; derived estimates are hidden.
  const population = populationFact(city);
  const detail = population ? `${city.country} · ${population}` : city.country;

  return html`
    <div
      class=${`sri${isActive ? " act" : ""}`}
      id=${`${OPTION_ID_PREFIX}${index}`}
      role="option"
      aria-selected="false"
      data-city=${encodeURIComponent(city.name)}
      data-city-id=${city.id}
    >
      <span class="sn">${city.name}</span>
      <span class="sc">${detail}</span>
      <span class="sq" aria-hidden="true">${dots}</span>
    </div>
  `;
}

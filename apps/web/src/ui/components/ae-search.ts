// City search input + results dropdown.
//
// The input is built imperatively once and reused across renders so that
// typing in it does not blow away the focused element on every keystroke.
// Only the dropdown re-renders reactively when search results, the open
// flag, or the query change.

import { createDiagnostics, summarizeError } from "../../app-shell/diagnostics.ts";
import { defineComponent } from "../runtime/component.ts";
import { html } from "../runtime/html.ts";
import { tryUseAppContext } from "../runtime/context.ts";
import { formatPopulation } from "../runtime/format.ts";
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
// 80ms is below the keypress-to-feedback perceptual boundary (~100ms
// for fast typists) so the user never feels the wait.
const SEARCH_DEBOUNCE_MS = 80;

defineComponent("ae-search", (host) => {
  let inputNode: HTMLInputElement | null = null;
  let dropdownNode: HTMLDivElement | null = null;
  let initialized = false;
  // Index of the currently aria-activedescendant-highlighted option.
  // -1 means "no highlight"; the input still owns DOM focus.
  let activeIndex = -1;
  let lastResultsKey = "";
  let pendingSearchTimeoutId = 0;
  let pendingSearchValue: string | null = null;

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

  function ensureScaffolding(): void {
    if (initialized) return;

    const ctx = tryUseAppContext();
    const wrapper = document.createElement("div");
    wrapper.className = "sb";

    const input = document.createElement("input");
    input.id = "sinput";
    input.type = "text";
    input.placeholder = "Search a city...";
    input.autocomplete = "off";
    input.setAttribute("role", "combobox");
    input.setAttribute("aria-autocomplete", "list");
    input.setAttribute("aria-controls", LISTBOX_ID);
    input.setAttribute("aria-expanded", "false");
    input.setAttribute("aria-label", "Search for a city to add to your trip");

    // A pending blur-close (scheduled when a result was clicked) must not
    // outlive new interaction, or it closes the dropdown the user just
    // reopened by typing the next query. See search-blur-guard.ts.
    const blurGuard = createBlurCloseGuard({
      close: () => tryUseAppContext()?.search.setOpen(false),
      isFocused: () => document.activeElement === input
    });

    input.addEventListener("focus", () => {
      blurGuard.cancel();
    });
    input.addEventListener("input", () => {
      const liveCtx = tryUseAppContext();
      if (!liveCtx) return;
      blurGuard.cancel();
      activeIndex = -1;
      liveCtx.search.setOpen(true);
      diagnostics.debug("search input changed", { query: input.value });

      // Debounce the worker round-trip. We DO NOT debounce the open
      // state above — the dropdown should react to typing immediately
      // (showing the previous query's results until the new ones land).
      pendingSearchValue = input.value;
      window.clearTimeout(pendingSearchTimeoutId);
      // Empty query bypasses the debounce so the dropdown clears
      // instantly when the user backspaces to nothing.
      const delay = pendingSearchValue.length === 0 ? 0 : SEARCH_DEBOUNCE_MS;
      pendingSearchTimeoutId = window.setTimeout(() => {
        const query = pendingSearchValue ?? "";
        pendingSearchValue = null;
        pendingSearchTimeoutId = 0;
        void liveCtx.store.setSearchQuery(query).catch((error: unknown) => {
          diagnostics.error("setSearchQuery failed", { error: summarizeError(error) });
        });
      }, delay);
    });
    input.addEventListener("blur", () => {
      blurGuard.onBlur();
    });
    input.addEventListener("keydown", (event: KeyboardEvent) => {
      const liveCtx = tryUseAppContext();
      if (!liveCtx) return;
      const matches = liveCtx.store.getState().searchResults;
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
        if (activeIndex < 0 || activeIndex >= matches.length) return;
        const picked = matches[activeIndex];
        if (!picked) return;
        event.preventDefault();
        diagnostics.info("selected search result via keyboard", {
          city_id: picked.id,
          city_name: picked.name
        });
        liveCtx.search.onSelectResult(picked.id);
        activeIndex = -1;
        return;
      }
      if (event.key === "Escape") {
        liveCtx.search.setOpen(false);
        activeIndex = -1;
        syncActiveDescendant();
        input.blur();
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
      liveCtx.search.onSelectResult(cityId);
    });

    wrapper.append(input, dropdown);
    host.replaceChildren(wrapper);
    inputNode = input;
    dropdownNode = dropdown;
    initialized = true;
    void ctx;
  }

  return {
    render() {
      ensureScaffolding();
      const ctx = tryUseAppContext();
      if (!ctx || !inputNode || !dropdownNode) {
        return null;
      }

      const state = ctx.state();
      const isOpen = ctx.search.isOpen();
      const insertAt = ctx.search.pendingInsertAt();

      // When the user clicks "Insert stop here" between two trip stops
      // we open the search panel and ask the input to take focus. The
      // placeholder also flips to give context — the user came in from
      // a gap-insert affordance, not a generic search.
      if (insertAt !== null) {
        const beforeId = state.trip[insertAt - 1] ?? "";
        const afterId = state.trip[insertAt] ?? "";
        const beforeStop = ctx.graph.cityMap[beforeId]?.name ?? beforeId;
        const afterStop = ctx.graph.cityMap[afterId]?.name ?? afterId;
        inputNode.placeholder = `Insert a city between ${beforeStop} and ${afterStop}…`;
        if (document.activeElement !== inputNode) {
          inputNode.focus();
        }
      } else {
        inputNode.placeholder = "Search a city...";
      }

      // Sync input value without disturbing focus/cursor.
      if (inputNode !== document.activeElement && inputNode.value !== state.searchQuery) {
        inputNode.value = state.searchQuery;
      }

      const matches = state.searchResults;
      const showDropdown =
        isOpen && state.searchQuery.trim().length >= 1 && matches.length > 0;

      // Reset the highlighted option whenever the result set actually
      // changes (otherwise activeIndex can dangle past the new count).
      const resultsKey = matches.map((city) => city.name).join(" ");
      if (resultsKey !== lastResultsKey) {
        lastResultsKey = resultsKey;
        if (activeIndex >= matches.length) {
          activeIndex = -1;
        }
      }

      // Replace dropdown contents.
      dropdownNode.replaceChildren(
        ...matches.map((city, index) =>
          renderResult(city, state.trip.includes(city.id), index)
        )
      );
      dropdownNode.style.display = showDropdown ? "block" : "none";
      inputNode.setAttribute("aria-expanded", showDropdown ? "true" : "false");
      syncActiveDescendant();

      return null;
    }
  };
});

function renderResult(
  city: PlannerCity,
  isActive: boolean,
  index: number
): DocumentFragment {
  const dots: DocumentFragment[] = [];
  const filled = Math.ceil(city.interest / 2);
  for (let i = 0; i < 5; i += 1) {
    const on = i < filled;
    dots.push(html`<i class=${on ? "on" : ""}></i>`);
  }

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
      <span class="sc">${`${city.country} · ${formatPopulation(city.pop)}`}</span>
      <span class="sq" aria-hidden="true">${dots}</span>
    </div>
  `;
}

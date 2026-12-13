import { createDiagnostics } from "../app-shell/diagnostics.ts";
import type { PlannerCity } from "../types/planner-dataset.ts";
import { MAX_DAYS_IN_CITY } from "./planner-url-state.ts";
import type {
  PlannerEngine,
  PlannerReachableDistances,
  PlannerSegment,
  PlannerSuggestion
} from "../types/planner-engine.ts";

const DEFAULT_MAX_LEG_MINUTES = 1440;
const diagnostics = createDiagnostics("web/state/planner-store");

export interface PlannerState {
  distFromLast: PlannerReachableDistances;
  showTravelTimes?: boolean;
  directTimes?: PlannerReachableDistances;
  filterInterest: number;
  filterPop: number;
  /**
   * False until the user explicitly touches the population slider /
   * inline edit. While false, the shell auto-adjusts filterPop based
   * on the map zoom level (see auto-pop-scale.ts). The Reset button
   * flips it back to false and re-derives from the current zoom.
   */
  popFilterManual: boolean;
  legDynMax: number;
  legMax: number;
  legMin: number;
  searchQuery: string;
  searchResults: PlannerCity[];
  /** True while a search request for `searchQuery` is awaiting the engine. */
  searchPending: boolean;
  /**
   * The (trimmed) query `searchResults` answers. Lets the UI tell "no
   * station matches this query" (settled === query, zero results) apart from
   * "results not back yet" (pending) and from stale results of an older query.
   */
  searchSettledQuery: string;
  segments: (PlannerSegment | null)[];
  suggestions: PlannerSuggestion[];
  /** Ordered canonical city ids. Resolve display data via the city map. */
  trip: string[];
  /** Planned days in each trip city (keyed by id, only values > 0). */
  daysInCity?: Record<string, number>;
}

export interface PlannerStoreSnapshot {
  /** Ordered canonical city ids; unknown ids are dropped on restore. */
  trip?: string[];
  /** Days in city keyed by id; ids outside the restored trip are ignored. */
  daysInCity?: Record<string, number>;
  filterInterest?: number | string;
  filterPop?: number | string;
  /**
   * When omitted from the snapshot we treat the pop filter as
   * "auto" — sharing a link with someone shouldn't pin them to a
   * specific population threshold unless the sender explicitly chose
   * one. The URL-state codec only serializes this when true.
   */
  popFilterManual?: boolean;
  legMin?: number | string;
  legMax?: number | string;
  searchQuery?: string;
  mapView?: { zoom: number; lat: number; lon: number } | null;
}

export type PlannerStateListener = (state: PlannerState) => void;
export type PlannerStatusListener = (text: string) => void;

export interface PlannerStoreOptions {
  cities: PlannerCity[];
  planner: PlannerEngine;
  onStateChange?: PlannerStateListener;
  onStatusChange?: PlannerStatusListener;
}

export interface PlannerStore {
  getState(): PlannerState;
  subscribe(listener: PlannerStateListener): () => void;
  initialize(): void;
  restoreState(snapshot: PlannerStoreSnapshot | null | undefined): Promise<void>;
  toggleCity(id: string): Promise<boolean>;
  removeStop(index: number): Promise<boolean>;
  addStopAfter(index: number, id: string): Promise<boolean>;
  /**
   * Insert a city at an arbitrary index. Used by both the
   * insert-between-stops UX (click a route segment) and the undo
   * affordance after a removal — both want surgical control over the
   * insertion index rather than the "always last+1" semantics of
   * addStopAfter.
   */
  insertStop(index: number, id: string): Promise<boolean>;
  reorderTrip(fromIndex: number, toIndex: number): Promise<boolean>;
  startTrip(ids: string[]): Promise<boolean>;
  applyOrder(order: string[]): Promise<boolean>;
  clearTrip(): Promise<boolean>;
  /** Sets days in a trip city (0 clears it). Ignored for cities not in the trip. */
  setDaysInCity(id: string, days: number | string): void;
  setSearchQuery(value: string): Promise<boolean>;
  setFilterInterest(value: number | string): void;
  setFilterPop(value: number | string): void;
  /**
   * Auto-mode write: updates filterPop without flipping popFilterManual,
   * so the user's "auto" intent is preserved across view-change events.
   * No-op when popFilterManual is already true.
   */
  setAutoFilterPop(value: number | string): void;
  /** Restore "auto" mode for the pop filter and re-emit state. */
  clearManualFilterPop(): void;
  setTravelTimesVisible(show: boolean): void;
  setDirectTimes(times?: PlannerReachableDistances): void;
  setLegRange(args: { min: number | string; max: number | string }): void;
}

export function createPlannerStore({
  cities,
  planner,
  onStateChange,
  onStatusChange
}: PlannerStoreOptions): PlannerStore {
  const state: PlannerState = {
    distFromLast: {},
    filterInterest: cities[0]?.wiki !== undefined ? 1 : 5,
    filterPop: 100,
    popFilterManual: false,
    legDynMax: DEFAULT_MAX_LEG_MINUTES,
    legMax: DEFAULT_MAX_LEG_MINUTES,
    legMin: 0,
    searchQuery: "",
    searchResults: [],
    searchPending: false,
    searchSettledQuery: "",
    segments: [],
    suggestions: [],
    trip: [],
    daysInCity: {}
  };

  const knownCityIds = new Set<string>(cities.map((city) => city.id));

  let deriveVersion = 0;
  let requestedStops: string[] = [];
  let searchVersion = 0;
  const listeners = new Set<PlannerStateListener>();
  diagnostics.info("created planner store", {
    city_count: cities.length
  });

  function emitStateChange(): void {
    diagnostics.debug("emitting planner state change", summarizePlannerState(state));
    onStateChange?.(state);
    for (const listener of listeners) {
      listener(state);
    }
  }

  function emitStatus(text: string): void {
    onStatusChange?.(text);
  }

  // A slider at its right edge means unrestricted. Keep a narrower
  // manual ceiling through shorter networks without losing its value.
  let manualMax: number | null = null;
  function clampLegRange(): void {
    state.legMin = Math.min(state.legMin, state.legDynMax);
    state.legMax = Math.min(manualMax ?? state.legDynMax, state.legDynMax);
    state.legMin = Math.min(state.legMin, state.legMax);
  }

  function recomputeLegBounds(): void {
    if (state.trip.length < 1) {
      state.legDynMax = DEFAULT_MAX_LEG_MINUTES;
      clampLegRange();
      diagnostics.debug("reset leg bounds to defaults", {
        leg_dyn_max: state.legDynMax
      });
      return;
    }

    let maxTime = 0;
    for (const city of cities) {
      const travelTime = state.distFromLast[city.id];
      if (travelTime !== undefined && travelTime !== Infinity && travelTime > maxTime) {
        maxTime = travelTime;
      }
    }

    state.legDynMax = Math.max(60, Math.ceil(maxTime / 60) * 60);
    clampLegRange();
    diagnostics.debug("recomputed leg bounds", {
      leg_dyn_max: state.legDynMax,
      max_time: maxTime
    });
  }

  async function refreshDerivedTripState(version: number): Promise<boolean> {
    if (state.trip.length === 0) {
      state.distFromLast = {};
      state.segments = [];
      state.suggestions = [];
      diagnostics.debug("cleared derived trip state for empty trip", {
        derive_version: version
      });
      return true;
    }

    emitStatus("Updating trip…");
    diagnostics.debug("requesting derived trip state", {
      derive_version: version,
      trip: [...state.trip]
    });
    const derived = await planner.deriveTripPlan({ trip: [...state.trip] });
    if (deriveVersion !== version) {
      diagnostics.warn("discarded stale derived trip state", {
        requested_version: version,
        current_version: deriveVersion
      });
      return false;
    }

    state.distFromLast = derived.distFromLast;
    state.segments = derived.segments;
    state.suggestions = derived.suggestions;
    diagnostics.info("updated derived trip state", {
      derive_version: version,
      segment_count: state.segments.length,
      suggestion_count: state.suggestions.length,
      reachable_count: Object.keys(state.distFromLast || {}).length
    });
    return true;
  }

  async function syncTripState(): Promise<boolean> {
    state.directTimes = undefined;
    // A render can occur while the worker is still computing the new origin.
    if (requestedStops.at(-1) !== state.trip.at(-1)) state.distFromLast = {};
    const version = deriveVersion + 1;
    deriveVersion = version;
    // Search or tile updates can render before the worker replies. Only
    // the unchanged prefix still has valid routes. An absent segment is
    // pending, while a resolved null means there is no route.
    let shared = 0;
    while (shared < state.trip.length && state.trip[shared] === requestedStops[shared]) shared++;
    state.segments = state.segments.slice(0, Math.max(0, shared - 1));
    requestedStops = [...state.trip];

    const applied = await refreshDerivedTripState(version);
    if (!applied) {
      return false;
    }

    recomputeLegBounds();
    emitStateChange();
    return true;
  }

  async function syncSearchState(): Promise<boolean> {
    const query = String(state.searchQuery || "").trim();
    const version = searchVersion + 1;
    searchVersion = version;
    diagnostics.debug("syncing search state", {
      search_version: version,
      query
    });

    if (query.length < 1) {
      state.searchResults = [];
      state.searchPending = false;
      state.searchSettledQuery = "";
      diagnostics.debug("cleared search results for empty query", {
        search_version: version
      });
      emitStateChange();
      return true;
    }

    // Surface "in flight" so the UI can say "Searching…" instead of showing
    // an empty/hidden dropdown while the engine is busy.
    state.searchPending = true;
    emitStateChange();

    let results: PlannerCity[];
    try {
      results = await planner.searchCities({
        query,
        limit: 14
      });
    } catch (error) {
      if (searchVersion === version) {
        state.searchPending = false;
        emitStateChange();
      }
      throw error;
    }
    if (searchVersion !== version) {
      diagnostics.warn("discarded stale search results", {
        requested_version: version,
        current_version: searchVersion,
        query
      });
      return false;
    }

    state.searchResults = results;
    state.searchPending = false;
    state.searchSettledQuery = query;
    diagnostics.info("updated search results", {
      search_version: version,
      query,
      result_count: results.length
    });
    emitStateChange();
    return true;
  }

  function pruneDaysInCity(): void {
    const days = state.daysInCity;
    if (!days) return;
    const inTrip = new Set(state.trip);
    for (const id of Object.keys(days)) {
      if (!inTrip.has(id)) {
        delete days[id];
      }
    }
  }

  function mutateTrip(mutator: (trip: string[]) => void): Promise<boolean> {
    const beforeTrip = [...state.trip];
    mutator(state.trip);
    pruneDaysInCity();
    diagnostics.info("mutated trip", {
      before_trip: beforeTrip,
      after_trip: [...state.trip]
    });
    return syncTripState();
  }

  return {
    getState(): PlannerState {
      return state;
    },
    subscribe(listener: PlannerStateListener): () => void {
      diagnostics.debug("subscribed planner store listener", {
        listener_count_before: listeners.size
      });
      listeners.add(listener);
      return () => {
        diagnostics.debug("unsubscribed planner store listener", {
          listener_count_before: listeners.size
        });
        listeners.delete(listener);
      };
    },
    initialize(): void {
      diagnostics.info("initializing planner store");
      recomputeLegBounds();
      emitStateChange();
    },
    async restoreState(snapshot: PlannerStoreSnapshot | null | undefined): Promise<void> {
      diagnostics.info("restoring planner store from snapshot", {
        snapshot
      });
      const requestedTrip = Array.isArray(snapshot?.trip) ? snapshot.trip : [];
      const nextTrip = requestedTrip.filter((id) => knownCityIds.has(id));
      if (nextTrip.length !== requestedTrip.length) {
        diagnostics.warn("dropped unknown city ids while restoring trip", {
          requested: requestedTrip,
          dropped: requestedTrip.filter((id) => !knownCityIds.has(id))
        });
      }

      state.trip.splice(0, state.trip.length, ...nextTrip);
      state.daysInCity = {};
      for (const [id, value] of Object.entries(snapshot?.daysInCity ?? {})) {
        const days = clampInteger(value, 0, MAX_DAYS_IN_CITY);
        if (days > 0 && state.trip.includes(id)) {
          state.daysInCity[id] = days;
        }
      }
      state.filterInterest = clampInteger(snapshot?.filterInterest, 1, 10);
      state.filterPop = clampInteger(snapshot?.filterPop, 0, 1000);
      // Treat the pop filter as "auto" unless the sender of the snapshot
      // explicitly marked it manual. See the popFilterManual JSDoc.
      state.popFilterManual = snapshot?.popFilterManual === true;
      state.searchQuery = String(snapshot?.searchQuery || "");

      manualMax = null;
      state.legMin = 0;
      await syncTripState();

      if (snapshot?.legMin !== undefined || snapshot?.legMax !== undefined) {
        state.legMin = clampInteger(snapshot?.legMin, 0, state.legDynMax);
        state.legMax = clampInteger(snapshot?.legMax ?? state.legDynMax, 0, state.legDynMax);
        if (state.legMin > state.legMax) {
          [state.legMin, state.legMax] = [state.legMax, state.legMin];
        }
      }

      manualMax = state.legMax === state.legDynMax ? null : state.legMax;
      if (state.searchQuery.trim().length > 0) {
        await syncSearchState();
        return;
      }

      emitStateChange();
    },
    toggleCity(id: string): Promise<boolean> {
      return mutateTrip((trip) => {
        if (!knownCityIds.has(id)) {
          diagnostics.warn("ignored toggleCity for unknown city id", { id });
          return;
        }
        const existingIndex = trip.indexOf(id);
        if (existingIndex === 0 && trip.length >= 2) {
          if (trip[trip.length - 1] === id) {
            trip.pop();
          } else {
            trip.push(id);
          }
          return;
        }

        if (existingIndex >= 0) {
          trip.splice(existingIndex, 1);
          return;
        }

        trip.push(id);
      });
    },
    removeStop(index: number): Promise<boolean> {
      return mutateTrip((trip) => {
        trip.splice(index, 1);
      });
    },
    addStopAfter(index: number, id: string): Promise<boolean> {
      return mutateTrip((trip) => {
        if (!knownCityIds.has(id)) return;
        trip.splice(index + 1, 0, id);
      });
    },
    insertStop(index: number, id: string): Promise<boolean> {
      return mutateTrip((trip) => {
        if (!knownCityIds.has(id)) return;
        // Clamp out-of-bounds requests to the nearest valid insertion
        // index rather than rejecting them. Undo restores at the
        // original index, but the trip may have shrunk if other stops
        // were removed during the 5s window — clamping keeps the
        // operation idempotent rather than throwing.
        const clamped = Math.max(0, Math.min(index, trip.length));
        trip.splice(clamped, 0, id);
      });
    },
    reorderTrip(fromIndex: number, toIndex: number): Promise<boolean> {
      return mutateTrip((trip) => {
        if (fromIndex === toIndex) return;
        if (fromIndex < 0 || fromIndex >= trip.length) return;
        if (toIndex < 0 || toIndex > trip.length) return;
        const moved = trip.splice(fromIndex, 1)[0];
        if (moved === undefined) return;
        // Adjust the target index if we removed an item before it.
        const target = toIndex > fromIndex ? toIndex - 1 : toIndex;
        trip.splice(target, 0, moved);
      });
    },
    startTrip(ids: string[]): Promise<boolean> {
      if (state.trip.length || !ids.length || ids.some(id => !knownCityIds.has(id))) {
        return Promise.resolve(false);
      }
      return mutateTrip(trip => trip.push(...ids));
    },
    applyOrder(order: string[]): Promise<boolean> {
      const expected = [...state.trip].sort();
      if (order.length !== expected.length || [...order].sort().some((id, i) => id !== expected[i])) {
        return Promise.resolve(false);
      }
      return mutateTrip((trip) => trip.splice(0, trip.length, ...order));
    },
    clearTrip(): Promise<boolean> {
      return mutateTrip((trip) => {
        trip.splice(0, trip.length);
      });
    },
    setDaysInCity(id: string, value: number | string): void {
      if (!state.trip.includes(id)) {
        return;
      }
      const days = clampInteger(value, 0, MAX_DAYS_IN_CITY);
      const map = (state.daysInCity ??= {});
      if (days > 0) {
        map[id] = days;
      } else {
        delete map[id];
      }
      diagnostics.debug("updated days in city", { id, days });
      emitStateChange();
    },
    setSearchQuery(value: string): Promise<boolean> {
      state.searchQuery = String(value || "");
      diagnostics.debug("updated search query", {
        query: state.searchQuery
      });
      return syncSearchState();
    },
    setFilterInterest(value: number | string): void {
      state.filterInterest = clampInteger(value, 1, 10);
      diagnostics.debug("updated interest filter", {
        filter_interest: state.filterInterest
      });
      emitStateChange();
    },
    setFilterPop(value: number | string): void {
      const previous = state.filterPop;
      state.filterPop = clampInteger(value, 0, 1000);
      // Any explicit setFilterPop call is a manual override — slider
      // drag, inline edit, or restoring a manual-mode snapshot. Even
      // if the resulting value matches what auto would produce, the
      // user has expressed intent.
      const flipped = !state.popFilterManual;
      state.popFilterManual = true;
      diagnostics.debug("updated population filter (manual)", {
        filter_pop: state.filterPop,
        previous,
        flipped_to_manual: flipped
      });
      emitStateChange();
    },
    setAutoFilterPop(value: number | string): void {
      // Honour the user's manual override — auto writes are ignored
      // once popFilterManual is true. This keeps the per-frame
      // view-change listener cheap (no setState churn) and prevents
      // accidental zoom-driven nudges from undoing a slider drag.
      if (state.popFilterManual) {
        return;
      }
      const next = clampInteger(value, 0, 1000);
      if (next === state.filterPop) {
        return;
      }
      state.filterPop = next;
      diagnostics.debug("updated population filter (auto)", {
        filter_pop: state.filterPop
      });
      emitStateChange();
    },
    clearManualFilterPop(): void {
      if (!state.popFilterManual) return;
      state.popFilterManual = false;
      diagnostics.debug("restored auto-mode population filter");
      emitStateChange();
    },
    setTravelTimesVisible(show) {
      state.showTravelTimes = show;
      emitStateChange();
    },
    setDirectTimes(times) {
      state.directTimes = times;
      emitStateChange();
    },
    setLegRange({ min, max }: { min: number | string; max: number | string }): void {
      state.legMin = clampInteger(min, 0, state.legDynMax);
      state.legMax = clampInteger(max, 0, state.legDynMax);
      if (state.legMin > state.legMax) {
        [state.legMin, state.legMax] = [state.legMax, state.legMin];
      }
      manualMax = state.legMax === state.legDynMax ? null : state.legMax;
      diagnostics.debug("updated leg range", {
        leg_min: state.legMin,
        leg_max: state.legMax,
        leg_dyn_max: state.legDynMax
      });
      emitStateChange();
    }
  };
}

function clampInteger(
  value: number | string | undefined | null,
  min: number,
  max: number
): number {
  const parsed = typeof value === "number" ? Math.trunc(value) : Number.parseInt(String(value ?? ""), 10);
  if (Number.isNaN(parsed)) {
    return min;
  }

  return Math.max(min, Math.min(max, parsed));
}

function summarizePlannerState(state: PlannerState): Record<string, unknown> {
  return {
    trip: [...state.trip],
    trip_length: state.trip.length,
    filter_interest: state.filterInterest,
    filter_pop: state.filterPop,
    pop_filter_manual: state.popFilterManual,
    leg_min: state.legMin,
    leg_max: state.legMax,
    leg_dyn_max: state.legDynMax,
    search_query: state.searchQuery,
    search_result_count: state.searchResults.length,
    segment_count: state.segments.length,
    suggestion_count: state.suggestions.length,
    reachable_count: Object.keys(state.distFromLast || {}).length
  };
}

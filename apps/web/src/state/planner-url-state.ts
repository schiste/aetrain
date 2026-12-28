import { createDiagnostics } from "../app-shell/diagnostics.ts";
import { resolveCityIdRedirect } from "../data/city-id-redirects.ts";
import type { PlannerCity } from "../types/planner-dataset.ts";
import { MAX_DAYS_IN_CITY } from "./planner-limits.ts";
import type { PlannerStore, PlannerStoreSnapshot } from "./planner-store.ts";

// URL hash versions:
//   v2 (current, always written): `t=` is a comma list of canonical city ids.
//   v1 (legacy, read-only):       `t=` is a comma list of display names as the
//                                 old adapter produced them. Names can change
//                                 when the dataset grows, so they are migrated
//                                 to ids on read (resolvePlannerUrlTrip).
const URL_STATE_VERSION = "v2";
const LEGACY_URL_STATE_VERSION = "v1";
const STORE_COMMIT_DELAY_MS = 50;
const VIEW_COMMIT_DELAY_MS = 180;
const diagnostics = createDiagnostics("web/state/planner-url-state");

export interface PlannerUrlMapView {
  zoom: number;
  lat: number;
  lon: number;
}

type PlannerUrlVersion = typeof URL_STATE_VERSION | typeof LEGACY_URL_STATE_VERSION;

export interface ParsedPlannerUrlState {
  /** Hash format version the input was written in. */
  version: PlannerUrlVersion;
  /**
   * Raw trip tokens: canonical city ids for v2, display names for v1. Run
   * through resolvePlannerUrlTrip() before handing to the store.
   */
  trip: string[];
  /**
   * Optional `d=` list: days in city, positional with `trip` (index i is
   * the stay at trip stop i, 0 = unset). Present only when the hash carried
   * a `d=` segment, so hashes without it parse exactly as before.
   */
  days?: number[];
  filterInterest: number;
  filterPop: number;
  /**
   * True when the URL encodes an explicit `fpm=1` flag (= the sender
   * had manually pinned the pop slider before sharing). Absence or
   * `fpm=0` parses as false, which the store maps back to auto mode.
   */
  popFilterManual: boolean;
  legMin: number;
  legMax: number;
  searchQuery: string;
  mapView: PlannerUrlMapView | null;
}

export interface PlannerUrlMapSurface {
  getViewState(): PlannerUrlMapView | null;
  setViewState(view: PlannerUrlMapView): void;
  subscribeViewChange(listener: () => void): () => void;
}

export interface WritePlannerUrlHashArgs {
  plannerState: {
    trip: string[];
    /** Days in city keyed by city id; serialized positionally as `d=`. */
    daysInCity?: Readonly<Record<string, number>>;
    filterInterest: number;
    filterPop: number;
    popFilterManual: boolean;
    legMin: number;
    legMax: number;
    searchQuery: string;
  };
  mapView?: PlannerUrlMapView | null;
}

export function parsePlannerUrlHash(
  hash: string | null | undefined, defaultInterest = 5
): ParsedPlannerUrlState | null {
  const raw = String(hash || "").replace(/^#/, "");
  if (!raw) {
    diagnostics.debug("url hash empty, nothing to hydrate");
    return null;
  }

  const parts = raw.split(";");
  const version = parts[0];
  if (version !== URL_STATE_VERSION && version !== LEGACY_URL_STATE_VERSION) {
    diagnostics.warn("ignored unsupported planner url hash version", {
      hash,
      version
    });
    return null;
  }

  const state: ParsedPlannerUrlState = {
    version,
    trip: [],
    filterInterest: defaultInterest,
    filterPop: 100,
    popFilterManual: false,
    legMin: 0,
    legMax: 1440,
    searchQuery: "",
    mapView: null
  };

  for (const part of parts.slice(1)) {
    if (!part) {
      continue;
    }

    const [key = "", value = ""] = part.split("=");
    switch (key) {
      case "t":
        state.trip = value
          ? value.split(",").map((token) => decodeComponent(token)).filter((token) => Boolean(token))
          : [];
        break;
      case "d":
        state.days = value ? value.split(",").map(parseDays) : [];
        break;
      case "fi":
        state.filterInterest = parseInteger(value, state.filterInterest);
        break;
      case "fp":
        state.filterPop = parseInteger(value, state.filterPop);
        break;
      case "fpm":
        // fpm=1 means the snapshot's pop filter is a user-pinned
        // value. Anything else (absent, fpm=0, garbage) parses as
        // "auto", which is the safer default for shared links.
        state.popFilterManual = value === "1";
        break;
      case "ll": {
        const [min = "", max = ""] = value.split("-");
        state.legMin = parseInteger(min, state.legMin);
        state.legMax = parseInteger(max, state.legMax);
        break;
      }
      case "ui.q":
        state.searchQuery = decodeComponent(value);
        break;
      case "ui.map":
        state.mapView = parseMapView(value);
        break;
      default:
        break;
    }
  }

  diagnostics.info("parsed planner url hash", { ...state });
  return state;
}

export function writePlannerUrlHash({
  plannerState,
  mapView
}: WritePlannerUrlHashArgs): string {
  const segments = [URL_STATE_VERSION];
  segments.push(
    `t=${plannerState.trip.map((id) => encodeComponent(id)).join(",")}`
  );
  // `d=` is optional: only written when at least one stay is set, with
  // trailing unset stops trimmed, so URLs without stays are unchanged.
  const days = plannerState.trip.map((id) => normalizeDays(plannerState.daysInCity?.[id]));
  while (days.length > 0 && days[days.length - 1] === 0) {
    days.pop();
  }
  if (days.length > 0) {
    segments.push(`d=${days.join(",")}`);
  }
  segments.push(`fi=${plannerState.filterInterest}`);
  segments.push(`fp=${plannerState.filterPop}`);
  // Only serialize the manual flag when it's actually set — keeps
  // auto-mode URLs short and prevents shared links from accidentally
  // pinning the recipient to an obsolete population threshold.
  if (plannerState.popFilterManual) {
    segments.push(`fpm=1`);
  }
  segments.push(`ll=${plannerState.legMin}-${plannerState.legMax}`);

  if (plannerState.searchQuery.trim()) {
    segments.push(`ui.q=${encodeComponent(plannerState.searchQuery.trim())}`);
  }

  if (mapView) {
    segments.push(
      `ui.map=${encodeComponent(
        `${mapView.zoom.toFixed(3)}/${mapView.lat.toFixed(4)}/${mapView.lon.toFixed(4)}`
      )}`
    );
  }

  return `#${segments.join(";")}`;
}

export interface ResolvedPlannerUrlTrip {
  /** Canonical city ids, in order. Always safe to hand to the store. */
  trip: string[];
  /** Raw tokens that could not be resolved and were dropped. */
  dropped: string[];
  /** True when the input was v1 (names) and was migrated to ids. */
  migrated: boolean;
  /** v2 ids that were rewritten through the redirect map (old id -> new id). */
  redirected: Record<string, string>;
  /**
   * Days in city keyed by canonical id (only values > 0). Only v2 hashes
   * carry `d=`; for a repeated city the first stay wins.
   */
  daysInCity: Record<string, number>;
}

const LEGACY_ID_SUFFIX = /^(.*) \[([^\]]+)\]$/;

/**
 * Turns the raw trip tokens of a parsed hash into canonical city ids.
 *
 * v2: tokens are ids; an id missing from the dataset is first looked up in
 *     `cityIdRedirects` (old id -> current id, from the optional
 *     `city-id-redirects.json` artifact) and only dropped if that also fails.
 *     Redirect targets that duplicate an earlier trip stop are kept: a trip may
 *     legitimately revisit a city.
 * v1: tokens are legacy display names. Resolution order per token:
 *   1. exact match on the (disambiguated) display name, if unique;
 *   2. a `Name [city-id]` form whose id exists;
 *   3. the undisambiguated base name ("Baden") if exactly one city has it.
 * Anything else (including ambiguous names) is dropped, never guessed.
 */
export function resolvePlannerUrlTrip(
  parsed: Pick<ParsedPlannerUrlState, "version" | "trip" | "days">,
  cities: readonly PlannerCity[],
  cityIdRedirects?: Readonly<Record<string, string>>
): ResolvedPlannerUrlTrip {
  const trip: string[] = [];
  const dropped: string[] = [];
  const redirected: Record<string, string> = {};
  const daysInCity: Record<string, number> = {};

  if (parsed.version === URL_STATE_VERSION) {
    const ids = new Set(cities.map((city) => city.id));
    const recordStay = (id: string, position: number): void => {
      const stay = normalizeDays(parsed.days?.[position]);
      if (stay > 0 && daysInCity[id] === undefined) {
        daysInCity[id] = stay;
      }
    };
    for (let position = 0; position < parsed.trip.length; position += 1) {
      const token = parsed.trip[position] as string;
      if (ids.has(token)) {
        trip.push(token);
        // `d=` is positional on the raw tokens, so read it before any drop
        // shifts the indices.
        recordStay(token, position);
        continue;
      }
      const target = resolveCityIdRedirect(cityIdRedirects, token);
      if (target !== token && ids.has(target)) {
        trip.push(target);
        redirected[token] = target;
        recordStay(target, position);
      } else {
        dropped.push(token);
      }
    }
    logDropped(parsed.version, dropped);
    if (Object.keys(redirected).length > 0) {
      diagnostics.info("redirected planner url city ids", { redirected });
    }
    return { trip, dropped, migrated: false, redirected, daysInCity };
  }

  const ids = new Set<string>();
  const byName = new Map<string, string[]>();
  const byBaseName = new Map<string, string[]>();
  for (const city of cities) {
    ids.add(city.id);
    pushTo(byName, city.name, city.id);
    pushTo(byBaseName, legacyBaseName(city), city.id);
  }

  for (const token of parsed.trip) {
    const exact = byName.get(token);
    if (exact && exact.length === 1) {
      trip.push(exact[0] as string);
      continue;
    }
    const suffixed = LEGACY_ID_SUFFIX.exec(token);
    if (suffixed && ids.has(suffixed[2] as string)) {
      trip.push(suffixed[2] as string);
      continue;
    }
    const base = byBaseName.get(token);
    if (base && base.length === 1) {
      trip.push(base[0] as string);
      continue;
    }
    dropped.push(token);
  }
  logDropped(parsed.version, dropped);
  diagnostics.info("migrated v1 planner url trip to city ids", {
    names: parsed.trip,
    ids: trip
  });
  return { trip, dropped, migrated: true, redirected, daysInCity };
}

/** Clamps to an integer in 0..MAX_DAYS_IN_CITY; anything unparseable is 0 (unset). */
function normalizeDays(value: unknown): number {
  const parsed = typeof value === "number" ? Math.trunc(value) : Number.NaN;
  if (!Number.isFinite(parsed) || parsed < 0) {
    return 0;
  }
  return Math.min(parsed, MAX_DAYS_IN_CITY);
}

function parseDays(token: string): number {
  return normalizeDays(Number.parseInt(token, 10));
}

function logDropped(version: PlannerUrlVersion, dropped: string[]): void {
  if (dropped.length > 0) {
    diagnostics.warn("dropped unresolved city references from planner url", {
      version,
      dropped
    });
  }
}

function pushTo(map: Map<string, string[]>, key: string, value: string): void {
  const list = map.get(key);
  if (list) {
    list.push(value);
  } else {
    map.set(key, [value]);
  }
}

/** Strips the adapter's " (Country)" / " [id]" disambiguation suffix. */
function legacyBaseName(city: PlannerCity): string {
  const countrySuffix = ` (${city.country})`;
  if (city.name.endsWith(countrySuffix)) {
    return city.name.slice(0, -countrySuffix.length);
  }
  const idSuffix = ` [${city.id}]`;
  if (city.name.endsWith(idSuffix)) {
    return city.name.slice(0, -idSuffix.length);
  }
  return city.name;
}

export interface PlannerUrlBinding {
  hydrate(): Promise<void>;
  start(): () => void;
}

export function bindPlannerUrlState({
  plannerStore,
  mapSurface,
  cities,
  cityIdRedirects
}: {
  plannerStore: PlannerStore;
  mapSurface: PlannerUrlMapSurface;
  /** Dataset cities, used to resolve ids (v2) / legacy names (v1). */
  cities: readonly PlannerCity[];
  /** Optional old id -> current id map (dataset.cityIdRedirects). */
  cityIdRedirects?: Readonly<Record<string, string>>;
}): PlannerUrlBinding {
  let muted = false;
  let scheduledCommitTimer = 0;
  // The last hash this binding wrote or hydrated from. `replaceState` never
  // fires `hashchange`, so our own writes cannot loop; this guard only
  // swallows a hashchange that merely echoes what we already applied.
  let lastAppliedHash = "";
  let hydrationQueue: Promise<void> = Promise.resolve();
  diagnostics.info("bound planner url state");

  function commit(reason: string): void {
    if (muted) {
      diagnostics.debug("skipped url commit while muted");
      return;
    }

    const nextHash = writePlannerUrlHash({
      plannerState: plannerStore.getState(),
      mapView: mapSurface.getViewState()
    });
    const url = new URL(window.location.href);
    if (url.hash === nextHash) {
      diagnostics.debug("skipped url commit because hash is unchanged", {
        hash: nextHash
      });
      return;
    }

    url.hash = nextHash;
    diagnostics.info("committing planner url hash", {
      hash: nextHash,
      reason
    });
    lastAppliedHash = nextHash;
    window.history.replaceState(null, "", url.toString());
  }

  function scheduleCommit(reason: string, delayMs: number): void {
    if (muted) {
      diagnostics.debug("skipped scheduling url commit while muted", {
        reason
      });
      return;
    }

    window.clearTimeout(scheduledCommitTimer);
    diagnostics.debug("scheduled planner url commit", {
      delay_ms: delayMs,
      reason
    });
    scheduledCommitTimer = window.setTimeout(() => {
      scheduledCommitTimer = 0;
      commit(reason);
    }, delayMs);
  }

  async function hydrateOnce(reason: string): Promise<void> {
    const currentHash = window.location.hash;
    const parsed = parsePlannerUrlHash(currentHash, cities[0]?.wiki !== undefined ? 1 : 5);
    if (!parsed) {
      diagnostics.debug("planner url hydrate skipped", { reason });
      return;
    }

    muted = true;
    try {
      const resolved = resolvePlannerUrlTrip(parsed, cities, cityIdRedirects);
      diagnostics.info("hydrating planner state from url", {
        ...parsed,
        reason,
        resolved_trip: resolved.trip,
        dropped: resolved.dropped
      });
      const snapshot: PlannerStoreSnapshot = {
        trip: resolved.trip,
        daysInCity: resolved.daysInCity,
        filterInterest: parsed.filterInterest,
        filterPop: parsed.filterPop,
        popFilterManual: parsed.popFilterManual,
        // A trip-only link has no duration filter. Preserve explicit
        // limits (including 24 hours) only when supplied in the hash.
        ...(currentHash.includes(";ll=") ? { legMin: parsed.legMin, legMax: parsed.legMax } : {}),
        searchQuery: parsed.searchQuery,
        mapView: parsed.mapView
      };
      await plannerStore.restoreState(snapshot);
      if (parsed.mapView) {
        mapSurface.setViewState(parsed.mapView);
      }
      lastAppliedHash = currentHash;
    } finally {
      muted = false;
    }

    // A newer hash may have been set while we were restoring (a hashchange is
    // already queued behind this hydrate). Rewriting now would overwrite it
    // with the state we just applied, so the queued hydrate would read our
    // stale write and silently drop the user's edit.
    if (window.location.hash !== currentHash) {
      diagnostics.debug("skipped canonical url rewrite: a newer hash arrived during hydrate", {
        reason
      });
      return;
    }

    // Rewrites legacy (v1) or partially-resolved hashes into canonical v2.
    commit(reason);
  }

  function hydrate(reason: string): Promise<void> {
    // Serialize: a hashchange arriving mid-hydrate must apply after it.
    // A failed restore rejects its own caller without blocking later hashes.
    const run = () => hydrateOnce(reason);
    hydrationQueue = hydrationQueue.then(run, run);
    return hydrationQueue;
  }

  return {
    hydrate(): Promise<void> {
      return hydrate("hydrate");
    },
    start(): () => void {
      diagnostics.info("starting planner url synchronization");
      const unsubscribeStore = plannerStore.subscribe(() => {
        scheduleCommit("planner-store", STORE_COMMIT_DELAY_MS);
      });
      const unsubscribeMap = mapSurface.subscribeViewChange(() => {
        scheduleCommit("map-view", VIEW_COMMIT_DELAY_MS);
      });
      // Editing or pasting a hash in an open tab fires `hashchange` (our own
      // replaceState writes do not), so rehydrate from it.
      const onHashChange = (): void => {
        if (window.location.hash === lastAppliedHash) {
          diagnostics.debug("ignored hashchange that matches the applied hash");
          return;
        }
        window.clearTimeout(scheduledCommitTimer);
        scheduledCommitTimer = 0;
        void hydrate("hashchange").catch((error: unknown) => {
          diagnostics.error("failed to rehydrate planner state from hashchange", {
            error: error instanceof Error ? error.message : String(error)
          });
        });
      };
      window.addEventListener("hashchange", onHashChange);

      return () => {
        diagnostics.info("stopping planner url synchronization");
        window.clearTimeout(scheduledCommitTimer);
        window.removeEventListener("hashchange", onHashChange);
        unsubscribeStore();
        unsubscribeMap();
      };
    }
  };
}

function parseMapView(value: string): PlannerUrlMapView | null {
  const decoded = decodeComponent(value);
  const [zoomRaw = "", latRaw = "", lonRaw = ""] = decoded.split("/");
  const zoom = Number.parseFloat(zoomRaw);
  const lat = Number.parseFloat(latRaw);
  const lon = Number.parseFloat(lonRaw);
  if (!Number.isFinite(zoom) || !Number.isFinite(lat) || !Number.isFinite(lon)) {
    return null;
  }

  return { zoom, lat, lon };
}

function parseInteger(value: string, fallback: number): number {
  const parsed = Number.parseInt(value, 10);
  return Number.isNaN(parsed) ? fallback : parsed;
}

function encodeComponent(value: unknown): string {
  return encodeURIComponent(String(value || ""))
    .replaceAll("%3A", ":")
    .replaceAll("%7E", "~");
}

function decodeComponent(value: string): string {
  try {
    return decodeURIComponent(value);
  } catch {
    return value;
  }
}

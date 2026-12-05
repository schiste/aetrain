// Pure itinerary logic for the leg card and trip timeline: no DOM, no fetch.
//
// Inputs are the per-edge attributes that ship with `edges.json` (carried on
// route `hops`) plus the lazily loaded `edge-details.json` and
// `booking-providers.json` side artifacts. Everything degrades gracefully:
// with no side artifacts a leg still has its duration, class and night flag,
// and anything that is unknown is reported as unknown, never guessed.

import { EDGE_SERVICE_CLASSES } from "../types/planner-dataset.ts";
import type {
  RawBookingProvider,
  RawBookingProvidersArtifact,
  RawEdgeDetail,
  RawEdgeDetailArtifact,
  RawEdgeOperator
} from "../types/planner-dataset.ts";
import type { PlannerHop } from "../types/planner-engine.ts";

const CLASS_LABELS: Record<string, string> = {
  high_speed: "High-speed",
  intercity: "Intercity",
  inter_regional: "Inter-regional",
  regional: "Regional",
  suburban: "Suburban",
  sleeper: "Sleeper",
  ferry: "Ferry"
};

/** Display label for a service class; unknown classes are title-cased verbatim. */
export function serviceClassLabel(serviceClass: string): string {
  const known = CLASS_LABELS[serviceClass];
  if (known) {
    return known;
  }
  const spaced = serviceClass.replaceAll("_", " ").trim();
  return spaced.charAt(0).toUpperCase() + spaced.slice(1);
}

export function isKnownServiceClass(value: string): boolean {
  return (EDGE_SERVICE_CLASSES as readonly string[]).includes(value);
}

// ---- edge details index -----------------------------------------------------

export interface ItineraryIndex {
  /** Detail for the travel-direction pair, falling back to the reverse pair. */
  detailFor(from: string, to: string): RawEdgeDetail | null;
  /** Line ids (resolved via the table) for a pair, or null when unknown. */
  linesFor(from: string, to: string): ReadonlySet<number> | null;
  provider(id: string): RawBookingProvider | null;
}

const PAIR_SEPARATOR = "\u0000";

export function createItineraryIndex(
  details: RawEdgeDetailArtifact | null,
  providers: RawBookingProvidersArtifact | null
): ItineraryIndex {
  const byPair = new Map<string, RawEdgeDetail>();
  for (const detail of details?.edges ?? []) {
    byPair.set(`${detail.from_city_id}${PAIR_SEPARATOR}${detail.to_city_id}`, detail);
  }
  const providerById = new Map<string, RawBookingProvider>();
  for (const provider of providers?.providers ?? []) {
    providerById.set(provider.id, provider);
  }

  function detailFor(from: string, to: string): RawEdgeDetail | null {
    return (
      byPair.get(`${from}${PAIR_SEPARATOR}${to}`) ??
      byPair.get(`${to}${PAIR_SEPARATOR}${from}`) ??
      null
    );
  }

  return {
    detailFor,
    linesFor(from, to) {
      const lines = detailFor(from, to)?.lines;
      return lines && lines.length > 0 ? new Set(lines) : null;
    },
    provider(id) {
      return providerById.get(id) ?? null;
    }
  };
}

// ---- changes ----------------------------------------------------------------

/**
 * Number of changes riding a multi-hop leg, or null when it cannot be told.
 *
 * Each hop is served by a set of lines. Greedy extension is optimal for this
 * interval-cover shape: keep riding while some line serves every hop so far,
 * and start a new ride (one change) only when the intersection empties. A hop
 * with no line data makes the whole answer unknown rather than optimistic.
 */
export function legChangesFromLines(
  hopLines: readonly (ReadonlySet<number> | null)[]
): number | null {
  if (hopLines.length === 0) {
    return 0;
  }
  let rides = 0;
  let current: Set<number> | null = null;
  for (const lines of hopLines) {
    if (!lines) {
      return null;
    }
    if (current) {
      const shared = new Set<number>();
      for (const line of current) {
        if (lines.has(line)) {
          shared.add(line);
        }
      }
      if (shared.size > 0) {
        current = shared;
        continue;
      }
    }
    rides += 1;
    current = new Set(lines);
  }
  return Math.max(0, rides - 1);
}

// ---- frequency --------------------------------------------------------------

function clockToMinutes(value: string | undefined): number | null {
  if (!value) {
    return null;
  }
  const match = /^(\d{2}):(\d{2})$/.exec(value);
  if (!match) {
    return null;
  }
  return Number(match[1]) * 60 + Number(match[2]);
}

/** Smallest "every ~N min" shown; below this the operating window is the story. */
const MIN_TRAINS_FOR_INTERVAL = 4;

/**
 * "every ~30 min · 05:40–23:10" for a frequent service, "3 trains/day" for a
 * sparse one, null when frequency is unknown. The interval is the operating
 * window divided by the gaps, rounded to 5 minutes (never below 5).
 */
export function describeFrequency(
  perWeekday: number | undefined,
  firstDeparture: string | undefined,
  lastDeparture: string | undefined
): string | null {
  if (typeof perWeekday !== "number" || !Number.isFinite(perWeekday) || perWeekday <= 0) {
    return null;
  }
  const count = Math.trunc(perWeekday);
  const first = clockToMinutes(firstDeparture);
  const last = clockToMinutes(lastDeparture);
  const window = first !== null && last !== null ? `${firstDeparture}–${lastDeparture}` : null;
  if (count >= MIN_TRAINS_FOR_INTERVAL && first !== null && last !== null) {
    // A last departure "earlier" than the first means the day wraps past midnight.
    const span = (last - first + 24 * 60) % (24 * 60);
    if (span > 0) {
      const interval = Math.max(5, Math.round(span / (count - 1) / 5) * 5);
      return `every ~${interval} min · ${window}`;
    }
  }
  const trains = `${count} ${count === 1 ? "train" : "trains"}/day`;
  return window && count > 1 ? `${trains} · ${window}` : trains;
}

// ---- booking ----------------------------------------------------------------

export interface BookingQuery {
  from?: string;
  to?: string;
  date?: string;
  time?: string;
}

/**
 * Percent-encodes like the Rust renderer (unreserved characters pass through,
 * everything else including `/` is escaped, UTF-8 based).
 */
export function percentEncode(value: string): string {
  return encodeURIComponent(value).replaceAll(
    /[!'()*]/g,
    (char) => `%${char.charCodeAt(0).toString(16).toUpperCase()}`
  );
}

/**
 * Booking URL for a provider. Only providers that declare a documented
 * prefill template get one rendered; if any placeholder lacks a value the
 * homepage is used instead, so a URL parameter is never invented. The
 * result is always an https URL.
 */
export function renderBookingUrl(provider: RawBookingProvider, query: BookingQuery): string {
  const template = provider.url_template;
  if (!provider.prefill || !template) {
    return provider.homepage;
  }
  let complete = true;
  const rendered = template.replaceAll(/\{(from|to|date|time)\}/g, (_match, key: keyof BookingQuery) => {
    const value = query[key];
    if (value === undefined || value === "") {
      complete = false;
      return "";
    }
    return percentEncode(value);
  });
  return complete && rendered.startsWith("https://") ? rendered : provider.homepage;
}

// ---- leg view model ---------------------------------------------------------

export interface LegBooking {
  providerId: string;
  providerName: string;
  href: string;
  /** True when the link prefills the search; false = operator homepage. */
  prefilled: boolean;
}

export interface LegViewModel {
  from: string;
  to: string;
  minutes: number;
  /** Number of hops (intermediate mapped cities + 1). */
  hopCount: number;
  /** null = unknown. */
  changes: number | null;
  /** `Direct`, `1 change`, `2 changes` or `Changes unknown`. */
  changesLabel: string;
  night: boolean;
  serviceClasses: string[];
  frequencyText: string | null;
  operators: string[];
  booking: LegBooking | null;
}

export interface LegInput {
  from: string;
  to: string;
  fromName: string;
  toName: string;
  minutes: number;
  hops: readonly PlannerHop[];
}

export function changesLabel(changes: number | null): string {
  if (changes === null) {
    return "Changes unknown";
  }
  if (changes === 0) {
    return "Direct";
  }
  return `${changes} ${changes === 1 ? "change" : "changes"}`;
}

export function buildLegViewModel(
  input: LegInput,
  index: ItineraryIndex | null,
  query: Pick<BookingQuery, "date" | "time"> = {}
): LegViewModel {
  const { hops } = input;

  let changes: number | null;
  if (hops.length === 1) {
    const [hop] = hops as [PlannerHop];
    changes = hop.changes ?? (hop.direct === true ? 0 : null);
  } else if (hops.length === 0) {
    changes = null;
  } else {
    changes = index
      ? legChangesFromLines(hops.map((hop) => index.linesFor(hop.from, hop.to)))
      : null;
  }

  const serviceClasses: string[] = [];
  for (const hop of hops) {
    if (hop.serviceClass && !serviceClasses.includes(hop.serviceClass)) {
      serviceClasses.push(hop.serviceClass);
    }
  }

  const details = index ? hops.map((hop) => index.detailFor(hop.from, hop.to)) : [];
  const operators: RawEdgeOperator[] = [];
  for (const detail of details) {
    for (const operator of detail?.operators ?? []) {
      if (!operators.some((existing) => existing.name === operator.name)) {
        operators.push(operator);
      }
    }
  }

  let frequencyText: string | null = null;
  if (details.length === 1 && details[0]) {
    const [detail] = details as [RawEdgeDetail];
    frequencyText = describeFrequency(
      detail.frequency_per_weekday,
      detail.first_departure,
      detail.last_departure
    );
  } else if (details.length > 1 && details.every((detail) => detail?.frequency_per_weekday)) {
    // A through journey is only as frequent as its least-served stretch; the
    // operating windows of separate hops do not compose, so none is shown.
    const bottleneck = Math.min(...details.map((detail) => detail?.frequency_per_weekday ?? 0));
    frequencyText = `up to ${bottleneck} ${bottleneck === 1 ? "train" : "trains"}/day`;
  }

  let booking: LegBooking | null = null;
  if (index) {
    for (const operator of operators) {
      const provider = operator.booking_provider ? index.provider(operator.booking_provider) : null;
      if (provider) {
        const href = renderBookingUrl(provider, {
          from: input.fromName,
          to: input.toName,
          date: query.date,
          time: query.time
        });
        booking = {
          providerId: provider.id,
          providerName: provider.name,
          href,
          prefilled: href !== provider.homepage
        };
        break;
      }
    }
  }

  return {
    from: input.fromName,
    to: input.toName,
    minutes: input.minutes,
    hopCount: hops.length,
    changes,
    changesLabel: changesLabel(changes),
    night: hops.some((hop) => hop.night),
    serviceClasses,
    frequencyText,
    operators: operators.map((operator) => operator.name),
    booking
  };
}

// ---- trip timeline ----------------------------------------------------------

export interface TripTimeline {
  /** Sum of leg minutes (routable legs only). */
  totalMinutes: number;
  legCount: number;
  /** Legs with no route between two stops. */
  unroutedLegs: number;
  /** Legs that are overnight services, i.e. nights spent on trains. */
  nightsOnTrains: number;
  /** Sum of days entered per city (0 for cities with no stay set). */
  daysInCities: number;
  /** Days in cities plus nights on trains; a lower bound when some stays are unset. */
  tripDays: number;
}

export function summarizeTimeline(
  legs: readonly ({ minutes: number; night: boolean } | null)[],
  daysInCity: readonly number[]
): TripTimeline {
  let totalMinutes = 0;
  let nightsOnTrains = 0;
  let unroutedLegs = 0;
  for (const leg of legs) {
    if (!leg) {
      unroutedLegs += 1;
      continue;
    }
    totalMinutes += leg.minutes;
    if (leg.night) {
      nightsOnTrains += 1;
    }
  }
  const daysInCities = daysInCity.reduce((sum, days) => sum + Math.max(0, days), 0);
  return {
    totalMinutes,
    legCount: legs.length,
    unroutedLegs,
    nightsOnTrains,
    daysInCities,
    tripDays: daysInCities + nightsOnTrains
  };
}

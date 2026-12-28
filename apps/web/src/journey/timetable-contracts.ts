import type { Query, Result, Ride, RideOption, Shard } from "./timetable.ts";

export interface Index {
  start: string;
  days: number;
  files: string[];
  cities: Record<string, number[]>;
}

type Reply = { progress: number; total: number } | { error: true } | { result: Result };

export function record(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function date(value: unknown): value is string {
  if (typeof value !== "string" || !/^\d{4}-\d{2}-\d{2}$/.test(value)) return false;
  const ms = Date.parse(value);
  return Number.isFinite(ms) && new Date(ms).toISOString().startsWith(value);
}

function integer(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value);
}

function reference(value: unknown, length: number) {
  return integer(value) && value >= 0 && value < length;
}

export function isQuery(value: unknown): value is Query {
  if (!record(value) || typeof value.base !== "string" || !URL.canParse(value.base)) return false;
  const base = new URL(value.base);
  return (base.protocol === "https:" || base.protocol === "http:") && value.base.endsWith("/") &&
    typeof value.from === "string" && typeof value.to === "string" &&
    date(value.date) && typeof value.time === "string" && /^([01]\d|2[0-3]):[0-5]\d$/.test(value.time) &&
    typeof value.connections === "boolean";
}

export function isIndex(value: unknown): value is Index {
  if (!record(value) || !date(value.start) || !integer(value.days) || value.days < 1) return false;
  const { files, cities } = value;
  return Array.isArray(files) && files.every((file) =>
    typeof file === "string" && /^[\w.-]+\.json$/.test(file)
  ) && record(cities) && Object.values(cities).every((ids) =>
    Array.isArray(ids) && ids.every((id) => reference(id, files.length))
  );
}

function tuple(row: unknown): row is Ride["from"] {
  return Array.isArray(row) && row.length === 5 && row.every((part) => typeof part === "string");
}

// Validate each distinct zone once per payload. Invalid zones throw in Intl.
function validZones(zones: Set<string>) {
  try {
    for (const timeZone of zones) new Intl.DateTimeFormat("en", { timeZone });
    return true;
  } catch {
    return false;
  }
}

export function isShard(value: unknown): value is Shard {
  if (!record(value)) return false;
  const { stops, lines, trains, services, fares } = value;
  if (!Array.isArray(stops) || !stops.every(tuple) || !Array.isArray(lines) || !lines.every(tuple) ||
      !Array.isArray(fares) || !fares.every(tuple) || !Array.isArray(trains) ||
      !Array.isArray(services) || !services.every((mask) => typeof mask === "string" && /^[01]+$/.test(mask))) {
    return false;
  }
  const zones = new Set<string>();
  for (const stop of stops) zones.add(stop[3]);
  for (const line of lines) zones.add(line[1]);
  return validZones(zones) && trains.every((train) => {
    if (!Array.isArray(train) || train.length !== 4) return false;
    const [line, calendar, number, calls] = train;
    return reference(line, lines.length) && reference(calendar, services.length) &&
      typeof number === "string" && Array.isArray(calls) && calls.length >= 6 && calls.length % 3 === 0 &&
      calls.every((n, i) => i % 3 === 0 ? reference(n, stops.length) : integer(n) && n >= -1);
  });
}

function isRide(value: unknown, zones: Set<string>): value is Ride {
  if (!record(value) || !tuple(value.from) || !tuple(value.to)) return false;
  zones.add(value.from[3]);
  zones.add(value.to[3]);
  return integer(value.depart) && integer(value.arrive) && value.arrive > value.depart &&
    Number.isFinite(new Date(value.depart).getTime()) && Number.isFinite(new Date(value.arrive).getTime()) &&
    typeof value.operator === "string" && typeof value.url === "string" && typeof value.train === "string" &&
    typeof value.id === "string" && (value.fare === undefined || typeof value.fare === "string");
}

export function validOptions(values: unknown[]): values is RideOption[] {
  const zones = new Set<string>();
  return values.every((option) => Array.isArray(option) && (option.length === 1 || option.length === 2) &&
    option.every((ride) => isRide(ride, zones))) && validZones(zones);
}

export function isReply(value: unknown): value is Reply {
  if (!record(value)) return false;
  if ("error" in value) return value.error === true && !("progress" in value || "result" in value);
  if ("progress" in value) return !("result" in value) && integer(value.progress) &&
    integer(value.total) && value.progress > 0 && value.progress <= value.total;
  const { result } = value;
  return record(result) && date(result.start) && date(result.end) && typeof result.covered === "boolean" &&
    Array.isArray(result.options) && validOptions(result.options);
}

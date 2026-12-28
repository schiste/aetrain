// Compact boot artifact (`boot.json`): the minimum the browser must download
// before the planner can run. Produced by the pipeline layout step
// (packages/rust/aetrain-normalize/src/pipeline/layout_export.rs).
//
// Format (columnar JSON; every array in `cities` has `count` entries, every
// array in `edges` has `count` entries):
//
//   {
//     "version": 1,
//     "dataset_version": "...",
//     "countries": ["DE", "FR", ...],
//     "cities": {
//       "count": N,
//       "id": [...], "name": [...],
//       "country": [index into countries], "lat_e5": [...], "lon_e5": [...],
//       "pop": [number|null], "interest": [number|null],
//       "station_count": [...],
//       "aliases": [[cityIndex, [alias, ...]], ...]      // sparse
//     },
//     "service_classes": ["regional", "high_speed", ...],  // dictionary for edges.class
//     "edges": {
//       "count": M, "from": [cityIndex], "to": [cityIndex], "min": [minutes],
//       // Optional itinerary columns (each omitted when no edge carries data):
//       "class": [index into service_classes], "changes": [n | -1 unknown],
//       "direct": [1 | 0 | -1 unknown], "night": [edgeIndex, ...]   // sparse
//     }
//   }
//
// The logical model is identical to cities.json + edges.json (same cities,
// same edges, same order); this module projects it back to the Raw* shapes so
// the production adapter, the planner worker and the wasm engine are unchanged.

import type { RawCity, RawEdge } from "../types/planner-dataset.ts";

export interface BootArtifact {
  version: number;
  dataset_version: string;
  countries: string[];
  /** Dictionary for `edges.class`; absent in boots written before itineraries. */
  service_classes?: string[];
  cities: {
    count: number;
    id: string[];
    name: string[];
    country: number[];
    lat_e5: number[];
    lon_e5: number[];
    pop: Array<number | null>;
    interest: Array<number | null>;
    station_count: number[];
    aliases: Array<[number, string[]]>;
  };
  edges: {
    count: number;
    from: number[];
    to: number[];
    min: number[];
    class?: number[];
    changes?: number[];
    direct?: number[];
    night?: number[];
  };
}

const BOOT_ARTIFACT_VERSION = 1;

function assertColumn(value: unknown, length: number, context: string): void {
  if (!Array.isArray(value) || value.length !== length) {
    throw new Error(`${context} must be an array of length ${length}`);
  }
}

export function assertBootArtifact(boot: unknown, context: string): asserts boot is BootArtifact {
  if (!boot || typeof boot !== "object") {
    throw new Error(`${context} must be an object`);
  }
  const record = boot as Record<string, unknown>;
  if (record.version !== BOOT_ARTIFACT_VERSION) {
    throw new Error(`${context}.version ${String(record.version)} is not supported`);
  }
  if (typeof record.dataset_version !== "string" || !Array.isArray(record.countries) || !record.countries.every(c => typeof c === "string")) {
    throw new Error(`${context}.countries must be an array`);
  }
  const cities = record.cities as Record<string, unknown> | undefined;
  const edges = record.edges as Record<string, unknown> | undefined;
  if (!cities || typeof cities.count !== "number" || !edges || typeof edges.count !== "number") {
    throw new Error(`${context} must have cities.count and edges.count`);
  }
  for (const column of ["id", "name", "country", "lat_e5", "lon_e5", "pop", "interest", "station_count"]) {
    assertColumn(cities[column], cities.count, `${context}.cities.${column}`);
  }
  if (!Array.isArray(cities.aliases) || !cities.aliases.every(entry =>
      Array.isArray(entry) && Number.isInteger(entry[0]) &&
      Array.isArray(entry[1]) && entry[1].every((item: unknown) => typeof item === "string"))) {
    throw new Error(`${context}.cities.aliases must be an array`);
  }
  for (const column of ["from", "to", "min"]) {
    assertColumn(edges[column], edges.count, `${context}.edges.${column}`);
  }
  for (const column of ["class", "changes", "direct"]) {
    if (edges[column] !== undefined) {
      assertColumn(edges[column], edges.count, `${context}.edges.${column}`);
    }
  }
  if (edges.class !== undefined && !Array.isArray(record.service_classes)) {
    throw new Error(`${context}.service_classes is required when edges.class is present`);
  }
  if (edges.night !== undefined && !Array.isArray(edges.night)) {
    throw new Error(`${context}.edges.night must be an array`);
  }
}

export interface BootRecords {
  rawCities: RawCity[];
  rawEdges: RawEdge[];
}

/** Project the columnar boot artifact to the raw record shapes. */
export function bootArtifactToRecords(boot: BootArtifact): BootRecords {
  const { cities, edges, countries } = boot;
  const aliasesByIndex = new Map<number, string[]>(boot.cities.aliases);
  const rawCities: RawCity[] = new Array(cities.count);
  for (let index = 0; index < cities.count; index += 1) {
    const code = cities.country[index];
    const country = code === undefined ? undefined : countries[code];
    if (country === undefined) {
      throw new Error(`boot city ${index} references unknown country index`);
    }
    const lat = cities.lat_e5[index], lon = cities.lon_e5[index];
    const id = cities.id[index], name = cities.name[index], count = cities.station_count[index];
    if (typeof lat !== "number" || typeof lon !== "number" || id === undefined ||
        name === undefined || count === undefined) throw new Error(`Invalid boot city ${index}`);
    const location = { lat: lat / 100_000, lon: lon / 100_000 };
    rawCities[index] = {
      city_id: id,
      display_name: name,
      country_code: country,
      location,
      map_location: location,
      population: cities.pop[index] ?? null,
      interest_score: cities.interest[index] ?? null,
      station_count: count,
      aliases: aliasesByIndex.get(index) ?? []
    };
  }

  const rawEdges: RawEdge[] = new Array(edges.count);
  const nightEdges = new Set<number>(edges.night ?? []);
  for (let index = 0; index < edges.count; index += 1) {
    const a = edges.from[index], b = edges.to[index], minutes = edges.min[index];
    const from = a === undefined ? undefined : rawCities[a];
    const to = b === undefined ? undefined : rawCities[b];
    if (!from || !to) {
      throw new Error(`boot edge ${index} references an unknown city index`);
    }
    if (minutes === undefined) throw new Error(`Missing duration for boot edge ${index}`);
    const edge: RawEdge = {
      from_city_id: from.city_id,
      to_city_id: to.city_id,
      duration_min: minutes
    };
    rawEdges[index] = edge;
    const classIndex = edges.class?.[index];
    if (classIndex !== undefined) {
      const label = boot.service_classes?.[classIndex];
      if (label === undefined) {
        throw new Error(`boot edge ${index} references an unknown service class index`);
      }
      if (label !== "regional") edge.service_class = label;
    }
    const changes = edges.changes?.[index];
    if (changes !== undefined && changes >= 0) edge.change_count_estimate = changes;
    const direct = edges.direct?.[index];
    if (direct === 1) edge.direct = true;
    else if (direct === 0) edge.direct = false;
    if (nightEdges.has(index)) edge.night = true;
  }
  return { rawCities, rawEdges };
}

import { isEvidence } from "../journey/interest.ts";
import { parseJson } from "../lib/parse-json.ts";
import { required } from "../lib/required.ts";
import { assertRuntimeArtifactMeta } from "./planner-dataset-contracts.ts";
import { assertCityIdRedirectsArtifact } from "./city-id-redirects.ts";
import { normalizeSearchValue } from "./production-adapter.ts";
import type { PlannerDataset, PlannerCity, RoutePair, RuntimeArtifactMeta } from "../types/planner-dataset.ts";

// Produced alongside the overview. Indices replace repeated city IDs on
// every edge. Only station fields used for display and hit testing travel.
interface Snapshot {
  version: number;
  meta: RuntimeArtifactMeta;
  cityIdRedirects?: Record<string, string>;
  countries: string[];
  classes: string[];
  nodes: [string,string,number,number,number,number,number,number,PlannerCity["wiki"],string[]][];
  edges: number[];
}

function strings(value: unknown): value is string[] {
  return Array.isArray(value) && value.every(item => typeof item === "string");
}

function inRange(value: unknown, min: number, max: number): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= min && value <= max;
}

function isSnapshotObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

// Validate before native typed arrays can coerce invalid or negative indexes.
function assertSnapshot(value: unknown): asserts value is Snapshot {
  if (!isSnapshotObject(value)) throw new Error("Missing planner snapshot");
  const { version, meta, cityIdRedirects, countries, classes, nodes, edges } = value;
  if (version !== 1 || !strings(countries) || !strings(classes) ||
      !Array.isArray(nodes) || !nodes.length || !Array.isArray(edges) || !edges.length || edges.length % 6) {
    throw new Error("Invalid planner snapshot");
  }
  assertRuntimeArtifactMeta(meta, "snapshot meta");
  if (cityIdRedirects != null) assertCityIdRedirectsArtifact({ redirects: cityIdRedirects }, "snapshot redirects");
  const ids = new Set<string>();
  for (const row of nodes) {
    if (!Array.isArray(row) || row.length !== 10) throw new Error("Invalid snapshot node");
    const [id, name, lat, lon, country, pop, interest, flags, wiki, aliases] = row;
    if (typeof id !== "string" || !id || ids.has(id) || typeof name !== "string" ||
        !Number.isFinite(lat) || Math.abs(lat) > 90 || !Number.isFinite(lon) || Math.abs(lon) > 180 ||
        !inRange(country, 0, countries.length - 1) || !Number.isFinite(pop) || !Number.isFinite(interest) ||
        !Number.isInteger(flags) || !strings(aliases) ||
        (wiki != null && !isEvidence(wiki))) {
      throw new Error("Invalid snapshot city");
    }
    ids.add(id);
  }
  for (let i = 0; i < edges.length; i += 6) {
    if (!inRange(edges[i], 0, nodes.length - 1) || !inRange(edges[i + 1], 0, nodes.length - 1) ||
        !inRange(edges[i + 2], 0, 0xffffffff) || !inRange(edges[i + 3], -1, 0xffffffff) ||
        !inRange(edges[i + 4], -1, classes.length - 1) || !Number.isInteger(edges[i + 5])) {
      throw new Error(`Invalid snapshot edge at offset ${i}`);
    }
  }
}

export function parseSnapshot(bytes: ArrayBuffer): Snapshot {
  const value = parseJson(new TextDecoder().decode(bytes));
  assertSnapshot(value);
  return value;
}

export function decodeSnapshot(data: Snapshot, worker = false): PlannerDataset {
  if (data.version !== 1 || !data.nodes.length || !data.edges.length || data.edges.length % 6) throw Error("Invalid planner snapshot");
  const cities = data.nodes.map(([id,name,lat,lon,country,pop,interest,bits,wiki]) => ({
    id, name, lat, lon, country: required(data.countries[country], "country"), pop, interest, wiki,
    popDerived: !!(bits & 1), interestDerived: !!(bits & 2)
  }));
  if (!worker) {
    const connected = new Set<string>();
    for (const row of data.nodes) if (row[7] & 4) connected.add(row[0]);
    snapshotInfo.set(cities, { connected, edgeCount: data.edges.length / 6, edges: data.edges });
  }
  // The main thread needs the route table only when detailed geometry arrives.
  let pairs: RoutePair[] | undefined;
  const pairAt = (index: number): RoutePair => {
    const offset = index * 6;
    const a = data.edges[offset], b = data.edges[offset + 1];
    const minutes = data.edges[offset + 2], changes = data.edges[offset + 3];
    const service = data.edges[offset + 4], bits = data.edges[offset + 5];
    if (a === undefined || b === undefined || minutes === undefined || changes === undefined ||
        service === undefined || bits === undefined) throw new Error("Missing snapshot edge");
    return {
      from: required(cities[a], "origin").id, minutes, to: required(cities[b], "destination").id, isStubGeometry: true,
      changes: changes < 0 ? undefined : changes,
      serviceClass: data.classes[service], night: bits & 4 ? true : undefined,
      direct: bits & 3 ? !!(bits & 1) : undefined
    };
  };
  const routes = () => Array.from({ length: data.edges.length / 6 }, (_, index) => pairAt(index));
  const countries = data.countries.map(normalizeSearchValue);
  const search = () => data.nodes.map((row, cityIndex) => {
    const cityNameNormalized = normalizeSearchValue(row[1]);
    const countryNormalized = required(countries[row[4]], "country");
    const aliasesNormalized = row[9];
    return { cityIndex, cityNameNormalized, countryNormalized, aliasesNormalized,
      searchText: [cityNameNormalized, countryNormalized, aliasesNormalized.join(" ")].join(" ") };
  });
  let index: ReturnType<typeof search> | undefined;
  const plannerArtifacts: NonNullable<PlannerDataset["plannerArtifacts"]> = {
    get routePairs() { return pairs ??= routes(); },
    get searchIndex() { return index ??= search(); }
  };
  if (worker) {
    const rows = new Uint32Array(data.edges.length / 6 * 4);
    for (let i = 0, dest = 0; i < data.edges.length; i += 6) {
      rows[dest++] = required(data.edges[i], "snapshot edge");
      rows[dest++] = required(data.edges[i + 1], "snapshot edge");
      rows[dest++] = required(data.edges[i + 2], "snapshot edge");
      rows[dest++] = Math.max(0, required(data.edges[i + 3], "snapshot edge"));
    }
    plannerArtifacts.indexed = { rows, aliases: data.nodes.map(row => row[9]), pairAt };
  }
  return {
    id: "production", label: "Production", description: "European rail network",
    cities, meta: data.meta, cityIdRedirects: data.cityIdRedirects,
    plannerArtifacts, routeData: {}
  };
}

export const snapshotInfo = new WeakMap<PlannerCity[], { connected: Set<string>, edgeCount: number, edges: number[] }>();
// A single transferable copy replaces a structured clone of 100k edges.
export const snapshotBytes = new WeakMap<PlannerCity[], ArrayBuffer>();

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

export function decodeSnapshot(data: Snapshot, worker = false): PlannerDataset {
  if (data.version !== 1 || !data.nodes.length || !data.edges.length || data.edges.length % 6) throw Error("Invalid planner snapshot");
  const cities = data.nodes.map(([id,name,lat,lon,country,pop,interest,bits,wiki]) => ({
    id, name, lat, lon, country: data.countries[country]!, pop, interest, wiki,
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
    const a = data.edges[offset]!, b = data.edges[offset + 1]!;
    const minutes = data.edges[offset + 2]!, changes = data.edges[offset + 3]!;
    const service = data.edges[offset + 4]!, bits = data.edges[offset + 5]!;
    return {
      from: cities[a]!.id, minutes, to: cities[b]!.id, isStubGeometry: true,
      changes: changes < 0 ? undefined : changes,
      serviceClass: data.classes[service], night: bits & 4 ? true : undefined,
      direct: bits & 3 ? !!(bits & 1) : undefined
    };
  };
  const routes = () => Array.from({ length: data.edges.length / 6 }, (_, index) => pairAt(index));
  const countries = data.countries.map(normalizeSearchValue);
  const search = () => data.nodes.map((row, cityIndex) => {
    const cityNameNormalized = normalizeSearchValue(row[1]);
    const countryNormalized = countries[row[4]]!;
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
      rows[dest++] = data.edges[i]!;
      rows[dest++] = data.edges[i + 1]!;
      rows[dest++] = data.edges[i + 2]!;
      rows[dest++] = Math.max(0, data.edges[i + 3]!);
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

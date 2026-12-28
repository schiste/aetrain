import { isEvidence, type InterestIndex } from "../journey/interest.ts";
import type { RawCity, RawEdge } from "../types/planner-dataset.ts";
import { assertRuntimeCities, assertRuntimeEdges } from "./planner-dataset-contracts.ts";
import { makeRouteKey } from "./route-keys.ts";
import { isTileManifest, type TileChunk } from "./geometry-tiles.ts";

export interface RegionalNetwork {
  cities: RawCity[];
  edges: [string, string, number][];
}

async function regionalFile(name: string): Promise<unknown> {
  const response = await fetch("/regional/" + name + ".json", { signal: AbortSignal.timeout(12000) });
  return response.ok ? response.json() : null;
}

export async function regionalNetwork(): Promise<RegionalNetwork | null> {
  const value = await regionalFile("network");
  if (value === null) return null;
  if (!value || typeof value !== "object" || !("cities" in value) || !("edges" in value) ||
      !Array.isArray(value.edges) || !value.edges.every(validEdge)) throw new Error("Invalid regional network");
  assertRuntimeCities(value.cities, "regional cities");
  return { cities: value.cities, edges: value.edges };
}

function validEdge(row: unknown): row is [string, string, number] {
  return Array.isArray(row) && row.length === 3 && typeof row[0] === "string" &&
    typeof row[1] === "string" && Number.isFinite(row[2]);
}

export async function regionalInterest(): Promise<InterestIndex | null> {
  const value = await regionalFile("interest");
  if (value === null) return null;
  if (!value || typeof value !== "object" || Array.isArray(value) || !Object.values(value).every(isEvidence)) {
    throw new Error("Invalid regional interest data");
  }
  return value as InterestIndex;
}

// Append only. The base station artefact and redirects use the original city indices.
export function addRegionalNetwork(cities: RawCity[], edges: RawEdge[], extra: RegionalNetwork) {
  // These IDs belong to the published base and are also used in saved trips.
  // GTFS groups London terminals under one city. Each ride retains its stop.
  const london = extra.cities.find((city) => city.city_id === "london-st-pancras-int-gb-8641c358");
  for (const city of cities) {
    if (city.city_id === "monaco-monte-carlo-zz-fb9faa5f") city.country_code = "MC";
    if (city.city_id === "nendeln-at-898783bc" || city.city_id === "schaan-li-51cc027e") city.country_code = "LI";
    if (london && city.city_id === london.city_id) {
      city.aliases = [...new Set([city.display_name, ...(city.aliases ?? []), ...(london.aliases ?? [])])];
      city.display_name = london.display_name;
    }
  }
  const ids = new Set(cities.map((city) => city.city_id));
  const additions = extra.cities.filter((city) => !ids.has(city.city_id));
  for (const city of additions) ids.add(city.city_id);
  const known = new Set(edges.map((edge) => makeRouteKey(edge.from_city_id, edge.to_city_id)));
  const routes: RawEdge[] = [];
  for (const [a, b, minutes] of extra.edges) {
    const key = makeRouteKey(a, b);
    if (known.has(key) || !ids.has(a) || !ids.has(b) || a === b || minutes <= 0) continue;
    known.add(key);
    routes.push({
      from_city_id: a,
      to_city_id: b,
      duration_min: minutes,
      direct: true,
      change_count_estimate: 0
    });
  }
  assertRuntimeEdges(routes, "regional edges");
  cities.push(...additions);
  edges.push(...routes);
}

export async function regionalTiles(): Promise<TileChunk[]> {
  const data = await regionalFile("tracks");
  if (!isTileManifest(data)) return [];
  for (const chunk of data.chunks) {
    chunk.file = new URL("/regional/" + chunk.file, location.origin).href;
    for (const lod of chunk.lods) lod.file = new URL("/regional/" + lod.file, location.origin).href;
  }
  return data.chunks;
}

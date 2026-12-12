import type { RawCity, RawEdge } from "../types/planner-dataset.ts";
import { assertRuntimeCities, assertRuntimeEdges } from "./planner-dataset-contracts.ts";
import { makeRouteKey } from "./route-keys.ts";
import { isTileManifest, type TileChunk } from "./geometry-tiles.ts";

export interface RegionalNetwork {
  cities: RawCity[];
  edges: [string, string, number][];
}

export async function regionalFile<T>(name: string): Promise<T | null> {
  const response = await fetch("/regional/" + name + ".json", { signal: AbortSignal.timeout(12000) });
  return response.ok ? response.json() : null;
}

// Append only. The base station artefact and redirects use the original city indices.
export function addRegionalNetwork(cities: RawCity[], edges: RawEdge[], extra: RegionalNetwork) {
  assertRuntimeCities(extra.cities, "regional cities");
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

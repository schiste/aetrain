// Cold-path dataset assembly shared by the runtime-data worker and the inline
// fallback in runtime-data.ts. Prefers the compact `boot.json`; falls back to
// the legacy `cities.json` + `edges.json` pair for datasets exported before the
// layout step existed (or local flat pipeline output).

import type { PlannerDataset, ProductionArtifactBundle, RawEdgeGeometries } from "../types/planner-dataset.ts";
import { assertBootArtifact, bootArtifactToRecords } from "./boot-artifact.ts";
import {
  assertRuntimeArtifactMeta,
  assertRuntimeCities,
  assertRuntimeEdges,
  assertRuntimeStationArtifact
} from "./planner-dataset-contracts.ts";
import { buildProductionPlannerData } from "./production-adapter.ts";

export interface BootLoaderDeps {
  fetchJson(fileName: string): Promise<unknown>;
  /** Resolves null when the artifact does not exist (HTTP 404). */
  fetchOptionalJson<T>(
    fileName: string,
    assertShape: (json: unknown, context: string) => asserts json is T
  ): Promise<{ json: T } | null>;
}

export interface BootLoadResult {
  dataset: PlannerDataset;
  /** "boot" when boot.json served the cold path, "legacy" for cities+edges. */
  source: "boot" | "legacy";
}

export async function loadPlannerDatasetFromArtifacts(deps: BootLoaderDeps): Promise<BootLoadResult> {
  const [meta, bootResult, stationsResult] = await Promise.all([
    deps.fetchJson("meta.json"),
    deps.fetchOptionalJson("boot.json", assertBootArtifact),
    deps.fetchOptionalJson("stations.json", assertRuntimeStationArtifact)
  ]);
  assertRuntimeArtifactMeta(meta, "meta.json");

  let rawCities;
  let rawEdges;
  let source: BootLoadResult["source"];
  if (bootResult) {
    ({ rawCities, rawEdges } = bootArtifactToRecords(bootResult.json));
    source = "boot";
  } else {
    const [cities, edges] = await Promise.all([deps.fetchJson("cities.json"), deps.fetchJson("edges.json")]);
    assertRuntimeCities(cities, "cities.json");
    assertRuntimeEdges(edges, "edges.json");
    rawCities = cities;
    rawEdges = edges;
    source = "legacy";
  }

  // Geometry is intentionally omitted on the cold path: the adapter
  // synthesises straight-line stubs and real polylines stream in per tile.
  const emptyGeometries: RawEdgeGeometries = { geometries: [] };
  const bundle: ProductionArtifactBundle = {
    meta,
    rawCities,
    rawEdges,
    rawEdgeGeometries: emptyGeometries,
    rawStations: stationsResult?.json ?? null
  };
  return { dataset: buildProductionPlannerData(bundle), source };
}

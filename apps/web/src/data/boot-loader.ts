import { createDiagnostics, summarizeError } from "../app-shell/diagnostics.ts";
import { productionData } from "../config/env.ts";
import { addRegionalNetwork, regionalNetwork, regionalInterest } from "./regional.ts";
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
import { assertCityIdRedirectsArtifact } from "./city-id-redirects.ts";
import { buildProductionPlannerData } from "./production-adapter.ts";

const diagnostics = createDiagnostics("web/data/boot");

async function optionalRegion<T>(name: string, load: () => Promise<T | null>): Promise<T | null> {
  try {
    const data = await load();
    if (data === null) diagnostics.warn("Optional regional data unavailable", { source: name });
    return data;
  } catch (error) {
    diagnostics.warn("Failed to load regional data", { source: name, error: summarizeError(error) });
    return null;
  }
}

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

async function loadGraph(deps: BootLoaderDeps) {
  const bootResult = await deps.fetchOptionalJson("boot.json", assertBootArtifact);
  if (bootResult) {
    const { rawCities, rawEdges } = bootArtifactToRecords(bootResult.json);
    assertRuntimeCities(rawCities, "boot.json cities");
    assertRuntimeEdges(rawEdges, "boot.json edges");
    return { rawCities, rawEdges, source: "boot" as const };
  }
  // The graph fallback is independent of station metadata and regional files.
  const [rawCities, rawEdges] = await Promise.all([deps.fetchJson("cities.json"), deps.fetchJson("edges.json")]);
  assertRuntimeCities(rawCities, "cities.json");
  assertRuntimeEdges(rawEdges, "edges.json");
  return { rawCities, rawEdges, source: "legacy" as const };
}

export async function loadPlannerDatasetFromArtifacts(deps: BootLoaderDeps): Promise<BootLoadResult> {
  const [meta, graph, stationsResult, redirectsResult, extra, interest] = await Promise.all([
    deps.fetchJson("meta.json"),
    loadGraph(deps),
    deps.fetchOptionalJson("stations.json", assertRuntimeStationArtifact),
    // Optional; published by aggregate builds, listed in the dataset manifest
    // when present and fetched through the same versioned/R2 base path.
    deps.fetchOptionalJson("city-id-redirects.json", assertCityIdRedirectsArtifact),
    productionData
      ? optionalRegion("network", regionalNetwork) : null,
    productionData
      ? optionalRegion("interest", regionalInterest) : undefined
  ]);
  assertRuntimeArtifactMeta(meta, "meta.json");

  const { rawCities, rawEdges, source } = graph;
  if (extra) addRegionalNetwork(rawCities, rawEdges, extra);

  // Real polylines stream directly into the map after boot.
  const emptyGeometries: RawEdgeGeometries = { geometries: [] };
  const bundle: ProductionArtifactBundle = {
    meta,
    rawCities,
    rawEdges,
    rawEdgeGeometries: emptyGeometries,
    rawStations: stationsResult?.json ?? null,
    rawCityIdRedirects: redirectsResult?.json ?? null
  };
  return { dataset: buildProductionPlannerData(bundle, interest), source };
}

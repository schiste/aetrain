import { required } from "../lib/required.ts";
// WASM-backed PlannerModel implementation. Phase 1.4 of the WASM migration:
// the adapter speaks the same PlannerModel surface that planner-core.ts
// implements, so callers (the worker, the inline fallback path, tests) can
// swap engines without code changes.
//
// The Rust side owns:
//   * city/edge ingestion + invalid-edge accounting
//   * Dijkstra (single target + all reachable) — distances are u32 minutes
//     so results are byte-equivalent to the JS implementation
//   * findInterestingStops + searchCities ordering rules
//
// The adapter owns:
//   * mapping our PlannerCity / RoutePair shapes onto PlannerNodeInput /
//     PlannerEdgeInput (plus the routeData key parser)
//   * an edge-geometry index keyed by canonical "fromId toId" pairs (stored in
//     both directions so a path traversal can look up the segment regardless
//     of edge orientation)
//   * stitching the pair-by-pair WASM path back into a deduplicated
//     GeoPoint[] using the shared geometry helpers
//   * an adjacency[] view + searchIndex view so legacy callers that read
//     these PlannerModel fields directly keep working

import { createDiagnostics, elapsedSince, now, summarizeError } from "../app-shell/diagnostics.ts";
import { geometryKey } from "../data/production-adapter.ts";
import { createSearchIndex, deriveTripPlan as derivePlan } from "./planner-core.ts";
import {
  appendGeometry,
  augmentRouteGeometry,
  defaultEdgeGeometry,
  releaseRouteGeometry,
  reverseGeometry
} from "./planner-geometry.ts";
import { makeRouteKey, parseRouteKey } from "../data/route-keys.ts";
import type {
  GeoPoint,
  PlannerArtifacts,
  PlannerCity,
  PlannerRouteData,
  RawEdgeGeometries,
  RoutePair
} from "../types/planner-dataset.ts";
import {
  createHopResolver,
  createIndexedHopResolver,
  edgeChanges,
  sanitizePenalty
} from "./planner-hops.ts";
import type {
  PlannerAdjacencyEntry,
  PlannerEdge,
  PlannerModel,
  PlannerModelOptions,
  PlannerReachableDistances,
  PlannerRouteResult,
  PlannerSearchIndexEntry,
  PlannerSegment,
  PlannerSuggestion,
  PlannerTripPlan
} from "../types/planner-engine.ts";
import {
  createWasmPlannerEngine,
  type PlannerEdgeInput,
  type PlannerNodeInput,
  type WasmPlannerEngine
} from "../../../../packages/ts/web-bindings/src/index.ts";

const diagnostics = createDiagnostics("web/engine/planner-wasm-adapter");

interface DerivedEdge {
  from: string;
  to: string;
  minutes: number;
  changes?: number;
  serviceClass?: string;
  night?: boolean;
  direct?: boolean | null;
  key: string;
  geometry?: GeoPoint[];
  isStubGeometry: boolean;
}

export async function createWasmPlannerModel(
  cities: PlannerCity[],
  routeData: PlannerRouteData,
  options: PlannerArtifacts & PlannerModelOptions = {}
): Promise<PlannerModel> {
  const startedAt = now();
  let transferPenaltyMin = sanitizePenalty(options.transferPenaltyMin);

  // Derive the canonical edge list once: prefer routePairs (geometry-bearing)
  // and fall back to routeData (string-keyed, no geometry). Mirrors
  // planner-core.ts' buildPlannerGraph branch logic.
  const cityMap: Record<string, PlannerCity> = Object.create(null) as Record<
    string,
    PlannerCity
  >;
  const cityIndexById = new Map<string, number>();
  cities.forEach((city, index) => {
    cityMap[city.id] = city;
    cityIndexById.set(city.id, index);
  });
  // Duplicate ids / bad coordinates are rejected by the Rust constructor
  // (PlannerError) and surface as a thrown Error from createWasmPlannerEngine.
  const indexed = options.indexed;
  const { derivedEdges, invalidFromInput } = indexed
    ? { derivedEdges: [], invalidFromInput: [] }
    : deriveEdges(routeData, options.routePairs);

  // Aliases ride along from the dataset's search index (indexed by position in
  // `cities`) so the Rust engine can match exonyms like "Vienna" -> Wien.
  const aliasesByCityIndex = new Map<number, string[]>();
  for (const entry of indexed ? [] : options.searchIndex ?? []) {
    if (entry.aliasesNormalized && entry.aliasesNormalized.length > 0) {
      aliasesByCityIndex.set(entry.cityIndex, entry.aliasesNormalized);
    }
  }
  const wasmNodes: PlannerNodeInput[] = cities.map((city, cityIndex) => ({
    id: city.id,
    name: city.name,
    lat: city.lat,
    lon: city.lon,
    country: city.country,
    population: city.pop,
    interest: city.interest,
    aliases: indexed?.aliases[cityIndex] ?? aliasesByCityIndex.get(cityIndex) ?? []
  }));
  const wasmEdges: PlannerEdgeInput[] | Uint32Array = indexed?.rows ?? derivedEdges.map((edge) => ({
    from: edge.from,
    to: edge.to,
    minutes: edge.minutes,
    changes: edgeChanges(edge.changes)
  }));

  let wasmEngine: WasmPlannerEngine;
  try {
    wasmEngine = await createWasmPlannerEngine(wasmNodes, wasmEdges);
  } catch (error) {
    diagnostics.error("wasm planner engine construction failed", {
      city_count: cities.length,
      edge_count: indexed ? indexed.rows.length / 4 : wasmEdges.length,
      duration_ms: elapsedSince(startedAt),
      error: summarizeError(error)
    });
    throw error;
  }
  wasmEngine.setTransferPenalty(transferPenaltyMin);

  // Build the full PlannerEdge / PlannerAdjacencyEntry views the legacy
  // PlannerModel surface promises. Edges that point at unknown city ids
  // were already siphoned into invalidFromInput; we still cross-check against
  // the WASM view to surface any extra invalid keys (self-loops the JS path
  // would silently drop, for example).
  const edges: PlannerEdge[] = [];
  function edgeView(): PlannerEdge[] {
    if (indexed && !edges.length) {
      for (let i = 0; i < indexed.rows.length; i += 4) {
        const pair = indexed.pairAt(i / 4);
        edges.push({ ...pair, key: makeRouteKey(pair.from, pair.to),
          fromIndex: required(indexed.rows[i], "route column"), toIndex: required(indexed.rows[i + 1], "route column") });
      }
    }
    return edges;
  }
  // WASM routes directly on its graph. Build the JS adjacency view only
  // for legacy readers and geometry updates that need it.
  let adjacencyView: PlannerAdjacencyEntry[][] | undefined;
  function adjacency() {
    if (adjacencyView) return adjacencyView;
    const rows: PlannerAdjacencyEntry[][] = Array.from({ length: cities.length }, () => []);
    for (const edge of edgeView()) {
      const common = { t: edge.minutes, changes: edge.changes, isStubGeometry: edge.isStubGeometry };
      required(rows[edge.fromIndex], "origin row").push({ ...common, toIndex: edge.toIndex, geometry: edge.geometry });
      required(rows[edge.toIndex], "destination row").push({ ...common, toIndex: edge.fromIndex, geometry: reverseGeometry(edge.geometry) });
    }
    return adjacencyView = rows;
  }
  const edgeGeometryIndex = new Map<string, GeoPoint[]>();
  const geometryViews = { adjacency, index: edgeGeometryIndex };

  for (const derived of derivedEdges) {
    const fromIndex = cityIndexById.get(derived.from);
    const toIndex = cityIndexById.get(derived.to);
    if (fromIndex === undefined || toIndex === undefined || fromIndex === toIndex) {
      // The WASM engine will have already pushed this into invalidEdges —
      // we just skip locally so adjacency stays consistent.
      continue;
    }

    edges.push({
      from: derived.from,
      fromIndex,
      to: derived.to,
      toIndex,
      minutes: derived.minutes,
      changes: derived.changes,
      serviceClass: derived.serviceClass,
      night: derived.night,
      direct: derived.direct,
      key: derived.key,
      geometry: derived.geometry,
      isStubGeometry: derived.isStubGeometry
    });

    if (derived.geometry && derived.geometry.length > 0) {
      // Index the geometry both ways so path stitching does not care which
      // direction the path traversal walked the edge in.
      const reversed = reverseGeometry(derived.geometry);
      edgeGeometryIndex.set(geometryKey(derived.from, derived.to), derived.geometry);
      if (reversed) {
        edgeGeometryIndex.set(geometryKey(derived.to, derived.from), reversed);
      }
    }
  }

  // Merge invalid-key sources. Use a Set to dedupe — WASM and the input
  // derivation can both flag the same key and we only want to surface it
  // once.
  const wasmInvalidKeys = wasmEngine
    .invalidEdges()
    .map(([from, to]) => makeRouteKey(from, to));
  const invalidRouteKeys = Array.from(
    new Set([...invalidFromInput, ...wasmInvalidKeys])
  );

  let searchIndex: PlannerSearchIndexEntry[] | undefined;
  let hopResolver: ReturnType<typeof createHopResolver> | undefined;

  const model: PlannerModel = {
    cities,
    cityMap,
    get edges() { return edgeView(); },
    invalidRouteKeys,
    get adjacency() { return adjacency(); },
    cityIndexById,
    get searchIndex() { return searchIndex ??= createSearchIndex(cities, options.searchIndex); },
    dijkstra,
    dijkstraAll,
    findInterestingStops,
    deriveTripPlan,
    searchCities,
    augmentGeometry,
    releaseGeometry,
    get transferPenaltyMin(): number {
      return transferPenaltyMin;
    },
    setTransferPenalty(minutes: number): void {
      transferPenaltyMin = sanitizePenalty(minutes);
      wasmEngine.setTransferPenalty(transferPenaltyMin);
    }
  };

  diagnostics.info("wasm planner model constructed", {
    city_count: cities.length,
    edge_count: wasmEngine.edgeCount(),
    indexed_routes: !!indexed,
    invalid_route_count: invalidRouteKeys.length,
    duration_ms: elapsedSince(startedAt)
  });

  return model;

  function dijkstra(startId: string, endId: string): PlannerRouteResult | null {
    const callStartedAt = now();
    if (startId === endId) {
      // Mirror planner-core.ts / Rust: a known city routed to itself is a
      // zero-length single-entry path; an unknown id is no route at all.
      if (!cityIndexById.has(startId)) {
        return null;
      }
      return {
        time: 0,
        path: [startId],
        cost: 0,
        changes: 0,
        legChanges: [],
        hops: [],
        geometry: singletonGeometry(startId)
      };
    }

    const result = wasmEngine.shortestPath(startId, endId);
    if (!result) {
      diagnostics.debug("wasm dijkstra: no path", {
        from: startId,
        to: endId,
        duration_ms: elapsedSince(callStartedAt)
      });
      return null;
    }

    hopResolver ??= indexed ? createIndexedHopResolver(indexed, cityIndexById) : createHopResolver(edges);
    const stitched: PlannerRouteResult = {
      time: result.time,
      path: result.path,
      cost: result.cost ?? result.time,
      changes: result.changes ?? 0,
      legChanges: result.legChanges ?? [],
      hops: hopResolver.resolve(result.path, transferPenaltyMin),
      geometry: stitchPathGeometry(result.path)
    };
    diagnostics.debug("wasm dijkstra: ok", {
      from: startId,
      to: endId,
      time: stitched.time,
      hops: stitched.path.length,
      duration_ms: elapsedSince(callStartedAt)
    });
    return stitched;
  }

  function dijkstraAll(startId: string): PlannerReachableDistances {
    const callStartedAt = now();
    if (!cityIndexById.has(startId)) {
      return {};
    }
    const distances = wasmEngine.shortestPathAll(startId);
    diagnostics.debug("wasm dijkstraAll", {
      from: startId,
      reachable_count: Object.keys(distances).length,
      duration_ms: elapsedSince(callStartedAt)
    });
    return distances;
  }

  function findInterestingStops(
    segments: (PlannerSegment | null)[],
    tripIds: string[]
  ): PlannerSuggestion[] {
    const callStartedAt = now();
    const validSegments = segments.filter(
      (segment): segment is PlannerSegment => segment !== null
    );
    const wasmInputSegments = validSegments.map((segment) => ({
      time: segment.time,
      path: segment.path
    }));

    const wasmResults = wasmEngine.findInterestingStops(tripIds, wasmInputSegments);
    const suggestions: PlannerSuggestion[] = [];
    for (const raw of wasmResults) {
      const city = cityMap[raw.id];
      if (!city) {
        // The WASM engine only emits ids of cities it knows about, so this
        // is essentially impossible — guard for safety.
        continue;
      }
      suggestions.push({
        id: raw.id,
        city,
        afterStop: raw.afterStop,
        detourMin: raw.detourMin
      });
    }
    diagnostics.debug("wasm findInterestingStops", {
      trip_length: tripIds.length,
      segment_count: validSegments.length,
      suggestion_count: suggestions.length,
      duration_ms: elapsedSince(callStartedAt)
    });
    return suggestions;
  }

  function deriveTripPlan(trip: string[]): PlannerTripPlan {
    const callStartedAt = now();
    const plan = derivePlan({ dijkstra, dijkstraAll, findInterestingStops }, trip);
    diagnostics.info("wasm deriveTripPlan", {
      trip_length: trip.length,
      segment_count: plan.segments.length,
      suggestion_count: plan.suggestions.length,
      duration_ms: elapsedSince(callStartedAt)
    });
    return plan;
  }

  function searchCities(query: string, limit?: number): PlannerCity[] {
    const callStartedAt = now();
    const effectiveLimit = typeof limit === "number" && limit > 0 ? limit : 14;
    if (typeof query !== "string" || query.trim().length === 0) {
      return [];
    }
    const wasmResults = wasmEngine.searchCities(query, effectiveLimit);
    const out: PlannerCity[] = [];
    for (const node of wasmResults) {
      const city = cityMap[node.id];
      if (city) {
        out.push(city);
      }
    }
    diagnostics.debug("wasm searchCities", {
      query_length: query.length,
      result_count: out.length,
      limit: effectiveLimit,
      duration_ms: elapsedSince(callStartedAt)
    });
    return out;
  }

  function stitchPathGeometry(path: string[]): GeoPoint[] {
    const merged: GeoPoint[] = [];
    for (let index = 1; index < path.length; index += 1) {
      const fromId = path[index - 1];
      const toId = path[index];
      if (fromId === undefined || toId === undefined) continue;
      const fromCity = cityMap[fromId];
      const toCity = cityMap[toId];
      if (!fromCity || !toCity) continue;

      const segmentGeometry =
        edgeGeometryIndex.get(geometryKey(fromId, toId)) ??
        defaultEdgeGeometry(fromCity, toCity);
      appendGeometry(merged, segmentGeometry);
    }
    return merged;
  }

  function singletonGeometry(id: string): GeoPoint[] | undefined {
    const city = cityMap[id];
    if (!city) return undefined;
    return [{ lat: city.lat, lon: city.lon }];
  }

  function augmentGeometry(rawEdgeGeometries: RawEdgeGeometries): PlannerEdge[] {
    const startedAt = now();
    const { touchedEdges, decodedCount, updatedAdjacency } =
      augmentRouteGeometry(rawEdgeGeometries, edgeView(), geometryViews);

    diagnostics.info("augment-geometry:end", {
      geometry_count: rawEdgeGeometries.geometries.length,
      decoded_geometry_count: decodedCount,
      updated_edge_count: touchedEdges.length,
      updated_adjacency_count: updatedAdjacency,
      duration_ms: elapsedSince(startedAt)
    });

    return touchedEdges;
  }

  function releaseGeometry(pairs: ReadonlyArray<readonly [string, string]>): PlannerEdge[] {
    return releaseRouteGeometry(pairs, edgeView(), cityMap, geometryViews);
  }
}

function deriveEdges(
  routeData: PlannerRouteData,
  routePairs: readonly RoutePair[] | undefined
): { derivedEdges: DerivedEdge[]; invalidFromInput: string[] } {
  const derivedEdges: DerivedEdge[] = [];
  const invalidFromInput: string[] = [];

  if (Array.isArray(routePairs) && routePairs.length > 0) {
    for (const pair of routePairs) {
      derivedEdges.push({
        from: pair.from,
        to: pair.to,
        minutes: pair.minutes,
        changes:
          typeof pair.changes === "number" ? edgeChanges(pair.changes) : undefined,
        serviceClass: pair.serviceClass,
        night: pair.night,
        direct: pair.direct,
        key: makeRouteKey(pair.from, pair.to),
        geometry: pair.geometry,
        isStubGeometry: pair.isStubGeometry === true
      });
    }
  } else {
    for (const [routeKey, travelMinutes] of Object.entries(routeData)) {
      const endpoints = parseRouteKey(routeKey);
      if (!endpoints) {
        invalidFromInput.push(routeKey);
        continue;
      }
      derivedEdges.push({
        from: endpoints[0],
        to: endpoints[1],
        minutes: travelMinutes,
        key: routeKey,
        // routeData-only entries have no geometry; stubs (see planner-core).
        isStubGeometry: true
      });
    }
  }

  return { derivedEdges, invalidFromInput };
}

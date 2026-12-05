// Public planner engine interface used by the store, UI, workers, and clients.
// The engine/planner-core.ts module provides an inline implementation; the worker/client
// pair (engine/planner-client.ts + workers/planner.worker.ts) provides a
// concurrent implementation that conforms to the same shape.

import type {
  GeoPoint,
  PlannerArtifacts,
  PlannerCity,
  PlannerRouteData,
  RawEdgeGeometries,
  SearchIndexEntry
} from "./planner-dataset.ts";

export interface PlannerEdge {
  /** Canonical city id. */
  from: string;
  /** Canonical city id. */
  to: string;
  fromIndex: number;
  toIndex: number;
  minutes: number;
  key: string;
  geometry?: GeoPoint[];
  // True when geometry is a 2-point endpoint stub synthesized by the data
  // adapter (no real polyline available for this corridor yet). Flipped to
  // false in augmentGeometry once a chunk-backed polyline is merged.
  isStubGeometry?: boolean;
  /** LOD of the merged polyline (0/absent = full detail). See RawEdgeGeometry.lod. */
  geometryLod?: number;
}

export interface PlannerAdjacencyEntry {
  toIndex: number;
  t: number;
  geometry?: GeoPoint[];
  isStubGeometry?: boolean;
}

export interface PlannerSearchIndexEntry {
  city: PlannerCity;
  cityNameNormalized: string;
  countryNormalized: string;
  aliasesNormalized: string[];
  searchText: string;
}

export interface PlannerRouteResult {
  time: number;
  /** Canonical city ids, origin to destination inclusive. */
  path: string[];
  geometry?: GeoPoint[];
}

/** Minutes keyed by canonical city id. */
export type PlannerReachableDistances = Record<string, number>;

export type PlannerSegment = PlannerRouteResult;

export interface PlannerSuggestion {
  /** Canonical city id (same as `city.id`). */
  id: string;
  city: PlannerCity;
  afterStop: number;
  detourMin: number;
}

export interface PlannerTripPlan {
  distFromLast: PlannerReachableDistances;
  segments: (PlannerSegment | null)[];
  suggestions: PlannerSuggestion[];
}

export type PlannerEngineKind = "wasm" | "js-fallback";

export interface PlannerModelMetadata {
  cities: PlannerCity[];
  /** City lookup keyed by canonical city id. */
  cityMap: Record<string, PlannerCity>;
  edges: PlannerEdge[];
  /** Dropped edges as `"<fromId>|<toId>"` (or the raw key if unparsable). */
  invalidRouteKeys: string[];
  /**
   * Identifies the engine that produced this metadata. Optional so legacy
   * metadata payloads stay structurally compatible; populated by the worker
   * (planner.worker.ts) and the inline fallback in planner-client.ts.
   */
  engineKind?: PlannerEngineKind;
}

export interface PlannerModel extends PlannerModelMetadata {
  adjacency: PlannerAdjacencyEntry[][];
  cityIndexById: Map<string, number>;
  searchIndex: PlannerSearchIndexEntry[];
  dijkstra(startId: string, endId: string): PlannerRouteResult | null;
  dijkstraAll(startId: string): PlannerReachableDistances;
  findInterestingStops(
    segments: (PlannerSegment | null)[],
    tripIds: string[]
  ): PlannerSuggestion[];
  deriveTripPlan(trip: string[]): PlannerTripPlan;
  searchCities(query: string, limit?: number): PlannerCity[];
  /**
   * Hot-upgrade path: merge a freshly-loaded RawEdgeGeometries artifact into
   * the model's geometry index (and the metadata edges array) without
   * rebuilding the routing graph. Routing continues to use straight-line
   * fallbacks until the next derive that observes the augmented geometry.
   *
   * Returns the edges this call actually touched (those a real polyline was
   * merged onto). The worker echoes only these back across the boundary
   * instead of the full ~13k-edge array, so a per-chunk augment clones a
   * handful of edges rather than the whole network — see planner.worker.ts.
   */
  augmentGeometry(rawEdgeGeometries: RawEdgeGeometries): PlannerEdge[];

  /**
   * Inverse of augmentGeometry for memory-capped tile streaming: revert the
   * edges named by `pairs` (`[fromId, toId]`, either direction) to the
   * synthesized 2-point stub and flag them `isStubGeometry`. Returns the edges
   * touched so the worker can echo just those back.
   */
  releaseGeometry(pairs: ReadonlyArray<readonly [string, string]>): PlannerEdge[];
}

export interface PlannerEngine {
  metadata: PlannerModelMetadata;
  close(): void;
  /** `trip` is an ordered list of canonical city ids. */
  deriveTripPlan(args: { trip: string[] }): Promise<PlannerTripPlan>;
  searchCities(args: { query: string; limit: number }): Promise<PlannerCity[]>;
  /**
   * Augment the worker-side planner model with previously-deferred edge
   * geometry. Resolves once the worker has merged the new geometry index
   * — the next derive call will produce route polylines with curves.
   */
  augmentGeometry(rawEdgeGeometries: RawEdgeGeometries): Promise<void>;
  /**
   * Drop streamed geometry for evicted tiles (see PlannerModel.releaseGeometry).
   * Optional so engines/mocks that predate tile streaming stay valid.
   */
  releaseGeometry?(pairs: Array<[string, string]>): Promise<void>;
}

// Convenience re-exports so consumers can pull dataset shapes from one place.
export type {
  GeoPoint,
  PlannerArtifacts,
  PlannerCity,
  PlannerRouteData,
  SearchIndexEntry
};

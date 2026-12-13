// Thin TypeScript wrapper around the wasm-pack output of
// packages/rust/aetrain-routing-wasm. All interesting logic lives in Rust;
// this module owns: WASM instance lifecycle (initialised once per module),
// JSON-shape narrowing on the JS side, and a typed surface that conforms to
// the planner-protocol the worker programs against.

import initWasm, {
  PlannerGraph as WasmPlannerGraph
} from "../../../rust/aetrain-routing-wasm/pkg/aetrain_routing_wasm.js";
import wasmUrl from "../../../rust/aetrain-routing-wasm/pkg/aetrain_routing_wasm_bg.wasm?url";

/**
 * `id` is the canonical Aetrain city id and the only key the engine routes
 * on; `name` is display/search data. Ids must be unique and coordinates
 * finite or `createWasmPlannerEngine` rejects.
 */
export interface PlannerNodeInput {
  id: string;
  name: string;
  lat: number;
  lon: number;
  country: string;
  population: number;
  interest: number;
  /** Searchable alternative names (exonyms etc.); never shown as the name. */
  aliases?: readonly string[];
}

export interface PlannerEdgeInput {
  /** Canonical city id. */
  from: string;
  /** Canonical city id. */
  to: string;
  minutes: number;
  /**
   * Changes embedded in riding this edge (`change_count_estimate`; unknown is
   * sent as 0 or omitted). Only affects routing when a transfer penalty is set.
   */
  changes?: number;
}

export interface PlannerRouteResult {
  /** Travel minutes along the path (no transfer penalty included). */
  time: number;
  /** Canonical city ids, origin to destination inclusive. */
  path: string[];
  /** Optimised cost: `time + transferPenalty * changes` (== `time` at penalty 0). */
  cost?: number;
  /** Total changes along the path. */
  changes?: number;
  /** Changes of each edge of the path (`path.length - 1` entries). */
  legChanges?: number[];
}

export interface PlannerSuggestion {
  /** Canonical city id of the suggested stop. */
  id: string;
  afterStop: number;
  detourMin: number;
}

export interface WasmPlannerEngine {
  cityCount(): number;
  edgeCount(): number;
  /** Edges dropped at build time, as `[fromId, toId]` pairs. */
  invalidEdges(): [string, string][];
  /** Minutes added to the cost per change; 0 (default) keeps minutes-only routing. */
  setTransferPenalty(penaltyMin: number): void;
  shortestPath(from: string, to: string): PlannerRouteResult | null;
  /** Distances (optimised cost) keyed by canonical city id. */
  shortestPathAll(from: string): Record<string, number>;
  findInterestingStops(
    trip: readonly string[],
    segments: readonly PlannerRouteResult[]
  ): PlannerSuggestion[];
  searchCities(query: string, limit: number): PlannerNodeInput[];
  /** Releases the underlying WASM instance handle. Idempotent. */
  free(): void;
}

let wasmReady: Promise<void> | null = null;

async function ensureWasmInitialised(): Promise<void> {
  if (!wasmReady) {
    wasmReady = initWasm({ module_or_path: wasmUrl }).then(() => undefined);
  }
  return wasmReady;
}

/**
 * Kick off the WASM module compile without waiting on it. Safe to call
 * many times — the underlying promise is cached. The planner worker
 * calls this at module-load time so the ~300ms wasm-bindgen init runs
 * in parallel with the dataset fetch + parse, instead of blocking the
 * INITIALIZE message that arrives after both finish.
 *
 * The returned promise can be awaited if a caller needs to gate on
 * readiness; createWasmPlannerEngine already awaits it internally.
 */
export function prewarmWasm(): Promise<void> {
  return ensureWasmInitialised();
}

export async function createWasmPlannerEngine(
  nodes: readonly PlannerNodeInput[],
  edges: readonly PlannerEdgeInput[] | Uint32Array
): Promise<WasmPlannerEngine> {
  await ensureWasmInitialised();
  // Throws (a string from Rust) on duplicate ids / non-finite coordinates.
  let graph: WasmPlannerGraph;
  try {
    graph = edges instanceof Uint32Array
      ? WasmPlannerGraph.fromIndexed(nodes, edges)
      : new WasmPlannerGraph(nodes, edges);
  } catch (error) {
    throw error instanceof Error
      ? error
      : new Error(`wasm planner graph construction failed: ${String(error)}`);
  }
  let disposed = false;

  return {
    cityCount: () => graph.cityCount(),
    edgeCount: () => graph.edgeCount(),
    invalidEdges: () => graph.invalidEdges() as [string, string][],
    setTransferPenalty: (penaltyMin: number) => graph.setTransferPenalty(penaltyMin),
    shortestPath: (from: string, to: string) =>
      graph.shortestPath(from, to) as PlannerRouteResult | null,
    shortestPathAll: (from: string) =>
      graph.shortestPathAll(from) as Record<string, number>,
    findInterestingStops: (trip, segments) =>
      graph.findInterestingStops(
        trip as string[],
        segments as PlannerRouteResult[]
      ) as PlannerSuggestion[],
    searchCities: (query: string, limit: number) =>
      graph.searchCities(query, limit) as PlannerNodeInput[],
    free: () => {
      if (disposed) {
        return;
      }
      disposed = true;
      graph.free();
    }
  };
}

import { productionData } from "../config/env.ts";
import {
  createDiagnostics,
  ingestRelayedEvent,
  summarizeError
} from "../app-shell/diagnostics.ts";
import { snapshotBytes, snapshotInfo } from "../data/planner-snapshot.ts";
import { makeRouteKey, parseRouteKey } from "../data/route-keys.ts";
import { edgeChanges } from "./planner-hops.ts";
import { createPlannerModel, createSearchIndex, searchCities } from "./planner-core.ts";
import { createRequestDispatcher } from "./request-dispatcher.ts";
import type { DiagnosticsEvent } from "../types/diagnostics.ts";
import type {
  PlannerArtifacts,
  PlannerCity,
  PlannerRouteData,
  RawEdgeGeometries
} from "../types/planner-dataset.ts";
import type {
  PlannerEdge,
  PlannerEngine,
  PlannerModelMetadata,
  PlannerTripPlan
} from "../types/planner-engine.ts";
import {
  deserializePlannerError,
  PLANNER_WORKER_MESSAGE_TYPES,
  type PlannerWorkerMessageType,
  type PlannerWorkerResponse
} from "./planner-protocol.ts";

const diagnostics = createDiagnostics("web/engine/planner-client");
const WORKER_DIAG_SCOPE_PREFIX = "worker:planner";

/**
 * Recognize the worker-diagnostics envelope and forward it into the
 * main-thread store. Returns true if the message was a diagnostics relay
 * (caller should bail before running protocol handling), false otherwise.
 *
 * Defined as a free function so it can be attached to both the prewarmed
 * worker (events flowing during INITIALIZE wait) and the post-attach
 * handler — without this, the prewarm-window wasm prewarm metric would
 * be lost.
 */
function tryIngestWorkerDiagnostic(message: unknown): boolean {
  if (!message || typeof message !== "object") {
    return false;
  }
  const envelope = message as { __aetrain_diag?: DiagnosticsEvent };
  const event = envelope.__aetrain_diag;
  if (!event) {
    return false;
  }
  ingestRelayedEvent(event, WORKER_DIAG_SCOPE_PREFIX);
  return true;
}

interface PendingRequest {
  type: PlannerWorkerMessageType;
  startedAt: number;
  requestId: string;
  resolve: (value: unknown) => void;
  reject: (reason?: unknown) => void;
}

/**
 * A planner worker that has been spawned but not yet initialized with data.
 * Used by the boot sequence to pre-warm the worker process while the dataset
 * is still loading — saving ~100-300ms on a cold start by overlapping module
 * resolution + WASM compilation with the dataset fetch.
 */
export interface PrewarmedPlannerClient {
  initialize(
    cities: PlannerCity[],
    routeData: PlannerRouteData,
    plannerArtifacts?: PlannerArtifacts
  ): Promise<PlannerEngine>;
  /** Tear down a pre-warmed worker that will not receive an INITIALIZE. */
  abort(): void;
}

/**
 * Spawn a planner worker without sending the INITIALIZE message yet. The
 * caller is responsible for either calling `.initialize(...)` to consume it
 * or `.abort()` to release the worker process.
 *
 * Falls through to a non-pre-warmable shim when the Worker API is missing so
 * callers can use the same shape in tests / SSR.
 */
export function prewarmPlannerClient(): PrewarmedPlannerClient {
  if (typeof Worker === "undefined") {
    diagnostics.warn("worker api unavailable, prewarm returning inline shim");
    let shimConsumed = false;
    return {
      initialize(cities, routeData, plannerArtifacts = {}) {
        if (shimConsumed) {
          return Promise.reject(
            new Error("Pre-warmed planner worker already consumed")
          );
        }
        shimConsumed = true;
        return Promise.resolve(
          createInlinePlannerClient(cities, routeData, plannerArtifacts)
        );
      },
      abort(): void {
        shimConsumed = true;
      }
    };
  }

  const startedAt = now();
  const worker = new Worker(
    new URL("../workers/planner.worker.ts", import.meta.url),
    { type: "module" }
  );
  // Capture diag envelopes that may arrive during the prewarm window
  // (wasm-prewarm metric, early init logs) before attachPlannerClient
  // installs its own listener. The listener stays installed afterwards —
  // multiple addEventListener("message", ...) handlers all fire, and our
  // protocol handler bails on `__aetrain_diag` envelopes.
  worker.addEventListener("message", (event: MessageEvent<unknown>) => {
    tryIngestWorkerDiagnostic(event.data);
  });
  diagnostics.info("pre-warmed planner worker spawned", {
    started_at: startedAt
  });

  let consumed = false;
  return {
    async initialize(
      cities: PlannerCity[],
      routeData: PlannerRouteData,
      plannerArtifacts: PlannerArtifacts = {}
    ): Promise<PlannerEngine> {
      if (consumed) {
        throw new Error("Pre-warmed planner worker already consumed");
      }
      consumed = true;
      diagnostics.info("attaching planner client to pre-warmed worker", {
        prewarm_age_ms: elapsedSince(startedAt),
        city_count: cities.length
      });
      const snapshot = snapshotInfo.get(cities);
      if (snapshot) performance.mark("aetrain-snapshot");
      const pairs = snapshot ? undefined : plannerArtifacts.routePairs;
      if (!productionData || (!snapshot && !pairs?.length)) {
        return attachPlannerClient(worker, cities, routeData, plannerArtifacts);
      }
      // The map and search can use validated pairs while WASM builds its
      // routing tables. Only journey calculations depend on that worker.
      const indexes = new Map(cities.map((city, i) => [city.id, i]));
      if (indexes.size !== cities.length || pairs?.some(pair => pair.from === pair.to ||
          !indexes.has(pair.from) || !indexes.has(pair.to))) {
        return attachPlannerClient(worker, cities, routeData, plannerArtifacts);
      }
      let edges: PlannerEdge[] | undefined;
      const buildEdges = () => plannerArtifacts.routePairs!.map(pair => ({
        from: pair.from,
        to: pair.to,
        fromIndex: indexes.get(pair.from)!,
        toIndex: indexes.get(pair.to)!,
        key: makeRouteKey(pair.from, pair.to),
        minutes: pair.minutes,
        changes: typeof pair.changes === "number" ? edgeChanges(pair.changes) : undefined,
        serviceClass: pair.serviceClass,
        direct: pair.direct,
        night: pair.night,
        geometry: pair.geometry,
        isStubGeometry: pair.isStubGeometry === true
      }));
      // Resolve only the routes touched by visible tiles. Numeric pair
      // keys avoid creating a second graph of string IDs on the UI thread.
      let minutes: Map<number, number> | undefined;
      const lookup = (key: string) => {
        const ids = parseRouteKey(key);
        if (!ids || !snapshot) return;
        const fromIndex = indexes.get(ids[0]), toIndex = indexes.get(ids[1]);
        if (fromIndex === undefined || toIndex === undefined) return;
        if (!minutes) {
          minutes = new Map();
          const rows = snapshot.edges;
          for (let i = 0; i < rows.length; i += 6) {
            minutes.set(rows[i]! * cities.length + rows[i + 1]!, rows[i + 2]!);
          }
        }
        const duration = minutes.get(fromIndex * cities.length + toIndex);
        if (duration === undefined) return;
        return { key, from: ids[0], to: ids[1], fromIndex, toIndex, minutes: duration, isStubGeometry: true };
      };
      const metadata: PlannerModelMetadata = {
        cities,
        cityMap: Object.fromEntries(cities.map(city => [city.id, city])),
        snapshot: snapshot && { connected: snapshot.connected, edgeCount: snapshot.edgeCount, lookup },
        get edges() { return edges ??= buildEdges(); },
        invalidRouteKeys: []
      };
      let ready = false;
      let localIndex: ReturnType<typeof createSearchIndex> | undefined;
      const engine = attachPlannerClient(worker, cities, routeData, plannerArtifacts, metadata)
        .catch(error => {
          worker.terminate();
          diagnostics.warn("routing worker failed, using inline planner", { error: summarizeError(error) });
          return createInlinePlannerClient(cities, routeData, plannerArtifacts);
        }).then(client => {
          metadata.engineKind = client.metadata.engineKind;
          metadata.invalidRouteKeys = client.metadata.invalidRouteKeys;
          localIndex = undefined;
          ready = true;
          performance.mark("aetrain-routing-ready");
          return client;
        });
      return {
        metadata,
        close: () => worker.terminate(),
        deriveTripPlan: async args => (await engine).deriveTripPlan(args),
        setTransferPenalty: async args => (await engine).setTransferPenalty(args),
        augmentGeometry: async raw => (await engine).augmentGeometry(raw),
        releaseGeometry: async keys => (await engine).releaseGeometry?.(keys) ?? [],
        async searchCities(args) {
          if (ready) return (await engine).searchCities(args);
          localIndex ??= createSearchIndex(cities, plannerArtifacts.searchIndex);
          return searchCities({ searchIndex: localIndex }, args);
        }
      };
    },
    abort(): void {
      if (consumed) {
        return;
      }
      consumed = true;
      diagnostics.info("aborting unused pre-warmed planner worker");
      worker.terminate();
    }
  };
}

export async function createPlannerClient(
  cities: PlannerCity[],
  routeData: PlannerRouteData,
  plannerArtifacts: PlannerArtifacts = {}
): Promise<PlannerEngine> {
  return diagnostics.timeAsync("create-planner-client", async () => {
    if (typeof Worker === "undefined") {
      diagnostics.warn("worker api unavailable, using inline planner client");
      return createInlinePlannerClient(cities, routeData, plannerArtifacts);
    }

    const worker = new Worker(new URL("../workers/planner.worker.ts", import.meta.url), {
      type: "module"
    });
    // Same diag-relay shape as the prewarm path; see comment in
    // prewarmPlannerClient.
    worker.addEventListener("message", (event: MessageEvent<unknown>) => {
      tryIngestWorkerDiagnostic(event.data);
    });
    diagnostics.debug("spawned planner worker");
    return attachPlannerClient(worker, cities, routeData, plannerArtifacts);
  }, {
    city_count: cities.length,
    prepared_route_count: plannerArtifacts.routePairs?.length || 0
  });
}

/**
 * Lower number = sent to the worker first. The worker is single-threaded and
 * augment-geometry / derive-trip are long synchronous tasks, so interactive
 * search must not queue behind them (see request-dispatcher.ts).
 */
const REQUEST_PRIORITY: Record<PlannerWorkerMessageType, number> = {
  [PLANNER_WORKER_MESSAGE_TYPES.INITIALIZE]: 0,
  [PLANNER_WORKER_MESSAGE_TYPES.SEARCH_CITIES]: 0,
  [PLANNER_WORKER_MESSAGE_TYPES.DERIVE_TRIP]: 1,
  // Same level as derive-trip (FIFO) so a penalty change applies before the
  // derivations queued after it.
  [PLANNER_WORKER_MESSAGE_TYPES.SET_TRANSFER_PENALTY]: 1,
  // Lane C's LOD tile streaming: viewport tiles are merged via augment-geometry
  // and evicted via release-geometry. Both are background work below search and
  // derive-trip (the dispatcher ages them so they cannot starve).
  [PLANNER_WORKER_MESSAGE_TYPES.AUGMENT_GEOMETRY]: 2,
  [PLANNER_WORKER_MESSAGE_TYPES.RELEASE_GEOMETRY]: 2
};

async function attachPlannerClient(
  worker: Worker,
  cities: PlannerCity[],
  routeData: PlannerRouteData,
  plannerArtifacts: PlannerArtifacts,
  prepared?: PlannerModelMetadata
): Promise<PlannerEngine> {
  const pending = new Map<string, PendingRequest>();
  const dispatcher = createRequestDispatcher();
  let nextRequestId = 0;

  worker.addEventListener("message", (event: MessageEvent<PlannerWorkerResponse>) => {
    const message = event.data;
    if (!message || typeof message !== "object") {
      return;
    }
    // Diag relay envelopes are caught by a sibling listener installed
    // when the worker is spawned; bail here so we don't treat them as
    // protocol messages.
    if ((message as { __aetrain_diag?: unknown }).__aetrain_diag) {
      return;
    }
    const resolver = pending.get(message.requestId);
    if (!resolver) {
      return;
    }

    pending.delete(message.requestId);
    dispatcher.settle();
    if (message.ok) {
      diagnostics.metric("planner-worker-request:success", pending.size, {
        request_id: message.requestId,
        request_type: resolver.type,
        duration_ms: resolver.startedAt ? elapsedSince(resolver.startedAt) : null,
        pending_count: pending.size
      });
      resolver.resolve(message.payload);
      return;
    }

    const error = deserializePlannerError(message.error);
    diagnostics.error("planner worker request failed", {
      request_id: message.requestId,
      request_type: resolver.type,
      duration_ms: resolver.startedAt ? elapsedSince(resolver.startedAt) : null,
      error: summarizeError(error)
    });
    resolver.reject(error);
  });

  worker.addEventListener("error", (event: ErrorEvent) => {
    diagnostics.error("planner worker raised error event", {
      error: summarizeError(event.error || new Error(event.message || "Planner worker error"))
    });
    for (const { reject, type, startedAt, requestId } of pending.values()) {
      diagnostics.error("rejecting pending planner worker request", {
        request_id: requestId,
        request_type: type,
        duration_ms: startedAt ? elapsedSince(startedAt) : null
      });
      reject(event.error || new Error(event.message || "Planner worker error"));
    }
    pending.clear();
    dispatcher.reset();
  });

  function request<T>(type: PlannerWorkerMessageType, payload: unknown, transfer: Transferable[] = []): Promise<T> {
    const requestId = `planner-${nextRequestId}`;
    nextRequestId += 1;
    const startedAt = now();
    diagnostics.debug("posting planner worker request", {
      request_id: requestId,
      request_type: type,
      pending_count: pending.size
    });

    return new Promise<T>((resolve, reject) => {
      pending.set(requestId, {
        reject,
        requestId,
        resolve: resolve as (value: unknown) => void,
        startedAt,
        type
      });
      dispatcher.enqueue(REQUEST_PRIORITY[type] ?? 1, () => {
        worker.postMessage({ type, payload, requestId }, transfer);
      });
    });
  }

  const snapshot = snapshotBytes.get(cities);
  snapshotBytes.delete(cities);
  const result = await request<PlannerModelMetadata | (Pick<PlannerModelMetadata, "engineKind" | "invalidRouteKeys"> & { reusePairs: true })>(
    PLANNER_WORKER_MESSAGE_TYPES.INITIALIZE,
    snapshot ? { snapshot, reusePairs: !!prepared } : {
      cities,
      plannerArtifacts,
      reusePairs: !!prepared,
      routeData: plannerArtifacts.routePairs?.length ? undefined : routeData
    }, snapshot ? [snapshot] : []
  );
  const metadata = "reusePairs" in result
    ? Object.assign(prepared!, { engineKind: result.engineKind, invalidRouteKeys: result.invalidRouteKeys })
    : result;
  diagnostics.info("planner worker initialized", {
    city_count: metadata?.cities?.length || cities.length,
    edge_count: metadata?.snapshot?.edgeCount || metadata?.edges?.length || 0,
    invalid_route_count: metadata?.invalidRouteKeys?.length || 0,
    engine_kind: metadata?.engineKind || "unknown"
  });

  // Keep the edge objects already shared with the renderer. A tile changes
  // a small fraction of them, so index once and return only that subset.
  let byKey: Map<string, PlannerEdge> | undefined;
  function mergeEdges(incoming: PlannerEdge[] = [], released = false): PlannerEdge[] {
    byKey ??= new Map(metadata.edges.map(edge => [edge.key, edge]));
    const changed: PlannerEdge[] = [];
    for (const fresh of incoming) {
      const edge = byKey.get(fresh.key);
      if (!edge || !fresh.geometry) continue;
      edge.geometry = fresh.geometry;
      edge.isStubGeometry = fresh.isStubGeometry ?? released;
      edge.geometryLod = fresh.geometryLod;
      changed.push(edge);
    }
    return changed;
  }

  return {
    metadata,
    close(): void {
      diagnostics.info("terminating planner worker");
      worker.terminate();
    },
    deriveTripPlan({ trip }: { trip: string[] }): Promise<PlannerTripPlan> {
      return request<PlannerTripPlan>(PLANNER_WORKER_MESSAGE_TYPES.DERIVE_TRIP, { trip });
    },
    searchCities({ query, limit }: { query: string; limit: number }): Promise<PlannerCity[]> {
      return request<PlannerCity[]>(PLANNER_WORKER_MESSAGE_TYPES.SEARCH_CITIES, { query, limit });
    },
    async releaseGeometry(pairs: Array<[string, string]>): Promise<PlannerEdge[]> {
      const result = await request<{ edges?: PlannerEdge[] }>(
        PLANNER_WORKER_MESSAGE_TYPES.RELEASE_GEOMETRY,
        { pairs }
      );
      return mergeEdges(result?.edges, true);
    },
    async setTransferPenalty({ minutes }: { minutes: number }): Promise<void> {
      await request<{ minutes: number }>(
        PLANNER_WORKER_MESSAGE_TYPES.SET_TRANSFER_PENALTY,
        { minutes }
      );
    },
    async augmentGeometry(rawEdgeGeometries: RawEdgeGeometries): Promise<PlannerEdge[]> {
      const result = await request<{ edges?: PlannerEdge[] }>(
        PLANNER_WORKER_MESSAGE_TYPES.AUGMENT_GEOMETRY,
        { rawEdgeGeometries }
      );
      return mergeEdges(result?.edges);
    }
  };
}

function createInlinePlannerClient(
  cities: PlannerCity[],
  routeData: PlannerRouteData,
  plannerArtifacts: PlannerArtifacts
): PlannerEngine {
  const model = createPlannerModel(cities, routeData, plannerArtifacts);
  const metadata: PlannerModelMetadata = {
    cities: model.cities,
    cityMap: model.cityMap,
    edges: model.edges,
    invalidRouteKeys: model.invalidRouteKeys,
    engineKind: "js-fallback"
  };
  diagnostics.info("created inline planner client", {
    city_count: cities.length,
    edge_count: metadata.edges.length
  });

  return {
    metadata,
    close(): void {
      diagnostics.debug("closed inline planner client");
    },
    async deriveTripPlan({ trip }: { trip: string[] }): Promise<PlannerTripPlan> {
      return diagnostics.timeAsync("inline-derive-trip-plan", async () => {
        return model.deriveTripPlan(trip);
      }, {
        trip_length: trip.length
      });
    },
    async searchCities({ query, limit }: { query: string; limit: number }): Promise<PlannerCity[]> {
      return diagnostics.timeAsync("inline-search-cities", async () => {
        return model.searchCities(query, limit);
      }, {
        query_length: String(query || "").length,
        limit
      });
    },
    async setTransferPenalty({ minutes }: { minutes: number }): Promise<void> {
      model.setTransferPenalty(minutes);
    },
    async augmentGeometry(rawEdgeGeometries: RawEdgeGeometries): Promise<PlannerEdge[]> {
      diagnostics.info("inline planner augmenting geometry", {
        geometry_count: rawEdgeGeometries.geometries.length
      });
      return model.augmentGeometry(rawEdgeGeometries);
    },
    async releaseGeometry(pairs: Array<[string, string]>): Promise<PlannerEdge[]> {
      return model.releaseGeometry(pairs);
    }
  };
}

function now(): number {
  if (typeof performance !== "undefined" && typeof performance.now === "function") {
    return performance.now();
  }
  return Date.now();
}

function elapsedSince(startedAt: number): number {
  return Math.round((now() - startedAt) * 1000) / 1000;
}

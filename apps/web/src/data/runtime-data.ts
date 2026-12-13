import { decodeSnapshot, snapshotBytes } from "./planner-snapshot.ts";
import { regionalTiles } from "./regional.ts";
import {
  createDiagnostics,
  ingestRelayedEvent,
  summarizeError
} from "../app-shell/diagnostics.ts";
import type { DiagnosticsEvent } from "../types/diagnostics.ts";
import type {
  PlannerDataset,
  RawEdgeGeometries
} from "../types/planner-dataset.ts";
import {
  assertEdgeGeometryManifest,
  assertRuntimePlaceManifest,
  assertServicePatternManifest
} from "./artifact-guards.ts";
import { loadPlannerDatasetFromArtifacts } from "./boot-loader.ts";
import {
  assertRuntimeBookingProviders,
  assertRuntimeEdgeDetails
} from "./planner-dataset-contracts.ts";
import { createItineraryIndex, type ItineraryIndex } from "./itinerary.ts";
import {
  isTileManifest,
  legacyManifestToTiles,
  type TileManifest
} from "./geometry-tiles.ts";
import {
  configuredDataRoot,
  resolveDatasetLocation,
  type ResolvedDataset
} from "./dataset-location.ts";
import {
  fetchEdgeGeometryArtifact,
  type EdgeGeometryBoundingBox,
  type EdgeGeometryChunkResult
} from "./edge-geometry-artifacts.ts";
import {
  fetchServicePatternArtifact,
  type RawServicePatternArtifact,
  type ServicePatternChunkResult
} from "./service-pattern-artifacts.ts";
import {
  fetchRuntimePlaceArtifact,
  type PlannerPlace,
  type RuntimePlaceChunkResult
} from "./runtime-place-artifacts.ts";

// The data root is `VITE_DATA_BASE_URL` (R2 in production builds, same-origin
// `/data/production/` in dev, the checked-in fixture for e2e builds). The
// versioned artifact directory is discovered through `datasets/current.json`;
// see dataset-location.ts. Anchoring relative roots to the page origin gives a
// stable absolute URL in dev and prod.
let datasetLocationPromise: Promise<ResolvedDataset> | null = null;

/**
 * Resolve (once per page load) which dataset version is current and the
 * absolute base URL its immutable artifacts are served from. A failed
 * resolution is not cached so a retry can succeed.
 */
export function resolveDataset(): Promise<ResolvedDataset> {
  if (!datasetLocationPromise) {
    const root = configuredDataRoot(
      (import.meta as { env?: { VITE_DATA_BASE_URL?: string } }).env,
      window.location.origin
    );
    const pending = diagnostics.timeAsync("resolve-dataset-location", () =>
      resolveDatasetLocation(root, async (url) => {
        // Must match the <link rel="preload" crossorigin="anonymous"> in
        // index.html or the browser discards the preload and fetches again.
        // `anonymous` is credentials mode "same-origin" (there is no
        // crossorigin value for "omit"); for the cross-origin R2 root that
        // sends no cookies either, so it is as private as "omit".
        const response = await fetch(url, { credentials: "same-origin" });
        if (!response.ok) {
          return { status: response.status };
        }
        return { status: response.status, json: await response.json() };
      })
    );
    datasetLocationPromise = pending;
    pending.then(
      (resolved) => {
        diagnostics.info("resolved dataset location", {
          base_path: resolved.basePath,
          dataset_version: resolved.datasetVersion
        });
      },
      () => {
        datasetLocationPromise = null;
      }
    );
  }
  return datasetLocationPromise;
}

async function getBasePaths(): Promise<string[]> {
  return [(await resolveDataset()).basePath];
}

const diagnostics = createDiagnostics("web/data/runtime");
const WORKER_DIAG_SCOPE_PREFIX = "worker:runtime-data";

/**
 * Intercept the worker's diagnostic relay envelopes and forward them
 * into the main-thread store. Returns true when the message was a relay
 * (caller should bail), false otherwise. Matches the pattern used in
 * planner-client.ts.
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

interface FetchAssetError extends Error {
  artifactStatus?: number;
}

interface SerializedWorkerError {
  name?: string;
  message?: string;
  stack?: string;
}

interface WorkerLoadDatasetResponse {
  requestId?: string;
  ok?: boolean;
  dataset?: PlannerDataset;
  error?: SerializedWorkerError;
}

interface WorkerLoadGeometriesResponse {
  requestId?: string;
  /** "geometry-chunk" for a streamed per-chunk message; absent on the
   *  terminal ok/error response. */
  type?: string;
  ok?: boolean;
  geometries?: RawEdgeGeometries;
  loadedChunkFiles?: string[];
  /** Present only on "geometry-chunk" messages. */
  chunk?: EdgeGeometryChunkResult;
  error?: SerializedWorkerError;
}

interface WorkerLoadServicesResponse {
  requestId?: string;
  type?: string;
  ok?: boolean;
  services?: RawServicePatternArtifact;
  loadedChunkFiles?: string[];
  chunk?: ServicePatternChunkResult;
  error?: SerializedWorkerError;
}

interface WorkerLoadPlacesResponse {
  requestId?: string;
  /** "runtime-place-chunk" for a streamed per-chunk message; absent on the
   *  terminal ok/error response. */
  type?: string;
  ok?: boolean;
  /** Echoed back from the request so a shared worker channel can be routed
   *  to the right layer. Not consumed today (one worker per request) but kept
   *  for parity with the worker contract. */
  layerId?: string;
  /** Present only on a non-streaming terminal response. */
  places?: PlannerPlace[];
  loadedChunkFiles?: string[];
  /** Present only on "runtime-place-chunk" messages. */
  chunk?: RuntimePlaceChunkResult;
  error?: SerializedWorkerError;
}

export async function loadPlannerDataset(): Promise<PlannerDataset> {
  return diagnostics.timeAsync("load-planner-dataset", async () => {
    diagnostics.info("loading planner dataset (no geometry)");
    if (import.meta.env?.MODE === "production") {
      try {
        const [location, bytes] = await Promise.all([
          resolveDataset(),
          fetch("/planner-snapshot.json", { signal: AbortSignal.timeout(6000) }).then(response => {
            if (!response.ok) throw Error("Snapshot unavailable");
            return response.arrayBuffer();
          })
        ]);
        const data = JSON.parse(new TextDecoder().decode(bytes));
        if (data.meta.dataset_version === location.datasetVersion) {
          const dataset = decodeSnapshot(data);
          snapshotBytes.set(dataset.cities, bytes);
          return dataset;
        }
      } catch (error) {
        diagnostics.warn("Using release artifacts", { error: summarizeError(error) });
      }
    }
    try {
      return await loadProductionDataSourceFromWorker();
    } catch (error) {
      diagnostics.warn("falling back to inline production dataset loader", {
        error: summarizeError(error)
      });
      return loadProductionDataSourceInline();
    }
  });
}

let itineraryIndexPromise: Promise<ItineraryIndex | null> | null = null;

/**
 * Lazily loads the verbose per-edge side artifacts (`edge-details.json`:
 * frequency, first/last departure, operators, lines; `booking-providers.json`)
 * and indexes them. Kept off the boot path: the first call fetches, later
 * calls share the same promise. Resolves to null when neither artifact is
 * published (older datasets) or loading fails, so the leg card simply shows
 * what ships with `edges.json`.
 */
export function loadItineraryIndex(): Promise<ItineraryIndex | null> {
  itineraryIndexPromise ??= diagnostics.timeAsync("load-itinerary-index", async () => {
    try {
      // Let the first trip render and any in-flight search settle before the
      // (potentially large) edge-details JSON is fetched and parsed on the
      // main thread. Bounded wait: leg cards must still appear promptly.
      await whenIdle(1500);
      const [details, providers] = await Promise.all([
        fetchOptionalJsonWithFallback("edge-details.json", assertRuntimeEdgeDetails),
        fetchOptionalJsonWithFallback("booking-providers.json", assertRuntimeBookingProviders)
      ]);
      if (!details && !providers) {
        diagnostics.info("no itinerary side artifacts published");
        return null;
      }
      return createItineraryIndex(details?.json ?? null, providers?.json ?? null);
    } catch (error) {
      // Optional data: a bad or unreachable artifact must never break planning.
      diagnostics.warn("itinerary side artifacts unavailable", {
        error: summarizeError(error)
      });
      return null;
    }
  });
  return itineraryIndexPromise;
}

function whenIdle(timeoutMs: number): Promise<void> {
  return new Promise((resolve) => {
    const idle = (globalThis as { requestIdleCallback?: (cb: () => void, opts?: { timeout: number }) => number })
      .requestIdleCallback;
    if (typeof idle === "function") {
      idle(() => resolve(), { timeout: timeoutMs });
    } else {
      setTimeout(resolve, 0);
    }
  });
}

export interface LoadServicePatternsResult {
  services: RawServicePatternArtifact;
  loadedChunkFiles: string[];
}

export interface LoadServicePatternsOptions {
  seenChunkFiles?: ReadonlySet<string>;
  onChunk?(chunk: ServicePatternChunkResult): void | Promise<void>;
}

export async function loadServicePatterns(
  options: LoadServicePatternsOptions = {}
): Promise<LoadServicePatternsResult> {
  return diagnostics.timeAsync("load-service-patterns", async () => {
    diagnostics.info("loading service patterns", {
      already_loaded_count: options.seenChunkFiles?.size ?? 0,
      streaming: Boolean(options.onChunk)
    });
    try {
      return await loadServicePatternsFromWorker(options);
    } catch (error) {
      diagnostics.warn("falling back to inline service pattern loader", {
        error: summarizeError(error)
      });
      return loadServicePatternsInline(options);
    }
  });
}

export interface LoadRuntimePlacesResult {
  /** The accumulated, browser-projected places. Empty in streaming mode (every
   *  place was already delivered through `onChunk`); use `loadedChunkFiles` to
   *  detect the no-op (manifest-absent or all-seen) case. */
  places: PlannerPlace[];
  loadedChunkFiles: string[];
}

export interface LoadRuntimePlacesOptions {
  /** Which place layer to load. One loader serves both layers; the manifest
   *  file selects between `service-places.manifest.json` and
   *  `registry-places.manifest.json`. */
  manifestFile: string;
  /** Opaque tag echoed through the worker round-trip; useful for diagnostics. */
  layerId?: string;
  seenChunkFiles?: ReadonlySet<string>;
  onChunk?(chunk: RuntimePlaceChunkResult): void | Promise<void>;
}

export async function loadRuntimePlaces(
  options: LoadRuntimePlacesOptions
): Promise<LoadRuntimePlacesResult> {
  return diagnostics.timeAsync("load-runtime-places", async () => {
    diagnostics.info("loading runtime places", {
      manifest_file: options.manifestFile,
      layer_id: options.layerId ?? null,
      already_loaded_count: options.seenChunkFiles?.size ?? 0,
      streaming: Boolean(options.onChunk)
    });
    try {
      return await loadRuntimePlacesFromWorker(options);
    } catch (error) {
      diagnostics.warn("falling back to inline runtime place loader", {
        manifest_file: options.manifestFile,
        error: summarizeError(error)
      });
      return loadRuntimePlacesInline(options);
    }
  });
}

/**
 * Deferred edge-geometry load. Fired off after the shell has mounted so the
 * cold path can become interactive without waiting on the ~10MB-gzipped
 * geometry chunks. The result is fed to PlannerEngine.augmentGeometry to
 * upgrade the in-memory routing graph in place.
 */
export interface LoadEdgeGeometriesResult {
  /** The combined geometry artifact. NOTE: when an `onChunk` callback was
   *  supplied and the worker path served the request, this is empty — every
   *  geometry was already delivered through `onChunk` and the worker omits
   *  the combined array to avoid a second large structured clone. Streaming
   *  callers should apply per chunk and rely on `loadedChunkFiles` (not this
   *  array) to detect the no-op case. */
  geometries: RawEdgeGeometries;
  /** The chunk `file` strings the loader actually fetched. Empty when
   *  every visible chunk was already in `seenChunkFiles`. Callers merge
   *  this into their tracking set so subsequent view-change re-fetches
   *  skip the same chunks. */
  loadedChunkFiles: string[];
}

export async function loadEdgeGeometries(
  options: LoadEdgeGeometriesOptions = {}
): Promise<LoadEdgeGeometriesResult> {
  return diagnostics.timeAsync("load-edge-geometries", async () => {
    diagnostics.info("loading edge geometries", {
      viewport_filtered: Boolean(options.viewport),
      already_loaded_count: options.seenChunkFiles?.size ?? 0
    });
    try {
      return await loadEdgeGeometriesFromWorker(options);
    } catch (error) {
      diagnostics.warn("falling back to inline edge geometry loader", {
        error: summarizeError(error)
      });
      return loadEdgeGeometriesInline(options);
    }
  });
}

export interface LoadEdgeGeometriesOptions {
  /** Visible map bounding box. When set together with the new bbox-aware
   *  manifest, only chunks whose bbox intersects the viewport are
   *  fetched. Without bboxes (today's backend) the option is silently
   *  ignored — see docs/bugs/2026-05-edge-geometry-chunk-bboxes.md. */
  viewport?: EdgeGeometryBoundingBox;
  /** Files already fetched on previous calls. Lets the view-change
   *  re-fetcher avoid re-loading the same chunk on every pan. */
  seenChunkFiles?: ReadonlySet<string>;
  /** When set, invoked once per chunk as it resolves so callers can apply
   *  geometry progressively (the rail network fills in chunk-by-chunk). The
   *  loader serializes these in resolution order and awaits each before the
   *  next. Passing this also switches the worker into streaming mode, where
   *  the combined `geometries` is omitted from the result (already delivered
   *  per chunk) — so callers MUST apply via this callback, not the result. */
  onChunk?(chunk: EdgeGeometryChunkResult): void | Promise<void>;
}

async function loadProductionDataSourceInline(): Promise<PlannerDataset> {
  return diagnostics.timeAsync("load-production-inline", async () => {
    // Geometry is intentionally omitted here: the cold path emits an empty
    // geometry artifact and lets buildProductionPlannerData synthesise
    // straight-line fallback geometry per edge. The real curves arrive via
    // the geometry tile streamer once the shell is interactive.
    const { dataset, source } = await loadPlannerDatasetFromArtifacts({
      fetchJson: fetchJsonWithFallback,
      fetchOptionalJson: (fileName, assertShape) =>
        fetchOptionalJsonWithFallback(fileName, assertShape)
    });
    diagnostics.info("built production dataset inline (no geometry)", {
      dataset_version: dataset.meta?.dataset_version || null,
      source,
      city_count: dataset.cities.length,
      route_count: Object.keys(dataset.routeData).length
    });
    return dataset;
  });
}

async function loadEdgeGeometriesInline(
  options: LoadEdgeGeometriesOptions
): Promise<LoadEdgeGeometriesResult> {
  return diagnostics.timeAsync("load-edge-geometries-inline", async () => {
    const basePaths = await getBasePaths();
    const result = await fetchEdgeGeometryArtifact(
      {
        basePaths: basePaths,
        fetchJsonWithFallback,
        fetchOptionalJsonWithFallback: (fileName: string) =>
          fetchOptionalJsonWithFallback(fileName, assertEdgeGeometryManifest),
        fetchJsonFromBasePath,
        diagnostics
      },
      {
        viewport: options.viewport,
        seenChunkFiles: options.seenChunkFiles,
        onChunk: options.onChunk
      }
    );
    diagnostics.info("loaded edge geometries inline", {
      geometry_count: result.geometries.geometries.length,
      loaded_chunk_count: result.loadedChunkFiles.length
    });
    return result;
  });
}

async function loadServicePatternsInline(
  options: LoadServicePatternsOptions
): Promise<LoadServicePatternsResult> {
  return diagnostics.timeAsync("load-service-patterns-inline", async () => {
    const basePaths = await getBasePaths();
    const result = await fetchServicePatternArtifact(
      {
        basePaths: basePaths,
        fetchJsonWithFallback,
        fetchOptionalJsonWithFallback: (fileName: string) =>
          fetchOptionalJsonWithFallback(fileName, assertServicePatternManifest),
        fetchJsonFromBasePath,
        diagnostics
      },
      {
        seenChunkFiles: options.seenChunkFiles,
        onChunk: options.onChunk
      }
    );
    diagnostics.info("loaded service patterns inline", {
      pattern_count: result.services.patterns.length,
      loaded_chunk_count: result.loadedChunkFiles.length
    });
    return result;
  });
}

async function loadRuntimePlacesInline(
  options: LoadRuntimePlacesOptions
): Promise<LoadRuntimePlacesResult> {
  return diagnostics.timeAsync("load-runtime-places-inline", async () => {
    const basePaths = await getBasePaths();
    const result = await fetchRuntimePlaceArtifact(
      {
        basePaths: basePaths,
        fetchOptionalJsonWithFallback: (fileName: string) =>
          fetchOptionalJsonWithFallback(fileName, assertRuntimePlaceManifest),
        fetchJsonFromBasePath,
        diagnostics
      },
      {
        manifestFile: options.manifestFile,
        seenChunkFiles: options.seenChunkFiles,
        onChunk: options.onChunk
      }
    );
    diagnostics.info("loaded runtime places inline", {
      manifest_file: options.manifestFile,
      place_count: result.places.length,
      loaded_chunk_count: result.loadedChunkFiles.length
    });
    return result;
  });
}

async function loadProductionDataSourceFromWorker(): Promise<PlannerDataset> {
  if (typeof Worker === "undefined") {
    throw new Error("Worker API unavailable");
  }
  const basePaths = await getBasePaths();

  return diagnostics.timeAsync("load-production-from-worker", async () => {
    const worker = new Worker(new URL("../workers/runtime-data.worker.ts", import.meta.url), {
      type: "module"
    });
    // Forward worker-side diagnostics into the main store. Installed
    // before the protocol listener so events emitted before INITIALIZE
    // (none today, but cheap insurance) are still captured.
    worker.addEventListener("message", (event: MessageEvent<unknown>) => {
      tryIngestWorkerDiagnostic(event.data);
    });
    diagnostics.debug("spawned runtime data worker");

    return new Promise<PlannerDataset>((resolve, reject) => {
      const requestId = `production-${Date.now()}-${Math.random().toString(16).slice(2)}`;

      function cleanup(): void {
        diagnostics.debug("terminating runtime data worker", {
          request_id: requestId
        });
        worker.terminate();
      }

      worker.addEventListener("message", (event: MessageEvent<WorkerLoadDatasetResponse>) => {
        const message: WorkerLoadDatasetResponse = event.data || {};
        // Diagnostics envelopes share the message channel; the sibling
        // relay listener handles them. Bail before treating one as a
        // protocol response.
        if ((message as unknown as { __aetrain_diag?: unknown }).__aetrain_diag) {
          return;
        }
        if (message.requestId !== requestId) {
          return;
        }

        cleanup();
        if (message.ok && message.dataset) {
          diagnostics.info("runtime data worker loaded production dataset", {
            request_id: requestId,
            dataset_version: message.dataset.meta?.dataset_version || null,
            city_count: message.dataset.cities?.length || null,
            route_count: Object.keys(message.dataset.routeData || {}).length
          });
          resolve(message.dataset);
          return;
        }

        reject(deserializeWorkerError(message.error));
      });

      worker.addEventListener("error", (event: ErrorEvent) => {
        cleanup();
        reject(event.error || new Error(event.message || "Worker error"));
      });

      diagnostics.debug("posting runtime data worker request", {
        request_id: requestId,
        base_paths: basePaths
      });
      worker.postMessage({
        type: "load-production-dataset",
        requestId,
        basePaths: basePaths
      });
    });
  });
}

async function loadEdgeGeometriesFromWorker(
  options: LoadEdgeGeometriesOptions
): Promise<LoadEdgeGeometriesResult> {
  if (typeof Worker === "undefined") {
    throw new Error("Worker API unavailable");
  }
  const basePaths = await getBasePaths();

  return diagnostics.timeAsync("load-edge-geometries-from-worker", async () => {
    const worker = new Worker(new URL("../workers/runtime-data.worker.ts", import.meta.url), {
      type: "module"
    });
    worker.addEventListener("message", (event: MessageEvent<unknown>) => {
      tryIngestWorkerDiagnostic(event.data);
    });
    diagnostics.debug("spawned runtime data worker for geometry");

    return new Promise<LoadEdgeGeometriesResult>((resolve, reject) => {
      const requestId = `geometries-${Date.now()}-${Math.random().toString(16).slice(2)}`;
      const streaming = Boolean(options.onChunk);
      // Serial chain so per-chunk applies run one at a time in arrival order.
      // Reassigned as each geometry-chunk message lands; drained on the
      // terminal ok message before the loader resolves.
      let applyChain: Promise<void> = Promise.resolve();

      function cleanup(): void {
        diagnostics.debug("terminating runtime data worker for geometry", {
          request_id: requestId
        });
        worker.terminate();
      }

      worker.addEventListener("message", async (event: MessageEvent<WorkerLoadGeometriesResponse>) => {
        const message: WorkerLoadGeometriesResponse = event.data || {};
        if ((message as unknown as { __aetrain_diag?: unknown }).__aetrain_diag) {
          return;
        }
        if (message.requestId !== requestId) {
          return;
        }

        // Streamed per-chunk message: enqueue the apply onto the serial chain
        // and keep the worker alive — more chunks and the terminal ok are
        // still inbound. Don't cleanup() here.
        if (message.type === "geometry-chunk" && message.chunk) {
          const chunk = message.chunk;
          applyChain = applyChain.then(() => options.onChunk?.(chunk));
          return;
        }

        if (message.ok) {
          // postMessage preserves order, so once ok lands every geometry-chunk
          // has already been enqueued. Drain the chain before resolving so all
          // chunks are applied before the caller proceeds. A throwing apply
          // surfaces here and rejects the load.
          try {
            await applyChain;
          } catch (error) {
            cleanup();
            reject(error instanceof Error ? error : new Error(String(error)));
            return;
          }
          cleanup();
          diagnostics.info("runtime data worker loaded edge geometries", {
            request_id: requestId,
            geometry_count: message.geometries?.geometries.length ?? 0,
            loaded_chunk_count: message.loadedChunkFiles?.length ?? 0,
            streaming
          });
          // geometries is omitted by the worker in streaming mode (delivered
          // per chunk above); fall back to an empty artifact so the shape holds.
          resolve({
            geometries: message.geometries ?? { geometries: [] },
            loadedChunkFiles: message.loadedChunkFiles ?? []
          });
          return;
        }

        cleanup();
        reject(deserializeWorkerError(message.error));
      });

      worker.addEventListener("error", (event: ErrorEvent) => {
        cleanup();
        reject(event.error || new Error(event.message || "Worker error"));
      });

      diagnostics.debug("posting runtime data worker geometry request", {
        request_id: requestId,
        base_paths: basePaths
      });
      worker.postMessage({
        type: "load-edge-geometries",
        requestId,
        basePaths: basePaths,
        viewport: options.viewport,
        seenChunkFiles: options.seenChunkFiles
          ? Array.from(options.seenChunkFiles)
          : undefined,
        stream: streaming
      });
    });
  });
}

async function loadServicePatternsFromWorker(
  options: LoadServicePatternsOptions
): Promise<LoadServicePatternsResult> {
  if (typeof Worker === "undefined") {
    throw new Error("Worker API unavailable");
  }
  const basePaths = await getBasePaths();

  return diagnostics.timeAsync("load-service-patterns-from-worker", async () => {
    const worker = new Worker(new URL("../workers/runtime-data.worker.ts", import.meta.url), {
      type: "module"
    });
    worker.addEventListener("message", (event: MessageEvent<unknown>) => {
      tryIngestWorkerDiagnostic(event.data);
    });
    diagnostics.debug("spawned runtime data worker for services");

    return new Promise<LoadServicePatternsResult>((resolve, reject) => {
      const requestId = `services-${Date.now()}-${Math.random().toString(16).slice(2)}`;
      const streaming = Boolean(options.onChunk);
      let applyChain: Promise<void> = Promise.resolve();

      function cleanup(): void {
        diagnostics.debug("terminating runtime data worker for services", {
          request_id: requestId
        });
        worker.terminate();
      }

      worker.addEventListener("message", async (event: MessageEvent<WorkerLoadServicesResponse>) => {
        const message: WorkerLoadServicesResponse = event.data || {};
        if ((message as unknown as { __aetrain_diag?: unknown }).__aetrain_diag) {
          return;
        }
        if (message.requestId !== requestId) {
          return;
        }

        if (message.type === "service-pattern-chunk" && message.chunk) {
          const chunk = message.chunk;
          applyChain = applyChain.then(() => options.onChunk?.(chunk));
          return;
        }

        if (message.ok) {
          try {
            await applyChain;
          } catch (error) {
            cleanup();
            reject(error instanceof Error ? error : new Error(String(error)));
            return;
          }
          cleanup();
          diagnostics.info("runtime data worker loaded service patterns", {
            request_id: requestId,
            pattern_count: message.services?.patterns.length ?? 0,
            loaded_chunk_count: message.loadedChunkFiles?.length ?? 0,
            streaming
          });
          resolve({
            services: message.services ?? { schema_version: 0, patterns: [] },
            loadedChunkFiles: message.loadedChunkFiles ?? []
          });
          return;
        }

        cleanup();
        reject(deserializeWorkerError(message.error));
      });

      worker.addEventListener("error", (event: ErrorEvent) => {
        cleanup();
        reject(event.error || new Error(event.message || "Worker error"));
      });

      diagnostics.debug("posting runtime data worker service request", {
        request_id: requestId,
        base_paths: basePaths
      });
      worker.postMessage({
        type: "load-service-patterns",
        requestId,
        basePaths: basePaths,
        seenChunkFiles: options.seenChunkFiles
          ? Array.from(options.seenChunkFiles)
          : undefined,
        stream: streaming
      });
    });
  });
}

async function loadRuntimePlacesFromWorker(
  options: LoadRuntimePlacesOptions
): Promise<LoadRuntimePlacesResult> {
  if (typeof Worker === "undefined") {
    throw new Error("Worker API unavailable");
  }
  const basePaths = await getBasePaths();

  return diagnostics.timeAsync("load-runtime-places-from-worker", async () => {
    const worker = new Worker(new URL("../workers/runtime-data.worker.ts", import.meta.url), {
      type: "module"
    });
    worker.addEventListener("message", (event: MessageEvent<unknown>) => {
      tryIngestWorkerDiagnostic(event.data);
    });
    diagnostics.debug("spawned runtime data worker for places", {
      manifest_file: options.manifestFile
    });

    return new Promise<LoadRuntimePlacesResult>((resolve, reject) => {
      const requestId = `places-${Date.now()}-${Math.random().toString(16).slice(2)}`;
      const streaming = Boolean(options.onChunk);
      let applyChain: Promise<void> = Promise.resolve();

      function cleanup(): void {
        diagnostics.debug("terminating runtime data worker for places", {
          request_id: requestId
        });
        worker.terminate();
      }

      worker.addEventListener("message", async (event: MessageEvent<WorkerLoadPlacesResponse>) => {
        const message: WorkerLoadPlacesResponse = event.data || {};
        if ((message as unknown as { __aetrain_diag?: unknown }).__aetrain_diag) {
          return;
        }
        if (message.requestId !== requestId) {
          return;
        }

        if (message.type === "runtime-place-chunk" && message.chunk) {
          const chunk = message.chunk;
          applyChain = applyChain.then(() => options.onChunk?.(chunk));
          return;
        }

        if (message.ok) {
          try {
            await applyChain;
          } catch (error) {
            cleanup();
            reject(error instanceof Error ? error : new Error(String(error)));
            return;
          }
          cleanup();
          diagnostics.info("runtime data worker loaded runtime places", {
            request_id: requestId,
            manifest_file: options.manifestFile,
            place_count: message.places?.length ?? 0,
            loaded_chunk_count: message.loadedChunkFiles?.length ?? 0,
            streaming
          });
          resolve({
            places: message.places ?? [],
            loadedChunkFiles: message.loadedChunkFiles ?? []
          });
          return;
        }

        cleanup();
        reject(deserializeWorkerError(message.error));
      });

      worker.addEventListener("error", (event: ErrorEvent) => {
        cleanup();
        reject(event.error || new Error(event.message || "Worker error"));
      });

      diagnostics.debug("posting runtime data worker place request", {
        request_id: requestId,
        manifest_file: options.manifestFile,
        base_paths: basePaths
      });
      worker.postMessage({
        type: "load-runtime-places",
        requestId,
        basePaths: basePaths,
        manifestFile: options.manifestFile,
        layerId: options.layerId,
        seenChunkFiles: options.seenChunkFiles
          ? Array.from(options.seenChunkFiles)
          : undefined,
        stream: streaming
      });
    });
  });
}

async function fetchJsonWithFallback(fileName: string): Promise<unknown> {
  const result = await fetchJsonAssetWithFallback(fileName);
  return result.json;
}

async function fetchOptionalJsonWithFallback<T>(
  fileName: string,
  assertShape: (json: unknown, context: string) => asserts json is T
): Promise<{ basePath: string; json: T } | null> {
  let lastError: unknown = null;
  let sawNonNotFoundError = false;
  const basePaths = await getBasePaths();
  for (const basePath of basePaths) {
    try {
      const json = await fetchJsonFromBasePath(basePath, fileName);
      assertShape(json, `${basePath}${fileName}`);
      return { basePath, json };
    } catch (error) {
      const status = (error as FetchAssetError | null)?.artifactStatus;
      if (status !== 404) {
        sawNonNotFoundError = true;
        lastError = error;
      }
    }
  }

  if (sawNonNotFoundError) {
    throw lastError;
  }
  return null;
}

async function fetchJsonAssetWithFallback(
  fileName: string
): Promise<{ basePath: string; json: unknown }> {
  let lastError: unknown = null;
  const basePaths = await getBasePaths();
  for (const basePath of basePaths) {
    try {
      const json = await fetchJsonFromBasePath(basePath, fileName);
      return { basePath, json };
    } catch (error) {
      diagnostics.warn("runtime artifact fetch failed", {
        file_name: fileName,
        base_path: basePath,
        error: summarizeError(error)
      });
      lastError = error;
    }
  }

  throw lastError || new Error(`Failed to load ${fileName}`);
}

async function fetchJsonFromBasePath(
  basePath: string,
  fileName: string
): Promise<unknown> {
  diagnostics.debug("fetching runtime artifact", {
    file_name: fileName,
    base_path: basePath
  });
  // See worker counterpart: no cache: "no-store" so the document-level
  // preload hints can satisfy these requests without a second round-trip.
  // credentials: "omit": data artifacts live on a cross-origin bucket and
  // never need cookies. index.html preloads only datasets/current.json
  // (versioned artifact paths are not known until the pointer resolves).
  const response = await fetch(new URL(fileName, basePath), { credentials: "omit" });
  if (!response.ok) {
    const error: FetchAssetError = new Error(`HTTP ${response.status}`);
    error.artifactStatus = response.status;
    throw error;
  }
  // SPA-fallback hosts answer a missing artifact with 200 + index.html; that is
  // "not found", not a corrupt artifact (matters for optional artifacts).
  if ((response.headers.get("content-type") ?? "").toLowerCase().includes("text/html")) {
    const error: FetchAssetError = new Error("HTTP 404 (HTML fallback)");
    error.artifactStatus = 404;
    throw error;
  }
  const json = await response.json();
  diagnostics.debug("fetched runtime artifact", {
    file_name: fileName,
    base_path: basePath
  });
  return json;
}

/**
 * Load the edge-geometry tile manifest (spatial chunks with bbox + LODs).
 * Legacy size-chunked manifests are adapted to a single-LOD tile manifest.
 * Returns an empty manifest when the dataset has no geometry artifact.
 */
export async function loadGeometryTileManifest(): Promise<TileManifest> {
  return diagnostics.timeAsync("load-geometry-tile-manifest", async () => {
    const result = await fetchOptionalJsonWithFallback(
      "edge-geometries.manifest.json",
      assertEdgeGeometryManifest
    );
    if (!result) {
      return { version: 2, lods: [], chunks: [] };
    }
    const manifest: unknown = result.json;
    const tileManifest = isTileManifest(manifest) ? manifest : legacyManifestToTiles(result.json);
    diagnostics.info("loaded geometry tile manifest", {
      base_path: result.basePath,
      version: tileManifest.version,
      tile_count: tileManifest.chunks.length,
      lod_count: tileManifest.lods.length
    });
    if (import.meta.env?.MODE === "production") {
      const extra = await regionalTiles().catch(() => []);
      return { ...tileManifest, chunks: [...tileManifest.chunks, ...extra] };
    }
    return tileManifest;
  });
}

/**
 * Fetch one geometry tile (or legacy chunk) from the dataset directory.
 * Cancellable: aborting `signal` rejects with an AbortError and drops the body.
 */
export async function fetchGeometryTile(file: string, signal: AbortSignal): Promise<unknown> {
  const [basePath] = await getBasePaths();
  if (!basePath) {
    throw new Error("no dataset base path");
  }
  const response = await fetch(new URL(file, basePath), { credentials: "omit", signal });
  if (!response.ok) {
    const error: FetchAssetError = new Error(`HTTP ${response.status}`);
    error.artifactStatus = response.status;
    throw error;
  }
  return response.json();
}

function deserializeWorkerError(
  error: SerializedWorkerError | undefined
): Error {
  if (!error) {
    return new Error("Unknown worker error");
  }

  const restored = new Error(error.message || "Unknown worker error");
  restored.name = error.name || "Error";
  if (error.stack) {
    restored.stack = error.stack;
  }
  return restored;
}

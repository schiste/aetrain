import { productionData, dataBaseUrl } from "../config/env.ts";
import { parseSnapshot, decodeSnapshot, snapshotBytes } from "./planner-snapshot.ts";
import { regionalTiles } from "./regional.ts";
import {
  createDiagnostics,
  relayDiagnostic,
  summarizeError
} from "../app-shell/diagnostics.ts";
import type { PlannerDataset } from "../types/planner-dataset.ts";
import {
  assertEdgeGeometryManifest,
  assertRuntimePlaceManifest
} from "./artifact-guards.ts";
import { loadPlannerDatasetFromArtifacts } from "./boot-loader.ts";
import {
  assertPlannerDataset,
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
      { VITE_DATA_BASE_URL: dataBaseUrl },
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

function tryIngestWorkerDiagnostic(message: unknown): boolean {
  return relayDiagnostic(message, WORKER_DIAG_SCOPE_PREFIX);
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
  dataset?: unknown;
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
    if (productionData) {
      try {
        const [location, bytes] = await Promise.all([
          resolveDataset(),
          fetch("/planner-snapshot.json", { signal: AbortSignal.timeout(6000) }).then(response => {
            if (!response.ok) throw Error("Snapshot unavailable");
            return response.arrayBuffer();
          })
        ]);
        const data = parseSnapshot(bytes);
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

// Retrying a failed consumer inline would reapply a partially committed chunk.
class PlaceApplyError extends Error {}

interface LoadRuntimePlacesResult {
  /** The accumulated, browser-projected places. Empty in streaming mode (every
   *  place was already delivered through `onChunk`); use `loadedChunkFiles` to
   *  detect the no-op (manifest-absent or all-seen) case. */
  places: PlannerPlace[];
  loadedChunkFiles: string[];
}

interface LoadRuntimePlacesOptions {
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
      if (error instanceof PlaceApplyError) throw error;
      diagnostics.warn("falling back to inline runtime place loader", {
        manifest_file: options.manifestFile,
        error: summarizeError(error)
      });
      return loadRuntimePlacesInline(options);
    }
  });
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

      worker.addEventListener("message", (event: MessageEvent<WorkerLoadDatasetResponse | null>) => {
        const message = event.data;
        // Diagnostics envelopes share the message channel; the sibling
        // relay listener handles them. Bail before treating one as a
        // protocol response.
        if (!message || typeof message !== "object") {
          cleanup();
          reject(new Error("Malformed runtime dataset reply"));
          return;
        }
        if ("__aetrain_diag" in message || message.requestId !== requestId) return;

        cleanup();
        if (message.ok !== true) {
          reject(message.ok === false ? deserializeWorkerError(message.error) : new Error("Invalid dataset response"));
          return;
        }
        try {
          const dataset = assertPlannerDataset(message.dataset, "runtime worker dataset");
          diagnostics.info("runtime data worker loaded production dataset", {
            request_id: requestId,
            dataset_version: dataset.meta?.dataset_version || null,
            city_count: dataset.cities.length,
            route_count: Object.keys(dataset.routeData).length
          });
          resolve(dataset);
        } catch (error) {
          reject(error);
        }
      });

      worker.addEventListener("messageerror", () => {
        cleanup();
        reject(new Error("Could not decode runtime dataset"));
      });

      worker.addEventListener("error", (event: ErrorEvent) => {
        cleanup();
        reject(event.error || new Error(event.message || "Worker error"));
      });

      diagnostics.debug("posting runtime data worker request", {
        request_id: requestId,
        base_paths: basePaths
      });
      try {
        worker.postMessage({ type: "load-production-dataset", requestId, basePaths });
      } catch (error) {
        cleanup();
        reject(error);
      }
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
      let state: "listening" | "draining" | "failed" = "listening";

      // Stop accepting messages immediately, but never start inline recovery
      // while a previous callback can still be mutating the map.
      function drain(finish: () => void): void {
        if (state !== "listening") return;
        state = "draining";
        worker.terminate();
        applyChain.then(() => {
          if (state !== "failed") finish();
        }).catch(reject);
      }

      function fail(error: unknown): void {
        drain(() => reject(error));
      }

      worker.addEventListener("message", (event: MessageEvent<WorkerLoadPlacesResponse | null>) => {
        const message = event.data;
        if (state !== "listening") return;
        if (!message || typeof message !== "object") return fail(new Error("Malformed place reply"));
        if ("__aetrain_diag" in message || message.requestId !== requestId) return;

        if (message.type === "runtime-place-chunk") {
          const chunk = message.chunk;
          if (!streaming || !chunk || !Array.isArray(chunk.places) || typeof chunk.chunkFile !== "string") {
            return fail(new Error("Invalid runtime place chunk"));
          }
          // Observe each rejection now, even if the worker never sends a terminal response.
          applyChain = applyChain.then(() => {
            if (state !== "failed") return options.onChunk?.(chunk);
          }).catch((cause: unknown) => {
            if (state === "listening") worker.terminate();
            state = "failed";
            reject(new PlaceApplyError(`Failed to apply place chunk ${chunk.chunkFile} (${requestId})`, { cause }));
          });
          return;
        }

        if (message.ok === false) return fail(deserializeWorkerError(message.error));
        const { places = [], loadedChunkFiles } = message;
        if (message.ok !== true || !Array.isArray(loadedChunkFiles) ||
            !loadedChunkFiles.every(file => typeof file === "string") ||
            (!streaming && !Array.isArray(message.places)) || !Array.isArray(places)) {
          return fail(new Error("Invalid runtime place response"));
        }
        drain(() => {
          diagnostics.info("runtime data worker loaded runtime places", {
            request_id: requestId,
            manifest_file: options.manifestFile,
            place_count: places.length,
            loaded_chunk_count: loadedChunkFiles.length,
            streaming
          });
          resolve({ places, loadedChunkFiles });
        });
      });

      worker.addEventListener("error", (event: ErrorEvent) => {
        fail(event.error || new Error(event.message || "Worker error"));
      });
      worker.addEventListener("messageerror", () => fail(new Error("Could not decode runtime places")));

      diagnostics.debug("posting runtime data worker place request", {
        request_id: requestId,
        manifest_file: options.manifestFile,
        base_paths: basePaths
      });
      try {
        worker.postMessage({
          type: "load-runtime-places",
          requestId,
          basePaths,
          manifestFile: options.manifestFile,
          layerId: options.layerId,
          seenChunkFiles: options.seenChunkFiles ? Array.from(options.seenChunkFiles) : undefined,
          stream: streaming
        });
      } catch (error) {
        fail(error);
      }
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
    if (productionData) {
      const extra = await regionalTiles().catch((error: unknown) => {
        diagnostics.warn("Regional tracks unavailable", { error: summarizeError(error) });
        return [];
      });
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

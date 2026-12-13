// Viewport-driven geometry streaming.
//
// Owns the lifecycle of spatial geometry tiles: which tiles to fetch for the
// current view (+ margin) and for the trip, in what order (trip first, then by
// distance from the view center), at which LOD (by zoom), cancelling fetches
// that a fast pan made irrelevant, and evicting least-recently-used tiles once
// a byte budget is exceeded. Tiles that are not loaded keep the straight-line
// stub the production adapter synthesised (flagged `isStubGeometry`, which the
// map hides), so the network fills in progressively.
//
// The streamer is transport- and planner-agnostic: everything it touches is
// injected, so it is unit-tested without a browser.

import type { RawEdgeGeometry } from "../types/planner-dataset.ts";
import {
  decodeTilePayload,
  planTileLoads,
  TileLru,
  type BoundingBox,
  type TileLoadRequest,
  type TileManifest
} from "./geometry-tiles.ts";

export interface GeometryStreamerView {
  pinnedOnly?: boolean;
  viewport: BoundingBox;
  zoom: number;
  center: { lat: number; lon: number };
}

export interface GeometryStreamerDeps {
  /** Resolves the tile manifest (once). */
  loadManifest(): Promise<TileManifest>;
  /** Fetch + parse one tile file. Must reject (AbortError) when `signal` aborts. */
  fetchTile(file: string, signal: AbortSignal): Promise<unknown>;
  /** Merge decoded geometries into the planner and redraw. */
  apply(geometries: RawEdgeGeometry[]): Promise<void>;
  /** Revert evicted geometries to stubs. Optional: without it eviction is skipped. */
  release?(pairs: Array<[string, string]>): Promise<void>;
  getView(): GeometryStreamerView;
  /** Regions (trip segments) whose tiles must be resident. */
  getPinned(): BoundingBox[];
  /** Called after a batch of tiles has been applied. */
  onApplied?(info: { tiles: number; residentTiles: number }): void | Promise<void>;
  /** Progress for the current burst of work: tiles done / total outstanding. */
  onProgress?(done: number, total: number): void;
  onError?(error: unknown, file: string): void;
  /** Resident-geometry budget in polyline points (decoded cost ~100+ B/point). */
  maxPoints?: number;
  concurrency?: number;
  marginFraction?: number;
  /** Coalesce window for apply (ms). Tiles arriving within it share one apply. */
  coalesceMs?: number;
}

export interface GeometryStreamer {
  /** Re-evaluate the view: plan, cancel stale fetches, start new ones. */
  update(): void;
  /** Resolves when no fetch or apply is outstanding (tests / boot gating). */
  idle(): Promise<void>;
  stats(): GeometryStreamerStats;
  dispose(): void;
}

export interface GeometryStreamerStats {
  residentTiles: number;
  /** Resident geometry cost in points. */
  residentBytes: number;
  inFlight: number;
  queued: number;
  fetched: number;
  cancelled: number;
  evicted: number;
}

/** ~100 MB of decoded geometry on desktop; see lowMemoryTileBudget for mobile. */
export const DEFAULT_TILE_CACHE_POINTS = 800_000;
export const LOW_MEMORY_TILE_CACHE_POINTS = 300_000;

/** Pick a point budget from the device class (navigator.deviceMemory when known). */
export function tileBudgetForDevice(deviceMemoryGb: number | undefined): number {
  return deviceMemoryGb !== undefined && deviceMemoryGb <= 4
    ? LOW_MEMORY_TILE_CACHE_POINTS
    : DEFAULT_TILE_CACHE_POINTS;
}

/** Cost of a resident tile in points; falls back to bytes / 7 for older manifests. */
export function tileCost(lod: { bytes: number; point_count?: number }): number {
  return lod.point_count ?? Math.ceil(lod.bytes / 7);
}
export const DEFAULT_TILE_CONCURRENCY = 4;

interface InFlight {
  request: TileLoadRequest;
  controller: AbortController;
}

export function createGeometryStreamer(deps: GeometryStreamerDeps): GeometryStreamer {
  const lru = new TileLru(deps.maxPoints ?? DEFAULT_TILE_CACHE_POINTS);
  const concurrency = deps.concurrency ?? DEFAULT_TILE_CONCURRENCY;
  const coalesceMs = deps.coalesceMs ?? 120;
  const inFlight = new Map<string, InFlight>();
  let queue: TileLoadRequest[] = [];
  let manifest: TileManifest | null = null;
  let manifestPromise: Promise<TileManifest> | null = null;
  let wanted = new Set<string>();
  let disposed = false;
  let applyChain: Promise<void> = Promise.resolve();
  let pending: Array<{ request: TileLoadRequest; geometries: RawEdgeGeometry[] }> = [];
  let flushTimer: ReturnType<typeof setTimeout> | null = null;
  const counters = { fetched: 0, cancelled: 0, evicted: 0, done: 0, total: 0 };
  const idleWaiters: Array<() => void> = [];

  function isBusy(): boolean {
    const loadingManifest = manifest === null && manifestPromise !== null;
    return loadingManifest || inFlight.size > 0 || queue.length > 0 || pending.length > 0 || flushTimer !== null;
  }

  function notifyIdle(): void {
    if (isBusy()) {
      return;
    }
    counters.done = 0;
    counters.total = 0;
    for (const resolve of idleWaiters.splice(0)) {
      resolve();
    }
  }

  function plan(): void {
    if (!manifest || disposed) {
      return;
    }
    const view = deps.getView();
    // A tile being fetched at level L counts as "on its way" so the same view
    // does not enqueue it twice; a finer-than-needed resident tile is kept.
    const loaded = lru.levels();
    for (const [file, flight] of inFlight) {
      const level = flight.request.lod.level;
      const known = loaded.get(file);
      if (known === undefined || level < known) {
        loaded.set(file, level);
      }
    }
    const result = planTileLoads({
      chunks: manifest.chunks,
      lods: manifest.lods,
      pinnedOnly: view.pinnedOnly,
      viewport: view.viewport,
      zoom: view.zoom,
      center: view.center,
      loaded,
      pinned: deps.getPinned(),
      marginFraction: deps.marginFraction
    });
    wanted = result.wanted;
    for (const file of result.wanted) {
      lru.touch(file);
    }

    // Cancel fetches that scrolled out of the wanted set (fast pans).
    for (const [file, flight] of inFlight) {
      if (!result.wanted.has(file)) {
        flight.controller.abort();
        inFlight.delete(file);
        counters.cancelled += 1;
        counters.total = Math.max(counters.done, counters.total - 1);
      }
    }
    queue = result.requests.filter((request) => !inFlight.has(request.chunk.file));
    counters.total = Math.max(counters.total, counters.done + inFlight.size + queue.length);
    pump();
    notifyIdle();
  }

  function pump(): void {
    while (!disposed && inFlight.size < concurrency && queue.length > 0) {
      const request = queue.shift()!;
      start(request);
    }
  }

  function start(request: TileLoadRequest): void {
    const controller = new AbortController();
    const file = request.chunk.file;
    inFlight.set(file, { request, controller });
    deps.fetchTile(request.lod.file, controller.signal).then(
      (payload) => {
        if (inFlight.get(file)?.controller !== controller) {
          return; // cancelled or superseded
        }
        inFlight.delete(file);
        counters.fetched += 1;
        counters.done += 1;
        try {
          const geometries = decodeTilePayload(payload);
          for (const geometry of geometries) {
            geometry.lod = request.lod.level;
          }
          if (wanted.has(file)) {
            pending.push({ request, geometries });
            scheduleFlush();
          }
        } catch (error) {
          deps.onError?.(error, request.lod.file);
        }
        deps.onProgress?.(counters.done, counters.total);
        pump();
        notifyIdle();
      },
      (error: unknown) => {
        if (inFlight.get(file)?.controller !== controller) {
          return;
        }
        inFlight.delete(file);
        counters.done += 1;
        if (!(error instanceof DOMException && error.name === "AbortError")) {
          deps.onError?.(error, request.lod.file);
        }
        pump();
        notifyIdle();
      }
    );
  }

  function scheduleFlush(): void {
    if (flushTimer !== null) {
      return;
    }
    flushTimer = setTimeout(() => {
      flushTimer = null;
      applyChain = applyChain.then(flush);
    }, coalesceMs);
  }

  async function flush(): Promise<void> {
    const batch = pending;
    pending = [];
    if (batch.length === 0 || disposed) {
      notifyIdle();
      return;
    }
    try {
      const merged: RawEdgeGeometry[] = [];
      for (const item of batch) {
        for (const geometry of item.geometries) {
          merged.push(geometry);
        }
      }
      await deps.apply(merged);
      for (const item of batch) {
        lru.set({
          chunkFile: item.request.chunk.file,
          level: item.request.lod.level,
          bytes: tileCost(item.request.lod),
          pairs: item.geometries.map((g): [string, string] => [g.from_city_id, g.to_city_id])
        });
      }
      const evicted = deps.release ? lru.evict(wanted) : [];
      if (evicted.length > 0 && deps.release) {
        counters.evicted += evicted.length;
        await deps.release(evicted.flatMap((entry) => entry.pairs));
      }
      await deps.onApplied?.({ tiles: batch.length, residentTiles: lru.size });
    } catch (error) {
      deps.onError?.(error, "apply");
    } finally {
      notifyIdle();
    }
  }

  function ensureManifest(): Promise<TileManifest> {
    if (manifest) {
      return Promise.resolve(manifest);
    }
    if (!manifestPromise) {
      manifestPromise = deps.loadManifest().then(
        (loaded) => {
          manifest = loaded;
          return loaded;
        },
        (error: unknown) => {
          manifestPromise = null;
          throw error;
        }
      );
    }
    return manifestPromise;
  }

  return {
    update(): void {
      if (disposed) {
        return;
      }
      if (manifest) {
        plan();
        return;
      }
      void ensureManifest().then(
        () => plan(),
        (error: unknown) => {
          deps.onError?.(error, "manifest");
          notifyIdle();
        }
      );
    },
    idle(): Promise<void> {
      if (!isBusy()) {
        return applyChain;
      }
      return new Promise<void>((resolve) => idleWaiters.push(resolve)).then(() => applyChain);
    },
    stats(): GeometryStreamerStats {
      return {
        residentTiles: lru.size,
        residentBytes: lru.totalBytes,
        inFlight: inFlight.size,
        queued: queue.length,
        fetched: counters.fetched,
        cancelled: counters.cancelled,
        evicted: counters.evicted
      };
    },
    dispose(): void {
      disposed = true;
      for (const flight of inFlight.values()) {
        flight.controller.abort();
      }
      inFlight.clear();
      queue = [];
      pending = [];
      if (flushTimer !== null) {
        clearTimeout(flushTimer);
        flushTimer = null;
      }
      for (const resolve of idleWaiters.splice(0)) {
        resolve();
      }
    }
  };
}

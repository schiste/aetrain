// Wires the viewport geometry streamer (data/geometry-streamer.ts) to the live
// shell: map view -> which tiles, trip -> pinned tiles, planner + map surface
// <- decoded geometry. Kept out of src/ui so the data layer owns the logic and
// the shell only calls `startGeometryStreaming`.

import { productionData } from "../config/env.ts";
import { createDiagnostics, summarizeError } from "../app-shell/diagnostics.ts";
import {
  createGeometryStreamer,
  tileBudgetForDevice,
  type GeometryStreamer
} from "../data/geometry-streamer.ts";
import { expandBBox, type BoundingBox } from "../data/geometry-tiles.ts";
import { DETAIL_ZOOM } from "./surface-constants.ts";
import type { RailOverview, WorldBoundingBox } from "./surface-types.ts";
import { resolveDataset, fetchGeometryTile, loadGeometryTileManifest } from "../data/runtime-data.ts";
import type { PlannerState } from "../state/planner-store.ts";
import type { PlannerCity, RawEdgeGeometry } from "../types/planner-dataset.ts";
import type { MapView } from "./camera-model.ts";

const diagnostics = createDiagnostics("web/map/geometry-streaming");

/** Padding (degrees) around a trip hop so rail that bows away from the chord is covered. */
const TRIP_HOP_PAD_DEG = 0.1;

/**
 * Regions whose tiles must always be resident: one box per hop of every derived
 * trip segment (consecutive cities of the segment path), padded.
 */
export function computePinnedBoxes(
  state: Pick<PlannerState, "segments" | "trip">,
  cityMap: Record<string, Pick<PlannerCity, "lat" | "lon">>
): BoundingBox[] {
  const boxes: BoundingBox[] = [];
  const hop = (fromId: string, toId: string): void => {
    const from = cityMap[fromId];
    const to = cityMap[toId];
    if (!from || !to) {
      return;
    }
    boxes.push(
      expandBBox(
        {
          west: Math.min(from.lon, to.lon),
          east: Math.max(from.lon, to.lon),
          south: Math.min(from.lat, to.lat),
          north: Math.max(from.lat, to.lat)
        },
        0
      )
    );
    const box = boxes[boxes.length - 1]!;
    box.west -= TRIP_HOP_PAD_DEG;
    box.east += TRIP_HOP_PAD_DEG;
    box.south -= TRIP_HOP_PAD_DEG;
    box.north += TRIP_HOP_PAD_DEG;
  };
  let sawPath = false;
  for (const segment of state.segments) {
    if (!segment) {
      continue;
    }
    for (let index = 1; index < segment.path.length; index += 1) {
      hop(segment.path[index - 1]!, segment.path[index]!);
      sawPath = true;
    }
  }
  if (!sawPath) {
    // Segments not derived yet: pin the straight hops between trip stops.
    for (let index = 1; index < state.trip.length; index += 1) {
      hop(state.trip[index - 1]!, state.trip[index]!);
    }
  }
  return boxes;
}

export interface GeometryStreamingArgs {
  planner: {
    metadata: { cityMap: Record<string, PlannerCity> };
  };
  plannerStore: {
    getState(): PlannerState;
    subscribe(listener: () => void): () => void;
  };
  mapSurface: {
    setOverview(layer: RailOverview): void;
    refreshGeometry(shapes: RawEdgeGeometry[], released?: Array<[string, string]>): void;
    getViewState(): MapView;
    getViewportBounds(): BoundingBox;
    subscribeViewChange(listener: () => void): () => void;
  };
  /** Shell loading overlay hooks (kept injectable so this stays out of src/ui). */
  loading: {
    begin(label: string): () => void;
    updateLabel(label: string): void;
  };
}

/**
 * Start streaming geometry tiles for the current view and trip. Returns a stop
 * function that detaches every subscription and cancels in-flight fetches.
 */
export function startGeometryStreaming(args: GeometryStreamingArgs): () => void {
  const { planner, plannerStore, mapSurface, loading } = args;
  const deviceMemory = (navigator as { deviceMemory?: number }).deviceMemory;

  let overview = false;
  const controller = new AbortController();
  async function loadOverview() {
    if (productionData) {
      try {
        const { datasetVersion } = await resolveDataset();
        const response = await fetch("/rail-overview.json", {
          signal: AbortSignal.any([controller.signal, AbortSignal.timeout(6000)])
        });
        if (!response.ok) throw new Error("Missing rail overview");
        const data = await response.json();
        if (!controller.signal.aborted && data.version === datasetVersion && Array.isArray(data.tiles) && data.tiles.length && data.scale > 0) {
          const tiles = data.tiles.map((tile: WorldBoundingBox & { path: string }) => ({
            ...tile, path: new Path2D(tile.path)
          }));
          mapSurface.setOverview({ tiles, scale: data.scale });
          overview = true;
        }
      } catch (error) {
        diagnostics.warn("Falling back to geometry tiles", { error: summarizeError(error) });
      }
    }
  }
  const streamer: GeometryStreamer = createGeometryStreamer({
    async loadManifest() {
      const [manifest] = await Promise.all([loadGeometryTileManifest(), loadOverview()]);
      return manifest;
    },
    fetchTile: fetchGeometryTile,
    // Tiles only change the canvas. Routing uses city IDs and minutes.
    apply: async geometries => mapSurface.refreshGeometry(geometries),
    release: async pairs => mapSurface.refreshGeometry([], pairs),
    getView: () => {
      const view = mapSurface.getViewState();
      return {
        pinnedOnly: overview && view.zoom < DETAIL_ZOOM,
        viewport: mapSurface.getViewportBounds(),
        zoom: view.zoom,
        center: { lat: view.lat, lon: view.lon }
      };
    },
    getPinned: () => computePinnedBoxes(plannerStore.getState(), planner.metadata.cityMap),
    maxPoints: tileBudgetForDevice(deviceMemory),
    // The canvas reads each hop from the live edge index. Tile arrivals
    // change no journey times or paths and must not restart route planning.
    onApplied: ({ tiles, residentTiles }) => {
      diagnostics.info("geometry tiles applied", {
        tiles,
        resident_tiles: residentTiles,
        ...streamer.stats()
      });
    },
    onProgress: (done, total) => {
      if (endInitialLoading) {
        loading.updateLabel(`Loading rail geometry… ${Math.min(done, total)} of ${total}`);
      }
    },
    onError: (error, file) => {
      diagnostics.warn("geometry tile load failed", { file, error: summarizeError(error) });
    }
  });

  // The overlay is only shown for the first burst (boot viewport + trip). Later
  // pan-driven loads are silent; tiles fade in as they land.
  let endInitialLoading: (() => void) | null = loading.begin("Loading rail geometry…");
  const finishInitialLoading = (): void => {
    endInitialLoading?.();
    endInitialLoading = null;
  };

  const stopView = mapSurface.subscribeViewChange(() => streamer.update());
  let pinnedSegments = plannerStore.getState().segments;
  const stopStore = plannerStore.subscribe(() => {
    const { segments } = plannerStore.getState();
    if (pinnedSegments === segments) return;
    pinnedSegments = segments;
    streamer.update();
  });
  streamer.update();
  // "geometry augmented" marks the boot burst (viewport + trip tiles) settling.
  // e2e and visual-regression specs wait on this event before asserting on or
  // snapshotting rendered geometry, so the message text is a test contract.
  const onBootBurstSettled = (): void => {
    finishInitialLoading();
    diagnostics.info("geometry augmented", { triggered_by: "boot", ...streamer.stats() });
  };
  void streamer.idle().then(onBootBurstSettled, onBootBurstSettled);

  return () => {
    controller.abort();
    stopView();
    stopStore();
    streamer.dispose();
    finishInitialLoading();
  };
}

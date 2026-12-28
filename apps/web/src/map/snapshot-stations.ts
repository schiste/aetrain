import type { PlannerCity } from "../types/planner-dataset.ts";
import type { CanvasMapSurface } from "./surface-types.ts";
import { STATION_LAYER_MIN_ZOOM } from "./surface-constants.ts";
import { diagnostics } from "./surface-diagnostics.ts";
import { loadSnapshotStations } from "../data/map-loader.ts";

// Station markers are invisible at the continental and regional scales.
export function streamSnapshotStations(map: CanvasMapSurface, cities: PlannerCity[], version: string) {
  const controller = new AbortController();
  let pending = false;
  async function update() {
    if (pending || map.getViewState().zoom <= STATION_LAYER_MIN_ZOOM) return;
    pending = true;
    try {
      const stations = await loadSnapshotStations(version, cities, controller.signal);
      if (controller.signal.aborted) return;
      map.setStations(stations);
      unsubscribe();
    } catch {
      pending = false;
      if (!controller.signal.aborted) diagnostics.warn("Station layer unavailable");
    }
  }
  const unsubscribe = map.subscribeViewChange(() => void update());
  void update();
  return () => { controller.abort(); unsubscribe(); };
}

import type { PlannerCity } from "../types/planner-dataset.ts";
import type { CanvasMapSurface } from "./surface-types.ts";
import { STATION_LAYER_MIN_ZOOM } from "./surface-constants.ts";
import { diagnostics } from "./surface-diagnostics.ts";
import { snapshotStations } from "../data/map-assets.ts";

// Station markers are invisible at the continental and regional scales.
export function streamSnapshotStations(map: CanvasMapSurface, cities: PlannerCity[], version: string) {
  const controller = new AbortController();
  let pending = false;
  async function update() {
    if (pending || map.getViewState().zoom <= STATION_LAYER_MIN_ZOOM) return;
    pending = true;
    try {
      const response = await fetch("/planner-stations.json", { signal: controller.signal });
      if (!response.ok) throw Error("Station layer unavailable");
      const data: unknown = await response.json();
      if (controller.signal.aborted) return;
      map.setStations(snapshotStations(data, version, cities));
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

import type { PlannerCity } from "../types/planner-dataset.ts";
import type { CanvasMapSurface } from "./surface-types.ts";
import { STATION_LAYER_MIN_ZOOM } from "./surface-constants.ts";
import { diagnostics } from "./surface-diagnostics.ts";

type StationRow = [string, string, number, number, number];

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
      const data: { version: string, stations: StationRow[] } = await response.json();
      if (controller.signal.aborted) return;
      if (data.version !== version) throw Error("Station layer version mismatch");
      map.setStations(data.stations.map(([stationId, name, cityIndex, lat, lon]) => ({
        stationId, name, cityIndex, lat, lon,
        cityId: cities[cityIndex]!.id, cityName: cities[cityIndex]!.name
      })));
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

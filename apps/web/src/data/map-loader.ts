import { railOverview, snapshotStations } from "./map-assets.ts";
import type { PlannerCity } from "../types/planner-dataset.ts";

export async function loadRailOverview(version: string, signal: AbortSignal) {
  const response = await fetch("/rail-overview.json", { signal });
  if (!response.ok) throw new Error("Missing rail overview");
  return railOverview(await response.json(), version);
}

export async function loadSnapshotStations(
  version: string, cities: readonly Pick<PlannerCity, "id" | "name">[], signal: AbortSignal
) {
  const response = await fetch("/planner-stations.json", { signal });
  if (!response.ok) throw new Error("Station layer unavailable");
  return snapshotStations(await response.json(), version, cities);
}

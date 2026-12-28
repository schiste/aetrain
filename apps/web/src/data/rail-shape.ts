import type { RawEdgeGeometry } from "../types/planner-dataset.ts";

// Timetable feeds sometimes supply a "shape" consisting only of stops.
// Test in integer coordinates before Mercator projection introduces curvature.
export function hasRailShape({ source, points }: RawEdgeGeometry): boolean {
  if (source !== "gtfs_shape_segment" && source !== "infrastructure_graph_fallback" &&
      source !== "osm_graph_fallback_planned") return false;
  if (points.length < 3) return false;
  const first = points[0];
  const last = points.at(-1);
  if (!first || !last) return false;
  const dx = last.lon_e5 - first.lon_e5;
  const dy = last.lat_e5 - first.lat_e5;
  return points.some(p => (p.lat_e5 - first.lat_e5) * dx !== (p.lon_e5 - first.lon_e5) * dy);
}

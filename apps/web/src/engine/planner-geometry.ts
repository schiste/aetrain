import {
  decodeRawEdgeGeometriesById,
  decodeRawEdgeGeometryLods,
  geometryKey
} from "../data/production-adapter.ts";
import type { GeoPoint, PlannerCity, RawEdgeGeometries } from "../types/planner-dataset.ts";
import type { PlannerAdjacencyEntry, PlannerEdge } from "../types/planner-engine.ts";

interface GeometryViews {
  // The WASM planner builds its JS adjacency view only when a caller needs it.
  adjacency: () => PlannerAdjacencyEntry[][];
  index?: Map<string, GeoPoint[]>;
}

export function reverseGeometry(geometry: GeoPoint[] | undefined): GeoPoint[] | undefined {
  if (!Array.isArray(geometry)) return undefined;
  return [...geometry].reverse();
}

export function appendGeometry(target: GeoPoint[], segment: GeoPoint[]): GeoPoint[] {
  if (!Array.isArray(segment) || segment.length === 0) {
    return target;
  }
  for (const point of segment) {
    const last = target[target.length - 1];
    if (last && last.lat === point.lat && last.lon === point.lon) {
      continue;
    }
    target.push(point);
  }
  return target;
}

export function defaultEdgeGeometry(from: PlannerCity, to: PlannerCity): GeoPoint[] {
  return [
    { lat: from.lat, lon: from.lon },
    { lat: to.lat, lon: to.lon }
  ];
}

// Both engines must reflect each update in both travel directions. Only
// changed edges are sent back over the worker boundary.
function updateViews(edges: PlannerEdge[], views: GeometryViews): number {
  if (edges.length === 0) return 0;
  const adjacency = views.adjacency();
  let updated = 0;
  for (const edge of edges) {
    if (!edge.geometry) continue;
    const reversed = [...edge.geometry].reverse();
    views.index?.set(geometryKey(edge.from, edge.to), edge.geometry);
    views.index?.set(geometryKey(edge.to, edge.from), reversed);

    const forward = adjacency[edge.fromIndex]?.find((entry) => entry.toIndex === edge.toIndex);
    const backward = adjacency[edge.toIndex]?.find((entry) => entry.toIndex === edge.fromIndex);
    if (forward) {
      forward.geometry = edge.geometry;
      forward.isStubGeometry = edge.isStubGeometry;
      updated += 1;
    }
    if (backward) {
      backward.geometry = reversed;
      backward.isStubGeometry = edge.isStubGeometry;
      updated += 1;
    }
  }
  return updated;
}

export function augmentRouteGeometry(
  raw: RawEdgeGeometries,
  edges: PlannerEdge[],
  views: GeometryViews
) {
  const geometryById = decodeRawEdgeGeometriesById(raw);
  const lodById = decodeRawEdgeGeometryLods(raw);
  const touchedEdges: PlannerEdge[] = [];
  for (const edge of edges) {
    const directKey = geometryKey(edge.from, edge.to);
    const direct = geometryById.get(directKey);
    const sourceKey = direct ? directKey : geometryKey(edge.to, edge.from);
    const geometry = direct ?? reverseGeometry(geometryById.get(sourceKey));
    if (!geometry) continue;
    edge.geometry = geometry;
    edge.isStubGeometry = false;
    edge.geometryLod = lodById.get(sourceKey);
    touchedEdges.push(edge);
  }
  return {
    touchedEdges,
    decodedCount: geometryById.size,
    updatedAdjacency: updateViews(touchedEdges, views)
  };
}

export function releaseRouteGeometry(
  pairs: ReadonlyArray<readonly [string, string]>,
  edges: PlannerEdge[],
  cityMap: Record<string, PlannerCity>,
  views: GeometryViews
): PlannerEdge[] {
  const keys = new Set<string>();
  for (const [from, to] of pairs) {
    keys.add(geometryKey(from, to));
    keys.add(geometryKey(to, from));
  }
  const touchedEdges: PlannerEdge[] = [];
  for (const edge of edges) {
    if (!keys.has(geometryKey(edge.from, edge.to))) continue;
    const from = cityMap[edge.from];
    const to = cityMap[edge.to];
    if (!from || !to) continue;
    edge.geometry = defaultEdgeGeometry(from, to);
    edge.isStubGeometry = true;
    touchedEdges.push(edge);
  }
  updateViews(touchedEdges, views);
  return touchedEdges;
}

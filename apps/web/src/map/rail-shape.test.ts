import assert from "node:assert/strict";
import test from "node:test";
import { decodeRawEdgeGeometriesById, decodeRawEdgeGeometryLods } from "../data/production-adapter.ts";
import type { PlannerSegment } from "../types/planner-engine.ts";
import type { SurfaceContext } from "./surface-context.ts";
import { drawRoutes } from "./surface-draw-network.ts";
import { decimateWorldByGap } from "./surface-geometry.ts";
import type { MapFrame } from "./surface-types.ts";

test("endpoint-only, interpolated and fallback records cannot replace track geometry", () => {
  const a = { lat_e5: 1, lon_e5: 1 };
  const b = { lat_e5: 3, lon_e5: 3 };
  const bend = { lat_e5: 2, lon_e5: 1 };
  const edge = { from_city_id: "a", to_city_id: "b", lod: 2, source: "gtfs_shape_segment" };
  const raw = { geometries: [
    { ...edge, points: [a, bend, b] },
    { ...edge, lod: 0, points: [a, b] },
    { ...edge, lod: 0, points: [a, { lat_e5: 2, lon_e5: 2 }, b] },
    { ...edge, lod: 0, source: "straight_line_fallback", points: [a, bend, b] }
  ] };
  assert.equal(decodeRawEdgeGeometriesById(raw).get("a b")?.length, 3);
  assert.equal(decodeRawEdgeGeometryLods(raw).get("a b"), 2);
});

test("selected routes start a new subpath after a missing hop, even with merged geometry", () => {
  const commands: string[] = [];
  const noop = () => undefined;
  const geometryWorld = [{ x: 1, y: 1 }, { x: 2, y: 3 }, { x: 3, y: 1 }];
  assert.deepEqual(decimateWorldByGap(geometryWorld, 50), geometryWorld);
  const ctx = {
    graph: { cityMap: {} },
    edgesByRoute: new Map([
      ["a|b", { geometryWorld }],
      ["b|c", { geometryWorld, isStubGeometry: true }],
      ["d|c", { geometryWorld }]
    ]),
    formatMinutes: () => "",
    routeCanvas: {},
    routeContext: {
      save: noop, restore: noop, clearRect: noop, setTransform: noop,
      stroke: noop, setLineDash: noop, beginPath: noop,
      moveTo: () => commands.push("M"), lineTo: () => commands.push("L")
    }
  } as unknown as SurfaceContext;
  const frame = {
    projectWorld: (p: unknown) => p, size: { x: 20, y: 20 }, lod: { networkPadding: 0 }
  } as unknown as MapFrame;
  const segment = { path: ["a", "b", "c", "d"], time: 12, geometry: [
    { lat: 1, lon: 1 }, { lat: 2, lon: 2 }
  ] } as PlannerSegment;
  drawRoutes(ctx, frame, [segment]);
  assert.equal(commands.join(""), "MLLMLL");
  assert.equal(ctx.currentRouteSegments.length, 2);
  drawRoutes(ctx, frame, [{ ...segment, path: ["b", "c"] }]);
  assert.equal(commands.join(""), "MLLMLL");
  assert.equal(ctx.currentRouteSegments.length, 0);
});

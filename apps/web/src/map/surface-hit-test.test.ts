import test from "node:test";
import assert from "node:assert/strict";

import {
  distanceFromPointToPolyline,
  findNearestInDirection,
  hitStation,
  hitTestRouteSegments,
  pickInitialFocusCity,
  SEGMENT_HIT_THRESHOLD_PX
} from "./surface-hit-test.ts";
import type { RouteSegmentRender } from "./surface-types.ts";

function segment(index: number, points: { x: number; y: number }[]): RouteSegmentRender {
  return { index, from: "A", to: "B", minutes: 60, points, midpoint: points[0] ?? { x: 0, y: 0 } };
}

test("distanceFromPointToPolyline handles empty, single-point and multi-point lines", () => {
  assert.equal(distanceFromPointToPolyline({ x: 0, y: 0 }, []), Number.POSITIVE_INFINITY);
  assert.equal(distanceFromPointToPolyline({ x: 3, y: 4 }, [{ x: 0, y: 0 }]), 5);
  const line = [
    { x: 0, y: 0 },
    { x: 10, y: 0 },
    { x: 10, y: 10 }
  ];
  // Perpendicular to the first leg's interior.
  assert.equal(distanceFromPointToPolyline({ x: 5, y: 3 }, line), 3);
  // Clamped to the endpoint beyond the last vertex.
  assert.equal(distanceFromPointToPolyline({ x: 10, y: 14 }, line), 4);
  // Degenerate zero-length segment does not divide by zero.
  assert.equal(
    distanceFromPointToPolyline({ x: 1, y: 1 }, [{ x: 0, y: 0 }, { x: 0, y: 0 }]),
    Math.SQRT2
  );
});

test("hitTestRouteSegments picks the closest segment within the threshold", () => {
  const near = segment(0, [{ x: 0, y: 0 }, { x: 100, y: 0 }]);
  const far = segment(1, [{ x: 0, y: 6 }, { x: 100, y: 6 }]);
  assert.equal(hitTestRouteSegments([near, far], { x: 50, y: 2 }), near);
  assert.equal(hitTestRouteSegments([near, far], { x: 50, y: 5 }), far);
});

test("hitTestRouteSegments returns null outside the threshold or with no segments", () => {
  const only = segment(0, [{ x: 0, y: 0 }, { x: 100, y: 0 }]);
  assert.equal(hitTestRouteSegments([], { x: 1, y: 1 }), null);
  assert.equal(hitTestRouteSegments([only], { x: 50, y: SEGMENT_HIT_THRESHOLD_PX + 1 }), null);
  // The threshold itself is exclusive.
  assert.equal(hitTestRouteSegments([only], { x: 50, y: SEGMENT_HIT_THRESHOLD_PX }), null);
});

const city = (id: string, interest: number) => ({ id, interest });
const entry = (id: string, x: number, y: number, interest = 5) => ({ x, y, city: city(id, interest) });

test("pickInitialFocusCity prefers the centre, biased by interest", () => {
  const size = { x: 200, y: 200 };
  assert.equal(pickInitialFocusCity([], size), null);
  const centre = entry("centre", 100, 100, 3);
  const edge = entry("edge", 190, 100, 3);
  assert.equal(pickInitialFocusCity([edge, centre], size)?.city.id, "centre");
  // 10 interest points are worth 80px: a notable city 60px away beats a
  // dead-centre suburb.
  const suburb = entry("suburb", 100, 100, 0);
  const capital = entry("capital", 160, 100, 10);
  assert.equal(pickInitialFocusCity([suburb, capital], size)?.city.id, "capital");
});

test("findNearestInDirection stays inside the 60 degree cone and picks the closest", () => {
  const current = entry("c", 100, 100);
  const right = entry("right", 150, 100);
  const farRight = entry("far", 200, 100);
  const up = entry("up", 100, 60);
  const diagonal = entry("diag", 140, 140);
  const all = [current, right, farRight, up, diagonal];
  assert.equal(findNearestInDirection(all, current, 1, 0)?.city.id, "right");
  assert.equal(findNearestInDirection(all, current, 0, -1)?.city.id, "up");
  // Straight left has nothing in the cone.
  assert.equal(findNearestInDirection(all, current, -1, 0), null);
  // 45 degrees off axis (dot ~0.707) is inside the cone for "down" and "right".
  assert.equal(findNearestInDirection([current, diagonal], current, 0, 1)?.city.id, "diag");
});

test("findNearestInDirection skips coincident candidates", () => {
  const current = entry("c", 10, 10);
  const twin = entry("twin", 10, 10);
  assert.equal(findNearestInDirection([current, twin], current, 1, 0), null);
});

test("station taps use the nearest drawn marker and prefer a linked stop on a tie", () => {
  const point = { x: 10, y: 8 };
  const linked = { ...point, name: "Central", cityId: "city", detail: "City" };
  const mapped = { ...point, name: "Platform", detail: "Mapped" };
  const ctx = { stationHits: [linked], atlasHits: [mapped] };
  assert.equal(hitStation(ctx, point), linked);
  mapped.x += 8;
  assert.equal(hitStation(ctx, mapped), mapped);
  const finger = { x: 34, y: 8 };
  assert.equal(hitStation(ctx, finger), undefined);
  assert.equal(hitStation(ctx, finger, 22), mapped);
  ctx.atlasHits.length = 0;
  assert.equal(hitStation(ctx, finger, 22), undefined);
});

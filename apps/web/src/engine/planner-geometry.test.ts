import assert from "node:assert/strict";
import test from "node:test";

import type { GeoPoint } from "../types/planner-dataset.ts";
import { createPlannerModel } from "./planner-core.ts";
import { augmentRouteGeometry, releaseRouteGeometry } from "./planner-geometry.ts";
import { PARITY_CITIES } from "./planner-parity-fixture.ts";

const from = "paris-fr-aa11";
const to = "lyon-fr-bb22";
const paris = { lat: 48.8566, lon: 2.3522 };
const lyon = { lat: 45.764, lon: 4.8357 };

function build() {
  return createPlannerModel(PARITY_CITIES, {}, {
    routePairs: [{ from, to, minutes: 120, isStubGeometry: true }]
  });
}

test("opposite-direction geometry and release keep the worker index and both route directions aligned", () => {
  const model = build();
  const index = new Map<string, GeoPoint[]>();
  const views = { adjacency: () => model.adjacency, index };
  const { touchedEdges, updatedAdjacency, decodedCount } = augmentRouteGeometry({
    geometries: [{
      from_city_id: to, to_city_id: from, source: "gtfs_shape_segment", lod: 2,
      points: [
        { lat_e5: 4_576_400, lon_e5: 483_570 },
        { lat_e5: 4_700_000, lon_e5: 300_000 },
        { lat_e5: 4_885_660, lon_e5: 235_220 }
      ]
    }]
  }, model.edges, views);

  assert.equal(decodedCount, 1);
  assert.equal(updatedAdjacency, 2);
  assert.equal(touchedEdges[0]?.geometryLod, 2);
  function checkBothDirections(points: GeoPoint[]) {
    const reverse = [...points].reverse();
    assert.deepEqual(index.get(from + " " + to), points);
    assert.deepEqual(index.get(to + " " + from), reverse);
    assert.deepEqual(model.dijkstra(from, to)?.geometry, points);
    assert.deepEqual(model.dijkstra(to, from)?.geometry, reverse);
  }
  checkBothDirections([paris, { lat: 47, lon: 3 }, lyon]);

  const released = releaseRouteGeometry([[to, from]], model.edges, model.cityMap, views);
  assert.equal(released[0]?.isStubGeometry, true);
  checkBothDirections([paris, lyon]);
});

test("unmatched geometry leaves the lazy adjacency view unbuilt", () => {
  const model = build();
  const views = { adjacency: () => assert.fail("unexpected adjacency materialization") };
  assert.deepEqual(augmentRouteGeometry({ geometries: [] }, model.edges, views).touchedEdges, []);
  assert.deepEqual(releaseRouteGeometry([[from, "unknown"]], model.edges, model.cityMap, views), []);
});

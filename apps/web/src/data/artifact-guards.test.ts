import test from "node:test";
import assert from "node:assert/strict";

import {
  assertEdgeGeometryManifest,
  assertRuntimePlaceManifest,
  assertServicePatternManifest
} from "./artifact-guards.ts";
import {
  assertRuntimeArtifactMeta,
  assertRuntimeCities,
  assertRuntimeEdges,
  assertRuntimeStationArtifact
} from "./planner-dataset-contracts.ts";

test("manifest guards accept well-formed manifests and optional bboxes", () => {
  assertEdgeGeometryManifest({
    chunks: [
      { file: "a.json", bbox: { west: 1, south: 2, east: 3, north: 4 } },
      { file: "b.json" }
    ],
    total_geometry_count: 3
  });
  assertServicePatternManifest({ chunks: [{ file: "s.json" }] });
  assertRuntimePlaceManifest({ chunks: [] });
});

test("manifest guards throw descriptive errors on malformed manifests", () => {
  assert.throws(() => assertEdgeGeometryManifest(null), /must be an object/);
  assert.throws(() => assertEdgeGeometryManifest({}), /chunks must be an array/);
  assert.throws(
    () => assertEdgeGeometryManifest({ chunks: [{ file: 3 }] }),
    /chunks\[0\]\.file must be a non-empty string/
  );
  assert.throws(
    () => assertEdgeGeometryManifest({ chunks: [{ file: "a", bbox: { west: "x" } }] }),
    /bbox\.west must be a finite number/
  );
  assert.throws(
    () => assertServicePatternManifest({ chunks: [], total_pattern_count: "9" }),
    /total_pattern_count must be a finite number/
  );
});

test("runtime array validators reject bad records with indexed paths", () => {
  assert.throws(() => assertRuntimeArtifactMeta({ dataset_version: "v" }, "meta.json"), /schema_version/);
  assert.throws(
    () => assertRuntimeCities([{ city_id: "a", display_name: "A", country_code: "FR" }], "cities.json"),
    /cities\.json\[0\]\.location must be an object/
  );
  assert.throws(
    () => assertRuntimeEdges([{ from_city_id: "a", to_city_id: "b", duration_min: "x" }], "edges.json"),
    /edges\.json\[0\]\.duration_min must be a finite number/
  );
  assert.throws(() => assertRuntimeStationArtifact({ stations: {} }, "stations.json"), /stations must be an array/);
});

test("city validator rejects duplicate city ids", () => {
  const city = { city_id: "a", display_name: "A", country_code: "FR", location: { lat: 1, lon: 2 } };
  assert.throws(() => assertRuntimeCities([city, { ...city }], "cities.json"), /duplicates an earlier city/);
});

test("validating a large city array stays cheap (single pass)", () => {
  const cities = Array.from({ length: 20_000 }, (_, index) => ({
    city_id: `city-${index}`,
    display_name: `City ${index}`,
    country_code: "FR",
    location: { lat: 1, lon: 2 }
  }));
  const startedAt = performance.now();
  assertRuntimeCities(cities, "cities.json");
  assert.ok(performance.now() - startedAt < 500, "validation should take well under 500ms");
});

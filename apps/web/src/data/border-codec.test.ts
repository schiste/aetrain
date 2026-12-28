import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { packBorders, unpackRing } from "./border-codec.ts";

test("production borders retain every country, polygon, hole and coordinate", () => {
  const path = new URL("../../../../data/reference/europe-countries.geojson", import.meta.url);
  const source: Parameters<typeof packBorders>[0] = JSON.parse(readFileSync(path, "utf8"));
  const decoded = packBorders(source).map(([code, polygons]) => ({
    code, coordinates: polygons.map(polygon => polygon.map(unpackRing))
  }));
  assert.deepEqual(decoded, source.features.map(feature => ({
    code: feature.properties.cc, coordinates: feature.geometry.coordinates
  })));
});

test("increasing source precision cannot silently change the coastline", () => {
  assert.throws(() => packBorders({ features: [{
    properties: { cc: "FR" },
    geometry: { type: "MultiPolygon", coordinates: [[[[1.000001, 2]]]] }
  }] }), /precision loss/);
});

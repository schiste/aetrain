import test from "node:test";
import assert from "node:assert/strict";
import { atlasIndex, atlasStations, atlasTiles, railOverview, snapshotStations, trackMap } from "./map-assets.ts";

test("snapshot station rows resolve only in the matching city table", () => {
  const cities = [{ id: "p", name: "Paris" }];
  const row = ["s", "Station", 0, 48, 2];
  const parse = (station: unknown, version = "v") =>
    snapshotStations({ version, stations: [station] }, "v", cities);
  assert.deepEqual(parse(row), [
    { stationId: "s", name: "Station", cityIndex: 0, lat: 48, lon: 2, cityId: "p", cityName: "Paris" }
  ]);
  assert.throws(() => parse(row, "old"));
  for (const index of ["0", 1, -1, 0.1]) assert.throws(() => parse(["s", "Station", index, 48, 2]));
  assert.throws(() => parse(["s", "Station", 0, 91, 2]));
});

test("overview and preview paths require positive scale and ordered finite bounds", () => {
  const tile = { minX: 0, minY: 0, maxX: 1, maxY: 1, path: "M0 0" };
  const parse = (item: unknown) => railOverview({ tiles: [item], version: "v", scale: 1 }, "v");
  assert.deepEqual(parse(tile).tiles, [tile]);
  for (const minX of [2, NaN, "0"]) assert.throws(() => parse({ ...tile, minX }));
  assert.throws(() => parse({ ...tile, path: false }));
  for (const scale of [0, -1, Infinity, "1"]) assert.throws(() => trackMap({ path: "M0 0", scale }));
  assert.deepEqual(trackMap({ path: "M0 0", scale: 2 }), { path: "M0 0", scale: 2 });
});

test("atlas uses longitude first and fetches only local tile names", () => {
  const box = [-1, 50, 1, 52];
  const index = { scale: 12, regions: { GB: box } };
  assert.deepEqual(atlasIndex(index), index);
  assert.throws(() => atlasIndex({ ...index, regions: { GB: [1, 50, -1, 52] } }));
  const stations = { GB: [["Station", 0, 51]] };
  assert.deepEqual(atlasStations(stations), stations);
  assert.throws(() => atlasStations({ GB: [["Station", 0, 91]] }));
  const parse = (file: string) => atlasTiles({ tiles: [[...box, file, "M0 0"]] });
  assert.equal(parse("GB--2-25.txt").length, 1);
  for (const file of ["../x.txt", "/GB.txt", "GB.json", "GB.txt?x"]) assert.throws(() => parse(file));
});

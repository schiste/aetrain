import test from "node:test";
import assert from "node:assert/strict";
import { loadRailOverview, loadSnapshotStations } from "./map-loader.ts";

test("map readers forward the signal and check the dataset before rendering", async t => {
  const signal = new AbortController().signal;
  const tile = { minX: 0, minY: 0, maxX: 1, maxY: 1, path: "M0 0" };
  t.mock.method(globalThis, "fetch", async (path: string, init: RequestInit) => {
    assert.equal(init.signal, signal);
    if (path === "/rail-overview.json") {
      return Response.json({ version: "v", scale: 1, tiles: [tile] });
    }
    assert.equal(path, "/planner-stations.json");
    return Response.json({ version: "v", stations: [["s", "Station", 0, 48, 2]] });
  });
  const cities = [{ id: "p", name: "Paris" }];
  assert.deepEqual((await loadRailOverview("v", signal)).tiles, [tile]);
  assert.equal((await loadSnapshotStations("v", cities, signal))[0]?.cityId, "p");
  await assert.rejects(loadRailOverview("old", signal), /Invalid rail overview/);
  await assert.rejects(loadSnapshotStations("old", cities, signal), /version/);
});

test("non-success responses never reach the map parsers", async t => {
  t.mock.method(globalThis, "fetch", async () => new Response("offline", { status: 503 }));
  const signal = new AbortController().signal;
  await assert.rejects(loadRailOverview("v", signal), /Missing rail overview/);
  await assert.rejects(loadSnapshotStations("v", [], signal), /Station layer unavailable/);
});

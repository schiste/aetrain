import assert from "node:assert/strict";
import test from "node:test";
import { loadAtlasPath, loadAtlasStations, loadAtlasTiles, loadTrackMap } from "./atlas-loader.ts";

test("atlas readers forward the view signal and return decoded assets", (t) => {
  const { signal } = new AbortController();
  const track = { scale: 12, path: "M0 0" };
  const stations = { GB: [["Station", 0, 51]] };
  const tiles = [[-1, 50, 1, 52, "GB--2-25.txt", "M0 0"]];
  const responses = new Map([
    ["/infrastructure/AL.json", Response.json(track)],
    ["/rail-atlas/stations.json", Response.json(stations)],
    ["/rail-atlas/GB.json", Response.json({ tiles })],
    ["/rail-atlas/GB--2-25.txt", new Response("M1 1")]
  ]);
  t.mock.method(globalThis, "fetch", async (path: string, init: RequestInit) => {
    assert.equal(init.signal, signal);
    const response = responses.get(path);
    assert.ok(response);
    return response;
  });
  return Promise.all([
    loadTrackMap("AL", signal), loadAtlasStations(signal),
    loadAtlasTiles("GB", signal), loadAtlasPath("GB--2-25.txt", signal)
  ]).then((values) => assert.deepEqual(values, [track, stations, tiles, "M1 1"]));
});

test("atlas readers reject missing, malformed and cancelled responses", async (t) => {
  const controller = new AbortController();
  const { signal } = controller;
  t.mock.method(globalThis, "fetch", async (path: string) => {
    if (path.endsWith(".txt")) return new Response("fallback", { status: 404 });
    if (path.endsWith("stations.json")) controller.abort();
    return Response.json({ path: "M0 0", scale: 0 });
  });
  await assert.rejects(loadAtlasPath("GB--2-25.txt", signal), /404/);
  await assert.rejects(loadTrackMap("AL", signal), /Invalid track map/);
  await assert.rejects(loadAtlasTiles("GB", signal), /Invalid atlas tiles/);
  await assert.rejects(loadAtlasStations(signal), { name: "AbortError" });
});

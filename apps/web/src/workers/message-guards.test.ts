import assert from "node:assert/strict";
import test from "node:test";
import { PLANNER_WORKER_MESSAGE_TYPES as types } from "../engine/planner-protocol.ts";
import { parsePlannerRequest, parseRuntimeRequest, replyAddress } from "./message-guards.ts";

const planner = (type: string, payload?: unknown) =>
  parsePlannerRequest({ type, requestId: "p1", payload });
const runtime = {
  type: "load-edge-geometries", requestId: "r1", basePaths: ["https://example.org/data/"]
};

test("unknown messages fail and only validated reply addresses are echoed", () => {
  for (const data of [null, [], {}, { type: "unknown", requestId: "1" }, { ...runtime, requestId: 1 }]) {
    assert.throws(() => parsePlannerRequest(data));
    assert.throws(() => parseRuntimeRequest(data));
  }
  assert.deepEqual(replyAddress({ requestId: "r1", layerId: "places", stream: "false" }),
    { requestId: "r1", layerId: "places" });
  assert.equal(replyAddress({ requestId: [] }).requestId, undefined);
});

test("planner initialization preserves transferred bytes and validates legacy city and route data", () => {
  const snapshot = new ArrayBuffer(16);
  const init = planner(types.INITIALIZE, { snapshot, reusePairs: true });
  assert.equal(init.type, types.INITIALIZE);
  assert.equal(init.payload.snapshot, snapshot);
  const cities = [{ id: "a", name: "A", country: "FR", pop: 1, lat: 1, lon: 2, interest: 0 }];
  planner(types.INITIALIZE, { cities, plannerArtifacts: { routePairs: [] } });
  for (const bad of [
    { snapshot: {} }, { snapshot, reusePairs: "yes" }, { cities: [{}] },
    { cities, routeData: { "a|b": -1 } }, { cities, routeData: new Map() },
    { cities, plannerArtifacts: { indexed: {} } }
  ]) assert.throws(() => planner(types.INITIALIZE, bad));
});

test("planner checks discriminated payloads including sparse arrays and legacy geometry stubs", () => {
  const stub = { from_city_id: "a", to_city_id: "b", source: "tile", points: [] };
  const geometry = (item: unknown) => ({ rawEdgeGeometries: { geometries: [item] } });
  planner(types.AUGMENT_GEOMETRY, geometry(stub));
  planner(types.RELEASE_GEOMETRY, { pairs: [["a", "b"]] });
  planner(types.DERIVE_TRIP, { trip: ["a"] });
  planner(types.SEARCH_CITIES, { query: "", limit: 3 });
  planner(types.SET_TRANSFER_PENALTY, { minutes: 0 });
  assert.throws(() => planner(types.AUGMENT_GEOMETRY, geometry({ ...stub, points: [{}] })));
  assert.throws(() => planner(types.AUGMENT_GEOMETRY, geometry({ ...stub, lod: "1" })));
  assert.throws(() => planner(types.RELEASE_GEOMETRY, { pairs: [["a"]] }));
  assert.throws(() => planner(types.DERIVE_TRIP, { trip: new Array(2) }));
  assert.throws(() => planner(types.SEARCH_CITIES, { query: 3 }));
  assert.throws(() => planner(types.SEARCH_CITIES, { limit: Infinity }));
  assert.throws(() => planner(types.SET_TRANSFER_PENALTY, { minutes: NaN }));
});

test("runtime worker checks paths, layer, stream and viewport before fetching", () => {
  const viewport = { west: 1, east: 2, north: 4, south: 3 };
  parseRuntimeRequest({ ...runtime, viewport, stream: false, seenChunkFiles: ["a.json"] });
  parseRuntimeRequest({ ...runtime, type: "load-production-dataset" });
  parseRuntimeRequest({ ...runtime, type: "load-service-patterns" });
  const places = { ...runtime, type: "load-runtime-places" };
  parseRuntimeRequest({ ...places, layerId: "places", manifestFile: "service-places.manifest.json" });
  for (const bad of [
    { viewport: { ...viewport, west: NaN } }, { stream: "false" }, { seenChunkFiles: [1] },
    { basePaths: [false] }, { basePaths: ["not a url"] }, { layerId: [] }, places
  ]) assert.throws(() => parseRuntimeRequest({ ...runtime, ...bad }));
});

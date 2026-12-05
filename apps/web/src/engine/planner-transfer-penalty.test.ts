import test from "node:test";
import assert from "node:assert/strict";

import { createPlannerModel } from "./planner-core.ts";
import { createHopResolver } from "./planner-hops.ts";
import type { PlannerCity, RoutePair } from "../types/planner-dataset.ts";

// Mirrors `change_trade_off_graph` in aetrain-routing (planner.rs): the same
// three cities and edges, so the TS fallback and the Rust/wasm engine are held
// to the same expectations (penalty 0/20/40).
function city(id: string, name: string): PlannerCity {
  return { id, name, country: "Testland", lat: 0, lon: 0, pop: 1, interest: 5 };
}

const PARIS = "paris-fr-1";
const LYON = "lyon-fr-1";
const MILANO = "milano-it-1";
const CITIES = [city(PARIS, "Paris"), city(LYON, "Lyon"), city(MILANO, "Milano")];

const PAIRS: RoutePair[] = [
  { from: PARIS, to: LYON, minutes: 100, changes: 1, serviceClass: "regional" },
  { from: LYON, to: MILANO, minutes: 100, changes: 1, serviceClass: "regional" },
  { from: PARIS, to: MILANO, minutes: 260, changes: 0, serviceClass: "high_speed", direct: true }
];

function build(penalty?: number): ReturnType<typeof createPlannerModel> {
  return createPlannerModel(CITIES, {}, { routePairs: PAIRS, transferPenaltyMin: penalty });
}

test("penalty 0 ignores changes but still reports them per leg", () => {
  const route = build(0).dijkstra(PARIS, MILANO);
  assert.deepEqual(route?.path, [PARIS, LYON, MILANO]);
  assert.equal(route?.time, 200);
  assert.equal(route?.cost, 200);
  assert.equal(route?.changes, 2);
  assert.deepEqual(route?.legChanges, [1, 1]);
});

test("default penalty equals an explicit 0 and a model built without change data", () => {
  const withData = build().dijkstra(PARIS, MILANO);
  assert.equal(build().transferPenaltyMin, 0);
  assert.deepEqual(withData?.path, [PARIS, LYON, MILANO]);
  const legacy = createPlannerModel(
    CITIES,
    {},
    {
      routePairs: PAIRS.map(({ from, to, minutes }) => ({ from, to, minutes }))
    }
  ).dijkstra(PARIS, MILANO);
  assert.deepEqual(legacy?.path, withData?.path);
  assert.equal(legacy?.time, withData?.time);
  assert.equal(legacy?.changes, 0);
});

test("penalty 20 still prefers the faster path (200 + 40 < 260)", () => {
  const route = build(20).dijkstra(PARIS, MILANO);
  assert.equal(route?.path.length, 3);
  assert.equal(route?.cost, 240);
  assert.equal(route?.time, 200);
});

test("penalty 40 flips to the direct edge (260 < 200 + 80)", () => {
  const route = build(40).dijkstra(PARIS, MILANO);
  assert.deepEqual(route?.path, [PARIS, MILANO]);
  assert.equal(route?.time, 260);
  assert.equal(route?.cost, 260);
  assert.equal(route?.changes, 0);
  assert.deepEqual(route?.legChanges, [0]);
});

test("time stays pure minutes while cost carries the penalty; dijkstraAll reports cost", () => {
  const model = build(10);
  const route = model.dijkstra(PARIS, MILANO);
  assert.equal(route?.time, 200);
  assert.equal(route?.cost, 220);
  const all = model.dijkstraAll(PARIS);
  assert.equal(all[MILANO], 220);
  assert.equal(all[LYON], 110);
});

test("setTransferPenalty re-routes and sanitizes bad input to 0", () => {
  const model = build(0);
  assert.deepEqual(model.dijkstra(PARIS, MILANO)?.path, [PARIS, LYON, MILANO]);
  model.setTransferPenalty(40);
  assert.equal(model.transferPenaltyMin, 40);
  assert.deepEqual(model.dijkstra(PARIS, MILANO)?.path, [PARIS, MILANO]);
  model.setTransferPenalty(-5);
  assert.equal(model.transferPenaltyMin, 0);
  model.setTransferPenalty(Number.NaN);
  assert.equal(model.transferPenaltyMin, 0);
});

test("route hops carry per-edge class, night, direct and changes", () => {
  const route = build(0).dijkstra(PARIS, MILANO);
  assert.equal(route?.hops?.length, 2);
  assert.deepEqual(route?.hops?.[0], {
    from: PARIS,
    to: LYON,
    minutes: 100,
    changes: 1,
    serviceClass: "regional",
    night: false,
    direct: null
  });
  const direct = build(40).dijkstra(PARIS, MILANO);
  assert.equal(direct?.hops?.[0]?.serviceClass, "high_speed");
  assert.equal(direct?.hops?.[0]?.direct, true);
});

test("hop resolver follows travel direction on undirected edges and picks the cheaper parallel edge", () => {
  const resolver = createHopResolver([
    { from: "a", to: "b", minutes: 50, changes: 2, serviceClass: "regional" },
    { from: "a", to: "b", minutes: 90, changes: 0, serviceClass: "intercity", night: true }
  ]);
  // Penalty 0: the 50-minute edge is cheapest.
  assert.equal(resolver.resolve(["b", "a"], 0)[0]?.serviceClass, "regional");
  // Penalty 30: 50 + 60 = 110 > 90 + 0, so the 0-change edge wins.
  const hop = resolver.resolve(["b", "a"], 30)[0];
  assert.equal(hop?.serviceClass, "intercity");
  assert.equal(hop?.night, true);
  assert.equal(hop?.from, "b");
  assert.equal(hop?.to, "a");
});

test("legacy datasets (no change fields) route exactly as before at any penalty", () => {
  const legacyPairs: RoutePair[] = PAIRS.map(({ from, to, minutes }) => ({ from, to, minutes }));
  for (const penalty of [0, 25, 500]) {
    const route = createPlannerModel(
      CITIES,
      {},
      { routePairs: legacyPairs, transferPenaltyMin: penalty }
    ).dijkstra(PARIS, MILANO);
    assert.equal(route?.time, 200);
    assert.equal(route?.cost, 200);
  }
});

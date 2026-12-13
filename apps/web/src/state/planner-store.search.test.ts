import test from "node:test";
import assert from "node:assert/strict";

import { createPlannerStore } from "./planner-store.ts";
import type { PlannerCity } from "../types/planner-dataset.ts";
import type { PlannerEngine } from "../types/planner-engine.ts";

const cities: PlannerCity[] = [
  { id: "lyon", name: "Lyon", country: "France", lat: 45.76, lon: 4.84, pop: 500_000, interest: 7 },
  { id: "lyss", name: "Lyss", country: "Switzerland", lat: 47.07, lon: 7.3, pop: 15_000, interest: 5 }
];

interface Deferred {
  query: string;
  resolve(results: PlannerCity[]): void;
  reject(error: Error): void;
}

/** A planner whose search answers only when the test says so. */
function controllablePlanner() {
  const calls: Deferred[] = [];
  const planner = {
    metadata: { cities, cityMap: {}, edges: [], invalidRouteKeys: [], engineKind: "js-fallback" },
    close() {},
    deriveTripPlan: async () => ({ distFromLast: {}, segments: [], suggestions: [] }),
    augmentGeometry: async () => {},
    searchCities({ query }: { query: string }) {
      return new Promise<PlannerCity[]>((resolve, reject) => {
        calls.push({ query, resolve, reject });
      });
    }
  } as unknown as PlannerEngine;
  return { planner, calls };
}

test("pending legs stay distinct from resolved missing routes across edits", async () => {
  const { planner } = controllablePlanner();
  planner.deriveTripPlan = async () => ({ distFromLast: {}, segments: [null], suggestions: [] });
  const store = createPlannerStore({ cities, planner });
  await store.restoreState({ trip: ["lyon", "lyss"] });
  assert.deepEqual(store.getState().segments, [null]);
  const edit = store.restoreState({ trip: ["lyss", "lyon"] });
  assert.deepEqual(store.getState().segments, []);
  await edit;
  assert.deepEqual(store.getState().segments, [null]);
});

test("a late answer for an older query never overwrites the newer one", async () => {
  const { planner, calls } = controllablePlanner();
  const store = createPlannerStore({ cities, planner });

  const first = store.setSearchQuery("Ly");
  const second = store.setSearchQuery("Lyon");
  assert.equal(calls.length, 2);

  // The engine answers out of order: "Lyon" first, then the stale "Ly".
  calls[1]?.resolve([cities[0] as PlannerCity]);
  assert.equal(await second, true);
  calls[0]?.resolve(cities);
  assert.equal(await first, false);

  const state = store.getState();
  assert.deepEqual(state.searchResults.map((city) => city.id), ["lyon"]);
  assert.equal(state.searchSettledQuery, "Lyon");
  assert.equal(state.searchPending, false);
});

test("pending stays true until the latest query settles", async () => {
  const { planner, calls } = controllablePlanner();
  const store = createPlannerStore({ cities, planner });

  const first = store.setSearchQuery("Ly");
  const second = store.setSearchQuery("Lyo");
  assert.equal(store.getState().searchPending, true);

  // Superseded answer arrives: still waiting on the newest query.
  calls[0]?.resolve(cities);
  await first;
  assert.equal(store.getState().searchPending, true);
  assert.deepEqual(store.getState().searchResults, []);

  calls[1]?.resolve([cities[0] as PlannerCity]);
  await second;
  assert.equal(store.getState().searchPending, false);
});

test("a settled empty answer is distinguishable from 'not back yet'", async () => {
  const { planner, calls } = controllablePlanner();
  const store = createPlannerStore({ cities, planner });

  const pending = store.setSearchQuery("Lisbon");
  assert.equal(store.getState().searchSettledQuery, "");
  assert.equal(store.getState().searchPending, true);
  calls[0]?.resolve([]);
  await pending;

  const state = store.getState();
  assert.equal(state.searchSettledQuery, "Lisbon");
  assert.equal(state.searchPending, false);
  assert.deepEqual(state.searchResults, []);
});

test("an engine failure clears pending instead of spinning forever", async () => {
  const { planner, calls } = controllablePlanner();
  const store = createPlannerStore({ cities, planner });

  const failing = store.setSearchQuery("Lyon");
  calls[0]?.reject(new Error("worker crashed"));
  await assert.rejects(failing, /worker crashed/);
  assert.equal(store.getState().searchPending, false);
});

test("clearing the query resets pending and results immediately", async () => {
  const { planner, calls } = controllablePlanner();
  const store = createPlannerStore({ cities, planner });

  const pending = store.setSearchQuery("Lyon");
  await store.setSearchQuery("");
  calls[0]?.resolve(cities);
  assert.equal(await pending, false);

  const state = store.getState();
  assert.equal(state.searchPending, false);
  assert.deepEqual(state.searchResults, []);
  assert.equal(state.searchSettledQuery, "");
});

test("duration follows the network maximum until a user chooses a narrower range", async () => {
  const { planner } = controllablePlanner();
  let longest = 90;
  planner.deriveTripPlan = async () => ({
    distFromLast: { lyon: longest }, segments: [], suggestions: []
  });
  const store = createPlannerStore({ cities, planner });
  await store.toggleCity("lyss");
  assert.equal(store.getState().legMax, 120);
  longest = 2000;
  await store.toggleCity("lyon");
  assert.equal(store.getState().legMax, 2040);
  store.setLegRange({ min: 0, max: 1500 });
  longest = 90;
  await store.toggleCity("lyon");
  assert.equal(store.getState().legMax, 120);
  longest = 2000;
  await store.toggleCity("lyon");
  assert.equal(store.getState().legMax, 1500);
  await store.restoreState({ trip: ["lyss"] });
  assert.equal(store.getState().legMax, 2040);
});

test("route starters validate both stops and never replace a current trip", async () => {
  const { planner } = controllablePlanner();
  const store = createPlannerStore({ cities, planner });
  assert.equal(await store.startTrip(["lyon", "missing"]), false);
  assert.deepEqual(store.getState().trip, []);
  assert.equal(await store.startTrip(["lyon", "lyss"]), true);
  assert.equal(await store.startTrip(["lyss", "lyon"]), false);
  assert.deepEqual(store.getState().trip, ["lyon", "lyss"]);
});

test("time visibility preserves the range and pending trips drop the previous origin's estimates", async () => {
  const { planner } = controllablePlanner();
  planner.deriveTripPlan = async () => ({ distFromLast: { lyss: 45 }, segments: [], suggestions: [] });
  const store = createPlannerStore({ cities, planner });
  await store.toggleCity("lyon");
  store.setLegRange({ min: 0, max: 30 });
  store.setTravelTimesVisible(false);
  assert.equal(store.getState().legMax, 30);
  assert.equal(store.getState().distFromLast.lyss, 45);
  const updated = store.toggleCity("lyss");
  assert.deepEqual(store.getState().distFromLast, {});
  await updated;
  assert.equal(store.getState().showTravelTimes, false);
});

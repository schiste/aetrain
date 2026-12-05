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

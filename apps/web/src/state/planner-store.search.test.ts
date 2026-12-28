import test from "node:test";
import assert from "node:assert/strict";

import { createPlannerStore } from "./planner-store.ts";
import type { PlannerCity } from "../types/planner-dataset.ts";
import { bindPlannerUrlState } from "./planner-url-state.ts";
import type { PlannerEngine, PlannerTripPlan } from "../types/planner-engine.ts";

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
  const planner: PlannerEngine = {
    metadata: { cities, cityMap: {}, edges: [], invalidRouteKeys: [], engineKind: "js-fallback" },
    close() {},
    deriveTripPlan: async () => ({ distFromLast: {}, segments: [], suggestions: [] }),
    augmentGeometry: async () => [],
    setTransferPenalty: async () => {},
    searchCities({ query }: { query: string }) {
      return new Promise<PlannerCity[]>((resolve, reject) => {
        calls.push({ query, resolve, reject });
      });
    }
  };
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

test("failed search drops stale results, reports once and recovers on retry", async () => {
  const { planner, calls } = controllablePlanner();
  const errors: string[] = [];
  const store = createPlannerStore({ cities, planner, onError: message => errors.push(message) });
  const first = store.setSearchQuery("Ly");
  calls[0]?.resolve(cities);
  await first;
  const stale = store.setSearchQuery("Lyo");
  const latest = store.setSearchQuery("Lyon");
  calls[1]?.reject(new Error("stale"));
  await assert.rejects(stale, /stale/);
  assert.equal(errors.length, 0);
  assert.equal(store.getState().searchPending, true);
  calls[2]?.reject(new Error("private worker detail"));
  await assert.rejects(latest, /private worker detail/);
  assert.deepEqual(store.getState().searchResults, []);
  assert.equal(store.getState().searchSettledQuery, "");
  assert.equal(errors.length, 0, "search errors use only the search live region");
  const message = store.getState().searchError ?? "";
  assert.match(message, /try again/i);
  assert.doesNotMatch(message, /private worker detail/);
  const retry = store.setSearchQuery("Lyon");
  assert.equal(store.getState().searchError, undefined);
  calls[3]?.resolve(cities);
  assert.equal(await retry, true);
});

function deferTrip() {
  let reject!: (error: Error) => void;
  const result = new Promise<PlannerTripPlan>((_, fail) => { reject = fail; });
  return { result, reject };
}

test("overlapping edits roll back to the last complete route and preserve independent edits", async () => {
  const { planner } = controllablePlanner();
  const errors: string[] = [];
  const statuses: string[] = [];
  const store = createPlannerStore({
    cities, planner, onError: text => errors.push(text), onStatusChange: text => statuses.push(text)
  });
  planner.deriveTripPlan = async () => ({ distFromLast: { lyon: 45 }, segments: [null], suggestions: [] });
  await store.startTrip(["lyon", "lyss"]);
  store.setDaysInCity("lyss", 3);
  store.setDirectTimes({ lyon: 60 });
  store.setLegRange({ min: 10, max: 30 });
  const older = deferTrip();
  const newer = deferTrip();
  planner.deriveTripPlan = () => older.result;
  const first = store.removeStop(1);
  planner.deriveTripPlan = () => newer.result;
  const second = store.insertStop(0, "lyss");
  store.setFilterInterest(8);
  store.setDaysInCity("lyon", 2);
  older.reject(new Error("old failure"));
  await assert.rejects(first, /old failure/);
  assert.deepEqual(store.getState().trip, ["lyss", "lyon"]);
  assert.equal(errors.length, 0);
  assert.equal(statuses.at(-1), "Updating trip…");
  newer.reject(new Error("current failure"));
  await assert.rejects(second, /current failure/);
  const state = store.getState();
  assert.deepEqual(state.trip, ["lyon", "lyss"]);
  assert.deepEqual(state.daysInCity, { lyon: 2, lyss: 3 });
  assert.deepEqual(state.distFromLast, { lyon: 45 });
  assert.deepEqual(state.directTimes, { lyon: 60 });
  assert.deepEqual(state.segments, [null]);
  assert.equal(state.filterInterest, 8);
  assert.deepEqual([state.legMin, state.legMax], [10, 30]);
  assert.equal(statuses.at(-1), "");
  assert.equal(errors.length, 1);
});

test("a failed older edit never rolls back a successful clear", async () => {
  const { planner } = controllablePlanner();
  const pending = deferTrip();
  const store = createPlannerStore({ cities, planner, onError: () => assert.fail("stale failure") });
  await store.toggleCity("lyon");
  planner.deriveTripPlan = () => pending.result;
  const edit = store.toggleCity("lyss");
  await store.clearTrip();
  pending.reject(new Error("late failure"));
  await assert.rejects(edit, /late failure/);
  assert.deepEqual(store.getState().trip, []);
  assert.deepEqual(store.getState().daysInCity, {});
});

test("failed URL hydration rejects its caller and does not poison the next queued restore", async () => {
  const { planner } = controllablePlanner();
  const store = createPlannerStore({ cities, planner });
  await store.toggleCity("lyon");
  let attempts = 0;
  planner.deriveTripPlan = async () => {
    if (++attempts === 1) throw new Error("offline");
    return { distFromLast: {}, segments: [], suggestions: [] };
  };
  const binding = bindPlannerUrlState({
    plannerStore: store, cities,
    mapSurface: { getViewState: () => null, setViewState() {}, subscribeViewChange: () => () => {} }
  });
  const location = new URL("https://example.test/#v2;t=lyss");
  const original = Object.getOwnPropertyDescriptor(globalThis, "window");
  Object.defineProperty(globalThis, "window", {
    configurable: true, value: { location, history: { replaceState() {} } }
  });
  try {
    const first = binding.hydrate();
    const second = binding.hydrate();
    await assert.rejects(first, /offline/);
    await second;
    assert.equal(attempts, 2);
    assert.deepEqual(store.getState().trip, ["lyss"]);
  } finally {
    if (original) Object.defineProperty(globalThis, "window", original);
    else Reflect.deleteProperty(globalThis, "window");
  }
});

test("ten simultaneous requests for each trip edit mutate once and release on success", async () => {
  const { planner } = controllablePlanner();
  let requests = 0;
  planner.deriveTripPlan = async () => {
    requests++;
    return { distFromLast: {}, segments: [], suggestions: [] };
  };
  const store = createPlannerStore({ cities, planner });
  async function repeat(edit: () => Promise<boolean>, expected: string[]) {
    const before = requests;
    const results = await Promise.all(Array.from({ length: 10 }, edit));
    assert.deepEqual(results, [true, ...Array(9).fill(false)]);
    assert.deepEqual(store.getState().trip, expected);
    assert.equal(requests - before, expected.length ? 1 : 0);
  }
  await repeat(() => store.startTrip(["lyon"]), ["lyon"]);
  await repeat(() => store.toggleCity("lyss"), ["lyon", "lyss"]);
  await repeat(() => store.toggleCity("lyss"), ["lyon"]);
  await repeat(() => store.insertStop(0, "lyss"), ["lyss", "lyon"]);
  await repeat(() => store.addStopAfter(1, "lyss"), ["lyss", "lyon", "lyss"]);
  await repeat(() => store.removeStop(0), ["lyon", "lyss"]);
  await repeat(() => store.reorderTrip(1, 0), ["lyss", "lyon"]);
  await repeat(() => store.applyOrder(["lyon", "lyss"]), ["lyon", "lyss"]);
  await repeat(() => store.clearTrip(), []);
});

test("distinct concurrent edits are not blocked and only the latest derivation wins", async () => {
  const { planner } = controllablePlanner();
  planner.deriveTripPlan = async ({ trip }) => ({
    distFromLast: { lyon: trip.length * 10 }, segments: [], suggestions: []
  });
  const store = createPlannerStore({ cities, planner });
  const results = await Promise.all([
    store.toggleCity("lyon"), store.toggleCity("lyss"), store.toggleCity("lyon")
  ]);
  assert.deepEqual(results, [false, true, false]);
  assert.deepEqual(store.getState().trip, ["lyon", "lyss"]);
  assert.deepEqual(store.getState().distFromLast, { lyon: 20 });
});

test("a failed trip edit releases its key so the same action can be retried", async () => {
  const { planner } = controllablePlanner();
  const store = createPlannerStore({ cities, planner });
  const failure = deferTrip();
  const derive = planner.deriveTripPlan;
  planner.deriveTripPlan = () => failure.result;
  const first = store.toggleCity("lyon");
  assert.equal(await store.toggleCity("lyon"), false);
  failure.reject(new Error("worker unavailable"));
  await assert.rejects(first, /worker unavailable/);
  planner.deriveTripPlan = derive;
  assert.equal(await store.toggleCity("lyon"), true);
  assert.deepEqual(store.getState().trip, ["lyon"]);
});

test("ten simultaneous searches settling in reverse order retain the latest results", async () => {
  const { planner, calls } = controllablePlanner();
  const store = createPlannerStore({ cities, planner });
  const pending = Promise.all(Array.from({ length: 10 }, (_, index) => store.setSearchQuery("Ly" + index)));
  for (const call of calls.reverse()) call.resolve(call.query === "Ly9" ? cities : []);
  assert.deepEqual(await pending, [...Array(9).fill(false), true]);
  assert.equal(store.getState().searchSettledQuery, "Ly9");
  assert.deepEqual(store.getState().searchResults, cities);
});

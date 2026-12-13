import test from "node:test";
import assert from "node:assert/strict";

import {
  buildLabelCandidate,
  collectPlacedLabelIds,
  countStickyLabels,
  labelPriority
} from "./surface-labels.ts";
import { selectLabelCandidates } from "./render-model.ts";
import type { MapPlannerState, VisibleCity } from "./surface-types.ts";

function plannerState(partial: Partial<MapPlannerState> = {}): MapPlannerState {
  return {
    distFromLast: {},
    filterInterest: 5,
    filterPop: 100,
    legDynMax: 1440,
    legMax: 1440,
    legMin: 0,
    popFilterManual: false,
    searchQuery: "",
    segments: [],
    trip: [],
    ...partial
  };
}

function visible(partial: Partial<VisibleCity> & { id: string; name?: string }): VisibleCity {
  const { id, name, ...rest } = partial;
  return {
    city: { id, name: name ?? id, lat: 0, lon: 0, country: "XX", pop: 500_000, interest: 6 },
    fadeOpacity: 1,
    inTrip: false,
    inRoutePath: false,
    radius: 4,
    style: { color: "#fff", fillColor: "#fff", fillOpacity: 1, opacity: 1, radius: 4, weight: 1 },
    travelTime: undefined,
    x: 100,
    y: 100,
    ...rest
  };
}

const fmt = (minutes: number | null | undefined): string => `${minutes}m`;

test("buildLabelCandidate styles and numbers trip stops", () => {
  const state = plannerState({ trip: ["a", "b"] });
  const label = buildLabelCandidate(visible({ id: "b", name: "Berlin", inTrip: true }), state, fmt);
  assert.equal(label.className, "city-lbl trip-lbl");
  assert.equal(label.text, "2. Berlin");
  assert.equal(label.id, "b");
  // Anchored to the right of the dot, raised 7px.
  assert.equal(label.x, 100 + 4 + 3);
  assert.equal(label.y, 93);
});

test("stop labels near phone map controls fit to the left of the marker", () => {
  const state = plannerState({ trip: ["a", "b"] });
  const city = visible({ id: "b", name: "Paris", inTrip: true, x: 308, radius: 11 });
  const label = buildLabelCandidate(city, state, fmt, 390);
  assert.ok(label.x > 0 && label.x + label.text.length * 8 < city.x - city.radius);
});

test("buildLabelCandidate marks intermediate route cities and top cities", () => {
  const state = plannerState();
  assert.equal(
    buildLabelCandidate(visible({ id: "x", name: "Lyon", inRoutePath: true }), state, fmt).text,
    "via Lyon"
  );
  const top = visible({ id: "p", name: "Paris" });
  top.city.interest = 10;
  assert.equal(buildLabelCandidate(top, state, fmt).className, "city-lbl top");
});

test("buildLabelCandidate appends travel time only for non-trip cities when a trip exists", () => {
  const withTrip = plannerState({ trip: ["a"] });
  const reachable = visible({ id: "c", name: "Cologne", travelTime: 95 });
  assert.equal(buildLabelCandidate(reachable, withTrip, fmt).text, "Cologne (95m)");
  assert.equal(buildLabelCandidate(reachable, plannerState(), fmt).text, "Cologne");
  assert.equal(buildLabelCandidate(reachable, { ...withTrip, showTravelTimes: false }, fmt).text, "Cologne");
  const unreachable = visible({ id: "d", name: "Dover", travelTime: Infinity });
  assert.equal(buildLabelCandidate(unreachable, withTrip, fmt).text, "Dover");
});

test("labelPriority orders trip stops, route path, then interest and population", () => {
  const state = plannerState({ trip: ["a", "b"] });
  const first = labelPriority(visible({ id: "a", inTrip: true }), state);
  const second = labelPriority(visible({ id: "b", inTrip: true }), state);
  const via = labelPriority(visible({ id: "v", inRoutePath: true }), state);
  const plain = labelPriority(visible({ id: "p" }), state);
  assert.ok(first > second && second > via && via > plain);
  const bigger = visible({ id: "big" });
  bigger.city.pop = 2_000_000;
  assert.ok(labelPriority(bigger, state) > plain);
});

test("collectPlacedLabelIds and countStickyLabels track hysteresis membership", () => {
  const labels = [{ id: "a" }, { id: "b" }, {}];
  assert.deepEqual([...collectPlacedLabelIds(labels)].sort(), ["a", "b"]);
  assert.equal(countStickyLabels(labels, new Set()), 0);
  assert.equal(countStickyLabels(labels, new Set(["b", "z"])), 1);
});

test("hysteresis: a previously placed label keeps its slot over a higher-priority newcomer", () => {
  const overlapping = (id: string, priority: number) => ({
    id,
    priority,
    className: "city-lbl",
    text: "Samename",
    x: 50,
    y: 50
  });
  const incumbent = overlapping("incumbent", 1);
  const newcomer = overlapping("newcomer", 99);
  const sorted = [newcomer, incumbent];

  // No history: the higher-priority label wins the contested slot.
  assert.deepEqual(
    selectLabelCandidates(sorted, 5).map((l) => l.id),
    ["newcomer"]
  );
  // With the incumbent in last frame's placed set, it keeps the slot.
  const placed = collectPlacedLabelIds([incumbent]);
  const next = selectLabelCandidates(sorted, 5, placed);
  assert.deepEqual(next.map((l) => l.id), ["incumbent"]);
  assert.equal(countStickyLabels(next, placed), 1);
});

test("short map labels retain IDs and selected stops outrank popular landmarks", () => {
  const state = plannerState({ trip: ["r"] });
  const stop = visible({ id: "r", name: "Roma (towards Milano, Italy)", inTrip: true });
  const candidate = buildLabelCandidate(stop, state, fmt);
  assert.equal(candidate.text, "1. Roma");
  assert.equal(candidate.id, "r");
  const other = visible({ id: "x", name: "Roma (XX)" });
  other.city.interest = 10;
  assert.equal(buildLabelCandidate(other, state, fmt).text, "Roma");
  assert.ok(candidate.priority > labelPriority(other, state));
});

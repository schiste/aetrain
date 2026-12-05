import test from "node:test";
import assert from "node:assert/strict";

import {
  parsePlannerUrlHash,
  resolvePlannerUrlTrip,
  writePlannerUrlHash
} from "./planner-url-state.ts";
import type { PlannerCity } from "../types/planner-dataset.ts";

function city(id: string, name: string, country = "France"): PlannerCity {
  return { id, name, country, lat: 0, lon: 0, pop: 1, interest: 5 };
}

// Mirrors production: two "Baden"s disambiguated by country, and three "Furth"
// where two share a country so the second falls back to the "[id]" form.
const DATASET: PlannerCity[] = [
  city("paris-fr-1", "Paris"),
  city("lyon-fr-1", "Lyon"),
  city("baden-de-1", "Baden (Germany)", "Germany"),
  city("baden-ch-1", "Baden (Switzerland)", "Switzerland"),
  city("furth-de-1", "Furth (Germany)", "Germany"),
  city("furth-de-2", "Furth [furth-de-2]", "Germany"),
  city("furth-at-1", "Furth (Austria)", "Austria"),
  // Renamed since a v1 link was shared: base "Orleans" is now unique again.
  city("orleans-fr-1", "Orleans")
];

test("parsePlannerUrlHash restores planner trip, filters, and map state", () => {
  const parsed = parsePlannerUrlHash(
    "#v2;t=paris-fr-1,lyon-fr-1;fi=7;fp=150;fpm=1;ll=30-240;ui.q=ly;ui.map=6%2F45.7600%2F4.8400"
  );

  assert.deepEqual(parsed, {
    version: "v2",
    filterInterest: 7,
    filterPop: 150,
    popFilterManual: true,
    legMax: 240,
    legMin: 30,
    mapView: {
      lat: 45.76,
      lon: 4.84,
      zoom: 6
    },
    searchQuery: "ly",
    trip: ["paris-fr-1", "lyon-fr-1"]
  });
});

test("parsePlannerUrlHash treats an absent fpm flag as auto mode", () => {
  // Legacy / freshly-pasted URLs without an fpm segment must parse as
  // popFilterManual=false so the recipient inherits the auto-adjust
  // behavior rather than getting pinned to the sender's exact slider.
  const parsed = parsePlannerUrlHash("#v2;t=paris-fr-1;fp=100;ll=0-1440");
  assert.equal(parsed?.popFilterManual, false);
});

test("writePlannerUrlHash emits readable versioned state", () => {
  const hash = writePlannerUrlHash({
    mapView: {
      lat: 48.8566,
      lon: 2.3522,
      zoom: 7.028570518
    },
    plannerState: {
      filterInterest: 5,
      filterPop: 100,
      popFilterManual: false,
      legMax: 360,
      legMin: 45,
      searchQuery: "par",
      trip: ["paris-fr-1", "lyon-fr-1"]
    }
  });

  // No fpm segment when in auto mode — keeps shareable URLs short.
  assert.equal(
    hash,
    "#v2;t=paris-fr-1,lyon-fr-1;fi=5;fp=100;ll=45-360;ui.q=par;ui.map=7.029%2F48.8566%2F2.3522"
  );
});

test("writePlannerUrlHash emits fpm=1 when the pop filter is manually pinned", () => {
  const hash = writePlannerUrlHash({
    plannerState: {
      filterInterest: 5,
      filterPop: 250,
      popFilterManual: true,
      legMax: 1440,
      legMin: 0,
      searchQuery: "",
      trip: ["paris-fr-1"]
    }
  });
  assert.match(hash, /;fpm=1;/);
});

test("v1 hashes still parse and report their version", () => {
  const parsed = parsePlannerUrlHash("#v1;t=Paris,Lyon;fi=7;fp=150;ll=30-240");
  assert.equal(parsed?.version, "v1");
  assert.deepEqual(parsed?.trip, ["Paris", "Lyon"]);
  assert.equal(parsed?.filterInterest, 7);
});

test("unknown hash versions are ignored", () => {
  assert.equal(parsePlannerUrlHash("#v3;t=paris-fr-1"), null);
  assert.equal(parsePlannerUrlHash("#t=paris-fr-1"), null);
});

test("v2 trip resolution keeps known ids in order and drops unknown ones", () => {
  const resolved = resolvePlannerUrlTrip(
    { version: "v2", trip: ["lyon-fr-1", "gone-xx-9", "paris-fr-1", "lyon-fr-1"] },
    DATASET
  );
  assert.deepEqual(resolved.trip, ["lyon-fr-1", "paris-fr-1", "lyon-fr-1"]);
  assert.deepEqual(resolved.dropped, ["gone-xx-9"]);
  assert.equal(resolved.migrated, false);
});

test("v1 migration resolves exact disambiguated names to ids", () => {
  const resolved = resolvePlannerUrlTrip(
    {
      version: "v1",
      trip: ["Paris", "Baden (Switzerland)", "Baden (Germany)", "Furth [furth-de-2]", "Furth (Austria)"]
    },
    DATASET
  );
  assert.deepEqual(resolved.trip, [
    "paris-fr-1",
    "baden-ch-1",
    "baden-de-1",
    "furth-de-2",
    "furth-at-1"
  ]);
  assert.deepEqual(resolved.dropped, []);
  assert.equal(resolved.migrated, true);
});

test("v1 migration falls back to a unique base display name", () => {
  // The link says "Furth (Austria)" -> exact; "Orleans" -> exact. An old link
  // that stored the bare base name of a now-unique city also resolves.
  const withRenamed: PlannerCity[] = [
    ...DATASET.filter((c) => c.id !== "lyon-fr-1"),
    city("lyon-fr-1", "Lyon (France)")
  ];
  const resolved = resolvePlannerUrlTrip({ version: "v1", trip: ["Lyon", "Orleans"] }, withRenamed);
  assert.deepEqual(resolved.trip, ["lyon-fr-1", "orleans-fr-1"]);
});

test("v1 migration drops ambiguous and unknown names instead of guessing", () => {
  const resolved = resolvePlannerUrlTrip(
    { version: "v1", trip: ["Baden", "Atlantis", "Paris", "Furth", "Furth [missing-id]"] },
    DATASET
  );
  // "Baden" and "Furth" are ambiguous base names; unknown id suffix is dropped.
  assert.deepEqual(resolved.trip, ["paris-fr-1"]);
  assert.deepEqual(resolved.dropped, ["Baden", "Atlantis", "Furth", "Furth [missing-id]"]);
});

test("v1 link -> v2 hash round trip preserves the trip", () => {
  const parsed = parsePlannerUrlHash("#v1;t=Baden%20(Germany),Lyon;fi=5;fp=100;ll=0-1440");
  assert.ok(parsed);
  const { trip } = resolvePlannerUrlTrip(parsed, DATASET);
  const hash = writePlannerUrlHash({
    plannerState: {
      filterInterest: parsed.filterInterest,
      filterPop: parsed.filterPop,
      popFilterManual: parsed.popFilterManual,
      legMax: parsed.legMax,
      legMin: parsed.legMin,
      searchQuery: parsed.searchQuery,
      trip
    }
  });
  assert.equal(hash, "#v2;t=baden-de-1,lyon-fr-1;fi=5;fp=100;ll=0-1440");
});

test("v2 trip resolution follows city id redirects and still drops unknown ids", () => {
  // "milano-ch-1" was published before a country correction; it is now
  // "milano-it-1". A chain (a -> b -> c) is followed, a redirect to a city
  // that does not exist is dropped.
  const dataset = [...DATASET, city("milano-it-1", "Milano", "Italy")];
  const resolved = resolvePlannerUrlTrip(
    { version: "v2", trip: ["paris-fr-1", "milano-ch-1", "old-chain-1", "dead-end-1", "gone-xx-9"] },
    dataset,
    {
      "milano-ch-1": "milano-it-1",
      "old-chain-1": "mid-chain-1",
      "mid-chain-1": "lyon-fr-1",
      "dead-end-1": "nowhere-xx-1"
    }
  );
  assert.deepEqual(resolved.trip, ["paris-fr-1", "milano-it-1", "lyon-fr-1"]);
  assert.deepEqual(resolved.dropped, ["dead-end-1", "gone-xx-9"]);
  assert.deepEqual(resolved.redirected, {
    "milano-ch-1": "milano-it-1",
    "old-chain-1": "lyon-fr-1"
  });
});

test("v2 trip resolution without a redirect map behaves as before", () => {
  const resolved = resolvePlannerUrlTrip({ version: "v2", trip: ["milano-ch-1"] }, DATASET);
  assert.deepEqual(resolved.trip, []);
  assert.deepEqual(resolved.dropped, ["milano-ch-1"]);
  assert.deepEqual(resolved.redirected, {});
});

// ---- days in city (`d=`) ----------------------------------------------------

test("hashes without d= parse with no days (backward compatible)", () => {
  const parsed = parsePlannerUrlHash("#v2;t=paris-fr-1,lyon-fr-1;fi=5;fp=100;ll=0-1440");
  assert.ok(parsed);
  assert.equal("days" in parsed, false);
  const resolved = resolvePlannerUrlTrip(parsed, DATASET);
  assert.deepEqual(resolved.daysInCity, {});
});

test("d= is positional, clamps, and treats garbage as unset", () => {
  const parsed = parsePlannerUrlHash("#v2;t=paris-fr-1,lyon-fr-1,paris-fr-1;d=3,x,999999");
  assert.deepEqual(parsed?.days, [3, 0, 365]);
  const resolved = resolvePlannerUrlTrip(parsed!, DATASET);
  // The first stay in a repeated city wins.
  assert.deepEqual(resolved.daysInCity, { "paris-fr-1": 3 });
});

test("negative and fractional d= values are sanitized", () => {
  const parsed = parsePlannerUrlHash("#v2;t=a,b,c;d=-2,2.9,");
  assert.deepEqual(parsed?.days, [0, 2, 0]);
});

test("writePlannerUrlHash writes d= only when a stay is set and trims trailing zeros", () => {
  const base = {
    filterInterest: 5,
    filterPop: 100,
    popFilterManual: false,
    legMax: 1440,
    legMin: 0,
    searchQuery: "",
    trip: ["paris-fr-1", "lyon-fr-1", "baden-de-1"]
  };
  assert.doesNotMatch(writePlannerUrlHash({ plannerState: base }), /;d=/);
  assert.doesNotMatch(
    writePlannerUrlHash({ plannerState: { ...base, daysInCity: { "paris-fr-1": 0 } } }),
    /;d=/
  );
  const hash = writePlannerUrlHash({
    plannerState: { ...base, daysInCity: { "lyon-fr-1": 2 } }
  });
  assert.equal(hash, "#v2;t=paris-fr-1,lyon-fr-1,baden-de-1;d=0,2;fi=5;fp=100;ll=0-1440");
});

test("d= follows a city id redirect to the current id", () => {
  const dataset = [...DATASET, city("milano-it-1", "Milano", "Italy")];
  const parsed = parsePlannerUrlHash("#v2;t=paris-fr-1,milano-ch-1;d=0,4");
  const resolved = resolvePlannerUrlTrip(parsed!, dataset, { "milano-ch-1": "milano-it-1" });
  assert.deepEqual(resolved.trip, ["paris-fr-1", "milano-it-1"]);
  assert.deepEqual(resolved.daysInCity, { "milano-it-1": 4 });
});

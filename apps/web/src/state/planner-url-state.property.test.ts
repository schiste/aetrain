import test from "node:test";
import assert from "node:assert/strict";

import fc from "fast-check";

import {
  parsePlannerUrlHash,
  resolvePlannerUrlTrip,
  writePlannerUrlHash,
  type ParsedPlannerUrlState,
  type PlannerUrlMapView
} from "./planner-url-state.ts";
import type { PlannerCity } from "../types/planner-dataset.ts";

// Property-based coverage for the URL codec. Phase 4 deliverable.
// The fixture-based tests in planner-url-state.test.ts assert exact wire
// shapes; these properties cover the algebraic invariants that fixtures
// cannot enumerate (round-trip stability across the input space, parser
// robustness against arbitrary noise, and the URL-safety invariants the
// hash is required to maintain).

interface PlannerStateInput {
  trip: string[];
  daysInCity: Record<string, number>;
  filterInterest: number;
  filterPop: number;
  popFilterManual: boolean;
  legMin: number;
  legMax: number;
  searchQuery: string;
}

// Trip entries are canonical city ids ([a-z0-9-]). Empty strings never occur
// because the parser drops empty trip tokens by design.
const cityIdArb: fc.Arbitrary<string> = fc.stringMatching(/^[a-z0-9][a-z0-9-]{0,30}$/);

// Legacy (v1) display names. The codec uses ; , = # as structural separators
// in the hash format, so generated names avoid them. Letters only, so the
// names cannot collide with the " (Country)" / " [id]" suffix grammar.
const cityNameArb: fc.Arbitrary<string> = fc
  .stringMatching(/^[A-Za-z][A-Za-z ]{0,30}[A-Za-z]$/)
  .filter((value) => value.trim().length > 0);

const tripArb: fc.Arbitrary<string[]> = fc.array(cityIdArb, {
  minLength: 0,
  maxLength: 8
});

const legRangeArb: fc.Arbitrary<{ legMin: number; legMax: number }> = fc
  .tuple(fc.integer({ min: 0, max: 1440 }), fc.integer({ min: 0, max: 1440 }))
  .map(([a, b]) => ({
    legMin: Math.min(a, b),
    legMax: Math.max(a, b)
  }));

const searchQueryArb: fc.Arbitrary<string> = fc.oneof(
  fc.constant(""),
  fc
    .stringMatching(/^[A-Za-z0-9 .'-]{1,16}$/)
    .map((value) => value.trim())
);

// Days in city, keyed by id. Ids come from a small pool so trips repeat
// cities (the wire format is positional, the store keyed by id).
const daysValueArb = fc.oneof(fc.constant(0), fc.integer({ min: 1, max: 365 }));

const plannerStateArb: fc.Arbitrary<PlannerStateInput> = fc
  .record({
    trip: tripArb,
    days: fc.array(daysValueArb, { minLength: 8, maxLength: 8 }),
    filterInterest: fc.integer({ min: 1, max: 10 }),
    filterPop: fc.integer({ min: 0, max: 1000 }),
    popFilterManual: fc.boolean(),
    legRange: legRangeArb,
    searchQuery: searchQueryArb
  })
  .map(({ trip, days, filterInterest, filterPop, popFilterManual, legRange, searchQuery }) => ({
    trip,
    daysInCity: Object.fromEntries(
      trip.flatMap((id, index) => ((days[index] ?? 0) > 0 ? [[id, days[index] as number]] : []))
    ),
    filterInterest,
    filterPop,
    popFilterManual,
    legMin: legRange.legMin,
    legMax: legRange.legMax,
    searchQuery
  }));

function normalizeZero(value: number): number {
  // Object.is(-0, 0) is false, and toFixed("-0") yields "-0" which the
  // parser then deserialises as -0. Snap to +0 so deepEqual succeeds and
  // the property reflects the intended invariant rather than IEEE-754
  // signed-zero noise.
  return value === 0 ? 0 : value;
}

const mapViewArb: fc.Arbitrary<PlannerUrlMapView | null> = fc.option(
  fc.record({
    zoom: fc
      .double({
        min: 3,
        max: 15,
        noNaN: true,
        noDefaultInfinity: true
      })
      // The codec rounds zoom to 3 decimal places on write. Snap here so
      // round-trip equivalence is exact rather than near-exact.
      .map((value) => normalizeZero(Math.round(value * 1000) / 1000)),
    lat: fc
      .double({ min: -85, max: 85, noNaN: true, noDefaultInfinity: true })
      .map((value) => normalizeZero(Math.round(value * 10000) / 10000)),
    lon: fc
      .double({
        min: -180,
        max: 180,
        noNaN: true,
        noDefaultInfinity: true
      })
      .map((value) => normalizeZero(Math.round(value * 10000) / 10000))
  }),
  { nil: null }
);

interface CodecInput {
  plannerState: PlannerStateInput;
  mapView: PlannerUrlMapView | null;
}

const codecInputArb: fc.Arbitrary<CodecInput> = fc.record({
  plannerState: plannerStateArb,
  mapView: mapViewArb
});

function expectedParse(input: CodecInput): ParsedPlannerUrlState {
  // The parser drops the searchQuery write when the planner state's
  // searchQuery is whitespace-only. Mirror that here so the equivalence
  // check stays exact.
  const trimmed = input.plannerState.searchQuery.trim();
  const days = input.plannerState.trip.map((id) => input.plannerState.daysInCity[id] ?? 0);
  while (days.length > 0 && days[days.length - 1] === 0) {
    days.pop();
  }
  return {
    version: "v2",
    trip: [...input.plannerState.trip],
    // `days` is only present when at least one stay is set.
    ...(days.length > 0 ? { days } : {}),
    filterInterest: input.plannerState.filterInterest,
    filterPop: input.plannerState.filterPop,
    popFilterManual: input.plannerState.popFilterManual,
    legMin: input.plannerState.legMin,
    legMax: input.plannerState.legMax,
    searchQuery: trimmed,
    // fast-check sometimes returns null-prototype records. Re-wrap with a
    // plain object literal so deepEqual's prototype check passes against
    // the parser's own plain-object output.
    mapView: input.mapView
      ? { zoom: input.mapView.zoom, lat: input.mapView.lat, lon: input.mapView.lon }
      : null
  };
}

test("parse(write(state)) is semantically equivalent to the input", () => {
  fc.assert(
    fc.property(codecInputArb, (input) => {
      const hash = writePlannerUrlHash(input);
      const parsed = parsePlannerUrlHash(hash);
      assert.ok(parsed, "parser must accept its own output");
      assert.deepEqual(parsed, expectedParse(input));
    })
  );
});

test("write(parse(write(state))) === write(state) (idempotent on second pass)", () => {
  fc.assert(
    fc.property(codecInputArb, (input) => {
      const firstWrite = writePlannerUrlHash(input);
      const parsed = parsePlannerUrlHash(firstWrite);
      assert.ok(parsed);
      const secondWrite = writePlannerUrlHash({
        plannerState: {
          trip: parsed.trip,
          daysInCity: resolvePlannerUrlTrip(
            parsed,
            parsed.trip.map((id) => ({
              id,
              name: id,
              country: "Testland",
              lat: 0,
              lon: 0,
              pop: 1,
              interest: 5
            }))
          ).daysInCity,
          filterInterest: parsed.filterInterest,
          filterPop: parsed.filterPop,
          popFilterManual: parsed.popFilterManual,
          legMin: parsed.legMin,
          legMax: parsed.legMax,
          searchQuery: parsed.searchQuery
        },
        mapView: parsed.mapView
      });
      assert.equal(secondWrite, firstWrite);
    })
  );
});

test("parsePlannerUrlHash never throws on arbitrary string input", () => {
  fc.assert(
    fc.property(fc.string(), (raw) => {
      // The parser should swallow malformed bytes and either return null
      // or a best-effort partial state. We only assert that it does not
      // raise — silent fallback is the documented contract.
      let didThrow = false;
      try {
        parsePlannerUrlHash(raw);
      } catch {
        didThrow = true;
      }
      assert.equal(didThrow, false);
    })
  );
});

test("parsePlannerUrlHash tolerates null/undefined/non-string inputs", () => {
  // Spot-check the documented edges that fc.string() will not reach. The
  // production caller passes window.location.hash which can be falsy.
  assert.equal(parsePlannerUrlHash(null), null);
  assert.equal(parsePlannerUrlHash(undefined), null);
  assert.equal(parsePlannerUrlHash(""), null);
  assert.equal(parsePlannerUrlHash("#"), null);
});

test("writePlannerUrlHash output is URL-safe (no \\n, \\r, or unencoded &)", () => {
  fc.assert(
    fc.property(codecInputArb, (input) => {
      const hash = writePlannerUrlHash(input);
      assert.equal(hash.includes("\n"), false, "hash must not contain newline");
      assert.equal(hash.includes("\r"), false, "hash must not contain CR");
      // Unencoded `&` would split a hash if it were ever appended to a
      // query string. The codec uses `;` as its primary separator and
      // percent-encodes user input, so & must never appear raw.
      assert.equal(hash.includes("&"), false, "hash must not contain raw &");
      assert.ok(hash.startsWith("#v2;"), "writer must always emit v2");
    })
  );
});

// ---- v1 -> v2 migration -----------------------------------------------------

interface CityUniverse {
  cities: PlannerCity[];
}

// A dataset of unique ids; names unique, except for explicit duplicate-base
// groups disambiguated like the legacy adapter ("Base (Country)").
const universeArb: fc.Arbitrary<CityUniverse> = fc
  .uniqueArray(
    fc.record({
      id: cityIdArb,
      name: cityNameArb
    }),
    { minLength: 1, maxLength: 12, selector: (entry) => entry.id }
  )
  .map((entries) => {
    const used = new Set<string>();
    const cities: PlannerCity[] = [];
    for (const entry of entries) {
      let name = entry.name;
      if (used.has(name)) {
        name = `${entry.name} (Testland)`;
      }
      if (used.has(name)) {
        name = `${entry.name} [${entry.id}]`;
      }
      used.add(name);
      cities.push({
        id: entry.id,
        name,
        country: "Testland",
        lat: 0,
        lon: 0,
        pop: 1,
        interest: 5
      });
    }
    return { cities };
  });

function legacyHash(names: string[]): string {
  return `#v1;t=${names.map((name) => encodeURIComponent(name)).join(",")};fi=5;fp=100;ll=0-1440`;
}

test("v1 names (as the legacy adapter produced them) migrate to ids, and re-writing yields a stable v2", () => {
  fc.assert(
    fc.property(
      universeArb,
      fc.array(fc.nat(), { minLength: 0, maxLength: 6 }),
      ({ cities }, picks) => {
        const chosen = picks.map((pick) => cities[pick % cities.length]!);
        const parsed = parsePlannerUrlHash(legacyHash(chosen.map((city) => city.name)));
        assert.ok(parsed);
        assert.equal(parsed.version, "v1");

        const resolved = resolvePlannerUrlTrip(parsed, cities);
        assert.equal(resolved.migrated, true);
        assert.deepEqual(resolved.dropped, []);
        assert.deepEqual(resolved.trip, chosen.map((city) => city.id));

        // The migrated state, once written, parses back as the same ids.
        const rewritten = writePlannerUrlHash({
          plannerState: {
            trip: resolved.trip,
            filterInterest: parsed.filterInterest,
            filterPop: parsed.filterPop,
            popFilterManual: parsed.popFilterManual,
            legMin: parsed.legMin,
            legMax: parsed.legMax,
            searchQuery: parsed.searchQuery
          },
          mapView: parsed.mapView
        });
        const reparsed = parsePlannerUrlHash(rewritten);
        assert.ok(reparsed);
        assert.equal(reparsed.version, "v2");
        assert.deepEqual(resolvePlannerUrlTrip(reparsed, cities).trip, resolved.trip);
      }
    )
  );
});

test("resolvePlannerUrlTrip only ever returns ids present in the dataset", () => {
  fc.assert(
    fc.property(
      universeArb,
      fc.array(fc.oneof(cityIdArb, cityNameArb), { maxLength: 8 }),
      fc.constantFrom("v1", "v2"),
      ({ cities }, tokens, version) => {
        const known = new Set(cities.map((city) => city.id));
        const resolved = resolvePlannerUrlTrip({ version, trip: tokens }, cities);
        for (const id of resolved.trip) {
          assert.ok(known.has(id), `unexpected id ${id}`);
        }
        assert.equal(resolved.trip.length + resolved.dropped.length, tokens.length);
      }
    )
  );
});

// ---- days in city (`d=`) ----------------------------------------------------

test("parse never yields out-of-range days, whatever the d= segment holds", () => {
  fc.assert(
    fc.property(fc.array(fc.string({ maxLength: 8 }), { maxLength: 10 }), (tokens) => {
      const parsed = parsePlannerUrlHash(`#v2;t=a,b;d=${tokens.map(encodeURIComponent).join(",")}`);
      assert.ok(parsed);
      for (const days of parsed.days ?? []) {
        assert.ok(Number.isInteger(days) && days >= 0 && days <= 365, `bad days ${days}`);
      }
    })
  );
});

test("days resolve to ids by raw position, even when an earlier city is dropped", () => {
  fc.assert(
    fc.property(fc.array(daysValueArb, { minLength: 3, maxLength: 3 }), (days) => {
      const cities: PlannerCity[] = ["a-1", "c-1"].map((id) => ({
        id,
        name: id,
        country: "Testland",
        lat: 0,
        lon: 0,
        pop: 1,
        interest: 5
      }));
      const parsed = parsePlannerUrlHash(`#v2;t=a-1,gone-1,c-1;d=${days.join(",")}`);
      assert.ok(parsed);
      const resolved = resolvePlannerUrlTrip(parsed, cities);
      assert.deepEqual(resolved.trip, ["a-1", "c-1"]);
      assert.equal(resolved.daysInCity["a-1"] ?? 0, days[0]);
      assert.equal(resolved.daysInCity["c-1"] ?? 0, days[2]);
    })
  );
});

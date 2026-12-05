import test from "node:test";
import assert from "node:assert/strict";

import { createPlannerModel, searchCities } from "./planner-core.ts";
import {
  PARITY_CITIES,
  PARITY_EXPECTED,
  PARITY_ROUTE_PAIRS
} from "./planner-parity-fixture.ts";
import { makeUndirectedRouteKey } from "../data/route-keys.ts";
import type { PlannerCity } from "../types/planner-dataset.ts";

const cities = PARITY_CITIES;
const [PARIS, LYON, DIJON, MARSEILLE, AIX, BADEN_DE, BADEN_CH] = cities.map((c) => c.id) as [
  string, string, string, string, string, string, string
];

const routeData = {
  [makeUndirectedRouteKey(PARIS, LYON)]: 120,
  [makeUndirectedRouteKey(PARIS, DIJON)]: 95,
  [makeUndirectedRouteKey(DIJON, LYON)]: 70,
  [makeUndirectedRouteKey(LYON, MARSEILLE)]: 105,
  [makeUndirectedRouteKey(MARSEILLE, AIX)]: 15
};

function build(): ReturnType<typeof createPlannerModel> {
  return createPlannerModel(cities, {}, { routePairs: PARITY_ROUTE_PAIRS });
}

test("parity fixture: fastest paths by id", () => {
  const model = build();
  const route = model.dijkstra(PARIS, MARSEILLE);
  assert.equal(route?.time, PARITY_EXPECTED.parisToMarseille.time);
  assert.deepEqual(route?.path, PARITY_EXPECTED.parisToMarseille.path);

  const toAix = model.dijkstra(PARIS, AIX);
  assert.equal(toAix?.time, PARITY_EXPECTED.parisToAix.time);
  assert.deepEqual(toAix?.path, PARITY_EXPECTED.parisToAix.path);

  const badens = model.dijkstra(BADEN_DE, BADEN_CH);
  assert.equal(badens?.time, PARITY_EXPECTED.badenDeToBadenCh.time);
  assert.deepEqual(badens?.path, PARITY_EXPECTED.badenDeToBadenCh.path);
});

test("parity fixture: reachable distances are keyed by id and omit unreachable cities", () => {
  const distances = build().dijkstraAll(PARIS);
  assert.deepEqual(distances, PARITY_EXPECTED.distancesFromParis);
});

test("parity fixture: search returns cities with ids in rank order", () => {
  const model = build();
  assert.deepEqual(model.searchCities("baden", 10).map((c) => c.id), PARITY_EXPECTED.searchBaden);
  assert.deepEqual(
    model.searchCities("zurich", 10).map((c) => c.id),
    PARITY_EXPECTED.searchZurichDiacritics
  );
  assert.deepEqual(
    model.searchCities("france", 3).map((c) => c.id),
    PARITY_EXPECTED.searchFrance
  );
});

test("parity fixture: interesting-stop suggestions are keyed by id", () => {
  const plan = build().deriveTripPlan([PARIS, MARSEILLE]);
  assert.deepEqual(
    plan.suggestions.map(({ id, afterStop, detourMin }) => ({ id, afterStop, detourMin })),
    PARITY_EXPECTED.suggestionsParisMarseille
  );
  assert.equal(plan.suggestions[0]?.city.name, "Lyon");
});

test("same id routes to itself only when the id is known", () => {
  const model = build();
  assert.deepEqual(model.dijkstra(PARIS, PARIS)?.path, [PARIS]);
  assert.equal(model.dijkstra(PARIS, PARIS)?.time, 0);
  assert.equal(model.dijkstra("nope", "nope"), null);
  assert.equal(model.dijkstra(PARIS, "nope"), null);
  assert.deepEqual(model.dijkstraAll("nope"), {});
  // Display names are not ids.
  assert.equal(model.dijkstra("Paris", "Lyon"), null);
});

test("disconnected cities have no route", () => {
  const model = build();
  assert.equal(model.dijkstra(PARIS, "island-is-ii99"), null);
});

test("duplicate city ids are rejected at construction", () => {
  const dupe: PlannerCity[] = [...cities, { ...cities[0]!, name: "Paris Again" }];
  assert.throws(() => createPlannerModel(dupe, {}, {}), /duplicate city id: paris-fr-aa11/);
});

test("non-finite coordinates are rejected at construction", () => {
  const bad: PlannerCity[] = [{ ...cities[0]!, lat: Number.NaN }];
  assert.throws(() => createPlannerModel(bad, {}, {}), /non-finite/);
});

test("unknown route endpoints are reported as invalid, not routed", () => {
  const model = createPlannerModel(cities, {}, {
    routePairs: [
      { from: PARIS, to: LYON, minutes: 120 },
      { from: PARIS, to: "nope", minutes: 5 },
      { from: PARIS, to: PARIS, minutes: 0 }
    ]
  });
  assert.deepEqual(model.invalidRouteKeys, ["paris-fr-aa11|nope", "paris-fr-aa11|paris-fr-aa11"]);
  assert.equal(model.edges.length, 1);
});

test("createPlannerModel builds fastest path from legacy routeData keys", () => {
  const model = createPlannerModel(cities, routeData);
  const route = model.dijkstra(PARIS, MARSEILLE);

  assert.deepEqual(route!.path, [PARIS, LYON, MARSEILLE]);
  assert.equal(route!.time, 225);
  assert.deepEqual(route!.geometry, [
    { lat: 48.8566, lon: 2.3522 },
    { lat: 45.764, lon: 4.8357 },
    { lat: 43.2965, lon: 5.3698 }
  ]);
});

test("malformed routeData keys are collected as invalid", () => {
  const model = createPlannerModel(cities, { "Paris-Lyon": 120, [`${PARIS}|${LYON}`]: 120 });
  assert.deepEqual(model.invalidRouteKeys, ["Paris-Lyon"]);
  assert.equal(model.edges.length, 1);
});

test("searchCities normalizes diacritics and ranking", () => {
  const results = searchCities(cities, { limit: 3, query: "provence" });
  assert.equal(results.length, 1);
  assert.equal(results[0]!.id, AIX);
});

test("createPlannerModel accepts prepared route pairs, geometry and search index", () => {
  const preparedSearchIndex = cities.map((city, cityIndex) => ({
    cityIndex,
    cityNameNormalized: city.name.toLowerCase(),
    countryNormalized: city.country.toLowerCase(),
    searchText: `${city.name.toLowerCase()} ${city.country.toLowerCase()}`
  }));
  const model = createPlannerModel(cities, {}, {
    routePairs: [
      {
        from: PARIS,
        geometry: [
          { lat: 48.8566, lon: 2.3522 },
          { lat: 47.8, lon: 3.4 },
          { lat: 45.764, lon: 4.8357 }
        ],
        minutes: 120,
        to: LYON
      },
      { from: PARIS, minutes: 95, to: DIJON },
      { from: DIJON, minutes: 70, to: LYON },
      { from: LYON, minutes: 105, to: MARSEILLE },
      { from: MARSEILLE, minutes: 15, to: AIX }
    ],
    searchIndex: preparedSearchIndex
  });

  assert.equal(model.dijkstra(PARIS, AIX)?.time, 240);
  assert.deepEqual(model.searchCities("aix", 1).map((city) => city.id), [AIX]);
  assert.deepEqual(model.dijkstra(PARIS, LYON)?.geometry, [
    { lat: 48.8566, lon: 2.3522 },
    { lat: 47.8, lon: 3.4 },
    { lat: 45.764, lon: 4.8357 }
  ]);
});

test("augmentGeometry merges id-keyed raw geometry onto matching edges", () => {
  const model = createPlannerModel(cities, {}, {
    routePairs: [{ from: PARIS, to: LYON, minutes: 120, isStubGeometry: true }]
  });
  const touched = model.augmentGeometry({
    geometries: [
      {
        from_city_id: LYON,
        to_city_id: PARIS,
        source: "gtfs_shape_segment",
        points: [
          { lat_e5: 4_576_400, lon_e5: 483_570 },
          { lat_e5: 4_700_000, lon_e5: 300_000 },
          { lat_e5: 4_885_660, lon_e5: 235_220 }
        ]
      }
    ]
  });
  assert.equal(touched.length, 1);
  assert.equal(touched[0]!.isStubGeometry, false);
  assert.equal(touched[0]!.geometry?.[0]?.lat, 48.8566);
  assert.equal(model.dijkstra(PARIS, LYON)?.geometry?.length, 3);
});

// Alias search (exonyms) with the same ranking rule as the Rust engine.
// Mirrors `search_cities_matches_aliases_diacritic_folded` and
// `search_cities_ranks_exact_then_prefix_then_substring` in
// aetrain-routing/src/planner.rs.
test("searchCities matches diacritic-folded aliases and ranks exact/prefix first", () => {
  const raw = [
    { id: "wien-at", name: "Wien", country: "AT", pop: 1_900_000, interest: 9, aliases: ["Vienna"] },
    { id: "geneve-ch", name: "Genève", country: "CH", pop: 200_000, interest: 7, aliases: ["Geneva", "Genf"] },
    { id: "munchen-de", name: "München", country: "DE", pop: 1_500_000, interest: 9, aliases: ["Munich"] },
    { id: "romanshorn-ch", name: "Romanshorn", country: "CH", pop: 11_000, interest: 3, aliases: [] as string[] },
    { id: "rome-junction", name: "Rome Junction", country: "XX", pop: 1_000, interest: 1, aliases: [] as string[] },
    { id: "roma-it", name: "Roma", country: "IT", pop: 2_800_000, interest: 9, aliases: ["Rome"] }
  ];
  const fold = (value: string) =>
    value.normalize("NFKD").replaceAll(/\p{Diacritic}/gu, "").toLowerCase().trim();
  const plannerCities: PlannerCity[] = raw.map((city, index) => ({
    id: city.id,
    name: city.name,
    lat: 40 + index,
    lon: 10 + index,
    country: city.country,
    pop: city.pop,
    interest: city.interest
  }));
  const searchIndex = raw.map((city, cityIndex) => {
    const aliasesNormalized = city.aliases.map(fold);
    return {
      cityIndex,
      cityNameNormalized: fold(city.name),
      countryNormalized: fold(city.country),
      aliasesNormalized,
      searchText: `${fold(city.name)} ${fold(city.country)} ${aliasesNormalized.join(" ")}`
    };
  });
  const model = createPlannerModel(plannerCities, {}, { searchIndex });
  const ids = (query: string) => model.searchCities(query, 10).map((city) => city.id);

  assert.equal(ids("vienna")[0], "wien-at");
  assert.equal(ids("Geneva")[0], "geneve-ch");
  assert.equal(ids("genf")[0], "geneve-ch");
  assert.equal(ids("munich")[0], "munchen-de");
  assert.equal(ids("MÜNCHEN")[0], "munchen-de");
  // Exact alias (Roma/Rome) before the "Rome Junction" prefix hit; Romanshorn
  // never matches "rome".
  assert.deepEqual(ids("rome"), ["roma-it", "rome-junction"]);
  // Prefix/exact ranks beat substring-only matches.
  assert.equal(ids("rom")[0], "roma-it");
  assert.ok(ids("rom").includes("romanshorn-ch"));
});

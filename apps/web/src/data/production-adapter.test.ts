import test from "node:test";
import assert from "node:assert/strict";

import { buildProductionPlannerData } from "./production-adapter.ts";

test("buildProductionPlannerData carries decoded route geometry into planner artifacts", () => {
  const dataset = buildProductionPlannerData({
    meta: {
      dataset_version: "test-version",
      generated_at: "2026-05-08T18:00:00Z",
      schema_version: 1
    },
    rawCities: [
      {
        city_id: "paris-fr",
        country_code: "FR",
        display_name: "Paris",
        interest_score: 9,
        location: { lat: 48.8566, lon: 2.3522 },
        population: 2_100_000
      },
      {
        aliases: ["Avignon Centre", "Avignon TGV"],
        city_id: "lyon-fr",
        country_code: "FR",
        display_name: "Lyon",
        interest_score: 8,
        location: { lat: 45.764, lon: 4.8357 },
        population: 515_000
      }
    ],
    rawEdges: [
      {
        duration_min: 120,
        from_city_id: "paris-fr",
        to_city_id: "lyon-fr"
      }
    ],
    rawEdgeGeometries: {
      geometries: [
        {
          from_city_id: "paris-fr",
          points: [
            { lat_e5: 4_885_660, lon_e5: 235_220 },
            { lat_e5: 4_830_000, lon_e5: 290_000 },
            { lat_e5: 4_576_400, lon_e5: 483_570 }
          ],
          source: "gtfs_shape_segment",
          to_city_id: "lyon-fr"
        }
      ]
    }
  });

  assert.equal(dataset.plannerArtifacts!.routePairs!.length, 1);
  assert.deepEqual(dataset.plannerArtifacts!.routePairs![0]!.geometry, [
    { lat: 48.8566, lon: 2.3522 },
    { lat: 48.3, lon: 2.9 },
    { lat: 45.764, lon: 4.8357 }
  ]);
  assert.match(dataset.plannerArtifacts!.searchIndex![1]!.searchText, /avignon centre/);
});

test("buildProductionPlannerData uses rail map locations for markers and omits synthetic chords", () => {
  const dataset = buildProductionPlannerData({
    meta: {
      dataset_version: "test-version",
      generated_at: "2026-05-08T18:00:00Z",
      schema_version: 1
    },
    rawCities: [
      {
        city_id: "paris-fr",
        country_code: "FR",
        display_name: "Paris",
        interest_score: 9,
        location: { lat: 48.8566, lon: 2.3522 },
        map_location: { lat: 48.8801, lon: 2.3546 },
        population: 2_100_000
      },
      {
        city_id: "lyon-fr",
        country_code: "FR",
        display_name: "Lyon",
        interest_score: 8,
        location: { lat: 45.764, lon: 4.8357 },
        map_location: { lat: 45.7606, lon: 4.8594 },
        population: 515_000
      }
    ],
    rawEdges: [
      {
        duration_min: 120,
        from_city_id: "paris-fr",
        to_city_id: "lyon-fr"
      }
    ],
    rawEdgeGeometries: {
      geometries: []
    },
    rawStations: {
      stations: [
        {
          city_index: 0,
          display_name: "Paris Montparnasse",
          lat_e5: 4_884_055,
          lon_e5: 232_080,
          rail_anchor_lat_e5: 4_884_060,
          rail_anchor_lon_e5: 232_100,
          station_id: "station-uic-87391003",
          station_kind: "mainline_rail",
          station_scope: "customer_station",
          station_complex_id: "complex-paris-montparnasse",
          wikidata_qid: "Q3094940",
          uic_code: "87391003",
          prominence: 900
        }
      ]
    }
  });

  assert.equal(dataset.cities[0]!.lat, 48.8801);
  assert.equal(dataset.cities[0]!.lon, 2.3546);
  assert.deepEqual(dataset.stations, [
    {
      cityId: "paris-fr",
      cityIndex: 0,
      cityName: "Paris",
      lat: 48.84055,
      lon: 2.3208,
      name: "Paris Montparnasse",
      railAnchorLat: 48.8406,
      railAnchorLon: 2.321,
      stationId: "station-uic-87391003",
      stationKind: "mainline_rail",
      stationScope: "customer_station",
      stationComplexId: "complex-paris-montparnasse",
      wikidataQid: "Q3094940",
      uicCode: "87391003",
      prominence: 900
    }
  ]);
  assert.equal(dataset.plannerArtifacts!.routePairs![0]!.geometry, undefined);
  assert.equal(dataset.plannerArtifacts!.routePairs![0]!.isStubGeometry, true);
});

function rawCity(id: string, name: string, country: string) {
  return {
    city_id: id,
    country_code: country,
    display_name: name,
    interest_score: 5,
    location: { lat: 47, lon: 8 },
    population: 10_000
  };
}

const META = { dataset_version: "t", generated_at: "2026-01-01T00:00:00Z", schema_version: 1 };

test("buildProductionPlannerData keys cities, route pairs and route data by canonical id", () => {
  const dataset = buildProductionPlannerData({
    meta: META,
    rawCities: [
      rawCity("baden-de-aa", "Baden", "DE"),
      rawCity("baden-ch-bb", "Baden", "CH"),
      rawCity("zurich-ch-cc", "Zürich", "CH")
    ],
    rawEdges: [
      { duration_min: 25, from_city_id: "baden-ch-bb", to_city_id: "zurich-ch-cc" },
      { duration_min: 99, from_city_id: "zurich-ch-cc", to_city_id: "ghost-xx-00" }
    ],
    rawEdgeGeometries: { geometries: [] }
  });

  assert.deepEqual(dataset.cities.map((c) => c.id), ["baden-de-aa", "baden-ch-bb", "zurich-ch-cc"]);
  // Names stay display-only and disambiguated.
  assert.deepEqual(dataset.cities.map((c) => c.name), [
    "Baden (Germany)",
    "Baden (Switzerland)",
    "Zürich"
  ]);
  // Edges to unknown cities are skipped; the rest are id-keyed.
  assert.deepEqual(
    dataset.plannerArtifacts!.routePairs!.map((p) => [p.from, p.to, p.minutes]),
    [["baden-ch-bb", "zurich-ch-cc", 25]]
  );
  assert.deepEqual(dataset.routeData, { "baden-ch-bb|zurich-ch-cc": 25 });
});

test("adding a same-named city renames display names but never ids", () => {
  const base = { meta: META, rawEdges: [], rawEdgeGeometries: { geometries: [] } };
  const before = buildProductionPlannerData({
    ...base,
    rawCities: [rawCity("baden-de-aa", "Baden", "DE")]
  });
  const after = buildProductionPlannerData({
    ...base,
    rawCities: [rawCity("baden-de-aa", "Baden", "DE"), rawCity("baden-ch-bb", "Baden", "CH")]
  });
  assert.equal(before.cities[0]!.name, "Baden");
  assert.equal(after.cities[0]!.name, "Baden (Germany)");
  assert.equal(before.cities[0]!.id, after.cities[0]!.id);
});

test("buildProductionPlannerData rejects duplicate city ids", () => {
  assert.throws(
    () =>
      buildProductionPlannerData({
        meta: META,
        rawCities: [rawCity("dup-aa", "A", "FR"), rawCity("dup-aa", "B", "FR")],
        rawEdges: [],
        rawEdgeGeometries: { geometries: [] }
      }),
    /duplicates an earlier city/
  );
});

test("buildProductionPlannerData flags derived population and interest values", () => {
  const dataset = buildProductionPlannerData({
    meta: { dataset_version: "v", generated_at: "2026-05-08T18:00:00Z", schema_version: 1 },
    rawCities: [
      {
        city_id: "paris-fr",
        country_code: "FR",
        display_name: "Paris",
        interest_score: 9,
        location: { lat: 48.8566, lon: 2.3522 },
        population: 2_100_000
      },
      {
        city_id: "lyon-fr",
        country_code: "FR",
        display_name: "Lyon",
        location: { lat: 45.764, lon: 4.8357 }
      }
    ],
    rawEdges: [{ duration_min: 120, from_city_id: "paris-fr", to_city_id: "lyon-fr" }],
    rawEdgeGeometries: { geometries: [] }
  });
  const paris = dataset.cities.find((city) => city.id === "paris-fr")!;
  const lyon = dataset.cities.find((city) => city.id === "lyon-fr")!;
  assert.equal(paris.popDerived, false);
  assert.equal(paris.interestDerived, false);
  assert.equal(lyon.popDerived, true);
  assert.equal(lyon.interestDerived, true);
});

test("homonyms keep readable unique labels and Wikimedia evidence follows the city ID", () => {
  const bundle = {
    meta: { dataset_version: "test", generated_at: "2026-05-08T18:00:00Z", schema_version: 1 },
    rawCities: ["baden-secret1", "baden-secret2", "vienna"].map((city_id,i) => ({
      city_id, country_code: "AT", display_name: i === 2 ? "Vienna" : "Baden",
      location: { lat: 48, lon: 16 + i }
    })),
    rawEdges: [{from_city_id:"baden-secret2", to_city_id:"vienna", duration_min:25}],
    rawEdgeGeometries: { geometries: [] }
  };
  const make = () => buildProductionPlannerData(bundle, {
    "baden-secret2": [123, 80, 20, 4, 25, 2]
  }).cities;
  const before = make();
  assert.equal(before[0]!.wiki, null);
  assert.equal(before[1]!.interest, 10);
  assert.equal(before[1]!.interestDerived, false);
  assert.equal(before[1]!.name, "Baden (towards Vienna, Austria)");
  bundle.rawCities.reverse();
  assert.deepEqual(make().reverse(), before);
});

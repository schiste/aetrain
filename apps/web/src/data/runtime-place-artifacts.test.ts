import test from "node:test";
import assert from "node:assert/strict";

import {
  adaptRuntimePlaces,
  fetchRuntimePlaceArtifact,
  type RawRuntimePlace,
  type RawRuntimePlaceRole
} from "./runtime-place-artifacts.ts";

function rawPlace(
  overrides: Partial<RawRuntimePlace> & {
    place_id: string;
    role: RawRuntimePlaceRole;
  }
): RawRuntimePlace {
  return {
    display_name: "Test Place",
    lat_e5: 4_812_345,
    lon_e5: 367_890,
    service_pattern_count: 1,
    ...overrides
  };
}

test("adaptRuntimePlaces decodes e5 fixed-point to degrees", () => {
  const [place] = adaptRuntimePlaces([
    rawPlace({
      place_id: "place-1",
      role: "replacement_bus_stop",
      lat_e5: 4_812_345,
      lon_e5: 367_890
    })
  ]);

  assert.ok(place);
  // e5 → degrees is a divide-by-100_000; assert the exact decoded value, not an
  // approximation, so a stray factor-of-10 regression is caught.
  assert.equal(place.lat, 48.12345);
  assert.equal(place.lon, 3.6789);
});

test("adaptRuntimePlaces passes role and identity fields through", () => {
  const [place] = adaptRuntimePlaces([
    rawPlace({
      place_id: "registry-place-7",
      role: "registry_place",
      display_name: "Marnay-sur-Seine"
    })
  ]);

  assert.ok(place);
  assert.equal(place.placeId, "registry-place-7");
  assert.equal(place.role, "registry_place");
  assert.equal(place.displayName, "Marnay-sur-Seine");
});

test("adaptRuntimePlaces defaults absent optional links to null", () => {
  const [place] = adaptRuntimePlaces([
    rawPlace({ place_id: "place-2", role: "replacement_bus_stop" })
  ]);

  assert.ok(place);
  // The registry-reveal filter keys off linkedCityId == null, so an absent link
  // must normalise to null (not undefined) for that predicate to hold.
  assert.equal(place.linkedCityId, null);
  assert.equal(place.linkedCityIndex, null);
  assert.equal(place.population, null);
});

test("adaptRuntimePlaces preserves a present city link", () => {
  const [place] = adaptRuntimePlaces([
    rawPlace({
      place_id: "place-3",
      role: "registry_place",
      linked_city_id: "city-troyes-fr",
      linked_city_index: 42,
      population: 61_652
    })
  ]);

  assert.ok(place);
  assert.equal(place.linkedCityId, "city-troyes-fr");
  assert.equal(place.linkedCityIndex, 42);
  assert.equal(place.population, 61_652);
});

test("a failed place callback rejects even if another download stalls", { timeout: 2000 }, async () => {
  const error = new Error("apply failed");
  const chunks = [{ file: "early" }, { file: "stalled" }];
  const work = fetchRuntimePlaceArtifact({
    basePaths: ["/data/"],
    fetchOptionalJsonWithFallback: async () => ({ basePath: "/data/", json: { chunks } }),
    fetchJsonFromBasePath: async (_, name) => name === "early" ? [] : new Promise<never>(() => { /* intentionally stalled */ })
  }, {
    manifestFile: "manifest.json",
    onChunk: async () => { throw error; }
  });
  await assert.rejects(work, error);
});

test("invalid coordinates and roles cannot reach a place callback", async () => {
  const place = rawPlace({ place_id: "place", role: "registry_place" });
  let published = 0;
  for (const bad of [{ lat_e5: "0" }, { lon_e5: 19000000 }, { role: "unknown" }, { linked_city_index: -1 }]) {
    await assert.rejects(fetchRuntimePlaceArtifact({
      basePaths: ["/data/"],
      fetchOptionalJsonWithFallback: async () => ({ basePath: "/data/", json: { chunks: [{ file: "a" }] } }),
      fetchJsonFromBasePath: async () => ({ places: [{ ...place, ...bad }] })
    }, { manifestFile: "manifest.json", onChunk: () => { published++; } }), /Invalid runtime place/);
  }
  assert.equal(published, 0);
});

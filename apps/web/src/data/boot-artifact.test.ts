import test from "node:test";
import assert from "node:assert/strict";

import { assertBootArtifact, bootArtifactToRecords, type BootArtifact } from "./boot-artifact.ts";
import { loadPlannerDatasetFromArtifacts, type BootLoaderDeps } from "./boot-loader.ts";
import {
  assertDatasetPointer,
  configuredDataRoot,
  normalizeDataRoot,
  resolveDatasetLocation
} from "./dataset-location.ts";

function sampleBoot(): BootArtifact {
  return {
    version: 1,
    dataset_version: "20260101-000000",
    countries: ["FR", "LU"],
    cities: {
      count: 3,
      id: ["paris-fr", "lyon-fr", "luxembourg-lu"],
      name: ["Paris", "Lyon", "Luxembourg"],
      country: [0, 0, 1],
      lat_e5: [4_885_660, 4_576_400, 4_961_100],
      lon_e5: [235_220, 483_570, 613_000],
      pop: [2_100_000, null, 120_000],
      interest: [10, 7, null],
      station_count: [4, 2, 1],
      aliases: [[0, ["Paname"]]]
    },
    edges: { count: 2, from: [0, 1], to: [1, 2], min: [120, 300] }
  };
}

test("bootArtifactToRecords projects columns back to raw city and edge records", () => {
  const { rawCities, rawEdges } = bootArtifactToRecords(sampleBoot());
  assert.equal(rawCities.length, 3);
  assert.deepEqual(rawCities[0], {
    city_id: "paris-fr",
    display_name: "Paris",
    country_code: "FR",
    location: { lat: 48.8566, lon: 2.3522 },
    map_location: { lat: 48.8566, lon: 2.3522 },
    population: 2_100_000,
    interest_score: 10,
    station_count: 4,
    aliases: ["Paname"]
  });
  assert.equal(rawCities[1]!.population, null);
  assert.equal(rawCities[2]!.interest_score, null);
  assert.equal(rawCities[2]!.country_code, "LU");
  assert.deepEqual(rawCities[1]!.aliases, []);
  assert.deepEqual(rawEdges, [
    { from_city_id: "paris-fr", to_city_id: "lyon-fr", duration_min: 120 },
    { from_city_id: "lyon-fr", to_city_id: "luxembourg-lu", duration_min: 300 }
  ]);
});

test("assertBootArtifact rejects ragged columns and bad versions", () => {
  assertBootArtifact(sampleBoot(), "boot");
  const ragged = sampleBoot();
  ragged.cities.name.pop();
  assert.throws(() => assertBootArtifact(ragged, "boot"), /cities\.name/);
  assert.throws(() => assertBootArtifact({ ...sampleBoot(), version: 9 }, "boot"), /not supported/);
  assert.throws(() => assertBootArtifact(null, "boot"), /object/);
  const badEdge = sampleBoot();
  badEdge.edges.from[0] = 99;
  assert.throws(() => bootArtifactToRecords(badEdge), /unknown city index/);
});

test("loadPlannerDatasetFromArtifacts prefers boot.json and skips cities/edges", async () => {
  const fetched: string[] = [];
  const meta = { schema_version: 1, dataset_version: "20260101-000000" };
  const { dataset, source } = await loadPlannerDatasetFromArtifacts({
    fetchJson: async (name) => {
      fetched.push(name);
      return meta;
    },
    fetchOptionalJson: (async (name: string, assertShape: (json: unknown, context: string) => void) => {
      fetched.push(name);
      if (name === "boot.json") {
        const boot = sampleBoot();
        assertShape(boot, name);
        return { json: boot };
      }
      return null;
    }) as BootLoaderDeps["fetchOptionalJson"]
  });
  assert.equal(source, "boot");
  assert.deepEqual(fetched.sort(), ["boot.json", "city-id-redirects.json", "meta.json", "stations.json"]);
  assert.equal(dataset.cities.length, 3);
  assert.equal(dataset.plannerArtifacts?.routePairs?.length, 2);
  // Population/interest fall back to derived heuristics when null.
  const lyon = dataset.cities.find((city) => city.id === "lyon-fr")!;
  assert.ok(lyon.pop > 0 && lyon.interest > 0);
});

test("loadPlannerDatasetFromArtifacts loads optional redirects for boot and legacy paths", async () => {
  const redirects = {
    schema_version: 1,
    dataset_version: "20260101-000000",
    generated_at: "2026-01-01T00:00:00Z",
    redirects: { "old-fr": "lyon-fr" }
  };
  const optional = (async (name: string, assertShape: (json: unknown, context: string) => void) => {
    if (name === "boot.json") {
      const boot = sampleBoot();
      assertShape(boot, name);
      return { json: boot };
    }
    if (name === "city-id-redirects.json") {
      assertShape(redirects, name);
      return { json: redirects };
    }
    return null;
  }) as BootLoaderDeps["fetchOptionalJson"];
  const { dataset } = await loadPlannerDatasetFromArtifacts({
    fetchJson: async () => ({ schema_version: 1, dataset_version: "20260101-000000" }),
    fetchOptionalJson: optional
  });
  assert.ok(dataset.cityIdRedirects, "redirects must reach the dataset");
  // A malformed redirects artifact is rejected by its validator.
  await assert.rejects(
    loadPlannerDatasetFromArtifacts({
      fetchJson: async () => ({ schema_version: 1, dataset_version: "v" }),
      fetchOptionalJson: (async (name: string, assertShape: (json: unknown, context: string) => void) => {
        if (name === "city-id-redirects.json") {
          const bad = { schema_version: 1, redirects: 5 };
          assertShape(bad, name);
          return { json: bad };
        }
        return null;
      }) as BootLoaderDeps["fetchOptionalJson"]
    })
  );
});

test("loadPlannerDatasetFromArtifacts falls back to cities.json + edges.json", async () => {
  const fetched: string[] = [];
  let release = () => {};
  const stations = new Promise<void>(resolve => { release = resolve; });
  const result = loadPlannerDatasetFromArtifacts({
    fetchJson: async (name) => {
      fetched.push(name);
      if (name === "meta.json") return { schema_version: 1, dataset_version: "v" };
      if (name === "cities.json") {
        return [
          { city_id: "a-fr", display_name: "A", country_code: "FR", location: { lat: 1, lon: 1 } },
          { city_id: "b-fr", display_name: "B", country_code: "FR", location: { lat: 2, lon: 2 } }
        ];
      }
      return [{ from_city_id: "a-fr", to_city_id: "b-fr", duration_min: 10 }];
    },
    fetchOptionalJson: async name => {
      if (name === "stations.json") await stations;
      return null;
    }
  });
  await new Promise(resolve => setImmediate(resolve));
  const pending = [...fetched];
  release();
  const { source, dataset } = await result;
  assert.equal(source, "legacy");
  assert.deepEqual(pending.sort(), ["cities.json", "edges.json", "meta.json"]);
  assert.equal(fetched.length, 3);
  assert.equal(dataset.cities.length, 2);
});

test("dataset location: normalise roots, validate pointers, resolve versioned base", async () => {
  assert.equal(normalizeDataRoot("/data/fixture", "http://x.test"), "http://x.test/data/fixture/");
  assert.equal(normalizeDataRoot("https://r2.example/", "http://x.test"), "https://r2.example/");
  assert.equal(configuredDataRoot(undefined, "http://x.test"), "http://x.test/data/production/");
  assert.equal(configuredDataRoot({ VITE_DATA_BASE_URL: "https://r2.example" }, "http://x.test"), "https://r2.example/");

  assert.throws(() => assertDatasetPointer({ dataset_version: "v", base_path: "../evil/" }, "p"), /relative path/);
  assert.throws(() => assertDatasetPointer({ dataset_version: "v", base_path: "https://evil/" }, "p"), /relative path/);
  assert.throws(() => assertDatasetPointer({ base_path: "datasets/v/" }, "p"), /dataset_version/);

  const requested: string[] = [];
  const resolved = await resolveDatasetLocation("https://r2.example/", async (url) => {
    requested.push(url);
    return {
      status: 200,
      json: { schema_version: 1, dataset_version: "20260525", base_path: "datasets/20260525/" }
    };
  });
  assert.deepEqual(requested, ["https://r2.example/datasets/current.json"]);
  assert.equal(resolved.basePath, "https://r2.example/datasets/20260525/");
  assert.equal(resolved.datasetVersion, "20260525");

  // No pointer (404) = legacy flat directory.
  const legacy = await resolveDatasetLocation("http://x.test/data/production/", async () => ({ status: 404 }));
  assert.equal(legacy.basePath, "http://x.test/data/production/");
  assert.equal(legacy.datasetVersion, null);

  await assert.rejects(resolveDatasetLocation("http://x.test/d/", async () => ({ status: 500 })), /HTTP 500/);
});

test("boot edge itinerary columns expand to raw edge fields and stay optional", () => {
  const boot = sampleBoot();
  boot.service_classes = ["regional", "high_speed", "sleeper"];
  boot.edges.class = [1, 2];
  boot.edges.changes = [0, -1];
  boot.edges.direct = [1, -1];
  boot.edges.night = [1];
  assertBootArtifact(boot, "boot");
  const { rawEdges } = bootArtifactToRecords(boot);
  assert.deepEqual(rawEdges[0], {
    from_city_id: "paris-fr",
    to_city_id: "lyon-fr",
    duration_min: 120,
    service_class: "high_speed",
    change_count_estimate: 0,
    direct: true
  });
  assert.deepEqual(rawEdges[1], {
    from_city_id: "lyon-fr",
    to_city_id: "luxembourg-lu",
    duration_min: 300,
    service_class: "sleeper",
    night: true
  });
  const ragged = sampleBoot();
  ragged.edges.class = [0];
  assert.throws(() => assertBootArtifact(ragged, "boot"));
});

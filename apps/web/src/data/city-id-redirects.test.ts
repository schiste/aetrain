import test from "node:test";
import assert from "node:assert/strict";

import { assertCityIdRedirectsArtifact, resolveCityIdRedirect } from "./city-id-redirects.ts";
import { buildProductionPlannerData } from "./production-adapter.ts";

test("assertCityIdRedirectsArtifact accepts a well-formed artifact", () => {
  assert.doesNotThrow(() =>
    assertCityIdRedirectsArtifact({
      schema_version: 1,
      dataset_version: "v1",
      redirects: { "milano-ch-1": "milano-it-1" }
    })
  );
  assert.doesNotThrow(() => assertCityIdRedirectsArtifact({ schema_version: 1, redirects: {} }));
});

test("assertCityIdRedirectsArtifact rejects malformed artifacts", () => {
  assert.throws(() => assertCityIdRedirectsArtifact(null), /must be an object/);
  assert.throws(() => assertCityIdRedirectsArtifact([]), /must be an object/);
  assert.throws(() => assertCityIdRedirectsArtifact({ schema_version: 1 }), /redirects must be an object/);
  assert.throws(
    () => assertCityIdRedirectsArtifact({ schema_version: 1, redirects: { a: 3 } }),
    /non-empty string/
  );
  assert.throws(
    () => assertCityIdRedirectsArtifact({ schema_version: 1, redirects: { a: "" } }),
    /non-empty string/
  );
});

test("resolveCityIdRedirect follows chains and guards against cycles", () => {
  assert.equal(resolveCityIdRedirect(undefined, "a"), "a");
  assert.equal(resolveCityIdRedirect({}, "a"), "a");
  assert.equal(resolveCityIdRedirect({ a: "b" }, "a"), "b");
  assert.equal(resolveCityIdRedirect({ a: "b", b: "c" }, "a"), "c");
  assert.equal(resolveCityIdRedirect({ a: "b", b: "a" }, "a"), "a");
  // Prototype keys are not redirects.
  assert.equal(resolveCityIdRedirect({}, "constructor"), "constructor");
});

test("buildProductionPlannerData exposes the optional redirects on the dataset", () => {
  const base = {
    meta: { dataset_version: "t", generated_at: "2026-01-01T00:00:00Z", schema_version: 1 },
    rawCities: [
      {
        city_id: "milano-it-1",
        country_code: "IT",
        display_name: "Milano",
        aliases: ["Milan"],
        location: { lat: 45.46, lon: 9.19 },
        population: 1_400_000
      }
    ],
    rawEdges: [],
    rawEdgeGeometries: { geometries: [] }
  };
  const without = buildProductionPlannerData(base);
  assert.equal(without.cityIdRedirects, undefined);

  const withRedirects = buildProductionPlannerData({
    ...base,
    rawCityIdRedirects: { schema_version: 1, redirects: { "milano-ch-1": "milano-it-1" } }
  });
  assert.deepEqual(withRedirects.cityIdRedirects, { "milano-ch-1": "milano-it-1" });
  assert.deepEqual(withRedirects.plannerArtifacts?.searchIndex?.[0]?.aliasesNormalized, ["milan"]);
});

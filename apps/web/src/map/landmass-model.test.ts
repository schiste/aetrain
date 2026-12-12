import test from "node:test";
import assert from "node:assert/strict";

import { readFileSync } from "node:fs";
import { parse } from "smol-toml";
import { countryLabel } from "../data/country-label.ts";
import { borderData } from "../data/landmass-borders.ts";
import { buildLandmassPolygons } from "./landmass-model.ts";

test("buildLandmassPolygons normalizes polygon and multipolygon inputs", () => {
  const polygons = buildLandmassPolygons([
    {
      t: "P",
      c: [[[1, 2], [3, 4], [5, 6]]]
    },
    {
      t: "M",
      c: [
        [[[7, 8], [9, 10], [11, 12]]],
        [[[13, 14], [15, 16], [17, 18]]]
      ]
    }
  ]);

  assert.equal(polygons.length, 3);
  assert.deepEqual(polygons[0]![0]![0]!, { lat: 2, lon: 1 });
  assert.deepEqual(polygons[2]![0]![2]!, { lat: 18, lon: 17 });
});

test("buildLandmassPolygons produces drawable polygons for the bundled landmass dataset", () => {
  const polygons = buildLandmassPolygons(borderData);

  assert.equal(polygons.length > 0, true);
  assert.equal(polygons[0]!.length > 0, true);
  assert.equal(polygons[0]![0]!.length >= 3, true);
  assert.equal(typeof polygons[0]![0]![0]!.lat, "number");
  assert.equal(typeof polygons[0]![0]![0]!.lon, "number");
});

test("every country in the rail inventory has a drawable map outline", () => {
  const inventory = new URL("../../../../data/inventory/europe-rail-onboarding.toml", import.meta.url);
  const { country } = parse(readFileSync(inventory, "utf8")) as { country: { code: string }[] };
  for (const { code } of country) {
    const records = borderData.filter(record => record.n === countryLabel(code));
    assert.ok(buildLandmassPolygons(records).length > 0, code);
  }
});

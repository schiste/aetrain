import test from "node:test";
import assert from "node:assert/strict";

import { computePinnedBoxes } from "./geometry-streaming.ts";

const CITY_MAP = {
  paris: { lat: 48.85, lon: 2.35 },
  dijon: { lat: 47.32, lon: 5.04 },
  lyon: { lat: 45.76, lon: 4.84 }
};

test("computePinnedBoxes pins every hop of the derived segment paths, padded", () => {
  const boxes = computePinnedBoxes(
    {
      trip: ["paris", "lyon"],
      segments: [{ time: 120, path: ["paris", "dijon", "lyon"] }]
    },
    CITY_MAP
  );
  assert.equal(boxes.length, 2);
  const [parisDijon, dijonLyon] = boxes;
  assert.ok(parisDijon!.west < 2.35 && parisDijon!.east > 5.04);
  assert.ok(parisDijon!.south < 47.32 && parisDijon!.north > 48.85);
  assert.ok(dijonLyon!.south < 45.76 && dijonLyon!.north > 47.32);
});

test("computePinnedBoxes falls back to straight trip hops before segments derive", () => {
  const boxes = computePinnedBoxes({ trip: ["paris", "lyon", "unknown"], segments: [null, null] }, CITY_MAP);
  assert.equal(boxes.length, 1, "unknown cities are skipped");
  assert.deepEqual(computePinnedBoxes({ trip: ["paris"], segments: [] }, CITY_MAP), []);
});

import test from "node:test";
import assert from "node:assert/strict";

import {
  buildShareText,
  describeDataset,
  formatCityCount,
  formatDatasetDate,
  summarizeVia
} from "./trip-copy.ts";
import { coveredCountriesOf } from "./coverage.ts";

test("summarizeVia keeps short lists intact", () => {
  assert.deepEqual(summarizeVia([]), { shown: [], hidden: 0, text: "", total: 0 });
  assert.equal(summarizeVia(["Dijon"]).text, "via Dijon");
  assert.equal(summarizeVia(["Dijon", "Basel"]).text, "via Dijon, Basel");
});

test("summarizeVia collapses long lists to a sample plus a count", () => {
  const names = Array.from({ length: 26 }, (_, index) => `S${index + 1}`);
  const result = summarizeVia(names);
  assert.equal(result.total, 26);
  assert.equal(result.shown.length, 2);
  assert.equal(result.hidden, 24);
  assert.equal(result.text, `via ${result.shown.join(", ")} (+24 stops)`);
  for (const shown of result.shown) assert.ok(names.includes(shown));
});

test("summarizeVia singular and ordering", () => {
  const result = summarizeVia(["A", "B", "C"]);
  assert.equal(result.hidden, 1);
  assert.match(result.text, /\(\+1 stop\)$/);
  const indices = result.shown.map((name) => ["A", "B", "C"].indexOf(name));
  assert.deepEqual([...indices].sort((a, b) => a - b), indices);
});

test("describeDataset speaks plain language", () => {
  assert.equal(
    describeDataset({ countryCount: 9, sourceCount: 22, generatedAt: "2026-05-25T16:32:15Z" }),
    "Rail trips across 9 countries · data from 22 sources (May 2026)"
  );
  assert.equal(describeDataset({ countryCount: 1, sourceCount: 0 }), "Rail trips across 1 country");
  assert.equal(formatDatasetDate("not a date"), "");
});

test("formatCityCount reads as a sentence", () => {
  assert.equal(formatCityCount(561), "561 cities shown — adjust filters");
  assert.equal(formatCityCount(1), "1 city shown — adjust filters");
  assert.equal(formatCityCount(0), "No cities shown — adjust filters");
});

test("buildShareText lists legs, totals and the link", () => {
  const cityMap = {
    a: { name: "Paris", country: "France", lat: 48.85, lon: 2.35 },
    b: { name: "Lyon", country: "France", lat: 45.76, lon: 4.84 }
  };
  const text = buildShareText({
    trip: ["a", "b"],
    segments: [{ time: 109 }],
    cityMap,
    url: "https://aetrain.pages.dev/#v2;t=a,b"
  });
  const lines = text.split("\n");
  assert.equal(lines[0], "My rail trip: Paris → Lyon");
  assert.ok(lines.includes("1. Paris, France"));
  assert.ok(lines.includes("2. Lyon, France — 1h49 by train from Paris"));
  assert.match(text, /Total: 2 stops · 1h49 on trains · about \d+ km as the crow flies · 1 country/);
  assert.ok(text.endsWith("Open this trip: https://aetrain.pages.dev/#v2;t=a,b"));
});

test("dataset header is derived from loaded cities, so new countries appear automatically", () => {
  const before = coveredCountriesOf([{ country: "France" }, { country: "Spain" }, { country: "France" }]);
  const after = coveredCountriesOf([{ country: "France" }, { country: "Spain" }, { country: "Poland" }]);
  assert.match(describeDataset({ countryCount: before.length, sourceCount: 3, generatedAt: "2026-12-01T00:00:00Z" }), /^Rail trips across 2 countries · data from 3 sources \(Dec 2026\)$/);
  assert.match(describeDataset({ countryCount: after.length, sourceCount: 3, generatedAt: "2026-12-01T00:00:00Z" }), /across 3 countries/);
});

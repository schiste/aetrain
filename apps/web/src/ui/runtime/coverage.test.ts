import test from "node:test";
import assert from "node:assert/strict";

import {
  coveredCountriesOf,
  explainNoResult,
  formatCountryList,
  KNOWN_EUROPEAN_COUNTRIES
} from "./coverage.ts";

const COVERED = ["Austria", "Belgium", "France", "Germany", "Italy", "Luxembourg", "Netherlands", "Spain", "Switzerland"];

test("a known city of an uncovered country says so", () => {
  const result = explainNoResult("Lisbon", COVERED);
  assert.equal(result.kind, "uncovered-place");
  assert.equal(result.country, "Portugal");
  assert.equal(result.message, "No station found for ‘Lisbon’. Portugal isn’t covered yet.");
});

test("local spellings, case and diacritics are tolerated", () => {
  assert.equal(explainNoResult("  PRAHA ", COVERED).country, "Czechia");
  assert.equal(explainNoResult("Kraków", COVERED).country, "Poland");
  assert.equal(explainNoResult("København", COVERED).country, "Denmark");
});

test("an uncovered country name is explained", () => {
  const result = explainNoResult("portugal", COVERED);
  assert.equal(result.kind, "uncovered-country");
  assert.match(result.message, /Portugal isn’t covered yet/);
});

test("a city of a partly covered country gets the partial message", () => {
  const result = explainNoResult("Rome", COVERED);
  assert.equal(result.kind, "partial-country");
  assert.match(result.message, /Coverage in Italy is still partial/);
});

test("a covered country name with no match is a plain miss", () => {
  assert.equal(explainNoResult("France", COVERED).kind, "plain");
  assert.equal(explainNoResult("Xyzzyville", COVERED).message, "No station found for ‘Xyzzyville’.");
});

test("covered countries come from the dataset and format as a list", () => {
  const countries = coveredCountriesOf([
    { country: "Spain" },
    { country: "Austria" },
    { country: "Spain" }
  ]);
  assert.deepEqual(countries, ["Austria", "Spain"]);
  assert.equal(formatCountryList(countries), "Austria and Spain");
  assert.equal(formatCountryList(["A"]), "A");
  assert.equal(formatCountryList(["A", "B", "C"]), "A, B and C");
});

test("known countries include every covered production country", () => {
  for (const country of COVERED) {
    assert.ok(KNOWN_EUROPEAN_COUNTRIES.includes(country), country);
  }
});

import test from "node:test";
import assert from "node:assert/strict";

import {
  coveredCountriesOf,
  explainNoResult,
  formatCountryList,
  KNOWN_EUROPEAN_COUNTRIES,
  transitDirections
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

test("UK aliases and missing Northern Ireland stops share one country label", () => {
  for (const query of ["UK", "Great Britain", "Wales", "Scotland", "Northern Ireland"]) {
    assert.equal(explainNoResult(query, []).country, "United Kingdom");
  }
  assert.equal(explainNoResult("Belfast", ["United Kingdom"]).kind, "partial-country");
});

test("external transit lookup preserves punctuation and never invents an origin", () => {
  const destination = "King’s Cross & St Pancras, UK";
  const url = new URL(transitDirections(destination, "Paris, France"));
  assert.equal(url.origin, "https://www.google.com");
  assert.equal(url.searchParams.get("destination"), destination);
  assert.equal(url.searchParams.get("origin"), "Paris, France");
  assert.equal(url.searchParams.get("travelmode"), "transit");
  assert.equal(new URL(transitDirections(destination)).searchParams.has("origin"), false);
});

test("places without national passenger rail suggest local transport", () => {
  for (const query of ["Andorra la Vella", "Nicosia", "Reykjavík", "Valletta", "San Marino", "Vatican City"]) {
    assert.match(explainNoResult(query, []).message, /local transport/);
  }
});

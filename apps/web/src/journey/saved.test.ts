import test from "node:test";
import assert from "node:assert/strict";
import { parseSaved } from "./saved.ts";

const ride = {
  from: ["A", "A1", "London", "Europe/London", ""],
  to: ["B", "B1", "Paris", "Europe/Paris", ""],
  depart: 1800000000000,
  arrive: 1800001000000,
  operator: "Rail", train: "1", id: "local", url: ""
};
const saved = {
  saved: ["Q243"], rides: { leg: [ride] }, pass: "", currency: "EUR",
  quotes: { leg: { ticket: "19.90", extra: "0", currency: "EUR" } }
};

test("saved v1 journeys preserve unknown prices, zero extras and selected rides", () => {
  assert.deepEqual(parseSaved(JSON.stringify(saved)), saved);
});

test("incomplete or malformed saved data cannot replace the in-memory journey", () => {
  assert.equal(parseSaved("{"), undefined);
  for (const invalid of [
    null, {}, { ...saved, saved: "Q243" }, { ...saved, rides: { leg: [] } },
    { ...saved, rides: { leg: [{ ...ride, depart: "tomorrow" }] } },
    { ...saved, rides: { leg: [{ ...ride, to: ["B", "B1", "Paris", "invalid", ""] }] } },
    { ...saved, quotes: { leg: { ticket: null, extra: "0", currency: "EUR" } } },
    { ...saved, pass: "NaN" }, { ...saved, pass: "0.001" }, { ...saved, pass: "-1" }, { ...saved, currency: "$" }
  ]) assert.equal(parseSaved(JSON.stringify(invalid)), undefined);
});

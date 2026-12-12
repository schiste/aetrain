import test from "node:test";
import assert from "node:assert/strict";

import { interestIsMeaningful, populationFact } from "./city-facts.ts";

test("derived populations are never shown as facts", () => {
  assert.equal(populationFact({ pop: 110_000, popDerived: true, interest: 5 }), null);
});

test("real populations are formatted", () => {
  assert.equal(populationFact({ pop: 523_000, popDerived: false, interest: 5 }), "523k");
  assert.equal(populationFact({ pop: 2_200_000, interest: 5 }), "2.2M");
  assert.equal(populationFact({ pop: 0, interest: 5 }), null);
});

test("a near-constant interest score is not meaningful", () => {
  const flat = [
    ...Array.from({ length: 63 }, () => ({ interest: 5 })),
    ...Array.from({ length: 24 }, () => ({ interest: 6 })),
    ...Array.from({ length: 13 }, () => ({ interest: 8 }))
  ];
  assert.equal(interestIsMeaningful(flat), false);
});

test("a spread-out interest score is meaningful", () => {
  const spread = Array.from({ length: 100 }, (_, index) => ({ interest: (index % 10) + 1 }));
  assert.equal(interestIsMeaningful(spread), true);
  assert.equal(interestIsMeaningful([]), false);
  assert.equal(interestIsMeaningful(spread.map((city) => ({ ...city, interestDerived: true }))), false);
});

test("unscored stops do not suppress meaningful Wikimedia scores", () => {
  assert.equal(
    interestIsMeaningful([
      { interest: 2 },
      { interest: 4 },
      { interest: 9 },
      ...Array.from({ length: 10 }, () => ({ interest: 1, interestDerived: true }))
    ]),
    true
  );
});

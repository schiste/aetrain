import test from "node:test";
import assert from "node:assert/strict";
import { cachedFormatter } from "./cached-formatter.ts";

test("evict least recently used clocks and never retain failed constructions", () => {
  let attempts = 0;
  const get = cachedFormatter(2, key => {
    attempts++;
    if (key === "invalid") throw new RangeError("Unknown zone");
    return { key };
  });
  const a = get("A"), b = get("B");
  assert.equal(get("A"), a);
  assert.throws(() => get("invalid"), RangeError);
  assert.throws(() => get("invalid"), RangeError);
  assert.equal(attempts, 4);
  get("C");
  assert.equal(get("A"), a);
  assert.notEqual(get("B"), b);
});

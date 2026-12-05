import test from "node:test";
import assert from "node:assert/strict";

import { parseDebugMode } from "./debug-mode.ts";

test("no query: developer controls stay hidden", () => {
  assert.deepEqual(parseDebugMode(""), { controls: false, perfFromQuery: null });
  assert.deepEqual(parseDebugMode("?foo=bar"), { controls: false, perfFromQuery: null });
});

test("?debug=1 shows the controls", () => {
  assert.equal(parseDebugMode("?debug=1").controls, true);
  assert.equal(parseDebugMode("?debug=true").controls, false);
  assert.equal(parseDebugMode("?debug=0").controls, false);
});

test("?perf=1 shows the HUD controls as before; ?perf=0 forces it off", () => {
  assert.deepEqual(parseDebugMode("?perf=1"), { controls: true, perfFromQuery: true });
  assert.deepEqual(parseDebugMode("?perf=0"), { controls: false, perfFromQuery: false });
});

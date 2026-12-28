import assert from "node:assert/strict";
import test from "node:test";
import { InvalidStateTransitionError } from "../lib/lifecycle.ts";
import { createGuideState, guideTransition } from "./guide-state.ts";

test("the guide permits only requests, their results and disposal from a live phase", () => {
  for (const phase of ["idle", "loading", "fallback", "ready", "disposed"] as const) {
    for (const event of ["request", "full", "built-in", "dispose"] as const) {
      const expected = event === "dispose" && phase !== "disposed" ? "disposed"
        : event === "request" && (phase === "idle" || phase === "fallback") ? "loading"
        : phase === "loading" && event === "full" ? "ready"
        : phase === "loading" && event === "built-in" ? "fallback"
        : undefined;
      if (expected) assert.equal(guideTransition(phase, event), expected);
      else assert.throws(() => guideTransition(phase, event), InvalidStateTransitionError);
    }
  }
});

test("one request at a time, retry after fallback, no stale completion after retry", () => {
  const guide = createGuideState();
  const first = guide.request();
  assert.ok(first);
  assert.equal(guide.request(), undefined);
  assert.equal(first("built-in"), true);
  assert.equal(guide.phase, "fallback");
  const retry = guide.request();
  assert.ok(retry);
  assert.equal(first("built-in"), false);
  assert.equal(guide.phase, "loading");
  assert.equal(retry("full"), true);
  assert.equal(retry("built-in"), false);
  assert.equal(guide.phase, "ready");
  assert.equal(guide.request(), undefined);
});

test("a detached panel cannot publish into a later mount", () => {
  const first = createGuideState();
  const stale = first.request();
  assert.ok(stale);
  first.dispose();
  first.dispose();
  const next = createGuideState();
  const current = next.request();
  assert.ok(current);
  assert.equal(stale("full"), false);
  assert.equal(first.phase, "disposed");
  assert.equal(first.request(), undefined);
  assert.equal(next.phase, "loading");
  assert.equal(current("full"), true);
  assert.equal(next.phase, "ready");
});

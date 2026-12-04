import test from "node:test";
import assert from "node:assert/strict";

import { createBlurCloseGuard } from "./search-blur-guard.ts";

/** Minimal fake clock so the race is deterministic. */
function fakeClock() {
  let nextId = 1;
  let now = 0;
  const timers = new Map<number, { at: number; callback: () => void }>();
  return {
    setTimeoutFn(callback: () => void, delayMs: number): number {
      const id = nextId++;
      timers.set(id, { at: now + delayMs, callback });
      return id;
    },
    clearTimeoutFn(id: number): void {
      timers.delete(id);
    },
    advance(ms: number): void {
      now += ms;
      for (const [id, timer] of [...timers]) {
        if (timer.at <= now) {
          timers.delete(id);
          timer.callback();
        }
      }
    },
    pending: () => timers.size
  };
}

test("blur closes the dropdown after the grace period", () => {
  const clock = fakeClock();
  let closed = 0;
  const guard = createBlurCloseGuard({ close: () => closed++, isFocused: () => false, ...clock });
  guard.onBlur();
  clock.advance(199);
  assert.equal(closed, 0, "still within the grace period so a result click can land");
  clock.advance(1);
  assert.equal(closed, 1);
});

test("race: select a result, refocus and type within the grace period keeps the dropdown open", () => {
  const clock = fakeClock();
  let closed = 0;
  let focused = false;
  const guard = createBlurCloseGuard({ close: () => closed++, isFocused: () => focused, ...clock });

  guard.onBlur(); // clicking the first result blurs the input
  clock.advance(50);
  focused = true; // user immediately clicks back into the input...
  guard.cancel(); // ...and the `input` event for "Paris" cancels the pending close
  clock.advance(500);
  assert.equal(closed, 0, "a stale blur timer must not close the freshly reopened dropdown");
  assert.equal(clock.pending(), 0);
});

test("a timer that survives to fire still defers to a refocused input", () => {
  const clock = fakeClock();
  let closed = 0;
  let focused = false;
  const guard = createBlurCloseGuard({ close: () => closed++, isFocused: () => focused, ...clock });
  guard.onBlur();
  focused = true;
  clock.advance(300);
  assert.equal(closed, 0);
});

test("repeated blurs keep a single pending timer", () => {
  const clock = fakeClock();
  const guard = createBlurCloseGuard({ close: () => undefined, isFocused: () => false, ...clock });
  guard.onBlur();
  guard.onBlur();
  assert.equal(clock.pending(), 1);
});

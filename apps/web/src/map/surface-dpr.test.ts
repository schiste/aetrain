import test from "node:test";
import assert from "node:assert/strict";

import { dprMediaQuery, watchDevicePixelRatio, type MediaQueryListLike } from "./surface-dpr.ts";

interface FakeMql extends MediaQueryListLike {
  query: string;
  handlers: Set<() => void>;
  fire(): void;
}

function harness(initialDpr: number) {
  let dpr = initialDpr;
  const lists: FakeMql[] = [];
  const matchMedia = (query: string): FakeMql => {
    const mql: FakeMql = {
      query,
      handlers: new Set(),
      addEventListener(_type, listener) {
        mql.handlers.add(listener);
      },
      removeEventListener(_type, listener) {
        mql.handlers.delete(listener);
      },
      fire() {
        for (const handler of [...mql.handlers]) handler();
      }
    };
    lists.push(mql);
    return mql;
  };
  return {
    lists,
    matchMedia,
    getDpr: () => dpr,
    setDpr(next: number) {
      dpr = next;
    },
    liveHandlers: () => lists.reduce((sum, l) => sum + l.handlers.size, 0)
  };
}

test("dprMediaQuery formats a resolution query", () => {
  assert.equal(dprMediaQuery(2), "(resolution: 2dppx)");
  assert.equal(dprMediaQuery(1.5), "(resolution: 1.5dppx)");
});

test("watcher re-arms against the new ratio after each change", () => {
  const h = harness(1);
  const seen: number[] = [];
  const stop = watchDevicePixelRatio((dpr) => seen.push(dpr), h);
  assert.equal(h.lists[0]?.query, "(resolution: 1dppx)");

  h.setDpr(2);
  h.lists[0]?.fire();
  assert.deepEqual(seen, [2]);
  assert.equal(h.lists[1]?.query, "(resolution: 2dppx)");
  assert.equal(h.liveHandlers(), 1, "old query detached, new one armed");

  h.setDpr(1.25);
  h.lists[1]?.fire();
  assert.deepEqual(seen, [2, 1.25]);
  assert.equal(h.lists[2]?.query, "(resolution: 1.25dppx)");
  stop();
});

test("dispose detaches the live query and ignores late events", () => {
  const h = harness(1);
  const seen: number[] = [];
  const stop = watchDevicePixelRatio((dpr) => seen.push(dpr), h);
  stop();
  assert.equal(h.liveHandlers(), 0);
  h.lists[0]?.fire();
  assert.deepEqual(seen, []);
});

test("watcher is a no-op without matchMedia", () => {
  const stop = watchDevicePixelRatio(() => assert.fail("must not fire"), { matchMedia: null });
  stop();
});

test("watcher falls back to addListener/removeListener", () => {
  const handlers = new Set<() => void>();
  const legacy: MediaQueryListLike = {
    addListener: (l) => void handlers.add(l),
    removeListener: (l) => void handlers.delete(l)
  };
  const stop = watchDevicePixelRatio(() => undefined, { getDpr: () => 1, matchMedia: () => legacy });
  assert.equal(handlers.size, 1);
  stop();
  assert.equal(handlers.size, 0);
});

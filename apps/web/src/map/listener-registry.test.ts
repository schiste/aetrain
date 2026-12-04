import test from "node:test";
import assert from "node:assert/strict";

import { createListenerRegistry, type ListenerTarget } from "./listener-registry.ts";

interface FakeTarget extends ListenerTarget {
  adds: number;
  removes: number;
  live: Set<string>;
}

function fakeTarget(): FakeTarget {
  const key = (type: string, listener: EventListener, options: unknown): string =>
    `${type}|${String(listener)}|${JSON.stringify(options ?? null)}`;
  const fn = new Map<EventListener, number>();
  const id = (l: EventListener): number => {
    if (!fn.has(l)) fn.set(l, fn.size);
    return fn.get(l)!;
  };
  const target: FakeTarget = {
    adds: 0,
    removes: 0,
    live: new Set(),
    addEventListener(type, listener, options) {
      target.adds += 1;
      target.live.add(key(type, id(listener) as unknown as EventListener, options));
    },
    removeEventListener(type, listener, options) {
      target.removes += 1;
      target.live.delete(key(type, id(listener) as unknown as EventListener, options));
    }
  };
  return target;
}

test("registry removes every listener it added, with matching options", () => {
  const a = fakeTarget();
  const b = fakeTarget();
  const registry = createListenerRegistry();
  registry.add(a, "wheel", () => undefined, { passive: false });
  registry.add(a, "pointerdown", () => undefined);
  registry.add(a, "pointerdown", () => undefined);
  registry.add(b, "keydown", () => undefined, true);
  assert.equal(registry.size, 4);
  assert.equal(a.live.size + b.live.size, 4);

  registry.dispose();
  assert.equal(registry.size, 0);
  assert.equal(a.adds, a.removes);
  assert.equal(b.adds, b.removes);
  assert.equal(a.live.size, 0, "no listener left on target a");
  assert.equal(b.live.size, 0, "no listener left on target b");
});

test("registry dispose is idempotent", () => {
  const target = fakeTarget();
  const registry = createListenerRegistry();
  registry.add(target, "resize", () => undefined);
  registry.dispose();
  registry.dispose();
  assert.equal(target.removes, 1);
});

test("registry can be reused after dispose", () => {
  const target = fakeTarget();
  const registry = createListenerRegistry();
  registry.add(target, "a", () => undefined);
  registry.dispose();
  registry.add(target, "b", () => undefined);
  assert.equal(registry.size, 1);
  registry.dispose();
  assert.equal(target.adds, target.removes);
});

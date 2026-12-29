import assert from "node:assert/strict";
import test from "node:test";
import { createJourneyStorage } from "./storage.ts";
import { parseSaved } from "./saved.ts";

const original = { saved: ["Q1"], rides: {}, quotes: {}, pass: "42", currency: "EUR" };

function device(value: string | null = null) {
  const store = {
    value, blocked: false,
    getItem: () => store.value,
    setItem(storageName: string, raw: string) {
      assert.equal(storageName, "aetrain.journey.v1");
      if (store.blocked) throw new Error("Quota exceeded");
      store.value = raw;
    }
  };
  return { store, open: createJourneyStorage(() => store) };
}

test("legacy data upgrades on the next save and remains isolated to this device", () => {
  const { open, store } = device(JSON.stringify(original));
  const other = device();
  const session = open();
  assert.deepEqual(session.data, original);
  session.data.pass = "49";
  assert.equal(session.save(), "saved");
  assert.match(store.value ?? "", /"schemaVersion":1/);
  assert.equal(open().data.pass, "49");
  assert.equal(other.open().data.pass, "");
  store.value = null;
  assert.equal(session.save(), "changed");
  assert.deepEqual(open().data.saved, []);
  assert.equal(store.value, null);
});

test("a stale editor cannot replace an external edit or an unknown version", () => {
  const { open, store } = device();
  const first = open(), second = open();
  first.data.pass = "11";
  first.save();
  assert.equal(second.save(), "changed");
  assert.equal(open().data.pass, "11");
  for (const raw of ["{", JSON.stringify({ ...original, schemaVersion: 2 })]) {
    store.value = raw;
    assert.equal(parseSaved(raw), undefined);
    const fresh = open();
    assert.equal(fresh.data.pass, "");
    assert.equal(fresh.save(), "session");
    assert.equal(store.value, raw);
  }
});

test("quota failure retains a draft only while the same record is present", () => {
  const { open, store } = device(JSON.stringify(original));
  store.blocked = true;
  const session = open();
  session.data.pass = "50";
  assert.equal(session.save(), "session");
  assert.equal(open().data.pass, "50");
  store.value = null;
  assert.deepEqual(open().data.saved, []);
  assert.equal(open().data.pass, "");
});

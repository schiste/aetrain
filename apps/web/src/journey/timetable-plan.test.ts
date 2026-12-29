import assert from "node:assert/strict";
import test from "node:test";
import { planShards } from "./timetable-plan.ts";

const query = { base: "https://example.org/", from: "A", to: "B", date: "2026-03-05", time: "09:00", connections: false };
const base = { start: "2026-03-01", days: 12, files: ["route.json", "other.json"], cities: { A: [0], X: [0], Y: [1] } };

test("direct requests read just the endpoints and project only matching files", () => {
  const cities = new Proxy({ ...base.cities, B: [0, 0] }, {
    ownKeys() { throw new Error("Unnecessary city scan"); },
    get(target, key) {
      assert.ok(key === "A" || key === "B");
      return target[key];
    }
  });
  const files = new Proxy(base.files, {
    get(target, key) {
      assert.notEqual(key, "1");
      return Reflect.get(target, key);
    }
  });
  assert.deepEqual(planShards(query, [{ index: { ...base, cities, files }, root: "/" }]).files,
    [{ url: "/route.json", calendar: base.start }]);
});

test("connections use the matching transfer city and each source's own calendar", () => {
  const other = { ...base, start: "2026-03-02", cities: { B: [1], X: [1] } };
  const sources = [{ index: base, root: "/" }, { index: other, root: "/regional/" }];
  assert.deepEqual(planShards(query, sources).files, []);
  const connected = { ...query, connections: true };
  assert.deepEqual(planShards(connected, sources), {
    files: [{ url: "/route.json", calendar: base.start }, { url: "/regional/other.json", calendar: other.start }],
    covered: true, start: "2026-03-03", end: "2026-03-11"
  });
  assert.deepEqual(planShards({ ...connected, date: "2027-01-01" }, sources).files, []);
  assert.equal(planShards({ ...connected, to: "constructor" }, sources).covered, false);
});

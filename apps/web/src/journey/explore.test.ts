import test from "node:test";
import assert from "node:assert/strict";
import { createExplorer } from "./explore.ts";

test("pagination reuses ranked rows and only direct searches materialize edges", () => {
  let reads = 0;
  const select = createExplorer({
    get edges() {
      reads++;
      return [
        { from: "A", to: "B", direct: true, minutes: 90 },
        { from: "A", to: "B", direct: true, minutes: 70 },
        { from: "A", to: "C", direct: false, minutes: 20 },
        { from: "D", to: "C", direct: true, minutes: 20 }
      ];
    }
  });
  const input = {
    trip: ["A"], times: { A: 0, B: 60, C: 20, D: 90, E: 70 },
    nearby: new Map([["D", [{ qid: "Q1" }]], ["E", [{ qid: "Q1" }]]]),
    hours: 2, direct: false
  };
  const first = select(input);
  assert.equal(first.count, 4);
  assert.deepEqual(first.curated.map(row => row.id), ["E", "C", "B"]);
  for (let i = 0; i < 10; i++) assert.equal(select(input), first);
  assert.equal(reads, 0);
  input.direct = true;
  assert.deepEqual(select(input).curated, [{ id: "B", t: 70 }]);
  assert.equal(select({ ...input, hours: 1 }).count, 0);
  assert.equal(reads, 1);
  input.trip.push("D");
  assert.deepEqual(select(input).curated, [{ id: "C", t: 20 }]);
  assert.equal(reads, 2);
});

test("guide, trip and distance changes invalidate the selection", () => {
  const select = createExplorer({ edges: [] });
  const input = { trip: ["A"], times: { B: 10, C: 20 }, nearby: new Map<string, { qid: string }[]>(), hours: 2, direct: false };
  assert.equal(select(input).curated[0]?.id, "B");
  input.nearby = new Map([["C", [{ qid: "Q" }]]]);
  assert.equal(select(input).curated[0]?.id, "C");
  input.trip.unshift("C");
  assert.equal(select(input).count, 1);
  input.times = { B: 500, C: 20 };
  assert.equal(select(input).count, 0);
});

// Run from apps/web after scripts/build-wasm.sh and snapshot generation.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { initSync, PlannerGraph } from "../../../packages/rust/aetrain-routing-wasm/pkg/aetrain_routing_wasm.js";
import { decodeSnapshot } from "../src/data/planner-snapshot.ts";

initSync({ module: readFileSync("../../packages/rust/aetrain-routing-wasm/pkg/aetrain_routing_wasm_bg.wasm") });
const raw = JSON.parse(readFileSync("public/planner-snapshot.json", "utf8"));
const { cities, plannerArtifacts } = decodeSnapshot(raw, true);
const nodes = cities.map(({ id, name, lat, lon, country, pop, interest }, i) => ({
  id, name, lat, lon, country, population: pop, interest, aliases: plannerArtifacts.indexed.aliases[i]
}));
const edges = plannerArtifacts.routePairs.map(({ from, to, minutes, changes }) => ({
  from, to, minutes, changes: changes ?? 0
}));
const start = performance.now();
const reference = new PlannerGraph(nodes, edges);
const middle = performance.now();
const indexed = PlannerGraph.fromIndexed(nodes, plannerArtifacts.indexed.rows);
const end = performance.now();
console.log("Graph construction (ms)", { named: middle - start, indexed: end - middle });
assert.equal(indexed.edgeCount(), reference.edgeCount());
assert.equal(indexed.edgeCount(), edges.length);
assert.throws(() => PlannerGraph.fromIndexed([], new Uint32Array([1, 2, 3])));
for (const query of ["London", "Paris", "Vienna", "Roma", "Tallinn", "Bastia"]) {
  const results = indexed.searchCities(query, 14);
  assert.deepEqual(results, reference.searchCities(query, 14));
  assert(results.length, query);
  for (const penalty of [0, 15]) {
    indexed.setTransferPenalty(penalty);
    reference.setTransferPenalty(penalty);
    const origin = results[0].id;
    const distances = indexed.shortestPathAll(origin);
    assert.deepEqual(distances, reference.shortestPathAll(origin));
    console.log(query, penalty, Object.keys(distances).length);
  }
}
indexed.free();
reference.free();

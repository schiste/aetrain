import assert from "node:assert/strict";
import test from "node:test";
import { createHopResolver, createIndexedHopResolver } from "../engine/planner-hops.ts";
import { decodeSnapshot, parseSnapshot, snapshotInfo } from "./planner-snapshot.ts";

const data: Parameters<typeof decodeSnapshot>[0] = {
  version: 1,
  meta: { dataset_version: "test", schema_version: 1 },
  countries: ["Austria"],
  classes: ["regional"],
  nodes: [
    ["w", "Wien", 48, 16, 0, 100, 8, 4, undefined, ["vienna"]],
    ["l", "Linz", 48, 14, 0, 20, 2, 5, undefined, []],
    ["x", "Island", 47, 13, 0, 10, 1, 2, undefined, []]
  ],
  edges: [0, 1, 78, 0, 0, 5, 1, 0, 80, -1, -1, 2]
};

test("snapshot preserves routes, flags, aliases and disconnected cities", () => {
  const dataset = decodeSnapshot(data);
  assert.deepEqual(snapshotInfo.get(dataset.cities), { connected: new Set(["w", "l"]), edgeCount: 2, edges: data.edges });
  const artifacts = dataset.plannerArtifacts!;
  const worker = decodeSnapshot(data, true).plannerArtifacts!;
  assert.deepEqual(worker.routePairs, artifacts.routePairs);
  assert.deepEqual(worker.searchIndex, artifacts.searchIndex);
  assert.deepEqual([...worker.indexed!.rows], [0, 1, 78, 0, 1, 0, 80, 0]);
  assert.deepEqual(worker.indexed!.pairAt(0), artifacts.routePairs![0]);
  assert.deepEqual(artifacts.searchIndex![0]!.aliasesNormalized, ["vienna"]);
  assert.deepEqual(artifacts.routePairs![0], {
    from: "w", to: "l", minutes: 78, changes: 0, direct: true, night: true,
    serviceClass: "regional", isStubGeometry: true
  });
  assert.equal(artifacts.routePairs![1]!.changes, undefined);
  assert.equal(artifacts.routePairs![1]!.direct, false);
  assert.equal(artifacts.routePairs, artifacts.routePairs);
});

test("incompatible and truncated snapshots are rejected", () => {
  assert.throws(() => decodeSnapshot({ ...data, version: 99 }));
  assert.throws(() => decodeSnapshot({ ...data, edges: [0, 1] }));
});

test("indexed hops preserve opposite directions, parallel services and change penalties", () => {
  const dataset = decodeSnapshot({ ...data, edges: [...data.edges, 0, 1, 68, 2, 0, 2] }, true);
  const routes = dataset.plannerArtifacts!;
  const ids = new Map(dataset.cities.map((city, i) => [city.id, i]));
  const indexed = createIndexedHopResolver(routes.indexed!, ids);
  const reference = createHopResolver(routes.routePairs!);
  for (const penalty of [0, 5, 15]) {
    const path = ["w", "l", "w", "x"];
    assert.deepEqual(indexed.resolve(path, penalty), reference.resolve(path, penalty));
  }
});


test("reject malformed snapshot references before coercion to Uint32Array", () => {
  const encode = (input: unknown) => new TextEncoder().encode(JSON.stringify(input)).buffer;
  assert.equal(parseSnapshot(encode(data)).nodes.length, 3);
  const cityIdRedirects = { old: "w" };
  assert.deepEqual(parseSnapshot(encode({ ...data, cityIdRedirects })).cityIdRedirects, cityIdRedirects);
  for (const patch of [
    { edges: [-1, 0, 10, 0, 0, 0] },
    { edges: [0, 3, 10, 0, 0, 0] },
    { edges: [0, 1, 1.5, 0, 0, 0] },
    { nodes: [data.nodes[0], data.nodes[0]] },
    { countries: [] }, { meta: null }
  ]) assert.throws(() => parseSnapshot(encode({ ...data, ...patch })));
});

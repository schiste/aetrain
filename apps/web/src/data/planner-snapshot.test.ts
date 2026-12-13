import assert from "node:assert/strict";
import test from "node:test";
import { decodeSnapshot, snapshotInfo } from "./planner-snapshot.ts";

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
  assert.deepEqual(artifacts, decodeSnapshot(data, true).plannerArtifacts);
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

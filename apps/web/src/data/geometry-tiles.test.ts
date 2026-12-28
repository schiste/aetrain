import test from "node:test";
import assert from "node:assert/strict";

import {
  TileLru,
  decodeTilePayload,
  distanceSqToBBox,
  isTileManifest,
  legacyManifestToTiles,
  lodEntryFor,
  planTileLoads,
  selectLodLevel,
  type TileChunk,
  type TileLodDescriptor
} from "./geometry-tiles.ts";

const LODS: TileLodDescriptor[] = [
  { level: 0, tolerance_m: 0, min_zoom: 9 },
  { level: 1, tolerance_m: 120, min_zoom: 6.5 },
  { level: 2, tolerance_m: 800, min_zoom: 0 }
];

function chunk(name: string, west: number, south: number, east: number, north: number): TileChunk {
  return {
    file: `edge-geometries/${name}.l0.json`,
    bbox: { west, south, east, north },
    lods: [0, 1, 2].map((level) => ({
      level,
      file: `edge-geometries/${name}.l${level}.json`,
      bytes: 1000 >> level,
      point_count: 100 >> level
    }))
  };
}

// A 2x2 grid of 10-degree tiles: A (west/south) B (east/south) C (west/north) D (east/north).
const GRID = [
  chunk("A", 0, 40, 10, 50),
  chunk("B", 10, 40, 20, 50),
  chunk("C", 0, 50, 10, 60),
  chunk("D", 10, 50, 20, 60)
];

test("selectLodLevel maps zoom to the zoom band", () => {
  assert.equal(selectLodLevel(3, LODS), 2);
  assert.equal(selectLodLevel(5, LODS), 2);
  assert.equal(selectLodLevel(6.49, LODS), 2);
  assert.equal(selectLodLevel(6.5, LODS), 1);
  assert.equal(selectLodLevel(8.99, LODS), 1);
  assert.equal(selectLodLevel(9, LODS), 0);
  assert.equal(selectLodLevel(15, LODS), 0);
  assert.equal(selectLodLevel(5, []), 0);
});

test("lodEntryFor falls back to the nearest more-detailed level", () => {
  const sparse: TileChunk = { ...GRID[0]!, lods: [GRID[0]!.lods[0]!, GRID[0]!.lods[2]!] };
  assert.equal(lodEntryFor(sparse, 2).level, 2);
  assert.equal(lodEntryFor(sparse, 1).level, 0);
  assert.equal(lodEntryFor(sparse, 0).level, 0);
});

test("planTileLoads only selects tiles intersecting the viewport and margin", () => {
  const plan = planTileLoads({
    chunks: GRID,
    lods: LODS,
    viewport: { west: 1, south: 41, east: 9, north: 49 },
    zoom: 10,
    center: { lat: 45, lon: 5 },
    loaded: new Map(),
    marginFraction: 0
  });
  assert.deepEqual(plan.requests.map((r) => r.chunk.file), ["edge-geometries/A.l0.json"]);
  assert.equal(plan.level, 0);
  assert.deepEqual([...plan.wanted], ["edge-geometries/A.l0.json"]);

  // A margin pulls the neighbours in.
  const wide = planTileLoads({
    chunks: GRID,
    lods: LODS,
    viewport: { west: 1, south: 41, east: 9, north: 49 },
    zoom: 10,
    center: { lat: 45, lon: 5 },
    loaded: new Map(),
    marginFraction: 1
  });
  assert.equal(wide.requests.length, 4);
});

test("planTileLoads orders tiles by distance from the view center", () => {
  const plan = planTileLoads({
    chunks: GRID,
    lods: LODS,
    viewport: { west: 0, south: 40, east: 20, north: 60 },
    zoom: 4,
    center: { lat: 58, lon: 18 },
    loaded: new Map(),
    marginFraction: 0
  });
  assert.equal(plan.requests[0]!.chunk.file, "edge-geometries/D.l0.json");
  // Last tile is the one diagonally opposite the center.
  assert.equal(plan.requests.at(-1)!.chunk.file, "edge-geometries/A.l0.json");
  assert.ok(plan.requests.every((r) => r.lod.level === 2));
});

test("planTileLoads skips tiles already loaded at the wanted LOD or finer", () => {
  const base = {
    chunks: GRID,
    lods: LODS,
    viewport: { west: 1, south: 41, east: 9, north: 49 },
    center: { lat: 45, lon: 5 },
    marginFraction: 0
  };
  const aKey = "edge-geometries/A.l0.json";
  // Loaded at LOD 2, view now needs LOD 0 -> refetch finer.
  assert.equal(planTileLoads({ ...base, zoom: 10, loaded: new Map([[aKey, 2]]) }).requests.length, 1);
  // Loaded at LOD 0, view zoomed out to LOD 2 -> keep the finer copy.
  const zoomedOut = planTileLoads({ ...base, zoom: 4, loaded: new Map([[aKey, 0]]) });
  assert.equal(zoomedOut.requests.length, 0);
  assert.ok(zoomedOut.wanted.has(aKey), "resident tiles stay wanted (protected from eviction)");
});

test("planTileLoads pins trip regions first, even far from the viewport", () => {
  const plan = planTileLoads({
    chunks: GRID,
    lods: LODS,
    viewport: { west: 1, south: 41, east: 9, north: 49 },
    zoom: 10,
    center: { lat: 45, lon: 5 },
    loaded: new Map(),
    pinned: [{ west: 12, south: 52, east: 14, north: 54 }],
    marginFraction: 0
  });
  assert.deepEqual(
    plan.requests.map((r) => [r.chunk.file, r.pinned]),
    [
      ["edge-geometries/D.l0.json", true],
      ["edge-geometries/A.l0.json", false]
    ]
  );
  assert.ok(plan.wanted.has("edge-geometries/D.l0.json"));
});

test("distanceSqToBBox is zero inside and grows outside", () => {
  const box = { west: 0, south: 0, east: 10, north: 10 };
  assert.equal(distanceSqToBBox(5, 5, box), 0);
  assert.equal(distanceSqToBBox(13, 5, box), 9);
  assert.equal(distanceSqToBBox(13, 14, box), 25);
});

test("decodeTilePayload expands delta-e5 rows", () => {
  const geometries = decodeTilePayload({
    version: 2,
    encoding: "delta-e5",
    cities: ["a", "b", "c"],
    sources: ["gtfs_shape_segment", "straight_line_fallback"],
    geometries: [
      [0, 1, 0, 4_500_000, 500_000, 100, -50, 200, 25],
      [2, 0, 1, 4_600_000, 600_000, 10, 10]
    ]
  });
  assert.equal(geometries.length, 2);
  assert.deepEqual(geometries[0], {
    from_city_id: "a",
    to_city_id: "b",
    source: "gtfs_shape_segment",
    points: [
      { lat_e5: 4_500_000, lon_e5: 500_000 },
      { lat_e5: 4_500_100, lon_e5: 499_950 },
      { lat_e5: 4_500_300, lon_e5: 499_975 }
    ]
  });
  assert.deepEqual(geometries[1]!.points, [
    { lat_e5: 4_600_000, lon_e5: 600_000 },
    { lat_e5: 4_600_010, lon_e5: 600_010 }
  ]);
});

test("decodeTilePayload accepts legacy arrays and rejects malformed rows", () => {
  const legacy = [{ from_city_id: "a", to_city_id: "b", source: "s", points: [] }];
  assert.equal(decodeTilePayload(legacy), legacy);
  assert.deepEqual(decodeTilePayload({ geometries: legacy }), legacy);
  assert.throws(() => decodeTilePayload({ version: 2, cities: ["a"], sources: ["s"], geometries: [[0, 0]] }), /too short/);
  assert.throws(
    () => decodeTilePayload({ version: 2, cities: ["a"], sources: ["s"], geometries: [[0, 5, 0, 1, 1]] }),
    /unknown city/
  );
  assert.throws(() => decodeTilePayload(null), /not a recognised shape/);
});

test("isTileManifest distinguishes tile and legacy manifests; legacy adapts to one LOD", () => {
  const legacy = {
    version: 1,
    chunks: [{ file: "edge-geometries/chunk-0000.json", geometry_count: 3 }]
  };
  assert.equal(isTileManifest(legacy), false);
  assert.equal(isTileManifest({ version: 2, lods: LODS, chunks: GRID }), true);
  assert.equal(isTileManifest({ version: 2, lods: LODS, chunks: [{ file: "x" }] }), false);

  const adapted = legacyManifestToTiles(legacy);
  assert.equal(adapted.chunks.length, 1);
  // World bbox + single LOD: always wanted at every zoom, i.e. fetch-everything.
  const plan = planTileLoads({
    chunks: adapted.chunks,
    lods: adapted.lods,
    viewport: { west: 0, south: 0, east: 1, north: 1 },
    zoom: 12,
    center: { lat: 0, lon: 0 },
    loaded: new Map()
  });
  assert.equal(plan.requests.length, 1);
});

test("TileLru evicts least-recently-used tiles over budget and honours protection", () => {
  const lru = new TileLru(250);
  const entry = (file: string, bytes: number) => ({ chunkFile: file, level: 0, bytes, pairs: [] as Array<[string, string]> });
  lru.set(entry("a", 100));
  lru.set(entry("b", 100));
  lru.set(entry("c", 100));
  assert.equal(lru.totalBytes, 300);
  lru.touch("a"); // order now b, c, a
  assert.deepEqual(lru.evict(new Set()).map((e) => e.chunkFile), ["b"]);
  assert.equal(lru.totalBytes, 200);

  lru.set(entry("d", 100)); // c, a, d = 300 over budget
  assert.deepEqual(lru.evict(new Set(["c"])).map((e) => e.chunkFile), ["a"]);
  assert.ok(lru.has("c") && lru.has("d") && !lru.has("a"));

  // Replacing an entry (finer LOD) updates accounting rather than duplicating.
  lru.set({ ...entry("c", 160), level: 0 });
  assert.equal(lru.totalBytes, 260);
  assert.equal(lru.level("c"), 0);
  // Everything protected: nothing evicted even though over budget.
  assert.deepEqual(lru.evict(new Set(["c", "d"])), []);
});

test("overview loads only pinned journey tiles and resumes viewport detail on zoom", () => {
  const view = {
    chunks: GRID, lods: LODS, zoom: 4, loaded: new Map<string, number>(),
    center: { lat: 50, lon: 10 },
    viewport: { west: 0, east: 20, south: 40, north: 60 },
    pinnedOnly: true
  };
  assert.equal(planTileLoads(view).wanted.size, 0);
  const trip = planTileLoads({ ...view, pinned: [{ west: 1, east: 3, south: 45, north: 47 }] });
  assert.deepEqual([...trip.wanted], [GRID[0]!.file]);
  assert.equal(planTileLoads({ ...view, pinnedOnly: false, zoom: 8 }).wanted.size, 4);
});

test("reject malformed delta pairs and untyped legacy coordinates", () => {
  const tile = { version: 2, cities: ["a"], sources: ["s"] };
  for (const row of [[0, 0, 0, 1, 1, 2], [0, 0, 0, "1", 1], [0, 0, 0, 1, 1, 2, null]]) {
    assert.throws(() => decodeTilePayload({ ...tile, geometries: [row] }), /coordinate/);
  }
  assert.throws(() => decodeTilePayload([{ from_city_id: "a", to_city_id: "b", source: "s", points: [{}, {}] }]));
});

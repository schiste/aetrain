import test from "node:test";
import assert from "node:assert/strict";

import {
  createGeometryStreamer,
  tileBudgetForDevice,
  tileCost,
  type GeometryStreamerDeps,
  type GeometryStreamerView
} from "./geometry-streamer.ts";
import type { BoundingBox, TileChunk, TileManifest } from "./geometry-tiles.ts";
import type { RawEdgeGeometry } from "../types/planner-dataset.ts";

function tile(name: string, west: number, south: number, east: number, north: number, points = 100): TileChunk {
  return {
    file: `t/${name}.l0.json`,
    bbox: { west, south, east, north },
    lods: [0, 1, 2].map((level) => ({
      level,
      file: `t/${name}.l${level}.json`,
      bytes: 700 >> level,
      point_count: points >> level
    }))
  };
}

// Three tiles in a row, 10 degrees wide each: W (0..10), M (10..20), E (20..30).
const MANIFEST: TileManifest = {
  version: 2,
  lods: [
    { level: 0, tolerance_m: 0, min_zoom: 9 },
    { level: 1, tolerance_m: 120, min_zoom: 6.5 },
    { level: 2, tolerance_m: 800, min_zoom: 0 }
  ],
  chunks: [tile("W", 0, 40, 10, 50), tile("M", 10, 40, 20, 50), tile("E", 20, 40, 30, 50)]
};

function payloadFor(file: string): unknown {
  // One geometry per tile, tagged by the file name so tests can see what was applied.
  return {
    version: 2,
    encoding: "delta-e5",
    cities: [`from:${file}`, `to:${file}`],
    sources: ["gtfs_shape_segment"],
    geometries: [[0, 1, 0, 4_500_000, 500_000, 10, 10]]
  };
}

interface Harness {
  deps: GeometryStreamerDeps;
  fetched: string[];
  aborted: string[];
  applied: RawEdgeGeometry[][];
  released: Array<Array<[string, string]>>;
  setView(view: Partial<GeometryStreamerView>): void;
  setPinned(boxes: BoundingBox[]): void;
  /** Resolve every pending fetch. */
  settleAll(): void;
}

function harness(overrides: Partial<GeometryStreamerDeps> = {}): Harness {
  let view: GeometryStreamerView = {
    viewport: { west: 1, south: 41, east: 9, north: 49 },
    zoom: 10,
    center: { lat: 45, lon: 5 }
  };
  let pinned: BoundingBox[] = [];
  const pending = new Map<string, { resolve(value: unknown): void; reject(error: unknown): void }>();
  const h: Harness = {
    fetched: [],
    aborted: [],
    applied: [],
    released: [],
    setView: (next) => {
      view = { ...view, ...next };
    },
    setPinned: (boxes) => {
      pinned = boxes;
    },
    settleAll: () => {
      for (const [file, entry] of [...pending]) {
        pending.delete(file);
        entry.resolve(payloadFor(file));
      }
    },
    deps: {
      loadManifest: async () => MANIFEST,
      fetchTile: (file, signal) =>
        new Promise((resolve, reject) => {
          h.fetched.push(file);
          pending.set(file, { resolve, reject });
          signal.addEventListener("abort", () => {
            h.aborted.push(file);
            pending.delete(file);
            reject(new DOMException("aborted", "AbortError"));
          });
        }),
      apply: async (geometries) => {
        h.applied.push(geometries);
      },
      release: async (pairs) => {
        h.released.push(pairs);
      },
      getView: () => view,
      getPinned: () => pinned,
      coalesceMs: 0,
      marginFraction: 0,
      ...overrides
    }
  };
  return h;
}

const tick = () => new Promise<void>((resolve) => setTimeout(resolve, 5));

test("streamer fetches only tiles in view, at the LOD for the zoom, then applies once idle", async () => {
  const h = harness();
  const streamer = createGeometryStreamer(h.deps);
  streamer.update();
  await tick();
  assert.deepEqual(h.fetched, ["t/W.l0.json"]);
  h.settleAll();
  await streamer.idle();
  assert.equal(h.applied.length, 1);
  assert.equal(h.applied[0]![0]!.lod, 0, "applied geometry is tagged with its LOD");
  assert.equal(h.applied[0]![0]!.from_city_id, "from:t/W.l0.json");
  assert.equal(streamer.stats().residentTiles, 1);

  // Same view again: nothing new to fetch.
  streamer.update();
  await tick();
  assert.equal(h.fetched.length, 1);
  streamer.dispose();
});

test("streamer uses a coarse LOD when zoomed out and refetches finer when zoomed in", async () => {
  const h = harness();
  h.setView({ zoom: 4, viewport: { west: 0, south: 40, east: 30, north: 50 }, center: { lat: 45, lon: 15 } });
  const streamer = createGeometryStreamer(h.deps);
  streamer.update();
  await tick();
  // Nearest to center first: M, then W and E (tie broken by file name).
  assert.deepEqual(h.fetched, ["t/M.l2.json", "t/E.l2.json", "t/W.l2.json"].sort((a, b) => h.fetched.indexOf(a) - h.fetched.indexOf(b)));
  assert.equal(h.fetched[0], "t/M.l2.json");
  assert.ok(h.fetched.every((file) => file.endsWith(".l2.json")));
  h.settleAll();
  await streamer.idle();

  h.setView({ zoom: 10, viewport: { west: 11, south: 41, east: 19, north: 49 }, center: { lat: 45, lon: 15 } });
  streamer.update();
  await tick();
  assert.ok(h.fetched.includes("t/M.l0.json"), "zooming in refetches the visible tile at full detail");
  streamer.dispose();
});

test("streamer cancels in-flight fetches that a fast pan made irrelevant", async () => {
  const h = harness();
  const streamer = createGeometryStreamer(h.deps);
  streamer.update();
  await tick();
  assert.deepEqual(h.fetched, ["t/W.l0.json"]);

  // Pan east before the western tile arrives.
  h.setView({ viewport: { west: 21, south: 41, east: 29, north: 49 }, center: { lat: 45, lon: 25 } });
  streamer.update();
  await tick();
  assert.deepEqual(h.aborted, ["t/W.l0.json"]);
  assert.deepEqual(h.fetched, ["t/W.l0.json", "t/E.l0.json"]);
  assert.equal(streamer.stats().cancelled, 1);

  h.settleAll();
  await streamer.idle();
  assert.equal(h.applied.flat().length, 1);
  assert.equal(h.applied[0]![0]!.from_city_id, "from:t/E.l0.json", "the cancelled tile is never applied");
  streamer.dispose();
});

test("streamer loads pinned trip tiles outside the viewport, first", async () => {
  const h = harness();
  h.setPinned([{ west: 24, south: 44, east: 26, north: 46 }]);
  const streamer = createGeometryStreamer(h.deps);
  streamer.update();
  await tick();
  assert.deepEqual(h.fetched, ["t/E.l0.json", "t/W.l0.json"]);
  streamer.dispose();
});

test("streamer respects the concurrency limit", async () => {
  const h = harness({ concurrency: 1 });
  h.setView({ zoom: 4, viewport: { west: 0, south: 40, east: 30, north: 50 }, center: { lat: 45, lon: 5 } });
  const streamer = createGeometryStreamer(h.deps);
  streamer.update();
  await tick();
  assert.equal(h.fetched.length, 1);
  h.settleAll();
  await tick();
  assert.equal(h.fetched.length, 2);
  h.settleAll();
  await tick();
  assert.equal(h.fetched.length, 3);
  h.settleAll();
  await streamer.idle();
  assert.equal(streamer.stats().residentTiles, 3);
  streamer.dispose();
});

test("streamer evicts least-recently-used tiles beyond the point budget and releases them", async () => {
  // Each L0 tile costs 100 points; budget 150 holds one tile.
  const h = harness({ maxPoints: 150 });
  const streamer = createGeometryStreamer(h.deps);
  streamer.update();
  await tick();
  h.settleAll();
  await streamer.idle();
  assert.equal(streamer.stats().residentTiles, 1);

  // Pan to M: W is no longer wanted, M arrives, W is evicted + released.
  h.setView({ viewport: { west: 11, south: 41, east: 19, north: 49 }, center: { lat: 45, lon: 15 } });
  streamer.update();
  await tick();
  h.settleAll();
  await streamer.idle();
  assert.equal(streamer.stats().residentTiles, 1);
  assert.equal(streamer.stats().evicted, 1);
  assert.deepEqual(h.released, [[["from:t/W.l0.json", "to:t/W.l0.json"]]]);
  streamer.dispose();
});

test("streamer never evicts tiles that are still wanted", async () => {
  const h = harness({ maxPoints: 50 });
  h.setView({ zoom: 10, viewport: { west: 0, south: 40, east: 19, north: 50 }, center: { lat: 45, lon: 10 } });
  const streamer = createGeometryStreamer(h.deps);
  streamer.update();
  await tick();
  h.settleAll();
  await streamer.idle();
  assert.equal(streamer.stats().residentTiles, 2, "both visible tiles stay resident over budget");
  assert.deepEqual(h.released, []);
  streamer.dispose();
});

test("streamer reports manifest failures without throwing and dispose stops work", async () => {
  const errors: string[] = [];
  const h = harness({
    loadManifest: async () => {
      throw new Error("manifest down");
    },
    onError: (_error, file) => errors.push(file)
  });
  const streamer = createGeometryStreamer(h.deps);
  streamer.update();
  await streamer.idle();
  assert.deepEqual(errors, ["manifest"]);

  const h2 = harness();
  const s2 = createGeometryStreamer(h2.deps);
  s2.update();
  await tick();
  s2.dispose();
  assert.deepEqual(h2.aborted, ["t/W.l0.json"]);
  s2.update();
  await tick();
  assert.equal(h2.fetched.length, 1, "disposed streamer starts no new fetches");
});

test("tile budget and cost helpers", () => {
  assert.equal(tileBudgetForDevice(2) < tileBudgetForDevice(8), true);
  assert.equal(tileBudgetForDevice(undefined), tileBudgetForDevice(8));
  assert.equal(tileCost({ bytes: 700, point_count: 42 }), 42);
  assert.equal(tileCost({ bytes: 700 }), 100);
});

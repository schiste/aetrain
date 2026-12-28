import { required } from "../lib/required.ts";
import { assertRuntimeEdgeGeometries } from "./planner-dataset-contracts.ts";
// Spatial tile + LOD logic for streamed edge geometry. Pure functions and a
// small LRU; no I/O, so everything here is unit-testable.
//
// Manifest v2 (written by layout_export.rs):
//   chunks[i] = { file, geometry_count, bbox, tile:{z,x,y},
//                 lods:[{level,file,bytes,point_count}, ...] }
//   lods      = [{level, tolerance_m, min_zoom}, ...]
// A level is used for `zoom >= min_zoom`; level 0 is full detail.
//
// Tile file (version 2, "delta-e5"):
//   { version:2, encoding:"delta-e5", cities:[id...], sources:[name...],
//     geometries:[[fromIdx,toIdx,sourceIdx,lat0,lon0,dlat1,dlon1,...], ...] }

import type { RawEdgeGeometry } from "../types/planner-dataset.ts";

export interface BoundingBox {
  west: number;
  south: number;
  east: number;
  north: number;
}

export interface TileLodDescriptor {
  level: number;
  tolerance_m: number;
  min_zoom: number;
}

export interface TileChunkLod {
  level: number;
  file: string;
  bytes: number;
  point_count?: number;
}

export interface TileChunk {
  /** Full-detail (LOD 0) file; also the chunk's identity. */
  file: string;
  geometry_count?: number;
  bbox: BoundingBox;
  tile?: { z: number; x: number; y: number };
  lods: TileChunkLod[];
}

export interface TileManifest {
  version: number;
  lods: TileLodDescriptor[];
  chunks: TileChunk[];
  bbox?: BoundingBox;
  total_geometry_count?: number;
}

function isChunkLod(value: unknown): value is TileChunkLod {
  return typeof value === "object" && value !== null &&
    "file" in value && typeof value.file === "string" && value.file.length > 0 &&
    "level" in value && Number.isSafeInteger(value.level) &&
    "bytes" in value && typeof value.bytes === "number" && Number.isSafeInteger(value.bytes) && value.bytes >= 0;
}

/** True for a manifest that carries spatial tiles with LODs (version >= 2). */
export function isTileManifest(manifest: unknown): manifest is TileManifest {
  if (!manifest || typeof manifest !== "object") {
    return false;
  }
  const record = manifest as Record<string, unknown>;
  if (typeof record.version !== "number" || record.version < 2) {
    return false;
  }
  if (!Array.isArray(record.lods) || !Array.isArray(record.chunks)) {
    return false;
  }
  if (!record.lods.every(lod => lod && Number.isInteger(lod.level) &&
      Number.isFinite(lod.min_zoom) && Number.isFinite(lod.tolerance_m))) return false;
  return record.chunks.every((chunk) => {
    const c = chunk as Partial<TileChunk> | null;
    if (!c?.bbox || typeof c.file !== "string" || !c.file || !Array.isArray(c.lods) || !c.lods.length) return false;
    const { west, south, east, north } = c.bbox;
    return [west, south, east, north].every(Number.isFinite) && west <= east && south <= north &&
      c.lods.every(isChunkLod);
  });
}

/**
 * Pick the LOD level for a zoom: the most detailed level whose `min_zoom` is
 * at or below the zoom. Falls back to the coarsest level below every band.
 */
export function selectLodLevel(zoom: number, lods: readonly TileLodDescriptor[]): number {
  if (lods.length === 0) {
    return 0;
  }
  const sorted = [...lods].sort((a, b) => a.level - b.level);
  for (const lod of sorted) {
    if (zoom >= lod.min_zoom) {
      return lod.level;
    }
  }
  return required(sorted.at(-1), "LOD level").level;
}

/** The chunk's file for `level`, or the nearest available level at or below detail. */
export function lodEntryFor(chunk: TileChunk, level: number): TileChunkLod {
  const exact = chunk.lods.find((entry) => entry.level === level);
  if (exact) {
    return exact;
  }
  // Prefer a more detailed level than requested, otherwise the coarsest one.
  const sorted = [...chunk.lods].sort((a, b) => a.level - b.level);
  const finer = sorted.filter((entry) => entry.level < level);
  return required(finer.at(-1) ?? sorted.at(-1), "tile LOD");
}

function bboxesIntersect(a: BoundingBox, b: BoundingBox): boolean {
  return !(a.east < b.west || a.west > b.east || a.north < b.south || a.south > b.north);
}

/** Grow a bbox by `fraction` of its width/height on every side. */
function expandBBox(box: BoundingBox, fraction: number): BoundingBox {
  const dx = (box.east - box.west) * fraction;
  const dy = (box.north - box.south) * fraction;
  return { west: box.west - dx, east: box.east + dx, south: box.south - dy, north: box.north + dy };
}

/** Squared distance (deg^2) from a point to the nearest point of a bbox. */
export function distanceSqToBBox(lat: number, lon: number, box: BoundingBox): number {
  const dx = lon < box.west ? box.west - lon : lon > box.east ? lon - box.east : 0;
  const dy = lat < box.south ? box.south - lat : lat > box.north ? lat - box.north : 0;
  return dx * dx + dy * dy;
}

export interface TileLoadRequest {
  chunk: TileChunk;
  lod: TileChunkLod;
  pinned: boolean;
  /** Distance key used for ordering (smaller = sooner). */
  distance: number;
}

export interface TilePlanInput {
  chunks: readonly TileChunk[];
  lods: readonly TileLodDescriptor[];
  pinnedOnly?: boolean;
  viewport: BoundingBox;
  zoom: number;
  center: { lat: number; lon: number };
  /** chunk.file -> finest level already loaded (smaller = more detail). */
  loaded: ReadonlyMap<string, number>;
  /** Regions that must stay loaded (trip segments). */
  pinned?: readonly BoundingBox[];
  /** Fraction of the viewport added on every side. Default 0.25. */
  marginFraction?: number;
}

export interface TilePlan {
  level: number;
  /** Tiles to fetch now, highest priority first. */
  requests: TileLoadRequest[];
  /** Every tile that is wanted at this view (loaded or not): protect from cancel/evict. */
  wanted: Set<string>;
}

/**
 * Decide which tiles to fetch for the current view.
 *
 * - tiles intersecting the viewport (+ margin) or a pinned region are wanted
 * - a wanted tile is satisfied if it is already loaded at the wanted level or
 *   finer (a finer copy is never replaced by a coarser one)
 * - pinned tiles sort first, then by distance from the view center
 */
export function planTileLoads(input: TilePlanInput): TilePlan {
  const margin = input.marginFraction ?? 0.25;
  const view = expandBBox(input.viewport, margin);
  const level = selectLodLevel(input.zoom, input.lods);
  const requests: TileLoadRequest[] = [];
  const wanted = new Set<string>();
  for (const chunk of input.chunks) {
    const isPinned = (input.pinned ?? []).some((box) => bboxesIntersect(chunk.bbox, box));
    if (!isPinned && (input.pinnedOnly || !bboxesIntersect(chunk.bbox, view))) {
      continue;
    }
    wanted.add(chunk.file);
    const loadedLevel = input.loaded.get(chunk.file);
    const lod = lodEntryFor(chunk, level);
    if (loadedLevel !== undefined && loadedLevel <= lod.level) {
      continue;
    }
    requests.push({
      chunk,
      lod,
      pinned: isPinned,
      distance: distanceSqToBBox(input.center.lat, input.center.lon, chunk.bbox)
    });
  }
  requests.sort((a, b) => {
    if (a.pinned !== b.pinned) {
      return a.pinned ? -1 : 1;
    }
    return a.distance - b.distance || a.chunk.file.localeCompare(b.chunk.file);
  });
  return { level, requests, wanted };
}

function stringTable(value: unknown): value is string[] {
  return Array.isArray(value) && value.every(item => typeof item === "string");
}

function isDeltaRow(row: unknown): row is [number, number, number, number, number, ...number[]] {
  return Array.isArray(row) && row.length >= 5 && row.length % 2 === 1 && row.every(Number.isSafeInteger);
}

/** Decode one tile file (version 2 delta-e5) or a legacy bare array. */
export function decodeTilePayload(payload: unknown): RawEdgeGeometry[] {
  const record = Array.isArray(payload) ? { geometries: payload } : payload;
  if (!record || typeof record !== "object" || !("geometries" in record) || !Array.isArray(record.geometries)) {
    throw new Error("geometry tile payload is not a recognised shape");
  }
  if (!("version" in record) || record.version !== 2) {
    assertRuntimeEdgeGeometries(record, "legacy tile", true);
    return record.geometries;
  }
  if (!("cities" in record) || !("sources" in record) ||
      !stringTable(record.cities) || !stringTable(record.sources)) throw new Error("Invalid tile dictionaries");
  const { cities, sources } = record;
  const out: RawEdgeGeometry[] = [];
  for (const row of record.geometries) {
    if (!Array.isArray(row) || row.length < 5) throw new Error("geometry tile row is too short");
    if (!isDeltaRow(row)) throw new Error("Invalid tile coordinate row");
    const [a, b, sourceIndex, startLat, startLon] = row;
    const from = cities[a], to = cities[b], source = sources[sourceIndex];
    if (from === undefined || to === undefined || source === undefined) {
      throw new Error("geometry tile row references an unknown city/source index");
    }
    const points: RawEdgeGeometry["points"] = [];
    let lat = startLat;
    let lon = startLon;
    points.push({ lat_e5: lat, lon_e5: lon });
    for (let i = 5; i + 1 < row.length; i += 2) {
      lat += required(row[i], "latitude delta");
      lon += required(row[i + 1], "longitude delta");
      points.push({ lat_e5: lat, lon_e5: lon });
    }
    out.push({ from_city_id: from, to_city_id: to, source, points });
  }
  return out;
}

export interface TileCacheEntry {
  chunkFile: string;
  level: number;
  bytes: number;
  /** `from|to` pairs the tile contributed, so eviction can reset them. */
  pairs: Array<[string, string]>;
}

/**
 * LRU accounting for applied tiles. It tracks byte cost only; the geometry
 * itself lives in the planner. `evict` returns the entries to drop (oldest
 * first) so the total fits `maxBytes`, never touching `protectedFiles`.
 */
export class TileLru {
  private readonly entries = new Map<string, TileCacheEntry>();
  private total = 0;

  private readonly maxBytes: number;

  constructor(maxBytes: number) {
    this.maxBytes = maxBytes;
  }

  get totalBytes(): number {
    return this.total;
  }

  get size(): number {
    return this.entries.size;
  }

  has(chunkFile: string): boolean {
    return this.entries.has(chunkFile);
  }

  level(chunkFile: string): number | undefined {
    return this.entries.get(chunkFile)?.level;
  }

  /** chunk.file -> level for every resident tile (input to planTileLoads). */
  levels(): Map<string, number> {
    const out = new Map<string, number>();
    for (const [file, entry] of this.entries) {
      out.set(file, entry.level);
    }
    return out;
  }

  /** Mark a tile as recently used. */
  touch(chunkFile: string): void {
    const entry = this.entries.get(chunkFile);
    if (entry) {
      this.entries.delete(chunkFile);
      this.entries.set(chunkFile, entry);
    }
  }

  /** Insert or replace a tile (becomes most recently used). */
  set(entry: TileCacheEntry): void {
    const previous = this.entries.get(entry.chunkFile);
    if (previous) {
      this.total -= previous.bytes;
      this.entries.delete(entry.chunkFile);
    }
    this.entries.set(entry.chunkFile, entry);
    this.total += entry.bytes;
  }

  delete(chunkFile: string): TileCacheEntry | undefined {
    const entry = this.entries.get(chunkFile);
    if (entry) {
      this.entries.delete(chunkFile);
      this.total -= entry.bytes;
    }
    return entry;
  }

  /** Remove and return least-recently-used entries until under the cap. */
  evict(protectedFiles: ReadonlySet<string>): TileCacheEntry[] {
    const evicted: TileCacheEntry[] = [];
    if (this.total <= this.maxBytes) {
      return evicted;
    }
    for (const [file, entry] of [...this.entries]) {
      if (this.total <= this.maxBytes) {
        break;
      }
      if (protectedFiles.has(file)) {
        continue;
      }
      this.entries.delete(file);
      this.total -= entry.bytes;
      evicted.push(entry);
    }
    return evicted;
  }
}

/** Plain-JSON shape of a pre-tile (version 1) edge-geometry manifest. */
interface LegacyManifestLike {
  chunks?: Array<{ file: string; geometry_count?: number; bbox?: BoundingBox }>;
  total_geometry_count?: number;
}

const WORLD_BBOX: BoundingBox = { west: -180, south: -90, east: 180, north: 90 };

/**
 * View a legacy manifest (arbitrary size-based chunks, optional bbox, no LODs)
 * as a single-LOD tile manifest. Chunks without a bbox are treated as covering
 * the world, i.e. always wanted: the pre-tile "fetch everything" behaviour.
 */
export function legacyManifestToTiles(manifest: LegacyManifestLike): TileManifest {
  const chunks = (manifest.chunks ?? []).map((chunk): TileChunk => ({
    file: chunk.file,
    geometry_count: chunk.geometry_count,
    bbox: chunk.bbox ?? WORLD_BBOX,
    lods: [{ level: 0, file: chunk.file, bytes: (chunk.geometry_count ?? 0) * 1_000 }]
  }));
  return {
    version: 1,
    lods: [{ level: 0, tolerance_m: 0, min_zoom: 0 }],
    chunks,
    total_geometry_count: manifest.total_geometry_count
  };
}

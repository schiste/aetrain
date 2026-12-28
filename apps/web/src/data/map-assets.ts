import type { PlannerCity, PlannerStation } from "../types/planner-dataset.ts";

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function scaled(value: unknown): value is Record<string, unknown> & { scale: number } {
  return record(value) && typeof value.scale === "number" && Number.isFinite(value.scale) && value.scale > 0;
}

function coordinate(value: unknown, limit: number): value is number {
  return typeof value === "number" && Math.abs(value) <= limit;
}

// The compact snapshot stores latitude before longitude. The atlas reverses them.
export function snapshotStations(
  data: unknown, version: string, cities: readonly Pick<PlannerCity, "id" | "name">[]
): PlannerStation[] {
  if (!record(data) || data.version !== version || !Array.isArray(data.stations)) {
    throw new Error("Invalid station layer or dataset version");
  }
  return data.stations.map((row: unknown) => {
    if (!Array.isArray(row) || row.length !== 5) throw new Error("Invalid station row");
    const [stationId, name, cityIndex, lat, lon]: unknown[] = row;
    if (typeof cityIndex !== "number" || !Number.isSafeInteger(cityIndex) || cityIndex < 0) {
      throw new Error("Invalid station city index");
    }
    const city = cities[cityIndex];
    if (!city || typeof stationId !== "string" || typeof name !== "string" ||
        !coordinate(lat, 90) || !coordinate(lon, 180)) throw new Error("Invalid station fields");
    return { stationId, name, cityIndex, lat, lon, cityId: city.id, cityName: city.name };
  });
}

interface OverviewTile {
  minX: number;
  maxX: number;
  minY: number;
  maxY: number;
  path: string;
}

function ordered(a: unknown, b: unknown): boolean {
  return typeof a === "number" && typeof b === "number" && Number.isFinite(a) && Number.isFinite(b) && a <= b;
}

export function railOverview(data: unknown, version: string) {
  function tile(value: unknown): value is OverviewTile {
    return record(value) && typeof value.path === "string" &&
      ordered(value.minX, value.maxX) && ordered(value.minY, value.maxY);
  }
  if (!scaled(data) || data.version !== version || !Array.isArray(data.tiles) ||
      !data.tiles.length || !data.tiles.every(tile)) throw new Error("Invalid rail overview");
  return { scale: data.scale, tiles: data.tiles };
}

export function trackMap(data: unknown) {
  if (!scaled(data) || typeof data.path !== "string") throw new Error("Invalid track map");
  return { path: data.path, scale: data.scale };
}

export type Box = [number, number, number, number];
export type Tile = [...Box, string, string];

function bounds(row: unknown[]): boolean {
  const [w, s, e, n] = row;
  return coordinate(w, 180) && coordinate(e, 180) && w <= e &&
    coordinate(s, 90) && coordinate(n, 90) && s <= n;
}

export function atlasIndex(data: unknown): { scale: number; regions: Record<string, Box> } {
  if (!scaled(data) || !record(data.regions)) throw new Error("Invalid rail atlas");
  function isBox(value: unknown): value is Box {
    return Array.isArray(value) && value.length === 4 && bounds(value);
  }
  const regions: Record<string, Box> = {};
  for (const [code, box] of Object.entries(data.regions)) {
    if (!/^[A-Z-]+$/.test(code) || !isBox(box)) {
      throw new Error("Invalid atlas region");
    }
    regions[code] = box;
  }
  return { scale: data.scale, regions };
}

export function atlasTiles(data: unknown): Tile[] {
  function tile(row: unknown): row is Tile {
    return Array.isArray(row) && row.length === 6 && bounds(row) &&
      typeof row[4] === "string" && /^[A-Z0-9-]+\.txt$/.test(row[4]) && typeof row[5] === "string";
  }
  if (!record(data) || !Array.isArray(data.tiles) || !data.tiles.every(tile)) {
    throw new Error("Invalid atlas tiles");
  }
  return data.tiles;
}

type AtlasStation = [string, number, number];

export function atlasStations(data: unknown): Record<string, AtlasStation[]> {
  if (!record(data)) throw new Error("Invalid atlas stations");
  const stations: Record<string, AtlasStation[]> = {};
  function station(row: unknown): row is AtlasStation {
    return Array.isArray(row) && row.length === 3 && typeof row[0] === "string" &&
      coordinate(row[1], 180) && coordinate(row[2], 90);
  }
  for (const [code, rows] of Object.entries(data)) {
    if (!/^[A-Z-]+$/.test(code) || !Array.isArray(rows) || !rows.every(station)) {
      throw new Error("Invalid atlas station list");
    }
    stations[code] = rows;
  }
  return stations;
}

type PackedRing = [scale: number, ...deltas: number[]];
export type PackedCountry = [code: string, polygons: PackedRing[][]];

interface BoundaryFeature {
  properties: { cc: string };
  geometry: { type: string; coordinates: number[][][][] };
}

// The source contains both three- and five-decimal rings. Keep small deltas
// for the common case and reject precision loss when the source is refreshed.
function packRing(ring: number[][]): PackedRing {
  const scale = ring.every(point => point.every(n => Math.round(n * 1000) / 1000 === n))
    ? 1000 : 100000;
  const result: PackedRing = [scale];
  let x = 0, y = 0;
  for (const point of ring) {
    const [lon, lat] = point;
    if (point.length !== 2 || lon === undefined || lat === undefined) throw new Error("Invalid border point");
    const nextX = Math.round(lon * scale);
    const nextY = Math.round(lat * scale);
    if (nextX / scale !== lon || nextY / scale !== lat) throw new Error("Border precision loss");
    result.push(nextX - x, nextY - y);
    x = nextX;
    y = nextY;
  }
  return result;
}

export function packBorders(data: { features: BoundaryFeature[] }): PackedCountry[] {
  return data.features.map(({ properties, geometry }) => {
    if (geometry.type !== "MultiPolygon") throw new Error(`Unsupported border shape: ${geometry.type}`);
    return [properties.cc, geometry.coordinates.map(polygon => polygon.map(packRing))];
  });
}

export function unpackRing(ring: PackedRing): number[][] {
  const points: number[][] = [];
  let x = 0, y = 0;
  for (let i = 1; i < ring.length; i += 2) {
    const dx = ring[i], dy = ring[i + 1];
    if (dx === undefined || dy === undefined) throw new Error("Incomplete border point");
    x += dx;
    y += dy;
    points.push([x / ring[0], y / ring[0]]);
  }
  return points;
}

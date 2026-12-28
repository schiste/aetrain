import { required } from "../lib/required.ts";
import type { PlannerCity } from "../types/planner-dataset.ts";
import type { MapPoint, MapSize, WorldPoint } from "./camera-model.ts";
import { lineIntersectsViewport, pointInViewport } from "./render-model.ts";
import { STRAIGHT_LINE_MAX_PATH_CHORD_RATIO, STRAIGHT_LINE_MIN_CHORD_WORLD } from "./surface-constants.ts";
import type { WorldBoundingBox } from "./surface-types.ts";

// Pure world/screen geometry helpers shared by the map renderer.

export function cityRenderPriority(city: PlannerCity): number {
  return city.interest * 1_000_000 + city.pop;
}

export function edgeRenderPriority(fromCity: PlannerCity, toCity: PlannerCity): number {
  return cityRenderPriority(fromCity) + cityRenderPriority(toCity);
}

/** Return the point at half the cumulative arc-length of a polyline.
 *  Used by drawRoutes to anchor the duration badge near the visual
 *  centre of each trip segment. For 2-point segments this is the line
 *  midpoint; for curved geometries it walks the polyline. Falls back
 *  to the first point on degenerate input. */
export function arcLengthMidpoint(points: MapPoint[]): MapPoint {
  if (points.length === 0) return { x: 0, y: 0 };
  const first = points[0];
  if (!first || points.length === 1) return first ?? { x: 0, y: 0 };
  let totalLength = 0;
  for (let index = 1; index < points.length; index += 1) {
    const previous = points[index - 1];
    const current = points[index];
    if (!previous || !current) continue;
    totalLength += Math.hypot(current.x - previous.x, current.y - previous.y);
  }
  if (totalLength === 0) return first;
  let remaining = totalLength / 2;
  for (let index = 1; index < points.length; index += 1) {
    const previous = points[index - 1];
    const current = points[index];
    if (!previous || !current) continue;
    const segmentLength = Math.hypot(current.x - previous.x, current.y - previous.y);
    if (segmentLength === 0) continue;
    if (remaining <= segmentLength) {
      const t = remaining / segmentLength;
      return {
        x: previous.x + (current.x - previous.x) * t,
        y: previous.y + (current.y - previous.y) * t
      };
    }
    remaining -= segmentLength;
  }
  return points[points.length - 1] ?? first;
}

/** Drop polyline vertices that lie within `minWorldGap` world units of the
 *  last kept vertex. Because `projectWorldToScreen` maps world→screen by a
 *  single uniform `scale` factor in every direction, a world gap of `g`
 *  always projects to `g × scale` pixels — so a caller that sizes the gap as
 *  `targetPx / scale` drops only vertices that land within `targetPx` of the
 *  kept chord on screen. At a sub-pixel `targetPx` the decimation is visually
 *  lossless at the current zoom: it thins the dense vertex runs that appear
 *  when a multi-point edge is viewed from far out, without ever straightening
 *  a bend the user could actually see. First and last vertices are always
 *  kept so endpoints stay pinned.
 *
 *  This is the curve-preserving replacement for the old motion path, which
 *  collapsed every edge to its two endpoints and flashed the whole web as a
 *  straight-line graph on each camera move. Here the curve survives at exactly
 *  the resolution the current zoom can resolve. */
export function decimateWorldByGap(
  points: readonly WorldPoint[],
  minWorldGap: number
): readonly WorldPoint[] {
  if (minWorldGap <= 0 || points.length <= 2) {
    return points;
  }
  const gapSq = minWorldGap * minWorldGap;
  const first = required(points[0], "first polyline point");
  const kept: WorldPoint[] = [first];
  let anchor = first;
  for (let index = 1; index < points.length - 1; index += 1) {
    const point = required(points[index], "polyline point");
    const dx = point.x - anchor.x;
    const dy = point.y - anchor.y;
    if (dx * dx + dy * dy >= gapSq) {
      kept.push(point);
      anchor = point;
    }
  }
  kept.push(required(points[points.length - 1], "last polyline point"));
  // Never reduce a real curve to the line joining its stations.
  return kept.length === 2 ? points : kept;
}

export function computeEdgeWorldBbox(
  fromWorld: WorldPoint,
  toWorld: WorldPoint,
  geometryWorld: WorldPoint[] | null
): WorldBoundingBox {
  let minX = Math.min(fromWorld.x, toWorld.x);
  let maxX = Math.max(fromWorld.x, toWorld.x);
  let minY = Math.min(fromWorld.y, toWorld.y);
  let maxY = Math.max(fromWorld.y, toWorld.y);
  if (geometryWorld) {
    for (const point of geometryWorld) {
      if (point.x < minX) minX = point.x;
      if (point.x > maxX) maxX = point.x;
      if (point.y < minY) minY = point.y;
      if (point.y > maxY) maxY = point.y;
    }
  }
  return { minX, maxX, minY, maxY };
}

/**
 * Heuristic: returns true when the edge is long AND nearly perfectly
 * straight, which is the signature of an upstream straight-line
 * interpolation rather than authored shape data. The background draw
 * uses this to skip the worst offenders entirely.
 *
 * "Long" is measured by the chord (from→to) in mercator world units —
 * 1.0 is the world's circumference at the equator, so the threshold
 * around 0.005 lands at roughly 130 km of ground distance at 50°N.
 * "Straight" is path-length / chord-length: a perfect straight line is
 * 1.000, a moderately curved one is 1.05–1.30, and authored European
 * rail between major hubs almost always sits above 1.05. Anything under
 * 1.02 is suspect.
 *
 * The two-condition guard ("long AND straight") matters: legitimate
 * short straight runs exist (commuter segments, tunnel approaches,
 * dead-flat coastal track) and must not get hidden. The chord threshold
 * is the safety net.
 */
export function isStraightLineSuspect(
  fromWorld: WorldPoint,
  toWorld: WorldPoint,
  geometryWorld: WorldPoint[] | null
): boolean {
  const chordDx = toWorld.x - fromWorld.x;
  const chordDy = toWorld.y - fromWorld.y;
  const chord = Math.sqrt(chordDx * chordDx + chordDy * chordDy);
  if (chord <= STRAIGHT_LINE_MIN_CHORD_WORLD) {
    return false;
  }
  const points = geometryWorld && geometryWorld.length >= 2
    ? geometryWorld
    : [fromWorld, toWorld];
  let pathLength = 0;
  let previous = points[0];
  if (!previous) {
    // Unreachable given the `length >= 2` guard above, but the type
    // checker needs the narrowing.
    return false;
  }
  for (let i = 1; i < points.length; i += 1) {
    const current = points[i];
    if (!current) continue;
    const dx = current.x - previous.x;
    const dy = current.y - previous.y;
    pathLength += Math.sqrt(dx * dx + dy * dy);
    previous = current;
  }
  // A degenerate (zero-chord) edge never reaches here — the chord check
  // above guards it — so the divide is safe.
  return pathLength / chord < STRAIGHT_LINE_MAX_PATH_CHORD_RATIO;
}

export function computeViewportWorldBbox(
  cameraWorld: WorldPoint,
  cameraScale: number,
  size: MapSize,
  paddingPx: number
): WorldBoundingBox {
  // World units per pixel = 1 / scale. Inflate the visible window by
  // the LOD padding (a screen-space margin we let the network lap into
  // before culling kicks in).
  const halfWorldX = (size.x / 2 + paddingPx) / cameraScale;
  const halfWorldY = (size.y / 2 + paddingPx) / cameraScale;
  return {
    minX: cameraWorld.x - halfWorldX,
    maxX: cameraWorld.x + halfWorldX,
    minY: cameraWorld.y - halfWorldY,
    maxY: cameraWorld.y + halfWorldY
  };
}

export function worldBboxIntersectsViewport(
  edge: WorldBoundingBox,
  viewport: WorldBoundingBox
): boolean {
  return !(
    edge.maxX < viewport.minX
    || edge.minX > viewport.maxX
    || edge.maxY < viewport.minY
    || edge.minY > viewport.maxY
  );
}

export function polylineIntersectsViewport(
  points: MapPoint[],
  size: MapSize,
  padding: number
): boolean {
  if (points.some((point) => pointInViewport(point, size, padding))) {
    return true;
  }

  for (let index = 1; index < points.length; index += 1) {
    const previous = points[index - 1];
    const current = points[index];
    if (!previous || !current) continue;
    if (lineIntersectsViewport(previous, current, size, padding)) {
      return true;
    }
  }

  return false;
}

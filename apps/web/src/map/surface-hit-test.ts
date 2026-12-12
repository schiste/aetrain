import type { MapPoint } from "./camera-model.ts";
import type { SurfaceContext } from "./surface-context.ts";
import type { RouteSegmentRender } from "./surface-types.ts";

export interface StationHit extends MapPoint {
  name: string;
  detail: string;
  cityId?: string;
  select?: () => void;
}

// Each canvas refreshes its own screen positions on draw. Never search the
// country-wide station catalogue on pointermove.
export function hitStation(ctx: Pick<SurfaceContext, "stationHits" | "atlasHits">, point: MapPoint, radius = 9) {
  let nearest: StationHit | undefined;
  let best = radius * radius;
  for (const layer of [ctx.stationHits, ctx.atlasHits]) {
    for (const entry of layer) {
      const d = (point.x - entry.x) ** 2 + (point.y - entry.y) ** 2;
      if (d < best) {
        best = d;
        nearest = entry;
      }
    }
  }
  return nearest;
}

/** Pixel distance threshold for "the cursor is on this segment". Wide
 *  enough to be forgiving on a dashed line, narrow enough that it
 *  doesn't trigger when the cursor is just near an unrelated segment. */
export const SEGMENT_HIT_THRESHOLD_PX = 10;

export function hitTestRouteSegments(
  segments: readonly RouteSegmentRender[],
  point: MapPoint
): RouteSegmentRender | null {
  let bestSegment: RouteSegmentRender | null = null;
  let bestDistance = SEGMENT_HIT_THRESHOLD_PX;
  for (const segment of segments) {
    const distance = distanceFromPointToPolyline(point, segment.points);
    if (distance < bestDistance) {
      bestDistance = distance;
      bestSegment = segment;
    }
  }
  return bestSegment;
}

// Generalized over the structural {x, y} shape so it serves both screen-space
// hit-testing (MapPoint) and world-space reveal proximity (WorldPoint) — both
// are structurally identical, so widening the param avoids duplicating the
// point-to-segment math. Distance is returned in the same units as the inputs.
export function distanceFromPointToPolyline(
  p: { x: number; y: number },
  points: readonly { x: number; y: number }[]
): number {
  if (points.length === 0) return Number.POSITIVE_INFINITY;
  if (points.length === 1) {
    const only = points[0];
    return only ? Math.hypot(p.x - only.x, p.y - only.y) : Number.POSITIVE_INFINITY;
  }
  let min = Number.POSITIVE_INFINITY;
  for (let index = 1; index < points.length; index += 1) {
    const a = points[index - 1];
    const b = points[index];
    if (!a || !b) continue;
    const dx = b.x - a.x;
    const dy = b.y - a.y;
    const lenSq = dx * dx + dy * dy;
    let t = 0;
    if (lenSq > 0) {
      t = ((p.x - a.x) * dx + (p.y - a.y) * dy) / lenSq;
      if (t < 0) t = 0;
      else if (t > 1) t = 1;
    }
    const cx = a.x + t * dx;
    const cy = a.y + t * dy;
    const d = Math.hypot(p.x - cx, p.y - cy);
    if (d < min) min = d;
  }
  return min;
}

interface FocusCandidate {
  x: number;
  y: number;
  city: { id: string; interest: number };
}

/**
 * Initial keyboard-navigation target: the candidate nearest the viewport
 * centre, biased by city interest (8px per interest point) so a notable city
 * beats a suburb at a similar distance. Returns null when there are none.
 */
export function pickInitialFocusCity<T extends FocusCandidate>(
  candidates: readonly T[],
  size: { x: number; y: number }
): T | null {
  const cx = size.x / 2;
  const cy = size.y / 2;
  let best: T | null = null;
  let bestScore = Infinity;
  for (const entry of candidates) {
    const dist = Math.hypot(entry.x - cx, entry.y - cy);
    const score = dist - entry.city.interest * 8;
    if (score < bestScore) {
      bestScore = score;
      best = entry;
    }
  }
  return best;
}

/**
 * Nearest candidate from `current` in the screen-space direction (dx, dy).
 * Candidates outside a +-60 degree cone (dot product < 0.5 with the unit
 * vector to the candidate) are rejected; ties go to the geometrically closer
 * one. `current` itself and coincident points are skipped.
 */
export function findNearestInDirection<T extends FocusCandidate>(
  candidates: readonly T[],
  current: T,
  dx: number,
  dy: number
): T | null {
  const minDot = 0.5; // ~cos(60deg)
  let best: T | null = null;
  let bestDist = Infinity;
  for (const entry of candidates) {
    if (entry === current) continue;
    const vx = entry.x - current.x;
    const vy = entry.y - current.y;
    const dist = Math.hypot(vx, vy);
    if (dist === 0) continue;
    const dot = (vx * dx + vy * dy) / dist;
    if (dot < minDot) continue;
    if (dist < bestDist) {
      bestDist = dist;
      best = entry;
    }
  }
  return best;
}


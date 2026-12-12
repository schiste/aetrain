import type { WorldPoint } from "./camera-model.ts";
import { pointInViewport } from "./render-model.ts";
import { PLACE_REVEAL_RADIUS_WORLD, REGISTRY_PLACE_COLOR, REGISTRY_PLACE_LAYER_FULL_ZOOM, REGISTRY_PLACE_LAYER_MIN_ZOOM, REGISTRY_PLACE_RING_RADIUS_PX, SERVICE_PLACE_COLOR, SERVICE_PLACE_DOT_RADIUS_PX, SERVICE_PLACE_LAYER_FULL_ZOOM, SERVICE_PLACE_LAYER_MIN_ZOOM } from "./surface-constants.ts";
import type { SurfaceContext } from "./surface-context.ts";
import { diagnostics } from "./surface-diagnostics.ts";
import { toCanvasColor } from "./surface-draw-utils.ts";
import { distanceFromPointToPolyline } from "./surface-hit-test.ts";
import { createDirtyFlags } from "./surface-planner-state.ts";
import { scheduleRender } from "./surface-scheduler.ts";
import type { MapFrame } from "./surface-types.ts";

// --- Service-place reveal: world-space proximity to loaded rail geometry ---
//
// A service-place reveals only when it sits within PLACE_REVEAL_RADIUS_WORLD of
// a rail-edge polyline that has actually streamed in. Brute-forcing every place
// against every loaded segment would be O(places × segments) on each chunk/geo
// merge, so we bucket segments into a coarse hash grid whose cell size equals
// the reveal radius. A place then only consults its own cell + the 8 neighbours
// to find every segment that could be within range — turning the per-place test
// into a near-constant-time gather.

/** One rail-edge polyline segment in mercator world space. */
export type WorldSegment = readonly [WorldPoint, WorldPoint];

/**
 * Hash-grid cell key for a world point. With cellSize === the reveal radius, a
 * point within `radius` of a segment is guaranteed to fall in that segment's
 * cell or one of its 8 neighbours (segments are bucketed by both endpoints).
 * Floors to an integer lattice; the `${cx}:${cy}` string is the Map key.
 */
export function worldCellKey(point: { x: number; y: number }, cellSize: number): string {
  const cx = Math.floor(point.x / cellSize);
  const cy = Math.floor(point.y / cellSize);
  return `${cx}:${cy}`;
}

/**
 * Reveal predicate — does the service-place at `placeWorld` sit "on a loaded
 * rail route"? `grid` buckets the segments of every edge whose real geometry
 * has streamed in, keyed by worldCellKey(·, cellSize). The place reveals when
 * it is within `radius` (world units) of any such segment.
 *
 * Gather strategy: a place within `radius` of a segment must share that
 * segment's cell or one of the 8 neighbours — cellSize === radius and
 * both-endpoint bucketing guarantee it. So we sweep cx-1..cx+1 / cy-1..cy+1
 * around the place's own cell, union the segment lists, and return true as soon
 * as distanceFromPointToPolyline(placeWorld, segment) <= radius. The radius
 * itself (PLACE_REVEAL_RADIUS_WORLD) is the feel-knob: how tightly a stop must
 * hug the line before it lights up.
 */
export function isPlaceOnLoadedRoute(
  placeWorld: WorldPoint,
  grid: Map<string, WorldSegment[]>,
  cellSize: number,
  radius: number
): boolean {
  // The place's own lattice cell. Sweeping ±1 in each axis covers the only
  // cells a within-radius segment can have been bucketed into (cellSize ===
  // radius, segments bucketed by both endpoints), so this 3×3 block is the
  // complete-yet-tight candidate set.
  const cx = Math.floor(placeWorld.x / cellSize);
  const cy = Math.floor(placeWorld.y / cellSize);
  for (let dx = -1; dx <= 1; dx += 1) {
    for (let dy = -1; dy <= 1; dy += 1) {
      const bucket = grid.get(`${cx + dx}:${cy + dy}`);
      if (!bucket) {
        continue;
      }
      for (const segment of bucket) {
        // Point-to-segment (a 2-point polyline) — the stop hugs the drawn
        // line itself, not just its vertices, so dots land along the corridor
        // rather than clustering at bends.
        if (distanceFromPointToPolyline(placeWorld, segment) <= radius) {
          return true;
        }
      }
    }
  }
  return false;
}

// Service-places (replacement-bus stops) revealed along loaded rail. We
// iterate only the precomputed revealed set — the proximity work already ran
// off the render path in recomputeRevealedServicePlaces — so the draw loop is
// just world→screen + viewport cull + a dot, mirroring drawStations. The dot
// is smaller and cyan so it reads as subordinate to a city marker.
export function drawServicePlaces(ctx: SurfaceContext, frame: MapFrame): void {
  if (
    ctx.revealedServicePlaceIndexes.size === 0 ||
    frame.zoom <= SERVICE_PLACE_LAYER_MIN_ZOOM
  ) {
    return;
  }
  const fadeSpan = Math.max(
    0.001,
    SERVICE_PLACE_LAYER_FULL_ZOOM - SERVICE_PLACE_LAYER_MIN_ZOOM
  );
  const opacity = Math.min(1, (frame.zoom - SERVICE_PLACE_LAYER_MIN_ZOOM) / fadeSpan);
  if (opacity <= 0) {
    return;
  }

  ctx.cityContext.save();
  ctx.cityContext.fillStyle = toCanvasColor(SERVICE_PLACE_COLOR, 0.75 * opacity);
  for (const index of ctx.revealedServicePlaceIndexes) {
    const world = ctx.servicePlaceWorld[index];
    if (!world) {
      continue;
    }
    const point = frame.projectWorld(world);
    if (!pointInViewport(point, frame.size, frame.lod.cityPadding)) {
      continue;
    }
    const place = ctx.servicePlaces[index];
    if (place) ctx.stationHits.push({ ...point, name: place.displayName, detail: "Rail replacement stop" });
    ctx.cityContext.beginPath();
    ctx.cityContext.arc(point.x, point.y, SERVICE_PLACE_DOT_RADIUS_PX, 0, Math.PI * 2);
    ctx.cityContext.fill();
  }
  ctx.cityContext.restore();
}

// Standalone authority municipalities — the 4 registry-places with no linked
// city. Drawn as a hollow ring (stroke, no fill) so they read as a "place of
// record" rather than a bus stop, and gated to a lower zoom band since there
// are so few and each adds genuinely new geography.
export function drawRegistryPlaces(ctx: SurfaceContext, frame: MapFrame): void {
  if (
    ctx.registryPlaceWorld.length === 0 ||
    frame.zoom <= REGISTRY_PLACE_LAYER_MIN_ZOOM
  ) {
    return;
  }
  const fadeSpan = Math.max(
    0.001,
    REGISTRY_PLACE_LAYER_FULL_ZOOM - REGISTRY_PLACE_LAYER_MIN_ZOOM
  );
  const opacity = Math.min(1, (frame.zoom - REGISTRY_PLACE_LAYER_MIN_ZOOM) / fadeSpan);
  if (opacity <= 0) {
    return;
  }

  ctx.cityContext.save();
  ctx.cityContext.lineWidth = 1.5;
  ctx.cityContext.strokeStyle = toCanvasColor(REGISTRY_PLACE_COLOR, 0.9 * opacity);
  for (const [index, world] of ctx.registryPlaceWorld.entries()) {
    const point = frame.projectWorld(world);
    if (!pointInViewport(point, frame.size, frame.lod.cityPadding)) {
      continue;
    }
    ctx.cityContext.beginPath();
    const place = ctx.registryPlaces[index];
    if (place) ctx.stationHits.push({ ...point, name: place.displayName, detail: "Municipality" });
    ctx.cityContext.arc(point.x, point.y, REGISTRY_PLACE_RING_RADIUS_PX, 0, Math.PI * 2);
    ctx.cityContext.stroke();
  }
  ctx.cityContext.restore();
}

// Bucket the segments of every edge carrying *real* streamed geometry into a
// world-space hash grid (cell size === reveal radius). Rebuilt from scratch
// each recompute — cheap relative to the per-place tests it replaces, and it
// keeps the grid honest as geometry merges in. Stub/fallback chords
// (length <= 2) are excluded so we never reveal a stop along a fabricated line.
export function buildLoadedEdgeSegmentGrid(ctx: SurfaceContext): Map<string, WorldSegment[]> {
  const grid = new Map<string, WorldSegment[]>();
  const cellSize = PLACE_REVEAL_RADIUS_WORLD;
  const push = (key: string, segment: WorldSegment): void => {
    const bucket = grid.get(key);
    if (bucket) {
      bucket.push(segment);
    } else {
      grid.set(key, [segment]);
    }
  };
  for (const edge of ctx.edgeRefs) {
    const geometry = edge.geometryWorld;
    if (!geometry || geometry.length <= 2) {
      continue;
    }
    for (let index = 1; index < geometry.length; index += 1) {
      const a = geometry[index - 1];
      const b = geometry[index];
      if (!a || !b) {
        continue;
      }
      const segment: WorldSegment = [a, b];
      const keyA = worldCellKey(a, cellSize);
      push(keyA, segment);
      const keyB = worldCellKey(b, cellSize);
      if (keyB !== keyA) {
        push(keyB, segment);
      }
    }
  }
  return grid;
}

// Recompute which service-places sit on a loaded route. Runs off the render
// path — only on chunk arrival (setServicePlaceChunk) or geometry merge
// (refreshGeometry) — so the 60fps draw never pays for proximity work. The
// reveal is monotonic in practice: streamed geometry is kept, so the set only
// grows. We trigger a cities-layer redraw (not a render-plan invalidation —
// places don't participate in the plan) only when the revealed set changed.
export function recomputeRevealedServicePlaces(ctx: SurfaceContext): void {
  if (ctx.servicePlaceWorld.length === 0) {
    return;
  }
  const grid = buildLoadedEdgeSegmentGrid(ctx);
  const revealed = new Set<number>();
  for (let index = 0; index < ctx.servicePlaceWorld.length; index += 1) {
    const world = ctx.servicePlaceWorld[index];
    if (
      world &&
      isPlaceOnLoadedRoute(world, grid, PLACE_REVEAL_RADIUS_WORLD, PLACE_REVEAL_RADIUS_WORLD)
    ) {
      revealed.add(index);
    }
  }
  const changed = revealed.size !== ctx.revealedServicePlaceIndexes.size;
  ctx.revealedServicePlaceIndexes = revealed;
  diagnostics.info("recomputed revealed service-places", {
    service_place_count: ctx.servicePlaceWorld.length,
    revealed_count: revealed.size,
    loaded_segment_cells: grid.size,
    changed
  });
  if (changed) {
    scheduleRender(ctx, "service-place-reveal", createDirtyFlags({ cities: true }));
  }
}

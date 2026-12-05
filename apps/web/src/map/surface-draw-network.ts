import type { PlannerSegment } from "../types/planner-engine.ts";
import { mercatorProject, scaleForZoom, type MapPoint, type WorldPoint } from "./camera-model.ts";
import {
  INTERACTION_NETWORK_EDGE_BUDGET,
  LANDMASS_FILL_COLOR,
  OCEAN_FILL_COLOR,
  UNCOVERED_HATCH_COLOR,
  UNCOVERED_HATCH_SIZE_PX,
  UNCOVERED_LANDMASS_FILL_COLOR
} from "./surface-constants.ts";
import type { SurfaceContext } from "./surface-context.ts";
import { clearCanvas, drawSegmentDurationBadge, tracePoints, traceWorldRing } from "./surface-draw-utils.ts";
import { arcLengthMidpoint, decimateWorldByGap, polylineIntersectsViewport, worldBboxIntersectsViewport } from "./surface-geometry.ts";
import { isInteractingWithCamera } from "./surface-interaction.ts";
import { recordFrameMetric } from "./surface-scheduler.ts";
import type { MapFrame, RouteSegmentRender } from "./surface-types.ts";

export function drawLandmass(ctx: SurfaceContext, frame: MapFrame): void {
  clearCanvas(ctx.backgroundContext, ctx.backgroundCanvas);
  ctx.backgroundContext.save();
  ctx.backgroundContext.fillStyle = OCEAN_FILL_COLOR;
  ctx.backgroundContext.fillRect(0, 0, frame.size.x, frame.size.y);
  ctx.backgroundContext.fillStyle = LANDMASS_FILL_COLOR;

  for (const polygon of ctx.landmassPolygons) {
    ctx.backgroundContext.beginPath();
    for (const ring of polygon) {
      traceWorldRing(ctx.backgroundContext, ring, frame);
    }
    ctx.backgroundContext.fill("evenodd");
  }

  drawUncoveredLandmass(ctx, frame);

  ctx.backgroundContext.restore();
  recordFrameMetric(ctx, "landmass-layer-draw", ctx.landmassPolygons.length, {
    polygon_count: ctx.landmassPolygons.length,
    zoom: frame.zoom
  });
}

const hatchPatterns = new WeakMap<CanvasRenderingContext2D, CanvasPattern | null>();

function hatchPatternFor(context: CanvasRenderingContext2D): CanvasPattern | null {
  if (hatchPatterns.has(context)) {
    return hatchPatterns.get(context) ?? null;
  }
  const tile = document.createElement("canvas");
  tile.width = UNCOVERED_HATCH_SIZE_PX;
  tile.height = UNCOVERED_HATCH_SIZE_PX;
  const tileContext = tile.getContext("2d");
  let pattern: CanvasPattern | null = null;
  if (tileContext) {
    tileContext.strokeStyle = UNCOVERED_HATCH_COLOR;
    tileContext.lineWidth = 1;
    tileContext.beginPath();
    // Diagonal that tiles seamlessly (corner-to-corner plus its wrap-around ends).
    const size = UNCOVERED_HATCH_SIZE_PX;
    tileContext.moveTo(-1, size + 1);
    tileContext.lineTo(size + 1, -1);
    tileContext.moveTo(-1, 1);
    tileContext.lineTo(1, -1);
    tileContext.moveTo(size - 1, size + 1);
    tileContext.lineTo(size + 1, size - 1);
    tileContext.stroke();
    pattern = context.createPattern(tile, "repeat");
  }
  hatchPatterns.set(context, pattern);
  return pattern;
}

/** Dim + hatch the landmass of countries without dataset coverage. */
function drawUncoveredLandmass(ctx: SurfaceContext, frame: MapFrame): void {
  if (ctx.uncoveredLandmassPolygons.length === 0) {
    return;
  }
  const context = ctx.backgroundContext;
  const pattern = hatchPatternFor(context);
  for (const polygon of ctx.uncoveredLandmassPolygons) {
    context.beginPath();
    for (const ring of polygon) {
      traceWorldRing(context, ring, frame);
    }
    context.fillStyle = UNCOVERED_LANDMASS_FILL_COLOR;
    context.fill("evenodd");
    if (pattern) {
      context.fillStyle = pattern;
      context.fill("evenodd");
    }
  }
}

export function drawBackgroundNetwork(ctx: SurfaceContext, frame: MapFrame): void {
  clearCanvas(ctx.networkContext, ctx.networkCanvas);

  // Hide the rail web until its real (chunk-loaded) geometry has merged. On
  // a cold load the dataset paints fast with synthesized straight-line
  // fallback geometry — a 2-point from→to chord per edge — and drawing that
  // rendered the whole network as a straight-line graph for the ~10s until
  // the deferred geometry chunks stream in and refreshGeometry() flips the
  // flag. Showing no network reads as honest "still loading"; showing a
  // straight web reads as broken. refreshGeometry() schedules a network
  // redraw when it flips the flag, so the curved web appears as soon as it
  // lands.
  if (!ctx.networkGeometryLoaded) {
    recordFrameMetric(ctx, "network-layer-draw", 0, {
      drawn_edges: 0,
      geometry_loaded: false,
      zoom: frame.zoom
    });
    return;
  }

  ctx.networkContext.save();
  ctx.networkContext.lineCap = "butt";

  // Edge styling has two flavors: high-confidence (solid, 0.5 alpha,
  // 0.6 px) and low-confidence (dotted, 0.3 alpha, 0.4 px). The flag
  // lives on PreparedEdge, set at prep time from geometry shape. We
  // switch canvas state lazily — only when the flag flips between
  // adjacent edges — to keep the 39k-edge hot loop cheap. The edge
  // list is sorted by renderPriority, not confidence, so flips happen
  // but are uncorrelated with screen position; this is still cheaper
  // than per-edge state writes, and the lazy switch reads cleaner
  // than batching into two passes (which would also disturb the
  // render-priority paint order).
  let currentIsLowConfidence: boolean | null = null;
  const applyConfidenceStyle = (isLowConfidence: boolean): void => {
    if (isLowConfidence === currentIsLowConfidence) {
      return;
    }
    currentIsLowConfidence = isLowConfidence;
    if (isLowConfidence) {
      // Slate-500 at low alpha over the #151d2e basemap composites to a
      // muted gray-blue, well clear of the fill (the old (30,41,59) stroke
      // sat only ~6 RGB units above it and read as invisible).
      ctx.networkContext.strokeStyle = "rgba(71,85,105,0.45)";
      ctx.networkContext.lineWidth = 0.7;
      // Tight 1px-on / 2px-off pattern — reads as dots at this line
      // width without looking like a long dash.
      ctx.networkContext.setLineDash([1, 2]);
    } else {
      ctx.networkContext.strokeStyle = "rgba(71,85,105,0.70)";
      ctx.networkContext.lineWidth = 0.9;
      ctx.networkContext.setLineDash([]);
    }
  };

  let drawnEdges = 0;
  let drawnLowConfidence = 0;
  let culledStubEdges = 0;
  // Cheapen the hot wheel/pan path by capping the edge *count*, never by
  // flattening geometry. During a gesture the network redraws every frame;
  // we draw the highest-priority edges (edgeRefs is renderPriority-sorted)
  // up to the budget and let the rest fill in at settle. Every edge that
  // *is* drawn traces its real polyline at every zoom — collapsing lines to
  // endpoint chords during motion made the whole web flash as a straight-
  // line graph each time the camera moved, which is the bug this replaces.
  const interacting = isInteractingWithCamera(ctx);
  const edgeBudget = interacting ? INTERACTION_NETWORK_EDGE_BUDGET : Infinity;

  // Projecting every vertex of every in-view edge each frame is the
  // network's dominant cost — at continental zoom most vertices of a
  // multi-point edge land within a pixel of each other and are screen-
  // redundant. Decimate them away before projection. The gap is keyed to
  // the camera scale (targetPx / scale world units), so it is lossless at
  // the current zoom: looser during a gesture, where frame budget is
  // tightest and a transient ~1.5px deviation is invisible, and near-zero
  // at rest so the settled web stays pixel-identical to the full geometry.
  const decimationTargetPx = interacting ? 1.5 : 0.5;
  const decimationGapWorld = decimationTargetPx / scaleForZoom(frame.zoom);
  for (const edge of ctx.edgeRefs) {
    // Stop once the gesture budget is spent; edges are priority-ordered, so
    // what remains is the lowest-priority tail (rural capillaries), restored
    // on the settle redraw when the budget is lifted.
    if (drawnEdges >= edgeBudget) {
      break;
    }

    // Railways are always-on: at rest the network is bounded only by the
    // viewport (the bbox + polyline culls below), with no interest floor —
    // that floor hid most rural lines at low zoom and made the network look
    // broken even though the data is healthy (see the "Network-anchored map"
    // change). During a gesture the only extra bound is the priority-ordered
    // edge cap above; every edge that draws still traces its real geometry at
    // every zoom, so the web never flashes as a straight-line graph.
    //
    // Cheap world-bbox cull BEFORE projection. Most edges at high
    // zoom sit entirely outside the viewport — skipping their points'
    // projection is the dominant settle-time win on the production
    // graph (39k edges × multi-point geometries).
    //
    // Note this filter is a no-op at the default continental zoom: the
    // whole European network is inside the viewport, so every worldBbox
    // intersects and nothing is culled (we project + draw all loaded
    // chunks). It only earns its cost once zoomed in far enough that part
    // of the network falls off-screen — which is also when the projection
    // savings matter most. The same predicate gates the network-anchored
    // station set below, so "in view" stays identical for dots and rails.
    if (!worldBboxIntersectsViewport(edge.worldBbox, frame.viewportWorldBbox)) {
      continue;
    }

    // Hide synthesized 2-point endpoint stubs — these are routes whose
    // chunk-backed polyline hasn't loaded (or never will, for cities
    // outside any chunk). Drawing them as long grey straight strokes
    // overstates the data's authority. Real-but-collinear geometries
    // (long flat HSR corridors) fall through to the low-confidence
    // dotted style below via isStraightLineSuspect.
    if (edge.isStubGeometry) {
      culledStubEdges += 1;
      continue;
    }

    // Type-narrow: every prepared edge derives a non-null geometryWorld at
    // prep time (from synthesized or real upstream geometry), and the
    // networkGeometryLoaded gate above already withholds the whole layer
    // until real geometry has merged. This is a cheap safety net, not the
    // load-window path.
    if (!edge.geometryWorld) {
      continue;
    }

    const points = decimateWorldByGap(edge.geometryWorld, decimationGapWorld).map(
      (worldPoint) => frame.projectWorld(worldPoint)
    );
    if (!polylineIntersectsViewport(points, frame.size, frame.lod.networkPadding)) {
      continue;
    }

    // Downgrade collinear-but-real geometries to the low-confidence
    // dotted style rather than hiding them. isLowConfidence already
    // covers ≤3-point polylines; isStraightLineSuspect catches longer
    // edges whose chord ratio + length make their authority dubious.
    const isLowConfidence = edge.isLowConfidence || edge.isStraightLineSuspect;
    applyConfidenceStyle(isLowConfidence);
    ctx.networkContext.beginPath();
    tracePoints(ctx.networkContext, points);
    ctx.networkContext.stroke();
    drawnEdges += 1;
    if (isLowConfidence) {
      drawnLowConfidence += 1;
    }
  }
  ctx.networkContext.restore();
  recordFrameMetric(ctx, "network-layer-draw", drawnEdges, {
    drawn_edges: drawnEdges,
    drawn_low_confidence: drawnLowConfidence,
    culled_stub_edges: culledStubEdges,
    geometry_loaded: true,
    decimation_target_px: decimationTargetPx,
    interaction_capped: interacting && drawnEdges >= INTERACTION_NETWORK_EDGE_BUDGET,
    zoom: frame.zoom
  });
}

export function drawRoutes(ctx: SurfaceContext,
  frame: MapFrame,
  segments: (PlannerSegment | null)[] | undefined
): void {
  clearCanvas(ctx.routeContext, ctx.routeCanvas);
  const nextSegments: RouteSegmentRender[] = [];
  let drawnSegments = 0;
  const segmentList = segments || [];

  // First pass: project + draw polylines (glow + dashed line). Badges
  // are deferred to a second pass so they sit on top of every segment.
  for (let index = 0; index < segmentList.length; index += 1) {
    const segment = segmentList[index];
    if (!segment) continue;
    if ((!segment.path || segment.path.length < 2) && (!segment.geometry || segment.geometry.length < 2)) {
      continue;
    }

    const points: MapPoint[] = Array.isArray(segment.geometry) && segment.geometry.length >= 2
      ? segment.geometry
          .map((point) => mercatorProject(point.lon, point.lat))
          .map((worldPoint) => frame.projectWorld(worldPoint))
      : segment.path
          .map((cityId) => ctx.cityWorldById.get(cityId))
          .filter((worldPoint): worldPoint is WorldPoint => Boolean(worldPoint))
          .map((worldPoint) => frame.projectWorld(worldPoint));
    if (points.length < 2) {
      continue;
    }

    if (!polylineIntersectsViewport(points, frame.size, frame.lod.networkPadding)) {
      continue;
    }

    ctx.routeContext.save();
    ctx.routeContext.beginPath();
    tracePoints(ctx.routeContext, points);
    ctx.routeContext.strokeStyle = "rgba(245,158,11,0.12)";
    ctx.routeContext.lineWidth = 7;
    ctx.routeContext.lineCap = "round";
    ctx.routeContext.stroke();
    ctx.routeContext.restore();

    ctx.routeContext.save();
    ctx.routeContext.beginPath();
    tracePoints(ctx.routeContext, points);
    ctx.routeContext.strokeStyle = "rgba(245,158,11,0.82)";
    ctx.routeContext.lineWidth = 3;
    ctx.routeContext.setLineDash([8, 4]);
    ctx.routeContext.lineCap = "round";
    ctx.routeContext.stroke();
    ctx.routeContext.restore();

    const pathFirst = segment.path[0];
    const pathLast = segment.path[segment.path.length - 1];
    if (pathFirst && pathLast) {
      nextSegments.push({
        index,
        // Display names (route-segment tooltips are UI-only).
        from: ctx.graph.cityMap[pathFirst]?.name ?? pathFirst,
        to: ctx.graph.cityMap[pathLast]?.name ?? pathLast,
        minutes: segment.time,
        points,
        midpoint: arcLengthMidpoint(points)
      });
    }
    drawnSegments += 1;
  }

  // Second pass: duration badges on top, in screen-space pixels.
  for (const segmentRender of nextSegments) {
    drawSegmentDurationBadge(
      ctx.routeContext,
      segmentRender.midpoint,
      ctx.formatMinutes(segmentRender.minutes)
    );
  }

  ctx.currentRouteSegments = nextSegments;
  recordFrameMetric(ctx, "route-layer-draw", drawnSegments, {
    drawn_segments: drawnSegments,
    zoom: frame.zoom
  });
}

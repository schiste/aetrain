import type { PlannerSegment } from "../types/planner-engine.ts";
import { makeRouteKey } from "../data/route-keys.ts";
import { scaleForZoom, type WorldPoint } from "./camera-model.ts";
import {
  DETAIL_ZOOM,
  INTERACTION_NETWORK_EDGE_BUDGET,
  LANDMASS_FILL_COLOR,
  OCEAN_FILL_COLOR,
  UNCOVERED_HATCH_COLOR,
  UNCOVERED_HATCH_SIZE_PX,
  UNCOVERED_LANDMASS_FILL_COLOR
} from "./surface-constants.ts";
import type { SurfaceContext } from "./surface-context.ts";
import { clearCanvas, drawSegmentDurationBadge, tracePoints, traceWorldRing } from "./surface-draw-utils.ts";
import { computeEdgeWorldBbox, arcLengthMidpoint, decimateWorldByGap, polylineIntersectsViewport, worldBboxIntersectsViewport } from "./surface-geometry.ts";
import { isInteractingWithCamera } from "./surface-interaction.ts";
import { recordFrameMetric } from "./surface-scheduler.ts";
import type { MapFrame, RailOverview, RouteSegmentRender } from "./surface-types.ts";

const RAIL_STROKE = "rgba(71,85,105,0.70)";
const RAIL_WIDTH = 0.9;
const polygonBounds = new WeakMap<WorldPoint[], ReturnType<typeof computeEdgeWorldBbox>>();

function visibleLand(polygon: WorldPoint[][], frame: MapFrame): boolean {
  const ring = polygon[0];
  const first = ring?.[0];
  const last = ring?.at(-1);
  if (!ring || !first || !last) return false;
  let bounds = polygonBounds.get(ring);
  if (!bounds) {
    bounds = computeEdgeWorldBbox(first, last, ring);
    polygonBounds.set(ring, bounds);
  }
  return worldBboxIntersectsViewport(bounds, frame.viewportWorldBbox);
}

export function drawLandmass(ctx: SurfaceContext, frame: MapFrame): void {
  clearCanvas(ctx.backgroundContext, ctx.backgroundCanvas);
  ctx.backgroundContext.save();
  ctx.backgroundContext.fillStyle = OCEAN_FILL_COLOR;
  ctx.backgroundContext.fillRect(0, 0, frame.size.x, frame.size.y);
  ctx.backgroundContext.fillStyle = LANDMASS_FILL_COLOR;

  for (const polygon of ctx.landmassPolygons) {
    if (!visibleLand(polygon, frame)) continue;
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
    if (!visibleLand(polygon, frame)) continue;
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

// A small pan or an atlas update can reuse the same rail pixels. Retain
// one padded viewport at most and never enlarge it to a new zoom.
const overviewCache = new WeakMap<RailOverview, { frame: MapFrame; canvas: HTMLCanvasElement }>();
function drawOverview(ctx: SurfaceContext, frame: MapFrame, layer: RailOverview): void {
  const scale = scaleForZoom(frame.zoom);
  const pad = 96;
  const width = frame.size.x + pad * 2;
  const height = frame.size.y + pad * 2;
  const ratio = Math.min(frame.pixelRatio, Math.sqrt(4_000_000 / (width * height)));
  const cached = overviewCache.get(layer);
  if (cached && cached.frame.zoom === frame.zoom && cached.frame.pixelRatio === frame.pixelRatio &&
      cached.frame.size.x === frame.size.x && cached.frame.size.y === frame.size.y) {
    const x = (cached.frame.cameraWorld.x - frame.cameraWorld.x) * scale;
    const y = (cached.frame.cameraWorld.y - frame.cameraWorld.y) * scale;
    if (Math.abs(x) <= pad && Math.abs(y) <= pad) {
      ctx.networkContext.drawImage(cached.canvas, x - pad, y - pad, width, height);
      return;
    }
  }
  const canvas = cached?.canvas ?? document.createElement("canvas");
  canvas.width = Math.ceil(width * ratio);
  canvas.height = Math.ceil(height * ratio);
  const context = canvas.getContext("2d");
  if (!context) return;
  const origin = frame.projectWorld({ x: 0, y: 0 });
  context.scale(canvas.width / width, canvas.height / height);
  context.translate(origin.x + pad, origin.y + pad);
  context.scale(scale / layer.scale, scale / layer.scale);
  context.strokeStyle = RAIL_STROKE;
  context.lineWidth = RAIL_WIDTH * layer.scale / scale;
  for (const tile of layer.tiles) {
    if (worldBboxIntersectsViewport(tile, frame.viewportWorldBbox)) context.stroke(tile.path);
  }
  overviewCache.set(layer, { frame, canvas });
  ctx.networkContext.drawImage(canvas, -pad, -pad, width, height);
}

export function drawBackgroundNetwork(ctx: SurfaceContext, frame: MapFrame): void {
  clearCanvas(ctx.networkContext, ctx.networkCanvas);
  ctx.atlasHits.length = 0;
  const overview = frame.zoom < DETAIL_ZOOM ? ctx.overview : undefined;
  const layer = ctx.infrastructure;
  if (layer) {
    const context = ctx.networkContext;
    const origin = frame.projectWorld({ x: 0, y: 0 });
    const ratio = scaleForZoom(frame.zoom) / layer.scale;
    context.save();
    context.translate(origin.x, origin.y);
    context.scale(ratio, ratio);
    context.strokeStyle = RAIL_STROKE;
    context.lineWidth = RAIL_WIDTH / ratio;
    context.stroke(layer.path);
    context.restore();
    context.save();
    context.font = "600 12px sans-serif";
    context.strokeStyle = OCEAN_FILL_COLOR;
    context.lineWidth = 3;
    context.fillStyle = "#7dd3fc";
    for (const station of layer.stations ?? []) {
      const {x,y} = frame.projectWorld(station.world);
      ctx.atlasHits.push({ x, y, name: station.name, detail: "Mapped station · check operator", select: station.select });
      context.beginPath();
      context.arc(x,y,station.selected ? 6 : 3,0,Math.PI*2);
      context.stroke();
      context.fill();
      if (station.selected || frame.zoom >= 13) {
        const left = Math.max(4, Math.min(x+9,frame.size.x-context.measureText(station.name).width-8));
        context.strokeText(station.name, left, y-10);
        context.fillText(station.name, left, y-10);
      }
    }
    context.restore();
  }

  // Hide the rail web until its real (chunk-loaded) geometry has merged. On
  // a cold load the dataset paints fast with synthesized straight-line
  // fallback geometry — a 2-point from→to chord per edge — and drawing that
  // rendered the whole network as a straight-line graph for the ~10s until
  // the deferred geometry chunks stream in and refreshGeometry() flips the
  // flag. Showing no network reads as honest "still loading"; showing a
  // straight web reads as broken. refreshGeometry() schedules a network
  // redraw when it flips the flag, so the curved web appears as soon as it
  // lands.
  if (overview) {
    drawOverview(ctx, frame, overview);
    return;
  }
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
      ctx.networkContext.strokeStyle = RAIL_STROKE;
      ctx.networkContext.lineWidth = 0.7;
      // Tight 1px-on / 2px-off pattern — reads as dots at this line
      // width without looking like a long dash.
      ctx.networkContext.setLineDash([1, 2]);
    } else {
      ctx.networkContext.strokeStyle = RAIL_STROKE;
      ctx.networkContext.lineWidth = RAIL_WIDTH;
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

    // Missing and degenerate shapes are routing-only.
    if (edge.isStubGeometry) {
      culledStubEdges += 1;
      continue;
    }

    if (!edge.geometryWorld) {
      continue;
    }

    const points = decimateWorldByGap(edge.geometryWorld, decimationGapWorld).map(
      (worldPoint) => frame.projectWorld(worldPoint)
    );
    if (!polylineIntersectsViewport(points, frame.size, frame.lod.networkPadding)) {
      continue;
    }

    // Sparse curves and long near-straight tracks get a lighter stroke.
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

  const badges: RouteSegmentRender[] = [];
  for (const [index, segment] of segmentList.entries()) {
    if (!segment || segment.path.length < 2) continue;
    const visible: RouteSegmentRender[] = [];
    const from = segment.path[0];
    const to = segment.path[segment.path.length - 1];
    if (from === undefined || to === undefined) continue;
    // Each hop gets its own canvas subpath and hit area. Concatenating
    // coordinates would draw a chord across gaps or between terminals.
    for (let i = 1; i < segment.path.length; i++) {
      const a = segment.path[i - 1];
      const b = segment.path[i];
      if (a === undefined || b === undefined) continue;
      const direct = ctx.edgesByRoute.get(makeRouteKey(a, b));
      const edge = direct && !direct.isStubGeometry
        ? direct
        : ctx.edgesByRoute.get(makeRouteKey(b, a));
      if (!edge || edge.isStubGeometry || !edge.geometryWorld || edge.geometryWorld.length < 3) continue;
      const points = edge.geometryWorld.map(point => frame.projectWorld(point));
      if (!polylineIntersectsViewport(points, frame.size, frame.lod.networkPadding)) continue;
      visible.push({
        index,
        from: ctx.graph.cityMap[from]?.name ?? from,
        to: ctx.graph.cityMap[to]?.name ?? to,
        minutes: segment.time,
        points,
        midpoint: arcLengthMidpoint(points)
      });
    }
    const badge = visible[Math.floor(visible.length / 2)];
    if (!badge) continue;
    nextSegments.push(...visible);
    badges.push(badge);
    ctx.routeContext.save();
    ctx.routeContext.beginPath();
    for (const hop of visible) tracePoints(ctx.routeContext, hop.points);
    ctx.routeContext.strokeStyle = "rgba(245,158,11,0.12)";
    ctx.routeContext.lineWidth = 7;
    ctx.routeContext.lineCap = "round";
    ctx.routeContext.stroke();
    ctx.routeContext.restore();

    ctx.routeContext.save();
    ctx.routeContext.strokeStyle = "rgba(245,158,11,0.82)";
    ctx.routeContext.lineWidth = 3;
    ctx.routeContext.setLineDash([8, 4]);
    ctx.routeContext.lineCap = "round";
    ctx.routeContext.stroke();
    ctx.routeContext.restore();

    drawnSegments += 1;
  }

  // Second pass: duration badges on top, in screen-space pixels.
  for (const segmentRender of badges) {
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

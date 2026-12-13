import type { PlannerCity } from "../types/planner-dataset.ts";
import type { PlannerSegment } from "../types/planner-engine.ts";
import { mercatorProject, projectWorldToScreen, scaleForZoom, type MapPoint, type MapSize, type WorldPoint } from "./camera-model.ts";
import { buildLodProfile, cityPopFadeOpacity, createSpatialGrid, decideCityVisibility, pointInViewport, selectLabelCandidates } from "./render-model.ts";
import { CITY_POP_FADE_RATIO, MAX_CANVAS_PIXEL_RATIO, MIN_CANVAS_PIXEL_RATIO } from "./surface-constants.ts";
import type { SurfaceContext } from "./surface-context.ts";
import { syncCanvasSize } from "./surface-draw-utils.ts";
import { computeViewportWorldBbox, worldBboxIntersectsViewport } from "./surface-geometry.ts";
import { buildLabelCandidate, countStickyLabels } from "./surface-labels.ts";
import type { InternalLabelCandidate, MapFrame, MapPlannerState, MarkerStyle, PlannerStateSignature, RenderPlan, VisibleCity } from "./surface-types.ts";
import { roundCoordinate } from "./surface-util.ts";

export function getFrame(ctx: SurfaceContext): MapFrame {
  if (ctx.currentFrame) {
    return ctx.currentFrame;
  }

  const size = ctx.currentSize;
  const pixelRatio = Math.min(
    MAX_CANVAS_PIXEL_RATIO,
    Math.max(MIN_CANVAS_PIXEL_RATIO, globalThis.devicePixelRatio || 1)
  );
  const key = [
    size.x,
    size.y,
    roundCoordinate(ctx.camera.lat, 4),
    roundCoordinate(ctx.camera.lon, 4),
    roundCoordinate(ctx.camera.zoom, 4),
    roundCoordinate(ctx.semanticZoom, 4)
  ].join(":");
  const cameraWorld = mercatorProject(ctx.camera.lon, ctx.camera.lat);
  const cameraScale = scaleForZoom(ctx.camera.zoom);
  // Two-clock LOD. Structural fields (label budget/threshold, network
  // padding) ride the FROZEN semanticZoom so they don't churn mid-gesture.
  // Only cityPadding rides the LIVE camera.zoom: it sets the viewport cull
  // margin for city dots, and the dots are now bounded purely by the
  // viewport + network membership (no budget), so growing the margin
  // continuously as the camera moves keeps dots fading in smoothly instead
  // of snapping at settle.
  const structuralLod = buildLodProfile(ctx.semanticZoom, ctx.labelThreshold);
  const cityLod = buildLodProfile(ctx.camera.zoom, ctx.labelThreshold);
  const lod = {
    ...structuralLod,
    cityPadding: cityLod.cityPadding
  };
  const projectCache = new Map<string, MapPoint>();
  // Frame-invariant projection terms, computed once. projectWorld() below is
  // called for every network/route/landmass vertex each frame, so we hoist
  // the camera-center world point, the zoom scale, and the viewport half-
  // extents out of the per-vertex path. projectWorldToScreen() recomputes
  // mercatorProject(camera) (a log + tan) and scaleForZoom() on every call;
  // at ~25k edges that transcendental work dominated the projection. Inlining
  // the affine map here also makes it cheaper than a Map lookup, which is why
  // the old stringified-coord cache is gone — it spent a key allocation + a
  // hash per vertex to dodge six FLOPs, and missed on every unique interior
  // polyline vertex anyway.
  const halfWidthPx = size.x / 2;
  const halfHeightPx = size.y / 2;

  syncSurfaceFrame(ctx, { pixelRatio, size });

  ctx.currentFrame = {
    camera: ctx.camera,
    cameraWorld,
    key,
    lod,
    pixelRatio,
    projectCity(city: PlannerCity): MapPoint {
      const cached = projectCache.get(city.id);
      if (cached) {
        return cached;
      }

      const worldPoint = ctx.cityWorldById.get(city.id);
      if (!worldPoint) {
        const fallback = projectWorldToScreen(mercatorProject(city.lon, city.lat), ctx.camera, size);
        projectCache.set(city.id, fallback);
        return fallback;
      }
      const projected = this.projectWorld(worldPoint);
      projectCache.set(city.id, projected);
      return projected;
    },
    projectWorld(worldPoint: WorldPoint): MapPoint {
      // Affine world→screen map with frame-invariant terms hoisted above.
      // Equivalent to projectWorldToScreen() (no clamping there either).
      return {
        x: (worldPoint.x - cameraWorld.x) * cameraScale + halfWidthPx,
        y: (worldPoint.y - cameraWorld.y) * cameraScale + halfHeightPx
      };
    },
    size,
    zoom: ctx.camera.zoom,
    viewportWorldBbox: computeViewportWorldBbox(
      cameraWorld,
      cameraScale,
      size,
      lod.networkPadding
    )
  };

  return ctx.currentFrame;
}

export function syncSurfaceFrame(ctx: SurfaceContext, frame: { pixelRatio: number; size: MapSize }): void {
  ctx.surfaceRoot.style.width = `${frame.size.x}px`;
  ctx.surfaceRoot.style.height = `${frame.size.y}px`;

  syncCanvasSize(ctx.backgroundCanvas, ctx.backgroundContext, frame.size, frame.pixelRatio);
  syncCanvasSize(ctx.networkCanvas, ctx.networkContext, frame.size, frame.pixelRatio);
  syncCanvasSize(ctx.cityCanvas, ctx.cityContext, frame.size, frame.pixelRatio);
  syncCanvasSize(ctx.routeCanvas, ctx.routeContext, frame.size, frame.pixelRatio);

  ctx.labelsLayer.style.width = `${frame.size.x}px`;
  ctx.labelsLayer.style.height = `${frame.size.y}px`;
}

export function getRenderPlan(ctx: SurfaceContext,
  frame: MapFrame,
  plannerState: MapPlannerState,
  signature: PlannerStateSignature,
  options: { includeLabels?: boolean } = {}
): RenderPlan {
  const includeLabels = options.includeLabels !== false;
  if (
    ctx.renderPlanCache &&
    ctx.renderPlanCache.frameKey === frame.key &&
    ctx.renderPlanCache.includeLabels === includeLabels &&
    ctx.renderPlanCache.distRef === signature.distRef &&
    ctx.renderPlanCache.filterKey === signature.filterKey &&
    ctx.renderPlanCache.legKey === signature.legKey &&
    ctx.renderPlanCache.tripKey === signature.tripKey
  ) {
    return ctx.renderPlanCache.plan;
  }

  const plan = buildRenderPlan(ctx, frame, plannerState, { includeLabels });
  ctx.renderPlanCache = {
    distRef: signature.distRef,
    filterKey: signature.filterKey,
    frameKey: frame.key,
    includeLabels,
    legKey: signature.legKey,
    plan,
    tripKey: signature.tripKey
  };
  return plan;
}

export function buildRenderPlan(ctx: SurfaceContext,
  frame: MapFrame,
  plannerState: MapPlannerState,
  options: { includeLabels?: boolean } = {}
): RenderPlan {
  const includeLabels = options.includeLabels !== false;
  const tripSet = new Set(plannerState.trip);
  const hasLegFilter = plannerState.trip.length >= 1;
  const legFilterActive =
    hasLegFilter &&
    (plannerState.directTimes !== undefined || plannerState.legMin > 0 || plannerState.legMax < plannerState.legDynMax);

  let shown = 0;
  let reachable = 0;
  let culledByViewport = 0;
  let culledByFade = 0;
  let citiesFading = 0;
  // Non-trip, non-focused cities that cleared the pop/interest sliders but
  // are hidden because none of their rail edges are in the viewport. This
  // is the network-anchoring gate doing its job — a spike at a given zoom
  // means the sliders would surface more dots than the visible network
  // supports, which is exactly the continental-zoom flood we suppress.
  let culledOffNetwork = 0;
  const visibleCities: VisibleCity[] = [];
  const labelCandidates: InternalLabelCandidate[] = [];

  // Population gate threshold for this frame. In manual mode the user owns
  // `filterPop` and we honour it verbatim; otherwise we derive it from the
  // *live* camera zoom (frame.zoom is per-wheel-tick, not the settle-frozen
  // semanticZoom) so dots fade continuously as the camera moves instead of
  // resolving only when the gesture stops. Both are in thousands; ×1000 →
  // absolute people to compare against city.pop. `popFadeLo` is the bottom
  // of the fade band (threshold ÷ ratio): cities below it are invisible
  // regardless, so the gate culls them outright; everything from popFadeLo
  // up is admitted and gets a smoothstepped opacity.
  const popThresholdK = plannerState.popFilterManual
    ? plannerState.filterPop
    : ctx.deriveAutoPopThreshold(frame.zoom);
  const popThresholdAbs = popThresholdK * 1000;
  const popFadeLo = popThresholdAbs <= 0 ? 0 : popThresholdAbs / CITY_POP_FADE_RATIO;

  // Network-anchored dots: a city is a candidate only if it's a station on
  // a rail edge currently in the viewport. We harvest that set HERE rather
  // than as a side-effect of drawBackgroundNetwork because the two layers
  // have independent dirty flags — a cities-only frame never redraws the
  // network, so a set built during the draw would go stale and the dots
  // would disagree with the railways they're meant to sit on. Reusing
  // worldBboxIntersectsViewport (the predicate the draw uses at the network
  // loop) keeps "in view" identical for both. The set is viewport-only, so
  // we memo it on frame.key: getRenderPlan also rebuilds the plan on any
  // planner-state change (slider/trip drag), but those leave the camera —
  // and thus the visible network — untouched, so we reuse the set instead of
  // re-running ~25k bbox tests + reallocating the Set on every such tick.
  let visibleStations: Set<string>;
  if (ctx.visibleStationsCache && ctx.visibleStationsCache.frameKey === frame.key) {
    visibleStations = ctx.visibleStationsCache.stations;
  } else {
    visibleStations = new Set<string>();
    for (const edge of ctx.edgeRefs) {
      if (worldBboxIntersectsViewport(edge.worldBbox, frame.viewportWorldBbox)) {
        visibleStations.add(edge.from);
        visibleStations.add(edge.to);
      }
    }
    ctx.visibleStationsCache = { frameKey: frame.key, stations: visibleStations };
  }
  const routePathCities = routeIntermediateCitySet(plannerState.segments);

  for (const entry of ctx.preparedCities) {
    const city = entry.city;
    const inTrip = tripSet.has(city.id);
    const inRoutePath = !inTrip && routePathCities.has(city.id);
    const pinnedToRoute = inTrip || inRoutePath;
    // Lifted above `visible` so keyboard focus can bypass the network gate
    // (and the fade below): the focus ring resolves its target through
    // visibleCities, so a focused city must reach the plan even when its
    // edges are off-screen.
    const isKeyboardFocused =
      ctx.keyboardNavActive && ctx.keyboardFocusedCityId === city.id;
    // Pure network-anchor + slider gate, lifted into render-model.ts so the
    // "which cities show" rule has a unit-tested home outside the renderer.
    const decision = decideCityVisibility({
      filterInterest: plannerState.filterInterest,
      inTrip: pinnedToRoute,
      interest: city.interest,
      isKeyboardFocused,
      onNetwork: visibleStations.has(city.id),
      pop: city.pop,
      popFadeLo,
      popThresholdAbs
    });
    let visible = decision.admitted;

    // A city that cleared the sliders but is hidden purely by the network
    // gate. Counted here, before the leg filter, so it attributes the
    // hidden dot to the network decision and not a downstream leg-range cut.
    if (decision.culledOffNetwork) {
      culledOffNetwork += 1;
    }

    const travelTime = (plannerState.directTimes ?? plannerState.distFromLast)[city.id];
    if (visible && hasLegFilter && !pinnedToRoute) {
      if (travelTime !== undefined && travelTime !== Infinity) {
        if (travelTime < plannerState.legMin || travelTime > plannerState.legMax) {
          visible = false;
        } else {
          reachable += 1;
        }
      } else if (legFilterActive) {
        visible = false;
      }
    }

    if (!visible) {
      continue;
    }

    // Trip cities and the keyboard-focused city bypass the fade so the
    // trip overlay and focus ring never blink out (isKeyboardFocused is
    // computed above, where it also bypasses the network gate).
    const fadeOpacity =
      pinnedToRoute || isKeyboardFocused
        ? 1
        : cityPopFadeOpacity(city.pop, popThresholdAbs, CITY_POP_FADE_RATIO);
    if (fadeOpacity <= 0) {
      culledByFade += 1;
      continue;
    }
    if (fadeOpacity < 1) {
      citiesFading += 1;
    }

    const point = frame.projectWorld(entry.world);
    if (!pointInViewport(point, frame.size, frame.lod.cityPadding)) {
      culledByViewport += 1;
      continue;
    }

    // No per-frame dot budget. Visibility is now bounded by the network
    // gate (on-network stations only) plus the pop/interest sliders and the
    // viewport cull below — which is monotonic in the sliders, unlike the
    // old fixed-count cityBudget over a variable filtered pool. That cap was
    // non-monotonic (relaxing the filter enlarged the pool, so the
    // interest-priority cull dropped *more* of it), which inverted to
    // *fewer* dots at "All" in dense low-interest regions like eastern
    // France. Anchoring to the visible network replaces it as the flood
    // guard at continental zoom.
    shown += 1;
    const style = markerStyle(city, frame.zoom, inTrip, fadeOpacity, inRoutePath);
    const visibleCity: VisibleCity = {
      city,
      fadeOpacity,
      inTrip,
      inRoutePath,
      radius: style.radius,
      style,
      travelTime,
      x: point.x,
      y: point.y
    };
    visibleCities.push(visibleCity);

    if (!includeLabels) {
      continue;
    }

    const showLabel =
      inTrip ||
      inRoutePath ||
      // When looking for reachable stops, also label smaller destinations.
      // The usual collision pass and label budget still apply.
      (legFilterActive && plannerState.showTravelTimes !== false && Number.isFinite(travelTime)) ||
      (city.interest >= frame.lod.labelThreshold.interest &&
        (city.pop >= frame.lod.labelThreshold.pop || (city.wiki?.[1] ?? 0) >= 100));
    if (!showLabel) {
      continue;
    }

    labelCandidates.push(buildLabelCandidate(visibleCity, plannerState, ctx.formatMinutes, frame.size.x));
  }

  const labels: InternalLabelCandidate[] = includeLabels
    ? selectLabelCandidates<InternalLabelCandidate>(
        labelCandidates.sort((left, right) => right.priority - left.priority),
        frame.lod.labelBudget,
        ctx.previouslyPlacedLabelIds
      )
    : [];

  // How many of the placed labels were sticky vs new picks. Cheap O(n)
  // sweep; lets the diagnostics emit prove the hysteresis pass is doing
  // work (without this, "label flicker fixed" is an unverifiable claim).
  const labelsPackedSticky = countStickyLabels(labels, ctx.previouslyPlacedLabelIds);

  return {
    hitGrid: createSpatialGrid<VisibleCity>(visibleCities),
    labels,
    stats: {
      citiesFading,
      culledByFade,
      culledByViewport,
      culledOffNetwork,
      labelCount: labels.length,
      labelsPackedSticky,
      reachable,
      rendered: shown,
      shown,
      stationsOnNetwork: visibleStations.size,
      total: ctx.cities.length
    },
    visibleCities
  };
}

export function markerRadius(interest: number, zoom: number): number {
  const base = interest >= 9 ? 6 : interest >= 7 ? 4.5 : interest >= 5 ? 3.5 : 2.5;
  const zoomFactor = zoom <= 4 ? 0.8 : zoom <= 6 ? 1 : zoom <= 8 ? 1.3 : 1.6;
  return Math.max(2, Math.round(base * zoomFactor));
}

export function markerColor(interest: number): string {
  if (interest >= 9) return "#f59e0b";
  if (interest >= 7) return "#38bdf8";
  if (interest >= 5) return "#94a3b8";
  return "#475569";
}

export function markerStyle(
  city: PlannerCity,
  zoom: number,
  inTrip: boolean,
  fadeOpacity = 1,
  inRoutePath = false
): MarkerStyle {
  const color = inTrip ? "#f59e0b" : inRoutePath ? "#fbbf24" : markerColor(city.interest);
  const radius = inTrip
    ? Math.max(8, markerRadius(city.interest, zoom) + 3)
    : inRoutePath
      ? Math.max(6, markerRadius(city.interest, zoom) + 1.5)
    : markerRadius(city.interest, zoom);
  const baseFillOpacity =
    inTrip ? 0.7 : inRoutePath ? 0.55 : city.interest >= 9 ? 0.5 : city.interest >= 7 ? 0.35 : 0.25;
  const baseStrokeOpacity = inTrip || inRoutePath ? 1 : 0.8;
  return {
    color,
    fillColor: color,
    fillOpacity: baseFillOpacity * fadeOpacity,
    opacity: baseStrokeOpacity * fadeOpacity,
    radius,
    weight: inTrip ? 2.5 : inRoutePath ? 2 : city.interest >= 7 ? 1.5 : 1
  };
}

export function routeIntermediateCitySet(
  segments: readonly (PlannerSegment | null)[]
): Set<string> {
  const routeCities = new Set<string>();
  for (const segment of segments) {
    const path = segment?.path;
    if (!path || path.length <= 2) {
      continue;
    }
    for (let index = 1; index < path.length - 1; index += 1) {
      const cityName = path[index];
      if (cityName) {
        routeCities.add(cityName);
      }
    }
  }
  return routeCities;
}

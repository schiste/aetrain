import { sceneTransform } from "./scene-transform.ts";
import { HOT_RENDER_INFO_INTERVAL_MS, HOT_RENDER_METRIC_INTERVAL_MS } from "./surface-constants.ts";
import type { SurfaceContext } from "./surface-context.ts";
import { diagnostics } from "./surface-diagnostics.ts";
import { drawCities } from "./surface-draw-cities.ts";
import { drawBackgroundNetwork, drawLandmass, drawRoutes } from "./surface-draw-network.ts";
import { exitKeyboardNav, renderKeyboardFocus } from "./surface-keyboard-nav.ts";
import { applyLabels, collectPlacedLabelIds } from "./surface-labels.ts";
import { createDirtyFlags } from "./surface-planner-state.ts";
import { getFrame, getRenderPlan } from "./surface-render-plan.ts";
import { recordFrameMetric } from "./surface-scheduler.ts";
import type { DirtyFlags, MapFrame, RenderStats } from "./surface-types.ts";
import { now, roundMs } from "./surface-util.ts";

// The render reasons that can fire at gesture frequency (every rAF frame
// while the camera moves). Used to scope both the info-log throttle and the
// per-frame metric sampling — one-off reasons (load, settle, resize, …) are
// never throttled.
export function isHotRenderReason(reason: string): boolean {
  return reason === "planner-state" || reason === "wheel-zoom" || reason === "pointer-pan";
}

export function flushRender(ctx: SurfaceContext): void {
  const dirty = ctx.pendingDirty;
  const reason = ctx.pendingReason || "render";
  ctx.pendingDirty = createDirtyFlags();
  ctx.pendingReason = null;

  // Move the scene before getFrame touches canvas state or layout. A
  // settled camera always paints all layers, including deferred tile edits.
  if (ctx.flight) return;
  const painted = ctx.paintedFrame;
  if ((ctx.isPanning || ctx.isZooming) && painted &&
      painted.size.x === ctx.currentSize.x && painted.size.y === ctx.currentSize.y) {
    const { x, y, scale, transform } = sceneTransform(painted, ctx.camera);
    // Rebase before the old paint leaves the viewport on long drags.
    if (scale > 0.65 && scale < 3 &&
        Math.abs(x) < painted.size.x * Math.max(0.3, scale / 2 - 0.25) &&
        Math.abs(y) < painted.size.y * Math.max(0.3, scale / 2 - 0.25)) {
      ctx.scene.style.transform = transform;
      ctx.transformed = true;
      return;
    }
  }
  if (ctx.transformed) {
    ctx.scene.style.transform = "";
    ctx.transformed = false;
    dirty.network = dirty.routes = dirty.cities = dirty.labels = true;
  }
  const frame = getFrame(ctx);
  const prior = ctx.paintedFrame;
  ctx.paintedFrame = frame;
  const startedAt = now();

  // Decide once per frame whether the per-frame layer/render metrics emit,
  // so the four sites (landmass, network, route, map-render) act as one
  // batch. One-off renders (load, settle, resize, …) always emit; only the
  // high-frequency gesture reasons are sampled. The live perf HUD reads
  // lastRenderStats via onRenderStatsChange below, not the diagnostics ring,
  // so sampling the ring costs no live signal.
  ctx.emitFrameMetricThisFrame =
    !isHotRenderReason(reason) || now() - ctx.lastFrameMetricAt >= HOT_RENDER_METRIC_INTERVAL_MS;
  if (ctx.emitFrameMetricThisFrame) {
    ctx.lastFrameMetricAt = now();
  }

  if (dirty.network) {
    if (frame !== prior) drawLandmass(ctx, frame);
    drawBackgroundNetwork(ctx, frame);
  }

  if (dirty.routes) {
    drawRoutes(ctx, frame, ctx.currentState.segments);
    // Trigger a one-shot fade-in on the routes canvas whenever the
    // trip key actually changes (stop added/removed/reordered). The
    // signature carries tripKey so we can spot the change without
    // re-deriving from state. CSS handles the ramp via .routes.fading;
    // forcing a reflow before re-adding the class restarts the
    // keyframe — without it, replays during fly-to animations would
    // be ignored.
    if (ctx.currentSignature.tripKey !== ctx.lastRoutesFadeTripKey) {
      ctx.lastRoutesFadeTripKey = ctx.currentSignature.tripKey;
      ctx.routeCanvas.classList.remove("fading");
      void ctx.routeCanvas.offsetWidth;
      ctx.routeCanvas.classList.add("fading");
    }
  }

  if (dirty.cities || dirty.labels) {
    // Labels are always included now — per-label fade makes the old
    // interaction kill-switch obsolete. Mid-gesture flicker is contained
    // by the hysteresis pack inside selectLabelCandidates.
    const plan = getRenderPlan(ctx, frame, ctx.currentState, ctx.currentSignature, {
      includeLabels: true
    });
    if (dirty.cities) {
      drawCities(ctx, frame, plan.visibleCities);
    }
    if (dirty.labels) {
      applyLabels(ctx, plan.labels);
      // Refresh the hysteresis Set from the labels that survived this
      // frame's pack. Done after applyLabels so a draw error doesn't
      // poison the next frame's sticky pass.
      ctx.previouslyPlacedLabelIds = collectPlacedLabelIds(plan.labels);
    }
    ctx.hitGrid = plan.hitGrid;
    ctx.lastRenderStats = plan.stats;
    ctx.lastVisibleCities = plan.visibleCities;
    // If keyboard nav is active, re-anchor the tooltip and ring to
    // the focused city's fresh screen-space position after the
    // re-render. Camera pan / zoom / filter change otherwise leaves
    // the indicator stale at the previous frame's coords.
    if (ctx.keyboardNavActive && ctx.keyboardFocusedCityId) {
      const target = plan.visibleCities.find(
        (entry) => entry.city.id === ctx.keyboardFocusedCityId
      );
      if (target) {
        renderKeyboardFocus(ctx, target);
      } else {
        // Focused city scrolled out of view; pick a fresh nearest
        // city or exit nav mode rather than leaving a stale ring.
        exitKeyboardNav(ctx);
      }
    }
  }

  ctx.onRenderStatsChange?.(ctx.lastRenderStats);
  emitRenderDiagnostics(ctx, reason, dirty, now() - startedAt, frame, ctx.lastRenderStats);
}

export function emitRenderDiagnostics(ctx: SurfaceContext,
  reason: string,
  dirty: DirtyFlags,
  durationMs: number,
  frame: MapFrame,
  stats: RenderStats
): void {
  // The empty-state seed-pulse fires this rAF loop at ~60fps, all
  // with the same `reason: "seed-pulse"`. Emitting a metric + info
  // event per frame buried 5000-event diagnostic buffers in ~40s
  // (regression from 717f9b0). The pulse is purely cosmetic — its
  // duration is tightly bounded by the cities-only dirty-flag set
  // and the perf HUD reads lastRenderStats directly, so we lose no
  // signal by skipping the diagnostics emit for this reason.
  if (reason === "seed-pulse") {
    return;
  }

  recordFrameMetric(ctx, "map-render", stats.rendered, {
    cities_fading: stats.citiesFading,
    culled_by_fade: stats.culledByFade,
    culled_by_viewport: stats.culledByViewport,
    culled_off_network: stats.culledOffNetwork,
    dirty: { ...dirty },
    duration_ms: roundMs(durationMs),
    label_count: stats.labelCount,
    labels_packed_sticky: stats.labelsPackedSticky,
    reachable: stats.reachable,
    reason,
    rendered: stats.rendered,
    shown: stats.shown,
    stations_on_network: stats.stationsOnNetwork,
    zoom: frame.zoom
  });

  if (isHotRenderReason(reason) && now() - ctx.lastHotRenderInfoAt < HOT_RENDER_INFO_INTERVAL_MS) {
    return;
  }

  ctx.lastHotRenderInfoAt = now();
  diagnostics.info("rendered planner map surface", {
    cities_fading: stats.citiesFading,
    culled_by_fade: stats.culledByFade,
    culled_by_viewport: stats.culledByViewport,
    culled_off_network: stats.culledOffNetwork,
    duration_ms: roundMs(durationMs),
    label_count: stats.labelCount,
    labels_packed_sticky: stats.labelsPackedSticky,
    reason,
    rendered: stats.rendered,
    shown: stats.shown,
    stations_on_network: stats.stationsOnNetwork,
    zoom: frame.zoom
  });
}

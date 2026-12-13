import type { DiagnosticsData } from "../types/diagnostics.ts";
import { getViewState } from "./surface-camera.ts";
import { VIEW_CHANGE_COMMIT_DELAY_MS } from "./surface-constants.ts";
import type { SurfaceContext } from "./surface-context.ts";
import { diagnostics } from "./surface-diagnostics.ts";
import { createDirtyFlags, mergeDirtyFlags } from "./surface-planner-state.ts";
import type { DirtyFlags } from "./surface-types.ts";

export function invalidateView(ctx: SurfaceContext, reason: string, options: { notifyViewChange?: boolean } = {}): void {
  ctx.currentFrame = null;
  ctx.renderPlanCache = null;
  scheduleRender(ctx, reason, createDirtyFlags({
    cities: true,
    frame: true,
    labels: true,
    network: true,
    routes: true
  }));
  if (options.notifyViewChange) {
    scheduleViewChangeNotification(ctx);
  }
}

// Only keyboard focus moves. Leave the landmass, network and routes intact.
export function invalidateAnimationFrame(ctx: SurfaceContext, reason: string): void {
  ctx.currentFrame = null;
  ctx.renderPlanCache = null;
  scheduleRender(ctx, reason, createDirtyFlags({
    cities: true,
    frame: true,
    labels: false,
    network: false,
    routes: false
  }));
}

export function scheduleViewChangeNotification(ctx: SurfaceContext): void {
  window.clearTimeout(ctx.viewChangeTimeoutId);
  ctx.viewChangeTimeoutId = window.setTimeout(() => {
    const viewState = getViewState(ctx);
    for (const listener of ctx.viewChangeListeners) {
      listener(viewState);
    }
  }, VIEW_CHANGE_COMMIT_DELAY_MS);
}

export function scheduleRender(ctx: SurfaceContext, reason: string, dirty: DirtyFlags): void {
  if (ctx.disposed) {
    return;
  }
  mergeDirtyFlags(ctx.pendingDirty, dirty);
  ctx.pendingReason = ctx.pendingReason || reason;

  if (ctx.scheduledFrameId) {
    return;
  }

  ctx.scheduledFrameId = window.requestAnimationFrame(() => {
    ctx.scheduledFrameId = 0;
    if (!ctx.disposed) {
      ctx.flush();
    }
  });
}

// Per-frame metric emit, gated by the once-per-frame `emitFrameMetricThisFrame`
// decision made in flushRender. Skipping here only thins the diagnostics ring
// during sustained gestures — see HOT_RENDER_METRIC_INTERVAL_MS.
export function recordFrameMetric(ctx: SurfaceContext, name: string, value: number, data: DiagnosticsData): void {
  if (!ctx.emitFrameMetricThisFrame) {
    return;
  }
  diagnostics.metric(name, value, data);
}

import type { SurfaceContext } from "./surface-context.ts";
import { diagnostics } from "./surface-diagnostics.ts";

/**
 * Tear a surface down: remove every listener, disconnect observers, cancel all
 * rAF loops and timers, and drop subscriptions. Idempotent. After this the
 * surface schedules no further work (scheduleRender and the pulse loops check
 * `ctx.disposed`).
 */
export function disposeSurface(ctx: SurfaceContext): void {
  if (ctx.disposed) {
    return;
  }
  ctx.disposed = true;
  diagnostics.info("disposing canvas map surface", {
    listener_count: ctx.listeners.size,
    view_change_listener_count: ctx.viewChangeListeners.size
  });

  ctx.listeners.dispose();
  ctx.resizeObserver?.disconnect();
  ctx.resizeObserver = null;
  ctx.stopDprWatch?.();
  ctx.stopDprWatch = null;

  window.clearTimeout(ctx.viewChangeTimeoutId);
  window.clearTimeout(ctx.zoomSettleTimeoutId);
  window.clearTimeout(ctx.panSettleTimeoutId);
  ctx.viewChangeTimeoutId = 0;
  ctx.zoomSettleTimeoutId = 0;
  ctx.panSettleTimeoutId = 0;

  for (const key of ["scheduledFrameId", "flyAnimationId", "seedPulseRafId", "arrivalPulseRafId"] as const) {
    if (ctx[key]) {
      window.cancelAnimationFrame(ctx[key]);
      ctx[key] = 0;
    }
  }
  ctx.arrivalPulse = null;
  ctx.seedPulseStartedAt = null;
  ctx.pendingArrivalPulseFor = null;
  ctx.pointerState = null;

  ctx.viewChangeListeners.clear();
  ctx.surfaceRoot.remove();
}

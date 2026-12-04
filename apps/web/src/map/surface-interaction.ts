import { zoomCameraAroundPoint, type MapPoint } from "./camera-model.ts";
import { stopFlyAnimation } from "./surface-animation.ts";
import { clampCamera, clampZoom } from "./surface-camera.ts";
import { PAN_SETTLE_DELAY_MS, ZOOM_SETTLE_DELAY_MS } from "./surface-constants.ts";
import type { SurfaceContext } from "./surface-context.ts";
import { diagnostics } from "./surface-diagnostics.ts";
import { invalidateView } from "./surface-scheduler.ts";

export function zoomByDelta(ctx: SurfaceContext, delta: number): void {
  stopFlyAnimation(ctx);
  const anchorPoint: MapPoint = {
    x: ctx.currentSize.x / 2,
    y: ctx.currentSize.y / 2
  };
  const nextZoom = clampZoom(ctx.camera.zoom + delta, ctx.currentSize);
  if (Math.abs(nextZoom - ctx.camera.zoom) < 0.000001) {
    return;
  }

  beginZoomInteraction(ctx);
  ctx.camera = clampCamera(
    zoomCameraAroundPoint(
      ctx.camera,
      ctx.currentSize,
      anchorPoint,
      nextZoom
    ),
    ctx.currentSize
  );
  invalidateView(ctx, "button-zoom");
  scheduleZoomSettle(ctx);
}

export function isInteractingWithCamera(ctx: SurfaceContext): boolean {
  return ctx.isZooming || ctx.isPanning;
}

export function beginPanInteraction(ctx: SurfaceContext): void {
  if (ctx.isPanning) {
    window.clearTimeout(ctx.panSettleTimeoutId);
    ctx.panSettleTimeoutId = 0;
    return;
  }
  ctx.isPanning = true;
}

export function schedulePanSettle(ctx: SurfaceContext): void {
  window.clearTimeout(ctx.panSettleTimeoutId);
  ctx.panSettleTimeoutId = window.setTimeout(() => {
    clearPanInteraction(ctx, true);
  }, PAN_SETTLE_DELAY_MS);
}

export function clearPanInteraction(ctx: SurfaceContext, notifyViewChange: boolean): void {
  if (!ctx.isPanning && !ctx.panSettleTimeoutId) {
    return;
  }
  window.clearTimeout(ctx.panSettleTimeoutId);
  ctx.panSettleTimeoutId = 0;
  ctx.isPanning = false;
  invalidateView(ctx, "pan-settle", { notifyViewChange });
}

export function beginZoomInteraction(ctx: SurfaceContext): void {
  if (ctx.isZooming) {
    return;
  }

  ctx.isZooming = true;
  ctx.semanticZoom = ctx.camera.zoom;
  // Per-label fade now rides on each candidate's fadeOpacity (inherited
  // from its parent city's smoothstep against the live camera zoom), so
  // the old whole-layer dim hammer is gone. Labels stay rendered through
  // the gesture; individual entries fade in/out as their dots do.
  diagnostics.debug("began smooth zoom interaction", {
    semantic_zoom: ctx.semanticZoom
  });
}

export function scheduleZoomSettle(ctx: SurfaceContext): void {
  window.clearTimeout(ctx.zoomSettleTimeoutId);
  ctx.zoomSettleTimeoutId = window.setTimeout(() => {
    clearZoomInteraction(ctx, true);
  }, ZOOM_SETTLE_DELAY_MS);
}

export function clearZoomInteraction(ctx: SurfaceContext, notifyViewChange = false): void {
  if (!ctx.isZooming && !ctx.zoomSettleTimeoutId) {
    return;
  }

  window.clearTimeout(ctx.zoomSettleTimeoutId);
  ctx.zoomSettleTimeoutId = 0;
  ctx.isZooming = false;
  ctx.semanticZoom = ctx.camera.zoom;
  invalidateView(ctx, "zoom-settle", {
    notifyViewChange
  });
}

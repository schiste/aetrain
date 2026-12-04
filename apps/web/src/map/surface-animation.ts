import { mercatorProject, mercatorUnproject, type MapView } from "./camera-model.ts";
import { clampCamera } from "./surface-camera.ts";
import { ARRIVAL_PULSE_DURATION_MS } from "./surface-constants.ts";
import type { SurfaceContext } from "./surface-context.ts";
import { diagnostics } from "./surface-diagnostics.ts";
import { invalidateAnimationFrame, invalidateView, scheduleViewChangeNotification } from "./surface-scheduler.ts";
import { easeInOutQuint, lerp, now } from "./surface-util.ts";

export function animateCameraTo(ctx: SurfaceContext, target: MapView): void {
  stopFlyAnimation(ctx);

  const startCamera: MapView = { ...ctx.camera };
  const startWorld = mercatorProject(startCamera.lon, startCamera.lat);
  const endCamera = clampCamera(target, ctx.currentSize);
  const endWorld = mercatorProject(endCamera.lon, endCamera.lat);
  const startedAt = now();
  // Adaptive duration: longer travels get more time so the camera
  // speed stays roughly constant in pixel-space. Clamped to a
  // tight 360–820ms band so quick toggles don't drag and continent-
  // spanning flies don't feel sluggish.
  const dx = endWorld.x - startWorld.x;
  const dy = endWorld.y - startWorld.y;
  const worldDistance = Math.hypot(dx, dy);
  const zoomDelta = Math.abs(endCamera.zoom - startCamera.zoom);
  const durationMs = Math.min(
    820,
    Math.max(360, 380 + worldDistance * 24000 + zoomDelta * 60)
  );

  const tick = (): void => {
    const progress = Math.min(1, (now() - startedAt) / durationMs);
    // easeInOutQuint: stronger ease at both ends than the previous
    // cubic, gives the camera a softer "settle" without losing the
    // sense of motion in the middle.
    const eased = easeInOutQuint(progress);
    const centerWorld = {
      x: lerp(startWorld.x, endWorld.x, eased),
      y: lerp(startWorld.y, endWorld.y, eased)
    };
    const center = mercatorUnproject(centerWorld.x, centerWorld.y);
    ctx.camera = {
      lat: center.lat,
      lon: center.lon,
      zoom: lerp(startCamera.zoom, endCamera.zoom, eased)
    };
    ctx.semanticZoom = ctx.camera.zoom;
    invalidateAnimationFrame(ctx, "fly-to");

    if (progress < 1) {
      ctx.flyAnimationId = window.requestAnimationFrame(tick);
      return;
    }

    ctx.flyAnimationId = 0;
    // Final full repaint once the camera has settled — restores the
    // network + landmass layers that the cheap animation frames skipped.
    invalidateView(ctx, "fly-to-settle");
    scheduleViewChangeNotification(ctx);
    if (ctx.pendingArrivalPulseFor) {
      startArrivalPulse(ctx, ctx.pendingArrivalPulseFor);
      ctx.pendingArrivalPulseFor = null;
    }
  };

  ctx.flyAnimationId = window.requestAnimationFrame(tick);
}

export function startArrivalPulse(ctx: SurfaceContext, cityId: string): void {
  ctx.arrivalPulse = { city: cityId, startedAt: now() };
  diagnostics.debug("starting arrival pulse", { city_id: cityId });
  schedulePulseFrame(ctx);
}

export function schedulePulseFrame(ctx: SurfaceContext): void {
  if (!ctx.arrivalPulse) return;
  const elapsed = now() - ctx.arrivalPulse.startedAt;
  if (elapsed >= ARRIVAL_PULSE_DURATION_MS) {
    ctx.arrivalPulse = null;
    // Final clean repaint to drop the ring overlay.
    invalidateView(ctx, "arrival-pulse-end");
    return;
  }
  // The pulse only animates a single ring on the cities canvas — no
  // need to redraw the network / landmass / routes layers every frame.
  invalidateAnimationFrame(ctx, "arrival-pulse");
  ctx.arrivalPulseRafId = window.requestAnimationFrame(() => schedulePulseFrame(ctx));
}

export function startSeedPulse(ctx: SurfaceContext): void {
  if (ctx.seedPulseStartedAt !== null) return;
  ctx.seedPulseStartedAt = now();
  diagnostics.debug("starting seed pulse");
  schedulePulseFrameSeed(ctx);
}

export function stopSeedPulse(ctx: SurfaceContext): void {
  if (ctx.seedPulseStartedAt === null) return;
  ctx.seedPulseStartedAt = null;
  if (ctx.seedPulseRafId) {
    window.cancelAnimationFrame(ctx.seedPulseRafId);
    ctx.seedPulseRafId = 0;
  }
  // One final clean repaint to drop the pulse ring.
  invalidateAnimationFrame(ctx, "seed-pulse-end");
}

export function schedulePulseFrameSeed(ctx: SurfaceContext): void {
  if (ctx.seedPulseStartedAt === null) return;
  // Same shape as schedulePulseFrame() for the arrival pulse — only the
  // cities layer is dirtied so we don't redraw the network/landmass at
  // 60fps for a single ring.
  invalidateAnimationFrame(ctx, "seed-pulse");
  ctx.seedPulseRafId = window.requestAnimationFrame(() => schedulePulseFrameSeed(ctx));
}

export function stopFlyAnimation(ctx: SurfaceContext): void {
  if (!ctx.flyAnimationId) {
    return;
  }

  window.cancelAnimationFrame(ctx.flyAnimationId);
  ctx.flyAnimationId = 0;
}

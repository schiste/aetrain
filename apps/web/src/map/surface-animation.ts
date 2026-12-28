import { required } from "../lib/required.ts";
import { mercatorProject, mercatorUnproject, type MapView } from "./camera-model.ts";
import { clampCamera } from "./surface-camera.ts";
import { ARRIVAL_PULSE_DURATION_MS, ARRIVAL_PULSE_MAX_RADIUS_PX, ARRIVAL_PULSE_MIN_RADIUS_PX } from "./surface-constants.ts";
import type { SurfaceContext } from "./surface-context.ts";
import { sceneTransform } from "./scene-transform.ts";
import { invalidateView, scheduleViewChangeNotification } from "./surface-scheduler.ts";
import { easeInOutQuint, lerp } from "./surface-util.ts";

export function animateCameraTo(ctx: SurfaceContext, target: MapView, arrivalCity?: string): void {
  stopFlyAnimation(ctx);

  const startCamera: MapView = { ...ctx.camera };
  const startWorld = mercatorProject(startCamera.lon, startCamera.lat);
  const endCamera = clampCamera(target, ctx.currentSize);
  const painted = ctx.paintedFrame;
  const end = painted && sceneTransform(painted, endCamera);
  const outside = end && (end.scale < 0.65 ||
    Math.abs(end.x) > ctx.currentSize.x * end.scale / 2 ||
    Math.abs(end.y) > ctx.currentSize.y * end.scale / 2);
  if (!painted || outside || typeof ctx.scene.animate !== "function" ||
      (typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches)) {
    ctx.camera = endCamera;
    ctx.semanticZoom = endCamera.zoom;
    invalidateView(ctx, "reduced-motion");
    scheduleViewChangeNotification(ctx);
    return;
  }
  const endWorld = mercatorProject(endCamera.lon, endCamera.lat);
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

  const sample = (progress: number): MapView => {
    const eased = easeInOutQuint(progress);
    const centerWorld = {
      x: lerp(startWorld.x, endWorld.x, eased),
      y: lerp(startWorld.y, endWorld.y, eased)
    };
    const center = mercatorUnproject(centerWorld.x, centerWorld.y);
    return {
      lat: center.lat,
      lon: center.lon,
      zoom: lerp(startCamera.zoom, endCamera.zoom, eased)
    };
  };
  // The compositor interpolates between samples at the display refresh
  // rate, even while the planner is decoding a tile on the main thread.
  const keyframes = Array.from({ length: 65 }, (_, i) => ({
    transform: sceneTransform(painted, sample(i / 64)).transform
  }));
  const animation = ctx.scene.animate(keyframes, { duration: durationMs, fill: "forwards" });
  ctx.flight = { animation, sample, duration: durationMs };
  ctx.transformed = true;
  animation.onfinish = () => {
    if (ctx.flight?.animation !== animation || ctx.disposed) return;
    ctx.flight = undefined;
    ctx.camera = endCamera;
    ctx.semanticZoom = endCamera.zoom;
    ctx.scene.style.transform = required(keyframes.at(-1), "final camera frame").transform;
    animation.cancel();
    invalidateView(ctx, "fly-to-settle");
    scheduleViewChangeNotification(ctx);
    if (arrivalCity) showArrival(ctx, arrivalCity);
  };
}

function showArrival(ctx: SurfaceContext, city: string): void {
  const world = ctx.cityWorldById.get(city);
  if (!world) return;
  const { x, y } = sceneTransform({ cameraWorld: world, zoom: ctx.camera.zoom }, ctx.camera);
  const radius = ARRIVAL_PULSE_MAX_RADIUS_PX;
  const ring = document.createElement("div");
  Object.assign(ring.style, {
    position: "absolute", border: "2px solid #f59e0b", borderRadius: "50%",
    width: radius * 2 + "px", height: radius * 2 + "px",
    left: ctx.currentSize.x / 2 + x - radius + "px",
    top: ctx.currentSize.y / 2 + y - radius + "px"
  });
  ctx.scene.appendChild(ring);
  ctx.arrivalRing = ring;
  ring.animate([
    { transform: `scale(${ARRIVAL_PULSE_MIN_RADIUS_PX / radius})`, opacity: 0.85 },
    { transform: "scale(1)", opacity: 0 }
  ], { duration: ARRIVAL_PULSE_DURATION_MS, easing: "ease-out", fill: "forwards" })
    .onfinish = () => ring.remove();
}

export function stopFlyAnimation(ctx: SurfaceContext): void {
  ctx.arrivalRing?.remove();
  ctx.arrivalRing = undefined;
  const flight = ctx.flight;
  if (!flight) return;
  ctx.camera = flight.sample(Math.min(1, Number(flight.animation.currentTime) / flight.duration));
  ctx.semanticZoom = ctx.camera.zoom;
  ctx.flight = undefined;
  flight.animation.cancel();
  if (!ctx.disposed) invalidateView(ctx, "fly-cancel");
}

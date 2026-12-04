import { fitBoundsZoom, mercatorProject, mercatorUnproject, scaleForZoom, type MapSize, type MapView } from "./camera-model.ts";
import { DEFAULT_VIEW, EUROPE_BOUNDS, EUROPE_VIEW_PADDING_PX, MAX_ZOOM, MIN_ZOOM } from "./surface-constants.ts";
import type { SurfaceContext } from "./surface-context.ts";
import type { MapViewportBounds } from "./surface-types.ts";

export function clampCamera(camera: MapView, size: MapSize): MapView {
  const centerWorld = mercatorProject(camera.lon, camera.lat);
  const clampedCenter = mercatorUnproject(centerWorld.x, centerWorld.y);
  const minZoom = effectiveMinZoom(size);
  const zoom = clampZoom(camera.zoom, size);
  const shouldSnapToEuropeOverview = zoom <= minZoom + 0.000001;
  const center = shouldSnapToEuropeOverview ? DEFAULT_VIEW : clampedCenter;
  return {
    lat: center.lat,
    lon: center.lon,
    zoom
  };
}

export function clampZoom(zoom: number, size: MapSize): number {
  return Math.min(MAX_ZOOM, Math.max(effectiveMinZoom(size), zoom));
}

export function effectiveMinZoom(size: MapSize): number {
  return Math.max(
    MIN_ZOOM,
    fitBoundsZoom(EUROPE_BOUNDS, size, EUROPE_VIEW_PADDING_PX)
  );
}

export function normalizeWheelDelta(event: WheelEvent): number {
  let deltaY = event.deltaY;
  if (event.deltaMode === 1) {
    deltaY *= 16;
  } else if (event.deltaMode === 2) {
    deltaY *= 100;
  }
  return deltaY;
}

export function getViewState(ctx: SurfaceContext): MapView {
  return {
    lat: ctx.camera.lat,
    lon: ctx.camera.lon,
    zoom: ctx.camera.zoom
  };
}

export function getViewportBounds(ctx: SurfaceContext): MapViewportBounds {
  const centerWorld = mercatorProject(ctx.camera.lon, ctx.camera.lat);
  const scale = scaleForZoom(ctx.camera.zoom);
  const halfWorldX = ctx.currentSize.x / 2 / scale;
  const halfWorldY = ctx.currentSize.y / 2 / scale;
  // Mercator world Y grows DOWN, lat grows UP — top-of-screen is the
  // higher latitude. Project the four corners and take the spanning
  // min/max so the result is normalised regardless of camera state.
  const topLeft = mercatorUnproject(
    centerWorld.x - halfWorldX,
    centerWorld.y - halfWorldY
  );
  const bottomRight = mercatorUnproject(
    centerWorld.x + halfWorldX,
    centerWorld.y + halfWorldY
  );
  return {
    west: Math.min(topLeft.lon, bottomRight.lon),
    east: Math.max(topLeft.lon, bottomRight.lon),
    south: Math.min(topLeft.lat, bottomRight.lat),
    north: Math.max(topLeft.lat, bottomRight.lat)
  };
}

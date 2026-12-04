import { createSurfaceApi } from "./surface-api.ts";
import { createSurfaceContext } from "./surface-context.ts";
import { watchDevicePixelRatio } from "./surface-dpr.ts";
import { flushRender } from "./surface-flush.ts";
import { attachInputListeners, attachResizeHandling } from "./surface-input.ts";
import { invalidateView, scheduleRender } from "./surface-scheduler.ts";
import { attachTooltipListeners } from "./surface-tooltip.ts";
import type { CanvasMapSurface, CreateCanvasMapSurfaceOptions } from "./surface-types.ts";

// Public entry point of the canvas map surface. The implementation is split
// across the `surface-*.ts` modules in this directory; they share one explicit
// `SurfaceContext` (see surface-context.ts) instead of a closure.

export type {
  CanvasMapSurface,
  CreateCanvasMapSurfaceOptions,
  MapViewportBounds
} from "./surface-types.ts";
export { isPlaceOnLoadedRoute, worldCellKey } from "./surface-places.ts";
export type { WorldSegment } from "./surface-places.ts";

export function createCanvasMapSurface(options: CreateCanvasMapSurfaceOptions): CanvasMapSurface {
  const ctx = createSurfaceContext(options);
  ctx.flush = () => flushRender(ctx);

  attachResizeHandling(ctx);
  attachInputListeners(ctx);
  attachTooltipListeners(ctx);
  // Re-resize the backing store when the window moves between monitors with a
  // different devicePixelRatio (or the user changes browser zoom).
  ctx.stopDprWatch = watchDevicePixelRatio(() => {
    invalidateView(ctx, "dpr-change");
  });

  scheduleRender(ctx, "surface-init", ctx.pendingDirty);
  return createSurfaceApi(ctx);
}

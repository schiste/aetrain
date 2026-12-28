import { panCameraByPixels, zoomCameraAroundPoint } from "./camera-model.ts";
import { hitTestSpatialGrid } from "./render-model.ts";
import { stopFlyAnimation } from "./surface-animation.ts";
import { clampCamera, clampZoom, normalizeWheelDelta } from "./surface-camera.ts";
import { BUTTON_ZOOM_DELTA, WHEEL_PIXELS_PER_ZOOM_LEVEL } from "./surface-constants.ts";
import type { SurfaceContext } from "./surface-context.ts";
import { diagnostics } from "./surface-diagnostics.ts";
import { getLocalPoint, readSize } from "./surface-dom.ts";
import { hitStation, hitTestRouteSegments } from "./surface-hit-test.ts";
import { clearPanInteraction, clearZoomInteraction, beginPanInteraction, beginZoomInteraction, schedulePanSettle, scheduleZoomSettle, zoomByDelta } from "./surface-interaction.ts";
import { enterKeyboardNav, exitKeyboardNav, selectKeyboardFocusedCity, stepKeyboardNav } from "./surface-keyboard-nav.ts";
import { invalidateView, scheduleViewChangeNotification } from "./surface-scheduler.ts";
import { dismissTooltipForEscape, hideTooltip, updateHover } from "./surface-tooltip.ts";

function handleWindowResize(ctx: SurfaceContext): void {
  ctx.currentSize = readSize(ctx.mapRoot);
  ctx.camera = clampCamera(ctx.camera, ctx.currentSize);
  ctx.semanticZoom = clampZoom(ctx.semanticZoom, ctx.currentSize);
  invalidateView(ctx, "window-resize", {
    notifyViewChange: true
  });
}

function onWheel(ctx: SurfaceContext, event: WheelEvent): void {
  event.preventDefault();
  stopFlyAnimation(ctx);
  const point = getLocalPoint(event, ctx.mapRoot);
  const wheelDelta = normalizeWheelDelta(event);
  if (!wheelDelta) {
    return;
  }

  beginZoomInteraction(ctx);
  const nextZoom = clampZoom(
    ctx.camera.zoom - wheelDelta / WHEEL_PIXELS_PER_ZOOM_LEVEL,
    ctx.currentSize
  );
  if (Math.abs(nextZoom - ctx.camera.zoom) < 0.000001) {
    scheduleZoomSettle(ctx);
    return;
  }

  ctx.camera = clampCamera(
    zoomCameraAroundPoint(ctx.camera, ctx.currentSize, point, nextZoom),
    ctx.currentSize
  );
  invalidateView(ctx, "wheel-zoom");
  scheduleZoomSettle(ctx);
}

function onPointerDown(ctx: SurfaceContext, event: PointerEvent): void {
  if (event.button !== 0) {
    return;
  }

  stopFlyAnimation(ctx);
  hideTooltip(ctx);
  const active = ctx.pointerState;
  const touch = event.pointerType === "touch";
  if (active) {
    if (!active.touch || !touch || active.second || active.id === event.pointerId) return;
    active.moved = true;
    active.second = { id: event.pointerId, lastPoint: getLocalPoint(event, ctx.mapRoot) };
    ctx.surfaceRoot.setPointerCapture(event.pointerId);
    return;
  }
  ctx.pointerState = {
    touch,
    dragDistance: 0,
    id: event.pointerId,
    lastPoint: getLocalPoint(event, ctx.mapRoot),
    moved: false
  };
  ctx.surfaceRoot.setPointerCapture(event.pointerId);
  ctx.surfaceRoot.style.cursor = "grabbing";
}

function onPointerMove(ctx: SurfaceContext, event: PointerEvent): void {
  const point = getLocalPoint(event, ctx.mapRoot);

  const active = ctx.pointerState;
  if (active?.second) {
    const other = active.second;
    if (event.pointerId !== active.id && event.pointerId !== other.id) return;
    const moving = event.pointerId === active.id ? active : other;
    const fixed = event.pointerId === active.id ? other.lastPoint : active.lastPoint;
    const prev = moving.lastPoint;
    moving.lastPoint = point;
    // Keep the map under the stationary finger fixed. Scaling around the
    // old midpoint then translating to the new midpoint also handles panning.
    const before = Math.hypot(prev.x - fixed.x, prev.y - fixed.y);
    const after = Math.hypot(point.x - fixed.x, point.y - fixed.y);
    const delta = Math.log2(Math.max(8, after) / Math.max(8, before));
    const zoom = clampZoom(ctx.camera.zoom + delta, ctx.currentSize);
    const anchor = { x: (prev.x + fixed.x) / 2, y: (prev.y + fixed.y) / 2 };
    beginZoomInteraction(ctx);
    const scaled = zoomCameraAroundPoint(ctx.camera, ctx.currentSize, anchor, zoom);
    ctx.camera = clampCamera(
      panCameraByPixels(scaled, (point.x - prev.x) / 2, (point.y - prev.y) / 2),
      ctx.currentSize
    );
    invalidateView(ctx, "pinch-zoom");
    scheduleZoomSettle(ctx);
    return;
  }
  if (!active || active.id !== event.pointerId) {
    if (!active && event.pointerType !== "touch") updateHover(ctx, point);
    return;
  }

  const deltaX = point.x - active.lastPoint.x;
  const deltaY = point.y - active.lastPoint.y;
  active.dragDistance += Math.hypot(deltaX, deltaY);
  active.moved ||= active.dragDistance > (active.touch ? 8 : 3);
  active.lastPoint = point;

  if (!active.moved) {
    if (!active.touch) updateHover(ctx, point);
    return;
  }

  ctx.camera = clampCamera(panCameraByPixels(ctx.camera, deltaX, deltaY), ctx.currentSize);
  if (!ctx.isPanning) hideTooltip(ctx);
  beginPanInteraction(ctx);
  invalidateView(ctx, "pointer-pan");
}

function onPointerUp(ctx: SurfaceContext, event: PointerEvent): void {
  if (ctx.pointerState?.second) {
    finishPointerInteraction(ctx, event.pointerId);
    return;
  }
  if (ctx.pointerState?.id !== event.pointerId) {
    return;
  }

  const point = getLocalPoint(event, ctx.mapRoot);
  const wasDrag = ctx.pointerState.moved;
  finishPointerInteraction(ctx, event.pointerId);

  if (wasDrag) {
    if (event.pointerType !== "touch") updateHover(ctx, point);
    return;
  }

  // A tap within the settle delay must hit the newly displayed city.
  if (ctx.transformed) {
    clearPanInteraction(ctx, true);
    clearZoomInteraction(ctx);
    window.cancelAnimationFrame(ctx.scheduledFrameId);
    ctx.scheduledFrameId = 0;
    ctx.flush();
  }
  const radius = event.pointerType === "touch" ? 22 : 9;
  updateHover(ctx, point, radius);
  const hit = hitTestSpatialGrid(ctx.hitGrid, point);
  if (hit) {
    diagnostics.info("map hit city", {
      city_name: hit.city.name,
      x: point.x,
      y: point.y
    });
    ctx.onCitySelect?.(hit.city.id);
    return;
  }

  const station = hitStation(ctx, point, radius);
  if (station) {
    if (station.cityId && ctx.graph.cityMap[station.cityId]) ctx.onCitySelect?.(station.cityId);
    else if (station.select) {
      hideTooltip(ctx);
      station.select();
    }
    return;
  }

  // No city hit — fall through to route-segment hit-test. A segment
  // click on an existing trip route opens the insert-between UX; we
  // intentionally check this AFTER cities so a click that lands on
  // both a city marker and a segment polyline picks the city.
  const segmentHit = hitTestRouteSegments(ctx.currentRouteSegments, point);
  if (segmentHit && ctx.onSegmentSelect) {
    diagnostics.info("map hit route segment", {
      segment_index: segmentHit.index,
      from: segmentHit.from,
      to: segmentHit.to
    });
    ctx.onSegmentSelect(segmentHit.index);
  }
}

function onPointerCancel(ctx: SurfaceContext, event: PointerEvent): void {
  finishPointerInteraction(ctx, event.pointerId);
}

function onPointerLeave(ctx: SurfaceContext): void {
  if (ctx.pointerState) {
    return;
  }
  // 1.4.13 "hoverable": if the pointer is currently over the tooltip
  // (a child of surfaceRoot), pointerleave shouldn't run the hide
  // path. In practice browsers don't fire pointerleave when the
  // pointer crosses between siblings of a common parent, but the
  // tooltip can occasionally sit outside surfaceRoot's bbox (the
  // tooltip is positioned with translate(-50%, -100%) so it extends
  // above the city), and on those crossings pointerleave does fire.
  if (ctx.pointerOverTooltip) {
    return;
  }

  ctx.surfaceRoot.style.cursor = "grab";
  hideTooltip(ctx);
}

function finishPointerInteraction(ctx: SurfaceContext, pointerId: number): void {
  const active = ctx.pointerState;
  if (!active || (active.id !== pointerId && active.second?.id !== pointerId)) return;
  if (ctx.surfaceRoot.hasPointerCapture(pointerId)) {
    ctx.surfaceRoot.releasePointerCapture(pointerId);
  }
  if (active.second) {
    if (active.id === pointerId) {
      active.id = active.second.id;
      active.lastPoint = active.second.lastPoint;
    }
    delete active.second;
    return;
  }
  if (active.moved) {
    schedulePanSettle(ctx);
    scheduleViewChangeNotification(ctx);
  }
  ctx.pointerState = null;
  ctx.surfaceRoot.style.cursor = "grab";
}

function onKeyDown(ctx: SurfaceContext, event: KeyboardEvent): void {
  // Don't hijack keys when the user is typing in an input that bubbled
  // here through composedPath() (defensive — the map isn't a form
  // container today, but a future inline edit could change that).
  const target = event.target;
  if (target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement) {
    return;
  }

  // 1.4.13 "dismissable" — Escape clears the tooltip first, before
  // any other shortcut gets a chance. If keyboard-nav mode is active,
  // Escape exits that mode as well (no need to dismiss tooltip
  // separately — exitKeyboardNav() hides it).
  if (event.key === "Escape") {
    if (ctx.keyboardNavActive) {
      event.preventDefault();
      exitKeyboardNav(ctx);
      return;
    }
    if (dismissTooltipForEscape(ctx)) {
      event.preventDefault();
      return;
    }
  }

  // "/" enters keyboard-navigation mode — discoverable via
  // aria-keyshortcuts on #map. Once active, the arrow keys move
  // focus between visible cities; Enter selects; Escape exits.
  if (event.key === "/" && !ctx.keyboardNavActive) {
    event.preventDefault();
    enterKeyboardNav(ctx);
    return;
  }

  // While in keyboard-nav mode, intercept the navigation keys instead
  // of letting them pan the camera. Enter routes through the same
  // onCitySelect that map clicks use, so this composes with the
  // existing add-to-trip flow without a new code path.
  if (ctx.keyboardNavActive) {
    switch (event.key) {
      case "ArrowUp":
        event.preventDefault();
        stepKeyboardNav(ctx, 0, -1);
        return;
      case "ArrowDown":
        event.preventDefault();
        stepKeyboardNav(ctx, 0, 1);
        return;
      case "ArrowLeft":
        event.preventDefault();
        stepKeyboardNav(ctx, -1, 0);
        return;
      case "ArrowRight":
        event.preventDefault();
        stepKeyboardNav(ctx, 1, 0);
        return;
      case "Enter":
        if (selectKeyboardFocusedCity(ctx)) {
          event.preventDefault();
        }
        return;
    }
  }

  if (event.key.startsWith("Arrow")) stopFlyAnimation(ctx);
  const panStep = Math.max(24, Math.round(Math.min(ctx.currentSize.x, ctx.currentSize.y) * 0.1));
  const zoomStep = BUTTON_ZOOM_DELTA;

  switch (event.key) {
    case "ArrowUp":
      event.preventDefault();
      ctx.camera = clampCamera(panCameraByPixels(ctx.camera, 0, panStep), ctx.currentSize);
      beginPanInteraction(ctx);
      invalidateView(ctx, "keyboard-pan");
      schedulePanSettle(ctx);
      scheduleViewChangeNotification(ctx);
      return;
    case "ArrowDown":
      event.preventDefault();
      ctx.camera = clampCamera(panCameraByPixels(ctx.camera, 0, -panStep), ctx.currentSize);
      beginPanInteraction(ctx);
      invalidateView(ctx, "keyboard-pan");
      schedulePanSettle(ctx);
      scheduleViewChangeNotification(ctx);
      return;
    case "ArrowLeft":
      event.preventDefault();
      ctx.camera = clampCamera(panCameraByPixels(ctx.camera, panStep, 0), ctx.currentSize);
      beginPanInteraction(ctx);
      invalidateView(ctx, "keyboard-pan");
      schedulePanSettle(ctx);
      scheduleViewChangeNotification(ctx);
      return;
    case "ArrowRight":
      event.preventDefault();
      ctx.camera = clampCamera(panCameraByPixels(ctx.camera, -panStep, 0), ctx.currentSize);
      beginPanInteraction(ctx);
      invalidateView(ctx, "keyboard-pan");
      schedulePanSettle(ctx);
      scheduleViewChangeNotification(ctx);
      return;
    case "+":
    case "=":
      event.preventDefault();
      zoomByDelta(ctx, zoomStep);
      return;
    case "-":
    case "_":
      event.preventDefault();
      zoomByDelta(ctx, -zoomStep);
      return;
    case "Enter":
      if (!ctx.lastPointerPoint) return;
      {
        const hit = hitTestSpatialGrid(ctx.hitGrid, ctx.lastPointerPoint);
        if (!hit) return;
        event.preventDefault();
        diagnostics.info("map keyboard-selected city", {
          city_name: hit.city.name
        });
        ctx.onCitySelect?.(hit.city.id);
      }
      return;
    default:
      return;
  }
}

/** Wire pointer / wheel / keyboard / zoom-button listeners through the registry. */
export function attachInputListeners(ctx: SurfaceContext): void {
  const { listeners, surfaceRoot, mapRoot, zoomControls } = ctx;
  listeners.add(surfaceRoot, "wheel", (event) => {
    if (event instanceof WheelEvent) onWheel(ctx, event);
  }, { passive: false });
  const pointer = (handler: (ctx: SurfaceContext, event: PointerEvent) => void) =>
    (event: Event) => {
      if (event instanceof PointerEvent) handler(ctx, event);
    };
  listeners.add(surfaceRoot, "pointerdown", pointer(onPointerDown));
  listeners.add(surfaceRoot, "pointermove", pointer(onPointerMove));
  listeners.add(surfaceRoot, "pointerup", pointer(onPointerUp));
  listeners.add(surfaceRoot, "pointercancel", pointer(onPointerCancel));
  listeners.add(surfaceRoot, "lostpointercapture", pointer(onPointerCancel));
  listeners.add(surfaceRoot, "pointerleave", () => onPointerLeave(ctx));
  // Keyboard a11y: arrows to pan, +/- to zoom, Enter to select the
  // hovered city (the most recent pointer position is tracked).
  listeners.add(mapRoot, "keydown", (event) => {
    if (event instanceof KeyboardEvent) onKeyDown(ctx, event);
  });
  // When focus leaves the map (Tab to next control, click into the
  // sidebar, etc.), exit any in-flight keyboard-nav so the focus ring
  // doesn't linger on a city the user can no longer interact with.
  listeners.add(mapRoot, "blur", () => {
    if (ctx.keyboardNavActive) {
      exitKeyboardNav(ctx);
    }
  });
  listeners.add(zoomControls.zoomIn, "click", () => {
    zoomByDelta(ctx, BUTTON_ZOOM_DELTA);
  });
  listeners.add(zoomControls.zoomOut, "click", () => {
    zoomByDelta(ctx, -BUTTON_ZOOM_DELTA);
  });
}

/** ResizeObserver when available, else a window resize listener. */
export function attachResizeHandling(ctx: SurfaceContext): void {
  if (typeof ResizeObserver !== "undefined") {
    const observer = new ResizeObserver(() => {
      if (ctx.disposed) {
        return;
      }
      const nextSize = readSize(ctx.mapRoot);
      if (nextSize.x === ctx.currentSize.x && nextSize.y === ctx.currentSize.y) {
        return;
      }
      ctx.currentSize = nextSize;
      ctx.camera = clampCamera(ctx.camera, ctx.currentSize);
      ctx.semanticZoom = clampZoom(ctx.semanticZoom, ctx.currentSize);
      invalidateView(ctx, "canvas-resize", {
        notifyViewChange: true
      });
    });
    observer.observe(ctx.mapRoot);
    ctx.resizeObserver = observer;
  } else {
    ctx.listeners.add(window, "resize", () => handleWindowResize(ctx));
  }
}

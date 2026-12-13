import type { MapPoint } from "./camera-model.ts";
import { hitTestSpatialGrid } from "./render-model.ts";
import type { SurfaceContext } from "./surface-context.ts";
import { hitStation, hitTestRouteSegments } from "./surface-hit-test.ts";
import { buildSegmentTooltipHtml, buildTooltipHtml } from "./surface-tooltip-html.ts";

export function updateHover(ctx: SurfaceContext, point: MapPoint, radius = 9): void {
  if (ctx.transformed) return;
  ctx.lastPointerPoint = point;
  // 1.4.13 "hoverable": when the pointer is over the tooltip itself
  // we freeze state — neither hide the tooltip nor re-evaluate which
  // city it's anchored to. The tooltip's mouseleave handler calls
  // back into updateHover so flow resumes the moment the pointer
  // exits the tooltip bbox.
  if (ctx.pointerOverTooltip) {
    return;
  }

  const hit = hitTestSpatialGrid(ctx.hitGrid, point);
  const station = hit ? null : hitStation(ctx, point, radius);
  const segmentHit = hit || station ? null : hitTestRouteSegments(ctx.currentRouteSegments, point);
  // Stable key for the current hit. We use this to detect "pointer
  // is on a different thing than the last frame" so the Escape-
  // dismissed state self-clears as soon as the user moves on.
  const hitKey = hit
    ? `city:${hit.city.id}`
    : station ? `station:${station.name}` : segmentHit
      ? `seg:${segmentHit.index}`
      : null;
  if (hitKey !== ctx.lastTooltipHitKey) {
    ctx.tooltipDismissed = false;
    ctx.lastTooltipHitKey = hitKey;
  }

  // City hover takes priority over segment hover. Tooltip + cursor
  // resolve to the city if the pointer is over one; otherwise we
  // fall through to the route-segment hit-test.
  if (hit) {
    ctx.surfaceRoot.style.cursor = ctx.pointerState?.moved ? "grabbing" : "pointer";
    if (ctx.tooltipDismissed) {
      hideTooltip(ctx);
      return;
    }
    setTooltipHtml(ctx.tooltip, buildTooltipHtml(
      hit,
      ctx.currentState,
      ctx.escapeHtml,
      ctx.formatMinutes,
      ctx.formatPopulation,
      (cityId) => ctx.graph.cityMap[cityId]?.name ?? cityId
    ));
    ctx.tooltip.style.display = "block";
    ctx.tooltip.style.left = `${Math.round(point.x)}px`;
    ctx.tooltip.style.top = `${Math.round(point.y - 12)}px`;
    ctx.tooltip.style.transform = "translate(-50%, -100%)";
    return;
  }

  if (station) {
    ctx.surfaceRoot.style.cursor = "pointer";
    if (ctx.tooltipDismissed) return hideTooltip(ctx);
    setTooltipHtml(ctx.tooltip, `<strong>${ctx.escapeHtml(station.name)}</strong><br>${ctx.escapeHtml(station.detail)}`);
    ctx.tooltip.style.display = "block";
    const half = ctx.tooltip.offsetWidth / 2;
    ctx.tooltip.style.left = `${Math.max(half, Math.min(point.x, ctx.currentSize.x - half))}px`;
    const above = point.y >= ctx.tooltip.offsetHeight + 12;
    ctx.tooltip.style.top = `${point.y + (above ? -12 : 12)}px`;
    ctx.tooltip.style.transform = above ? "translate(-50%, -100%)" : "translateX(-50%)";
    return;
  }
  if (segmentHit) {
    ctx.surfaceRoot.style.cursor = ctx.pointerState?.moved ? "grabbing" : "pointer";
    if (ctx.tooltipDismissed) {
      hideTooltip(ctx);
      return;
    }
    setTooltipHtml(ctx.tooltip, buildSegmentTooltipHtml(
      segmentHit,
      ctx.escapeHtml,
      ctx.formatMinutes
    ));
    ctx.tooltip.style.display = "block";
    ctx.tooltip.style.left = `${Math.round(point.x)}px`;
    ctx.tooltip.style.top = `${Math.round(point.y - 12)}px`;
    ctx.tooltip.style.transform = "translate(-50%, -100%)";
    return;
  }

  ctx.surfaceRoot.style.cursor = ctx.pointerState?.moved ? "grabbing" : "grab";
  hideTooltip(ctx);
}

export function hideTooltip(ctx: SurfaceContext): void {
  ctx.tooltip.style.display = "none";
}

// 1.4.13 "dismissable": Escape pressed while the tooltip is visible
// clears it without requiring pointer movement. Returns true if we
// actually consumed the keystroke, so the caller can short-circuit
// its own Escape handling.
export function dismissTooltipForEscape(ctx: SurfaceContext): boolean {
  if (ctx.tooltip.style.display !== "block") {
    return false;
  }
  ctx.tooltipDismissed = true;
  ctx.pointerOverTooltip = false;
  hideTooltip(ctx);
  return true;
}

export function setTooltipHtml(target: HTMLElement, html: string): void {
  target.innerHTML = html;
}

/** Place the (already populated) tooltip above `point` and show it. */
export function showTooltipAt(ctx: SurfaceContext, point: MapPoint): void {
  ctx.tooltip.style.display = "block";
  ctx.tooltip.style.left = `${Math.round(point.x)}px`;
  ctx.tooltip.style.top = `${Math.round(point.y - 12)}px`;
  ctx.tooltip.style.transform = "translate(-50%, -100%)";
}

/**
 * WCAG 1.4.13 "hoverable": while the pointer is over the tooltip we freeze
 * updateHover so it doesn't clear the tooltip; on leave we re-evaluate against
 * the last known pointer position.
 */
export function attachTooltipListeners(ctx: SurfaceContext): void {
  ctx.listeners.add(ctx.tooltip, "mouseenter", () => {
    ctx.pointerOverTooltip = true;
  });
  ctx.listeners.add(ctx.tooltip, "mouseleave", () => {
    ctx.pointerOverTooltip = false;
    if (ctx.lastPointerPoint) {
      updateHover(ctx, ctx.lastPointerPoint);
    }
  });
}

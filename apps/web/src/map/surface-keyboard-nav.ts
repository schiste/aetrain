import type { SurfaceContext } from "./surface-context.ts";
import { diagnostics } from "./surface-diagnostics.ts";
import { findNearestInDirection, pickInitialFocusCity } from "./surface-hit-test.ts";
import { invalidateAnimationFrame } from "./surface-scheduler.ts";
import { buildTooltipHtml } from "./surface-tooltip-html.ts";
import { hideTooltip, setTooltipHtml } from "./surface-tooltip.ts";
import type { VisibleCity } from "./surface-types.ts";

/**
 * Enter keyboard-navigation mode, picking an initial focus target.
 * Strategy: prefer a city near the viewport center so the visual
 * indicator lands somewhere the user is already looking; fall back to
 * the highest-interest visible city when nothing is reasonably
 * centered.
 */
export function enterKeyboardNav(ctx: SurfaceContext): void {
  if (ctx.lastVisibleCities.length === 0) {
    diagnostics.debug("keyboard-nav requested with no visible cities");
    return;
  }
  ctx.keyboardNavActive = true;
  const best = pickInitialFocusCity(ctx.lastVisibleCities, ctx.currentSize);
  if (!best) return;
  ctx.keyboardFocusedCityId = best.city.id;
  diagnostics.info("keyboard-nav entered", {
    city_name: best.city.name,
    candidate_count: ctx.lastVisibleCities.length
  });
  renderKeyboardFocus(ctx, best);
  // Draw the focus ring for the first time. renderKeyboardFocus only
  // touches the tooltip DOM; the ring lives on the cities canvas.
  invalidateAnimationFrame(ctx, "keyboard-nav-enter");
}

export function exitKeyboardNav(ctx: SurfaceContext): void {
  if (!ctx.keyboardNavActive) return;
  ctx.keyboardNavActive = false;
  ctx.keyboardFocusedCityId = null;
  hideTooltip(ctx);
  // Trigger a city-layer redraw so the focus ring clears.
  invalidateAnimationFrame(ctx, "keyboard-nav-exit");
  diagnostics.info("keyboard-nav exited");
}

/**
 * Move keyboard focus to the visible city that's nearest in the
 * requested screen-space direction (dx, dy in normalized -1..1).
 * Candidates outside a ±60° cone from the direction are rejected to
 * avoid "leaping sideways" — distance ties within the cone go to the
 * geometrically closer city.
 */
export function stepKeyboardNav(ctx: SurfaceContext, dx: number, dy: number): void {
  if (!ctx.keyboardNavActive || !ctx.keyboardFocusedCityId) return;
  const current = ctx.lastVisibleCities.find(
    (entry) => entry.city.id === ctx.keyboardFocusedCityId
  );
  if (!current) return;
  const best = findNearestInDirection(ctx.lastVisibleCities, current, dx, dy);
  if (!best) {
    diagnostics.debug("keyboard-nav step: no candidate", { dx, dy });
    return;
  }
  ctx.keyboardFocusedCityId = best.city.id;
  diagnostics.info("keyboard-nav stepped", {
    city_name: best.city.name,
    dx,
    dy
  });
  renderKeyboardFocus(ctx, best);
  // Redraw the cities layer so the focus ring moves to the new city.
  invalidateAnimationFrame(ctx, "keyboard-nav-step");
}

/**
 * Re-anchor the live tooltip to `target`'s current screen position and
 * refresh its HTML. Pure DOM work — does NOT schedule a canvas render.
 * Callers that change which city is focused (enterKeyboardNav,
 * stepKeyboardNav) trigger the cities-layer redraw explicitly; the
 * reanchor path inside flushRender is already mid-render, so the focus
 * ring is up to date by the time this runs. Scheduling a render here
 * would re-enter flushRender → reanchor → renderKeyboardFocus → ... at
 * frame rate (confirmed 110 renders/sec in nav mode before the split).
 * The tooltip swap is also what announces the focused city to screen
 * readers via aria-live polite + aria-atomic.
 */
export function renderKeyboardFocus(ctx: SurfaceContext, target: VisibleCity): void {
  // Take ownership of the tooltip's "dismissed-by-Escape" state so a
  // prior pointer-hover Escape doesn't silently re-dismiss the
  // keyboard-driven tooltip on the next pointermove. Seeding
  // lastTooltipHitKey makes updateHover see "same hit, nothing
  // changed" and skip its reset logic too.
  ctx.tooltipDismissed = false;
  ctx.lastTooltipHitKey = `city:${target.city.id}`;
  setTooltipHtml(
    ctx.tooltip,
    buildTooltipHtml(
      target,
      ctx.currentState,
      ctx.escapeHtml,
      ctx.formatMinutes,
      ctx.formatPopulation,
      (cityId) => ctx.graph.cityMap[cityId]?.name ?? cityId
    )
  );
  ctx.tooltip.style.display = "block";
  ctx.tooltip.style.left = `${Math.round(target.x)}px`;
  ctx.tooltip.style.top = `${Math.round(target.y - 12)}px`;
  ctx.tooltip.style.transform = "translate(-50%, -100%)";
}

export function selectKeyboardFocusedCity(ctx: SurfaceContext): boolean {
  if (!ctx.keyboardNavActive || !ctx.keyboardFocusedCityId) return false;
  const cityId = ctx.keyboardFocusedCityId;
  diagnostics.info("keyboard-nav selected city", { city_id: cityId });
  ctx.onCitySelect?.(cityId);
  // Exit nav mode after the selection commits. The city is now a
  // trip stop and the existing arrival pulse becomes the visual
  // confirmation; leaving nav mode active would let any subsequent
  // pointermove silently overwrite the focus tooltip via updateHover.
  exitKeyboardNav(ctx);
  return true;
}

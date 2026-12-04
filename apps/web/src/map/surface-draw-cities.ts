import { pointInViewport } from "./render-model.ts";
import { ARRIVAL_PULSE_DURATION_MS, ARRIVAL_PULSE_MAX_RADIUS_PX, ARRIVAL_PULSE_MIN_RADIUS_PX, SEED_PULSE_MAX_RADIUS_PX, SEED_PULSE_MIN_RADIUS_PX, SEED_PULSE_PERIOD_MS, STATION_DOT_RADIUS_PX, STATION_LAYER_FULL_ZOOM, STATION_LAYER_MIN_ZOOM } from "./surface-constants.ts";
import type { SurfaceContext } from "./surface-context.ts";
import { clearCanvas, toCanvasColor } from "./surface-draw-utils.ts";
import { drawRegistryPlaces, drawServicePlaces } from "./surface-places.ts";
import type { MapFrame, MarkerStyle, VisibleCity } from "./surface-types.ts";
import { now } from "./surface-util.ts";

export function drawCities(ctx: SurfaceContext, frame: MapFrame, visibleCities: VisibleCity[]): void {
  clearCanvas(ctx.cityContext, ctx.cityCanvas);

  drawStations(ctx, frame);
  // Place layers ride on the cities canvas (same clear/redraw cadence as
  // stations). Service-places sit beneath city markers visually — drawn
  // first so a city dot always wins an overlap — registry rings after,
  // since there are only a few and they should read as on top.
  drawServicePlaces(ctx, frame);
  drawRegistryPlaces(ctx, frame);

  for (const visibleCity of visibleCities) {
    drawMarker(ctx, visibleCity, visibleCity.style);
  }

  drawArrivalPulse(ctx, visibleCities);
  drawSeedPulse(ctx, visibleCities);
  drawKeyboardFocusRing(ctx, visibleCities);
}

export function drawStations(ctx: SurfaceContext, frame: MapFrame): void {
  if (ctx.preparedStations.length === 0 || frame.zoom <= STATION_LAYER_MIN_ZOOM) {
    return;
  }
  const fadeSpan = Math.max(0.001, STATION_LAYER_FULL_ZOOM - STATION_LAYER_MIN_ZOOM);
  const opacity = Math.min(1, (frame.zoom - STATION_LAYER_MIN_ZOOM) / fadeSpan);
  if (opacity <= 0) {
    return;
  }

  ctx.cityContext.save();
  ctx.cityContext.fillStyle = `rgba(203, 213, 225, ${(0.42 * opacity).toFixed(3)})`;
  for (const entry of ctx.preparedStations) {
    const point = frame.projectWorld(entry.world);
    if (!pointInViewport(point, frame.size, frame.lod.cityPadding)) {
      continue;
    }
    ctx.cityContext.beginPath();
    ctx.cityContext.arc(point.x, point.y, STATION_DOT_RADIUS_PX, 0, Math.PI * 2);
    ctx.cityContext.fill();
  }
  ctx.cityContext.restore();
}

export function drawKeyboardFocusRing(ctx: SurfaceContext, visibleCities: VisibleCity[]): void {
  if (!ctx.keyboardNavActive || !ctx.keyboardFocusedCityId) return;
  const target = visibleCities.find(
    (entry) => entry.city.id === ctx.keyboardFocusedCityId
  );
  if (!target) return;
  // A solid accent-amber ring 4px outside the marker. Two strokes
  // (outer white-ish glow + inner amber) so the ring stays legible
  // on both dark-water and bright-marker backgrounds.
  const radius = target.style.radius + 6;
  ctx.cityContext.save();
  ctx.cityContext.beginPath();
  ctx.cityContext.arc(target.x, target.y, radius + 1.5, 0, Math.PI * 2);
  ctx.cityContext.lineWidth = 3;
  ctx.cityContext.strokeStyle = "rgba(15, 23, 41, .85)";
  ctx.cityContext.stroke();
  ctx.cityContext.beginPath();
  ctx.cityContext.arc(target.x, target.y, radius, 0, Math.PI * 2);
  ctx.cityContext.lineWidth = 2;
  ctx.cityContext.strokeStyle = "rgba(245, 158, 11, .95)";
  ctx.cityContext.stroke();
  ctx.cityContext.restore();
}

export function drawSeedPulse(ctx: SurfaceContext, visibleCities: VisibleCity[]): void {
  if (ctx.seedPulseStartedAt === null) return;
  if (visibleCities.length === 0) return;

  // Highest-interest city currently in viewport (already viewport- and
  // LOD-culled by buildRenderPlan). Tie-break on population to keep the
  // pulse stable as the camera nudges around. We don't memoize the
  // target between frames — when the camera moves the "best" city
  // changes naturally, which is the affordance we want.
  let target: VisibleCity | null = null;
  let bestScore = -Infinity;
  for (const candidate of visibleCities) {
    const score = candidate.city.interest * 1000 + candidate.city.pop / 1000;
    if (score > bestScore) {
      bestScore = score;
      target = candidate;
    }
  }
  if (!target) return;

  const elapsed = now() - ctx.seedPulseStartedAt;
  const phase = (elapsed % SEED_PULSE_PERIOD_MS) / SEED_PULSE_PERIOD_MS;
  // Cosine "breathing" between min and max radius; opacity drops as
  // the ring grows so the outer edge dissolves rather than snapping.
  const eased = 0.5 - 0.5 * Math.cos(phase * Math.PI * 2);
  const radius =
    SEED_PULSE_MIN_RADIUS_PX + (SEED_PULSE_MAX_RADIUS_PX - SEED_PULSE_MIN_RADIUS_PX) * eased;
  const opacity = 0.65 * (1 - eased * 0.55);

  ctx.cityContext.save();
  ctx.cityContext.beginPath();
  ctx.cityContext.arc(target.x, target.y, radius, 0, Math.PI * 2);
  ctx.cityContext.lineWidth = 2;
  ctx.cityContext.strokeStyle = `rgba(129, 140, 248, ${opacity.toFixed(3)})`;
  ctx.cityContext.stroke();
  ctx.cityContext.restore();
}

export function drawArrivalPulse(ctx: SurfaceContext, visibleCities: VisibleCity[]): void {
  if (!ctx.arrivalPulse) return;
  const elapsed = now() - ctx.arrivalPulse.startedAt;
  if (elapsed >= ARRIVAL_PULSE_DURATION_MS) return;

  const target = visibleCities.find((entry) => entry.city.id === ctx.arrivalPulse?.city);
  if (!target) return;

  const progress = Math.min(1, elapsed / ARRIVAL_PULSE_DURATION_MS);
  const eased = 1 - (1 - progress) ** 3;
  const radius =
    ARRIVAL_PULSE_MIN_RADIUS_PX + (ARRIVAL_PULSE_MAX_RADIUS_PX - ARRIVAL_PULSE_MIN_RADIUS_PX) * eased;
  const opacity = 1 - progress;

  ctx.cityContext.save();
  ctx.cityContext.beginPath();
  ctx.cityContext.arc(target.x, target.y, radius, 0, Math.PI * 2);
  ctx.cityContext.lineWidth = 2;
  ctx.cityContext.strokeStyle = `rgba(245, 158, 11, ${(opacity * 0.85).toFixed(3)})`;
  ctx.cityContext.stroke();
  ctx.cityContext.restore();
}

export function drawMarker(ctx: SurfaceContext, visibleCity: VisibleCity, style: MarkerStyle): void {
  ctx.cityContext.save();
  ctx.cityContext.beginPath();
  ctx.cityContext.arc(visibleCity.x, visibleCity.y, style.radius, 0, Math.PI * 2);
  ctx.cityContext.fillStyle = toCanvasColor(style.fillColor, style.fillOpacity);
  ctx.cityContext.fill();
  ctx.cityContext.lineWidth = style.weight;
  ctx.cityContext.strokeStyle = toCanvasColor(style.color, style.opacity);
  ctx.cityContext.stroke();
  ctx.cityContext.restore();
}

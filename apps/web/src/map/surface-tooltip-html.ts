import type { MapPlannerState, RouteSegmentRender, VisibleCity } from "./surface-types.ts";

// Tooltip markup builders. Every dynamic value goes through the injected
// `escapeHtml`. Presentation lives in CSS classes (tokens.css, `.ae-map-tooltip`)
// rather than `style=""` attributes so the page CSP does not need
// `style-src-attr 'unsafe-inline'`.

export type EscapeHtml = (value: unknown) => string;
export type FormatMinutes = (minutes: number | null | undefined) => string;

export const TOOLTIP_CLASS = "ae-map-tooltip";
const MUTED = "ae-map-tooltip__muted";
const ACCENT = "ae-map-tooltip__accent";
const OK = "ae-map-tooltip__ok";
const HINT = "ae-map-tooltip__hint";

export function buildSegmentTooltipHtml(
  segment: RouteSegmentRender,
  escapeHtml: EscapeHtml,
  formatMinutes: FormatMinutes
): string {
  const intermediates = Math.max(0, segment.points.length - 2);
  // segment.index is 0-based; users count segments starting at 1.
  const segmentLabel = `Segment ${segment.index + 1}`;
  let body = `<b>${escapeHtml(segment.from)} → ${escapeHtml(segment.to)}</b>`;
  body += `<br><span class="${MUTED}">${escapeHtml(segmentLabel)}</span>`;
  body += `<br><span class="${ACCENT}">🚂 ${escapeHtml(formatMinutes(segment.minutes))}</span>`;
  if (intermediates > 0) {
    body += `<br><span class="${MUTED}">${intermediates} intermediate stop${intermediates === 1 ? "" : "s"}</span>`;
  }
  body += `<br><span class="${HINT}">Click to insert a stop here</span>`;
  return body;
}

export function buildTooltipHtml(
  hit: VisibleCity,
  plannerState: MapPlannerState,
  escapeHtml: EscapeHtml,
  formatMinutes: FormatMinutes,
  formatPopulation: (population: number) => string,
  cityNameOf: (cityId: string) => string
): string {
  const stars = "★".repeat(Math.min(hit.city.interest, 10));
  let tooltip = `<b>${escapeHtml(hit.city.name)}</b><br><span class="${MUTED}">${escapeHtml(hit.city.country)} · ${escapeHtml(formatPopulation(hit.city.pop))}</span><br><span class="${ACCENT}">${escapeHtml(stars)} ${hit.city.interest}/10</span>`;

  if (hit.city.wiki !== undefined) {
    const { wiki, name, country, pop, popDerived, interest } = hit.city;
    tooltip = `<b>${escapeHtml(name)}</b><br><span class="${MUTED}">${escapeHtml(country)}${popDerived ? "" : " · " + escapeHtml(formatPopulation(pop))}</span>`;
    if (wiki) tooltip += `<br><span class="${ACCENT}">Wikimedia interest ${interest}/10 · ${wiki[2]} nearby</span>`;
  }

  if (
    plannerState.showTravelTimes !== false &&
    plannerState.trip.length >= 1 &&
    hit.travelTime !== undefined &&
    hit.travelTime < Infinity &&
    !plannerState.trip.includes(hit.city.id)
  ) {
    const last = plannerState.trip[plannerState.trip.length - 1];
    if (last !== undefined) {
      tooltip += `<br><span class="${OK}">🚂 ${escapeHtml(formatMinutes(hit.travelTime))} from ${escapeHtml(cityNameOf(last))}</span>`;
    }
  }

  return tooltip;
}

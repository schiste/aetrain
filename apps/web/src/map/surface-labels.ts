import type { SurfaceContext } from "./surface-context.ts";
import type { InternalLabelCandidate, MapPlannerState, VisibleCity } from "./surface-types.ts";

export function buildLabelCandidate(
  visibleCity: VisibleCity,
  plannerState: MapPlannerState,
  formatMinutes: (minutes: number | null | undefined) => string,
  mapWidth = Infinity
): InternalLabelCandidate {
  let className = "city-lbl";
  // The marker supplies geographic context. Keep full qualifiers in search and tooltips.
  const {name, country} = visibleCity.city;
  const suffix = " (" + country + ")";
  const qualifier = name.indexOf(" (towards ");
  const shortName = name.endsWith(suffix) ? name.slice(0, -suffix.length)
    : qualifier < 0 ? name : name.slice(0, qualifier);
  let text = shortName;
  if (visibleCity.inTrip) {
    className = "city-lbl trip-lbl";
    text = `${plannerState.trip.indexOf(visibleCity.city.id) + 1}. ${shortName}`;
  } else if (visibleCity.inRoutePath) {
    className = "city-lbl trip-lbl";
    text = `via ${shortName}`;
  } else if (visibleCity.city.interest >= 9) {
    className = "city-lbl top";
  }

  if (
    plannerState.showTravelTimes !== false &&
    plannerState.trip.length >= 1 &&
    !visibleCity.inTrip &&
    visibleCity.travelTime !== undefined &&
    visibleCity.travelTime < Infinity
  ) {
    text = `${shortName} (${formatMinutes(visibleCity.travelTime)})`;
  }

  let x = visibleCity.x + visibleCity.radius + 3;
  if (visibleCity.inTrip && visibleCity.x > mapWidth / 2) {
    // At 12px the monospace trip labels occupy just over 7px per
    // character. Position before collision testing, without DOM reads.
    const width = text.length * 8;
    if (x + width > mapWidth - 64) {
      x = Math.max(4, visibleCity.x - visibleCity.radius - 3 - width);
    }
  }

  return {
    className,
    fadeOpacity: visibleCity.fadeOpacity,
    // Canonical city id: display names are not unique, so only the id works
    // as the cross-frame hysteresis key.
    id: visibleCity.city.id,
    priority: labelPriority(visibleCity, plannerState),
    text,
    x,
    y: visibleCity.y - 7
  };
}

export function labelPriority(visibleCity: VisibleCity, plannerState: MapPlannerState): number {
  if (visibleCity.inTrip) {
    return 300_000 - plannerState.trip.indexOf(visibleCity.city.id);
  }
  if (visibleCity.inRoutePath) {
    return 200_000;
  }

  return visibleCity.city.interest * 10_000 + visibleCity.city.pop / 1000;
}

export function applyLabels(ctx: SurfaceContext, labels: InternalLabelCandidate[]): void {
  ensureLabelPool(ctx, labels.length);

  for (let index = 0; index < labels.length; index += 1) {
    const label = labels[index];
    const node = ctx.labelPool[index];
    if (!label || !node) continue;
    if (node.className !== label.className) {
      node.className = label.className;
    }
    if (node.textContent !== label.text) {
      node.textContent = label.text;
    }
    node.style.display = "block";
    node.style.transform = `translate3d(${Math.round(label.x)}px, ${Math.round(label.y)}px, 0)`;
    // Per-label fade. Empty string lets the CSS default win so we don't
    // accumulate an inline override at full opacity; the equality guard
    // keeps DOM writes off the fast path when the value is unchanged.
    const opacityString =
      label.fadeOpacity >= 1 ? "" : label.fadeOpacity.toFixed(2);
    if (node.style.opacity !== opacityString) {
      node.style.opacity = opacityString;
    }
  }

  for (let index = labels.length; index < ctx.labelPool.length; index += 1) {
    const node = ctx.labelPool[index];
    if (!node) continue;
    node.style.display = "none";
  }
}

function ensureLabelPool(ctx: SurfaceContext, count: number): void {
  while (ctx.labelPool.length < count) {
    const node = document.createElement("div");
    node.style.position = "absolute";
    node.style.left = "0";
    node.style.top = "0";
    node.style.willChange = "transform";
    node.style.display = "none";
    ctx.labelsLayer.appendChild(node);
    ctx.labelPool.push(node);
  }
}

/** Ids of the labels that survived this frame's pack, for next-frame hysteresis. */
export function collectPlacedLabelIds(labels: readonly { id?: string }[]): Set<string> {
  const ids = new Set<string>();
  for (const label of labels) {
    if (label.id) ids.add(label.id);
  }
  return ids;
}

/** How many of `labels` were re-placed from the previous frame's sticky set. */
export function countStickyLabels(
  labels: readonly { id?: string }[],
  previouslyPlacedIds: ReadonlySet<string>
): number {
  if (previouslyPlacedIds.size === 0) return 0;
  let count = 0;
  for (const label of labels) {
    if (label.id && previouslyPlacedIds.has(label.id)) count += 1;
  }
  return count;
}

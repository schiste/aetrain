// Display formatters and small geometry helpers shared across UI
// components and the map surface. Pure functions, no DOM access.

import { formatMinutes } from "../../lib/formatters/duration.ts";
export { formatMinutes };
export { haversine } from "../../lib/geo.ts";

export function escapeHtml(value: unknown): string {
  return String(value)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

export function formatLeg(minutes: number): string {
  return minutes === 0 ? "0h" : formatMinutes(minutes);
}

export function formatPopulation(population: number): string {
  if (population >= 1_000_000) {
    return `${(population / 1_000_000).toFixed(1)}M`;
  }

  return `${Math.round(population / 1_000)}k`;
}

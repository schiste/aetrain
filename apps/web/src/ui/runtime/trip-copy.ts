// Pure text helpers for user-facing trip/dataset copy. Kept DOM-free so they
// can be unit tested under `node --test`.

import { formatMinutes, haversine } from "./format.ts";
import type { GeoPoint } from "../../types/planner-dataset.ts";

export interface ViaSummary {
  /** Stations named inline (an evenly spaced sample of the intermediates). */
  shown: string[];
  /** How many intermediates are not named inline. */
  hidden: number;
  /** "via Dijon, Basel (+24 stops)", or "via Dijon" when nothing is hidden. */
  text: string;
  /** Total intermediate stops. */
  total: number;
}

/** Collapse a long list of intermediate stations to a short phrase. */
export function summarizeVia(intermediates: readonly string[], maxShown = 2): ViaSummary {
  const total = intermediates.length;
  if (total === 0) {
    return { shown: [], hidden: 0, text: "", total };
  }
  let shown: string[];
  if (total <= maxShown) {
    shown = [...intermediates];
  } else {
    // Evenly spaced sample so the phrase reads as a progression along the leg.
    shown = [];
    for (let slot = 1; slot <= maxShown; slot += 1) {
      const index = Math.round((slot * (total + 1)) / (maxShown + 1)) - 1;
      const name = intermediates[Math.min(total - 1, Math.max(0, index))];
      if (name !== undefined && !shown.includes(name)) {
        shown.push(name);
      }
    }
  }
  const hidden = total - shown.length;
  const text =
    hidden > 0
      ? `via ${shown.join(", ")} (+${hidden} ${hidden === 1 ? "stop" : "stops"})`
      : `via ${shown.join(", ")}`;
  return { shown, hidden, text, total };
}

export interface DatasetBlurbInput {
  countryCount: number;
  sourceCount: number;
  /** ISO timestamp of the dataset build, if known. */
  generatedAt?: string | null;
}

/** Plain-language one-liner for the sidebar header. */
export function describeDataset({ countryCount, sourceCount, generatedAt }: DatasetBlurbInput): string {
  const parts = [`Rail trips across ${countryCount} ${countryCount === 1 ? "country" : "countries"}`];
  if (sourceCount > 0) {
    const date = formatDatasetDate(generatedAt);
    parts.push(`data from ${sourceCount} sources${date ? ` (${date})` : ""}`);
  }
  return parts.join(" · ");
}

export function formatDatasetDate(iso: string | null | undefined): string {
  if (!iso) return "";
  const parsed = new Date(iso);
  if (Number.isNaN(parsed.getTime())) return "";
  return new Intl.DateTimeFormat("en", { month: "short", year: "numeric", timeZone: "UTC" }).format(parsed);
}

/** The map counter, e.g. "561 cities shown — adjust filters". */
export function formatCityCount(shown: number): string {
  if (shown === 0) {
    return "No cities shown — adjust filters";
  }
  return `${shown} ${shown === 1 ? "city" : "cities"} shown — adjust filters`;
}

interface ShareCity extends GeoPoint {
  name: string;
  country: string;
}

export interface ShareTextInput {
  trip: readonly string[];
  segments: readonly ({ time?: number } | null | undefined)[];
  cityMap: Readonly<Record<string, ShareCity | undefined>>;
  url: string;
}

/** Human-readable trip summary for the clipboard / share sheet. */
export function buildShareText({ trip, segments, cityMap, url }: ShareTextInput): string {
  const names = trip.map((id) => cityMap[id]?.name ?? id);
  const lines = [`My rail trip: ${names.join(" → ")}`, ""];
  let totalMinutes = 0;
  let distanceKm = 0;
  const countries = new Set<string>();
  for (let index = 0; index < trip.length; index += 1) {
    const id = trip[index];
    if (id === undefined) continue;
    const city = cityMap[id];
    const minutes = index > 0 ? segments[index - 1]?.time ?? 0 : 0;
    totalMinutes += minutes;
    if (city) countries.add(city.country);
    const previousId = index > 0 ? trip[index - 1] : undefined;
    const previous = previousId !== undefined ? cityMap[previousId] : undefined;
    if (previous && city) distanceKm += haversine(previous, city);
    const where = city ? `${city.name}, ${city.country}` : id;
    const leg = minutes > 0 && previous ? ` — ${formatMinutes(minutes)} by train from ${previous.name}` : "";
    lines.push(`${index + 1}. ${where}${leg}`);
  }
  lines.push(
    "",
    `Total: ${trip.length} ${trip.length === 1 ? "stop" : "stops"} · ${formatMinutes(totalMinutes)} on trains · about ${Math.round(distanceKm)} km as the crow flies · ${countries.size} ${countries.size === 1 ? "country" : "countries"}`,
    `Open this trip: ${url}`
  );
  return lines.join("\n");
}

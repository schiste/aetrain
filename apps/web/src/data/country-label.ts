import { regionName } from "../lib/formatters/display.ts";

const FALLBACK_COUNTRY_LABELS: Record<string, string> = {
  AT: "Austria",
  GB: "United Kingdom",
  CH: "Switzerland",
  DE: "Germany",
  ES: "Spain",
  FR: "France",
  LU: "Luxembourg",
  ZZ: "Imported"
};

export function countryLabel(countryCode: string | null | undefined): string {
  const normalizedCode = String(countryCode || "").trim().toUpperCase();
  if (!normalizedCode) {
    return "Unknown";
  }
  // Keep the map, city search and coverage messages consistent across ICU versions.
  if (normalizedCode === "BA") return "Bosnia and Herzegovina";
  if (normalizedCode === "TR") return "Turkey";
  return (
    regionName(normalizedCode) ||
    FALLBACK_COUNTRY_LABELS[normalizedCode] ||
    normalizedCode
  );
}

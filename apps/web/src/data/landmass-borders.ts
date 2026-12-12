// Generated from the same Natural Earth boundaries as the country matcher.
// See data/reference/README.md for the source and regeneration command.
import type { RawBorderRecord } from "../map/landmass-model.ts";
import { countryLabel } from "./country-label.ts";
import polygons from "./landmass.json" with { type: "json" };

export const borderData: RawBorderRecord[] = Object.entries(polygons).map(([code, coordinates]) => ({
  n: countryLabel(code),
  t: "M",
  c: coordinates
}));

// Reuse the pipeline's higher-resolution coastline at railway scale. The
// compact fixture stays unchanged for hermetic browser tests.
import raw from "../../../../data/reference/europe-countries.geojson?raw";
import type { RawBorderRecord } from "../map/landmass-model.ts";
import { countryLabel } from "./country-label.ts";

type Feature = { properties: { cc: string }; geometry: { coordinates: number[][][][] } };
const { features } = JSON.parse(raw) as { features: Feature[] };
export const borderData: RawBorderRecord[] = features.map(({ properties, geometry }) => ({
  n: countryLabel(properties.cc),
  t: "M",
  c: geometry.coordinates
}));

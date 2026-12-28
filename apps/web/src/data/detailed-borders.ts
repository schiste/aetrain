import countries from "../../../../data/reference/europe-countries.geojson?packed";
import type { RawBorderRecord } from "../map/landmass-model.ts";
import { unpackRing } from "./border-codec.ts";
import { countryLabel } from "./country-label.ts";

export const borderData: RawBorderRecord[] = countries.map(([code, polygons]) => ({
  n: countryLabel(code),
  t: "M",
  c: polygons.map(polygon => polygon.map(unpackRing))
}));

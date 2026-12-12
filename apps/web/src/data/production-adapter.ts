import { cityNames } from "./city-names.ts";
import { cityInterest, type InterestIndex } from "../journey/interest.ts";
import { hasRailShape } from "./rail-shape.ts";
import { createDiagnostics } from "../app-shell/diagnostics.ts";
import type {
  GeoPoint,
  PlannerCity,
  PlannerDataset,
  PlannerStation,
  PlannerRouteData,
  ProductionArtifactBundle,
  RawCityLocation,
  RawEdgeGeometries,
  RawEdgeGeometryPoint,
  RoutePair,
  SearchIndexEntry
} from "../types/planner-dataset.ts";
import {
  assertPlannerDataset,
  assertProductionArtifactBundle
} from "./planner-dataset-contracts.ts";
import { makeUndirectedRouteKey } from "./route-keys.ts";

import { countryLabel } from "./country-label.ts";

const diagnostics = createDiagnostics("web/data/production-adapter");

export function buildProductionPlannerData({
  meta,
  rawCities,
  rawEdges,
  rawEdgeGeometries,
  rawStations,
  rawCityIdRedirects
}: ProductionArtifactBundle, index?: InterestIndex | null): PlannerDataset {
  assertProductionArtifactBundle(
    { meta, rawCities, rawEdges, rawEdgeGeometries, rawStations, rawCityIdRedirects },
    "Production runtime artifact bundle"
  );
  diagnostics.debug("adapting production runtime bundle", {
    dataset_version: meta.dataset_version,
    raw_city_count: rawCities.length,
    raw_edge_count: rawEdges.length,
    raw_geometry_count: rawEdgeGeometries.geometries.length,
    raw_station_count: rawStations?.stations.length ?? 0
  });

  const neighborMap = new Map<string, Set<string>>();
  for (const edge of rawEdges) {
    let fromSet = neighborMap.get(edge.from_city_id);
    if (!fromSet) {
      fromSet = new Set<string>();
      neighborMap.set(edge.from_city_id, fromSet);
    }
    let toSet = neighborMap.get(edge.to_city_id);
    if (!toSet) {
      toSet = new Set<string>();
      neighborMap.set(edge.to_city_id, toSet);
    }
    fromSet.add(edge.to_city_id);
    toSet.add(edge.from_city_id);
  }

  const displayNameById = cityNames(rawCities, neighborMap);

  const cities: PlannerCity[] = rawCities.map((city): PlannerCity => {
    const degree = neighborMap.get(city.city_id)?.size || 0;
    const popDerived = city.population == null;
    const row = index?.[city.city_id];
    const wiki = Array.isArray(row) && row.length === 6 && row.every(n => Number.isSafeInteger(n) && n >= 0)
      ? row : null;
    const interestDerived = index === undefined ? city.interest_score == null : !wiki;
    const population = city.population ?? derivePopulation(degree, (city.station_count ?? city.station_ids?.length) || 1);
    const interest = index === undefined ? city.interest_score ?? deriveInterest(degree)
      : wiki ? cityInterest(wiki).total : 1;
    const mapLocation = city.map_location ?? city.location;

    return {
      id: city.city_id,
      name: displayNameById.get(city.city_id) ?? city.display_name,
      lat: mapLocation.lat,
      lon: mapLocation.lon,
      country: countryLabel(city.country_code),
      pop: population,
      popDerived,
      interest,
      ...(index !== undefined ? { wiki } : {}),
      interestDerived
    };
  });

  const plannerStations: PlannerStation[] = rawStations?.stations
    ?.map((station): PlannerStation | null => {
      const rawCity = rawCities[station.city_index];
      if (!rawCity) {
        return null;
      }
      const cityName = displayNameById.get(rawCity.city_id);
      if (!cityName) {
        return null;
      }
      return {
        stationId: station.station_id,
        name: station.display_name,
        cityIndex: station.city_index,
        cityId: rawCity.city_id,
        cityName,
        lat: station.lat_e5 / 100_000,
        lon: station.lon_e5 / 100_000,
        railAnchorLat:
          station.rail_anchor_lat_e5 === undefined || station.rail_anchor_lat_e5 === null
            ? undefined
            : station.rail_anchor_lat_e5 / 100_000,
        railAnchorLon:
          station.rail_anchor_lon_e5 === undefined || station.rail_anchor_lon_e5 === null
            ? undefined
            : station.rail_anchor_lon_e5 / 100_000,
        stationKind: station.station_kind ?? undefined,
        stationScope: station.station_scope ?? undefined,
        stationComplexId: station.station_complex_id ?? undefined,
        wikidataQid: station.wikidata_qid ?? undefined,
        uicCode: station.uic_code ?? undefined,
        prominence: station.prominence ?? undefined
      };
    })
    .filter((station): station is PlannerStation => station !== null) ?? [];

  const fallbackLocationByCityId = new Map<string, RawCityLocation>(
    rawCities.map((city) => [city.city_id, city.map_location ?? city.location])
  );
  const geometryByDirectedKey = decodeRawEdgeGeometriesById(rawEdgeGeometries);

  const routeData: PlannerRouteData = {};
  const routePairs: RoutePair[] = [];
  for (const edge of rawEdges) {
    const from = edge.from_city_id;
    const to = edge.to_city_id;
    if (!displayNameById.has(from) || !displayNameById.has(to) || from === to) {
      continue;
    }

    const directGeometry = geometryByDirectedKey.get(geometryKey(from, to));
    let geometry: GeoPoint[];
    if (directGeometry) {
      geometry = directGeometry;
    } else {
      const fromLocation = fallbackLocationByCityId.get(edge.from_city_id);
      const toLocation = fallbackLocationByCityId.get(edge.to_city_id);
      const fallbackGeometry: GeoPoint[] = [];
      if (fromLocation) fallbackGeometry.push(fromLocation);
      if (toLocation) fallbackGeometry.push(toLocation);
      geometry = fallbackGeometry;
    }

    const pair: RoutePair = {
      from,
      minutes: edge.duration_min,
      to,
      geometry,
      isStubGeometry: !directGeometry
    };
    // Itinerary attributes are optional (datasets written before them lack
    // them) and only attached when present, keeping route pairs compact.
    if (typeof edge.change_count_estimate === "number") {
      pair.changes = edge.change_count_estimate;
    }
    if (typeof edge.service_class === "string") {
      pair.serviceClass = edge.service_class;
    }
    if (edge.night === true) {
      pair.night = true;
    }
    if (typeof edge.direct === "boolean") {
      pair.direct = edge.direct;
    }
    routePairs.push(pair);
    const routeKey = makeUndirectedRouteKey(from, to);
    routeData[routeKey] = Math.min(routeData[routeKey] ?? Infinity, edge.duration_min);
  }

  const searchIndex: SearchIndexEntry[] = cities.map(
    (city, cityIndex): SearchIndexEntry => {
      const cityNameNormalized = normalizeSearchValue(city.name);
      const countryNormalized = normalizeSearchValue(city.country);
      const rawCity = rawCities[cityIndex];
      const aliasNormalized = Array.from(
        new Set(
          (rawCity?.aliases || [])
            .map((alias) => normalizeSearchValue(alias))
            .filter((alias): alias is string => Boolean(alias))
        )
      );
      return {
        cityIndex,
        cityNameNormalized,
        countryNormalized,
        aliasesNormalized: aliasNormalized,
        searchText: `${cityNameNormalized} ${countryNormalized} ${aliasNormalized.join(" ")}`
      };
    }
  );

  const uniqueCountryCount = new Set(rawCities.map((city) => city.country_code)).size;

  const dataset = assertPlannerDataset({
    id: "production",
    label: "Production",
    description: `Validated Europe runtime snapshot · ${uniqueCountryCount} countries · ${rawCities.length} cities · ${Object.keys(routeData).length} undirected routes`,
    meta,
    cities,
    stations: plannerStations,
    plannerArtifacts: {
      routePairs,
      searchIndex
    },
    routeData,
    ...(rawCityIdRedirects && Object.keys(rawCityIdRedirects.redirects).length > 0
      ? { cityIdRedirects: rawCityIdRedirects.redirects }
      : {})
  }, "Production planner dataset");
  diagnostics.info("adapted production planner dataset", {
    dataset_version: dataset.meta?.dataset_version || null,
    city_count: dataset.cities.length,
    station_count: dataset.stations?.length ?? 0,
    route_count: Object.keys(dataset.routeData).length
  });
  return dataset;
}

function decodeGeometryPoints(points: RawEdgeGeometryPoint[]): GeoPoint[] {
  return points.map((point) => ({
    lat: point.lat_e5 / 100_000,
    lon: point.lon_e5 / 100_000
  }));
}

/**
 * Decode a RawEdgeGeometries artifact into a map of GeoPoint polylines keyed
 * by `geometryKey(fromId, toId)` (canonical city ids). Shared by both planner
 * engines' deferred-geometry paths so they decode the wire format identically.
 */
export function decodeRawEdgeGeometriesById(
  rawEdgeGeometries: RawEdgeGeometries
): Map<string, GeoPoint[]> {
  const out = new Map<string, GeoPoint[]>();
  for (const geometry of rawEdgeGeometries.geometries) {
    if (!hasRailShape(geometry)) continue;
    out.set(
      geometryKey(geometry.from_city_id, geometry.to_city_id),
      decodeGeometryPoints(geometry.points)
    );
  }
  return out;
}

/** LOD per directed geometry key; only geometries that carry `lod` appear. */
export function decodeRawEdgeGeometryLods(
  rawEdgeGeometries: RawEdgeGeometries
): Map<string, number> {
  const out = new Map<string, number>();
  for (const geometry of rawEdgeGeometries.geometries) {
    if (geometry.lod !== undefined && hasRailShape(geometry)) {
      out.set(geometryKey(geometry.from_city_id, geometry.to_city_id), geometry.lod);
    }
  }
  return out;
}

/** Directed `"<fromId> <toId>"` key. Ids never contain spaces. */
export function geometryKey(fromId: string, toId: string): string {
  return `${fromId} ${toId}`;
}

function deriveInterest(degree: number): number {
  if (degree >= 14) return 9;
  if (degree >= 9) return 8;
  if (degree >= 6) return 7;
  if (degree >= 4) return 6;
  if (degree >= 2) return 5;
  if (degree >= 1) return 4;
  return 3;
}

function derivePopulation(degree: number, stationCount: number): number {
  if (degree >= 14) return 600_000;
  if (degree >= 9) return 350_000;
  if (degree >= 6) return 220_000;
  if (degree >= 4) return 160_000;
  if (degree >= 2) return 110_000;
  return Math.max(50_000, stationCount * 25_000);
}

function normalizeSearchValue(value: unknown): string {
  return String(value || "")
    .normalize("NFKD")
    .replaceAll(/\p{Diacritic}/gu, "")
    .toLowerCase()
    .trim();
}

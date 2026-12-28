import { assertCityIdRedirectsArtifact } from "./city-id-redirects.ts";
import type {
  GeoPoint,
  PlannerArtifacts,
  PlannerCity,
  PlannerDataset,
  PlannerStation,
  ProductionArtifactBundle,
  RawCity,
  RawCityLocation,
  RawBookingProvidersArtifact,
  RawEdge,
  RawEdgeDetailArtifact,
  RawEdgeGeometries,
  RawEdgeGeometryPoint,
  RawStationArtifact,
  RuntimeArtifactMeta
} from "../types/planner-dataset.ts";
import { parseRouteKey } from "./route-keys.ts";

export function assertPlannerDataset(
  dataset: unknown,
  context = "planner dataset"
): PlannerDataset {
  assertPlannerDatasetShape(dataset, context);
  return dataset;
}

function assertPlannerDatasetShape(
  dataset: unknown,
  context: string
): asserts dataset is PlannerDataset {
  assertRecord(dataset, context);

  if (dataset.id !== "production") {
    throw new Error(
      `${context} must have id "production", received ${JSON.stringify(dataset.id)}`
    );
  }

  assertString(dataset.label, `${context}.label`);
  assertString(dataset.description, `${context}.description`);
  assertCities(dataset.cities, `${context}.cities`);
  const cities = dataset.cities;
  if (dataset.stations !== undefined) {
    assertPlannerStations(dataset.stations, `${context}.stations`, cities.length);
  }
  assertRouteData(dataset.routeData, `${context}.routeData`);
  if (dataset.plannerArtifacts !== undefined) {
    assertPlannerArtifacts(
      dataset.plannerArtifacts,
      `${context}.plannerArtifacts`
    );
  }

  if (dataset.meta !== undefined) {
    assertRuntimeArtifactMeta(dataset.meta, `${context}.meta`);
  }
  if (dataset.cityIdRedirects !== undefined) {
    assertCityIdRedirectsArtifact(
      { redirects: dataset.cityIdRedirects },
      `${context}.cityIdRedirects`
    );
  }
}

export function assertProductionArtifactBundle(
  bundle: unknown,
  context = "production artifact bundle"
): ProductionArtifactBundle {
  assertProductionArtifactBundleShape(bundle, context);
  return bundle;
}

function assertProductionArtifactBundleShape(
  bundle: unknown,
  context: string
): asserts bundle is ProductionArtifactBundle {
  assertRecord(bundle, context);
  assertRuntimeArtifactMeta(bundle.meta, `${context}.meta`);
  assertRuntimeCities(bundle.rawCities, `${context}.rawCities`);
  assertRuntimeEdges(bundle.rawEdges, `${context}.rawEdges`);
  if (bundle.rawStations !== undefined && bundle.rawStations !== null) {
    assertRuntimeStationArtifact(bundle.rawStations, `${context}.rawStations`);
  }
  assertRuntimeEdgeGeometries(
    bundle.rawEdgeGeometries,
    `${context}.rawEdgeGeometries`
  );
  if (bundle.rawCityIdRedirects !== undefined && bundle.rawCityIdRedirects !== null) {
    assertCityIdRedirectsArtifact(
      bundle.rawCityIdRedirects,
      `${context}.rawCityIdRedirects`
    );
  }
}

export function assertRuntimeArtifactMeta(
  meta: unknown,
  context: string
): asserts meta is RuntimeArtifactMeta {
  assertRecord(meta, context);
  assertString(meta.dataset_version, `${context}.dataset_version`);

  if (
    typeof meta.schema_version !== "number"
    || !Number.isFinite(meta.schema_version)
  ) {
    throw new Error(`${context}.schema_version must be a finite number`);
  }

  if (meta.generated_at !== undefined) {
    assertString(meta.generated_at, `${context}.generated_at`);
  }
}

function assertCities(cities: unknown, context: string): asserts cities is PlannerCity[] {
  if (!Array.isArray(cities)) {
    throw new Error(`${context} must be an array`);
  }

  const seenIds = new Set<string>();
  for (let index = 0; index < cities.length; index += 1) {
    const cityContext = `${context}[${index}]`;
    const city = cities[index];
    assertRecord(city, cityContext);
    assertString(city.id, `${cityContext}.id`);
    if (seenIds.has(city.id)) {
      throw new Error(`${cityContext}.id duplicates an earlier city: ${city.id}`);
    }
    seenIds.add(city.id);
    assertString(city.name, `${cityContext}.name`);
    assertString(city.country, `${cityContext}.country`);
    assertFiniteNumber(city.lat, `${cityContext}.lat`);
    assertFiniteNumber(city.lon, `${cityContext}.lon`);
    assertFiniteNumber(city.pop, `${cityContext}.pop`);
    assertFiniteNumber(city.interest, `${cityContext}.interest`);
  }
}

function assertPlannerStations(
  stations: unknown,
  context: string,
  cityCount: number
): asserts stations is PlannerStation[] {
  if (!Array.isArray(stations)) {
    throw new Error(`${context} must be an array`);
  }

  for (let index = 0; index < stations.length; index += 1) {
    const stationContext = `${context}[${index}]`;
    const station = stations[index];
    assertRecord(station, stationContext);
    assertString(station.stationId, `${stationContext}.stationId`);
    assertString(station.name, `${stationContext}.name`);
    assertString(station.cityId, `${stationContext}.cityId`);
    assertString(station.cityName, `${stationContext}.cityName`);
    assertFiniteNumber(station.cityIndex, `${stationContext}.cityIndex`);
    assertFiniteNumber(station.lat, `${stationContext}.lat`);
    assertFiniteNumber(station.lon, `${stationContext}.lon`);
    if (station.cityIndex < 0 || station.cityIndex >= cityCount) {
      throw new Error(`${stationContext}.cityIndex must reference a city`);
    }
    if (station.railAnchorLat !== undefined && station.railAnchorLat !== null) {
      assertFiniteNumber(station.railAnchorLat, `${stationContext}.railAnchorLat`);
    }
    if (station.railAnchorLon !== undefined && station.railAnchorLon !== null) {
      assertFiniteNumber(station.railAnchorLon, `${stationContext}.railAnchorLon`);
    }
    if (station.stationKind !== undefined && station.stationKind !== null) {
      assertString(station.stationKind, `${stationContext}.stationKind`);
    }
    if (station.stationScope !== undefined && station.stationScope !== null) {
      assertString(station.stationScope, `${stationContext}.stationScope`);
    }
    if (
      station.stationComplexId !== undefined &&
      station.stationComplexId !== null
    ) {
      assertString(station.stationComplexId, `${stationContext}.stationComplexId`);
    }
    if (station.wikidataQid !== undefined && station.wikidataQid !== null) {
      assertString(station.wikidataQid, `${stationContext}.wikidataQid`);
    }
    if (station.uicCode !== undefined && station.uicCode !== null) {
      assertString(station.uicCode, `${stationContext}.uicCode`);
    }
    if (station.prominence !== undefined && station.prominence !== null) {
      assertFiniteNumber(station.prominence, `${stationContext}.prominence`);
    }
  }
}

function assertRouteData(routeData: unknown, context: string): void {
  assertRecord(routeData, context);

  for (const [routeKey, durationMinutes] of Object.entries(routeData)) {
    if (parseRouteKey(routeKey) === null) {
      throw new Error(
        `${context} contains an invalid route key: ${JSON.stringify(routeKey)}`
      );
    }

    if (typeof durationMinutes !== "number" || !Number.isFinite(durationMinutes)) {
      throw new Error(`${context}.${routeKey} must be a finite number`);
    }

    if (durationMinutes < 0) {
      throw new Error(`${context}.${routeKey} must be non-negative`);
    }
  }
}

export function assertRuntimeCities(
  rawCities: unknown,
  context: string
): asserts rawCities is RawCity[] {
  if (!Array.isArray(rawCities)) {
    throw new Error(`${context} must be an array`);
  }

  const seenIds = new Set<string>();
  for (let index = 0; index < rawCities.length; index += 1) {
    const cityContext = `${context}[${index}]`;
    const city = rawCities[index];
    assertRecord(city, cityContext);
    assertString(city.city_id, `${cityContext}.city_id`);
    if (seenIds.has(city.city_id)) {
      throw new Error(`${cityContext}.city_id duplicates an earlier city: ${city.city_id}`);
    }
    seenIds.add(city.city_id);
    assertString(city.display_name, `${cityContext}.display_name`);
    assertString(city.country_code, `${cityContext}.country_code`);
    assertLocation(city.location, `${cityContext}.location`);
    if (city.map_location !== undefined && city.map_location !== null) {
      assertLocation(city.map_location, `${cityContext}.map_location`);
    }
    if (city.rail_profile !== undefined && city.rail_profile !== null) {
      assertCityRailProfile(city.rail_profile, `${cityContext}.rail_profile`);
    }

    if (city.population !== undefined && city.population !== null) {
      assertFiniteNumber(city.population, `${cityContext}.population`);
    }

    if (city.interest_score !== undefined && city.interest_score !== null) {
      assertFiniteNumber(city.interest_score, `${cityContext}.interest_score`);
    }
  }
}

function assertCityRailProfile(profile: unknown, context: string): void {
  assertRecord(profile, context);
  assertString(profile.city_id, `${context}.city_id`);
  assertLocation(profile.map_location, `${context}.map_location`);
  assertString(profile.anchor_strategy, `${context}.anchor_strategy`);
  assertString(profile.confidence, `${context}.confidence`);
  assertFiniteNumber(profile.terminal_count, `${context}.terminal_count`);
  assertFiniteNumber(profile.terminal_spread_m, `${context}.terminal_spread_m`);
  assertFiniteNumber(
    profile.civic_to_map_distance_m,
    `${context}.civic_to_map_distance_m`
  );

  if (!Array.isArray(profile.terminal_station_ids)) {
    throw new Error(`${context}.terminal_station_ids must be an array`);
  }
  for (let index = 0; index < profile.terminal_station_ids.length; index += 1) {
    assertString(
      profile.terminal_station_ids[index],
      `${context}.terminal_station_ids[${index}]`
    );
  }

  if (!Array.isArray(profile.terminals)) {
    throw new Error(`${context}.terminals must be an array`);
  }
  for (let index = 0; index < profile.terminals.length; index += 1) {
    const terminalContext = `${context}.terminals[${index}]`;
    const terminal = profile.terminals[index];
    assertRecord(terminal, terminalContext);
    if (terminal.station_id !== undefined && terminal.station_id !== null) {
      assertString(terminal.station_id, `${terminalContext}.station_id`);
    }
    if (terminal.display_name !== undefined && terminal.display_name !== null) {
      assertString(terminal.display_name, `${terminalContext}.display_name`);
    }
    if (terminal.station_location !== undefined && terminal.station_location !== null) {
      assertLocation(terminal.station_location, `${terminalContext}.station_location`);
    }
    assertLocation(terminal.rail_location, `${terminalContext}.rail_location`);
    if (
      terminal.station_to_rail_distance_m !== undefined &&
      terminal.station_to_rail_distance_m !== null
    ) {
      assertFiniteNumber(
        terminal.station_to_rail_distance_m,
        `${terminalContext}.station_to_rail_distance_m`
      );
    }
    assertFiniteNumber(
      terminal.edge_endpoint_use_count,
      `${terminalContext}.edge_endpoint_use_count`
    );
  }
}

export function assertRuntimeEdges(
  rawEdges: unknown,
  context: string
): asserts rawEdges is RawEdge[] {
  if (!Array.isArray(rawEdges)) {
    throw new Error(`${context} must be an array`);
  }

  for (let index = 0; index < rawEdges.length; index += 1) {
    const edgeContext = `${context}[${index}]`;
    const edge = rawEdges[index];
    assertRecord(edge, edgeContext);
    assertString(edge.from_city_id, `${edgeContext}.from_city_id`);
    assertString(edge.to_city_id, `${edgeContext}.to_city_id`);
    assertFiniteNumber(edge.duration_min, `${edgeContext}.duration_min`);
    // Itinerary fields are optional: datasets written before they existed
    // must keep loading, but when present they must have the right type.
    if (edge.service_class !== undefined && typeof edge.service_class !== "string") {
      throw new Error(`${edgeContext}.service_class must be a string when present`);
    }
    if (edge.night !== undefined && typeof edge.night !== "boolean") {
      throw new Error(`${edgeContext}.night must be a boolean when present`);
    }
    if (
      edge.direct !== undefined &&
      edge.direct !== null &&
      typeof edge.direct !== "boolean"
    ) {
      throw new Error(`${edgeContext}.direct must be a boolean or null when present`);
    }
    const changes = edge.change_count_estimate;
    if (
      changes !== undefined &&
      changes !== null &&
      (typeof changes !== "number" || !Number.isInteger(changes) || changes < 0)
    ) {
      throw new Error(
        `${edgeContext}.change_count_estimate must be a non-negative integer or null when present`
      );
    }
  }
}

const CLOCK_TIME = /^([01]\d|2[0-3]):[0-5]\d$/;
const BOOKING_PLACEHOLDERS = new Set(["{from}", "{to}", "{date}", "{time}"]);

function assertOptionalClock(
  value: unknown,
  context: string
): void {
  if (value !== undefined && (typeof value !== "string" || !CLOCK_TIME.test(value))) {
    throw new Error(`${context} must be a HH:MM time when present`);
  }
}

/** Validates the lazily loaded `edge-details.json` side artifact. */
export function assertRuntimeEdgeDetails(
  artifact: unknown,
  context: string
): asserts artifact is RawEdgeDetailArtifact {
  assertRecord(artifact, context);
  assertFiniteNumber(artifact.schema_version, `${context}.schema_version`);
  if (!Array.isArray(artifact.lines)) {
    throw new Error(`${context}.lines must be an array`);
  }
  const lineCount = artifact.lines.length;
  for (let index = 0; index < lineCount; index += 1) {
    if (typeof artifact.lines[index] !== "string") {
      throw new Error(`${context}.lines[${index}] must be a string`);
    }
  }
  if (!Array.isArray(artifact.edges)) {
    throw new Error(`${context}.edges must be an array`);
  }
  for (let index = 0; index < artifact.edges.length; index += 1) {
    const edgeContext = `${context}.edges[${index}]`;
    const edge: unknown = artifact.edges[index];
    assertRecord(edge, edgeContext);
    assertString(edge.from_city_id, `${edgeContext}.from_city_id`);
    assertString(edge.to_city_id, `${edgeContext}.to_city_id`);
    if (edge.frequency_per_weekday !== undefined) {
      assertFiniteNumber(edge.frequency_per_weekday, `${edgeContext}.frequency_per_weekday`);
    }
    assertOptionalClock(edge.first_departure, `${edgeContext}.first_departure`);
    assertOptionalClock(edge.last_departure, `${edgeContext}.last_departure`);
    if (edge.operators !== undefined) {
      if (!Array.isArray(edge.operators)) {
        throw new Error(`${edgeContext}.operators must be an array when present`);
      }
      for (let operatorIndex = 0; operatorIndex < edge.operators.length; operatorIndex += 1) {
        const operatorContext = `${edgeContext}.operators[${operatorIndex}]`;
        const operator: unknown = edge.operators[operatorIndex];
        assertRecord(operator, operatorContext);
        assertString(operator.name, `${operatorContext}.name`);
        if (operator.booking_provider !== undefined) {
          assertString(operator.booking_provider, `${operatorContext}.booking_provider`);
        }
      }
    }
    if (edge.lines !== undefined) {
      if (!Array.isArray(edge.lines)) {
        throw new Error(`${edgeContext}.lines must be an array when present`);
      }
      for (const line of edge.lines as unknown[]) {
        if (typeof line !== "number" || !Number.isInteger(line) || line < 0 || line >= lineCount) {
          throw new Error(`${edgeContext}.lines must index the line table`);
        }
      }
    }
  }
}

function assertHttpsUrl(value: unknown, context: string): asserts value is string {
  assertString(value, context);
  if (!value.startsWith("https://") || /\s/.test(value)) {
    throw new Error(`${context} must be an https URL without whitespace`);
  }
}

/** Validates `booking-providers.json`; only https links and known placeholders pass. */
export function assertRuntimeBookingProviders(
  artifact: unknown,
  context: string
): asserts artifact is RawBookingProvidersArtifact {
  assertRecord(artifact, context);
  assertFiniteNumber(artifact.schema_version, `${context}.schema_version`);
  if (!Array.isArray(artifact.providers)) {
    throw new Error(`${context}.providers must be an array`);
  }
  const seen = new Set<string>();
  for (let index = 0; index < artifact.providers.length; index += 1) {
    const providerContext = `${context}.providers[${index}]`;
    const provider: unknown = artifact.providers[index];
    assertRecord(provider, providerContext);
    assertString(provider.id, `${providerContext}.id`);
    if (seen.has(provider.id)) {
      throw new Error(`${providerContext}.id duplicates an earlier provider`);
    }
    seen.add(provider.id);
    assertString(provider.name, `${providerContext}.name`);
    assertHttpsUrl(provider.homepage, `${providerContext}.homepage`);
    if (typeof provider.prefill !== "boolean") {
      throw new Error(`${providerContext}.prefill must be a boolean`);
    }
    if (provider.url_template !== undefined) {
      assertHttpsUrl(provider.url_template, `${providerContext}.url_template`);
      for (const placeholder of provider.url_template.match(/\{[^}]*\}/g) ?? []) {
        if (!BOOKING_PLACEHOLDERS.has(placeholder)) {
          throw new Error(`${providerContext}.url_template has unknown placeholder ${placeholder}`);
        }
      }
    }
    if (provider.prefill !== (provider.url_template !== undefined)) {
      throw new Error(`${providerContext}.prefill must agree with url_template`);
    }
  }
}

export function assertRuntimeStationArtifact(
  artifact: unknown,
  context: string
): asserts artifact is RawStationArtifact {
  assertRecord(artifact, context);
  if (!Array.isArray(artifact.stations)) {
    throw new Error(`${context}.stations must be an array`);
  }

  for (let index = 0; index < artifact.stations.length; index += 1) {
    const stationContext = `${context}.stations[${index}]`;
    const station = artifact.stations[index];
    assertRecord(station, stationContext);
    assertString(station.station_id, `${stationContext}.station_id`);
    assertString(station.display_name, `${stationContext}.display_name`);
    assertFiniteNumber(station.city_index, `${stationContext}.city_index`);
    assertFiniteNumber(station.lat_e5, `${stationContext}.lat_e5`);
    assertFiniteNumber(station.lon_e5, `${stationContext}.lon_e5`);
    if (
      station.rail_anchor_lat_e5 !== undefined &&
      station.rail_anchor_lat_e5 !== null
    ) {
      assertFiniteNumber(
        station.rail_anchor_lat_e5,
        `${stationContext}.rail_anchor_lat_e5`
      );
    }
    if (
      station.rail_anchor_lon_e5 !== undefined &&
      station.rail_anchor_lon_e5 !== null
    ) {
      assertFiniteNumber(
        station.rail_anchor_lon_e5,
        `${stationContext}.rail_anchor_lon_e5`
      );
    }
    if (station.station_kind !== undefined && station.station_kind !== null) {
      assertString(station.station_kind, `${stationContext}.station_kind`);
    }
    if (station.station_scope !== undefined && station.station_scope !== null) {
      assertString(station.station_scope, `${stationContext}.station_scope`);
    }
    if (
      station.station_complex_id !== undefined &&
      station.station_complex_id !== null
    ) {
      assertString(station.station_complex_id, `${stationContext}.station_complex_id`);
    }
    if (station.wikidata_qid !== undefined && station.wikidata_qid !== null) {
      assertString(station.wikidata_qid, `${stationContext}.wikidata_qid`);
    }
    if (station.uic_code !== undefined && station.uic_code !== null) {
      assertString(station.uic_code, `${stationContext}.uic_code`);
    }
    if (station.prominence !== undefined && station.prominence !== null) {
      assertFiniteNumber(station.prominence, `${stationContext}.prominence`);
    }
  }
}

export function assertRuntimeEdgeGeometries(
  rawEdgeGeometries: unknown,
  context: string,
  allowEmpty = false
): asserts rawEdgeGeometries is RawEdgeGeometries {
  assertRecord(rawEdgeGeometries, context);
  if (!Array.isArray(rawEdgeGeometries.geometries)) {
    throw new Error(`${context}.geometries must be an array`);
  }

  for (let index = 0; index < rawEdgeGeometries.geometries.length; index += 1) {
    const geometryContext = `${context}.geometries[${index}]`;
    const geometry = rawEdgeGeometries.geometries[index];
    assertRecord(geometry, geometryContext);
    assertString(geometry.from_city_id, `${geometryContext}.from_city_id`);
    assertString(geometry.to_city_id, `${geometryContext}.to_city_id`);
    assertString(geometry.source, `${geometryContext}.source`);
    // A legacy tile can carry an empty placeholder before geometry arrives.
    if (allowEmpty && Array.isArray(geometry.points) && geometry.points.length === 0) continue;
    assertPolylinePoints(geometry.points, `${geometryContext}.points`);
  }
}

function assertPlannerArtifacts(
  artifacts: unknown,
  context: string
): asserts artifacts is PlannerArtifacts {
  assertRecord(artifacts, context);

  if (artifacts.routePairs !== undefined) {
    if (!Array.isArray(artifacts.routePairs)) {
      throw new Error(`${context}.routePairs must be an array`);
    }

    for (let index = 0; index < artifacts.routePairs.length; index += 1) {
      const routeContext = `${context}.routePairs[${index}]`;
      const route = artifacts.routePairs[index];
      assertRecord(route, routeContext);
      assertString(route.from, `${routeContext}.from`);
      assertString(route.to, `${routeContext}.to`);
      assertFiniteNumber(route.minutes, `${routeContext}.minutes`);
      const routeRecord = route as Record<string, unknown>;
      if (
        routeRecord.changes !== undefined &&
        (typeof routeRecord.changes !== "number" ||
          !Number.isInteger(routeRecord.changes) ||
          routeRecord.changes < 0)
      ) {
        throw new Error(`${routeContext}.changes must be a non-negative integer when present`);
      }
      if (routeRecord.geometry !== undefined) {
        assertLatLonPolyline(
          routeRecord.geometry,
          `${routeContext}.geometry`
        );
      }
    }
  }

  if (artifacts.searchIndex !== undefined) {
    if (!Array.isArray(artifacts.searchIndex)) {
      throw new Error(`${context}.searchIndex must be an array`);
    }

    for (let index = 0; index < artifacts.searchIndex.length; index += 1) {
      const entryContext = `${context}.searchIndex[${index}]`;
      const entry = artifacts.searchIndex[index];
      assertRecord(entry, entryContext);
      const entryRecord = entry as Record<string, unknown>;
      assertFiniteNumber(entryRecord.cityIndex, `${entryContext}.cityIndex`);
      assertString(entryRecord.cityNameNormalized, `${entryContext}.cityNameNormalized`);
      assertString(entryRecord.countryNormalized, `${entryContext}.countryNormalized`);
      assertString(entryRecord.searchText, `${entryContext}.searchText`);
      if (entryRecord.aliasesNormalized !== undefined) {
        if (
          !Array.isArray(entryRecord.aliasesNormalized) ||
          entryRecord.aliasesNormalized.some((alias) => typeof alias !== "string")
        ) {
          throw new Error(`${entryContext}.aliasesNormalized must be an array of strings`);
        }
      }
    }
  }
}

function assertLocation(
  location: unknown,
  context: string
): asserts location is RawCityLocation {
  assertRecord(location, context);
  assertFiniteNumber(location.lat, `${context}.lat`);
  assertFiniteNumber(location.lon, `${context}.lon`);
}

function assertPolylinePoints(
  points: unknown,
  context: string
): asserts points is RawEdgeGeometryPoint[] {
  if (!Array.isArray(points) || points.length < 2) {
    throw new Error(`${context} must be an array with at least 2 points`);
  }

  for (let index = 0; index < points.length; index += 1) {
    const pointContext = `${context}[${index}]`;
    const point = points[index];
    assertRecord(point, pointContext);
    assertFiniteNumber(point.lat_e5, `${pointContext}.lat_e5`);
    assertFiniteNumber(point.lon_e5, `${pointContext}.lon_e5`);
  }
}

function assertLatLonPolyline(
  points: unknown,
  context: string
): asserts points is GeoPoint[] {
  if (!Array.isArray(points) || points.length < 2) {
    throw new Error(`${context} must be an array with at least 2 points`);
  }

  for (let index = 0; index < points.length; index += 1) {
    assertLocation(points[index], `${context}[${index}]`);
  }
}

function assertRecord(
  value: unknown,
  context: string
): asserts value is Record<string, unknown> {
  if (!value || Array.isArray(value) || typeof value !== "object") {
    throw new Error(`${context} must be an object`);
  }
}

function assertString(value: unknown, context: string): asserts value is string {
  if (typeof value !== "string" || value.length === 0) {
    throw new Error(`${context} must be a non-empty string`);
  }
}

function assertFiniteNumber(
  value: unknown,
  context: string
): asserts value is number {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    throw new Error(`${context} must be a finite number`);
  }
}

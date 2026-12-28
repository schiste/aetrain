// Browser-facing planner data shapes.
// These are the runtime (renderable, queryable) projections of the canonical
// pipeline artifacts; see ../data/planner-dataset-contracts.ts for the
// runtime validators that police the boundary.

// The runtime carries a single canonical dataset; the source-switch UX
// (and the POC fallback) was removed in favour of a hard error state when
// the production load fails.
type PlannerDataSourceId = "production";

export interface PlannerCity {
  /**
   * Canonical Aetrain city id (e.g. "a-coruna-es-ded13bdd"). The only key used
   * for routing, trips, URL state and the worker protocol. Stable across
   * dataset versions, unlike `name`.
   */
  id: string;
  /** Display name for the UI only. May be shared by several cities. */
  name: string;
  lat: number;
  lon: number;
  country: string;
  pop: number;
  /**
   * True when `pop` was derived by the adapter (bucketed from rail degree)
   * because the dataset has no real population for the city. UI must not
   * present a derived value as a fact; see ui/runtime/city-facts.ts.
   */
  popDerived?: boolean;
  interest: number;
  wiki?: import("../journey/interest.ts").Evidence | null;
  /** True when `interest` was derived by the adapter (no dataset score). */
  interestDerived?: boolean;
}

export interface PlannerStation {
  stationId: string;
  name: string;
  cityIndex: number;
  cityId: string;
  cityName: string;
  lat: number;
  lon: number;
  railAnchorLat?: number | null;
  railAnchorLon?: number | null;
  stationKind?: string | null;
  stationScope?: string | null;
  stationComplexId?: string | null;
  wikidataQid?: string | null;
  uicCode?: string | null;
  prominence?: number | null;
}

export interface GeoPoint {
  lat: number;
  lon: number;
}

export interface RoutePair {
  /** Canonical city id. */
  from: string;
  /** Canonical city id. */
  to: string;
  minutes: number;
  /**
   * Changes embedded in riding this edge (`change_count_estimate`). Absent
   * means unknown (treated as 0 by routing).
   */
  changes?: number;
  /** Product class (`high_speed`, `intercity`, ..., `regional`). */
  serviceClass?: string;
  /** Fastest representative journey is a sleeper / night service. */
  night?: boolean;
  /** One trip serves the pair (true), needs a change (false), unknown (null/absent). */
  direct?: boolean | null;
  geometry?: GeoPoint[];
  // True when geometry is a synthesized 2-point endpoint stub rather than a
  // real polyline. The map surface uses this to hide grey straight-line
  // edges for routes whose chunk hasn't loaded (or never will).
  isStubGeometry?: boolean;
}

export interface SearchIndexEntry {
  cityIndex: number;
  cityNameNormalized: string;
  countryNormalized: string;
  /**
   * Diacritic-folded, lowercased alternative names (exonyms, native
   * spellings). Optional so older search indexes stay valid.
   */
  aliasesNormalized?: string[];
  searchText: string;
}

export interface PlannerArtifacts {
  /** Worker-local view of a validated snapshot. Each row packs from, to, minutes and changes. */
  indexed?: { rows: Uint32Array; aliases: string[][]; pairAt(index: number): RoutePair };
  routePairs?: RoutePair[];
  searchIndex?: SearchIndexEntry[];
}

/**
 * Legacy edge list without geometry, keyed `"<fromId>|<toId>"` (see
 * ../data/route-keys.ts). Only consulted when `plannerArtifacts.routePairs`
 * is absent.
 */
export type PlannerRouteData = Record<string, number>;

export interface RuntimeArtifactMeta {
  dataset_version: string;
  schema_version: number;
  generated_at?: string;
  [key: string]: unknown;
}

export interface PlannerDataset {
  id: PlannerDataSourceId;
  label: string;
  description: string;
  cities: PlannerCity[];
  stations?: PlannerStation[];
  routeData: PlannerRouteData;
  plannerArtifacts?: PlannerArtifacts;
  meta?: RuntimeArtifactMeta;
  /**
   * Old city id -> current city id, from the optional
   * `city-id-redirects.json` artifact. Absent for datasets that predate it.
   */
  cityIdRedirects?: Record<string, string>;
}

/** Wire shape of `city-id-redirects.json`. */
export interface CityIdRedirectsArtifact {
  schema_version: number;
  dataset_version?: string;
  redirects: Record<string, string>;
}

// Raw artifact shapes (as fetched from data/build/stage1/<target>/runtime/).

export interface RawCityLocation {
  lat: number;
  lon: number;
}

interface RawCityRailTerminalAnchor {
  station_id?: string | null;
  display_name?: string | null;
  station_location?: RawCityLocation | null;
  rail_location: RawCityLocation;
  station_to_rail_distance_m?: number | null;
  edge_endpoint_use_count: number;
}

interface RawCityRailProfile {
  city_id: string;
  map_location: RawCityLocation;
  anchor_strategy: string;
  confidence: string;
  terminal_count: number;
  terminal_station_ids: string[];
  terminal_spread_m: number;
  civic_to_map_distance_m: number;
  terminals: RawCityRailTerminalAnchor[];
}

export interface RawCity {
  city_id: string;
  display_name: string;
  country_code: string;
  location: RawCityLocation;
  map_location?: RawCityLocation | null;
  rail_profile?: RawCityRailProfile | null;
  wikidata_qid?: string | null;
  population?: number | null;
  interest_score?: number | null;
  station_ids?: string[];
  /** Boot-artifact projection of `station_ids.length` (ids are not shipped at boot). */
  station_count?: number;
  aliases?: string[];
}

export interface RawEdge {
  from_city_id: string;
  to_city_id: string;
  duration_min: number;
  /** Itinerary fields; all optional so datasets written before them still load. */
  service_class?: string;
  change_count_estimate?: number | null;
  night?: boolean;
  direct?: boolean | null;
  [key: string]: unknown;
}

export interface RawEdgeOperator {
  name: string;
  /** Id into the booking-providers artifact; absent when no provider matched. */
  booking_provider?: string;
}

/** One record of the lazily loaded `edge-details.json` side artifact. */
export interface RawEdgeDetail {
  from_city_id: string;
  to_city_id: string;
  frequency_per_weekday?: number;
  /** Local `HH:MM`. */
  first_departure?: string;
  last_departure?: string;
  operators?: RawEdgeOperator[];
  /** Indices into `RawEdgeDetailArtifact.lines`. */
  lines?: number[];
}

export interface RawEdgeDetailArtifact {
  schema_version: number;
  lines: string[];
  edges: RawEdgeDetail[];
}

export interface RawBookingProvider {
  id: string;
  name: string;
  /** https URL of the operator's booking page. */
  homepage: string;
  /** True only when `url_template` is a documented prefill pattern. */
  prefill: boolean;
  /** Placeholders: {from} {to} {date} {time}; https only. */
  url_template?: string;
}

export interface RawBookingProvidersArtifact {
  schema_version: number;
  providers: RawBookingProvider[];
}

interface RawStation {
  station_id: string;
  city_index: number;
  display_name: string;
  lat_e5: number;
  lon_e5: number;
  rail_anchor_lat_e5?: number | null;
  rail_anchor_lon_e5?: number | null;
  station_kind?: string | null;
  station_scope?: string | null;
  station_complex_id?: string | null;
  wikidata_qid?: string | null;
  uic_code?: string | null;
  prominence?: number | null;
}

export interface RawStationArtifact {
  stations: RawStation[];
}

export interface RawEdgeGeometryPoint {
  lat_e5: number;
  lon_e5: number;
}

export interface RawEdgeGeometry {
  from_city_id: string;
  to_city_id: string;
  source: string;
  points: RawEdgeGeometryPoint[];
  /**
   * Level of detail the points were simplified to (0 = full detail). Set by the
   * tile streamer; absent for legacy artifacts (treated as 0). The map uses it
   * to avoid reading simplified polylines as "low confidence" straight lines.
   */
  lod?: number;
}

export interface RawEdgeGeometries {
  geometries: RawEdgeGeometry[];
}

export interface ProductionArtifactBundle {
  meta: RuntimeArtifactMeta;
  rawCities: RawCity[];
  rawEdges: RawEdge[];
  rawEdgeGeometries: RawEdgeGeometries;
  rawStations?: RawStationArtifact | null;
  rawCityIdRedirects?: CityIdRedirectsArtifact | null;
}

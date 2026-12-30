use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::File,
    io::Read,
    path::Path,
};

use aetrain_dataset::{
    AliasRecord, DatasetBundle, DatasetMeta, EdgeGeometryArtifact, EdgeGeometryRecord,
    EdgeGeometrySource, PolylinePointE5, ServicePatternArtifact, ServicePatternMode,
    ServicePatternRecord, ServicePatternStopRecord, SourceSnapshot,
};
use aetrain_domain::{
    City, CityId, GeoPoint, ServiceClass, ServiceKind, SourceRef, Station, StationId, TravelEdge,
};
use anyhow::{Context, Result, bail};
use csv::{ByteRecord, ReaderBuilder, StringRecord, Trim};
use deunicode::deunicode;
use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use crate::credentials::max_gtfs_calendar_service_days;
use crate::geo::{
    IngestDropStats, derived_point, haversine_meters, max_plausible_route_geometry_meters,
    polyline_is_degenerate, route_geometry_distance_metrics_are_plausible, try_round_i32,
    try_round_u32, validate_lat_lon,
};
use crate::stable_id::stable_hash;

use crate::{
    GeometryAuthorityLoader, IssueSeverity, ManualOverrideRegistry, NormalizationIssue,
    rail_geometry::RailGeometryNetwork,
};

pub const DEFAULT_DUPLICATE_DISTANCE_METERS: u32 = 25_000;
const NAME_MATCH_DISTANCE_METERS: f64 = 2_000.0;
const GTFS_BASIC_STEM_DISTANCE_METERS: f64 = 30_000.0;
const GTFS_BASIC_ROUTE_LIKE_PARENT_MAX_DISTANCE_METERS: f64 = 5_000.0;
const GTFS_BASIC_URBAN_PARENT_MAX_DISTANCE_METERS: f64 = 15_000.0;
const GTFS_BASIC_URBAN_NEARBY_FALLBACK_MAX_DISTANCE_METERS: f64 = 5_000.0;
const MAX_SHAPE_STOP_DISTANCE_METERS: f64 = 25_000.0;
const SHAPE_ENDPOINT_SNAP_DISTANCE_METERS: f64 = 350.0;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateCityCandidate {
    pub left_city_id: CityId,
    pub left_display_name: String,
    pub right_city_id: CityId,
    pub right_display_name: String,
    pub normalized_name: String,
    pub distance_meters: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateCityReport {
    pub generated_at: String,
    pub threshold_meters: u32,
    pub candidates: Vec<DuplicateCityCandidate>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SncfBuildSummary {
    pub station_reference_count: usize,
    pub gtfs_station_count: usize,
    pub matched_station_count: usize,
    pub unmatched_station_count: usize,
    pub city_count: usize,
    pub station_count: usize,
    pub edge_count: usize,
    pub service_pattern_count: usize,
    pub replacement_bus_pattern_count: usize,
    pub duplicate_count: usize,
    pub issue_count: usize,
    /// Station reference rows skipped (invalid coordinates).
    #[serde(default)]
    pub station_reference_drops: IngestDropStats,
    /// GTFS stop rows skipped or collapsed during ingestion.
    #[serde(default)]
    pub gtfs_stop_drops: IngestDropStats,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SncfBuildOutput {
    pub meta: DatasetMeta,
    pub cities: Vec<City>,
    pub stations: Vec<Station>,
    pub station_mappings: StationMappingReport,
    pub edges: Vec<TravelEdge>,
    pub edge_geometries: EdgeGeometryArtifact,
    pub services: ServicePatternArtifact,
    pub rejected_city_candidates: RejectedCityCandidateReport,
    pub aliases: Vec<AliasRecord>,
    pub duplicates: DuplicateCityReport,
    pub issues: Vec<NormalizationIssue>,
    pub summary: SncfBuildSummary,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BasicGtfsBuildSummary {
    pub gtfs_station_count: usize,
    pub city_count: usize,
    pub station_count: usize,
    pub edge_count: usize,
    pub service_pattern_count: usize,
    pub replacement_bus_pattern_count: usize,
    pub duplicate_count: usize,
    pub issue_count: usize,
    /// GTFS stop rows skipped or collapsed during ingestion.
    #[serde(default)]
    pub gtfs_stop_drops: IngestDropStats,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BasicGtfsBuildOutput {
    pub meta: DatasetMeta,
    pub cities: Vec<City>,
    pub stations: Vec<Station>,
    pub station_mappings: StationMappingReport,
    pub edges: Vec<TravelEdge>,
    pub edge_geometries: EdgeGeometryArtifact,
    pub services: ServicePatternArtifact,
    pub rejected_city_candidates: RejectedCityCandidateReport,
    pub aliases: Vec<AliasRecord>,
    pub duplicates: DuplicateCityReport,
    pub issues: Vec<NormalizationIssue>,
    pub summary: BasicGtfsBuildSummary,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StationMappingStrategy {
    ManualOverride,
    ReferenceUic,
    ReferenceName,
    FallbackReferenceGap,
    GtfsStemCluster,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationMappingRecord {
    pub station_key: String,
    pub station_id: StationId,
    pub city_id: CityId,
    pub city_cluster_key: String,
    pub station_display_name: String,
    pub mapping_strategy: StationMappingStrategy,
    pub confidence: u8,
    pub matched_reference_id: Option<String>,
    pub matched_reference_name: Option<String>,
    pub override_id: Option<String>,
    pub source_refs: Vec<SourceRef>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StationMappingReport {
    pub records: Vec<StationMappingRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectedCityCandidateResolution {
    DemotedToParentCity,
    UnresolvedStationOnly,
    UnresolvedReferenceGap,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RejectedCityCandidateRecord {
    pub cluster_key: String,
    pub display_name: String,
    pub country_code: String,
    pub station_count: usize,
    pub eligibility: String,
    pub resolution: RejectedCityCandidateResolution,
    pub derived_parent_key: Option<String>,
    pub parent_cluster_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RejectedCityCandidateReport {
    pub records: Vec<RejectedCityCandidateRecord>,
}

#[derive(Clone, Debug)]
struct ReferenceStation {
    raw_id: String,
    display_name: String,
    segment_drg: Option<String>,
    code_insee: Option<String>,
    location: GeoPoint,
    uic_codes: Vec<String>,
}

#[derive(Clone, Debug)]
struct GtfsStationArea {
    station_key: String,
    display_name: String,
    location: GeoPoint,
    uic_code: Option<String>,
}

#[derive(Clone, Debug)]
struct PendingStation {
    station_id: StationId,
    station_key: String,
    cluster_key: String,
    display_name: String,
    location: GeoPoint,
    uic_code: Option<String>,
    source_refs: Vec<SourceRef>,
    confidence: u8,
    mapping_strategy: StationMappingStrategy,
    matched_reference_id: Option<String>,
    matched_reference_name: Option<String>,
    override_id: Option<String>,
}

#[derive(Clone, Debug)]
struct CityCluster {
    code_insee: Option<String>,
    country_code: String,
    manual_city_id: Option<CityId>,
    station_keys: Vec<String>,
    station_ids: Vec<StationId>,
    display_names: Vec<String>,
    display_name_priorities: HashMap<String, u8>,
    preferred_display_name: Option<String>,
    preferred_display_name_priority: u8,
    aliases: BTreeSet<String>,
    lat_sum: f64,
    lon_sum: f64,
    count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum CityEligibility {
    Eligible,
    StationOnlyFeedStopLabel,
    UrbanInterchangeOrHub { parent_key: Option<String> },
    RouteLikeLocalStop { parent_key: Option<String> },
}

#[derive(Clone, Debug, Default)]
struct CityEligibilityResolution {
    remap: BTreeMap<String, String>,
    rename_display_name: BTreeMap<String, String>,
    drop_cluster_keys: BTreeSet<String>,
    report: RejectedCityCandidateReport,
}

#[derive(Clone, Debug)]
struct StopVisit {
    station_key: String,
    city_id: CityId,
    departure_seconds: u32,
    stop_sequence: u32,
    location: GeoPoint,
}

/// The last stop of a trip seen so far in `stop_times.txt`, plus a pending
/// run of hops with impossible times.
struct TripCursor {
    last: StopVisit,
    impossible_run: Option<ImpossibleRun>,
}

/// How many stops after the anchor an impossible run may span before it is
/// abandoned.
const MAX_INTERPOLATED_RUN_STOPS: usize = 4;

/// Stops reached from `anchor` with impossible stop times (Entur's SJ night
/// train: Örnsköldsvik 01:02, Nordmaling 01:03, Umeå Östra 01:04, Umeå C
/// 02:08). The train does call there, the times are wrong: when a later stop
/// makes the whole span from the anchor plausible, the span time is spread
/// over its hops by distance, like GTFS stop time interpolation.
struct ImpossibleRun {
    anchor: StopVisit,
    stops: Vec<StopVisit>,
}

impl ImpossibleRun {
    /// Interpolated minutes per hop of anchor -> stops -> `end`, when the
    /// span ending at `end` is plausible.
    fn interpolate_to(&self, end: &StopVisit, end_arrival_seconds: u32) -> Option<Vec<u32>> {
        let span_seconds = end_arrival_seconds.checked_sub(self.anchor.departure_seconds)?;
        let span_minutes = gtfs_hop_duration_min(span_seconds);
        let path = std::iter::once(&self.anchor)
            .chain(self.stops.iter())
            .chain(std::iter::once(end))
            .collect::<Vec<_>>();
        let hop_meters = path
            .windows(2)
            .map(|hop| haversine_meters(hop[0].location, hop[1].location))
            .collect::<Vec<_>>();
        let span_meters = hop_meters.iter().sum::<f64>();
        if span_meters < 1.0 || span_minutes < hop_meters.len() as u32 {
            return None;
        }
        let implied_speed_kmh = (span_meters / 1_000.0) / (span_minutes as f64 / 60.0);
        if implied_speed_kmh > 380.0 {
            return None;
        }
        Some(
            hop_meters
                .iter()
                .map(|meters| ((span_minutes as f64 * meters / span_meters).round() as u32).max(1))
                .collect(),
        )
    }
}

/// Turns accepted stop hops, observed or interpolated, into city edges:
/// leakage check, geometry, rail-replacement road hop detection and the
/// choice of the hop that represents each city pair.
struct HopRecorder<'a, 'r> {
    gtfs_source_id: &'a str,
    source_country_code: &'a str,
    city_country_by_id: &'a HashMap<CityId, String>,
    station_key_confidence: &'a HashMap<String, u8>,
    shapes_by_id: &'a HashMap<String, Vec<GeoPoint>>,
    primary_router: Option<RailGeometryRouter<'r>>,
    fallback_router: Option<RailGeometryRouter<'r>>,
    /// Set only for targets that name out-of-service sources. A target may
    /// combine it with `unroutable_hops_are_road_replacement`: a hop is then a
    /// road service only when not even closed track connects the stations.
    out_of_service_router: Option<RailGeometryRouter<'r>>,
    /// Never set for road-replacement feeds; consulted only for hops
    /// of heavy and suburban rail route types.
    light_rail_router: Option<RailGeometryRouter<'r>>,
    /// See `SourceDefinition::unroutable_hops_are_road_replacement`.
    unroutable_hops_are_road_replacement: bool,
    /// Hops recognised as rail-replacement road services (never rail edges).
    road_replacement_hops: BTreeSet<StationHop>,
    edge_map: BTreeMap<(CityId, CityId), EdgeAccumulator>,
}

impl HopRecorder<'_, '_> {
    fn record_interpolated_run(
        &mut self,
        run: &ImpossibleRun,
        end: &StopVisit,
        hop_minutes: &[u32],
        trip_descriptor: &TripDescriptor,
        issues: &mut Vec<NormalizationIssue>,
    ) {
        let path = std::iter::once(&run.anchor)
            .chain(run.stops.iter())
            .chain(std::iter::once(end))
            .collect::<Vec<_>>();
        // Consecutive stops of one city (Umeå Östra, Umeå C) make no edge:
        // the edge into the city ends at its first stop, like observed hops.
        let mut from = path[0];
        let mut minutes = 0u32;
        for (to, hop_minutes) in path[1..].iter().zip(hop_minutes) {
            minutes += hop_minutes;
            if to.city_id == from.city_id {
                from = to;
                minutes = 0;
                continue;
            }
            if direct_edge_speed_is_physically_impossible(from.location, to.location, minutes) {
                return;
            }
            self.record(from, to, minutes, true, trip_descriptor, issues);
            from = to;
            minutes = 0;
        }
        issues.push(NormalizationIssue {
            severity: IssueSeverity::Info,
            source_id: self.gtfs_source_id.to_string(),
            entity_ref: format!("{}->{}", run.anchor.city_id, end.city_id),
            message: format!(
                "interpolated impossible stop times {} -> {} from {} over {} hops",
                run.anchor.city_id,
                end.city_id,
                self.gtfs_source_id,
                hop_minutes.len()
            ),
        });
    }

    /// Records one hop. Its geometry is always built, even when the hop will
    /// not represent the edge, because a hop no railway connects is a
    /// rail-replacement road hop whatever its duration. The representing hop
    /// is chosen by `hop_should_represent_edge`.
    fn record(
        &mut self,
        from: &StopVisit,
        to: &StopVisit,
        duration_min: u32,
        interpolated: bool,
        trip_descriptor: &TripDescriptor,
        issues: &mut Vec<NormalizationIssue>,
    ) {
        let previous_country_code = self
            .city_country_by_id
            .get(&from.city_id)
            .map(String::as_str)
            .unwrap_or(self.source_country_code);
        let current_country_code = self
            .city_country_by_id
            .get(&to.city_id)
            .map(String::as_str)
            .unwrap_or(self.source_country_code);
        if is_foreign_domestic_feed_leakage(
            self.source_country_code,
            previous_country_code,
            current_country_code,
        ) {
            issues.push(NormalizationIssue {
                severity: IssueSeverity::Warning,
                source_id: self.gtfs_source_id.to_string(),
                entity_ref: format!("{}->{}", from.city_id, to.city_id),
                message: format!(
                    "rejected foreign-domestic edge {} -> {} from {}: {} -> {} while source country is {}",
                    from.city_id,
                    to.city_id,
                    self.gtfs_source_id,
                    previous_country_code,
                    current_country_code,
                    self.source_country_code
                ),
            });
            return;
        }
        let mut ctx = EdgeGeometryContext {
            shape_points: trip_descriptor
                .shape_id
                .as_deref()
                .and_then(|shape_id| self.shapes_by_id.get(shape_id)),
            primary: self.primary_router.as_mut(),
            fallback: self.fallback_router.as_mut(),
            light_rail: self.light_rail_router.as_mut().filter(|_| {
                light_rail_tagged_track_tier_allows_route_type(trip_descriptor.route_type)
            }),
            out_of_service: self.out_of_service_router.as_mut(),
        };
        let (geometry_points, geometry_source, geometry_provenance) = build_edge_geometry(
            from.location,
            to.location,
            &from.station_key,
            &to.station_key,
            duration_min,
            &mut ctx,
        );
        if self.unroutable_hops_are_road_replacement
            && geometry_source == EdgeGeometrySource::StraightLineFallback
            && [from, to]
                .into_iter()
                .all(|stop| stop_is_on_loaded_maps(self.source_country_code, stop, &ctx))
            && hop_has_no_railway_in_any_tier(
                from.location,
                to.location,
                &from.station_key,
                &to.station_key,
                &mut ctx,
            )
        {
            let hop = (from.station_key.clone(), to.station_key.clone());
            if self.road_replacement_hops.insert(hop) {
                issues.push(NormalizationIssue {
                    severity: IssueSeverity::Info,
                    source_id: self.gtfs_source_id.to_string(),
                    entity_ref: format!("{}->{}", from.city_id, to.city_id),
                    message: format!(
                        "rail-replacement road hop {} -> {} on route {}: no operating railway connects the stations; kept as a replacement bus, not a rail edge",
                        from.station_key, to.station_key, trip_descriptor.route_id
                    ),
                });
            }
            return;
        }

        let key = (from.city_id.clone(), to.city_id.clone());
        if let Some(existing) = self.edge_map.get(&key)
            && !hop_should_represent_edge(
                HopCandidate {
                    duration_min,
                    geometry_source: &geometry_source,
                    interpolated,
                },
                HopCandidate {
                    duration_min: existing.duration_min,
                    geometry_source: &existing.geometry_source,
                    interpolated: existing.interpolated,
                },
            )
        {
            return;
        }
        let confidence = self
            .station_key_confidence
            .get(&from.station_key)
            .copied()
            .unwrap_or(50)
            .min(
                self.station_key_confidence
                    .get(&to.station_key)
                    .copied()
                    .unwrap_or(50),
            );
        let mut provenance = vec![format!(
            "{}:{}",
            self.gtfs_source_id, trip_descriptor.route_id
        )];
        provenance.extend(geometry_provenance);
        self.edge_map.insert(
            key,
            EdgeAccumulator {
                duration_min,
                source_confidence: confidence,
                provenance,
                geometry_points,
                geometry_source,
                interpolated,
            },
        );
    }
}

#[derive(Clone, Debug)]
struct EdgeAccumulator {
    duration_min: u32,
    source_confidence: u8,
    provenance: Vec<String>,
    geometry_points: Vec<GeoPoint>,
    geometry_source: EdgeGeometrySource,
    /// Duration spread over a span of impossible stop times, not observed.
    interpolated: bool,
}

#[derive(Clone, Debug)]
struct OverrideBinding {
    override_id: String,
    target_city_id: CityId,
}

#[derive(Deserialize)]
struct GtfsStopRow {
    stop_id: String,
    stop_name: String,
    stop_lat: f64,
    stop_lon: f64,
    #[serde(default)]
    location_type: Option<u8>,
    #[serde(default)]
    parent_station: Option<String>,
}

#[derive(Deserialize)]
struct GtfsRouteRow {
    route_id: String,
    route_type: i16,
    #[serde(default)]
    route_short_name: Option<String>,
}

#[derive(Deserialize)]
struct GtfsTripRow {
    route_id: String,
    trip_id: String,
    #[serde(default)]
    service_id: Option<String>,
    #[serde(default)]
    trip_headsign: Option<String>,
    #[serde(default)]
    shape_id: Option<String>,
}

#[derive(Deserialize)]
struct GtfsStopTimeRow {
    trip_id: String,
    arrival_time: String,
    departure_time: String,
    stop_id: String,
    stop_sequence: u32,
}

#[derive(Deserialize)]
struct GtfsShapeRow {
    shape_id: String,
    shape_pt_lat: f64,
    shape_pt_lon: f64,
    shape_pt_sequence: u32,
}

#[derive(Clone, Debug)]
struct TripDescriptor {
    route_id: String,
    /// GTFS `route_type` of the trip's route (gates the light-rail-tagged
    /// track tier, see [`light_rail_tagged_track_tier_allows_route_type`]).
    route_type: i16,
    shape_id: Option<String>,
}

#[derive(Clone, Debug)]
struct GtfsServiceTripDescriptor {
    route_id: String,
    route_type: i16,
    service_id: Option<String>,
    trip_headsign: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct GtfsServiceCalendarSummary {
    date_count: u32,
    first_date: Option<String>,
    last_date: Option<String>,
}

#[derive(Clone, Debug)]
struct RawServiceStop {
    stop_sequence: u32,
    source_stop_id: String,
    station_key: String,
    station_id: Option<StationId>,
    city_id: Option<CityId>,
    display_name: String,
    location: GeoPoint,
    arrival_seconds: Option<u32>,
    departure_seconds: Option<u32>,
}

#[derive(Clone, Debug)]
struct ServicePatternAccumulator {
    source_id: String,
    route_id: String,
    route_type: i16,
    mode: ServicePatternMode,
    stops: Vec<RawServiceStop>,
    trip_ids: BTreeSet<String>,
    service_ids: BTreeSet<String>,
    headsigns: BTreeSet<String>,
    route_meta: Option<GtfsRouteMeta>,
    /// First-stop departure minutes of trips active on the representative
    /// weekday (see `gtfs_calendar`).
    weekday_departure_minutes: Vec<u16>,
}

/// Route-level display metadata used by service classification and operator
/// attribution (never by routing).
#[derive(Clone, Debug, Default)]
struct GtfsRouteMeta {
    agency_name: Option<String>,
    short_name: Option<String>,
    long_name: Option<String>,
}

#[derive(Deserialize)]
struct GtfsRouteMetaRow {
    route_id: String,
    #[serde(default)]
    agency_id: Option<String>,
    #[serde(default)]
    route_short_name: Option<String>,
    #[serde(default)]
    route_long_name: Option<String>,
}

#[derive(Deserialize)]
struct GtfsAgencyRow {
    #[serde(default)]
    agency_id: Option<String>,
    agency_name: String,
}

#[allow(clippy::too_many_arguments)] // Public API re-exported from aetrain-normalize.
pub fn build_sncf_dataset(
    gtfs_path: &Path,
    stations_csv_path: &Path,
    rail_geometry_path: Option<&Path>,
    gtfs_source_id: &str,
    station_reference_source_id: &str,
    rail_geometry_source_id: Option<&str>,
    dataset_version: &str,
    generated_at: &str,
    source_snapshots: Vec<SourceSnapshot>,
    overrides: &ManualOverrideRegistry,
) -> Result<SncfBuildOutput> {
    let rail_geometry_network = rail_geometry_path
        .map(RailGeometryNetwork::load_sncf_rfn_geojson)
        .transpose()?;
    build_sncf_dataset_with_rail_geometry_tiers(
        SncfBuildInputs {
            gtfs_path,
            stations_csv_path,
            gtfs_source_id,
            station_reference_source_id,
            dataset_version,
            generated_at,
            source_snapshots,
            overrides,
        },
        rail_geometry_network
            .as_ref()
            .map(|network| RailGeometryTier {
                network,
                source_id: rail_geometry_source_id,
            }),
        None,
    )
}

/// A loaded rail network and the source id recorded in geometry provenance.
#[derive(Clone, Copy)]
pub(crate) struct RailGeometryTier<'a> {
    pub(crate) network: &'a RailGeometryNetwork,
    pub(crate) source_id: Option<&'a str>,
}

/// Inputs for [`build_sncf_dataset_with_rail_geometry_tiers`].
pub(crate) struct SncfBuildInputs<'a> {
    pub(crate) gtfs_path: &'a Path,
    pub(crate) stations_csv_path: &'a Path,
    pub(crate) gtfs_source_id: &'a str,
    pub(crate) station_reference_source_id: &'a str,
    pub(crate) dataset_version: &'a str,
    pub(crate) generated_at: &'a str,
    pub(crate) source_snapshots: Vec<SourceSnapshot>,
    pub(crate) overrides: &'a ManualOverrideRegistry,
}

/// SNCF build with an explicit geometry fallback order: primary authority,
/// then GTFS shapes, then the fallback network, and only then a straight line.
pub(crate) fn build_sncf_dataset_with_rail_geometry_tiers(
    inputs: SncfBuildInputs<'_>,
    primary_rail_geometry: Option<RailGeometryTier<'_>>,
    fallback_rail_geometry: Option<RailGeometryTier<'_>>,
) -> Result<SncfBuildOutput> {
    let SncfBuildInputs {
        gtfs_path,
        stations_csv_path,
        gtfs_source_id,
        station_reference_source_id,
        dataset_version,
        generated_at,
        source_snapshots,
        overrides,
    } = inputs;
    let (station_references, station_reference_drops) = load_station_references(stations_csv_path)?;
    let (gtfs_stations, stop_to_station_key, gtfs_stop_drops) = load_gtfs_stations(gtfs_path)?;
    let all_gtfs_stations = gtfs_stations.clone();
    let trip_descriptors = load_trip_descriptors_from_gtfs(gtfs_path, gtfs_source_id)?;
    let shapes_by_id = load_gtfs_shapes_from_gtfs(gtfs_path, &trip_descriptors)?;
    let used_station_keys =
        collect_used_station_keys(gtfs_path, &trip_descriptors, &stop_to_station_key)?;
    let gtfs_stations = gtfs_stations
        .into_iter()
        .filter(|station| used_station_keys.contains(&station.station_key))
        .collect::<Vec<_>>();
    let station_locations = gtfs_stations
        .iter()
        .map(|station| (station.station_key.clone(), station.location))
        .collect::<HashMap<_, _>>();

    let mut issues = Vec::new();
    let (
        cities,
        stations,
        station_mappings,
        rejected_city_candidates,
        aliases,
        station_key_to_city,
        station_key_confidence,
        matched_station_count,
        unmatched_station_count,
    ) = normalize_stations(
        &gtfs_stations,
        &station_references,
        gtfs_source_id,
        station_reference_source_id,
        overrides,
        &mut issues,
    )?;
    let city_country_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city.country_code.clone()))
        .collect::<HashMap<_, _>>();

    let CityEdgesOutput {
        edges,
        edge_geometries,
        road_replacement_hops,
    } = build_city_edges(
        BuildCityEdgesInputs {
            gtfs_path,
            gtfs_source_id,
            source_country_code: "FR",
            trip_descriptors: &trip_descriptors,
            shapes_by_id: &shapes_by_id,
            primary_rail_geometry,
            fallback_rail_geometry,
            light_rail_rail_geometry: None,
            out_of_service_rail_geometry: None,
            stop_to_station_key: &stop_to_station_key,
            station_locations: &station_locations,
            station_key_to_city: &station_key_to_city,
            city_country_by_id: &city_country_by_id,
            station_key_confidence: &station_key_confidence,
            unroutable_hops_are_road_replacement: false,
        },
        &mut issues,
    )?;
    let services = build_gtfs_service_patterns(
        gtfs_path,
        gtfs_source_id,
        &stop_to_station_key,
        &all_gtfs_stations,
        &station_mappings,
        &station_key_to_city,
        &road_replacement_hops,
    )?;
    let duplicates =
        detect_duplicate_cities(&cities, generated_at, DEFAULT_DUPLICATE_DISTANCE_METERS);

    let meta = DatasetMeta {
        schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
        dataset_version: dataset_version.to_string(),
        generated_at: generated_at.to_string(),
        source_snapshots,
        attribution_path: "attribution.json".to_string(),
    };

    let summary = SncfBuildSummary {
        station_reference_count: station_references.len(),
        gtfs_station_count: gtfs_stations.len(),
        matched_station_count,
        unmatched_station_count,
        city_count: cities.len(),
        station_count: stations.len(),
        edge_count: edges.len(),
        service_pattern_count: services.patterns.len(),
        replacement_bus_pattern_count: services
            .patterns
            .iter()
            .filter(|pattern| pattern.replacement_bus)
            .count(),
        duplicate_count: duplicates.candidates.len(),
        issue_count: issues.len(),
        station_reference_drops,
        gtfs_stop_drops,
    };

    Ok(SncfBuildOutput {
        meta,
        cities,
        stations,
        station_mappings,
        edges,
        edge_geometries,
        services,
        rejected_city_candidates,
        aliases,
        duplicates,
        issues,
        summary,
    })
}

pub fn bundle_from_output(output: &SncfBuildOutput) -> DatasetBundle {
    DatasetBundle {
        meta: output.meta.clone(),
        cities: output.cities.clone(),
        stations: output.stations.clone(),
        edges: output.edges.clone(),
        aliases: output.aliases.clone(),
    }
}

pub fn build_gtfs_basic_dataset(
    gtfs_path: &Path,
    gtfs_source_id: &str,
    country_code: &str,
    dataset_version: &str,
    generated_at: &str,
    source_snapshots: Vec<SourceSnapshot>,
    overrides: &ManualOverrideRegistry,
) -> Result<BasicGtfsBuildOutput> {
    build_gtfs_basic_dataset_with_rail_geometry(
        GtfsBasicBuildInputs {
            gtfs_path,
            gtfs_source_id,
            country_code,
            dataset_version,
            generated_at,
            source_snapshots,
            overrides,
            unroutable_hops_are_road_replacement: false,
        },
        None,
        None,
        None,
    )
}

/// Common inputs for the GTFS-only basic dataset builders.
pub struct GtfsBasicBuildInputs<'a> {
    pub gtfs_path: &'a Path,
    pub gtfs_source_id: &'a str,
    pub country_code: &'a str,
    pub dataset_version: &'a str,
    pub generated_at: &'a str,
    pub source_snapshots: Vec<SourceSnapshot>,
    pub overrides: &'a ManualOverrideRegistry,
    /// See `SourceDefinition::unroutable_hops_are_road_replacement`.
    pub unroutable_hops_are_road_replacement: bool,
}

pub fn build_gtfs_basic_dataset_with_rail_geometry(
    inputs: GtfsBasicBuildInputs<'_>,
    rail_geometry_path: Option<&Path>,
    rail_geometry_loader: Option<GeometryAuthorityLoader>,
    rail_geometry_source_id: Option<&str>,
) -> Result<BasicGtfsBuildOutput> {
    let rail_geometry_network = rail_geometry_path
        .zip(rail_geometry_loader.as_ref())
        .map(|(path, loader)| RailGeometryNetwork::load_with_loader(path, loader))
        .transpose()?;
    build_gtfs_basic_dataset_with_loaded_rail_geometry(
        inputs,
        rail_geometry_network.as_ref(),
        rail_geometry_source_id,
    )
}

pub fn build_gtfs_basic_dataset_with_loaded_rail_geometry(
    inputs: GtfsBasicBuildInputs<'_>,
    rail_geometry_network: Option<&RailGeometryNetwork>,
    rail_geometry_source_id: Option<&str>,
) -> Result<BasicGtfsBuildOutput> {
    build_gtfs_basic_dataset_with_rail_geometry_tiers(
        inputs,
        RailGeometryTiers {
            primary: rail_geometry_network.map(|network| RailGeometryTier {
                network,
                source_id: rail_geometry_source_id,
            }),
            fallback: None,
            light_rail: None,
            out_of_service: None,
        },
    )
}

/// The rail geometry tiers of a target, in fallback order (the feed's own
/// shape is tried between the primary and the fallback tier).
pub(crate) struct RailGeometryTiers<'a> {
    pub(crate) primary: Option<RailGeometryTier<'a>>,
    pub(crate) fallback: Option<RailGeometryTier<'a>>,
    /// Primary merged with track OpenStreetMap tags `light_rail`, for heavy
    /// and suburban rail hops only: tried after the fallback tier and before
    /// the out-of-service tier.
    pub(crate) light_rail: Option<RailGeometryTier<'a>>,
    /// Primary merged with out-of-service track (closed for works or
    /// disused): the last tier before a straight line.
    pub(crate) out_of_service: Option<RailGeometryTier<'a>>,
}

/// GTFS build with an explicit geometry fallback order: primary authority,
/// then GTFS shapes, then the fallback network, then light-rail-tagged track
/// (heavy and suburban rail hops only), then out-of-service track, and only
/// then a straight line.
pub(crate) fn build_gtfs_basic_dataset_with_rail_geometry_tiers(
    inputs: GtfsBasicBuildInputs<'_>,
    tiers: RailGeometryTiers<'_>,
) -> Result<BasicGtfsBuildOutput> {
    let RailGeometryTiers {
        primary: primary_rail_geometry,
        fallback: fallback_rail_geometry,
        light_rail: light_rail_rail_geometry,
        out_of_service: out_of_service_rail_geometry,
    } = tiers;
    let GtfsBasicBuildInputs {
        gtfs_path,
        gtfs_source_id,
        country_code,
        dataset_version,
        generated_at,
        source_snapshots,
        overrides,
        unroutable_hops_are_road_replacement,
    } = inputs;
    let (gtfs_stations, stop_to_station_key, gtfs_stop_drops) = load_gtfs_stations(gtfs_path)?;
    let all_gtfs_stations = gtfs_stations.clone();
    let trip_descriptors = load_trip_descriptors_from_gtfs(gtfs_path, gtfs_source_id)?;
    let shapes_by_id = load_gtfs_shapes_from_gtfs(gtfs_path, &trip_descriptors)?;
    let used_station_keys =
        collect_used_station_keys(gtfs_path, &trip_descriptors, &stop_to_station_key)?;
    let gtfs_stations = gtfs_stations
        .into_iter()
        .filter(|station| used_station_keys.contains(&station.station_key))
        .collect::<Vec<_>>();
    let station_locations = gtfs_stations
        .iter()
        .map(|station| (station.station_key.clone(), station.location))
        .collect::<HashMap<_, _>>();

    let mut issues = Vec::new();
    let (
        cities,
        mut stations,
        station_mappings,
        rejected_city_candidates,
        aliases,
        station_key_to_city,
        station_key_confidence,
    ) = normalize_gtfs_only_stations(
        &gtfs_stations,
        gtfs_source_id,
        country_code,
        overrides,
        &mut issues,
    )?;
    let city_country_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city.country_code.clone()))
        .collect::<HashMap<_, _>>();
    let CityEdgesOutput {
        edges,
        edge_geometries,
        road_replacement_hops,
    } = build_city_edges(
        BuildCityEdgesInputs {
            gtfs_path,
            gtfs_source_id,
            source_country_code: country_code,
            trip_descriptors: &trip_descriptors,
            shapes_by_id: &shapes_by_id,
            primary_rail_geometry,
            fallback_rail_geometry,
            light_rail_rail_geometry,
            out_of_service_rail_geometry,
            stop_to_station_key: &stop_to_station_key,
            station_locations: &station_locations,
            station_key_to_city: &station_key_to_city,
            city_country_by_id: &city_country_by_id,
            station_key_confidence: &station_key_confidence,
            unroutable_hops_are_road_replacement,
        },
        &mut issues,
    )?;
    let services = build_gtfs_service_patterns(
        gtfs_path,
        gtfs_source_id,
        &stop_to_station_key,
        &all_gtfs_stations,
        &station_mappings,
        &station_key_to_city,
        &road_replacement_hops,
    )?;
    assign_station_operators(&mut stations, &services.patterns);
    let duplicates =
        detect_duplicate_cities(&cities, generated_at, DEFAULT_DUPLICATE_DISTANCE_METERS);

    let meta = DatasetMeta {
        schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
        dataset_version: dataset_version.to_string(),
        generated_at: generated_at.to_string(),
        source_snapshots,
        attribution_path: "attribution.json".to_string(),
    };

    let summary = BasicGtfsBuildSummary {
        gtfs_station_count: gtfs_stations.len(),
        city_count: cities.len(),
        station_count: stations.len(),
        edge_count: edges.len(),
        service_pattern_count: services.patterns.len(),
        replacement_bus_pattern_count: services
            .patterns
            .iter()
            .filter(|pattern| pattern.replacement_bus)
            .count(),
        duplicate_count: duplicates.candidates.len(),
        issue_count: issues.len(),
        gtfs_stop_drops,
    };

    Ok(BasicGtfsBuildOutput {
        meta,
        cities,
        stations,
        station_mappings,
        edges,
        edge_geometries,
        services,
        rejected_city_candidates,
        aliases,
        duplicates,
        issues,
        summary,
    })
}

pub fn bundle_from_basic_output(output: &BasicGtfsBuildOutput) -> DatasetBundle {
    DatasetBundle {
        meta: output.meta.clone(),
        cities: output.cities.clone(),
        stations: output.stations.clone(),
        edges: output.edges.clone(),
        aliases: output.aliases.clone(),
    }
}

fn load_station_references(path: &Path) -> Result<(Vec<ReferenceStation>, IngestDropStats)> {
    let mut reader = ReaderBuilder::new()
        .flexible(true)
        .trim(Trim::All)
        .from_path(path)
        .with_context(|| format!("failed to open {}", path.display()))?;
    let headers = reader
        .headers()
        .context("failed to read station reference headers")?
        .iter()
        .map(normalize_header)
        .collect::<Vec<_>>();

    let required_index_of = |name: &str| {
        headers
            .iter()
            .position(|header| header == name)
            .with_context(|| format!("missing {name} column in {}", path.display()))
    };
    let optional_index_of = |name: &str| headers.iter().position(|header| header == name);

    let name_idx = required_index_of("nom")?;
    let segment_drg_idx = optional_index_of("segment_drg");
    let position_idx = required_index_of("position_geographique")?;
    let code_insee_idx = required_index_of("codeinsee")?;
    let codes_uic_idx = required_index_of("codes_uic")?;
    let id_idx = required_index_of("id")?;

    let mut rows = Vec::new();
    let mut drops = IngestDropStats::default();
    for record in reader.records() {
        let record = record.context("failed to read station reference record")?;
        let display_name = record.get(name_idx).unwrap_or("").trim();
        let position = record.get(position_idx).unwrap_or("").trim();
        if display_name.is_empty() || position.is_empty() {
            continue;
        }

        let Ok(location) = parse_lat_lon_pair(position) else {
            drops.invalid_coordinate_count += 1;
            continue;
        };
        rows.push(ReferenceStation {
            raw_id: record.get(id_idx).unwrap_or("").trim().to_string(),
            display_name: display_name.to_string(),
            segment_drg: segment_drg_idx.and_then(|idx| non_empty(record.get(idx))),
            code_insee: non_empty(record.get(code_insee_idx)),
            location,
            uic_codes: extract_digit_sequences(record.get(codes_uic_idx).unwrap_or("")),
        });
    }

    Ok((rows, drops))
}

type LoadedGtfsStations = (
    Vec<GtfsStationArea>,
    HashMap<String, String>,
    IngestDropStats,
);

fn load_gtfs_stations(path: &Path) -> Result<LoadedGtfsStations> {
    let file = File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    let mut archive = ZipArchive::new(file).context("failed to open GTFS archive")?;
    let stops_entry = resolve_gtfs_archive_member_name(&mut archive, "stops.txt")
        .context("missing stops.txt in GTFS archive")?;
    let stops = archive
        .by_name(&stops_entry)
        .context("missing stops.txt in GTFS archive")?;
    let mut reader = ReaderBuilder::new().trim(Trim::All).from_reader(stops);
    let rows = reader
        .deserialize::<GtfsStopRow>()
        .map(|row| row.context("failed to parse GTFS stop"))
        .collect::<Result<Vec<_>>>()?;
    Ok(collect_gtfs_station_areas(rows))
}

/// A platform farther than this from its parent station is a feed error.
const MAX_PLATFORM_TO_STATION_METERS: f64 = 10_000.0;
/// How close another station must be to take over a misattached platform.
const PLATFORM_REATTACH_RADIUS_METERS: f64 = 300.0;

/// Corrects two feed errors that would put a train stop many kilometres from
/// its track, both present in GTFS Sweden 3:
/// - the station row is misplaced (Notviken, 54 km off): when at least two
///   platforms, and most of them, agree on another place, the station moves
///   to the first of them;
/// - a platform hangs under the wrong station (a Horndal platform under
///   Enafors, 396 km away): it moves to the station right next to it.
///
/// Anything else is ambiguous (which of the two rows is wrong?) and is kept.
fn correct_misplaced_platforms(rows: &mut [GtfsStopRow]) {
    let location = |row: &GtfsStopRow| validate_lat_lon(row.stop_lat, row.stop_lon).ok();
    let stations = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.location_type == Some(1))
        .filter_map(|(index, row)| Some((row.stop_id.trim(), (index, location(row)?))))
        .collect::<HashMap<_, _>>();
    // Station row -> (platform count, far platforms).
    let mut platforms = BTreeMap::<usize, (usize, Vec<(usize, GeoPoint)>)>::new();
    for (index, row) in rows.iter().enumerate() {
        if row.location_type.unwrap_or(0) != 0 {
            continue;
        }
        let Some((station, station_location)) = row
            .parent_station
            .as_deref()
            .and_then(|parent| stations.get(parent.trim()))
        else {
            continue;
        };
        let Some(platform_location) = location(row) else {
            continue;
        };
        let (count, far) = platforms.entry(*station).or_default();
        *count += 1;
        if haversine_meters(*station_location, platform_location) > MAX_PLATFORM_TO_STATION_METERS {
            far.push((index, platform_location));
        }
    }

    let mut moved_stations = Vec::<(usize, GeoPoint)>::new();
    let mut reattached = Vec::<(usize, String)>::new();
    for (station, (count, far)) in platforms {
        let Some((_, first)) = far.first().copied() else {
            continue;
        };
        let agree = far.iter().all(|(_, platform)| {
            haversine_meters(first, *platform) <= MAX_PLATFORM_TO_STATION_METERS
        });
        if agree && far.len() >= 2 && far.len() * 2 > count {
            moved_stations.push((station, first));
            continue;
        }
        for (platform, platform_location) in far {
            let nearest = stations
                .iter()
                .map(|(id, (_, station_location))| {
                    (haversine_meters(platform_location, *station_location), *id)
                })
                .filter(|(distance, _)| *distance <= PLATFORM_REATTACH_RADIUS_METERS)
                .min_by(|left, right| left.0.total_cmp(&right.0).then(left.1.cmp(right.1)));
            if let Some((_, id)) = nearest {
                reattached.push((platform, id.to_string()));
            }
        }
    }
    for (station, location) in moved_stations {
        rows[station].stop_lat = location.lat();
        rows[station].stop_lon = location.lon();
    }
    for (platform, station_id) in reattached {
        rows[platform].parent_station = Some(station_id);
    }
}

/// Folds GTFS `stops.txt` rows into one station area per station key (the
/// parent station, or the stop itself when it has none).
///
/// The parent row (`location_type = 1`) is the station's own record: its name
/// and coordinate win over whichever child row happened to come first in the
/// file. Feeds list children before parents, and a child can be a bus bay of
/// the rail stop area ("[Woerden] OV halte Stationsplein Zuid" under the
/// `Woerden` stop area) or a platform 100 m down the line, so "first row wins"
/// gave stations a bus-stop name and a platform-end coordinate. Entrances,
/// generic nodes and boarding areas (`location_type` 2-4, ÖBB's "Zugang") never
/// name or place a station. The station area keeps the UIC code of its first
/// row, so station ids do not move.
fn collect_gtfs_station_areas(mut rows: Vec<GtfsStopRow>) -> LoadedGtfsStations {
    correct_misplaced_platforms(&mut rows);
    let mut stop_to_station_key = HashMap::new();
    let mut areas = BTreeMap::<String, (GtfsStationArea, bool)>::new();
    let mut unplaced_parent_names = HashMap::<String, String>::new();
    let mut drops = IngestDropStats::default();

    for row in rows {
        let location_type = row.location_type.unwrap_or(0);
        let stop_id = row.stop_id.trim().to_string();
        let station_key = if location_type == 1 {
            stop_id.clone()
        } else {
            row.parent_station
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or(stop_id.as_str())
                .to_string()
        };
        stop_to_station_key.insert(stop_id.clone(), station_key.clone());
        if location_type >= 2 {
            continue;
        }
        let is_parent = location_type == 1;

        let display_name = row.stop_name.trim().to_string();
        let usable_name = !is_placeholder_station_name(&display_name);
        let location = validate_lat_lon(row.stop_lat, row.stop_lon).ok();

        if is_parent
            && let Some((area, from_parent)) = areas.get_mut(&station_key)
            && !*from_parent
        {
            // The parent arrives after a child: it names and places the area.
            if usable_name {
                area.display_name = display_name;
            }
            if let Some(location) = location {
                area.location = location;
            }
            *from_parent = true;
            drops.record_duplicate_station_key(&station_key);
            continue;
        }

        if !usable_name {
            drops.placeholder_station_name_count += 1;
            continue;
        }
        let Some(location) = location else {
            drops.invalid_coordinate_count += 1;
            if is_parent {
                // A parent without a usable coordinate still names the area
                // its children will place.
                unplaced_parent_names.insert(station_key, display_name);
            }
            continue;
        };
        let (display_name, named_by_parent) = match unplaced_parent_names.remove(&station_key) {
            Some(parent_name) if !is_parent => (parent_name, true),
            _ => (display_name, is_parent),
        };

        let candidate = GtfsStationArea {
            station_key: station_key.clone(),
            display_name,
            location,
            uic_code: extract_digit_sequences(&stop_id).into_iter().next(),
        };

        match areas.entry(station_key) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert((candidate, named_by_parent));
            }
            std::collections::btree_map::Entry::Occupied(slot) => {
                // Otherwise the first occurrence wins; record the key so the
                // collapse is visible.
                drops.record_duplicate_station_key(slot.key());
            }
        }
    }

    (
        areas.into_values().map(|(area, _)| area).collect(),
        stop_to_station_key,
        drops,
    )
}

type NormalizeStationsResult = (
    Vec<City>,
    Vec<Station>,
    StationMappingReport,
    RejectedCityCandidateReport,
    Vec<AliasRecord>,
    HashMap<String, CityId>,
    HashMap<String, u8>,
    usize,
    usize,
);

fn normalize_stations(
    gtfs_stations: &[GtfsStationArea],
    references: &[ReferenceStation],
    gtfs_source_id: &str,
    station_reference_source_id: &str,
    overrides: &ManualOverrideRegistry,
    issues: &mut Vec<NormalizationIssue>,
) -> Result<NormalizeStationsResult> {
    let override_lookup = build_override_lookup(overrides)?;
    let mut applied_override_ids = HashSet::<String>::new();
    let mut reference_by_uic = HashMap::<String, Vec<&ReferenceStation>>::new();
    let mut reference_by_name = HashMap::<String, Vec<&ReferenceStation>>::new();
    for reference in references {
        for uic in &reference.uic_codes {
            reference_by_uic
                .entry(uic.clone())
                .or_default()
                .push(reference);
        }
        reference_by_name
            .entry(normalize_name(&reference.display_name))
            .or_default()
            .push(reference);
    }

    let mut pending_stations = Vec::new();
    let mut station_key_confidence = HashMap::new();
    let mut clusters = BTreeMap::<String, CityCluster>::new();
    let mut matched_station_count = 0usize;

    for station in gtfs_stations {
        let normalized_name = normalize_name(&station.display_name);
        let reference_match_mode = if station
            .uic_code
            .as_ref()
            .and_then(|uic| reference_by_uic.get(uic))
            .is_some()
        {
            Some(StationMappingStrategy::ReferenceUic)
        } else {
            None
        };
        let direct_match = station
            .uic_code
            .as_ref()
            .and_then(|uic| reference_by_uic.get(uic))
            .and_then(|matches| choose_nearest_reference(matches, station.location));

        let name_match = if direct_match.is_none() {
            reference_by_name
                .get(&normalized_name)
                .and_then(|matches| choose_name_match(matches, station.location))
        } else {
            None
        };

        let matched_reference = direct_match.or(name_match);
        let mut source_refs = vec![SourceRef {
            source_id: gtfs_source_id.to_string(),
            raw_id: station.station_key.clone(),
        }];
        let code_insee = matched_reference.and_then(|reference| {
            reference
                .code_insee
                .as_deref()
                .map(normalize_french_code_insee)
        });
        if let Some(reference) = matched_reference {
            source_refs.push(SourceRef {
                source_id: station_reference_source_id.to_string(),
                raw_id: reference.raw_id.clone(),
            });
        }

        let override_binding =
            resolve_station_override(&source_refs, &override_lookup, &station.station_key)?;
        let override_id = override_binding
            .as_ref()
            .map(|binding| binding.override_id.clone());
        if let Some(binding) = &override_binding {
            applied_override_ids.insert(binding.override_id.clone());
        }

        let (cluster_key, country_code, confidence, manual_city_id, mapping_strategy) =
            if let Some(binding) = override_binding {
                (
                    format!("override-city-{}", binding.target_city_id),
                    "FR".to_string(),
                    100,
                    Some(binding.target_city_id),
                    StationMappingStrategy::ManualOverride,
                )
            } else if let Some(reference) = matched_reference {
                matched_station_count += 1;
                let normalized_code_insee = reference
                    .code_insee
                    .as_deref()
                    .map(normalize_french_code_insee);
                (
                    format!(
                        "fr-insee-{}",
                        normalized_code_insee.as_deref().unwrap_or("unknown")
                    ),
                    "FR".to_string(),
                    if direct_match.is_some() { 100 } else { 80 },
                    None,
                    reference_match_mode.unwrap_or(StationMappingStrategy::ReferenceName),
                )
            } else {
                issues.push(NormalizationIssue {
                    severity: IssueSeverity::Warning,
                    source_id: station_reference_source_id.to_string(),
                    entity_ref: station.station_key.clone(),
                    message: format!(
                        "no station-reference match for GTFS stop area {}",
                        station.display_name
                    ),
                });
                (
                    fallback_cluster_key(station),
                    "ZZ".to_string(),
                    50,
                    None,
                    StationMappingStrategy::FallbackReferenceGap,
                )
            };

        let station_id = StationId::new(stable_station_id(gtfs_source_id, station))
            .context("failed to build stable station id")?;

        station_key_confidence.insert(station.station_key.clone(), confidence);
        pending_stations.push(PendingStation {
            station_id: station_id.clone(),
            station_key: station.station_key.clone(),
            cluster_key: cluster_key.clone(),
            display_name: station.display_name.clone(),
            location: station.location,
            uic_code: station.uic_code.clone(),
            source_refs,
            confidence,
            mapping_strategy,
            matched_reference_id: matched_reference.map(|reference| reference.raw_id.clone()),
            matched_reference_name: matched_reference
                .map(|reference| reference.display_name.clone()),
            override_id,
        });

        let cluster = clusters.entry(cluster_key).or_insert_with(|| CityCluster {
            code_insee: code_insee.clone(),
            country_code,
            manual_city_id: manual_city_id.clone(),
            station_keys: Vec::new(),
            station_ids: Vec::new(),
            display_names: Vec::new(),
            display_name_priorities: HashMap::new(),
            preferred_display_name: None,
            preferred_display_name_priority: 0,
            aliases: BTreeSet::new(),
            lat_sum: 0.0,
            lon_sum: 0.0,
            count: 0,
        });
        if cluster.code_insee.is_none() {
            cluster.code_insee = code_insee;
        }
        if cluster.manual_city_id.is_none() {
            cluster.manual_city_id = manual_city_id;
        }
        cluster.station_keys.push(station.station_key.clone());
        cluster.station_ids.push(station_id);
        cluster.display_names.push(station.display_name.clone());
        let segment_priority = matched_reference
            .and_then(|reference| reference.segment_drg.as_deref())
            .map(station_reference_segment_priority)
            .unwrap_or(0);
        record_display_name_priority(
            &mut cluster.display_name_priorities,
            &station.display_name,
            segment_priority,
        );
        if let Some(reference) = matched_reference {
            record_preferred_display_name(cluster, &reference.display_name, segment_priority);
        }
        cluster.aliases.insert(station.display_name.clone());
        cluster.lat_sum += station.location.lat();
        cluster.lon_sum += station.location.lon();
        cluster.count += 1;
    }

    let eligibility_resolution = apply_cluster_eligibility_resolution(
        &mut clusters,
        &mut pending_stations,
        gtfs_source_id,
        issues,
    )?;

    let ClusterCities {
        cities,
        aliases,
        city_id_by_cluster,
        station_key_to_city,
    } = build_cities_from_clusters(&clusters, |cluster_key, slug, cluster| {
        stable_city_id(cluster_key, slug, cluster.code_insee.as_deref())
    })?;

    let (stations, station_mappings) =
        build_stations_from_pending(pending_stations, &city_id_by_cluster, &["SNCF".to_string()])?;

    for override_entry in &overrides.city_overrides {
        if !applied_override_ids.contains(&override_entry.id) {
            issues.push(NormalizationIssue {
                severity: IssueSeverity::Warning,
                source_id: "manual-overrides".to_string(),
                entity_ref: override_entry.id.clone(),
                message: format!(
                    "manual override {} did not match any SNCF station source refs",
                    override_entry.id
                ),
            });
        }
    }

    let unmatched_station_count = gtfs_stations.len().saturating_sub(matched_station_count);
    Ok((
        cities,
        stations,
        station_mappings,
        eligibility_resolution.report,
        aliases,
        station_key_to_city,
        station_key_confidence,
        matched_station_count,
        unmatched_station_count,
    ))
}

type NormalizeGtfsOnlyStationsResult = (
    Vec<City>,
    Vec<Station>,
    StationMappingReport,
    RejectedCityCandidateReport,
    Vec<AliasRecord>,
    HashMap<String, CityId>,
    HashMap<String, u8>,
);

fn normalize_gtfs_only_stations(
    gtfs_stations: &[GtfsStationArea],
    gtfs_source_id: &str,
    country_code: &str,
    overrides: &ManualOverrideRegistry,
    issues: &mut Vec<NormalizationIssue>,
) -> Result<NormalizeGtfsOnlyStationsResult> {
    let override_lookup = build_override_lookup(overrides)?;
    let mut applied_override_ids = HashSet::<String>::new();
    let stem_by_station_key = derive_gtfs_basic_city_stems(gtfs_stations);
    let cluster_keys =
        assign_gtfs_basic_cluster_keys(gtfs_stations, &stem_by_station_key, country_code);

    let mut pending_stations = Vec::new();
    let mut station_key_confidence = HashMap::new();
    let mut clusters = BTreeMap::<String, CityCluster>::new();

    for station in gtfs_stations {
        let source_refs = vec![SourceRef {
            source_id: gtfs_source_id.to_string(),
            raw_id: station.station_key.clone(),
        }];
        let override_binding =
            resolve_station_override(&source_refs, &override_lookup, &station.station_key)?;
        let override_id = override_binding
            .as_ref()
            .map(|binding| binding.override_id.clone());
        if let Some(binding) = &override_binding {
            applied_override_ids.insert(binding.override_id.clone());
        }

        let (cluster_key, confidence, manual_city_id) = if let Some(binding) = override_binding {
            (
                format!("override-city-{}", binding.target_city_id),
                100,
                Some(binding.target_city_id),
            )
        } else {
            let cluster_key = cluster_keys
                .get(&station.station_key)
                .cloned()
                .unwrap_or_else(|| fallback_cluster_key(station));
            (cluster_key, 60, None)
        };

        let station_id = StationId::new(stable_station_id(gtfs_source_id, station))
            .context("failed to build stable station id")?;
        station_key_confidence.insert(station.station_key.clone(), confidence);
        pending_stations.push(PendingStation {
            station_id: station_id.clone(),
            station_key: station.station_key.clone(),
            cluster_key: cluster_key.clone(),
            display_name: station.display_name.clone(),
            location: station.location,
            uic_code: station.uic_code.clone(),
            source_refs,
            confidence,
            mapping_strategy: if manual_city_id.is_some() {
                StationMappingStrategy::ManualOverride
            } else {
                StationMappingStrategy::GtfsStemCluster
            },
            matched_reference_id: None,
            matched_reference_name: None,
            override_id,
        });

        let cluster = clusters.entry(cluster_key).or_insert_with(|| CityCluster {
            code_insee: None,
            country_code: country_code.to_string(),
            manual_city_id: manual_city_id.clone(),
            station_keys: Vec::new(),
            station_ids: Vec::new(),
            display_names: Vec::new(),
            display_name_priorities: HashMap::new(),
            preferred_display_name: None,
            preferred_display_name_priority: 0,
            aliases: BTreeSet::new(),
            lat_sum: 0.0,
            lon_sum: 0.0,
            count: 0,
        });
        if cluster.manual_city_id.is_none() {
            cluster.manual_city_id = manual_city_id;
        }
        cluster.station_keys.push(station.station_key.clone());
        cluster.station_ids.push(station_id);
        let city_basis_name = gtfs_city_basis_name(&station.display_name);
        record_display_name_priority(&mut cluster.display_name_priorities, &city_basis_name, 0);
        cluster.display_names.push(city_basis_name);
        cluster.aliases.insert(station.display_name.clone());
        cluster.lat_sum += station.location.lat();
        cluster.lon_sum += station.location.lon();
        cluster.count += 1;
    }

    let eligibility_resolution = apply_cluster_eligibility_resolution(
        &mut clusters,
        &mut pending_stations,
        gtfs_source_id,
        issues,
    )?;

    let ClusterCities {
        cities,
        aliases,
        city_id_by_cluster,
        station_key_to_city,
    } = build_cities_from_clusters(&clusters, |cluster_key, slug, cluster| {
        stable_city_id_with_country(
            cluster_key,
            slug,
            &cluster.country_code,
            cluster.code_insee.as_deref(),
        )
    })?;

    // Operators come from the agencies of the trips serving each station,
    // assigned once service patterns exist (see `assign_station_operators`).
    let (stations, station_mappings) =
        build_stations_from_pending(pending_stations, &city_id_by_cluster, &[])?;

    for override_entry in &overrides.city_overrides {
        if !applied_override_ids.contains(&override_entry.id) {
            issues.push(NormalizationIssue {
                severity: IssueSeverity::Warning,
                source_id: "manual-overrides".to_string(),
                entity_ref: override_entry.id.clone(),
                message: format!(
                    "manual override {} did not match any GTFS-basic station source refs",
                    override_entry.id
                ),
            });
        }
    }

    Ok((
        cities,
        stations,
        station_mappings,
        eligibility_resolution.report,
        aliases,
        station_key_to_city,
        station_key_confidence,
    ))
}

struct BuildCityEdgesInputs<'a> {
    gtfs_path: &'a Path,
    gtfs_source_id: &'a str,
    source_country_code: &'a str,
    trip_descriptors: &'a HashMap<String, TripDescriptor>,
    shapes_by_id: &'a HashMap<String, Vec<GeoPoint>>,
    primary_rail_geometry: Option<RailGeometryTier<'a>>,
    fallback_rail_geometry: Option<RailGeometryTier<'a>>,
    /// Like the out-of-service tier, never consulted for road-replacement
    /// feeds.
    light_rail_rail_geometry: Option<RailGeometryTier<'a>>,
    /// Never consulted for feeds whose unroutable hops are road
    /// replacements: for them, no operating railway means no train.
    out_of_service_rail_geometry: Option<RailGeometryTier<'a>>,
    stop_to_station_key: &'a HashMap<String, String>,
    station_locations: &'a HashMap<String, GeoPoint>,
    station_key_to_city: &'a HashMap<String, CityId>,
    city_country_by_id: &'a HashMap<CityId, String>,
    station_key_confidence: &'a HashMap<String, u8>,
    /// See `SourceDefinition::unroutable_hops_are_road_replacement`.
    unroutable_hops_are_road_replacement: bool,
}

/// Station-key pair `(from, to)` of a hop.
type StationHop = (String, String);

struct CityEdgesOutput {
    edges: Vec<TravelEdge>,
    edge_geometries: EdgeGeometryArtifact,
    /// Hops recognised as rail-replacement road services (never rail edges).
    road_replacement_hops: BTreeSet<StationHop>,
}

fn build_city_edges(
    inputs: BuildCityEdgesInputs<'_>,
    issues: &mut Vec<NormalizationIssue>,
) -> Result<CityEdgesOutput> {
    let BuildCityEdgesInputs {
        gtfs_path,
        gtfs_source_id,
        source_country_code,
        trip_descriptors,
        shapes_by_id,
        primary_rail_geometry,
        fallback_rail_geometry,
        light_rail_rail_geometry,
        out_of_service_rail_geometry,
        stop_to_station_key,
        station_locations,
        station_key_to_city,
        city_country_by_id,
        station_key_confidence,
        unroutable_hops_are_road_replacement,
    } = inputs;
    let file =
        File::open(gtfs_path).with_context(|| format!("failed to open {}", gtfs_path.display()))?;
    let mut archive = ZipArchive::new(file).context("failed to open GTFS archive")?;

    let stop_times_entry = resolve_gtfs_archive_member_name(&mut archive, "stop_times.txt")
        .context("missing stop_times.txt in GTFS archive")?;
    let stop_times = archive
        .by_name(&stop_times_entry)
        .context("missing stop_times.txt in GTFS archive")?;
    let mut reader = ReaderBuilder::new().trim(Trim::All).from_reader(stop_times);
    let mut cursor_by_trip = HashMap::<String, TripCursor>::new();
    let mut recorder = HopRecorder {
        gtfs_source_id,
        source_country_code,
        city_country_by_id,
        station_key_confidence,
        shapes_by_id,
        primary_router: primary_rail_geometry
            .map(|tier| RailGeometryRouter::new(tier, station_locations)),
        fallback_router: fallback_rail_geometry
            .map(|tier| RailGeometryRouter::new(tier, station_locations)),
        light_rail_router: light_rail_rail_geometry
            .filter(|_| !unroutable_hops_are_road_replacement)
            .map(|tier| RailGeometryRouter::new(tier, station_locations)),
        out_of_service_router: out_of_service_rail_geometry
            .map(|tier| RailGeometryRouter::new(tier, station_locations)),
        unroutable_hops_are_road_replacement,
        road_replacement_hops: BTreeSet::new(),
        edge_map: BTreeMap::new(),
    };
    let mut missing_stop_mappings = 0usize;

    for row in reader.deserialize::<GtfsStopTimeRow>() {
        let row = row.context("failed to parse GTFS stop time")?;
        let Some(trip_descriptor) = trip_descriptors.get(&row.trip_id) else {
            continue;
        };
        let Some(station_key) = stop_to_station_key.get(&row.stop_id) else {
            missing_stop_mappings += 1;
            continue;
        };
        let Some(location) = station_locations.get(station_key).copied() else {
            missing_stop_mappings += 1;
            continue;
        };
        let Some(city_id) = station_key_to_city.get(station_key) else {
            missing_stop_mappings += 1;
            continue;
        };

        let arrival_seconds = match parse_gtfs_time(&row.arrival_time) {
            Some(value) => value,
            None => continue,
        };
        let departure_seconds = match parse_gtfs_time(&row.departure_time) {
            Some(value) => value,
            None => continue,
        };

        let current = StopVisit {
            station_key: station_key.clone(),
            city_id: city_id.clone(),
            departure_seconds,
            stop_sequence: row.stop_sequence,
            location,
        };
        let Some(cursor) = cursor_by_trip.get_mut(&row.trip_id) else {
            cursor_by_trip.insert(
                row.trip_id.clone(),
                TripCursor {
                    last: current,
                    impossible_run: None,
                },
            );
            continue;
        };
        let previous = std::mem::replace(&mut cursor.last, current.clone());
        if row.stop_sequence <= previous.stop_sequence
            || arrival_seconds < previous.departure_seconds
        {
            cursor.impossible_run = None;
            continue;
        }

        if let Some(run) = cursor.impossible_run.as_mut() {
            if let Some(hops) = run.interpolate_to(&current, arrival_seconds) {
                let run = cursor.impossible_run.take().expect("pending run");
                recorder.record_interpolated_run(&run, &current, &hops, trip_descriptor, issues);
                continue;
            }
            if run.stops.len() < MAX_INTERPOLATED_RUN_STOPS {
                run.stops.push(current);
                continue;
            }
            // No plausible span within a few stops (a stop placed far away,
            // a broken trip): give up on the run, the hops stay rejected.
            cursor.impossible_run = None;
        }

        if previous.city_id == *city_id {
            continue;
        }
        // Timetables are published to the minute, so two close stops can
        // share the same time (SBB, DELFI). Such a hop is under a minute,
        // not missing: count it as one minute instead of dropping the
        // edge (the speed check below still rejects a far "0 min" hop).
        let duration_min = gtfs_hop_duration_min(arrival_seconds - previous.departure_seconds);
        if direct_edge_speed_is_physically_impossible(previous.location, location, duration_min) {
            issues.push(NormalizationIssue {
                severity: IssueSeverity::Warning,
                source_id: gtfs_source_id.to_string(),
                entity_ref: format!("{}->{}", previous.city_id, city_id),
                message: format!(
                    "rejected impossible direct edge {} -> {} from {}: {}km in {}min",
                    previous.city_id,
                    city_id,
                    gtfs_source_id,
                    (haversine_meters(previous.location, location) / 1_000.0).round(),
                    duration_min
                ),
            });
            // The stop times may be wrong rather than the stop: if a later
            // stop of the trip makes the whole span plausible, the hops of
            // the span get distance-interpolated times (see `ImpossibleRun`).
            cursor.impossible_run = Some(ImpossibleRun {
                anchor: previous,
                stops: vec![current],
            });
            continue;
        }
        recorder.record(
            &previous,
            &current,
            duration_min,
            false,
            trip_descriptor,
            issues,
        );
    }
    let HopRecorder {
        edge_map,
        road_replacement_hops,
        ..
    } = recorder;

    if missing_stop_mappings > 0 {
        issues.push(NormalizationIssue {
            severity: IssueSeverity::Warning,
            source_id: gtfs_source_id.to_string(),
            entity_ref: "stop_times.txt".to_string(),
            message: format!(
                "{missing_stop_mappings} stop_time rows could not be mapped to normalized cities"
            ),
        });
    }

    let mut edges = Vec::<TravelEdge>::new();
    let mut geometries = Vec::<EdgeGeometryRecord>::new();
    for ((from_city_id, to_city_id), edge) in edge_map {
        edges.push(TravelEdge {
            from_city_id: from_city_id.clone(),
            to_city_id: to_city_id.clone(),
            duration_min: edge.duration_min,
            service_kind: ServiceKind::Rail,
            service_class: ServiceClass::Regional,
            change_count_estimate: Some(0),
            itinerary: Default::default(),
            source_confidence: edge.source_confidence,
            provenance: edge.provenance.clone(),
        });
        geometries.push(EdgeGeometryRecord {
            from_city_id,
            to_city_id,
            points: edge
                .geometry_points
                .into_iter()
                .map(scale_geo_point_e5)
                .collect::<Result<Vec<_>>>()?,
            source: edge.geometry_source,
            provenance: edge.provenance,
        });
    }

    Ok(CityEdgesOutput {
        edges,
        edge_geometries: EdgeGeometryArtifact { geometries },
        road_replacement_hops,
    })
}

/// Whether the loaded maps can tell if a railway serves this stop: always in
/// the feed's own country, abroad only next to a loaded track. The maps of a
/// target stop somewhere beyond its borders, so a night train to Berlin has no
/// path on the Swedish target without being a bus.
fn stop_is_on_loaded_maps(
    source_country_code: &str,
    stop: &StopVisit,
    ctx: &EdgeGeometryContext<'_, '_>,
) -> bool {
    let (lat, lon) = (stop.location.lat(), stop.location.lon());
    crate::CountryIndex::embedded()
        .decide(source_country_code, lat, lon)
        .country_code
        .eq_ignore_ascii_case(source_country_code)
        || [ctx.primary.as_deref(), ctx.fallback.as_deref()]
            .into_iter()
            .flatten()
            .any(|router| {
                router
                    .snap_candidates
                    .get(&stop.station_key)
                    .is_some_and(|candidates| !candidates.is_empty())
            })
}

/// True when no rail geometry tier knows a railway path between the two
/// stations: neither the primary authority nor the fallback networks have a
/// path within the plausible length for the station distance, and the trip's
/// own shape has no segment between them that is dense enough to follow
/// track (a stop-to-stop "shape" is no evidence of a railway).
/// Without any rail network there is no evidence either way, so false.
fn hop_has_no_railway_in_any_tier(
    from_location: GeoPoint,
    to_location: GeoPoint,
    from_station_key: &str,
    to_station_key: &str,
    ctx: &mut EdgeGeometryContext<'_, '_>,
) -> bool {
    if ctx.primary.is_none() && ctx.fallback.is_none() {
        return false;
    }
    if ctx.shape_points.is_some_and(|shape| {
        extract_shape_segment(shape, from_location, to_location)
            .is_some_and(|segment| !polyline_is_degenerate(&segment))
    }) {
        return false;
    }
    [
        ctx.primary.as_deref_mut(),
        ctx.fallback.as_deref_mut(),
        ctx.out_of_service.as_deref_mut(),
    ]
    .into_iter()
    .flatten()
    .all(|router| {
        router
            .route(from_location, to_location, from_station_key, to_station_key)
            .is_none()
    })
}

/// The facts about a hop that decide whether it represents its city pair.
#[derive(Clone, Copy)]
struct HopCandidate<'a> {
    duration_min: u32,
    geometry_source: &'a EdgeGeometrySource,
    /// Duration spread over a span of impossible stop times, not observed.
    interpolated: bool,
}

/// Whether a newly recorded hop replaces the hop currently representing a
/// city-pair edge (its duration and geometry travel together).
///
/// A hop that can be drawn on real track beats one that can only be drawn as
/// a straight line, whatever their durations: a straight line means no
/// railway path fits the hop's timing (a one-minute hop between two stations
/// 14 km apart along the track, as Renfe publishes for one León-Gijón trip
/// over the Pajares ramp), so its timing is not the edge's. Next, an
/// observed duration beats one interpolated over impossible stop times.
/// Among otherwise equal hops the fastest wins.
fn hop_should_represent_edge(incoming: HopCandidate<'_>, current: HopCandidate<'_>) -> bool {
    let rank = |hop: &HopCandidate<'_>| {
        (
            *hop.geometry_source != EdgeGeometrySource::StraightLineFallback,
            !hop.interpolated,
        )
    };
    match rank(&incoming).cmp(&rank(&current)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => incoming.duration_min < current.duration_min,
    }
}

/// One rail network plus its per-station snap candidates and a route cache
/// keyed by station pair, so each pair is routed at most once per network.
struct RailGeometryRouter<'a> {
    tier: RailGeometryTier<'a>,
    snap_candidates: HashMap<String, Vec<(usize, u32)>>,
    expanded_snap_candidates: HashMap<String, Vec<(usize, u32)>>,
    cache: HashMap<(String, String), Option<Vec<GeoPoint>>>,
}

impl<'a> RailGeometryRouter<'a> {
    fn new(tier: RailGeometryTier<'a>, station_locations: &HashMap<String, GeoPoint>) -> Self {
        let network = tier.network;
        let snap_candidates = station_locations
            .iter()
            .map(|(station_key, location)| {
                (
                    station_key.clone(),
                    network.route_snap_candidates(*location),
                )
            })
            .collect();
        let expanded_snap_candidates = station_locations
            .iter()
            .map(|(station_key, location)| {
                (
                    station_key.clone(),
                    network.expanded_route_snap_candidates(*location),
                )
            })
            .collect();
        Self {
            tier,
            snap_candidates,
            expanded_snap_candidates,
            cache: HashMap::new(),
        }
    }

    /// Bounded route between two stations: local snap candidates first, then
    /// the expanded candidate set when the local route is missing or
    /// implausible. The caller still checks plausibility of the result.
    fn route(
        &mut self,
        from_location: GeoPoint,
        to_location: GeoPoint,
        from_station_key: &str,
        to_station_key: &str,
    ) -> Option<Vec<GeoPoint>> {
        let cache_key = (from_station_key.to_string(), to_station_key.to_string());
        if let Some(cached) = self.cache.get(&cache_key) {
            return cached.clone();
        }
        let network = self.tier.network;
        let max_geometry_distance_meters =
            max_plausible_route_geometry_meters(haversine_meters(from_location, to_location))
                .ceil()
                .min(f64::from(u32::MAX));
        // Saturate explicitly (non-finite input falls back to "unbounded").
        let max_geometry_distance_meters =
            try_round_u32(max_geometry_distance_meters).unwrap_or(u32::MAX);
        let non_empty = |candidates: Option<&Vec<(usize, u32)>>| {
            candidates
                .filter(|candidates| !candidates.is_empty())
                .cloned()
        };
        let start_candidates = non_empty(self.snap_candidates.get(from_station_key));
        let end_candidates = non_empty(self.snap_candidates.get(to_station_key));
        let expanded_start_candidates =
            non_empty(self.expanded_snap_candidates.get(from_station_key));
        let expanded_end_candidates = non_empty(self.expanded_snap_candidates.get(to_station_key));
        let expanded_route = || match (&expanded_start_candidates, &expanded_end_candidates) {
            (Some(start), Some(end)) => Some(network.route_polyline_for_snap_candidates_bounded(
                from_location,
                to_location,
                start,
                end,
                max_geometry_distance_meters,
            )),
            _ => None,
        };
        let route = match (&start_candidates, &end_candidates) {
            (Some(start), Some(end)) => {
                let local_route = network.route_polyline_for_snap_candidates_bounded(
                    from_location,
                    to_location,
                    start,
                    end,
                    max_geometry_distance_meters,
                );
                if local_route.as_ref().is_some_and(|points| {
                    route_geometry_distance_is_plausible(points, from_location, to_location)
                        && !polyline_is_degenerate(points)
                }) {
                    local_route
                } else {
                    expanded_route().unwrap_or(local_route)
                }
            }
            _ => expanded_route()
                .unwrap_or_else(|| network.route_polyline(from_location, to_location)),
        };
        self.cache.insert(cache_key, route.clone());
        route
    }
}

struct EdgeGeometryContext<'a, 'r> {
    shape_points: Option<&'a Vec<GeoPoint>>,
    primary: Option<&'a mut RailGeometryRouter<'r>>,
    fallback: Option<&'a mut RailGeometryRouter<'r>>,
    /// Set only for hops whose route type may use light-rail-tagged track.
    light_rail: Option<&'a mut RailGeometryRouter<'r>>,
    out_of_service: Option<&'a mut RailGeometryRouter<'r>>,
}

const INVALID_RAILWAY_GEOMETRY_REJECTED_PROVENANCE: &str = "geometry:invalid-railway-path-rejected";
const REJECTED_RAIL_METRICS_PROVENANCE_PREFIX: &str = "geometry:rejected-rail-metrics:";
/// Marks a geometry produced by the fallback (OpenStreetMap) network tier.
pub(crate) const FALLBACK_RAIL_GEOMETRY_TIER_PROVENANCE: &str = "geometry:fallback-tier";
/// Marks a geometry drawn over railway track that OpenStreetMap shows as
/// out of service (closed for works or disused) while the timetable runs
/// trains on it.
pub(crate) const OUT_OF_SERVICE_RAIL_GEOMETRY_TIER_PROVENANCE: &str =
    "geometry:out-of-service-track-tier";
/// Marks a geometry drawn over track OpenStreetMap tags `light_rail` (a
/// heavy suburban railway such as the Hamburg S-Bahn), only ever for hops of
/// heavy and suburban rail route types.
pub(crate) const LIGHT_RAIL_TAGGED_TRACK_TIER_PROVENANCE: &str =
    "geometry:light-rail-tagged-track-tier";

/// GTFS route types whose hops may be drawn on light-rail-tagged track:
/// railway (2) and the extended railway types 100-117 (109 is S-Bahn).
/// Tram (0, 900-906), metro and urban rail (1, 400-405), road and every
/// other mode never use it: for them `light_rail` track could be the very
/// tram or Stadtbahn line, or a shortcut no train takes.
fn light_rail_tagged_track_tier_allows_route_type(route_type: i16) -> bool {
    route_type == 2 || (100..=117).contains(&route_type)
}

/// Records that the primary authority produced an implausible path for an
/// edge that the fallback tier then resolved (`<prefix><source_id>`).
pub(crate) const REJECTED_PRIMARY_AUTHORITY_PROVENANCE_PREFIX: &str =
    "geometry:rejected-primary-authority:";

/// Geometry fallback order for one edge (each candidate must pass
/// [`rail_path_is_plausible`], which also rejects degenerate polylines):
/// 1. primary rail authority (infrastructure graph),
/// 2. the feed's own GTFS shape,
/// 3. the fallback network tier (primary merged with OpenStreetMap networks),
/// 4. the light-rail-tagged track tier (primary merged with track
///    OpenStreetMap tags `light_rail`), present in the context only for
///    heavy and suburban rail route types,
/// 5. the out-of-service track tier (primary merged with track that
///    OpenStreetMap shows as closed for works or disused),
/// 6. a straight line, only when no plausible railway path exists anywhere.
fn build_edge_geometry(
    from_location: GeoPoint,
    to_location: GeoPoint,
    from_station_key: &str,
    to_station_key: &str,
    duration_min: u32,
    ctx: &mut EdgeGeometryContext<'_, '_>,
) -> (Vec<GeoPoint>, EdgeGeometrySource, Vec<String>) {
    let mut rejected_rail_provenance = Vec::<String>::new();
    let mut rejected_primary_source_id = None;
    if let Some(router) = ctx.primary.as_deref_mut()
        && let Some(points) =
            router.route(from_location, to_location, from_station_key, to_station_key)
    {
        if rail_path_is_plausible(&points, from_location, to_location, duration_min) {
            let mut provenance = Vec::new();
            if let Some(source_id) = router.tier.source_id {
                provenance.push(format!("geometry:{source_id}"));
            }
            return (
                points,
                EdgeGeometrySource::InfrastructureGraphFallback,
                provenance,
            );
        }
        let metrics =
            route_geometry_metrics(&points, from_location, to_location, Some(duration_min));
        rejected_rail_provenance.push(INVALID_RAILWAY_GEOMETRY_REJECTED_PROVENANCE.to_string());
        rejected_rail_provenance.push(build_rejected_geometry_metrics_provenance(&metrics));
        if let Some(source_id) = router.tier.source_id {
            rejected_rail_provenance.push(format!("geometry:{source_id}"));
        }
        rejected_primary_source_id = Some(router.tier.source_id.unwrap_or("unknown"));
    }

    if let Some(shape_points) = ctx.shape_points
        && let Some(points) = extract_shape_segment(shape_points, from_location, to_location)
        && rail_path_is_plausible(&points, from_location, to_location, duration_min)
    {
        return (points, EdgeGeometrySource::GtfsShapeSegment, Vec::new());
    }

    if let Some(router) = ctx.fallback.as_deref_mut()
        && let Some(points) =
            router.route(from_location, to_location, from_station_key, to_station_key)
        && rail_path_is_plausible(&points, from_location, to_location, duration_min)
    {
        let mut provenance = Vec::new();
        if let Some(source_id) = router.tier.source_id {
            provenance.push(format!("geometry:{source_id}"));
        }
        provenance.push(FALLBACK_RAIL_GEOMETRY_TIER_PROVENANCE.to_string());
        if let Some(source_id) = rejected_primary_source_id {
            provenance.push(format!(
                "{REJECTED_PRIMARY_AUTHORITY_PROVENANCE_PREFIX}{source_id}"
            ));
        }
        return (
            points,
            EdgeGeometrySource::InfrastructureGraphFallback,
            provenance,
        );
    }

    for (router, tier_provenance) in [
        (
            ctx.light_rail.as_deref_mut(),
            LIGHT_RAIL_TAGGED_TRACK_TIER_PROVENANCE,
        ),
        (
            ctx.out_of_service.as_deref_mut(),
            OUT_OF_SERVICE_RAIL_GEOMETRY_TIER_PROVENANCE,
        ),
    ] {
        let Some(router) = router else {
            continue;
        };
        let Some(points) =
            router.route(from_location, to_location, from_station_key, to_station_key)
        else {
            continue;
        };
        if !rail_path_is_plausible(&points, from_location, to_location, duration_min) {
            continue;
        }
        let mut provenance = Vec::new();
        if let Some(source_id) = router.tier.source_id {
            provenance.push(format!("geometry:{source_id}"));
        }
        provenance.push(tier_provenance.to_string());
        if let Some(source_id) = rejected_primary_source_id {
            provenance.push(format!(
                "{REJECTED_PRIMARY_AUTHORITY_PROVENANCE_PREFIX}{source_id}"
            ));
        }
        return (
            points,
            EdgeGeometrySource::InfrastructureGraphFallback,
            provenance,
        );
    }

    (
        vec![from_location, to_location],
        EdgeGeometrySource::StraightLineFallback,
        rejected_rail_provenance,
    )
}

struct RouteGeometryMetrics {
    geometry_meters: f64,
    direct_meters: f64,
    detour_ratio_x100: Option<u32>,
    implied_speed_kmh: Option<u32>,
}

fn route_geometry_metrics(
    points: &[GeoPoint],
    from_location: GeoPoint,
    to_location: GeoPoint,
    duration_min: Option<u32>,
) -> RouteGeometryMetrics {
    let geometry_meters = points
        .windows(2)
        .map(|window| haversine_meters(window[0], window[1]))
        .sum::<f64>();
    let direct_meters = haversine_meters(from_location, to_location);
    let detour_ratio_x100 = (direct_meters > 0.0)
        .then(|| try_round_u32((geometry_meters / direct_meters) * 100.0))
        .flatten();
    let implied_speed_kmh = duration_min.and_then(|minutes| {
        (minutes > 0 && geometry_meters > 0.0)
            .then(|| try_round_u32((geometry_meters / 1000.0) / (minutes as f64 / 60.0)))
            .flatten()
    });

    RouteGeometryMetrics {
        geometry_meters,
        direct_meters,
        detour_ratio_x100,
        implied_speed_kmh,
    }
}

fn meters_to_km_u32(meters: f64) -> u32 {
    try_round_u32(meters / 1000.0).unwrap_or(u32::MAX)
}

fn build_rejected_geometry_metrics_provenance(metrics: &RouteGeometryMetrics) -> String {
    format!(
        "{REJECTED_RAIL_METRICS_PROVENANCE_PREFIX}geometry_km={};direct_km={};detour_ratio_x100={};implied_speed_kmh={}",
        meters_to_km_u32(metrics.geometry_meters),
        meters_to_km_u32(metrics.direct_meters),
        metrics.detour_ratio_x100.unwrap_or(0),
        metrics.implied_speed_kmh.unwrap_or(0),
    )
}

/// Highest implied speed (km/h) a railway path may imply for the edge's
/// scheduled duration. Matches the aggregate's
/// `route_geometry_speed_is_physically_impossible` gate, so a path accepted
/// here is not downgraded to a straight line later; a path that is too long
/// for the timetable falls through to the next geometry tier instead.
const MAX_PLAUSIBLE_IMPLIED_SPEED_KMH: u32 = 380;

/// Distance plausibility, a polyline dense enough to follow track (see
/// [`polyline_is_degenerate`]), plus the physical speed check against the
/// scheduled duration (skipped when the duration is unknown or zero).
///
/// Every geometry tier goes through this check, so a degenerate candidate
/// (a feed "shape" that only lists its stops, as DELFI publishes, or a
/// railway path made mostly of station snap connectors) falls through to the
/// next tier like a missing one, and ends as an honest straight-line
/// fallback when no tier has real track.
fn rail_path_is_plausible(
    points: &[GeoPoint],
    from_location: GeoPoint,
    to_location: GeoPoint,
    duration_min: u32,
) -> bool {
    if !route_geometry_distance_is_plausible(points, from_location, to_location)
        || polyline_is_degenerate(points)
    {
        return false;
    }
    route_geometry_metrics(points, from_location, to_location, Some(duration_min))
        .implied_speed_kmh
        .is_none_or(|speed| speed <= MAX_PLAUSIBLE_IMPLIED_SPEED_KMH)
}

fn route_geometry_distance_is_plausible(
    points: &[GeoPoint],
    from_location: GeoPoint,
    to_location: GeoPoint,
) -> bool {
    if points.len() < 2 {
        return false;
    }
    let direct_meters = haversine_meters(from_location, to_location);
    let geometry_meters = points
        .windows(2)
        .map(|window| haversine_meters(window[0], window[1]))
        .sum::<f64>();
    route_geometry_distance_metrics_are_plausible(geometry_meters, direct_meters)
}

/// Minutes of a GTFS hop, rounded up, with a floor of one minute: stops that
/// share the same published minute are less than a minute apart.
pub(crate) fn gtfs_hop_duration_min(duration_seconds: u32) -> u32 {
    duration_seconds.div_ceil(60).max(1)
}

fn direct_edge_speed_is_physically_impossible(
    from_location: GeoPoint,
    to_location: GeoPoint,
    duration_min: u32,
) -> bool {
    if duration_min == 0 {
        return true;
    }
    let direct_km = haversine_meters(from_location, to_location) / 1_000.0;
    let implied_speed_kmh = direct_km / (duration_min as f64 / 60.0);
    implied_speed_kmh > 380.0
}

fn is_foreign_domestic_feed_leakage(
    source_country_code: &str,
    from_country_code: &str,
    to_country_code: &str,
) -> bool {
    from_country_code == to_country_code
        && from_country_code != "ZZ"
        && !from_country_code.eq_ignore_ascii_case(source_country_code)
}

/// Segment of a trip's GTFS shape between two of its stops.
///
/// Some feeds attach the shape of the opposite direction to a trip (Renfe
/// Cercanías publishes the Cádiz tram-train `31_T1` and Asturias `20_C2`
/// shapes reversed with respect to their trips). The track is the same in
/// both directions, so when the stops only appear in order along the reversed
/// shape, the reversed segment is used. When both directions match, the one
/// whose stops lie closer to the shape wins.
fn extract_shape_segment(
    shape_points: &[GeoPoint],
    from_location: GeoPoint,
    to_location: GeoPoint,
) -> Option<Vec<GeoPoint>> {
    let forward = extract_directed_shape_segment(shape_points, from_location, to_location);
    let reversed_shape = shape_points.iter().rev().copied().collect::<Vec<_>>();
    let reversed = extract_directed_shape_segment(&reversed_shape, from_location, to_location);
    match (forward, reversed) {
        (Some((forward, forward_snap)), Some((reversed, reversed_snap))) => {
            Some(if reversed_snap < forward_snap {
                reversed
            } else {
                forward
            })
        }
        (Some((points, _)), None) | (None, Some((points, _))) => Some(points),
        (None, None) => None,
    }
}

/// Shape segment from the stop nearest to `from_location` onwards, plus the
/// summed stop-to-shape snap distance of both stops.
fn extract_directed_shape_segment(
    shape_points: &[GeoPoint],
    from_location: GeoPoint,
    to_location: GeoPoint,
) -> Option<(Vec<GeoPoint>, f64)> {
    if shape_points.len() < 2 {
        return None;
    }

    let (start_index, start_distance) = nearest_shape_point_index(shape_points, from_location, 0)?;
    let (end_index, end_distance) =
        nearest_shape_point_index(shape_points, to_location, start_index)?;
    if end_index <= start_index
        || start_distance > MAX_SHAPE_STOP_DISTANCE_METERS
        || end_distance > MAX_SHAPE_STOP_DISTANCE_METERS
    {
        return None;
    }

    let snap_distance = start_distance + end_distance;
    let mut points = shape_points[start_index..=end_index].to_vec();
    if haversine_meters(points[0], from_location) > SHAPE_ENDPOINT_SNAP_DISTANCE_METERS {
        points.insert(0, from_location);
    } else {
        points[0] = from_location;
    }

    let last_index = points.len() - 1;
    if haversine_meters(points[last_index], to_location) > SHAPE_ENDPOINT_SNAP_DISTANCE_METERS {
        points.push(to_location);
    } else {
        points[last_index] = to_location;
    }

    Some((points, snap_distance))
}

fn nearest_shape_point_index(
    shape_points: &[GeoPoint],
    target: GeoPoint,
    start_index: usize,
) -> Option<(usize, f64)> {
    shape_points
        .iter()
        .enumerate()
        .skip(start_index)
        .map(|(index, point)| (index, haversine_meters(*point, target)))
        .min_by(|left, right| left.1.total_cmp(&right.1))
}

fn scale_geo_point_e5(point: GeoPoint) -> Result<PolylinePointE5> {
    Ok(PolylinePointE5 {
        lat_e5: scale_coord_e5(point.lat())?,
        lon_e5: scale_coord_e5(point.lon())?,
    })
}

fn scale_coord_e5(value: f64) -> Result<i32> {
    if !value.is_finite() {
        return Err(anyhow::anyhow!("coordinate must be finite"));
    }
    try_round_i32(value * 100_000.0)
        .with_context(|| format!("coordinate {value} does not fit the E5 i32 range"))
}

fn load_allowed_routes_for_source(
    archive: &mut ZipArchive<File>,
    gtfs_source_id: &str,
) -> Result<HashMap<String, i16>> {
    let routes_entry = resolve_gtfs_archive_member_name(archive, "routes.txt")
        .context("missing routes.txt in GTFS archive")?;
    let routes = archive
        .by_name(&routes_entry)
        .context("missing routes.txt in GTFS archive")?;
    let mut reader = ReaderBuilder::new().trim(Trim::All).from_reader(routes);
    let mut allowed = HashMap::new();
    for row in reader.deserialize::<GtfsRouteRow>() {
        let row = row.context("failed to parse GTFS route")?;
        if is_supported_rail_route(&row, gtfs_source_id) {
            allowed.insert(row.route_id, row.route_type);
        }
    }
    Ok(allowed)
}

fn load_trip_descriptors(
    archive: &mut ZipArchive<File>,
    allowed_routes: &HashMap<String, i16>,
) -> Result<HashMap<String, TripDescriptor>> {
    let trips_entry = resolve_gtfs_archive_member_name(archive, "trips.txt")
        .context("missing trips.txt in GTFS archive")?;
    let trips = archive
        .by_name(&trips_entry)
        .context("missing trips.txt in GTFS archive")?;
    let mut reader = ReaderBuilder::new().trim(Trim::All).from_reader(trips);
    let mut trip_descriptors = HashMap::new();
    for row in reader.deserialize::<GtfsTripRow>() {
        let row = row.context("failed to parse GTFS trip")?;
        if let Some(route_type) = allowed_routes.get(&row.route_id).copied() {
            trip_descriptors.insert(
                row.trip_id,
                TripDescriptor {
                    route_id: row.route_id,
                    route_type,
                    shape_id: row.shape_id.and_then(|shape_id| {
                        let shape_id = shape_id.trim().to_string();
                        if shape_id.is_empty() {
                            None
                        } else {
                            Some(shape_id)
                        }
                    }),
                },
            );
        }
    }
    Ok(trip_descriptors)
}

fn load_trip_descriptors_from_gtfs(
    gtfs_path: &Path,
    gtfs_source_id: &str,
) -> Result<HashMap<String, TripDescriptor>> {
    let file =
        File::open(gtfs_path).with_context(|| format!("failed to open {}", gtfs_path.display()))?;
    let mut archive = ZipArchive::new(file).context("failed to open GTFS archive")?;
    let allowed_routes = load_allowed_routes_for_source(&mut archive, gtfs_source_id)?;
    let mut trip_descriptors = load_trip_descriptors(&mut archive, &allowed_routes)?;
    let non_rail_trip_ids = collect_source_non_rail_trip_ids(&mut archive, gtfs_source_id)?;
    for trip_id in non_rail_trip_ids {
        trip_descriptors.remove(&trip_id);
    }
    Ok(trip_descriptors)
}

fn collect_source_non_rail_trip_ids(
    archive: &mut ZipArchive<File>,
    gtfs_source_id: &str,
) -> Result<HashSet<String>> {
    if gtfs_source_id != "sncf-fr-gtfs" {
        return Ok(HashSet::new());
    }

    let stop_times_entry = resolve_gtfs_archive_member_name(archive, "stop_times.txt")
        .context("missing stop_times.txt in GTFS archive")?;
    let stop_times = archive
        .by_name(&stop_times_entry)
        .context("missing stop_times.txt in GTFS archive")?;
    let mut reader = ReaderBuilder::new().from_reader(stop_times);
    let headers = reader
        .headers()
        .context("failed to read GTFS stop_times headers")?
        .clone();
    let trip_id_idx = csv_header_index(&headers, "trip_id")
        .context("missing trip_id column in GTFS stop_times")?;
    let stop_id_idx = csv_header_index(&headers, "stop_id")
        .context("missing stop_id column in GTFS stop_times")?;
    let mut trip_ids = HashSet::new();
    let mut record = ByteRecord::new();

    while reader
        .read_byte_record(&mut record)
        .context("failed to read GTFS stop time record")?
    {
        let Some(stop_id) = record.get(stop_id_idx).and_then(trim_ascii_bytes_to_str) else {
            continue;
        };
        if !is_source_non_rail_stop_id(gtfs_source_id, stop_id) {
            continue;
        }
        if let Some(trip_id) = record.get(trip_id_idx).and_then(trim_ascii_bytes_to_str) {
            trip_ids.insert(trip_id.to_string());
        }
    }

    Ok(trip_ids)
}

fn load_gtfs_shapes_from_gtfs(
    gtfs_path: &Path,
    trips: &HashMap<String, TripDescriptor>,
) -> Result<HashMap<String, Vec<GeoPoint>>> {
    // National multimodal feeds can contain gigabytes of non-rail geometry.
    // Trip descriptors have already been filtered to supported routes.
    let mut used = trips
        .values()
        .filter_map(|trip| trip.shape_id.as_deref())
        .collect::<HashSet<_>>();
    if used.is_empty() {
        return Ok(HashMap::new());
    }
    let file =
        File::open(gtfs_path).with_context(|| format!("failed to open {}", gtfs_path.display()))?;
    let mut archive = ZipArchive::new(file).context("failed to open GTFS archive")?;
    let Some(shapes_entry) = resolve_gtfs_archive_member_name(&mut archive, "shapes.txt") else {
        return Ok(HashMap::new());
    };
    let Ok(shapes) = archive.by_name(&shapes_entry) else {
        return Ok(HashMap::new());
    };
    let mut reader = ReaderBuilder::new().trim(Trim::All).from_reader(shapes);
    let mut shapes_by_id = HashMap::<String, Vec<(u32, GeoPoint)>>::new();
    let headers = reader.byte_headers()?.clone();
    let id_index = headers
        .iter()
        .position(|field| field == b"shape_id")
        .context("missing shape_id in GTFS shapes")?;
    let mut record = ByteRecord::new();
    while reader.read_byte_record(&mut record)? {
        let Some(id) = record.get(id_index).and_then(trim_ascii_bytes_to_str) else {
            continue;
        };
        if !used.contains(id) {
            continue;
        }
        let row: GtfsShapeRow = record
            .deserialize(Some(&headers))
            .context("failed to parse GTFS shape row")?;
        // Trafiklab uses (0, 0) as a missing-coordinate sentinel. Reject
        // the entire shape, including subsequent rows, so we never join
        // unrelated segments across the gap. Normal geometry fallback applies.
        if row.shape_pt_lat == 0.0 && row.shape_pt_lon == 0.0 {
            used.remove(id);
            shapes_by_id.remove(id);
            continue;
        }
        let point = validate_lat_lon(row.shape_pt_lat, row.shape_pt_lon)
            .with_context(|| format!("invalid GTFS shape point in shape {}", row.shape_id))?;
        shapes_by_id
            .entry(row.shape_id)
            .or_default()
            .push((row.shape_pt_sequence, point));
    }

    Ok(shapes_by_id
        .into_iter()
        .map(|(shape_id, mut points)| {
            points.sort_by_key(|(sequence, _)| *sequence);
            (
                shape_id,
                points
                    .into_iter()
                    .map(|(_, point)| point)
                    .collect::<Vec<_>>(),
            )
        })
        .collect())
}

fn collect_used_station_keys(
    gtfs_path: &Path,
    trip_descriptors: &HashMap<String, TripDescriptor>,
    stop_to_station_key: &HashMap<String, String>,
) -> Result<HashSet<String>> {
    let file =
        File::open(gtfs_path).with_context(|| format!("failed to open {}", gtfs_path.display()))?;
    let mut archive = ZipArchive::new(file).context("failed to open GTFS archive")?;
    let stop_times_entry = resolve_gtfs_archive_member_name(&mut archive, "stop_times.txt")
        .context("missing stop_times.txt in GTFS archive")?;
    let stop_times = archive
        .by_name(&stop_times_entry)
        .context("missing stop_times.txt in GTFS archive")?;
    let mut reader = ReaderBuilder::new().from_reader(stop_times);
    let headers = reader
        .headers()
        .context("failed to read GTFS stop_times headers")?
        .clone();
    let trip_id_idx = csv_header_index(&headers, "trip_id")
        .context("missing trip_id column in GTFS stop_times")?;
    let stop_id_idx = csv_header_index(&headers, "stop_id")
        .context("missing stop_id column in GTFS stop_times")?;
    let mut station_keys = HashSet::new();
    let mut record = ByteRecord::new();

    while reader
        .read_byte_record(&mut record)
        .context("failed to read GTFS stop time record")?
    {
        let Some(trip_id) = record.get(trip_id_idx).and_then(trim_ascii_bytes_to_str) else {
            continue;
        };
        if !trip_descriptors.contains_key(trip_id) {
            continue;
        }
        let Some(stop_id) = record.get(stop_id_idx).and_then(trim_ascii_bytes_to_str) else {
            continue;
        };
        if let Some(station_key) = stop_to_station_key.get(stop_id) {
            station_keys.insert(station_key.clone());
        }
    }

    Ok(station_keys)
}

fn build_gtfs_service_patterns(
    gtfs_path: &Path,
    gtfs_source_id: &str,
    stop_to_station_key: &HashMap<String, String>,
    gtfs_stations: &[GtfsStationArea],
    station_mappings: &StationMappingReport,
    station_key_to_city: &HashMap<String, CityId>,
    road_replacement_hops: &BTreeSet<StationHop>,
) -> Result<ServicePatternArtifact> {
    let route_types = load_route_types_from_gtfs(gtfs_path)?;
    let trip_descriptors = load_service_trip_descriptors_from_gtfs(gtfs_path, &route_types)?;
    let calendar_summaries = load_service_calendar_summaries_from_gtfs(gtfs_path)?;
    let route_meta = load_route_meta_from_gtfs(gtfs_path)?;
    let service_calendars = crate::gtfs_calendar::load_service_calendars(gtfs_path)?;
    let gtfs_station_by_key = gtfs_stations
        .iter()
        .map(|station| (station.station_key.clone(), station))
        .collect::<HashMap<_, _>>();
    let station_id_by_key = station_mappings
        .records
        .iter()
        .map(|record| (record.station_key.clone(), record.station_id.clone()))
        .collect::<HashMap<_, _>>();

    let file =
        File::open(gtfs_path).with_context(|| format!("failed to open {}", gtfs_path.display()))?;
    let mut archive = ZipArchive::new(file).context("failed to open GTFS archive")?;
    let stop_times_entry = resolve_gtfs_archive_member_name(&mut archive, "stop_times.txt")
        .context("missing stop_times.txt in GTFS archive")?;
    let stop_times = archive
        .by_name(&stop_times_entry)
        .context("missing stop_times.txt in GTFS archive")?;
    let mut reader = ReaderBuilder::new().trim(Trim::All).from_reader(stop_times);
    let mut stops_by_trip = BTreeMap::<String, Vec<RawServiceStop>>::new();

    for row in reader.deserialize::<GtfsStopTimeRow>() {
        let row = row.context("failed to parse GTFS stop time")?;
        if !trip_descriptors.contains_key(&row.trip_id) {
            continue;
        }
        let Some(station_key) = stop_to_station_key.get(&row.stop_id) else {
            continue;
        };
        let Some(gtfs_station) = gtfs_station_by_key.get(station_key) else {
            continue;
        };
        stops_by_trip
            .entry(row.trip_id)
            .or_default()
            .push(RawServiceStop {
                stop_sequence: row.stop_sequence,
                source_stop_id: row.stop_id,
                station_key: station_key.clone(),
                station_id: station_id_by_key.get(station_key).cloned(),
                city_id: station_key_to_city.get(station_key).cloned(),
                display_name: gtfs_station.display_name.clone(),
                location: gtfs_station.location,
                arrival_seconds: parse_gtfs_time(&row.arrival_time),
                departure_seconds: parse_gtfs_time(&row.departure_time),
            });
    }

    let mut pattern_accumulators = BTreeMap::<String, ServicePatternAccumulator>::new();
    for (trip_id, mut stops) in stops_by_trip {
        stops.sort_by_key(|stop| stop.stop_sequence);
        stops.dedup_by(|right, left| {
            right.stop_sequence == left.stop_sequence && right.station_key == left.station_key
        });
        if stops.len() < 2 {
            continue;
        }
        let Some(descriptor) = trip_descriptors.get(&trip_id) else {
            continue;
        };
        let Some(trip_mode) = service_pattern_mode_for_trip(
            gtfs_source_id,
            &descriptor.route_id,
            descriptor.route_type,
            route_meta
                .get(&descriptor.route_id)
                .and_then(|meta| meta.short_name.as_deref()),
            &stops,
        ) else {
            continue;
        };
        for (mode, stops) in
            split_trip_at_road_replacement_hops(trip_mode, stops, road_replacement_hops)
        {
            let key = service_pattern_key(gtfs_source_id, &descriptor.route_id, &mode, &stops);
            let accumulator =
                pattern_accumulators
                    .entry(key)
                    .or_insert_with(|| ServicePatternAccumulator {
                        source_id: gtfs_source_id.to_string(),
                        route_id: descriptor.route_id.clone(),
                        route_type: descriptor.route_type,
                        mode: mode.clone(),
                        stops: stops.clone(),
                        trip_ids: BTreeSet::new(),
                        service_ids: BTreeSet::new(),
                        headsigns: BTreeSet::new(),
                        route_meta: route_meta.get(&descriptor.route_id).cloned(),
                        weekday_departure_minutes: Vec::new(),
                    });
            if let Some(service_id) = descriptor.service_id.as_deref()
                && service_calendars.active_service_ids.contains(service_id)
                && let Some(first_departure) = stops
                    .first()
                    .and_then(|stop| stop.departure_seconds.or(stop.arrival_seconds))
            {
                accumulator
                    .weekday_departure_minutes
                    .push((first_departure / 60).min(u32::from(u16::MAX)) as u16);
            }
            accumulator.trip_ids.insert(trip_id.clone());
            if let Some(service_id) = non_empty(descriptor.service_id.as_deref()) {
                accumulator.service_ids.insert(service_id);
            }
            if let Some(headsign) = non_empty(descriptor.trip_headsign.as_deref()) {
                accumulator.headsigns.insert(headsign);
            }
        }
    }

    let mut patterns = pattern_accumulators
        .into_values()
        .map(|accumulator| {
            service_pattern_record(
                accumulator,
                &calendar_summaries,
                service_calendars.representative_weekday.as_deref(),
            )
        })
        .collect::<Result<Vec<_>>>()?;
    patterns.sort_by(|left, right| {
        left.source_id
            .cmp(&right.source_id)
            .then_with(|| left.route_id.cmp(&right.route_id))
            .then_with(|| left.pattern_id.cmp(&right.pattern_id))
    });

    Ok(ServicePatternArtifact {
        schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
        patterns,
    })
}

fn load_route_meta_from_gtfs(gtfs_path: &Path) -> Result<HashMap<String, GtfsRouteMeta>> {
    let file =
        File::open(gtfs_path).with_context(|| format!("failed to open {}", gtfs_path.display()))?;
    let mut archive = ZipArchive::new(file).context("failed to open GTFS archive")?;

    // agency.txt is optional in practice; a missing file just means no
    // operator names (the enrichment falls back to the feed publisher).
    let mut agency_names = HashMap::<String, String>::new();
    let mut only_agency: Option<String> = None;
    let mut agency_count = 0usize;
    if let Some(entry) = resolve_gtfs_archive_member_name(&mut archive, "agency.txt") {
        let agencies = archive
            .by_name(&entry)
            .context("missing agency.txt in GTFS archive")?;
        let mut reader = ReaderBuilder::new().trim(Trim::All).from_reader(agencies);
        for row in reader.deserialize::<GtfsAgencyRow>() {
            let row = row.context("failed to parse GTFS agency")?;
            let Some(name) = non_empty(Some(&row.agency_name)) else {
                continue;
            };
            agency_count += 1;
            only_agency = Some(name.clone());
            agency_names.insert(row.agency_id.unwrap_or_default(), name);
        }
    }

    let routes_entry = resolve_gtfs_archive_member_name(&mut archive, "routes.txt")
        .context("missing routes.txt in GTFS archive")?;
    let routes = archive
        .by_name(&routes_entry)
        .context("missing routes.txt in GTFS archive")?;
    let mut reader = ReaderBuilder::new().trim(Trim::All).from_reader(routes);
    let mut meta = HashMap::new();
    for row in reader.deserialize::<GtfsRouteMetaRow>() {
        let row = row.context("failed to parse GTFS route")?;
        // `agency_id` may be omitted when the feed has a single agency.
        let agency_name = match row.agency_id.as_deref().and_then(|id| non_empty(Some(id))) {
            Some(id) => agency_names.get(&id).cloned(),
            None if agency_count == 1 => only_agency.clone(),
            None => agency_names.get("").cloned(),
        };
        meta.insert(
            row.route_id,
            GtfsRouteMeta {
                agency_name,
                short_name: row
                    .route_short_name
                    .and_then(|value| non_empty(Some(&value))),
                long_name: row
                    .route_long_name
                    .and_then(|value| non_empty(Some(&value))),
            },
        );
    }
    Ok(meta)
}

fn load_route_types_from_gtfs(gtfs_path: &Path) -> Result<HashMap<String, i16>> {
    let file =
        File::open(gtfs_path).with_context(|| format!("failed to open {}", gtfs_path.display()))?;
    let mut archive = ZipArchive::new(file).context("failed to open GTFS archive")?;
    let routes_entry = resolve_gtfs_archive_member_name(&mut archive, "routes.txt")
        .context("missing routes.txt in GTFS archive")?;
    let routes = archive
        .by_name(&routes_entry)
        .context("missing routes.txt in GTFS archive")?;
    let mut reader = ReaderBuilder::new().trim(Trim::All).from_reader(routes);
    let mut route_types = HashMap::new();
    for row in reader.deserialize::<GtfsRouteRow>() {
        let row = row.context("failed to parse GTFS route")?;
        route_types.insert(row.route_id, row.route_type);
    }
    Ok(route_types)
}

fn load_service_trip_descriptors_from_gtfs(
    gtfs_path: &Path,
    route_types: &HashMap<String, i16>,
) -> Result<HashMap<String, GtfsServiceTripDescriptor>> {
    let file =
        File::open(gtfs_path).with_context(|| format!("failed to open {}", gtfs_path.display()))?;
    let mut archive = ZipArchive::new(file).context("failed to open GTFS archive")?;
    let trips_entry = resolve_gtfs_archive_member_name(&mut archive, "trips.txt")
        .context("missing trips.txt in GTFS archive")?;
    let trips = archive
        .by_name(&trips_entry)
        .context("missing trips.txt in GTFS archive")?;
    let mut reader = ReaderBuilder::new().trim(Trim::All).from_reader(trips);
    let mut descriptors = HashMap::new();
    for row in reader.deserialize::<GtfsTripRow>() {
        let row = row.context("failed to parse GTFS trip")?;
        let Some(route_type) = route_types.get(&row.route_id).copied() else {
            continue;
        };
        descriptors.insert(
            row.trip_id,
            GtfsServiceTripDescriptor {
                route_id: row.route_id,
                route_type,
                service_id: row.service_id.and_then(|value| non_empty(Some(&value))),
                trip_headsign: row.trip_headsign.and_then(|value| non_empty(Some(&value))),
            },
        );
    }
    Ok(descriptors)
}

fn load_service_calendar_summaries_from_gtfs(
    gtfs_path: &Path,
) -> Result<HashMap<String, GtfsServiceCalendarSummary>> {
    let file =
        File::open(gtfs_path).with_context(|| format!("failed to open {}", gtfs_path.display()))?;
    let mut archive = ZipArchive::new(file).context("failed to open GTFS archive")?;
    let calendar_entry = resolve_gtfs_archive_member_name(&mut archive, "calendar.txt");
    let calendar_dates_entry = resolve_gtfs_archive_member_name(&mut archive, "calendar_dates.txt");
    let mut days = HashMap::<String, BTreeSet<i32>>::new();
    if let Some(entry) = calendar_entry {
        let member = archive
            .by_name(&entry)
            .context("missing calendar.txt in GTFS archive")?;
        expand_gtfs_calendar(member, &mut days, max_gtfs_calendar_service_days()?)?;
    }
    if let Some(entry) = calendar_dates_entry {
        let member = archive
            .by_name(&entry)
            .context("missing calendar_dates.txt in GTFS archive")?;
        apply_gtfs_calendar_dates(member, &mut days)?;
    }
    Ok(days
        .into_iter()
        .filter(|(_, set)| !set.is_empty())
        .map(|(service_id, set)| {
            let summary = GtfsServiceCalendarSummary {
                date_count: u32::try_from(set.len()).unwrap_or(u32::MAX),
                first_date: set.first().map(|day| format_gtfs_day(*day)),
                last_date: set.last().map(|day| format_gtfs_day(*day)),
            };
            (service_id, summary)
        })
        .collect())
}

/// Longest `calendar.txt` range expanded per service (guards hostile feeds).
const MAX_GTFS_CALENDAR_SPAN_DAYS: i32 = 366 * 20;

#[derive(Deserialize)]
struct GtfsCalendarRow {
    service_id: String,
    monday: String,
    tuesday: String,
    wednesday: String,
    thursday: String,
    friday: String,
    saturday: String,
    sunday: String,
    start_date: String,
    end_date: String,
}

fn expand_gtfs_calendar(
    reader: impl Read,
    days: &mut HashMap<String, BTreeSet<i32>>,
    max_total_days: u64,
) -> Result<()> {
    let mut reader = ReaderBuilder::new().trim(Trim::All).from_reader(reader);
    let mut expanded = 0u64;
    for row in reader.deserialize::<GtfsCalendarRow>() {
        let row = row.context("failed to parse GTFS calendar row")?;
        let service_id = row.service_id.trim();
        let (Some(start), Some(end)) = (
            parse_gtfs_day(&row.start_date),
            parse_gtfs_day(&row.end_date),
        ) else {
            continue;
        };
        if service_id.is_empty() || end < start || end - start > MAX_GTFS_CALENDAR_SPAN_DAYS {
            continue;
        }
        let mask = [
            row.monday,
            row.tuesday,
            row.wednesday,
            row.thursday,
            row.friday,
            row.saturday,
            row.sunday,
        ]
        .map(|flag| flag == "1");
        let set = days.entry(service_id.to_string()).or_default();
        for day in start..=end {
            // 1970-01-01 (day 0) was a Thursday; Monday is index 0.
            if mask[(day + 3).rem_euclid(7) as usize] {
                expanded += 1;
                if expanded > max_total_days {
                    bail!(
                        "calendar.txt expands to more than {max_total_days} service-days (service {service_id}); \
raise AETRAIN_MAX_CALENDAR_SERVICE_DAYS if this feed is legitimate"
                    );
                }
                set.insert(day);
            }
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct GtfsCalendarExceptionRow {
    service_id: String,
    date: String,
    #[serde(default)]
    exception_type: String,
}

fn apply_gtfs_calendar_dates(
    reader: impl Read,
    days: &mut HashMap<String, BTreeSet<i32>>,
) -> Result<()> {
    let mut reader = ReaderBuilder::new().trim(Trim::All).from_reader(reader);
    let mut removals = Vec::<(String, i32)>::new();
    for row in reader.deserialize::<GtfsCalendarExceptionRow>() {
        let row = row.context("failed to parse GTFS calendar date")?;
        let service_id = row.service_id.trim();
        let Some(day) = parse_gtfs_day(&row.date) else {
            continue;
        };
        if service_id.is_empty() {
            continue;
        }
        // A missing exception_type keeps the historical meaning: an added date.
        match row.exception_type.trim() {
            "2" => removals.push((service_id.to_string(), day)),
            _ => {
                days.entry(service_id.to_string()).or_default().insert(day);
            }
        }
    }
    // Removals apply after all additions so file order never matters.
    for (service_id, day) in removals {
        if let Some(set) = days.get_mut(&service_id) {
            set.remove(&day);
        }
    }
    Ok(())
}

/// Days since 1970-01-01 for a `YYYYMMDD` GTFS date.
fn parse_gtfs_day(text: &str) -> Option<i32> {
    let text = text.trim();
    if text.len() != 8 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year: i32 = text[..4].parse().ok()?;
    let month: i32 = text[4..6].parse().ok()?;
    let day: i32 = text[6..].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

fn format_gtfs_day(days: i32) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i32::from(month <= 2);
    format!("{year:04}{month:02}{day:02}")
}

fn service_pattern_mode_for_trip(
    gtfs_source_id: &str,
    route_id: &str,
    route_type: i16,
    route_short_name: Option<&str>,
    stops: &[RawServiceStop],
) -> Option<ServicePatternMode> {
    let contains_source_non_rail_stop = stops
        .iter()
        .any(|stop| is_source_non_rail_stop_id(gtfs_source_id, &stop.source_stop_id));
    if gtfs_source_id == "sncf-fr-gtfs" && (route_type == 3 || contains_source_non_rail_stop) {
        return Some(ServicePatternMode::ReplacementBus);
    }

    let route = GtfsRouteRow {
        route_id: route_id.to_string(),
        route_type,
        route_short_name: route_short_name.map(str::to_string),
    };
    is_supported_rail_route(&route, gtfs_source_id).then_some(ServicePatternMode::Rail)
}

/// Splits a rail trip at its rail-replacement road hops: the rail sections
/// stay rail patterns and each run of consecutive road hops becomes a
/// replacement-bus pattern, so the service record matches the rail graph
/// (which never gets an edge for a road hop). Every section keeps both stops
/// of its hops, so consecutive sections share their boundary station. Trips
/// without road hops, and non-rail trips, are returned unchanged.
fn split_trip_at_road_replacement_hops(
    mode: ServicePatternMode,
    stops: Vec<RawServiceStop>,
    road_replacement_hops: &BTreeSet<StationHop>,
) -> Vec<(ServicePatternMode, Vec<RawServiceStop>)> {
    let is_road_hop = |left: &RawServiceStop, right: &RawServiceStop| {
        road_replacement_hops.contains(&(left.station_key.clone(), right.station_key.clone()))
    };
    if mode != ServicePatternMode::Rail
        || road_replacement_hops.is_empty()
        || !stops.windows(2).any(|pair| is_road_hop(&pair[0], &pair[1]))
    {
        return vec![(mode, stops)];
    }

    let mut sections = Vec::<(ServicePatternMode, Vec<RawServiceStop>)>::new();
    for (index, stop) in stops.iter().enumerate() {
        let Some(previous) = index.checked_sub(1).map(|previous| &stops[previous]) else {
            continue;
        };
        let hop_mode = if is_road_hop(previous, stop) {
            ServicePatternMode::ReplacementBus
        } else {
            ServicePatternMode::Rail
        };
        match sections.last_mut() {
            Some((section_mode, section)) if *section_mode == hop_mode => {
                section.push(stop.clone());
            }
            _ => sections.push((hop_mode, vec![previous.clone(), stop.clone()])),
        }
    }
    sections
}

fn service_pattern_key(
    source_id: &str,
    route_id: &str,
    mode: &ServicePatternMode,
    stops: &[RawServiceStop],
) -> String {
    let stop_key = stops
        .iter()
        .map(|stop| stop.station_key.as_str())
        .collect::<Vec<_>>()
        .join(">");
    format!(
        "{source_id}|{route_id}|{}|{stop_key}",
        service_mode_label(mode)
    )
}

fn service_pattern_record(
    mut accumulator: ServicePatternAccumulator,
    calendar_summaries: &HashMap<String, GtfsServiceCalendarSummary>,
    representative_weekday: Option<&str>,
) -> Result<ServicePatternRecord> {
    accumulator.weekday_departure_minutes.sort_unstable();
    let route_meta = accumulator.route_meta.take().unwrap_or_default();
    let pattern_key = service_pattern_key(
        &accumulator.source_id,
        &accumulator.route_id,
        &accumulator.mode,
        &accumulator.stops,
    );
    let service_ids = accumulator.service_ids.into_iter().collect::<Vec<_>>();
    let (service_date_count, first_service_date, last_service_date) =
        summarize_pattern_calendar(&service_ids, calendar_summaries);
    let stops = accumulator
        .stops
        .iter()
        .enumerate()
        .map(|(index, stop)| {
            Ok(ServicePatternStopRecord {
                stop_index: index.min(u16::MAX as usize) as u16,
                stop_sequence: stop.stop_sequence,
                source_stop_id: stop.source_stop_id.clone(),
                station_key: stop.station_key.clone(),
                station_id: stop.station_id.clone(),
                city_id: stop.city_id.clone(),
                display_name: stop.display_name.clone(),
                lat_e5: scale_coord_e5(stop.location.lat())?,
                lon_e5: scale_coord_e5(stop.location.lon())?,
                arrival_seconds: stop.arrival_seconds,
                departure_seconds: stop.departure_seconds,
            })
        })
        .collect::<Result<Vec<_>>>()?;

    let (mapped_city_count, direct_journey_pair_count) = service_counts(&stops);
    Ok(ServicePatternRecord {
        pattern_id: format!(
            "service-{}-{}",
            slugify(&accumulator.source_id),
            stable_hash(&pattern_key)
        ),
        source_id: accumulator.source_id,
        route_id: accumulator.route_id,
        route_type: accumulator.route_type,
        replacement_bus: accumulator.mode == ServicePatternMode::ReplacementBus,
        mode: accumulator.mode,
        trip_count: accumulator.trip_ids.len().min(u32::MAX as usize) as u32,
        sample_trip_ids: accumulator.trip_ids.into_iter().take(5).collect(),
        service_ids,
        headsigns: accumulator.headsigns.into_iter().collect(),
        service_date_count,
        first_service_date,
        last_service_date,
        stop_count: stops.len().min(u16::MAX as usize) as u16,
        mapped_city_count,
        direct_journey_pair_count,
        stops,
        agency_name: route_meta.agency_name,
        route_short_name: route_meta.short_name,
        route_long_name: route_meta.long_name,
        representative_weekday: representative_weekday.map(str::to_string),
        weekday_departure_minutes: accumulator.weekday_departure_minutes,
    })
}

fn summarize_pattern_calendar(
    service_ids: &[String],
    calendar_summaries: &HashMap<String, GtfsServiceCalendarSummary>,
) -> (u32, Option<String>, Option<String>) {
    let mut service_date_count = 0u32;
    let mut first_service_date: Option<String> = None;
    let mut last_service_date: Option<String> = None;
    for service_id in service_ids {
        let Some(summary) = calendar_summaries.get(service_id) else {
            continue;
        };
        service_date_count = service_date_count.saturating_add(summary.date_count);
        if let Some(date) = summary.first_date.as_deref()
            && first_service_date
                .as_deref()
                .is_none_or(|existing| date < existing)
        {
            first_service_date = Some(date.to_string());
        }
        if let Some(date) = summary.last_date.as_deref()
            && last_service_date
                .as_deref()
                .is_none_or(|existing| date > existing)
        {
            last_service_date = Some(date.to_string());
        }
    }
    (service_date_count, first_service_date, last_service_date)
}

/// Count the same ordered stop pairs as the detailed service graph without
/// allocating every intermediate itinerary just to discard it. Each mapped
/// stop contributes all previous mapped stops except those in its own city.
pub(crate) fn service_counts(stops: &[ServicePatternStopRecord]) -> (u16, u32) {
    let mut frequencies = HashMap::<&CityId, usize>::new();
    let mut pairs = 0usize;
    for (prior, city) in stops
        .iter()
        .filter_map(|stop| stop.city_id.as_ref())
        .enumerate()
    {
        let visits = frequencies.entry(city).or_default();
        pairs = pairs.saturating_add(prior - *visits);
        *visits += 1;
    }
    (
        frequencies.len().min(u16::MAX as usize) as u16,
        pairs.min(u32::MAX as usize) as u32,
    )
}

fn service_mode_label(mode: &ServicePatternMode) -> &'static str {
    match mode {
        ServicePatternMode::Rail => "rail",
        ServicePatternMode::ReplacementBus => "replacement_bus",
    }
}

fn csv_header_index(headers: &StringRecord, name: &str) -> Option<usize> {
    headers.iter().position(|header| header.trim() == name)
}

fn trim_ascii_bytes_to_str(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(trim_ascii_bytes(bytes)).ok()
}

fn trim_ascii_bytes(bytes: &[u8]) -> &[u8] {
    let mut start = 0usize;
    let mut end = bytes.len();
    while start < end && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    while end > start && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    &bytes[start..end]
}

fn build_override_lookup(
    overrides: &ManualOverrideRegistry,
) -> Result<HashMap<(String, String), OverrideBinding>> {
    let mut lookup = HashMap::<(String, String), OverrideBinding>::new();
    for override_entry in &overrides.city_overrides {
        for source_ref in &override_entry.source_refs {
            let key = (source_ref.source_id.clone(), source_ref.raw_id.clone());
            if let Some(existing) = lookup.get(&key) {
                if existing.target_city_id != override_entry.target_city_id {
                    anyhow::bail!(
                        "override conflict for {}:{} between {} and {}",
                        source_ref.source_id,
                        source_ref.raw_id,
                        existing.override_id,
                        override_entry.id
                    );
                }
                continue;
            }

            lookup.insert(
                key,
                OverrideBinding {
                    override_id: override_entry.id.clone(),
                    target_city_id: override_entry.target_city_id.clone(),
                },
            );
        }
    }
    Ok(lookup)
}

pub(crate) fn resolve_gtfs_archive_member_name(
    archive: &mut ZipArchive<File>,
    logical_name: &str,
) -> Option<String> {
    let suffix = format!("/{logical_name}");
    for index in 0..archive.len() {
        let Ok(entry) = archive.by_index(index) else {
            continue;
        };
        let entry_name = String::from_utf8_lossy(entry.name_raw()).into_owned();
        if entry_name == logical_name || entry_name.ends_with(&suffix) {
            return Some(entry_name);
        }
    }
    None
}

fn resolve_station_override(
    source_refs: &[SourceRef],
    override_lookup: &HashMap<(String, String), OverrideBinding>,
    station_key: &str,
) -> Result<Option<OverrideBinding>> {
    let mut resolved = None::<OverrideBinding>;
    for source_ref in source_refs {
        let key = (source_ref.source_id.clone(), source_ref.raw_id.clone());
        let Some(binding) = override_lookup.get(&key) else {
            continue;
        };

        if let Some(existing) = &resolved {
            if existing.target_city_id != binding.target_city_id {
                anyhow::bail!(
                    "station {} matched conflicting overrides {} and {}",
                    station_key,
                    existing.override_id,
                    binding.override_id
                );
            }
        } else {
            resolved = Some(binding.clone());
        }
    }

    Ok(resolved)
}

fn derive_gtfs_basic_city_stems(gtfs_stations: &[GtfsStationArea]) -> HashMap<String, String> {
    let usable_cut = |tokens: &[String], prefix_len: usize| {
        !is_elision_token(&tokens[prefix_len])
            && is_usable_city_name_prefix(&tokens[..prefix_len].join(" "))
    };
    let mut prefix_groups = HashMap::<String, Vec<(String, GeoPoint)>>::new();
    for station in gtfs_stations {
        let tokens = normalize_name(&gtfs_city_basis_name(&station.display_name))
            .split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>();
        for prefix_len in 1..tokens.len() {
            if !usable_cut(&tokens, prefix_len) {
                continue;
            }
            let prefix = tokens[..prefix_len].join(" ");
            prefix_groups
                .entry(prefix)
                .or_default()
                .push((station.station_key.clone(), station.location));
        }
    }

    let mut stems = HashMap::new();
    for station in gtfs_stations {
        let normalized = normalize_name(&gtfs_city_basis_name(&station.display_name));
        let tokens = normalized
            .split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>();
        let mut chosen = normalized.clone();

        for prefix_len in (1..tokens.len()).rev() {
            if !usable_cut(&tokens, prefix_len) {
                continue;
            }
            let prefix = tokens[..prefix_len].join(" ");
            let Some(matches) = prefix_groups.get(&prefix) else {
                continue;
            };
            if matches.iter().any(|(station_key, location)| {
                station_key != &station.station_key
                    && haversine_meters(*location, station.location)
                        <= GTFS_BASIC_STEM_DISTANCE_METERS
            }) {
                chosen = prefix;
                break;
            }
        }

        stems.insert(station.station_key.clone(), chosen);
    }

    stems
}

fn assign_gtfs_basic_cluster_keys(
    gtfs_stations: &[GtfsStationArea],
    stems: &HashMap<String, String>,
    country_code: &str,
) -> HashMap<String, String> {
    let mut grouped = BTreeMap::<String, Vec<&GtfsStationArea>>::new();
    for station in gtfs_stations {
        let stem = stems
            .get(&station.station_key)
            .cloned()
            .unwrap_or_else(|| normalize_name(&gtfs_city_basis_name(&station.display_name)));
        grouped.entry(stem).or_default().push(station);
    }

    let mut assignments = HashMap::new();
    for (stem, mut stations) in grouped {
        stations.sort_by(|left, right| {
            left.location
                .lat()
                .partial_cmp(&right.location.lat())
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    left.location
                        .lon()
                        .partial_cmp(&right.location.lon())
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| left.station_key.cmp(&right.station_key))
        });

        let mut cluster_centers = Vec::<GeoPoint>::new();
        for station in stations {
            let cluster_index = cluster_centers
                .iter()
                .position(|center| {
                    haversine_meters(*center, station.location) <= GTFS_BASIC_STEM_DISTANCE_METERS
                })
                .unwrap_or_else(|| {
                    cluster_centers.push(station.location);
                    cluster_centers.len() - 1
                });
            assignments.insert(
                station.station_key.clone(),
                format!(
                    "gtfs-basic-{}-{}-{}",
                    country_code.to_ascii_lowercase(),
                    slugify(&stem),
                    cluster_index
                ),
            );
        }
    }

    assignments
}

fn choose_nearest_reference<'a>(
    references: &[&'a ReferenceStation],
    station_location: GeoPoint,
) -> Option<&'a ReferenceStation> {
    references.iter().copied().min_by(|left, right| {
        haversine_meters(left.location, station_location)
            .partial_cmp(&haversine_meters(right.location, station_location))
            .unwrap_or(std::cmp::Ordering::Equal)
    })
}

fn choose_name_match<'a>(
    references: &[&'a ReferenceStation],
    station_location: GeoPoint,
) -> Option<&'a ReferenceStation> {
    let best = choose_nearest_reference(references, station_location)?;
    let distance = haversine_meters(best.location, station_location);
    (distance <= NAME_MATCH_DISTANCE_METERS).then_some(best)
}

fn station_reference_segment_priority(segment_drg: &str) -> u8 {
    match segment_drg.trim().to_ascii_uppercase().as_str() {
        "A" => 4,
        "B" => 3,
        "C" => 2,
        "D" => 1,
        _ => 1,
    }
}

fn record_display_name_priority(priorities: &mut HashMap<String, u8>, name: &str, priority: u8) {
    priorities
        .entry(name.to_string())
        .and_modify(|existing| *existing = (*existing).max(priority))
        .or_insert(priority);
}

fn merge_display_name_priorities(target: &mut HashMap<String, u8>, source: HashMap<String, u8>) {
    for (name, priority) in source {
        record_display_name_priority(target, &name, priority);
    }
}

fn record_preferred_display_name(cluster: &mut CityCluster, name: &str, priority: u8) {
    if priority == 0 {
        return;
    }
    let candidate = cleaned_city_name_candidate(name);
    if normalize_name(&candidate).is_empty() {
        return;
    }

    let should_replace = priority > cluster.preferred_display_name_priority
        || (priority == cluster.preferred_display_name_priority
            && cluster
                .preferred_display_name
                .as_ref()
                .map(|existing| {
                    city_name_candidate_quality(&candidate) > city_name_candidate_quality(existing)
                })
                .unwrap_or(true));

    if should_replace {
        cluster.preferred_display_name = Some(candidate);
        cluster.preferred_display_name_priority = priority;
    }
}

fn merge_preferred_display_name(target: &mut CityCluster, source: &CityCluster) {
    if let Some(display_name) = &source.preferred_display_name {
        record_preferred_display_name(target, display_name, source.preferred_display_name_priority);
    }
}

fn derive_city_display_name_for_cluster(cluster: &CityCluster) -> String {
    if cluster.preferred_display_name_priority > 0
        && let Some(display_name) = &cluster.preferred_display_name
    {
        return display_name.clone();
    }

    let highest_priority = cluster
        .display_name_priorities
        .values()
        .copied()
        .max()
        .unwrap_or(0);
    if highest_priority > 0 {
        let preferred_names = cluster
            .display_names
            .iter()
            .filter(|name| {
                cluster
                    .display_name_priorities
                    .get(*name)
                    .copied()
                    .unwrap_or(0)
                    == highest_priority
            })
            .cloned()
            .collect::<Vec<_>>();
        if !preferred_names.is_empty() {
            return derive_city_display_name(&preferred_names);
        }
    }

    derive_city_display_name(&cluster.display_names)
}

fn derive_city_display_name(names: &[String]) -> String {
    if names.len() == 1 {
        return cleaned_city_name_candidate(&names[0]);
    }

    let tokenized = names
        .iter()
        .map(|name| {
            normalize_name(name)
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let min_len = tokenized.iter().map(Vec::len).min().unwrap_or(0);
    let mut common = Vec::<String>::new();

    for index in 0..min_len {
        let token = &tokenized[0][index];
        if tokenized.iter().all(|tokens| tokens[index] == *token) {
            common.push(token.clone());
        } else {
            break;
        }
    }

    if !common.is_empty() && is_usable_city_name_prefix(&common.join(" ")) {
        return cleaned_city_name_candidate(&title_case(&common.join(" ")));
    }

    let mut prefix_counts = HashMap::<String, usize>::new();
    for tokens in &tokenized {
        for prefix_len in 1..tokens.len() {
            let prefix = tokens[..prefix_len].join(" ");
            *prefix_counts.entry(prefix).or_default() += 1;
        }
    }

    if let Some((prefix, _)) = prefix_counts
        .into_iter()
        .filter(|(_, count)| *count >= 2)
        .filter(|(prefix, _)| is_usable_city_name_prefix(prefix))
        .max_by(|left, right| {
            left.1
                .cmp(&right.1)
                .then_with(|| {
                    left.0
                        .split_whitespace()
                        .count()
                        .cmp(&right.0.split_whitespace().count())
                })
                .then_with(|| right.0.len().cmp(&left.0.len()))
        })
    {
        return cleaned_city_name_candidate(&title_case(&prefix));
    }

    let mut candidate_counts = HashMap::<String, usize>::new();
    for name in names {
        let candidate = cleaned_city_name_candidate(name);
        *candidate_counts.entry(candidate).or_default() += 1;
    }

    if let Some((candidate, _)) = candidate_counts
        .into_iter()
        .filter(|(candidate, _)| !normalize_name(candidate).is_empty())
        .max_by(|left, right| {
            left.1
                .cmp(&right.1)
                .then_with(|| {
                    city_name_candidate_quality(&left.0).cmp(&city_name_candidate_quality(&right.0))
                })
                .then_with(|| right.0.len().cmp(&left.0.len()))
        })
    {
        return candidate;
    }

    "Unknown".to_string()
}

/// Applies the eligibility resolution (merge/drop/rename of demoted clusters)
/// shared by the reference-based and GTFS-only station normalizers.
fn apply_cluster_eligibility_resolution(
    clusters: &mut BTreeMap<String, CityCluster>,
    pending_stations: &mut Vec<PendingStation>,
    gtfs_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> Result<CityEligibilityResolution> {
    let eligibility_resolution =
        resolve_gtfs_basic_ineligible_clusters(clusters, gtfs_source_id, issues);
    if !eligibility_resolution.remap.is_empty() {
        for station in &mut *pending_stations {
            if let Some(parent_cluster_key) = eligibility_resolution.remap.get(&station.cluster_key)
            {
                station.cluster_key = parent_cluster_key.clone();
            }
        }

        let mut merged_children = HashSet::new();
        for (child_cluster_key, parent_cluster_key) in &eligibility_resolution.remap {
            if child_cluster_key == parent_cluster_key {
                continue;
            }
            let Some(child_cluster) = clusters.get(child_cluster_key).cloned() else {
                continue;
            };
            let parent_cluster = clusters.get_mut(parent_cluster_key).with_context(|| {
                format!(
                    "demoted GTFS-basic cluster {child_cluster_key} resolved to missing parent cluster {parent_cluster_key} (source {gtfs_source_id})"
                )
            })?;
            merge_preferred_display_name(parent_cluster, &child_cluster);
            parent_cluster
                .station_keys
                .extend(child_cluster.station_keys);
            parent_cluster.station_ids.extend(child_cluster.station_ids);
            parent_cluster
                .display_names
                .extend(child_cluster.display_names);
            merge_display_name_priorities(
                &mut parent_cluster.display_name_priorities,
                child_cluster.display_name_priorities,
            );
            parent_cluster.aliases.extend(child_cluster.aliases);
            parent_cluster.lat_sum += child_cluster.lat_sum;
            parent_cluster.lon_sum += child_cluster.lon_sum;
            parent_cluster.count += child_cluster.count;
            merged_children.insert(child_cluster_key.clone());
        }
        for child_cluster_key in merged_children {
            clusters.remove(&child_cluster_key);
        }
    }

    if !eligibility_resolution.drop_cluster_keys.is_empty() {
        pending_stations.retain(|station| {
            !eligibility_resolution
                .drop_cluster_keys
                .contains(&station.cluster_key)
        });
        for cluster_key in &eligibility_resolution.drop_cluster_keys {
            clusters.remove(cluster_key);
        }
    }

    for (cluster_key, display_name) in &eligibility_resolution.rename_display_name {
        let Some(cluster) = clusters.get_mut(cluster_key) else {
            continue;
        };
        for existing_name in &cluster.display_names {
            cluster.aliases.insert(existing_name.clone());
        }
        cluster.display_names = vec![display_name.clone()];
        cluster.display_name_priorities.clear();
        record_display_name_priority(&mut cluster.display_name_priorities, display_name, u8::MAX);
        record_preferred_display_name(cluster, display_name, u8::MAX);
        cluster.aliases.insert(display_name.clone());
    }

    Ok(eligibility_resolution)
}

struct ClusterCities {
    cities: Vec<City>,
    aliases: Vec<AliasRecord>,
    city_id_by_cluster: HashMap<String, CityId>,
    station_key_to_city: HashMap<String, CityId>,
}

/// Records which cluster owns a city ID and fails if a second, different
/// cluster key maps to the same ID (hash collision or slug/INSEE clash), so
/// two cities are never merged silently. Manual-override IDs are exempt from
/// manual-vs-manual comparisons because overrides may intentionally target
/// the same city.
fn register_city_id(
    owners: &mut BTreeMap<String, (String, bool)>,
    city_id: &CityId,
    cluster_key: &str,
    minted: bool,
) -> Result<()> {
    match owners.get(city_id.as_str()) {
        Some((existing_key, existing_minted)) if existing_key != cluster_key => {
            if *existing_minted || minted {
                let (first, second) = if existing_key.as_str() <= cluster_key {
                    (existing_key.as_str(), cluster_key)
                } else {
                    (cluster_key, existing_key.as_str())
                };
                bail!(
                    "city id collision: cluster keys {first:?} and {second:?} both map to city id {}",
                    city_id.as_str()
                );
            }
        }
        Some(_) => {}
        None => {
            owners.insert(
                city_id.as_str().to_string(),
                (cluster_key.to_string(), minted),
            );
        }
    }
    Ok(())
}

/// Builds cities and aliases from clusters, shared by both station normalizers.
/// `mint_city_id` produces the ID for clusters without a manual override.
fn build_cities_from_clusters(
    clusters: &BTreeMap<String, CityCluster>,
    mint_city_id: impl Fn(&str, &str, &CityCluster) -> String,
) -> Result<ClusterCities> {
    let mut cities = Vec::new();
    let mut city_id_owners = BTreeMap::<String, (String, bool)>::new();
    let mut city_id_by_cluster = HashMap::new();
    let mut station_key_to_city = HashMap::new();
    let mut aliases = Vec::new();
    let mut alias_keys = HashSet::new();

    for (cluster_key, cluster) in clusters {
        let display_name = derive_city_display_name_for_cluster(cluster);
        let slug = slugify(&display_name);
        let city_id = if let Some(manual_city_id) = &cluster.manual_city_id {
            manual_city_id.clone()
        } else {
            CityId::new(mint_city_id(cluster_key, &slug, cluster))
                .context("failed to build stable city id")?
        };
        register_city_id(
            &mut city_id_owners,
            &city_id,
            cluster_key,
            cluster.manual_city_id.is_none(),
        )?;
        let location = derived_point(
            cluster.lat_sum / cluster.count as f64,
            cluster.lon_sum / cluster.count as f64,
        );

        let mut station_ids = cluster.station_ids.clone();
        station_ids.sort();
        station_ids.dedup();

        let mut city_aliases = cluster
            .aliases
            .iter()
            .filter(|alias| normalize_name(alias) != normalize_name(&display_name))
            .cloned()
            .collect::<Vec<_>>();
        city_aliases.sort();

        for alias in &city_aliases {
            let alias_key = normalize_name(alias);
            if alias_keys.insert((alias_key.clone(), city_id.clone())) {
                aliases.push(AliasRecord {
                    alias: alias_key,
                    city_id: city_id.clone(),
                });
            }
        }

        if alias_keys.insert((normalize_name(&display_name), city_id.clone())) {
            aliases.push(AliasRecord {
                alias: normalize_name(&display_name),
                city_id: city_id.clone(),
            });
        }

        for station_key in &cluster.station_keys {
            station_key_to_city.insert(station_key.clone(), city_id.clone());
        }
        city_id_by_cluster.insert(cluster_key.clone(), city_id.clone());
        cities.push(City {
            city_id,
            slug,
            display_name,
            country_code: cluster.country_code.clone(),
            location,
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids,
            aliases: city_aliases,
        });
    }

    cities.sort_by(|left, right| left.city_id.cmp(&right.city_id));
    aliases.sort_by(|left, right| {
        left.alias
            .cmp(&right.alias)
            .then_with(|| left.city_id.cmp(&right.city_id))
    });

    Ok(ClusterCities {
        cities,
        aliases,
        city_id_by_cluster,
        station_key_to_city,
    })
}

/// Turns pending stations into final stations plus their mapping records.
fn build_stations_from_pending(
    pending_stations: Vec<PendingStation>,
    city_id_by_cluster: &HashMap<String, CityId>,
    operators: &[String],
) -> Result<(Vec<Station>, StationMappingReport)> {
    let mut station_mappings = Vec::<StationMappingRecord>::new();
    let mut stations = pending_stations
        .into_iter()
        .map(|station| -> Result<Station> {
            let city_id = city_id_by_cluster
                .get(&station.cluster_key)
                .with_context(|| {
                    format!(
                        "station {} (key {}) references cluster {:?} that did not resolve to a city",
                        station.station_id.as_str(),
                        station.station_key,
                        station.cluster_key
                    )
                })?
                .clone();
            station_mappings.push(StationMappingRecord {
                station_key: station.station_key.clone(),
                station_id: station.station_id.clone(),
                city_id: city_id.clone(),
                city_cluster_key: station.cluster_key.clone(),
                station_display_name: station.display_name.clone(),
                mapping_strategy: station.mapping_strategy.clone(),
                confidence: station.confidence,
                matched_reference_id: station.matched_reference_id.clone(),
                matched_reference_name: station.matched_reference_name.clone(),
                override_id: station.override_id.clone(),
                source_refs: station.source_refs.clone(),
            });
            Ok(Station {
                station_id: station.station_id,
                city_id,
                display_name: station.display_name,
                location: station.location,
                rail_anchor_location: None,
                station_kind: aetrain_domain::StationKind::MainlineRail,
                station_scope: aetrain_domain::StationScope::CustomerStation,
                station_complex_id: None,
                wikidata_qid: None,
                uic_code: station.uic_code,
                aliases: Vec::new(),
                operators: operators.to_vec(),
                networks: Vec::new(),
                prominence: None,
                source_refs: station.source_refs,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    stations.sort_by(|left, right| left.station_id.cmp(&right.station_id));
    station_mappings.sort_by(|left, right| left.station_id.cmp(&right.station_id));
    Ok((
        stations,
        StationMappingReport {
            records: station_mappings,
        },
    ))
}

/// Sets each station's operators to the GTFS agencies of the rail patterns
/// that call there, most trips first. Every GTFS-basic station used to be
/// stamped with a hard-coded `SNCF`, which mislabelled all non-French
/// stations. Stations without an agency-attributed rail pattern get none.
fn assign_station_operators(stations: &mut [Station], patterns: &[ServicePatternRecord]) {
    let mut trips_by_station = HashMap::<&str, HashMap<&str, u64>>::new();
    for pattern in patterns {
        if pattern.replacement_bus || pattern.mode != ServicePatternMode::Rail {
            continue;
        }
        let Some(agency) = pattern
            .agency_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        let mut seen = HashSet::new();
        for stop in &pattern.stops {
            let Some(station_id) = stop.station_id.as_ref() else {
                continue;
            };
            if seen.insert(station_id.as_str()) {
                *trips_by_station
                    .entry(station_id.as_str())
                    .or_default()
                    .entry(agency)
                    .or_default() += u64::from(pattern.trip_count.max(1));
            }
        }
    }
    for station in stations {
        let mut operators = trips_by_station
            .get(station.station_id.as_str())
            .map(|weights| {
                weights
                    .iter()
                    .map(|(name, weight)| (*name, *weight))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        operators.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(right.0)));
        station.operators = operators
            .into_iter()
            .map(|(name, _)| name.to_string())
            .collect();
    }
}

fn resolve_gtfs_basic_ineligible_clusters(
    clusters: &BTreeMap<String, CityCluster>,
    source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> CityEligibilityResolution {
    let cluster_details = clusters
        .iter()
        .map(|(cluster_key, cluster)| {
            let display_name = derive_city_display_name(&cluster.display_names);
            let location = derived_point(
                cluster.lat_sum / cluster.count as f64,
                cluster.lon_sum / cluster.count as f64,
            );
            let eligibility = if cluster.manual_city_id.is_some() {
                CityEligibility::Eligible
            } else {
                classify_gtfs_basic_city_eligibility(&display_name)
            };
            (
                cluster_key.clone(),
                display_name,
                location,
                eligibility,
                cluster.station_ids.len(),
            )
        })
        .collect::<Vec<_>>();

    let mut resolutions = CityEligibilityResolution::default();
    for (cluster_key, display_name, location, eligibility, station_count) in &cluster_details {
        let (tag, label, derived_parent_key, parent_cluster_key) = match eligibility {
            CityEligibility::Eligible => continue,
            CityEligibility::StationOnlyFeedStopLabel => {
                ("station_only_feed_stop_label", "station-only", None, None)
            }
            CityEligibility::UrbanInterchangeOrHub { parent_key } => (
                "urban_interchange_or_hub",
                "urban interchange",
                parent_key.clone(),
                resolve_gtfs_basic_urban_parent_cluster_key(
                    cluster_key,
                    parent_key.as_deref(),
                    *location,
                    &cluster_details,
                ),
            ),
            CityEligibility::RouteLikeLocalStop { parent_key } => (
                "route_like_local_stop",
                "route-like",
                parent_key.clone(),
                parent_key.as_deref().and_then(|key| {
                    resolve_gtfs_basic_parent_cluster_key(
                        cluster_key,
                        key,
                        *location,
                        &cluster_details,
                    )
                }),
            ),
        };

        let (resolution, severity, message) = if let Some(parent) = &parent_cluster_key {
            resolutions
                .remap
                .insert(cluster_key.clone(), parent.clone());
            let parent_display_name = cluster_details
                .iter()
                .find(|(key, ..)| key == parent)
                .map(|(_, name, ..)| name)
                .unwrap_or(parent);
            (
                RejectedCityCandidateResolution::DemotedToParentCity,
                IssueSeverity::Info,
                format!(
                    "demoted GTFS-basic {label} cluster {display_name} into parent city {parent_display_name}"
                ),
            )
        } else if matches!(eligibility, CityEligibility::StationOnlyFeedStopLabel) {
            resolutions.drop_cluster_keys.insert(cluster_key.clone());
            (
                RejectedCityCandidateResolution::UnresolvedStationOnly,
                IssueSeverity::Warning,
                format!(
                    "GTFS-basic cluster {display_name} remains {label} because no authoritative parent-city match exists"
                ),
            )
        } else {
            // Unmatched urban hubs need a usable city name. Route-like stops
            // remain visible as reference gaps even without a derived name.
            let urban = matches!(eligibility, CityEligibility::UrbanInterchangeOrHub { .. });
            let fallback = if urban {
                derived_parent_key
                    .as_deref()
                    .and_then(derived_fallback_urban_city_display_name)
            } else {
                derived_parent_key
                    .as_deref()
                    .and_then(derived_parent_display_name_from_key)
            };
            if let Some(name) = fallback {
                resolutions
                    .rename_display_name
                    .insert(cluster_key.clone(), name);
            } else if urban {
                resolutions.drop_cluster_keys.insert(cluster_key.clone());
            }
            (
                if urban {
                    RejectedCityCandidateResolution::UnresolvedStationOnly
                } else {
                    RejectedCityCandidateResolution::UnresolvedReferenceGap
                },
                IssueSeverity::Warning,
                format!(
                    "GTFS-basic {label} cluster {display_name} has no deterministic parent-city match"
                ),
            )
        };

        resolutions
            .report
            .records
            .push(RejectedCityCandidateRecord {
                cluster_key: cluster_key.clone(),
                display_name: display_name.clone(),
                country_code: clusters[cluster_key].country_code.clone(),
                station_count: *station_count,
                eligibility: tag.to_string(),
                resolution,
                derived_parent_key,
                parent_cluster_key,
            });
        issues.push(NormalizationIssue {
            severity,
            source_id: source_id.to_string(),
            entity_ref: cluster_key.clone(),
            message,
        });
    }

    resolutions
}

fn classify_gtfs_basic_city_eligibility(display_name: &str) -> CityEligibility {
    let normalized = normalize_name(display_name);
    let tokens = normalized.split_whitespace().collect::<Vec<_>>();
    let first_token = tokens.first().copied().unwrap_or_default();
    let is_station_only_bus_label = normalized == "bus"
        || normalized == "busbahnhof"
        || normalized.starts_with("bus ")
        || normalized.starts_with("bussteige ")
        || first_token.strip_prefix("bus").is_some_and(|suffix| {
            !suffix.is_empty() && suffix.chars().all(|ch| ch.is_ascii_digit())
        });
    if is_station_only_bus_label
        || (normalized.chars().all(|ch| ch.is_ascii_alphanumeric())
            && normalized.chars().any(|ch| ch.is_ascii_digit())
            && normalized.split_whitespace().count() <= 2)
    {
        return CityEligibility::StationOnlyFeedStopLabel;
    }
    if is_gtfs_basic_urban_interchange_name(&normalized) {
        return CityEligibility::UrbanInterchangeOrHub {
            parent_key: gtfs_basic_urban_parent_key(display_name),
        };
    }
    if normalized.chars().any(|ch| ch.is_ascii_digit()) {
        return CityEligibility::RouteLikeLocalStop {
            parent_key: gtfs_basic_route_like_parent_key(display_name),
        };
    }
    CityEligibility::Eligible
}

fn is_gtfs_basic_urban_interchange_name(normalized: &str) -> bool {
    normalized.ends_with(" u")
        || normalized == "s u"
        || normalized.starts_with("s u ")
        || normalized.contains(" s u")
        || normalized.ends_with(" zob")
        || normalized.contains(" busbahnhof")
        || normalized.ends_with(" u tram")
}

fn resolve_gtfs_basic_parent_cluster_key(
    child_cluster_key: &str,
    parent_key: &str,
    child_location: GeoPoint,
    cluster_details: &[(String, String, GeoPoint, CityEligibility, usize)],
) -> Option<String> {
    let mut candidates = cluster_details
        .iter()
        .filter(|(cluster_key, _, _, eligibility, _)| {
            cluster_key != child_cluster_key && *eligibility == CityEligibility::Eligible
        })
        .filter_map(|(cluster_key, display_name, location, _, station_count)| {
            let comparable = comparable_gtfs_basic_place_key(display_name);
            if comparable != parent_key {
                return None;
            }
            let distance = haversine_meters(*location, child_location);
            (distance <= GTFS_BASIC_ROUTE_LIKE_PARENT_MAX_DISTANCE_METERS).then_some((
                cluster_key,
                display_name,
                distance,
                *station_count,
            ))
        })
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by(|left, right| {
        right
            .3
            .cmp(&left.3)
            .then_with(|| left.2.total_cmp(&right.2))
            .then_with(|| left.1.cmp(right.1))
            .then_with(|| left.0.cmp(right.0))
    });
    if candidates.len() >= 2
        && candidates[0].3 == candidates[1].3
        && (candidates[0].2 - candidates[1].2).abs() < 1.0
    {
        return None;
    }
    Some(candidates[0].0.clone())
}

fn resolve_gtfs_basic_urban_parent_cluster_key(
    child_cluster_key: &str,
    parent_key: Option<&str>,
    child_location: GeoPoint,
    cluster_details: &[(String, String, GeoPoint, CityEligibility, usize)],
) -> Option<String> {
    if let Some(parent_key) = parent_key {
        let mut exact_candidates = cluster_details
            .iter()
            .filter(|(cluster_key, _, _, eligibility, _)| {
                cluster_key != child_cluster_key && *eligibility == CityEligibility::Eligible
            })
            .filter_map(|(cluster_key, display_name, location, _, station_count)| {
                let comparable = comparable_gtfs_basic_place_key(display_name);
                if comparable != parent_key {
                    return None;
                }
                let distance = haversine_meters(*location, child_location);
                (distance <= GTFS_BASIC_URBAN_PARENT_MAX_DISTANCE_METERS).then_some((
                    cluster_key,
                    display_name,
                    distance,
                    *station_count,
                ))
            })
            .collect::<Vec<_>>();
        exact_candidates.sort_by(|left, right| {
            right
                .3
                .cmp(&left.3)
                .then_with(|| left.2.total_cmp(&right.2))
                .then_with(|| left.1.cmp(right.1))
                .then_with(|| left.0.cmp(right.0))
        });
        if exact_candidates.len() >= 2
            && exact_candidates[0].3 == exact_candidates[1].3
            && (exact_candidates[0].2 - exact_candidates[1].2).abs() < 1.0
        {
            return None;
        }
        if let Some(candidate) = exact_candidates.first() {
            return Some(candidate.0.clone());
        }
    }

    let mut nearby_candidates = cluster_details
        .iter()
        .filter(|(cluster_key, _, _, eligibility, _)| {
            cluster_key != child_cluster_key && *eligibility == CityEligibility::Eligible
        })
        .filter_map(|(cluster_key, display_name, location, _, station_count)| {
            let distance = haversine_meters(*location, child_location);
            let comparable = comparable_gtfs_basic_place_key(display_name);
            (*station_count >= 10
                && distance <= GTFS_BASIC_URBAN_NEARBY_FALLBACK_MAX_DISTANCE_METERS
                && is_usable_city_name_prefix(&comparable))
            .then_some((cluster_key, display_name, distance, *station_count))
        })
        .collect::<Vec<_>>();
    nearby_candidates.sort_by(|left, right| {
        right
            .3
            .cmp(&left.3)
            .then_with(|| left.2.total_cmp(&right.2))
            .then_with(|| left.1.cmp(right.1))
            .then_with(|| left.0.cmp(right.0))
    });
    if nearby_candidates.len() >= 2
        && nearby_candidates[0].3 == nearby_candidates[1].3
        && (nearby_candidates[0].2 - nearby_candidates[1].2).abs() < 250.0
    {
        return None;
    }
    nearby_candidates
        .first()
        .map(|candidate| candidate.0.clone())
}

fn derived_parent_display_name_from_key(parent_key: &str) -> Option<String> {
    let normalized = normalize_name(parent_key);
    if normalized.is_empty() || !is_usable_city_name_prefix(&normalized) {
        return None;
    }
    Some(title_case(&normalized))
}

fn derived_fallback_urban_city_display_name(parent_key: &str) -> Option<String> {
    let normalized = normalize_name(parent_key);
    let tokens = normalized.split_whitespace().collect::<Vec<_>>();
    if tokens.is_empty() || !is_usable_city_name_prefix(&normalized) {
        return None;
    }

    let looks_like_stop_fragment = tokens.len() == 1
        && (tokens[0].ends_with("str")
            || tokens[0].ends_with("strasse")
            || tokens[0].ends_with("platz")
            || tokens[0].ends_with("tor")
            || tokens[0].ends_with("campus")
            || tokens[0].ends_with("brucke")
            || tokens[0].ends_with("bruecke"));
    if looks_like_stop_fragment {
        return None;
    }

    Some(title_case(&normalized))
}

/// Words that join the parts of a place name ("Château-d'Oex", "Neustadt an
/// der Aisch", "Neustift b Passau"). A city name never ends on one: cutting
/// "Château-d'Oex" and "Château-d'Hauteville" at "chateau d" made a city
/// called "Chateau D".
const PLACE_NAME_CONNECTOR_TOKENS: &[&str] = &[
    "a", "am", "an", "au", "aux", "b", "bei", "bij", "d", "da", "das", "de", "dei", "del", "della",
    "delle", "der", "des", "di", "do", "dos", "du", "en", "et", "i", "im", "in", "l", "la", "le",
    "les", "ob", "op", "sous", "sur", "und", "van", "y",
];

/// Elision markers: the token after them belongs to the same name part, so a
/// prefix may not stop right before them ("chateau" | "d oex").
fn is_elision_token(token: &str) -> bool {
    matches!(token, "d" | "l")
}

/// The name a GTFS station contributes to its city's name and stem.
///
/// DELFI prefixes S-Bahn stops with the mode letter: "S Potsdam Hauptbahnhof",
/// and names Berlin's "S Spandau Bhf (Berlin)". The letter carries no place
/// identity (it made cities named "S" and "S Potsdam"); the trailing
/// parenthesis of such a stop is its city ("Berlin Spandau Bhf"). "S+U" / "S U"
/// stops are left as they are: the urban-interchange eligibility rules read
/// that marker to attach them to their parent city. Only an upper-case
/// standalone "S" counts, so "'s-Hertogenbosch" and "S-chanf" are left alone.
fn gtfs_city_basis_name(display_name: &str) -> String {
    let trimmed = display_name.trim();
    let Some(rest) = trimmed
        .split_once(char::is_whitespace)
        .filter(|(first, _)| *first == "S")
        .map(|(_, rest)| rest.trim())
    else {
        return trimmed.to_string();
    };
    if rest.is_empty() || rest.split_whitespace().next() == Some("U") {
        return trimmed.to_string();
    }
    if let Some(inner) = rest.strip_suffix(')')
        && let Some((head, city)) = inner.rsplit_once('(')
    {
        let (head, city) = (head.trim(), city.trim());
        if !head.is_empty() && !city.is_empty() {
            return format!("{city} {head}");
        }
    }
    rest.to_string()
}

fn is_usable_city_name_prefix(prefix: &str) -> bool {
    let tokens = prefix.split_whitespace().collect::<Vec<_>>();
    if tokens.is_empty() {
        return false;
    }
    if tokens.len() > 1
        && tokens
            .last()
            .is_some_and(|token| PLACE_NAME_CONNECTOR_TOKENS.contains(token))
    {
        return false;
    }

    if tokens.len() == 2 && tokens[0] == "s" && tokens[1] == "u" {
        return false;
    }

    if tokens.len() == 1 {
        return !matches!(
            tokens[0],
            "a" | "o"
                | "l"
                | "la"
                | "le"
                | "les"
                | "el"
                | "los"
                | "las"
                | "de"
                | "des"
                | "du"
                | "saint"
                | "st"
                | "san"
                | "sant"
                | "santa"
                | "santo"
                | "bad"
                | "bus"
        );
    }

    true
}

fn cleaned_city_name_candidate(name: &str) -> String {
    let mut tokens = normalize_name(name)
        .split_whitespace()
        .map(str::to_string)
        .collect::<Vec<_>>();

    loop {
        let trimmed = if tokens.ends_with(&["gare".to_string(), "centrale".to_string()])
            || tokens.ends_with(&["gare".to_string(), "central".to_string()])
            || tokens.ends_with(&["central".to_string(), "station".to_string()])
        {
            Some(tokens.len() - 2)
        } else if tokens.last().is_some_and(|token| {
            matches!(
                token.as_str(),
                "bahnhof" | "bahnhst" | "bhf" | "hbf" | "hb" | "hauptbahnhof" | "station" | "gare"
            )
        }) {
            Some(tokens.len() - 1)
        } else {
            None
        };

        let Some(new_len) = trimmed else {
            break;
        };
        if new_len == 0 {
            break;
        }
        tokens.truncate(new_len);
    }

    let cleaned = tokens.join(" ");
    if cleaned.is_empty() {
        "Unknown".to_string()
    } else {
        title_case(&cleaned)
    }
}

fn city_name_candidate_quality(candidate: &str) -> (u8, usize, usize) {
    let normalized = normalize_name(candidate);
    let token_count = normalized.split_whitespace().count();
    (
        u8::from(is_usable_city_name_prefix(&normalized)),
        token_count,
        normalized.len(),
    )
}

fn gtfs_basic_route_like_parent_key(display_name: &str) -> Option<String> {
    let normalized = normalize_name(display_name);
    let tokens = normalized.split_whitespace().collect::<Vec<_>>();
    if tokens.is_empty() {
        return None;
    }
    let marker_index = tokens
        .iter()
        .position(|token| {
            token.chars().any(|ch| ch.is_ascii_digit())
                || matches!(
                    *token,
                    "allee" | "avenue" | "chaussee" | "road" | "route" | "rue" | "strasse"
                )
        })
        .unwrap_or(tokens.len());
    let mut prefix = tokens[..marker_index].to_vec();
    while prefix.last().is_some_and(|token| {
        matches!(
            *token,
            "a" | "b" | "d" | "k" | "l" | "rd" | "rn" | "bahnhof" | "bahnhst" | "bhf" | "hbf"
        )
    }) {
        prefix.pop();
    }
    while prefix.last().is_some_and(|token| {
        matches!(
            *token,
            "abri" | "bourg" | "carrefour" | "centre" | "cte" | "inter"
        )
    }) {
        prefix.pop();
    }
    if prefix.is_empty() {
        return None;
    }
    Some(comparable_gtfs_basic_place_key(&prefix.join(" ")))
}

fn gtfs_basic_urban_parent_key(display_name: &str) -> Option<String> {
    let normalized = normalize_name(display_name);
    let mut tokens = normalized.split_whitespace().collect::<Vec<_>>();
    if tokens.len() >= 2 && tokens[0] == "s" && tokens[1] == "u" {
        tokens.drain(..2);
    } else if tokens.first().copied() == Some("u") {
        tokens.drain(..1);
    }
    while tokens.last().is_some_and(|token| {
        matches!(
            *token,
            "u" | "tram" | "zob" | "bahn" | "bf" | "bhf" | "hbf" | "bahnhof"
        )
    }) {
        tokens.pop();
    }
    while tokens.last().is_some_and(|token| matches!(*token, "s")) {
        tokens.pop();
    }
    if tokens.is_empty() {
        return None;
    }
    let raw = tokens.join(" ");
    let comparable = comparable_gtfs_basic_place_key(&raw);
    if comparable.is_empty() {
        Some(raw)
    } else {
        Some(comparable)
    }
}

fn comparable_gtfs_basic_place_key(value: &str) -> String {
    let mut tokens = normalize_name(value)
        .split_whitespace()
        .map(|token| match token {
            "st" => "saint".to_string(),
            "ste" => "sainte".to_string(),
            _ => token.to_string(),
        })
        .collect::<Vec<_>>();
    while tokens.last().is_some_and(|token| {
        matches!(
            token.as_str(),
            "bahnhof" | "bahnhst" | "bhf" | "hbf" | "hauptbahnhof" | "station" | "gare"
        )
    }) {
        tokens.pop();
    }
    tokens
        .into_iter()
        .filter(|token| {
            !matches!(
                token.as_str(),
                "a" | "b"
                    | "d"
                    | "de"
                    | "des"
                    | "du"
                    | "en"
                    | "k"
                    | "l"
                    | "la"
                    | "le"
                    | "les"
                    | "pres"
                    | "sur"
                    | "sous"
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_placeholder_station_name(name: &str) -> bool {
    let normalized = normalize_name(name);
    let tokens = normalized.split_whitespace().collect::<Vec<_>>();
    match tokens.as_slice() {
        ["bus"] | ["bahn"] => true,
        [token] if token.starts_with("bus") && token[3..].chars().all(|ch| ch.is_ascii_digit()) => {
            true
        }
        [first, second] if (*first == "bus" || *first == "bahn") && !second.is_empty() => true,
        _ => false,
    }
}

fn detect_duplicate_cities(
    cities: &[City],
    generated_at: &str,
    threshold_meters: u32,
) -> DuplicateCityReport {
    let mut by_name = BTreeMap::<String, Vec<&City>>::new();
    for city in cities {
        by_name
            .entry(normalize_name(&city.display_name))
            .or_default()
            .push(city);
    }

    let mut candidates = Vec::new();
    for (normalized_name, group) in by_name {
        if group.len() < 2 {
            continue;
        }
        for left_index in 0..group.len() {
            for right_index in (left_index + 1)..group.len() {
                let left = group[left_index];
                let right = group[right_index];
                // An unmeasurable distance is never within the duplicate threshold.
                let distance_meters =
                    try_round_u32(haversine_meters(left.location, right.location))
                        .unwrap_or(u32::MAX);
                if distance_meters <= threshold_meters {
                    candidates.push(DuplicateCityCandidate {
                        left_city_id: left.city_id.clone(),
                        left_display_name: left.display_name.clone(),
                        right_city_id: right.city_id.clone(),
                        right_display_name: right.display_name.clone(),
                        normalized_name: normalized_name.clone(),
                        distance_meters,
                    });
                }
            }
        }
    }

    DuplicateCityReport {
        generated_at: generated_at.to_string(),
        threshold_meters,
        candidates,
    }
}

fn parse_gtfs_time(input: &str) -> Option<u32> {
    let mut parts = input.split(':');
    let hours = parts.next()?.parse::<u32>().ok()?;
    let minutes = parts.next()?.parse::<u32>().ok()?;
    let seconds = parts.next()?.parse::<u32>().ok()?;
    Some(hours * 3600 + minutes * 60 + seconds)
}

fn parse_lat_lon_pair(input: &str) -> Result<GeoPoint> {
    let mut parts = input.split(',');
    let lat = parts
        .next()
        .context("missing latitude")?
        .trim()
        .parse::<f64>()
        .context("invalid latitude")?;
    let lon = parts
        .next()
        .context("missing longitude")?
        .trim()
        .parse::<f64>()
        .context("invalid longitude")?;
    validate_lat_lon(lat, lon)
}

fn normalize_header(header: &str) -> String {
    header
        .trim_start_matches('\u{feff}')
        .trim()
        .to_ascii_lowercase()
}

fn normalize_name(input: &str) -> String {
    let ascii = deunicode(input);
    let mut normalized = String::new();
    let mut last_was_space = false;
    for ch in ascii.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_alphanumeric() {
            normalized.push(ch);
            last_was_space = false;
        } else if !last_was_space {
            normalized.push(' ');
            last_was_space = true;
        }
    }
    normalized.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn slugify(input: &str) -> String {
    normalize_name(input).replace(' ', "-")
}

fn title_case(input: &str) -> String {
    input
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            let mut rebuilt = String::new();
            if let Some(first) = chars.next() {
                rebuilt.extend(first.to_uppercase());
            }
            rebuilt.push_str(chars.as_str());
            rebuilt
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn extract_digit_sequences(input: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut current = String::new();
    for ch in input.chars() {
        if ch.is_ascii_digit() {
            current.push(ch);
        } else if current.len() >= 7 {
            values.push(current.clone());
            current.clear();
        } else {
            current.clear();
        }
    }
    if current.len() >= 7 {
        values.push(current);
    }
    values.sort();
    values.dedup();
    values
}

/// Coordinate in thousandths of a degree for fallback keys. Station locations are
/// validated at ingestion, so the `None` branch is unreachable in practice.
fn milli_degrees_key(degrees: f64) -> String {
    try_round_i32(degrees * 1_000.0)
        .map_or_else(|| "invalid".to_string(), |value| value.to_string())
}

fn fallback_cluster_key(station: &GtfsStationArea) -> String {
    let base = slugify(&station.display_name);
    if let Some(uic) = &station.uic_code {
        format!("fallback-{base}-{uic}")
    } else {
        format!(
            "fallback-{base}-{}-{}",
            milli_degrees_key(station.location.lat()),
            milli_degrees_key(station.location.lon())
        )
    }
}

fn stable_station_id(source_id: &str, station: &GtfsStationArea) -> String {
    let source_slug = slugify(source_id);
    if let Some(uic) = &station.uic_code {
        format!("station-uic-{uic}")
    } else {
        format!(
            "station-{source_slug}-{}",
            stable_hash(&station.station_key)
        )
    }
}

fn stable_city_id(cluster_key: &str, slug: &str, code_insee: Option<&str>) -> String {
    if let Some(code_insee) = code_insee.filter(|value| !value.is_empty() && *value != "unknown") {
        format!("{slug}-fr-{code_insee}")
    } else {
        format!("{slug}-zz-{}", stable_hash(cluster_key))
    }
}

fn stable_city_id_with_country(
    cluster_key: &str,
    slug: &str,
    country_code: &str,
    code_insee: Option<&str>,
) -> String {
    if country_code.eq_ignore_ascii_case("FR") {
        return stable_city_id(cluster_key, slug, code_insee);
    }

    let country_slug = country_code.to_ascii_lowercase();
    format!("{slug}-{country_slug}-{}", stable_hash(cluster_key))
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

fn is_supported_rail_route_type(route_type: i16) -> bool {
    route_type == 2 || (100..=117).contains(&route_type)
}

fn is_supported_rail_route(route: &GtfsRouteRow, gtfs_source_id: &str) -> bool {
    let route_id = route.route_id.as_str();
    if gtfs_source_id == "de-delfi-gtfs" {
        if route_id.contains("|Bus|")
            || route_id.contains("|Tram")
            || route_id.contains("|U-Ba")
            || route_id.contains("|Faeh")
        {
            return false;
        }
        return match route.route_type {
            2 | 101 | 102 | 103 | 105 | 107 | 109 | 116 | 117 => true,
            // DELFI publishes most RB/RE lines as the generic railway types
            // 100/106 (the 2026-11 feed has ~900 such routes, e.g. RB40/RE99
            // through Dillenburg). A few regional bus lines are mis-tagged
            // with the same types, so reject the ones that look like buses.
            100 | 106 => !is_delfi_bus_like_railway_route(route),
            _ => false,
        };
    }
    is_supported_rail_route_type(route.route_type)
}

/// Bus lines that DELFI tags with a generic railway `route_type`: German
/// regional bus lines carry three-or-more digit numbers (`841`, `877`), and
/// regional-authority (`de:<verbund>:`) route ids with a purely numeric line
/// name (`de:rvv:20`) are buses too. Trains keep a letter prefix (`RB40`,
/// `RE99`, `S1`) or come from DELFI's numeric national route ids.
fn is_delfi_bus_like_railway_route(route: &GtfsRouteRow) -> bool {
    let Some(short_name) = route
        .route_short_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    else {
        return false;
    };
    if !short_name.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    short_name.len() >= 3 || route.route_id.starts_with("de:")
}

fn is_source_non_rail_stop_id(gtfs_source_id: &str, stop_id: &str) -> bool {
    match gtfs_source_id {
        "sncf-fr-gtfs" => is_sncf_coach_stop_id(stop_id),
        _ => false,
    }
}

fn is_sncf_coach_stop_id(stop_id: &str) -> bool {
    stop_id.trim().to_ascii_lowercase().contains("ocecar")
}

fn normalize_french_code_insee(input: &str) -> String {
    match input {
        "75101" | "75102" | "75103" | "75104" | "75105" | "75106" | "75107" | "75108" | "75109"
        | "75110" | "75111" | "75112" | "75113" | "75114" | "75115" | "75116" | "75117"
        | "75118" | "75119" | "75120" => "75056".to_string(),
        "69381" | "69382" | "69383" | "69384" | "69385" | "69386" | "69387" | "69388" | "69389" => {
            "69123".to_string()
        }
        "13201" | "13202" | "13203" | "13204" | "13205" | "13206" | "13207" | "13208" | "13209"
        | "13210" | "13211" | "13212" | "13213" | "13214" | "13215" | "13216" => {
            "13055".to_string()
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Network from GeoJSON line strings given as `[(lon, lat), ...]`.
    fn test_rail_network(lines: &[&[(f64, f64)]]) -> RailGeometryNetwork {
        let features = lines
            .iter()
            .map(|line| {
                let coordinates = line
                    .iter()
                    .map(|(lon, lat)| format!("[{lon},{lat}]"))
                    .collect::<Vec<_>>()
                    .join(",");
                format!(
                    r#"{{"type":"Feature","properties":{{"mnemo":"EXPLOITE"}},"geometry":{{"type":"LineString","coordinates":[{coordinates}]}}}}"#
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let path =
            crate::test_util::unique_temp_path("aetrain-tier-test").with_extension("geojson");
        fs::write(
            &path,
            format!(r#"{{"type":"FeatureCollection","features":[{features}]}}"#),
        )
        .expect("geojson should be written");
        let network = RailGeometryNetwork::load_sncf_rfn_geojson(&path).expect("network loads");
        let _ = fs::remove_file(path);
        network
    }

    struct TierFixture {
        from: GeoPoint,
        to: GeoPoint,
        stations: HashMap<String, GeoPoint>,
    }

    fn tier_fixture() -> TierFixture {
        let from = crate::test_util::point(46.0, 7.0);
        let to = crate::test_util::point(46.0, 7.2);
        TierFixture {
            from,
            to,
            stations: HashMap::from([("a".to_string(), from), ("b".to_string(), to)]),
        }
    }

    fn run_tiers(
        fixture: &TierFixture,
        shape: Option<&Vec<GeoPoint>>,
        primary: Option<RailGeometryTier<'_>>,
        fallback: Option<RailGeometryTier<'_>>,
    ) -> (Vec<GeoPoint>, EdgeGeometrySource, Vec<String>) {
        let mut primary = primary.map(|tier| RailGeometryRouter::new(tier, &fixture.stations));
        let mut fallback = fallback.map(|tier| RailGeometryRouter::new(tier, &fixture.stations));
        let mut ctx = EdgeGeometryContext {
            shape_points: shape,
            primary: primary.as_mut(),
            fallback: fallback.as_mut(),
            light_rail: None,
            out_of_service: None,
        };
        build_edge_geometry(fixture.from, fixture.to, "a", "b", 20, &mut ctx)
    }

    #[test]
    fn edge_geometry_prefers_primary_authority_over_fallback_tier() {
        let fixture = tier_fixture();
        // Primary goes through a slight curve, fallback is a straight track:
        // the primary must still win when it is plausible.
        let primary = test_rail_network(&[&[(7.0, 46.0), (7.1, 46.01), (7.2, 46.0)]]);
        let fallback = test_rail_network(&[&[(7.0, 46.0), (7.2, 46.0)]]);
        let (points, source, provenance) = run_tiers(
            &fixture,
            None,
            Some(RailGeometryTier {
                network: &primary,
                source_id: Some("primary-src"),
            }),
            Some(RailGeometryTier {
                network: &fallback,
                source_id: Some("fallback-src"),
            }),
        );
        assert_eq!(source, EdgeGeometrySource::InfrastructureGraphFallback);
        assert_eq!(provenance, vec!["geometry:primary-src".to_string()]);
        assert!(points.len() > 2);
    }

    #[test]
    fn edge_geometry_uses_fallback_tier_when_primary_has_no_route() {
        let fixture = tier_fixture();
        // The primary authority has a gap between the two stations.
        let primary =
            test_rail_network(&[&[(7.0, 46.0), (7.08, 46.0)], &[(7.12, 46.0), (7.2, 46.0)]]);
        let fallback = test_rail_network(&[&[(7.0, 46.0), (7.1, 46.0), (7.2, 46.0)]]);
        let (points, source, provenance) = run_tiers(
            &fixture,
            None,
            Some(RailGeometryTier {
                network: &primary,
                source_id: Some("primary-src"),
            }),
            Some(RailGeometryTier {
                network: &fallback,
                source_id: Some("fallback-src"),
            }),
        );
        assert_eq!(source, EdgeGeometrySource::InfrastructureGraphFallback);
        assert_eq!(
            provenance,
            vec![
                "geometry:fallback-src".to_string(),
                FALLBACK_RAIL_GEOMETRY_TIER_PROVENANCE.to_string(),
            ]
        );
        assert!(points.len() > 2);
    }

    #[test]
    fn edge_geometry_prefers_feed_shape_over_fallback_tier() {
        let fixture = tier_fixture();
        let fallback = test_rail_network(&[&[(7.0, 46.0), (7.2, 46.0)]]);
        let shape = crate::test_util::densified(
            &[
                crate::test_util::point(46.0, 6.99),
                crate::test_util::point(46.005, 7.1),
                crate::test_util::point(46.0, 7.21),
            ],
            200.0,
        );
        let (_, source, provenance) = run_tiers(
            &fixture,
            Some(&shape),
            None,
            Some(RailGeometryTier {
                network: &fallback,
                source_id: Some("fallback-src"),
            }),
        );
        assert_eq!(source, EdgeGeometrySource::GtfsShapeSegment);
        assert!(provenance.is_empty());
    }

    #[test]
    fn stop_to_stop_shape_falls_through_to_the_fallback_tier() {
        let fixture = tier_fixture();
        // A DELFI-style "shape": one vertex per stop, 15 km between them.
        let stops_only_shape = vec![
            crate::test_util::point(46.0, 6.999),
            crate::test_util::point(46.0, 7.201),
        ];
        let fallback = test_rail_network(&[&[(7.0, 46.0), (7.1, 46.005), (7.2, 46.0)]]);
        let (points, source, provenance) = run_tiers(
            &fixture,
            Some(&stops_only_shape),
            None,
            Some(RailGeometryTier {
                network: &fallback,
                source_id: Some("fallback-src"),
            }),
        );
        assert_eq!(source, EdgeGeometrySource::InfrastructureGraphFallback);
        assert!(provenance.contains(&FALLBACK_RAIL_GEOMETRY_TIER_PROVENANCE.to_string()));
        assert!(!polyline_is_degenerate(&points));
    }

    #[test]
    fn stop_to_stop_shape_without_any_track_is_an_honest_straight_line() {
        let fixture = tier_fixture();
        let stops_only_shape = vec![
            crate::test_util::point(46.0, 6.999),
            crate::test_util::point(46.003, 7.1),
            crate::test_util::point(46.0, 7.201),
        ];
        let (points, source, provenance) = run_tiers(&fixture, Some(&stops_only_shape), None, None);
        assert_eq!(source, EdgeGeometrySource::StraightLineFallback);
        assert_eq!(points, vec![fixture.from, fixture.to]);
        // Not a rejected authority path: the straight-line gate counts it.
        assert!(provenance.is_empty());
    }

    #[test]
    fn short_two_point_shape_segment_is_still_a_shape() {
        // Two stations 2.3 km apart, joined by a two-point shape segment.
        let from = crate::test_util::point(46.0, 7.0);
        let to = crate::test_util::point(46.0, 7.03);
        let shape = vec![from, to];
        let mut ctx = EdgeGeometryContext {
            shape_points: Some(&shape),
            primary: None,
            fallback: None,
            light_rail: None,
            out_of_service: None,
        };
        let (points, source, _) = build_edge_geometry(from, to, "a", "b", 3, &mut ctx);
        assert_eq!(source, EdgeGeometrySource::GtfsShapeSegment);
        assert_eq!(points.len(), 2);
    }

    #[test]
    fn degenerate_primary_path_falls_through_to_the_fallback_tier() {
        // Stations 6.2 km apart; the primary graph only knows a 300 m stub
        // midway, so its "route" is two ~3 km station snap connectors.
        let fixture = TierFixture {
            from: crate::test_util::point(46.0, 7.0),
            to: crate::test_util::point(46.0, 7.08),
            stations: HashMap::from([
                ("a".to_string(), crate::test_util::point(46.0, 7.0)),
                ("b".to_string(), crate::test_util::point(46.0, 7.08)),
            ]),
        };
        let primary = test_rail_network(&[&[(7.038, 46.0), (7.042, 46.0)]]);
        let fallback = test_rail_network(&[&[(7.0, 46.0), (7.04, 46.002), (7.08, 46.0)]]);
        let primary_tier = || RailGeometryTier {
            network: &primary,
            source_id: Some("primary-src"),
        };
        // On its own the primary path is drawn... as a straight line.
        let (points, source, _) = run_tiers(&fixture, None, Some(primary_tier()), None);
        assert_eq!(source, EdgeGeometrySource::StraightLineFallback);
        assert_eq!(points.len(), 2);
        let (points, source, provenance) = run_tiers(
            &fixture,
            None,
            Some(primary_tier()),
            Some(RailGeometryTier {
                network: &fallback,
                source_id: Some("fallback-src"),
            }),
        );
        assert_eq!(source, EdgeGeometrySource::InfrastructureGraphFallback);
        assert!(provenance.contains(&FALLBACK_RAIL_GEOMETRY_TIER_PROVENANCE.to_string()));
        assert!(provenance.contains(&format!(
            "{REJECTED_PRIMARY_AUTHORITY_PROVENANCE_PREFIX}primary-src"
        )));
        assert!(!polyline_is_degenerate(&points));
    }

    fn raw_stop(station_key: &str, sequence: u32) -> RawServiceStop {
        RawServiceStop {
            stop_sequence: sequence,
            source_stop_id: station_key.to_string(),
            station_key: station_key.to_string(),
            station_id: None,
            city_id: None,
            display_name: station_key.to_string(),
            location: crate::test_util::point(38.0, -1.0),
            arrival_seconds: Some(sequence * 600),
            departure_seconds: Some(sequence * 600),
        }
    }

    #[test]
    fn trips_are_split_at_rail_replacement_road_hops() {
        // Albacete -> Archena by train, Archena -> Murcia by replacement bus,
        // Murcia -> Cartagena by train (Renfe 11092).
        let stops = [
            "albacete",
            "cieza",
            "archena",
            "murcia",
            "balsicas",
            "cartagena",
        ]
        .iter()
        .enumerate()
        .map(|(index, key)| raw_stop(key, index as u32 + 1))
        .collect::<Vec<_>>();
        let road_hops = BTreeSet::from([("archena".to_string(), "murcia".to_string())]);
        let sections = split_trip_at_road_replacement_hops(
            ServicePatternMode::Rail,
            stops.clone(),
            &road_hops,
        );
        let summary = sections
            .iter()
            .map(|(mode, stops)| {
                (
                    mode.clone(),
                    stops
                        .iter()
                        .map(|stop| stop.station_key.as_str())
                        .collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            summary,
            vec![
                (
                    ServicePatternMode::Rail,
                    vec!["albacete", "cieza", "archena"]
                ),
                (
                    ServicePatternMode::ReplacementBus,
                    vec!["archena", "murcia"]
                ),
                (
                    ServicePatternMode::Rail,
                    vec!["murcia", "balsicas", "cartagena"]
                ),
            ]
        );

        // A trip that starts with a road hop and has no other road hop.
        let road_hops = BTreeSet::from([("albacete".to_string(), "cieza".to_string())]);
        let sections = split_trip_at_road_replacement_hops(
            ServicePatternMode::Rail,
            stops.clone(),
            &road_hops,
        );
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].0, ServicePatternMode::ReplacementBus);
        assert_eq!(sections[1].1.len(), 5);

        // Without road hops (or for bus trips) nothing changes.
        let sections =
            split_trip_at_road_replacement_hops(ServicePatternMode::Rail, stops, &BTreeSet::new());
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].1.len(), 6);
    }

    #[test]
    fn hop_without_any_railway_is_recognised_only_when_no_tier_routes_it() {
        let fixture = tier_fixture();
        // Track that stops 5 km short of the second station's railway: the
        // two stations are on separate, unconnected lines (closed section).
        let disconnected =
            test_rail_network(&[&[(6.95, 46.0), (7.05, 46.0)], &[(7.15, 46.0), (7.25, 46.0)]]);
        let connected = test_rail_network(&[&[(7.0, 46.0), (7.1, 46.0), (7.2, 46.0)]]);
        let unroutable = |primary: &RailGeometryNetwork, shape: Option<&Vec<GeoPoint>>| {
            let mut router = RailGeometryRouter::new(
                RailGeometryTier {
                    network: primary,
                    source_id: Some("primary-src"),
                },
                &fixture.stations,
            );
            let mut ctx = EdgeGeometryContext {
                shape_points: shape,
                primary: Some(&mut router),
                fallback: None,
                light_rail: None,
                out_of_service: None,
            };
            hop_has_no_railway_in_any_tier(fixture.from, fixture.to, "a", "b", &mut ctx)
        };
        assert!(unroutable(&disconnected, None));
        assert!(!unroutable(&connected, None));
        // The feed's own shape is evidence of track...
        let shape = crate::test_util::densified(
            &[fixture.from, crate::test_util::point(46.0, 7.1), fixture.to],
            200.0,
        );
        assert!(!unroutable(&disconnected, Some(&shape)));
        // ...but a shape that only lists the stops is not.
        let stops_only_shape = vec![fixture.from, crate::test_util::point(46.0, 7.1), fixture.to];
        assert!(unroutable(&disconnected, Some(&stops_only_shape)));
        // Without any rail network there is no evidence either way.
        let mut ctx = EdgeGeometryContext {
            shape_points: None,
            primary: None,
            fallback: None,
            light_rail: None,
            out_of_service: None,
        };
        assert!(!hop_has_no_railway_in_any_tier(
            fixture.from,
            fixture.to,
            "a",
            "b",
            &mut ctx
        ));
    }

    #[test]
    fn edge_geometry_uses_out_of_service_track_only_as_the_last_tier() {
        let fixture = tier_fixture();
        // Operating track stops short of the second station; the section
        // between is closed for works (railway=construction) in OSM.
        let primary = test_rail_network(&[&[(7.0, 46.0), (7.08, 46.0)]]);
        let closed_section = test_rail_network(&[&[(7.08, 46.0), (7.2, 46.0)]]);
        let merged = RailGeometryNetwork::merge(&[&primary, &closed_section]);
        let mut primary_router = RailGeometryRouter::new(
            RailGeometryTier {
                network: &primary,
                source_id: Some("primary-src"),
            },
            &fixture.stations,
        );
        let mut out_of_service_router = RailGeometryRouter::new(
            RailGeometryTier {
                network: &merged,
                source_id: Some("closed-src"),
            },
            &fixture.stations,
        );
        let mut ctx = EdgeGeometryContext {
            shape_points: None,
            primary: Some(&mut primary_router),
            fallback: None,
            light_rail: None,
            out_of_service: Some(&mut out_of_service_router),
        };
        let (points, source, provenance) =
            build_edge_geometry(fixture.from, fixture.to, "a", "b", 20, &mut ctx);
        assert_eq!(source, EdgeGeometrySource::InfrastructureGraphFallback);
        assert!(points.len() > 2);
        assert_eq!(provenance[0], "geometry:closed-src");
        assert!(provenance.contains(&OUT_OF_SERVICE_RAIL_GEOMETRY_TIER_PROVENANCE.to_string()));

        // A feed shape that fits is preferred over out-of-service track.
        let shape = crate::test_util::densified(
            &[
                crate::test_util::point(46.0, 6.99),
                crate::test_util::point(46.005, 7.1),
                crate::test_util::point(46.0, 7.21),
            ],
            200.0,
        );
        ctx.shape_points = Some(&shape);
        let (_, source, _) = build_edge_geometry(fixture.from, fixture.to, "a", "b", 20, &mut ctx);
        assert_eq!(source, EdgeGeometrySource::GtfsShapeSegment);
    }

    #[test]
    fn light_rail_tagged_track_tier_sits_between_fallback_and_out_of_service() {
        let fixture = tier_fixture();
        // The OpenStreetMap `rail` network stops short of the second station;
        // the rest of the line is tagged `light_rail` (Hamburg S-Bahn style).
        let fallback = test_rail_network(&[&[(7.0, 46.0), (7.08, 46.0)]]);
        let light_rail = test_rail_network(&[&[(7.0, 46.0), (7.1, 46.003), (7.2, 46.0)]]);
        let closed_section = test_rail_network(&[&[(7.0, 46.0), (7.1, 46.006), (7.2, 46.0)]]);
        let mut fallback_router = RailGeometryRouter::new(
            RailGeometryTier {
                network: &fallback,
                source_id: Some("osm-rail"),
            },
            &fixture.stations,
        );
        let mut light_rail_router = RailGeometryRouter::new(
            RailGeometryTier {
                network: &light_rail,
                source_id: Some("osm-light-rail"),
            },
            &fixture.stations,
        );
        let mut out_of_service_router = RailGeometryRouter::new(
            RailGeometryTier {
                network: &closed_section,
                source_id: Some("osm-closed"),
            },
            &fixture.stations,
        );
        let mut ctx = EdgeGeometryContext {
            shape_points: None,
            primary: None,
            fallback: Some(&mut fallback_router),
            light_rail: Some(&mut light_rail_router),
            out_of_service: Some(&mut out_of_service_router),
        };
        let (points, source, provenance) =
            build_edge_geometry(fixture.from, fixture.to, "a", "b", 20, &mut ctx);
        assert_eq!(source, EdgeGeometrySource::InfrastructureGraphFallback);
        assert!(!polyline_is_degenerate(&points));
        assert_eq!(provenance[0], "geometry:osm-light-rail");
        assert!(provenance.contains(&LIGHT_RAIL_TAGGED_TRACK_TIER_PROVENANCE.to_string()));

        // Without the light-rail tier (a tram hop, see the recorder test),
        // the out-of-service tier is next.
        ctx.light_rail = None;
        let (_, _, provenance) =
            build_edge_geometry(fixture.from, fixture.to, "a", "b", 20, &mut ctx);
        assert!(provenance.contains(&OUT_OF_SERVICE_RAIL_GEOMETRY_TIER_PROVENANCE.to_string()));

        // `rail` track that reaches both stations wins over light-rail track.
        let full_fallback = test_rail_network(&[&[(7.0, 46.0), (7.2, 46.0)]]);
        let mut full_fallback_router = RailGeometryRouter::new(
            RailGeometryTier {
                network: &full_fallback,
                source_id: Some("osm-rail"),
            },
            &fixture.stations,
        );
        let mut light_rail_router = RailGeometryRouter::new(
            RailGeometryTier {
                network: &light_rail,
                source_id: Some("osm-light-rail"),
            },
            &fixture.stations,
        );
        let mut ctx = EdgeGeometryContext {
            shape_points: None,
            primary: None,
            fallback: Some(&mut full_fallback_router),
            light_rail: Some(&mut light_rail_router),
            out_of_service: None,
        };
        let (_, _, provenance) =
            build_edge_geometry(fixture.from, fixture.to, "a", "b", 20, &mut ctx);
        assert!(provenance.contains(&FALLBACK_RAIL_GEOMETRY_TIER_PROVENANCE.to_string()));
        assert!(!provenance.contains(&LIGHT_RAIL_TAGGED_TRACK_TIER_PROVENANCE.to_string()));
    }

    #[test]
    fn light_rail_tagged_track_must_pass_the_plausibility_checks() {
        let fixture = tier_fixture();
        // Light-rail track that wanders 65 km north between two stations
        // 15 km apart (a 9x detour) is another network, not the hop's railway.
        let detour = test_rail_network(&[&[(7.0, 46.0), (7.1, 46.6), (7.2, 46.0)]]);
        let mut light_rail_router = RailGeometryRouter::new(
            RailGeometryTier {
                network: &detour,
                source_id: Some("osm-light-rail"),
            },
            &fixture.stations,
        );
        let mut ctx = EdgeGeometryContext {
            shape_points: None,
            primary: None,
            fallback: None,
            light_rail: Some(&mut light_rail_router),
            out_of_service: None,
        };
        let (points, source, _) =
            build_edge_geometry(fixture.from, fixture.to, "a", "b", 60, &mut ctx);
        assert_eq!(source, EdgeGeometrySource::StraightLineFallback);
        assert_eq!(points.len(), 2);

        // Real light-rail track, but too long for a 2-minute timetable.
        let light_rail = test_rail_network(&[&[(7.0, 46.0), (7.2, 46.0)]]);
        let mut light_rail_router = RailGeometryRouter::new(
            RailGeometryTier {
                network: &light_rail,
                source_id: Some("osm-light-rail"),
            },
            &fixture.stations,
        );
        let mut ctx = EdgeGeometryContext {
            shape_points: None,
            primary: None,
            fallback: None,
            light_rail: Some(&mut light_rail_router),
            out_of_service: None,
        };
        let (_, source, _) = build_edge_geometry(fixture.from, fixture.to, "a", "b", 2, &mut ctx);
        assert_eq!(source, EdgeGeometrySource::StraightLineFallback);
    }

    #[test]
    fn light_rail_tagged_track_tier_admits_heavy_and_suburban_rail_only() {
        for route_type in [2, 100, 106, 109, 116, 117] {
            assert!(
                light_rail_tagged_track_tier_allows_route_type(route_type),
                "{route_type}"
            );
        }
        // Tram, metro / urban rail, bus, ferry, coach and replacement services.
        for route_type in [
            0, 1, 3, 4, 7, 200, 400, 401, 405, 700, 714, 900, 901, 906, 1000,
        ] {
            assert!(
                !light_rail_tagged_track_tier_allows_route_type(route_type),
                "{route_type}"
            );
        }
    }

    #[test]
    fn hop_recorder_uses_light_rail_tagged_track_for_s_bahn_never_for_trams() {
        // Rissen -> Wedel (Hamburg S-Bahn S1): OpenStreetMap only has track
        // tagged `light_rail` between the two stations.
        let rissen = stop_visit("rissen", "rissen-de", 53.58322, 9.75706, 3_600);
        let wedel = stop_visit("wedel", "wedel-de", 53.58200, 9.70516, 3_840);
        let light_rail = test_rail_network(&[&[
            (9.75706, 53.58322),
            (9.74, 53.5855),
            (9.72, 53.5850),
            (9.70516, 53.58200),
        ]]);
        let stations = HashMap::from([
            ("rissen".to_string(), rissen.location),
            ("wedel".to_string(), wedel.location),
        ]);
        let station_key_confidence = HashMap::new();
        let city_country_by_id = HashMap::new();
        let shapes_by_id = HashMap::new();
        let record = |route_type: i16| {
            let mut recorder = HopRecorder {
                gtfs_source_id: "de-delfi-gtfs",
                source_country_code: "DE",
                city_country_by_id: &city_country_by_id,
                station_key_confidence: &station_key_confidence,
                shapes_by_id: &shapes_by_id,
                primary_router: None,
                fallback_router: None,
                light_rail_router: Some(RailGeometryRouter::new(
                    RailGeometryTier {
                        network: &light_rail,
                        source_id: Some("de-geofabrik-hamburg-railways-gpkg"),
                    },
                    &stations,
                )),
                out_of_service_router: None,
                unroutable_hops_are_road_replacement: false,
                road_replacement_hops: BTreeSet::new(),
                edge_map: BTreeMap::new(),
            };
            let trip = TripDescriptor {
                route_id: "S1".to_string(),
                route_type,
                shape_id: None,
            };
            let mut issues = Vec::new();
            recorder.record(&rissen, &wedel, 4, false, &trip, &mut issues);
            let edge = recorder
                .edge_map
                .remove(&(rissen.city_id.clone(), wedel.city_id.clone()))
                .expect("the hop makes an edge");
            (edge.geometry_source, edge.provenance)
        };

        let (source, provenance) = record(109);
        assert_eq!(source, EdgeGeometrySource::InfrastructureGraphFallback);
        assert!(provenance.contains(&LIGHT_RAIL_TAGGED_TRACK_TIER_PROVENANCE.to_string()));
        let (source, _) = record(2);
        assert_eq!(source, EdgeGeometrySource::InfrastructureGraphFallback);

        // The same hop as a tram (or light-rail) route never uses the tier.
        for route_type in [0, 900, 400] {
            let (source, provenance) = record(route_type);
            assert_eq!(
                source,
                EdgeGeometrySource::StraightLineFallback,
                "{route_type}"
            );
            assert!(!provenance.contains(&LIGHT_RAIL_TAGGED_TRACK_TIER_PROVENANCE.to_string()));
        }
    }

    #[test]
    fn road_replacement_feeds_never_get_the_light_rail_tagged_track_tier() {
        let entries: [(&str, &str); 4] = [
            (
                "stops.txt",
                "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
A,Alpha,46.0,7.0,1,\n\
B,Beta,46.0,7.2,1,\n",
            ),
            ("routes.txt", "route_id,route_type\nR1,109\n"),
            ("trips.txt", "route_id,trip_id\nR1,T1\n"),
            (
                "stop_times.txt",
                "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:00:00,A,1\n\
T1,08:20:00,08:20:00,B,2\n",
            ),
        ];
        let light_rail = test_rail_network(&[&[(7.0, 46.0), (7.1, 46.003), (7.2, 46.0)]]);
        let build = |name: &str, road_replacement: bool| {
            let zip_path = write_test_gtfs_zip(name, &entries).expect("zip should be created");
            let output = build_gtfs_basic_dataset_with_rail_geometry_tiers(
                GtfsBasicBuildInputs {
                    gtfs_path: &zip_path,
                    gtfs_source_id: "test-gtfs",
                    country_code: "CH",
                    dataset_version: "test-version",
                    generated_at: "2026-12-06T00:00:00Z",
                    source_snapshots: Vec::new(),
                    overrides: &ManualOverrideRegistry::default(),
                    unroutable_hops_are_road_replacement: road_replacement,
                },
                RailGeometryTiers {
                    primary: None,
                    fallback: None,
                    light_rail: Some(RailGeometryTier {
                        network: &light_rail,
                        source_id: Some("osm-light-rail"),
                    }),
                    out_of_service: None,
                },
            )
            .expect("dataset should build");
            let _ = fs::remove_file(zip_path);
            output
        };

        let output = build("aetrain-light-rail-tier-rail.zip", false);
        assert_eq!(output.edge_geometries.geometries.len(), 1);
        assert_eq!(
            output.edge_geometries.geometries[0].source,
            EdgeGeometrySource::InfrastructureGraphFallback
        );
        assert!(
            output.edge_geometries.geometries[0]
                .provenance
                .contains(&LIGHT_RAIL_TAGGED_TRACK_TIER_PROVENANCE.to_string())
        );

        let output = build("aetrain-light-rail-tier-road.zip", true);
        assert!(output.edge_geometries.geometries.iter().all(|geometry| {
            !geometry
                .provenance
                .contains(&LIGHT_RAIL_TAGGED_TRACK_TIER_PROVENANCE.to_string())
        }));
    }

    #[test]
    fn only_hops_the_maps_can_judge_become_road_replacements() {
        // Trains run Alpha-Beta on open track and Beta-Gamma on track that is
        // closed for now; Ski has no railway. Berlin is off the loaded maps.
        let entries: [(&str, &str); 4] = [
            (
                "stops.txt",
                "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
A,Alpha,62.0,15.0,1,\n\
B,Beta,62.0,15.2,1,\n\
G,Gamma,62.0,15.4,1,\n\
S,Ski,62.3,15.4,1,\n\
D,Berlin,52.525,13.369,1,\n",
            ),
            ("routes.txt", "route_id,route_type\nR1,100\nR2,105\n"),
            ("trips.txt", "route_id,trip_id\nR1,T1\nR2,T2\n"),
            (
                "stop_times.txt",
                "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:00:00,A,1\n\
T1,08:20:00,08:20:00,B,2\n\
T1,08:40:00,08:40:00,G,3\n\
T1,09:40:00,09:40:00,S,4\n\
T2,08:00:00,08:00:00,A,1\n\
T2,20:00:00,20:00:00,D,2\n",
            ),
        ];
        let open_track: &[(f64, f64)] = &[(15.0, 62.0), (15.1, 62.003), (15.2, 62.0)];
        let closed_track: &[(f64, f64)] = &[(15.2, 62.0), (15.3, 62.003), (15.4, 62.0)];
        let operating = test_rail_network(&[open_track]);
        let with_closed = test_rail_network(&[open_track, closed_track]);
        let zip_path =
            write_test_gtfs_zip("aetrain-road-replacement.zip", &entries).expect("test zip");
        let output = build_gtfs_basic_dataset_with_rail_geometry_tiers(
            GtfsBasicBuildInputs {
                gtfs_path: &zip_path,
                gtfs_source_id: "test-gtfs",
                country_code: "SE",
                dataset_version: "test-version",
                generated_at: "2026-12-30T00:00:00Z",
                source_snapshots: Vec::new(),
                overrides: &ManualOverrideRegistry::default(),
                unroutable_hops_are_road_replacement: true,
            },
            RailGeometryTiers {
                primary: Some(RailGeometryTier {
                    network: &operating,
                    source_id: Some("osm"),
                }),
                fallback: None,
                light_rail: None,
                out_of_service: Some(RailGeometryTier {
                    network: &with_closed,
                    source_id: Some("osm-closed"),
                }),
            },
        )
        .expect("dataset should build");
        let _ = fs::remove_file(zip_path);

        let mut edges = output
            .edge_geometries
            .geometries
            .iter()
            .map(|geometry| {
                let name = |id: &CityId| id.to_string().split('-').next().unwrap().to_string();
                format!(
                    "{}>{} {:?}",
                    name(&geometry.from_city_id),
                    name(&geometry.to_city_id),
                    geometry.source
                )
            })
            .collect::<Vec<_>>();
        edges.sort();
        assert_eq!(
            edges,
            [
                "alpha>berlin StraightLineFallback",
                "alpha>beta InfrastructureGraphFallback",
                "beta>gamma InfrastructureGraphFallback",
            ]
        );
        assert_eq!(output.summary.replacement_bus_pattern_count, 1);
    }

    #[test]
    fn edge_keeps_the_fastest_hop_that_can_be_drawn_on_track() {
        let track = EdgeGeometrySource::InfrastructureGraphFallback;
        let shape = EdgeGeometrySource::GtfsShapeSegment;
        let straight = EdgeGeometrySource::StraightLineFallback;
        let observed = |duration_min, geometry_source| HopCandidate {
            duration_min,
            geometry_source,
            interpolated: false,
        };
        let interpolated = |duration_min, geometry_source| HopCandidate {
            duration_min,
            geometry_source,
            interpolated: true,
        };
        // A faster hop whose timing fits no railway path does not replace a
        // hop drawn on track...
        assert!(!hop_should_represent_edge(
            observed(1, &straight),
            observed(14, &track)
        ));
        // ...but a hop on track replaces a straight-line hop even if slower.
        assert!(hop_should_represent_edge(
            observed(14, &track),
            observed(1, &straight)
        ));
        // Same kind: the fastest wins.
        assert!(hop_should_represent_edge(
            observed(12, &shape),
            observed(14, &track)
        ));
        assert!(!hop_should_represent_edge(
            observed(15, &track),
            observed(14, &track)
        ));
        assert!(hop_should_represent_edge(
            observed(3, &straight),
            observed(5, &straight)
        ));
        // On track, an observed duration beats an interpolated one...
        assert!(!hop_should_represent_edge(
            interpolated(5, &track),
            observed(14, &track)
        ));
        assert!(hop_should_represent_edge(
            observed(14, &track),
            interpolated(5, &track)
        ));
        // ...but an interpolated hop on track beats an observed straight line.
        assert!(hop_should_represent_edge(
            interpolated(14, &track),
            observed(1, &straight)
        ));
    }

    #[test]
    fn edge_geometry_uses_a_shape_published_in_the_opposite_direction() {
        let fixture = tier_fixture();
        // The feed attached the reverse-direction shape to the trip: the
        // stops appear from `to` to `from` along it (Renfe Cádiz tram-train).
        let reversed_shape = crate::test_util::densified(
            &[
                crate::test_util::point(46.0, 7.21),
                crate::test_util::point(46.005, 7.1),
                crate::test_util::point(46.0, 6.99),
            ],
            200.0,
        );
        let (points, source, _) = run_tiers(&fixture, Some(&reversed_shape), None, None);
        assert_eq!(source, EdgeGeometrySource::GtfsShapeSegment);
        assert_eq!(points.first(), Some(&fixture.from));
        assert_eq!(points.last(), Some(&fixture.to));
        assert!(
            points
                .iter()
                .any(|point| (point.lat() - 46.005).abs() < 1e-9),
            "the shape's interior point must be kept: {points:?}"
        );
    }

    #[test]
    fn shape_segment_prefers_the_direction_whose_stops_lie_on_the_shape() {
        let from = crate::test_util::point(46.0, 7.0);
        let to = crate::test_util::point(46.0, 7.004);
        // Correctly directed shape: from, then to.
        let shape = vec![
            crate::test_util::point(46.0, 6.999),
            crate::test_util::point(46.0, 7.0),
            crate::test_util::point(46.0002, 7.002),
            crate::test_util::point(46.0, 7.004),
            crate::test_util::point(46.0, 7.006),
        ];
        let points = extract_shape_segment(&shape, from, to).expect("segment");
        assert_eq!(points.len(), 3);
        assert!((points[1].lat() - 46.0002).abs() < 1e-9);
    }

    #[test]
    fn edge_geometry_records_rejected_primary_when_fallback_resolves() {
        let fixture = tier_fixture();
        let primary = test_rail_network(&[&[(7.0, 46.0), (7.2, 46.0)]]);
        let fallback = test_rail_network(&[&[(7.0, 46.0), (7.2, 46.0)]]);
        let mut primary = RailGeometryRouter::new(
            RailGeometryTier {
                network: &primary,
                source_id: Some("primary-src"),
            },
            &fixture.stations,
        );
        // The primary authority answers with an implausible 200 km detour.
        primary.cache.insert(
            ("a".to_string(), "b".to_string()),
            Some(vec![
                fixture.from,
                crate::test_util::point(46.9, 7.0),
                crate::test_util::point(46.9, 7.2),
                fixture.to,
            ]),
        );
        let mut fallback = RailGeometryRouter::new(
            RailGeometryTier {
                network: &fallback,
                source_id: Some("fallback-src"),
            },
            &fixture.stations,
        );
        let mut ctx = EdgeGeometryContext {
            shape_points: None,
            primary: Some(&mut primary),
            fallback: Some(&mut fallback),
            light_rail: None,
            out_of_service: None,
        };
        let (_, source, provenance) =
            build_edge_geometry(fixture.from, fixture.to, "a", "b", 20, &mut ctx);
        assert_eq!(source, EdgeGeometrySource::InfrastructureGraphFallback);
        assert_eq!(provenance[0], "geometry:fallback-src");
        assert!(provenance.contains(&FALLBACK_RAIL_GEOMETRY_TIER_PROVENANCE.to_string()));
        assert!(provenance.contains(&format!(
            "{REJECTED_PRIMARY_AUTHORITY_PROVENANCE_PREFIX}primary-src"
        )));
        assert!(!provenance.contains(&INVALID_RAILWAY_GEOMETRY_REJECTED_PROVENANCE.to_string()));
    }

    #[test]
    fn edge_geometry_rejects_primary_path_too_long_for_the_timetable() {
        let fixture = tier_fixture();
        // ~20 km primary detour vs ~15.5 km direct track. In 3 minutes the
        // detour implies ~410 km/h (impossible), the direct track ~310 km/h.
        let primary = test_rail_network(&[&[(7.0, 46.0), (7.1, 46.06), (7.2, 46.0)]]);
        let fallback = test_rail_network(&[&[(7.0, 46.0), (7.1, 46.0), (7.2, 46.0)]]);
        let mut primary = RailGeometryRouter::new(
            RailGeometryTier {
                network: &primary,
                source_id: Some("primary-src"),
            },
            &fixture.stations,
        );
        let mut fallback = RailGeometryRouter::new(
            RailGeometryTier {
                network: &fallback,
                source_id: Some("fallback-src"),
            },
            &fixture.stations,
        );
        let mut ctx = EdgeGeometryContext {
            shape_points: None,
            primary: Some(&mut primary),
            fallback: Some(&mut fallback),
            light_rail: None,
            out_of_service: None,
        };
        let (_, source, provenance) =
            build_edge_geometry(fixture.from, fixture.to, "a", "b", 3, &mut ctx);
        assert_eq!(source, EdgeGeometrySource::InfrastructureGraphFallback);
        assert_eq!(provenance[0], "geometry:fallback-src");
        assert!(provenance.contains(&format!(
            "{REJECTED_PRIMARY_AUTHORITY_PROVENANCE_PREFIX}primary-src"
        )));

        // With a realistic duration the primary path is accepted.
        let (_, _, provenance) =
            build_edge_geometry(fixture.from, fixture.to, "a", "b", 20, &mut ctx);
        assert_eq!(provenance, vec!["geometry:primary-src".to_string()]);
    }

    #[test]
    fn edge_geometry_falls_back_to_straight_line_only_without_any_railway() {
        let fixture = tier_fixture();
        // Railway far away from both stations (> 5 km snap radius).
        let fallback = test_rail_network(&[&[(8.0, 47.0), (8.2, 47.0)]]);
        let (points, source, _) = run_tiers(
            &fixture,
            None,
            None,
            Some(RailGeometryTier {
                network: &fallback,
                source_id: Some("fallback-src"),
            }),
        );
        assert_eq!(source, EdgeGeometrySource::StraightLineFallback);
        assert_eq!(points, vec![fixture.from, fixture.to]);
    }

    fn test_cluster(name: &str) -> CityCluster {
        CityCluster {
            code_insee: None,
            country_code: "DE".to_string(),
            manual_city_id: None,
            station_keys: vec![format!("{name}-station")],
            station_ids: Vec::new(),
            display_names: vec![name.to_string()],
            display_name_priorities: HashMap::new(),
            preferred_display_name: None,
            preferred_display_name_priority: 0,
            aliases: Default::default(),
            lat_sum: 50.0,
            lon_sum: 8.0,
            count: 1,
        }
    }

    #[test]
    fn city_id_collision_between_cluster_keys_is_an_error() {
        let mut clusters = BTreeMap::new();
        clusters.insert("key-b".to_string(), test_cluster("Bonn"));
        clusters.insert("key-a".to_string(), test_cluster("Aachen"));
        let error = build_cities_from_clusters(&clusters, |_, _, _| "same-id-de-00000000".into())
            .err()
            .expect("colliding ids must be rejected")
            .to_string();
        assert!(error.contains("\"key-a\""), "{error}");
        assert!(error.contains("\"key-b\""), "{error}");
        assert!(error.contains("same-id-de-00000000"), "{error}");
    }

    #[test]
    fn distinct_cluster_keys_build_distinct_cities() {
        let mut clusters = BTreeMap::new();
        clusters.insert("key-a".to_string(), test_cluster("Aachen"));
        clusters.insert("key-b".to_string(), test_cluster("Bonn"));
        let built = build_cities_from_clusters(&clusters, |key, slug, cluster| {
            stable_city_id_with_country(key, slug, &cluster.country_code, None)
        })
        .expect("distinct ids should build");
        assert_eq!(built.cities.len(), 2);
    }

    use crate::{ManualCityOverride, ManualOverrideRegistry};
    use std::fs;
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

    #[test]
    fn digit_extraction_finds_uic_codes() {
        assert_eq!(
            extract_digit_sequences("StopArea:OCE71043075"),
            vec!["71043075".to_string()]
        );
    }

    #[test]
    fn name_normalization_strips_accents_and_punctuation() {
        assert_eq!(
            normalize_name("Saint-Étienne Châteaucreux"),
            "saint etienne chateaucreux"
        );
    }

    #[test]
    fn common_prefix_city_name_is_preferred() {
        let names = vec![
            "Paris Est".to_string(),
            "Paris Gare de Lyon".to_string(),
            "Paris Montparnasse".to_string(),
        ];

        assert_eq!(derive_city_display_name(&names), "Paris");
    }

    #[test]
    fn majority_prefix_city_name_is_preferred_when_common_prefix_is_empty() {
        let names = vec![
            "Avignon TGV".to_string(),
            "Avignon Centre".to_string(),
            "Montfavet".to_string(),
        ];

        assert_eq!(derive_city_display_name(&names), "Avignon");
    }

    #[test]
    fn duplicate_detection_flags_same_name_when_close() {
        let cities = vec![
            City {
                city_id: CityId::new("saint-denis-fr-93066").expect("valid id"),
                slug: "saint-denis".to_string(),
                display_name: "Saint-Denis".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(48.9362, 2.3574),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: Vec::new(),
                aliases: Vec::new(),
            },
            City {
                city_id: CityId::new("saint-denis-zz-feed").expect("valid id"),
                slug: "saint-denis".to_string(),
                display_name: "Saint-Denis".to_string(),
                country_code: "ZZ".to_string(),
                location: crate::test_util::point(48.9450, 2.3580),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: Vec::new(),
                aliases: Vec::new(),
            },
        ];

        let report = detect_duplicate_cities(&cities, "2026-05-07T19:00:00Z", 25_000);
        assert_eq!(report.candidates.len(), 1);
    }

    #[test]
    fn municipal_arrondissements_collapse_to_commune_codes() {
        assert_eq!(normalize_french_code_insee("75110"), "75056");
        assert_eq!(normalize_french_code_insee("69383"), "69123");
        assert_eq!(normalize_french_code_insee("13206"), "13055");
    }

    #[test]
    fn manual_override_forces_target_city_id() {
        let gtfs_stations = vec![GtfsStationArea {
            station_key: "StopArea:OCE8727100".to_string(),
            display_name: "Paris Nord".to_string(),
            location: crate::test_util::point(48.8809, 2.3553),
            uic_code: Some("8727100".to_string()),
        }];
        let references = vec![ReferenceStation {
            raw_id: "ref-paris-nord".to_string(),
            display_name: "Paris Nord".to_string(),
            segment_drg: Some("A".to_string()),
            code_insee: Some("75056".to_string()),
            location: crate::test_util::point(48.8809, 2.3553),
            uic_codes: vec!["8727100".to_string()],
        }];
        let overrides = ManualOverrideRegistry {
            city_overrides: vec![ManualCityOverride {
                id: "paris-cluster".to_string(),
                target_city_id: CityId::new("paris-fr").expect("valid city id"),
                source_refs: vec![SourceRef {
                    source_id: "sncf-fr-gtfs".to_string(),
                    raw_id: "StopArea:OCE8727100".to_string(),
                }],
                reason: "force shared city id".to_string(),
                added_by: "test".to_string(),
                added_at: "2026-05-08".to_string(),
                tracking_ref: "test".to_string(),
            }],
        };
        let mut issues = Vec::new();

        let (cities, stations, station_mappings, _, _, _, _, _, _) = normalize_stations(
            &gtfs_stations,
            &references,
            "sncf-fr-gtfs",
            "sncf-fr-stations",
            &overrides,
            &mut issues,
        )
        .expect("normalization should succeed");

        assert_eq!(cities.len(), 1);
        assert_eq!(
            cities[0].city_id,
            CityId::new("paris-fr").expect("valid city id")
        );
        assert_eq!(stations.len(), 1);
        assert_eq!(stations[0].city_id, cities[0].city_id);
        assert_eq!(station_mappings.records.len(), 1);
        assert_eq!(
            station_mappings.records[0].mapping_strategy,
            StationMappingStrategy::ManualOverride
        );
        assert_eq!(
            station_mappings.records[0].override_id.as_deref(),
            Some("paris-cluster")
        );
    }

    #[test]
    fn official_station_segment_guides_commune_display_name() {
        let gtfs_stations = vec![
            GtfsStationArea {
                station_key: "StopArea:OCE87213058".to_string(),
                display_name: "Haguenau".to_string(),
                location: crate::test_util::point(48.813486, 7.782757),
                uic_code: Some("87213058".to_string()),
            },
            GtfsStationArea {
                station_key: "StopArea:OCE87213603".to_string(),
                display_name: "Marienthal".to_string(),
                location: crate::test_util::point(48.781868, 7.823352),
                uic_code: Some("87213603".to_string()),
            },
        ];
        let references = vec![
            ReferenceStation {
                raw_id: "ref-haguenau".to_string(),
                display_name: "Haguenau".to_string(),
                segment_drg: Some("B".to_string()),
                code_insee: Some("67180".to_string()),
                location: crate::test_util::point(48.8134498, 7.7827255),
                uic_codes: vec!["87213058".to_string()],
            },
            ReferenceStation {
                raw_id: "ref-marienthal".to_string(),
                display_name: "Marienthal".to_string(),
                segment_drg: Some("C".to_string()),
                code_insee: Some("67180".to_string()),
                location: crate::test_util::point(48.781863, 7.8231894),
                uic_codes: vec!["87213603".to_string()],
            },
        ];
        let mut issues = Vec::new();

        let (cities, stations, _, _, aliases, _, _, _, _) = normalize_stations(
            &gtfs_stations,
            &references,
            "sncf-fr-gtfs",
            "sncf-fr-stations",
            &ManualOverrideRegistry::default(),
            &mut issues,
        )
        .expect("normalization should succeed");

        assert_eq!(cities.len(), 1);
        assert_eq!(cities[0].display_name, "Haguenau");
        assert_eq!(cities[0].city_id.as_str(), "haguenau-fr-67180");
        assert!(cities[0].aliases.iter().any(|alias| alias == "Marienthal"));
        assert!(
            stations
                .iter()
                .all(|station| station.city_id == cities[0].city_id)
        );
        assert!(
            aliases
                .iter()
                .any(|alias| { alias.alias == "marienthal" && alias.city_id == cities[0].city_id })
        );
    }

    #[test]
    fn conflicting_override_bindings_are_rejected() {
        let overrides = ManualOverrideRegistry {
            city_overrides: vec![
                ManualCityOverride {
                    id: "first".to_string(),
                    target_city_id: CityId::new("paris-fr").expect("valid city id"),
                    source_refs: vec![SourceRef {
                        source_id: "sncf-fr-gtfs".to_string(),
                        raw_id: "StopArea:OCE8727100".to_string(),
                    }],
                    reason: "test".to_string(),
                    added_by: "test".to_string(),
                    added_at: "2026-05-08".to_string(),
                    tracking_ref: "test".to_string(),
                },
                ManualCityOverride {
                    id: "second".to_string(),
                    target_city_id: CityId::new("lyon-fr").expect("valid city id"),
                    source_refs: vec![SourceRef {
                        source_id: "sncf-fr-gtfs".to_string(),
                        raw_id: "StopArea:OCE8727100".to_string(),
                    }],
                    reason: "test".to_string(),
                    added_by: "test".to_string(),
                    added_at: "2026-05-08".to_string(),
                    tracking_ref: "test".to_string(),
                },
            ],
        };

        let error = build_override_lookup(&overrides).expect_err("expected conflict");
        assert!(
            error
                .to_string()
                .contains("override conflict for sncf-fr-gtfs:StopArea:OCE8727100")
        );
    }

    #[test]
    fn gtfs_stop_ingestion_counts_dropped_rows() {
        let zip_path = write_test_gtfs_zip(
            "aetrain-gtfs-drops-test.zip",
            &[(
                "stops.txt",
                "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
A,Paris Nord,48.8809,2.3553,1,\n\
B,Bad Latitude,95.0,2.0,1,\n\
C,Bad Longitude,48.0,181.0,1,\n\
D,Bus 12,48.1,2.1,1,\n\
A1,Paris Nord Quai,48.8810,2.3554,0,A\n\
A,Paris Nord Again,48.9,2.4,1,\n",
            )],
        )
        .expect("test GTFS zip should be created");

        let (stations, stop_map, drops) = load_gtfs_stations(&zip_path).expect("stops should load");
        assert_eq!(stations.len(), 1);
        assert_eq!(stations[0].display_name, "Paris Nord");
        assert_eq!(stop_map.get("A1").map(String::as_str), Some("A"));
        assert_eq!(drops.invalid_coordinate_count, 2);
        assert_eq!(drops.placeholder_station_name_count, 1);
        assert_eq!(drops.duplicate_station_key_count, 2);
        assert!(drops.duplicate_station_keys.contains("A"));

        let _ = fs::remove_file(zip_path);
    }

    fn stop_row(id: &str, name: &str, lat: f64, lon: f64, kind: u8, parent: &str) -> GtfsStopRow {
        GtfsStopRow {
            stop_id: id.to_string(),
            stop_name: name.to_string(),
            stop_lat: lat,
            stop_lon: lon,
            location_type: Some(kind),
            parent_station: (!parent.is_empty()).then(|| parent.to_string()),
        }
    }

    #[test]
    fn gtfs_station_area_takes_parent_name_and_location_over_earlier_child() {
        // OVapi: a rail-replacement bus bay is listed before its stop area.
        let (areas, stop_map, _) = collect_gtfs_station_areas(vec![
            stop_row(
                "2860463",
                "[Woerden] OV halte Stationsplein Zuid",
                52.084174,
                4.892854,
                0,
                "stoparea:18083",
            ),
            stop_row("2994161", "Woerden", 52.08497, 4.89314, 0, "stoparea:18083"),
            stop_row("stoparea:18083", "Woerden", 52.08510, 4.89259, 1, ""),
        ]);
        assert_eq!(areas.len(), 1);
        assert_eq!(areas[0].station_key, "stoparea:18083");
        assert_eq!(areas[0].display_name, "Woerden");
        assert!((areas[0].location.lat() - 52.08510).abs() < 1e-9);
        // The UIC-like code of the first row is kept, so the station id is stable.
        assert_eq!(areas[0].uic_code.as_deref(), Some("2860463"));
        assert_eq!(
            stop_map.get("2860463").map(String::as_str),
            Some("stoparea:18083")
        );
    }

    #[test]
    fn gtfs_station_area_ignores_entrances_and_keeps_name_of_unplaced_parent() {
        let (areas, _, drops) = collect_gtfs_station_areas(vec![
            // ÖBB entrance nodes never name a station.
            stop_row("at:41:3087:3", "Zugang", 47.7739, 16.3243, 2, "Pat:41:3087"),
            stop_row(
                "at:41:3087:0:1",
                "Ebreichsdorf",
                47.7740,
                16.3240,
                0,
                "Pat:41:3087",
            ),
            // OVapi: the stop area has a 0,0 placeholder coordinate.
            stop_row("stoparea:638927", "Vilvoorde", 0.0, 0.0, 1, ""),
            stop_row(
                "4177295",
                "[Vilvoorde] Perron",
                50.9287,
                4.4231,
                0,
                "stoparea:638927",
            ),
        ]);
        assert_eq!(areas.len(), 2);
        let ebreichsdorf = areas
            .iter()
            .find(|area| area.station_key == "Pat:41:3087")
            .expect("ÖBB area");
        assert_eq!(ebreichsdorf.display_name, "Ebreichsdorf");
        let vilvoorde = areas
            .iter()
            .find(|area| area.station_key == "stoparea:638927")
            .expect("OVapi area");
        assert_eq!(vilvoorde.display_name, "Vilvoorde");
        assert!((vilvoorde.location.lat() - 50.9287).abs() < 1e-9);
        assert_eq!(drops.invalid_coordinate_count, 1);
    }

    #[test]
    fn misplaced_station_moves_to_the_place_most_of_its_platforms_agree_on() {
        // GTFS Sweden 3: the Notviken station row is 54 km from its platforms.
        let (areas, _, _) = collect_gtfs_station_areas(vec![
            stop_row("57766", "Notviken Station", 65.130612, 22.001116, 1, ""),
            stop_row("a", "Notviken Station", 65.130612, 22.001116, 0, "57766"),
            stop_row("b", "Notviken Station", 65.6120, 22.1147, 0, "57766"),
            stop_row("c", "Notviken Station", 65.6121, 22.1149, 0, "57766"),
            // One platform against one station: no telling which is wrong.
            stop_row("s", "Stenshamn", 56.0, 15.0, 1, ""),
            stop_row("s1", "Stenshamn", 40.0, 15.0, 0, "s"),
        ]);
        let latitude = |key: &str| {
            areas
                .iter()
                .find(|area| area.station_key == key)
                .expect("station area")
                .location
                .lat()
        };
        assert!((latitude("57766") - 65.6120).abs() < 1e-9);
        assert!((latitude("s") - 56.0).abs() < 1e-9);
    }

    #[test]
    fn platform_under_a_far_station_moves_to_the_station_beside_it() {
        // GTFS Sweden 3: a Horndal platform hangs under Enafors.
        let (areas, stop_map, _) = collect_gtfs_station_areas(vec![
            stop_row("63", "Enafors", 63.289569, 12.337502, 1, ""),
            stop_row("63-2", "Enafors", 63.2899, 12.3372, 0, "63"),
            stop_row("63-26", "Enafors", 60.2961, 16.4134, 0, "63"),
            stop_row("h", "Horndals Bruk station", 60.295885, 16.413178, 1, ""),
            // Far from every other station: stays where the feed puts it.
            stop_row("63-9", "Enafors", 10.0, 10.0, 0, "63"),
        ]);
        assert_eq!(areas.len(), 2);
        assert_eq!(stop_map["63-2"], "63");
        assert_eq!(stop_map["63-26"], "h");
        assert_eq!(stop_map["63-9"], "63");
    }

    #[test]
    fn gtfs_station_area_without_parent_row_keeps_first_child() {
        let (areas, _, drops) = collect_gtfs_station_areas(vec![
            stop_row("de:1:1", "Landau, Hauptbahnhof", 49.198, 8.126, 0, ""),
            stop_row("de:1:1", "Landau Hbf Gleis 2", 49.199, 8.127, 0, ""),
        ]);
        assert_eq!(areas.len(), 1);
        assert_eq!(areas[0].display_name, "Landau, Hauptbahnhof");
        assert_eq!(drops.duplicate_station_key_count, 1);
    }

    #[test]
    fn parse_lat_lon_pair_rejects_out_of_range_values() {
        assert!(parse_lat_lon_pair("48.85, 2.35").is_ok());
        assert!(parse_lat_lon_pair("91.0,2.0").is_err());
        assert!(parse_lat_lon_pair("48.0,200.0").is_err());
        assert!(parse_lat_lon_pair("NaN,2.0").is_err());
        assert!(parse_lat_lon_pair("48.0").is_err());
    }

    #[test]
    fn gtfs_basic_build_is_deterministic() {
        let entries: [(&str, &str); 4] = [
            (
                "stops.txt",
                "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:PARISNORD,Paris Nord,48.8809,2.3553,1,\n\
StopArea:PARISEST,Paris Est,48.8769,2.3591,1,\n\
StopArea:LYONPD,Lyon Part Dieu,45.7600,4.8600,1,\n",
            ),
            ("routes.txt", "route_id,route_type\nR1,2\n"),
            ("trips.txt", "route_id,trip_id\nR1,T1\n"),
            (
                "stop_times.txt",
                "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:05:00,StopArea:PARISNORD,1\n\
T1,08:10:00,08:15:00,StopArea:PARISEST,2\n\
T1,10:00:00,10:05:00,StopArea:LYONPD,3\n",
            ),
        ];
        let run = |name: &str| {
            let zip_path = write_test_gtfs_zip(name, &entries).expect("zip should be created");
            let output = build_gtfs_basic_dataset(
                &zip_path,
                "sncf-fr-gtfs",
                "FR",
                "test-version",
                "2026-05-08T18:00:00Z",
                Vec::new(),
                &ManualOverrideRegistry::default(),
            )
            .expect("gtfs basic dataset should build");
            let _ = fs::remove_file(zip_path);
            serde_json::to_vec(&output).expect("output should serialize")
        };
        let first = run("aetrain-determinism-a.zip");
        assert_eq!(first, run("aetrain-determinism-b.zip"));

        // HashMap iteration order is randomised per process, so two builds in one
        // process cannot expose an ordering leak. Comparing against a checked-in
        // golden file does: a leak makes the output differ between CI runs.
        // Regenerate with `UPDATE_GOLDEN=1 cargo test -p aetrain-normalize`.
        let value: serde_json::Value =
            serde_json::from_slice(&first).expect("output should be JSON");
        let mut actual = serde_json::to_string_pretty(&value).expect("pretty JSON");
        actual.push('\n');
        let golden_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gtfs_basic_golden.json");
        if std::env::var_os("UPDATE_GOLDEN").is_some() {
            fs::create_dir_all(golden_path.parent().expect("parent")).expect("create dir");
            fs::write(&golden_path, &actual).expect("write golden");
        }
        let expected = fs::read_to_string(&golden_path)
            .expect("golden file missing; run with UPDATE_GOLDEN=1 to create it");
        assert_eq!(
            actual,
            expected,
            "GTFS-basic output differs from {}; if intentional, regenerate with UPDATE_GOLDEN=1",
            golden_path.display()
        );
    }

    #[test]
    fn gtfs_basic_dataset_groups_shared_prefix_city_stations() {
        let zip_path = write_test_gtfs_zip(
            "aetrain-gtfs-basic-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:PARISNORD,Paris Nord,48.8809,2.3553,1,\n\
StopArea:PARISEST,Paris Est,48.8769,2.3591,1,\n\
StopArea:LYONPD,Lyon Part Dieu,45.7600,4.8600,1,\n",
                ),
                ("routes.txt", "route_id,route_type\nR1,2\n"),
                ("trips.txt", "route_id,trip_id\nR1,T1\n"),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:05:00,StopArea:PARISNORD,1\n\
T1,08:10:00,08:15:00,StopArea:PARISEST,2\n\
T1,10:00:00,10:05:00,StopArea:LYONPD,3\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");

        let output = build_gtfs_basic_dataset(
            &zip_path,
            "sncf-fr-gtfs",
            "FR",
            "test-version",
            "2026-05-08T18:00:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("gtfs basic dataset should build");

        assert_eq!(output.summary.city_count, 2);
        assert_eq!(output.summary.station_count, 3);
        assert_eq!(output.summary.edge_count, 1);
        assert_eq!(output.station_mappings.records.len(), 3);
        assert_eq!(output.edge_geometries.geometries.len(), 1);
        assert_eq!(
            output.edge_geometries.geometries[0].source,
            EdgeGeometrySource::StraightLineFallback
        );
        assert!(
            output
                .cities
                .iter()
                .any(|city| city.display_name == "Paris")
        );
        assert!(
            output
                .cities
                .iter()
                .any(|city| city.display_name == "Lyon Part Dieu")
        );

        let _ = fs::remove_file(zip_path);
    }

    #[test]
    fn gtfs_basic_dataset_demotes_route_like_local_stop_into_parent_city() {
        let zip_path = write_test_gtfs_zip(
            "aetrain-gtfs-basic-route-like-parent-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:MUNSTER,Munster,48.0400,7.1380,1,\n\
StopArea:MUNSTERBAD,Munster Inter D417 Badischhof,48.0410,7.1400,1,\n",
                ),
                ("routes.txt", "route_id,route_type\nR1,2\n"),
                ("trips.txt", "route_id,trip_id\nR1,T1\n"),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:05:00,StopArea:MUNSTERBAD,1\n\
T1,08:10:00,08:15:00,StopArea:MUNSTER,2\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");

        let output = build_gtfs_basic_dataset(
            &zip_path,
            "fr-test-gtfs",
            "FR",
            "test-version",
            "2026-05-11T10:00:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("gtfs basic dataset should build");

        assert_eq!(output.summary.city_count, 1);
        assert_eq!(output.summary.station_count, 2);
        assert_eq!(output.cities[0].display_name, "Munster");
        assert!(
            output.cities[0]
                .aliases
                .iter()
                .any(|alias| alias == "Munster Inter D417 Badischhof")
        );
        assert_eq!(output.stations[0].city_id, output.stations[1].city_id);
        assert!(output.issues.iter().any(|issue| {
            issue
                .message
                .contains("demoted GTFS-basic route-like cluster")
        }));

        let _ = fs::remove_file(zip_path);
    }

    #[test]
    fn gtfs_basic_dataset_does_not_collapse_generic_single_token_prefixes() {
        let zip_path = write_test_gtfs_zip(
            "aetrain-gtfs-basic-bad-prefix-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:BADG,Bad Gastein Bahnhof,47.1158,13.1343,1,\n\
StopArea:BADH,Bad Hofgastein Bahnhof,47.1720,13.1000,1,\n",
                ),
                ("routes.txt", "route_id,route_type\nR1,2\n"),
                ("trips.txt", "route_id,trip_id\nR1,T1\n"),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:05:00,StopArea:BADG,1\n\
T1,08:20:00,08:25:00,StopArea:BADH,2\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");

        let output = build_gtfs_basic_dataset(
            &zip_path,
            "at-oebb-gtfs",
            "AT",
            "test-version",
            "2026-05-09T18:00:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("gtfs basic dataset should build");

        assert_eq!(output.summary.city_count, 2);
        assert!(
            output.cities.iter().all(|city| city.display_name != "Bad"),
            "generic one-word stem should not become a canonical city"
        );

        let _ = fs::remove_file(zip_path);
    }

    #[test]
    fn gtfs_basic_dataset_uses_clean_city_names_and_source_scoped_station_ids() {
        let zip_path = write_test_gtfs_zip(
            "aetrain-gtfs-basic-station-id-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:LUX,Luxembourg Gare Centrale,49.5997,6.1346,1,\n\
StopArea:TRIER,Trier Hauptbahnhof,49.7567,6.6441,1,\n",
                ),
                ("routes.txt", "route_id,route_type\nR1,2\n"),
                ("trips.txt", "route_id,trip_id\nR1,T1\n"),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:05:00,StopArea:LUX,1\n\
T1,08:40:00,08:45:00,StopArea:TRIER,2\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");

        let output = build_gtfs_basic_dataset(
            &zip_path,
            "lu-atp-gtfs",
            "LU",
            "test-version",
            "2026-05-09T18:00:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("gtfs basic dataset should build");

        assert!(
            output
                .cities
                .iter()
                .any(|city| city.display_name == "Luxembourg"),
            "station suffix should be stripped from canonical city names"
        );
        assert!(
            output
                .stations
                .iter()
                .all(|station| !station.station_id.as_str().starts_with("sncf-fr-")),
            "non-French GTFS feeds should not emit SNCF-prefixed station ids"
        );

        let _ = fs::remove_file(zip_path);
    }

    #[test]
    fn gtfs_basic_dataset_drops_placeholder_bus_station_areas() {
        let zip_path = write_test_gtfs_zip(
            "aetrain-gtfs-basic-bus-filter-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:BUSONLY,Bus,47.7000,16.5000,1,\n\
StopArea:WIENHBF,Wien Hbf,48.1850,16.3740,1,\n\
StopArea:LINZHBF,Linz Hbf,48.2900,14.2920,1,\n",
                ),
                ("routes.txt", "route_id,route_type\nR1,2\n"),
                ("trips.txt", "route_id,trip_id\nR1,T1\n"),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:05:00,StopArea:WIENHBF,1\n\
T1,09:20:00,09:25:00,StopArea:LINZHBF,2\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");

        let output = build_gtfs_basic_dataset(
            &zip_path,
            "at-oebb-gtfs",
            "AT",
            "test-version",
            "2026-05-09T18:00:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("gtfs basic dataset should build");

        assert!(
            output.cities.iter().all(|city| city.display_name != "Bus"),
            "placeholder Bus stop areas should not become canonical cities"
        );
        assert!(
            output
                .stations
                .iter()
                .all(|station| station.display_name != "Bus"),
            "placeholder Bus stop areas should be filtered out before normalization"
        );

        let _ = fs::remove_file(zip_path);
    }

    #[test]
    fn gtfs_basic_dataset_drops_unresolved_station_only_city_candidates() {
        let zip_path = write_test_gtfs_zip(
            "aetrain-gtfs-basic-station-only-drop-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:BUSONLY,Busbahnhof,48.2100,16.3700,1,\n\
StopArea:WIENHBF,Wien Hbf,48.1850,16.3740,1,\n",
                ),
                ("routes.txt", "route_id,route_type\nR1,2\n"),
                ("trips.txt", "route_id,trip_id\nR1,T1\n"),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:05:00,StopArea:BUSONLY,1\n\
T1,08:20:00,08:25:00,StopArea:WIENHBF,2\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");

        let output = build_gtfs_basic_dataset(
            &zip_path,
            "at-oebb-gtfs",
            "AT",
            "test-version",
            "2026-05-12T11:00:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("gtfs basic dataset should build");

        assert!(
            output
                .cities
                .iter()
                .all(|city| city.display_name != "Busbahnhof"),
            "station-only stop labels should not materialize as canonical cities"
        );
        assert!(
            output
                .stations
                .iter()
                .all(|station| station.display_name != "Busbahnhof"),
            "station-only stop labels should be dropped from canonical stations"
        );
        assert!(
            output
                .station_mappings
                .records
                .iter()
                .all(|record| record.station_display_name != "Busbahnhof"),
            "station-only stop labels should not survive into station mappings"
        );
        assert!(
            output
                .rejected_city_candidates
                .records
                .iter()
                .any(|record| {
                    record.display_name == "Busbahnhof"
                        && record.resolution
                            == RejectedCityCandidateResolution::UnresolvedStationOnly
                })
        );

        let _ = fs::remove_file(zip_path);
    }

    #[test]
    fn placeholder_station_name_filter_catches_bus_and_bahn_variants() {
        assert!(is_placeholder_station_name("Bus"));
        assert!(is_placeholder_station_name("bus"));
        assert!(is_placeholder_station_name("Bus A"));
        assert!(is_placeholder_station_name("Bus1"));
        assert!(is_placeholder_station_name("Bahn"));
        assert!(!is_placeholder_station_name("Baden Bahnhof"));
        assert!(!is_placeholder_station_name("Bad Gastein Bahnhof"));
        assert!(!is_placeholder_station_name("Buchs Bahnhof"));
    }

    #[test]
    fn classify_gtfs_basic_city_eligibility_detects_station_only_and_route_like_rows() {
        assert_eq!(
            classify_gtfs_basic_city_eligibility("Bus X30 Ostfriedh"),
            CityEligibility::StationOnlyFeedStopLabel
        );
        assert_eq!(
            classify_gtfs_basic_city_eligibility("Busigny"),
            CityEligibility::Eligible
        );
        assert_eq!(
            classify_gtfs_basic_city_eligibility("Busenberg"),
            CityEligibility::Eligible
        );
        assert_eq!(
            classify_gtfs_basic_city_eligibility("Buschow"),
            CityEligibility::Eligible
        );
        assert_eq!(
            classify_gtfs_basic_city_eligibility("Buseck Grossen Buseck"),
            CityEligibility::Eligible
        );
        assert_eq!(
            classify_gtfs_basic_city_eligibility("Bussigny"),
            CityEligibility::Eligible
        );
        assert_eq!(
            classify_gtfs_basic_city_eligibility("G23"),
            CityEligibility::StationOnlyFeedStopLabel
        );
        assert_eq!(
            classify_gtfs_basic_city_eligibility("Ka Europaplatz U"),
            CityEligibility::UrbanInterchangeOrHub {
                parent_key: Some("ka europaplatz".to_string()),
            }
        );
        assert_eq!(
            classify_gtfs_basic_city_eligibility("Hauptbahnhof U Tram"),
            CityEligibility::UrbanInterchangeOrHub {
                parent_key: Some("hauptbahnhof".to_string()),
            }
        );
        assert_eq!(
            classify_gtfs_basic_city_eligibility("S U Berlin"),
            CityEligibility::UrbanInterchangeOrHub {
                parent_key: Some("berlin".to_string()),
            }
        );
        assert_eq!(
            classify_gtfs_basic_city_eligibility("Wimmenau D.919 - Rue de la Gare"),
            CityEligibility::RouteLikeLocalStop {
                parent_key: Some("wimmenau".to_string()),
            }
        );
        assert_eq!(
            classify_gtfs_basic_city_eligibility("Munster"),
            CityEligibility::Eligible
        );
    }

    #[test]
    fn gtfs_basic_parent_key_strips_station_suffixes_and_platform_tokens() {
        assert_eq!(
            gtfs_basic_route_like_parent_key("Bruck Mur Bahnhof 1"),
            Some("bruck mur".to_string())
        );
        assert_eq!(
            gtfs_basic_route_like_parent_key("Hart B Graz Bahnhof 1"),
            Some("hart graz".to_string())
        );
        assert_eq!(
            comparable_gtfs_basic_place_key("Bruck Mur Bahnhof"),
            "bruck mur".to_string()
        );
        assert_eq!(
            gtfs_basic_urban_parent_key("Ka Europaplatz U"),
            Some("ka europaplatz".to_string())
        );
        assert_eq!(
            gtfs_basic_urban_parent_key("Hauptbahnhof U Tram"),
            Some("hauptbahnhof".to_string())
        );
        assert_eq!(
            gtfs_basic_urban_parent_key("S U Berlin"),
            Some("berlin".to_string())
        );
    }

    #[test]
    fn unresolved_urban_interchange_cluster_uses_clean_parent_display_name() {
        let zip_path = write_test_gtfs_zip(
            "aetrain-gtfs-basic-urban-parent-name-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:BUNDE,Bunde Bahnhof Zob,52.2000,8.5830,1,\n",
                ),
                ("routes.txt", "route_id,route_type\nR1,2\n"),
                ("trips.txt", "route_id,trip_id\nR1,T1\n"),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:05:00,StopArea:BUNDE,1\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");

        let output = build_gtfs_basic_dataset(
            &zip_path,
            "de-delfi-gtfs",
            "DE",
            "test-version",
            "2026-05-12T09:30:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("gtfs basic dataset should build");

        assert_eq!(output.summary.city_count, 1);
        assert_eq!(output.cities[0].display_name, "Bunde");
        assert!(
            output.cities[0]
                .aliases
                .iter()
                .any(|alias| alias == "Bunde Bahnhof Zob")
        );
        assert!(
            output
                .rejected_city_candidates
                .records
                .iter()
                .any(|record| {
                    record.display_name == "Bunde Bahnhof Zob"
                        && record.resolution
                            == RejectedCityCandidateResolution::UnresolvedStationOnly
                })
        );

        let _ = fs::remove_file(zip_path);
    }

    #[test]
    fn unresolved_non_locality_urban_interchange_cluster_is_dropped() {
        let zip_path = write_test_gtfs_zip(
            "aetrain-gtfs-basic-urban-stop-fragment-drop-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:YORCK,S U Yorckstr,52.4930,13.3650,1,\n",
                ),
                ("routes.txt", "route_id,route_type\nR1,2\n"),
                ("trips.txt", "route_id,trip_id\nR1,T1\n"),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:05:00,StopArea:YORCK,1\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");

        let output = build_gtfs_basic_dataset(
            &zip_path,
            "de-delfi-gtfs",
            "DE",
            "test-version",
            "2026-05-12T11:15:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("gtfs basic dataset should build");

        assert_eq!(output.summary.city_count, 0);
        assert_eq!(output.summary.station_count, 0);
        assert!(output.stations.is_empty());
        assert!(output.station_mappings.records.is_empty());
        assert!(
            output
                .rejected_city_candidates
                .records
                .iter()
                .any(|record| {
                    record.display_name == "S U Yorckstr"
                        && record.resolution
                            == RejectedCityCandidateResolution::UnresolvedStationOnly
                })
        );

        let _ = fs::remove_file(zip_path);
    }

    #[test]
    fn unresolved_route_like_cluster_uses_clean_parent_display_name() {
        let zip_path = write_test_gtfs_zip(
            "aetrain-gtfs-basic-route-like-parent-name-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:GOLDAU,Goldau A4,47.0495,8.5460,1,\n",
                ),
                ("routes.txt", "route_id,route_type\nR1,2\n"),
                ("trips.txt", "route_id,trip_id\nR1,T1\n"),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:05:00,StopArea:GOLDAU,1\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");

        let output = build_gtfs_basic_dataset(
            &zip_path,
            "ch-gtfs",
            "CH",
            "test-version",
            "2026-05-12T10:00:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("gtfs basic dataset should build");

        assert_eq!(output.summary.city_count, 1);
        assert_eq!(output.cities[0].display_name, "Goldau");
        assert!(
            output.cities[0]
                .aliases
                .iter()
                .any(|alias| alias == "Goldau A4")
        );
        assert!(
            output
                .rejected_city_candidates
                .records
                .iter()
                .any(|record| {
                    record.display_name == "Goldau A4"
                        && record.resolution
                            == RejectedCityCandidateResolution::UnresolvedReferenceGap
                })
        );

        let _ = fs::remove_file(zip_path);
    }

    #[test]
    fn urban_parent_resolution_avoids_distant_generic_city_fallbacks() {
        let child_location = crate::test_util::point(52.1500, 8.6300);
        let cluster_details = vec![
            (
                "child".to_string(),
                "Herford Bahnhof Zob".to_string(),
                child_location,
                CityEligibility::UrbanInterchangeOrHub {
                    parent_key: Some("herford".to_string()),
                },
                2,
            ),
            (
                "generic-d".to_string(),
                "D".to_string(),
                crate::test_util::point(52.1505, 8.6310),
                CityEligibility::Eligible,
                25,
            ),
            (
                "bielefeld".to_string(),
                "Bielefeld".to_string(),
                crate::test_util::point(52.0302, 8.5325),
                CityEligibility::Eligible,
                40,
            ),
        ];

        assert_eq!(
            resolve_gtfs_basic_urban_parent_cluster_key(
                "child",
                Some("herford"),
                child_location,
                &cluster_details,
            ),
            None
        );
    }

    fn delfi_route(route_id: &str, route_type: i16, short_name: Option<&str>) -> GtfsRouteRow {
        GtfsRouteRow {
            route_id: route_id.to_string(),
            route_type,
            route_short_name: short_name.map(str::to_string),
        }
    }

    #[test]
    fn german_route_policy_rejects_bus_and_urban_transit_route_ids() {
        let bus_route = delfi_route("de:VBB:12063036|Bus|686:_", 106, None);
        let urban_route = delfi_route("de:VBB:11000000|U-Ba", 400, None);
        let rail_route = delfi_route("7138187_109", 109, None);
        assert!(!is_supported_rail_route(&bus_route, "de-delfi-gtfs"));
        assert!(!is_supported_rail_route(&urban_route, "de-delfi-gtfs"));
        assert!(is_supported_rail_route(&rail_route, "de-delfi-gtfs"));
    }

    #[test]
    fn german_route_policy_keeps_regional_trains_on_generic_railway_types() {
        // Route ids and names from the 2026-11 DELFI feed: the RB/RE lines
        // through Dillenburg are route_type 100, RE20 (NASA) is 106.
        for route in [
            delfi_route("5587115_100", 100, Some("RB40")),
            delfi_route("162030_100", 100, Some("RE99")),
            delfi_route("de:nasa:15|RZug|RE20:DBRegio_D_D_106", 106, Some("RE20")),
            delfi_route("162216_100", 100, Some("A1")),
            delfi_route("7137717_106", 106, Some("6")),
            delfi_route("7150787_100", 100, Some("82")),
        ] {
            assert!(
                is_supported_rail_route(&route, "de-delfi-gtfs"),
                "{} should be rail",
                route.route_id
            );
        }
    }

    #[test]
    fn german_route_policy_rejects_buses_tagged_as_generic_railway() {
        for route in [
            delfi_route("de:vgn:700_877:0-r_100", 100, Some("877")),
            delfi_route("de:vrn:02841:_100", 100, Some("841")),
            delfi_route("de:rvv:20:_100", 100, Some("20")),
            delfi_route("de:nvm:rg|Bus|831:26-r_100", 100, Some("831")),
            delfi_route("7146925_3", 3, Some("EV")),
        ] {
            assert!(
                !is_supported_rail_route(&route, "de-delfi-gtfs"),
                "{} should not be rail",
                route.route_id
            );
        }
    }

    #[test]
    fn gtfs_basic_stem_rejects_low_signal_single_token_prefixes() {
        let stations = vec![
            GtfsStationArea {
                station_key: "s1".to_string(),
                display_name: "Bad Gastein Bahnhof".to_string(),
                location: crate::test_util::point(47.116, 13.134),
                uic_code: None,
            },
            GtfsStationArea {
                station_key: "s2".to_string(),
                display_name: "Bad Hofgastein Bahnhof".to_string(),
                location: crate::test_util::point(47.172, 13.100),
                uic_code: None,
            },
        ];

        let stems = derive_gtfs_basic_city_stems(&stations);
        assert_eq!(
            stems.get("s1").map(String::as_str),
            Some("bad gastein bahnhof")
        );
        assert_eq!(
            stems.get("s2").map(String::as_str),
            Some("bad hofgastein bahnhof")
        );
    }

    #[test]
    fn gtfs_basic_stem_rejects_generic_s_u_prefix() {
        let stations = vec![
            GtfsStationArea {
                station_key: "s1".to_string(),
                display_name: "S+U Westhafen (Berlin)".to_string(),
                location: crate::test_util::point(52.5350, 13.3440),
                uic_code: None,
            },
            GtfsStationArea {
                station_key: "s2".to_string(),
                display_name: "S+U Gesundbrunnen Bhf (Berlin)".to_string(),
                location: crate::test_util::point(52.5493, 13.3884),
                uic_code: None,
            },
        ];

        let stems = derive_gtfs_basic_city_stems(&stations);
        assert_ne!(stems.get("s1").map(String::as_str), Some("s u"));
        assert_ne!(stems.get("s2").map(String::as_str), Some("s u"));
    }

    fn area(key: &str, name: &str, lat: f64, lon: f64) -> GtfsStationArea {
        GtfsStationArea {
            station_key: key.to_string(),
            display_name: name.to_string(),
            location: crate::test_util::point(lat, lon),
            uic_code: None,
        }
    }

    #[test]
    fn gtfs_city_basis_name_drops_urban_mode_prefix() {
        assert_eq!(
            gtfs_city_basis_name("S Potsdam Hauptbahnhof"),
            "Potsdam Hauptbahnhof"
        );
        // The interchange marker is read by the eligibility rules: kept.
        assert_eq!(
            gtfs_city_basis_name("S+U Berlin Hauptbahnhof"),
            "S+U Berlin Hauptbahnhof"
        );
        assert_eq!(gtfs_city_basis_name("S U Yorckstr"), "S U Yorckstr");
        assert_eq!(
            gtfs_city_basis_name("S Spandau Bhf (Berlin)"),
            "Berlin Spandau Bhf"
        );
        assert_eq!(gtfs_city_basis_name("U Alexanderplatz"), "U Alexanderplatz");
        // Near misses: not a standalone upper-case mode token.
        assert_eq!(gtfs_city_basis_name("'s-Hertogenbosch"), "'s-Hertogenbosch");
        assert_eq!(gtfs_city_basis_name("S-chanf"), "S-chanf");
        assert_eq!(gtfs_city_basis_name("Sargans"), "Sargans");
        assert_eq!(gtfs_city_basis_name("s Gravenhage"), "s Gravenhage");
        // Without a mode prefix a trailing parenthesis is a region qualifier.
        assert_eq!(gtfs_city_basis_name("Landau (Pfalz)"), "Landau (Pfalz)");
    }

    #[test]
    fn gtfs_basic_stem_ignores_urban_mode_prefix() {
        let stations = vec![
            area("p1", "S Potsdam Hauptbahnhof", 52.3919, 13.0667),
            area("p2", "Potsdam, Charlottenhof Bahnhof", 52.3929, 13.0367),
            area("b1", "S Spandau Bhf (Berlin)", 52.5346, 13.1978),
            area("b2", "S Ostbahnhof (Berlin)", 52.5107, 13.4351),
        ];
        let stems = derive_gtfs_basic_city_stems(&stations);
        assert_eq!(stems.get("p1").map(String::as_str), Some("potsdam"));
        assert_eq!(stems.get("p2").map(String::as_str), Some("potsdam"));
        assert_eq!(stems.get("b1").map(String::as_str), Some("berlin"));
        assert_eq!(stems.get("b2").map(String::as_str), Some("berlin"));
    }

    #[test]
    fn gtfs_basic_stem_never_cuts_at_a_connector_or_before_an_elision() {
        let stations = vec![
            area("o1", "Château-d'Oex", 46.4749, 7.1322),
            area("o2", "Château-d'Oex La Palaz", 46.4759, 7.1438),
            area("h1", "Château-d'Hauteville", 46.4685, 6.8653),
        ];
        let stems = derive_gtfs_basic_city_stems(&stations);
        assert_eq!(stems.get("o1").map(String::as_str), Some("chateau d oex"));
        // "chateau d oex la" ends on a connector and "chateau" stops before an
        // elision: the halt keeps its full name rather than "chateau d".
        assert_eq!(
            stems.get("o2").map(String::as_str),
            Some("chateau d oex la palaz")
        );
        assert_eq!(
            stems.get("h1").map(String::as_str),
            Some("chateau d hauteville")
        );
        // Near miss: a hyphenated district still groups under its town.
        let stations = vec![
            area("t1", "Trier, Hauptbahnhof", 49.7568, 6.6525),
            area("t2", "Trier-Zewen", 49.7200, 6.5809),
        ];
        let stems = derive_gtfs_basic_city_stems(&stations);
        assert_eq!(stems.get("t2").map(String::as_str), Some("trier"));
        assert!(!is_usable_city_name_prefix("neustift b"));
        assert!(is_usable_city_name_prefix("neustift b passau"));
    }

    #[test]
    fn derive_city_display_name_strips_station_suffixes() {
        assert_eq!(
            derive_city_display_name(&["Luxembourg Gare Centrale".to_string()]),
            "Luxembourg"
        );
        assert_eq!(
            derive_city_display_name(&["Aalen Hauptbahnhof".to_string()]),
            "Aalen"
        );
    }

    #[test]
    fn gtfs_basic_dataset_reads_archives_with_a_common_root_folder() {
        let zip_path = write_test_gtfs_zip(
            "aetrain-gtfs-basic-rooted-test.zip",
            &[
                (
                    "GTFS_Fahrplan_2026/stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
AT:WIE,WIEN HBF,48.1850,16.3740,1,\n\
AT:SZG,SALZBURG HBF,47.8133,13.0458,1,\n",
                ),
                (
                    "GTFS_Fahrplan_2026/routes.txt",
                    "route_id,route_type\nR1,2\n",
                ),
                ("GTFS_Fahrplan_2026/trips.txt", "route_id,trip_id\nR1,T1\n"),
                (
                    "GTFS_Fahrplan_2026/stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:05:00,AT:WIE,1\n\
T1,10:30:00,10:35:00,AT:SZG,2\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");

        let output = build_gtfs_basic_dataset(
            &zip_path,
            "at-oebb-gtfs",
            "AT",
            "test-version",
            "2026-05-09T10:00:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("rooted GTFS archive should build");

        assert_eq!(output.summary.city_count, 2);
        assert_eq!(output.summary.station_count, 2);
        assert_eq!(output.summary.edge_count, 1);
        assert_eq!(output.edge_geometries.geometries.len(), 1);

        let _ = fs::remove_file(zip_path);
    }

    #[test]
    fn gtfs_basic_dataset_trims_padded_headers_and_values() {
        let zip_path = write_test_gtfs_zip(
            "aetrain-gtfs-basic-padded-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
12006,Zaragoza Delicias,41.6586576,-0.9112693,1,\n\
12005,Calatayud,41.353249,-1.643768,1,\n",
                ),
                (
                    "routes.txt",
                    "route_id,route_type,route_short_name\n10T0001C1  ,2,C1  \n",
                ),
                (
                    "trips.txt",
                    "route_id,trip_id\n10T0001C1  ,1026S27616C8b\n",
                ),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence                                                                                             \n\
1026S27616C8b,11:28:00,11:31:00,12006,010                                                                                                             \n\
1026S27616C8b,12:35:00,12:35:00,12005,011                                                                                                             \n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");

        let output = build_gtfs_basic_dataset(
            &zip_path,
            "es-renfe-cercanias-gtfs",
            "ES",
            "test-version",
            "2026-05-09T10:30:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("padded GTFS archive should build");

        assert_eq!(output.summary.city_count, 2);
        assert_eq!(output.summary.edge_count, 1);

        let _ = fs::remove_file(zip_path);
    }

    #[test]
    fn fixture_gtfs_derives_itinerary_fields_end_to_end() {
        // T1/T2 run Mon-Fri (so on the representative Wednesday), T3 only on
        // weekends; T1 is the fastest.
        let zip_path = write_test_gtfs_zip(
            "aetrain-itinerary-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:OCE8727100,Paris Nord,48.8809,2.3553,1,\n\
StopArea:OCE8772319,Lyon Part Dieu,45.7604,4.8599,1,\n",
                ),
                (
                    "agency.txt",
                    "agency_id,agency_name,agency_url,agency_timezone\nA1,SNCF Voyageurs,https://x.example,Europe/Paris\n",
                ),
                (
                    "routes.txt",
                    "route_id,agency_id,route_short_name,route_long_name,route_type\nR1,A1,TGV INOUI,,2\n",
                ),
                (
                    "trips.txt",
                    "route_id,trip_id,service_id\nR1,T1,WK\nR1,T2,WK\nR1,T3,WE\n",
                ),
                (
                    "calendar.txt",
                    "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\n\
WK,1,1,1,1,1,0,0,20260101,20261231\n\
WE,0,0,0,0,0,1,1,20260101,20261231\n",
                ),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,06:00:00,06:00:00,StopArea:OCE8727100,1\n\
T1,08:00:00,08:00:00,StopArea:OCE8772319,2\n\
T2,17:30:00,17:30:00,StopArea:OCE8727100,1\n\
T2,19:30:00,19:30:00,StopArea:OCE8772319,2\n\
T3,09:00:00,09:00:00,StopArea:OCE8727100,1\n\
T3,11:00:00,11:00:00,StopArea:OCE8772319,2\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");
        let stations_csv_path = write_text_file(
            "aetrain-itinerary-stations-test.csv",
            "id,nom,position_geographique,codeinsee,codes_uic\n\
ref-paris-nord,Paris Nord,\"48.8809,2.3553\",75056,8727100\n\
ref-lyon-part-dieu,Lyon Part Dieu,\"45.7604,4.8599\",69123,8772319\n",
        )
        .expect("station reference CSV should be created");

        let output = build_sncf_dataset(
            &zip_path,
            &stations_csv_path,
            None,
            "sncf-fr-gtfs",
            "sncf-fr-stations",
            None,
            "test-version",
            "2026-05-08T18:00:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("sncf dataset should build");

        assert_eq!(output.services.patterns.len(), 1);
        let pattern = &output.services.patterns[0];
        assert_eq!(pattern.agency_name.as_deref(), Some("SNCF Voyageurs"));
        assert_eq!(pattern.route_short_name.as_deref(), Some("TGV INOUI"));
        assert_eq!(pattern.trip_count, 3);
        // 2026-01-01..2026-12-31 -> Wednesday 2026-07-01; the weekend trip is excluded.
        assert_eq!(pattern.representative_weekday.as_deref(), Some("20260701"));
        assert_eq!(pattern.weekday_departure_minutes, vec![360, 1050]);

        let rules = crate::service_rules::ServiceRules::default_rules().unwrap();
        let booking = crate::booking::BookingTable::default_table().unwrap();
        let enriched = crate::edge_enrichment::enrich_edges(
            &output.edges,
            &output.services.patterns,
            &rules,
            &booking,
        );
        assert_eq!(enriched.edges.len(), 1);
        let edge = &enriched.edges[0];
        // Generic route_type 2 + name "TGV INOUI" -> high speed (names are the fallback).
        assert_eq!(edge.service_class, ServiceClass::HighSpeed);
        assert!(!edge.itinerary.night);
        assert_eq!(edge.itinerary.direct, Some(true));
        assert_eq!(edge.change_count_estimate, Some(0));
        assert_eq!(edge.itinerary.frequency_per_weekday, Some(2));
        assert_eq!(edge.itinerary.first_departure.as_deref(), Some("06:00"));
        assert_eq!(edge.itinerary.last_departure.as_deref(), Some("17:30"));
        assert_eq!(edge.itinerary.operators, vec!["SNCF Voyageurs".to_string()]);
        assert_eq!(
            enriched.details.edges[0].operators[0]
                .booking_provider
                .as_deref(),
            Some("sncf-connect")
        );

        let _ = fs::remove_file(zip_path);
        let _ = fs::remove_file(stations_csv_path);
    }

    #[test]
    fn gtfs_basic_non_sncf_feed_yields_operators_and_class() {
        // A German-style feed through the generic gtfs_basic path: the agency
        // name and route name must reach the service pattern, so the enriched
        // edge reports a real operator and class instead of "regional".
        let zip_path = write_test_gtfs_zip(
            "aetrain-db-itinerary-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
S1,Koeln Hbf,50.9430,6.9589,0,\n\
S2,Frankfurt Hbf,50.1070,8.6638,0,\n",
                ),
                (
                    "agency.txt",
                    "agency_id,agency_name,agency_url,agency_timezone\nDB,Deutsche Bahn,https://db.example,Europe/Berlin\n",
                ),
                (
                    "routes.txt",
                    "route_id,agency_id,route_short_name,route_long_name,route_type\nR1,DB,ICE 27,,2\n",
                ),
                ("trips.txt", "route_id,trip_id,service_id\nR1,T1,WK\n"),
                (
                    "calendar.txt",
                    "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\n\
WK,1,1,1,1,1,1,1,20260101,20261231\n",
                ),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:00:00,S1,1\n\
T1,09:05:00,09:05:00,S2,2\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");
        let output = build_gtfs_basic_dataset(
            &zip_path,
            "de-db-gtfs",
            "DE",
            "test-version",
            "2026-05-09T10:30:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("gtfs_basic feed should build");
        assert_eq!(output.services.patterns.len(), 1);
        assert_eq!(
            output.services.patterns[0].agency_name.as_deref(),
            Some("Deutsche Bahn")
        );
        let rules = crate::service_rules::ServiceRules::default_rules().unwrap();
        let booking = crate::booking::BookingTable::default_table().unwrap();
        let enriched = crate::edge_enrichment::enrich_edges(
            &output.edges,
            &output.services.patterns,
            &rules,
            &booking,
        );
        let edge = &enriched.edges[0];
        assert_eq!(edge.service_class, ServiceClass::HighSpeed);
        assert_eq!(edge.itinerary.operators, vec!["Deutsche Bahn".to_string()]);
        assert_eq!(edge.itinerary.frequency_per_weekday, Some(1));
        // Station operators come from the feed's agencies, not a hard-coded
        // "SNCF" (which used to label e.g. Werfen Bahnhof in Austria).
        assert_eq!(output.stations.len(), 2);
        for station in &output.stations {
            assert_eq!(
                station.operators,
                vec!["Deutsche Bahn".to_string()],
                "{}",
                station.display_name
            );
        }
        let _ = fs::remove_file(zip_path);
    }

    fn operator_test_pattern(
        agency: Option<&str>,
        trip_count: u32,
        replacement_bus: bool,
        station_ids: &[&str],
    ) -> ServicePatternRecord {
        ServicePatternRecord {
            pattern_id: "p".to_string(),
            source_id: "at-oebb-gtfs".to_string(),
            route_id: "r".to_string(),
            route_type: 2,
            mode: if replacement_bus {
                ServicePatternMode::ReplacementBus
            } else {
                ServicePatternMode::Rail
            },
            replacement_bus,
            trip_count,
            sample_trip_ids: Vec::new(),
            service_ids: Vec::new(),
            headsigns: Vec::new(),
            service_date_count: 0,
            first_service_date: None,
            last_service_date: None,
            stop_count: station_ids.len() as u16,
            mapped_city_count: 0,
            direct_journey_pair_count: 0,
            stops: station_ids
                .iter()
                .enumerate()
                .map(|(index, station_id)| ServicePatternStopRecord {
                    stop_index: index as u16,
                    stop_sequence: index as u32,
                    source_stop_id: (*station_id).to_string(),
                    station_key: (*station_id).to_string(),
                    station_id: Some(StationId::new(*station_id).unwrap()),
                    city_id: None,
                    display_name: (*station_id).to_string(),
                    lat_e5: 0,
                    lon_e5: 0,
                    arrival_seconds: None,
                    departure_seconds: None,
                })
                .collect(),
            agency_name: agency.map(str::to_string),
            route_short_name: None,
            route_long_name: None,
            representative_weekday: None,
            weekday_departure_minutes: Vec::new(),
        }
    }

    #[test]
    fn station_operators_follow_serving_agencies_by_trip_share() {
        let station = |id: &str| Station {
            station_id: StationId::new(id).unwrap(),
            city_id: CityId::new("werfen-at-03ffa377").unwrap(),
            display_name: id.to_string(),
            location: GeoPoint::new(47.47, 13.19).unwrap(),
            rail_anchor_location: None,
            station_kind: aetrain_domain::StationKind::MainlineRail,
            station_scope: aetrain_domain::StationScope::CustomerStation,
            station_complex_id: None,
            wikidata_qid: None,
            uic_code: None,
            aliases: Vec::new(),
            operators: vec!["SNCF".to_string()],
            networks: Vec::new(),
            prominence: None,
            source_refs: Vec::new(),
        };
        let mut stations = vec![
            station("werfen"),
            station("bischofshofen"),
            station("orphan"),
        ];
        let patterns = vec![
            operator_test_pattern(Some("Westbahn"), 3, false, &["werfen", "bischofshofen"]),
            operator_test_pattern(
                Some("ÖBB"),
                20,
                false,
                &["werfen", "werfen", "bischofshofen"],
            ),
            operator_test_pattern(Some("ÖBB"), 5, false, &["bischofshofen"]),
            operator_test_pattern(Some("Postbus"), 99, true, &["werfen"]),
            operator_test_pattern(None, 50, false, &["werfen"]),
        ];
        assign_station_operators(&mut stations, &patterns);
        assert_eq!(stations[0].operators, vec!["ÖBB", "Westbahn"]);
        assert_eq!(stations[1].operators, vec!["ÖBB", "Westbahn"]);
        assert!(stations[2].operators.is_empty());
    }

    #[test]
    fn only_rail_trip_shapes_without_coordinate_gaps_are_loaded() {
        let path = write_test_gtfs_zip(
            "aetrain-filter-shapes.zip",
            &[(
                "shapes.txt",
                "shape_pt_lat,shape_id,shape_pt_lon,shape_pt_sequence\n51,bus,2,1\n52,rail,3,1\n53,gap,4,1\n0,gap,0,2\n54,gap,5,3\n",
            )],
        )
        .unwrap();
        let trips = HashMap::from(["rail", "gap"].map(|id| {
            (
                id.to_string(),
                TripDescriptor {
                    route_id: "R1".into(),
                    route_type: 2,
                    shape_id: Some(id.into()),
                },
            )
        }));
        let shapes = load_gtfs_shapes_from_gtfs(&path, &trips).unwrap();
        assert_eq!(shapes.len(), 1);
        assert_eq!(shapes["rail"].len(), 1);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn sncf_dataset_exports_shape_segment_geometry() {
        let shape = crate::test_util::densified(
            &[
                crate::test_util::point(48.8809, 2.3553),
                crate::test_util::point(48.3000, 2.9000),
                crate::test_util::point(47.3000, 3.7000),
                crate::test_util::point(46.4000, 4.3000),
                crate::test_util::point(45.7604, 4.8599),
            ],
            500.0,
        );
        let shapes_txt =
            std::iter::once("shape_id,shape_pt_lat,shape_pt_lon,shape_pt_sequence\n".to_string())
                .chain(shape.iter().enumerate().map(|(index, point)| {
                    format!("S1,{:.6},{:.6},{}\n", point.lat(), point.lon(), index + 1)
                }))
                .collect::<String>();
        let zip_path = write_test_gtfs_zip(
            "aetrain-shapes-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:OCE8727100,Paris Nord,48.8809,2.3553,1,\n\
StopArea:OCE8772319,Lyon Part Dieu,45.7604,4.8599,1,\n",
                ),
                ("routes.txt", "route_id,route_type\nR1,2\n"),
                ("trips.txt", "route_id,trip_id,shape_id\nR1,T1,S1\n"),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:05:00,StopArea:OCE8727100,1\n\
T1,10:00:00,10:05:00,StopArea:OCE8772319,2\n",
                ),
                ("shapes.txt", shapes_txt.as_str()),
            ],
        )
        .expect("test GTFS zip should be created");
        let stations_csv_path = write_text_file(
            "aetrain-stations-test.csv",
            "id,nom,position_geographique,codeinsee,codes_uic\n\
ref-paris-nord,Paris Nord,\"48.8809,2.3553\",75056,8727100\n\
ref-lyon-part-dieu,Lyon Part Dieu,\"45.7604,4.8599\",69123,8772319\n",
        )
        .expect("station reference CSV should be created");

        let output = build_sncf_dataset(
            &zip_path,
            &stations_csv_path,
            None,
            "sncf-fr-gtfs",
            "sncf-fr-stations",
            None,
            "test-version",
            "2026-05-08T18:00:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("sncf dataset should build");

        assert_eq!(output.summary.edge_count, 1);
        assert_eq!(output.edge_geometries.geometries.len(), 1);
        assert_eq!(
            output.edge_geometries.geometries[0].source,
            EdgeGeometrySource::GtfsShapeSegment
        );
        assert!(output.edge_geometries.geometries[0].points.len() >= 3);

        let _ = fs::remove_file(zip_path);
        let _ = fs::remove_file(stations_csv_path);
    }

    #[test]
    fn sncf_dataset_filters_car_ter_coach_trips() {
        let zip_path = write_test_gtfs_zip(
            "aetrain-sncf-car-ter-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:OCE87174003,Châlons-en-Champagne,48.955252,4.348656,1,\n\
StopArea:OCE87118000,Troyes,48.296069,4.065281,1,\n\
StopPoint:OCECar TER-87174003,Châlons-en-Champagne,48.955252,4.348656,0,StopArea:OCE87174003\n\
StopPoint:OCECar TER-87118000,Troyes,48.296069,4.065281,0,StopArea:OCE87118000\n",
                ),
                ("routes.txt", "route_id,route_type\nR1,2\n"),
                ("trips.txt", "route_id,trip_id\nR1,T1\n"),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,10:30:00,10:30:00,StopPoint:OCECar TER-87118000,1\n\
T1,11:40:00,11:40:00,StopPoint:OCECar TER-87174003,2\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");
        let stations_csv_path = write_text_file(
            "aetrain-sncf-car-ter-stations-test.csv",
            "id,nom,position_geographique,codeinsee,codes_uic\n\
ref-chalons,Châlons-en-Champagne,\"48.955252,4.348656\",51108,87174003\n\
ref-troyes,Troyes,\"48.296069,4.065281\",10387,87118000\n",
        )
        .expect("station reference CSV should be created");

        let output = build_sncf_dataset(
            &zip_path,
            &stations_csv_path,
            None,
            "sncf-fr-gtfs",
            "sncf-fr-stations",
            None,
            "test-version",
            "2026-05-08T18:00:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("sncf dataset should build");

        assert_eq!(output.summary.city_count, 0);
        assert_eq!(output.summary.station_count, 0);
        assert_eq!(output.summary.edge_count, 0);
        assert!(output.edge_geometries.geometries.is_empty());
        assert_eq!(output.services.patterns.len(), 1);
        assert_eq!(
            output.services.patterns[0].mode,
            ServicePatternMode::ReplacementBus
        );
        assert!(output.services.patterns[0].replacement_bus);
        assert_eq!(output.services.patterns[0].direct_journey_pair_count, 0);

        let _ = fs::remove_file(zip_path);
        let _ = fs::remove_file(stations_csv_path);
    }

    #[test]
    fn sncf_dataset_prefers_rfn_geometry_over_shape_segments() {
        let zip_path = write_test_gtfs_zip(
            "aetrain-rfn-authority-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:OCE8727100,Paris Nord,48.8809,2.3553,1,\n\
StopArea:OCE8772319,Lyon Part Dieu,45.7604,4.8599,1,\n",
                ),
                ("routes.txt", "route_id,route_type\nR1,2\n"),
                ("trips.txt", "route_id,trip_id,shape_id\nR1,T1,S1\n"),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:05:00,StopArea:OCE8727100,1\n\
T1,10:00:00,10:05:00,StopArea:OCE8772319,2\n",
                ),
                (
                    "shapes.txt",
                    "shape_id,shape_pt_lat,shape_pt_lon,shape_pt_sequence\n\
S1,48.8809,2.3553,1\n\
S1,45.7604,4.8599,2\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");
        let stations_csv_path = write_text_file(
            "aetrain-rfn-authority-stations-test.csv",
            "id,nom,position_geographique,codeinsee,codes_uic\n\
ref-paris-nord,Paris Nord,\"48.8809,2.3553\",75056,8727100\n\
ref-lyon-part-dieu,Lyon Part Dieu,\"45.7604,4.8599\",69123,8772319\n",
        )
        .expect("station reference CSV should be created");
        let rail_geojson_path = write_text_file(
            "aetrain-rfn-authority-lines-test.geojson",
            r#"{
  "type": "FeatureCollection",
  "features": [
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE"},
      "geometry": {
        "type": "LineString",
        "coordinates": [
          [2.3553, 48.8809],
          [2.9000, 48.3000],
          [3.7000, 47.3000],
          [4.3000, 46.4000],
          [4.8599, 45.7604]
        ]
      }
    }
  ]
}"#,
        )
        .expect("rail geojson should be created");

        let output = build_sncf_dataset(
            &zip_path,
            &stations_csv_path,
            Some(&rail_geojson_path),
            "sncf-fr-gtfs",
            "sncf-fr-stations",
            Some("sncf-fr-rfn-lines"),
            "test-version",
            "2026-05-08T18:00:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("sncf dataset should build");

        assert_eq!(output.summary.edge_count, 1);
        assert_eq!(
            output.edge_geometries.geometries[0].source,
            EdgeGeometrySource::InfrastructureGraphFallback
        );
        assert!(
            output.edge_geometries.geometries[0]
                .provenance
                .iter()
                .any(|entry| entry == "geometry:sncf-fr-rfn-lines")
        );
        assert!(output.edge_geometries.geometries[0].points.len() >= 3);

        let _ = fs::remove_file(zip_path);
        let _ = fs::remove_file(stations_csv_path);
        let _ = fs::remove_file(rail_geojson_path);
    }

    #[test]
    fn sncf_dataset_rejects_absurd_rfn_geometry_detours() {
        let zip_path = write_test_gtfs_zip(
            "aetrain-rfn-detour-rejection-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:OCE87543009,Orléans,47.907891,1.904242,1,\n\
StopArea:OCE87543116,Saint-Cyr-en-Val,47.819215,1.947581,1,\n",
                ),
                ("routes.txt", "route_id,route_type\nR1,2\n"),
                ("trips.txt", "route_id,trip_id\nR1,T1\n"),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:05:00,StopArea:OCE87543009,1\n\
T1,08:08:00,08:09:00,StopArea:OCE87543116,2\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");
        let stations_csv_path = write_text_file(
            "aetrain-rfn-detour-rejection-stations-test.csv",
            "id,nom,position_geographique,codeinsee,codes_uic\n\
ref-orleans,Orléans,\"47.907891,1.904242\",45234,87543009\n\
ref-saint-cyr,Saint-Cyr-en-Val,\"47.819215,1.947581\",45272,87543116\n",
        )
        .expect("station reference CSV should be created");
        let rail_geojson_path = write_text_file(
            "aetrain-rfn-detour-rejection-lines-test.geojson",
            r#"{
  "type": "FeatureCollection",
  "features": [
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE"},
      "geometry": {
        "type": "LineString",
        "coordinates": [
          [1.904242, 47.907891],
          [0.100000, 47.300000],
          [1.947581, 47.819215]
        ]
      }
    }
  ]
}"#,
        )
        .expect("rail geojson should be created");

        let output = build_sncf_dataset(
            &zip_path,
            &stations_csv_path,
            Some(&rail_geojson_path),
            "sncf-fr-gtfs",
            "sncf-fr-stations",
            Some("sncf-fr-rfn-lines"),
            "test-version",
            "2026-05-08T18:00:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("sncf dataset should build");

        assert_eq!(output.summary.edge_count, 1);
        assert_eq!(
            output.edge_geometries.geometries[0].source,
            EdgeGeometrySource::StraightLineFallback
        );
        assert_eq!(output.edge_geometries.geometries[0].points.len(), 2);

        let _ = fs::remove_file(zip_path);
        let _ = fs::remove_file(stations_csv_path);
        let _ = fs::remove_file(rail_geojson_path);
    }

    #[test]
    fn calendar_txt_weekday_masks_combine_with_calendar_date_exceptions() {
        // 2026-05-04 is a Monday. WEEK runs Mon-Fri for two weeks (10 days), minus one
        // removed day, plus one added Saturday; ONLY_ADDS has no calendar.txt row;
        // GONE loses every date and disappears.
        let zip_path = write_test_gtfs_zip(
            "aetrain-calendar-txt-test.zip",
            &[
                (
                    "calendar.txt",
                    "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\n\
WEEK,1,1,1,1,1,0,0,20260504,20260515\n\
GONE,0,0,0,0,0,0,1,20260503,20260503\n",
                ),
                (
                    "calendar_dates.txt",
                    "service_id,date,exception_type\n\
WEEK,20260506,2\n\
WEEK,20260516,1\n\
WEEK,20260601,2\n\
GONE,20260503,2\n\
ONLY_ADDS,20260701,1\n\
ONLY_ADDS,20260702,1\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");
        let summaries = load_service_calendar_summaries_from_gtfs(&zip_path)
            .expect("calendar summaries should load");
        let _ = fs::remove_file(zip_path);

        let week = &summaries["WEEK"];
        assert_eq!(week.date_count, 10, "10 weekdays - 1 removed + 1 added");
        assert_eq!(week.first_date.as_deref(), Some("20260504"));
        assert_eq!(week.last_date.as_deref(), Some("20260516"));
        let adds = &summaries["ONLY_ADDS"];
        assert_eq!(adds.date_count, 2);
        assert_eq!(adds.first_date.as_deref(), Some("20260701"));
        assert!(!summaries.contains_key("GONE"));
    }

    #[test]
    fn calendar_txt_expansion_budget_is_enforced() {
        let csv = "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\n\
A,1,1,1,1,1,1,1,20260101,20260110\n\
B,1,1,1,1,1,1,1,20260101,20260110\n";
        let mut days = HashMap::new();
        expand_gtfs_calendar(csv.as_bytes(), &mut days, 20).expect("exactly on budget");
        assert_eq!(days["A"].len() + days["B"].len(), 20);
        let mut days = HashMap::new();
        let error = expand_gtfs_calendar(csv.as_bytes(), &mut days, 19)
            .expect_err("one day over budget must fail");
        let message = format!("{error:#}");
        assert!(message.contains("service-days") && message.contains("service B"));
    }

    #[test]
    fn gtfs_day_conversion_round_trips() {
        for text in ["19700101", "20000229", "20261231", "20240229", "21000301"] {
            let day = parse_gtfs_day(text).expect("valid date");
            assert_eq!(format_gtfs_day(day), text);
        }
        assert_eq!(parse_gtfs_day("19700101"), Some(0));
        assert_eq!(parse_gtfs_day("20261301"), None);
        assert_eq!(parse_gtfs_day("2026-05-01"), None);
    }

    #[test]
    fn sncf_dataset_uses_rfn_geometry_when_shapes_are_missing() {
        let zip_path = write_test_gtfs_zip(
            "aetrain-rfn-fallback-test.zip",
            &[
                (
                    "stops.txt",
                    "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:OCE8727100,Paris Nord,48.8809,2.3553,1,\n\
StopArea:OCE8772319,Lyon Part Dieu,45.7604,4.8599,1,\n",
                ),
                ("routes.txt", "route_id,route_type\nR1,2\n"),
                ("trips.txt", "route_id,trip_id\nR1,T1\n"),
                (
                    "stop_times.txt",
                    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:05:00,StopArea:OCE8727100,1\n\
T1,10:00:00,10:05:00,StopArea:OCE8772319,2\n",
                ),
            ],
        )
        .expect("test GTFS zip should be created");
        let stations_csv_path = write_text_file(
            "aetrain-rfn-stations-test.csv",
            "id,nom,position_geographique,codeinsee,codes_uic\n\
ref-paris-nord,Paris Nord,\"48.8809,2.3553\",75056,8727100\n\
ref-lyon-part-dieu,Lyon Part Dieu,\"45.7604,4.8599\",69123,8772319\n",
        )
        .expect("station reference CSV should be created");
        let rail_geojson_path = write_text_file(
            "aetrain-rfn-lines-test.geojson",
            r#"{
  "type": "FeatureCollection",
  "features": [
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE"},
      "geometry": {
        "type": "LineString",
        "coordinates": [
          [2.3553, 48.8809],
          [2.9000, 48.3000],
          [3.7000, 47.3000],
          [4.3000, 46.4000],
          [4.8599, 45.7604]
        ]
      }
    }
  ]
}"#,
        )
        .expect("rail geojson should be created");

        let output = build_sncf_dataset(
            &zip_path,
            &stations_csv_path,
            Some(&rail_geojson_path),
            "sncf-fr-gtfs",
            "sncf-fr-stations",
            Some("sncf-fr-rfn-lines"),
            "test-version",
            "2026-05-08T18:00:00Z",
            Vec::new(),
            &ManualOverrideRegistry::default(),
        )
        .expect("sncf dataset should build");

        assert_eq!(output.summary.edge_count, 1);
        assert_eq!(
            output.edge_geometries.geometries[0].source,
            EdgeGeometrySource::InfrastructureGraphFallback
        );
        assert!(
            output.edge_geometries.geometries[0]
                .provenance
                .iter()
                .any(|entry| entry == "geometry:sncf-fr-rfn-lines")
        );
        assert!(output.edge_geometries.geometries[0].points.len() >= 3);

        let _ = fs::remove_file(zip_path);
        let _ = fs::remove_file(stations_csv_path);
        let _ = fs::remove_file(rail_geojson_path);
    }

    #[test]
    fn rejects_impossible_direct_edge_speeds() {
        assert!(direct_edge_speed_is_physically_impossible(
            crate::test_util::point(47.0, 2.0),
            crate::test_util::point(48.0, 2.0),
            10,
        ));
        assert!(!direct_edge_speed_is_physically_impossible(
            crate::test_util::point(47.0, 2.0),
            crate::test_util::point(47.1, 2.0),
            10,
        ));
    }

    fn stop_visit(station: &str, city: &str, lat: f64, lon: f64, departure: u32) -> StopVisit {
        StopVisit {
            station_key: station.to_string(),
            city_id: CityId::new(city).expect("valid city id"),
            departure_seconds: departure,
            stop_sequence: 0,
            location: crate::test_util::point(lat, lon),
        }
    }

    #[test]
    fn impossible_stop_times_are_interpolated_over_a_plausible_span() {
        // Entur's SJ night train: Örnsköldsvik 25:02, Nordmaling 25:03,
        // Umeå Östra 25:04 (98 km in 2 min), Umeå C 26:08.
        let ornskoldsvik = stop_visit("orn", "ornskoldsvik-se", 63.2909, 18.7153, 90_120);
        let nordmaling = stop_visit("nor", "nordmaling-se", 63.5686, 19.5036, 90_180);
        let umea_ostra = stop_visit("umo", "umea-se", 63.8203, 20.2867, 90_240);
        let umea_c = stop_visit("umc", "umea-se", 63.8285, 20.2650, 94_080);
        let run = ImpossibleRun {
            anchor: ornskoldsvik.clone(),
            stops: vec![nordmaling.clone()],
        };
        // Umeå Östra at 25:04 still leaves the span impossible.
        assert!(run.interpolate_to(&umea_ostra, 90_240).is_none());
        let run = ImpossibleRun {
            anchor: ornskoldsvik.clone(),
            stops: vec![nordmaling.clone(), umea_ostra.clone()],
        };
        let hops = run
            .interpolate_to(&umea_c, 94_080)
            .expect("66 min for 100 km is plausible");
        assert_eq!(hops.len(), 3);
        assert!(hops.iter().all(|minutes| *minutes >= 1));
        assert!((65..=67).contains(&hops.iter().sum::<u32>()));

        let station_key_confidence = HashMap::new();
        let city_country_by_id = HashMap::new();
        let shapes_by_id = HashMap::new();
        let mut recorder = HopRecorder {
            gtfs_source_id: "no-entur-netex",
            source_country_code: "SE",
            city_country_by_id: &city_country_by_id,
            station_key_confidence: &station_key_confidence,
            shapes_by_id: &shapes_by_id,
            primary_router: None,
            fallback_router: None,
            light_rail_router: None,
            out_of_service_router: None,
            unroutable_hops_are_road_replacement: false,
            road_replacement_hops: BTreeSet::new(),
            edge_map: BTreeMap::new(),
        };
        let trip = TripDescriptor {
            route_id: "SJ-94".to_string(),
            route_type: 2,
            shape_id: None,
        };
        let mut issues = Vec::new();
        recorder.record_interpolated_run(&run, &umea_c, &hops, &trip, &mut issues);
        let key = |from: &StopVisit, to: &StopVisit| (from.city_id.clone(), to.city_id.clone());
        // Two city edges: Umeå Östra and Umeå C are one city.
        assert_eq!(recorder.edge_map.len(), 2);
        let first = &recorder.edge_map[&key(&ornskoldsvik, &nordmaling)];
        let second = &recorder.edge_map[&key(&nordmaling, &umea_ostra)];
        assert!(first.interpolated && second.interpolated);
        assert_eq!(first.duration_min, hops[0]);
        assert_eq!(second.duration_min, hops[1]);
        assert_eq!(issues.len(), 1);

        // An observed hop always wins over an interpolated one, even when
        // slower; an interpolated one never replaces an observed one.
        recorder.record(&ornskoldsvik, &nordmaling, 45, false, &trip, &mut issues);
        assert_eq!(
            recorder.edge_map[&key(&ornskoldsvik, &nordmaling)].duration_min,
            45
        );
        recorder.record(&ornskoldsvik, &nordmaling, 20, true, &trip, &mut issues);
        let observed = &recorder.edge_map[&key(&ornskoldsvik, &nordmaling)];
        assert_eq!(observed.duration_min, 45);
        assert!(!observed.interpolated);
    }

    #[test]
    fn impossible_run_through_a_misplaced_stop_is_never_plausible() {
        // A stop exported at (0, 0) between Wesel and Haldern.
        let wesel = stop_visit("wes", "wesel-de", 51.6587, 6.6178, 3_600);
        let mehrhoog = stop_visit("meh", "mehrhoog-nl", 0.0, 0.0, 3_900);
        let haldern = stop_visit("hal", "haldern-de", 51.7727, 6.4554, 4_200);
        let run = ImpossibleRun {
            anchor: wesel,
            stops: vec![mehrhoog],
        };
        assert!(run.interpolate_to(&haldern, 4_200).is_none());
    }

    #[test]
    fn rejects_foreign_domestic_feed_leakage() {
        assert!(is_foreign_domestic_feed_leakage("CH", "DE", "DE"));
        assert!(!is_foreign_domestic_feed_leakage("CH", "CH", "DE"));
        assert!(!is_foreign_domestic_feed_leakage("CH", "ZZ", "ZZ"));
    }

    fn write_test_gtfs_zip(
        file_name: &str,
        entries: &[(&str, &str)],
    ) -> Result<std::path::PathBuf> {
        let path = crate::test_util::unique_temp_path(file_name);
        let file = fs::File::create(&path)
            .with_context(|| format!("failed to create {}", path.display()))?;
        let mut writer = ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

        for (name, contents) in entries {
            writer
                .start_file(name, options)
                .with_context(|| format!("failed to start zip entry {name}"))?;
            use std::io::Write;
            writer
                .write_all(contents.as_bytes())
                .with_context(|| format!("failed to write zip entry {name}"))?;
        }
        writer.finish().context("failed to finalize GTFS zip")?;
        Ok(path)
    }

    fn write_text_file(file_name: &str, contents: &str) -> Result<std::path::PathBuf> {
        let path = crate::test_util::unique_temp_path(file_name);
        fs::write(&path, contents)
            .with_context(|| format!("failed to write {}", path.display()))?;
        Ok(path)
    }
}

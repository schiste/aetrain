use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineBuildSummary {
    pub city_count: usize,
    pub station_count: usize,
    pub edge_count: usize,
    pub alias_count: usize,
    pub duplicate_count: usize,
    pub issue_count: usize,
    pub counters: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineQualityGateResult {
    pub gate_id: String,
    pub metric: String,
    pub actual: u64,
    pub target: String,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineRegistryMatchReport {
    pub authoritative_city_count: usize,
    pub cities_with_wikidata_qid: usize,
    pub cities_with_population: usize,
    pub stations_with_wikidata_qid: usize,
    pub matched_count: u64,
    pub unmatched_count: u64,
    pub ambiguous_count: u64,
    pub country_correction_count: u64,
    pub station_rescue_count: u64,
    pub station_qid_match_count: u64,
    pub station_qid_applied_count: u64,
    pub station_qid_unmatched_count: u64,
    pub station_qid_conflict_count: u64,
}

/// Rows silently dropped during source ingestion, summed over all inputs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineIngestDropReport {
    pub station_reference_invalid_coordinate_count: u64,
    pub gtfs_invalid_coordinate_row_count: u64,
    pub gtfs_placeholder_station_name_count: u64,
    /// GTFS stops whose station key was already taken (first one wins); includes
    /// ordinary child stops sharing a parent station.
    pub gtfs_duplicate_station_key_count: u64,
}

/// Country-from-geometry, Wikidata enrichment and population coverage
/// counters for the aggregate's cities (all zero for single-country targets).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineCityDataReport {
    /// Cities whose country was checked against the country polygons.
    pub country_geometry_checked_city_count: u64,
    /// Feed country replaced by the geometric country (city id changed too).
    pub country_geometry_corrected_count: u64,
    /// Feed country was unknown (`ZZ`) and filled from geometry.
    pub country_geometry_filled_unknown_count: u64,
    /// Geometry disagreed but the feed country was within border slack.
    pub country_geometry_border_kept_feed_count: u64,
    /// No country polygon within tolerance; feed country kept.
    pub country_geometry_unresolved_count: u64,
    /// Corrections skipped because the corrected city id was taken.
    pub country_geometry_id_collision_count: u64,
    /// Stations lying in a different country than their city (informational).
    pub station_country_geometry_mismatch_count: u64,
    pub wikidata_matched_existing_qid_count: u64,
    pub wikidata_matched_by_name_count: u64,
    pub wikidata_ambiguous_count: u64,
    pub wikidata_qid_conflict_count: u64,
    pub wikidata_unmatched_count: u64,
    pub wikidata_population_filled_count: u64,
    pub wikidata_aliases_added_count: u64,
    pub city_total_count: u64,
    pub city_population_known_count: u64,
    pub city_wikidata_qid_count: u64,
    /// Entries in `city-id-redirects.json`.
    pub city_id_redirect_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineCountryQualityRecord {
    pub country_code: String,
    pub city_count: usize,
    pub station_like_city_count: usize,
    pub zz_city_count: usize,
    pub wikidata_city_count: usize,
    pub population_city_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineCityQualityRecord {
    pub city_id: aetrain_domain::CityId,
    pub display_name: String,
    pub country_code: String,
    pub station_count: usize,
    pub wikidata_qid: Option<String>,
    pub population: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineCloseNodeWithoutEdgeRecord {
    pub from_city_id: aetrain_domain::CityId,
    pub from_display_name: String,
    pub from_country_code: String,
    pub from_station_count: usize,
    pub from_station_like: bool,
    pub from_zero_coordinate: bool,
    pub to_city_id: aetrain_domain::CityId,
    pub to_display_name: String,
    pub to_country_code: String,
    pub to_station_count: usize,
    pub to_station_like: bool,
    pub to_zero_coordinate: bool,
    pub distance_meters: u32,
    pub distance_band: String,
    pub same_country: bool,
    pub graph_connection: String,
    pub name_relation: String,
    pub classification: String,
    pub priority: String,
    pub automation_tier: String,
    pub owner_area: String,
    pub suggested_action: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineCloseNodeWithoutEdgeSummaryRecord {
    pub classification: String,
    pub candidate_count: u64,
    pub min_distance_meters: u32,
    pub max_distance_meters: u32,
    pub same_country_count: u64,
    pub cross_country_count: u64,
    pub connected_within_2_hops_count: u64,
    pub connected_within_3_hops_count: u64,
    pub example_pairs: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineAbbreviationCandidateRecord {
    pub city_id: aetrain_domain::CityId,
    pub display_name: String,
    pub country_code: String,
    pub normalized_name: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineRouteLikeResidualRecord {
    pub city_id: aetrain_domain::CityId,
    pub display_name: String,
    pub country_code: String,
    pub normalized_name: String,
    pub mapping_strategy: Option<String>,
    pub classification: String,
    pub suggested_action: String,
    pub derived_parent_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineRouteGeometryQualityRecord {
    pub from_city_id: aetrain_domain::CityId,
    pub from_display_name: String,
    pub from_country_code: String,
    pub to_city_id: aetrain_domain::CityId,
    pub to_display_name: String,
    pub to_country_code: String,
    pub duration_min: Option<u32>,
    pub geometry_source: EdgeGeometrySource,
    pub point_count: usize,
    pub geometry_resolution_status: String,
    pub provenance: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineRouteGeometryAnomalyRecord {
    pub from_city_id: aetrain_domain::CityId,
    pub from_display_name: String,
    pub to_city_id: aetrain_domain::CityId,
    pub to_display_name: String,
    pub from_country_code: String,
    pub to_country_code: String,
    pub duration_min: Option<u32>,
    pub geometry_source: EdgeGeometrySource,
    pub geometry_distance_km: u32,
    pub direct_distance_km: u32,
    pub detour_ratio_x100: Option<u32>,
    pub implied_speed_kmh: Option<u32>,
    pub anomaly_type: String,
    pub geometry_resolution_status: String,
    pub provenance: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineDomesticGeometryBacklogRecord {
    pub country_code: String,
    pub route_count: usize,
    pub example_routes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineCrossBorderGeometryBacklogRecord {
    pub corridor_id: String,
    pub from_country_code: String,
    pub to_country_code: String,
    pub route_count: usize,
    pub example_routes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineDomesticAuthorityOnboardingHotspotRecord {
    pub country_code: String,
    pub authority_status: String,
    pub source_id: Option<String>,
    pub city_id: aetrain_domain::CityId,
    pub display_name: String,
    pub route_count: u64,
    pub counterpart_examples: Vec<String>,
    pub min_direct_distance_km: u32,
    pub max_direct_distance_km: u32,
    pub suggested_action: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineDomesticAuthorityGapClusterRecord {
    pub country_code: String,
    pub inferred_feed_home_country_code: Option<String>,
    pub feed_source_family: Option<String>,
    pub scope_classification: String,
    pub geometry_resolution_status: String,
    pub authority_status: String,
    pub source_id: Option<String>,
    pub source_ids: Vec<String>,
    pub geometry_source: EdgeGeometrySource,
    pub route_count: u64,
    pub total_direct_distance_km: u64,
    pub max_direct_distance_km: u32,
    pub example_routes: Vec<String>,
    pub city_examples: Vec<String>,
    pub provenance_examples: Vec<String>,
    pub suggested_action: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineDomesticAuthorityGapDetailRecord {
    pub authority_source_id: Option<String>,
    pub authority_source_ids: Vec<String>,
    pub authority_status: String,
    pub country_code: String,
    pub from_city_id: aetrain_domain::CityId,
    pub from_display_name: String,
    pub to_city_id: aetrain_domain::CityId,
    pub to_display_name: String,
    pub direct_distance_km: u32,
    pub duration_min: Option<u32>,
    pub start_snap_distance_m: Option<u32>,
    pub end_snap_distance_m: Option<u32>,
    pub expanded_start_snap_distance_m: Option<u32>,
    pub expanded_end_snap_distance_m: Option<u32>,
    pub bounded_route_found_in_authority_graph: bool,
    pub routed_authority_distance_km: Option<u32>,
    pub routed_authority_point_count: Option<usize>,
    pub routed_authority_detour_ratio_x100: Option<u32>,
    pub routed_authority_implied_speed_kmh: Option<u32>,
    pub authority_gap_reason: String,
    pub suggested_action: String,
    pub provenance: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineCountryGeometryAuthorityRecord {
    pub country_code: String,
    pub status: String,
    pub promoted: bool,
    pub customer_facing: bool,
    pub customer_facing_ready: bool,
    pub customer_facing_blockers: Vec<String>,
    pub source_id: Option<String>,
    pub source_ids: Vec<String>,
    pub missing_domestic_authority_count: u64,
    pub promoted_station_attachment_gap_count: u64,
    pub promoted_topology_no_route_gap_count: u64,
    pub promoted_rejected_implausible_authority_detour_count: u64,
    pub max_promoted_station_attachment_gap_count: Option<u64>,
    pub max_promoted_topology_no_route_gap_count: Option<u64>,
    pub max_promoted_rejected_implausible_authority_detour_count: Option<u64>,
    pub rejected_rail_authority_count: u64,
    pub notes: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineCorridorGeometryAuthorityRecord {
    pub corridor_id: String,
    pub from_country_code: String,
    pub to_country_code: String,
    pub status: String,
    pub promoted: bool,
    pub customer_facing: bool,
    pub customer_facing_ready: bool,
    pub customer_facing_blockers: Vec<String>,
    pub source_id: Option<String>,
    pub cross_border_unresolved_count: u64,
    pub notes: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineRailAuthorityDefectRecord {
    pub source_id: String,
    pub from_city_id: aetrain_domain::CityId,
    pub from_display_name: String,
    pub from_country_code: String,
    pub to_city_id: aetrain_domain::CityId,
    pub to_display_name: String,
    pub to_country_code: String,
    pub direct_distance_km: u32,
    pub geometry_distance_km: u32,
    pub detour_ratio_x100: Option<u32>,
    pub implied_speed_kmh: Option<u32>,
    pub start_snap_distance_m: Option<u32>,
    pub end_snap_distance_m: Option<u32>,
    pub route_found_in_authority_graph: bool,
    pub authority_defect_reason: String,
    pub routed_authority_distance_km: Option<u32>,
    pub routed_authority_point_count: Option<usize>,
    pub provenance: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineRailAuthorityTopologyDefectRecord {
    pub source_id: String,
    pub from_city_id: aetrain_domain::CityId,
    pub from_display_name: String,
    pub from_country_code: String,
    pub to_city_id: aetrain_domain::CityId,
    pub to_display_name: String,
    pub to_country_code: String,
    pub authority_defect_reason: String,
    pub direct_distance_km: u32,
    pub routed_authority_distance_km: Option<u32>,
    pub detour_ratio_x100: Option<u32>,
    pub nearest_start_snap_distance_m: Option<u32>,
    pub nearest_end_snap_distance_m: Option<u32>,
    pub nearest_start_component_id: Option<usize>,
    pub nearest_end_component_id: Option<usize>,
    pub nearest_candidates_same_component: bool,
    pub local_start_candidate_count: usize,
    pub local_end_candidate_count: usize,
    pub expanded_start_candidate_count: usize,
    pub expanded_end_candidate_count: usize,
    pub local_start_component_ids: Vec<usize>,
    pub local_end_component_ids: Vec<usize>,
    pub expanded_start_component_ids: Vec<usize>,
    pub expanded_end_component_ids: Vec<usize>,
    pub bounded_route_found: bool,
    pub bounded_route_distance_km: Option<u32>,
    pub bounded_route_point_count: Option<usize>,
    pub suggested_pipeline_rule: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineShapePlausibilityDefectRecord {
    pub source_id: Option<String>,
    pub from_city_id: aetrain_domain::CityId,
    pub from_display_name: String,
    pub from_country_code: String,
    pub to_city_id: aetrain_domain::CityId,
    pub to_display_name: String,
    pub to_country_code: String,
    pub duration_min: Option<u32>,
    pub direct_distance_km: u32,
    pub geometry_distance_km: u32,
    pub detour_ratio_x100: Option<u32>,
    pub implied_speed_kmh: Option<u32>,
    pub provenance: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelinePromotedDomesticAuthorityGapRecord {
    pub source_id: String,
    pub country_code: String,
    pub from_city_id: aetrain_domain::CityId,
    pub from_display_name: String,
    pub to_city_id: aetrain_domain::CityId,
    pub to_display_name: String,
    pub direct_distance_km: u32,
    pub duration_min: Option<u32>,
    pub start_snap_distance_m: Option<u32>,
    pub end_snap_distance_m: Option<u32>,
    pub route_found_in_authority_graph: bool,
    pub routed_authority_distance_km: Option<u32>,
    pub routed_authority_point_count: Option<usize>,
    pub routed_authority_detour_ratio_x100: Option<u32>,
    pub routed_authority_implied_speed_kmh: Option<u32>,
    pub authority_gap_reason: String,
    pub provenance: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineStationAttachmentAuditRecord {
    pub source_id: String,
    pub country_code: String,
    pub from_city_id: aetrain_domain::CityId,
    pub from_display_name: String,
    pub to_city_id: aetrain_domain::CityId,
    pub to_display_name: String,
    pub direct_distance_km: u32,
    pub duration_min: Option<u32>,
    pub from_city_layer_status: String,
    pub to_city_layer_status: String,
    pub from_registry_resolution_status: String,
    pub to_registry_resolution_status: String,
    pub from_attachment_surface: String,
    pub to_attachment_surface: String,
    pub from_local_candidate_distances_m: Vec<u32>,
    pub to_local_candidate_distances_m: Vec<u32>,
    pub from_expanded_candidate_distances_m: Vec<u32>,
    pub to_expanded_candidate_distances_m: Vec<u32>,
    pub provenance: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineAuthorityAttachmentCoverageClusterRecord {
    pub source_id: String,
    pub country_code: String,
    pub city_id: aetrain_domain::CityId,
    pub display_name: String,
    pub city_layer_status: String,
    pub registry_resolution_status: String,
    pub attachment_surface: String,
    pub route_count: u64,
    pub counterpart_examples: Vec<String>,
    pub min_direct_distance_km: u32,
    pub max_direct_distance_km: u32,
    pub local_candidate_distances_m: Vec<u32>,
    pub expanded_candidate_distances_m: Vec<u32>,
    pub suggested_action: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineAuthorityDetourCorridorRecord {
    pub source_id: String,
    pub from_country_code: String,
    pub to_country_code: String,
    pub corridor_key: String,
    pub route_count: u64,
    pub example_routes: Vec<String>,
    pub min_direct_distance_km: u32,
    pub max_direct_distance_km: u32,
    pub min_routed_authority_distance_km: u32,
    pub max_routed_authority_distance_km: u32,
    pub min_detour_ratio_x100: u32,
    pub max_detour_ratio_x100: u32,
    pub max_snap_distance_m: u32,
    pub recommended_policy: String,
    pub policy_reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineCustomerFacingCountryBacklogRecord {
    pub country_code: String,
    pub source_id: Option<String>,
    pub release_blocked: bool,
    pub blocker_score: u64,
    pub blocker_reasons: Vec<String>,
    pub next_actions: Vec<String>,
    pub missing_domestic_authority_count: u64,
    pub station_attachment_gap_count: u64,
    pub topology_no_route_gap_count: u64,
    pub rejected_implausible_authority_detour_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineCustomerFacingCorridorBacklogRecord {
    pub corridor_id: String,
    pub source_id: Option<String>,
    pub release_blocked: bool,
    pub blocker_score: u64,
    pub blocker_reasons: Vec<String>,
    pub next_actions: Vec<String>,
    pub cross_border_unresolved_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineCustomerFacingReleaseBacklogSummary {
    pub customer_facing_target_enabled: bool,
    pub customer_facing_edge_count: u64,
    pub release_ready_country_count: u64,
    pub blocked_country_count: u64,
    pub release_ready_corridor_count: u64,
    pub blocked_corridor_count: u64,
    pub highest_priority_country: Option<String>,
    pub highest_priority_corridor: Option<String>,
    pub recommended_next_steps: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineQuarantinedFallbackGapCityRecord {
    pub city_id: aetrain_domain::CityId,
    pub display_name: String,
    pub country_code: String,
    pub station_display_names: Vec<String>,
    pub classification: String,
    pub suggested_action: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineQuarantinedAuthoritativeZeroEdgeCityRecord {
    pub city_id: aetrain_domain::CityId,
    pub display_name: String,
    pub country_code: String,
    pub wikidata_qid: Option<String>,
    pub population: Option<u64>,
    pub station_ids: Vec<aetrain_domain::StationId>,
    pub station_display_names: Vec<String>,
    pub classification: String,
    pub suggested_action: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelinePlainNameFallbackGapRegistryRecord {
    pub city_id: aetrain_domain::CityId,
    pub display_name: String,
    pub country_code: String,
    pub station_display_names: Vec<String>,
    pub registry_resolution_status: String,
    pub registry_city_id: Option<aetrain_domain::CityId>,
    pub registry_display_name: Option<String>,
    pub registry_distance_m: Option<u32>,
    pub suggested_action: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineQuarantinedPromotedAttachmentGapCityRecord {
    pub city_id: aetrain_domain::CityId,
    pub display_name: String,
    pub country_code: String,
    pub station_display_names: Vec<String>,
    pub source_id: String,
    pub local_candidate_distances_m: Vec<u32>,
    pub expanded_candidate_distances_m: Vec<u32>,
    pub classification: String,
    pub suggested_action: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PipelineCityRailProfileArtifact {
    pub profiles: Vec<PipelineCityRailProfileRecord>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PipelineCityRailProfileRecord {
    pub city_id: aetrain_domain::CityId,
    pub map_location: GeoPoint,
    pub anchor_strategy: String,
    pub confidence: String,
    pub terminal_count: usize,
    pub terminal_station_ids: Vec<aetrain_domain::StationId>,
    pub terminal_spread_m: u32,
    pub civic_to_map_distance_m: u32,
    pub terminals: Vec<PipelineCityRailTerminalAnchorRecord>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PipelineCityRailTerminalAnchorRecord {
    pub station_id: Option<aetrain_domain::StationId>,
    pub display_name: Option<String>,
    pub station_location: Option<GeoPoint>,
    pub rail_location: GeoPoint,
    pub station_to_rail_distance_m: Option<u32>,
    pub edge_endpoint_use_count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineCityRailEndpointMismatchRecord {
    pub city_id: aetrain_domain::CityId,
    pub display_name: String,
    pub endpoint_role: String,
    pub other_city_id: aetrain_domain::CityId,
    pub other_display_name: String,
    pub civic_endpoint_distance_m: u32,
    pub map_endpoint_distance_m: u32,
    pub classification: String,
    pub geometry_source: EdgeGeometrySource,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineStationLayerVisibilityRecord {
    pub country_code: String,
    pub city_id: aetrain_domain::CityId,
    pub display_name: String,
    pub station_count: usize,
    pub distinct_station_name_count: usize,
    pub hidden_station_name_count: usize,
    pub station_display_names: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineServiceGraphAuditRecord {
    pub pattern_id: String,
    pub source_id: String,
    pub route_id: String,
    pub route_type: i16,
    pub mode: String,
    pub issue_kind: String,
    pub from_city_id: aetrain_domain::CityId,
    pub from_display_name: String,
    pub to_city_id: aetrain_domain::CityId,
    pub to_display_name: String,
    pub from_stop_index: u16,
    pub to_stop_index: u16,
    pub trip_count: u32,
    pub duration_min: Option<u32>,
    pub intermediate_city_ids: Vec<aetrain_domain::CityId>,
    pub suggested_action: String,
}

/// One country pair of the cross-border connectivity report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineCrossBorderCorridorRecord {
    /// Alphabetically first country code of the pair.
    pub country_a: String,
    pub country_b: String,
    /// Directed edges whose endpoints lie in the two countries.
    pub edge_count: u64,
    /// Distinct unordered city pairs behind those edges.
    pub city_pair_count: u64,
    pub expected: bool,
    pub both_countries_present: bool,
    pub connected_directly: bool,
    /// The two countries share a connected component of the edge graph
    /// (possibly through a third country).
    pub connected_via_graph: bool,
    /// `connected`, `missing` (both present, zero edges) or
    /// `skipped_country_absent`.
    pub status: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineCrossBorderReport {
    pub total_edge_count: u64,
    pub cross_border_edge_count: u64,
    pub cross_border_edge_share_permille: u32,
    pub present_country_count: u64,
    pub expected_corridor_checked_count: u64,
    pub expected_corridor_missing_count: u64,
    pub ignored_expected_corridors: Vec<String>,
    pub corridors: Vec<PipelineCrossBorderCorridorRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineQualityReport {
    pub gate_results: Vec<PipelineQualityGateResult>,
    pub registry_match_report: PipelineRegistryMatchReport,
    pub registry_source_coverage: Option<RegistrySourceCoverageReport>,
    pub identity_safety_report: PipelineIdentitySafetyReport,
    #[serde(default)]
    pub ingest_drop_report: PipelineIngestDropReport,
    #[serde(default)]
    pub city_data_report: PipelineCityDataReport,
    #[serde(default)]
    pub cross_border_connectivity: PipelineCrossBorderReport,
    pub country_quality: Vec<PipelineCountryQualityRecord>,
    pub station_like_cities: Vec<PipelineCityQualityRecord>,
    pub zz_cities: Vec<PipelineCityQualityRecord>,
    pub authoritative_zero_edge_cities: Vec<PipelineCityQualityRecord>,
    /// Zero-edge authoritative cities served only by replacement buses; reported
    /// here instead of failing `authoritative_zero_edge_city_count_zero`.
    #[serde(default)]
    pub replacement_bus_only_cities: Vec<PipelineCityQualityRecord>,
    pub close_node_without_edge_summary: Vec<PipelineCloseNodeWithoutEdgeSummaryRecord>,
    pub close_node_without_edge_candidates: Vec<PipelineCloseNodeWithoutEdgeRecord>,
    pub abbreviation_candidates: Vec<PipelineAbbreviationCandidateRecord>,
    pub route_like_candidates: Vec<PipelineAbbreviationCandidateRecord>,
    pub route_like_residuals: Vec<PipelineRouteLikeResidualRecord>,
    pub non_railway_route_geometries: Vec<PipelineRouteGeometryQualityRecord>,
    pub route_geometry_anomalies: Vec<PipelineRouteGeometryAnomalyRecord>,
    pub city_rail_endpoint_mismatches: Vec<PipelineCityRailEndpointMismatchRecord>,
    pub station_layer_visibility_gaps: Vec<PipelineStationLayerVisibilityRecord>,
    pub service_graph_audit: Vec<PipelineServiceGraphAuditRecord>,
    pub station_identity_quality: Vec<StationQualityRecord>,
    pub domestic_geometry_backlog_by_country: Vec<PipelineDomesticGeometryBacklogRecord>,
    pub cross_border_geometry_backlog_by_corridor: Vec<PipelineCrossBorderGeometryBacklogRecord>,
    pub domestic_authority_onboarding_hotspots:
        Vec<PipelineDomesticAuthorityOnboardingHotspotRecord>,
    pub domestic_authority_gap_clusters: Vec<PipelineDomesticAuthorityGapClusterRecord>,
    pub domestic_authority_gap_details: Vec<PipelineDomesticAuthorityGapDetailRecord>,
    pub rejected_rail_authority_routes: Vec<PipelineRouteGeometryAnomalyRecord>,
    pub rejected_shape_plausibility_routes: Vec<PipelineRouteGeometryAnomalyRecord>,
    pub foreign_cross_border_leakage_routes: Vec<PipelineRouteGeometryAnomalyRecord>,
    pub impossible_edge_speed_routes: Vec<PipelineRouteGeometryAnomalyRecord>,
    /// Drawn geometries (feed shape or railway path) longer than 3 km whose
    /// polyline is too sparse to follow track: straight lines passed off as
    /// real geometry. The `degenerate_route_geometry_count_zero` gate.
    #[serde(default)]
    pub degenerate_route_geometries: Vec<PipelineRouteGeometryAnomalyRecord>,
    pub country_geometry_authorities: Vec<PipelineCountryGeometryAuthorityRecord>,
    pub corridor_geometry_authorities: Vec<PipelineCorridorGeometryAuthorityRecord>,
    pub rail_authority_defect_details: Vec<PipelineRailAuthorityDefectRecord>,
    pub rail_authority_topology_defects: Vec<PipelineRailAuthorityTopologyDefectRecord>,
    pub shape_plausibility_defect_details: Vec<PipelineShapePlausibilityDefectRecord>,
    pub promoted_domestic_authority_gap_details: Vec<PipelinePromotedDomesticAuthorityGapRecord>,
    pub promoted_station_attachment_gap_details: Vec<PipelineStationAttachmentAuditRecord>,
    pub authority_attachment_coverage_clusters:
        Vec<PipelineAuthorityAttachmentCoverageClusterRecord>,
    pub authority_detour_corridors: Vec<PipelineAuthorityDetourCorridorRecord>,
    pub customer_facing_country_backlog: Vec<PipelineCustomerFacingCountryBacklogRecord>,
    pub customer_facing_corridor_backlog: Vec<PipelineCustomerFacingCorridorBacklogRecord>,
    pub customer_facing_release_backlog_summary: PipelineCustomerFacingReleaseBacklogSummary,
    pub plain_name_fallback_gap_registry_candidates:
        Vec<PipelinePlainNameFallbackGapRegistryRecord>,
    pub quarantined_fallback_gap_cities: Vec<PipelineQuarantinedFallbackGapCityRecord>,
    pub quarantined_authoritative_zero_edge_cities:
        Vec<PipelineQuarantinedAuthoritativeZeroEdgeCityRecord>,
    pub quarantined_promoted_attachment_gap_cities:
        Vec<PipelineQuarantinedPromotedAttachmentGapCityRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineQualityReportSummary {
    pub gate_results: Vec<PipelineQualityGateResult>,
    pub registry_match_report: PipelineRegistryMatchReport,
    pub registry_source_coverage: Option<RegistrySourceCoverageReport>,
    pub identity_safety_report: PipelineIdentitySafetyReport,
    #[serde(default)]
    pub ingest_drop_report: PipelineIngestDropReport,
    #[serde(default)]
    pub city_data_report: PipelineCityDataReport,
    #[serde(default)]
    pub cross_border_connectivity: PipelineCrossBorderReport,
    pub country_quality: Vec<PipelineCountryQualityRecord>,
    pub customer_facing_release_backlog_summary: PipelineCustomerFacingReleaseBacklogSummary,
    pub detail_artifacts: Vec<PipelineQualityDetailArtifactSummary>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineQualityDetailArtifactSummary {
    pub path: String,
    pub record_count: usize,
}

impl PipelineQualityReportSummary {
    pub(super) fn from_report(report: &PipelineQualityReport) -> Self {
        Self {
            gate_results: report.gate_results.clone(),
            registry_match_report: report.registry_match_report.clone(),
            registry_source_coverage: report.registry_source_coverage.clone(),
            identity_safety_report: report.identity_safety_report.clone(),
            ingest_drop_report: report.ingest_drop_report.clone(),
            city_data_report: report.city_data_report.clone(),
            cross_border_connectivity: report.cross_border_connectivity.clone(),
            country_quality: report.country_quality.clone(),
            customer_facing_release_backlog_summary: report
                .customer_facing_release_backlog_summary
                .clone(),
            detail_artifacts: vec![
                quality_detail_artifact("country-quality.json", report.country_quality.len()),
                quality_detail_artifact(
                    "station-like-cities.json",
                    report.station_like_cities.len(),
                ),
                quality_detail_artifact("zz-cities.json", report.zz_cities.len()),
                quality_detail_artifact(
                    "authoritative-zero-edge-cities.json",
                    report.authoritative_zero_edge_cities.len(),
                ),
                quality_detail_artifact(
                    "replacement-bus-only-cities.json",
                    report.replacement_bus_only_cities.len(),
                ),
                quality_detail_artifact(
                    "station-layer-visibility-gaps.json",
                    report.station_layer_visibility_gaps.len(),
                ),
                quality_detail_artifact(
                    "service-graph-audit.json",
                    report.service_graph_audit.len(),
                ),
                quality_detail_artifact(
                    "station-identity-quality.json",
                    report.station_identity_quality.len(),
                ),
                quality_detail_artifact(
                    "close-node-without-edge-summary.json",
                    report.close_node_without_edge_summary.len(),
                ),
                quality_detail_artifact(
                    "close-node-without-edge-candidates.json",
                    report.close_node_without_edge_candidates.len(),
                ),
                quality_detail_artifact(
                    "abbreviation-candidates.json",
                    report.abbreviation_candidates.len(),
                ),
                quality_detail_artifact(
                    "route-like-candidates.json",
                    report.route_like_candidates.len(),
                ),
                quality_detail_artifact(
                    "route-like-residuals.json",
                    report.route_like_residuals.len(),
                ),
                quality_detail_artifact(
                    "non-railway-route-geometries.json",
                    report.non_railway_route_geometries.len(),
                ),
                quality_detail_artifact(
                    "route-geometry-anomalies.json",
                    report.route_geometry_anomalies.len(),
                ),
                quality_detail_artifact(
                    "city-rail-endpoint-mismatches.json",
                    report.city_rail_endpoint_mismatches.len(),
                ),
                quality_detail_artifact(
                    "domestic-geometry-backlog-by-country.json",
                    report.domestic_geometry_backlog_by_country.len(),
                ),
                quality_detail_artifact(
                    "cross-border-geometry-backlog-by-corridor.json",
                    report.cross_border_geometry_backlog_by_corridor.len(),
                ),
                quality_detail_artifact(
                    "domestic-authority-onboarding-hotspots.json",
                    report.domestic_authority_onboarding_hotspots.len(),
                ),
                quality_detail_artifact(
                    "domestic-authority-gap-clusters.json",
                    report.domestic_authority_gap_clusters.len(),
                ),
                quality_detail_artifact(
                    "domestic-authority-gap-details.json",
                    report.domestic_authority_gap_details.len(),
                ),
                quality_detail_artifact(
                    "rejected-rail-authority-routes.json",
                    report.rejected_rail_authority_routes.len(),
                ),
                quality_detail_artifact(
                    "rejected-shape-plausibility-routes.json",
                    report.rejected_shape_plausibility_routes.len(),
                ),
                quality_detail_artifact(
                    "foreign-cross-border-leakage-routes.json",
                    report.foreign_cross_border_leakage_routes.len(),
                ),
                quality_detail_artifact(
                    "impossible-edge-speed-routes.json",
                    report.impossible_edge_speed_routes.len(),
                ),
                quality_detail_artifact(
                    "degenerate-route-geometries.json",
                    report.degenerate_route_geometries.len(),
                ),
                quality_detail_artifact(
                    "country-geometry-authorities.json",
                    report.country_geometry_authorities.len(),
                ),
                quality_detail_artifact(
                    "corridor-geometry-authorities.json",
                    report.corridor_geometry_authorities.len(),
                ),
                quality_detail_artifact(
                    "rail-authority-defect-details.json",
                    report.rail_authority_defect_details.len(),
                ),
                quality_detail_artifact(
                    "rail-authority-topology-defects.json",
                    report.rail_authority_topology_defects.len(),
                ),
                quality_detail_artifact(
                    "shape-plausibility-defect-details.json",
                    report.shape_plausibility_defect_details.len(),
                ),
                quality_detail_artifact(
                    "promoted-domestic-authority-gap-details.json",
                    report.promoted_domestic_authority_gap_details.len(),
                ),
                quality_detail_artifact(
                    "promoted-station-attachment-gap-details.json",
                    report.promoted_station_attachment_gap_details.len(),
                ),
                quality_detail_artifact(
                    "authority-attachment-coverage-clusters.json",
                    report.authority_attachment_coverage_clusters.len(),
                ),
                quality_detail_artifact(
                    "authority-detour-corridors.json",
                    report.authority_detour_corridors.len(),
                ),
                quality_detail_artifact(
                    "customer-facing-country-backlog.json",
                    report.customer_facing_country_backlog.len(),
                ),
                quality_detail_artifact(
                    "customer-facing-corridor-backlog.json",
                    report.customer_facing_corridor_backlog.len(),
                ),
                quality_detail_artifact(
                    "plain-name-fallback-gap-registry-candidates.json",
                    report.plain_name_fallback_gap_registry_candidates.len(),
                ),
                quality_detail_artifact(
                    "quarantined-fallback-gap-cities.json",
                    report.quarantined_fallback_gap_cities.len(),
                ),
                quality_detail_artifact(
                    "quarantined-authoritative-zero-edge-cities.json",
                    report.quarantined_authoritative_zero_edge_cities.len(),
                ),
                quality_detail_artifact(
                    "quarantined-promoted-attachment-gap-cities.json",
                    report.quarantined_promoted_attachment_gap_cities.len(),
                ),
            ],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineIdentitySafetyReport {
    pub alias_cross_country_match_count: u64,
    pub station_like_city_in_official_registry_country_count: u64,
    pub feed_created_city_in_complete_registry_country_count: u64,
    pub complete_registry_country_codes: Vec<String>,
    pub official_municipality_country_codes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineSourceArtifact {
    pub source_id: String,
    pub local_path: String,
    pub fetched_at: String,
    pub sha256: String,
    pub version_hint: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineOutputPaths {
    pub target_root: String,
    pub canonical_dir: Option<String>,
    pub web_dir: Option<String>,
    pub web_debug_dir: Option<String>,
    pub rail_network_dir: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineArtifactManifest {
    pub dataset_id: String,
    pub target_id: String,
    pub adapter: String,
    pub dataset_version: String,
    pub generated_at: String,
    pub source_snapshots: Vec<SourceSnapshot>,
    pub source_artifacts: Vec<PipelineSourceArtifact>,
    pub outputs: PipelineOutputPaths,
    pub summary: PipelineBuildSummary,
    pub notes: Vec<String>,
}

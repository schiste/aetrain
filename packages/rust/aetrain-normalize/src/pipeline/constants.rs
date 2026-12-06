pub(super) const QUALITY_GATE_MAX_RESIDUAL_STATION_LIKE_CITIES: u64 = 100;

pub(super) const QUALITY_GATE_MAX_RESIDUAL_ZZ_CITIES: u64 = 250;

pub(super) const QUALITY_GATE_MAX_UNRESOLVED_ROUTE_LIKE_CITIES: u64 = 10;

pub(super) const CUSTOMER_FACING_HARD_GATE_METRICS: &[&str] = &[
    "domestic_straight_line_fallback_count",
    "degenerate_route_geometry_count",
    "foreign_domestic_feed_leakage_count",
    "foreign_cross_border_feed_leakage_count",
    "rejected_rail_authority_count",
    "rejected_shape_plausibility_count",
    "impossible_edge_speed_count",
    "promoted_domestic_authority_gap_count",
    "promoted_station_attachment_gap_count",
    "promoted_topology_no_route_gap_count",
    "promoted_implausible_authority_detour_count",
    "promoted_cross_border_authority_gap_count",
    "promoted_rejected_rail_authority_count",
    "promoted_rejected_station_attachment_gap_count",
    "promoted_rejected_topology_no_route_gap_count",
    "promoted_rejected_implausible_authority_detour_count",
    "station_identity_error_count",
    "cross_border_expected_corridor_zero_edge_count",
];

pub(super) const CLOSE_NODE_WITHOUT_EDGE_MAX_DISTANCE_METERS: u32 = 5_000;

pub(super) const REGISTRY_OVERLAY_MAX_SPATIAL_MATCH_DISTANCE_METERS: u32 = 50_000;

pub(super) const INVALID_RAILWAY_GEOMETRY_REJECTED_PROVENANCE: &str =
    "geometry:invalid-railway-path-rejected";

pub(super) const INVALID_GTFS_SHAPE_GEOMETRY_REJECTED_PROVENANCE: &str =
    "geometry:invalid-gtfs-shape-rejected";

pub(super) const REJECTED_RAIL_METRICS_PROVENANCE_PREFIX: &str = "geometry:rejected-rail-metrics:";

/// Anomaly type and resolution status of a drawn edge geometry whose polyline
/// is degenerate for its length (see `crate::geo::polyline_is_degenerate`).
pub(super) const DEGENERATE_ROUTE_GEOMETRY_ANOMALY: &str = "degenerate_route_geometry";

/// Marks an aggregate geometry downgraded to a straight line because its
/// polyline was degenerate. Deliberately not one of the "invalid ... rejected"
/// markers: the result is an ordinary straight-line fallback, counted by the
/// straight-line gates (`domestic_straight_line_fallback_count`).
pub(super) const DEGENERATE_ROUTE_GEOMETRY_REJECTED_PROVENANCE: &str =
    "geometry:degenerate-polyline-rejected";

pub(super) const REJECTED_SHAPE_METRICS_PROVENANCE_PREFIX: &str =
    "geometry:rejected-shape-metrics:";

pub(super) const WEB_DEBUG_EDGE_GEOMETRY_CHUNK_TARGET_BYTES: usize = 20 * 1024 * 1024;

pub(super) const WEB_RUNTIME_ROUTE_GEOMETRY_CHUNK_TARGET_BYTES: usize = 20 * 1024 * 1024;

pub(super) const WEB_RUNTIME_SERVICE_PATTERN_CHUNK_TARGET_BYTES: usize = 5 * 1024 * 1024;

pub(super) const WEB_RUNTIME_PLACE_LAYER_CHUNK_TARGET_BYTES: usize = 5 * 1024 * 1024;

pub(super) const AGGREGATE_CITY_MERGE_DISTANCE_METERS: u32 = 20_000;

pub(super) const ROUTE_LIKE_PARENT_MAX_DISTANCE_METERS: u32 = 5_000;

pub(super) const CITY_RAIL_TERMINAL_MATCH_MAX_DISTANCE_METERS: u32 = 2_000;

pub(super) const CITY_RAIL_MAX_RENDER_ANCHOR_SPREAD_METERS: u32 = 12_000;

pub(super) const CITY_RAIL_MAX_CIVIC_TO_MAP_ANCHOR_DISTANCE_METERS: u32 = 7_500;

pub(super) const CITY_RAIL_ENDPOINT_MISMATCH_AUDIT_DISTANCE_METERS: u32 = 750;

/// Manifest `role` of a city-enrichment snapshot source (Wikidata settlements).
/// Aggregate targets may list such sources in `source_ids`.
pub(super) const CITY_ENRICHMENT_SOURCE_ROLE: &str = "city_enrichment";

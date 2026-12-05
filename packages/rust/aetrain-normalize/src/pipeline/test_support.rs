use aetrain_dataset::{ServicePatternMode, ServicePatternRecord, ServicePatternStopRecord};
use aetrain_domain::{CityId, StationId};

pub(super) fn test_service_pattern(index: usize, mode: ServicePatternMode) -> ServicePatternRecord {
    let replacement_bus = mode == ServicePatternMode::ReplacementBus;
    ServicePatternRecord {
        pattern_id: format!("test-pattern-{index:04}"),
        source_id: "test-gtfs".to_string(),
        route_id: format!("route-{index:04}"),
        route_type: if replacement_bus { 3 } else { 2 },
        mode,
        replacement_bus,
        trip_count: 3,
        sample_trip_ids: vec![format!("trip-{index:04}-a"), format!("trip-{index:04}-b")],
        service_ids: vec![format!("service-{index:04}")],
        headsigns: vec![format!("Long service headsign {index}")],
        service_date_count: 12,
        first_service_date: Some("20260525".to_string()),
        last_service_date: Some("20260605".to_string()),
        stop_count: 2,
        mapped_city_count: 2,
        direct_journey_pair_count: 1,
        agency_name: None,
        route_short_name: None,
        route_long_name: None,
        representative_weekday: None,
        weekday_departure_minutes: Vec::new(),
        stops: vec![
            ServicePatternStopRecord {
                stop_index: 0,
                stop_sequence: 1,
                source_stop_id: format!("stop-{index:04}-a"),
                station_key: format!("station-key-{index:04}-a"),
                station_id: Some(
                    StationId::new(format!("station-{index:04}-a")).expect("valid station id"),
                ),
                city_id: Some(CityId::new(format!("city-{index:04}-a-fr")).expect("valid city id")),
                display_name: format!("Origin Station {index}"),
                lat_e5: 4_800_000 + index as i32,
                lon_e5: 200_000 + index as i32,
                arrival_seconds: None,
                departure_seconds: Some(7 * 3600),
            },
            ServicePatternStopRecord {
                stop_index: 1,
                stop_sequence: 2,
                source_stop_id: format!("stop-{index:04}-b"),
                station_key: format!("station-key-{index:04}-b"),
                station_id: Some(
                    StationId::new(format!("station-{index:04}-b")).expect("valid station id"),
                ),
                city_id: Some(CityId::new(format!("city-{index:04}-b-fr")).expect("valid city id")),
                display_name: format!("Destination Station {index}"),
                lat_e5: 4_810_000 + index as i32,
                lon_e5: 210_000 + index as i32,
                arrival_seconds: Some(8 * 3600),
                departure_seconds: None,
            },
        ],
    }
}

/// A minimal edge built through serde so tests do not hard-code the full
/// `TravelEdge` field list (the edge model is still growing; new fields are
/// expected to carry serde defaults).
pub(super) fn test_edge(from: &str, to: &str) -> aetrain_domain::TravelEdge {
    serde_json::from_value(serde_json::json!({
        "from_city_id": from,
        "to_city_id": to,
        "duration_min": 60,
        "service_kind": "rail",
        "service_class": "intercity",
        "change_count_estimate": null,
        "source_confidence": 80,
        "provenance": ["test"],
    }))
    .expect("test edge should deserialize")
}

/// A dependency input for aggregate-stage unit tests.
pub(super) fn test_aggregate_input(
    target_id: &str,
    cities: Vec<aetrain_domain::City>,
    stations: Vec<aetrain_domain::Station>,
) -> super::AggregateTargetInput {
    test_aggregate_input_with_edges(target_id, cities, stations, Vec::new())
}

pub(super) fn test_aggregate_input_with_edges(
    target_id: &str,
    cities: Vec<aetrain_domain::City>,
    stations: Vec<aetrain_domain::Station>,
    edges: Vec<aetrain_domain::TravelEdge>,
) -> super::AggregateTargetInput {
    super::AggregateTargetInput {
        target_id: target_id.to_string(),
        manifest: super::PipelineArtifactManifest {
            dataset_id: "test".to_string(),
            target_id: target_id.to_string(),
            adapter: "gtfs_basic".to_string(),
            dataset_version: "test".to_string(),
            generated_at: "2026-01-01T00:00:00Z".to_string(),
            source_snapshots: Vec::new(),
            source_artifacts: Vec::new(),
            outputs: super::PipelineOutputPaths {
                target_root: String::new(),
                canonical_dir: None,
                web_dir: None,
                web_debug_dir: None,
                rail_network_dir: None,
            },
            summary: super::PipelineBuildSummary {
                city_count: cities.len(),
                station_count: stations.len(),
                edge_count: edges.len(),
                alias_count: 0,
                duplicate_count: 0,
                issue_count: 0,
                counters: std::collections::BTreeMap::new(),
            },
            notes: Vec::new(),
        },
        canonical: aetrain_dataset::DatasetBundle {
            meta: aetrain_dataset::DatasetMeta {
                schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
                dataset_version: "test".to_string(),
                generated_at: "2026-01-01T00:00:00Z".to_string(),
                source_snapshots: Vec::new(),
                attribution_path: "attribution.json".to_string(),
            },
            cities,
            stations,
            edges,
            aliases: Vec::new(),
        },
        edge_geometries: aetrain_dataset::EdgeGeometryArtifact::default(),
        services: aetrain_dataset::ServicePatternArtifact::default(),
        station_mappings: None,
        rejected_city_candidates: None,
        issues: Vec::new(),
    }
}

use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineAttributionFile {
    pub dataset_id: String,
    pub target_id: String,
    pub dataset_version: String,
    pub generated_at: String,
    pub sources: Vec<PipelineSourceArtifact>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ChunkedEdgeGeometryManifest {
    pub version: u8,
    pub total_geometry_count: usize,
    pub chunk_target_bytes: usize,
    pub chunks: Vec<ChunkedEdgeGeometryManifestChunk>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ChunkedEdgeGeometryManifestChunk {
    pub file: String,
    pub geometry_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ChunkedRouteGeometryManifest {
    pub version: u8,
    pub total_geometry_count: usize,
    pub chunk_target_bytes: usize,
    pub chunks: Vec<ChunkedRouteGeometryManifestChunk>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ChunkedRouteGeometryManifestChunk {
    pub file: String,
    pub geometry_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ChunkedServicePatternManifest {
    pub version: u8,
    pub schema_version: u16,
    pub total_pattern_count: usize,
    pub rail_pattern_count: usize,
    pub replacement_bus_pattern_count: usize,
    pub chunk_target_bytes: usize,
    pub chunks: Vec<ChunkedServicePatternManifestChunk>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ChunkedServicePatternManifestChunk {
    pub file: String,
    pub pattern_count: usize,
    pub rail_pattern_count: usize,
    pub replacement_bus_pattern_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ChunkedPlaceLayerManifest {
    pub version: u8,
    pub schema_version: u16,
    pub layer_id: String,
    pub total_place_count: usize,
    pub rail_city_count: usize,
    pub replacement_bus_stop_count: usize,
    pub registry_place_count: usize,
    pub chunk_target_bytes: usize,
    pub chunks: Vec<ChunkedPlaceLayerManifestChunk>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ChunkedPlaceLayerManifestChunk {
    pub file: String,
    pub place_count: usize,
    pub rail_city_count: usize,
    pub replacement_bus_stop_count: usize,
    pub registry_place_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct PipelineRailNetworkArtifactManifest {
    pub version: u8,
    pub source_count: usize,
    pub sources: Vec<PipelineRailNetworkArtifactRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct PipelineRailNetworkArtifactRecord {
    pub source_id: String,
    pub source_sha256: String,
    pub file: String,
    pub node_count: usize,
    pub segment_count: usize,
    pub component_count: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct WebDebugCityRecord {
    pub city_id: aetrain_domain::CityId,
    pub slug: String,
    pub display_name: String,
    pub country_code: String,
    pub location: GeoPoint,
    pub map_location: GeoPoint,
    pub wikidata_qid: Option<String>,
    pub population: Option<u64>,
    pub interest_score: Option<u8>,
    pub station_ids: Vec<aetrain_domain::StationId>,
    pub aliases: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct WebDebugDatasetMeta {
    pub schema_version: u16,
    pub dataset_version: String,
    pub generated_at: String,
    pub source_snapshots: Vec<SourceSnapshot>,
    pub attribution_path: String,
    pub route_geometry_artifact_path: Option<String>,
    pub station_artifact_path: Option<String>,
    pub station_complex_artifact_path: Option<String>,
    pub station_rail_anchor_artifact_path: Option<String>,
    pub service_pattern_artifact_path: Option<String>,
    pub service_place_artifact_path: Option<String>,
    pub registry_place_artifact_path: Option<String>,
}

impl WebDebugDatasetMeta {
    pub(super) fn from_dataset_meta(meta: &DatasetMeta) -> Self {
        Self {
            schema_version: meta.schema_version,
            dataset_version: meta.dataset_version.clone(),
            generated_at: meta.generated_at.clone(),
            source_snapshots: meta.source_snapshots.clone(),
            attribution_path: meta.attribution_path.clone(),
            route_geometry_artifact_path: Some("edge-geometries.manifest.json".to_string()),
            station_artifact_path: Some("stations.json".to_string()),
            station_complex_artifact_path: Some("station-complexes.json".to_string()),
            station_rail_anchor_artifact_path: Some("station-rail-anchors.json".to_string()),
            service_pattern_artifact_path: Some("services.manifest.json".to_string()),
            service_place_artifact_path: Some("service-places.manifest.json".to_string()),
            registry_place_artifact_path: Some("registry-places.manifest.json".to_string()),
        }
    }
}

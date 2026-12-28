use aetrain_domain::{City, CityId, DATASET_SCHEMA_VERSION, Station, StationId, TravelEdge};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSnapshot {
    pub source_id: String,
    pub fetched_at: String,
    pub version_hint: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatasetMeta {
    pub schema_version: u16,
    pub dataset_version: String,
    pub generated_at: String,
    pub source_snapshots: Vec<SourceSnapshot>,
    pub attribution_path: String,
}

impl DatasetMeta {
    pub fn new(dataset_version: impl Into<String>, generated_at: impl Into<String>) -> Self {
        Self {
            schema_version: DATASET_SCHEMA_VERSION,
            dataset_version: dataset_version.into(),
            generated_at: generated_at.into(),
            source_snapshots: Vec::new(),
            attribution_path: "attribution.json".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AliasRecord {
    pub alias: String,
    pub city_id: CityId,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DatasetBundle {
    pub meta: DatasetMeta,
    pub cities: Vec<City>,
    pub stations: Vec<Station>,
    pub edges: Vec<TravelEdge>,
    pub aliases: Vec<AliasRecord>,
}

impl DatasetBundle {
    pub fn city(&self, city_id: &CityId) -> Option<&City> {
        self.cities.iter().find(|city| &city.city_id == city_id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolylinePointE5 {
    pub lat_e5: i32,
    pub lon_e5: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeGeometrySource {
    GtfsShapeSegment,
    InfrastructureGraphFallback,
    StraightLineFallback,
    OsmGraphFallbackPlanned,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeGeometryRecord {
    pub from_city_id: CityId,
    pub to_city_id: CityId,
    pub points: Vec<PolylinePointE5>,
    pub source: EdgeGeometrySource,
    pub provenance: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EdgeGeometryArtifact {
    pub geometries: Vec<EdgeGeometryRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServicePatternMode {
    Rail,
    ReplacementBus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServicePatternStopRecord {
    pub stop_index: u16,
    pub stop_sequence: u32,
    pub source_stop_id: String,
    pub station_key: String,
    pub station_id: Option<StationId>,
    pub city_id: Option<CityId>,
    pub display_name: String,
    pub lat_e5: i32,
    pub lon_e5: i32,
    pub arrival_seconds: Option<u32>,
    pub departure_seconds: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServicePatternJourneyPairRecord {
    pub from_stop_index: u16,
    pub to_stop_index: u16,
    pub from_city_id: CityId,
    pub to_city_id: CityId,
    pub duration_min: Option<u32>,
    pub intermediate_city_ids: Vec<CityId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServicePatternRecord {
    pub pattern_id: String,
    pub source_id: String,
    pub route_id: String,
    pub route_type: i16,
    pub mode: ServicePatternMode,
    pub replacement_bus: bool,
    pub trip_count: u32,
    pub sample_trip_ids: Vec<String>,
    pub service_ids: Vec<String>,
    pub headsigns: Vec<String>,
    pub service_date_count: u32,
    pub first_service_date: Option<String>,
    pub last_service_date: Option<String>,
    pub stop_count: u16,
    pub mapped_city_count: u16,
    pub direct_journey_pair_count: u32,
    pub stops: Vec<ServicePatternStopRecord>,
    /// GTFS agency name for the route (via `routes.txt` -> `agency.txt`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agency_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_short_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route_long_name: Option<String>,
    /// Representative weekday (`YYYYMMDD`, a Wednesday near the middle of the
    /// feed's service window) used for `weekday_departure_minutes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub representative_weekday: Option<String>,
    /// First-stop departure of every trip of this pattern that runs on
    /// `representative_weekday`, in minutes since that service day's midnight
    /// (may exceed 1440 for after-midnight departures). Sorted ascending.
    /// Stop times of the other trips are the representative trip's stop
    /// offsets added to these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weekday_departure_minutes: Vec<u16>,
}

/// An operator on an edge plus the booking provider it resolves to in
/// `data/manifests/booking-providers.toml` (None when no provider matched).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeOperatorRecord {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub booking_provider: Option<String>,
}

/// Verbose per-edge itinerary data, loaded lazily by the web app when a leg
/// card is shown. Keyed by the directed `(from_city_id, to_city_id)` pair of
/// the matching `TravelEdge`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeDetailRecord {
    pub from_city_id: CityId,
    pub to_city_id: CityId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_per_weekday: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_departure: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_departure: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub operators: Vec<EdgeOperatorRecord>,
    /// Indices into `EdgeDetailArtifact::lines` of the lines (GTFS routes)
    /// serving this edge; used to count changes along a multi-edge leg.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeDetailArtifact {
    pub schema_version: u16,
    /// Line table: `"<source_id>:<route_id>"` strings referenced by index.
    pub lines: Vec<String>,
    pub edges: Vec<EdgeDetailRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServicePatternArtifact {
    pub schema_version: u16,
    pub patterns: Vec<ServicePatternRecord>,
}

impl Default for ServicePatternArtifact {
    fn default() -> Self {
        Self {
            schema_version: DATASET_SCHEMA_VERSION,
            patterns: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimePlaceRole {
    RailCity,
    ReplacementBusStop,
    RegistryPlace,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimePlaceRecord {
    pub place_id: String,
    pub role: RuntimePlaceRole,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country_code: Option<String>,
    pub lat_e5: i32,
    pub lon_e5: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_city_id: Option<CityId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_city_index: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_station_id: Option<StationId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wikidata_qid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub population: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_stop_ids: Vec<String>,
    #[serde(default)]
    pub service_pattern_count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimePlaceLayerArtifact {
    pub schema_version: u16,
    pub layer_id: String,
    pub places: Vec<RuntimePlaceRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeDatasetMeta {
    pub schema_version: u16,
    pub dataset_version: String,
    pub generated_at: String,
    pub country_count: u16,
    pub city_count: u32,
    pub edge_count: u32,
    pub alias_count: u32,
    pub route_geometry_artifact_path: Option<String>,
    pub station_artifact_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station_complex_artifact_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station_rail_anchor_artifact_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_pattern_artifact_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_place_artifact_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry_place_artifact_path: Option<String>,
    pub attribution_path: String,
}

impl RuntimeDatasetMeta {
    pub fn from_canonical(
        meta: &DatasetMeta,
        country_count: u16,
        city_count: u32,
        edge_count: u32,
        alias_count: u32,
    ) -> Self {
        Self {
            schema_version: meta.schema_version,
            dataset_version: meta.dataset_version.clone(),
            generated_at: meta.generated_at.clone(),
            country_count,
            city_count,
            edge_count,
            alias_count,
            route_geometry_artifact_path: Some("route-geometries.manifest.json".to_string()),
            station_artifact_path: Some("stations.json".to_string()),
            station_complex_artifact_path: Some("station-complexes.json".to_string()),
            station_rail_anchor_artifact_path: Some("station-rail-anchors.json".to_string()),
            service_pattern_artifact_path: Some("services.manifest.json".to_string()),
            service_place_artifact_path: Some("service-places.manifest.json".to_string()),
            registry_place_artifact_path: Some("registry-places.manifest.json".to_string()),
            attribution_path: meta.attribution_path.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeCountryRecord {
    pub code: String,
    pub display_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeCityRecord {
    pub city_id: CityId,
    pub slug: String,
    pub display_name: String,
    pub country_index: u16,
    pub lat_e5: i32,
    pub lon_e5: i32,
    pub population: Option<u32>,
    pub interest_score: Option<u8>,
    pub map_rank: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeGraph {
    pub edge_offsets: Vec<u32>,
    pub edge_targets: Vec<u32>,
    pub edge_durations_min: Vec<u16>,
    pub edge_mode_flags: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeGraphError {
    OffsetCountMismatch {
        expected: usize,
        actual: usize,
    },
    EdgeArrayLengthMismatch {
        targets: usize,
        durations: usize,
        mode_flags: usize,
    },
    FinalOffsetMismatch {
        expected: usize,
        actual: usize,
    },
    /// `edge_offsets[0]` must be 0 (CSR layout starts at the first edge).
    FirstOffsetNonZero {
        actual: u32,
    },
    OffsetOutOfOrder {
        index: usize,
        previous: u32,
        current: u32,
    },
    TargetOutOfBounds {
        edge_index: usize,
        target: u32,
        city_count: usize,
    },
    /// A duration in minutes does not fit the on-disk `u16` representation.
    DurationOverflow {
        edge_index: usize,
        minutes: u32,
    },
}

impl RuntimeGraph {
    /// Converts a duration in minutes into the `u16` runtime representation,
    /// failing instead of saturating or truncating.
    pub fn checked_duration_min(edge_index: usize, minutes: u32) -> Result<u16, RuntimeGraphError> {
        u16::try_from(minutes).map_err(|_| RuntimeGraphError::DurationOverflow {
            edge_index,
            minutes,
        })
    }

    /// Builds a graph from `u32` durations, failing if any does not fit `u16`.
    /// This is the single entry point producers should use to populate
    /// `edge_durations_min`.
    pub fn try_from_parts(
        edge_offsets: Vec<u32>,
        edge_targets: Vec<u32>,
        durations_min: &[u32],
        edge_mode_flags: Vec<u8>,
    ) -> Result<Self, RuntimeGraphError> {
        let edge_durations_min = durations_min
            .iter()
            .enumerate()
            .map(|(index, minutes)| Self::checked_duration_min(index, *minutes))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            edge_offsets,
            edge_targets,
            edge_durations_min,
            edge_mode_flags,
        })
    }

    pub fn edge_count(&self) -> usize {
        self.edge_targets.len()
    }

    pub fn validate(&self, city_count: usize) -> Result<(), RuntimeGraphError> {
        let expected_offset_count = city_count.saturating_add(1);
        if self.edge_offsets.len() != expected_offset_count {
            return Err(RuntimeGraphError::OffsetCountMismatch {
                expected: expected_offset_count,
                actual: self.edge_offsets.len(),
            });
        }

        if self.edge_targets.len() != self.edge_durations_min.len()
            || (!self.edge_mode_flags.is_empty()
                && self.edge_mode_flags.len() != self.edge_targets.len())
        {
            return Err(RuntimeGraphError::EdgeArrayLengthMismatch {
                targets: self.edge_targets.len(),
                durations: self.edge_durations_min.len(),
                mode_flags: self.edge_mode_flags.len(),
            });
        }

        // A valid CSR offset array has one sentinel even for a graph with no cities.
        let first_offset = self.edge_offsets[0];
        if first_offset != 0 {
            return Err(RuntimeGraphError::FirstOffsetNonZero {
                actual: first_offset,
            });
        }

        let final_offset = self.edge_offsets[city_count] as usize;
        if final_offset != self.edge_targets.len() {
            return Err(RuntimeGraphError::FinalOffsetMismatch {
                expected: self.edge_targets.len(),
                actual: final_offset,
            });
        }

        for index in 1..self.edge_offsets.len() {
            let previous = self.edge_offsets[index - 1];
            let current = self.edge_offsets[index];
            if current < previous {
                return Err(RuntimeGraphError::OffsetOutOfOrder {
                    index,
                    previous,
                    current,
                });
            }
        }

        for (edge_index, target) in self.edge_targets.iter().copied().enumerate() {
            if target as usize >= city_count {
                return Err(RuntimeGraphError::TargetOutOfBounds {
                    edge_index,
                    target,
                    city_count,
                });
            }
        }

        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeAliasRecord {
    pub normalized_alias: String,
    pub city_index: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RuntimeAliasIndex {
    pub records: Vec<RuntimeAliasRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeEdgeGeometryRecord {
    pub from_city_index: u32,
    pub to_city_index: u32,
    pub points: Vec<PolylinePointE5>,
    pub source: EdgeGeometrySource,
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RuntimeEdgeGeometryArtifact {
    pub geometries: Vec<RuntimeEdgeGeometryRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeEdgeGeometryError {
    CityIndexOutOfBounds {
        record_index: usize,
        from_city_index: u32,
        to_city_index: u32,
        city_count: usize,
    },
    TooFewPoints {
        record_index: usize,
        point_count: usize,
    },
}

impl RuntimeEdgeGeometryArtifact {
    pub fn validate(&self, city_count: usize) -> Result<(), RuntimeEdgeGeometryError> {
        for (index, geometry) in self.geometries.iter().enumerate() {
            if geometry.from_city_index as usize >= city_count
                || geometry.to_city_index as usize >= city_count
            {
                return Err(RuntimeEdgeGeometryError::CityIndexOutOfBounds {
                    record_index: index,
                    from_city_index: geometry.from_city_index,
                    to_city_index: geometry.to_city_index,
                    city_count,
                });
            }

            if geometry.points.len() < 2 {
                return Err(RuntimeEdgeGeometryError::TooFewPoints {
                    record_index: index,
                    point_count: geometry.points.len(),
                });
            }
        }

        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeAliasError {
    CityIndexOutOfBounds {
        record_index: usize,
        city_index: u32,
        city_count: usize,
    },
    NotSorted {
        record_index: usize,
        previous: String,
        current: String,
    },
}

impl RuntimeAliasIndex {
    pub fn validate(&self, city_count: usize) -> Result<(), RuntimeAliasError> {
        for (index, record) in self.records.iter().enumerate() {
            if record.city_index as usize >= city_count {
                return Err(RuntimeAliasError::CityIndexOutOfBounds {
                    record_index: index,
                    city_index: record.city_index,
                    city_count,
                });
            }

            if index > 0 && self.records[index - 1].normalized_alias > record.normalized_alias {
                return Err(RuntimeAliasError::NotSorted {
                    record_index: index,
                    previous: self.records[index - 1].normalized_alias.clone(),
                    current: record.normalized_alias.clone(),
                });
            }
        }

        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeStationRecord {
    pub station_id: String,
    pub city_index: u32,
    pub display_name: String,
    pub lat_e5: i32,
    pub lon_e5: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rail_anchor_lat_e5: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rail_anchor_lon_e5: Option<i32>,
    #[serde(default = "default_runtime_station_kind")]
    pub station_kind: String,
    #[serde(default = "default_runtime_station_scope")]
    pub station_scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station_complex_id: Option<String>,
    pub wikidata_qid: Option<String>,
    pub uic_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prominence: Option<u16>,
}

fn default_runtime_station_kind() -> String {
    "unknown".to_string()
}

fn default_runtime_station_scope() -> String {
    "unknown".to_string()
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RuntimeStationArtifact {
    pub stations: Vec<RuntimeStationRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeDatasetBundle {
    pub meta: RuntimeDatasetMeta,
    pub countries: Vec<RuntimeCountryRecord>,
    pub cities: Vec<RuntimeCityRecord>,
    pub graph: RuntimeGraph,
    pub aliases: RuntimeAliasIndex,
}

impl RuntimeDatasetBundle {
    pub fn validate(&self) -> Result<(), RuntimeDatasetValidationError> {
        let city_count = self.cities.len();
        let country_count = self.countries.len();

        if self.meta.country_count as usize != country_count {
            return Err(RuntimeDatasetValidationError::CountryCountMismatch {
                expected: country_count,
                actual: self.meta.country_count as usize,
            });
        }
        if self.meta.city_count as usize != city_count {
            return Err(RuntimeDatasetValidationError::CityCountMismatch {
                expected: city_count,
                actual: self.meta.city_count as usize,
            });
        }
        if self.meta.edge_count as usize != self.graph.edge_count() {
            return Err(RuntimeDatasetValidationError::EdgeCountMismatch {
                expected: self.graph.edge_count(),
                actual: self.meta.edge_count as usize,
            });
        }
        if self.meta.alias_count as usize != self.aliases.records.len() {
            return Err(RuntimeDatasetValidationError::AliasCountMismatch {
                expected: self.aliases.records.len(),
                actual: self.meta.alias_count as usize,
            });
        }

        for (city_index, city) in self.cities.iter().enumerate() {
            if city.country_index as usize >= country_count {
                return Err(RuntimeDatasetValidationError::CountryIndexOutOfBounds {
                    city_index,
                    country_index: city.country_index,
                    country_count,
                });
            }
        }

        self.graph
            .validate(city_count)
            .map_err(RuntimeDatasetValidationError::Graph)?;
        self.aliases
            .validate(city_count)
            .map_err(RuntimeDatasetValidationError::Aliases)?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeDatasetValidationError {
    CountryCountMismatch {
        expected: usize,
        actual: usize,
    },
    CityCountMismatch {
        expected: usize,
        actual: usize,
    },
    EdgeCountMismatch {
        expected: usize,
        actual: usize,
    },
    AliasCountMismatch {
        expected: usize,
        actual: usize,
    },
    CountryIndexOutOfBounds {
        city_index: usize,
        country_index: u16,
        country_count: usize,
    },
    Graph(RuntimeGraphError),
    Aliases(RuntimeAliasError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dataset_meta_defaults_to_current_schema() {
        let meta = DatasetMeta::new("2026-05-07", "2026-05-07T12:00:00Z");
        assert_eq!(meta.schema_version, DATASET_SCHEMA_VERSION);
        assert_eq!(meta.attribution_path, "attribution.json");
    }

    #[test]
    fn runtime_graph_requires_consistent_offsets() {
        let graph = RuntimeGraph {
            edge_offsets: vec![0, 2, 1, 3],
            edge_targets: vec![1, 2, 0],
            edge_durations_min: vec![55, 120, 80],
            edge_mode_flags: vec![1, 1, 1],
        };

        let error = graph.validate(3).expect_err("expected invalid graph");
        assert_eq!(
            error,
            RuntimeGraphError::OffsetOutOfOrder {
                index: 2,
                previous: 2,
                current: 1
            }
        );
    }

    #[test]
    fn runtime_dataset_validation_accepts_sorted_aliases_and_graph() {
        let dataset = RuntimeDatasetBundle {
            meta: RuntimeDatasetMeta {
                schema_version: DATASET_SCHEMA_VERSION,
                dataset_version: "2026-05-07".to_string(),
                generated_at: "2026-05-07T12:00:00Z".to_string(),
                country_count: 1,
                city_count: 2,
                edge_count: 2,
                alias_count: 2,
                route_geometry_artifact_path: Some("route-geometries.manifest.json".to_string()),
                station_artifact_path: Some("stations.json".to_string()),
                station_complex_artifact_path: Some("station-complexes.json".to_string()),
                station_rail_anchor_artifact_path: Some("station-rail-anchors.json".to_string()),
                service_pattern_artifact_path: Some("services.manifest.json".to_string()),
                service_place_artifact_path: Some("service-places.manifest.json".to_string()),
                registry_place_artifact_path: Some("registry-places.manifest.json".to_string()),
                attribution_path: "attribution.json".to_string(),
            },
            countries: vec![RuntimeCountryRecord {
                code: "FR".to_string(),
                display_name: "France".to_string(),
            }],
            cities: vec![
                RuntimeCityRecord {
                    city_id: CityId::new("paris-fr").expect("valid city id"),
                    slug: "paris".to_string(),
                    display_name: "Paris".to_string(),
                    country_index: 0,
                    lat_e5: 4_885_660,
                    lon_e5: 235_220,
                    population: Some(2_161_000),
                    interest_score: Some(10),
                    map_rank: Some(1),
                },
                RuntimeCityRecord {
                    city_id: CityId::new("lyon-fr").expect("valid city id"),
                    slug: "lyon".to_string(),
                    display_name: "Lyon".to_string(),
                    country_index: 0,
                    lat_e5: 4_576_400,
                    lon_e5: 483_570,
                    population: Some(516_000),
                    interest_score: Some(7),
                    map_rank: Some(24),
                },
            ],
            graph: RuntimeGraph {
                edge_offsets: vec![0, 1, 2],
                edge_targets: vec![1, 0],
                edge_durations_min: vec![120, 120],
                edge_mode_flags: vec![1, 1],
            },
            aliases: RuntimeAliasIndex {
                records: vec![
                    RuntimeAliasRecord {
                        normalized_alias: "lyon".to_string(),
                        city_index: 1,
                    },
                    RuntimeAliasRecord {
                        normalized_alias: "paris".to_string(),
                        city_index: 0,
                    },
                ],
            },
        };

        dataset.validate().expect("expected valid runtime dataset");
    }

    #[test]
    fn runtime_edge_geometry_requires_city_bounds_and_points() {
        let artifact = RuntimeEdgeGeometryArtifact {
            geometries: vec![RuntimeEdgeGeometryRecord {
                from_city_index: 0,
                to_city_index: 2,
                points: vec![PolylinePointE5 {
                    lat_e5: 4_885_660,
                    lon_e5: 235_220,
                }],
                source: EdgeGeometrySource::StraightLineFallback,
            }],
        };

        let error = artifact
            .validate(2)
            .expect_err("expected invalid route geometry");
        assert_eq!(
            error,
            RuntimeEdgeGeometryError::CityIndexOutOfBounds {
                record_index: 0,
                from_city_index: 0,
                to_city_index: 2,
                city_count: 2,
            }
        );
    }

    fn graph(offsets: Vec<u32>, targets: Vec<u32>) -> RuntimeGraph {
        let n = targets.len();
        RuntimeGraph {
            edge_offsets: offsets,
            edge_targets: targets,
            edge_durations_min: vec![10; n],
            edge_mode_flags: vec![1; n],
        }
    }

    #[test]
    fn runtime_graph_rejects_non_zero_first_offset() {
        let error = graph(vec![1, 2, 2], vec![1, 0])
            .validate(2)
            .expect_err("first offset must be zero");
        assert_eq!(error, RuntimeGraphError::FirstOffsetNonZero { actual: 1 });
    }

    #[test]
    fn runtime_graph_rejects_non_monotonic_offsets_even_with_valid_ends() {
        let error = graph(vec![0, 2, 1, 2], vec![1, 2])
            .validate(3)
            .expect_err("offsets must be monotonic");
        assert_eq!(
            error,
            RuntimeGraphError::OffsetOutOfOrder {
                index: 2,
                previous: 2,
                current: 1
            }
        );
    }

    #[test]
    fn runtime_graph_accepts_empty_and_valid_graphs() {
        graph(vec![0], vec![]).validate(0).expect("empty graph");
        graph(vec![0, 1, 2], vec![1, 0])
            .validate(2)
            .expect("valid graph");
    }

    #[test]
    fn checked_duration_accepts_u16_max_and_rejects_overflow() {
        assert_eq!(RuntimeGraph::checked_duration_min(0, 65_535), Ok(65_535));
        assert_eq!(
            RuntimeGraph::checked_duration_min(7, 65_536),
            Err(RuntimeGraphError::DurationOverflow {
                edge_index: 7,
                minutes: 65_536
            })
        );
    }

    #[test]
    fn try_from_parts_reports_the_overflowing_edge() {
        let ok = RuntimeGraph::try_from_parts(vec![0, 1, 2], vec![1, 0], &[5, 65_535], vec![1, 1])
            .expect("fits u16");
        assert_eq!(ok.edge_durations_min, vec![5, 65_535]);

        let err = RuntimeGraph::try_from_parts(vec![0, 1, 2], vec![1, 0], &[5, 70_000], vec![1, 1])
            .expect_err("overflow");
        assert_eq!(
            err,
            RuntimeGraphError::DurationOverflow {
                edge_index: 1,
                minutes: 70_000
            }
        );
    }
}

use super::*;

#[derive(Clone, Copy)]
pub(super) struct SncfAdapter;

#[derive(Clone, Copy)]
pub(super) struct GtfsBasicAdapter;

#[derive(Clone, Copy)]
pub(super) struct AggregateBundleAdapter;

pub(super) fn adapter_for(adapter_id: &str) -> Option<&'static dyn PipelineAdapter> {
    static SNCF_ADAPTER: SncfAdapter = SncfAdapter;
    static GTFS_BASIC_ADAPTER: GtfsBasicAdapter = GtfsBasicAdapter;
    static AGGREGATE_BUNDLE_ADAPTER: AggregateBundleAdapter = AggregateBundleAdapter;

    match adapter_id {
        "sncf_fr" => Some(&SNCF_ADAPTER),
        "gtfs_basic" => Some(&GTFS_BASIC_ADAPTER),
        "aggregate_bundle" => Some(&AGGREGATE_BUNDLE_ADAPTER),
        _ => None,
    }
}

/// Path of the GTFS archive for a schedule source. NeTEx sources are converted
/// once into a sibling `<name>.gtfs.zip` cache file (reused while newer than the
/// raw delivery); GTFS sources are used as fetched.
fn schedule_gtfs_path(source: &crate::FetchedSource) -> Result<std::path::PathBuf> {
    if source.definition.kind != SourceKind::Netex {
        return Ok(source.local_path.clone());
    }
    let converted = source.local_path.with_extension("gtfs.zip");
    let modified = |path: &Path| {
        std::fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
    };
    let fresh = matches!(
        (modified(&converted), modified(&source.local_path)),
        (Some(out), Some(raw)) if out >= raw
    );
    if !fresh {
        aetrain_netex::convert_to_gtfs_zip(
            &source.local_path,
            &converted,
            &aetrain_netex::ConvertOptions::default(),
        )
        .with_context(|| format!("failed to convert NeTEx source {}", source.definition.id))?;
    }
    Ok(converted)
}

impl PipelineAdapter for SncfAdapter {
    fn adapter_id(&self) -> &'static str {
        "sncf_fr"
    }

    fn build(&self, request: AdapterBuildRequest<'_>) -> Result<AdapterBuildArtifacts> {
        let gtfs = request.source_by_role_or_kind("schedule", SourceKind::Gtfs)?;
        let stations =
            request.source_by_role_or_kind("stations_reference", SourceKind::Supplementary)?;
        let rail_geometry = request.optional_source_by_role("rail_geometry");

        let output = build_sncf_dataset(
            &gtfs.local_path,
            &stations.local_path,
            rail_geometry.map(|source| source.local_path.as_path()),
            &gtfs.definition.id,
            &stations.definition.id,
            rail_geometry.map(|source| source.definition.id.as_str()),
            request.dataset_version,
            request.generated_at,
            request.source_snapshots,
            request.overrides,
        )?;

        let counters = BTreeMap::from([
            (
                "station_reference_count".to_string(),
                output.summary.station_reference_count as u64,
            ),
            (
                "gtfs_station_count".to_string(),
                output.summary.gtfs_station_count as u64,
            ),
            (
                "matched_station_count".to_string(),
                output.summary.matched_station_count as u64,
            ),
            (
                "unmatched_station_count".to_string(),
                output.summary.unmatched_station_count as u64,
            ),
            (
                "source_rejected_city_candidate_count".to_string(),
                output.rejected_city_candidates.records.len() as u64,
            ),
            (
                "source_demoted_city_candidate_count".to_string(),
                output
                    .rejected_city_candidates
                    .records
                    .iter()
                    .filter(|record| {
                        record.resolution
                            == crate::RejectedCityCandidateResolution::DemotedToParentCity
                    })
                    .count() as u64,
            ),
            (
                "source_unresolved_city_candidate_count".to_string(),
                output
                    .rejected_city_candidates
                    .records
                    .iter()
                    .filter(|record| {
                        record.resolution
                            != crate::RejectedCityCandidateResolution::DemotedToParentCity
                    })
                    .count() as u64,
            ),
            (
                "station_reference_invalid_coordinate_count".to_string(),
                output
                    .summary
                    .station_reference_drops
                    .invalid_coordinate_count,
            ),
            (
                "gtfs_invalid_coordinate_row_count".to_string(),
                output.summary.gtfs_stop_drops.invalid_coordinate_count,
            ),
            (
                "gtfs_placeholder_station_name_count".to_string(),
                output
                    .summary
                    .gtfs_stop_drops
                    .placeholder_station_name_count,
            ),
            (
                "gtfs_duplicate_station_key_count".to_string(),
                output.summary.gtfs_stop_drops.duplicate_station_key_count,
            ),
            (
                "service_pattern_count".to_string(),
                output.summary.service_pattern_count as u64,
            ),
            (
                "replacement_bus_pattern_count".to_string(),
                output.summary.replacement_bus_pattern_count as u64,
            ),
        ]);

        Ok(AdapterBuildArtifacts {
            canonical: bundle_from_output(&output),
            edge_geometries: Some(output.edge_geometries),
            services: output.services,
            station_mappings: Some(output.station_mappings),
            rejected_city_candidates: Some(output.rejected_city_candidates),
            plain_name_fallback_gap_registry_candidates: Vec::new(),
            quarantined_fallback_gap_cities: Vec::new(),
            quarantined_authoritative_zero_edge_cities: Vec::new(),
            quarantined_promoted_attachment_gap_cities: Vec::new(),
            duplicates: output.duplicates,
            issues: output.issues,
            counters,
            notes: vec![
                format!("adapter={}", self.adapter_id()),
                format!("target={}", request.target.id),
            ],
            source_artifacts: Vec::new(),
            city_id_redirects: None,
            station_identity: None,
        })
    }
}

impl PipelineAdapter for GtfsBasicAdapter {
    fn adapter_id(&self) -> &'static str {
        "gtfs_basic"
    }

    fn build(&self, request: AdapterBuildRequest<'_>) -> Result<AdapterBuildArtifacts> {
        let gtfs = request.source_by_role_or_kind("schedule", SourceKind::Gtfs)?;
        let gtfs_path = schedule_gtfs_path(gtfs)?;
        let country_code = gtfs.definition.country_code.clone();
        let rail_geometry_sources = request.sources_by_role("rail_geometry");
        let authority_registry =
            load_geometry_authority_registry(request.manifest_dir, request.target)?;
        let output = if rail_geometry_sources.is_empty() {
            build_gtfs_basic_dataset_with_rail_geometry(
                GtfsBasicBuildInputs {
                    gtfs_path: &gtfs_path,
                    gtfs_source_id: &gtfs.definition.id,
                    country_code: &country_code,
                    dataset_version: request.dataset_version,
                    generated_at: request.generated_at,
                    source_snapshots: request.source_snapshots,
                    overrides: request.overrides,
                },
                None,
                None,
                None,
            )?
        } else {
            let mut loaded_networks = Vec::new();
            let mut loaded_network_refs = Vec::new();
            let mut source_ids = Vec::new();
            for source in rail_geometry_sources {
                let loader = authority_registry
                    .as_ref()
                    .and_then(|registry| {
                        authority_loader_for_source_id(registry, &source.definition.id)
                    })
                    .with_context(|| {
                        format!(
                            "target {} is missing an authority loader for {}",
                            request.target.id, source.definition.id
                        )
                    })?;
                let network = match loader {
                    GeometryAuthorityLoader::SncfRfnGeojson => {
                        RailGeometryNetwork::load_sncf_rfn_geojson(&source.local_path)
                    }
                    GeometryAuthorityLoader::GeofabrikRailwaysGpkg => {
                        RailGeometryNetwork::load_geofabrik_railways_gpkg(&source.local_path)
                    }
                }
                .with_context(|| {
                    format!(
                        "failed to load rail geometry authority {} for target {}",
                        source.definition.id, request.target.id
                    )
                })?;
                source_ids.push(source.definition.id.clone());
                loaded_networks.push(network);
            }
            let single_source_id = (source_ids.len() == 1).then(|| source_ids[0].clone());
            for network in &loaded_networks {
                loaded_network_refs.push(network);
            }
            let merged_network = (loaded_networks.len() > 1)
                .then(|| RailGeometryNetwork::merge(&loaded_network_refs));
            let merged_source_id = if let Some(source_id) = single_source_id.clone() {
                source_id
            } else {
                format!("composite:{}", source_ids.join("+"))
            };
            build_gtfs_basic_dataset_with_loaded_rail_geometry(
                GtfsBasicBuildInputs {
                    gtfs_path: &gtfs_path,
                    gtfs_source_id: &gtfs.definition.id,
                    country_code: &country_code,
                    dataset_version: request.dataset_version,
                    generated_at: request.generated_at,
                    source_snapshots: request.source_snapshots,
                    overrides: request.overrides,
                },
                single_source_id
                    .as_ref()
                    .and_then(|_| loaded_networks.first())
                    .or(merged_network.as_ref()),
                Some(&merged_source_id),
            )?
        };

        let counters = BTreeMap::from([
            (
                "gtfs_station_count".to_string(),
                output.summary.gtfs_station_count as u64,
            ),
            (
                "source_rejected_city_candidate_count".to_string(),
                output.rejected_city_candidates.records.len() as u64,
            ),
            (
                "source_demoted_city_candidate_count".to_string(),
                output
                    .rejected_city_candidates
                    .records
                    .iter()
                    .filter(|record| {
                        record.resolution
                            == crate::RejectedCityCandidateResolution::DemotedToParentCity
                    })
                    .count() as u64,
            ),
            (
                "source_unresolved_city_candidate_count".to_string(),
                output
                    .rejected_city_candidates
                    .records
                    .iter()
                    .filter(|record| {
                        record.resolution
                            != crate::RejectedCityCandidateResolution::DemotedToParentCity
                    })
                    .count() as u64,
            ),
            (
                "gtfs_invalid_coordinate_row_count".to_string(),
                output.summary.gtfs_stop_drops.invalid_coordinate_count,
            ),
            (
                "gtfs_placeholder_station_name_count".to_string(),
                output
                    .summary
                    .gtfs_stop_drops
                    .placeholder_station_name_count,
            ),
            (
                "gtfs_duplicate_station_key_count".to_string(),
                output.summary.gtfs_stop_drops.duplicate_station_key_count,
            ),
            (
                "service_pattern_count".to_string(),
                output.summary.service_pattern_count as u64,
            ),
            (
                "replacement_bus_pattern_count".to_string(),
                output.summary.replacement_bus_pattern_count as u64,
            ),
        ]);

        Ok(AdapterBuildArtifacts {
            canonical: bundle_from_basic_output(&output),
            edge_geometries: Some(output.edge_geometries),
            services: output.services,
            station_mappings: Some(output.station_mappings),
            rejected_city_candidates: Some(output.rejected_city_candidates),
            plain_name_fallback_gap_registry_candidates: Vec::new(),
            quarantined_fallback_gap_cities: Vec::new(),
            quarantined_authoritative_zero_edge_cities: Vec::new(),
            quarantined_promoted_attachment_gap_cities: Vec::new(),
            duplicates: output.duplicates,
            issues: output.issues,
            counters,
            notes: vec![
                format!("adapter={}", self.adapter_id()),
                format!("target={}", request.target.id),
                format!("country_code={country_code}"),
            ],
            source_artifacts: Vec::new(),
            city_id_redirects: None,
            station_identity: None,
        })
    }
}

impl PipelineAdapter for AggregateBundleAdapter {
    fn adapter_id(&self) -> &'static str {
        "aggregate_bundle"
    }

    fn build(&self, request: AdapterBuildRequest<'_>) -> Result<AdapterBuildArtifacts> {
        build_aggregate_bundle(request)
    }
}

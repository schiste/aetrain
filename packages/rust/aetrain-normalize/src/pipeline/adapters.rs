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

/// Rail geometry networks of a target, split into the primary authority tier
/// and the fallback tier (primary merged with the target's
/// `fallback_rail_geometry_source_ids`).
struct TargetRailGeometry {
    primary: Option<(String, RailGeometryNetwork)>,
    fallback: Option<(String, RailGeometryNetwork)>,
    /// Primary merged with the target's out-of-service track sources.
    out_of_service: Option<(String, RailGeometryNetwork)>,
    /// Primary merged with the `light_rail` track of the target's Geofabrik
    /// sources (primary and fallback), read in the same pass as their
    /// railway networks.
    light_rail: Option<(String, RailGeometryNetwork)>,
}

impl TargetRailGeometry {
    fn primary_tier(&self) -> Option<RailGeometryTier<'_>> {
        self.primary
            .as_ref()
            .map(|(source_id, network)| RailGeometryTier {
                network,
                source_id: Some(source_id.as_str()),
            })
    }

    fn fallback_tier(&self) -> Option<RailGeometryTier<'_>> {
        self.fallback
            .as_ref()
            .map(|(source_id, network)| RailGeometryTier {
                network,
                source_id: Some(source_id.as_str()),
            })
    }

    fn out_of_service_tier(&self) -> Option<RailGeometryTier<'_>> {
        self.out_of_service
            .as_ref()
            .map(|(source_id, network)| RailGeometryTier {
                network,
                source_id: Some(source_id.as_str()),
            })
    }

    fn light_rail_tier(&self) -> Option<RailGeometryTier<'_>> {
        self.light_rail
            .as_ref()
            .map(|(source_id, network)| RailGeometryTier {
                network,
                source_id: Some(source_id.as_str()),
            })
    }
}

/// Provenance id for a set of rail geometry sources: the source id itself for
/// one source, `composite:<a>+<b>...` for several.
fn rail_geometry_network_id(source_ids: &[String]) -> Option<String> {
    match source_ids {
        [] => None,
        [single] => Some(single.clone()),
        many => Some(format!("composite:{}", many.join("+"))),
    }
}

/// Loads one rail geometry source: its network and, for Geofabrik
/// GeoPackages, its separate `light_rail` track layer.
fn load_rail_geometry_source(
    authority_registry: Option<&GeometryAuthorityRegistry>,
    target: &TargetDefinition,
    source: &crate::FetchedSource,
) -> Result<(RailGeometryNetwork, Option<RailGeometryNetwork>)> {
    let loader = authority_registry
        .and_then(|registry| authority_loader_for_source_id(registry, &source.definition.id))
        .with_context(|| {
            format!(
                "target {} is missing an authority loader for {}",
                target.id, source.definition.id
            )
        })?;
    RailGeometryNetwork::load_with_loader_and_light_rail(&source.local_path, &loader).with_context(
        || {
            format!(
                "failed to load rail geometry authority {} for target {}",
                source.definition.id, target.id
            )
        },
    )
}

/// Loads the target's rail geometry sources into the two geometry tiers.
///
/// `primary_override` lets an adapter supply an already-loaded primary
/// network (the SNCF adapter loads RFN without a registry lookup).
fn load_target_rail_geometry(
    request: &AdapterBuildRequest<'_>,
    authority_registry: Option<&GeometryAuthorityRegistry>,
    primary_override: Option<(String, RailGeometryNetwork)>,
) -> Result<TargetRailGeometry> {
    let fallback_ids = &request.target.fallback_rail_geometry_source_ids;
    let out_of_service_ids = &request.target.out_of_service_rail_geometry_source_ids;
    let (out_of_service_sources, operating_sources): (Vec<_>, Vec<_>) = request
        .sources_by_role("rail_geometry")
        .into_iter()
        .partition(|source| out_of_service_ids.contains(&source.definition.id));
    let (fallback_sources, primary_sources): (Vec<_>, Vec<_>) = operating_sources
        .into_iter()
        .partition(|source| fallback_ids.contains(&source.definition.id));

    let mut primary_ids = Vec::new();
    let mut primary_networks = Vec::new();
    let mut light_rail_networks = Vec::new();
    let mut light_rail_source_ids = Vec::new();
    if let Some((source_id, network)) = primary_override {
        primary_ids.push(source_id);
        primary_networks.push(network);
    } else {
        for source in &primary_sources {
            let (network, light_rail) =
                load_rail_geometry_source(authority_registry, request.target, source)?;
            primary_networks.push(network);
            primary_ids.push(source.definition.id.clone());
            if let Some(light_rail) = light_rail {
                light_rail_networks.push(light_rail);
                light_rail_source_ids.push(source.definition.id.clone());
            }
        }
    }
    let primary_network = match primary_networks.len() {
        0 => None,
        1 => primary_networks.pop(),
        _ => Some(RailGeometryNetwork::merge(
            &primary_networks.iter().collect::<Vec<_>>(),
        )),
    };

    let mut fallback_networks = Vec::new();
    let mut fallback_source_ids = Vec::new();
    for source in &fallback_sources {
        let (network, light_rail) =
            load_rail_geometry_source(authority_registry, request.target, source)?;
        fallback_networks.push(network);
        fallback_source_ids.push(source.definition.id.clone());
        if let Some(light_rail) = light_rail {
            light_rail_networks.push(light_rail);
            light_rail_source_ids.push(source.definition.id.clone());
        }
    }
    let fallback = if fallback_networks.is_empty() {
        None
    } else {
        let mut refs = primary_network.iter().collect::<Vec<_>>();
        refs.extend(fallback_networks.iter());
        let mut all_ids = primary_ids.clone();
        all_ids.extend(fallback_source_ids);
        let merged = RailGeometryNetwork::merge(&refs);
        rail_geometry_network_id(&all_ids).map(|source_id| (source_id, merged))
    };

    let mut out_of_service_networks = Vec::new();
    let mut out_of_service_source_ids = Vec::new();
    for source in &out_of_service_sources {
        let (network, _) = load_rail_geometry_source(authority_registry, request.target, source)?;
        out_of_service_networks.push(network);
        out_of_service_source_ids.push(source.definition.id.clone());
    }
    let out_of_service = if out_of_service_networks.is_empty() {
        None
    } else {
        // Merged with the primary authority only (not the fallback tier):
        // out-of-service sections connect to the operating track around them.
        let mut refs = primary_network.iter().collect::<Vec<_>>();
        refs.extend(out_of_service_networks.iter());
        let mut all_ids = primary_ids.clone();
        all_ids.extend(out_of_service_source_ids);
        let merged = RailGeometryNetwork::merge(&refs);
        rail_geometry_network_id(&all_ids).map(|source_id| (source_id, merged))
    };

    let light_rail = if light_rail_networks.is_empty() {
        None
    } else {
        // Merged with the primary authority only, like the out-of-service
        // tier: the main OpenStreetMap networks are already the fallback
        // tier, and duplicating them here would double the target's memory.
        let mut refs = primary_network.iter().collect::<Vec<_>>();
        refs.extend(light_rail_networks.iter());
        let mut all_ids = primary_ids.clone();
        all_ids.extend(light_rail_source_ids);
        let merged = RailGeometryNetwork::merge(&refs);
        rail_geometry_network_id(&all_ids).map(|source_id| (source_id, merged))
    };

    Ok(TargetRailGeometry {
        primary: primary_network
            .and_then(|network| rail_geometry_network_id(&primary_ids).map(|id| (id, network))),
        fallback,
        out_of_service,
        light_rail,
    })
}

impl PipelineAdapter for SncfAdapter {
    fn adapter_id(&self) -> &'static str {
        "sncf_fr"
    }

    fn build(&self, request: AdapterBuildRequest<'_>) -> Result<AdapterBuildArtifacts> {
        let gtfs = request.source_by_role_or_kind("schedule", SourceKind::Gtfs)?;
        let stations =
            request.source_by_role_or_kind("stations_reference", SourceKind::Supplementary)?;
        // The primary SNCF authority is the RFN line geometry: the first
        // rail_geometry source that is not declared as a fallback.
        let fallback_ids = &request.target.fallback_rail_geometry_source_ids;
        let out_of_service_ids = &request.target.out_of_service_rail_geometry_source_ids;
        let rail_geometry = request
            .sources_by_role("rail_geometry")
            .into_iter()
            .find(|source| {
                !fallback_ids.contains(&source.definition.id)
                    && !out_of_service_ids.contains(&source.definition.id)
            });
        let primary = rail_geometry
            .map(|source| {
                RailGeometryNetwork::load_sncf_rfn_geojson(&source.local_path)
                    .map(|network| (source.definition.id.clone(), network))
            })
            .transpose()?;
        let authority_registry =
            load_geometry_authority_registry(request.manifest_dir, request.target)?;
        let rail_geometry =
            load_target_rail_geometry(&request, authority_registry.as_ref(), primary)?;
        let output = build_sncf_dataset_with_rail_geometry_tiers(
            SncfBuildInputs {
                gtfs_path: &gtfs.local_path,
                stations_csv_path: &stations.local_path,
                gtfs_source_id: &gtfs.definition.id,
                station_reference_source_id: &stations.definition.id,
                dataset_version: request.dataset_version,
                generated_at: request.generated_at,
                source_snapshots: request.source_snapshots.clone(),
                overrides: request.overrides,
            },
            rail_geometry.primary_tier(),
            rail_geometry.fallback_tier(),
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
        let authority_registry =
            load_geometry_authority_registry(request.manifest_dir, request.target)?;
        let rail_geometry = load_target_rail_geometry(&request, authority_registry.as_ref(), None)?;
        let output = build_gtfs_basic_dataset_with_rail_geometry_tiers(
            GtfsBasicBuildInputs {
                gtfs_path: &gtfs_path,
                gtfs_source_id: &gtfs.definition.id,
                country_code: &country_code,
                dataset_version: request.dataset_version,
                generated_at: request.generated_at,
                source_snapshots: request.source_snapshots.clone(),
                overrides: request.overrides,
                unroutable_hops_are_road_replacement: gtfs
                    .definition
                    .unroutable_hops_are_road_replacement,
            },
            RailGeometryTiers {
                primary: rail_geometry.primary_tier(),
                fallback: rail_geometry.fallback_tier(),
                out_of_service: rail_geometry.out_of_service_tier(),
                light_rail: rail_geometry.light_rail_tier(),
            },
        )?;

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

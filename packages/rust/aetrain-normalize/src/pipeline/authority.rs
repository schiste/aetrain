use super::*;

pub(super) fn build_country_geometry_authority_records(
    authority_registry: Option<&GeometryAuthorityRegistry>,
    route_geometry_anomalies: &[PipelineRouteGeometryAnomalyRecord],
    promoted_domestic_authority_gap_details: &[PipelinePromotedDomesticAuthorityGapRecord],
    rail_authority_defect_details: &[PipelineRailAuthorityDefectRecord],
) -> Vec<PipelineCountryGeometryAuthorityRecord> {
    let Some(authority_registry) = authority_registry else {
        return Vec::new();
    };

    authority_registry
        .countries
        .iter()
        .map(|entry| {
            let missing_domestic_authority_count = route_geometry_anomalies
                .iter()
                .filter(|record| {
                    record.geometry_resolution_status == "missing_domestic_authority"
                        && record.from_country_code == entry.country_code
                })
                .count() as u64;
            let promoted_station_attachment_gap_count = promoted_domestic_authority_gap_details
                .iter()
                .filter(|record| {
                    record.country_code == entry.country_code
                        && record.authority_gap_reason == "authority_station_attachment_gap"
                })
                .count() as u64;
            let promoted_topology_no_route_gap_count = promoted_domestic_authority_gap_details
                .iter()
                .filter(|record| {
                    record.country_code == entry.country_code
                        && record.authority_gap_reason == "authority_topology_no_route"
                })
                .count() as u64;
            let promoted_rejected_implausible_authority_detour_count = rail_authority_defect_details
                .iter()
                .filter(|record| {
                    record.from_country_code == entry.country_code
                        && record.to_country_code == entry.country_code
                        && record.authority_defect_reason == "implausible_authority_detour"
                })
                .count()
                as u64;
            let customer_facing_blockers = build_country_customer_facing_blockers(
                entry,
                missing_domestic_authority_count,
                promoted_station_attachment_gap_count,
                promoted_topology_no_route_gap_count,
                promoted_rejected_implausible_authority_detour_count,
            );
            PipelineCountryGeometryAuthorityRecord {
                country_code: entry.country_code.clone(),
                status: geometry_authority_status_label(&entry.status).to_string(),
                promoted: entry.status.is_promoted(),
                customer_facing: entry.customer_facing,
                customer_facing_ready: entry.customer_facing && customer_facing_blockers.is_empty(),
                customer_facing_blockers,
                source_id: entry.source_id.clone(),
                source_ids: country_authority_source_ids(entry),
                missing_domestic_authority_count,
                promoted_station_attachment_gap_count,
                promoted_topology_no_route_gap_count,
                promoted_rejected_implausible_authority_detour_count,
                max_promoted_station_attachment_gap_count: entry
                    .max_promoted_station_attachment_gap_count,
                max_promoted_topology_no_route_gap_count: entry
                    .max_promoted_topology_no_route_gap_count,
                max_promoted_rejected_implausible_authority_detour_count: entry
                    .max_promoted_rejected_implausible_authority_detour_count,
                rejected_rail_authority_count: route_geometry_anomalies
                    .iter()
                    .filter(|record| {
                        record.geometry_resolution_status == "rejected_rail_authority"
                            && record.from_country_code == entry.country_code
                            && record.to_country_code == entry.country_code
                    })
                    .count() as u64,
                notes: entry.notes.clone(),
            }
        })
        .collect()
}

pub(super) fn official_municipality_country_codes(
    registry_source_coverage: Option<&RegistrySourceCoverageReport>,
) -> BTreeSet<String> {
    let Some(registry_source_coverage) = registry_source_coverage else {
        return BTreeSet::new();
    };
    registry_source_coverage
        .sources
        .iter()
        .filter(|source| {
            source.active
                && source.trust_tier == aetrain_registry::RegistryTrustTier::Official
                && matches!(
                    source.authority_role,
                    aetrain_registry::RegistryAuthorityRole::MunicipalityIdentity
                        | aetrain_registry::RegistryAuthorityRole::CityIdentity
                )
        })
        .flat_map(|source| {
            source
                .country_codes
                .iter()
                .map(|country| country.to_ascii_uppercase())
        })
        .collect()
}

pub(super) fn build_corridor_geometry_authority_records(
    authority_registry: Option<&GeometryAuthorityRegistry>,
    route_geometry_anomalies: &[PipelineRouteGeometryAnomalyRecord],
) -> Vec<PipelineCorridorGeometryAuthorityRecord> {
    let Some(authority_registry) = authority_registry else {
        return Vec::new();
    };

    authority_registry
        .corridors
        .iter()
        .map(|entry| {
            let cross_border_unresolved_count = route_geometry_anomalies
                .iter()
                .filter(|record| {
                    record.geometry_resolution_status == "cross_border_unresolved"
                        && countries_match_corridor(
                            &record.from_country_code,
                            &record.to_country_code,
                            &entry.from_country_code,
                            &entry.to_country_code,
                        )
                })
                .count() as u64;
            let customer_facing_blockers =
                build_corridor_customer_facing_blockers(entry, cross_border_unresolved_count);
            PipelineCorridorGeometryAuthorityRecord {
                corridor_id: entry.corridor_id.clone(),
                from_country_code: entry.from_country_code.clone(),
                to_country_code: entry.to_country_code.clone(),
                status: geometry_authority_status_label(&entry.status).to_string(),
                promoted: entry.status.is_promoted(),
                customer_facing: entry.customer_facing,
                customer_facing_ready: entry.customer_facing && customer_facing_blockers.is_empty(),
                customer_facing_blockers,
                source_id: entry.source_id.clone(),
                cross_border_unresolved_count,
                notes: entry.notes.clone(),
            }
        })
        .collect()
}

pub(super) fn build_country_customer_facing_blockers(
    entry: &CountryGeometryAuthorityDefinition,
    missing_domestic_authority_count: u64,
    promoted_station_attachment_gap_count: u64,
    promoted_topology_no_route_gap_count: u64,
    promoted_rejected_implausible_authority_detour_count: u64,
) -> Vec<String> {
    let mut blockers = Vec::new();
    if !entry.customer_facing {
        blockers.push("not_marked_customer_facing".to_string());
    }
    if !entry.status.is_promoted() {
        blockers.push("authority_not_promoted".to_string());
    }
    if missing_domestic_authority_count > 0 {
        blockers.push("missing_domestic_authority".to_string());
    }
    if promoted_station_attachment_gap_count > 0 {
        blockers.push("authority_station_attachment_gap".to_string());
    }
    if promoted_topology_no_route_gap_count > 0 {
        blockers.push("authority_topology_no_route".to_string());
    }
    if promoted_rejected_implausible_authority_detour_count > 0 {
        blockers.push("implausible_authority_detour".to_string());
    }
    blockers
}

pub(super) fn build_corridor_customer_facing_blockers(
    entry: &CorridorGeometryAuthorityDefinition,
    cross_border_unresolved_count: u64,
) -> Vec<String> {
    let mut blockers = Vec::new();
    if !entry.customer_facing {
        blockers.push("not_marked_customer_facing".to_string());
    }
    if !entry.status.is_promoted() {
        blockers.push("authority_not_promoted".to_string());
    }
    if cross_border_unresolved_count > 0 {
        blockers.push("cross_border_unresolved".to_string());
    }
    blockers
}

pub(super) fn build_customer_facing_country_backlog(
    country_geometry_authorities: &[PipelineCountryGeometryAuthorityRecord],
) -> Vec<PipelineCustomerFacingCountryBacklogRecord> {
    let mut records = country_geometry_authorities
        .iter()
        .map(|record| {
            let blocker_score = record.missing_domestic_authority_count
                + record.promoted_station_attachment_gap_count
                + record.promoted_topology_no_route_gap_count
                + record.promoted_rejected_implausible_authority_detour_count;
            let next_actions = build_customer_facing_country_next_actions(record);
            PipelineCustomerFacingCountryBacklogRecord {
                country_code: record.country_code.clone(),
                source_id: record.source_id.clone(),
                release_blocked: !record.customer_facing_ready,
                blocker_score,
                blocker_reasons: record.customer_facing_blockers.clone(),
                next_actions,
                missing_domestic_authority_count: record.missing_domestic_authority_count,
                station_attachment_gap_count: record.promoted_station_attachment_gap_count,
                topology_no_route_gap_count: record.promoted_topology_no_route_gap_count,
                rejected_implausible_authority_detour_count: record
                    .promoted_rejected_implausible_authority_detour_count,
            }
        })
        .collect::<Vec<_>>();
    records.sort_by(|left, right| {
        right
            .release_blocked
            .cmp(&left.release_blocked)
            .then_with(|| right.blocker_score.cmp(&left.blocker_score))
            .then_with(|| left.country_code.cmp(&right.country_code))
    });
    records
}

pub(super) fn build_customer_facing_country_next_actions(
    record: &PipelineCountryGeometryAuthorityRecord,
) -> Vec<String> {
    let mut actions = Vec::new();
    if !record.customer_facing {
        actions.push("do_not_mark_customer_facing_until_quality_gates_pass".to_string());
    }
    if !record.promoted {
        actions.push("onboard_and_promote_domestic_authority_layer".to_string());
    }
    if record.missing_domestic_authority_count > 0 {
        actions.push("close_missing_domestic_authority_backlog".to_string());
    }
    if record.promoted_station_attachment_gap_count > 0 {
        actions.push("fix_station_attachment_coverage_clusters".to_string());
    }
    if record.promoted_topology_no_route_gap_count > 0 {
        actions.push("repair_authority_topology_no_route_gaps".to_string());
    }
    if record.promoted_rejected_implausible_authority_detour_count > 0 {
        actions.push("resolve_implausible_authority_detour_corridors".to_string());
    }
    actions
}

pub(super) fn build_customer_facing_corridor_backlog(
    corridor_geometry_authorities: &[PipelineCorridorGeometryAuthorityRecord],
) -> Vec<PipelineCustomerFacingCorridorBacklogRecord> {
    let mut records = corridor_geometry_authorities
        .iter()
        .map(|record| {
            let mut next_actions = Vec::new();
            if !record.customer_facing {
                next_actions
                    .push("do_not_mark_customer_facing_until_corridor_is_promoted".to_string());
            }
            if !record.promoted {
                next_actions.push("onboard_and_promote_corridor_authority".to_string());
            }
            if record.cross_border_unresolved_count > 0 {
                next_actions.push("resolve_cross_border_geometry_backlog".to_string());
            }
            PipelineCustomerFacingCorridorBacklogRecord {
                corridor_id: record.corridor_id.clone(),
                source_id: record.source_id.clone(),
                release_blocked: !record.customer_facing_ready,
                blocker_score: record.cross_border_unresolved_count,
                blocker_reasons: record.customer_facing_blockers.clone(),
                next_actions,
                cross_border_unresolved_count: record.cross_border_unresolved_count,
            }
        })
        .collect::<Vec<_>>();
    records.sort_by(|left, right| {
        right
            .release_blocked
            .cmp(&left.release_blocked)
            .then_with(|| right.blocker_score.cmp(&left.blocker_score))
            .then_with(|| left.corridor_id.cmp(&right.corridor_id))
    });
    records
}

pub(super) fn build_customer_facing_release_backlog_summary(
    counters: &BTreeMap<String, u64>,
    country_backlog: &[PipelineCustomerFacingCountryBacklogRecord],
    corridor_backlog: &[PipelineCustomerFacingCorridorBacklogRecord],
) -> PipelineCustomerFacingReleaseBacklogSummary {
    let customer_facing_target_enabled = counters.contains_key("customer_facing_scope_edge_count");
    let customer_facing_edge_count = counter_value(counters, "customer_facing_scope_edge_count");
    let release_ready_country_count = country_backlog
        .iter()
        .filter(|record| !record.release_blocked)
        .count() as u64;
    let blocked_country_count = country_backlog
        .iter()
        .filter(|record| record.release_blocked)
        .count() as u64;
    let release_ready_corridor_count = corridor_backlog
        .iter()
        .filter(|record| !record.release_blocked)
        .count() as u64;
    let blocked_corridor_count = corridor_backlog
        .iter()
        .filter(|record| record.release_blocked)
        .count() as u64;
    let highest_priority_country = country_backlog
        .iter()
        .filter(|record| record.release_blocked)
        .max_by_key(|record| record.blocker_score)
        .map(|record| record.country_code.clone());
    let highest_priority_corridor = corridor_backlog
        .iter()
        .filter(|record| record.release_blocked)
        .max_by_key(|record| record.blocker_score)
        .map(|record| record.corridor_id.clone());
    let mut recommended_next_steps = Vec::new();
    if customer_facing_target_enabled && customer_facing_edge_count == 0 {
        recommended_next_steps.push(
            "do_not_enable_customer_facing_release_until_nonzero_edge_scope_exists".to_string(),
        );
    }
    if highest_priority_country.is_some() {
        recommended_next_steps.push("finish_highest_priority_country_backlog_first".to_string());
    }
    if highest_priority_corridor.is_some() {
        recommended_next_steps
            .push("keep_cross_border_corridors_out_of_scope_until_promoted".to_string());
    }
    PipelineCustomerFacingReleaseBacklogSummary {
        customer_facing_target_enabled,
        customer_facing_edge_count,
        release_ready_country_count,
        blocked_country_count,
        release_ready_corridor_count,
        blocked_corridor_count,
        highest_priority_country,
        highest_priority_corridor,
        recommended_next_steps,
    }
}

pub(super) fn geometry_authority_status_label(status: &GeometryAuthorityStatus) -> &'static str {
    match status {
        GeometryAuthorityStatus::Planned => "planned",
        GeometryAuthorityStatus::Ingested => "ingested",
        GeometryAuthorityStatus::TopologyClean => "topology_clean",
        GeometryAuthorityStatus::ProductionReady => "production_ready",
    }
}

pub(super) fn country_authority_source_ids(
    entry: &CountryGeometryAuthorityDefinition,
) -> Vec<String> {
    let mut source_ids = Vec::new();
    if let Some(source_id) = &entry.source_id {
        source_ids.push(source_id.clone());
    }
    for source_id in &entry.source_ids {
        if !source_ids.iter().any(|existing| existing == source_id) {
            source_ids.push(source_id.clone());
        }
    }
    source_ids
}

pub(super) fn authority_network_id_for_source_ids(source_ids: &[String]) -> Option<String> {
    match source_ids {
        [] => None,
        [source_id] => Some(source_id.clone()),
        _ => Some(format!("composite:{}", source_ids.join("+"))),
    }
}

pub(super) fn country_authority_network_id(
    entry: &CountryGeometryAuthorityDefinition,
) -> Option<String> {
    authority_network_id_for_source_ids(&country_authority_source_ids(entry))
}

pub(super) fn country_authority_has_source_id(
    entry: &CountryGeometryAuthorityDefinition,
    source_id: &str,
) -> bool {
    country_authority_network_id(entry).as_deref() == Some(source_id)
        || country_authority_source_ids(entry)
            .iter()
            .any(|entry_source_id| entry_source_id == source_id)
}

pub(super) fn countries_match_corridor(
    left_from: &str,
    left_to: &str,
    right_from: &str,
    right_to: &str,
) -> bool {
    (left_from.eq_ignore_ascii_case(right_from) && left_to.eq_ignore_ascii_case(right_to))
        || (left_from.eq_ignore_ascii_case(right_to) && left_to.eq_ignore_ascii_case(right_from))
}

pub(super) fn load_pipeline_authority_networks(
    authority_registry: Option<&GeometryAuthorityRegistry>,
    source_artifacts: &[PipelineSourceArtifact],
    target_root: &Path,
) -> BTreeMap<String, RailGeometryNetwork> {
    let Some(authority_registry) = authority_registry else {
        return BTreeMap::new();
    };

    let artifacts_by_source_id = source_artifacts
        .iter()
        .map(|artifact| (artifact.source_id.as_str(), artifact))
        .collect::<BTreeMap<_, _>>();
    let mut networks = BTreeMap::new();

    for country in &authority_registry.countries {
        let source_ids = country_authority_source_ids(country);
        let Some(network_id) = authority_network_id_for_source_ids(&source_ids) else {
            continue;
        };
        let mut loaded_networks = Vec::new();
        for source_id in source_ids {
            if let Some(network) = load_pipeline_authority_network(
                authority_registry,
                &artifacts_by_source_id,
                target_root,
                country.loader.as_ref(),
                &source_id,
            ) {
                loaded_networks.push(network);
            }
        }
        let network = match loaded_networks.len() {
            0 => None,
            1 => loaded_networks.into_iter().next(),
            _ => {
                let refs = loaded_networks.iter().collect::<Vec<_>>();
                Some(RailGeometryNetwork::merge(&refs))
            }
        };
        if let Some(network) = network {
            networks.insert(network_id, network);
        }
    }

    for corridor in &authority_registry.corridors {
        let Some(source_id) = &corridor.source_id else {
            continue;
        };
        if let Some(network) = load_pipeline_authority_network(
            authority_registry,
            &artifacts_by_source_id,
            target_root,
            corridor.loader.as_ref(),
            source_id,
        ) {
            networks.insert(source_id.clone(), network);
        }
    }

    networks
}

pub(super) fn export_rail_network_artifacts(
    reuse: Option<&Path>,
    authority_registry: Option<&GeometryAuthorityRegistry>,
    source_artifacts: &[PipelineSourceArtifact],
    target_root: &Path,
) -> Result<Option<PathBuf>> {
    let Some(authority_registry) = authority_registry else {
        return Ok(None);
    };
    let artifacts_by_source_id = source_artifacts
        .iter()
        .map(|artifact| (artifact.source_id.as_str(), artifact))
        .collect::<BTreeMap<_, _>>();
    let candidates = rail_network_artifact_source_candidates(authority_registry);
    if candidates.is_empty() {
        return Ok(None);
    }

    let rail_network_dir = target_root.join("rail-network");
    let source_dir = rail_network_dir.join("sources");
    recreate_dir(&rail_network_dir)?;
    fs::create_dir_all(&source_dir)
        .with_context(|| format!("failed to create {}", source_dir.display()))?;

    let cached = reuse
        .and_then(|dir| {
            read_json::<PipelineRailNetworkArtifactManifest>(&dir.join("manifest.json")).ok()
        })
        .filter(|manifest| manifest.version == 1);
    let mut sources = Vec::new();
    for (source_id, fallback_loader) in candidates {
        let Some(source_artifact) = artifacts_by_source_id.get(source_id.as_str()) else {
            continue;
        };
        let Some(loader) =
            authority_loader_for_source_id(authority_registry, &source_id).or(fallback_loader)
        else {
            continue;
        };
        let file_name = format!("{}.json", safe_artifact_file_name(&source_id));
        let relative_file = format!("sources/{file_name}");
        if let (Some(dir), Some(manifest)) = (reuse, &cached) {
            if let Some(record) = manifest.sources.iter().find(|r| {
                r.source_id == source_id
                    && r.source_sha256 == source_artifact.sha256
                    && r.file == relative_file
            }) {
                let origin = dir.join(&relative_file);
                if let Ok(artifact) = read_json::<RailNetworkArtifact>(&origin) {
                    if artifact.schema_version == 1
                        && artifact.source_id == source_id
                        && artifact.source_sha256.as_ref() == Some(&source_artifact.sha256)
                        && artifact.nodes.len() == record.node_count
                        && artifact.segments.len() == record.segment_count
                        && artifact.node_count == record.node_count
                        && artifact.segment_count == record.segment_count
                        && artifact.component_count == record.component_count
                    {
                        fs::copy(origin, source_dir.join(&file_name))?;
                        sources.push(record.clone());
                        continue;
                    }
                }
            }
        }
        let network =
            load_pipeline_authority_network_from_source(source_artifact, target_root, &loader)
                .with_context(|| {
                    format!("failed to build rail network artifact for {source_id}")
                })?;
        let artifact = network
            .to_artifact(source_id.clone(), Some(source_artifact.sha256.clone()))
            .with_context(|| format!("failed to serialize rail network for {source_id}"))?;
        write_json_compact(&source_dir.join(&file_name), &artifact)?;
        sources.push(PipelineRailNetworkArtifactRecord {
            source_id,
            source_sha256: source_artifact.sha256.clone(),
            file: relative_file,
            node_count: artifact.node_count,
            segment_count: artifact.segment_count,
            component_count: artifact.component_count,
        });
    }

    if sources.is_empty() {
        return Ok(None);
    }

    let manifest = PipelineRailNetworkArtifactManifest {
        version: 1,
        source_count: sources.len(),
        sources,
    };
    write_json(&rail_network_dir.join("manifest.json"), &manifest)?;
    Ok(Some(rail_network_dir))
}

pub(super) fn rail_network_artifact_source_candidates(
    authority_registry: &GeometryAuthorityRegistry,
) -> BTreeMap<String, Option<GeometryAuthorityLoader>> {
    let mut candidates = BTreeMap::<String, Option<GeometryAuthorityLoader>>::new();
    for source in &authority_registry.sources {
        candidates.insert(source.source_id.clone(), Some(source.loader.clone()));
    }
    for country in &authority_registry.countries {
        for source_id in country_authority_source_ids(country) {
            candidates
                .entry(source_id)
                .or_insert_with(|| country.loader.clone());
        }
    }
    for corridor in &authority_registry.corridors {
        if let Some(source_id) = &corridor.source_id {
            candidates
                .entry(source_id.clone())
                .or_insert_with(|| corridor.loader.clone());
        }
    }
    candidates
}

pub(super) fn load_pipeline_authority_network(
    authority_registry: &GeometryAuthorityRegistry,
    artifacts_by_source_id: &BTreeMap<&str, &PipelineSourceArtifact>,
    target_root: &Path,
    fallback_loader: Option<&GeometryAuthorityLoader>,
    source_id: &str,
) -> Option<RailGeometryNetwork> {
    let artifact = artifacts_by_source_id.get(source_id)?;
    let loader = authority_loader_for_source_id(authority_registry, source_id)
        .or_else(|| fallback_loader.cloned())?;
    if let Ok(Some(network)) =
        load_cached_pipeline_authority_network(artifact, target_root, source_id)
    {
        return Some(network);
    }
    load_pipeline_authority_network_from_source(artifact, target_root, &loader).ok()
}

pub(super) fn load_cached_pipeline_authority_network(
    source_artifact: &PipelineSourceArtifact,
    target_root: &Path,
    source_id: &str,
) -> Result<Option<RailGeometryNetwork>> {
    let path = cached_rail_network_artifact_path(target_root, source_id);
    if !path.exists() {
        return Ok(None);
    }
    let artifact: RailNetworkArtifact = read_json(&path)?;
    if artifact.source_id != source_id
        || artifact.source_sha256.as_deref() != Some(source_artifact.sha256.as_str())
    {
        return Ok(None);
    }
    RailGeometryNetwork::from_artifact(artifact).map(Some)
}

pub(super) fn cached_rail_network_artifact_path(target_root: &Path, source_id: &str) -> PathBuf {
    target_root
        .join("rail-network")
        .join("sources")
        .join(format!("{}.json", safe_artifact_file_name(source_id)))
}

pub(super) fn load_pipeline_authority_network_from_source(
    artifact: &PipelineSourceArtifact,
    target_root: &Path,
    loader: &GeometryAuthorityLoader,
) -> Result<RailGeometryNetwork> {
    let path = resolve_pipeline_source_artifact_path(artifact, &target_root.display().to_string());
    RailGeometryNetwork::load_with_loader(&path, loader)
}

pub(super) fn safe_artifact_file_name(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '-'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn customer_facing_release_backlog_summary_prioritizes_largest_blocker() {
        let country_backlog = vec![
            PipelineCustomerFacingCountryBacklogRecord {
                country_code: "FR".to_string(),
                source_id: Some("sncf-fr-rfn-lines".to_string()),
                release_blocked: true,
                blocker_score: 111,
                blocker_reasons: vec!["implausible_authority_detour".to_string()],
                next_actions: vec!["resolve_implausible_authority_detour_corridors".to_string()],
                missing_domestic_authority_count: 24,
                station_attachment_gap_count: 20,
                topology_no_route_gap_count: 4,
                rejected_implausible_authority_detour_count: 67,
            },
            PipelineCustomerFacingCountryBacklogRecord {
                country_code: "CH".to_string(),
                source_id: None,
                release_blocked: true,
                blocker_score: 4000,
                blocker_reasons: vec!["missing_domestic_authority".to_string()],
                next_actions: vec!["onboard_and_promote_domestic_authority_layer".to_string()],
                missing_domestic_authority_count: 4000,
                station_attachment_gap_count: 0,
                topology_no_route_gap_count: 0,
                rejected_implausible_authority_detour_count: 0,
            },
        ];
        let corridor_backlog = vec![PipelineCustomerFacingCorridorBacklogRecord {
            corridor_id: "CH-DE".to_string(),
            source_id: None,
            release_blocked: true,
            blocker_score: 43,
            blocker_reasons: vec!["cross_border_unresolved".to_string()],
            next_actions: vec!["resolve_cross_border_geometry_backlog".to_string()],
            cross_border_unresolved_count: 43,
        }];
        let counters = BTreeMap::from([("customer_facing_scope_edge_count".to_string(), 0)]);

        let summary = build_customer_facing_release_backlog_summary(
            &counters,
            &country_backlog,
            &corridor_backlog,
        );

        assert!(summary.customer_facing_target_enabled);
        assert_eq!(summary.customer_facing_edge_count, 0);
        assert_eq!(summary.highest_priority_country.as_deref(), Some("CH"));
        assert_eq!(summary.highest_priority_corridor.as_deref(), Some("CH-DE"));
        assert!(summary.recommended_next_steps.contains(
            &"do_not_enable_customer_facing_release_until_nonzero_edge_scope_exists".to_string()
        ));
    }

    #[test]
    fn country_authority_network_id_supports_composite_sources() {
        let authority = CountryGeometryAuthorityDefinition {
            country_code: "ES".to_string(),
            source_id: None,
            source_ids: vec![
                "es-geofabrik-andalucia-railways-gpkg".to_string(),
                "es-geofabrik-madrid-railways-gpkg".to_string(),
            ],
            loader: None,
            status: GeometryAuthorityStatus::Ingested,
            customer_facing: false,
            max_promoted_station_attachment_gap_count: None,
            max_promoted_topology_no_route_gap_count: None,
            max_promoted_rejected_implausible_authority_detour_count: None,
            notes: None,
        };

        assert_eq!(
            country_authority_network_id(&authority).as_deref(),
            Some(
                "composite:es-geofabrik-andalucia-railways-gpkg+es-geofabrik-madrid-railways-gpkg"
            )
        );
        assert!(country_authority_has_source_id(
            &authority,
            "es-geofabrik-madrid-railways-gpkg"
        ));
        assert!(country_authority_has_source_id(
            &authority,
            "composite:es-geofabrik-andalucia-railways-gpkg+es-geofabrik-madrid-railways-gpkg"
        ));
    }
}

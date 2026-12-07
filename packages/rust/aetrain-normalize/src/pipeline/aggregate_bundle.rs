use super::*;

#[derive(Clone, Debug)]
pub(super) struct AggregateTargetInput {
    pub(super) target_id: String,
    pub(super) manifest: PipelineArtifactManifest,
    pub(super) canonical: DatasetBundle,
    pub(super) edge_geometries: EdgeGeometryArtifact,
    pub(super) services: ServicePatternArtifact,
    pub(super) station_mappings: Option<StationMappingReport>,
    pub(super) rejected_city_candidates: Option<crate::RejectedCityCandidateReport>,
    pub(super) issues: Vec<NormalizationIssue>,
}

pub(super) fn load_aggregate_target_input(
    output_root: &Path,
    target_id: &str,
) -> Result<AggregateTargetInput> {
    let artifact_manifest_path = output_root.join(target_id).join("artifact-manifest.json");
    let manifest: PipelineArtifactManifest = read_json(&artifact_manifest_path)
        .with_context(|| format!("failed to load manifest for dependency target {target_id}"))?;
    let canonical_dir = manifest.outputs.canonical_dir.as_ref().with_context(|| {
        format!(
            "target {} does not export canonical artifacts required for aggregation",
            target_id
        )
    })?;
    let canonical_dir = PathBuf::from(canonical_dir);

    let canonical = read_json::<DatasetBundle>(&canonical_dir.join("bundle.json"))?;
    let edge_geometries = read_canonical_edge_geometries(&canonical_dir)?;
    let services_path = canonical_dir.join("services.json");
    let services = if services_path.exists() {
        read_json::<ServicePatternArtifact>(&services_path)?
    } else {
        ServicePatternArtifact::default()
    };
    let station_mappings_path = canonical_dir.join("station-mappings.json");
    let station_mappings = if station_mappings_path.exists() {
        Some(read_json::<StationMappingReport>(&station_mappings_path)?)
    } else {
        None
    };
    let rejected_city_candidates_path = canonical_dir.join("rejected-city-candidates.json");
    let rejected_city_candidates = if rejected_city_candidates_path.exists() {
        Some(read_json::<crate::RejectedCityCandidateReport>(
            &rejected_city_candidates_path,
        )?)
    } else {
        None
    };
    let _duplicates =
        read_json::<DuplicateCityReport>(&canonical_dir.join("duplicate-candidates.json"))?;
    let issues = read_json::<Vec<NormalizationIssue>>(&canonical_dir.join("issues.json"))?;

    Ok(AggregateTargetInput {
        target_id: target_id.to_string(),
        manifest,
        canonical,
        edge_geometries,
        services,
        station_mappings,
        rejected_city_candidates,
        issues,
    })
}

pub(super) fn build_aggregate_bundle(
    request: AdapterBuildRequest<'_>,
) -> Result<AdapterBuildArtifacts> {
    if request.target.input_target_ids.is_empty() {
        bail!(
            "aggregate target {} must declare input_target_ids",
            request.target.id
        );
    }
    // Aggregates build from their input targets. The only sources they may
    // declare are city-enrichment snapshots (e.g. the Wikidata settlements
    // snapshot), which are fetched/pinned through the normal source machinery.
    if let Some(source) = request
        .sources
        .iter()
        .find(|source| source.definition.role.as_deref() != Some(CITY_ENRICHMENT_SOURCE_ROLE))
    {
        bail!(
            "aggregate target {} may only declare source_ids with role {}, found {}",
            request.target.id,
            CITY_ENRICHMENT_SOURCE_ROLE,
            source.definition.id
        );
    }
    let enrichment_snapshot = request
        .optional_source_by_role(CITY_ENRICHMENT_SOURCE_ROLE)
        .map(|source| {
            let bytes = fs::read(&source.local_path).with_context(|| {
                format!(
                    "failed to read enrichment snapshot {}",
                    source.local_path.display()
                )
            })?;
            crate::WikidataSnapshot::from_json(&bytes).with_context(|| {
                format!(
                    "invalid enrichment snapshot for source {}",
                    source.definition.id
                )
            })
        })
        .transpose()?;
    let previous_cities = request
        .previous_runtime_dir
        .map(load_previous_runtime_cities)
        .transpose()?;

    let mut dependency_inputs = request
        .target
        .input_target_ids
        .iter()
        .map(|target_id| load_aggregate_target_input(request.output_root, target_id))
        .collect::<Result<Vec<_>>>()?;
    let authority_registry =
        load_geometry_authority_registry(request.manifest_dir, request.target)?;

    let mut source_snapshots = merge_source_snapshots(&dependency_inputs);
    let mut source_artifacts = merge_source_artifacts(&dependency_inputs);
    for source in &request.sources {
        let target_root = request.output_root.join(&request.target.id);
        source_snapshots.push(SourceSnapshot {
            source_id: source.definition.id.clone(),
            fetched_at: source.fetched_at.clone(),
            version_hint: source
                .probe_version
                .clone()
                .or_else(|| source.etag.clone())
                .or_else(|| source.last_modified.clone()),
        });
        source_artifacts.push(PipelineSourceArtifact {
            source_id: source.definition.id.clone(),
            local_path: source_artifact_local_path_for_export(&source.local_path, &target_root),
            fetched_at: source.fetched_at.clone(),
            sha256: source.sha256.clone(),
            version_hint: source
                .probe_version
                .clone()
                .or_else(|| source.etag.clone())
                .or_else(|| source.last_modified.clone()),
        });
    }
    let rejected_city_candidates = merge_rejected_city_candidates(&dependency_inputs);
    let mut notes = vec![format!(
        "Aggregated canonical outputs from {} validated targets.",
        dependency_inputs.len()
    )];
    let mut counters = BTreeMap::from([
        (
            "dependency_target_count".to_string(),
            dependency_inputs.len() as u64,
        ),
        (
            "dependency_source_count".to_string(),
            source_snapshots.len() as u64,
        ),
        (
            "station_reference_invalid_coordinate_count".to_string(),
            sum_dependency_counter(
                &dependency_inputs,
                "station_reference_invalid_coordinate_count",
            ),
        ),
        (
            "gtfs_invalid_coordinate_row_count".to_string(),
            sum_dependency_counter(&dependency_inputs, "gtfs_invalid_coordinate_row_count"),
        ),
        (
            "gtfs_placeholder_station_name_count".to_string(),
            sum_dependency_counter(&dependency_inputs, "gtfs_placeholder_station_name_count"),
        ),
        (
            "gtfs_duplicate_station_key_count".to_string(),
            sum_dependency_counter(&dependency_inputs, "gtfs_duplicate_station_key_count"),
        ),
        (
            "source_rejected_city_candidate_count".to_string(),
            sum_dependency_counter(&dependency_inputs, "source_rejected_city_candidate_count"),
        ),
        (
            "source_demoted_city_candidate_count".to_string(),
            sum_dependency_counter(&dependency_inputs, "source_demoted_city_candidate_count"),
        ),
        (
            "source_unresolved_city_candidate_count".to_string(),
            sum_dependency_counter(&dependency_inputs, "source_unresolved_city_candidate_count"),
        ),
    ]);

    let mut misplaced_station_issues = Vec::new();
    let misplaced_station_repairs = repair_misplaced_feed_stations(
        &mut dependency_inputs,
        request.target.id.as_str(),
        &mut misplaced_station_issues,
    );
    counters.insert(
        "misplaced_feed_station_repaired_count".to_string(),
        misplaced_station_repairs.len() as u64,
    );
    let mut merged_cities = merge_cities(&dependency_inputs, request.target.id.as_str());
    merged_cities.issues.extend(misplaced_station_issues);
    counters.insert(
        "route_like_city_demoted_count".to_string(),
        merged_cities.route_like_demotion_stats.demoted_count,
    );
    counters.insert(
        "route_like_city_unresolved_count".to_string(),
        merged_cities.route_like_demotion_stats.unresolved_count,
    );
    counters.insert(
        "route_like_city_ambiguous_count".to_string(),
        merged_cities.route_like_demotion_stats.ambiguous_count,
    );
    let registry_overlay = load_registry_overlay_bundle(request.manifest_dir, request.target)?;
    let external_station_qids = registry_overlay
        .as_ref()
        .map(|overlay| {
            overlay
                .stations
                .iter()
                .filter_map(|station| {
                    station
                        .wikidata_qid
                        .clone()
                        .map(|qid| (station.station_id.clone(), qid))
                })
                .collect::<BTreeMap<_, _>>()
        })
        .unwrap_or_default();
    let settlement_names = enrichment_snapshot
        .as_ref()
        .map(SettlementNameIndex::from_snapshot);
    let cross_feed_identity = apply_cross_feed_identity(
        &dependency_inputs,
        &mut merged_cities,
        &external_station_qids,
        settlement_names.as_ref(),
        request.target.id.as_str(),
    );
    insert_cross_feed_identity_counters(&mut counters, &cross_feed_identity);
    let station_id_remap = &cross_feed_identity.station_remap;
    if let Some(overlay) = registry_overlay.as_ref() {
        let overlay_stats = apply_registry_city_authority(
            &mut merged_cities.cities,
            &mut merged_cities.city_id_remap,
            overlay,
            request.target.id.as_str(),
            &mut merged_cities.issues,
        );
        merged_cities.aliases = rebuild_alias_records(&merged_cities.cities);
        counters.insert(
            "registry_overlay_match_count".to_string(),
            overlay_stats.matched_count,
        );
        counters.insert(
            "registry_overlay_unmatched_count".to_string(),
            overlay_stats.unmatched_count,
        );
        counters.insert(
            "registry_overlay_ambiguous_count".to_string(),
            overlay_stats.ambiguous_count,
        );
        counters.insert(
            "registry_overlay_country_correction_count".to_string(),
            overlay_stats.country_corrected_count,
        );
        counters.insert(
            "registry_overlay_station_rescue_count".to_string(),
            overlay_stats.station_promoted_count,
        );
    }
    let country_authority_stats = apply_geometric_country_authority(
        crate::CountryIndex::embedded(),
        &mut merged_cities.cities,
        &mut merged_cities.city_id_remap,
        request.target.id.as_str(),
        &mut merged_cities.issues,
    );
    insert_country_authority_counters(&mut counters, &country_authority_stats);
    merged_cities.aliases = rebuild_alias_records(&merged_cities.cities);
    let pre_cleanup_station_mappings = merge_station_mappings(
        &dependency_inputs,
        &merged_cities.city_id_remap,
        station_id_remap,
    );
    cleanup_station_like_and_zz_residual_cities(
        &mut merged_cities.cities,
        &mut merged_cities.city_id_remap,
        &pre_cleanup_station_mappings,
        request.target.id.as_str(),
        &mut merged_cities.issues,
    );
    let post_cleanup_remap = build_aggregate_city_id_remap(
        merged_cities.cities.iter().collect(),
        request.target.id.as_str(),
        &mut merged_cities.issues,
    );
    if !post_cleanup_remap.is_empty() {
        for (from_city_id, to_city_id) in &post_cleanup_remap {
            rebind_city_id_remap(&mut merged_cities.city_id_remap, from_city_id, to_city_id);
        }
        merged_cities.cities =
            collapse_cities_by_remap(merged_cities.cities.drain(..), &post_cleanup_remap)
                .into_values()
                .collect();
    }
    counters.insert(
        "route_like_city_unresolved_count".to_string(),
        merged_cities
            .cities
            .iter()
            .filter(|city| route_like_candidate_record(city).is_some())
            .count() as u64,
    );
    let pre_merge_station_mappings = merge_station_mappings(
        &dependency_inputs,
        &merged_cities.city_id_remap,
        station_id_remap,
    );
    let plain_name_fallback_gap_registry_candidates =
        promote_plain_name_fallback_gap_registry_cities(
            &mut merged_cities.cities,
            &mut merged_cities.city_id_remap,
            &pre_merge_station_mappings,
            registry_overlay.as_ref(),
            request.target.id.as_str(),
            &mut merged_cities.issues,
        )?;
    counters.insert(
        "plain_name_fallback_gap_registry_candidate_count".to_string(),
        plain_name_fallback_gap_registry_candidates.len() as u64,
    );
    counters.insert(
        "plain_name_fallback_gap_registry_resolved_count".to_string(),
        plain_name_fallback_gap_registry_candidates
            .iter()
            .filter(|record| {
                record.registry_resolution_status == "resolved_exact_registry_city_match"
            })
            .count() as u64,
    );
    merged_cities.aliases = rebuild_alias_records(&merged_cities.cities);
    let mut stations = merge_stations(
        &dependency_inputs,
        &merged_cities.city_id_remap,
        station_id_remap,
        request.target.id.as_str(),
    )?;
    if let Some(overlay) = registry_overlay.as_ref() {
        let station_overlay_stats = apply_registry_station_authority(
            &mut stations,
            overlay,
            request.target.id.as_str(),
            &mut merged_cities.issues,
        );
        counters.insert(
            "registry_overlay_station_qid_match_count".to_string(),
            station_overlay_stats.matched_count,
        );
        counters.insert(
            "registry_overlay_station_qid_applied_count".to_string(),
            station_overlay_stats.applied_count,
        );
        counters.insert(
            "registry_overlay_station_qid_unmatched_count".to_string(),
            station_overlay_stats.unmatched_count,
        );
        counters.insert(
            "registry_overlay_station_qid_conflict_count".to_string(),
            station_overlay_stats.conflict_count,
        );
    }
    let (station_country_mismatch_count, station_country_unresolved_count) =
        count_station_country_mismatches(
            crate::CountryIndex::embedded(),
            &stations,
            &merged_cities.cities,
        );
    counters.insert(
        "station_country_geometry_mismatch_count".to_string(),
        station_country_mismatch_count,
    );
    counters.insert(
        "station_country_geometry_unresolved_count".to_string(),
        station_country_unresolved_count,
    );
    let mut services = merge_service_patterns(
        &dependency_inputs,
        &merged_cities.city_id_remap,
        station_id_remap,
    );
    let mut edges = merge_edges(&dependency_inputs, &merged_cities.city_id_remap);
    let mut edge_geometries =
        merge_edge_geometries(&dependency_inputs, &merged_cities.city_id_remap);
    let foreign_domestic_feed_leakage_rejected_count = reject_foreign_domestic_feed_leakage(
        &mut edges,
        &mut edge_geometries,
        &merged_cities.cities,
        request.target.id.as_str(),
        &mut merged_cities.issues,
    );
    let foreign_cross_border_feed_leakage_rejected_count = reject_foreign_cross_border_feed_leakage(
        &mut edges,
        &mut edge_geometries,
        &merged_cities.cities,
        request.target.id.as_str(),
        &mut merged_cities.issues,
    );
    let plausible_link_durations =
        plausible_service_link_durations(&services, &merged_cities.cities);
    let impossible_edge_speed_stats = reject_impossible_edge_speeds(
        &mut edges,
        &mut edge_geometries,
        &merged_cities.cities,
        &plausible_link_durations,
        request.target.id.as_str(),
        &mut merged_cities.issues,
    );
    let impossible_edge_speed_rejected_count = impossible_edge_speed_stats.rejected_count;
    counters.insert(
        "impossible_edge_speed_repaired_count".to_string(),
        impossible_edge_speed_stats.repaired_count,
    );
    let duration_consistent_geometry_reselected_count = select_duration_consistent_edge_geometries(
        &mut edge_geometries,
        &dependency_inputs,
        &merged_cities.city_id_remap,
        &merged_cities.cities,
        &edges,
    );
    counters.insert(
        "duration_consistent_geometry_reselected_count".to_string(),
        duration_consistent_geometry_reselected_count,
    );
    let degenerate_route_geometry_rejected_count = reject_degenerate_drawn_geometries(
        &mut edge_geometries,
        &merged_cities.cities,
        request.target.id.as_str(),
        &mut merged_cities.issues,
    );
    counters.insert(
        "degenerate_route_geometry_rejected_count".to_string(),
        degenerate_route_geometry_rejected_count,
    );
    let invalid_railway_route_geometry_rejected_count = reject_invalid_railway_layer_geometries(
        &mut edge_geometries,
        &merged_cities.cities,
        &edges,
        request.target.id.as_str(),
        &mut merged_cities.issues,
    );
    let invalid_gtfs_shape_geometry_rejected_count = reject_invalid_gtfs_shape_geometries(
        &mut edge_geometries,
        &merged_cities.cities,
        &edges,
        request.target.id.as_str(),
        &mut merged_cities.issues,
    );
    let aggregate_rail_geometry_repair_count = apply_aggregate_rail_geometry_authority(
        &mut edge_geometries,
        AggregateGeometryAuthorityContext {
            cities: &merged_cities.cities,
            edges: &edges,
            inputs: &dependency_inputs,
            manifest: request.manifest,
            authority_registry: authority_registry.as_ref(),
            aggregate_source_id: request.target.id.as_str(),
        },
        &mut merged_cities.issues,
    )?;
    counters.insert(
        "aggregate_rail_geometry_repair_count".to_string(),
        aggregate_rail_geometry_repair_count,
    );
    counters.insert(
        "foreign_domestic_feed_leakage_rejected_count".to_string(),
        foreign_domestic_feed_leakage_rejected_count,
    );
    counters.insert(
        "foreign_cross_border_feed_leakage_rejected_count".to_string(),
        foreign_cross_border_feed_leakage_rejected_count,
    );
    counters.insert(
        "impossible_edge_speed_rejected_count".to_string(),
        impossible_edge_speed_rejected_count,
    );
    counters.insert(
        "invalid_railway_route_geometry_rejected_count".to_string(),
        invalid_railway_route_geometry_rejected_count,
    );
    counters.insert(
        "invalid_gtfs_shape_geometry_rejected_count".to_string(),
        invalid_gtfs_shape_geometry_rejected_count,
    );
    insert_route_geometry_coverage_counters(&mut counters, &edge_geometries);
    let mut station_mappings = merge_station_mappings(
        &dependency_inputs,
        &merged_cities.city_id_remap,
        station_id_remap,
    );
    let quarantined_fallback_gap_cities = quarantine_unresolved_fallback_gap_pseudo_cities(
        AggregateDatasetMut {
            cities: &mut merged_cities.cities,
            aliases: &mut merged_cities.aliases,
            stations: &mut stations,
            edges: &mut edges,
            edge_geometries: &mut edge_geometries,
            station_mappings: &mut station_mappings,
        },
        &services,
        settlement_names.as_ref(),
        request.target.id.as_str(),
        &mut merged_cities.issues,
    );
    let quarantined_authoritative_zero_edge_cities =
        quarantine_authoritative_zero_edge_fallback_gap_cities(
            AggregateDatasetMut {
                cities: &mut merged_cities.cities,
                aliases: &mut merged_cities.aliases,
                stations: &mut stations,
                edges: &mut edges,
                edge_geometries: &mut edge_geometries,
                station_mappings: &mut station_mappings,
            },
            request.target.id.as_str(),
            &mut merged_cities.issues,
        );
    let aggregate_promoted_authority_networks = load_aggregate_promoted_country_authority_networks(
        &dependency_inputs,
        request.manifest,
        authority_registry.as_ref(),
    )?;
    let quarantined_promoted_attachment_gap_cities =
        quarantine_placeholder_promoted_attachment_gap_cities(
            AggregateDatasetMut {
                cities: &mut merged_cities.cities,
                aliases: &mut merged_cities.aliases,
                stations: &mut stations,
                edges: &mut edges,
                edge_geometries: &mut edge_geometries,
                station_mappings: &mut station_mappings,
            },
            &services,
            authority_registry.as_ref(),
            &aggregate_promoted_authority_networks,
            request.target.id.as_str(),
            &mut merged_cities.issues,
        );
    counters.insert(
        "quarantined_fallback_gap_city_count".to_string(),
        quarantined_fallback_gap_cities.len() as u64,
    );
    counters.insert(
        "quarantined_authoritative_zero_edge_city_count".to_string(),
        quarantined_authoritative_zero_edge_cities.len() as u64,
    );
    counters.insert(
        "quarantined_promoted_attachment_gap_city_count".to_string(),
        quarantined_promoted_attachment_gap_cities.len() as u64,
    );
    let zero_edge_settlement_duplicates = enrichment_snapshot
        .as_ref()
        .map(|snapshot| {
            find_zero_edge_settlement_duplicates(&merged_cities.cities, &edges, snapshot)
        })
        .unwrap_or_default();
    let folded_zero_edge_settlement_duplicate_count = fold_zero_edge_settlement_duplicates(
        AggregateDatasetMut {
            cities: &mut merged_cities.cities,
            aliases: &mut merged_cities.aliases,
            stations: &mut stations,
            edges: &mut edges,
            edge_geometries: &mut edge_geometries,
            station_mappings: &mut station_mappings,
        },
        &mut services,
        &mut merged_cities.city_id_remap,
        &zero_edge_settlement_duplicates,
        request.target.id.as_str(),
        &mut merged_cities.issues,
    );
    counters.insert(
        "folded_zero_edge_settlement_duplicate_count".to_string(),
        folded_zero_edge_settlement_duplicate_count,
    );
    if request.target.customer_facing_scope_only {
        let customer_facing_scope_stats = apply_customer_facing_release_scope(
            AggregateDatasetMut {
                cities: &mut merged_cities.cities,
                aliases: &mut merged_cities.aliases,
                stations: &mut stations,
                edges: &mut edges,
                edge_geometries: &mut edge_geometries,
                station_mappings: &mut station_mappings,
            },
            authority_registry.as_ref(),
            request.target.id.as_str(),
            &mut merged_cities.issues,
        )?;
        insert_customer_facing_scope_counters(&mut counters, &customer_facing_scope_stats);
        notes.push(format!(
            "Customer-facing scope retained {} cities, {} stations, and {} edges.",
            customer_facing_scope_stats.kept_city_count,
            customer_facing_scope_stats.kept_station_count,
            customer_facing_scope_stats.kept_edge_count
        ));
    }
    filter_service_patterns_to_cities(&mut services, &merged_cities.cities);
    counters.insert(
        "service_pattern_count".to_string(),
        services.patterns.len() as u64,
    );
    counters.insert(
        "replacement_bus_pattern_count".to_string(),
        services
            .patterns
            .iter()
            .filter(|pattern| pattern.replacement_bus)
            .count() as u64,
    );
    if let Some(snapshot) = enrichment_snapshot.as_ref() {
        let (enrichment_stats, sitelinks) =
            apply_wikidata_enrichment(&mut merged_cities.cities, snapshot);
        insert_wikidata_enrichment_counters(&mut counters, &enrichment_stats);
        apply_interest_scores(&mut merged_cities.cities, &edges, &sitelinks);
        merged_cities.aliases = rebuild_alias_records(&merged_cities.cities);
        notes.push(format!(
            "Wikidata enrichment matched {} cities ({} by existing QID, {} by name); {} ambiguous, {} unmatched.",
            enrichment_stats.matched_existing_qid_count + enrichment_stats.matched_by_name_count,
            enrichment_stats.matched_existing_qid_count,
            enrichment_stats.matched_by_name_count,
            enrichment_stats.ambiguous_count,
            enrichment_stats.unmatched_count
        ));
    } else {
        apply_computed_city_enrichment(&mut merged_cities.cities, &edges);
    }
    insert_population_coverage_counters(&mut counters, &merged_cities.cities);
    let (city_id_redirects, city_id_redirect_stats) = build_city_id_redirects(
        &merged_cities.cities,
        &merged_cities.city_id_remap,
        &country_authority_stats.id_changes,
        &cross_feed_identity.city_merges,
        previous_cities.as_deref(),
    );
    insert_city_redirect_counters(
        &mut counters,
        &city_id_redirect_stats,
        previous_cities.is_some(),
    );
    counters.insert(
        "residual_station_like_city_count".to_string(),
        merged_cities
            .cities
            .iter()
            .filter(|city| is_station_qualified_city_name(&city.display_name))
            .count() as u64,
    );
    counters.insert(
        "residual_zz_city_count".to_string(),
        merged_cities
            .cities
            .iter()
            .filter(|city| city.country_code == "ZZ")
            .count() as u64,
    );
    let duplicates = recompute_duplicates(request.generated_at, &merged_cities.cities);

    let mut issues = dependency_inputs
        .iter()
        .flat_map(|input| input.issues.iter().cloned())
        .collect::<Vec<_>>();
    issues.extend(merged_cities.issues);

    let canonical = DatasetBundle {
        meta: DatasetMeta {
            schema_version: request.manifest.schema_version,
            dataset_version: request.dataset_version.to_string(),
            generated_at: request.generated_at.to_string(),
            source_snapshots,
            attribution_path: "attribution.json".to_string(),
        },
        cities: merged_cities.cities,
        stations,
        edges,
        aliases: merged_cities.aliases,
    };

    Ok(AdapterBuildArtifacts {
        canonical,
        edge_geometries: Some(edge_geometries),
        services,
        station_mappings: Some(station_mappings),
        rejected_city_candidates: Some(rejected_city_candidates),
        plain_name_fallback_gap_registry_candidates,
        quarantined_fallback_gap_cities,
        quarantined_authoritative_zero_edge_cities,
        quarantined_promoted_attachment_gap_cities,
        duplicates,
        issues,
        counters,
        notes,
        source_artifacts,
        city_id_redirects: Some(city_id_redirects),
        station_identity: Some(cross_feed_identity.station_report),
    })
}

/// Sums a per-target counter across all dependency inputs.
fn sum_dependency_counter(dependency_inputs: &[AggregateTargetInput], key: &str) -> u64 {
    dependency_inputs
        .iter()
        .map(|input| {
            input
                .manifest
                .summary
                .counters
                .get(key)
                .copied()
                .unwrap_or(0)
        })
        .sum()
}

fn insert_customer_facing_scope_counters(
    counters: &mut BTreeMap<String, u64>,
    customer_facing_scope_stats: &CustomerFacingScopeStats,
) {
    counters.insert(
        "customer_facing_scope_city_count".to_string(),
        customer_facing_scope_stats.kept_city_count,
    );
    counters.insert(
        "customer_facing_scope_station_count".to_string(),
        customer_facing_scope_stats.kept_station_count,
    );
    counters.insert(
        "customer_facing_scope_edge_count".to_string(),
        customer_facing_scope_stats.kept_edge_count,
    );
    counters.insert(
        "customer_facing_scope_removed_city_count".to_string(),
        customer_facing_scope_stats.removed_city_count,
    );
    counters.insert(
        "customer_facing_scope_removed_station_count".to_string(),
        customer_facing_scope_stats.removed_station_count,
    );
    counters.insert(
        "customer_facing_scope_removed_edge_count".to_string(),
        customer_facing_scope_stats.removed_edge_count,
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CustomerFacingScopeStats {
    pub(super) kept_city_count: u64,
    pub(super) kept_station_count: u64,
    pub(super) kept_edge_count: u64,
    pub(super) removed_city_count: u64,
    pub(super) removed_station_count: u64,
    pub(super) removed_edge_count: u64,
}

pub(super) fn apply_customer_facing_release_scope(
    data: AggregateDatasetMut<'_>,
    authority_registry: Option<&GeometryAuthorityRegistry>,
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> Result<CustomerFacingScopeStats> {
    let AggregateDatasetMut {
        cities,
        aliases,
        stations,
        edges,
        edge_geometries,
        station_mappings,
    } = data;
    let Some(authority_registry) = authority_registry else {
        bail!(
            "aggregate target {} requires geometry_authority_registry_path when customer_facing_scope_only is enabled",
            aggregate_source_id
        );
    };
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let original_edge_count = edges.len();
    edges.retain(|edge| {
        cities_by_id
            .get(&edge.from_city_id)
            .zip(cities_by_id.get(&edge.to_city_id))
            .is_some_and(|(from_city, to_city)| {
                if from_city.country_code == to_city.country_code {
                    authority_registry
                        .country(&from_city.country_code)
                        .is_some_and(|entry| entry.customer_facing)
                } else {
                    authority_registry
                        .corridor(&from_city.country_code, &to_city.country_code)
                        .is_some_and(|entry| entry.customer_facing)
                }
            })
    });
    let kept_city_ids = edges
        .iter()
        .flat_map(|edge| [edge.from_city_id.clone(), edge.to_city_id.clone()])
        .collect::<BTreeSet<_>>();
    let original_city_count = cities.len();
    cities.retain(|city| kept_city_ids.contains(&city.city_id));
    let original_station_count = stations.len();
    stations.retain(|station| kept_city_ids.contains(&station.city_id));
    aliases.retain(|alias| kept_city_ids.contains(&alias.city_id));
    station_mappings
        .records
        .retain(|record| kept_city_ids.contains(&record.city_id));
    let kept_edge_keys = edges
        .iter()
        .map(|edge| (edge.from_city_id.clone(), edge.to_city_id.clone()))
        .collect::<BTreeSet<_>>();
    edge_geometries.geometries.retain(|geometry| {
        kept_edge_keys.contains(&(geometry.from_city_id.clone(), geometry.to_city_id.clone()))
    });
    let kept_city_count = cities.len() as u64;
    let kept_station_count = stations.len() as u64;
    let kept_edge_count = edges.len() as u64;
    let removed_city_count = original_city_count.saturating_sub(cities.len()) as u64;
    let removed_station_count = original_station_count.saturating_sub(stations.len()) as u64;
    let removed_edge_count = original_edge_count.saturating_sub(edges.len()) as u64;
    issues.push(NormalizationIssue {
        severity: crate::IssueSeverity::Info,
        source_id: aggregate_source_id.to_string(),
        entity_ref: "customer-facing-release-scope".to_string(),
        message: format!(
            "applied customer-facing release scope: kept {} cities, {} stations, {} edges; removed {} cities, {} stations, {} edges",
            kept_city_count,
            kept_station_count,
            kept_edge_count,
            removed_city_count,
            removed_station_count,
            removed_edge_count
        ),
    });
    Ok(CustomerFacingScopeStats {
        kept_city_count,
        kept_station_count,
        kept_edge_count,
        removed_city_count,
        removed_station_count,
        removed_edge_count,
    })
}

use super::*;

pub(super) struct ExportPipelineTargetRequest<'a> {
    pub(super) preview_only: bool,
    pub(super) reuse_rail_network: Option<&'a Path>,
    pub(super) manifest: &'a SourceManifest,
    pub(super) manifest_dir: &'a Path,
    pub(super) target: &'a TargetDefinition,
    pub(super) artifacts: &'a AdapterBuildArtifacts,
    pub(super) edge_enrichment: &'a EdgeEnrichmentArtifacts,
    pub(super) sources: &'a [&'a FetchedSource],
    pub(super) output_root: &'a Path,
    pub(super) dataset_version: &'a str,
    pub(super) generated_at: &'a str,
    pub(super) source_snapshots: Vec<SourceSnapshot>,
}

pub(super) fn export_pipeline_target(
    request: ExportPipelineTargetRequest<'_>,
) -> Result<PipelineArtifactManifest> {
    let ExportPipelineTargetRequest {
        preview_only,
        reuse_rail_network,
        manifest,
        manifest_dir,
        target,
        artifacts,
        edge_enrichment,
        sources,
        output_root,
        dataset_version,
        generated_at,
        source_snapshots,
    } = request;
    if preview_only && (!target.web_debug_export || !target.id.ends_with("-preview")) {
        bail!("--preview-only requires a web-debug target ending in -preview");
    }
    let mut target_root = output_root.join(&target.id);
    // Keep trial files isolated from all release manifests and quality reports.
    if preview_only {
        target_root = target_root.join("local");
    }
    fs::create_dir_all(&target_root)
        .with_context(|| format!("failed to create {}", target_root.display()))?;

    let source_artifacts = if artifacts.source_artifacts.is_empty() {
        sources
            .iter()
            .map(|source| PipelineSourceArtifact {
                source_id: source.definition.id.clone(),
                local_path: source_artifact_local_path_for_export(&source.local_path, &target_root),
                fetched_at: source.fetched_at.clone(),
                sha256: source.sha256.clone(),
                version_hint: source
                    .probe_version
                    .clone()
                    .or_else(|| source.etag.clone())
                    .or_else(|| source.last_modified.clone()),
            })
            .collect::<Vec<_>>()
    } else {
        artifacts.source_artifacts.clone()
    };

    let attribution = PipelineAttributionFile {
        dataset_id: manifest.dataset_id.clone(),
        target_id: target.id.clone(),
        dataset_version: dataset_version.to_string(),
        generated_at: generated_at.to_string(),
        sources: source_artifacts,
    };

    let authority_registry = load_geometry_authority_registry(manifest_dir, target)?;
    let registry_overlay = load_registry_overlay_bundle(manifest_dir, target)?;
    let rail_network_dir = if preview_only {
        None
    } else {
        export_rail_network_artifacts(
            reuse_rail_network,
            authority_registry.as_ref(),
            &attribution.sources,
            &target_root,
        )?
    };
    let registry_source_coverage = load_registry_source_coverage_report(manifest_dir, target)?;
    let canonical_dir = if target.canonical_export && !preview_only {
        let canonical_dir = target_root.join("canonical");
        recreate_dir(&canonical_dir)?;
        export_canonical_bundle(
            &canonical_dir,
            artifacts,
            registry_overlay.as_ref(),
            &attribution,
        )?;
        write_edge_enrichment_artifacts(&canonical_dir, edge_enrichment)?;
        Some(canonical_dir)
    } else {
        None
    };

    let web_dir = if target.web_debug_export && !preview_only {
        let runtime_dir = target_root.join("runtime").join("web");
        recreate_dir(&runtime_dir)?;
        export_web_runtime_bundle(
            &runtime_dir,
            &artifacts.canonical,
            &artifacts.edge_geometries,
            &artifacts.services,
            registry_overlay.as_ref(),
            &attribution,
        )?;
        Some(runtime_dir)
    } else {
        None
    };

    if let Some(redirects) = &artifacts.city_id_redirects {
        for dir in [&canonical_dir, &web_dir].into_iter().flatten() {
            write_city_id_redirects(dir, redirects, dataset_version, generated_at)?;
        }
    }

    let web_debug_dir = if target.web_debug_export {
        let runtime_dir = target_root.join("runtime").join("web-debug");
        recreate_dir(&runtime_dir)?;
        export_web_debug_bundle(
            &runtime_dir,
            &artifacts.canonical.meta,
            &artifacts.canonical,
            &artifacts.edge_geometries,
            &artifacts.services,
            registry_overlay.as_ref(),
            &attribution,
        )?;
        if let Some(redirects) = &artifacts.city_id_redirects {
            write_city_id_redirects(&runtime_dir, redirects, dataset_version, generated_at)?;
        }
        write_edge_enrichment_artifacts(&runtime_dir, edge_enrichment)?;
        Some(runtime_dir)
    } else {
        None
    };

    let summary = PipelineBuildSummary {
        city_count: artifacts.canonical.cities.len(),
        station_count: artifacts.canonical.stations.len(),
        edge_count: artifacts.canonical.edges.len(),
        alias_count: artifacts.canonical.aliases.len(),
        duplicate_count: artifacts.duplicates.candidates.len(),
        issue_count: artifacts.issues.len(),
        counters: artifacts.counters.clone(),
    };
    let mut artifact_manifest = PipelineArtifactManifest {
        dataset_id: manifest.dataset_id.clone(),
        target_id: target.id.clone(),
        adapter: target.adapter.clone(),
        dataset_version: dataset_version.to_string(),
        generated_at: generated_at.to_string(),
        source_snapshots,
        source_artifacts: attribution.sources.clone(),
        outputs: PipelineOutputPaths {
            target_root: target_root.display().to_string(),
            canonical_dir: canonical_dir
                .as_ref()
                .map(|path| path.display().to_string()),
            web_dir: web_dir.as_ref().map(|path| path.display().to_string()),
            web_debug_dir: web_debug_dir
                .as_ref()
                .map(|path| path.display().to_string()),
            rail_network_dir: rail_network_dir
                .as_ref()
                .map(|path| path.display().to_string()),
        },
        summary,
        notes: artifacts.notes.clone(),
    };

    if preview_only {
        artifact_manifest
            .notes
            .push("Local map preview only. Release quality checks were not run.".to_string());
        return Ok(artifact_manifest);
    }

    let quality_report = build_quality_report(QualityReportInputs {
        cities: &artifacts.canonical.cities,
        stations: &artifacts.canonical.stations,
        edges: &artifacts.canonical.edges,
        edge_geometries: &resolved_edge_geometries(
            &artifacts.canonical,
            &artifacts.edge_geometries,
        )?,
        services: &artifacts.services,
        station_mappings: artifacts.station_mappings.as_ref(),
        plain_name_fallback_gap_registry_candidates: &artifacts
            .plain_name_fallback_gap_registry_candidates,
        quarantined_fallback_gap_cities: &artifacts.quarantined_fallback_gap_cities,
        quarantined_authoritative_zero_edge_cities: &artifacts
            .quarantined_authoritative_zero_edge_cities,
        quarantined_promoted_attachment_gap_cities: &artifacts
            .quarantined_promoted_attachment_gap_cities,
        counters: &artifacts.counters,
        cross_border_gate_mode: target.cross_border_corridor_gate,
        expected_cross_border_corridors: &target.expected_cross_border_corridors,
        duplicate_count: artifacts.duplicates.candidates.len(),
        authority_registry: authority_registry.as_ref(),
        registry_source_coverage,
        complete_registry_country_codes: &target.complete_registry_country_codes,
        source_artifacts: &attribution.sources,
        target_root: &target_root,
    });

    let failing_gates = quality_report
        .gate_results
        .iter()
        .filter(|gate| gate.status == "fail")
        .map(|gate| format!("{}={} violates {}", gate.metric, gate.actual, gate.target))
        .collect::<Vec<_>>();
    if !failing_gates.is_empty() {
        artifact_manifest.notes.push(format!(
            "Data quality gates currently failing: {}.",
            failing_gates.join(", ")
        ));
    }

    write_json(
        &target_root.join("artifact-manifest.json"),
        &artifact_manifest,
    )?;
    write_json(
        &target_root.join("summary.json"),
        &artifact_manifest.summary,
    )?;
    let quality_dir = target_root.join("quality");
    recreate_dir(&quality_dir)?;
    write_json(
        &quality_dir.join("quality-report.json"),
        &PipelineQualityReportSummary::from_report(&quality_report),
    )?;
    write_json(
        &quality_dir.join("country-quality.json"),
        &quality_report.country_quality,
    )?;
    write_json(
        &quality_dir.join("city-data-report.json"),
        &quality_report.city_data_report,
    )?;
    write_json(
        &quality_dir.join("cross-border-connectivity.json"),
        &quality_report.cross_border_connectivity,
    )?;
    if let Some(station_identity) = &artifacts.station_identity {
        write_json(&quality_dir.join("station-identity.json"), station_identity)?;
    }
    write_json(
        &quality_dir.join("registry-match-report.json"),
        &quality_report.registry_match_report,
    )?;
    if let Some(registry_source_coverage) = &quality_report.registry_source_coverage {
        write_json(
            &quality_dir.join("registry-source-coverage.json"),
            registry_source_coverage,
        )?;
    }
    write_json(
        &quality_dir.join("identity-safety-report.json"),
        &quality_report.identity_safety_report,
    )?;
    write_json(
        &quality_dir.join("station-like-cities.json"),
        &quality_report.station_like_cities,
    )?;
    write_json(
        &quality_dir.join("zz-cities.json"),
        &quality_report.zz_cities,
    )?;
    write_json(
        &quality_dir.join("authoritative-zero-edge-cities.json"),
        &quality_report.authoritative_zero_edge_cities,
    )?;
    write_json(
        &quality_dir.join("replacement-bus-only-cities.json"),
        &quality_report.replacement_bus_only_cities,
    )?;
    write_json(
        &quality_dir.join("close-node-without-edge-summary.json"),
        &quality_report.close_node_without_edge_summary,
    )?;
    write_json(
        &quality_dir.join("close-node-without-edge-candidates.json"),
        &quality_report.close_node_without_edge_candidates,
    )?;
    write_json(
        &quality_dir.join("abbreviation-candidates.json"),
        &quality_report.abbreviation_candidates,
    )?;
    write_json(
        &quality_dir.join("route-like-candidates.json"),
        &quality_report.route_like_candidates,
    )?;
    write_json(
        &quality_dir.join("route-like-residuals.json"),
        &quality_report.route_like_residuals,
    )?;
    write_json(
        &quality_dir.join("non-railway-route-geometries.json"),
        &quality_report.non_railway_route_geometries,
    )?;
    write_json(
        &quality_dir.join("route-geometry-anomalies.json"),
        &quality_report.route_geometry_anomalies,
    )?;
    write_json(
        &quality_dir.join("city-rail-endpoint-mismatches.json"),
        &quality_report.city_rail_endpoint_mismatches,
    )?;
    write_json(
        &quality_dir.join("station-layer-visibility-gaps.json"),
        &quality_report.station_layer_visibility_gaps,
    )?;
    write_json(
        &quality_dir.join("service-graph-audit.json"),
        &quality_report.service_graph_audit,
    )?;
    write_json(
        &quality_dir.join("station-identity-quality.json"),
        &quality_report.station_identity_quality,
    )?;
    write_json(
        &quality_dir.join("domestic-geometry-backlog-by-country.json"),
        &quality_report.domestic_geometry_backlog_by_country,
    )?;
    write_json(
        &quality_dir.join("cross-border-geometry-backlog-by-corridor.json"),
        &quality_report.cross_border_geometry_backlog_by_corridor,
    )?;
    write_json(
        &quality_dir.join("domestic-authority-onboarding-hotspots.json"),
        &quality_report.domestic_authority_onboarding_hotspots,
    )?;
    write_json(
        &quality_dir.join("domestic-authority-gap-clusters.json"),
        &quality_report.domestic_authority_gap_clusters,
    )?;
    write_json(
        &quality_dir.join("domestic-authority-gap-details.json"),
        &quality_report.domestic_authority_gap_details,
    )?;
    write_json(
        &quality_dir.join("rejected-rail-authority-routes.json"),
        &quality_report.rejected_rail_authority_routes,
    )?;
    write_json(
        &quality_dir.join("rejected-shape-plausibility-routes.json"),
        &quality_report.rejected_shape_plausibility_routes,
    )?;
    write_json(
        &quality_dir.join("foreign-cross-border-leakage-routes.json"),
        &quality_report.foreign_cross_border_leakage_routes,
    )?;
    write_json(
        &quality_dir.join("impossible-edge-speed-routes.json"),
        &quality_report.impossible_edge_speed_routes,
    )?;
    write_json(
        &quality_dir.join("degenerate-route-geometries.json"),
        &quality_report.degenerate_route_geometries,
    )?;
    write_json(
        &quality_dir.join("country-geometry-authorities.json"),
        &quality_report.country_geometry_authorities,
    )?;
    write_json(
        &quality_dir.join("corridor-geometry-authorities.json"),
        &quality_report.corridor_geometry_authorities,
    )?;
    write_json(
        &quality_dir.join("rail-authority-defect-details.json"),
        &quality_report.rail_authority_defect_details,
    )?;
    write_json(
        &quality_dir.join("rail-authority-topology-defects.json"),
        &quality_report.rail_authority_topology_defects,
    )?;
    write_json(
        &quality_dir.join("shape-plausibility-defect-details.json"),
        &quality_report.shape_plausibility_defect_details,
    )?;
    write_json(
        &quality_dir.join("promoted-domestic-authority-gap-details.json"),
        &quality_report.promoted_domestic_authority_gap_details,
    )?;
    write_json(
        &quality_dir.join("promoted-station-attachment-gap-details.json"),
        &quality_report.promoted_station_attachment_gap_details,
    )?;
    write_json(
        &quality_dir.join("authority-attachment-coverage-clusters.json"),
        &quality_report.authority_attachment_coverage_clusters,
    )?;
    write_json(
        &quality_dir.join("authority-detour-corridors.json"),
        &quality_report.authority_detour_corridors,
    )?;
    write_json(
        &quality_dir.join("customer-facing-country-backlog.json"),
        &quality_report.customer_facing_country_backlog,
    )?;
    write_json(
        &quality_dir.join("customer-facing-corridor-backlog.json"),
        &quality_report.customer_facing_corridor_backlog,
    )?;
    write_json(
        &quality_dir.join("customer-facing-release-backlog-summary.json"),
        &quality_report.customer_facing_release_backlog_summary,
    )?;
    write_json(
        &quality_dir.join("plain-name-fallback-gap-registry-candidates.json"),
        &quality_report.plain_name_fallback_gap_registry_candidates,
    )?;
    write_json(
        &quality_dir.join("quarantined-fallback-gap-cities.json"),
        &quality_report.quarantined_fallback_gap_cities,
    )?;
    write_json(
        &quality_dir.join("quarantined-authoritative-zero-edge-cities.json"),
        &quality_report.quarantined_authoritative_zero_edge_cities,
    )?;
    write_json(
        &quality_dir.join("quarantined-promoted-attachment-gap-cities.json"),
        &quality_report.quarantined_promoted_attachment_gap_cities,
    )?;
    enforce_customer_facing_geometry_quality(
        target,
        &artifacts.counters,
        &quality_report.gate_results,
    )?;
    Ok(artifact_manifest)
}

pub(super) fn source_artifact_local_path_for_export(
    source_path: &Path,
    target_root: &Path,
) -> String {
    let Ok(source_path) = absolutize_existing_path(source_path) else {
        return source_path.display().to_string();
    };
    let Ok(target_root) = absolutize_existing_path(target_root) else {
        return source_path.display().to_string();
    };
    relative_path_between(&source_path, &target_root)
        .unwrap_or(source_path)
        .display()
        .to_string()
}

pub(super) fn absolutize_existing_path(path: &Path) -> Result<PathBuf> {
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    path.canonicalize()
        .with_context(|| format!("failed to canonicalize {}", path.display()))
}

pub(super) fn relative_path_between(path: &Path, base_dir: &Path) -> Option<PathBuf> {
    let path_components = path.components().collect::<Vec<_>>();
    let base_components = base_dir.components().collect::<Vec<_>>();
    if path_components.first() != base_components.first() {
        return None;
    }

    let common_len = path_components
        .iter()
        .zip(base_components.iter())
        .take_while(|(left, right)| left == right)
        .count();
    let mut relative = PathBuf::new();
    for _ in common_len..base_components.len() {
        relative.push("..");
    }
    for component in &path_components[common_len..] {
        relative.push(component.as_os_str());
    }
    Some(relative)
}

pub(super) fn load_geometry_authority_registry(
    manifest_dir: &Path,
    target: &TargetDefinition,
) -> Result<Option<GeometryAuthorityRegistry>> {
    let Some(path) = target.geometry_authority_registry_path.as_deref() else {
        return Ok(None);
    };
    let registry_path = manifest_dir.join(path);
    GeometryAuthorityRegistry::load(&registry_path).map(Some)
}

pub(super) fn load_registry_source_coverage_report(
    manifest_dir: &Path,
    target: &TargetDefinition,
) -> Result<Option<RegistrySourceCoverageReport>> {
    let Some(path) = target.registry_source_manifest_path.as_deref() else {
        return Ok(None);
    };
    let registry_manifest_path = resolve_manifest_relative_path(manifest_dir, path);
    let registry_manifest = RegistryManifest::load(&registry_manifest_path).with_context(|| {
        format!(
            "failed to load registry source manifest from {}",
            registry_manifest_path.display()
        )
    })?;
    Ok(Some(build_registry_source_coverage_report(
        &registry_manifest,
    )))
}

pub(super) fn load_registry_overlay_bundle(
    manifest_dir: &Path,
    target: &TargetDefinition,
) -> Result<Option<RegistryCanonicalBundle>> {
    let Some(path) = target.registry_overlay_path.as_deref() else {
        return Ok(None);
    };
    let overlay_path = resolve_manifest_relative_path(manifest_dir, path);
    read_json(&overlay_path)
        .with_context(|| {
            format!(
                "failed to load registry overlay bundle from {}",
                overlay_path.display()
            )
        })
        .map(Some)
}

pub(super) fn export_canonical_bundle(
    output_dir: &Path,
    artifacts: &AdapterBuildArtifacts,
    registry_overlay: Option<&RegistryCanonicalBundle>,
    attribution: &PipelineAttributionFile,
) -> Result<()> {
    let edge_geometries =
        resolved_edge_geometries(&artifacts.canonical, &artifacts.edge_geometries)?;
    let station_complexes = build_station_complex_artifact(&artifacts.canonical.stations);
    let station_authority = build_station_authority_artifact(&artifacts.canonical.stations);
    let station_enrichment = build_station_enrichment_artifact(&artifacts.canonical.stations);
    let station_rail_anchors = build_station_rail_anchor_artifact(&artifacts.canonical.stations);
    let station_quality = audit_station_quality(
        &artifacts.canonical.cities,
        &artifacts.canonical.stations,
        &station_complexes,
        &station_rail_anchors,
    );
    let city_rail_profiles = build_city_rail_profile_artifact(
        &artifacts.canonical.cities,
        &artifacts.canonical.stations,
        &edge_geometries,
    );
    let city_index_by_id = artifacts
        .canonical
        .cities
        .iter()
        .enumerate()
        .map(|(index, city)| (city.city_id.clone(), index as u32))
        .collect::<HashMap<_, _>>();
    let service_places = build_runtime_service_place_layer(
        &artifacts.canonical,
        &artifacts.services,
        &city_index_by_id,
    )?;
    let registry_places = build_runtime_registry_place_layer(
        &artifacts.canonical,
        registry_overlay,
        &city_index_by_id,
    )?;
    write_json(&output_dir.join("bundle.json"), &artifacts.canonical)?;
    write_json(&output_dir.join("meta.json"), &artifacts.canonical.meta)?;
    write_json(&output_dir.join("cities.json"), &artifacts.canonical.cities)?;
    write_json(
        &output_dir.join("stations.json"),
        &artifacts.canonical.stations,
    )?;
    write_json(
        &output_dir.join("station-complexes.json"),
        &station_complexes,
    )?;
    write_json(
        &output_dir.join("station-authority.json"),
        &station_authority,
    )?;
    write_json(
        &output_dir.join("station-enrichment.json"),
        &station_enrichment,
    )?;
    write_json(
        &output_dir.join("station-rail-anchors.json"),
        &station_rail_anchors,
    )?;
    write_json(&output_dir.join("station-quality.json"), &station_quality)?;
    write_json(&output_dir.join("edges.json"), &artifacts.canonical.edges)?;
    write_json(&output_dir.join("services.json"), &artifacts.services)?;
    write_json(&output_dir.join("service-places.json"), &service_places)?;
    write_json(&output_dir.join("registry-places.json"), &registry_places)?;
    export_chunked_edge_geometries(output_dir, &edge_geometries)?;
    write_json(
        &output_dir.join("city-rail-profiles.json"),
        &city_rail_profiles,
    )?;
    write_json(
        &output_dir.join("aliases.json"),
        &artifacts.canonical.aliases,
    )?;
    write_json(
        &output_dir.join("duplicate-candidates.json"),
        &artifacts.duplicates,
    )?;
    if let Some(station_mappings) = &artifacts.station_mappings {
        write_json(&output_dir.join("station-mappings.json"), station_mappings)?;
    }
    if let Some(rejected_city_candidates) = &artifacts.rejected_city_candidates {
        write_json(
            &output_dir.join("rejected-city-candidates.json"),
            rejected_city_candidates,
        )?;
    }
    write_json(&output_dir.join("issues.json"), &artifacts.issues)?;
    write_json(&output_dir.join("attribution.json"), attribution)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_path_between_artifact_and_target_root_is_stable() {
        let path =
            PathBuf::from("/repo/data/cache/raw/sncf-fr-rfn-lines/sncf-fr-rfn-lines.geojson");
        let target_root = PathBuf::from("/repo/data/build/stage1/sncf-fr");

        assert_eq!(
            relative_path_between(&path, &target_root),
            Some(PathBuf::from(
                "../../../cache/raw/sncf-fr-rfn-lines/sncf-fr-rfn-lines.geojson"
            ))
        );
    }
}

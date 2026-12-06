use super::*;

pub(super) fn quality_detail_artifact(
    path: &str,
    record_count: usize,
) -> PipelineQualityDetailArtifactSummary {
    PipelineQualityDetailArtifactSummary {
        path: path.to_string(),
        record_count,
    }
}

/// Inputs to [`build_quality_report`], grouped to keep the signature readable.
pub(super) struct QualityReportInputs<'a> {
    pub(super) cities: &'a [aetrain_domain::City],
    pub(super) stations: &'a [aetrain_domain::Station],
    pub(super) edges: &'a [aetrain_domain::TravelEdge],
    pub(super) edge_geometries: &'a EdgeGeometryArtifact,
    pub(super) services: &'a ServicePatternArtifact,
    pub(super) station_mappings: Option<&'a StationMappingReport>,
    pub(super) plain_name_fallback_gap_registry_candidates:
        &'a [PipelinePlainNameFallbackGapRegistryRecord],
    pub(super) quarantined_fallback_gap_cities: &'a [PipelineQuarantinedFallbackGapCityRecord],
    pub(super) quarantined_authoritative_zero_edge_cities:
        &'a [PipelineQuarantinedAuthoritativeZeroEdgeCityRecord],
    pub(super) quarantined_promoted_attachment_gap_cities:
        &'a [PipelineQuarantinedPromotedAttachmentGapCityRecord],
    pub(super) counters: &'a BTreeMap<String, u64>,
    pub(super) duplicate_count: usize,
    pub(super) authority_registry: Option<&'a GeometryAuthorityRegistry>,
    pub(super) registry_source_coverage: Option<RegistrySourceCoverageReport>,
    pub(super) complete_registry_country_codes: &'a [String],
    pub(super) source_artifacts: &'a [PipelineSourceArtifact],
    pub(super) target_root: &'a Path,
    pub(super) cross_border_gate_mode: crate::CrossBorderGateMode,
    pub(super) expected_cross_border_corridors: &'a [String],
}

pub(super) fn build_quality_report(inputs: QualityReportInputs<'_>) -> PipelineQualityReport {
    let QualityReportInputs {
        cities,
        stations,
        edges,
        edge_geometries,
        services,
        station_mappings,
        plain_name_fallback_gap_registry_candidates,
        quarantined_fallback_gap_cities,
        quarantined_authoritative_zero_edge_cities,
        quarantined_promoted_attachment_gap_cities,
        counters,
        duplicate_count,
        authority_registry,
        registry_source_coverage,
        complete_registry_country_codes,
        source_artifacts,
        target_root,
        cross_border_gate_mode,
        expected_cross_border_corridors,
    } = inputs;
    let cross_border_connectivity =
        build_cross_border_report(cities, edges, expected_cross_border_corridors);
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let registry_match_report = build_registry_match_report(cities, stations, counters);
    let country_quality = build_country_quality_records(cities);

    let station_like_cities = cities
        .iter()
        .filter(|city| is_station_qualified_city_name(&city.display_name))
        .map(city_quality_record)
        .collect::<Vec<_>>();
    let zz_cities = cities
        .iter()
        .filter(|city| city.country_code == "ZZ")
        .map(city_quality_record)
        .collect::<Vec<_>>();
    let edge_degree_by_city = edges.iter().fold(
        BTreeMap::<aetrain_domain::CityId, u64>::new(),
        |mut acc, edge| {
            *acc.entry(edge.from_city_id.clone()).or_default() += 1;
            *acc.entry(edge.to_city_id.clone()).or_default() += 1;
            acc
        },
    );
    let replacement_bus_only_city_ids = replacement_bus_only_city_ids(services);
    let (replacement_bus_only_cities, authoritative_zero_edge_cities): (Vec<_>, Vec<_>) = cities
        .iter()
        .filter(|city| is_authoritative_city(city))
        .filter(|city| edge_degree_by_city.get(&city.city_id).copied().unwrap_or(0) == 0)
        .partition(|city| replacement_bus_only_city_ids.contains(&city.city_id));
    let replacement_bus_only_cities = replacement_bus_only_cities
        .into_iter()
        .map(city_quality_record)
        .collect::<Vec<_>>();
    let authoritative_zero_edge_cities = authoritative_zero_edge_cities
        .into_iter()
        .map(city_quality_record)
        .collect::<Vec<_>>();
    let close_node_without_edge_candidates = build_close_node_without_edge_records(cities, edges);
    let close_node_without_edge_summary =
        build_close_node_without_edge_summary(&close_node_without_edge_candidates);
    let low_signal_candidates = cities
        .iter()
        .filter_map(abbreviation_candidate_record)
        .collect::<Vec<_>>();
    let (route_like_candidates, abbreviation_candidates): (
        Vec<PipelineAbbreviationCandidateRecord>,
        Vec<PipelineAbbreviationCandidateRecord>,
    ) = low_signal_candidates
        .into_iter()
        .partition(|record| record.reason == "digit_or_route_like_name");
    let route_like_residuals =
        build_route_like_residual_records(&route_like_candidates, station_mappings);
    let non_railway_route_geometries =
        build_non_railway_route_geometry_records(cities, edges, edge_geometries);
    let route_geometry_anomalies =
        build_route_geometry_anomaly_records(cities, edges, edge_geometries);
    let city_rail_endpoint_mismatches =
        build_city_rail_endpoint_mismatch_records(cities, stations, edge_geometries);
    let station_layer_visibility_gaps =
        build_station_layer_visibility_gap_records(cities, stations);
    let service_graph_audit = build_service_graph_audit_records(cities, edges, services);
    let station_complexes = build_station_complex_artifact(stations);
    let station_rail_anchors = build_station_rail_anchor_artifact(stations);
    let station_identity_quality =
        audit_station_quality(cities, stations, &station_complexes, &station_rail_anchors);
    let domestic_geometry_backlog_by_country =
        build_domestic_geometry_backlog_by_country(&route_geometry_anomalies);
    let cross_border_geometry_backlog_by_corridor =
        build_cross_border_geometry_backlog_by_corridor(&route_geometry_anomalies);
    let domestic_authority_onboarding_hotspots =
        build_domestic_authority_onboarding_hotspots(&route_geometry_anomalies, authority_registry);
    let domestic_authority_gap_clusters =
        build_domestic_authority_gap_clusters(&route_geometry_anomalies, authority_registry);
    let rejected_rail_authority_routes = route_geometry_anomalies
        .iter()
        .filter(|record| record.geometry_resolution_status == "rejected_rail_authority")
        .cloned()
        .collect::<Vec<_>>();
    let rejected_shape_plausibility_routes = route_geometry_anomalies
        .iter()
        .filter(|record| record.geometry_resolution_status == "rejected_shape_plausibility")
        .cloned()
        .collect::<Vec<_>>();
    let foreign_cross_border_leakage_routes = route_geometry_anomalies
        .iter()
        .filter(|record| record.geometry_resolution_status == "foreign_cross_border_leakage")
        .cloned()
        .collect::<Vec<_>>();
    let impossible_edge_speed_routes = route_geometry_anomalies
        .iter()
        .filter(|record| record.geometry_resolution_status == "impossible_edge_speed")
        .cloned()
        .collect::<Vec<_>>();
    let degenerate_route_geometries = route_geometry_anomalies
        .iter()
        .filter(|record| record.anomaly_type == DEGENERATE_ROUTE_GEOMETRY_ANOMALY)
        .cloned()
        .collect::<Vec<_>>();
    let authority_networks =
        load_pipeline_authority_networks(authority_registry, source_artifacts, target_root);
    let domestic_authority_gap_details = build_domestic_authority_gap_details(
        &route_geometry_anomalies,
        cities,
        edges,
        authority_registry,
        &authority_networks,
    );
    let rail_authority_defect_details = build_rail_authority_defect_details(
        &rejected_rail_authority_routes,
        cities,
        edge_geometries,
        authority_registry,
        &authority_networks,
    );
    let promoted_rejected_station_attachment_gap_count = rail_authority_defect_details
        .iter()
        .filter(|record| {
            record.from_country_code == record.to_country_code
                && authority_registry.is_some_and(|registry| {
                    registry
                        .country(&record.from_country_code)
                        .is_some_and(|entry| entry.status.is_promoted())
                })
                && record.authority_defect_reason == "authority_station_attachment_gap"
        })
        .count() as u64;
    let promoted_rejected_topology_no_route_gap_count = rail_authority_defect_details
        .iter()
        .filter(|record| {
            record.from_country_code == record.to_country_code
                && authority_registry.is_some_and(|registry| {
                    registry
                        .country(&record.from_country_code)
                        .is_some_and(|entry| entry.status.is_promoted())
                })
                && record.authority_defect_reason == "authority_topology_no_route"
        })
        .count() as u64;
    let promoted_rejected_implausible_detour_count = rail_authority_defect_details
        .iter()
        .filter(|record| {
            record.from_country_code == record.to_country_code
                && authority_registry.is_some_and(|registry| {
                    registry
                        .country(&record.from_country_code)
                        .is_some_and(|entry| entry.status.is_promoted())
                })
                && record.authority_defect_reason == "implausible_authority_detour"
        })
        .count() as u64;
    let shape_plausibility_defect_details =
        build_shape_plausibility_defect_details(&rejected_shape_plausibility_routes);
    let promoted_domestic_authority_gap_details = build_promoted_domestic_authority_gap_details(
        &route_geometry_anomalies,
        cities,
        edges,
        authority_registry,
        &authority_networks,
    );
    let promoted_station_attachment_gap_details = build_promoted_station_attachment_gap_details(
        &promoted_domestic_authority_gap_details,
        cities,
        station_mappings,
        plain_name_fallback_gap_registry_candidates,
        &authority_networks,
    );
    let authority_attachment_coverage_clusters =
        build_authority_attachment_coverage_clusters(&promoted_station_attachment_gap_details);
    let authority_detour_corridors =
        build_authority_detour_corridor_records(&rail_authority_defect_details);
    let rail_authority_topology_defects = build_rail_authority_topology_defect_records(
        &rail_authority_defect_details,
        cities,
        &authority_networks,
    );
    let promoted_station_attachment_gap_count = promoted_domestic_authority_gap_details
        .iter()
        .filter(|record| record.authority_gap_reason == "authority_station_attachment_gap")
        .count() as u64;
    let promoted_topology_no_route_gap_count = promoted_domestic_authority_gap_details
        .iter()
        .filter(|record| record.authority_gap_reason == "authority_topology_no_route")
        .count() as u64;
    let promoted_implausible_authority_detour_count = promoted_domestic_authority_gap_details
        .iter()
        .filter(|record| record.authority_gap_reason == "implausible_authority_detour")
        .count() as u64;
    let domestic_straight_line_fallback_count = route_geometry_anomalies
        .iter()
        .filter(|record| {
            record.anomaly_type == "straight_line_fallback"
                && cities_by_id
                    .get(&record.from_city_id)
                    .zip(cities_by_id.get(&record.to_city_id))
                    .is_some_and(|(from_city, to_city)| {
                        from_city.country_code == to_city.country_code
                    })
        })
        .count() as u64;
    let feed_city_coverage = FeedCityCoverage::from_edges(edges, cities);
    let foreign_domestic_feed_leakage_count = route_geometry_anomalies
        .iter()
        .filter(|record| {
            record.anomaly_type == "straight_line_fallback"
                && cities_by_id
                    .get(&record.from_city_id)
                    .zip(cities_by_id.get(&record.to_city_id))
                    .is_some_and(|(from_city, to_city)| {
                        is_foreign_domestic_feed_leakage_from_provenance(
                            &record.provenance,
                            from_city,
                            to_city,
                            &feed_city_coverage,
                        )
                    })
        })
        .count() as u64;
    let foreign_cross_border_feed_leakage_count = route_geometry_anomalies
        .iter()
        .filter(|record| record.geometry_resolution_status == "foreign_cross_border_leakage")
        .count() as u64;
    let rejected_rail_authority_count = route_geometry_anomalies
        .iter()
        .filter(|record| record.geometry_resolution_status == "rejected_rail_authority")
        .count() as u64;
    let rejected_shape_plausibility_count = route_geometry_anomalies
        .iter()
        .filter(|record| record.geometry_resolution_status == "rejected_shape_plausibility")
        .count() as u64;
    let impossible_edge_speed_count = route_geometry_anomalies
        .iter()
        .filter(|record| record.geometry_resolution_status == "impossible_edge_speed")
        .count() as u64;
    let promoted_missing_domestic_authority_count = route_geometry_anomalies
        .iter()
        .filter(|record| {
            record.geometry_resolution_status == "missing_domestic_authority"
                && authority_registry.is_some_and(|registry| {
                    registry
                        .country(&record.from_country_code)
                        .is_some_and(|entry| entry.status.is_promoted())
                })
        })
        .count() as u64;
    let promoted_cross_border_unresolved_count = route_geometry_anomalies
        .iter()
        .filter(|record| {
            record.geometry_resolution_status == "cross_border_unresolved"
                && authority_registry.is_some_and(|registry| {
                    registry
                        .corridor(&record.from_country_code, &record.to_country_code)
                        .is_some_and(|entry| entry.status.is_promoted())
                })
        })
        .count() as u64;
    let promoted_rejected_rail_authority_count = route_geometry_anomalies
        .iter()
        .filter(|record| {
            record.geometry_resolution_status == "rejected_rail_authority"
                && authority_registry.is_some_and(|registry| {
                    registry
                        .country(&record.from_country_code)
                        .is_some_and(|entry| entry.status.is_promoted())
                })
        })
        .count() as u64;
    let country_geometry_authorities = build_country_geometry_authority_records(
        authority_registry,
        &route_geometry_anomalies,
        &promoted_domestic_authority_gap_details,
        &rail_authority_defect_details,
    );
    let corridor_geometry_authorities =
        build_corridor_geometry_authority_records(authority_registry, &route_geometry_anomalies);
    let customer_facing_country_backlog =
        build_customer_facing_country_backlog(&country_geometry_authorities);
    let customer_facing_corridor_backlog =
        build_customer_facing_corridor_backlog(&corridor_geometry_authorities);
    let customer_facing_release_backlog_summary = build_customer_facing_release_backlog_summary(
        counters,
        &customer_facing_country_backlog,
        &customer_facing_corridor_backlog,
    );
    let source_contract_error_count = registry_source_coverage
        .as_ref()
        .map(|coverage| {
            coverage
                .findings
                .iter()
                .filter(|finding| {
                    finding.severity == aetrain_registry::RegistryAuditSeverity::Error
                })
                .count() as u64
        })
        .unwrap_or(0);
    let official_municipality_country_codes =
        official_municipality_country_codes(registry_source_coverage.as_ref());
    let complete_registry_country_set = complete_registry_country_codes
        .iter()
        .map(|country| country.to_ascii_uppercase())
        .collect::<BTreeSet<_>>();
    let station_like_city_in_official_registry_country_count = station_like_cities
        .iter()
        .filter(|city| official_municipality_country_codes.contains(&city.country_code))
        .count() as u64;
    let feed_created_city_in_complete_registry_country_count = cities
        .iter()
        .filter(|city| complete_registry_country_set.contains(&city.country_code))
        .filter(|city| !is_authoritative_city(city))
        .count() as u64;
    let identity_safety_report = PipelineIdentitySafetyReport {
        alias_cross_country_match_count: counter_value(
            counters,
            "registry_overlay_country_correction_count",
        ),
        station_like_city_in_official_registry_country_count,
        feed_created_city_in_complete_registry_country_count,
        complete_registry_country_codes: complete_registry_country_set.iter().cloned().collect(),
        official_municipality_country_codes: official_municipality_country_codes
            .iter()
            .cloned()
            .collect(),
    };

    let gate_results = vec![
        quality_gate_equals(
            "source_contract_error_count_zero",
            "source_contract_error_count",
            source_contract_error_count,
            0,
        ),
        quality_gate_equals(
            "alias_cross_country_match_count_zero",
            "alias_cross_country_match_count",
            identity_safety_report.alias_cross_country_match_count,
            0,
        ),
        quality_gate_equals(
            "station_like_city_in_official_registry_country_count_zero",
            "station_like_city_in_official_registry_country_count",
            identity_safety_report.station_like_city_in_official_registry_country_count,
            0,
        ),
        quality_gate_equals(
            "feed_created_city_in_complete_registry_country_count_zero",
            "feed_created_city_in_complete_registry_country_count",
            identity_safety_report.feed_created_city_in_complete_registry_country_count,
            0,
        ),
        quality_gate_equals(
            "registry_overlay_ambiguous_count_zero",
            "registry_overlay_ambiguous_count",
            counter_value(counters, "registry_overlay_ambiguous_count"),
            0,
        ),
        quality_gate_equals(
            "authoritative_zero_edge_city_count_zero",
            "authoritative_zero_edge_city_count",
            authoritative_zero_edge_cities.len() as u64,
            0,
        ),
        quality_gate_equals(
            "duplicate_count_zero",
            "duplicate_count",
            duplicate_count as u64,
            0,
        ),
        quality_gate_less_than(
            "residual_station_like_city_count",
            "residual_station_like_city_count",
            counter_value(counters, "residual_station_like_city_count"),
            QUALITY_GATE_MAX_RESIDUAL_STATION_LIKE_CITIES,
        ),
        quality_gate_less_than(
            "residual_zz_city_count",
            "residual_zz_city_count",
            counter_value(counters, "residual_zz_city_count"),
            QUALITY_GATE_MAX_RESIDUAL_ZZ_CITIES,
        ),
        quality_gate_less_than(
            "route_like_city_unresolved_count",
            "route_like_city_unresolved_count",
            counter_value(counters, "route_like_city_unresolved_count"),
            QUALITY_GATE_MAX_UNRESOLVED_ROUTE_LIKE_CITIES,
        ),
        quality_gate_equals(
            "foreign_domestic_feed_leakage_count_zero",
            "foreign_domestic_feed_leakage_count",
            foreign_domestic_feed_leakage_count,
            0,
        ),
        quality_gate_equals(
            "domestic_straight_line_fallback_count_zero",
            "domestic_straight_line_fallback_count",
            domestic_straight_line_fallback_count,
            0,
        ),
        quality_gate_equals(
            "degenerate_route_geometry_count_zero",
            "degenerate_route_geometry_count",
            degenerate_route_geometries.len() as u64,
            0,
        ),
        quality_gate_equals(
            "foreign_cross_border_feed_leakage_count_zero",
            "foreign_cross_border_feed_leakage_count",
            foreign_cross_border_feed_leakage_count,
            0,
        ),
        quality_gate_equals(
            "rejected_rail_authority_count_zero",
            "rejected_rail_authority_count",
            rejected_rail_authority_count,
            0,
        ),
        quality_gate_equals(
            "rejected_shape_plausibility_count_zero",
            "rejected_shape_plausibility_count",
            rejected_shape_plausibility_count,
            0,
        ),
        quality_gate_equals(
            "impossible_edge_speed_count_zero",
            "impossible_edge_speed_count",
            impossible_edge_speed_count,
            0,
        ),
        quality_gate_equals(
            "promoted_domestic_authority_gap_count_zero",
            "promoted_domestic_authority_gap_count",
            promoted_missing_domestic_authority_count,
            0,
        ),
        quality_gate_equals(
            "promoted_station_attachment_gap_count_zero",
            "promoted_station_attachment_gap_count",
            promoted_station_attachment_gap_count,
            0,
        ),
        quality_gate_equals(
            "promoted_topology_no_route_gap_count_zero",
            "promoted_topology_no_route_gap_count",
            promoted_topology_no_route_gap_count,
            0,
        ),
        quality_gate_equals(
            "promoted_implausible_authority_detour_count_zero",
            "promoted_implausible_authority_detour_count",
            promoted_implausible_authority_detour_count,
            0,
        ),
        quality_gate_equals(
            "promoted_cross_border_authority_gap_count_zero",
            "promoted_cross_border_authority_gap_count",
            promoted_cross_border_unresolved_count,
            0,
        ),
        quality_gate_equals(
            "promoted_rejected_rail_authority_count_zero",
            "promoted_rejected_rail_authority_count",
            promoted_rejected_rail_authority_count,
            0,
        ),
        quality_gate_equals(
            "promoted_rejected_station_attachment_gap_count_zero",
            "promoted_rejected_station_attachment_gap_count",
            promoted_rejected_station_attachment_gap_count,
            0,
        ),
        quality_gate_equals(
            "promoted_rejected_topology_no_route_gap_count_zero",
            "promoted_rejected_topology_no_route_gap_count",
            promoted_rejected_topology_no_route_gap_count,
            0,
        ),
        quality_gate_equals(
            "promoted_rejected_implausible_authority_detour_count_zero",
            "promoted_rejected_implausible_authority_detour_count",
            promoted_rejected_implausible_detour_count,
            0,
        ),
    ];
    let mut gate_results = gate_results;
    gate_results.extend(cross_border_gate_result(
        &cross_border_connectivity,
        cross_border_gate_mode,
    ));
    let station_identity_error_count = station_identity_quality
        .records
        .iter()
        .filter(|record| {
            record
                .flags
                .iter()
                .any(|flag| flag.severity == aetrain_registry::StationQualitySeverity::Error)
        })
        .count() as u64;
    gate_results.push(quality_gate_equals(
        "station_identity_error_count_zero",
        "station_identity_error_count",
        station_identity_error_count,
        0,
    ));
    gate_results.push(quality_gate_equals(
        "service_graph_audit_issue_count_zero",
        "service_graph_audit_issue_count",
        distinct_service_graph_issue_count(&service_graph_audit),
        0,
    ));
    if counters.contains_key("customer_facing_scope_edge_count") {
        gate_results.push(quality_gate_greater_than(
            "customer_facing_scope_edge_count_nonzero",
            "customer_facing_scope_edge_count",
            counter_value(counters, "customer_facing_scope_edge_count"),
            0,
        ));
    }
    for country in &country_geometry_authorities {
        if !country.promoted {
            continue;
        }
        if let Some(target) = country.max_promoted_station_attachment_gap_count {
            gate_results.push(quality_gate_less_than_or_equal(
                &format!(
                    "country_{}_promoted_station_attachment_gap_count_within_policy",
                    country.country_code.to_lowercase()
                ),
                &format!(
                    "country_{}_promoted_station_attachment_gap_count",
                    country.country_code.to_lowercase()
                ),
                country.promoted_station_attachment_gap_count,
                target,
            ));
        }
        if let Some(target) = country.max_promoted_topology_no_route_gap_count {
            gate_results.push(quality_gate_less_than_or_equal(
                &format!(
                    "country_{}_promoted_topology_no_route_gap_count_within_policy",
                    country.country_code.to_lowercase()
                ),
                &format!(
                    "country_{}_promoted_topology_no_route_gap_count",
                    country.country_code.to_lowercase()
                ),
                country.promoted_topology_no_route_gap_count,
                target,
            ));
        }
        if let Some(target) = country.max_promoted_rejected_implausible_authority_detour_count {
            gate_results.push(quality_gate_less_than_or_equal(
                &format!(
                    "country_{}_promoted_rejected_implausible_authority_detour_count_within_policy",
                    country.country_code.to_lowercase()
                ),
                &format!(
                    "country_{}_promoted_rejected_implausible_authority_detour_count",
                    country.country_code.to_lowercase()
                ),
                country.promoted_rejected_implausible_authority_detour_count,
                target,
            ));
        }
    }

    PipelineQualityReport {
        gate_results,
        registry_match_report,
        registry_source_coverage,
        identity_safety_report,
        ingest_drop_report: PipelineIngestDropReport {
            station_reference_invalid_coordinate_count: counter_value(
                counters,
                "station_reference_invalid_coordinate_count",
            ),
            gtfs_invalid_coordinate_row_count: counter_value(
                counters,
                "gtfs_invalid_coordinate_row_count",
            ),
            gtfs_placeholder_station_name_count: counter_value(
                counters,
                "gtfs_placeholder_station_name_count",
            ),
            gtfs_duplicate_station_key_count: counter_value(
                counters,
                "gtfs_duplicate_station_key_count",
            ),
        },
        city_data_report: build_city_data_report(counters),
        cross_border_connectivity,
        country_quality,
        station_like_cities,
        zz_cities,
        authoritative_zero_edge_cities,
        replacement_bus_only_cities,
        close_node_without_edge_summary,
        close_node_without_edge_candidates,
        abbreviation_candidates,
        route_like_candidates,
        route_like_residuals,
        non_railway_route_geometries,
        route_geometry_anomalies,
        city_rail_endpoint_mismatches,
        station_layer_visibility_gaps,
        service_graph_audit,
        station_identity_quality: station_identity_quality.records,
        domestic_geometry_backlog_by_country,
        cross_border_geometry_backlog_by_corridor,
        domestic_authority_onboarding_hotspots,
        domestic_authority_gap_clusters,
        domestic_authority_gap_details,
        rejected_rail_authority_routes,
        rejected_shape_plausibility_routes,
        foreign_cross_border_leakage_routes,
        impossible_edge_speed_routes,
        degenerate_route_geometries,
        country_geometry_authorities,
        corridor_geometry_authorities,
        rail_authority_defect_details,
        rail_authority_topology_defects,
        shape_plausibility_defect_details,
        promoted_domestic_authority_gap_details,
        promoted_station_attachment_gap_details,
        authority_attachment_coverage_clusters,
        authority_detour_corridors,
        customer_facing_country_backlog,
        customer_facing_corridor_backlog,
        customer_facing_release_backlog_summary,
        plain_name_fallback_gap_registry_candidates: plain_name_fallback_gap_registry_candidates
            .to_vec(),
        quarantined_fallback_gap_cities: quarantined_fallback_gap_cities.to_vec(),
        quarantined_authoritative_zero_edge_cities: quarantined_authoritative_zero_edge_cities
            .to_vec(),
        quarantined_promoted_attachment_gap_cities: quarantined_promoted_attachment_gap_cities
            .to_vec(),
    }
}

pub(super) fn insert_route_geometry_coverage_counters(
    counters: &mut BTreeMap<String, u64>,
    edge_geometries: &EdgeGeometryArtifact,
) {
    let railway_layer_count = edge_geometries
        .geometries
        .iter()
        .filter(|geometry| is_railway_layer_geometry_source(&geometry.source))
        .count() as u64;
    let gtfs_shape_count = edge_geometries
        .geometries
        .iter()
        .filter(|geometry| geometry.source == EdgeGeometrySource::GtfsShapeSegment)
        .count() as u64;
    let straight_line_count = edge_geometries
        .geometries
        .iter()
        .filter(|geometry| geometry.source == EdgeGeometrySource::StraightLineFallback)
        .count() as u64;
    let non_railway_layer_count = edge_geometries.geometries.len() as u64 - railway_layer_count;

    counters.insert(
        "route_geometry_count".to_string(),
        edge_geometries.geometries.len() as u64,
    );
    counters.insert(
        "railway_layer_route_geometry_count".to_string(),
        railway_layer_count,
    );
    counters.insert(
        "non_railway_layer_route_geometry_count".to_string(),
        non_railway_layer_count,
    );
    counters.insert(
        "gtfs_shape_route_geometry_count".to_string(),
        gtfs_shape_count,
    );
    counters.insert(
        "straight_line_route_geometry_count".to_string(),
        straight_line_count,
    );
}

pub(super) fn build_city_data_report(counters: &BTreeMap<String, u64>) -> PipelineCityDataReport {
    let count = |key: &str| counter_value(counters, key);
    PipelineCityDataReport {
        country_geometry_checked_city_count: count("country_geometry_checked_city_count"),
        country_geometry_corrected_count: count("country_geometry_corrected_count"),
        country_geometry_filled_unknown_count: count("country_geometry_filled_unknown_count"),
        country_geometry_border_kept_feed_count: count("country_geometry_border_kept_feed_count"),
        country_geometry_unresolved_count: count("country_geometry_unresolved_count"),
        country_geometry_id_collision_count: count("country_geometry_id_collision_count"),
        station_country_geometry_mismatch_count: count("station_country_geometry_mismatch_count"),
        wikidata_matched_existing_qid_count: count("wikidata_matched_existing_qid_count"),
        wikidata_matched_by_name_count: count("wikidata_matched_by_name_count"),
        wikidata_ambiguous_count: count("wikidata_ambiguous_count"),
        wikidata_qid_conflict_count: count("wikidata_qid_conflict_count"),
        wikidata_unmatched_count: count("wikidata_unmatched_count"),
        wikidata_population_filled_count: count("wikidata_population_filled_count"),
        wikidata_aliases_added_count: count("wikidata_aliases_added_count"),
        city_total_count: count("city_total_count"),
        city_population_known_count: count("city_population_known_count"),
        city_wikidata_qid_count: count("city_wikidata_qid_count"),
        city_id_redirect_count: count("city_id_redirect_count"),
    }
}

pub(super) fn counter_value(counters: &BTreeMap<String, u64>, key: &str) -> u64 {
    counters.get(key).copied().unwrap_or(0)
}

pub(super) fn enforce_customer_facing_geometry_quality(
    target: &TargetDefinition,
    counters: &BTreeMap<String, u64>,
    gate_results: &[PipelineQualityGateResult],
) -> Result<()> {
    if !target.customer_facing_scope_only {
        return Ok(());
    }
    if counter_value(counters, "customer_facing_scope_edge_count") == 0 {
        return Ok(());
    }

    let failed_hard_gates = gate_results
        .iter()
        .filter(|gate| gate.status == "fail")
        .filter(|gate| CUSTOMER_FACING_HARD_GATE_METRICS.contains(&gate.metric.as_str()))
        .map(|gate| format!("{}={} violates {}", gate.metric, gate.actual, gate.target))
        .collect::<Vec<_>>();
    if failed_hard_gates.is_empty() {
        return Ok(());
    }

    bail!(
        "customer-facing target {} is not releasable: {}",
        target.id,
        failed_hard_gates.join(", ")
    );
}

pub(super) fn quality_gate_equals(
    gate_id: &str,
    metric: &str,
    actual: u64,
    expected: u64,
) -> PipelineQualityGateResult {
    PipelineQualityGateResult {
        gate_id: gate_id.to_string(),
        metric: metric.to_string(),
        actual,
        target: format!("== {}", expected),
        status: if actual == expected {
            "pass".to_string()
        } else {
            "fail".to_string()
        },
    }
}

pub(super) fn quality_gate_less_than(
    gate_id: &str,
    metric: &str,
    actual: u64,
    threshold: u64,
) -> PipelineQualityGateResult {
    PipelineQualityGateResult {
        gate_id: gate_id.to_string(),
        metric: metric.to_string(),
        actual,
        target: format!("< {}", threshold),
        status: if actual < threshold {
            "pass".to_string()
        } else {
            "fail".to_string()
        },
    }
}

pub(super) fn quality_gate_less_than_or_equal(
    gate_id: &str,
    metric: &str,
    actual: u64,
    threshold: u64,
) -> PipelineQualityGateResult {
    PipelineQualityGateResult {
        gate_id: gate_id.to_string(),
        metric: metric.to_string(),
        actual,
        target: format!("<= {}", threshold),
        status: if actual <= threshold {
            "pass".to_string()
        } else {
            "fail".to_string()
        },
    }
}

pub(super) fn quality_gate_greater_than(
    gate_id: &str,
    metric: &str,
    actual: u64,
    threshold: u64,
) -> PipelineQualityGateResult {
    PipelineQualityGateResult {
        gate_id: gate_id.to_string(),
        metric: metric.to_string(),
        actual,
        target: format!("> {}", threshold),
        status: if actual > threshold {
            "pass".to_string()
        } else {
            "fail".to_string()
        },
    }
}

/// Cities that service patterns reach only by replacement bus: they appear in
/// at least one `ReplacementBus` pattern and in no rail pattern. Such a city has
/// no rail edge because its line is currently closed (works, construction), not
/// because of an identity or graph defect, so the zero-edge gate reports it
/// separately (`replacement-bus-only-cities.json`). It counts again as soon as a
/// rail pattern serves it.
pub(super) fn replacement_bus_only_city_ids(
    services: &ServicePatternArtifact,
) -> BTreeSet<aetrain_domain::CityId> {
    let mut rail = BTreeSet::new();
    let mut bus = BTreeSet::new();
    for pattern in &services.patterns {
        let target = if pattern.mode == ServicePatternMode::ReplacementBus {
            &mut bus
        } else {
            &mut rail
        };
        target.extend(pattern.stops.iter().filter_map(|stop| stop.city_id.clone()));
    }
    bus.retain(|city_id| !rail.contains(city_id));
    bus
}

pub(super) fn city_quality_record(city: &aetrain_domain::City) -> PipelineCityQualityRecord {
    PipelineCityQualityRecord {
        city_id: city.city_id.clone(),
        display_name: city.display_name.clone(),
        country_code: city.country_code.clone(),
        station_count: city.station_ids.len(),
        wikidata_qid: city.wikidata_qid.clone(),
        population: city.population,
    }
}

/// Counts of registry-backed identity coverage plus the overlay match counters.
fn build_registry_match_report(
    cities: &[aetrain_domain::City],
    stations: &[aetrain_domain::Station],
    counters: &BTreeMap<String, u64>,
) -> PipelineRegistryMatchReport {
    PipelineRegistryMatchReport {
        authoritative_city_count: cities
            .iter()
            .filter(|city| city.wikidata_qid.is_some() && city_id_has_registry_qid(city))
            .count(),
        cities_with_wikidata_qid: cities
            .iter()
            .filter(|city| city.wikidata_qid.is_some())
            .count(),
        cities_with_population: cities
            .iter()
            .filter(|city| city.population.is_some())
            .count(),
        stations_with_wikidata_qid: stations
            .iter()
            .filter(|station| station.wikidata_qid.is_some())
            .count(),
        matched_count: counter_value(counters, "registry_overlay_match_count"),
        unmatched_count: counter_value(counters, "registry_overlay_unmatched_count"),
        ambiguous_count: counter_value(counters, "registry_overlay_ambiguous_count"),
        country_correction_count: counter_value(
            counters,
            "registry_overlay_country_correction_count",
        ),
        station_rescue_count: counter_value(counters, "registry_overlay_station_rescue_count"),
        station_qid_match_count: counter_value(
            counters,
            "registry_overlay_station_qid_match_count",
        ),
        station_qid_applied_count: counter_value(
            counters,
            "registry_overlay_station_qid_applied_count",
        ),
        station_qid_unmatched_count: counter_value(
            counters,
            "registry_overlay_station_qid_unmatched_count",
        ),
        station_qid_conflict_count: counter_value(
            counters,
            "registry_overlay_station_qid_conflict_count",
        ),
    }
}

/// Per-country city counts used by the quality report.
fn build_country_quality_records(
    cities: &[aetrain_domain::City],
) -> Vec<PipelineCountryQualityRecord> {
    let mut grouped = BTreeMap::<String, PipelineCountryQualityRecord>::new();
    for city in cities {
        let record = grouped.entry(city.country_code.clone()).or_insert_with(|| {
            PipelineCountryQualityRecord {
                country_code: city.country_code.clone(),
                city_count: 0,
                station_like_city_count: 0,
                zz_city_count: 0,
                wikidata_city_count: 0,
                population_city_count: 0,
            }
        });
        record.city_count += 1;
        if is_station_qualified_city_name(&city.display_name) {
            record.station_like_city_count += 1;
        }
        if city.country_code == "ZZ" {
            record.zz_city_count += 1;
        }
        if city.wikidata_qid.is_some() {
            record.wikidata_city_count += 1;
        }
        if city.population.is_some() {
            record.population_city_count += 1;
        }
    }
    grouped.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_dataset::{
        EdgeGeometryArtifact, EdgeGeometryRecord, EdgeGeometrySource, PolylinePointE5,
    };
    use aetrain_domain::{City, CityId, StationId, TravelEdge};

    #[test]
    fn replacement_bus_only_cities_exclude_any_city_a_rail_pattern_serves() {
        use super::super::test_support::test_service_pattern;
        // Pattern 1 is a bus over city-0001-a and city-0001-b; pattern 2 is rail
        // and also stops at city-0001-b, so only city-0001-a is bus-only.
        let bus = test_service_pattern(1, ServicePatternMode::ReplacementBus);
        let mut rail = test_service_pattern(2, ServicePatternMode::Rail);
        rail.stops[1].city_id = bus.stops[1].city_id.clone();
        let services = ServicePatternArtifact {
            patterns: vec![bus, rail],
            ..ServicePatternArtifact::default()
        };
        let ids = replacement_bus_only_city_ids(&services);
        assert_eq!(
            ids.into_iter().map(|id| id.to_string()).collect::<Vec<_>>(),
            vec!["city-0001-a-fr".to_string()]
        );
    }

    #[test]
    fn customer_facing_geometry_hard_gate_blocks_failed_geometry_metrics() {
        let target = TargetDefinition {
            id: "customer-facing".to_string(),
            adapter: "aggregate_bundle".to_string(),
            source_ids: Vec::new(),
            input_target_ids: Vec::new(),
            active: true,
            canonical_export: true,
            web_debug_export: true,
            customer_facing_scope_only: true,
            registry_overlay_path: None,
            registry_source_manifest_path: None,
            complete_registry_country_codes: Vec::new(),
            geometry_authority_registry_path: None,
            fallback_rail_geometry_source_ids: Vec::new(),
            out_of_service_rail_geometry_source_ids: Vec::new(),
            cross_border_corridor_gate: Default::default(),
            expected_cross_border_corridors: Vec::new(),
            notes: None,
        };
        let counters = BTreeMap::from([("customer_facing_scope_edge_count".to_string(), 10)]);
        let gate_results = vec![quality_gate_equals(
            "domestic_straight_line_fallback_count_zero",
            "domestic_straight_line_fallback_count",
            1,
            0,
        )];

        let error = enforce_customer_facing_geometry_quality(&target, &counters, &gate_results)
            .expect_err("failed geometry gate should block release");

        assert!(
            error
                .to_string()
                .contains("domestic_straight_line_fallback_count=1")
        );
    }

    #[test]
    fn customer_facing_geometry_hard_gate_allows_empty_diagnostic_scope() {
        let target = TargetDefinition {
            id: "customer-facing-empty".to_string(),
            adapter: "aggregate_bundle".to_string(),
            source_ids: Vec::new(),
            input_target_ids: Vec::new(),
            active: true,
            canonical_export: true,
            web_debug_export: true,
            customer_facing_scope_only: true,
            registry_overlay_path: None,
            registry_source_manifest_path: None,
            complete_registry_country_codes: Vec::new(),
            geometry_authority_registry_path: None,
            fallback_rail_geometry_source_ids: Vec::new(),
            out_of_service_rail_geometry_source_ids: Vec::new(),
            cross_border_corridor_gate: Default::default(),
            expected_cross_border_corridors: Vec::new(),
            notes: None,
        };
        let counters = BTreeMap::from([("customer_facing_scope_edge_count".to_string(), 0)]);
        let gate_results = vec![quality_gate_equals(
            "domestic_straight_line_fallback_count_zero",
            "domestic_straight_line_fallback_count",
            1,
            0,
        )];

        enforce_customer_facing_geometry_quality(&target, &counters, &gate_results)
            .expect("empty scope should remain diagnosable");
    }

    #[test]
    fn quality_report_flags_station_like_and_zz_gate_failures() {
        let cities = vec![
            City {
                city_id: CityId::new("alpha-zz-1").expect("valid city id"),
                slug: "alpha".to_string(),
                display_name: "Alpha".to_string(),
                country_code: "ZZ".to_string(),
                location: crate::test_util::point(0.0, 0.0),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: Vec::new(),
                aliases: Vec::new(),
            },
            City {
                city_id: CityId::new("beta-fr-2").expect("valid city id"),
                slug: "beta".to_string(),
                display_name: "Beta Gare".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(1.0, 1.0),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![StationId::new("station-beta").expect("valid station id")],
                aliases: Vec::new(),
            },
        ];
        let counters = BTreeMap::from([
            ("registry_overlay_ambiguous_count".to_string(), 0),
            ("residual_station_like_city_count".to_string(), 121),
            ("residual_zz_city_count".to_string(), 360),
        ]);

        let report = build_quality_report(QualityReportInputs {
            cities: &cities,
            stations: &[],
            edges: &[],
            edge_geometries: &EdgeGeometryArtifact { geometries: vec![] },
            services: &ServicePatternArtifact::default(),
            station_mappings: None,
            plain_name_fallback_gap_registry_candidates: &[],
            quarantined_fallback_gap_cities: &[],
            quarantined_authoritative_zero_edge_cities: &[],
            quarantined_promoted_attachment_gap_cities: &[],
            counters: &counters,
            duplicate_count: 0,
            authority_registry: None,
            registry_source_coverage: None,
            complete_registry_country_codes: &[],
            source_artifacts: &[],
            target_root: Path::new("."),
            cross_border_gate_mode: crate::CrossBorderGateMode::Off,
            expected_cross_border_corridors: &[],
        });

        assert_eq!(report.registry_match_report.authoritative_city_count, 0);
        assert_eq!(report.station_like_cities.len(), 1);
        assert_eq!(report.zz_cities.len(), 1);
        assert_eq!(report.route_like_candidates.len(), 0);
        assert!(report.gate_results.len() >= 14);
        assert_eq!(
            report
                .gate_results
                .iter()
                .find(|gate| gate.metric == "registry_overlay_ambiguous_count")
                .expect("ambiguous gate")
                .status,
            "pass"
        );
        assert_eq!(
            report
                .gate_results
                .iter()
                .find(|gate| gate.metric == "residual_station_like_city_count")
                .expect("station gate")
                .status,
            "fail"
        );
        assert_eq!(
            report
                .gate_results
                .iter()
                .find(|gate| gate.metric == "residual_zz_city_count")
                .expect("zz gate")
                .status,
            "fail"
        );
        assert_eq!(
            report
                .gate_results
                .iter()
                .find(|gate| gate.metric == "route_like_city_unresolved_count")
                .expect("route-like gate")
                .status,
            "pass"
        );
        assert_eq!(
            report
                .gate_results
                .iter()
                .find(|gate| gate.metric == "foreign_domestic_feed_leakage_count")
                .expect("leakage gate")
                .status,
            "pass"
        );
        assert_eq!(
            report
                .gate_results
                .iter()
                .find(|gate| gate.metric == "domestic_straight_line_fallback_count")
                .expect("straight-line gate")
                .status,
            "pass"
        );
        assert_eq!(
            report
                .gate_results
                .iter()
                .find(|gate| gate.metric == "foreign_cross_border_feed_leakage_count")
                .expect("foreign cross-border leakage gate")
                .status,
            "pass"
        );
        assert_eq!(
            report
                .gate_results
                .iter()
                .find(|gate| gate.metric == "rejected_rail_authority_count")
                .expect("rejected rail authority gate")
                .status,
            "pass"
        );
        assert_eq!(
            report
                .gate_results
                .iter()
                .find(|gate| gate.metric == "rejected_shape_plausibility_count")
                .expect("rejected shape plausibility gate")
                .status,
            "pass"
        );
        assert_eq!(
            report
                .gate_results
                .iter()
                .find(|gate| gate.metric == "impossible_edge_speed_count")
                .expect("impossible edge speed gate")
                .status,
            "pass"
        );
    }

    #[test]
    fn quality_report_lists_route_geometries_not_using_railway_layer() {
        let paris = City {
            city_id: CityId::new("paris-fr").expect("valid city id"),
            slug: "paris".to_string(),
            display_name: "Paris".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(48.8566, 2.3522),
            wikidata_qid: Some("Q90".to_string()),
            population: Some(2_100_000),
            interest_score: Some(10),
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let lyon = City {
            city_id: CityId::new("lyon-fr").expect("valid city id"),
            slug: "lyon".to_string(),
            display_name: "Lyon".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(45.764, 4.8357),
            wikidata_qid: Some("Q456".to_string()),
            population: Some(500_000),
            interest_score: Some(7),
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let edges = vec![TravelEdge {
            from_city_id: paris.city_id.clone(),
            to_city_id: lyon.city_id.clone(),
            duration_min: 120,
            service_kind: ServiceKind::Rail,
            service_class: ServiceClass::Intercity,
            change_count_estimate: Some(0),
            itinerary: Default::default(),
            source_confidence: 90,
            provenance: vec!["sncf-fr-gtfs:FR:Line::test-route".to_string()],
        }];
        let edge_geometries = EdgeGeometryArtifact {
            geometries: vec![
                EdgeGeometryRecord {
                    from_city_id: paris.city_id.clone(),
                    to_city_id: lyon.city_id.clone(),
                    points: vec![
                        PolylinePointE5 {
                            lat_e5: 4_885_660,
                            lon_e5: 235_220,
                        },
                        PolylinePointE5 {
                            lat_e5: 4_576_400,
                            lon_e5: 483_570,
                        },
                    ],
                    source: EdgeGeometrySource::StraightLineFallback,
                    provenance: vec!["sncf-fr-gtfs:FR:Line::test-route".to_string()],
                },
                EdgeGeometryRecord {
                    from_city_id: lyon.city_id.clone(),
                    to_city_id: paris.city_id.clone(),
                    points: crate::test_util::densified(
                        &[
                            crate::test_util::point(45.764, 4.8357),
                            crate::test_util::point(47.0, 3.6),
                            crate::test_util::point(48.8566, 2.3522),
                        ],
                        500.0,
                    )
                    .into_iter()
                    .map(scale_geo_point_e5_for_pipeline)
                    .collect(),
                    source: EdgeGeometrySource::InfrastructureGraphFallback,
                    provenance: vec!["geometry:test-rail".to_string()],
                },
            ],
        };
        let mut counters = BTreeMap::new();
        insert_route_geometry_coverage_counters(&mut counters, &edge_geometries);

        let report = build_quality_report(QualityReportInputs {
            cities: &[paris, lyon],
            stations: &[],
            edges: &edges,
            edge_geometries: &edge_geometries,
            services: &ServicePatternArtifact::default(),
            station_mappings: None,
            plain_name_fallback_gap_registry_candidates: &[],
            quarantined_fallback_gap_cities: &[],
            quarantined_authoritative_zero_edge_cities: &[],
            quarantined_promoted_attachment_gap_cities: &[],
            counters: &counters,
            duplicate_count: 0,
            authority_registry: None,
            registry_source_coverage: None,
            complete_registry_country_codes: &[],
            source_artifacts: &[],
            target_root: Path::new("."),
            cross_border_gate_mode: crate::CrossBorderGateMode::Off,
            expected_cross_border_corridors: &[],
        });

        assert_eq!(report.non_railway_route_geometries.len(), 1);
        assert_eq!(
            report.non_railway_route_geometries[0].geometry_source,
            EdgeGeometrySource::StraightLineFallback
        );
        assert_eq!(
            report.non_railway_route_geometries[0].geometry_resolution_status,
            "missing_domestic_authority"
        );
        assert_eq!(
            report.non_railway_route_geometries[0].duration_min,
            Some(120)
        );
        assert_eq!(
            counters.get("non_railway_layer_route_geometry_count"),
            Some(&1)
        );
        assert_eq!(counters.get("railway_layer_route_geometry_count"), Some(&1));
        assert_eq!(report.route_geometry_anomalies.len(), 1);
        assert_eq!(
            report.route_geometry_anomalies[0].anomaly_type,
            "straight_line_fallback"
        );
        assert_eq!(report.domestic_geometry_backlog_by_country.len(), 1);
        assert_eq!(
            report.domestic_geometry_backlog_by_country[0].country_code,
            "FR"
        );
    }

    #[test]
    fn quality_report_flags_implausible_route_geometry_anomalies() {
        let orleans = City {
            city_id: CityId::new("orleans-fr").expect("valid city id"),
            slug: "orleans".to_string(),
            display_name: "Orleans".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(47.907891, 1.904242),
            wikidata_qid: None,
            population: None,
            interest_score: Some(7),
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let saint_cyr = City {
            city_id: CityId::new("saint-cyr-en-val-fr").expect("valid city id"),
            slug: "saint-cyr-en-val".to_string(),
            display_name: "Saint Cyr En Val".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(47.819215, 1.947581),
            wikidata_qid: None,
            population: None,
            interest_score: Some(5),
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let edges = vec![TravelEdge {
            from_city_id: orleans.city_id.clone(),
            to_city_id: saint_cyr.city_id.clone(),
            duration_min: 8,
            service_kind: ServiceKind::Rail,
            service_class: ServiceClass::Regional,
            change_count_estimate: Some(0),
            itinerary: Default::default(),
            source_confidence: 100,
            provenance: vec!["test:route".to_string()],
        }];
        let edge_geometries = EdgeGeometryArtifact {
            geometries: vec![EdgeGeometryRecord {
                from_city_id: orleans.city_id.clone(),
                to_city_id: saint_cyr.city_id.clone(),
                points: vec![
                    PolylinePointE5 {
                        lat_e5: 4_790_789,
                        lon_e5: 190_424,
                    },
                    PolylinePointE5 {
                        lat_e5: 4_730_000,
                        lon_e5: 10_000,
                    },
                    PolylinePointE5 {
                        lat_e5: 4_781_922,
                        lon_e5: 194_758,
                    },
                ],
                source: EdgeGeometrySource::InfrastructureGraphFallback,
                provenance: vec!["geometry:test-rail".to_string()],
            }],
        };

        let report = build_quality_report(QualityReportInputs {
            cities: &[orleans, saint_cyr],
            stations: &[],
            edges: &edges,
            edge_geometries: &edge_geometries,
            services: &ServicePatternArtifact::default(),
            station_mappings: None,
            plain_name_fallback_gap_registry_candidates: &[],
            quarantined_fallback_gap_cities: &[],
            quarantined_authoritative_zero_edge_cities: &[],
            quarantined_promoted_attachment_gap_cities: &[],
            counters: &BTreeMap::new(),
            duplicate_count: 0,
            authority_registry: None,
            registry_source_coverage: None,
            complete_registry_country_codes: &[],
            source_artifacts: &[],
            target_root: Path::new("."),
            cross_border_gate_mode: crate::CrossBorderGateMode::Off,
            expected_cross_border_corridors: &[],
        });

        assert_eq!(report.route_geometry_anomalies.len(), 1);
        assert_eq!(
            report.route_geometry_anomalies[0].anomaly_type,
            "railway_geometry_detour"
        );
        assert_eq!(
            report.route_geometry_anomalies[0].geometry_resolution_status,
            "railway_geometry_detour"
        );
        assert!(
            report.route_geometry_anomalies[0]
                .detour_ratio_x100
                .expect("detour ratio should be present")
                > 600
        );
        assert_eq!(report.rejected_rail_authority_routes.len(), 0);
    }

    #[test]
    fn quality_report_gates_degenerate_drawn_route_geometries() {
        let city = |id: &str, lat: f64, lon: f64| City {
            city_id: CityId::new(id).expect("valid city id"),
            slug: id.to_string(),
            display_name: id.to_string(),
            country_code: "DE".to_string(),
            location: crate::test_util::point(lat, lon),
            wikidata_qid: None,
            population: None,
            interest_score: Some(5),
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let hamburg = city("hamburg-de", 53.5527, 10.0069);
        let luneburg = city("luneburg-de", 53.2496, 10.4198);
        let edge = |from: &City, to: &City| TravelEdge {
            from_city_id: from.city_id.clone(),
            to_city_id: to.city_id.clone(),
            duration_min: 30,
            service_kind: ServiceKind::Rail,
            service_class: ServiceClass::Regional,
            change_count_estimate: Some(0),
            itinerary: Default::default(),
            source_confidence: 100,
            provenance: vec!["de-delfi-gtfs:test".to_string()],
        };
        let edges = vec![edge(&hamburg, &luneburg), edge(&luneburg, &hamburg)];
        let report_for = |geometries: Vec<EdgeGeometryRecord>| {
            build_quality_report(QualityReportInputs {
                cities: &[hamburg.clone(), luneburg.clone()],
                stations: &[],
                edges: &edges,
                edge_geometries: &EdgeGeometryArtifact { geometries },
                services: &ServicePatternArtifact::default(),
                station_mappings: None,
                plain_name_fallback_gap_registry_candidates: &[],
                quarantined_fallback_gap_cities: &[],
                quarantined_authoritative_zero_edge_cities: &[],
                quarantined_promoted_attachment_gap_cities: &[],
                counters: &BTreeMap::new(),
                duplicate_count: 0,
                authority_registry: None,
                registry_source_coverage: None,
                complete_registry_country_codes: &[],
                source_artifacts: &[],
                target_root: Path::new("."),
                cross_border_gate_mode: crate::CrossBorderGateMode::Off,
                expected_cross_border_corridors: &[],
            })
        };
        let gate_actual = |report: &PipelineQualityReport| {
            let gate = report
                .gate_results
                .iter()
                .find(|gate| gate.gate_id == "degenerate_route_geometry_count_zero")
                .expect("degenerate geometry gate");
            (gate.actual, gate.status.clone())
        };
        let record = |from: &City, to: &City, points: Vec<GeoPoint>, source| EdgeGeometryRecord {
            from_city_id: from.city_id.clone(),
            to_city_id: to.city_id.clone(),
            points: points
                .into_iter()
                .map(scale_geo_point_e5_for_pipeline)
                .collect(),
            source,
            provenance: vec!["de-delfi-gtfs:test".to_string()],
        };

        // A stop-to-stop "shape" (44 km, two points) is a straight line
        // passed off as a shape: the gate fails, whatever the source label.
        // An honest straight line is left to the straight-line gates.
        let report = report_for(vec![
            record(
                &hamburg,
                &luneburg,
                vec![hamburg.location, luneburg.location],
                EdgeGeometrySource::GtfsShapeSegment,
            ),
            record(
                &luneburg,
                &hamburg,
                vec![luneburg.location, hamburg.location],
                EdgeGeometrySource::StraightLineFallback,
            ),
        ]);
        assert_eq!(gate_actual(&report), (1, "fail".to_string()));
        assert_eq!(report.degenerate_route_geometries.len(), 1);
        assert_eq!(
            report.degenerate_route_geometries[0].geometry_resolution_status,
            DEGENERATE_ROUTE_GEOMETRY_ANOMALY
        );
        assert_eq!(
            report.degenerate_route_geometries[0].geometry_source,
            EdgeGeometrySource::GtfsShapeSegment
        );

        // The same hop drawn densely along track passes.
        let track = crate::test_util::densified(
            &[
                hamburg.location,
                crate::test_util::point(53.40, 10.25),
                luneburg.location,
            ],
            300.0,
        );
        let report = report_for(vec![record(
            &hamburg,
            &luneburg,
            track,
            EdgeGeometrySource::InfrastructureGraphFallback,
        )]);
        assert_eq!(gate_actual(&report), (0, "pass".to_string()));
        assert!(report.degenerate_route_geometries.is_empty());
    }

    #[test]
    fn quality_report_splits_abbreviation_and_route_like_candidates() {
        let route_like = City {
            city_id: CityId::new("rn-fr-x").expect("valid city id"),
            slug: "rn".to_string(),
            display_name: "Kilstett 13 Route Nationale".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(0.0, 0.0),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let abbrev = City {
            city_id: CityId::new("gd-de-c0b2ec09").expect("valid city id"),
            slug: "gd".to_string(),
            display_name: "Gd".to_string(),
            country_code: "DE".to_string(),
            location: crate::test_util::point(0.0, 0.0),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let counters = BTreeMap::new();

        let report = build_quality_report(QualityReportInputs {
            cities: &[route_like, abbrev],
            stations: &[],
            edges: &[],
            edge_geometries: &EdgeGeometryArtifact { geometries: vec![] },
            services: &ServicePatternArtifact::default(),
            station_mappings: None,
            plain_name_fallback_gap_registry_candidates: &[],
            quarantined_fallback_gap_cities: &[],
            quarantined_authoritative_zero_edge_cities: &[],
            quarantined_promoted_attachment_gap_cities: &[],
            counters: &counters,
            duplicate_count: 0,
            authority_registry: None,
            registry_source_coverage: None,
            complete_registry_country_codes: &[],
            source_artifacts: &[],
            target_root: Path::new("."),
            cross_border_gate_mode: crate::CrossBorderGateMode::Off,
            expected_cross_border_corridors: &[],
        });

        assert_eq!(report.route_like_candidates.len(), 1);
        assert_eq!(
            report.route_like_candidates[0].reason,
            "digit_or_route_like_name"
        );
        assert_eq!(report.abbreviation_candidates.len(), 1);
        assert_eq!(
            report.abbreviation_candidates[0].reason,
            "single_token_too_short"
        );
    }
}

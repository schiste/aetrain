use super::*;

pub(super) fn build_domestic_geometry_backlog_by_country(
    route_geometry_anomalies: &[PipelineRouteGeometryAnomalyRecord],
) -> Vec<PipelineDomesticGeometryBacklogRecord> {
    let mut grouped = BTreeMap::<String, Vec<&PipelineRouteGeometryAnomalyRecord>>::new();
    for record in route_geometry_anomalies {
        if record.geometry_resolution_status != "missing_domestic_authority" {
            continue;
        }
        grouped
            .entry(record.from_country_code.clone())
            .or_default()
            .push(record);
    }

    grouped
        .into_iter()
        .map(
            |(country_code, records)| PipelineDomesticGeometryBacklogRecord {
                country_code,
                route_count: records.len(),
                example_routes: records
                    .iter()
                    .take(5)
                    .map(|record| {
                        format!("{} -> {}", record.from_display_name, record.to_display_name)
                    })
                    .collect(),
            },
        )
        .collect()
}

pub(super) fn build_cross_border_geometry_backlog_by_corridor(
    route_geometry_anomalies: &[PipelineRouteGeometryAnomalyRecord],
) -> Vec<PipelineCrossBorderGeometryBacklogRecord> {
    let mut grouped = BTreeMap::<(String, String), Vec<&PipelineRouteGeometryAnomalyRecord>>::new();
    for record in route_geometry_anomalies {
        if record.geometry_resolution_status != "cross_border_unresolved" {
            continue;
        }
        let (from_country_code, to_country_code) =
            canonicalize_corridor_country_pair(&record.from_country_code, &record.to_country_code);
        grouped
            .entry((from_country_code, to_country_code))
            .or_default()
            .push(record);
    }

    grouped
        .into_iter()
        .map(|((from_country_code, to_country_code), records)| {
            PipelineCrossBorderGeometryBacklogRecord {
                corridor_id: format!("{from_country_code}-{to_country_code}"),
                from_country_code,
                to_country_code,
                route_count: records.len(),
                example_routes: records
                    .iter()
                    .take(5)
                    .map(|record| {
                        format!("{} -> {}", record.from_display_name, record.to_display_name)
                    })
                    .collect(),
            }
        })
        .collect()
}

pub(super) fn build_domestic_authority_onboarding_hotspots(
    route_geometry_anomalies: &[PipelineRouteGeometryAnomalyRecord],
    authority_registry: Option<&GeometryAuthorityRegistry>,
) -> Vec<PipelineDomesticAuthorityOnboardingHotspotRecord> {
    #[derive(Default)]
    struct HotspotAccumulator {
        route_count: u64,
        counterpart_examples: BTreeSet<String>,
        min_direct_distance_km: u32,
        max_direct_distance_km: u32,
    }

    let mut grouped =
        BTreeMap::<(String, aetrain_domain::CityId, String), HotspotAccumulator>::new();
    for record in route_geometry_anomalies {
        if record.geometry_resolution_status != "missing_domestic_authority"
            || record.from_country_code != record.to_country_code
        {
            continue;
        }
        for (city_id, display_name, counterpart) in [
            (
                &record.from_city_id,
                &record.from_display_name,
                &record.to_display_name,
            ),
            (
                &record.to_city_id,
                &record.to_display_name,
                &record.from_display_name,
            ),
        ] {
            let key = (
                record.from_country_code.clone(),
                city_id.clone(),
                display_name.clone(),
            );
            let entry = grouped.entry(key).or_insert_with(|| HotspotAccumulator {
                route_count: 0,
                counterpart_examples: BTreeSet::new(),
                min_direct_distance_km: record.direct_distance_km,
                max_direct_distance_km: record.direct_distance_km,
            });
            entry.route_count += 1;
            entry.counterpart_examples.insert(counterpart.clone());
            entry.min_direct_distance_km =
                entry.min_direct_distance_km.min(record.direct_distance_km);
            entry.max_direct_distance_km =
                entry.max_direct_distance_km.max(record.direct_distance_km);
        }
    }

    let mut records = grouped
        .into_iter()
        .map(|((country_code, city_id, display_name), entry)| {
            let authority = authority_registry.and_then(|registry| registry.country(&country_code));
            let authority_status = authority
                .map(|entry| geometry_authority_status_label(&entry.status).to_string())
                .unwrap_or_else(|| "untracked".to_string());
            let source_id = authority.and_then(|entry| entry.source_id.clone());
            let suggested_action = if authority.is_some_and(|entry| entry.status.is_promoted()) {
                "repair_existing_authority_coverage"
            } else {
                "onboard_domestic_authority_layer"
            };
            PipelineDomesticAuthorityOnboardingHotspotRecord {
                country_code,
                authority_status,
                source_id,
                city_id,
                display_name,
                route_count: entry.route_count,
                counterpart_examples: entry.counterpart_examples.into_iter().take(5).collect(),
                min_direct_distance_km: entry.min_direct_distance_km,
                max_direct_distance_km: entry.max_direct_distance_km,
                suggested_action: suggested_action.to_string(),
            }
        })
        .collect::<Vec<_>>();
    records.sort_by(|left, right| {
        right
            .route_count
            .cmp(&left.route_count)
            .then_with(|| left.country_code.cmp(&right.country_code))
            .then_with(|| left.display_name.cmp(&right.display_name))
            .then_with(|| left.city_id.cmp(&right.city_id))
    });
    records
}

pub(super) fn build_domestic_authority_gap_clusters(
    route_geometry_anomalies: &[PipelineRouteGeometryAnomalyRecord],
    authority_registry: Option<&GeometryAuthorityRegistry>,
) -> Vec<PipelineDomesticAuthorityGapClusterRecord> {
    #[derive(Default)]
    struct ClusterAccumulator {
        route_count: u64,
        total_direct_distance_km: u64,
        max_direct_distance_km: u32,
        example_routes: BTreeSet<String>,
        city_examples: BTreeSet<String>,
        provenance_examples: BTreeSet<String>,
    }

    let mut grouped = BTreeMap::<
        (
            String,
            Option<String>,
            Option<String>,
            String,
            String,
            String,
            Option<String>,
            Vec<String>,
        ),
        ClusterAccumulator,
    >::new();

    for record in route_geometry_anomalies {
        if !is_domestic_authority_gap_cluster_candidate(record) {
            continue;
        }

        let country_code = record.from_country_code.clone();
        let home_country_code = infer_home_country_codes_label_from_provenance(&record.provenance);
        let feed_source_family = infer_feed_source_family_from_provenance(&record.provenance);
        let scope_classification = classify_domestic_authority_gap_scope_from_provenance(
            &country_code,
            &record.provenance,
        )
        .to_string();
        let authority = authority_registry.and_then(|registry| registry.country(&country_code));
        let authority_status = authority
            .map(|entry| geometry_authority_status_label(&entry.status).to_string())
            .unwrap_or_else(|| "untracked".to_string());
        let source_id = authority.and_then(|entry| entry.source_id.clone());
        let source_ids = authority
            .map(country_authority_source_ids)
            .unwrap_or_default();
        let key = (
            country_code,
            home_country_code,
            feed_source_family,
            scope_classification,
            record.geometry_resolution_status.clone(),
            authority_status,
            source_id,
            source_ids,
        );
        let entry = grouped.entry(key).or_default();
        entry.route_count += 1;
        entry.total_direct_distance_km += u64::from(record.direct_distance_km);
        entry.max_direct_distance_km = entry.max_direct_distance_km.max(record.direct_distance_km);
        entry.example_routes.insert(format!(
            "{} -> {}",
            record.from_display_name, record.to_display_name
        ));
        entry.city_examples.insert(record.from_display_name.clone());
        entry.city_examples.insert(record.to_display_name.clone());
        for provenance in &record.provenance {
            entry.provenance_examples.insert(provenance.clone());
        }
    }

    let mut records = grouped
        .into_iter()
        .map(
            |(
                (
                    country_code,
                    inferred_feed_home_country_code,
                    feed_source_family,
                    scope_classification,
                    geometry_resolution_status,
                    authority_status,
                    source_id,
                    source_ids,
                ),
                entry,
            )| PipelineDomesticAuthorityGapClusterRecord {
                country_code,
                inferred_feed_home_country_code,
                feed_source_family,
                suggested_action: domestic_authority_gap_cluster_suggested_action(
                    &scope_classification,
                    &authority_status,
                )
                .to_string(),
                scope_classification,
                geometry_resolution_status,
                authority_status,
                source_id,
                source_ids,
                geometry_source: EdgeGeometrySource::StraightLineFallback,
                route_count: entry.route_count,
                total_direct_distance_km: entry.total_direct_distance_km,
                max_direct_distance_km: entry.max_direct_distance_km,
                example_routes: entry.example_routes.into_iter().take(8).collect(),
                city_examples: entry.city_examples.into_iter().take(12).collect(),
                provenance_examples: entry.provenance_examples.into_iter().take(12).collect(),
            },
        )
        .collect::<Vec<_>>();
    records.sort_by(|left, right| {
        right
            .route_count
            .cmp(&left.route_count)
            .then_with(|| left.country_code.cmp(&right.country_code))
            .then_with(|| left.scope_classification.cmp(&right.scope_classification))
            .then_with(|| left.feed_source_family.cmp(&right.feed_source_family))
    });
    records
}

pub(super) fn build_domestic_authority_gap_details(
    route_geometry_anomalies: &[PipelineRouteGeometryAnomalyRecord],
    cities: &[City],
    edges: &[aetrain_domain::TravelEdge],
    authority_registry: Option<&GeometryAuthorityRegistry>,
    authority_networks: &BTreeMap<String, RailGeometryNetwork>,
) -> Vec<PipelineDomesticAuthorityGapDetailRecord> {
    let Some(authority_registry) = authority_registry else {
        return Vec::new();
    };
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let edge_by_id = edges
        .iter()
        .map(|edge| ((edge.from_city_id.clone(), edge.to_city_id.clone()), edge))
        .collect::<BTreeMap<_, _>>();

    let mut records = route_geometry_anomalies
        .iter()
        .filter(|record| is_domestic_authority_gap_cluster_candidate(record))
        .filter_map(|record| {
            let from_city = cities_by_id.get(&record.from_city_id)?;
            let to_city = cities_by_id.get(&record.to_city_id)?;
            let authority = authority_registry.country(&record.from_country_code)?;
            let authority_source_ids = country_authority_source_ids(authority);
            let authority_source_id = country_authority_network_id(authority);
            let network = authority_source_id
                .as_ref()
                .and_then(|source_id| authority_networks.get(source_id));
            let duration_min = edge_by_id
                .get(&(record.from_city_id.clone(), record.to_city_id.clone()))
                .map(|edge| edge.duration_min)
                .or(record.duration_min);
            let (
                start_snap_distance_m,
                end_snap_distance_m,
                expanded_start_snap_distance_m,
                expanded_end_snap_distance_m,
                bounded_route_found_in_authority_graph,
                routed_authority_distance_km,
                routed_authority_point_count,
                routed_authority_detour_ratio_x100,
                routed_authority_implied_speed_kmh,
            ) = if let Some(network) = network {
                let direct_meters = geo_distance_meters(from_city.location, to_city.location);
                let max_geometry_distance_meters =
                    max_plausible_route_geometry_meters(direct_meters)
                        .ceil()
                        .clamp(0.0, u32::MAX as f64) as u32;
                let diagnostics = network.route_topology_diagnostics(
                    from_city.location,
                    to_city.location,
                    max_geometry_distance_meters,
                );
                if let Some(distance_meters) = diagnostics.bounded_route_distance_m {
                    let metrics = route_geometry_metrics_from_distances(
                        distance_meters as f64,
                        direct_meters,
                        duration_min,
                    );
                    (
                        diagnostics.nearest_start_snap_distance_m,
                        diagnostics.nearest_end_snap_distance_m,
                        diagnostics.nearest_expanded_start_snap_distance_m,
                        diagnostics.nearest_expanded_end_snap_distance_m,
                        true,
                        Some(meters_to_km_u32(metrics.geometry_meters)),
                        diagnostics.bounded_route_point_count,
                        metrics.detour_ratio_x100,
                        metrics.implied_speed_kmh,
                    )
                } else {
                    (
                        diagnostics.nearest_start_snap_distance_m,
                        diagnostics.nearest_end_snap_distance_m,
                        diagnostics.nearest_expanded_start_snap_distance_m,
                        diagnostics.nearest_expanded_end_snap_distance_m,
                        false,
                        None,
                        None,
                        None,
                        None,
                    )
                }
            } else {
                (None, None, None, None, false, None, None, None, None)
            };
            let authority_gap_reason = classify_domestic_authority_gap_detail_reason(
                &authority_source_ids,
                AuthorityGapSignals {
                    network_loaded: network.is_some(),
                    start_snap_distance_m,
                    end_snap_distance_m,
                    expanded_start_snap_distance_m,
                    expanded_end_snap_distance_m,
                    bounded_route_found_in_authority_graph,
                    routed_authority_implied_speed_kmh,
                },
            );

            Some(PipelineDomesticAuthorityGapDetailRecord {
                authority_source_id,
                authority_source_ids,
                authority_status: geometry_authority_status_label(&authority.status).to_string(),
                country_code: record.from_country_code.clone(),
                from_city_id: record.from_city_id.clone(),
                from_display_name: record.from_display_name.clone(),
                to_city_id: record.to_city_id.clone(),
                to_display_name: record.to_display_name.clone(),
                direct_distance_km: record.direct_distance_km,
                duration_min,
                start_snap_distance_m,
                end_snap_distance_m,
                expanded_start_snap_distance_m,
                expanded_end_snap_distance_m,
                bounded_route_found_in_authority_graph,
                routed_authority_distance_km,
                routed_authority_point_count,
                routed_authority_detour_ratio_x100,
                routed_authority_implied_speed_kmh,
                suggested_action: domestic_authority_gap_detail_suggested_action(
                    authority_gap_reason,
                )
                .to_string(),
                authority_gap_reason: authority_gap_reason.to_string(),
                provenance: record.provenance.clone(),
            })
        })
        .collect::<Vec<_>>();
    records.sort_by(|left, right| {
        left.country_code
            .cmp(&right.country_code)
            .then_with(|| left.authority_gap_reason.cmp(&right.authority_gap_reason))
            .then_with(|| left.from_display_name.cmp(&right.from_display_name))
            .then_with(|| left.to_display_name.cmp(&right.to_display_name))
    });
    records
}

/// Snap/routing observations used to classify a domestic authority gap.
pub(super) struct AuthorityGapSignals {
    pub(super) network_loaded: bool,
    pub(super) start_snap_distance_m: Option<u32>,
    pub(super) end_snap_distance_m: Option<u32>,
    pub(super) expanded_start_snap_distance_m: Option<u32>,
    pub(super) expanded_end_snap_distance_m: Option<u32>,
    pub(super) bounded_route_found_in_authority_graph: bool,
    pub(super) routed_authority_implied_speed_kmh: Option<u32>,
}

pub(super) fn classify_domestic_authority_gap_detail_reason(
    authority_source_ids: &[String],
    signals: AuthorityGapSignals,
) -> &'static str {
    let AuthorityGapSignals {
        network_loaded,
        start_snap_distance_m,
        end_snap_distance_m,
        expanded_start_snap_distance_m,
        expanded_end_snap_distance_m,
        bounded_route_found_in_authority_graph,
        routed_authority_implied_speed_kmh,
    } = signals;
    if authority_source_ids.is_empty() {
        return "authority_source_not_declared";
    }
    if !network_loaded {
        return "authority_source_not_loaded";
    }
    if expanded_start_snap_distance_m.is_none() || expanded_end_snap_distance_m.is_none() {
        return "authority_source_coverage_gap";
    }
    if start_snap_distance_m.is_none() || end_snap_distance_m.is_none() {
        return "authority_station_attachment_gap";
    }
    if !bounded_route_found_in_authority_graph {
        return "authority_topology_no_route";
    }
    if routed_authority_implied_speed_kmh.is_some_and(|speed| speed > 380) {
        return "impossible_authority_speed";
    }
    "route_found_but_not_selected"
}

pub(super) fn domestic_authority_gap_detail_suggested_action(
    authority_gap_reason: &str,
) -> &'static str {
    match authority_gap_reason {
        "authority_source_not_declared" => "declare_country_authority_sources",
        "authority_source_not_loaded" => "fix_authority_artifact_loading",
        "authority_source_coverage_gap" => "expand_authority_source_coverage",
        "authority_station_attachment_gap" => "repair_station_coordinates_or_snap_window",
        "authority_topology_no_route" => "repair_authority_topology_or_component_stitching",
        "impossible_authority_speed" => "reject_or_reweight_implausible_authority_path",
        "route_found_but_not_selected" => "align_builder_with_authority_diagnostic_search",
        _ => "review_authority_gap",
    }
}

pub(super) fn is_domestic_authority_gap_cluster_candidate(
    record: &PipelineRouteGeometryAnomalyRecord,
) -> bool {
    record.from_country_code == record.to_country_code
        && record.anomaly_type == "straight_line_fallback"
        && record.geometry_source == EdgeGeometrySource::StraightLineFallback
        && matches!(
            record.geometry_resolution_status.as_str(),
            "missing_domestic_authority"
                | "foreign_domestic_leakage"
                | "unclassified_straight_line"
        )
}

pub(super) fn classify_domestic_authority_gap_scope_from_provenance(
    country_code: &str,
    provenance: &[String],
) -> &'static str {
    let home_country_codes = infer_home_country_codes_from_provenance(provenance);
    if home_country_codes.is_empty() {
        return "unknown_feed_scope";
    }
    if home_country_codes
        .iter()
        .any(|home_country_code| home_country_code.eq_ignore_ascii_case(country_code))
    {
        return "home_domestic_authority_gap";
    }

    "foreign_feed_domestic_scope_leak"
}

pub(super) fn domestic_authority_gap_cluster_suggested_action(
    scope_classification: &str,
    authority_status: &str,
) -> &'static str {
    match scope_classification {
        "foreign_feed_domestic_scope_leak" => "reject_or_reassign_foreign_feed_scope",
        "unknown_feed_scope" => "inspect_provenance_scope_before_onboarding",
        _ if authority_status == "production_ready" => "repair_existing_authority_coverage",
        _ if authority_status != "untracked" => "complete_domestic_authority_onboarding",
        _ => "onboard_domestic_authority_layer",
    }
}

pub(super) fn infer_feed_source_family_from_provenance(provenance: &[String]) -> Option<String> {
    let families = provenance
        .iter()
        .filter_map(|entry| entry.split_once(':').map(|(family, _)| family.to_string()))
        .collect::<BTreeSet<_>>();
    if families.is_empty() {
        None
    } else {
        Some(families.into_iter().collect::<Vec<_>>().join("+"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_dataset::EdgeGeometrySource;
    use aetrain_domain::CityId;

    #[test]
    fn domestic_authority_onboarding_hotspots_group_by_city() {
        let anomalies = vec![
            PipelineRouteGeometryAnomalyRecord {
                anomaly_type: "straight_line_fallback".to_string(),
                geometry_resolution_status: "missing_domestic_authority".to_string(),
                geometry_source: EdgeGeometrySource::StraightLineFallback,
                from_city_id: CityId::new("zurich-ch-q1").expect("valid city id"),
                from_display_name: "Zurich".to_string(),
                from_country_code: "CH".to_string(),
                to_city_id: CityId::new("bern-ch-q2").expect("valid city id"),
                to_display_name: "Bern".to_string(),
                to_country_code: "CH".to_string(),
                duration_min: Some(60),
                direct_distance_km: 95,
                geometry_distance_km: 95,
                detour_ratio_x100: Some(100),
                implied_speed_kmh: Some(95),
                provenance: vec!["ch-gtfs:CH:test".to_string()],
            },
            PipelineRouteGeometryAnomalyRecord {
                anomaly_type: "straight_line_fallback".to_string(),
                geometry_resolution_status: "missing_domestic_authority".to_string(),
                geometry_source: EdgeGeometrySource::StraightLineFallback,
                from_city_id: CityId::new("zurich-ch-q1").expect("valid city id"),
                from_display_name: "Zurich".to_string(),
                from_country_code: "CH".to_string(),
                to_city_id: CityId::new("olten-ch-q3").expect("valid city id"),
                to_display_name: "Olten".to_string(),
                to_country_code: "CH".to_string(),
                duration_min: Some(30),
                direct_distance_km: 40,
                geometry_distance_km: 40,
                detour_ratio_x100: Some(100),
                implied_speed_kmh: Some(80),
                provenance: vec!["ch-gtfs:CH:test".to_string()],
            },
        ];

        let records = build_domestic_authority_onboarding_hotspots(&anomalies, None);

        assert_eq!(records[0].country_code, "CH");
        assert_eq!(records[0].display_name, "Zurich");
        assert_eq!(records[0].route_count, 2);
        assert_eq!(
            records[0].suggested_action,
            "onboard_domestic_authority_layer"
        );
        assert_eq!(records[0].counterpart_examples.len(), 2);
    }

    #[test]
    fn domestic_authority_gap_clusters_classify_home_authority_gaps() {
        let anomalies = vec![
            PipelineRouteGeometryAnomalyRecord {
                anomaly_type: "straight_line_fallback".to_string(),
                geometry_resolution_status: "missing_domestic_authority".to_string(),
                geometry_source: EdgeGeometrySource::StraightLineFallback,
                from_city_id: CityId::new("madrid-es-q2807").expect("valid city id"),
                from_display_name: "Madrid".to_string(),
                from_country_code: "ES".to_string(),
                to_city_id: CityId::new("segovia-es-q15684").expect("valid city id"),
                to_display_name: "Segovia".to_string(),
                to_country_code: "ES".to_string(),
                duration_min: Some(31),
                direct_distance_km: 67,
                geometry_distance_km: 67,
                detour_ratio_x100: Some(100),
                implied_speed_kmh: Some(130),
                provenance: vec!["es-renfe-mainline-gtfs:8010071100VRE".to_string()],
            },
            PipelineRouteGeometryAnomalyRecord {
                anomaly_type: "straight_line_fallback".to_string(),
                geometry_resolution_status: "missing_domestic_authority".to_string(),
                geometry_source: EdgeGeometrySource::StraightLineFallback,
                from_city_id: CityId::new("madrid-es-q2807").expect("valid city id"),
                from_display_name: "Madrid".to_string(),
                from_country_code: "ES".to_string(),
                to_city_id: CityId::new("toledo-es-q5836").expect("valid city id"),
                to_display_name: "Toledo".to_string(),
                to_country_code: "ES".to_string(),
                duration_min: Some(35),
                direct_distance_km: 68,
                geometry_distance_km: 68,
                detour_ratio_x100: Some(100),
                implied_speed_kmh: Some(117),
                provenance: vec!["es-renfe-mainline-gtfs:8010071100VRE".to_string()],
            },
        ];
        let authority_registry = GeometryAuthorityRegistry {
            dataset_id: "test".to_string(),
            schema_version: 1,
            description: "test registry".to_string(),
            sources: Vec::new(),
            countries: vec![CountryGeometryAuthorityDefinition {
                country_code: "ES".to_string(),
                source_id: Some("osm-es-railways".to_string()),
                source_ids: Vec::new(),
                loader: Some(GeometryAuthorityLoader::GeofabrikRailwaysGpkg),
                status: GeometryAuthorityStatus::ProductionReady,
                customer_facing: false,
                max_promoted_station_attachment_gap_count: None,
                max_promoted_topology_no_route_gap_count: None,
                max_promoted_rejected_implausible_authority_detour_count: None,
                notes: None,
            }],
            corridors: Vec::new(),
            route_policies: Vec::new(),
        };

        let records = build_domestic_authority_gap_clusters(&anomalies, Some(&authority_registry));

        assert_eq!(records.len(), 1);
        assert_eq!(records[0].country_code, "ES");
        assert_eq!(
            records[0].inferred_feed_home_country_code.as_deref(),
            Some("ES")
        );
        assert_eq!(
            records[0].feed_source_family.as_deref(),
            Some("es-renfe-mainline-gtfs")
        );
        assert_eq!(
            records[0].scope_classification,
            "home_domestic_authority_gap"
        );
        assert_eq!(records[0].route_count, 2);
        assert_eq!(
            records[0].suggested_action,
            "repair_existing_authority_coverage"
        );
    }

    #[test]
    fn domestic_authority_gap_clusters_classify_foreign_feed_scope_leaks() {
        let anomalies = vec![PipelineRouteGeometryAnomalyRecord {
            anomaly_type: "straight_line_fallback".to_string(),
            geometry_resolution_status: "foreign_domestic_leakage".to_string(),
            geometry_source: EdgeGeometrySource::StraightLineFallback,
            from_city_id: CityId::new("karlsruhe-de-q1040").expect("valid city id"),
            from_display_name: "Karlsruhe".to_string(),
            from_country_code: "DE".to_string(),
            to_city_id: CityId::new("mannheim-de-q2119").expect("valid city id"),
            to_display_name: "Mannheim".to_string(),
            to_country_code: "DE".to_string(),
            duration_min: Some(24),
            direct_distance_km: 54,
            geometry_distance_km: 54,
            detour_ratio_x100: Some(100),
            implied_speed_kmh: Some(135),
            provenance: vec!["ch-gtfs:91-50-C-j26-1".to_string()],
        }];

        let records = build_domestic_authority_gap_clusters(&anomalies, None);

        assert_eq!(records.len(), 1);
        assert_eq!(records[0].country_code, "DE");
        assert_eq!(
            records[0].inferred_feed_home_country_code.as_deref(),
            Some("CH")
        );
        assert_eq!(records[0].feed_source_family.as_deref(), Some("ch-gtfs"));
        assert_eq!(
            records[0].scope_classification,
            "foreign_feed_domestic_scope_leak"
        );
        assert_eq!(
            records[0].suggested_action,
            "reject_or_reassign_foreign_feed_scope"
        );
    }
}

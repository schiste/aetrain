use super::*;

pub(super) fn build_rail_authority_defect_details(
    rejected_rail_authority_routes: &[PipelineRouteGeometryAnomalyRecord],
    cities: &[City],
    edge_geometries: &EdgeGeometryArtifact,
    authority_registry: Option<&GeometryAuthorityRegistry>,
    authority_networks: &BTreeMap<String, RailGeometryNetwork>,
) -> Vec<PipelineRailAuthorityDefectRecord> {
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let geometries_by_id = edge_geometries
        .geometries
        .iter()
        .map(|geometry| {
            (
                (geometry.from_city_id.clone(), geometry.to_city_id.clone()),
                geometry,
            )
        })
        .collect::<BTreeMap<_, _>>();

    rejected_rail_authority_routes
        .iter()
        .filter_map(|record| {
            let from_city = cities_by_id.get(&record.from_city_id)?;
            let to_city = cities_by_id.get(&record.to_city_id)?;
            let geometry =
                geometries_by_id.get(&(record.from_city_id.clone(), record.to_city_id.clone()))?;
            let source_id = infer_authority_source_id(
                authority_registry,
                &record.from_country_code,
                &record.to_country_code,
                &record.provenance,
            )?;
            let (
                rejected_geometry_distance_km,
                rejected_direct_distance_km,
                rejected_detour_ratio_x100,
                rejected_implied_speed_kmh,
            ) = parse_rejected_geometry_metrics_provenance(
                &geometry.provenance,
                REJECTED_RAIL_METRICS_PROVENANCE_PREFIX,
            )
            .unwrap_or((
                record.geometry_distance_km,
                record.direct_distance_km,
                record.detour_ratio_x100,
                record.implied_speed_kmh,
            ));
            let network = authority_networks.get(&source_id);
            let (
                start_snap_distance_m,
                end_snap_distance_m,
                route_found_in_authority_graph,
                routed_authority_distance_km,
                routed_authority_point_count,
            ) = if let Some(network) = network {
                let start_candidates = network.route_snap_candidates(from_city.location);
                let end_candidates = network.route_snap_candidates(to_city.location);
                let points = network.route_polyline_for_snap_candidates(
                    from_city.location,
                    to_city.location,
                    &start_candidates,
                    &end_candidates,
                );
                if let Some(points) = points {
                    let points_e5 = points
                        .into_iter()
                        .map(scale_geo_point_e5_for_pipeline)
                        .collect::<Vec<_>>();
                    (
                        start_candidates.first().map(|(_, distance)| *distance),
                        end_candidates.first().map(|(_, distance)| *distance),
                        true,
                        Some(meters_to_km_u32(edge_geometry_length_meters(&points_e5))),
                        Some(points_e5.len()),
                    )
                } else {
                    (
                        start_candidates.first().map(|(_, distance)| *distance),
                        end_candidates.first().map(|(_, distance)| *distance),
                        false,
                        None,
                        None,
                    )
                }
            } else {
                (None, None, false, None, None)
            };

            Some(PipelineRailAuthorityDefectRecord {
                source_id,
                from_city_id: record.from_city_id.clone(),
                from_display_name: record.from_display_name.clone(),
                from_country_code: record.from_country_code.clone(),
                to_city_id: record.to_city_id.clone(),
                to_display_name: record.to_display_name.clone(),
                to_country_code: record.to_country_code.clone(),
                direct_distance_km: rejected_direct_distance_km,
                geometry_distance_km: rejected_geometry_distance_km,
                detour_ratio_x100: rejected_detour_ratio_x100,
                implied_speed_kmh: rejected_implied_speed_kmh,
                start_snap_distance_m,
                end_snap_distance_m,
                route_found_in_authority_graph,
                authority_defect_reason: classify_authority_path_failure_reason(
                    start_snap_distance_m,
                    end_snap_distance_m,
                    route_found_in_authority_graph,
                )
                .to_string(),
                routed_authority_distance_km,
                routed_authority_point_count,
                provenance: geometry.provenance.clone(),
            })
        })
        .collect()
}

pub(super) fn build_rail_authority_topology_defect_records(
    rail_authority_defect_details: &[PipelineRailAuthorityDefectRecord],
    cities: &[City],
    authority_networks: &BTreeMap<String, RailGeometryNetwork>,
) -> Vec<PipelineRailAuthorityTopologyDefectRecord> {
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();

    rail_authority_defect_details
        .iter()
        .filter_map(|record| {
            let from_city = cities_by_id.get(&record.from_city_id)?;
            let to_city = cities_by_id.get(&record.to_city_id)?;
            let direct_meters = geo_distance_meters(from_city.location, to_city.location);
            let max_geometry_distance_meters = max_plausible_route_geometry_meters(direct_meters)
                .ceil()
                .clamp(0.0, u32::MAX as f64) as u32;
            let diagnostics = authority_networks
                .get(&record.source_id)
                .map(|network| {
                    network.route_topology_diagnostics(
                        from_city.location,
                        to_city.location,
                        max_geometry_distance_meters,
                    )
                })
                .unwrap_or_else(empty_rail_route_topology_diagnostics);
            let source_loaded = authority_networks.contains_key(&record.source_id);

            Some(PipelineRailAuthorityTopologyDefectRecord {
                source_id: record.source_id.clone(),
                from_city_id: record.from_city_id.clone(),
                from_display_name: record.from_display_name.clone(),
                from_country_code: record.from_country_code.clone(),
                to_city_id: record.to_city_id.clone(),
                to_display_name: record.to_display_name.clone(),
                to_country_code: record.to_country_code.clone(),
                authority_defect_reason: record.authority_defect_reason.clone(),
                direct_distance_km: record.direct_distance_km,
                routed_authority_distance_km: record.routed_authority_distance_km,
                detour_ratio_x100: record.detour_ratio_x100,
                nearest_start_snap_distance_m: diagnostics.nearest_start_snap_distance_m,
                nearest_end_snap_distance_m: diagnostics.nearest_end_snap_distance_m,
                nearest_start_component_id: diagnostics.nearest_start_component_id,
                nearest_end_component_id: diagnostics.nearest_end_component_id,
                nearest_candidates_same_component: diagnostics.nearest_candidates_same_component,
                local_start_candidate_count: diagnostics.local_start_candidate_count,
                local_end_candidate_count: diagnostics.local_end_candidate_count,
                expanded_start_candidate_count: diagnostics.expanded_start_candidate_count,
                expanded_end_candidate_count: diagnostics.expanded_end_candidate_count,
                local_start_component_ids: diagnostics.local_start_component_ids.clone(),
                local_end_component_ids: diagnostics.local_end_component_ids.clone(),
                expanded_start_component_ids: diagnostics.expanded_start_component_ids.clone(),
                expanded_end_component_ids: diagnostics.expanded_end_component_ids.clone(),
                bounded_route_found: diagnostics.bounded_route_found,
                bounded_route_distance_km: diagnostics
                    .bounded_route_distance_m
                    .map(|distance| meters_to_km_u32(distance as f64)),
                bounded_route_point_count: diagnostics.bounded_route_point_count,
                suggested_pipeline_rule: suggest_rail_authority_topology_rule(
                    source_loaded,
                    &diagnostics,
                )
                .to_string(),
            })
        })
        .collect()
}

pub(super) fn empty_rail_route_topology_diagnostics() -> RailRouteTopologyDiagnostics {
    RailRouteTopologyDiagnostics {
        local_start_candidate_count: 0,
        local_end_candidate_count: 0,
        expanded_start_candidate_count: 0,
        expanded_end_candidate_count: 0,
        nearest_start_snap_distance_m: None,
        nearest_end_snap_distance_m: None,
        nearest_expanded_start_snap_distance_m: None,
        nearest_expanded_end_snap_distance_m: None,
        nearest_start_component_id: None,
        nearest_end_component_id: None,
        nearest_candidates_same_component: false,
        local_start_component_ids: Vec::new(),
        local_end_component_ids: Vec::new(),
        expanded_start_component_ids: Vec::new(),
        expanded_end_component_ids: Vec::new(),
        bounded_route_found: false,
        bounded_route_distance_m: None,
        bounded_route_point_count: None,
    }
}

pub(super) fn suggest_rail_authority_topology_rule(
    source_loaded: bool,
    diagnostics: &RailRouteTopologyDiagnostics,
) -> &'static str {
    if !source_loaded {
        return "load_authority_network_artifact";
    }
    if diagnostics.expanded_start_candidate_count == 0
        || diagnostics.expanded_end_candidate_count == 0
    {
        return "repair_authority_station_attachment";
    }
    if !diagnostics.nearest_candidates_same_component && !diagnostics.bounded_route_found {
        return "node_or_stitch_authority_components_near_candidate_corridor";
    }
    if diagnostics.nearest_candidates_same_component && !diagnostics.bounded_route_found {
        return "repair_under_noded_authority_component_or_add_corridor_policy";
    }
    if diagnostics.bounded_route_found {
        return "prefer_bounded_authority_route_before_unbounded_detour";
    }
    "review_authority_topology_defect"
}

pub(super) fn build_shape_plausibility_defect_details(
    rejected_shape_plausibility_routes: &[PipelineRouteGeometryAnomalyRecord],
) -> Vec<PipelineShapePlausibilityDefectRecord> {
    rejected_shape_plausibility_routes
        .iter()
        .map(|record| {
            let (geometry_distance_km, direct_distance_km, detour_ratio_x100, implied_speed_kmh) =
                parse_rejected_geometry_metrics_provenance(
                    &record.provenance,
                    REJECTED_SHAPE_METRICS_PROVENANCE_PREFIX,
                )
                .unwrap_or((
                    record.geometry_distance_km,
                    record.direct_distance_km,
                    record.detour_ratio_x100,
                    record.implied_speed_kmh,
                ));
            PipelineShapePlausibilityDefectRecord {
                source_id: infer_feed_source_id_from_provenance(&record.provenance),
                from_city_id: record.from_city_id.clone(),
                from_display_name: record.from_display_name.clone(),
                from_country_code: record.from_country_code.clone(),
                to_city_id: record.to_city_id.clone(),
                to_display_name: record.to_display_name.clone(),
                to_country_code: record.to_country_code.clone(),
                duration_min: record.duration_min,
                direct_distance_km,
                geometry_distance_km,
                detour_ratio_x100,
                implied_speed_kmh,
                provenance: record.provenance.clone(),
            }
        })
        .collect()
}

pub(super) fn build_promoted_domestic_authority_gap_details(
    route_geometry_anomalies: &[PipelineRouteGeometryAnomalyRecord],
    cities: &[City],
    edges: &[aetrain_domain::TravelEdge],
    authority_registry: Option<&GeometryAuthorityRegistry>,
    authority_networks: &BTreeMap<String, RailGeometryNetwork>,
) -> Vec<PipelinePromotedDomesticAuthorityGapRecord> {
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

    route_geometry_anomalies
        .iter()
        .filter(|record| {
            record.geometry_resolution_status == "missing_domestic_authority"
                && authority_registry
                    .country(&record.from_country_code)
                    .is_some_and(|entry| entry.status.is_promoted())
        })
        .filter_map(|record| {
            let from_city = cities_by_id.get(&record.from_city_id)?;
            let to_city = cities_by_id.get(&record.to_city_id)?;
            let authority = authority_registry.country(&record.from_country_code)?;
            let source_id = country_authority_network_id(authority)?;
            let network = authority_networks.get(&source_id);
            let duration_min = edge_by_id
                .get(&(record.from_city_id.clone(), record.to_city_id.clone()))
                .map(|edge| edge.duration_min);
            let direct_meters = geo_distance_meters(from_city.location, to_city.location);
            let (
                start_snap_distance_m,
                end_snap_distance_m,
                route_found_in_authority_graph,
                routed_authority_distance_km,
                routed_authority_point_count,
                routed_authority_detour_ratio_x100,
                routed_authority_implied_speed_kmh,
            ) = if let Some(network) = network {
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
                        false,
                        None,
                        None,
                        None,
                        None,
                    )
                }
            } else {
                (None, None, false, None, None, None, None)
            };

            Some(PipelinePromotedDomesticAuthorityGapRecord {
                source_id,
                country_code: record.from_country_code.clone(),
                from_city_id: record.from_city_id.clone(),
                from_display_name: record.from_display_name.clone(),
                to_city_id: record.to_city_id.clone(),
                to_display_name: record.to_display_name.clone(),
                direct_distance_km: record.direct_distance_km,
                duration_min,
                start_snap_distance_m,
                end_snap_distance_m,
                route_found_in_authority_graph,
                routed_authority_distance_km,
                routed_authority_point_count,
                routed_authority_detour_ratio_x100,
                routed_authority_implied_speed_kmh,
                authority_gap_reason: classify_promoted_domestic_authority_gap_reason(
                    start_snap_distance_m,
                    end_snap_distance_m,
                    route_found_in_authority_graph,
                )
                .to_string(),
                provenance: record.provenance.clone(),
            })
        })
        .collect()
}

pub(super) fn classify_promoted_domestic_authority_gap_reason(
    start_snap_distance_m: Option<u32>,
    end_snap_distance_m: Option<u32>,
    route_found_in_authority_graph: bool,
) -> &'static str {
    classify_authority_path_failure_reason(
        start_snap_distance_m,
        end_snap_distance_m,
        route_found_in_authority_graph,
    )
}

pub(super) fn classify_authority_path_failure_reason(
    start_snap_distance_m: Option<u32>,
    end_snap_distance_m: Option<u32>,
    route_found_in_authority_graph: bool,
) -> &'static str {
    match (
        start_snap_distance_m,
        end_snap_distance_m,
        route_found_in_authority_graph,
    ) {
        (Some(_), Some(_), true) => "implausible_authority_detour",
        (Some(_), Some(_), false) => "authority_topology_no_route",
        _ => "authority_station_attachment_gap",
    }
}

pub(super) fn build_promoted_station_attachment_gap_details(
    promoted_domestic_authority_gap_details: &[PipelinePromotedDomesticAuthorityGapRecord],
    cities: &[City],
    station_mappings: Option<&StationMappingReport>,
    plain_name_fallback_gap_registry_candidates: &[PipelinePlainNameFallbackGapRegistryRecord],
    authority_networks: &BTreeMap<String, RailGeometryNetwork>,
) -> Vec<PipelineStationAttachmentAuditRecord> {
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let station_records_by_city = station_mappings
        .map(|report| {
            report.records.iter().fold(
                BTreeMap::<aetrain_domain::CityId, Vec<&crate::StationMappingRecord>>::new(),
                |mut acc, record| {
                    acc.entry(record.city_id.clone()).or_default().push(record);
                    acc
                },
            )
        })
        .unwrap_or_default();
    let plain_name_registry_by_city = plain_name_fallback_gap_registry_candidates
        .iter()
        .map(|record| (record.city_id.clone(), record))
        .collect::<BTreeMap<_, _>>();

    promoted_domestic_authority_gap_details
        .iter()
        .filter(|record| record.authority_gap_reason == "authority_station_attachment_gap")
        .filter_map(|record| {
            let network = authority_networks.get(&record.source_id)?;
            let from_city = cities_by_id.get(&record.from_city_id)?;
            let to_city = cities_by_id.get(&record.to_city_id)?;
            let from_local_candidate_distances_m = network
                .route_snap_candidates(from_city.location)
                .into_iter()
                .map(|(_, distance)| distance)
                .collect::<Vec<_>>();
            let to_local_candidate_distances_m = network
                .route_snap_candidates(to_city.location)
                .into_iter()
                .map(|(_, distance)| distance)
                .collect::<Vec<_>>();
            let from_expanded_candidate_distances_m = network
                .expanded_route_snap_candidates(from_city.location)
                .into_iter()
                .map(|(_, distance)| distance)
                .collect::<Vec<_>>();
            let to_expanded_candidate_distances_m = network
                .expanded_route_snap_candidates(to_city.location)
                .into_iter()
                .map(|(_, distance)| distance)
                .collect::<Vec<_>>();
            Some(PipelineStationAttachmentAuditRecord {
                source_id: record.source_id.clone(),
                country_code: record.country_code.clone(),
                from_city_id: record.from_city_id.clone(),
                from_display_name: record.from_display_name.clone(),
                to_city_id: record.to_city_id.clone(),
                to_display_name: record.to_display_name.clone(),
                direct_distance_km: record.direct_distance_km,
                duration_min: record.duration_min,
                from_city_layer_status: classify_city_layer_status(
                    from_city,
                    station_records_by_city
                        .get(&from_city.city_id)
                        .map(Vec::as_slice),
                )
                .to_string(),
                to_city_layer_status: classify_city_layer_status(
                    to_city,
                    station_records_by_city
                        .get(&to_city.city_id)
                        .map(Vec::as_slice),
                )
                .to_string(),
                from_registry_resolution_status: plain_name_registry_by_city
                    .get(&from_city.city_id)
                    .map(|record| record.registry_resolution_status.clone())
                    .unwrap_or_else(|| "not_applicable".to_string()),
                to_registry_resolution_status: plain_name_registry_by_city
                    .get(&to_city.city_id)
                    .map(|record| record.registry_resolution_status.clone())
                    .unwrap_or_else(|| "not_applicable".to_string()),
                from_attachment_surface: classify_attachment_surface(
                    &from_local_candidate_distances_m,
                    &from_expanded_candidate_distances_m,
                )
                .to_string(),
                to_attachment_surface: classify_attachment_surface(
                    &to_local_candidate_distances_m,
                    &to_expanded_candidate_distances_m,
                )
                .to_string(),
                from_local_candidate_distances_m,
                to_local_candidate_distances_m,
                from_expanded_candidate_distances_m,
                to_expanded_candidate_distances_m,
                provenance: record.provenance.clone(),
            })
        })
        .collect()
}

pub(super) fn build_authority_attachment_coverage_clusters(
    promoted_station_attachment_gap_details: &[PipelineStationAttachmentAuditRecord],
) -> Vec<PipelineAuthorityAttachmentCoverageClusterRecord> {
    #[derive(Default)]
    struct ClusterAccumulator {
        city_layer_status: String,
        registry_resolution_status: String,
        attachment_surface: String,
        route_count: u64,
        counterpart_examples: BTreeSet<String>,
        min_direct_distance_km: u32,
        max_direct_distance_km: u32,
        local_candidate_distances_m: Vec<u32>,
        expanded_candidate_distances_m: Vec<u32>,
    }

    let mut grouped =
        BTreeMap::<(String, String, aetrain_domain::CityId, String), ClusterAccumulator>::new();
    for record in promoted_station_attachment_gap_details {
        for side in [
            (
                &record.from_city_id,
                &record.from_display_name,
                &record.from_city_layer_status,
                &record.from_registry_resolution_status,
                &record.from_attachment_surface,
                &record.from_local_candidate_distances_m,
                &record.from_expanded_candidate_distances_m,
                &record.to_display_name,
            ),
            (
                &record.to_city_id,
                &record.to_display_name,
                &record.to_city_layer_status,
                &record.to_registry_resolution_status,
                &record.to_attachment_surface,
                &record.to_local_candidate_distances_m,
                &record.to_expanded_candidate_distances_m,
                &record.from_display_name,
            ),
        ] {
            if side.4 != "no_authority_candidates" {
                continue;
            }
            let key = (
                record.source_id.clone(),
                record.country_code.clone(),
                side.0.clone(),
                side.1.clone(),
            );
            let entry = grouped.entry(key).or_insert_with(|| ClusterAccumulator {
                city_layer_status: side.2.clone(),
                registry_resolution_status: side.3.clone(),
                attachment_surface: side.4.clone(),
                route_count: 0,
                counterpart_examples: BTreeSet::new(),
                min_direct_distance_km: record.direct_distance_km,
                max_direct_distance_km: record.direct_distance_km,
                local_candidate_distances_m: side.5.clone(),
                expanded_candidate_distances_m: side.6.clone(),
            });
            entry.route_count += 1;
            entry.counterpart_examples.insert(side.7.clone());
            entry.min_direct_distance_km =
                entry.min_direct_distance_km.min(record.direct_distance_km);
            entry.max_direct_distance_km =
                entry.max_direct_distance_km.max(record.direct_distance_km);
        }
    }

    let mut clusters = grouped
        .into_iter()
        .map(
            |((source_id, country_code, city_id, display_name), entry)| {
                let suggested_action = match entry.city_layer_status.as_str() {
                    "authoritative_city" => "expand_authority_source_coverage",
                    "fallback_gap_plain_name_singleton" => "expand_registry_or_authority_coverage",
                    "fallback_gap_pseudo_city" => "review_city_layer_before_authority_expansion",
                    _ => "review_authority_attachment_gap",
                };
                PipelineAuthorityAttachmentCoverageClusterRecord {
                    source_id,
                    country_code,
                    city_id,
                    display_name,
                    city_layer_status: entry.city_layer_status,
                    registry_resolution_status: entry.registry_resolution_status,
                    attachment_surface: entry.attachment_surface,
                    route_count: entry.route_count,
                    counterpart_examples: entry.counterpart_examples.into_iter().take(5).collect(),
                    min_direct_distance_km: entry.min_direct_distance_km,
                    max_direct_distance_km: entry.max_direct_distance_km,
                    local_candidate_distances_m: entry.local_candidate_distances_m,
                    expanded_candidate_distances_m: entry.expanded_candidate_distances_m,
                    suggested_action: suggested_action.to_string(),
                }
            },
        )
        .collect::<Vec<_>>();
    clusters.sort_by(|left, right| {
        right
            .route_count
            .cmp(&left.route_count)
            .then_with(|| left.display_name.cmp(&right.display_name))
            .then_with(|| left.city_id.cmp(&right.city_id))
    });
    clusters
}

pub(super) fn classify_city_layer_status(
    city: &aetrain_domain::City,
    station_records: Option<&[&crate::StationMappingRecord]>,
) -> &'static str {
    if is_fallback_reference_gap_singleton_city(city, station_records) {
        if station_records
            .and_then(|records| classify_quarantined_fallback_gap_pseudo_city(city, records))
            .is_some()
        {
            "fallback_gap_pseudo_city"
        } else {
            "fallback_gap_plain_name_singleton"
        }
    } else if city_id_has_registry_qid(city)
        || city.wikidata_qid.is_some()
        || city.population.is_some()
    {
        "authoritative_city"
    } else {
        "regular_city"
    }
}

pub(super) fn classify_attachment_surface(
    local_candidate_distances_m: &[u32],
    expanded_candidate_distances_m: &[u32],
) -> &'static str {
    if expanded_candidate_distances_m.is_empty() {
        "no_authority_candidates"
    } else if local_candidate_distances_m.is_empty() {
        "expanded_only_candidates"
    } else {
        "local_candidates_available"
    }
}

pub(super) fn build_authority_detour_corridor_records(
    rail_authority_defect_details: &[PipelineRailAuthorityDefectRecord],
) -> Vec<PipelineAuthorityDetourCorridorRecord> {
    let mut grouped =
        BTreeMap::<(String, String, String, String), Vec<&PipelineRailAuthorityDefectRecord>>::new(
        );
    for record in rail_authority_defect_details
        .iter()
        .filter(|record| record.authority_defect_reason == "implausible_authority_detour")
    {
        let (left_id, left_name, left_country, right_id, right_name, right_country) =
            if record.from_city_id <= record.to_city_id {
                (
                    record.from_city_id.to_string(),
                    record.from_display_name.clone(),
                    record.from_country_code.clone(),
                    record.to_city_id.to_string(),
                    record.to_display_name.clone(),
                    record.to_country_code.clone(),
                )
            } else {
                (
                    record.to_city_id.to_string(),
                    record.to_display_name.clone(),
                    record.to_country_code.clone(),
                    record.from_city_id.to_string(),
                    record.from_display_name.clone(),
                    record.from_country_code.clone(),
                )
            };
        grouped
            .entry((
                record.source_id.clone(),
                left_id,
                right_id,
                format!("{left_name} ({left_country}) <-> {right_name} ({right_country})"),
            ))
            .or_default()
            .push(record);
    }

    grouped
        .into_iter()
        .map(
            |((source_id, _left_id, _right_id, corridor_key), records)| {
                let first = records[0];
                let max_snap_distance_m = records
                    .iter()
                    .flat_map(|record| {
                        [
                            record.start_snap_distance_m.unwrap_or(0),
                            record.end_snap_distance_m.unwrap_or(0),
                        ]
                    })
                    .max()
                    .unwrap_or(0);
                let min_detour_ratio_x100 = records
                    .iter()
                    .filter_map(|record| record.detour_ratio_x100)
                    .min()
                    .unwrap_or(0);
                let max_detour_ratio_x100 = records
                    .iter()
                    .filter_map(|record| record.detour_ratio_x100)
                    .max()
                    .unwrap_or(0);
                let (recommended_policy, policy_reason) = classify_authority_detour_corridor_policy(
                    records.len() as u64,
                    max_snap_distance_m,
                    min_detour_ratio_x100,
                    max_detour_ratio_x100,
                );
                PipelineAuthorityDetourCorridorRecord {
                    source_id,
                    from_country_code: first.from_country_code.clone(),
                    to_country_code: first.to_country_code.clone(),
                    corridor_key,
                    route_count: records.len() as u64,
                    example_routes: records
                        .iter()
                        .take(6)
                        .map(|record| {
                            format!("{} -> {}", record.from_display_name, record.to_display_name)
                        })
                        .collect(),
                    min_direct_distance_km: records
                        .iter()
                        .map(|record| record.direct_distance_km)
                        .min()
                        .unwrap_or(0),
                    max_direct_distance_km: records
                        .iter()
                        .map(|record| record.direct_distance_km)
                        .max()
                        .unwrap_or(0),
                    min_routed_authority_distance_km: records
                        .iter()
                        .filter_map(|record| record.routed_authority_distance_km)
                        .min()
                        .unwrap_or(0),
                    max_routed_authority_distance_km: records
                        .iter()
                        .filter_map(|record| record.routed_authority_distance_km)
                        .max()
                        .unwrap_or(0),
                    min_detour_ratio_x100,
                    max_detour_ratio_x100,
                    max_snap_distance_m,
                    recommended_policy: recommended_policy.to_string(),
                    policy_reason: policy_reason.to_string(),
                }
            },
        )
        .collect()
}

pub(super) fn classify_authority_detour_corridor_policy(
    route_count: u64,
    max_snap_distance_m: u32,
    min_detour_ratio_x100: u32,
    max_detour_ratio_x100: u32,
) -> (&'static str, &'static str) {
    if max_snap_distance_m > 1_000 {
        return (
            "tighten_authority_footprint",
            "corridor detours are mixed with large snap distances, so attachment or footprint should be fixed before suppressing routing",
        );
    }
    if route_count >= 2 && min_detour_ratio_x100 >= 180 && max_detour_ratio_x100 >= 300 {
        return (
            "suppress_authority_until_topology_fixed",
            "corridor repeatedly produces implausible authority paths despite close snaps, indicating a stable topology defect",
        );
    }
    (
        "review_authority_corridor",
        "corridor has repeated detours but does not yet clearly meet suppression or footprint-tightening criteria",
    )
}

pub(super) fn infer_feed_source_id_from_provenance(provenance: &[String]) -> Option<String> {
    provenance.iter().find_map(|entry| {
        entry.split_once(':').and_then(|(source_id, _)| {
            (!source_id.starts_with("geometry")).then(|| source_id.to_string())
        })
    })
}

pub(super) fn infer_authority_source_id(
    authority_registry: Option<&GeometryAuthorityRegistry>,
    from_country_code: &str,
    to_country_code: &str,
    provenance: &[String],
) -> Option<String> {
    if let Some(source_id) = provenance.iter().find_map(|entry| {
        entry
            .strip_prefix("geometry:")
            .map(str::to_string)
            .and_then(|value| {
                (value != "invalid-railway-path-rejected"
                    && value != "invalid-gtfs-shape-rejected"
                    && !value.starts_with("rejected-")
                    && !value.contains('='))
                .then_some(value)
            })
    }) {
        return Some(source_id);
    }

    let registry = authority_registry?;
    if from_country_code == to_country_code {
        return registry
            .country(from_country_code)
            .and_then(country_authority_network_id);
    }
    registry
        .corridor(from_country_code, to_country_code)
        .and_then(|entry| entry.source_id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_domain::CityId;

    #[test]
    fn classify_attachment_surface_distinguishes_coverage_modes() {
        assert_eq!(
            classify_attachment_surface(&[], &[]),
            "no_authority_candidates"
        );
        assert_eq!(
            classify_attachment_surface(&[], &[120, 240]),
            "expanded_only_candidates"
        );
        assert_eq!(
            classify_attachment_surface(&[80], &[80, 120]),
            "local_candidates_available"
        );
    }

    #[test]
    fn authority_attachment_coverage_clusters_group_no_candidate_cities() {
        let records = vec![
            PipelineStationAttachmentAuditRecord {
                source_id: "sncf-fr-rfn-lines".to_string(),
                country_code: "FR".to_string(),
                from_city_id: CityId::new("arcachon-fr-q1").expect("valid city id"),
                from_display_name: "Arcachon".to_string(),
                to_city_id: CityId::new("bordeaux-fr-q2").expect("valid city id"),
                to_display_name: "Bordeaux".to_string(),
                direct_distance_km: 50,
                duration_min: Some(45),
                from_city_layer_status: "authoritative_city".to_string(),
                to_city_layer_status: "authoritative_city".to_string(),
                from_registry_resolution_status: "not_applicable".to_string(),
                to_registry_resolution_status: "not_applicable".to_string(),
                from_attachment_surface: "no_authority_candidates".to_string(),
                to_attachment_surface: "local_candidates_available".to_string(),
                from_local_candidate_distances_m: Vec::new(),
                to_local_candidate_distances_m: vec![100],
                from_expanded_candidate_distances_m: Vec::new(),
                to_expanded_candidate_distances_m: vec![100, 150],
                provenance: Vec::new(),
            },
            PipelineStationAttachmentAuditRecord {
                source_id: "sncf-fr-rfn-lines".to_string(),
                country_code: "FR".to_string(),
                from_city_id: CityId::new("arcachon-fr-q1").expect("valid city id"),
                from_display_name: "Arcachon".to_string(),
                to_city_id: CityId::new("la-teste-fr-q3").expect("valid city id"),
                to_display_name: "La Teste-de-Buch".to_string(),
                direct_distance_km: 4,
                duration_min: Some(8),
                from_city_layer_status: "authoritative_city".to_string(),
                to_city_layer_status: "authoritative_city".to_string(),
                from_registry_resolution_status: "not_applicable".to_string(),
                to_registry_resolution_status: "not_applicable".to_string(),
                from_attachment_surface: "no_authority_candidates".to_string(),
                to_attachment_surface: "no_authority_candidates".to_string(),
                from_local_candidate_distances_m: Vec::new(),
                to_local_candidate_distances_m: Vec::new(),
                from_expanded_candidate_distances_m: Vec::new(),
                to_expanded_candidate_distances_m: Vec::new(),
                provenance: Vec::new(),
            },
        ];

        let clusters = build_authority_attachment_coverage_clusters(&records);

        assert_eq!(clusters.len(), 2);
        assert_eq!(clusters[0].display_name, "Arcachon");
        assert_eq!(clusters[0].route_count, 2);
        assert_eq!(
            clusters[0].suggested_action,
            "expand_authority_source_coverage"
        );
        assert_eq!(clusters[0].counterpart_examples.len(), 2);
        assert_eq!(clusters[1].display_name, "La Teste-de-Buch");
        assert_eq!(clusters[1].route_count, 1);
    }

    #[test]
    fn promoted_domestic_authority_gap_reason_prefers_station_attachment_before_topology() {
        assert_eq!(
            classify_promoted_domestic_authority_gap_reason(None, Some(42), false),
            "authority_station_attachment_gap"
        );
        assert_eq!(
            classify_promoted_domestic_authority_gap_reason(Some(42), Some(84), false),
            "authority_topology_no_route"
        );
        assert_eq!(
            classify_promoted_domestic_authority_gap_reason(Some(42), Some(84), true),
            "implausible_authority_detour"
        );
        assert_eq!(
            classify_authority_path_failure_reason(Some(42), Some(84), false),
            "authority_topology_no_route"
        );
    }

    #[test]
    fn authority_detour_corridor_policy_prefers_footprint_before_suppression() {
        assert_eq!(
            classify_authority_detour_corridor_policy(2, 1500, 500, 900).0,
            "tighten_authority_footprint"
        );
        assert_eq!(
            classify_authority_detour_corridor_policy(2, 120, 250, 800).0,
            "suppress_authority_until_topology_fixed"
        );
        assert_eq!(
            classify_authority_detour_corridor_policy(1, 120, 120, 160).0,
            "review_authority_corridor"
        );
    }

    #[test]
    fn rail_authority_topology_rule_classifier_is_stable() {
        let mut diagnostics = RailRouteTopologyDiagnostics {
            local_start_candidate_count: 1,
            local_end_candidate_count: 1,
            expanded_start_candidate_count: 1,
            expanded_end_candidate_count: 1,
            nearest_start_snap_distance_m: Some(10),
            nearest_end_snap_distance_m: Some(20),
            nearest_expanded_start_snap_distance_m: Some(10),
            nearest_expanded_end_snap_distance_m: Some(20),
            nearest_start_component_id: Some(1),
            nearest_end_component_id: Some(2),
            nearest_candidates_same_component: false,
            local_start_component_ids: vec![1],
            local_end_component_ids: vec![2],
            expanded_start_component_ids: vec![1],
            expanded_end_component_ids: vec![2],
            bounded_route_found: false,
            bounded_route_distance_m: None,
            bounded_route_point_count: None,
        };

        assert_eq!(
            suggest_rail_authority_topology_rule(false, &diagnostics),
            "load_authority_network_artifact"
        );
        assert_eq!(
            suggest_rail_authority_topology_rule(true, &diagnostics),
            "node_or_stitch_authority_components_near_candidate_corridor"
        );

        diagnostics.nearest_end_component_id = Some(1);
        diagnostics.nearest_candidates_same_component = true;
        assert_eq!(
            suggest_rail_authority_topology_rule(true, &diagnostics),
            "repair_under_noded_authority_component_or_add_corridor_policy"
        );

        diagnostics.bounded_route_found = true;
        diagnostics.bounded_route_distance_m = Some(42_000);
        diagnostics.bounded_route_point_count = Some(12);
        assert_eq!(
            suggest_rail_authority_topology_rule(true, &diagnostics),
            "prefer_bounded_authority_route_before_unbounded_detour"
        );

        diagnostics.expanded_start_candidate_count = 0;
        assert_eq!(
            suggest_rail_authority_topology_rule(true, &diagnostics),
            "repair_authority_station_attachment"
        );
    }
}

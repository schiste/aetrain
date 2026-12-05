use super::*;

pub(super) fn reject_foreign_domestic_feed_leakage(
    edges: &mut Vec<aetrain_domain::TravelEdge>,
    edge_geometries: &mut EdgeGeometryArtifact,
    cities: &[City],
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> u64 {
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let mut rejected_edge_ids = BTreeSet::<(aetrain_domain::CityId, aetrain_domain::CityId)>::new();
    let covered = covered_feed_country_codes(edges);

    edges.retain(|edge| {
        let Some(from_city) = cities_by_id.get(&edge.from_city_id) else {
            return true;
        };
        let Some(to_city) = cities_by_id.get(&edge.to_city_id) else {
            return true;
        };
        if !is_foreign_domestic_feed_leakage_from_provenance(
            &edge.provenance,
            &from_city.country_code,
            &to_city.country_code,
            &covered,
        ) {
            return true;
        }

        rejected_edge_ids.insert((edge.from_city_id.clone(), edge.to_city_id.clone()));
        issues.push(NormalizationIssue {
            severity: crate::IssueSeverity::Warning,
            source_id: aggregate_source_id.to_string(),
            entity_ref: format!("{}->{}", edge.from_city_id, edge.to_city_id),
            message: format!(
                "rejected foreign-domestic edge leakage {} -> {} from feed {} with countries {} -> {}",
                from_city.display_name,
                to_city.display_name,
                infer_home_country_codes_label_from_provenance(&edge.provenance)
                    .unwrap_or_else(|| "unknown".to_string()),
                from_city.country_code,
                to_city.country_code
            ),
        });
        false
    });

    edge_geometries.geometries.retain(|geometry| {
        !rejected_edge_ids.contains(&(geometry.from_city_id.clone(), geometry.to_city_id.clone()))
    });

    rejected_edge_ids.len() as u64
}

pub(super) fn reject_foreign_cross_border_feed_leakage(
    edges: &mut Vec<aetrain_domain::TravelEdge>,
    edge_geometries: &mut EdgeGeometryArtifact,
    cities: &[City],
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> u64 {
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let mut rejected_edge_ids = BTreeSet::<(aetrain_domain::CityId, aetrain_domain::CityId)>::new();
    let covered = covered_feed_country_codes(edges);

    edges.retain(|edge| {
        let Some(from_city) = cities_by_id.get(&edge.from_city_id) else {
            return true;
        };
        let Some(to_city) = cities_by_id.get(&edge.to_city_id) else {
            return true;
        };
        if !is_foreign_cross_border_feed_leakage_from_provenance(
            &edge.provenance,
            &from_city.country_code,
            &to_city.country_code,
            &covered,
        ) {
            return true;
        }

        rejected_edge_ids.insert((edge.from_city_id.clone(), edge.to_city_id.clone()));
        issues.push(NormalizationIssue {
            severity: crate::IssueSeverity::Warning,
            source_id: aggregate_source_id.to_string(),
            entity_ref: format!("{}->{}", edge.from_city_id, edge.to_city_id),
            message: format!(
                "rejected foreign cross-border edge leakage {} -> {} from feed {} with countries {} -> {}",
                from_city.display_name,
                to_city.display_name,
                infer_home_country_codes_label_from_provenance(&edge.provenance)
                    .unwrap_or_else(|| "unknown".to_string()),
                from_city.country_code,
                to_city.country_code
            ),
        });
        false
    });

    edge_geometries.geometries.retain(|geometry| {
        !rejected_edge_ids.contains(&(geometry.from_city_id.clone(), geometry.to_city_id.clone()))
    });

    rejected_edge_ids.len() as u64
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ImpossibleEdgeSpeedStats {
    pub(super) rejected_count: u64,
    pub(super) repaired_count: u64,
}

/// Drops aggregate edges whose duration is physically impossible between the
/// two city locations. An edge keeps the fastest hop of every feed and station
/// pair it merged, so one unrepresentative hop (two suburban stations at the
/// common border of two cities, a bogus stop time) used to discard the whole
/// city pair, main line included. Before rejecting, the edge duration is
/// repaired to the fastest plausible hop observed in the service patterns;
/// only edges without any plausible observation are rejected.
pub(super) fn reject_impossible_edge_speeds(
    edges: &mut Vec<aetrain_domain::TravelEdge>,
    edge_geometries: &mut EdgeGeometryArtifact,
    cities: &[City],
    plausible_link_durations: &PlausibleLinkDurations,
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> ImpossibleEdgeSpeedStats {
    let mut repaired_count = 0u64;
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let mut rejected_edge_ids = BTreeSet::<(aetrain_domain::CityId, aetrain_domain::CityId)>::new();

    edges.retain_mut(|edge| {
        let Some(from_city) = cities_by_id.get(&edge.from_city_id) else {
            return true;
        };
        let Some(to_city) = cities_by_id.get(&edge.to_city_id) else {
            return true;
        };
        let metrics = route_geometry_metrics(
            &[
                scale_geo_point_e5_for_pipeline(from_city.location),
                scale_geo_point_e5_for_pipeline(to_city.location),
            ],
            from_city.location,
            to_city.location,
            Some(edge.duration_min),
        );
        if !route_geometry_speed_is_physically_impossible(&metrics) {
            return true;
        }
        if let Some(plausible_duration_min) =
            plausible_link_durations.best(&(edge.from_city_id.clone(), edge.to_city_id.clone()))
        {
            // Either a slower hop that is possible between the city points,
            // or a hop that is only possible between the two stations (border
            // stations of a large city): the edge is real, keep it.
            issues.push(NormalizationIssue {
                severity: crate::IssueSeverity::Info,
                source_id: aggregate_source_id.to_string(),
                entity_ref: format!("{}->{}", edge.from_city_id, edge.to_city_id),
                message: format!(
                    "repaired impossible aggregate edge speed {} -> {}: duration {}min -> {}min (fastest plausible service hop)",
                    from_city.display_name,
                    to_city.display_name,
                    edge.duration_min,
                    plausible_duration_min
                ),
            });
            edge.duration_min = plausible_duration_min;
            repaired_count += 1;
            return true;
        }

        rejected_edge_ids.insert((edge.from_city_id.clone(), edge.to_city_id.clone()));
        issues.push(NormalizationIssue {
            severity: crate::IssueSeverity::Warning,
            source_id: aggregate_source_id.to_string(),
            entity_ref: format!("{}->{}", edge.from_city_id, edge.to_city_id),
            message: format!(
                "rejected impossible aggregate edge speed {} -> {}: direct={}km duration={}min implied_speed={}km/h",
                from_city.display_name,
                to_city.display_name,
                meters_to_km_u32(metrics.direct_meters),
                edge.duration_min,
                metrics.implied_speed_kmh.unwrap_or_default()
            ),
        });
        false
    });

    edge_geometries.geometries.retain(|geometry| {
        !rejected_edge_ids.contains(&(geometry.from_city_id.clone(), geometry.to_city_id.clone()))
    });

    ImpossibleEdgeSpeedStats {
        rejected_count: rejected_edge_ids.len() as u64,
        repaired_count,
    }
}

pub(super) fn reject_invalid_railway_layer_geometries(
    edge_geometries: &mut EdgeGeometryArtifact,
    cities: &[City],
    edges: &[aetrain_domain::TravelEdge],
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> u64 {
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let edge_by_id = edges
        .iter()
        .map(|edge| ((edge.from_city_id.clone(), edge.to_city_id.clone()), edge))
        .collect::<BTreeMap<_, _>>();
    let mut rejected_count = 0;

    for geometry in &mut edge_geometries.geometries {
        if !is_railway_layer_geometry_source(&geometry.source) {
            continue;
        }
        let Some(from_city) = cities_by_id.get(&geometry.from_city_id) else {
            continue;
        };
        let Some(to_city) = cities_by_id.get(&geometry.to_city_id) else {
            continue;
        };
        let edge = edge_by_id.get(&(geometry.from_city_id.clone(), geometry.to_city_id.clone()));
        let metrics = route_geometry_metrics(
            &geometry.points,
            from_city.location,
            to_city.location,
            edge.map(|edge| edge.duration_min),
        );
        let distance_is_plausible = route_geometry_distance_metrics_are_plausible(
            metrics.geometry_meters,
            metrics.direct_meters,
        );
        if distance_is_plausible && !route_geometry_speed_is_physically_impossible(&metrics) {
            continue;
        }

        geometry.points = vec![
            scale_geo_point_e5_for_pipeline(from_city.location),
            scale_geo_point_e5_for_pipeline(to_city.location),
        ];
        geometry.source = EdgeGeometrySource::StraightLineFallback;
        merge_string_vec(
            &mut geometry.provenance,
            &[
                INVALID_RAILWAY_GEOMETRY_REJECTED_PROVENANCE.to_string(),
                build_rejected_geometry_metrics_provenance(
                    REJECTED_RAIL_METRICS_PROVENANCE_PREFIX,
                    &metrics,
                ),
            ],
        );
        rejected_count += 1;
        issues.push(NormalizationIssue {
            severity: crate::IssueSeverity::Warning,
            source_id: aggregate_source_id.to_string(),
            entity_ref: format!("{}->{}", geometry.from_city_id, geometry.to_city_id),
            message: format!(
                "rejected implausible railway geometry from {} to {}: geometry={}km direct={}km detour_ratio_x100={:?}",
                from_city.display_name,
                to_city.display_name,
                meters_to_km_u32(metrics.geometry_meters),
                meters_to_km_u32(metrics.direct_meters),
                metrics.detour_ratio_x100
            ),
        });
    }

    rejected_count
}

pub(super) fn reject_invalid_gtfs_shape_geometries(
    edge_geometries: &mut EdgeGeometryArtifact,
    cities: &[City],
    edges: &[aetrain_domain::TravelEdge],
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> u64 {
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let edge_by_id = edges
        .iter()
        .map(|edge| ((edge.from_city_id.clone(), edge.to_city_id.clone()), edge))
        .collect::<BTreeMap<_, _>>();
    let mut rejected_count = 0;

    for geometry in &mut edge_geometries.geometries {
        if geometry.source != EdgeGeometrySource::GtfsShapeSegment {
            continue;
        }
        let Some(from_city) = cities_by_id.get(&geometry.from_city_id) else {
            continue;
        };
        let Some(to_city) = cities_by_id.get(&geometry.to_city_id) else {
            continue;
        };
        let edge = edge_by_id.get(&(geometry.from_city_id.clone(), geometry.to_city_id.clone()));
        let metrics = route_geometry_metrics(
            &geometry.points,
            from_city.location,
            to_city.location,
            edge.map(|edge| edge.duration_min),
        );
        let distance_is_plausible = route_geometry_distance_metrics_are_plausible(
            metrics.geometry_meters,
            metrics.direct_meters,
        );
        if distance_is_plausible && !route_geometry_speed_is_physically_impossible(&metrics) {
            continue;
        }

        geometry.points = vec![
            scale_geo_point_e5_for_pipeline(from_city.location),
            scale_geo_point_e5_for_pipeline(to_city.location),
        ];
        geometry.source = EdgeGeometrySource::StraightLineFallback;
        merge_string_vec(
            &mut geometry.provenance,
            &[
                INVALID_GTFS_SHAPE_GEOMETRY_REJECTED_PROVENANCE.to_string(),
                build_rejected_geometry_metrics_provenance(
                    REJECTED_SHAPE_METRICS_PROVENANCE_PREFIX,
                    &metrics,
                ),
            ],
        );
        rejected_count += 1;
        issues.push(NormalizationIssue {
            severity: crate::IssueSeverity::Warning,
            source_id: aggregate_source_id.to_string(),
            entity_ref: format!("{}->{}", geometry.from_city_id, geometry.to_city_id),
            message: format!(
                "rejected implausible gtfs shape geometry from {} to {}: geometry={}km direct={}km detour_ratio_x100={:?} implied_speed_kmh={:?}",
                from_city.display_name,
                to_city.display_name,
                meters_to_km_u32(metrics.geometry_meters),
                meters_to_km_u32(metrics.direct_meters),
                metrics.detour_ratio_x100,
                metrics.implied_speed_kmh
            ),
        });
    }

    rejected_count
}

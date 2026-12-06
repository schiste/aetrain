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
        let metrics = edge_geometry_metrics(
            geometry,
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
        let metrics = edge_geometry_metrics(
            geometry,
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

/// Re-picks the geometry of aggregate edges whose merged geometry does not
/// fit the merged edge.
///
/// Edges and geometries are merged independently: the edge keeps the fastest
/// duration of all feeds, the geometry the best-ranked source with the most
/// points. When cities merge or several feeds serve the same city pair, the
/// geometry can then belong to a different station pair or feed than the
/// duration (Lörrach-Weil am Rhein: a one-minute DELFI hop paired with an
/// 11 km SBB path; Aachen-Herzogenrath: the four-minute DELFI RE1 hop paired
/// with a 26 km path the NL feed drew over its own authority), and the
/// railway plausibility check turned real track into a straight line.
///
/// For those edges, every input geometry of the same city pair is
/// considered and the best-ranked one that is plausible for the edge's
/// duration replaces the merged geometry. Thresholds are unchanged: an edge
/// without any fitting candidate keeps its geometry and the plausibility
/// check still rejects it. Returns the number of geometries replaced.
pub(super) fn select_duration_consistent_edge_geometries(
    edge_geometries: &mut EdgeGeometryArtifact,
    inputs: &[AggregateTargetInput],
    city_id_remap: &BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
    cities: &[City],
    edges: &[aetrain_domain::TravelEdge],
) -> u64 {
    type EdgeKey = (aetrain_domain::CityId, aetrain_domain::CityId);
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let duration_by_key = edges
        .iter()
        .map(|edge| {
            (
                (edge.from_city_id.clone(), edge.to_city_id.clone()),
                edge.duration_min,
            )
        })
        .collect::<BTreeMap<EdgeKey, u32>>();
    let fits = |geometry: &EdgeGeometryRecord, key: &EdgeKey| -> bool {
        let (Some(from_city), Some(to_city)) = (cities_by_id.get(&key.0), cities_by_id.get(&key.1))
        else {
            return false;
        };
        geometry.source != EdgeGeometrySource::StraightLineFallback
            && edge_geometry_is_plausible_for_duration(
                geometry,
                from_city.location,
                to_city.location,
                duration_by_key.get(key).copied(),
            )
    };

    let misfit_keys = edge_geometries
        .geometries
        .iter()
        .filter_map(|geometry| {
            let key = (geometry.from_city_id.clone(), geometry.to_city_id.clone());
            (geometry.source != EdgeGeometrySource::StraightLineFallback && !fits(geometry, &key))
                .then_some(key)
        })
        .collect::<BTreeSet<EdgeKey>>();
    if misfit_keys.is_empty() {
        return 0;
    }

    let remap = |city_id: &aetrain_domain::CityId| {
        city_id_remap
            .get(city_id)
            .cloned()
            .unwrap_or_else(|| city_id.clone())
    };
    let mut best = BTreeMap::<EdgeKey, &EdgeGeometryRecord>::new();
    for input in inputs {
        for geometry in &input.edge_geometries.geometries {
            let key = (remap(&geometry.from_city_id), remap(&geometry.to_city_id));
            if !misfit_keys.contains(&key) || !fits(geometry, &key) {
                continue;
            }
            let replace = best.get(&key).is_none_or(|current| {
                let current_rank = edge_geometry_source_rank(&current.source);
                let rank = edge_geometry_source_rank(&geometry.source);
                rank < current_rank
                    || (rank == current_rank && geometry.points.len() > current.points.len())
            });
            if replace {
                best.insert(key, geometry);
            }
        }
    }

    let mut replaced = 0u64;
    for geometry in &mut edge_geometries.geometries {
        let key = (geometry.from_city_id.clone(), geometry.to_city_id.clone());
        if let Some(candidate) = best.get(&key) {
            geometry.points = candidate.points.clone();
            geometry.source = candidate.source.clone();
            replaced += 1;
        }
    }
    replaced
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::test_support::{test_aggregate_input_with_edges, test_edge};

    fn city(id: &str, lat: f64, lon: f64) -> City {
        City {
            city_id: aetrain_domain::CityId::new(id).expect("valid city id"),
            slug: id.to_string(),
            display_name: id.to_string(),
            country_code: "CH".to_string(),
            location: crate::test_util::point(lat, lon),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        }
    }

    fn edge(from: &City, to: &City, duration_min: u32) -> aetrain_domain::TravelEdge {
        let mut edge = test_edge(from.city_id.as_str(), to.city_id.as_str());
        edge.duration_min = duration_min;
        edge
    }

    fn geometry(
        from: &City,
        to: &City,
        points: &[(f64, f64)],
        source: EdgeGeometrySource,
    ) -> EdgeGeometryRecord {
        EdgeGeometryRecord {
            from_city_id: from.city_id.clone(),
            to_city_id: to.city_id.clone(),
            points: points
                .iter()
                .map(|(lat, lon)| {
                    scale_geo_point_e5_for_pipeline(crate::test_util::point(*lat, *lon))
                })
                .collect(),
            source,
            provenance: vec!["test".to_string()],
        }
    }

    #[test]
    fn railway_check_measures_detours_between_the_geometry_stations() {
        // City points 1 km apart (a misplaced city point), stations 8 km
        // apart, 10 km of track in 17 minutes: real track, not a detour.
        let montbovon = city("montbovon", 46.4880, 7.0450);
        let chateau = city("chateau-d-oex", 46.4880, 7.0580);
        let edges = vec![edge(&chateau, &montbovon, 17)];
        let mut geometries = EdgeGeometryArtifact {
            geometries: vec![geometry(
                &chateau,
                &montbovon,
                &[(46.4750, 7.1390), (46.4850, 7.0900), (46.4880, 7.0450)],
                EdgeGeometrySource::InfrastructureGraphFallback,
            )],
        };
        let mut issues = Vec::new();
        let rejected = reject_invalid_railway_layer_geometries(
            &mut geometries,
            &[montbovon.clone(), chateau.clone()],
            &edges,
            "test",
            &mut issues,
        );
        assert_eq!(rejected, 0, "{issues:?}");

        // A genuine detour stays rejected: stations 1 km apart, 30 km path.
        let mut geometries = EdgeGeometryArtifact {
            geometries: vec![geometry(
                &chateau,
                &montbovon,
                &[(46.4880, 7.0580), (46.6200, 7.0500), (46.4880, 7.0450)],
                EdgeGeometrySource::InfrastructureGraphFallback,
            )],
        };
        let rejected = reject_invalid_railway_layer_geometries(
            &mut geometries,
            &[montbovon, chateau],
            &edges,
            "test",
            &mut issues,
        );
        assert_eq!(rejected, 1);
        assert_eq!(
            geometries.geometries[0].source,
            EdgeGeometrySource::StraightLineFallback
        );
    }

    #[test]
    fn edge_geometry_is_reselected_to_fit_the_merged_duration() {
        let lorrach = city("lorrach", 47.6140, 7.6650);
        let weil = city("weil-am-rhein", 47.5940, 7.6110);
        // Feed A: an 11 km path for a 9-minute hop (best rank, merged first).
        let long_path = geometry(
            &lorrach,
            &weil,
            &[(47.6140, 7.6650), (47.6400, 7.6300), (47.5940, 7.6110)],
            EdgeGeometrySource::InfrastructureGraphFallback,
        );
        // Feed B: the one-minute hop between two closer stations, drawn from
        // its shape.
        let short_shape = geometry(
            &lorrach,
            &weil,
            &[(47.6050, 7.6420), (47.6020, 7.6330), (47.6000, 7.6260)],
            EdgeGeometrySource::GtfsShapeSegment,
        );
        let mut input_a = test_aggregate_input_with_edges(
            "a",
            Vec::new(),
            Vec::new(),
            vec![edge(&lorrach, &weil, 9)],
        );
        input_a.edge_geometries.geometries = vec![long_path.clone()];
        let mut input_b = test_aggregate_input_with_edges(
            "b",
            Vec::new(),
            Vec::new(),
            vec![edge(&lorrach, &weil, 1)],
        );
        input_b.edge_geometries.geometries = vec![short_shape.clone()];
        let edges = vec![edge(&lorrach, &weil, 1)];
        let cities = vec![lorrach, weil];
        let mut merged = EdgeGeometryArtifact {
            geometries: vec![long_path],
        };

        let replaced = select_duration_consistent_edge_geometries(
            &mut merged,
            &[input_a, input_b],
            &BTreeMap::new(),
            &cities,
            &edges,
        );
        assert_eq!(replaced, 1);
        assert_eq!(merged.geometries[0].points, short_shape.points);
        assert_eq!(
            merged.geometries[0].source,
            EdgeGeometrySource::GtfsShapeSegment
        );
        let mut issues = Vec::new();
        assert_eq!(
            reject_invalid_gtfs_shape_geometries(&mut merged, &cities, &edges, "test", &mut issues),
            0
        );
    }

    #[test]
    fn edge_geometry_reselection_keeps_geometry_without_a_fitting_candidate() {
        let from = city("from", 47.0, 7.0);
        let to = city("to", 47.0, 7.1);
        let path = geometry(
            &from,
            &to,
            &[(47.0, 7.0), (47.05, 7.05), (47.0, 7.1)],
            EdgeGeometrySource::InfrastructureGraphFallback,
        );
        let mut input =
            test_aggregate_input_with_edges("a", Vec::new(), Vec::new(), vec![edge(&from, &to, 1)]);
        input.edge_geometries.geometries = vec![path.clone()];
        let mut merged = EdgeGeometryArtifact {
            geometries: vec![path.clone()],
        };
        let replaced = select_duration_consistent_edge_geometries(
            &mut merged,
            &[input],
            &BTreeMap::new(),
            &[from, to],
            &[edge(&city("from", 47.0, 7.0), &city("to", 47.0, 7.1), 1)],
        );
        assert_eq!(replaced, 0);
        assert_eq!(merged.geometries[0].points, path.points);
    }
}

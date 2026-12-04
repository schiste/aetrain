use super::*;

pub(super) fn build_rejected_geometry_metrics_provenance(
    prefix: &str,
    metrics: &RouteGeometryMetrics,
) -> String {
    format!(
        "{prefix}geometry_km={};direct_km={};detour_ratio_x100={};implied_speed_kmh={}",
        meters_to_km_u32(metrics.geometry_meters),
        meters_to_km_u32(metrics.direct_meters),
        metrics.detour_ratio_x100.unwrap_or(0),
        metrics.implied_speed_kmh.unwrap_or(0),
    )
}

pub(super) fn parse_rejected_geometry_metrics_provenance(
    provenance: &[String],
    prefix: &str,
) -> Option<(u32, u32, Option<u32>, Option<u32>)> {
    let payload = provenance
        .iter()
        .find_map(|entry| entry.strip_prefix(prefix))?;
    let mut geometry_km = None;
    let mut direct_km = None;
    let mut detour_ratio_x100 = None;
    let mut implied_speed_kmh = None;
    for part in payload.split(';') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let Ok(value) = value.parse::<u32>() else {
            continue;
        };
        match key {
            "geometry_km" => geometry_km = Some(value),
            "direct_km" => direct_km = Some(value),
            "detour_ratio_x100" => detour_ratio_x100 = (value > 0).then_some(value),
            "implied_speed_kmh" => implied_speed_kmh = (value > 0).then_some(value),
            _ => {}
        }
    }
    Some((
        geometry_km?,
        direct_km?,
        detour_ratio_x100,
        implied_speed_kmh,
    ))
}

pub(super) fn build_non_railway_route_geometry_records(
    cities: &[aetrain_domain::City],
    edges: &[aetrain_domain::TravelEdge],
    edge_geometries: &EdgeGeometryArtifact,
) -> Vec<PipelineRouteGeometryQualityRecord> {
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let duration_by_edge = edges
        .iter()
        .map(|edge| {
            (
                (edge.from_city_id.clone(), edge.to_city_id.clone()),
                edge.duration_min,
            )
        })
        .collect::<BTreeMap<_, _>>();

    edge_geometries
        .geometries
        .iter()
        .filter(|geometry| !is_railway_layer_geometry_source(&geometry.source))
        .filter_map(|geometry| {
            let from_city = cities_by_id.get(&geometry.from_city_id)?;
            let to_city = cities_by_id.get(&geometry.to_city_id)?;
            Some(PipelineRouteGeometryQualityRecord {
                from_city_id: geometry.from_city_id.clone(),
                from_display_name: from_city.display_name.clone(),
                from_country_code: from_city.country_code.clone(),
                to_city_id: geometry.to_city_id.clone(),
                to_display_name: to_city.display_name.clone(),
                to_country_code: to_city.country_code.clone(),
                duration_min: duration_by_edge
                    .get(&(geometry.from_city_id.clone(), geometry.to_city_id.clone()))
                    .copied(),
                geometry_source: geometry.source.clone(),
                point_count: geometry.points.len(),
                geometry_resolution_status: classify_geometry_resolution_status(
                    from_city.country_code.as_str(),
                    to_city.country_code.as_str(),
                    &geometry.source,
                    &geometry.provenance,
                    None,
                )
                .to_string(),
                provenance: geometry.provenance.clone(),
            })
        })
        .collect()
}

pub(super) fn build_route_geometry_anomaly_records(
    cities: &[aetrain_domain::City],
    edges: &[aetrain_domain::TravelEdge],
    edge_geometries: &EdgeGeometryArtifact,
) -> Vec<PipelineRouteGeometryAnomalyRecord> {
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let edge_by_id = edges
        .iter()
        .map(|edge| ((edge.from_city_id.clone(), edge.to_city_id.clone()), edge))
        .collect::<BTreeMap<_, _>>();

    edge_geometries
        .geometries
        .iter()
        .filter_map(|geometry| {
            let from_city = cities_by_id.get(&geometry.from_city_id)?;
            let to_city = cities_by_id.get(&geometry.to_city_id)?;
            let edge =
                edge_by_id.get(&(geometry.from_city_id.clone(), geometry.to_city_id.clone()));
            let metrics = route_geometry_metrics(
                &geometry.points,
                from_city.location,
                to_city.location,
                edge.map(|edge| edge.duration_min),
            );
            let anomaly_type = route_geometry_anomaly_type(geometry, edge.copied(), &metrics)?;
            Some(PipelineRouteGeometryAnomalyRecord {
                from_city_id: geometry.from_city_id.clone(),
                from_display_name: from_city.display_name.clone(),
                to_city_id: geometry.to_city_id.clone(),
                to_display_name: to_city.display_name.clone(),
                from_country_code: from_city.country_code.clone(),
                to_country_code: to_city.country_code.clone(),
                duration_min: edge.map(|edge| edge.duration_min),
                geometry_source: geometry.source.clone(),
                geometry_distance_km: meters_to_km_u32(metrics.geometry_meters),
                direct_distance_km: meters_to_km_u32(metrics.direct_meters),
                detour_ratio_x100: metrics.detour_ratio_x100,
                implied_speed_kmh: metrics.implied_speed_kmh,
                geometry_resolution_status: classify_geometry_resolution_status(
                    from_city.country_code.as_str(),
                    to_city.country_code.as_str(),
                    &geometry.source,
                    &geometry.provenance,
                    Some(anomaly_type.as_str()),
                )
                .to_string(),
                anomaly_type,
                provenance: geometry.provenance.clone(),
            })
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
pub(super) struct RouteGeometryMetrics {
    pub(super) geometry_meters: f64,
    pub(super) direct_meters: f64,
    pub(super) detour_ratio_x100: Option<u32>,
    pub(super) implied_speed_kmh: Option<u32>,
}

pub(super) fn canonicalize_corridor_country_pair(
    left_country_code: &str,
    right_country_code: &str,
) -> (String, String) {
    if left_country_code <= right_country_code {
        (
            left_country_code.to_string(),
            right_country_code.to_string(),
        )
    } else {
        (
            right_country_code.to_string(),
            left_country_code.to_string(),
        )
    }
}

pub(super) fn route_geometry_metrics(
    points: &[PolylinePointE5],
    from_location: GeoPoint,
    to_location: GeoPoint,
    duration_min: Option<u32>,
) -> RouteGeometryMetrics {
    let geometry_meters = edge_geometry_length_meters(points);
    let direct_meters = geo_distance_meters(from_location, to_location);
    route_geometry_metrics_from_distances(geometry_meters, direct_meters, duration_min)
}

pub(super) fn route_geometry_metrics_from_distances(
    geometry_meters: f64,
    direct_meters: f64,
    duration_min: Option<u32>,
) -> RouteGeometryMetrics {
    let detour_ratio_x100 =
        (direct_meters >= 1.0).then(|| ((geometry_meters / direct_meters) * 100.0).round() as u32);
    let implied_speed_kmh =
        duration_min
            .filter(|duration_min| *duration_min > 0)
            .map(|duration_min| {
                ((geometry_meters / 1_000.0) / (duration_min as f64 / 60.0)).round() as u32
            });

    RouteGeometryMetrics {
        geometry_meters,
        direct_meters,
        detour_ratio_x100,
        implied_speed_kmh,
    }
}

pub(super) fn route_geometry_anomaly_type(
    geometry: &EdgeGeometryRecord,
    edge: Option<&aetrain_domain::TravelEdge>,
    metrics: &RouteGeometryMetrics,
) -> Option<String> {
    if geometry
        .provenance
        .iter()
        .any(|entry| entry == INVALID_RAILWAY_GEOMETRY_REJECTED_PROVENANCE)
    {
        return Some("rejected_invalid_railway_geometry".to_string());
    }
    if geometry
        .provenance
        .iter()
        .any(|entry| entry == INVALID_GTFS_SHAPE_GEOMETRY_REJECTED_PROVENANCE)
    {
        return Some("rejected_invalid_gtfs_shape_geometry".to_string());
    }

    if is_railway_layer_geometry_source(&geometry.source)
        && !route_geometry_distance_metrics_are_plausible(
            metrics.geometry_meters,
            metrics.direct_meters,
        )
    {
        return Some("railway_geometry_detour".to_string());
    }

    if edge.is_some() && route_geometry_speed_is_physically_impossible(metrics) {
        return Some("impossible_geometry_speed".to_string());
    }

    if geometry.source == EdgeGeometrySource::StraightLineFallback {
        return Some("straight_line_fallback".to_string());
    }

    None
}

pub(super) fn route_geometry_speed_is_physically_impossible(
    metrics: &RouteGeometryMetrics,
) -> bool {
    metrics.implied_speed_kmh.is_some_and(|speed| speed > 380)
}

pub(super) fn infer_home_country_codes_from_provenance(
    provenance: &[String],
) -> BTreeSet<&'static str> {
    let mut countries = BTreeSet::new();
    for entry in provenance {
        if entry.starts_with("sncf-fr-gtfs:") {
            countries.insert("FR");
        }
        if entry.starts_with("ch-gtfs:") {
            countries.insert("CH");
        }
        if entry.starts_with("de-delfi-gtfs:") {
            countries.insert("DE");
        }
        if entry.starts_with("be-sncb-gtfs:") {
            countries.insert("BE");
        }
        if entry.starts_with("nl-ovapi-gtfs:") {
            countries.insert("NL");
        }
        if entry.starts_with("es-renfe-mainline-gtfs:")
            || entry.starts_with("es-renfe-cercanias-gtfs:")
        {
            countries.insert("ES");
        }
        if entry.starts_with("at-oebb-gtfs:") {
            countries.insert("AT");
        }
    }
    countries
}

pub(super) fn infer_home_country_codes_label_from_provenance(
    provenance: &[String],
) -> Option<String> {
    let countries = infer_home_country_codes_from_provenance(provenance);
    if countries.is_empty() {
        return None;
    }

    Some(countries.into_iter().collect::<Vec<_>>().join("+"))
}

pub(super) fn provenance_has_home_country(provenance: &[String], country_code: &str) -> bool {
    infer_home_country_codes_from_provenance(provenance)
        .iter()
        .any(|home_country_code| home_country_code.eq_ignore_ascii_case(country_code))
}

pub(super) fn is_foreign_domestic_feed_leakage_from_provenance(
    provenance: &[String],
    from_country_code: &str,
    to_country_code: &str,
) -> bool {
    if from_country_code != to_country_code || from_country_code == "ZZ" {
        return false;
    }

    let home_country_codes = infer_home_country_codes_from_provenance(provenance);
    !home_country_codes.is_empty()
        && !home_country_codes
            .iter()
            .any(|home_country_code| home_country_code.eq_ignore_ascii_case(from_country_code))
}

pub(super) fn is_foreign_cross_border_feed_leakage_from_provenance(
    provenance: &[String],
    from_country_code: &str,
    to_country_code: &str,
) -> bool {
    if from_country_code == "ZZ"
        || to_country_code == "ZZ"
        || from_country_code.eq_ignore_ascii_case(to_country_code)
    {
        return false;
    }

    let home_country_codes = infer_home_country_codes_from_provenance(provenance);
    !home_country_codes.is_empty()
        && !home_country_codes.iter().any(|home_country_code| {
            home_country_code.eq_ignore_ascii_case(from_country_code)
                || home_country_code.eq_ignore_ascii_case(to_country_code)
        })
}

pub(super) fn classify_geometry_resolution_status(
    from_country_code: &str,
    to_country_code: &str,
    geometry_source: &EdgeGeometrySource,
    provenance: &[String],
    anomaly_type: Option<&str>,
) -> &'static str {
    match anomaly_type {
        Some("rejected_invalid_railway_geometry") => return "rejected_rail_authority",
        Some("rejected_invalid_gtfs_shape_geometry") => return "rejected_shape_plausibility",
        Some("railway_geometry_detour") => return "railway_geometry_detour",
        Some("impossible_geometry_speed") => {
            return if *geometry_source == EdgeGeometrySource::GtfsShapeSegment {
                "rejected_shape_plausibility"
            } else {
                "impossible_edge_speed"
            };
        }
        _ => {}
    }

    if *geometry_source != EdgeGeometrySource::StraightLineFallback {
        return "resolved";
    }

    let home_country_codes = infer_home_country_codes_from_provenance(provenance);
    if home_country_codes.is_empty() {
        return "unclassified_straight_line";
    };

    if from_country_code == to_country_code {
        if is_foreign_domestic_feed_leakage_from_provenance(
            provenance,
            from_country_code,
            to_country_code,
        ) {
            return "foreign_domestic_leakage";
        }
        if provenance_has_home_country(provenance, from_country_code) {
            return "missing_domestic_authority";
        }
        return "foreign_domestic_leakage";
    }

    if provenance_has_home_country(provenance, from_country_code)
        || provenance_has_home_country(provenance, to_country_code)
    {
        return "cross_border_unresolved";
    }

    if is_foreign_cross_border_feed_leakage_from_provenance(
        provenance,
        from_country_code,
        to_country_code,
    ) {
        return "foreign_cross_border_leakage";
    }

    "foreign_cross_border_leakage"
}

pub(super) fn edge_geometry_length_meters(points: &[PolylinePointE5]) -> f64 {
    points
        .windows(2)
        .map(|window| {
            geo_distance_meters(
                polyline_point_to_geo(&window[0]),
                polyline_point_to_geo(&window[1]),
            )
        })
        .sum()
}

pub(super) fn polyline_point_to_geo(point: &PolylinePointE5) -> GeoPoint {
    crate::geo::derived_point(
        point.lat_e5 as f64 / 100_000.0,
        point.lon_e5 as f64 / 100_000.0,
    )
}

pub(super) fn meters_to_km_u32(meters: f64) -> u32 {
    (meters / 1_000.0).round().clamp(0.0, u32::MAX as f64) as u32
}

pub(super) fn route_geometry_distance_metrics_are_plausible(
    geometry_meters: f64,
    direct_meters: f64,
) -> bool {
    if direct_meters < 1.0 {
        return geometry_meters <= 1_000.0;
    }
    geometry_meters <= max_plausible_route_geometry_meters(direct_meters)
}

pub(super) fn max_plausible_route_geometry_meters(direct_meters: f64) -> f64 {
    if direct_meters < 1_000.0 {
        return direct_meters + 20_000.0;
    }
    if direct_meters < 30_000.0 {
        return (direct_meters * 6.0).max(direct_meters + 5_000.0);
    }
    if direct_meters < 100_000.0 {
        return direct_meters * 4.0;
    }
    if direct_meters < 300_000.0 {
        return direct_meters * 3.0;
    }
    direct_meters * 2.5
}

pub(super) fn is_railway_layer_geometry_source(source: &EdgeGeometrySource) -> bool {
    matches!(
        source,
        EdgeGeometrySource::InfrastructureGraphFallback
            | EdgeGeometrySource::OsmGraphFallbackPlanned
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_dataset::EdgeGeometrySource;

    #[test]
    fn infer_home_country_codes_from_provenance_covers_known_feeds() {
        assert_eq!(
            infer_home_country_codes_from_provenance(&["be-sncb-gtfs:R1".to_string()]),
            BTreeSet::from(["BE"])
        );
        assert_eq!(
            infer_home_country_codes_from_provenance(&[
                "nl-ovapi-gtfs:R1".to_string(),
                "sncf-fr-gtfs:R2".to_string(),
            ]),
            BTreeSet::from(["FR", "NL"])
        );
    }

    #[test]
    fn geometry_resolution_status_classifies_straight_line_cases() {
        assert_eq!(
            classify_geometry_resolution_status(
                "CH",
                "CH",
                &EdgeGeometrySource::StraightLineFallback,
                &["ch-gtfs:91-1-D-j26-1".to_string()],
                Some("straight_line_fallback"),
            ),
            "missing_domestic_authority"
        );
        assert_eq!(
            classify_geometry_resolution_status(
                "DE",
                "DE",
                &EdgeGeometrySource::StraightLineFallback,
                &["ch-gtfs:91-50-C-j26-1".to_string()],
                Some("straight_line_fallback"),
            ),
            "foreign_domestic_leakage"
        );
        assert_eq!(
            classify_geometry_resolution_status(
                "FR",
                "FR",
                &EdgeGeometrySource::StraightLineFallback,
                &[
                    "ch-gtfs:91-50-C-j26-1".to_string(),
                    "sncf-fr-gtfs:OCESN87118158".to_string(),
                ],
                Some("straight_line_fallback"),
            ),
            "missing_domestic_authority"
        );
        assert_eq!(
            classify_geometry_resolution_status(
                "CH",
                "DE",
                &EdgeGeometrySource::StraightLineFallback,
                &["ch-gtfs:91-72-G-j26-1".to_string()],
                Some("straight_line_fallback"),
            ),
            "cross_border_unresolved"
        );
        assert_eq!(
            classify_geometry_resolution_status(
                "NL",
                "DE",
                &EdgeGeometrySource::StraightLineFallback,
                &["ch-gtfs:91-66-Y-j26-1".to_string()],
                Some("straight_line_fallback"),
            ),
            "foreign_cross_border_leakage"
        );
    }

    #[test]
    fn geometry_resolution_status_classifies_rejected_gtfs_shape() {
        assert_eq!(
            classify_geometry_resolution_status(
                "ES",
                "ES",
                &EdgeGeometrySource::StraightLineFallback,
                &[
                    "es-renfe-mainline-gtfs:test".to_string(),
                    INVALID_GTFS_SHAPE_GEOMETRY_REJECTED_PROVENANCE.to_string(),
                ],
                Some("rejected_invalid_gtfs_shape_geometry"),
            ),
            "rejected_shape_plausibility"
        );
    }
}

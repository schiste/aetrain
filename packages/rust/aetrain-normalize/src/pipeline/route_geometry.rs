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

    let coverage = FeedCityCoverage::from_edges(edges, cities);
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
                    from_city,
                    to_city,
                    &geometry.source,
                    &geometry.provenance,
                    None,
                    &coverage,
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
    let coverage = FeedCityCoverage::from_edges(edges, cities);

    edge_geometries
        .geometries
        .iter()
        .filter_map(|geometry| {
            let from_city = cities_by_id.get(&geometry.from_city_id)?;
            let to_city = cities_by_id.get(&geometry.to_city_id)?;
            let edge =
                edge_by_id.get(&(geometry.from_city_id.clone(), geometry.to_city_id.clone()));
            let metrics = edge_geometry_metrics(
                geometry,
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
                    from_city,
                    to_city,
                    &geometry.source,
                    &geometry.provenance,
                    Some(anomaly_type.as_str()),
                    &coverage,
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

/// Metrics of an edge geometry for plausibility checks and anomaly reports.
///
/// A drawn geometry (railway path or feed shape) runs between the two
/// stations of the hop it was built for: its first and last points are those
/// stations. Its detour is therefore measured against the straight distance
/// between its own endpoints, exactly as the per-target geometry check did,
/// rather than against the aggregate city locations, which can be kilometres
/// away from the stations (merged or misplaced city points made real
/// Trondheim-Vikhammer and Montbovon-Chateau-d'Oex track look like 6x-8x
/// detours). Straight lines are measured between the city locations.
pub(super) fn edge_geometry_metrics(
    geometry: &EdgeGeometryRecord,
    from_city_location: GeoPoint,
    to_city_location: GeoPoint,
    duration_min: Option<u32>,
) -> RouteGeometryMetrics {
    let (from_location, to_location) =
        edge_geometry_endpoints(geometry).unwrap_or((from_city_location, to_city_location));
    route_geometry_metrics(&geometry.points, from_location, to_location, duration_min)
}

fn edge_geometry_endpoints(geometry: &EdgeGeometryRecord) -> Option<(GeoPoint, GeoPoint)> {
    if geometry.source == EdgeGeometrySource::StraightLineFallback || geometry.points.len() < 2 {
        return None;
    }
    Some((
        polyline_point_to_geo(geometry.points.first()?),
        polyline_point_to_geo(geometry.points.last()?),
    ))
}

/// Whether a drawn edge geometry passes the aggregate railway plausibility
/// check for the edge's duration: plausible detour between its stations and
/// no physically impossible implied speed.
pub(super) fn edge_geometry_is_plausible_for_duration(
    geometry: &EdgeGeometryRecord,
    from_city_location: GeoPoint,
    to_city_location: GeoPoint,
    duration_min: Option<u32>,
) -> bool {
    let metrics =
        edge_geometry_metrics(geometry, from_city_location, to_city_location, duration_min);
    route_geometry_distance_metrics_are_plausible(metrics.geometry_meters, metrics.direct_meters)
        && !route_geometry_speed_is_physically_impossible(&metrics)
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

    // After the detour and speed checks, which name a more specific defect.
    if edge_geometry_is_degenerate_drawn(geometry) {
        return Some(DEGENERATE_ROUTE_GEOMETRY_ANOMALY.to_string());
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

/// Home country of every timetable feed the manifests know about, keyed by
/// source id (the prefix of a `source_id:route_id` provenance entry). A test
/// checks this table against `data/manifests/europe.gtfs.sources.toml`, so a
/// new feed cannot silently be treated as "unknown scope" by the leakage rules.
pub(super) const FEED_HOME_COUNTRY_CODES: &[(&str, &str)] = &[
    ("at-oebb-gtfs", "AT"),
    ("be-sncb-gtfs", "BE"),
    ("ch-gtfs", "CH"),
    ("cz-cisjr-netex-gvd", "CZ"),
    ("de-delfi-gtfs", "DE"),
    ("dk-rejseplanen-gtfs", "DK"),
    ("ee-elron-gtfs", "EE"),
    ("ee-peatus-gtfs", "EE"),
    ("es-renfe-cercanias-gtfs", "ES"),
    ("es-renfe-mainline-gtfs", "ES"),
    ("fi-digitraffic-gtfs", "FI"),
    ("gb-rdm-timetable-cif", "GB"),
    ("gb-transit-gtfs", "GB"),
    ("hr-hzpp-gtfs", "HR"),
    ("ie-nta-irish-rail-gtfs", "IE"),
    ("it-trenord-gtfs", "IT"),
    ("lt-ltsa-gtfs", "LT"),
    ("lu-atp-gtfs", "LU"),
    ("lv-vivi-gtfs", "LV"),
    ("nl-ovapi-gtfs", "NL"),
    ("no-entur-netex", "NO"),
    ("pl-polish-trains-gtfs", "PL"),
    ("pt-cp-gtfs", "PT"),
    ("ro-railway-gtfs", "RO"),
    ("se-trafiklab-gtfs", "SE"),
    ("sncf-fr-gtfs", "FR"),
    // Preview timetables are subject to the same cross-border checks.
    ("gb-eurostar-gtfs", "GB"),
    ("am-railway-gtfs", "AM"),
    ("ba-zfbih-gtfs", "BA"),
    ("bg-bdz-gtfs", "BG"),
    ("cz-czptt-gtfs", "CZ"),
    ("ge-railway-gtfs", "GE"),
    ("gr-hellenic-gtfs", "GR"),
    ("hu-mav-gtfs", "HU"),
    ("it-trenitalia-gtfs", "IT"),
    ("lt-ltg-gtfs", "LT"),
    ("md-cfm-gtfs", "MD"),
    ("me-zpcg-gtfs", "ME"),
    ("mk-railway-gtfs", "MK"),
    ("rs-srbijavoz-gtfs", "RS"),
    ("se-mdb-gtfs", "SE"),
    ("sk-zsr-gtfs", "SK"),
    ("si-ijpp-gtfs", "SI"),
    ("tr-tcdd-gtfs", "TR"),
    ("ua-uz-gtfs", "UA"),
    ("xk-trainkos-gtfs", "XK"),
];

pub(super) fn feed_home_country_code(source_id: &str) -> Option<&'static str> {
    FEED_HOME_COUNTRY_CODES
        .iter()
        .find(|(feed_source_id, _)| *feed_source_id == source_id)
        .map(|(_, country_code)| *country_code)
}

pub(super) fn infer_home_country_codes_from_provenance(
    provenance: &[String],
) -> BTreeSet<&'static str> {
    provenance
        .iter()
        .filter_map(|entry| entry.split_once(':'))
        .filter_map(|(source_id, _)| feed_home_country_code(source_id))
        .collect()
}

/// Which cities the build's own-country feeds actually serve: for every city,
/// the home countries of the feeds that have an edge touching it *as a feed of
/// one of that edge's own countries* (a domestic hop, or a feed's own border
/// hop). A foreign feed's hop is only deferred to the feeds of its endpoint
/// countries (the leakage rules) when those feeds really serve both endpoints:
///
/// - a country without its own feed in the build (PL, IT, CZ, GB ... in
///   `europe-validated`) has no served city, so a foreign feed's services
///   there are the only evidence and are kept;
/// - a stop that the domestic feed does not serve (a station only foreign
///   trains call at, or a stop the domestic feed maps to another city) would
///   otherwise lose every edge: its hops are kept too.
///
/// Edges of a feed that is foreign to both endpoints never count, so the
/// coverage is the same before and after the leakage rules remove them (the
/// audit and the quality gates recompute it from the published edges).
#[derive(Clone, Debug, Default)]
pub(super) struct FeedCityCoverage {
    own_feed_countries_by_city: BTreeMap<aetrain_domain::CityId, BTreeSet<&'static str>>,
}

impl FeedCityCoverage {
    pub(super) fn from_edges(edges: &[aetrain_domain::TravelEdge], cities: &[City]) -> Self {
        let country_by_city = cities
            .iter()
            .map(|city| (&city.city_id, city.country_code.as_str()))
            .collect::<BTreeMap<_, _>>();
        let mut own_feed_countries_by_city =
            BTreeMap::<aetrain_domain::CityId, BTreeSet<&'static str>>::new();
        for edge in edges {
            let (Some(from_country), Some(to_country)) = (
                country_by_city.get(&edge.from_city_id),
                country_by_city.get(&edge.to_city_id),
            ) else {
                continue;
            };
            let own_homes = infer_home_country_codes_from_provenance(&edge.provenance)
                .into_iter()
                .filter(|home| {
                    home.eq_ignore_ascii_case(from_country) || home.eq_ignore_ascii_case(to_country)
                })
                .collect::<Vec<_>>();
            if own_homes.is_empty() {
                continue;
            }
            for city_id in [&edge.from_city_id, &edge.to_city_id] {
                own_feed_countries_by_city
                    .entry(city_id.clone())
                    .or_default()
                    .extend(own_homes.iter().copied());
            }
        }
        Self {
            own_feed_countries_by_city,
        }
    }

    /// True when a feed of one of `country_codes` serves `city_id`.
    pub(super) fn city_is_served_by_any(
        &self,
        city_id: &aetrain_domain::CityId,
        country_codes: &[&str],
    ) -> bool {
        self.own_feed_countries_by_city
            .get(city_id)
            .is_some_and(|homes| {
                homes.iter().any(|home| {
                    country_codes
                        .iter()
                        .any(|country_code| home.eq_ignore_ascii_case(country_code))
                })
            })
    }
}

/// A hop of a feed foreign to both endpoint countries, while the feeds of the
/// endpoint countries serve both endpoint cities: the hop is left to those
/// feeds (see [`FeedCityCoverage`]).
fn is_deferred_foreign_feed_hop(
    provenance: &[String],
    from_city: &City,
    to_city: &City,
    coverage: &FeedCityCoverage,
) -> bool {
    let from_country_code = from_city.country_code.as_str();
    let to_country_code = to_city.country_code.as_str();
    if from_country_code == "ZZ" || to_country_code == "ZZ" {
        return false;
    }
    let home_country_codes = infer_home_country_codes_from_provenance(provenance);
    if home_country_codes.is_empty()
        || home_country_codes.iter().any(|home_country_code| {
            home_country_code.eq_ignore_ascii_case(from_country_code)
                || home_country_code.eq_ignore_ascii_case(to_country_code)
        })
    {
        return false;
    }
    let endpoint_countries = [from_country_code, to_country_code];
    coverage.city_is_served_by_any(&from_city.city_id, &endpoint_countries)
        && coverage.city_is_served_by_any(&to_city.city_id, &endpoint_countries)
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
    from_city: &City,
    to_city: &City,
    coverage: &FeedCityCoverage,
) -> bool {
    from_city.country_code == to_city.country_code
        && is_deferred_foreign_feed_hop(provenance, from_city, to_city, coverage)
}

pub(super) fn is_foreign_cross_border_feed_leakage_from_provenance(
    provenance: &[String],
    from_city: &City,
    to_city: &City,
    coverage: &FeedCityCoverage,
) -> bool {
    !from_city
        .country_code
        .eq_ignore_ascii_case(&to_city.country_code)
        && is_deferred_foreign_feed_hop(provenance, from_city, to_city, coverage)
}

pub(super) fn classify_geometry_resolution_status(
    from_city: &City,
    to_city: &City,
    geometry_source: &EdgeGeometrySource,
    provenance: &[String],
    anomaly_type: Option<&str>,
    coverage: &FeedCityCoverage,
) -> &'static str {
    let from_country_code = from_city.country_code.as_str();
    let to_country_code = to_city.country_code.as_str();
    match anomaly_type {
        Some("rejected_invalid_railway_geometry") => return "rejected_rail_authority",
        Some("rejected_invalid_gtfs_shape_geometry") => return "rejected_shape_plausibility",
        Some("railway_geometry_detour") => return "railway_geometry_detour",
        Some(DEGENERATE_ROUTE_GEOMETRY_ANOMALY) => return DEGENERATE_ROUTE_GEOMETRY_ANOMALY,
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
        if provenance_has_home_country(provenance, from_country_code)
            || !is_foreign_domestic_feed_leakage_from_provenance(
                provenance, from_city, to_city, coverage,
            )
        {
            // Either the domestic feed itself, or the only feed serving these
            // stops (no domestic feed in this build, or one that does not
            // call there): the gap is the missing domestic geometry
            // authority, not leakage.
            return "missing_domestic_authority";
        }
        return "foreign_domestic_leakage";
    }

    if provenance_has_home_country(provenance, from_country_code)
        || provenance_has_home_country(provenance, to_country_code)
        || !is_foreign_cross_border_feed_leakage_from_provenance(
            provenance, from_city, to_city, coverage,
        )
    {
        return "cross_border_unresolved";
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

/// Whether an e5 polyline is too sparse for its length to follow real track
/// (see [`crate::geo::polyline_segments_are_degenerate`]).
pub(super) fn e5_polyline_is_degenerate(points: &[PolylinePointE5]) -> bool {
    crate::geo::polyline_segments_are_degenerate(points.windows(2).map(|window| {
        geo_distance_meters(
            polyline_point_to_geo(&window[0]),
            polyline_point_to_geo(&window[1]),
        )
    }))
}

/// Whether a stored edge geometry claims to be drawn (feed shape or railway
/// path) while its polyline is degenerate. Honest straight-line fallbacks are
/// not counted: they are reported by the straight-line gates.
pub(super) fn edge_geometry_is_degenerate_drawn(geometry: &EdgeGeometryRecord) -> bool {
    geometry.source != EdgeGeometrySource::StraightLineFallback
        && e5_polyline_is_degenerate(&geometry.points)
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

    fn city(id: &str, country_code: &str) -> City {
        City {
            city_id: aetrain_domain::CityId::new(id).expect("valid city id"),
            slug: id.to_string(),
            display_name: id.to_string(),
            country_code: country_code.to_string(),
            location: crate::test_util::point(48.0, 8.0),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        }
    }

    fn edge(from: &City, to: &City, provenance: &str) -> aetrain_domain::TravelEdge {
        let mut edge =
            crate::pipeline::test_support::test_edge(from.city_id.as_str(), to.city_id.as_str());
        edge.provenance = vec![provenance.to_string()];
        edge
    }

    fn straight_line_status(
        from: &City,
        to: &City,
        provenance: &[&str],
        coverage: &FeedCityCoverage,
    ) -> &'static str {
        classify_geometry_resolution_status(
            from,
            to,
            &EdgeGeometrySource::StraightLineFallback,
            &provenance
                .iter()
                .map(|entry| entry.to_string())
                .collect::<Vec<_>>(),
            Some("straight_line_fallback"),
            coverage,
        )
    }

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
        let bern = city("bern-ch", "CH");
        let thun = city("thun-ch", "CH");
        let freiburg = city("freiburg-de", "DE");
        let offenburg = city("offenburg-de", "DE");
        let nogent = city("nogent-fr", "FR");
        let romilly = city("romilly-fr", "FR");
        let venlo = city("venlo-nl", "NL");
        let cities = vec![
            bern.clone(),
            thun.clone(),
            freiburg.clone(),
            offenburg.clone(),
            nogent.clone(),
            romilly.clone(),
            venlo.clone(),
        ];
        let edges = vec![
            edge(&bern, &thun, "ch-gtfs:IC"),
            edge(&bern, &freiburg, "ch-gtfs:EC"),
            edge(&freiburg, &offenburg, "de-delfi-gtfs:RE"),
            edge(&nogent, &romilly, "sncf-fr-gtfs:TER"),
            edge(&venlo, &offenburg, "nl-ovapi-gtfs:IC"),
        ];
        let coverage = FeedCityCoverage::from_edges(&edges, &cities);
        assert_eq!(
            straight_line_status(&bern, &thun, &["ch-gtfs:91-1-D-j26-1"], &coverage),
            "missing_domestic_authority"
        );
        assert_eq!(
            straight_line_status(&freiburg, &offenburg, &["ch-gtfs:91-50-C-j26-1"], &coverage),
            "foreign_domestic_leakage"
        );
        assert_eq!(
            straight_line_status(
                &nogent,
                &romilly,
                &["ch-gtfs:91-50-C-j26-1", "sncf-fr-gtfs:OCESN87118158"],
                &coverage
            ),
            "missing_domestic_authority"
        );
        assert_eq!(
            straight_line_status(&bern, &freiburg, &["ch-gtfs:91-72-G-j26-1"], &coverage),
            "cross_border_unresolved"
        );
        assert_eq!(
            straight_line_status(&venlo, &offenburg, &["ch-gtfs:91-66-Y-j26-1"], &coverage),
            "foreign_cross_border_leakage"
        );
    }

    #[test]
    fn foreign_feed_in_country_without_domestic_feed_is_not_leakage() {
        // DELFI runs the EC Berlin - Warszawa through Poland; no Polish feed is
        // in the build, so its Polish hops are the only evidence and are kept.
        let poznan = city("poznan-pl", "PL");
        let warszawa = city("warszawa-pl", "PL");
        let praha = city("praha-cz", "CZ");
        let freiburg = city("freiburg-de", "DE");
        let offenburg = city("offenburg-de", "DE");
        let chiasso = city("chiasso-ch", "CH");
        let como = city("como-it", "IT");
        let cities = vec![
            poznan.clone(),
            warszawa.clone(),
            praha.clone(),
            freiburg.clone(),
            offenburg.clone(),
            chiasso.clone(),
            como.clone(),
        ];
        let edges = vec![
            edge(&freiburg, &offenburg, "de-delfi-gtfs:RE"),
            edge(&chiasso, &como, "ch-gtfs:S10"),
        ];
        let coverage = FeedCityCoverage::from_edges(&edges, &cities);
        let delfi = ["de-delfi-gtfs:EC45".to_string()];
        assert!(!is_foreign_domestic_feed_leakage_from_provenance(
            &delfi, &poznan, &warszawa, &coverage
        ));
        assert!(is_foreign_domestic_feed_leakage_from_provenance(
            &["ch-gtfs:R1".to_string()],
            &freiburg,
            &offenburg,
            &coverage
        ));
        // A third-country border hop is kept unless the feeds of the two
        // endpoint countries serve both stops: the CH feed runs Chiasso - Como
        // itself, so DELFI's EC hop is left to it.
        assert!(!is_foreign_cross_border_feed_leakage_from_provenance(
            &delfi, &poznan, &praha, &coverage
        ));
        assert!(is_foreign_cross_border_feed_leakage_from_provenance(
            &["de-delfi-gtfs:EC".to_string()],
            &chiasso,
            &como,
            &coverage
        ));
        assert_eq!(
            straight_line_status(&poznan, &warszawa, &["de-delfi-gtfs:EC45"], &coverage),
            "missing_domestic_authority"
        );
        assert_eq!(
            straight_line_status(&poznan, &praha, &["de-delfi-gtfs:EC45"], &coverage),
            "cross_border_unresolved"
        );
    }

    #[test]
    fn foreign_feed_hop_to_a_stop_the_domestic_feed_does_not_serve_is_kept() {
        // SBB runs Basel Bad Bf - Lahr (Schwarzw) with its own stop identity;
        // DELFI serves Basel Bad Bf but maps nothing to that Lahr city, so the
        // SBB hop is the only edge that reaches it.
        let basel_bad = city("basel-bad-de", "DE");
        let freiburg = city("freiburg-de", "DE");
        let lahr = city("lahr-schwarzw-de", "DE");
        let cities = vec![basel_bad.clone(), freiburg.clone(), lahr.clone()];
        let ch_hop = ["ch-gtfs:EC".to_string()];
        let mut edges = vec![
            edge(&basel_bad, &freiburg, "de-delfi-gtfs:RE"),
            edge(&basel_bad, &lahr, "ch-gtfs:EC"),
        ];
        let coverage = FeedCityCoverage::from_edges(&edges, &cities);
        assert!(!is_foreign_domestic_feed_leakage_from_provenance(
            &ch_hop, &basel_bad, &lahr, &coverage
        ));
        assert!(is_foreign_domestic_feed_leakage_from_provenance(
            &ch_hop, &basel_bad, &freiburg, &coverage
        ));
        assert_eq!(
            straight_line_status(&basel_bad, &lahr, &["ch-gtfs:EC"], &coverage),
            "missing_domestic_authority"
        );
        // As soon as DELFI serves Lahr, the hop is left to DELFI again.
        edges.push(edge(&freiburg, &lahr, "de-delfi-gtfs:RE"));
        let coverage = FeedCityCoverage::from_edges(&edges, &cities);
        assert!(is_foreign_domestic_feed_leakage_from_provenance(
            &ch_hop, &basel_bad, &lahr, &coverage
        ));
    }

    #[test]
    fn foreign_feed_border_hop_to_an_uncovered_country_is_kept() {
        // Eurostar Bruxelles - London is only in the Dutch feed: SNCB serves
        // Bruxelles, but no feed of the two endpoint countries serves London.
        let bruxelles = city("bruxelles-be", "BE");
        let antwerpen = city("antwerpen-be", "BE");
        let london = city("london-gb", "GB");
        let cities = vec![bruxelles.clone(), antwerpen.clone(), london.clone()];
        let edges = vec![
            edge(&bruxelles, &antwerpen, "be-sncb-gtfs:IC"),
            edge(&bruxelles, &london, "nl-ovapi-gtfs:EST"),
        ];
        let coverage = FeedCityCoverage::from_edges(&edges, &cities);
        assert!(!is_foreign_cross_border_feed_leakage_from_provenance(
            &["nl-ovapi-gtfs:EST".to_string()],
            &bruxelles,
            &london,
            &coverage
        ));
        // A feed foreign to both endpoints of an edge never counts as serving
        // them, so the coverage does not change when leakage is removed.
        assert!(!coverage.city_is_served_by_any(&london.city_id, &["BE", "GB", "NL"]));
        assert!(coverage.city_is_served_by_any(&bruxelles.city_id, &["BE"]));
    }

    #[test]
    fn feed_home_country_table_covers_every_timetable_source_in_the_manifest() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../data/manifests/europe.gtfs.sources.toml");
        let manifest = crate::SourceManifest::load(&path).expect("europe manifest loads");
        let mut checked = 0;
        for source in &manifest.sources {
            if source.kind == crate::SourceKind::Supplementary
                || source.role.as_deref() == Some(CITY_ENRICHMENT_SOURCE_ROLE)
            {
                continue;
            }
            assert_eq!(
                feed_home_country_code(&source.id),
                Some(source.country_code.as_str()),
                "FEED_HOME_COUNTRY_CODES must map timetable source {} to {}",
                source.id,
                source.country_code
            );
            checked += 1;
        }
        assert!(
            checked >= 20,
            "expected the Europe timetable feeds, got {checked}"
        );
        assert_eq!(
            infer_home_country_codes_from_provenance(&[
                "lu-atp-gtfs:R1".to_string(),
                "geometry:composite:x".to_string(),
            ]),
            BTreeSet::from(["LU"])
        );
    }

    #[test]
    fn geometry_resolution_status_classifies_rejected_gtfs_shape() {
        assert_eq!(
            classify_geometry_resolution_status(
                &city("madrid-es", "ES"),
                &city("leon-es", "ES"),
                &EdgeGeometrySource::StraightLineFallback,
                &[
                    "es-renfe-mainline-gtfs:test".to_string(),
                    INVALID_GTFS_SHAPE_GEOMETRY_REJECTED_PROVENANCE.to_string(),
                ],
                Some("rejected_invalid_gtfs_shape_geometry"),
                &FeedCityCoverage::default(),
            ),
            "rejected_shape_plausibility"
        );
    }
}

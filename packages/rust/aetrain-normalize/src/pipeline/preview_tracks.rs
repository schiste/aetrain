//! Optional, local-only map matching. Never alter the canonical timetable,
//! provenance or release quality reports during a trial.
use super::*;

#[derive(Deserialize)]
struct TrackLayer {
    countries: Vec<String>,
    files: Vec<PathBuf>,
}

pub(super) fn has_bend(points: &[PolylinePointE5]) -> bool {
    if points.len() < 3 {
        return false;
    }
    let a = &points[0];
    let b = &points[points.len() - 1];
    let dx = i64::from(b.lon_e5) - i64::from(a.lon_e5);
    let dy = i64::from(b.lat_e5) - i64::from(a.lat_e5);
    points[1..points.len() - 1].iter().any(|p| {
        dx * (i64::from(p.lat_e5) - i64::from(a.lat_e5))
            != dy * (i64::from(p.lon_e5) - i64::from(a.lon_e5))
    })
}

pub(super) fn drawable(g: &EdgeGeometryRecord) -> bool {
    g.source != EdgeGeometrySource::StraightLineFallback
        && has_bend(&g.points)
        && !edge_geometry_is_degenerate_drawn(g)
}

pub(super) fn match_tracks(
    config: &Path,
    flat: &Path,
    artifact: &mut EdgeGeometryArtifact,
) -> Result<()> {
    let layers: Vec<TrackLayer> = read_json(config)?;
    let cities: Vec<WebDebugCityRecord> = read_json(&flat.join("cities.json"))?;
    let cities = cities
        .into_iter()
        .map(|c| (c.city_id.clone(), c))
        .collect::<HashMap<_, _>>();
    let edges: Vec<aetrain_domain::TravelEdge> = read_json(&flat.join("edges.json"))?;
    let durations = edges
        .into_iter()
        .map(|e| ((e.from_city_id, e.to_city_id), e.duration_min))
        .collect::<HashMap<_, _>>();
    let mut pending = artifact
        .geometries
        .iter_mut()
        .filter(|g| !drawable(g))
        .collect::<Vec<_>>();
    let endpoints = rail_endpoints(flat, &durations)?;
    for layer in layers {
        let eligible = |g: &EdgeGeometryRecord| {
            if layer.files.len() > 1
                && cities[&g.from_city_id].country_code == cities[&g.to_city_id].country_code
            {
                return false;
            }
            layer
                .countries
                .contains(&cities[&g.from_city_id].country_code)
                && layer
                    .countries
                    .contains(&cities[&g.to_city_id].country_code)
        };
        if !pending.iter().any(|g| eligible(g)) || layer.files.is_empty() {
            continue;
        }
        let mut networks = Vec::new();
        for path in &layer.files {
            networks.push(if path.extension().is_some_and(|s| s == "geojson") {
                RailGeometryNetwork::load_track_geojson(path, false)?
            } else {
                RailGeometryNetwork::from_artifact(read_json(path)?)?
            });
        }
        let network = if networks.len() == 1 {
            networks.remove(0)
        } else {
            RailGeometryNetwork::merge_tracks(&networks.iter().collect::<Vec<_>>(), false)
        };
        drop(networks);
        let mut route = network.track_router();
        let before = pending.len();
        pending.retain_mut(|g| {
            if !eligible(g) {
                return true;
            }
            let pair = (g.from_city_id.clone(), g.to_city_id.clone());
            let (a, b) = endpoints.get(&pair).copied().unwrap_or_else(|| {
                (
                    cities[&g.from_city_id].location,
                    cities[&g.to_city_id].location,
                )
            });
            let Some(path) = route(a, b) else { return true };
            let points = path
                .into_iter()
                .map(scale_geo_point_e5_for_pipeline)
                .collect::<Vec<_>>();
            let minutes = durations.get(&pair).copied();
            let metrics = route_geometry_metrics(&points, a, b, minutes);
            if !has_bend(&points)
                || e5_polyline_is_degenerate(&points)
                || !route_geometry_distance_metrics_are_plausible(
                    metrics.geometry_meters,
                    metrics.direct_meters,
                )
                || route_geometry_speed_is_physically_impossible(&metrics)
            {
                return true;
            }
            g.points = points;
            g.source = EdgeGeometrySource::InfrastructureGraphFallback;
            false
        });
        eprintln!(
            "{:?}: matched {} more directed shapes",
            layer.countries,
            before - pending.len()
        );
    }
    eprintln!("{} directed geometries still missing", pending.len());
    Ok(())
}

type Pair = (aetrain_domain::CityId, aetrain_domain::CityId);

// Pick stops actually served together, preferring the timetable closest
// to the stored edge duration. In large cities different services often
// depart from terminals kilometres apart.
fn rail_endpoints(
    flat: &Path,
    durations: &HashMap<Pair, u32>,
) -> Result<HashMap<Pair, (GeoPoint, GeoPoint)>> {
    #[derive(Deserialize)]
    struct Pattern {
        mode: ServicePatternMode,
        stops: Vec<Stop>,
    }
    #[derive(Deserialize)]
    struct Stop {
        city_id: Option<aetrain_domain::CityId>,
        lat_e5: i32,
        lon_e5: i32,
        arrival_seconds: Option<u32>,
        departure_seconds: Option<u32>,
    }
    let coords =
        |s: &Stop| crate::geo::derived_point(f64::from(s.lat_e5) / 1e5, f64::from(s.lon_e5) / 1e5);
    let mut by_origin = HashMap::new();
    for (pair, duration) in durations {
        by_origin
            .entry(&pair.0)
            .or_insert_with(HashMap::new)
            .insert(&pair.1, (pair, *duration));
    }
    let mut result = HashMap::new();
    let mut scores = HashMap::new();
    let manifest: ChunkedServicePatternManifest = read_json(&flat.join("services.manifest.json"))?;
    let mut loaded = 0;
    for chunk in manifest.chunks {
        let patterns: Vec<Pattern> = read_chunk(flat, &chunk.file, Some(chunk.pattern_count))?;
        loaded += patterns.len();
        for pattern in patterns {
            if pattern.mode != ServicePatternMode::Rail {
                continue;
            }
            // Express edges can skip many stops. Look up only city pairs
            // present in the graph and avoid allocating keys for other pairs.
            for (i, a) in pattern.stops.iter().enumerate() {
                let Some(from) = &a.city_id else { continue };
                let Some(destinations) = by_origin.get(from) else {
                    continue;
                };
                for b in &pattern.stops[i + 1..] {
                    let Some(to) = &b.city_id else { continue };
                    let Some((pair, duration)) = destinations.get(to).copied() else {
                        continue;
                    };
                    let score = a
                        .departure_seconds
                        .zip(b.arrival_seconds)
                        .map(|(start, end)| {
                            end.saturating_sub(start)
                                .abs_diff(duration.saturating_mul(60))
                        })
                        .unwrap_or(u32::MAX);
                    if scores.get(pair).is_some_and(|old| *old <= score) {
                        continue;
                    }
                    scores.insert(pair.clone(), score);
                    result.insert(pair.clone(), (coords(a), coords(b)));
                }
            }
        }
    }
    if loaded != manifest.total_pattern_count {
        bail!(
            "services manifest declares {} patterns but chunks contain {loaded}",
            manifest.total_pattern_count
        );
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn collinear_stops_are_not_shapes() {
        let point = |lat_e5, lon_e5| PolylinePointE5 { lat_e5, lon_e5 };
        assert!(!has_bend(&[point(1, 1), point(2, 2)]));
        assert!(!has_bend(&[point(1, 1), point(2, 2), point(3, 3)]));
        assert!(has_bend(&[point(1, 1), point(2, 1), point(3, 3)]));
    }
}

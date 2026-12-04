use super::*;

pub(super) fn build_city_rail_profile_artifact(
    cities: &[City],
    stations: &[aetrain_domain::Station],
    edge_geometries: &EdgeGeometryArtifact,
) -> PipelineCityRailProfileArtifact {
    let stations_by_id = stations
        .iter()
        .map(|station| (station.station_id.clone(), station))
        .collect::<BTreeMap<_, _>>();
    let mut endpoint_records_by_city_id = BTreeMap::<aetrain_domain::CityId, Vec<GeoPoint>>::new();
    for geometry in &edge_geometries.geometries {
        if let Some(first) = geometry.points.first() {
            endpoint_records_by_city_id
                .entry(geometry.from_city_id.clone())
                .or_default()
                .push(polyline_point_to_geo(first));
        }
        if let Some(last) = geometry.points.last() {
            endpoint_records_by_city_id
                .entry(geometry.to_city_id.clone())
                .or_default()
                .push(polyline_point_to_geo(last));
        }
    }

    PipelineCityRailProfileArtifact {
        profiles: cities
            .iter()
            .map(|city| {
                build_city_rail_profile(
                    city,
                    &stations_by_id,
                    endpoint_records_by_city_id
                        .get(&city.city_id)
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                )
            })
            .collect(),
    }
}

#[derive(Clone, Debug)]
pub(super) struct CityRailTerminalAccumulator {
    pub(super) station_id: Option<aetrain_domain::StationId>,
    pub(super) display_name: Option<String>,
    pub(super) station_location: Option<GeoPoint>,
    pub(super) weighted_lat_sum: f64,
    pub(super) weighted_lon_sum: f64,
    pub(super) edge_endpoint_use_count: u32,
}

pub(super) fn build_city_rail_profile(
    city: &City,
    stations_by_id: &BTreeMap<aetrain_domain::StationId, &aetrain_domain::Station>,
    endpoints: &[GeoPoint],
) -> PipelineCityRailProfileRecord {
    let city_stations = city
        .station_ids
        .iter()
        .filter_map(|station_id| stations_by_id.get(station_id).copied())
        .collect::<Vec<_>>();
    let mut accumulators = BTreeMap::<String, CityRailTerminalAccumulator>::new();

    for endpoint in endpoints {
        let matched_station = nearest_station_for_city_rail_endpoint(*endpoint, &city_stations);
        let key = matched_station
            .as_ref()
            .map(|station| station.station_id.to_string())
            .unwrap_or_else(|| {
                format!(
                    "endpoint:{:.5}:{:.5}",
                    (endpoint.lat() * 100_000.0).round() / 100_000.0,
                    (endpoint.lon() * 100_000.0).round() / 100_000.0
                )
            });
        let accumulator = accumulators
            .entry(key)
            .or_insert_with(|| CityRailTerminalAccumulator {
                station_id: matched_station
                    .as_ref()
                    .map(|station| station.station_id.clone()),
                display_name: matched_station
                    .as_ref()
                    .map(|station| station.display_name.clone()),
                station_location: matched_station.as_ref().map(|station| station.location),
                weighted_lat_sum: 0.0,
                weighted_lon_sum: 0.0,
                edge_endpoint_use_count: 0,
            });
        accumulator.weighted_lat_sum += endpoint.lat();
        accumulator.weighted_lon_sum += endpoint.lon();
        accumulator.edge_endpoint_use_count += 1;
    }

    if accumulators.is_empty() {
        for station in &city_stations {
            accumulators.insert(
                station.station_id.to_string(),
                CityRailTerminalAccumulator {
                    station_id: Some(station.station_id.clone()),
                    display_name: Some(station.display_name.clone()),
                    station_location: Some(station.location),
                    weighted_lat_sum: station.location.lat(),
                    weighted_lon_sum: station.location.lon(),
                    edge_endpoint_use_count: 0,
                },
            );
        }
    }

    let mut terminals = accumulators
        .into_values()
        .map(|accumulator| {
            let divisor = accumulator.edge_endpoint_use_count.max(1) as f64;
            let rail_location = crate::geo::derived_point(
                accumulator.weighted_lat_sum / divisor,
                accumulator.weighted_lon_sum / divisor,
            );
            let station_to_rail_distance_m = accumulator.station_location.map(|station_location| {
                geo_distance_meters(station_location, rail_location).round() as u32
            });
            PipelineCityRailTerminalAnchorRecord {
                station_id: accumulator.station_id,
                display_name: accumulator.display_name,
                station_location: accumulator.station_location,
                rail_location,
                station_to_rail_distance_m,
                edge_endpoint_use_count: accumulator.edge_endpoint_use_count,
            }
        })
        .collect::<Vec<_>>();
    terminals.sort_by(|left, right| {
        right
            .edge_endpoint_use_count
            .cmp(&left.edge_endpoint_use_count)
            .then_with(|| left.display_name.cmp(&right.display_name))
    });

    let terminal_spread_m = city_rail_terminal_spread_m(&terminals);
    let candidate_map_location = city_rail_profile_map_location(city.location, &terminals);
    let candidate_civic_to_map_distance_m =
        geo_distance_meters(city.location, candidate_map_location).round() as u32;
    let map_anchor_accepted = city_rail_profile_map_anchor_is_trusted(
        &terminals,
        terminal_spread_m,
        candidate_civic_to_map_distance_m,
    );
    let map_location = if map_anchor_accepted {
        candidate_map_location
    } else {
        city.location
    };
    let terminal_station_ids = terminals
        .iter()
        .filter_map(|terminal| terminal.station_id.clone())
        .collect::<Vec<_>>();
    let anchor_strategy = city_rail_anchor_strategy(
        &terminals,
        map_anchor_accepted,
        terminal_spread_m,
        candidate_civic_to_map_distance_m,
    );
    let confidence = city_rail_profile_confidence(&terminals, map_anchor_accepted);

    PipelineCityRailProfileRecord {
        city_id: city.city_id.clone(),
        map_location,
        anchor_strategy: anchor_strategy.to_string(),
        confidence: confidence.to_string(),
        terminal_count: terminals.len(),
        terminal_station_ids,
        terminal_spread_m,
        civic_to_map_distance_m: geo_distance_meters(city.location, map_location).round() as u32,
        terminals,
    }
}

pub(super) fn fallback_city_rail_profile(city: &City) -> PipelineCityRailProfileRecord {
    PipelineCityRailProfileRecord {
        city_id: city.city_id.clone(),
        map_location: city.location,
        anchor_strategy: "city_location".to_string(),
        confidence: "city_location_only".to_string(),
        terminal_count: 0,
        terminal_station_ids: Vec::new(),
        terminal_spread_m: 0,
        civic_to_map_distance_m: 0,
        terminals: Vec::new(),
    }
}

pub(super) fn nearest_station_for_city_rail_endpoint<'a>(
    endpoint: GeoPoint,
    stations: &'a [&aetrain_domain::Station],
) -> Option<&'a aetrain_domain::Station> {
    stations
        .iter()
        .filter_map(|station| {
            let distance_meters = geo_distance_meters(endpoint, station.location).round() as u32;
            (distance_meters <= CITY_RAIL_TERMINAL_MATCH_MAX_DISTANCE_METERS)
                .then_some((*station, distance_meters))
        })
        .min_by_key(|(_, distance_meters)| *distance_meters)
        .map(|(station, _)| station)
}

pub(super) fn city_rail_profile_map_location(
    fallback_location: GeoPoint,
    terminals: &[PipelineCityRailTerminalAnchorRecord],
) -> GeoPoint {
    if terminals.is_empty() {
        return fallback_location;
    }
    terminals
        .iter()
        .max_by_key(|terminal| {
            let inverse_total_distance = terminals
                .iter()
                .map(|other| {
                    geo_distance_meters(terminal.rail_location, other.rail_location).round() as u32
                        * other.edge_endpoint_use_count.max(1)
                })
                .sum::<u32>();
            (
                terminal.edge_endpoint_use_count,
                std::cmp::Reverse(inverse_total_distance),
            )
        })
        .map(|terminal| terminal.rail_location)
        .unwrap_or(fallback_location)
}

pub(super) fn city_rail_terminal_spread_m(
    terminals: &[PipelineCityRailTerminalAnchorRecord],
) -> u32 {
    let mut spread = 0u32;
    for (index, left) in terminals.iter().enumerate() {
        for right in &terminals[index + 1..] {
            spread = spread
                .max(geo_distance_meters(left.rail_location, right.rail_location).round() as u32);
        }
    }
    spread
}

pub(super) fn city_rail_profile_map_anchor_is_trusted(
    terminals: &[PipelineCityRailTerminalAnchorRecord],
    terminal_spread_m: u32,
    candidate_civic_to_map_distance_m: u32,
) -> bool {
    terminals.is_empty()
        || (terminal_spread_m <= CITY_RAIL_MAX_RENDER_ANCHOR_SPREAD_METERS
            && candidate_civic_to_map_distance_m
                <= CITY_RAIL_MAX_CIVIC_TO_MAP_ANCHOR_DISTANCE_METERS)
}

pub(super) fn city_rail_anchor_strategy(
    terminals: &[PipelineCityRailTerminalAnchorRecord],
    map_anchor_accepted: bool,
    terminal_spread_m: u32,
    candidate_civic_to_map_distance_m: u32,
) -> &'static str {
    if !map_anchor_accepted {
        if terminal_spread_m > CITY_RAIL_MAX_RENDER_ANCHOR_SPREAD_METERS {
            return "city_location_suspicious_terminal_spread";
        }
        if candidate_civic_to_map_distance_m > CITY_RAIL_MAX_CIVIC_TO_MAP_ANCHOR_DISTANCE_METERS {
            return "city_location_suspicious_anchor_distance";
        }
        return "city_location_suspicious_rail_profile";
    }

    match terminals.len() {
        0 => "city_location",
        1 => {
            if terminals[0].edge_endpoint_use_count == 0 {
                "station_only"
            } else {
                "single_terminal"
            }
        }
        _ => "multi_terminal_weighted_medoid",
    }
}

pub(super) fn city_rail_profile_confidence(
    terminals: &[PipelineCityRailTerminalAnchorRecord],
    map_anchor_accepted: bool,
) -> &'static str {
    if terminals.is_empty() {
        return "city_location_only";
    }
    if !map_anchor_accepted {
        return "rail_endpoint_suspicious";
    }
    if terminals
        .iter()
        .any(|terminal| terminal.edge_endpoint_use_count > 0)
    {
        if terminals
            .iter()
            .all(|terminal| terminal.station_id.is_some())
        {
            "rail_endpoint_matched_station"
        } else {
            "rail_endpoint_unmatched_station"
        }
    } else {
        "station_only"
    }
}

pub(super) fn build_city_rail_endpoint_mismatch_records(
    cities: &[City],
    stations: &[aetrain_domain::Station],
    edge_geometries: &EdgeGeometryArtifact,
) -> Vec<PipelineCityRailEndpointMismatchRecord> {
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let profiles = build_city_rail_profile_artifact(cities, stations, edge_geometries);
    let profiles_by_city_id = profiles
        .profiles
        .iter()
        .map(|profile| (profile.city_id.clone(), profile))
        .collect::<BTreeMap<_, _>>();

    let mut records = Vec::new();
    for geometry in &edge_geometries.geometries {
        if geometry.source == EdgeGeometrySource::StraightLineFallback {
            continue;
        }
        if let Some(first) = geometry.points.first()
            && let Some(record) = city_rail_endpoint_mismatch_record(
                &geometry.from_city_id,
                "from",
                &geometry.to_city_id,
                polyline_point_to_geo(first),
                &geometry.source,
                &cities_by_id,
                &profiles_by_city_id,
            )
        {
            records.push(record);
        }
        if let Some(last) = geometry.points.last()
            && let Some(record) = city_rail_endpoint_mismatch_record(
                &geometry.to_city_id,
                "to",
                &geometry.from_city_id,
                polyline_point_to_geo(last),
                &geometry.source,
                &cities_by_id,
                &profiles_by_city_id,
            )
        {
            records.push(record);
        }
    }
    records.sort_by(|left, right| {
        right
            .map_endpoint_distance_m
            .cmp(&left.map_endpoint_distance_m)
            .then_with(|| left.city_id.cmp(&right.city_id))
            .then_with(|| left.other_city_id.cmp(&right.other_city_id))
            .then_with(|| left.endpoint_role.cmp(&right.endpoint_role))
    });
    records
}

pub(super) fn city_rail_endpoint_mismatch_record(
    city_id: &aetrain_domain::CityId,
    endpoint_role: &str,
    other_city_id: &aetrain_domain::CityId,
    endpoint: GeoPoint,
    geometry_source: &EdgeGeometrySource,
    cities_by_id: &BTreeMap<aetrain_domain::CityId, &City>,
    profiles_by_city_id: &BTreeMap<aetrain_domain::CityId, &PipelineCityRailProfileRecord>,
) -> Option<PipelineCityRailEndpointMismatchRecord> {
    let city = cities_by_id.get(city_id)?;
    let other_city = cities_by_id.get(other_city_id)?;
    let profile = profiles_by_city_id.get(city_id);
    let map_location = profile
        .map(|profile| profile.map_location)
        .unwrap_or(city.location);
    let civic_endpoint_distance_m = geo_distance_meters(city.location, endpoint).round() as u32;
    let map_endpoint_distance_m = geo_distance_meters(map_location, endpoint).round() as u32;
    if map_endpoint_distance_m <= CITY_RAIL_ENDPOINT_MISMATCH_AUDIT_DISTANCE_METERS {
        return None;
    }

    Some(PipelineCityRailEndpointMismatchRecord {
        city_id: city.city_id.clone(),
        display_name: city.display_name.clone(),
        endpoint_role: endpoint_role.to_string(),
        other_city_id: other_city.city_id.clone(),
        other_display_name: other_city.display_name.clone(),
        civic_endpoint_distance_m,
        map_endpoint_distance_m,
        classification: classify_city_rail_endpoint_mismatch(
            profile.copied(),
            civic_endpoint_distance_m,
            map_endpoint_distance_m,
        )
        .to_string(),
        geometry_source: geometry_source.clone(),
    })
}

pub(super) fn classify_city_rail_endpoint_mismatch(
    profile: Option<&PipelineCityRailProfileRecord>,
    civic_endpoint_distance_m: u32,
    map_endpoint_distance_m: u32,
) -> &'static str {
    if profile.is_some_and(|profile| profile.terminal_count > 1) {
        return "multi_terminal_city_requires_terminal_level_rendering";
    }
    if civic_endpoint_distance_m <= CITY_RAIL_ENDPOINT_MISMATCH_AUDIT_DISTANCE_METERS
        && map_endpoint_distance_m > CITY_RAIL_ENDPOINT_MISMATCH_AUDIT_DISTANCE_METERS
    {
        return "map_anchor_away_from_civic_endpoint";
    }
    "rail_endpoint_not_attached_to_map_anchor"
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_dataset::{
        EdgeGeometryArtifact, EdgeGeometryRecord, EdgeGeometrySource, PolylinePointE5,
    };
    use aetrain_domain::{City, CityId, Station, StationId};

    #[test]
    fn city_rail_profiles_expose_multi_terminal_city_anchors() {
        let paris_id = CityId::new("paris-fr-q90").expect("valid city id");
        let north_id = StationId::new("station-fr-paris-nord").expect("valid station id");
        let montparnasse_id =
            StationId::new("station-fr-paris-montparnasse").expect("valid station id");
        let paris = City {
            city_id: paris_id.clone(),
            slug: "paris".to_string(),
            display_name: "Paris".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(48.8566, 2.3522),
            wikidata_qid: Some("Q90".to_string()),
            population: Some(2_102_650),
            interest_score: Some(10),
            station_ids: vec![north_id.clone(), montparnasse_id.clone()],
            aliases: Vec::new(),
        };
        let stations = vec![
            Station {
                station_id: north_id.clone(),
                city_id: paris_id.clone(),
                display_name: "Paris Nord".to_string(),
                location: crate::test_util::point(48.8801, 2.3546),
                rail_anchor_location: None,
                station_kind: aetrain_domain::StationKind::MainlineRail,
                station_scope: aetrain_domain::StationScope::CustomerStation,
                station_complex_id: None,
                wikidata_qid: None,
                uic_code: None,
                aliases: Vec::new(),
                operators: Vec::new(),
                networks: Vec::new(),
                prominence: None,
                source_refs: Vec::new(),
            },
            Station {
                station_id: montparnasse_id.clone(),
                city_id: paris_id.clone(),
                display_name: "Paris Montparnasse".to_string(),
                location: crate::test_util::point(48.8412, 2.3205),
                rail_anchor_location: None,
                station_kind: aetrain_domain::StationKind::MainlineRail,
                station_scope: aetrain_domain::StationScope::CustomerStation,
                station_complex_id: None,
                wikidata_qid: None,
                uic_code: None,
                aliases: Vec::new(),
                operators: Vec::new(),
                networks: Vec::new(),
                prominence: None,
                source_refs: Vec::new(),
            },
        ];
        let edge_geometries = EdgeGeometryArtifact {
            geometries: vec![
                EdgeGeometryRecord {
                    from_city_id: paris_id.clone(),
                    to_city_id: CityId::new("lille-fr-q648").expect("valid city id"),
                    points: vec![
                        PolylinePointE5 {
                            lat_e5: 4_888_010,
                            lon_e5: 235_460,
                        },
                        PolylinePointE5 {
                            lat_e5: 5_063_000,
                            lon_e5: 306_000,
                        },
                    ],
                    source: EdgeGeometrySource::InfrastructureGraphFallback,
                    provenance: Vec::new(),
                },
                EdgeGeometryRecord {
                    from_city_id: paris_id.clone(),
                    to_city_id: CityId::new("rennes-fr-q647").expect("valid city id"),
                    points: vec![
                        PolylinePointE5 {
                            lat_e5: 4_884_120,
                            lon_e5: 232_050,
                        },
                        PolylinePointE5 {
                            lat_e5: 4_811_400,
                            lon_e5: -167_900,
                        },
                    ],
                    source: EdgeGeometrySource::InfrastructureGraphFallback,
                    provenance: Vec::new(),
                },
            ],
        };

        let artifact = build_city_rail_profile_artifact(&[paris], &stations, &edge_geometries);
        let profile = artifact
            .profiles
            .iter()
            .find(|profile| profile.city_id == paris_id)
            .expect("Paris rail profile should exist");

        assert_eq!(profile.terminal_count, 2);
        assert_eq!(profile.anchor_strategy, "multi_terminal_weighted_medoid");
        assert!(profile.terminal_station_ids.contains(&north_id));
        assert!(profile.terminal_station_ids.contains(&montparnasse_id));
        assert!(profile.civic_to_map_distance_m > 0);
    }

    #[test]
    fn city_rail_profiles_keep_civic_anchor_for_suspicious_terminal_spread() {
        let city_id = CityId::new("hasle-ch-f3a219c4").expect("valid city id");
        let near_station_id = StationId::new("station-ch-hasle-a").expect("valid station id");
        let far_station_id = StationId::new("station-ch-hasle-b").expect("valid station id");
        let city = City {
            city_id: city_id.clone(),
            slug: "hasle".to_string(),
            display_name: "Hasle".to_string(),
            country_code: "CH".to_string(),
            location: crate::test_util::point(47.016, 8.050),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![near_station_id.clone(), far_station_id.clone()],
            aliases: Vec::new(),
        };
        let stations = vec![
            Station {
                station_id: near_station_id,
                city_id: city_id.clone(),
                display_name: "Hasle".to_string(),
                location: crate::test_util::point(47.016, 8.050),
                rail_anchor_location: None,
                station_kind: aetrain_domain::StationKind::MainlineRail,
                station_scope: aetrain_domain::StationScope::CustomerStation,
                station_complex_id: None,
                wikidata_qid: None,
                uic_code: None,
                aliases: Vec::new(),
                operators: Vec::new(),
                networks: Vec::new(),
                prominence: None,
                source_refs: Vec::new(),
            },
            Station {
                station_id: far_station_id,
                city_id: city_id.clone(),
                display_name: "Hasle Far".to_string(),
                location: crate::test_util::point(47.286, 8.050),
                rail_anchor_location: None,
                station_kind: aetrain_domain::StationKind::MainlineRail,
                station_scope: aetrain_domain::StationScope::CustomerStation,
                station_complex_id: None,
                wikidata_qid: None,
                uic_code: None,
                aliases: Vec::new(),
                operators: Vec::new(),
                networks: Vec::new(),
                prominence: None,
                source_refs: Vec::new(),
            },
        ];
        let edge_geometries = EdgeGeometryArtifact {
            geometries: vec![
                EdgeGeometryRecord {
                    from_city_id: city_id.clone(),
                    to_city_id: CityId::new("other-ch-a").expect("valid city id"),
                    points: vec![
                        PolylinePointE5 {
                            lat_e5: 4_701_600,
                            lon_e5: 805_000,
                        },
                        PolylinePointE5 {
                            lat_e5: 4_702_000,
                            lon_e5: 805_000,
                        },
                    ],
                    source: EdgeGeometrySource::InfrastructureGraphFallback,
                    provenance: Vec::new(),
                },
                EdgeGeometryRecord {
                    from_city_id: city_id.clone(),
                    to_city_id: CityId::new("other-ch-b").expect("valid city id"),
                    points: vec![
                        PolylinePointE5 {
                            lat_e5: 4_728_600,
                            lon_e5: 805_000,
                        },
                        PolylinePointE5 {
                            lat_e5: 4_729_000,
                            lon_e5: 805_000,
                        },
                    ],
                    source: EdgeGeometrySource::InfrastructureGraphFallback,
                    provenance: Vec::new(),
                },
            ],
        };

        let artifact = build_city_rail_profile_artifact(
            std::slice::from_ref(&city),
            &stations,
            &edge_geometries,
        );
        let profile = &artifact.profiles[0];

        assert_eq!(profile.map_location, city.location);
        assert_eq!(
            profile.anchor_strategy,
            "city_location_suspicious_terminal_spread"
        );
        assert_eq!(profile.confidence, "rail_endpoint_suspicious");
    }

    #[test]
    fn city_rail_endpoint_mismatch_audit_flags_multi_terminal_endpoint_gap() {
        let paris_id = CityId::new("paris-fr-q90").expect("valid city id");
        let lille_id = CityId::new("lille-fr-q648").expect("valid city id");
        let rennes_id = CityId::new("rennes-fr-q647").expect("valid city id");
        let north_id = StationId::new("station-fr-paris-nord").expect("valid station id");
        let montparnasse_id =
            StationId::new("station-fr-paris-montparnasse").expect("valid station id");
        let paris = City {
            city_id: paris_id.clone(),
            slug: "paris".to_string(),
            display_name: "Paris".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(48.8566, 2.3522),
            wikidata_qid: Some("Q90".to_string()),
            population: Some(2_102_650),
            interest_score: Some(10),
            station_ids: vec![north_id.clone(), montparnasse_id.clone()],
            aliases: Vec::new(),
        };
        let lille = City {
            city_id: lille_id.clone(),
            slug: "lille".to_string(),
            display_name: "Lille".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(50.63, 3.06),
            wikidata_qid: Some("Q648".to_string()),
            population: Some(236_000),
            interest_score: Some(8),
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let rennes = City {
            city_id: rennes_id.clone(),
            slug: "rennes".to_string(),
            display_name: "Rennes".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(48.114, -1.679),
            wikidata_qid: Some("Q647".to_string()),
            population: Some(225_000),
            interest_score: Some(8),
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let stations = vec![
            Station {
                station_id: north_id,
                city_id: paris_id.clone(),
                display_name: "Paris Nord".to_string(),
                location: crate::test_util::point(48.8801, 2.3546),
                rail_anchor_location: None,
                station_kind: aetrain_domain::StationKind::MainlineRail,
                station_scope: aetrain_domain::StationScope::CustomerStation,
                station_complex_id: None,
                wikidata_qid: None,
                uic_code: None,
                aliases: Vec::new(),
                operators: Vec::new(),
                networks: Vec::new(),
                prominence: None,
                source_refs: Vec::new(),
            },
            Station {
                station_id: montparnasse_id,
                city_id: paris_id.clone(),
                display_name: "Paris Montparnasse".to_string(),
                location: crate::test_util::point(48.8412, 2.3205),
                rail_anchor_location: None,
                station_kind: aetrain_domain::StationKind::MainlineRail,
                station_scope: aetrain_domain::StationScope::CustomerStation,
                station_complex_id: None,
                wikidata_qid: None,
                uic_code: None,
                aliases: Vec::new(),
                operators: Vec::new(),
                networks: Vec::new(),
                prominence: None,
                source_refs: Vec::new(),
            },
        ];
        let edge_geometries = EdgeGeometryArtifact {
            geometries: vec![
                EdgeGeometryRecord {
                    from_city_id: paris_id.clone(),
                    to_city_id: lille_id,
                    points: vec![
                        PolylinePointE5 {
                            lat_e5: 4_888_010,
                            lon_e5: 235_460,
                        },
                        PolylinePointE5 {
                            lat_e5: 5_063_000,
                            lon_e5: 306_000,
                        },
                    ],
                    source: EdgeGeometrySource::InfrastructureGraphFallback,
                    provenance: Vec::new(),
                },
                EdgeGeometryRecord {
                    from_city_id: paris_id.clone(),
                    to_city_id: rennes_id,
                    points: vec![
                        PolylinePointE5 {
                            lat_e5: 4_884_120,
                            lon_e5: 232_050,
                        },
                        PolylinePointE5 {
                            lat_e5: 4_811_400,
                            lon_e5: -167_900,
                        },
                    ],
                    source: EdgeGeometrySource::InfrastructureGraphFallback,
                    provenance: Vec::new(),
                },
            ],
        };

        let records = build_city_rail_endpoint_mismatch_records(
            &[paris, lille, rennes],
            &stations,
            &edge_geometries,
        );

        assert!(records.iter().any(|record| {
            record.city_id == paris_id
                && record.classification == "multi_terminal_city_requires_terminal_level_rendering"
        }));
    }
}

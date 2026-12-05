use super::*;

pub(super) fn build_station_layer_visibility_gap_records(
    cities: &[City],
    stations: &[aetrain_domain::Station],
) -> Vec<PipelineStationLayerVisibilityRecord> {
    let city_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let mut station_names_by_city = BTreeMap::<aetrain_domain::CityId, BTreeSet<String>>::new();
    for station in stations {
        station_names_by_city
            .entry(station.city_id.clone())
            .or_default()
            .insert(station.display_name.clone());
    }

    let mut records = Vec::new();
    for (city_id, station_names) in station_names_by_city {
        let Some(city) = city_by_id.get(&city_id) else {
            continue;
        };
        let city_name_key = normalize_name(&city.display_name);
        let station_display_names = station_names.into_iter().collect::<Vec<_>>();
        let hidden_station_name_count = station_display_names
            .iter()
            .filter(|name| normalize_name(name) != city_name_key)
            .count();
        if hidden_station_name_count == 0 {
            continue;
        }

        records.push(PipelineStationLayerVisibilityRecord {
            country_code: city.country_code.clone(),
            city_id: city.city_id.clone(),
            display_name: city.display_name.clone(),
            station_count: city.station_ids.len(),
            distinct_station_name_count: station_display_names.len(),
            hidden_station_name_count,
            station_display_names,
        });
    }

    records.sort_by(|left, right| {
        right
            .hidden_station_name_count
            .cmp(&left.hidden_station_name_count)
            .then_with(|| right.station_count.cmp(&left.station_count))
            .then_with(|| left.country_code.cmp(&right.country_code))
            .then_with(|| left.display_name.cmp(&right.display_name))
    });
    records
}

pub(super) fn build_service_graph_audit_records(
    cities: &[City],
    edges: &[aetrain_domain::TravelEdge],
    services: &ServicePatternArtifact,
) -> Vec<PipelineServiceGraphAuditRecord> {
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let mut adjacency = BTreeMap::<aetrain_domain::CityId, Vec<aetrain_domain::CityId>>::new();
    let mut directed_edges = BTreeSet::<(aetrain_domain::CityId, aetrain_domain::CityId)>::new();
    let mut edge_provenance_by_pair =
        BTreeMap::<(aetrain_domain::CityId, aetrain_domain::CityId), Vec<String>>::new();
    for edge in edges {
        adjacency
            .entry(edge.from_city_id.clone())
            .or_default()
            .push(edge.to_city_id.clone());
        directed_edges.insert((edge.from_city_id.clone(), edge.to_city_id.clone()));
        edge_provenance_by_pair.insert(
            (edge.from_city_id.clone(), edge.to_city_id.clone()),
            edge.provenance.clone(),
        );
    }

    let mut records = Vec::new();
    for pattern in &services.patterns {
        let journey_pairs = service_pattern_journey_pairs(pattern);
        match pattern.mode {
            ServicePatternMode::Rail => {
                for pair in &journey_pairs {
                    let Some(from_city) = cities_by_id.get(&pair.from_city_id) else {
                        continue;
                    };
                    let Some(to_city) = cities_by_id.get(&pair.to_city_id) else {
                        continue;
                    };
                    let has_direct_edge = directed_edges
                        .contains(&(pair.from_city_id.clone(), pair.to_city_id.clone()));
                    let is_adjacent_stop_pair = pair.to_stop_index == pair.from_stop_index + 1;
                    if is_adjacent_stop_pair && !has_direct_edge {
                        records.push(service_graph_audit_record(
                            pattern,
                            pair,
                            from_city,
                            to_city,
                            "rail_adjacent_stop_edge_missing",
                            "create or preserve the adjacent rail graph edge for this GTFS stop sequence",
                        ));
                        continue;
                    }
                    if !city_graph_reachable(&adjacency, &pair.from_city_id, &pair.to_city_id) {
                        records.push(service_graph_audit_record(
                            pattern,
                            pair,
                            from_city,
                            to_city,
                            "rail_service_pair_unreachable",
                            "repair the rail graph so the service pair is reachable without falling back to a straight service chord",
                        ));
                    }
                }
            }
            ServicePatternMode::ReplacementBus => {
                if !non_rail_route_type(pattern.route_type) {
                    continue;
                }
                let route_provenance = format!("{}:{}", pattern.source_id, pattern.route_id);
                for pair in adjacent_service_pairs(&journey_pairs) {
                    let Some(provenance) = edge_provenance_by_pair
                        .get(&(pair.from_city_id.clone(), pair.to_city_id.clone()))
                    else {
                        continue;
                    };
                    if !provenance.iter().any(|entry| entry == &route_provenance) {
                        continue;
                    }
                    let Some(from_city) = cities_by_id.get(&pair.from_city_id) else {
                        continue;
                    };
                    let Some(to_city) = cities_by_id.get(&pair.to_city_id) else {
                        continue;
                    };
                    records.push(service_graph_audit_record(
                        pattern,
                        pair,
                        from_city,
                        to_city,
                        "replacement_bus_route_leaked_into_rail_graph",
                        "keep this route in services.json only; remove the non-rail route provenance from rail graph generation",
                    ));
                }
            }
        }
    }

    records.sort_by(|left, right| {
        left.issue_kind
            .cmp(&right.issue_kind)
            .then_with(|| left.source_id.cmp(&right.source_id))
            .then_with(|| left.route_id.cmp(&right.route_id))
            .then_with(|| left.from_display_name.cmp(&right.from_display_name))
            .then_with(|| left.to_display_name.cmp(&right.to_display_name))
    });
    records
}

pub(super) fn service_graph_audit_record(
    pattern: &ServicePatternRecord,
    pair: &ServicePatternJourneyPairRecord,
    from_city: &City,
    to_city: &City,
    issue_kind: &str,
    suggested_action: &str,
) -> PipelineServiceGraphAuditRecord {
    PipelineServiceGraphAuditRecord {
        pattern_id: pattern.pattern_id.clone(),
        source_id: pattern.source_id.clone(),
        route_id: pattern.route_id.clone(),
        route_type: pattern.route_type,
        mode: service_pattern_mode_label(&pattern.mode).to_string(),
        issue_kind: issue_kind.to_string(),
        from_city_id: from_city.city_id.clone(),
        from_display_name: from_city.display_name.clone(),
        to_city_id: to_city.city_id.clone(),
        to_display_name: to_city.display_name.clone(),
        from_stop_index: pair.from_stop_index,
        to_stop_index: pair.to_stop_index,
        trip_count: pattern.trip_count,
        duration_min: pair.duration_min,
        intermediate_city_ids: pair.intermediate_city_ids.clone(),
        suggested_action: suggested_action.to_string(),
    }
}

pub(super) fn city_graph_reachable(
    adjacency: &BTreeMap<aetrain_domain::CityId, Vec<aetrain_domain::CityId>>,
    from_city_id: &aetrain_domain::CityId,
    to_city_id: &aetrain_domain::CityId,
) -> bool {
    if from_city_id == to_city_id {
        return true;
    }
    let mut queue = std::collections::VecDeque::from([from_city_id.clone()]);
    let mut visited = BTreeSet::from([from_city_id.clone()]);
    while let Some(city_id) = queue.pop_front() {
        let Some(neighbors) = adjacency.get(&city_id) else {
            continue;
        };
        for neighbor in neighbors {
            if neighbor == to_city_id {
                return true;
            }
            if visited.insert(neighbor.clone()) {
                queue.push_back(neighbor.clone());
            }
        }
    }
    false
}

pub(super) fn adjacent_service_pairs(
    pairs: &[ServicePatternJourneyPairRecord],
) -> impl Iterator<Item = &ServicePatternJourneyPairRecord> {
    pairs
        .iter()
        .filter(|pair| pair.to_stop_index == pair.from_stop_index + 1)
}

pub(super) fn service_pattern_journey_pairs(
    pattern: &ServicePatternRecord,
) -> Vec<ServicePatternJourneyPairRecord> {
    build_journey_pairs_from_service_stops(&pattern.stops)
}

pub(super) fn build_journey_pairs_from_service_stops(
    stops: &[ServicePatternStopRecord],
) -> Vec<ServicePatternJourneyPairRecord> {
    let mut pairs = Vec::new();
    for from_index in 0..stops.len() {
        let from = &stops[from_index];
        let Some(from_city_id) = from.city_id.clone() else {
            continue;
        };
        for to_index in from_index + 1..stops.len() {
            let to = &stops[to_index];
            let Some(to_city_id) = to.city_id.clone() else {
                continue;
            };
            if from_city_id == to_city_id {
                continue;
            }
            let duration_min =
                from.departure_seconds
                    .zip(to.arrival_seconds)
                    .and_then(|(departure, arrival)| {
                        (arrival >= departure).then(|| (arrival - departure).div_ceil(60))
                    });
            let mut intermediate_city_ids = Vec::new();
            for intermediate in &stops[from_index + 1..to_index] {
                let Some(city_id) = intermediate.city_id.clone() else {
                    continue;
                };
                if city_id == from_city_id || city_id == to_city_id {
                    continue;
                }
                if intermediate_city_ids.last() != Some(&city_id) {
                    intermediate_city_ids.push(city_id);
                }
            }
            pairs.push(ServicePatternJourneyPairRecord {
                from_stop_index: from.stop_index,
                to_stop_index: to.stop_index,
                from_city_id: from_city_id.clone(),
                to_city_id,
                duration_min,
                intermediate_city_ids,
            });
        }
    }
    pairs
}

pub(super) fn service_pattern_mode_label(mode: &ServicePatternMode) -> &'static str {
    match mode {
        ServicePatternMode::Rail => "rail",
        ServicePatternMode::ReplacementBus => "replacement_bus",
    }
}

pub(super) fn non_rail_route_type(route_type: i16) -> bool {
    route_type != 2 && !(100..=117).contains(&route_type)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_dataset::{ServicePatternMode, ServicePatternRecord, ServicePatternStopRecord};
    use aetrain_domain::{City, CityId, TravelEdge};

    #[test]
    fn service_graph_audit_accepts_reachable_direct_pairs_but_flags_missing_adjacent_edges() {
        let alpha = City {
            city_id: CityId::new("alpha-fr").expect("valid city id"),
            slug: "alpha".to_string(),
            display_name: "Alpha".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(48.0, 2.0),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let beta = City {
            city_id: CityId::new("beta-fr").expect("valid city id"),
            slug: "beta".to_string(),
            display_name: "Beta".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(48.1, 2.1),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let gamma = City {
            city_id: CityId::new("gamma-fr").expect("valid city id"),
            slug: "gamma".to_string(),
            display_name: "Gamma".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(48.2, 2.2),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let edges = vec![
            TravelEdge {
                from_city_id: alpha.city_id.clone(),
                to_city_id: beta.city_id.clone(),
                duration_min: 10,
                service_kind: ServiceKind::Rail,
                service_class: ServiceClass::Regional,
                change_count_estimate: Some(0),
                itinerary: Default::default(),
                source_confidence: 90,
                provenance: vec!["test-gtfs:R1".to_string()],
            },
            TravelEdge {
                from_city_id: beta.city_id.clone(),
                to_city_id: gamma.city_id.clone(),
                duration_min: 10,
                service_kind: ServiceKind::Rail,
                service_class: ServiceClass::Regional,
                change_count_estimate: Some(0),
                itinerary: Default::default(),
                source_confidence: 90,
                provenance: vec!["test-gtfs:R1".to_string()],
            },
        ];
        let service_stop =
            |stop_index: u16, city: &City, display_name: &str| ServicePatternStopRecord {
                stop_index,
                stop_sequence: stop_index as u32 + 1,
                source_stop_id: format!("stop-{stop_index}"),
                station_key: format!("station-key-{stop_index}"),
                station_id: None,
                city_id: Some(city.city_id.clone()),
                display_name: display_name.to_string(),
                lat_e5: 0,
                lon_e5: 0,
                arrival_seconds: Some(stop_index as u32 * 600),
                departure_seconds: Some(stop_index as u32 * 600),
            };
        let reachable_direct_pattern = ServicePatternRecord {
            pattern_id: "service-test-reachable".to_string(),
            source_id: "test-gtfs".to_string(),
            route_id: "R1".to_string(),
            route_type: 2,
            mode: ServicePatternMode::Rail,
            replacement_bus: false,
            trip_count: 1,
            sample_trip_ids: vec!["T1".to_string()],
            service_ids: vec!["S1".to_string()],
            headsigns: Vec::new(),
            service_date_count: 0,
            first_service_date: None,
            last_service_date: None,
            stop_count: 3,
            mapped_city_count: 3,
            direct_journey_pair_count: 3,
            agency_name: None,
            route_short_name: None,
            route_long_name: None,
            representative_weekday: None,
            weekday_departure_minutes: Vec::new(),
            stops: vec![
                service_stop(0, &alpha, "Alpha"),
                service_stop(1, &beta, "Beta"),
                service_stop(2, &gamma, "Gamma"),
            ],
        };
        assert!(
            build_service_graph_audit_records(
                &[alpha.clone(), beta.clone(), gamma.clone()],
                &edges,
                &ServicePatternArtifact {
                    schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
                    patterns: vec![reachable_direct_pattern],
                },
            )
            .is_empty(),
            "non-adjacent direct service pairs are acceptable when the rail graph routes through intermediate stops"
        );

        let missing_adjacent_pattern = ServicePatternRecord {
            pattern_id: "service-test-missing-adjacent".to_string(),
            source_id: "test-gtfs".to_string(),
            route_id: "R2".to_string(),
            route_type: 2,
            mode: ServicePatternMode::Rail,
            replacement_bus: false,
            trip_count: 1,
            sample_trip_ids: vec!["T2".to_string()],
            service_ids: vec!["S1".to_string()],
            headsigns: Vec::new(),
            service_date_count: 0,
            first_service_date: None,
            last_service_date: None,
            stop_count: 2,
            mapped_city_count: 2,
            direct_journey_pair_count: 1,
            agency_name: None,
            route_short_name: None,
            route_long_name: None,
            representative_weekday: None,
            weekday_departure_minutes: Vec::new(),
            stops: vec![
                service_stop(0, &gamma, "Gamma"),
                service_stop(1, &alpha, "Alpha"),
            ],
        };
        let records = build_service_graph_audit_records(
            &[alpha, beta, gamma],
            &edges,
            &ServicePatternArtifact {
                schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
                patterns: vec![missing_adjacent_pattern],
            },
        );
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].issue_kind, "rail_adjacent_stop_edge_missing");
    }
}

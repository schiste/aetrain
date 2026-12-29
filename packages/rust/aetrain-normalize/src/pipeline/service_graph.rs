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

    let coverage = FeedCityCoverage::from_edges(edges, cities);
    let mut reachability_cache =
        BTreeMap::<(aetrain_domain::CityId, aetrain_domain::CityId), bool>::new();
    let mut records = Vec::new();
    for pattern in &services.patterns {
        match pattern.mode {
            ServicePatternMode::Rail => {
                let pattern_provenance = [format!("{}:{}", pattern.source_id, pattern.route_id)];
                // Only consecutive city links are audited: if every link of a
                // stop sequence is connected, every later pair of the same
                // sequence is reachable by transitivity, so checking all
                // O(n^2) pairs only multiplies one gap into hundreds of rows.
                for link in service_pattern_city_links(pattern) {
                    let Some(from_city) = cities_by_id.get(&link.from_city_id) else {
                        continue;
                    };
                    let Some(to_city) = cities_by_id.get(&link.to_city_id) else {
                        continue;
                    };
                    let key = (link.from_city_id.clone(), link.to_city_id.clone());
                    if directed_edges.contains(&key) {
                        continue;
                    }
                    // A foreign feed's hop between stops that the feeds of the
                    // endpoint countries serve is deliberately not turned into
                    // an edge (leakage policy, aggregate_reject.rs); those
                    // feeds are authoritative, so only connectivity is
                    // required there, not this particular edge.
                    let deferred_to_domestic_feed = is_foreign_domestic_feed_leakage_from_provenance(
                        &pattern_provenance,
                        from_city,
                        to_city,
                        &coverage,
                    )
                        || is_foreign_cross_border_feed_leakage_from_provenance(
                            &pattern_provenance,
                            from_city,
                            to_city,
                            &coverage,
                        );
                    let is_adjacent_stop_pair = link.to_stop_index == link.from_stop_index + 1;
                    if is_adjacent_stop_pair && !deferred_to_domestic_feed {
                        records.push(service_graph_audit_record(
                            pattern,
                            &link,
                            from_city,
                            to_city,
                            "rail_adjacent_stop_edge_missing",
                            "create or preserve the adjacent rail graph edge for this GTFS stop sequence",
                        ));
                        continue;
                    }
                    let reachable = *reachability_cache.entry(key).or_insert_with(|| {
                        city_graph_reachable(&adjacency, &link.from_city_id, &link.to_city_id)
                    });
                    if !reachable {
                        records.push(service_graph_audit_record(
                            pattern,
                            &link,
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
                let journey_pairs = service_pattern_journey_pairs(pattern);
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

/// Number of distinct `(issue_kind, from_city_id, to_city_id)` problems in
/// the audit. The detail records stay per stop pattern (with trip counts) so
/// every affected service can be traced, but the release gate counts each
/// graph gap once instead of once per pattern that crosses it.
pub(super) fn distinct_service_graph_issue_count(
    records: &[PipelineServiceGraphAuditRecord],
) -> u64 {
    records
        .iter()
        .map(|record| {
            (
                record.issue_kind.as_str(),
                &record.from_city_id,
                &record.to_city_id,
            )
        })
        .collect::<BTreeSet<_>>()
        .len() as u64
}

/// Consecutive city links of a stop pattern: each pair of successive stops
/// that carry a city id and belong to different cities (stops without a city
/// are skipped and repeated stops of one city are collapsed, keeping the
/// departure of the last one), i.e. exactly the hops the GTFS edge builder
/// turns into city edges.
pub(super) fn service_pattern_city_links(
    pattern: &ServicePatternRecord,
) -> Vec<ServicePatternJourneyPairRecord> {
    let mut links = Vec::new();
    let mut previous: Option<&ServicePatternStopRecord> = None;
    for stop in &pattern.stops {
        let Some(city_id) = stop.city_id.as_ref() else {
            continue;
        };
        if let Some(from) = previous
            && let Some(from_city_id) = from.city_id.as_ref()
            && from_city_id != city_id
        {
            let duration_min = from.departure_seconds.zip(stop.arrival_seconds).and_then(
                |(departure, arrival)| {
                    (arrival >= departure).then(|| (arrival - departure).div_ceil(60))
                },
            );
            links.push(ServicePatternJourneyPairRecord {
                from_stop_index: from.stop_index,
                to_stop_index: stop.stop_index,
                from_city_id: from_city_id.clone(),
                to_city_id: city_id.clone(),
                duration_min,
                intermediate_city_ids: Vec::new(),
            });
        }
        previous = Some(stop);
    }
    links
}

/// Fastest plausible observed rail hop per directed city pair, used to repair
/// an aggregate edge whose duration is impossible between the two city points.
#[derive(Clone, Debug, Default)]
pub(super) struct PlausibleLinkDurations {
    /// Hops whose speed is possible between the two city points: preferred,
    /// they represent travel between the places ("Düsseldorf Hbf - Duisburg
    /// Hbf 11 min", not two suburban stations at the common border).
    pub(super) city_level: BTreeMap<(aetrain_domain::CityId, aetrain_domain::CityId), u32>,
    /// Hops whose speed is only possible between the two stations: a large
    /// city whose border station is next to the neighbour's (Berlin -
    /// Ahrensfelde). Used when no city-level hop exists.
    pub(super) station_level: BTreeMap<(aetrain_domain::CityId, aetrain_domain::CityId), u32>,
}

impl PlausibleLinkDurations {
    pub(super) fn best(
        &self,
        key: &(aetrain_domain::CityId, aetrain_domain::CityId),
    ) -> Option<u32> {
        self.city_level
            .get(key)
            .or_else(|| self.station_level.get(key))
            .copied()
    }
}

fn speed_is_possible(
    from: aetrain_domain::GeoPoint,
    to: aetrain_domain::GeoPoint,
    minutes: u32,
) -> bool {
    let direct_meters = geo_distance_meters(from, to);
    let metrics =
        route_geometry_metrics_from_distances(direct_meters, direct_meters, Some(minutes));
    !route_geometry_speed_is_physically_impossible(&metrics)
}

pub(super) fn plausible_service_link_durations(
    services: &ServicePatternArtifact,
    cities: &[City],
) -> PlausibleLinkDurations {
    let location_by_city = cities
        .iter()
        .map(|city| (&city.city_id, city.location))
        .collect::<BTreeMap<_, _>>();
    let stop_location = |stop: &ServicePatternStopRecord| {
        aetrain_domain::GeoPoint::new(
            stop.lat_e5 as f64 / 100_000.0,
            stop.lon_e5 as f64 / 100_000.0,
        )
        .ok()
    };
    let mut durations = PlausibleLinkDurations::default();
    let record = |map: &mut BTreeMap<(aetrain_domain::CityId, aetrain_domain::CityId), u32>,
                  key: (aetrain_domain::CityId, aetrain_domain::CityId),
                  minutes: u32| {
        map.entry(key)
            .and_modify(|current| *current = (*current).min(minutes))
            .or_insert(minutes);
    };
    for pattern in &services.patterns {
        if pattern.mode != ServicePatternMode::Rail {
            continue;
        }
        let mut previous: Option<&ServicePatternStopRecord> = None;
        for stop in &pattern.stops {
            let Some(city_id) = stop.city_id.as_ref() else {
                continue;
            };
            if let Some(from) = previous
                && let Some(from_city_id) = from.city_id.as_ref()
                && from_city_id != city_id
                && let Some((departure, arrival)) = from.departure_seconds.zip(stop.arrival_seconds)
                && arrival >= departure
            {
                let minutes = crate::sncf::gtfs_hop_duration_min(arrival - departure);
                let key = (from_city_id.clone(), city_id.clone());
                let city_points = location_by_city
                    .get(from_city_id)
                    .zip(location_by_city.get(city_id));
                if city_points.is_some_and(|(from_point, to_point)| {
                    speed_is_possible(*from_point, *to_point, minutes)
                }) {
                    record(&mut durations.city_level, key, minutes);
                } else if stop_location(from).zip(stop_location(stop)).is_some_and(
                    |(from_point, to_point)| speed_is_possible(from_point, to_point, minutes),
                ) {
                    record(&mut durations.station_level, key, minutes);
                }
            }
            previous = Some(stop);
        }
    }
    durations
}

/// A rail service that runs X -> (removed cities) -> Y, with the edges of the
/// whole chain through the removed cities.
struct RemovedCityBridge {
    chain: Vec<aetrain_domain::CityId>,
    duration_min: Option<u32>,
    route_provenance: BTreeSet<String>,
}

/// Before `removed_city_ids` and their edges leave the graph (quarantined
/// pseudo-cities such as "Halte de Fontanil - Lycée de Drap"), joins the edges
/// of every rail service that calls there into one edge between the kept
/// cities on either side, so the line stays connected (Drap - Peillon,
/// Montréjeau - Luchon). Only chains whose every hop is an existing edge are
/// bridged; the bridged edge takes the fastest observed service time (the sum
/// of the hops when the pattern has no usable times) and the concatenated hop
/// geometries.
pub(super) fn bridge_service_links_through_removed_cities(
    removed_city_ids: &BTreeSet<aetrain_domain::CityId>,
    services: &ServicePatternArtifact,
    cities: &[City],
    edges: &mut Vec<aetrain_domain::TravelEdge>,
    edge_geometries: &mut EdgeGeometryArtifact,
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> u64 {
    if removed_city_ids.is_empty() {
        return 0;
    }
    let edge_index = edges
        .iter()
        .enumerate()
        .map(|(index, edge)| ((edge.from_city_id.clone(), edge.to_city_id.clone()), index))
        .collect::<BTreeMap<_, _>>();
    let mut bridges =
        BTreeMap::<(aetrain_domain::CityId, aetrain_domain::CityId), RemovedCityBridge>::new();
    for pattern in &services.patterns {
        if pattern.mode != ServicePatternMode::Rail {
            continue;
        }
        let route_provenance = format!("{}:{}", pattern.source_id, pattern.route_id);
        let mut anchor: Option<&ServicePatternStopRecord> = None;
        let mut via = Vec::<aetrain_domain::CityId>::new();
        for stop in &pattern.stops {
            let Some(city_id) = stop.city_id.as_ref() else {
                continue;
            };
            if removed_city_ids.contains(city_id) {
                if anchor.is_some() && via.last() != Some(city_id) {
                    via.push(city_id.clone());
                }
                continue;
            }
            if let Some(from) = anchor
                && let Some(from_city_id) = from.city_id.as_ref()
                && from_city_id != city_id
                && !via.is_empty()
                && !edge_index.contains_key(&(from_city_id.clone(), city_id.clone()))
            {
                let mut chain = Vec::with_capacity(via.len() + 2);
                chain.push(from_city_id.clone());
                chain.extend(via.iter().cloned());
                chain.push(city_id.clone());
                let chain_is_connected = chain
                    .windows(2)
                    .all(|hop| edge_index.contains_key(&(hop[0].clone(), hop[1].clone())));
                if chain_is_connected {
                    let observed = from
                        .departure_seconds
                        .zip(stop.arrival_seconds)
                        .filter(|(departure, arrival)| arrival >= departure)
                        .map(|(departure, arrival)| {
                            crate::sncf::gtfs_hop_duration_min(arrival - departure)
                        });
                    let bridge = bridges
                        .entry((from_city_id.clone(), city_id.clone()))
                        .or_insert_with(|| RemovedCityBridge {
                            chain,
                            duration_min: None,
                            route_provenance: BTreeSet::new(),
                        });
                    if let Some(observed) = observed {
                        bridge.duration_min = Some(
                            bridge
                                .duration_min
                                .map_or(observed, |current| current.min(observed)),
                        );
                    }
                    bridge.route_provenance.insert(route_provenance.clone());
                }
            }
            anchor = Some(stop);
            via.clear();
        }
    }
    if bridges.is_empty() {
        return 0;
    }

    let location_by_city = cities
        .iter()
        .map(|city| (&city.city_id, (city.location, city.display_name.as_str())))
        .collect::<BTreeMap<_, _>>();
    let geometry_index = edge_geometries
        .geometries
        .iter()
        .enumerate()
        .map(|(index, geometry)| {
            (
                (geometry.from_city_id.clone(), geometry.to_city_id.clone()),
                index,
            )
        })
        .collect::<BTreeMap<_, _>>();
    let mut new_edges = Vec::new();
    let mut new_geometries = Vec::new();
    for ((from_city_id, to_city_id), bridge) in bridges {
        let (Some((from_location, from_name)), Some((to_location, to_name))) = (
            location_by_city.get(&from_city_id).copied(),
            location_by_city.get(&to_city_id).copied(),
        ) else {
            continue;
        };
        let hops = bridge
            .chain
            .windows(2)
            .map(|hop| &edges[edge_index[&(hop[0].clone(), hop[1].clone())]])
            .collect::<Vec<_>>();
        let chain_duration_min = hops.iter().map(|edge| edge.duration_min).sum::<u32>();
        let plausible = |minutes: u32| {
            !route_geometry_speed_is_physically_impossible(&route_geometry_metrics_from_distances(
                geo_distance_meters(from_location, to_location),
                geo_distance_meters(from_location, to_location),
                Some(minutes),
            ))
        };
        let Some(duration_min) = bridge
            .duration_min
            .filter(|minutes| plausible(*minutes))
            .or_else(|| plausible(chain_duration_min).then_some(chain_duration_min))
        else {
            continue;
        };
        // Service routes first, then the geometry sources of the joined hops,
        // like the provenance of an edge built from one feed.
        let mut provenance = bridge.route_provenance.into_iter().collect::<Vec<_>>();
        for entry in hops
            .iter()
            .flat_map(|hop| hop.provenance.iter())
            .filter(|entry| entry.starts_with("geometry:"))
        {
            if !provenance.contains(entry) {
                provenance.push(entry.clone());
            }
        }
        let first_hop = hops[0];
        new_edges.push(aetrain_domain::TravelEdge {
            from_city_id: from_city_id.clone(),
            to_city_id: to_city_id.clone(),
            duration_min,
            service_kind: first_hop.service_kind.clone(),
            service_class: first_hop.service_class,
            change_count_estimate: Some(0),
            source_confidence: hops
                .iter()
                .map(|edge| edge.source_confidence)
                .min()
                .unwrap_or(first_hop.source_confidence),
            provenance,
            itinerary: Default::default(),
        });
        let hop_geometries = bridge
            .chain
            .windows(2)
            .map(|hop| {
                geometry_index
                    .get(&(hop[0].clone(), hop[1].clone()))
                    .map(|index| &edge_geometries.geometries[*index])
            })
            .collect::<Option<Vec<_>>>();
        if let Some(hop_geometries) = hop_geometries {
            let mut points = Vec::<PolylinePointE5>::new();
            let mut geometry_provenance = Vec::new();
            for geometry in &hop_geometries {
                for point in &geometry.points {
                    if points.last() != Some(point) {
                        points.push(point.clone());
                    }
                }
                merge_string_vec(&mut geometry_provenance, &geometry.provenance);
            }
            let source = if hop_geometries
                .iter()
                .all(|geometry| geometry.source == hop_geometries[0].source)
            {
                hop_geometries[0].source.clone()
            } else if hop_geometries
                .iter()
                .any(|geometry| geometry.source == EdgeGeometrySource::StraightLineFallback)
            {
                EdgeGeometrySource::StraightLineFallback
            } else {
                EdgeGeometrySource::InfrastructureGraphFallback
            };
            new_geometries.push(EdgeGeometryRecord {
                from_city_id: from_city_id.clone(),
                to_city_id: to_city_id.clone(),
                points,
                source,
                provenance: geometry_provenance,
            });
        }
        issues.push(NormalizationIssue {
            severity: crate::IssueSeverity::Info,
            source_id: aggregate_source_id.to_string(),
            entity_ref: format!("{from_city_id}->{to_city_id}"),
            message: format!(
                "bridged rail service link {from_name} -> {to_name} through removed cities {} ({duration_min}min)",
                bridge.chain[1..bridge.chain.len() - 1]
                    .iter()
                    .map(|city_id| city_id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        });
    }
    let bridged_count = new_edges.len() as u64;
    edges.extend(new_edges);
    edge_geometries.geometries.extend(new_geometries);
    bridged_count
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
        // A loop, repeated city and unlinked platform must produce the
        // same counts before and after the aggregate remaps city IDs.
        let mut stops = vec![
            service_stop(0, &alpha, "Alpha"),
            service_stop(1, &alpha, "Alpha"),
            service_stop(2, &beta, "Beta"),
            service_stop(3, &gamma, "Gamma"),
            service_stop(4, &alpha, "Alpha"),
        ];
        stops[3].city_id = None;
        assert_eq!(crate::sncf::service_counts(&stops), (2, 3));
        for n in 0..=stops.len() {
            let prefix = &stops[..n];
            assert_eq!(
                crate::sncf::service_counts(prefix).1 as usize,
                build_journey_pairs_from_service_stops(prefix).len()
            );
        }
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
    fn audit_city(id: &str, country_code: &str, lat: f64, lon: f64) -> City {
        City {
            city_id: CityId::new(id).expect("valid city id"),
            slug: id.to_string(),
            display_name: id.to_string(),
            country_code: country_code.to_string(),
            location: crate::test_util::point(lat, lon),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        }
    }

    fn audit_pattern(source_id: &str, stops: &[(&City, u32)]) -> ServicePatternRecord {
        let mut pattern =
            crate::pipeline::test_support::test_service_pattern(0, ServicePatternMode::Rail);
        pattern.source_id = source_id.to_string();
        let template = pattern.stops[0].clone();
        pattern.stops = stops
            .iter()
            .enumerate()
            .map(|(index, (city, minute))| ServicePatternStopRecord {
                stop_index: index as u16,
                stop_sequence: index as u32 + 1,
                city_id: Some(city.city_id.clone()),
                arrival_seconds: Some(minute * 60),
                departure_seconds: Some(minute * 60),
                ..template.clone()
            })
            .collect();
        pattern
    }

    fn audit_edge(from: &City, to: &City, provenance: &str) -> TravelEdge {
        let mut edge =
            crate::pipeline::test_support::test_edge(from.city_id.as_str(), to.city_id.as_str());
        edge.provenance = vec![provenance.to_string()];
        edge
    }

    #[test]
    fn service_graph_audit_reports_links_not_every_downstream_pair() {
        let a = audit_city("a-fr", "FR", 48.0, 2.0);
        let b = audit_city("b-fr", "FR", 48.1, 2.0);
        let c = audit_city("c-fr", "FR", 48.2, 2.0);
        let d = audit_city("d-fr", "FR", 48.3, 2.0);
        // B -> C has no edge: one gap on a four-stop line used to produce
        // the adjacent row plus every A/B -> C/D pair, in every pattern.
        let edges = vec![
            audit_edge(&a, &b, "sncf-fr-gtfs:R1"),
            audit_edge(&c, &d, "sncf-fr-gtfs:R1"),
        ];
        let pattern = audit_pattern("sncf-fr-gtfs", &[(&a, 0), (&b, 10), (&c, 20), (&d, 30)]);
        let mut second = pattern.clone();
        second.pattern_id = "second-pattern".to_string();
        let records = build_service_graph_audit_records(
            &[a, b, c, d],
            &edges,
            &ServicePatternArtifact {
                schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
                patterns: vec![pattern, second],
            },
        );
        assert_eq!(records.len(), 2, "one row per pattern for the single gap");
        assert!(records.iter().all(|record| record.issue_kind
            == "rail_adjacent_stop_edge_missing"
            && record.from_city_id.as_str() == "b-fr"
            && record.to_city_id.as_str() == "c-fr"));
        assert_eq!(distinct_service_graph_issue_count(&records), 1);
    }

    #[test]
    fn service_graph_audit_defers_foreign_hops_to_the_domestic_feed() {
        let basel = audit_city("basel-bad-de", "DE", 47.567, 7.607);
        let rheinfelden = audit_city("rheinfelden-de", "DE", 47.561, 7.787);
        let mid = audit_city("grenzach-de", "DE", 47.55, 7.67);
        let zurich = audit_city("zurich-ch", "CH", 47.378, 8.54);
        let cities = vec![
            basel.clone(),
            rheinfelden.clone(),
            mid.clone(),
            zurich.clone(),
        ];
        // CH feed runs Basel Bad -> Rheinfelden (Baden) non-stop; DELFI (the
        // domestic feed) serves it with a stop in between. The direct CH hop
        // is rejected as leakage, so the audit only requires connectivity.
        let pattern = audit_pattern("ch-gtfs", &[(&basel, 0), (&rheinfelden, 10)]);
        let services = ServicePatternArtifact {
            schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
            patterns: vec![pattern],
        };
        let domestic = vec![
            audit_edge(&basel, &mid, "de-delfi-gtfs:RB"),
            audit_edge(&mid, &rheinfelden, "de-delfi-gtfs:RB"),
            audit_edge(&zurich, &basel, "ch-gtfs:IR"),
        ];
        assert!(build_service_graph_audit_records(&cities, &domestic, &services).is_empty());

        // Without the domestic connection it is still reported, as unreachable.
        let disconnected = vec![
            audit_edge(&basel, &mid, "de-delfi-gtfs:RB"),
            audit_edge(&rheinfelden, &mid, "de-delfi-gtfs:RB"),
            audit_edge(&zurich, &basel, "ch-gtfs:IR"),
        ];
        let records = build_service_graph_audit_records(&cities, &disconnected, &services);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].issue_kind, "rail_service_pair_unreachable");

        // When DELFI does not serve Rheinfelden at all, nothing is deferred:
        // the CH hop is the only evidence and its edge is required.
        let unserved = vec![
            audit_edge(&basel, &mid, "de-delfi-gtfs:RB"),
            audit_edge(&zurich, &basel, "ch-gtfs:IR"),
        ];
        let records = build_service_graph_audit_records(&cities, &unserved, &services);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].issue_kind, "rail_adjacent_stop_edge_missing");
    }

    #[test]
    fn plausible_service_link_durations_skip_impossible_hops() {
        let dusseldorf = audit_city("dusseldorf-de", "DE", 51.2277, 6.7735);
        let duisburg = audit_city("duisburg-de", "DE", 51.4344, 6.7623);
        // 23 km between the city points: a 2 min hop (border suburbs) is
        // impossible at city level, the 11 min main-line hop is not.
        let suburban = audit_pattern("de-delfi-gtfs", &[(&dusseldorf, 0), (&duisburg, 2)]);
        let main_line = audit_pattern("de-delfi-gtfs", &[(&dusseldorf, 0), (&duisburg, 11)]);
        let durations = plausible_service_link_durations(
            &ServicePatternArtifact {
                schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
                patterns: vec![suburban, main_line],
            },
            &[dusseldorf.clone(), duisburg.clone()],
        );
        let key = (dusseldorf.city_id.clone(), duisburg.city_id.clone());
        assert_eq!(durations.city_level.get(&key), Some(&11));
        assert_eq!(durations.best(&key), Some(11));
    }

    #[test]
    fn plausible_service_link_durations_fall_back_to_station_distance() {
        // Berlin's city point is 19 km from Ahrensfelde, but the border
        // stations are 1.5 km apart: a 1 min hop is real.
        let berlin = audit_city("berlin-de", "DE", 52.52, 13.405);
        let ahrensfelde = audit_city("ahrensfelde-de", "DE", 52.5716, 13.5653);
        let mut pattern = audit_pattern("de-delfi-gtfs", &[(&berlin, 0), (&ahrensfelde, 1)]);
        pattern.stops[0].lat_e5 = 5_257_000;
        pattern.stops[0].lon_e5 = 1_354_400;
        pattern.stops[1].lat_e5 = 5_257_160;
        pattern.stops[1].lon_e5 = 1_356_530;
        let durations = plausible_service_link_durations(
            &ServicePatternArtifact {
                schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
                patterns: vec![pattern],
            },
            &[berlin.clone(), ahrensfelde.clone()],
        );
        let key = (berlin.city_id.clone(), ahrensfelde.city_id.clone());
        assert!(durations.city_level.is_empty());
        assert_eq!(durations.best(&key), Some(1));
    }

    fn geometry(from: &City, to: &City, source: EdgeGeometrySource) -> EdgeGeometryRecord {
        EdgeGeometryRecord {
            from_city_id: from.city_id.clone(),
            to_city_id: to.city_id.clone(),
            points: vec![
                scale_geo_point_e5_for_pipeline(from.location),
                scale_geo_point_e5_for_pipeline(to.location),
            ],
            source,
            provenance: vec!["geometry:sncf-fr-rfn-lines".to_string()],
        }
    }

    #[test]
    fn bridge_joins_service_links_through_removed_cities() {
        // TER Nice - Breil: Drap, Halte de Fontanil (quarantined pseudo-city),
        // Peillon. Removing Fontanil with its edges used to cut the line.
        let drap = audit_city("drap-fr", "FR", 43.7599, 7.3170);
        let fontanil = audit_city("fontanil-zz", "FR", 43.7641, 7.3389);
        let peillon = audit_city("peillon-fr", "FR", 43.7679, 7.3668);
        let peille = audit_city("peille-fr", "FR", 43.7919, 7.3799);
        let cities = vec![
            drap.clone(),
            fontanil.clone(),
            peillon.clone(),
            peille.clone(),
        ];
        let mut pattern = audit_pattern(
            "sncf-fr-gtfs",
            &[(&drap, 0), (&fontanil, 4), (&peillon, 9), (&peille, 15)],
        );
        pattern.route_id = "TER-NB".to_string();
        let services = ServicePatternArtifact {
            schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
            patterns: vec![pattern],
        };
        let mut edges = vec![
            audit_edge(&drap, &fontanil, "sncf-fr-gtfs:TER-NB"),
            audit_edge(&fontanil, &peillon, "sncf-fr-gtfs:TER-NB"),
            audit_edge(&peillon, &peille, "sncf-fr-gtfs:TER-NB"),
        ];
        edges[0].duration_min = 4;
        edges[1].duration_min = 5;
        edges[0]
            .provenance
            .push("geometry:sncf-fr-rfn-lines".to_string());
        let mut edge_geometries = EdgeGeometryArtifact {
            geometries: vec![
                geometry(
                    &drap,
                    &fontanil,
                    EdgeGeometrySource::InfrastructureGraphFallback,
                ),
                geometry(
                    &fontanil,
                    &peillon,
                    EdgeGeometrySource::InfrastructureGraphFallback,
                ),
            ],
        };
        let mut issues = Vec::new();
        let removed = BTreeSet::from([fontanil.city_id.clone()]);

        let bridged = bridge_service_links_through_removed_cities(
            &removed,
            &services,
            &cities,
            &mut edges,
            &mut edge_geometries,
            "europe-validated",
            &mut issues,
        );

        assert_eq!(bridged, 1);
        let edge = edges
            .iter()
            .find(|edge| edge.from_city_id == drap.city_id && edge.to_city_id == peillon.city_id)
            .expect("bridged edge");
        assert_eq!(edge.duration_min, 9);
        assert_eq!(edge.change_count_estimate, Some(0));
        assert_eq!(
            edge.provenance,
            vec![
                "sncf-fr-gtfs:TER-NB".to_string(),
                "geometry:sncf-fr-rfn-lines".to_string()
            ]
        );
        let bridged_geometry = edge_geometries
            .geometries
            .iter()
            .find(|geometry| {
                geometry.from_city_id == drap.city_id && geometry.to_city_id == peillon.city_id
            })
            .expect("bridged geometry");
        assert_eq!(bridged_geometry.points.len(), 3);
        assert_eq!(
            bridged_geometry.source,
            EdgeGeometrySource::InfrastructureGraphFallback
        );
        assert_eq!(issues.len(), 1);

        // Once removed, the audit sees the Drap - Peillon link as connected.
        edges.retain(|edge| {
            edge.from_city_id != fontanil.city_id && edge.to_city_id != fontanil.city_id
        });
        let mut filtered = services.clone();
        filtered.patterns[0].stops[1].city_id = None;
        let kept = vec![drap.clone(), peillon.clone(), peille.clone()];
        assert!(build_service_graph_audit_records(&kept, &edges, &filtered).is_empty());
    }

    #[test]
    fn bridge_skips_chains_with_a_missing_hop_and_existing_links() {
        let a = audit_city("a-fr", "FR", 48.0, 2.0);
        let q = audit_city("q-zz", "FR", 48.05, 2.0);
        let b = audit_city("b-fr", "FR", 48.1, 2.0);
        let cities = vec![a.clone(), q.clone(), b.clone()];
        let services = ServicePatternArtifact {
            schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
            patterns: vec![audit_pattern("sncf-fr-gtfs", &[(&a, 0), (&q, 5), (&b, 10)])],
        };
        let removed = BTreeSet::from([q.city_id.clone()]);
        // Q -> B has no edge: nothing to join.
        let mut edges = vec![audit_edge(&a, &q, "sncf-fr-gtfs:R")];
        let bridged = bridge_service_links_through_removed_cities(
            &removed,
            &services,
            &cities,
            &mut edges,
            &mut EdgeGeometryArtifact::default(),
            "europe-validated",
            &mut Vec::new(),
        );
        assert_eq!(bridged, 0);
        assert_eq!(edges.len(), 1);
        // A -> B already exists: nothing to add.
        let mut edges = vec![
            audit_edge(&a, &q, "sncf-fr-gtfs:R"),
            audit_edge(&q, &b, "sncf-fr-gtfs:R"),
            audit_edge(&a, &b, "sncf-fr-gtfs:IC"),
        ];
        let bridged = bridge_service_links_through_removed_cities(
            &removed,
            &services,
            &cities,
            &mut edges,
            &mut EdgeGeometryArtifact::default(),
            "europe-validated",
            &mut Vec::new(),
        );
        assert_eq!(bridged, 0);
        assert_eq!(edges.len(), 3);
    }
}

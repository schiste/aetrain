//! Cross-feed city identity, driven by station identity.
//!
//! After [`unify_stations`] has decided which feed stations are one physical
//! station, a city is the cluster of canonical stations: feed-level cities
//! that hold the same canonical station (or carry the same Wikidata QID close
//! to each other) are one city. Name+distance duplicates are handled by the
//! existing aggregate remap (`build_aggregate_city_id_remap`).
//!
//! The surviving city of a group is the one whose country agrees with the
//! country polygon at its coordinate, so a foreign feed's "ghost" view of a
//! city (Prague tagged `DE`) collapses into the authoritative city when both
//! exist. Every vanished id is rebound into the shared city id remap, which is
//! what `city-id-redirects.json` is built from.

use super::*;

/// Cities linked only through a shared station / QID must be this close.
const CROSS_FEED_CITY_MERGE_MAX_DISTANCE_METERS: f64 = 25_000.0;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct CityIdentityStats {
    pub(super) merged_by_shared_station_count: u64,
    pub(super) merged_by_wikidata_qid_count: u64,
    pub(super) ghost_collapsed_count: u64,
    pub(super) skipped_far_apart_count: u64,
}

pub(super) struct CrossFeedIdentity {
    pub(super) station_remap: StationIdRemap,
    pub(super) station_report: StationIdentityReport,
    /// Cities folded away by this step (old id -> surviving id), the part of
    /// the city remap that is a cross-feed decision rather than a name merge.
    pub(super) city_merges: BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
    pub(super) city_stats: CityIdentityStats,
}

/// Station identity, then city identity, applied to the already feed-merged
/// cities. `merged.cities`, `merged.city_id_remap` and `merged.issues` are
/// updated in place; the returned station remap must be applied to stations,
/// station mappings and service pattern stops.
pub(super) fn apply_cross_feed_identity(
    inputs: &[AggregateTargetInput],
    merged: &mut MergedCityOutput,
    external_station_qids: &BTreeMap<aetrain_domain::StationId, String>,
    settlements: Option<&SettlementNameIndex>,
    aggregate_source_id: &str,
) -> CrossFeedIdentity {
    let feed_stations = inputs
        .iter()
        .flat_map(|input| {
            input
                .canonical
                .stations
                .iter()
                .map(|station| (input.target_id.as_str(), station))
        })
        .collect::<Vec<_>>();
    let StationIdentityOutcome { remap, report } =
        unify_stations(&feed_stations, external_station_qids, settlements);

    // Cities reference canonical stations from here on.
    for city in &mut merged.cities {
        let mut station_ids = city
            .station_ids
            .iter()
            .map(|station_id| remap.resolve(station_id))
            .collect::<Vec<_>>();
        station_ids.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        station_ids.dedup();
        city.station_ids = station_ids;
    }

    let mut city_stats = CityIdentityStats::default();
    let city_merges = unify_cities(
        inputs,
        merged,
        &remap,
        settlements,
        aggregate_source_id,
        &mut city_stats,
    );
    CrossFeedIdentity {
        station_remap: remap,
        station_report: report,
        city_merges,
        city_stats,
    }
}

/// Moves stations a feed misplaced (see [`find_misplaced_feed_stations`]) to
/// their twin's location in that feed's input, together with a city that
/// only exists for that station and the station's service-pattern stops, so
/// that station and city identity then match them where they are. Returns
/// the repairs applied.
pub(super) fn repair_misplaced_feed_stations(
    inputs: &mut [AggregateTargetInput],
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> Vec<MisplacedStationRepair> {
    let mut neighbours = BTreeMap::<(String, aetrain_domain::StationId), Vec<GeoPoint>>::new();
    for input in inputs.iter() {
        for pattern in &input.services.patterns {
            let stops = pattern
                .stops
                .iter()
                .filter_map(|stop| {
                    let station_id = stop.station_id.clone()?;
                    let point =
                        GeoPoint::new(f64::from(stop.lat_e5) / 1e5, f64::from(stop.lon_e5) / 1e5)
                            .ok()?;
                    Some((station_id, point))
                })
                .collect::<Vec<_>>();
            for pair in stops.windows(2) {
                let ((left, left_point), (right, right_point)) = (&pair[0], &pair[1]);
                if left == right {
                    continue;
                }
                neighbours
                    .entry((input.target_id.clone(), left.clone()))
                    .or_default()
                    .push(*right_point);
                neighbours
                    .entry((input.target_id.clone(), right.clone()))
                    .or_default()
                    .push(*left_point);
            }
        }
    }
    let repairs = {
        let placed = inputs
            .iter()
            .flat_map(|input| {
                input
                    .canonical
                    .stations
                    .iter()
                    .map(|station| PlacedStation {
                        feed: input.target_id.as_str(),
                        station_id: &station.station_id,
                        name: station.display_name.as_str(),
                        location: station.location,
                    })
            })
            .collect::<Vec<_>>();
        find_misplaced_feed_stations(&placed, &neighbours)
    };
    for repair in &repairs {
        let Some(input) = inputs
            .iter_mut()
            .find(|input| input.target_id == repair.feed)
        else {
            continue;
        };
        let mut city_id = None;
        for station in &mut input.canonical.stations {
            if station.station_id == repair.station_id {
                station.location = repair.to;
                station.rail_anchor_location = None;
                city_id = Some(station.city_id.clone());
            }
        }
        if let Some(city_id) = city_id {
            for city in &mut input.canonical.cities {
                if city.city_id == city_id && city.station_ids == [repair.station_id.clone()] {
                    city.location = repair.to;
                }
            }
        }
        let (lat_e5, lon_e5) = (
            (repair.to.lat() * 1e5).round() as i32,
            (repair.to.lon() * 1e5).round() as i32,
        );
        for pattern in &mut input.services.patterns {
            for stop in &mut pattern.stops {
                if stop.station_id.as_ref() == Some(&repair.station_id) {
                    stop.lat_e5 = lat_e5;
                    stop.lon_e5 = lon_e5;
                }
            }
        }
        issues.push(NormalizationIssue {
            severity: crate::IssueSeverity::Info,
            source_id: aggregate_source_id.to_string(),
            entity_ref: repair.station_id.to_string(),
            message: format!(
                "moved {} station {} {} m to its same-named twin {}: every stop it is served next to is nearer the twin",
                repair.feed,
                repair.station_id,
                repair.offset_m.round() as u64,
                repair.twin_station_id
            ),
        });
    }
    repairs
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LinkKind {
    SharedStation,
    WikidataQid,
}

fn unify_cities(
    inputs: &[AggregateTargetInput],
    merged: &mut MergedCityOutput,
    station_remap: &StationIdRemap,
    settlements: Option<&SettlementNameIndex>,
    aggregate_source_id: &str,
    stats: &mut CityIdentityStats,
) -> BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId> {
    let positions = merged
        .cities
        .iter()
        .enumerate()
        .map(|(position, city)| (city.city_id.clone(), position))
        .collect::<BTreeMap<_, _>>();

    // Canonical station -> cities (resolved through the existing city remap).
    let mut cities_by_station =
        BTreeMap::<aetrain_domain::StationId, BTreeSet<aetrain_domain::CityId>>::new();
    for input in inputs {
        for station in &input.canonical.stations {
            let city_id = resolve_remapped_city_id(&station.city_id, &merged.city_id_remap);
            if !positions.contains_key(&city_id) {
                continue;
            }
            cities_by_station
                .entry(station_remap.resolve(&station.station_id))
                .or_default()
                .insert(city_id);
        }
    }

    let mut links = Vec::<(usize, usize, LinkKind, String)>::new();
    for (station_id, city_ids) in &cities_by_station {
        let positions_of = city_ids
            .iter()
            .filter_map(|city_id| positions.get(city_id).copied())
            .collect::<Vec<_>>();
        for pair in positions_of.windows(2) {
            links.push((
                pair[0],
                pair[1],
                LinkKind::SharedStation,
                format!("shared station {station_id}"),
            ));
        }
    }
    let mut by_qid = BTreeMap::<&str, Vec<usize>>::new();
    for (position, city) in merged.cities.iter().enumerate() {
        if let Some(qid) = city.wikidata_qid.as_deref() {
            by_qid.entry(qid).or_default().push(position);
        }
    }
    for (qid, group) in &by_qid {
        for pair in group.windows(2) {
            links.push((
                pair[0],
                pair[1],
                LinkKind::WikidataQid,
                format!("same Wikidata QID {qid}"),
            ));
        }
    }

    let mut parent = (0..merged.cities.len()).collect::<Vec<_>>();
    fn find(parent: &mut [usize], node: usize) -> usize {
        let mut root = node;
        while parent[root] != root {
            root = parent[root];
        }
        let mut current = node;
        while parent[current] != root {
            let next = parent[current];
            parent[current] = root;
            current = next;
        }
        root
    }
    let mut evidence = BTreeMap::<usize, Vec<(LinkKind, String)>>::new();
    for (left, right, kind, detail) in links {
        let (left_root, right_root) = (find(&mut parent, left), find(&mut parent, right));
        if left_root == right_root {
            continue;
        }
        let distance =
            geo_distance_meters(merged.cities[left].location, merged.cities[right].location);
        if distance > CROSS_FEED_CITY_MERGE_MAX_DISTANCE_METERS {
            stats.skipped_far_apart_count += 1;
            merged.issues.push(NormalizationIssue {
                severity: crate::IssueSeverity::Warning,
                source_id: aggregate_source_id.to_string(),
                entity_ref: merged.cities[left].city_id.to_string(),
                message: format!(
                    "cross-feed city merge of {} and {} ({detail}) skipped: cities are {} m apart",
                    merged.cities[left].city_id,
                    merged.cities[right].city_id,
                    distance.round() as u32
                ),
            });
            continue;
        }
        let (keep, drop) = if left_root < right_root {
            (left_root, right_root)
        } else {
            (right_root, left_root)
        };
        parent[drop] = keep;
        let mut moved = evidence.remove(&drop).unwrap_or_default();
        let entry = evidence.entry(keep).or_default();
        entry.append(&mut moved);
        entry.push((kind, detail));
    }

    let mut components = BTreeMap::<usize, Vec<usize>>::new();
    for position in 0..merged.cities.len() {
        let root = find(&mut parent, position);
        components.entry(root).or_default().push(position);
    }

    let index = crate::CountryIndex::embedded();
    let mut merges = BTreeMap::<aetrain_domain::CityId, aetrain_domain::CityId>::new();
    for (root, members) in components {
        if members.len() < 2 {
            continue;
        }
        let canonical = choose_cross_feed_canonical_city(
            members.iter().map(|position| &merged.cities[*position]),
            settlements,
        )
        .city_id
        .clone();
        let canonical_matches_geometry = merged
            .cities
            .iter()
            .find(|city| city.city_id == canonical)
            .is_some_and(|city| city_country_matches_geometry(index, city));
        let evidence = evidence.remove(&root).unwrap_or_default();
        for kind in evidence.iter().map(|(kind, _)| *kind) {
            match kind {
                LinkKind::SharedStation => stats.merged_by_shared_station_count += 1,
                LinkKind::WikidataQid => stats.merged_by_wikidata_qid_count += 1,
            }
        }
        let evidence_text = evidence
            .iter()
            .map(|(_, detail)| detail.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        for position in members {
            let city = &merged.cities[position];
            if city.city_id == canonical {
                continue;
            }
            if canonical_matches_geometry && !city_country_matches_geometry(index, city) {
                stats.ghost_collapsed_count += 1;
            }
            merged.issues.push(NormalizationIssue {
                severity: crate::IssueSeverity::Info,
                source_id: aggregate_source_id.to_string(),
                entity_ref: city.city_id.to_string(),
                message: format!(
                    "cross-feed city identity: merged {} ({}) into {} ({evidence_text})",
                    city.city_id, city.country_code, canonical
                ),
            });
            merges.insert(city.city_id.clone(), canonical.clone());
        }
    }

    if !merges.is_empty() {
        for (from_city_id, to_city_id) in &merges {
            rebind_city_id_remap(&mut merged.city_id_remap, from_city_id, to_city_id);
        }
        merged.cities = collapse_cities_by_remap(merged.cities.drain(..), &merges)
            .into_values()
            .collect();
        merged.aliases = rebuild_alias_records(&merged.cities);
    }
    merges
}

/// Population of the settlement a city's own name denotes (0 when the name is
/// not a known settlement, or says more than the settlement name).
fn city_settlement_population(
    city: &aetrain_domain::City,
    settlements: Option<&SettlementNameIndex>,
) -> u64 {
    settlements
        .and_then(|index| index.settlement_of(&city.display_name, city.location))
        .filter(|found| residual_is_main_station_only(&found.residual))
        .map_or(0, |found| found.population)
}

/// Surviving city of a cross-feed group: a city whose country agrees with the
/// country polygon wins (as in [`choose_canonical_city`]); then the city whose
/// name is the larger settlement. One feed's city can hold stations another
/// feed files under separate cities (SNCB's "München" holds München-Pasing,
/// DELFI has "Pasing" on its own), and the group must keep the name München,
/// not the district that happened to have more stop places.
fn choose_cross_feed_canonical_city<'a>(
    cities: impl Iterator<Item = &'a aetrain_domain::City>,
    settlements: Option<&SettlementNameIndex>,
) -> &'a aetrain_domain::City {
    let index = crate::CountryIndex::embedded();
    cities
        .map(|city| {
            (
                city_country_matches_geometry(index, city),
                city_settlement_population(city, settlements),
                city,
            )
        })
        .max_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then_with(|| left.1.cmp(&right.1))
                .then_with(|| canonical_city_rank(left.2).cmp(&canonical_city_rank(right.2)))
        })
        .map(|(_, _, city)| city)
        .expect("city merge component should not be empty")
}

pub(super) fn insert_cross_feed_identity_counters(
    counters: &mut BTreeMap<String, u64>,
    identity: &CrossFeedIdentity,
) {
    let stats = &identity.station_report.stats;
    for (key, value) in [
        ("station_identity_input_count", stats.input_station_count),
        (
            "station_identity_unique_station_id_count",
            stats.unique_station_id_count,
        ),
        (
            "station_identity_canonical_count",
            stats.canonical_station_count,
        ),
        (
            "station_identity_merged_cluster_count",
            stats.merged_cluster_count,
        ),
        (
            "station_identity_remapped_station_id_count",
            stats.remapped_station_id_count,
        ),
        (
            "station_identity_same_station_id_count",
            stats.merged_same_station_id_count,
        ),
        (
            "station_identity_merged_by_uic_count",
            stats.merged_by_uic_count,
        ),
        (
            "station_identity_merged_by_wikidata_qid_count",
            stats.merged_by_wikidata_qid_count,
        ),
        (
            "station_identity_merged_by_name_and_distance_count",
            stats.merged_by_name_and_distance_count,
        ),
        (
            "station_identity_merged_by_settlement_name_count",
            stats.merged_by_settlement_name_count,
        ),
        (
            "station_identity_merged_by_close_compatible_name_count",
            stats.merged_by_close_compatible_name_count,
        ),
        ("station_identity_ambiguity_count", stats.ambiguity_count),
        (
            "city_identity_merged_by_shared_station_count",
            identity.city_stats.merged_by_shared_station_count,
        ),
        (
            "city_identity_merged_by_wikidata_qid_count",
            identity.city_stats.merged_by_wikidata_qid_count,
        ),
        (
            "city_identity_ghost_collapsed_count",
            identity.city_stats.ghost_collapsed_count,
        ),
        (
            "city_identity_skipped_far_apart_count",
            identity.city_stats.skipped_far_apart_count,
        ),
        (
            "city_identity_vanished_city_id_count",
            identity.city_merges.len() as u64,
        ),
    ] {
        counters.insert(key.to_string(), value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_domain::{City, CityId, GeoPoint, SourceRef, Station, StationId};

    fn city(id: &str, name: &str, country: &str, lat: f64, lon: f64, stations: &[&str]) -> City {
        City {
            city_id: CityId::new(id).expect("city id"),
            slug: name.to_lowercase(),
            display_name: name.to_string(),
            country_code: country.to_string(),
            location: GeoPoint::new(lat, lon).expect("point"),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: stations
                .iter()
                .map(|id| StationId::new(*id).expect("station id"))
                .collect(),
            aliases: Vec::new(),
        }
    }

    fn station(id: &str, city_id: &str, name: &str, lat: f64, lon: f64, raw: &str) -> Station {
        Station {
            station_id: StationId::new(id).expect("station id"),
            city_id: CityId::new(city_id).expect("city id"),
            display_name: name.to_string(),
            location: GeoPoint::new(lat, lon).expect("point"),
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
            source_refs: vec![SourceRef {
                source_id: "feed".to_string(),
                raw_id: raw.to_string(),
            }],
        }
    }

    fn merged(cities: Vec<City>) -> MergedCityOutput {
        MergedCityOutput {
            aliases: rebuild_alias_records(&cities),
            cities,
            city_id_remap: BTreeMap::new(),
            issues: Vec::new(),
            route_like_demotion_stats: RouteLikeDemotionStats::default(),
        }
    }

    #[test]
    fn ghost_city_collapses_into_the_geometric_country_city_through_a_shared_station() {
        // Prague main station: the CZ feed knows it as Praha (CZ), the DE
        // feed as a ghost "Prag" (DE) with a feed-local station id.
        let inputs = vec![
            test_input(
                "cz-gtfs",
                vec![city(
                    "praha-cz-1",
                    "Praha",
                    "CZ",
                    50.0833,
                    14.4356,
                    &["station-uic-5457076"],
                )],
                vec![station(
                    "station-uic-5457076",
                    "praha-cz-1",
                    "Praha hl.n.",
                    50.0833,
                    14.4356,
                    "5457076",
                )],
            ),
            test_input(
                "de-gtfs",
                vec![city(
                    "prag-de-1",
                    "Prag",
                    "DE",
                    50.0835,
                    14.4359,
                    &["station-de-gtfs-77"],
                )],
                vec![station(
                    "station-de-gtfs-77",
                    "prag-de-1",
                    "Praha Hauptbahnhof",
                    50.0835,
                    14.4359,
                    "54570768",
                )],
            ),
        ];
        let mut output = merged(
            inputs
                .iter()
                .flat_map(|input| input.canonical.cities.clone())
                .collect(),
        );
        let identity =
            apply_cross_feed_identity(&inputs, &mut output, &BTreeMap::new(), None, "europe");
        assert_eq!(output.cities.len(), 1);
        assert_eq!(output.cities[0].city_id.as_str(), "praha-cz-1");
        assert_eq!(output.cities[0].country_code, "CZ");
        assert_eq!(identity.city_stats.ghost_collapsed_count, 1);
        assert_eq!(
            identity
                .city_merges
                .get(&CityId::new("prag-de-1").expect("id")),
            Some(&CityId::new("praha-cz-1").expect("id"))
        );
        // The vanished feed id flows into the redirect artifact.
        let (redirects, _) = build_city_id_redirects(
            &output.cities,
            &output.city_id_remap,
            &BTreeMap::new(),
            &identity.city_merges,
            None,
        );
        assert_eq!(redirects["prag-de-1"], "praha-cz-1");
        // Both stations are one canonical station on the surviving city.
        assert_eq!(output.cities[0].station_ids.len(), 1);
    }

    #[test]
    fn cities_far_apart_are_not_merged_by_a_bad_shared_station() {
        let inputs = vec![
            test_input(
                "a",
                vec![city(
                    "a-ch-1",
                    "A",
                    "CH",
                    47.0,
                    8.0,
                    &["station-uic-8503000"],
                )],
                vec![station(
                    "station-uic-8503000",
                    "a-ch-1",
                    "A",
                    47.0,
                    8.0,
                    "8503000",
                )],
            ),
            test_input(
                "b",
                vec![city(
                    "b-ch-1",
                    "B",
                    "CH",
                    47.6,
                    8.0,
                    &["station-uic-8503000"],
                )],
                vec![station(
                    "station-uic-8503000",
                    "b-ch-1",
                    "B",
                    47.6,
                    8.0,
                    "8503000",
                )],
            ),
        ];
        let mut output = merged(
            inputs
                .iter()
                .flat_map(|input| input.canonical.cities.clone())
                .collect(),
        );
        let identity =
            apply_cross_feed_identity(&inputs, &mut output, &BTreeMap::new(), None, "europe");
        assert_eq!(output.cities.len(), 2);
        assert_eq!(identity.city_stats.skipped_far_apart_count, 1);
    }

    #[test]
    fn cross_feed_group_keeps_the_name_of_the_larger_settlement() {
        let mut settlements = SettlementNameIndex::default();
        for name in ["München", "Munich"] {
            settlements.insert(
                name,
                0,
                GeoPoint::new(48.1371, 11.5754).expect("point"),
                1_505_036,
            );
        }
        let munchen = city("munchen-de", "Munchen", "DE", 48.1402, 11.5600, &["s1"]);
        let pasing = city(
            "pasing-de",
            "Pasing",
            "DE",
            48.1492,
            11.4599,
            &["s2", "s3", "s4", "s5"],
        );
        let members = [pasing.clone(), munchen.clone()];
        let chosen = choose_cross_feed_canonical_city(members.iter(), Some(&settlements));
        assert_eq!(chosen.city_id, munchen.city_id);
        // Without settlement knowledge the station count decides, as before.
        let chosen = choose_cross_feed_canonical_city(members.iter(), None);
        assert_eq!(chosen.city_id, pasing.city_id);
        // A foreign ghost (country disagrees with the polygon) still loses,
        // however large the settlement its name denotes.
        let ghost = city("munich-zz", "Munich", "ZZ", 48.1401, 11.5587, &["s6"]);
        let members = [ghost, pasing.clone()];
        let chosen = choose_cross_feed_canonical_city(members.iter(), Some(&settlements));
        assert_eq!(chosen.city_id, pasing.city_id);
    }

    fn test_input(
        target_id: &str,
        cities: Vec<City>,
        stations: Vec<Station>,
    ) -> AggregateTargetInput {
        crate::pipeline::test_support::test_aggregate_input(target_id, cities, stations)
    }
}

//! Fixture tests: small synthetic multi-feed GTFS inputs run through the
//! per-feed builder and the aggregate identity stage.

use super::test_support::test_aggregate_input_with_edges;
use super::*;
use crate::{ManualOverrideRegistry, build_gtfs_basic_dataset};
use std::io::Write;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

fn write_gtfs_zip(name: &str, stops: &str, stop_times: &str) -> PathBuf {
    let path = crate::test_util::unique_temp_path(name);
    let file = fs::File::create(&path).expect("create zip");
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (entry, contents) in [
        ("stops.txt", stops),
        ("routes.txt", "route_id,route_type\nR1,2\n"),
        ("trips.txt", "route_id,trip_id\nR1,T1\n"),
        ("stop_times.txt", stop_times),
    ] {
        writer.start_file(entry, options).expect("zip entry");
        writer.write_all(contents.as_bytes()).expect("zip write");
    }
    writer.finish().expect("zip finish");
    path
}

fn feed_input(
    target_id: &str,
    country: &str,
    stops: &str,
    stop_times: &str,
) -> AggregateTargetInput {
    let zip = write_gtfs_zip(
        &format!("aetrain-cross-feed-{target_id}.zip"),
        stops,
        stop_times,
    );
    let output = build_gtfs_basic_dataset(
        &zip,
        target_id,
        country,
        "test",
        "2026-01-01T00:00:00Z",
        Vec::new(),
        &ManualOverrideRegistry::default(),
    )
    .expect("feed should build");
    let _ = fs::remove_file(zip);
    let mut input =
        test_aggregate_input_with_edges(target_id, output.cities, output.stations, output.edges);
    input.services = output.services;
    input.edge_geometries = output.edge_geometries;
    input.station_mappings = Some(output.station_mappings);
    input
}

/// SNCF-like feed (UIC with check digit in the id) and a DB-like feed that
/// names the same border city differently and carries the 7-digit UIC.
fn strasbourg_inputs() -> Vec<AggregateTargetInput> {
    let fr = feed_input(
        "fr-sncf-gtfs",
        "FR",
        "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
StopArea:OCE87212027,Strasbourg-Ville,48.5851,7.7340,1,\n\
StopArea:OCE87182063,Paris Est,48.8768,2.3592,1,\n",
        "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:00:00,StopArea:OCE87182063,1\n\
T1,10:00:00,10:05:00,StopArea:OCE87212027,2\n",
    );
    let de = feed_input(
        "de-db-gtfs",
        "DE",
        "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
8721202,Strassburg Hbf,48.5852,7.7342,1,\n\
8000191,Karlsruhe Hbf,49.0094,8.4021,1,\n",
        "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:00:00,8000191,1\n\
T1,09:15:00,09:20:00,8721202,2\n",
    );
    vec![fr, de]
}

fn aggregate(
    inputs: &[AggregateTargetInput],
    with_identity: bool,
) -> (
    MergedCityOutput,
    Option<CrossFeedIdentity>,
    Vec<aetrain_domain::Station>,
    Vec<aetrain_domain::TravelEdge>,
    ServicePatternArtifact,
) {
    let mut merged = merge_cities(inputs, "europe");
    let identity = with_identity
        .then(|| apply_cross_feed_identity(inputs, &mut merged, &BTreeMap::new(), None, "europe"));
    let remap = identity
        .as_ref()
        .map(|identity| identity.station_remap.clone())
        .unwrap_or_default();
    let stations =
        merge_stations(inputs, &merged.city_id_remap, &remap, "europe").expect("stations");
    let edges = merge_edges(inputs, &merged.city_id_remap);
    let services = merge_service_patterns(inputs, &merged.city_id_remap, &remap);
    (merged, identity, stations, edges, services)
}

#[test]
fn same_station_in_two_feeds_via_uic_unifies_cities_edges_and_service_stops() {
    let inputs = strasbourg_inputs();

    // Before: two feed-level cities under different names, no FR-DE edge.
    let (before_merged, _, _, before_edges, _) = aggregate(&inputs, false);
    let before_report = build_cross_border_report(&before_merged.cities, &before_edges, &[]);
    let before_fr_de = before_report
        .corridors
        .iter()
        .find(|record| record.country_a == "DE" && record.country_b == "FR")
        .map_or(0, |record| record.edge_count);
    assert_eq!(before_fr_de, 0, "feeds are disconnected before unification");

    // After: one canonical station and one city; both feeds' edges share it.
    let (merged, identity, stations, edges, services) = aggregate(&inputs, true);
    let identity = identity.expect("identity ran");
    assert_eq!(identity.station_report.stats.merged_by_uic_count, 1);
    assert_eq!(identity.station_remap.len(), 1);
    let strasbourg_stations = stations
        .iter()
        .filter(|station| station.display_name.contains("Stras"))
        .collect::<Vec<_>>();
    assert_eq!(
        strasbourg_stations.len(),
        1,
        "one canonical Strasbourg station"
    );
    let canonical = strasbourg_stations[0];
    assert!(
        canonical
            .aliases
            .iter()
            .any(|alias| alias.contains("Strassburg") || alias.contains("Strasbourg-Ville"))
    );
    assert!(
        canonical
            .source_refs
            .iter()
            .any(|source_ref| source_ref.source_id == "fr-sncf-gtfs")
            && canonical
                .source_refs
                .iter()
                .any(|source_ref| source_ref.source_id == "de-db-gtfs"),
        "provenance of both feed stops is kept: {:?}",
        canonical.source_refs
    );
    let strasbourg_cities = merged
        .cities
        .iter()
        .filter(|city| city.station_ids.contains(&canonical.station_id))
        .collect::<Vec<_>>();
    assert_eq!(strasbourg_cities.len(), 1, "one city holds the station");
    assert_eq!(strasbourg_cities[0].country_code, "FR");

    // Every service-pattern stop references a canonical station.
    let station_ids = stations
        .iter()
        .map(|station| station.station_id.clone())
        .collect::<BTreeSet<_>>();
    let mut stop_count = 0;
    for pattern in &services.patterns {
        for stop in &pattern.stops {
            if let Some(station_id) = &stop.station_id {
                stop_count += 1;
                assert!(
                    station_ids.contains(station_id),
                    "stop {station_id} must reference a canonical station"
                );
            }
        }
    }
    assert!(stop_count >= 4);

    // Edges from both feeds now meet at the unified city: cross-border edge.
    let report = build_cross_border_report(&merged.cities, &edges, &[]);
    let after_fr_de = report
        .corridors
        .iter()
        .find(|record| record.country_a == "DE" && record.country_b == "FR")
        .expect("DE-FR corridor");
    assert!(after_fr_de.edge_count >= 1, "{report:?}");
    assert!(after_fr_de.connected_directly);
    assert!(report.cross_border_edge_count > 0);
}

#[test]
fn edges_follow_the_city_remap_after_cross_feed_unification() {
    let inputs = strasbourg_inputs();
    let (merged, identity, _, edges, _) = aggregate(&inputs, true);
    let identity = identity.expect("identity ran");
    let city_ids = merged
        .cities
        .iter()
        .map(|city| city.city_id.clone())
        .collect::<BTreeSet<_>>();
    assert!(
        edges.iter().all(|edge| {
            city_ids.contains(&edge.from_city_id) && city_ids.contains(&edge.to_city_id)
        }),
        "no edge may reference a vanished feed-level city"
    );
    // The city folded away is redirectable.
    assert!(!identity.city_merges.is_empty());
    let (redirects, _) = build_city_id_redirects(
        &merged.cities,
        &merged.city_id_remap,
        &BTreeMap::new(),
        &identity.city_merges,
        None,
    );
    for vanished in identity.city_merges.keys() {
        assert!(redirects.contains_key(vanished.as_str()));
    }
}

#[test]
fn near_but_different_stations_stay_apart_in_feed_fixtures() {
    // Basel SBB (both feeds) and Basel Bad Bf (DB only), about 2 km apart.
    let ch = feed_input(
        "ch-sbb-gtfs",
        "CH",
        "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
Parent8500010,Basel SBB,47.5476,7.5896,1,\n\
Parent8503000,Zürich HB,47.3779,8.5403,1,\n",
        "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:00:00,Parent8500010,1\n\
T1,08:55:00,09:00:00,Parent8503000,2\n",
    );
    let de = feed_input(
        "de-db-gtfs",
        "DE",
        "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
85000109,Basel SBB,47.5477,7.5897,1,\n\
8500090,Basel Bad Bf,47.5675,7.6064,1,\n\
8000107,Freiburg Hbf,47.9977,7.8412,1,\n",
        "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
T1,08:00:00,08:00:00,8000107,1\n\
T1,08:50:00,08:52:00,85000109,2\n\
T1,08:58:00,09:00:00,8500090,3\n",
    );
    let inputs = vec![ch, de];
    let (_, identity, stations, _, _) = aggregate(&inputs, true);
    let identity = identity.expect("identity ran");
    let sbb_ids = stations
        .iter()
        .filter(|station| station.display_name == "Basel SBB")
        .count();
    let bad_ids = stations
        .iter()
        .filter(|station| station.display_name == "Basel Bad Bf")
        .count();
    assert_eq!(sbb_ids, 1, "the two Basel SBB stops unify");
    assert_eq!(bad_ids, 1, "Basel Bad Bf is its own station");
    assert!(
        identity.station_report.stats.merged_by_uic_count >= 1,
        "{:#?} {:#?}",
        identity.station_report,
        stations
            .iter()
            .map(|s| (s.station_id.to_string(), s.display_name.clone()))
            .collect::<Vec<_>>()
    );
    let merged_cluster = identity
        .station_report
        .canonical_stations
        .iter()
        .find(|provenance| provenance.display_name == "Basel SBB")
        .expect("Basel SBB cluster");
    assert!(
        merged_cluster
            .members
            .iter()
            .all(|member| member.display_name == "Basel SBB")
    );
}

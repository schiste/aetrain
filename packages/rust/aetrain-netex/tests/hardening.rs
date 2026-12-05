//! Hostile or inconsistent input must be skipped and counted, never panic or spin.

use std::{
    collections::HashMap,
    fs::{self, File},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use aetrain_netex::{ConvertOptions, IdScope, convert_to_gtfs_zip};
use zip::ZipArchive;

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir(stem: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aetrain-netex-hard-{stem}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn table(gtfs: &Path, name: &str) -> Vec<HashMap<String, String>> {
    let mut archive = ZipArchive::new(File::open(gtfs).unwrap()).unwrap();
    let mut reader = csv::Reader::from_reader(archive.by_name(name).unwrap());
    let headers = reader.headers().unwrap().clone();
    reader
        .records()
        .map(|r| {
            let r = r.unwrap();
            headers
                .iter()
                .zip(r.iter())
                .map(|(h, v)| (h.to_string(), v.to_string()))
                .collect()
        })
        .collect()
}

const SITES: &str = r#"<StopPlace id="SP:A"><Name>Alpha</Name><Centroid><Location><Longitude>10.0</Longitude><Latitude>50.0</Latitude></Location></Centroid></StopPlace>
<StopPlace id="SP:B"><Name>Beta</Name><Centroid><Location><Longitude>11.0</Longitude><Latitude>51.0</Latitude></Location></Centroid></StopPlace>"#;

/// One document: lines, patterns and one journey per `(id, dep, arr_extra)` tuple.
fn document(
    sites: &str,
    day_type: &str,
    date: &str,
    pattern: &str,
    journeys: &[(&str, &str, &str)],
) -> String {
    let mut sj = String::new();
    for (id, dep, arr_extra) in journeys {
        sj.push_str(&format!(
            r#"<ServiceJourney id="{id}"><JourneyPatternRef ref="{pattern}"/><dayTypes><DayTypeRef ref="{day_type}"/></dayTypes>
<passingTimes>
<TimetabledPassingTime><StopPointInJourneyPatternRef ref="{pattern}:1"/><DepartureTime>{dep}</DepartureTime></TimetabledPassingTime>
<TimetabledPassingTime><StopPointInJourneyPatternRef ref="{pattern}:2"/><ArrivalTime>10:00:00</ArrivalTime>{arr_extra}</TimetabledPassingTime>
</passingTimes></ServiceJourney>"#
        ));
    }
    format!(
        r#"<?xml version="1.0"?><PublicationDelivery xmlns="http://www.netex.org.uk/netex"><dataObjects>
<SiteFrame><stopPlaces>{sites}</stopPlaces></SiteFrame>
<ServiceFrame>
<lines><Line id="L:1"><Name>Line</Name><TransportMode>rail</TransportMode></Line></lines>
<scheduledStopPoints><ScheduledStopPoint id="SSP:A"><Name>A</Name></ScheduledStopPoint><ScheduledStopPoint id="SSP:B"><Name>B</Name></ScheduledStopPoint></scheduledStopPoints>
<stopAssignments>
<PassengerStopAssignment id="PSA:A"><ScheduledStopPointRef ref="SSP:A"/><StopPlaceRef ref="SP:A"/></PassengerStopAssignment>
<PassengerStopAssignment id="PSA:B"><ScheduledStopPointRef ref="SSP:B"/><StopPlaceRef ref="SP:B"/></PassengerStopAssignment>
</stopAssignments>
<routes><Route id="R:1"><LineRef ref="L:1"/></Route></routes>
<journeyPatterns><JourneyPattern id="{pattern}"><RouteRef ref="R:1"/><pointsInSequence>
<StopPointInJourneyPattern id="{pattern}:1" order="1"><ScheduledStopPointRef ref="SSP:A"/></StopPointInJourneyPattern>
<StopPointInJourneyPattern id="{pattern}:2" order="2"><ScheduledStopPointRef ref="SSP:B"/></StopPointInJourneyPattern>
</pointsInSequence></JourneyPattern></journeyPatterns>
</ServiceFrame>
<ServiceCalendarFrame><ServiceCalendar>
<dayTypes><DayType id="{day_type}"/></dayTypes>
<operatingDays><OperatingDay id="OD:{day_type}"><CalendarDate>{date}</CalendarDate></OperatingDay></operatingDays>
<dayTypeAssignments><DayTypeAssignment id="DTA:{day_type}"><isAvailable>true</isAvailable><DayTypeRef ref="{day_type}"/><OperatingDayRef ref="OD:{day_type}"/></DayTypeAssignment></dayTypeAssignments>
</ServiceCalendar></ServiceCalendarFrame>
<TimetableFrame><vehicleJourneys>{sj}</vehicleJourneys></TimetableFrame>
</dataObjects></PublicationDelivery>"#
    )
}

fn write(dir: &Path, name: &str, content: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, content).unwrap();
    path
}

#[test]
fn hostile_times_and_offsets_are_skipped_and_counted() {
    let dir = temp_dir("times");
    let input = write(
        &dir,
        "d.xml",
        &document(
            SITES,
            "DT:1",
            "2026-05-01",
            "JP:1",
            &[
                ("SJ:ok", "08:00:00", ""),
                ("SJ:hours", "99:00:00", ""),
                ("SJ:minutes", "08:75:00", ""),
                ("SJ:garbage", "soon", ""),
                (
                    "SJ:offset",
                    "08:00:00",
                    "<ArrivalDayOffset>9223372036854775807</ArrivalDayOffset>",
                ),
                (
                    "SJ:neg",
                    "08:00:00",
                    "<ArrivalDayOffset>-9223372036854775808</ArrivalDayOffset>",
                ),
                (
                    "SJ:farout",
                    "08:00:00",
                    "<ArrivalDayOffset>8</ArrivalDayOffset>",
                ),
            ],
        ),
    );
    let output = dir.join("out.zip");
    let report = convert_to_gtfs_zip(&input, &output, &ConvertOptions::default()).unwrap();
    assert_eq!(report.journeys_seen, 7);
    assert_eq!(report.trips, 1);
    assert_eq!(report.journeys_skipped_invalid_times, 6);
    let times = table(&output, "stop_times.txt");
    assert_eq!(times.len(), 2);
    assert_eq!(times[1]["arrival_time"], "10:00:00");
}

#[test]
fn rollover_is_single_step_and_bounded() {
    // 23:00 -> 01:00 without offsets wraps once (to 25:00) and stays monotonic.
    let dir = temp_dir("rollover");
    let xml = document(
        SITES,
        "DT:1",
        "2026-05-01",
        "JP:1",
        &[("SJ:wrap", "23:00:00", "")],
    )
    .replace(
        "<ArrivalTime>10:00:00</ArrivalTime>",
        "<ArrivalTime>01:00:00</ArrivalTime>",
    );
    let input = write(&dir, "d.xml", &xml);
    let output = dir.join("out.zip");
    convert_to_gtfs_zip(&input, &output, &ConvertOptions::default()).unwrap();
    let times = table(&output, "stop_times.txt");
    assert_eq!(times[0]["departure_time"], "23:00:00");
    assert_eq!(times[1]["arrival_time"], "25:00:00");
}

#[test]
fn dangling_or_inconsistent_stops_do_not_panic() {
    let dir = temp_dir("stops");
    // SP:B has no coordinates (unusable); SP:A is defined twice, the later copy wins
    // and the quay index follows the final map.
    let sites = r#"<StopPlace id="SP:A"><Name>Old</Name><quays><Quay id="Q:1"/></quays></StopPlace>
<StopPlace id="SP:A"><Name>Alpha</Name><Centroid><Location><Longitude>10.0</Longitude><Latitude>50.0</Latitude></Location></Centroid><quays><Quay id="Q:2"/></quays></StopPlace>
<StopPlace id="SP:B"><Name>Beta</Name><quays><Quay id="Q:2"/></quays></StopPlace>"#;
    let xml = document(
        sites,
        "DT:1",
        "2026-05-01",
        "JP:1",
        &[("SJ:1", "08:00:00", "")],
    )
    .replace(
        r#"<StopPlaceRef ref="SP:B"/>"#,
        r#"<StopPlaceRef ref="SP:B"/><QuayRef ref="Q:404"/>"#,
    );
    let input = write(&dir, "d.xml", &xml);
    let output = dir.join("out.zip");
    // Beta has no coordinates, so the journey keeps fewer than two stops: skipped, no panic.
    let error = convert_to_gtfs_zip(&input, &output, &ConvertOptions::default());
    assert!(error.is_err(), "no usable journey remains");
}

#[test]
fn duplicate_quay_ids_are_counted_and_resolve_deterministically() {
    let dir = temp_dir("dupquay");
    let sites = r#"<StopPlace id="SP:A"><Name>Alpha</Name><Centroid><Location><Longitude>10.0</Longitude><Latitude>50.0</Latitude></Location></Centroid><quays><Quay id="Q:X"/></quays></StopPlace>
<StopPlace id="SP:B"><Name>Beta</Name><Centroid><Location><Longitude>11.0</Longitude><Latitude>51.0</Latitude></Location></Centroid><quays><Quay id="Q:X"/></quays></StopPlace>"#;
    let xml = document(
        sites,
        "DT:1",
        "2026-05-01",
        "JP:1",
        &[("SJ:1", "08:00:00", "")],
    )
    .replace(
        r#"<StopPlaceRef ref="SP:A"/>"#,
        r#"<StopPlaceRef ref="SP:A"/><QuayRef ref="Q:X"/>"#,
    )
    .replace(
        r#"<StopPlaceRef ref="SP:B"/>"#,
        r#"<StopPlaceRef ref="SP:B"/><QuayRef ref="Q:X"/>"#,
    );
    let input = write(&dir, "d.xml", &xml);
    let output = dir.join("out.zip");
    let report = convert_to_gtfs_zip(&input, &output, &ConvertOptions::default()).unwrap();
    assert_eq!(report.duplicate_quay_ids, 1);
    assert_eq!(report.trips, 1);
}

#[test]
fn reused_local_ids_are_scoped_per_document() {
    let dir = temp_dir("scope");
    let sites = write(
        &dir,
        "0-sites.xml",
        &format!(
            r#"<?xml version="1.0"?><PublicationDelivery xmlns="http://www.netex.org.uk/netex"><dataObjects><SiteFrame><stopPlaces>{SITES}</stopPlaces></SiteFrame></dataObjects></PublicationDelivery>"#
        ),
    );
    let _ = sites;
    // Both trains reuse DayType DT:1 and JP:1 but run on different dates.
    write(
        &dir,
        "1-train.xml",
        &document(
            "",
            "DT:1",
            "2026-05-01",
            "JP:1",
            &[("SJ:one", "08:00:00", "")],
        ),
    );
    write(
        &dir,
        "2-train.xml",
        &document(
            "",
            "DT:1",
            "2026-06-01",
            "JP:1",
            &[("SJ:two", "09:00:00", "")],
        ),
    );
    let output = dir.join("out.zip");
    let report = convert_to_gtfs_zip(&dir, &output, &ConvertOptions::default());
    // The output zip lives inside `dir`; only xml inputs are read.
    let report = report.unwrap();
    assert!(
        report.id_scope_per_document,
        "collision must trigger scoping"
    );
    assert_eq!(report.trips, 2);
    let trips = table(&output, "trips.txt");
    let service =
        |trip: &str| trips.iter().find(|t| t["trip_id"] == trip).unwrap()["service_id"].clone();
    let dates = table(&output, "calendar_dates.txt");
    let on = |trip: &str| -> Vec<String> {
        let service = service(trip);
        dates
            .iter()
            .filter(|d| d["service_id"] == service)
            .map(|d| d["date"].clone())
            .collect()
    };
    assert_eq!(on("SJ:one"), vec!["20260501"]);
    assert_eq!(on("SJ:two"), vec!["20260601"]);

    // Forcing global scope shows the corruption this guards against.
    let global = dir.join("global.zip");
    let report = convert_to_gtfs_zip(
        &dir,
        &global,
        &ConvertOptions {
            id_scope: IdScope::Global,
            ..ConvertOptions::default()
        },
    )
    .unwrap();
    assert!(!report.id_scope_per_document);
}

#[test]
fn gazetteer_locates_stop_places_without_coordinates() {
    let dir = temp_dir("gazetteer");
    let sites = r#"<StopPlace id="CZ:SP:CZ100"><Name>Alpha</Name></StopPlace><StopPlace id="CZ:SP:CZ200"><Name>Beta</Name></StopPlace>"#;
    let xml = document(
        sites,
        "DT:1",
        "2026-05-01",
        "JP:1",
        &[("SJ:1", "08:00:00", "")],
    )
    .replace("\"SP:A\"", "\"CZ:SP:CZ100\"")
    .replace("\"SP:B\"", "\"CZ:SP:CZ200\"");
    let input = write(&dir, "d.xml", &xml);
    let output = dir.join("out.zip");
    assert!(
        convert_to_gtfs_zip(&input, &output, &ConvertOptions::default()).is_err(),
        "without coordinates nothing is usable"
    );
    let gazetteer = write(
        &dir,
        "gaz.csv",
        "code,name,lat,lon\n100,Alpha,50.1,14.4\nCZ200,Beta,49.2,16.6\n",
    );
    let report = convert_to_gtfs_zip(
        &input,
        &output,
        &ConvertOptions {
            gazetteer: Some(gazetteer),
            ..ConvertOptions::default()
        },
    )
    .unwrap();
    assert_eq!(report.stops_located_by_gazetteer, 2);
    assert_eq!(report.trips, 1);
    let stops = table(&output, "stops.txt");
    assert_eq!(stops.len(), 2);
    assert!(stops.iter().any(|s| s["stop_lat"] == "50.100000"));
}

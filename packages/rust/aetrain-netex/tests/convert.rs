use std::{
    collections::HashMap,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use aetrain_netex::{ConvertOptions, convert_to_gtfs_zip};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

type Row = HashMap<String, String>;

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir(stem: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "aetrain-netex-{stem}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn zip_dir(source: &Path, target: &Path, reverse: bool) {
    let mut names: Vec<_> = fs::read_dir(source)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    if reverse {
        names.reverse();
    }
    let mut zip = ZipWriter::new(File::create(target).unwrap());
    for name in names {
        zip.start_file(&name, SimpleFileOptions::default()).unwrap();
        zip.write_all(&fs::read(source.join(&name)).unwrap())
            .unwrap();
    }
    zip.finish().unwrap();
}

fn table(gtfs: &Path, name: &str) -> Vec<Row> {
    let mut archive = ZipArchive::new(File::open(gtfs).unwrap()).unwrap();
    let mut reader = csv::Reader::from_reader(archive.by_name(name).unwrap());
    let headers = reader.headers().unwrap().clone();
    reader
        .records()
        .map(|record| {
            let record = record.unwrap();
            headers
                .iter()
                .zip(record.iter())
                .map(|(h, v)| (h.to_string(), v.to_string()))
                .collect()
        })
        .collect()
}

fn find<'a>(rows: &'a [Row], key: &str, value: &str) -> &'a Row {
    rows.iter()
        .find(|row| row[key] == value)
        .unwrap_or_else(|| panic!("no row with {key}={value}"))
}

#[test]
fn epip_zip_converts_with_cross_file_references_and_any_entry_order() {
    let dir = temp_dir("epip");
    // Reverse entry order so the line/journeys file is read before sites and calendar:
    // references must resolve across files regardless of order.
    let input = dir.join("epip.zip");
    zip_dir(&fixture("epip"), &input, true);
    let output = dir.join("out/gtfs.zip");
    let report = convert_to_gtfs_zip(&input, &output, &ConvertOptions::default()).unwrap();

    assert_eq!(report.documents_read, 3);
    assert_eq!(report.journeys_seen, 4);
    assert_eq!(report.journeys_skipped_non_rail, 1, "bus journey filtered");
    assert_eq!(report.journeys_skipped_no_service_dates, 1);
    assert_eq!(report.trips, 2);

    // Stops: quay -> stop place parenting, direct stop place, unused places dropped.
    let stops = table(&output, "stops.txt");
    let alpha = find(&stops, "stop_id", "EP:StopPlace:A");
    assert_eq!(alpha["location_type"], "1");
    assert_eq!(alpha["stop_name"], "Alpha Central");
    assert_eq!(alpha["uic_code"], "8700001");
    let quay = find(&stops, "stop_id", "EP:Quay:A2");
    assert_eq!(quay["parent_station"], "EP:StopPlace:A");
    assert_eq!(quay["location_type"], "0");
    assert_eq!(quay["stop_name"], "Alpha Central");
    assert_eq!(quay["platform_code"], "2");
    // Quay without own coordinates inherits the stop place centroid.
    assert_eq!(quay["stop_lat"], "48.850000");
    let gamma = find(&stops, "stop_id", "EP:StopPlace:C");
    assert_eq!(gamma["location_type"], "0");
    assert_eq!(gamma["parent_station"], "");
    assert!(stops.iter().all(|s| s["stop_id"] != "EP:StopPlace:BUS"));
    assert!(
        stops.iter().all(|s| s["stop_id"] != "EP:Quay:A1"),
        "unused quay not emitted"
    );
    // Parents precede children so first-occurrence consumers see station names.
    let parent_pos = stops
        .iter()
        .position(|s| s["stop_id"] == "EP:StopPlace:A")
        .unwrap();
    let child_pos = stops
        .iter()
        .position(|s| s["stop_id"] == "EP:Quay:A2")
        .unwrap();
    assert!(parent_pos < child_pos);

    // Routes / agencies / mode mapping.
    let routes = table(&output, "routes.txt");
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0]["route_type"], "101");
    assert_eq!(routes[0]["agency_id"], "EP:Operator:RAIL");
    let agencies = table(&output, "agency.txt");
    assert_eq!(agencies.len(), 1);
    assert_eq!(agencies[0]["agency_name"], "Example Rail");

    // Trips + passing times across midnight.
    let trips = table(&output, "trips.txt");
    let night = find(&trips, "trip_id", "EP:SJ:night");
    assert_eq!(night["trip_headsign"], "Gamma Terminus");
    assert_eq!(night["trip_short_name"], "9001");
    let times = table(&output, "stop_times.txt");
    let night_times: Vec<&Row> = times
        .iter()
        .filter(|t| t["trip_id"] == "EP:SJ:night")
        .collect();
    assert_eq!(night_times.len(), 3);
    assert_eq!(night_times[0]["departure_time"], "23:30:00");
    assert_eq!(night_times[1]["arrival_time"], "23:55:00");
    assert_eq!(night_times[1]["departure_time"], "24:05:00");
    assert_eq!(night_times[2]["arrival_time"], "24:50:00");
    assert_eq!(night_times[0]["stop_id"], "EP:Quay:A2");
    assert_eq!(night_times[1]["stop_id"], "EP:Quay:B1");
    assert_eq!(night_times[2]["stop_id"], "EP:StopPlace:C");
    assert_eq!(
        night_times
            .iter()
            .map(|t| t["stop_sequence"].as_str())
            .collect::<Vec<_>>(),
        ["1", "2", "3"]
    );
    // No explicit offsets: wrap past midnight is inferred.
    let wrap: Vec<&Row> = times
        .iter()
        .filter(|t| t["trip_id"] == "EP:SJ:wrap")
        .collect();
    assert_eq!(wrap[1]["arrival_time"], "24:40:00");

    // Day types -> dates: Mon-Fri period minus the excluded Wednesday, plus the Sunday.
    let dates = table(&output, "calendar_dates.txt");
    let service_of = |trip: &str| find(&trips, "trip_id", trip)["service_id"].clone();
    let dates_of = |service: String| -> Vec<String> {
        dates
            .iter()
            .filter(|d| d["service_id"] == service)
            .map(|d| d["date"].clone())
            .collect()
    };
    assert_eq!(
        dates_of(service_of("EP:SJ:night")),
        ["20260302", "20260303", "20260305", "20260306"]
    );
    assert_eq!(dates_of(service_of("EP:SJ:wrap")), ["20260308"]);
    assert!(dates.iter().all(|d| d["exception_type"] == "1"));
    assert_eq!(report.service_dates, 5);
    assert_eq!(report.first_service_date.as_deref(), Some("20260302"));
    assert_eq!(report.last_service_date.as_deref(), Some("20260308"));
    assert_eq!(report.stations, 2);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn nordic_directory_input_with_submodes_ferry_filter_and_uic_bits() {
    let dir = temp_dir("nordic");
    let output = dir.join("gtfs.zip");
    let report =
        convert_to_gtfs_zip(&fixture("nordic"), &output, &ConvertOptions::default()).unwrap();
    assert_eq!(report.trips, 1);
    assert_eq!(
        report.journeys_skipped_non_rail, 1,
        "ferry excluded by default"
    );

    let routes = table(&output, "routes.txt");
    assert_eq!(routes.len(), 1);
    // Journey-level nightRail submode overrides the line's longDistance.
    assert_eq!(routes[0]["route_id"], "NSB:Line:L1~105");
    assert_eq!(routes[0]["route_short_name"], "R40");
    let stops = table(&output, "stops.txt");
    assert_eq!(
        find(&stops, "stop_id", "NSR:Quay:202")["parent_station"],
        "NSR:StopPlace:200"
    );
    // The multimodal parent site is not an emitted station.
    assert!(stops.iter().all(|s| s["stop_id"] != "NSR:StopPlace:201"));
    let trips = table(&output, "trips.txt");
    assert_eq!(
        trips[0]["trip_headsign"], "Bergen",
        "destination from the pattern point"
    );
    let times = table(&output, "stop_times.txt");
    assert_eq!(times[1]["arrival_time"], "30:30:00");

    // DayType A (two operating days) + B (UIC bits 11010 over 10..14 May).
    let dates: Vec<String> = table(&output, "calendar_dates.txt")
        .into_iter()
        .map(|d| d["date"].clone())
        .collect();
    assert_eq!(
        dates,
        ["20260501", "20260502", "20260510", "20260511", "20260513"]
    );

    // With ferries enabled the water line is kept with route_type 4.
    let ferry_output = dir.join("ferry.zip");
    let options = ConvertOptions {
        include_ferry: true,
        ..ConvertOptions::default()
    };
    let ferry_report = convert_to_gtfs_zip(&fixture("nordic"), &ferry_output, &options).unwrap();
    assert_eq!(ferry_report.trips, 2);
    let types: Vec<String> = table(&ferry_output, "routes.txt")
        .into_iter()
        .map(|r| r["route_type"].clone())
        .collect();
    assert!(types.contains(&"4".to_string()));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn nested_zip_deliveries_and_service_window() {
    let dir = temp_dir("nested");
    let inner = dir.join("inner.zip");
    zip_dir(&fixture("nordic"), &inner, false);
    let outer = dir.join("outer.zip");
    let mut zip = ZipWriter::new(File::create(&outer).unwrap());
    zip.start_file("operator-a.zip", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&fs::read(&inner).unwrap()).unwrap();
    zip.finish().unwrap();

    let options = ConvertOptions {
        service_start: aetrain_netex::parse_cli_date("2026-05-02"),
        service_end: aetrain_netex::parse_cli_date("2026-05-11"),
        ..ConvertOptions::default()
    };
    let output = dir.join("gtfs.zip");
    let report = convert_to_gtfs_zip(&outer, &output, &options).unwrap();
    assert_eq!(report.service_dates, 3);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn delivery_without_rail_is_an_error() {
    let dir = temp_dir("norail");
    let only_bus = dir.join("bus.xml");
    fs::write(
        &only_bus,
        r#"<PublicationDelivery><Line id="L"><TransportMode>bus</TransportMode></Line></PublicationDelivery>"#,
    )
    .unwrap();
    let result = convert_to_gtfs_zip(&only_bus, &dir.join("o.zip"), &ConvertOptions::default());
    assert!(result.is_err());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn dated_service_journeys_provide_service_dates() {
    let dir = temp_dir("dated");
    let output = dir.join("gtfs.zip");
    let report = convert_to_gtfs_zip(
        &fixture("nordic-dated"),
        &output,
        &ConvertOptions::default(),
    )
    .unwrap();
    assert_eq!(report.trips, 1);
    let dates: Vec<String> = table(&output, "calendar_dates.txt")
        .into_iter()
        .map(|d| d["date"].clone())
        .collect();
    // The cancelled DatedServiceJourney (2026-12-07) is excluded.
    assert_eq!(dates, ["20261205", "20261206"]);
    let _ = fs::remove_dir_all(dir);
}

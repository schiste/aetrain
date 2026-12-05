//! End-to-end tests over checked-in CIF fixtures (80-column records).

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{BufReader, Cursor},
};

use aetrain_cif::{
    ConvertOptions, GtfsFeed, PassengerFilter, convert_bytes, parse_msn, parse_schedules,
    records::{BankHolidayRule, LocationKind, Stp},
};
use time::{Date, Duration, Month, Weekday};

const MCA: &[u8] = include_bytes!("fixtures/timetable.mca");
const MSN: &[u8] = include_bytes!("fixtures/stations.msn");
const NAPTAN: &[u8] = include_bytes!("fixtures/naptan-rail.csv");
const UPDATE_BASE: &[u8] = include_bytes!("fixtures/update-base.mca");
const UPDATE_DELTA: &[u8] = include_bytes!("fixtures/update-delta.mca");

fn date(y: i32, m: u8, d: u8) -> Date {
    Date::from_calendar_date(y, Month::try_from(m).unwrap(), d).unwrap()
}

fn convert(options: &ConvertOptions) -> (GtfsFeed, aetrain_cif::ConvertSummary) {
    convert_bytes(&[MCA], MSN, NAPTAN, options).unwrap()
}

/// Parses a GTFS CSV file into rows keyed by header name.
fn rows(feed: &GtfsFeed, file: &str) -> Vec<BTreeMap<String, String>> {
    let mut reader = csv::Reader::from_reader(feed.files[file].as_bytes());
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

/// Expands the GTFS calendar of `service_id` into concrete dates.
fn service_dates(feed: &GtfsFeed, service_id: &str) -> BTreeSet<Date> {
    let calendar = rows(feed, "calendar.txt")
        .into_iter()
        .find(|row| row["service_id"] == service_id)
        .expect("calendar row");
    let parse = |text: &str| {
        date(
            text[0..4].parse().unwrap(),
            text[4..6].parse().unwrap(),
            text[6..8].parse().unwrap(),
        )
    };
    let (start, end) = (parse(&calendar["start_date"]), parse(&calendar["end_date"]));
    let names = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    let removed = rows(feed, "calendar_dates.txt")
        .into_iter()
        .filter(|row| row["service_id"] == service_id && row["exception_type"] == "2")
        .map(|row| parse(&row["date"]))
        .collect::<BTreeSet<_>>();
    let mut dates = BTreeSet::new();
    let mut day = start;
    while day <= end {
        if calendar[names[day.weekday().number_days_from_monday() as usize]] == "1"
            && !removed.contains(&day)
        {
            dates.insert(day);
        }
        day += Duration::days(1);
    }
    dates
}

/// Dates served by every trip whose id starts with `uid-`, grouped by trip id.
fn trips_for_uid(feed: &GtfsFeed, uid: &str) -> BTreeMap<String, BTreeSet<Date>> {
    rows(feed, "trips.txt")
        .into_iter()
        .filter(|row| row["trip_id"].starts_with(&format!("{uid}-")))
        .map(|row| {
            (
                row["trip_id"].clone(),
                service_dates(feed, &row["service_id"]),
            )
        })
        .collect()
}

fn all_dates_for_uid(feed: &GtfsFeed, uid: &str) -> BTreeSet<Date> {
    trips_for_uid(feed, uid).into_values().flatten().collect()
}

fn stop_times(feed: &GtfsFeed, trip_id: &str) -> Vec<(String, String, String)> {
    let mut times = rows(feed, "stop_times.txt")
        .into_iter()
        .filter(|row| row["trip_id"] == trip_id)
        .map(|row| {
            (
                row["stop_sequence"].parse::<u32>().unwrap(),
                row["stop_id"].clone(),
                row["arrival_time"].clone(),
                row["departure_time"].clone(),
            )
        })
        .collect::<Vec<_>>();
    times.sort();
    times
        .into_iter()
        .map(|(_, stop, arrival, departure)| (stop, arrival, departure))
        .collect()
}

fn trip_with_prefix(feed: &GtfsFeed, prefix: &str) -> String {
    rows(feed, "trips.txt")
        .into_iter()
        .map(|row| row["trip_id"].clone())
        .find(|id| id.starts_with(prefix))
        .unwrap_or_else(|| panic!("no trip with prefix {prefix}"))
}

#[test]
fn fixtures_use_80_column_records() {
    for fixture in [MCA, UPDATE_BASE, UPDATE_DELTA] {
        for line in std::str::from_utf8(fixture).unwrap().lines() {
            assert_eq!(line.len(), 80, "bad record width: {line:?}");
        }
    }
}

#[test]
fn parses_record_fields() {
    let filter = PassengerFilter {
        include_bus_and_ship: false,
    };
    let parsed = parse_schedules(BufReader::new(Cursor::new(MCA)), &filter, 0).unwrap();
    assert_eq!(parsed.header.extract_date, Some(date(2026, 1, 5)));
    let base = parsed
        .schedules
        .iter()
        .find(|s| s.uid == "A00001" && s.stp == Stp::Permanent)
        .unwrap();
    assert_eq!(base.date_from, date(2026, 1, 5));
    assert_eq!(base.date_to, date(2026, 4, 10));
    assert_eq!(base.days, 0b0011111); // Mon-Fri
    assert_eq!(base.bank_holiday, BankHolidayRule::NotOnBankHoliday);
    assert_eq!(base.atoc, "GR");
    assert_eq!(base.locations.len(), 6);
    assert_eq!(base.locations[0].kind, LocationKind::Origin);
    assert_eq!(base.locations[0].public_departure, Some(8 * 3600));
    // Passing point: pass time only.
    assert!(!base.locations[1].is_public_stop());
    assert_eq!(base.locations[1].working_pass, Some(8 * 3600 + 33 * 60));
    // Half-minute working time on an intermediate stop.
    assert_eq!(
        base.locations[4].working_arrival,
        Some(9 * 3600 + 25 * 60 + 30)
    );
    assert_eq!(base.locations[4].public_arrival, Some(9 * 3600 + 25 * 60));
    assert_eq!(base.locations[5].kind, LocationKind::Terminus);
    // Freight keeps its header but not its locations.
    let freight = parsed.schedules.iter().find(|s| s.uid == "D00004").unwrap();
    assert!(!freight.has_locations && freight.locations.is_empty());
    // Cancellations never carry locations.
    assert!(
        parsed
            .schedules
            .iter()
            .filter(|s| s.stp == Stp::Cancel)
            .all(|s| s.locations.is_empty())
    );
}

#[test]
fn parses_msn_station_records() {
    let stations = parse_msn(BufReader::new(Cursor::new(MSN))).unwrap();
    assert_eq!(stations.len(), 8); // FILE-SPEC header and L alias skipped
    let kgx = stations.iter().find(|s| s.crs == "KGX").unwrap();
    assert_eq!(kgx.tiploc, "KNGX");
    assert_eq!(kgx.name, "LONDON KINGS CROSS");
}

#[test]
fn permanent_schedule_runs_on_weekdays_except_bank_holiday_monday() {
    let (feed, _) = convert(&ConvertOptions::default());
    let dates = all_dates_for_uid(&feed, "A00001");
    // Easter Monday 2026-04-06 is excluded by the X bank-holiday rule.
    assert!(!dates.contains(&date(2026, 4, 6)));
    assert!(dates.contains(&date(2026, 4, 7)));
    // Weekends never run.
    assert!(
        dates
            .iter()
            .all(|d| !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday))
    );
    // Other Mondays do.
    assert!(dates.contains(&date(2026, 1, 5)));
    assert!(dates.contains(&date(2026, 3, 30)));
}

#[test]
fn bank_holiday_rule_follows_the_supplied_calendar() {
    let options = ConvertOptions {
        bank_holidays: Some(BTreeSet::from([date(2026, 1, 12)])),
        ..ConvertOptions::default()
    };
    let (feed, _) = convert(&options);
    let dates = all_dates_for_uid(&feed, "A00001");
    assert!(!dates.contains(&date(2026, 1, 12)));
    // With a custom list, Easter Monday runs again.
    assert!(dates.contains(&date(2026, 4, 6)));
}

#[test]
fn overlay_replaces_permanent_on_its_dates_only() {
    let (feed, _) = convert(&ConvertOptions::default());
    let trips = trips_for_uid(&feed, "A00001");
    let overlay_id = trips.keys().find(|id| id.ends_with("-O")).unwrap().clone();
    let base_id = trips.keys().find(|id| id.ends_with("-P")).unwrap().clone();
    let overlay_dates = &trips[&overlay_id];
    // Week of 2026-02-02..06 except the cancelled Wednesday 02-04.
    assert_eq!(
        overlay_dates.iter().copied().collect::<Vec<_>>(),
        vec![
            date(2026, 2, 2),
            date(2026, 2, 3),
            date(2026, 2, 5),
            date(2026, 2, 6)
        ]
    );
    // The permanent schedule never runs on an overlaid or cancelled date.
    let base_dates = &trips[&base_id];
    for day in [2, 3, 4, 5, 6] {
        assert!(!base_dates.contains(&date(2026, 2, day)));
    }
    assert!(base_dates.contains(&date(2026, 2, 9)));
    // Times differ between overlay and base.
    assert_eq!(stop_times(&feed, &overlay_id)[0].2, "08:15:00");
    assert_eq!(stop_times(&feed, &base_id)[0].2, "08:00:00");
}

#[test]
fn cancellation_removes_single_dates_from_base_and_overlay() {
    let (feed, _) = convert(&ConvertOptions::default());
    let all = all_dates_for_uid(&feed, "A00001");
    // Tue 2026-02-10 cancelled from the permanent schedule.
    assert!(!all.contains(&date(2026, 2, 10)));
    assert!(all.contains(&date(2026, 2, 9)));
    assert!(all.contains(&date(2026, 2, 11)));
    // Wed 2026-02-04 cancelled although an overlay also covers it: C beats O.
    assert!(!all.contains(&date(2026, 2, 4)));
    // No trip is emitted for the cancellation itself.
    assert!(
        trips_for_uid(&feed, "A00001")
            .keys()
            .all(|id| !id.ends_with("-C"))
    );
}

#[test]
fn new_stp_schedule_runs_only_on_its_single_date() {
    let (feed, _) = convert(&ConvertOptions::default());
    let dates = all_dates_for_uid(&feed, "B00002");
    assert_eq!(dates, BTreeSet::from([date(2026, 1, 31)]));
    assert_eq!(date(2026, 1, 31).weekday(), Weekday::Saturday);
}

#[test]
fn days_mask_overlay_applies_only_on_matching_weekdays() {
    let (feed, _) = convert(&ConvertOptions::default());
    let trips = trips_for_uid(&feed, "I00009");
    let overlay = trips.iter().find(|(id, _)| id.ends_with("-O")).unwrap().1;
    let base = trips.iter().find(|(id, _)| id.ends_with("-P")).unwrap().1;
    // Overlay: weekends of 2026-01-10/11 and 17/18 only.
    assert_eq!(
        overlay.iter().copied().collect::<Vec<_>>(),
        vec![
            date(2026, 1, 10),
            date(2026, 1, 11),
            date(2026, 1, 17),
            date(2026, 1, 18)
        ]
    );
    // Permanent keeps all weekdays and loses exactly the overlaid weekend days.
    assert_eq!(base.len(), 10);
    assert!(
        base.iter()
            .all(|d| !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday))
    );
}

#[test]
fn passing_points_and_operational_stops_are_not_calling_points() {
    let (feed, _) = convert(&ConvertOptions::default());
    let trip = trip_with_prefix(&feed, "A00001-260105-P");
    let stops = stop_times(&feed, &trip)
        .into_iter()
        .map(|(stop, _, _)| stop)
        .collect::<Vec<_>>();
    // Peterborough (pass only) and the unmapped timing point are absent.
    assert_eq!(stops, vec!["KGX", "DON", "YRK", "NCL"]);
    // H00008 has an operational stop at Peterborough with no public time.
    let h = trip_with_prefix(&feed, "H00008-");
    let stops = stop_times(&feed, &h)
        .into_iter()
        .map(|(stop, _, _)| stop)
        .collect::<Vec<_>>();
    assert_eq!(stops, vec!["KGX", "YRK"]);
}

#[test]
fn public_times_are_used_for_stop_times() {
    let (feed, _) = convert(&ConvertOptions::default());
    let trip = trip_with_prefix(&feed, "A00001-260105-P");
    let stops = stop_times(&feed, &trip);
    assert_eq!(
        stops[0],
        ("KGX".into(), "08:00:00".into(), "08:00:00".into())
    );
    assert_eq!(
        stops[1],
        ("DON".into(), "09:05:00".into(), "09:07:00".into())
    );
    // Working time 09:25H has a half minute; the public time does not.
    assert_eq!(
        stops[2],
        ("YRK".into(), "09:25:00".into(), "09:27:00".into())
    );
    assert_eq!(
        stops[3],
        ("NCL".into(), "10:10:00".into(), "10:10:00".into())
    );
}

#[test]
fn services_crossing_midnight_use_times_beyond_24_hours() {
    let (feed, _) = convert(&ConvertOptions::default());
    let trip = trip_with_prefix(&feed, "C00003-");
    let stops = stop_times(&feed, &trip);
    assert_eq!(
        stops[0],
        ("YRK".into(), "23:30:00".into(), "23:30:00".into())
    );
    assert_eq!(
        stops[1],
        ("NCL".into(), "24:10:00".into(), "24:12:00".into())
    );
    assert_eq!(
        stops[2],
        ("EDB".into(), "25:45:00".into(), "25:45:00".into())
    );
    // The running dates are the dates of origin departure, all 7 of them.
    assert_eq!(all_dates_for_uid(&feed, "C00003").len(), 7);
}

#[test]
fn non_passenger_and_ecs_services_are_filtered_out() {
    let (feed, summary) = convert(&ConvertOptions::default());
    let trip_ids = rows(&feed, "trips.txt")
        .into_iter()
        .map(|row| row["trip_id"].clone())
        .collect::<Vec<_>>();
    for uid in ["D00004", "E00005", "F00006"] {
        assert!(
            trip_ids.iter().all(|id| !id.starts_with(uid)),
            "{uid} must be filtered"
        );
    }
    assert!(summary.trips > 0);
}

#[test]
fn bus_services_can_be_opted_in() {
    let options = ConvertOptions {
        include_bus_and_ship: true,
        ..ConvertOptions::default()
    };
    let (feed, _) = convert(&options);
    assert!(
        rows(&feed, "trips.txt")
            .iter()
            .any(|row| row["trip_id"].starts_with("F00006"))
    );
}

#[test]
fn stations_without_coordinates_are_dropped_and_counted() {
    let (feed, summary) = convert(&ConvertOptions::default());
    let trip = trip_with_prefix(&feed, "G00007-");
    let stops = stop_times(&feed, &trip)
        .into_iter()
        .map(|(stop, _, _)| stop)
        .collect::<Vec<_>>();
    assert_eq!(stops, vec!["KGX", "YRK"]);
    assert_eq!(summary.dropped_stop_times_no_coordinates, 1);
}

#[test]
fn stops_are_keyed_by_crs_with_naptan_coordinates() {
    let (feed, summary) = convert(&ConvertOptions::default());
    let stops = rows(&feed, "stops.txt");
    let ids = stops
        .iter()
        .map(|row| row["stop_id"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids, vec!["DON", "EDB", "KGX", "NCL", "YRK"]);
    let york = stops.iter().find(|row| row["stop_id"] == "YRK").unwrap();
    // York's primary TIPLOC (not the subsidiary one) supplies coordinates; the
    // " Rail Station" suffix is stripped.
    assert_eq!(york["stop_name"], "York");
    assert_eq!(york["stop_lat"], "53.958000");
    assert_eq!(york["stop_lon"], "-1.093000");
    assert_eq!(summary.stops, 5);
    let kgx = stops.iter().find(|row| row["stop_id"] == "KGX").unwrap();
    assert_eq!(kgx["stop_name"], "London Kings Cross");
}

#[test]
fn routes_and_agencies_follow_atoc_codes() {
    let (feed, _) = convert(&ConvertOptions::default());
    let agencies = rows(&feed, "agency.txt")
        .into_iter()
        .map(|row| row["agency_id"].clone())
        .collect::<Vec<_>>();
    assert!(agencies.contains(&"GR".to_string()));
    assert!(agencies.contains(&"XC".to_string()));
    let routes = rows(&feed, "routes.txt");
    let gr = routes
        .iter()
        .find(|row| row["route_id"] == "GR-KGX-NCL")
        .unwrap();
    assert_eq!(gr["route_type"], "2");
    assert_eq!(gr["route_long_name"], "London Kings Cross - Newcastle");
}

#[test]
fn identical_date_sets_share_a_service() {
    let (feed, summary) = convert(&ConvertOptions::default());
    let services = rows(&feed, "calendar.txt");
    let ids = services
        .iter()
        .map(|row| row["service_id"].clone())
        .collect::<BTreeSet<_>>();
    assert_eq!(ids.len(), services.len());
    assert_eq!(summary.services, services.len());
    // G00007 and H00008 run Mon-Fri 05..09 January and so share one service id.
    let g = rows(&feed, "trips.txt")
        .into_iter()
        .find(|r| r["trip_id"].starts_with("G00007"))
        .unwrap();
    let h = rows(&feed, "trips.txt")
        .into_iter()
        .find(|r| r["trip_id"].starts_with("H00008"))
        .unwrap();
    assert_eq!(g["service_id"], h["service_id"]);
}

#[test]
fn delete_transaction_in_a_later_file_replaces_the_schedule() {
    let (feed, _) = convert_bytes(
        &[UPDATE_BASE, UPDATE_DELTA],
        MSN,
        NAPTAN,
        &ConvertOptions::default(),
    )
    .unwrap();
    let trips = rows(&feed, "trips.txt");
    let j = trips
        .iter()
        .filter(|row| row["trip_id"].starts_with("J00010-"))
        .collect::<Vec<_>>();
    assert_eq!(j.len(), 1, "base copy must be superseded");
    let times = stop_times(&feed, &j[0]["trip_id"]);
    assert_eq!(times[0].2, "09:10:00");
}

#[test]
fn conversion_is_deterministic() {
    let (first, _) = convert(&ConvertOptions::default());
    let (second, _) = convert(&ConvertOptions::default());
    assert_eq!(first.files, second.files);
}

#[test]
fn explicit_window_clips_running_dates() {
    let options = ConvertOptions {
        window: Some((date(2026, 1, 12), date(2026, 1, 16))),
        ..ConvertOptions::default()
    };
    let (feed, summary) = convert(&options);
    let dates = all_dates_for_uid(&feed, "A00001");
    assert_eq!(dates.first(), Some(&date(2026, 1, 12)));
    assert_eq!(dates.last(), Some(&date(2026, 1, 16)));
    assert_eq!(summary.window_start.as_deref(), Some("20260112"));
}

#[test]
fn zip_output_is_a_valid_deterministic_archive() {
    let dir = std::env::temp_dir().join(format!("aetrain-cif-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (feed, _) = convert(&ConvertOptions::default());
    let a = dir.join("a.zip");
    let b = dir.join("b.zip");
    aetrain_cif::write_gtfs_zip(&feed, &a).unwrap();
    aetrain_cif::write_gtfs_zip(&feed, &b).unwrap();
    assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
    let archive = zip::ZipArchive::new(std::fs::File::open(&a).unwrap()).unwrap();
    assert_eq!(archive.len(), feed.files.len());
    std::fs::remove_dir_all(&dir).unwrap();
}

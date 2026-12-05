//! GTFS generation from resolved CIF schedules.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
};

use sha2::{Digest, Sha256};
use time::{Date, Duration};

use crate::{
    ConvertOptions,
    records::{CifHeader, Location, LocationKind, MsnStation, Schedule},
    schedule::{RunningCalendar, default_bank_holiday_mondays, resolve_effective_schedules},
};

/// Coordinates and display name for one CRS-keyed station.
#[derive(Clone, Debug, PartialEq)]
pub struct StationInfo {
    pub crs: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
}

/// A NaPTAN rail access area row (`9100<TIPLOC>`).
#[derive(Clone, Debug, PartialEq)]
pub struct NaptanRail {
    pub tiploc: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
}

/// Counts reported after a conversion.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConvertSummary {
    pub schedules_parsed: usize,
    pub effective_schedules: usize,
    pub trips: usize,
    pub stops: usize,
    pub routes: usize,
    pub services: usize,
    pub stop_times: usize,
    pub window_start: Option<String>,
    pub window_end: Option<String>,
    pub dropped_trips_too_few_stops: usize,
    pub dropped_stop_times_unmapped_tiploc: usize,
    pub dropped_stop_times_no_coordinates: usize,
}

impl fmt::Display for ConvertSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "schedules={} effective={} trips={} routes={} services={} stops={} stop_times={} window={}..{} dropped_trips_too_few_stops={} dropped_unmapped_tiploc_stop_times={} dropped_no_coordinate_stop_times={}",
            self.schedules_parsed,
            self.effective_schedules,
            self.trips,
            self.routes,
            self.services,
            self.stops,
            self.stop_times,
            self.window_start.as_deref().unwrap_or("-"),
            self.window_end.as_deref().unwrap_or("-"),
            self.dropped_trips_too_few_stops,
            self.dropped_stop_times_unmapped_tiploc,
            self.dropped_stop_times_no_coordinates,
        )
    }
}

/// In-memory GTFS file set (file name -> CSV text).
#[derive(Clone, Debug, Default)]
pub struct GtfsFeed {
    pub files: BTreeMap<&'static str, String>,
}

/// TIPLOC -> CRS plus coordinates, merged from MSN and NaPTAN.
pub struct StationIndex {
    tiploc_to_crs: HashMap<String, String>,
    stations: BTreeMap<String, StationInfo>,
}

fn title_case(name: &str) -> String {
    name.split_whitespace()
        .map(|word| {
            let lower = word.to_lowercase();
            let mut chars = lower.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl StationIndex {
    pub fn new(msn: &[MsnStation], naptan: &[NaptanRail]) -> Self {
        let naptan_by_tiploc: HashMap<&str, &NaptanRail> = naptan
            .iter()
            .map(|row| (row.tiploc.as_str(), row))
            .collect();
        let mut tiploc_to_crs = HashMap::new();
        let mut stations: BTreeMap<String, StationInfo> = BTreeMap::new();
        for row in msn {
            tiploc_to_crs
                .entry(row.tiploc.clone())
                .or_insert_with(|| row.crs.clone());
            if stations.contains_key(&row.crs) {
                continue;
            }
            // Prefer the first MSN TIPLOC of this CRS that NaPTAN can locate.
            let located = msn
                .iter()
                .filter(|other| other.crs == row.crs)
                .find_map(|other| naptan_by_tiploc.get(other.tiploc.as_str()).copied());
            if let Some(found) = located {
                stations.insert(
                    row.crs.clone(),
                    StationInfo {
                        crs: row.crs.clone(),
                        name: if found.name.is_empty() {
                            title_case(&row.name)
                        } else {
                            found.name.clone()
                        },
                        lat: found.lat,
                        lon: found.lon,
                    },
                );
            }
        }
        Self {
            tiploc_to_crs,
            stations,
        }
    }

    pub fn crs_for(&self, tiploc: &str) -> Option<&str> {
        self.tiploc_to_crs.get(tiploc).map(String::as_str)
    }

    pub fn station(&self, crs: &str) -> Option<&StationInfo> {
        self.stations.get(crs)
    }
}

#[derive(Clone, Debug)]
struct StopTime {
    crs: String,
    arrival: u32,
    departure: u32,
}

/// Collapses a schedule's public calling points into GTFS stop times with
/// day-rollover applied, so services crossing midnight yield times >= 24:00.
fn build_stop_times(
    locations: &[Location],
    index: &StationIndex,
    summary: &mut ConvertSummary,
) -> Vec<StopTime> {
    let mut stops: Vec<StopTime> = Vec::new();
    let mut day_offset = 0u32;
    let mut last = 0u32;
    for location in locations {
        if !location.is_public_stop() {
            continue; // passing point or operational stop
        }
        let Some(crs) = index.crs_for(&location.tiploc) else {
            summary.dropped_stop_times_unmapped_tiploc += 1;
            continue;
        };
        if index.station(crs).is_none() {
            summary.dropped_stop_times_no_coordinates += 1;
            continue;
        }
        let (public_arrival, public_departure) = match location.kind {
            LocationKind::Origin => (location.public_departure, location.public_departure),
            LocationKind::Terminus => (location.public_arrival, location.public_arrival),
            LocationKind::Intermediate => (
                location.public_arrival.or(location.public_departure),
                location.public_departure.or(location.public_arrival),
            ),
        };
        let (Some(arrival), Some(departure)) = (public_arrival, public_departure) else {
            continue;
        };
        let mut resolve = |time: u32| {
            let mut absolute = time + day_offset * 86_400;
            if absolute < last {
                day_offset += 1;
                absolute = time + day_offset * 86_400;
            }
            last = absolute;
            absolute
        };
        let arrival = resolve(arrival);
        let departure = resolve(departure);
        if let Some(previous) = stops.last_mut()
            && previous.crs == crs
        {
            previous.departure = departure;
            continue;
        }
        stops.push(StopTime {
            crs: crs.to_string(),
            arrival,
            departure,
        });
    }
    stops
}

fn gtfs_time(seconds: u32) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        (seconds % 3600) / 60,
        seconds % 60
    )
}

fn gtfs_date(date: Date) -> String {
    format!(
        "{:04}{:02}{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

fn csv_escape(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn csv_line(fields: &[&str]) -> String {
    let mut line = fields
        .iter()
        .map(|field| csv_escape(field))
        .collect::<Vec<_>>()
        .join(",");
    line.push('\n');
    line
}

fn service_id(dates: &BTreeSet<Date>) -> String {
    let mut hasher = Sha256::new();
    for date in dates {
        hasher.update(gtfs_date(*date).as_bytes());
        hasher.update(b",");
    }
    format!("S{}", &hex::encode(hasher.finalize())[..12])
}

/// Chooses the effective date window.
fn window_for(
    header: &CifHeader,
    schedules: &[Schedule],
    options: &ConvertOptions,
) -> Option<(Date, Date)> {
    if let Some(window) = options.window {
        return Some(window);
    }
    let data_start = schedules.iter().map(|s| s.date_from).min()?;
    let data_end = schedules.iter().map(|s| s.date_to).max()?;
    let start = header
        .extract_date
        .map_or(data_start, |extract| extract.max(data_start));
    let end = data_end.min(start.checked_add(Duration::days(options.max_window_days))?);
    (start <= end).then_some((start, end))
}

/// Builds the GTFS feed for already-parsed schedules.
pub fn build_gtfs(
    header: &CifHeader,
    schedules: &[Schedule],
    index: &StationIndex,
    options: &ConvertOptions,
) -> (GtfsFeed, ConvertSummary) {
    let mut summary = ConvertSummary {
        schedules_parsed: schedules.len(),
        ..ConvertSummary::default()
    };
    let mut feed = GtfsFeed::default();

    let window = window_for(header, schedules, options);
    let calendar = window.map(|(window_start, window_end)| RunningCalendar {
        bank_holidays: options
            .bank_holidays
            .clone()
            .unwrap_or_else(default_bank_holiday_mondays),
        glasgow_holidays: options.glasgow_holidays.clone(),
        window_start,
        window_end,
    });
    summary.window_start = window.map(|(start, _)| gtfs_date(start));
    summary.window_end = window.map(|(_, end)| gtfs_date(end));

    let effective = match &calendar {
        Some(calendar) => resolve_effective_schedules(schedules, calendar),
        None => Vec::new(),
    };
    summary.effective_schedules = effective.len();

    let mut trips = String::from("route_id,service_id,trip_id,trip_headsign,trip_short_name\n");
    let mut stop_times = String::from(
        "trip_id,arrival_time,departure_time,stop_id,stop_sequence,pickup_type,drop_off_type\n",
    );
    let mut routes: BTreeMap<String, (String, String)> = BTreeMap::new(); // id -> (agency, long name)
    let mut agencies: BTreeSet<String> = BTreeSet::new();
    let mut services: BTreeMap<String, BTreeSet<Date>> = BTreeMap::new();
    let mut used_stops: BTreeSet<String> = BTreeSet::new();
    let mut trip_ids: BTreeSet<String> = BTreeSet::new();

    for item in &effective {
        let schedule = item.schedule;
        let stops = build_stop_times(&schedule.locations, index, &mut summary);
        if stops.len() < 2 {
            summary.dropped_trips_too_few_stops += 1;
            continue;
        }
        let first = &stops[0];
        let last = &stops[stops.len() - 1];
        let atoc = if schedule.atoc.is_empty() {
            "UNK".to_string()
        } else {
            schedule.atoc.clone()
        };
        agencies.insert(atoc.clone());
        let route_id = format!("{atoc}-{}-{}", first.crs, last.crs);
        let first_name = index.station(&first.crs).map_or("", |s| s.name.as_str());
        let last_name = index.station(&last.crs).map_or("", |s| s.name.as_str());
        routes
            .entry(route_id.clone())
            .or_insert_with(|| (atoc.clone(), format!("{first_name} - {last_name}")));

        let sid = service_id(&item.dates);
        services
            .entry(sid.clone())
            .or_insert_with(|| item.dates.clone());

        let mut trip_id = format!(
            "{}-{}-{}",
            schedule.uid,
            schedule.date_from.year() % 100 * 10_000
                + i32::from(u8::from(schedule.date_from.month())) * 100
                + i32::from(schedule.date_from.day()),
            schedule.stp.as_char()
        );
        // Schedules sharing UID+start+STP were de-duplicated while parsing;
        // keep ids unique regardless.
        while !trip_ids.insert(trip_id.clone()) {
            trip_id.push('x');
        }
        trips.push_str(&csv_line(&[
            &route_id,
            &sid,
            &trip_id,
            last_name,
            &schedule.identity,
        ]));
        for (sequence, stop) in stops.iter().enumerate() {
            used_stops.insert(stop.crs.clone());
            let pickup = if sequence + 1 == stops.len() {
                "1"
            } else {
                "0"
            };
            let drop_off = if sequence == 0 { "1" } else { "0" };
            stop_times.push_str(&csv_line(&[
                &trip_id,
                &gtfs_time(stop.arrival),
                &gtfs_time(stop.departure),
                &stop.crs,
                &(sequence + 1).to_string(),
                pickup,
                drop_off,
            ]));
            summary.stop_times += 1;
        }
        summary.trips += 1;
    }

    let mut agency_txt = String::from("agency_id,agency_name,agency_url,agency_timezone\n");
    for atoc in &agencies {
        agency_txt.push_str(&csv_line(&[
            atoc,
            atoc,
            "https://www.nationalrail.co.uk/",
            "Europe/London",
        ]));
    }
    let mut routes_txt =
        String::from("route_id,agency_id,route_short_name,route_long_name,route_type\n");
    for (route_id, (agency, long_name)) in &routes {
        routes_txt.push_str(&csv_line(&[route_id, agency, agency, long_name, "2"]));
    }
    let mut stops_txt = String::from("stop_id,stop_name,stop_lat,stop_lon\n");
    for crs in &used_stops {
        if let Some(station) = index.station(crs) {
            stops_txt.push_str(&csv_line(&[
                crs,
                &station.name,
                &format!("{:.6}", station.lat),
                &format!("{:.6}", station.lon),
            ]));
        }
    }
    let mut calendar_txt = String::from(
        "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\n",
    );
    let mut calendar_dates_txt = String::from("service_id,date,exception_type\n");
    for (sid, dates) in &services {
        let (Some(&start), Some(&end)) = (dates.first(), dates.last()) else {
            continue;
        };
        let mut flags = [false; 7];
        for date in dates {
            flags[date.weekday().number_days_from_monday() as usize] = true;
        }
        let flag = |on: bool| if on { "1" } else { "0" };
        calendar_txt.push_str(&csv_line(&[
            sid,
            flag(flags[0]),
            flag(flags[1]),
            flag(flags[2]),
            flag(flags[3]),
            flag(flags[4]),
            flag(flags[5]),
            flag(flags[6]),
            &gtfs_date(start),
            &gtfs_date(end),
        ]));
        let mut date = start;
        while date <= end {
            if flags[date.weekday().number_days_from_monday() as usize] && !dates.contains(&date) {
                calendar_dates_txt.push_str(&csv_line(&[sid, &gtfs_date(date), "2"]));
            }
            match date.checked_add(Duration::days(1)) {
                Some(next) => date = next,
                None => break,
            }
        }
    }
    let feed_info = format!(
        "feed_publisher_name,feed_publisher_url,feed_lang,feed_start_date,feed_end_date,feed_version\n{}",
        csv_line(&[
            "Rail Delivery Group timetable (converted by aetrain-cif); station coordinates from NaPTAN (OGL v3.0)",
            "https://www.nationalrail.co.uk/",
            "en",
            summary.window_start.as_deref().unwrap_or(""),
            summary.window_end.as_deref().unwrap_or(""),
            summary.window_start.as_deref().unwrap_or(""),
        ])
    );

    summary.stops = used_stops
        .iter()
        .filter(|crs| index.station(crs).is_some())
        .count();
    summary.routes = routes.len();
    summary.services = services.len();

    feed.files.insert("agency.txt", agency_txt);
    feed.files.insert("stops.txt", stops_txt);
    feed.files.insert("routes.txt", routes_txt);
    feed.files.insert("trips.txt", trips);
    feed.files.insert("stop_times.txt", stop_times);
    feed.files.insert("calendar.txt", calendar_txt);
    feed.files.insert("calendar_dates.txt", calendar_dates_txt);
    feed.files.insert("feed_info.txt", feed_info);
    (feed, summary)
}

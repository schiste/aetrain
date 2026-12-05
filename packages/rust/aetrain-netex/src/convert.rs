//! Orchestrates the two passes and writes the GTFS archive.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{self, File},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use time::Date;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::{
    calendar::{Calendar, gtfs_date, parse_date},
    catalog::{CATALOG_ENTITIES, Catalog, journey_mode},
    input::{discover_roots, for_each_document},
    xml::{Node, stream_entities},
};

#[derive(Debug, Clone)]
pub struct ConvertOptions {
    /// IANA timezone written to `agency.txt` (NeTEx times are local wall-clock).
    pub agency_timezone: String,
    /// Also keep `water` (ferry) journeys, emitted with GTFS route type 4.
    pub include_ferry: bool,
    /// Drop service dates before this date.
    pub service_start: Option<Date>,
    /// Drop service dates after this date.
    pub service_end: Option<Date>,
    /// Longest operating period expanded to dates.
    pub max_period_days: i64,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        Self {
            agency_timezone: "Europe/Brussels".to_string(),
            include_ferry: false,
            service_start: None,
            service_end: None,
            max_period_days: 800,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConversionReport {
    pub documents_read: usize,
    pub journeys_seen: usize,
    pub journeys_skipped_non_rail: usize,
    pub journeys_skipped_no_service_dates: usize,
    pub journeys_skipped_too_few_stops: usize,
    pub stop_times_dropped_unresolved_stop: usize,
    pub stations: usize,
    pub stops: usize,
    pub routes: usize,
    pub agencies: usize,
    pub trips: usize,
    pub stop_times: usize,
    pub services: usize,
    pub service_dates: usize,
    pub first_service_date: Option<String>,
    pub last_service_date: Option<String>,
    pub sites_without_wgs84: usize,
}

/// GTFS (extended) route type for a NeTEx mode/submode, `None` when the mode is not
/// rail (or ferry when `include_ferry`).
pub fn gtfs_route_type(
    mode: Option<&str>,
    submode: Option<&str>,
    include_ferry: bool,
) -> Option<i16> {
    match mode?.to_ascii_lowercase().as_str() {
        "rail" => Some(match submode.map(str::to_ascii_lowercase).as_deref() {
            Some("highspeedrail") => 101,
            Some("longdistance" | "international") => 102,
            Some("interregionalrail") => 103,
            Some("sleeperrailservice" | "nightrail") => 105,
            Some("regionalrail") => 106,
            Some("touristrailway") => 107,
            Some("railshuttle") => 108,
            Some("suburbanrailway") => 109,
            _ => 2,
        }),
        "water" if include_ferry => Some(4),
        _ => None,
    }
}

fn parse_time(text: Option<&str>) -> Option<i64> {
    let text = text?.trim();
    let clock = text.split(['Z', '+']).next()?;
    let mut parts = clock.split(':');
    let hours: i64 = parts.next()?.parse().ok()?;
    let minutes: i64 = parts.next()?.parse().ok()?;
    let seconds: i64 = parts
        .next()
        .map(|s| s.split('.').next().unwrap_or("0"))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    Some(hours * 3600 + minutes * 60 + seconds)
}

fn fmt_time(seconds: i64) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds % 3600 / 60,
        seconds % 60
    )
}

struct RouteOut {
    route_id: String,
    agency_id: String,
    short_name: String,
    long_name: String,
    route_type: i16,
}

struct Emitter<'a> {
    catalog: &'a Catalog,
    calendar: Calendar,
    options: &'a ConvertOptions,
    trips: csv::Writer<BufWriter<File>>,
    stop_times: csv::Writer<BufWriter<File>>,
    stop_cache: HashMap<String, Option<String>>,
    used_stops: BTreeSet<String>,
    day_type_sets: HashMap<Vec<String>, BTreeSet<Date>>,
    services: HashMap<BTreeSet<Date>, Option<String>>,
    service_dates: BTreeMap<String, BTreeSet<Date>>,
    routes: BTreeMap<(String, i16), RouteOut>,
    used_agencies: BTreeSet<String>,
    report: ConversionReport,
}

impl Emitter<'_> {
    fn stop_location(&self, stop_id: &str) -> bool {
        let c = self.catalog;
        if let Some(parent) = c.quay_parent.get(stop_id) {
            let place = &c.stop_places[parent];
            return place
                .quays
                .iter()
                .find(|(id, _)| id == stop_id)
                .is_some_and(|(_, q)| q.location.is_some())
                || place.location.is_some();
        }
        if let Some(place) = c.stop_places.get(stop_id) {
            return place.location.is_some();
        }
        c.scheduled_points
            .get(stop_id)
            .is_some_and(|p| p.location.is_some())
    }

    fn resolve_stop(&mut self, point: &str) -> Option<String> {
        if let Some(cached) = self.stop_cache.get(point) {
            return cached.clone();
        }
        let c = self.catalog;
        let mut chosen = None;
        if let Some(assignment) = c.assignments.get(point) {
            let candidates = [&assignment.quay, &assignment.stop_place];
            chosen = candidates
                .into_iter()
                .flatten()
                .find(|id| {
                    (c.quay_parent.contains_key(*id) || c.stop_places.contains_key(*id))
                        && self.stop_location(id)
                })
                .cloned();
        }
        if chosen.is_none() && self.stop_location(point) && c.scheduled_points.contains_key(point) {
            chosen = Some(point.to_string());
        }
        self.stop_cache.insert(point.to_string(), chosen.clone());
        chosen
    }

    fn service_for(&mut self, node: &Node, journey_id: &str) -> Option<String> {
        let mut day_types: Vec<String> = node
            .child("dayTypes")
            .into_iter()
            .flat_map(|container| container.children_named("DayTypeRef"))
            .chain(node.children_named("DayTypeRef"))
            .filter_map(|r| r.attr("ref").map(str::to_string))
            .collect();
        day_types.sort();
        day_types.dedup();
        let mut dates = match self.day_type_sets.get(&day_types) {
            Some(cached) => cached.clone(),
            None => {
                let mut union = BTreeSet::new();
                for day_type in &day_types {
                    union.extend(self.calendar.dates_for_day_type(day_type));
                }
                self.day_type_sets.insert(day_types, union.clone());
                union
            }
        };
        dates.extend(self.calendar.dated_dates(journey_id));
        dates.retain(|date| {
            self.options.service_start.is_none_or(|s| *date >= s)
                && self.options.service_end.is_none_or(|e| *date <= e)
        });
        if dates.is_empty() {
            return None;
        }
        if let Some(existing) = self.services.get(&dates) {
            return existing.clone();
        }
        let id = format!("S{}", self.service_dates.len() + 1);
        self.service_dates.insert(id.clone(), dates.clone());
        self.services.insert(dates, Some(id.clone()));
        Some(id)
    }

    fn journey(&mut self, node: &Node) -> Result<()> {
        self.report.journeys_seen += 1;
        let Some(trip_id) = node.id() else {
            return Ok(());
        };
        let c = self.catalog;
        let pattern_id = node
            .ref_of("JourneyPatternRef")
            .or_else(|| node.ref_of("ServiceJourneyPatternRef"));
        let pattern = pattern_id.and_then(|id| c.patterns.get(id));
        let line_id = node
            .ref_of("LineRef")
            .or_else(|| pattern_id.and_then(|id| c.line_of_pattern(id)));
        let line = line_id.and_then(|id| c.lines.get(id));
        let (jmode, jsub) = journey_mode(node);
        let (mode, submode) = match jmode {
            Some(mode) => (Some(mode), jsub),
            None => (
                line.and_then(|l| l.mode.clone()),
                jsub.or_else(|| line.and_then(|l| l.submode.clone())),
            ),
        };
        let Some(route_type) = gtfs_route_type(
            mode.as_deref(),
            submode.as_deref(),
            self.options.include_ferry,
        ) else {
            self.report.journeys_skipped_non_rail += 1;
            return Ok(());
        };
        let Some(service_id) = self.service_for(node, trip_id) else {
            self.report.journeys_skipped_no_service_dates += 1;
            return Ok(());
        };

        // Stop times.
        let mut rows: Vec<[String; 5]> = Vec::new();
        let mut previous = 0i64;
        let journey_departure = parse_time(node.text_of("DepartureTime"));
        let passing = node
            .child("passingTimes")
            .map(|p| {
                p.children_named("TimetabledPassingTime")
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for (index, time_node) in passing.iter().enumerate() {
            let point = time_node
                .ref_of("StopPointInJourneyPatternRef")
                .or_else(|| time_node.ref_of("PointInJourneyPatternRef"))
                .and_then(|spijp| c.pattern_points.get(spijp).map(String::as_str))
                .or_else(|| time_node.ref_of("ScheduledStopPointRef"))
                .or_else(|| {
                    pattern
                        .and_then(|p| p.points.get(index))
                        .and_then(|spijp| c.pattern_points.get(spijp).map(String::as_str))
                });
            let Some(point) = point else {
                self.report.stop_times_dropped_unresolved_stop += 1;
                continue;
            };
            let Some(stop_id) = self.resolve_stop(point) else {
                self.report.stop_times_dropped_unresolved_stop += 1;
                continue;
            };
            let mut arrival = parse_time(time_node.text_of("ArrivalTime"));
            let mut departure = parse_time(time_node.text_of("DepartureTime"));
            if index == 0 && departure.is_none() {
                departure = journey_departure;
            }
            if arrival.is_none() {
                arrival = departure;
            }
            if departure.is_none() {
                departure = arrival;
            }
            let (Some(mut arr), Some(mut dep)) = (arrival, departure) else {
                continue;
            };
            let offset = |name: &str| -> Option<i64> {
                time_node.text_of(name).and_then(|v| v.parse::<i64>().ok())
            };
            let arr_offset = offset("ArrivalDayOffset");
            let dep_offset = offset("DepartureDayOffset");
            arr += arr_offset.unwrap_or(0) * 86_400;
            dep += dep_offset.unwrap_or(0) * 86_400;
            // Journeys without explicit offsets still wrap past midnight: enforce
            // monotonically non-decreasing times by rolling over whole days.
            while arr < previous {
                arr += 86_400;
            }
            while dep < arr {
                dep += 86_400;
            }
            previous = dep;
            rows.push([
                trip_id.to_string(),
                fmt_time(arr),
                fmt_time(dep),
                stop_id,
                String::new(),
            ]);
        }
        if rows.len() < 2 {
            self.report.journeys_skipped_too_few_stops += 1;
            return Ok(());
        }

        // Route + agency.
        let line_key = line_id.unwrap_or("unknown").to_string();
        let operator = node
            .ref_of("OperatorRef")
            .or_else(|| line.and_then(|l| l.operator.as_deref()))
            .unwrap_or("default")
            .to_string();
        self.used_agencies.insert(operator.clone());
        let natural_type = line.and_then(|l| {
            gtfs_route_type(
                l.mode.as_deref(),
                l.submode.as_deref(),
                self.options.include_ferry,
            )
        });
        let route_id = if natural_type == Some(route_type) {
            line_key.clone()
        } else {
            format!("{line_key}~{route_type}")
        };
        self.routes
            .entry((line_key.clone(), route_type))
            .or_insert_with(|| RouteOut {
                route_id: route_id.clone(),
                agency_id: operator.clone(),
                short_name: line.and_then(|l| l.short_name.clone()).unwrap_or_default(),
                long_name: line.map(|l| l.name.clone()).unwrap_or_default(),
                route_type,
            });

        let headsign = pattern
            .and_then(|p| p.destination.as_deref())
            .or_else(|| node.ref_of("DestinationDisplayRef"))
            .and_then(|id| c.destinations.get(id))
            .cloned()
            .unwrap_or_default();
        let short_name = node
            .text_of("PublicCode")
            .or_else(|| node.text_of("PrivateCode"))
            .unwrap_or_default();
        self.trips.write_record([
            route_id.as_str(),
            service_id.as_str(),
            trip_id,
            headsign.as_str(),
            short_name,
        ])?;
        for (sequence, mut row) in rows.into_iter().enumerate() {
            row[4] = (sequence + 1).to_string();
            self.used_stops.insert(row[3].clone());
            self.stop_times.write_record(&row)?;
            self.report.stop_times += 1;
        }
        self.report.trips += 1;
        Ok(())
    }
}

fn zip_text_file(zip: &mut ZipWriter<BufWriter<File>>, name: &str, path: &Path) -> Result<()> {
    zip.start_file(
        name,
        SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .large_file(true),
    )?;
    let mut input = File::open(path)?;
    io::copy(&mut input, zip)?;
    Ok(())
}

fn csv_writer(path: &Path) -> Result<csv::Writer<BufWriter<File>>> {
    Ok(csv::Writer::from_writer(BufWriter::new(
        File::create(path).with_context(|| format!("failed to create {}", path.display()))?,
    )))
}

/// Converts the NeTEx delivery at `input` (xml, zip, nested zips or directory) into
/// the GTFS zip at `output`.
pub fn convert_to_gtfs_zip(
    input: &Path,
    output: &Path,
    options: &ConvertOptions,
) -> Result<ConversionReport> {
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let work: PathBuf = parent.join(format!(
        ".netex-work-{}-{}",
        std::process::id(),
        output
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    ));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work)?;
    let result = convert_inner(input, output, options, &work);
    let _ = fs::remove_dir_all(&work);
    result
}

fn convert_inner(
    input: &Path,
    output: &Path,
    options: &ConvertOptions,
    work: &Path,
) -> Result<ConversionReport> {
    let roots = discover_roots(input, &work.join("nested"))?;

    // Pass 1: reference data.
    let mut catalog = Catalog::default();
    let mut calendar = Calendar::new(options.max_period_days);
    let mut documents = 0usize;
    let wanted_first = |name: &str| {
        CATALOG_ENTITIES.contains(&name)
            || matches!(
                name,
                "DayType"
                    | "DatedServiceJourney"
                    | "DayTypeAssignment"
                    | "OperatingDay"
                    | "OperatingPeriod"
                    | "UicOperatingPeriod"
            )
    };
    for_each_document(&roots, &mut |_, reader| {
        documents += 1;
        stream_entities(reader, &wanted_first, &mut |node| {
            catalog.ingest(&node);
            calendar.ingest(&node);
            Ok(())
        })
    })?;

    // Pass 2: service journeys.
    let mut emitter = Emitter {
        catalog: &catalog,
        calendar,
        options,
        trips: csv_writer(&work.join("trips.txt"))?,
        stop_times: csv_writer(&work.join("stop_times.txt"))?,
        stop_cache: HashMap::new(),
        used_stops: BTreeSet::new(),
        day_type_sets: HashMap::new(),
        services: HashMap::new(),
        service_dates: BTreeMap::new(),
        routes: BTreeMap::new(),
        used_agencies: BTreeSet::new(),
        report: ConversionReport {
            documents_read: documents,
            sites_without_wgs84: catalog.stops_without_wgs84,
            ..ConversionReport::default()
        },
    };
    emitter.trips.write_record([
        "route_id",
        "service_id",
        "trip_id",
        "trip_headsign",
        "trip_short_name",
    ])?;
    emitter.stop_times.write_record([
        "trip_id",
        "arrival_time",
        "departure_time",
        "stop_id",
        "stop_sequence",
    ])?;
    for_each_document(&roots, &mut |_, reader| {
        stream_entities(reader, &|name| name == "ServiceJourney", &mut |node| {
            emitter.journey(&node)
        })
    })?;
    emitter.trips.flush()?;
    emitter.stop_times.flush()?;
    if emitter.report.trips == 0 {
        bail!(
            "no rail service journeys found in {} ({} journeys seen, {} non-rail, {} without service dates)",
            input.display(),
            emitter.report.journeys_seen,
            emitter.report.journeys_skipped_non_rail,
            emitter.report.journeys_skipped_no_service_dates
        );
    }

    write_static_tables(&mut emitter, work)?;

    let mut zip = ZipWriter::new(BufWriter::new(
        File::create(output).with_context(|| format!("failed to create {}", output.display()))?,
    ));
    for name in [
        "agency.txt",
        "stops.txt",
        "routes.txt",
        "trips.txt",
        "stop_times.txt",
        "calendar_dates.txt",
    ] {
        zip_text_file(&mut zip, name, &work.join(name))?;
    }
    zip.finish()?.flush()?;
    Ok(emitter.report)
}

fn write_static_tables(emitter: &mut Emitter<'_>, work: &Path) -> Result<()> {
    let catalog = emitter.catalog;

    // agency.txt
    let mut agency = csv_writer(&work.join("agency.txt"))?;
    agency.write_record(["agency_id", "agency_name", "agency_url", "agency_timezone"])?;
    for id in &emitter.used_agencies {
        let operator = catalog.operators.get(id);
        let name = operator.map_or(
            if id == "default" {
                "Unknown operator"
            } else {
                id.as_str()
            },
            |o| o.name.as_str(),
        );
        let url = operator
            .and_then(|o| o.url.as_deref())
            .unwrap_or("https://example.invalid/");
        agency.write_record([
            id.as_str(),
            name,
            url,
            emitter.options.agency_timezone.as_str(),
        ])?;
    }
    agency.flush()?;
    emitter.report.agencies = emitter.used_agencies.len();

    // routes.txt
    let mut routes = csv_writer(&work.join("routes.txt"))?;
    routes.write_record([
        "route_id",
        "agency_id",
        "route_short_name",
        "route_long_name",
        "route_type",
    ])?;
    for route in emitter.routes.values() {
        routes.write_record([
            route.route_id.as_str(),
            route.agency_id.as_str(),
            route.short_name.as_str(),
            route.long_name.as_str(),
            route.route_type.to_string().as_str(),
        ])?;
    }
    routes.flush()?;
    emitter.report.routes = emitter.routes.len();

    // calendar_dates.txt (only services that have at least one emitted trip are
    // harmless to keep, so every computed service is written).
    let mut calendar = csv_writer(&work.join("calendar_dates.txt"))?;
    calendar.write_record(["service_id", "date", "exception_type"])?;
    let mut first: Option<Date> = None;
    let mut last: Option<Date> = None;
    for (service, dates) in &emitter.service_dates {
        for date in dates {
            calendar.write_record([service.as_str(), gtfs_date(*date).as_str(), "1"])?;
            emitter.report.service_dates += 1;
            first = Some(first.map_or(*date, |f| f.min(*date)));
            last = Some(last.map_or(*date, |l| l.max(*date)));
        }
    }
    calendar.flush()?;
    emitter.report.services = emitter.service_dates.len();
    emitter.report.first_service_date = first.map(gtfs_date);
    emitter.report.last_service_date = last.map(gtfs_date);

    // stops.txt: parents first so first-occurrence-wins consumers see station names.
    let mut stops = csv_writer(&work.join("stops.txt"))?;
    stops.write_record([
        "stop_id",
        "stop_name",
        "stop_lat",
        "stop_lon",
        "location_type",
        "parent_station",
        "stop_code",
        "platform_code",
        "uic_code",
    ])?;
    let coord = |lat: f64, lon: f64| (format!("{lat:.6}"), format!("{lon:.6}"));
    let mut stations_with_quays: BTreeSet<&str> = BTreeSet::new();
    for stop in &emitter.used_stops {
        if let Some(parent) = catalog.quay_parent.get(stop) {
            stations_with_quays.insert(parent.as_str());
        }
    }
    for place_id in &stations_with_quays {
        let place = &catalog.stop_places[*place_id];
        let location = place.location.expect("resolved stops have coordinates");
        let (lat, lon) = coord(location.lat, location.lon);
        stops.write_record([
            *place_id,
            place.name.as_str(),
            lat.as_str(),
            lon.as_str(),
            "1",
            "",
            place.private_code.as_deref().unwrap_or(""),
            "",
            place.uic.as_deref().unwrap_or(""),
        ])?;
        emitter.report.stations += 1;
    }
    for stop in &emitter.used_stops {
        if let Some(parent) = catalog.quay_parent.get(stop) {
            let place = &catalog.stop_places[parent];
            let quay = &place
                .quays
                .iter()
                .find(|(id, _)| id == stop)
                .expect("indexed quay")
                .1;
            let location = quay.location.or(place.location).expect("resolved");
            let (lat, lon) = coord(location.lat, location.lon);
            stops.write_record([
                stop.as_str(),
                place.name.as_str(),
                lat.as_str(),
                lon.as_str(),
                "0",
                parent.as_str(),
                "",
                quay.public_code
                    .as_deref()
                    .or(quay.name.as_deref())
                    .unwrap_or(""),
                quay.uic.as_deref().or(place.uic.as_deref()).unwrap_or(""),
            ])?;
        } else if let Some(place) = catalog.stop_places.get(stop) {
            if stations_with_quays.contains(stop.as_str()) {
                continue;
            }
            let location = place.location.expect("resolved");
            let (lat, lon) = coord(location.lat, location.lon);
            stops.write_record([
                stop.as_str(),
                place.name.as_str(),
                lat.as_str(),
                lon.as_str(),
                "0",
                "",
                place.private_code.as_deref().unwrap_or(""),
                "",
                place.uic.as_deref().unwrap_or(""),
            ])?;
        } else if let Some(point) = catalog.scheduled_points.get(stop) {
            let location = point.location.expect("resolved");
            let (lat, lon) = coord(location.lat, location.lon);
            stops.write_record([
                stop.as_str(),
                point.name.as_deref().unwrap_or(stop.as_str()),
                lat.as_str(),
                lon.as_str(),
                "0",
                "",
                "",
                "",
                "",
            ])?;
        }
        emitter.report.stops += 1;
    }
    stops.flush()?;
    Ok(())
}

/// Parses a `YYYY-MM-DD` command-line date.
pub fn parse_cli_date(text: &str) -> Option<Date> {
    parse_date(text)
}

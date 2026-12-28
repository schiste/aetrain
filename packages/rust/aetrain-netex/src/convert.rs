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
    catalog::{CATALOG_ENTITIES, Catalog, StopRef, journey_mode},
    gazetteer::Gazetteer,
    input::{ExtractionLimits, discover_roots, for_each_document},
    scope::scope_node,
    xml::{Node, NodeLimits, stream_entities},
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
    /// Archive bounds (decompression-bomb protection).
    pub limits: ExtractionLimits,
    /// Per-entity XML bounds.
    pub node_limits: NodeLimits,
    /// How ids are scoped across documents.
    pub id_scope: IdScope,
    /// Optional CSV (`id|code,name,lat,lon`) used for stops without coordinates.
    pub gazetteer: Option<PathBuf>,
}

/// Scope of local ids. Real NeTEx ids are unique per delivery, but some national
/// feeds (Czech CIS JR) reuse ids such as `DayType:1` in every per-train file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IdScope {
    /// Global unless a collision of day type or journey pattern ids across
    /// documents is detected, then pass 1 is repeated with per-document scoping.
    #[default]
    Auto,
    Global,
    PerDocument,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        Self {
            agency_timezone: "Europe/Brussels".to_string(),
            include_ferry: false,
            service_start: None,
            service_end: None,
            max_period_days: 800,
            limits: ExtractionLimits::default(),
            node_limits: NodeLimits::default(),
            id_scope: IdScope::Auto,
            gazetteer: None,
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
    pub journeys_skipped_invalid_times: usize,
    pub stops_skipped_inconsistent: usize,
    pub duplicate_quay_ids: usize,
    pub stops_located_by_gazetteer: usize,
    pub id_scope_per_document: bool,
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

/// Seconds past midnight for `HH:MM[:SS[.fff]]` with an optional zone suffix.
/// Hours up to 47 are accepted (NeTEx extensions occasionally exceed 23);
/// anything else makes the value invalid.
fn parse_time(text: &str) -> Option<i64> {
    let clock = text.trim().split(['Z', '+']).next()?;
    let mut parts = clock.split(':');
    let hours: i64 = parts.next()?.parse().ok()?;
    let minutes: i64 = parts.next()?.parse().ok()?;
    let seconds: i64 = match parts.next() {
        Some(part) => part.split('.').next()?.parse().ok()?,
        None => 0,
    };
    if parts.next().is_some()
        || !(0..=MAX_HOURS).contains(&hours)
        || !(0..60).contains(&minutes)
        || !(0..60).contains(&seconds)
    {
        return None;
    }
    Some(hours * 3600 + minutes * 60 + seconds)
}

/// Largest accepted hour value and day offset.
const MAX_HOURS: i64 = 47;
const MAX_DAY_OFFSET: i64 = 7;
/// Largest accepted time within a journey (offset plus time).
const MAX_JOURNEY_SECONDS: i64 = (MAX_DAY_OFFSET + 2) * 86_400;

/// Time field state: absent, valid, or malformed (invalidates the journey).
enum Field {
    Absent,
    Valid(i64),
    Invalid,
}

fn field(node: &Node, name: &str) -> Field {
    match node.text_of(name) {
        None => Field::Absent,
        Some(text) => parse_time(text).map_or(Field::Invalid, Field::Valid),
    }
}

fn day_offset(node: &Node, name: &str) -> Option<i64> {
    match node.text_of(name) {
        None => Some(0),
        Some(text) => text
            .parse::<i64>()
            .ok()
            .filter(|value| (0..=MAX_DAY_OFFSET).contains(value)),
    }
}

/// Lifts `value` by whole days (one arithmetic step, no loop) until it is at least
/// `floor`; `None` when the result would leave the accepted range.
fn at_least(value: i64, floor: i64) -> Option<i64> {
    let lifted = if value >= floor {
        value
    } else {
        let days = (floor - value).checked_add(86_399)? / 86_400;
        value.checked_add(days.checked_mul(86_400)?)?
    };
    (lifted <= MAX_JOURNEY_SECONDS).then_some(lifted)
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
        self.catalog.stop_ref(stop_id).is_some()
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
        let journey_departure = field(node, "DepartureTime");
        let mut invalid_times = matches!(journey_departure, Field::Invalid);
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
            let mut arrival = field(time_node, "ArrivalTime");
            let mut departure = field(time_node, "DepartureTime");
            if index == 0 && matches!(departure, Field::Absent) {
                departure = match journey_departure {
                    Field::Valid(value) => Field::Valid(value),
                    Field::Absent => Field::Absent,
                    Field::Invalid => Field::Invalid,
                };
            }
            if matches!(arrival, Field::Invalid) || matches!(departure, Field::Invalid) {
                invalid_times = true;
                break;
            }
            let (arr_clock, dep_clock) = match (&arrival, &departure) {
                (Field::Valid(a), Field::Valid(d)) => (*a, *d),
                (Field::Valid(a), Field::Absent) => (*a, *a),
                (Field::Absent, Field::Valid(d)) => (*d, *d),
                _ => continue,
            };
            let _ = (&mut arrival, &mut departure);
            let (Some(arr_offset), Some(dep_offset)) = (
                day_offset(time_node, "ArrivalDayOffset"),
                day_offset(time_node, "DepartureDayOffset"),
            ) else {
                invalid_times = true;
                break;
            };
            // Journeys without explicit offsets still wrap past midnight: lift to
            // be monotonically non-decreasing in one arithmetic step per value.
            let lifted = at_least(arr_clock + arr_offset * 86_400, previous).and_then(|arr| {
                at_least(dep_clock + dep_offset * 86_400, arr).map(|dep| (arr, dep))
            });
            let Some((arr, dep)) = lifted else {
                invalid_times = true;
                break;
            };
            previous = dep;
            rows.push([
                trip_id.to_string(),
                fmt_time(arr),
                fmt_time(dep),
                stop_id,
                String::new(),
            ]);
        }
        if invalid_times {
            self.report.journeys_skipped_invalid_times += 1;
            return Ok(());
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
    remove_work_dir(&work)?;
    fs::create_dir_all(&work)?;
    let result = convert_inner(input, output, options, &work);
    match (result, remove_work_dir(&work)) {
        (result, Ok(())) => result,
        (Ok(_), Err(cleanup)) => Err(cleanup),
        (Err(error), Err(cleanup)) => {
            Err(error.context(format!("cleanup also failed: {cleanup:#}")))
        }
    }
}

fn remove_work_dir(work: &Path) -> Result<()> {
    match fs::remove_dir_all(work) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error)
            .with_context(|| format!("failed to remove NeTEx work directory {}", work.display())),
    }
}

fn convert_inner(
    input: &Path,
    output: &Path,
    options: &ConvertOptions,
    work: &Path,
) -> Result<ConversionReport> {
    let roots = discover_roots(input, &work.join("nested"), &options.limits)?;
    let gazetteer = match &options.gazetteer {
        Some(path) => Some(Gazetteer::load(path)?),
        None => None,
    };

    // Pass 1: reference data. With `IdScope::Auto` a collision of day type or
    // journey pattern ids across documents restarts the pass with per-document
    // scoping.
    let mut per_document = options.id_scope == IdScope::PerDocument;
    let (catalog, calendar, documents) = loop {
        let mut catalog = Catalog::default();
        let mut calendar = Calendar::new(options.max_period_days);
        let mut documents = 0usize;
        let mut seen_ids: HashMap<String, usize> = HashMap::new();
        let mut collision = false;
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
        for_each_document(&roots, &options.limits, &mut |_, reader| {
            let document = documents;
            documents += 1;
            stream_entities(
                reader,
                &options.node_limits,
                &wanted_first,
                &mut |mut node| {
                    if per_document {
                        scope_node(&mut node, document);
                    } else if matches!(
                        node.name.as_str(),
                        "DayType" | "JourneyPattern" | "ServiceJourneyPattern"
                    ) && let Some(id) = node.id()
                        && seen_ids
                            .insert(id.to_string(), document)
                            .is_some_and(|previous| previous != document)
                    {
                        collision = true;
                    }
                    catalog.ingest(&node);
                    calendar.ingest(&node);
                    Ok(())
                },
            )
        })?;
        if collision && options.id_scope == IdScope::Auto && !per_document {
            per_document = true;
            continue;
        }
        break (catalog, calendar, documents);
    };
    let mut catalog = catalog;
    catalog.finish(gazetteer.as_ref());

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
            duplicate_quay_ids: catalog.duplicate_quay_ids,
            stops_located_by_gazetteer: catalog.located_by_gazetteer,
            id_scope_per_document: per_document,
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
    let mut document = 0usize;
    for_each_document(&roots, &options.limits, &mut |_, reader| {
        let current = document;
        document += 1;
        stream_entities(
            reader,
            &options.node_limits,
            &|name| name == "ServiceJourney",
            &mut |mut node| {
                if per_document {
                    scope_node(&mut node, current);
                }
                emitter.journey(&node)
            },
        )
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
        if let Some(StopRef::Quay { place_id, .. }) = catalog.stop_ref(stop) {
            stations_with_quays.insert(place_id);
        }
    }
    for place_id in &stations_with_quays {
        let Some(place) = catalog.stop_places.get(*place_id) else {
            emitter.report.stops_skipped_inconsistent += 1;
            continue;
        };
        let Some(location) = place.location else {
            // A station without its own centroid is derived from located quays.
            emitter.report.stops_skipped_inconsistent += 1;
            continue;
        };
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
        match catalog.stop_ref(stop) {
            Some(StopRef::Quay {
                place_id,
                place,
                quay,
                location,
            }) => {
                if !stations_with_quays.contains(place_id) || place.location.is_none() {
                    emitter.report.stops_skipped_inconsistent += 1;
                    continue;
                }
                let (lat, lon) = coord(location.lat, location.lon);
                stops.write_record([
                    stop.as_str(),
                    place.name.as_str(),
                    lat.as_str(),
                    lon.as_str(),
                    "0",
                    place_id,
                    "",
                    quay.public_code
                        .as_deref()
                        .or(quay.name.as_deref())
                        .unwrap_or(""),
                    quay.uic.as_deref().or(place.uic.as_deref()).unwrap_or(""),
                ])?;
            }
            Some(StopRef::Place { place, location }) => {
                if stations_with_quays.contains(stop.as_str()) {
                    continue;
                }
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
            }
            Some(StopRef::Point { point, location }) => {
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
            None => {
                emitter.report.stops_skipped_inconsistent += 1;
                continue;
            }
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

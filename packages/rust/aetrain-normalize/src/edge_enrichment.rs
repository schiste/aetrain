//! Itinerary-grade edge attributes derived from service patterns.
//!
//! Input: the canonical city-to-city edges and the GTFS service patterns.
//! Output: the same edges with `service_class`, `night`, `direct` and
//! `change_count_estimate` filled in, plus a lazily loaded
//! [`EdgeDetailArtifact`] with frequency, first/last departure, operators and
//! line ids.
//!
//! Field rules (see ARCHITECTURE.md "Edge" for the product-facing summary):
//!
//! * **Serving patterns.** An edge `A -> B` is served by every rail pattern
//!   with consecutive mapped city stops `A, B` (the same rule the edge builder
//!   uses). If no pattern has them adjacent, any pattern visiting `A` before
//!   `B` counts (skip-stop service). The reverse direction is accepted as a
//!   fallback because edges are traversed undirected by the planner.
//! * **service_class / night** come from the *fastest* serving pattern (ties:
//!   more premium class, then more weekday departures). See `service_rules`.
//! * **direct / change_count_estimate.** Served by a pattern -> `direct =
//!   true`, `0` changes. No pattern but the edge carries GTFS trip provenance
//!   (it was built from consecutive stops of a trip) -> still direct. Neither:
//!   a bounded transfer search over patterns finds the minimum number of
//!   changes (min change time per city, at most `max_changes`); if that finds
//!   nothing the fields are `None` (unknown), never guessed.
//!   The search answers "what is the fewest-change journey that reaches B
//!   within 48 h of midnight of the representative weekday", which is the
//!   honest, cheap proxy for "changes of the fastest journey".
//! * **frequency / first / last departure.** Departures on the feed's
//!   representative weekday (a Wednesday near the middle of the service
//!   window, see `gtfs_calendar`), summed over all serving patterns that have
//!   weekday data. Stop times of every trip are the pattern's representative
//!   trip offsets added to each trip's first-stop departure. Times are the
//!   feed's local times; after-midnight departures sort last and print `% 24h`.
//!   Patterns without weekday data contribute nothing; if none has any the
//!   fields stay `None`.
//! * **operators** are agency names, deduplicated, ordered by trip share
//!   (weekday departures, else trip count). When a pattern has no agency name
//!   the feed publisher from `[[source_operators]]` is used, if there is one.

use std::collections::{BTreeMap, HashMap};

use aetrain_dataset::{
    EdgeDetailArtifact, EdgeDetailRecord, EdgeOperatorRecord, ServicePatternMode,
    ServicePatternRecord,
};
use aetrain_domain::{DATASET_SCHEMA_VERSION, ServiceClass, ServiceKind, TravelEdge};

use crate::booking::BookingTable;
use crate::service_rules::{ClassifyInput, ServiceRules};

/// Journeys must arrive within this many minutes of midnight of the
/// representative weekday for the transfer search.
const SEARCH_WINDOW_MINUTES: u32 = 48 * 60;
/// Upper bound on pattern boardings examined by one transfer search.
const SEARCH_BOARDING_BUDGET: usize = 300_000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnrichmentStats {
    pub edge_count: usize,
    pub served_by_pattern: usize,
    pub direct_from_provenance: usize,
    pub transfer_found: usize,
    pub unknown: usize,
    pub with_frequency: usize,
    pub with_operators: usize,
    pub night_edges: usize,
    pub class_counts: BTreeMap<String, usize>,
}

#[derive(Clone, Debug)]
pub struct EnrichmentOutput {
    pub edges: Vec<TravelEdge>,
    pub details: EdgeDetailArtifact,
    pub stats: EnrichmentStats,
}

struct PatternView<'a> {
    record: &'a ServicePatternRecord,
    class: ServiceClass,
    night: bool,
    operator: Option<String>,
    line: String,
    /// `(arrival_offset_s, departure_offset_s)` per stop relative to the
    /// representative trip's first departure; `None` when times are missing.
    offsets: Vec<Option<(u32, u32)>>,
    /// First-stop departure minutes of the trips used for frequency, sorted.
    departures: Vec<u32>,
    has_weekday_data: bool,
}

impl<'a> PatternView<'a> {
    fn new(record: &'a ServicePatternRecord, rules: &ServiceRules) -> Self {
        let first_departure = record
            .stops
            .first()
            .and_then(|stop| stop.departure_seconds.or(stop.arrival_seconds));
        let offsets = record
            .stops
            .iter()
            .map(|stop| {
                let base = first_departure?;
                let departure = stop.departure_seconds.or(stop.arrival_seconds)?;
                let arrival = stop.arrival_seconds.unwrap_or(departure);
                Some((arrival.checked_sub(base)?, departure.checked_sub(base)?))
            })
            .collect();
        let has_weekday_data = !record.weekday_departure_minutes.is_empty();
        let departures = if has_weekday_data {
            record
                .weekday_departure_minutes
                .iter()
                .map(|minute| u32::from(*minute))
                .collect()
        } else {
            // Without weekday data the single representative trip is all we
            // know; usable for transfers, not for frequency.
            first_departure
                .map(|seconds| vec![seconds / 60])
                .unwrap_or_default()
        };
        let input = ClassifyInput::from_pattern(record);
        let operator = record
            .agency_name
            .clone()
            .or_else(|| rules.source_operator(&record.source_id).map(str::to_string));
        Self {
            record,
            class: rules.classify(&input),
            night: rules.pattern_is_night(record),
            operator,
            line: format!("{}:{}", record.source_id, record.route_id),
            offsets,
            departures,
            has_weekday_data,
        }
    }

    fn city(&self, stop_index: usize) -> Option<&str> {
        self.record.stops[stop_index]
            .city_id
            .as_ref()
            .map(|c| c.as_str())
    }

    fn departure_offset(&self, stop_index: usize) -> Option<u32> {
        self.offsets[stop_index].map(|(_, departure)| departure)
    }

    fn arrival_offset(&self, stop_index: usize) -> Option<u32> {
        self.offsets[stop_index].map(|(arrival, _)| arrival)
    }

    /// Hop duration in whole minutes (rounded up, like the edge builder).
    fn duration_min(&self, from: usize, to: usize) -> Option<u32> {
        let departure = self.departure_offset(from)?;
        let arrival = self.arrival_offset(to)?;
        (arrival > departure).then(|| (arrival - departure).div_ceil(60))
    }

    fn weight(&self) -> u64 {
        if self.has_weekday_data {
            self.departures.len() as u64
        } else {
            u64::from(self.record.trip_count)
        }
    }
}

type Serving = (usize, usize, usize); // (pattern, from stop, to stop)

struct PatternIndex<'a> {
    views: Vec<PatternView<'a>>,
    hops: HashMap<(&'a str, &'a str), Vec<Serving>>,
    by_city: HashMap<&'a str, Vec<(usize, usize)>>,
}

impl<'a> PatternIndex<'a> {
    fn new(patterns: &'a [ServicePatternRecord], rules: &ServiceRules) -> Self {
        let mut views = Vec::new();
        let mut hops: HashMap<(&str, &str), Vec<Serving>> = HashMap::new();
        let mut by_city: HashMap<&str, Vec<(usize, usize)>> = HashMap::new();
        for record in patterns {
            if record.mode != ServicePatternMode::Rail || record.replacement_bus {
                continue;
            }
            let view = PatternView::new(record, rules);
            let pattern_index = views.len();
            let mut previous: Option<(usize, &str)> = None;
            for (stop_index, stop) in record.stops.iter().enumerate() {
                let Some(city) = stop.city_id.as_ref().map(|c| c.as_str()) else {
                    continue;
                };
                by_city
                    .entry(city)
                    .or_default()
                    .push((pattern_index, stop_index));
                if let Some((previous_index, previous_city)) = previous
                    && previous_city != city
                {
                    hops.entry((previous_city, city)).or_default().push((
                        pattern_index,
                        previous_index,
                        stop_index,
                    ));
                }
                previous = Some((stop_index, city));
            }
            views.push(view);
        }
        Self {
            views,
            hops,
            by_city,
        }
    }

    /// Patterns serving `from -> to` (adjacent first, then skip-stop), trying
    /// the reverse direction when the forward one has none.
    fn serving(&self, from: &str, to: &str) -> Vec<Serving> {
        if let Some(found) = self.hops.get(&(from, to)) {
            return found.clone();
        }
        let forward = self.scan_visits(from, to);
        if !forward.is_empty() {
            return forward;
        }
        if let Some(found) = self.hops.get(&(to, from)) {
            return found.clone();
        }
        // Reverse skip-stop service: report stop indices in travel order of the
        // reverse trip; durations are symmetric enough for class/night/freq.
        self.scan_visits(to, from)
    }

    fn scan_visits(&self, from: &str, to: &str) -> Vec<Serving> {
        let (Some(from_visits), Some(to_visits)) = (self.by_city.get(from), self.by_city.get(to))
        else {
            return Vec::new();
        };
        let mut found = Vec::new();
        if from_visits.len() <= to_visits.len() {
            for &(pattern, from_stop) in from_visits {
                if let Some(to_stop) = self.next_visit(pattern, from_stop, to) {
                    found.push((pattern, from_stop, to_stop));
                }
            }
        } else {
            let mut seen = std::collections::HashSet::new();
            for &(pattern, to_stop) in to_visits {
                // The first `from` visit before this `to` visit.
                for &(from_pattern, from_stop) in from_visits {
                    if from_pattern == pattern
                        && from_stop < to_stop
                        && seen.insert((pattern, from_stop))
                    {
                        found.push((pattern, from_stop, to_stop));
                        break;
                    }
                }
            }
        }
        found
    }

    fn next_visit(&self, pattern: usize, after_stop: usize, city: &str) -> Option<usize> {
        let view = &self.views[pattern];
        (after_stop + 1..view.record.stops.len()).find(|&index| view.city(index) == Some(city))
    }

    /// Fewest changes to get from `from` to `to`, or `None` (see module docs).
    fn min_changes(&self, from: &str, to: &str, rules: &ServiceRules) -> Option<u8> {
        if from == to {
            return Some(0);
        }
        let max_rounds = usize::from(rules.transfer.max_changes) + 1;
        let mut best: HashMap<&str, u32> = HashMap::new();
        best.insert(self.intern(from)?, 0);
        let mut previous: HashMap<&str, u32> = best.clone();
        let mut boardings = 0usize;
        for round in 1..=max_rounds {
            let mut current: HashMap<&str, u32> = HashMap::new();
            for (&city, &arrived) in &previous {
                let min_change = if round == 1 {
                    0
                } else {
                    rules.transfer.min_change_minutes(city)
                };
                let ready_seconds = (arrived + min_change) * 60;
                let Some(visits) = self.by_city.get(city) else {
                    continue;
                };
                for &(pattern, stop_index) in visits {
                    boardings += 1;
                    if boardings > SEARCH_BOARDING_BUDGET {
                        return None;
                    }
                    let view = &self.views[pattern];
                    let Some(departure_offset) = view.departure_offset(stop_index) else {
                        continue;
                    };
                    // Earliest trip of the pattern leaving this stop in time.
                    let first_trip = view
                        .departures
                        .partition_point(|d| d * 60 + departure_offset < ready_seconds);
                    let Some(&trip_start) = view.departures.get(first_trip) else {
                        continue;
                    };
                    for next in stop_index + 1..view.record.stops.len() {
                        let (Some(next_city), Some(arrival_offset)) =
                            (view.city(next), view.arrival_offset(next))
                        else {
                            continue;
                        };
                        let arrival = (trip_start * 60 + arrival_offset).div_ceil(60);
                        if arrival > SEARCH_WINDOW_MINUTES {
                            break;
                        }
                        if best.get(next_city).is_none_or(|known| arrival < *known) {
                            best.insert(next_city, arrival);
                            current.insert(next_city, arrival);
                        }
                    }
                }
            }
            if current.contains_key(to) {
                return u8::try_from(round - 1).ok();
            }
            if current.is_empty() {
                return None;
            }
            previous = current;
        }
        None
    }

    /// The index-owned `&str` for a city id, so map keys outlive the argument.
    fn intern(&self, city: &str) -> Option<&'a str> {
        self.by_city.get_key_value(city).map(|(key, _)| *key)
    }
}

/// Bounded transfer search on its own (used by tests and tooling): minimum
/// changes between two cities over `patterns`, or `None` when unreachable
/// within the rule bounds.
pub fn min_changes_between(
    patterns: &[ServicePatternRecord],
    from_city_id: &str,
    to_city_id: &str,
    rules: &ServiceRules,
) -> Option<u8> {
    PatternIndex::new(patterns, rules).min_changes(from_city_id, to_city_id, rules)
}

fn format_clock(minutes: u32) -> String {
    let minute_of_day = minutes % (24 * 60);
    format!("{:02}:{:02}", minute_of_day / 60, minute_of_day % 60)
}

fn has_trip_provenance(edge: &TravelEdge) -> bool {
    edge.provenance
        .iter()
        .any(|entry| entry.contains(':') && !entry.starts_with("geometry:"))
}

pub fn enrich_edges(
    edges: &[TravelEdge],
    patterns: &[ServicePatternRecord],
    rules: &ServiceRules,
    booking: &BookingTable,
) -> EnrichmentOutput {
    let index = PatternIndex::new(patterns, rules);
    let mut line_ids: HashMap<String, u32> = HashMap::new();
    let mut line_table: Vec<String> = Vec::new();
    let mut stats = EnrichmentStats {
        edge_count: edges.len(),
        ..EnrichmentStats::default()
    };
    let mut enriched = Vec::with_capacity(edges.len());
    let mut details = Vec::new();

    for edge in edges {
        let mut edge = edge.clone();
        if edge.service_kind == ServiceKind::Ferry {
            enriched.push(edge);
            continue;
        }
        let from = edge.from_city_id.as_str();
        let to = edge.to_city_id.as_str();
        let serving = index.serving(from, to);

        if serving.is_empty() {
            if has_trip_provenance(&edge) {
                edge.itinerary.direct = Some(true);
                edge.change_count_estimate = Some(0);
                stats.direct_from_provenance += 1;
            } else if let Some(changes) = index.min_changes(from, to, rules) {
                edge.itinerary.direct = Some(changes == 0);
                edge.change_count_estimate = Some(changes);
                stats.transfer_found += 1;
            } else {
                edge.itinerary.direct = None;
                edge.change_count_estimate = None;
                stats.unknown += 1;
            }
            *stats
                .class_counts
                .entry(edge.service_class.as_str().to_string())
                .or_default() += 1;
            enriched.push(edge);
            continue;
        }

        stats.served_by_pattern += 1;
        let fastest = serving
            .iter()
            .filter_map(|&(pattern, i, j)| {
                let view = &index.views[pattern];
                // Reverse-direction service has i > j only if stored reversed;
                // durations are always measured along the pattern's own order.
                let (lo, hi) = if i < j { (i, j) } else { (j, i) };
                view.duration_min(lo, hi).map(|minutes| (pattern, minutes))
            })
            .min_by_key(|&(pattern, minutes)| {
                let view = &index.views[pattern];
                (
                    minutes,
                    std::cmp::Reverse(view.class.rank()),
                    std::cmp::Reverse(view.weight()),
                )
            })
            .map(|(pattern, _)| pattern)
            .unwrap_or(serving[0].0);
        let fastest_view = &index.views[fastest];
        edge.service_class = fastest_view.class;
        edge.itinerary.night = fastest_view.night;
        edge.itinerary.direct = Some(true);
        edge.change_count_estimate = Some(0);

        // Frequency and first/last departure over the representative weekday.
        let mut departure_minutes: Vec<u32> = Vec::new();
        let mut any_weekday_data = false;
        let mut operator_weight: BTreeMap<String, u64> = BTreeMap::new();
        let mut line_weight: Vec<(u32, u64)> = Vec::new();
        for &(pattern, i, j) in &serving {
            let view = &index.views[pattern];
            let boarding = if i < j { i } else { j };
            if view.has_weekday_data
                && let Some(offset) = view.departure_offset(boarding)
            {
                any_weekday_data = true;
                departure_minutes.extend(view.departures.iter().map(|d| (d * 60 + offset) / 60));
            }
            if let Some(operator) = &view.operator {
                *operator_weight.entry(operator.clone()).or_default() += view.weight().max(1);
            }
            let next_id = u32::try_from(line_table.len()).unwrap_or(u32::MAX);
            let line_id = *line_ids.entry(view.line.clone()).or_insert_with(|| {
                line_table.push(view.line.clone());
                next_id
            });
            if let Some(slot) = line_weight.iter_mut().find(|(id, _)| *id == line_id) {
                slot.1 += view.weight();
            } else {
                line_weight.push((line_id, view.weight()));
            }
        }
        departure_minutes.sort_unstable();
        if any_weekday_data && !departure_minutes.is_empty() {
            edge.itinerary.frequency_per_weekday =
                Some(u16::try_from(departure_minutes.len()).unwrap_or(u16::MAX));
            edge.itinerary.first_departure = departure_minutes.first().map(|m| format_clock(*m));
            edge.itinerary.last_departure = departure_minutes.last().map(|m| format_clock(*m));
            stats.with_frequency += 1;
        }
        let mut operators: Vec<(String, u64)> = operator_weight.into_iter().collect();
        operators.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        edge.itinerary.operators = operators.iter().map(|(name, _)| name.clone()).collect();
        if !edge.itinerary.operators.is_empty() {
            stats.with_operators += 1;
        }
        line_weight.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        if edge.itinerary.night {
            stats.night_edges += 1;
        }
        *stats
            .class_counts
            .entry(edge.service_class.as_str().to_string())
            .or_default() += 1;

        details.push(EdgeDetailRecord {
            from_city_id: edge.from_city_id.clone(),
            to_city_id: edge.to_city_id.clone(),
            frequency_per_weekday: edge.itinerary.frequency_per_weekday,
            first_departure: edge.itinerary.first_departure.clone(),
            last_departure: edge.itinerary.last_departure.clone(),
            operators: operators
                .iter()
                .map(|(name, _)| EdgeOperatorRecord {
                    name: name.clone(),
                    booking_provider: booking
                        .provider_for_operator(name)
                        .map(|provider| provider.export.id.clone()),
                })
                .collect(),
            lines: line_weight.iter().map(|(id, _)| *id).collect(),
        });
        enriched.push(edge);
    }

    EnrichmentOutput {
        edges: enriched,
        details: EdgeDetailArtifact {
            schema_version: DATASET_SCHEMA_VERSION,
            lines: line_table,
            edges: details,
        },
        stats,
    }
}

/// The boot-time edge shape: verbose itinerary fields are dropped (they live
/// in the edge-details artifact).
pub fn compact_edges_for_boot(edges: &[TravelEdge]) -> Vec<TravelEdge> {
    edges
        .iter()
        .map(|edge| {
            let mut edge = edge.clone();
            edge.itinerary = edge.itinerary.compact();
            edge
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_dataset::ServicePatternStopRecord;
    use aetrain_domain::{CityId, EdgeItinerary};

    fn rules() -> ServiceRules {
        ServiceRules::default_rules().expect("rules")
    }

    fn booking() -> BookingTable {
        BookingTable::default_table().expect("booking")
    }

    fn city(id: &str) -> CityId {
        CityId::new(id).expect("city id")
    }

    struct PatternSpec<'a> {
        id: &'a str,
        route_type: i16,
        short_name: &'a str,
        agency: Option<&'a str>,
        /// (city, arrival_s, departure_s)
        stops: Vec<(&'a str, u32, u32)>,
        weekday_departures: Vec<u16>,
    }

    fn pattern(spec: PatternSpec<'_>) -> ServicePatternRecord {
        let stops = spec
            .stops
            .iter()
            .enumerate()
            .map(
                |(index, (city_id, arrival, departure))| ServicePatternStopRecord {
                    stop_index: index as u16,
                    stop_sequence: index as u32,
                    source_stop_id: format!("stop-{index}"),
                    station_key: format!("{city_id}-station"),
                    station_id: None,
                    city_id: Some(city(city_id)),
                    display_name: (*city_id).to_string(),
                    lat_e5: 0,
                    lon_e5: 0,
                    arrival_seconds: Some(*arrival),
                    departure_seconds: Some(*departure),
                },
            )
            .collect::<Vec<_>>();
        ServicePatternRecord {
            pattern_id: spec.id.to_string(),
            source_id: "test-gtfs".to_string(),
            route_id: format!("route-{}", spec.id),
            route_type: spec.route_type,
            mode: ServicePatternMode::Rail,
            replacement_bus: false,
            trip_count: spec.weekday_departures.len().max(1) as u32,
            sample_trip_ids: Vec::new(),
            service_ids: Vec::new(),
            headsigns: Vec::new(),
            service_date_count: 0,
            first_service_date: None,
            last_service_date: None,
            stop_count: stops.len() as u16,
            mapped_city_count: stops.len() as u16,
            direct_journey_pair_count: 0,
            stops,
            agency_name: spec.agency.map(str::to_string),
            route_short_name: Some(spec.short_name.to_string()),
            route_long_name: None,
            representative_weekday: (!spec.weekday_departures.is_empty())
                .then(|| "20260701".to_string()),
            weekday_departure_minutes: spec.weekday_departures,
        }
    }

    fn edge(from: &str, to: &str, duration_min: u32, provenance: &str) -> TravelEdge {
        TravelEdge {
            from_city_id: city(from),
            to_city_id: city(to),
            duration_min,
            service_kind: ServiceKind::Rail,
            service_class: ServiceClass::Regional,
            change_count_estimate: Some(0),
            source_confidence: 80,
            provenance: vec![provenance.to_string()],
            itinerary: EdgeItinerary::default(),
        }
    }

    const H: u32 = 3600;

    #[test]
    fn derives_class_night_direct_frequency_and_operators_from_patterns() {
        // Fast SNCF TGV Paris -> Lyon with 3 weekday departures (06:00, 12:30,
        // 21:15) and a slower regional with 2 (07:10, 18:00).
        let tgv = pattern(PatternSpec {
            id: "tgv",
            route_type: 101,
            short_name: "TGV INOUI",
            agency: Some("SNCF Voyageurs"),
            stops: vec![("paris-fr", 6 * H, 6 * H), ("lyon-fr", 8 * H, 8 * H)],
            weekday_departures: vec![360, 750, 1275],
        });
        let ter = pattern(PatternSpec {
            id: "ter",
            route_type: 106,
            short_name: "TER",
            agency: Some("SNCF Voyageurs"),
            stops: vec![("paris-fr", 7 * H, 7 * H), ("lyon-fr", 11 * H, 11 * H)],
            weekday_departures: vec![430, 1080],
        });
        let out = enrich_edges(
            &[edge("paris-fr", "lyon-fr", 120, "test-gtfs:r1")],
            &[ter, tgv],
            &rules(),
            &booking(),
        );
        let result = &out.edges[0];
        assert_eq!(result.service_class, ServiceClass::HighSpeed);
        assert!(!result.itinerary.night);
        assert_eq!(result.itinerary.direct, Some(true));
        assert_eq!(result.change_count_estimate, Some(0));
        assert_eq!(result.itinerary.frequency_per_weekday, Some(5));
        assert_eq!(result.itinerary.first_departure.as_deref(), Some("06:00"));
        assert_eq!(result.itinerary.last_departure.as_deref(), Some("21:15"));
        assert_eq!(
            result.itinerary.operators,
            vec!["SNCF Voyageurs".to_string()]
        );
        let detail = &out.details.edges[0];
        assert_eq!(
            detail.operators[0].booking_provider.as_deref(),
            Some("sncf-connect")
        );
        assert_eq!(detail.lines.len(), 2);
        assert_eq!(out.details.lines.len(), 2);
        assert_eq!(out.stats.with_frequency, 1);
    }

    #[test]
    fn frequency_offsets_apply_per_hop_and_operators_order_by_trip_share() {
        // Three stops; the Lyon -> Marseille hop departs 2 h after the origin.
        let main = pattern(PatternSpec {
            id: "main",
            route_type: 102,
            short_name: "IC 1",
            agency: Some("Big Operator"),
            stops: vec![
                ("paris-fr", H, H),
                ("lyon-fr", 3 * H, 3 * H + 300),
                ("marseille-fr", 5 * H, 5 * H),
            ],
            weekday_departures: vec![60, 600, 1200],
        });
        let minor = pattern(PatternSpec {
            id: "minor",
            route_type: 102,
            short_name: "IC 2",
            agency: Some("Small Operator"),
            stops: vec![("lyon-fr", 0, 0), ("marseille-fr", 2 * H, 2 * H)],
            weekday_departures: vec![900],
        });
        let out = enrich_edges(
            &[edge("lyon-fr", "marseille-fr", 115, "test-gtfs:r")],
            &[minor, main],
            &rules(),
            &booking(),
        );
        let result = &out.edges[0];
        // main: 60+125=185 -> 03:05, 600+125 -> 12:25, 1200+125 -> 22:05; minor 900 -> 15:00.
        assert_eq!(result.itinerary.frequency_per_weekday, Some(4));
        assert_eq!(result.itinerary.first_departure.as_deref(), Some("03:05"));
        assert_eq!(result.itinerary.last_departure.as_deref(), Some("22:05"));
        assert_eq!(
            result.itinerary.operators,
            vec!["Big Operator".to_string(), "Small Operator".to_string()]
        );
        assert_eq!(result.service_class, ServiceClass::Intercity);
    }

    #[test]
    fn night_service_detected_by_route_type_brand_and_time_rule() {
        let by_type = pattern(PatternSpec {
            id: "sleeper",
            route_type: 105,
            short_name: "X",
            agency: None,
            stops: vec![("a-aa", 0, 0), ("b-bb", H, H)],
            weekday_departures: vec![1380],
        });
        let by_time = pattern(PatternSpec {
            id: "late",
            route_type: 2,
            short_name: "Z",
            agency: None,
            stops: vec![("c-cc", 22 * H, 22 * H), ("d-dd", 31 * H, 31 * H)],
            weekday_departures: vec![1320],
        });
        let by_brand = pattern(PatternSpec {
            id: "brand",
            route_type: 2,
            short_name: "Nightjet 237",
            agency: Some("ÖBB"),
            stops: vec![("e-ee", 10 * H, 10 * H), ("f-ff", 11 * H, 11 * H)],
            weekday_departures: vec![600],
        });
        let day = pattern(PatternSpec {
            id: "day",
            route_type: 2,
            short_name: "RE 1",
            agency: None,
            stops: vec![("g-gg", 10 * H, 10 * H), ("h-hh", 18 * H, 18 * H)],
            weekday_departures: vec![600],
        });
        let out = enrich_edges(
            &[
                edge("a-aa", "b-bb", 60, "test-gtfs:1"),
                edge("c-cc", "d-dd", 540, "test-gtfs:2"),
                edge("e-ee", "f-ff", 60, "test-gtfs:3"),
                edge("g-gg", "h-hh", 480, "test-gtfs:4"),
            ],
            &[by_type, by_time, by_brand, day],
            &rules(),
            &booking(),
        );
        assert!(out.edges[0].itinerary.night);
        assert_eq!(out.edges[0].service_class, ServiceClass::Sleeper);
        assert!(out.edges[1].itinerary.night);
        assert_eq!(out.edges[1].service_class, ServiceClass::Regional);
        assert!(out.edges[2].itinerary.night);
        assert_eq!(out.edges[2].service_class, ServiceClass::Sleeper);
        assert!(!out.edges[3].itinerary.night);
        assert_eq!(out.stats.night_edges, 3);
    }

    #[test]
    fn patterns_without_weekday_data_leave_frequency_unknown() {
        let legacy = pattern(PatternSpec {
            id: "legacy",
            route_type: 2,
            short_name: "R",
            agency: None,
            stops: vec![("a-aa", 0, 0), ("b-bb", 1800, 1800)],
            weekday_departures: Vec::new(),
        });
        let out = enrich_edges(
            &[edge("a-aa", "b-bb", 30, "test-gtfs:1")],
            &[legacy],
            &rules(),
            &booking(),
        );
        let result = &out.edges[0];
        assert_eq!(result.itinerary.direct, Some(true));
        assert_eq!(result.itinerary.frequency_per_weekday, None);
        assert_eq!(result.itinerary.first_departure, None);
        assert!(result.itinerary.operators.is_empty());
    }

    #[test]
    fn source_operator_fallback_names_the_feed_publisher() {
        let mut sncf = pattern(PatternSpec {
            id: "s",
            route_type: 2,
            short_name: "TER",
            agency: None,
            stops: vec![("a-aa", 0, 0), ("b-bb", 600, 600)],
            weekday_departures: vec![480],
        });
        sncf.source_id = "sncf-fr-gtfs".to_string();
        let out = enrich_edges(
            &[edge("a-aa", "b-bb", 10, "sncf-fr-gtfs:1")],
            &[sncf],
            &rules(),
            &booking(),
        );
        assert_eq!(out.edges[0].itinerary.operators, vec!["SNCF".to_string()]);
    }

    #[test]
    fn skip_stop_service_counts_as_direct_and_reverse_direction_is_accepted() {
        let express = pattern(PatternSpec {
            id: "express",
            route_type: 102,
            short_name: "IC",
            agency: None,
            stops: vec![("a-aa", 0, 0), ("m-mm", H, H), ("b-bb", 2 * H, 2 * H)],
            weekday_departures: vec![480],
        });
        // No A-B hop is adjacent, and the edge is stored B -> A.
        let out = enrich_edges(
            &[
                edge("a-aa", "b-bb", 120, "geometry:x"),
                edge("b-bb", "a-aa", 120, "geometry:x"),
            ],
            &[express],
            &rules(),
            &booking(),
        );
        for result in &out.edges {
            assert_eq!(result.itinerary.direct, Some(true));
            assert_eq!(result.change_count_estimate, Some(0));
            assert_eq!(result.service_class, ServiceClass::Intercity);
        }
    }

    fn transfer_fixture() -> Vec<ServicePatternRecord> {
        // A -> X at 08:00..09:00, X -> B departing 09:20 (>= 8 min change) and
        // another X -> B departing 09:05 (too tight), plus C only reachable by
        // two changes: A -> X, X -> Y, Y -> C.
        vec![
            pattern(PatternSpec {
                id: "ax",
                route_type: 102,
                short_name: "IC",
                agency: None,
                stops: vec![("a-aa", 0, 0), ("x-xx", 3600, 3600)],
                weekday_departures: vec![480],
            }),
            pattern(PatternSpec {
                id: "xb",
                route_type: 102,
                short_name: "IC",
                agency: None,
                stops: vec![("x-xx", 0, 0), ("b-bb", 1800, 1800)],
                weekday_departures: vec![545, 560],
            }),
            pattern(PatternSpec {
                id: "xy",
                route_type: 102,
                short_name: "IC",
                agency: None,
                stops: vec![("x-xx", 0, 0), ("y-yy", 1200, 1200)],
                weekday_departures: vec![570],
            }),
            pattern(PatternSpec {
                id: "yc",
                route_type: 102,
                short_name: "IC",
                agency: None,
                stops: vec![("y-yy", 0, 0), ("c-cc", 1200, 1200)],
                weekday_departures: vec![600],
            }),
        ]
    }

    #[test]
    fn transfer_search_finds_minimum_changes_respecting_min_change_time() {
        let patterns = transfer_fixture();
        let rules = rules();
        assert_eq!(
            min_changes_between(&patterns, "a-aa", "x-xx", &rules),
            Some(0)
        );
        assert_eq!(
            min_changes_between(&patterns, "a-aa", "b-bb", &rules),
            Some(1)
        );
        assert_eq!(
            min_changes_between(&patterns, "a-aa", "c-cc", &rules),
            Some(2)
        );
        assert_eq!(min_changes_between(&patterns, "c-cc", "a-aa", &rules), None);
        assert_eq!(
            min_changes_between(&patterns, "a-aa", "nowhere-zz", &rules),
            None
        );
    }

    #[test]
    fn transfer_search_honours_min_change_minutes_and_max_changes() {
        // Arrival at X is 09:00 (540); the only X -> B trips leave 09:05 and
        // 09:20. With a 25 minute change time both are missed.
        let patterns = transfer_fixture();
        let strict =
            ServiceRules::from_toml_str(&crate::service_rules::DEFAULT_RULES_TOML.replace(
                "default_min_change_minutes = 8",
                "default_min_change_minutes = 25",
            ))
            .unwrap();
        // 09:00 + 25 = 09:25: neither 09:05 (545) nor 09:20 (560) works.
        assert_eq!(
            min_changes_between(&patterns, "a-aa", "b-bb", &strict),
            None
        );
        let one_change = ServiceRules::from_toml_str(
            &crate::service_rules::DEFAULT_RULES_TOML.replace("max_changes = 2", "max_changes = 1"),
        )
        .unwrap();
        assert_eq!(
            min_changes_between(&patterns, "a-aa", "b-bb", &one_change),
            Some(1)
        );
        assert_eq!(
            min_changes_between(&patterns, "a-aa", "c-cc", &one_change),
            None
        );
    }

    #[test]
    fn edges_without_serving_pattern_use_transfer_search_or_stay_unknown() {
        let patterns = transfer_fixture();
        let out = enrich_edges(
            &[
                // Synthetic edge, no trip provenance, reachable with 1 change.
                edge("a-aa", "b-bb", 90, "geometry:synthetic"),
                // Unreachable synthetic edge: unknown, not 0.
                edge("c-cc", "a-aa", 90, "geometry:synthetic"),
                // GTFS-built hop with no pattern in this artifact: direct by construction.
                edge("p-pp", "q-qq", 5, "other-gtfs:7"),
            ],
            &patterns,
            &rules(),
            &booking(),
        );
        assert_eq!(out.edges[0].itinerary.direct, Some(false));
        assert_eq!(out.edges[0].change_count_estimate, Some(1));
        assert_eq!(out.edges[1].itinerary.direct, None);
        assert_eq!(out.edges[1].change_count_estimate, None);
        assert_eq!(out.edges[2].itinerary.direct, Some(true));
        assert_eq!(out.edges[2].change_count_estimate, Some(0));
        assert_eq!(out.stats.transfer_found, 1);
        assert_eq!(out.stats.unknown, 1);
        assert_eq!(out.stats.direct_from_provenance, 1);
    }

    #[test]
    fn replacement_bus_patterns_never_serve_rail_edges() {
        let mut bus = pattern(PatternSpec {
            id: "bus",
            route_type: 3,
            short_name: "Car",
            agency: None,
            stops: vec![("a-aa", 0, 0), ("b-bb", 600, 600)],
            weekday_departures: vec![480],
        });
        bus.mode = ServicePatternMode::ReplacementBus;
        bus.replacement_bus = true;
        let out = enrich_edges(
            &[edge("a-aa", "b-bb", 10, "geometry:x")],
            &[bus],
            &rules(),
            &booking(),
        );
        assert_eq!(out.edges[0].itinerary.direct, None);
        assert_eq!(out.edges[0].service_class, ServiceClass::Regional);
    }

    #[test]
    fn compact_edges_drop_verbose_fields_and_json_round_trips_old_datasets() {
        let mut full = edge("a-aa", "b-bb", 10, "test-gtfs:1");
        full.itinerary = EdgeItinerary {
            night: true,
            direct: Some(true),
            frequency_per_weekday: Some(9),
            first_departure: Some("05:40".into()),
            last_departure: Some("23:10".into()),
            operators: vec!["SNCF".into()],
        };
        let compact = compact_edges_for_boot(std::slice::from_ref(&full));
        assert!(compact[0].itinerary.night);
        assert_eq!(compact[0].itinerary.direct, Some(true));
        assert_eq!(compact[0].itinerary.frequency_per_weekday, None);
        assert!(compact[0].itinerary.operators.is_empty());
        let json = serde_json::to_value(&compact[0]).unwrap();
        assert_eq!(json["night"], true);
        assert_eq!(json["direct"], true);
        assert!(json.get("operators").is_none());
        assert!(json.get("frequency_per_weekday").is_none());

        // An edge written before these fields existed still loads.
        let old = r#"{"from_city_id":"a-aa","to_city_id":"b-bb","duration_min":7,
            "service_kind":"rail","service_class":"regional","change_count_estimate":0,
            "source_confidence":60,"provenance":["x:1"]}"#;
        let parsed: TravelEdge = serde_json::from_str(old).unwrap();
        assert_eq!(parsed.itinerary, EdgeItinerary::default());
        // And the full edge round-trips through flatten.
        let again: TravelEdge =
            serde_json::from_str(&serde_json::to_string(&full).unwrap()).unwrap();
        assert_eq!(again, full);
    }

    #[test]
    fn format_clock_wraps_after_midnight() {
        assert_eq!(format_clock(0), "00:00");
        assert_eq!(format_clock(1470), "00:30");
        assert_eq!(format_clock(1275), "21:15");
    }
}

//! Reference data gathered in the first pass over the delivery: sites (stop places and
//! quays), scheduled stop points and their assignments, lines, routes, journey
//! patterns, destination displays and operators. Everything here is small relative
//! to the service journeys, which are streamed in the second pass.

use std::collections::HashMap;

use crate::xml::Node;

/// Element names consumed by the first pass.
pub const CATALOG_ENTITIES: &[&str] = &[
    "StopPlace",
    "ScheduledStopPoint",
    "PassengerStopAssignment",
    "Line",
    "FlexibleLine",
    "Route",
    "JourneyPattern",
    "ServiceJourneyPattern",
    "DestinationDisplay",
    "Operator",
    "Authority",
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LatLon {
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone)]
pub struct Quay {
    pub name: Option<String>,
    pub public_code: Option<String>,
    pub location: Option<LatLon>,
    pub uic: Option<String>,
}

#[derive(Debug, Clone)]
pub struct StopPlace {
    pub name: String,
    pub location: Option<LatLon>,
    pub uic: Option<String>,
    pub private_code: Option<String>,
    pub quays: Vec<(String, Quay)>,
}

#[derive(Debug, Clone)]
pub struct ScheduledStopPoint {
    pub name: Option<String>,
    pub location: Option<LatLon>,
}

#[derive(Debug, Clone, Default)]
pub struct StopAssignment {
    pub stop_place: Option<String>,
    pub quay: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Line {
    pub name: String,
    pub short_name: Option<String>,
    pub mode: Option<String>,
    pub submode: Option<String>,
    pub operator: Option<String>,
}

#[derive(Debug, Clone)]
pub struct JourneyPattern {
    pub route: Option<String>,
    pub line: Option<String>,
    pub destination: Option<String>,
    /// `StopPointInJourneyPattern` ids in order, for journeys that do not reference
    /// them explicitly.
    pub points: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Operator {
    pub name: String,
    pub url: Option<String>,
}

#[derive(Debug, Default)]
pub struct Catalog {
    pub stop_places: HashMap<String, StopPlace>,
    /// Quay id -> owning stop place id.
    /// Derived by [`Catalog::finish`] from the final `stop_places` map: quay id ->
    /// (owning stop place id, index into its `quays`).
    pub quay_parent: HashMap<String, (String, usize)>,
    pub duplicate_quay_ids: usize,
    pub located_by_gazetteer: usize,
    pub scheduled_points: HashMap<String, ScheduledStopPoint>,
    pub assignments: HashMap<String, StopAssignment>,
    pub lines: HashMap<String, Line>,
    pub routes: HashMap<String, String>,
    pub patterns: HashMap<String, JourneyPattern>,
    /// `StopPointInJourneyPattern` id -> `ScheduledStopPoint` id.
    pub pattern_points: HashMap<String, String>,
    pub destinations: HashMap<String, String>,
    pub operators: HashMap<String, Operator>,
    pub stops_without_wgs84: usize,
}

fn clean(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn parse_location(location: &Node) -> Option<LatLon> {
    let lat = location
        .text_of("Latitude")
        .and_then(|v| v.parse::<f64>().ok());
    let lon = location
        .text_of("Longitude")
        .and_then(|v| v.parse::<f64>().ok());
    if let (Some(lat), Some(lon)) = (lat, lon) {
        return Some(LatLon { lat, lon });
    }
    // GML `pos`: "<first> <second>". EPSG:4326 declares lat/lon order; fall back to
    // lon/lat when the first value cannot be a latitude.
    let pos = location.text_of("pos")?;
    let mut parts = pos.split_whitespace();
    let first = parts.next()?.parse::<f64>().ok()?;
    let second = parts.next()?.parse::<f64>().ok()?;
    let srs = location.attr("srsName").unwrap_or("");
    let projected =
        !srs.is_empty() && !srs.contains("4326") && !srs.to_ascii_lowercase().contains("wgs");
    if projected {
        return None;
    }
    if first.abs() > 90.0 {
        Some(LatLon {
            lat: second,
            lon: first,
        })
    } else {
        Some(LatLon {
            lat: first,
            lon: second,
        })
    }
}

fn valid(location: LatLon) -> bool {
    location.lat.is_finite()
        && location.lon.is_finite()
        && (-90.0..=90.0).contains(&location.lat)
        && (-180.0..=180.0).contains(&location.lon)
        && !(location.lat == 0.0 && location.lon == 0.0)
}

fn node_location(node: &Node) -> Option<LatLon> {
    let location = node
        .child("Centroid")
        .and_then(|centroid| centroid.child("Location"))
        .or_else(|| node.child("Location"))?;
    parse_location(location)
}

fn key_value(node: &Node, needle: &str) -> Option<String> {
    let list = node.child("keyList").or_else(|| node.child("KeyList"))?;
    for entry in list.children_named("KeyValue") {
        let key = entry.text_of("Key")?;
        if key.to_ascii_lowercase().contains(needle) {
            return entry.text_of("Value").and_then(clean);
        }
    }
    None
}

fn uic_code(node: &Node) -> Option<String> {
    if let Some(code) = node.child("PrivateCode")
        && code
            .attr("type")
            .is_some_and(|kind| kind.to_ascii_lowercase().contains("uic"))
    {
        return clean(&code.text);
    }
    key_value(node, "uic")
}

fn mode_of(node: &Node) -> (Option<String>, Option<String>) {
    let mode = node.text_of("TransportMode").map(str::to_string);
    let submode = node
        .child("TransportSubmode")
        .and_then(|sub| sub.children.iter().find_map(|child| clean(&child.text)))
        .or_else(|| node.text_of("TransportSubmode").map(str::to_string));
    (mode, submode)
}

/// A stop resolved to concrete data; every field access is fallible-free.
pub enum StopRef<'a> {
    Quay {
        place_id: &'a str,
        place: &'a StopPlace,
        quay: &'a Quay,
        location: LatLon,
    },
    Place {
        place: &'a StopPlace,
        location: LatLon,
    },
    Point {
        point: &'a ScheduledStopPoint,
        location: LatLon,
    },
}

pub fn journey_mode(node: &Node) -> (Option<String>, Option<String>) {
    mode_of(node)
}

impl Catalog {
    pub fn ingest(&mut self, node: &Node) {
        let Some(id) = node.id() else { return };
        match node.name.as_str() {
            "StopPlace" => self.ingest_stop_place(id, node),
            "ScheduledStopPoint" => {
                let location = node_location(node).filter(|l| valid(*l));
                self.scheduled_points.insert(
                    id.to_string(),
                    ScheduledStopPoint {
                        name: node.text_of("Name").and_then(clean),
                        location,
                    },
                );
            }
            "PassengerStopAssignment" => {
                if let Some(point) = node.ref_of("ScheduledStopPointRef") {
                    self.assignments.insert(
                        point.to_string(),
                        StopAssignment {
                            stop_place: node.ref_of("StopPlaceRef").map(str::to_string),
                            quay: node.ref_of("QuayRef").map(str::to_string),
                        },
                    );
                }
            }
            "Line" | "FlexibleLine" => {
                let (mode, submode) = mode_of(node);
                self.lines.insert(
                    id.to_string(),
                    Line {
                        name: node
                            .text_of("Name")
                            .or_else(|| node.text_of("PublicCode"))
                            .unwrap_or(id)
                            .to_string(),
                        short_name: node
                            .text_of("PublicCode")
                            .or_else(|| node.text_of("ShortName"))
                            .and_then(clean),
                        mode,
                        submode,
                        operator: node
                            .ref_of("OperatorRef")
                            .or_else(|| node.ref_of("AuthorityRef"))
                            .map(str::to_string),
                    },
                );
            }
            "Route" => {
                if let Some(line) = node.ref_of("LineRef") {
                    self.routes.insert(id.to_string(), line.to_string());
                }
            }
            "JourneyPattern" | "ServiceJourneyPattern" => self.ingest_pattern(id, node),
            "DestinationDisplay" => {
                if let Some(text) = node
                    .text_of("FrontText")
                    .or_else(|| node.text_of("Name"))
                    .and_then(clean)
                {
                    self.destinations.insert(id.to_string(), text);
                }
            }
            "Operator" | "Authority" => {
                if let Some(name) = node
                    .text_of("Name")
                    .or_else(|| node.text_of("ShortName"))
                    .and_then(clean)
                {
                    let url = node
                        .child("ContactDetails")
                        .and_then(|contact| contact.text_of("Url"))
                        .and_then(clean);
                    self.operators
                        .insert(id.to_string(), Operator { name, url });
                }
            }
            _ => {}
        }
    }

    fn ingest_stop_place(&mut self, id: &str, node: &Node) {
        let name = node.text_of("Name").and_then(clean).unwrap_or_default();
        let location = node_location(node);
        let mut place_location = location.filter(|l| valid(*l));
        if location.is_none() || place_location.is_none() {
            self.stops_without_wgs84 += 1;
        }
        let mut quays = Vec::new();
        if let Some(container) = node.child("quays") {
            for quay in container.children_named("Quay") {
                let Some(quay_id) = quay.id() else { continue };
                let quay_location = node_location(quay).filter(|l| valid(*l));
                quays.push((
                    quay_id.to_string(),
                    Quay {
                        name: quay.text_of("Name").and_then(clean),
                        public_code: quay.text_of("PublicCode").and_then(clean),
                        location: quay_location,
                        uic: uic_code(quay),
                    },
                ));
            }
        }
        if place_location.is_none() {
            let located: Vec<LatLon> = quays.iter().filter_map(|(_, q)| q.location).collect();
            if !located.is_empty() {
                let count = located.len() as f64;
                place_location = Some(LatLon {
                    lat: located.iter().map(|l| l.lat).sum::<f64>() / count,
                    lon: located.iter().map(|l| l.lon).sum::<f64>() / count,
                });
            }
        }
        self.stop_places.insert(
            id.to_string(),
            StopPlace {
                name,
                location: place_location,
                uic: uic_code(node),
                private_code: node.text_of("PrivateCode").and_then(clean),
                quays,
            },
        );
    }

    fn ingest_pattern(&mut self, id: &str, node: &Node) {
        let mut points: Vec<(u32, usize, String)> = Vec::new();
        let mut destination = node.ref_of("DestinationDisplayRef").map(str::to_string);
        if let Some(sequence) = node.child("pointsInSequence") {
            for (position, point) in sequence
                .children_named("StopPointInJourneyPattern")
                .enumerate()
            {
                let (Some(point_id), Some(stop)) =
                    (point.id(), point.ref_of("ScheduledStopPointRef"))
                else {
                    continue;
                };
                let order = point
                    .attr("order")
                    .and_then(|value| value.parse::<u32>().ok())
                    .unwrap_or(position as u32);
                self.pattern_points
                    .insert(point_id.to_string(), stop.to_string());
                if destination.is_none() {
                    destination = point.ref_of("DestinationDisplayRef").map(str::to_string);
                }
                points.push((order, position, point_id.to_string()));
            }
        }
        points.sort_by_key(|(order, position, _)| (*order, *position));
        self.patterns.insert(
            id.to_string(),
            JourneyPattern {
                route: node.ref_of("RouteRef").map(str::to_string),
                line: node.ref_of("LineRef").map(str::to_string),
                destination,
                points: points.into_iter().map(|(_, _, point)| point).collect(),
            },
        );
    }

    /// Line of a journey pattern, via the pattern itself or its route.
    /// Derives the quay index from the final `stop_places` map (so duplicated or
    /// re-defined stop places cannot leave it inconsistent) and fills missing
    /// locations from the gazetteer.
    pub fn finish(&mut self, gazetteer: Option<&crate::gazetteer::Gazetteer>) {
        let mut ids: Vec<&String> = self.stop_places.keys().collect();
        ids.sort();
        let mut index = HashMap::new();
        for id in ids {
            for (position, (quay_id, _)) in self.stop_places[id].quays.iter().enumerate() {
                if index
                    .insert(quay_id.clone(), (id.clone(), position))
                    .is_some()
                {
                    self.duplicate_quay_ids += 1;
                }
            }
        }
        self.quay_parent = index;
        let Some(gazetteer) = gazetteer else { return };
        for (id, place) in &mut self.stop_places {
            if place.location.is_none()
                && let Some((name, location)) =
                    gazetteer.locate(&[id, place.private_code.as_deref().unwrap_or("")])
            {
                place.location = Some(location);
                if place.name.is_empty() {
                    place.name = name.to_string();
                }
                self.located_by_gazetteer += 1;
            }
        }
        for (id, point) in &mut self.scheduled_points {
            if point.location.is_none()
                && let Some((_, location)) = gazetteer.locate(&[id])
            {
                point.location = Some(location);
                self.located_by_gazetteer += 1;
            }
        }
    }

    /// Resolves a GTFS stop id to its data, `None` when anything is missing or
    /// inconsistent (unknown id, dangling quay, no coordinates).
    pub fn stop_ref(&self, id: &str) -> Option<StopRef<'_>> {
        if let Some((place_id, position)) = self.quay_parent.get(id) {
            let place = self.stop_places.get(place_id)?;
            let quay = &place.quays.get(*position)?.1;
            let location = quay.location.or(place.location)?;
            return Some(StopRef::Quay {
                place_id: place_id.as_str(),
                place,
                quay,
                location,
            });
        }
        if let Some(place) = self.stop_places.get(id) {
            return place
                .location
                .map(|location| StopRef::Place { place, location });
        }
        let point = self.scheduled_points.get(id)?;
        point
            .location
            .map(|location| StopRef::Point { point, location })
    }

    pub fn line_of_pattern(&self, pattern: &str) -> Option<&str> {
        let pattern = self.patterns.get(pattern)?;
        pattern.line.as_deref().or_else(|| {
            pattern
                .route
                .as_deref()
                .and_then(|r| self.routes.get(r))
                .map(String::as_str)
        })
    }
}

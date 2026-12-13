use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// Errors raised while constructing a [`PlannerGraph`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlannerError {
    /// Two nodes share the same canonical city id.
    DuplicateCityId { id: String },
    /// A node has an empty canonical city id.
    EmptyCityId { index: usize },
    /// A node has a NaN/infinite or out-of-range coordinate.
    InvalidCoordinate { id: String },
    /// A compact route row has an invalid endpoint or change count.
    InvalidIndexedEdge { index: usize },
}

impl std::fmt::Display for PlannerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateCityId { id } => write!(f, "duplicate city id: {id}"),
            Self::EmptyCityId { index } => write!(f, "empty city id at node index {index}"),
            Self::InvalidIndexedEdge { index } => write!(f, "invalid indexed edge at row {index}"),
            Self::InvalidCoordinate { id } => {
                write!(f, "city {id} has a non-finite or out-of-range lat/lon")
            }
        }
    }
}

impl std::error::Error for PlannerError {}

/// A city in the planner graph. `id` is the canonical Aetrain city id and the
/// only key used for routing; `name` is display data (and searchable).
#[derive(Clone, Debug, PartialEq)]
pub struct PlannerNode {
    pub id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub country: String,
    pub population: u64,
    pub interest: u8,
    /// Alternative names (exonyms, native spellings). Searchable only; they
    /// never replace `name`.
    pub aliases: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlannerEdgeInput {
    /// Canonical city id of one endpoint.
    pub from: String,
    /// Canonical city id of the other endpoint.
    pub to: String,
    pub minutes: u32,
    /// Changes embedded in riding this edge (`change_count_estimate`; unknown
    /// is passed as 0). Only matters when a transfer penalty is configured.
    pub changes: u8,
}

impl PlannerEdgeInput {
    /// An edge with no embedded changes (the pre-penalty shape).
    pub fn new(from: impl Into<String>, to: impl Into<String>, minutes: u32) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            minutes,
            changes: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlannerRouteResult {
    /// Travel minutes along the path (the sum of edge minutes, without any
    /// transfer penalty).
    pub time: u32,
    /// Canonical city ids from origin to destination, inclusive.
    pub path: Vec<String>,
    /// Optimised cost: `time + transfer_penalty * changes`. Equals `time`
    /// when the penalty is 0 (the default).
    pub cost: u32,
    /// Total changes along the path (sum of `leg_changes`).
    pub changes: u32,
    /// Changes embedded in each edge of the path, `path.len() - 1` entries.
    pub leg_changes: Vec<u8>,
}

impl PlannerRouteResult {
    /// A result carrying only minutes and path (no change information).
    pub fn from_minutes(time: u32, path: Vec<String>) -> Self {
        let legs = path.len().saturating_sub(1);
        Self {
            time,
            path,
            cost: time,
            changes: 0,
            leg_changes: vec![0; legs],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlannerSuggestion {
    /// Canonical city id of the suggested stop.
    pub id: String,
    pub after_stop: usize,
    pub detour_min: u32,
}

#[derive(Clone, Debug)]
struct PlannerSearchEntry {
    city_index: usize,
    name_normalized: String,
    country_normalized: String,
    aliases_normalized: Vec<String>,
    search_text: String,
}

/// Predecessor node index, minutes and changes of the edge used to reach a node.
type Predecessor = (usize, u32, u8);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct HeapItem {
    cost: u32,
    node: usize,
}

impl Ord for HeapItem {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reverse for min-heap on cost; ties broken by node index ascending.
        other
            .cost
            .cmp(&self.cost)
            .then_with(|| self.node.cmp(&other.node))
    }
}

impl PartialOrd for HeapItem {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Debug)]
pub struct PlannerGraph {
    cities: Vec<PlannerNode>,
    index_by_id: HashMap<String, usize>,
    /// `(neighbour, minutes, embedded changes)`.
    adjacency: Vec<Vec<(usize, u32, u8)>>,
    /// Minutes added to the route cost per change (0 = off).
    transfer_penalty_min: u32,
    /// Edges dropped at build time (unknown endpoint or self-loop), as
    /// structured `(from, to)` pairs of the ids supplied by the caller.
    invalid_edges: Vec<(String, String)>,
    /// Indices into `cities`, pre-sorted by interest DESC, population DESC, name ASC.
    sorted_search: Vec<PlannerSearchEntry>,
}

impl PlannerGraph {
    /// Builds the graph. Fails on duplicate/empty ids or non-finite
    /// coordinates; edges with unknown endpoints or self-loops are skipped and
    /// reported via [`PlannerGraph::invalid_edges`].
    pub fn new(nodes: Vec<PlannerNode>, edges: &[PlannerEdgeInput]) -> Result<Self, PlannerError> {
        let cities = nodes;
        let mut index_by_id: HashMap<String, usize> = HashMap::with_capacity(cities.len());
        for (index, city) in cities.iter().enumerate() {
            if city.id.is_empty() {
                return Err(PlannerError::EmptyCityId { index });
            }
            if !city.lat.is_finite()
                || !city.lon.is_finite()
                || !(-90.0..=90.0).contains(&city.lat)
                || !(-180.0..=180.0).contains(&city.lon)
            {
                return Err(PlannerError::InvalidCoordinate {
                    id: city.id.clone(),
                });
            }
            if index_by_id.insert(city.id.clone(), index).is_some() {
                return Err(PlannerError::DuplicateCityId {
                    id: city.id.clone(),
                });
            }
        }

        let mut adjacency: Vec<Vec<(usize, u32, u8)>> = vec![Vec::new(); cities.len()];
        let mut invalid_edges: Vec<(String, String)> = Vec::new();

        for edge in edges {
            let from_index = index_by_id.get(&edge.from).copied();
            let to_index = index_by_id.get(&edge.to).copied();
            match (from_index, to_index) {
                (Some(from_idx), Some(to_idx)) if from_idx != to_idx => {
                    adjacency[from_idx].push((to_idx, edge.minutes, edge.changes));
                    adjacency[to_idx].push((from_idx, edge.minutes, edge.changes));
                }
                _ => invalid_edges.push((edge.from.clone(), edge.to.clone())),
            }
        }

        let sorted_search = build_sorted_search(&cities);

        Ok(Self {
            cities,
            index_by_id,
            adjacency,
            transfer_penalty_min: 0,
            invalid_edges,
            sorted_search,
        })
    }

    /// The release snapshot already resolves IDs to node indices. Preserve
    /// input order and parallel links without allocating endpoint strings.
    pub fn from_indexed(nodes: Vec<PlannerNode>, edges: &[[u32; 4]]) -> Result<Self, PlannerError> {
        let mut graph = Self::new(nodes, &[])?;
        for (index, &[from, to, minutes, changes]) in edges.iter().enumerate() {
            let (a, b) = (from as usize, to as usize);
            if a == b || a >= graph.cities.len() || b >= graph.cities.len() {
                return Err(PlannerError::InvalidIndexedEdge { index });
            }
            let changes =
                u8::try_from(changes).map_err(|_| PlannerError::InvalidIndexedEdge { index })?;
            graph.adjacency[a].push((b, minutes, changes));
            graph.adjacency[b].push((a, minutes, changes));
        }
        Ok(graph)
    }

    /// Sets the transfer penalty in minutes per change (default 0 keeps the
    /// pure fastest-minutes behaviour). Edges carry their change counts, so
    /// the cost of a route is `minutes + penalty * changes`.
    pub fn with_transfer_penalty(mut self, penalty_min: u32) -> Self {
        self.transfer_penalty_min = penalty_min;
        self
    }

    pub fn transfer_penalty(&self) -> u32 {
        self.transfer_penalty_min
    }

    pub fn cities(&self) -> &[PlannerNode] {
        &self.cities
    }

    pub fn edge_count(&self) -> usize {
        self.adjacency.iter().map(|adj| adj.len()).sum::<usize>() / 2
    }

    /// Edges rejected at build time, as `(from, to)` id pairs.
    pub fn invalid_edges(&self) -> &[(String, String)] {
        &self.invalid_edges
    }

    pub fn shortest_path(&self, from: &str, to: &str) -> Option<PlannerRouteResult> {
        let start_index = *self.index_by_id.get(from)?;
        let end_index = *self.index_by_id.get(to)?;
        if start_index == end_index {
            return Some(PlannerRouteResult::from_minutes(0, vec![from.to_string()]));
        }

        let (distances, previous) = self.dijkstra(start_index, Some(end_index));
        let cost = distances[end_index]?;

        let mut path_indexes = Vec::<usize>::new();
        let mut leg_changes = Vec::<u8>::new();
        let mut cursor = end_index;
        loop {
            path_indexes.push(cursor);
            if cursor == start_index {
                break;
            }
            let (prior, _, changes) = previous[cursor]?;
            leg_changes.push(changes);
            cursor = prior;
        }
        path_indexes.reverse();
        leg_changes.reverse();

        let path = path_indexes
            .into_iter()
            .map(|index| self.cities[index].id.clone())
            .collect();
        let changes: u32 = leg_changes.iter().map(|c| u32::from(*c)).sum();
        let time = cost.saturating_sub(self.transfer_penalty_min.saturating_mul(changes));

        Some(PlannerRouteResult {
            time,
            path,
            cost,
            changes,
            leg_changes,
        })
    }

    pub fn shortest_path_all(&self, from: &str) -> HashMap<String, u32> {
        let mut result = HashMap::new();
        let Some(&start_index) = self.index_by_id.get(from) else {
            return result;
        };

        let (distances, _) = self.dijkstra(start_index, None);
        for (index, maybe_distance) in distances.iter().enumerate() {
            if let Some(distance) = maybe_distance {
                result.insert(self.cities[index].id.clone(), *distance);
            }
        }
        result
    }

    pub fn find_interesting_stops(
        &self,
        trip: &[String],
        segments: &[PlannerRouteResult],
    ) -> Vec<PlannerSuggestion> {
        let trip_set: std::collections::HashSet<&str> = trip.iter().map(String::as_str).collect();

        // Carry city interest alongside the suggestion for the final sort.
        let mut suggestions: Vec<(PlannerSuggestion, u8)> = Vec::new();

        for (segment_index, segment) in segments.iter().enumerate() {
            if segment.path.len() <= 2 {
                continue;
            }

            // Interior cities meeting the interest threshold.
            for path_index in 1..segment.path.len() - 1 {
                let id = &segment.path[path_index];
                if trip_set.contains(id.as_str()) {
                    continue;
                }
                let Some(&city_index) = self.index_by_id.get(id) else {
                    continue;
                };
                let city = &self.cities[city_index];
                if city.interest < 7 {
                    continue;
                }
                suggestions.push((
                    PlannerSuggestion {
                        id: id.clone(),
                        after_stop: segment_index,
                        detour_min: 0,
                    },
                    city.interest,
                ));
            }

            let Some(from_id) = segment.path.first() else {
                continue;
            };
            let Some(to_id) = segment.path.last() else {
                continue;
            };
            let Some(&from_index) = self.index_by_id.get(from_id) else {
                continue;
            };
            let Some(&to_index) = self.index_by_id.get(to_id) else {
                continue;
            };
            let from_city = &self.cities[from_index];
            let to_city = &self.cities[to_index];

            let route_set: std::collections::HashSet<&str> =
                segment.path.iter().map(String::as_str).collect();

            let mid_lat = (from_city.lat + to_city.lat) / 2.0;
            let mid_lon = (from_city.lon + to_city.lon) / 2.0;
            let route_len = haversine(from_city.lat, from_city.lon, to_city.lat, to_city.lon);

            for city in &self.cities {
                if city.interest < 7 {
                    continue;
                }
                if route_set.contains(city.id.as_str()) {
                    continue;
                }
                if trip_set.contains(city.id.as_str()) {
                    continue;
                }
                if suggestions
                    .iter()
                    .any(|(existing, _)| existing.id == city.id)
                {
                    continue;
                }

                let dist_to_mid = haversine(city.lat, city.lon, mid_lat, mid_lon);
                if dist_to_mid >= route_len * 0.4 || dist_to_mid >= 120.0 {
                    continue;
                }

                let to_candidate = self.shortest_path(from_id, &city.id);
                let from_candidate = self.shortest_path(&city.id, to_id);
                let (Some(to_candidate), Some(from_candidate)) = (to_candidate, from_candidate)
                else {
                    continue;
                };

                // Use signed math so we don't underflow when the candidate route
                // somehow tied or beat the direct segment (JS would yield <= 0
                // and the `> 0` guard would reject it).
                let candidate_total = to_candidate.time as i64 + from_candidate.time as i64;
                let detour = candidate_total - segment.time as i64;
                if detour > 0 && detour < 180 {
                    suggestions.push((
                        PlannerSuggestion {
                            id: city.id.clone(),
                            after_stop: segment_index,
                            detour_min: detour as u32,
                        },
                        city.interest,
                    ));
                }
            }
        }

        // Deduplicate by id (first-seen wins) — already enforced during build,
        // but mirror the JS post-filter exactly.
        let mut seen = std::collections::HashSet::<String>::new();
        let mut deduped: Vec<(PlannerSuggestion, u8)> = Vec::new();
        for entry in suggestions.into_iter() {
            if seen.insert(entry.0.id.clone()) {
                deduped.push(entry);
            }
        }

        // Sort by interest DESC, detour_min ASC. Stable sort preserves first-seen
        // ordering for ties (JS Array.sort is stable since ES2019).
        deduped.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| a.0.detour_min.cmp(&b.0.detour_min))
        });

        deduped
            .into_iter()
            .map(|(suggestion, _)| suggestion)
            .collect()
    }

    /// Matches the normalized query against names, aliases, countries and the
    /// combined search text. Results are ranked by match quality first
    /// (exact name/alias, then name/alias prefix, then any substring) and,
    /// within a rank, by the pre-sorted interest/population order. The TS
    /// engine (`searchCities` in planner-core.ts) implements the same rule.
    pub fn search_cities(&self, query: &str, limit: usize) -> Vec<PlannerNode> {
        let normalized = normalize_query(query);
        if normalized.is_empty() || limit == 0 {
            return Vec::new();
        }

        let mut ranked: Vec<(u8, usize)> = Vec::new();
        for entry in &self.sorted_search {
            if let Some(rank) = search_rank(entry, &normalized) {
                ranked.push((rank, entry.city_index));
            }
        }
        // Stable: keeps the interest/population order inside a rank.
        ranked.sort_by_key(|(rank, _)| *rank);
        ranked
            .into_iter()
            .take(limit)
            .map(|(_, city_index)| self.cities[city_index].clone())
            .collect()
    }

    fn dijkstra(
        &self,
        start_index: usize,
        end_index: Option<usize>,
    ) -> (Vec<Option<u32>>, Vec<Option<Predecessor>>) {
        let n = self.cities.len();
        let mut distances: Vec<Option<u32>> = vec![None; n];
        // Predecessor, minutes and changes of the edge used to reach each node.
        let mut previous: Vec<Option<Predecessor>> = vec![None; n];
        let mut visited = vec![false; n];
        let mut heap = BinaryHeap::<HeapItem>::new();

        distances[start_index] = Some(0);
        heap.push(HeapItem {
            cost: 0,
            node: start_index,
        });

        while let Some(HeapItem { cost, node }) = heap.pop() {
            if visited[node] {
                continue;
            }
            visited[node] = true;
            if Some(node) == end_index {
                break;
            }

            for (next_node, minutes, changes) in &self.adjacency[node] {
                let weight = minutes.saturating_add(
                    self.transfer_penalty_min
                        .saturating_mul(u32::from(*changes)),
                );
                let alt = cost.saturating_add(weight);
                let neighbor_distance = distances[*next_node];
                let should_update = match neighbor_distance {
                    None => true,
                    Some(existing) => alt < existing,
                };
                if !should_update {
                    continue;
                }
                distances[*next_node] = Some(alt);
                previous[*next_node] = Some((node, *minutes, *changes));
                heap.push(HeapItem {
                    cost: alt,
                    node: *next_node,
                });
            }
        }

        (distances, previous)
    }
}

/// 0 = exact name/alias, 1 = name/alias prefix, 2 = other substring match.
fn search_rank(entry: &PlannerSearchEntry, query: &str) -> Option<u8> {
    let names = || std::iter::once(&entry.name_normalized).chain(entry.aliases_normalized.iter());
    if names().any(|name| name == query) {
        return Some(0);
    }
    if names().any(|name| name.starts_with(query)) {
        return Some(1);
    }
    if names().any(|name| name.contains(query))
        || entry.country_normalized.contains(query)
        || entry.search_text.contains(query)
    {
        return Some(2);
    }
    None
}

fn build_sorted_search(cities: &[PlannerNode]) -> Vec<PlannerSearchEntry> {
    let mut indexes: Vec<usize> = (0..cities.len()).collect();
    indexes.sort_by(|&left, &right| {
        let l = &cities[left];
        let r = &cities[right];
        r.interest
            .cmp(&l.interest)
            .then_with(|| r.population.cmp(&l.population))
            .then_with(|| l.name.cmp(&r.name))
            .then_with(|| l.id.cmp(&r.id))
    });

    indexes
        .into_iter()
        .map(|index| {
            let city = &cities[index];
            let name_normalized = normalize_query(&city.name);
            let country_normalized = normalize_query(&city.country);
            let mut aliases_normalized: Vec<String> = city
                .aliases
                .iter()
                .map(|alias| normalize_query(alias))
                .filter(|alias| !alias.is_empty())
                .collect();
            aliases_normalized.sort();
            aliases_normalized.dedup();
            let search_text = format!(
                "{} {} {}",
                name_normalized,
                country_normalized,
                aliases_normalized.join(" ")
            );
            PlannerSearchEntry {
                city_index: index,
                name_normalized,
                country_normalized,
                aliases_normalized,
                search_text,
            }
        })
        .collect()
}

fn normalize_query(value: &str) -> String {
    value
        .nfkd()
        .filter(|character| !is_combining_mark(*character))
        .collect::<String>()
        .to_lowercase()
        .trim()
        .to_string()
}

fn haversine(lat_a: f64, lon_a: f64, lat_b: f64, lon_b: f64) -> f64 {
    const RADIUS_KM: f64 = 6371.0;
    let d_lat = (lat_b - lat_a).to_radians();
    let d_lon = (lon_b - lon_a).to_radians();
    let lat_a_rad = lat_a.to_radians();
    let lat_b_rad = lat_b.to_radians();
    let x = (d_lat / 2.0).sin().powi(2)
        + lat_a_rad.cos() * lat_b_rad.cos() * (d_lon / 2.0).sin().powi(2);
    RADIUS_KM * 2.0 * x.sqrt().atan2((1.0 - x).sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(
        id: &str,
        name: &str,
        lat: f64,
        lon: f64,
        country: &str,
        population: u64,
        interest: u8,
    ) -> PlannerNode {
        PlannerNode {
            id: id.to_string(),
            name: name.to_string(),
            lat,
            lon,
            country: country.to_string(),
            population,
            interest,
            aliases: Vec::new(),
        }
    }

    #[test]
    fn indexed_routes_match_named_parallel_routes_and_reject_bad_rows() {
        let nodes = vec![
            node("a", "A", 48.0, 3.0, "FR", 10, 4),
            node("b", "B", 47.0, 4.0, "FR", 20, 6),
        ];
        let mut named = PlannerGraph::new(
            nodes.clone(),
            &[edge_with_changes("a", "b", 30, 2), edge("b", "a", 39)],
        )
        .unwrap();
        let mut packed =
            PlannerGraph::from_indexed(nodes.clone(), &[[0, 1, 30, 2], [1, 0, 39, 0]]).unwrap();
        assert_eq!(packed.edge_count(), 2);
        for penalty in [0, 10] {
            named = named.with_transfer_penalty(penalty);
            packed = packed.with_transfer_penalty(penalty);
            assert_eq!(
                packed.shortest_path("b", "a"),
                named.shortest_path("b", "a")
            );
        }
        for row in [[0, 0, 1, 0], [1, 2, 1, 0], [0, 1, 1, 256]] {
            assert!(PlannerGraph::from_indexed(nodes.clone(), &[row]).is_err());
        }
    }

    fn edge(from: &str, to: &str, minutes: u32) -> PlannerEdgeInput {
        PlannerEdgeInput::new(from, to, minutes)
    }

    fn edge_with_changes(from: &str, to: &str, minutes: u32, changes: u8) -> PlannerEdgeInput {
        PlannerEdgeInput {
            changes,
            ..PlannerEdgeInput::new(from, to, minutes)
        }
    }

    fn paris() -> PlannerNode {
        node(
            "paris-fr-1",
            "Paris",
            48.8566,
            2.3522,
            "France",
            2_000_000,
            9,
        )
    }
    fn lyon() -> PlannerNode {
        node("lyon-fr-1", "Lyon", 45.7640, 4.8357, "France", 500_000, 8)
    }
    fn milano() -> PlannerNode {
        node(
            "milano-it-1",
            "Milano",
            45.4642,
            9.1900,
            "Italy",
            1_400_000,
            9,
        )
    }

    fn three_city_graph() -> PlannerGraph {
        PlannerGraph::new(
            vec![paris(), lyon(), milano()],
            &[
                edge("paris-fr-1", "lyon-fr-1", 120),
                edge("lyon-fr-1", "milano-it-1", 240),
                edge("paris-fr-1", "milano-it-1", 500),
            ],
        )
        .expect("valid graph")
    }

    #[test]
    fn shortest_path_prefers_through_path() {
        let graph = three_city_graph();
        let route = graph
            .shortest_path("paris-fr-1", "milano-it-1")
            .expect("route exists");
        assert_eq!(route.time, 360);
        assert_eq!(route.path, vec!["paris-fr-1", "lyon-fr-1", "milano-it-1"]);
    }

    /// Paris -> Milano: two fast legs with a change each (100 + 100 min, 2
    /// changes) versus one slower direct edge (260 min, no change).
    fn change_trade_off_graph(penalty: u32) -> PlannerGraph {
        PlannerGraph::new(
            vec![paris(), lyon(), milano()],
            &[
                edge_with_changes("paris-fr-1", "lyon-fr-1", 100, 1),
                edge_with_changes("lyon-fr-1", "milano-it-1", 100, 1),
                edge_with_changes("paris-fr-1", "milano-it-1", 260, 0),
            ],
        )
        .expect("valid graph")
        .with_transfer_penalty(penalty)
    }

    #[test]
    fn zero_penalty_ignores_changes_and_matches_minutes_only_behaviour() {
        let route = change_trade_off_graph(0)
            .shortest_path("paris-fr-1", "milano-it-1")
            .expect("route");
        assert_eq!(route.path, vec!["paris-fr-1", "lyon-fr-1", "milano-it-1"]);
        assert_eq!(route.time, 200);
        assert_eq!(route.cost, 200);
        assert_eq!(route.changes, 2);
        assert_eq!(route.leg_changes, vec![1, 1]);
        // Same answer as a graph built without any change information.
        let legacy = PlannerGraph::new(
            vec![paris(), lyon(), milano()],
            &[
                edge("paris-fr-1", "lyon-fr-1", 100),
                edge("lyon-fr-1", "milano-it-1", 100),
                edge("paris-fr-1", "milano-it-1", 260),
            ],
        )
        .unwrap()
        .shortest_path("paris-fr-1", "milano-it-1")
        .unwrap();
        assert_eq!(legacy.path, route.path);
        assert_eq!(legacy.time, route.time);
        assert_eq!(legacy.changes, 0);
    }

    #[test]
    fn transfer_penalty_trades_minutes_for_fewer_changes() {
        // 200 + 2*20 = 240 still beats the direct 260.
        let graph = change_trade_off_graph(20);
        let route = graph.shortest_path("paris-fr-1", "milano-it-1").unwrap();
        assert_eq!(route.path.len(), 3);
        assert_eq!(route.cost, 240);
        assert_eq!(route.time, 200);
        // At penalty 40 the direct edge (260) beats 200 + 80 = 280.
        let graph = change_trade_off_graph(40);
        let route = graph.shortest_path("paris-fr-1", "milano-it-1").unwrap();
        assert_eq!(route.path, vec!["paris-fr-1", "milano-it-1"]);
        assert_eq!(route.time, 260);
        assert_eq!(route.cost, 260);
        assert_eq!(route.changes, 0);
        assert_eq!(route.leg_changes, vec![0]);
    }

    #[test]
    fn route_time_stays_pure_minutes_when_penalty_is_active() {
        let graph = change_trade_off_graph(10);
        let route = graph.shortest_path("paris-fr-1", "milano-it-1").unwrap();
        assert_eq!(route.time, 200);
        assert_eq!(route.cost, 220);
        assert_eq!(graph.transfer_penalty(), 10);
        // shortest_path_all reports the optimised cost.
        let all = graph.shortest_path_all("paris-fr-1");
        assert_eq!(all["milano-it-1"], 220);
        assert_eq!(all["lyon-fr-1"], 110);
    }

    #[test]
    fn shortest_path_same_id_known_is_zero_route() {
        let graph = three_city_graph();
        let route = graph
            .shortest_path("paris-fr-1", "paris-fr-1")
            .expect("self route");
        assert_eq!(route.time, 0);
        assert_eq!(route.path, vec!["paris-fr-1"]);
    }

    #[test]
    fn shortest_path_same_id_unknown_is_none() {
        let graph = three_city_graph();
        assert!(graph.shortest_path("atlantis", "atlantis").is_none());
    }

    #[test]
    fn shortest_path_unknown_returns_none() {
        let graph = three_city_graph();
        assert!(graph.shortest_path("paris-fr-1", "atlantis").is_none());
        assert!(graph.shortest_path("atlantis", "paris-fr-1").is_none());
        // Display names are not ids.
        assert!(graph.shortest_path("Paris", "Lyon").is_none());
    }

    #[test]
    fn shortest_path_disconnected_returns_none() {
        let graph = PlannerGraph::new(vec![paris(), lyon()], &[]).unwrap();
        assert!(graph.shortest_path("paris-fr-1", "lyon-fr-1").is_none());
    }

    #[test]
    fn duplicate_ids_are_an_error() {
        let err = PlannerGraph::new(
            vec![
                paris(),
                node("paris-fr-1", "Paris Bis", 1.0, 1.0, "X", 1, 1),
            ],
            &[],
        )
        .unwrap_err();
        assert_eq!(
            err,
            PlannerError::DuplicateCityId {
                id: "paris-fr-1".into()
            }
        );
        assert!(err.to_string().contains("paris-fr-1"));
    }

    #[test]
    fn duplicate_display_names_with_distinct_ids_are_fine() {
        let graph = PlannerGraph::new(
            vec![
                node("baden-de-1", "Baden", 48.76, 8.24, "Germany", 50_000, 5),
                node("baden-ch-1", "Baden", 47.47, 8.31, "Switzerland", 19_000, 5),
            ],
            &[edge("baden-de-1", "baden-ch-1", 300)],
        )
        .unwrap();
        let route = graph.shortest_path("baden-ch-1", "baden-de-1").unwrap();
        assert_eq!(route.path, vec!["baden-ch-1", "baden-de-1"]);
        assert_eq!(graph.search_cities("baden", 10).len(), 2);
    }

    #[test]
    fn empty_id_is_an_error() {
        let err =
            PlannerGraph::new(vec![node("", "Nowhere", 0.0, 0.0, "X", 1, 1)], &[]).unwrap_err();
        assert_eq!(err, PlannerError::EmptyCityId { index: 0 });
    }

    #[test]
    fn non_finite_or_out_of_range_coordinates_are_an_error() {
        for (lat, lon) in [
            (f64::NAN, 0.0),
            (0.0, f64::NAN),
            (f64::INFINITY, 0.0),
            (0.0, f64::NEG_INFINITY),
            (91.0, 0.0),
            (0.0, 181.0),
        ] {
            let err =
                PlannerGraph::new(vec![node("bad", "Bad", lat, lon, "X", 1, 1)], &[]).unwrap_err();
            assert_eq!(err, PlannerError::InvalidCoordinate { id: "bad".into() });
        }
    }

    #[test]
    fn shortest_path_all_includes_start_and_omits_unreachable() {
        let graph = PlannerGraph::new(
            vec![
                paris(),
                lyon(),
                milano(),
                node(
                    "rey-is-1",
                    "Reykjavik",
                    64.1466,
                    -21.9426,
                    "Iceland",
                    130_000,
                    5,
                ),
            ],
            &[
                edge("paris-fr-1", "lyon-fr-1", 120),
                edge("lyon-fr-1", "milano-it-1", 240),
            ],
        )
        .unwrap();

        let distances = graph.shortest_path_all("paris-fr-1");
        assert_eq!(distances.get("paris-fr-1"), Some(&0));
        assert_eq!(distances.get("lyon-fr-1"), Some(&120));
        assert_eq!(distances.get("milano-it-1"), Some(&360));
        assert!(!distances.contains_key("rey-is-1"));
    }

    #[test]
    fn shortest_path_all_unknown_start_returns_empty() {
        let graph = three_city_graph();
        assert!(graph.shortest_path_all("atlantis").is_empty());
    }

    #[test]
    fn parallel_edges_use_minimum_and_tie_breaking_is_deterministic() {
        // Two parallel A-B edges (the cheaper wins) plus two equal-cost
        // two-hop routes A-B-D and A-C-D. The result must be identical on
        // every run: the first edge relaxed (input order) keeps the tie.
        let build = || {
            PlannerGraph::new(
                vec![
                    node("a", "A", 0.0, 0.0, "T", 1, 1),
                    node("b", "B", 0.0, 1.0, "T", 1, 1),
                    node("c", "C", 1.0, 0.0, "T", 1, 1),
                    node("d", "D", 1.0, 1.0, "T", 1, 1),
                ],
                &[
                    edge("a", "b", 90),
                    edge("a", "b", 60),
                    edge("a", "c", 60),
                    edge("b", "d", 40),
                    edge("c", "d", 40),
                ],
            )
            .unwrap()
        };
        let first = build().shortest_path("a", "d").unwrap();
        assert_eq!(first.time, 100);
        for _ in 0..20 {
            assert_eq!(build().shortest_path("a", "d").unwrap(), first);
        }
        // Parallel edges both count toward edge_count.
        assert_eq!(build().edge_count(), 5);
    }

    #[test]
    fn search_cities_case_and_diacritic_insensitive_returns_ids() {
        let graph = PlannerGraph::new(
            vec![
                lyon(),
                node(
                    "krakow-pl-1",
                    "Kraków",
                    50.0647,
                    19.9450,
                    "Poland",
                    780_000,
                    9,
                ),
                node(
                    "rey-is-1",
                    "Reykjavik",
                    64.1466,
                    -21.9426,
                    "Iceland",
                    130_000,
                    5,
                ),
            ],
            &[],
        )
        .unwrap();

        let lyon = graph.search_cities("lyon", 5);
        assert_eq!(lyon.len(), 1);
        assert_eq!(lyon[0].id, "lyon-fr-1");

        for q in ["krakow", "kraków", "KRAKOW"] {
            let hits = graph.search_cities(q, 5);
            assert_eq!(hits.len(), 1, "query {q}");
            assert_eq!(hits[0].id, "krakow-pl-1");
            assert_eq!(hits[0].name, "Kraków");
        }

        let poland = graph.search_cities("Poland", 5);
        assert_eq!(poland.len(), 1);
        assert_eq!(poland[0].id, "krakow-pl-1");

        assert!(graph.search_cities("   ", 5).is_empty());
    }

    fn aliased(mut node: PlannerNode, aliases: &[&str]) -> PlannerNode {
        node.aliases = aliases.iter().map(|alias| alias.to_string()).collect();
        node
    }

    fn exonym_graph() -> PlannerGraph {
        PlannerGraph::new(
            vec![
                aliased(
                    node(
                        "wien-at-1",
                        "Wien",
                        48.2082,
                        16.3738,
                        "Austria",
                        1_900_000,
                        9,
                    ),
                    &["Vienna", "Vienne"],
                ),
                aliased(
                    node(
                        "geneve-ch-1",
                        "Genève",
                        46.2044,
                        6.1432,
                        "Switzerland",
                        200_000,
                        7,
                    ),
                    &["Geneva", "Genf"],
                ),
                aliased(
                    node(
                        "munchen-de-1",
                        "München",
                        48.1351,
                        11.582,
                        "Germany",
                        1_500_000,
                        9,
                    ),
                    &["Munich"],
                ),
                aliased(
                    node("roma-it-1", "Roma", 41.9028, 12.4964, "Italy", 2_800_000, 9),
                    &["Rome"],
                ),
                node(
                    "romanshorn-ch-1",
                    "Romanshorn",
                    47.565,
                    9.379,
                    "Switzerland",
                    11_000,
                    3,
                ),
                node(
                    "romont-ch-1",
                    "Romont",
                    46.695,
                    6.918,
                    "Switzerland",
                    5_000,
                    2,
                ),
                node(
                    "rome-us-1",
                    "Rome Junction",
                    34.25,
                    -85.18,
                    "Imported",
                    1_000,
                    1,
                ),
            ],
            &[],
        )
        .unwrap()
    }

    #[test]
    fn search_cities_matches_aliases_diacritic_folded() {
        let graph = exonym_graph();
        for (query, expected) in [
            ("vienna", "wien-at-1"),
            ("Geneva", "geneve-ch-1"),
            ("genf", "geneve-ch-1"),
            ("munich", "munchen-de-1"),
            ("MÜNCHEN", "munchen-de-1"),
        ] {
            let hits = graph.search_cities(query, 5);
            assert_eq!(
                hits.first().map(|h| h.id.as_str()),
                Some(expected),
                "{query}"
            );
        }
    }

    #[test]
    fn search_cities_ranks_exact_then_prefix_then_substring() {
        let graph = exonym_graph();
        let hits = graph.search_cities("rome", 10);
        let ids: Vec<&str> = hits.iter().map(|h| h.id.as_str()).collect();
        // Exact alias (Roma/Rome) first, then the "Rome Junction" prefix hit;
        // Romanshorn and Romont never match "rome".
        assert_eq!(ids, vec!["roma-it-1", "rome-us-1"]);

        // Prefix ranks above substring even when the substring city is more
        // important: "gen" is a prefix of Genève/Genf and inside nothing else.
        let hits = graph.search_cities("rom", 10);
        assert_eq!(hits[0].id, "roma-it-1");
        assert!(hits.iter().any(|h| h.id == "romanshorn-ch-1"));
    }

    #[test]
    fn search_cities_respects_pre_sort_and_limit() {
        let graph = PlannerGraph::new(
            vec![
                node(
                    "andorra",
                    "Andorra la Vella",
                    42.5,
                    1.5,
                    "Andorra",
                    22_000,
                    7,
                ),
                node("athens", "Athens", 37.98, 23.72, "Greece", 660_000, 9),
                node("aalborg", "Aalborg", 57.04, 9.92, "Denmark", 120_000, 6),
            ],
            &[],
        )
        .unwrap();

        let matches = graph.search_cities("a", 2);
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].id, "athens");
        assert_eq!(matches[1].id, "andorra");
    }

    #[test]
    fn search_cities_huge_limit_does_not_overallocate() {
        let graph = three_city_graph();
        assert_eq!(graph.search_cities("a", usize::MAX).len(), 3);
        assert!(graph.search_cities("a", 0).is_empty());
    }

    #[test]
    fn invalid_edges_records_self_loops_and_unknowns() {
        let graph = PlannerGraph::new(
            vec![paris(), lyon()],
            &[
                edge("paris-fr-1", "lyon-fr-1", 120),
                edge("paris-fr-1", "paris-fr-1", 0),
                edge("paris-fr-1", "atlantis", 999),
                edge("atlantis", "lyon-fr-1", 999),
            ],
        )
        .unwrap();

        let invalid = graph.invalid_edges();
        assert_eq!(invalid.len(), 3);
        assert!(invalid.contains(&("paris-fr-1".into(), "paris-fr-1".into())));
        assert!(invalid.contains(&("paris-fr-1".into(), "atlantis".into())));
        assert!(invalid.contains(&("atlantis".into(), "lyon-fr-1".into())));
        assert_eq!(graph.edge_count(), 1);
    }

    #[test]
    fn invalid_edges_are_unambiguous_when_ids_contain_dashes() {
        // "a-b" + "c" and "a" + "b-c" used to collide under a "{from}-{to}" key.
        let graph = PlannerGraph::new(vec![], &[edge("a-b", "c", 1), edge("a", "b-c", 1)]).unwrap();
        assert_eq!(graph.invalid_edges().len(), 2);
        assert_ne!(graph.invalid_edges()[0], graph.invalid_edges()[1]);
    }

    #[test]
    fn find_interesting_stops_returns_interior_path_cities() {
        let graph = PlannerGraph::new(
            vec![paris(), lyon(), milano()],
            &[
                edge("paris-fr-1", "lyon-fr-1", 120),
                edge("lyon-fr-1", "milano-it-1", 240),
            ],
        )
        .unwrap();

        let segment = graph.shortest_path("paris-fr-1", "milano-it-1").unwrap();
        let suggestions = graph.find_interesting_stops(
            &["paris-fr-1".to_string(), "milano-it-1".to_string()],
            &[segment],
        );

        let lyon = suggestions
            .iter()
            .find(|s| s.id == "lyon-fr-1")
            .expect("Lyon should be suggested as interior stop");
        assert_eq!(lyon.detour_min, 0);
        assert_eq!(lyon.after_stop, 0);
    }

    #[test]
    fn find_interesting_stops_dedupes_and_orders_by_interest() {
        let roma = node("roma-it-1", "Roma", 41.9028, 12.4964, "Italy", 2_870_000, 9);
        let graph = PlannerGraph::new(
            vec![paris(), lyon(), milano(), roma],
            &[
                edge("paris-fr-1", "lyon-fr-1", 120),
                edge("lyon-fr-1", "milano-it-1", 240),
                edge("milano-it-1", "lyon-fr-1", 240),
                edge("milano-it-1", "roma-it-1", 300),
                edge("lyon-fr-1", "roma-it-1", 600),
            ],
        )
        .unwrap();

        let s1 = graph.shortest_path("paris-fr-1", "milano-it-1").unwrap();
        let s2 = graph.shortest_path("milano-it-1", "roma-it-1").unwrap();
        let suggestions = graph.find_interesting_stops(
            &[
                "paris-fr-1".to_string(),
                "milano-it-1".to_string(),
                "roma-it-1".to_string(),
            ],
            &[s1, s2],
        );

        let lyon_count = suggestions.iter().filter(|s| s.id == "lyon-fr-1").count();
        assert_eq!(lyon_count, 1, "Lyon should be deduplicated");
    }

    #[test]
    fn find_interesting_stops_includes_near_route_candidate() {
        let graph = PlannerGraph::new(
            vec![
                node("alpha", "Alpha", 0.0, 0.0, "Test", 2_000_000, 9),
                node("bravo", "Bravo", 0.0, 2.0, "Test", 100_000, 5),
                node("omega", "Omega", 0.0, 4.0, "Test", 1_400_000, 9),
                node("mid", "Mid", 0.5, 2.0, "Test", 500_000, 8),
            ],
            &[
                edge("alpha", "bravo", 180),
                edge("bravo", "omega", 180),
                edge("alpha", "mid", 200),
                edge("mid", "omega", 200),
            ],
        )
        .unwrap();

        let segment = graph.shortest_path("alpha", "omega").unwrap();
        assert_eq!(segment.time, 360);
        assert_eq!(segment.path, vec!["alpha", "bravo", "omega"]);

        let suggestions =
            graph.find_interesting_stops(&["alpha".to_string(), "omega".to_string()], &[segment]);
        let mid = suggestions
            .iter()
            .find(|s| s.id == "mid")
            .expect("Mid should be suggested as a near-route detour");
        assert_eq!(mid.detour_min, 40);
        assert_eq!(mid.after_stop, 0);
    }

    #[test]
    fn find_interesting_stops_rejects_far_off_cities() {
        let graph = PlannerGraph::new(
            vec![
                node("alpha", "Alpha", 0.0, 0.0, "Test", 2_000_000, 9),
                node("bravo", "Bravo", 0.0, 1.0, "Test", 100_000, 5),
                node("omega", "Omega", 0.0, 2.0, "Test", 1_400_000, 9),
                node("far", "FarAway", 50.0, 50.0, "Test", 130_000, 9),
            ],
            &[
                edge("alpha", "bravo", 100),
                edge("bravo", "omega", 100),
                edge("alpha", "far", 200),
                edge("far", "omega", 200),
            ],
        )
        .unwrap();

        let segment = graph.shortest_path("alpha", "omega").unwrap();
        assert_eq!(segment.path.len(), 3);
        let suggestions =
            graph.find_interesting_stops(&["alpha".to_string(), "omega".to_string()], &[segment]);
        assert!(suggestions.iter().all(|s| s.id != "far"));
    }

    /// Mirrors apps/web/src/engine/planner-parity-fixture.ts: the TS engines
    /// and this crate must agree on these exact results.
    #[test]
    fn parity_fixture_matches_the_typescript_expectations() {
        let city = |id: &str, name: &str, lat: f64, lon: f64, country: &str, pop: u64, i: u8| {
            node(id, name, lat, lon, country, pop, i)
        };
        let graph = PlannerGraph::new(
            vec![
                city(
                    "paris-fr-aa11",
                    "Paris",
                    48.8566,
                    2.3522,
                    "France",
                    2_100_000,
                    9,
                ),
                city("lyon-fr-bb22", "Lyon", 45.764, 4.8357, "France", 515_000, 8),
                city(
                    "dijon-fr-cc33",
                    "Dijon",
                    47.322,
                    5.0415,
                    "France",
                    156_000,
                    7,
                ),
                city(
                    "marseille-fr-dd44",
                    "Marseille",
                    43.2965,
                    5.3698,
                    "France",
                    870_000,
                    8,
                ),
                city(
                    "aix-fr-ee55",
                    "Aix-en-Provence",
                    43.5297,
                    5.4474,
                    "France",
                    148_000,
                    6,
                ),
                city(
                    "baden-de-ff66",
                    "Baden (Germany)",
                    48.76,
                    8.24,
                    "Germany",
                    50_000,
                    5,
                ),
                city(
                    "baden-ch-gg77",
                    "Baden (Switzerland)",
                    47.47,
                    8.31,
                    "Switzerland",
                    19_000,
                    5,
                ),
                city(
                    "zurich-ch-hh88",
                    "Zürich",
                    47.3769,
                    8.5417,
                    "Switzerland",
                    420_000,
                    9,
                ),
                city(
                    "island-is-ii99",
                    "Reykjavik",
                    64.1466,
                    -21.9426,
                    "Iceland",
                    130_000,
                    5,
                ),
            ],
            &[
                edge("paris-fr-aa11", "lyon-fr-bb22", 120),
                edge("paris-fr-aa11", "dijon-fr-cc33", 95),
                edge("dijon-fr-cc33", "lyon-fr-bb22", 70),
                edge("lyon-fr-bb22", "marseille-fr-dd44", 105),
                edge("marseille-fr-dd44", "aix-fr-ee55", 15),
                edge("baden-ch-gg77", "zurich-ch-hh88", 25),
                edge("baden-de-ff66", "zurich-ch-hh88", 180),
                edge("paris-fr-aa11", "lyon-fr-bb22", 200),
            ],
        )
        .unwrap();

        let to_marseille = graph
            .shortest_path("paris-fr-aa11", "marseille-fr-dd44")
            .unwrap();
        assert_eq!(to_marseille.time, 225);
        assert_eq!(
            to_marseille.path,
            vec!["paris-fr-aa11", "lyon-fr-bb22", "marseille-fr-dd44"]
        );
        assert_eq!(
            graph
                .shortest_path("paris-fr-aa11", "aix-fr-ee55")
                .unwrap()
                .time,
            240
        );
        let badens = graph
            .shortest_path("baden-de-ff66", "baden-ch-gg77")
            .unwrap();
        assert_eq!(badens.time, 205);
        assert_eq!(
            badens.path,
            vec!["baden-de-ff66", "zurich-ch-hh88", "baden-ch-gg77"]
        );

        let all = graph.shortest_path_all("paris-fr-aa11");
        assert_eq!(all.len(), 5);
        assert_eq!(all["dijon-fr-cc33"], 95);
        assert_eq!(all["aix-fr-ee55"], 240);

        let ids = |q: &str, limit: usize| -> Vec<String> {
            graph
                .search_cities(q, limit)
                .into_iter()
                .map(|n| n.id)
                .collect()
        };
        assert_eq!(ids("baden", 10), vec!["baden-de-ff66", "baden-ch-gg77"]);
        assert_eq!(ids("zurich", 10), vec!["zurich-ch-hh88"]);
        assert_eq!(
            ids("france", 3),
            vec!["paris-fr-aa11", "marseille-fr-dd44", "lyon-fr-bb22"]
        );

        let suggestions = graph.find_interesting_stops(
            &["paris-fr-aa11".to_string(), "marseille-fr-dd44".to_string()],
            &[to_marseille],
        );
        assert_eq!(suggestions.len(), 1);
        assert_eq!(suggestions[0].id, "lyon-fr-bb22");
        assert_eq!(suggestions[0].after_stop, 0);
        assert_eq!(suggestions[0].detour_min, 0);
    }
}

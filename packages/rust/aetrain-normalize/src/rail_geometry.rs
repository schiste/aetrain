use std::{
    cmp::Ordering,
    collections::{BinaryHeap, HashMap, HashSet},
    fs::{self, File},
    io::Write,
    path::Path,
};

use aetrain_domain::GeoPoint;
use anyhow::{Context, Result, bail};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zip::ZipArchive;

use crate::GeometryAuthorityLoader;
use crate::geo::{derived_point, haversine_meters, try_round_i32, try_round_u32, validate_lat_lon};

const ROUTE_SNAP_DISTANCE_METERS: f64 = 5_000.0;
const ENDPOINT_SNAP_DISTANCE_METERS: f64 = 350.0;
const NODE_MERGE_TOLERANCE_METERS: f64 = 120.0;
const NODE_BUCKET_SCALE: f64 = 1_000.0;
const SNAP_CANDIDATE_LIMIT: usize = 8;
const SNAP_LOCALITY_SLACK_METERS: u32 = 300;
const EXPANDED_SNAP_CANDIDATE_LIMIT: usize = 24;
const EXPANDED_SNAP_LOCALITY_SLACK_METERS: u32 = 1_500;
const MAX_SEGMENT_LENGTH_WITHOUT_VERTEX_METERS: u32 = 500;
const COMPONENT_MICRO_STITCH_TOLERANCE_METERS: f64 = 60.0;
const COMPONENT_ENDPOINT_STITCH_TOLERANCE_METERS: f64 = 150.0;
const ENDPOINT_TO_SEGMENT_STITCH_TOLERANCE_METERS: f64 = 25.0;

/// The layers of one Geofabrik railways GeoPackage.
#[derive(Debug)]
pub struct GeofabrikRailwayLayers {
    /// `rail`, `narrow_gauge` and `rack` track: the source's network.
    pub railways: RailGeometryNetwork,
    /// `light_rail` track, kept apart for the light-rail-tagged track tier.
    pub light_rail: Option<RailGeometryNetwork>,
}

/// A finished track graph. A country build holds several with millions of nodes
/// each, so they are stored in flat arrays with 32-bit indexes.
#[derive(Clone, Debug)]
pub struct RailGeometryNetwork {
    nodes: Vec<GeoPoint>,
    adjacency: Adjacency,
    endpoint_node_indexes: Vec<u32>,
    node_buckets: NodeBuckets,
    component_by_node: Vec<u32>,
}

/// The edges of every node in one array: node `n` owns
/// `edges[offsets[n]..offsets[n + 1]]`, in insertion order.
#[derive(Clone, Debug)]
struct Adjacency {
    offsets: Vec<u32>,
    edges: Vec<GraphEdge>,
}

impl Adjacency {
    fn from_lists(lists: Vec<Vec<GraphEdge>>) -> Self {
        let mut offsets = Vec::with_capacity(lists.len() + 1);
        let mut edges = Vec::with_capacity(lists.iter().map(Vec::len).sum());
        offsets.push(0);
        for list in lists {
            edges.extend(list);
            offsets.push(graph_index(edges.len()));
        }
        Self { offsets, edges }
    }

    fn of(&self, node: usize) -> &[GraphEdge] {
        &self.edges[self.offsets[node] as usize..self.offsets[node + 1] as usize]
    }

    fn iter(&self) -> impl Iterator<Item = &[GraphEdge]> {
        (0..self.offsets.len() - 1).map(|node| self.of(node))
    }
}

/// Node indexes grouped by location bucket, ascending within a bucket.
#[derive(Clone, Debug)]
struct NodeBuckets {
    node_indexes: Vec<u32>,
    ranges: HashMap<(i32, i32), (u32, u32)>,
}

impl NodeBuckets {
    fn new(nodes: &[GeoPoint]) -> Self {
        let mut node_indexes = (0..graph_index(nodes.len())).collect::<Vec<_>>();
        node_indexes
            .sort_unstable_by_key(|index| (quantize_bucket_key(nodes[*index as usize]), *index));
        let mut ranges = HashMap::new();
        let mut start = 0;
        for group in node_indexes.chunk_by(|a, b| {
            quantize_bucket_key(nodes[*a as usize]) == quantize_bucket_key(nodes[*b as usize])
        }) {
            let end = start + graph_index(group.len());
            ranges.insert(quantize_bucket_key(nodes[group[0] as usize]), (start, end));
            start = end;
        }
        Self {
            node_indexes,
            ranges,
        }
    }

    fn get(&self, bucket: (i32, i32)) -> &[u32] {
        self.ranges.get(&bucket).map_or(&[], |(start, end)| {
            &self.node_indexes[*start as usize..*end as usize]
        })
    }
}

/// Converts a node or edge position to its stored 32-bit form. The densest
/// country graph has tens of millions of entries, far below the limit.
fn graph_index(index: usize) -> u32 {
    u32::try_from(index).expect("rail graph exceeds u32 indexes")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RailNetworkArtifact {
    pub schema_version: u16,
    pub source_id: String,
    pub source_sha256: Option<String>,
    pub node_count: usize,
    pub segment_count: usize,
    pub component_count: usize,
    pub nodes: Vec<GeoPoint>,
    pub segments: Vec<RailNetworkSegmentRecord>,
    pub endpoint_node_indexes: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailNetworkSegmentRecord {
    pub from_node_index: u32,
    pub to_node_index: u32,
    pub weight_meters: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RailRouteTopologyDiagnostics {
    pub local_start_candidate_count: usize,
    pub local_end_candidate_count: usize,
    pub expanded_start_candidate_count: usize,
    pub expanded_end_candidate_count: usize,
    pub nearest_start_snap_distance_m: Option<u32>,
    pub nearest_end_snap_distance_m: Option<u32>,
    pub nearest_expanded_start_snap_distance_m: Option<u32>,
    pub nearest_expanded_end_snap_distance_m: Option<u32>,
    pub nearest_start_component_id: Option<usize>,
    pub nearest_end_component_id: Option<usize>,
    pub nearest_candidates_same_component: bool,
    pub local_start_component_ids: Vec<usize>,
    pub local_end_component_ids: Vec<usize>,
    pub expanded_start_component_ids: Vec<usize>,
    pub expanded_end_component_ids: Vec<usize>,
    pub bounded_route_found: bool,
    pub bounded_route_distance_m: Option<u32>,
    pub bounded_route_point_count: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
struct GraphEdge {
    target: u32,
    weight_meters: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct QueueState {
    node: usize,
    distance_meters: u32,
    estimated_total_meters: u32,
}

#[derive(Debug)]
struct ShortestPathScratch {
    distance_meters: Vec<u32>,
    /// Predecessor on the best path; only meaningful for seen nodes.
    previous: Vec<u32>,
    seen_generation: Vec<u32>,
    generation: u32,
    queue: BinaryHeap<QueueState>,
}

impl ShortestPathScratch {
    fn with_node_count(node_count: usize) -> Self {
        // Zero-filled on purpose: the allocator hands out zero pages without
        // writing them, so a search only pays for the nodes it visits.
        Self {
            distance_meters: vec![0; node_count],
            previous: vec![0; node_count],
            seen_generation: vec![0; node_count],
            generation: 0,
            queue: BinaryHeap::new(),
        }
    }

    fn begin(&mut self) -> u32 {
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.seen_generation.fill(0);
            self.generation = 1;
        }
        self.queue.clear();
        self.generation
    }

    fn distance(&self, node: usize, generation: u32) -> u32 {
        if self.seen_generation[node] == generation {
            self.distance_meters[node]
        } else {
            u32::MAX
        }
    }

    fn set_distance(&mut self, node: usize, distance_meters: u32, previous: u32, generation: u32) {
        self.seen_generation[node] = generation;
        self.distance_meters[node] = distance_meters;
        self.previous[node] = previous;
    }
}

impl Ord for QueueState {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .estimated_total_meters
            .cmp(&self.estimated_total_meters)
            .then_with(|| other.distance_meters.cmp(&self.distance_meters))
            .then_with(|| other.node.cmp(&self.node))
    }
}

impl PartialOrd for QueueState {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A track graph under construction. Nodes are shared by exact location.
#[derive(Debug, Default)]
struct RailGraphBuilder {
    nodes: Vec<GeoPoint>,
    adjacency: Vec<Vec<GraphEdge>>,
    node_index_by_key: HashMap<(i32, i32), u32>,
    endpoint_node_indexes: Vec<u32>,
}

impl RailGraphBuilder {
    fn node(&mut self, point: GeoPoint) -> usize {
        get_or_insert_exact_node(
            point,
            &mut self.nodes,
            &mut self.adjacency,
            &mut self.node_index_by_key,
        )
    }

    fn finish(self, stitch: bool) -> RailGeometryNetwork {
        let Self {
            mut nodes,
            mut adjacency,
            mut node_index_by_key,
            endpoint_node_indexes,
        } = self;
        if stitch {
            add_endpoint_stitch_edges(&nodes, &mut adjacency, &endpoint_node_indexes);
            add_endpoint_to_segment_stitch_edges(
                &mut nodes,
                &mut adjacency,
                &mut node_index_by_key,
            );
            drop(node_index_by_key);
            add_component_stitch_edges(&nodes, &mut adjacency, &endpoint_node_indexes);
        }
        build_rail_geometry_network(nodes, adjacency, endpoint_node_indexes)
    }
}

/// Merges networks one at a time, so that a caller can load, add and drop each
/// source instead of holding them all. The order of `add` calls matters.
#[derive(Debug, Default)]
pub(crate) struct RailNetworkMerge {
    graph: RailGraphBuilder,
}

impl RailNetworkMerge {
    pub(crate) fn add(&mut self, network: &RailGeometryNetwork) {
        let index_map = network
            .nodes
            .iter()
            .map(|point| self.graph.node(*point))
            .collect::<Vec<_>>();
        self.graph.endpoint_node_indexes.extend(
            network
                .endpoint_node_indexes
                .iter()
                .map(|index| graph_index(index_map[*index as usize])),
        );
        for (from_node, edges) in network.adjacency.iter().enumerate() {
            for edge in edges {
                let target = edge.target as usize;
                if from_node >= target {
                    continue;
                }
                add_undirected_edge(
                    &mut self.graph.adjacency,
                    index_map[from_node],
                    index_map[target],
                    network.nodes[from_node],
                    network.nodes[target],
                );
            }
        }
    }

    pub(crate) fn finish(self) -> RailGeometryNetwork {
        self.graph.finish(true)
    }
}

impl RailGeometryNetwork {
    pub fn to_artifact(
        &self,
        source_id: impl Into<String>,
        source_sha256: Option<String>,
    ) -> Result<RailNetworkArtifact> {
        let mut segments = Vec::new();
        for (from_node, edges) in self.adjacency.iter().enumerate() {
            for edge in edges {
                let from_node = graph_index(from_node);
                if from_node >= edge.target {
                    continue;
                }
                segments.push(RailNetworkSegmentRecord {
                    from_node_index: from_node,
                    to_node_index: edge.target,
                    weight_meters: edge.weight_meters,
                });
            }
        }

        Ok(RailNetworkArtifact {
            schema_version: 1,
            source_id: source_id.into(),
            source_sha256,
            node_count: self.nodes.len(),
            segment_count: segments.len(),
            component_count: self
                .component_by_node
                .iter()
                .copied()
                .max()
                .map(|component| component as usize + 1)
                .unwrap_or(0),
            nodes: self.nodes.clone(),
            segments,
            endpoint_node_indexes: self.endpoint_node_indexes.clone(),
        })
    }

    pub fn from_artifact(artifact: RailNetworkArtifact) -> Result<Self> {
        if artifact.schema_version != 1 {
            bail!(
                "unsupported rail network artifact schema version {}",
                artifact.schema_version
            );
        }
        if artifact.node_count != artifact.nodes.len() {
            bail!(
                "rail network artifact node_count {} does not match nodes length {}",
                artifact.node_count,
                artifact.nodes.len()
            );
        }
        if artifact.segment_count != artifact.segments.len() {
            bail!(
                "rail network artifact segment_count {} does not match segments length {}",
                artifact.segment_count,
                artifact.segments.len()
            );
        }

        for (index, node) in artifact.nodes.iter().enumerate() {
            validate_lat_lon(node.lat(), node.lon()).with_context(|| {
                format!("rail network artifact node {index} has invalid coordinates")
            })?;
        }

        let mut adjacency = vec![Vec::<GraphEdge>::new(); artifact.nodes.len()];
        for segment in artifact.segments {
            let from_node = segment.from_node_index as usize;
            let to_node = segment.to_node_index as usize;
            if from_node >= artifact.nodes.len() || to_node >= artifact.nodes.len() {
                bail!(
                    "rail network segment references out-of-range node indexes {} -> {}",
                    from_node,
                    to_node
                );
            }
            add_directed_edge(
                &mut adjacency,
                from_node,
                to_node,
                segment.weight_meters.max(1),
            );
            add_directed_edge(
                &mut adjacency,
                to_node,
                from_node,
                segment.weight_meters.max(1),
            );
        }

        for endpoint_index in &artifact.endpoint_node_indexes {
            if *endpoint_index as usize >= artifact.nodes.len() {
                bail!(
                    "rail network endpoint references out-of-range node index {}",
                    endpoint_index
                );
            }
        }

        Ok(build_rail_geometry_network(
            artifact.nodes,
            adjacency,
            artifact.endpoint_node_indexes,
        ))
    }

    pub fn merge(networks: &[&RailGeometryNetwork]) -> Self {
        Self::merge_tracks(networks, true)
    }

    pub(crate) fn merge_tracks(networks: &[&RailGeometryNetwork], stitch: bool) -> Self {
        let mut merge = RailNetworkMerge::default();
        for network in networks {
            merge.add(network);
        }
        merge.graph.finish(stitch)
    }

    pub fn load_sncf_rfn_geojson(path: &Path) -> Result<Self> {
        Self::load_track_geojson(path, true)
    }

    pub(crate) fn load_track_geojson(path: &Path, stitch: bool) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let payload: Value = serde_json::from_str(&raw)
            .with_context(|| format!("failed to parse GeoJSON from {}", path.display()))?;
        let features = payload
            .get("features")
            .and_then(Value::as_array)
            .context("GeoJSON payload is missing features[]")?;

        let mut polylines = Vec::<Vec<GeoPoint>>::new();

        for feature in features {
            if !feature_is_active(feature.get("properties")) {
                continue;
            }
            let Some(geometry) = feature.get("geometry") else {
                continue;
            };
            let Some(geometry_type) = geometry.get("type").and_then(Value::as_str) else {
                continue;
            };
            let Some(coordinates) = geometry.get("coordinates") else {
                continue;
            };

            match geometry_type {
                "LineString" => {
                    if let Some(points) = parse_linestring_coordinates(coordinates) {
                        polylines.push(points);
                    }
                }
                "MultiLineString" => {
                    if let Some(lines) = coordinates.as_array() {
                        for line in lines {
                            if let Some(points) = parse_linestring_coordinates(line) {
                                polylines.push(points);
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        Ok(build_track_network(&polylines, stitch))
    }

    pub fn load_geofabrik_railways_gpkg(path: &Path) -> Result<Self> {
        Self::load_geofabrik_railways_gpkg_layers(path).map(|layers| layers.railways)
    }

    /// Reads a Geofabrik railways GeoPackage once and splits it into the
    /// supported railway network (see [`geofabrik_fclass_is_supported_railway`])
    /// and, separately, the track tagged `light_rail` (see
    /// [`geofabrik_fclass_is_light_rail_tagged_track`]). The light-rail layer
    /// never joins the main network: it only feeds the guarded
    /// light-rail-tagged track tier.
    pub fn load_geofabrik_railways_gpkg_layers(path: &Path) -> Result<GeofabrikRailwayLayers> {
        let (polylines, light_rail_polylines) = read_geofabrik_railway_polylines(path)?;
        Ok(GeofabrikRailwayLayers {
            railways: build_network_from_polylines(&polylines),
            light_rail: (!light_rail_polylines.is_empty())
                .then(|| build_network_from_polylines(&light_rail_polylines)),
        })
    }

    /// Out-of-service railway track (under works or disused, track still in
    /// place) from a Geofabrik `.osm.pbf` extract. See
    /// [`crate::osm_pbf::is_out_of_service_railway_track`].
    pub fn load_geofabrik_out_of_service_railways_pbf(path: &Path) -> Result<Self> {
        let polylines = read_out_of_service_polylines(path)?;
        Ok(build_network_from_polylines(&polylines))
    }

    /// Loads a rail geometry source with its registry loader, plus its
    /// light-rail-tagged track layer when the loader has one (Geofabrik
    /// GeoPackages), read in the same pass.
    pub fn load_with_loader_and_light_rail(
        path: &Path,
        loader: &GeometryAuthorityLoader,
    ) -> Result<(Self, Option<Self>)> {
        match loader {
            GeometryAuthorityLoader::GeofabrikRailwaysGpkg => {
                let layers = Self::load_geofabrik_railways_gpkg_layers(path)?;
                Ok((layers.railways, layers.light_rail))
            }
            _ => Ok((Self::load_with_loader(path, loader)?, None)),
        }
    }

    /// Loads a rail geometry source with its registry loader.
    pub fn load_with_loader(path: &Path, loader: &GeometryAuthorityLoader) -> Result<Self> {
        match loader {
            GeometryAuthorityLoader::SncfRfnGeojson => Self::load_sncf_rfn_geojson(path),
            GeometryAuthorityLoader::GeofabrikRailwaysGpkg => {
                Self::load_geofabrik_railways_gpkg(path)
            }
            GeometryAuthorityLoader::GeofabrikOutOfServiceRailwaysPbf => {
                Self::load_geofabrik_out_of_service_railways_pbf(path)
            }
        }
    }

    pub fn route_polyline(&self, from: GeoPoint, to: GeoPoint) -> Option<Vec<GeoPoint>> {
        if self.nodes.is_empty() {
            return None;
        }

        self.best_route_polyline_between_points(from, to)
    }

    /// One scratch allocation per network. Return only actual graph vertices,
    /// without joining city centres to the nearest track.
    pub(crate) fn track_router(
        &self,
    ) -> impl FnMut(GeoPoint, GeoPoint) -> Option<Vec<GeoPoint>> + '_ {
        let mut scratch = ShortestPathScratch::with_node_count(self.nodes.len());
        move |from, to| {
            let starts = self.nearest_nodes_with_distance(from, 500, 6);
            let ends = self.nearest_nodes_with_distance(to, 500, 6);
            let limit = estimate_distance_meters(from, to)
                .saturating_mul(2)
                .saturating_add(1000);
            for (start, _) in &starts {
                for (end, _) in &ends {
                    if start == end
                        || self.component_by_node[*start] != self.component_by_node[*end]
                    {
                        continue;
                    }
                    if let Some(path) = self.shortest_path(*start, *end, &mut scratch, Some(limit))
                        && path.len() > 2
                    {
                        return Some(path.into_iter().map(|i| self.nodes[i]).collect());
                    }
                }
            }
            None
        }
    }

    pub fn nearest_nodes_with_distance(
        &self,
        target: GeoPoint,
        max_distance_meters: u32,
        limit: usize,
    ) -> Vec<(usize, u32)> {
        let mut candidates = Vec::<(usize, u32)>::new();
        let bucket = quantize_bucket_key(target);
        let (lat_radius, lon_radius) = bucket_search_radius(target, max_distance_meters as f64);
        for lat_bucket in (bucket.0 - lat_radius)..=(bucket.0 + lat_radius) {
            for lon_bucket in (bucket.1 - lon_radius)..=(bucket.1 + lon_radius) {
                for node_index in self.node_buckets.get((lat_bucket, lon_bucket)) {
                    let node_index = *node_index as usize;
                    let distance = try_round_u32(haversine_meters(self.nodes[node_index], target))
                        .unwrap_or(u32::MAX);
                    if distance <= max_distance_meters {
                        candidates.push((node_index, distance));
                    }
                }
            }
        }
        candidates.sort_by_key(|(_, distance)| *distance);
        candidates.truncate(limit);
        candidates
    }

    pub fn best_route_polyline_between_points(
        &self,
        from: GeoPoint,
        to: GeoPoint,
    ) -> Option<Vec<GeoPoint>> {
        let start_candidates = self.route_snap_candidates(from);
        let end_candidates = self.route_snap_candidates(to);
        if start_candidates.is_empty() || end_candidates.is_empty() {
            return None;
        }

        self.best_route_polyline_for_candidates(from, to, &start_candidates, &end_candidates, None)
    }

    pub fn route_snap_candidates(&self, target: GeoPoint) -> Vec<(usize, u32)> {
        self.route_snap_candidates_with_params(
            target,
            SNAP_CANDIDATE_LIMIT,
            SNAP_LOCALITY_SLACK_METERS,
        )
    }

    pub fn expanded_route_snap_candidates(&self, target: GeoPoint) -> Vec<(usize, u32)> {
        self.route_snap_candidates_with_params(
            target,
            EXPANDED_SNAP_CANDIDATE_LIMIT,
            EXPANDED_SNAP_LOCALITY_SLACK_METERS,
        )
    }

    pub fn route_topology_diagnostics(
        &self,
        from: GeoPoint,
        to: GeoPoint,
        max_geometry_distance_meters: u32,
    ) -> RailRouteTopologyDiagnostics {
        let local_start_candidates = self.route_snap_candidates(from);
        let local_end_candidates = self.route_snap_candidates(to);
        let expanded_start_candidates = self.expanded_route_snap_candidates(from);
        let expanded_end_candidates = self.expanded_route_snap_candidates(to);
        let bounded_route = self.route_polyline_for_snap_candidates_bounded(
            from,
            to,
            &local_start_candidates,
            &local_end_candidates,
            max_geometry_distance_meters,
        );
        let bounded_route_metrics = bounded_route
            .as_ref()
            .map(|points| (polyline_distance_meters(points), points.len()));
        let nearest_start_component_id = local_start_candidates
            .first()
            .and_then(|(node, _)| self.component_of(*node));
        let nearest_end_component_id = local_end_candidates
            .first()
            .and_then(|(node, _)| self.component_of(*node));

        RailRouteTopologyDiagnostics {
            local_start_candidate_count: local_start_candidates.len(),
            local_end_candidate_count: local_end_candidates.len(),
            expanded_start_candidate_count: expanded_start_candidates.len(),
            expanded_end_candidate_count: expanded_end_candidates.len(),
            nearest_start_snap_distance_m: local_start_candidates
                .first()
                .map(|(_, distance)| *distance),
            nearest_end_snap_distance_m: local_end_candidates
                .first()
                .map(|(_, distance)| *distance),
            nearest_expanded_start_snap_distance_m: expanded_start_candidates
                .first()
                .map(|(_, distance)| *distance),
            nearest_expanded_end_snap_distance_m: expanded_end_candidates
                .first()
                .map(|(_, distance)| *distance),
            nearest_start_component_id,
            nearest_end_component_id,
            nearest_candidates_same_component: nearest_start_component_id
                .zip(nearest_end_component_id)
                .is_some_and(|(start, end)| start == end),
            local_start_component_ids: self.component_ids_for_candidates(&local_start_candidates),
            local_end_component_ids: self.component_ids_for_candidates(&local_end_candidates),
            expanded_start_component_ids: self
                .component_ids_for_candidates(&expanded_start_candidates),
            expanded_end_component_ids: self.component_ids_for_candidates(&expanded_end_candidates),
            bounded_route_found: bounded_route_metrics.is_some(),
            bounded_route_distance_m: bounded_route_metrics.map(|(distance, _)| distance),
            bounded_route_point_count: bounded_route_metrics.map(|(_, point_count)| point_count),
        }
    }

    pub fn route_polyline_for_snap_candidates(
        &self,
        from: GeoPoint,
        to: GeoPoint,
        start_candidates: &[(usize, u32)],
        end_candidates: &[(usize, u32)],
    ) -> Option<Vec<GeoPoint>> {
        self.route_polyline_for_snap_candidates_with_max_distance(
            from,
            to,
            start_candidates,
            end_candidates,
            None,
        )
    }

    pub fn route_polyline_for_snap_candidates_bounded(
        &self,
        from: GeoPoint,
        to: GeoPoint,
        start_candidates: &[(usize, u32)],
        end_candidates: &[(usize, u32)],
        max_geometry_distance_meters: u32,
    ) -> Option<Vec<GeoPoint>> {
        self.route_polyline_for_snap_candidates_with_max_distance(
            from,
            to,
            start_candidates,
            end_candidates,
            Some(max_geometry_distance_meters),
        )
    }

    fn route_polyline_for_snap_candidates_with_max_distance(
        &self,
        from: GeoPoint,
        to: GeoPoint,
        start_candidates: &[(usize, u32)],
        end_candidates: &[(usize, u32)],
        max_geometry_distance_meters: Option<u32>,
    ) -> Option<Vec<GeoPoint>> {
        let start_candidates =
            filter_local_snap_candidates(start_candidates.to_vec(), SNAP_LOCALITY_SLACK_METERS);
        let end_candidates =
            filter_local_snap_candidates(end_candidates.to_vec(), SNAP_LOCALITY_SLACK_METERS);
        if start_candidates.is_empty() || end_candidates.is_empty() {
            return None;
        }

        self.best_route_polyline_for_candidates(
            from,
            to,
            &start_candidates,
            &end_candidates,
            max_geometry_distance_meters,
        )
    }

    fn route_snap_candidates_with_params(
        &self,
        target: GeoPoint,
        limit: usize,
        slack_meters: u32,
    ) -> Vec<(usize, u32)> {
        filter_local_snap_candidates(
            self.nearest_nodes_with_distance(
                target,
                ROUTE_SNAP_DISTANCE_METERS.round() as u32,
                limit,
            ),
            slack_meters,
        )
    }

    fn component_of(&self, node: usize) -> Option<usize> {
        self.component_by_node
            .get(node)
            .map(|component| *component as usize)
    }

    fn component_ids_for_candidates(&self, candidates: &[(usize, u32)]) -> Vec<usize> {
        let mut component_ids = candidates
            .iter()
            .filter_map(|(node, _)| self.component_of(*node))
            .collect::<Vec<_>>();
        component_ids.sort_unstable();
        component_ids.dedup();
        component_ids
    }

    fn best_route_polyline_for_candidates(
        &self,
        from: GeoPoint,
        to: GeoPoint,
        start_candidates: &[(usize, u32)],
        end_candidates: &[(usize, u32)],
        max_geometry_distance_meters: Option<u32>,
    ) -> Option<Vec<GeoPoint>> {
        let mut best_route = None::<(u32, Vec<GeoPoint>)>;
        let direct_distance = estimate_distance_meters(from, to);
        let mut scratch = ShortestPathScratch::with_node_count(self.nodes.len());
        for (start_node, start_distance) in start_candidates {
            for (end_node, end_distance) in end_candidates {
                if start_node == end_node && direct_distance > ENDPOINT_SNAP_DISTANCE_METERS as u32
                {
                    continue;
                }
                let max_node_distance = max_geometry_distance_meters.map(|max_distance| {
                    max_distance
                        .saturating_sub(*start_distance)
                        .saturating_sub(*end_distance)
                });
                if max_node_distance.is_some_and(|max_distance| max_distance == 0) {
                    continue;
                }
                let Some(points) = self.route_polyline_between_nodes_with_scratch(
                    from,
                    to,
                    *start_node,
                    *end_node,
                    &mut scratch,
                    max_node_distance,
                ) else {
                    continue;
                };
                let route_distance = polyline_distance_meters(&points);
                let score = route_distance
                    .saturating_add(*start_distance)
                    .saturating_add(*end_distance);
                match &best_route {
                    Some((best_score, _)) if score >= *best_score => {}
                    _ => best_route = Some((score, points)),
                }
            }
        }

        best_route.map(|(_, points)| points)
    }

    pub fn route_polyline_between_nodes(
        &self,
        from: GeoPoint,
        to: GeoPoint,
        start_node: usize,
        end_node: usize,
    ) -> Option<Vec<GeoPoint>> {
        let mut scratch = ShortestPathScratch::with_node_count(self.nodes.len());
        self.route_polyline_between_nodes_with_scratch(
            from,
            to,
            start_node,
            end_node,
            &mut scratch,
            None,
        )
    }

    fn route_polyline_between_nodes_with_scratch(
        &self,
        from: GeoPoint,
        to: GeoPoint,
        start_node: usize,
        end_node: usize,
        scratch: &mut ShortestPathScratch,
        max_node_distance_meters: Option<u32>,
    ) -> Option<Vec<GeoPoint>> {
        let start_distance = haversine_meters(self.nodes[start_node], from);
        let end_distance = haversine_meters(self.nodes[end_node], to);
        if start_distance > ROUTE_SNAP_DISTANCE_METERS || end_distance > ROUTE_SNAP_DISTANCE_METERS
        {
            return None;
        }
        let node_path =
            self.shortest_path(start_node, end_node, scratch, max_node_distance_meters)?;
        let mut points = node_path
            .into_iter()
            .map(|node_index| self.nodes[node_index])
            .collect::<Vec<_>>();
        if points.len() < 2 {
            return None;
        }

        if haversine_meters(points[0], from) > ENDPOINT_SNAP_DISTANCE_METERS {
            points.insert(0, from);
        } else {
            points[0] = from;
        }

        let last_index = points.len() - 1;
        if haversine_meters(points[last_index], to) > ENDPOINT_SNAP_DISTANCE_METERS {
            points.push(to);
        } else {
            points[last_index] = to;
        }

        Some(points)
    }

    fn shortest_path(
        &self,
        start: usize,
        end: usize,
        scratch: &mut ShortestPathScratch,
        max_distance_meters: Option<u32>,
    ) -> Option<Vec<usize>> {
        if start == end {
            return Some(vec![start, end]);
        }

        let generation = scratch.begin();
        scratch.set_distance(start, 0, u32::MAX, generation);
        scratch.queue.push(QueueState {
            node: start,
            distance_meters: 0,
            estimated_total_meters: estimate_distance_meters(self.nodes[start], self.nodes[end]),
        });

        while let Some(state) = scratch.queue.pop() {
            if max_distance_meters.is_some_and(|max_distance| state.distance_meters > max_distance)
            {
                continue;
            }
            if state.node == end {
                return Some(reconstruct_path(&scratch.previous, start, end));
            }
            if state.distance_meters > scratch.distance(state.node, generation) {
                continue;
            }

            for edge in self.adjacency.of(state.node) {
                let target = edge.target as usize;
                let candidate_distance = state.distance_meters.saturating_add(edge.weight_meters);
                if max_distance_meters.is_some_and(|max_distance| candidate_distance > max_distance)
                {
                    continue;
                }
                if candidate_distance >= scratch.distance(target, generation) {
                    continue;
                }

                scratch.set_distance(
                    target,
                    candidate_distance,
                    graph_index(state.node),
                    generation,
                );
                scratch.queue.push(QueueState {
                    node: target,
                    distance_meters: candidate_distance,
                    estimated_total_meters: candidate_distance.saturating_add(
                        estimate_distance_meters(self.nodes[target], self.nodes[end]),
                    ),
                });
            }
        }

        None
    }
}

/// File name suffix of a published railway-only extract (see
/// [`crate::rail_extracts`]), which uses the sidecar layout.
pub(crate) const RAIL_EXTRACT_SUFFIX: &str = ".rail.bin.gz";

pub(crate) fn is_rail_extract(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with(RAIL_EXTRACT_SUFFIX))
}

/// Reduces a Geofabrik GeoPackage or `.osm.pbf` to the polylines the loaders
/// read from it, and returns their number.
pub(crate) fn write_rail_extract(upstream: &Path, output: &Path) -> Result<usize> {
    let is_pbf = upstream
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("pbf"));
    let polylines = if is_pbf {
        (read_out_of_service_polylines(upstream)?, Vec::new())
    } else {
        read_geofabrik_railway_polylines(upstream)?
    };
    write_railway_sidecar(output, &polylines)?;
    if read_railway_sidecar(output)? != polylines {
        bail!("rail extract {} does not read back", output.display());
    }
    Ok(polylines.0.len() + polylines.1.len())
}

fn read_out_of_service_polylines(path: &Path) -> Result<Vec<Vec<GeoPoint>>> {
    if is_rail_extract(path) {
        return Ok(read_railway_sidecar(path)?.0);
    }
    Ok(crate::osm_pbf::read_out_of_service_railway_lines(path)?
        .into_iter()
        .map(|line| {
            line.into_iter()
                .filter_map(|(lat, lon)| validate_lat_lon(lat, lon).ok())
                .collect::<Vec<_>>()
        })
        .filter(|line| line.len() >= 2)
        .collect())
}

/// Railway polylines of one Geofabrik GeoPackage, split into the supported
/// network and the light-rail-tagged layer.
type GeofabrikRailwayPolylines = (Vec<Vec<GeoPoint>>, Vec<Vec<GeoPoint>>);

/// Reads the railway polylines of a Geofabrik GeoPackage (`.gpkg` or the
/// downloaded `.gpkg.zip`).
///
/// A zipped GeoPackage holds the whole regional OSM extract (roads,
/// buildings, ...), of which only the railways table is used. Its railway
/// lines are cached next to the zip in a compact sidecar
/// ([`railway_sidecar_path`]) that is reused while it is newer than the zip.
/// The GeoPackage is extracted only to build that sidecar and is deleted
/// right after, together with any extracted copy an older build left behind,
/// so the cache keeps the zip and a few MB of track instead of the full
/// extract.
fn read_geofabrik_railway_polylines(path: &Path) -> Result<GeofabrikRailwayPolylines> {
    if is_rail_extract(path) {
        return read_railway_sidecar(path);
    }
    let is_zip = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"));
    if !is_zip {
        let connection = Connection::open(path)
            .with_context(|| format!("failed to open GeoPackage {}", path.display()))?;
        return query_geofabrik_railway_polylines(&connection, path);
    }

    let sidecar_path = railway_sidecar_path(path);
    if file_is_at_least_as_new(&sidecar_path, path)? {
        match read_railway_sidecar(&sidecar_path) {
            Ok(polylines) => {
                // Reclaim a full extract an older build left next to the zip.
                let leftover = path.with_extension("");
                if leftover
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("gpkg"))
                {
                    crate::remove_cached_file(&leftover)?;
                }
                return Ok(polylines);
            }
            // A truncated or outdated sidecar is rebuilt from the zip.
            Err(error) => {
                if let Err(cleanup) = crate::remove_cached_file(&sidecar_path) {
                    return Err(error.context(format!("cleanup also failed: {cleanup:#}")));
                }
                eprintln!(
                    "rebuilding railway sidecar {}: {error:#}",
                    sidecar_path.display()
                );
            }
        }
    }

    let extracted_path = extract_first_gpkg_from_zip(path)?;
    let polylines = {
        let connection = Connection::open(&extracted_path).with_context(|| {
            format!(
                "failed to open extracted GeoPackage {} from {}",
                extracted_path.display(),
                path.display()
            )
        })?;
        query_geofabrik_railway_polylines(&connection, path)?
    };
    write_railway_sidecar(&sidecar_path, &polylines)?;
    fs::remove_file(&extracted_path).with_context(|| {
        format!(
            "failed to remove extracted GeoPackage {}",
            extracted_path.display()
        )
    })?;
    Ok(polylines)
}

fn query_geofabrik_railway_polylines(
    connection: &Connection,
    path: &Path,
) -> Result<GeofabrikRailwayPolylines> {
    let railways_table = resolve_geofabrik_railways_table(connection).with_context(|| {
        format!(
            "failed to resolve railways table from GeoPackage {}",
            path.display()
        )
    })?;
    let mut statement = connection
        .prepare(&format!("SELECT geom, fclass FROM {railways_table}"))
        .with_context(|| {
            format!(
                "failed to prepare railways query against GeoPackage {}",
                path.display()
            )
        })?;
    let mut rows = statement.query([]).with_context(|| {
        format!(
            "failed to query railways layer from GeoPackage {}",
            path.display()
        )
    })?;
    let mut polylines = Vec::<Vec<GeoPoint>>::new();
    let mut light_rail_polylines = Vec::<Vec<GeoPoint>>::new();
    while let Some(row) = rows.next()? {
        let fclass = row.get::<_, Option<String>>(1)?.unwrap_or_default();
        let target = if geofabrik_fclass_is_supported_railway(&fclass) {
            &mut polylines
        } else if geofabrik_fclass_is_light_rail_tagged_track(&fclass) {
            &mut light_rail_polylines
        } else {
            continue;
        };
        let geom = row.get::<_, Vec<u8>>(0)?;
        target.extend(parse_gpkg_lines(&geom)?);
    }
    Ok((polylines, light_rail_polylines))
}

/// Bump when the sidecar layout or the fclass split changes: a sidecar with
/// another magic is rebuilt from the zip.
const RAILWAY_SIDECAR_MAGIC: &[u8; 8] = b"AETRWY02";

fn railway_sidecar_path(zip_path: &Path) -> std::path::PathBuf {
    let mut name = zip_path.as_os_str().to_os_string();
    name.push(".railways.bin.gz");
    std::path::PathBuf::from(name)
}

fn file_is_at_least_as_new(candidate: &Path, reference: &Path) -> Result<bool> {
    let candidate_metadata = match fs::metadata(candidate) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(error).with_context(|| format!("failed to stat {}", candidate.display()));
        }
    };
    let reference_modified = fs::metadata(reference)
        .with_context(|| format!("failed to stat {}", reference.display()))?
        .modified()
        .with_context(|| format!("failed to read mtime for {}", reference.display()))?;
    Ok(candidate_metadata.modified()? >= reference_modified)
}

/// Sidecar layout (gzip): magic, then per layer (supported network, then
/// light rail) a `u32` line count, and per line a `u32` point count followed
/// by `f64` latitude/longitude pairs, all little-endian.
fn write_railway_sidecar(path: &Path, polylines: &GeofabrikRailwayPolylines) -> Result<()> {
    use flate2::{Compression, write::GzEncoder};

    let partial_path = path.with_extension("gz.partial");
    let file = File::create(&partial_path)
        .with_context(|| format!("failed to create {}", partial_path.display()))?;
    let mut encoder = GzEncoder::new(std::io::BufWriter::new(file), Compression::fast());
    encoder.write_all(RAILWAY_SIDECAR_MAGIC)?;
    for layer in [&polylines.0, &polylines.1] {
        encoder.write_all(&u32::try_from(layer.len())?.to_le_bytes())?;
        for line in layer {
            encoder.write_all(&u32::try_from(line.len())?.to_le_bytes())?;
            for point in line {
                encoder.write_all(&point.lat().to_le_bytes())?;
                encoder.write_all(&point.lon().to_le_bytes())?;
            }
        }
    }
    encoder
        .finish()?
        .into_inner()
        .map_err(|error| error.into_error())?
        .sync_all()?;
    fs::rename(&partial_path, path).with_context(|| {
        format!(
            "failed to move railway sidecar from {} to {}",
            partial_path.display(),
            path.display()
        )
    })?;
    Ok(())
}

fn read_railway_sidecar(path: &Path) -> Result<GeofabrikRailwayPolylines> {
    use flate2::read::GzDecoder;
    use std::io::Read;

    let file = File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    let mut decoder = GzDecoder::new(std::io::BufReader::new(file));
    let mut magic = [0u8; 8];
    decoder.read_exact(&mut magic)?;
    if &magic != RAILWAY_SIDECAR_MAGIC {
        bail!("railway sidecar {} has an unknown layout", path.display());
    }
    let read_u32 = |decoder: &mut GzDecoder<_>| -> Result<u32> {
        let mut bytes = [0u8; 4];
        decoder.read_exact(&mut bytes)?;
        Ok(u32::from_le_bytes(bytes))
    };
    let mut layers = [Vec::new(), Vec::new()];
    for layer in &mut layers {
        let line_count = read_u32(&mut decoder)?;
        for _ in 0..line_count {
            let point_count = read_u32(&mut decoder)?;
            let mut line = Vec::with_capacity(point_count as usize);
            for _ in 0..point_count {
                let mut bytes = [0u8; 16];
                decoder.read_exact(&mut bytes)?;
                let lat = f64::from_le_bytes(bytes[..8].try_into()?);
                let lon = f64::from_le_bytes(bytes[8..].try_into()?);
                line.push(validate_lat_lon(lat, lon)?);
            }
            layer.push(line);
        }
    }
    let [polylines, light_rail_polylines] = layers;
    Ok((polylines, light_rail_polylines))
}

fn resolve_geofabrik_railways_table(connection: &Connection) -> Result<String> {
    let mut statement = connection.prepare(
        "SELECT table_name FROM gpkg_contents WHERE table_name LIKE 'gis_osm_railways_free%' ORDER BY CASE WHEN table_name = 'gis_osm_railways_free' THEN 0 ELSE 1 END, table_name",
    )?;
    let mut rows = statement.query([])?;
    let table_name = rows
        .next()?
        .map(|row| row.get::<_, String>(0))
        .transpose()?
        .context("GeoPackage does not expose a gis_osm_railways_free* table")?;
    Ok(table_name)
}

fn extract_first_gpkg_from_zip(path: &Path) -> Result<std::path::PathBuf> {
    let file = File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    let mut archive =
        ZipArchive::new(file).with_context(|| format!("failed to parse {}", path.display()))?;
    let mut member_index = None;
    let mut member_path = None;
    for index in 0..archive.len() {
        let entry_path = archive
            .by_index(index)
            .ok()
            .and_then(|entry| entry.enclosed_name().map(|name| name.to_path_buf()));
        let is_gpkg = entry_path.as_ref().is_some_and(|name| {
            name.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("gpkg"))
        });
        if is_gpkg {
            member_index = Some(index);
            member_path = entry_path;
            break;
        }
    }
    let member_index = member_index.context("GeoPackage zip does not contain a .gpkg member")?;
    let member_path = member_path.with_context(|| {
        format!(
            "GeoPackage zip {} has .gpkg member index {member_index} without a usable path",
            path.display()
        )
    })?;
    let extracted_path = cached_gpkg_path(path, &member_path);
    if extracted_gpkg_is_fresh(path, &extracted_path)? {
        return Ok(extracted_path);
    }
    let mut member = archive.by_index(member_index).with_context(|| {
        format!(
            "failed to open GeoPackage member {} from {}",
            member_index,
            path.display()
        )
    })?;
    let partial_path = extracted_path.with_extension("gpkg.partial");
    let mut output = File::create(&partial_path)
        .with_context(|| format!("failed to create {}", partial_path.display()))?;
    std::io::copy(&mut member, &mut output).with_context(|| {
        format!(
            "failed to extract GeoPackage member from {} to {}",
            path.display(),
            partial_path.display()
        )
    })?;
    output.flush()?;
    fs::rename(&partial_path, &extracted_path).with_context(|| {
        format!(
            "failed to move extracted GeoPackage from {} to {}",
            partial_path.display(),
            extracted_path.display()
        )
    })?;
    Ok(extracted_path)
}

fn cached_gpkg_path(zip_path: &Path, member_path: &Path) -> std::path::PathBuf {
    let default_path = zip_path.with_extension("");
    if default_path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("gpkg"))
    {
        return default_path;
    }

    // A member path with a `.gpkg` extension always has a file name; fall back to
    // the default cache path rather than panicking if that ever fails to hold.
    let Some(member_file_name) = member_path.file_name() else {
        return default_path;
    };
    zip_path.with_file_name(member_file_name)
}

fn extracted_gpkg_is_fresh(zip_path: &Path, extracted_path: &Path) -> Result<bool> {
    if !extracted_path.exists() {
        return Ok(false);
    }

    let zip_modified = fs::metadata(zip_path)
        .with_context(|| format!("failed to stat {}", zip_path.display()))?
        .modified()
        .with_context(|| format!("failed to read mtime for {}", zip_path.display()))?;
    let extracted_modified = fs::metadata(extracted_path)
        .with_context(|| format!("failed to stat {}", extracted_path.display()))?
        .modified()
        .with_context(|| format!("failed to read mtime for {}", extracted_path.display()))?;
    Ok(extracted_modified >= zip_modified)
}

/// Geofabrik `gis_osm_railways_free` classes that carry timetabled passenger
/// trains of the feeds this pipeline ingests.
///
/// * `rail`, `narrow_gauge`: heavy and regional rail (including metre gauge).
/// * `rack`: rack (cog) railways and the rack sections of adhesion lines
///   (Wengernalpbahn, Gornergrat, Brünig, Furka-Oberalp, Harz Brockenbahn...).
///   These are timetabled in the national GTFS feeds; dropping them both
///   loses the mountain lines and cuts mixed adhesion/rack lines into pieces.
///
/// Deliberately excluded: `tram`, `subway`, `light_rail`, `monorail`,
/// `miniature_railway` and `funicular` are not part of the rail services the
/// pipeline keeps, and letting them into the graph would create urban
/// shortcuts between heavy-rail stations. `light_rail` track is read into a
/// separate layer for the guarded light-rail-tagged track tier only (see
/// [`geofabrik_fclass_is_light_rail_tagged_track`]).
fn geofabrik_fclass_is_supported_railway(fclass: &str) -> bool {
    matches!(fclass, "rail" | "narrow_gauge" | "rack")
}

/// Geofabrik `gis_osm_railways_free` classes of the light-rail-tagged track
/// tier: `light_rail` only.
///
/// OpenStreetMap tags some heavy suburban railways `railway=light_rail`
/// because of their electrification or signalling, not because trams run on
/// them: the Hamburg S-Bahn (DB, EBO heavy rail) is mapped that way, so the
/// S1 hop Rissen-Wedel has no `rail` track at all. This class stays out of
/// the main networks (see [`geofabrik_fclass_is_supported_railway`]); it is
/// only a guarded last-resort tier for heavy and suburban rail route types.
/// `tram`, `subway`, `monorail`, `miniature_railway` and `funicular` stay
/// excluded everywhere.
fn geofabrik_fclass_is_light_rail_tagged_track(fclass: &str) -> bool {
    fclass == "light_rail"
}

fn parse_gpkg_lines(blob: &[u8]) -> Result<Vec<Vec<GeoPoint>>> {
    let wkb = gpkg_wkb_payload(blob)?;
    let mut cursor = 0usize;
    parse_wkb_lines(wkb, &mut cursor)
}

fn gpkg_wkb_payload(blob: &[u8]) -> Result<&[u8]> {
    if blob.len() < 8 || &blob[0..2] != b"GP" {
        anyhow::bail!("invalid GeoPackage geometry header");
    }
    let flags = blob[3];
    let envelope_code = (flags >> 1) & 0b111;
    let envelope_bytes = match envelope_code {
        0 => 0usize,
        1 => 32,
        2 | 3 => 48,
        4 => 64,
        _ => anyhow::bail!("unsupported GeoPackage envelope code {envelope_code}"),
    };
    let header_len = 8usize + envelope_bytes;
    if blob.len() < header_len {
        anyhow::bail!("truncated GeoPackage geometry header");
    }
    Ok(&blob[header_len..])
}

fn parse_wkb_lines(wkb: &[u8], cursor: &mut usize) -> Result<Vec<Vec<GeoPoint>>> {
    let byte_order = read_u8(wkb, cursor)?;
    let little_endian = match byte_order {
        0 => false,
        1 => true,
        _ => anyhow::bail!("unsupported WKB byte order {byte_order}"),
    };
    let geometry_type = read_u32(wkb, cursor, little_endian)?;
    match geometry_type {
        2 => Ok(vec![parse_wkb_linestring(wkb, cursor, little_endian)?]),
        5 => {
            let count = read_u32(wkb, cursor, little_endian)? as usize;
            let mut lines = Vec::with_capacity(count);
            for _ in 0..count {
                lines.extend(parse_wkb_lines(wkb, cursor)?);
            }
            Ok(lines)
        }
        _ => anyhow::bail!("unsupported WKB geometry type {geometry_type}"),
    }
}

fn parse_wkb_linestring(
    wkb: &[u8],
    cursor: &mut usize,
    little_endian: bool,
) -> Result<Vec<GeoPoint>> {
    let count = read_u32(wkb, cursor, little_endian)? as usize;
    let mut points = Vec::with_capacity(count);
    for _ in 0..count {
        let lon = read_f64(wkb, cursor, little_endian)?;
        let lat = read_f64(wkb, cursor, little_endian)?;
        points.push(validate_lat_lon(lat, lon).context("invalid coordinate in WKB linestring")?);
    }
    Ok(points)
}

fn read_u8(bytes: &[u8], cursor: &mut usize) -> Result<u8> {
    if *cursor >= bytes.len() {
        anyhow::bail!("unexpected end of WKB payload");
    }
    let value = bytes[*cursor];
    *cursor += 1;
    Ok(value)
}

fn read_u32(bytes: &[u8], cursor: &mut usize, little_endian: bool) -> Result<u32> {
    if bytes.len().saturating_sub(*cursor) < 4 {
        anyhow::bail!("unexpected end of WKB payload");
    }
    let chunk: [u8; 4] = bytes
        .get(*cursor..*cursor + 4)
        .and_then(|slice| slice.try_into().ok())
        .context("unexpected end of WKB payload")?;
    *cursor += 4;
    Ok(if little_endian {
        u32::from_le_bytes(chunk)
    } else {
        u32::from_be_bytes(chunk)
    })
}

fn read_f64(bytes: &[u8], cursor: &mut usize, little_endian: bool) -> Result<f64> {
    if bytes.len().saturating_sub(*cursor) < 8 {
        anyhow::bail!("unexpected end of WKB payload");
    }
    let chunk: [u8; 8] = bytes
        .get(*cursor..*cursor + 8)
        .and_then(|slice| slice.try_into().ok())
        .context("unexpected end of WKB payload")?;
    *cursor += 8;
    Ok(if little_endian {
        f64::from_le_bytes(chunk)
    } else {
        f64::from_be_bytes(chunk)
    })
}

fn feature_is_active(properties: Option<&Value>) -> bool {
    let Some(properties) = properties.and_then(Value::as_object) else {
        return true;
    };

    for key in ["mnemo", "MNEMO"] {
        let Some(status) = properties.get(key).and_then(Value::as_str) else {
            continue;
        };
        return status.trim().eq_ignore_ascii_case("EXPLOITE");
    }

    true
}

fn parse_linestring_coordinates(value: &Value) -> Option<Vec<GeoPoint>> {
    let coordinates = value.as_array()?;
    let mut points = Vec::new();
    for coordinate in coordinates {
        let pair = coordinate.as_array()?;
        let lon = pair.first()?.as_f64()?;
        let lat = pair.get(1)?.as_f64()?;
        // Out-of-range vertices make the whole feature malformed; skip it like any other.
        points.push(validate_lat_lon(lat, lon).ok()?);
    }
    if points.len() < 2 {
        return None;
    }
    Some(points)
}

fn build_network_from_polylines(polylines: &[Vec<GeoPoint>]) -> RailGeometryNetwork {
    build_track_network(polylines, true)
}

fn build_track_network(polylines: &[Vec<GeoPoint>], stitch: bool) -> RailGeometryNetwork {
    let mut graph = RailGraphBuilder::default();

    for points in polylines {
        if points.len() < 2 {
            continue;
        }

        for endpoint in [points[0], points[points.len() - 1]] {
            let index = graph.node(endpoint);
            graph.endpoint_node_indexes.push(graph_index(index));
        }

        for window in points.windows(2) {
            let densified = densify_segment(window[0], window[1]);
            for segment in densified.windows(2) {
                let from_index = graph.node(segment[0]);
                let to_index = graph.node(segment[1]);
                add_undirected_edge(
                    &mut graph.adjacency,
                    from_index,
                    to_index,
                    segment[0],
                    segment[1],
                );
            }
        }
    }

    graph.finish(stitch)
}

fn build_rail_geometry_network(
    nodes: Vec<GeoPoint>,
    adjacency: Vec<Vec<GraphEdge>>,
    endpoint_node_indexes: Vec<u32>,
) -> RailGeometryNetwork {
    let component_by_node = connected_components(&adjacency);
    let adjacency = Adjacency::from_lists(adjacency);
    RailGeometryNetwork {
        node_buckets: NodeBuckets::new(&nodes),
        nodes,
        adjacency,
        endpoint_node_indexes,
        component_by_node,
    }
}

fn add_undirected_edge(
    adjacency: &mut [Vec<GraphEdge>],
    from_index: usize,
    to_index: usize,
    from_point: GeoPoint,
    to_point: GeoPoint,
) {
    if from_index == to_index {
        return;
    }

    let weight_meters = estimate_distance_meters(from_point, to_point).max(1);
    add_directed_edge(adjacency, from_index, to_index, weight_meters);
    add_directed_edge(adjacency, to_index, from_index, weight_meters);
}

fn add_directed_edge(
    adjacency: &mut [Vec<GraphEdge>],
    from_index: usize,
    to_index: usize,
    weight_meters: u32,
) {
    let to_index = graph_index(to_index);
    if let Some(existing) = adjacency[from_index]
        .iter_mut()
        .find(|edge| edge.target == to_index)
    {
        if weight_meters < existing.weight_meters {
            existing.weight_meters = weight_meters;
        }
        return;
    }

    adjacency[from_index].push(GraphEdge {
        target: to_index,
        weight_meters,
    });
}

fn add_endpoint_stitch_edges(
    nodes: &[GeoPoint],
    adjacency: &mut [Vec<GraphEdge>],
    endpoint_node_indexes: &[u32],
) {
    let mut endpoint_indexes_by_bucket = HashMap::<(i32, i32), Vec<usize>>::new();
    for endpoint_index in endpoint_node_indexes {
        let endpoint_index = *endpoint_index as usize;
        endpoint_indexes_by_bucket
            .entry(quantize_bucket_key(nodes[endpoint_index]))
            .or_default()
            .push(endpoint_index);
    }

    let mut stitched_pairs = HashMap::<(usize, usize), ()>::new();
    for endpoint_index in endpoint_node_indexes {
        let endpoint_index = *endpoint_index as usize;
        let endpoint = nodes[endpoint_index];
        let bucket = quantize_bucket_key(endpoint);
        for lat_bucket in (bucket.0 - 1)..=(bucket.0 + 1) {
            for lon_bucket in (bucket.1 - 1)..=(bucket.1 + 1) {
                let Some(candidate_indexes) =
                    endpoint_indexes_by_bucket.get(&(lat_bucket, lon_bucket))
                else {
                    continue;
                };
                for candidate_index in candidate_indexes {
                    if endpoint_index == *candidate_index {
                        continue;
                    }
                    let distance = haversine_meters(endpoint, nodes[*candidate_index]);
                    if distance > NODE_MERGE_TOLERANCE_METERS {
                        continue;
                    }
                    let pair = if endpoint_index < *candidate_index {
                        (endpoint_index, *candidate_index)
                    } else {
                        (*candidate_index, endpoint_index)
                    };
                    if stitched_pairs.insert(pair, ()).is_none() {
                        let weight_meters = try_round_u32(distance.max(1.0)).unwrap_or(u32::MAX);
                        add_directed_edge(adjacency, pair.0, pair.1, weight_meters);
                        add_directed_edge(adjacency, pair.1, pair.0, weight_meters);
                    }
                }
            }
        }
    }
}

fn add_endpoint_to_segment_stitch_edges(
    nodes: &mut Vec<GeoPoint>,
    adjacency: &mut Vec<Vec<GraphEdge>>,
    node_index_by_key: &mut HashMap<(i32, i32), u32>,
) {
    let components = connected_components(adjacency);
    let endpoint_node_indexes = adjacency
        .iter()
        .enumerate()
        .filter_map(|(node_index, edges)| (edges.len() == 1).then_some(node_index))
        .collect::<Vec<_>>();
    if endpoint_node_indexes.is_empty() {
        return;
    }

    // Only buckets next to a dead end are ever looked up, so only the track in
    // those is indexed: a small part of a country network.
    let mut segments_by_bucket = HashMap::<(i32, i32), Vec<(u32, u32)>>::new();
    for endpoint_node in &endpoint_node_indexes {
        for bucket in neighbouring_buckets(nodes[*endpoint_node]) {
            segments_by_bucket.entry(bucket).or_default();
        }
    }
    for (from_node, edges) in adjacency.iter().enumerate() {
        for edge in edges {
            let from_index = graph_index(from_node);
            if from_index >= edge.target {
                continue;
            }
            for bucket in segment_bucket_keys(nodes[from_node], nodes[edge.target as usize]) {
                if let Some(segments) = segments_by_bucket.get_mut(&bucket) {
                    segments.push((from_index, edge.target));
                }
            }
        }
    }

    let mut stitched_pairs = HashSet::<(usize, usize)>::new();
    let mut checked_segments = HashSet::<(u32, u32)>::new();

    for endpoint_node in endpoint_node_indexes {
        let endpoint = nodes[endpoint_node];
        checked_segments.clear();
        for bucket in neighbouring_buckets(endpoint) {
            for segment in &segments_by_bucket[&bucket] {
                if !checked_segments.insert(*segment) {
                    continue;
                }
                let (from_node, to_node) = (segment.0 as usize, segment.1 as usize);
                if components[endpoint_node] == components[from_node]
                    || endpoint_node == from_node
                    || endpoint_node == to_node
                {
                    continue;
                }

                let (from, to) = (nodes[from_node], nodes[to_node]);
                let Some((distance_meters, segment_fraction)) = closest_endpoint_to_segment(
                    (0.0, 0.0),
                    project_to_local_meters(from, endpoint),
                    project_to_local_meters(to, endpoint),
                ) else {
                    continue;
                };
                if distance_meters > ENDPOINT_TO_SEGMENT_STITCH_TOLERANCE_METERS {
                    continue;
                }

                let stitch_point = interpolate_geo(from, to, segment_fraction);
                let stitch_node =
                    get_or_insert_exact_node(stitch_point, nodes, adjacency, node_index_by_key);
                for node_index in [endpoint_node, from_node, to_node] {
                    let stitched_pair = if node_index < stitch_node {
                        (node_index, stitch_node)
                    } else {
                        (stitch_node, node_index)
                    };
                    if stitched_pairs.insert(stitched_pair) {
                        add_undirected_edge(
                            adjacency,
                            node_index,
                            stitch_node,
                            nodes[node_index],
                            stitch_point,
                        );
                    }
                }
            }
        }
    }
}

/// The bucket of `point` and the eight around it, in lookup order.
fn neighbouring_buckets(point: GeoPoint) -> impl Iterator<Item = (i32, i32)> {
    let (lat, lon) = quantize_bucket_key(point);
    (lat - 1..=lat + 1)
        .flat_map(move |lat_bucket| (lon - 1..=lon + 1).map(move |lon| (lat_bucket, lon)))
}

fn segment_bucket_keys(from: GeoPoint, to: GeoPoint) -> Vec<(i32, i32)> {
    let from_bucket = quantize_bucket_key(from);
    let to_bucket = quantize_bucket_key(to);
    let min_lat = from_bucket.0.min(to_bucket.0) - 1;
    let max_lat = from_bucket.0.max(to_bucket.0) + 1;
    let min_lon = from_bucket.1.min(to_bucket.1) - 1;
    let max_lon = from_bucket.1.max(to_bucket.1) + 1;
    let mut buckets = Vec::new();
    for lat_bucket in min_lat..=max_lat {
        for lon_bucket in min_lon..=max_lon {
            buckets.push((lat_bucket, lon_bucket));
        }
    }
    buckets
}

fn closest_endpoint_to_segment(
    point: (f64, f64),
    segment_from: (f64, f64),
    segment_to: (f64, f64),
) -> Option<(f64, f64)> {
    let segment = (segment_to.0 - segment_from.0, segment_to.1 - segment_from.1);
    let segment_len2 = dot_2d(segment, segment);
    if segment_len2 <= f64::EPSILON {
        return None;
    }
    let point_delta = (point.0 - segment_from.0, point.1 - segment_from.1);
    let fraction = (dot_2d(point_delta, segment) / segment_len2).clamp(0.0, 1.0);
    let closest = (
        segment_from.0 + segment.0 * fraction,
        segment_from.1 + segment.1 * fraction,
    );
    let distance = ((point.0 - closest.0).powi(2) + (point.1 - closest.1).powi(2)).sqrt();
    Some((distance, fraction))
}

fn project_to_local_meters(point: GeoPoint, origin: GeoPoint) -> (f64, f64) {
    let meters_per_lat_degree = 111_320.0;
    let lon_scale = origin.lat().to_radians().cos().abs().max(0.1);
    (
        (point.lon() - origin.lon()) * meters_per_lat_degree * lon_scale,
        (point.lat() - origin.lat()) * meters_per_lat_degree,
    )
}

fn dot_2d(left: (f64, f64), right: (f64, f64)) -> f64 {
    left.0 * right.0 + left.1 * right.1
}

fn interpolate_geo(from: GeoPoint, to: GeoPoint, fraction: f64) -> GeoPoint {
    derived_point(
        from.lat() + (to.lat() - from.lat()) * fraction,
        from.lon() + (to.lon() - from.lon()) * fraction,
    )
}

fn add_component_stitch_edges(
    nodes: &[GeoPoint],
    adjacency: &mut [Vec<GraphEdge>],
    endpoint_node_indexes: &[u32],
) {
    let mut is_endpoint = vec![false; nodes.len()];
    for endpoint_index in endpoint_node_indexes {
        is_endpoint[*endpoint_index as usize] = true;
    }
    let components = connected_components(adjacency);
    let node_buckets = NodeBuckets::new(nodes);

    let mut stitched_pairs = HashSet::<(usize, usize)>::new();
    for (node_index, point) in nodes.iter().enumerate() {
        for bucket in neighbouring_buckets(*point) {
            for candidate_index in node_buckets.get(bucket) {
                let candidate_index = *candidate_index as usize;
                if components[node_index] == components[candidate_index] {
                    continue;
                }
                let distance = haversine_meters(*point, nodes[candidate_index]);
                let tolerance = if is_endpoint[node_index] || is_endpoint[candidate_index] {
                    COMPONENT_ENDPOINT_STITCH_TOLERANCE_METERS
                } else {
                    COMPONENT_MICRO_STITCH_TOLERANCE_METERS
                };
                if distance > tolerance {
                    continue;
                }
                let pair = if node_index < candidate_index {
                    (node_index, candidate_index)
                } else {
                    (candidate_index, node_index)
                };
                if stitched_pairs.insert(pair) {
                    let weight_meters = try_round_u32(distance.max(1.0)).unwrap_or(u32::MAX);
                    add_directed_edge(adjacency, pair.0, pair.1, weight_meters);
                    add_directed_edge(adjacency, pair.1, pair.0, weight_meters);
                }
            }
        }
    }
}

fn get_or_insert_exact_node(
    point: GeoPoint,
    nodes: &mut Vec<GeoPoint>,
    adjacency: &mut Vec<Vec<GraphEdge>>,
    node_index_by_key: &mut HashMap<(i32, i32), u32>,
) -> usize {
    let key = quantize_point_key(point);
    if let Some(index) = node_index_by_key.get(&key) {
        return *index as usize;
    }

    let index = nodes.len();
    nodes.push(point);
    adjacency.push(Vec::new());
    node_index_by_key.insert(key, graph_index(index));
    index
}

/// Converts a scaled coordinate to `i32`, saturating explicitly. Every graph point
/// is validated (`validate_lat_lon`) when loaded, so the scaled values are far
/// inside the `i32` range and the clamp is only a safety net.
fn scaled_to_i32(value: f64) -> i32 {
    value.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
}

fn quantize_point_key(point: GeoPoint) -> (i32, i32) {
    (
        try_round_i32(point.lat() * 100_000.0)
            .unwrap_or_else(|| scaled_to_i32(point.lat() * 100_000.0)),
        try_round_i32(point.lon() * 100_000.0)
            .unwrap_or_else(|| scaled_to_i32(point.lon() * 100_000.0)),
    )
}

fn quantize_bucket_key(point: GeoPoint) -> (i32, i32) {
    (
        scaled_to_i32((point.lat() * NODE_BUCKET_SCALE).floor()),
        scaled_to_i32((point.lon() * NODE_BUCKET_SCALE).floor()),
    )
}

fn bucket_search_radius(target: GeoPoint, max_distance_meters: f64) -> (i32, i32) {
    let meters_per_lat_degree = 111_320.0;
    let lat_radius =
        scaled_to_i32(((max_distance_meters / meters_per_lat_degree) * NODE_BUCKET_SCALE).ceil())
            .saturating_add(1);
    let lon_degree_scale = target.lat().to_radians().cos().abs().max(0.1);
    let meters_per_lon_degree = meters_per_lat_degree * lon_degree_scale;
    let lon_radius =
        scaled_to_i32(((max_distance_meters / meters_per_lon_degree) * NODE_BUCKET_SCALE).ceil())
            .saturating_add(1);
    (lat_radius.max(1), lon_radius.max(1))
}

fn connected_components(adjacency: &[Vec<GraphEdge>]) -> Vec<u32> {
    let mut components = vec![u32::MAX; adjacency.len()];
    let mut next_component = 0u32;
    let mut stack = Vec::<usize>::new();

    for start in 0..adjacency.len() {
        if components[start] != u32::MAX {
            continue;
        }
        components[start] = next_component;
        stack.push(start);
        while let Some(node) = stack.pop() {
            for edge in &adjacency[node] {
                let target = edge.target as usize;
                if components[target] != u32::MAX {
                    continue;
                }
                components[target] = next_component;
                stack.push(target);
            }
        }
        next_component += 1;
    }

    components
}

fn reconstruct_path(previous: &[u32], start: usize, end: usize) -> Vec<usize> {
    let mut path = Vec::<usize>::new();
    let mut current = end;
    path.push(current);
    while current != start {
        if previous[current] == u32::MAX {
            return vec![start, end];
        }
        current = previous[current] as usize;
        path.push(current);
    }
    path.reverse();
    path
}

fn estimate_distance_meters(from: GeoPoint, to: GeoPoint) -> u32 {
    try_round_u32(haversine_meters(from, to)).unwrap_or(u32::MAX)
}

fn polyline_distance_meters(points: &[GeoPoint]) -> u32 {
    points
        .windows(2)
        .map(|window| estimate_distance_meters(window[0], window[1]))
        .sum()
}

fn densify_segment(from: GeoPoint, to: GeoPoint) -> Vec<GeoPoint> {
    let distance = estimate_distance_meters(from, to);
    if distance <= MAX_SEGMENT_LENGTH_WITHOUT_VERTEX_METERS {
        return vec![from, to];
    }

    let steps = ((distance as f64 / MAX_SEGMENT_LENGTH_WITHOUT_VERTEX_METERS as f64).ceil()
        as usize)
        .max(1);
    let mut points = Vec::with_capacity(steps + 1);
    for step in 0..=steps {
        let t = step as f64 / steps as f64;
        points.push(derived_point(
            from.lat() + (to.lat() - from.lat()) * t,
            from.lon() + (to.lon() - from.lon()) * t,
        ));
    }
    points
}

fn filter_local_snap_candidates(
    candidates: Vec<(usize, u32)>,
    slack_meters: u32,
) -> Vec<(usize, u32)> {
    let Some((_, nearest_distance)) = candidates.first() else {
        return candidates;
    };
    let distance_limit = nearest_distance.saturating_add(slack_meters);
    candidates
        .into_iter()
        .filter(|(_, distance)| *distance <= distance_limit)
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rusqlite::Connection;
    use std::fs;

    #[test]
    fn route_polyline_uses_active_lines_only() {
        let path = write_test_geojson(
            r#"{
  "type": "FeatureCollection",
  "features": [
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE"},
      "geometry": {
        "type": "LineString",
        "coordinates": [[2.0, 48.0], [3.0, 48.0], [4.0, 48.0]]
      }
    },
    {
      "type": "Feature",
      "properties": {"mnemo": "FERME"},
      "geometry": {
        "type": "LineString",
        "coordinates": [[2.0, 49.0], [4.0, 49.0]]
      }
    }
  ]
}"#,
        )
        .expect("geojson should be created");
        let network =
            RailGeometryNetwork::load_sncf_rfn_geojson(&path).expect("network should parse");

        let route = network
            .route_polyline(
                crate::test_util::point(48.0, 2.0),
                crate::test_util::point(48.0, 4.0),
            )
            .expect("route should exist");
        assert!(route.len() >= 3);
        assert!(route.iter().any(|point| (point.lon() - 3.0).abs() < 0.0001));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn nearby_segment_endpoints_are_merged_into_one_graph_node() {
        let path = write_test_geojson(
            r#"{
  "type": "FeatureCollection",
  "features": [
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE"},
      "geometry": {
        "type": "LineString",
        "coordinates": [[2.0, 48.0], [3.0, 48.0]]
      }
    },
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE"},
      "geometry": {
        "type": "LineString",
        "coordinates": [[3.0007, 48.0002], [4.0, 48.0]]
      }
    }
  ]
}"#,
        )
        .expect("geojson should be created");
        let network =
            RailGeometryNetwork::load_sncf_rfn_geojson(&path).expect("network should parse");

        let route = network
            .route_polyline(
                crate::test_util::point(48.0, 2.0),
                crate::test_util::point(48.0, 4.0),
            )
            .expect("route should exist through merged node");
        assert!(route.len() >= 3);

        let _ = fs::remove_file(path);
    }

    #[test]
    fn route_polyline_tries_multiple_snap_candidates() {
        let path = write_test_geojson(
            r#"{
  "type": "FeatureCollection",
  "features": [
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE"},
      "geometry": {
        "type": "LineString",
        "coordinates": [[2.0000, 48.0000], [2.0100, 48.0000], [2.0200, 48.0000], [2.0300, 48.0000]]
      }
    },
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE"},
      "geometry": {
        "type": "LineString",
        "coordinates": [[2.02974, 48.0000], [2.02976, 48.0000]]
      }
    }
  ]
}"#,
        )
        .expect("geojson should be created");
        let network =
            RailGeometryNetwork::load_sncf_rfn_geojson(&path).expect("network should parse");

        let route = network
            .route_polyline(
                crate::test_util::point(48.0000, 2.0001),
                crate::test_util::point(48.0000, 2.02975),
            )
            .expect("route should use reachable snap candidates");

        assert!(route.len() >= 3);
        assert!(
            route
                .iter()
                .any(|point| (point.lon() - 2.02).abs() < 0.0002)
        );

        let _ = fs::remove_file(path);
    }

    #[test]
    fn endpoint_stitching_connects_orleans_style_rfn_gap() {
        let path = write_test_geojson(
            r#"{
  "type": "FeatureCollection",
  "features": [
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE", "code_ligne": "569301"},
      "geometry": {
        "type": "LineString",
        "coordinates": [
          [1.904759701091869, 47.90815419278686],
          [1.905069390420707, 47.9105538218331],
          [1.905275976552944, 47.91287325882416],
          [1.911575763677136, 47.914670237997065]
        ]
      }
    },
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE", "code_ligne": "590000"},
      "geometry": {
        "type": "LineString",
        "coordinates": [
          [1.911902813190106, 47.9144978354483],
          [1.947676804944898, 47.8200280941227]
        ]
      }
    }
  ]
}"#,
        )
        .expect("geojson should be created");
        let network =
            RailGeometryNetwork::load_sncf_rfn_geojson(&path).expect("network should parse");

        let route = network
            .route_polyline(
                crate::test_util::point(47.907891, 1.904242),
                crate::test_util::point(47.819215, 1.947581),
            )
            .expect("route should cross stitched RFN endpoint gap");

        assert!(route.len() >= 4);
        assert!(route.iter().any(|point| {
            (point.lat() - 47.914670237997065).abs() < 0.0001
                && (point.lon() - 1.911575763677136).abs() < 0.0001
        }));
        assert!(route.iter().any(|point| {
            (point.lat() - 47.9144978354483).abs() < 0.0001
                && (point.lon() - 1.911902813190106).abs() < 0.0001
        }));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn component_stitching_connects_small_interior_gap() {
        let path = write_test_geojson(
            r#"{
  "type": "FeatureCollection",
  "features": [
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE", "code_ligne": "500000"},
      "geometry": {
        "type": "LineString",
        "coordinates": [
          [0.00000, 48.00000],
          [0.00100, 48.00000],
          [0.00200, 48.00000]
        ]
      }
    },
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE", "code_ligne": "530000"},
      "geometry": {
        "type": "LineString",
        "coordinates": [
          [0.00155, 48.00002],
          [0.00255, 48.00002],
          [0.00355, 48.00002]
        ]
      }
    }
  ]
}"#,
        )
        .expect("geojson should be created");
        let network =
            RailGeometryNetwork::load_sncf_rfn_geojson(&path).expect("network should parse");

        let route = network
            .route_polyline(
                crate::test_util::point(48.0, 0.0),
                crate::test_util::point(48.00002, 0.00355),
            )
            .expect("route should cross small interior topology gap");

        assert!(route.len() >= 4);

        let _ = fs::remove_file(path);
    }

    #[test]
    fn component_stitching_connects_endpoint_to_nearby_line() {
        let path = write_test_geojson(
            r#"{
  "type": "FeatureCollection",
  "features": [
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE", "code_ligne": "430000"},
      "geometry": {
        "type": "LineString",
        "coordinates": [
          [0.00000, 48.00000],
          [0.00100, 48.00000]
        ]
      }
    },
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE", "code_ligne": "395000"},
      "geometry": {
        "type": "LineString",
        "coordinates": [
          [0.00190, 48.00015],
          [0.00290, 48.00015]
        ]
      }
    }
  ]
}"#,
        )
        .expect("geojson should be created");
        let network =
            RailGeometryNetwork::load_sncf_rfn_geojson(&path).expect("network should parse");

        let route = network
            .route_polyline(
                crate::test_util::point(48.0, 0.0),
                crate::test_util::point(48.00015, 0.00290),
            )
            .expect("route should cross endpoint-to-line topology gap");

        assert!(route.len() >= 3);

        let _ = fs::remove_file(path);
    }

    #[test]
    fn endpoint_to_segment_stitching_does_not_connect_arbitrary_crossings() {
        let path = write_test_geojson(
            r#"{
  "type": "FeatureCollection",
  "features": [
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE", "code_ligne": "100000"},
      "geometry": {
        "type": "LineString",
        "coordinates": [[2.0000, 48.0000], [2.0200, 48.0000]]
      }
    },
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE", "code_ligne": "200000"},
      "geometry": {
        "type": "LineString",
        "coordinates": [[2.0100, 47.9900], [2.0100, 48.0100]]
      }
    }
  ]
}"#,
        )
        .expect("geojson should be created");
        let network =
            RailGeometryNetwork::load_sncf_rfn_geojson(&path).expect("network should parse");

        assert!(
            network
                .route_polyline(
                    crate::test_util::point(48.0, 2.0),
                    crate::test_util::point(48.01, 2.01),
                )
                .is_none()
        );

        let _ = fs::remove_file(path);
    }

    #[test]
    fn endpoint_to_segment_stitching_connects_endpoint_to_crossing_line() {
        let path = write_test_geojson(
            r#"{
  "type": "FeatureCollection",
  "features": [
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE", "code_ligne": "300000"},
      "geometry": {
        "type": "LineString",
        "coordinates": [[2.0000, 48.0000], [2.0100, 48.0000]]
      }
    },
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE", "code_ligne": "400000"},
      "geometry": {
        "type": "LineString",
        "coordinates": [[2.0101, 47.9950], [2.0101, 48.0050]]
      }
    }
  ]
}"#,
        )
        .expect("geojson should be created");
        let network =
            RailGeometryNetwork::load_sncf_rfn_geojson(&path).expect("network should parse");

        let route = network
            .route_polyline(
                crate::test_util::point(48.0, 2.0),
                crate::test_util::point(48.005, 2.0101),
            )
            .expect("route should cross stitched endpoint-to-line gap");

        assert!(route.len() >= 4);

        let _ = fs::remove_file(path);
    }

    #[test]
    fn topology_diagnostics_explain_disconnected_authority_candidates() {
        let path = write_test_geojson(
            r#"{
  "type": "FeatureCollection",
  "features": [
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE", "code_ligne": "500000"},
      "geometry": {
        "type": "LineString",
        "coordinates": [[2.0000, 48.0000], [2.0100, 48.0000]]
      }
    },
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE", "code_ligne": "600000"},
      "geometry": {
        "type": "LineString",
        "coordinates": [[2.1000, 48.0000], [2.1100, 48.0000]]
      }
    }
  ]
}"#,
        )
        .expect("geojson should be created");
        let network =
            RailGeometryNetwork::load_sncf_rfn_geojson(&path).expect("network should parse");

        let diagnostics = network.route_topology_diagnostics(
            crate::test_util::point(48.0, 2.0),
            crate::test_util::point(48.0, 2.11),
            20_000,
        );

        assert!(diagnostics.local_start_candidate_count > 0);
        assert!(diagnostics.local_end_candidate_count > 0);
        assert!(
            diagnostics.expanded_start_candidate_count >= diagnostics.local_start_candidate_count
        );
        assert!(diagnostics.expanded_end_candidate_count >= diagnostics.local_end_candidate_count);
        assert!(!diagnostics.nearest_candidates_same_component);
        assert!(!diagnostics.bounded_route_found);
        assert_ne!(
            diagnostics.nearest_start_component_id,
            diagnostics.nearest_end_component_id
        );

        let _ = fs::remove_file(path);
    }

    #[test]
    fn geofabrik_gpkg_loader_keeps_rail_and_drops_tram() {
        let path = write_test_gpkg().expect("gpkg should be created");
        let network =
            RailGeometryNetwork::load_geofabrik_railways_gpkg(&path).expect("network should parse");

        let route = network
            .route_polyline(
                crate::test_util::point(48.0, 2.0),
                crate::test_util::point(48.0, 4.0),
            )
            .expect("rail route should be present");

        assert!(route.len() >= 2);
        assert!(
            network
                .route_polyline(
                    crate::test_util::point(49.0, 2.0),
                    crate::test_util::point(49.0, 3.0),
                )
                .is_none()
        );

        let _ = fs::remove_file(path);
    }

    #[test]
    fn zipped_gpkg_is_read_once_into_a_railway_sidecar_and_not_kept_extracted() {
        let gpkg = write_test_gpkg().expect("gpkg should be created");
        let zip_path =
            crate::test_util::unique_temp_path("aetrain-rail-zip").with_extension("gpkg.zip");
        {
            let mut writer = zip::ZipWriter::new(File::create(&zip_path).expect("zip file"));
            writer
                .start_file(
                    "region-latest-free.gpkg",
                    zip::write::SimpleFileOptions::default(),
                )
                .expect("zip member");
            writer
                .write_all(&fs::read(&gpkg).expect("gpkg bytes"))
                .expect("zip write");
            writer.finish().expect("zip finish");
        }
        let extracted = zip_path.with_extension("");
        let sidecar = railway_sidecar_path(&zip_path);

        let first = read_geofabrik_railway_polylines(&zip_path).expect("first read");
        assert!(sidecar.exists(), "the railway sidecar is written");
        assert!(!extracted.exists(), "the full extract is not kept");
        assert_eq!(first.0.len(), 1, "only the rail line, not the tram");

        // A leftover full extract from an older build is reclaimed on the
        // next read, which is served from the sidecar.
        fs::copy(&gpkg, &extracted).expect("leftover extract");
        let second = read_geofabrik_railway_polylines(&zip_path).expect("second read");
        assert_eq!(second, first);
        assert!(!extracted.exists(), "a leftover extract is removed");

        // A failed cleanup must not look like a successful cache hit.
        fs::create_dir(&extracted).expect("block leftover file removal");
        let error = read_geofabrik_railway_polylines(&zip_path).unwrap_err();
        fs::remove_dir(&extracted).expect("remove blocker");
        assert!(error.to_string().contains("failed to remove cache file"));

        // A corrupt sidecar is rebuilt from the zip.
        fs::write(&sidecar, b"not a sidecar").expect("corrupt sidecar");
        let third = read_geofabrik_railway_polylines(&zip_path).expect("third read");
        assert_eq!(third, first);

        for path in [gpkg, zip_path, sidecar] {
            let _ = fs::remove_file(path);
        }
    }

    #[test]
    fn rail_extracts_load_the_same_tracks_as_the_upstream_files() {
        let gpkg = write_test_gpkg().expect("gpkg should be created");
        let pbf = crate::test_util::unique_temp_path("aetrain-extract").with_extension("osm.pbf");
        crate::osm_pbf::test_pbf::write_test_pbf(
            &pbf,
            &[(1, 47.2, 7.1), (2, 47.25, 7.2), (3, 47.3, 7.3)],
            &[crate::osm_pbf::test_pbf::TestWay {
                id: 1,
                refs: &[1, 2, 3],
                tags: &[("railway", "construction"), ("construction", "rail")],
            }],
        );
        for upstream in [&gpkg, &pbf] {
            let extract = crate::test_util::unique_temp_path("aetrain-extract")
                .with_added_extension("rail.bin.gz");
            assert_eq!(write_rail_extract(upstream, &extract).expect("extract"), 1);
            if upstream == &gpkg {
                assert_eq!(
                    read_geofabrik_railway_polylines(&extract).unwrap(),
                    read_geofabrik_railway_polylines(upstream).unwrap()
                );
            } else {
                assert_eq!(
                    read_out_of_service_polylines(&extract).unwrap(),
                    read_out_of_service_polylines(upstream).unwrap()
                );
            }
            fs::write(&extract, b"truncated").unwrap();
            assert!(read_geofabrik_railway_polylines(&extract).is_err());
            fs::remove_file(extract).unwrap();
        }
        fs::remove_file(gpkg).unwrap();
        fs::remove_file(pbf).unwrap();
    }

    #[test]
    fn geofabrik_fclass_filter_keeps_heavy_rail_and_rack_only() {
        for kept in ["rail", "narrow_gauge", "rack"] {
            assert!(geofabrik_fclass_is_supported_railway(kept), "{kept}");
        }
        for dropped in [
            "tram",
            "subway",
            "light_rail",
            "monorail",
            "miniature_railway",
            "funicular",
            "",
        ] {
            assert!(!geofabrik_fclass_is_supported_railway(dropped), "{dropped}");
        }
    }

    #[test]
    fn geofabrik_gpkg_loader_routes_across_rack_sections() {
        // An adhesion line whose middle section is a rack railway (Brünig-style).
        let path = write_test_gpkg().expect("gpkg should be created");
        let connection = Connection::open(&path).expect("gpkg should open");
        for (osm_id, code, fclass, points) in [
            (10i64, 6106i64, "narrow_gauge", [(7.0, 46.0), (7.05, 46.0)]),
            (11, 6109, "rack", [(7.05, 46.0), (7.10, 46.0)]),
            (12, 6106, "narrow_gauge", [(7.10, 46.0), (7.15, 46.0)]),
        ] {
            connection
                .execute(
                    "INSERT INTO gis_osm_railways_free (osm_id, code, fclass, geom) VALUES (?1, ?2, ?3, ?4)",
                    (osm_id, code, fclass, encode_gpkg_linestring(&points)),
                )
                .expect("row should insert");
        }
        drop(connection);
        let network =
            RailGeometryNetwork::load_geofabrik_railways_gpkg(&path).expect("network should parse");

        let route = network
            .route_polyline(
                crate::test_util::point(46.0, 7.0),
                crate::test_util::point(46.0, 7.15),
            )
            .expect("route should cross the rack section");
        let length = polyline_distance_meters(&route);
        assert!((11_000..12_500).contains(&length), "length={length}");

        let _ = fs::remove_file(path);
    }

    #[test]
    fn geofabrik_gpkg_layers_keep_light_rail_out_of_the_main_network() {
        // Hamburg S-Bahn style: `rail` track to Blankenese, then `light_rail`
        // to Wedel, plus a tram line that no layer may use.
        let path = write_test_gpkg().expect("gpkg should be created");
        let connection = Connection::open(&path).expect("gpkg should open");
        for (osm_id, code, fclass, points) in [
            (20i64, 6101i64, "rail", [(9.80, 53.58), (9.76, 53.58)]),
            (21, 6103, "light_rail", [(9.76, 53.58), (9.70, 53.58)]),
            (22, 6104, "tram", [(9.70, 53.58), (9.65, 53.58)]),
        ] {
            connection
                .execute(
                    "INSERT INTO gis_osm_railways_free (osm_id, code, fclass, geom) VALUES (?1, ?2, ?3, ?4)",
                    (osm_id, code, fclass, encode_gpkg_linestring(&points)),
                )
                .expect("row should insert");
        }
        drop(connection);
        let layers = RailGeometryNetwork::load_geofabrik_railways_gpkg_layers(&path)
            .expect("layers should parse");
        let rissen = crate::test_util::point(53.58, 9.76);
        let wedel = crate::test_util::point(53.58, 9.70);
        let tram_end = crate::test_util::point(53.58, 9.65);

        // The main network is unchanged: no route onto light-rail track.
        let main_route = layers.railways.route_polyline(rissen, wedel);
        assert!(main_route.is_none_or(|route| {
            route
                .iter()
                .all(|point| point.lon() > 9.75 || point.lon() < 9.70)
        }));
        let light_rail = layers.light_rail.expect("light-rail layer");
        let route = light_rail
            .route_polyline(rissen, wedel)
            .expect("light-rail layer routes Rissen-Wedel");
        assert!((3_500..4_500).contains(&polyline_distance_meters(&route)));
        // Tram track is in neither layer.
        assert!(
            light_rail
                .nearest_nodes_with_distance(tram_end, 1_000, 1)
                .is_empty()
        );
        assert!(
            !geofabrik_fclass_is_light_rail_tagged_track("tram")
                && !geofabrik_fclass_is_light_rail_tagged_track("subway")
                && !geofabrik_fclass_is_light_rail_tagged_track("rail")
        );

        let _ = fs::remove_file(path);
    }

    #[test]
    fn merge_reuses_existing_network_topology() {
        let left = RailGeometryNetwork::load_sncf_rfn_geojson(
            &write_test_geojson(
                r#"{
  "type": "FeatureCollection",
  "features": [
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE"},
      "geometry": {
        "type": "LineString",
        "coordinates": [[2.0000, 48.0000], [2.0100, 48.0000], [2.0200, 48.0000]]
      }
    }
  ]
}"#,
            )
            .expect("left geojson should be created"),
        )
        .expect("left network should parse");
        let right = RailGeometryNetwork::load_sncf_rfn_geojson(
            &write_test_geojson(
                r#"{
  "type": "FeatureCollection",
  "features": [
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE"},
      "geometry": {
        "type": "LineString",
        "coordinates": [[2.0207, 48.0002], [2.0300, 48.0000], [2.0400, 48.0000]]
      }
    }
  ]
}"#,
            )
            .expect("right geojson should be created"),
        )
        .expect("right network should parse");
        let merged = RailGeometryNetwork::merge(&[&left, &right]);

        let route = merged
            .route_polyline(
                crate::test_util::point(48.0, 2.0000),
                crate::test_util::point(48.0, 2.0400),
            )
            .expect("merged route should cross source boundary");

        assert!(route.len() >= 4);
        assert!(
            route
                .iter()
                .any(|point| (point.lon() - 2.0200).abs() < 0.0002)
        );
        assert!(
            route
                .iter()
                .any(|point| (point.lon() - 2.0300).abs() < 0.0002)
        );
    }

    #[test]
    fn rail_network_artifact_round_trips_routing_topology() {
        let path = write_test_geojson(
            r#"{
  "type": "FeatureCollection",
  "features": [
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE"},
      "geometry": {
        "type": "LineString",
        "coordinates": [[2.0000, 48.0000], [2.0100, 48.0000], [2.0200, 48.0000]]
      }
    }
  ]
}"#,
        )
        .expect("geojson should be created");
        let network =
            RailGeometryNetwork::load_sncf_rfn_geojson(&path).expect("network should parse");

        let artifact = network
            .to_artifact("test-rfn", Some("sha256".to_string()))
            .expect("artifact should build");
        let restored = RailGeometryNetwork::from_artifact(artifact).expect("artifact should load");
        let route = restored
            .route_polyline(
                crate::test_util::point(48.0, 2.0),
                crate::test_util::point(48.0, 2.02),
            )
            .expect("restored network should route");

        assert!(route.len() >= 3);
        assert!(
            route
                .iter()
                .any(|point| (point.lon() - 2.0100).abs() < 0.0002)
        );

        let _ = fs::remove_file(path);
    }

    #[test]
    fn nearest_node_lookup_searches_multiple_spatial_buckets() {
        let path = write_test_geojson(
            r#"{
  "type": "FeatureCollection",
  "features": [
    {
      "type": "Feature",
      "properties": {"mnemo": "EXPLOITE"},
      "geometry": {
        "type": "LineString",
        "coordinates": [[7.0000, 46.0000], [7.0100, 46.0000]]
      }
    }
  ]
}"#,
        )
        .expect("geojson should be created");
        let network =
            RailGeometryNetwork::load_sncf_rfn_geojson(&path).expect("network should parse");

        let candidates =
            network.nearest_nodes_with_distance(crate::test_util::point(46.0350, 7.0050), 5_000, 4);

        assert!(!candidates.is_empty());
        assert!(candidates.iter().all(|(_, distance)| *distance <= 5_000));

        let _ = fs::remove_file(path);
    }

    fn write_test_geojson(contents: &str) -> Result<std::path::PathBuf> {
        let path = crate::test_util::unique_temp_path("aetrain-rfn-test").with_extension("geojson");
        fs::write(&path, contents)
            .with_context(|| format!("failed to write {}", path.display()))?;
        Ok(path)
    }

    pub(crate) fn write_test_gpkg() -> Result<std::path::PathBuf> {
        let path = crate::test_util::unique_temp_path("aetrain-rail-test").with_extension("gpkg");
        let connection = Connection::open(&path)
            .with_context(|| format!("failed to create {}", path.display()))?;
        connection.execute_batch(
            "CREATE TABLE gpkg_contents (
                table_name TEXT NOT NULL PRIMARY KEY,
                data_type TEXT NOT NULL,
                identifier TEXT UNIQUE,
                description TEXT DEFAULT '',
                last_change DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
                min_x DOUBLE,
                min_y DOUBLE,
                max_x DOUBLE,
                max_y DOUBLE,
                srs_id INTEGER
            );
            CREATE TABLE gis_osm_railways_free (
                osm_id INTEGER,
                code INTEGER,
                fclass TEXT,
                name TEXT,
                ref TEXT,
                type TEXT,
                service TEXT,
                bridge TEXT,
                tunnel TEXT,
                geom BLOB
            );",
        )?;
        connection.execute(
            "INSERT INTO gpkg_contents (table_name, data_type, identifier, srs_id) VALUES (?1, 'features', ?1, 4326)",
            ("gis_osm_railways_free",),
        )?;
        connection.execute(
            "INSERT INTO gis_osm_railways_free (osm_id, code, fclass, geom) VALUES (?1, ?2, ?3, ?4)",
            (
                1i64,
                6101i64,
                "rail",
                encode_gpkg_linestring(&[(2.0, 48.0), (3.0, 48.0), (4.0, 48.0)]),
            ),
        )?;
        connection.execute(
            "INSERT INTO gis_osm_railways_free (osm_id, code, fclass, geom) VALUES (?1, ?2, ?3, ?4)",
            (
                2i64,
                6102i64,
                "tram",
                encode_gpkg_linestring(&[(2.0, 49.0), (3.0, 49.0)]),
            ),
        )?;
        Ok(path)
    }

    fn encode_gpkg_linestring(points: &[(f64, f64)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GP");
        bytes.push(0);
        bytes.push(1);
        bytes.extend_from_slice(&4326i32.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&(points.len() as u32).to_le_bytes());
        for (lon, lat) in points {
            bytes.extend_from_slice(&lon.to_le_bytes());
            bytes.extend_from_slice(&lat.to_le_bytes());
        }
        bytes
    }
}

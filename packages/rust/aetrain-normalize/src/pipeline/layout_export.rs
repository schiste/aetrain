//! Versioned dataset layout for the web runtime.
//!
//! Takes a flat web-debug dataset directory (the output of
//! `--sync-web-debug`) and produces an immutable, versioned tree:
//!
//! ```text
//! <out>/datasets/current.json            small mutable pointer
//! <out>/datasets/<dataset_version>/
//!     manifest.json                      every artifact: size + sha256
//!     meta.json, boot.json, ...          runtime artifacts
//!     edge-geometries.manifest.json      spatial tile index (bbox + LODs)
//!     edge-geometries/z<z>-x<x>-y<y>.l<lod>.json
//! ```
//!
//! Edge geometry is re-chunked into quadtree tiles (by edge midpoint, sized
//! towards `TILE_TARGET_BYTES`) and every tile is emitted at several levels of
//! detail (Douglas-Peucker with tolerances matched to map zoom bands). A
//! compact columnar `boot.json` replaces `cities.json` + `edges.json` on the
//! critical path.

use super::*;

/// Target serialized size of a full-detail (LOD 0) tile.
pub(super) const TILE_TARGET_BYTES: usize = 2 * 1024 * 1024;
/// Deepest quadtree level. Cells at this depth are ~0.02 degrees wide, so a
/// tile only stops splitting here when a single edge dominates it.
pub(super) const TILE_MAX_DEPTH: u32 = 12;
/// Resolution used to key edges to cells; must be >= `TILE_MAX_DEPTH`.
const TILE_KEY_DEPTH: u32 = 16;

/// LOD table: level, Douglas-Peucker tolerance in meters, and the lowest map
/// zoom the level is intended for (the level is used for `zoom >= min_zoom`).
/// Tolerances are ~1 screen pixel at the band's lowest zoom (Web Mercator,
/// 256 px tiles, ~48N): z9 ~ 120 m/px, z6.5 ~ 800 m/px.
pub(super) const LOD_LEVELS: [LodSpec; 3] = [
    LodSpec {
        level: 0,
        tolerance_m: 0.0,
        min_zoom: 9.0,
    },
    LodSpec {
        level: 1,
        tolerance_m: 120.0,
        min_zoom: 6.5,
    },
    LodSpec {
        level: 2,
        tolerance_m: 800.0,
        min_zoom: 0.0,
    },
];

#[derive(Clone, Copy, Debug)]
pub(super) struct LodSpec {
    pub(super) level: u8,
    pub(super) tolerance_m: f64,
    pub(super) min_zoom: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DatasetBoundingBox {
    pub west: f64,
    pub south: f64,
    pub east: f64,
    pub north: f64,
}

#[derive(Clone, Debug, Serialize)]
struct LayoutLodEntry {
    level: u8,
    file: String,
    bytes: usize,
    point_count: usize,
}

#[derive(Clone, Debug, Serialize)]
struct LayoutTileId {
    z: u32,
    x: u32,
    y: u32,
}

#[derive(Clone, Debug, Serialize)]
struct LayoutChunkEntry {
    /// Full-detail (LOD 0) file; mirrors the legacy chunk `file` field.
    file: String,
    geometry_count: usize,
    bbox: DatasetBoundingBox,
    tile: LayoutTileId,
    lods: Vec<LayoutLodEntry>,
}

#[derive(Clone, Debug, Serialize)]
struct LayoutLodDescriptor {
    level: u8,
    tolerance_m: f64,
    min_zoom: f64,
}

#[derive(Clone, Debug, Serialize)]
struct LayoutGeometryManifest {
    version: u8,
    format: &'static str,
    total_geometry_count: usize,
    chunk_target_bytes: usize,
    bbox: Option<DatasetBoundingBox>,
    lods: Vec<LayoutLodDescriptor>,
    chunks: Vec<LayoutChunkEntry>,
}

/// One edge geometry reduced to what the web runtime needs (no provenance).
#[derive(Clone, Debug)]
struct TileGeometry {
    from_city_id: String,
    to_city_id: String,
    source: &'static str,
    points: Vec<PolylinePointE5>,
}

#[derive(Serialize)]
struct TileFile<'a> {
    version: u8,
    encoding: &'static str,
    cities: &'a [String],
    sources: &'a [&'static str],
    /// `[from_idx, to_idx, source_idx, lat0, lon0, dlat1, dlon1, ...]`
    geometries: &'a [Vec<i64>],
}

/// Summary of one layout build, printed by the CLI.
#[derive(Clone, Debug, Serialize)]
pub struct DatasetLayoutSummary {
    pub dataset_version: String,
    pub dataset_dir: PathBuf,
    pub current_json: PathBuf,
    pub artifact_count: usize,
    pub total_bytes: u64,
    pub tile_count: usize,
    pub geometry_count: usize,
    pub manifest_sha256: String,
}

/// Tunables for [`build_dataset_layout_with`].
#[derive(Clone, Debug)]
pub struct LayoutOptions {
    pub preview_tracks: Option<PathBuf>,
    /// Target serialized size of a full-detail geometry tile.
    pub tile_target_bytes: usize,
    /// Omit the full `cities.json` / `edges.json` records; the boot artifact
    /// already carries what the runtime needs. Used for the small test fixture.
    pub boot_only: bool,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            preview_tracks: None,
            tile_target_bytes: TILE_TARGET_BYTES,
            boot_only: false,
        }
    }
}

/// Build the versioned dataset layout from a flat web-debug dataset.
pub fn build_dataset_layout(flat_dir: &Path, out_root: &Path) -> Result<DatasetLayoutSummary> {
    build_dataset_layout_with(flat_dir, out_root, &LayoutOptions::default())
}

/// [`build_dataset_layout`] with explicit options.
pub fn build_dataset_layout_with(
    flat_dir: &Path,
    out_root: &Path,
    options: &LayoutOptions,
) -> Result<DatasetLayoutSummary> {
    let meta_path = flat_dir.join("meta.json");
    let mut meta: serde_json::Value = read_json(&meta_path)?;
    let dataset_version = meta
        .get("dataset_version")
        .and_then(|value| value.as_str())
        .context("meta.json is missing dataset_version")?
        .to_string();
    let generated_at = meta
        .get("generated_at")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string();
    validate_dataset_version(&dataset_version)?;

    let datasets_dir = out_root.join("datasets");
    let dataset_dir = datasets_dir.join(&dataset_version);
    recreate_dir(&dataset_dir)?;

    // 1. Copy / compact everything except geometry (re-tiled below) and meta
    //    (rewritten with the boot pointer).
    copy_layout_artifacts(flat_dir, &dataset_dir, options.boot_only)?;

    // 2. Boot artifact.
    let boot = build_boot_artifact(flat_dir, &dataset_version)?;
    write_json_compact(&dataset_dir.join("boot.json"), &boot)?;

    // 3. Tiled, LOD'd edge geometry.
    let mut edge_geometries = read_canonical_edge_geometries(flat_dir)?;
    if let Some(config) = &options.preview_tracks {
        preview_tracks::match_tracks(config, flat_dir, &mut edge_geometries)?;
    }
    let (tile_count, geometry_count) =
        export_tiled_edge_geometries(&dataset_dir, &edge_geometries, options.tile_target_bytes)?;

    // 4. meta.json with layout pointers.
    if let Some(object) = meta.as_object_mut() {
        object.insert("boot_artifact_path".into(), "boot.json".into());
        object.insert("dataset_layout_version".into(), 1.into());
        object.insert(
            "route_geometry_artifact_path".into(),
            "edge-geometries.manifest.json".into(),
        );
    }
    write_json(&dataset_dir.join("meta.json"), &meta)?;

    // 5. manifest.json (all artifacts, size + sha256) and the current pointer.
    let artifacts = collect_artifact_entries(&dataset_dir)?;
    let total_bytes = artifacts.iter().map(|entry| entry.size).sum::<u64>();
    let manifest = serde_json::json!({
        "schema_version": 1,
        "dataset_version": dataset_version,
        "generated_at": generated_at,
        "artifact_count": artifacts.len(),
        "total_bytes": total_bytes,
        "artifacts": artifacts,
    });
    let manifest_path = dataset_dir.join("manifest.json");
    write_json(&manifest_path, &manifest)?;
    let manifest_sha256 = sha256_hex(&fs::read(&manifest_path)?);

    let current = serde_json::json!({
        "schema_version": 1,
        "dataset_version": dataset_version,
        "base_path": format!("datasets/{dataset_version}/"),
        "generated_at": generated_at,
        "manifest_path": "manifest.json",
        "manifest_sha256": manifest_sha256,
    });
    let current_path = datasets_dir.join("current.json");
    write_json(&current_path, &current)?;

    Ok(DatasetLayoutSummary {
        dataset_version,
        dataset_dir,
        current_json: current_path,
        artifact_count: artifacts.len(),
        total_bytes,
        tile_count,
        geometry_count,
        manifest_sha256,
    })
}

fn validate_dataset_version(version: &str) -> Result<()> {
    if version.is_empty()
        || !version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        bail!("dataset_version {version:?} is not a safe path segment");
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize)]
struct ArtifactEntry {
    path: String,
    size: u64,
    sha256: String,
    content_type: &'static str,
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn content_type_for(path: &str) -> &'static str {
    if path.ends_with(".json") {
        "application/json"
    } else {
        "application/octet-stream"
    }
}

fn collect_artifact_entries(dataset_dir: &Path) -> Result<Vec<ArtifactEntry>> {
    let mut entries = Vec::new();
    collect_artifact_entries_into(dataset_dir, dataset_dir, &mut entries)?;
    entries.retain(|entry| entry.path != "manifest.json");
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(entries)
}

fn collect_artifact_entries_into(
    root: &Path,
    dir: &Path,
    out: &mut Vec<ArtifactEntry>,
) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("failed to read {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            collect_artifact_entries_into(root, &path, out)?;
            continue;
        }
        let relative = path
            .strip_prefix(root)
            .context("artifact outside dataset dir")?
            .to_string_lossy()
            .replace('\\', "/");
        let bytes =
            fs::read(&path).with_context(|| format!("failed to read {}", path.display()))?;
        out.push(ArtifactEntry {
            content_type: content_type_for(&relative),
            size: bytes.len() as u64,
            sha256: sha256_hex(&bytes),
            path: relative,
        });
    }
    Ok(())
}

/// Copy flat artifacts into the versioned dir. Top-level JSON is re-serialized
/// compact (the flat export is pretty-printed); chunk directories are copied
/// verbatim (already compact). Geometry artifacts and meta.json are handled
/// separately.
fn copy_layout_artifacts(flat_dir: &Path, dataset_dir: &Path, boot_only: bool) -> Result<()> {
    const SKIPPED: [&str; 4] = [
        "meta.json",
        "edge-geometries",
        "edge-geometries.manifest.json",
        "boot.json",
    ];
    for entry in
        fs::read_dir(flat_dir).with_context(|| format!("failed to read {}", flat_dir.display()))?
    {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if SKIPPED.contains(&name.as_str()) {
            continue;
        }
        if boot_only
            && matches!(
                name.as_str(),
                "cities.json" | "edges.json" | "city-rail-profiles.json"
            )
        {
            continue;
        }
        let source = entry.path();
        let destination = dataset_dir.join(&name);
        if entry.file_type()?.is_dir() {
            fs::create_dir_all(&destination)?;
            copy_dir_contents(&source, &destination)?;
        } else if name.ends_with(".json") {
            let value: serde_json::Value = read_json(&source)?;
            write_json_compact(&destination, &value)?;
        } else {
            fs::copy(&source, &destination)?;
        }
    }
    Ok(())
}

// --- Boot artifact ----------------------------------------------------------

#[derive(Deserialize)]
struct BootCityIn {
    city_id: String,
    display_name: String,
    country_code: String,
    location: BootPointIn,
    map_location: Option<BootPointIn>,
    population: Option<u64>,
    interest_score: Option<u8>,
    #[serde(default)]
    station_ids: Vec<String>,
    #[serde(default)]
    aliases: Vec<String>,
}

#[derive(Deserialize, Clone, Copy)]
struct BootPointIn {
    lat: f64,
    lon: f64,
}

#[derive(Deserialize)]
struct BootEdgeIn {
    from_city_id: String,
    to_city_id: String,
    duration_min: u32,
    #[serde(default)]
    service_class: Option<String>,
    #[serde(default)]
    change_count_estimate: Option<u8>,
    #[serde(default)]
    night: bool,
    #[serde(default)]
    direct: Option<bool>,
}

#[derive(Serialize)]
struct BootCities {
    count: usize,
    id: Vec<String>,
    name: Vec<String>,
    /// Index into `BootArtifact::countries`.
    country: Vec<u16>,
    lat_e5: Vec<i32>,
    lon_e5: Vec<i32>,
    pop: Vec<Option<u64>>,
    interest: Vec<Option<u8>>,
    station_count: Vec<u32>,
    /// Sparse: `[city_index, [alias, ...]]` for cities that have aliases.
    aliases: Vec<(u32, Vec<String>)>,
}

#[derive(Serialize)]
struct BootEdges {
    count: usize,
    from: Vec<u32>,
    to: Vec<u32>,
    min: Vec<u32>,
    /// Itinerary fields, each omitted when no edge carries information:
    /// index into `BootArtifact::service_classes` (0 is "regional").
    #[serde(skip_serializing_if = "Vec::is_empty")]
    class: Vec<u8>,
    /// Minimum changes estimate per edge, -1 when unknown.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    changes: Vec<i16>,
    /// Direct service per edge: 1 yes, 0 no, -1 unknown.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    direct: Vec<i8>,
    /// Sparse: indices of night/sleeper edges.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    night: Vec<u32>,
}

#[derive(Serialize)]
struct BootArtifact {
    version: u8,
    dataset_version: String,
    countries: Vec<String>,
    /// Dictionary for `edges.class` (first entry is always "regional").
    service_classes: Vec<String>,
    cities: BootCities,
    edges: BootEdges,
}

fn build_boot_artifact(flat_dir: &Path, dataset_version: &str) -> Result<BootArtifact> {
    let cities: Vec<BootCityIn> = read_json(&flat_dir.join("cities.json"))?;
    let edges: Vec<BootEdgeIn> = read_json(&flat_dir.join("edges.json"))?;

    let mut countries = Vec::<String>::new();
    let mut country_index = HashMap::<String, u16>::new();
    let mut index_by_id = HashMap::<&str, u32>::with_capacity(cities.len());
    let mut out = BootCities {
        count: cities.len(),
        id: Vec::with_capacity(cities.len()),
        name: Vec::with_capacity(cities.len()),
        country: Vec::with_capacity(cities.len()),
        lat_e5: Vec::with_capacity(cities.len()),
        lon_e5: Vec::with_capacity(cities.len()),
        pop: Vec::with_capacity(cities.len()),
        interest: Vec::with_capacity(cities.len()),
        station_count: Vec::with_capacity(cities.len()),
        aliases: Vec::new(),
    };
    for (index, city) in cities.iter().enumerate() {
        let country = *country_index
            .entry(city.country_code.clone())
            .or_insert_with(|| {
                countries.push(city.country_code.clone());
                (countries.len() - 1) as u16
            });
        let point = city.map_location.unwrap_or(city.location);
        index_by_id.insert(city.city_id.as_str(), index as u32);
        out.id.push(city.city_id.clone());
        out.name.push(city.display_name.clone());
        out.country.push(country);
        out.lat_e5.push(scale_coord_e5(point.lat)?);
        out.lon_e5.push(scale_coord_e5(point.lon)?);
        out.pop.push(city.population);
        out.interest.push(city.interest_score);
        out.station_count.push(city.station_ids.len() as u32);
        if !city.aliases.is_empty() {
            out.aliases.push((index as u32, city.aliases.clone()));
        }
    }

    let mut boot_edges = BootEdges {
        count: 0,
        from: Vec::with_capacity(edges.len()),
        to: Vec::with_capacity(edges.len()),
        min: Vec::with_capacity(edges.len()),
        class: Vec::new(),
        changes: Vec::new(),
        direct: Vec::new(),
        night: Vec::new(),
    };
    let mut service_classes = vec!["regional".to_string()];
    let mut class_index = HashMap::<String, u8>::new();
    class_index.insert("regional".to_string(), 0);
    let mut class_col = Vec::<u8>::with_capacity(edges.len());
    let mut changes_col = Vec::<i16>::with_capacity(edges.len());
    let mut direct_col = Vec::<i8>::with_capacity(edges.len());
    for edge in &edges {
        // Edges touching unknown cities are dropped, exactly as the web
        // adapter skips them when building route pairs.
        let (Some(from), Some(to)) = (
            index_by_id.get(edge.from_city_id.as_str()),
            index_by_id.get(edge.to_city_id.as_str()),
        ) else {
            continue;
        };
        boot_edges.from.push(*from);
        boot_edges.to.push(*to);
        boot_edges.min.push(edge.duration_min);
        let label = edge.service_class.as_deref().unwrap_or("regional");
        let code = match class_index.get(label) {
            Some(code) => *code,
            None => {
                let code = service_classes.len() as u8;
                service_classes.push(label.to_string());
                class_index.insert(label.to_string(), code);
                code
            }
        };
        class_col.push(code);
        changes_col.push(edge.change_count_estimate.map_or(-1, i16::from));
        direct_col.push(match edge.direct {
            Some(true) => 1,
            Some(false) => 0,
            None => -1,
        });
        if edge.night {
            boot_edges.night.push((boot_edges.from.len() - 1) as u32);
        }
    }
    boot_edges.count = boot_edges.from.len();
    if class_col.iter().any(|code| *code != 0) {
        boot_edges.class = class_col;
    }
    if changes_col.iter().any(|value| *value != -1) {
        boot_edges.changes = changes_col;
    }
    if direct_col.iter().any(|value| *value != -1) {
        boot_edges.direct = direct_col;
    }

    Ok(BootArtifact {
        version: 1,
        dataset_version: dataset_version.to_string(),
        countries,
        service_classes,
        cities: out,
        edges: boot_edges,
    })
}

// --- Geometry simplification -------------------------------------------------

/// Douglas-Peucker simplification of an e5 polyline.
///
/// * First and last points are always kept, so edges stay attached to their
///   endpoint cities (the shared nodes) at every LOD.
/// * Distances are measured in meters on a local equirectangular projection.
/// * The split choice (farthest point) does not depend on the tolerance, so
///   the kept set for a larger tolerance is always a subset of the kept set
///   for a smaller one: vertex count is monotone non-increasing in tolerance.
pub(super) fn simplify_polyline_e5(
    points: &[PolylinePointE5],
    tolerance_m: f64,
) -> Vec<PolylinePointE5> {
    if points.len() <= 2 || tolerance_m <= 0.0 {
        return points.to_vec();
    }
    let mean_lat =
        points.iter().map(|p| f64::from(p.lat_e5)).sum::<f64>() / points.len() as f64 / 1e5;
    let kx = 111_320.0 * mean_lat.to_radians().cos().abs().max(0.01);
    let ky = 110_574.0;
    let xy: Vec<(f64, f64)> = points
        .iter()
        .map(|p| {
            (
                f64::from(p.lon_e5) / 1e5 * kx,
                f64::from(p.lat_e5) / 1e5 * ky,
            )
        })
        .collect();

    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    while let Some((start, end)) = stack.pop() {
        if end <= start + 1 {
            continue;
        }
        let mut max_distance = -1.0f64;
        let mut max_index = start;
        for index in start + 1..end {
            let distance = point_segment_distance(xy[index], xy[start], xy[end]);
            if distance > max_distance {
                max_distance = distance;
                max_index = index;
            }
        }
        // Preserve the strongest real bend even in the overview tile.
        if start == 0 && end == points.len() - 1 && max_distance > 0.0 {
            keep[max_index] = true;
        }
        if max_distance > tolerance_m {
            keep[max_index] = true;
            stack.push((start, max_index));
            stack.push((max_index, end));
        }
    }

    points
        .iter()
        .zip(keep)
        .filter(|(_, keep)| *keep)
        .map(|(point, _)| point.clone())
        .collect()
}

fn point_segment_distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length_sq = dx * dx + dy * dy;
    let t = if length_sq <= f64::EPSILON {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length_sq).clamp(0.0, 1.0)
    };
    let (cx, cy) = (a.0 + t * dx, a.1 + t * dy);
    ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt()
}

// --- Spatial tiling -----------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TileAssignment {
    pub(super) z: u32,
    pub(super) x: u32,
    pub(super) y: u32,
    pub(super) items: Vec<usize>,
}

/// Quadtree cell coordinates of a (lat, lon) at `depth`, on a plain
/// equirectangular lat/lon grid (root cell = whole world).
pub(super) fn cell_at_depth(lat: f64, lon: f64, depth: u32) -> (u32, u32) {
    let n = f64::from(1u32 << depth);
    let x = (((lon + 180.0) / 360.0) * n).floor().clamp(0.0, n - 1.0);
    let y = (((lat + 90.0) / 180.0) * n).floor().clamp(0.0, n - 1.0);
    (x as u32, y as u32)
}

/// Partition items into quadtree tiles by their key point. A cell splits into
/// four children while its summed `bytes` exceeds `target_bytes` (and it holds
/// more than one item and is shallower than `max_depth`).
pub(super) fn assign_quadtree_tiles(
    keys: &[(f64, f64)],
    bytes: &[usize],
    target_bytes: usize,
    max_depth: u32,
) -> Vec<TileAssignment> {
    debug_assert_eq!(keys.len(), bytes.len());
    let cells: Vec<(u32, u32)> = keys
        .iter()
        .map(|(lat, lon)| cell_at_depth(*lat, *lon, TILE_KEY_DEPTH))
        .collect();
    let mut tiles = Vec::new();
    let all: Vec<usize> = (0..keys.len()).collect();
    split_cell(
        &all,
        0,
        0,
        0,
        &cells,
        bytes,
        target_bytes,
        max_depth,
        &mut tiles,
    );
    tiles.sort_by_key(|tile| (tile.z, tile.x, tile.y));
    tiles
}

#[allow(clippy::too_many_arguments)]
fn split_cell(
    items: &[usize],
    z: u32,
    x: u32,
    y: u32,
    cells: &[(u32, u32)],
    bytes: &[usize],
    target_bytes: usize,
    max_depth: u32,
    out: &mut Vec<TileAssignment>,
) {
    if items.is_empty() {
        return;
    }
    let total: usize = items.iter().map(|index| bytes[*index]).sum();
    if total <= target_bytes || z >= max_depth || items.len() == 1 {
        out.push(TileAssignment {
            z,
            x,
            y,
            items: items.to_vec(),
        });
        return;
    }
    let shift = TILE_KEY_DEPTH - (z + 1);
    let mut children: [Vec<usize>; 4] = Default::default();
    for &index in items {
        let (cx, cy) = cells[index];
        let child_x = (cx >> shift) & 1;
        let child_y = (cy >> shift) & 1;
        children[(child_y * 2 + child_x) as usize].push(index);
    }
    for (slot, child) in children.iter().enumerate() {
        let child_x = x * 2 + (slot as u32 % 2);
        let child_y = y * 2 + (slot as u32 / 2);
        split_cell(
            child,
            z + 1,
            child_x,
            child_y,
            cells,
            bytes,
            target_bytes,
            max_depth,
            out,
        );
    }
}

// --- Tiled export -------------------------------------------------------------

pub(super) fn edge_geometry_source_name(source: &EdgeGeometrySource) -> &'static str {
    match source {
        EdgeGeometrySource::GtfsShapeSegment => "gtfs_shape_segment",
        EdgeGeometrySource::InfrastructureGraphFallback => "infrastructure_graph_fallback",
        EdgeGeometrySource::StraightLineFallback => "straight_line_fallback",
        EdgeGeometrySource::OsmGraphFallbackPlanned => "osm_graph_fallback_planned",
    }
}

fn geometry_bbox(points: &[PolylinePointE5]) -> Option<DatasetBoundingBox> {
    let first = points.first()?;
    let mut bbox = DatasetBoundingBox {
        west: f64::from(first.lon_e5) / 1e5,
        east: f64::from(first.lon_e5) / 1e5,
        south: f64::from(first.lat_e5) / 1e5,
        north: f64::from(first.lat_e5) / 1e5,
    };
    for point in points {
        let (lat, lon) = (f64::from(point.lat_e5) / 1e5, f64::from(point.lon_e5) / 1e5);
        bbox.west = bbox.west.min(lon);
        bbox.east = bbox.east.max(lon);
        bbox.south = bbox.south.min(lat);
        bbox.north = bbox.north.max(lat);
    }
    Some(bbox)
}

fn merge_bbox(into: &mut Option<DatasetBoundingBox>, other: &DatasetBoundingBox) {
    match into {
        None => *into = Some(other.clone()),
        Some(bbox) => {
            bbox.west = bbox.west.min(other.west);
            bbox.east = bbox.east.max(other.east);
            bbox.south = bbox.south.min(other.south);
            bbox.north = bbox.north.max(other.north);
        }
    }
}

fn encode_geometry_row(
    geometry: &TileGeometry,
    from_idx: usize,
    to_idx: usize,
    source_idx: usize,
) -> Vec<i64> {
    let mut row = Vec::with_capacity(5 + geometry.points.len().saturating_sub(1) * 2);
    row.push(from_idx as i64);
    row.push(to_idx as i64);
    row.push(source_idx as i64);
    let mut previous: Option<&PolylinePointE5> = None;
    for point in &geometry.points {
        match previous {
            None => {
                row.push(i64::from(point.lat_e5));
                row.push(i64::from(point.lon_e5));
            }
            Some(prev) => {
                row.push(i64::from(point.lat_e5) - i64::from(prev.lat_e5));
                row.push(i64::from(point.lon_e5) - i64::from(prev.lon_e5));
            }
        }
        previous = Some(point);
    }
    row
}

/// Serialize one tile at one LOD. Returns the JSON bytes.
fn encode_tile(geometries: &[TileGeometry]) -> Result<Vec<u8>> {
    let mut cities = Vec::<String>::new();
    let mut city_index = HashMap::<&str, usize>::new();
    let mut sources = Vec::<&'static str>::new();
    let mut rows = Vec::with_capacity(geometries.len());
    for geometry in geometries {
        let from_idx = intern_city(&mut cities, &mut city_index, &geometry.from_city_id);
        let to_idx = intern_city(&mut cities, &mut city_index, &geometry.to_city_id);
        let source_idx = match sources.iter().position(|name| *name == geometry.source) {
            Some(index) => index,
            None => {
                sources.push(geometry.source);
                sources.len() - 1
            }
        };
        rows.push(encode_geometry_row(geometry, from_idx, to_idx, source_idx));
    }
    serde_json::to_vec(&TileFile {
        version: 2,
        encoding: "delta-e5",
        cities: &cities,
        sources: &sources,
        geometries: &rows,
    })
    .context("failed to serialize geometry tile")
}

fn intern_city<'a>(
    cities: &mut Vec<String>,
    index: &mut HashMap<&'a str, usize>,
    id: &'a str,
) -> usize {
    if let Some(existing) = index.get(id) {
        return *existing;
    }
    cities.push(id.to_string());
    let new_index = cities.len() - 1;
    index.insert(id, new_index);
    new_index
}

/// Write tiled, multi-LOD edge geometry plus `edge-geometries.manifest.json`
/// into `dataset_dir`. Returns `(tile_count, geometry_count)`.
pub(super) fn export_tiled_edge_geometries(
    dataset_dir: &Path,
    edge_geometries: &EdgeGeometryArtifact,
    tile_target_bytes: usize,
) -> Result<(usize, usize)> {
    let geometries: Vec<TileGeometry> = edge_geometries
        .geometries
        .iter()
        .filter(|geometry| preview_tracks::drawable(geometry))
        .map(|geometry| TileGeometry {
            from_city_id: geometry.from_city_id.as_str().to_string(),
            to_city_id: geometry.to_city_id.as_str().to_string(),
            source: edge_geometry_source_name(&geometry.source),
            points: geometry.points.clone(),
        })
        .collect();

    let keys: Vec<(f64, f64)> = geometries
        .iter()
        .map(|geometry| {
            let bbox = geometry_bbox(&geometry.points).expect("non-empty by filter");
            (
                (bbox.south + bbox.north) / 2.0,
                (bbox.west + bbox.east) / 2.0,
            )
        })
        .collect();
    // Approximate serialized size of one LOD-0 row, calibrated against the
    // production dataset (~6.8 bytes per delta-encoded point plus per-record
    // overhead and the tile's city-table share).
    let sizes: Vec<usize> = geometries
        .iter()
        .map(|geometry| 40 + geometry.points.len() * 7)
        .collect();
    let tiles = assign_quadtree_tiles(&keys, &sizes, tile_target_bytes, TILE_MAX_DEPTH);

    let chunk_dir = dataset_dir.join("edge-geometries");
    recreate_dir(&chunk_dir)?;

    let mut chunks = Vec::with_capacity(tiles.len());
    let mut total_bbox: Option<DatasetBoundingBox> = None;
    for tile in &tiles {
        let tile_geometries: Vec<&TileGeometry> =
            tile.items.iter().map(|index| &geometries[*index]).collect();
        let mut tile_bbox: Option<DatasetBoundingBox> = None;
        for geometry in &tile_geometries {
            if let Some(bbox) = geometry_bbox(&geometry.points) {
                merge_bbox(&mut tile_bbox, &bbox);
            }
        }
        let tile_bbox = tile_bbox.expect("tile has at least one geometry");
        merge_bbox(&mut total_bbox, &tile_bbox);

        let mut lods = Vec::with_capacity(LOD_LEVELS.len());
        for spec in LOD_LEVELS {
            let simplified: Vec<TileGeometry> = tile_geometries
                .iter()
                .map(|geometry| TileGeometry {
                    from_city_id: geometry.from_city_id.clone(),
                    to_city_id: geometry.to_city_id.clone(),
                    source: geometry.source,
                    points: {
                        let simplified = simplify_polyline_e5(&geometry.points, spec.tolerance_m);
                        if preview_tracks::has_bend(&simplified) {
                            simplified
                        } else {
                            geometry.points.clone()
                        }
                    },
                })
                .collect();
            let bytes = encode_tile(&simplified)?;
            let file_name = format!("z{}-x{}-y{}.l{}.json", tile.z, tile.x, tile.y, spec.level);
            fs::write(chunk_dir.join(&file_name), &bytes)
                .with_context(|| format!("failed to write {file_name}"))?;
            lods.push(LayoutLodEntry {
                level: spec.level,
                file: format!("edge-geometries/{file_name}"),
                bytes: bytes.len(),
                point_count: simplified.iter().map(|g| g.points.len()).sum(),
            });
        }
        chunks.push(LayoutChunkEntry {
            file: lods[0].file.clone(),
            geometry_count: tile_geometries.len(),
            bbox: tile_bbox,
            tile: LayoutTileId {
                z: tile.z,
                x: tile.x,
                y: tile.y,
            },
            lods,
        });
    }

    let manifest = LayoutGeometryManifest {
        version: 2,
        format: "tile-delta-e5",
        total_geometry_count: geometries.len(),
        chunk_target_bytes: tile_target_bytes,
        bbox: total_bbox,
        lods: LOD_LEVELS
            .iter()
            .map(|spec| LayoutLodDescriptor {
                level: spec.level,
                tolerance_m: spec.tolerance_m,
                min_zoom: spec.min_zoom,
            })
            .collect(),
        chunks,
    };
    write_json_compact(
        &dataset_dir.join("edge-geometries.manifest.json"),
        &manifest,
    )?;
    Ok((tiles.len(), geometries.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(lat: f64, lon: f64) -> PolylinePointE5 {
        PolylinePointE5 {
            lat_e5: (lat * 1e5).round() as i32,
            lon_e5: (lon * 1e5).round() as i32,
        }
    }

    fn wiggly_line(n: usize) -> Vec<PolylinePointE5> {
        (0..n)
            .map(|i| {
                let t = i as f64 / (n - 1) as f64;
                // ~100 km line with small sinusoidal wiggles of varying size.
                pt(
                    45.0 + t * 0.9,
                    5.0 + t * 0.5 + (t * 60.0).sin() * 0.0015 + (t * 7.0).sin() * 0.02,
                )
            })
            .collect()
    }

    #[test]
    fn simplification_preserves_endpoints() {
        let line = wiggly_line(500);
        for tolerance in [10.0, 120.0, 800.0, 50_000.0] {
            let simplified = simplify_polyline_e5(&line, tolerance);
            assert_eq!(simplified.first(), line.first());
            assert_eq!(simplified.last(), line.last());
            assert!(simplified.len() >= 2);
        }
    }

    #[test]
    fn simplification_vertex_count_is_monotone_in_tolerance() {
        let line = wiggly_line(800);
        let mut previous = line.len();
        for tolerance in [0.0, 5.0, 50.0, 120.0, 400.0, 800.0, 3_000.0, 100_000.0] {
            let count = simplify_polyline_e5(&line, tolerance).len();
            assert!(
                count <= previous,
                "tolerance {tolerance} produced {count} > {previous}"
            );
            previous = count;
        }
        assert!(previous < line.len());
        assert_eq!(previous, 3, "overview retains the strongest bend");
    }

    #[test]
    fn simplified_points_are_a_subsequence_of_the_original() {
        let line = wiggly_line(300);
        let simplified = simplify_polyline_e5(&line, 200.0);
        let mut cursor = 0usize;
        for point in &simplified {
            let found = line[cursor..]
                .iter()
                .position(|candidate| candidate == point);
            let offset = found.expect("simplified point must exist in source order");
            cursor += offset + 1;
        }
    }

    #[test]
    fn simplification_keeps_two_point_and_zero_tolerance_lines() {
        let two = vec![pt(45.0, 5.0), pt(46.0, 6.0)];
        assert_eq!(simplify_polyline_e5(&two, 1_000.0), two);
        let line = wiggly_line(50);
        assert_eq!(simplify_polyline_e5(&line, 0.0), line);
    }

    #[test]
    fn simplified_line_stays_within_tolerance() {
        let line = wiggly_line(400);
        let tolerance = 150.0;
        let simplified = simplify_polyline_e5(&line, tolerance);
        let mean_lat = 45.45f64;
        let kx = 111_320.0 * mean_lat.to_radians().cos();
        let ky = 110_574.0;
        let project = |p: &PolylinePointE5| {
            (
                f64::from(p.lon_e5) / 1e5 * kx,
                f64::from(p.lat_e5) / 1e5 * ky,
            )
        };
        for original in &line {
            let nearest = simplified
                .windows(2)
                .map(|pair| {
                    point_segment_distance(project(original), project(&pair[0]), project(&pair[1]))
                })
                .fold(f64::INFINITY, f64::min);
            // Allow slack for the per-line mean-latitude projection.
            assert!(nearest <= tolerance * 1.05, "point drifted {nearest} m");
        }
    }

    #[test]
    fn quadtree_splits_dense_cells_and_keeps_every_item_once() {
        // 400 items clustered near Paris plus 4 items elsewhere.
        let mut keys = Vec::new();
        for i in 0..400 {
            keys.push((48.8 + (i % 20) as f64 * 0.01, 2.3 + (i / 20) as f64 * 0.01));
        }
        for (lat, lon) in [(40.4, -3.7), (52.5, 13.4), (41.9, 12.5), (59.3, 18.0)] {
            keys.push((lat, lon));
        }
        let bytes = vec![10_000usize; keys.len()];
        let tiles = assign_quadtree_tiles(&keys, &bytes, 500_000, 12);
        assert!(tiles.len() > 1);
        let mut seen = vec![0u32; keys.len()];
        for tile in &tiles {
            for item in &tile.items {
                seen[*item] += 1;
            }
            let tile_bytes: usize = tile.items.iter().map(|i| bytes[*i]).sum();
            assert!(tile_bytes <= 500_000 || tile.items.len() == 1 || tile.z >= 12);
        }
        assert!(seen.iter().all(|count| *count == 1));
    }

    #[test]
    fn quadtree_is_deterministic() {
        let keys: Vec<(f64, f64)> = (0..200)
            .map(|i| (40.0 + (i % 17) as f64 * 0.3, -5.0 + (i / 17) as f64 * 0.5))
            .collect();
        let bytes = vec![40_000usize; keys.len()];
        assert_eq!(
            assign_quadtree_tiles(&keys, &bytes, 300_000, 12),
            assign_quadtree_tiles(&keys, &bytes, 300_000, 12)
        );
    }

    #[test]
    fn tile_rows_round_trip_via_delta_decoding() {
        let geometry = TileGeometry {
            from_city_id: "a".into(),
            to_city_id: "b".into(),
            source: "gtfs_shape_segment",
            points: vec![pt(45.0, 5.0), pt(45.001, 4.999), pt(45.01, 5.02)],
        };
        let row = encode_geometry_row(&geometry, 0, 1, 0);
        assert_eq!(&row[..3], &[0, 1, 0]);
        let (mut lat, mut lon) = (row[3], row[4]);
        let mut decoded = vec![(lat, lon)];
        for pair in row[5..].chunks(2) {
            lat += pair[0];
            lon += pair[1];
            decoded.push((lat, lon));
        }
        let expected: Vec<(i64, i64)> = geometry
            .points
            .iter()
            .map(|p| (i64::from(p.lat_e5), i64::from(p.lon_e5)))
            .collect();
        assert_eq!(decoded, expected);
    }

    #[test]
    fn layout_includes_city_id_redirects_in_manifest() {
        let flat = crate::test_util::unique_temp_path("aetrain-layout-flat");
        let out = crate::test_util::unique_temp_path("aetrain-layout-out");
        fs::create_dir_all(&flat).unwrap();
        let write = |name: &str, body: &str| fs::write(flat.join(name), body).unwrap();
        write(
            "meta.json",
            r#"{"dataset_version":"v-test","generated_at":"2026-01-01T00:00:00Z"}"#,
        );
        write(
            "cities.json",
            r#"[{"city_id":"a","display_name":"A","country_code":"FR","location":{"lat":45.0,"lon":5.0}}]"#,
        );
        write("edges.json", "[]");
        write("edge-geometries.json", r#"{"geometries":[]}"#);
        write(
            "city-id-redirects.json",
            r#"{"schema_version":1,"dataset_version":"v-test","generated_at":"x","redirects":{"old":"a"}}"#,
        );
        let summary = build_dataset_layout(&flat, &out).expect("layout builds");
        let manifest: serde_json::Value =
            read_json(&summary.dataset_dir.join("manifest.json")).unwrap();
        let listed = manifest["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["path"] == "city-id-redirects.json");
        assert!(listed, "redirects artifact must be listed in the manifest");
        assert!(summary.dataset_dir.join("city-id-redirects.json").exists());
        let _ = fs::remove_dir_all(flat);
        let _ = fs::remove_dir_all(out);
    }

    #[test]
    fn layout_boot_carries_compact_itinerary_fields_and_side_artifacts() {
        let flat = crate::test_util::unique_temp_path("aetrain-layout-edge-flat");
        let out = crate::test_util::unique_temp_path("aetrain-layout-edge-out");
        fs::create_dir_all(&flat).unwrap();
        let write = |name: &str, body: &str| fs::write(flat.join(name), body).unwrap();
        write(
            "meta.json",
            r#"{"dataset_version":"v-edge","generated_at":"2026-01-01T00:00:00Z"}"#,
        );
        write(
            "cities.json",
            r#"[{"city_id":"a","display_name":"A","country_code":"FR","location":{"lat":45.0,"lon":5.0}},
{"city_id":"b","display_name":"B","country_code":"FR","location":{"lat":46.0,"lon":5.0}}]"#,
        );
        write(
            "edges.json",
            r#"[{"from_city_id":"a","to_city_id":"b","duration_min":90,"service_kind":"rail","service_class":"sleeper","change_count_estimate":0,"source_confidence":80,"provenance":[],"night":true,"direct":true}]"#,
        );
        write("edge-geometries.json", r#"{"geometries":[]}"#);
        write("edge-details.json", r#"{"edges":[],"lines":[]}"#);
        write("booking-providers.json", r#"{"providers":[]}"#);
        let summary = build_dataset_layout(&flat, &out).expect("layout builds");
        let boot: serde_json::Value = read_json(&summary.dataset_dir.join("boot.json")).unwrap();
        assert_eq!(boot["service_classes"][0], "regional");
        assert_eq!(boot["service_classes"][1], "sleeper");
        assert_eq!(boot["edges"]["class"], serde_json::json!([1]));
        assert_eq!(boot["edges"]["changes"], serde_json::json!([0]));
        assert_eq!(boot["edges"]["direct"], serde_json::json!([1]));
        assert_eq!(boot["edges"]["night"], serde_json::json!([0]));
        let manifest: serde_json::Value =
            read_json(&summary.dataset_dir.join("manifest.json")).unwrap();
        for name in ["edge-details.json", "booking-providers.json"] {
            assert!(
                manifest["artifacts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|entry| entry["path"] == name),
                "{name} must be listed in the manifest"
            );
        }
        let _ = fs::remove_dir_all(flat);
        let _ = fs::remove_dir_all(out);
    }
}

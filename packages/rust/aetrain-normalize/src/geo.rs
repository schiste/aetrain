//! Shared geographic helpers: great-circle distance, coordinate validation and
//! checked float-to-integer conversions.

use std::collections::BTreeSet;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use aetrain_domain::GeoPoint;

/// Mean earth radius in metres used by every distance computation in this crate.
pub const EARTH_RADIUS_METERS: f64 = 6_371_000.0;

/// How the haversine central angle is derived from the haversine term `a`.
///
/// Both forms are mathematically identical, but they round differently in the
/// last bits (and differ for `a` marginally above 1), so each historical call
/// site keeps the form it always used to keep generated output byte-identical.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CentralAngle {
    /// `2 * atan2(sqrt(a), sqrt(1 - a))`, used by the SNCF and rail-geometry code.
    Atan2,
    /// `2 * asin(sqrt(a))`, used by the pipeline aggregation code.
    Asin,
}

/// Great-circle distance in metres between two points.
pub fn haversine_meters_with(left: GeoPoint, right: GeoPoint, form: CentralAngle) -> f64 {
    let lat1 = left.lat().to_radians();
    let lat2 = right.lat().to_radians();
    let delta_lat = (right.lat() - left.lat()).to_radians();
    let delta_lon = (right.lon() - left.lon()).to_radians();

    let a =
        (delta_lat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (delta_lon / 2.0).sin().powi(2);
    let c = match form {
        CentralAngle::Atan2 => 2.0 * a.sqrt().atan2((1.0 - a).sqrt()),
        CentralAngle::Asin => 2.0 * a.sqrt().asin(),
    };
    EARTH_RADIUS_METERS * c
}

/// Great-circle distance in metres (atan2 form).
pub fn haversine_meters(left: GeoPoint, right: GeoPoint) -> f64 {
    haversine_meters_with(left, right, CentralAngle::Atan2)
}

/// Accepts only finite WGS84 coordinates: latitude in `[-90, 90]`, longitude in
/// `[-180, 180]`.
pub fn validate_lat_lon(lat: f64, lon: f64) -> Result<GeoPoint> {
    if !lat.is_finite() || !lon.is_finite() {
        bail!("coordinate must be finite (lat={lat}, lon={lon})");
    }
    if !(-90.0..=90.0).contains(&lat) {
        bail!("latitude {lat} is outside [-90, 90]");
    }
    if !(-180.0..=180.0).contains(&lon) {
        bail!("longitude {lon} is outside [-180, 180]");
    }
    if lat == 0.0 && lon == 0.0 {
        // "Null Island": feeds write 0,0 for an unknown coordinate (OVapi
        // does for foreign stop areas such as Milano Porta Garibaldi).
        bail!("coordinate 0,0 is a missing-coordinate placeholder");
    }
    GeoPoint::new(lat, lon).map_err(|error| anyhow::anyhow!("{error}"))
}

/// Builds a point from values derived (averaged, interpolated, scaled) from
/// already-validated coordinates. Out-of-range values are clamped and a
/// non-finite value collapses to the origin, so this never panics; use
/// [`validate_lat_lon`] for untrusted input.
pub fn derived_point(lat: f64, lon: f64) -> GeoPoint {
    GeoPoint::new(lat.clamp(-90.0, 90.0), lon.clamp(-180.0, 180.0))
        .unwrap_or_else(|_| GeoPoint::new(0.0, 0.0).expect("the origin is a valid coordinate"))
}

/// Rounds to the nearest `u32`, or `None` when the value is NaN, infinite or out of range.
pub fn try_round_u32(value: f64) -> Option<u32> {
    let rounded = value.round();
    (rounded.is_finite() && (0.0..=f64::from(u32::MAX)).contains(&rounded))
        .then_some(rounded as u32)
}

/// Rounds to the nearest `i32`, or `None` when the value is NaN, infinite or out of range.
pub fn try_round_i32(value: f64) -> Option<i32> {
    let rounded = value.round();
    (rounded.is_finite() && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&rounded))
        .then_some(rounded as i32)
}

/// Polylines up to this length are never judged degenerate: a two-point hop
/// between stations a couple of kilometres apart is indistinguishable from
/// short straight track, and the map cannot show the difference.
pub const DEGENERATE_POLYLINE_MIN_LENGTH_METERS: f64 = 3_000.0;

/// Highest mean vertex spacing (polyline length / segment count) a polyline
/// longer than [`DEGENERATE_POLYLINE_MIN_LENGTH_METERS`] may have and still
/// count as drawn along track: fewer than one vertex per kilometre.
///
/// Chosen from the 2026-12-06 europe-validated build (geometries > 3 km):
/// the 99th percentile of mean spacing is 325 m for railway-graph paths
/// (densified to 500 m), 362 m for Irish Rail shapes, 637 m for Digitraffic,
/// 679 m for OeBB and under 100 m for the Luxembourg and Renfe shapes, while
/// the DELFI "shapes" (one vertex per stop) have a median of 3.6 km and
/// 11,114 of 11,245 lie above 1 km.
pub const DEGENERATE_POLYLINE_MAX_MEAN_SPACING_METERS: f64 = 1_000.0;

/// Longest single straight segment a polyline may contain, however dense the
/// rest of it is. Real shapes are often Douglas-Peucker simplified, so
/// straight track becomes one long chord: the longest in an otherwise dense
/// real shape are 11.6-13.7 km (Digitraffic, Ostrobothnia), and
/// railway-graph paths never exceed 5 km (the router's station snap
/// distance; the track itself is densified to 500 m). The chords of fake
/// shapes start at 33 km: the OVapi international shapes are dense in the
/// Netherlands and then cross Germany in 33-501 km chords (Arnhem-Berlin).
pub const DEGENERATE_POLYLINE_MAX_SEGMENT_METERS: f64 = 15_000.0;

/// Whether a polyline, given as its consecutive segment lengths in metres,
/// is too sparse for its length to follow real track: longer than
/// [`DEGENERATE_POLYLINE_MIN_LENGTH_METERS`] and either fewer than one vertex
/// per kilometre on average or containing one straight segment longer than
/// [`DEGENERATE_POLYLINE_MAX_SEGMENT_METERS`].
///
/// Such a polyline is a straight line, or a chain of straight lines, between
/// stops: it must not be passed off as a feed shape or railway path.
pub fn polyline_segments_are_degenerate(segment_meters: impl IntoIterator<Item = f64>) -> bool {
    let (count, total, longest) = segment_meters.into_iter().fold(
        (0usize, 0.0f64, 0.0f64),
        |(count, total, longest), meters| (count + 1, total + meters, longest.max(meters)),
    );
    if count == 0 || total <= DEGENERATE_POLYLINE_MIN_LENGTH_METERS {
        return false;
    }
    total / count as f64 > DEGENERATE_POLYLINE_MAX_MEAN_SPACING_METERS
        || longest > DEGENERATE_POLYLINE_MAX_SEGMENT_METERS
}

/// [`polyline_segments_are_degenerate`] for a point sequence.
pub fn polyline_is_degenerate(points: &[GeoPoint]) -> bool {
    polyline_segments_are_degenerate(
        points
            .windows(2)
            .map(|window| haversine_meters(window[0], window[1])),
    )
}

/// Counters for rows silently skipped while ingesting GTFS stop tables and
/// station reference files. Surfaced in build summaries and quality reports.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestDropStats {
    /// Rows skipped because their coordinates were missing, unparseable, non-finite or out of range.
    pub invalid_coordinate_count: u64,
    /// GTFS stops skipped because their name is a placeholder (e.g. "unknown").
    pub placeholder_station_name_count: u64,
    /// GTFS stops whose `station_key` was already taken; the first one wins. This
    /// includes ordinary child stops that share a parent station.
    pub duplicate_station_key_count: u64,
    /// Sorted sample (at most [`MAX_RECORDED_DUPLICATE_KEYS`]) of the duplicated station keys.
    pub duplicate_station_keys: BTreeSet<String>,
}

/// Upper bound on how many duplicate station keys are listed individually.
pub const MAX_RECORDED_DUPLICATE_KEYS: usize = 100;

impl IngestDropStats {
    /// Counts a duplicate `station_key` (first occurrence wins) and records the key.
    pub fn record_duplicate_station_key(&mut self, key: &str) {
        self.duplicate_station_key_count += 1;
        if self.duplicate_station_keys.len() < MAX_RECORDED_DUPLICATE_KEYS {
            self.duplicate_station_keys.insert(key.to_string());
        }
    }
}

pub(crate) fn route_geometry_distance_metrics_are_plausible(
    geometry_meters: f64,
    direct_meters: f64,
) -> bool {
    if direct_meters < 1.0 {
        return geometry_meters <= 1_000.0;
    }
    geometry_meters <= max_plausible_route_geometry_meters(direct_meters)
}

pub(crate) fn max_plausible_route_geometry_meters(direct_meters: f64) -> f64 {
    if direct_meters < 1_000.0 {
        return direct_meters + 20_000.0;
    }
    if direct_meters < 30_000.0 {
        return (direct_meters * 6.0).max(direct_meters + 5_000.0);
    }
    if direct_meters < 100_000.0 {
        return direct_meters * 4.0;
    }
    if direct_meters < 300_000.0 {
        return direct_meters * 3.0;
    }
    direct_meters * 2.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_coordinate_ranges() {
        assert!(validate_lat_lon(48.85, 2.35).is_ok());
        assert!(validate_lat_lon(90.0, 180.0).is_ok());
        assert!(validate_lat_lon(-90.0, -180.0).is_ok());
        assert!(validate_lat_lon(90.1, 0.0).is_err());
        assert!(validate_lat_lon(0.0, -180.5).is_err());
        assert!(validate_lat_lon(f64::NAN, 0.0).is_err());
        assert!(validate_lat_lon(0.0, f64::INFINITY).is_err());
    }

    #[test]
    fn rejects_null_island_placeholder_but_not_the_axes() {
        assert!(validate_lat_lon(0.0, 0.0).is_err());
        assert!(validate_lat_lon(0.0, 6.5).is_ok());
        assert!(validate_lat_lon(51.48, 0.0).is_ok());
    }

    #[test]
    fn checked_rounding_rejects_out_of_range() {
        assert_eq!(try_round_u32(12.4), Some(12));
        assert_eq!(try_round_u32(-1.0), None);
        assert_eq!(try_round_u32(f64::NAN), None);
        assert_eq!(try_round_u32(1e12), None);
        assert_eq!(try_round_i32(-12.6), Some(-13));
        assert_eq!(try_round_i32(1e12), None);
    }

    fn pt(lat: f64, lon: f64) -> GeoPoint {
        GeoPoint::new(lat, lon).unwrap()
    }

    #[test]
    fn stop_to_stop_shapes_are_degenerate() {
        // DELFI shape 25268 (Hamburg-Altona - Loerrach) lists one vertex per
        // stop: the Hamburg Hbf - Karlsruhe Hbf hop is a 519 km chord, with
        // the city point inserted in front of the stop.
        let hamburg_karlsruhe = [
            pt(53.5511, 9.9937),
            pt(53.552736, 10.006909),
            pt(48.993515, 8.402181),
        ];
        assert!(polyline_is_degenerate(&hamburg_karlsruhe));
        // A two-point "shape" just over the length floor (3.2 km).
        assert!(polyline_is_degenerate(&[pt(50.0, 8.0), pt(50.0, 8.0447)]));
    }

    #[test]
    fn dense_shape_with_one_long_chord_is_degenerate() {
        // 20 km of 200 m vertices, then one 20 km chord: dense on average,
        // but the chord is a straight line across the map.
        let mut points = (0..=100)
            .map(|index| pt(46.0, 7.0 + f64::from(index) * 0.0026))
            .collect::<Vec<_>>();
        points.push(pt(46.0, 7.26 + 0.26));
        assert!(polyline_is_degenerate(&points));
    }

    #[test]
    fn short_two_point_hop_is_not_degenerate() {
        // 2.6 km between two stations: under the 3 km floor, a straight
        // segment is as good as track at map scale.
        assert!(!polyline_is_degenerate(&[pt(50.0, 8.0), pt(50.0, 8.0363)]));
        assert!(!polyline_is_degenerate(&[pt(50.0, 8.0)]));
        assert!(!polyline_is_degenerate(&[]));
    }

    #[test]
    fn real_shapes_are_not_degenerate() {
        // A dense 50 km shape (vertex every ~150 m) that curves.
        let dense = (0..=330)
            .map(|index| {
                let t = f64::from(index) / 330.0;
                pt(46.0 + 0.05 * (t * 6.0).sin(), 7.0 + 0.65 * t)
            })
            .collect::<Vec<_>>();
        assert!(!polyline_is_degenerate(&dense));
        // Near misses: 3.5 km over four segments (875 m mean spacing), and a
        // 100 km shape with a 14 km chord (Digitraffic simplifies straight
        // track in Ostrobothnia to 11-14 km chords).
        let sparse_but_short = (0..=4)
            .map(|index| pt(50.0, 8.0 + f64::from(index) * 0.0122))
            .collect::<Vec<_>>();
        assert!(!polyline_is_degenerate(&sparse_but_short));
        let mut long_straight = (0..=450)
            .map(|index| pt(46.0, 7.0 + f64::from(index) * 0.0026))
            .collect::<Vec<_>>();
        long_straight.push(pt(46.0, 7.0 + 450.0 * 0.0026 + 0.181));
        assert!(!polyline_is_degenerate(&long_straight));
    }

    #[test]
    fn haversine_forms_agree_closely() {
        let paris = GeoPoint::new(48.8566, 2.3522).unwrap();
        let lyon = GeoPoint::new(45.7640, 4.8357).unwrap();
        let atan2 = haversine_meters_with(paris, lyon, CentralAngle::Atan2);
        let asin = haversine_meters_with(paris, lyon, CentralAngle::Asin);
        assert!((atan2 - asin).abs() < 1e-6);
        assert!((atan2 - 392_000.0).abs() < 5_000.0);
    }
}

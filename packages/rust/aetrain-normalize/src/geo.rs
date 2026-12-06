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

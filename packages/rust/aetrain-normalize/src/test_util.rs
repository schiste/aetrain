//! Test-only helpers shared by unit tests.

use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// Returns a path under the system temp dir that is unique per process and per
/// call (pid + atomic counter), so parallel tests and repeated runs never
/// collide and no wall-clock time feeds the name.
pub(crate) fn unique_temp_path(stem: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("{stem}-{}-{id}", std::process::id()))
}

/// Builds a validated test coordinate.
pub(crate) fn point(lat: f64, lon: f64) -> aetrain_domain::GeoPoint {
    aetrain_domain::GeoPoint::new(lat, lon).expect("test coordinate should be valid")
}

/// Inserts straight-line vertices so that no segment of `points` is longer
/// than `max_step_meters`, keeping every original vertex: turns a sketch of a
/// path into a polyline as dense as a real feed shape or railway path.
pub(crate) fn densified(
    points: &[aetrain_domain::GeoPoint],
    max_step_meters: f64,
) -> Vec<aetrain_domain::GeoPoint> {
    let mut dense = Vec::with_capacity(points.len());
    for window in points.windows(2) {
        let (from, to) = (window[0], window[1]);
        let steps = (crate::geo::haversine_meters(from, to) / max_step_meters)
            .ceil()
            .max(1.0) as usize;
        for step in 0..steps {
            let t = step as f64 / steps as f64;
            dense.push(point(
                from.lat() + (to.lat() - from.lat()) * t,
                from.lon() + (to.lon() - from.lon()) * t,
            ));
        }
    }
    dense.extend(points.last().copied());
    dense
}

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

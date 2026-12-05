//! End-to-end: NeTEx fixture -> GTFS archive -> the existing GTFS-only ingestion.

use std::path::Path;

use aetrain_netex::{ConvertOptions, convert_to_gtfs_zip};
use aetrain_normalize::{ManualOverrideRegistry, build_gtfs_basic_dataset};

#[test]
fn nordic_netex_fixture_flows_through_gtfs_basic_ingestion() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../aetrain-netex/tests/fixtures");
    let out_dir = std::env::temp_dir().join(format!("aetrain-netex-ingest-{}", std::process::id()));
    let gtfs = out_dir.join("nordic.gtfs.zip");
    let report = convert_to_gtfs_zip(&fixtures.join("nordic"), &gtfs, &ConvertOptions::default())
        .expect("fixture converts");
    assert_eq!(report.trips, 1);

    let output = build_gtfs_basic_dataset(
        &gtfs,
        "no-test-netex",
        "NO",
        "test",
        "2026-01-01T00:00:00Z",
        Vec::new(),
        &ManualOverrideRegistry::default(),
    )
    .expect("converted GTFS ingests");

    assert_eq!(output.summary.gtfs_station_count, 2);
    let patterns = &output.services.patterns;
    assert_eq!(patterns.len(), 1);
    assert_eq!(patterns[0].trip_count, 1);
    assert_eq!(patterns[0].service_date_count, 5);
    assert_eq!(patterns[0].first_service_date.as_deref(), Some("20260501"));
    assert_eq!(patterns[0].last_service_date.as_deref(), Some("20260513"));
    assert_eq!(patterns[0].stop_count, 2);
    let _ = std::fs::remove_dir_all(out_dir);
}

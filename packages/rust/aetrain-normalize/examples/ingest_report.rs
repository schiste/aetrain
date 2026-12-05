//! `cargo run --release -p aetrain-normalize --example ingest_report -- <gtfs.zip|netex> <source-id> <CC> [gtfs-out.zip]`
//!
//! Runs the GTFS-only ingestion for one source (converting NeTEx first when the
//! input is not a GTFS archive) and prints station / trip / service-date counts.

use std::{collections::BTreeSet, fs::File, path::Path, path::PathBuf};

use aetrain_netex::{ConvertOptions, convert_to_gtfs_zip};
use aetrain_normalize::{ManualOverrideRegistry, build_gtfs_basic_dataset};
use zip::ZipArchive;

fn is_gtfs(path: &Path) -> bool {
    File::open(path)
        .ok()
        .and_then(|file| ZipArchive::new(file).ok())
        .is_some_and(|archive| {
            archive
                .file_names()
                .any(|name| name.is_ok_and(|n| n.ends_with("stop_times.txt")))
        })
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        anyhow::bail!("usage: ingest_report <input> <source-id> <CC> [gtfs-out.zip]");
    }
    let (input, source_id, country) = (PathBuf::from(&args[0]), &args[1], &args[2]);
    let gtfs = if is_gtfs(&input) {
        input
    } else {
        let out = args
            .get(3)
            .map(PathBuf::from)
            .unwrap_or_else(|| input.with_extension("gtfs.zip"));
        let report = convert_to_gtfs_zip(&input, &out, &ConvertOptions::default())?;
        println!("conversion: {report:#?}");
        out
    };
    let output = build_gtfs_basic_dataset(
        &gtfs,
        source_id,
        country,
        "report",
        "2026-12-05T00:00:00Z",
        Vec::new(),
        &ManualOverrideRegistry::default(),
    )?;
    let patterns = &output.services.patterns;
    let trips: u64 = patterns.iter().map(|p| u64::from(p.trip_count)).sum();
    let first = patterns
        .iter()
        .filter_map(|p| p.first_service_date.clone())
        .min();
    let last = patterns
        .iter()
        .filter_map(|p| p.last_service_date.clone())
        .max();
    let routes: BTreeSet<_> = patterns.iter().map(|p| p.route_id.clone()).collect();
    println!("gtfs_station_count={}", output.summary.gtfs_station_count);
    println!(
        "cities={} stations={} edges={}",
        output.summary.city_count, output.summary.station_count, output.summary.edge_count
    );
    println!(
        "service_patterns={} routes={} trips={trips}",
        patterns.len(),
        routes.len()
    );
    println!("service dates: {first:?} .. {last:?}");
    println!("stop drops: {:?}", output.summary.gtfs_stop_drops);
    println!("issues={}", output.summary.issue_count);
    Ok(())
}

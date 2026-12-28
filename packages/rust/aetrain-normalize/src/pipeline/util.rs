use super::*;

pub(super) fn resolve_manifest_relative_path(
    manifest_dir: &Path,
    configured_path: &str,
) -> PathBuf {
    let path = PathBuf::from(configured_path);
    if path.is_absolute() {
        path
    } else {
        manifest_dir.join(path)
    }
}

pub(super) fn geo_distance_meters(
    left: aetrain_domain::GeoPoint,
    right: aetrain_domain::GeoPoint,
) -> f64 {
    // The pipeline has always used the asin form of the central angle; keep it so
    // aggregation thresholds behave identically.
    crate::geo::haversine_meters_with(left, right, crate::geo::CentralAngle::Asin)
}

pub(super) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = fs::read(path).with_context(|| format!("failed to read {}", path.display()))?;
    serde_json::from_slice(&bytes)
        .with_context(|| format!("failed to parse JSON from {}", path.display()))
}

/// Manifest entries are dataset-relative, including after resolving symlinks.
/// Only decoded rows determine the allocation size.
pub(super) fn read_chunk<T: DeserializeOwned>(
    dir: &Path,
    file: &str,
    expected: Option<usize>,
) -> Result<Vec<T>> {
    use std::path::Component;

    if !Path::new(file)
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
    {
        bail!("invalid relative chunk path {file}");
    }
    let path = dir
        .join(file)
        .canonicalize()
        .with_context(|| format!("failed to resolve chunk {file}"))?;
    if !path.starts_with(dir.canonicalize()?) || !path.is_file() {
        bail!("chunk {file} must be a file within the dataset");
    }
    let records: Vec<T> = read_json(&path)?;
    if let Some(count) = expected
        && count != records.len()
    {
        bail!(
            "chunk {file} has {} records but manifest declares {count}",
            records.len()
        );
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::test_support::*;
    use aetrain_dataset::{ServicePatternMode, ServicePatternRecord};

    #[test]
    fn chunk_input_rejects_bad_services_before_rewriting_edges() -> Result<()> {
        let dir = crate::test_util::unique_temp_path("aetrain-services-input");
        fs::create_dir_all(dir.join("services"))?;
        fs::write(dir.join("edges.json"), "[ ]\n")?;
        fs::write(dir.join("services/a.json"), "[]")?;
        let manifest = dir.join("services.manifest.json");
        for invalid in [
            r#"{}"#,
            r#"{"chunks":{}}"#,
            r#"{"chunks":[{"file":"services/a.json","pattern_count":1}]}"#,
            r#"{"chunks":[],"total_pattern_count":1}"#,
        ] {
            fs::write(&manifest, invalid)?;
            assert!(enrich_web_artifact_dir(&dir, &dir).is_err(), "{invalid}");
            assert_eq!(fs::read_to_string(dir.join("edges.json"))?, "[ ]\n");
            assert!(!dir.join("edge-details.json").exists());
        }
        // Keep accepting minimal manifests with only relative filenames.
        fs::write(&manifest, r#"{"chunks":[{"file":"./services/a.json"}]}"#)?;
        enrich_web_artifact_dir(&dir, &dir)?;
        assert!(dir.join("edge-details.json").is_file());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn chunk_input_rejects_external_service_paths() -> Result<()> {
        let root = crate::test_util::unique_temp_path("aetrain-services-path");
        let dir = root.join("dataset");
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("edges.json"), "[]")?;
        let outside = root.join("outside.json");
        fs::write(&outside, "[]")?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, dir.join("link.json"))?;
        for file in [
            Path::new("../outside.json"),
            outside.as_path(),
            #[cfg(unix)]
            Path::new("link.json"),
        ] {
            write_json(
                &dir.join("services.manifest.json"),
                &serde_json::json!({"chunks":[{"file":file}]}),
            )?;
            assert!(enrich_web_artifact_dir(&dir, &dir).is_err(), "{file:?}");
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn chunk_input_never_allocates_from_declared_geometry_count() -> Result<()> {
        let dir = crate::test_util::unique_temp_path("aetrain-geometry-count");
        fs::create_dir_all(&dir)?;
        write_json(
            &dir.join("edge-geometries.manifest.json"),
            &ChunkedEdgeGeometryManifest {
                version: 1,
                total_geometry_count: usize::MAX,
                chunk_target_bytes: 4096,
                chunks: Vec::new(),
            },
        )?;
        assert!(read_canonical_edge_geometries(&dir).is_err());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn chunked_place_layer_export_writes_manifest_and_chunks() {
        let output_dir = crate::test_util::unique_temp_path("aetrain-places-test");
        fs::create_dir_all(&output_dir).expect("output dir should be created");
        let artifact = RuntimePlaceLayerArtifact {
            schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
            layer_id: "service_places".to_string(),
            places: vec![RuntimePlaceRecord {
                place_id: "service-saint-mesmin-abc123".to_string(),
                role: RuntimePlaceRole::ReplacementBusStop,
                display_name: "Saint-Mesmin".to_string(),
                country_code: Some("FR".to_string()),
                lat_e5: 4_850_000,
                lon_e5: 355_000,
                linked_city_id: None,
                linked_city_index: None,
                linked_station_id: None,
                wikidata_qid: None,
                population: None,
                source_ids: vec!["sncf".to_string()],
                source_stop_ids: vec!["StopPoint:OCECar TER-saint-mesmin".to_string()],
                service_pattern_count: 2,
            }],
        };

        export_chunked_place_layer(&output_dir, "service-places", &artifact)
            .expect("chunked place layer should write");

        let manifest: ChunkedPlaceLayerManifest =
            read_json(&output_dir.join("service-places.manifest.json"))
                .expect("manifest should load");
        assert_eq!(manifest.layer_id, "service_places");
        assert_eq!(manifest.total_place_count, 1);
        assert_eq!(manifest.replacement_bus_stop_count, 1);
        assert_eq!(manifest.chunks.len(), 1);

        let restored: Vec<RuntimePlaceRecord> =
            read_json(&output_dir.join(&manifest.chunks[0].file)).expect("chunk should load");
        assert_eq!(restored, artifact.places);

        let _ = fs::remove_dir_all(output_dir);
    }

    #[test]
    fn chunked_service_pattern_export_writes_manifest_and_chunks() {
        let output_dir = crate::test_util::unique_temp_path("aetrain-services-test");
        fs::create_dir_all(&output_dir).expect("output dir should be created");
        let services = ServicePatternArtifact {
            schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
            patterns: vec![
                test_service_pattern(0, ServicePatternMode::Rail),
                test_service_pattern(1, ServicePatternMode::ReplacementBus),
                test_service_pattern(2, ServicePatternMode::Rail),
            ],
        };

        export_chunked_service_patterns(&output_dir, &services)
            .expect("chunked service patterns should write");

        let manifest: ChunkedServicePatternManifest =
            read_json(&output_dir.join("services.manifest.json")).expect("manifest should load");
        assert_eq!(manifest.total_pattern_count, 3);
        assert_eq!(manifest.rail_pattern_count, 2);
        assert_eq!(manifest.replacement_bus_pattern_count, 1);
        assert!(!manifest.chunks.is_empty());

        let mut restored = Vec::<ServicePatternRecord>::new();
        for chunk in &manifest.chunks {
            let mut patterns: Vec<ServicePatternRecord> =
                read_json(&output_dir.join(&chunk.file)).expect("chunk should load");
            assert_eq!(patterns.len(), chunk.pattern_count);
            restored.append(&mut patterns);
        }
        assert_eq!(restored, services.patterns);

        let _ = fs::remove_dir_all(output_dir);
    }
}

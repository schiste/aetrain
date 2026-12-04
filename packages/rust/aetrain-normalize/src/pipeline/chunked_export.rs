use super::*;

pub(super) fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value).context("failed to serialize JSON output")?;
    fs::write(path, bytes).with_context(|| format!("failed to write {}", path.display()))
}

pub(super) fn write_json_compact(path: &Path, value: &(impl Serialize + ?Sized)) -> Result<()> {
    let bytes = serde_json::to_vec(value).context("failed to serialize compact JSON output")?;
    fs::write(path, bytes).with_context(|| format!("failed to write {}", path.display()))
}

pub(super) fn export_chunked_edge_geometries(
    output_dir: &Path,
    edge_geometries: &EdgeGeometryArtifact,
) -> Result<()> {
    let chunk_ranges = chunk_edge_geometry_ranges(
        &edge_geometries.geometries,
        WEB_DEBUG_EDGE_GEOMETRY_CHUNK_TARGET_BYTES,
    )?;
    let chunk_dir = output_dir.join("edge-geometries");
    recreate_dir(&chunk_dir)?;

    let mut manifest = ChunkedEdgeGeometryManifest {
        version: 1,
        total_geometry_count: edge_geometries.geometries.len(),
        chunk_target_bytes: WEB_DEBUG_EDGE_GEOMETRY_CHUNK_TARGET_BYTES,
        chunks: Vec::with_capacity(chunk_ranges.len()),
    };

    for (chunk_index, range) in chunk_ranges.iter().enumerate() {
        let file_name = format!("chunk-{chunk_index:04}.json");
        let relative_file = format!("edge-geometries/{file_name}");
        let chunk_path = chunk_dir.join(&file_name);
        write_json_compact(&chunk_path, &edge_geometries.geometries[range.clone()])?;
        manifest.chunks.push(ChunkedEdgeGeometryManifestChunk {
            file: relative_file,
            geometry_count: range.len(),
        });
    }

    write_json(&output_dir.join("edge-geometries.manifest.json"), &manifest)?;
    Ok(())
}

pub(super) fn read_canonical_edge_geometries(canonical_dir: &Path) -> Result<EdgeGeometryArtifact> {
    let manifest_path = canonical_dir.join("edge-geometries.manifest.json");
    if !manifest_path.exists() {
        return read_json::<EdgeGeometryArtifact>(&canonical_dir.join("edge-geometries.json"));
    }

    let manifest: ChunkedEdgeGeometryManifest = read_json(&manifest_path)?;
    let mut geometries = Vec::with_capacity(manifest.total_geometry_count);
    for chunk in &manifest.chunks {
        let chunk_path = canonical_dir.join(&chunk.file);
        let mut chunk_geometries = read_json::<Vec<EdgeGeometryRecord>>(&chunk_path)
            .with_context(|| format!("failed to load edge geometry chunk {}", chunk.file))?;
        if chunk_geometries.len() != chunk.geometry_count {
            bail!(
                "edge geometry chunk {} has {} records but manifest declares {}",
                chunk.file,
                chunk_geometries.len(),
                chunk.geometry_count
            );
        }
        geometries.append(&mut chunk_geometries);
    }
    if geometries.len() != manifest.total_geometry_count {
        bail!(
            "chunked edge geometry manifest declares {} records but chunks contain {}",
            manifest.total_geometry_count,
            geometries.len()
        );
    }

    Ok(EdgeGeometryArtifact { geometries })
}

pub(super) fn export_chunked_web_runtime_route_geometries(
    output_dir: &Path,
    route_geometries: &RuntimeEdgeGeometryArtifact,
) -> Result<()> {
    let chunk_ranges = chunk_runtime_route_geometry_ranges(
        &route_geometries.geometries,
        WEB_RUNTIME_ROUTE_GEOMETRY_CHUNK_TARGET_BYTES,
    )?;
    let chunk_dir = output_dir.join("route-geometries");
    recreate_dir(&chunk_dir)?;

    let mut manifest = ChunkedRouteGeometryManifest {
        version: 1,
        total_geometry_count: route_geometries.geometries.len(),
        chunk_target_bytes: WEB_RUNTIME_ROUTE_GEOMETRY_CHUNK_TARGET_BYTES,
        chunks: Vec::with_capacity(chunk_ranges.len()),
    };

    for (chunk_index, range) in chunk_ranges.iter().enumerate() {
        let file_name = format!("chunk-{chunk_index:04}.json");
        let relative_file = format!("route-geometries/{file_name}");
        let chunk_path = chunk_dir.join(&file_name);
        write_json_compact(&chunk_path, &route_geometries.geometries[range.clone()])?;
        manifest.chunks.push(ChunkedRouteGeometryManifestChunk {
            file: relative_file,
            geometry_count: range.len(),
        });
    }

    write_json(
        &output_dir.join("route-geometries.manifest.json"),
        &manifest,
    )?;
    Ok(())
}

pub(super) fn export_chunked_service_patterns(
    output_dir: &Path,
    services: &ServicePatternArtifact,
) -> Result<()> {
    let chunk_ranges = chunk_service_pattern_ranges(
        &services.patterns,
        WEB_RUNTIME_SERVICE_PATTERN_CHUNK_TARGET_BYTES,
    )?;
    let chunk_dir = output_dir.join("services");
    recreate_dir(&chunk_dir)?;

    let total_counts = service_pattern_mode_counts(&services.patterns);
    let mut manifest = ChunkedServicePatternManifest {
        version: 1,
        schema_version: services.schema_version,
        total_pattern_count: services.patterns.len(),
        rail_pattern_count: total_counts.rail,
        replacement_bus_pattern_count: total_counts.replacement_bus,
        chunk_target_bytes: WEB_RUNTIME_SERVICE_PATTERN_CHUNK_TARGET_BYTES,
        chunks: Vec::with_capacity(chunk_ranges.len()),
    };

    for (chunk_index, range) in chunk_ranges.iter().enumerate() {
        let file_name = format!("chunk-{chunk_index:04}.json");
        let relative_file = format!("services/{file_name}");
        let chunk_path = chunk_dir.join(&file_name);
        let patterns = &services.patterns[range.clone()];
        let chunk_counts = service_pattern_mode_counts(patterns);
        write_json_compact(&chunk_path, patterns)?;
        manifest.chunks.push(ChunkedServicePatternManifestChunk {
            file: relative_file,
            pattern_count: range.len(),
            rail_pattern_count: chunk_counts.rail,
            replacement_bus_pattern_count: chunk_counts.replacement_bus,
        });
    }

    write_json(&output_dir.join("services.manifest.json"), &manifest)?;
    Ok(())
}

pub(super) fn export_chunked_place_layer(
    output_dir: &Path,
    layer_dir_name: &str,
    artifact: &RuntimePlaceLayerArtifact,
) -> Result<()> {
    let chunk_ranges =
        chunk_place_record_ranges(&artifact.places, WEB_RUNTIME_PLACE_LAYER_CHUNK_TARGET_BYTES)?;
    let chunk_dir = output_dir.join(layer_dir_name);
    recreate_dir(&chunk_dir)?;

    let total_counts = runtime_place_role_counts(&artifact.places);
    let mut manifest = ChunkedPlaceLayerManifest {
        version: 1,
        schema_version: artifact.schema_version,
        layer_id: artifact.layer_id.clone(),
        total_place_count: artifact.places.len(),
        rail_city_count: total_counts.rail_city,
        replacement_bus_stop_count: total_counts.replacement_bus_stop,
        registry_place_count: total_counts.registry_place,
        chunk_target_bytes: WEB_RUNTIME_PLACE_LAYER_CHUNK_TARGET_BYTES,
        chunks: Vec::with_capacity(chunk_ranges.len()),
    };

    for (chunk_index, range) in chunk_ranges.iter().enumerate() {
        let file_name = format!("chunk-{chunk_index:04}.json");
        let relative_file = format!("{layer_dir_name}/{file_name}");
        let chunk_path = chunk_dir.join(&file_name);
        let places = &artifact.places[range.clone()];
        let chunk_counts = runtime_place_role_counts(places);
        write_json_compact(&chunk_path, places)?;
        manifest.chunks.push(ChunkedPlaceLayerManifestChunk {
            file: relative_file,
            place_count: range.len(),
            rail_city_count: chunk_counts.rail_city,
            replacement_bus_stop_count: chunk_counts.replacement_bus_stop,
            registry_place_count: chunk_counts.registry_place,
        });
    }

    write_json(
        &output_dir.join(format!("{layer_dir_name}.manifest.json")),
        &manifest,
    )?;
    Ok(())
}

pub(super) fn chunk_edge_geometry_ranges(
    geometries: &[EdgeGeometryRecord],
    max_bytes: usize,
) -> Result<Vec<std::ops::Range<usize>>> {
    chunk_serialized_record_ranges(geometries, max_bytes, "edge geometry")
}

pub(super) fn chunk_runtime_route_geometry_ranges(
    geometries: &[RuntimeEdgeGeometryRecord],
    max_bytes: usize,
) -> Result<Vec<std::ops::Range<usize>>> {
    chunk_serialized_record_ranges(geometries, max_bytes, "runtime route geometry")
}

pub(super) fn chunk_service_pattern_ranges(
    patterns: &[ServicePatternRecord],
    max_bytes: usize,
) -> Result<Vec<std::ops::Range<usize>>> {
    chunk_serialized_record_ranges(patterns, max_bytes, "service pattern")
}

pub(super) fn chunk_place_record_ranges(
    places: &[RuntimePlaceRecord],
    max_bytes: usize,
) -> Result<Vec<std::ops::Range<usize>>> {
    chunk_serialized_record_ranges(places, max_bytes, "runtime place")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ServicePatternModeCounts {
    pub(super) rail: usize,
    pub(super) replacement_bus: usize,
}

pub(super) fn service_pattern_mode_counts(
    patterns: &[ServicePatternRecord],
) -> ServicePatternModeCounts {
    let mut counts = ServicePatternModeCounts::default();
    for pattern in patterns {
        match &pattern.mode {
            ServicePatternMode::Rail => counts.rail += 1,
            ServicePatternMode::ReplacementBus => counts.replacement_bus += 1,
        }
    }
    counts
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct RuntimePlaceRoleCounts {
    pub(super) rail_city: usize,
    pub(super) replacement_bus_stop: usize,
    pub(super) registry_place: usize,
}

pub(super) fn runtime_place_role_counts(places: &[RuntimePlaceRecord]) -> RuntimePlaceRoleCounts {
    let mut counts = RuntimePlaceRoleCounts::default();
    for place in places {
        match &place.role {
            RuntimePlaceRole::RailCity => counts.rail_city += 1,
            RuntimePlaceRole::ReplacementBusStop => counts.replacement_bus_stop += 1,
            RuntimePlaceRole::RegistryPlace => counts.registry_place += 1,
        }
    }
    counts
}

pub(super) fn chunk_serialized_record_ranges<T: Serialize>(
    geometries: &[T],
    max_bytes: usize,
    label: &str,
) -> Result<Vec<std::ops::Range<usize>>> {
    if geometries.is_empty() {
        return Ok(Vec::new());
    }

    let mut ranges = Vec::new();
    let mut chunk_start = 0usize;
    let mut chunk_bytes = 2usize;

    for (index, geometry) in geometries.iter().enumerate() {
        let geometry_bytes = serde_json::to_vec(geometry)
            .with_context(|| format!("failed to size {label} record for chunking"))?
            .len();
        let separator_bytes = usize::from(index > chunk_start);
        if index > chunk_start && chunk_bytes + separator_bytes + geometry_bytes > max_bytes {
            ranges.push(chunk_start..index);
            chunk_start = index;
            chunk_bytes = 2 + geometry_bytes;
            continue;
        }
        chunk_bytes += separator_bytes + geometry_bytes;
    }

    ranges.push(chunk_start..geometries.len());
    Ok(ranges)
}

pub(super) fn recreate_dir(path: &Path) -> Result<()> {
    if path.exists() {
        fs::remove_dir_all(path).with_context(|| format!("failed to remove {}", path.display()))?;
    }
    fs::create_dir_all(path).with_context(|| format!("failed to create {}", path.display()))
}

pub(super) fn copy_dir_contents(source_dir: &Path, destination: &Path) -> Result<()> {
    for entry in fs::read_dir(source_dir)
        .with_context(|| format!("failed to read {}", source_dir.display()))?
    {
        let entry =
            entry.with_context(|| format!("failed to read entry in {}", source_dir.display()))?;
        let source_path = entry.path();
        let destination_path = destination.join(entry.file_name());
        if entry
            .file_type()
            .with_context(|| format!("failed to inspect {}", source_path.display()))?
            .is_dir()
        {
            fs::create_dir_all(&destination_path)
                .with_context(|| format!("failed to create {}", destination_path.display()))?;
            copy_dir_contents(&source_path, &destination_path)?;
            continue;
        }
        fs::copy(&source_path, &destination_path).with_context(|| {
            format!(
                "failed to copy {} into {}",
                source_path.display(),
                destination_path.display()
            )
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::test_support::*;
    use aetrain_dataset::{
        EdgeGeometryArtifact, EdgeGeometryRecord, EdgeGeometrySource, PolylinePointE5,
        ServicePatternMode,
    };
    use aetrain_domain::CityId;

    #[test]
    fn edge_geometry_chunking_splits_large_artifacts() {
        let geometries = (0..6)
            .map(|index| EdgeGeometryRecord {
                from_city_id: CityId::new(format!("city-{index}-fr")).expect("valid city id"),
                to_city_id: CityId::new(format!("city-{}-fr", index + 1)).expect("valid city id"),
                points: vec![
                    PolylinePointE5 {
                        lat_e5: 4_800_000 + index,
                        lon_e5: 200_000 + index,
                    },
                    PolylinePointE5 {
                        lat_e5: 4_810_000 + index,
                        lon_e5: 210_000 + index,
                    },
                ],
                source: EdgeGeometrySource::StraightLineFallback,
                provenance: vec!["test:R1".to_string()],
            })
            .collect::<Vec<_>>();

        let chunk_ranges =
            chunk_edge_geometry_ranges(&geometries, 250).expect("chunking should succeed");
        assert!(chunk_ranges.len() > 1);
        assert_eq!(
            chunk_ranges.iter().map(|range| range.len()).sum::<usize>(),
            geometries.len()
        );
    }

    #[test]
    fn service_pattern_chunking_splits_large_artifacts() {
        let patterns = (0..8)
            .map(|index| test_service_pattern(index, ServicePatternMode::Rail))
            .collect::<Vec<_>>();

        let chunk_ranges =
            chunk_service_pattern_ranges(&patterns, 700).expect("chunking should succeed");

        assert!(chunk_ranges.len() > 1);
        assert_eq!(
            chunk_ranges.iter().map(|range| range.len()).sum::<usize>(),
            patterns.len()
        );
    }

    #[test]
    fn chunked_edge_geometry_reader_loads_manifest_artifacts() {
        let canonical_dir = crate::test_util::unique_temp_path("aetrain-edge-geometry-test");
        fs::create_dir_all(&canonical_dir).expect("canonical dir should be created");
        let edge_geometries = EdgeGeometryArtifact {
            geometries: vec![EdgeGeometryRecord {
                from_city_id: CityId::new("paris-fr").expect("valid city id"),
                to_city_id: CityId::new("lyon-fr").expect("valid city id"),
                points: vec![
                    PolylinePointE5 {
                        lat_e5: 4_800_000,
                        lon_e5: 200_000,
                    },
                    PolylinePointE5 {
                        lat_e5: 4_810_000,
                        lon_e5: 210_000,
                    },
                ],
                source: EdgeGeometrySource::StraightLineFallback,
                provenance: vec!["test".to_string()],
            }],
        };
        export_chunked_edge_geometries(&canonical_dir, &edge_geometries)
            .expect("chunked edge geometries should write");

        let restored =
            read_canonical_edge_geometries(&canonical_dir).expect("chunked geometries should load");

        assert_eq!(restored, edge_geometries);

        let _ = fs::remove_dir_all(canonical_dir);
    }

    #[test]
    fn runtime_route_geometry_chunking_splits_large_artifacts() {
        let geometries = (0..6)
            .map(|index| RuntimeEdgeGeometryRecord {
                from_city_index: index as u32,
                to_city_index: index as u32 + 1,
                points: vec![
                    PolylinePointE5 {
                        lat_e5: 4_800_000 + index,
                        lon_e5: 200_000 + index,
                    },
                    PolylinePointE5 {
                        lat_e5: 4_810_000 + index,
                        lon_e5: 210_000 + index,
                    },
                ],
                source: EdgeGeometrySource::StraightLineFallback,
            })
            .collect::<Vec<_>>();

        let chunk_ranges =
            chunk_runtime_route_geometry_ranges(&geometries, 180).expect("chunking should succeed");
        assert!(chunk_ranges.len() > 1);
        assert_eq!(
            chunk_ranges.iter().map(|range| range.len()).sum::<usize>(),
            geometries.len()
        );
    }
}

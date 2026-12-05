use super::*;

pub(super) fn export_web_debug_bundle(
    output_dir: &Path,
    meta: &DatasetMeta,
    canonical: &DatasetBundle,
    edge_geometries: &Option<EdgeGeometryArtifact>,
    services: &ServicePatternArtifact,
    registry_overlay: Option<&RegistryCanonicalBundle>,
    attribution: &PipelineAttributionFile,
) -> Result<()> {
    let edge_geometries = resolved_edge_geometries(canonical, edge_geometries)?;
    let city_rail_profiles =
        build_city_rail_profile_artifact(&canonical.cities, &canonical.stations, &edge_geometries);
    let station_complexes = build_station_complex_artifact(&canonical.stations);
    let station_rail_anchors = build_station_rail_anchor_artifact(&canonical.stations);
    let web_cities = build_web_debug_city_records(&canonical.cities, &city_rail_profiles);
    let city_index_by_id = canonical
        .cities
        .iter()
        .enumerate()
        .map(|(index, city)| (city.city_id.clone(), index as u32))
        .collect::<HashMap<_, _>>();
    let station_artifact = build_runtime_station_artifact(canonical, &city_index_by_id)?;
    let service_places = build_runtime_service_place_layer(canonical, services, &city_index_by_id)?;
    let registry_places =
        build_runtime_registry_place_layer(canonical, registry_overlay, &city_index_by_id)?;
    write_json(
        &output_dir.join("meta.json"),
        &WebDebugDatasetMeta::from_dataset_meta(meta),
    )?;
    write_json(&output_dir.join("cities.json"), &web_cities)?;
    // Boot-time edges stay compact; frequency/operators live in edge-details.json.
    write_json(
        &output_dir.join("edges.json"),
        &crate::edge_enrichment::compact_edges_for_boot(&canonical.edges),
    )?;
    write_json(&output_dir.join("stations.json"), &station_artifact)?;
    write_json(
        &output_dir.join("station-complexes.json"),
        &station_complexes,
    )?;
    write_json(
        &output_dir.join("station-rail-anchors.json"),
        &station_rail_anchors,
    )?;
    export_chunked_edge_geometries(output_dir, &edge_geometries)?;
    export_chunked_service_patterns(output_dir, services)?;
    export_chunked_place_layer(output_dir, "service-places", &service_places)?;
    export_chunked_place_layer(output_dir, "registry-places", &registry_places)?;
    write_json(
        &output_dir.join("city-rail-profiles.json"),
        &city_rail_profiles,
    )?;
    write_json(&output_dir.join("attribution.json"), attribution)?;
    Ok(())
}

pub(super) fn export_web_runtime_bundle(
    output_dir: &Path,
    canonical: &DatasetBundle,
    edge_geometries: &Option<EdgeGeometryArtifact>,
    services: &ServicePatternArtifact,
    registry_overlay: Option<&RegistryCanonicalBundle>,
    attribution: &PipelineAttributionFile,
) -> Result<()> {
    let edge_geometries = resolved_edge_geometries(canonical, edge_geometries)?;
    let station_complexes = build_station_complex_artifact(&canonical.stations);
    let station_rail_anchors = build_station_rail_anchor_artifact(&canonical.stations);
    let city_index_by_id = canonical
        .cities
        .iter()
        .enumerate()
        .map(|(index, city)| (city.city_id.clone(), index as u32))
        .collect::<HashMap<_, _>>();
    let service_places = build_runtime_service_place_layer(canonical, services, &city_index_by_id)?;
    let registry_places =
        build_runtime_registry_place_layer(canonical, registry_overlay, &city_index_by_id)?;
    let (runtime_bundle, station_artifact, runtime_edge_geometries) =
        build_web_runtime_bundle(canonical, &edge_geometries)?;
    write_json(&output_dir.join("meta.json"), &runtime_bundle.meta)?;
    write_json(
        &output_dir.join("countries.json"),
        &runtime_bundle.countries,
    )?;
    write_json(&output_dir.join("cities.json"), &runtime_bundle.cities)?;
    write_json(&output_dir.join("graph.json"), &runtime_bundle.graph)?;
    write_json(&output_dir.join("aliases.json"), &runtime_bundle.aliases)?;
    write_json(&output_dir.join("stations.json"), &station_artifact)?;
    write_json(
        &output_dir.join("station-complexes.json"),
        &station_complexes,
    )?;
    write_json(
        &output_dir.join("station-rail-anchors.json"),
        &station_rail_anchors,
    )?;
    export_chunked_web_runtime_route_geometries(output_dir, &runtime_edge_geometries)?;
    export_chunked_service_patterns(output_dir, services)?;
    export_chunked_place_layer(output_dir, "service-places", &service_places)?;
    export_chunked_place_layer(output_dir, "registry-places", &registry_places)?;
    write_json(&output_dir.join("attribution.json"), attribution)?;
    Ok(())
}

pub(super) fn build_web_debug_city_records(
    cities: &[City],
    city_rail_profiles: &PipelineCityRailProfileArtifact,
) -> Vec<WebDebugCityRecord> {
    let profile_by_city_id = city_rail_profiles
        .profiles
        .iter()
        .map(|profile| (profile.city_id.clone(), profile.clone()))
        .collect::<BTreeMap<_, _>>();

    cities
        .iter()
        .map(|city| {
            let rail_profile = profile_by_city_id
                .get(&city.city_id)
                .cloned()
                .unwrap_or_else(|| fallback_city_rail_profile(city));
            WebDebugCityRecord {
                city_id: city.city_id.clone(),
                slug: city.slug.clone(),
                display_name: city.display_name.clone(),
                country_code: city.country_code.clone(),
                location: city.location,
                map_location: rail_profile.map_location,
                wikidata_qid: city.wikidata_qid.clone(),
                population: city.population,
                interest_score: city.interest_score,
                station_ids: city.station_ids.clone(),
                aliases: city.aliases.clone(),
            }
        })
        .collect()
}

pub(super) fn build_web_runtime_bundle(
    canonical: &DatasetBundle,
    edge_geometries: &EdgeGeometryArtifact,
) -> Result<(
    RuntimeDatasetBundle,
    RuntimeStationArtifact,
    RuntimeEdgeGeometryArtifact,
)> {
    let mut country_index_by_code = BTreeMap::<String, u16>::new();
    let mut countries = Vec::<RuntimeCountryRecord>::new();
    for city in &canonical.cities {
        if country_index_by_code.contains_key(&city.country_code) {
            continue;
        }
        let index = countries.len() as u16;
        country_index_by_code.insert(city.country_code.clone(), index);
        countries.push(RuntimeCountryRecord {
            code: city.country_code.clone(),
            display_name: country_display_name(&city.country_code),
        });
    }

    let city_index_by_id = canonical
        .cities
        .iter()
        .enumerate()
        .map(|(index, city)| (city.city_id.clone(), index as u32))
        .collect::<HashMap<_, _>>();

    let cities = canonical
        .cities
        .iter()
        .map(|city| {
            let country_index =
                *country_index_by_code
                    .get(&city.country_code)
                    .with_context(|| {
                        format!(
                            "city {} has country code {:?} missing from the runtime country table",
                            city.city_id, city.country_code
                        )
                    })?;
            Ok(aetrain_dataset::RuntimeCityRecord {
                city_id: city.city_id.clone(),
                slug: city.slug.clone(),
                display_name: city.display_name.clone(),
                country_index,
                lat_e5: scale_coord_e5(city.location.lat())?,
                lon_e5: scale_coord_e5(city.location.lon())?,
                population: city
                    .population
                    .map(|value| value.min(u32::MAX as u64) as u32),
                interest_score: city.interest_score,
                map_rank: Some(compute_map_rank(city)),
            })
        })
        .collect::<Result<Vec<_>>>()?;

    let graph = build_runtime_graph(canonical, &city_index_by_id)?;
    let aliases = build_runtime_alias_index(canonical, &city_index_by_id)?;
    let station_artifact = build_runtime_station_artifact(canonical, &city_index_by_id)?;
    let edge_geometry_artifact =
        build_runtime_edge_geometry_artifact(edge_geometries, &city_index_by_id)?;
    let city_count = cities.len();
    let meta = RuntimeDatasetMeta::from_canonical(
        &canonical.meta,
        countries.len() as u16,
        city_count as u32,
        graph.edge_count() as u32,
        aliases.records.len() as u32,
    );
    let runtime_bundle = RuntimeDatasetBundle {
        meta,
        countries,
        cities,
        graph,
        aliases,
    };
    runtime_bundle
        .validate()
        .map_err(|error| anyhow::anyhow!("runtime web bundle validation failed: {error:?}"))?;
    edge_geometry_artifact
        .validate(city_count)
        .map_err(|error| anyhow::anyhow!("runtime route geometry validation failed: {error:?}"))?;

    Ok((runtime_bundle, station_artifact, edge_geometry_artifact))
}

pub(super) fn build_runtime_graph(
    canonical: &DatasetBundle,
    city_index_by_id: &HashMap<aetrain_domain::CityId, u32>,
) -> Result<RuntimeGraph> {
    let city_count = canonical.cities.len();
    let mut outgoing = vec![Vec::<(u32, u16, u8)>::new(); city_count];
    for (edge_index, edge) in canonical.edges.iter().enumerate() {
        let from_index = *city_index_by_id
            .get(&edge.from_city_id)
            .with_context(|| format!("missing from_city_id {}", edge.from_city_id))?
            as usize;
        let to_index = *city_index_by_id
            .get(&edge.to_city_id)
            .with_context(|| format!("missing to_city_id {}", edge.to_city_id))?;
        let duration_min = RuntimeGraph::checked_duration_min(edge_index, edge.duration_min)
            .map_err(|error| {
                anyhow!(
                    "edge {} -> {} has duration {} min that does not fit the runtime graph: {error:?}",
                    edge.from_city_id,
                    edge.to_city_id,
                    edge.duration_min
                )
            })?;
        outgoing[from_index].push((to_index, duration_min, encode_mode_flags(edge)));
    }

    let mut edge_offsets = Vec::with_capacity(city_count + 1);
    let mut edge_targets = Vec::new();
    let mut edge_durations_min = Vec::new();
    let mut edge_mode_flags = Vec::new();
    edge_offsets.push(0);
    for edges in &mut outgoing {
        edges.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
        for (target, duration, mode_flags) in edges {
            edge_targets.push(*target);
            edge_durations_min.push(*duration);
            edge_mode_flags.push(*mode_flags);
        }
        edge_offsets.push(edge_targets.len() as u32);
    }

    Ok(RuntimeGraph {
        edge_offsets,
        edge_targets,
        edge_durations_min,
        edge_mode_flags,
    })
}

pub(super) fn build_runtime_alias_index(
    canonical: &DatasetBundle,
    city_index_by_id: &HashMap<aetrain_domain::CityId, u32>,
) -> Result<RuntimeAliasIndex> {
    let mut records = canonical
        .aliases
        .iter()
        .map(|alias| {
            let city_index = *city_index_by_id
                .get(&alias.city_id)
                .with_context(|| format!("missing alias city_id {}", alias.city_id))?;
            Ok(RuntimeAliasRecord {
                normalized_alias: alias.alias.clone(),
                city_index,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    records.sort_by(|left, right| {
        left.normalized_alias
            .cmp(&right.normalized_alias)
            .then_with(|| left.city_index.cmp(&right.city_index))
    });
    Ok(RuntimeAliasIndex { records })
}

pub(super) fn build_runtime_station_artifact(
    canonical: &DatasetBundle,
    city_index_by_id: &HashMap<aetrain_domain::CityId, u32>,
) -> Result<RuntimeStationArtifact> {
    let stations = canonical
        .stations
        .iter()
        .map(|station| {
            let city_index = *city_index_by_id
                .get(&station.city_id)
                .with_context(|| format!("missing station city_id {}", station.city_id))?;
            Ok(RuntimeStationRecord {
                station_id: station.station_id.as_str().to_string(),
                city_index,
                display_name: station.display_name.clone(),
                lat_e5: scale_coord_e5(station.location.lat())?,
                lon_e5: scale_coord_e5(station.location.lon())?,
                rail_anchor_lat_e5: station
                    .rail_anchor_location
                    .map(|point| scale_coord_e5(point.lat()))
                    .transpose()?,
                rail_anchor_lon_e5: station
                    .rail_anchor_location
                    .map(|point| scale_coord_e5(point.lon()))
                    .transpose()?,
                station_kind: station.station_kind.as_str().to_string(),
                station_scope: station.station_scope.as_str().to_string(),
                station_complex_id: station.station_complex_id.clone(),
                wikidata_qid: station.wikidata_qid.clone(),
                uic_code: station.uic_code.clone(),
                prominence: station.prominence,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(RuntimeStationArtifact { stations })
}

pub(super) fn build_runtime_edge_geometry_artifact(
    edge_geometries: &EdgeGeometryArtifact,
    city_index_by_id: &HashMap<aetrain_domain::CityId, u32>,
) -> Result<RuntimeEdgeGeometryArtifact> {
    let geometries = edge_geometries
        .geometries
        .iter()
        .map(|geometry| {
            let from_city_index =
                *city_index_by_id
                    .get(&geometry.from_city_id)
                    .with_context(|| {
                        format!(
                            "missing route geometry from_city_id {}",
                            geometry.from_city_id
                        )
                    })?;
            let to_city_index = *city_index_by_id
                .get(&geometry.to_city_id)
                .with_context(|| {
                    format!("missing route geometry to_city_id {}", geometry.to_city_id)
                })?;
            Ok(RuntimeEdgeGeometryRecord {
                from_city_index,
                to_city_index,
                points: geometry.points.clone(),
                source: geometry.source.clone(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(RuntimeEdgeGeometryArtifact { geometries })
}

pub(super) fn resolved_edge_geometries(
    canonical: &DatasetBundle,
    edge_geometries: &Option<EdgeGeometryArtifact>,
) -> Result<EdgeGeometryArtifact> {
    if let Some(edge_geometries) = edge_geometries {
        return Ok(edge_geometries.clone());
    }

    let city_by_id = canonical
        .cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<HashMap<_, _>>();
    let geometries = canonical
        .edges
        .iter()
        .map(|edge| {
            let from_city = city_by_id
                .get(&edge.from_city_id)
                .with_context(|| format!("missing from city {}", edge.from_city_id))?;
            let to_city = city_by_id
                .get(&edge.to_city_id)
                .with_context(|| format!("missing to city {}", edge.to_city_id))?;
            Ok(EdgeGeometryRecord {
                from_city_id: edge.from_city_id.clone(),
                to_city_id: edge.to_city_id.clone(),
                points: vec![
                    PolylinePointE5 {
                        lat_e5: scale_coord_e5(from_city.location.lat())?,
                        lon_e5: scale_coord_e5(from_city.location.lon())?,
                    },
                    PolylinePointE5 {
                        lat_e5: scale_coord_e5(to_city.location.lat())?,
                        lon_e5: scale_coord_e5(to_city.location.lon())?,
                    },
                ],
                source: EdgeGeometrySource::StraightLineFallback,
                provenance: edge.provenance.clone(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(EdgeGeometryArtifact { geometries })
}

pub(super) fn scale_coord_e5(value: f64) -> Result<i32> {
    let scaled = (value * 100_000.0).round();
    if scaled < i32::MIN as f64 || scaled > i32::MAX as f64 {
        bail!("coordinate {value} is out of i32 e5 range");
    }
    Ok(scaled as i32)
}

pub(super) fn compute_map_rank(city: &aetrain_domain::City) -> u16 {
    let population_rank = city
        .population
        .map(|value| (value / 100_000).min(u16::MAX as u64) as u16)
        .unwrap_or(0);
    let interest_rank = city.interest_score.unwrap_or(0) as u16 * 10;
    population_rank
        .max(interest_rank)
        .max(city.station_ids.len() as u16)
}

pub(super) fn encode_mode_flags(edge: &aetrain_domain::TravelEdge) -> u8 {
    let mut flags = 0u8;
    match edge.service_kind {
        ServiceKind::Rail => flags |= 0b0000_0001,
        ServiceKind::Ferry => flags |= 0b0000_0010,
    }
    // Bits 2..=4 are the original coarse classes and keep their meaning for
    // old readers; the finer classes add bits 5..=7 on top of their coarse
    // parent (high speed / inter-regional / sleeper are intercity products,
    // suburban is regional).
    match edge.service_class {
        ServiceClass::Intercity | ServiceClass::InterRegional => flags |= 0b0000_0100,
        ServiceClass::HighSpeed => flags |= 0b0000_0100 | 0b0010_0000,
        ServiceClass::Sleeper => flags |= 0b0000_0100 | 0b0100_0000,
        ServiceClass::Regional => flags |= 0b0000_1000,
        ServiceClass::Suburban => flags |= 0b0000_1000 | 0b1000_0000,
        ServiceClass::Ferry => flags |= 0b0001_0000,
    }
    flags
}

pub(super) fn country_display_name(country_code: &str) -> String {
    match country_code {
        "FR" => "France".to_string(),
        "ZZ" => "Imported".to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_dataset::{
        AliasRecord, DatasetMeta, EdgeGeometryArtifact, EdgeGeometryRecord, EdgeGeometrySource,
        PolylinePointE5,
    };
    use aetrain_domain::{City, CityId, Station, StationId, TravelEdge};

    #[test]
    fn compact_web_runtime_bundle_validates() {
        let canonical = DatasetBundle {
            meta: DatasetMeta::new("2026-05-08", "2026-05-08T18:00:00Z"),
            cities: vec![
                City {
                    city_id: CityId::new("paris-fr").expect("valid city id"),
                    slug: "paris".to_string(),
                    display_name: "Paris".to_string(),
                    country_code: "FR".to_string(),
                    location: crate::test_util::point(48.8566, 2.3522),
                    wikidata_qid: None,
                    population: Some(2_100_000),
                    interest_score: Some(10),
                    station_ids: vec![StationId::new("sncf-fr-8727100").expect("valid station id")],
                    aliases: vec!["Paris Nord".to_string()],
                },
                City {
                    city_id: CityId::new("lyon-fr").expect("valid city id"),
                    slug: "lyon".to_string(),
                    display_name: "Lyon".to_string(),
                    country_code: "FR".to_string(),
                    location: crate::test_util::point(45.764, 4.8357),
                    wikidata_qid: None,
                    population: Some(500_000),
                    interest_score: Some(7),
                    station_ids: vec![StationId::new("sncf-fr-8772319").expect("valid station id")],
                    aliases: Vec::new(),
                },
            ],
            stations: vec![
                Station {
                    station_id: StationId::new("sncf-fr-8727100").expect("valid station id"),
                    city_id: CityId::new("paris-fr").expect("valid city id"),
                    display_name: "Paris Nord".to_string(),
                    location: crate::test_util::point(48.8809, 2.3553),
                    rail_anchor_location: None,
                    station_kind: aetrain_domain::StationKind::MainlineRail,
                    station_scope: aetrain_domain::StationScope::CustomerStation,
                    station_complex_id: None,
                    wikidata_qid: None,
                    uic_code: Some("8727100".to_string()),
                    aliases: Vec::new(),
                    operators: Vec::new(),
                    networks: Vec::new(),
                    prominence: None,
                    source_refs: Vec::new(),
                },
                Station {
                    station_id: StationId::new("sncf-fr-8772319").expect("valid station id"),
                    city_id: CityId::new("lyon-fr").expect("valid city id"),
                    display_name: "Lyon Part Dieu".to_string(),
                    location: crate::test_util::point(45.7604, 4.8599),
                    rail_anchor_location: None,
                    station_kind: aetrain_domain::StationKind::MainlineRail,
                    station_scope: aetrain_domain::StationScope::CustomerStation,
                    station_complex_id: None,
                    wikidata_qid: None,
                    uic_code: Some("8772319".to_string()),
                    aliases: Vec::new(),
                    operators: Vec::new(),
                    networks: Vec::new(),
                    prominence: None,
                    source_refs: Vec::new(),
                },
            ],
            edges: vec![TravelEdge {
                from_city_id: CityId::new("paris-fr").expect("valid city id"),
                to_city_id: CityId::new("lyon-fr").expect("valid city id"),
                duration_min: 120,
                service_kind: ServiceKind::Rail,
                service_class: ServiceClass::Intercity,
                change_count_estimate: Some(0),
                itinerary: Default::default(),
                source_confidence: 100,
                provenance: vec!["test:R1".to_string()],
            }],
            aliases: vec![
                AliasRecord {
                    alias: "paris".to_string(),
                    city_id: CityId::new("paris-fr").expect("valid city id"),
                },
                AliasRecord {
                    alias: "lyon".to_string(),
                    city_id: CityId::new("lyon-fr").expect("valid city id"),
                },
            ],
        };

        let edge_geometries = EdgeGeometryArtifact {
            geometries: vec![EdgeGeometryRecord {
                from_city_id: CityId::new("paris-fr").expect("valid city id"),
                to_city_id: CityId::new("lyon-fr").expect("valid city id"),
                points: vec![
                    PolylinePointE5 {
                        lat_e5: 4_885_660,
                        lon_e5: 235_220,
                    },
                    PolylinePointE5 {
                        lat_e5: 4_576_400,
                        lon_e5: 483_570,
                    },
                ],
                source: EdgeGeometrySource::StraightLineFallback,
                provenance: vec!["test:R1".to_string()],
            }],
        };

        let (runtime_bundle, station_artifact, runtime_edge_geometries) =
            build_web_runtime_bundle(&canonical, &edge_geometries)
                .expect("runtime bundle should build");

        assert_eq!(runtime_bundle.countries.len(), 1);
        assert_eq!(runtime_bundle.cities.len(), 2);
        assert_eq!(runtime_bundle.graph.edge_count(), 1);
        assert_eq!(runtime_bundle.aliases.records.len(), 2);
        assert_eq!(station_artifact.stations.len(), 2);
        assert_eq!(runtime_edge_geometries.geometries.len(), 1);
        runtime_bundle
            .validate()
            .expect("runtime bundle should validate");
    }
}

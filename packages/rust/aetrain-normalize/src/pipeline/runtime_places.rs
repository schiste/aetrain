use super::*;

#[derive(Debug)]
pub(super) struct RuntimePlaceAccumulator {
    pub(super) place_id: String,
    pub(super) role: RuntimePlaceRole,
    pub(super) display_name: String,
    pub(super) country_code: Option<String>,
    pub(super) lat_e5: i32,
    pub(super) lon_e5: i32,
    pub(super) linked_city_id: Option<aetrain_domain::CityId>,
    pub(super) linked_city_index: Option<u32>,
    pub(super) linked_station_id: Option<aetrain_domain::StationId>,
    pub(super) wikidata_qid: Option<String>,
    pub(super) population: Option<u32>,
    pub(super) source_ids: BTreeSet<String>,
    pub(super) source_stop_ids: BTreeSet<String>,
    pub(super) pattern_ids: BTreeSet<String>,
}

pub(super) fn build_runtime_service_place_layer(
    canonical: &DatasetBundle,
    services: &ServicePatternArtifact,
    city_index_by_id: &HashMap<aetrain_domain::CityId, u32>,
) -> Result<RuntimePlaceLayerArtifact> {
    let cities_by_id = canonical
        .cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let stations_by_id = canonical
        .stations
        .iter()
        .map(|station| (station.station_id.clone(), station))
        .collect::<BTreeMap<_, _>>();
    let mut places = BTreeMap::<String, RuntimePlaceAccumulator>::new();

    for pattern in &services.patterns {
        if pattern.mode != ServicePatternMode::ReplacementBus {
            continue;
        }

        for stop in &pattern.stops {
            let key = format!("replacement_bus|{}|{}", pattern.source_id, stop.station_key);
            let linked_city = stop
                .city_id
                .as_ref()
                .and_then(|city_id| cities_by_id.get(city_id).copied())
                .or_else(|| {
                    stop.station_id
                        .as_ref()
                        .and_then(|station_id| stations_by_id.get(station_id))
                        .and_then(|station| cities_by_id.get(&station.city_id).copied())
                });
            let linked_station_id = stop.station_id.clone();
            let country_code = linked_city
                .map(|city| city.country_code.clone())
                .or_else(|| infer_country_code_from_service_stop(stop, pattern.source_id.as_str()));
            let place_id = runtime_place_id("service", &stop.display_name, &key);
            let entry = places
                .entry(key)
                .or_insert_with(|| RuntimePlaceAccumulator {
                    place_id,
                    role: RuntimePlaceRole::ReplacementBusStop,
                    display_name: stop.display_name.clone(),
                    country_code,
                    lat_e5: stop.lat_e5,
                    lon_e5: stop.lon_e5,
                    linked_city_id: linked_city.map(|city| city.city_id.clone()),
                    linked_city_index: linked_city
                        .and_then(|city| city_index_by_id.get(&city.city_id).copied()),
                    linked_station_id,
                    wikidata_qid: linked_city.and_then(|city| city.wikidata_qid.clone()),
                    population: linked_city
                        .and_then(|city| city.population)
                        .map(|value| value.min(u32::MAX as u64) as u32),
                    source_ids: BTreeSet::new(),
                    source_stop_ids: BTreeSet::new(),
                    pattern_ids: BTreeSet::new(),
                });
            entry.source_ids.insert(pattern.source_id.clone());
            entry.source_stop_ids.insert(stop.source_stop_id.clone());
            entry.pattern_ids.insert(pattern.pattern_id.clone());
        }
    }

    Ok(RuntimePlaceLayerArtifact {
        schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
        layer_id: "service_places".to_string(),
        places: places
            .into_values()
            .map(runtime_place_record_from_accumulator)
            .collect(),
    })
}

pub(super) fn build_runtime_registry_place_layer(
    canonical: &DatasetBundle,
    registry_overlay: Option<&RegistryCanonicalBundle>,
    city_index_by_id: &HashMap<aetrain_domain::CityId, u32>,
) -> Result<RuntimePlaceLayerArtifact> {
    let Some(registry_overlay) = registry_overlay else {
        return Ok(RuntimePlaceLayerArtifact {
            schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
            layer_id: "registry_places".to_string(),
            places: Vec::new(),
        });
    };

    let canonical_city_id_by_qid = canonical
        .cities
        .iter()
        .filter_map(|city| {
            city.wikidata_qid
                .as_ref()
                .map(|qid| (qid.clone(), city.city_id.clone()))
        })
        .collect::<BTreeMap<_, _>>();
    let canonical_city_by_id = canonical
        .cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();

    let mut places = Vec::<RuntimePlaceRecord>::with_capacity(registry_overlay.cities.len());
    for city in &registry_overlay.cities {
        let linked_city_id = if city_index_by_id.contains_key(&city.city_id) {
            Some(city.city_id.clone())
        } else {
            city.wikidata_qid
                .as_ref()
                .and_then(|qid| canonical_city_id_by_qid.get(qid).cloned())
        };
        let linked_city = linked_city_id
            .as_ref()
            .and_then(|city_id| canonical_city_by_id.get(city_id).copied());
        let source_ids = city
            .external_refs
            .iter()
            .map(|source_ref| source_ref.source_id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();

        places.push(RuntimePlaceRecord {
            place_id: format!("registry-{}", city.city_id),
            role: RuntimePlaceRole::RegistryPlace,
            display_name: city.display_name.clone(),
            country_code: Some(city.country_code.clone()),
            lat_e5: scale_coord_e5(city.map_anchor_point.lat())?,
            lon_e5: scale_coord_e5(city.map_anchor_point.lon())?,
            linked_city_id: linked_city_id.clone(),
            linked_city_index: linked_city_id
                .as_ref()
                .and_then(|city_id| city_index_by_id.get(city_id).copied()),
            linked_station_id: None,
            wikidata_qid: city
                .wikidata_qid
                .clone()
                .or_else(|| linked_city.and_then(|city| city.wikidata_qid.clone())),
            population: city
                .population
                .or_else(|| linked_city.and_then(|city| city.population))
                .map(|value| value.min(u32::MAX as u64) as u32),
            source_ids,
            source_stop_ids: Vec::new(),
            service_pattern_count: 0,
        });
    }

    places.sort_by(|left, right| {
        left.country_code
            .cmp(&right.country_code)
            .then_with(|| left.display_name.cmp(&right.display_name))
            .then_with(|| left.place_id.cmp(&right.place_id))
    });

    Ok(RuntimePlaceLayerArtifact {
        schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
        layer_id: "registry_places".to_string(),
        places,
    })
}

pub(super) fn runtime_place_record_from_accumulator(
    accumulator: RuntimePlaceAccumulator,
) -> RuntimePlaceRecord {
    RuntimePlaceRecord {
        place_id: accumulator.place_id,
        role: accumulator.role,
        display_name: accumulator.display_name,
        country_code: accumulator.country_code,
        lat_e5: accumulator.lat_e5,
        lon_e5: accumulator.lon_e5,
        linked_city_id: accumulator.linked_city_id,
        linked_city_index: accumulator.linked_city_index,
        linked_station_id: accumulator.linked_station_id,
        wikidata_qid: accumulator.wikidata_qid,
        population: accumulator.population,
        source_ids: accumulator.source_ids.into_iter().collect(),
        source_stop_ids: accumulator.source_stop_ids.into_iter().collect(),
        service_pattern_count: accumulator.pattern_ids.len().min(u32::MAX as usize) as u32,
    }
}

pub(super) fn infer_country_code_from_service_stop(
    stop: &ServicePatternStopRecord,
    source_id: &str,
) -> Option<String> {
    if let Some(station_id) = &stop.station_id
        && let Some(country_code) =
            infer_country_code_from_station_ids(std::slice::from_ref(station_id))
    {
        return Some(country_code);
    }

    infer_country_code_from_station_key(&stop.station_key)
        .or_else(|| infer_country_code_from_service_stop_id(&stop.source_stop_id))
        .or_else(|| infer_country_code_from_service_source_id(source_id))
}

pub(super) fn infer_country_code_from_service_stop_id(value: &str) -> Option<String> {
    let mut last_digit_group = String::new();
    let mut current_digit_group = String::new();
    for ch in value.chars() {
        if ch.is_ascii_digit() {
            current_digit_group.push(ch);
            continue;
        }
        if !current_digit_group.is_empty() {
            last_digit_group = std::mem::take(&mut current_digit_group);
        }
    }
    if !current_digit_group.is_empty() {
        last_digit_group = current_digit_group;
    }

    if last_digit_group.len() < 2 {
        return None;
    }

    infer_country_code_from_uic_code(&last_digit_group).map(str::to_string)
}

pub(super) fn infer_country_code_from_service_source_id(source_id: &str) -> Option<String> {
    if source_id.starts_with("sncf-fr-gtfs") {
        return Some("FR".to_string());
    }
    if source_id.starts_with("ch-gtfs") {
        return Some("CH".to_string());
    }
    if source_id.starts_with("de-delfi-gtfs") {
        return Some("DE".to_string());
    }
    if source_id.starts_with("be-sncb-gtfs") {
        return Some("BE".to_string());
    }
    if source_id.starts_with("nl-ovapi-gtfs") {
        return Some("NL".to_string());
    }
    if source_id.starts_with("es-renfe-mainline-gtfs")
        || source_id.starts_with("es-renfe-cercanias-gtfs")
    {
        return Some("ES".to_string());
    }
    if source_id.starts_with("at-oebb-gtfs") {
        return Some("AT".to_string());
    }
    None
}

pub(super) fn runtime_place_id(prefix: &str, display_name: &str, stable_key: &str) -> String {
    let slug = safe_runtime_slug(display_name);
    let digest = Sha256::digest(stable_key.as_bytes());
    let hash = hex::encode(&digest[..5]);
    format!("{prefix}-{slug}-{hash}")
}

pub(super) fn safe_runtime_slug(value: &str) -> String {
    let normalized = normalize_name(value)
        .replace(' ', "-")
        .trim_matches('-')
        .to_string();
    if normalized.is_empty() {
        "place".to_string()
    } else {
        normalized
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::test_support::*;
    use aetrain_dataset::{DatasetMeta, ServicePatternMode};
    use aetrain_domain::{City, CityId, Station, StationId};

    fn test_service_place_canonical_bundle() -> DatasetBundle {
        let city_id = CityId::new("nogent-sur-seine-fr").expect("valid city id");
        let station_id = StationId::new("sncf-fr-8711813").expect("valid station id");
        DatasetBundle {
            meta: DatasetMeta::new("2026-05-25", "2026-05-25T12:00:00Z"),
            cities: vec![City {
                city_id: city_id.clone(),
                slug: "nogent-sur-seine".to_string(),
                display_name: "Nogent Sur Seine".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(48.494, 3.502),
                wikidata_qid: Some("Q133086".to_string()),
                population: Some(5_900),
                interest_score: Some(2),
                station_ids: vec![station_id.clone()],
                aliases: Vec::new(),
            }],
            stations: vec![Station {
                station_id,
                city_id,
                display_name: "Nogent-sur-Seine".to_string(),
                location: crate::test_util::point(48.494, 3.502),
                rail_anchor_location: None,
                station_kind: aetrain_domain::StationKind::MainlineRail,
                station_scope: aetrain_domain::StationScope::CustomerStation,
                station_complex_id: None,
                wikidata_qid: None,
                uic_code: Some("8711813".to_string()),
                aliases: Vec::new(),
                operators: Vec::new(),
                networks: Vec::new(),
                prominence: None,
                source_refs: Vec::new(),
            }],
            edges: Vec::new(),
            aliases: Vec::new(),
        }
    }

    #[test]
    fn service_place_layer_deduplicates_replacement_bus_stops() {
        let canonical = test_service_place_canonical_bundle();
        let city_index_by_id = canonical
            .cities
            .iter()
            .enumerate()
            .map(|(index, city)| (city.city_id.clone(), index as u32))
            .collect::<HashMap<_, _>>();
        let mut replacement = test_service_pattern(12, ServicePatternMode::ReplacementBus);
        replacement.source_id = "sncf-fr-gtfs".to_string();
        replacement.stops[0].source_stop_id = "StopPoint:OCECar TER-8711813".to_string();
        replacement.stops[0].station_key = "StopArea:OCECar TER-8711813".to_string();
        replacement.stops[0].station_id =
            Some(StationId::new("sncf-fr-8711813").expect("valid station id"));
        replacement.stops[0].city_id =
            Some(CityId::new("nogent-sur-seine-fr").expect("valid city id"));
        replacement.stops[0].display_name = "Nogent-sur-Seine".to_string();
        replacement.stops[1].source_stop_id = "StopPoint:OCECar TER-saint-mesmin".to_string();
        replacement.stops[1].station_key = "StopArea:OCECar TER-saint-mesmin".to_string();
        replacement.stops[1].station_id = None;
        replacement.stops[1].city_id = None;
        replacement.stops[1].display_name = "Saint-Mesmin".to_string();

        let services = ServicePatternArtifact {
            schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
            patterns: vec![
                test_service_pattern(11, ServicePatternMode::Rail),
                replacement.clone(),
                replacement,
            ],
        };

        let layer = build_runtime_service_place_layer(&canonical, &services, &city_index_by_id)
            .expect("service place layer should build");

        assert_eq!(layer.layer_id, "service_places");
        assert_eq!(layer.places.len(), 2);
        assert!(
            layer
                .places
                .iter()
                .all(|place| place.role == RuntimePlaceRole::ReplacementBusStop)
        );
        let nogent = layer
            .places
            .iter()
            .find(|place| place.display_name == "Nogent-sur-Seine")
            .expect("linked replacement bus stop should be present");
        assert_eq!(nogent.linked_city_index, Some(0));
        assert_eq!(nogent.country_code.as_deref(), Some("FR"));
        assert_eq!(nogent.service_pattern_count, 1);
        let saint_mesmin = layer
            .places
            .iter()
            .find(|place| place.display_name == "Saint-Mesmin")
            .expect("service-only replacement bus stop should be present");
        assert_eq!(saint_mesmin.country_code.as_deref(), Some("FR"));
    }
}

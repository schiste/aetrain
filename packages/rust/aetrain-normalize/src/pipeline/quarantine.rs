use super::*;

/// Mutable view over the aggregate dataset pieces that cleanup passes edit together.
pub(super) struct AggregateDatasetMut<'a> {
    pub(super) cities: &'a mut Vec<aetrain_domain::City>,
    pub(super) aliases: &'a mut Vec<AliasRecord>,
    pub(super) stations: &'a mut Vec<aetrain_domain::Station>,
    pub(super) edges: &'a mut Vec<aetrain_domain::TravelEdge>,
    pub(super) edge_geometries: &'a mut EdgeGeometryArtifact,
    pub(super) station_mappings: &'a mut StationMappingReport,
}

pub(super) fn quarantine_unresolved_fallback_gap_pseudo_cities(
    data: AggregateDatasetMut<'_>,
    services: &ServicePatternArtifact,
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> Vec<PipelineQuarantinedFallbackGapCityRecord> {
    let AggregateDatasetMut {
        cities,
        aliases,
        stations,
        edges,
        edge_geometries,
        station_mappings,
    } = data;
    let mapping_by_city = station_mappings.records.iter().fold(
        BTreeMap::<aetrain_domain::CityId, Vec<&crate::StationMappingRecord>>::new(),
        |mut acc, record| {
            acc.entry(record.city_id.clone()).or_default().push(record);
            acc
        },
    );

    let quarantined = cities
        .iter()
        .filter_map(|city| {
            let records = mapping_by_city.get(&city.city_id)?;
            classify_quarantined_fallback_gap_pseudo_city(city, records).map(
                |(classification, suggested_action)| PipelineQuarantinedFallbackGapCityRecord {
                    city_id: city.city_id.clone(),
                    display_name: city.display_name.clone(),
                    country_code: city.country_code.clone(),
                    station_display_names: records
                        .iter()
                        .map(|record| record.station_display_name.clone())
                        .collect(),
                    classification: classification.to_string(),
                    suggested_action: suggested_action.to_string(),
                },
            )
        })
        .collect::<Vec<_>>();

    if quarantined.is_empty() {
        return quarantined;
    }

    let quarantined_city_ids = quarantined
        .iter()
        .map(|record| record.city_id.clone())
        .collect::<BTreeSet<_>>();
    for record in &quarantined {
        issues.push(NormalizationIssue {
            severity: crate::IssueSeverity::Warning,
            source_id: aggregate_source_id.to_string(),
            entity_ref: record.city_id.to_string(),
            message: format!(
                "quarantined unresolved fallback-gap pseudo-city {} ({})",
                record.display_name, record.classification
            ),
        });
    }

    bridge_service_links_through_removed_cities(
        &quarantined_city_ids,
        services,
        cities,
        edges,
        edge_geometries,
        aggregate_source_id,
        issues,
    );
    cities.retain(|city| !quarantined_city_ids.contains(&city.city_id));
    aliases.retain(|alias| !quarantined_city_ids.contains(&alias.city_id));
    stations.retain(|station| !quarantined_city_ids.contains(&station.city_id));
    edges.retain(|edge| {
        !quarantined_city_ids.contains(&edge.from_city_id)
            && !quarantined_city_ids.contains(&edge.to_city_id)
    });
    edge_geometries.geometries.retain(|geometry| {
        !quarantined_city_ids.contains(&geometry.from_city_id)
            && !quarantined_city_ids.contains(&geometry.to_city_id)
    });
    station_mappings
        .records
        .retain(|record| !quarantined_city_ids.contains(&record.city_id));

    *aliases = rebuild_alias_records(cities);
    quarantined
}

pub(super) fn quarantine_authoritative_zero_edge_fallback_gap_cities(
    data: AggregateDatasetMut<'_>,
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> Vec<PipelineQuarantinedAuthoritativeZeroEdgeCityRecord> {
    let AggregateDatasetMut {
        cities,
        aliases,
        stations,
        edges,
        edge_geometries,
        station_mappings,
    } = data;
    let mapping_by_city = station_mappings.records.iter().fold(
        BTreeMap::<aetrain_domain::CityId, Vec<&crate::StationMappingRecord>>::new(),
        |mut acc, record| {
            acc.entry(record.city_id.clone()).or_default().push(record);
            acc
        },
    );
    let edge_degree_by_city = edges.iter().fold(
        BTreeMap::<aetrain_domain::CityId, u64>::new(),
        |mut acc, edge| {
            *acc.entry(edge.from_city_id.clone()).or_default() += 1;
            *acc.entry(edge.to_city_id.clone()).or_default() += 1;
            acc
        },
    );

    let quarantined = cities
        .iter()
        .filter_map(|city| {
            classify_quarantined_authoritative_zero_edge_fallback_gap_city(
                city,
                mapping_by_city.get(&city.city_id)?.as_slice(),
                edge_degree_by_city.get(&city.city_id).copied().unwrap_or(0),
            )
        })
        .collect::<Vec<_>>();

    if quarantined.is_empty() {
        return quarantined;
    }

    let quarantined_city_ids = quarantined
        .iter()
        .map(|record| record.city_id.clone())
        .collect::<BTreeSet<_>>();
    for record in &quarantined {
        issues.push(NormalizationIssue {
            severity: crate::IssueSeverity::Warning,
            source_id: aggregate_source_id.to_string(),
            entity_ref: record.city_id.to_string(),
            message: format!(
                "quarantined authoritative zero-edge fallback-gap city {} ({})",
                record.display_name, record.classification
            ),
        });
    }

    cities.retain(|city| !quarantined_city_ids.contains(&city.city_id));
    aliases.retain(|alias| !quarantined_city_ids.contains(&alias.city_id));
    stations.retain(|station| !quarantined_city_ids.contains(&station.city_id));
    edges.retain(|edge| {
        !quarantined_city_ids.contains(&edge.from_city_id)
            && !quarantined_city_ids.contains(&edge.to_city_id)
    });
    edge_geometries.geometries.retain(|geometry| {
        !quarantined_city_ids.contains(&geometry.from_city_id)
            && !quarantined_city_ids.contains(&geometry.to_city_id)
    });
    station_mappings
        .records
        .retain(|record| !quarantined_city_ids.contains(&record.city_id));

    *aliases = rebuild_alias_records(cities);
    quarantined
}

pub(super) fn classify_quarantined_authoritative_zero_edge_fallback_gap_city(
    city: &aetrain_domain::City,
    station_records: &[&crate::StationMappingRecord],
    edge_degree: u64,
) -> Option<PipelineQuarantinedAuthoritativeZeroEdgeCityRecord> {
    if !is_authoritative_city(city)
        || edge_degree != 0
        || city.station_ids.is_empty()
        || station_records.is_empty()
    {
        return None;
    }
    if !station_records.iter().all(|record| {
        record.mapping_strategy == crate::StationMappingStrategy::FallbackReferenceGap
            && record.matched_reference_id.is_none()
            && record.matched_reference_name.is_none()
            && record.override_id.is_none()
    }) {
        return None;
    }

    let mapped_station_ids = station_records
        .iter()
        .map(|record| record.station_id.clone())
        .collect::<BTreeSet<_>>();
    if city
        .station_ids
        .iter()
        .any(|station_id| !mapped_station_ids.contains(station_id))
    {
        return None;
    }

    Some(PipelineQuarantinedAuthoritativeZeroEdgeCityRecord {
        city_id: city.city_id.clone(),
        display_name: city.display_name.clone(),
        country_code: city.country_code.clone(),
        wikidata_qid: city.wikidata_qid.clone(),
        population: city.population,
        station_ids: city.station_ids.clone(),
        station_display_names: station_records
            .iter()
            .map(|record| record.station_display_name.clone())
            .collect(),
        classification: "authoritative_zero_edge_fallback_reference_gap".to_string(),
        suggested_action:
            "keep the registry city, but exclude it from runtime trip planning until official station-reference membership or rail service edges exist"
                .to_string(),
    })
}

pub(super) fn promote_plain_name_fallback_gap_registry_cities(
    cities: &mut [aetrain_domain::City],
    city_id_remap: &mut BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
    station_mappings: &StationMappingReport,
    registry_overlay: Option<&RegistryCanonicalBundle>,
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> Result<Vec<PipelinePlainNameFallbackGapRegistryRecord>> {
    let mapping_by_city = station_mappings.records.iter().fold(
        BTreeMap::<aetrain_domain::CityId, Vec<&crate::StationMappingRecord>>::new(),
        |mut acc, record| {
            acc.entry(record.city_id.clone()).or_default().push(record);
            acc
        },
    );
    let registry_index = build_registry_exact_city_name_index(registry_overlay);
    let mut records = Vec::new();

    for city in cities.iter_mut() {
        let Some(station_records) = mapping_by_city.get(&city.city_id).map(Vec::as_slice) else {
            continue;
        };
        let Some(mut record) = classify_plain_name_fallback_gap_registry_candidate(
            city,
            station_records,
            &registry_index,
        ) else {
            continue;
        };

        if record.registry_resolution_status == "resolved_exact_registry_city_match" {
            let registry_city = registry_index
                .get(&(
                    normalize_name(&city.display_name),
                    city.country_code.clone(),
                ))
                .and_then(|cities| cities.first())
                .copied()
                .with_context(|| {
                    format!(
                        "city {} ({:?}, {}) was classified as an exact registry match but no registry city was found",
                        city.city_id, city.display_name, city.country_code
                    )
                })?;
            let original_city_id = city.city_id.clone();
            let original_display_name = city.display_name.clone();
            if city.city_id != registry_city.city_id {
                rebind_city_id_remap(city_id_remap, &city.city_id, &registry_city.city_id);
                city.city_id = registry_city.city_id.clone();
            }
            city.slug = registry_city.slug.clone();
            city.display_name = registry_city.display_name.clone();
            city.country_code = registry_city.country_code.clone();
            city.wikidata_qid = registry_city.wikidata_qid.clone();
            city.population = registry_city.population;
            if original_display_name != registry_city.display_name
                && !city
                    .aliases
                    .iter()
                    .any(|alias| alias == &original_display_name)
            {
                city.aliases.push(original_display_name);
            }
            issues.push(NormalizationIssue {
                severity: crate::IssueSeverity::Info,
                source_id: aggregate_source_id.to_string(),
                entity_ref: original_city_id.to_string(),
                message: format!(
                    "resolved plain-name fallback-gap city {} via exact registry municipality {}",
                    record.display_name, registry_city.city_id
                ),
            });
            record.city_id = city.city_id.clone();
        }

        records.push(record);
    }

    Ok(records)
}

pub(super) fn build_registry_exact_city_name_index(
    registry_overlay: Option<&RegistryCanonicalBundle>,
) -> BTreeMap<(String, String), Vec<&aetrain_registry::RegistryCity>> {
    let Some(registry_overlay) = registry_overlay else {
        return BTreeMap::new();
    };
    let mut index = BTreeMap::<(String, String), Vec<&aetrain_registry::RegistryCity>>::new();
    for city in &registry_overlay.cities {
        index
            .entry((
                normalize_name(&city.display_name),
                city.country_code.clone(),
            ))
            .or_default()
            .push(city);
    }
    index
}

pub(super) fn classify_plain_name_fallback_gap_registry_candidate(
    city: &aetrain_domain::City,
    station_records: &[&crate::StationMappingRecord],
    registry_index: &BTreeMap<(String, String), Vec<&aetrain_registry::RegistryCity>>,
) -> Option<PipelinePlainNameFallbackGapRegistryRecord> {
    if !is_fallback_reference_gap_singleton_city(city, Some(station_records))
        || city.wikidata_qid.is_some()
        || city.population.is_some()
        || classify_quarantined_fallback_gap_pseudo_city(city, station_records).is_some()
    {
        return None;
    }

    let station_display_names = station_records
        .iter()
        .map(|record| record.station_display_name.clone())
        .collect::<Vec<_>>();
    let key = (
        normalize_name(&city.display_name),
        city.country_code.clone(),
    );
    let matches = registry_index.get(&key).cloned().unwrap_or_default();
    let (
        registry_resolution_status,
        registry_city_id,
        registry_display_name,
        registry_distance_m,
        suggested_action,
    ) = match matches.as_slice() {
        [] => (
            "no_registry_match".to_string(),
            None,
            None,
            None,
            "expand authoritative municipality registry coverage for this plain-name fallback city"
                .to_string(),
        ),
        [registry_city] => {
            let distance_m =
                geo_distance_meters(city.location, registry_city.identity_point).round() as u32;
            if distance_m <= 25_000 {
                (
                        "resolved_exact_registry_city_match".to_string(),
                        Some(registry_city.city_id.clone()),
                        Some(registry_city.display_name.clone()),
                        Some(distance_m),
                        "promote to the exact registry municipality and keep stop membership under that city"
                            .to_string(),
                    )
            } else {
                (
                    "registry_match_too_far".to_string(),
                    Some(registry_city.city_id.clone()),
                    Some(registry_city.display_name.clone()),
                    Some(distance_m),
                    "review locality geometry before promoting this plain-name fallback city"
                        .to_string(),
                )
            }
        }
        _ => (
            "ambiguous_registry_match".to_string(),
            None,
            None,
            None,
            "add disambiguating registry coverage before promoting this plain-name fallback city"
                .to_string(),
        ),
    };

    Some(PipelinePlainNameFallbackGapRegistryRecord {
        city_id: city.city_id.clone(),
        display_name: city.display_name.clone(),
        country_code: city.country_code.clone(),
        station_display_names,
        registry_resolution_status,
        registry_city_id,
        registry_display_name,
        registry_distance_m,
        suggested_action,
    })
}

pub(super) fn quarantine_placeholder_promoted_attachment_gap_cities(
    data: AggregateDatasetMut<'_>,
    services: &ServicePatternArtifact,
    authority_registry: Option<&GeometryAuthorityRegistry>,
    authority_networks: &BTreeMap<String, RailGeometryNetwork>,
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> Vec<PipelineQuarantinedPromotedAttachmentGapCityRecord> {
    let AggregateDatasetMut {
        cities,
        aliases,
        stations,
        edges,
        edge_geometries,
        station_mappings,
    } = data;
    let Some(authority_registry) = authority_registry else {
        return Vec::new();
    };
    let mapping_by_city = station_mappings.records.iter().fold(
        BTreeMap::<aetrain_domain::CityId, Vec<&crate::StationMappingRecord>>::new(),
        |mut acc, record| {
            acc.entry(record.city_id.clone()).or_default().push(record);
            acc
        },
    );

    let quarantined = cities
        .iter()
        .filter_map(|city| {
            classify_quarantined_promoted_attachment_gap_city(
                city,
                mapping_by_city.get(&city.city_id)?.as_slice(),
                authority_registry,
                authority_networks,
            )
        })
        .collect::<Vec<_>>();

    if quarantined.is_empty() {
        return quarantined;
    }

    let quarantined_city_ids = quarantined
        .iter()
        .map(|record| record.city_id.clone())
        .collect::<BTreeSet<_>>();
    for record in &quarantined {
        issues.push(NormalizationIssue {
            severity: crate::IssueSeverity::Warning,
            source_id: aggregate_source_id.to_string(),
            entity_ref: record.city_id.to_string(),
            message: format!(
                "quarantined promoted attachment-gap placeholder city {} ({})",
                record.display_name, record.classification
            ),
        });
    }

    bridge_service_links_through_removed_cities(
        &quarantined_city_ids,
        services,
        cities,
        edges,
        edge_geometries,
        aggregate_source_id,
        issues,
    );
    cities.retain(|city| !quarantined_city_ids.contains(&city.city_id));
    aliases.retain(|alias| !quarantined_city_ids.contains(&alias.city_id));
    stations.retain(|station| !quarantined_city_ids.contains(&station.city_id));
    edges.retain(|edge| {
        !quarantined_city_ids.contains(&edge.from_city_id)
            && !quarantined_city_ids.contains(&edge.to_city_id)
    });
    edge_geometries.geometries.retain(|geometry| {
        !quarantined_city_ids.contains(&geometry.from_city_id)
            && !quarantined_city_ids.contains(&geometry.to_city_id)
    });
    station_mappings
        .records
        .retain(|record| !quarantined_city_ids.contains(&record.city_id));

    *aliases = rebuild_alias_records(cities);
    quarantined
}

pub(super) fn classify_quarantined_promoted_attachment_gap_city(
    city: &aetrain_domain::City,
    station_records: &[&crate::StationMappingRecord],
    authority_registry: &GeometryAuthorityRegistry,
    authority_networks: &BTreeMap<String, RailGeometryNetwork>,
) -> Option<PipelineQuarantinedPromotedAttachmentGapCityRecord> {
    let (classification, suggested_action) =
        classify_quarantined_fallback_gap_pseudo_city(city, station_records)?;
    if !is_fallback_reference_gap_singleton_city(city, Some(station_records))
        || city.wikidata_qid.is_some()
        || city.population.is_some()
    {
        return None;
    }
    let authority = authority_registry.country(&city.country_code)?;
    if !authority.status.is_promoted() {
        return None;
    }
    let source_id = country_authority_network_id(authority)?;
    let network = authority_networks.get(&source_id)?;
    let local_candidate_distances_m = network
        .route_snap_candidates(city.location)
        .into_iter()
        .map(|(_, distance)| distance)
        .collect::<Vec<_>>();
    let expanded_candidate_distances_m = network
        .expanded_route_snap_candidates(city.location)
        .into_iter()
        .map(|(_, distance)| distance)
        .collect::<Vec<_>>();
    if !expanded_candidate_distances_m.is_empty() {
        return None;
    }

    Some(PipelineQuarantinedPromotedAttachmentGapCityRecord {
        city_id: city.city_id.clone(),
        display_name: city.display_name.clone(),
        country_code: city.country_code.clone(),
        station_display_names: station_records
            .iter()
            .map(|record| record.station_display_name.clone())
            .collect(),
        source_id,
        local_candidate_distances_m,
        expanded_candidate_distances_m,
        classification: format!("promoted_attachment_gap_{classification}"),
        suggested_action: suggested_action.to_string(),
    })
}

pub(super) fn classify_quarantined_fallback_gap_pseudo_city(
    city: &aetrain_domain::City,
    station_records: &[&crate::StationMappingRecord],
) -> Option<(&'static str, &'static str)> {
    if !is_fallback_reference_gap_singleton_city(city, Some(station_records)) {
        return None;
    }

    let station_names = station_records
        .iter()
        .map(|record| record.station_display_name.as_str())
        .collect::<Vec<_>>();
    if station_names
        .iter()
        .any(|name| fallback_gap_station_name_has_separator(name))
    {
        return Some((
            "fallback_gap_multi_locality_stop_label",
            "keep as station only until registry coverage provides an authoritative parent municipality",
        ));
    }
    if station_names
        .iter()
        .any(|name| fallback_gap_station_name_has_local_stop_qualifier(name))
        || fallback_gap_station_name_has_local_stop_qualifier(&city.display_name)
    {
        return Some((
            "fallback_gap_local_stop_label",
            "keep as station only until registry coverage provides an authoritative parent municipality",
        ));
    }

    None
}

pub(super) fn fallback_gap_station_name_has_separator(value: &str) -> bool {
    value.contains(" - ")
}

pub(super) fn fallback_gap_station_name_has_local_stop_qualifier(value: &str) -> bool {
    let normalized = normalize_name(value);
    let tokens = normalized.split_whitespace().collect::<Vec<_>>();
    tokens.iter().any(|token| {
        matches!(
            *token,
            "abri"
                | "bondy"
                | "centre"
                | "cimetiere"
                | "croisement"
                | "eglise"
                | "feuillee"
                | "gare"
                | "lac"
                | "lotissement"
                | "mairie"
                | "maison"
                | "parking"
                | "place"
                | "pont"
                | "quai"
                | "rond"
                | "route"
                | "routiere"
                | "salle"
                | "stade"
                | "usine"
                | "vieux"
                | "village"
        )
    }) || normalized.contains("saint anne")
        || normalized.contains("champ de foire")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{StationMappingRecord, StationMappingStrategy};
    use aetrain_domain::{City, CityId, StationId};
    use aetrain_registry::{RegistryCanonicalBundle, RegistryCity, RegistryMeta, RegistryStatus};

    #[test]
    fn promote_plain_name_fallback_gap_registry_cities_resolves_exact_match() {
        let original_id = CityId::new("ajain-fr-fallback").expect("valid city id");
        let registry_id = CityId::new("ajain-fr-q123").expect("valid city id");
        let mut cities = vec![City {
            city_id: original_id.clone(),
            slug: "ajain".to_string(),
            display_name: "Ajain".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(46.2065, 1.9971),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![StationId::new("station-uic-87417808").expect("valid station id")],
            aliases: Vec::new(),
        }];
        let station_mappings = StationMappingReport {
            records: vec![StationMappingRecord {
                station_key: "StopArea:OCE87417808".to_string(),
                station_id: StationId::new("station-uic-87417808").expect("valid station id"),
                city_id: original_id.clone(),
                city_cluster_key: "fallback-ajain-87417808".to_string(),
                station_display_name: "Ajain".to_string(),
                mapping_strategy: StationMappingStrategy::FallbackReferenceGap,
                confidence: 50,
                matched_reference_id: None,
                matched_reference_name: None,
                override_id: None,
                source_refs: Vec::new(),
            }],
        };
        let overlay = RegistryCanonicalBundle {
            meta: RegistryMeta {
                schema_version: 1,
                dataset_id: "registry-test".to_string(),
                scope: "test".to_string(),
                generated_at: "2026-05-14T00:00:00Z".to_string(),
            },
            cities: vec![RegistryCity {
                city_id: registry_id.clone(),
                slug: "ajain".to_string(),
                display_name: "Ajain".to_string(),
                country_code: "FR".to_string(),
                identity_point: crate::test_util::point(46.2067, 1.9972),
                map_anchor_point: crate::test_util::point(46.2067, 1.9972),
                bbox: None,
                wikidata_qid: Some("Q123".to_string()),
                population: Some(1_100),
                status: RegistryStatus::Resolved,
                external_refs: Vec::new(),
            }],
            stations: Vec::new(),
            memberships: Vec::new(),
            name_variants: Vec::new(),
            city_facts: Vec::new(),
            city_signals: Vec::new(),
            city_authority_evidence: Vec::new(),
            membership_evidence: Vec::new(),
        };
        let mut remap = BTreeMap::new();
        let mut issues = Vec::new();

        let records = promote_plain_name_fallback_gap_registry_cities(
            &mut cities,
            &mut remap,
            &station_mappings,
            Some(&overlay),
            "europe-validated",
            &mut issues,
        )
        .expect("promotion should succeed");

        assert_eq!(records.len(), 1);
        assert_eq!(
            records[0].registry_resolution_status,
            "resolved_exact_registry_city_match"
        );
        assert_eq!(cities[0].city_id, registry_id);
        assert_eq!(cities[0].wikidata_qid.as_deref(), Some("Q123"));
        assert_eq!(cities[0].population, Some(1_100));
        assert_eq!(remap.get(&original_id), Some(&cities[0].city_id));
        assert_eq!(issues.len(), 1);
    }

    #[test]
    fn fallback_gap_local_stop_qualifier_recognizes_champ_de_foire() {
        assert!(fallback_gap_station_name_has_local_stop_qualifier(
            "Gouzon Champ De Foire"
        ));
        assert!(!fallback_gap_station_name_has_local_stop_qualifier(
            "Quillan"
        ));
    }
}

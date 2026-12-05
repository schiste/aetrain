use super::*;

pub(super) fn apply_computed_city_enrichment(
    cities: &mut [aetrain_domain::City],
    edges: &[aetrain_domain::TravelEdge],
) {
    let mut neighbors_by_city = HashMap::<String, BTreeSet<String>>::new();
    for edge in edges {
        neighbors_by_city
            .entry(edge.from_city_id.as_str().to_string())
            .or_default()
            .insert(edge.to_city_id.as_str().to_string());
        neighbors_by_city
            .entry(edge.to_city_id.as_str().to_string())
            .or_default()
            .insert(edge.from_city_id.as_str().to_string());
    }

    for city in cities {
        if city.interest_score.is_some() {
            continue;
        }
        let degree = neighbors_by_city
            .get(city.city_id.as_str())
            .map(|neighbors| neighbors.len())
            .unwrap_or(0);
        city.interest_score = Some(compute_city_interest_score(city, degree));
    }
}

pub(super) fn apply_registry_city_authority(
    cities: &mut [aetrain_domain::City],
    city_id_remap: &mut BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
    overlay: &RegistryCanonicalBundle,
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> RegistryOverlayStats {
    let variant_names_by_city = overlay.name_variants.iter().fold(
        BTreeMap::<aetrain_domain::CityId, Vec<String>>::new(),
        |mut acc, variant| {
            acc.entry(variant.city_id.clone())
                .or_default()
                .push(variant.value.clone());
            acc
        },
    );
    let mut claimed_indexes = BTreeSet::new();
    let mut stats = RegistryOverlayStats::default();
    for registry_city in &overlay.cities {
        let registry_names = build_registry_city_match_names(
            registry_city,
            variant_names_by_city.get(&registry_city.city_id),
        );
        let candidates = cities
            .iter()
            .enumerate()
            .filter(|(index, _)| !claimed_indexes.contains(index))
            .filter_map(|(index, city)| {
                registry_overlay_match_score(city, registry_city, &registry_names)
                    .map(|score| (index, score))
            })
            .collect::<Vec<_>>();
        let Some(best_score) = candidates.iter().map(|(_, score)| *score).max() else {
            stats.unmatched_count += 1;
            issues.push(NormalizationIssue {
                severity: crate::IssueSeverity::Warning,
                source_id: aggregate_source_id.to_string(),
                entity_ref: registry_city.city_id.to_string(),
                message: format!(
                    "registry overlay city {} had no aggregate city match",
                    registry_city.city_id
                ),
            });
            continue;
        };
        let best_candidates = candidates
            .into_iter()
            .filter(|(_, score)| *score == best_score)
            .collect::<Vec<_>>();
        if best_candidates.len() > 1 {
            stats.ambiguous_count += 1;
            issues.push(NormalizationIssue {
                severity: crate::IssueSeverity::Warning,
                source_id: aggregate_source_id.to_string(),
                entity_ref: registry_city.city_id.to_string(),
                message: format!(
                    "registry overlay city {} matched multiple aggregate cities with equal score",
                    registry_city.city_id
                ),
            });
            continue;
        }
        let index = best_candidates[0].0;
        claimed_indexes.insert(index);
        let city = &mut cities[index];
        stats.matched_count += 1;
        let mut changed = false;
        let original_city_id = city.city_id.clone();
        let original_display_name = city.display_name.clone();
        let original_country_code = city.country_code.clone();
        if city.city_id != registry_city.city_id {
            rebind_city_id_remap(city_id_remap, &city.city_id, &registry_city.city_id);
            city.city_id = registry_city.city_id.clone();
            changed = true;
        }
        if city.slug != registry_city.slug {
            city.slug = registry_city.slug.clone();
            changed = true;
        }
        if city.display_name != registry_city.display_name {
            city.display_name = registry_city.display_name.clone();
            changed = true;
        }
        if city.location != registry_city.map_anchor_point {
            city.location = registry_city.map_anchor_point;
            changed = true;
        }
        if original_display_name != registry_city.display_name
            && !city
                .aliases
                .iter()
                .any(|alias| alias == &original_display_name)
        {
            city.aliases.push(original_display_name.clone());
            changed = true;
        }
        if city.country_code != registry_city.country_code {
            city.country_code = registry_city.country_code.clone();
            changed = true;
        }
        if city.wikidata_qid != registry_city.wikidata_qid {
            city.wikidata_qid = registry_city.wikidata_qid.clone();
            changed = true;
        }
        if city.population != registry_city.population {
            city.population = registry_city.population;
            changed = true;
        }
        if original_country_code != registry_city.country_code {
            stats.country_corrected_count += 1;
        }
        if normalize_name(&original_display_name) != normalize_name(&registry_city.display_name) {
            stats.station_promoted_count += 1;
        }

        if changed {
            issues.push(NormalizationIssue {
                severity: crate::IssueSeverity::Info,
                source_id: aggregate_source_id.to_string(),
                entity_ref: original_city_id.to_string(),
                message: format!(
                    "applied authoritative registry city {} to aggregate city {}",
                    registry_city.city_id, original_city_id
                ),
            });
        }
    }
    stats
}

pub(super) fn build_registry_city_match_names(
    registry_city: &aetrain_registry::RegistryCity,
    variant_names: Option<&Vec<String>>,
) -> Vec<String> {
    let mut names = vec![registry_city.display_name.clone()];
    if let Some(variant_names) = variant_names {
        for name in variant_names {
            if !names.iter().any(|existing| existing == name) {
                names.push(name.clone());
            }
        }
    }
    names
}

pub(super) fn rebind_city_id_remap(
    city_id_remap: &mut BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
    from_city_id: &aetrain_domain::CityId,
    to_city_id: &aetrain_domain::CityId,
) {
    city_id_remap.insert(from_city_id.clone(), to_city_id.clone());
    for remapped_city_id in city_id_remap.values_mut() {
        if remapped_city_id == from_city_id {
            *remapped_city_id = to_city_id.clone();
        }
    }
}

pub(super) fn registry_overlay_match_score(
    city: &aetrain_domain::City,
    registry_city: &aetrain_registry::RegistryCity,
    registry_names: &[String],
) -> Option<(u8, u8, u8, usize, std::cmp::Reverse<u32>)> {
    let name_rank = registry_overlay_name_rank(city, registry_names)?;

    let distance_meters =
        geo_distance_meters(city.location, registry_city.map_anchor_point).round() as u32;
    if distance_meters > REGISTRY_OVERLAY_MAX_SPATIAL_MATCH_DISTANCE_METERS {
        return None;
    }

    let country_rank = if city
        .country_code
        .eq_ignore_ascii_case(&registry_city.country_code)
    {
        2
    } else if city.country_code == "ZZ" {
        1
    } else {
        0
    };
    let station_rank = u8::from(!is_station_qualified_city_name(&city.display_name));
    Some((
        name_rank,
        country_rank,
        station_rank,
        city.station_ids.len(),
        std::cmp::Reverse(distance_meters),
    ))
}

pub(super) fn registry_overlay_name_rank(
    city: &aetrain_domain::City,
    registry_names: &[String],
) -> Option<u8> {
    let mut city_names = vec![(&city.display_name, true)];
    city_names.extend(city.aliases.iter().map(|alias| (alias, false)));

    let mut best_rank = None;
    for (city_name, is_display_name) in city_names {
        let normalized_city_name = normalize_name(city_name);
        for registry_name in registry_names {
            let normalized_registry_name = normalize_name(registry_name);
            let rank = if normalized_city_name == normalized_registry_name {
                Some(if is_display_name { 4 } else { 3 })
            } else if normalized_city_name.starts_with(&(normalized_registry_name + " ")) {
                Some(2)
            } else {
                None
            };
            if let Some(rank) = rank {
                best_rank = Some(best_rank.map_or(rank, |current: u8| current.max(rank)));
            }
        }
    }
    best_rank
}

pub(super) fn compute_city_interest_score(city: &aetrain_domain::City, degree: usize) -> u8 {
    if is_station_qualified_city_name(&city.display_name) {
        let mut score = if city.country_code == "ZZ" { 0u8 } else { 1u8 };
        if degree >= 32 {
            score += 1;
        }
        return score.min(10);
    }

    let mut score = if city.country_code == "ZZ" { 2u8 } else { 4u8 };
    score += match city.station_ids.len() {
        0..=1 => 0,
        2..=3 => 1,
        4..=7 => 2,
        _ => 3,
    };
    score += match degree {
        0..=1 => 0,
        2..=7 => 1,
        8..=23 => 2,
        24..=63 => 3,
        _ => 4,
    };
    if city.aliases.len() >= 4 {
        score += 1;
    }
    if let Some(population) = city.population {
        score += match population {
            0..=99_999 => 0,
            100_000..=499_999 => 1,
            500_000..=1_499_999 => 2,
            _ => 3,
        };
    }

    score.min(10)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_domain::{City, CityId, StationId, TravelEdge};
    use aetrain_registry::{
        RegistryCanonicalBundle, RegistryCity, RegistryMeta, RegistryNameVariant,
        RegistryNameVariantKind, RegistryStatus,
    };

    #[test]
    fn aggregate_enrichment_assigns_low_interest_to_station_shaped_rows() {
        let berlin = City {
            city_id: CityId::new("berlin-de-5b922f02").expect("valid city id"),
            slug: "berlin".to_string(),
            display_name: "Berlin".to_string(),
            country_code: "DE".to_string(),
            location: crate::test_util::point(52.5200, 13.4050),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![
                StationId::new("station-berlin-1").expect("valid station id"),
                StationId::new("station-berlin-2").expect("valid station id"),
                StationId::new("station-berlin-3").expect("valid station id"),
            ],
            aliases: vec!["Berlin Hauptbahnhof".to_string()],
        };
        let berlin_spandau = City {
            city_id: CityId::new("s-spandau-bhf-berlin-de-9dc6342d").expect("valid city id"),
            slug: "s-spandau-bhf-berlin".to_string(),
            display_name: "S Spandau Bhf Berlin".to_string(),
            country_code: "DE".to_string(),
            location: crate::test_util::point(52.5344, 13.1982),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![StationId::new("station-berlin-spandau").expect("valid station id")],
            aliases: Vec::new(),
        };
        let lyon = City {
            city_id: CityId::new("lyon-fr-69123").expect("valid city id"),
            slug: "lyon".to_string(),
            display_name: "Lyon".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(45.7640, 4.8357),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: (0..11)
                .map(|index| {
                    StationId::new(format!("station-lyon-{index}")).expect("valid station id")
                })
                .collect(),
            aliases: vec!["Lyon Part Dieu".to_string(), "Lyon Perrache".to_string()],
        };
        let lyon_routiere = City {
            city_id: CityId::new("lyon-part-dieu-gare-routiere-zz-1f21be10")
                .expect("valid city id"),
            slug: "lyon-part-dieu-gare-routiere".to_string(),
            display_name: "Lyon Part Dieu Gare Routiere".to_string(),
            country_code: "ZZ".to_string(),
            location: crate::test_util::point(45.7607, 4.8619),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![StationId::new("station-lyon-routiere").expect("valid station id")],
            aliases: Vec::new(),
        };
        let edges = vec![
            TravelEdge {
                from_city_id: berlin.city_id.clone(),
                to_city_id: lyon.city_id.clone(),
                duration_min: 60,
                service_kind: ServiceKind::Rail,
                service_class: ServiceClass::Intercity,
                change_count_estimate: Some(0),
                itinerary: Default::default(),
                source_confidence: 100,
                provenance: vec!["test:1".to_string()],
            },
            TravelEdge {
                from_city_id: berlin.city_id.clone(),
                to_city_id: berlin_spandau.city_id.clone(),
                duration_min: 10,
                service_kind: ServiceKind::Rail,
                service_class: ServiceClass::Regional,
                change_count_estimate: Some(0),
                itinerary: Default::default(),
                source_confidence: 100,
                provenance: vec!["test:2".to_string()],
            },
            TravelEdge {
                from_city_id: lyon.city_id.clone(),
                to_city_id: lyon_routiere.city_id.clone(),
                duration_min: 5,
                service_kind: ServiceKind::Rail,
                service_class: ServiceClass::Regional,
                change_count_estimate: Some(0),
                itinerary: Default::default(),
                source_confidence: 100,
                provenance: vec!["test:3".to_string()],
            },
        ];
        let mut cities = vec![berlin, berlin_spandau, lyon, lyon_routiere];

        apply_computed_city_enrichment(&mut cities, &edges);

        let berlin_interest = cities
            .iter()
            .find(|city| city.display_name == "Berlin")
            .and_then(|city| city.interest_score)
            .expect("Berlin should get computed interest");
        let berlin_spandau_interest = cities
            .iter()
            .find(|city| city.display_name == "S Spandau Bhf Berlin")
            .and_then(|city| city.interest_score)
            .expect("station-shaped Berlin should get computed interest");
        let lyon_interest = cities
            .iter()
            .find(|city| city.display_name == "Lyon")
            .and_then(|city| city.interest_score)
            .expect("Lyon should get computed interest");
        let lyon_routiere_interest = cities
            .iter()
            .find(|city| city.display_name == "Lyon Part Dieu Gare Routiere")
            .and_then(|city| city.interest_score)
            .expect("station-shaped Lyon should get computed interest");

        assert!(berlin_interest >= 5);
        assert!(lyon_interest >= 7);
        assert!(berlin_spandau_interest <= 2);
        assert!(lyon_routiere_interest <= 1);
    }

    #[test]
    fn registry_overlay_backfills_wikidata_and_population() {
        let mut cities = vec![
            City {
                city_id: CityId::new("paris-fr-75056").expect("valid city id"),
                slug: "paris".to_string(),
                display_name: "Paris".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(48.8552, 2.3501),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![StationId::new("station-paris").expect("valid station id")],
                aliases: Vec::new(),
            },
            City {
                city_id: CityId::new("avignon-fr-84007").expect("valid city id"),
                slug: "avignon".to_string(),
                display_name: "Avignon".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(43.949, 4.805),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![StationId::new("station-avignon").expect("valid station id")],
                aliases: Vec::new(),
            },
            City {
                city_id: CityId::new("nantes-ch-8fefd121").expect("valid city id"),
                slug: "nantes".to_string(),
                display_name: "Nantes".to_string(),
                country_code: "CH".to_string(),
                location: crate::test_util::point(47.218, -1.554),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![StationId::new("station-nantes").expect("valid station id")],
                aliases: Vec::new(),
            },
            City {
                city_id: CityId::new("toulouse-matabiau-ch-099c66c9").expect("valid city id"),
                slug: "toulouse-matabiau".to_string(),
                display_name: "Toulouse Matabiau".to_string(),
                country_code: "CH".to_string(),
                location: crate::test_util::point(43.611, 1.453),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![StationId::new("station-toulouse").expect("valid station id")],
                aliases: Vec::new(),
            },
        ];
        let overlay = RegistryCanonicalBundle {
            meta: RegistryMeta {
                schema_version: 1,
                dataset_id: "test-overlay".to_string(),
                scope: "fr-test".to_string(),
                generated_at: "2026-05-10T00:00:00Z".to_string(),
            },
            cities: vec![
                RegistryCity {
                    city_id: CityId::new("paris-fr-q90").expect("valid city id"),
                    slug: "paris".to_string(),
                    display_name: "Paris".to_string(),
                    country_code: "FR".to_string(),
                    identity_point: crate::test_util::point(48.8566, 2.3522),
                    map_anchor_point: crate::test_util::point(48.8566, 2.3522),
                    bbox: None,
                    wikidata_qid: Some("Q90".to_string()),
                    population: Some(2_243_739),
                    status: RegistryStatus::Resolved,
                    external_refs: Vec::new(),
                },
                RegistryCity {
                    city_id: CityId::new("avignon-fr-q6397").expect("valid city id"),
                    slug: "avignon".to_string(),
                    display_name: "Avignon".to_string(),
                    country_code: "FR".to_string(),
                    identity_point: crate::test_util::point(43.9486, 4.8083),
                    map_anchor_point: crate::test_util::point(43.9486, 4.8083),
                    bbox: None,
                    wikidata_qid: Some("Q6397".to_string()),
                    population: Some(94_200),
                    status: RegistryStatus::Resolved,
                    external_refs: Vec::new(),
                },
                RegistryCity {
                    city_id: CityId::new("nantes-fr-q12191").expect("valid city id"),
                    slug: "nantes".to_string(),
                    display_name: "Nantes".to_string(),
                    country_code: "FR".to_string(),
                    identity_point: crate::test_util::point(47.2172, -1.5539),
                    map_anchor_point: crate::test_util::point(47.2172, -1.5539),
                    bbox: None,
                    wikidata_qid: Some("Q12191".to_string()),
                    population: Some(327_734),
                    status: RegistryStatus::Resolved,
                    external_refs: Vec::new(),
                },
                RegistryCity {
                    city_id: CityId::new("toulouse-fr-q7880").expect("valid city id"),
                    slug: "toulouse".to_string(),
                    display_name: "Toulouse".to_string(),
                    country_code: "FR".to_string(),
                    identity_point: crate::test_util::point(43.6044, 1.4433),
                    map_anchor_point: crate::test_util::point(43.6044, 1.4433),
                    bbox: None,
                    wikidata_qid: Some("Q7880".to_string()),
                    population: Some(514_819),
                    status: RegistryStatus::Resolved,
                    external_refs: Vec::new(),
                },
            ],
            stations: Vec::new(),
            memberships: Vec::new(),
            name_variants: Vec::new(),
            city_facts: Vec::new(),
            city_signals: Vec::new(),
            city_authority_evidence: Vec::new(),
            membership_evidence: Vec::new(),
        };
        let mut issues = Vec::new();
        let mut remap = cities
            .iter()
            .map(|city| (city.city_id.clone(), city.city_id.clone()))
            .collect::<BTreeMap<_, _>>();

        let stats = apply_registry_city_authority(
            &mut cities,
            &mut remap,
            &overlay,
            "europe-aggregate",
            &mut issues,
        );

        assert_eq!(cities[0].city_id.as_str(), "paris-fr-q90");
        assert_eq!(cities[0].wikidata_qid.as_deref(), Some("Q90"));
        assert_eq!(cities[0].population, Some(2_243_739));
        assert_eq!(cities[1].city_id.as_str(), "avignon-fr-q6397");
        assert_eq!(cities[1].wikidata_qid.as_deref(), Some("Q6397"));
        assert_eq!(cities[1].population, Some(94_200));
        assert_eq!(cities[2].city_id.as_str(), "nantes-fr-q12191");
        assert_eq!(cities[2].display_name, "Nantes");
        assert_eq!(cities[2].country_code, "FR");
        assert_eq!(cities[2].wikidata_qid.as_deref(), Some("Q12191"));
        assert_eq!(cities[3].city_id.as_str(), "toulouse-fr-q7880");
        assert_eq!(cities[3].display_name, "Toulouse");
        assert_eq!(cities[3].country_code, "FR");
        assert_eq!(cities[3].location.lat(), 43.6044);
        assert_eq!(cities[3].location.lon(), 1.4433);
        assert_eq!(cities[3].wikidata_qid.as_deref(), Some("Q7880"));
        assert_eq!(
            remap
                .get(&CityId::new("nantes-ch-8fefd121").expect("valid city id"))
                .expect("remapped nantes")
                .as_str(),
            "nantes-fr-q12191"
        );
        assert_eq!(
            remap
                .get(&CityId::new("toulouse-matabiau-ch-099c66c9").expect("valid city id"))
                .expect("remapped toulouse")
                .as_str(),
            "toulouse-fr-q7880"
        );
        assert_eq!(issues.len(), 4);
        assert_eq!(stats.matched_count, 4);
        assert_eq!(stats.unmatched_count, 0);
        assert_eq!(stats.ambiguous_count, 0);
        assert_eq!(stats.country_corrected_count, 2);
        assert_eq!(stats.station_promoted_count, 1);
    }

    #[test]
    fn registry_overlay_rejects_far_alias_homonyms() {
        let mut cities = vec![
            City {
                city_id: CityId::new("tolosa-es-123").expect("valid city id"),
                slug: "tolosa".to_string(),
                display_name: "Tolosa".to_string(),
                country_code: "ES".to_string(),
                location: crate::test_util::point(43.1354, -2.0791),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![StationId::new("station-tolosa-es").expect("valid station id")],
                aliases: Vec::new(),
            },
            City {
                city_id: CityId::new("saint-martin-du-touch-fr-31555").expect("valid city id"),
                slug: "saint-martin-du-touch".to_string(),
                display_name: "Saint Martin Du Touch".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(43.5990, 1.4143),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![
                    StationId::new("station-toulouse-matabiau").expect("valid station id"),
                    StationId::new("station-toulouse-saint-agne").expect("valid station id"),
                ],
                aliases: vec!["Toulouse Matabiau".to_string()],
            },
            City {
                city_id: CityId::new("toulouse-matabiau-fr-123").expect("valid city id"),
                slug: "toulouse-matabiau".to_string(),
                display_name: "Toulouse Matabiau".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(43.6114, 1.4539),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![StationId::new("station-toulouse-fr").expect("valid station id")],
                aliases: Vec::new(),
            },
        ];
        let overlay = RegistryCanonicalBundle {
            meta: RegistryMeta {
                schema_version: 1,
                dataset_id: "test-overlay".to_string(),
                scope: "fr-test".to_string(),
                generated_at: "2026-05-10T00:00:00Z".to_string(),
            },
            cities: vec![RegistryCity {
                city_id: CityId::new("toulouse-fr-q7880").expect("valid city id"),
                slug: "toulouse".to_string(),
                display_name: "Toulouse".to_string(),
                country_code: "FR".to_string(),
                identity_point: crate::test_util::point(43.6044, 1.4433),
                map_anchor_point: crate::test_util::point(43.6044, 1.4433),
                bbox: None,
                wikidata_qid: Some("Q7880".to_string()),
                population: Some(514_819),
                status: RegistryStatus::Resolved,
                external_refs: Vec::new(),
            }],
            stations: Vec::new(),
            memberships: Vec::new(),
            name_variants: vec![RegistryNameVariant {
                city_id: CityId::new("toulouse-fr-q7880").expect("valid city id"),
                value: "Tolosa".to_string(),
                kind: RegistryNameVariantKind::CanonicalAlias,
                source: "test".to_string(),
            }],
            city_facts: Vec::new(),
            city_signals: Vec::new(),
            city_authority_evidence: Vec::new(),
            membership_evidence: Vec::new(),
        };
        let mut issues = Vec::new();
        let mut remap = cities
            .iter()
            .map(|city| (city.city_id.clone(), city.city_id.clone()))
            .collect::<BTreeMap<_, _>>();

        let stats = apply_registry_city_authority(
            &mut cities,
            &mut remap,
            &overlay,
            "europe-aggregate",
            &mut issues,
        );

        assert_eq!(stats.matched_count, 1);
        assert_eq!(cities[0].city_id.as_str(), "tolosa-es-123");
        assert_eq!(cities[0].display_name, "Tolosa");
        assert_eq!(cities[0].country_code, "ES");
        assert_eq!(cities[1].city_id.as_str(), "toulouse-fr-q7880");
        assert_eq!(cities[1].display_name, "Toulouse");
        assert_eq!(cities[1].country_code, "FR");
        assert_eq!(cities[1].location.lat(), 43.6044);
        assert_eq!(cities[1].location.lon(), 1.4433);
        assert_eq!(cities[1].wikidata_qid.as_deref(), Some("Q7880"));
        assert_eq!(cities[2].city_id.as_str(), "toulouse-matabiau-fr-123");
        assert_eq!(
            remap
                .get(&CityId::new("saint-martin-du-touch-fr-31555").expect("valid city id"))
                .expect("remapped station-rich Toulouse cluster")
                .as_str(),
            "toulouse-fr-q7880"
        );
    }

    #[test]
    fn registry_overlay_skips_ambiguous_equal_score_matches() {
        let mut cities = vec![
            aetrain_domain::City {
                city_id: CityId::new("saint-etienne-fr-a").expect("valid city id"),
                slug: "saint-etienne".to_string(),
                display_name: "Saint Etienne".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(45.4397, 4.3872),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: Vec::new(),
                aliases: Vec::new(),
            },
            aetrain_domain::City {
                city_id: CityId::new("saint-etienne-fr-b").expect("valid city id"),
                slug: "saint-etienne".to_string(),
                display_name: "Saint Etienne".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(45.4397, 4.3872),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: Vec::new(),
                aliases: Vec::new(),
            },
        ];
        let overlay = RegistryCanonicalBundle {
            meta: RegistryMeta {
                schema_version: 1,
                dataset_id: "registry-test".to_string(),
                scope: "fr-test".to_string(),
                generated_at: "2026-05-10T00:00:00Z".to_string(),
            },
            cities: vec![RegistryCity {
                city_id: CityId::new("saint-etienne-fr-q42716").expect("valid city id"),
                slug: "saint-etienne".to_string(),
                display_name: "Saint Etienne".to_string(),
                country_code: "FR".to_string(),
                identity_point: crate::test_util::point(45.4397, 4.3872),
                map_anchor_point: crate::test_util::point(45.4397, 4.3872),
                bbox: None,
                wikidata_qid: Some("Q42716".to_string()),
                population: Some(199_000),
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
        let mut issues = Vec::new();
        let mut remap = cities
            .iter()
            .map(|city| (city.city_id.clone(), city.city_id.clone()))
            .collect::<BTreeMap<_, _>>();

        let stats = apply_registry_city_authority(
            &mut cities,
            &mut remap,
            &overlay,
            "europe-aggregate",
            &mut issues,
        );

        assert_eq!(stats.matched_count, 0);
        assert_eq!(stats.unmatched_count, 0);
        assert_eq!(stats.ambiguous_count, 1);
        assert!(cities.iter().all(|city| city.wikidata_qid.is_none()));
        assert_eq!(issues.len(), 1);
    }
}

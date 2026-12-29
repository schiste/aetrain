use super::*;

pub(super) fn station_mappings_by_city(
    report: &StationMappingReport,
) -> BTreeMap<aetrain_domain::CityId, Vec<&crate::StationMappingRecord>> {
    let mut grouped = BTreeMap::<_, Vec<_>>::new();
    for record in &report.records {
        grouped
            .entry(record.city_id.clone())
            .or_default()
            .push(record);
    }
    grouped
}

pub(super) fn cleanup_station_like_and_zz_residual_cities(
    cities: &mut Vec<aetrain_domain::City>,
    city_id_remap: &mut BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
    station_mappings: &StationMappingReport,
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) {
    let mapping_by_city = station_mappings_by_city(station_mappings);
    let snapshot = cities.clone();
    let effective_country_by_city = snapshot
        .iter()
        .map(|city| {
            (
                city.city_id.clone(),
                effective_city_country_code(city, station_mappings),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let parent_match_keys_by_city = snapshot
        .iter()
        .map(|city| (city.city_id.clone(), parent_city_match_keys(city)))
        .collect::<BTreeMap<_, _>>();
    let authoritative_parent_prefix_index = build_authoritative_parent_prefix_index(&snapshot);
    let mut remap = BTreeMap::<aetrain_domain::CityId, aetrain_domain::CityId>::new();

    for city in cities.iter_mut() {
        if let Some(country_code) = infer_country_code_from_station_mappings(city, station_mappings)
        {
            if city.country_code == "ZZ" {
                city.country_code = country_code.clone();
                issues.push(NormalizationIssue {
                    severity: crate::IssueSeverity::Info,
                    source_id: aggregate_source_id.to_string(),
                    entity_ref: city.city_id.to_string(),
                    message: format!(
                        "corrected aggregate ZZ city {} to country {} from station evidence",
                        city.display_name, country_code
                    ),
                });
            } else if city.country_code != country_code && city.wikidata_qid.is_none() {
                let original_country_code = city.country_code.clone();
                city.country_code = country_code.clone();
                issues.push(NormalizationIssue {
                    severity: crate::IssueSeverity::Info,
                    source_id: aggregate_source_id.to_string(),
                    entity_ref: city.city_id.to_string(),
                    message: format!(
                        "corrected weak aggregate city country for {} from {} to {} using station evidence",
                        city.display_name, original_country_code, country_code
                    ),
                });
            }
        }

        if let Some(cleaned_display_name) =
            cleaned_residual_city_display_name(city, mapping_by_city.get(&city.city_id))
            && cleaned_display_name != city.display_name
        {
            let original_display_name = city.display_name.clone();
            if !city
                .aliases
                .iter()
                .any(|alias| alias == &original_display_name)
            {
                city.aliases.push(original_display_name.clone());
            }
            city.display_name = cleaned_display_name.clone();
            city.slug = city_identity_key(&cleaned_display_name).replace(' ', "-");
            issues.push(NormalizationIssue {
                severity: crate::IssueSeverity::Info,
                source_id: aggregate_source_id.to_string(),
                entity_ref: city.city_id.to_string(),
                message: format!(
                    "cleaned aggregate residual city display name from {} to {}",
                    original_display_name, cleaned_display_name
                ),
            });
        }

        if let Some(expanded_display_name) = explicit_abbreviation_expansion(city) {
            let original_display_name = city.display_name.clone();
            let expanded_key = comparable_place_key(&expanded_display_name);
            let effective_country = effective_country_by_city
                .get(&city.city_id)
                .cloned()
                .unwrap_or_else(|| city.country_code.clone());
            let mut candidates = snapshot
                .iter()
                .filter(|parent| parent.city_id != city.city_id)
                .filter(|parent| {
                    effective_country_by_city
                        .get(&parent.city_id)
                        .is_some_and(|country| *country == effective_country)
                })
                .filter(|parent| {
                    comparable_place_key(&city_identity_key(&parent.display_name)) == expanded_key
                })
                .filter_map(|parent| {
                    let distance_meters = geo_distance_meters(city.location, parent.location);
                    (distance_meters <= AGGREGATE_CITY_MERGE_DISTANCE_METERS as f64)
                        .then_some((parent, distance_meters))
                })
                .collect::<Vec<_>>();
            candidates.sort_by(|left, right| {
                left.1
                    .partial_cmp(&right.1)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            if let Some((parent, _)) = candidates.first().copied() {
                remap.insert(city.city_id.clone(), parent.city_id.clone());
                issues.push(NormalizationIssue {
                    severity: crate::IssueSeverity::Info,
                    source_id: aggregate_source_id.to_string(),
                    entity_ref: city.city_id.to_string(),
                    message: format!(
                        "demoted aggregate abbreviated city {} into canonical parent city {}",
                        original_display_name, parent.display_name
                    ),
                });
            } else if expanded_display_name != city.display_name {
                if !city
                    .aliases
                    .iter()
                    .any(|alias| alias == &original_display_name)
                {
                    city.aliases.push(original_display_name.clone());
                }
                city.display_name = expanded_display_name.clone();
                city.slug = city_identity_key(&expanded_display_name).replace(' ', "-");
                issues.push(NormalizationIssue {
                    severity: crate::IssueSeverity::Info,
                    source_id: aggregate_source_id.to_string(),
                    entity_ref: city.city_id.to_string(),
                    message: format!(
                        "expanded aggregate abbreviated city display name from {} to {}",
                        original_display_name, expanded_display_name
                    ),
                });
                if city.display_name == "Berlin"
                    && let Some(parent) = snapshot.iter().find(|parent| {
                        parent.city_id != city.city_id
                            && effective_country_by_city
                                .get(&parent.city_id)
                                .is_some_and(|country| country == "DE")
                            && comparable_place_key(&city_identity_key(&parent.display_name))
                                == "berlin"
                    })
                {
                    remap.insert(city.city_id.clone(), parent.city_id.clone());
                }
            }
        }

        if normalize_name(&city.display_name) == "s"
            && city.wikidata_qid.is_none()
            && let Some(parent) =
                best_major_parent_for_generic_s_cluster(city, &snapshot, &effective_country_by_city)
        {
            remap.insert(city.city_id.clone(), parent.city_id.clone());
            issues.push(NormalizationIssue {
                severity: crate::IssueSeverity::Info,
                source_id: aggregate_source_id.to_string(),
                entity_ref: city.city_id.to_string(),
                message: format!(
                    "demoted aggregate generic S-prefix city {} into parent city {}",
                    city.display_name, parent.display_name
                ),
            });
            continue;
        }

        if is_fallback_reference_gap_singleton_city(
            city,
            mapping_by_city
                .get(&city.city_id)
                .map(|records| records.as_slice()),
        ) && let Some(parent) = best_parent_for_fallback_gap_alias_match(
            city,
            &snapshot,
            mapping_by_city
                .get(&city.city_id)
                .map(|records| records.as_slice()),
            &effective_country_by_city,
            &parent_match_keys_by_city,
        ) {
            remap.insert(city.city_id.clone(), parent.city_id.clone());
            issues.push(NormalizationIssue {
                severity: crate::IssueSeverity::Info,
                source_id: aggregate_source_id.to_string(),
                entity_ref: city.city_id.to_string(),
                message: format!(
                    "demoted aggregate fallback-gap singleton city {} into authoritative parent city {}",
                    city.display_name, parent.display_name
                ),
            });
            continue;
        }

        if is_weak_singleton_city(city)
            && let Some(parent) = best_authoritative_parent_for_alias_singleton(
                city,
                &snapshot,
                mapping_by_city
                    .get(&city.city_id)
                    .map(|records| records.as_slice()),
                &effective_country_by_city,
                &parent_match_keys_by_city,
            )
        {
            remap.insert(city.city_id.clone(), parent.city_id.clone());
            issues.push(NormalizationIssue {
                severity: crate::IssueSeverity::Info,
                source_id: aggregate_source_id.to_string(),
                entity_ref: city.city_id.to_string(),
                message: format!(
                    "demoted weak singleton city {} into authoritative alias parent city {}",
                    city.display_name, parent.display_name
                ),
            });
            continue;
        }

        let effective_country = effective_country_by_city
            .get(&city.city_id)
            .cloned()
            .unwrap_or_else(|| city.country_code.clone());
        let allow_prefixed_parent = is_weak_singleton_city(city)
            && has_authoritative_prefixed_parent_candidate(
                city,
                &authoritative_parent_prefix_index,
            );
        if city.station_ids.len() != 1
            || (!is_station_qualified_city_name(&city.display_name) && !allow_prefixed_parent)
        {
            continue;
        }

        let child_keys = station_like_parent_keys(
            city,
            mapping_by_city
                .get(&city.city_id)
                .map(|records| records.as_slice()),
        );
        let allow_nearby_fallback = starts_with_urban_platform_label(&city.display_name);
        let mut candidates = snapshot
            .iter()
            .filter(|parent| parent.city_id != city.city_id)
            .filter_map(|parent| {
                station_like_parent_match_score(
                    city,
                    parent,
                    &effective_country,
                    &child_keys,
                    allow_nearby_fallback,
                    allow_prefixed_parent,
                )
                .map(|score| (parent, score))
            })
            .collect::<Vec<_>>();
        candidates.sort_by(|left, right| right.1.cmp(&left.1));
        if candidates.is_empty() {
            continue;
        }
        if candidates.len() >= 2 && candidates[0].1 == candidates[1].1 {
            continue;
        }
        let parent = candidates[0].0;
        remap.insert(city.city_id.clone(), parent.city_id.clone());
        issues.push(NormalizationIssue {
            severity: crate::IssueSeverity::Info,
            source_id: aggregate_source_id.to_string(),
            entity_ref: city.city_id.to_string(),
            message: format!(
                "demoted aggregate station-like singleton city {} into parent city {}",
                city.display_name, parent.display_name
            ),
        });
    }

    if remap.is_empty() {
        return;
    }
    for (from_city_id, to_city_id) in &remap {
        rebind_city_id_remap(city_id_remap, from_city_id, to_city_id);
    }
    *cities = collapse_cities_by_remap(cities.drain(..), &remap)
        .into_values()
        .collect();
}

pub(super) fn effective_city_country_code(
    city: &aetrain_domain::City,
    station_mappings: &StationMappingReport,
) -> String {
    infer_country_code_from_station_mappings(city, station_mappings)
        .unwrap_or_else(|| city.country_code.clone())
}

pub(super) fn is_fallback_reference_gap_singleton_city(
    city: &aetrain_domain::City,
    station_records: Option<&[&crate::StationMappingRecord]>,
) -> bool {
    city.wikidata_qid.is_none()
        && city.station_ids.len() == 1
        && station_records.is_some_and(|records| {
            !records.is_empty()
                && records.iter().all(|record| {
                    record.mapping_strategy == crate::StationMappingStrategy::FallbackReferenceGap
                })
        })
}

pub(super) fn is_weak_singleton_city(city: &aetrain_domain::City) -> bool {
    city.wikidata_qid.is_none() && city.population.is_none() && city.station_ids.len() == 1
}

pub(super) fn is_authoritative_city(city: &aetrain_domain::City) -> bool {
    city.wikidata_qid.is_some() || city.population.is_some() || city_id_has_registry_qid(city)
}

pub(super) fn build_authoritative_parent_prefix_index(
    cities: &[aetrain_domain::City],
) -> BTreeMap<String, Vec<String>> {
    let mut index = BTreeMap::<String, Vec<String>>::new();
    for city in cities {
        if !is_authoritative_city(city) || city.station_ids.len() <= 1 {
            continue;
        }
        let key = normalize_name(&city.display_name);
        let Some(first_token) = key.split_whitespace().next() else {
            continue;
        };
        index.entry(first_token.to_string()).or_default().push(key);
    }
    index
}

pub(super) fn has_authoritative_prefixed_parent_candidate(
    city: &aetrain_domain::City,
    authoritative_parent_prefix_index: &BTreeMap<String, Vec<String>>,
) -> bool {
    let child_key = normalize_name(&city.display_name);
    let Some(first_token) = child_key.split_whitespace().next() else {
        return false;
    };
    authoritative_parent_prefix_index
        .get(first_token)
        .is_some_and(|parent_keys| {
            parent_keys.iter().any(|parent_key| {
                !parent_key.is_empty()
                    && child_key != *parent_key
                    && child_key
                        .strip_prefix(parent_key)
                        .is_some_and(|suffix| suffix.starts_with(' '))
            })
        })
}

pub(super) fn best_authoritative_parent_for_alias_singleton<'a>(
    city: &aetrain_domain::City,
    snapshot: &'a [aetrain_domain::City],
    station_records: Option<&[&crate::StationMappingRecord]>,
    effective_country_by_city: &BTreeMap<aetrain_domain::CityId, String>,
    parent_match_keys_by_city: &BTreeMap<aetrain_domain::CityId, BTreeSet<String>>,
) -> Option<&'a aetrain_domain::City> {
    let effective_country = effective_country_by_city
        .get(&city.city_id)
        .cloned()
        .unwrap_or_else(|| city.country_code.clone());
    let child_keys = city_and_station_match_keys(city, station_records);
    if child_keys.is_empty() {
        return None;
    }

    let mut candidates = snapshot
        .iter()
        .filter(|parent| parent.city_id != city.city_id)
        .filter(|parent| is_authoritative_city(parent))
        .filter(|parent| parent.station_ids.len() > city.station_ids.len())
        .filter(|parent| {
            effective_country_by_city
                .get(&parent.city_id)
                .is_some_and(|country| *country == effective_country)
        })
        .filter(|parent| {
            parent_match_keys_by_city
                .get(&parent.city_id)
                .is_some_and(|keys| keys.iter().any(|key| child_keys.contains(key)))
        })
        .filter_map(|parent| {
            let distance_meters =
                geo_distance_meters(city.location, parent.location).round() as u32;
            (distance_meters <= 5_000).then_some((parent, distance_meters))
        })
        .collect::<Vec<_>>();
    candidates.sort_by(|left, right| {
        authoritative_alias_parent_score(left.0, left.1)
            .cmp(&authoritative_alias_parent_score(right.0, right.1))
            .reverse()
    });
    if candidates.len() >= 2
        && authoritative_alias_parent_score(candidates[0].0, candidates[0].1)
            == authoritative_alias_parent_score(candidates[1].0, candidates[1].1)
    {
        return None;
    }
    candidates.first().map(|(parent, _)| *parent)
}

pub(super) fn city_and_station_match_keys(
    city: &aetrain_domain::City,
    station_records: Option<&[&crate::StationMappingRecord]>,
) -> BTreeSet<String> {
    let mut keys = parent_city_match_keys(city);
    if let Some(records) = station_records {
        for record in records {
            keys.insert(comparable_place_key(&city_identity_key(
                &record.station_display_name,
            )));
            keys.insert(comparable_place_key(&normalize_name(
                &record.station_display_name,
            )));
        }
    }
    keys.retain(|key| !key.is_empty());
    keys
}

pub(super) fn authoritative_alias_parent_score(
    city: &aetrain_domain::City,
    distance_meters: u32,
) -> (u8, usize, usize, std::cmp::Reverse<u32>) {
    (
        u8::from(city.wikidata_qid.is_some() || city.population.is_some()),
        city.station_ids.len(),
        city.aliases.len(),
        std::cmp::Reverse(distance_meters),
    )
}

pub(super) fn best_parent_for_fallback_gap_alias_match<'a>(
    city: &aetrain_domain::City,
    snapshot: &'a [aetrain_domain::City],
    station_records: Option<&[&crate::StationMappingRecord]>,
    effective_country_by_city: &BTreeMap<aetrain_domain::CityId, String>,
    parent_match_keys_by_city: &BTreeMap<aetrain_domain::CityId, BTreeSet<String>>,
) -> Option<&'a aetrain_domain::City> {
    let effective_country = effective_country_by_city
        .get(&city.city_id)
        .cloned()
        .unwrap_or_else(|| city.country_code.clone());
    let child_keys = station_like_parent_keys(city, station_records);
    if child_keys.is_empty() {
        return None;
    }

    let mut candidates = snapshot
        .iter()
        .filter(|parent| parent.city_id != city.city_id)
        .filter(|parent| {
            effective_country_by_city
                .get(&parent.city_id)
                .is_some_and(|country| *country == effective_country)
        })
        .filter(|parent| {
            parent_match_keys_by_city
                .get(&parent.city_id)
                .is_some_and(|keys| keys.iter().any(|key| child_keys.contains(key)))
        })
        .filter_map(|parent| {
            let distance_meters =
                geo_distance_meters(city.location, parent.location).round() as u32;
            (distance_meters <= 10_000).then_some((parent, distance_meters))
        })
        .collect::<Vec<_>>();
    candidates.sort_by(|left, right| {
        fallback_gap_parent_match_score(left.0)
            .cmp(&fallback_gap_parent_match_score(right.0))
            .then_with(|| left.1.cmp(&right.1))
            .reverse()
    });
    if candidates.len() >= 2
        && fallback_gap_parent_match_score(candidates[0].0)
            == fallback_gap_parent_match_score(candidates[1].0)
        && candidates[0].1 == candidates[1].1
    {
        return None;
    }
    candidates.first().map(|(parent, _)| *parent)
}

pub(super) fn fallback_gap_parent_match_score(city: &aetrain_domain::City) -> (u8, usize, usize) {
    (
        u8::from(city_id_has_registry_qid(city) || city.wikidata_qid.is_some()),
        city.station_ids.len(),
        city.aliases.len(),
    )
}

pub(super) fn cleaned_residual_city_display_name(
    city: &aetrain_domain::City,
    station_records: Option<&Vec<&crate::StationMappingRecord>>,
) -> Option<String> {
    if !is_station_qualified_city_name(&city.display_name)
        && route_like_candidate_record(city).is_none()
        && !matches!(normalize_name(&city.display_name).as_str(), "ay f")
    {
        return None;
    }

    if normalize_name(&city.display_name) == "ay f" {
        return Some("Ay".to_string());
    }

    let mut names = vec![city.display_name.clone()];
    names.extend(city.aliases.clone());
    if let Some(records) = station_records {
        names.extend(
            records
                .iter()
                .map(|record| record.station_display_name.clone()),
        );
    }

    let mut candidates = BTreeSet::new();
    for name in names {
        let cleaned_key = city_identity_key(&name);
        if !cleaned_key.is_empty()
            && is_plausible_aggregate_city_name(&cleaned_key)
            && cleaned_key.split_whitespace().all(|token| {
                !token.chars().any(|ch| ch.is_ascii_digit())
                    && !is_route_designator_token(token)
                    && !is_street_suffix_token(token)
            })
        {
            candidates.insert(title_case_ascii_name(&cleaned_key));
        }
        if let Some(route_key) = route_like_primary_parent_key(&name)
            && is_plausible_aggregate_city_name(&route_key)
        {
            candidates.insert(title_case_ascii_name(&route_key));
        }
    }

    candidates.into_iter().max_by(|left, right| {
        canonical_cleaned_name_rank(left).cmp(&canonical_cleaned_name_rank(right))
    })
}

pub(super) fn canonical_cleaned_name_rank(
    value: &str,
) -> (usize, usize, std::cmp::Reverse<String>) {
    let normalized = normalize_name(value);
    (
        normalized.split_whitespace().count(),
        normalized.len(),
        std::cmp::Reverse(normalized),
    )
}

pub(super) fn explicit_abbreviation_expansion(city: &aetrain_domain::City) -> Option<String> {
    let normalized = normalize_name(&city.display_name);
    if let Some(expanded) = explicit_abbreviation_code_expansion(&city.country_code, &normalized) {
        return Some(expanded);
    }
    // DELFI also names main stations "<code> Hbf ..." ("MG Hbf /Europaplatz"):
    // the code followed by a main-station qualifier is the same city.
    let mut tokens = normalized.split_whitespace();
    let code = tokens.next()?;
    let rest = tokens.collect::<Vec<_>>();
    if rest.is_empty() || !rest.iter().any(|token| matches!(*token, "hbf" | "bf")) {
        return None;
    }
    explicit_abbreviation_code_expansion(&city.country_code, code)
}

fn explicit_abbreviation_code_expansion(country_code: &str, code: &str) -> Option<String> {
    match (country_code, code) {
        ("DE", "d") => Some("Dusseldorf".to_string()),
        ("DE", "fds") => Some("Freudenstadt".to_string()),
        ("DE", "gd") => Some("Schwabisch Gmund".to_string()),
        ("DE", "ma") => Some("Mannheim".to_string()),
        ("DE", "me") => Some("Mettmann".to_string()),
        ("DE", "mg") => Some("Monchengladbach".to_string()),
        ("DE", "s") => Some("Berlin".to_string()),
        _ => None,
    }
}

pub(super) fn best_major_parent_for_generic_s_cluster<'a>(
    city: &aetrain_domain::City,
    snapshot: &'a [aetrain_domain::City],
    effective_country_by_city: &BTreeMap<aetrain_domain::CityId, String>,
) -> Option<&'a aetrain_domain::City> {
    if normalize_name(&city.display_name) != "s" {
        return None;
    }
    let effective_country = effective_country_by_city
        .get(&city.city_id)
        .cloned()
        .unwrap_or_else(|| city.country_code.clone());
    snapshot
        .iter()
        .filter(|parent| parent.city_id != city.city_id)
        .filter(|parent| {
            effective_country_by_city
                .get(&parent.city_id)
                .is_some_and(|country| *country == effective_country)
        })
        .filter(|parent| normalize_name(&parent.display_name) != "s")
        .filter_map(|parent| {
            let distance_meters = geo_distance_meters(city.location, parent.location);
            (distance_meters <= AGGREGATE_CITY_MERGE_DISTANCE_METERS as f64).then_some((
                parent,
                (
                    parent.interest_score.unwrap_or(0),
                    parent.station_ids.len(),
                    std::cmp::Reverse(distance_meters.round() as u32),
                ),
            ))
        })
        .max_by(|left, right| left.1.cmp(&right.1))
        .map(|(parent, _)| parent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{StationMappingRecord, StationMappingStrategy};
    use aetrain_domain::{City, CityId, StationId};

    #[test]
    fn cleanup_station_like_and_zz_residual_cities_demotes_and_corrects() {
        let karlsruhe_id = CityId::new("karlsruhe-de-36d8b6bc").expect("valid city id");
        let residual_id =
            CityId::new("ka-hauptbahnhof-vorplatz-de-98d98592").expect("valid city id");
        let perl_id = CityId::new("perl-zz-66383162").expect("valid city id");
        let mut cities = vec![
            City {
                city_id: karlsruhe_id.clone(),
                slug: "karlsruhe".to_string(),
                display_name: "Karlsruhe".to_string(),
                country_code: "DE".to_string(),
                location: crate::test_util::point(48.9885, 8.3908),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: (0..12)
                    .map(|index| {
                        StationId::new(format!("station-karlsruhe-{index}"))
                            .expect("valid station id")
                    })
                    .collect(),
                aliases: Vec::new(),
            },
            City {
                city_id: residual_id.clone(),
                slug: "ka-hauptbahnhof-vorplatz".to_string(),
                display_name: "Ka Hauptbahnhof Vorplatz".to_string(),
                country_code: "DE".to_string(),
                location: crate::test_util::point(48.994346, 8.399587),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![
                    StationId::new("station-de-delfi-gtfs-d27d9101").expect("valid station id"),
                ],
                aliases: Vec::new(),
            },
            City {
                city_id: perl_id.clone(),
                slug: "perl".to_string(),
                display_name: "Perl".to_string(),
                country_code: "ZZ".to_string(),
                location: crate::test_util::point(49.4731, 6.3693),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![
                    StationId::new("station-uic-80251967").expect("valid station id"),
                    StationId::new("station-uic-87697839").expect("valid station id"),
                ],
                aliases: Vec::new(),
            },
        ];
        let station_mappings = StationMappingReport {
            records: vec![
                StationMappingRecord {
                    station_key: "de:08212:89".to_string(),
                    station_id: StationId::new("station-de-delfi-gtfs-d27d9101")
                        .expect("valid station id"),
                    city_id: residual_id.clone(),
                    city_cluster_key: "gtfs-basic-de-ka-0".to_string(),
                    station_display_name: "KA Hauptbahnhof (Vorplatz)".to_string(),
                    mapping_strategy: StationMappingStrategy::GtfsStemCluster,
                    confidence: 60,
                    matched_reference_id: None,
                    matched_reference_name: None,
                    override_id: None,
                    source_refs: Vec::new(),
                },
                StationMappingRecord {
                    station_key: "StopArea:OCE80251967".to_string(),
                    station_id: StationId::new("station-uic-80251967").expect("valid station id"),
                    city_id: perl_id.clone(),
                    city_cluster_key: "fallback-perl-80251967".to_string(),
                    station_display_name: "Perl".to_string(),
                    mapping_strategy: StationMappingStrategy::FallbackReferenceGap,
                    confidence: 50,
                    matched_reference_id: None,
                    matched_reference_name: None,
                    override_id: None,
                    source_refs: Vec::new(),
                },
                StationMappingRecord {
                    station_key: "StopArea:OCE87697839".to_string(),
                    station_id: StationId::new("station-uic-87697839").expect("valid station id"),
                    city_id: perl_id.clone(),
                    city_cluster_key: "fallback-perl-gare-routiere-87697839".to_string(),
                    station_display_name: "Perl Gare Routière".to_string(),
                    mapping_strategy: StationMappingStrategy::FallbackReferenceGap,
                    confidence: 50,
                    matched_reference_id: None,
                    matched_reference_name: None,
                    override_id: None,
                    source_refs: Vec::new(),
                },
            ],
        };
        let mut remap = BTreeMap::new();
        let mut issues = Vec::new();

        cleanup_station_like_and_zz_residual_cities(
            &mut cities,
            &mut remap,
            &station_mappings,
            "europe-aggregate",
            &mut issues,
        );

        assert!(!cities.iter().any(|city| city.city_id == residual_id));
        assert_eq!(remap.get(&residual_id).cloned(), Some(karlsruhe_id.clone()));
        let perl = cities
            .iter()
            .find(|city| city.city_id == perl_id)
            .expect("perl city should remain");
        assert_eq!(perl.country_code, "DE");
    }

    #[test]
    fn cleanup_station_like_and_zz_residual_cities_demotes_fallback_gap_alias_match() {
        let lyon_id = CityId::new("lyon-fr-q456").expect("valid city id");
        let residual_id =
            CityId::new("lyon-vaise-gare-routiere-zz-6e92fbd5").expect("valid city id");
        let mut cities = vec![
            City {
                city_id: lyon_id.clone(),
                slug: "lyon".to_string(),
                display_name: "Lyon".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(45.761011, 4.827087),
                wikidata_qid: Some("Q456".to_string()),
                population: Some(522_969),
                interest_score: Some(10),
                station_ids: vec![
                    StationId::new("station-uic-87723197").expect("valid station id"),
                    StationId::new("station-uic-87722025").expect("valid station id"),
                ],
                aliases: vec!["Lyon Vaise".to_string()],
            },
            City {
                city_id: residual_id.clone(),
                slug: "lyon-vaise".to_string(),
                display_name: "Lyon Vaise".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(45.779611, 4.803685),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![
                    StationId::new("station-uic-87697045").expect("valid station id"),
                ],
                aliases: vec!["Lyon Vaise Gare Routiere".to_string()],
            },
        ];
        let station_mappings = StationMappingReport {
            records: vec![StationMappingRecord {
                station_key: "StopArea:OCE87697045".to_string(),
                station_id: StationId::new("station-uic-87697045").expect("valid station id"),
                city_id: residual_id.clone(),
                city_cluster_key: "fallback-lyon-vaise-gare-routiere-87697045".to_string(),
                station_display_name: "Lyon-Vaise-Gare-Routière".to_string(),
                mapping_strategy: StationMappingStrategy::FallbackReferenceGap,
                confidence: 50,
                matched_reference_id: None,
                matched_reference_name: None,
                override_id: None,
                source_refs: Vec::new(),
            }],
        };
        let mut remap = BTreeMap::new();
        let mut issues = Vec::new();

        cleanup_station_like_and_zz_residual_cities(
            &mut cities,
            &mut remap,
            &station_mappings,
            "europe-aggregate",
            &mut issues,
        );

        assert!(!cities.iter().any(|city| city.city_id == residual_id));
        assert_eq!(remap.get(&residual_id).cloned(), Some(lyon_id));
    }

    #[test]
    fn cleanup_station_like_and_zz_residual_cities_demotes_authoritative_alias_singleton() {
        let toulouse_id = CityId::new("toulouse-fr-q7880").expect("valid city id");
        let residual_id = CityId::new("toulouse-matabiau-ch-099c66c9").expect("valid city id");
        let blagnac_id = CityId::new("blagnac-fr-31069").expect("valid city id");
        let mut cities = vec![
            City {
                city_id: toulouse_id.clone(),
                slug: "toulouse".to_string(),
                display_name: "Toulouse".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(43.6044, 1.4433),
                wikidata_qid: Some("Q7880".to_string()),
                population: Some(514_819),
                interest_score: Some(10),
                station_ids: vec![
                    StationId::new("station-uic-87611004").expect("valid station id"),
                    StationId::new("station-uic-87611301").expect("valid station id"),
                ],
                aliases: vec!["Toulouse Matabiau".to_string()],
            },
            City {
                city_id: residual_id.clone(),
                slug: "toulouse-matabiau".to_string(),
                display_name: "Toulouse Matabiau".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(43.6114, 1.4539),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![StationId::new("station-uic-8761100").expect("valid station id")],
                aliases: Vec::new(),
            },
            City {
                city_id: blagnac_id.clone(),
                slug: "blagnac".to_string(),
                display_name: "Blagnac".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(43.635, 1.390),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![
                    StationId::new("station-uic-87611800").expect("valid station id"),
                ],
                aliases: Vec::new(),
            },
        ];
        let station_mappings = StationMappingReport {
            records: vec![
                StationMappingRecord {
                    station_key: "StopArea:OCE8761100".to_string(),
                    station_id: StationId::new("station-uic-8761100").expect("valid station id"),
                    city_id: residual_id.clone(),
                    city_cluster_key: "fallback-toulouse-matabiau".to_string(),
                    station_display_name: "Toulouse Matabiau".to_string(),
                    mapping_strategy: StationMappingStrategy::GtfsStemCluster,
                    confidence: 60,
                    matched_reference_id: None,
                    matched_reference_name: None,
                    override_id: None,
                    source_refs: Vec::new(),
                },
                StationMappingRecord {
                    station_key: "StopArea:OCE87611800".to_string(),
                    station_id: StationId::new("station-uic-87611800").expect("valid station id"),
                    city_id: blagnac_id.clone(),
                    city_cluster_key: "fallback-blagnac".to_string(),
                    station_display_name: "Blagnac".to_string(),
                    mapping_strategy: StationMappingStrategy::GtfsStemCluster,
                    confidence: 60,
                    matched_reference_id: None,
                    matched_reference_name: None,
                    override_id: None,
                    source_refs: Vec::new(),
                },
            ],
        };
        let mut remap = BTreeMap::new();
        let mut issues = Vec::new();

        cleanup_station_like_and_zz_residual_cities(
            &mut cities,
            &mut remap,
            &station_mappings,
            "europe-aggregate",
            &mut issues,
        );

        assert!(!cities.iter().any(|city| city.city_id == residual_id));
        assert!(cities.iter().any(|city| city.city_id == blagnac_id));
        assert_eq!(remap.get(&residual_id).cloned(), Some(toulouse_id.clone()));
        let toulouse = cities
            .iter()
            .find(|city| city.city_id == toulouse_id)
            .expect("Toulouse should remain");
        assert_eq!(toulouse.location.lat(), 43.6044);
        assert_eq!(toulouse.location.lon(), 1.4433);
        assert!(
            toulouse
                .station_ids
                .contains(&StationId::new("station-uic-8761100").expect("valid station id"))
        );
    }

    #[test]
    fn cleanup_station_like_and_zz_residual_cities_demotes_prefixed_terminal_singleton() {
        let paris_id = CityId::new("paris-fr-q90").expect("valid city id");
        let residual_id = CityId::new("paris-montparnasse-nl-a1c4abc9").expect("valid city id");
        let residual_station_id =
            StationId::new("station-nl-paris-montparnasse").expect("valid station id");
        let mut cities = vec![
            City {
                city_id: paris_id.clone(),
                slug: "paris".to_string(),
                display_name: "Paris".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(48.8566, 2.3522),
                wikidata_qid: Some("Q90".to_string()),
                population: Some(2_102_650),
                interest_score: Some(10),
                station_ids: vec![
                    StationId::new("station-fr-paris-nord").expect("valid station id"),
                    StationId::new("station-fr-paris-lyon").expect("valid station id"),
                ],
                aliases: Vec::new(),
            },
            City {
                city_id: residual_id.clone(),
                slug: "paris-montparnasse".to_string(),
                display_name: "Paris Montparnasse Point Rencontre Groupes".to_string(),
                country_code: "NL".to_string(),
                location: crate::test_util::point(48.841158, 2.318045),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![residual_station_id.clone()],
                aliases: Vec::new(),
            },
        ];
        let station_mappings = StationMappingReport {
            records: Vec::new(),
        };
        let mut remap = BTreeMap::new();
        let mut issues = Vec::new();

        cleanup_station_like_and_zz_residual_cities(
            &mut cities,
            &mut remap,
            &station_mappings,
            "europe-aggregate",
            &mut issues,
        );

        assert!(!cities.iter().any(|city| city.city_id == residual_id));
        assert_eq!(remap.get(&residual_id).cloned(), Some(paris_id.clone()));
        let paris = cities
            .iter()
            .find(|city| city.city_id == paris_id)
            .expect("Paris should remain");
        assert!(paris.station_ids.contains(&residual_station_id));
    }

    #[test]
    fn cleaned_residual_city_display_name_strips_route_like_noise() {
        let city = City {
            city_id: CityId::new("wimmenau-d-919-rue-de-la-zz-af0f2d0d").expect("valid city id"),
            slug: "wimmenau-d-919-rue-de-la".to_string(),
            display_name: "Wimmenau D 919 Rue De La".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(48.910025, 7.420315),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![StationId::new("station-uic-87642348").expect("valid station id")],
            aliases: vec!["Wimmenau D.919 - Rue de la Gare".to_string()],
        };

        assert_eq!(
            cleaned_residual_city_display_name(&city, None).as_deref(),
            Some("Wimmenau")
        );
    }

    #[test]
    fn explicit_abbreviation_expansion_maps_known_german_codes() {
        let d = City {
            city_id: CityId::new("d-de-d6d09cb7").expect("valid city id"),
            slug: "d".to_string(),
            display_name: "D".to_string(),
            country_code: "DE".to_string(),
            location: crate::test_util::point(51.2133554, 6.7755882),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![
                StationId::new("station-de-delfi-gtfs-405ced36").expect("valid station id"),
            ],
            aliases: vec!["D-Bilk S".to_string()],
        };

        assert_eq!(
            explicit_abbreviation_expansion(&d).as_deref(),
            Some("Dusseldorf")
        );

        let mg_hbf = City {
            display_name: "Mg Hbf Europaplatz".to_string(),
            ..d.clone()
        };
        assert_eq!(
            explicit_abbreviation_expansion(&mg_hbf).as_deref(),
            Some("Monchengladbach")
        );
        // A district after the code is not the main station: left alone.
        let mg_rheydt = City {
            display_name: "Mg Rheydt".to_string(),
            ..d
        };
        assert_eq!(explicit_abbreviation_expansion(&mg_rheydt), None);
    }
}

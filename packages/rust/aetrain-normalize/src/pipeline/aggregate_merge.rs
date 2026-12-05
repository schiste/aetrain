use super::*;

pub(super) struct MergedCityOutput {
    pub(super) cities: Vec<aetrain_domain::City>,
    pub(super) aliases: Vec<aetrain_dataset::AliasRecord>,
    pub(super) city_id_remap: BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
    pub(super) issues: Vec<NormalizationIssue>,
    pub(super) route_like_demotion_stats: RouteLikeDemotionStats,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct RegistryOverlayStats {
    pub(super) matched_count: u64,
    pub(super) unmatched_count: u64,
    pub(super) ambiguous_count: u64,
    pub(super) country_corrected_count: u64,
    pub(super) station_promoted_count: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct RegistryStationOverlayStats {
    pub(super) matched_count: u64,
    pub(super) applied_count: u64,
    pub(super) unmatched_count: u64,
    pub(super) conflict_count: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct RouteLikeDemotionStats {
    pub(super) demoted_count: u64,
    pub(super) unresolved_count: u64,
    pub(super) ambiguous_count: u64,
}

pub(super) fn merge_source_snapshots(inputs: &[AggregateTargetInput]) -> Vec<SourceSnapshot> {
    let mut seen = BTreeSet::new();
    let mut snapshots = Vec::new();
    for input in inputs {
        for snapshot in &input.manifest.source_snapshots {
            let key = (
                snapshot.source_id.clone(),
                snapshot.fetched_at.clone(),
                snapshot.version_hint.clone(),
            );
            if seen.insert(key) {
                snapshots.push(snapshot.clone());
            }
        }
    }
    snapshots.sort_by(|left, right| left.source_id.cmp(&right.source_id));
    snapshots
}

pub(super) fn merge_source_artifacts(
    inputs: &[AggregateTargetInput],
) -> Vec<PipelineSourceArtifact> {
    let mut deduped = BTreeMap::<String, PipelineSourceArtifact>::new();
    for input in inputs {
        for artifact in &input.manifest.source_artifacts {
            deduped
                .entry(artifact.source_id.clone())
                .and_modify(|existing| {
                    if artifact.fetched_at > existing.fetched_at {
                        *existing = artifact.clone();
                    }
                })
                .or_insert_with(|| artifact.clone());
        }
    }
    deduped.into_values().collect()
}

pub(super) fn merge_rejected_city_candidates(
    inputs: &[AggregateTargetInput],
) -> crate::RejectedCityCandidateReport {
    let mut records = Vec::new();
    for input in inputs {
        if let Some(report) = &input.rejected_city_candidates {
            records.extend(report.records.clone());
        }
    }
    crate::RejectedCityCandidateReport { records }
}

pub(super) fn merge_service_patterns(
    inputs: &[AggregateTargetInput],
    city_id_remap: &BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
    station_id_remap: &StationIdRemap,
) -> ServicePatternArtifact {
    let mut patterns = Vec::new();
    for input in inputs {
        for pattern in &input.services.patterns {
            let mut pattern = pattern.clone();
            remap_service_pattern_city_ids(&mut pattern, city_id_remap);
            remap_service_pattern_station_ids(&mut pattern, station_id_remap);
            patterns.push(pattern);
        }
    }
    patterns.sort_by(|left, right| {
        left.source_id
            .cmp(&right.source_id)
            .then_with(|| left.route_id.cmp(&right.route_id))
            .then_with(|| left.pattern_id.cmp(&right.pattern_id))
    });
    ServicePatternArtifact {
        schema_version: aetrain_domain::DATASET_SCHEMA_VERSION,
        patterns,
    }
}

pub(super) fn remap_service_pattern_city_ids(
    pattern: &mut ServicePatternRecord,
    city_id_remap: &BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
) {
    for stop in &mut pattern.stops {
        if let Some(city_id) = stop.city_id.clone() {
            stop.city_id = Some(resolve_remapped_city_id(&city_id, city_id_remap));
        }
    }
}

/// Rewrites every stop's station reference to its canonical station.
pub(super) fn remap_service_pattern_station_ids(
    pattern: &mut ServicePatternRecord,
    station_id_remap: &StationIdRemap,
) {
    for stop in &mut pattern.stops {
        if let Some(station_id) = stop.station_id.clone() {
            stop.station_id = Some(station_id_remap.resolve(&station_id));
        }
    }
}

pub(super) fn resolve_remapped_city_id(
    city_id: &aetrain_domain::CityId,
    city_id_remap: &BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
) -> aetrain_domain::CityId {
    city_id_remap
        .get(city_id)
        .cloned()
        .unwrap_or_else(|| city_id.clone())
}

pub(super) fn filter_service_patterns_to_cities(
    services: &mut ServicePatternArtifact,
    cities: &[aetrain_domain::City],
) {
    let retained_city_ids = cities
        .iter()
        .map(|city| city.city_id.clone())
        .collect::<BTreeSet<_>>();
    for pattern in &mut services.patterns {
        for stop in &mut pattern.stops {
            if stop
                .city_id
                .as_ref()
                .is_some_and(|city_id| !retained_city_ids.contains(city_id))
            {
                stop.city_id = None;
            }
        }
        pattern.mapped_city_count = pattern
            .stops
            .iter()
            .filter_map(|stop| stop.city_id.clone())
            .collect::<BTreeSet<_>>()
            .len()
            .min(u16::MAX as usize) as u16;
        pattern.direct_journey_pair_count = service_pattern_journey_pairs(pattern)
            .len()
            .min(u32::MAX as usize) as u32;
    }
}

pub(super) fn merge_cities(
    inputs: &[AggregateTargetInput],
    aggregate_source_id: &str,
) -> MergedCityOutput {
    let mut merged_by_input_id = BTreeMap::<aetrain_domain::CityId, aetrain_domain::City>::new();
    let mut issues = Vec::new();

    for input in inputs {
        for city in &input.canonical.cities {
            merged_by_input_id
                .entry(city.city_id.clone())
                .and_modify(|existing| {
                    if existing.slug != city.slug || existing.country_code != city.country_code {
                        issues.push(NormalizationIssue {
                            severity: crate::IssueSeverity::Warning,
                            source_id: aggregate_source_id.to_string(),
                            entity_ref: city.city_id.to_string(),
                            message: format!(
                                "conflicting city identity while aggregating {} from {}",
                                city.city_id, input.target_id
                            ),
                        });
                        return;
                    }

                    if existing.display_name != city.display_name {
                        if !existing
                            .aliases
                            .iter()
                            .any(|alias| alias == &city.display_name)
                        {
                            existing.aliases.push(city.display_name.clone());
                        }
                        if city.population.unwrap_or(0) > existing.population.unwrap_or(0) {
                            existing.display_name = city.display_name.clone();
                        }
                    }

                    if existing.wikidata_qid.is_none() {
                        existing.wikidata_qid = city.wikidata_qid.clone();
                    }
                    existing.population = merge_optional_u64(existing.population, city.population);
                    existing.interest_score =
                        merge_optional_u8(existing.interest_score, city.interest_score);
                    existing.location = merge_geo_points(existing.location, city.location);
                    merge_station_ids(&mut existing.station_ids, &city.station_ids);
                    merge_string_vec(&mut existing.aliases, &city.aliases);
                })
                .or_insert_with(|| city.clone());
        }
    }

    let city_id_remap = build_aggregate_city_id_remap(
        merged_by_input_id.values().collect(),
        aggregate_source_id,
        &mut issues,
    );
    let mut merged = collapse_cities_by_remap(merged_by_input_id.into_values(), &city_id_remap);

    for city in merged.values_mut() {
        city.aliases.sort();
        city.aliases.dedup();
        city.station_ids
            .sort_by(|left, right| left.as_str().cmp(right.as_str()));
        city.station_ids
            .dedup_by(|left, right| left.as_str() == right.as_str());
        if city.country_code == "ZZ"
            && let Some(inferred_country_code) =
                infer_country_code_from_station_ids(&city.station_ids)
        {
            city.country_code = inferred_country_code;
        }
    }
    canonicalize_aggregate_city_names(merged.values_mut(), aggregate_source_id, &mut issues);
    let second_stage_remap =
        build_aggregate_city_id_remap(merged.values().collect(), aggregate_source_id, &mut issues);
    let mut city_id_remap = city_id_remap;
    if !second_stage_remap.is_empty() {
        for (from_city_id, to_city_id) in &second_stage_remap {
            rebind_city_id_remap(&mut city_id_remap, from_city_id, to_city_id);
        }
        merged = collapse_cities_by_remap(merged.into_values(), &second_stage_remap);
    }
    let mut merged_cities = merged.into_values().collect::<Vec<_>>();
    let route_like_demotion_stats = demote_route_like_pseudo_cities(
        &mut merged_cities,
        &mut city_id_remap,
        aggregate_source_id,
        &mut issues,
    );
    let aliases = rebuild_alias_records(&merged_cities);

    MergedCityOutput {
        cities: merged_cities,
        aliases,
        city_id_remap,
        issues,
        route_like_demotion_stats,
    }
}

pub(super) fn collapse_cities_by_remap(
    cities: impl Iterator<Item = aetrain_domain::City>,
    city_id_remap: &BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
) -> BTreeMap<aetrain_domain::CityId, aetrain_domain::City> {
    let mut merged = BTreeMap::<aetrain_domain::CityId, aetrain_domain::City>::new();
    for city in cities {
        let canonical_city_id = city_id_remap
            .get(&city.city_id)
            .cloned()
            .unwrap_or_else(|| city.city_id.clone());
        merged
            .entry(canonical_city_id.clone())
            .and_modify(|existing| {
                if city.city_id == canonical_city_id {
                    existing.slug = city.slug.clone();
                    existing.display_name = city.display_name.clone();
                    existing.country_code = city.country_code.clone();
                    existing.location = city.location;
                    if city.wikidata_qid.is_some() {
                        existing.wikidata_qid = city.wikidata_qid.clone();
                    }
                    if city.population.is_some() {
                        existing.population = city.population;
                    }
                    if city.interest_score.is_some() {
                        existing.interest_score = city.interest_score;
                    }
                }

                if existing.display_name != city.display_name
                    && !existing
                        .aliases
                        .iter()
                        .any(|alias| alias == &city.display_name)
                {
                    existing.aliases.push(city.display_name.clone());
                }

                if existing.country_code == "ZZ" && city.country_code != "ZZ" {
                    existing.country_code = city.country_code.clone();
                }
                if existing.wikidata_qid.is_none() {
                    existing.wikidata_qid = city.wikidata_qid.clone();
                }
                existing.population = merge_optional_u64(existing.population, city.population);
                existing.interest_score =
                    merge_optional_u8(existing.interest_score, city.interest_score);
                if city.city_id == canonical_city_id
                    || !is_authoritative_city(existing)
                    || is_authoritative_city(&city)
                {
                    existing.location = merge_geo_points(existing.location, city.location);
                }
                merge_station_ids(&mut existing.station_ids, &city.station_ids);
                merge_string_vec(&mut existing.aliases, &city.aliases);
            })
            .or_insert_with(|| {
                let mut canonical_city = city.clone();
                canonical_city.city_id = canonical_city_id;
                canonical_city
            });
    }
    merged
}

pub(super) fn demote_route_like_pseudo_cities(
    cities: &mut Vec<aetrain_domain::City>,
    city_id_remap: &mut BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> RouteLikeDemotionStats {
    let mut stats = RouteLikeDemotionStats::default();
    let mut demotion_remap = BTreeMap::<aetrain_domain::CityId, aetrain_domain::CityId>::new();

    for city in cities.iter() {
        if route_like_candidate_record(city).is_none() || city.wikidata_qid.is_some() {
            continue;
        }
        let candidates = cities
            .iter()
            .filter(|parent| parent.city_id != city.city_id)
            .filter_map(|parent| {
                route_like_parent_match_score(city, parent).map(|score| (parent, score))
            })
            .collect::<Vec<_>>();
        let Some(best_score) = candidates.iter().map(|(_, score)| *score).max() else {
            stats.unresolved_count += 1;
            issues.push(NormalizationIssue {
                severity: crate::IssueSeverity::Warning,
                source_id: aggregate_source_id.to_string(),
                entity_ref: city.city_id.to_string(),
                message: format!(
                    "route-like pseudo-city {} had no deterministic parent-city match",
                    city.display_name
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
                entity_ref: city.city_id.to_string(),
                message: format!(
                    "route-like pseudo-city {} matched multiple parent cities equally",
                    city.display_name
                ),
            });
            continue;
        }
        let parent = best_candidates[0].0;
        demotion_remap.insert(city.city_id.clone(), parent.city_id.clone());
        stats.demoted_count += 1;
        issues.push(NormalizationIssue {
            severity: crate::IssueSeverity::Info,
            source_id: aggregate_source_id.to_string(),
            entity_ref: city.city_id.to_string(),
            message: format!(
                "demoted route-like pseudo-city {} into parent city {}",
                city.display_name, parent.display_name
            ),
        });
    }

    if demotion_remap.is_empty() {
        return stats;
    }

    for (from_city_id, to_city_id) in &demotion_remap {
        rebind_city_id_remap(city_id_remap, from_city_id, to_city_id);
    }
    *cities = collapse_cities_by_remap(cities.drain(..), &demotion_remap)
        .into_values()
        .collect();
    stats
}

pub(super) fn canonicalize_aggregate_city_names<'a>(
    cities: impl Iterator<Item = &'a mut aetrain_domain::City>,
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) {
    for city in cities {
        let normalized_name = normalize_name(&city.display_name);
        let base_identity_key = city_identity_key(&city.display_name);
        if normalized_name == base_identity_key {
            continue;
        }
        if city.wikidata_qid.is_some() {
            continue;
        }
        if !is_plausible_aggregate_city_name(&base_identity_key) {
            continue;
        }
        let is_route_like = route_like_candidate_record(city).is_some();
        if !(is_station_qualified_city_name(&city.display_name)
            || city.country_code == "ZZ"
            || is_route_like)
        {
            continue;
        }

        let original_display_name = city.display_name.clone();
        let cleaned_display_name = title_case_ascii_name(&base_identity_key);
        if cleaned_display_name == city.display_name {
            continue;
        }
        if !city
            .aliases
            .iter()
            .any(|alias| alias == &original_display_name)
        {
            city.aliases.push(original_display_name.clone());
        }
        city.display_name = cleaned_display_name;
        city.slug = base_identity_key.replace(' ', "-");
        issues.push(NormalizationIssue {
            severity: crate::IssueSeverity::Info,
            source_id: aggregate_source_id.to_string(),
            entity_ref: city.city_id.to_string(),
            message: format!(
                "canonicalized aggregate city display name from {} to {}",
                original_display_name, city.display_name
            ),
        });
    }
}

pub(super) fn is_plausible_aggregate_city_name(normalized_name: &str) -> bool {
    let tokens = normalized_name.split_whitespace().collect::<Vec<_>>();
    !normalized_name.is_empty()
        && !is_station_qualified_city_name(normalized_name)
        && (tokens.len() != 1 || normalized_name.len() > 2)
}

pub(super) fn title_case_ascii_name(normalized_name: &str) -> String {
    normalized_name
        .split_whitespace()
        .map(|token| {
            let mut chars = token.chars();
            match chars.next() {
                Some(first) => {
                    let mut title = String::new();
                    title.push(first.to_ascii_uppercase());
                    title.push_str(chars.as_str());
                    title
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn infer_country_code_from_station_ids(
    station_ids: &[aetrain_domain::StationId],
) -> Option<String> {
    let mut inferred = BTreeSet::new();
    for station_id in station_ids {
        let Some(uic_code) = extract_uic_code_from_station_id(station_id.as_str()) else {
            continue;
        };
        let Some(country_code) = infer_country_code_from_uic_code(uic_code) else {
            continue;
        };
        inferred.insert(country_code);
    }
    if inferred.len() == 1 {
        inferred.into_iter().next().map(str::to_string)
    } else {
        None
    }
}

pub(super) fn extract_uic_code_from_station_id(station_id: &str) -> Option<&str> {
    station_id.strip_prefix("station-uic-")
}

pub(super) fn infer_country_code_from_uic_code(uic_code: &str) -> Option<&'static str> {
    let prefix = uic_code.get(0..2)?;
    match prefix {
        "71" => Some("ES"),
        "72" => Some("RS"),
        "73" => Some("GR"),
        "74" => Some("SE"),
        "76" => Some("NO"),
        "10" => Some("FI"),
        "51" => Some("PL"),
        "52" => Some("BG"),
        "53" => Some("RO"),
        "54" => Some("CZ"),
        "55" => Some("HU"),
        "56" => Some("SK"),
        "70" => Some("GB"),
        "78" => Some("HR"),
        "94" => Some("PT"),
        "79" => Some("SI"),
        "80" => Some("DE"),
        "81" => Some("AT"),
        "82" => Some("LU"),
        "83" => Some("IT"),
        "84" => Some("NL"),
        "85" => Some("CH"),
        "86" => Some("DK"),
        "87" => Some("FR"),
        "88" => Some("BE"),
        _ => None,
    }
}

pub(super) fn rebuild_alias_records(
    cities: &[aetrain_domain::City],
) -> Vec<aetrain_dataset::AliasRecord> {
    let mut alias_pairs = BTreeSet::<(String, aetrain_domain::CityId)>::new();
    for city in cities {
        for alias in &city.aliases {
            alias_pairs.insert((alias.clone(), city.city_id.clone()));
        }
        alias_pairs.insert((normalize_alias(&city.display_name), city.city_id.clone()));
    }
    alias_pairs
        .into_iter()
        .filter(|(alias, _)| !alias.trim().is_empty())
        .map(|(alias, city_id)| aetrain_dataset::AliasRecord { alias, city_id })
        .collect()
}

pub(super) fn merge_stations(
    inputs: &[AggregateTargetInput],
    city_id_remap: &BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
    station_id_remap: &StationIdRemap,
    aggregate_source_id: &str,
) -> Result<Vec<aetrain_domain::Station>> {
    let mut merged = BTreeMap::<aetrain_domain::StationId, aetrain_domain::Station>::new();

    for input in inputs {
        for station in &input.canonical.stations {
            let mut station = station.clone();
            station.city_id = city_id_remap
                .get(&station.city_id)
                .cloned()
                .unwrap_or_else(|| station.city_id.clone());
            station.station_id = station_id_remap.resolve(&station.station_id);
            merged
                .entry(station.station_id.clone())
                .and_modify(|existing| {
                    if existing.city_id != station.city_id {
                        existing.source_refs.push(aetrain_domain::SourceRef {
                            source_id: aggregate_source_id.to_string(),
                            raw_id: format!(
                                "conflicting-city:{}:{}",
                                existing.city_id, station.city_id
                            ),
                        });
                        return;
                    }

                    if station.display_name != existing.display_name {
                        merge_strings(&mut existing.aliases, &[station.display_name.clone()]);
                    }
                    if station.display_name.len() > existing.display_name.len() {
                        existing.display_name = station.display_name.clone();
                    }
                    if existing.rail_anchor_location.is_none() {
                        existing.rail_anchor_location = station.rail_anchor_location;
                    }
                    if matches!(existing.station_kind, aetrain_domain::StationKind::Unknown) {
                        existing.station_kind = station.station_kind.clone();
                    }
                    if matches!(
                        existing.station_scope,
                        aetrain_domain::StationScope::Unknown
                    ) {
                        existing.station_scope = station.station_scope.clone();
                    }
                    if existing.station_complex_id.is_none() {
                        existing.station_complex_id = station.station_complex_id.clone();
                    }
                    match (
                        existing.wikidata_qid.as_deref(),
                        station.wikidata_qid.as_deref(),
                    ) {
                        (None, Some(_)) => {
                            existing.wikidata_qid = station.wikidata_qid.clone();
                        }
                        (Some(existing_qid), Some(incoming_qid))
                            if existing_qid != incoming_qid =>
                        {
                            existing.source_refs.push(aetrain_domain::SourceRef {
                                source_id: aggregate_source_id.to_string(),
                                raw_id: format!(
                                    "conflicting-wikidata-qid:{}:{}",
                                    existing_qid, incoming_qid
                                ),
                            });
                        }
                        _ => {}
                    }
                    if existing.uic_code.is_none() {
                        existing.uic_code = station.uic_code.clone();
                    }
                    merge_strings(&mut existing.aliases, &station.aliases);
                    merge_strings(&mut existing.operators, &station.operators);
                    merge_strings(&mut existing.networks, &station.networks);
                    if existing.prominence.is_none() {
                        existing.prominence = station.prominence;
                    }
                    existing.location = merge_geo_points(existing.location, station.location);
                    merge_source_refs(&mut existing.source_refs, &station.source_refs);
                })
                .or_insert_with(|| station.clone());
        }
    }

    let stations = merged.into_values().collect::<Vec<_>>();
    for station in &stations {
        if station.display_name.trim().is_empty() {
            bail!(
                "aggregate station {} has an empty display name",
                station.station_id
            );
        }
    }
    Ok(stations)
}

pub(super) fn apply_registry_station_authority(
    stations: &mut [aetrain_domain::Station],
    overlay: &RegistryCanonicalBundle,
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> RegistryStationOverlayStats {
    let station_index = stations
        .iter()
        .enumerate()
        .map(|(index, station)| (station.station_id.clone(), index))
        .collect::<BTreeMap<_, _>>();
    let mut stats = RegistryStationOverlayStats::default();

    for registry_station in &overlay.stations {
        let Some(registry_qid) = registry_station.wikidata_qid.as_deref() else {
            continue;
        };
        let Some(index) = station_index.get(&registry_station.station_id).copied() else {
            stats.unmatched_count += 1;
            continue;
        };
        stats.matched_count += 1;
        let station = &mut stations[index];
        station.rail_anchor_location = registry_station.rail_anchor_location;
        station.station_kind = registry_station.station_kind.clone();
        station.station_scope = registry_station.station_scope.clone();
        station.station_complex_id = registry_station.station_complex_id.clone();
        merge_strings(&mut station.aliases, &registry_station.aliases);
        merge_strings(&mut station.operators, &registry_station.operators);
        merge_strings(&mut station.networks, &registry_station.networks);
        if registry_station.prominence.is_some() {
            station.prominence = registry_station.prominence;
        }
        match station.wikidata_qid.as_deref() {
            Some(existing_qid) if existing_qid == registry_qid => {}
            Some(existing_qid) => {
                stats.conflict_count += 1;
                stats.applied_count += 1;
                issues.push(NormalizationIssue {
                    severity: crate::IssueSeverity::Warning,
                    source_id: aggregate_source_id.to_string(),
                    entity_ref: station.station_id.to_string(),
                    message: format!(
                        "registry station authority replaced wikidata_qid {} with {}",
                        existing_qid, registry_qid
                    ),
                });
                station.wikidata_qid = Some(registry_qid.to_string());
            }
            None => {
                stats.applied_count += 1;
                station.wikidata_qid = Some(registry_qid.to_string());
            }
        }
    }

    stats
}

pub(super) fn merge_edges(
    inputs: &[AggregateTargetInput],
    city_id_remap: &BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
) -> Vec<aetrain_domain::TravelEdge> {
    let mut merged = BTreeMap::<
        (aetrain_domain::CityId, aetrain_domain::CityId),
        aetrain_domain::TravelEdge,
    >::new();

    for input in inputs {
        for edge in &input.canonical.edges {
            let from_city_id = city_id_remap
                .get(&edge.from_city_id)
                .cloned()
                .unwrap_or_else(|| edge.from_city_id.clone());
            let to_city_id = city_id_remap
                .get(&edge.to_city_id)
                .cloned()
                .unwrap_or_else(|| edge.to_city_id.clone());
            if from_city_id == to_city_id {
                continue;
            }
            let mut edge = edge.clone();
            edge.from_city_id = from_city_id.clone();
            edge.to_city_id = to_city_id.clone();
            let key = (from_city_id, to_city_id);
            merged
                .entry(key)
                .and_modify(|existing| merge_edge_record(existing, &edge))
                .or_insert(edge);
        }
    }

    merged.into_values().collect()
}

pub(super) fn merge_edge_geometries(
    inputs: &[AggregateTargetInput],
    city_id_remap: &BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
) -> EdgeGeometryArtifact {
    let mut merged =
        BTreeMap::<(aetrain_domain::CityId, aetrain_domain::CityId), EdgeGeometryRecord>::new();

    for input in inputs {
        for geometry in &input.edge_geometries.geometries {
            let from_city_id = city_id_remap
                .get(&geometry.from_city_id)
                .cloned()
                .unwrap_or_else(|| geometry.from_city_id.clone());
            let to_city_id = city_id_remap
                .get(&geometry.to_city_id)
                .cloned()
                .unwrap_or_else(|| geometry.to_city_id.clone());
            if from_city_id == to_city_id {
                continue;
            }
            let mut geometry = geometry.clone();
            geometry.from_city_id = from_city_id.clone();
            geometry.to_city_id = to_city_id.clone();
            let key = (from_city_id, to_city_id);
            merged
                .entry(key)
                .and_modify(|existing| merge_edge_geometry_record(existing, &geometry))
                .or_insert(geometry);
        }
    }

    EdgeGeometryArtifact {
        geometries: merged.into_values().collect(),
    }
}

pub(super) fn merge_station_mappings(
    inputs: &[AggregateTargetInput],
    city_id_remap: &BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
    station_id_remap: &StationIdRemap,
) -> StationMappingReport {
    let mut records = BTreeMap::<String, crate::StationMappingRecord>::new();
    for input in inputs {
        if let Some(report) = &input.station_mappings {
            for record in &report.records {
                let mut record = record.clone();
                record.city_id = city_id_remap
                    .get(&record.city_id)
                    .cloned()
                    .unwrap_or_else(|| record.city_id.clone());
                record.station_id = station_id_remap.resolve(&record.station_id);
                records
                    .entry(record.station_id.as_str().to_string())
                    .or_insert(record);
            }
        }
    }
    StationMappingReport {
        records: records.into_values().collect(),
    }
}

pub(super) fn build_aggregate_city_id_remap(
    cities: Vec<&aetrain_domain::City>,
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId> {
    let mut grouped = BTreeMap::<String, Vec<&aetrain_domain::City>>::new();
    for city in cities {
        grouped
            .entry(city_identity_key(&city.display_name))
            .or_default()
            .push(city);
    }

    let mut remap = BTreeMap::<aetrain_domain::CityId, aetrain_domain::CityId>::new();
    for (normalized_name, group) in grouped {
        if group.len() < 2 {
            continue;
        }

        let components = connected_city_components(&group);
        for component in components {
            if component.len() < 2 {
                continue;
            }

            let canonical = choose_canonical_city(component.iter().map(|index| group[*index]));
            for index in component {
                let city = group[index];
                if city.city_id == canonical.city_id {
                    continue;
                }
                remap.insert(city.city_id.clone(), canonical.city_id.clone());
                issues.push(NormalizationIssue {
                    severity: crate::IssueSeverity::Info,
                    source_id: aggregate_source_id.to_string(),
                    entity_ref: city.city_id.to_string(),
                    message: format!(
                        "merged duplicate city {} into {} while aggregating normalized name {}",
                        city.city_id, canonical.city_id, normalized_name
                    ),
                });
            }
        }
    }

    remap
}

pub(super) fn connected_city_components(group: &[&aetrain_domain::City]) -> Vec<Vec<usize>> {
    let mut visited = vec![false; group.len()];
    let mut components = Vec::new();

    for start in 0..group.len() {
        if visited[start] {
            continue;
        }

        let mut stack = vec![start];
        let mut component = Vec::new();
        visited[start] = true;

        while let Some(index) = stack.pop() {
            component.push(index);
            for candidate in 0..group.len() {
                if visited[candidate] {
                    continue;
                }
                if should_merge_city_records(group[index], group[candidate]) {
                    visited[candidate] = true;
                    stack.push(candidate);
                }
            }
        }

        components.push(component);
    }

    components
}

pub(super) fn should_merge_city_records(
    left: &aetrain_domain::City,
    right: &aetrain_domain::City,
) -> bool {
    geo_distance_meters(left.location, right.location)
        <= AGGREGATE_CITY_MERGE_DISTANCE_METERS as f64
}

/// Picks the surviving city of a duplicate group. A city whose country agrees
/// with the country polygon at its own coordinate always beats one that does
/// not (the foreign feed's "ghost" view of the same place); ties fall back to
/// [`canonical_city_rank`].
pub(super) fn choose_canonical_city<'a>(
    cities: impl Iterator<Item = &'a aetrain_domain::City>,
) -> &'a aetrain_domain::City {
    let index = crate::CountryIndex::embedded();
    cities
        .map(|city| (city_country_matches_geometry(index, city), city))
        .max_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then_with(|| canonical_city_rank(left.1).cmp(&canonical_city_rank(right.1)))
        })
        .map(|(_, city)| city)
        // Callers only pass connected components with at least two members
        // (`component.len() < 2` is skipped before this call), so the iterator
        // is never empty.
        .expect("city merge component should not be empty")
}

pub(super) fn city_country_matches_geometry(
    index: &crate::CountryIndex,
    city: &aetrain_domain::City,
) -> bool {
    index
        .resolve(
            city.location.lat(),
            city.location.lon(),
            crate::DEFAULT_NEAREST_TOLERANCE_M,
        )
        .is_some_and(|found| found.country_code == city.country_code)
}

pub(super) fn canonical_city_rank(
    city: &aetrain_domain::City,
) -> (u8, u8, u8, usize, u64, u8, usize, std::cmp::Reverse<String>) {
    (
        city_identity_quality(city),
        u8::from(!is_station_qualified_city_name(&city.display_name)),
        u8::from(city.country_code != "ZZ"),
        city.station_ids.len(),
        city.population.unwrap_or(0),
        city.interest_score.unwrap_or(0),
        city.aliases.len(),
        std::cmp::Reverse(city.city_id.as_str().to_string()),
    )
}

pub(super) fn city_identity_quality(city: &aetrain_domain::City) -> u8 {
    let city_id = city.city_id.as_str();
    let mut parts = city_id.rsplitn(3, '-');
    let Some(last) = parts.next() else {
        return 0;
    };
    let Some(country) = parts.next() else {
        return 0;
    };

    if country == "fr" && last.len() == 5 && last.chars().all(|ch| ch.is_ascii_digit()) {
        return 2;
    }

    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{StationMappingRecord, StationMappingStrategy};
    use aetrain_dataset::{
        DatasetMeta, EdgeGeometryArtifact, EdgeGeometryRecord, EdgeGeometrySource, PolylinePointE5,
    };
    use aetrain_domain::{City, CityId, Station, StationId, TravelEdge};
    use aetrain_registry::{
        RegistryCanonicalBundle, RegistryMeta, RegistryStation, RegistryStatus,
    };

    #[test]
    fn edge_geometry_merge_prefers_rail_graph_over_gtfs_shape() {
        let from_city_id = CityId::new("paris-fr").expect("valid city id");
        let to_city_id = CityId::new("strasbourg-fr").expect("valid city id");
        let mut existing = EdgeGeometryRecord {
            from_city_id: from_city_id.clone(),
            to_city_id: to_city_id.clone(),
            points: vec![
                PolylinePointE5 {
                    lat_e5: 4_887_698,
                    lon_e5: 235_912,
                },
                PolylinePointE5 {
                    lat_e5: 4_858_534,
                    lon_e5: 773_407,
                },
            ],
            source: EdgeGeometrySource::GtfsShapeSegment,
            provenance: vec!["test:gtfs".to_string()],
        };
        let incoming = EdgeGeometryRecord {
            from_city_id,
            to_city_id,
            points: vec![
                PolylinePointE5 {
                    lat_e5: 4_887_698,
                    lon_e5: 235_912,
                },
                PolylinePointE5 {
                    lat_e5: 4_870_000,
                    lon_e5: 400_000,
                },
                PolylinePointE5 {
                    lat_e5: 4_858_534,
                    lon_e5: 773_407,
                },
            ],
            source: EdgeGeometrySource::InfrastructureGraphFallback,
            provenance: vec!["geometry:sncf-fr-rfn-lines".to_string()],
        };

        merge_edge_geometry_record(&mut existing, &incoming);

        assert_eq!(
            existing.source,
            EdgeGeometrySource::InfrastructureGraphFallback
        );
        assert_eq!(existing.points.len(), 3);
        assert!(existing.provenance.iter().any(|entry| entry == "test:gtfs"));
        assert!(
            existing
                .provenance
                .iter()
                .any(|entry| entry == "geometry:sncf-fr-rfn-lines")
        );
    }

    #[test]
    fn aggregate_city_merge_canonicalizes_duplicate_foreign_feed_cities() {
        let paris_fr = City {
            city_id: CityId::new("paris-fr-75056").expect("valid city id"),
            slug: "paris".to_string(),
            display_name: "Paris".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(48.8552, 2.3501),
            wikidata_qid: None,
            population: Some(2_100_000),
            interest_score: Some(10),
            station_ids: vec![
                StationId::new("sncf-fr-8727100").expect("valid station id"),
                StationId::new("sncf-fr-8739100").expect("valid station id"),
            ],
            aliases: vec!["Paris Nord".to_string()],
        };
        let paris_ch = City {
            city_id: CityId::new("paris-ch-a8788511").expect("valid city id"),
            slug: "paris".to_string(),
            display_name: "Paris".to_string(),
            country_code: "CH".to_string(),
            location: crate::test_util::point(48.8484, 2.3604),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![StationId::new("sncf-fr-8711300").expect("valid station id")],
            aliases: vec!["Paris Gare de Lyon".to_string()],
        };
        let lyon = City {
            city_id: CityId::new("lyon-fr-69123").expect("valid city id"),
            slug: "lyon".to_string(),
            display_name: "Lyon".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(45.764, 4.8357),
            wikidata_qid: None,
            population: Some(500_000),
            interest_score: Some(7),
            station_ids: vec![StationId::new("sncf-fr-8772319").expect("valid station id")],
            aliases: Vec::new(),
        };

        let input = vec![paris_fr.clone(), paris_ch.clone(), lyon];
        let mut issues = Vec::new();
        let remap =
            build_aggregate_city_id_remap(input.iter().collect(), "europe-aggregate", &mut issues);

        assert_eq!(
            remap.get(&paris_ch.city_id),
            Some(&paris_fr.city_id),
            "foreign-feed Paris should collapse into canonical Paris"
        );
        assert!(
            !issues.is_empty(),
            "merge should emit an informational issue"
        );

        let aggregate_input = AggregateTargetInput {
            target_id: "test-target".to_string(),
            manifest: PipelineArtifactManifest {
                dataset_id: "test".to_string(),
                target_id: "test-target".to_string(),
                adapter: "aggregate_bundle".to_string(),
                dataset_version: "test".to_string(),
                generated_at: "2026-05-09T00:00:00Z".to_string(),
                source_snapshots: Vec::new(),
                source_artifacts: Vec::new(),
                outputs: PipelineOutputPaths {
                    target_root: String::new(),
                    canonical_dir: None,
                    web_dir: None,
                    web_debug_dir: None,
                    rail_network_dir: None,
                },
                summary: PipelineBuildSummary {
                    city_count: 3,
                    station_count: 0,
                    edge_count: 0,
                    alias_count: 0,
                    duplicate_count: 0,
                    issue_count: 0,
                    counters: BTreeMap::new(),
                },
                notes: Vec::new(),
            },
            canonical: DatasetBundle {
                meta: DatasetMeta::new("2026-05-09", "2026-05-09T00:00:00Z"),
                cities: input,
                stations: Vec::new(),
                edges: Vec::new(),
                aliases: Vec::new(),
            },
            edge_geometries: EdgeGeometryArtifact {
                geometries: Vec::new(),
            },
            services: ServicePatternArtifact::default(),
            station_mappings: None,
            rejected_city_candidates: None,
            issues: Vec::new(),
        };
        let merged = merge_cities(&[aggregate_input], "europe-aggregate");
        let paris = merged
            .cities
            .iter()
            .find(|city| city.city_id == paris_fr.city_id)
            .expect("merged Paris should exist");
        assert_eq!(paris.country_code, "FR");
    }

    #[test]
    fn merge_edges_applies_city_id_remap() {
        let paris_fr = CityId::new("paris-fr-75056").expect("valid city id");
        let paris_ch = CityId::new("paris-ch-a8788511").expect("valid city id");
        let lyon = CityId::new("lyon-fr-69123").expect("valid city id");
        let edge = TravelEdge {
            from_city_id: paris_ch.clone(),
            to_city_id: lyon.clone(),
            duration_min: 120,
            service_kind: ServiceKind::Rail,
            service_class: ServiceClass::Intercity,
            change_count_estimate: Some(0),
            itinerary: Default::default(),
            source_confidence: 70,
            provenance: vec!["test:ch-feed".to_string()],
        };
        let canonical = DatasetBundle {
            meta: DatasetMeta::new("2026-05-09", "2026-05-09T00:00:00Z"),
            cities: Vec::new(),
            stations: Vec::new(),
            edges: vec![edge],
            aliases: Vec::new(),
        };
        let input = AggregateTargetInput {
            target_id: "ch-target".to_string(),
            manifest: PipelineArtifactManifest {
                dataset_id: "test".to_string(),
                target_id: "ch-target".to_string(),
                adapter: "gtfs_basic".to_string(),
                dataset_version: "test".to_string(),
                generated_at: "2026-05-09T00:00:00Z".to_string(),
                source_snapshots: Vec::new(),
                source_artifacts: Vec::new(),
                outputs: PipelineOutputPaths {
                    target_root: String::new(),
                    canonical_dir: None,
                    web_dir: None,
                    web_debug_dir: None,
                    rail_network_dir: None,
                },
                summary: PipelineBuildSummary {
                    city_count: 0,
                    station_count: 0,
                    edge_count: 1,
                    alias_count: 0,
                    duplicate_count: 0,
                    issue_count: 0,
                    counters: BTreeMap::new(),
                },
                notes: Vec::new(),
            },
            canonical,
            edge_geometries: EdgeGeometryArtifact {
                geometries: Vec::new(),
            },
            services: ServicePatternArtifact::default(),
            station_mappings: None,
            rejected_city_candidates: None,
            issues: Vec::new(),
        };
        let remap = BTreeMap::from([(paris_ch, paris_fr.clone())]);
        let edges = merge_edges(&[input], &remap);

        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].from_city_id, paris_fr);
        assert_eq!(edges[0].to_city_id, lyon);
    }

    #[test]
    fn aggregate_city_merge_uses_station_qualified_identity_keys() {
        let lux_city = City {
            city_id: CityId::new("luxembourg-lu-bb74daf2").expect("valid city id"),
            slug: "luxembourg".to_string(),
            display_name: "Luxembourg".to_string(),
            country_code: "LU".to_string(),
            location: crate::test_util::point(49.5997, 6.1346),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![StationId::new("station-uic-82001000").expect("valid station id")],
            aliases: vec!["Luxembourg Gare Centrale".to_string()],
        };
        let lux_station_city = City {
            city_id: CityId::new("luxembourg-gare-centrale-lu-bb74daf3").expect("valid city id"),
            slug: "luxembourg-gare-centrale".to_string(),
            display_name: "Luxembourg Gare Centrale".to_string(),
            country_code: "LU".to_string(),
            location: crate::test_util::point(49.6000, 6.1339),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![StationId::new("station-europe-1").expect("valid station id")],
            aliases: Vec::new(),
        };

        let mut issues = Vec::new();
        let remap = build_aggregate_city_id_remap(
            vec![&lux_city, &lux_station_city],
            "europe-aggregate",
            &mut issues,
        );

        assert_eq!(
            remap.get(&lux_station_city.city_id),
            Some(&lux_city.city_id),
            "station-qualified city variant should merge into canonical city identity"
        );
    }

    #[test]
    fn aggregate_city_merge_strips_interior_station_tokens() {
        let berlin = City {
            city_id: CityId::new("berlin-de-5b922f02").expect("valid city id"),
            slug: "berlin".to_string(),
            display_name: "Berlin".to_string(),
            country_code: "DE".to_string(),
            location: crate::test_util::point(52.5200, 13.4050),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![StationId::new("station-uic-8011160").expect("valid station id")],
            aliases: Vec::new(),
        };
        let berlin_hbf = City {
            city_id: CityId::new("berlin-hbf-lehrter-bahnhof-nord-zz-1fb4c6e1")
                .expect("valid city id"),
            slug: "berlin-hbf-lehrter-bahnhof-nord".to_string(),
            display_name: "Berlin Hbf Lehrter Bahnhof Nord".to_string(),
            country_code: "ZZ".to_string(),
            location: crate::test_util::point(52.5251, 13.3694),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![
                StationId::new("station-europe-berlin-hbf").expect("valid station id"),
            ],
            aliases: Vec::new(),
        };

        let mut issues = Vec::new();
        let remap = build_aggregate_city_id_remap(
            vec![&berlin, &berlin_hbf],
            "europe-aggregate",
            &mut issues,
        );

        assert_eq!(
            remap.get(&berlin_hbf.city_id),
            Some(&berlin.city_id),
            "interior station tokens should collapse station-shaped Berlin variants"
        );
    }

    #[test]
    fn aggregate_city_merge_strips_s_bahn_and_bf_qualifiers() {
        let bad_vigaun = City {
            city_id: CityId::new("bad-vigaun-at-base").expect("valid city id"),
            slug: "bad-vigaun".to_string(),
            display_name: "Bad Vigaun".to_string(),
            country_code: "AT".to_string(),
            location: crate::test_util::point(47.665, 13.138),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![StationId::new("station-bad-vigaun").expect("valid station id")],
            aliases: Vec::new(),
        };
        let bad_vigaun_s_bahn = City {
            city_id: CityId::new("bad-vigaun-s-bahn-at-2a0f189b").expect("valid city id"),
            slug: "bad-vigaun-s-bahn".to_string(),
            display_name: "Bad Vigaun S Bahn".to_string(),
            country_code: "AT".to_string(),
            location: crate::test_util::point(47.6652, 13.1381),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![StationId::new("station-bad-vigaun-s").expect("valid station id")],
            aliases: Vec::new(),
        };
        let bad_oeynhausen = City {
            city_id: CityId::new("bad-oeynhausen-de-base").expect("valid city id"),
            slug: "bad-oeynhausen".to_string(),
            display_name: "Bad Oeynhausen".to_string(),
            country_code: "DE".to_string(),
            location: crate::test_util::point(52.206, 8.803),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![StationId::new("station-bad-oeynhausen").expect("valid station id")],
            aliases: Vec::new(),
        };
        let bad_oeynhausen_bf = City {
            city_id: CityId::new("bad-oeynhausen-bf-zob-de-6b4b910f").expect("valid city id"),
            slug: "bad-oeynhausen-bf-zob".to_string(),
            display_name: "Bad Oeynhausen Bf Zob".to_string(),
            country_code: "DE".to_string(),
            location: crate::test_util::point(52.2059, 8.8029),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![
                StationId::new("station-bad-oeynhausen-bf").expect("valid station id"),
            ],
            aliases: Vec::new(),
        };

        let mut issues = Vec::new();
        let remap = build_aggregate_city_id_remap(
            vec![
                &bad_vigaun,
                &bad_vigaun_s_bahn,
                &bad_oeynhausen,
                &bad_oeynhausen_bf,
            ],
            "europe-aggregate",
            &mut issues,
        );

        assert_eq!(
            remap.get(&bad_vigaun_s_bahn.city_id),
            Some(&bad_vigaun.city_id)
        );
        assert_eq!(
            remap.get(&bad_oeynhausen_bf.city_id),
            Some(&bad_oeynhausen.city_id)
        );
    }

    #[test]
    fn aggregate_city_merge_strips_locality_suffixes_for_zz_rows() {
        let adamswiller = City {
            city_id: CityId::new("adamswiller-fr-base").expect("valid city id"),
            slug: "adamswiller".to_string(),
            display_name: "Adamswiller".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(48.883, 7.227),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![StationId::new("station-adamswiller").expect("valid station id")],
            aliases: Vec::new(),
        };
        let adamswiller_mairie = City {
            city_id: CityId::new("adamswiller-mairie-zz-0985a88a").expect("valid city id"),
            slug: "adamswiller-mairie".to_string(),
            display_name: "Adamswiller Mairie".to_string(),
            country_code: "ZZ".to_string(),
            location: crate::test_util::point(48.8831, 7.2271),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![
                StationId::new("station-adamswiller-mairie").expect("valid station id"),
            ],
            aliases: Vec::new(),
        };

        let mut issues = Vec::new();
        let remap = build_aggregate_city_id_remap(
            vec![&adamswiller, &adamswiller_mairie],
            "europe-aggregate",
            &mut issues,
        );

        assert_eq!(
            remap.get(&adamswiller_mairie.city_id),
            Some(&adamswiller.city_id)
        );
    }

    #[test]
    fn canonicalize_aggregate_city_names_trims_station_and_locality_singletons() {
        let mut cities = [
            City {
                city_id: CityId::new("bad-oeynhausen-bf-zob-de-6b4b910f").expect("valid city id"),
                slug: "bad-oeynhausen-bf-zob".to_string(),
                display_name: "Bad Oeynhausen Bf Zob".to_string(),
                country_code: "DE".to_string(),
                location: crate::test_util::point(52.206, 8.803),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![
                    StationId::new("station-bad-oeynhausen-bf").expect("valid station id"),
                ],
                aliases: Vec::new(),
            },
            City {
                city_id: CityId::new("adamswiller-mairie-zz-0985a88a").expect("valid city id"),
                slug: "adamswiller-mairie".to_string(),
                display_name: "Adamswiller Mairie".to_string(),
                country_code: "ZZ".to_string(),
                location: crate::test_util::point(48.883, 7.227),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![
                    StationId::new("station-adamswiller-mairie").expect("valid station id"),
                ],
                aliases: Vec::new(),
            },
            City {
                city_id: CityId::new("kilstett-13-route-nationale-fr-3f58b216")
                    .expect("valid city id"),
                slug: "kilstett-13-route-nationale".to_string(),
                display_name: "Kilstett 13 Route Nationale".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(48.676, 7.857),
                wikidata_qid: None,
                population: None,
                interest_score: None,
                station_ids: vec![
                    StationId::new("station-kilstett-13-route-nationale")
                        .expect("valid station id"),
                ],
                aliases: Vec::new(),
            },
        ];
        let mut issues = Vec::new();

        canonicalize_aggregate_city_names(cities.iter_mut(), "europe-aggregate", &mut issues);

        assert_eq!(cities[0].display_name, "Bad Oeynhausen");
        assert_eq!(cities[0].slug, "bad-oeynhausen");
        assert!(
            cities[0]
                .aliases
                .iter()
                .any(|alias| alias == "Bad Oeynhausen Bf Zob")
        );
        assert_eq!(cities[1].display_name, "Adamswiller");
        assert_eq!(cities[1].slug, "adamswiller");
        assert!(
            cities[1]
                .aliases
                .iter()
                .any(|alias| alias == "Adamswiller Mairie")
        );
        assert_eq!(cities[2].display_name, "Kilstett");
        assert_eq!(cities[2].slug, "kilstett");
        assert!(
            cities[2]
                .aliases
                .iter()
                .any(|alias| alias == "Kilstett 13 Route Nationale")
        );
        assert_eq!(issues.len(), 3);
    }

    #[test]
    fn infer_country_code_from_uic_station_ids_works_for_foreign_sncf_rows() {
        let berlin = vec![StationId::new("station-uic-80077990").expect("valid station id")];
        let bruxelles = vec![StationId::new("station-uic-88140010").expect("valid station id")];
        let amsterdam = vec![StationId::new("station-uic-8400058").expect("valid station id")];
        let barcelone = vec![StationId::new("station-uic-71718010").expect("valid station id")];
        let mixed = vec![
            StationId::new("station-uic-80077990").expect("valid station id"),
            StationId::new("station-uic-88140010").expect("valid station id"),
        ];

        assert_eq!(
            infer_country_code_from_station_ids(&berlin).as_deref(),
            Some("DE")
        );
        assert_eq!(
            infer_country_code_from_station_ids(&bruxelles).as_deref(),
            Some("BE")
        );
        assert_eq!(
            infer_country_code_from_station_ids(&amsterdam).as_deref(),
            Some("NL")
        );
        assert_eq!(
            infer_country_code_from_station_ids(&barcelone).as_deref(),
            Some("ES")
        );
        assert_eq!(infer_country_code_from_station_ids(&mixed), None);
    }

    #[test]
    fn quarantine_authoritative_zero_edge_fallback_gap_cities_removes_runtime_dead_ends() {
        let zero_edge_city_id = CityId::new("quillan-fr-q28381883").expect("valid city id");
        let official_zero_edge_city_id =
            CityId::new("official-town-fr-q123").expect("valid city id");
        let zero_edge_station_id =
            StationId::new("station-uic-87615260").expect("valid station id");
        let official_station_id = StationId::new("station-uic-87000001").expect("valid station id");
        let mut cities = vec![
            City {
                city_id: zero_edge_city_id.clone(),
                slug: "quillan".to_string(),
                display_name: "Quillan".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(42.873947, 2.181787),
                wikidata_qid: Some("Q28381883".to_string()),
                population: Some(2_978),
                interest_score: Some(4),
                station_ids: vec![zero_edge_station_id.clone()],
                aliases: Vec::new(),
            },
            City {
                city_id: official_zero_edge_city_id.clone(),
                slug: "official-town".to_string(),
                display_name: "Official Town".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(43.0, 2.0),
                wikidata_qid: Some("Q123".to_string()),
                population: Some(1_000),
                interest_score: Some(3),
                station_ids: vec![official_station_id.clone()],
                aliases: Vec::new(),
            },
        ];
        let mut aliases = rebuild_alias_records(&cities);
        let mut stations = vec![
            Station {
                station_id: zero_edge_station_id.clone(),
                city_id: zero_edge_city_id.clone(),
                display_name: "Quillan".to_string(),
                location: crate::test_util::point(42.873947, 2.181787),
                rail_anchor_location: None,
                station_kind: aetrain_domain::StationKind::MainlineRail,
                station_scope: aetrain_domain::StationScope::CustomerStation,
                station_complex_id: None,
                wikidata_qid: None,
                uic_code: Some("87615260".to_string()),
                aliases: Vec::new(),
                operators: Vec::new(),
                networks: Vec::new(),
                prominence: None,
                source_refs: Vec::new(),
            },
            Station {
                station_id: official_station_id.clone(),
                city_id: official_zero_edge_city_id.clone(),
                display_name: "Official Town".to_string(),
                location: crate::test_util::point(43.0, 2.0),
                rail_anchor_location: None,
                station_kind: aetrain_domain::StationKind::MainlineRail,
                station_scope: aetrain_domain::StationScope::CustomerStation,
                station_complex_id: None,
                wikidata_qid: None,
                uic_code: Some("87000001".to_string()),
                aliases: Vec::new(),
                operators: Vec::new(),
                networks: Vec::new(),
                prominence: None,
                source_refs: Vec::new(),
            },
        ];
        let mut edges = Vec::new();
        let mut edge_geometries = EdgeGeometryArtifact { geometries: vec![] };
        let mut station_mappings = StationMappingReport {
            records: vec![
                StationMappingRecord {
                    station_key: "StopArea:OCE87615260".to_string(),
                    station_id: zero_edge_station_id.clone(),
                    city_id: zero_edge_city_id.clone(),
                    city_cluster_key: "fallback-quillan-87615260".to_string(),
                    station_display_name: "Quillan".to_string(),
                    mapping_strategy: StationMappingStrategy::FallbackReferenceGap,
                    confidence: 50,
                    matched_reference_id: None,
                    matched_reference_name: None,
                    override_id: None,
                    source_refs: Vec::new(),
                },
                StationMappingRecord {
                    station_key: "StopArea:OCE87000001".to_string(),
                    station_id: official_station_id.clone(),
                    city_id: official_zero_edge_city_id.clone(),
                    city_cluster_key: "official-town".to_string(),
                    station_display_name: "Official Town".to_string(),
                    mapping_strategy: StationMappingStrategy::ReferenceUic,
                    confidence: 95,
                    matched_reference_id: Some("87000001".to_string()),
                    matched_reference_name: Some("Official Town".to_string()),
                    override_id: None,
                    source_refs: Vec::new(),
                },
            ],
        };
        let mut issues = Vec::new();

        let quarantined = quarantine_authoritative_zero_edge_fallback_gap_cities(
            AggregateDatasetMut {
                cities: &mut cities,
                aliases: &mut aliases,
                stations: &mut stations,
                edges: &mut edges,
                edge_geometries: &mut edge_geometries,
                station_mappings: &mut station_mappings,
            },
            "europe-aggregate",
            &mut issues,
        );

        assert_eq!(quarantined.len(), 1);
        assert_eq!(&quarantined[0].city_id, &zero_edge_city_id);
        assert!(cities.iter().all(|city| city.city_id != zero_edge_city_id));
        assert!(
            cities
                .iter()
                .any(|city| city.city_id == official_zero_edge_city_id)
        );
        assert!(
            stations
                .iter()
                .all(|station| station.city_id != zero_edge_city_id)
        );
        assert!(
            station_mappings
                .records
                .iter()
                .all(|record| record.city_id != zero_edge_city_id)
        );
        assert!(
            issues
                .iter()
                .any(|issue| issue.entity_ref == "quillan-fr-q28381883")
        );
    }

    #[test]
    fn registry_station_overlay_backfills_wikidata_qids() {
        let mut stations = vec![
            Station {
                station_id: StationId::new("station-uic-87271007").expect("valid station id"),
                city_id: CityId::new("paris-fr-q90").expect("valid city id"),
                display_name: "Paris Gare de Lyon".to_string(),
                location: crate::test_util::point(48.8443, 2.3744),
                rail_anchor_location: None,
                station_kind: aetrain_domain::StationKind::MainlineRail,
                station_scope: aetrain_domain::StationScope::CustomerStation,
                station_complex_id: None,
                wikidata_qid: None,
                uic_code: Some("87271007".to_string()),
                aliases: Vec::new(),
                operators: Vec::new(),
                networks: Vec::new(),
                prominence: None,
                source_refs: Vec::new(),
            },
            Station {
                station_id: StationId::new("station-uic-87391003").expect("valid station id"),
                city_id: CityId::new("paris-fr-q90").expect("valid city id"),
                display_name: "Paris Montparnasse".to_string(),
                location: crate::test_util::point(48.8406, 2.3208),
                rail_anchor_location: None,
                station_kind: aetrain_domain::StationKind::MainlineRail,
                station_scope: aetrain_domain::StationScope::CustomerStation,
                station_complex_id: None,
                wikidata_qid: Some("QOLD".to_string()),
                uic_code: Some("87391003".to_string()),
                aliases: Vec::new(),
                operators: Vec::new(),
                networks: Vec::new(),
                prominence: None,
                source_refs: Vec::new(),
            },
        ];
        let overlay = RegistryCanonicalBundle {
            meta: RegistryMeta {
                schema_version: 1,
                dataset_id: "test-overlay".to_string(),
                scope: "fr-test".to_string(),
                generated_at: "2026-05-10T00:00:00Z".to_string(),
            },
            cities: Vec::new(),
            stations: vec![
                RegistryStation {
                    station_id: StationId::new("station-uic-87271007").expect("valid station id"),
                    display_name: "Paris Gare de Lyon".to_string(),
                    country_code: "FR".to_string(),
                    location: crate::test_util::point(48.8443, 2.3744),
                    rail_anchor_location: None,
                    station_kind: aetrain_domain::StationKind::MainlineRail,
                    station_scope: aetrain_domain::StationScope::CustomerStation,
                    station_complex_id: None,
                    wikidata_qid: Some("Q3094934".to_string()),
                    uic_code: Some("87271007".to_string()),
                    aliases: Vec::new(),
                    operators: Vec::new(),
                    networks: Vec::new(),
                    prominence: None,
                    status: RegistryStatus::Resolved,
                    external_refs: Vec::new(),
                },
                RegistryStation {
                    station_id: StationId::new("station-uic-87391003").expect("valid station id"),
                    display_name: "Paris Montparnasse".to_string(),
                    country_code: "FR".to_string(),
                    location: crate::test_util::point(48.8406, 2.3208),
                    rail_anchor_location: None,
                    station_kind: aetrain_domain::StationKind::MainlineRail,
                    station_scope: aetrain_domain::StationScope::CustomerStation,
                    station_complex_id: None,
                    wikidata_qid: Some("Q3094940".to_string()),
                    uic_code: Some("87391003".to_string()),
                    aliases: Vec::new(),
                    operators: Vec::new(),
                    networks: Vec::new(),
                    prominence: None,
                    status: RegistryStatus::Resolved,
                    external_refs: Vec::new(),
                },
                RegistryStation {
                    station_id: StationId::new("station-uic-00000000").expect("valid station id"),
                    display_name: "Unmatched".to_string(),
                    country_code: "FR".to_string(),
                    location: crate::test_util::point(0.0, 0.0),
                    rail_anchor_location: None,
                    station_kind: aetrain_domain::StationKind::MainlineRail,
                    station_scope: aetrain_domain::StationScope::CustomerStation,
                    station_complex_id: None,
                    wikidata_qid: Some("Q999".to_string()),
                    uic_code: None,
                    aliases: Vec::new(),
                    operators: Vec::new(),
                    networks: Vec::new(),
                    prominence: None,
                    status: RegistryStatus::Resolved,
                    external_refs: Vec::new(),
                },
            ],
            memberships: Vec::new(),
            name_variants: Vec::new(),
            city_facts: Vec::new(),
            city_signals: Vec::new(),
            city_authority_evidence: Vec::new(),
            membership_evidence: Vec::new(),
        };
        let mut issues = Vec::new();

        let stats = apply_registry_station_authority(
            &mut stations,
            &overlay,
            "europe-aggregate",
            &mut issues,
        );

        assert_eq!(stations[0].wikidata_qid.as_deref(), Some("Q3094934"));
        assert_eq!(stations[1].wikidata_qid.as_deref(), Some("Q3094940"));
        assert_eq!(stats.matched_count, 2);
        assert_eq!(stats.applied_count, 2);
        assert_eq!(stats.unmatched_count, 1);
        assert_eq!(stats.conflict_count, 1);
        assert_eq!(issues.len(), 1);
    }

    #[test]
    fn demote_route_like_pseudo_cities_collapses_deterministic_parent_match() {
        let mut cities = vec![
            City {
                city_id: CityId::new("munster-fr-68226").expect("valid city id"),
                slug: "munster".to_string(),
                display_name: "Munster".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(48.0400, 7.1380),
                wikidata_qid: None,
                population: None,
                interest_score: Some(4),
                station_ids: vec![StationId::new("station-munster").expect("valid station id")],
                aliases: Vec::new(),
            },
            City {
                city_id: CityId::new("munster-inter-d417-badischhof-zz-c6570f7f")
                    .expect("valid city id"),
                slug: "munster-inter-d417-badischhof".to_string(),
                display_name: "Munster Inter D417 Badischhof".to_string(),
                country_code: "FR".to_string(),
                location: crate::test_util::point(48.0410, 7.1400),
                wikidata_qid: None,
                population: None,
                interest_score: Some(1),
                station_ids: vec![
                    StationId::new("station-munster-inter-d417-badischhof")
                        .expect("valid station id"),
                ],
                aliases: Vec::new(),
            },
        ];
        let mut city_id_remap = BTreeMap::new();
        let mut issues = Vec::new();

        let stats = demote_route_like_pseudo_cities(
            &mut cities,
            &mut city_id_remap,
            "europe-aggregate",
            &mut issues,
        );

        assert_eq!(
            stats,
            RouteLikeDemotionStats {
                demoted_count: 1,
                unresolved_count: 0,
                ambiguous_count: 0,
            }
        );
        assert_eq!(cities.len(), 1);
        assert_eq!(cities[0].display_name, "Munster");
        assert!(
            cities[0]
                .aliases
                .iter()
                .any(|alias| alias == "Munster Inter D417 Badischhof")
        );
        assert_eq!(
            city_id_remap.get(
                &CityId::new("munster-inter-d417-badischhof-zz-c6570f7f").expect("valid city id")
            ),
            Some(&CityId::new("munster-fr-68226").expect("valid city id"))
        );
        assert_eq!(issues.len(), 1);
    }
}

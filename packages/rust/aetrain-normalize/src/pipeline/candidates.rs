use super::*;

pub(super) fn abbreviation_candidate_record(
    city: &aetrain_domain::City,
) -> Option<PipelineAbbreviationCandidateRecord> {
    if is_legitimate_short_city_name(city) {
        return None;
    }
    let normalized_name = normalize_name(&city.display_name);
    let token_count = normalized_name.split_whitespace().count();
    let compact = normalized_name.replace(' ', "");
    let reason = if is_station_qualified_city_name(&city.display_name) {
        None
    } else if city.display_name.chars().any(|ch| ch.is_ascii_digit()) {
        Some("digit_or_route_like_name")
    } else if token_count > 1
        && normalized_name
            .split_whitespace()
            .all(|token| token.len() <= 2)
    {
        Some("multi_token_short_code")
    } else if compact.len() <= 2 {
        Some("single_token_too_short")
    } else if compact.chars().all(|ch| ch.is_ascii_alphabetic())
        && compact.len() <= 4
        && compact.chars().all(|ch| !"aeiouy".contains(ch))
    {
        Some("single_token_consonant_only_code")
    } else if city.display_name == city.display_name.to_ascii_uppercase() && compact.len() <= 5 {
        Some("uppercase_code")
    } else {
        None
    };
    let reason = reason?;
    Some(PipelineAbbreviationCandidateRecord {
        city_id: city.city_id.clone(),
        display_name: city.display_name.clone(),
        country_code: city.country_code.clone(),
        normalized_name,
        reason: reason.to_string(),
    })
}

pub(super) fn is_legitimate_short_city_name(city: &aetrain_domain::City) -> bool {
    matches!(
        (
            city.country_code.as_str(),
            normalize_name(&city.display_name).as_str()
        ),
        ("FR", "eu")
            | ("FR", "ay")
            | ("CH", "au sg")
            | ("CH", "au zh")
            | ("CH", "ay f")
            | ("CH", "re")
    )
}

pub(super) fn route_like_candidate_record(
    city: &aetrain_domain::City,
) -> Option<PipelineAbbreviationCandidateRecord> {
    let record = abbreviation_candidate_record(city)?;
    (record.reason == "digit_or_route_like_name").then_some(record)
}

pub(super) fn build_route_like_residual_records(
    route_like_candidates: &[PipelineAbbreviationCandidateRecord],
    station_mappings: Option<&StationMappingReport>,
) -> Vec<PipelineRouteLikeResidualRecord> {
    let mapping_strategies = station_mappings
        .map(|report| {
            report
                .records
                .iter()
                .map(|record| {
                    (
                        record.city_id.as_str().to_string(),
                        station_mapping_strategy_label(&record.mapping_strategy).to_string(),
                    )
                })
                .collect::<HashMap<_, _>>()
        })
        .unwrap_or_default();

    route_like_candidates
        .iter()
        .map(|candidate| {
            let mapping_strategy = mapping_strategies.get(candidate.city_id.as_str()).cloned();
            let (classification, suggested_action) =
                classify_route_like_residual(candidate, mapping_strategy.as_deref());
            let derived_parent_key = if classification == "station_only_feed_stop_label" {
                None
            } else {
                route_like_primary_parent_key(&candidate.display_name)
            };
            PipelineRouteLikeResidualRecord {
                city_id: candidate.city_id.clone(),
                display_name: candidate.display_name.clone(),
                country_code: candidate.country_code.clone(),
                normalized_name: candidate.normalized_name.clone(),
                mapping_strategy,
                classification: classification.to_string(),
                suggested_action: suggested_action.to_string(),
                derived_parent_key,
            }
        })
        .collect()
}

pub(super) fn classify_route_like_residual(
    candidate: &PipelineAbbreviationCandidateRecord,
    mapping_strategy: Option<&str>,
) -> (&'static str, &'static str) {
    let normalized = candidate.normalized_name.as_str();
    if normalized.starts_with("bus")
        || normalized == "g23"
        || normalized.chars().all(|ch| ch.is_ascii_alphanumeric())
            && normalized.chars().any(|ch| ch.is_ascii_digit())
            && normalized.split_whitespace().count() <= 2
    {
        return (
            "station_only_feed_stop_label",
            "keep as station only and require stronger parent-city authority before demotion",
        );
    }

    match mapping_strategy {
        Some("fallback_reference_gap") => (
            "reference_gap_parent_city_missing",
            "expand registry or reference-city coverage for the derived parent locality",
        ),
        Some("gtfs_stem_cluster") => (
            "feed_cluster_leak_without_parent_match",
            "tighten feed clustering or add authority-backed parent-city matching",
        ),
        _ => (
            "unresolved_route_like_local_stop",
            "keep unresolved until stronger authority or matching evidence exists",
        ),
    }
}

pub(super) fn station_mapping_strategy_label(
    strategy: &crate::sncf::StationMappingStrategy,
) -> &'static str {
    match strategy {
        crate::sncf::StationMappingStrategy::ManualOverride => "manual_override",
        crate::sncf::StationMappingStrategy::ReferenceUic => "reference_uic",
        crate::sncf::StationMappingStrategy::ReferenceName => "reference_name",
        crate::sncf::StationMappingStrategy::FallbackReferenceGap => "fallback_reference_gap",
        crate::sncf::StationMappingStrategy::GtfsStemCluster => "gtfs_stem_cluster",
    }
}

pub(super) fn city_id_has_registry_qid(city: &aetrain_domain::City) -> bool {
    let Some(qid) = city.wikidata_qid.as_deref() else {
        return false;
    };
    city.city_id.as_str().ends_with(&qid.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_domain::{City, CityId, StationId};

    #[test]
    fn abbreviation_candidate_record_exempts_legitimate_short_names() {
        let eu = City {
            city_id: CityId::new("eu-fr-76255").expect("valid city id"),
            slug: "eu".to_string(),
            display_name: "Eu".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(50.054139, 1.417087),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![StationId::new("station-uic-87317537").expect("valid station id")],
            aliases: Vec::new(),
        };
        let au_sg = City {
            city_id: CityId::new("au-sg-ch-e9228a80").expect("valid city id"),
            slug: "au-sg".to_string(),
            display_name: "Au Sg".to_string(),
            country_code: "CH".to_string(),
            location: crate::test_util::point(47.43561098, 9.64140235),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![StationId::new("station-uic-8506316").expect("valid station id")],
            aliases: Vec::new(),
        };

        assert!(abbreviation_candidate_record(&eu).is_none());
        assert!(abbreviation_candidate_record(&au_sg).is_none());
    }

    #[test]
    fn abbreviation_candidates_skip_legitimate_short_place_names() {
        let agde = City {
            city_id: CityId::new("agde-fr-34003").expect("valid city id"),
            slug: "agde".to_string(),
            display_name: "Agde".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(43.31, 3.47),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let gd = City {
            city_id: CityId::new("gd-de-c0b2ec09").expect("valid city id"),
            slug: "gd".to_string(),
            display_name: "Gd".to_string(),
            country_code: "DE".to_string(),
            location: crate::test_util::point(0.0, 0.0),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let au_sg = City {
            city_id: CityId::new("au-sg-ch-e9228a80").expect("valid city id"),
            slug: "au-sg".to_string(),
            display_name: "Au Sg".to_string(),
            country_code: "CH".to_string(),
            location: crate::test_util::point(0.0, 0.0),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let rn = City {
            city_id: CityId::new("rn-fr-x").expect("valid city id"),
            slug: "rn".to_string(),
            display_name: "Kilstett 13 Route Nationale".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(0.0, 0.0),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };

        assert!(abbreviation_candidate_record(&agde).is_none());
        assert_eq!(
            abbreviation_candidate_record(&gd)
                .expect("gd candidate")
                .reason,
            "single_token_too_short"
        );
        assert_eq!(abbreviation_candidate_record(&au_sg), None);
        assert_eq!(
            abbreviation_candidate_record(&rn)
                .expect("route candidate")
                .reason,
            "digit_or_route_like_name"
        );
    }

    #[test]
    fn route_like_residuals_capture_mapping_strategy_and_classification() {
        let candidates = vec![
            PipelineAbbreviationCandidateRecord {
                city_id: CityId::new("bus-x30-ostfriedh-at-05066955").expect("valid city id"),
                display_name: "Bus X30 Ostfriedh".to_string(),
                country_code: "AT".to_string(),
                normalized_name: "bus x30 ostfriedh".to_string(),
                reason: "digit_or_route_like_name".to_string(),
            },
            PipelineAbbreviationCandidateRecord {
                city_id: CityId::new("wimmenau-d-919-rue-de-la-zz-af0f2d0d")
                    .expect("valid city id"),
                display_name: "Wimmenau D 919 Rue De La".to_string(),
                country_code: "FR".to_string(),
                normalized_name: "wimmenau d 919 rue de la".to_string(),
                reason: "digit_or_route_like_name".to_string(),
            },
        ];
        let station_mappings = StationMappingReport {
            records: vec![
                crate::StationMappingRecord {
                    station_key: "at:bus-x30".to_string(),
                    station_id: StationId::new("station-at-bus-x30").expect("valid station id"),
                    city_id: CityId::new("bus-x30-ostfriedh-at-05066955").expect("valid city id"),
                    city_cluster_key: "cluster-a".to_string(),
                    station_display_name: "Bus X30 Ostfriedh".to_string(),
                    mapping_strategy: crate::sncf::StationMappingStrategy::GtfsStemCluster,
                    confidence: 60,
                    matched_reference_id: None,
                    matched_reference_name: None,
                    override_id: None,
                    source_refs: Vec::new(),
                },
                crate::StationMappingRecord {
                    station_key: "fr:wimmenau".to_string(),
                    station_id: StationId::new("station-uic-87642348").expect("valid station id"),
                    city_id: CityId::new("wimmenau-d-919-rue-de-la-zz-af0f2d0d")
                        .expect("valid city id"),
                    city_cluster_key: "cluster-b".to_string(),
                    station_display_name: "Wimmenau D.919 - Rue de la Gare".to_string(),
                    mapping_strategy: crate::sncf::StationMappingStrategy::FallbackReferenceGap,
                    confidence: 50,
                    matched_reference_id: None,
                    matched_reference_name: None,
                    override_id: None,
                    source_refs: Vec::new(),
                },
            ],
        };

        let residuals = build_route_like_residual_records(&candidates, Some(&station_mappings));

        assert_eq!(residuals.len(), 2);
        assert_eq!(residuals[0].classification, "station_only_feed_stop_label");
        assert_eq!(
            residuals[0].mapping_strategy.as_deref(),
            Some("gtfs_stem_cluster")
        );
        assert_eq!(
            residuals[1].classification,
            "reference_gap_parent_city_missing"
        );
        assert_eq!(
            residuals[1].mapping_strategy.as_deref(),
            Some("fallback_reference_gap")
        );
        assert_eq!(residuals[1].derived_parent_key.as_deref(), Some("wimmenau"));
    }
}

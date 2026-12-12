use super::*;
use crate::{CountryIndex, CountryOutcome};

/// Outcome counters of the geometric country pass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct CountryAuthorityStats {
    pub(super) checked_count: u64,
    pub(super) confirmed_count: u64,
    /// Geometry disagreed with the feed country and replaced it.
    pub(super) corrected_count: u64,
    /// Feed country was `ZZ`/unknown and geometry filled it in.
    pub(super) filled_unknown_count: u64,
    /// Geometry disagreed but the feed country was within border slack.
    pub(super) border_kept_feed_count: u64,
    /// No country polygon within tolerance; feed value kept.
    pub(super) unresolved_count: u64,
    /// A corrected id already existed, so the city kept its old id/country.
    pub(super) id_collision_count: u64,
    /// Old id -> new id for every city whose id changed.
    pub(super) id_changes: BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
}

/// City ids are `{slug}-{cc}-{suffix}`; correcting the country swaps the `cc`
/// segment and keeps the suffix (hash or INSEE code), so only the country part
/// of the URL-visible id moves.
pub(super) fn country_corrected_city_id(
    old_id: &str,
    slug: &str,
    old_country_code: &str,
    new_country_code: &str,
) -> String {
    let old_segment = format!("-{}-", old_country_code.to_ascii_lowercase());
    let new_country = new_country_code.to_ascii_lowercase();
    if let Some(suffix) = old_id
        .strip_prefix(slug)
        .and_then(|rest| rest.strip_prefix(old_segment.as_str()))
    {
        return format!("{slug}-{new_country}-{suffix}");
    }
    format!(
        "{slug}-{new_country}-{}",
        crate::stable_id::stable_hash(old_id)
    )
}

/// Makes point-in-polygon geometry the authority for each city's country.
///
/// Feeds often reference stops in a neighbouring country; the city inherits
/// the feed's country (Prague tagged `DE`). The city's coordinate decides
/// instead. A changed country changes the city id, so every change is
/// rebound in `city_id_remap` (edges, stations and services follow it) and
/// reported through `id_changes`, which feeds the `city-id-redirects.json`
/// artifact. Cities with no country within tolerance keep the feed value and
/// are reported as unresolved.
pub(super) fn apply_geometric_country_authority(
    index: &CountryIndex,
    cities: &mut [aetrain_domain::City],
    city_id_remap: &mut BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
    aggregate_source_id: &str,
    issues: &mut Vec<NormalizationIssue>,
) -> CountryAuthorityStats {
    let mut stats = CountryAuthorityStats::default();
    let mut taken_ids = cities
        .iter()
        .map(|city| city.city_id.clone())
        .collect::<BTreeSet<_>>();
    let mut order = (0..cities.len()).collect::<Vec<_>>();
    order.sort_by(|left, right| cities[*left].city_id.cmp(&cities[*right].city_id));

    for position in order {
        let city = &mut cities[position];
        stats.checked_count += 1;
        let mut decision =
            index.decide(&city.country_code, city.location.lat(), city.location.lon());
        // The border tolerance exceeds the width of parts of these countries.
        // Require both a matching station and polygon: Natural Earth also
        // places nearby Cap d'Ail inside Monaco at this resolution.
        if let CountryOutcome::KeptFeedAtBorder { geometric } = &decision.outcome {
            let name = normalize_name(&city.display_name);
            if matches!(
                (geometric.as_str(), name.split_whitespace().next()),
                ("MC", Some("monaco")) | ("LI", Some("schaan" | "nendeln" | "schaanwald"))
            ) {
                decision.country_code = geometric.clone();
                decision.outcome = CountryOutcome::Corrected {
                    from: city.country_code.clone(),
                };
            }
        }
        let old_country = city.country_code.clone();
        match decision.outcome {
            CountryOutcome::Confirmed => {
                stats.confirmed_count += 1;
                continue;
            }
            CountryOutcome::KeptFeedAtBorder { .. } => {
                stats.border_kept_feed_count += 1;
                continue;
            }
            CountryOutcome::Unresolved => {
                stats.unresolved_count += 1;
                issues.push(NormalizationIssue {
                    severity: crate::IssueSeverity::Warning,
                    source_id: aggregate_source_id.to_string(),
                    entity_ref: city.city_id.to_string(),
                    message: format!(
                        "country unresolved for {} at ({:.4}, {:.4}): no country polygon within tolerance, kept feed country {}",
                        city.display_name,
                        city.location.lat(),
                        city.location.lon(),
                        old_country
                    ),
                });
                continue;
            }
            CountryOutcome::FilledUnknown => stats.filled_unknown_count += 1,
            CountryOutcome::Corrected { .. } => stats.corrected_count += 1,
        }

        let old_id = city.city_id.clone();
        let mut new_id = aetrain_domain::CityId::new(country_corrected_city_id(
            old_id.as_str(),
            &city.slug,
            &old_country,
            &decision.country_code,
        ))
        .ok();
        if new_id.as_ref().is_some_and(|id| taken_ids.contains(id))
            && new_id.as_ref() != Some(&old_id)
        {
            // Rare: another city already owns the corrected id. Retry once
            // with a hash of the old id before giving up.
            new_id = aetrain_domain::CityId::new(format!(
                "{}-{}-{}",
                city.slug,
                decision.country_code.to_ascii_lowercase(),
                crate::stable_id::stable_hash(old_id.as_str())
            ))
            .ok()
            .filter(|id| !taken_ids.contains(id));
        }
        let Some(new_id) = new_id else {
            // Undo the optimistic counter; the city keeps its old identity.
            match decision.outcome {
                CountryOutcome::FilledUnknown => stats.filled_unknown_count -= 1,
                _ => stats.corrected_count -= 1,
            }
            stats.id_collision_count += 1;
            issues.push(NormalizationIssue {
                severity: crate::IssueSeverity::Warning,
                source_id: aggregate_source_id.to_string(),
                entity_ref: old_id.to_string(),
                message: format!(
                    "country {} -> {} for {} skipped: corrected city id is not available",
                    old_country, decision.country_code, city.display_name
                ),
            });
            continue;
        };

        city.country_code = decision.country_code.clone();
        if new_id != old_id {
            taken_ids.remove(&old_id);
            taken_ids.insert(new_id.clone());
            city.city_id = new_id.clone();
            stats.id_changes.insert(old_id.clone(), new_id.clone());
            rebind_city_id_remap(city_id_remap, &old_id, &new_id);
        }
        issues.push(NormalizationIssue {
            severity: crate::IssueSeverity::Info,
            source_id: aggregate_source_id.to_string(),
            entity_ref: old_id.to_string(),
            message: format!(
                "geometric country authority: {} country {} -> {} (city id {} -> {})",
                city.display_name, old_country, decision.country_code, old_id, new_id
            ),
        });
    }
    stats
}

/// Counts stations whose own coordinate falls in a different country than the
/// city they are attached to. Cross-border stations are legitimate, so this is
/// a report counter, not a correction.
pub(super) fn count_station_country_mismatches(
    index: &CountryIndex,
    stations: &[aetrain_domain::Station],
    cities: &[aetrain_domain::City],
) -> (u64, u64) {
    let country_by_city = cities
        .iter()
        .map(|city| (&city.city_id, city.country_code.as_str()))
        .collect::<BTreeMap<_, _>>();
    let mut mismatched = 0u64;
    let mut unresolved = 0u64;
    for station in stations {
        let Some(city_country) = country_by_city.get(&station.city_id) else {
            continue;
        };
        match index.resolve(
            station.location.lat(),
            station.location.lon(),
            crate::DEFAULT_NEAREST_TOLERANCE_M,
        ) {
            Some(found) if found.country_code != *city_country => mismatched += 1,
            Some(_) => {}
            None => unresolved += 1,
        }
    }
    (mismatched, unresolved)
}

pub(super) fn insert_country_authority_counters(
    counters: &mut BTreeMap<String, u64>,
    stats: &CountryAuthorityStats,
) {
    for (key, value) in [
        ("country_geometry_checked_city_count", stats.checked_count),
        ("country_geometry_confirmed_count", stats.confirmed_count),
        ("country_geometry_corrected_count", stats.corrected_count),
        (
            "country_geometry_filled_unknown_count",
            stats.filled_unknown_count,
        ),
        (
            "country_geometry_border_kept_feed_count",
            stats.border_kept_feed_count,
        ),
        ("country_geometry_unresolved_count", stats.unresolved_count),
        (
            "country_geometry_id_collision_count",
            stats.id_collision_count,
        ),
        (
            "country_geometry_city_id_change_count",
            stats.id_changes.len() as u64,
        ),
    ] {
        counters.insert(key.to_string(), value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_domain::{City, CityId, GeoPoint};

    fn city(id: &str, slug: &str, name: &str, country: &str, lat: f64, lon: f64) -> City {
        City {
            city_id: CityId::new(id).expect("valid id"),
            slug: slug.to_string(),
            display_name: name.to_string(),
            country_code: country.to_string(),
            location: GeoPoint::new(lat, lon).expect("valid point"),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        }
    }

    #[test]
    fn foreign_operated_stations_keep_their_country_after_cleanup() {
        let mut cities = vec![
            city(
                "monaco-fr-1",
                "monaco",
                "Monaco Monte Carlo",
                "FR",
                43.738414,
                7.419747,
            ),
            city(
                "nendeln-at-2",
                "nendeln",
                "Nendeln",
                "AT",
                47.200333,
                9.541649,
            ),
            city("schaan-at-3", "schaan", "Schaan", "AT", 47.171528, 9.511326),
            city(
                "cap-d-ail-fr-4",
                "cap-d-ail",
                "Cap D Ail",
                "FR",
                43.7206,
                7.394384,
            ),
        ];
        for (i, c) in cities.iter_mut().enumerate() {
            c.station_ids.push(
                aetrain_domain::StationId::new(format!(
                    "station-uic-{}00000{i}",
                    if c.country_code == "FR" { 87 } else { 81 }
                ))
                .unwrap(),
            );
        }
        let mut remap = BTreeMap::new();
        let mut issues = Vec::new();
        apply_geometric_country_authority(
            CountryIndex::embedded(),
            &mut cities,
            &mut remap,
            "test",
            &mut issues,
        );
        cleanup_station_like_and_zz_residual_cities(
            &mut cities,
            &mut remap,
            &StationMappingReport { records: vec![] },
            "test",
            &mut issues,
        );
        for (name, code) in [
            ("monaco", "MC"),
            ("nendeln", "LI"),
            ("schaan", "LI"),
            ("cap-d-ail", "FR"),
        ] {
            assert_eq!(
                cities.iter().find(|c| c.slug == name).unwrap().country_code,
                code
            );
        }
    }

    #[test]
    fn corrected_id_swaps_only_the_country_segment() {
        assert_eq!(
            country_corrected_city_id("praha-de-979d6318", "praha", "DE", "CZ"),
            "praha-cz-979d6318"
        );
        assert_eq!(
            country_corrected_city_id("milano-ch-1a2b3c4d", "milano", "CH", "IT"),
            "milano-it-1a2b3c4d"
        );
        // FR ids carry an INSEE code as suffix; it is preserved.
        assert_eq!(
            country_corrected_city_id("basel-fr-68066", "basel", "FR", "CH"),
            "basel-ch-68066"
        );
        // Unexpected id shape falls back to a hash of the old id.
        let fallback = country_corrected_city_id("weird", "praha", "DE", "CZ");
        assert!(fallback.starts_with("praha-cz-"));
    }

    #[test]
    fn corrects_country_ids_and_remap_and_reports_unresolved() {
        let mut cities = vec![
            city(
                "praha-de-979d6318",
                "praha",
                "Praha",
                "DE",
                50.1029,
                14.4539,
            ),
            city("paris-fr-75056", "paris", "Paris", "FR", 48.8566, 2.3522),
            city(
                "milano-ch-aaaaaaaa",
                "milano",
                "Milano",
                "CH",
                45.4642,
                9.19,
            ),
            city(
                "atlantis-de-bbbbbbbb",
                "atlantis",
                "Atlantis",
                "DE",
                45.0,
                -20.0,
            ),
            city("wien-zz-cccccccc", "wien", "Wien", "ZZ", 48.2082, 16.3738),
        ];
        let mut remap = BTreeMap::new();
        // An earlier merge already pointed an input id at the Prague city.
        remap.insert(
            CityId::new("praha-hlavni-de-1").expect("id"),
            CityId::new("praha-de-979d6318").expect("id"),
        );
        let mut issues = Vec::new();
        let stats = apply_geometric_country_authority(
            CountryIndex::embedded(),
            &mut cities,
            &mut remap,
            "test-aggregate",
            &mut issues,
        );

        assert_eq!(stats.checked_count, 5);
        assert_eq!(stats.confirmed_count, 1);
        assert_eq!(stats.corrected_count, 2);
        assert_eq!(stats.filled_unknown_count, 1);
        assert_eq!(stats.unresolved_count, 1);

        let ids = cities
            .iter()
            .map(|city| {
                (
                    city.display_name.as_str(),
                    city.city_id.as_str(),
                    city.country_code.as_str(),
                )
            })
            .collect::<Vec<_>>();
        assert!(ids.contains(&("Praha", "praha-cz-979d6318", "CZ")));
        assert!(ids.contains(&("Milano", "milano-it-aaaaaaaa", "IT")));
        assert!(ids.contains(&("Wien", "wien-at-cccccccc", "AT")));
        assert!(ids.contains(&("Paris", "paris-fr-75056", "FR")));
        assert!(ids.contains(&("Atlantis", "atlantis-de-bbbbbbbb", "DE")));

        assert_eq!(stats.id_changes.len(), 3);
        // Earlier remap entries follow the new id.
        assert_eq!(
            remap
                .get(&CityId::new("praha-hlavni-de-1").expect("id"))
                .map(CityId::as_str),
            Some("praha-cz-979d6318")
        );
        assert_eq!(
            remap
                .get(&CityId::new("praha-de-979d6318").expect("id"))
                .map(CityId::as_str),
            Some("praha-cz-979d6318")
        );
        assert!(
            issues
                .iter()
                .any(|issue| issue.entity_ref == "atlantis-de-bbbbbbbb"
                    && matches!(issue.severity, crate::IssueSeverity::Warning))
        );

        let mut counters = BTreeMap::new();
        insert_country_authority_counters(&mut counters, &stats);
        assert_eq!(counters["country_geometry_corrected_count"], 2);
        assert_eq!(counters["country_geometry_unresolved_count"], 1);
    }

    #[test]
    fn id_collision_keeps_the_original_identity() {
        let mut cities = vec![
            city(
                "praha-de-979d6318",
                "praha",
                "Praha",
                "DE",
                50.1029,
                14.4539,
            ),
            // Already occupies the corrected id.
            city("praha-cz-979d6318", "praha", "Praha", "CZ", 50.0, 14.4),
        ];
        let mut remap = BTreeMap::new();
        let mut issues = Vec::new();
        let stats = apply_geometric_country_authority(
            CountryIndex::embedded(),
            &mut cities,
            &mut remap,
            "test-aggregate",
            &mut issues,
        );
        // The retry with a hash of the old id yields a free id.
        assert_eq!(stats.corrected_count, 1);
        assert_eq!(stats.id_collision_count, 0);
        let moved = cities
            .iter()
            .find(|city| city.display_name == "Praha" && city.location.lat() > 50.1)
            .expect("moved city");
        assert_eq!(moved.country_code, "CZ");
        assert_ne!(moved.city_id.as_str(), "praha-cz-979d6318");
        assert!(moved.city_id.as_str().starts_with("praha-cz-"));
    }
}

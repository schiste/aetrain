//! Wikidata enrichment of aggregate cities: QID, population, multilingual
//! aliases (exonyms) and a discriminating interest score.
//!
//! Identity is never changed here: `city_id`, `slug`, `display_name`,
//! `country_code` and `location` stay as the authority layers decided. The
//! snapshot is read from the cache (see `wikidata_snapshot.rs`), never from the
//! network.

use super::*;
use crate::{WikidataEntity, WikidataSnapshot};

/// A Wikidata entity must lie within this distance of the city to match by name.
pub(super) const WIKIDATA_MATCH_MAX_DISTANCE_METERS: f64 = 15_000.0;
/// Upper bound on aliases merged into one city, to keep `cities.json` lean.
const MAX_ENRICHMENT_ALIASES_PER_CITY: usize = 24;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct WikidataEnrichmentStats {
    pub(super) city_count: u64,
    pub(super) matched_existing_qid_count: u64,
    pub(super) matched_by_name_count: u64,
    /// Several candidates tied on population and sitelinks; city left alone.
    pub(super) ambiguous_count: u64,
    /// Another city won the same entity (it was closer); this one is skipped.
    pub(super) qid_conflict_count: u64,
    pub(super) unmatched_count: u64,
    pub(super) population_filled_count: u64,
    pub(super) aliases_added_count: u64,
}

/// Per-city Wikidata facts kept for interest scoring (cities have no
/// sitelink field of their own).
pub(super) type SitelinksByCity = BTreeMap<aetrain_domain::CityId, u32>;

#[derive(Clone, Copy, Debug)]
struct Candidate {
    entity_index: usize,
    distance_m: f64,
}

fn compare_candidates(
    entities: &[WikidataEntity],
    left: &Candidate,
    right: &Candidate,
) -> std::cmp::Ordering {
    let l = &entities[left.entity_index];
    let r = &entities[right.entity_index];
    r.population
        .unwrap_or(0)
        .cmp(&l.population.unwrap_or(0))
        .then_with(|| r.sitelinks.cmp(&l.sitelinks))
        .then_with(|| left.distance_m.total_cmp(&right.distance_m))
        .then_with(|| l.qid.cmp(&r.qid))
}

/// Names a city can be matched under: display name, aliases, and their
/// station-qualifier-stripped stems ("Praha hl.n." -> "praha").
fn city_match_names(city: &aetrain_domain::City) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for name in std::iter::once(&city.display_name).chain(city.aliases.iter()) {
        let normalized = normalize_name(name);
        if !normalized.is_empty() {
            names.insert(normalized);
        }
        let stem = aetrain_registry::build_city_identity_stem(name);
        if !stem.is_empty() {
            names.insert(stem);
        }
    }
    names
}

enum Proposal {
    ExistingQid(usize),
    ByName(Candidate),
}

impl Proposal {
    fn entity_index(&self) -> usize {
        match self {
            Proposal::ExistingQid(entity_index) => *entity_index,
            Proposal::ByName(candidate) => candidate.entity_index,
        }
    }
}

/// Phase 1 of the enrichment: one proposed entity per city (its existing QID,
/// or the best name match within range). Unmatched and ambiguous cities are
/// counted in `stats` and get no proposal.
fn propose_wikidata_entities(
    cities: &[aetrain_domain::City],
    snapshot: &WikidataSnapshot,
    stats: &mut WikidataEnrichmentStats,
) -> BTreeMap<usize, Proposal> {
    let entities = &snapshot.entities;
    let index_by_qid = entities
        .iter()
        .enumerate()
        .map(|(index, entity)| (entity.qid.as_str(), index))
        .collect::<HashMap<_, _>>();
    let mut index_by_name = HashMap::<String, Vec<usize>>::new();
    for (index, entity) in entities.iter().enumerate() {
        let mut names = BTreeSet::new();
        for name in entity.all_names() {
            let normalized = normalize_name(&name);
            if !normalized.is_empty() {
                names.insert(normalized);
            }
        }
        for name in names {
            index_by_name.entry(name).or_default().push(index);
        }
    }

    let mut proposals = BTreeMap::<usize, Proposal>::new();
    for (city_index, city) in cities.iter().enumerate() {
        if let Some(entity_index) = city
            .wikidata_qid
            .as_deref()
            .and_then(|qid| index_by_qid.get(qid))
        {
            proposals.insert(city_index, Proposal::ExistingQid(*entity_index));
            continue;
        }

        let mut seen = BTreeSet::new();
        let mut candidates = Vec::new();
        for name in city_match_names(city) {
            for &entity_index in index_by_name.get(&name).into_iter().flatten() {
                if !seen.insert(entity_index) {
                    continue;
                }
                let entity = &entities[entity_index];
                let country_ok = city.country_code == "ZZ"
                    || entity.country_code.eq_ignore_ascii_case(&city.country_code);
                if !country_ok {
                    continue;
                }
                let Ok(point) = aetrain_domain::GeoPoint::new(entity.lat, entity.lon) else {
                    continue;
                };
                let distance_m = geo_distance_meters(city.location, point);
                if distance_m < WIKIDATA_MATCH_MAX_DISTANCE_METERS {
                    candidates.push(Candidate {
                        entity_index,
                        distance_m,
                    });
                }
            }
        }
        if candidates.is_empty() {
            stats.unmatched_count += 1;
            continue;
        }
        candidates.sort_by(|left, right| compare_candidates(entities, left, right));
        if candidates.len() > 1 {
            let (first, second) = (
                &entities[candidates[0].entity_index],
                &entities[candidates[1].entity_index],
            );
            if first.population == second.population && first.sitelinks == second.sitelinks {
                stats.ambiguous_count += 1;
                continue;
            }
        }
        proposals.insert(city_index, Proposal::ByName(candidates[0]));
    }
    proposals
}

pub(super) fn apply_wikidata_enrichment(
    cities: &mut [aetrain_domain::City],
    snapshot: &WikidataSnapshot,
) -> (WikidataEnrichmentStats, SitelinksByCity) {
    let entities = &snapshot.entities;
    let mut stats = WikidataEnrichmentStats {
        city_count: cities.len() as u64,
        ..WikidataEnrichmentStats::default()
    };
    let proposals = propose_wikidata_entities(cities, snapshot, &mut stats);

    // Phase 2: an entity belongs to at most one city; the closest claimant
    // wins (existing-QID claims always win).
    let mut winner_by_entity = HashMap::<usize, (bool, f64, usize)>::new();
    for (&city_index, proposal) in &proposals {
        let (entity_index, existing, distance) = match proposal {
            Proposal::ExistingQid(entity_index) => (*entity_index, true, 0.0),
            Proposal::ByName(candidate) => (candidate.entity_index, false, candidate.distance_m),
        };
        let better = winner_by_entity.get(&entity_index).is_none_or(
            |&(held_existing, held_distance, held_city)| {
                (
                    existing,
                    std::cmp::Reverse(distance_key(distance)),
                    std::cmp::Reverse(city_index),
                ) > (
                    held_existing,
                    std::cmp::Reverse(distance_key(held_distance)),
                    std::cmp::Reverse(held_city),
                )
            },
        );
        if better {
            winner_by_entity.insert(entity_index, (existing, distance, city_index));
        }
    }

    // Phase 3: apply.
    let mut sitelinks = SitelinksByCity::new();
    for (city_index, proposal) in proposals {
        let (entity_index, existing) = match proposal {
            Proposal::ExistingQid(entity_index) => (entity_index, true),
            Proposal::ByName(candidate) => (candidate.entity_index, false),
        };
        if winner_by_entity
            .get(&entity_index)
            .is_none_or(|&(_, _, winner)| winner != city_index)
        {
            stats.qid_conflict_count += 1;
            continue;
        }
        let entity = &entities[entity_index];
        let city = &mut cities[city_index];
        if existing {
            stats.matched_existing_qid_count += 1;
        } else {
            stats.matched_by_name_count += 1;
            city.wikidata_qid = Some(entity.qid.clone());
        }
        if city.population.is_none()
            && let Some(population) = entity.population
        {
            city.population = Some(population);
            stats.population_filled_count += 1;
        }
        stats.aliases_added_count += merge_wikidata_aliases(city, entity) as u64;
        sitelinks.insert(city.city_id.clone(), entity.sitelinks);
    }
    (stats, sitelinks)
}

/// A city with no edge that is a feed's duplicate of a served city: both
/// cities' names denote the same Wikidata settlement, and the edge-less city's
/// own name is that settlement's name (not a village the settlement's aliases
/// happen to list).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ZeroEdgeSettlementDuplicate {
    pub(super) city_id: aetrain_domain::CityId,
    pub(super) into_city_id: aetrain_domain::CityId,
    pub(super) qid: String,
}

/// Finds edge-less cities that only exist because a feed spelled a served
/// place differently, too far from the served station for station identity
/// to match it (OVapi places "Voerde (Niederrhein)" 550 m off DELFI's
/// "Voerde Bahnhof"; DELFI's foreign-station code for Vilvoorde contradicts
/// SNCB's UIC). The duplicate is folded into the served city of the same
/// settlement, nearest first; a served city never folds.
pub(super) fn find_zero_edge_settlement_duplicates(
    cities: &[aetrain_domain::City],
    edges: &[aetrain_domain::TravelEdge],
    snapshot: &WikidataSnapshot,
) -> Vec<ZeroEdgeSettlementDuplicate> {
    let entities = &snapshot.entities;
    let mut degree = BTreeMap::<&aetrain_domain::CityId, usize>::new();
    for edge in edges {
        *degree.entry(&edge.from_city_id).or_default() += 1;
        *degree.entry(&edge.to_city_id).or_default() += 1;
    }
    let served = |city: &aetrain_domain::City| degree.get(&city.city_id).copied().unwrap_or(0) > 0;
    let mut stats = WikidataEnrichmentStats::default();
    let proposals = propose_wikidata_entities(cities, snapshot, &mut stats);
    let mut claimants = BTreeMap::<usize, Vec<usize>>::new();
    for (city_index, proposal) in &proposals {
        claimants
            .entry(proposal.entity_index())
            .or_default()
            .push(*city_index);
    }

    let mut duplicates = Vec::new();
    for (entity_index, members) in claimants {
        if members.len() < 2 {
            continue;
        }
        let entity = &entities[entity_index];
        let entity_names = entity
            .all_names()
            .iter()
            .map(|name| normalize_name(name))
            .collect::<BTreeSet<_>>();
        for &city_index in &members {
            let city = &cities[city_index];
            if served(city) || !entity_names.contains(&normalize_name(&city.display_name)) {
                continue;
            }
            let target = members
                .iter()
                .map(|&other| &cities[other])
                .filter(|other| served(other))
                .filter(|other| {
                    other.country_code == city.country_code
                        || other.country_code == "ZZ"
                        || city.country_code == "ZZ"
                })
                .min_by(|left, right| {
                    geo_distance_meters(city.location, left.location)
                        .total_cmp(&geo_distance_meters(city.location, right.location))
                        .then_with(|| left.city_id.cmp(&right.city_id))
                });
            if let Some(target) = target {
                duplicates.push(ZeroEdgeSettlementDuplicate {
                    city_id: city.city_id.clone(),
                    into_city_id: target.city_id.clone(),
                    qid: entity.qid.clone(),
                });
            }
        }
    }
    duplicates.sort_by(|left, right| left.city_id.cmp(&right.city_id));
    duplicates
}

fn distance_key(distance_m: f64) -> u64 {
    // Millimetre resolution keeps tie-breaking deterministic without floats in Ord.
    (distance_m.max(0.0) * 1000.0).round() as u64
}

/// Adds the entity's names to `city.aliases`: deduplicated against the display
/// name and existing aliases by normalized form, capped, and never touching
/// `display_name`. Returns how many aliases were added.
fn merge_wikidata_aliases(city: &mut aetrain_domain::City, entity: &WikidataEntity) -> usize {
    let mut known = city
        .aliases
        .iter()
        .map(|alias| normalize_name(alias))
        .collect::<BTreeSet<_>>();
    known.insert(normalize_name(&city.display_name));
    let mut added = 0;
    for name in entity.all_names() {
        if added >= MAX_ENRICHMENT_ALIASES_PER_CITY {
            break;
        }
        let normalized = normalize_name(&name);
        if normalized.is_empty() || !known.insert(normalized) {
            continue;
        }
        city.aliases.push(name);
        added += 1;
    }
    added
}

/// Inputs of the deterministic interest score.
#[derive(Clone, Copy, Debug)]
pub(super) struct InterestInputs {
    pub(super) sitelinks: Option<u32>,
    pub(super) population: Option<u64>,
    pub(super) station_count: usize,
    pub(super) degree: usize,
    pub(super) station_qualified_name: bool,
}

/// Interest score in 1..=10, deterministic from its inputs.
///
/// Components, each clamped to 0..=1 on a log scale:
///   sitelinks  ln(1+n) / ln(151)            (150+ language editions = 1)
///   population ln(p / 1000) / ln(3000)      (1k = 0, 3M = 1)
///   stations   ln(1+n) / ln(13)             (12+ stations = 1)
///   degree     ln(1+d) / ln(41)             (40+ rail neighbours = 1)
///
/// Cities matched to Wikidata: `1 + 9 * (0.40*sitelinks + 0.35*population +
/// 0.10*stations + 0.15*degree)`. Unmatched cities lack the strongest signal,
/// so they only span 1..=6: `1 + 5 * (0.40*population + 0.30*stations +
/// 0.30*degree)` (population 0 when unknown). Station-shaped names are capped
/// at 2. The result is rounded to the nearest integer.
pub(super) fn compute_interest_score(inputs: InterestInputs) -> u8 {
    fn log_scale(value: f64, full_scale: f64) -> f64 {
        (value.max(0.0).ln_1p() / full_scale.ln_1p()).clamp(0.0, 1.0)
    }
    let population = inputs
        .population
        .map(|population| {
            ((population as f64 / 1000.0).max(1.0).ln() / 3000f64.ln()).clamp(0.0, 1.0)
        })
        .unwrap_or(0.0);
    let stations = log_scale(inputs.station_count as f64, 12.0);
    let degree = log_scale(inputs.degree as f64, 40.0);
    let raw = match inputs.sitelinks {
        Some(links) => {
            let sitelinks = log_scale(f64::from(links), 150.0);
            1.0 + 9.0 * (0.40 * sitelinks + 0.35 * population + 0.10 * stations + 0.15 * degree)
        }
        None => 1.0 + 5.0 * (0.40 * population + 0.30 * stations + 0.30 * degree),
    };
    let score = raw.round().clamp(1.0, 10.0) as u8;
    if inputs.station_qualified_name {
        score.min(2)
    } else {
        score
    }
}

/// Overrides `interest_score` for every city with [`compute_interest_score`].
pub(super) fn apply_interest_scores(
    cities: &mut [aetrain_domain::City],
    edges: &[aetrain_domain::TravelEdge],
    sitelinks: &SitelinksByCity,
) {
    let mut neighbors = HashMap::<&str, BTreeSet<&str>>::new();
    for edge in edges {
        neighbors
            .entry(edge.from_city_id.as_str())
            .or_default()
            .insert(edge.to_city_id.as_str());
        neighbors
            .entry(edge.to_city_id.as_str())
            .or_default()
            .insert(edge.from_city_id.as_str());
    }
    for city in cities {
        let degree = neighbors
            .get(city.city_id.as_str())
            .map_or(0, BTreeSet::len);
        city.interest_score = Some(compute_interest_score(InterestInputs {
            sitelinks: sitelinks.get(&city.city_id).copied(),
            population: city.population,
            station_count: city.station_ids.len(),
            degree,
            station_qualified_name: is_station_qualified_city_name(&city.display_name),
        }));
    }
}

pub(super) fn insert_wikidata_enrichment_counters(
    counters: &mut BTreeMap<String, u64>,
    stats: &WikidataEnrichmentStats,
) {
    for (key, value) in [
        ("wikidata_enrichment_city_count", stats.city_count),
        (
            "wikidata_matched_existing_qid_count",
            stats.matched_existing_qid_count,
        ),
        (
            "wikidata_matched_by_name_count",
            stats.matched_by_name_count,
        ),
        ("wikidata_ambiguous_count", stats.ambiguous_count),
        ("wikidata_qid_conflict_count", stats.qid_conflict_count),
        ("wikidata_unmatched_count", stats.unmatched_count),
        (
            "wikidata_population_filled_count",
            stats.population_filled_count,
        ),
        ("wikidata_aliases_added_count", stats.aliases_added_count),
    ] {
        counters.insert(key.to_string(), value);
    }
}

/// Population coverage after enrichment, for the quality report.
pub(super) fn insert_population_coverage_counters(
    counters: &mut BTreeMap<String, u64>,
    cities: &[aetrain_domain::City],
) {
    counters.insert("city_total_count".to_string(), cities.len() as u64);
    counters.insert(
        "city_population_known_count".to_string(),
        cities
            .iter()
            .filter(|city| city.population.is_some())
            .count() as u64,
    );
    counters.insert(
        "city_wikidata_qid_count".to_string(),
        cities
            .iter()
            .filter(|city| city.wikidata_qid.is_some())
            .count() as u64,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_domain::{City, CityId, GeoPoint};
    use std::collections::BTreeMap;

    /// Small checked-in sample of a Wikidata snapshot (no network in tests).
    const SAMPLE: &str = include_str!("../../tests/fixtures/wikidata-snapshot-sample.json");

    fn snapshot() -> WikidataSnapshot {
        WikidataSnapshot::from_json(SAMPLE.as_bytes()).expect("sample parses")
    }

    fn city(id: &str, name: &str, country: &str, lat: f64, lon: f64) -> City {
        City {
            city_id: CityId::new(id).expect("valid id"),
            slug: id.split('-').next().unwrap_or(id).to_string(),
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

    fn find<'a>(cities: &'a [City], id: &str) -> &'a City {
        cities
            .iter()
            .find(|city| city.city_id.as_str() == id)
            .expect("city present")
    }

    #[test]
    fn matches_by_name_alias_and_distance_and_adds_exonyms() {
        let mut cities = vec![
            city("wien-at-1", "Wien", "AT", 48.2085, 16.3721),
            city("praha-cz-1", "Praha", "CZ", 50.1029, 14.4539),
            city("genf-ch-1", "Genève", "CH", 46.21, 6.14),
            // Station-qualified display name matches through its stem.
            city("muenchen-de-1", "München Hbf", "DE", 48.14, 11.56),
        ];
        let (stats, sitelinks) = apply_wikidata_enrichment(&mut cities, &snapshot());

        let wien = find(&cities, "wien-at-1");
        assert_eq!(wien.wikidata_qid.as_deref(), Some("Q1741"));
        assert_eq!(wien.population, Some(1_982_097));
        assert_eq!(wien.display_name, "Wien");
        assert!(wien.aliases.iter().any(|alias| alias == "Vienna"));
        assert!(!wien.aliases.iter().any(|alias| alias == "Wien"));

        let prague = find(&cities, "praha-cz-1");
        assert_eq!(prague.wikidata_qid.as_deref(), Some("Q1085"));
        assert!(prague.aliases.iter().any(|alias| alias == "Prague"));
        assert!(prague.aliases.iter().any(|alias| alias == "Prag"));

        let geneva = find(&cities, "genf-ch-1");
        assert_eq!(geneva.wikidata_qid.as_deref(), Some("Q71"));
        assert!(geneva.aliases.iter().any(|alias| alias == "Geneva"));

        let munich = find(&cities, "muenchen-de-1");
        assert_eq!(munich.wikidata_qid.as_deref(), Some("Q1726"));
        assert!(munich.aliases.iter().any(|alias| alias == "Munich"));

        assert_eq!(stats.matched_by_name_count, 4);
        assert_eq!(stats.unmatched_count, 0);
        assert_eq!(sitelinks.get(&wien.city_id), Some(&230));
    }

    #[test]
    fn existing_qid_wins_and_population_is_not_overwritten() {
        let mut vienna = city("wien-at-1", "Vienna Central", "AT", 48.2, 16.37);
        vienna.wikidata_qid = Some("Q1741".to_string());
        vienna.population = Some(1_900_000);
        let mut cities = vec![vienna];
        let (stats, _) = apply_wikidata_enrichment(&mut cities, &snapshot());
        assert_eq!(stats.matched_existing_qid_count, 1);
        assert_eq!(stats.population_filled_count, 0);
        assert_eq!(cities[0].population, Some(1_900_000));
        assert!(cities[0].aliases.iter().any(|alias| alias == "Wien"));
    }

    #[test]
    fn distance_and_country_guard_prevent_false_matches() {
        let mut cities = vec![
            // Right name, 800 km from the Wikidata Vienna.
            city("wien-at-2", "Wien", "AT", 52.0, 4.0),
            // Right place, wrong country (the Toulouse-class failure).
            city("praha-de-1", "Praha", "DE", 50.1029, 14.4539),
            city("nowhere-fr-1", "Nowhereville", "FR", 46.0, 2.0),
        ];
        let (stats, _) = apply_wikidata_enrichment(&mut cities, &snapshot());
        assert!(cities.iter().all(|city| city.wikidata_qid.is_none()));
        assert_eq!(stats.unmatched_count, 3);
    }

    #[test]
    fn identical_candidates_are_ambiguous_and_skipped() {
        // Two "Baden"s in Austria within 15 km with equal population/sitelinks.
        let mut cities = vec![city("baden-at-1", "Baden", "AT", 48.0063, 16.2310)];
        let (stats, _) = apply_wikidata_enrichment(&mut cities, &snapshot());
        assert_eq!(stats.ambiguous_count, 1);
        assert!(cities[0].wikidata_qid.is_none());
    }

    #[test]
    fn larger_population_wins_between_distinct_candidates() {
        // "Furth" matches a 2,000-person and a 20,000-person entity.
        let mut cities = vec![city("furth-de-1", "Furth", "DE", 49.47, 11.0)];
        let (stats, _) = apply_wikidata_enrichment(&mut cities, &snapshot());
        assert_eq!(stats.ambiguous_count, 0);
        assert_eq!(cities[0].wikidata_qid.as_deref(), Some("Q2002"));
    }

    #[test]
    fn closest_claimant_gets_a_contested_entity() {
        let mut cities = vec![
            city("wien-at-far", "Wien", "AT", 48.25, 16.45),
            city("wien-at-near", "Wien", "AT", 48.2085, 16.3721),
        ];
        let (stats, _) = apply_wikidata_enrichment(&mut cities, &snapshot());
        assert_eq!(
            find(&cities, "wien-at-near").wikidata_qid.as_deref(),
            Some("Q1741")
        );
        assert!(find(&cities, "wien-at-far").wikidata_qid.is_none());
        assert_eq!(stats.qid_conflict_count, 1);
    }

    #[test]
    fn alias_merge_is_deduplicated_and_keeps_display_name() {
        let mut vienna = city("wien-at-1", "Wien", "AT", 48.2085, 16.3721);
        vienna.aliases = vec!["VIENNA".to_string(), "Wien Hbf".to_string()];
        let mut cities = vec![vienna];
        apply_wikidata_enrichment(&mut cities, &snapshot());
        let aliases = &cities[0].aliases;
        assert_eq!(
            aliases
                .iter()
                .filter(|alias| alias.eq_ignore_ascii_case("vienna"))
                .count(),
            1
        );
        assert_eq!(&aliases[..2], ["VIENNA", "Wien Hbf"]);
        assert_eq!(cities[0].display_name, "Wien");
    }

    #[test]
    fn interest_formula_is_monotonic_deterministic_and_bounded() {
        let base = InterestInputs {
            sitelinks: Some(25),
            population: Some(20_000),
            station_count: 2,
            degree: 6,
            station_qualified_name: false,
        };
        let town = compute_interest_score(base);
        assert_eq!(town, compute_interest_score(base));
        assert_eq!(town, 6);

        let capital = compute_interest_score(InterestInputs {
            sitelinks: Some(230),
            population: Some(1_900_000),
            station_count: 12,
            degree: 40,
            ..base
        });
        assert_eq!(capital, 10);

        let village = compute_interest_score(InterestInputs {
            sitelinks: Some(8),
            population: Some(2_000),
            station_count: 1,
            degree: 2,
            ..base
        });
        assert_eq!(village, 3); // 1 + 9*0.277 = 3.49
        assert!(village < town && town < capital);

        // Unmatched cities span 1..=6 only.
        let unmatched_hub = compute_interest_score(InterestInputs {
            sitelinks: None,
            population: None,
            station_count: 12,
            degree: 40,
            ..base
        });
        assert_eq!(unmatched_hub, 4);
        assert_eq!(
            compute_interest_score(InterestInputs {
                sitelinks: None,
                population: Some(3_000_000),
                station_count: 12,
                degree: 40,
                ..base
            }),
            6
        );
        let isolated = compute_interest_score(InterestInputs {
            sitelinks: None,
            population: None,
            station_count: 0,
            degree: 0,
            ..base
        });
        assert_eq!(isolated, 1);

        // Station-shaped names are capped.
        assert_eq!(
            compute_interest_score(InterestInputs {
                station_qualified_name: true,
                ..InterestInputs {
                    sitelinks: Some(230),
                    population: Some(1_900_000),
                    station_count: 12,
                    degree: 40,
                    station_qualified_name: true,
                }
            }),
            2
        );
    }

    #[test]
    fn interest_scores_discriminate_across_a_dataset() {
        let mut cities = vec![
            city("wien-at-1", "Wien", "AT", 48.2085, 16.3721),
            city("hamlet-at-1", "Hamlet", "AT", 47.0, 15.0),
        ];
        cities[0].population = Some(1_900_000);
        cities[0].station_ids = (0..8)
            .map(|index| aetrain_domain::StationId::new(format!("st-{index}")).expect("id"))
            .collect();
        let mut sitelinks = SitelinksByCity::new();
        sitelinks.insert(cities[0].city_id.clone(), 230);
        apply_interest_scores(&mut cities, &[], &sitelinks);
        let wien = cities[0].interest_score.expect("score");
        let hamlet = cities[1].interest_score.expect("score");
        assert!(wien >= 8, "wien {wien}");
        assert_eq!(hamlet, 1);

        let mut counters = BTreeMap::new();
        insert_population_coverage_counters(&mut counters, &cities);
        assert_eq!(counters["city_total_count"], 2);
        assert_eq!(counters["city_population_known_count"], 1);
    }

    fn edge(from: &City, to: &City) -> aetrain_domain::TravelEdge {
        aetrain_domain::TravelEdge {
            from_city_id: from.city_id.clone(),
            to_city_id: to.city_id.clone(),
            duration_min: 10,
            service_kind: aetrain_domain::ServiceKind::Rail,
            service_class: aetrain_domain::ServiceClass::Regional,
            change_count_estimate: Some(0),
            itinerary: Default::default(),
            source_confidence: 100,
            provenance: vec!["test".to_string()],
        }
    }

    #[test]
    fn edge_less_spelling_of_a_served_settlement_is_a_duplicate() {
        let wien = city("wien-at", "Wien", "AT", 48.1850, 16.3760);
        let vienna = city("vienna-zz", "Vienna", "ZZ", 48.2000, 16.3500);
        let other = city("praha-cz", "Praha", "CZ", 50.1029, 14.4539);
        let cities = vec![wien.clone(), vienna.clone(), other.clone()];
        let duplicates =
            find_zero_edge_settlement_duplicates(&cities, &[edge(&wien, &other)], &snapshot());
        assert_eq!(
            duplicates,
            vec![ZeroEdgeSettlementDuplicate {
                city_id: vienna.city_id.clone(),
                into_city_id: wien.city_id.clone(),
                qid: "Q1741".to_string(),
            }]
        );
    }

    #[test]
    fn served_cities_and_district_names_never_fold() {
        let wien = city("wien-at", "Wien", "AT", 48.1850, 16.3760);
        let vienna = city("vienna-at", "Vienna", "AT", 48.2000, 16.3500);
        // Its stem proposes Vienna, but its own name is a station of it.
        let hbf = city("wien-hbf-at", "Wien Hbf", "AT", 48.1850, 16.3770);
        let other = city("praha-cz", "Praha", "CZ", 50.1029, 14.4539);
        let cities = vec![wien.clone(), vienna.clone(), hbf, other.clone()];
        // Both spellings carry traffic: two served cities are not folded here.
        let edges = vec![edge(&wien, &other), edge(&vienna, &other)];
        assert!(find_zero_edge_settlement_duplicates(&cities, &edges, &snapshot()).is_empty());
        // No served city of the settlement: nothing to fold into.
        assert!(find_zero_edge_settlement_duplicates(&cities, &[], &snapshot()).is_empty());
    }
}

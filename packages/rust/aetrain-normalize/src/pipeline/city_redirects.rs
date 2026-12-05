//! `city-id-redirects.json`: old city id -> current city id.
//!
//! City ids are persisted in shared URLs. When a run changes an id (a country
//! correction swaps the `cc` segment; a merge folds one city into another),
//! previously published links must keep working. The artifact is computed by
//! comparing the new city set against the previous production `cities.json`
//! and by recording this run's own id changes.

use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CityIdRedirectsArtifact {
    pub schema_version: u16,
    pub dataset_version: String,
    pub generated_at: String,
    pub redirects: BTreeMap<String, String>,
}

/// Fields of a previously published runtime `cities.json` row we need.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct PreviousCity {
    pub(super) city_id: String,
    #[serde(default)]
    pub(super) display_name: String,
    #[serde(default)]
    pub(super) wikidata_qid: Option<String>,
    #[serde(default)]
    pub(super) location: Option<PreviousLocation>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub(super) struct PreviousLocation {
    pub(super) lat: f64,
    pub(super) lon: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct CityIdRedirectStats {
    pub(super) previous_city_count: u64,
    pub(super) previous_missing_count: u64,
    pub(super) redirect_count: u64,
    pub(super) unmapped_previous_count: u64,
}

/// Radius within which a vanished id may be matched to a current city by name.
const REDIRECT_NAME_MATCH_RADIUS_METERS: f64 = 10_000.0;

/// Loads `<dir>/cities.json` of a previous runtime export.
pub(super) fn load_previous_runtime_cities(dir: &Path) -> Result<Vec<PreviousCity>> {
    let path = dir.join("cities.json");
    read_json::<Vec<PreviousCity>>(&path).with_context(|| {
        format!(
            "failed to load previous runtime cities from {}",
            path.display()
        )
    })
}

/// Builds the redirect map.
///
/// * `current` — final cities of this run.
/// * `city_id_remap` — every id this run folded or renamed (input id -> final).
/// * `own_id_changes` — ids this run renamed through geometric country
///   correction.
/// * `cross_feed_merges` — cities this run folded away through cross-feed
///   station/QID identity (ghost collapse). Emitted even without a previous
///   release, because the feed-level id may already be in a shared link.
/// * `previous` — previous production cities, when supplied. Without it only
///   `own_id_changes` is emitted.
///
/// A redirect is only emitted when the target exists in `current` and the
/// source does not (a live id is never redirected).
pub(super) fn build_city_id_redirects(
    current: &[aetrain_domain::City],
    city_id_remap: &BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
    own_id_changes: &BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
    cross_feed_merges: &BTreeMap<aetrain_domain::CityId, aetrain_domain::CityId>,
    previous: Option<&[PreviousCity]>,
) -> (BTreeMap<String, String>, CityIdRedirectStats) {
    let current_ids = current
        .iter()
        .map(|city| city.city_id.as_str())
        .collect::<BTreeSet<_>>();
    let mut stats = CityIdRedirectStats::default();
    let mut redirects = BTreeMap::<String, String>::new();

    let resolve_final = |id: &aetrain_domain::CityId| -> Option<aetrain_domain::CityId> {
        let mut seen = BTreeSet::new();
        let mut current_id = id.clone();
        loop {
            if current_ids.contains(current_id.as_str()) {
                return Some(current_id);
            }
            if !seen.insert(current_id.clone()) {
                return None;
            }
            current_id = city_id_remap
                .get(&current_id)
                .or_else(|| own_id_changes.get(&current_id))
                .or_else(|| cross_feed_merges.get(&current_id))?
                .clone();
        }
    };

    let Some(previous) = previous else {
        for old_id in own_id_changes.keys().chain(cross_feed_merges.keys()) {
            if current_ids.contains(old_id.as_str()) {
                continue;
            }
            if let Some(target) = resolve_final(old_id) {
                redirects.insert(old_id.to_string(), target.to_string());
            }
        }
        stats.redirect_count = redirects.len() as u64;
        return (redirects, stats);
    };

    stats.previous_city_count = previous.len() as u64;
    let mut by_name = HashMap::<String, Vec<&aetrain_domain::City>>::new();
    let mut by_qid = HashMap::<&str, Vec<&aetrain_domain::City>>::new();
    for city in current {
        by_name
            .entry(city_identity_key(&city.display_name))
            .or_default()
            .push(city);
        if let Some(qid) = city.wikidata_qid.as_deref() {
            by_qid.entry(qid).or_default().push(city);
        }
    }

    for old in previous {
        if current_ids.contains(old.city_id.as_str()) {
            continue;
        }
        stats.previous_missing_count += 1;

        // 1. This run's own renames and merges.
        if let Ok(old_id) = aetrain_domain::CityId::new(old.city_id.clone())
            && let Some(target) = resolve_final(&old_id)
        {
            redirects.insert(old.city_id.clone(), target.to_string());
            continue;
        }

        let old_point = old
            .location
            .and_then(|location| aetrain_domain::GeoPoint::new(location.lat, location.lon).ok());
        let nearest = |candidates: &[&aetrain_domain::City]| {
            let old_point = old_point?;
            let mut scored = candidates
                .iter()
                .map(|city| (geo_distance_meters(city.location, old_point), *city))
                .filter(|(distance, _)| *distance <= REDIRECT_NAME_MATCH_RADIUS_METERS)
                .collect::<Vec<_>>();
            scored.sort_by(|left, right| left.0.total_cmp(&right.0));
            match scored.as_slice() {
                [(_, only)] => Some(only.city_id.clone()),
                // Ambiguous unless the nearest is clearly the nearest.
                [(first, best), (second, _), ..] if *second - *first > 1_000.0 => {
                    Some(best.city_id.clone())
                }
                _ => None,
            }
        };

        // 2. Same Wikidata QID.
        // 3. Same normalized name, close by.
        let target = old
            .wikidata_qid
            .as_deref()
            .and_then(|qid| by_qid.get(qid))
            .and_then(|candidates| match candidates.as_slice() {
                [only] => Some(only.city_id.clone()),
                many => nearest(many),
            })
            .or_else(|| {
                by_name
                    .get(&city_identity_key(&old.display_name))
                    .and_then(|candidates| nearest(candidates))
            });
        match target {
            Some(target) => {
                redirects.insert(old.city_id.clone(), target.to_string());
            }
            None => stats.unmapped_previous_count += 1,
        }
    }
    stats.redirect_count = redirects.len() as u64;
    (redirects, stats)
}

pub(super) fn insert_city_redirect_counters(
    counters: &mut BTreeMap<String, u64>,
    stats: &CityIdRedirectStats,
    previous_supplied: bool,
) {
    counters.insert("city_id_redirect_count".to_string(), stats.redirect_count);
    if previous_supplied {
        counters.insert(
            "city_id_redirect_previous_city_count".to_string(),
            stats.previous_city_count,
        );
        counters.insert(
            "city_id_redirect_previous_missing_count".to_string(),
            stats.previous_missing_count,
        );
        counters.insert(
            "city_id_redirect_unmapped_previous_count".to_string(),
            stats.unmapped_previous_count,
        );
    }
}

pub(super) fn write_city_id_redirects(
    dir: &Path,
    redirects: &BTreeMap<String, String>,
    dataset_version: &str,
    generated_at: &str,
) -> Result<()> {
    write_json_compact(
        &dir.join("city-id-redirects.json"),
        &CityIdRedirectsArtifact {
            schema_version: 1,
            dataset_version: dataset_version.to_string(),
            generated_at: generated_at.to_string(),
            redirects: redirects.clone(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_domain::{City, CityId, GeoPoint};

    fn id(value: &str) -> CityId {
        CityId::new(value).expect("valid id")
    }

    fn city(city_id: &str, name: &str, qid: Option<&str>, lat: f64, lon: f64) -> City {
        City {
            city_id: id(city_id),
            slug: name.to_lowercase(),
            display_name: name.to_string(),
            country_code: "CZ".to_string(),
            location: GeoPoint::new(lat, lon).expect("point"),
            wikidata_qid: qid.map(str::to_string),
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        }
    }

    fn previous(city_id: &str, name: &str, qid: Option<&str>, lat: f64, lon: f64) -> PreviousCity {
        PreviousCity {
            city_id: city_id.to_string(),
            display_name: name.to_string(),
            wikidata_qid: qid.map(str::to_string),
            location: Some(PreviousLocation { lat, lon }),
        }
    }

    #[test]
    fn without_previous_only_own_changes_are_emitted() {
        let current = vec![city("praha-cz-979d6318", "Praha", None, 50.1, 14.45)];
        let changes = BTreeMap::from([(id("praha-de-979d6318"), id("praha-cz-979d6318"))]);
        let (redirects, stats) =
            build_city_id_redirects(&current, &BTreeMap::new(), &changes, &BTreeMap::new(), None);
        assert_eq!(
            redirects,
            BTreeMap::from([(
                "praha-de-979d6318".to_string(),
                "praha-cz-979d6318".to_string()
            )])
        );
        assert_eq!(stats.redirect_count, 1);
    }

    #[test]
    fn previous_ids_resolve_through_own_changes_and_remap_chains() {
        let current = vec![
            city("praha-cz-979d6318", "Praha", None, 50.1, 14.45),
            city("brno-cz-1", "Brno", None, 49.19, 16.61),
        ];
        let changes = BTreeMap::from([(id("praha-de-979d6318"), id("praha-cz-979d6318"))]);
        // Earlier merge: a station-shaped city folded into Praha before the rename.
        let remap = BTreeMap::from([(id("praha-hl-n-de-1"), id("praha-cz-979d6318"))]);
        let prev = vec![
            previous("praha-de-979d6318", "Praha", None, 50.1, 14.45),
            previous("praha-hl-n-de-1", "Praha hl.n.", None, 50.08, 14.43),
            previous("brno-cz-1", "Brno", None, 49.19, 16.61),
        ];
        let (redirects, stats) =
            build_city_id_redirects(&current, &remap, &changes, &BTreeMap::new(), Some(&prev));
        assert_eq!(redirects.len(), 2);
        assert_eq!(redirects["praha-de-979d6318"], "praha-cz-979d6318");
        assert_eq!(redirects["praha-hl-n-de-1"], "praha-cz-979d6318");
        assert_eq!(stats.previous_city_count, 3);
        assert_eq!(stats.previous_missing_count, 2);
        assert_eq!(stats.unmapped_previous_count, 0);
    }

    #[test]
    fn heuristic_matches_by_qid_then_name_and_counts_the_rest() {
        let current = vec![
            city("wien-at-new", "Wien", Some("Q1741"), 48.2082, 16.3738),
            city("graz-at-new", "Graz", None, 47.07, 15.43),
        ];
        let prev = vec![
            // Same QID, different name and id.
            previous("vienna-at-old", "Vienna", Some("Q1741"), 48.21, 16.37),
            // Same name, 2 km away.
            previous("graz-at-old", "Graz", None, 47.08, 15.45),
            // Same name but 100 km away: not a match.
            previous("graz-de-old", "Graz", None, 48.0, 14.0),
            // Vanished entirely.
            previous("atlantis-de-old", "Atlantis", None, 40.0, 10.0),
        ];
        let (redirects, stats) = build_city_id_redirects(
            &current,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            Some(&prev),
        );
        assert_eq!(redirects["vienna-at-old"], "wien-at-new");
        assert_eq!(redirects["graz-at-old"], "graz-at-new");
        assert!(!redirects.contains_key("graz-de-old"));
        assert!(!redirects.contains_key("atlantis-de-old"));
        assert_eq!(stats.unmapped_previous_count, 2);
    }

    #[test]
    fn live_ids_are_never_redirected() {
        let current = vec![city("praha-de-1", "Praha", None, 50.1, 14.45)];
        let changes = BTreeMap::from([(id("praha-de-1"), id("praha-cz-1"))]);
        let (redirects, _) =
            build_city_id_redirects(&current, &BTreeMap::new(), &changes, &BTreeMap::new(), None);
        assert!(redirects.is_empty());
    }

    #[test]
    fn artifact_round_trips_as_json() {
        let dir = crate::test_util::unique_temp_path("aetrain-redirects-test");
        fs::create_dir_all(&dir).expect("dir");
        let redirects = BTreeMap::from([("a-de-1".to_string(), "a-cz-1".to_string())]);
        write_city_id_redirects(&dir, &redirects, "v1", "2026-01-01T00:00:00Z").expect("write");
        let artifact: CityIdRedirectsArtifact =
            read_json(&dir.join("city-id-redirects.json")).expect("read");
        assert_eq!(artifact.redirects, redirects);
        assert_eq!(artifact.schema_version, 1);
        let _ = fs::remove_dir_all(&dir);
    }
}

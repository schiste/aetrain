use super::*;

pub(super) fn route_like_parent_match_score(
    route_like_city: &aetrain_domain::City,
    parent_city: &aetrain_domain::City,
) -> Option<(u8, u8, std::cmp::Reverse<u32>, usize)> {
    if route_like_city.country_code != parent_city.country_code
        || route_like_candidate_record(parent_city).is_some()
        || is_station_qualified_city_name(&parent_city.display_name)
    {
        return None;
    }

    let distance_meters =
        geo_distance_meters(route_like_city.location, parent_city.location).round() as u32;
    if distance_meters > ROUTE_LIKE_PARENT_MAX_DISTANCE_METERS {
        return None;
    }

    let route_keys = route_like_parent_keys(&route_like_city.display_name);
    if route_keys.is_empty() {
        return None;
    }
    let mut parent_keys = parent_city_match_keys(parent_city);
    parent_keys.retain(|key| !key.is_empty());
    if !route_keys.iter().any(|key| parent_keys.contains(key)) {
        return None;
    }

    let authority_rank = if city_id_has_registry_qid(parent_city) {
        3
    } else if parent_city.wikidata_qid.is_some() {
        2
    } else {
        city_identity_quality(parent_city)
    };
    Some((
        authority_rank,
        parent_city.station_ids.len() as u8,
        std::cmp::Reverse(distance_meters),
        parent_city.aliases.len(),
    ))
}

pub(super) fn station_like_parent_match_score(
    child_city: &aetrain_domain::City,
    parent_city: &aetrain_domain::City,
    effective_country: &str,
    child_keys: &BTreeSet<String>,
    allow_nearby_fallback: bool,
    allow_prefixed_parent: bool,
) -> Option<(u8, u8, u8, std::cmp::Reverse<u32>, usize)> {
    let prefix_match = station_like_prefixed_parent_match(child_city, parent_city);
    let country_match = parent_city.country_code == effective_country
        || (prefix_match
            && is_weak_singleton_city(child_city)
            && is_authoritative_city(parent_city));
    if !country_match
        || is_station_qualified_city_name(&parent_city.display_name)
        || route_like_candidate_record(parent_city).is_some()
    {
        return None;
    }

    let distance_meters =
        geo_distance_meters(child_city.location, parent_city.location).round() as u32;
    if distance_meters > 10_000 {
        return None;
    }

    let parent_keys = parent_city_match_keys(parent_city);
    let key_match =
        !child_keys.is_empty() && child_keys.iter().any(|key| parent_keys.contains(key));
    let fallback_match = allow_nearby_fallback && distance_meters <= 7_500;
    if !(key_match || fallback_match || (allow_prefixed_parent && prefix_match)) {
        return None;
    }
    let match_rank = if key_match {
        3
    } else if prefix_match {
        2
    } else {
        1
    };

    let authority_rank = if city_id_has_registry_qid(parent_city) {
        4
    } else if parent_city.wikidata_qid.is_some() {
        3
    } else {
        city_identity_quality(parent_city)
    };
    Some((
        match_rank,
        authority_rank,
        parent_city.station_ids.len() as u8,
        std::cmp::Reverse(distance_meters),
        parent_city.aliases.len(),
    ))
}

pub(super) fn station_like_prefixed_parent_match(
    child_city: &aetrain_domain::City,
    parent_city: &aetrain_domain::City,
) -> bool {
    if !is_weak_singleton_city(child_city)
        || !is_authoritative_city(parent_city)
        || parent_city.station_ids.len() <= child_city.station_ids.len()
    {
        return false;
    }

    let child_key = normalize_name(&child_city.display_name);
    let parent_key = normalize_name(&parent_city.display_name);
    !parent_key.is_empty()
        && child_key != parent_key
        && child_key
            .strip_prefix(&parent_key)
            .is_some_and(|suffix| suffix.starts_with(' '))
}

pub(super) fn route_like_parent_keys(display_name: &str) -> BTreeSet<String> {
    let Some(base_name) = route_like_primary_parent_key(display_name) else {
        return BTreeSet::new();
    };
    let mut keys = BTreeSet::new();
    keys.insert(base_name.clone());
    let expanded = base_name
        .split_whitespace()
        .map(expand_abbreviated_place_token)
        .collect::<Vec<_>>()
        .join(" ");
    keys.insert(comparable_place_key(&expanded));
    keys.retain(|key| !key.is_empty());
    keys
}

pub(super) fn station_like_parent_keys(
    city: &aetrain_domain::City,
    station_records: Option<&[&crate::StationMappingRecord]>,
) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let mut names = vec![city.display_name.clone()];
    if let Some(records) = station_records {
        names.extend(
            records
                .iter()
                .map(|record| record.station_display_name.clone()),
        );
    }
    for name in names {
        let identity = city_identity_key(&name);
        if !identity.is_empty() {
            keys.insert(comparable_place_key(&identity));
            let expanded = identity
                .split_whitespace()
                .map(expand_abbreviated_place_token)
                .collect::<Vec<_>>()
                .join(" ");
            keys.insert(comparable_place_key(&expanded));
        }
    }
    keys.retain(|key| !key.is_empty());
    keys
}

pub(super) fn starts_with_urban_platform_label(display_name: &str) -> bool {
    let normalized = normalize_name(display_name);
    normalized.starts_with("s bahn ") || normalized.starts_with("u bahn ")
}

pub(super) fn route_like_primary_parent_key(display_name: &str) -> Option<String> {
    let normalized = normalize_name(display_name);
    let tokens = normalized.split_whitespace().collect::<Vec<_>>();
    if tokens.is_empty() {
        return None;
    }

    let marker_index = tokens
        .iter()
        .position(|token| {
            token.chars().any(|ch| ch.is_ascii_digit())
                || is_route_designator_token(token)
                || is_street_suffix_token(token)
        })
        .unwrap_or(tokens.len());
    let mut prefix = tokens[..marker_index].to_vec();
    while prefix
        .last()
        .is_some_and(|token| is_route_locality_token(token))
    {
        prefix.pop();
    }
    if prefix.is_empty() {
        return None;
    }
    Some(comparable_place_key(&prefix.join(" ")))
}

pub(super) fn infer_country_code_from_station_mappings(
    city: &aetrain_domain::City,
    station_mappings: &StationMappingReport,
) -> Option<String> {
    // UIC prefixes identify the operating network in these microstates.
    // They must not undo the geographic assignment during residual cleanup.
    if matches!(city.country_code.as_str(), "MC" | "LI") {
        return None;
    }
    let direct = infer_country_code_from_station_ids(&city.station_ids);
    if direct.is_some() {
        return direct;
    }

    let filtered_station_ids = station_mappings
        .records
        .iter()
        .filter(|record| record.city_id == city.city_id)
        .filter(|record| !is_bus_like_station_display_name(&record.station_display_name))
        .map(|record| record.station_id.clone())
        .collect::<Vec<_>>();
    if let Some(country_code) = infer_country_code_from_station_ids(&filtered_station_ids) {
        return Some(country_code);
    }

    let mut raw_prefixes = station_mappings
        .records
        .iter()
        .filter(|record| record.city_id == city.city_id)
        .filter_map(|record| infer_country_code_from_station_key(&record.station_key))
        .collect::<BTreeSet<_>>();
    if raw_prefixes.len() == 1 {
        return raw_prefixes.pop_first();
    }

    None
}

pub(super) fn is_bus_like_station_display_name(value: &str) -> bool {
    let normalized = normalize_name(value);
    normalized.contains("gare routiere")
        || normalized.contains("busbahnhof")
        || normalized.contains("busstation")
        || normalized.starts_with("bus ")
}

pub(super) fn infer_country_code_from_station_key(station_key: &str) -> Option<String> {
    let prefix = station_key.split(':').next()?;
    let normalized = prefix
        .strip_prefix('P')
        .unwrap_or(prefix)
        .to_ascii_lowercase();
    match normalized.as_str() {
        "de" => Some("DE".to_string()),
        "fr" => Some("FR".to_string()),
        "ch" => Some("CH".to_string()),
        "at" => Some("AT".to_string()),
        "be" => Some("BE".to_string()),
        "lu" => Some("LU".to_string()),
        "es" => Some("ES".to_string()),
        "it" => Some("IT".to_string()),
        _ => None,
    }
}

pub(super) fn parent_city_match_keys(city: &aetrain_domain::City) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let mut names = city.aliases.clone();
    names.push(city.display_name.clone());
    for name in names {
        keys.insert(comparable_place_key(&city_identity_key(&name)));
        keys.insert(comparable_place_key(&normalize_name(&name)));
    }
    keys.retain(|key| !key.is_empty());
    keys
}

pub(super) fn comparable_place_key(value: &str) -> String {
    normalize_name(value)
        .split_whitespace()
        .map(expand_abbreviated_place_token)
        .filter(|token| !is_place_connector_token(token))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn expand_abbreviated_place_token(token: &str) -> String {
    match token {
        "ka" => "karlsruhe".to_string(),
        "st" => "saint".to_string(),
        "ste" => "sainte".to_string(),
        _ => token.to_string(),
    }
}

pub(super) fn is_place_connector_token(token: &str) -> bool {
    matches!(
        token,
        "d" | "de" | "des" | "du" | "en" | "l" | "la" | "le" | "les" | "pres" | "sur" | "sous"
    )
}

pub(super) fn is_route_locality_token(token: &str) -> bool {
    matches!(
        token,
        "abri" | "bourg" | "carrefour" | "centre" | "cte" | "inter"
    )
}

pub(super) fn normalize_name(value: &str) -> String {
    deunicode(value)
        .to_lowercase()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn normalize_alias(value: &str) -> String {
    normalize_name(value)
}

pub(super) fn city_identity_key(value: &str) -> String {
    let normalized = normalize_name(value);
    // Eurostar names terminals where the domestic feeds name their cities.
    // These are exact terminal names. Never strip directional suffixes from
    // arbitrary towns. Aggregate merges still require geographic proximity.
    match normalized.as_str() {
        "st pancras international" | "london st pancras international" => return "london".into(),
        "paris nord" | "paris gare du nord" => return "paris".into(),
        "bruxelles midi" | "brussel zuid" => return "bruxelles".into(),
        "lille europe" => return "lille".into(),
        _ => {}
    }
    let mut tokens = normalized
        .split_whitespace()
        .map(str::to_string)
        .collect::<Vec<_>>();

    if let Some(index) = station_qualifier_start_index(&tokens) {
        if index > 0 {
            tokens.truncate(index);
        }
    } else {
        loop {
            let trimmed = if tokens.ends_with(&["gare".to_string(), "centrale".to_string()])
                || tokens.ends_with(&["gare".to_string(), "central".to_string()])
                || tokens.ends_with(&["central".to_string(), "station".to_string()])
            {
                Some(tokens.len() - 2)
            } else if tokens.last().is_some_and(|token| is_station_token(token)) {
                Some(tokens.len() - 1)
            } else {
                None
            };

            let Some(new_len) = trimmed else {
                break;
            };
            if new_len == 0 {
                break;
            }
            tokens.truncate(new_len);
        }
    }

    loop {
        let trimmed = if tokens.ends_with(&["arret".to_string(), "tcl".to_string()])
            || tokens.ends_with(&["rond".to_string(), "point".to_string()])
            || tokens.ends_with(&["la".to_string(), "poste".to_string()])
            || tokens.ends_with(&["route".to_string(), "nationale".to_string()])
            || tokens.ends_with(&["route".to_string(), "principale".to_string()])
        {
            Some(tokens.len() - 2)
        } else if tokens
            .last()
            .is_some_and(|token| is_locality_suffix_token(token))
        {
            Some(tokens.len() - 1)
        } else {
            None
        };

        let Some(new_len) = trimmed else {
            break;
        };
        if new_len == 0 {
            break;
        }
        tokens.truncate(new_len);
    }

    loop {
        let trimmed = if tokens.len() >= 2
            && tokens
                .last()
                .is_some_and(|token| is_street_suffix_token(token))
        {
            Some(tokens.len() - 2)
        } else if tokens.last().is_some_and(|token| {
            token.chars().any(|ch| ch.is_ascii_digit()) || is_route_designator_token(token)
        }) {
            Some(tokens.len() - 1)
        } else {
            None
        };

        let Some(new_len) = trimmed else {
            break;
        };
        if new_len == 0 {
            break;
        }
        tokens.truncate(new_len);
    }

    if tokens.is_empty() {
        normalized
    } else {
        tokens.join(" ")
    }
}

pub(super) fn is_station_qualified_city_name(value: &str) -> bool {
    let tokens = normalize_name(value)
        .split_whitespace()
        .map(str::to_string)
        .collect::<Vec<_>>();
    tokens.len() > 1 && station_qualifier_start_index(&tokens).is_some()
}

pub(super) fn station_qualifier_start_index(tokens: &[String]) -> Option<usize> {
    tokens
        .iter()
        .enumerate()
        .skip(1)
        .find_map(|(index, token)| {
            if !is_station_token(token) {
                return None;
            }
            if index > 0 && is_station_prefix_token(&tokens[index - 1]) {
                return Some(index - 1);
            }
            Some(index)
        })
}

pub(super) fn is_station_token(token: &str) -> bool {
    matches!(
        token,
        "aeroport"
            | "airport"
            | "bahn"
            | "bahnhof"
            | "bahnhst"
            | "bf"
            | "bhf"
            | "busbahnhof"
            | "busstation"
            | "centrale"
            | "gare"
            | "gareroutiere"
            | "halt"
            | "haltepunkt"
            | "hbf"
            | "hauptbahnhof"
            | "hb"
            | "routiere"
            | "stazione"
            | "station"
            | "tgv"
            | "zob"
    )
}

pub(super) fn is_station_prefix_token(token: &str) -> bool {
    matches!(token, "s" | "u")
}

pub(super) fn is_locality_suffix_token(token: &str) -> bool {
    matches!(
        token,
        "centre"
            | "mairie"
            | "eglise"
            | "pharmacie"
            | "lycee"
            | "village"
            | "cimetiere"
            | "stade"
            | "archives"
            | "charite"
            | "monument"
            | "poste"
            | "republique"
            | "hopital"
    )
}

pub(super) fn is_route_designator_token(token: &str) -> bool {
    matches!(token, "a" | "b" | "d" | "k" | "l" | "rd" | "rn")
}

pub(super) fn is_street_suffix_token(token: &str) -> bool {
    matches!(
        token,
        "allee" | "avenue" | "chaussee" | "road" | "route" | "rue" | "strasse"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{StationMappingRecord, StationMappingStrategy};
    use aetrain_domain::{City, CityId, StationId};

    #[test]
    fn eurostar_terminals_match_domestic_city_keys() {
        for (station, city) in [
            ("St-Pancras-International", "London"),
            ("London St Pancras International", "London"),
            ("Paris Nord", "Paris"),
            ("Bruxelles Midi", "Bruxelles"),
            ("Lille Europe", "Lille"),
        ] {
            assert_eq!(city_identity_key(station), city_identity_key(city));
        }
        assert_ne!(city_identity_key("St Pancras"), city_identity_key("London"));
    }

    #[test]
    fn infer_country_code_from_station_mappings_prefers_non_bus_station_evidence() {
        let city = City {
            city_id: CityId::new("perl-zz-66383162").expect("valid city id"),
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
        };
        let station_mappings = StationMappingReport {
            records: vec![
                StationMappingRecord {
                    station_key: "StopArea:OCE80251967".to_string(),
                    station_id: StationId::new("station-uic-80251967").expect("valid station id"),
                    city_id: city.city_id.clone(),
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
                    city_id: city.city_id.clone(),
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

        assert_eq!(
            infer_country_code_from_station_mappings(&city, &station_mappings).as_deref(),
            Some("DE")
        );
    }

    #[test]
    fn infer_country_code_from_station_mappings_can_use_station_key_prefix() {
        let city = City {
            city_id: CityId::new("s-bahn-unten-at-3bca6a1e").expect("valid city id"),
            slug: "s-bahn-unten".to_string(),
            display_name: "S Bahn Unten".to_string(),
            country_code: "AT".to_string(),
            location: crate::test_util::point(52.47606989, 13.36514378),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: vec![StationId::new("station-uic-900058101").expect("valid station id")],
            aliases: Vec::new(),
        };
        let station_mappings = StationMappingReport {
            records: vec![StationMappingRecord {
                station_key: "Pde:11000:900058101".to_string(),
                station_id: StationId::new("station-uic-900058101").expect("valid station id"),
                city_id: city.city_id.clone(),
                city_cluster_key: "gtfs-basic-at-s-bahn-unten-0".to_string(),
                station_display_name: "S-Bahn unten".to_string(),
                mapping_strategy: StationMappingStrategy::GtfsStemCluster,
                confidence: 60,
                matched_reference_id: None,
                matched_reference_name: None,
                override_id: None,
                source_refs: Vec::new(),
            }],
        };

        assert_eq!(
            infer_country_code_from_station_mappings(&city, &station_mappings).as_deref(),
            Some("DE")
        );
    }
}

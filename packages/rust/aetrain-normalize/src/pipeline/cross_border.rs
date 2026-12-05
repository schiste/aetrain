//! Cross-border connectivity report and the expected-corridor quality gate.
//!
//! A national feed only describes its own side of a border, so a missing
//! cross-border edge usually means a station or city was not unified across
//! feeds (see `station_identity.rs`). The report counts edges per country pair
//! and flags expected corridors that have no edge although both countries are
//! in the dataset.

use super::*;
use crate::CrossBorderGateMode;

/// Corridors every Europe-scale build is expected to connect. Targets add to
/// this list through `expected_cross_border_corridors` in the manifest.
pub(super) const DEFAULT_EXPECTED_CROSS_BORDER_CORRIDORS: &[&str] = &[
    "FR-ES", "FR-CH", "FR-DE", "FR-BE", "FR-IT", "DE-AT", "DE-CH", "DE-NL", "DE-DK", "AT-IT",
    "CH-IT", "NO-SE", "SE-DK",
];

fn corridor_key(left: &str, right: &str) -> (String, String) {
    let (left, right) = (left.to_ascii_uppercase(), right.to_ascii_uppercase());
    if left <= right {
        (left, right)
    } else {
        (right, left)
    }
}

fn parse_corridor(value: &str) -> Option<(String, String)> {
    let (left, right) = value.split_once('-')?;
    let valid = |code: &str| code.len() == 2 && code.chars().all(|ch| ch.is_ascii_alphabetic());
    (valid(left) && valid(right) && !left.eq_ignore_ascii_case(right))
        .then(|| corridor_key(left, right))
}

fn find_root(parent: &mut [usize], node: usize) -> usize {
    let mut root = node;
    while parent[root] != root {
        root = parent[root];
    }
    let mut current = node;
    while parent[current] != root {
        let next = parent[current];
        parent[current] = root;
        current = next;
    }
    root
}

pub(super) fn build_cross_border_report(
    cities: &[aetrain_domain::City],
    edges: &[aetrain_domain::TravelEdge],
    extra_expected_corridors: &[String],
) -> PipelineCrossBorderReport {
    let positions = cities
        .iter()
        .enumerate()
        .map(|(position, city)| (&city.city_id, position))
        .collect::<BTreeMap<_, _>>();
    let present_countries = cities
        .iter()
        .map(|city| city.country_code.to_ascii_uppercase())
        .collect::<BTreeSet<_>>();

    let mut expected = BTreeSet::<(String, String)>::new();
    let mut ignored = Vec::new();
    for value in DEFAULT_EXPECTED_CROSS_BORDER_CORRIDORS
        .iter()
        .copied()
        .chain(extra_expected_corridors.iter().map(String::as_str))
    {
        match parse_corridor(value) {
            Some(key) => {
                expected.insert(key);
            }
            None => ignored.push(value.to_string()),
        }
    }
    ignored.sort();
    ignored.dedup();

    let mut parent = (0..cities.len()).collect::<Vec<_>>();
    let mut edge_count = BTreeMap::<(String, String), u64>::new();
    let mut city_pairs = BTreeMap::<(String, String), BTreeSet<(usize, usize)>>::new();
    let mut cross_border_edge_count = 0u64;
    let mut resolved_edge_count = 0u64;
    for edge in edges {
        let (Some(&from), Some(&to)) = (
            positions.get(&edge.from_city_id),
            positions.get(&edge.to_city_id),
        ) else {
            continue;
        };
        resolved_edge_count += 1;
        let (from_root, to_root) = (find_root(&mut parent, from), find_root(&mut parent, to));
        if from_root != to_root {
            parent[from_root.max(to_root)] = from_root.min(to_root);
        }
        let (from_country, to_country) = (&cities[from].country_code, &cities[to].country_code);
        if from_country.eq_ignore_ascii_case(to_country) {
            continue;
        }
        cross_border_edge_count += 1;
        let key = corridor_key(from_country, to_country);
        *edge_count.entry(key.clone()).or_default() += 1;
        city_pairs
            .entry(key)
            .or_default()
            .insert((from.min(to), from.max(to)));
    }

    let mut countries_by_component = BTreeMap::<usize, BTreeSet<String>>::new();
    for (position, city) in cities.iter().enumerate() {
        let root = find_root(&mut parent, position);
        countries_by_component
            .entry(root)
            .or_default()
            .insert(city.country_code.to_ascii_uppercase());
    }
    let connected_in_graph = |left: &str, right: &str| {
        countries_by_component
            .values()
            .any(|countries| countries.contains(left) && countries.contains(right))
    };

    let mut keys = expected.clone();
    keys.extend(edge_count.keys().cloned());
    let mut corridors = Vec::new();
    for key in keys {
        let edges_here = edge_count.get(&key).copied().unwrap_or(0);
        let is_expected = expected.contains(&key);
        let both_present = present_countries.contains(&key.0) && present_countries.contains(&key.1);
        let status = if edges_here > 0 {
            "connected"
        } else if !both_present {
            "skipped_country_absent"
        } else {
            "missing"
        };
        corridors.push(PipelineCrossBorderCorridorRecord {
            country_a: key.0.clone(),
            country_b: key.1.clone(),
            edge_count: edges_here,
            city_pair_count: city_pairs.get(&key).map_or(0, |pairs| pairs.len() as u64),
            expected: is_expected,
            both_countries_present: both_present,
            connected_directly: edges_here > 0,
            connected_via_graph: both_present && connected_in_graph(&key.0, &key.1),
            status: status.to_string(),
        });
    }
    let expected_missing_count = corridors
        .iter()
        .filter(|record| record.expected && record.status == "missing")
        .count() as u64;
    let expected_checked_count = corridors
        .iter()
        .filter(|record| record.expected && record.both_countries_present)
        .count() as u64;

    PipelineCrossBorderReport {
        total_edge_count: resolved_edge_count,
        cross_border_edge_count,
        cross_border_edge_share_permille: if resolved_edge_count == 0 {
            0
        } else {
            (cross_border_edge_count * 1000 / resolved_edge_count) as u32
        },
        present_country_count: present_countries.len() as u64,
        expected_corridor_checked_count: expected_checked_count,
        expected_corridor_missing_count: expected_missing_count,
        ignored_expected_corridors: ignored,
        corridors,
    }
}

/// `warn` or `fail` (per target) when an expected corridor has zero edges
/// while both of its countries are present. `None` when the gate is off.
pub(super) fn cross_border_gate_result(
    report: &PipelineCrossBorderReport,
    mode: CrossBorderGateMode,
) -> Option<PipelineQualityGateResult> {
    if mode == CrossBorderGateMode::Off {
        return None;
    }
    let actual = report.expected_corridor_missing_count;
    Some(PipelineQualityGateResult {
        gate_id: "cross_border_expected_corridor_zero_edge_count_zero".to_string(),
        metric: "cross_border_expected_corridor_zero_edge_count".to_string(),
        actual,
        target: "== 0".to_string(),
        status: match (actual, mode) {
            (0, _) => "pass",
            (_, CrossBorderGateMode::Fail) => "fail",
            _ => "warn",
        }
        .to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::test_support::test_edge;
    use aetrain_domain::{City, CityId, GeoPoint};

    fn city(id: &str, country: &str) -> City {
        City {
            city_id: CityId::new(id).expect("city id"),
            slug: id.to_string(),
            display_name: id.to_string(),
            country_code: country.to_string(),
            location: GeoPoint::new(47.0, 8.0).expect("point"),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        }
    }

    #[test]
    fn counts_cross_border_edges_and_flags_missing_expected_corridors() {
        let cities = vec![
            city("paris-fr", "FR"),
            city("lyon-fr", "FR"),
            city("basel-ch", "CH"),
            city("madrid-es", "ES"),
            city("berlin-de", "DE"),
        ];
        let edges = vec![
            test_edge("paris-fr", "lyon-fr"),
            test_edge("lyon-fr", "basel-ch"),
            test_edge("basel-ch", "lyon-fr"),
        ];
        let report = build_cross_border_report(&cities, &edges, &[]);
        assert_eq!(report.total_edge_count, 3);
        assert_eq!(report.cross_border_edge_count, 2);
        assert_eq!(report.cross_border_edge_share_permille, 666);
        let fr_ch = report
            .corridors
            .iter()
            .find(|record| record.country_a == "CH" && record.country_b == "FR")
            .expect("CH-FR corridor");
        assert_eq!(fr_ch.edge_count, 2);
        assert_eq!(fr_ch.city_pair_count, 1);
        assert_eq!(fr_ch.status, "connected");
        // FR and ES are both present but nothing links them.
        let fr_es = report
            .corridors
            .iter()
            .find(|record| record.country_a == "ES" && record.country_b == "FR")
            .expect("ES-FR corridor");
        assert_eq!(fr_es.status, "missing");
        assert!(!fr_es.connected_via_graph);
        // AT-DE is skipped: Austria is not in the dataset.
        let de_at = report
            .corridors
            .iter()
            .find(|record| record.country_a == "AT" && record.country_b == "DE")
            .expect("AT-DE corridor");
        assert_eq!(de_at.status, "skipped_country_absent");
        // Present-but-unconnected expected corridors: FR-ES, FR-DE and DE-CH
        // (FR-CH is connected; the rest involve an absent country).
        assert_eq!(report.expected_corridor_missing_count, 3);
        let gate = cross_border_gate_result(&report, CrossBorderGateMode::Fail).expect("gate");
        assert_eq!(gate.status, "fail");
        let warn = cross_border_gate_result(&report, CrossBorderGateMode::Warn).expect("gate");
        assert_eq!(warn.status, "warn");
        assert!(cross_border_gate_result(&report, CrossBorderGateMode::Off).is_none());
    }

    #[test]
    fn graph_connectivity_through_a_third_country_is_reported_separately() {
        let cities = vec![city("a-fr", "FR"), city("b-ch", "CH"), city("c-it", "IT")];
        let edges = vec![test_edge("a-fr", "b-ch"), test_edge("b-ch", "c-it")];
        let report =
            build_cross_border_report(&cities, &edges, &["fr-it".to_string(), "bogus".to_string()]);
        let fr_it = report
            .corridors
            .iter()
            .find(|record| record.country_a == "FR" && record.country_b == "IT")
            .expect("FR-IT corridor");
        assert!(!fr_it.connected_directly);
        assert!(fr_it.connected_via_graph);
        assert_eq!(fr_it.status, "missing");
        assert_eq!(report.ignored_expected_corridors, vec!["bogus".to_string()]);
    }

    #[test]
    fn passing_gate_when_all_present_corridors_have_edges() {
        let cities = vec![city("a-fr", "FR"), city("b-ch", "CH")];
        let report = build_cross_border_report(&cities, &[test_edge("a-fr", "b-ch")], &[]);
        assert_eq!(report.expected_corridor_missing_count, 0);
        let gate = cross_border_gate_result(&report, CrossBorderGateMode::Fail).expect("gate");
        assert_eq!(gate.status, "pass");
    }
}

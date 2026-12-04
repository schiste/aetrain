use std::collections::BTreeSet;

use crate::RegistryCanonicalBundle;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryPartition {
    pub country_code: String,
}

pub fn partition_bundle_by_country(
    bundle: &RegistryCanonicalBundle,
    country_code: &str,
) -> RegistryCanonicalBundle {
    let cities = bundle
        .cities
        .iter()
        .filter(|city| city.country_code.eq_ignore_ascii_case(country_code))
        .cloned()
        .collect::<Vec<_>>();
    let city_ids = cities
        .iter()
        .map(|city| city.city_id.clone())
        .collect::<BTreeSet<_>>();
    let memberships = bundle
        .memberships
        .iter()
        .filter(|membership| city_ids.contains(&membership.city_id))
        .cloned()
        .collect::<Vec<_>>();
    let station_ids = memberships
        .iter()
        .map(|membership| membership.station_id.clone())
        .collect::<BTreeSet<_>>();
    let stations = bundle
        .stations
        .iter()
        .filter(|station| station_ids.contains(&station.station_id))
        .cloned()
        .collect::<Vec<_>>();
    let name_variants = bundle
        .name_variants
        .iter()
        .filter(|variant| city_ids.contains(&variant.city_id))
        .cloned()
        .collect::<Vec<_>>();
    let city_facts = bundle
        .city_facts
        .iter()
        .filter(|facts| city_ids.contains(&facts.city_id))
        .cloned()
        .collect::<Vec<_>>();
    let city_signals = bundle
        .city_signals
        .iter()
        .filter(|signals| city_ids.contains(&signals.city_id))
        .cloned()
        .collect::<Vec<_>>();
    let city_authority_evidence = bundle
        .city_authority_evidence
        .iter()
        .filter(|evidence| city_ids.contains(&evidence.city_id))
        .cloned()
        .collect::<Vec<_>>();
    let membership_evidence = bundle
        .membership_evidence
        .iter()
        .filter(|evidence| {
            city_ids.contains(&evidence.city_id) && station_ids.contains(&evidence.station_id)
        })
        .cloned()
        .collect::<Vec<_>>();

    RegistryCanonicalBundle {
        meta: bundle.meta.clone(),
        cities,
        stations,
        memberships,
        name_variants,
        city_facts,
        city_signals,
        city_authority_evidence,
        membership_evidence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        RegistryCity, RegistryCityStationMembership, RegistryMeta, RegistryNameVariant,
        RegistryNameVariantKind, RegistryStation, RegistryStatus,
    };
    use aetrain_domain::{CityId, StationId};

    #[test]
    fn partition_filters_bundle_by_country() {
        let bundle = RegistryCanonicalBundle {
            meta: RegistryMeta {
                schema_version: 1,
                dataset_id: "aetrain-registry".to_string(),
                scope: "europe".to_string(),
                generated_at: "2026-05-09T00:00:00Z".to_string(),
            },
            cities: vec![
                RegistryCity {
                    city_id: CityId::new("paris-fr").expect("valid city id"),
                    slug: "paris".to_string(),
                    display_name: "Paris".to_string(),
                    country_code: "FR".to_string(),
                    identity_point: crate::test_util::point(0.0, 0.0),
                    map_anchor_point: crate::test_util::point(0.0, 0.0),
                    bbox: None,
                    wikidata_qid: None,
                    population: None,
                    status: RegistryStatus::Resolved,
                    external_refs: Vec::new(),
                },
                RegistryCity {
                    city_id: CityId::new("baden-ch").expect("valid city id"),
                    slug: "baden".to_string(),
                    display_name: "Baden".to_string(),
                    country_code: "CH".to_string(),
                    identity_point: crate::test_util::point(0.0, 0.0),
                    map_anchor_point: crate::test_util::point(0.0, 0.0),
                    bbox: None,
                    wikidata_qid: None,
                    population: None,
                    status: RegistryStatus::Resolved,
                    external_refs: Vec::new(),
                },
            ],
            stations: vec![
                RegistryStation {
                    station_id: StationId::new("station-paris").expect("valid station id"),
                    display_name: "Paris Gare de Lyon".to_string(),
                    country_code: "FR".to_string(),
                    location: crate::test_util::point(0.0, 0.0),
                    rail_anchor_location: None,
                    station_kind: aetrain_domain::StationKind::MainlineRail,
                    station_scope: aetrain_domain::StationScope::CustomerStation,
                    station_complex_id: None,
                    wikidata_qid: None,
                    uic_code: None,
                    aliases: Vec::new(),
                    operators: Vec::new(),
                    networks: Vec::new(),
                    prominence: None,
                    status: RegistryStatus::Resolved,
                    external_refs: Vec::new(),
                },
                RegistryStation {
                    station_id: StationId::new("station-baden").expect("valid station id"),
                    display_name: "Baden".to_string(),
                    country_code: "CH".to_string(),
                    location: crate::test_util::point(0.0, 0.0),
                    rail_anchor_location: None,
                    station_kind: aetrain_domain::StationKind::MainlineRail,
                    station_scope: aetrain_domain::StationScope::CustomerStation,
                    station_complex_id: None,
                    wikidata_qid: None,
                    uic_code: None,
                    aliases: Vec::new(),
                    operators: Vec::new(),
                    networks: Vec::new(),
                    prominence: None,
                    status: RegistryStatus::Resolved,
                    external_refs: Vec::new(),
                },
            ],
            memberships: vec![
                RegistryCityStationMembership {
                    city_id: CityId::new("paris-fr").expect("valid city id"),
                    station_id: StationId::new("station-paris").expect("valid station id"),
                    is_primary: true,
                },
                RegistryCityStationMembership {
                    city_id: CityId::new("baden-ch").expect("valid city id"),
                    station_id: StationId::new("station-baden").expect("valid station id"),
                    is_primary: true,
                },
            ],
            name_variants: vec![RegistryNameVariant {
                city_id: CityId::new("paris-fr").expect("valid city id"),
                value: "Paris Gare de Lyon".to_string(),
                kind: RegistryNameVariantKind::StationVariant,
                source: "osm".to_string(),
            }],
            city_facts: Vec::new(),
            city_signals: Vec::new(),
            city_authority_evidence: Vec::new(),
            membership_evidence: Vec::new(),
        };

        let fr = partition_bundle_by_country(&bundle, "FR");
        assert_eq!(fr.cities.len(), 1);
        assert_eq!(fr.stations.len(), 1);
        assert_eq!(fr.memberships.len(), 1);
        assert_eq!(fr.name_variants.len(), 1);
    }
}

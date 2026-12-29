//! Shared construction and output policies for registry builders.
use std::collections::BTreeMap;

use aetrain_domain::{CityId, GeoPoint};
use anyhow::{Result, anyhow};
use deunicode::deunicode;

use crate::{
    ExternalRecordRef, GeoBounds, NameRuleSet, RegistryAuthorityRole, RegistryBuildLayout,
    RegistryCanonicalBundle, RegistryCity, RegistryCityCollection, RegistryCityFacts,
    RegistryCityFactsCollection, RegistryCitySignals, RegistryCitySignalsCollection,
    RegistryCityStationMembership, RegistryMeta, RegistryNameVariantCollection, RegistryStation,
    RegistryStationCollection, RegistryStatus, RegistryTrustTier, WikidataCityObservation,
    apply_name_rules, write_json,
};

pub(super) fn registry_meta(dataset_id: &str, scope: &str, generated_at: &str) -> RegistryMeta {
    RegistryMeta {
        schema_version: 1,
        dataset_id: dataset_id.to_string(),
        scope: scope.to_string(),
        generated_at: generated_at.to_string(),
    }
}

pub(super) enum WikidataSource<'a> {
    Pilot,
    Slice(&'a str),
}

pub(super) fn wikidata_city(
    observation: &WikidataCityObservation,
    rules: &NameRuleSet,
    source: WikidataSource<'_>,
) -> Result<RegistryCity> {
    let (label, rule_source, source_id) = match source {
        WikidataSource::Pilot => ("pilot", "wikidata-pilot", "wikidata-pilot"),
        WikidataSource::Slice(id) => ("wikidata", "wikidata-slice", id),
    };
    let qid = &observation.qid;
    let country = observation
        .country_code
        .as_deref()
        .ok_or_else(|| anyhow!("{label} city {qid} is missing country_code"))?;
    let display_name =
        apply_name_rules(&observation.label, Some(country), Some(rule_source), rules)
            .ok_or_else(|| anyhow!("{label} city {qid} was rejected by name rules"))?;
    let location = observation
        .location
        .ok_or_else(|| anyhow!("{label} city {qid} is missing coordinates"))?;
    let slug = slugify(&display_name);
    let city_id = CityId::new(format!(
        "{slug}-{}-{}",
        country.to_ascii_lowercase(),
        qid.to_ascii_lowercase()
    ))?;
    let mut external_refs = vec![ExternalRecordRef {
        source_id: source_id.to_string(),
        external_id: qid.clone(),
        authority_role: Some(RegistryAuthorityRole::Enrichment),
        trust_tier: Some(RegistryTrustTier::LinkedOpenData),
    }];
    let bbox = match source {
        WikidataSource::Pilot => None,
        WikidataSource::Slice(_) => {
            external_refs.push(wikidata_url(qid));
            Some(bounding_box(location, &[]))
        }
    };
    Ok(RegistryCity {
        city_id,
        slug,
        display_name,
        country_code: country.to_string(),
        identity_point: location,
        map_anchor_point: location,
        bbox,
        wikidata_qid: Some(qid.clone()),
        population: observation.population.filter(|value| *value >= 20_000),
        status: RegistryStatus::Resolved,
        external_refs,
    })
}

pub(super) fn wikidata_url(qid: &str) -> ExternalRecordRef {
    ExternalRecordRef {
        source_id: "wikidata-entity-url".to_string(),
        external_id: format!("https://www.wikidata.org/wiki/{qid}"),
        authority_role: Some(RegistryAuthorityRole::Enrichment),
        trust_tier: Some(RegistryTrustTier::LinkedOpenData),
    }
}

pub(super) enum MapAnchor {
    Municipality,
    FirstStation,
}

/// Keep membership order for the pilot's first-station anchor. Counts include
/// every membership even when the station has no matching coordinate record.
pub(super) fn attach_stations(
    cities: &mut [RegistryCity],
    stations: &[RegistryStation],
    memberships: &[RegistryCityStationMembership],
    anchor: MapAnchor,
) -> BTreeMap<CityId, u32> {
    let stations_by_id = stations
        .iter()
        .map(|station| (&station.station_id, station))
        .collect::<BTreeMap<_, _>>();
    let mut counts = BTreeMap::new();
    let mut grouped = BTreeMap::<_, Vec<&RegistryStation>>::new();
    for membership in memberships {
        *counts.entry(membership.city_id.clone()).or_default() += 1;
        if let Some(&station) = stations_by_id.get(&membership.station_id) {
            grouped
                .entry(&membership.city_id)
                .or_default()
                .push(station);
        }
    }
    for city in cities {
        if let Some(linked) = grouped.get(&city.city_id) {
            if let (MapAnchor::FirstStation, Some(first)) = (&anchor, linked.first()) {
                city.map_anchor_point = first.location;
            }
            city.bbox = Some(bounding_box(city.identity_point, linked));
        }
    }
    counts
}

pub(super) fn city_layers(
    cities: &[RegistryCity],
    station_count: impl Fn(&CityId) -> Option<u32>,
) -> (Vec<RegistryCityFacts>, Vec<RegistryCitySignals>) {
    cities
        .iter()
        .map(|city| {
            let facts = RegistryCityFacts {
                city_id: city.city_id.clone(),
                station_count: station_count(&city.city_id),
                museum_count: None,
                unesco_site_count: None,
                protected_area_distance_km: None,
                coastline_distance_km: None,
                source_refs: city.external_refs.clone(),
            };
            let signals = RegistryCitySignals {
                city_id: city.city_id.clone(),
                nature_interest_score: None,
                historical_interest_score: None,
                museum_interest_score: None,
                scenic_score: None,
                score_version: None,
                computed_at: None,
            };
            (facts, signals)
        })
        .unzip()
}

pub(super) fn write_collections(
    layout: &RegistryBuildLayout,
    bundle: &RegistryCanonicalBundle,
) -> Result<()> {
    let meta = &bundle.meta;
    write_json(
        &layout.canonical_dir.join("cities.json"),
        &RegistryCityCollection {
            meta: meta.clone(),
            cities: bundle.cities.clone(),
        },
    )?;
    write_json(
        &layout.canonical_dir.join("stations.json"),
        &RegistryStationCollection {
            meta: meta.clone(),
            stations: bundle.stations.clone(),
        },
    )?;
    write_json(
        &layout.canonical_dir.join("memberships.json"),
        &bundle.memberships,
    )?;
    write_json(
        &layout.canonical_dir.join("name-variants.json"),
        &RegistryNameVariantCollection {
            meta: meta.clone(),
            variants: bundle.name_variants.clone(),
        },
    )?;
    write_json(
        &layout.canonical_dir.join("facts.json"),
        &RegistryCityFactsCollection {
            meta: meta.clone(),
            facts: bundle.city_facts.clone(),
        },
    )?;
    write_json(
        &layout.canonical_dir.join("signals.json"),
        &RegistryCitySignalsCollection {
            meta: meta.clone(),
            signals: bundle.city_signals.clone(),
        },
    )
}

pub(super) fn slugify(value: &str) -> String {
    let ascii = deunicode(value);
    let mut slug = String::with_capacity(ascii.len());
    let mut last_was_dash = false;
    for ch in ascii.chars() {
        let normalized = if ch.is_ascii_alphanumeric() {
            last_was_dash = false;
            Some(ch.to_ascii_lowercase())
        } else if !last_was_dash {
            last_was_dash = true;
            Some('-')
        } else {
            None
        };
        if let Some(ch) = normalized {
            slug.push(ch);
        }
    }
    slug.trim_matches('-').to_string()
}

pub(super) fn bounding_box(identity_point: GeoPoint, stations: &[&RegistryStation]) -> GeoBounds {
    let mut min_lat = identity_point.lat();
    let mut min_lon = identity_point.lon();
    let mut max_lat = identity_point.lat();
    let mut max_lon = identity_point.lon();
    for station in stations {
        min_lat = min_lat.min(station.location.lat());
        min_lon = min_lon.min(station.location.lon());
        max_lat = max_lat.max(station.location.lat());
        max_lon = max_lon.max(station.location.lon());
    }
    GeoBounds {
        min_lat,
        min_lon,
        max_lat,
        max_lon,
    }
}

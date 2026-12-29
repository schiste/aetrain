use std::{collections::BTreeMap, path::Path};

use crate::{
    NameRuleSet, OsmStationObservation, RegistryAuditFinding, RegistryAuditFindingKind,
    RegistryAuditSeverity, RegistryBuildLayout, RegistryCanonicalBundle,
    RegistryCityStationMembership, RegistryNameVariant, RegistryNameVariantKind, RegistryStation,
    RegistryStatus, WikidataCityObservation, apply_name_rules,
    city_build::{
        MapAnchor, WikidataSource, attach_stations, city_layers, registry_meta, slugify,
        wikidata_city, write_collections,
    },
    read_json_lines, write_json, write_json_lines,
};
use aetrain_domain::{CityId, StationId};
use anyhow::{Context, Result, anyhow};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PilotBuildSummary {
    pub city_count: usize,
    pub station_count: usize,
    pub membership_count: usize,
    pub audit_count: usize,
}

pub fn build_pilot_registry(
    dataset_id: &str,
    scope: &str,
    generated_at: &str,
    wikidata_input_path: &Path,
    osm_input_path: &Path,
    rules_path: &Path,
    output_root: &Path,
) -> Result<PilotBuildSummary> {
    let layout = RegistryBuildLayout::under(output_root);
    layout.ensure()?;

    let wikidata_cities = read_json_lines::<WikidataCityObservation>(wikidata_input_path)
        .with_context(|| {
            format!(
                "failed to load pilot wikidata observations from {}",
                wikidata_input_path.display()
            )
        })?;
    let osm_stations =
        read_json_lines::<OsmStationObservation>(osm_input_path).with_context(|| {
            format!(
                "failed to load pilot osm observations from {}",
                osm_input_path.display()
            )
        })?;
    let rules = NameRuleSet::load(rules_path)
        .with_context(|| format!("failed to load pilot rules from {}", rules_path.display()))?;

    let meta = registry_meta(dataset_id, scope, generated_at);

    let mut cities = Vec::new();
    let mut city_lookup = BTreeMap::<(String, String), CityId>::new();
    for observation in &wikidata_cities {
        let city = wikidata_city(observation, &rules, WikidataSource::Pilot)?;
        city_lookup.insert(
            (
                city.display_name.to_ascii_lowercase(),
                city.country_code.to_ascii_uppercase(),
            ),
            city.city_id.clone(),
        );
        cities.push(city);
    }

    let mut stations = Vec::new();
    let mut memberships = Vec::new();
    let mut variants = Vec::new();
    let mut findings = Vec::new();

    for observation in &osm_stations {
        let country_code = observation.country_code.clone().ok_or_else(|| {
            anyhow!(
                "pilot station {} is missing country_code",
                observation.object_id
            )
        })?;
        let display_name = observation
            .display_name
            .clone()
            .unwrap_or_else(|| observation.name.clone());
        let station_id = StationId::new(format!(
            "osm-{}-{}",
            slugify(observation.object_id.as_str()),
            slugify(display_name.as_str())
        ))?;
        stations.push(RegistryStation {
            station_id: station_id.clone(),
            display_name: display_name.clone(),
            country_code: country_code.clone(),
            location: observation.location,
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
        });

        let city_hint = observation
            .city_hint
            .as_deref()
            .unwrap_or(display_name.as_str());
        let cleaned_hint = apply_name_rules(
            city_hint,
            Some(country_code.as_str()),
            Some("osm-pilot"),
            &rules,
        )
        .unwrap_or_else(|| city_hint.to_string());

        if let Some(city_id) = city_lookup.get(&(
            cleaned_hint.to_ascii_lowercase(),
            country_code.to_ascii_uppercase(),
        )) {
            memberships.push(RegistryCityStationMembership {
                city_id: city_id.clone(),
                station_id: station_id.clone(),
                is_primary: true,
            });
            variants.push(RegistryNameVariant {
                city_id: city_id.clone(),
                value: display_name,
                kind: RegistryNameVariantKind::StationVariant,
                source: "osm-pilot".to_string(),
            });
        } else {
            findings.push(RegistryAuditFinding {
                kind: RegistryAuditFindingKind::UnresolvedCity,
                severity: RegistryAuditSeverity::Warning,
                entity_ref: observation.object_id.clone(),
                message: format!(
                    "pilot station {} could not be matched to city hint {}",
                    observation.object_id, cleaned_hint
                ),
            });
        }
    }

    let counts = attach_stations(
        &mut cities,
        &stations,
        &memberships,
        MapAnchor::FirstStation,
    );
    // The pilot reports a measured zero for cities without a station.
    let (city_facts, city_signals) =
        city_layers(&cities, |id| Some(counts.get(id).copied().unwrap_or(0)));

    let bundle = RegistryCanonicalBundle {
        meta,
        cities,
        stations,
        memberships,
        name_variants: variants,
        city_facts,
        city_signals,
        city_authority_evidence: Vec::new(),
        membership_evidence: Vec::new(),
    };

    write_json_lines(
        &layout
            .observations_dir
            .join("wikidata-city-observations.jsonl"),
        &wikidata_cities,
    )?;
    write_json_lines(
        &layout
            .observations_dir
            .join("osm-station-observations.jsonl"),
        &osm_stations,
    )?;
    write_collections(&layout, &bundle)?;
    write_json(&layout.canonical_dir.join("bundle.json"), &bundle)?;
    write_json(&layout.audit_dir.join("findings.json"), &findings)?;

    Ok(PilotBuildSummary {
        city_count: bundle.cities.len(),
        station_count: bundle.stations.len(),
        membership_count: bundle.memberships.len(),
        audit_count: findings.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    fn temp_path(label: &str) -> PathBuf {
        crate::test_util::unique_temp_path(&format!("aetrain-registry-pilot-{label}"))
    }

    #[test]
    fn pilot_builder_emits_bundle_from_small_fixture() {
        let root = temp_path("build");
        fs::create_dir_all(&root).expect("temp root should exist");
        let wikidata_path = root.join("wikidata.jsonl");
        let osm_path = root.join("osm.jsonl");
        let rules_path = root.join("rules.toml");
        let output_root = root.join("out");

        write_json_lines(
            &wikidata_path,
            &[WikidataCityObservation {
                qid: "Q90".to_string(),
                label: "Paris".to_string(),
                aliases: vec!["City of Light".to_string()],
                country_code: Some("FR".to_string()),
                location: Some(crate::test_util::point(48.8566, 2.3522)),
                population: Some(2_145_906),
            }],
        )
        .expect("wikidata fixture should write");
        write_json_lines(
            &osm_path,
            &[OsmStationObservation {
                object_id: "node/1309031698".to_string(),
                name: "Gare de Lyon".to_string(),
                display_name: Some("Paris Gare de Lyon".to_string()),
                city_hint: Some("Paris".to_string()),
                country_code: Some("FR".to_string()),
                location: crate::test_util::point(48.8436635, 2.3744869),
                tags: vec![("railway".to_string(), "station".to_string())],
                relations: Vec::new(),
            }],
        )
        .expect("osm fixture should write");
        fs::write(
            &rules_path,
            "schema_version = 1\n\n[[rule]]\nid = 'drop-bus'\naction = 'reject_token'\nmatch_value = 'Bus'\n",
        )
        .expect("rules should write");

        let summary = build_pilot_registry(
            "aetrain-registry-pilot",
            "pilot",
            "2026-05-09T00:00:00Z",
            &wikidata_path,
            &osm_path,
            &rules_path,
            &output_root,
        )
        .expect("pilot build should succeed");

        assert_eq!(summary.city_count, 1);
        assert_eq!(summary.station_count, 1);
        assert_eq!(summary.membership_count, 1);
        assert_eq!(summary.audit_count, 0);
        assert!(output_root.join("canonical/bundle.json").exists());
        assert!(output_root.join("canonical/facts.json").exists());
        assert!(output_root.join("canonical/signals.json").exists());
    }
}

use std::path::Path;

use crate::{
    NameRuleSet, RegistryBuildLayout, RegistryCanonicalBundle, RegistryNameVariant,
    RegistryNameVariantKind, WikidataCityObservation,
    city_build::{WikidataSource, city_layers, registry_meta, wikidata_city, write_collections},
    read_json_lines, write_json, write_json_lines,
};
use anyhow::{Context, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikidataCitySliceSummary {
    pub city_count: usize,
    pub alias_count: usize,
}

pub fn build_wikidata_city_slice(
    dataset_id: &str,
    scope: &str,
    generated_at: &str,
    input_path: &Path,
    rules_path: &Path,
    output_root: &Path,
) -> Result<WikidataCitySliceSummary> {
    let layout = RegistryBuildLayout::under(output_root);
    layout.ensure()?;

    let observations =
        read_json_lines::<WikidataCityObservation>(input_path).with_context(|| {
            format!(
                "failed to load wikidata observations from {}",
                input_path.display()
            )
        })?;
    let rules = NameRuleSet::load(rules_path)
        .with_context(|| format!("failed to load name rules from {}", rules_path.display()))?;

    let meta = registry_meta(dataset_id, scope, generated_at);
    let source_id = format!("wikidata-slice-{}", scope);

    let mut cities = Vec::new();
    let mut variants = Vec::new();

    for observation in &observations {
        let city = wikidata_city(observation, &rules, WikidataSource::Slice(&source_id))?;
        for alias in &observation.aliases {
            variants.push(RegistryNameVariant {
                city_id: city.city_id.clone(),
                value: alias.clone(),
                kind: RegistryNameVariantKind::CanonicalAlias,
                source: source_id.clone(),
            });
        }

        cities.push(city);
    }

    let (city_facts, city_signals) = city_layers(&cities, |_| None);
    let bundle = RegistryCanonicalBundle {
        meta,
        cities,
        stations: Vec::new(),
        memberships: Vec::new(),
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
        &observations,
    )?;
    write_collections(&layout, &bundle)?;
    write_json(&layout.canonical_dir.join("bundle.json"), &bundle)?;
    write_json(
        &layout.audit_dir.join("findings.json"),
        &Vec::<crate::RegistryAuditFinding>::new(),
    )?;

    Ok(WikidataCitySliceSummary {
        city_count: bundle.cities.len(),
        alias_count: bundle.name_variants.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read_json;
    use std::fs;

    fn temp_path(label: &str) -> std::path::PathBuf {
        crate::test_util::unique_temp_path(&format!("aetrain-registry-slice-{label}"))
    }

    #[test]
    fn slice_builder_emits_city_only_bundle() {
        let workdir = temp_path("build");
        fs::create_dir_all(&workdir).expect("temp dir should create");
        let input = workdir.join("wikidata.jsonl");
        fs::write(
            &input,
            concat!(
                "{\"qid\":\"Q90\",\"label\":\"Paris\",\"aliases\":[\"Ville de Paris\"],\"country_code\":\"FR\",\"location\":{\"lat\":48.8566,\"lon\":2.3522},\"population\":2145906}\n",
                "{\"qid\":\"Q456\",\"label\":\"Lyon\",\"aliases\":[],\"country_code\":\"FR\",\"location\":{\"lat\":45.7640,\"lon\":4.8357},\"population\":522969}\n"
            ),
        )
        .expect("input should write");
        let rules = workdir.join("rules.toml");
        fs::write(&rules, "schema_version = 1\n").expect("rules should write");
        let out = workdir.join("out");

        let summary = build_wikidata_city_slice(
            "aetrain-registry-fr-test",
            "fr-test",
            "2026-05-10T00:00:00Z",
            &input,
            &rules,
            &out,
        )
        .expect("slice build should succeed");

        assert_eq!(summary.city_count, 2);
        assert_eq!(summary.alias_count, 1);
        let bundle: RegistryCanonicalBundle =
            read_json(&out.join("canonical/bundle.json")).expect("bundle should read");
        assert_eq!(bundle.cities.len(), 2);
        assert_eq!(bundle.stations.len(), 0);
        assert_eq!(bundle.memberships.len(), 0);
        assert_eq!(bundle.city_facts.len(), 2);
        assert_eq!(bundle.city_signals.len(), 2);
    }
}

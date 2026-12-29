use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
};

use aetrain_dataset::{
    AliasRecord, DatasetBundle, DatasetMeta, EdgeGeometryArtifact, EdgeGeometryRecord,
    EdgeGeometrySource, PolylinePointE5, RuntimeAliasIndex, RuntimeAliasRecord,
    RuntimeCountryRecord, RuntimeDatasetBundle, RuntimeDatasetMeta, RuntimeEdgeGeometryArtifact,
    RuntimeEdgeGeometryRecord, RuntimeGraph, RuntimePlaceLayerArtifact, RuntimePlaceRecord,
    RuntimePlaceRole, RuntimeStationArtifact, RuntimeStationRecord, ServicePatternArtifact,
    ServicePatternJourneyPairRecord, ServicePatternMode, ServicePatternRecord,
    ServicePatternStopRecord, SourceSnapshot,
};
use aetrain_domain::{City, GeoPoint, ServiceClass, ServiceKind};
use aetrain_registry::{
    RegistryCanonicalBundle, RegistryManifest, RegistrySourceCoverageReport, StationQualityRecord,
    audit_station_quality, build_registry_source_coverage_report, build_station_authority_artifact,
    build_station_complex_artifact, build_station_enrichment_artifact,
    build_station_rail_anchor_artifact,
};
use anyhow::{Context, Result, anyhow, bail};
use deunicode::deunicode;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use crate::{
    CorridorGeometryAuthorityDefinition, CountryGeometryAuthorityDefinition, DuplicateCityReport,
    FetchedSource, GeometryAuthorityLoader, GeometryAuthorityRegistry,
    GeometryAuthorityRoutePolicyAction, GeometryAuthorityStatus, GtfsBasicBuildInputs,
    ManualOverrideRegistry, NormalizationIssue, SourceKind, SourceManifest, StationMappingReport,
    TargetDefinition, bundle_from_basic_output, bundle_from_output,
    rail_geometry::{
        RailGeometryNetwork, RailNetworkArtifact, RailNetworkMerge, RailRouteTopologyDiagnostics,
    },
    sncf::{
        RailGeometryTier, RailGeometryTiers, SncfBuildInputs,
        build_gtfs_basic_dataset_with_rail_geometry_tiers,
        build_sncf_dataset_with_rail_geometry_tiers,
    },
};

mod adapters;
mod aggregate_authority;
mod aggregate_bundle;
mod aggregate_merge;
mod aggregate_reject;
mod artifacts;
mod authority;
mod authority_defects;
mod authority_gaps;
mod candidates;
mod chunked_export;
mod city_enrichment;
mod city_identity;
mod city_rail;
mod city_redirects;
mod cleanup;
mod close_nodes;
mod constants;
mod country_authority;
mod cross_border;
#[cfg(test)]
mod cross_feed_tests;
mod edge_stage;
mod export;
mod layout_export;
mod merge_records;
mod name_matching;
mod preview_tracks;
mod quality_report;
mod quarantine;
mod registry_overlay;
mod report_types;
mod route_geometry;
mod runtime_places;
mod service_graph;
mod station_identity;
#[cfg(test)]
mod test_support;
mod util;
mod web_export;

use self::adapters::*;
use self::aggregate_authority::*;
use self::aggregate_bundle::*;
use self::aggregate_merge::*;
use self::aggregate_reject::*;
pub use self::artifacts::*;
use self::authority::*;
use self::authority_defects::*;
use self::authority_gaps::*;
use self::candidates::*;
use self::chunked_export::*;
use self::city_enrichment::*;
use self::city_identity::*;
use self::city_rail::*;
use self::city_redirects::*;
use self::cleanup::*;
use self::close_nodes::*;
use self::constants::*;
use self::country_authority::*;
use self::cross_border::*;
pub use self::edge_stage::enrich_web_artifact_dir;
use self::edge_stage::*;
use self::export::*;
use self::layout_export::edge_geometry_source_name;
pub use self::layout_export::{
    DatasetLayoutSummary, LayoutOptions, build_dataset_layout, build_dataset_layout_with,
};
use self::merge_records::*;
use self::name_matching::*;
use self::quality_report::*;
use self::quarantine::*;
use self::registry_overlay::*;
pub use self::report_types::*;
use self::route_geometry::*;
use self::runtime_places::*;
use self::service_graph::*;
pub use self::station_identity::StationIdentityReport;
use self::station_identity::{
    MisplacedStationRepair, PlacedStation, SettlementNameIndex, StationIdRemap,
    StationIdentityOutcome, find_misplaced_feed_stations, residual_is_main_station_only,
    unify_stations,
};
use self::util::*;
use self::web_export::*;

pub trait PipelineAdapter {
    fn adapter_id(&self) -> &'static str;
    fn build(&self, request: AdapterBuildRequest<'_>) -> Result<AdapterBuildArtifacts>;
}

#[derive(Clone)]
pub struct AdapterBuildRequest<'a> {
    pub manifest: &'a SourceManifest,
    pub manifest_dir: &'a Path,
    pub target: &'a TargetDefinition,
    pub sources: Vec<&'a FetchedSource>,
    pub output_root: &'a Path,
    pub dataset_version: &'a str,
    pub generated_at: &'a str,
    pub source_snapshots: Vec<SourceSnapshot>,
    pub overrides: &'a ManualOverrideRegistry,
    /// Previous production runtime directory (its `cities.json`), used by
    /// aggregate targets to compute `city-id-redirects.json`.
    pub previous_runtime_dir: Option<&'a Path>,
}

/// Optional inputs of a pipeline build that are not part of the manifest.
#[derive(Clone, Debug, Default)]
pub struct PipelineBuildOptions {
    pub reuse_rail_network: Option<PathBuf>,
    pub preview_only: bool,
    /// Previous production runtime directory (e.g.
    /// `apps/web/public/data/production`). When set, aggregate targets
    /// compare their cities against `<dir>/cities.json` and publish
    /// `city-id-redirects.json` so persisted city ids keep resolving.
    pub previous_runtime_dir: Option<PathBuf>,
}

impl<'a> AdapterBuildRequest<'a> {
    pub fn source_by_kind(&self, kind: SourceKind) -> Result<&'a FetchedSource> {
        self.sources
            .iter()
            .copied()
            .find(|source| source.definition.kind == kind)
            .with_context(|| format!("target {} is missing a {:?} source", self.target.id, kind))
    }

    pub fn source_by_role(&self, role: &str) -> Result<&'a FetchedSource> {
        self.sources
            .iter()
            .copied()
            .find(|source| source.definition.role.as_deref() == Some(role))
            .with_context(|| format!("target {} is missing a {role} source", self.target.id))
    }

    pub fn source_by_role_or_kind(
        &self,
        role: &str,
        kind: SourceKind,
    ) -> Result<&'a FetchedSource> {
        self.source_by_role(role)
            .or_else(|_| self.source_by_kind(kind))
    }

    pub fn optional_source_by_role(&self, role: &str) -> Option<&'a FetchedSource> {
        self.sources
            .iter()
            .copied()
            .find(|source| source.definition.role.as_deref() == Some(role))
    }

    pub fn sources_by_role(&self, role: &str) -> Vec<&'a FetchedSource> {
        self.sources
            .iter()
            .copied()
            .filter(|source| source.definition.role.as_deref() == Some(role))
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdapterBuildArtifacts {
    pub canonical: DatasetBundle,
    pub edge_geometries: Option<EdgeGeometryArtifact>,
    pub services: ServicePatternArtifact,
    pub station_mappings: Option<StationMappingReport>,
    pub rejected_city_candidates: Option<crate::RejectedCityCandidateReport>,
    pub plain_name_fallback_gap_registry_candidates:
        Vec<PipelinePlainNameFallbackGapRegistryRecord>,
    pub quarantined_fallback_gap_cities: Vec<PipelineQuarantinedFallbackGapCityRecord>,
    pub quarantined_authoritative_zero_edge_cities:
        Vec<PipelineQuarantinedAuthoritativeZeroEdgeCityRecord>,
    pub quarantined_promoted_attachment_gap_cities:
        Vec<PipelineQuarantinedPromotedAttachmentGapCityRecord>,
    pub duplicates: DuplicateCityReport,
    pub issues: Vec<NormalizationIssue>,
    pub counters: BTreeMap<String, u64>,
    pub notes: Vec<String>,
    pub source_artifacts: Vec<PipelineSourceArtifact>,
    /// Old city id -> current city id; `None` for adapters that do not
    /// compute redirects (only aggregate targets do).
    #[serde(default)]
    pub city_id_redirects: Option<BTreeMap<String, String>>,
    /// Cross-feed station identity decisions (aggregate targets only).
    #[serde(default)]
    pub station_identity: Option<StationIdentityReport>,
}

#[allow(clippy::too_many_arguments)] // Public API consumed by aetrain-pipeline.
pub fn build_pipeline_target(
    manifest: &SourceManifest,
    manifest_dir: &Path,
    target: &TargetDefinition,
    fetched_sources: &[FetchedSource],
    overrides: &ManualOverrideRegistry,
    output_root: &Path,
    dataset_version: &str,
    generated_at: &str,
) -> Result<PipelineArtifactManifest> {
    build_pipeline_target_with_options(
        manifest,
        manifest_dir,
        target,
        fetched_sources,
        overrides,
        output_root,
        dataset_version,
        generated_at,
        &PipelineBuildOptions::default(),
    )
}

#[allow(clippy::too_many_arguments)] // Public API consumed by aetrain-pipeline.
pub fn build_pipeline_target_with_options(
    manifest: &SourceManifest,
    manifest_dir: &Path,
    target: &TargetDefinition,
    fetched_sources: &[FetchedSource],
    overrides: &ManualOverrideRegistry,
    output_root: &Path,
    dataset_version: &str,
    generated_at: &str,
    options: &PipelineBuildOptions,
) -> Result<PipelineArtifactManifest> {
    let source_map = fetched_sources
        .iter()
        .map(|source| (source.definition.id.clone(), source))
        .collect::<HashMap<_, _>>();
    let sources = target
        .source_ids
        .iter()
        .map(|source_id| {
            source_map.get(source_id).copied().with_context(|| {
                format!(
                    "target {} references missing source {}",
                    target.id, source_id
                )
            })
        })
        .collect::<Result<Vec<_>>>()?;

    let source_snapshots = sources
        .iter()
        .map(|source| SourceSnapshot {
            source_id: source.definition.id.clone(),
            fetched_at: source.fetched_at.clone(),
            version_hint: source
                .probe_version
                .clone()
                .or_else(|| source.etag.clone())
                .or_else(|| source.last_modified.clone()),
        })
        .collect::<Vec<_>>();

    let request = AdapterBuildRequest {
        manifest,
        manifest_dir,
        target,
        sources: sources.clone(),
        output_root,
        dataset_version,
        generated_at,
        source_snapshots: source_snapshots.clone(),
        overrides,
        previous_runtime_dir: options.previous_runtime_dir.as_deref(),
    };

    let adapter = adapter_for(&target.adapter)
        .with_context(|| format!("unsupported adapter {}", target.adapter))?;
    let mut artifacts = adapter.build(request)?;
    // Itinerary-grade edge attributes (class, night, direct, frequency,
    // operators) are derived after merging so they see every feed's patterns.
    let (edge_enrichment, _enrichment_stats) =
        enrich_build_artifacts(manifest_dir, &mut artifacts)?;
    let source_snapshots = artifacts.canonical.meta.source_snapshots.clone();
    export_pipeline_target(ExportPipelineTargetRequest {
        reuse_rail_network: options.reuse_rail_network.as_deref(),
        preview_only: options.preview_only,
        manifest,
        manifest_dir,
        target,
        artifacts: &artifacts,
        edge_enrichment: &edge_enrichment,
        sources: &sources,
        output_root,
        dataset_version,
        generated_at,
        source_snapshots,
    })
}

pub fn sync_web_debug_artifacts(
    artifact_manifest: &PipelineArtifactManifest,
    destination: &Path,
) -> Result<()> {
    let Some(source_dir) = artifact_manifest.outputs.web_debug_dir.as_ref() else {
        bail!(
            "target {} does not export runtime/web-debug artifacts",
            artifact_manifest.target_id
        );
    };

    let source_dir = PathBuf::from(source_dir);
    recreate_dir(destination)?;
    copy_dir_contents(&source_dir, destination)?;

    Ok(())
}

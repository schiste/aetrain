mod booking;
mod country;
mod credentials;
mod edge_enrichment;
mod fetch;
mod geo;
mod gtfs_calendar;
mod manifest;
mod osm_pbf;
mod pipeline;
mod rail_extracts;
mod rail_geometry;
mod service_rules;
mod sncf;
mod stable_id;
#[cfg(test)]
mod test_util;
mod url_encoding;
mod wikidata_snapshot;

pub use booking::{
    BookingProvider, BookingProviderExport, BookingProvidersArtifact, BookingQuery, BookingTable,
    render_booking_url,
};
pub use country::{
    BORDER_SLACK_M, CountryDecision, CountryIndex, CountryMatch, CountryMatchKind, CountryOutcome,
    DEFAULT_NEAREST_TOLERANCE_M,
};
pub use credentials::{
    DEFAULT_ENV_FILE, LicenceAcceptance, PipelineEnv, ResolvedAuth, SourceAuth, UnavailableSource,
    parse_env_file, redact, resolve_source_access, unavailable_sources,
};
pub use edge_enrichment::{
    EnrichmentOutput, EnrichmentStats, compact_edges_for_boot, enrich_edges, min_changes_between,
};
pub use fetch::{
    DEFAULT_LOCK_FILE, DEFAULT_MAX_DOWNLOAD_BYTES, FetchOptions, FetchStatus, FetchedSource,
    SourceLockEntry, SourceStateRecord, SourceStateRegistry, SourcesLock, fetch_sources,
    fetch_sources_with_options, load_source_state_registry, resolve_cached_sources,
    verify_against_lock, verify_cached_sources,
};
pub use manifest::{
    CorridorGeometryAuthorityDefinition, CountryGeometryAuthorityDefinition, CrossBorderGateMode,
    DirectoryListingStep, GeometryAuthorityLoader, GeometryAuthorityRegistry,
    GeometryAuthorityRoutePolicyAction, GeometryAuthorityRoutePolicyDefinition,
    GeometryAuthoritySourceDefinition, GeometryAuthorityStatus, IssueSeverity, ManualCityOverride,
    ManualOverrideRegistry, NormalizationIssue, SourceConverter, SourceDefinition, SourceKind,
    SourceManifest, SourceResolver, TargetDefinition,
};
pub use pipeline::{
    AdapterBuildArtifacts, AdapterBuildRequest, DatasetLayoutSummary, LayoutOptions,
    PipelineAdapter, PipelineArtifactManifest, PipelineAttributionFile, PipelineBuildOptions,
    PipelineBuildSummary, PipelineOutputPaths, PipelineSourceArtifact, StationIdentityReport,
    build_dataset_layout, build_dataset_layout_with, build_pipeline_target,
    build_pipeline_target_with_options, enrich_web_artifact_dir, sync_web_debug_artifacts,
};
pub use rail_extracts::{
    DEFAULT_DATA_PUBLIC_URL, RAIL_EXTRACTS_LOCK_FILE, RailExtract, RailExtractsLock,
    build_rail_extracts, is_upstream_map,
};
pub use service_rules::{ClassifyInput, ServiceRules, TransferConfig};
pub use sncf::{
    BasicGtfsBuildOutput, BasicGtfsBuildSummary, DEFAULT_DUPLICATE_DISTANCE_METERS,
    DuplicateCityCandidate, DuplicateCityReport, GtfsBasicBuildInputs, RejectedCityCandidateRecord,
    RejectedCityCandidateReport, RejectedCityCandidateResolution, SncfBuildOutput,
    SncfBuildSummary, StationMappingRecord, StationMappingReport, StationMappingStrategy,
    build_gtfs_basic_dataset, build_gtfs_basic_dataset_with_loaded_rail_geometry,
    build_gtfs_basic_dataset_with_rail_geometry, build_sncf_dataset, bundle_from_basic_output,
    bundle_from_output,
};
pub use wikidata_snapshot::{
    WIKIDATA_ADAPTER_ID, WIKIDATA_COUNTRY_QIDS, WIKIDATA_LANGUAGES, WikidataEntity,
    WikidataFetchOptions, WikidataSnapshot, fetch_wikidata_snapshot,
};

/// Cached files may already have been reclaimed. All other failures matter.
fn remove_cached_file(path: &std::path::Path) -> anyhow::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(anyhow::Error::new(error)
            .context(format!("failed to remove cache file {}", path.display()))),
    }
}

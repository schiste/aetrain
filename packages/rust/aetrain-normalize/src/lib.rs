mod booking;
mod edge_enrichment;
mod fetch;
mod geo;
mod gtfs_calendar;
mod manifest;
mod pipeline;
mod rail_geometry;
mod service_rules;
mod sncf;
mod stable_id;
#[cfg(test)]
mod test_util;

pub use booking::{
    BookingProvider, BookingProviderExport, BookingProvidersArtifact, BookingQuery, BookingTable,
    render_booking_url,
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
    CorridorGeometryAuthorityDefinition, CountryGeometryAuthorityDefinition, DirectoryListingStep,
    GeometryAuthorityLoader, GeometryAuthorityRegistry, GeometryAuthorityRoutePolicyAction,
    GeometryAuthorityRoutePolicyDefinition, GeometryAuthoritySourceDefinition,
    GeometryAuthorityStatus, IssueSeverity, ManualCityOverride, ManualOverrideRegistry,
    NormalizationIssue, SourceDefinition, SourceKind, SourceManifest, SourceResolver,
    TargetDefinition,
};
pub use pipeline::{
    AdapterBuildArtifacts, AdapterBuildRequest, PipelineAdapter, PipelineArtifactManifest,
    PipelineAttributionFile, PipelineBuildSummary, PipelineOutputPaths, PipelineSourceArtifact,
    build_pipeline_target, enrich_web_artifact_dir, sync_web_debug_artifacts,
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

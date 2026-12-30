use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::Path,
};

use aetrain_domain::{CityId, ServiceClass, SourceRef};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::credentials::{LicenceAcceptance, SourceAuth};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Gtfs,
    /// A NeTEx delivery (xml, zip, nested zips). Converted to a GTFS archive in the
    /// cache by `aetrain-netex` before the GTFS ingestion runs.
    Netex,
    Supplementary,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryListingStep {
    pub href_pattern: String,
    /// The pattern captures `(?P<year>\d{4})`, a timetable year. Among the
    /// matches, years that are not yet in effect (see
    /// `fetch::timetable_year_in_effect`) are skipped while any older year
    /// matches, so the feed moves to the next timetable year automatically a
    /// few weeks before the December timetable change, and not earlier.
    #[serde(default)]
    pub timetable_year: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SourceResolver {
    DirectoryListingCascade {
        index_url: String,
        #[serde(default)]
        steps: Vec<DirectoryListingStep>,
    },
    HtmlLatestMatch {
        page_url: String,
        href_pattern: String,
        /// Same as `DirectoryListingStep::timetable_year`.
        #[serde(default)]
        timetable_year: bool,
    },
    UdataLatestResource {
        dataset_api_url: String,
        #[serde(default)]
        format: Option<String>,
        #[serde(default)]
        title_pattern: Option<String>,
        #[serde(default)]
        url_pattern: Option<String>,
    },
    CkanLatestResource {
        package_show_url: String,
        #[serde(default)]
        format: Option<String>,
        #[serde(default)]
        name_pattern: Option<String>,
        #[serde(default)]
        url_pattern: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceDefinition {
    pub id: String,
    pub kind: SourceKind,
    pub country_code: String,
    pub adapter: String,
    pub url: String,
    #[serde(default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub version_probe_url: Option<String>,
    pub active: bool,
    #[serde(default)]
    pub resolver: Option<SourceResolver>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub include_service_classes: Vec<ServiceClass>,
    #[serde(default)]
    pub notes: Option<String>,
    /// Optional pinned SHA-256 (64 hex digits) of the downloaded file. When set, a
    /// mismatch after download is a hard error. Required for every active source
    /// when fetching in locked mode.
    #[serde(default)]
    pub sha256: Option<String>,
    /// ISO 3166-1 alpha-2 countries to query, for `adapter = "wikidata_sparql"`
    /// snapshot sources (one bounded, paged query series per country).
    #[serde(default)]
    pub sparql_country_codes: Vec<String>,
    /// Credentials supplied only via environment variables; see
    /// `credentials.rs`. Missing variables skip the source.
    #[serde(default)]
    pub auth: Option<SourceAuth>,
    /// Terms the operator must accept (via an environment variable) before the
    /// source is fetched.
    #[serde(default)]
    pub licence_acceptance: Option<LicenceAcceptance>,
    /// Environment variable holding the real download URL or `file://` path
    /// (for products with no stable public URL). `url` stays a documentation
    /// placeholder and `file_name` becomes mandatory.
    #[serde(default)]
    pub url_env: Option<String>,
    /// Extra https origins (`https://host[:port]`, no path or query) that may
    /// receive this source's `auth` credentials, besides the origin of `url`.
    /// Only for providers whose resolver legitimately points at a CDN host.
    #[serde(default)]
    pub credential_origins: Vec<String>,
    /// Extra static, non-secret request headers (e.g. `Accept-Encoding`).
    #[serde(default)]
    pub request_headers: BTreeMap<String, String>,
    /// Post-download conversion to GTFS for non-GTFS payloads.
    #[serde(default)]
    pub converter: Option<SourceConverter>,
    /// Whether to send a HEAD request to detect upstream changes. Set to
    /// `false` for quota-limited APIs: a cached copy is then reused until it is
    /// older than `refresh_after_hours` (never, when unset) or `--force`.
    #[serde(default = "default_true")]
    pub probe: bool,
    /// Maximum age of a cached copy of a `probe = false` source, in hours.
    #[serde(default)]
    pub refresh_after_hours: Option<u64>,
    /// For timetable feeds that publish rail-replacement road services as
    /// ordinary rail trips (no bus route_type, no distinguishing name): a hop
    /// whose two stations are connected by no operating railway in any of
    /// the target's rail geometry tiers (primary authority, the feed's own
    /// shape, fallback networks) is such a road service. It is kept in the
    /// service patterns as a replacement bus and never becomes a rail edge.
    /// Only set this for feeds where that practice has been verified.
    #[serde(default)]
    pub unroutable_hops_are_road_replacement: bool,
}

/// Converts a downloaded non-GTFS payload into a GTFS archive that the normal
/// `gtfs_basic` adapter ingests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SourceConverter {
    /// Great Britain timetable CIF (RSPS5046) to GTFS, with station
    /// coordinates from a NaPTAN access-node CSV at `stations_url`.
    CifGtfs { stations_url: String },
}

impl SourceDefinition {
    /// Parses and validates `credential_origins`: each must be an `https`
    /// origin with a host and no userinfo, path, query or fragment.
    pub fn validated_credential_origins(&self) -> Result<Vec<reqwest::Url>> {
        self.credential_origins
            .iter()
            .map(|raw| {
                let url = reqwest::Url::parse(raw).map_err(|_| {
                    anyhow!(
                        "source {} has an invalid credential_origins entry {raw:?}",
                        self.id
                    )
                })?;
                let bare = url.scheme() == "https"
                    && url.host_str().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && matches!(url.path(), "" | "/")
                    && url.query().is_none()
                    && url.fragment().is_none();
                if !bare {
                    bail!(
                        "source {} credential_origins entry {raw:?} must be an https origin \
                         (https://host[:port]) without userinfo, path, query or fragment",
                        self.id
                    );
                }
                Ok(url)
            })
            .collect()
    }

    pub fn is_stage_one_compatible(&self) -> bool {
        self.active
    }

    pub fn resolved_file_name(&self) -> String {
        self.resolved_file_name_for_url(&self.url)
    }

    pub fn resolved_file_name_for_url(&self, url: &str) -> String {
        self.file_name.clone().unwrap_or_else(|| {
            let without_query = url.split('?').next().unwrap_or(url);
            without_query
                .rsplit('/')
                .next()
                .filter(|segment| !segment.is_empty())
                .unwrap_or("source.bin")
                .to_string()
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetDefinition {
    pub id: String,
    pub adapter: String,
    #[serde(default)]
    pub source_ids: Vec<String>,
    #[serde(default)]
    pub input_target_ids: Vec<String>,
    #[serde(default = "default_true")]
    pub active: bool,
    #[serde(default = "default_true")]
    pub canonical_export: bool,
    #[serde(default = "default_true")]
    pub web_debug_export: bool,
    #[serde(default)]
    pub customer_facing_scope_only: bool,
    #[serde(default)]
    pub registry_overlay_path: Option<String>,
    #[serde(default)]
    pub registry_source_manifest_path: Option<String>,
    #[serde(default)]
    pub complete_registry_country_codes: Vec<String>,
    #[serde(default)]
    pub geometry_authority_registry_path: Option<String>,
    /// `rail_geometry` sources (also listed in `source_ids`) that form the
    /// second geometry tier: OpenStreetMap-derived networks consulted only when
    /// the primary authority and the feed's own shapes cannot produce a
    /// plausible railway path. The fallback network is the merge of the
    /// primary authority and these sources, so legs that leave the primary
    /// authority's footprint (cross-border legs, gaps in the authority) can
    /// still follow real track instead of a straight line.
    #[serde(default)]
    pub fallback_rail_geometry_source_ids: Vec<String>,
    /// `rail_geometry` sources (also listed in `source_ids`) carrying railway
    /// track that is in place but out of service in OpenStreetMap (closed
    /// for works or disused). They form the last geometry tier, merged with
    /// the primary authority, consulted only when no operating railway
    /// fits: timetables can run trains over a line before OpenStreetMap
    /// marks it reopened. With `unroutable_hops_are_road_replacement`, a hop
    /// drawn on this track is a train, not a road service.
    #[serde(default)]
    pub out_of_service_rail_geometry_source_ids: Vec<String>,
    /// How the expected-cross-border-corridor quality gate reacts when both
    /// countries of an expected corridor are present but no edge crosses it.
    #[serde(default)]
    pub cross_border_corridor_gate: CrossBorderGateMode,
    /// Corridors (`"FR-ES"`) added to the built-in expected corridor list.
    #[serde(default)]
    pub expected_cross_border_corridors: Vec<String>,
    #[serde(default)]
    pub notes: Option<String>,
}

/// Severity of the expected-cross-border-corridor gate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrossBorderGateMode {
    /// Do not emit the gate.
    Off,
    /// Emit a `warn` result; the build is not blocked (default).
    #[default]
    Warn,
    /// Emit a `fail` result.
    Fail,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceManifest {
    pub dataset_id: String,
    pub schema_version: u16,
    pub description: String,
    #[serde(default)]
    pub default_target_id: Option<String>,
    #[serde(rename = "source", default)]
    pub sources: Vec<SourceDefinition>,
    #[serde(rename = "target", default)]
    pub targets: Vec<TargetDefinition>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeometryAuthorityStatus {
    Planned,
    Ingested,
    TopologyClean,
    ProductionReady,
}

impl GeometryAuthorityStatus {
    pub fn is_promoted(&self) -> bool {
        matches!(self, Self::ProductionReady)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeometryAuthorityLoader {
    SncfRfnGeojson,
    GeofabrikRailwaysGpkg,
    /// Out-of-service track (`railway=construction|disused`) from a full
    /// Geofabrik `.osm.pbf` extract; only meaningful as an
    /// out-of-service rail geometry tier.
    GeofabrikOutOfServiceRailwaysPbf,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CountryGeometryAuthorityDefinition {
    pub country_code: String,
    #[serde(default)]
    pub source_id: Option<String>,
    #[serde(default)]
    pub source_ids: Vec<String>,
    #[serde(default)]
    pub loader: Option<GeometryAuthorityLoader>,
    pub status: GeometryAuthorityStatus,
    #[serde(default)]
    pub customer_facing: bool,
    #[serde(default)]
    pub max_promoted_station_attachment_gap_count: Option<u64>,
    #[serde(default)]
    pub max_promoted_topology_no_route_gap_count: Option<u64>,
    #[serde(default)]
    pub max_promoted_rejected_implausible_authority_detour_count: Option<u64>,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorridorGeometryAuthorityDefinition {
    pub corridor_id: String,
    pub from_country_code: String,
    pub to_country_code: String,
    #[serde(default)]
    pub source_id: Option<String>,
    #[serde(default)]
    pub loader: Option<GeometryAuthorityLoader>,
    pub status: GeometryAuthorityStatus,
    #[serde(default)]
    pub customer_facing: bool,
    #[serde(default)]
    pub allow_shape_fallback: bool,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeometryAuthoritySourceDefinition {
    pub source_id: String,
    pub loader: GeometryAuthorityLoader,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeometryAuthorityRoutePolicyAction {
    SuppressAuthorityUntilTopologyFixed,
    TightenAuthorityFootprint,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeometryAuthorityRoutePolicyDefinition {
    pub source_id: String,
    pub from_city_id: CityId,
    pub to_city_id: CityId,
    pub action: GeometryAuthorityRoutePolicyAction,
    #[serde(default)]
    pub max_snap_distance_m: Option<u32>,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeometryAuthorityRegistry {
    pub dataset_id: String,
    pub schema_version: u16,
    pub description: String,
    #[serde(rename = "source", default)]
    pub sources: Vec<GeometryAuthoritySourceDefinition>,
    #[serde(rename = "country", default)]
    pub countries: Vec<CountryGeometryAuthorityDefinition>,
    #[serde(rename = "corridor", default)]
    pub corridors: Vec<CorridorGeometryAuthorityDefinition>,
    #[serde(rename = "route_policy", default)]
    pub route_policies: Vec<GeometryAuthorityRoutePolicyDefinition>,
}

impl GeometryAuthorityRegistry {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read authority registry {}", path.display()))?;
        toml::from_str(&raw)
            .with_context(|| format!("failed to parse authority registry {}", path.display()))
    }

    pub fn country(&self, country_code: &str) -> Option<&CountryGeometryAuthorityDefinition> {
        self.countries
            .iter()
            .find(|entry| entry.country_code.eq_ignore_ascii_case(country_code))
    }

    pub fn corridor(
        &self,
        left_country_code: &str,
        right_country_code: &str,
    ) -> Option<&CorridorGeometryAuthorityDefinition> {
        self.corridors.iter().find(|entry| {
            (entry
                .from_country_code
                .eq_ignore_ascii_case(left_country_code)
                && entry
                    .to_country_code
                    .eq_ignore_ascii_case(right_country_code))
                || (entry
                    .from_country_code
                    .eq_ignore_ascii_case(right_country_code)
                    && entry
                        .to_country_code
                        .eq_ignore_ascii_case(left_country_code))
        })
    }

    pub fn route_policy(
        &self,
        source_id: &str,
        left_city_id: &CityId,
        right_city_id: &CityId,
    ) -> Option<&GeometryAuthorityRoutePolicyDefinition> {
        self.route_policies.iter().find(|entry| {
            entry.source_id == source_id
                && ((&entry.from_city_id == left_city_id && &entry.to_city_id == right_city_id)
                    || (&entry.from_city_id == right_city_id && &entry.to_city_id == left_city_id))
        })
    }
}

impl SourceManifest {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read manifest {}", path.display()))?;
        let manifest: Self = toml::from_str(&raw)
            .with_context(|| format!("failed to parse manifest {}", path.display()))?;
        for source in &manifest.sources {
            source
                .validated_credential_origins()
                .with_context(|| format!("invalid manifest {}", path.display()))?;
        }
        manifest
            .validate_fallback_rail_geometry_sources()
            .with_context(|| format!("invalid manifest {}", path.display()))?;
        Ok(manifest)
    }

    /// Every fallback geometry source must be one of the target's own sources
    /// and carry the `rail_geometry` role, so it is fetched and snapshotted
    /// like any other input and can never be mistaken for a schedule.
    pub fn validate_fallback_rail_geometry_sources(&self) -> Result<()> {
        for target in &self.targets {
            for source_id in target
                .fallback_rail_geometry_source_ids
                .iter()
                .chain(&target.out_of_service_rail_geometry_source_ids)
            {
                if target.fallback_rail_geometry_source_ids.contains(source_id)
                    && target
                        .out_of_service_rail_geometry_source_ids
                        .contains(source_id)
                {
                    bail!(
                        "target {} lists rail geometry source {} as both fallback and out-of-service",
                        target.id,
                        source_id
                    );
                }
                if !target.source_ids.contains(source_id) {
                    bail!(
                        "target {} lists fallback rail geometry source {} that is not in its source_ids",
                        target.id,
                        source_id
                    );
                }
                let role = self
                    .sources
                    .iter()
                    .find(|source| &source.id == source_id)
                    .with_context(|| {
                        format!(
                            "target {} references unknown fallback rail geometry source {}",
                            target.id, source_id
                        )
                    })?
                    .role
                    .as_deref();
                if role != Some("rail_geometry") {
                    bail!(
                        "target {} fallback rail geometry source {} must have role rail_geometry",
                        target.id,
                        source_id
                    );
                }
            }
        }
        Ok(())
    }

    pub fn active_sources(&self) -> Vec<&SourceDefinition> {
        self.sources
            .iter()
            .filter(|source| source.is_stage_one_compatible())
            .collect()
    }

    pub fn active_targets(&self) -> Vec<&TargetDefinition> {
        self.targets.iter().filter(|target| target.active).collect()
    }

    pub fn target(&self, target_id: &str) -> Option<&TargetDefinition> {
        self.targets.iter().find(|target| target.id == target_id)
    }

    pub fn resolve_targets<'a>(
        &'a self,
        requested_ids: &[String],
    ) -> Result<Vec<&'a TargetDefinition>> {
        if requested_ids.is_empty() {
            if let Some(default_target_id) = &self.default_target_id {
                let target = self.target(default_target_id).with_context(|| {
                    format!("default_target_id {default_target_id} not found in manifest")
                })?;
                if !target.active {
                    bail!("default target {} is not active", target.id);
                }
                return Ok(vec![target]);
            }

            let active_targets = self.active_targets();
            if active_targets.is_empty() {
                bail!("manifest has no active targets");
            }
            return Ok(active_targets);
        }

        let mut targets = Vec::new();
        for target_id in requested_ids {
            let target = self
                .target(target_id)
                .with_context(|| format!("unknown target {}", target_id))?;
            if !target.active {
                bail!("target {} is not active", target.id);
            }
            targets.push(target);
        }

        Ok(targets)
    }

    pub fn resolve_target_closure<'a>(
        &'a self,
        requested_ids: &[String],
    ) -> Result<Vec<&'a TargetDefinition>> {
        let roots = self.resolve_targets(requested_ids)?;
        let mut ordered = Vec::new();
        let mut visiting = HashSet::new();
        let mut visited = HashSet::new();

        for target in roots {
            self.visit_target_dependency_order(target, &mut visiting, &mut visited, &mut ordered)?;
        }

        Ok(ordered)
    }

    fn visit_target_dependency_order<'a>(
        &'a self,
        target: &'a TargetDefinition,
        visiting: &mut HashSet<String>,
        visited: &mut HashSet<String>,
        ordered: &mut Vec<&'a TargetDefinition>,
    ) -> Result<()> {
        if visited.contains(&target.id) {
            return Ok(());
        }
        if !visiting.insert(target.id.clone()) {
            bail!("target dependency cycle detected at {}", target.id);
        }

        for dependency_id in &target.input_target_ids {
            let dependency = self
                .target(dependency_id)
                .with_context(|| format!("unknown target dependency {dependency_id}"))?;
            if !dependency.active {
                bail!(
                    "target {} depends on inactive target {}",
                    target.id,
                    dependency.id
                );
            }
            self.visit_target_dependency_order(dependency, visiting, visited, ordered)?;
        }

        visiting.remove(&target.id);
        visited.insert(target.id.clone());
        ordered.push(target);
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManualCityOverride {
    pub id: String,
    pub target_city_id: CityId,
    pub source_refs: Vec<SourceRef>,
    pub reason: String,
    pub added_by: String,
    pub added_at: String,
    pub tracking_ref: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ManualOverrideRegistry {
    pub city_overrides: Vec<ManualCityOverride>,
}

impl ManualOverrideRegistry {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }

        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read overrides {}", path.display()))?;
        let parsed: ManualOverrideFile = toml::from_str(&raw)
            .with_context(|| format!("failed to parse overrides {}", path.display()))?;
        let mut city_overrides = parsed.city_overrides;
        city_overrides.extend(parsed.overrides);
        Ok(Self { city_overrides })
    }

    pub fn is_empty(&self) -> bool {
        self.city_overrides.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
struct ManualOverrideFile {
    #[serde(rename = "city_override", default)]
    city_overrides: Vec<ManualCityOverride>,
    #[serde(rename = "override", default)]
    overrides: Vec<ManualCityOverride>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueSeverity {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizationIssue {
    pub severity: IssueSeverity,
    pub source_id: String,
    pub entity_ref: String,
    pub message: String,
}

fn default_true() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fallback_manifest(target_extra: &str, osm_role: &str) -> SourceManifest {
        toml::from_str(&format!(
            r#"
dataset_id = "t"
schema_version = 1
description = "t"

[[target]]
id = "x"
adapter = "gtfs_basic"
source_ids = ["feed", "osm"]
{target_extra}

[[source]]
id = "feed"
kind = "gtfs"
country_code = "NO"
adapter = "gtfs_basic"
role = "schedule"
url = "https://example.invalid/feed.zip"
file_name = "feed.zip"
active = true

[[source]]
id = "osm"
kind = "supplementary"
country_code = "NO"
adapter = "gtfs_basic"
role = "{osm_role}"
url = "https://example.invalid/osm.gpkg.zip"
file_name = "osm.gpkg.zip"
active = true
"#
        ))
        .expect("manifest should parse")
    }

    #[test]
    fn fallback_rail_geometry_sources_default_to_empty_and_validate() {
        let manifest = fallback_manifest("", "rail_geometry");
        assert!(
            manifest.targets[0]
                .fallback_rail_geometry_source_ids
                .is_empty()
        );
        manifest
            .validate_fallback_rail_geometry_sources()
            .expect("no fallback is valid");

        let manifest = fallback_manifest(
            r#"fallback_rail_geometry_source_ids = ["osm"]"#,
            "rail_geometry",
        );
        assert_eq!(
            manifest.targets[0].fallback_rail_geometry_source_ids,
            vec!["osm".to_string()]
        );
        manifest
            .validate_fallback_rail_geometry_sources()
            .expect("declared rail_geometry fallback is valid");
    }

    #[test]
    fn fallback_rail_geometry_sources_must_be_target_rail_geometry_sources() {
        let not_listed = fallback_manifest(
            r#"fallback_rail_geometry_source_ids = ["other"]"#,
            "rail_geometry",
        );
        assert!(
            not_listed
                .validate_fallback_rail_geometry_sources()
                .is_err()
        );

        let wrong_role = fallback_manifest(
            r#"fallback_rail_geometry_source_ids = ["osm"]"#,
            "stations_reference",
        );
        assert!(
            wrong_role
                .validate_fallback_rail_geometry_sources()
                .is_err()
        );

        let schedule = fallback_manifest(
            r#"fallback_rail_geometry_source_ids = ["feed"]"#,
            "rail_geometry",
        );
        assert!(schedule.validate_fallback_rail_geometry_sources().is_err());
    }

    #[test]
    fn out_of_service_rail_geometry_sources_validate_like_fallbacks() {
        let manifest = fallback_manifest(
            r#"out_of_service_rail_geometry_source_ids = ["osm"]"#,
            "rail_geometry",
        );
        assert_eq!(
            manifest.targets[0].out_of_service_rail_geometry_source_ids,
            vec!["osm".to_string()]
        );
        manifest
            .validate_fallback_rail_geometry_sources()
            .expect("declared out-of-service source is valid");

        let schedule = fallback_manifest(
            r#"out_of_service_rail_geometry_source_ids = ["feed"]"#,
            "rail_geometry",
        );
        assert!(schedule.validate_fallback_rail_geometry_sources().is_err());

        let both = fallback_manifest(
            "fallback_rail_geometry_source_ids = [\"osm\"]\nout_of_service_rail_geometry_source_ids = [\"osm\"]",
            "rail_geometry",
        );
        assert!(both.validate_fallback_rail_geometry_sources().is_err());
    }

    #[test]
    fn stage_one_source_can_include_ferry() {
        let source = SourceDefinition {
            id: "sncf-fr".to_string(),
            kind: SourceKind::Gtfs,
            country_code: "FR".to_string(),
            adapter: "sncf_fr".to_string(),
            url: "https://example.invalid/feed.zip".to_string(),
            file_name: Some("feed.zip".to_string()),
            version_probe_url: None,
            active: true,
            resolver: None,
            role: Some("schedule".to_string()),
            include_service_classes: vec![
                ServiceClass::Intercity,
                ServiceClass::Regional,
                ServiceClass::Ferry,
            ],
            notes: Some("Fastest-travel-time only".to_string()),
            sha256: None,
            sparql_country_codes: Vec::new(),
            auth: None,
            licence_acceptance: None,
            url_env: None,
            credential_origins: Vec::new(),
            request_headers: Default::default(),
            converter: None,
            probe: true,
            refresh_after_hours: None,
            unroutable_hops_are_road_replacement: false,
        };

        assert!(source.is_stage_one_compatible());
        assert!(
            source
                .include_service_classes
                .contains(&ServiceClass::Ferry)
        );
    }

    #[test]
    fn resolved_file_name_prefers_manifest_override() {
        let source = SourceDefinition {
            id: "sncf-fr".to_string(),
            kind: SourceKind::Gtfs,
            country_code: "FR".to_string(),
            adapter: "sncf_fr".to_string(),
            url: "https://example.invalid/path/from/url.zip".to_string(),
            file_name: Some("from-manifest.zip".to_string()),
            version_probe_url: None,
            active: true,
            resolver: None,
            role: None,
            include_service_classes: vec![ServiceClass::Regional],
            notes: None,
            sha256: None,
            sparql_country_codes: Vec::new(),
            auth: None,
            licence_acceptance: None,
            url_env: None,
            credential_origins: Vec::new(),
            request_headers: Default::default(),
            converter: None,
            probe: true,
            refresh_after_hours: None,
            unroutable_hops_are_road_replacement: false,
        };

        assert_eq!(source.resolved_file_name(), "from-manifest.zip");
    }

    #[test]
    fn override_registry_starts_empty() {
        let registry = ManualOverrideRegistry::default();
        assert!(registry.is_empty());
    }

    #[test]
    fn supplementary_source_can_be_active_without_service_classes() {
        let source = SourceDefinition {
            id: "wikidata-city-enrichment".to_string(),
            kind: SourceKind::Supplementary,
            country_code: "ZZ".to_string(),
            adapter: "wikidata".to_string(),
            url: "https://example.invalid/wikidata.json".to_string(),
            file_name: None,
            version_probe_url: None,
            active: true,
            resolver: None,
            role: Some("enrichment".to_string()),
            include_service_classes: Vec::new(),
            notes: None,
            sha256: None,
            sparql_country_codes: Vec::new(),
            auth: None,
            licence_acceptance: None,
            url_env: None,
            credential_origins: Vec::new(),
            request_headers: Default::default(),
            converter: None,
            probe: true,
            refresh_after_hours: None,
            unroutable_hops_are_road_replacement: false,
        };

        assert!(source.is_stage_one_compatible());
    }

    #[test]
    fn resolved_file_name_can_follow_resolved_download_url() {
        let source = SourceDefinition {
            id: "luxembourg-gtfs".to_string(),
            kind: SourceKind::Gtfs,
            country_code: "LU".to_string(),
            adapter: "gtfs_basic".to_string(),
            url: "https://data.public.lu/api/1/datasets/gtfs/".to_string(),
            file_name: None,
            version_probe_url: None,
            active: true,
            resolver: Some(SourceResolver::UdataLatestResource {
                dataset_api_url: "https://data.public.lu/api/1/datasets/gtfs/".to_string(),
                format: Some("zip".to_string()),
                title_pattern: Some("^gtfs-.*\\.zip$".to_string()),
                url_pattern: None,
            }),
            role: Some("schedule".to_string()),
            include_service_classes: vec![ServiceClass::Regional],
            notes: None,
            sha256: None,
            sparql_country_codes: Vec::new(),
            auth: None,
            licence_acceptance: None,
            url_env: None,
            credential_origins: Vec::new(),
            request_headers: Default::default(),
            converter: None,
            probe: true,
            refresh_after_hours: None,
            unroutable_hops_are_road_replacement: false,
        };

        assert_eq!(
            source.resolved_file_name_for_url(
                "https://download.data.public.lu/resources/gtfs/20260507/gtfs-20260506-20260712.zip"
            ),
            "gtfs-20260506-20260712.zip"
        );
    }

    #[test]
    fn resolve_targets_prefers_default_target_when_unspecified() {
        let manifest = SourceManifest {
            dataset_id: "stage1".to_string(),
            schema_version: 1,
            description: "test".to_string(),
            default_target_id: Some("sncf-fr".to_string()),
            sources: Vec::new(),
            targets: vec![
                TargetDefinition {
                    id: "sncf-fr".to_string(),
                    adapter: "sncf_fr".to_string(),
                    source_ids: vec!["sncf-fr-gtfs".to_string()],
                    input_target_ids: Vec::new(),
                    active: true,
                    canonical_export: true,
                    web_debug_export: true,
                    customer_facing_scope_only: false,
                    registry_overlay_path: None,
                    registry_source_manifest_path: None,
                    complete_registry_country_codes: Vec::new(),
                    geometry_authority_registry_path: None,
                    fallback_rail_geometry_source_ids: Vec::new(),
                    out_of_service_rail_geometry_source_ids: Vec::new(),
                    cross_border_corridor_gate: Default::default(),
                    expected_cross_border_corridors: Vec::new(),
                    notes: None,
                },
                TargetDefinition {
                    id: "inactive".to_string(),
                    adapter: "other".to_string(),
                    source_ids: Vec::new(),
                    input_target_ids: Vec::new(),
                    active: false,
                    canonical_export: true,
                    web_debug_export: true,
                    customer_facing_scope_only: false,
                    registry_overlay_path: None,
                    registry_source_manifest_path: None,
                    complete_registry_country_codes: Vec::new(),
                    geometry_authority_registry_path: None,
                    fallback_rail_geometry_source_ids: Vec::new(),
                    out_of_service_rail_geometry_source_ids: Vec::new(),
                    cross_border_corridor_gate: Default::default(),
                    expected_cross_border_corridors: Vec::new(),
                    notes: None,
                },
            ],
        };

        let resolved = manifest
            .resolve_targets(&[])
            .expect("default target should resolve");
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].id, "sncf-fr");
    }

    #[test]
    fn resolve_target_closure_returns_dependencies_before_aggregate() {
        let manifest = SourceManifest {
            dataset_id: "stage1".to_string(),
            schema_version: 1,
            description: "test".to_string(),
            default_target_id: Some("europe".to_string()),
            sources: Vec::new(),
            targets: vec![
                TargetDefinition {
                    id: "fr".to_string(),
                    adapter: "sncf_fr".to_string(),
                    source_ids: vec!["sncf-fr-gtfs".to_string()],
                    input_target_ids: Vec::new(),
                    active: true,
                    canonical_export: true,
                    web_debug_export: true,
                    customer_facing_scope_only: false,
                    registry_overlay_path: None,
                    registry_source_manifest_path: None,
                    complete_registry_country_codes: Vec::new(),
                    geometry_authority_registry_path: None,
                    fallback_rail_geometry_source_ids: Vec::new(),
                    out_of_service_rail_geometry_source_ids: Vec::new(),
                    cross_border_corridor_gate: Default::default(),
                    expected_cross_border_corridors: Vec::new(),
                    notes: None,
                },
                TargetDefinition {
                    id: "de".to_string(),
                    adapter: "gtfs_basic".to_string(),
                    source_ids: vec!["de-delfi-gtfs".to_string()],
                    input_target_ids: Vec::new(),
                    active: true,
                    canonical_export: true,
                    web_debug_export: true,
                    customer_facing_scope_only: false,
                    registry_overlay_path: None,
                    registry_source_manifest_path: None,
                    complete_registry_country_codes: Vec::new(),
                    geometry_authority_registry_path: None,
                    fallback_rail_geometry_source_ids: Vec::new(),
                    out_of_service_rail_geometry_source_ids: Vec::new(),
                    cross_border_corridor_gate: Default::default(),
                    expected_cross_border_corridors: Vec::new(),
                    notes: None,
                },
                TargetDefinition {
                    id: "europe".to_string(),
                    adapter: "aggregate_bundle".to_string(),
                    source_ids: Vec::new(),
                    input_target_ids: vec!["fr".to_string(), "de".to_string()],
                    active: true,
                    canonical_export: true,
                    web_debug_export: true,
                    customer_facing_scope_only: false,
                    registry_overlay_path: None,
                    registry_source_manifest_path: None,
                    complete_registry_country_codes: Vec::new(),
                    geometry_authority_registry_path: None,
                    fallback_rail_geometry_source_ids: Vec::new(),
                    out_of_service_rail_geometry_source_ids: Vec::new(),
                    cross_border_corridor_gate: Default::default(),
                    expected_cross_border_corridors: Vec::new(),
                    notes: None,
                },
            ],
        };

        let resolved = manifest
            .resolve_target_closure(&[])
            .expect("aggregate closure should resolve");
        let ids = resolved
            .iter()
            .map(|target| target.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, vec!["fr", "de", "europe"]);
    }

    #[test]
    fn credential_origins_must_be_bare_https_origins() {
        let mut source: SourceDefinition = toml::from_str(
            "id = \"s\"\nkind = \"gtfs\"\ncountry_code = \"XX\"\nadapter = \"gtfs_basic\"\n\
             url = \"https://example.com/f.zip\"\nactive = true\n",
        )
        .unwrap();
        source.credential_origins = vec!["https://cdn.example.com".to_string()];
        assert_eq!(source.validated_credential_origins().unwrap().len(), 1);
        for bad in [
            "http://cdn.example.com",
            "https://cdn.example.com/path",
            "https://cdn.example.com/?q=1",
            "https://user:pw@cdn.example.com",
            "cdn.example.com",
        ] {
            source.credential_origins = vec![bad.to_string()];
            assert!(source.validated_credential_origins().is_err(), "{bad}");
        }
    }

    #[test]
    fn shipped_source_manifests_load_with_credential_origin_validation() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../data/manifests");
        let path = dir.join("europe.gtfs.sources.toml");
        let manifest = SourceManifest::load(&path).expect("shipped manifest loads");
        assert!(manifest.sources.iter().any(|source| source.auth.is_some()));
    }

    #[test]
    fn road_replacement_detection_is_opt_in_per_feed() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../data/manifests");
        let manifest = SourceManifest::load(&dir.join("europe.gtfs.sources.toml"))
            .expect("shipped manifest loads");
        let opted_in = manifest
            .sources
            .iter()
            .filter(|source| source.unroutable_hops_are_road_replacement)
            .map(|source| source.id.as_str())
            .collect::<Vec<_>>();
        // Only feeds verified to publish replacement buses as rail trips.
        // SBB marks them with route_type 714/715; Renfe Cercanias' tram-train
        // is real rail and must keep its edges.
        assert_eq!(
            opted_in,
            vec!["es-renfe-mainline-gtfs", "se-trafiklab-gtfs"]
        );
    }
}

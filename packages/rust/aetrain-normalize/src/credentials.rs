//! Credential and licence-acceptance handling for sources that are not plain
//! anonymous downloads.
//!
//! Secrets are only ever read from environment variables (optionally seeded
//! from a gitignored `.env.pipeline` file). They are never written to the
//! manifest, the lock file, the source-state registry or log output: every
//! error that could embed a request URL or header is passed through
//! [`redact`].

use std::{collections::HashMap, ffi::OsStr, fmt, fs, path::Path, sync::LazyLock};

use anyhow::{Context, Result, bail};
use reqwest::blocking::RequestBuilder;
use serde::{Deserialize, Serialize};

use crate::{SourceDefinition, SourceKind, SourceManifest};

/// Default name of the optional, gitignored credentials file.
pub const DEFAULT_ENV_FILE: &str = ".env.pipeline";

/// Bound the total expanded days across the whole calendar. A per-row span
/// limit alone still lets millions of rows amplify into billions of entries.
fn parse_calendar_budget(value: Option<&OsStr>) -> Result<u64, &'static str> {
    let Some(value) = value else {
        return Ok(50_000_000);
    };
    value
        .to_str()
        .and_then(|raw| raw.trim().parse().ok())
        .ok_or("AETRAIN_MAX_CALENDAR_SERVICE_DAYS must be an unsigned 64-bit integer")
}

/// The CLI validates the process override at startup. Library callers that
/// bypass the CLI use the same snapshot when they first expand a calendar.
pub(crate) fn max_gtfs_calendar_service_days() -> Result<u64> {
    static BUDGET: LazyLock<Result<u64, &'static str>> = LazyLock::new(|| {
        parse_calendar_budget(std::env::var_os("AETRAIN_MAX_CALENDAR_SERVICE_DAYS").as_deref())
    });
    (*BUDGET).map_err(anyhow::Error::msg)
}

/// How a source authenticates. Only environment-variable *names* appear in the
/// manifest, never values.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SourceAuth {
    /// Secret sent as a request header, e.g. `Ocp-Apim-Subscription-Key`.
    Header { header: String, env: String },
    /// Secret sent as a query parameter, e.g. `?key=...`.
    Query { param: String, env: String },
    /// HTTP basic authentication.
    Basic {
        user_env: String,
        password_env: String,
    },
    /// `Authorization: Bearer <token>`.
    Bearer { env: String },
}

impl SourceAuth {
    /// Names of every environment variable this auth scheme needs.
    pub fn env_names(&self) -> Vec<&str> {
        match self {
            Self::Header { env, .. } | Self::Query { env, .. } | Self::Bearer { env } => {
                vec![env.as_str()]
            }
            Self::Basic {
                user_env,
                password_env,
            } => vec![user_env.as_str(), password_env.as_str()],
        }
    }
}

/// A source that may only be fetched once the operator accepted the
/// publisher's terms.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LicenceAcceptance {
    pub terms_url: String,
    /// Environment variable that must be set to a truthy value (`1`, `true`,
    /// `yes`, `accepted`) to record acceptance.
    pub accepted_by_env: String,
}

/// Lookup of pipeline variables: process environment first, then the
/// `.env.pipeline` file contents.
#[derive(Clone, Default)]
pub struct PipelineEnv {
    file_vars: HashMap<String, String>,
    process_vars: Option<HashMap<String, String>>,
}

impl fmt::Debug for PipelineEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never print values.
        f.debug_struct("PipelineEnv")
            .field("file_keys", &self.file_vars.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl PipelineEnv {
    /// Environment backed by the real process environment plus `env_file`
    /// (missing file is fine).
    pub fn from_process(env_file: &Path) -> Result<Self> {
        max_gtfs_calendar_service_days()?;
        let file_vars = if env_file.is_file() {
            let raw = fs::read_to_string(env_file)
                .with_context(|| format!("failed to read {}", env_file.display()))?;
            parse_env_file(&raw)
        } else {
            HashMap::new()
        };
        Ok(Self {
            file_vars,
            process_vars: None,
        })
    }

    /// Hermetic environment for tests: only the supplied pairs are visible.
    pub fn from_pairs(pairs: &[(&str, &str)]) -> Self {
        Self {
            file_vars: HashMap::new(),
            process_vars: Some(
                pairs
                    .iter()
                    .map(|(key, value)| (key.to_string(), value.to_string()))
                    .collect(),
            ),
        }
    }

    /// Non-empty value of `name`, if set.
    pub fn get(&self, name: &str) -> Option<String> {
        let from_process = match &self.process_vars {
            Some(map) => map.get(name).cloned(),
            None => std::env::var(name).ok(),
        };
        from_process
            .or_else(|| self.file_vars.get(name).cloned())
            .filter(|value| !value.trim().is_empty())
    }
}

/// Tiny `.env` parser: `KEY=VALUE` lines, optional `export `, `#` comments,
/// single or double quoted values. No interpolation.
pub fn parse_env_file(raw: &str) -> HashMap<String, String> {
    let mut vars = HashMap::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let value = value.trim();
        let value = match value.as_bytes() {
            [b'"', .., b'"'] | [b'\'', .., b'\''] if value.len() >= 2 => &value[1..value.len() - 1],
            _ => value.split(" #").next().unwrap_or(value).trim_end(),
        };
        vars.insert(key.to_string(), value.to_string());
    }
    vars
}

/// Credentials resolved for one source. Values live only in memory.
#[derive(Clone, PartialEq, Eq)]
pub enum ResolvedAuth {
    Header { header: String, value: String },
    Query { param: String, value: String },
    Basic { user: String, password: String },
    Bearer { token: String },
}

impl fmt::Debug for ResolvedAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Header { header, .. } => write!(f, "ResolvedAuth::Header({header}, <redacted>)"),
            Self::Query { param, .. } => write!(f, "ResolvedAuth::Query({param}, <redacted>)"),
            Self::Basic { .. } => write!(f, "ResolvedAuth::Basic(<redacted>)"),
            Self::Bearer { .. } => write!(f, "ResolvedAuth::Bearer(<redacted>)"),
        }
    }
}

impl ResolvedAuth {
    /// Attaches the credentials to an outgoing request.
    pub fn apply(&self, request: RequestBuilder) -> RequestBuilder {
        match self {
            Self::Header { header, value } => request.header(header.as_str(), value),
            Self::Query { param, value } => request.query(&[(param.as_str(), value.as_str())]),
            Self::Basic { user, password } => request.basic_auth(user, Some(password)),
            Self::Bearer { token } => request.bearer_auth(token),
        }
    }

    /// Every secret string that must never appear in logs or errors.
    pub fn secrets(&self) -> Vec<String> {
        match self {
            Self::Header { value, .. } | Self::Query { value, .. } => vec![value.clone()],
            Self::Basic { user, password } => vec![user.clone(), password.clone()],
            Self::Bearer { token } => vec![token.clone()],
        }
    }
}

/// Everything resolved from the environment for one source.
#[derive(Clone, Default)]
pub struct ResolvedSourceAccess {
    pub auth: Option<ResolvedAuth>,
    /// Real URL read from `url_env` (secret-bearing; redact before display).
    pub url_override: Option<String>,
    /// All secret strings associated with this source, for [`redact`].
    pub secrets: Vec<String>,
}

impl fmt::Debug for ResolvedSourceAccess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedSourceAccess")
            .field("auth", &self.auth)
            .field("has_url_override", &self.url_override.is_some())
            .finish_non_exhaustive()
    }
}

/// Why a source cannot be fetched right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnavailableSource {
    pub source_id: String,
    pub reason: String,
}

fn is_truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "y" | "accepted" | "accept"
    )
}

/// Resolves the environment for `definition`, or explains what is missing.
/// Never includes secret values in the returned reason.
pub fn resolve_source_access(
    definition: &SourceDefinition,
    env: &PipelineEnv,
) -> std::result::Result<ResolvedSourceAccess, UnavailableSource> {
    let unavailable = |reason: String| UnavailableSource {
        source_id: definition.id.clone(),
        reason,
    };

    if let Some(licence) = &definition.licence_acceptance {
        let accepted = env
            .get(&licence.accepted_by_env)
            .is_some_and(|value| is_truthy(&value));
        if !accepted {
            return Err(unavailable(format!(
                "licence not accepted: review the terms at {} and set {}=1 to accept",
                licence.terms_url, licence.accepted_by_env
            )));
        }
    }

    let mut access = ResolvedSourceAccess::default();

    if let Some(url_env) = &definition.url_env {
        match env.get(url_env) {
            Some(url) => {
                access.secrets.push(url.clone());
                access.url_override = Some(url);
            }
            None => {
                return Err(unavailable(format!(
                    "environment variable {url_env} (source location) is not set"
                )));
            }
        }
    }

    if let Some(auth) = &definition.auth {
        let missing = auth
            .env_names()
            .into_iter()
            .filter(|name| env.get(name).is_none())
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            return Err(unavailable(format!(
                "missing credentials: set {}",
                missing.join(", ")
            )));
        }
        let get = |name: &str| env.get(name).unwrap_or_default();
        let resolved = match auth {
            SourceAuth::Header { header, env } => ResolvedAuth::Header {
                header: header.clone(),
                value: get(env),
            },
            SourceAuth::Query { param, env } => ResolvedAuth::Query {
                param: param.clone(),
                value: get(env),
            },
            SourceAuth::Basic {
                user_env,
                password_env,
            } => ResolvedAuth::Basic {
                user: get(user_env),
                password: get(password_env),
            },
            SourceAuth::Bearer { env } => ResolvedAuth::Bearer { token: get(env) },
        };
        access.secrets.extend(resolved.secrets());
        access.auth = Some(resolved);
    }

    Ok(access)
}

/// Replaces every occurrence of each secret (and its percent-encoded form)
/// in `text` with `<redacted>`. Longer secrets are replaced first.
pub fn redact(text: &str, secrets: &[String]) -> String {
    let mut variants = Vec::new();
    for secret in secrets {
        if secret.is_empty() {
            continue;
        }
        variants.push(secret.clone());
        let encoded = percent_encode(secret);
        if encoded != *secret {
            variants.push(encoded);
        }
    }
    variants.sort_by_key(|variant| std::cmp::Reverse(variant.len()));
    variants.dedup();
    let mut out = text.to_string();
    for variant in variants {
        out = out.replace(&variant, "<redacted>");
    }
    out
}

fn percent_encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Checks every active source of `manifest`; returns the ones that cannot be
/// fetched right now (missing credentials, unaccepted licence).
pub fn unavailable_sources(manifest: &SourceManifest, env: &PipelineEnv) -> Vec<UnavailableSource> {
    manifest
        .active_sources()
        .into_iter()
        .filter_map(|source| resolve_source_access(source, env).err())
        .collect()
}

impl SourceManifest {
    /// Applies credential/licence gating to the manifest.
    ///
    /// Active sources whose credentials are missing or whose licence is not
    /// accepted are removed (with a warning on stderr). Targets that depend
    /// on a removed schedule source are removed too, and dropped from the
    /// `input_target_ids` of aggregates, so the rest of the build proceeds.
    /// In `locked` mode any unavailable active source is an error instead.
    pub fn without_unavailable_sources(
        &self,
        env: &PipelineEnv,
        locked: bool,
        scope: Option<&[&crate::TargetDefinition]>,
    ) -> Result<(SourceManifest, Vec<UnavailableSource>)> {
        let unavailable = unavailable_sources(self, env);
        if unavailable.is_empty() {
            return Ok((self.clone(), unavailable));
        }
        // Warnings and locked-mode errors only concern sources and targets
        // that are part of the requested scope (all of them when `None`).
        let in_scope_sources = scope.map(|targets| {
            targets
                .iter()
                .flat_map(|target| target.source_ids.iter().cloned())
                .collect::<std::collections::HashSet<_>>()
        });
        let in_scope_targets = scope.map(|targets| {
            targets
                .iter()
                .map(|target| target.id.clone())
                .collect::<std::collections::HashSet<_>>()
        });
        let source_in_scope =
            |id: &str| in_scope_sources.as_ref().is_none_or(|set| set.contains(id));
        let target_in_scope =
            |id: &str| in_scope_targets.as_ref().is_none_or(|set| set.contains(id));
        if locked {
            let detail = unavailable
                .iter()
                .filter(|item| source_in_scope(&item.source_id))
                .map(|item| format!("{}: {}", item.source_id, item.reason))
                .collect::<Vec<_>>()
                .join("; ");
            if !detail.is_empty() {
                bail!("locked mode: active sources are unavailable ({detail})");
            }
        }
        for item in unavailable
            .iter()
            .filter(|item| source_in_scope(&item.source_id))
        {
            eprintln!(
                "warning: skipping source {}: {}",
                item.source_id, item.reason
            );
        }

        let skipped = unavailable
            .iter()
            .map(|item| item.source_id.as_str())
            .collect::<std::collections::HashSet<_>>();
        let mut pruned = self.clone();
        let mut dropped_targets = std::collections::HashSet::new();
        for target in &mut pruned.targets {
            let blocks_target = target.source_ids.iter().any(|id| {
                skipped.contains(id.as_str())
                    && self
                        .sources
                        .iter()
                        .find(|source| &source.id == id)
                        .is_some_and(|source| {
                            source.kind == SourceKind::Gtfs
                                || source.role.as_deref() == Some("schedule")
                        })
            });
            if blocks_target && target.active {
                target.active = false;
                dropped_targets.insert(target.id.clone());
                if target_in_scope(&target.id) {
                    eprintln!(
                        "warning: target {} is skipped because a required source is unavailable",
                        target.id
                    );
                }
            }
            target
                .source_ids
                .retain(|id| !skipped.contains(id.as_str()));
        }
        for target in &mut pruned.targets {
            target
                .input_target_ids
                .retain(|id| !dropped_targets.contains(id));
        }
        pruned
            .sources
            .retain(|source| !skipped.contains(source.id.as_str()));
        Ok((pruned, unavailable))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn definition(auth: Option<SourceAuth>) -> SourceDefinition {
        SourceDefinition {
            id: "se-trafiklab-gtfs".to_string(),
            kind: SourceKind::Gtfs,
            country_code: "SE".to_string(),
            adapter: "gtfs_basic".to_string(),
            url: "https://example.invalid/sweden.zip".to_string(),
            file_name: Some("sweden.zip".to_string()),
            version_probe_url: None,
            active: true,
            resolver: None,
            role: Some("schedule".to_string()),
            include_service_classes: Vec::new(),
            notes: None,
            sha256: None,
            auth,
            licence_acceptance: None,
            url_env: None,
            credential_origins: Vec::new(),
            request_headers: Default::default(),
            converter: None,
            probe: true,
            refresh_after_hours: None,
            unroutable_hops_are_road_replacement: false,
            sparql_country_codes: Vec::new(),
        }
    }

    #[test]
    fn calendar_budget_defaults_only_when_absent() {
        assert_eq!(parse_calendar_budget(None), Ok(50_000_000));
        assert_eq!(parse_calendar_budget(Some(OsStr::new("0"))), Ok(0));
        assert_eq!(parse_calendar_budget(Some(OsStr::new(" 123 "))), Ok(123));
        for invalid in ["", " ", "-1", "18446744073709551616", "sensitive-value"] {
            let error = parse_calendar_budget(Some(OsStr::new(invalid))).unwrap_err();
            assert!(error.contains("AETRAIN_MAX_CALENDAR_SERVICE_DAYS"));
            assert!(!error.contains("sensitive-value"));
        }
    }

    #[test]
    fn env_file_parser_handles_comments_quotes_and_export() {
        let vars = parse_env_file(
            "# comment\n\nA=1\nexport B = two \nC=\"quoted value\"\nD='single'\nE=x # trailing\nbad line\n=novalue\nF=a=b\n",
        );
        assert_eq!(vars["A"], "1");
        assert_eq!(vars["B"], "two");
        assert_eq!(vars["C"], "quoted value");
        assert_eq!(vars["D"], "single");
        assert_eq!(vars["E"], "x");
        assert_eq!(vars["F"], "a=b");
        assert_eq!(vars.len(), 6);
    }

    #[test]
    fn missing_env_var_makes_source_unavailable_without_leaking_values() {
        let def = definition(Some(SourceAuth::Query {
            param: "key".to_string(),
            env: "TRAFIKLAB_API_KEY".to_string(),
        }));
        let err = resolve_source_access(&def, &PipelineEnv::from_pairs(&[])).unwrap_err();
        assert!(err.reason.contains("TRAFIKLAB_API_KEY"));
        // Empty / whitespace values count as missing.
        let err = resolve_source_access(
            &def,
            &PipelineEnv::from_pairs(&[("TRAFIKLAB_API_KEY", "  ")]),
        )
        .unwrap_err();
        assert!(err.reason.contains("TRAFIKLAB_API_KEY"));
    }

    #[test]
    fn resolves_every_auth_kind() {
        let env = PipelineEnv::from_pairs(&[("K", "secret-k"), ("U", "user"), ("P", "pw")]);
        let header = resolve_source_access(
            &definition(Some(SourceAuth::Header {
                header: "Ocp-Apim-Subscription-Key".to_string(),
                env: "K".to_string(),
            })),
            &env,
        )
        .unwrap();
        assert_eq!(header.secrets, vec!["secret-k".to_string()]);
        let basic = resolve_source_access(
            &definition(Some(SourceAuth::Basic {
                user_env: "U".to_string(),
                password_env: "P".to_string(),
            })),
            &env,
        )
        .unwrap();
        assert_eq!(basic.secrets, vec!["user".to_string(), "pw".to_string()]);
        assert!(matches!(basic.auth, Some(ResolvedAuth::Basic { .. })));
        let bearer = resolve_source_access(
            &definition(Some(SourceAuth::Bearer {
                env: "K".to_string(),
            })),
            &env,
        )
        .unwrap();
        assert!(matches!(bearer.auth, Some(ResolvedAuth::Bearer { .. })));
    }

    #[test]
    fn debug_output_never_contains_secret() {
        let auth = ResolvedAuth::Query {
            param: "key".to_string(),
            value: "hunter2".to_string(),
        };
        assert!(!format!("{auth:?}").contains("hunter2"));
        let access = ResolvedSourceAccess {
            auth: Some(auth),
            url_override: Some("https://example.invalid/?sig=private-url".into()),
            secrets: vec!["private-key".into()],
        };
        let debug = format!("{access:#?}");
        for secret in ["hunter2", "private-url", "private-key"] {
            assert!(!debug.contains(secret));
        }
        let env = PipelineEnv::from_pairs(&[("K", "hunter2")]);
        assert!(!format!("{env:?}").contains("hunter2"));
    }

    #[test]
    fn redact_removes_raw_and_percent_encoded_secrets() {
        let secrets = vec!["a b&c".to_string(), "tok".to_string()];
        let text = "GET https://h/x?key=a%20b%26c failed; raw a b&c; tok";
        let out = redact(text, &secrets);
        assert!(!out.contains("a%20b%26c"));
        assert!(!out.contains("a b&c"));
        assert!(!out.contains("tok"));
        assert_eq!(out.matches("<redacted>").count(), 3);
    }

    #[test]
    fn redact_prefers_longer_secret_first() {
        let secrets = vec!["abc".to_string(), "abcdef".to_string()];
        assert_eq!(redact("x abcdef y", &secrets), "x <redacted> y");
    }

    #[test]
    fn licence_gate_requires_truthy_acceptance() {
        let mut def = definition(None);
        def.licence_acceptance = Some(LicenceAcceptance {
            terms_url: "https://terms.example/".to_string(),
            accepted_by_env: "AETRAIN_ACCEPT_X".to_string(),
        });
        let err = resolve_source_access(&def, &PipelineEnv::from_pairs(&[])).unwrap_err();
        assert!(err.reason.contains("https://terms.example/"));
        assert!(err.reason.contains("AETRAIN_ACCEPT_X"));
        assert!(
            resolve_source_access(
                &def,
                &PipelineEnv::from_pairs(&[("AETRAIN_ACCEPT_X", "no")])
            )
            .is_err()
        );
        assert!(
            resolve_source_access(&def, &PipelineEnv::from_pairs(&[("AETRAIN_ACCEPT_X", "1")]))
                .is_ok()
        );
    }

    #[test]
    fn url_env_is_resolved_and_tracked_as_secret() {
        let mut def = definition(None);
        def.url_env = Some("RDM_URL".to_string());
        assert!(resolve_source_access(&def, &PipelineEnv::from_pairs(&[])).is_err());
        let access = resolve_source_access(
            &def,
            &PipelineEnv::from_pairs(&[("RDM_URL", "https://s/x?sig=1")]),
        )
        .unwrap();
        assert_eq!(access.url_override.as_deref(), Some("https://s/x?sig=1"));
        assert_eq!(access.secrets, vec!["https://s/x?sig=1".to_string()]);
    }

    fn manifest_with_gated_source() -> SourceManifest {
        let mut gated = definition(Some(SourceAuth::Query {
            param: "key".to_string(),
            env: "TRAFIKLAB_API_KEY".to_string(),
        }));
        gated.id = "se-gtfs".to_string();
        let mut open = definition(None);
        open.id = "fr-gtfs".to_string();
        let target = |id: &str, source: &str| crate::TargetDefinition {
            id: id.to_string(),
            adapter: "gtfs_basic".to_string(),
            source_ids: vec![source.to_string()],
            input_target_ids: Vec::new(),
            active: true,
            canonical_export: true,
            web_debug_export: false,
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
        };
        let mut aggregate = target("all", "unused");
        aggregate.adapter = "aggregate_bundle".to_string();
        aggregate.source_ids = Vec::new();
        aggregate.input_target_ids = vec!["fr".to_string(), "se".to_string()];
        SourceManifest {
            dataset_id: "t".to_string(),
            schema_version: 1,
            description: String::new(),
            default_target_id: None,
            sources: vec![gated, open],
            targets: vec![target("fr", "fr-gtfs"), target("se", "se-gtfs"), aggregate],
        }
    }

    #[test]
    fn gated_sources_are_pruned_from_targets_and_aggregates() {
        let manifest = manifest_with_gated_source();
        let (pruned, skipped) = manifest
            .without_unavailable_sources(&PipelineEnv::from_pairs(&[]), false, None)
            .unwrap();
        assert_eq!(skipped.len(), 1);
        assert!(pruned.sources.iter().all(|source| source.id != "se-gtfs"));
        assert!(!pruned.target("se").unwrap().active);
        assert_eq!(pruned.target("all").unwrap().input_target_ids, vec!["fr"]);
        assert!(pruned.resolve_target_closure(&["all".to_string()]).is_ok());
    }

    #[test]
    fn gated_sources_are_kept_when_credentials_exist() {
        let manifest = manifest_with_gated_source();
        let env = PipelineEnv::from_pairs(&[("TRAFIKLAB_API_KEY", "k")]);
        let (kept, skipped) = manifest
            .without_unavailable_sources(&env, false, None)
            .unwrap();
        assert!(skipped.is_empty());
        assert_eq!(kept, manifest);
    }

    #[test]
    fn locked_mode_errors_on_unavailable_active_source_without_leaking() {
        let manifest = manifest_with_gated_source();
        let error = manifest
            .without_unavailable_sources(&PipelineEnv::from_pairs(&[]), true, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("se-gtfs"));
        assert!(error.contains("TRAFIKLAB_API_KEY"));
    }

    #[test]
    fn inactive_gated_source_is_ignored_in_locked_mode() {
        let mut manifest = manifest_with_gated_source();
        manifest.sources[0].active = false;
        assert!(
            manifest
                .without_unavailable_sources(&PipelineEnv::from_pairs(&[]), true, None)
                .is_ok()
        );
    }

    #[test]
    fn shipped_europe_manifest_gates_expected_sources() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../data/manifests/europe.gtfs.sources.toml");
        let manifest = SourceManifest::load(&path).expect("manifest parses");
        let (pruned, skipped) = manifest
            .without_unavailable_sources(&PipelineEnv::from_pairs(&[]), false, None)
            .expect("pruning succeeds");
        let mut ids = skipped
            .iter()
            .map(|s| s.source_id.as_str())
            .collect::<Vec<_>>();
        ids.sort_unstable();
        assert_eq!(
            ids,
            ["be-sncb-gtfs", "gb-rdm-timetable-cif", "se-trafiklab-gtfs"]
        );
        // Ireland and Finland need no credentials.
        assert!(
            pruned
                .sources
                .iter()
                .any(|s| s.id == "ie-nta-irish-rail-gtfs")
        );
        assert!(pruned.sources.iter().any(|s| s.id == "fi-digitraffic-gtfs"));
        // The aggregate still resolves with the gated countries dropped.
        let closure = pruned
            .resolve_target_closure(&["europe-validated".to_string()])
            .expect("closure resolves");
        let ids = closure.iter().map(|t| t.id.as_str()).collect::<Vec<_>>();
        assert!(!ids.contains(&"se-national") && !ids.contains(&"be-national"));
        assert!(ids.contains(&"fi-national") && ids.contains(&"ie-national"));
        // With every credential present nothing is skipped.
        let env = PipelineEnv::from_pairs(&[
            ("TRAFIKLAB_API_KEY", "k"),
            ("RDM_TIMETABLE_URL", "file:///x.zip"),
            ("AETRAIN_ACCEPT_BE_SNCB", "1"),
        ]);
        assert!(unavailable_sources(&manifest, &env).is_empty());
    }

    #[test]
    fn out_of_scope_gated_sources_do_not_fail_locked_mode() {
        let manifest = manifest_with_gated_source();
        let fr = manifest.target("fr").unwrap();
        // Only `fr` is requested: the gated `se` source is irrelevant.
        assert!(
            manifest
                .without_unavailable_sources(&PipelineEnv::from_pairs(&[]), true, Some(&[fr]))
                .is_ok()
        );
        let se = manifest.target("se").unwrap();
        assert!(
            manifest
                .without_unavailable_sources(&PipelineEnv::from_pairs(&[]), true, Some(&[se]))
                .is_err()
        );
    }
}

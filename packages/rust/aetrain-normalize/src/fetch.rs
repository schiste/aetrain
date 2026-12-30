use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use regex::Regex;
use reqwest::{StatusCode, Url, blocking::Client, header};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{
    DirectoryListingStep, SourceConverter, SourceDefinition, SourceKind, SourceManifest,
    SourceResolver,
    credentials::{PipelineEnv, ResolvedAuth, ResolvedSourceAccess, redact, resolve_source_access},
};

const SOURCE_STATE_FILE: &str = "source-state.json";

/// Default location of the lock file, relative to the repository root.
pub const DEFAULT_LOCK_FILE: &str = "data/manifests/sources.lock.toml";
/// Default cap on a single download: 4 GiB.
pub const DEFAULT_MAX_DOWNLOAD_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Attempts per download (1 initial try + 2 retries) for transient failures.
const MAX_DOWNLOAD_ATTEMPTS: u32 = 3;
/// Base backoff between attempts; doubles each retry (2s, 4s).
const DEFAULT_RETRY_BACKOFF: Duration = Duration::from_secs(2);

/// Options for [`fetch_sources_with_options`].
#[derive(Clone, Debug)]
pub struct FetchOptions {
    /// Re-download even when the cached copy looks up to date.
    pub force: bool,
    /// Locked mode: every active source must declare `sha256`, and every fetched
    /// file must match both that pin and the lock file. The lock file is not
    /// rewritten in this mode.
    pub locked: bool,
    /// Maximum accepted size of a single download, in bytes.
    pub max_download_bytes: u64,
    /// Where to read/write the lock file. `None` disables lock-file handling.
    pub lock_path: Option<PathBuf>,
    /// Base delay for retry backoff (doubles per retry).
    pub retry_backoff: Duration,
    /// Pause before each download that follows another one, to spare a free
    /// server. Sources that are already up to date do not count.
    pub pause_between_downloads: Duration,
    /// Where credentials and licence acceptances are read from.
    pub env: PipelineEnv,
}

impl Default for FetchOptions {
    fn default() -> Self {
        Self {
            force: false,
            locked: false,
            max_download_bytes: DEFAULT_MAX_DOWNLOAD_BYTES,
            lock_path: Some(PathBuf::from(DEFAULT_LOCK_FILE)),
            retry_backoff: DEFAULT_RETRY_BACKOFF,
            pause_between_downloads: Duration::ZERO,
            env: PipelineEnv::default(),
        }
    }
}

/// One recorded, verified download in `sources.lock.toml`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceLockEntry {
    pub source_id: String,
    pub url: String,
    pub sha256: String,
    pub fetched_at: String,
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub last_modified: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcesLock {
    #[serde(default, rename = "source")]
    pub sources: Vec<SourceLockEntry>,
}

// Keep the lock files in place. Unlinking a locked file could let another
// writer lock a different inode while waiters still hold the original one.
fn writer_lock(path: &Path) -> Result<File> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .with_context(|| format!("failed to open writer lock {}", path.display()))?;
    file.lock()
        .with_context(|| format!("failed to acquire writer lock {}", path.display()))?;
    Ok(file)
}

fn lock_cache(cache_root: &Path) -> Result<File> {
    fs::create_dir_all(cache_root)
        .with_context(|| format!("failed to create {}", cache_root.display()))?;
    writer_lock(&cache_root.join(".cache.aetrain-writer.lock"))
}

fn read_optional_state(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(raw) => Ok(Some(raw)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("failed to read {}", path.display())),
    }
}

/// Call only under the corresponding writer lock. A reader that already
/// opened the previous version can finish reading it during publication.
fn publish_text_atomically(path: &Path, text: &str) -> Result<()> {
    let tmp = path.with_added_extension("aetrain.tmp");
    // Discard a staging file left after a crash without following symlinks.
    crate::remove_cached_file(&tmp)?;
    let mut file =
        File::create_new(&tmp).with_context(|| format!("failed to create {}", tmp.display()))?;
    let result = file
        .write_all(text.as_bytes())
        .with_context(|| format!("failed to write {}", tmp.display()));
    drop(file);
    result
        .and_then(|()| {
            fs::rename(&tmp, path).with_context(|| format!("failed to replace {}", path.display()))
        })
        .map_err(|error| remove_rejected_file(&tmp, error))
}

impl SourcesLock {
    pub fn load(path: &Path) -> Result<Self> {
        let Some(raw) = read_optional_state(path)? else {
            return Ok(Self::default());
        };
        toml::from_str(&raw).with_context(|| format!("failed to parse {}", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        let _writer = writer_lock(&path.with_added_extension("aetrain-writer.lock"))?;
        self.publish(path)
    }

    // Lock order is always cache first, then the shared manifest. Hold this
    // second lock only while merging so independent caches can fetch in parallel.
    fn merge_entry(path: &Path, entry: SourceLockEntry) -> Result<()> {
        let _writer = writer_lock(&path.with_added_extension("aetrain-writer.lock"))?;
        let mut latest = Self::load(path)?;
        latest.upsert(entry);
        latest.publish(path)
    }

    fn publish(&self, path: &Path) -> Result<()> {
        let mut sorted = self.clone();
        sorted
            .sources
            .sort_by(|left, right| left.source_id.cmp(&right.source_id));
        let body = toml::to_string_pretty(&sorted).context("failed to serialize lock file")?;
        let text = format!(
            "# Generated by aetrain-pipeline fetch. Records the verified SHA-256 of each source.\n{body}"
        );
        publish_text_atomically(path, &text)
    }

    fn upsert(&mut self, entry: SourceLockEntry) {
        match self
            .sources
            .iter_mut()
            .find(|existing| existing.source_id == entry.source_id)
        {
            Some(existing) => *existing = entry,
            None => self.sources.push(entry),
        }
    }
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Fails if a source pin is malformed or does not equal the computed digest.
fn verify_pin(definition: &SourceDefinition, actual_sha256: &str) -> Result<()> {
    let Some(pin) = definition.sha256.as_deref() else {
        return Ok(());
    };
    if !is_sha256_hex(pin) {
        bail!(
            "source {} declares an invalid sha256 pin {pin:?} (expected 64 hex digits)",
            definition.id
        );
    }
    if !pin.eq_ignore_ascii_case(actual_sha256) {
        bail!(
            "sha256 mismatch for source {}: manifest pins {} but downloaded content hashes to {}",
            definition.id,
            pin.to_ascii_lowercase(),
            actual_sha256
        );
    }
    Ok(())
}

/// Errors unless every active source of `manifest` declares a `sha256` pin.
fn require_pinned(manifest: &SourceManifest) -> Result<()> {
    let unpinned = manifest
        .active_sources()
        .into_iter()
        .filter(|definition| definition.sha256.is_none())
        .map(|definition| definition.id.as_str())
        .collect::<Vec<_>>();
    if !unpinned.is_empty() {
        bail!(
            "locked mode requires a sha256 pin on every active source; missing for: {}",
            unpinned.join(", ")
        );
    }
    Ok(())
}

/// Verifies fetched sources against the lock file (locked mode).
pub fn verify_against_lock(sources: &[FetchedSource], lock: &SourcesLock) -> Result<()> {
    for source in sources {
        let id = &source.definition.id;
        let entry = lock
            .sources
            .iter()
            .find(|entry| &entry.source_id == id)
            .with_context(|| format!("locked mode: source {id} has no entry in the lock file"))?;
        if !entry.sha256.eq_ignore_ascii_case(&source.sha256) {
            bail!(
                "locked mode: source {id} hashes to {} but the lock file records {}",
                source.sha256,
                entry.sha256
            );
        }
    }
    Ok(())
}

/// Locked-mode check for already-cached sources (the `build` path): every
/// source must declare a valid `sha256` pin, the cached file on disk must hash
/// to that pin, and the lock file must record the same digest.
pub fn verify_cached_sources(sources: &[FetchedSource], lock_path: &Path) -> Result<()> {
    let lock = SourcesLock::load(lock_path)?;
    let mut verified = Vec::with_capacity(sources.len());
    for source in sources {
        let definition = &source.definition;
        if definition.sha256.is_none() {
            bail!(
                "locked mode requires a sha256 pin on every active source; missing for: {}",
                definition.id
            );
        }
        let actual = sha256_of_file(&source.local_path)?;
        verify_pin(definition, &actual)?;
        let mut checked = source.clone();
        checked.sha256 = actual;
        verified.push(checked);
    }
    verify_against_lock(&verified, &lock)
}

fn sha256_of_file(path: &Path) -> Result<String> {
    let mut file =
        File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 1024 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .with_context(|| format!("failed to read {}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SourceStateRegistry {
    pub dataset_id: String,
    pub updated_at: String,
    pub sources: Vec<SourceStateRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceStateRecord {
    pub source_id: String,
    #[serde(default, alias = "url")]
    pub configured_url: String,
    #[serde(default)]
    pub resolved_url: String,
    pub file_name: String,
    pub local_path: String,
    pub fetched_at: String,
    pub probe_version: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub content_length: Option<u64>,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchStatus {
    Downloaded,
    SkippedUpToDate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchedSource {
    pub definition: SourceDefinition,
    pub resolved_url: String,
    pub local_path: PathBuf,
    pub fetched_at: String,
    pub probe_version: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub content_length: Option<u64>,
    pub sha256: String,
    pub status: FetchStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
struct RemoteSourceState {
    probe_version: Option<String>,
    etag: Option<String>,
    last_modified: Option<String>,
    content_length: Option<u64>,
}

// A signed download URL may contain credentials. Only log the display URL.
#[derive(Clone, PartialEq, Eq)]
struct ResolvedRemoteSource {
    download_url: String,
    resolver_version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct UdataDatasetPayload {
    #[serde(default)]
    resources: Vec<UdataResource>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct UdataResource {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    format: Option<String>,
    url: String,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    last_modified: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct CkanPackagePayload {
    result: CkanPackageResult,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct CkanPackageResult {
    #[serde(default)]
    resources: Vec<CkanResource>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct CkanResource {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    format: Option<String>,
    url: String,
    #[serde(default)]
    created: Option<String>,
    #[serde(default)]
    last_modified: Option<String>,
}

pub fn load_source_state_registry(cache_root: &Path) -> Result<SourceStateRegistry> {
    let path = cache_root.join(SOURCE_STATE_FILE);
    let Some(raw) = read_optional_state(&path)? else {
        return Ok(SourceStateRegistry::default());
    };
    serde_json::from_str(&raw).with_context(|| format!("failed to parse {}", path.display()))
}

pub fn fetch_sources(
    manifest: &SourceManifest,
    cache_root: &Path,
    force: bool,
) -> Result<Vec<FetchedSource>> {
    fetch_sources_with_options(
        manifest,
        cache_root,
        &FetchOptions {
            force,
            ..FetchOptions::default()
        },
    )
}

pub fn fetch_sources_with_options(
    manifest: &SourceManifest,
    cache_root: &Path,
    options: &FetchOptions,
) -> Result<Vec<FetchedSource>> {
    if options.locked {
        require_pinned(manifest)?;
    }
    // Covers the complete read-modify-write cycle and shared download staging paths.
    let _cache_writer = lock_cache(cache_root)?;
    let lock_path = options.lock_path.as_deref();
    let locked_lock = match (options.locked, lock_path) {
        (true, Some(path)) => Some(SourcesLock::load(path)?),
        (true, None) => bail!("locked mode requires a lock file path"),
        _ => None,
    };

    let mut registry = load_source_state_registry(cache_root)?;
    if registry.dataset_id.is_empty() {
        registry.dataset_id = manifest.dataset_id.clone();
    }

    let client = build_client(false)?;

    // Lock refresh only happens when the lock file's directory already exists, so a
    // run from an unrelated working directory never creates stray folders.
    let refresh_path = lock_path.filter(|path| {
        !options.locked
            && path
                .parent()
                .is_none_or(|parent| parent.as_os_str().is_empty() || parent.is_dir())
    });
    if let Some(path) = refresh_path {
        // Fail before downloading if the existing lock file is malformed.
        SourcesLock::load(path)?;
    }

    let mut fetched_sources = Vec::<FetchedSource>::new();
    for definition in manifest.active_sources() {
        if fetched_sources
            .last()
            .is_some_and(|previous| previous.status == FetchStatus::Downloaded)
        {
            std::thread::sleep(options.pause_between_downloads);
        }
        let access = match resolve_source_access(definition, &options.env) {
            Ok(access) => access,
            Err(unavailable) if options.locked => {
                bail!(
                    "locked mode: source {} is unavailable: {}",
                    unavailable.source_id,
                    unavailable.reason
                );
            }
            Err(unavailable) => {
                eprintln!(
                    "warning: skipping source {}: {}",
                    unavailable.source_id, unavailable.reason
                );
                continue;
            }
        };
        // Authenticated sources get a client that refuses cross-origin
        // redirects, so credentials can never be forwarded to another host.
        let credentialed_client;
        let source_client = if access.auth.is_some() || is_credentialed(definition) {
            credentialed_client = build_client(true)?;
            &credentialed_client
        } else {
            &client
        };
        let current = fetch_one(
            source_client,
            definition,
            &access,
            cache_root,
            registry
                .sources
                .iter()
                .find(|state| state.source_id == definition.id),
            options,
        )
        // Errors can embed request URLs; scrub every secret before they surface.
        .map_err(|error| anyhow!(redact(&format!("{error:#}"), &access.secrets)))?;
        upsert_registry_state(&mut registry.sources, current.to_state_record());
        // Persist after every source so a later failure (a flaky host, a rate
        // limit) does not discard the state of what was already downloaded and
        // force a full re-download on the next run.
        registry.updated_at = now_utc_rfc3339()?;
        save_registry(cache_root, &registry)?;
        if let Some(path) = refresh_path {
            SourcesLock::merge_entry(path, current.to_lock_entry())?;
        }
        fetched_sources.push(current);
    }

    if let Some(locked_lock) = &locked_lock {
        verify_against_lock(&fetched_sources, locked_lock)?;
    }

    registry.updated_at = now_utc_rfc3339()?;
    save_registry(cache_root, &registry)?;
    Ok(fetched_sources)
}

pub fn resolve_cached_sources(
    manifest: &SourceManifest,
    cache_root: &Path,
) -> Result<Vec<FetchedSource>> {
    let registry = load_source_state_registry(cache_root)?;
    let mut resolved = Vec::new();

    for definition in manifest.active_sources() {
        let state = registry
            .sources
            .iter()
            .find(|record| record.source_id == definition.id)
            .with_context(|| format!("missing cached source state for {}", definition.id))?;
        let local_path = PathBuf::from(&state.local_path);
        if !local_path.exists() {
            return Err(anyhow!(
                "cached source file for {} is missing at {}",
                definition.id,
                local_path.display()
            ));
        }

        resolved.push(FetchedSource {
            definition: definition.clone(),
            resolved_url: if state.resolved_url.is_empty() {
                state.configured_url.clone()
            } else {
                state.resolved_url.clone()
            },
            local_path,
            fetched_at: state.fetched_at.clone(),
            probe_version: state.probe_version.clone(),
            etag: state.etag.clone(),
            last_modified: state.last_modified.clone(),
            content_length: state.content_length,
            sha256: state.sha256.clone(),
            status: FetchStatus::SkippedUpToDate,
        });
    }

    Ok(resolved)
}

impl FetchedSource {
    fn to_lock_entry(&self) -> SourceLockEntry {
        SourceLockEntry {
            source_id: self.definition.id.clone(),
            url: self.resolved_url.clone(),
            sha256: self.sha256.clone(),
            fetched_at: self.fetched_at.clone(),
            etag: self.etag.clone(),
            last_modified: self.last_modified.clone(),
        }
    }

    fn to_state_record(&self) -> SourceStateRecord {
        SourceStateRecord {
            source_id: self.definition.id.clone(),
            configured_url: self.definition.url.clone(),
            resolved_url: self.resolved_url.clone(),
            file_name: self
                .definition
                .resolved_file_name_for_url(&self.resolved_url),
            local_path: self.local_path.display().to_string(),
            fetched_at: self.fetched_at.clone(),
            probe_version: self.probe_version.clone(),
            etag: self.etag.clone(),
            last_modified: self.last_modified.clone(),
            content_length: self.content_length,
            sha256: self.sha256.clone(),
        }
    }
}

/// Builds the shared HTTP client. With `same_origin_redirects_only`, any
/// redirect that changes scheme, host or port is an error (credentials stay
/// on the origin they were meant for).
fn build_client(same_origin_redirects_only: bool) -> Result<Client> {
    let redirect = if same_origin_redirects_only {
        reqwest::redirect::Policy::custom(|attempt| {
            let same_origin = attempt.previous().first().is_some_and(|first| {
                first.scheme() == attempt.url().scheme()
                    && first.host_str() == attempt.url().host_str()
                    && first.port_or_known_default() == attempt.url().port_or_known_default()
            });
            if !same_origin {
                attempt.error("refusing cross-origin redirect for an authenticated source")
            } else if attempt.previous().len() >= 10 {
                attempt.error("too many redirects")
            } else {
                attempt.follow()
            }
        })
    } else {
        reqwest::redirect::Policy::default()
    };
    Client::builder()
        .user_agent("aetrain-pipeline/0.1 (+https://github.com/schiste/aetrain)")
        .connect_timeout(Duration::from_secs(60))
        // Total per-request budget. Large national GTFS/geometry files can take a long
        // time on slow links, so this is generous, but 2h bounds a hung connection
        // (previously 6h).
        .timeout(Duration::from_secs(2 * 60 * 60))
        .redirect(redirect)
        // Credentialed (and url_env) clients must not leak URLs via Referer.
        .referer(!same_origin_redirects_only)
        .build()
        .context("failed to build HTTP client")
}

/// A source is credentialed when it has `auth` or a `url_env` (presigned URLs
/// are secrets too), and then gets the strict client and transport checks.
fn is_credentialed(definition: &SourceDefinition) -> bool {
    definition.auth.is_some() || definition.url_env.is_some()
}

/// Credentials may only travel over HTTPS (loopback is allowed for tests).
fn ensure_secure_transport(definition: &SourceDefinition, url: &str) -> Result<()> {
    if !is_credentialed(definition) {
        return Ok(());
    }
    let parsed =
        Url::parse(url).with_context(|| format!("source {} has an invalid URL", definition.id))?;
    let loopback = matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    // `file://` url_env sources never touch the network.
    if parsed.scheme() != "https" && parsed.scheme() != "file" && !loopback {
        bail!(
            "source {} has credentials but its URL is not https; refusing to send them",
            definition.id
        );
    }
    Ok(())
}

/// Returns the credentials that may be attached to a request for `url`, or an
/// error when `url` is not an allowed origin. `url_env` sources trust the
/// environment-supplied URL itself (the redirect client stops cross-origin
/// hops). Otherwise the URL's origin (scheme, host, effective port) must equal
/// the origin of `definition.url` or a `credential_origins` entry. Errors name
/// the source and the host only, never the URL or query.
fn credentials_for_url<'a>(
    definition: &SourceDefinition,
    access: &'a ResolvedSourceAccess,
    url: &str,
) -> Result<Option<&'a ResolvedAuth>> {
    let Some(auth) = access.auth.as_ref() else {
        return Ok(None);
    };
    if access.url_override.is_some() {
        return Ok(Some(auth));
    }
    let parsed = Url::parse(url)
        .map_err(|_| anyhow!("source {} resolved to an invalid URL", definition.id))?;
    // Load-time validation enforces https; parse leniently here.
    let mut allowed: Vec<Url> = definition
        .credential_origins
        .iter()
        .filter_map(|raw| Url::parse(raw).ok())
        .collect();
    if let Ok(configured) = Url::parse(&definition.url) {
        allowed.push(configured);
    }
    let origin = parsed.origin();
    if origin.is_tuple() && allowed.iter().any(|candidate| candidate.origin() == origin) {
        return Ok(Some(auth));
    }
    bail!(
        "source {} resolved to host {} which is not an allowed credential origin; \
         refusing to send credentials (add it to credential_origins if intended)",
        definition.id,
        parsed.host_str().unwrap_or("<none>")
    )
}

fn fetch_one(
    client: &Client,
    definition: &SourceDefinition,
    access: &ResolvedSourceAccess,
    cache_root: &Path,
    existing_state: Option<&SourceStateRecord>,
    options: &FetchOptions,
) -> Result<FetchedSource> {
    if definition.adapter == crate::WIKIDATA_ADAPTER_ID {
        // Wikidata needs no credentials; it is dispatched before download resolution.
        return fetch_wikidata_source(client, definition, cache_root, existing_state, options);
    }
    let resolved = match &access.url_override {
        Some(url) => {
            if definition.file_name.is_none() {
                bail!(
                    "source {} uses url_env and must set file_name",
                    definition.id
                );
            }
            ResolvedRemoteSource {
                download_url: url.clone(),
                resolver_version: None,
            }
        }
        None => resolve_download_source(client, definition)?,
    };
    // What we persist and print: never the secret-bearing `url_env` value. For
    // query-parameter auth the URL stays secret-free because the credential is
    // attached to the request only.
    let display_url = match &definition.url_env {
        Some(name) => format!("env:{name}"),
        None => resolved.download_url.clone(),
    };
    let resolved_file_name = definition.resolved_file_name_for_url(&display_url);
    let raw_path = cache_root
        .join("raw")
        .join(&definition.id)
        .join(&resolved_file_name);
    // Converted sources expose the converted GTFS archive; the raw download
    // stays alongside it.
    let local_path = match &definition.converter {
        Some(_) => cache_root
            .join("raw")
            .join(&definition.id)
            .join("converted")
            .join(format!("{}.gtfs.zip", definition.id)),
        None => raw_path.clone(),
    };
    ensure_secure_transport(definition, &resolved.download_url)?;
    // The only value that reaches the probe and download requests; credentials
    // never go to a host the manifest did not allow.
    let auth = credentials_for_url(definition, access, &resolved.download_url)?;
    let local_file_url = resolved.download_url.starts_with("file://");

    let mut remote_state = if local_file_url || !definition.probe {
        RemoteSourceState::default()
    } else {
        probe_remote_state(
            client,
            &resolved.download_url,
            &definition.request_headers,
            auth,
        )?
    };
    if let Some(probe_url) = definition.version_probe_url.as_deref() {
        remote_state.probe_version = probe_source_version(client, probe_url)?;
    } else if resolved.resolver_version.is_some() {
        remote_state.probe_version = resolved.resolver_version.clone();
    }
    // A pinned source whose cached digest differs from the pin must be re-downloaded
    // (and verified), never reused.
    let cached_state = existing_state.filter(|state| {
        !options.force
            && local_path.exists()
            && definition
                .sha256
                .as_deref()
                .is_none_or(|pin| pin.eq_ignore_ascii_case(&state.sha256))
            && is_up_to_date(
                state,
                &remote_state,
                definition,
                &display_url,
                &resolved_file_name,
            )
    });
    if let Some(state) = cached_state {
        return Ok(FetchedSource {
            definition: definition.clone(),
            resolved_url: if state.resolved_url.is_empty() {
                display_url.clone()
            } else {
                state.resolved_url.clone()
            },
            local_path,
            fetched_at: state.fetched_at.clone(),
            probe_version: state.probe_version.clone(),
            etag: state.etag.clone(),
            last_modified: state.last_modified.clone(),
            content_length: state.content_length,
            sha256: state.sha256.clone(),
            status: FetchStatus::SkippedUpToDate,
        });
    }

    let parent = raw_path
        .parent()
        .ok_or_else(|| anyhow!("invalid local cache path {}", raw_path.display()))?;
    fs::create_dir_all(parent).with_context(|| format!("failed to create {}", parent.display()))?;
    let tmp_path = raw_path.with_extension("tmp");

    let (mut sha256, response_headers) =
        if let Some(path) = resolved.download_url.strip_prefix("file://") {
            copy_local_file(definition, path, &tmp_path, options.max_download_bytes)?
        } else {
            retry_with_backoff(
                MAX_DOWNLOAD_ATTEMPTS,
                options.retry_backoff,
                &definition.id,
                || {
                    download_attempt(
                        client,
                        definition,
                        auth,
                        &resolved.download_url,
                        &resolved_file_name,
                        &tmp_path,
                        options.max_download_bytes,
                    )
                },
            )?
        };

    if definition.converter.is_none()
        && let Err(error) = verify_pin(definition, &sha256)
    {
        return Err(remove_rejected_file(&tmp_path, error));
    }
    fs::rename(&tmp_path, &raw_path)
        .with_context(|| format!("failed to move {} into place", raw_path.display()))?;

    if let Some(converter) = &definition.converter {
        // The pin and lock entry describe the converted archive the pipeline
        // actually ingests; conversion is deterministic.
        sha256 = convert_source(client, converter, &raw_path, &local_path, options)
            .with_context(|| format!("failed to convert source {}", definition.id))?;
        if let Err(error) = verify_pin(definition, &sha256) {
            return Err(remove_rejected_file(&local_path, error));
        }
    }

    Ok(FetchedSource {
        definition: definition.clone(),
        resolved_url: display_url,
        local_path,
        fetched_at: now_utc_rfc3339()?,
        probe_version: remote_state.probe_version,
        etag: header_to_string(&response_headers, header::ETAG),
        last_modified: header_to_string(&response_headers, header::LAST_MODIFIED),
        content_length: response_headers
            .get(header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok()),
        sha256,
        status: FetchStatus::Downloaded,
    })
}

/// Wikidata snapshot sources are not a single download: the pipeline queries the
/// SPARQL endpoint (paged per country, rate limited) and writes the result as a
/// deterministic JSON file, which is then pinned/locked like any other source.
/// A cached snapshot is reused until `--force`; there is no remote probe, so
/// refreshing is always an explicit act (and `--locked` never queries).
fn fetch_wikidata_source(
    client: &Client,
    definition: &SourceDefinition,
    cache_root: &Path,
    existing_state: Option<&SourceStateRecord>,
    options: &FetchOptions,
) -> Result<FetchedSource> {
    let file_name = definition.resolved_file_name();
    let local_path = cache_root.join("raw").join(&definition.id).join(&file_name);
    let cached_state = existing_state.filter(|state| {
        !options.force
            && local_path.exists()
            && definition
                .sha256
                .as_deref()
                .is_none_or(|pin| pin.eq_ignore_ascii_case(&state.sha256))
    });
    if let Some(state) = cached_state {
        return Ok(FetchedSource {
            definition: definition.clone(),
            resolved_url: definition.url.clone(),
            local_path,
            fetched_at: state.fetched_at.clone(),
            probe_version: state.probe_version.clone(),
            etag: None,
            last_modified: None,
            content_length: state.content_length,
            sha256: state.sha256.clone(),
            status: FetchStatus::SkippedUpToDate,
        });
    }
    if options.locked {
        bail!(
            "locked mode cannot query Wikidata: source {} has no cached snapshot matching its pin; refresh it with a non-locked fetch and commit the new sha256",
            definition.id
        );
    }

    let snapshot = crate::fetch_wikidata_snapshot(
        client,
        &definition.url,
        &definition.sparql_country_codes,
        &crate::WikidataFetchOptions::default(),
    )
    .with_context(|| format!("failed to fetch Wikidata snapshot for {}", definition.id))?;
    let bytes = snapshot.to_json_bytes()?;
    let sha256 = hex::encode(Sha256::digest(&bytes));
    verify_pin(definition, &sha256)?;

    let parent = local_path
        .parent()
        .ok_or_else(|| anyhow!("invalid local cache path {}", local_path.display()))?;
    fs::create_dir_all(parent).with_context(|| format!("failed to create {}", parent.display()))?;
    let tmp_path = local_path.with_extension("tmp");
    fs::write(&tmp_path, &bytes)
        .with_context(|| format!("failed to write {}", tmp_path.display()))?;
    fs::rename(&tmp_path, &local_path)
        .with_context(|| format!("failed to move {} into place", local_path.display()))?;

    Ok(FetchedSource {
        definition: definition.clone(),
        resolved_url: definition.url.clone(),
        local_path,
        fetched_at: now_utc_rfc3339()?,
        probe_version: Some(format!("{} entities", snapshot.entities.len())),
        etag: None,
        last_modified: None,
        content_length: Some(bytes.len() as u64),
        sha256,
        status: FetchStatus::Downloaded,
    })
}

/// Keep the original error as the root cause if cleanup also fails.
fn remove_rejected_file(path: &Path, error: anyhow::Error) -> anyhow::Error {
    match crate::remove_cached_file(path) {
        Ok(()) => error,
        Err(cleanup) => error.context(format!("cleanup also failed: {cleanup:#}")),
    }
}

/// Copies a `file://` source into the cache, hashing and validating it like a download.
fn copy_local_file(
    definition: &SourceDefinition,
    path: &str,
    tmp_path: &Path,
    max_bytes: u64,
) -> Result<(String, header::HeaderMap)> {
    let mut input =
        File::open(path).with_context(|| format!("failed to open local source file {path}"))?;
    let mut output = File::create(tmp_path)
        .with_context(|| format!("failed to create {}", tmp_path.display()))?;
    let mut hasher = Sha256::new();
    let mut prefix = Vec::with_capacity(8);
    let mut total = 0u64;
    let mut buffer = [0u8; 1024 * 1024];
    loop {
        let read = input
            .read(&mut buffer)
            .context("failed to read local source file")?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > max_bytes {
            drop(output);
            let error = anyhow!(
                "local source for {} exceeds the {max_bytes} byte limit",
                definition.id
            );
            return Err(remove_rejected_file(tmp_path, error));
        }
        if prefix.len() < 8 {
            let take = read.min(8 - prefix.len());
            prefix.extend_from_slice(&buffer[..take]);
        }
        hasher.update(&buffer[..read]);
        output.write_all(&buffer[..read])?;
    }
    output.flush()?;
    if let Err(error) = validate_downloaded_payload(definition, path, path, &prefix) {
        drop(output);
        return Err(remove_rejected_file(tmp_path, error));
    }
    Ok((hex::encode(hasher.finalize()), header::HeaderMap::new()))
}

/// Runs the configured converter and returns the SHA-256 of the produced GTFS zip.
fn convert_source(
    client: &Client,
    converter: &SourceConverter,
    raw_path: &Path,
    output_path: &Path,
    options: &FetchOptions,
) -> Result<String> {
    match converter {
        SourceConverter::CifGtfs { stations_url } => {
            let stations_path = raw_path.with_file_name("stations-reference.csv");
            let tmp = stations_path.with_extension("tmp");
            retry_with_backoff(
                MAX_DOWNLOAD_ATTEMPTS,
                options.retry_backoff,
                "cif-stations-reference",
                || plain_download_attempt(client, stations_url, &tmp, options.max_download_bytes),
            )?;
            fs::rename(&tmp, &stations_path)?;
            if let Some(parent) = output_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let summary = aetrain_cif::convert_cif_to_gtfs(
                raw_path,
                &stations_path,
                output_path,
                &aetrain_cif::ConvertOptions::default(),
            )?;
            eprintln!("cif conversion: {summary}");
            sha256_of_file(output_path)
        }
    }
}

/// Unauthenticated download of a small reference file.
fn plain_download_attempt(
    client: &Client,
    url: &str,
    tmp_path: &Path,
    max_bytes: u64,
) -> std::result::Result<(), AttemptError> {
    let mut response = client
        .get(url)
        .send()
        .map_err(|error| AttemptError::Transient(anyhow!(error.without_url())))?;
    let status = response.status();
    if !status.is_success() {
        let error = anyhow!("received error response {status} for {url}");
        return Err(if is_transient_status(status) {
            AttemptError::Transient(error)
        } else {
            AttemptError::Permanent(error)
        });
    }
    if response
        .content_length()
        .is_some_and(|length| length > max_bytes)
    {
        return Err(AttemptError::Permanent(anyhow!(
            "{url} announces more than the {max_bytes} byte limit"
        )));
    }
    let mut file =
        File::create(tmp_path).map_err(|error| AttemptError::Permanent(anyhow!(error)))?;
    // Read at most max+1 bytes so an oversized or unannounced body is detected
    // without buffering it.
    let copied = std::io::copy(
        &mut (&mut response).take(max_bytes.saturating_add(1)),
        &mut file,
    )
    .map_err(|error| AttemptError::Transient(anyhow!(error)))?;
    if copied > max_bytes {
        drop(file);
        let error = anyhow!("{url} exceeded the {max_bytes} byte download limit");
        return Err(AttemptError::Permanent(remove_rejected_file(
            tmp_path, error,
        )));
    }
    Ok(())
}

/// Outcome of one failed attempt: transient errors are retried, permanent ones are not.
enum AttemptError {
    Transient(anyhow::Error),
    Permanent(anyhow::Error),
}

/// Runs `operation` up to `attempts` times, sleeping `base_backoff * 2^n` between
/// transient failures. Permanent failures return immediately.
fn retry_with_backoff<T>(
    attempts: u32,
    base_backoff: Duration,
    source_id: &str,
    mut operation: impl FnMut() -> std::result::Result<T, AttemptError>,
) -> Result<T> {
    let mut attempt = 1;
    loop {
        match operation() {
            Ok(value) => return Ok(value),
            Err(AttemptError::Permanent(error)) => return Err(error),
            Err(AttemptError::Transient(error)) => {
                if attempt >= attempts {
                    return Err(error.context(format!(
                        "giving up on source {source_id} after {attempt} attempts"
                    )));
                }
                std::thread::sleep(base_backoff * 2u32.pow(attempt - 1));
                attempt += 1;
            }
        }
    }
}

fn is_transient_status(status: StatusCode) -> bool {
    status.is_server_error()
        || status == StatusCode::TOO_MANY_REQUESTS
        || status == StatusCode::REQUEST_TIMEOUT
}

/// One full download attempt: request, size check, streaming to `tmp_path`.
fn download_attempt(
    client: &Client,
    definition: &SourceDefinition,
    auth: Option<&ResolvedAuth>,
    download_url: &str,
    resolved_file_name: &str,
    tmp_path: &Path,
    max_bytes: u64,
) -> std::result::Result<(String, header::HeaderMap), AttemptError> {
    let response = build_request(client.get(download_url), definition, auth)
        .send()
        .map_err(|error| error.without_url())
        .with_context(|| format!("failed to download {download_url}"))
        .map_err(AttemptError::Transient)?;
    let status = response.status();
    if !status.is_success() {
        let error = anyhow!("received error response {status} for {download_url}");
        return Err(if is_transient_status(status) {
            AttemptError::Transient(error)
        } else {
            AttemptError::Permanent(error)
        });
    }
    let headers = response.headers().clone();
    if let Some(length) = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        && length > max_bytes
    {
        return Err(AttemptError::Permanent(anyhow!(
            "source {} announces {length} bytes, above the {max_bytes} byte limit",
            definition.id
        )));
    }

    // Some hosts require `Accept-Encoding: gzip` and may then wrap the file in a
    // gzip layer. Unwrap it only when the source asked for it: other hosts label
    // plain `.gz` files the same way, and those must be stored as they are.
    let mut body: Box<dyn Read> = if requests_gzip(definition)
        && headers
            .get(header::CONTENT_ENCODING)
            .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"gzip"))
    {
        Box::new(flate2::read::GzDecoder::new(response))
    } else {
        Box::new(response)
    };

    match stream_download_to_file(
        &mut body,
        definition,
        download_url,
        resolved_file_name,
        tmp_path,
        max_bytes,
    ) {
        Ok(sha256) => Ok((sha256, headers)),
        Err(StreamError::Read(error)) => Err(match crate::remove_cached_file(tmp_path) {
            Ok(()) => AttemptError::Transient(error),
            // Retrying a network failure must not mask a local filesystem error.
            Err(cleanup) => {
                AttemptError::Permanent(error.context(format!("cleanup also failed: {cleanup:#}")))
            }
        }),
        Err(StreamError::Fatal(error)) => Err(AttemptError::Permanent(remove_rejected_file(
            tmp_path, error,
        ))),
    }
}

enum StreamError {
    /// Network read failure; worth retrying.
    Read(anyhow::Error),
    /// Validation, size or local I/O failure; retrying cannot help.
    Fatal(anyhow::Error),
}

fn stream_download_to_file(
    response: &mut impl Read,
    definition: &SourceDefinition,
    resolved_url: &str,
    resolved_file_name: &str,
    path: &Path,
    max_bytes: u64,
) -> std::result::Result<String, StreamError> {
    let fatal = |error: anyhow::Error| StreamError::Fatal(error);
    let mut file = File::create(path)
        .with_context(|| format!("failed to create {}", path.display()))
        .map_err(fatal)?;
    let mut hasher = Sha256::new();
    let mut prefix = Vec::with_capacity(8);
    let mut payload_validated = false;
    let mut total = 0u64;
    let mut buffer = [0u8; 1024 * 1024];

    loop {
        let read = response
            .read(&mut buffer)
            .context("failed to read response body")
            .map_err(StreamError::Read)?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > max_bytes {
            return Err(StreamError::Fatal(anyhow!(
                "source {} exceeded the {max_bytes} byte download limit",
                definition.id
            )));
        }

        if prefix.len() < 8 {
            let remaining = 8 - prefix.len();
            let take = read.min(remaining);
            prefix.extend_from_slice(&buffer[..take]);
        }

        if !payload_validated && prefix.len() >= 4 {
            validate_downloaded_payload(definition, resolved_url, resolved_file_name, &prefix)
                .map_err(fatal)?;
            payload_validated = true;
        }

        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read])
            .with_context(|| format!("failed to write {}", path.display()))
            .map_err(fatal)?;
    }

    if !payload_validated {
        validate_downloaded_payload(definition, resolved_url, resolved_file_name, &prefix)
            .map_err(fatal)?;
    }

    file.flush()
        .with_context(|| format!("failed to flush {}", path.display()))
        .map_err(fatal)?;
    Ok(hex::encode(hasher.finalize()))
}

/// Whether the source's static headers ask the server for gzip encoding.
fn requests_gzip(definition: &SourceDefinition) -> bool {
    definition
        .request_headers
        .iter()
        .any(|(name, value)| name.eq_ignore_ascii_case("accept-encoding") && value.contains("gzip"))
}

/// Applies static request headers and credentials to a request.
fn build_request(
    mut request: reqwest::blocking::RequestBuilder,
    definition: &SourceDefinition,
    auth: Option<&ResolvedAuth>,
) -> reqwest::blocking::RequestBuilder {
    for (name, value) in &definition.request_headers {
        request = request.header(name.as_str(), value.as_str());
    }
    match auth {
        Some(auth) => auth.apply(request),
        None => request,
    }
}

fn probe_remote_state(
    client: &Client,
    url: &str,
    request_headers: &std::collections::BTreeMap<String, String>,
    auth: Option<&ResolvedAuth>,
) -> Result<RemoteSourceState> {
    let mut request = client.head(url);
    for (name, value) in request_headers {
        request = request.header(name.as_str(), value.as_str());
    }
    if let Some(auth) = auth {
        request = auth.apply(request);
    }
    let response = request
        .send()
        .map_err(|error| error.without_url())
        .with_context(|| format!("failed to probe {}", url))?;
    if response.status() != StatusCode::OK {
        return Ok(RemoteSourceState::default());
    }

    Ok(RemoteSourceState {
        probe_version: None,
        etag: header_to_string(response.headers(), header::ETAG),
        last_modified: header_to_string(response.headers(), header::LAST_MODIFIED),
        content_length: response
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok()),
    })
}

fn is_up_to_date(
    existing: &SourceStateRecord,
    remote: &RemoteSourceState,
    definition: &SourceDefinition,
    resolved_url: &str,
    resolved_file_name: &str,
) -> bool {
    if existing.configured_url != definition.url
        || existing.resolved_url != resolved_url
        || existing.file_name != resolved_file_name
    {
        return false;
    }

    if !definition.probe {
        // No HEAD probe (quota-limited source): reuse the cache until it ages out.
        return match definition.refresh_after_hours {
            None => true,
            Some(hours) => {
                OffsetDateTime::parse(&existing.fetched_at, &Rfc3339).is_ok_and(|fetched| {
                    OffsetDateTime::now_utc() - fetched < time::Duration::hours(hours as i64)
                })
            }
        };
    }

    if let Some(remote_probe_version) = &remote.probe_version {
        return existing.probe_version.as_ref() == Some(remote_probe_version);
    }

    match (&remote.etag, &existing.etag) {
        (Some(remote), Some(existing)) => return remote == existing,
        (Some(_), None) => return false,
        _ => {}
    }

    matches!(
        (&remote.last_modified, &existing.last_modified, remote.content_length, existing.content_length),
        (Some(remote_modified), Some(existing_modified), Some(remote_len), Some(existing_len))
            if remote_modified == existing_modified && remote_len == existing_len
    )
}

fn resolve_download_source(
    client: &Client,
    definition: &SourceDefinition,
) -> Result<ResolvedRemoteSource> {
    match definition.resolver.as_ref() {
        Some(SourceResolver::DirectoryListingCascade { index_url, steps }) => {
            resolve_directory_listing_cascade(client, index_url, steps)
        }
        Some(SourceResolver::HtmlLatestMatch {
            page_url,
            href_pattern,
            timetable_year,
        }) => resolve_html_latest_match(client, page_url, href_pattern, *timetable_year),
        Some(SourceResolver::UdataLatestResource {
            dataset_api_url,
            format,
            title_pattern,
            url_pattern,
        }) => resolve_udata_latest_resource(
            client,
            dataset_api_url,
            format.as_deref(),
            title_pattern.as_deref(),
            url_pattern.as_deref(),
        ),
        Some(SourceResolver::CkanLatestResource {
            package_show_url,
            format,
            name_pattern,
            url_pattern,
        }) => resolve_ckan_latest_resource(
            client,
            package_show_url,
            format.as_deref(),
            name_pattern.as_deref(),
            url_pattern.as_deref(),
        ),
        None => Ok(ResolvedRemoteSource {
            download_url: definition.url.clone(),
            resolver_version: None,
        }),
    }
}

fn resolve_directory_listing_cascade(
    client: &Client,
    index_url: &str,
    steps: &[DirectoryListingStep],
) -> Result<ResolvedRemoteSource> {
    if steps.is_empty() {
        bail!("directory listing resolver requires at least one step");
    }

    let mut current_url = Url::parse(index_url)
        .with_context(|| format!("invalid directory listing index URL {index_url}"))?;
    let mut latest_href = None;

    for step in steps {
        let response = client
            .get(current_url.clone())
            .send()
            .with_context(|| format!("failed to fetch directory listing {}", current_url))?
            .error_for_status()
            .with_context(|| format!("received error response for {}", current_url))?;
        let html = response
            .text()
            .context("failed to read directory listing response body")?;
        let (next_url, href) = select_latest_href(
            &current_url,
            &html,
            &step.href_pattern,
            step.timetable_year.then(today_utc),
        )?;
        current_url = next_url;
        latest_href = Some(href);
    }

    Ok(ResolvedRemoteSource {
        download_url: current_url.to_string(),
        resolver_version: latest_href.or_else(|| Some(current_url.to_string())),
    })
}

fn resolve_html_latest_match(
    client: &Client,
    page_url: &str,
    href_pattern: &str,
    timetable_year: bool,
) -> Result<ResolvedRemoteSource> {
    let current_url = Url::parse(page_url)
        .with_context(|| format!("invalid HTML resolver page URL {page_url}"))?;
    let response = client
        .get(current_url.clone())
        .send()
        .with_context(|| format!("failed to fetch HTML resolver page {}", current_url))?
        .error_for_status()
        .with_context(|| format!("received error response for {}", current_url))?;
    let html = response
        .text()
        .context("failed to read HTML resolver response body")?;
    let (next_url, href) = select_latest_href(
        &current_url,
        &html,
        href_pattern,
        timetable_year.then(today_utc),
    )?;
    Ok(ResolvedRemoteSource {
        download_url: next_url.to_string(),
        resolver_version: Some(href),
    })
}

fn resolve_udata_latest_resource(
    client: &Client,
    dataset_api_url: &str,
    format: Option<&str>,
    title_pattern: Option<&str>,
    url_pattern: Option<&str>,
) -> Result<ResolvedRemoteSource> {
    let payload = client
        .get(dataset_api_url)
        .send()
        .with_context(|| format!("failed to fetch udata dataset {}", dataset_api_url))?
        .error_for_status()
        .with_context(|| format!("received error response for {}", dataset_api_url))?
        .text()
        .context("failed to read udata dataset response body")?;
    let payload = serde_json::from_str::<UdataDatasetPayload>(&payload)
        .context("failed to parse udata dataset JSON")?;

    let resource = select_udata_resource(&payload.resources, format, title_pattern, url_pattern)?;
    Ok(ResolvedRemoteSource {
        download_url: resource.url.clone(),
        resolver_version: resource
            .last_modified
            .clone()
            .or_else(|| resource.created_at.clone())
            .or_else(|| Some(resource.url.clone())),
    })
}

fn resolve_ckan_latest_resource(
    client: &Client,
    package_show_url: &str,
    format: Option<&str>,
    name_pattern: Option<&str>,
    url_pattern: Option<&str>,
) -> Result<ResolvedRemoteSource> {
    let payload = client
        .get(package_show_url)
        .send()
        .with_context(|| format!("failed to fetch CKAN package {}", package_show_url))?
        .error_for_status()
        .with_context(|| format!("received error response for {}", package_show_url))?
        .text()
        .context("failed to read CKAN package response body")?;
    let payload = serde_json::from_str::<CkanPackagePayload>(&payload)
        .context("failed to parse CKAN package JSON")?;

    let resource =
        select_ckan_resource(&payload.result.resources, format, name_pattern, url_pattern)?;
    Ok(ResolvedRemoteSource {
        download_url: resource.url.clone(),
        resolver_version: resource
            .last_modified
            .clone()
            .or_else(|| resource.created.clone())
            .or_else(|| Some(resource.url.clone())),
    })
}

/// Days the resolver looks ahead when deciding which timetable year is in
/// effect: more than the 14-day service-horizon release gate plus a weekly
/// refresh interval, so the switch happens on the last refresh that would
/// otherwise fail the horizon gate.
pub(crate) const TIMETABLE_YEAR_LOOKAHEAD_DAYS: i64 = 21;

fn today_utc() -> time::Date {
    OffsetDateTime::now_utc().date()
}

/// The European timetable year runs from the second Sunday of December of
/// the previous year (e.g. timetable 2027 starts on 2026-12-13). Returns the
/// year in effect `TIMETABLE_YEAR_LOOKAHEAD_DAYS` after `today`.
pub(crate) fn timetable_year_in_effect(today: time::Date) -> i32 {
    let date = today + time::Duration::days(TIMETABLE_YEAR_LOOKAHEAD_DAYS);
    let year = date.year();
    let first_of_december =
        time::Date::from_calendar_date(year, time::Month::December, 1).expect("valid date");
    let days_to_sunday = (7 - first_of_december.weekday().number_days_from_sunday()) % 7;
    let change_day = first_of_december + time::Duration::days(i64::from(days_to_sunday) + 7);
    if date >= change_day { year + 1 } else { year }
}

fn select_latest_href(
    base_url: &Url,
    html: &str,
    href_pattern: &str,
    timetable_year_today: Option<time::Date>,
) -> Result<(Url, String)> {
    // `data-download` covers portals (data.oebb.at) that put the file link on
    // a button attribute instead of an anchor.
    let href_regex = Regex::new(r#"(?:href|data-download)="([^"]+)""#)
        .context("invalid href extraction regex")?;
    let pattern = Regex::new(href_pattern)
        .with_context(|| format!("invalid directory listing href pattern {href_pattern}"))?;

    let mut matches = href_regex
        .captures_iter(html)
        .filter_map(|capture| capture.get(1).map(|m| m.as_str().to_string()))
        .filter(|href| pattern.is_match(href))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    if let Some(today) = timetable_year_today {
        if pattern.capture_names().all(|name| name != Some("year")) {
            bail!("timetable_year resolver pattern {href_pattern} must capture (?P<year>...)");
        }
        let in_effect = timetable_year_in_effect(today);
        let year_of = |href: &str| {
            pattern
                .captures(href)
                .and_then(|captures| captures.name("year"))
                .and_then(|year| year.as_str().parse::<i32>().ok())
        };
        // Skip timetable years that have not started yet, unless nothing
        // else matches (then the newest published year is still the best).
        if matches
            .iter()
            .any(|href| year_of(href).is_some_and(|year| year <= in_effect))
        {
            matches.retain(|href| year_of(href).is_some_and(|year| year <= in_effect));
        }
        // Rank by year first: the file names of different years need not
        // sort chronologically.
        matches.sort_by_key(|href| year_of(href));
        let newest_year = matches.last().and_then(|href| year_of(href));
        matches.retain(|href| year_of(href) == newest_year);
    }
    // Rank by the last path segment (the file or directory name), not the whole
    // href: CKAN-style links start with random dataset/resource UUIDs, which
    // made a full-string sort pick an arbitrary (often months-old) file.
    matches.sort_by(|a, b| {
        let name = |href: &str| {
            href.trim_end_matches('/')
                .rsplit('/')
                .next()
                .map(str::to_string)
        };
        name(a).cmp(&name(b)).then_with(|| a.cmp(b))
    });

    let href = matches
        .pop()
        .ok_or_else(|| anyhow!("no matching href found for pattern {href_pattern}"))?;
    let joined = base_url
        .join(&href)
        .with_context(|| format!("failed to resolve href {href} against {base_url}"))?;
    Ok((joined, href))
}

fn select_udata_resource<'a>(
    resources: &'a [UdataResource],
    format: Option<&str>,
    title_pattern: Option<&str>,
    url_pattern: Option<&str>,
) -> Result<&'a UdataResource> {
    let title_regex = compile_optional_regex(title_pattern)?;
    let url_regex = compile_optional_regex(url_pattern)?;

    let mut matches = resources
        .iter()
        .filter(|resource| {
            matches_format(resource.format.as_deref(), format)
                && matches_optional_regex(
                    resource.title.as_deref().unwrap_or_default(),
                    title_regex.as_ref(),
                )
                && matches_optional_regex(resource.url.as_str(), url_regex.as_ref())
        })
        .collect::<Vec<_>>();
    matches.sort_by_key(|resource| {
        (
            resource.last_modified.clone(),
            resource.created_at.clone(),
            resource.title.clone(),
            Some(resource.url.clone()),
        )
    });

    matches
        .pop()
        .ok_or_else(|| anyhow!("no matching udata resource found"))
}

fn select_ckan_resource<'a>(
    resources: &'a [CkanResource],
    format: Option<&str>,
    name_pattern: Option<&str>,
    url_pattern: Option<&str>,
) -> Result<&'a CkanResource> {
    let name_regex = compile_optional_regex(name_pattern)?;
    let url_regex = compile_optional_regex(url_pattern)?;

    let mut matches = resources
        .iter()
        .filter(|resource| {
            matches_format(resource.format.as_deref(), format)
                && matches_optional_regex(
                    resource.name.as_deref().unwrap_or_default(),
                    name_regex.as_ref(),
                )
                && matches_optional_regex(resource.url.as_str(), url_regex.as_ref())
        })
        .collect::<Vec<_>>();
    matches.sort_by_key(|resource| {
        (
            resource.last_modified.clone(),
            resource.created.clone(),
            resource.name.clone(),
            Some(resource.url.clone()),
        )
    });

    matches
        .pop()
        .ok_or_else(|| anyhow!("no matching CKAN resource found"))
}

fn compile_optional_regex(pattern: Option<&str>) -> Result<Option<Regex>> {
    pattern
        .map(|value| Regex::new(value).with_context(|| format!("invalid regex pattern {value}")))
        .transpose()
}

fn matches_optional_regex(value: &str, regex: Option<&Regex>) -> bool {
    regex.is_none_or(|pattern| pattern.is_match(value))
}

fn matches_format(candidate: Option<&str>, expected: Option<&str>) -> bool {
    expected.is_none_or(|format| candidate.is_some_and(|value| value.eq_ignore_ascii_case(format)))
}

fn validate_downloaded_payload(
    definition: &SourceDefinition,
    resolved_url: &str,
    resolved_file_name: &str,
    bytes: &[u8],
) -> Result<()> {
    let expects_zip = matches!(definition.kind, SourceKind::Gtfs)
        || resolved_file_name.ends_with(".zip")
        || resolved_url.ends_with(".zip");
    if expects_zip && !is_zip_payload(bytes) {
        bail!(
            "downloaded payload for {} from {} is not a ZIP archive",
            definition.id,
            resolved_url
        );
    }

    Ok(())
}

fn is_zip_payload(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(b"PK\x05\x06")
        || bytes.starts_with(b"PK\x07\x08")
}

fn probe_source_version(client: &Client, url: &str) -> Result<Option<String>> {
    let response = client
        .get(url)
        .send()
        .with_context(|| format!("failed to probe version at {}", url))?
        .error_for_status()
        .with_context(|| format!("received error response from {}", url))?;
    let payload = response
        .text()
        .context("failed to read probe response body")?;
    let payload: Value = serde_json::from_str(&payload).context("failed to parse probe JSON")?;
    let metas = payload.get("metas");
    let metas_default = metas.and_then(|value| value.get("default"));

    Ok(payload
        .get("modified")
        .and_then(Value::as_str)
        .or_else(|| payload.get("data_processed").and_then(Value::as_str))
        .or_else(|| {
            metas
                .and_then(|value| value.get("data_processed"))
                .and_then(Value::as_str)
        })
        .or_else(|| {
            metas
                .and_then(|value| value.get("metadata_processed"))
                .and_then(Value::as_str)
        })
        .or_else(|| {
            metas_default
                .and_then(|value| value.get("modified"))
                .and_then(Value::as_str)
        })
        .or_else(|| {
            metas_default
                .and_then(|value| value.get("data_processed"))
                .and_then(Value::as_str)
        })
        .or_else(|| {
            metas_default
                .and_then(|value| value.get("metadata_processed"))
                .and_then(Value::as_str)
        })
        .map(ToString::to_string))
}

fn save_registry(cache_root: &Path, registry: &SourceStateRegistry) -> Result<()> {
    let path = cache_root.join(SOURCE_STATE_FILE);
    let json =
        serde_json::to_string_pretty(registry).context("failed to serialize source state")?;
    publish_text_atomically(&path, &json)
}

fn upsert_registry_state(states: &mut Vec<SourceStateRecord>, next: SourceStateRecord) {
    if let Some(existing) = states
        .iter_mut()
        .find(|state| state.source_id == next.source_id)
    {
        *existing = next;
    } else {
        states.push(next);
    }
    states.sort_by(|left, right| left.source_id.cmp(&right.source_id));
}

fn header_to_string(headers: &header::HeaderMap, name: header::HeaderName) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(ToString::to_string)
}

fn now_utc_rfc3339() -> Result<String> {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .context("failed to format timestamp")
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_domain::ServiceClass;

    #[test]
    fn rejected_file_cleanup_preserves_primary_error_and_reports_io_failures() -> Result<()> {
        let path = crate::test_util::unique_temp_path("aetrain-download-cleanup");
        fs::create_dir(&path)?;
        let error = remove_rejected_file(&path, anyhow!("bad pin"));
        fs::remove_dir(&path)?;
        assert_eq!(error.root_cause().to_string(), "bad pin");
        assert!(format!("{error:#}").contains("failed to remove cache file"));

        let missing = remove_rejected_file(&path, anyhow!("bad pin"));
        assert_eq!(missing.to_string(), "bad pin");
        fs::write(&path, b"incomplete")?;
        assert_eq!(
            remove_rejected_file(&path, anyhow!("bad pin")).to_string(),
            "bad pin"
        );
        assert!(!path.exists());
        Ok(())
    }

    fn source() -> SourceDefinition {
        SourceDefinition {
            id: "sncf-fr-gtfs".to_string(),
            kind: crate::SourceKind::Gtfs,
            country_code: "FR".to_string(),
            adapter: "sncf_fr".to_string(),
            url: "https://example.invalid/gtfs.zip".to_string(),
            file_name: Some("gtfs.zip".to_string()),
            version_probe_url: None,
            active: true,
            resolver: None,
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
        }
    }

    #[test]
    fn remote_etag_takes_precedence_for_update_detection() {
        let existing = SourceStateRecord {
            source_id: "sncf-fr-gtfs".to_string(),
            configured_url: source().url.clone(),
            resolved_url: source().url.clone(),
            file_name: "gtfs.zip".to_string(),
            local_path: "data/cache/raw/sncf-fr-gtfs/gtfs.zip".to_string(),
            fetched_at: "2026-05-07T19:00:00Z".to_string(),
            probe_version: None,
            etag: Some("\"abc\"".to_string()),
            last_modified: Some("Wed, 06 May 2026 19:54:09 GMT".to_string()),
            content_length: Some(10),
            sha256: "deadbeef".to_string(),
        };
        let remote = RemoteSourceState {
            probe_version: None,
            etag: Some("\"abc\"".to_string()),
            last_modified: Some("Thu, 07 May 2026 19:54:09 GMT".to_string()),
            content_length: Some(20),
        };

        assert!(is_up_to_date(
            &existing,
            &remote,
            &source(),
            &source().url,
            "gtfs.zip",
        ));
    }

    #[test]
    fn directory_listing_selector_picks_latest_matching_href() {
        let base = Url::parse("https://example.invalid/archive/").expect("base URL should parse");
        let html = r#"
            <html><body>
                <a href="2024/">2024/</a>
                <a href="2025/">2025/</a>
            </body></html>
        "#;

        let (url, href) =
            select_latest_href(&base, html, r"^20\d{2}/$", None).expect("href should resolve");
        assert_eq!(href, "2025/");
        assert_eq!(url.as_str(), "https://example.invalid/archive/2025/");
    }

    #[test]
    fn selector_can_pick_latest_absolute_zip_href_from_html_page() {
        let base = Url::parse("https://example.invalid/page").expect("base URL should parse");
        let html = r#"
            <html><body>
                <a href="https://cdn.example.invalid/gtfs_20260501.zip">older</a>
                <a href="https://cdn.example.invalid/gtfs_20260508.zip">newer</a>
            </body></html>
        "#;

        let (url, href) = select_latest_href(
            &base,
            html,
            r"^https://cdn\.example\.invalid/gtfs_\d{8}\.zip$",
            None,
        )
        .expect("href should resolve");
        assert_eq!(href, "https://cdn.example.invalid/gtfs_20260508.zip");
        assert_eq!(
            url.as_str(),
            "https://cdn.example.invalid/gtfs_20260508.zip"
        );
    }

    #[test]
    fn selector_ranks_by_file_name_not_by_leading_uuids() {
        let base = Url::parse("https://example.invalid/page").expect("base URL should parse");
        let html = r#"
            <a href="https://example.invalid/dataset/ffff-1/resource/ffff-2/download/gtfs_fp2026_20260620.zip">old</a>
            <a href="https://example.invalid/dataset/aaaa-1/resource/aaaa-2/download/gtfs_fp2026_20261202.zip">new</a>
        "#;
        let (_, href) = select_latest_href(&base, html, r"gtfs_fp2026_\d{8}\.zip$", None)
            .expect("href should resolve");
        assert!(href.ends_with("gtfs_fp2026_20261202.zip"), "{href}");
    }

    #[test]
    fn timetable_year_switches_three_weeks_before_the_december_change() {
        use time::macros::date;
        // Timetable 2027 starts on Sunday 2026-12-13.
        assert_eq!(timetable_year_in_effect(date!(2026 - 11 - 21)), 2026);
        assert_eq!(timetable_year_in_effect(date!(2026 - 11 - 22)), 2027);
        assert_eq!(timetable_year_in_effect(date!(2026 - 12 - 05)), 2027);
        assert_eq!(timetable_year_in_effect(date!(2027 - 06 - 01)), 2027);
        // Timetable 2028 starts on Sunday 2027-12-12.
        assert_eq!(timetable_year_in_effect(date!(2027 - 11 - 20)), 2027);
        assert_eq!(timetable_year_in_effect(date!(2027 - 11 - 21)), 2028);
    }

    #[test]
    fn timetable_year_selector_skips_years_not_yet_in_effect() {
        use time::macros::date;
        let base = Url::parse("https://data.example.invalid/dataset/?q=gtfs2020")
            .expect("base URL should parse");
        let html = r#"
            <a href="/dataset/timetable-2026-gtfs2020">2026</a>
            <a href="/dataset/timetable-2027-gtfs2020">2027</a>
            <a href="/dataset/timetable-2027-gtfs2020">2027 again</a>
        "#;
        let pattern = r"^/dataset/timetable-(?P<year>\d{4})-gtfs2020$";
        // Summer 2026: 2027 is published early but not in effect yet.
        let (_, href) = select_latest_href(&base, html, pattern, Some(date!(2026 - 08 - 01)))
            .expect("href should resolve");
        assert_eq!(href, "/dataset/timetable-2026-gtfs2020");
        // Early December: the next year takes over before the horizon runs out.
        let (url, href) = select_latest_href(&base, html, pattern, Some(date!(2026 - 12 - 05)))
            .expect("href should resolve");
        assert_eq!(href, "/dataset/timetable-2027-gtfs2020");
        assert_eq!(
            url.as_str(),
            "https://data.example.invalid/dataset/timetable-2027-gtfs2020"
        );
        // Only a future year published: still better than nothing.
        let only_future = r#"<a href="/dataset/timetable-2028-gtfs2020">2028</a>"#;
        let (_, href) =
            select_latest_href(&base, only_future, pattern, Some(date!(2026 - 08 - 01)))
                .expect("href should resolve");
        assert_eq!(href, "/dataset/timetable-2028-gtfs2020");
        // A pattern without a year group is a manifest error.
        assert!(
            select_latest_href(&base, html, r"timetable", Some(date!(2026 - 08 - 01))).is_err()
        );
    }

    #[test]
    fn selector_reads_data_download_attributes() {
        use time::macros::date;
        let base = Url::parse("https://data.example.invalid/datensaetze").expect("base URL");
        let html = r#"
            <details data-download="https://static.example.invalid/GTFS_Fahrplan_2026.zip">
            <details data-download="https://static.example.invalid/GTFS_Fahrplan_2027.zip">
        "#;
        let pattern = r"/GTFS_Fahrplan_(?P<year>\d{4})\.zip$";
        let (_, href) = select_latest_href(&base, html, pattern, Some(date!(2026 - 07 - 01)))
            .expect("href should resolve");
        assert!(href.ends_with("GTFS_Fahrplan_2026.zip"), "{href}");
        let (_, href) = select_latest_href(&base, html, pattern, Some(date!(2026 - 12 - 01)))
            .expect("href should resolve");
        assert!(href.ends_with("GTFS_Fahrplan_2027.zip"), "{href}");
    }

    #[test]
    fn udata_selector_prefers_latest_matching_zip_resource() {
        let resources = vec![
            UdataResource {
                title: Some("gtfs-20260429-20260712.zip".to_string()),
                format: Some("zip".to_string()),
                url: "https://example.invalid/gtfs-20260429.zip".to_string(),
                created_at: Some("2026-04-30T05:55:34+00:00".to_string()),
                last_modified: Some("2026-04-30T05:55:34+00:00".to_string()),
            },
            UdataResource {
                title: Some("gtfs-20260506-20260712.zip".to_string()),
                format: Some("zip".to_string()),
                url: "https://example.invalid/gtfs-20260506.zip".to_string(),
                created_at: Some("2026-05-07T04:33:13+00:00".to_string()),
                last_modified: Some("2026-05-07T04:33:17+00:00".to_string()),
            },
        ];

        let resource =
            select_udata_resource(&resources, Some("zip"), Some(r"^gtfs-.*\.zip$"), None)
                .expect("resource should resolve");
        assert_eq!(resource.url, "https://example.invalid/gtfs-20260506.zip");
    }

    #[test]
    fn gtfs_zip_validation_rejects_html_payloads() {
        let result = validate_downloaded_payload(
            &source(),
            "https://example.invalid/gtfs.zip",
            "gtfs.zip",
            b"<html>not a zip</html>",
        );

        assert!(result.is_err());
    }

    const PIN_OF_ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn manifest_with(sources: Vec<SourceDefinition>) -> SourceManifest {
        SourceManifest {
            dataset_id: "test".to_string(),
            schema_version: 1,
            description: String::new(),
            default_target_id: None,
            sources,
            targets: Vec::new(),
        }
    }

    fn fetched(definition: SourceDefinition, sha256: &str) -> FetchedSource {
        FetchedSource {
            resolved_url: definition.url.clone(),
            definition,
            local_path: PathBuf::from("unused"),
            fetched_at: "2026-01-01T00:00:00Z".to_string(),
            probe_version: None,
            etag: Some("\"e\"".to_string()),
            last_modified: None,
            content_length: None,
            sha256: sha256.to_string(),
            status: FetchStatus::Downloaded,
        }
    }

    #[test]
    fn verify_cached_sources_checks_pin_and_lock() {
        let dir =
            std::env::temp_dir().join(format!("aetrain-verify-cached-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("abc.bin");
        fs::write(&file, b"abc").unwrap();
        let lock_path = dir.join("sources.lock.toml");

        let mut definition = source();
        definition.sha256 = Some(PIN_OF_ABC.to_string());
        let mut source = fetched(definition, PIN_OF_ABC);
        source.local_path = file.clone();
        let mut lock = SourcesLock::default();
        lock.upsert(source.to_lock_entry());
        lock.save(&lock_path).unwrap();
        assert!(verify_cached_sources(std::slice::from_ref(&source), &lock_path).is_ok());

        // Tampered cache file is detected even though the recorded state is fine.
        fs::write(&file, b"abd").unwrap();
        let err = verify_cached_sources(std::slice::from_ref(&source), &lock_path).unwrap_err();
        assert!(err.to_string().contains("sha256 mismatch"), "{err}");

        // Unpinned sources are rejected.
        fs::write(&file, b"abc").unwrap();
        source.definition.sha256 = None;
        let err = verify_cached_sources(&[source], &lock_path).unwrap_err();
        assert!(err.to_string().contains("requires a sha256 pin"), "{err}");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn pin_mismatch_names_the_source() {
        let mut definition = source();
        definition.sha256 = Some(PIN_OF_ABC.to_string());
        assert!(verify_pin(&definition, PIN_OF_ABC).is_ok());
        assert!(verify_pin(&definition, &PIN_OF_ABC.to_uppercase()).is_ok());
        let error = verify_pin(&definition, &"0".repeat(64))
            .unwrap_err()
            .to_string();
        assert!(error.contains("sncf-fr-gtfs"), "{error}");
        assert!(error.contains("mismatch"), "{error}");

        definition.sha256 = Some("not-hex".to_string());
        assert!(verify_pin(&definition, PIN_OF_ABC).is_err());
        definition.sha256 = None;
        assert!(verify_pin(&definition, "anything").is_ok());
    }

    #[test]
    fn locked_mode_requires_every_source_pinned() {
        let mut pinned = source();
        pinned.sha256 = Some(PIN_OF_ABC.to_string());
        let mut unpinned = source();
        unpinned.id = "other-source".to_string();
        assert!(require_pinned(&manifest_with(vec![pinned.clone()])).is_ok());
        let error = require_pinned(&manifest_with(vec![pinned, unpinned]))
            .unwrap_err()
            .to_string();
        assert!(error.contains("other-source"), "{error}");
        assert!(!error.contains("sncf-fr-gtfs"), "{error}");
    }

    #[test]
    fn lock_file_round_trips_and_verifies() {
        let dir = crate::test_util::unique_temp_path("aetrain-lock-test");
        let path = dir.join("sources.lock.toml");
        let mut lock = SourcesLock::default();
        lock.upsert(fetched(source(), PIN_OF_ABC).to_lock_entry());
        lock.save(&path).expect("lock should save");
        let loaded = SourcesLock::load(&path).expect("lock should load");
        assert_eq!(loaded, lock);

        assert!(verify_against_lock(&[fetched(source(), PIN_OF_ABC)], &loaded).is_ok());
        let error = verify_against_lock(&[fetched(source(), &"1".repeat(64))], &loaded)
            .unwrap_err()
            .to_string();
        assert!(error.contains("sncf-fr-gtfs"), "{error}");
        let mut missing = source();
        missing.id = "unlisted".to_string();
        assert!(verify_against_lock(&[fetched(missing, PIN_OF_ABC)], &loaded).is_err());
        fs::remove_dir_all(dir).expect("remove test lock directory");
    }

    #[test]
    fn stream_hashes_content_and_enforces_size_cap() {
        let mut definition = source();
        definition.kind = SourceKind::Supplementary;
        definition.file_name = Some("data.bin".to_string());
        let path = crate::test_util::unique_temp_path("aetrain-stream-test");

        let mut body: &[u8] = b"abc";
        let sha = stream_download_to_file(
            &mut body,
            &definition,
            "https://x/data.bin",
            "data.bin",
            &path,
            10,
        )
        .unwrap_or_else(|_| panic!("stream should succeed"));
        assert_eq!(sha, PIN_OF_ABC);

        let mut body: &[u8] = b"abcdefghijkl";
        let result = stream_download_to_file(
            &mut body,
            &definition,
            "https://x/data.bin",
            "data.bin",
            &path,
            10,
        );
        assert!(matches!(result, Err(StreamError::Fatal(_))));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn retries_only_transient_failures() {
        let mut calls = 0;
        let value = retry_with_backoff(3, Duration::ZERO, "s", || {
            calls += 1;
            if calls < 3 {
                Err(AttemptError::Transient(anyhow!("flaky")))
            } else {
                Ok(7)
            }
        })
        .expect("third attempt succeeds");
        assert_eq!((value, calls), (7, 3));

        let mut calls = 0;
        let result: Result<()> = retry_with_backoff(3, Duration::ZERO, "s", || {
            calls += 1;
            Err(AttemptError::Transient(anyhow!("down")))
        });
        assert!(result.is_err());
        assert_eq!(calls, 3);

        let mut calls = 0;
        let result: Result<()> = retry_with_backoff(3, Duration::ZERO, "s", || {
            calls += 1;
            Err(AttemptError::Permanent(anyhow!("404")))
        });
        assert!(result.is_err());
        assert_eq!(calls, 1);
    }
}

#[cfg(test)]
mod auth_tests {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::{Arc, Mutex},
    };

    use super::*;
    use crate::SourceAuth;

    const SECRET: &str = "s3cr3t-key-value";

    fn gtfs_source(id: &str, url: &str) -> SourceDefinition {
        SourceDefinition {
            id: id.to_string(),
            kind: SourceKind::Gtfs,
            country_code: "XX".to_string(),
            adapter: "gtfs_basic".to_string(),
            url: url.to_string(),
            file_name: Some(format!("{id}.zip")),
            version_probe_url: None,
            active: true,
            resolver: None,
            role: Some("schedule".to_string()),
            include_service_classes: Vec::new(),
            notes: None,
            sha256: None,
            auth: None,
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

    fn manifest(source: SourceDefinition) -> SourceManifest {
        SourceManifest {
            dataset_id: "test".to_string(),
            schema_version: 1,
            description: String::new(),
            default_target_id: None,
            sources: vec![source],
            targets: Vec::new(),
        }
    }

    fn options(env: PipelineEnv) -> FetchOptions {
        FetchOptions {
            lock_path: None,
            retry_backoff: Duration::from_millis(1),
            env,
            ..FetchOptions::default()
        }
    }

    /// Serves `body` with `status` to every connection; records request heads.
    fn serve(status: &'static str, body: Vec<u8>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("addr");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_thread = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    head.push_str(&line);
                }
                seen_thread.lock().unwrap().push(head.clone());
                let is_head = head.starts_with("HEAD");
                let response = format!(
                    "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                if !is_head {
                    let _ = stream.write_all(&body);
                }
            }
        });
        (format!("http://{address}"), seen)
    }

    fn tiny_zip() -> Vec<u8> {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            writer
                .start_file("a.txt", zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"hello").unwrap();
            writer.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn query_credential_is_sent_but_never_persisted() {
        let (base, seen) = serve("200 OK", tiny_zip());
        let mut source = gtfs_source("q", &format!("{base}/feed.zip"));
        source.auth = Some(SourceAuth::Query {
            param: "key".to_string(),
            env: "TEST_KEY".to_string(),
        });
        let cache = crate::test_util::unique_temp_path("aetrain-auth-cache");
        let lock = cache.join("lock.toml");
        let mut opts = options(PipelineEnv::from_pairs(&[("TEST_KEY", SECRET)]));
        opts.lock_path = Some(lock.clone());
        fs::create_dir_all(&cache).unwrap();
        let fetched = fetch_sources_with_options(&manifest(source), &cache, &opts).unwrap();
        assert_eq!(fetched.len(), 1);
        assert!(
            seen.lock()
                .unwrap()
                .iter()
                .any(|head| head.contains(&format!("key={SECRET}"))),
            "credential must reach the server"
        );
        assert!(!fetched[0].resolved_url.contains(SECRET));
        for file in [lock, cache.join(SOURCE_STATE_FILE)] {
            let text = fs::read_to_string(&file).unwrap();
            assert!(
                !text.contains(SECRET),
                "{} leaked the secret",
                file.display()
            );
        }
        let _ = fs::remove_dir_all(cache);
    }

    #[test]
    fn header_credential_and_static_headers_are_sent() {
        let (base, seen) = serve("200 OK", tiny_zip());
        let mut source = gtfs_source("h", &format!("{base}/feed.zip"));
        source.auth = Some(SourceAuth::Header {
            header: "Ocp-Apim-Subscription-Key".to_string(),
            env: "TEST_KEY".to_string(),
        });
        source
            .request_headers
            .insert("Accept-Encoding".to_string(), "gzip".to_string());
        let cache = crate::test_util::unique_temp_path("aetrain-header-cache");
        fetch_sources_with_options(
            &manifest(source),
            &cache,
            &options(PipelineEnv::from_pairs(&[("TEST_KEY", SECRET)])),
        )
        .unwrap();
        let heads = seen.lock().unwrap().join("\n").to_ascii_lowercase();
        assert!(heads.contains(&format!("ocp-apim-subscription-key: {SECRET}")));
        assert!(heads.contains("accept-encoding: gzip"));
        let _ = fs::remove_dir_all(cache);
    }

    #[test]
    fn gzip_encoded_reply_is_unwrapped_only_when_requested() {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&tiny_zip()).unwrap();
        let (base, _seen) = serve(
            "200 OK\r\ncontent-encoding: gzip",
            encoder.finish().unwrap(),
        );
        let opts = options(PipelineEnv::from_pairs(&[]));

        let mut source = gtfs_source("z", &format!("{base}/feed.zip"));
        let cache = crate::test_util::unique_temp_path("aetrain-gzip-cache");
        // Without the request header the gzip bytes are not a zip and are refused.
        assert!(fetch_sources_with_options(&manifest(source.clone()), &cache, &opts).is_err());

        source
            .request_headers
            .insert("Accept-Encoding".to_string(), "gzip".to_string());
        let fetched = fetch_sources_with_options(&manifest(source), &cache, &opts).unwrap();
        assert_eq!(fs::read(&fetched[0].local_path).unwrap(), tiny_zip());
        let _ = fs::remove_dir_all(cache);
    }

    #[test]
    fn http_errors_are_redacted() {
        let (base, _seen) = serve("403 Forbidden", Vec::new());
        let mut source = gtfs_source("e", &format!("{base}/feed.zip"));
        source.auth = Some(SourceAuth::Query {
            param: "key".to_string(),
            env: "TEST_KEY".to_string(),
        });
        let cache = crate::test_util::unique_temp_path("aetrain-err-cache");
        let error = fetch_sources_with_options(
            &manifest(source),
            &cache,
            &options(PipelineEnv::from_pairs(&[("TEST_KEY", SECRET)])),
        )
        .unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("403"), "{text}");
        assert!(!text.contains(SECRET), "error leaked secret: {text}");
        let _ = fs::remove_dir_all(cache);
    }

    #[test]
    fn state_of_completed_sources_survives_a_later_failure() {
        let (ok_base, _) = serve("200 OK", tiny_zip());
        let (bad_base, _) = serve("403 Forbidden", Vec::new());
        let mut manifest = manifest(gtfs_source("first", &format!("{ok_base}/feed.zip")));
        manifest
            .sources
            .push(gtfs_source("second", &format!("{bad_base}/feed.zip")));
        let cache = crate::test_util::unique_temp_path("aetrain-partial-cache");
        let result =
            fetch_sources_with_options(&manifest, &cache, &options(PipelineEnv::from_pairs(&[])));
        assert!(result.is_err());
        let text = fs::read_to_string(cache.join(SOURCE_STATE_FILE)).unwrap();
        assert!(text.contains("\"first\""), "{text}");
        assert!(!text.contains("\"second\""), "{text}");
        let _ = fs::remove_dir_all(cache);
    }

    #[test]
    fn unreachable_host_error_is_redacted() {
        let mut source = gtfs_source("u", "http://127.0.0.1:9/feed.zip");
        source.auth = Some(SourceAuth::Query {
            param: "key".to_string(),
            env: "TEST_KEY".to_string(),
        });
        let cache = crate::test_util::unique_temp_path("aetrain-unreach-cache");
        let error = fetch_sources_with_options(
            &manifest(source),
            &cache,
            &options(PipelineEnv::from_pairs(&[("TEST_KEY", SECRET)])),
        )
        .unwrap_err();
        assert!(!format!("{error:#}").contains(SECRET));
        let _ = fs::remove_dir_all(cache);
    }

    #[test]
    fn missing_credentials_skip_the_source_unless_locked() {
        let mut source = gtfs_source("m", "http://127.0.0.1:9/feed.zip");
        source.auth = Some(SourceAuth::Query {
            param: "key".to_string(),
            env: "TEST_KEY".to_string(),
        });
        let manifest = manifest(source);
        let cache = crate::test_util::unique_temp_path("aetrain-skip-cache");
        let fetched =
            fetch_sources_with_options(&manifest, &cache, &options(PipelineEnv::from_pairs(&[])))
                .unwrap();
        assert!(fetched.is_empty());

        let mut locked = options(PipelineEnv::from_pairs(&[]));
        locked.locked = true;
        locked.lock_path = Some(cache.join("lock.toml"));
        let mut pinned = manifest.clone();
        pinned.sources[0].sha256 = Some("0".repeat(64));
        let error = fetch_sources_with_options(&pinned, &cache, &locked)
            .unwrap_err()
            .to_string();
        assert!(error.contains("TEST_KEY"), "{error}");
        let _ = fs::remove_dir_all(cache);
    }

    #[test]
    fn url_env_file_source_is_copied_and_recorded_without_the_path() {
        let dir = crate::test_util::unique_temp_path("aetrain-urlenv");
        fs::create_dir_all(&dir).unwrap();
        let local = dir.join("input.zip");
        fs::write(&local, tiny_zip()).unwrap();
        let mut source = gtfs_source("f", "https://placeholder.invalid/");
        source.url_env = Some("TEST_LOCATION".to_string());
        let location = format!("file://{}", local.display());
        let lock = dir.join("lock.toml");
        let mut opts = options(PipelineEnv::from_pairs(&[("TEST_LOCATION", &location)]));
        opts.lock_path = Some(lock.clone());
        let fetched = fetch_sources_with_options(&manifest(source), &dir, &opts).unwrap();
        assert_eq!(fetched[0].resolved_url, "env:TEST_LOCATION");
        assert!(fetched[0].local_path.exists());
        let lock_text = fs::read_to_string(&lock).unwrap();
        assert!(lock_text.contains("env:TEST_LOCATION"));
        assert!(!lock_text.contains(&local.display().to_string()));
        let _ = fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod hardening_tests {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::{Arc, Mutex},
    };

    use super::*;
    use crate::SourceAuth;

    const SECRET: &str = "redirect-secret-value";

    fn source(id: &str, url: &str) -> SourceDefinition {
        SourceDefinition {
            id: id.to_string(),
            kind: SourceKind::Gtfs,
            country_code: "XX".to_string(),
            adapter: "gtfs_basic".to_string(),
            url: url.to_string(),
            file_name: Some(format!("{id}.zip")),
            version_probe_url: None,
            active: true,
            resolver: None,
            role: Some("schedule".to_string()),
            include_service_classes: Vec::new(),
            notes: None,
            sha256: None,
            auth: None,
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

    fn manifest(source: SourceDefinition) -> SourceManifest {
        SourceManifest {
            dataset_id: "test".to_string(),
            schema_version: 1,
            description: String::new(),
            default_target_id: None,
            sources: vec![source],
            targets: Vec::new(),
        }
    }

    fn options(env: PipelineEnv) -> FetchOptions {
        FetchOptions {
            lock_path: None,
            retry_backoff: Duration::from_millis(1),
            env,
            ..FetchOptions::default()
        }
    }

    /// Serves `response_head` plus `body` to every connection and records heads.
    fn serve(response_head: String, body: Vec<u8>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("addr");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_thread = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    head.push_str(&line);
                }
                seen_thread.lock().unwrap().push(head.clone());
                let _ = stream.write_all(response_head.as_bytes());
                if !head.starts_with("HEAD") {
                    let _ = stream.write_all(&body);
                }
            }
        });
        (format!("http://{address}"), seen)
    }

    fn ok_head(length: usize) -> String {
        format!("HTTP/1.1 200 OK\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n")
    }

    fn tiny_zip() -> Vec<u8> {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            writer
                .start_file("a.txt", zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"hello").unwrap();
            writer.finish().unwrap();
        }
        cursor.into_inner()
    }

    fn query_auth() -> Option<SourceAuth> {
        Some(SourceAuth::Query {
            param: "key".to_string(),
            env: "TEST_KEY".to_string(),
        })
    }

    #[test]
    fn cross_origin_redirect_never_receives_credentials() {
        let (target, target_seen) = serve(ok_head(0), Vec::new());
        let (origin, _origin_seen) = serve(
            format!(
                "HTTP/1.1 302 Found\r\nlocation: {target}/stolen.zip\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
            ),
            Vec::new(),
        );
        let mut def = source("r", &format!("{origin}/feed.zip"));
        def.auth = query_auth();
        let cache = crate::test_util::unique_temp_path("aetrain-redirect-cache");
        let error = fetch_sources_with_options(
            &manifest(def),
            &cache,
            &options(PipelineEnv::from_pairs(&[("TEST_KEY", SECRET)])),
        )
        .unwrap_err();
        let text = format!("{error:#}");
        assert!(!text.contains(SECRET), "{text}");
        assert!(
            target_seen.lock().unwrap().is_empty(),
            "the redirect target must never be contacted"
        );
        let _ = fs::remove_dir_all(cache);
    }

    #[test]
    fn url_env_source_refuses_cross_origin_redirects_and_never_leaks_the_url() {
        let (target, target_seen) = serve(ok_head(0), Vec::new());
        let (origin, _origin_seen) = serve(
            format!(
                "HTTP/1.1 302 Found\r\nlocation: {target}/stolen.zip\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
            ),
            Vec::new(),
        );
        let presigned = format!("{origin}/feed.zip?X-Sig=presigned-secret-value");
        let mut def = source("u", "https://placeholder.invalid/");
        def.url_env = Some("TEST_PRESIGNED".to_string());
        def.file_name = Some("u.zip".to_string());
        let cache = crate::test_util::unique_temp_path("aetrain-urlenv-redirect");
        fs::create_dir_all(&cache).unwrap();
        let lock = cache.join("lock.toml");
        let mut opts = options(PipelineEnv::from_pairs(&[("TEST_PRESIGNED", &presigned)]));
        opts.lock_path = Some(lock.clone());
        let error = fetch_sources_with_options(&manifest(def), &cache, &opts).unwrap_err();
        let text = format!("{error:#}");
        assert!(!text.contains("presigned-secret-value"), "{text}");
        assert!(!text.contains(&presigned), "{text}");
        assert!(
            target_seen.lock().unwrap().is_empty(),
            "the redirect target must never be contacted"
        );
        if lock.exists() {
            assert!(
                !fs::read_to_string(&lock)
                    .unwrap()
                    .contains("presigned-secret-value")
            );
        }
        let _ = fs::remove_dir_all(cache);
    }

    #[test]
    fn url_env_source_is_refused_over_plain_http_to_remote_hosts() {
        let mut def = source("h", "https://placeholder.invalid/");
        def.url_env = Some("TEST_PRESIGNED".to_string());
        def.file_name = Some("h.zip".to_string());
        let cache = crate::test_util::unique_temp_path("aetrain-urlenv-http");
        let error = fetch_sources_with_options(
            &manifest(def),
            &cache,
            &options(PipelineEnv::from_pairs(&[(
                "TEST_PRESIGNED",
                "http://example.invalid/f.zip?sig=presigned-secret-value",
            )])),
        )
        .unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("not https"), "{text}");
        assert!(!text.contains("presigned-secret-value"), "{text}");
        let _ = fs::remove_dir_all(cache);
    }

    #[test]
    fn credentials_are_refused_over_plain_http_to_remote_hosts() {
        let mut def = source("p", "http://example.invalid/feed.zip");
        def.auth = query_auth();
        let cache = crate::test_util::unique_temp_path("aetrain-http-cache");
        let error = fetch_sources_with_options(
            &manifest(def),
            &cache,
            &options(PipelineEnv::from_pairs(&[("TEST_KEY", SECRET)])),
        )
        .unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("not https"), "{text}");
        assert!(!text.contains(SECRET));
        let _ = fs::remove_dir_all(cache);
    }

    fn resolver_source(def_origin: &str, page: &str) -> SourceDefinition {
        let mut def = source("res", &format!("{def_origin}/feed.zip"));
        def.auth = query_auth();
        def.resolver = Some(SourceResolver::HtmlLatestMatch {
            page_url: format!("{page}/index.html"),
            href_pattern: r"\.zip$".to_string(),
            timetable_year: false,
        });
        def
    }

    fn html_page(href: &str) -> (String, Arc<Mutex<Vec<String>>>) {
        let body = format!("<a href=\"{href}\">latest</a>").into_bytes();
        serve(ok_head(body.len()), body)
    }

    fn run(def: SourceDefinition, tag: &str) -> (Result<Vec<FetchedSource>>, std::path::PathBuf) {
        let cache = crate::test_util::unique_temp_path(tag);
        let result = fetch_sources_with_options(
            &manifest(def),
            &cache,
            &options(PipelineEnv::from_pairs(&[("TEST_KEY", SECRET)])),
        );
        (result, cache)
    }

    #[test]
    fn resolver_pointing_at_a_foreign_host_never_receives_credentials() {
        let zip = tiny_zip();
        let (foreign, foreign_seen) = serve(ok_head(zip.len()), zip);
        let (origin, origin_seen) = serve(ok_head(0), Vec::new());
        let (page, _) = html_page(&format!("{foreign}/steal.zip"));
        let def = resolver_source(&origin, &page);
        assert!(def.probe, "the HEAD probe path must be covered");
        let (result, cache) = run(def, "aetrain-foreign-resolver");
        let text = format!("{:#}", result.unwrap_err());
        assert!(text.contains("res"), "{text}");
        assert!(text.contains("127.0.0.1"), "{text}");
        assert!(text.contains("credential origin"), "{text}");
        assert!(!text.contains(SECRET), "{text}");
        assert!(!text.contains("steal.zip"), "{text}");
        assert!(foreign_seen.lock().unwrap().is_empty(), "no request at all");
        assert!(origin_seen.lock().unwrap().is_empty());
        let _ = fs::remove_dir_all(cache);
    }

    #[test]
    fn resolver_pointing_at_the_configured_origin_gets_credentials() {
        let zip = tiny_zip();
        let (origin, origin_seen) = serve(ok_head(zip.len()), zip);
        let (page, _) = html_page(&format!("{origin}/latest.zip"));
        let (result, cache) = run(resolver_source(&origin, &page), "aetrain-same-resolver");
        assert_eq!(result.unwrap()[0].status, FetchStatus::Downloaded);
        let heads = origin_seen.lock().unwrap();
        assert!(
            heads.iter().any(|head| head.starts_with("HEAD")),
            "probe sent"
        );
        assert!(
            heads.iter().all(|head| head.contains(SECRET)),
            "probe and download both carry the key: {heads:?}"
        );
        let _ = fs::remove_dir_all(cache);
    }

    #[test]
    fn credential_origins_allow_a_listed_cdn() {
        let zip = tiny_zip();
        let (cdn, cdn_seen) = serve(ok_head(zip.len()), zip);
        let (origin, _) = serve(ok_head(0), Vec::new());
        let (page, _) = html_page(&format!("{cdn}/latest.zip"));
        let mut def = resolver_source(&origin, &page);
        def.credential_origins = vec![cdn.clone()];
        let (result, cache) = run(def, "aetrain-cdn-resolver");
        assert_eq!(result.unwrap()[0].status, FetchStatus::Downloaded);
        assert!(!cdn_seen.lock().unwrap().is_empty());
        let _ = fs::remove_dir_all(cache);
    }

    #[test]
    fn credential_origin_comparison_normalises_default_ports_and_case() {
        let mut def = source("o", "https://Example.COM:443/feed.zip");
        def.auth = query_auth();
        def.credential_origins = vec!["https://cdn.example.net".to_string()];
        let env = PipelineEnv::from_pairs(&[("TEST_KEY", SECRET)]);
        let access = resolve_source_access(&def, &env).unwrap();
        let check = |url: &str| credentials_for_url(&def, &access, url).map(|auth| auth.is_some());
        assert!(check("https://example.com/other.zip").unwrap());
        assert!(check("https://cdn.example.net:443/x.zip").unwrap());
        assert!(check("https://example.com:8443/x.zip").is_err());
        assert!(check("http://example.com/x.zip").is_err());
        assert!(check("https://example.com.evil.test/x.zip").is_err());
        assert!(check("https://cdn.example.net@evil.test/x.zip").is_err());
    }

    #[test]
    fn plain_download_enforces_the_size_cap() {
        let (base, _seen) = serve(ok_head(100), vec![b'x'; 100]);
        let client = build_client(false).unwrap();
        let tmp = crate::test_util::unique_temp_path("aetrain-plain-cap");
        let result = plain_download_attempt(&client, &format!("{base}/ref.csv"), &tmp, 10);
        assert!(matches!(result, Err(AttemptError::Permanent(_))));
        let _ = fs::remove_file(&tmp);
        // Within the cap the file is written in full.
        plain_download_attempt(&client, &format!("{base}/ref.csv"), &tmp, 100)
            .unwrap_or_else(|_| panic!("download within cap should succeed"));
        assert_eq!(fs::metadata(&tmp).unwrap().len(), 100);
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn plain_download_caps_bodies_without_content_length() {
        // The server announces a small length but is lying is not possible with
        // HTTP/1.1 framing, so cover the streamed cap with a close-delimited body.
        let (base, _seen) = serve(
            "HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n".to_string(),
            vec![b'y'; 64],
        );
        let client = build_client(false).unwrap();
        let tmp = crate::test_util::unique_temp_path("aetrain-plain-cap2");
        let result = plain_download_attempt(&client, &format!("{base}/ref.csv"), &tmp, 16);
        assert!(matches!(result, Err(AttemptError::Permanent(_))));
        assert!(!tmp.exists(), "oversized partial file must be removed");
    }

    #[test]
    fn local_file_copy_enforces_the_size_cap() {
        let dir = crate::test_util::unique_temp_path("aetrain-local-cap");
        fs::create_dir_all(&dir).unwrap();
        let input = dir.join("in.bin");
        fs::write(&input, vec![0u8; 100]).unwrap();
        let def = source("l", "https://placeholder.invalid/");
        let tmp = dir.join("out.tmp");
        let error = copy_local_file(&def, input.to_str().unwrap(), &tmp, 10)
            .unwrap_err()
            .to_string();
        assert!(error.contains("byte limit"), "{error}");
        assert!(!tmp.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn probe_false_skips_head_and_reuses_the_cache() {
        let body = tiny_zip();
        let (base, seen) = serve(ok_head(body.len()), body);
        let mut def = source("n", &format!("{base}/feed.zip"));
        def.probe = false;
        let cache = crate::test_util::unique_temp_path("aetrain-noprobe-cache");
        let manifest = manifest(def);
        let opts = options(PipelineEnv::from_pairs(&[]));
        let first = fetch_sources_with_options(&manifest, &cache, &opts).unwrap();
        assert_eq!(first[0].status, FetchStatus::Downloaded);
        let after_first = seen.lock().unwrap().len();
        assert!(
            seen.lock()
                .unwrap()
                .iter()
                .all(|head| !head.starts_with("HEAD")),
            "no HEAD probe for probe = false"
        );
        let second = fetch_sources_with_options(&manifest, &cache, &opts).unwrap();
        assert_eq!(second[0].status, FetchStatus::SkippedUpToDate);
        assert_eq!(
            seen.lock().unwrap().len(),
            after_first,
            "no requests at all"
        );

        // An expired cache is refreshed.
        let mut expired = manifest.clone();
        expired.sources[0].refresh_after_hours = Some(0);
        let third = fetch_sources_with_options(&expired, &cache, &opts).unwrap();
        assert_eq!(third[0].status, FetchStatus::Downloaded);
        let _ = fs::remove_dir_all(cache);
    }
}

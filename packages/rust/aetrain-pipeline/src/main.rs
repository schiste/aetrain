use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use aetrain_normalize::{
    DEFAULT_DATA_PUBLIC_URL, DEFAULT_ENV_FILE, DEFAULT_LOCK_FILE, FetchOptions, FetchStatus,
    FetchedSource, LayoutOptions, ManualOverrideRegistry, PipelineArtifactManifest,
    PipelineBuildOptions, PipelineEnv, RAIL_EXTRACTS_LOCK_FILE, RailExtractsLock, SourceManifest,
    TargetDefinition, build_dataset_layout, build_dataset_layout_with,
    build_pipeline_target_with_options, build_rail_extracts, enrich_web_artifact_dir,
    fetch_sources_with_options, is_upstream_map, resolve_cached_sources, sync_web_debug_artifacts,
    verify_cached_sources,
};
use anyhow::{Context, Result, bail};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

fn main() -> Result<()> {
    match Args::parse(env::args().skip(1).collect())? {
        ParseOutcome::Help => {
            print!("{}", help_text());
            Ok(())
        }
        ParseOutcome::Run(args) => run(*args),
    }
}

/// Pause between Geofabrik downloads: its free server refuses clients that
/// request many large files in a row.
const UPSTREAM_MAP_PAUSE: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Run,
    Fetch,
    Build,
    /// Convert a flat web-debug dataset dir into the versioned layout.
    Layout,
    /// Re-derive itinerary edge attributes on an exported web artifact dir.
    EnrichEdges,
    /// Reduce the cached Geofabrik maps to railway-only files for R2.
    RailExtracts,
}

/// Result of argument parsing. `parse` never exits the process; `main`
/// decides what to do with `Help`.
#[derive(Debug, PartialEq, Eq)]
enum ParseOutcome {
    Run(Box<Args>),
    Help,
}

#[derive(Debug, PartialEq, Eq)]
struct Args {
    command: Command,
    manifest_path: PathBuf,
    overrides_path: PathBuf,
    cache_root: PathBuf,
    output_root: PathBuf,
    target_ids: Vec<String>,
    sync_web_debug: Option<PathBuf>,
    previous_runtime: Option<PathBuf>,
    reuse_rail_network: Option<PathBuf>,
    preview_only: bool,
    preview_tracks: Option<PathBuf>,
    /// Write the versioned `datasets/<version>/` layout (tiles, LODs, boot
    /// artifact, manifest, current.json) into this directory after a build.
    dataset_out: Option<PathBuf>,
    /// `layout` command: flat dataset directory to convert.
    layout_input: Option<PathBuf>,
    /// `layout` command: tile target size override (bytes).
    tile_target_bytes: Option<usize>,
    /// `layout` command: omit full cities.json/edges.json (fixture builds).
    boot_only: bool,
    data_dir: PathBuf,
    force: bool,
    locked: bool,
    /// Use the full Geofabrik maps instead of the published rail extracts.
    upstream_maps: bool,
}

impl Args {
    /// Returns the value following a flag, advancing `index` past it.
    fn value<'a>(args: &'a [String], index: &mut usize, flag: &str) -> Result<&'a str> {
        *index += 1;
        args.get(*index)
            .map(String::as_str)
            .with_context(|| format!("missing value for {flag}"))
    }

    fn parse(args: Vec<String>) -> Result<ParseOutcome> {
        let mut parsed = Self {
            command: Command::Run,
            manifest_path: PathBuf::from("data/manifests/stage1.sources.toml"),
            overrides_path: PathBuf::from("data/overrides/city-overrides.toml"),
            cache_root: PathBuf::from("data/cache"),
            output_root: PathBuf::from("data/build/stage1"),
            target_ids: Vec::new(),
            sync_web_debug: None,
            previous_runtime: None,
            reuse_rail_network: None,
            preview_only: false,
            preview_tracks: None,
            dataset_out: None,
            layout_input: None,
            tile_target_bytes: None,
            boot_only: false,
            data_dir: PathBuf::from("apps/web/public/data/production"),
            force: false,
            locked: false,
            upstream_maps: false,
        };

        let mut index = 0usize;
        while index < args.len() {
            let flag = args[index].as_str();
            match flag {
                "run" => parsed.command = Command::Run,
                "fetch" => parsed.command = Command::Fetch,
                "build" => parsed.command = Command::Build,
                "layout" => parsed.command = Command::Layout,
                "--dataset-out" => {
                    parsed.dataset_out = Some(PathBuf::from(Self::value(&args, &mut index, flag)?))
                }
                "--tile-target-bytes" => {
                    parsed.tile_target_bytes = Some(
                        Self::value(&args, &mut index, flag)?
                            .parse()
                            .context("--tile-target-bytes must be an integer")?,
                    )
                }
                "--preview-only" => parsed.preview_only = true,
                "--reuse-rail-network" => {
                    parsed.reuse_rail_network =
                        Some(PathBuf::from(Self::value(&args, &mut index, flag)?))
                }
                "--preview-tracks" => {
                    parsed.preview_tracks =
                        Some(PathBuf::from(Self::value(&args, &mut index, flag)?))
                }
                "--boot-only" => parsed.boot_only = true,
                "--input" => {
                    parsed.layout_input = Some(PathBuf::from(Self::value(&args, &mut index, flag)?))
                }
                "enrich-edges" => parsed.command = Command::EnrichEdges,
                "rail-extracts" => parsed.command = Command::RailExtracts,
                "--upstream-maps" => parsed.upstream_maps = true,
                "--data-dir" => {
                    parsed.data_dir = PathBuf::from(Self::value(&args, &mut index, flag)?)
                }
                "--manifest" => {
                    parsed.manifest_path = PathBuf::from(Self::value(&args, &mut index, flag)?)
                }
                "--overrides" => {
                    parsed.overrides_path = PathBuf::from(Self::value(&args, &mut index, flag)?)
                }
                "--cache-root" => {
                    parsed.cache_root = PathBuf::from(Self::value(&args, &mut index, flag)?)
                }
                "--output-root" => {
                    parsed.output_root = PathBuf::from(Self::value(&args, &mut index, flag)?)
                }
                "--target" => parsed
                    .target_ids
                    .push(Self::value(&args, &mut index, flag)?.to_string()),
                "--sync-web-debug" => {
                    parsed.sync_web_debug =
                        Some(PathBuf::from(Self::value(&args, &mut index, flag)?))
                }
                "--previous-runtime" => {
                    parsed.previous_runtime =
                        Some(PathBuf::from(Self::value(&args, &mut index, flag)?))
                }
                "--force" => parsed.force = true,
                "--locked" => parsed.locked = true,
                "--help" | "-h" => return Ok(ParseOutcome::Help),
                other => bail!("unknown argument: {other}"),
            }
            index += 1;
        }

        Ok(ParseOutcome::Run(Box::new(parsed)))
    }
}

fn run(args: Args) -> Result<()> {
    if matches!(args.command, Command::Layout) {
        let input = args
            .layout_input
            .as_ref()
            .context("layout requires --input <flat dataset dir>")?;
        let output = args
            .dataset_out
            .as_ref()
            .context("layout requires --dataset-out <output root>")?;
        let mut options = LayoutOptions::default();
        if let Some(bytes) = args.tile_target_bytes {
            options.tile_target_bytes = bytes;
        }
        options.preview_tracks = args.preview_tracks.clone();
        options.boot_only = args.boot_only;
        let summary = build_dataset_layout_with(input, output, &options)?;
        println!("{}", serde_json::to_string_pretty(&summary)?);
        return Ok(());
    }
    if matches!(args.command, Command::EnrichEdges) {
        let manifest_dir = args.manifest_path.parent().unwrap_or(Path::new("."));
        let stats = enrich_web_artifact_dir(&args.data_dir, manifest_dir)?;
        println!("enriched {}: {stats:#?}", args.data_dir.display());
        return Ok(());
    }
    let mut manifest = SourceManifest::load(&args.manifest_path)?;
    if matches!(args.command, Command::RailExtracts) {
        return rail_extracts(&manifest, &args);
    }
    if !args.upstream_maps
        && let Some(extracts) = RailExtractsLock::load(&rail_extracts_lock_path(&args))?
    {
        extracts.apply(&mut manifest)?;
    }
    // Validate the requested closure before checking credentials. Falling back
    // to the entire manifest could obscure a target error in locked mode.
    let scope = manifest.resolve_target_closure(&args.target_ids)?;
    // Credentials come from the process environment, optionally seeded by the
    // gitignored `.env.pipeline`. Sources with missing credentials or unaccepted
    // licences are skipped with a warning (an error with --locked).
    let env_file = env::var("AETRAIN_ENV_FILE").unwrap_or_else(|_| DEFAULT_ENV_FILE.to_string());
    let pipeline_env = PipelineEnv::from_process(Path::new(&env_file))?;
    let (manifest, _skipped) =
        manifest.without_unavailable_sources(&pipeline_env, args.locked, Some(&scope))?;

    match args.command {
        Command::Layout => unreachable!("handled above"),
        Command::Fetch => {
            let mut scoped_manifest = fetch_manifest_scope(&manifest, &args.target_ids)?;
            if args.upstream_maps {
                scoped_manifest.sources.retain(is_upstream_map);
            }
            let fetched = fetch_sources_with_options(
                &scoped_manifest,
                &args.cache_root,
                &fetch_options(&args, &pipeline_env),
            )?;
            print_fetch_summary(&args.manifest_path, &fetched);
            Ok(())
        }
        Command::Build => {
            let scoped_manifest = build_manifest_scope(&manifest, &args.target_ids)?;
            let fetched = resolve_cached_sources(&scoped_manifest, &args.cache_root)?;
            if args.locked {
                verify_cached_sources(&fetched, &lock_path(&args))?;
            }
            let artifacts = build_targets(&manifest, &args, &fetched)?;
            print_fetch_summary(&args.manifest_path, &fetched);
            print_build_summary(&artifacts);
            Ok(())
        }
        Command::EnrichEdges => unreachable!("handled before the manifest is loaded"),
        Command::RailExtracts => unreachable!("handled right after the manifest is loaded"),
        Command::Run => {
            // Fetch must walk the full target closure (an aggregate
            // target like europe-validated has source_ids=[] but
            // depends on national targets that carry the actual GTFS
            // source ids). build_manifest_scope intentionally returns
            // only the directly-requested targets; using it here meant
            // fetch saw zero sources, returned an empty Vec, and the
            // subsequent build step then died with "missing source".
            let scoped_manifest = fetch_manifest_scope(&manifest, &args.target_ids)?;
            let fetched = fetch_sources_with_options(
                &scoped_manifest,
                &args.cache_root,
                &fetch_options(&args, &pipeline_env),
            )?;
            let artifacts = build_targets(&manifest, &args, &fetched)?;
            print_fetch_summary(&args.manifest_path, &fetched);
            print_build_summary(&artifacts);
            Ok(())
        }
    }
}

/// Builds the extracts from maps already in the cache and rewrites their lock.
fn rail_extracts(manifest: &SourceManifest, args: &Args) -> Result<()> {
    let output = args
        .dataset_out
        .as_ref()
        .context("rail-extracts requires --dataset-out <output root>")?;
    let mut maps = fetch_manifest_scope(manifest, &args.target_ids)?;
    maps.sources.retain(is_upstream_map);
    let cached = resolve_cached_sources(&maps, &args.cache_root)?;
    let public_url = env::var("AETRAIN_DATA_PUBLIC_URL")
        .ok()
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| DEFAULT_DATA_PUBLIC_URL.to_string());
    let extracts = build_rail_extracts(&cached, output, &public_url)?;
    let lock_path = rail_extracts_lock_path(args);
    extracts.save(&lock_path)?;
    println!(
        "rail extracts {}: {} files, {} bytes -> {}\nlock: {}",
        extracts.version,
        extracts.extracts.len(),
        extracts.extracts.iter().map(|e| e.size).sum::<u64>(),
        output.display(),
        lock_path.display()
    );
    Ok(())
}

fn rail_extracts_lock_path(args: &Args) -> PathBuf {
    args.manifest_path.with_file_name(RAIL_EXTRACTS_LOCK_FILE)
}

/// Options for fetching; `--locked` makes the fetch verify pins and the lock file.
fn fetch_options(args: &Args, env: &PipelineEnv) -> FetchOptions {
    FetchOptions {
        // The lock records the sources normal runs use, so a map update that
        // reads Geofabrik directly must not rewrite it.
        lock_path: (!args.upstream_maps).then(|| lock_path(args)),
        pause_between_downloads: if args.upstream_maps {
            UPSTREAM_MAP_PAUSE
        } else {
            Duration::ZERO
        },
        force: args.force,
        locked: args.locked,
        env: env.clone(),
        ..Default::default()
    }
}

/// Lock file next to the manifest (`sources.lock.toml`).
fn lock_path(args: &Args) -> PathBuf {
    let default = PathBuf::from(DEFAULT_LOCK_FILE);
    match args.manifest_path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => {
            dir.join(default.file_name().expect("lock file name"))
        }
        _ => default,
    }
}

fn build_targets(
    manifest: &SourceManifest,
    args: &Args,
    fetched_sources: &[FetchedSource],
) -> Result<Vec<PipelineArtifactManifest>> {
    let overrides = ManualOverrideRegistry::load(&args.overrides_path)?;
    let requested_targets = manifest.resolve_targets(&args.target_ids)?;
    let targets = if matches!(args.command, Command::Run) {
        manifest.resolve_target_closure(&args.target_ids)?
    } else {
        requested_targets.clone()
    };
    let requested_target_ids = requested_targets
        .iter()
        .map(|target| target.id.as_str())
        .collect::<HashSet<_>>();
    let generated_at = OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .context("failed to format build timestamp")?;
    let dataset_version = generated_at
        .replace([':', '-'], "")
        .replace('T', "-")
        .replace('Z', "");

    let build_options = PipelineBuildOptions {
        previous_runtime_dir: args.previous_runtime.clone(),
        reuse_rail_network: args.reuse_rail_network.clone(),
        preview_only: args.preview_only,
    };
    let mut artifacts = Vec::new();
    for target in targets {
        let started = Instant::now();
        let artifact = build_pipeline_target_with_options(
            manifest,
            args.manifest_path.parent().unwrap_or(Path::new(".")),
            target,
            fetched_sources,
            &overrides,
            &args.output_root,
            &dataset_version,
            &generated_at,
            &build_options,
        )
        .with_context(|| format!("failed to build target {}", target.id))?;
        // Printed as it happens: a runner that dies later has shown this much.
        println!(
            "built {} in {} s{}",
            target.id,
            started.elapsed().as_secs(),
            peak_memory_mb().map_or(String::new(), |mb| format!(", peak memory so far {mb} MB"))
        );
        artifacts.push(artifact);
    }

    if let Some(sync_root) = &args.sync_web_debug {
        let selected_artifacts = artifacts
            .iter()
            .filter(|artifact| requested_target_ids.contains(artifact.target_id.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        sync_runtime_projections(sync_root, &selected_artifacts)?;
    }

    if let Some(dataset_out) = &args.dataset_out {
        for artifact in artifacts
            .iter()
            .filter(|artifact| requested_target_ids.contains(artifact.target_id.as_str()))
        {
            let Some(web_debug_dir) = artifact.outputs.web_debug_dir.as_ref() else {
                continue;
            };
            let summary = build_dataset_layout(Path::new(web_debug_dir), dataset_out)
                .with_context(|| {
                    format!("failed to build dataset layout for {}", artifact.target_id)
                })?;
            println!(
                "dataset layout: {} ({} artifacts, {} bytes) -> {}",
                summary.dataset_version,
                summary.artifact_count,
                summary.total_bytes,
                summary.current_json.display()
            );
        }
    }

    Ok(artifacts)
}

/// Highest resident memory of this process so far; known on Linux only.
fn peak_memory_mb() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))?;
    let kilobytes: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kilobytes / 1024)
}

fn sync_runtime_projections(
    sync_root: &Path,
    artifacts: &[PipelineArtifactManifest],
) -> Result<()> {
    if artifacts.is_empty() {
        return Ok(());
    }

    if artifacts.len() == 1 {
        sync_web_debug_artifacts(&artifacts[0], sync_root).with_context(|| {
            format!(
                "failed to sync target {} into {}",
                artifacts[0].target_id,
                sync_root.display()
            )
        })?;
        return Ok(());
    }

    for artifact in artifacts {
        let target_dir = sync_root.join(&artifact.target_id);
        sync_web_debug_artifacts(artifact, &target_dir).with_context(|| {
            format!(
                "failed to sync target {} into {}",
                artifact.target_id,
                target_dir.display()
            )
        })?;
    }

    Ok(())
}

fn fetch_manifest_scope(
    manifest: &SourceManifest,
    target_ids: &[String],
) -> Result<SourceManifest> {
    let targets = manifest.resolve_target_closure(target_ids)?;
    Ok(scoped_manifest_for_targets(manifest, &targets))
}

fn build_manifest_scope(
    manifest: &SourceManifest,
    target_ids: &[String],
) -> Result<SourceManifest> {
    let targets = manifest.resolve_targets(target_ids)?;
    Ok(scoped_manifest_for_targets(manifest, &targets))
}

fn scoped_manifest_for_targets(
    manifest: &SourceManifest,
    targets: &[&TargetDefinition],
) -> SourceManifest {
    let source_ids = targets
        .iter()
        .flat_map(|target| target.source_ids.iter().cloned())
        .collect::<HashSet<_>>();
    let target_ids = targets
        .iter()
        .map(|target| target.id.as_str())
        .collect::<HashSet<_>>();

    let mut scoped = manifest.clone();
    scoped.sources = manifest
        .sources
        .iter()
        .filter(|source| source_ids.contains(&source.id))
        .cloned()
        .collect();
    scoped.targets = manifest
        .targets
        .iter()
        .filter(|target| target_ids.contains(target.id.as_str()))
        .cloned()
        .collect();
    scoped
}

fn print_fetch_summary(manifest_path: &Path, fetched: &[FetchedSource]) {
    println!("pipeline fetch completed");
    println!("manifest: {}", manifest_path.display());
    for source in fetched {
        let status = match source.status {
            FetchStatus::Downloaded => "downloaded",
            FetchStatus::SkippedUpToDate => "up-to-date",
        };
        println!(
            "source {}: {} ({})",
            source.definition.id,
            status,
            source.local_path.display()
        );
    }
}

fn print_build_summary(artifacts: &[PipelineArtifactManifest]) {
    println!("pipeline build completed");
    for artifact in artifacts {
        println!(
            "target {}: root={} cities={} stations={} edges={} aliases={} duplicates={} issues={}",
            artifact.target_id,
            artifact.outputs.target_root,
            artifact.summary.city_count,
            artifact.summary.station_count,
            artifact.summary.edge_count,
            artifact.summary.alias_count,
            artifact.summary.duplicate_count,
            artifact.summary.issue_count
        );
        if let Some(canonical_dir) = &artifact.outputs.canonical_dir {
            println!("  canonical: {}", canonical_dir);
        }
        if let Some(web_dir) = &artifact.outputs.web_dir {
            println!("  runtime/web: {}", web_dir);
        }
        if let Some(web_debug_dir) = &artifact.outputs.web_debug_dir {
            println!("  runtime/web-debug: {}", web_debug_dir);
        }
    }
}

fn help_text() -> String {
    [
        "Usage:",
        "  cargo run -p aetrain-pipeline -- [run|fetch|build|rail-extracts|enrich-edges] [options]",
        "",
        "Options:",
        "  --manifest PATH         Manifest file (default: data/manifests/stage1.sources.toml)",
        "  --overrides PATH        Override file (default: data/overrides/city-overrides.toml)",
        "  --cache-root DIR        Raw source cache directory (default: data/cache)",
        "  --output-root DIR       Build artifact root (default: data/build/stage1)",
        "  --target TARGET_ID      Target to build (repeatable)",
        "  --sync-web-debug DIR    Copy runtime/web-debug artifacts into DIR after build",
        "  --previous-runtime DIR  Previous production runtime dir (its cities.json); aggregate",
        "                          targets publish city-id-redirects.json against it",
        "  --preview-only          Export only local map input for a -preview target, without release reports",
        "  --reuse-rail-network DIR Reuse rail graphs matching the input source digests",
        "  --preview-tracks FILE   Local track layers for layout matching",
        "  --dataset-out DIR       Also write the versioned datasets/<version>/ layout into DIR",
        "  layout --input FLAT --dataset-out DIR [--tile-target-bytes N] [--boot-only]",
        "                          Convert a flat web-debug dir to the versioned layout",
        "  --data-dir DIR          enrich-edges: exported web artifact dir (default: apps/web/public/data/production)",
        "  --upstream-maps         Use the full Geofabrik maps, not the published rail extracts;",
        "                          fetch then downloads only those maps, slowly, and can be resumed",
        "  rail-extracts --dataset-out DIR",
        "                          Reduce the cached Geofabrik maps to railway-only files and",
        "                          rewrite rail-extracts.lock.toml next to the manifest",
        "  --force                 Force source re-download during fetch/run",
        "  --locked                Require sha256 pins on every source and verify them (and",
        "                          data/manifests/sources.lock.toml) during fetch/run/build;",
        "                          never rewrites the lock file",
        "  -h, --help              Print this help",
        "",
    ]
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<ParseOutcome> {
        Args::parse(args.iter().map(|s| s.to_string()).collect())
    }

    fn parse_args(args: &[&str]) -> Args {
        match parse(args).expect("parse ok") {
            ParseOutcome::Run(args) => *args,
            ParseOutcome::Help => panic!("unexpected help"),
        }
    }

    #[test]
    fn defaults_when_no_arguments() {
        let args = parse_args(&[]);
        assert_eq!(args.command, Command::Run);
        assert_eq!(
            args.manifest_path,
            PathBuf::from("data/manifests/stage1.sources.toml")
        );
        assert_eq!(args.cache_root, PathBuf::from("data/cache"));
        assert_eq!(args.output_root, PathBuf::from("data/build/stage1"));
        assert!(args.target_ids.is_empty());
        assert_eq!(args.sync_web_debug, None);
        assert_eq!(args.previous_runtime, None);
        assert!(!args.force);
        assert!(!args.locked);
    }

    #[test]
    fn parses_previous_runtime_flag() {
        let args = parse_args(&[
            "run",
            "--previous-runtime",
            "apps/web/public/data/production",
        ]);
        assert_eq!(
            args.previous_runtime,
            Some(PathBuf::from("apps/web/public/data/production"))
        );
        assert!(help_text().contains("--previous-runtime"));
    }

    #[test]
    fn missing_target_dependency_is_reported_before_source_processing() -> Result<()> {
        let path =
            env::temp_dir().join(format!("aetrain-missing-input-{}.toml", std::process::id()));
        std::fs::write(
            &path,
            r#"
dataset_id = "test"
schema_version = 1
description = "invalid target closure"
source = []
[[target]]
id = "aggregate"
adapter = "aggregate"
source_ids = []
input_target_ids = ["missing-input"]
active = true
canonical_export = true
web_debug_export = true
"#,
        )?;
        for command in ["fetch", "build", "run"] {
            let mut args = parse_args(&[command, "--target", "aggregate", "--locked"]);
            args.manifest_path = path.clone();
            assert_eq!(
                run(args).unwrap_err().to_string(),
                "unknown target dependency missing-input"
            );
        }
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn parses_commands() {
        assert_eq!(parse_args(&["fetch"]).command, Command::Fetch);
        assert_eq!(parse_args(&["build"]).command, Command::Build);
        assert_eq!(parse_args(&["run"]).command, Command::Run);
    }

    #[test]
    fn parses_all_options() {
        let args = parse_args(&[
            "build",
            "--manifest",
            "m.toml",
            "--overrides",
            "o.toml",
            "--cache-root",
            "cache",
            "--output-root",
            "out",
            "--target",
            "a",
            "--target",
            "b",
            "--sync-web-debug",
            "web",
            "--force",
            "--locked",
        ]);
        assert_eq!(args.command, Command::Build);
        assert_eq!(args.manifest_path, PathBuf::from("m.toml"));
        assert_eq!(args.overrides_path, PathBuf::from("o.toml"));
        assert_eq!(args.cache_root, PathBuf::from("cache"));
        assert_eq!(args.output_root, PathBuf::from("out"));
        assert_eq!(args.target_ids, vec!["a", "b"]);
        assert_eq!(args.sync_web_debug, Some(PathBuf::from("web")));
        assert!(args.force);
        assert!(args.locked);
    }

    #[test]
    fn help_flags_return_help_without_exiting() {
        assert_eq!(parse(&["--help"]).unwrap(), ParseOutcome::Help);
        assert_eq!(parse(&["-h"]).unwrap(), ParseOutcome::Help);
        assert_eq!(
            parse(&["fetch", "--force", "--help"]).unwrap(),
            ParseOutcome::Help
        );
        assert!(help_text().contains("--manifest"));
    }

    #[test]
    fn locked_flag_feeds_fetch_options() {
        let args = parse_args(&["fetch", "--locked"]);
        assert!(args.locked);
        let options = fetch_options(&args, &PipelineEnv::default());
        assert!(options.locked);
        assert!(!options.force);
        assert!(!fetch_options(&parse_args(&["fetch"]), &PipelineEnv::default()).locked);
        assert!(help_text().contains("--locked"));
    }

    #[test]
    fn upstream_maps_never_rewrite_the_source_lock() {
        let args = parse_args(&["fetch", "--upstream-maps"]);
        assert!(args.upstream_maps);
        let options = fetch_options(&args, &PipelineEnv::default());
        assert_eq!(options.lock_path, None);
        assert_eq!(options.pause_between_downloads, UPSTREAM_MAP_PAUSE);
        let args = parse_args(&["rail-extracts", "--manifest", "x/m.toml"]);
        assert_eq!(args.command, Command::RailExtracts);
        assert_eq!(
            rail_extracts_lock_path(&args),
            PathBuf::from("x/rail-extracts.lock.toml")
        );
    }

    #[test]
    fn lock_path_follows_manifest_directory() {
        let args = parse_args(&["build", "--manifest", "x/y/m.toml"]);
        assert_eq!(lock_path(&args), PathBuf::from("x/y/sources.lock.toml"));
        for command in ["fetch", "run"] {
            let args = parse_args(&[command, "--manifest", "x/y/m.toml"]);
            let options = fetch_options(&args, &PipelineEnv::default());
            assert_eq!(options.lock_path, Some(lock_path(&args)));
        }
        let args = parse_args(&["build", "--manifest", "m.toml"]);
        assert_eq!(lock_path(&args), PathBuf::from(DEFAULT_LOCK_FILE));
    }

    #[test]
    fn unknown_flag_is_an_error() {
        let err = parse(&["--bogus"]).unwrap_err();
        assert!(err.to_string().contains("unknown argument: --bogus"));
    }

    #[test]
    fn missing_values_are_errors() {
        for flag in [
            "--manifest",
            "--overrides",
            "--cache-root",
            "--output-root",
            "--target",
            "--sync-web-debug",
        ] {
            let err = parse(&[flag]).unwrap_err();
            assert_eq!(err.to_string(), format!("missing value for {flag}"));
        }
    }
}

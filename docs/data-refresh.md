# Scheduled data refresh

`.github/workflows/data-refresh.yml` rebuilds the Europe dataset from the
upstream timetable feeds every Monday at 03:17 UTC, checks it against the
quality gates, and publishes it to the R2 bucket `aetrain-data`. The same
workflow can be run by hand as a dry run. This page is the operator guide; the
storage layout is in [data-storage.md](./data-storage.md), the sources in
[data/manifests/README.md](../data/manifests/README.md).

## What a run does

1. Free disk space (hosted runners only), install the toolchain from
   `rust-toolchain.toml`, restore the cargo and raw-source caches.
2. Write `.env.pipeline` from repository secrets (values are masked with
   `::add-mask::`, the file is mode 600 and deleted at the end).
3. `aetrain-pipeline fetch` for the target's source closure. Honours `sha256`
   pins (a mismatch is a hard error) and rewrites
   `data/manifests/sources.lock.toml`. `force_fetch` adds `--force`. Maps come
   from R2, not Geofabrik (see "Map data").
4. `scripts/fetch-previous-runtime.sh` downloads `cities.json` of the
   currently published dataset from the public R2 URL (via `current.json`,
   sha256-checked against its manifest).
5. `aetrain-pipeline run --target europe-validated --previous-runtime ...
   --dataset-out dist-data` builds the national targets and the aggregate
   (so `city-id-redirects.json` is generated) and writes the versioned layout.
   The fetch inside `run` is a cache hit after step 3.
6. `scripts/check-dataset-gates.mjs` evaluates the quality gates. Any hard
   failure fails the job and the publish step is skipped.
7. Quality reports are uploaded as the `data-refresh-reports` artifact
   (30 days), whether or not the gates passed.
8. If publishing is on and the gates passed, the versioned dataset directory
   (`dist-data`) plus `gates.json` is uploaded as the `dataset-publish-bundle`
   artifact (retention 3 days). Nothing above has Cloudflare credentials.
9. The separate `publish` job (`needs: refresh`) runs only when publishing is
   on, the gates passed and the run is on the default branch. It uses the
   `data-publish` environment, downloads the bundle, re-checks `gates.json`,
   the dataset version, and every artifact's size and sha256 against the
   dataset manifest (`publish-dataset.mjs --dry-run`, no credentials), then
   runs `scripts/publish-dataset.mjs`, which uploads, verifies from the public
   URL and only then flips `datasets/current.json`.
10. The refresh job summary shows dataset version, previous version, gate
    results, cities per country and the ingest drop report; the publish job
    summary shows the publish result and the rollback command.

Publishing is on for scheduled runs. For manual runs it is controlled by the
`publish` input, which defaults to **off**. A manual run with `publish` off
ends with `publish-dataset.mjs --dry-run` (size and compression plan, no
network writes).

## Map data

Railway tracks come from OpenStreetMap through Geofabrik. The full files are
53 GB for the 133 regions, and Geofabrik's free server answers `403` when a
hosted runner asks for them one after another. The build only reads the
railway lines, so they are extracted once and stored in R2:

- `rail-extracts/<version>/` in the `aetrain-data` bucket holds one
  `<source id>.rail.bin.gz` per region. Versions are derived from the content
  and never change.
- `data/manifests/rail-extracts.lock.toml` pins the version in use, with the
  sha256 of every file and the Geofabrik file it was made from. Every pipeline
  command reads it; a changed or missing file is a hard error, never a silent
  fallback to Geofabrik.
- The data is © OpenStreetMap contributors, ODbL 1.0, as is the derived
  extract. The attribution shown in the app is unchanged.

### Updating the maps

Tracks change slowly, so do this every one to three months, on a machine with
about 60 GB free. It is not scheduled. From the repository root:

```sh
# 1. Download changed maps, one at a time with a one-minute pause. If
#    Geofabrik refuses, wait a few hours and run it again: it resumes.
cargo run --release -p aetrain-pipeline -- fetch --upstream-maps \
  --manifest data/manifests/europe.gtfs.sources.toml --target europe-validated

# 2. Extract the railways and rewrite rail-extracts.lock.toml.
cargo run --release -p aetrain-pipeline -- rail-extracts \
  --manifest data/manifests/europe.gtfs.sources.toml --target europe-validated \
  --dataset-out data/build/rail-extracts

# 3. Upload and verify from the public URL (needs `npx wrangler login`).
node scripts/publish-dataset.mjs --input data/build/rail-extracts --no-current
```

Then open a PR with the new lock file and run the workflow on that branch with
`publish` off. Upload before merging: until step 3 succeeds the pinned files do
not exist. To go back to older maps, revert the lock file; do not delete
versions that a lock file on `main` still names.

After adding a Geofabrik source to the manifest, run the same steps. A test
fails while a source has no extract. `--upstream-maps` on `run` or `build` uses
the full files, for comparing the two.

## Secrets and variables to create

Settings -> Secrets and variables -> Actions, except the three Cloudflare
secrets, which belong to the `data-publish` environment (next section).

| Name | Kind | Needed for | Notes |
|---|---|---|---|
| `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY` | **environment** secrets (`data-publish`) | publishing | See "R2 key" below. Do not add them as repository secrets. |
| `CLOUDFLARE_ACCOUNT_ID` | **environment** secret (`data-publish`) | publishing | Cloudflare dashboard, any zone/Workers page, right sidebar. Not sensitive but kept next to the key. |
| `TRAFIKLAB_API_KEY` | secret | Sweden (`se-national`) | Free key from trafiklab.se (GTFS Sweden 3). Required when publishing. |
| `AETRAIN_ACCEPT_BE_SNCB` | variable | Belgium (`be-national`) | Set to `1` only after reading the SNCB/NMBS licence linked in `.env.pipeline.example`. A licence acceptance is a decision, not a secret, hence a variable. Required when publishing. |
| `RDM_TIMETABLE_URL` | secret | Great Britain (`gb-national`) | Optional: `gb-national` is not an input of `europe-validated`. A presigned URL expires, so prefer a stable location. |
| `AETRAIN_DATA_PUBLIC_URL` | variable, optional | previous-dataset download, publish verification | Defaults to the r2.dev URL in `scripts/publish-dataset.mjs`. Set it when the bucket moves to a custom domain. |
| `DATA_REFRESH_RUNNER` | variable, optional | runner choice | A single `runs-on` label. Default `ubuntu-latest`. |
| `DATA_REFRESH_TIMEOUT_MINUTES` | variable, optional | job timeout | Default 345 (hosted runners stop at 360). |
| `DATA_REFRESH_TARGET` | variable, optional | build target | Default `europe-validated`. |
| `DATA_REFRESH_CACHE_DIR` | variable, optional | self-hosted | Absolute persistent directory used instead of `data/cache`; disables the actions/cache steps. |
| `DATA_REFRESH_OPEN_LOCK_PR` | variable, optional | lock-file PR | `true` lets scheduled runs open the lock-file PR (see below). |

The workflow refuses to publish when `TRAFIKLAB_API_KEY` or
`AETRAIN_ACCEPT_BE_SNCB` is missing: the pipeline silently skips a source
whose credentials are absent, which would publish a dataset without that
country. (The per-country regression gate would also catch it, but failing
early is clearer.) On dry runs it only warns.

### The `data-publish` environment (one-time setup)

The Cloudflare credentials are only readable by the `publish` job, which
declares `environment: data-publish`. The fetch/build/gate job never sees them,
so a compromised build dependency or feed cannot read the key.

1. Settings -> Environments -> New environment -> `data-publish`.
2. Deployment branches and tags -> Selected branches and tags -> add the
   default branch only (for example `main`). This is the real lock: a run on
   any other branch is refused access to the environment and its secrets. (The
   job also has `if: github.ref == refs/heads/<default branch>` as a second
   check.)
3. Optional: Required reviewers, to make every weekly publish wait for a
   human approval. Scheduled runs then pause at the `publish` job until
   someone approves in the Actions UI; leave it off for fully unattended
   publishing.
4. Add the environment secrets `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY` and
   `CLOUDFLARE_ACCOUNT_ID` there, and delete any repository-level copies.

If the environment does not exist yet, GitHub creates it unprotected on the
first run that references it and the secrets will be empty (the publish step
then fails with a clear error); do the setup before the first publishing run.

### R2 key

`scripts/publish-dataset.mjs` and `scripts/rollback-dataset.sh` upload through
`scripts/r2-put.mjs`, which calls R2's S3 API with a key that can only touch
the `aetrain-data` bucket. An account API token ("Workers R2 Storage: Edit")
would cover every bucket in the account, including those of other products, so
do not use one here.

1. Cloudflare dashboard -> R2 -> Manage R2 API Tokens -> Create API token.
2. Permissions: **Object Read & Write**.
3. Specify bucket: **Apply to specific buckets only** -> `aetrain-data`.
4. Set a TTL and rotate it (for example yearly). IP filtering is not useful
   because hosted runners have no fixed addresses.
5. From a terminal, store the two S3 values it shows (not the "Token value").
   Each command asks for its value:

   ```bash
   gh secret set R2_ACCESS_KEY_ID --env data-publish -R schiste/aetrain
   gh secret set R2_SECRET_ACCESS_KEY --env data-publish -R schiste/aetrain
   ```

Without these variables the scripts use your local `wrangler login` session.

## Runner requirements

Time, disk and memory up to the quality gates were measured on a standard hosted
runner on 2026-12-29 (run 52539029829, without Sweden). The departures and
publish steps have not run there yet. The fetch
and build steps print `df -h` and the size of the cache directory.

| Resource | Estimate | Standard hosted runner | Verdict |
|---|---|---|---|
| Wall clock | Measured: 1 h 14 min up to the quality gates (fetch 25 min, build 42 min, of which Germany 21 min). Departures and publish come on top | 6 h hard limit | Fits, with margin; the job timeout is 345 min. |
| Disk | Measured: about 25 GB used from the cleanup step to the end of the build, of which the raw cache is 1.6 GB. Departures and brotli staging come on top | 109 GB free after the cleanup step, 86 GB before it | Fits: 84 GB was still free after the build. |
| RAM | Measured: 15.0 GB peak, reached while building `de-national`; no later target, the aggregate included, went above it | 16 GB, plus 12 GB of swap the job adds | Fits, but Germany uses nearly all of the RAM, so keep the swap. The build prints the peak after each target. It stops with an error at 26 GB of address space, because a runner that runs out of memory loses contact with GitHub and its log. |
| Cache | raw sources are the large part | 10 GB per repository, LRU eviction | See below. |

Why the disk cleanup exists: the preinstalled .NET, Android SDK, GHC and CodeQL
bundles are about 25 GB and this job never uses them. The step is skipped on
self-hosted runners.

If a run exceeds the limits, set the repository variable
`DATA_REFRESH_RUNNER` to a larger GitHub-hosted runner label (Settings ->
Actions -> Runners -> New runner -> hosted runner, for example 8 cores, 32 GB,
300 GB SSD) or to a self-hosted runner label. On a self-hosted runner also set
`DATA_REFRESH_CACHE_DIR` to a persistent directory (so feeds are not
re-downloaded every week) and, if needed, `DATA_REFRESH_TIMEOUT_MINUTES`. The
runner needs `bash`, `curl`, `jq`, `rustup`, Node 22 (installed by the
workflow), and outbound access to the feed hosts and Cloudflare.

### What is cached

| Cache | Path | Key | Notes |
|---|---|---|---|
| cargo | `~/.cargo/registry`, `~/.cargo/git`, `target` | `Cargo.lock` + `rust-toolchain.toml` | Same approach as `ci.yml`, separate key prefix. |
| raw sources | `data/cache` (all `raw/<source id>/` downloads and `source-state.json` with ETags) | `data-refresh-raw-v1-<hash of data/manifests/*.toml>-<run id>`, restore-keys: same hash prefix, then any `data-refresh-raw-v1-` | A new entry is saved each run (caches are immutable). `data/manifests/*.toml` includes `sources.lock.toml` once it is tracked, which gives the "keyed by lock file hash" behaviour. `force_fetch` skips the restore. |

GitHub keeps 10 GB per repository and evicts least-recently-used entries. A
multi-GB raw cache plus the cargo cache plus Playwright browsers can exceed
that, in which case older entries disappear and a run starts cold (slower,
never wrong: the cache only avoids downloads). Large sources can be excluded
from caching later by moving them out of `data/cache`; today everything the
fetch step stores is cached. The raw cache is saved even when a later step
fails, so a gate failure does not discard the downloads.

## Dry run

Actions -> Data refresh -> Run workflow, leave `publish` unchecked.

- Everything up to and including the gates runs; the last step prints the
  publish plan and nothing is written to R2.
- `force_fetch` re-downloads every source (use it when you suspect a stale
  cache).
- `open_lock_pr` opens the lock-file PR (see below) when the lock file changed.
- Download the `data-refresh-reports` artifact for the quality reports,
  `gates.json`/`gates.md`, the new and previous `current.json`.

Locally, the same pipeline steps are:

```sh
cargo run --release -p aetrain-pipeline -- fetch --manifest data/manifests/europe.gtfs.sources.toml --target europe-validated
scripts/fetch-previous-runtime.sh --out previous-runtime
cargo run --release -p aetrain-pipeline -- run --manifest data/manifests/europe.gtfs.sources.toml \
  --target europe-validated --previous-runtime previous-runtime --dataset-out dist-data
node scripts/check-dataset-gates.mjs --target-root data/build/stage1/europe-validated --previous-runtime previous-runtime
node scripts/publish-dataset.mjs --input dist-data --dry-run
```

## Quality gates

Gates are evaluated by `scripts/check-dataset-gates.mjs` against
`data/build/stage1/<target>/quality/` using the policy in
`data/manifests/refresh-gates.json`. The pipeline already computes gate results
(`quality/quality-report.json`, `gate_results`) and only enforces a subset
itself (the customer-facing geometry hard gates, for
`customer_facing_scope_only` targets). The checker makes every one of them
release-blocking:

| Check | Hard failure when |
|---|---|
| Pipeline gates (`pipeline:<gate id>`) | any `gate_results` entry has `status = fail`, unless relaxed by the policy (below) |
| Required gates (`required_gates`) | a gate listed there is missing from `gate_results`, or fails; `advisory_gates` and `gate_ceilings` cannot relax it. Today: `degenerate_route_geometry_count_zero` and `domestic_straight_line_fallback_count_zero` |
| Residual cities (`residual_station_like_city_count`, `residual_zz_city_count`) | the count exceeds the ratchet ceiling in the policy. The roadmap targets (< 100 and < 250, `docs/data-hardening-roadmap.md`) are not met by the current dataset, so the ceilings sit just above today's values (150 and 400); lower them as the data improves, never raise them without review. A value between the roadmap target and the ceiling is reported as a warning. |
| Timetable freshness (`freshness:<source id>`) | the latest `last_service_date` over a source's service patterns is earlier than today + 14 days (`min_service_horizon_days`), or a source has no dated service. `service_horizon_exempt_sources` downgrades named sources to warnings; an entry can be `{ "source_id", "until", "reason" }` so the exemption lapses after `until`. |
| Cross-border corridors (`corridor:<id>`) | a promoted or customer-facing corridor in `corridor-geometry-authorities.json` is not customer-facing ready or has unresolved cross-border routes; a corridor listed in `required_corridors` is missing. |
| Cross-border connectivity (`cross-border:<A>-<B>`) | an expected corridor in `quality/cross-border-connectivity.json` has `status = missing` (zero edges although both countries are in the dataset). Severity follows the pipeline gate `cross_border_expected_corridor_zero_edge_count_zero`, i.e. the target's gate mode: `fail` blocks, `warn` or gate off only warns. A pipeline gate in `warn` status is never blocking. |
| Regression vs published (`regression:*`) | total cities drop more than 10 % or a country with at least 20 previous cities drops more than 25 % compared with the previously published city list (`cities.json`, or the columnar `boot.json` if `cities.json` is absent). This also catches a country silently disappearing because a credential was missing. |
| Reports present | `quality-report.json` or `services.json` is missing. |

Informational only (printed in the summary): cities per country, station-like
and ZZ counts, the ingest drop report (rows dropped during ingestion), the city
data report counters.

Policy fields (`data/manifests/refresh-gates.json`): `required_gates` (ids
that must be present and pass), `advisory_gates` (ids
that only warn), `gate_ceilings` (`{ "<gate id>": { "max": N } }` ratchets),
`min_service_horizon_days`, `service_horizon_exempt_sources`,
`max_total_city_drop_pct`, `max_country_city_drop_pct`,
`country_drop_min_previous_cities`, `required_corridors`,
`min_service_sources`. Changing the policy is a reviewed code change on
purpose: relaxing a gate to get a release out should leave a trail.

### Degenerate route geometries

`degenerate_route_geometry_count_zero` (metric
`degenerate_route_geometry_count`, detail file
`quality/degenerate-route-geometries.json`) counts edge geometries that claim
to be drawn, whatever their label (`gtfs_shape_segment`,
`infrastructure_graph_fallback`, ...), while their polyline cannot follow
track: longer than 3 km and either fewer than one vertex per kilometre on
average (mean spacing > 1 km) or one straight segment longer than 15 km. The
rule lives in `polyline_is_degenerate` (`aetrain-normalize/src/geo.rs`).
Honest `straight_line_fallback` geometries are not counted here; the
straight-line gates count them.

The case it guards against: DELFI (de-delfi-gtfs) publishes `shapes.txt`
with one vertex per stop, so every DE hop used to be drawn as a straight
line labelled `gtfs_shape_segment` and escaped
`domestic_straight_line_fallback_count`. Thresholds come from the
2026-12-06 build: the 99th percentile of mean vertex spacing is 325 m for
railway-graph paths and at most 680 m for every real feed shape (OeBB,
Digitraffic, Irish Rail, Luxembourg, Renfe), against a 3.6 km median for
DELFI. Real shapes simplify straight track to long chords (up to 13.7 km in
Digitraffic), railway-graph paths never contain a segment over 5 km (the
station snap distance), while the chords of fake shapes start at 33 km (the
OVapi international shapes cross Germany in 33-501 km chords).

The pipeline applies the same rule when it builds geometries: a degenerate
shape segment or railway path is treated as missing, the hop falls through
to the next tier (primary authority, shape, fallback OSM network,
light-rail-tagged track, out-of-service track) and becomes a
`straight_line_fallback` only if no tier has real track.

The light-rail-tagged track tier reads the `light_rail` class of the
target's Geofabrik GeoPackages (same pass, separate layer; the main networks
keep `rail`, `narrow_gauge` and `rack` only), merged with the primary
authority. OpenStreetMap tags some heavy suburban railways `light_rail`: the
Hamburg S-Bahn is mapped that way, so the S1 hop Rissen-Wedel has no `rail`
track. The tier is consulted only for hops of GTFS route types 2 and
100-117 (109 is S-Bahn), never for tram, metro or light-rail route types,
and never for road-replacement feeds; its paths go through the same
plausibility, speed and degenerate checks (provenance
`geometry:light-rail-tagged-track-tier`). The aggregate never lets a degenerate geometry win a merge or
a duration re-pick, and downgrades any that remain to a straight line
(provenance `geometry:degenerate-polyline-rejected`, counter
`degenerate_route_geometry_rejected_count`) before the aggregate authority
repair.

Two more rules keep feed errors from becoming straight lines:

- Feeds with `unroutable_hops_are_road_replacement` (Renfe, GTFS Sweden 3)
  publish some coaches as trains. A hop without any track, not even closed
  track, becomes a road service. A stop abroad with no loaded track nearby is
  no evidence, so those trains are kept. A closed line that trains still use
  needs an out-of-service map (`se-geofabrik-railways-pbf`), or its trains
  would become coaches.
- A platform more than 10 km from its station is corrected: the station moves
  when most of its platforms agree on another place, otherwise the platform
  moves to a station within 300 m of it.

Run the checker's tests with `node --test scripts/check-dataset-gates.test.mjs`
(they also run in `ci.yml`).

## sources.lock.toml maintenance

After a successful fetch the pipeline rewrites
`data/manifests/sources.lock.toml` (resolved URL, sha256, ETag, Last-Modified
per source). If it changed (or does not exist yet, as today: it is not tracked),
the run uploads it as the `sources-lock` artifact.

Opening a PR automatically is **opt-in**: it needs the `open_lock_pr` input
(manual runs) or the repository variable `DATA_REFRESH_OPEN_LOCK_PR=true`
(scheduled runs), and the repository setting "Allow GitHub Actions to create
and approve pull requests". It is a separate job (`lock-pr`) with
`contents: write` and `pull-requests: write`; the data job keeps
`contents: read`. It only runs after the whole refresh succeeded, so the lock
file in the PR matches a dataset that passed the gates.

Why opt-in rather than always on: the lock file is a record of what upstream
served on one day. An automatic PR every week turns into noise, GitHub does
not run CI on PRs created with `GITHUB_TOKEN` (so the PR has no checks until a
human pushes to it), and the write token should not exist in a job that handles
data-source credentials unless someone chose that. The manual path is: download
the `sources-lock` artifact, copy it to `data/manifests/sources.lock.toml`,
review the diff, commit it.

## Rollback

Published versions are immutable; rolling back only re-points
`datasets/current.json`. The job summary of every publishing run names the
previous version, and the `data-refresh-reports` artifact contains
`previous-current.json`.

```sh
npx wrangler login   # or set the R2 key variables (see "R2 key")
scripts/rollback-dataset.sh --show                          # what is live now
scripts/rollback-dataset.sh --version 20261130-031702.123456 --dry-run
scripts/rollback-dataset.sh --version 20261130-031702.123456
```

The script re-downloads the target version's `manifest.json` and every
artifact from the public URL and verifies size and sha256 first; on any
mismatch it exits without touching `current.json`. It then uploads the new
pointer (`Cache-Control: public, max-age=60, must-revalidate`), re-fetches it
and compares. The previous pointer is saved to `./current.json.before-rollback`,
so a rollback is itself reversible with `--version <that version>`. Clients pick
the change up within about a minute.

Old versions stay in the bucket until deleted (`wrangler r2 object delete`);
do not delete the one you may need to roll back to. Weekly versions are large:
prune versions older than a few releases periodically.

## Known gaps

- `scripts/fetch-previous-runtime.sh` and the pipeline's
  `--previous-runtime` (city-id redirects) still read `cities.json`. The gate
  checker also accepts `boot.json`, but a dataset published with `--boot-only`
  (no `cities.json`) would break the previous-dataset download until those two
  learn the boot format. The workflow does not use `--boot-only`.
- The time and disk use of departures and publish are unknown until the first
  complete run.
- The default target is `europe-validated`, the manifest's default.
  `europe-customer-facing` (release-scope aggregate) can be built by setting
  `DATA_REFRESH_TARGET`, but it exports no web-debug projection, so
  `--dataset-out` would produce no layout for it.

## Dated departures

The release job runs `python3 tools/journey-data.py --release dist-data` after the rail gates. The builder reads stop identities from that version's normalized rail services and checks the raw source archive hashes against its attribution records. It uses Python 3.11 or later. The local Europe trial has a separate cache and separate output.

The publisher uploads the verified schedules to `departures/<dataset_version>/` before advancing the rail dataset. Its staging pointer is local metadata only. Always use `--no-current` for schedules. The browser requests departures for the version of the active map, so rollback switches both together. For a local verification run, use `node scripts/publish-dataset.mjs --input data/build/release-schedules/public --no-current --dry-run`. Set `AETRAIN_WRANGLER=wrangler` to use an installed Wrangler CLI for uploads.

# Source Manifests

Manifests define what Stage 1 ingests and which build targets are exported.

The default policy is:

- include every feed we can normalize with acceptable confidence
- include intercity rail, regional rail, and ferry
- exclude unsupported or untrusted feeds until an adapter exists

Manifests belong in version control because they are part of the product
definition, not just build tooling.

The current `stage1.sources.toml` includes:

- one `sncf-fr` target using the `sncf_fr` adapter
- the official SNCF static GTFS export
- the official SNCF passenger-station reference export
- the official SNCF RFN line-geometry export used for route-shape fallback

The `registry.europe.toml` manifest is intentionally a design-time manifest for
the future canonical Europe-wide registry. It defines the seed/refresh contract
for official municipality identity, official station identity, station-city
membership, Wikidata enrichment, and OSM station-observation sources, but it is
not wired into the current fetch/build CLI yet.

Manifest structure:

- `[[target]]`: a durable named build target, its adapter, source membership,
  and export policy
- `[[source]]`: a raw feed or supplementary dataset with fetch metadata and
  normalization role

Registry sources also declare:

- `authority_role`: what the source is allowed to decide, such as
  `municipality_identity`, `station_identity`, `station_city_membership`, or
  `enrichment`
- `trust_tier`: source class, such as `official`, `linked_open_data`, or
  `community`
- `country_codes`: explicit coverage for national authority sources

Aggregate targets may also declare:

- `registry_overlay_path`: registry-backed city authority used during
  aggregation
- `registry_source_manifest_path`: registry-source authority contract used to
  emit `quality/registry-source-coverage.json` and enforce the
  `source_contract_error_count_zero` gate
- `complete_registry_country_codes`: countries where the registry overlay is
  complete enough to forbid feed-created canonical cities
- `geometry_authority_registry_path`: the infrastructure-geometry authority
  registry that defines which countries and corridors are merely tracked versus
  promoted and held to zero-regression gates

The `role` field matters once a target has more than one source of the same
kind. Adapters should resolve sources by declared role such as `schedule` or
`stations_reference`, not by positional assumptions.

For the SNCF target, the route-geometry precedence is:

- GTFS `shapes.txt` when the timetable feed provides usable shapes
- the RFN geometry source via the `rail_geometry` role when GTFS has no shapes
- straight-line fallback only when neither source can provide a usable path

## Edge itinerary manifests

Two manifests drive the edge-enrichment stage (itinerary fields on
`TravelEdge`, see ARCHITECTURE.md "Itinerary fields"). Both are embedded in the
binary as defaults and read from this directory when present, so a run can
override them without a rebuild.

`edge-service-rules.toml`:

- `[transfer]`: `default_min_change_minutes`, `max_changes`, and optional
  per-city `city_overrides` used by the bounded transfer search.
- `[night]`: night-train brand names and the time rule (departure window and
  minimum ride length).
- `[[class_rules]]`: ordered regexes for the generic GTFS route types only
  (2, 3, unknown). Specific route types are classified from data and never
  consult names. First match wins.
- `[[source_class_defaults]]`: a default class for a whole source (for example
  the Renfe Cercanias feed is suburban).
- `[[source_operators]]`: the operator name to use when a feed has no agency
  names.

The file is validated on load (bad regexes or empty brand names fail the run).

`booking-providers.toml`: one `[[provider]]` per operator booking site with
`id`, `name`, `homepage`, `match` regexes (matched against the operator name),
`prefill`, optional `url_template` and `source` (where the pattern was
verified). Rules:

- https only, and only the placeholders `{from} {to} {date} {time}`.
- `prefill = true` requires a `url_template` backed by a public, documented
  pattern named in `source`. Without one, set `prefill = false` and the app
  links to `homepage`. Never guess a query string.
- If a placeholder has no value at render time the homepage is used.

Sources may also carry a version probe URL when the download endpoint does not
publish stable `ETag` or `Last-Modified` headers. That lets the pipeline skip
unchanged sources without redownloading them blindly.

Sources can also carry a `resolver` when the manifest should point at an
official catalog instead of a brittle dated file URL.

Current resolver types:

- `html_latest_match`: scrapes a public dataset page and picks the latest
  matching link
- `udata_latest_resource`: resolves the latest matching file from a Udata-style
  dataset API such as `data.public.lu`
- `directory_listing_cascade`: walks one or more directory-listing pages and
  picks the latest matching link at each step
- `ckan_latest_resource`: resolves the latest matching file from a CKAN
  `package_show` response

Link matching reads `href="..."` and `data-download="..."` attributes and ranks
matches by their last path segment (file or directory name).

Timetable-year feeds (one file or dataset per timetable year, such as
`ch-gtfs` and `at-oebb-gtfs`) set `timetable_year = true` on the
`html_latest_match` resolver or on a `directory_listing_cascade` step, with a
`(?P<year>\d{4})` capture group in `href_pattern`. The resolver then takes the
newest year that is in effect 21 days from today (a timetable year starts on
the second Sunday of December of the previous year) and skips years published
early, so a December build switches to the next year before the 14-day
service-horizon gate fails, without a manifest edit. If only a future year is
listed, it is used. If the operator has not published the next year yet (ÖBB
usually publishes days before the change), the feed keeps the current year and
the horizon gate reports it until the new file appears.

Resolvers are expected to produce a concrete download URL. The fetch cache then
stores both:

- the configured manifest URL
- the resolved concrete download URL

That makes change detection and audit trails explicit when a catalog rotates
resource URLs over time.

## Upstream pinning and the lock file

Each `[[source]]` may declare an optional `sha256` field: the lowercase hex
SHA-256 (64 digits) of the file the source is expected to download.

```toml
[[source]]
id = "sncf-fr-gtfs"
url = "https://example.org/gtfs.zip"
sha256 = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
```

- When `sha256` is present, a mismatch after download is a hard error that
  names the source; the bad file is discarded and never enters the cache. A
  cached copy whose recorded digest differs from the pin is re-downloaded and
  re-verified rather than reused.
- `data/manifests/sources.lock.toml` records `source_id`, `url` (the resolved
  download URL), `sha256`, `fetched_at`, `etag` and `last_modified` for every
  source after each successful fetch. It is refreshed automatically when the
  `data/manifests` directory exists relative to the working directory; commit
  it so changes to upstream data show up in review.
- Locked mode (`FetchOptions { locked: true, .. }`, exposed by
  `fetch_sources_with_options`) errors before any network access if an active
  source has no `sha256`, then verifies every fetched file against both the
  pin and the lock file. It never rewrites the lock file. Intended for CI and
  release builds. CLI usage:

  ```sh
  cargo run -p aetrain-pipeline -- fetch --locked   # also: run --locked
  cargo run -p aetrain-pipeline -- build --locked
  ```

  With `fetch`/`run`, `--locked` calls `fetch_sources_with_options` with
  `locked: true`. With `build` (which reuses the cache without network
  access), `--locked` re-hashes each cached file and checks it against the
  manifest `sha256` pin and the `sources.lock.toml` next to the manifest
  (`verify_cached_sources`), failing on any mismatch or unpinned source.
- Downloads are capped (`FetchOptions::max_download_bytes`, default 4 GiB),
  retried up to 3 attempts with exponential backoff (2s, 4s) on transient
  errors (connection failures, timeouts, HTTP 5xx/408/429, truncated bodies),
  and bounded by a 2 hour per-request timeout. Client errors (4xx), payload
  validation failures, size-cap violations and hash mismatches are never
  retried.

## City enrichment (Wikidata snapshot)

A source with `adapter = "wikidata_sparql"` is a *snapshot* source: instead of
one download, the pipeline queries `https://query.wikidata.org/sparql` and
writes a deterministic JSON file (`cache/raw/<id>/wikidata-settlements.json`).

```toml
[[source]]
id = "wikidata-settlements"
kind = "supplementary"
country_code = "ZZ"
adapter = "wikidata_sparql"
role = "city_enrichment"
url = "https://query.wikidata.org/sparql"
file_name = "wikidata-settlements.json"
sparql_country_codes = ["AT", "CH", "CZ", ...]   # ISO 3166-1 alpha-2, one query series each
```

- Query: items with P17 = the country, coordinates (P625), a railway station
  (Q55488) located in them (P131), and a settlement/municipality type
  (Q486972 / Q15284). Per item: QID, coordinate, sitelink count, latest
  point-in-time population (P1082), labels and aliases in en, de, fr, it, es,
  nl, pl, cs, pt, sv, da, no, fi, hu, ro, plus native names (P1705).
- Bounded and polite: pages of 400 items per country (`ORDER BY ?item`,
  `LIMIT/OFFSET`, at most 200 pages per country), a 1.5 s pause between
  requests, 3 attempts with backoff, and the shared client User-Agent
  `aetrain-pipeline/0.1 (+https://github.com/schiste/aetrain)`.
- Cached like every source. A cached snapshot is reused until `--force`;
  there is no remote probe, so refreshing is always explicit. `--locked` never
  queries: it requires a cached file whose sha256 matches the manifest pin and
  `sources.lock.toml`. To publish a refresh: `fetch --force`, copy the new
  sha256 from `sources.lock.toml` into the manifest `sha256` field, commit both.
- Aggregate targets may list such a source in `source_ids` (the only sources
  they may declare). The aggregate then enriches its cities from the cache.

Enrichment rules (`pipeline/city_enrichment.rs`):

- Matching: an existing `wikidata_qid` on the city wins; otherwise normalized
  display name or alias (and its station-qualifier-stripped stem) must equal a
  normalized Wikidata name, in the same country, within 15 km. Several
  candidates: larger population, then more sitelinks, then nearer; a tie on
  population and sitelinks is ambiguous and skipped (counted). When two cities
  claim one entity the nearer one keeps it.
- Applied: `wikidata_qid` (if missing), `population` (only when the city has
  none), `aliases` (merged, de-duplicated by normalized form, at most 24 added;
  `display_name` is never changed).
- `interest_score` (1-10, recomputed for every city when a snapshot is
  configured, deterministic): components on a log scale clamped to 0..1 are
  sitelinks `ln(1+n)/ln(151)`, population `ln(p/1000)/ln(3000)`, stations
  `ln(1+n)/ln(13)` and rail degree `ln(1+d)/ln(41)`. Matched cities:
  `1 + 9*(0.40*sitelinks + 0.35*population + 0.10*stations + 0.15*degree)`.
  Unmatched cities (no sitelinks) span 1-6: `1 + 5*(0.40*population +
  0.30*stations + 0.30*degree)`. Station-shaped names are capped at 2.

## Country from geometry and city ID redirects

Aggregate targets assign every city's `country_code` from the vendored
Natural Earth boundaries (`data/reference/`), using the feed country only as a
fallback (see `ARCHITECTURE.md`, Decision 5). Counters and the
`quality/city-data-report.json` artifact record corrections, unknown-country
fills, border cases kept as the feed's, unresolved cities, Wikidata
matched/ambiguous/unmatched counts and population coverage.

Changed city IDs are published as `city-id-redirects.json` next to `cities.json`
in the canonical and runtime exports:

```json
{ "schema_version": 1, "dataset_version": "...", "generated_at": "...",
  "redirects": { "praha-de-979d6318": "praha-cz-979d6318" } }
```

Pass the previous production runtime directory so redirects cover every ID that
vanished from `cities.json`:

```sh
cargo run -p aetrain-pipeline -- run --target europe-validated \
  --previous-runtime apps/web/public/data/production \
  --sync-web-debug apps/web/public/data/production
```

Without `--previous-runtime` only this run's own country corrections are
emitted. For a vanished ID the order is: this run's renames/merges, same
Wikidata QID, then same normalized name within 10 km (unique or clearly
nearest). Live IDs are never redirected; IDs with no destination are counted
(`city_id_redirect_unmapped_previous_count`).

## Ingestion drop accounting

GTFS and station-reference ingestion skip rows that cannot be used. The skips
are counted and reported (build counters and the `ingest_drop_report` section
of the quality report): `gtfs_invalid_coordinate_row_count`,
`station_reference_invalid_coordinate_count`,
`gtfs_placeholder_station_name_count` and `gtfs_duplicate_station_key_count`
(first occurrence wins; includes ordinary child stops that share a parent
station). Coordinates must be finite with latitude in [-90, 90] and longitude
in [-180, 180].

## Authenticated, gated and converted sources

Some national feeds are not anonymous downloads. A `[[source]]` can declare how
it is reached, but secrets never live in a manifest: the manifest only names
environment variables.

### Credentials (`auth`)

```toml
auth = { kind = "query",  param = "key", env = "TRAFIKLAB_API_KEY" }
auth = { kind = "header", header = "Ocp-Apim-Subscription-Key", env = "NTA_API_KEY" }
auth = { kind = "basic",  user_env = "SOME_USER", password_env = "SOME_PASSWORD" }
auth = { kind = "bearer", env = "SOME_TOKEN" }
```

- Values are read from the process environment, falling back to an optional
  `.env.pipeline` file in the working directory (override the path with
  `AETRAIN_ENV_FILE`). The file is gitignored; copy `.env.pipeline.example`.
  Format: `KEY=VALUE` lines, optional `export `, `#` comments, single or
  double quoted values, no interpolation. Process variables win over the file.
- Credentials are attached to the download and probe requests only. The URL
  stored in `sources.lock.toml` and `data/cache/source-state.json` never
  contains them (query keys are not part of the stored URL), and every error
  message is scrubbed of the secret values (raw and percent-encoded).
- **Credential origins.** Credentials are only sent to an allowed origin
  (scheme, host and effective port; default ports are normalised). The allowed
  origin is that of the source's `url`. When a `resolver` returns a download
  link on another host the fetch fails, naming only the source id and the
  host, and no request (probe or download) is sent there. If a provider
  legitimately serves files from a CDN host, list it explicitly:

  ```toml
  credential_origins = ["https://cdn.example.com"]  # resolver links to this CDN
  ```

  Entries must be bare `https` origins (no userinfo, path, query or fragment);
  the manifest fails to load otherwise. `url_env` sources are exempt because
  the environment URL itself is the trusted location (cross-origin redirects
  are still refused). No current credentialed source uses a resolver, so none
  needs `credential_origins`; the check is enforced at runtime rather than by
  forbidding `auth` + `resolver` at load, since same-origin resolvers are fine.
- Missing or empty variable: the source is **skipped with a warning** on
  stderr, the targets that depend on its schedule are dropped from the run
  (and from aggregates such as `europe-validated`), and the rest builds. With
  `--locked` an active source that cannot be fetched is an **error** instead,
  so release builds never silently lose a country.
- Token-exchange flows are not implemented; no current source needs one (the
  UK Rail Data Marketplace has no pull API, see below).

### Licence gating (`licence_acceptance`)

```toml
licence_acceptance = { terms_url = "https://...", accepted_by_env = "AETRAIN_ACCEPT_BE_SNCB" }
```

The source is skipped (same rules as missing credentials) until the variable
is set to `1`, `true`, `yes` or `accepted`. Set it only after reading
`terms_url`. Currently applied to Belgium (SNCB/NMBS). The Netherlands (OVapi)
needs no gate, see `docs/europe-rail-data-onboarding.md`.

### Location from the environment (`url_env`) and local files

For products without a stable public URL (UK Rail Data Marketplace), set
`url_env = "NAME"` and `file_name`. The URL is read from `NAME`, may be an
HTTPS (presigned) URL or `file:///absolute/path.zip`, is treated as a secret
(redacted from errors) and is stored as `env:NAME` in the lock file. `url`
remains a documentation placeholder.

### Static request headers (`request_headers`)

Non-secret headers sent with every request to a source, for example
`request_headers = { "Accept-Encoding" = "gzip" }` for Digitraffic, whose
CloudFront front end rejects GETs without it.

### Converters (`converter`)

```toml
converter = { kind = "cif_gtfs", stations_url = "https://naptan.api.dft.gov.uk/v1/access-nodes?dataFormat=csv&atcoAreaCodes=910" }
```

After the raw download the `aetrain-cif` crate converts the GB timetable CIF to
a deterministic GTFS zip stored under `raw/<source id>/converted/`. That zip is
what the `gtfs_basic` adapter ingests, and it is what `sha256` pins and
`sources.lock.toml` record. The same crate ships a CLI:
`cargo run -p aetrain-cif -- convert --cif timetable.zip --stations naptan.csv --out gb.gtfs.zip`.

### Source status in this manifest

| Source | Access | Variables |
|---|---|---|
| `se-trafiklab-gtfs` | query key | `TRAFIKLAB_API_KEY` |
| `ie-nta-irish-rail-gtfs` | anonymous | none |
| `fi-digitraffic-gtfs` | anonymous, gzip header | none |
| `be-sncb-gtfs` | licence gate | `AETRAIN_ACCEPT_BE_SNCB=1` |
| `gb-rdm-timetable-cif` | location from env, CIF converter | `RDM_TIMETABLE_URL` |

`access_note` (free text) documents how a source is reached when no structured
`auth` applies; it is informational only. Authenticated sources use a client that
refuses cross-origin redirects and refuse to send credentials over non-https URLs
(loopback excepted). `probe = false` (with optional `refresh_after_hours`) disables
the HEAD change-detection request for quota-limited APIs such as Trafiklab. Every
download path, including `file://` copies and converter reference files, streams
to a temporary file, hashes incrementally and enforces `max_download_bytes`.

Aggregate targets also accept two cross-border quality settings:

- `cross_border_corridor_gate`: `"warn"` (default), `"fail"` or `"off"`. Controls
  the `cross_border_expected_corridor_zero_edge_count_zero` gate, which counts
  expected corridors that have zero edges although both countries are present
  in the build. `"fail"` makes it a failing (and, for customer-facing targets,
  release-blocking) gate.
- `expected_cross_border_corridors`: extra corridors such as `["BE-NL", "DE-PL"]`
  added to the built-in list (FR-ES, FR-CH, FR-DE, FR-BE, FR-IT, DE-AT, DE-CH,
  DE-NL, DE-DK, AT-IT, CH-IT, NO-SE, SE-DK). Add the corridors of every newly
  onboarded country here so a missing border link is caught by the gate.

Station identity across feeds is not configured per target: the aggregate stage
always unifies stations by UIC, Wikidata QID, and name+distance evidence (see
`docs/city-registry-layer.md`, "Cross-Feed Station And City Identity" for the
rules and per-feed UIC conventions). When onboarding a feed, check that its
`stop_id`/`parent_station` carry a UIC (7 or 8 digits, optionally wrapped such
as `StopArea:OCE87686006` or platform-suffixed such as `8503000:0:7`); feeds
that publish only IFOPT ids rely on the name+distance rules, and their
decisions appear in `quality/station-identity.json`. The aggregate also writes
`quality/cross-border-connectivity.json`.

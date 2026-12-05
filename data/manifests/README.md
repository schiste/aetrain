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

## Ingestion drop accounting

GTFS and station-reference ingestion skip rows that cannot be used. The skips
are counted and reported (build counters and the `ingest_drop_report` section
of the quality report): `gtfs_invalid_coordinate_row_count`,
`station_reference_invalid_coordinate_count`,
`gtfs_placeholder_station_name_count` and `gtfs_duplicate_station_key_count`
(first occurrence wins; includes ordinary child stops that share a parent
station). Coordinates must be finite with latitude in [-90, 90] and longitude
in [-180, 180].

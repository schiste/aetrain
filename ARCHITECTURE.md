# Aetrain Architecture

This document defines the product architecture and the technical decisions that
matter before implementation scale-up. It is intentionally opinionated: the
goal is to remove ambiguity, not to list every possible future option.

## Product Thesis

Aetrain is a client-side European rail journey builder.

The product is city-first for users, data-driven under the hood, and shareable
by URL without requiring server-side trip storage.

The core loop is:

1. Pick cities visually.
2. Build and edit a multi-stop journey.
3. Explore what is reachable next.
4. Share the exact journey via the URL.

## Stage Model

### Stage 1: Static Journey Builder on Real Data

Stage 1 is the foundation, not a throwaway prototype.

It includes:

- Journey building UX
- Real transport datasets (GTFS and supplementary sources where needed)
- Canonical normalization from raw operator data to Aetrain entities
- Build-time Wikidata enrichment
- URL-portable journey state
- Fastest-travel-time routing semantics only
- Static hosting only

It explicitly excludes:

- Server-side trip storage
- User accounts
- Live timetable APIs
- Political border rendering

### Stage 2: Smarter Static Planning

Stage 2 improves decision quality on top of the same static architecture:

- Better cross-border stitching
- Better train-type filtering
- Better recommendation quality
- Better constraint handling (time, interest, trip shape)
- Better enrichment quality and search quality

### Stage 3: Dynamic Platform Features

Only after Stage 1 and 2 are solid do we introduce runtime services:

- Live timetable and disruption layers
- Affiliate and commercial integrations
- Accounts and saved trips
- Community or sharing features beyond URL portability
- Server-assisted optimization or AI itinerary generation

## Architecture Principles

### 1. Static-first at runtime

The web app must work as a static site. Dataset generation is allowed to be
heavy; serving the app should remain simple.

Consequence:

- The browser consumes generated artifacts.
- Any expensive normalization or enrichment happens offline.

### 2. URL is the canonical share format

Journey state must be reconstructable from the URL alone.

Consequence:

- The app must not require backend persistence for the core product loop.
- Local storage is optional convenience only and can never be the source of
  truth for a shareable trip.

### 3. City-first product, station-aware pipeline

Users plan in cities, but transport data originates at station or stop level.

Consequence:

- The pipeline must resolve raw stops into canonical cities.
- Station-level data is retained as supporting data for later features, but
  stations are not the canonical planning unit.
- The frontend should route on a derived city graph, not directly on raw GTFS
  stops.

### 4. Stable canonical IDs everywhere

Names change; source-specific identifiers differ; URLs must remain durable.

Consequence:

- Every city and station gets a stable Aetrain ID.
- URL state, routing graph edges, and enrichment joins all use canonical IDs.

### 5. No decorative cartography dependency

The product is about journey construction, not map ornament.

Consequence:

- No country borders in Stage 1.
- No dependency on external tile servers.
- Map layers should be limited to what improves planning: cities, connections,
  active route, reachable highlights, and labels.

### 6. Code-first normalization, tracked overrides only as a last resort

Normalization quality should come from deterministic code, not hidden manual
patching.

Consequence:

- We fix as much as possible through source adapters, normalization rules, and
  heuristics.
- Manual curation is allowed only when code-based resolution is not sufficient.
- Every manual override must be stored in a tracked registry with rationale and
  provenance.

### 7. Breadth follows quality, not the reverse

Adding more feeds before city identity and country inference are stable creates
more inconsistency than value.

Consequence:

- Data hardening takes priority over new-country onboarding until the current
  aggregate passes explicit quality gates.
- Registry authority, country inference, station-vs-city separation, and audit
  outputs are part of the core architecture, not cleanup afterthoughts.
- The working execution plan for this is tracked in
  `docs/data-hardening-roadmap.md`.

## Key Technical Decisions

## Decision 1: Separate client surfaces from the shared core and data pipeline

Use a dedicated offline pipeline for ingestion, normalization, enrichment, and
artifact generation, and keep each runtime client surface thin.

Chosen shape:

- `apps/web/`: browser surface
- `apps/ios/`: future native iOS surface
- `apps/android/`: future native Android surface
- `packages/rust/`: shared engine and pipeline crates
- `packages/ts/`: browser-only glue and bindings
- `tools/`: operator entry points and utilities

Rationale:

- Product requirements are static-hosting-friendly on the web.
- The hard problem is data preparation and route computation, not generic
  request/response serving.
- Performance-first architecture requires that the engine and data contracts
  outlive any single UI stack.

## Decision 2: Use Rust for the shared core, thin TypeScript on the web, and native mobile apps later

Rust is the primary implementation language for shared domain logic, routing,
normalization, dataset parsing, and build pipeline code. TypeScript is used
only for the browser shell, browser APIs, and renderer orchestration.

Planned client stack:

- Web: thin TypeScript shell around workers, wasm bindings, and a custom map
  renderer
- iOS: Swift native client over the Rust core
- Android: Kotlin native client over the Rust core

Rationale:

- Rust gives the best long-term combination of performance, portability, and
  logic reuse across all product surfaces.
- The browser cannot avoid JavaScript entirely, but JavaScript or TypeScript
  should not own the heavy business logic or the dense data model.
- A performance-first product should not force one shared UI framework across
  web, iOS, and Android.

Consequence:

- Shared business logic lives in Rust crates, not in web-only or mobile-only
  code.
- TypeScript remains a thin browser integration layer, not the product engine.
- Future Swift and Kotlin apps should bind to the Rust core instead of
  reimplementing routing or parsing.
- The URL state codec is not in Rust today. The live codec is the TypeScript
  module `apps/web/src/state/planner-url-state.ts`. Moving it into a shared
  Rust crate is an open option for when a second client needs it, not a
  current fact.
- Artifact schemas remain the contract between build-time and runtime.

## Decision 3: Treat generated artifacts as the public contract

The pipeline output is the product interface between build-time and runtime.

Stage 1 should emit artifacts in two layers:

- `data/build/stage1/<target>/canonical/` for rich traceable build outputs
- `data/build/stage1/<target>/runtime/web/` for the long-term compact browser runtime
- `data/build/stage1/<target>/runtime/web-debug/` for the current browser-facing
  debug projection

The web app may sync that runtime projection into `apps/web/public/data/production/`
for local development and deployment, but the authoritative build output still
lives under `data/build/`.

Stage 1 artifacts should be versioned and immutable, for example:

- `meta.json`
- `cities.json`
- `edges.json`
- `services.json` in canonical outputs
- `services.manifest.json` plus `services/chunk-*.json` in browser runtime
  outputs
- `edge-geometries.json`
- `route-geometries.json`
- `aliases.json`
- `stations.json`
- `station-mappings.json`
- `service-places.json`
- `registry-places.json`
- `attribution.json`

Stored under a versioned directory such as:

`apps/web/public/data/2026-05-xx/`

`meta.json` must include:

- dataset version
- source feed versions or fetch dates
- schema version
- generation timestamp
- attribution pointers

The important split is:

- Canonical artifacts can be rich, traceable, and station-aware.
- Runtime artifacts must be optimized for browser startup and route queries.

Canonical normalization should also emit explicit mapping audit artifacts so a
human can inspect how raw stop areas were resolved into canonical cities.

The browser hot path should eagerly load only:

- `meta.json`
- `cities.json`
- `edges.json`
- `edge-geometries.json` for the current debug-facing browser path

The browser should load these only when needed:

- `aliases.json` on first search interaction if it is large enough to matter
- `stations.json` only for future station-aware product surfaces
- `services.manifest.json` only from service-aware features; build audits
  consume the canonical `services.json` artifact
- `service-places.manifest.json` only for replacement-bus/service overlays
- `registry-places.manifest.json` only for broad municipality/search overlays
- `attribution.json` from an about/help surface, not as part of initial route rendering

Route geometry should be produced as a separate artifact, not embedded directly
into the logical edge table. The intended source order is:

- GTFS `shapes.txt` segment extraction when available
- official SNCF RFN geometry graph fallback when GTFS shapes are absent
- deterministic straight-line fallback when neither source can produce a path
- OSM-derived rail graph fallback as the next cross-country geometry layer

## Decision 4: The browser consumes a city graph, not raw GTFS

Stage 1 route planning in the browser should run on a derived city graph.

Pipeline-internal model:

- raw source stop
- canonical city
- supporting station data
- source-level connectivity

Browser-facing model:

- city
- city-to-city edge
- search alias
- enrichment metadata

Runtime graph representation should be compact and index-based:

- stable `city_id` strings for URLs and external references
- dense city indexes for in-memory routing
- adjacency offsets + targets + durations arrays for fast shortest-path setup
- country table indirection instead of repeated country names per city row
- scaled integer coordinates (`lat_e5` / `lon_e5`) instead of repeated floats in the wire format

That gives us two important properties at once:

- Stable public identifiers
- Fast browser parsing and low memory churn

Rationale:

- Smaller payload
- Cleaner URLs
- Cleaner UX
- Fewer operator-specific artifacts leaking into the product

Tradeoff:

- Detailed station selection is deferred until the product really needs it.
- Some raw source nuance is intentionally collapsed into city-level planning
  semantics.

Stage 1 edge semantics are intentionally narrow:

- An edge answers only: "is there a usable connection between these planning
  cities, and what is the fastest travel time we currently know?"
- Fare class, seat availability, booking rules, and itinerary preference are
  deferred to downstream booking surfaces and later product stages.

Service semantics live in a separate artifact:

- `services.json` stores aggregated GTFS service patterns, service IDs,
  active-date bounds, stop sequences, direct journey pairs, intermediate stops,
  route mode, and replacement-bus markers.
- Runtime exports expose the same service layer through `services.manifest.json`
  and `services/chunk-*.json`; this keeps each static file below host limits and
  lets the frontend load service data only when a feature needs it.
- Rail graph generation may use rail service patterns to derive adjacent
  planning edges, but replacement-bus patterns must not be silently mixed into
  `edges.json`.
- The build must audit rail service pairs against graph reachability. A
  non-adjacent direct commercial pair is valid when the graph can route through
  intermediate rail stops; a consecutive GTFS rail stop pair missing from the
  graph is a data-quality defect.

Place semantics are layered:

- `cities.json` remains the eager rail-planning node set. These are the places
  that can participate in graph routing and high-priority map rendering.
- `service-places.manifest.json` plus `service-places/chunk-*.json` exposes
  replacement-bus/service-only stops derived from GTFS service patterns. These
  records may link back to a rail city or station, but they do not create rail
  graph nodes.
- `registry-places.manifest.json` plus `registry-places/chunk-*.json` exposes
  authority-backed municipalities and broad place identities. Linked records can
  point back to rail cities; unlinked records are search/map context and should
  be fetched lazily by viewport, country, or search feature.
- Future tourism facts such as nature, history, museums, and scenic scores
  attach to registry places, then project into the rail-city layer only when a
  product feature needs that signal.

Browser integration rule:

- raw runtime artifacts enter through a dedicated data gateway
- planner queries enter through a dedicated engine gateway
- UI code should mutate trip state through a store or controller layer, not by
  talking to worker messages or artifact files directly
- the map renderer should consume planner state through a dedicated surface API
  (`apps/web/src/map/canvas-map-surface.ts`), not through per-city map objects
  embedded in UI code

That ports-and-adapters shape keeps the web shell replaceable and is the same
shape future native clients should follow over the shared Rust core.

Diagnostics rule:

- every client surface should emit verbose structured logs and performance
  timings across app boot, data loading, engine calls, state transitions, URL
  synchronization, and rendering
- diagnostics are a first-class product capability, not an afterthought
- future native iOS and Android clients should mirror the same observability
  discipline

## Decision 5: Keep a city-canonical model with retained station support data

The canonical model is:

### City

Fields:

- `city_id`
- `slug`
- `display_name`
- `country_code`
- `lat`
- `lon`
- `wikidata_qid`
- `population`
- `interest_score`
- `station_ids[]`
- `aliases[]`

### Station

Fields:

- `station_id`
- `city_id`
- `display_name`
- `lat`
- `lon`
- `uic_code` when available
- `source_refs[]`

### Edge

Fields:

- `from_city_id`
- `to_city_id`
- `duration_min`
- `service_class`
- `change_count_estimate`
- `source_confidence`
- `provenance`
- itinerary fields (all optional, see below): `night`, `direct`,
  `frequency_per_weekday`, `first_departure`, `last_departure`, `operators[]`

An edge is a hop: two consecutive mapped city stops of a GTFS trip. A trip
through several cities produces several edges, so leg-level questions ("how
many changes from Paris to Milan?") are answered by combining edges, not by
one edge.

#### Itinerary fields

Added by the edge-enrichment stage (`aetrain-normalize/src/edge_enrichment.rs`,
run after cross-source merge in `build_pipeline_target`). Every field has a
serde default, so datasets written before them still load, and empty values
are not serialized.

| Field | Rule |
| --- | --- |
| `service_class` | `high_speed`, `intercity`, `inter_regional`, `regional`, `suburban`, `sleeper`, `ferry`. GTFS `route_type` wins where it is specific (101/102/114 and so on, sleeper 105). Name heuristics (ordered regexes in `data/manifests/edge-service-rules.toml`) apply only to the generic types (2, 3 and unknown). Unknown stays `regional`, the value used before classification existed. Taken from the fastest serving pattern; ties go to the higher class, then to more weekday departures. |
| `night` | Brand list (Nightjet, Intercités de nuit, ...) in the rules file, or a time rule (departs 20:00-02:00 and rides over 300 minutes), or `sleeper` class. |
| `direct` | `true` when a service pattern or GTFS trip provenance serves the pair. Otherwise a bounded transfer search runs (RAPTOR-style rounds, per-city minimum change time from `[transfer]` in the rules file, at most `max_changes` changes, 48 h window, boarding budget). `null` when nothing is found: unknown is never reported as "not direct". |
| `change_count_estimate` | `0` for direct edges, otherwise the fewest changes the bounded search finds (a proxy for the fastest journey, not a guarantee). `null` when unknown. |
| `frequency_per_weekday` | Departures of the serving patterns on a representative Wednesday: the Wednesday nearest the midpoint of the feed's service window, active services from `calendar.txt` plus `calendar_dates.txt` exceptions. `null` without schedule data. |
| `first_departure`, `last_departure` | Local `HH:MM` of the earliest and latest of those departures, offset to the edge's own stop and shown modulo 24 h. |
| `operators` | Agency names, deduplicated, ordered by trip share. A per-source default (`[[source_operators]]`) fills in when a feed has no agency names. |

#### Compact boot payload and lazy side artifact

`edges.json` is on the boot path, so it keeps only the cheap fields
(`service_class`, `change_count_estimate`, `night`, `direct`). The verbose
ones move to artifacts that the web app fetches lazily the first time a trip
has two stops:

- `edge-details.json`: per directed pair `frequency_per_weekday`,
  `first_departure`, `last_departure`, `operators[]` (each with an optional
  `booking_provider` id) and `lines[]`, indices into a shared line table.
  `lines` lets the browser count a multi-hop leg's changes (greedy minimal
  line cover); a hop without line data makes the leg's changes "unknown".
- `booking-providers.json`: the providers from
  `data/manifests/booking-providers.toml` (id, name, homepage, `prefill`,
  optional `url_template`). Match regexes stay build-side.

`aetrain-pipeline enrich-edges [--data-dir DIR]` re-runs the enrichment over an
already exported directory (`edges.json` plus `services/`) and rewrites
`edges.json` compactly and the two side artifacts.

#### Booking links

Booking URLs come only from the curated table in `data/manifests/`. A
template is accepted only for a documented prefill pattern (https, placeholders
`{from} {to} {date} {time}`, values percent-encoded). If a placeholder has no
value the operator homepage is used; parameters are never invented. All
shipped providers are homepage links (`prefill = false`). The web app renders
the link with `target="_blank" rel="noopener noreferrer"`.

#### Routing with changes

The planner takes an optional transfer penalty (minutes per change, default 0):
`cost = minutes + penalty * changes`, where `changes` is the sum of the path
edges' `change_count_estimate` (unknown counts as 0). `time` stays pure travel
minutes; `cost`, `changes` and per-leg `legChanges` are added to route results.
Rust (`aetrain-routing`, exposed through wasm as `setTransferPenalty`) and the
TypeScript fallback (`planner-core.ts`) share the same semantics and the same
test graph. The penalty is per edge, so it prices hop-level changes only;
changes between hops of one route are not priced (line-aware routing is future
work). The web app keeps the penalty at 0 and does not put it in the URL.

Important rule:

`city_id` is an Aetrain identifier, not a GTFS identifier and not a Wikidata
identifier.

ID format (minted in `packages/rust/aetrain-normalize/src/sncf.rs`):

- French cities with an INSEE code: `<slug>-fr-<insee>`
- All other cities: `<slug>-<country>-<stable hash>` (French cities without an
  INSEE code use `zz` as the country part), where the hash comes from
  `packages/rust/aetrain-normalize/src/stable_id.rs` (explicit SipHash-1-3, so
  IDs do not change with the Rust toolchain). Normalization rejects collisions.
- Example from the production dataset: `a-coruna-es-ded13bdd`

The `<country>` part is the city's geometric country, not the feed's. A feed
routinely references stops across a border (Prague in a German feed), so the
aggregate step assigns each city's `country_code` by point-in-polygon against
the vendored Natural Earth boundaries (`data/reference/europe-countries.geojson`,
`packages/rust/aetrain-normalize/src/country.rs`). Points within 2 km of a
polygon but inside none snap to the nearest one; points with no country
(open sea) keep the feed value and are reported as unresolved. Correcting a
country swaps the `<country>` segment of the ID and keeps the suffix
(`praha-de-979d6318` becomes `praha-cz-979d6318`).

Because IDs are persisted in shared URLs, every ID change is published in
`city-id-redirects.json` (old ID -> current ID), computed against the previous
production `cities.json` (`--previous-runtime`). The web app loads it as an
optional artifact (`apps/web/src/data/city-id-redirects.ts`) and
`resolvePlannerUrlTrip` follows it, so old `#v2;t=...` links keep resolving.
Datasets without the artifact load exactly as before.

`population`, `interest_score`, `wikidata_qid` and `aliases` are enrichment,
never identity. They come from the cached Wikidata snapshot
(`data/manifests/README.md`, "City enrichment"): QID, multilingual labels and
aliases (so "Vienna" finds Wien), latest population, and a deterministic
`interest_score` (1-10) blended from sitelinks, population, station count and
rail degree. `display_name` is never changed by enrichment.

URL and routing use these IDs throughout. The routing planner
(`packages/rust/aetrain-routing/src/planner.rs`) is keyed by `city_id`, and
`PlannerGraph::new` rejects duplicate or empty IDs and non-finite coordinates.

URL trip encoding:

- v2 (current, always written): `t=` is a comma list of canonical `city_id`s.
- v1 (legacy, read-only): `t=` is a comma list of display names. On read,
  `resolvePlannerUrlTrip` in `apps/web/src/state/planner-url-state.ts` maps
  each name to an ID: first an exact unique display name, then a
  `Name [city-id]` form, then an unambiguous base name. Ambiguous or unknown
  names are dropped, never guessed. The migration is logged, and the hash is
  rewritten as v2 after hydration.
- Editing the hash in an open tab fires `hashchange`, which rehydrates state.

Important consequence:

- The route engine, URL state, and most product APIs are city-based.
- Station data is retained for future capability, but it does not define the
  user-facing planning model.
- The canonical model is not shipped directly to the browser; the browser gets
  a runtime projection tuned for map rendering, search, and shortest-path
  queries.

## Decision 6: Normalize by adapter, then resolve to canonical entities

The pipeline should not pretend all GTFS feeds are uniform. It should use
source adapters with a common output shape.

Each adapter is responsible for:

- feed download and verification
- operator-specific route filtering
- route type interpretation
- station extraction
- edge extraction
- source metadata capture

Then a shared normalization layer resolves:

- station grouping
- city assignment
- cross-source duplicates
- alias generation
- cross-border edge stitching

This avoids hard-coding country-specific logic into the generic pipeline.

Stage 1 feed scope is broad by default:

- ingest every feed we can normalize with acceptable confidence
- include intercity rail, regional rail, and ferry
- exclude non-rail urban transit unless a later rule explicitly requires it

## Decision 7: Use UIC first, geocluster second, curated overrides last

Canonical station and city resolution should follow this priority:

1. UIC or other strong rail identifier
2. Trusted source-specific station identifiers
3. Geographic clustering with conservative thresholds
4. Curated overrides checked into the repo with explicit metadata

Rationale:

- GTFS names are operational, not product-safe.
- Pure fuzzy matching is too fragile for a core graph.

Curated overrides are not forbidden, but they are the exception path. Every
override must record:

- why code-based normalization failed
- what source entities are being overridden
- who added the override
- when it was added
- a link to a tracking issue or note

## Decision 8: Wikidata is build-time only

The frontend must not call Wikidata directly.

The pipeline consumes a cached Wikidata snapshot of European settlements with a
railway station (`wikidata-settlements` source, `adapter = "wikidata_sparql"`).
It is fetched per country with paged, rate-limited SPARQL queries, cached under
`cache/raw/`, and pinned in `sources.lock.toml` like every other source, so
enrichment never touches the network during a build.

Wikidata enrichment is an offline step that produces cached, versioned fields
for the app dataset.

Stage 1 should store at least:

- `wikidata_qid`
- population
- labels/descriptions when helpful
- optional source URLs for auditability

Rationale:

- Better reliability
- Faster app startup
- Respectful access patterns
- Deterministic builds

Operational rule:

- Use dumps or narrowly scoped APIs/queries during the pipeline.
- Never depend on WDQS for bulk client-facing runtime access.

## Decision 9: URL state lives in the hash fragment, is versioned, and stays readable

Journey state should be encoded in `location.hash`, not in server-resolved
paths.

Recommended Stage 1 shape:

`#v2;t=paris-fr,lyon-fr,milano-it;fi=5;fp=100;ll=0-240`

This is the format the web app writes today (IDs shown are illustrative;
real IDs carry a hash suffix for non-French cities, see Decision 5).

Meaning:

- `v2`: URL schema version (`v1` is still read and migrated; see Decision 5)
- `t`: ordered trip city IDs
- `fi`: minimum interest
- `fp`: minimum population threshold
- `fpm=1`: population threshold was set manually (omitted in auto mode)
- `ll`: leg duration min-max in minutes
- `ui.q`: search text (omitted when empty)
- `ui.map`: map view as `zoom/lat/lon` (omitted when not set)

Not implemented yet: a round-trip flag (`rt`) and other `ui.*` keys (sidebar,
panel) that an earlier draft of this format proposed.

Rules:

- Use canonical IDs, never labels
- Keep it readable even if the URL becomes long
- Include all journey-defining parameters explicitly
- Do not compress by default
- Parse failures must degrade gracefully to an empty journey

Rationale:

- Portable links
- Easy debugging
- No backend dependency
- Easier backwards compatibility than opaque blobs
- Better inspectability across app surfaces and developer tooling

## Decision 10: The URL is authoritative, local storage is not

If local storage exists at all, it is only for convenience such as restoring a
draft after accidental reload.

Rules:

- Sharing always uses the URL
- Opening a URL always wins over local storage
- The app must be correct with local storage disabled

## Decision 11: Route computation moves off the main thread

The route engine should live in a Web Worker once the graph is no longer tiny.

Stage 1 browser routing responsibilities:

- shortest path between selected cities
- reachability from last stop
- candidate suggestion scoring

Implementation direction:

- adjacency lists
- Dijkstra for shortest path
- Dijkstra-all for reachability
- typed arrays or compact arrays in memory after load

Rationale:

- Keeps the interface responsive
- Prevents filter and route recomputation from blocking interaction

## Decision 12: Dense network layers render on canvas, not per-node SVG

The web map is a canvas renderer. Leaflet is no longer used, and the prototype
assumptions it carried are gone. The implementation lives in
`apps/web/src/map/canvas-map-surface.ts`, with the drawing modules
(`surface-draw-network.ts`, `surface-draw-cities.ts`, `surface-draw-utils.ts`)
alongside it.

Current split:

- Canvas: network edges, city dots, route lines, and labels
- HTML: the hover tooltip (`surface-tooltip.ts`, `surface-tooltip-html.ts`)

Rationale:

- Better performance at larger graph sizes
- Keeps the no-tiles, no-borders approach
- Preserves the existing geographic interaction model

## Decision 13: Search is prebuilt offline

Autocomplete should not scan raw display labels at runtime.

The pipeline should build an alias/search index containing:

- canonical name
- aliases
- ASCII-folded aliases
- common spelling variants
- country hints where useful

The browser then loads a ready-to-use search structure keyed to `city_id`.

Both engines (TypeScript `searchCities` in `planner-core.ts`, Rust
`PlannerGraph::search_cities`) match diacritic-folded names and aliases and rank
identically: exact name/alias, then name/alias prefix, then any substring
(country or combined text), each tier ordered by interest, population, name,
id. Aliases ride along in the search index (`aliasesNormalized`) and in
`PlannerNode.aliases` for the wasm engine.

## Decision 14: Attribution is a first-class artifact

Because the product blends GTFS feeds, Wikidata, and supplementary sources,
source attribution must be generated, not remembered manually.

Stage 1 should emit an attribution artifact with:

- source name
- source URL
- license
- retrieval date
- notes or caveats

This keeps legal and operational provenance attached to the dataset build.

Current implementation: the web app's attribution dialog
(`apps/web/src/ui/attribution/`) is generated by
`apps/web/scripts/gen-attribution.mjs` (`npm run gen:attribution`) from the
source manifests in `data/manifests/*.toml`. Do not edit the generated
`sources.ts` by hand.

## Decision 15: The repository is structured for multiple apps from the start

The repo should assume more than one client surface even if Stage 1 only ships
the web app.

Rationale:

- Shared logic is a strategic asset.
- We want future iOS, Android, ChatGPT, CLI, or server surfaces to reuse core
  logic instead of cloning it.
- Performance-first architecture requires native-capable boundaries from the
  beginning, not a late rewrite away from a web-only structure.

## Stage 1 Runtime Architecture

At runtime, the system should look like this:

1. Load static app shell
2. Load current dataset metadata
3. Load city graph and search index
4. Parse URL state
5. Initialize worker with graph
6. Render map and trip state
7. Recompute route/reachability when URL state changes
8. Write canonical state back to the URL

No server round-trip is required for the core experience.

## Stage 1 Repository Shape

Current layout (as of the `audit-fixes` branch):

```text
aetrain/
├── ARCHITECTURE.md
├── apps/
│   ├── android/          # placeholder: README and empty module folders only
│   ├── ios/              # placeholder: README and empty module folders only
│   ├── chatgpt/          # placeholder: README only, optional until needed
│   └── web/
│       ├── src/
│       │   ├── app-shell/
│       │   ├── data/
│       │   ├── engine/
│       │   ├── map/          # canvas map surface (canvas-map-surface.ts)
│       │   ├── state/        # planner store and v1/v2 URL codec (TypeScript)
│       │   ├── types/
│       │   ├── ui/           # components, shell, runtime, attribution dialog
│       │   └── workers/
│       ├── scripts/      # build-time helpers, e.g. gen-attribution.mjs
│       ├── e2e/          # Playwright specs and visual-regression snapshots
│       ├── eslint-rules/ # local lint rules (no-html-injection)
│       ├── public/
│       │   ├── _headers  # CSP and security headers (Cloudflare Pages)
│       │   └── data/production/
│       └── index.html
├── packages/
│   ├── rust/
│   │   ├── aetrain-domain/       # canonical city, station, edge model
│   │   ├── aetrain-routing/      # id-keyed PlannerGraph (planner.rs)
│   │   ├── aetrain-routing-wasm/ # wasm-bindgen wrapper around aetrain-routing
│   │   ├── aetrain-normalize/    # normalization; pipeline/ has 29 modules,
│   │   │                         # stable_id.rs, geo.rs, manifest.rs
│   │   ├── aetrain-dataset/      # build bundles and runtime artifact contracts
│   │   ├── aetrain-pipeline/     # CLI entry points for the stages
│   │   └── aetrain-registry/     # city and station registry, identity, audit
│   └── ts/
│       └── web-bindings/         # thin app-facing wrappers around wasm bindings
├── data/
│   ├── manifests/        # source manifests (*.toml)
│   ├── overrides/        # tracked manual overrides with rationale
│   ├── inventory/        # onboarding inventories
│   └── registry/         # registry fixtures, raw, state, overrides
├── docs/
│   ├── architecture/
│   └── bugs/
├── scripts/              # build-wasm.sh, build-for-pages.sh
└── tools/
    ├── pipeline/         # run-stage1.sh orchestration entry point
    └── docx_to_md.py
```

Notes:

- `packages/rust/` is the reusable core.
- `apps/web/` is the first shipped surface, not the architectural center.
- `apps/*` should stay thin and presentation-focused.
- `data/overrides/` is mandatory if manual curation exists at all.
- `tools/pipeline/` orchestrates builds, but the heavy logic should still live
  in the reusable Rust crates.
- The URL codec and planner store are TypeScript in `apps/web/src/state/`. The
  Rust crates do not contain a URL codec.
- Removed: the `aetrain-urlstate` and `aetrain-wikidata` crates, the
  `apps/web/src/legacy/` JS engine, and the `apps/web/prototype/` page. Wikidata
  identity and enrichment logic now lives in `aetrain-registry` and
  `aetrain-normalize`.

## Stage 1 Non-Goals

To keep the architecture honest, Stage 1 does not attempt to solve:

- Seat availability
- Booking transactions
- Live delays or disruptions
- Multi-user state synchronization
- Full station-by-station booking-grade itinerary detail
- Personalized recommendation models

If a Stage 1 feature requires any of those, it belongs in a later stage or
needs to be cut down.

## Immediate Build Order

Implement in this order:

1. Canonical entity schema
2. URL state schema
3. Source manifest format
4. One-country GTFS adapter end to end
5. Canonical city graph export
6. Browser app that loads dataset and rebuilds trip state from URL
7. Reachability and shortest-path worker
8. Wikidata enrichment and attribution export
9. Additional country adapters
10. Suggestion logic on top of the normalized graph

This ordering keeps the product honest: shareable journeys and canonical data
land before cosmetic features.

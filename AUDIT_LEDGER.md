# Aetrain audit ledger

Baseline `schiste/aetrain@60f2a74` (main). Each row runs A discovery and design, B tested gate, C remediation in 3–5 file commits, D checks and contract review. A checkmark means verified. Keep external URLs, schemas, dataset and worker formats, Rust/WASM bindings and published exports stable.

| Wave | Audit in execution order | Routing | A | B | C | D |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | 4 Dead code, exports and orphan artifacts | Green | ✓ | ✓ | ✓ | ✓ |
| 1 | 13 Bundle, dependencies and supply chain | Green | ✓ | ✓ | ✓ | ✓ |
| 2 | 11 Configuration and secret isolation | Green | ✓ | ✓ | ✓ | ✓ |
| 2 | 5 Type safety and input validation | Green | ✓ | ✓ | ✓ | ✓ |
| 2 | 12 Redundant defensive checks | Green | ✓ | ✓ | ✓ | ✓ |
| 2 | 14 Architectural boundaries | Red | ✓ | ✓ | ✓ | ✓ |
| 3 | 1 State machines | Red | ✓ | ✓ | ✓ | ✓ |
| 3 | 7 Error handling | Green | ✓ | ✓ | ✓ | ✓ |
| 3 | 8 Concurrency | Red | ✓ | ✓ | ✓ | ✓ |
| 3 | 9 Business rules and semantic drift | Red | ✓ | ✓ | ✓ | ✓ |
| 4 | 2 Resource cleanup | Yellow | ✓ | ✓ | ✓ | ✓ |
| 4 | 3 I/O dependencies | Yellow | ✓ | ✓ | ✓ | ✓ |
| 4 | 6 Payloads and projections | Green | ✓ | ✓ | ✓ | ✓ |
| 4 | 10 CPU and rendering | Yellow | ✓ | ✓ | ✓ | ✓ |
| 4 | 15 Cache isolation and freshness | Yellow | ✓ | ✓ | ✓ | ✓ |

Red audits require transition/interface design review before edits. Work one module at a time for yellow audits. After the audit sequence, verify the journey builder's usability, keyboard flow and responsive layouts.

## 4 · A · Reachability

- Root npm scripts delegate to the Vite app and Pages build. Cargo has nine crates. The runtime is a static site with browser-side routing and offline dataset tooling. Server routers, ORM models, DI and migrations do not apply.
- `apps/web/index.html:14,22` loads tokens and main. Follow `src/main.ts:3` through `src/app-shell/bootstrap-web-app.ts:26–31` to service worker registration and the shell. Include production, Europe preview, fixture modes, all three worker URLs, lazy debug HUD, borders, journey panel, rail atlas and preview infrastructure.
- Preserve custom element registration side effects, generated attribution, runtime dataset paths, test fixtures and the two export paths at `packages/ts/web-bindings/package.json:7–10`. No app index barrels. Keep operator scripts including the documented compatibility shim at `scripts/docx_to_md.py:11`.
- Both web tsconfigs already check unused locals and parameters. CI runs Clippy with warnings denied, cargo test, dataset gate tests, web typecheck, Node tests, Vite builds and Playwright. ESLint exists locally. No CI export graph or CSS reachability check.

| Location at baseline | Evidence and risk | Proposed action |
| --- | --- | --- |
| CONTRIBUTING.md:17–22, apps/web/README.md:54–67 | Setup points to a removed prototype, giving contributors a 404. | Document the working Vite setup and preserve historical notes. |
| apps/web/package.json:15 | Test command includes an empty src/**/*.test.js glob. No tracked JS tests there. | Remove obsolete glob after confirming test discovery. |
| packages/rust/aetrain-normalize/src/ikidata_snapshot.rs:1 (empty) | No module declaration. Typo beside the active wikidata_snapshot.rs at src/lib.rs:17,65. | Remove empty file. |
| packages/rust/aetrain-normalize/src/rail_geometry.rs:749 | No direct callers, but public method on a type exposed via sncf.rs:920. | Hold for compatibility. Preserve re-exported registry and normalize APIs. |
| apps/web/src/data/runtime-data.ts:274,355 | No consumer for bulk geometry and service-pattern loaders. Duplicated worker and fallback paths can drift. | Remove client-only chains at 413,441,569,674. Preserve worker protocol and active tile and place loaders. |
| apps/web/src/data/itinerary.ts:39 and types/planner-dataset.ts:196,205 | Unused service class predicate and attached list can drift from labels. | Drop unused cluster without altering service class fields. |
| apps/web/src/map/surface-tooltip.ts:52,82,116 | Unused placement helper duplicates two implementations. | Reuse locally. Keep separate station clamping. |
| apps/web/src/ui/tokens.css:20,749,787–817 and src/journey/launch.css:68,72 | Unread --ae-accent-deep and apparently redundant declarations risk cascade drift. | Remove confirmed dead declarations after checking specificity. |
| apps/web/public/README.md:1 via vite.config.ts:27 | Static build includes operator notes. | Retain path pending public URL review. |

Rust roots include aetrain-pipeline/src/main.rs:17, aetrain-cif/src/main.rs:12, aetrain-netex/src/bin/netex_to_gtfs.rs:7, six examples, tests and aetrain-routing-wasm/src/lib.rs:20,92,97. Of 117 non-test web TypeScript files, 115 are linked from the app. Preserve ambient global.d.ts and planner-core.test.ts:9 parity fixture. All three stylesheets, six keyframes, 261 atlas files and 280 regional files have consumers or manifest references. Preserve dynamic engine and drag classes, search IDs, perf/debug flags and registration side effects. No confirmed stale rollouts, unrouted pages or commented implementation blocks.

### Graph-verified candidates

Paths are relative to apps/web/src. Knip found 54 value exports and 43 type exports in 35 files with no importing consumer. Same-name definitions in different files masked several duplicates in the initial text scan. Unused exports make internal helpers look like supported APIs. Remove unused definitions and redundant re-exports, otherwise keep the implementation local. Preserve registered components and worker formats.

- `data/boot-artifact.ts` BOOT_ARTIFACT_VERSION:65
- `data/dataset-location.ts` DEFAULT_DEV_DATA_BASE_URL:34, POINTER_PATH:35
- `data/edge-geometry-artifacts.ts` selectVisibleChunks:94, EdgeGeometryManifestChunk:20, EdgeGeometryChunkPayload:34
- `data/geometry-streamer.ts` DEFAULT_TILE_CACHE_POINTS:77, LOW_MEMORY_TILE_CACHE_POINTS:78, DEFAULT_TILE_CONCURRENCY:91, GeometryStreamerStats:65
- `data/geometry-tiles.ts` assertTileManifest:71, bboxesIntersect:106
- `data/itinerary.ts` isKnownServiceClass:39, LegBooking:218
- `data/route-keys.ts` ROUTE_KEY_SEPARATOR:6
- `data/runtime-data.ts` loadServicePatterns:274, loadEdgeGeometries:355, LoadServicePatternsResult:264, LoadServicePatternsOptions:269, LoadEdgeGeometriesResult:340, LoadEdgeGeometriesOptions:374
- `data/runtime-place-artifacts.ts` selectPendingPlaceChunks:129, chunkPayloadToPlaces:216, RuntimePlaceManifestChunk:45
- `data/service-pattern-artifacts.ts` selectPendingServiceChunks:91, RawServicePatternMode:3, RawServicePatternStop:5, ServicePatternManifestChunk:47
- `engine/planner-core.ts` escapeHtml:72, formatPopulation:96, buildPlannerGraph:118, deriveTripPlan:238
- `engine/planner-protocol.ts` PlannerWorkerRequest:15
- `journey/route.ts` total:116
- `journey/timetable.ts` Stop:1
- `map/canvas-map-surface.ts` MapViewportBounds:17
- `map/landmass-model.ts` LandmassRing:3
- `map/render-model.ts` smoothstep:196, AutoPopThresholdFn:207
- `map/surface-camera.ts` effectiveMinZoom:24
- `map/surface-draw-cities.ts` drawStations:27, drawKeyboardFocusRing:53, drawMarker:77
- `map/surface-flush.ts` isHotRenderReason:19, emitRenderDiagnostics:131
- `map/surface-input.ts` handleWindowResize:15, onWheel:24, onPointerDown:51, onPointerMove:78, onPointerUp:128, onPointerCancel:192, onPointerLeave:196, finishPointerInteraction:215, onKeyDown:237
- `map/surface-labels.ts` ensureLabelPool:102
- `map/surface-places.ts` buildLoadedEdgeSegmentGrid:159, recomputeRevealedServicePlaces:193
- `map/surface-render-plan.ts` syncSurfaceFrame:105, buildRenderPlan:150, markerRadius:347, markerColor:353, markerStyle:360, routeIntermediateCitySet:386
- `map/surface-tooltip.ts` showTooltipAt:116
- `state/planner-store.ts` PlannerStateListener:68, PlannerStatusListener:69
- `state/planner-url-state.ts` normalizeDays:309, PlannerUrlVersion:26
- `types/planner-dataset.ts` PlannerDataSourceId:9, RawCityRailTerminalAnchor:146, RawCityRailProfile:155, EdgeServiceClass:205, RawStation:248, RawServicePatternMode:290, RawServicePatternStop:292, RawServicePattern:306, RawServicePatternArtifact:326, RawRuntimePlaceRole:331, RawRuntimePlace:333, RawRuntimePlaceLayerArtifact:350
- `types/planner-engine.ts` GeoPoint:194, PlannerArtifacts:195, PlannerCity:196, PlannerRouteData:197, SearchIndexEntry:198
- `ui/attribution/ae-attribution.ts` SOURCE_REPO_URL:14, APP_LICENCE_URL:15
- `ui/components/ae-undo-toast.ts` UNDO_TOAST_EVENT:16, UNDO_TOAST_WINDOW_MS:17, UndoToastEventDetail:19
- `ui/components/leg-card.ts` LegChipKind:11, LegChip:13, LegBookLink:20
- `ui/components/search-blur-guard.ts` BLUR_CLOSE_DELAY_MS:32
- `ui/runtime/component.ts` ComponentLifecycle:13
- `ui/runtime/context.ts` useAppContext:116, VisibilityStats:28

## 4 · B · Gate evidence

Knip follows TS imports, Worker URLs, dynamic modules and test entries. Explicit config roots avoid executing the Vite, Playwright and ESLint plugins during scanning. The separate PostCSS check parses selectors and variable references, compares class and ID tokens with runtime sources, and checks for undeclared Rust module files. It caught the unread accent and typo file on the original tree. This conservative token check can miss coincidental names. Compiler unused checks remain enabled. The two commands are timed separately.

## 4 · C · Changes

- Removed two unreachable bulk client entry points and their private implementation chains. Kept all 18 surviving function bodies in runtime-data.ts unchanged, including the place loader fallback and streamed geometry fetches. Worker handlers are intact.
- Deleted unused helpers, type declarations and redundant type re-exports. Kept locally referenced helpers as private functions and types. City and segment hover now share the identical positioning logic. Station clamping is unchanged.
- Removed the empty typo file, unread color and redundant responsive styles. Kept the sheet wordmark styling, data assets and public URLs. Replaced the obsolete prototype instructions in all three setup guides.
- Re-ran against temporary unreferenced TS and CSS files. Both failed as intended, including the unused class and stylesheet checks. Removed the probes. The clean source passed.

## 4 · D · Verification and review

- Rust 1.92 workspace tests passed (507), as did formatting, 4 Python tests, Node dataset gate checks, both TypeScript projects, ESLint, 45 web test files and production and fixture builds. The first typecheck ran before the generated WASM package existed. Rechecked after generation. GitHub's optimizer archive download failed, so the optimized build used the same Binaryen 117 version from npm in a temporary directory.
- Clean gate measurements on this runner were 1.34 s for Knip and 0.36 s for the CSS and module check. Knip exceeded 2 s while multiple Rust compiles saturated the CPU. These timings are measurements, not fixed limits.
- Reviewed the diff for public contracts, concurrency and error handling. No URL, exported binding, field or wire changes. The deleted fallback and error handlers belonged exclusively to unreachable paths. No new asynchronous writes. Both direct tooltip placement calls preserve the previous arithmetic.
- Clippy passed with warnings denied. Playwright passed 66 smoke and 5 visual checks across desktop and mobile, with 15 project-specific or preview-dependent cases skipped. No baseline images changed.

## 13 · A · Dependencies and delivery

| Location | Evidence and risk | Proposed action |
| --- | --- | --- |
| apps/web/src/data/detailed-borders.ts:3–13, src/ui/shell/ae-app.ts:181–185 | The production map waits for 666.51 kB of JS (210.94 kB gzip) wrapping raw GeoJSON. The fixture uses a different module. | Encode ring deltas at build time and verify all 41,907 points round-trip exactly. Preserve the reference file and map record shape. |
| .github/workflows/ci.yml:128–153 | The 80 KiB check runs only after fixture output replaces production and counts only index JS. | Check both builds, preload dependencies, map data, panel, worker and WASM gzip sizes. |
| apps/web/scripts/frame-pacing.mjs:3 | Uses a transitive Playwright import. | Use the installed @playwright/test export. |
| apps/web/src/ui/tokens.css:1–5 | Knip misses scoped CSS package imports and reports both font families as unused. | Include stylesheet dependencies in the graph and enforce dependency and import restrictions. |

Web has zero production npm dependencies. No heavy runtime SDK or listed native-replaceable package imports were found in workspace manifests. Preserve Rust binary and security dependencies. The journey panel (src/ui/components/ae-journey.ts:52), guide data (src/journey/panel.ts:8,50) and perf HUD are already deferred. Leave external dataset formats and service worker URLs unchanged.

## 13 · B · Gate evidence

Size Limit rejected the production border chunk at 210.87 kB gzip in 0.21 s. Kept the documented 80 KiB entry and 250 KiB WASM limits. Set initial limits of 130 KiB for losslessly packed borders and 32 KiB each for workers combined and the lazy journey panel. Knip found the transitive Playwright import in 1.18 s with CSS imports included. ESLint rejected a synthetic moment import.

## 13 · C and D · Changes and verification

- Added lossless delta encoding to the private Vite border module, changed the profiling script to the declared Playwright entry, and enabled lint, dependency and production and fixture size gates. No production npm dependencies added.
- Both typechecks, lint, Knip, reachability, 46 Node test files and both builds passed. Exact equality checked across 56 countries, 594 rings and 41,907 points. Unsupported shapes and precision loss fail the build. No new runtime requests or changes to the external GeoJSON, routing or fallback paths.
- Production border chunk dropped from 210.87 to 106.20 kB gzip (49.6%). Initial JS measured 72.98 kB production and 71.17 kB fixture. Routing WASM measured 143.56 kB. Chromium loaded the production map and returned Paris results using the local snapshot. The first mocked pointer did not load. The rerun intercepted all pointer requests, blocked service workers and mocked optional remote files as missing. Live R2 was not tested.

## 11 · A · Configuration and secrets

| Baseline location | Evidence and risk | Proposed action |
| --- | --- | --- |
| apps/web/src/data/runtime-data.ts:51,148,598 and journey/travel.ts:189 | Different access paths for the data root, entire env potentially materialized by a cast. | Restrict Vite public names to the data root, validate URL at startup, share one value. |
| src/engine/planner-client.ts:146, data/boot-loader.ts:42,44, workers/journey.worker.ts:17, map/geometry-streaming.ts:109, ui/shell/ae-app.ts:176–317, ui/attribution/ae-attribution.ts:100,106, app-shell/service-worker.ts:124 | Scattered mode checks. Vite PROD and MODE differ for fixture builds. | Keep separate production data, preview and optimized build flags in env.ts. |
| apps/web/src/app-shell/diagnostics.ts:107,259,303 | Raw query, hash and trip details enter the buffer or console via state/planner-url-state.ts:392,399,437, state/planner-store.ts:264,310,333,502 and workers/planner.worker.ts:246. | Sanitize direct and relayed payloads before emission. Test credentials, travel details and cycles. |
| packages/rust/aetrain-normalize/src/sncf.rs:2998,3030 | Per-feed calendar budget accepts invalid input by silently reverting to default. | Parse once in configuration and reject invalid overrides. Preserve zero. |
| packages/rust/aetrain-normalize/src/credentials.rs:192 and fetch.rs:282 | Derived Debug can expose credential-bearing URLs. | Restrict debug output and test with synthetic credentials. |
| scripts/build-for-pages.sh:40 and scripts/publish-dataset.mjs:178 | Echoes configured URL and arbitrary CLI stderr. | Log safe progress, object and failure context only. |
| apps/web/scripts/frame-pacing.mjs:6 | HEADED=false enables headed mode. | Parse explicit truth values at CLI startup. |

Startup config, test harnesses, operator CLI inputs, public attribution/booking links and UPDATE_GOLDEN are distinct from application service reads. No server API or authentication tier. Existing Rust credentials boundary keeps file values private. Redacted Gitleaks discovery found 99 false positives in generated regional station arrays (names containing api/key), plus the journey storage key constant. No confirmed credential found.

## 11 · B · Gate evidence

- The source check reported nine browser files and one Rust service in 0.13 s. ESLint rejected a synthetic direct read. Vite rejected an unexpected public variable. The build scan rejected a temporary marker. Scans report paths and line numbers without printing values.
- Pinned Gitleaks 8.28.0 with SHA-256 verification. Restrict false-positive exceptions to the specific local storage value or regional station pair format. A generated fake API key under the regional path still failed. The clean source directory scan took 1.5 s. A separate local git scan over the shallow checkout took 6.31 s. CI scans checked-out files.
- Three new diagnostics tests failed before remediation, then passed.

## 11 · C · Changes

- Centralized Vite flags and restricted public configuration to the data URL. Added startup validation for URL schemes, credential-bearing URLs, public keys and profiler booleans. Kept mode-specific imports together because separating flags from dynamic imports caused Vite to emit both boundary datasets. The size gate caught this and both builds now emit only their intended dataset.
- Rust validates the process-only calendar budget once. An invalid override now fails fetch, run and build startup instead of defaulting. The default remains 50 million service days. Source access debug output and publication logs now omit secrets.
- Sanitized nested diagnostic payloads, errors, URL text, planner details and relays before buffering or logging. Kept request IDs, counts, timing and original error identity.

## 11 · D · Verification and review

Rust normalize passed 369 tests, six CLI configuration checks, workspace Clippy and formatting. Both TS projects, lint, Knip, 47 Node files, 71 Playwright tests (15 skips), fixture and production builds, budgets and source and dist checks passed. Production dist scan took 0.30 s. Reviewed the diff for public contracts, races and error paths. No worker message, URL or dataset changes. Publish failures retain the original cause without echoing stderr. No live publish performed.

## 5 · A · Type boundaries

Both TS projects are strict with unchecked index access enabled. Treat loaded JSON as unknown. Maintain current wire types. Exclude generated attribution, WASM bindings, true runtime shape guards and test fixtures from application boundary scanning.

| Location in apps/web/src | Risk | Proposed action |
| --- | --- | --- |
| data/runtime-data.ts:158, workers/planner.worker.ts:115, data/planner-snapshot.ts:16 | Blind snapshot decoding with unchecked IDs and indexes, typed array coercion. | Share one byte decoder and validate tuples, references and ranges before use. |
| data/regional.ts:13, data/boot-artifact.ts:85, data/geometry-tiles.ts:214 | Generic JSON claim, mismatched columns and indexes. | Validate regional data, narrow indexed columns. |
| workers/planner.worker.ts:103–245, workers/runtime-data.worker.ts:75, data/runtime-data.ts:351,424 | Worker messages use compile-time shapes only. | Narrow protocol and diagnostic envelopes. |
| journey/panel.ts:32, journey/catalog.ts:61, workers/journey.worker.ts:13 | Storage, guide and schedule data can enter domain code unchecked. | Parse before state assignment and validate timetable and guide records. |
| map/snapshot-stations.ts:18,23, map/geometry-streaming.ts:117–122, ui/shell/preview-infrastructure.ts:37, ui/shell/rail-atlas.ts:49,65,117 | Unknown station references, bounds, filenames and scale can reach rendering. | Validate asset records at ingress. |
| ui/components/ae-debug-toggles.ts:181, ae-journey.ts:42,88, ae-undo-toast.ts:67 | Event detail and target casts. | Narrow events before updating the UI. |

### Syntax inventory

Each entry is relative to apps/web/src. Non-null assertions can admit missing values, double casts escape checking and raw parsing propagates any. Narrow nullable locals, check index invariants and parse unknown at the boundary.
- `data/boot-artifact.ts` non-null 122, 126, 128, 129, 135, 143, 144, 151, 153
- `data/city-names.ts` non-null 16
- `data/geometry-streamer.ts` non-null 178
- `data/geometry-tiles.ts` non-null 85, 97, 214, 215, 216, 221, 222, 225, 226
- `data/planner-snapshot.ts` non-null 19, 31, 32, 33, 35, 45, 58, 59, 60, 61
- `data/rail-shape.ts` non-null 9, 10
- `data/runtime-data.ts` raw JSON 158 · double cast 351, 424
- `engine/planner-client.ts` non-null 158, 161, 162, 184, 386
- `engine/planner-hops.ts` non-null 78, 79, 85
- `engine/planner-wasm-adapter.ts` non-null 157, 170, 171
- `journey/controls.ts` non-null 43, 44
- `journey/panel.ts` raw JSON 32 · non-null 41, 105, 119, 189, 206, 316, 341, 357, 360, 383, 384, 438, 456, 550
- `journey/route.ts` non-null 29, 96, 97, 98, 99, 103, 104, 106, 108, 111, 117, 126, 128, 133, 147, 149, 150, 154
- `journey/timetable.ts` non-null 60, 71, 77, 78, 80, 82, 84, 89, 95, 109, 133, 136, 148
- `journey/travel.ts` non-null 10, 12, 13, 22, 35, 36, 54, 86, 98, 99, 115, 120, 121, 342, 343
- `map/geometry-streaming.ts` non-null 52, 64, 71
- `map/listener-registry.ts` double cast 44
- `map/snapshot-stations.ts` non-null 23
- `map/surface-animation.ts` non-null 67
- `map/surface-draw-network.ts` non-null 29, 351, 352, 356, 357, 376
- `map/surface-geometry.ts` non-null 76, 80, 88
- `map/surface-labels.ts` non-null 14
- `ui/components/ae-journey.ts` non-null 19, 21, 27, 49
- `ui/components/ae-trip-list.ts` non-null 211, 218
- `ui/runtime/component.ts` double cast 54
- `ui/runtime/html.ts` double cast 148
- `ui/runtime/signal.ts` double cast 55
- `ui/shell/ae-app.ts` non-null 480, 491, 561
- `ui/shell/rail-atlas.ts` double cast 49 · non-null 142, 245
- `workers/journey.worker.ts` non-null 69, 70, 71
- `workers/planner.worker.ts` raw JSON 115

Rust aetrain-normalize/src/pipeline/edge_stage.rs:86–100 treats missing service chunks as an empty list and can overwrite real edges. Use a typed required array. chunked_export.rs:52–56 preallocates an unchecked count and preview_tracks.rs:161 reads unchecked filenames. Validate paths and avoid trusting declared capacity. Existing Rust domain IDs have newtypes. The guide already filters rows and undo events already narrow fields. Preserve these guards.

## 5 · B · Gate evidence

The TypeScript AST check enumerated 172 non-null assertions, 7 double casts and 3 raw JSON parses in application code in 1.4 s. Existing strict compiler flags remain active. ESLint enforces explicit-any, comment suppression and non-null rules on production source. Rust tests reproduced capacity overflow, acceptance of an empty manifest object and a parent-directory path before remediation.

## 5 · C · Changes

- Added runtime parsing for planner snapshots and messages, timetable indexes and shards, saved journeys, map data, regional data and diagnostic relays. Kept raw JSON decoding behind an unknown-returning adapter. Branded cents distinguish money from unscaled prices. Existing Rust domain ID newtypes and string IDs on the wire remain intact.
- Narrowed optional selections and event targets and checked required table indexes. Kept placeholder geometries for legacy tiles after a compatibility test caught the stricter interpretation. The application gate reports zero findings (1.24 s). Test-only assertions and Node build-tool adapters are outside this gate.
- Rust reads typed manifests, checks chunk counts, bounds paths to the dataset and avoids reserving capacity from unverified counts. Assumes stable local files during CLI reads. No changes to data formats.

## 5 · D · Verification and review

- 511 Rust tests, workspace Clippy and formatting passed. Verified 30,033 nodes, 100,808 edges, 239 timetable shards, 228 atlas tiles, 27,275 atlas stations, 643 overview tiles and 17,988 snapshot stations. Station parser verification used a mock city table. The production smoke check used a mocked pointer to the checked-in snapshot.
- Reviewed worker request IDs, transfer buffers, rollback on rejected input, indexed routing, public data shape and CLI write ordering. No published exports, routes or wire formats changed. Malformed sources fail at the relevant adapter. Existing optional data fallbacks remain.
- Both TypeScript projects, ESLint, fast source gates, 51 web test files, both builds, gzip checks and 71 Playwright tests passed with 15 project-specific skips.

## 12 · A · Redundant checks

The type-aware scan found 63 candidates under `apps/web/src`. Below, paths are relative to that directory.

- `app-shell/diagnostics.ts:328,379` Runtime availability, mutation or cancellation can differ from static narrowing. Model optional capabilities or re-read state at use time.
- `config/env.ts:3,4,5,6` Runtime availability, mutation or cancellation can differ from static narrowing. Model optional capabilities or re-read state at use time.
- `data/edge-geometry-artifacts.ts:212` Some input checks occur after typing. Distinguish untrusted ingress from validated values so malformed data still fails and required fields need no fallback.
- `data/geometry-tiles.ts:74` Some input checks occur after typing. Distinguish untrusted ingress from validated values so malformed data still fails and required fields need no fallback.
- `data/itinerary.ts:208` Runtime availability, mutation or cancellation can differ from static narrowing. Model optional capabilities or re-read state at use time.
- `data/planner-snapshot.ts:41` Some input checks occur after typing. Distinguish untrusted ingress from validated values so malformed data still fails and required fields need no fallback.
- `data/production-adapter.ts:69,92` Some input checks occur after typing. Distinguish untrusted ingress from validated values so malformed data still fails and required fields need no fallback.
- `data/runtime-data.ts:331,347,348,407` Some input checks occur after typing. Distinguish untrusted ingress from validated values so malformed data still fails and required fields need no fallback.
- `data/service-pattern-artifacts.ts:186` Some input checks occur after typing. Distinguish untrusted ingress from validated values so malformed data still fails and required fields need no fallback.
- `engine/planner-client.ts:278,349,370,371,372,373,410,423` Some input checks occur after typing. Distinguish untrusted ingress from validated values so malformed data still fails and required fields need no fallback.
- `engine/planner-core.ts:147` Redundant fallback on a required field can conceal incorrect internal state. Use the validated value.
- `engine/planner-wasm-adapter.ts:600` Redundant fallback on a required field can conceal incorrect internal state. Use the validated value.
- `map/geometry-streaming.ts:109` Runtime availability, mutation or cancellation can differ from static narrowing. Model optional capabilities or re-read state at use time.
- `map/landmass-model.ts:18,23` Redundant fallback on a required field can conceal incorrect internal state. Use the validated value.
- `map/surface-animation.ts:21` Runtime availability, mutation or cancellation can differ from static narrowing. Model optional capabilities or re-read state at use time.
- `map/surface-context.ts:235` Redundant fallback on a required field can conceal incorrect internal state. Use the validated value.
- `map/surface-draw-utils.ts:84` Redundant fallback on a required field can conceal incorrect internal state. Use the validated value.
- `state/planner-store.ts:229,393,394,605` Redundant fallback on a required field can conceal incorrect internal state. Use the validated value.
- `state/planner-url-state.ts:183` Redundant fallback on a required field can conceal incorrect internal state. Use the validated value.
- `ui/components/ae-debug-toggles.ts:73,91,103,166,186` Runtime availability, mutation or cancellation can differ from static narrowing. Model optional capabilities or re-read state at use time.
- `ui/components/ae-filters.ts:355` Redundant fallback on a required field can conceal incorrect internal state. Use the validated value.
- `ui/components/ae-journey.ts:56` Redundant fallback on a required field can conceal incorrect internal state. Use the validated value.
- `ui/components/ae-search.ts:326` Redundant fallback on a required field can conceal incorrect internal state. Use the validated value.
- `ui/runtime/debug-mode.ts:32` Runtime availability, mutation or cancellation can differ from static narrowing. Model optional capabilities or re-read state at use time.
- `ui/runtime/html.ts:210` Some input checks occur after typing. Distinguish untrusted ingress from validated values so malformed data still fails and required fields need no fallback.
- `ui/shell/ae-app.ts:809` Runtime availability, mutation or cancellation can differ from static narrowing. Model optional capabilities or re-read state at use time.
- `ui/shell/rail-atlas.ts:73,138` Runtime availability, mutation or cancellation can differ from static narrowing. Model optional capabilities or re-read state at use time.
- `workers/planner.worker.ts:97,187,241` Redundant dispatch comparisons or defaults obscure coverage. Use narrowed variants and preserve malformed-request handling.
- `workers/runtime-data.worker.ts:70,280` Redundant dispatch comparisons or defaults obscure coverage. Use narrowed variants and preserve malformed-request handling.
- `packages/rust/aetrain-dataset/src/lib.rs:419,426` The offset count check at 401 proves both offsets exist. Defaulting to zero hides the invariant. Use the verified indexes. Keep optional NeTEx fields, nullable legacy input and CLI ingress checks. No billing or SQL layer.

## 12 · B · Gate evidence

Typed ESLint reported 63 conditions, including always-truthy maps in the routing engine. CI now fails on unnecessary conditions. The complementary syntax check caught all six route-map defaults in 1.39 s. Full type analysis takes longer than two seconds.

## 12 · C · Changes

- Reused validated graph, worker and artifact types, removed redundant route, metadata and view defaults and made the booking fallback explicit. The CSR count guarantees a sentinel even for zero cities.
- Kept unknown-input checks, browser capability detection, storage failure handling and fresh cancellation reads after asynchronous work. No blanket lint exceptions.

## 12 · D · Verification and review

Both TS projects, all 51 web test files, lint, source gates, Rust dataset tests (9), formatting and scoped Clippy passed. Rebuilt WASM, both site builds and size checks. Production search passed with a local dataset pointer, optional remote resources unavailable and service workers blocked. Playwright passed 27 routing, failure and streaming checks with one desktop-only test skipped on mobile. Reviewed placeholder encoding, malformed messages, request correlation, abort races, diagnostics and URL restoration. No wire or route changes.

## 14 · A · Dependency manifest and design review

Paths under `apps/web/src`. A static TS graph found no runtime-only cycles. Including types exposed two cycles.

| Location | Risk | Target |
| --- | --- | --- |
| state/planner-store.ts:3 and state/planner-url-state.ts:4,15, ui/components/ae-trip-timeline.ts:11 | Store and timeline depend on URL serialization for a domain limit, serializer depends on store. | Move days limit to a leaf state module shared by all three. Keep v1/v2 parsing and clamping identical. |
| map/surface-context.ts:1 and map/surface-hit-test.ts:2,5 | Mutual dependency couples hit shapes to implementation. | Put StationHit in surface-types and keep hit testing dependent on its context. |
| ui/shell/rail-atlas.ts:61,92 | View fetches and decodes atlas files. Raw Response objects escape transport. | Supply typed station, tiles and path readers. Keep per-view coalescing, retries, viewport generations and disposal. |
| ui/shell/preview-infrastructure.ts:36 | View knows preview file layout and validation. | Use a typed country-track reader. Preserve abort, fit and close behavior. |
| map/geometry-streaming.ts:105, map/snapshot-stations.ts:15 | Canvas orchestration fetches untrusted JSON. | Load overview by version, stations by version and city index. Leave zoom, signals, timeouts and Path2D creation in the map layer. |
| packages/rust/aetrain-domain/Cargo.toml:7, aetrain-routing/Cargo.toml:7 | Pure Rust libraries depend on serialization or Unicode primitives. Future HTTP or storage imports would invert the layer. | Protect via dependency checks. No controllers, SDKs or ORM. |

Planner review before implementation (GPT-6). Approved direction is view → data loader → existing pure parser. Each loader accepts an AbortSignal and returns only decoded data or a rejected promise. No retries, caches or response objects in the new transport interface. Preserve deployed filenames, paths, encoding and existing fallback choices. Domain, state and data must not import UI or workers. UI runtime may import type-only AppContext contracts and pure formatting helpers. Journey interest and landmass model are pure leaf modules. Composition at the shell stays explicit. Include type edges when checking cycles.

## 14 · B · Gate evidence

The source check caught five direct requests in 0.10 s. Dependency-cruiser took 1.82 s and identified the two cycles. Also reviewed its four journey findings. `workers/journey.worker.ts:3–4` is the timetable worker for that same feature, `ui/components/ae-trip-list.ts:16` consumes the public starter policy, and `ui/components/ae-journey.ts:7` imports the launch stylesheet. Documented those entry points in the rule. All other journey internals are private to the feature.

## 14 · C · Changes

Two shared type and constant extractions broke both cycles. Map and atlas readers now own URLs, response checks and parsing. The canvas and shell still own rendering, timing, abort signals, generation counters and cache lifetime.

## 14 · D · Verification and review

The gate reports zero violations across 140 modules and 533 dependencies. Both typechecks, lint, 53 test files, source gates, release and fixture builds, gzip checks and mocked production search passed. Reviewed URL encoding, optional layers, error propagation, cancellations and stale response guards. Preview infrastructure used simulated responses because the optional Europe preview dataset is absent.
Six desktop and mobile Playwright checks passed for map streaming, search, sharing, reload and diagnostics.

## 1 · A · Lifecycle manifest and transition review

- `apps/web/src/journey/panel.ts:48–63,465–509,568–572,617` Three booleans permit loaded without request or updates after disposal. Encode guide phase and distinguish curated fallback from full data. Show retry on fallback.
- `apps/web/src/ui/shell/ae-app.ts:72–96,148–155,480,627–634` Independent initialized, in-flight and active references allow an old boot to publish resources after disconnect. Scope ownership to the mounted host and discard stale completions.
- `apps/web/src/ui/shell/map-loading.ts:48–66` uses an intentional concurrent ref count. `ui/components/ae-search.ts:52–63` tracks distinct DOM setup, text typed during boot and delayed spinner visibility. `engine/request-dispatcher.ts:49` has a single busy flag. Exclude these and independent toggles. `packages/rust/aetrain-normalize/src/pipeline/authority_gaps.rs:428–434` reports independent observations of network availability and route evidence, not job stages. No server events or payment mutations.

Planner transition review (GPT-6) approved before changes. A resolved guide is used only while mounted. A shell boot owns its cleanup until disposed. Stale results are ignored at the adapter and never applied to a replacement.

| State | Event | Next |
| --- | --- | --- |
| Guide idle or fallback | request | loading |
| Guide loading | full result or built-in result | ready or fallback |
| Guide live | dispose | disposed |
| Shell idle | connect | starting |
| Shell starting | publish or failure | active or failed |
| Shell starting, active or failed | disconnect | idle, releasing owned resources |
| New mount | connect after disconnect | new starting generation |

Illegal transitions throw InvalidStateTransitionError. Replayed render, disposal and stale callbacks are filtered before dispatch. No wire or persistence changes.

## 1 · B · Gate evidence

The TypeScript AST rule caught the three guide flags in 1.20 s. ESLint exhaustiveness reported the possibly undefined hash key at `state/planner-url-state.ts:113`. Default that key to the ignored empty token while retaining the existing v1 and v2 behavior.

## 1 · C · Changes

Explicit shell and guide transitions now own activation, failure, retry and disposal. A stale completion cannot publish to a new mount. The optional guide now exposes a status and retry control. Shell resources are registered for cleanup as they become available.

## 1 · D · Verification and review

All 55 web test files, both typechecks, lint, source gates and fixture build budgets passed. Playwright passed all 16 selected desktop and mobile checks including reconnecting the same host, adding a stop, URL recovery and failed boot. Reviewed legal and illegal transitions, stale owners, failed hydration, listener disposal, navigation and unchanged persisted inputs.

## 7 · A · Error manifest

| Location | Risk and proposed fix |
| --- | --- |
| packages/rust/aetrain-pipeline/src/main.rs:207 | Invalid target resolution silently broadens scope. Propagate the original error. |
| packages/rust/aetrain-normalize/src/fetch.rs:769,781,906,921,1000,1093 and rail_geometry.rs:899,905 | Cleanup discards all errors, including access failures. Ignore only absence, retain primary context and report other failures. |
| apps/web/src/data/runtime-data.ts:406,421–430, workers/planner.worker.ts:62, workers/runtime-data.worker.ts:47 | DOM listeners return unobserved promises. A rejected chunk can go unhandled before final delivery. Settle immediately and retain request identifiers. |
| src/data/boot-loader.ts:43,45, data/runtime-data.ts:584, workers/journey.worker.ts:16–17 | Missing optional data silently degrades coverage. Record a scoped warning on failed fallback sources. |
| src/app-shell/diagnostics.ts:331,348, ui/components/ae-debug-toggles.ts:74,92,104,190 | Comment-only catches hide storage or configuration errors. Make unavailable storage explicit and avoid recursive logging. |
| src/ui/shell/rail-atlas.ts:80,113,131, journey/catalog.ts:63, journey/panel.ts:26,39 | Silent asset and storage fallback. Diagnose failures without losing built-in paths or leaking private fields. |
| src/state/planner-url-state.ts:480 | Queue intentionally continues after rejected hydration. Preserve rejection for caller while chaining the next task on either outcome. |
| src/state/planner-store.ts:248,289,325–336, ui/components/ae-trip-list.ts:120,182,252,258, ae-search.ts:161, ae-undo-toast.ts:119, ui/shell/ae-app.ts:245–255,330–355 | Rejected calculations leave optimistic trip changes or stale search results. Restore the last committed trip for the current request only. Show actionable errors through the existing status area. |
| src/ui/runtime/component.ts:56–68 | Uncaught render exceptions can interrupt unrelated subscribers. Isolate a failing component, log scope and provide a recovery control. |
| src/data/runtime-place-artifacts.ts:183, edge-geometry-artifacts.ts:171, service-pattern-artifacts.ts:142 | Inline chunk callbacks attach a rejection observer only after every download completes. Await each enqueue inside the parallel map and test an indefinitely pending peer. |
| packages/rust/aetrain-netex/src/convert.rs:503,506 | Both stale and post-conversion directory cleanup dropped errors. Preserve the conversion cause when cleanup fails. |

Excluded URL parsing guards, explicit client cancellation and fallback domain fields. No database or HTTP exception serializer.


## 7 · B · Gate evidence

Syntax checks found 18 silent web handlers in 1.22 s and 11 ignored Rust operations in 0.11 s. Type-aware lint identified three asynchronous event listeners. Enabled preserve-caught-error, no-empty, no-floating-promises and no-misused-promises.

## 7 · C · Changes

- Preserved target and cleanup errors in the CLI and converters. Place streaming observes chunk failures immediately, drains accepted work and avoids replaying failed consumer callbacks. Optional resources warn and retain their existing fallbacks.
- A failed derivation restores the last successful route. Search failures clear stale matches and replace the spinner with an actionable message. Render failures stay in the affected component. Copy and route failures display a dismissible alert. The journey panel releases pending edits on failure and shows status inside the modal.
- Follow-up gate caught all three inline emit chains. Await each enqueue inside its concurrent download callback so the outer Promise.all immediately observes errors. The isolated TS scan finished in 1.18 s (2.34 s under concurrent load).

## 7 · D · Verification and review

513 Rust tests, workspace Clippy, formatting, 56 web test files, both TypeScript projects, ESLint, all source gates, production smoke and both build budgets passed. A stalled-peer regression test and the three artifact suites passed after the inline fix. Reviewed partial chunk application, rollback against newer state, abort handling, credential isolation and diagnostics. The first mobile failure test found a bottom-sheet overlap. Moved the dismissible notice to the top on narrow screens.
The rerun passed all 20 desktop and mobile cases including injected component and routing failures, dismissal and retry.

## 8 · A · Concurrency manifest and design

| Location | Risk and approved interface |
| --- | --- |
| packages/rust/aetrain-normalize/src/fetch.rs:376,396–453,742,859,944,1691 | Overlapping writers can lose registry and lock updates or reuse staging names. Acquire one advisory file lock per cache before reading state. Publish JSON by same-directory rename. Serialize updates to a shared source lock file across cache roots while merging the current version. |
| apps/web/src/state/planner-store.ts:367,447–523 | Repeated async mutations can apply the same intent twice before rendering. Acquire an operation key synchronously before changing the array. Only identical ongoing operations are suppressed. Distinct actions retain versioned, latest-result semantics. |
| src/ui/components/ae-journey.ts:51–68,104–115 | A late module import can mount in a reopened dialog. Bind completion and cleanup to the current launch and ignore stale results. |
| src/journey/travel.ts:56–86,201, journey/panel.ts:155,203,666 | A terminated worker can still have queued events. Invalidate ownership before terminating, check identity before publishing, and guard insert completion after close. |
| src/state/planner-store.ts:220–258,292–340, ui/shell/rail-atlas.ts:109–142 | Existing version and viewport generation checks already discard stale search, route and tile responses. Keep them. |

Planner review (GPT-6) approved exclusive cache writer → scoped lock-file merge in that order, never acquiring a second cache lock. A new UI owner invalidates the previous one. Only the matching owner can publish or release. Suppressed duplicate edits return false through the existing Promise<boolean> API. Failed requests release their guard. No changes to schemas, public signatures, file formats, worker protocol or deliberate repeated visits after completion. No DB, payment, webhook or replica scheduler in this application.

## 8 · B · Gate evidence

The gate identified all eight unkeyed trip operations, the unguarded timetable reply and the unlocked registry read. A ten-writer fixture reproduced a failed rename before remediation. The clean TS check took 1.19 s and architecture check 0.30 s.

## 8 · C · Changes

- Added standard-library advisory writer locks, atomic registry publication and fresh merge of shared lock entries. Coordination files persist to avoid inode replacement and are ignored by Git. Simultaneous fetches targeting one cache now queue behind its writer. Readers see complete JSON snapshots.
- Added per-store in-flight intent keys, guarded journey edits, cancelled superseded workers, filtered late results and scoped lazy dialog mounting to a single launch. A visible Cancel button works while the panel downloads.

## 8 · D · Verification and review

Ten concurrent inserts, reorders, toggles, removals, starters and clears each applied once. Reverse-ordered searches retained the latest result. Ten rounds of ten local CLI writers preserved both cache registries and one shared lock. Four desktop and mobile delayed-delivery checks passed. The import delay test blocks service workers so Playwright can hold the module request. Both TS projects, 56 web test files, lint, fixture budgets and the new gates passed. Reviewed retry after failed edits, overlap of distinct operations, lock acquisition order, read-only snapshot consistency and unchanged worker envelopes.
Rust workspace formatting, 514 tests and Clippy with warnings denied passed.

## 9 · A · Policy and duplication manifest

jscpd identified 124 candidate pairs, 1,695 duplicated lines in 64,633 production lines (2.6%). The unfiltered Rust scan included unit test fixtures. The production scan removes test-only modules, standalone test files and generated attribution. Pair numbers below are starting lines in the pre-change production files. TS paths are relative to apps/web.

Planner review (GPT-6) approved pure policy helpers with existing callers as adapters. Preserve exact identifier generation, errors, route orientation, station and cross-border rules, schema names, GTFS local time, signed URL handling and display precision. Share report construction only after classification. Keep separate strategies where the decision conditions differ. No payment or authorization endpoints.

| Location | Risk and approved target |
| --- | --- |
| src/engine/planner-core.ts:72,87 and src/ui/runtime/format.ts:15,30,55 | Identical time and distance logic may drift. Extract duration and distance functions and preserve the special zero-hour leg label. |
| src/journey/travel.ts:294, timetable.ts:43–57, timetable-contracts.ts:56, panel.ts:92,302, ui/runtime/trip-copy.ts:67, ui/components/ae-stats.ts:70, data/country-label.ts:11–13 | Scattered locale rules. Centralize in lib/formatters and retain time-zone validation. |
| aetrain-normalize/src/credentials.rs:346 and booking.rs:198 | Duplicate RFC 3986 byte escaping. Use one encoder for identical unreserved sets. |
| aetrain-registry/src/pilot.rs:309,334, slice.rs:217, fr_authority.rs:544,624 | Divergent slugs or bounding boxes would change stable identities. Use shared pure functions. |
| aetrain-normalize/src/pipeline/aggregate_reject.rs:228,360, quarantine.rs:130,530, adapters.rs:312,434, sncf.rs:4165–4360 | Repeated remapping, rejection, reporting and filtering can drop different cities or edges. Share mechanics and retain classification-specific decisions. |
| src/data/runtime-data.ts:556 and workers/runtime-data.worker.ts:396, app-shell/diagnostics.ts:117 and engine/planner-protocol.ts:33 | Duplicated fallback and error policy could diverge across worker and inline paths. Extract common helpers. |

### Clone evidence by file pair

- `packages/rust/aetrain-dataset/src/lib.rs` and `packages/rust/aetrain-normalize/src/pipeline/artifacts.rs` at 288 ↔ 137
- `packages/rust/aetrain-domain/src/lib.rs` at 69 ↔ 99
- `packages/rust/aetrain-domain/src/lib.rs` and `packages/rust/aetrain-registry/src/schema.rs` at 323 ↔ 87
- `packages/rust/aetrain-netex/src/xml.rs` at 201 ↔ 232
- `packages/rust/aetrain-normalize/src/booking.rs` and `packages/rust/aetrain-normalize/src/service_rules.rs` at 81 ↔ 161
- `packages/rust/aetrain-normalize/src/fetch.rs` at 537 ↔ 777
- `packages/rust/aetrain-normalize/src/manifest.rs` and `packages/rust/aetrain-registry/src/manifest.rs` at 206 ↔ 72, 529 ↔ 125, 565 ↔ 160, 583 ↔ 178
- `packages/rust/aetrain-normalize/src/pipeline/adapters.rs` at 312 ↔ 434, 347 ↔ 462, 375 ↔ 490
- `packages/rust/aetrain-normalize/src/pipeline/aggregate_authority.rs` at 133 ↔ 192
- `packages/rust/aetrain-normalize/src/pipeline/aggregate_bundle.rs` and `packages/rust/aetrain-normalize/src/pipeline/export.rs` at 136 ↔ 49
- `packages/rust/aetrain-normalize/src/pipeline/aggregate_bundle.rs` and `packages/rust/aetrain-normalize/src/pipeline/mod.rs` at 127 ↔ 286
- `packages/rust/aetrain-normalize/src/pipeline/aggregate_merge.rs` and `packages/rust/aetrain-normalize/src/pipeline/registry_overlay.rs` at 370 ↔ 72
- `packages/rust/aetrain-normalize/src/pipeline/aggregate_reject.rs` at 3 ↔ 58, 5 ↔ 294, 6 ↔ 213, 10 ↔ 135, 24 ↔ 79, 30 ↔ 180, 39 ↔ 94, 210 ↔ 342, 228 ↔ 360, 262 ↔ 394
- `packages/rust/aetrain-normalize/src/pipeline/aggregate_reject.rs` and `packages/rust/aetrain-normalize/src/pipeline/authority_defects.rs` at 217 ↔ 287
- `packages/rust/aetrain-normalize/src/pipeline/aggregate_reject.rs` and `packages/rust/aetrain-normalize/src/pipeline/authority_gaps.rs` at 217 ↔ 295
- `packages/rust/aetrain-normalize/src/pipeline/aggregate_reject.rs` and `packages/rust/aetrain-normalize/src/pipeline/route_geometry.rs` at 216 ↔ 108
- `packages/rust/aetrain-normalize/src/pipeline/authority.rs` at 55 ↔ 143, 162 ↔ 188, 225 ↔ 288
- `packages/rust/aetrain-normalize/src/pipeline/authority_defects.rs` at 95 ↔ 155, 155 ↔ 259
- `packages/rust/aetrain-normalize/src/pipeline/authority_defects.rs` and `packages/rust/aetrain-normalize/src/pipeline/authority_gaps.rs` at 283 ↔ 291, 323 ↔ 332, 363 ↔ 390
- `packages/rust/aetrain-normalize/src/pipeline/authority_defects.rs` and `packages/rust/aetrain-normalize/src/pipeline/cleanup.rs` at 431 ↔ 10
- `packages/rust/aetrain-normalize/src/pipeline/authority_gaps.rs` at 126 ↔ 202
- `packages/rust/aetrain-normalize/src/pipeline/city_identity.rs` and `packages/rust/aetrain-normalize/src/pipeline/cross_border.rs` at 268 ↔ 35
- `packages/rust/aetrain-normalize/src/pipeline/cleanup.rs` at 95 ↔ 465, 117 ↔ 165, 117 ↔ 193, 118 ↔ 276, 185 ↔ 208, 367 ↔ 449, 387 ↔ 467
- `packages/rust/aetrain-normalize/src/pipeline/cleanup.rs` and `packages/rust/aetrain-normalize/src/pipeline/quarantine.rs` at 9 ↔ 301, 10 ↔ 53, 10 ↔ 177, 10 ↔ 496
- `packages/rust/aetrain-normalize/src/pipeline/merge_records.rs` at 113 ↔ 122, 140 ↔ 165
- `packages/rust/aetrain-normalize/src/pipeline/merge_records.rs` and `packages/rust/aetrain-normalize/src/sncf.rs` at 24 ↔ 4865
- `packages/rust/aetrain-normalize/src/pipeline/name_matching.rs` and `packages/rust/aetrain-normalize/src/sncf.rs` at 172 ↔ 4713, 346 ↔ 4669
- `packages/rust/aetrain-normalize/src/pipeline/quality_report.rs` at 179 ↔ 191, 179 ↔ 203
- `packages/rust/aetrain-normalize/src/pipeline/quality_report.rs` and `packages/rust/aetrain-normalize/src/pipeline/quarantine.rs` at 79 ↔ 183
- `packages/rust/aetrain-normalize/src/pipeline/quarantine.rs` at 44 ↔ 168, 52 ↔ 495, 111 ↔ 199, 111 ↔ 511, 130 ↔ 530, 145 ↔ 224
- `packages/rust/aetrain-normalize/src/pipeline/report_types.rs` at 251 ↔ 382, 654 ↔ 722
- `packages/rust/aetrain-normalize/src/pipeline/route_geometry.rs` and `packages/rust/aetrain-normalize/src/sncf.rs` at 644 ↔ 2361
- `packages/rust/aetrain-normalize/src/pipeline/service_graph.rs` at 276 ↔ 368
- `packages/rust/aetrain-normalize/src/pipeline/service_graph.rs` and `packages/rust/aetrain-normalize/src/sncf.rs` at 647 ↔ 3346, 668 ↔ 3367
- `packages/rust/aetrain-normalize/src/rail_geometry.rs` at 298 ↔ 1354, 1708 ↔ 1801
- `packages/rust/aetrain-normalize/src/sncf.rs` at 82 ↔ 113, 735 ↔ 977, 766 ↔ 1005, 823 ↔ 1059, 1364 ↔ 1558, 1414 ↔ 1578, 1439 ↔ 1605, 1473 ↔ 1626, 1496 ↔ 1656, 1736 ↔ 2754, 1737 ↔ 2691, 2580 ↔ 2694, 2905 ↔ 2940, 4165 ↔ 4247, 4166 ↔ 4215, 4213 ↔ 4299, 4222 ↔ 4255, 4239 ↔ 4325, 4262 ↔ 4348, 4308 ↔ 4341, 4423 ↔ 4469, 4445 ↔ 4488, 4445 ↔ 4521
- `packages/rust/aetrain-normalize/src/sncf.rs` and `packages/rust/aetrain-registry/src/fr_authority.rs` at 5094 ↔ 596
- `packages/rust/aetrain-registry/src/cursor.rs` and `packages/rust/aetrain-registry/src/name_rules.rs` at 1 ↔ 1
- `packages/rust/aetrain-registry/src/fr_authority.rs` and `packages/rust/aetrain-registry/src/pilot.rs` at 288 ↔ 217, 339 ↔ 261, 359 ↔ 281, 541 ↔ 331, 621 ↔ 306
- `packages/rust/aetrain-registry/src/fr_authority.rs` and `packages/rust/aetrain-registry/src/slice.rs` at 85 ↔ 37, 296 ↔ 136
- `packages/rust/aetrain-registry/src/incremental.rs` and `packages/rust/aetrain-registry/src/seed.rs` at 22 ↔ 19
- `packages/rust/aetrain-registry/src/pilot.rs` and `packages/rust/aetrain-registry/src/slice.rs` at 305 ↔ 213
- `packages/rust/aetrain-registry/src/wikidata.rs` and `packages/rust/aetrain-registry/src/wikidata_station.rs` at 21 ↔ 10
- `src/app-shell/diagnostics.ts` at 204 ↔ 230
- `src/app-shell/diagnostics.ts` and `src/engine/planner-client.ts` at 301 ↔ 483
- `src/app-shell/diagnostics.ts` and `src/engine/planner-protocol.ts` at 117 ↔ 33
- `src/app-shell/diagnostics.ts` and `src/engine/planner-wasm-adapter.ts` at 301 ↔ 692
- `src/app-shell/diagnostics.ts` and `src/workers/planner.worker.ts` at 301 ↔ 243
- `src/data/runtime-data.ts` at 313 ↔ 398
- `src/data/runtime-data.ts` and `src/workers/runtime-data.worker.ts` at 556 ↔ 396
- `src/engine/planner-core.ts` at 719 ↔ 784
- `src/engine/planner-core.ts` and `src/engine/planner-wasm-adapter.ts` at 225 ↔ 363, 540 ↔ 528, 690 ↔ 671
- `src/engine/planner-core.ts` and `src/ui/runtime/format.ts` at 69 ↔ 12, 84 ↔ 52
- `src/ui/attribution/ae-attribution.ts` and `src/ui/components/ae-help.ts` at 33 ↔ 46, 67 ↔ 74

Treat identical schema declarations, operator-specific match rules, test scaffolding and incidental layout similarity as review candidates only. Preserve separate data contracts rather than coupling unrelated contexts.

## 9 · B · Gate evidence

jscpd at 60 tokens and a 2% ceiling rejected the production baseline. The TypeScript syntax check identified 12 ad hoc formatting sites. Both gates run in CI. The clone report now counts 829 of 63,670 lines (1.30%) and the locale gate reports zero.

## 9 · C · Changes

- Reuse policy for city construction, percentage encoding, distance limits, data cleanup, rejection and reporting. Counts in `sncf.rs:3318` and `pipeline/aggregate_merge.rs` use a frequency map to avoid allocating all stop pairs. Compare with the explicit pair calculation on repeated and unmapped stops.
- Share planner trip construction, search, directed geometry, artifact fallback, error summaries, distances and display conventions. Retain the distinct target and all-destination routing loops.
- `src/journey/budget.ts:15` allowed prices that `saved.ts:18` could not restore. Reuse the saved-price range and precision rule for both.

## 9 · D · Verification and review

All 514 Rust tests, fmt and Clippy passed. Three registry outputs were byte-identical to their pre-change equivalents. Web typechecks, lint, 58 test files, static gates, both build budgets and production search smoke passed. Chromium ran 19 passing checks with one desktop-only performance check skipped on mobile. Reviewed direction reversal, lazy geometry, status and fallback handling, price round-trips and the ordering of rejection records. No wire or identifier migration.

## 2 · A · Shell resource ownership

Yellow scope is `apps/web/src/ui/shell`. No server, React effects, Node stream handlers, or request pools in this module.

| Location | Risk and fix |
| --- | --- |
| ae-app.ts:306–310,816 | Two announcement timeouts and one label timeout retain signals after disconnect. A stale timeout can erase a later identical message. Use cancellable timeouts per label, owned by the connection. |
| ae-app.ts:407–451,800–810 | Clipboard promises can finish after teardown. An exception in select or execCommand leaks a textarea. Stop late feedback and always detach the temporary field. |
| ae-app.ts:139–144,508,614 and rail-atlas.ts:53,197,263, preview-infrastructure.ts:31–47 | Listener, map, atlas and track work already has scoped cancellation or explicit release. Boot waits for shared data and cancels worker ownership. Preserve these paths. |

## 2 · B · Gate evidence

Syntax checks caught the three live timers. Check for unowned shell listeners, raw pipe calls and missing Blob/observer disposal. The surface's observer is handed off for disconnect in `src/map/surface-lifecycle.ts:21`. A synthetic MaxListenersExceededWarning failed the Node preload with exit 1.

## 2 · C · Changes

Replace free-standing timers with a resettable handler per feedback channel. Disconnect cancels pending resets and suppresses late replies. Restore focus and remove the clipboard field in a finally block. Cover repeated messages, aborted timers and a throwing clipboard command.

## 2 · D · Verification and review

59 web test files, typecheck, lint, dependency and asset gates, fixture budget and eight Chromium shell checks passed. Syntax gate took 1.09 s in isolation. Verified the fallback still propagates clipboard failures to the alert, aborted shares cannot trigger clipboard writes, and no shell contracts changed.

## 3 · A · Data loader dependencies

Yellow scope is `apps/web/src/data`. This client reads immutable files. There is no ORM or SQL request loop.

| Location | Dependency and fix |
| --- | --- |
| boot-loader.ts:49–74 | Metadata, compact graph, stations, redirects and regional data start together. Only the compact graph miss is required before fetching cities and edges. Move the fallback into that branch of Promise.all and test for overlap and request counts. |
| artifact-transport.ts:33–35,52–54 | Serial reads select a mirror only on failure. Document the two exemptions and enforce no-await-in-loop elsewhere. |
| runtime-data.ts:143,161,187–191,289,505–522 | Snapshot and pointer overlap, as do details and providers after idle. Worker fallback depends on failure. Paths depend on pointer resolution. Regional extras only apply to a published geometry manifest. Preserve this guard to avoid downloading unused files. |
| edge-geometry-artifacts.ts:142–180, service-pattern-artifacts.ts:110–154, runtime-place-artifacts.ts:143–192, geometry-streamer.ts:251–265 | Chunks depend on the manifest and overlap via Promise.all. Map edits must be applied in order before eviction and notification. Keep ordering. |

## 3 · B · Gate evidence

ESLint and the fast syntax gate (1.46 s) each flagged the two mirror loops before documenting their dependency. Leaf component fetches are also rejected. The blocked-stations regression test failed before the graph was split out.

## 3 · C · Changes

Load and validate the graph in one promise. Start the cities/edges pair on a compact artifact miss while the other boot reads continue. Use Promise.all for both groups so rejections have handlers immediately. Tests hold stations open and check both start order and exact request counts.

## 3 · D · Verification and review

Seven focused boot tests, all 59 web test files, lint, typechecks, static gates, fixture budget, desktop and mobile startup/search/reload passed. Checked that missing optional compact data still triggers exactly one fallback pair, malformed data fails validation and no result is published before metadata validation.

## 6 · A · Payload manifest

- No SQL, ORM, GraphQL or SSR execution paths found. The Rust compiler produces immutable files. The browser boots from a compact graph and lazily loads detail. Preserve published columns and URLs.
- `apps/web/src/workers/journey.worker.ts:32–74` duplicates all cities, file URLs and calendars even for a direct journey. The regional index alone has 15,740 cities and 239 files. Project endpoints for direct searches, retain all candidate transfer cities when connections are requested, and resolve filenames only for selected shards.
- `apps/web/vite.config.ts:36–37` preloads a 5,296,418-byte snapshot with no payload ceiling. Add production and fixture boot budgets and prohibit eager fetching of station overlays, guides and details. Keep optional layers at their existing demand thresholds in `src/map/snapshot-stations.ts:12`, `src/ui/shell/ae-app.ts:519` and `src/journey/panel.ts:59`.

## 6 · B · Gate evidence

The build scan rejected both a synthetic 242,476-byte fixture and a station preload. Production permits 5,632 KiB raw and 1,920 KiB gzip, fixture 128 and 32 KiB. Gates measure local boot artifacts, excluding the remote release pointer body. Tests reject a direct search that enumerates cities or reads unused filenames.

## 6 · C · Changes

Project query endpoints, then select filenames and calendars only for relevant shards. Preserve the union over transfer cities from multiple sources. Input validation still inspects the full untrusted index. Downloading an index remains necessary under the existing release format.

## 6 · D · Verification and review

64 selections using the checked-in regional index matched the prior implementation. Checked source offsets, missing keys, dates and transfer order. 60 web test files, lint, typecheck, static gates, both build budgets, production search smoke and 10 Chromium checks passed. Gzipped local data measured 1,740,530 bytes in production and 17,525 bytes for the fixture.

## 10 · A · Journey computation and rendering

Yellow scope is `apps/web/src/journey`, shared by the custom element and the timetable worker. No React compiler or server request handlers here.

| Location | Risk and fix |
| --- | --- |
| timetable.ts:68–110 | A full fare filter runs per train, stop pair and service date. Index once per shard on demand. Preserve route wildcards, duplicate identical fares and ambiguity. |
| panel.ts:257–279,335–347 | Every Explore redraw enumerates all graph edges even without the direct filter, checks trip membership linearly and re-sorts destinations on pagination. Defer edge access, use a stop set and retain the latest selection for each dialog. |
| panel.ts:513–567, route.ts:94–120 | Candidate scoring and distance ranking depend on the filter and saved sights. Distance calculations are already indexed with a 14-source bound. Keep ranking and dedup order. Result lists start at 10 and grow in explicit increments. |

## 10 · B · Gate evidence

Syntax checks reported both nested fare filtering and repeated trip membership checks (1.50 s) before edits and reject synchronous I/O calls in this folder. Enable eslint-plugin-regexp for superlinear backtracking and movement. A counted test read the same fare 200 times before indexing.

## 10 · C · Changes

Per-shard fare maps are built on the first eligible ride. Explore remembers one result per dialog and one direct index per origin. It checks every input including in-place trip edits and replacement guides. A 10-redraw test reuses one selection with zero reads of the graph edge array and direct mode reads the array once per origin.

## 10 · D · Verification and review

34,300 deterministic fare lookups matched the previous scan. 200 active trains now read one fare row once, inactive calendars zero times. Typechecks, lint, 61 web test files, static gates, fixture budget and four desktop/mobile checks passed. Reviewed identity-based invalidation against replacement distance tables, direct-only edge orientation and conflict handling for route-specific versus wildcard prices.

## 15 · A · Journey storage and time caches

Yellow scope is the journey module and its station clock formatter. Aetrain has no sign-in, tenant switch, server, or query client. Verify isolation between browser storage contexts and behavior after external storage removal instead.

| Location | Risk and fix |
| --- | --- |
| src/journey/panel.ts:38–47,135–143 | A missing or malformed stored record reuses the last person's data from memory. Stale dialogs can restore a removed value. Put storage behind a version-aware adapter, check the last observed record before writing and retain session data only for failed saves. |
| src/journey/saved.ts:27 | Existing v1 key has no payload version. Read legacy records, version new private records and avoid overwriting unknown versions. Keep journey URLs and existing fields stable. |
| src/journey/timetable.ts:47–55, src/lib/formatters/station-time.ts:1–14 | Module-level maps retain service dates and international clocks. Scope service days to each query and bound reusable deterministic time formatters. |
| src/journey/panel.ts:24–26,62–74 and route.ts:104 | Guide requests already coalesce, failed requests clear on completion, city-specific indexes are weakly held, graph distances have a 14-source bound. Preserve these behaviors. Debug preferences already use a dedicated writer. |

## 15 · B · Gate evidence

Syntax checks found both unbounded module maps and the raw journey storage write (1.11 s). Exclude the immutable country alias table and the named debug preference writer. Tests cover legacy and unknown versions, quota failure, two independent stores, deletion, stale writes and failed formatter construction.

## 15 · C · Changes

Read the versioned key afresh on each mount, preserving v1 records and adding schemaVersion on save. Prevent unknown records from being overwritten, warn when persistence fails or the observed record changes, and drop stale drafts. This read-before-write check is best effort across tabs. Web Storage has no atomic compare-and-swap. Retain at most 32 international clocks per browser or worker and release service day calculations with each search. Time zone formatting is deterministic for the lifetime of the runtime and needs no wall-clock expiration.

## 15 · D · Verification and review

All 63 web test files, typecheck, lint, dependency, asset, syntax and fixture size gates passed. Four browser cases exercised late timetable events and deleted storage on desktop and mobile. Checked timestamp calculations, storage failure feedback and legacy quote and ride restoration. No account or network contracts changed.

## Usability review

Production screenshots at desktop width and 375 px showed wraparound Add actions, duplicate actions on unscheduled legs and a vague time prompt. Show aligned destination rows, a numbered route with the primary action on the next leg, keyboard tool navigation, local quick dates, valid connection minima and recoverable worker failures. A 320 px viewport check covers all five tools. Exact city names can occur alongside alias matches. Honor a unique exact name on Enter, preserve arrow selection and composition, add a clear control and distinguish start, append and insert prompts.

## 5 · Follow-up A · Legacy worker record validation

Final review found three remaining cast-only record paths under `apps/web/src/data`. Prior envelope checks did not cover their nested payloads. Scope this follow-up to the existing wire shapes.

- `edge-geometry-artifacts.ts:199,241–242` accepts malformed coordinates before streaming. Use the existing geometry guard for wrapped and raw arrays including empty placeholders.
- `service-pattern-artifacts.ts:174,213–214` accepts arbitrary stop and timetable records. Check the Rust service schema before emission.
- `runtime-place-artifacts.ts:219–220` can project invalid roles or non-numeric coordinates into the map. Validate place fields before conversion.

## 5 · Follow-up B and C

The gate identified eight raw artifact casts in 1.27 s. Three new regression cases failed with a missing rejection. Decode each row before its callback or combined return. Preserve bare and wrapped payloads, rejection propagation and manifest application order. The internal combining helpers now consume typed chunks. Updated geometry test placeholders to include the required source and retained support for empty polylines. Stop counts follow the Rust writer's u16 cap.

## 5 · Follow-up D · Verification and review

All 15 focused loader cases and 63 web test files passed. Reviewed single-pass validation before callback delivery, service stop fields against the Rust serializer, wrapped chunk compatibility and final count checks. Both TypeScript projects, ESLint, source and architecture gates and both builds passed. Real regional timetable smoke selected the 15:48 Bastia–Ajaccio service in desktop and phone Chromium using the checked-in timetable, a local matching dataset pointer and simulated missing remote files.

## Completion review

- Covered all 15 topics in the four requested waves. Yellow work targeted shell ownership, data loader dependencies, journey computation and journey storage. These are scoped audits. A static-site client plus offline Rust tooling has no HTTP controllers, multi-tenant database or server login to exercise. No changes to the SDK, public dataset files or visual baselines.
- Production gzip measurements were 77.64 kB for the initial JS, 106.19 kB for borders, 28.49 kB for the journey panel, 30.67 kB for workers and 143.56 kB for routing WASM. The final clone scan reported 829 duplicated lines out of 63,977 (1.30%). The fast checks are measured individually on an idle runner. Full type-aware lint, builds and tests take longer.
- Rust passed 514 tests, Clippy and formatting. Both TypeScript projects, 64 Node web test files, lint, dependency, syntax, budget, clone, environment and asset gates passed. Root dataset gate tests and four Python tests passed.
- A full Playwright run passed 105 tests with 15 skipped across device-specific cases and opt-in Europe/release checks. A local production smoke test exercised the checked-in graph. Remote artifacts were unavailable, including optional overlays that returned 504 with the service worker enabled. The main route/search flow still worked. No live release was published or replaced.
- On the final phone review, a qualified city label repeated its country and a one-leg journey reported time including stays. Hide the redundant country and show the station date once for same-day journeys. Verify overnight dates across the new year and across time zones. The production smoke test selected the local Corsican service on both device profiles and checked the resulting summary.
- All 12 affected journey, race and train checks passed again on the final UI.

## 11 · Final checkout verification

Moving the browser storage adapter invalidated the old panel-only Gitleaks exception. Gitleaks flagged the public storage name at `src/journey/storage.ts:4` and `storage.test.ts:13`. Name the two variables storageName to identify their purpose. Remove the obsolete exception, retaining the exact v1 key and the original secret detection rules.
The checkout scan passed after removing this exception. Both TypeScript projects, all 64 web test files, source checks, fixture budgets and the two desktop/mobile storage regression tests passed.

# Aetrain audit ledger

Baseline `schiste/aetrain@60f2a74` (main). Each row runs A discovery and design, B tested gate, C remediation in 3–5 file commits, D checks and contract review. A checkmark means verified. Keep external URLs, schemas, dataset and worker formats, Rust/WASM bindings and published exports stable.

| Wave | Audit in execution order | Routing | A | B | C | D |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | 4 Dead code, exports and orphan artifacts | Green | ✓ | ✓ | ✓ | ✓ |
| 1 | 13 Bundle, dependencies and supply chain | Green | ✓ | ✓ | ✓ | ✓ |
| 2 | 11 Configuration and secret isolation | Green | | | | |
| 2 | 5 Type safety and input validation | Green | | | | |
| 2 | 12 Redundant defensive checks | Green | | | | |
| 2 | 14 Architectural boundaries | Red | | | | |
| 3 | 1 State machines | Red | | | | |
| 3 | 7 Error handling | Green | | | | |
| 3 | 8 Concurrency | Red | | | | |
| 3 | 9 Business rules and semantic drift | Red | | | | |
| 4 | 2 Resource cleanup | Yellow | | | | |
| 4 | 3 I/O dependencies | Yellow | | | | |
| 4 | 6 Payloads and projections | Green | | | | |
| 4 | 10 CPU and rendering | Yellow | | | | |
| 4 | 15 Cache isolation and freshness | Yellow | | | | |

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

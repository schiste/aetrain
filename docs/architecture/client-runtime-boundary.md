# Client/Runtime Boundary

This note defines what "front/back separation" means for Aetrain in Stage 1.

There is no traditional always-on application backend yet. The "back" side is:

- the offline Rust pipeline
- the generated runtime artifacts
- the shared planner engine

The "front" side is:

- the browser shell
- the renderer
- the DOM-facing interaction layer

## Boundary shape

The web app should have three explicit seams:

1. Dataset gateway
   - Location: `apps/web/src/data/`
   - Responsibility: load versioned runtime artifacts, validate them, and adapt
     them into a browser-facing planner dataset.
   - Preferred shape: planner-ready artifacts should be precomputed here when
     possible, for example prepared route pairs or normalized search indexes.
   - Rule: UI code never parses `meta.json`, `cities.json`, or other raw files
     directly.

2. Planner gateway
   - Location: `apps/web/src/engine/`
   - Responsibility: expose planner operations like "derive trip plan" behind a
     stable API, independent of whether the implementation is inline JS, a web
     worker, or Rust/WASM later.
   - Rule: UI code never speaks to worker message formats directly.

3. Planner store
   - Location: `apps/web/src/state/`
   - Responsibility: own trip/filter state and orchestrate when planner
     derivations are recomputed.
   - Rule: UI code mutates planning state through store methods, not by editing
     internal objects ad hoc.

## Why this matters

This shape keeps Aetrain maintainable across:

- web today
- native iOS later
- native Android later
- assistant surfaces later

The shared engine and runtime artifact contracts become the product truth. Any
single UI stays replaceable.

## Current status

The browser runtime is TypeScript with a canvas map renderer and the Rust
planner compiled to WebAssembly. The layering is:

- `data/planner-dataset-contracts.ts`: validates the runtime contract
- `data/runtime-data.ts`: dataset gateway
- `engine/planner-client.ts`: planner gateway (wasm engine, TS fallback)
- `workers/planner.worker.ts`: worker adapter
- `state/planner-store.ts`: planner orchestration, keyed by canonical city IDs
- `state/planner-url-state.ts`: readable share-state adapter (`#v2;…`)
- `map/canvas-map-surface.ts`: scheduled canvas rendering surface behind a
  stable map API
- `ui/`: the app shell and components consuming those boundaries

Still ahead:

- platform-native renderers on iOS and Android

## Non-goals

- The web UI is not the place where canonical business logic should live.
- Raw pipeline shapes should not leak directly into renderer or sidebar code.
- One shared UI framework across all surfaces is not a goal.

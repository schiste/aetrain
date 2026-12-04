# Rust Core

This namespace is the heart of Aetrain. Every app surface should treat these
crates as the source of truth for performance-critical logic.

Workspace crates (see the root `Cargo.toml`):

- `aetrain-domain`: canonical city, station, and edge model
- `aetrain-routing`: fastest-travel-time routing, keyed by canonical city IDs
  (`PlannerGraph`; see its [README](./aetrain-routing/README.md))
- `aetrain-routing-wasm`: wasm-bindgen wrapper around `aetrain-routing` for the
  browser worker
- `aetrain-normalize`: normalization of raw operator data into canonical
  entities, stable ID minting, and the build pipeline modules
- `aetrain-dataset`: build-time bundle and runtime artifact contracts
- `aetrain-pipeline`: executable entry points that run the import, normalize,
  and export stages
- `aetrain-registry`: city and station registry, identity rules, and audit
  models (Wikidata and OSM observations are modelled here)

The URL state codec is not a Rust crate. The live implementation is TypeScript
in `apps/web/src/state/planner-url-state.ts`.

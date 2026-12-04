# Web Engine Bridge

This folder is for the browser-side interface to the shared route engine.

Expected responsibilities:

- calling wasm bindings
- message contracts for workers
- translating browser requests into compact engine inputs
- exposing a stable planner gateway to the UI/state layer

Current browser-facing operations should stay narrow:

- derive trip plan
- search cities
- later: route scoring and reachability via shared Rust bindings

Keys: trips and routes are keyed by canonical city ID (`city.id`, for example
`a-coruna-es-ded13bdd`), never by display name. The engine rejects duplicate or
empty IDs and invalid coordinates when it builds the graph. The TypeScript
fallback checks duplicate IDs and coordinates. URL codecs live in `src/state/`,
not here.

Rules:

- business logic stays in Rust
- this layer should remain a thin bridge
- the UI should talk to engine ports, not to worker internals

# Web State

This folder is for canonical browser app state.

Expected responsibilities:

- trip state
- filters
- URL synchronization
- derived UI state that belongs to the browser shell
- orchestration between UI events, dataset state, and planner derivations

Current examples:

- `planner-store.ts`: trip, filters, and search orchestration
- `planner-url-state.ts`: readable hash state. Writes `#v2;t=<city_ids>;...`,
  where `t=` lists canonical city IDs. It still reads the legacy `v1` format,
  which lists display names, and migrates those names to IDs on read
  (`resolvePlannerUrlTrip`). A `v2` id missing from the dataset is looked up in
  the optional `city-id-redirects.json` map (old id -> current id, see
  `../data/city-id-redirects.ts`) before being dropped. The codec is
  TypeScript; there is no Rust URL codec.

Rules:

- the URL remains the authoritative share format
- local storage is convenience only
- UI layers should mutate planner state through explicit store methods

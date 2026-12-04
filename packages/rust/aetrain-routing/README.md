# aetrain-routing

Fastest-travel-time routing over the city graph. The public API is the
`planner` module (`src/planner.rs`), and every node and edge is keyed by
canonical city ID.

## API

```rust
use aetrain_routing::{PlannerEdgeInput, PlannerGraph, PlannerNode};

let graph = PlannerGraph::new(nodes, &edges)?; // Result<_, PlannerError>
```

- `PlannerGraph::new(nodes, edges)` builds the graph. It fails with
  `PlannerError::DuplicateCityId`, `EmptyCityId`, or `InvalidCoordinate` (non-
  finite lat/lon). Edges with an unknown endpoint or a self-loop are skipped
  and reported by `invalid_edges()` as `(from, to)` ID pairs.
- `shortest_path(from, to)` returns `Option<PlannerRouteResult>` with total
  `time` in minutes and the `path` of city IDs.
- `shortest_path_all(from)` returns travel time in minutes to every reachable
  city ID.
- `find_interesting_stops(trip, segments)` suggests cities near a planned trip
  as `PlannerSuggestion`s.
- `search_cities(query, limit)` returns matching `PlannerNode`s, ordered by
  interest and population.
- `cities()` and `edge_count()` expose the loaded graph.

Inputs carry the ID in `PlannerNode::id`. `name` is display data only and is
never used for routing.

The browser reaches this API through `aetrain-routing-wasm`
(`packages/rust/aetrain-routing-wasm`), which the web worker loads.

## Tests

```sh
cargo test -p aetrain-routing
```

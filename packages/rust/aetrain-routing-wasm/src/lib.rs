// wasm-bindgen wrapper around aetrain-routing's PlannerGraph.
// JSON-shaped interop via serde-wasm-bindgen so the JS side can keep using
// its existing dataset shapes (planner-engine.ts on the web) without bespoke
// tuple encodings. Compiled to wasm32-unknown-unknown via wasm-pack.

use aetrain_routing::planner::{
    PlannerEdgeInput, PlannerGraph as InnerGraph, PlannerNode, PlannerRouteResult,
};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

// Panic strategy: wasm32-unknown-unknown has no unwinding, so a panic always
// traps (abort semantics) regardless of the `panic` profile setting; the
// workspace release profile deliberately leaves `panic` at its default so the
// native `aetrain-pipeline` binary is unaffected. The `panic-hook` feature
// (default) routes the panic message to `console.error` before the trap, and
// the TS adapter treats a trap as a fatal engine error (worker is recreated).
// Graph construction errors are returned as `Err(JsValue)` (a string), not
// panics.
#[wasm_bindgen(start)]
pub fn install_panic_hook() {
    #[cfg(feature = "panic-hook")]
    console_error_panic_hook::set_once();
}

#[derive(Debug, Deserialize, Serialize)]
pub struct PlannerNodeJs {
    pub id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub country: String,
    pub population: u64,
    pub interest: u8,
    /// Optional on the wire so older callers keep working.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct PlannerEdgeJs {
    pub from: String,
    pub to: String,
    pub minutes: u32,
    /// Embedded changes (`change_count_estimate`, unknown as 0). Optional so
    /// older callers that only send `{from, to, minutes}` keep working.
    #[serde(default)]
    pub changes: u8,
}

#[derive(Debug, Serialize)]
pub struct PlannerRouteResultJs {
    pub time: u32,
    pub path: Vec<String>,
    pub cost: u32,
    pub changes: u32,
    #[serde(rename = "legChanges")]
    pub leg_changes: Vec<u8>,
}

#[derive(Debug, Deserialize)]
pub struct PlannerSegmentInputJs {
    pub time: u32,
    pub path: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct PlannerSuggestionJs {
    pub id: String,
    #[serde(rename = "afterStop")]
    pub after_stop: usize,
    #[serde(rename = "detourMin")]
    pub detour_min: u32,
}

fn planner_nodes(nodes: Vec<PlannerNodeJs>) -> Vec<PlannerNode> {
    nodes
        .into_iter()
        .map(|n| PlannerNode {
            id: n.id,
            name: n.name,
            lat: n.lat,
            lon: n.lon,
            country: n.country,
            population: n.population,
            interest: n.interest,
            aliases: n.aliases,
        })
        .collect()
}

#[wasm_bindgen]
pub struct PlannerGraph {
    inner: InnerGraph,
}

#[wasm_bindgen]
impl PlannerGraph {
    #[wasm_bindgen(constructor)]
    pub fn new(nodes_js: JsValue, edges_js: JsValue) -> Result<PlannerGraph, JsValue> {
        let nodes: Vec<PlannerNodeJs> =
            serde_wasm_bindgen::from_value(nodes_js).map_err(into_js_error)?;
        let edges: Vec<PlannerEdgeJs> =
            serde_wasm_bindgen::from_value(edges_js).map_err(into_js_error)?;

        let inner_nodes = planner_nodes(nodes);
        let inner_edges: Vec<PlannerEdgeInput> = edges
            .into_iter()
            .map(|e| PlannerEdgeInput {
                from: e.from,
                to: e.to,
                minutes: e.minutes,
                changes: e.changes,
            })
            .collect();

        let inner = InnerGraph::new(inner_nodes, &inner_edges)
            .map_err(|err| JsValue::from_str(&err.to_string()))?;
        Ok(PlannerGraph { inner })
    }

    /// One typed-array copy for all [from, to, minutes, changes] rows.
    #[wasm_bindgen(js_name = fromIndexed)]
    pub fn from_indexed(nodes_js: JsValue, rows: &[u32]) -> Result<PlannerGraph, JsValue> {
        let nodes = serde_wasm_bindgen::from_value(nodes_js).map_err(into_js_error)?;
        let (edges, remainder) = rows.as_chunks::<4>();
        if !remainder.is_empty() {
            return Err(JsValue::from_str("incomplete indexed route"));
        }
        let inner = InnerGraph::from_indexed(planner_nodes(nodes), edges)
            .map_err(|err| JsValue::from_str(&err.to_string()))?;
        Ok(PlannerGraph { inner })
    }

    #[wasm_bindgen(js_name = cityCount)]
    pub fn city_count(&self) -> usize {
        self.inner.cities().len()
    }

    #[wasm_bindgen(js_name = edgeCount)]
    pub fn edge_count(&self) -> usize {
        self.inner.edge_count()
    }

    /// Dropped edges as an array of `[from, to]` id pairs.
    #[wasm_bindgen(js_name = invalidEdges)]
    pub fn invalid_edges(&self) -> Result<JsValue, JsValue> {
        serde_wasm_bindgen::to_value(self.inner.invalid_edges()).map_err(into_js_error)
    }

    /// Sets the transfer penalty (minutes per change). 0, the default, keeps
    /// the pure fastest-minutes behaviour.
    #[wasm_bindgen(js_name = setTransferPenalty)]
    pub fn set_transfer_penalty(&mut self, penalty_min: u32) {
        self.inner = self.inner.clone().with_transfer_penalty(penalty_min);
    }

    #[wasm_bindgen(js_name = shortestPath)]
    pub fn shortest_path(&self, from: &str, to: &str) -> Result<JsValue, JsValue> {
        let result = self.inner.shortest_path(from, to);
        let mapped = result.map(|r| PlannerRouteResultJs {
            time: r.time,
            path: r.path,
            cost: r.cost,
            changes: r.changes,
            leg_changes: r.leg_changes,
        });
        serde_wasm_bindgen::to_value(&mapped).map_err(into_js_error)
    }

    #[wasm_bindgen(js_name = shortestPathAll)]
    pub fn shortest_path_all(&self, from: &str) -> Result<JsValue, JsValue> {
        let map = self.inner.shortest_path_all(from);
        // Serializer default emits a Map for HashMap; JS callers expect a
        // plain object keyed by canonical city id. Use the object serializer.
        let serializer = serde_wasm_bindgen::Serializer::new().serialize_maps_as_objects(true);
        map.serialize(&serializer).map_err(into_js_error)
    }

    #[wasm_bindgen(js_name = findInterestingStops)]
    pub fn find_interesting_stops(
        &self,
        trip_js: JsValue,
        segments_js: JsValue,
    ) -> Result<JsValue, JsValue> {
        let trip: Vec<String> = serde_wasm_bindgen::from_value(trip_js).map_err(into_js_error)?;
        let segments: Vec<PlannerSegmentInputJs> =
            serde_wasm_bindgen::from_value(segments_js).map_err(into_js_error)?;
        let inner_segments: Vec<PlannerRouteResult> = segments
            .into_iter()
            .map(|s| PlannerRouteResult::from_minutes(s.time, s.path))
            .collect();
        let suggestions = self.inner.find_interesting_stops(&trip, &inner_segments);
        let js_suggestions: Vec<PlannerSuggestionJs> = suggestions
            .into_iter()
            .map(|s| PlannerSuggestionJs {
                id: s.id,
                after_stop: s.after_stop,
                detour_min: s.detour_min,
            })
            .collect();
        serde_wasm_bindgen::to_value(&js_suggestions).map_err(into_js_error)
    }

    #[wasm_bindgen(js_name = searchCities)]
    pub fn search_cities(&self, query: &str, limit: usize) -> Result<JsValue, JsValue> {
        let results = self.inner.search_cities(query, limit);
        let js_results: Vec<PlannerNodeJs> = results
            .into_iter()
            .map(|n| PlannerNodeJs {
                id: n.id,
                name: n.name,
                lat: n.lat,
                lon: n.lon,
                country: n.country,
                population: n.population,
                interest: n.interest,
                // Search hits are resolved by id on the JS side; skip the payload.
                aliases: Vec::new(),
            })
            .collect();
        serde_wasm_bindgen::to_value(&js_results).map_err(into_js_error)
    }
}

fn into_js_error(err: serde_wasm_bindgen::Error) -> JsValue {
    JsValue::from_str(&err.to_string())
}

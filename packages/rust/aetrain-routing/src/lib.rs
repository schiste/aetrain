//! Routing for Aetrain. The public API is the [`planner`] module, keyed by
//! canonical city ids.

pub mod planner;

pub use planner::{
    PlannerEdgeInput, PlannerError, PlannerGraph, PlannerNode, PlannerRouteResult,
    PlannerSuggestion,
};

// Small fixture graph plus the results every planner engine must produce for
// it. planner-core.test.ts asserts planner-core against EXPECTED_RESULTS; the
// Rust PlannerGraph mirrors the same graph/expectations in
// packages/rust/aetrain-routing (planner.rs tests) and the wasm engine is
// exercised end-to-end by e2e/wasm-engine.spec.ts, so a divergence between
// engines shows up as a failure in at least one suite.
//
// Cities are keyed by canonical id. Two cities intentionally share the
// display base name "Baden" to pin down that ids, not names, are the identity.

import type { PlannerCity, RoutePair } from "../types/planner-dataset.ts";

export const PARITY_CITIES: PlannerCity[] = [
  { id: "paris-fr-aa11", name: "Paris", country: "France", interest: 9, lat: 48.8566, lon: 2.3522, pop: 2_100_000 },
  { id: "lyon-fr-bb22", name: "Lyon", country: "France", interest: 8, lat: 45.764, lon: 4.8357, pop: 515_000 },
  { id: "dijon-fr-cc33", name: "Dijon", country: "France", interest: 7, lat: 47.322, lon: 5.0415, pop: 156_000 },
  { id: "marseille-fr-dd44", name: "Marseille", country: "France", interest: 8, lat: 43.2965, lon: 5.3698, pop: 870_000 },
  { id: "aix-fr-ee55", name: "Aix-en-Provence", country: "France", interest: 6, lat: 43.5297, lon: 5.4474, pop: 148_000 },
  { id: "baden-de-ff66", name: "Baden (Germany)", country: "Germany", interest: 5, lat: 48.76, lon: 8.24, pop: 50_000 },
  { id: "baden-ch-gg77", name: "Baden (Switzerland)", country: "Switzerland", interest: 5, lat: 47.47, lon: 8.31, pop: 19_000 },
  { id: "zurich-ch-hh88", name: "Zürich", country: "Switzerland", interest: 9, lat: 47.3769, lon: 8.5417, pop: 420_000 },
  { id: "island-is-ii99", name: "Reykjavik", country: "Iceland", interest: 5, lat: 64.1466, lon: -21.9426, pop: 130_000 }
];

export const PARITY_ROUTE_PAIRS: RoutePair[] = [
  { from: "paris-fr-aa11", to: "lyon-fr-bb22", minutes: 120 },
  { from: "paris-fr-aa11", to: "dijon-fr-cc33", minutes: 95 },
  { from: "dijon-fr-cc33", to: "lyon-fr-bb22", minutes: 70 },
  { from: "lyon-fr-bb22", to: "marseille-fr-dd44", minutes: 105 },
  { from: "marseille-fr-dd44", to: "aix-fr-ee55", minutes: 15 },
  { from: "baden-ch-gg77", to: "zurich-ch-hh88", minutes: 25 },
  { from: "baden-de-ff66", to: "zurich-ch-hh88", minutes: 180 },
  // Parallel edge: the cheaper of the two must win.
  { from: "paris-fr-aa11", to: "lyon-fr-bb22", minutes: 200 }
];

export const PARITY_EXPECTED = {
  parisToMarseille: {
    time: 225,
    path: ["paris-fr-aa11", "lyon-fr-bb22", "marseille-fr-dd44"]
  },
  parisToAix: {
    time: 240,
    path: ["paris-fr-aa11", "lyon-fr-bb22", "marseille-fr-dd44", "aix-fr-ee55"]
  },
  // Two cities share the base name "Baden"; routing is by id.
  badenDeToBadenCh: {
    time: 205,
    path: ["baden-de-ff66", "zurich-ch-hh88", "baden-ch-gg77"]
  },
  distancesFromParis: {
    "paris-fr-aa11": 0,
    "lyon-fr-bb22": 120,
    "dijon-fr-cc33": 95,
    "marseille-fr-dd44": 225,
    "aix-fr-ee55": 240
  },
  // Sorted by interest DESC, population DESC, name ASC (then id).
  searchBaden: ["baden-de-ff66", "baden-ch-gg77"],
  searchZurichDiacritics: ["zurich-ch-hh88"],
  searchFrance: ["paris-fr-aa11", "marseille-fr-dd44", "lyon-fr-bb22"],
  // Trip Paris -> Marseille routes through Lyon (interest 8): suggested with
  // zero detour. Dijon (interest 7) is too far from the corridor midpoint.
  suggestionsParisMarseille: [
    { id: "lyon-fr-bb22", afterStop: 0, detourMin: 0 }
  ]
} as const;

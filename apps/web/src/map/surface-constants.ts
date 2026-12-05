import { boundsCenter, type MapView } from "./camera-model.ts";

export const DEFAULT_VIEW: MapView = {
  ...boundsCenter({
    west: -11,
    east: 35,
    south: 34,
    north: 72
  }),
  zoom: 5
};
export const EUROPE_BOUNDS = {
  west: -11,
  east: 35,
  south: 34,
  north: 72
};
export const MAX_CANVAS_PIXEL_RATIO = 3;
export const MIN_CANVAS_PIXEL_RATIO = 1.5;
export const MIN_ZOOM = 3;
export const MAX_ZOOM = 15;
export const EUROPE_VIEW_PADDING_PX = 32;
export const VIEW_CHANGE_COMMIT_DELAY_MS = 140;
export const ZOOM_SETTLE_DELAY_MS = 120;
export const PAN_SETTLE_DELAY_MS = 120;
export const HOT_RENDER_INFO_INTERVAL_MS = 350;
// Sampling interval for the per-frame layer/render metrics (landmass,
// network, route, map-render) on the hot gesture path. During a sustained
// pan/zoom these four fire every rAF frame (~240 events/sec); the diagnostics
// store is a single 5000-entry FIFO across all levels, so a few seconds of
// panning would otherwise evict the boot/info timeline. ~4 samples/sec is
// dense enough to characterize a gesture without burying it.
export const HOT_RENDER_METRIC_INTERVAL_MS = 250;
// Multiplicative half-width of the population fade band around the live
// threshold: a city is fully opaque at pop >= threshold × ratio, invisible
// at pop <= threshold ÷ ratio, and smoothsteps (in log space) between. 1.6×
// means the ramp spans roughly threshold/1.6 .. threshold×1.6 — about ±0.7
// zoom levels of the auto curve (which ~halves per level), so a single
// wheel notch slides a fading city through ~50% opacity instead of
// collapsing the band into one rAF frame. Combined with the fade-tail /
// LOD-budget decoupling in buildRenderPlan, this is what makes the fade
// visible across a multi-notch gesture rather than appearing only at settle.
export const CITY_POP_FADE_RATIO = 1.6;
export const OCEAN_FILL_COLOR = "#0f1729";
export const LANDMASS_FILL_COLOR = "#151d2e";
// Countries the dataset does not cover yet: darker fill plus a faint diagonal
// hatch, so "no data here" reads differently from "no rail network".
export const UNCOVERED_LANDMASS_FILL_COLOR = "#0e1424";
export const UNCOVERED_HATCH_COLOR = "rgba(148, 163, 184, 0.16)";
export const UNCOVERED_HATCH_SIZE_PX = 8;
export const WHEEL_PIXELS_PER_ZOOM_LEVEL = 120;
export const BUTTON_ZOOM_DELTA = 0.35;
// Per-frame edge cap applied ONLY during an active gesture, when the
// network redraws every frame on the hot wheel/pan path. We cap the edge
// *count* rather than simplifying each edge's geometry: edgeRefs is sorted
// by renderPriority, so the highest-priority (trunk) lines are drawn first
// and keep their real polylines through the gesture, while low-priority
// rural capillaries are deferred to the settle redraw. This bounds the
// worst-case continental-zoom frame (~25k edges) without ever flattening a
// line to a straight endpoint chord. At rest the cap is lifted (Infinity).
export const INTERACTION_NETWORK_EDGE_BUDGET = 7000;

// Straight-line suspect-edge thresholds. An edge is hidden from the
// background network when BOTH conditions hold:
//   - chord (from→to in mercator world units) > LONG threshold
//   - path/chord ratio                          < STRAIGHT threshold
// World units are normalized mercator (1.0 = world circumference at
// equator ≈ 40,075 km). At ~50°N (Northern Europe) cos(lat) ≈ 0.64,
// so 0.005 world units ≈ 130 km of ground distance. Real rail between
// major hubs has ratios of 1.05–1.30; values under 1.02 are almost
// always upstream straight-line interpolations rather than authored
// shape data — see why we still see so many in commit message for
// the change that introduced these constants.
//
// Tuned conservatively so short legitimate straight runs (commuter
// segments, tunnel approaches, dead-flat coastal track) survive.
export const STRAIGHT_LINE_MIN_CHORD_WORLD = 0.005;
export const STRAIGHT_LINE_MAX_PATH_CHORD_RATIO = 1.02;
export const STATION_LAYER_MIN_ZOOM = 8.4;
export const STATION_LAYER_FULL_ZOOM = 9.7;
export const STATION_DOT_RADIUS_PX = 1.7;
export const ARRIVAL_PULSE_DURATION_MS = 600;
export const ARRIVAL_PULSE_MIN_RADIUS_PX = 8;
export const ARRIVAL_PULSE_MAX_RADIUS_PX = 28;
// Continuous seed-pulse drawn around the highest-interest visible city
// while the trip is empty. One full sin cycle per period; the loop ends
// the moment a stop is added or the city scrolls out of view.
export const SEED_PULSE_PERIOD_MS = 2200;
export const SEED_PULSE_MIN_RADIUS_PX = 10;
export const SEED_PULSE_MAX_RADIUS_PX = 22;

// --- Runtime place layers (service-places + registry-places) ---
//
// Service-places are replacement_bus_stop dots revealed only where the
// rail-edge geometry beneath them has actually streamed in (progressive
// reveal, mirroring the network reveal). They read as subordinate to cities:
// a small cyan dot, gated to the same zoom band as the station layer so they
// don't clutter the continental view. Registry-places are the handful of
// standalone authority municipalities — drawn as a hollow violet ring so they
// read as "place of record", not a bus stop, and surfaced a bit earlier since
// there are only a few and each adds genuinely new geography.
export const SERVICE_PLACE_LAYER_MIN_ZOOM = STATION_LAYER_MIN_ZOOM;
export const SERVICE_PLACE_LAYER_FULL_ZOOM = STATION_LAYER_FULL_ZOOM;
export const SERVICE_PLACE_DOT_RADIUS_PX = 1.4;
export const SERVICE_PLACE_COLOR = "#06b6d4";
export const REGISTRY_PLACE_LAYER_MIN_ZOOM = 5;
export const REGISTRY_PLACE_LAYER_FULL_ZOOM = 6.4;
export const REGISTRY_PLACE_RING_RADIUS_PX = 3.6;
export const REGISTRY_PLACE_COLOR = "#a78bfa";

// World-space proximity radius for "this service-place sits on a loaded rail
// route". Also the cell size of the segment hash grid, so a place only ever
// needs to look in its own cell + 8 neighbours to find every segment within
// the radius. World units are normalized mercator (1.0 ≈ 40,075 km at the
// equator); at ~50°N cos(lat) ≈ 0.64, so 0.0004 ≈ 10 km of ground distance.
// TODO(human): tune this — it decides how tightly a stop must hug the line
// before it lights up. Too large and stops bleed onto unrelated parallel
// corridors; too small and a stop slightly off its slightly-decimated edge
// geometry never reveals.
export const PLACE_REVEAL_RADIUS_WORLD = 0.0004;

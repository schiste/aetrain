import test from "node:test";
import assert from "node:assert/strict";

import { buildSegmentTooltipHtml, buildTooltipHtml } from "./surface-tooltip-html.ts";
import type { MapPlannerState, RouteSegmentRender, VisibleCity } from "./surface-types.ts";

const escapeHtml = (value: unknown): string =>
  String(value).replace(/[&<>"']/g, (ch) => `&#${ch.charCodeAt(0)};`);
const formatMinutes = (minutes: number | null | undefined): string => `${minutes}min`;
const formatPopulation = (population: number): string => `${population / 1000}k`;

function state(trip: string[]): MapPlannerState {
  return {
    distFromLast: {},
    filterInterest: 5,
    filterPop: 100,
    legDynMax: 1440,
    legMax: 1440,
    legMin: 0,
    popFilterManual: false,
    searchQuery: "",
    segments: [],
    trip
  };
}

function hit(name: string, travelTime?: number): VisibleCity {
  return {
    city: { id: "c1", name, lat: 0, lon: 0, country: "Fr<ance>", pop: 2_000_000, interest: 8 },
    fadeOpacity: 1,
    inTrip: false,
    inRoutePath: false,
    radius: 4,
    style: { color: "#fff", fillColor: "#fff", fillOpacity: 1, opacity: 1, radius: 4, weight: 1 },
    travelTime,
    x: 0,
    y: 0
  };
}

test("city tooltip escapes dynamic values and uses classes instead of style attributes", () => {
  const html = buildTooltipHtml(
    hit("<img src=x onerror=alert(1)>"),
    state([]),
    escapeHtml,
    formatMinutes,
    formatPopulation,
    (id) => id
  );
  assert.ok(!html.includes("<img"), "raw markup must be escaped");
  assert.ok(html.includes("&#60;img"));
  assert.ok(html.includes("Fr&#60;ance&#62;"));
  assert.ok(!/style\s*=/.test(html), "no inline style attributes (CSP)");
  assert.ok(html.includes('class="ae-map-tooltip__muted"'));
  assert.ok(html.includes("★★★★★★★★ 8/10"));
});

test("city tooltip shows travel time only for non-trip cities when a trip exists", () => {
  const args = [escapeHtml, formatMinutes, formatPopulation, (id: string) => `City ${id}`] as const;
  const withTime = buildTooltipHtml(hit("Lyon", 95), state(["a"]), ...args);
  assert.ok(withTime.includes("95min from City a"));
  const off = { ...state(["a"]), showTravelTimes: false };
  assert.ok(!buildTooltipHtml(hit("Lyon", 95), off, ...args).includes("95min"));
  assert.ok(withTime.includes("ae-map-tooltip__ok"));
  assert.ok(!buildTooltipHtml(hit("Lyon", 95), state([]), ...args).includes("from"));
  assert.ok(!buildTooltipHtml(hit("Lyon", 95), state(["c1"]), ...args).includes("from"));
  assert.ok(!buildTooltipHtml(hit("Lyon", Infinity), state(["a"]), ...args).includes("from"));
});

test("segment tooltip is 1-based, escaped, pluralises stops and has no style attributes", () => {
  const segment = (points: number): RouteSegmentRender => ({
    index: 1,
    from: "A&B",
    to: "C",
    minutes: 125,
    points: Array.from({ length: points }, (_, i) => ({ x: i, y: i })),
    midpoint: { x: 0, y: 0 }
  });
  const two = buildSegmentTooltipHtml(segment(2), escapeHtml, formatMinutes);
  assert.ok(two.includes("A&#38;B"));
  assert.ok(two.includes("Segment 2"));
  assert.ok(two.includes("125min"));
  assert.ok(!two.includes("intermediate"));
  assert.ok(buildSegmentTooltipHtml(segment(3), escapeHtml, formatMinutes).includes("1 intermediate stop<"));
  assert.ok(buildSegmentTooltipHtml(segment(5), escapeHtml, formatMinutes).includes("3 intermediate stops"));
  assert.ok(!/style\s*=/.test(two));
  assert.ok(two.includes("ae-map-tooltip__hint"));
});

import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import {
  DEFAULT_POLICY,
  evaluate,
  CROSS_BORDER_GATE_ID,
  evaluateCrossBorder,
  evaluateFreshness,
  evaluatePipelineGates,
  evaluateRegression,
  formatDay,
  loadPreviousCities,
  parseDay,
  renderSummary,
  scanServiceFreshness
} from "./check-dataset-gates.mjs";

const gate = (gate_id, actual, target, status) => ({ gate_id, metric: gate_id, actual, target, status });
const status = (checks, id) => checks.find((c) => c.id === id)?.status;

test("parseDay accepts both date forms and rejects junk", () => {
  assert.equal(parseDay("20261205"), parseDay("2026-12-05"));
  assert.equal(formatDay(parseDay("20261205")), "2026-12-05");
  assert.equal(parseDay("nope"), null);
  assert.equal(parseDay(null), null);
});

test("pipeline gates: pass, hard fail, advisory, ceiling", () => {
  const gates = [
    gate("duplicate_count_zero", 0, "== 0", "pass"),
    gate("alias_cross_country_match_count_zero", 2, "== 0", "fail"),
    gate("residual_zz_city_count", 360, "< 250", "fail"),
    gate("residual_station_like_city_count", 200, "< 100", "fail"),
    gate("route_like_city_unresolved_count", 12, "< 10", "fail")
  ];
  const policy = {
    ...DEFAULT_POLICY,
    advisory_gates: ["route_like_city_unresolved_count"],
    gate_ceilings: { residual_zz_city_count: { max: 400 }, residual_station_like_city_count: { max: 150 } }
  };
  const checks = evaluatePipelineGates(gates, policy);
  assert.equal(status(checks, "pipeline:duplicate_count_zero"), "pass");
  assert.equal(status(checks, "pipeline:alias_cross_country_match_count_zero"), "fail");
  assert.equal(status(checks, "pipeline:residual_zz_city_count"), "warn");
  assert.equal(status(checks, "pipeline:residual_station_like_city_count"), "fail");
  assert.equal(status(checks, "pipeline:route_like_city_unresolved_count"), "warn");
});

test("pipeline gates: required gates must be present and cannot be relaxed", () => {
  const policy = {
    ...DEFAULT_POLICY,
    required_gates: ["degenerate_route_geometry_count_zero", "domestic_straight_line_fallback_count_zero"],
    advisory_gates: ["degenerate_route_geometry_count_zero"],
    gate_ceilings: { degenerate_route_geometry_count_zero: { max: 5000 } }
  };
  const failing = evaluatePipelineGates(
    [
      gate("degenerate_route_geometry_count_zero", 3, "== 0", "fail"),
      gate("domestic_straight_line_fallback_count_zero", 0, "== 0", "pass")
    ],
    policy
  );
  assert.equal(status(failing, "pipeline:degenerate_route_geometry_count_zero"), "fail");
  assert.equal(status(failing, "pipeline:domestic_straight_line_fallback_count_zero"), "pass");
  const missing = evaluatePipelineGates([gate("domestic_straight_line_fallback_count_zero", 0, "== 0", "pass")], policy);
  assert.equal(status(missing, "pipeline:degenerate_route_geometry_count_zero"), "fail");
  const passing = evaluatePipelineGates(
    [
      gate("degenerate_route_geometry_count_zero", 0, "== 0", "pass"),
      gate("domestic_straight_line_fallback_count_zero", 0, "== 0", "pass")
    ],
    policy
  );
  assert.ok(passing.every((check) => check.status === "pass"));
});

test("freshness: 14 day horizon boundary, exemption, undated source", () => {
  const today = parseDay("2026-12-05");
  const sources = new Map([
    ["ok", { last: "20261219", patterns: 3 }], // exactly today + 14
    ["short", { last: "20261218", patterns: 3 }], // today + 13
    ["exempt", { last: "20260101", patterns: 1 }],
    ["undated", { last: null, patterns: 2 }]
  ]);
  const policy = { ...DEFAULT_POLICY, service_horizon_exempt_sources: ["exempt"] };
  const checks = evaluateFreshness(sources, policy, today);
  assert.equal(status(checks, "freshness:ok"), "pass");
  assert.equal(status(checks, "freshness:short"), "fail");
  assert.equal(status(checks, "freshness:exempt"), "warn");
  assert.equal(status(checks, "freshness:undated"), "fail");
});

test("freshness: dated exemption applies through `until`, then lapses", () => {
  const sources = new Map([["late", { last: "20261212", patterns: 4 }]]);
  const policy = {
    ...DEFAULT_POLICY,
    service_horizon_exempt_sources: [
      { source_id: "late", until: "2026-12-31", reason: "next timetable not yet published" }
    ]
  };
  assert.equal(status(evaluateFreshness(sources, policy, parseDay("2026-12-31")), "freshness:late"), "warn");
  assert.equal(status(evaluateFreshness(sources, policy, parseDay("2027-01-01")), "freshness:late"), "fail");
  assert.throws(() =>
    evaluateFreshness(sources, { ...DEFAULT_POLICY, service_horizon_exempt_sources: [{ until: "2026-12-31" }] }, 0)
  );
});

test("freshness: no sources at all fails", () => {
  const checks = evaluateFreshness(new Map(), DEFAULT_POLICY, parseDay("2026-12-05"));
  assert.equal(status(checks, "freshness:service-sources"), "fail");
});

test("scanServiceFreshness streams pretty and compact JSON across chunk boundaries", async () => {
  const dir = mkdtempSync(join(tmpdir(), "gates-"));
  try {
    const patterns = [];
    for (let i = 0; i < 4000; i += 1) {
      patterns.push({
        pattern_id: `p${i}`,
        source_id: i % 2 === 0 ? "de-gtfs" : "fr-gtfs",
        first_service_date: "20260101",
        last_service_date: i === 1234 ? null : `2027${String((i % 12) + 1).padStart(2, "0")}15`,
        stops: [{ stop_index: 0, display_name: "x" }]
      });
    }
    const doc = { schema_version: 1, patterns };
    const pretty = join(dir, "pretty.json");
    const compact = join(dir, "compact.json");
    writeFileSync(pretty, JSON.stringify(doc, null, 2));
    writeFileSync(compact, JSON.stringify(doc));
    for (const file of [pretty, compact]) {
      const map = await scanServiceFreshness(file, 997); // tiny chunks split tokens
      assert.equal(map.get("de-gtfs").patterns, 2000);
      assert.equal(map.get("fr-gtfs").patterns, 2000);
      assert.equal(map.get("de-gtfs").last, "20271115");
      assert.equal(map.get("fr-gtfs").last, "20271215");
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("cross-border: promoted corridor must be ready and fully resolved", () => {
  const authorities = [
    { corridor_id: "FR-BE", promoted: true, customer_facing: true, customer_facing_ready: true, customer_facing_blockers: [], cross_border_unresolved_count: 0 },
    { corridor_id: "FR-DE", promoted: true, customer_facing: true, customer_facing_ready: false, customer_facing_blockers: ["gap"], cross_border_unresolved_count: 0 },
    { corridor_id: "FR-LU", promoted: true, customer_facing: false, cross_border_unresolved_count: 3 },
    { corridor_id: "NL-DE", promoted: false, customer_facing: false, cross_border_unresolved_count: 9 }
  ];
  const policy = { ...DEFAULT_POLICY, required_corridors: ["FR-BE", "BE-NL"] };
  const checks = evaluateCrossBorder(authorities, null, policy);
  assert.equal(status(checks, "corridor:FR-BE"), "pass");
  assert.equal(status(checks, "corridor:FR-DE"), "fail");
  assert.equal(status(checks, "corridor:FR-LU"), "fail");
  assert.equal(status(checks, "corridor:NL-DE"), undefined);
  assert.equal(status(checks, "corridor:BE-NL"), "fail");
});

// Mirrors PipelineCrossBorderReport (cross_border.rs) as written to
// quality/cross-border-connectivity.json.
const corridorRow = (a, b, edge_count, expected, both_countries_present, status) => ({
  country_a: a, country_b: b, edge_count, city_pair_count: edge_count, expected,
  both_countries_present, connected_directly: edge_count > 0, connected_via_graph: false, status
});
const connectivity = () => ({
  total_edge_count: 100,
  cross_border_edge_count: 5,
  cross_border_edge_share_permille: 50,
  present_country_count: 3,
  expected_corridor_checked_count: 2,
  expected_corridor_missing_count: 1,
  ignored_expected_corridors: ["bogus"],
  corridors: [
    corridorRow("DE", "FR", 4, true, true, "connected"),
    corridorRow("AT", "DE", 0, true, true, "missing"),
    corridorRow("NO", "SE", 0, true, false, "skipped_country_absent"),
    corridorRow("BE", "FR", 1, false, true, "connected")
  ]
});

test("cross-border connectivity: missing expected corridor follows the gate mode", () => {
  const failing = evaluateCrossBorder([], connectivity(), DEFAULT_POLICY, { status: "fail" });
  assert.equal(status(failing, "cross-border:AT-DE"), "fail");
  assert.equal(status(failing, "cross-border:DE-FR"), "pass");
  assert.equal(status(failing, "cross-border:NO-SE"), undefined, "absent country is not checked");
  assert.equal(status(failing, "cross-border:BE-FR"), undefined, "unexpected corridors are not checked");
  assert.equal(status(failing, "cross-border:ignored:bogus"), "warn");

  assert.equal(status(evaluateCrossBorder([], connectivity(), DEFAULT_POLICY, { status: "warn" }), "cross-border:AT-DE"), "warn");
  assert.equal(status(evaluateCrossBorder([], connectivity(), DEFAULT_POLICY, undefined), "cross-border:AT-DE"), "warn");
});

test("evaluate reads quality/cross-border-connectivity.json and the pipeline gate", async () => {
  const dir = mkdtempSync(join(tmpdir(), "gates-xb-"));
  const run = () => evaluate({ targetRoot: dir, policy: DEFAULT_POLICY, today: "2026-12-05", previousRuntime: null });
  try {
    const xbGate = (st) => gate(CROSS_BORDER_GATE_ID, 1, "== 0", st);
    fixture(dir, { gates: [xbGate("fail")], lastDate: "20270301" });
    writeFileSync(join(dir, "quality", "cross-border-connectivity.json"), JSON.stringify(connectivity()));
    const bad = await run();
    assert.equal(bad.ok, false);
    assert.equal(status(bad.checks, "cross-border:AT-DE"), "fail");

    fixture(dir, { gates: [xbGate("warn")], lastDate: "20270301" });
    writeFileSync(join(dir, "quality", "cross-border-connectivity.json"), JSON.stringify(connectivity()));
    const warned = await run();
    assert.equal(warned.ok, true);
    assert.equal(status(warned.checks, "cross-border:AT-DE"), "warn");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("loadPreviousCities reads cities.json, else expands boot.json", () => {
  const dir = mkdtempSync(join(tmpdir(), "gates-prev-"));
  try {
    assert.equal(loadPreviousCities(dir), null);
    writeFileSync(join(dir, "boot.json"), JSON.stringify({
      version: 1, countries: ["DE", "FR"],
      cities: { count: 3, id: ["a", "b", "c"], country: [1, 0, 1] }
    }));
    assert.deepEqual(loadPreviousCities(dir).map((c) => c.country_code), ["FR", "DE", "FR"]);
    writeFileSync(join(dir, "cities.json"), JSON.stringify([{ city_id: "x", country_code: "ES" }]));
    assert.deepEqual(loadPreviousCities(dir), [{ city_id: "x", country_code: "ES" }]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("regression: total and per-country city drops", () => {
  const previous = [
    ...Array.from({ length: 100 }, () => ({ country_code: "FR" })),
    ...Array.from({ length: 30 }, () => ({ country_code: "DE" })),
    ...Array.from({ length: 5 }, () => ({ country_code: "LU" }))
  ];
  const ok = evaluateRegression(previous, [
    { country_code: "FR", city_count: 100 },
    { country_code: "DE", city_count: 30 },
    { country_code: "LU", city_count: 0 }
  ], DEFAULT_POLICY);
  assert.equal(status(ok, "regression:total-cities"), "pass");
  assert.equal(status(ok, "regression:country-LU"), undefined, "small countries are not compared");

  const bad = evaluateRegression(previous, [
    { country_code: "FR", city_count: 100 },
    { country_code: "DE", city_count: 10 }
  ], DEFAULT_POLICY);
  assert.equal(status(bad, "regression:country-DE"), "fail");
  assert.equal(status(bad, "regression:total-cities"), "fail");

  assert.equal(evaluateRegression(null, [], DEFAULT_POLICY)[0].status, "warn");
});

function fixture(dir, { gates, lastDate }) {
  const quality = join(dir, "quality");
  mkdirSync(quality, { recursive: true });
  mkdirSync(join(dir, "canonical"), { recursive: true });
  const country = { country_code: "FR", city_count: 10, station_like_city_count: 1, zz_city_count: 0, wikidata_city_count: 5, population_city_count: 4 };
  writeFileSync(join(quality, "quality-report.json"), JSON.stringify({
    gate_results: gates,
    ingest_drop_report: { gtfs_invalid_coordinate_row_count: 4 },
    country_quality: [country]
  }));
  writeFileSync(join(quality, "country-quality.json"), JSON.stringify([country]));
  writeFileSync(join(dir, "canonical", "services.json"), JSON.stringify({
    schema_version: 1,
    patterns: [{ source_id: "fr-gtfs", last_service_date: lastDate, stops: [] }]
  }));
}

test("evaluate end to end: passes with fresh data, fails with expired timetable or failed gate", async () => {
  const dir = mkdtempSync(join(tmpdir(), "gates-e2e-"));
  const run = () => evaluate({ targetRoot: dir, policy: DEFAULT_POLICY, today: "2026-12-05", previousRuntime: null });
  try {
    fixture(dir, { gates: [gate("duplicate_count_zero", 0, "== 0", "pass")], lastDate: "20270301" });
    const good = await run();
    assert.equal(good.ok, true);
    assert.match(renderSummary(good), /PASSED/);
    assert.match(renderSummary(good), /\| FR \| 10 \|/);

    fixture(dir, { gates: [gate("duplicate_count_zero", 0, "== 0", "pass")], lastDate: "20261210" });
    const expired = await run();
    assert.equal(expired.ok, false);
    assert.equal(status(expired.checks, "freshness:fr-gtfs"), "fail");
    assert.match(renderSummary(expired), /FAILED/);

    fixture(dir, { gates: [gate("duplicate_count_zero", 3, "== 0", "fail")], lastDate: "20270301" });
    assert.equal((await run()).ok, false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("evaluate fails when the quality report is missing", async () => {
  const dir = mkdtempSync(join(tmpdir(), "gates-missing-"));
  try {
    const outcome = await evaluate({ targetRoot: dir, policy: DEFAULT_POLICY, today: "2026-12-05", previousRuntime: null });
    assert.equal(outcome.ok, false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

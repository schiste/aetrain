#!/usr/bin/env node
// check-dataset-gates.mjs
// -----------------------------------------------------------------------------
// Release gate for a freshly built dataset. Reads the quality reports the
// pipeline wrote for one build target and exits non-zero when any HARD gate
// fails, so the scheduled data refresh never publishes a regression.
//
//   node scripts/check-dataset-gates.mjs --target-root <dir> [options]
//
// <target-root> is data/build/stage1/<target> (it contains quality/ and
// canonical/ or runtime/web-debug/).
//
// What is checked (policy: data/manifests/refresh-gates.json):
//   1. every `gate_results` entry of quality/quality-report.json that the
//      pipeline marked "fail" is a hard failure, unless the policy relaxes it:
//        advisory_gates  gate ids reported but never blocking
//        gate_ceilings   gate id -> { max }  ratchet: pass while actual <= max
//                        (used for residual_* gates that the roadmap targets
//                        but the current dataset does not meet yet)
//        required_gates  gate ids that must be present in gate_results (a
//                        missing one is a hard failure, so a gate cannot
//                        disappear silently) and that advisory_gates and
//                        gate_ceilings cannot relax
//   2. timetable freshness: for every service source, the latest
//      `last_service_date` over its patterns must be >= today +
//      min_service_horizon_days (default 14). Sources listed in
//      service_horizon_exempt_sources are reported only; an entry may be
//      { source_id, until, reason } so the exemption lapses after `until`.
//   3. cross-border corridors: every promoted/customer-facing corridor in
//      quality/corridor-geometry-authorities.json must be customer-facing
//      ready with zero unresolved cross-border routes, and every expected
//      corridor in quality/cross-border-connectivity.json whose two countries
//      are both present must have at least one edge (status "missing" is a
//      failure when the pipeline's own gate
//      cross_border_expected_corridor_zero_edge_count_zero is "fail", a
//      warning when it is "warn" or absent, i.e. the target's gate mode).
//   4. regression guard against the previously published dataset
//      (--previous-runtime <dir with cities.json or boot.json>): total and
//      per-country city counts may not drop by more than the policy
//      percentages.
//   5. informational: ingest drop report, city data report, per-country counts.
//
// Options:
//   --target-root DIR        required
//   --policy FILE            default data/manifests/refresh-gates.json
//   --previous-runtime DIR   dir holding the published cities.json or boot.json (optional)
//   --today YYYY-MM-DD       override "today" (tests, reproducible reruns)
//   --json-out FILE          machine-readable result
//   --summary-out FILE       markdown summary (append to $GITHUB_STEP_SUMMARY)
// -----------------------------------------------------------------------------

import { createReadStream, existsSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const DEFAULT_POLICY = {
  schema_version: 1,
  min_service_horizon_days: 14,
  service_horizon_exempt_sources: [],
  advisory_gates: [],
  gate_ceilings: {},
  required_gates: [],
  max_total_city_drop_pct: 10,
  max_country_city_drop_pct: 25,
  country_drop_min_previous_cities: 20,
  required_corridors: [],
  min_service_sources: 1
};

// ---------------------------------------------------------------- utilities

const readJson = (path) => JSON.parse(readFileSync(path, "utf8"));

function readJsonIfExists(path) {
  return existsSync(path) ? readJson(path) : null;
}

/** Parse YYYYMMDD or YYYY-MM-DD into a UTC day number, or null. */
export function parseDay(value) {
  if (typeof value !== "string") return null;
  const m = /^(\d{4})-?(\d{2})-?(\d{2})$/.exec(value);
  if (!m) return null;
  const ms = Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3]));
  if (Number.isNaN(ms)) return null;
  return Math.floor(ms / 86_400_000);
}

export function formatDay(day) {
  return new Date(day * 86_400_000).toISOString().slice(0, 10);
}

const result = (id, status, detail, extra = {}) => ({ id, status, detail, ...extra });

// ------------------------------------------------------------- policy merge

export function loadPolicy(path) {
  const policy = { ...DEFAULT_POLICY };
  if (path && existsSync(path)) {
    const loaded = readJson(path);
    Object.assign(policy, loaded);
  }
  return policy;
}

// ------------------------------------------------- 1. pipeline gate results

/**
 * Apply the policy to the pipeline's own gate results.
 * Returns one check per gate: pass | fail | warn.
 */
export function evaluatePipelineGates(gateResults, policy) {
  const advisory = new Set(policy.advisory_gates ?? []);
  const ceilings = policy.gate_ceilings ?? {};
  const required = new Set(policy.required_gates ?? []);
  const present = new Set(gateResults.map((gate) => gate.gate_id));
  const missing = [...required]
    .filter((gateId) => !present.has(gateId))
    .sort()
    .map((gateId) => result(`pipeline:${gateId}`, "fail", `required gate ${gateId} is missing from gate_results`));
  const checks = gateResults.map((gate) => {
    const id = `pipeline:${gate.gate_id}`;
    const base = { metric: gate.metric, actual: gate.actual, target: gate.target };
    if (gate.status === "pass") return result(id, "pass", `${gate.metric}=${gate.actual} (${gate.target})`, base);
    // The pipeline's own "warn" (e.g. cross-border gate in warn mode) is non-blocking by design.
    if (gate.status === "warn") return result(id, "warn", `${gate.metric}=${gate.actual} violates ${gate.target} (pipeline warn)`, base);
    if (required.has(gate.gate_id)) {
      return result(id, "fail", `${gate.metric}=${gate.actual} violates ${gate.target} (required gate)`, base);
    }
    if (advisory.has(gate.gate_id)) {
      return result(id, "warn", `${gate.metric}=${gate.actual} violates ${gate.target} (advisory)`, base);
    }
    const ceiling = ceilings[gate.gate_id];
    if (ceiling && typeof ceiling.max === "number") {
      if (gate.actual <= ceiling.max) {
        return result(
          id,
          "warn",
          `${gate.metric}=${gate.actual} violates ${gate.target} but is within ratchet ceiling ${ceiling.max}`,
          { ...base, ceiling: ceiling.max }
        );
      }
      return result(
        id,
        "fail",
        `${gate.metric}=${gate.actual} exceeds ratchet ceiling ${ceiling.max} (roadmap target ${gate.target})`,
        { ...base, ceiling: ceiling.max }
      );
    }
    return result(id, "fail", `${gate.metric}=${gate.actual} violates ${gate.target}`, base);
  });
  return [...checks, ...missing];
}

// ---------------------------------------------------- 2. timetable freshness

/**
 * Stream a (possibly multi-hundred-MB) services.json and return
 * Map<source_id, { last: "YYYYMMDD"|null, patterns: number }> without parsing
 * the whole document. Relies only on `source_id` preceding that pattern's
 * `last_service_date`, which the serde struct order guarantees; stop records
 * carry neither key.
 */
export async function scanServiceFreshness(file, chunkBytes = 8 * 1024 * 1024) {
  const sources = new Map();
  const token = /"(source_id|last_service_date)"\s*:\s*(null|"[^"]*")/g;
  let current = null;
  let buffer = "";
  const consume = (text) => {
    token.lastIndex = 0;
    let lastEnd = 0;
    for (let m = token.exec(text); m !== null; m = token.exec(text)) {
      lastEnd = token.lastIndex;
      const value = m[2] === "null" ? null : m[2].slice(1, -1);
      if (m[1] === "source_id") {
        current = value;
        if (current !== null && !sources.has(current)) sources.set(current, { last: null, patterns: 0 });
        if (current !== null) sources.get(current).patterns += 1;
      } else if (current !== null && value !== null) {
        const entry = sources.get(current);
        if (entry.last === null || value > entry.last) entry.last = value;
      }
    }
    return lastEnd;
  };
  const stream = createReadStream(file, { encoding: "utf8", highWaterMark: chunkBytes });
  for await (const chunk of stream) {
    buffer += chunk;
    const lastEnd = consume(buffer);
    // keep the unmatched tail: a token may be split across chunks
    buffer = buffer.slice(Math.max(lastEnd, buffer.length - 256));
  }
  consume(buffer);
  return sources;
}

export function evaluateFreshness(sources, policy, todayDay) {
  const horizon = policy.min_service_horizon_days ?? 14;
  const minDay = todayDay + horizon;
  const exempt = activeHorizonExemptions(policy.service_horizon_exempt_sources, todayDay);
  const checks = [];
  const withDates = [...sources.entries()].filter(([, v]) => v.patterns > 0);
  if (withDates.length < (policy.min_service_sources ?? 1)) {
    checks.push(result("freshness:service-sources", "fail", `only ${withDates.length} service source(s) found`));
  }
  for (const [sourceId, info] of [...sources.entries()].sort(([a], [b]) => a.localeCompare(b))) {
    const id = `freshness:${sourceId}`;
    const lastDay = parseDay(info.last);
    if (lastDay === null) {
      checks.push(result(id, exempt.has(sourceId) ? "warn" : "fail", `no dated service in ${info.patterns} pattern(s)`, { source_id: sourceId }));
      continue;
    }
    const daysLeft = lastDay - todayDay;
    const detail = `latest service ${formatDay(lastDay)} (${daysLeft} d from today, need >= ${horizon} d)`;
    if (lastDay >= minDay) checks.push(result(id, "pass", detail, { source_id: sourceId, days_left: daysLeft }));
    else checks.push(result(id, exempt.has(sourceId) ? "warn" : "fail", detail, { source_id: sourceId, days_left: daysLeft }));
  }
  return checks;
}

/**
 * service_horizon_exempt_sources entries are either a bare source id
 * (permanent) or { source_id, until: "YYYY-MM-DD", reason }. A dated
 * exemption lapses after `until`, so a stopgap for a late upstream timetable
 * cannot outlive the reason it was added for.
 */
export function activeHorizonExemptions(entries, todayDay) {
  const active = new Set();
  for (const entry of entries ?? []) {
    if (typeof entry === "string") {
      active.add(entry);
      continue;
    }
    if (!entry || typeof entry.source_id !== "string") {
      throw new Error(`service_horizon_exempt_sources: invalid entry ${JSON.stringify(entry)}`);
    }
    if (entry.until === undefined) {
      active.add(entry.source_id);
      continue;
    }
    const untilDay = parseDay(String(entry.until));
    if (untilDay === null) {
      throw new Error(`service_horizon_exempt_sources: bad until for ${entry.source_id}: ${entry.until}`);
    }
    if (todayDay <= untilDay) active.add(entry.source_id);
  }
  return active;
}

// ------------------------------------------------------ 3. cross-border gate

export const CROSS_BORDER_GATE_ID = "cross_border_expected_corridor_zero_edge_count_zero";

/**
 * corridor-geometry-authorities.json (always present) plus the pipeline's
 * cross-border connectivity report (quality/cross-border-connectivity.json,
 * see evaluateCrossBorderConnectivity). `gateCheck` is the already-evaluated
 * `pipeline:cross_border_expected_corridor_zero_edge_count_zero` check (or
 * undefined when the target runs with the gate off).
 */
export function evaluateCrossBorder(authorities, connectivity, policy, gateCheck) {
  const checks = [];
  const list = Array.isArray(authorities) ? authorities : [];
  for (const corridor of list) {
    if (!corridor.promoted && !corridor.customer_facing) continue;
    const id = `corridor:${corridor.corridor_id}`;
    const problems = [];
    if (corridor.customer_facing && corridor.customer_facing_ready === false) {
      const blockers = (corridor.customer_facing_blockers ?? []).join("; ");
      problems.push(`not customer-facing ready${blockers ? ` (${blockers})` : ""}`);
    }
    if ((corridor.cross_border_unresolved_count ?? 0) > 0) {
      problems.push(`${corridor.cross_border_unresolved_count} unresolved cross-border route(s)`);
    }
    checks.push(
      problems.length === 0
        ? result(id, "pass", "promoted corridor ready, no unresolved routes")
        : result(id, "fail", problems.join(", "))
    );
  }
  const seen = new Set(list.map((c) => c.corridor_id));
  for (const required of policy.required_corridors ?? []) {
    if (!seen.has(required)) {
      checks.push(result(`corridor:${required}`, "fail", "required corridor missing from corridor-geometry-authorities.json"));
    }
  }
  if (connectivity) checks.push(...evaluateCrossBorderConnectivity(connectivity, gateCheck));
  return checks;
}

/**
 * Schema (PipelineCrossBorderReport, cross_border.rs):
 *   { total_edge_count, cross_border_edge_count, expected_corridor_checked_count,
 *     expected_corridor_missing_count, ignored_expected_corridors: string[],
 *     corridors: [{ country_a, country_b, edge_count, expected,
 *                   both_countries_present, status }] }
 * status is "connected" | "missing" | "skipped_country_absent". Only an
 * expected corridor with both countries present and status "missing" is a
 * problem; severity follows the pipeline gate (fail only when that gate, as
 * relaxed by the policy, is a failure).
 */
export function evaluateCrossBorderConnectivity(report, gateCheck) {
  const checks = [];
  const severity = gateCheck?.status === "fail" ? "fail" : "warn";
  const rows = Array.isArray(report?.corridors) ? report.corridors : [];
  for (const row of rows) {
    if (!row.expected || !row.both_countries_present) continue;
    const id = `cross-border:${row.country_a}-${row.country_b}`;
    if (row.status === "missing" || (row.status !== "connected" && (row.edge_count ?? 0) === 0)) {
      checks.push(result(id, severity, `expected corridor has 0 edges although ${row.country_a} and ${row.country_b} are both in the dataset`));
    } else {
      checks.push(result(id, "pass", `${row.edge_count} edge(s)`));
    }
  }
  for (const ignored of report?.ignored_expected_corridors ?? []) {
    checks.push(result(`cross-border:ignored:${ignored}`, "warn", "expected corridor entry is not a valid CC-CC pair and was ignored"));
  }
  return checks;
}

// ------------------------------------------------------- 4. regression guard

/**
 * Previous city list from the published runtime dir: cities.json, or, when the
 * dataset was exported with --boot-only, the columnar boot.json (cities.id /
 * cities.country indexing into countries, see apps/web/src/data/boot-artifact.ts).
 * Returns [{ city_id, country_code }] or null.
 */
export function loadPreviousCities(dir) {
  const flat = readJsonIfExists(join(dir, "cities.json"));
  if (Array.isArray(flat)) return flat;
  const boot = readJsonIfExists(join(dir, "boot.json"));
  if (boot?.cities && Array.isArray(boot.countries)) {
    const { id = [], country = [] } = boot.cities;
    return id.map((cityId, i) => ({ city_id: cityId, country_code: boot.countries[country[i]] }));
  }
  return null;
}

function countByCountry(cities) {
  const counts = new Map();
  for (const city of cities) {
    if (typeof city.country_code !== "string") continue; // older exports: skip per-country comparison
    counts.set(city.country_code, (counts.get(city.country_code) ?? 0) + 1);
  }
  return counts;
}

export function evaluateRegression(previousCities, currentCountryQuality, policy) {
  if (!Array.isArray(previousCities) || previousCities.length === 0) {
    return [result("regression:previous", "warn", "no previous dataset to compare against (first publish?)")];
  }
  const checks = [];
  const currentByCountry = new Map(currentCountryQuality.map((c) => [c.country_code, c.city_count]));
  const currentTotal = [...currentByCountry.values()].reduce((a, b) => a + b, 0);
  const previousTotal = previousCities.length;
  const dropPct = ((previousTotal - currentTotal) / previousTotal) * 100;
  const totalLimit = policy.max_total_city_drop_pct;
  checks.push(
    dropPct > totalLimit
      ? result("regression:total-cities", "fail", `${previousTotal} -> ${currentTotal} cities (-${dropPct.toFixed(1)}%, limit ${totalLimit}%)`)
      : result("regression:total-cities", "pass", `${previousTotal} -> ${currentTotal} cities (${dropPct <= 0 ? "+" : "-"}${Math.abs(dropPct).toFixed(1)}%)`)
  );
  const minPrev = policy.country_drop_min_previous_cities ?? 20;
  for (const [cc, prev] of [...countByCountry(previousCities).entries()].sort(([a], [b]) => a.localeCompare(b))) {
    if (prev < minPrev) continue;
    const now = currentByCountry.get(cc) ?? 0;
    const pct = ((prev - now) / prev) * 100;
    const limit = policy.max_country_city_drop_pct;
    if (pct > limit) {
      checks.push(result(`regression:country-${cc}`, "fail", `${prev} -> ${now} cities (-${pct.toFixed(1)}%, limit ${limit}%)`));
    }
  }
  return checks;
}

// ------------------------------------------------------------------ driver

export async function evaluate({ targetRoot, policy, today, previousRuntime }) {
  const quality = join(targetRoot, "quality");
  const checks = [];
  const reportPath = join(quality, "quality-report.json");
  if (!existsSync(reportPath)) {
    return {
      ok: false,
      checks: [result("reports:quality-report", "fail", `${reportPath} not found`)],
      info: {}
    };
  }
  const report = readJson(reportPath);
  checks.push(...evaluatePipelineGates(report.gate_results ?? [], policy));

  const servicesCandidates = [
    join(targetRoot, "canonical", "services.json"),
    join(targetRoot, "runtime", "web-debug", "services.json")
  ];
  const servicesFile = servicesCandidates.find(existsSync);
  if (servicesFile) {
    checks.push(...evaluateFreshness(await scanServiceFreshness(servicesFile), policy, parseDay(today)));
  } else {
    checks.push(result("freshness:services-file", "fail", `services.json not found (looked in ${servicesCandidates.join(", ")})`));
  }

  checks.push(
    ...evaluateCrossBorder(
      readJsonIfExists(join(quality, "corridor-geometry-authorities.json")),
      readJsonIfExists(join(quality, "cross-border-connectivity.json")) ?? report.cross_border_connectivity ?? null,
      policy,
      checks.find((c) => c.id === `pipeline:${CROSS_BORDER_GATE_ID}`)
    )
  );

  const countryQuality = readJsonIfExists(join(quality, "country-quality.json")) ?? report.country_quality ?? [];
  if (previousRuntime) {
    checks.push(...evaluateRegression(loadPreviousCities(previousRuntime), countryQuality, policy));
  }

  const info = {
    country_quality: countryQuality,
    ingest_drop_report: report.ingest_drop_report ?? readJsonIfExists(join(quality, "ingest-drop-report.json")) ?? {},
    city_data_report: report.city_data_report ?? readJsonIfExists(join(quality, "city-data-report.json")) ?? {}
  };
  return { ok: !checks.some((c) => c.status === "fail"), checks, info };
}

export function renderSummary({ ok, checks, info }, heading = "Quality gates") {
  const icon = { pass: "pass", warn: "WARN", fail: "FAIL" };
  const lines = [`### ${heading}: ${ok ? "PASSED" : "FAILED"}`, ""];
  const counts = { pass: 0, warn: 0, fail: 0 };
  for (const c of checks) counts[c.status] += 1;
  lines.push(`${counts.pass} passed, ${counts.warn} warnings, ${counts.fail} failed`, "");
  const notable = checks.filter((c) => c.status !== "pass");
  if (notable.length > 0) {
    lines.push("| Status | Gate | Detail |", "|---|---|---|");
    for (const c of notable) lines.push(`| ${icon[c.status]} | \`${c.id}\` | ${c.detail} |`);
    lines.push("");
  }
  const cq = info.country_quality ?? [];
  if (cq.length > 0) {
    lines.push("#### Cities per country", "", "| Country | Cities | Station-like | ZZ | Wikidata | Population |", "|---|---:|---:|---:|---:|---:|");
    for (const c of [...cq].sort((a, b) => a.country_code.localeCompare(b.country_code))) {
      lines.push(`| ${c.country_code} | ${c.city_count} | ${c.station_like_city_count} | ${c.zz_city_count} | ${c.wikidata_city_count} | ${c.population_city_count} |`);
    }
    lines.push("");
  }
  const drops = Object.entries(info.ingest_drop_report ?? {});
  if (drops.length > 0) {
    lines.push("#### Ingest drop report", "", "| Counter | Value |", "|---|---:|", ...drops.map(([k, v]) => `| ${k} | ${v} |`), "");
  }
  return lines.join("\n");
}

function parseArgs(argv) {
  const args = { targetRoot: null, policy: "data/manifests/refresh-gates.json", previousRuntime: null, today: null, jsonOut: null, summaryOut: null };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    const value = () => {
      i += 1;
      if (i >= argv.length) throw new Error(`missing value for ${flag}`);
      return argv[i];
    };
    switch (flag) {
      case "--target-root": args.targetRoot = resolve(value()); break;
      case "--policy": args.policy = resolve(value()); break;
      case "--previous-runtime": args.previousRuntime = resolve(value()); break;
      case "--today": args.today = value(); break;
      case "--json-out": args.jsonOut = resolve(value()); break;
      case "--summary-out": args.summaryOut = resolve(value()); break;
      case "--help": case "-h":
        console.log(readFileSync(fileURLToPath(import.meta.url), "utf8").split("\n").slice(1, 47).join("\n"));
        process.exit(0);
        break;
      default: throw new Error(`unknown argument: ${flag}`);
    }
  }
  if (!args.targetRoot) throw new Error("--target-root <dir> is required");
  if (args.today !== null && parseDay(args.today) === null) throw new Error("--today must be YYYY-MM-DD");
  return args;
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const today = args.today ?? new Date().toISOString().slice(0, 10);
  const policy = loadPolicy(args.policy);
  const outcome = await evaluate({ targetRoot: args.targetRoot, policy, today, previousRuntime: args.previousRuntime });
  const summary = renderSummary(outcome);
  console.log(summary);
  if (args.jsonOut) writeFileSync(args.jsonOut, JSON.stringify({ today, ...outcome }, null, 2));
  if (args.summaryOut) writeFileSync(args.summaryOut, `${summary}\n`);
  for (const c of outcome.checks.filter((x) => x.status === "fail")) console.error(`::error title=Gate failed::${c.id}: ${c.detail}`);
  process.exit(outcome.ok ? 0 : 1);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(error.message || error);
    process.exit(2);
  });
}

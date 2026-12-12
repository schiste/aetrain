// Inspect the exact versioned artifacts served to the browser, one tile at a time.
import { readFileSync, writeFileSync } from "node:fs";
import { parseArgs } from "node:util";
import { bootArtifactToRecords } from "../src/data/boot-artifact.ts";
import { buildProductionPlannerData } from "../src/data/production-adapter.ts";
import { createPlannerModel } from "../src/engine/planner-core.ts";
import { parse } from "smol-toml";
import { decodeTilePayload } from "../src/data/geometry-tiles.ts";
import { hasRailShape } from "../src/data/rail-shape.ts";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: { strict: { type: "boolean" }, gaps: { type: "string" } }
});
const root = positionals[0] ?? "data/build/europe-preview/public";
const read = path => JSON.parse(readFileSync(path, "utf8"));
const datasetPath = read(root + "/datasets/current.json").base_path;
const base = root + "/" + datasetPath;
const inventory = parse(readFileSync("data/inventory/europe-rail-onboarding.toml", "utf8")).country;
const boot = read(base + "boot.json");
const { cities, countries, edges } = boot;
const codes = cities.country.map(i => countries[i]);
const manifest = read(base + "edge-geometries.manifest.json");
const shapes = new Set();
let invalid = 0;
for (const chunk of manifest.chunks) {
  for (const lod of chunk.lods) {
    for (const g of decodeTilePayload(read(base + lod.file))) {
      if (!hasRailShape(g)) invalid++;
      else if (lod.level === 0) shapes.add(g.from_city_id + " " + g.to_city_id);
    }
  }
}
console.log("Invalid shape records across all zoom levels:", invalid);
if (invalid) process.exitCode = 1;
const graph = cities.id.map(() => []);
const mapped = cities.id.map(() => []);
const counts = new Map(inventory.map(({code, name, rail_system_status}) => [
  code, {name, cities: 0, domestic: 0, international: 0, unmapped: 0, status: rail_system_status}
]));
for (const code of codes) {
  if (!counts.has(code)) throw new Error("Unlisted country " + code);
  counts.get(code).cities++;
}
const gaps = [];
const endpoint = i => ({ country: codes[i], city: cities.name[i], id: cities.id[i] });
for (let j = 0; j < edges.count; j++) {
  const i = edges.from[j], target = edges.to[j];
  if (target === i) continue;
  const count = counts.get(codes[i]);
  if (codes[target] === codes[i]) count.domestic++;
  else count.international++;
  graph[i].push(target);
  const a = cities.id[i], b = cities.id[target];
  if (shapes.has(a + " " + b) || shapes.has(b + " " + a)) mapped[i].push(target);
  else {
    count.unmapped++;
    gaps.push({ from: endpoint(i), to: endpoint(target) });
  }
}
console.log("Directed edges without track:", gaps.length, "of", edges.count);
console.table(Object.fromEntries(counts));
const missing = [...counts.values()].filter(row =>
  row.status !== "no_active_national_rail" && !row.domestic && !row.international);
console.log("No outgoing connections:", missing.map(row => row.name).join(", ") || "none");

// Use the same city on both sides of each transfer. Keep the two directions
// independent so that a one-way edge cannot pass a return-journey check.
function reachable(from, to, routes) {
  const seen = new Set([from]);
  for (const i of seen) {
    if (i === to) return true;
    for (const target of routes[i]) seen.add(target);
  }
  return false;
}
function find(code, name) {
  return cities.name.findIndex((city, i) => codes[i] === code && city === name);
}
const dataset = buildProductionPlannerData({
  meta: read(base + "meta.json"), ...bootArtifactToRecords(boot),
  rawEdgeGeometries: { geometries: [] }
});
const model = createPlannerModel(dataset.cities, dataset.routeData, dataset.plannerArtifacts);
function checkTrip(from, to) {
  const result = model.dijkstra(cities.id[from], cities.id[to]);
  if (!result) return false;
  const path = result.path;
  for (let i = 1; i < path.length; i++) {
    const a = path[i - 1], b = path[i];
    if (!shapes.has(a + " " + b) && !shapes.has(b + " " + a)) {
      console.error("Missing track on planner route:", a, b);
      return false;
    }
  }
  return true;
}
const london = find("GB", "London");
for (const [code, name] of [
  ["GB", "Edinburgh"], ["GB", "Cardiff"], ["GB", "Manchester"],
  ["FR", "Paris"], ["BE", "Bruxelles"], ["NL", "Amsterdam"]
]) {
  const other = find(code, name);
  const connected = london >= 0 && other >= 0 && reachable(london, other, graph) && reachable(other, london, graph);
  const drawn = connected && reachable(london, other, mapped) && reachable(other, london, mapped);
  console.log("London ↔ " + name, drawn ? "mapped path available" : connected ? "track missing" : "missing");
  if (!drawn || !checkTrip(london, other) || !checkTrip(other, london)) process.exitCode = 1;
}
if (values.gaps) {
  writeFileSync(values.gaps, JSON.stringify({
    dataset: datasetPath,
    invalidShapes: invalid,
    missingNetworks: missing.map(row => row.name),
    unmappedConnections: gaps
  }, null, 2) + "\n");
}
if (values.strict && (gaps.length || missing.length)) process.exitCode = 1;

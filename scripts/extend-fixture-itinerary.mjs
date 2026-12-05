#!/usr/bin/env node
// extend-fixture-itinerary.mjs
// -----------------------------------------------------------------------------
// Adds the lane-A3 itinerary layer to the checked-in e2e fixture dataset
// (apps/web/public/data/fixture) when it was cut from a flat dataset that has no
// real service patterns (the slice drops them), so e2e can exercise leg cards:
//
//   * boot.json gets the compact edge columns (class / changes / direct / night
//     plus the `service_classes` dictionary), exactly the shape the pipeline's
//     layout step writes;
//   * edge-details.json carries per-edge frequency, first/last departure,
//     operators (+ booking provider ids) and a line table;
//   * booking-providers.json is copied from a real pipeline export;
//   * manifest.json lists both artifacts and current.json is re-sealed.
//
// The values are SYNTHETIC and deterministic (derived from edge duration, the
// cities' station counts and the origin country). They exist to drive the UI in
// tests and are not rail facts. When build-fixture-dataset.sh is run against a
// flat dataset that has real edge-details.json, trim-dataset-slice.mjs carries
// the real data through and this script is skipped.
//
//   node scripts/extend-fixture-itinerary.mjs --booking <booking-providers.json>
//        [--root apps/web/public/data/fixture]
//   (booking-providers.json: `aetrain-pipeline enrich-edges --data-dir <dir>`
//    writes one from data/manifests/booking-providers.toml)
// -----------------------------------------------------------------------------

import { createHash } from "node:crypto";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

function parseArgs(argv) {
  const args = { root: resolve("apps/web/public/data/fixture"), booking: null };
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === "--root") args.root = resolve(argv[++i]);
    else if (argv[i] === "--booking") args.booking = resolve(argv[++i]);
    else throw new Error(`unknown argument: ${argv[i]}`);
  }
  if (!args.booking) throw new Error("--booking is required");
  return args;
}

const OPERATORS = {
  FR: ["SNCF Voyageurs", "sncf-connect"],
  DE: ["Deutsche Bahn", "db"],
  CH: ["SBB CFF FFS", "sbb"],
  BE: ["SNCB / NMBS", "sncb"],
  NL: ["NS", "ns-international"],
  LU: ["CFL", "cfl"]
};

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

function main() {
  const args = parseArgs(process.argv.slice(2));
  const pointerPath = join(args.root, "datasets", "current.json");
  const pointer = JSON.parse(readFileSync(pointerPath, "utf8"));
  const dir = join(args.root, pointer.base_path);
  const boot = JSON.parse(readFileSync(join(dir, "boot.json"), "utf8"));
  const { cities, edges, countries } = boot;

  const classes = ["regional", "high_speed", "intercity", "sleeper"];
  const classIndex = (name) => classes.indexOf(name);
  const longest = Math.max(...edges.min);
  const lines = [];
  const lineIndex = new Map();
  const detailEdges = [];
  const col = { class: [], changes: [], direct: [], night: [] };
  for (let i = 0; i < edges.count; i += 1) {
    const from = edges.from[i];
    const to = edges.to[i];
    const minutes = edges.min[i];
    const bothBig = cities.station_count[from] >= 8 && cities.station_count[to] >= 8;
    const isNight = minutes === longest && minutes >= 200;
    const cls = isNight ? "sleeper" : bothBig && minutes >= 60 ? "high_speed" : minutes >= 120 ? "intercity" : "regional";
    col.class.push(classIndex(cls));
    col.changes.push(0);
    col.direct.push(1);
    if (isNight) col.night.push(i);

    const [operator, provider] = OPERATORS[countries[cities.country[from]]] ?? ["Regional operator", null];
    const lineId = `fixture:${provider ?? "regional"}-${cls}`;
    if (!lineIndex.has(lineId)) {
      lineIndex.set(lineId, lines.length);
      lines.push(lineId);
    }
    const frequency = 3 + (minutes % 9);
    detailEdges.push({
      from_city_id: cities.id[from],
      to_city_id: cities.id[to],
      frequency_per_weekday: frequency,
      first_departure: isNight ? "21:30" : "06:10",
      last_departure: isNight ? "23:15" : "21:40",
      operators: [provider ? { name: operator, booking_provider: provider } : { name: operator }],
      lines: [lineIndex.get(lineId)]
    });
  }
  boot.service_classes = classes;
  boot.edges.class = col.class;
  boot.edges.changes = col.changes;
  boot.edges.direct = col.direct;
  if (col.night.length > 0) boot.edges.night = col.night;
  else delete boot.edges.night;

  const bookingBytes = readFileSync(args.booking);
  const detailsBytes = Buffer.from(JSON.stringify({ schema_version: 1, lines, edges: detailEdges }));
  const bootBytes = Buffer.from(JSON.stringify(boot));
  const bookingCompact = Buffer.from(JSON.stringify(JSON.parse(bookingBytes.toString("utf8"))));
  writeFileSync(join(dir, "boot.json"), bootBytes);
  writeFileSync(join(dir, "edge-details.json"), detailsBytes);
  writeFileSync(join(dir, "booking-providers.json"), bookingCompact);

  const manifestPath = join(dir, "manifest.json");
  const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
  const upsert = (path, bytes) => {
    const entry = { content_type: "application/json", path, sha256: sha256(bytes), size: bytes.length };
    const at = manifest.artifacts.findIndex((artifact) => artifact.path === path);
    if (at >= 0) manifest.artifacts[at] = entry;
    else manifest.artifacts.push(entry);
  };
  upsert("boot.json", bootBytes);
  upsert("edge-details.json", detailsBytes);
  upsert("booking-providers.json", bookingCompact);
  manifest.artifacts.sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
  manifest.artifact_count = manifest.artifacts.length;
  manifest.total_bytes = manifest.artifacts.reduce((sum, artifact) => sum + artifact.size, 0);
  const manifestBytes = Buffer.from(`${JSON.stringify(manifest, null, 2)}`);
  writeFileSync(manifestPath, manifestBytes);
  pointer.manifest_sha256 = sha256(manifestBytes);
  writeFileSync(pointerPath, `${JSON.stringify(pointer, null, 2)}`);

  console.log(
    JSON.stringify({ edges: edges.count, lines: lines.length, night_edges: col.night.length, files: readdirSync(dir).length })
  );
}

main();

#!/usr/bin/env node
// trim-dataset-slice.mjs
// -----------------------------------------------------------------------------
// Cut a small regional slice out of a flat web-debug dataset (the pipeline's
// `--sync-web-debug` output) so it can be checked in as the hermetic e2e/test
// fixture. Cities are kept when they fall inside a lat/lon box and have at
// least one kept edge; edges, geometries and stations are filtered to match
// and station city indexes are remapped. Service-pattern and place layers and
// the rail-profile dump are dropped (the fixture exercises boot + geometry
// tiles, not those lazy layers).
//
//   node scripts/trim-dataset-slice.mjs --input <flat dir> --output <flat dir>
//        [--bbox south,west,north,east] [--min-population N] [--min-interest N]
//        [--version-prefix fixture-]
//
// The output is still a *flat* dataset; run the pipeline layout step on it:
//   cargo run -p aetrain-pipeline -- layout --input <out> --dataset-out <root>
// (scripts/build-fixture-dataset.sh does both.)
// -----------------------------------------------------------------------------

import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

function parseArgs(argv) {
  const args = {
    input: null,
    output: null,
    // Paris - Lyon corridor, Benelux border, Alsace, northern Alps: contains the
    // cities the e2e suite uses (Lyon, Paris) plus cross-border edges.
    bbox: [44.8, 1.8, 50.95, 7.4],
    // A city is kept when it is big (population) or interesting; this keeps the
    // fixture to a few hundred routes while Lyon and Paris stay connected.
    minPopulation: 50000,
    minInterest: 7,
    versionPrefix: "fixture-"
  };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    const value = () => {
      i += 1;
      return argv[i];
    };
    if (flag === "--input") args.input = resolve(value());
    else if (flag === "--output") args.output = resolve(value());
    else if (flag === "--bbox") args.bbox = value().split(",").map(Number);
    else if (flag === "--min-population") args.minPopulation = Number(value());
    else if (flag === "--min-interest") args.minInterest = Number(value());
    else if (flag === "--version-prefix") args.versionPrefix = value();
    else throw new Error(`unknown argument: ${flag}`);
  }
  if (!args.input || !args.output) throw new Error("--input and --output are required");
  if (args.bbox.length !== 4 || args.bbox.some((n) => !Number.isFinite(n))) throw new Error("--bbox needs 4 numbers");
  return args;
}

const readJson = (path) => JSON.parse(readFileSync(path, "utf8"));

function main() {
  const args = parseArgs(process.argv.slice(2));
  const [south, west, north, east] = args.bbox;
  const cities = readJson(join(args.input, "cities.json"));
  const edges = readJson(join(args.input, "edges.json"));
  const stations = readJson(join(args.input, "stations.json"));
  const meta = readJson(join(args.input, "meta.json"));
  const manifest = readJson(join(args.input, "edge-geometries.manifest.json"));

  const inBox = (city) => {
    const p = city.map_location ?? city.location;
    const important = (city.population ?? 0) >= args.minPopulation || (city.interest_score ?? 0) >= args.minInterest;
    return important && p.lat >= south && p.lat <= north && p.lon >= west && p.lon <= east;
  };
  const boxIds = new Set(cities.filter(inBox).map((city) => city.city_id));
  const keptEdges = edges.filter((edge) => boxIds.has(edge.from_city_id) && boxIds.has(edge.to_city_id));
  const connected = new Set();
  for (const edge of keptEdges) {
    connected.add(edge.from_city_id);
    connected.add(edge.to_city_id);
  }
  const keptCities = cities.filter((city) => connected.has(city.city_id));
  const newIndexByOldIndex = new Map();
  cities.forEach((city, oldIndex) => {
    if (connected.has(city.city_id)) newIndexByOldIndex.set(oldIndex, newIndexByOldIndex.size);
  });

  const keptStations = stations.stations
    .filter((station) => newIndexByOldIndex.has(station.city_index))
    .map((station) => ({ ...station, city_index: newIndexByOldIndex.get(station.city_index) }));

  const edgeKeys = new Set(keptEdges.map((e) => `${e.from_city_id}->${e.to_city_id}`));
  const geometries = [];
  for (const chunk of manifest.chunks) {
    for (const geometry of readJson(join(args.input, chunk.file))) {
      if (edgeKeys.has(`${geometry.from_city_id}->${geometry.to_city_id}`)) geometries.push(geometry);
    }
  }

  rmSync(args.output, { recursive: true, force: true });
  mkdirSync(join(args.output, "edge-geometries"), { recursive: true });
  const write = (name, value) => writeFileSync(join(args.output, name), JSON.stringify(value));
  write("cities.json", keptCities);
  write("edges.json", keptEdges);
  write("stations.json", { stations: keptStations });
  write("station-complexes.json", readJson(join(args.input, "station-complexes.json")));
  write("station-rail-anchors.json", readJson(join(args.input, "station-rail-anchors.json")));
  write("attribution.json", readJson(join(args.input, "attribution.json")));
  // Optional id-redirects artifact: keep only redirects that resolve to a kept city.
  const redirectsPath = join(args.input, "city-id-redirects.json");
  if (existsSync(redirectsPath)) {
    const redirects = readJson(redirectsPath);
    const keptIds = new Set(keptCities.map((city) => city.city_id));
    write("city-id-redirects.json", {
      ...redirects,
      redirects: Object.fromEntries(Object.entries(redirects.redirects ?? {}).filter(([, to]) => keptIds.has(to)))
    });
  }
  // Optional itinerary side artifacts (lane A3): keep edge details for kept
  // edges only (re-indexing the line table) and the booking table verbatim.
  const detailsPath = join(args.input, "edge-details.json");
  if (existsSync(detailsPath)) {
    const details = readJson(detailsPath);
    const keptDetails = details.edges.filter((detail) => edgeKeys.has(`${detail.from_city_id}->${detail.to_city_id}`));
    const lineRemap = new Map();
    const lines = [];
    const edgesOut = keptDetails.map((detail) => ({
      ...detail,
      lines: (detail.lines ?? []).map((line) => {
        if (!lineRemap.has(line)) {
          lineRemap.set(line, lines.length);
          lines.push(details.lines[line]);
        }
        return lineRemap.get(line);
      })
    }));
    write("edge-details.json", { ...details, lines, edges: edgesOut });
  }
  const bookingPath = join(args.input, "booking-providers.json");
  if (existsSync(bookingPath)) write("booking-providers.json", readJson(bookingPath));
  write("edge-geometries/chunk-0000.json", geometries);
  write("edge-geometries.manifest.json", {
    version: 1,
    total_geometry_count: geometries.length,
    chunk_target_bytes: 20 * 1024 * 1024,
    chunks: [{ file: "edge-geometries/chunk-0000.json", geometry_count: geometries.length }]
  });
  const slicedMeta = { ...meta, dataset_version: `${args.versionPrefix}${meta.dataset_version}` };
  delete slicedMeta.service_pattern_artifact_path;
  delete slicedMeta.service_place_artifact_path;
  delete slicedMeta.registry_place_artifact_path;
  write("meta.json", slicedMeta);

  // The fixture is only useful if the e2e cities can route to each other.
  const adjacency = new Map();
  for (const edge of keptEdges) {
    if (!adjacency.has(edge.from_city_id)) adjacency.set(edge.from_city_id, []);
    if (!adjacency.has(edge.to_city_id)) adjacency.set(edge.to_city_id, []);
    adjacency.get(edge.from_city_id).push(edge.to_city_id);
    adjacency.get(edge.to_city_id).push(edge.from_city_id);
  }
  const reachable = new Set(["lyon-fr-q456"]);
  const queue = ["lyon-fr-q456"];
  while (queue.length > 0) {
    for (const next of adjacency.get(queue.shift()) ?? []) {
      if (!reachable.has(next)) {
        reachable.add(next);
        queue.push(next);
      }
    }
  }
  if (!reachable.has("paris-fr-q90")) {
    throw new Error("fixture slice does not connect Lyon and Paris; widen --bbox or lower --min-population");
  }

  console.log(JSON.stringify({
    dataset_version: slicedMeta.dataset_version,
    cities: keptCities.length,
    edges: keptEdges.length,
    geometries: geometries.length,
    stations: keptStations.length,
    bbox: args.bbox
  }));
}

main();

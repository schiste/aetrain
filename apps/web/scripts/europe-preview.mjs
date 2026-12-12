// Local-only trial of timetable candidates. Never edit the production lock,
// validated aggregate or published dataset. Run from the repository root.
import { readdirSync, readFileSync, writeFileSync, mkdirSync, existsSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";
import { previewBuild } from "./preview-cache.ts";
import { parse, stringify } from "smol-toml";

const root = resolve("data/build/europe-preview");
const binary = resolve(process.env.AETRAIN_PIPELINE ?? "target/pipeline/aetrain-pipeline");

const input = parse(readFileSync("data/manifests/europe.gtfs.sources.toml", "utf8"));
const aggregate = input.target.find(t => t.id === "europe-validated");
const candidates = ["gb-transit", "pt-cp", "lv-vivi", "ee-elron", "hr-hzpp", "it-trenord", "pl-polish-trains", "ro-railway", "dk-rejseplanen"];
const feeds = JSON.parse(readFileSync("data/manifests/preview-feeds.json", "utf8"));
for (const [id, [provider, url]] of Object.entries(feeds)) {
  const source = id + "-gtfs";
  candidates.push(id);
  input.target.push({
    id, adapter: "gtfs_basic", active: false, source_ids: [source],
    canonical_export: true, web_debug_export: false
  });
  input.source.push({
    id: source, adapter: "gtfs_basic", kind: "gtfs", role: "schedule", active: false,
    country_code: id.slice(0, 2).toUpperCase(), provider, url, file_name: source + ".zip",
    include_service_classes: ["intercity", "regional"], licence: "Pending review for redistribution"
  });
}
const [action, ...selected] = process.argv.slice(2);
const manifest = root + "/" + action + ".toml";
const force = selected.includes("--force");
const requested = selected.filter(id => id !== "--force");
const ids = requested.length ? [...new Set(requested)] : candidates;
if (!["fetch", "build", "combine", "layout", "report"].includes(action) || !ids.length || ids.some(id => !candidates.includes(id))) {
  throw new Error("Expected fetch|build|combine|layout|report followed by candidate IDs from " + candidates.join(", "));
}
mkdirSync(root, {recursive:true});
for (const id of ids) {
  const target = input.target.find(t => t.id === id);
  target.active = true;
  for (const source of input.source.filter(s => target.source_ids.includes(s.id))) source.active = true;
}
aggregate.id = input.default_target_id = "europe-preview";
aggregate.input_target_ids = aggregate.input_target_ids.filter(id =>
  existsSync("data/build/stage1/" + id + "/artifact-manifest.json"));
if (["combine", "report"].includes(action) && !aggregate.input_target_ids.length) throw new Error("Build europe-validated first");
aggregate.input_target_ids.push(...ids);
for (const target of input.target) {
  for (const key of ["registry_overlay_path","registry_source_manifest_path","geometry_authority_registry_path"]) {
    if (target[key]) target[key] = "../../manifests/" + target[key];
  }
}
writeFileSync(manifest, stringify(input));
function pipeline(options) {
  execFileSync(binary, [...options, "--manifest", manifest], {
    stdio: "inherit",
    cwd: action === "fetch" ? root : process.cwd()
  });
}
const baseline = resolve("data/build/stage1/europe-validated/rail-network");
if (action === "layout") {
  layout();
} else if (action === "combine" || action === "report") {
  const missing = ids.filter(id => !existsSync("data/build/stage1/" + id + "/artifact-manifest.json"));
  if (missing.length) throw new Error("Build missing candidates first: " + missing.join(", "));
  const reuse = existsSync(baseline + "/manifest.json") ? ["--reuse-rail-network", baseline] : [];
  pipeline(["build", "--target", aggregate.id, ...(action === "combine" ? ["--preview-only"] : reuse)]);
  if (action === "report") process.exit(0);
  layout();
  const sources = ids.flatMap(id => input.target.find(t => t.id === id).source_ids);
  const credits = input.source.filter(s => sources.includes(s.id)).map(s => ({
    provider: s.provider, licence: s.licence, source: s.id
  }));
  credits.push({
    source: "https://download.geofabrik.de/",
    provider: "© OpenStreetMap contributors via Geofabrik",
    licence: "ODbL 1.0"
  });
  writeFileSync(root + "/public/preview-sources.json", JSON.stringify(credits, null, 2));
} else {
  const cache = root + "/cache";
  const state = action === "build"
    ? JSON.parse(readFileSync(cache + "/source-state.json", "utf8")).sources
    : [];
  for (const id of ids) {
    try {
      const args = [action, "--cache-root", cache, "--target", id];
      if (action === "fetch") {
        pipeline(force ? [...args, "--force"] : args);
        continue;
      }
      const target = input.target.find(t => t.id === id);
      const sources = input.source.filter(s => target.source_ids.includes(s.id));
      const records = sources.map(source => {
        const record = state.find(s => s.source_id === source.id);
        if (!record || record.configured_url !== source.url) throw new Error("Fetch " + id + " first");
        return record;
      });
      const result = previewBuild({
        dir: "data/build/stage1/" + id,
        stamp: root + "/" + id + ".stamp",
        inputs: [input.schema_version, target, sources, records.map(r => r.sha256)],
        files: [binary, "data/overrides/city-overrides.toml", ...records.map(r => r.local_path)],
        force
      }, () => pipeline(args));
      console.log(id, result);
    } catch (error) {
      console.error("Failed " + action + " for " + id, error.message);
      process.exitCode = 1;
    }
  }
}

// Re-tile independently of schedule normalization. Process one national
// network at a time and prefer railway-only extracts when available.
function layout() {
  const tracks = root + "/tracks";
  mkdirSync(tracks, { recursive: true });
  const layers = [];
  for (const file of readdirSync(tracks).sort()) {
    if (!/^[A-Z]{2}\.geojson$/.test(file)) continue;
    const code = file.slice(0, 2);
    layers.push({ countries: code === "IE" ? ["IE", "GB"] : [code], files: [tracks + "/" + file] });
  }
  if (existsSync(baseline + "/manifest.json")) {
    const { sources } = JSON.parse(readFileSync(baseline + "/manifest.json", "utf8"));
    for (const code of ["AT", "CH", "CZ", "DE", "DK", "HR", "HU", "IT", "NL", "PL", "PT", "RO", "SE", "SI", "SK", "UA"]) {
      if (layers.some(layer => layer.countries.includes(code))) continue;
      const files = sources.filter(s => s.source_id.startsWith(code.toLowerCase() + "-geofabrik-"))
        .map(s => baseline + "/" + s.file);
      for (const file of files) layers.push({ countries: [code], files: [file] });
    }
  }
  // Join neighbouring extracts at common railway nodes for border services.
  // Limit each pass to the relevant corridor instead of loading all Europe.
  const domestic = layers.slice();
  for (const countries of [
    ["GB", "FR", "BE"], ["HU", "RO"], ["HU", "AT"], ["HU", "SK"],
    ["HU", "HR", "SI"], ["HU", "RS"], ["HU", "UA"], ["CZ", "SK", "HU"]
  ]) {
    const groups = countries.map(code => domestic.filter(l => l.countries[0] === code));
    if (groups.every(group => group.length)) {
      layers.push({ countries, files: groups.flat().flatMap(layer => layer.files) });
    }
  }
  const config = root + "/layers.json";
  writeFileSync(config, JSON.stringify(layers));
  pipeline(["layout", "--input", "data/build/stage1/europe-preview/local/runtime/web-debug",
    "--dataset-out", root + "/public", "--preview-tracks", config]);
}

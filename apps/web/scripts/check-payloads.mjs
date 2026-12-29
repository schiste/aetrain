import { existsSync, readFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { join } from "node:path";

const root = process.argv[2] ?? "dist";
const html = readFileSync(join(root, "index.html"), "utf8");
const fixture = "data/fixture/";
const pointer = join(root, fixture, "datasets/current.json");
const files = [];
const isFixture = existsSync(pointer);
if (isFixture) {
  const { base_path: base } = JSON.parse(readFileSync(pointer, "utf8"));
  if (!/^datasets\/[\w.-]+\/$/.test(base) || base.includes("..")) throw new Error("Invalid fixture path");
  files.push(pointer);
  for (const name of ["meta", "boot", "stations", "city-id-redirects"]) {
    const file = join(root, fixture, base, name + ".json");
    if (name !== "city-id-redirects" || existsSync(file)) files.push(file);
  }
} else {
  files.push(join(root, "planner-snapshot.json"));
}
const fetches = [...html.matchAll(/<link\b[^>]+>/gi)]
  .map(([tag]) => tag)
  .filter(tag => /\brel=["'](?:preload|prefetch)["']/i.test(tag) && /\bas=["']fetch["']/i.test(tag))
  .map(tag => tag.match(/\bhref=["']([^"']+)["']/i)?.[1]);
const allowed = [/\/datasets\/current\.json$/];
if (!isFixture) allowed.push(/^\/planner-snapshot\.json$/);
if (fetches.length !== allowed.length || allowed.some(pattern => !fetches.some(path => path && pattern.test(path)))) {
  throw new Error("Unexpected initial data requests: " + fetches.join(", "));
}
const buffers = files.map(file => readFileSync(file));
const bytes = buffers.reduce((sum, buffer) => sum + buffer.length, 0);
const gzip = buffers.reduce((sum, buffer) => sum + gzipSync(buffer).length, 0);
const [rawLimit, gzipLimit] = isFixture ? [128, 32] : [5632, 1920];
console.log("Initial local data", { bytes, gzip });
if (bytes > rawLimit * 1024 || gzip > gzipLimit * 1024) throw new Error("Initial data exceeds payload budget");

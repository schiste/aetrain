import { existsSync, globSync, readFileSync } from "node:fs";

// Count eager dependencies even when Rollup splits the entry into shared chunks.
const html = readFileSync("dist/index.html", "utf8");
const eager = new Set();
for (const [tag] of html.matchAll(/<(?:script|link)\b[^>]+>/g)) {
  if (tag.startsWith("<link") && !tag.includes('rel="modulepreload"')) continue;
  const asset = tag.match(/(?:src|href)="\/(assets\/[^"]+\.js)"/)?.[1];
  if (asset) eager.add(`dist/${asset}`);
}
if (!eager.size) throw new Error("Missing Vite entry script in dist/index.html");

// Size Limit skips unmatched globs. A renamed or missing chunk must fail CI.
function required(pattern) {
  const paths = globSync(`dist/assets/${pattern}`);
  if (!paths.length) throw new Error(`Missing bundle: ${pattern}`);
  return paths;
}
for (const path of eager) {
  if (!existsSync(path)) throw new Error(`Missing initial bundle: ${path}`);
}

export default [
  { name: "Initial JavaScript", path: [...eager], limit: "80 KiB", gzip: true },
  { name: "Map borders", path: required("*-borders-*.js"), limit: "130 KiB", gzip: true },
  { name: "Journey panel", path: required("panel-*.js"), limit: "32 KiB", gzip: true },
  { name: "Workers", path: required("*.worker-*.js"), limit: "32 KiB", gzip: true },
  { name: "Routing WASM", path: required("*.wasm"), limit: "250 KiB", gzip: true }
];

import { globSync, readFileSync } from "node:fs";

function fail(file, line, message) {
  console.error(`${file}:${line} ${message}`);
  process.exitCode = 1;
}

for (const file of globSync("src/{map,ui,journey}/**/*.ts")) {
  if (file.endsWith(".test.ts")) continue;
  const source = readFileSync(file, "utf8");
  for (const match of source.matchAll(/\bfetch\s*\(/g)) {
    fail(file, source.slice(0, match.index).split("\n").length, "Move transport into a data adapter");
  }
}

for (const file of globSync("../../packages/rust/aetrain-{domain,routing}/Cargo.toml")) {
  let dependencies = false;
  readFileSync(file, "utf8").split("\n").forEach((line, index) => {
    if (line.startsWith("[")) dependencies = line.trim() === "[dependencies]";
    const name = line.match(/^([\w-]+)\s*=/)?.[1];
    if (dependencies && name && !["serde", "unicode-normalization"].includes(name)) {
      fail(file, index + 1, `Review ${name} before introducing it to the core`);
    }
  });
}

for (const file of globSync("../../packages/rust/*/src/**/*.rs")) {
  if (file.endsWith("_tests.rs") || file.includes("/tests/")) continue;
  const source = readFileSync(file, "utf8").split("#[cfg(test)]")[0];
  source.split("\n").forEach((line, index) => {
    if (/let _ = (?:std::)?fs::remove_(?:file|dir_all)\(|resolve_target_closure\(.*\)\.ok\(\)/.test(line)) {
      fail(file, index + 1, "Do not discard target resolution or filesystem errors");
    }
  });
}

const cacheFile = "../../packages/rust/aetrain-normalize/src/fetch.rs";
const cacheBody = readFileSync(cacheFile, "utf8").split("pub fn fetch_sources_with_options(")[1]?.split("pub fn resolve_cached_sources(")[0];
if (cacheBody && !/lock_cache\(cache_root\)\?[\s\S]*load_source_state_registry\(cache_root\)/.test(cacheBody)) {
  fail(cacheFile, 1, "Acquire the cache writer lock before reading shared source state");
}

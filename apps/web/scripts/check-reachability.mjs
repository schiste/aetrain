import { globSync, readFileSync } from "node:fs";
import { basename, dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import postcss from "postcss";
import selectors from "postcss-selector-parser";

const root = fileURLToPath(new URL("../", import.meta.url));
const read = file => readFileSync(file, "utf8");
const files = pattern => globSync(pattern, { cwd: root }).map(file => resolve(root, file));
function unused(file, line, name) {
  console.error(`${relative(root, file)}:${line} unused ${name}`);
  process.exitCode = 1;
}

// Markup is built with templates, DOM methods and classList. Include JS reads
// of custom properties and exclude tests so fixtures cannot keep styles alive.
const runtime = [join(root, "index.html"), ...files("src/**/*.ts").filter(file => !file.endsWith(".test.ts"))];
const words = new Set();
const stylesheets = new Set();
for (const file of runtime) {
  const source = read(file);
  for (const word of source.match(/[\w-]+/g) ?? []) words.add(word);
  for (const [, path] of source.matchAll(/(?:href=|\bimport\s*)["'](\.[^"']+\.css)["']/g)) {
    stylesheets.add(resolve(dirname(file), path));
  }
}
const dynamic = new Set(["engine-wasm", "engine-js-fallback", "drag-over-before", "drag-over-after"]);
const definitions = new Map();
const reads = new Set(words);
const checked = new Set();
function checkRule(rule) {
  const tree = selectors().astSync(rule.selector);
  tree.walk(node => {
    if (node.type !== "class" && node.type !== "id") return;
    if (dynamic.has(node.value) || words.has(node.value) || checked.has(node.value)) return;
    checked.add(node.value);
    unused(rule.source.input.file, rule.source.start.line, node.toString());
  });
}
const styles = files("src/**/*.css");
for (const file of styles) {
  const css = postcss.parse(read(file), { from: file });
  css.walkAtRules("import", rule => {
    const path = rule.params.match(/^["'](\.[^"']+\.css)["']/)?.[1];
    if (path) stylesheets.add(resolve(dirname(file), path));
  });
  css.walkRules(checkRule);
  css.walkDecls(decl => {
    if (decl.prop.startsWith("--")) definitions.set(decl.prop, [file, decl.source.start.line]);
    for (const [, name] of decl.value.matchAll(/var\(\s*(--[\w-]+)/g)) reads.add(name);
  });
}
for (const file of styles) {
  if (!stylesheets.has(file)) unused(file, 1, "stylesheet");
}
for (const [name, [file, line]] of definitions) {
  if (!reads.has(name)) unused(file, line, name);
}

// Cargo does not warn about a file that never enters a crate's module tree.
for (const src of files("../../packages/rust/*/src")) {
  const modules = globSync("**/*.rs", { cwd: src });
  const sources = modules.map(file => read(join(src, file))).join("\n");
  const declared = new Set(Array.from(sources.matchAll(/\bmod\s+(\w+)\s*;/g), m => m[1]));
  for (const file of modules) {
    if (/^(lib|main)\.rs$|^bin\/[^/]+\.rs$|^bin\/[^/]+\/main\.rs$/.test(file)) continue;
    const name = basename(file) === "mod.rs" ? basename(dirname(file)) : basename(file, ".rs");
    if (!declared.has(name) && !sources.includes(`"${file}"`)) unused(join(src, file), 1, "Rust module");
  }
}

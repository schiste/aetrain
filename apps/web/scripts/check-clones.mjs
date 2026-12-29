import { globSync, readFileSync, mkdtempSync, writeFileSync, mkdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { spawnSync } from "node:child_process";

// Rust embeds test fixtures in production files. Exclude only test modules
// that close at column zero, matching workspace rustfmt. Retain the source
// paths in the report so a finding can be located in the original crate.
const tree = mkdtempSync(join(tmpdir(), "aetrain-clones-"));
try {
  for (const file of globSync("packages/rust/*/src/**/*.rs", { cwd: "../.." })) {
    if (/(_tests|\/test_\w+)\.rs$|\/tests\//.test(file)) continue;
    const source = readFileSync(join("../..", file), "utf8")
      .replace(/^#\[cfg\(test\)\]\s*mod \w+\s*\{[\s\S]*?^\}[ \t]*$/gm, "");
    const path = join(tree, file);
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, source);
  }
  const result = spawnSync("jscpd", [
    "src", tree, "--format", "typescript,rust", "--ignore", "**/*.test.ts,**/attribution/sources.ts",
    "--min-tokens", "60", "--threshold", "2", "--fail-on-empty", "--reporters", "console"
  ], { stdio: "inherit" });
  if (result.error) throw result.error;
  process.exitCode = result.status ?? 1;
} finally {
  rmSync(tree, { force: true, recursive: true });
}

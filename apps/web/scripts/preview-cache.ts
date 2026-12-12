import { createHash } from "node:crypto";
import { readFileSync, statSync, writeFileSync, unlinkSync } from "node:fs";
import { join } from "node:path";

// A local speedup only. Never substitutes for pipeline --locked verification.
// Include the fetcher's SHA and file metadata instead of re-reading GB-sized
// archives. Record the canonical outputs too, so another run invalidates us.
function signature(path: string) {
  const stat = statSync(path, { bigint: true });
  return [stat.size.toString(), stat.mtimeNs.toString(), stat.ino.toString()];
}

function outputs(dir: string) {
  const canonical = join(dir, "canonical");
  const manifest = join(canonical, "edge-geometries.manifest.json");
  const { chunks } = JSON.parse(readFileSync(manifest, "utf8")) as { chunks: { file: string }[] };
  return [
    join(dir, "artifact-manifest.json"), manifest,
    ...["bundle", "issues", "duplicate-candidates", "station-mappings", "services"]
      .map(name => join(canonical, name + ".json")),
    ...chunks.map(({ file }) => join(canonical, file))
  ].map(signature);
}

interface PreviewInputs {
  dir: string;
  stamp: string;
  inputs: unknown[];
  files: string[];
  force?: boolean;
}

export function previewBuild({ dir, stamp, inputs, files, force = false }: PreviewInputs, run: () => void) {
  const key = createHash("sha256")
    .update(JSON.stringify([inputs, files.map(signature)]))
    .digest("hex");
  try {
    const saved = JSON.parse(readFileSync(stamp, "utf8"));
    if (!force && saved.key === key && JSON.stringify(outputs(dir)) === JSON.stringify(saved.outputs)) {
      return "reused";
    }
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT" && !(error instanceof SyntaxError)) throw error;
  }
  // An interrupted rebuild must not leave the previous stamp valid.
  try {
    unlinkSync(stamp);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
  run();
  writeFileSync(stamp, JSON.stringify({ key, outputs: outputs(dir) }));
  return "built";
}

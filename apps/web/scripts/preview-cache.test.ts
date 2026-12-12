import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, unlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { previewBuild } from "./preview-cache.ts";

test("preview reuse requires matching inputs and complete outputs", t => {
  const dir = mkdtempSync(join(tmpdir(), "aetrain-preview-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const canonical = join(dir, "canonical");
  mkdirSync(canonical);
  const feed = join(dir, "feed.zip");
  const stamp = join(dir, "test.stamp");
  writeFileSync(feed, "v1");
  const options = { dir, stamp, files: [feed], inputs: ["configuration"] };
  const build = () => {
    writeFileSync(join(dir, "artifact-manifest.json"), "{}");
    for (const name of ["bundle", "issues", "duplicate-candidates", "station-mappings", "services", "chunk"]) {
      writeFileSync(join(canonical, name + ".json"), "{}");
    }
    writeFileSync(join(canonical, "edge-geometries.manifest.json"), '{"chunks":[{"file":"chunk.json"}]}');
  };
  assert.equal(previewBuild(options, build), "built");
  assert.equal(previewBuild(options, () => assert.fail("cache miss")), "reused");
  unlinkSync(join(canonical, "chunk.json"));
  assert.equal(previewBuild(options, build), "built");
  writeFileSync(feed, "updated");
  assert.equal(previewBuild(options, build), "built");
  options.inputs.push("new settings");
  assert.equal(previewBuild(options, build), "built");
  assert.throws(() => previewBuild({ ...options, force: true }, () => { throw Error("interrupted"); }));
  assert.equal(previewBuild(options, build), "built");
});

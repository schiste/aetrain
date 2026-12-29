#!/usr/bin/env node
// publish-dataset.mjs
// -----------------------------------------------------------------------------
// Publish a versioned dataset (see docs/data-storage.md) to the R2 bucket.
//
//   node scripts/publish-dataset.mjs --input <layout root> [options]
//
// <layout root> is the directory produced by
//   cargo run -p aetrain-pipeline -- layout --input <flat dir> --dataset-out <root>
// (or `run ... --dataset-out <root>`), i.e. it contains
//   datasets/current.json and datasets/<dataset_version>/{manifest.json,...}
//
// Order of operations (the pointer is only moved after everything verifies):
//   1. verify the local layout against manifest.json (size + sha256)
//   2. upload every artifact as an immutable object
//        Cache-Control: public, max-age=31536000, immutable
//        Content-Type from the manifest; JSON is brotli-precompressed and
//        stored with Content-Encoding: br (Cloudflare decompresses for
//        clients that do not accept br, so identity fetches still work)
//   3. upload manifest.json last among the version's objects
//   4. re-download every object from the PUBLIC URL (Accept-Encoding:
//      identity) and verify size + sha256 against the manifest
//   5. upload datasets/current.json (Cache-Control: public, max-age=60) and
//      verify it
//
// Options:
//   --input DIR         layout root (required)
//   --bucket NAME       R2 bucket (default aetrain-data)
//   --public-url URL    public base URL (default $AETRAIN_DATA_PUBLIC_URL or
//                       the r2.dev URL below)
//   --concurrency N     parallel wrangler uploads / downloads (default 6)
//   --resume            skip objects whose public copy already verifies
//   --no-current        upload + verify the version but do not move current.json
//   --dry-run           print the plan (sizes, compression) and exit; no network
//                       writes, no wrangler calls
//
// Uploads use `npx wrangler r2 object put --remote`: the logged-in OAuth
// session locally, or CLOUDFLARE_API_TOKEN + CLOUDFLARE_ACCOUNT_ID from the
// environment in CI (.github/workflows/data-refresh.yml, docs/data-refresh.md).
// -----------------------------------------------------------------------------

import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { promisify } from "node:util";
import { brotliCompressSync, constants as zlibConstants } from "node:zlib";

const execFileAsync = promisify(execFile);

const installedWrangler = process.env.AETRAIN_WRANGLER === "wrangler";
const DEFAULT_PUBLIC_URL = "https://pub-8807a773ee174142b7b6f969cc5e3581.r2.dev";
const IMMUTABLE_CACHE = "public, max-age=31536000, immutable";
const POINTER_CACHE = "public, max-age=60, must-revalidate";

function parseArgs(argv) {
  const args = {
    input: null,
    bucket: "aetrain-data",
    publicUrl: process.env.AETRAIN_DATA_PUBLIC_URL || DEFAULT_PUBLIC_URL,
    concurrency: 6,
    resume: false,
    moveCurrent: true,
    dryRun: false
  };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    const value = () => {
      i += 1;
      if (i >= argv.length) throw new Error(`missing value for ${flag}`);
      return argv[i];
    };
    switch (flag) {
      case "--input": args.input = resolve(value()); break;
      case "--bucket": args.bucket = value(); break;
      case "--public-url": args.publicUrl = value(); break;
      case "--concurrency": args.concurrency = Math.max(1, Number(value())); break;
      case "--resume": args.resume = true; break;
      case "--no-current": args.moveCurrent = false; break;
      case "--dry-run": args.dryRun = true; break;
      case "--help": case "-h":
        console.log(readFileSync(new URL(import.meta.url), "utf8").split("\n").slice(1, 42).join("\n"));
        process.exit(0);
        break;
      default: throw new Error(`unknown argument: ${flag}`);
    }
  }
  if (!args.input) throw new Error("--input <layout root> is required");
  const root = URL.parse(args.publicUrl);
  if (!root || !["http:", "https:"].includes(root.protocol) || root.username || root.password || root.search || root.hash) {
    throw new Error("Expected a public HTTP(S) dataset root without credentials, query or fragment");
  }
  args.publicUrl = args.publicUrl.replace(/\/+$/, "");
  return args;
}

const sha256 = (buffer) => createHash("sha256").update(buffer).digest("hex");
const mb = (bytes) => `${(bytes / 1024 / 1024).toFixed(2)} MB`;

async function pool(items, concurrency, worker) {
  const results = new Array(items.length);
  let next = 0;
  async function run() {
    while (true) {
      const index = next;
      next += 1;
      if (index >= items.length) return;
      results[index] = await worker(items[index], index);
    }
  }
  await Promise.all(Array.from({ length: Math.min(concurrency, items.length) }, run));
  return results;
}

function loadLayout(root) {
  const currentPath = join(root, "datasets", "current.json");
  if (!existsSync(currentPath)) throw new Error(`${currentPath} not found`);
  const currentBytes = readFileSync(currentPath);
  const current = JSON.parse(currentBytes.toString("utf8"));
  const datasetDir = join(root, current.base_path);
  const manifestBytes = readFileSync(join(datasetDir, current.manifest_path));
  if (sha256(manifestBytes) !== current.manifest_sha256) {
    throw new Error("manifest.json sha256 does not match current.json");
  }
  const manifest = JSON.parse(manifestBytes.toString("utf8"));
  if (manifest.dataset_version !== current.dataset_version) {
    throw new Error("manifest and current.json disagree on dataset_version");
  }
  return { currentBytes, current, datasetDir, manifest, manifestBytes };
}

function verifyLocal(layout) {
  for (const artifact of layout.manifest.artifacts) {
    const bytes = readFileSync(join(layout.datasetDir, artifact.path));
    if (bytes.length !== artifact.size || sha256(bytes) !== artifact.sha256) {
      throw new Error(`local artifact ${artifact.path} does not match manifest`);
    }
  }
}

function prepareObject(layout, artifact, stagingDir) {
  const source = join(layout.datasetDir, artifact.path);
  const raw = readFileSync(source);
  const key = `${layout.current.base_path}${artifact.path}`;
  const isJson = artifact.content_type === "application/json";
  if (isJson && raw.length > 1024) {
    const compressed = brotliCompressSync(raw, {
      params: {
        [zlibConstants.BROTLI_PARAM_QUALITY]: key.startsWith("departures/") ? 5 : 11,
        [zlibConstants.BROTLI_PARAM_LGWIN]: 24,
        [zlibConstants.BROTLI_PARAM_SIZE_HINT]: raw.length
      }
    });
    if (compressed.length < raw.length * 0.95) {
      const file = join(stagingDir, `${sha256(Buffer.from(key))}.br`);
      writeFileSync(file, compressed);
      return { key, file, encoding: "br", storedBytes: compressed.length, artifact };
    }
  }
  return { key, file: source, encoding: null, storedBytes: raw.length, artifact };
}

async function wranglerPut(bucket, key, file, contentType, cacheControl, encoding) {
  const args = [
    "wrangler", "r2", "object", "put", `${bucket}/${key}`,
    "--file", file,
    "--content-type", contentType,
    "--cache-control", cacheControl,
    "--remote"
  ];
  if (encoding) args.push("--content-encoding", encoding);
  for (let attempt = 1; ; attempt += 1) {
    try {
      // Prefer an installed CLI for bulk uploads. Avoid resolving npm for each shard.
      if (installedWrangler) {
        await execFileAsync("wrangler", args.slice(1), { maxBuffer: 16 * 1024 * 1024 });
      } else {
        await execFileAsync("npx", args, { maxBuffer: 16 * 1024 * 1024 });
      }
      return;
    } catch (error) {
      if (attempt >= 3) {
        // Wrangler stderr may contain request credentials. Keep the original
        // exception for callers but only print the safe message at the CLI.
        throw new Error(`upload of ${key} failed after ${attempt} attempts (exit ${error.code ?? "unknown"})`, { cause: error });
      }
    }
  }
}

async function fetchIdentity(url) {
  // identity => Cloudflare serves decompressed bytes even when the stored
  // object carries Content-Encoding: br.
  // Transient network errors (DNS, resets, a loaded machine) are retried with
  // backoff; an HTTP error status is a real answer and is returned as-is.
  let lastError = null;
  for (let attempt = 1; attempt <= 5; attempt += 1) {
    try {
      const response = await fetch(url, { headers: { "accept-encoding": "identity" }, cache: "no-store" });
      if (!response.ok) return { ok: false, status: response.status };
      return { ok: true, bytes: Buffer.from(await response.arrayBuffer()), headers: response.headers };
    } catch (error) {
      lastError = error;
      await new Promise((resolveDelay) => setTimeout(resolveDelay, attempt * 1500));
    }
  }
  return { ok: false, status: `network error (${lastError?.cause?.code ?? lastError?.message})` };
}

async function verifyRemote(publicUrl, key, expected) {
  const result = await fetchIdentity(`${publicUrl}/${key}`);
  if (!result.ok) return { ok: false, reason: typeof result.status === "number" ? `HTTP ${result.status}` : result.status };
  if (result.bytes.length !== expected.size) return { ok: false, reason: `size ${result.bytes.length} != ${expected.size}` };
  if (sha256(result.bytes) !== expected.sha256) return { ok: false, reason: "sha256 mismatch" };
  return { ok: true };
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const layout = loadLayout(args.input);
  const { manifest, current } = layout;
  const prefix = current.base_path;
  if (!prefix.startsWith("datasets/") && args.moveCurrent) {
    throw new Error("Departure indexes and rail extracts require --no-current to preserve the rail dataset pointer");
  }
  console.log(`dataset ${current.dataset_version}: ${manifest.artifact_count} artifacts, ${mb(manifest.total_bytes)} raw`);
  verifyLocal(layout);
  console.log("local layout verified against manifest.json");

  const staging = mkdtempSync(join(tmpdir(), "aetrain-publish-"));
  try {
    mkdirSync(staging, { recursive: true });
    const objects = manifest.artifacts.map((artifact) => ({
      key: `${prefix}${artifact.path}`,
      artifact
    }));

    if (args.dryRun) {
      // Compression is the slow step, so it only runs here and for objects that
      // actually need uploading (never for objects --resume already verified).
      const prepared = objects.map((object) => prepareObject(layout, object.artifact, staging));
      const stored = prepared.reduce((sum, object) => sum + object.storedBytes, 0);
      console.log(`prepared ${prepared.length} objects: ${mb(stored)} stored (brotli for JSON)`);
      const brCount = prepared.filter((o) => o.encoding).length;
      console.log(`[dry-run] bucket=${args.bucket} public=${args.publicUrl}`);
      console.log(`[dry-run] would upload ${objects.length} objects under ${prefix} (${brCount} brotli) + ${prefix}manifest.json`);
      for (const object of prepared.slice(0, 8)) {
        console.log(`[dry-run]   ${object.key} ${mb(object.artifact.size)} -> ${mb(object.storedBytes)}${object.encoding ? " (br)" : ""}`);
      }
      if (prepared.length > 8) console.log(`[dry-run]   ... ${prepared.length - 8} more`);
      console.log(`[dry-run] ${args.moveCurrent ? "would then" : "would NOT"} upload datasets/current.json (${POINTER_CACHE}) after verification`);
      return;
    }

    let todo = objects;
    if (args.resume) {
      const flags = await pool(objects, args.concurrency, async (object) =>
        (await verifyRemote(args.publicUrl, object.key, object.artifact)).ok);
      todo = objects.filter((_, index) => !flags[index]);
      console.log(`resume: ${objects.length - todo.length} already published, ${todo.length} to upload`);
    }

    let done = 0;
    await pool(todo, args.concurrency, async (entry) => {
      const object = prepareObject(layout, entry.artifact, staging);
      await wranglerPut(args.bucket, object.key, object.file, object.artifact.content_type, IMMUTABLE_CACHE, object.encoding);
      done += 1;
      if (done % 20 === 0 || done === todo.length) console.log(`uploaded ${done}/${todo.length}`);
    });

    // manifest.json goes up after every artifact it lists.
    await wranglerPut(args.bucket, `${prefix}manifest.json`, join(layout.datasetDir, "manifest.json"), "application/json", IMMUTABLE_CACHE, null);

    console.log("verifying every object from the public URL ...");
    const failures = [];
    await pool(objects, args.concurrency, async (object) => {
      const result = await verifyRemote(args.publicUrl, object.key, object.artifact);
      if (!result.ok) failures.push(`${object.key}: ${result.reason}`);
    });
    const manifestCheck = await verifyRemote(args.publicUrl, `${prefix}manifest.json`, {
      size: layout.manifestBytes.length,
      sha256: current.manifest_sha256
    });
    if (!manifestCheck.ok) failures.push(`${prefix}manifest.json: ${manifestCheck.reason}`);
    if (failures.length > 0) {
      console.error(`verification failed for ${failures.length} object(s); current.json NOT updated`);
      for (const failure of failures.slice(0, 20)) console.error(`  ${failure}`);
      process.exitCode = 1;
      return;
    }
    console.log(`verified ${objects.length + 1} objects (size + sha256)`);

    if (!args.moveCurrent) {
      console.log("--no-current: leaving datasets/current.json untouched");
      return;
    }
    const currentFile = join(staging, "current.json");
    writeFileSync(currentFile, layout.currentBytes);
    await wranglerPut(args.bucket, "datasets/current.json", currentFile, "application/json", POINTER_CACHE, null);
    const published = await fetchIdentity(`${args.publicUrl}/datasets/current.json`);
    if (!published.ok || !published.bytes.equals(layout.currentBytes)) {
      console.error("current.json verification failed after upload");
      process.exitCode = 1;
      return;
    }
    console.log(`published ${current.dataset_version}: ${args.publicUrl}/datasets/current.json`);
  } finally {
    rmSync(staging, { recursive: true, force: true });
  }
}

main().catch((error) => {
  console.error(error.message || error);
  process.exit(1);
});

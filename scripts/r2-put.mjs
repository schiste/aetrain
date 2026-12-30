#!/usr/bin/env node
// r2-put.mjs
// -----------------------------------------------------------------------------
// Upload one object to R2. Used by publish-dataset.mjs and rollback-dataset.sh.
//
//   node scripts/r2-put.mjs --bucket NAME --key KEY --file FILE \
//     --content-type TYPE --cache-control VALUE [--content-encoding br]
//
// With R2_ACCESS_KEY_ID, R2_SECRET_ACCESS_KEY and CLOUDFLARE_ACCOUNT_ID set (CI),
// it calls R2's S3 API directly: those keys can be limited to a single bucket,
// which a Cloudflare API token for wrangler cannot. With neither key set it uses
// the local `wrangler login` session. See docs/data-refresh.md.
// -----------------------------------------------------------------------------

import { execFile } from "node:child_process";
import { createHash, createHmac } from "node:crypto";
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { parseArgs, promisify } from "node:util";

const execFileAsync = promisify(execFile);
const ATTEMPTS = 4;

const sha256 = (data) => createHash("sha256").update(data).digest("hex");
const hmac = (key, data) => createHmac("sha256", key).update(data).digest();

// encodeURIComponent leaves !'()* alone; AWS Signature Version 4 does not.
const encodeSegment = (segment) => encodeURIComponent(segment)
  .replace(/[!'()*]/g, (char) => `%${char.charCodeAt(0).toString(16).toUpperCase()}`);
export const encodeKey = (key) => key.split("/").map(encodeSegment).join("/");

/** `headers` plus the AWS Signature Version 4 headers. `path` must be encoded. */
export function signPut({ host, path, headers, body, accessKeyId, secretAccessKey, region, now = new Date() }) {
  const timestamp = now.toISOString().replace(/[-:]|\.\d{3}/g, "");
  const day = timestamp.slice(0, 8);
  const payloadHash = sha256(body);
  const signed = { ...headers, "x-amz-content-sha256": payloadHash, "x-amz-date": timestamp };
  const canonical = Object.entries({ ...signed, host })
    .map(([name, value]) => [name.toLowerCase(), value.trim()])
    .sort(([a], [b]) => (a < b ? -1 : 1));
  const names = canonical.map(([name]) => name).join(";");
  const request = ["PUT", path, "", ...canonical.map((entry) => entry.join(":")), "", names, payloadHash].join("\n");
  const scope = `${day}/${region}/s3/aws4_request`;
  const key = [day, region, "s3", "aws4_request"].reduce(hmac, `AWS4${secretAccessKey}`);
  const signature = hmac(key, ["AWS4-HMAC-SHA256", timestamp, scope, sha256(request)].join("\n")).toString("hex");
  signed.authorization = `AWS4-HMAC-SHA256 Credential=${accessKeyId}/${scope}, SignedHeaders=${names}, Signature=${signature}`;
  return signed;
}

/** R2 keys from the environment, or null when uploads go through wrangler. */
export function r2Credentials(env = process.env) {
  const { R2_ACCESS_KEY_ID: accessKeyId, R2_SECRET_ACCESS_KEY: secretAccessKey, CLOUDFLARE_ACCOUNT_ID: accountId } = env;
  if (!accessKeyId && !secretAccessKey) return null;
  if (!accessKeyId || !secretAccessKey || !accountId) {
    throw new Error("set R2_ACCESS_KEY_ID, R2_SECRET_ACCESS_KEY and CLOUDFLARE_ACCOUNT_ID together");
  }
  return { accessKeyId, secretAccessKey, accountId };
}

/** PUT through the S3 API. Network errors, 429 and 5xx are retried. */
export async function s3Put(object, credentials, { fetchImpl = fetch, backoffMs = 1500 } = {}) {
  const host = `${credentials.accountId}.r2.cloudflarestorage.com`;
  const path = `/${encodeSegment(object.bucket)}/${encodeKey(object.key)}`;
  const body = readFileSync(object.file);
  const headers = { "content-type": object.contentType, "cache-control": object.cacheControl };
  if (object.encoding) headers["content-encoding"] = object.encoding;
  for (let attempt = 1; ; attempt += 1) {
    let reason;
    let retry = true;
    try {
      // Signed per attempt: a signature is only valid for a few minutes.
      const response = await fetchImpl(`https://${host}${path}`, {
        method: "PUT",
        headers: signPut({ host, path, headers, body, region: "auto", ...credentials }),
        body
      });
      const text = await response.text();
      if (response.ok) return;
      // Only the error code: the rest of the reply can echo the access key id.
      reason = `HTTP ${response.status} ${/<Code>(\w+)<\/Code>/.exec(text)?.[1] ?? ""}`.trim();
      retry = response.status === 429 || response.status >= 500;
    } catch (error) {
      reason = `network error ${error.cause?.code ?? error.name}`;
    }
    if (!retry || attempt >= ATTEMPTS) {
      throw new Error(`upload of ${object.key} failed after ${attempt} attempt(s): ${reason}`);
    }
    await new Promise((resolve) => setTimeout(resolve, backoffMs * attempt));
  }
}

async function wranglerPut({ bucket, key, file, contentType, cacheControl, encoding }) {
  const args = [
    "r2", "object", "put", `${bucket}/${key}`,
    "--file", file,
    "--content-type", contentType,
    "--cache-control", cacheControl,
    "--remote"
  ];
  if (encoding) args.push("--content-encoding", encoding);
  // Prefer an installed CLI for bulk uploads. Avoid resolving npm for each shard.
  const [command, prefix] = process.env.AETRAIN_WRANGLER === "wrangler" ? ["wrangler", []] : ["npx", ["--yes", "wrangler"]];
  for (let attempt = 1; ; attempt += 1) {
    try {
      await execFileAsync(command, [...prefix, ...args], { maxBuffer: 16 * 1024 * 1024 });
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

/** Upload { bucket, key, file, contentType, cacheControl, encoding? }. */
export async function putObject(object) {
  const credentials = r2Credentials();
  await (credentials ? s3Put(object, credentials) : wranglerPut(object));
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  try {
    const names = ["bucket", "key", "file", "content-type", "cache-control", "content-encoding"];
    const { values } = parseArgs({ options: Object.fromEntries(names.map((name) => [name, { type: "string" }])) });
    for (const name of names.slice(0, 5)) if (!values[name]) throw new Error(`--${name} is required`);
    await putObject({
      bucket: values.bucket,
      key: values.key,
      file: values.file,
      contentType: values["content-type"],
      cacheControl: values["cache-control"],
      encoding: values["content-encoding"]
    });
  } catch (error) {
    console.error(`error: ${error.message}`);
    process.exit(1);
  }
}

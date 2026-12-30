import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";

import { encodeKey, r2Credentials, s3Put, signPut } from "./r2-put.mjs";

const credentials = { accessKeyId: "id", secretAccessKey: "test-value", accountId: "acct" };

function withObject(run) {
  const dir = mkdtempSync(join(tmpdir(), "aetrain-r2-put-"));
  const file = join(dir, "a.json");
  writeFileSync(file, "{}");
  const object = { bucket: "b", key: "datasets/v 1/a.json", file, contentType: "application/json", cacheControl: "public, max-age=60", encoding: "br" };
  return run(object).finally(() => rmSync(dir, { recursive: true, force: true }));
}

test("signature matches the PUT example in the AWS Signature Version 4 docs", () => {
  const { authorization } = signPut({
    host: "examplebucket.s3.amazonaws.com",
    path: `/${encodeKey("test$file.text")}`,
    headers: { date: "Fri, 24 May 2013 00:00:00 GMT", "x-amz-storage-class": "REDUCED_REDUNDANCY" },
    body: "Welcome to Amazon S3.",
    // Published example values, not real credentials.
    accessKeyId: "AKIAIOSFODNN7EXAMPLE",
    secretAccessKey: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
    region: "us-east-1",
    now: new Date("2013-05-24T00:00:00Z")
  });
  assert.match(authorization, /SignedHeaders=date;host;x-amz-content-sha256;x-amz-date;x-amz-storage-class,/);
  assert.match(authorization, /Signature=98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd$/);
});

test("uploads to the account endpoint with the object's metadata, retrying server errors", () => withObject(async (object) => {
  const calls = [];
  const fetchImpl = async (url, init) => {
    calls.push({ url, init });
    return new Response("", { status: calls.length === 1 ? 503 : 200 });
  };
  await s3Put(object, credentials, { fetchImpl, backoffMs: 0 });
  assert.equal(calls.length, 2);
  assert.equal(calls[1].url, "https://acct.r2.cloudflarestorage.com/b/datasets/v%201/a.json");
  assert.equal(calls[1].init.method, "PUT");
  assert.equal(calls[1].init.body.toString(), "{}");
  assert.equal(calls[1].init.headers["content-type"], "application/json");
  assert.equal(calls[1].init.headers["cache-control"], "public, max-age=60");
  assert.equal(calls[1].init.headers["content-encoding"], "br");
}));

test("a refused key fails at once and never prints the reply or the credentials", () => withObject(async (object) => {
  let calls = 0;
  const fetchImpl = async () => {
    calls += 1;
    return new Response("<Error><Code>AccessDenied</Code><AWSAccessKeyId>leak</AWSAccessKeyId></Error>", { status: 403 });
  };
  await assert.rejects(s3Put(object, credentials, { fetchImpl, backoffMs: 0 }), (error) => {
    assert.match(error.message, /HTTP 403 AccessDenied$/);
    assert.doesNotMatch(error.message, /leak|test-value/);
    return true;
  });
  assert.equal(calls, 1);
}));

test("without keys wrangler is used; a partial set is an error", () => {
  assert.equal(r2Credentials({ CLOUDFLARE_ACCOUNT_ID: "acct" }), null);
  assert.throws(() => r2Credentials({ R2_ACCESS_KEY_ID: "id" }), /together/);
  assert.throws(() => r2Credentials({ R2_ACCESS_KEY_ID: "id", R2_SECRET_ACCESS_KEY: "test-value" }), /together/);
});

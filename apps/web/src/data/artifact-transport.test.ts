import assert from "node:assert/strict";
import test from "node:test";
import { createDiagnostics } from "../app-shell/diagnostics.ts";
import { ArtifactHttpError, artifactTransport } from "./artifact-transport.ts";

const transport = artifactTransport(createDiagnostics("test/artifacts"));
const paths = ["https://first.example/", "https://second.example/"];
function check(value: unknown, context: string): asserts value is number {
  if (typeof value !== "number") throw new Error(`Invalid data in ${context}`);
}

test("missing resources and SPA fallback HTML are absent only for optional reads", async (t) => {
  t.mock.method(globalThis, "fetch", async (url: URL, init: RequestInit) => {
    assert.equal(init.credentials, "omit");
    return url.hostname === "first.example" ? new Response(null, { status: 404 }) :
      new Response("<html>", { headers: { "content-type": "Text/HTML; charset=utf-8" } });
  });
  assert.equal(await transport.fetchOptionalJsonWithFallback(paths, "data.json", check), null);
  await assert.rejects(transport.fetchJsonWithFallback(paths, "data.json"),
    (error) => error instanceof ArtifactHttpError && error.artifactStatus === 404);
});

test("a missing mirror cannot hide a prior server error or malformed data", async (t) => {
  t.mock.method(globalThis, "fetch", async (url: URL) => {
    if (url.hostname === "second.example") return new Response(null, { status: 404 });
    return url.pathname === "/invalid" ? Response.json(false) : new Response(null, { status: 503 });
  });
  await assert.rejects(transport.fetchOptionalJsonWithFallback(paths, "invalid", check), /first.example\/invalid/);
  await assert.rejects(transport.fetchOptionalJsonWithFallback(paths, "retry", check), /HTTP 503/);
});

test("successful fallback returns the selected base path for subsequent chunks", async (t) => {
  t.mock.method(globalThis, "fetch", async (url: URL) => {
    if (url.hostname === "first.example") throw new Error("offline");
    return Response.json(42);
  });
  assert.equal(await transport.fetchJsonWithFallback(paths, "count"), 42);
  assert.deepEqual(await transport.fetchOptionalJsonWithFallback(paths, "count", check),
    { basePath: paths[1], json: 42 });
});

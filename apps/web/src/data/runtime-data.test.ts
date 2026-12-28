import test from "node:test";
import assert from "node:assert/strict";
import { loadRuntimePlaces } from "./runtime-data.ts";

const manifestFile = "service-places.manifest.json";

function mockWorker(t: test.TestContext, send: (reply: (data: object) => void) => void) {
  let terminated = 0;
  let fallbackRequests = 0;
  class WorkerMock extends EventTarget {
    terminate() { terminated++; }
    postMessage({ requestId }: { requestId: string }) {
      send((data) => this.dispatchEvent(new MessageEvent("message", { data: { requestId, ...data } })));
    }
  }
  for (const [key, value] of Object.entries({
    Worker: WorkerMock,
    window: { location: { origin: "https://example.org" } }
  })) {
    const old = Object.getOwnPropertyDescriptor(globalThis, key);
    Object.defineProperty(globalThis, key, { configurable: true, value });
    t.after(() => {
      if (old) Object.defineProperty(globalThis, key, old);
      else Reflect.deleteProperty(globalThis, key);
    });
  }
  t.mock.method(globalThis, "fetch", async (url: string | URL) => {
    if (String(url).endsWith(manifestFile)) fallbackRequests++;
    return new Response(null, { status: 404 });
  });
  return () => ({ terminated, fallbackRequests });
}

function chunk(file: string) {
  return {
    type: "runtime-place-chunk",
    chunk: { chunkFile: file, places: [], loadedCount: 1, totalCount: 2 }
  };
}

test("place callback rejection settles without a terminal reply or inline replay", { timeout: 2000 }, async (t) => {
  const counts = mockWorker(t, (reply) => {
    reply(chunk("a"));
    reply(chunk("b"));
  });
  const failure = new Error("map failure");
  const applied: string[] = [];
  await assert.rejects(loadRuntimePlaces({
    manifestFile,
    async onChunk({ chunkFile }) { applied.push(chunkFile); throw failure; }
  }), (error) => error instanceof Error && error.cause === failure);
  assert.deepEqual(applied, ["a"]);
  assert.deepEqual(counts(), { terminated: 1, fallbackRequests: 0 });
});

test("terminal success waits for all serial callbacks and ignores duplicate replies", async (t) => {
  const counts = mockWorker(t, (reply) => {
    reply(chunk("a"));
    reply(chunk("b"));
    reply({ ok: true, loadedChunkFiles: ["a", "b"] });
    reply(chunk("late"));
  });
  const applied: string[] = [];
  const result = await loadRuntimePlaces({
    manifestFile,
    async onChunk({ chunkFile }) {
      applied.push(chunkFile);
      await Promise.resolve();
      applied.push(chunkFile);
    }
  });
  assert.deepEqual(applied, ["a", "a", "b", "b"]);
  assert.deepEqual(result, { places: [], loadedChunkFiles: ["a", "b"] });
  assert.deepEqual(counts(), { terminated: 1, fallbackRequests: 0 });
});

test("malformed success triggers inline fallback only after pending callbacks settle", async (t) => {
  const counts = mockWorker(t, (reply) => {
    reply(chunk("a"));
    reply({ ok: true });
  });
  await loadRuntimePlaces({
    manifestFile,
    async onChunk() {
      await new Promise(resolve => setTimeout(resolve, 5));
      assert.equal(counts().fallbackRequests, 0);
    }
  });
  assert.deepEqual(counts(), { terminated: 1, fallbackRequests: 1 });
});

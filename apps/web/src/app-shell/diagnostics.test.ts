import test from "node:test";
import assert from "node:assert/strict";

import {
  createDiagnostics,
  ingestRelayedEvent,
  installRelayHook
} from "./diagnostics.ts";
import type { DiagnosticsEvent } from "../types/diagnostics.ts";

test("diagnostics buffer keeps debug events even when console output is filtered", () => {
  const restore = installConsoleSpies();
  delete globalThis.__AETRAIN_DIAGNOSTICS__;
  globalThis.__AETRAIN_DIAGNOSTICS_CONSOLE_LEVEL__ = "info";

  try {
    const diagnostics = createDiagnostics("test/diagnostics");
    diagnostics.debug("hidden-debug", { value: 1 });

    const store = globalThis.__AETRAIN_DIAGNOSTICS__!;
    assert.equal(store.consoleLevel, "info");
    assert.equal(store.events.at(-1)!.message, "hidden-debug");
    assert.equal(restore.calls.debug.length, 0);
  } finally {
    delete globalThis.__AETRAIN_DIAGNOSTICS__;
    delete globalThis.__AETRAIN_DIAGNOSTICS_CONSOLE_LEVEL__;
    restore.restore();
  }
});

test("diagnostics store exposes runtime tuning for console level and max events", () => {
  const restore = installConsoleSpies();
  delete globalThis.__AETRAIN_DIAGNOSTICS__;
  globalThis.__AETRAIN_DIAGNOSTICS_CONSOLE_LEVEL__ = "warn";

  try {
    const diagnostics = createDiagnostics("test/diagnostics");
    const store = globalThis.__AETRAIN_DIAGNOSTICS__!;
    store.setConsoleLevel("debug");
    store.setMaxEvents(2);

    diagnostics.debug("first");
    diagnostics.info("second");
    diagnostics.warn("third");

    assert.equal(store.events.length, 2);
    assert.deepEqual(store.events.map((event: { message: string }) => event.message), ["second", "third"]);
    assert.equal(restore.calls.debug.length >= 1, true);
  } finally {
    delete globalThis.__AETRAIN_DIAGNOSTICS__;
    delete globalThis.__AETRAIN_DIAGNOSTICS_CONSOLE_LEVEL__;
    restore.restore();
  }
});

test("installRelayHook fires on every logged event and is reversible", () => {
  const restore = installConsoleSpies();
  delete globalThis.__AETRAIN_DIAGNOSTICS__;
  globalThis.__AETRAIN_DIAGNOSTICS_CONSOLE_LEVEL__ = "silent";

  try {
    const diagnostics = createDiagnostics("test/relay");
    const captured: DiagnosticsEvent[] = [];
    const uninstall = installRelayHook((event) => {
      captured.push(event);
    });

    diagnostics.info("one");
    diagnostics.warn("two");
    assert.equal(captured.length, 2);
    assert.deepEqual(
      captured.map((event) => event.message),
      ["one", "two"]
    );

    uninstall();
    diagnostics.info("three");
    assert.equal(captured.length, 2);
  } finally {
    delete globalThis.__AETRAIN_DIAGNOSTICS__;
    delete globalThis.__AETRAIN_DIAGNOSTICS_CONSOLE_LEVEL__;
    restore.restore();
  }
});

test("ingestRelayedEvent appends foreign events under a scope prefix", () => {
  const restore = installConsoleSpies();
  delete globalThis.__AETRAIN_DIAGNOSTICS__;
  globalThis.__AETRAIN_DIAGNOSTICS_CONSOLE_LEVEL__ = "silent";

  try {
    createDiagnostics("test/relay-host");

    const foreign: DiagnosticsEvent = {
      index: 42,
      iso: "2026-05-12T00:00:00.000Z",
      elapsedMs: 123.4,
      level: "info",
      scope: "web/worker/planner",
      message: "worker say hi",
      data: { value: 9 }
    };
    ingestRelayedEvent(foreign, "worker:planner");

    const store = globalThis.__AETRAIN_DIAGNOSTICS__!;
    const last = store.events.at(-1)!;
    assert.equal(last.scope, "worker:planner:web/worker/planner");
    assert.equal(last.message, "worker say hi");
    // index is re-stamped to the host store's counter — the foreign one
    // is discarded.
    assert.notEqual(last.index, 42);
    // Original timing metadata is preserved verbatim.
    assert.equal(last.elapsedMs, 123.4);
  } finally {
    delete globalThis.__AETRAIN_DIAGNOSTICS__;
    delete globalThis.__AETRAIN_DIAGNOSTICS_CONSOLE_LEVEL__;
    restore.restore();
  }
});

interface ConsoleSpyCalls {
  debug: unknown[][];
  error: unknown[][];
  info: unknown[][];
  warn: unknown[][];
}

function installConsoleSpies(): { calls: ConsoleSpyCalls; restore: () => void } {
  const calls: ConsoleSpyCalls = {
    debug: [],
    error: [],
    info: [],
    warn: []
  };

  const original = {
    debug: console.debug,
    error: console.error,
    info: console.info,
    warn: console.warn
  };

  console.debug = (...args: unknown[]) => calls.debug.push(args);
  console.error = (...args: unknown[]) => calls.error.push(args);
  console.info = (...args: unknown[]) => calls.info.push(args);
  console.warn = (...args: unknown[]) => calls.warn.push(args);

  return {
    calls,
    restore() {
      console.debug = original.debug;
      console.error = original.error;
      console.info = original.info;
      console.warn = original.warn;
    }
  };
}

function readEvents(): DiagnosticsEvent[] {
  const store = globalThis.__AETRAIN_DIAGNOSTICS__;
  assert.ok(store);
  return store.dump();
}

test("console, store and outgoing relay receive only redacted snapshots", () => {
  const consoleSpy = installConsoleSpies();
  delete globalThis.__AETRAIN_DIAGNOSTICS__;
  try {
    const diagnostics = createDiagnostics("test/planner");
    const relayed: DiagnosticsEvent[] = [];
    installRelayHook((event) => relayed.push(event));
    const input = {
      request_id: "planner-12",
      query_length: 12,
      result_count: 7,
      nested: [{ Authorization: "private", "Set-Cookie": "private", api_key: "private",
        accessToken: "private", password: "private", email: "private" }],
      snapshot: { searchQuery: "private", trip: ["private"], daysInCity: { private: 3 } },
      query: "private", search_query: "private", hash: "#ui.q=private",
      before_trip: ["private"], resolved_trip: ["private"], city_name: "private",
      base_paths: ["https://private@example.org/data?token=private#private"]
    };
    diagnostics.info("request failed with Bearer private", input);
    const log = readEvents();
    assert.equal(log[0]?.data?.request_id, "planner-12");
    assert.equal(log[0]?.data?.query_length, 12);
    assert.equal(relayed[0]?.data?.result_count, 7);
    assert.ok(consoleSpy.calls.info.some((args) => String(args[0]).includes("request failed")));
    assert.doesNotMatch(JSON.stringify([log, relayed, consoleSpy.calls]), /private/);
    assert.equal(input.nested[0]?.Authorization, "private");
  } finally {
    delete globalThis.__AETRAIN_DIAGNOSTICS__;
    consoleSpy.restore();
  }
});

test("inbound worker diagnostics are redacted without losing timing or counts", () => {
  const consoleSpy = installConsoleSpies();
  delete globalThis.__AETRAIN_DIAGNOSTICS__;
  try {
    ingestRelayedEvent({
      index: 42, iso: "2026-05-12T00:00:00.000Z", elapsedMs: 42,
      level: "info", scope: "planner", message: "fetch https://example.org/?q=private",
      data: { query: "private", details: [{ "x-api-key": "private" }], duration_ms: 11 }
    }, "worker");
    const event = readEvents()[0];
    assert.equal(event?.elapsedMs, 42);
    assert.equal(event?.data?.duration_ms, 11);
    assert.doesNotMatch(JSON.stringify(event), /private/);
  } finally {
    delete globalThis.__AETRAIN_DIAGNOSTICS__;
    consoleSpy.restore();
  }
});

test("diagnostics preserve thrown errors and never stringify cyclic inputs as a fallback", () => {
  const consoleSpy = installConsoleSpies();
  delete globalThis.__AETRAIN_DIAGNOSTICS__;
  try {
    const diagnostics = createDiagnostics("test/errors");
    const data: Record<string, unknown> = { toString: () => "private" };
    data.self = data;
    diagnostics.warn("cycle", data);
    const cause = new Error("cause");
    const error = new Error("HTTP 403 Authorization: Bearer private", { cause });
    assert.throws(() => diagnostics.time("load", () => { throw error; }), (e) => e === error);
    assert.equal(error.cause, cause);
    const log = readEvents();
    assert.match(JSON.stringify(log), /HTTP 403/);
    assert.doesNotMatch(JSON.stringify([log, consoleSpy.calls]), /private/);
  } finally {
    delete globalThis.__AETRAIN_DIAGNOSTICS__;
    consoleSpy.restore();
  }
});

test("only well-formed relay envelopes reach application diagnostics", async () => {
  const { relayDiagnostic } = await import("./diagnostics.ts");
  assert.equal(relayDiagnostic({ requestId: "test" }, "worker"), false);
  assert.throws(() => relayDiagnostic({ __aetrain_diag: { level: "bad" } }, "worker"), /Invalid worker diagnostic/);
});

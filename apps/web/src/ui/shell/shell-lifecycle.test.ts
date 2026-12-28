import test from "node:test";
import assert from "node:assert/strict";
import { ShellLifecycle } from "./shell-lifecycle.ts";
import { InvalidStateTransitionError } from "../../lib/lifecycle.ts";

test("a late boot cannot activate or fail a replacement connection", async () => {
  const shell = new ShellLifecycle();
  const old = shell.connect();
  const late = Promise.resolve().then(() => shell.complete(old, "active"));
  shell.disconnect();
  const next = shell.connect();
  assert.equal(await late, false);
  assert.equal(shell.complete(old, "failed"), false);
  assert.equal(shell.phase, "starting");
  assert.ok(shell.complete(next, "active"));
  assert.equal(shell.phase, "active");
  assert.throws(() => shell.complete(next, "failed"), InvalidStateTransitionError);
  shell.disconnect();
  assert.ok(next.aborted);
});

test("failure cleans up exactly once and only a fresh connection can retry", () => {
  const shell = new ShellLifecycle();
  const signal = shell.connect();
  let releases = 0;
  signal.addEventListener("abort", () => releases++);
  assert.throws(() => shell.connect(), InvalidStateTransitionError);
  assert.throws(() => shell.complete(new AbortController().signal, "active"), InvalidStateTransitionError);
  shell.complete(signal, "failed");
  assert.equal(shell.phase, "failed");
  assert.throws(() => shell.connect(), InvalidStateTransitionError);
  shell.disconnect();
  shell.disconnect();
  assert.equal(releases, 1);
  assert.equal(shell.phase, "idle");
  assert.ok(!shell.connect().aborted);
});

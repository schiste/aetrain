import test from "node:test";
import assert from "node:assert/strict";
import { signal } from "../runtime/signal.ts";
import { temporaryText } from "./feedback.ts";

test("rapid identical messages survive the first timeout and cancel on teardown", t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const owner = new AbortController();
  const output = signal("");
  const announce = temporaryText(owner.signal, output, 6000, 60);
  announce("Copied");
  t.mock.timers.tick(1000);
  assert.equal(output.peek(), "Copied");
  announce("Copied");
  assert.equal(output.peek(), "");
  t.mock.timers.tick(5000);
  assert.equal(output.peek(), "Copied");
  t.mock.timers.tick(1000);
  assert.equal(output.peek(), "");
  announce("Too late");
  owner.abort();
  announce("Already closed");
  t.mock.timers.tick(100);
  assert.equal(output.peek(), "");
});

test("aborting a connection cancels a pending label reset", t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const owner = new AbortController();
  const output = signal("Share");
  const flash = temporaryText(owner.signal, output, 1500);
  flash("Copied");
  owner.abort();
  output.set("New session");
  flash("Old session");
  t.mock.timers.tick(1500);
  assert.equal(output.peek(), "New session");
});

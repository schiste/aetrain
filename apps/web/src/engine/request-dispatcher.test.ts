import test from "node:test";
import assert from "node:assert/strict";

import { AGING_PASS_LIMIT, createRequestDispatcher } from "./request-dispatcher.ts";

test("sends the first request immediately and holds the rest until settled", () => {
  const dispatcher = createRequestDispatcher();
  const sent: string[] = [];
  dispatcher.enqueue(2, () => sent.push("augment-1"));
  dispatcher.enqueue(2, () => sent.push("augment-2"));
  assert.deepEqual(sent, ["augment-1"]);
  assert.equal(dispatcher.waiting(), 1);
  dispatcher.settle();
  assert.deepEqual(sent, ["augment-1", "augment-2"]);
});

test("a search queued behind a backlog of augments jumps the queue", () => {
  // Regression: the search for a typed city name used to sit behind every
  // queued augment-geometry request, leaving the dropdown empty for seconds.
  const dispatcher = createRequestDispatcher();
  const sent: string[] = [];
  dispatcher.enqueue(2, () => sent.push("augment-1")); // in flight, cannot be preempted
  dispatcher.enqueue(2, () => sent.push("augment-2"));
  dispatcher.enqueue(2, () => sent.push("augment-3"));
  dispatcher.enqueue(1, () => sent.push("derive"));
  dispatcher.enqueue(0, () => sent.push("search"));
  dispatcher.settle();
  assert.deepEqual(sent, ["augment-1", "search"]);
  dispatcher.settle();
  assert.deepEqual(sent, ["augment-1", "search", "derive"]);
  dispatcher.settle();
  dispatcher.settle();
  assert.deepEqual(sent, ["augment-1", "search", "derive", "augment-2", "augment-3"]);
});

test("equal priorities stay first-in first-out", () => {
  const dispatcher = createRequestDispatcher();
  const sent: number[] = [];
  dispatcher.enqueue(0, () => sent.push(0));
  for (let i = 1; i <= 4; i += 1) dispatcher.enqueue(0, () => sent.push(i));
  for (let i = 0; i < 4; i += 1) dispatcher.settle();
  assert.deepEqual(sent, [0, 1, 2, 3, 4]);
});

test("reset drops waiting work and frees the worker", () => {
  const dispatcher = createRequestDispatcher();
  const sent: string[] = [];
  dispatcher.enqueue(0, () => sent.push("a"));
  dispatcher.enqueue(0, () => sent.push("b"));
  dispatcher.reset();
  assert.equal(dispatcher.waiting(), 0);
  dispatcher.enqueue(0, () => sent.push("c"));
  assert.deepEqual(sent, ["a", "c"]);
});

test("a steady stream of searches cannot starve a waiting geometry request", () => {
  const dispatcher = createRequestDispatcher();
  const sent: string[] = [];
  dispatcher.enqueue(0, () => sent.push("first"));
  dispatcher.enqueue(2, () => sent.push("tile"));
  for (let i = 0; i < AGING_PASS_LIMIT * 3; i += 1) {
    dispatcher.enqueue(0, () => sent.push("search"));
    dispatcher.settle();
    if (sent.includes("tile")) break;
  }
  assert.ok(sent.includes("tile"), "tile request was eventually sent");
  assert.ok(sent.indexOf("tile") > 1, "but still after earlier searches");
});

import test from "node:test";
import assert from "node:assert/strict";
import { isIndex, isQuery, isReply, isShard } from "./timetable-contracts.ts";

test("timetable indexes reference only available relative files", () => {
  const index = { start: "2026-03-01", days: 7, files: ["trains.json"], cities: { a: [0] } };
  assert.ok(isIndex(index));
  assert.ok(!isIndex({ ...index, start: "2026-02-31" }));
  assert.ok(!isIndex({ ...index, files: ["../other.json"] }));
  assert.ok(!isIndex({ ...index, cities: { a: [1] } }));
});

test("timetable shards check calendar, line and station references and complete call triples", () => {
  const shard = {
    stops: [["a", "1", "One", "Europe/London", ""], ["b", "2", "Two", "Europe/Paris", ""]],
    lines: [["route", "Europe/Paris", "Rail", "", ""]],
    services: ["010"],
    trains: [[0, 0, "44", [0, -1, 2000, 1, 3200, -1]]],
    fares: []
  };
  assert.ok(isShard(shard));
  assert.ok(!isShard({ ...shard, lines: [] }));
  assert.ok(!isShard({ ...shard, services: ["abc"] }));
  assert.ok(!isShard({ ...shard, stops: shard.stops.slice(0, 1) }));
  assert.ok(!isShard({ ...shard, trains: [[0, 0, "44", [0, -1, 2000, 1, 3200]]] }));
});

test("worker messages distinguish failures, progress and non-empty rides", () => {
  const query = { base: "https://example.org/data/", date: "2026-01-01", time: "08:00", from: "A", to: "B", connections: true };
  const result = { options: [], covered: false, start: query.date, end: query.date };
  assert.ok(isQuery(query));
  assert.ok(!isQuery({ ...query, time: "25:00" }));
  assert.ok(isReply({ result }));
  assert.ok(isReply({ error: true }));
  assert.ok(isReply({ progress: 1, total: 3 }));
  assert.ok(!isReply({ progress: 4, total: 3 }));
  assert.ok(!isReply({ result: { ...result, options: [[]] } }));
  assert.ok(!isReply({ result, error: true }));
});

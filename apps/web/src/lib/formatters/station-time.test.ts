import test from "node:test";
import assert from "node:assert/strict";
import { local, stationRange } from "./station-time.ts";

test("the route prints a shared date once and both dates on an overnight leg", () => {
  assert.equal(stationRange("2026-12-14 15:48", "2026-12-14 19:32"), "14 Dec 2026 · 15:48 → 19:32");
  assert.equal(stationRange("2026-12-31 22:00", "2027-01-01 09:00"), "31 Dec 2026 · 22:00 → 1 Jan 2027 09:00");
});

test("station dates survive travel across time zones", () => {
  const depart = local(Date.parse("2026-05-01T22:30Z"), "Europe/London");
  const arrive = local(Date.parse("2026-05-02T00:45Z"), "Europe/Paris");
  assert.equal(stationRange(depart, arrive), "1 May 2026 · 23:30 → 2 May 2026 02:45");
});

import test from "node:test";
import assert from "node:assert/strict";
import { indexFares, type Fare } from "./fare-index.ts";
import { collect, local, type Shard } from "./timetable.ts";
import { guide, optimize, score, sightScore } from "./route.ts";
import { articleUrl, decodeGuide, loadGuide } from "./catalog.ts";
import { compare } from "./budget.ts";
import places from "./places.json" with { type: "json" };

const query = { from: "L", to: "P", base: "", date: "2026-12-12", time: "06:30", connections: false };
function fixture(): Shard {
  return {
    stops: [
      ["L", "1", "London", "Europe/London", "a"],
      ["B", "2", "Brussels", "Europe/Brussels", "b"],
      ["P", "3", "Paris", "Europe/Paris", "c"]
    ],
    lines: [["route", "Europe/Brussels", "Rail", "https://example.org", "A"]],
    trains: [
      [0, 0, "1", [0, -1, 26940, 2, 35340, -1]],
      [0, 1, "2", [0, -1, 27900, 2, 36000, -1]]
    ],
    services: ["0010", "0010"],
    fares: [["route", "a", "c", "20", "EUR"]]
  };
}
test("checks agency calendar, London local time, pickup, zone price and duplicates", () => {
  const results = collect(query, "2026-12-10");
  const data = fixture();
  data.trains.push([0, 0, "3", [0, 28000, -1, 2, 37000, -1]]);
  results.scan(data, "a");
  results.scan(data, "b");
  assert.equal(results.finish().length, 1);
  const ride = results.finish()[0]?.[0];
  assert.ok(ride);
  assert.equal(ride.train, "2");
  assert.equal(local(ride.depart, ride.from[3]), "2026-12-12 06:45");
  assert.equal(ride.fare, "20 EUR");
});
test("a fare must be unique across matching routes and wildcard rules", () => {
  const wildcard: Fare = ["", "a", "c", "20", "EUR"];
  const exact: Fare = ["route", "a", "c", "20", "EUR"];
  const cases: [Shard["fares"], string | undefined][] = [
    [[], undefined],
    [[wildcard, ["other", "a", "c", "15", "EUR"]], "20 EUR"],
    [[exact, wildcard, exact], "20 EUR"],
    [[exact, ["", "a", "c", "20", "GBP"]], undefined],
    [[wildcard, ["route", "a", "c", "12", "EUR"]], undefined],
    [[exact, ["route", "a", "c", "12", "EUR"], exact], undefined],
    [[wildcard, ["", "a", "c", "25", "EUR"], exact], undefined],
    [[["route", "c", "a", "12", "EUR"], ["", "a", "b", "12", "EUR"]], undefined]
  ];
  for (const [fares, expected] of cases) {
    const results = collect(query, "2026-12-10");
    results.scan({ ...fixture(), fares }, "file");
    const ride = results.finish()[0]?.[0];
    assert.ok(ride);
    assert.equal(ride.fare, expected, JSON.stringify(fares));
  }
});

test("route and zone identifiers can contain separator characters", () => {
  const fareFor = indexFares([
    ["A|B", "C", "D", "10", "EUR"],
    ["A", "B|C", "D", "20", "EUR"],
    ["A", "B", "C|D", "30", "EUR"]
  ]);
  assert.equal(fareFor("A|B", "C", "D"), "10 EUR");
  assert.equal(fareFor("A", "B|C", "D"), "20 EUR");
  assert.equal(fareFor("A", "B", "C|D"), "30 EUR");
});

test("fare rows are read once per matching shard and never for an inactive calendar", () => {
  const data = fixture();
  data.trains = Array.from({ length: 200 }, (_, i) => [0, 0, String(i), [0, -1, 27900, 2, 36000, -1]]);
  let reads = 0;
  data.fares = new Proxy(data.fares, {
    get(target, key, receiver) {
      if (key === "0") reads++;
      return Reflect.get(target, key, receiver);
    }
  });
  const results = collect(query, "2026-12-10");
  results.scan({ ...data, services: ["0000"] }, "inactive");
  assert.equal(reads, 0);
  results.scan(data, "active");
  assert.equal(results.finish().length, 200);
  assert.equal(reads, 1);
});

test("previous service day can depart after midnight", () => {
  const results = collect({ ...query, time: "00:00" }, "2026-12-10");
  const data = fixture();
  data.services = ["0100", "0000"];
  data.trains = [[0, 0, "N", [0, -1, 91800, 2, 98500, -1]]];
  results.scan(data, "file");
  assert.equal(results.finish().length, 1);
});
test("changes require the same station and at least fifteen minutes", () => {
  const results = collect({ ...query, connections: true }, "2026-12-10");
  const data = fixture();
  data.stops.push(["B", "4", "Other", "Europe/Brussels", "b"]);
  data.trains = [
    [0, 0, "a", [0, -1, 30000, 1, 35000, -1]],
    [0, 0, "b", [1, -1, 35899, 2, 37000, -1]],
    [0, 0, "c", [3, -1, 35900, 2, 36500, -1]],
    [0, 0, "d", [1, -1, 35900, 2, 38500, -1]]
  ];
  results.scan(data, "file");
  assert.deepEqual(
    results.finish().map((o) => o.map((r) => r.train)),
    [["a", "d"]]
  );
});
test("fixed endpoints and exact shortest order", () => {
  const time = (a: string, b: string) => Math.abs(+a - +b);
  assert.deepEqual(optimize(["1", "3", "2", "4"], time), { order: ["1", "2", "3", "4"], saving: 2 });
  assert.equal(optimize(["1", "2", "3", "4"], time), null);
  assert.equal(
    optimize(["1", "2", "3", "4"], () => Infinity),
    null
  );
});
test("ticket totals preserve unknown prices, currencies, zero extras and cents", () => {
  const a = { currency: "EUR", ticket: "14.90", extra: "0" };
  assert.equal(compare([a], "10", "EUR").difference, 490);
  assert.equal(compare([a, { ...a, currency: "GBP" }], "10", "EUR").difference, null);
  assert.equal(compare([{ ...a, ticket: "" }], "10", "EUR").missing, 1);
  assert.equal(compare([{ ...a, extra: "" }], "10", "EUR").difference, null);
});
test("verified catalogue, proximity and preference scoring", () => {
  assert.equal(new Set(places.map((s) => s.qid)).size, places.length);
  assert.ok(places.every((s) => /^Q\d+$/.test(s.qid) && s.page > 0));
  const rows = guide(
    [{ id: "a", name: "Paris", lat: 48.86, lon: 2.35, country: "FR", interest: 1, pop: 1 }],
    places
  ).get("a");
  assert.ok(rows);
  const tower = rows.find((s) => s.qid === "Q243");
  assert.ok(tower);
  assert.ok((tower.editions ?? 0) > 0);
  assert.ok(
    sightScore(tower, tower.theme, new Set(["Q243"])).total > sightScore(tower, "All", new Set()).total
  );
  assert.ok(score(rows, 5, "Art", new Set(["Q243"])).total > score(rows, 120, "Art", new Set()).total);
});

const sample = {
  Q2977: [
    [123, 51.01, -0.02, "Test cathedral", 27, 1],
    [243, 48, 2, "Duplicate", 8, ""]
  ]
};
test("automatic records use real Wikipedia titles and preserve hand-enriched QIDs", () => {
  const combined = decodeGuide(sample, places);
  assert.equal(combined.length, places.length + 1);
  assert.equal(combined.find((s) => s.qid === "Q243")?.title, "Eiffel Tower");
  const sight = combined.at(-1);
  assert.ok(sight);
  assert.equal(sight.theme, "Architecture");
  assert.equal(articleUrl(sight), "https://en.wikipedia.org/wiki/Test_cathedral");
  assert.equal(articleUrl({ ...sight, article: "" }), null);
  assert.throws(() => decodeGuide({ Q2977: [[1, null, 0, "Bad", 1, ""]] }, []));
});
test("no upstream dependency at query time and degraded guide still works", async () => {
  for (const first of [
    () => Promise.reject(Error("offline")),
    () => Promise.resolve(Response.json({ Q2977: [] }))
  ]) {
    const calls: string[] = [];
    const result = await loadGuide(["weekly", "local"], places, async (url) => {
      calls.push(String(url));
      return url === "weekly" ? first() : Response.json(sample);
    });
    assert.deepEqual(calls, ["weekly", "local"]);
    assert.equal(result.length, places.length + 1);
  }
  assert.equal(
    await loadGuide(["local"], places, async () => new Response(null, { status: 503 })),
    places
  );
});
test("geographic index crosses grid boundaries and enforces the six kilometre cutoff", () => {
  const city = { id: "test", name: "Test", lat: 51, lon: 0.01, pop: 1, interest: 1, country: "GB" };
  const [s] = decodeGuide(sample, []);
  assert.ok(s);
  const matches = guide([city], [s, { ...s, qid: "Q999", lat: 51.1 }]);
  assert.deepEqual(
    matches.get(city.id)?.map((s) => s.qid),
    ["Q123"]
  );
});

test("Wikimedia interest rewards coverage, proximity and variety with capped contributions", async () => {
  const {cityInterest} = await import("./interest.ts");
  assert.equal(cityInterest([0,0,1,1,4,0]).total, 1);
  assert.equal(cityInterest([0,0,1,1,4,1]).total, 2);
  assert.equal(cityInterest([1,1000,0,0,0,0]).total, 3);
  assert.equal(cityInterest([1,75,20,4,20,1]).total, 10);
  assert.equal(decodeGuide({Q179700:[[1,48,1,"Test",10,1]]},[])[0]?.kind, "Statue");
});

test("budget keeps exact cent totals and rejects malformed quotes", () => {
  const quote = { currency: "EUR", ticket: "0.29", extra: "0.01" };
  assert.equal(compare([quote], "0.28", "EUR").difference, 0);
  for (const ticket of ["1.123", "NaN", "-1", "Infinity"]) {
    assert.throws(() => compare([{ ...quote, ticket }], "0", "EUR"), RangeError);
  }
});

test("ticket inputs and saved plans use the same price precision and limit", () => {
  for (const ticket of ["1.234", "100000000", "0x20", "  ", "-1"]) {
    assert.throws(() => compare([{ currency: "EUR", ticket, extra: "0" }], "1", "EUR"), RangeError);
  }
  assert.equal(compare([{ currency: "EUR", ticket: "1e2", extra: "0" }], "1", "EUR").difference, 9900);
});

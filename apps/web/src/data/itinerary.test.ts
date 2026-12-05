import test from "node:test";
import assert from "node:assert/strict";

import {
  buildLegViewModel,
  changesLabel,
  createItineraryIndex,
  describeFrequency,
  legChangesFromLines,
  percentEncode,
  renderBookingUrl,
  summarizeTimeline
} from "./itinerary.ts";
import { describeLegCard } from "../ui/components/leg-card.ts";
import {
  assertRuntimeBookingProviders,
  assertRuntimeEdgeDetails,
  assertRuntimeEdges
} from "./planner-dataset-contracts.ts";
import type {
  RawBookingProvider,
  RawBookingProvidersArtifact,
  RawEdgeDetailArtifact
} from "../types/planner-dataset.ts";
import type { PlannerHop } from "../types/planner-engine.ts";

function hop(from: string, to: string, overrides: Partial<PlannerHop> = {}): PlannerHop {
  return {
    from,
    to,
    minutes: 60,
    changes: 0,
    serviceClass: "high_speed",
    night: false,
    direct: true,
    ...overrides
  };
}

const DETAILS: RawEdgeDetailArtifact = {
  schema_version: 1,
  lines: ["L1", "L2", "L3"],
  edges: [
    {
      from_city_id: "a",
      to_city_id: "b",
      frequency_per_weekday: 36,
      first_departure: "05:40",
      last_departure: "23:10",
      operators: [{ name: "SNCF", booking_provider: "sncf-connect" }],
      lines: [0, 1]
    },
    {
      from_city_id: "b",
      to_city_id: "c",
      frequency_per_weekday: 3,
      first_departure: "08:00",
      last_departure: "18:00",
      operators: [{ name: "SNCF", booking_provider: "sncf-connect" }, { name: "DB" }],
      lines: [1, 2]
    },
    { from_city_id: "c", to_city_id: "d", lines: [2] }
  ]
};

const PROVIDERS: RawBookingProvidersArtifact = {
  schema_version: 1,
  providers: [
    {
      id: "sncf-connect",
      name: "SNCF Connect",
      homepage: "https://www.sncf-connect.com/en-en/train-ticket",
      prefill: false
    }
  ]
};

// ---- frequency --------------------------------------------------------------

test("frequent service renders an interval and the operating window", () => {
  assert.equal(describeFrequency(36, "05:40", "23:10"), "every ~30 min · 05:40–23:10");
});

test("sparse service renders trains per day", () => {
  assert.equal(describeFrequency(3, "08:00", "18:00"), "3 trains/day · 08:00–18:00");
  assert.equal(describeFrequency(1, "08:00", "08:00"), "1 train/day");
  assert.equal(describeFrequency(3, undefined, undefined), "3 trains/day");
});

test("unknown or zero frequency is null, never invented", () => {
  assert.equal(describeFrequency(undefined, "05:00", "20:00"), null);
  assert.equal(describeFrequency(0, "05:00", "20:00"), null);
  assert.equal(describeFrequency(Number.NaN, undefined, undefined), null);
});

test("interval handles a service day that wraps past midnight and never goes below 5 min", () => {
  // 20:00 -> 02:00 is a 6 h window; 13 departures -> every 30 min.
  assert.equal(describeFrequency(13, "20:00", "02:00"), "every ~30 min · 20:00–02:00");
  assert.equal(describeFrequency(500, "05:00", "06:00"), "every ~5 min · 05:00–06:00");
});

// ---- changes ----------------------------------------------------------------

test("legChangesFromLines counts line switches with greedy extension", () => {
  const s = (...lines: number[]): ReadonlySet<number> => new Set(lines);
  assert.equal(legChangesFromLines([]), 0);
  assert.equal(legChangesFromLines([s(1)]), 0);
  // One line serves every hop.
  assert.equal(legChangesFromLines([s(1, 2), s(2, 3), s(2)]), 0);
  // Intersection empties once: two rides, one change.
  assert.equal(legChangesFromLines([s(1), s(1), s(2)]), 1);
  // Greedy is optimal: line 1 covers hops 0-1, line 2 covers 2-3 (not 1-3 split).
  assert.equal(legChangesFromLines([s(1, 2), s(1), s(2, 3), s(3)]), 1);
  assert.equal(legChangesFromLines([s(1), s(2), s(3)]), 2);
});

test("a hop with unknown lines makes the leg's changes unknown", () => {
  assert.equal(legChangesFromLines([new Set([1]), null]), null);
});

test("changesLabel", () => {
  assert.equal(changesLabel(0), "Direct");
  assert.equal(changesLabel(1), "1 change");
  assert.equal(changesLabel(3), "3 changes");
  assert.equal(changesLabel(null), "Changes unknown");
});

// ---- booking ----------------------------------------------------------------

test("percentEncode matches RFC 3986 unreserved set", () => {
  assert.equal(percentEncode("Zürich HB/2"), "Z%C3%BCrich%20HB%2F2");
  assert.equal(percentEncode("a-b_c.d~e"), "a-b_c.d~e");
  assert.equal(percentEncode("(x)*!'"), "%28x%29%2A%21%27");
});

test("providers without a prefill template link to the homepage", () => {
  const provider = PROVIDERS.providers[0] as RawBookingProvider;
  assert.equal(
    renderBookingUrl(provider, { from: "Paris", to: "Lyon", date: "2026-01-01", time: "09:00" }),
    provider.homepage
  );
});

test("prefill templates render encoded values, and fall back to the homepage when one is missing", () => {
  const provider: RawBookingProvider = {
    id: "demo",
    name: "Demo",
    homepage: "https://example.com/",
    prefill: true,
    url_template: "https://example.com/search?o={from}&d={to}&t={date}"
  };
  assert.equal(
    renderBookingUrl(provider, { from: "Zürich", to: "Bern & Co", date: "2026-05-01" }),
    "https://example.com/search?o=Z%C3%BCrich&d=Bern%20%26%20Co&t=2026-05-01"
  );
  // No date: never emit a half-filled URL.
  assert.equal(renderBookingUrl(provider, { from: "A", to: "B" }), "https://example.com/");
});

// ---- leg view model ---------------------------------------------------------

test("single-hop leg: direct, class, frequency, operators and a booking link", () => {
  const index = createItineraryIndex(DETAILS, PROVIDERS);
  const model = buildLegViewModel(
    { from: "a", to: "b", fromName: "Alpha", toName: "Beta", minutes: 95, hops: [hop("a", "b")] },
    index
  );
  assert.equal(model.changes, 0);
  assert.equal(model.changesLabel, "Direct");
  assert.deepEqual(model.serviceClasses, ["high_speed"]);
  assert.equal(model.frequencyText, "every ~30 min · 05:40–23:10");
  assert.deepEqual(model.operators, ["SNCF"]);
  assert.equal(model.booking?.providerName, "SNCF Connect");
  assert.equal(model.booking?.prefilled, false);
  assert.equal(model.booking?.href, "https://www.sncf-connect.com/en-en/train-ticket");
});

test("details apply to the reverse direction of a pair", () => {
  const index = createItineraryIndex(DETAILS, PROVIDERS);
  const model = buildLegViewModel(
    { from: "b", to: "a", fromName: "Beta", toName: "Alpha", minutes: 95, hops: [hop("b", "a")] },
    index
  );
  assert.deepEqual(model.operators, ["SNCF"]);
});

test("multi-hop leg: changes from lines, bottleneck frequency, deduped operators, night flag", () => {
  const index = createItineraryIndex(DETAILS, PROVIDERS);
  const model = buildLegViewModel(
    {
      from: "a",
      to: "d",
      fromName: "Alpha",
      toName: "Delta",
      minutes: 300,
      hops: [
        hop("a", "b", { serviceClass: "high_speed" }),
        hop("b", "c", { serviceClass: "intercity", night: true }),
        hop("c", "d", { serviceClass: "intercity" })
      ]
    },
    index
  );
  // Lines: {0,1} -> {1,2} -> {2}: ride line 1 for two hops, then line 2: one change.
  assert.equal(model.changes, 1);
  assert.deepEqual(model.serviceClasses, ["high_speed", "intercity"]);
  assert.equal(model.night, true);
  assert.deepEqual(model.operators, ["SNCF", "DB"]);
  // c->d has no frequency, so the through frequency is unknown, not guessed.
  assert.equal(model.frequencyText, null);
});

test("multi-hop frequency is the least-served stretch with no operating window", () => {
  const index = createItineraryIndex(DETAILS, PROVIDERS);
  const model = buildLegViewModel(
    {
      from: "a",
      to: "c",
      fromName: "Alpha",
      toName: "Gamma",
      minutes: 200,
      hops: [hop("a", "b"), hop("b", "c")]
    },
    index
  );
  assert.equal(model.frequencyText, "up to 3 trains/day");
});

test("without side artifacts a multi-hop leg reports unknown changes and a single hop uses its own", () => {
  const multi = buildLegViewModel(
    {
      from: "a",
      to: "c",
      fromName: "A",
      toName: "C",
      minutes: 100,
      hops: [hop("a", "b"), hop("b", "c")]
    },
    null
  );
  assert.equal(multi.changes, null);
  assert.equal(multi.changesLabel, "Changes unknown");
  assert.equal(multi.booking, null);
  assert.equal(multi.frequencyText, null);

  const single = buildLegViewModel(
    {
      from: "a",
      to: "b",
      fromName: "A",
      toName: "B",
      minutes: 50,
      hops: [hop("a", "b", { changes: null, direct: null })]
    },
    null
  );
  assert.equal(single.changes, null);
  const knownDirect = buildLegViewModel(
    {
      from: "a",
      to: "b",
      fromName: "A",
      toName: "B",
      minutes: 50,
      hops: [hop("a", "b", { changes: null, direct: true })]
    },
    null
  );
  assert.equal(knownDirect.changes, 0);
});

// ---- leg card content -------------------------------------------------------

test("leg card content: chips, night badge, accessible label and a safe Book link", () => {
  const index = createItineraryIndex(DETAILS, PROVIDERS);
  const content = describeLegCard(
    buildLegViewModel(
      {
        from: "a",
        to: "b",
        fromName: "Alpha",
        toName: "Beta",
        minutes: 95,
        hops: [hop("a", "b", { night: true, serviceClass: "sleeper" })]
      },
      index
    )
  );
  assert.deepEqual(
    content.chips.map((chip) => [chip.kind, chip.text]),
    [
      ["direct", "Direct"],
      ["class", "Sleeper"],
      ["night", "Night train"]
    ]
  );
  assert.equal(content.frequency, "every ~30 min · 05:40–23:10");
  assert.equal(content.operators, "Operated by SNCF");
  assert.equal(content.book?.text, "Book with SNCF Connect");
  assert.match(content.book?.hint ?? "", /new tab/);
  assert.match(content.ariaLabel, /1h35 from Alpha to Beta, direct, night train/);
  assert.match(content.ariaLabel, /operated by SNCF/);
});

test("leg card never renders a non-https booking link", () => {
  const index = createItineraryIndex(DETAILS, {
    schema_version: 1,
    providers: [
      {
        id: "sncf-connect",
        name: "Bad",
        homepage: "javascript:alert(1)",
        prefill: false
      }
    ]
  });
  const content = describeLegCard(
    buildLegViewModel(
      { from: "a", to: "b", fromName: "A", toName: "B", minutes: 10, hops: [hop("a", "b")] },
      index
    )
  );
  assert.equal(content.book, null);
});

test("leg card with no extra data still describes the leg", () => {
  const content = describeLegCard(
    buildLegViewModel(
      {
        from: "a",
        to: "b",
        fromName: "A",
        toName: "B",
        minutes: 30,
        hops: [hop("a", "b", { serviceClass: null, changes: null, direct: null })]
      },
      null
    )
  );
  assert.deepEqual(content.chips.map((chip) => chip.text), ["Changes unknown"]);
  assert.equal(content.frequency, null);
  assert.equal(content.operators, null);
  assert.equal(content.book, null);
});

// ---- timeline ---------------------------------------------------------------

test("timeline totals minutes, nights on trains, unrouted legs and days", () => {
  const summary = summarizeTimeline(
    [
      { minutes: 120, night: false },
      { minutes: 480, night: true },
      null,
      { minutes: 60, night: false }
    ],
    [2, 0, 3, 1]
  );
  assert.equal(summary.totalMinutes, 660);
  assert.equal(summary.legCount, 4);
  assert.equal(summary.unroutedLegs, 1);
  assert.equal(summary.nightsOnTrains, 1);
  assert.equal(summary.daysInCities, 6);
  assert.equal(summary.tripDays, 7);
});

// ---- contracts --------------------------------------------------------------

test("edges without itinerary fields still validate (old datasets)", () => {
  assert.doesNotThrow(() =>
    assertRuntimeEdges([{ from_city_id: "a", to_city_id: "b", duration_min: 10 }], "edges.json")
  );
});

test("edges with itinerary fields validate; bad types are rejected with a path", () => {
  assert.doesNotThrow(() =>
    assertRuntimeEdges(
      [
        {
          from_city_id: "a",
          to_city_id: "b",
          duration_min: 10,
          service_class: "high_speed",
          night: false,
          direct: null,
          change_count_estimate: 1
        }
      ],
      "edges.json"
    )
  );
  const bad = (patch: Record<string, unknown>): unknown[] => [
    { from_city_id: "a", to_city_id: "b", duration_min: 10, ...patch }
  ];
  assert.throws(() => assertRuntimeEdges(bad({ night: "yes" }), "edges.json"), /edges\.json\[0\]\.night/);
  assert.throws(() => assertRuntimeEdges(bad({ direct: 1 }), "edges.json"), /\.direct/);
  assert.throws(() => assertRuntimeEdges(bad({ service_class: 3 }), "edges.json"), /\.service_class/);
  assert.throws(
    () => assertRuntimeEdges(bad({ change_count_estimate: -1 }), "edges.json"),
    /\.change_count_estimate/
  );
  assert.throws(
    () => assertRuntimeEdges(bad({ change_count_estimate: 1.5 }), "edges.json"),
    /\.change_count_estimate/
  );
});

test("edge-details validator accepts the artifact and rejects bad clock times and line indices", () => {
  assert.doesNotThrow(() => assertRuntimeEdgeDetails(DETAILS, "edge-details.json"));
  const withEdge = (edge: Record<string, unknown>): unknown => ({
    schema_version: 1,
    lines: ["L1"],
    edges: [{ from_city_id: "a", to_city_id: "b", ...edge }]
  });
  assert.throws(
    () => assertRuntimeEdgeDetails(withEdge({ first_departure: "25:00" }), "edge-details.json"),
    /first_departure/
  );
  assert.throws(
    () => assertRuntimeEdgeDetails(withEdge({ lines: [5] }), "edge-details.json"),
    /line table/
  );
  assert.throws(
    () => assertRuntimeEdgeDetails(withEdge({ operators: [{ name: "" }] }), "edge-details.json"),
    /operators\[0\]\.name/
  );
});

test("booking-providers validator enforces https, known placeholders and prefill/template agreement", () => {
  assert.doesNotThrow(() => assertRuntimeBookingProviders(PROVIDERS, "booking-providers.json"));
  const provider = (patch: Record<string, unknown>): unknown => ({
    schema_version: 1,
    providers: [
      { id: "p", name: "P", homepage: "https://example.com/", prefill: false, ...patch }
    ]
  });
  assert.throws(
    () => assertRuntimeBookingProviders(provider({ homepage: "http://example.com/" }), "b.json"),
    /https/
  );
  assert.throws(
    () =>
      assertRuntimeBookingProviders(
        provider({ prefill: true, url_template: "https://example.com/?x={passenger}" }),
        "b.json"
      ),
    /unknown placeholder/
  );
  assert.throws(
    () => assertRuntimeBookingProviders(provider({ prefill: true }), "b.json"),
    /prefill must agree/
  );
  assert.throws(
    () =>
      assertRuntimeBookingProviders(
        {
          schema_version: 1,
          providers: [
            { id: "p", name: "P", homepage: "https://example.com/", prefill: false },
            { id: "p", name: "Q", homepage: "https://example.org/", prefill: false }
          ]
        },
        "b.json"
      ),
    /duplicates/
  );
});

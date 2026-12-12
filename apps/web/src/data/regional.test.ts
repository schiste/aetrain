import { readFileSync } from "node:fs";
import test from "node:test";
import assert from "node:assert/strict";
import { collect, type Shard } from "../journey/timetable.ts";
import { decodeTilePayload, type TileManifest } from "./geometry-tiles.ts";
import { hasRailShape } from "./rail-shape.ts";
import { addRegionalNetwork, type RegionalNetwork } from "./regional.ts";
import type { RawCity, RawEdge } from "../types/planner-dataset.ts";

const read = <T>(file: string): T =>
  JSON.parse(readFileSync(new URL("../../public/regional/" + file, import.meta.url), "utf8"));

test("additional rail edges keep city indices stable and have real railway curves", () => {
  const extra = read<RegionalNetwork>("network.json");
  const london = extra.cities.find((c) => c.city_id === "london-st-pancras-int-gb-8641c358")!;
  const base: RawCity = { ...london, display_name: "London St Pancras Int", aliases: [] };
  const cities: RawCity[] = [base];
  const edges: RawEdge[] = [];
  addRegionalNetwork(cities, edges, extra);
  assert.equal(cities[0], base);
  assert.equal(cities[0]?.display_name, "London");
  assert.ok(cities[0]?.aliases?.includes("London Kings Cross"));
  assert.equal(cities.length, extra.cities.length);
  assert.equal(edges.length, extra.edges.length);
  const shapes = new Set<string>();
  for (const tile of read<TileManifest>("tracks.json").chunks) {
    for (const shape of decodeTilePayload(read(tile.file))) {
      assert.ok(hasRailShape(shape), tile.file);
      shapes.add(shape.from_city_id + "|" + shape.to_city_id);
    }
  }
  for (const [a, b] of extra.edges) assert.ok(shapes.has(a + "|" + b), a + " → " + b);
});

test("regional train search respects feed calendars and serves published corridors", () => {
  const index = read<{ start: string; cities: Record<string, number[]>; files: string[] }>("index.json");
  const routes = [
    ["london-st-pancras-int-gb-8641c358", "edinburgh-gb-5327dd7b", "2026-12-14"],
    ["roma-it-f6c43b8b", "milano-it-aeddcd6e", "2026-12-14"],
    ["lisboa-pt-21310cc5", "sintra-pt-42865bcc", "2026-12-14"],
    ["vilnius-lt-c3141fba", "kaunas-lt-81686936", "2026-12-14"],
    ["praha-cz-bfe832ba", "kolin-cz-4f6ede72", "2026-12-14"],
    ["budapest-hu-86041be4", "vac-hu-0d96ca29", "2026-12-14"],
    ["yerevan-am-c0b65e7e", "gyumri-am-221aff36", "2026-12-14"],
    ["sarajevo-ba-545f7b23", "pazaric-ba-368031c3", "2026-12-14"],
    ["zestafoni-ge-ebf7a5dc", "khashuri-ge-b68fed73", "2026-12-14"],
    ["aerodromio-gr-51730eba", "ano-liosia-gr-54d5c191", "2026-12-14"],
    ["chisinau-md-bb39887c", "ungheni-md-8b4aaf6a", "2026-12-14"],
    ["podgorica-me-7e290cae", "bar-me-728098d1", "2026-12-12"],
    ["szeged-hu-1a8bc437", "subotitsa-rs-cbb6d2ee", "2026-12-14"],
    ["istanbul-tr-949b8291", "ankara-gar-tr-e60716c9", "2026-12-14"],
    ["mukachevo-ua-363a6a3b", "budapest-hu-86041be4", "2026-12-14"],
    ["peje-xk-d812854f", "prishtine-xk-f2e008e4", "2026-12-14"],
    ["bratislava-sk-e09fd353", "kosice-sk-f07c5165", "2026-12-14"],
    ["kobenhavn-dk-a1749cf3", "aarhus-h-dk-4d766016", "2026-12-14"],
    ["tallinn-ee-4706955f", "tartu-ee-29cdf3f5", "2026-12-14"],
    ["ljubljana-si-8caf8c6d", "maribor-si-6c596cc5", "2026-12-14"],
    ["skopje-mk-1bb6c0c1", "bitola-mk-a15a6aee", "2026-12-14"],
    ["sofiia-bg-f7819dbf", "plovdiv-bg-7042cfd4", "2026-12-14"],
    ["zagreb-hr-055a92c1", "split-hr-cdd4a913"],
    ["fr-cfc-bas", "fr-cfc-aja"],
    ["stockholm-se-7e4627b8", "malmo-se-9cb4068a"],
    ["london-st-pancras-int-gb-8641c358", "paris-fr-q90"],
    ["milano-it-aeddcd6e", "bergamo-it-9604273e"],
    ["riga-lv-cde0b193", "jelgava-lv-245009ad"],
    ["warszawa-pl-f9286eb0", "krakow-pl-abf20eca"],
    ["bucuresti-nord-gr-ro-c0732e64", "brasov-ro-455338ce"]
  ] as const;
  const missing = [];
  for (const [from, to, date = "2026-12-12"] of routes) {
    const query = { from, to, date, time: "00:00", connections: false, base: "" };
    const run = collect(query, "2026-12-04");
    for (const i of index.cities[from]!.filter((i) => index.cities[to]!.includes(i))) {
      const file = index.files[i]!;
      run.scan(read<Shard>(file), file, index.start);
    }
    if (!run.finish().length) missing.push([from, to]);
  }
  assert.deepEqual(missing, []);
});

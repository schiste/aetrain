// Run from apps/web after updating the release, interest or regional data.
import { readFileSync, writeFileSync } from "node:fs";
import { bootArtifactToRecords } from "../src/data/boot-artifact.ts";
import { addRegionalNetwork } from "../src/data/regional.ts";
import { buildProductionPlannerData } from "../src/data/production-adapter.ts";

const read = file => JSON.parse(readFileSync(file, "utf8"));
const root = "../../dist-data/";
const pointer = read(root + "datasets/current.json");
const file = name => read(root + pointer.base_path + name + ".json");
const {rawCities, rawEdges} = bootArtifactToRecords(file("boot"));
addRegionalNetwork(rawCities, rawEdges, read("public/regional/network.json"));
const data = buildProductionPlannerData({
  meta: file("meta"), rawCities, rawEdges, rawEdgeGeometries: { geometries: [] },
  rawStations: file("stations"), rawCityIdRedirects: file("city-id-redirects")
}, read("public/regional/interest.json"));
const {cities, plannerArtifacts, meta, cityIdRedirects} = data;
if (meta.dataset_version !== pointer.dataset_version) throw Error("Release mismatch");
const ids = new Map(cities.map((city,i) => [city.id,i]));
const countries = [...new Set(cities.map(c => c.country))];
const classes = [...new Set(plannerArtifacts.routePairs.flatMap(p => p.serviceClass ?? []))];
const nodes = cities.map((c,i) => [c.id,c.name,c.lat,c.lon,countries.indexOf(c.country),c.pop,
  c.interest,Number(c.popDerived)+2*Number(c.interestDerived),c.wiki,plannerArtifacts.searchIndex[i].aliasesNormalized]);
const edges = plannerArtifacts.routePairs.map(p => [ids.get(p.from), ids.get(p.to), p.minutes,
  p.changes ?? -1, classes.indexOf(p.serviceClass), (p.night ? 4 : 0) + (p.direct == null ? 0 : p.direct ? 1 : 2)]);
for (const [from,to] of edges) {
  if (from === to || !nodes[from] || !nodes[to]) throw Error("Invalid route");
  nodes[from][7] |= 4;
  nodes[to][7] |= 4;
}
const stations = data.stations.map(s => [s.stationId,s.name,s.cityIndex,s.lat,s.lon]);
const snapshot = JSON.stringify({version:1,meta,cityIdRedirects,countries,classes,nodes,edges:edges.flat()});
const { decodeSnapshot } = await import("../src/data/planner-snapshot.ts");
const restored = decodeSnapshot(JSON.parse(snapshot));
const { deepStrictEqual } = await import("node:assert");
deepStrictEqual(restored.cities, cities);
deepStrictEqual(JSON.parse(JSON.stringify(restored.plannerArtifacts)), JSON.parse(JSON.stringify(plannerArtifacts)));
if (data.stations.some(s => cities[s.cityIndex]?.id !== s.cityId)) throw Error("Station index mismatch");
writeFileSync("public/planner-stations.json", JSON.stringify({version: meta.dataset_version, stations}));
writeFileSync("public/planner-snapshot.json", snapshot);

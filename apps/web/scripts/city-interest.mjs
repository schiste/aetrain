// Run from apps/web after updating the guide, settlements or rail network.
import { readFileSync, writeFileSync } from "node:fs";
import { bootArtifactToRecords } from "../src/data/boot-artifact.ts";
import { addRegionalNetwork } from "../src/data/regional.ts";
import { haversine } from "../src/engine/planner-core.ts";
import { decodeGuide } from "../src/journey/catalog.ts";
import { guide } from "../src/journey/route.ts";
import { cityInterest } from "../src/journey/interest.ts";

const read = (path) => JSON.parse(readFileSync(path, "utf8"));
const base = "../../dist-data/";
const { rawCities, rawEdges } = bootArtifactToRecords(
  read(base + read(base + "datasets/current.json").base_path + "boot.json")
);
addRegionalNetwork(rawCities, rawEdges, read("public/regional/network.json"));
const sights = decodeGuide(read("src/journey/guide.json"), read("src/journey/places.json"));
const cities = rawCities.map((c) => ({
  id: c.city_id,
  name: c.display_name,
  country: c.country_code,
  ...(c.map_location ?? c.location)
}));
const nearby = guide(cities, sights);
const { entities } = read("../../data/cache/raw/wikidata-settlements/wikidata-settlements.json");
const byId = new Map(),
  byName = new Map();
const key = (country, name) => country + "|" + name.normalize("NFC").toLowerCase();
for (const item of entities) {
  byId.set(item.qid, item);
  for (const label of new Set(Object.values(item.labels))) {
    const k = key(item.country_code, label);
    if (!byName.has(k)) byName.set(k, []);
    byName.get(k).push(item);
  }
}
function settlement(city) {
  const direct = byId.get(city.id.match(/-(q\d+)$/i)?.[1]?.toUpperCase());
  if (direct?.country_code === city.country && haversine(city, direct) <= 10) return direct;
  return byName
    .get(key(city.country, city.name))
    ?.filter((s) => haversine(city, s) <= 4)
    .sort(
      (a, b) =>
        haversine(city, a) - haversine(city, b) || Number(a.qid.slice(1)) - Number(b.qid.slice(1))
    )[0];
}
const index = Object.create(null),
  histogram = {};
for (const city of cities) {
  const item = settlement(city),
    list = nearby.get(city.id) ?? [];
  if (!item?.sitelinks && !list.length) continue;
  const row = [
    item ? Number(item.qid.slice(1)) : 0,
    item?.sitelinks ?? 0,
    list.length,
    new Set(list.map((s) => s.theme)).size,
    Math.max(0, ...list.map((s) => s.sitelinks ?? s.editions ?? 0)),
    list.filter((s) => s.km <= 2).length
  ];
  const { total } = cityInterest(row);
  histogram[total] = (histogram[total] ?? 0) + 1;
  index[city.id] = row;
}
console.log({
  cities: cities.length,
  sights: sights.length,
  withSights: nearby.size,
  scored: Object.keys(index).length,
  histogram
});
writeFileSync("public/regional/interest.json", JSON.stringify(index) + "\n");

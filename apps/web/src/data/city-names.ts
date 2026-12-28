import type { RawCity } from "../types/planner-dataset.ts";
import { countryLabel } from "./country-label.ts";

// Only display labels change. Routing, station indices and saved trips keep their IDs.
export function cityNames(cities: RawCity[], neighbors: Map<string, Set<string>>) {
  const byId = new Map<string, RawCity>();
  const counts = new Map<string, number>();
  for (const city of cities) {
    if (byId.has(city.city_id)) throw new Error(`Duplicate city_id in runtime cities: ${city.city_id}`);
    byId.set(city.city_id, city);
    counts.set(city.display_name, (counts.get(city.display_name) ?? 0) + 1);
  }
  const names = new Map<string, string>();
  const used = new Set(counts.keys());
  const duplicates = cities.filter((c) => {
    if (counts.get(c.display_name) !== 1) return true;
    names.set(c.city_id, c.display_name);
    return false;
  });
  // Largest town keeps the short country-qualified name. Break ties independently of input order.
  duplicates.sort(
    (a, b) => (b.population ?? 0) - (a.population ?? 0) || (a.city_id < b.city_id ? -1 : 1)
  );
  for (const c of duplicates) {
    const country = countryLabel(c.country_code);
    const base = c.display_name;
    let label = `${base} (${country})`;
    if (used.has(label)) {
      const nearby = [...(neighbors.get(c.city_id) ?? [])]
        .map((id) => byId.get(id))
        .filter((other): other is RawCity => !!other && other.display_name !== base)
        .sort((a, b) => (b.population ?? 0) - (a.population ?? 0) || (a.city_id < b.city_id ? -1 : 1));
      const via = nearby
        .map((other) => `${base} (towards ${other.display_name}, ${country})`)
        .find((candidate) => !used.has(candidate));
      const { lat, lon } = c.location;
      label = via ?? `${base} (${country}, ${lat.toFixed(3)}°, ${lon.toFixed(3)}°)`;
      const original = label;
      for (let i = 2; used.has(label); i++) label = `${original} · ${i}`;
    }
    names.set(c.city_id, label);
    used.add(label);
  }
  return names;
}

import type { PlannerCity } from "../types/planner-dataset.ts";

// Resolve once for the current dataset so the examples never depend on fixed city IDs.
const cache = new WeakMap<PlannerCity[], { cities: PlannerCity[]; pairs: [PlannerCity, PlannerCity][] }>();

export function journeyStarters(cities: PlannerCity[]) {
  const cached = cache.get(cities);
  if (cached) return cached;
  const names = ["London", "Paris", "Berlin", "Amsterdam", "Barcelona", "Lyon"];
  const choices = new Map<string, PlannerCity>();
  for (const city of cities) {
    if (names.includes(city.name) && city.pop > (choices.get(city.name)?.pop ?? -1)) {
      choices.set(city.name, city);
    }
  }
  const lookup = (name: string) => choices.get(name) ?? [];
  const result = {
    cities: names.flatMap(lookup).slice(0, 5),
    pairs: [["London", "Paris"], ["Paris", "Lyon"], ["Amsterdam", "Berlin"]]
      .map(pair => pair.flatMap(lookup))
      .filter((pair): pair is [PlannerCity, PlannerCity] => pair.length === 2)
  };
  cache.set(cities, result);
  return result;
}

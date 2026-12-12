import { formatPopulation } from "./format.ts";

export interface CityFactsInput {
  pop: number;
  /** True when `pop` was derived by the adapter instead of coming from data. */
  popDerived?: boolean;
  interest: number;
  interestDerived?: boolean;
}

/** Population text for a city, or null when only a derived estimate exists. */
export function populationFact(city: CityFactsInput): string | null {
  if (city.popDerived === true) return null;
  if (!Number.isFinite(city.pop) || city.pop <= 0) return null;
  return formatPopulation(city.pop);
}

// Exclude missing evidence from the distribution. A routing fallback of 1
// would otherwise mask the spread of actual scores across covered cities.
export function interestIsMeaningful(
  cities: readonly { interest: number; interestDerived?: boolean }[],
  dominanceLimit = 0.5
): boolean {
  if (cities.length === 0) return false;
  let measured = 0;
  const counts = new Map<number, number>();
  for (const city of cities) {
    if (city.interestDerived) continue;
    measured++;
    counts.set(city.interest, (counts.get(city.interest) ?? 0) + 1);
  }
  if (counts.size < 3) return false;
  let max = 0;
  for (const count of counts.values()) {
    if (count > max) max = count;
  }
  return max / measured <= dominanceLimit;
}

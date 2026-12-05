// What we are allowed to present as a *fact* about a city.
//
// The production adapter derives a population (bucketed from rail degree) when
// the dataset has none, and an interest score that is currently close to
// constant. Showing "110k" or five stars for those would pass heuristics off
// as data, so the UI asks these helpers first and hides what is not real.
// Once the dataset carries real populations / a discriminating score, they
// light up automatically with no further UI change.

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

/**
 * True when the interest score actually discriminates between cities. A
 * score where one value covers most of the dataset (today: ~63% are 5)
 * carries no information, so stars are hidden rather than shown as facts.
 */
export function interestIsMeaningful(
  cities: readonly { interest: number; interestDerived?: boolean }[],
  dominanceLimit = 0.5
): boolean {
  if (cities.length === 0) return false;
  if (cities.every((city) => city.interestDerived === true)) return false;
  const counts = new Map<number, number>();
  for (const city of cities) {
    counts.set(city.interest, (counts.get(city.interest) ?? 0) + 1);
  }
  if (counts.size < 3) return false;
  let max = 0;
  for (const count of counts.values()) {
    if (count > max) max = count;
  }
  return max / cities.length <= dominanceLimit;
}

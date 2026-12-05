// "Not covered yet" helper. When a search returns nothing we want to say *why*
// whenever the query is a well-known European city or country that the dataset
// simply does not include, instead of leaving the user with a blank dropdown.
//
// The dataset's own covered countries come from the loaded cities (their
// `country` labels). The city -> country table below is intentionally small
// and static: major European cities only, with a few local-language spellings.

/** English country labels, matching Intl.DisplayNames and landmass-borders `n`. */
export const KNOWN_EUROPEAN_COUNTRIES: readonly string[] = [
  "Albania", "Austria", "Belarus", "Belgium", "Bosnia and Herzegovina", "Bulgaria",
  "Croatia", "Cyprus", "Czechia", "Denmark", "Estonia", "Finland", "France", "Germany",
  "Greece", "Hungary", "Iceland", "Ireland", "Italy", "Latvia", "Liechtenstein",
  "Lithuania", "Luxembourg", "Malta", "Moldova", "Montenegro", "Netherlands",
  "North Macedonia", "Norway", "Poland", "Portugal", "Romania", "Serbia", "Slovakia",
  "Slovenia", "Spain", "Sweden", "Switzerland", "Turkey", "Ukraine", "United Kingdom"
];

/** [normalized city name or alias, country label] */
const CITY_TO_COUNTRY: readonly (readonly [string, string])[] = [
  ["lisbon", "Portugal"], ["lisboa", "Portugal"], ["porto", "Portugal"], ["faro", "Portugal"], ["coimbra", "Portugal"],
  ["london", "United Kingdom"], ["manchester", "United Kingdom"], ["edinburgh", "United Kingdom"],
  ["birmingham", "United Kingdom"], ["glasgow", "United Kingdom"], ["liverpool", "United Kingdom"],
  ["leeds", "United Kingdom"], ["bristol", "United Kingdom"], ["cardiff", "United Kingdom"],
  ["dublin", "Ireland"], ["cork", "Ireland"], ["galway", "Ireland"],
  ["oslo", "Norway"], ["bergen", "Norway"], ["trondheim", "Norway"],
  ["stockholm", "Sweden"], ["gothenburg", "Sweden"], ["goteborg", "Sweden"], ["malmo", "Sweden"],
  ["copenhagen", "Denmark"], ["kobenhavn", "Denmark"], ["aarhus", "Denmark"], ["odense", "Denmark"],
  ["helsinki", "Finland"], ["tampere", "Finland"], ["turku", "Finland"],
  ["reykjavik", "Iceland"],
  ["warsaw", "Poland"], ["warszawa", "Poland"], ["krakow", "Poland"], ["cracow", "Poland"],
  ["gdansk", "Poland"], ["wroclaw", "Poland"], ["poznan", "Poland"], ["lodz", "Poland"],
  ["prague", "Czechia"], ["praha", "Czechia"], ["brno", "Czechia"], ["ostrava", "Czechia"],
  ["bratislava", "Slovakia"], ["kosice", "Slovakia"],
  ["budapest", "Hungary"], ["debrecen", "Hungary"],
  ["bucharest", "Romania"], ["bucuresti", "Romania"], ["cluj-napoca", "Romania"], ["cluj", "Romania"], ["timisoara", "Romania"],
  ["sofia", "Bulgaria"], ["plovdiv", "Bulgaria"], ["varna", "Bulgaria"],
  ["athens", "Greece"], ["thessaloniki", "Greece"],
  ["zagreb", "Croatia"], ["split", "Croatia"], ["dubrovnik", "Croatia"],
  ["ljubljana", "Slovenia"], ["maribor", "Slovenia"],
  ["belgrade", "Serbia"], ["beograd", "Serbia"], ["novi sad", "Serbia"],
  ["sarajevo", "Bosnia and Herzegovina"],
  ["tirana", "Albania"],
  ["skopje", "North Macedonia"],
  ["podgorica", "Montenegro"],
  ["vilnius", "Lithuania"], ["kaunas", "Lithuania"],
  ["riga", "Latvia"],
  ["tallinn", "Estonia"], ["tartu", "Estonia"],
  ["istanbul", "Turkey"], ["ankara", "Turkey"],
  ["kyiv", "Ukraine"], ["kiev", "Ukraine"], ["lviv", "Ukraine"], ["odesa", "Ukraine"],
  ["minsk", "Belarus"],
  ["chisinau", "Moldova"],
  ["valletta", "Malta"],
  ["nicosia", "Cyprus"],
  ["vaduz", "Liechtenstein"],
  // Cities of countries the dataset covers only partly (Italy) or whose
  // cities may be absent: still worth a specific message.
  ["rome", "Italy"], ["roma", "Italy"], ["milan", "Italy"], ["milano", "Italy"],
  ["venice", "Italy"], ["venezia", "Italy"], ["florence", "Italy"], ["firenze", "Italy"],
  ["naples", "Italy"], ["napoli", "Italy"], ["turin", "Italy"], ["torino", "Italy"],
  ["bologna", "Italy"], ["genoa", "Italy"], ["genova", "Italy"], ["verona", "Italy"]
];

export function normalizeForCoverage(value: string): string {
  return String(value || "")
    .normalize("NFKD")
    .replaceAll(/\p{Diacritic}/gu, "")
    .toLowerCase()
    // Letters NFKD does not decompose.
    .replaceAll("\u00f8", "o")
    .replaceAll("\u00e6", "ae")
    .replaceAll("\u00df", "ss")
    .replaceAll("\u0142", "l")
    .replaceAll("\u0111", "d")
    .replaceAll(/\s+/g, " ")
    .trim();
}

export interface NoResultExplanation {
  /** `uncovered-country`: query names a country we don't cover. */
  kind: "uncovered-place" | "uncovered-country" | "partial-country" | "plain";
  /** Plain-language, screen-reader friendly sentence. */
  message: string;
  country: string | null;
}

/**
 * Explain an empty search. `coveredCountries` are the dataset's country labels.
 * The query is echoed back verbatim (trimmed) so the user sees what we looked
 * for; it is only ever rendered as text.
 */
export function explainNoResult(
  query: string,
  coveredCountries: readonly string[]
): NoResultExplanation {
  const shown = String(query || "").trim();
  const normalized = normalizeForCoverage(shown);
  const covered = new Set(coveredCountries.map(normalizeForCoverage));
  const base = `No station found for ‘${shown}’.`;

  if (normalized.length === 0) {
    return { kind: "plain", message: "No station found.", country: null };
  }

  const countryMatch = KNOWN_EUROPEAN_COUNTRIES.find(
    (country) => normalizeForCoverage(country) === normalized
  );
  if (countryMatch && !covered.has(normalizeForCoverage(countryMatch))) {
    return {
      kind: "uncovered-country",
      message: `${base} ${countryMatch} isn’t covered yet.`,
      country: countryMatch
    };
  }

  const cityMatch = CITY_TO_COUNTRY.find(([city]) => city === normalized);
  if (cityMatch) {
    const country = cityMatch[1];
    if (covered.has(normalizeForCoverage(country))) {
      return {
        kind: "partial-country",
        message: `${base} Coverage in ${country} is still partial.`,
        country
      };
    }
    return {
      kind: "uncovered-place",
      message: `${base} ${country} isn’t covered yet.`,
      country
    };
  }

  return { kind: "plain", message: base, country: null };
}

/** Sorted, de-duplicated covered country labels from the dataset cities. */
export function coveredCountriesOf(cities: readonly { country: string }[]): string[] {
  return [...new Set(cities.map((city) => city.country))].sort((a, b) => a.localeCompare(b));
}

/** "Austria, Belgium and 7 more" style list for compact UI. */
export function formatCountryList(countries: readonly string[]): string {
  if (countries.length === 0) return "";
  if (countries.length === 1) return countries[0] ?? "";
  return `${countries.slice(0, -1).join(", ")} and ${countries[countries.length - 1] ?? ""}`;
}

// "Not covered yet" helper. When a search returns nothing we want to say *why*
// whenever the query is a well-known European city or country that the dataset
// simply does not include, instead of leaving the user with a blank dropdown.
//
// The dataset's own covered countries come from the loaded cities (their
// `country` labels). The city -> country table below is intentionally small
// and static: major European cities only, with a few local-language spellings.

import { countryLabel } from "../../data/country-label.ts";

export const KNOWN_EUROPEAN_COUNTRIES =
  "AD AL AM AT AX AZ BA BE BG BY CH CY CZ DE DK EE ES FI FO FR GB GE GG GI GR HR HU IE IM IS IT JE LI LT LU LV MC MD ME MK MT NL NO PL PT RO RS RU SE SI SK SM TR UA VA XK".split(" ").map(countryLabel);
// Countries classified no_active_national_rail in europe-rail-onboarding.toml.
const NO_NATIONAL_RAIL = new Set(["Andorra", "Cyprus", "Iceland", "Malta", "San Marino", "Vatican City"]);
const COUNTRY_ALIASES = new Map([
  ...["uk", "u.k.", "gb", "great britain", "britain", "england", "wales", "scotland", "northern ireland"]
    .map((alias): [string, string] => [alias, "United Kingdom"]),
  ["turkiye", "Turkey"],
  ["bosnia & herzegovina", "Bosnia and Herzegovina"]
]);

/** [normalized city name or alias, country label] */
const CITY_TO_COUNTRY: readonly (readonly [string, string])[] = [
  ["corsica", "Corsica"], ["corse", "Corsica"], ["ajaccio", "Corsica"], ["bastia", "Corsica"], ["calvi", "Corsica"],
  ["andorra la vella", "Andorra"], ["yerevan", "Armenia"], ["baku", "Azerbaijan"],
  ["tbilisi", "Georgia"], ["pristina", "Kosovo"], ["prishtina", "Kosovo"],
  ["moscow", "Russia"], ["saint petersburg", "Russia"],
  ["belfast", "United Kingdom"], ["swansea", "United Kingdom"], ["aberdeen", "United Kingdom"],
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

  const countryMatch = COUNTRY_ALIASES.get(normalized) ??
    KNOWN_EUROPEAN_COUNTRIES.find((country) => normalizeForCoverage(country) === normalized);
  const cityMatch = CITY_TO_COUNTRY.find(([city]) => city === normalized);
  const placeCountry = countryMatch ?? cityMatch?.[1];
  if (placeCountry && NO_NATIONAL_RAIL.has(placeCountry) && !covered.has(normalizeForCoverage(placeCountry))) {
    return {
      kind: countryMatch ? "uncovered-country" : "uncovered-place",
      country: placeCountry,
      message: `${base} There is no regular national passenger rail network in ${placeCountry}. Check local transport for this part of your trip.`
    };
  }
  if (countryMatch && covered.has(normalizeForCoverage(countryMatch))) {
    return { kind: "plain", message: "Search for a town or station in " + countryMatch + ".", country: countryMatch };
  }
  if (countryMatch && !covered.has(normalizeForCoverage(countryMatch))) {
    return {
      kind: "uncovered-country",
      message: `${base} ${countryMatch} isn’t covered yet.`,
      country: countryMatch
    };
  }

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

/** Only following this link shares the requested places with Google Maps. */
export function transitDirections(destination: string, origin?: string): string {
  const url = new URL("https://www.google.com/maps/dir/");
  url.searchParams.set("api", "1");
  if (origin) url.searchParams.set("origin", origin);
  url.searchParams.set("destination", destination);
  url.searchParams.set("travelmode", "transit");
  return url.href;
}

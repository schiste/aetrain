#!/usr/bin/env node
// Regenerates src/ui/attribution/sources.ts from the data manifests in
// data/manifests/*.toml. Run: `npm run gen:attribution` (from apps/web).
//
// Licence facts come from the manifests' `license` field where present.
// Where a manifest has no licence (OSM/Geofabrik, Wikidata, GTFS feeds) or
// names a portal-wide licence we verified upstream (SNCF), the curated table
// below supplies it. Entries are de-duplicated by provider.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parse } from "smol-toml";

const here = dirname(fileURLToPath(import.meta.url));
const MANIFEST_DIR = resolve(here, "../../../data/manifests");
const OUT_FILE = resolve(here, "../src/ui/attribution/sources.ts");
const MANIFESTS = [
  "registry.europe.toml",
  "europe.gtfs.sources.toml",
  "stage1.sources.toml",
  "geometry-authorities.toml"
];

const ODBL = {
  licence: "Open Database Licence (ODbL) 1.0",
  spdx: "ODbL-1.0",
  url: "https://opendatacommons.org/licenses/odbl/1-0/"
};

// [id pattern, provider name, curated licence override | null, homepage?]
const PROVIDERS = [
  [/geofabrik|^osm-/, "OpenStreetMap contributors (via Geofabrik)", ODBL, "https://www.openstreetmap.org/copyright"],
  [/^no-entur-/, "Entur AS (Norwegian National Access Point)", {
    licence: "Norwegian Licence for Open Government Data (NLOD) 2.0",
    spdx: "NLOD-2.0",
    url: "https://data.norge.no/nlod/en/2.0"
  }, "https://data.entur.no/"],
  [/^wikidata-/, "Wikidata", {
    licence: "Creative Commons CC0 1.0 Universal",
    spdx: "CC0-1.0",
    url: "https://creativecommons.org/publicdomain/zero/1.0/"
  }],
  [/^eurostat-/, "Eurostat / GISCO"],
  [/^fr-insee-/, "INSEE", {
    licence: "Licence Ouverte / Open Licence 2.0",
    spdx: null,
    url: "https://www.etalab.gouv.fr/licence-ouverte-open-licence/"
  }],
  [/^de-destatis-/, "Destatis"],
  [/^es-ine-/, "INE (Spain)"],
  [/^gb-ons-/, "Office for National Statistics (UK)", {
    licence: "Open Government Licence v3.0",
    spdx: "OGL-UK-3.0",
    url: "https://www.nationalarchives.gov.uk/doc/open-government-licence/version/3/"
  }],
  [/^at-statistik-/, "Statistik Austria"],
  [/^be-statbel-/, "Statbel"],
  [/^ch-swisstopo-/, "swisstopo"],
  [/^nl-cbs-/, "CBS (Statistics Netherlands)"],
  [/^fr-sncf-|^sncf-/, "SNCF", {
    // The manifest says "SNCF Open Data licence"; the SNCF open-data portal
    // publishes these datasets under the ODbL (checked against the portal's
    // dataset metadata, licence page https://data.sncf.com/pages/licence).
    licence: ODBL.licence,
    spdx: ODBL.spdx,
    url: "https://data.sncf.com/pages/licence"
  }],
  [/^at-oebb-/, "OBB (Austrian Federal Railways)"],
  [/^be-belgian-mobility-|^be-sncb-/, "SNCB / NMBS (Belgian Mobility, iRail)"],
  [/^ch-bav-|^ch-gtfs/, "BAV / opentransportdata.swiss"],
  [/^de-dbinfrago-/, "DB InfraGO", {
    licence: "Creative Commons CC0 1.0 Universal",
    spdx: "CC0-1.0",
    url: "https://creativecommons.org/publicdomain/zero/1.0/"
  }],
  [/^de-delfi-/, "DELFI e.V."],
  [/^es-adif-/, "ADIF"],
  [/^es-renfe-/, "Renfe"],
  [/^nl-ns-|^nl-ovapi-/, "NS / OVapi (Netherlands)"],
  [/^lu-/, "Luxembourg open data (data.public.lu)"]
];

const FALLBACK_LICENCE = "See provider terms";

function slug(name) {
  return name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");
}

function collectSources(manifestDir) {
  const out = [];
  for (const file of MANIFESTS) {
    const doc = parse(readFileSync(join(manifestDir, file), "utf8"));
    for (const src of doc.source ?? []) {
      if (src.active === false) continue;
      const id = src.id ?? src.source_id;
      if (!id) continue;
      const manifestLicence =
        typeof src.licence === "string" ? src.licence
        : typeof src.license === "string" ? src.license
        : null;
      out.push({
        id,
        manifestProvider: typeof src.provider === "string" ? src.provider : null,
        manifestLicence,
        url: src.source_url ?? src.url ?? null
      });
    }
  }
  return out;
}

export function buildAttribution(manifestDir = MANIFEST_DIR) {
  const byProvider = new Map();
  for (const src of collectSources(manifestDir)) {
    // A curated rule wins; otherwise the source must name its own provider in
    // the manifest. A source with neither fails loudly so nothing ships
    // without credit.
    const rule = PROVIDERS.find(([re]) => re.test(src.id))
      ?? (src.manifestProvider ? [null, src.manifestProvider] : null);
    if (!rule) {
      throw new Error(
        `gen-attribution: no provider for manifest source "${src.id}". Add a \`provider\` field to the manifest entry or a rule to PROVIDERS.`
      );
    }
    const [, name, override, homepage] = rule;
    let entry = byProvider.get(name);
    if (!entry) {
      entry = { name, override: override ?? null, manifestLicence: null, urls: [], homepage: homepage ?? null };
      byProvider.set(name, entry);
    }
    if (src.manifestLicence && !entry.manifestLicence) entry.manifestLicence = src.manifestLicence;
    if (src.url && !entry.urls.includes(src.url)) entry.urls.push(src.url);
  }

  const sources = [...byProvider.values()]
    .map((e) => {
      const landing = e.homepage ?? e.urls[0] ?? "";
      const licence = e.override
        ? e.override
        : { licence: e.manifestLicence ?? FALLBACK_LICENCE, spdx: null, url: landing };
      return {
        id: slug(e.name),
        provider: e.name,
        licence: licence.licence,
        spdx: licence.spdx,
        licenceUrl: licence.url,
        sourceUrl: e.homepage ?? e.urls[0] ?? licence.url
      };
    })
    .sort((a, b) => a.provider.localeCompare(b.provider, "en"));
  return sources;
}

export function renderSourcesModule(sources) {
  return `// GENERATED FILE - do not edit by hand.
// Regenerate with \`npm run gen:attribution\` (scripts/gen-attribution.mjs),
// which reads data/manifests/*.toml.

export interface DataSource {
  /** Stable slug derived from the provider name. */
  readonly id: string;
  readonly provider: string;
  readonly licence: string;
  /** SPDX identifier where one exists, otherwise null. */
  readonly spdx: string | null;
  readonly licenceUrl: string;
  /** Landing page of the provider or dataset. */
  readonly sourceUrl: string;
}

export const DATA_SOURCES: readonly DataSource[] = ${JSON.stringify(sources, null, 2)};
`;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  writeFileSync(OUT_FILE, renderSourcesModule(buildAttribution()));
  console.log(`wrote ${OUT_FILE}`);
}

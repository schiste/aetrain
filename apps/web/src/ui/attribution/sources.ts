// GENERATED FILE - do not edit by hand.
// Regenerate with `npm run gen:attribution` (scripts/gen-attribution.mjs),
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

export const DATA_SOURCES: readonly DataSource[] = [
  {
    "id": "adif",
    "provider": "ADIF",
    "licence": "ADIF reuse terms",
    "spdx": null,
    "licenceUrl": "https://www.adif.es/en/viajeros/estaciones",
    "sourceUrl": "https://www.adif.es/en/viajeros/estaciones"
  },
  {
    "id": "bav-opentransportdata-swiss",
    "provider": "BAV / opentransportdata.swiss",
    "licence": "BAV reuse terms",
    "spdx": null,
    "licenceUrl": "https://www.bav.admin.ch/de/oeffentliche-verzeichnisse",
    "sourceUrl": "https://www.bav.admin.ch/de/oeffentliche-verzeichnisse"
  },
  {
    "id": "cbs-statistics-netherlands",
    "provider": "CBS (Statistics Netherlands)",
    "licence": "CBS open data terms",
    "spdx": null,
    "licenceUrl": "https://www.cbs.nl/nl-nl/onze-diensten/methoden/classificaties/overig/gemeentelijke-indelingen-per-jaar",
    "sourceUrl": "https://www.cbs.nl/nl-nl/onze-diensten/methoden/classificaties/overig/gemeentelijke-indelingen-per-jaar"
  },
  {
    "id": "db-infrago",
    "provider": "DB InfraGO",
    "licence": "Creative Commons CC0 1.0 Universal",
    "spdx": "CC0-1.0",
    "licenceUrl": "https://creativecommons.org/publicdomain/zero/1.0/",
    "sourceUrl": "https://developers.deutschebahn.com/db-api-marketplace/apis/product/open-station"
  },
  {
    "id": "delfi-e-v",
    "provider": "DELFI e.V.",
    "licence": "See provider terms",
    "spdx": null,
    "licenceUrl": "https://archiv.opendata-oepnv.de/DELFI/Soll-Fahrplandaten%20%28GTFS%29/",
    "sourceUrl": "https://archiv.opendata-oepnv.de/DELFI/Soll-Fahrplandaten%20%28GTFS%29/"
  },
  {
    "id": "destatis",
    "provider": "Destatis",
    "licence": "Destatis reuse terms",
    "spdx": null,
    "licenceUrl": "https://www.destatis.de/EN/Themes/Countries-Regions/Regional-Statistics/OnlineListMunicipalities/list-municipalities-information-system.html",
    "sourceUrl": "https://www.destatis.de/EN/Themes/Countries-Regions/Regional-Statistics/OnlineListMunicipalities/list-municipalities-information-system.html"
  },
  {
    "id": "entur-as-norwegian-national-access-point",
    "provider": "Entur AS (Norwegian National Access Point)",
    "licence": "Norwegian Licence for Open Government Data (NLOD) 2.0",
    "spdx": "NLOD-2.0",
    "licenceUrl": "https://data.norge.no/nlod/en/2.0",
    "sourceUrl": "https://data.entur.no/"
  },
  {
    "id": "eurostat-gisco",
    "provider": "Eurostat / GISCO",
    "licence": "Eurostat reuse notice",
    "spdx": null,
    "licenceUrl": "https://ec.europa.eu/eurostat/web/gisco/geodata/statistical-units/local-administrative-units",
    "sourceUrl": "https://ec.europa.eu/eurostat/web/gisco/geodata/statistical-units/local-administrative-units"
  },
  {
    "id": "fintraffic-digitraffic-fi-finland",
    "provider": "Fintraffic / digitraffic.fi (Finland)",
    "licence": "CC BY 4.0",
    "spdx": null,
    "licenceUrl": "https://rata.digitraffic.fi/api/v1/trains/gtfs-passenger-stops.zip",
    "sourceUrl": "https://rata.digitraffic.fi/api/v1/trains/gtfs-passenger-stops.zip"
  },
  {
    "id": "ine-spain",
    "provider": "INE (Spain)",
    "licence": "INE reuse terms",
    "spdx": null,
    "licenceUrl": "https://www.ine.es/dyngs/INEbase/en/categoria.htm?c=Estadistica_P&cid=1254735572981",
    "sourceUrl": "https://www.ine.es/dyngs/INEbase/en/categoria.htm?c=Estadistica_P&cid=1254735572981"
  },
  {
    "id": "insee",
    "provider": "INSEE",
    "licence": "Licence Ouverte / Open Licence 2.0",
    "spdx": null,
    "licenceUrl": "https://www.etalab.gouv.fr/licence-ouverte-open-licence/",
    "sourceUrl": "https://www.insee.fr/fr/information/2560452"
  },
  {
    "id": "luxembourg-open-data-data-public-lu",
    "provider": "Luxembourg open data (data.public.lu)",
    "licence": "See provider terms",
    "spdx": null,
    "licenceUrl": "https://data.public.lu/api/1/datasets/horaires-et-arrets-des-transport-publics-gtfs/",
    "sourceUrl": "https://data.public.lu/api/1/datasets/horaires-et-arrets-des-transport-publics-gtfs/"
  },
  {
    "id": "national-transport-authority-ireland",
    "provider": "National Transport Authority (Ireland)",
    "licence": "CC BY 4.0",
    "spdx": null,
    "licenceUrl": "https://www.transportforireland.ie/transitData/Data/GTFS_Irish_Rail.zip",
    "sourceUrl": "https://www.transportforireland.ie/transitData/Data/GTFS_Irish_Rail.zip"
  },
  {
    "id": "ns-ovapi-netherlands",
    "provider": "NS / OVapi (Netherlands)",
    "licence": "NS API terms",
    "spdx": null,
    "licenceUrl": "https://www.ns.nl/en/travel-information/ns-api",
    "sourceUrl": "https://www.ns.nl/en/travel-information/ns-api"
  },
  {
    "id": "obb-austrian-federal-railways",
    "provider": "OBB (Austrian Federal Railways)",
    "licence": "OBB Open Data terms",
    "spdx": null,
    "licenceUrl": "https://data.oebb.at/de/datensaetze~verzeichnis-der-verkehrsstationen~",
    "sourceUrl": "https://data.oebb.at/de/datensaetze~verzeichnis-der-verkehrsstationen~"
  },
  {
    "id": "office-for-national-statistics-uk",
    "provider": "Office for National Statistics (UK)",
    "licence": "Open Government Licence v3.0",
    "spdx": "OGL-UK-3.0",
    "licenceUrl": "https://www.nationalarchives.gov.uk/doc/open-government-licence/version/3/",
    "sourceUrl": "https://www.ons.gov.uk/methodology/geography/geographicalproducts/opengeography"
  },
  {
    "id": "openstreetmap-contributors-via-geofabrik",
    "provider": "OpenStreetMap contributors (via Geofabrik)",
    "licence": "Open Database Licence (ODbL) 1.0",
    "spdx": "ODbL-1.0",
    "licenceUrl": "https://opendatacommons.org/licenses/odbl/1-0/",
    "sourceUrl": "https://www.openstreetmap.org/copyright"
  },
  {
    "id": "rail-delivery-group-rail-data-marketplace-and-dft-naptan",
    "provider": "Rail Delivery Group (Rail Data Marketplace) and DfT NaPTAN",
    "licence": "RDM timetable terms; NaPTAN OGL v3.0",
    "spdx": null,
    "licenceUrl": "https://raildata.org.uk/",
    "sourceUrl": "https://raildata.org.uk/"
  },
  {
    "id": "renfe",
    "provider": "Renfe",
    "licence": "See provider terms",
    "spdx": null,
    "licenceUrl": "https://ssl.renfe.com/gtransit/Fichero_AV_LD/google_transit.zip",
    "sourceUrl": "https://ssl.renfe.com/gtransit/Fichero_AV_LD/google_transit.zip"
  },
  {
    "id": "sncb-nmbs-belgian-mobility-irail",
    "provider": "SNCB / NMBS (Belgian Mobility, iRail)",
    "licence": "Belgian Mobility open data terms",
    "spdx": null,
    "licenceUrl": "https://data.belgianmobility.io/",
    "sourceUrl": "https://data.belgianmobility.io/"
  },
  {
    "id": "sncf",
    "provider": "SNCF",
    "licence": "Open Database Licence (ODbL) 1.0",
    "spdx": "ODbL-1.0",
    "licenceUrl": "https://data.sncf.com/pages/licence",
    "sourceUrl": "https://ressources.data.sncf.com/explore/dataset/gares-de-voyageurs/"
  },
  {
    "id": "statbel",
    "provider": "Statbel",
    "licence": "Statbel open data terms",
    "spdx": null,
    "licenceUrl": "https://statbel.fgov.be/en/open-data?category=All&page=0",
    "sourceUrl": "https://statbel.fgov.be/en/open-data?category=All&page=0"
  },
  {
    "id": "statistik-austria",
    "provider": "Statistik Austria",
    "licence": "Statistik Austria reuse terms",
    "spdx": null,
    "licenceUrl": "https://www.statistik.at/services/tools/regionale-internationale-daten/regionale-daten-und-gliederungen/regionale-gliederungen",
    "sourceUrl": "https://www.statistik.at/services/tools/regionale-internationale-daten/regionale-daten-und-gliederungen/regionale-gliederungen"
  },
  {
    "id": "swisstopo",
    "provider": "swisstopo",
    "licence": "swisstopo reuse terms",
    "spdx": null,
    "licenceUrl": "https://www.swisstopo.admin.ch/en/official-directory-of-towns-and-cities",
    "sourceUrl": "https://www.swisstopo.admin.ch/en/official-directory-of-towns-and-cities"
  },
  {
    "id": "trafiklab-samtrafiken-sweden",
    "provider": "Trafiklab / Samtrafiken (Sweden)",
    "licence": "CC0 1.0",
    "spdx": null,
    "licenceUrl": "https://opendata.samtrafiken.se/gtfs-sweden/sweden.zip",
    "sourceUrl": "https://opendata.samtrafiken.se/gtfs-sweden/sweden.zip"
  },
  {
    "id": "wikidata",
    "provider": "Wikidata",
    "licence": "Creative Commons CC0 1.0 Universal",
    "spdx": "CC0-1.0",
    "licenceUrl": "https://creativecommons.org/publicdomain/zero/1.0/",
    "sourceUrl": "https://query.wikidata.org/sparql"
  }
];

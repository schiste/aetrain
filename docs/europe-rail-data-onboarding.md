# Europe Rail Data Onboarding

This document turns the Europe-wide discovery pass into an explicit pipeline
roadmap.

## Current Result

After a country-by-country source pass, Europe falls into several practical
groups.

### 1. Ready now with the current pipeline

- France: already onboarded with GTFS, station reference data, and official RFN
  geometry
- Luxembourg: official GTFS resolved through the data.public.lu dataset API and
  successfully built with the current `gtfs_basic` path
- Austria: official ÖBB GTFS built successfully after adding support for nested
  GTFS archive roots
- Germany: official nationwide DELFI GTFS built successfully through the
  directory-listing resolver
- Switzerland: official national GTFS built successfully from the public
  dataset page, with a signed-download redirect workaround
- Spain:
  - mainline / AVE / long-distance GTFS built successfully
  - Cercanías / Rodalies GTFS built successfully after tolerant CSV trimming

France, Luxembourg, Austria, Germany, Switzerland, and the two Spain targets
are now source-verified and rail-validated in the current pipeline.

### 2. Direct-feed candidates validated in this pass, but not rail-ready yet

- Estonia: the historical `peatus.ee/gtfs/gtfs.zip` endpoint now returns a
  shutdown HTML page instead of a GTFS archive
- Lithuania: the official `LTSAR.zip` archive fetches correctly, but the
  verified feed currently exposes bus-only `route_type=3` services and produced
  zero rail artifacts in `gtfs_basic`

These sources remain inventoried, but they are intentionally inactive in the
seed manifest until the endpoint or feed scope issue is resolved.

### 3. Official, but still blocked after live validation

- Norway: the documented `Current_latest-gtfs.zip` URL is an official GTFS stop
  dump with `stops.txt` and `feed_info.txt`, not a usable national timetable
  feed. Resolved on 2026-12-05 through Entur's aggregated NeTEx, see the NeTEx
  section below

Required engineering:

- Norway:
  - verify the real timetable publication path in Entur's ecosystem
  - or switch the country to a NeTEx-first ingest path

### 4. Credentials and licence gates (implemented)

Manifest sources can now declare `auth` (header, query, basic or bearer
credentials read from environment variables), `licence_acceptance`, `url_env`,
`request_headers` and `converter`; see `data/manifests/README.md`. Sources
whose credentials or licence acceptance are missing are skipped with a warning
(an error with `--locked`), and the targets that depend on them drop out of the
run and out of aggregates.

| Country | Source | Status |
|---|---|---|
| Sweden | Trafiklab GTFS Sweden 3, `?key=` query parameter | wired, needs `TRAFIKLAB_API_KEY` |
| Ireland | NTA `GTFS_Irish_Rail.zip` | wired, **no key needed** |
| Finland | Fintraffic `gtfs-passenger-stops.zip` | wired, **no key needed** |
| Belgium | SNCB/NMBS GTFS (iRail mirror) | wired, gated by `AETRAIN_ACCEPT_BE_SNCB=1` |
| Netherlands | OVapi `gtfs-nl.zip` | wired, no gate (open licence) |
| Great Britain | RDG timetable CIF via Rail Data Marketplace | wired, needs `RDM_TIMETABLE_URL` |

#### Sweden

Source: Trafiklab GTFS Sweden 3 static data,
`https://opendata.samtrafiken.se/gtfs-sweden/sweden.zip?key={apikey}` (from
<https://www.trafiklab.se/api/gtfs-datasets/gtfs-sweden/>), CC0. The key is
free but account-bound. Bronze keys allow 50 static downloads per month and 10
per minute, so the fetch cache (`ETag`/`Last-Modified` change detection) matters
and CI should not refetch on every run. The feed is a multimodal national
dataset; rail is selected by the pipeline's route-type filter (2 and 100-117).
This was verified against the official documentation only; no key was
available, so a full build has not been run.

#### Ireland

`developer.nationaltransport.ie` is the API portal for GTFS-Realtime. The static
GTFS files are published for free download on
<https://www.transportforireland.ie/transitData/PT_Data.html> (CC BY 4.0,
attribution to the National Transport Authority), including a per-operator
`GTFS_Irish_Rail.zip`. Verified on 2026-12-05: HTTP 200 without any key, a
rail-only 10.7 MB archive (agency `IR`, all routes `route_type=2`, 152 stops,
about 6.1k trips, calendar valid to 2027-12-04). The manifest therefore uses no
`auth` and the `NTA_API_KEY` variable is not needed. (The feed declares the
agency timezone `Europe/London`; Dublin has the same offset.)

#### Finland

Fintraffic publishes official static GTFS for VR passenger trains at
`https://rata.digitraffic.fi/api/v1/trains/gtfs-passenger.zip`,
`gtfs-passenger-stops.zip` (without pass-by stops) and `gtfs-all.zip`
(<https://www.digitraffic.fi/en/railway-traffic/>), CC BY 4.0, regenerated
daily, no key. Verified with real requests on 2026-12-05 (3.2 MB for
`gtfs-passenger-stops.zip`: agency `VR`, 752 stop rows, 16,567 trips, 489
`route_type=102` and 73 `109` routes, calendar 2026-11-28 to 2027-12-31). One
quirk: a plain GET without `Accept-Encoding: gzip` is answered with HTTP 406 by
CloudFront while HEAD works, so the source carries
`request_headers = { "Accept-Encoding" = "gzip" }` (the ZIP itself is not
content-encoded). Because an official GTFS exists, no `aetrain-digitraffic`
adapter crate was built; the REST API (`/metadata/stations`, 566 stations of
which 215 carry passenger traffic) remains available as a fallback if the GTFS
feed is ever withdrawn.

#### Belgium and the Netherlands: do the terms require acceptance?

- **Belgium (SNCB/NMBS): yes.** SNCB's developer pages
  (<https://www.belgiantrain.be/en/3rd-party-services/mobility-service-providers/public-data>)
  state that access and use of the timetable data is subject to a standard
  licence agreement that the re-user must request and sign through a form
  (royalty-free, but it restricts redistribution of the raw data and imposes
  re-use guidelines, and SNCB gives no support). Checked 2026-12-05. The
  manifest source `be-sncb-gtfs` therefore has `licence_acceptance` and is
  skipped until `AETRAIN_ACCEPT_BE_SNCB=1` records that the operator accepted
  those terms. Note that the pipeline downloads the iRail mirror
  (`gtfs.irail.be`), which the SNCB licence may not cover; moving to the
  official `transportdata.be` resource is an open item.
- **Netherlands (OVapi): no.** `https://gtfs.ovapi.nl/README` states that the
  feeds are created from open data files published by the transit agencies
  under an open licence and "You are free to use this data" (best effort, no
  SLA, no impersonation of the agencies), with only a technical usage policy
  (identify yourself in `User-Agent`, honour conditional requests, send
  `Accept-Encoding: gzip`). No registration or acceptance step exists, so no gate
  was added. The older inventory entry pointed at NDOV Loket, whose raw feeds do
  need a signed user agreement, but the pipeline does not use NDOV Loket.

#### Great Britain

The adapter is the `aetrain-cif` crate (library plus CLI).

- **Input.** The RDG "Timetable - Full Refresh - Weekly" zip from the Rail Data
  Marketplace (RDM) containing the CIF schedule file (`...MCA`) and the master
  station names file (`...MSN`). Multiple MCA files are applied in order.
- **Records.** `HD`, `BS` (N/D/R transactions), `BX` (ATOC code), `LO`/`LI`/`LT`
  are decoded; `TI`/`TA`/`AA`/`CR`/`ZZ` are skipped, so associations and
  change-en-route are ignored for now. Column offsets follow RSPS5046 and match
  community parsers; they are covered by checked-in 80-column fixtures but have
  not yet been exercised on a real RDM extract.
- **STP.** For each train UID and calendar date the highest-priority schedule
  that runs on that date wins: `C` (cancellation) over `O` (overlay) over `N`
  (new) over `P` (permanent), later file order breaking ties. Days-of-week masks
  and date ranges apply per schedule, so an overlay with a different mask only
  replaces the permanent schedule on matching weekdays.
- **Bank holidays.** `X` schedules do not run on England and Wales bank holiday
  Mondays (gov.uk list, 2025-2029, embedded; override via
  `ConvertOptions::bank_holidays`). `G` (Glasgow holidays) needs a caller-supplied
  list and is a no-op by default.
- **Passenger filter.** Status `P` and `1` only, excluding ECS (`EE`, `EL`,
  `ES`) and staff (`OS`) categories; buses and ships are opt-in. Only stops with
  a public time are calling points; passing points, operational stops and timing
  points without CRS are dropped. Public times are used in `stop_times.txt`;
  services crossing midnight get times of 24:00:00 and later and run on the
  origin date.
- **Stations.** Keyed by CRS via the MSN TIPLOC-to-CRS mapping. CIF has no
  coordinates, so they come from NaPTAN rail access areas
  (`https://naptan.api.dft.gov.uk/v1/access-nodes?dataFormat=csv&atcoAreaCodes=910`,
  ATCO code `9100<TIPLOC>`, 2,716 `RLY` rows on 2026-12-05). Licence: NaPTAN is
  published by the Department for Transport under the Open Government Licence
  v3.0 (the `feed_info.txt` of the converted feed carries the attribution).
  Calls at stations NaPTAN cannot locate are dropped and counted.
- **Download mechanism (RDM).** Per RDM's own guide, "Access file data and
  automate transfers" (<https://raildata.org.uk/helpAndInformation/guides/how-to-access-automate-file-data>),
  a file product is accessed by subscribing (accepting the platform agreement and
  the publisher's licence), then downloading from the product's *Data files* tab
  or configuring *File transfers* to push each new file to your own AWS S3,
  Google Cloud Storage, Azure Blob container or an SFTP destination. There is no
  documented pull API with a long-lived key for file products (RDM's API key and
  bearer-token auth applies to API products), and the old National Rail Data
  Portal token flow is being retired. The manifest therefore reads the zip
  location from `RDM_TIMETABLE_URL` (a `file://` path, or an HTTPS/presigned URL
  to your own bucket) and is skipped until it is set. Subscribing to the
  timetable product is a manual, account-bound step.
- **Scope.** The target `gb-national` is active but intentionally not an input of
  `europe-validated` until a real extract has been converted and reviewed.

### 5. Still needs a new adapter family

- Slovenia: NeTEx-first national access point (the NeTEx converter now exists,
  see the NeTEx section; the data itself still needs B2B registration)

## Geometry Direction

For Europe-scale mapping, schedule ingestion and rail geometry should be treated
as separate layers.

Recommended long-term order:

1. schedule ingestion from official national feeds
2. official infrastructure geometry where available
3. OSM/Geofabrik rail graph fallback where official geometry is absent
4. route-shape precedence:
   - GTFS `shapes.txt`
   - official infrastructure graph
   - OSM rail graph
   - straight-line fallback only as the final escape hatch

## Country Registry

The canonical status registry lives in:

- `data/inventory/europe-rail-onboarding.toml`

That file is the source of truth for:

- countries already seed-manifest ready
- countries blocked on auth, contract, or format work
- countries with no verified official machine-readable national source yet
- countries with no active national rail target

## NeTEx Onboarding Pass (2026-12-05)

### Converter

`packages/rust/aetrain-netex` is a streaming NeTEx reader (EPIP, Nordic and
Italian-profile constructs) that writes a GTFS zip (`agency`, `stops`, `routes`,
`trips`, `stop_times`, `calendar_dates`). It was chosen over a native
intermediate representation because the normalize GTFS-only path
(`build_gtfs_basic_dataset`) already owns station/city clustering, service
patterns and edge building, so a converter reuses all of it with a ~30 line
change in normalize (`SourceKind::Netex` plus a conversion step in the
`gtfs_basic` adapter that caches `<name>.gtfs.zip` next to the raw file).

How it works:

- input may be an `.xml`, a `.zip` (also nested zips) or a directory
- pass 1 streams every document and builds small reference tables (stop places,
  quays, scheduled stop points and assignments, lines, routes, journey patterns,
  destination displays, operators, day types, operating periods/days, UIC bit
  periods, dated service journeys); pass 2 streams `ServiceJourney` elements and
  writes trips and stop times immediately. Entities are parsed one at a time, so
  memory stays bounded (Norway, 5.8 GB of XML: 250 MB RSS, about 4.5 minutes)
- references resolve across files and frames regardless of file order
- stops: quays become child stops of their stop place (station,
  `location_type=1`), names come from the stop place, platform from the quay
  public code, UIC from `KeyList` or `PrivateCode type=uic`
- mode filter: `TransportMode=rail` on the journey or its line; submodes map to
  GTFS extended types (101 high speed, 102 long distance/international, 103
  interregional, 105 night/sleeper, 106 regional, 107 tourist, 108 shuttle, 109
  suburban); `water` only with `--ferry`
- times: `DayOffset` values and rollover past midnight give hours over 24
- dates: `DayType` + `DayTypeAssignment` (Date, OperatingDay, OperatingPeriod,
  UicOperatingPeriod with `ValidDayBits`, `isAvailable=false` exceptions, weekday
  filters) and Entur-style `DatedServiceJourney` (cancelled/replaced skipped)

Not supported (counted or documented limits): `AvailabilityCondition`/
`ValidityCondition` clipping, runtime-based timing (`TimeDemandType` without
passing times), non-WGS84 coordinates (sites dropped), `FlexibleLine` booking
rules, and id collisions between documents (see Czechia).

CLI: `cargo run --release -p aetrain-netex --bin netex-to-gtfs -- <input> <out.zip>
[--timezone TZ] [--ferry] [--from DATE] [--to DATE]`. Single-source ingestion
report: `cargo run --release -p aetrain-normalize --example ingest_report --
<gtfs-or-netex> <source-id> <CC>`.

### Real validation results

| Source | Conversion | Ingestion (`build_gtfs_basic_dataset`) |
|---|---|---|
| Norway Entur NeTEx (319 MB zip, 4,858 XML files, 388,716 journeys) | 23,624 rail trips (362,140 non-rail and 2,952 undated journeys dropped), 482 stations, 783 stops, 57 routes, 12 operators, 223,294 stop times, 993 services, 37,922 service dates, 2025-10-31..2027-12-01 | 482 GTFS stations, 472 cities, 1,219 edges, 638 service patterns, 23,624 trips, 6 issues |
| Czechia CIS JR NeTEx GVD2026 (63.8 MB, 13,252 files) | 0 trips: StopPlaces have no coordinates; follow-up added per-document id scoping and a `--gazetteer` CSV input, but no open coordinate set could be fetched (Overpass at capacity); candidate is OSM (ODbL) `railway=station\|halt` nodes, `ref` minus SR70 check digit | not re-run |
| Italy Trenord GTFS (1.66 MB) | n/a | 494 stations, 439 cities, 1,183 edges, 617 patterns, 6,745 trips, 2026-07-26..2026-12-12 |
| Poland mkuran polish_trains GTFS (35.7 MB) | n/a | 3,110 stations, 2,589 cities, 7,026 edges, 3,606 patterns, 26,709 trips, 2026-12-02..2027-01-03 |
| Portugal CP GTFS | n/a | 457 stations, 1,202 edges, 3,174 trips, 2025-12-14..2027-12-11 |
| Croatia HZPP GTFS | n/a | 453 stations, 634 edges, 43,259 trips, no service dates (calendar.txt only) |
| Latvia ViVi GTFS | n/a | 138 stations, 367 edges, 350 trips, 2026-12-05..2026-12-12 |
| Estonia Elron GTFS (Remix) | n/a | 243 stations, 304 edges, 1,955 trips, only 3 service dates (calendar.txt) |

Finding: normalize derives service dates from `calendar_dates.txt` only and
ignores `calendar.txt`. Croatia and Estonia (and any similar feed) therefore
report no or too few service dates. Supporting `calendar.txt` in the GTFS
ingestion is a prerequisite for activating those two.

### Per-country sources

| Country | Source | Format | Licence | Auth | Verified 2026-12-05 | Manifest |
|---|---|---|---|---|---|---|
| Norway | https://storage.googleapis.com/marduk-production/outbound/netex/rb_norway-aggregated-netex.zip (Entur; also `.../outbound/gtfs/rb_norway-aggregated-gtfs.zip`, 572 MB) | NeTEx Nordic (+GTFS) | NLOD | none | 200, 319,410,163 B, nightly | `no-entur-netex`, active, target `no-national` |
| Czechia | https://portal.cisjr.cz/pub/netex/NeTEx_GVD2026.zip (+ `NeTEx_GVD2026_updates_*`, `NeTEx_DrahyMestske.zip`, `NeTEx_VerejnaLinkovaDoprava.zip`) | NeTEx EPIP | not stated | none | 200, 63.8 MB; no stop coordinates | `cz-cisjr-netex-gvd`, inactive |
| Italy | NAP (RAP APIs) for NeTEx Italian profile; open regional GTFS: Trenord https://www.dati.lombardia.it/download/3z4k-mxz9/application%2Fzip | NeTEx / GTFS | not stated | NAP needs auth | Trenord 302 then 200, 1.66 MB | `it-trenord-gtfs`, inactive |
| Poland | https://mkuran.pl/gtfs/polish_trains.zip (community); https://kolejemalopolskie.com.pl/rozklady_jazdy/ald-gtfs.zip (official, regional) | GTFS | PKP PLK / KM public-sector terms | none | 200, 35.7 MB | `pl-polish-trains-gtfs`, inactive |
| Denmark | https://www.rejseplanen.info/labs/GTFS.zip | GTFS | CC BY 4.0 vs CC BY-ND (conflicting) | Labs account documented; URL open | 200, 53.4 MB | `dk-rejseplanen-gtfs`, inactive |
| Portugal | https://publico.cp.pt/gtfs/gtfs.zip | GTFS | not found | none | 200, 0.5 MB, daily | `pt-cp-gtfs`, inactive |
| Hungary | MAV GTFS via https://www.mavcsoport.hu/gtfs-igenybejelento | GTFS | not found | emailed API key | host unreachable | inventory only |
| Slovakia | https://www.zsr.sk/files/pre-cestujucich/cestovny-poriadok/gtfs/gtfs.zip | GTFS | CC0 (per Mobility Database) | none | 307 to an HTML page; feed inactive | inventory only |
| Croatia | https://www.hzpp.hr/GTFS_files.zip | GTFS | not stated | none | 200, 2.8 MB | `hr-hzpp-gtfs`, inactive |
| Romania | https://jbb.ghsq.de/gtfs/ro-railway.gtfs.zip (community conversion of data.gov.ro) | GTFS | OGL-Romania (source data) | none | 200, 28 MB | `ro-railway-gtfs`, inactive |
| Bulgaria | https://sipbg.gov.bg/bgnap/portal | none found | n/a | n/a | portal 200, no BDZ feed | inventory only |
| Greece | https://data.nap.gov.gr/dataset?tags=Rail | XLSX / API | not found | n/a | not a timetable standard | inventory only |
| Latvia | https://vivi.lv/uploads/GTFS.zip | GTFS | via data.gov.lv, unconfirmed | none | 200, 1.6 MB, nightly | `lv-vivi-gtfs`, inactive |
| Lithuania | https://www.visimarsrutai.lt/gtfs/gtfs_all.zip | GTFS | not stated | none | 200, 74.9 MB, bus-dominated | existing `lt-ltsa-gtfs`, inactive |
| Estonia | https://eu-gtfs.remix.com/elron.zip (peatus.ee and elron.ee/gtfs still dead) | GTFS | not stated | none | 200, 1.3 MB | `ee-elron-gtfs`, inactive |
| Slovenia | https://b2b.nap.si/data/b2b.gtfs and NeTEx via nap.si | GTFS / NeTEx | not found | registration (403/401) | blocked | inventory only |

Only Norway is active: it is the only source that is openly licensed (NLOD),
unauthenticated and validated end to end. The others have an unconfirmed or
conflicting licence, a scope problem, or an auth gate, so they stay inactive
with the reason in the manifest `notes`. Norway is not yet in the
`europe-validated` aggregate inputs because that aggregate was not rebuilt in
this pass.

Next engineering steps: `calendar.txt` support in GTFS ingestion; an external
station gazetteer option and per-document id scoping in `aetrain-netex` for
Czechia; licence confirmation for the inactive feeds; a Norway rail-geometry
authority (Geofabrik) before promotion.

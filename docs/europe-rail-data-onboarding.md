# Europe Rail Data Onboarding

This document turns the Europe-wide discovery pass into an explicit pipeline
roadmap.

## Current Result

After a country-by-country source pass, Europe falls into five practical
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
- Finland: official FINAP and Digitraffic rail APIs were verified, but this
  pass did not validate a downloadable national GTFS or NeTEx rail package

Required engineering:

- Norway:
  - verify the real timetable publication path in Entur's ecosystem
  - or switch the country to a NeTEx-first ingest path
- Finland:
  - either onboard a public national package if one exists
  - or build a new adapter against the official API surfaces

### 4. Official, but still needs API-key support

- Ireland
- Sweden

Required engineering:

- environment-driven API key injection
- explicit secret-free manifest templates
- per-source auth metadata and fetch diagnostics

### 5. Official, but still gated by contract, registration, or licence workflow

- Belgium
- Netherlands

Required engineering:

- source gating metadata
- operator runbook for manual approval / contract completion
- ability to keep sources inventoried before activation

### 6. Official, but still needs a new adapter family

- Slovenia: NeTEx-first national access point (the NeTEx converter now exists,
  see below; the data itself still needs B2B registration)
- United Kingdom: official rail timetable/open-data ecosystem, but not a
  national GTFS feed

Required engineering:

- NeTEx adapter for timetable/stops import
- non-GTFS rail adapter for UK rail timetable formats if UK national coverage is
  a Stage 1 requirement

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

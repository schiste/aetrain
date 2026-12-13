# Europe and UK rail preview

Run from the repository root with Node 24+, Rust and the web dependencies installed.
The normal Pages build continues to use the published dataset. This preview is local.
Use it to check connections and identify missing routes before reviewing a feed for release.

## Run an existing preview

```sh
npm --prefix apps/web run dev:europe
```

Open the Vite URL (normally http://localhost:2403). The sidebar should say “Preview”.
Verify London to Edinburgh, Cardiff, Paris and Brussels. Belfast uses Irish Rail data.
Northern Ireland and Great Britain have separate rail networks. The planner does
not infer a ferry crossing between them.

Search for Tirana, Minsk or Moscow and choose **View railway tracks only**.
Albania, Belarus and European Russia have an optional infrastructure layer.
These maps show physical tracks, which can include freight lines and sidings.
They load only on request, never add journey legs and have no passenger
timetable in this preview. Close the cyan label to remove the overlay.
The Russian extract covers selected western districts and the map extends
to roughly 52° E. Generate the three layers independently with
`python3 tools/preview-tracks.py AL BY RU`.

## Build from scratch

```sh
npm --prefix apps/web ci
bash scripts/build-wasm.sh
cargo build --profile pipeline --jobs 2 -p aetrain-pipeline
export AETRAIN_PIPELINE=target/pipeline/aetrain-pipeline
"$AETRAIN_PIPELINE" run --manifest data/manifests/europe.gtfs.sources.toml --target europe-validated
node apps/web/scripts/europe-preview.mjs fetch
node apps/web/scripts/europe-preview.mjs build
python3 tools/preview-tracks.py
node apps/web/scripts/europe-preview.mjs combine
python3 tools/journey-data.py
node apps/web/scripts/europe-coverage.mjs
```

Skip the validated build when its national outputs and Wikidata cache are already
present. The base target respects the existing [access settings](../data/manifests/README.md).
The full preview downloads large multimodal feeds. To try just the UK and Eurostar,
append `gb-transit gb-eurostar` to each of the fetch, build and combine commands.
Use `python3 tools/preview-tracks.py GB FR BE` for their track layers.
Fetch and build continue after an individual source fails and exit nonzero. Retry
the failed IDs separately. Combine requires every requested candidate and uses
the available national targets from the base build. Rebuild stale inputs first.

The separate preview manifest, cache, source lock and browser files live in
`data/build/europe-preview/`. National targets write canonical output under
`data/build/stage1/<target>/`. Combine writes only the browser input to
`data/build/stage1/europe-preview/local/runtime/web-debug/`. The app serves
only the preview's public directory.
The report reads the served boot graph and decodes each geometry tile at every
zoom level. It fails on straight shapes or if any of six London journeys lacks a
mapped path in either direction. It also checks each hop returned by the
planner for those trips.
Add `--strict` to also fail on any missing track or national coverage gap.
The report does not verify operating dates, fares, exact platform assignments
or whether a particular train follows the inferred path.

To list missing connections with country codes, names and city IDs, run

```sh
node apps/web/scripts/europe-coverage.mjs --gaps data/build/europe-preview/gaps.json
```

In the 12 December 2026 preview, 41 of the 50 inventory countries have
timetable connections, three have only infrastructure maps and six are
classified as having no active national railway. Of 98,409 directed connections,
559 lack usable shapes, including 43 from UK cities. The strict check therefore
fails. Regenerate the report after each refresh to see which gaps remain.

## Track geometry

A missing shape is a data bug. The map omits the affected hop and keeps the
timetable available for inspection. It never joins unrelated terminals, or
bridges unloaded sections. The overview keeps a real bend from each source
polyline. Truly collinear records are also withheld.

The local matcher uses [Geofabrik](https://download.geofabrik.de/) extracts
of [OpenStreetMap](https://www.openstreetmap.org/copyright) railway tracks.
Python 3 and curl download just the railway SHP and DBF members via HTTP ranges.
Each cached GeoJSON records its dated archive URLs. Delete the relevant country
file in `data/build/europe-preview/tracks/` to refresh it. The French extract
covers the northern Eurostar corridor. The matcher also uses cached national
railway graphs from the baseline. It prefers station coordinates from stops on the
same rail service, permits a snap within 500 metres, and rejects implausible
lengths or speeds. A shortest path through infrastructure is an estimate.
The canonical data and its release checks stay separate from these trial shapes.

After changing tracks alone, rerun `node apps/web/scripts/europe-preview.mjs layout`
and the coverage report. Wait for layout to finish before refreshing the app. Run `npm --prefix apps/web run e2e:europe` to check a
British and international trip in Chromium against the current local preview.

## Faster local checks

The native pipeline profile uses incremental compilation and skips the WebAssembly
release profile’s link-time optimization. The preview script uses the binary in
`AETRAIN_PIPELINE` when set and otherwise defaults to `target/pipeline/aetrain-pipeline`.

After the first successful build of a candidate, unchanged inputs reuse its
canonical outputs. This check compares the stored source digest, local file
metadata, executable, overrides, target configuration and required artifacts.
Pass `--force` to build to ignore the cache, or to fetch to download again.
Combine still recomputes cross-feed identity and routing. It skips duplicate
canonical and compact exports and the release quality reports. Run
`node apps/web/scripts/europe-preview.mjs report` to produce those separately.
That command reuses baseline rail networks when their source IDs, digests and
record counts agree. A preview cache hit does not verify a release lock.

For a small change, run only the affected tests first. The web command accepts
paths relative to apps/web. For example, from the repository root run

```sh
npm --prefix apps/web run test:focused -- scripts/preview-cache.test.ts src/ui/runtime/coverage.test.ts
cargo test --jobs 2 -p aetrain-normalize --lib eurostar_terminals
```

## Scope and sources

The candidate list combines inactive GTFS targets in the [main manifest](../data/manifests/europe.gtfs.sources.toml)
with [additional sources](../data/manifests/preview-feeds.json) identified through
[Transitous](https://github.com/public-transport/transitous/tree/main/feeds)
and [Mobility Database](https://mobilitydatabase.org/).
[GB Transit](https://planarnetwork.github.io/gb-transit/) converts the Rail Delivery Group timetable.
Use only one British domestic source per aggregate. The Eurostar feed connects
London St Pancras to mainland Europe. The Swedish snapshot is
[GTFS Sweden 3](https://mobilitydatabase.org/feeds/gtfs/mdb-2939).
The [Slovak catalogue](https://data.slovensko.sk/datasety/ebeeedf1-aca2-451a-bdc0-35d536714888)
can change its distribution URL on refresh.

The presence of one international station does not imply nationwide coverage.
The app offers an external public transport lookup for missing stations and
unconnected legs. Following the link shares the places with Google Maps.
No substitute train services are generated for countries without regular rail.

Keep trial data out of release publishing. Confirm each provider's terms,
attribution, update cadence and service horizon, review border connections and
track geometry, and run the [normal refresh gates](data-refresh.md) before promotion.

## Plan journey

The map estimates travel time using the rail graph. **Explore** sets a time budget from the last stop. Direct mode uses only outgoing edges explicitly marked direct and clears on a route change. Other map visibility filters still apply. **Route** can minimize estimated riding time with up to ten intermediate stops and fixed endpoints. Preview the order before applying it. Neither estimate includes waits or proves a train runs on the chosen date.

**Trains** searches one leg at a time. Choose departures in station local time. Each search checks the service calendar, exception dates and boarding restrictions. For one change, the planner looks for matching station and city IDs and allows 15 to 180 minutes. It retains the earliest onward arrival per operator for each incoming train and station. Check transfer feasibility, disruption and check-in requirements with the operator. Timetable selection does not change the path drawn on the map. A selected service can use a different physical route.

From the repo root, run `python3 tools/journey-data.py` with Python 3.11+ after combining the Europe preview. The first run reads the service chunks and cached GTFS archives. Later runs reuse per-feed indexes. To rebuild a single feed, append its source ID. Use `python3 tools/journey-data.py map` to refresh stop mappings if the normalized services change without a dataset version change. Keep snapshot versions distinct. The browser requests the matching `/departures/<dataset_version>/index.json` only when you search trains. Serve its content-hashed files alongside the index. The selectable window starts at the snapshot date and spans 92 days. Individual feeds often end sooner. Frequency templates and on-demand boarding are omitted.

**Tickets** shows a published zone price only when the matching feed rules yield a single price. Enter party quotes and any pass supplements separately. The comparison requires a common currency and all inputs. There is no live inventory or payment handling. Quotes, chosen rides and saved sights stay in the browser and are excluded from shared URLs.

### Places and detours

**Places** ranks sights and stops locally, without an LLM, account or API key. Tap the nearby sights button at a stop or open Explore or Places. The app tries the bundled Wikidata snapshot used for scoring, then the guide advertised by the active dataset. If neither loads, the 202 built-in sights remain available. No trip coordinates or user preferences are sent to Wikimedia. When no sights match the time budget with all interests selected, the planner suggests reachable rail stops by added time where possible.

The automatic importer uses [Wikidata](https://www.wikidata.org/) structured data. It queries each exact instance-of class from `apps/web/src/journey/categories.json` for names, coordinates, link counts and optional English Wikipedia titles. Add a class QID, theme and matching label in `kinds.json` to extend coverage. The importer keeps items in the European bounding box with English labels and at least four Wikimedia sitelinks. It excludes items with a past Wikidata dissolution or demolition date (P576). Missing dates and uneven coverage can still produce outdated entries or omit local attractions. The guide does not establish current public access or opening hours.

Run these commands from the repository root with Python 3.11+ and curl.

City interest is a coverage indicator out of ten. A matched settlement earns one point at each of 1, 25 and 75 Wikimedia links. Distinct sights within 6 km earn one point at each of 1, 5 and 20 sights. Two and four themes add one point each. A sight with at least 20 links or Wikipedia editions and a sight within 2 km each add one point. Stops without evidence stay unscored and visible at the minimum filter. The score is independent of trip preferences and saved sights.

- After refreshing the guide, rail data or settlement cache, run `cd apps/web && node scripts/city-interest.mjs` with Node 24. It reads the local release under `dist-data`, regional network and `data/cache/raw/wikidata-settlements/wikidata-settlements.json`. Commit the regenerated `public/regional/interest.json` with the guide.
- `python3 tools/guide.py` updates stale or missing categories and writes the bundled snapshot. Review changes to `apps/web/src/journey/guide.json` alongside category edits.
- `python3 tools/guide.py --offline` rebuilds from the category cache and checked-in snapshot. Use `--force` for a fresh online pull.
- `python3 -B tools/test_guide.py` runs offline import and manifest checks.
- `python3 tools/journey-places.py` separately refreshes the curated list from `tools/journey-sights.txt`. Use `--enrich` for Wikidata fields only. These records take precedence on duplicate QIDs.

The weekly data job refreshes independent category caches after 30 days. It retains previous records on query errors or a drop exceeding 20%. During layout, `python3 tools/guide.py --offline --dataset dist-data` attaches the guide to an unpublished version, updates the manifest hashes and sets `journey_guide` in the pointer. Never modify a published version. Regular frontend builds and tests require no Wikidata connection.

The planner indexes sights within six kilometres of each city marker and excludes detours within ten kilometres of existing stops. Expand scores to see the weights. Documentation coverage can favour well-known attractions. The automatic catalogue counts all Wikimedia sitelinks and the curated records count Wikipedia editions. Scores describe trip preferences.

Generated timetables are local preview artifacts. Check redistribution terms for each feed before any publication.

## Regional additions in the production web build

The production app loads the base dataset and a separate, checked-in regional snapshot. The
regional network adds cities by canonical ID, preserving station indices in the base
dataset. Its geometry streams through the existing viewport loader. The timetable
worker resolves service dates against each index's own start day. The additional
feeds and dates are listed in [regional sources](../apps/web/public/regional/sources.html).
The snapshot is independent of the weekly base refresh. Train searches stop returning
each service when its calendar ends. Replace short-horizon feeds promptly.

The additional tracks share the planner network colour. Use the railway toggle to hide them. It uses Geofabrik extracts of
OpenStreetMap railways and named rail stations and halts under ODbL 1.0.
Keep rail, narrow gauge and rack railway ways. Drop disconnected components without
a station or halt, then prune terminal branches without a station within 250 metres
of a source vertex. This approximation can still include freight tracks, particularly
in yards near stations. It can also omit genuine border or remote branches. A mapped station can be located without
claiming a passenger service. A station lookup never adds an invented trip.
The reference layer is simplified for overview, with finer tiles from zoom 8.
The general classifier still distinguishes countries with no passenger railway.

With the matching published base boot files in `dist-data/datasets` and a populated local preview, regenerate the assets as follows.

```sh
python3 tools/preview-tracks.py GB IE IT FR-COR PT DK SE PL CZ SK HU SI HR RO BG GR EE LV LT UA MD BA RS MK ME XK LI MC TR GE AM AZ
python3 tools/rail-stations.py
python3 tools/rail-atlas.py
python3 tools/rail-calendars.py
curl -fL https://static.data.gouv.fr/resources/gtfs-transport-horaires-chemins-de-fer-corse-1/20260303-151209/chemin-de-fer-de-la-corse.zip -o /tmp/cfc.zip
python3 tools/regional-rail.py /tmp/cfc.zip
cd apps/web
node --test src/data/regional.test.ts
npm run build
E2E_REGIONAL=1 ./node_modules/.bin/playwright test regional.spec.ts --project mobile-chromium
```

The browser check uses local copies of production data in dist-data and
data/build/release-schedules/public. The ordinary fixture build excludes both
large asset trees. Refresh the relevant cached extracts before regeneration.
Review the base feed exclusions, city redirects, provider terms, effective
dates, and cross-border routes on every update. Remove stale unreferenced
timetable shards from the generated output when replacing it. The March Corsican
archive supplies shapes and stops only. The selected daily services in the
generator need a new operator sheet after 3 January 2027. Do not extend calendar
masks without matching published times.

## Timetable sources added on 12 December 2026

The local preview has 41 feed IDs. The public base and regional indexes include
all 41 plus the separate Corsican timetable. The table covers the latest 16
imports. Permission to publish these feeds in Aetrain does not grant other
projects permission to reuse them. A horizon is the last day with a set service bit in the
preview, capped by its 96-day window. It does not imply daily service.
Run `python3 tools/rail-calendars.py` after rebuilding to check for changes.
See [candidate URLs](../data/manifests/preview-feeds.json) and the
[main manifest](../data/manifests/europe.gtfs.sources.toml) for exact inputs.

| Country | Preview provider | Horizon | Source terms and refresh notes |
| --- | --- | --- | --- |
| United Kingdom | [GB Transit](https://planarnetwork.github.io/gb-transit/feeds/using-this-data/) | 15 Mar 2027 | Rail Settlement Plan and National Rail Enquiries terms for redistribution |
| Italy | [BusOne Trenitalia](https://proxy.busone.app/trenitalia/) | 15 Mar 2027 | Eligibility for noncommercial use or written permission, plus original provider terms |
| Portugal | [CP](https://publico.cp.pt/gtfs/gtfs.zip) | 15 Mar 2027 | Direct CP GTFS |
| Czechia | Oběhy CZPTT | 20 Dec 2026 | Short calendar horizon |
| Lithuania | LTG Link via Jonah Brüchert | 8 Feb 2027 | Archive names ODbL for stops and shapes only. Alternative source from the [LTSA open feed](https://data.gov.lt/datasets/1929/) |
| Greece | Hellenic Train via jbb | 31 Dec 2026 | Provider terms apply |
| Hungary | MÁV via jbb | 15 Mar 2027 | MÁV provider terms |
| Ukraine | Ukrzaliznytsia via jbb | 15 Mar 2027 | Provider terms apply |
| Montenegro | ŽPCG via jbb | 12 Dec 2026 | Needs a new calendar |
| Armenia | Armenian Railway via Jonah Brüchert | 15 Mar 2027 | Provider terms apply |
| Georgia | Georgian Railway Map | 15 Mar 2027 | Georgian Railway Map terms |
| Serbia | Srbijavoz via vekejsn | 15 Mar 2027 | Provider terms apply |
| Turkey | TCDD via yasinkaraaslan | 31 Dec 2026 | Generator licence separate from data rights |
| Bosnia and Herzegovina | ŽFBiH and ŽRS via Petr Novák | 15 Mar 2027 | [CC BY-NC-SA](https://github.com/hoermalmeister/gtfs-rehost) for adapted feed data |
| Kosovo | Trainkos via Petr Novák | 15 Mar 2027 | Same noncommercial share-alike terms |
| Moldova | CFM via Petr Novák | 15 Mar 2027 | Same noncommercial share-alike terms |

Recheck Austrian, Croatian, Latvian and Lombardy feeds after the December
timetable change. Their current preview calendars stop on 12 December.

### Rail overview

After publishing a release or replacing regional tracks, run
`cd apps/web && node scripts/rail-overview.mjs` with Node 24+ and the
release in `dist-data`. Commit `public/rail-overview.json` alongside the
regional changes. The generator projects the validated rail polylines,
removes duplicate segments and groups paths by geographic extent.

Below zoom 8 the map can then load only detailed tiles pinned to the
journey. If the dataset version differs or the overview fails to load,
the map falls back to viewport streaming. For a full-scale mobile check,
build production and run `E2E_REGIONAL=1 npm run e2e -- regional.spec.ts --project=mobile-chromium`
with the local release and schedule archives present.

### Planner startup and frame pacing

Run `cd apps/web && node scripts/planner-snapshot.mjs` with Node 24+
after a release or changes to the regional network or interest scores.
Commit both `public/planner-snapshot.json` and `public/planner-stations.json`.
Generation checks cities, search entries, route pairs and station references
against the release adapter. A different live dataset version switches the
client back to the release loader. Station markers load above zoom 8.4.

Run `HEADED=1 BROWSER_CHANNEL=chrome node scripts/frame-pacing.mjs URL`
from `apps/web` against a production build with a working data origin.
Use a fresh profile on the target display, repeat the run and record network
conditions. The script enters Paris during startup, records when results
reach an animation frame and when routing initializes, then compares idle,
pan, pinch and wheel intervals. At 120 Hz a frame takes 8.33 ms. The count
above 12.5 ms flags intervals longer than one and a half refresh periods.
Browser callback timing alone cannot establish physical display cadence.

After rebuilding WebAssembly, run `node scripts/check-indexed-routing.mjs`
from `apps/web`. It compares the indexed constructor with the named-edge
constructor on the full snapshot, including search aliases and travel times
with two transfer penalties. The frame benchmark also checks that the
browser used indexed WebAssembly routing.

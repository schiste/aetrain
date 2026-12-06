# City Registry Layer

The city registry is the authority layer between raw public sources and the
runtime trip-planning artifacts.

Its job is to answer four questions before GTFS or local feed data can create a
customer-facing city:

- What municipality or city is this?
- Which country owns that canonical identity?
- Which rail stations belong to it?
- Which enrichment facts can be attached without changing identity?

## Source Stack

The registry uses a hierarchy, not a flat merge.

1. `municipality_identity`

   Official municipality registries define canonical identity, country,
   administrative codes, coordinates, and boundaries.

   Primary sources:

   - Eurostat GISCO LAU for the pan-European backbone
   - national statistical offices where the national source is stronger or more
     current than the pan-European release

2. `station_identity`

   Official transport registries define passenger rail stations.

   OSM can add station observations and names, but OSM alone is not enough to
   mint a canonical city.

3. `station_city_membership`

   Official station municipality codes, polygon containment, or equivalent
   administrative evidence binds a station to a city.

   This is the main defense against promoted station names such as `Toulouse
   Matabiau`, `Avignon TGV`, or bus-stop placeholders surviving in
   `cities.json`.

4. `enrichment`

   Wikidata enriches records with QIDs, labels, aliases, descriptions, source
   URLs, and population where available.

   It does not override official identity unless the official layer is missing
   and a quality rule explicitly allows a provisional identity.

5. `interest_signal`

   Future tourism and customer-facing ranking data belongs here:

   - museums
   - UNESCO sites
   - protected nature
   - coastline and scenic indicators
   - historical-interest signals

   These facts attach to a stable city ID; they must not participate in
   canonical identity resolution.

6. `feed_evidence`

   GTFS and national timetable feeds contribute operational evidence: station
   use, route availability, and aliases.

   They do not create canonical cities silently.

## Artifact Schemas

The registry crate defines these first-class artifact records:

- `RegistryCity`
- `RegistryStation`
- `RegistryCityStationMembership`
- `RegistryNameVariant`
- `RegistryCityFacts`
- `RegistryCitySignals`
- `RegistryCityAuthorityEvidence`
- `RegistryStationCityMembershipEvidence`
- `RegistrySourceCoverageReport`

`RegistryStation` carries station-level identity fields, including
`station_id`, `display_name`, `country_code`, `location`, optional
`rail_anchor_location`, `station_kind`, `station_scope`,
`station_complex_id`, optional `wikidata_qid`, optional `uic_code`,
aliases, operators, networks, prominence, status, and external references.

The station layer emits separate artifacts for the final authority model:

- `station-authority.json` records accepted identifiers, exact-ID evidence,
  Wikidata QID status, and resolution state per station.
- `station-complexes.json` groups component stations when the source or
  authority layer identifies a complex such as Berlin Hbf or Atocha.
- `station-enrichment.json` keeps display/search metadata, operators,
  networks, and prominence separate from routing data.
- `station-rail-anchors.json` records explicit snap points onto the railway
  layer; it never fabricates an anchor from the station coordinate.
- `station-quality.json` lists station identity conflicts, invalid QIDs,
  missing city attachments, non-mainline leakage, and missing rail anchors.

The important design change is evidence separation. A city can have many
external references, but promotion should be based on evidence with an explicit
`authority_role`, `trust_tier`, `evidence_kind`, and confidence.

## Quality Rules

The registry source contract enforces these rules:

- every active registry target needs a municipality or city identity source
- national authority sources must declare country coverage
- community station-city membership evidence cannot auto-promote membership
  without official or coordinate-containment corroboration
- official sources should be traceable to a declared source URL or a documented
  catalog entry

Runtime pipeline cleanup should consume the registry outputs in this order:

1. official municipality identity
2. official station identity
3. official or containment-backed station-city membership
4. linked-open-data enrichment
5. community observations
6. feed-local evidence

## Runtime Projections

The registry is canonical identity, not the browser hot path. Runtime exports
split it into layered projections:

- `cities.json` is the eager rail-city projection used by the planner graph.
- `service-places.manifest.json` is the lazy service-place projection. It is
  derived from service patterns and includes replacement-bus stops or
  service-only stops without promoting them into rail routing.
- `registry-places.manifest.json` is the lazy authority-place projection. It
  can include municipalities that are not train nodes and links records back to
  `cities.json` when a rail city exists.

This lets the frontend display or search more places without parsing every
municipality, bus stop, and railway city during initial route-planner startup.

## Cross-Feed Station And City Identity

Each national feed is clustered into stations and cities on its own, so the
same physical station (Zürich HB in the SBB and DB feeds, Basel SBB in SBB, DB
and SNCF, Strasbourg in SNCF and DB, Innsbruck in ÖBB and DB) appears once
per feed under different ids. Left alone, that splits one place into
duplicates, leaves national graphs unconnected, and produces foreign "ghost"
cities (a foreign feed's view of a city, tagged with the feed's country).

The aggregate stage therefore runs a dedicated identity pass
(`pipeline/station_identity.rs`, `pipeline/city_identity.rs`) right after the
per-feed cities are merged and before registry overlay and the geometric
country pass.

### Station matching rules

A pair of feed stations is merged on the first rule that accepts it. Distance
alone never merges.

| Rank | Rule (`evidence kind`) | Accepts when | Notes |
| --- | --- | --- | --- |
| 0 | `same_station_id` | the id is identical in several feeds (`station-uic-<code>`) | exact-id evidence, recorded in provenance |
| 1 | `uic` | same normalized 7-digit UIC | see extraction below; <= 3 km apart |
| 2 | `wikidata_qid` | same station QID (station field, or registry `wikidata_station` by station id) | <= 3 km apart |
| 3 | `name_and_distance` | strongly matching names AND <= 300 m | names compared as normalized token sets |
| 4 | `close_compatible_name` | <= 80 m AND compatible names | compatible = subset / Jaccard >= 0.5, or a side has no distinguishing word |

Guards applied to every rule:

- stations from the same feed are never merged with each other: a merge is
  rejected when the two clusters already share a feed (this is what keeps
  "Basel SBB" and "Basel Bad Bf" apart even when a chain of weak matches
  connects them);
- different UIC codes or different QIDs mean different stations, whatever the
  names and distance say (`conflicting_uic`, `conflicting_qid`);
- the same UIC/QID more than 3 km apart is a data error, not a match
  (`uic_far_apart`, `qid_far_apart`);
- two 8-digit UICs with the same body but different check digits are recorded
  (`uic_check_digit_mismatch`), not merged;
- distance-based matches must be unique in both directions (one candidate per
  other feed); otherwise `ambiguous_candidates` is recorded and nothing is
  merged.

Ambiguities are written to the report, never guessed.

Name comparison (`station_name_core`): lowercase, transliterated
(`ü/ue`, `ß/ss`, ...), then operator words (`SBB`, `CFF`, `FFS`, `DB`, `SNCF`,
...) and generic words (`Bahnhof`, `Gare`, `Station`, articles, platform words)
are dropped. Abbreviations are expanded: `St`/`Sankt`/`Sint`/`Sainte` become
`saint`; `Hbf`/`Hauptbahnhof`/`Centraal`/`Centrale`/`Zentral` become `main`.
A small multilingual place table folds `Bruxelles/Brussel`, `Genève/Genf`,
`Basel/Bâle`, `Köln/Cologne`, `Wien/Vienna`, `Praha/Prague`, ... and
`Midi/Zuid`, `Nord/Noord`, ... together. A strong name match is equal token
sets, a subset whose extra word is only `main`/`city`/`centre`, or Jaccard >=
0.67.

UIC extraction (`extract_uic_candidates`) inspects every digit run of the raw
feed id (`stop_id`, `parent_station`/station key, the station's `uic_code`,
and the `station-uic-` id suffix), strips zero padding, and keeps runs of 7
digits, or 8 digits (the 8th is the check digit, kept for the mismatch guard),
whose first two digits are a known UIC country prefix. Conventions handled:

| Feed style | Raw id example | Extracted |
| --- | --- | --- |
| SBB / opentransportdata | `8503000`, `8503000:0:7`, `Parent8503000` | `8503000` (platform suffix ignored) |
| SNCF / Eurostar | `StopArea:OCE87686006`, `StopPoint:OCETGV INOUI-87686006` | `8768600` (check digit 6) |
| zero-padded exports | `008503000` | `8503000` |
| IFOPT (DELFI, ÖBB, many others) | `de:08111:6115`, `at:49:1234:0:1` | nothing: no UIC in the id |

`stop_code` and `platform_code` are not read by the per-feed builder today
(only `stop_id` and `parent_station` reach the aggregate), so feeds that carry
the UIC only in `stop_code` fall back to the name+distance rules. Extending
the GTFS stop reader to forward `stop_code` is tracked as an open item.

### Canonical stations, remap and provenance

Each cluster gets one canonical station id (prefers a `station-uic-` id, then
a QID-carrying member, then the member seen in most feeds, then the lowest
id). The result is an id remap table (`StationIdRemap`) applied centrally in
the aggregate stage:

- stations are merged under the canonical id; other feeds' names become
  aliases and every feed's `source_refs` are kept (provenance);
- `City.station_ids`, `station-mappings.json` and the `station_id` of every
  service-pattern stop follow the remap;
- edges are city-level (`from_city_id`/`to_city_id`), so they follow the city
  remap that station unification feeds (below). Edge and service-pattern
  derivation itself is untouched; anything derived later composes by
  resolving ids through the same two remap tables.

`quality/station-identity.json` (and the `station_identity_*` counters in
`summary.json`) lists every merged cluster with its members, per-feed raw ids
and the evidence that merged them, plus all recorded ambiguities.

### City identity

After station unification a city is the cluster of canonical stations:

- feed-level cities that hold the same canonical station are one city;
- cities with the same Wikidata QID are one city;
- name + distance duplicates are still merged by the existing aggregate
  remap (`build_aggregate_city_id_remap`, same normalized name within 20 km).

Safety: a link between cities more than 25 km apart is skipped and reported
(a UIC/QID error must not weld two towns). The surviving city of any group is
the one whose country agrees with the country polygon at its coordinate
(`CountryIndex`); a foreign feed's ghost view of a city therefore collapses
into the authoritative city when both exist, and only then do the usual
registry and rank tie-breakers apply. The country itself still comes from
geometry (`country_authority.rs`), which runs after this pass.

Every vanished city id is rebound into the shared `city_id_remap` and passed
to `build_city_id_redirects` as a cross-feed merge, so `city-id-redirects.json`
keeps shared links alive even when no previous release is supplied.

### Cross-border connectivity report and gate

`quality/cross-border-connectivity.json` (also embedded in the quality
report) counts edges per country pair, the distinct city pairs behind them,
whether the pair is connected directly and whether the two countries share a
connected component of the edge graph (possibly through a third country). It
also reports the cross-border share of all edges.

The gate `cross_border_expected_corridor_zero_edge_count_zero` counts
expected corridors that have zero edges while both countries are present in
the dataset. The built-in expected list is FR-ES, FR-CH, FR-DE, FR-BE, FR-IT,
DE-AT, DE-CH, DE-NL, DE-DK, AT-IT, CH-IT, NO-SE, SE-DK. Targets add corridors
with `expected_cross_border_corridors` and choose the severity with
`cross_border_corridor_gate = "warn" | "fail" | "off"` (default `warn`). In
`fail` mode the gate is also a customer-facing hard gate. A corridor whose
country is absent from the build is reported as `skipped_country_absent`, so
small targets do not fail on corridors they cannot contain.

### Foreign-feed leakage and the service-graph audit

A feed often runs services beyond its own country (DELFI to Kraków, SBB to
Bad Säckingen, ÖBB through South Tyrol). Its home country comes from
`FEED_HOME_COUNTRY_CODES` (`route_geometry.rs`, checked against the manifest
by a test). Because city countries come from geometry, such hops are seen in
their real country, and the aggregate (`aggregate_reject.rs`) decides:

- a hop of a feed foreign to both endpoint countries is **leakage** and is
  rejected only when feeds of the endpoint countries serve *both endpoint
  cities* (`FeedCityCoverage`): those feeds are authoritative there;
- otherwise the foreign feed is the only evidence and the hop is **kept**: a
  country without a domestic feed in the build (PL, CZ, IT, GB, ... for
  `europe-validated`; Eurostar to London is only in the Dutch feed), or a stop
  the domestic feed does not serve (a station only foreign trains call at, or
  one the domestic feed maps to another city). A city is served by a feed when
  an edge of that feed touching it is a domestic hop or the feed's own border
  hop, so the coverage is the same before and after leakage is removed.

Edge durations keep the fastest hop of all merged feeds and station pairs.
When that is physically impossible between the two city points (two suburban
stations at a common border, a bogus stop time), the edge is repaired to the
fastest plausible hop of the service patterns before
`reject_impossible_edge_speeds` would drop it. In the national edge builder, a
run of impossible stop times (Entur's SJ night train: Örnsköldsvik 01:02,
Nordmaling 01:03, Umeå 01:04) is interpolated by distance when a later stop of
the trip makes the whole span plausible; an interpolated duration never
replaces an observed one.

When the aggregate quarantines a pseudo-city ("Halte de Fontanil - Lycée de
Drap"), the edges of every rail service through it are joined into one edge
between the kept cities on either side (Drap - Peillon), with the fastest
observed service time and the concatenated geometry, instead of cutting the
line.

`quality/service-graph-audit.json` checks every rail service pattern against
the graph, one record per pattern and consecutive city link (the hop the edge
builder turns into an edge): a missing edge is
`rail_adjacent_stop_edge_missing`; a link deferred to the domestic feed by
the leakage rule, or bridging stops without a city, only needs to be
reachable (`rail_service_pair_unreachable`). Later stop pairs are not
checked: they are reachable whenever every link is. The gate
`service_graph_audit_issue_count_zero` counts distinct
`(issue_kind, from_city_id, to_city_id)`, not records.

## Why This Prevents Toulouse-Class Bugs

The Toulouse failure happened because a Wikidata alias was allowed to bridge a
Spanish station cluster to the French `Q7880` entity.

With the registry contract:

- Wikidata aliases are enrichment evidence, not municipality identity
- the match must pass geography and country constraints
- the canonical coordinate comes from the authority layer
- station-like singleton cities can be demoted only when a stronger
  authoritative parent exists

This turns city cleanup from a set of ad hoc fixes into a typed source-policy
problem.

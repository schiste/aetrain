//! Cross-feed station identity.
//!
//! Every national feed is clustered into stations on its own, so the same
//! physical station (Zürich HB in the SBB and DB feeds, Basel SBB in SBB, DB
//! and SNCF, ...) shows up once per feed under different ids. This module
//! decides which feed stations are one canonical station, using explicit,
//! ranked evidence, and emits an id remap table that the aggregate stage
//! applies centrally (stations, station mappings, city membership, service
//! pattern stops).
//!
//! Evidence ranking (strongest first; a pair is merged on the first rule that
//! accepts it):
//!
//! 1. `uic`: same normalized 7-digit UIC code (see [`extract_uic_candidates`]).
//! 2. `wikidata_qid`: same Wikidata station QID.
//! 3. `name_and_distance`: strongly matching names (or a dual-place name
//!    "A - B" whose part A strongly matches) AND distance <= 300 m.
//! 4. `settlement_name`: both names start with the same Wikidata settlement
//!    (under any of its names, so exonyms match: "Trèves" / "Trier Hbf") and
//!    say nothing else beyond a main-station marker, AND distance <= 300 m.
//! 5. `close_compatible_name`: distance <= 80 m AND compatible names.
//!
//! Distance alone never merges. Guards shared by every rule:
//!
//! * the two stations must come from disjoint feed sets, so a feed's own
//!   clustering is never undone and a cluster never holds two distinct
//!   stations of one feed (this is what keeps "Basel SBB" and "Basel Bad Bf"
//!   apart even when a chain of weak matches connects them);
//! * stations with different UIC codes or different QIDs are different
//!   stations, whatever their names and distance say;
//! * UIC/QID agreement across more than 3 km is a data error, not a match;
//! * distance-based matches must be unique in each direction (one candidate
//!   per other feed); otherwise the pair is recorded as an ambiguity and
//!   nothing is merged. Candidates of one feed that carry the same name are
//!   that feed's duplicate listing of one station, not an ambiguity: the best
//!   of them is taken.

use std::collections::{BTreeMap, BTreeSet};

use aetrain_domain::{GeoPoint, SourceRef, Station, StationId};
use serde::{Deserialize, Serialize};

use super::{geo_distance_meters, infer_country_code_from_uic_code, normalize_name};

/// Same-UIC / same-QID pairs further apart than this are data errors.
pub(super) const STATION_IDENTITY_ID_EVIDENCE_MAX_DISTANCE_METERS: f64 = 3_000.0;
/// Strongly matching names merge within this distance.
pub(super) const STATION_IDENTITY_NAME_MAX_DISTANCE_METERS: f64 = 300.0;
/// Compatible (weaker) names merge only within this distance.
pub(super) const STATION_IDENTITY_CLOSE_MAX_DISTANCE_METERS: f64 = 80.0;

/// Old station id -> canonical station id. Only non-identity entries are kept.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct StationIdRemap(BTreeMap<StationId, StationId>);

impl StationIdRemap {
    pub(super) fn resolve(&self, station_id: &StationId) -> StationId {
        self.0
            .get(station_id)
            .cloned()
            .unwrap_or_else(|| station_id.clone())
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationIdentityEvidence {
    /// `same_station_id`, `uic`, `wikidata_qid`, `name_and_distance`,
    /// `settlement_name` or `close_compatible_name`.
    pub kind: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationIdentityMember {
    pub station_id: String,
    pub feeds: Vec<String>,
    pub display_name: String,
    pub lat_e5: i32,
    pub lon_e5: i32,
    pub source_refs: Vec<SourceRef>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalStationProvenance {
    pub canonical_station_id: String,
    pub display_name: String,
    pub members: Vec<StationIdentityMember>,
    pub evidence: Vec<StationIdentityEvidence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationIdentityAmbiguity {
    /// `ambiguous_candidates`, `would_merge_same_feed_stations`,
    /// `conflicting_uic`, `conflicting_qid`, `uic_check_digit_mismatch`,
    /// `uic_far_apart` or `qid_far_apart`.
    pub kind: String,
    pub station_ids: Vec<String>,
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationIdentityStats {
    pub input_station_count: u64,
    pub unique_station_id_count: u64,
    pub canonical_station_count: u64,
    pub merged_cluster_count: u64,
    pub remapped_station_id_count: u64,
    pub merged_same_station_id_count: u64,
    pub merged_by_uic_count: u64,
    pub merged_by_wikidata_qid_count: u64,
    pub merged_by_name_and_distance_count: u64,
    #[serde(default)]
    pub merged_by_settlement_name_count: u64,
    pub merged_by_close_compatible_name_count: u64,
    pub ambiguity_count: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationIdentityReport {
    pub schema_version: u16,
    pub stats: StationIdentityStats,
    /// Only clusters that unify more than one distinct feed station.
    pub canonical_stations: Vec<CanonicalStationProvenance>,
    pub ambiguities: Vec<StationIdentityAmbiguity>,
}

pub(super) struct StationIdentityOutcome {
    pub(super) remap: StationIdRemap,
    pub(super) report: StationIdentityReport,
}

/// Normalized UIC reference found in a GTFS id.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct UicKey {
    /// Country prefix + 5 digit station number.
    pub(super) body: String,
    /// The 8-digit form when the source carried the check digit.
    pub(super) with_check_digit: Option<String>,
}

/// Extracts UIC references from a raw feed id (`stop_id`, `parent_station`,
/// `stop_code`, station key).
///
/// Handled shapes (all seen as UIC carriers in public feeds):
///
/// * bare `8503000` (7 digits, SBB/ÖBB style) and `85030007` (8 digits with
///   check digit, SNCF/Eurostar style);
/// * wrapped: `StopArea:OCE87686006`, `StopPoint:OCETGV INOUI-87686006`,
///   `Parent8503000`, `uic:8503000`;
/// * platform-qualified: `8503000:0:7`, `8503000P`, `8503000_1` (the platform
///   part is ignored: only digit runs are inspected);
/// * zero-padded: `008503000`, `0085030007`.
///
/// A digit run counts only when, after stripping zero padding, it has 7 or 8
/// digits and starts with a UIC country prefix we know. IFOPT ids such as
/// `de:08111:6115` or `at:49:1234:0:1` carry no UIC and yield nothing.
pub(super) fn extract_uic_candidates(raw: &str) -> Vec<UicKey> {
    let mut keys = BTreeSet::new();
    let mut run = String::new();
    let mut flush = |run: &mut String| {
        if run.is_empty() {
            return;
        }
        let mut digits = run.as_str();
        while digits.starts_with('0') {
            digits = &digits[1..];
        }
        let key = match digits.len() {
            7 => Some(UicKey {
                body: digits.to_string(),
                with_check_digit: None,
            }),
            8 => Some(UicKey {
                body: digits[..7].to_string(),
                with_check_digit: Some(digits.to_string()),
            }),
            _ => None,
        };
        if let Some(key) = key
            && infer_country_code_from_uic_code(&key.body).is_some()
        {
            keys.insert(key);
        }
        run.clear();
    };
    for ch in raw.chars() {
        if ch.is_ascii_digit() {
            run.push(ch);
        } else {
            flush(&mut run);
        }
    }
    flush(&mut run);
    keys.into_iter().collect()
}

fn station_uic_keys(station: &Station) -> Vec<UicKey> {
    let mut keys = BTreeSet::new();
    if let Some(uic) = station.uic_code.as_deref() {
        keys.extend(extract_uic_candidates(uic));
    }
    if let Some(suffix) = station.station_id.as_str().strip_prefix("station-uic-") {
        keys.extend(extract_uic_candidates(suffix));
    }
    for source_ref in &station.source_refs {
        keys.extend(extract_uic_candidates(&source_ref.raw_id));
    }
    keys.into_iter().collect()
}

// --- name matching -------------------------------------------------------

const GENERIC_TOKENS: &[&str] = &[
    "bahnhof",
    "bahnhst",
    "bhf",
    "bf",
    "gare",
    "stazione",
    "estacion",
    "estacio",
    "station",
    "stn",
    "stop",
    "halt",
    "haltestelle",
    "railway",
    "rail",
    "train",
    "bahn",
    "de",
    "du",
    "des",
    "la",
    "le",
    "les",
    "l",
    "d",
    "di",
    "am",
    "im",
    "an",
    "der",
    "die",
    "das",
    "von",
    "van",
    "den",
    "het",
    "gleis",
    "platform",
    "quai",
    "voie",
    "track",
    "perron",
    "binario",
    "nr",
];

const OPERATOR_TOKENS: &[&str] = &[
    "sbb", "cff", "ffs", "db", "obb", "oebb", "sncf", "sncb", "nmbs", "ns", "fs", "renfe", "sj",
    "dsb", "vy", "cd", "pkp", "mav", "zssk",
];

/// Tokens that mark the main station of a place; kept in the core so that
/// "Zürich HB" and "Zürich Flughafen" stay different.
const MAIN_STATION_TOKENS: &[&str] = &[
    "hbf",
    "hb",
    "hauptbahnhof",
    "hauptbf",
    "centraal",
    "central",
    "centrale",
    "zentral",
    "zentralbahnhof",
];

/// Extra tokens allowed on one side of a "strong" name match.
const DESCRIPTOR_TOKENS: &[&str] = &["main", "city", "ville", "centre", "center"];
/// The main station's own bus forecourt: DELFI names Bünde's station
/// "Bünde, Bahnhof/ZOB". Only the settlement rule reads it.
const MAIN_STATION_FORECOURT_TOKENS: &[&str] = &["zob"];

fn canonical_token(token: &str) -> Option<String> {
    let mut token = token.to_string();
    for (digraph, replacement) in [("ue", "u"), ("ae", "a"), ("oe", "o")] {
        if token.len() > 3 {
            token = token.replace(digraph, replacement);
        }
    }
    let token = token.as_str();
    if OPERATOR_TOKENS.contains(&token) || GENERIC_TOKENS.contains(&token) {
        return None;
    }
    if token.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    if MAIN_STATION_TOKENS.contains(&token) {
        return Some("main".to_string());
    }
    let mapped = match token {
        "st" | "sankt" | "sint" | "sainte" | "ste" => "saint",
        "bruxelles" | "brussel" | "brussels" => "brussels",
        "midi" | "zuid" | "sud" | "su" | "south" => "south",
        "nord" | "noord" | "north" => "north",
        "est" | "ost" | "oost" | "east" => "east",
        "ouest" | "west" => "west",
        "antwerpen" | "anvers" | "antwerp" => "antwerp",
        "geneve" | "geneva" | "genf" | "ginevra" => "geneva",
        "bale" | "basilea" => "basel",
        "koln" | "cologne" | "colonia" => "cologne",
        "wien" | "vienna" | "vienne" => "vienna",
        "munchen" | "munich" | "monaco" => "munich",
        "luzern" | "lucerne" | "lucerna" => "lucerne",
        "liege" | "luik" => "liege",
        "roma" | "rome" => "rome",
        "milano" | "milan" => "milan",
        "torino" | "turin" => "turin",
        "venezia" | "venice" | "venise" => "venice",
        "praha" | "prague" | "prag" => "prague",
        "zurich" | "zuerich" | "zurigo" => "zurich",
        "lyon" | "lione" => "lyon",
        "strasbourg" | "strassburg" | "strasburgo" => "strasbourg",
        "gand" | "gent" | "ghent" => "ghent",
        "bruges" | "brugge" => "bruges",
        other => other,
    };
    Some(mapped.to_string())
}

/// Comparable token set of a station name: transliterated, lowercase,
/// abbreviation-expanded, with operator and generic words removed.
pub(super) fn station_name_core(name: &str) -> BTreeSet<String> {
    normalize_name(name)
        .split_whitespace()
        .filter_map(canonical_token)
        .collect()
}

/// Aligns the two token sets of an abbreviated and a spelled-out name of the
/// same station, as feeds write them across borders: DELFI "Kirchberg in
/// Tirol" / ÖBB "Kirchberg i. T. Bahnhof", "Hopfgarten im Brixental" /
/// "Hopfgarten i. Br.", "Pörtschach am Wörther See" / "Pörtschach/Wörthersee".
///
/// - a compound on one side replaces the two tokens it is made of on the
///   other side ("worther" + "see" -> "worthersee");
/// - a one- or two-letter token that is the prefix of a longer token on the
///   other side is expanded to it ("t" -> "tirol", "br" -> "brixental");
/// - a remaining single letter carries no identity ("i." for in/im) and is
///   dropped.
fn reconcile_abbreviations(
    left: &BTreeSet<String>,
    right: &BTreeSet<String>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    fn join_compounds(target: &mut BTreeSet<String>, other: &BTreeSet<String>) {
        for compound in other {
            if target.contains(compound) {
                continue;
            }
            let parts = target
                .iter()
                .flat_map(|first| target.iter().map(move |second| (first, second)))
                .find(|(first, second)| {
                    first != second
                        && compound.len() == first.len() + second.len()
                        && compound.starts_with(first.as_str())
                        && compound.ends_with(second.as_str())
                })
                .map(|(first, second)| (first.clone(), second.clone()));
            if let Some((first, second)) = parts {
                target.remove(&first);
                target.remove(&second);
                target.insert(compound.clone());
            }
        }
    }
    fn expand_initials(target: &mut BTreeSet<String>, other: &BTreeSet<String>) {
        let short = target
            .iter()
            .filter(|token| token.chars().count() <= 2 && !other.contains(*token))
            .cloned()
            .collect::<Vec<_>>();
        for token in short {
            let expansions = other
                .iter()
                .filter(|candidate| {
                    candidate.len() > token.len()
                        && candidate.starts_with(token.as_str())
                        && !target.contains(*candidate)
                })
                .cloned()
                .collect::<Vec<_>>();
            target.remove(&token);
            if let [expansion] = expansions.as_slice() {
                target.insert(expansion.clone());
            } else if token.chars().count() > 1 {
                target.insert(token);
            }
        }
    }
    let (mut left, mut right) = (left.clone(), right.clone());
    join_compounds(&mut left, &right);
    join_compounds(&mut right, &left);
    expand_initials(&mut left, &right);
    expand_initials(&mut right, &left);
    (left, right)
}

fn names_strongly_match(left: &BTreeSet<String>, right: &BTreeSet<String>) -> bool {
    if left.is_empty() || right.is_empty() {
        return false;
    }
    let (left, right) = &reconcile_abbreviations(left, right);
    if left.is_empty() || right.is_empty() {
        return false;
    }
    if left == right {
        return true;
    }
    let (small, large) = if left.len() <= right.len() {
        (left, right)
    } else {
        (right, left)
    };
    if small.is_subset(large)
        && large
            .difference(small)
            .all(|token| DESCRIPTOR_TOKENS.contains(&token.as_str()) || token == "main")
    {
        return true;
    }
    let shared = left.intersection(right).count() as f64;
    let union = left.union(right).count() as f64;
    shared / union >= 0.67
}

fn names_compatible(left: &BTreeSet<String>, right: &BTreeSet<String>) -> bool {
    if left.is_empty() || right.is_empty() {
        // One side is only a generic word ("Bahnhof", "Gare"): no evidence
        // against, and the distance bound does the rest.
        return true;
    }
    let (left, right) = &reconcile_abbreviations(left, right);
    let (small, large) = if left.len() <= right.len() {
        (left, right)
    } else {
        (right, left)
    };
    if small.is_subset(large) {
        return true;
    }
    let shared = left.intersection(right).count() as f64;
    let union = left.union(right).count() as f64;
    shared / union >= 0.5
}

/// Cores of the parts of a dual-place station name written "A - B" (SNCF:
/// "Chambéry - Challes-les-Eaux", "Landaul - Mendon"). Only the spaced
/// hyphen separates places; "Trier-Zewen" is one place.
fn dual_name_part_cores(name: &str) -> Vec<BTreeSet<String>> {
    if !name.contains(" - ") {
        return Vec::new();
    }
    name.split(" - ")
        .map(station_name_core)
        .filter(|core| !core.is_empty())
        .collect()
}

// --- settlement names ----------------------------------------------------

/// A Wikidata settlement must lie this close to a station to name it.
const SETTLEMENT_MATCH_MAX_DISTANCE_METERS: f64 = 15_000.0;
/// Two feeds' main station of one settlement are one station up to this far
/// apart: feeds place a station's point anywhere from the building to the
/// platform end (OVapi's "Voerde (Niederrhein)" is 555 m from DELFI's
/// "Voerde Bahnhof").
const SETTLEMENT_MAIN_STATION_MAX_DISTANCE_METERS: f64 = 1_000.0;

/// Wikidata settlement names (labels in every language, native names,
/// aliases), normalized, for recognising the same place under an exonym:
/// SNCF "Trèves" / DELFI "Trier, Hauptbahnhof", SNCF "Francfort sur le Main" /
/// DELFI "Frankfurt (Main) Hauptbahnhof", SNCB "Vilvorde" / DELFI "Vilvoorde".
#[derive(Clone, Debug, Default)]
pub(super) struct SettlementNameIndex {
    /// normalized name -> (entity index, location, population)
    by_name: std::collections::HashMap<String, Vec<(usize, GeoPoint, u64)>>,
}

/// The settlement a station name starts with, and what the name says beyond it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SettlementMatch {
    pub(super) entity: usize,
    pub(super) population: u64,
    /// Station-name core of the words after the settlement name.
    pub(super) residual: BTreeSet<String>,
}

impl SettlementNameIndex {
    pub(super) fn from_snapshot(snapshot: &crate::WikidataSnapshot) -> Self {
        let mut index = Self::default();
        for (entity_index, entity) in snapshot.entities.iter().enumerate() {
            let Ok(location) = GeoPoint::new(entity.lat, entity.lon) else {
                continue;
            };
            let population = entity.population.unwrap_or(0);
            let names = entity
                .all_names()
                .iter()
                .map(|name| normalize_name(name))
                .filter(|name| !name.is_empty())
                .collect::<BTreeSet<_>>();
            for name in names {
                index
                    .by_name
                    .entry(name)
                    .or_default()
                    .push((entity_index, location, population));
            }
        }
        index
    }

    #[cfg(test)]
    pub(super) fn insert(
        &mut self,
        name: &str,
        entity: usize,
        location: GeoPoint,
        population: u64,
    ) {
        self.by_name
            .entry(normalize_name(name))
            .or_default()
            .push((entity, location, population));
    }

    /// Longest leading run of words of `name` that is the name of a settlement
    /// near `location` (the most populous one if several share the name).
    pub(super) fn settlement_of(&self, name: &str, location: GeoPoint) -> Option<SettlementMatch> {
        let normalized = normalize_name(name);
        let tokens = normalized.split_whitespace().collect::<Vec<_>>();
        for prefix_len in (1..=tokens.len()).rev() {
            let Some(entries) = self.by_name.get(&tokens[..prefix_len].join(" ")) else {
                continue;
            };
            let best = entries
                .iter()
                .filter(|(_, point, _)| {
                    geo_distance_meters(location, *point) <= SETTLEMENT_MATCH_MAX_DISTANCE_METERS
                })
                .max_by(|left, right| left.2.cmp(&right.2).then_with(|| right.0.cmp(&left.0)));
            if let Some((entity, _, population)) = best {
                return Some(SettlementMatch {
                    entity: *entity,
                    population: *population,
                    residual: station_name_core(&tokens[prefix_len..].join(" ")),
                });
            }
        }
        None
    }
}

/// Below this offset a feed's placement is left to the name rules.
const MISPLACED_STATION_MIN_OFFSET_METERS: f64 = 10_000.0;
/// Twins farther away than this are other places of the same name.
const MISPLACED_STATION_MAX_OFFSET_METERS: f64 = 300_000.0;
/// All twins of a misplaced station must be one place.
const MISPLACED_TWIN_SPREAD_METERS: f64 = 1_000.0;

/// One feed's station as the misplacement check sees it.
pub(super) struct PlacedStation<'a> {
    pub(super) feed: &'a str,
    pub(super) station_id: &'a StationId,
    pub(super) name: &'a str,
    pub(super) location: GeoPoint,
}

/// A station a feed placed far from where it is, and the place its
/// same-named twin in other feeds gives it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct MisplacedStationRepair {
    pub(super) feed: String,
    pub(super) station_id: StationId,
    pub(super) twin_station_id: StationId,
    pub(super) to: GeoPoint,
    pub(super) offset_m: f64,
}

/// Station-name core without parenthesised qualifiers: DELFI's
/// "Westerhausen(Melle)" names the place OVapi calls "Westerhausen".
fn place_name_core(name: &str) -> BTreeSet<String> {
    station_name_core(&strip_parenthesised(name))
}

/// The name with its place-qualifying parentheses replaced by a space:
/// "Bünde (Westf)", "Voerde (Niederrhein)", "Clervaux (LU)",
/// "Westerhausen(Melle)". A parenthesis that describes the station itself
/// ("Mamer (Lycée)", "X (Nord)", "X (tief)") is kept: it names another stop.
fn strip_parenthesised(name: &str) -> String {
    let mut plain = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(open) = rest.find('(') {
        let Some(close) = rest[open..].find(')').map(|offset| open + offset) else {
            break;
        };
        plain.push_str(&rest[..open]);
        let content = &rest[open + 1..close];
        if is_place_qualifier(content) {
            plain.push(' ');
        } else {
            plain.push_str(&rest[open..=close]);
        }
        rest = &rest[close + 1..];
    }
    plain.push_str(rest);
    plain
}

/// Words that make a parenthesis describe a stop rather than its place.
const STOP_DESCRIBING_TOKENS: &[&str] = &[
    "lycee",
    "college",
    "ecole",
    "schule",
    "zentrum",
    "mitte",
    "flughafen",
    "airport",
    "aeroport",
    "luchthaven",
    "messe",
    "hafen",
    "port",
    "haven",
    "universitat",
    "uni",
    "campus",
    "stadion",
    "stade",
    "klinikum",
    "hopital",
    "ziekenhuis",
    "tief",
    "oben",
    "unten",
    "gleis",
    "voie",
    "spoor",
    "bus",
    "zob",
    "busbahnhof",
    "tram",
    "metro",
];

fn is_place_qualifier(content: &str) -> bool {
    let normalized = normalize_name(content);
    let tokens = normalized.split_whitespace().collect::<Vec<_>>();
    !tokens.is_empty()
        && tokens.len() <= 2
        && tokens.iter().all(|token| {
            !token.chars().any(|ch| ch.is_ascii_digit())
                && !STOP_DESCRIBING_TOKENS.contains(token)
                && !DESCRIPTOR_TOKENS.contains(token)
                && !matches!(
                    canonical_token(token).as_deref(),
                    Some("north" | "south" | "east" | "west" | "main")
                )
        })
}

/// Finds stations a feed placed 10–300 km away from the place every other
/// feed gives a station of the same name: OVapi puts "Westerhausen" (Melle)
/// in the Harz, SNCB puts "PASSAU HBF" one degree of latitude south. The
/// feed's own timetable is the evidence: every stop the station is served
/// next to is nearer the twin than the station, and far from the station.
/// A correctly placed station has its neighbours around it, so it never
/// qualifies; a station with a same-named place nearby (within 10 km) or
/// with twins that are several places is left alone.
pub(super) fn find_misplaced_feed_stations(
    stations: &[PlacedStation<'_>],
    neighbours: &BTreeMap<(String, StationId), Vec<GeoPoint>>,
) -> Vec<MisplacedStationRepair> {
    let cores = stations
        .iter()
        .map(|station| place_name_core(station.name))
        .collect::<Vec<_>>();
    let mut by_core = BTreeMap::<&BTreeSet<String>, Vec<usize>>::new();
    for (index, core) in cores.iter().enumerate() {
        if core.iter().any(|token| token != "main") {
            by_core.entry(core).or_default().push(index);
        }
    }
    let mut repairs = Vec::new();
    for (index, station) in stations.iter().enumerate() {
        let Some(adjacent) = neighbours
            .get(&(station.feed.to_string(), station.station_id.clone()))
            .filter(|adjacent| !adjacent.is_empty())
        else {
            continue;
        };
        let Some(same_named) = by_core.get(&cores[index]) else {
            continue;
        };
        let mut twins = same_named
            .iter()
            .map(|&other| &stations[other])
            .filter(|other| other.feed != station.feed)
            .map(|other| (other, geo_distance_meters(station.location, other.location)))
            .collect::<Vec<_>>();
        if twins
            .iter()
            .any(|(_, distance)| *distance < MISPLACED_STATION_MIN_OFFSET_METERS)
        {
            continue;
        }
        twins.retain(|(_, distance)| *distance <= MISPLACED_STATION_MAX_OFFSET_METERS);
        twins.sort_by(|left, right| {
            left.0
                .station_id
                .cmp(right.0.station_id)
                .then_with(|| left.0.feed.cmp(right.0.feed))
        });
        let Some(&(twin, offset_m)) = twins.first() else {
            continue;
        };
        if twins.iter().any(|(other, _)| {
            geo_distance_meters(twin.location, other.location) > MISPLACED_TWIN_SPREAD_METERS
        }) {
            continue;
        }
        let served_at_twin = adjacent.iter().all(|neighbour| {
            let from_station = geo_distance_meters(*neighbour, station.location);
            from_station > offset_m / 2.0
                && geo_distance_meters(*neighbour, twin.location) < from_station
        });
        if served_at_twin {
            repairs.push(MisplacedStationRepair {
                feed: station.feed.to_string(),
                station_id: station.station_id.clone(),
                twin_station_id: twin.station_id.clone(),
                to: twin.location,
                offset_m,
            });
        }
    }
    repairs
}

/// Words that may differ between two names of one station once the place
/// itself is identified: the main-station marker and descriptors.
pub(super) fn residual_is_main_station_only(residual: &BTreeSet<String>) -> bool {
    residual.iter().all(|token| {
        token == "main"
            || DESCRIPTOR_TOKENS.contains(&token.as_str())
            || MAIN_STATION_FORECOURT_TOKENS.contains(&token.as_str())
    })
}

fn settlements_match(left: &[SettlementMatch], right: &[SettlementMatch]) -> bool {
    left.iter().any(|left| {
        right.iter().any(|right| {
            left.entity == right.entity
                && (left.residual == right.residual
                    || (residual_is_main_station_only(&left.residual)
                        && residual_is_main_station_only(&right.residual)))
        })
    })
}

// --- clustering ----------------------------------------------------------

struct Node {
    station_id: StationId,
    feeds: BTreeSet<String>,
    display_name: String,
    name_cores: Vec<BTreeSet<String>>,
    /// Cores of the place parts of "A - B" names.
    part_cores: Vec<BTreeSet<String>>,
    /// Settlements the station's names start with.
    settlements: Vec<SettlementMatch>,
    location: GeoPoint,
    uic_keys: Vec<UicKey>,
    qid: Option<String>,
    members: Vec<StationIdentityMember>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rule {
    Uic,
    Qid,
    NameAndDistance,
    SettlementName,
    CloseCompatibleName,
}

impl Rule {
    fn kind(self) -> &'static str {
        match self {
            Rule::Uic => "uic",
            Rule::Qid => "wikidata_qid",
            Rule::NameAndDistance => "name_and_distance",
            Rule::SettlementName => "settlement_name",
            Rule::CloseCompatibleName => "close_compatible_name",
        }
    }
}

struct Union {
    parent: Vec<usize>,
    feeds: Vec<BTreeSet<String>>,
}

impl Union {
    fn find(&mut self, node: usize) -> usize {
        let mut root = node;
        while self.parent[root] != root {
            root = self.parent[root];
        }
        let mut current = node;
        while self.parent[current] != root {
            let next = self.parent[current];
            self.parent[current] = root;
            current = next;
        }
        root
    }
}

/// Decides cross-feed station identity.
///
/// `feed_stations` lists `(feed id, station)` for every station of every
/// input feed; `external_qids` carries registry-sourced station QIDs by
/// station id (a QID on the station itself wins).
pub(super) fn unify_stations(
    feed_stations: &[(&str, &Station)],
    external_qids: &BTreeMap<StationId, String>,
    settlements: Option<&SettlementNameIndex>,
) -> StationIdentityOutcome {
    let mut stats = StationIdentityStats {
        input_station_count: feed_stations.len() as u64,
        ..StationIdentityStats::default()
    };
    let mut ambiguities = Vec::<StationIdentityAmbiguity>::new();

    // 1. One node per station id (the aggregate already merges by id).
    let mut order = BTreeMap::<StationId, usize>::new();
    let mut nodes = Vec::<Node>::new();
    for (feed, station) in feed_stations {
        let index = *order.entry(station.station_id.clone()).or_insert_with(|| {
            nodes.push(Node {
                station_id: station.station_id.clone(),
                feeds: BTreeSet::new(),
                display_name: station.display_name.clone(),
                name_cores: Vec::new(),
                part_cores: Vec::new(),
                settlements: Vec::new(),
                location: station.location,
                uic_keys: Vec::new(),
                qid: None,
                members: Vec::new(),
            });
            nodes.len() - 1
        });
        let node = &mut nodes[index];
        node.feeds.insert((*feed).to_string());
        if station.display_name.len() > node.display_name.len() {
            node.display_name = station.display_name.clone();
        }
        for name in std::iter::once(&station.display_name).chain(station.aliases.iter()) {
            let core = station_name_core(name);
            if !core.is_empty() && !node.name_cores.contains(&core) {
                node.name_cores.push(core);
            }
            for core in dual_name_part_cores(name) {
                if !node.part_cores.contains(&core) {
                    node.part_cores.push(core);
                }
            }
            // "Bünde (Westf)", "Voerde (Niederrhein)": the parenthesis
            // qualifies the place, it does not name another station.
            let unqualified = strip_parenthesised(name);
            for candidate in [name.as_str(), unqualified.as_str()] {
                if let Some(found) =
                    settlements.and_then(|index| index.settlement_of(candidate, station.location))
                    && !node.settlements.contains(&found)
                {
                    node.settlements.push(found);
                }
            }
        }
        for key in station_uic_keys(station) {
            if !node.uic_keys.contains(&key) {
                node.uic_keys.push(key);
            }
        }
        if node.qid.is_none() {
            node.qid = station
                .wikidata_qid
                .clone()
                .or_else(|| external_qids.get(&station.station_id).cloned());
        }
        node.members.push(StationIdentityMember {
            station_id: station.station_id.to_string(),
            feeds: vec![(*feed).to_string()],
            display_name: station.display_name.clone(),
            lat_e5: (station.location.lat() * 1e5).round() as i32,
            lon_e5: (station.location.lon() * 1e5).round() as i32,
            source_refs: station.source_refs.clone(),
        });
    }
    stats.unique_station_id_count = nodes.len() as u64;
    let mut cluster_evidence = BTreeMap::<usize, Vec<StationIdentityEvidence>>::new();
    let mut union = Union {
        parent: (0..nodes.len()).collect(),
        feeds: nodes.iter().map(|node| node.feeds.clone()).collect(),
    };

    // Same station id from several feeds is exact-id evidence already.
    for (index, node) in nodes.iter().enumerate() {
        if node.feeds.len() > 1 {
            stats.merged_same_station_id_count += 1;
            cluster_evidence
                .entry(index)
                .or_default()
                .push(StationIdentityEvidence {
                    kind: "same_station_id".to_string(),
                    detail: format!(
                        "{} present in feeds {}",
                        node.station_id,
                        node.feeds.iter().cloned().collect::<Vec<_>>().join(", ")
                    ),
                });
        }
    }

    // 2. Candidate pairs per rule.
    let mut candidates = Vec::<(Rule, usize, usize, String)>::new();

    let mut by_uic = BTreeMap::<&str, Vec<usize>>::new();
    let mut by_qid = BTreeMap::<&str, Vec<usize>>::new();
    for (index, node) in nodes.iter().enumerate() {
        for key in &node.uic_keys {
            by_uic.entry(key.body.as_str()).or_default().push(index);
        }
        if let Some(qid) = node.qid.as_deref() {
            by_qid.entry(qid).or_default().push(index);
        }
    }
    for (body, group) in &by_uic {
        for (offset, &left) in group.iter().enumerate() {
            for &right in &group[offset + 1..] {
                candidates.push((Rule::Uic, left, right, format!("uic {body}")));
            }
        }
    }
    for (qid, group) in &by_qid {
        for (offset, &left) in group.iter().enumerate() {
            for &right in &group[offset + 1..] {
                candidates.push((Rule::Qid, left, right, format!("qid {qid}")));
            }
        }
    }

    // Spatial candidates for the name rules: coarse grid, 3x3 neighbourhood.
    let cell = |point: GeoPoint| {
        (
            (point.lat() / 0.004).floor() as i64,
            (point.lon() / 0.006).floor() as i64,
        )
    };
    let mut grid = BTreeMap::<(i64, i64), Vec<usize>>::new();
    for (index, node) in nodes.iter().enumerate() {
        grid.entry(cell(node.location)).or_default().push(index);
    }
    let mut spatial = Vec::<(Rule, usize, usize, String)>::new();
    for (index, node) in nodes.iter().enumerate() {
        let (cell_lat, cell_lon) = cell(node.location);
        for d_lat in -1..=1 {
            for d_lon in -1..=1 {
                let Some(neighbours) = grid.get(&(cell_lat + d_lat, cell_lon + d_lon)) else {
                    continue;
                };
                for &other in neighbours {
                    if other <= index || !nodes[other].feeds.is_disjoint(&node.feeds) {
                        continue;
                    }
                    let distance = geo_distance_meters(node.location, nodes[other].location);
                    if distance > STATION_IDENTITY_NAME_MAX_DISTANCE_METERS {
                        continue;
                    }
                    let rule = best_name_rule(node, &nodes[other], distance);
                    if let Some(rule) = rule {
                        spatial.push((
                            rule,
                            index,
                            other,
                            format!(
                                "{:?} ~ {:?} at {} m",
                                node.display_name,
                                nodes[other].display_name,
                                distance.round() as u32
                            ),
                        ));
                    }
                }
            }
        }
    }

    // Main stations of one settlement beyond the name radius: "X" in one
    // feed and "X Bahnhof" in another, where X names the same Wikidata
    // settlement and nothing else is said about the station.
    let mut main_station_of = BTreeMap::<usize, BTreeSet<usize>>::new();
    for (index, node) in nodes.iter().enumerate() {
        for settlement in &node.settlements {
            if residual_is_main_station_only(&settlement.residual) {
                main_station_of
                    .entry(settlement.entity)
                    .or_default()
                    .insert(index);
            }
        }
    }
    let spatial_pairs = spatial
        .iter()
        .map(|(_, left, right, _)| ((*left).min(*right), (*left).max(*right)))
        .collect::<BTreeSet<_>>();
    for members in main_station_of.values() {
        let members = members.iter().copied().collect::<Vec<_>>();
        for (offset, &left) in members.iter().enumerate() {
            for &right in &members[offset + 1..] {
                if !nodes[left].feeds.is_disjoint(&nodes[right].feeds)
                    || spatial_pairs.contains(&(left, right))
                {
                    continue;
                }
                let distance = geo_distance_meters(nodes[left].location, nodes[right].location);
                if distance <= STATION_IDENTITY_NAME_MAX_DISTANCE_METERS
                    || distance > SETTLEMENT_MAIN_STATION_MAX_DISTANCE_METERS
                {
                    continue;
                }
                spatial.push((
                    Rule::SettlementName,
                    left,
                    right,
                    format!(
                        "{:?} ~ {:?}: main station of one settlement at {} m",
                        nodes[left].display_name,
                        nodes[right].display_name,
                        distance.round() as u32
                    ),
                ));
            }
        }
    }

    // Distance-based matches must be unique per (node, other feed) both ways.
    let mut partner_count = BTreeMap::<(usize, String), BTreeSet<usize>>::new();
    for (_, left, right, _) in &spatial {
        for feed in &nodes[*right].feeds {
            partner_count
                .entry((*left, feed.clone()))
                .or_default()
                .insert(*right);
        }
        for feed in &nodes[*left].feeds {
            partner_count
                .entry((*right, feed.clone()))
                .or_default()
                .insert(*left);
        }
    }
    // Several candidates in one other feed are not ambiguous when that feed
    // simply lists the same station more than once under one name (DELFI's
    // "Landau, Hauptbahnhof" as de:07313:8304 and de:07313:8304_G, or four
    // "München Hbf" stop places): they are the same station to the matching
    // node, so it takes the best of them (strongest rule, then nearest) and
    // leaves the others to that feed's own clustering.
    let pair_rule = spatial
        .iter()
        .map(|(rule, left, right, _)| ((*left.min(right), *left.max(right)), *rule))
        .collect::<BTreeMap<_, _>>();
    let mut suppressed_pairs = BTreeSet::<(usize, usize)>::new();
    let mut ambiguous_nodes = BTreeSet::<usize>::new();
    for ((node, _), partners) in &partner_count {
        if partners.len() < 2 {
            continue;
        }
        let partners = partners.iter().copied().collect::<Vec<_>>();
        if !same_named_siblings(&nodes, &partners) {
            ambiguous_nodes.insert(*node);
            continue;
        }
        let best = partners
            .iter()
            .copied()
            .min_by(|left, right| {
                let key = |other: usize| {
                    (
                        pair_rule[&((*node).min(other), (*node).max(other))],
                        geo_distance_meters(nodes[*node].location, nodes[other].location),
                    )
                };
                let (left_key, right_key) = (key(*left), key(*right));
                left_key
                    .0
                    .cmp(&right_key.0)
                    .then_with(|| left_key.1.total_cmp(&right_key.1))
                    .then_with(|| left.cmp(right))
            })
            .expect("at least two partners");
        for other in partners {
            if other != best {
                suppressed_pairs.insert(((*node).min(other), (*node).max(other)));
            }
        }
    }
    spatial.retain(|(_, left, right, _)| {
        !suppressed_pairs.contains(&((*left).min(*right), (*left).max(*right)))
    });
    for node in &ambiguous_nodes {
        let mut involved = BTreeSet::from([*node]);
        for (_, left, right, _) in &spatial {
            if left == node {
                involved.insert(*right);
            } else if right == node {
                involved.insert(*left);
            }
        }
        ambiguities.push(StationIdentityAmbiguity {
            kind: "ambiguous_candidates".to_string(),
            station_ids: involved
                .iter()
                .map(|index| nodes[*index].station_id.to_string())
                .collect(),
            detail: format!(
                "{} has several name+distance candidates in one other feed; not merged",
                nodes[*node].station_id
            ),
        });
    }
    for pair in spatial {
        if ambiguous_nodes.contains(&pair.1) || ambiguous_nodes.contains(&pair.2) {
            continue;
        }
        candidates.push(pair);
    }

    // 3. Apply in evidence order (stable within a rule).
    candidates.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| left.1.cmp(&right.1))
            .then_with(|| left.2.cmp(&right.2))
    });
    let mut recorded_conflicts = BTreeSet::<(String, usize, usize)>::new();
    for (rule, left, right, detail) in candidates {
        let (left_root, right_root) = (union.find(left), union.find(right));
        if left_root == right_root {
            continue;
        }
        let pair_ids = vec![
            nodes[left].station_id.to_string(),
            nodes[right].station_id.to_string(),
        ];
        let mut record = |kind: &str, detail: String| {
            if recorded_conflicts.insert((kind.to_string(), left, right)) {
                ambiguities.push(StationIdentityAmbiguity {
                    kind: kind.to_string(),
                    station_ids: pair_ids.clone(),
                    detail,
                });
            }
        };
        let distance = geo_distance_meters(nodes[left].location, nodes[right].location);
        if matches!(rule, Rule::Uic | Rule::Qid)
            && distance > STATION_IDENTITY_ID_EVIDENCE_MAX_DISTANCE_METERS
        {
            record(
                if rule == Rule::Uic {
                    "uic_far_apart"
                } else {
                    "qid_far_apart"
                },
                format!("{detail}: stations are {} m apart", distance.round() as u32),
            );
            continue;
        }
        if rule != Rule::Uic && conflicting_uic(&nodes[left], &nodes[right]) {
            record(
                "conflicting_uic",
                format!("{detail}: stations carry different UIC codes"),
            );
            continue;
        }
        if rule == Rule::Uic && uic_check_digit_mismatch(&nodes[left], &nodes[right]) {
            record(
                "uic_check_digit_mismatch",
                format!("{detail}: 8-digit forms disagree on the check digit"),
            );
            continue;
        }
        if rule != Rule::Qid && conflicting_qid(&nodes[left], &nodes[right]) {
            record(
                "conflicting_qid",
                format!("{detail}: stations carry different Wikidata QIDs"),
            );
            continue;
        }
        if !union.feeds[left_root].is_disjoint(&union.feeds[right_root]) {
            record(
                "would_merge_same_feed_stations",
                format!("{detail}: merge would put two stations of one feed together"),
            );
            continue;
        }
        let (keep, drop) = if left_root < right_root {
            (left_root, right_root)
        } else {
            (right_root, left_root)
        };
        union.parent[drop] = keep;
        let dropped_feeds = std::mem::take(&mut union.feeds[drop]);
        union.feeds[keep].extend(dropped_feeds);
        let mut moved = cluster_evidence.remove(&drop).unwrap_or_default();
        let entry = cluster_evidence.entry(keep).or_default();
        entry.append(&mut moved);
        entry.push(StationIdentityEvidence {
            kind: rule.kind().to_string(),
            detail,
        });
        match rule {
            Rule::Uic => stats.merged_by_uic_count += 1,
            Rule::Qid => stats.merged_by_wikidata_qid_count += 1,
            Rule::NameAndDistance => stats.merged_by_name_and_distance_count += 1,
            Rule::SettlementName => stats.merged_by_settlement_name_count += 1,
            Rule::CloseCompatibleName => stats.merged_by_close_compatible_name_count += 1,
        }
    }

    // 4. Canonical ids and the report.
    let mut clusters = BTreeMap::<usize, Vec<usize>>::new();
    for index in 0..nodes.len() {
        let root = union.find(index);
        clusters.entry(root).or_default().push(index);
    }
    let mut remap = BTreeMap::<StationId, StationId>::new();
    let mut canonical_stations = Vec::new();
    for (root, members) in &clusters {
        let canonical = members
            .iter()
            .copied()
            .max_by(|left, right| {
                canonical_rank(&nodes[*left]).cmp(&canonical_rank(&nodes[*right]))
            })
            // Every cluster has at least one node.
            .expect("cluster is not empty");
        let canonical_id = nodes[canonical].station_id.clone();
        for member in members {
            if *member != canonical {
                remap.insert(nodes[*member].station_id.clone(), canonical_id.clone());
            }
        }
        let evidence = cluster_evidence.remove(root).unwrap_or_default();
        if members.len() > 1 || !evidence.is_empty() {
            let mut provenance_members = members
                .iter()
                .flat_map(|index| {
                    let node = &nodes[*index];
                    let feeds = node.feeds.iter().cloned().collect::<Vec<_>>();
                    node.members.iter().map(move |member| {
                        let mut member = member.clone();
                        member.feeds = feeds.clone();
                        member
                    })
                })
                .collect::<Vec<_>>();
            provenance_members.sort_by(|left, right| left.station_id.cmp(&right.station_id));
            provenance_members.dedup_by(|left, right| left.station_id == right.station_id);
            canonical_stations.push(CanonicalStationProvenance {
                canonical_station_id: canonical_id.to_string(),
                display_name: nodes[canonical].display_name.clone(),
                members: provenance_members,
                evidence,
            });
        }
    }
    stats.canonical_station_count = clusters.len() as u64;
    stats.merged_cluster_count = clusters.values().filter(|c| c.len() > 1).count() as u64;
    stats.remapped_station_id_count = remap.len() as u64;
    stats.ambiguity_count = ambiguities.len() as u64;
    ambiguities.sort_by(|left, right| {
        left.kind
            .cmp(&right.kind)
            .then_with(|| left.station_ids.cmp(&right.station_ids))
    });
    canonical_stations
        .sort_by(|left, right| left.canonical_station_id.cmp(&right.canonical_station_id));

    StationIdentityOutcome {
        remap: StationIdRemap(remap),
        report: StationIdentityReport {
            schema_version: 1,
            stats,
            canonical_stations,
            ambiguities,
        },
    }
}

/// Candidates of one feed that carry the very same name (an identical name
/// core shared pairwise): one feed's duplicate listing of one station.
fn same_named_siblings(nodes: &[Node], candidates: &[usize]) -> bool {
    candidates.iter().enumerate().all(|(offset, left)| {
        candidates[offset + 1..].iter().all(|right| {
            nodes[*left]
                .name_cores
                .iter()
                .any(|core| nodes[*right].name_cores.contains(core))
        })
    })
}

fn best_name_rule(left: &Node, right: &Node, distance: f64) -> Option<Rule> {
    let mut best = None::<Rule>;
    if distance <= STATION_IDENTITY_NAME_MAX_DISTANCE_METERS {
        // A dual-place name "A - B" names place A as fully as "A" does.
        let part_match = left.part_cores.iter().any(|part| {
            right
                .name_cores
                .iter()
                .any(|core| names_strongly_match(part, core))
        }) || right.part_cores.iter().any(|part| {
            left.name_cores
                .iter()
                .any(|core| names_strongly_match(part, core))
        });
        if part_match {
            return Some(Rule::NameAndDistance);
        }
    }
    for left_core in &left.name_cores {
        for right_core in &right.name_cores {
            if names_strongly_match(left_core, right_core)
                && distance <= STATION_IDENTITY_NAME_MAX_DISTANCE_METERS
            {
                return Some(Rule::NameAndDistance);
            }
            if distance <= STATION_IDENTITY_CLOSE_MAX_DISTANCE_METERS
                && names_compatible(left_core, right_core)
            {
                best = Some(Rule::CloseCompatibleName);
            }
        }
    }
    if distance <= STATION_IDENTITY_NAME_MAX_DISTANCE_METERS
        && settlements_match(&left.settlements, &right.settlements)
    {
        return Some(Rule::SettlementName);
    }
    if best.is_none()
        && distance <= STATION_IDENTITY_CLOSE_MAX_DISTANCE_METERS
        && (left.name_cores.is_empty() || right.name_cores.is_empty())
    {
        best = Some(Rule::CloseCompatibleName);
    }
    best
}

fn conflicting_uic(left: &Node, right: &Node) -> bool {
    !left.uic_keys.is_empty()
        && !right.uic_keys.is_empty()
        && !left
            .uic_keys
            .iter()
            .any(|key| right.uic_keys.iter().any(|other| other.body == key.body))
}

fn uic_check_digit_mismatch(left: &Node, right: &Node) -> bool {
    left.uic_keys.iter().any(|key| {
        right.uic_keys.iter().any(|other| {
            key.body == other.body
                && matches!(
                    (&key.with_check_digit, &other.with_check_digit),
                    (Some(a), Some(b)) if a != b
                )
        })
    })
}

fn conflicting_qid(left: &Node, right: &Node) -> bool {
    matches!((&left.qid, &right.qid), (Some(a), Some(b)) if a != b)
}

fn canonical_rank(node: &Node) -> (bool, bool, usize, std::cmp::Reverse<String>) {
    (
        node.station_id.as_str().starts_with("station-uic-"),
        node.qid.is_some(),
        node.members.len(),
        std::cmp::Reverse(node.station_id.to_string()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_domain::{StationKind, StationScope};

    fn station(id: &str, name: &str, lat: f64, lon: f64, raw: &str) -> Station {
        Station {
            station_id: StationId::new(id).expect("station id"),
            city_id: aetrain_domain::CityId::new("x-ch").expect("city id"),
            display_name: name.to_string(),
            location: GeoPoint::new(lat, lon).expect("point"),
            rail_anchor_location: None,
            station_kind: StationKind::MainlineRail,
            station_scope: StationScope::CustomerStation,
            station_complex_id: None,
            wikidata_qid: None,
            uic_code: None,
            aliases: Vec::new(),
            operators: Vec::new(),
            networks: Vec::new(),
            prominence: None,
            source_refs: vec![SourceRef {
                source_id: "feed".to_string(),
                raw_id: raw.to_string(),
            }],
        }
    }

    fn run(stations: &[(&str, Station)]) -> StationIdentityOutcome {
        let refs = stations
            .iter()
            .map(|(feed, station)| (*feed, station))
            .collect::<Vec<_>>();
        unify_stations(&refs, &BTreeMap::new(), None)
    }

    fn sid(id: &str) -> StationId {
        StationId::new(id).expect("station id")
    }

    #[test]
    fn uic_extraction_handles_feed_conventions() {
        let body = |raw: &str| {
            extract_uic_candidates(raw)
                .into_iter()
                .map(|key| key.body)
                .collect::<Vec<_>>()
        };
        assert_eq!(body("8503000"), ["8503000"]);
        assert_eq!(body("8503000:0:7"), ["8503000"]);
        assert_eq!(body("Parent8503000"), ["8503000"]);
        assert_eq!(body("StopArea:OCE87686006"), ["8768600"]);
        assert_eq!(body("StopPoint:OCETGV INOUI-87686006"), ["8768600"]);
        assert_eq!(body("008503000"), ["8503000"]);
        assert_eq!(body("de:08111:6115"), Vec::<String>::new());
        assert_eq!(body("at:49:1234:0:1"), Vec::<String>::new());
        // Unknown country prefix is not a UIC.
        assert_eq!(body("2354791"), Vec::<String>::new());
        let with_check = extract_uic_candidates("85030007");
        assert_eq!(with_check[0].with_check_digit.as_deref(), Some("85030007"));
    }

    #[test]
    fn name_core_applies_abbreviation_and_transliteration_rules() {
        assert_eq!(
            station_name_core("Zürich HB"),
            station_name_core("Zuerich Hauptbahnhof")
        );
        assert_eq!(
            station_name_core("St. Gallen"),
            station_name_core("Sankt Gallen Bahnhof")
        );
        assert_eq!(
            station_name_core("Gare de Saint-Louis"),
            station_name_core("St Louis")
        );
        assert_eq!(
            station_name_core("Basel SBB"),
            station_name_core("Bâle CFF")
        );
        assert_ne!(
            station_name_core("Zürich HB"),
            station_name_core("Zürich Flughafen")
        );
    }

    #[test]
    fn same_station_merges_through_uic_across_id_shapes() {
        let outcome = run(&[
            (
                "sbb",
                station("station-sbb-1", "Zürich HB", 47.3779, 8.5403, "8503000:0:7"),
            ),
            (
                "db",
                station(
                    "station-db-9",
                    "Zuerich Hauptbahnhof",
                    47.3781,
                    8.5400,
                    "StopArea:85030007",
                ),
            ),
        ]);
        assert_eq!(outcome.report.stats.merged_by_uic_count, 1);
        assert_eq!(outcome.remap.len(), 1);
        let provenance = &outcome.report.canonical_stations[0];
        assert_eq!(provenance.members.len(), 2);
        assert_eq!(provenance.evidence[0].kind, "uic");
    }

    #[test]
    fn same_station_merges_through_wikidata_qid() {
        let mut left = station("station-a-1", "Innsbruck Hbf", 47.2632, 11.4009, "a:1");
        left.wikidata_qid = Some("Q690316".to_string());
        let mut right = station("station-b-1", "Innsbruck Central", 47.2634, 11.4012, "b:1");
        right.wikidata_qid = Some("Q690316".to_string());
        let outcome = run(&[("oebb", left), ("db", right)]);
        assert_eq!(outcome.report.stats.merged_by_wikidata_qid_count, 1);
        assert_eq!(outcome.remap.len(), 1);
    }

    #[test]
    fn registry_qids_by_station_id_count_as_evidence() {
        let left = station("station-a-1", "Strasbourg", 48.5851, 7.7340, "a:1");
        let right = station("station-b-1", "Strassburg Hbf", 48.5853, 7.7343, "b:1");
        let qids = BTreeMap::from([
            (sid("station-a-1"), "Q1234".to_string()),
            (sid("station-b-1"), "Q1234".to_string()),
        ]);
        let outcome = unify_stations(&[("sncf", &left), ("db", &right)], &qids, None);
        assert_eq!(outcome.report.stats.merged_by_wikidata_qid_count, 1);
    }

    #[test]
    fn name_and_distance_with_abbreviations_merges_within_300_m() {
        let outcome = run(&[
            (
                "sbb",
                station("station-sbb-1", "Basel SBB", 47.5476, 7.5896, "sbb:1"),
            ),
            (
                "db",
                // ~180 m away, differently abbreviated.
                station("station-db-1", "Basel Hbf", 47.5487, 7.5885, "db:1"),
            ),
        ]);
        assert_eq!(outcome.report.stats.merged_by_name_and_distance_count, 1);
    }

    #[test]
    fn abbreviated_cross_border_names_merge_within_300_m() {
        // DELFI and ÖBB views of the same Tyrolean and Carinthian stations.
        for (delfi, oebb) in [
            ("Kirchberg in Tirol", "Kirchberg i. T. Bahnhof"),
            ("Seefeld in Tirol", "Seefeld i. T. Bahnhof"),
            ("Hopfgarten im Brixental", "Hopfgarten i. Br. Bahnhof"),
            ("Pörtschach am Wörther See", "Pörtschach/Wörthersee Bahnhof"),
        ] {
            let outcome = run(&[
                ("de-delfi-gtfs", station("de-1", delfi, 47.0, 12.0, "x1")),
                ("at-oebb-gtfs", station("at-1", oebb, 47.0002, 12.0, "y1")),
            ]);
            assert_eq!(
                outcome.remap.resolve(&sid("de-1")),
                outcome.remap.resolve(&sid("at-1")),
                "{delfi} / {oebb}"
            );
        }
        // An unrelated short token is not an abbreviation of anything.
        let left = station_name_core("Frankfurt (M) Hbf");
        let right = station_name_core("Frankfurt Höchst");
        assert!(!names_strongly_match(&left, &right));
        assert!(!names_strongly_match(
            &station_name_core("Kirchberg i. T."),
            &station_name_core("Kirchberg an der Pielach")
        ));
    }

    #[test]
    fn near_but_different_station_two_km_away_is_not_merged() {
        let outcome = run(&[
            (
                "sbb",
                station("station-sbb-1", "Basel SBB", 47.5476, 7.5896, "sbb:1"),
            ),
            (
                "db",
                station("station-db-1", "Basel Bad Bf", 47.5675, 7.6064, "db:1"),
            ),
        ]);
        assert!(outcome.remap.is_empty());
        assert_eq!(outcome.report.stats.merged_cluster_count, 0);
    }

    #[test]
    fn close_stations_with_incompatible_names_are_not_merged() {
        // ~60 m apart, unrelated names.
        let outcome = run(&[
            (
                "a",
                station("station-a-1", "Luzern", 47.0502, 8.3093, "a:1"),
            ),
            (
                "b",
                station("station-b-1", "Seeburg Kirche", 47.0507, 8.3098, "b:1"),
            ),
        ]);
        assert!(outcome.remap.is_empty());
    }

    #[test]
    fn close_stations_with_compatible_names_merge_within_80_m() {
        // ~60 m apart; "Luzern Bahnhofplatz" only partially matches.
        let outcome = run(&[
            (
                "a",
                station("station-a-1", "Luzern", 47.0502, 8.3093, "a:1"),
            ),
            (
                "b",
                station("station-b-1", "Luzern Bahnhofplatz", 47.0507, 8.3098, "b:1"),
            ),
        ]);
        assert_eq!(
            outcome.report.stats.merged_by_close_compatible_name_count,
            1
        );
    }

    #[test]
    fn conflicting_uic_codes_block_name_and_distance_merges() {
        let outcome = run(&[
            (
                "a",
                station(
                    "station-uic-8500010",
                    "Basel SBB",
                    47.5476,
                    7.5896,
                    "8500010",
                ),
            ),
            (
                "b",
                station(
                    "station-uic-8500090",
                    "Basel SBB",
                    47.5477,
                    7.5897,
                    "8500090",
                ),
            ),
        ]);
        assert!(outcome.remap.is_empty());
        assert!(
            outcome
                .report
                .ambiguities
                .iter()
                .any(|ambiguity| ambiguity.kind == "conflicting_uic")
        );
    }

    #[test]
    fn ambiguous_distance_candidates_are_recorded_not_guessed() {
        let outcome = run(&[
            ("a", station("station-a-1", "Bern", 46.9489, 7.4391, "a:1")),
            (
                "b",
                station("station-b-1", "Bern Wankdorf", 46.9490, 7.4392, "b:1"),
            ),
            (
                "b",
                station("station-b-2", "Bern Bümpliz", 46.9491, 7.4390, "b:2"),
            ),
        ]);
        assert!(outcome.remap.is_empty());
        assert!(
            outcome
                .report
                .ambiguities
                .iter()
                .any(|ambiguity| ambiguity.kind == "ambiguous_candidates")
        );
    }

    #[test]
    fn same_named_distance_candidates_take_the_nearest() {
        let outcome = run(&[
            ("a", station("station-a-1", "Bern", 46.9489, 7.4391, "a:1")),
            ("b", station("station-b-1", "Bern", 46.9490, 7.4392, "b:1")),
            ("b", station("station-b-2", "Bern", 46.9493, 7.4388, "b:2")),
        ]);
        assert_eq!(
            outcome.remap.resolve(&sid("station-a-1")),
            outcome.remap.resolve(&sid("station-b-1"))
        );
        assert_ne!(
            outcome.remap.resolve(&sid("station-b-1")),
            outcome.remap.resolve(&sid("station-b-2"))
        );
    }

    #[test]
    fn feed_distinct_stations_are_never_chained_together() {
        // Feed b has two distinct stations that both share a UIC family with
        // feed a's station through different keys; merging both would put two
        // stations of feed b in one cluster.
        let mut a = station("station-a-1", "Genève", 46.2102, 6.1424, "a:1");
        a.uic_code = Some("8501008".to_string());
        let mut b1 = station("station-b-1", "Genève", 46.2103, 6.1425, "8501008");
        b1.uic_code = Some("8501008".to_string());
        let mut b2 = station(
            "station-b-2",
            "Genève Cornavin",
            46.2104,
            6.1426,
            "8501008:0:1",
        );
        b2.uic_code = Some("8501008".to_string());
        let outcome = run(&[("a", a), ("b", b1), ("b", b2)]);
        assert!(
            outcome
                .report
                .ambiguities
                .iter()
                .any(|ambiguity| ambiguity.kind == "would_merge_same_feed_stations")
        );
        assert_eq!(outcome.remap.len(), 1);
    }

    #[test]
    fn same_uic_far_apart_is_a_data_error() {
        let mut a = station("station-a-1", "Foo", 47.0, 8.0, "a:1");
        a.uic_code = Some("8503000".to_string());
        let mut b = station("station-b-1", "Foo", 47.5, 8.0, "b:1");
        b.uic_code = Some("8503000".to_string());
        let outcome = run(&[("a", a), ("b", b)]);
        assert!(outcome.remap.is_empty());
        assert!(
            outcome
                .report
                .ambiguities
                .iter()
                .any(|ambiguity| ambiguity.kind == "uic_far_apart")
        );
    }

    #[test]
    fn identical_station_ids_across_feeds_count_as_exact_id_evidence() {
        let a = station(
            "station-uic-8503000",
            "Zürich HB",
            47.3779,
            8.5403,
            "8503000",
        );
        let b = station(
            "station-uic-8503000",
            "Zürich HB",
            47.3779,
            8.5403,
            "8503000",
        );
        let outcome = run(&[("sbb", a), ("db", b)]);
        assert!(outcome.remap.is_empty());
        assert_eq!(outcome.report.stats.merged_same_station_id_count, 1);
        assert_eq!(outcome.report.canonical_stations.len(), 1);
        assert_eq!(
            outcome.report.canonical_stations[0].evidence[0].kind,
            "same_station_id"
        );
    }

    fn run_with(
        stations: &[(&str, Station)],
        settlements: &SettlementNameIndex,
    ) -> StationIdentityOutcome {
        let refs = stations
            .iter()
            .map(|(feed, station)| (*feed, station))
            .collect::<Vec<_>>();
        unify_stations(&refs, &BTreeMap::new(), Some(settlements))
    }

    fn point(lat: f64, lon: f64) -> GeoPoint {
        GeoPoint::new(lat, lon).expect("point")
    }

    #[test]
    fn duplicate_listing_in_one_feed_is_not_an_ambiguity() {
        // SNCF lists Landau (Pfalz) Hbf once, DELFI twice (8304 and 8304_G).
        let outcome = run(&[
            (
                "sncf",
                station(
                    "station-sncf-landau",
                    "Landau (Pfalz) Hbf",
                    49.1982,
                    8.1260,
                    "s:1",
                ),
            ),
            (
                "delfi",
                station(
                    "station-delfi-a",
                    "Landau, Hauptbahnhof",
                    49.19796,
                    8.125998,
                    "d:8304",
                ),
            ),
            (
                "delfi",
                station(
                    "station-delfi-b",
                    "Landau, Hauptbahnhof",
                    49.197741,
                    8.126204,
                    "d:8304_G",
                ),
            ),
        ]);
        assert!(
            outcome
                .report
                .ambiguities
                .iter()
                .all(|ambiguity| ambiguity.kind != "ambiguous_candidates")
        );
        // The nearer DELFI listing is the match; the other one stays DELFI's.
        assert_eq!(
            outcome.remap.resolve(&sid("station-sncf-landau")),
            outcome.remap.resolve(&sid("station-delfi-a"))
        );
        assert_ne!(
            outcome.remap.resolve(&sid("station-delfi-a")),
            outcome.remap.resolve(&sid("station-delfi-b"))
        );
    }

    #[test]
    fn differently_named_candidates_in_one_feed_stay_ambiguous() {
        let outcome = run(&[
            (
                "sbb",
                station("station-sbb-basel", "Basel", 47.5476, 7.5897, "a:1"),
            ),
            (
                "db",
                station("station-db-sbb", "Basel SBB", 47.5474, 7.5895, "b:1"),
            ),
            (
                "db",
                station("station-db-bad", "Basel Bad Bf", 47.5478, 7.5899, "b:2"),
            ),
        ]);
        assert!(
            outcome
                .report
                .ambiguities
                .iter()
                .any(|ambiguity| ambiguity.kind == "ambiguous_candidates")
        );
        assert!(outcome.remap.is_empty());
    }

    fn settlement_index() -> SettlementNameIndex {
        let mut index = SettlementNameIndex::default();
        for name in ["Trier", "Trèves", "Treveris"] {
            index.insert(name, 0, point(49.7499, 6.6371), 105_054);
        }
        for name in ["Frankfurt", "Francfort-sur-le-Main", "Frankfurt am Main"] {
            index.insert(name, 1, point(50.1106, 8.6820), 760_656);
        }
        index.insert("Konz", 2, point(49.7000, 6.5800), 18_000);
        index
    }

    #[test]
    fn settlement_exonyms_identify_the_same_station() {
        let index = settlement_index();
        let outcome = run_with(
            &[
                (
                    "sncf",
                    station("station-sncf-treves", "Trèves", 49.7568, 6.6522, "s:1"),
                ),
                (
                    "delfi",
                    station(
                        "station-delfi-trier",
                        "Trier, Hauptbahnhof",
                        49.756846,
                        6.652453,
                        "d:1",
                    ),
                ),
                (
                    "sncf",
                    station(
                        "station-sncf-ffm",
                        "Francfort sur le Main",
                        50.1073,
                        8.6624,
                        "s:2",
                    ),
                ),
                (
                    "delfi",
                    station(
                        "station-delfi-ffm",
                        "Frankfurt (Main) Hauptbahnhof",
                        50.106682,
                        8.662828,
                        "d:2",
                    ),
                ),
                (
                    "delfi",
                    station(
                        "station-delfi-ffm-tief",
                        "Frankfurt (Main) Hauptbahnhof tief",
                        50.10711,
                        8.662561,
                        "d:3",
                    ),
                ),
            ],
            &index,
        );
        assert_eq!(outcome.report.stats.merged_by_settlement_name_count, 2);
        assert_eq!(
            outcome.remap.resolve(&sid("station-sncf-treves")),
            outcome.remap.resolve(&sid("station-delfi-trier"))
        );
        assert_eq!(
            outcome.remap.resolve(&sid("station-sncf-ffm")),
            outcome.remap.resolve(&sid("station-delfi-ffm"))
        );
        // "tief" is another platform level: the name says more than the place.
        assert_ne!(
            outcome.remap.resolve(&sid("station-delfi-ffm-tief")),
            outcome.remap.resolve(&sid("station-delfi-ffm"))
        );
    }

    #[test]
    fn settlement_rule_keeps_other_stations_and_places_apart() {
        let index = settlement_index();
        let outcome = run_with(
            &[
                // Same place, but the DELFI stop is the south station.
                (
                    "sncf",
                    station("station-sncf-treves", "Trèves", 49.7450, 6.6365, "s:1"),
                ),
                (
                    "delfi",
                    station("station-delfi-sud", "Trier Süd", 49.7446, 6.6367, "d:1"),
                ),
                // Different settlements next to each other.
                (
                    "sncf",
                    station("station-sncf-konz", "Konz", 49.7020, 6.5790, "s:2"),
                ),
                (
                    "delfi",
                    station("station-delfi-x", "Treveris", 49.7030, 6.5800, "d:2"),
                ),
            ],
            &index,
        );
        assert_eq!(outcome.report.stats.merged_by_settlement_name_count, 0);
        assert!(outcome.remap.is_empty());
    }

    #[test]
    fn main_stations_of_one_settlement_match_up_to_a_kilometre() {
        let mut index = SettlementNameIndex::default();
        index.insert("Voerde (Niederrhein)", 0, point(51.5975, 6.6806), 36_000);
        index.insert("Voerde", 0, point(51.5975, 6.6806), 36_000);
        let outcome = run_with(
            &[
                (
                    "ovapi",
                    station(
                        "station-ov-voerde",
                        "Voerde (Niederrhein)",
                        51.5975224,
                        6.6811994,
                        "o:1",
                    ),
                ),
                (
                    "delfi",
                    station(
                        "station-delfi-voerde",
                        "Voerde Bahnhof",
                        51.597316,
                        6.689179,
                        "d:1",
                    ),
                ),
                // Another station of the place: its name says more.
                (
                    "delfi",
                    station(
                        "station-delfi-industriepark",
                        "Voerde Am Industriepark",
                        51.6000,
                        6.6830,
                        "d:2",
                    ),
                ),
            ],
            &index,
        );
        assert_eq!(
            outcome.remap.resolve(&sid("station-ov-voerde")),
            outcome.remap.resolve(&sid("station-delfi-voerde"))
        );
        assert_ne!(
            outcome.remap.resolve(&sid("station-ov-voerde")),
            outcome.remap.resolve(&sid("station-delfi-industriepark"))
        );
        // Beyond a kilometre they stay apart.
        let outcome = run_with(
            &[
                (
                    "ovapi",
                    station(
                        "station-ov-voerde",
                        "Voerde (Niederrhein)",
                        51.5975,
                        6.6700,
                        "o:1",
                    ),
                ),
                (
                    "delfi",
                    station(
                        "station-delfi-voerde",
                        "Voerde Bahnhof",
                        51.5973,
                        6.6892,
                        "d:1",
                    ),
                ),
            ],
            &index,
        );
        assert!(outcome.remap.is_empty());
    }

    #[test]
    fn only_place_qualifying_parentheses_are_dropped() {
        for (name, plain) in [
            ("Bünde (Westf)", "Bünde  "),
            ("Voerde (Niederrhein)", "Voerde  "),
            ("Clervaux (LU)", "Clervaux  "),
            ("Westerhausen(Melle)", "Westerhausen "),
            // "Main" reads as a main-station word: kept (the raw name still
            // finds Frankfurt am Main).
            ("Frankfurt (Main) Hbf", "Frankfurt (Main) Hbf"),
            ("Mamer (Lycée), Gare", "Mamer (Lycée), Gare"),
            ("Lille (Nord)", "Lille (Nord)"),
            ("Bünde (Westf) (tief)", "Bünde   (tief)"),
            ("Bern (Gleis 7)", "Bern (Gleis 7)"),
        ] {
            assert_eq!(strip_parenthesised(name), plain, "{name}");
        }
    }

    #[test]
    fn regional_qualifier_and_bus_forecourt_do_not_split_a_main_station() {
        let mut index = SettlementNameIndex::default();
        index.insert("Bünde", 0, point(52.2000, 8.5800), 45_000);
        let outcome = run_with(
            &[
                (
                    "ovapi",
                    station(
                        "station-ov-bunde",
                        "Bünde (Westf)",
                        52.20217,
                        8.57414,
                        "o:1",
                    ),
                ),
                (
                    "delfi",
                    station(
                        "station-delfi-bunde",
                        "Bünde, Bahnhof/ZOB",
                        52.201981,
                        8.574518,
                        "d:1",
                    ),
                ),
                // A named stop of the place is another station.
                (
                    "delfi",
                    station("station-delfi-sud", "Bünde Süd", 52.2015, 8.5750, "d:2"),
                ),
            ],
            &index,
        );
        assert_eq!(
            outcome.remap.resolve(&sid("station-ov-bunde")),
            outcome.remap.resolve(&sid("station-delfi-bunde"))
        );
        assert_ne!(
            outcome.remap.resolve(&sid("station-ov-bunde")),
            outcome.remap.resolve(&sid("station-delfi-sud"))
        );
        assert!(residual_is_main_station_only(&BTreeSet::from([
            "main".to_string(),
            "zob".to_string()
        ])));
        assert!(!residual_is_main_station_only(&BTreeSet::from([
            "westf".to_string()
        ])));
    }

    #[test]
    fn settlement_rule_needs_proximity() {
        let index = settlement_index();
        let outcome = run_with(
            &[
                (
                    "sncf",
                    station("station-sncf-treves", "Trèves", 49.7568, 6.6522, "s:1"),
                ),
                (
                    "delfi",
                    // Beyond a kilometre: not the same main station.
                    station("station-delfi-trier", "Trier", 49.7700, 6.6700, "d:1"),
                ),
            ],
            &index,
        );
        assert!(outcome.remap.is_empty());
    }

    #[test]
    fn dual_place_name_matches_its_first_place() {
        let outcome = run(&[
            (
                "ovapi",
                station("station-ov-chambery", "Chambéry", 45.571982, 5.91867, "o:1"),
            ),
            (
                "sncf",
                station(
                    "station-sncf-chambery",
                    "Chambéry - Challes-les-Eaux",
                    45.571398,
                    5.919650,
                    "s:1",
                ),
            ),
        ]);
        assert_eq!(outcome.report.stats.merged_by_name_and_distance_count, 1);
        // A hyphenated single place is not a dual name.
        assert!(dual_name_part_cores("Trier-Zewen").is_empty());
        let outcome = run(&[
            (
                "a",
                station("station-a-trier", "Trier", 49.7200, 6.5809, "a:1"),
            ),
            (
                "b",
                station("station-b-zewen", "Trier-Zewen", 49.7212, 6.5820, "b:1"),
            ),
        ]);
        assert!(outcome.remap.is_empty());
    }

    /// (feed, station id, neighbour locations).
    type ServedNext<'a> = (&'a str, &'a str, &'a [(f64, f64)]);

    fn misplaced_case(
        stations: &[(&str, &str, &str, f64, f64)],
        neighbours: &[ServedNext<'_>],
    ) -> Vec<MisplacedStationRepair> {
        let ids = stations
            .iter()
            .map(|(_, id, _, _, _)| sid(id))
            .collect::<Vec<_>>();
        let placed = stations
            .iter()
            .zip(&ids)
            .map(|((feed, _, name, lat, lon), id)| PlacedStation {
                feed,
                station_id: id,
                name,
                location: point(*lat, *lon),
            })
            .collect::<Vec<_>>();
        let neighbours = neighbours
            .iter()
            .map(|(feed, id, points)| {
                (
                    (feed.to_string(), sid(id)),
                    points.iter().map(|(lat, lon)| point(*lat, *lon)).collect(),
                )
            })
            .collect::<BTreeMap<_, _>>();
        find_misplaced_feed_stations(&placed, &neighbours)
    }

    const MELLE: (f64, f64) = (52.2093, 8.3432);
    const WISSINGEN: (f64, f64) = (52.2582, 8.2050);

    #[test]
    fn station_served_between_stops_near_its_twin_moves_to_the_twin() {
        let repairs = misplaced_case(
            &[
                // OVapi geocoded the Melle station to Westerhausen in the Harz.
                (
                    "ovapi",
                    "station-ov-westerhausen",
                    "Westerhausen",
                    51.8050,
                    11.0557,
                ),
                (
                    "delfi",
                    "station-delfi-westerhausen",
                    "Westerhausen(Melle)",
                    52.2363,
                    8.2786,
                ),
            ],
            &[("ovapi", "station-ov-westerhausen", &[MELLE, WISSINGEN])],
        );
        assert_eq!(repairs.len(), 1);
        assert_eq!(repairs[0].station_id, sid("station-ov-westerhausen"));
        assert_eq!(
            repairs[0].twin_station_id,
            sid("station-delfi-westerhausen")
        );
        assert_eq!(repairs[0].to, point(52.2363, 8.2786));
    }

    #[test]
    fn correctly_placed_or_ambiguous_stations_stay() {
        // Served around its own location: a same-named place 40 km away is
        // another place.
        let own = misplaced_case(
            &[
                ("a", "station-a-neustadt", "Neustadt", 50.0000, 8.0000),
                ("b", "station-b-neustadt", "Neustadt", 50.3000, 8.2000),
            ],
            &[("a", "station-a-neustadt", &[(50.05, 8.05), (49.95, 7.95)])],
        );
        assert!(own.is_empty());
        // Twins that are two places: no single place to move to.
        let two = misplaced_case(
            &[
                ("ovapi", "station-ov-w", "Westerhausen", 51.8050, 11.0557),
                ("delfi", "station-d-w1", "Westerhausen", 52.2363, 8.2786),
                ("delfi", "station-d-w2", "Westerhausen", 52.9000, 9.5000),
            ],
            &[("ovapi", "station-ov-w", &[MELLE, WISSINGEN])],
        );
        assert!(two.is_empty());
        // A same-named station of another feed nearby: placement is not the
        // problem.
        let near = misplaced_case(
            &[
                ("ovapi", "station-ov-w", "Westerhausen", 51.8050, 11.0557),
                ("delfi", "station-d-harz", "Westerhausen", 51.8060, 11.0600),
                ("delfi", "station-d-melle", "Westerhausen", 52.2363, 8.2786),
            ],
            &[("ovapi", "station-ov-w", &[MELLE, WISSINGEN])],
        );
        assert!(near.is_empty());
        // No timetable evidence: nothing moves.
        let unserved = misplaced_case(
            &[
                ("ovapi", "station-ov-w", "Westerhausen", 51.8050, 11.0557),
                (
                    "delfi",
                    "station-d-melle",
                    "Westerhausen(Melle)",
                    52.2363,
                    8.2786,
                ),
            ],
            &[],
        );
        assert!(unserved.is_empty());
    }
}

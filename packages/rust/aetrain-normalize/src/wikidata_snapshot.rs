//! Cached Wikidata snapshot of European human settlements with railway
//! relevance, used to enrich pipeline cities (names, population, interest).
//!
//! The snapshot is fetched from the public SPARQL endpoint as a *source* in the
//! manifest system (`adapter = "wikidata_sparql"`): it is bounded (paged per
//! country), rate limited, cached under `cache/raw/<source id>/`, and recorded
//! in `sources.lock.toml` with its sha256 like every other source, so
//! `--locked` builds are reproducible. Enrichment (matching and scoring) lives
//! in `pipeline/city_enrichment.rs` and only ever reads the cached file.

use std::{
    collections::{BTreeMap, BTreeSet},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const WIKIDATA_ADAPTER_ID: &str = "wikidata_sparql";
pub const WIKIDATA_SNAPSHOT_SCHEMA_VERSION: u16 = 1;

/// Label/alias languages kept in the snapshot (the pipeline's search locales).
pub const WIKIDATA_LANGUAGES: &[&str] = &[
    "en", "de", "fr", "it", "es", "nl", "pl", "cs", "pt", "sv", "da", "no", "fi", "hu", "ro",
];

/// ISO 3166-1 alpha-2 -> Wikidata country QID, for P17 filtering.
pub const WIKIDATA_COUNTRY_QIDS: &[(&str, &str)] = &[
    ("AD", "Q228"),
    ("AL", "Q222"),
    ("AT", "Q40"),
    ("BA", "Q225"),
    ("BE", "Q31"),
    ("BG", "Q219"),
    ("BY", "Q184"),
    ("CH", "Q39"),
    ("CY", "Q229"),
    ("CZ", "Q213"),
    ("DE", "Q183"),
    ("DK", "Q35"),
    ("EE", "Q191"),
    ("ES", "Q29"),
    ("FI", "Q33"),
    ("FR", "Q142"),
    ("GB", "Q145"),
    ("GR", "Q41"),
    ("HR", "Q224"),
    ("HU", "Q28"),
    ("IE", "Q27"),
    ("IS", "Q189"),
    ("IT", "Q38"),
    ("LI", "Q347"),
    ("LT", "Q37"),
    ("LU", "Q32"),
    ("LV", "Q211"),
    ("MC", "Q235"),
    ("MD", "Q217"),
    ("ME", "Q236"),
    ("MK", "Q221"),
    ("MT", "Q233"),
    ("NL", "Q55"),
    ("NO", "Q20"),
    ("PL", "Q36"),
    ("PT", "Q45"),
    ("RO", "Q218"),
    ("RS", "Q403"),
    ("SE", "Q34"),
    ("SI", "Q215"),
    ("SK", "Q214"),
    ("SM", "Q238"),
    ("TR", "Q43"),
    ("UA", "Q212"),
    ("XK", "Q1246"),
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WikidataEntity {
    pub qid: String,
    /// ISO 3166-1 alpha-2 of the P17 country the entity was queried under.
    pub country_code: String,
    pub lat: f64,
    pub lon: f64,
    /// Latest point-in-time P1082 value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub population: Option<u64>,
    pub sitelinks: u32,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub aliases: BTreeMap<String, Vec<String>>,
    /// P1705 native labels (any language).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub native_names: Vec<String>,
}

impl WikidataEntity {
    /// Every name this entity is known by, label first, deduplicated in a
    /// stable order (en label, other labels by language, native names,
    /// aliases by language).
    pub fn all_names(&self) -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut names = Vec::new();
        let mut push = |name: &str| {
            let name = name.trim();
            if !name.is_empty() && seen.insert(name.to_string()) {
                names.push(name.to_string());
            }
        };
        if let Some(en) = self.labels.get("en") {
            push(en);
        }
        for label in self.labels.values() {
            push(label);
        }
        for native in &self.native_names {
            push(native);
        }
        for aliases in self.aliases.values() {
            for alias in aliases {
                push(alias);
            }
        }
        names
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WikidataSnapshot {
    pub schema_version: u16,
    pub endpoint: String,
    pub languages: Vec<String>,
    pub country_codes: Vec<String>,
    pub entities: Vec<WikidataEntity>,
}

impl WikidataSnapshot {
    pub fn from_json(raw: &[u8]) -> Result<Self> {
        let snapshot: Self =
            serde_json::from_slice(raw).context("failed to parse Wikidata snapshot")?;
        if snapshot.schema_version != WIKIDATA_SNAPSHOT_SCHEMA_VERSION {
            bail!(
                "unsupported Wikidata snapshot schema_version {} (expected {})",
                snapshot.schema_version,
                WIKIDATA_SNAPSHOT_SCHEMA_VERSION
            );
        }
        Ok(snapshot)
    }

    /// Deterministic serialization (entities sorted by QID).
    pub fn to_json_bytes(&self) -> Result<Vec<u8>> {
        let mut sorted = self.clone();
        sorted
            .entities
            .sort_by(|left, right| left.qid.cmp(&right.qid));
        let mut bytes = serde_json::to_vec(&sorted).context("failed to serialize snapshot")?;
        bytes.push(b'\n');
        Ok(bytes)
    }
}

#[derive(Clone, Debug)]
pub struct WikidataFetchOptions {
    pub page_size: usize,
    /// Pause between SPARQL requests (polite rate limiting).
    pub request_delay: Duration,
    /// Safety bound on pages per country.
    pub max_pages_per_country: usize,
    pub attempts: u32,
    pub retry_backoff: Duration,
}

impl Default for WikidataFetchOptions {
    fn default() -> Self {
        Self {
            page_size: 400,
            request_delay: Duration::from_millis(1_500),
            max_pages_per_country: 200,
            attempts: 3,
            retry_backoff: Duration::from_secs(5),
        }
    }
}

pub fn country_qid(country_code: &str) -> Option<&'static str> {
    WIKIDATA_COUNTRY_QIDS
        .iter()
        .find(|(code, _)| code.eq_ignore_ascii_case(country_code))
        .map(|(_, qid)| *qid)
}

fn language_filter() -> String {
    WIKIDATA_LANGUAGES
        .iter()
        .map(|lang| format!("\"{lang}\""))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Cheap first stage: one page of distinct items that contain a railway
/// station (P131) in the country, ordered by item. Large countries (Germany)
/// make the one-shot core query exceed the endpoint's time limit, so paging
/// happens here and the expensive type/population join only sees one page.
pub fn candidate_query(country_qid: &str, limit: usize, offset: usize) -> String {
    format!(
        r#"SELECT DISTINCT ?item
WHERE {{
  ?station wdt:P17 wd:{country_qid} ;
           wdt:P31 wd:Q55488 ;
           wdt:P131 ?item .
}}
ORDER BY ?item
LIMIT {limit}
OFFSET {offset}"#
    )
}

/// Settlement details for one page of candidate items: coordinates, sitelink
/// count, a settlement/municipality type, and the population statements as
/// `value|point-in-time` entries. Items that are not settlements are dropped.
pub fn core_query(qids: &[String]) -> String {
    let values = qids
        .iter()
        .map(|qid| format!("wd:{qid}"))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        r#"SELECT ?item (SAMPLE(?coord) AS ?coordinate) (MAX(?links) AS ?sitelinks)
       (GROUP_CONCAT(DISTINCT ?popEntry; separator=";") AS ?populations)
WHERE {{
  VALUES ?item {{ {values} }}
  ?item wdt:P625 ?coord ;
        wikibase:sitelinks ?links ;
        wdt:P31 ?type .
  ?type wdt:P279* ?root .
  VALUES ?root {{ wd:Q486972 wd:Q15284 }}
  OPTIONAL {{
    ?item p:P1082 ?popStatement .
    ?popStatement ps:P1082 ?pop .
    OPTIONAL {{ ?popStatement pq:P585 ?popDate . }}
    BIND(CONCAT(STR(?pop), "|", COALESCE(STR(?popDate), "")) AS ?popEntry)
  }}
}}
GROUP BY ?item"#
    )
}

/// Item QIDs of a candidate-query response.
pub fn parse_candidate_qids(response: &Value) -> Result<Vec<String>> {
    Ok(parse_bindings(response)?
        .iter()
        .filter_map(|row| row.get("item").and_then(|uri| qid_from_uri(uri)))
        .collect())
}

/// Labels, aliases and native names (P1705) for a page of items.
pub fn names_query(qids: &[String]) -> String {
    let values = qids
        .iter()
        .map(|qid| format!("wd:{qid}"))
        .collect::<Vec<_>>()
        .join(" ");
    let languages = language_filter();
    format!(
        r#"SELECT ?item ?kind ?lang ?text WHERE {{
  VALUES ?item {{ {values} }}
  {{
    ?item rdfs:label ?text .
    FILTER(LANG(?text) IN ({languages}))
    BIND("label" AS ?kind)
    BIND(LANG(?text) AS ?lang)
  }} UNION {{
    ?item skos:altLabel ?text .
    FILTER(LANG(?text) IN ({languages}))
    BIND("alias" AS ?kind)
    BIND(LANG(?text) AS ?lang)
  }} UNION {{
    ?item wdt:P1705 ?text .
    BIND("native" AS ?kind)
    BIND(LANG(?text) AS ?lang)
  }}
}}"#
    )
}

type Binding = BTreeMap<String, String>;

fn parse_bindings(response: &Value) -> Result<Vec<Binding>> {
    let rows = response
        .pointer("/results/bindings")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("SPARQL response has no results.bindings"))?;
    Ok(rows
        .iter()
        .map(|row| {
            row.as_object()
                .map(|object| {
                    object
                        .iter()
                        .filter_map(|(name, cell)| {
                            cell.get("value")
                                .and_then(Value::as_str)
                                .map(|value| (name.clone(), value.to_string()))
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect())
}

fn qid_from_uri(uri: &str) -> Option<String> {
    let tail = uri.rsplit('/').next()?;
    (tail.starts_with('Q') && tail[1..].chars().all(|ch| ch.is_ascii_digit()))
        .then(|| tail.to_string())
}

/// `Point(lon lat)` WKT literal -> (lat, lon).
pub fn parse_wkt_point(wkt: &str) -> Option<(f64, f64)> {
    let inner = wkt.trim().strip_prefix("Point(")?.strip_suffix(')')?;
    let mut parts = inner.split_whitespace();
    let lon = parts.next()?.parse::<f64>().ok()?;
    let lat = parts.next()?.parse::<f64>().ok()?;
    (lat.is_finite() && lon.is_finite() && lat.abs() <= 90.0 && lon.abs() <= 180.0)
        .then_some((lat, lon))
}

/// Latest point-in-time population from `value|date;value|date` entries.
/// Undated values rank below dated ones; ties go to the larger value.
pub fn latest_population(entries: &str) -> Option<u64> {
    entries
        .split(';')
        .filter_map(|entry| {
            let (value, date) = entry.split_once('|')?;
            let value = value.trim().parse::<f64>().ok()?;
            (value.is_finite() && (0.0..1.0e10).contains(&value))
                .then(|| (date.trim().to_string(), value.round() as u64))
        })
        .max()
        .map(|(_, value)| value)
}

/// Core-query response -> entities without names yet.
pub fn parse_core_page(response: &Value, country_code: &str) -> Result<Vec<WikidataEntity>> {
    let mut entities = Vec::new();
    for row in parse_bindings(response)? {
        let Some(qid) = row.get("item").and_then(|uri| qid_from_uri(uri)) else {
            continue;
        };
        let Some((lat, lon)) = row.get("coordinate").and_then(|wkt| parse_wkt_point(wkt)) else {
            continue;
        };
        entities.push(WikidataEntity {
            qid,
            country_code: country_code.to_ascii_uppercase(),
            lat,
            lon,
            population: row
                .get("populations")
                .and_then(|entries| latest_population(entries)),
            sitelinks: row
                .get("sitelinks")
                .and_then(|value| value.parse::<u32>().ok())
                .unwrap_or(0),
            labels: BTreeMap::new(),
            aliases: BTreeMap::new(),
            native_names: Vec::new(),
        });
    }
    Ok(entities)
}

/// Names-query response merged into `entities`.
pub fn merge_names_page(entities: &mut [WikidataEntity], response: &Value) -> Result<()> {
    let by_qid = entities
        .iter()
        .enumerate()
        .map(|(index, entity)| (entity.qid.clone(), index))
        .collect::<BTreeMap<_, _>>();
    for row in parse_bindings(response)? {
        let (Some(qid), Some(kind), Some(text)) = (
            row.get("item").and_then(|uri| qid_from_uri(uri)),
            row.get("kind"),
            row.get("text"),
        ) else {
            continue;
        };
        let Some(&index) = by_qid.get(&qid) else {
            continue;
        };
        let lang = row.get("lang").cloned().unwrap_or_default();
        let entity = &mut entities[index];
        let text = text.trim().to_string();
        if text.is_empty() {
            continue;
        }
        match kind.as_str() {
            "label" if !lang.is_empty() => {
                entity.labels.entry(lang).or_insert(text);
            }
            "alias" if !lang.is_empty() => {
                let aliases = entity.aliases.entry(lang).or_default();
                if !aliases.contains(&text) {
                    aliases.push(text);
                }
            }
            "native" => {
                if !entity.native_names.contains(&text) {
                    entity.native_names.push(text);
                }
            }
            _ => {}
        }
    }
    for entity in entities.iter_mut() {
        for aliases in entity.aliases.values_mut() {
            aliases.sort();
        }
        entity.native_names.sort();
    }
    Ok(())
}

fn run_query(
    client: &Client,
    endpoint: &str,
    query: &str,
    options: &WikidataFetchOptions,
) -> Result<Value> {
    let mut attempt = 1;
    loop {
        let outcome = client
            .post(endpoint)
            .header("Accept", "application/sparql-results+json")
            .form(&[("query", query)])
            .send()
            .and_then(|response| response.error_for_status())
            .map_err(anyhow::Error::from)
            .and_then(|response| {
                let body = response.text().map_err(anyhow::Error::from)?;
                serde_json::from_str::<Value>(&body).map_err(anyhow::Error::from)
            });
        match outcome {
            Ok(value) => return Ok(value),
            Err(error) if attempt < options.attempts => {
                thread::sleep(options.retry_backoff * 2u32.pow(attempt - 1));
                attempt += 1;
                let _ = error;
            }
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("Wikidata SPARQL request failed after {attempt} attempts")
                });
            }
        }
    }
}

/// Fetches the snapshot for `country_codes`, paging each country and pausing
/// between requests. The caller's client carries the descriptive User-Agent.
pub fn fetch_wikidata_snapshot(
    client: &Client,
    endpoint: &str,
    country_codes: &[String],
    options: &WikidataFetchOptions,
) -> Result<WikidataSnapshot> {
    if country_codes.is_empty() {
        bail!("Wikidata snapshot source declares no sparql_country_codes");
    }
    let mut entities = BTreeMap::<String, WikidataEntity>::new();
    for country_code in country_codes {
        let qid = country_qid(country_code)
            .ok_or_else(|| anyhow!("no Wikidata country QID known for {country_code}"))?;
        for page in 0..options.max_pages_per_country {
            let candidates = run_query(
                client,
                endpoint,
                &candidate_query(qid, options.page_size, page * options.page_size),
                options,
            )
            .with_context(|| format!("candidate query for {country_code} page {page}"))?;
            thread::sleep(options.request_delay);
            let candidate_qids = parse_candidate_qids(&candidates)?;
            let candidate_count = candidate_qids.len();
            let mut page_entities = Vec::new();
            if candidate_count > 0 {
                let core = run_query(client, endpoint, &core_query(&candidate_qids), options)
                    .with_context(|| format!("core query for {country_code} page {page}"))?;
                thread::sleep(options.request_delay);
                page_entities = parse_core_page(&core, country_code)?;
            }
            if !page_entities.is_empty() {
                let qids = page_entities
                    .iter()
                    .map(|entity| entity.qid.clone())
                    .collect::<Vec<_>>();
                let names = run_query(client, endpoint, &names_query(&qids), options)
                    .with_context(|| format!("names query for {country_code} page {page}"))?;
                thread::sleep(options.request_delay);
                merge_names_page(&mut page_entities, &names)?;
            }
            for entity in page_entities {
                entities.entry(entity.qid.clone()).or_insert(entity);
            }
            if candidate_count < options.page_size {
                break;
            }
        }
    }
    Ok(WikidataSnapshot {
        schema_version: WIKIDATA_SNAPSHOT_SCHEMA_VERSION,
        endpoint: endpoint.to_string(),
        languages: WIKIDATA_LANGUAGES
            .iter()
            .map(|lang| lang.to_string())
            .collect(),
        country_codes: country_codes
            .iter()
            .map(|code| code.to_ascii_uppercase())
            .collect(),
        entities: entities.into_values().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wkt_points_parse_lon_lat_order() {
        assert_eq!(
            parse_wkt_point("Point(14.4378 50.0755)"),
            Some((50.0755, 14.4378))
        );
        assert_eq!(parse_wkt_point("Point(200 10)"), None);
        assert_eq!(parse_wkt_point("not a point"), None);
    }

    #[test]
    fn latest_population_prefers_most_recent_point_in_time() {
        assert_eq!(
            latest_population("1200000|2011-01-01T00:00:00Z;1330000|2021-12-31T00:00:00Z;900000|"),
            Some(1_330_000)
        );
        assert_eq!(latest_population("5000|"), Some(5_000));
        assert_eq!(latest_population(""), None);
        assert_eq!(latest_population("abc|2020"), None);
    }

    #[test]
    fn queries_embed_country_paging_and_languages() {
        let candidates = candidate_query("Q213", 400, 800);
        assert!(candidates.contains("wd:Q213"));
        assert!(candidates.contains("LIMIT 400"));
        assert!(candidates.contains("OFFSET 800"));
        let core = core_query(&["Q1085".to_string(), "Q64".to_string()]);
        assert!(core.contains("VALUES ?item { wd:Q1085 wd:Q64 }"));
        let parsed = parse_candidate_qids(&json!({"results": {"bindings": [
            {"item": {"value": "http://www.wikidata.org/entity/Q1085"}},
            {"item": {"value": "http://www.wikidata.org/entity/Q64"}}
        ]}}))
        .unwrap();
        assert_eq!(parsed, vec!["Q1085".to_string(), "Q64".to_string()]);
        let names = names_query(&["Q1085".to_string(), "Q64".to_string()]);
        assert!(names.contains("wd:Q1085 wd:Q64"));
        assert!(names.contains("\"hu\""));
        assert_eq!(country_qid("cz"), Some("Q213"));
        assert_eq!(country_qid("ZZ"), None);
    }

    #[test]
    fn core_and_names_pages_build_entities() {
        let core = json!({"results": {"bindings": [
            {"item": {"value": "http://www.wikidata.org/entity/Q1085"},
             "coordinate": {"value": "Point(14.4378 50.0755)"},
             "sitelinks": {"value": "230"},
             "populations": {"value": "1200000|2011-01-01T00:00:00Z;1330000|2021-12-31T00:00:00Z"}},
            {"item": {"value": "http://www.wikidata.org/entity/Q99"},
             "coordinate": {"value": "garbage"},
             "sitelinks": {"value": "3"}}
        ]}});
        let mut entities = parse_core_page(&core, "cz").expect("core page");
        assert_eq!(entities.len(), 1);
        assert_eq!(entities[0].population, Some(1_330_000));
        assert_eq!(entities[0].sitelinks, 230);
        assert_eq!(entities[0].country_code, "CZ");

        let names = json!({"results": {"bindings": [
            {"item": {"value": "http://www.wikidata.org/entity/Q1085"},
             "kind": {"value": "label"}, "lang": {"value": "en"}, "text": {"value": "Prague"}},
            {"item": {"value": "http://www.wikidata.org/entity/Q1085"},
             "kind": {"value": "label"}, "lang": {"value": "cs"}, "text": {"value": "Praha"}},
            {"item": {"value": "http://www.wikidata.org/entity/Q1085"},
             "kind": {"value": "alias"}, "lang": {"value": "de"}, "text": {"value": "Prag"}},
            {"item": {"value": "http://www.wikidata.org/entity/Q1085"},
             "kind": {"value": "native"}, "lang": {"value": "cs"}, "text": {"value": "Praha"}}
        ]}});
        merge_names_page(&mut entities, &names).expect("names page");
        assert_eq!(
            entities[0].labels.get("en").map(String::as_str),
            Some("Prague")
        );
        assert_eq!(entities[0].all_names(), vec!["Prague", "Praha", "Prag"]);
    }

    #[test]
    fn snapshot_json_round_trips_sorted_by_qid() {
        let entity = |qid: &str| WikidataEntity {
            qid: qid.to_string(),
            country_code: "CZ".to_string(),
            lat: 50.0,
            lon: 14.0,
            population: None,
            sitelinks: 1,
            labels: BTreeMap::new(),
            aliases: BTreeMap::new(),
            native_names: Vec::new(),
        };
        let snapshot = WikidataSnapshot {
            schema_version: WIKIDATA_SNAPSHOT_SCHEMA_VERSION,
            endpoint: "https://example.org/sparql".to_string(),
            languages: vec!["en".to_string()],
            country_codes: vec!["CZ".to_string()],
            entities: vec![entity("Q9"), entity("Q1")],
        };
        let bytes = snapshot.to_json_bytes().expect("serialize");
        let parsed = WikidataSnapshot::from_json(&bytes).expect("parse");
        assert_eq!(parsed.entities[0].qid, "Q1");
        assert_eq!(parsed.entities[1].qid, "Q9");
        assert_eq!(bytes, parsed.to_json_bytes().expect("re-serialize"));
    }
}

//! Geometric country assignment.
//!
//! Feed metadata is a poor authority for a place's country: a GTFS feed for
//! one country routinely references stops in a neighbour (Prague in a German
//! feed, Milan in a Swiss one). This module answers "which country contains
//! this coordinate" from a vendored Natural Earth admin-0 dataset
//! (`data/reference/europe-countries.geojson`, see `data/reference/README.md`)
//! using a bounding-box prefilter, ray-casting point-in-polygon with holes,
//! and a nearest-polygon fallback for points on coasts or borders that the
//! simplified geometry misses.

use std::{collections::BTreeMap, sync::OnceLock};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;

const EMBEDDED_GEOJSON: &str = include_str!("../../../../data/reference/europe-countries.geojson");

/// Points within this distance of a country polygon (but inside none) are
/// assigned to the nearest one. Covers coasts, estuaries and simplification
/// error at borders.
pub const DEFAULT_NEAREST_TOLERANCE_M: f64 = 2_000.0;

/// When the geometry says "country B" but the feed's country A is this close,
/// the disagreement is within border-simplification noise and the feed value
/// is kept.
pub const BORDER_SLACK_M: f64 = 3_000.0;

const METERS_PER_DEGREE_LAT: f64 = 111_320.0;

type Ring = Vec<[f64; 2]>;

#[derive(Clone, Debug)]
struct Polygon {
    outer: Ring,
    holes: Vec<Ring>,
    /// min_lon, min_lat, max_lon, max_lat
    bbox: [f64; 4],
}

#[derive(Clone, Debug)]
struct CountryShape {
    code: String,
    polygons: Vec<Polygon>,
}

/// How a coordinate was matched to a country.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CountryMatchKind {
    /// Inside a country polygon.
    Inside,
    /// Outside every polygon but within tolerance of the nearest one.
    Nearest { distance_m: f64 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct CountryMatch {
    pub country_code: String,
    pub kind: CountryMatchKind,
}

/// What happened when the geometric country was compared with the feed's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CountryOutcome {
    /// Geometry agrees with the feed country.
    Confirmed,
    /// Geometry disagrees; the geometric country replaces the feed's.
    Corrected { from: String },
    /// The feed country was unknown (`ZZ`/empty); geometry filled it in.
    FilledUnknown,
    /// Geometry disagrees but the feed country is within border slack, so the
    /// feed value is kept.
    KeptFeedAtBorder { geometric: String },
    /// No polygon within tolerance (open sea, outside the dataset); the feed
    /// value is kept.
    Unresolved,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CountryDecision {
    pub country_code: String,
    pub outcome: CountryOutcome,
}

#[derive(Debug)]
pub struct CountryIndex {
    countries: Vec<CountryShape>,
}

impl CountryIndex {
    /// The dataset vendored in `data/reference/`, parsed once per process.
    pub fn embedded() -> &'static CountryIndex {
        static INDEX: OnceLock<CountryIndex> = OnceLock::new();
        INDEX.get_or_init(|| {
            CountryIndex::from_geojson(EMBEDDED_GEOJSON)
                .expect("embedded europe-countries.geojson must parse")
        })
    }

    pub fn from_geojson(raw: &str) -> Result<Self> {
        let root: Value = serde_json::from_str(raw).context("invalid country GeoJSON")?;
        let features = root
            .get("features")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("country GeoJSON has no features array"))?;
        let mut by_code = BTreeMap::<String, Vec<Polygon>>::new();
        for feature in features {
            let code = feature
                .pointer("/properties/cc")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("country feature missing properties.cc"))?
                .to_ascii_uppercase();
            let geometry = feature
                .get("geometry")
                .ok_or_else(|| anyhow!("country {code} has no geometry"))?;
            let coordinates = geometry
                .get("coordinates")
                .and_then(Value::as_array)
                .ok_or_else(|| anyhow!("country {code} has no coordinates"))?;
            let polygons = match geometry.get("type").and_then(Value::as_str) {
                Some("MultiPolygon") => coordinates.iter().collect::<Vec<_>>(),
                Some("Polygon") => vec![geometry.get("coordinates").expect("checked above")],
                other => bail!("country {code} has unsupported geometry type {other:?}"),
            };
            for polygon in polygons {
                by_code
                    .entry(code.clone())
                    .or_default()
                    .push(parse_polygon(polygon, &code)?);
            }
        }
        Ok(Self {
            countries: by_code
                .into_iter()
                .map(|(code, polygons)| CountryShape { code, polygons })
                .collect(),
        })
    }

    pub fn country_codes(&self) -> impl Iterator<Item = &str> {
        self.countries.iter().map(|country| country.code.as_str())
    }

    /// Country whose polygon contains the point, if any.
    pub fn locate(&self, lat: f64, lon: f64) -> Option<&str> {
        self.countries
            .iter()
            .find(|country| {
                country
                    .polygons
                    .iter()
                    .any(|polygon| polygon.contains(lat, lon))
            })
            .map(|country| country.code.as_str())
    }

    /// Containing country, or the nearest one within `tolerance_m`.
    pub fn resolve(&self, lat: f64, lon: f64, tolerance_m: f64) -> Option<CountryMatch> {
        if !lat.is_finite() || !lon.is_finite() {
            return None;
        }
        if let Some(code) = self.locate(lat, lon) {
            return Some(CountryMatch {
                country_code: code.to_string(),
                kind: CountryMatchKind::Inside,
            });
        }
        let mut best: Option<(f64, &str)> = None;
        for country in &self.countries {
            if let Some(distance) = country.distance_m(lat, lon, tolerance_m)
                && distance <= tolerance_m
                && best.is_none_or(|(current, _)| distance < current)
            {
                best = Some((distance, country.code.as_str()));
            }
        }
        best.map(|(distance_m, code)| CountryMatch {
            country_code: code.to_string(),
            kind: CountryMatchKind::Nearest { distance_m },
        })
    }

    /// Distance in meters from the point to the named country (0 when
    /// inside); `None` if the country is unknown or farther than `limit_m`.
    pub fn distance_to_country_m(
        &self,
        country_code: &str,
        lat: f64,
        lon: f64,
        limit_m: f64,
    ) -> Option<f64> {
        let country = self
            .countries
            .iter()
            .find(|country| country.code.eq_ignore_ascii_case(country_code))?;
        if country
            .polygons
            .iter()
            .any(|polygon| polygon.contains(lat, lon))
        {
            return Some(0.0);
        }
        country
            .distance_m(lat, lon, limit_m)
            .filter(|distance| *distance <= limit_m)
    }

    /// Compares the geometric country at a coordinate with the feed's.
    pub fn decide(&self, feed_country_code: &str, lat: f64, lon: f64) -> CountryDecision {
        let feed = feed_country_code.trim().to_ascii_uppercase();
        let feed_unknown = feed.is_empty() || feed == "ZZ";
        let Some(found) = self.resolve(lat, lon, DEFAULT_NEAREST_TOLERANCE_M) else {
            return CountryDecision {
                country_code: feed,
                outcome: CountryOutcome::Unresolved,
            };
        };
        if found.country_code == feed {
            return CountryDecision {
                country_code: feed,
                outcome: CountryOutcome::Confirmed,
            };
        }
        if feed_unknown {
            return CountryDecision {
                country_code: found.country_code,
                outcome: CountryOutcome::FilledUnknown,
            };
        }
        if matches!(found.kind, CountryMatchKind::Inside)
            && self
                .distance_to_country_m(&feed, lat, lon, BORDER_SLACK_M)
                .is_some()
        {
            return CountryDecision {
                country_code: feed,
                outcome: CountryOutcome::KeptFeedAtBorder {
                    geometric: found.country_code,
                },
            };
        }
        CountryDecision {
            country_code: found.country_code,
            outcome: CountryOutcome::Corrected { from: feed },
        }
    }
}

impl CountryShape {
    /// Minimum distance to any polygon boundary, skipping polygons whose
    /// bounding box is farther than `limit_m`.
    fn distance_m(&self, lat: f64, lon: f64, limit_m: f64) -> Option<f64> {
        let pad_lat = limit_m / METERS_PER_DEGREE_LAT;
        let pad_lon = pad_lat / lat.to_radians().cos().max(0.05);
        let mut best: Option<f64> = None;
        for polygon in &self.polygons {
            let [min_lon, min_lat, max_lon, max_lat] = polygon.bbox;
            if lon < min_lon - pad_lon
                || lon > max_lon + pad_lon
                || lat < min_lat - pad_lat
                || lat > max_lat + pad_lat
            {
                continue;
            }
            for ring in std::iter::once(&polygon.outer).chain(polygon.holes.iter()) {
                let distance = ring_distance_m(ring, lat, lon);
                best = Some(best.map_or(distance, |current| current.min(distance)));
            }
        }
        best
    }
}

impl Polygon {
    fn contains(&self, lat: f64, lon: f64) -> bool {
        let [min_lon, min_lat, max_lon, max_lat] = self.bbox;
        if lon < min_lon || lon > max_lon || lat < min_lat || lat > max_lat {
            return false;
        }
        ring_contains(&self.outer, lat, lon)
            && !self.holes.iter().any(|hole| ring_contains(hole, lat, lon))
    }
}

fn parse_polygon(value: &Value, code: &str) -> Result<Polygon> {
    let rings = value
        .as_array()
        .ok_or_else(|| anyhow!("country {code} polygon is not an array"))?;
    let mut parsed = Vec::with_capacity(rings.len());
    for ring in rings {
        let points = ring
            .as_array()
            .ok_or_else(|| anyhow!("country {code} ring is not an array"))?
            .iter()
            .map(|point| {
                let lon = point.get(0).and_then(Value::as_f64);
                let lat = point.get(1).and_then(Value::as_f64);
                lon.zip(lat)
                    .map(|(lon, lat)| [lon, lat])
                    .ok_or_else(|| anyhow!("country {code} has a malformed coordinate"))
            })
            .collect::<Result<Ring>>()?;
        parsed.push(points);
    }
    let mut parsed = parsed.into_iter();
    let outer = parsed
        .next()
        .ok_or_else(|| anyhow!("country {code} polygon has no outer ring"))?;
    let mut bbox = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for [lon, lat] in &outer {
        bbox[0] = bbox[0].min(*lon);
        bbox[1] = bbox[1].min(*lat);
        bbox[2] = bbox[2].max(*lon);
        bbox[3] = bbox[3].max(*lat);
    }
    Ok(Polygon {
        outer,
        holes: parsed.collect(),
        bbox,
    })
}

/// Ray casting; the ring may or may not repeat its first point.
fn ring_contains(ring: &[[f64; 2]], lat: f64, lon: f64) -> bool {
    let mut inside = false;
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let [xi, yi] = ring[i];
        let [xj, yj] = ring[j];
        if (yi > lat) != (yj > lat) && lon < (xj - xi) * (lat - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Distance in meters from a point to a ring's boundary, using a local
/// equirectangular projection centered on the point.
fn ring_distance_m(ring: &[[f64; 2]], lat: f64, lon: f64) -> f64 {
    let cos_lat = lat.to_radians().cos();
    let project = |[x, y]: [f64; 2]| {
        (
            (x - lon) * METERS_PER_DEGREE_LAT * cos_lat,
            (y - lat) * METERS_PER_DEGREE_LAT,
        )
    };
    let mut best = f64::MAX;
    for pair in ring.windows(2) {
        let (ax, ay) = project(pair[0]);
        let (bx, by) = project(pair[1]);
        let (dx, dy) = (bx - ax, by - ay);
        let length_sq = dx * dx + dy * dy;
        let t = if length_sq == 0.0 {
            0.0
        } else {
            (-(ax * dx + ay * dy) / length_sq).clamp(0.0, 1.0)
        };
        let (px, py) = (ax + t * dx, ay + t * dy);
        best = best.min((px * px + py * py).sqrt());
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> &'static CountryIndex {
        CountryIndex::embedded()
    }

    #[test]
    fn embedded_dataset_covers_europe() {
        let codes = index().country_codes().collect::<Vec<_>>();
        for expected in [
            "FR", "DE", "CH", "IT", "GB", "NO", "UA", "TR", "RS", "XK", "VA", "MC",
        ] {
            assert!(codes.contains(&expected), "missing {expected}");
        }
    }

    #[test]
    fn locates_major_cities() {
        let cases = [
            (50.0755, 14.4378, "CZ"), // Prague
            (52.2297, 21.0122, "PL"), // Warsaw
            (47.4979, 19.0402, "HU"), // Budapest
            (45.4642, 9.19, "IT"),    // Milan
            (48.2082, 16.3738, "AT"), // Vienna
            (46.2044, 6.1432, "CH"),  // Geneva
            (48.1351, 11.582, "DE"),  // Munich
            (59.9139, 10.7522, "NO"), // Oslo
            (51.5074, -0.1278, "GB"), // London
            (48.8566, 2.3522, "FR"),  // Paris
            (50.4501, 30.5234, "UA"), // Kyiv
            (41.0082, 28.9784, "TR"), // Istanbul
            (44.8176, 20.4569, "RS"), // Belgrade
            (41.9029, 12.4534, "VA"), // Vatican
        ];
        for (lat, lon, expected) in cases {
            assert_eq!(index().locate(lat, lon), Some(expected), "({lat}, {lon})");
        }
    }

    #[test]
    fn open_sea_is_unresolved() {
        assert_eq!(index().locate(45.0, -20.0), None);
        assert!(index().resolve(45.0, -20.0, 2_000.0).is_none());
    }

    #[test]
    fn coastal_point_snaps_to_nearest_polygon() {
        // A tiny square country; probe a point 1 km off its edge.
        let geojson = r#"{"type":"FeatureCollection","features":[
            {"type":"Feature","properties":{"cc":"AA"},"geometry":{"type":"MultiPolygon",
             "coordinates":[[[[0,0],[1,0],[1,1],[0,1],[0,0]]]]}}]}"#;
        let tiny = CountryIndex::from_geojson(geojson).expect("parse");
        // 0.009 degrees of longitude at the equator is about 1 km.
        let near = tiny.resolve(0.5, 1.009, 2_000.0).expect("near match");
        assert_eq!(near.country_code, "AA");
        assert!(matches!(near.kind, CountryMatchKind::Nearest { .. }));
        assert!(tiny.resolve(0.5, 1.05, 2_000.0).is_none());
    }

    #[test]
    fn holes_are_excluded() {
        let geojson = r#"{"type":"FeatureCollection","features":[
            {"type":"Feature","properties":{"cc":"AA"},"geometry":{"type":"Polygon",
             "coordinates":[[[0,0],[4,0],[4,4],[0,4],[0,0]],[[1,1],[3,1],[3,3],[1,3],[1,1]]]}},
            {"type":"Feature","properties":{"cc":"BB"},"geometry":{"type":"Polygon",
             "coordinates":[[[1,1],[3,1],[3,3],[1,3],[1,1]]]}}]}"#;
        let index = CountryIndex::from_geojson(geojson).expect("parse");
        assert_eq!(index.locate(2.0, 2.0), Some("BB"));
        assert_eq!(index.locate(0.5, 0.5), Some("AA"));
    }

    #[test]
    fn decide_corrects_feed_country() {
        // Prague tagged DE by a German feed.
        let decision = index().decide("DE", 50.0755, 14.4378);
        assert_eq!(decision.country_code, "CZ");
        assert_eq!(
            decision.outcome,
            CountryOutcome::Corrected {
                from: "DE".to_string()
            }
        );
        // Confirmed.
        assert_eq!(
            index().decide("FR", 48.8566, 2.3522).outcome,
            CountryOutcome::Confirmed
        );
        // Unknown feed country is filled.
        let filled = index().decide("ZZ", 48.2082, 16.3738);
        assert_eq!(filled.country_code, "AT");
        assert_eq!(filled.outcome, CountryOutcome::FilledUnknown);
        // Open sea keeps the feed value.
        let sea = index().decide("ES", 45.0, -20.0);
        assert_eq!(sea.country_code, "ES");
        assert_eq!(sea.outcome, CountryOutcome::Unresolved);
    }

    #[test]
    fn decide_keeps_feed_country_within_border_slack() {
        let geojson = r#"{"type":"FeatureCollection","features":[
            {"type":"Feature","properties":{"cc":"AA"},"geometry":{"type":"Polygon",
             "coordinates":[[[0,0],[1,0],[1,1],[0,1],[0,0]]]}},
            {"type":"Feature","properties":{"cc":"BB"},"geometry":{"type":"Polygon",
             "coordinates":[[[1,0],[2,0],[2,1],[1,1],[1,0]]]}}]}"#;
        let index = CountryIndex::from_geojson(geojson).expect("parse");
        // 0.01 degrees (~1.1 km) inside BB, feed says AA: border noise.
        let near = index.decide("AA", 0.5, 1.01);
        assert_eq!(near.country_code, "AA");
        assert!(matches!(
            near.outcome,
            CountryOutcome::KeptFeedAtBorder { .. }
        ));
        // Deep inside BB: corrected.
        let deep = index.decide("AA", 0.5, 1.5);
        assert_eq!(deep.country_code, "BB");
    }
}

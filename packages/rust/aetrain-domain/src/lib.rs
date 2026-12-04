use std::{error::Error, fmt};

use serde::{Deserialize, Serialize};

pub const DATASET_SCHEMA_VERSION: u16 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdError {
    kind: &'static str,
    value: String,
    message: &'static str,
}

impl IdError {
    fn new(kind: &'static str, value: String, message: &'static str) -> Self {
        Self {
            kind,
            value,
            message,
        }
    }
}

impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}: {}", self.kind, self.value, self.message)
    }
}

impl Error for IdError {}

fn validate_id(kind: &'static str, value: String) -> Result<String, IdError> {
    if value.is_empty() {
        return Err(IdError::new(kind, value, "must not be empty"));
    }
    if !value
        .chars()
        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
    {
        return Err(IdError::new(
            kind,
            value,
            "must contain only lowercase ascii letters, digits, and hyphens",
        ));
    }
    Ok(value)
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct CityId(String);

impl CityId {
    pub fn new(value: impl Into<String>) -> Result<Self, IdError> {
        Ok(Self(validate_id("city_id", value.into())?))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl<'de> Deserialize<'de> for CityId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct StationId(String);

impl StationId {
    pub fn new(value: impl Into<String>) -> Result<Self, IdError> {
        Ok(Self(validate_id("station_id", value.into())?))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for StationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl<'de> Deserialize<'de> for StationId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

/// Invalid geographic coordinate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeoPointError {
    pub lat: f64,
    pub lon: f64,
}

impl fmt::Display for GeoPointError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid geo point (lat {}, lon {}): must be finite, lat in [-90, 90], lon in [-180, 180]",
            self.lat, self.lon
        )
    }
}

impl Error for GeoPointError {}

/// A WGS84 coordinate. Fields are private: construct with [`GeoPoint::new`]
/// (validates the range); `Deserialize` validates too. Read via
/// [`GeoPoint::lat`] / [`GeoPoint::lon`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawGeoPoint")]
pub struct GeoPoint {
    lat: f64,
    lon: f64,
}

#[derive(Deserialize)]
struct RawGeoPoint {
    lat: f64,
    lon: f64,
}

impl GeoPoint {
    pub fn lat(&self) -> f64 {
        self.lat
    }

    pub fn lon(&self) -> f64 {
        self.lon
    }

    pub fn new(lat: f64, lon: f64) -> Result<Self, GeoPointError> {
        if lat.is_finite()
            && lon.is_finite()
            && (-90.0..=90.0).contains(&lat)
            && (-180.0..=180.0).contains(&lon)
        {
            Ok(Self { lat, lon })
        } else {
            Err(GeoPointError { lat, lon })
        }
    }
}

impl TryFrom<RawGeoPoint> for GeoPoint {
    type Error = GeoPointError;

    fn try_from(raw: RawGeoPoint) -> Result<Self, Self::Error> {
        Self::new(raw.lat, raw.lon)
    }
}

/// Transport mode of an edge. `ServiceKind::Ferry` (mode) and
/// `ServiceClass::Ferry` (product class) are intentionally distinct axes and
/// are both persisted in the runtime mode flags and in existing artifacts, so
/// they are not merged: a ferry edge carries `Ferry` in both fields.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceKind {
    Rail,
    Ferry,
}

/// Product class of an edge (see [`ServiceKind`] for why `Ferry` appears in
/// both enums).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceClass {
    Intercity,
    Regional,
    Ferry,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRef {
    pub source_id: String,
    pub raw_id: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct City {
    pub city_id: CityId,
    pub slug: String,
    pub display_name: String,
    pub country_code: String,
    pub location: GeoPoint,
    pub wikidata_qid: Option<String>,
    pub population: Option<u64>,
    pub interest_score: Option<u8>,
    pub station_ids: Vec<StationId>,
    pub aliases: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StationKind {
    MainlineRail,
    HighSpeedRail,
    AirportRail,
    SuburbanRail,
    Metro,
    Tram,
    Bus,
    Ferry,
    Platform,
    StationComplex,
    #[default]
    Unknown,
}

impl StationKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::MainlineRail => "mainline_rail",
            Self::HighSpeedRail => "high_speed_rail",
            Self::AirportRail => "airport_rail",
            Self::SuburbanRail => "suburban_rail",
            Self::Metro => "metro",
            Self::Tram => "tram",
            Self::Bus => "bus",
            Self::Ferry => "ferry",
            Self::Platform => "platform",
            Self::StationComplex => "station_complex",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StationScope {
    #[default]
    CustomerStation,
    StationPart,
    PlatformArea,
    InterchangeComplex,
    NonRailStop,
    Unknown,
}

impl StationScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::CustomerStation => "customer_station",
            Self::StationPart => "station_part",
            Self::PlatformArea => "platform_area",
            Self::InterchangeComplex => "interchange_complex",
            Self::NonRailStop => "non_rail_stop",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Station {
    pub station_id: StationId,
    pub city_id: CityId,
    pub display_name: String,
    pub location: GeoPoint,
    #[serde(default)]
    pub rail_anchor_location: Option<GeoPoint>,
    #[serde(default)]
    pub station_kind: StationKind,
    #[serde(default)]
    pub station_scope: StationScope,
    #[serde(default)]
    pub station_complex_id: Option<String>,
    pub wikidata_qid: Option<String>,
    pub uic_code: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub operators: Vec<String>,
    #[serde(default)]
    pub networks: Vec<String>,
    #[serde(default)]
    pub prominence: Option<u16>,
    pub source_refs: Vec<SourceRef>,
}

pub const SOURCE_CONFIDENCE_MAX: u8 = 100;

fn deserialize_source_confidence<'de, D>(deserializer: D) -> Result<u8, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = u8::deserialize(deserializer)?;
    if value > SOURCE_CONFIDENCE_MAX {
        return Err(serde::de::Error::custom(format!(
            "source_confidence {value} out of range 0..={SOURCE_CONFIDENCE_MAX}"
        )));
    }
    Ok(value)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TravelEdge {
    pub from_city_id: CityId,
    pub to_city_id: CityId,
    pub duration_min: u32,
    pub service_kind: ServiceKind,
    pub service_class: ServiceClass,
    pub change_count_estimate: Option<u8>,
    /// Confidence percentage, 0..=100. Enforced on deserialize.
    #[serde(deserialize_with = "deserialize_source_confidence")]
    pub source_confidence: u8,
    pub provenance: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_lowercase_city_ids() {
        let city_id = CityId::new("paris-fr").expect("valid city id");
        assert_eq!(city_id.as_str(), "paris-fr");
    }

    #[test]
    fn rejects_invalid_station_ids() {
        let err = StationId::new("Paris Nord").expect_err("expected invalid id");
        assert_eq!(
            err.to_string(),
            "station_id Paris Nord: must contain only lowercase ascii letters, digits, and hyphens"
        );
    }

    #[test]
    fn geo_point_new_validates_range_and_finiteness() {
        assert!(GeoPoint::new(48.85, 2.35).is_ok());
        assert!(GeoPoint::new(90.0, -180.0).is_ok());
        for (lat, lon) in [
            (f64::NAN, 0.0),
            (0.0, f64::INFINITY),
            (90.1, 0.0),
            (0.0, -180.1),
        ] {
            assert!(GeoPoint::new(lat, lon).is_err(), "{lat},{lon}");
        }
    }

    #[test]
    fn geo_point_deserialize_validates() {
        let ok: GeoPoint = serde_json::from_str(r#"{"lat":1.5,"lon":2.5}"#).unwrap();
        assert_eq!(ok, GeoPoint::new(1.5, 2.5).unwrap());
        assert!(serde_json::from_str::<GeoPoint>(r#"{"lat":91,"lon":0}"#).is_err());
        assert!(serde_json::from_str::<GeoPoint>(r#"{"lat":0,"lon":181}"#).is_err());
        // Round trip.
        let json = serde_json::to_string(&ok).unwrap();
        assert_eq!(serde_json::from_str::<GeoPoint>(&json).unwrap(), ok);
    }

    fn edge_json(confidence: u32) -> String {
        format!(
            r#"{{"from_city_id":"a","to_city_id":"b","duration_min":10,"service_kind":"rail","service_class":"intercity","change_count_estimate":null,"source_confidence":{confidence},"provenance":[]}}"#
        )
    }

    #[test]
    fn source_confidence_is_bounded_to_100() {
        assert!(serde_json::from_str::<TravelEdge>(&edge_json(0)).is_ok());
        assert!(serde_json::from_str::<TravelEdge>(&edge_json(100)).is_ok());
        let err = serde_json::from_str::<TravelEdge>(&edge_json(101)).unwrap_err();
        assert!(err.to_string().contains("source_confidence"));
        assert!(serde_json::from_str::<TravelEdge>(&edge_json(300)).is_err());
    }
}

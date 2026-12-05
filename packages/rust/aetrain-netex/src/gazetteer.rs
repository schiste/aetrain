//! Optional external station gazetteer for NeTEx deliveries whose stop places carry
//! no coordinates (for example the Czech CIS JR export).
//!
//! CSV with a header row and the columns `id` (or `code`), `name`, `lat`, `lon`
//! (aliases `latitude`, `longitude`, `lng`).

use std::{collections::HashMap, path::Path};

use anyhow::{Context, Result, bail};

use crate::catalog::LatLon;

#[derive(Debug, Default)]
pub struct Gazetteer {
    entries: HashMap<String, (String, LatLon)>,
}

fn column(headers: &csv::StringRecord, names: &[&str]) -> Option<usize> {
    headers
        .iter()
        .position(|header| names.contains(&header.trim().to_ascii_lowercase().as_str()))
}

impl Gazetteer {
    pub fn load(path: &Path) -> Result<Self> {
        let mut reader = csv::ReaderBuilder::new()
            .trim(csv::Trim::All)
            .from_path(path)
            .with_context(|| format!("failed to open gazetteer {}", path.display()))?;
        let headers = reader.headers()?.clone();
        let (Some(id), Some(lat), Some(lon)) = (
            column(&headers, &["id", "code"]),
            column(&headers, &["lat", "latitude"]),
            column(&headers, &["lon", "lng", "longitude"]),
        ) else {
            bail!(
                "gazetteer {} needs id|code, lat and lon columns",
                path.display()
            );
        };
        let name = column(&headers, &["name"]);
        let mut entries = HashMap::new();
        for record in reader.records() {
            let record = record?;
            let (Some(key), Some(lat), Some(lon)) = (
                record.get(id).filter(|v| !v.is_empty()),
                record.get(lat).and_then(|v| v.parse::<f64>().ok()),
                record.get(lon).and_then(|v| v.parse::<f64>().ok()),
            ) else {
                continue;
            };
            if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
                continue;
            }
            let name = name
                .and_then(|index| record.get(index))
                .unwrap_or_default()
                .to_string();
            entries.insert(key.to_string(), (name, LatLon { lat, lon }));
        }
        Ok(Self { entries })
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    /// Looks up each candidate key in order. A key is tried verbatim, by its last
    /// `:`-separated segment (`CZ:CISJR:StopPlace:CZ54212` -> `CZ54212`) and with a
    /// leading two-letter country prefix removed (`CZ54212` -> `54212`).
    pub fn locate(&self, keys: &[&str]) -> Option<(&str, LatLon)> {
        for key in keys.iter().filter(|k| !k.is_empty()) {
            let segment = key.rsplit(':').next().unwrap_or(key);
            let unprefixed = segment
                .get(..2)
                .filter(|prefix| prefix.chars().all(|c| c.is_ascii_alphabetic()))
                .and_then(|_| segment.get(2..))
                .unwrap_or(segment);
            for candidate in [key, segment, unprefixed] {
                if let Some((name, location)) = self.entries.get(candidate) {
                    return Some((name.as_str(), *location));
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_by_full_id_last_segment_or_unprefixed_code() {
        let path = std::env::temp_dir().join(format!("aetrain-gaz-{}.csv", std::process::id()));
        std::fs::write(
            &path,
            "code,name,latitude,longitude\n54212,Liberec,50.7,15.05\nX:1,Bad,95,0\nCZ99,Ninety,49.0,17.0\n",
        )
        .unwrap();
        let gazetteer = Gazetteer::load(&path).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(gazetteer.len(), 2, "out-of-range row is skipped");
        let (name, location) = gazetteer
            .locate(&["CZ:CISJR_CZPTT:StopPlace:CZ54212"])
            .unwrap();
        assert_eq!(name, "Liberec");
        assert!((location.lat - 50.7).abs() < 1e-9);
        assert!(gazetteer.locate(&["CZ:X:StopPlace:CZ99"]).is_some());
        assert!(gazetteer.locate(&["CZ:X:StopPlace:CZ00"]).is_none());
    }
}

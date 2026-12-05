//! Service classification and night detection driven by
//! `data/manifests/edge-service-rules.toml`.
//!
//! Heuristics, in order of trust (data first, names second):
//!
//! 1. A specific GTFS `route_type` decides on its own: 101 high speed, 102 /
//!    114 / 104 intercity, 103 inter-regional, 105 sleeper, 106 / 107 / 108 /
//!    116 regional, 109 suburban.
//! 2. For generic route types (2, 100, 110..=113, 115, 117, anything else) the
//!    curated night brands and then the ordered `[[class_rules]]` regexes are
//!    tried against `"<short name> <long name> <agency>"`.
//! 3. Per-feed `[[source_class_defaults]]`.
//! 4. `Regional`, the value every edge had before this existed.

use std::{collections::BTreeMap, path::Path};

use aetrain_dataset::ServicePatternRecord;
use aetrain_domain::ServiceClass;
use anyhow::{Context, Result, bail};
use regex::Regex;
use serde::Deserialize;

pub const DEFAULT_RULES_TOML: &str =
    include_str!("../../../../data/manifests/edge-service-rules.toml");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferConfig {
    pub default_min_change_minutes: u32,
    pub max_changes: u8,
    pub city_overrides: BTreeMap<String, u32>,
}

impl Default for TransferConfig {
    fn default() -> Self {
        Self {
            default_min_change_minutes: 8,
            max_changes: 2,
            city_overrides: BTreeMap::new(),
        }
    }
}

impl TransferConfig {
    pub fn min_change_minutes(&self, city_id: &str) -> u32 {
        self.city_overrides
            .get(city_id)
            .copied()
            .unwrap_or(self.default_min_change_minutes)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NightTimeRule {
    pub depart_from_hour: u32,
    pub depart_until_hour: u32,
    pub min_duration_minutes: u32,
}

#[derive(Clone, Debug)]
pub struct ServiceRules {
    pub transfer: TransferConfig,
    night_brands: Vec<String>,
    night_rule: NightTimeRule,
    class_rules: Vec<(Regex, ServiceClass)>,
    source_class_defaults: BTreeMap<String, ServiceClass>,
    source_operators: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct RulesFile {
    #[serde(default)]
    transfer: Option<TransferSection>,
    night: NightSection,
    #[serde(default)]
    class_rules: Vec<ClassRuleSection>,
    #[serde(default)]
    source_class_defaults: Vec<SourceClassSection>,
    #[serde(default)]
    source_operators: Vec<SourceOperatorSection>,
}

#[derive(Deserialize)]
struct TransferSection {
    default_min_change_minutes: u32,
    max_changes: u8,
    #[serde(default)]
    city_overrides: BTreeMap<String, u32>,
}

#[derive(Deserialize)]
struct NightSection {
    brands: Vec<String>,
    night_depart_from_hour: u32,
    night_depart_until_hour: u32,
    night_min_duration_minutes: u32,
}

#[derive(Deserialize)]
struct ClassRuleSection {
    class: ServiceClass,
    pattern: String,
}

#[derive(Deserialize)]
struct SourceClassSection {
    source_id: String,
    class: ServiceClass,
}

#[derive(Deserialize)]
struct SourceOperatorSection {
    source_id: String,
    operator: String,
}

/// What the classifier looks at for one service pattern.
#[derive(Clone, Copy, Debug, Default)]
pub struct ClassifyInput<'a> {
    pub source_id: &'a str,
    pub route_type: i16,
    pub short_name: Option<&'a str>,
    pub long_name: Option<&'a str>,
    pub agency_name: Option<&'a str>,
}

impl<'a> ClassifyInput<'a> {
    pub fn from_pattern(pattern: &'a ServicePatternRecord) -> Self {
        Self {
            source_id: &pattern.source_id,
            route_type: pattern.route_type,
            short_name: pattern.route_short_name.as_deref(),
            long_name: pattern.route_long_name.as_deref(),
            agency_name: pattern.agency_name.as_deref(),
        }
    }

    fn text(&self) -> String {
        [self.short_name, self.long_name, self.agency_name]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }
}

/// Class for a *specific* GTFS (extended) route type; `None` for generic ones
/// that need the name heuristics.
pub fn class_for_specific_route_type(route_type: i16) -> Option<ServiceClass> {
    match route_type {
        101 => Some(ServiceClass::HighSpeed),
        102 | 104 | 114 => Some(ServiceClass::Intercity),
        103 => Some(ServiceClass::InterRegional),
        105 => Some(ServiceClass::Sleeper),
        106..=108 | 116 => Some(ServiceClass::Regional),
        109 => Some(ServiceClass::Suburban),
        _ => None,
    }
}

impl ServiceRules {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        Self::from_toml_str(&text).with_context(|| format!("invalid {}", path.display()))
    }

    pub fn default_rules() -> Result<Self> {
        Self::from_toml_str(DEFAULT_RULES_TOML)
    }

    pub fn from_toml_str(text: &str) -> Result<Self> {
        let file: RulesFile = toml::from_str(text).context("failed to parse service rules")?;
        let transfer = file
            .transfer
            .map(|section| TransferConfig {
                default_min_change_minutes: section.default_min_change_minutes,
                max_changes: section.max_changes,
                city_overrides: section.city_overrides,
            })
            .unwrap_or_default();
        if file
            .night
            .brands
            .iter()
            .any(|brand| brand.trim().is_empty())
        {
            bail!("night brand entries must not be empty");
        }
        let class_rules = file
            .class_rules
            .into_iter()
            .map(|rule| {
                let regex = Regex::new(&rule.pattern)
                    .with_context(|| format!("bad class rule regex {:?}", rule.pattern))?;
                Ok((regex, rule.class))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            transfer,
            night_brands: file
                .night
                .brands
                .into_iter()
                .map(|brand| brand.to_lowercase())
                .collect(),
            night_rule: NightTimeRule {
                depart_from_hour: file.night.night_depart_from_hour,
                depart_until_hour: file.night.night_depart_until_hour,
                min_duration_minutes: file.night.night_min_duration_minutes,
            },
            class_rules,
            source_class_defaults: file
                .source_class_defaults
                .into_iter()
                .map(|entry| (entry.source_id, entry.class))
                .collect(),
            source_operators: file
                .source_operators
                .into_iter()
                .map(|entry| (entry.source_id, entry.operator))
                .collect(),
        })
    }

    /// Operator name to use when a pattern carries no agency name.
    pub fn source_operator(&self, source_id: &str) -> Option<&str> {
        self.source_operators.get(source_id).map(String::as_str)
    }

    /// True when `text` (already lowercase) contains a curated night brand as a
    /// whole word.
    pub fn text_has_night_brand(&self, text: &str) -> bool {
        self.night_brands
            .iter()
            .any(|brand| contains_whole_phrase(text, brand))
    }

    pub fn classify(&self, input: &ClassifyInput<'_>) -> ServiceClass {
        if let Some(class) = class_for_specific_route_type(input.route_type) {
            return class;
        }
        let text = input.text();
        if self.text_has_night_brand(&text) {
            return ServiceClass::Sleeper;
        }
        for (regex, class) in &self.class_rules {
            if regex.is_match(&text) {
                return *class;
            }
        }
        self.source_class_defaults
            .get(input.source_id)
            .copied()
            .unwrap_or(ServiceClass::Regional)
    }

    /// Night service per the module rules: sleeper route type or brand, or the
    /// time rule over the whole pattern (first departure to last arrival of the
    /// representative trip).
    pub fn pattern_is_night(&self, pattern: &ServicePatternRecord) -> bool {
        if pattern.route_type == 105 {
            return true;
        }
        let input = ClassifyInput::from_pattern(pattern);
        if self.text_has_night_brand(&input.text()) {
            return true;
        }
        let departure = pattern
            .stops
            .first()
            .and_then(|stop| stop.departure_seconds.or(stop.arrival_seconds));
        let arrival = pattern
            .stops
            .last()
            .and_then(|stop| stop.arrival_seconds.or(stop.departure_seconds));
        let (Some(departure), Some(arrival)) = (departure, arrival) else {
            return false;
        };
        self.time_rule_is_night(departure, arrival)
    }

    /// Time rule on service-day seconds (GTFS times may exceed 24:00:00).
    pub fn time_rule_is_night(&self, departure_seconds: u32, arrival_seconds: u32) -> bool {
        if arrival_seconds < departure_seconds {
            return false;
        }
        let duration_minutes = (arrival_seconds - departure_seconds) / 60;
        if duration_minutes <= self.night_rule.min_duration_minutes {
            return false;
        }
        let departure_hour = (departure_seconds / 3600) % 24;
        // Window wraps midnight: [from, 24) and [0, until).
        let in_window = departure_hour >= self.night_rule.depart_from_hour
            || departure_hour < self.night_rule.depart_until_hour;
        let arrives_next_day = arrival_seconds / 86_400 > departure_seconds / 86_400;
        in_window && arrives_next_day
    }
}

/// Whole-word (unicode-aware) phrase containment on lowercase text.
fn contains_whole_phrase(text: &str, phrase: &str) -> bool {
    let mut start = 0usize;
    while let Some(found) = text[start..].find(phrase) {
        let begin = start + found;
        let end = begin + phrase.len();
        let before_ok = text[..begin]
            .chars()
            .next_back()
            .is_none_or(|ch| !ch.is_alphanumeric());
        let after_ok = text[end..]
            .chars()
            .next()
            .is_none_or(|ch| !ch.is_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        start = end;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> ServiceRules {
        ServiceRules::default_rules().expect("default rules parse")
    }

    fn input<'a>(route_type: i16, short: &'a str, agency: &'a str) -> ClassifyInput<'a> {
        ClassifyInput {
            source_id: "test-gtfs",
            route_type,
            short_name: Some(short),
            long_name: None,
            agency_name: Some(agency),
        }
    }

    #[test]
    fn specific_route_types_win_over_names() {
        let rules = rules();
        // A "TER" name on a high speed route type stays high speed: data wins.
        assert_eq!(
            rules.classify(&input(101, "TER", "X")),
            ServiceClass::HighSpeed
        );
        for (route_type, expected) in [
            (102, ServiceClass::Intercity),
            (103, ServiceClass::InterRegional),
            (105, ServiceClass::Sleeper),
            (106, ServiceClass::Regional),
            (109, ServiceClass::Suburban),
            (114, ServiceClass::Intercity),
        ] {
            assert_eq!(rules.classify(&input(route_type, "", "")), expected);
        }
    }

    #[test]
    fn generic_route_types_use_name_heuristics() {
        let rules = rules();
        assert_eq!(
            rules.classify(&input(2, "TGV INOUI", "SNCF")),
            ServiceClass::HighSpeed
        );
        assert_eq!(
            rules.classify(&input(2, "ICE 79", "DB Fernverkehr")),
            ServiceClass::HighSpeed
        );
        assert_eq!(
            rules.classify(&input(2, "IC 5", "SBB")),
            ServiceClass::Intercity
        );
        assert_eq!(
            rules.classify(&input(100, "S1", "S-Bahn Zürich")),
            ServiceClass::Suburban
        );
        assert_eq!(
            rules.classify(&input(2, "Nightjet 295", "ÖBB")),
            ServiceClass::Sleeper
        );
        assert_eq!(
            rules.classify(&input(2, "RB 12", "DB Regio")),
            ServiceClass::Regional
        );
        assert_eq!(rules.classify(&input(2, "", "")), ServiceClass::Regional);
    }

    #[test]
    fn source_default_applies_only_when_nothing_else_matches() {
        let rules = rules();
        let cercanias = ClassifyInput {
            source_id: "es-renfe-cercanias-gtfs",
            route_type: 2,
            ..ClassifyInput::default()
        };
        assert_eq!(rules.classify(&cercanias), ServiceClass::Suburban);
        let named = ClassifyInput {
            short_name: Some("AVE"),
            ..cercanias
        };
        assert_eq!(rules.classify(&named), ServiceClass::HighSpeed);
    }

    #[test]
    fn night_brand_matches_whole_words_only() {
        let rules = rules();
        assert!(rules.text_has_night_brand("nightjet 295 öbb"));
        assert!(rules.text_has_night_brand("intercités de nuit paris - toulouse"));
        assert!(rules.text_has_night_brand("snälltåget"));
        assert!(!rules.text_has_night_brand("nightjetty"));
        assert!(!rules.text_has_night_brand("night bus n12"));
    }

    #[test]
    fn night_time_rule_needs_window_next_day_arrival_and_duration() {
        let rules = rules();
        let h = |hours: u32, minutes: u32| hours * 3600 + minutes * 60;
        // 22:30 -> 07:00 next day (8.5 h): night.
        assert!(rules.time_rule_is_night(h(22, 30), h(31, 0)));
        // 20:00 -> 24:30 (4.5 h): too short.
        assert!(!rules.time_rule_is_night(h(20, 0), h(24, 30)));
        // 18:00 -> 26:00 (8 h): leaves before the window.
        assert!(!rules.time_rule_is_night(h(18, 0), h(26, 0)));
        // 21:00 -> 23:50 same day but >5h impossible; 10:00 -> 18:00 day train.
        assert!(!rules.time_rule_is_night(h(10, 0), h(18, 0)));
        // 01:00 -> 08:00 same service day: window ok, no next-day arrival.
        assert!(!rules.time_rule_is_night(h(1, 0), h(8, 0)));
        // arrival before departure is malformed data.
        assert!(!rules.time_rule_is_night(h(23, 0), h(5, 0)));
    }

    #[test]
    fn transfer_config_reads_overrides() {
        let toml = DEFAULT_RULES_TOML.replace(
            "# [transfer.city_overrides]\n# \"paris-fr\" = 25",
            "[transfer.city_overrides]\n\"paris-fr\" = 25",
        );
        let rules = ServiceRules::from_toml_str(&toml).expect("parse");
        assert_eq!(rules.transfer.min_change_minutes("paris-fr"), 25);
        assert_eq!(rules.transfer.min_change_minutes("lyon-fr"), 8);
        assert_eq!(rules.transfer.max_changes, 2);
    }

    #[test]
    fn rejects_bad_regex_and_empty_brand() {
        let bad = DEFAULT_RULES_TOML.replace(
            "pattern = '\\b(ir|interregio",
            "pattern = '[unclosed|interregio",
        );
        assert!(ServiceRules::from_toml_str(&bad).is_err());
        let empty = DEFAULT_RULES_TOML.replace("\"nightjet\",", "\" \",");
        assert!(ServiceRules::from_toml_str(&empty).is_err());
    }

    #[test]
    fn source_operator_fallback_lookup() {
        let rules = rules();
        assert_eq!(rules.source_operator("sncf-fr-gtfs"), Some("SNCF"));
        assert_eq!(rules.source_operator("ch-gtfs"), None);
    }
}

//! Booking deep-link table (`data/manifests/booking-providers.toml`).
//!
//! A provider is either a *homepage* link (`prefill = false`, the safe
//! default) or a documented prefill template. The table is validated on load
//! so that an undocumented or malformed pattern cannot ship by accident:
//! https only, only the known placeholders, and `prefill` must agree with the
//! presence of a template.

use std::path::Path;

use anyhow::{Context, Result, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};

pub const DEFAULT_BOOKING_TOML: &str =
    include_str!("../../../../data/manifests/booking-providers.toml");

const PLACEHOLDERS: [&str; 4] = ["{from}", "{to}", "{date}", "{time}"];

/// Serializable provider record (what the web app receives as
/// `booking-providers.json`; match regexes stay build-side).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookingProviderExport {
    pub id: String,
    pub name: String,
    pub homepage: String,
    pub prefill: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_template: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct BookingProvidersArtifact {
    pub schema_version: u16,
    pub providers: Vec<BookingProviderExport>,
}

#[derive(Clone, Debug)]
pub struct BookingProvider {
    pub export: BookingProviderExport,
    matchers: Vec<Regex>,
}

#[derive(Clone, Debug)]
pub struct BookingTable {
    providers: Vec<BookingProvider>,
}

/// Values available to a template. Absent values make a template that needs
/// them fall back to the homepage instead of rendering an incomplete URL.
#[derive(Clone, Copy, Debug, Default)]
pub struct BookingQuery<'a> {
    pub from: Option<&'a str>,
    pub to: Option<&'a str>,
    /// `YYYY-MM-DD`
    pub date: Option<&'a str>,
    /// `HH:MM`
    pub time: Option<&'a str>,
}

#[derive(Deserialize)]
struct BookingFile {
    provider: Vec<ProviderSection>,
}

#[derive(Deserialize)]
struct ProviderSection {
    id: String,
    name: String,
    homepage: String,
    #[serde(rename = "match")]
    matches: Vec<String>,
    #[serde(default)]
    prefill: bool,
    #[serde(default)]
    url_template: Option<String>,
    #[serde(default)]
    source: String,
}

impl BookingTable {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        Self::from_toml_str(&text).with_context(|| format!("invalid {}", path.display()))
    }

    pub fn default_table() -> Result<Self> {
        Self::from_toml_str(DEFAULT_BOOKING_TOML)
    }

    pub fn from_toml_str(text: &str) -> Result<Self> {
        let file: BookingFile = toml::from_str(text).context("failed to parse booking table")?;
        let mut providers = Vec::<BookingProvider>::new();
        for section in file.provider {
            if providers.iter().any(|p| p.export.id == section.id) {
                bail!("duplicate booking provider id {}", section.id);
            }
            validate_https(&section.homepage, &section.id)?;
            if section.source.trim().is_empty() {
                bail!("provider {} must record its source of truth", section.id);
            }
            if section.matches.is_empty() {
                bail!("provider {} needs at least one match regex", section.id);
            }
            match (&section.url_template, section.prefill) {
                (Some(template), true) => {
                    validate_template(template, &section.id)?;
                }
                (None, false) => {}
                (Some(_), false) => bail!(
                    "provider {} has a url_template but prefill = false",
                    section.id
                ),
                (None, true) => bail!(
                    "provider {} sets prefill without a url_template",
                    section.id
                ),
            }
            let matchers = section
                .matches
                .iter()
                .map(|pattern| {
                    Regex::new(pattern)
                        .with_context(|| format!("provider {}: bad regex {pattern:?}", section.id))
                })
                .collect::<Result<Vec<_>>>()?;
            providers.push(BookingProvider {
                export: BookingProviderExport {
                    id: section.id,
                    name: section.name,
                    homepage: section.homepage,
                    prefill: section.prefill,
                    url_template: section.url_template,
                },
                matchers,
            });
        }
        Ok(Self { providers })
    }

    /// First provider (file order) whose regex matches the operator name.
    pub fn provider_for_operator(&self, operator: &str) -> Option<&BookingProvider> {
        self.providers
            .iter()
            .find(|provider| provider.matchers.iter().any(|m| m.is_match(operator)))
    }

    pub fn provider(&self, id: &str) -> Option<&BookingProvider> {
        self.providers.iter().find(|p| p.export.id == id)
    }

    pub fn artifact(&self) -> BookingProvidersArtifact {
        BookingProvidersArtifact {
            schema_version: 1,
            providers: self.providers.iter().map(|p| p.export.clone()).collect(),
        }
    }
}

impl BookingProvider {
    /// Booking URL for `query`: the rendered template when the provider
    /// documents one and every placeholder it uses has a value, else the
    /// homepage.
    pub fn url(&self, query: &BookingQuery<'_>) -> String {
        render_booking_url(&self.export, query)
    }
}

pub fn render_booking_url(provider: &BookingProviderExport, query: &BookingQuery<'_>) -> String {
    let Some(template) = provider
        .url_template
        .as_deref()
        .filter(|_| provider.prefill)
    else {
        return provider.homepage.clone();
    };
    let values = [
        ("{from}", query.from),
        ("{to}", query.to),
        ("{date}", query.date),
        ("{time}", query.time),
    ];
    let mut url = template.to_string();
    for (placeholder, value) in values {
        if !url.contains(placeholder) {
            continue;
        }
        match value.map(str::trim).filter(|value| !value.is_empty()) {
            Some(value) => url = url.replace(placeholder, &percent_encode(value)),
            None => return provider.homepage.clone(),
        }
    }
    url
}

/// RFC 3986 percent-encoding of everything except unreserved characters.
pub fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn validate_https(url: &str, id: &str) -> Result<()> {
    if !url.starts_with("https://") || url.contains(char::is_whitespace) {
        bail!("provider {id}: URL {url:?} must be an https URL without whitespace");
    }
    Ok(())
}

fn validate_template(template: &str, id: &str) -> Result<()> {
    validate_https(template, id)?;
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            bail!("provider {id}: unbalanced '{{' in url_template");
        };
        let placeholder = &rest[open..=open + close];
        if !PLACEHOLDERS.contains(&placeholder) {
            bail!("provider {id}: unknown placeholder {placeholder} in url_template");
        }
        rest = &rest[open + close + 1..];
    }
    if rest.contains('}') {
        bail!("provider {id}: unbalanced '}}' in url_template");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
[[provider]]
id = "demo"
name = "Demo Rail"
homepage = "https://demo.example/book"
match = ['(?i)demo rail']
prefill = true
url_template = "https://demo.example/search?o={from}&d={to}&date={date}"
source = "Test fixture only"

[[provider]]
id = "plain"
name = "Plain Rail"
homepage = "https://plain.example/"
match = ['^PR\b']
source = "Test fixture only"
"#;

    #[test]
    fn shipped_table_validates_and_is_homepage_only() {
        let table = BookingTable::default_table().expect("shipped table valid");
        let artifact = table.artifact();
        assert!(artifact.providers.len() >= 13);
        // Policy: nothing ships with a prefill pattern until it is verified.
        assert!(artifact.providers.iter().all(|p| !p.prefill));
        for expected in [
            "sncf-connect",
            "db",
            "oebb",
            "sbb",
            "trenitalia",
            "renfe",
            "ns-international",
            "sncb",
            "cfl",
            "vy",
            "vr",
            "irish-rail",
            "sj",
        ] {
            assert!(table.provider(expected).is_some(), "missing {expected}");
        }
    }

    #[test]
    fn operators_resolve_to_providers() {
        let table = BookingTable::default_table().unwrap();
        let id = |name: &str| {
            table
                .provider_for_operator(name)
                .map(|p| p.export.id.clone())
        };
        assert_eq!(id("SNCF Voyageurs").as_deref(), Some("sncf-connect"));
        assert_eq!(id("DB Fernverkehr AG").as_deref(), Some("db"));
        assert_eq!(id("ÖBB-Personenverkehr").as_deref(), Some("oebb"));
        assert_eq!(id("NS").as_deref(), Some("ns-international"));
        assert_eq!(id("SBB CFF FFS").as_deref(), Some("sbb"));
        assert_eq!(id("SJ").as_deref(), Some("sj"));
        // Anchored short names must not match inside other words.
        assert_eq!(id("Regional NSB Lines"), None);
        assert_eq!(id("Unknown Operator"), None);
    }

    #[test]
    fn renders_prefill_template_with_percent_encoding() {
        let table = BookingTable::from_toml_str(SAMPLE).unwrap();
        let provider = table.provider("demo").unwrap();
        let url = provider.url(&BookingQuery {
            from: Some("Zürich HB"),
            to: Some("Bern"),
            date: Some("2026-06-10"),
            time: None,
        });
        assert_eq!(
            url,
            "https://demo.example/search?o=Z%C3%BCrich%20HB&d=Bern&date=2026-06-10"
        );
    }

    #[test]
    fn missing_values_fall_back_to_homepage_never_partial_urls() {
        let table = BookingTable::from_toml_str(SAMPLE).unwrap();
        let provider = table.provider("demo").unwrap();
        let url = provider.url(&BookingQuery {
            from: Some("A"),
            to: Some("B"),
            date: None,
            time: None,
        });
        assert_eq!(url, "https://demo.example/book");
        assert!(!url.contains('{'));
        let plain = table.provider("plain").unwrap();
        assert_eq!(
            plain.url(&BookingQuery::default()),
            "https://plain.example/"
        );
    }

    #[test]
    fn validation_rejects_unsafe_or_inconsistent_entries() {
        let cases = [
            (
                "homepage = \"https://demo.example/book\"",
                "homepage = \"http://demo.example/book\"",
            ),
            ("{date}", "{when}"),
            ("prefill = true", "prefill = false"),
            (
                "source = \"Test fixture only\"\n\n[[provider]]",
                "source = \"\"\n\n[[provider]]",
            ),
            ("id = \"plain\"", "id = \"demo\""),
        ];
        for (from, to) in cases {
            let broken = SAMPLE.replacen(from, to, 1);
            assert!(
                BookingTable::from_toml_str(&broken).is_err(),
                "should reject replacing {from:?}"
            );
        }
    }

    #[test]
    fn percent_encode_keeps_unreserved_only() {
        assert_eq!(percent_encode("a-b_c.d~e"), "a-b_c.d~e");
        assert_eq!(percent_encode("a b/c&d"), "a%20b%2Fc%26d");
    }
}

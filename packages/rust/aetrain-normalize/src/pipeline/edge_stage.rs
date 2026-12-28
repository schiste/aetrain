use super::*;

use crate::booking::{BookingProvidersArtifact, BookingTable};
use crate::edge_enrichment::{EnrichmentStats, enrich_edges};
use crate::service_rules::ServiceRules;
use aetrain_dataset::EdgeDetailArtifact;

pub(crate) const EDGE_SERVICE_RULES_FILE: &str = "edge-service-rules.toml";
pub(crate) const BOOKING_PROVIDERS_FILE: &str = "booking-providers.toml";

/// Side artifacts produced by the edge enrichment stage.
#[derive(Clone, Debug)]
pub(crate) struct EdgeEnrichmentArtifacts {
    pub(crate) details: EdgeDetailArtifact,
    pub(crate) booking: BookingProvidersArtifact,
}

/// Loads the rules/booking manifests next to the source manifest, falling back
/// to the copies compiled into the binary (tests, ad-hoc runs).
pub(crate) fn load_enrichment_manifests(
    manifest_dir: &Path,
) -> Result<(ServiceRules, BookingTable)> {
    let rules_path = manifest_dir.join(EDGE_SERVICE_RULES_FILE);
    let rules = if rules_path.exists() {
        ServiceRules::load(&rules_path)?
    } else {
        ServiceRules::default_rules()?
    };
    let booking_path = manifest_dir.join(BOOKING_PROVIDERS_FILE);
    let booking = if booking_path.exists() {
        BookingTable::load(&booking_path)?
    } else {
        BookingTable::default_table()?
    };
    Ok((rules, booking))
}

/// Fills in itinerary attributes on the canonical edges (see
/// `edge_enrichment`) and returns the lazily loaded side artifacts.
pub(crate) fn enrich_build_artifacts(
    manifest_dir: &Path,
    artifacts: &mut AdapterBuildArtifacts,
) -> Result<(EdgeEnrichmentArtifacts, EnrichmentStats)> {
    let (rules, booking) = load_enrichment_manifests(manifest_dir)?;
    let output = enrich_edges(
        &artifacts.canonical.edges,
        &artifacts.services.patterns,
        &rules,
        &booking,
    );
    artifacts.canonical.edges = output.edges;
    Ok((
        EdgeEnrichmentArtifacts {
            details: output.details,
            booking: booking.artifact(),
        },
        output.stats,
    ))
}

pub(crate) fn write_edge_enrichment_artifacts(
    output_dir: &Path,
    artifacts: &EdgeEnrichmentArtifacts,
) -> Result<()> {
    write_json_compact(&output_dir.join("edge-details.json"), &artifacts.details)?;
    write_json(
        &output_dir.join("booking-providers.json"),
        &artifacts.booking,
    )?;
    Ok(())
}

/// Re-derives the itinerary attributes of an already exported web artifact
/// directory (`edges.json` + chunked `services/`), rewriting `edges.json`
/// (compact) and adding `edge-details.json` / `booking-providers.json`.
///
/// This is the `aetrain-pipeline enrich-edges` command: it lets a checked-in
/// dataset pick up new rules or booking tables without refetching GTFS. Fields
/// that need data the artifacts do not carry (agency names, weekday
/// departures) stay unknown until the next full build regenerates the service
/// patterns.
pub fn enrich_web_artifact_dir(data_dir: &Path, manifest_dir: &Path) -> Result<EnrichmentStats> {
    use aetrain_domain::TravelEdge;

    // Enrichment also accepts minimal manifests without export metadata.
    #[derive(Deserialize)]
    struct Services {
        chunks: Vec<Chunk>,
        total_pattern_count: Option<usize>,
    }
    #[derive(Deserialize)]
    struct Chunk {
        file: String,
        pattern_count: Option<usize>,
    }

    let edges: Vec<TravelEdge> = read_json(&data_dir.join("edges.json"))?;
    let manifest: Services = read_json(&data_dir.join("services.manifest.json"))?;
    let mut patterns = Vec::new();
    for chunk in manifest.chunks {
        patterns.extend(read_chunk::<ServicePatternRecord>(
            data_dir,
            &chunk.file,
            chunk.pattern_count,
        )?);
    }
    if let Some(total) = manifest.total_pattern_count
        && total != patterns.len()
    {
        bail!(
            "services manifest declares {total} patterns but chunks contain {}",
            patterns.len()
        );
    }
    let (rules, booking) = load_enrichment_manifests(manifest_dir)?;
    let output = enrich_edges(&edges, &patterns, &rules, &booking);
    write_json(
        &data_dir.join("edges.json"),
        &crate::edge_enrichment::compact_edges_for_boot(&output.edges),
    )?;
    write_edge_enrichment_artifacts(
        data_dir,
        &EdgeEnrichmentArtifacts {
            details: output.details,
            booking: booking.artifact(),
        },
    )?;
    Ok(output.stats)
}

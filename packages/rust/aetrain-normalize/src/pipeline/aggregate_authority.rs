use super::*;

/// Read-only context for [`apply_aggregate_rail_geometry_authority`].
pub(super) struct AggregateGeometryAuthorityContext<'a> {
    pub(super) cities: &'a [City],
    pub(super) edges: &'a [aetrain_domain::TravelEdge],
    pub(super) inputs: &'a [AggregateTargetInput],
    pub(super) manifest: &'a SourceManifest,
    pub(super) authority_registry: Option<&'a GeometryAuthorityRegistry>,
    pub(super) aggregate_source_id: &'a str,
}

pub(super) fn apply_aggregate_rail_geometry_authority(
    edge_geometries: &mut EdgeGeometryArtifact,
    context: AggregateGeometryAuthorityContext<'_>,
    issues: &mut Vec<NormalizationIssue>,
) -> Result<u64> {
    let AggregateGeometryAuthorityContext {
        cities,
        edges,
        inputs,
        manifest,
        authority_registry,
        aggregate_source_id,
    } = context;
    let Some((rail_geometry_source_id, rail_geometry_network)) =
        load_aggregate_rail_geometry_network(inputs, manifest, authority_registry)?
    else {
        return Ok(0);
    };
    let cities_by_id = cities
        .iter()
        .map(|city| (city.city_id.clone(), city))
        .collect::<BTreeMap<_, _>>();
    let mut repaired_count = 0;
    let mut provenance = Vec::new();
    provenance.push(format!("geometry:{rail_geometry_source_id}"));
    let edge_by_id = edges
        .iter()
        .map(|edge| ((edge.from_city_id.clone(), edge.to_city_id.clone()), edge))
        .collect::<BTreeMap<_, _>>();

    for geometry in &mut edge_geometries.geometries {
        if geometry.source == EdgeGeometrySource::InfrastructureGraphFallback {
            continue;
        }
        if geometry
            .provenance
            .iter()
            .any(|entry| entry == INVALID_RAILWAY_GEOMETRY_REJECTED_PROVENANCE)
        {
            continue;
        }
        let Some(from_city) = cities_by_id.get(&geometry.from_city_id) else {
            continue;
        };
        let Some(to_city) = cities_by_id.get(&geometry.to_city_id) else {
            continue;
        };
        if !authority_registry_supports_route(
            authority_registry,
            &rail_geometry_source_id,
            &from_city.country_code,
            &to_city.country_code,
        ) {
            continue;
        }
        if !authority_registry_allows_route_repair(
            authority_registry,
            &rail_geometry_source_id,
            &geometry.from_city_id,
            &geometry.to_city_id,
            &rail_geometry_network,
            from_city.location,
            to_city.location,
        ) {
            continue;
        }
        let Some(points) =
            rail_geometry_network.route_polyline(from_city.location, to_city.location)
        else {
            continue;
        };
        if points.len() < 2 || crate::geo::polyline_is_degenerate(&points) {
            continue;
        }
        let points_e5 = points
            .into_iter()
            .map(scale_geo_point_e5_for_pipeline)
            .collect::<Vec<_>>();
        let metrics = route_geometry_metrics(
            &points_e5,
            from_city.location,
            to_city.location,
            edge_by_id
                .get(&(geometry.from_city_id.clone(), geometry.to_city_id.clone()))
                .map(|edge| edge.duration_min),
        );
        if !route_geometry_distance_metrics_are_plausible(
            metrics.geometry_meters,
            metrics.direct_meters,
        ) || route_geometry_speed_is_physically_impossible(&metrics)
        {
            continue;
        }

        geometry.points = points_e5;
        geometry.source = EdgeGeometrySource::InfrastructureGraphFallback;
        merge_string_vec(&mut geometry.provenance, &provenance);
        repaired_count += 1;
    }

    if repaired_count > 0 {
        issues.push(NormalizationIssue {
            severity: crate::IssueSeverity::Info,
            source_id: aggregate_source_id.to_string(),
            entity_ref: "edge-geometries".to_string(),
            message: format!(
                "repaired {repaired_count} aggregate route geometries using {rail_geometry_source_id}"
            ),
        });
    }

    Ok(repaired_count)
}

pub(super) fn load_aggregate_rail_geometry_network(
    inputs: &[AggregateTargetInput],
    manifest: &SourceManifest,
    authority_registry: Option<&GeometryAuthorityRegistry>,
) -> Result<Option<(String, RailGeometryNetwork)>> {
    let Some(authority_registry) = authority_registry else {
        return Ok(None);
    };
    let rail_geometry_sources = manifest
        .sources
        .iter()
        .filter(|source| source.role.as_deref() == Some("rail_geometry"))
        .map(|source| (source.id.as_str(), source))
        .collect::<BTreeMap<_, _>>();
    let allowed_source_ids = authority_registry
        .countries
        .iter()
        .filter_map(|entry| entry.source_id.as_ref().cloned())
        .chain(
            authority_registry
                .corridors
                .iter()
                .filter_map(|entry| entry.source_id.as_ref().cloned()),
        )
        .collect::<BTreeSet<_>>();

    for (input, artifact) in inputs.iter().flat_map(|input| {
        input
            .manifest
            .source_artifacts
            .iter()
            .map(move |artifact| (input, artifact))
    }) {
        if !allowed_source_ids.contains(&artifact.source_id) {
            continue;
        }
        let Some(_source_definition) = rail_geometry_sources.get(artifact.source_id.as_str())
        else {
            continue;
        };
        let path =
            resolve_pipeline_source_artifact_path(artifact, &input.manifest.outputs.target_root);
        let Some(loader) = authority_loader_for_source_id(authority_registry, &artifact.source_id)
        else {
            continue;
        };
        let network = RailGeometryNetwork::load_with_loader(&path, &loader).with_context(|| {
            format!(
                "failed to load aggregate rail geometry authority {} from {}",
                artifact.source_id,
                path.display()
            )
        })?;
        return Ok(Some((artifact.source_id.clone(), network)));
    }

    Ok(None)
}

pub(super) fn load_aggregate_promoted_country_authority_networks(
    inputs: &[AggregateTargetInput],
    manifest: &SourceManifest,
    authority_registry: Option<&GeometryAuthorityRegistry>,
) -> Result<BTreeMap<String, RailGeometryNetwork>> {
    let Some(authority_registry) = authority_registry else {
        return Ok(BTreeMap::new());
    };
    let rail_geometry_sources = manifest
        .sources
        .iter()
        .filter(|source| source.role.as_deref() == Some("rail_geometry"))
        .map(|source| (source.id.as_str(), source))
        .collect::<BTreeMap<_, _>>();
    let promoted_country_sources = authority_registry
        .countries
        .iter()
        .filter(|entry| entry.status.is_promoted())
        .filter_map(|entry| {
            Some((
                entry.source_id.as_ref()?.clone(),
                entry.loader.as_ref()?.clone(),
            ))
        })
        .collect::<BTreeMap<_, _>>();
    let mut networks = BTreeMap::new();

    for (input, artifact) in inputs.iter().flat_map(|input| {
        input
            .manifest
            .source_artifacts
            .iter()
            .map(move |artifact| (input, artifact))
    }) {
        let Some(loader) = promoted_country_sources.get(&artifact.source_id) else {
            continue;
        };
        let Some(_source_definition) = rail_geometry_sources.get(artifact.source_id.as_str())
        else {
            continue;
        };
        let path =
            resolve_pipeline_source_artifact_path(artifact, &input.manifest.outputs.target_root);
        let network = RailGeometryNetwork::load_with_loader(&path, loader).with_context(|| {
            format!(
                "failed to load aggregate promoted authority {} from {}",
                artifact.source_id,
                path.display()
            )
        })?;
        networks
            .entry(artifact.source_id.clone())
            .or_insert(network);
    }

    Ok(networks)
}

pub(super) fn authority_loader_for_source_id(
    authority_registry: &GeometryAuthorityRegistry,
    source_id: &str,
) -> Option<GeometryAuthorityLoader> {
    authority_registry
        .sources
        .iter()
        .find_map(|entry| (entry.source_id == source_id).then(|| entry.loader.clone()))
        .or_else(|| {
            authority_registry
                .countries
                .iter()
                .find_map(|entry| {
                    (entry.source_id.as_deref() == Some(source_id))
                        .then(|| entry.loader.as_ref().cloned())
                        .flatten()
                })
                .or_else(|| {
                    authority_registry.corridors.iter().find_map(|entry| {
                        (entry.source_id.as_deref() == Some(source_id))
                            .then(|| entry.loader.as_ref().cloned())
                            .flatten()
                    })
                })
        })
}

pub(super) fn authority_registry_supports_route(
    authority_registry: Option<&GeometryAuthorityRegistry>,
    source_id: &str,
    from_country_code: &str,
    to_country_code: &str,
) -> bool {
    let Some(authority_registry) = authority_registry else {
        return false;
    };

    if from_country_code == to_country_code {
        return authority_registry
            .country(from_country_code)
            .is_some_and(|entry| {
                entry.status.is_promoted() && country_authority_has_source_id(entry, source_id)
            });
    }

    authority_registry
        .corridor(from_country_code, to_country_code)
        .is_some_and(|entry| {
            entry.status.is_promoted() && entry.source_id.as_deref() == Some(source_id)
        })
}

pub(super) fn authority_registry_allows_route_repair(
    authority_registry: Option<&GeometryAuthorityRegistry>,
    source_id: &str,
    from_city_id: &aetrain_domain::CityId,
    to_city_id: &aetrain_domain::CityId,
    rail_geometry_network: &RailGeometryNetwork,
    from_location: GeoPoint,
    to_location: GeoPoint,
) -> bool {
    let Some(authority_registry) = authority_registry else {
        return true;
    };
    let Some(policy) = authority_registry.route_policy(source_id, from_city_id, to_city_id) else {
        return true;
    };
    match policy.action {
        GeometryAuthorityRoutePolicyAction::SuppressAuthorityUntilTopologyFixed => false,
        GeometryAuthorityRoutePolicyAction::TightenAuthorityFootprint => {
            let max_snap_distance_m = policy.max_snap_distance_m.unwrap_or(500);
            rail_geometry_network
                .route_snap_candidates(from_location)
                .first()
                .is_some_and(|(_, distance)| *distance <= max_snap_distance_m)
                && rail_geometry_network
                    .route_snap_candidates(to_location)
                    .first()
                    .is_some_and(|(_, distance)| *distance <= max_snap_distance_m)
        }
    }
}

pub(super) fn resolve_pipeline_source_artifact_path(
    artifact: &PipelineSourceArtifact,
    target_root: &str,
) -> PathBuf {
    let local_path = PathBuf::from(&artifact.local_path);
    if local_path.is_absolute() {
        return local_path;
    }

    let target_relative = PathBuf::from(target_root).join(&local_path);
    if target_relative.exists() {
        return target_relative;
    }

    if local_path.exists() {
        return local_path;
    }

    target_relative
}

pub(super) fn scale_geo_point_e5_for_pipeline(point: GeoPoint) -> PolylinePointE5 {
    PolylinePointE5 {
        lat_e5: (point.lat() * 100_000.0).round() as i32,
        lon_e5: (point.lon() * 100_000.0).round() as i32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetrain_dataset::{
        EdgeGeometryArtifact, EdgeGeometryRecord, EdgeGeometrySource, PolylinePointE5,
    };
    use aetrain_domain::{City, CityId, TravelEdge};

    #[test]
    fn quality_report_applies_promoted_authority_gates() {
        let paris = City {
            city_id: CityId::new("paris-fr").expect("valid city id"),
            slug: "paris".to_string(),
            display_name: "Paris".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(48.8566, 2.3522),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let lyon = City {
            city_id: CityId::new("lyon-fr").expect("valid city id"),
            slug: "lyon".to_string(),
            display_name: "Lyon".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(45.7640, 4.8357),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let edges = vec![TravelEdge {
            from_city_id: paris.city_id.clone(),
            to_city_id: lyon.city_id.clone(),
            duration_min: 120,
            service_kind: ServiceKind::Rail,
            service_class: ServiceClass::Intercity,
            change_count_estimate: Some(0),
            itinerary: Default::default(),
            source_confidence: 100,
            provenance: vec!["sncf-fr-gtfs:FR:test".to_string()],
        }];
        let edge_geometries = EdgeGeometryArtifact {
            geometries: vec![EdgeGeometryRecord {
                from_city_id: paris.city_id.clone(),
                to_city_id: lyon.city_id.clone(),
                points: vec![
                    scale_geo_point_e5_for_pipeline(paris.location),
                    scale_geo_point_e5_for_pipeline(lyon.location),
                ],
                source: EdgeGeometrySource::StraightLineFallback,
                provenance: vec!["sncf-fr-gtfs:FR:test".to_string()],
            }],
        };
        let registry = GeometryAuthorityRegistry {
            dataset_id: "test-authorities".to_string(),
            schema_version: 1,
            description: "test".to_string(),
            sources: Vec::new(),
            countries: vec![crate::CountryGeometryAuthorityDefinition {
                country_code: "FR".to_string(),
                source_id: Some("sncf-fr-rfn-lines".to_string()),
                source_ids: Vec::new(),
                loader: Some(GeometryAuthorityLoader::SncfRfnGeojson),
                status: GeometryAuthorityStatus::ProductionReady,
                customer_facing: false,
                max_promoted_station_attachment_gap_count: Some(0),
                max_promoted_topology_no_route_gap_count: Some(0),
                max_promoted_rejected_implausible_authority_detour_count: Some(0),
                notes: None,
            }],
            corridors: Vec::new(),
            route_policies: Vec::new(),
        };

        let report = build_quality_report(QualityReportInputs {
            cities: &[paris, lyon],
            stations: &[],
            edges: &edges,
            edge_geometries: &edge_geometries,
            services: &ServicePatternArtifact::default(),
            station_mappings: None,
            plain_name_fallback_gap_registry_candidates: &[],
            quarantined_fallback_gap_cities: &[],
            quarantined_authoritative_zero_edge_cities: &[],
            quarantined_promoted_attachment_gap_cities: &[],
            counters: &BTreeMap::new(),
            duplicate_count: 0,
            authority_registry: Some(&registry),
            registry_source_coverage: None,
            complete_registry_country_codes: &[],
            source_artifacts: &[],
            target_root: Path::new("."),
            cross_border_gate_mode: crate::CrossBorderGateMode::Off,
            expected_cross_border_corridors: &[],
        });

        assert_eq!(report.country_geometry_authorities.len(), 1);
        assert_eq!(
            report.country_geometry_authorities[0].missing_domestic_authority_count,
            1
        );
        assert_eq!(
            report.country_geometry_authorities[0].max_promoted_station_attachment_gap_count,
            Some(0)
        );
        assert_eq!(
            report
                .gate_results
                .iter()
                .find(|gate| gate.metric == "promoted_domestic_authority_gap_count")
                .expect("promoted domestic gate")
                .status,
            "fail"
        );
        assert_eq!(
            report.promoted_domestic_authority_gap_details[0].authority_gap_reason,
            "authority_station_attachment_gap"
        );
        assert_eq!(
            report
                .gate_results
                .iter()
                .find(|gate| gate.metric == "promoted_station_attachment_gap_count")
                .expect("promoted station attachment gate")
                .status,
            "fail"
        );
        assert_eq!(
            report
                .gate_results
                .iter()
                .find(|gate| gate.metric == "promoted_topology_no_route_gap_count")
                .expect("promoted topology no-route gate")
                .status,
            "pass"
        );
        assert_eq!(
            report
                .gate_results
                .iter()
                .find(|gate| gate.metric == "country_fr_promoted_station_attachment_gap_count")
                .expect("country policy gate")
                .status,
            "fail"
        );
    }

    #[test]
    fn reject_foreign_domestic_feed_leakage_keeps_domestic_backed_edge() {
        let nogent = City {
            city_id: CityId::new("nogent-sur-seine-fr").expect("valid city id"),
            slug: "nogent-sur-seine".to_string(),
            display_name: "Nogent Sur Seine".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(48.4978, 3.4937),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let romilly = City {
            city_id: CityId::new("romilly-sur-seine-fr").expect("valid city id"),
            slug: "romilly-sur-seine".to_string(),
            display_name: "Romilly Sur Seine".to_string(),
            country_code: "FR".to_string(),
            location: crate::test_util::point(48.5144, 3.7289),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let mut edges = vec![TravelEdge {
            from_city_id: nogent.city_id.clone(),
            to_city_id: romilly.city_id.clone(),
            duration_min: 10,
            service_kind: ServiceKind::Rail,
            service_class: ServiceClass::Regional,
            change_count_estimate: Some(0),
            itinerary: Default::default(),
            source_confidence: 100,
            provenance: vec![
                "ch-gtfs:91-50-C-j26-1".to_string(),
                "sncf-fr-gtfs:OCESN87118158".to_string(),
            ],
        }];
        let mut edge_geometries = EdgeGeometryArtifact {
            geometries: vec![EdgeGeometryRecord {
                from_city_id: nogent.city_id.clone(),
                to_city_id: romilly.city_id.clone(),
                points: vec![
                    scale_geo_point_e5_for_pipeline(nogent.location),
                    scale_geo_point_e5_for_pipeline(romilly.location),
                ],
                source: EdgeGeometrySource::StraightLineFallback,
                provenance: vec![
                    "ch-gtfs:91-50-C-j26-1".to_string(),
                    "sncf-fr-gtfs:OCESN87118158".to_string(),
                ],
            }],
        };
        let mut issues = Vec::new();

        let rejected = reject_foreign_domestic_feed_leakage(
            &mut edges,
            &mut edge_geometries,
            &[nogent, romilly],
            "europe-validated",
            &mut issues,
        );

        assert_eq!(rejected, 0);
        assert_eq!(edges.len(), 1);
        assert_eq!(edge_geometries.geometries.len(), 1);
        assert!(issues.is_empty());
    }

    fn leakage_city(id: &str, country: &str, lat: f64, lon: f64) -> City {
        City {
            city_id: CityId::new(id).expect("valid city id"),
            slug: id.to_string(),
            display_name: id.to_string(),
            country_code: country.to_string(),
            location: crate::test_util::point(lat, lon),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        }
    }

    fn leakage_edge(from: &City, to: &City, provenance: &str) -> TravelEdge {
        TravelEdge {
            from_city_id: from.city_id.clone(),
            to_city_id: to.city_id.clone(),
            duration_min: 10,
            service_kind: ServiceKind::Rail,
            service_class: ServiceClass::Regional,
            change_count_estimate: Some(0),
            itinerary: Default::default(),
            source_confidence: 100,
            provenance: vec![provenance.to_string()],
        }
    }

    #[test]
    fn foreign_feed_edge_where_domestic_feed_serves_neither_city_is_kept() {
        // DB serves the Außerfernbahn in Tirol; no ÖBB edge reaches it.
        let lermoos = leakage_city("lermoos-at", "AT", 47.4054, 10.8786);
        let ehrwald = leakage_city("ehrwald-at", "AT", 47.4000, 10.9200);
        // Leonding is served by ÖBB: DELFI's copy of the Westbahn hop is leakage.
        let linz = leakage_city("linz-at", "AT", 48.2900, 14.2900);
        let leonding = leakage_city("leonding-at", "AT", 48.2740, 14.2539);
        let mut edges = vec![
            leakage_edge(&lermoos, &ehrwald, "de-delfi-gtfs:RB-6"),
            leakage_edge(&leonding, &linz, "de-delfi-gtfs:WB"),
            // An ÖBB edge makes AT a country with its own feed.
            leakage_edge(&linz, &leonding, "at-oebb-gtfs:R-1"),
        ];
        let mut edge_geometries = EdgeGeometryArtifact {
            geometries: Vec::new(),
        };
        let mut issues = Vec::new();

        let rejected = reject_foreign_domestic_feed_leakage(
            &mut edges,
            &mut edge_geometries,
            &[
                lermoos.clone(),
                ehrwald.clone(),
                linz.clone(),
                leonding.clone(),
            ],
            "europe-validated",
            &mut issues,
        );

        assert_eq!(rejected, 1);
        assert!(
            edges
                .iter()
                .any(|edge| edge.from_city_id == lermoos.city_id
                    && edge.to_city_id == ehrwald.city_id)
        );
        assert!(
            !edges.iter().any(
                |edge| edge.from_city_id == leonding.city_id && edge.to_city_id == linz.city_id
            )
        );
    }

    #[test]
    fn reject_foreign_cross_border_feed_leakage_removes_edge_and_geometry() {
        let amsterdam = City {
            city_id: CityId::new("amsterdam-nl").expect("valid city id"),
            slug: "amsterdam".to_string(),
            display_name: "Amsterdam".to_string(),
            country_code: "NL".to_string(),
            location: crate::test_util::point(52.3676, 4.9041),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let offenburg = City {
            city_id: CityId::new("offenburg-de").expect("valid city id"),
            slug: "offenburg".to_string(),
            display_name: "Offenburg".to_string(),
            country_code: "DE".to_string(),
            location: crate::test_util::point(48.4734, 7.9498),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let mut edges = vec![TravelEdge {
            from_city_id: amsterdam.city_id.clone(),
            to_city_id: offenburg.city_id.clone(),
            duration_min: 360,
            service_kind: ServiceKind::Rail,
            service_class: ServiceClass::Intercity,
            change_count_estimate: Some(0),
            itinerary: Default::default(),
            source_confidence: 100,
            provenance: vec!["ch-gtfs:test".to_string()],
        }];
        // Neither NL nor DE has its own feed yet: the CH feed is the only
        // evidence for this hop and it is kept.
        let mut uncovered_edges = edges.clone();
        let rejected = reject_foreign_cross_border_feed_leakage(
            &mut uncovered_edges,
            &mut EdgeGeometryArtifact::default(),
            &[amsterdam.clone(), offenburg.clone()],
            "europe-validated",
            &mut Vec::new(),
        );
        assert_eq!(rejected, 0);
        assert_eq!(uncovered_edges.len(), 1);
        // Once the Dutch feed is in the build, its own border services are
        // authoritative and the CH feed's hop is leakage.
        let dutch_edge = TravelEdge {
            from_city_id: offenburg.city_id.clone(),
            to_city_id: amsterdam.city_id.clone(),
            provenance: vec!["nl-ovapi-gtfs:test".to_string()],
            ..edges[0].clone()
        };
        edges.push(dutch_edge.clone());
        let mut edge_geometries = EdgeGeometryArtifact {
            geometries: vec![EdgeGeometryRecord {
                from_city_id: amsterdam.city_id.clone(),
                to_city_id: offenburg.city_id.clone(),
                points: vec![
                    scale_geo_point_e5_for_pipeline(amsterdam.location),
                    scale_geo_point_e5_for_pipeline(offenburg.location),
                ],
                source: EdgeGeometrySource::StraightLineFallback,
                provenance: vec!["ch-gtfs:test".to_string()],
            }],
        };
        let mut issues = Vec::new();

        let rejected = reject_foreign_cross_border_feed_leakage(
            &mut edges,
            &mut edge_geometries,
            &[amsterdam, offenburg],
            "europe-validated",
            &mut issues,
        );

        assert_eq!(rejected, 1);
        assert_eq!(edges, vec![dutch_edge]);
        assert!(edge_geometries.geometries.is_empty());
        assert_eq!(issues.len(), 1);
    }

    #[test]
    fn reject_impossible_edge_speeds_removes_edge_and_geometry() {
        let madrid = City {
            city_id: CityId::new("madrid-es").expect("valid city id"),
            slug: "madrid".to_string(),
            display_name: "Madrid".to_string(),
            country_code: "ES".to_string(),
            location: crate::test_util::point(40.4168, -3.7038),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let leon = City {
            city_id: CityId::new("leon-es").expect("valid city id"),
            slug: "leon".to_string(),
            display_name: "Leon".to_string(),
            country_code: "ES".to_string(),
            location: crate::test_util::point(42.5987, -5.5671),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let mut edges = vec![TravelEdge {
            from_city_id: madrid.city_id.clone(),
            to_city_id: leon.city_id.clone(),
            duration_min: 20,
            service_kind: ServiceKind::Rail,
            service_class: ServiceClass::Intercity,
            change_count_estimate: Some(0),
            itinerary: Default::default(),
            source_confidence: 100,
            provenance: vec!["es-renfe-mainline-gtfs:test".to_string()],
        }];
        let mut edge_geometries = EdgeGeometryArtifact {
            geometries: vec![EdgeGeometryRecord {
                from_city_id: madrid.city_id.clone(),
                to_city_id: leon.city_id.clone(),
                points: vec![
                    scale_geo_point_e5_for_pipeline(madrid.location),
                    scale_geo_point_e5_for_pipeline(leon.location),
                ],
                source: EdgeGeometrySource::StraightLineFallback,
                provenance: vec!["es-renfe-mainline-gtfs:test".to_string()],
            }],
        };
        let mut issues = Vec::new();

        let stats = reject_impossible_edge_speeds(
            &mut edges,
            &mut edge_geometries,
            &[madrid, leon],
            &PlausibleLinkDurations::default(),
            "europe-validated",
            &mut issues,
        );

        assert_eq!(stats.rejected_count, 1);
        assert_eq!(stats.repaired_count, 0);
        assert!(edges.is_empty());
        assert!(edge_geometries.geometries.is_empty());
        assert_eq!(issues.len(), 1);
    }

    #[test]
    fn reject_invalid_gtfs_shape_geometries_downgrades_to_straight_line() {
        let gibaja = City {
            city_id: CityId::new("gibaja-es").expect("valid city id"),
            slug: "gibaja".to_string(),
            display_name: "Gibaja".to_string(),
            country_code: "ES".to_string(),
            location: crate::test_util::point(43.3161, -3.4387),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let udalla = City {
            city_id: CityId::new("udalla-es").expect("valid city id"),
            slug: "udalla".to_string(),
            display_name: "Udalla".to_string(),
            country_code: "ES".to_string(),
            location: crate::test_util::point(43.2662, -3.4295),
            wikidata_qid: None,
            population: None,
            interest_score: None,
            station_ids: Vec::new(),
            aliases: Vec::new(),
        };
        let edges = vec![TravelEdge {
            from_city_id: gibaja.city_id.clone(),
            to_city_id: udalla.city_id.clone(),
            duration_min: 3,
            service_kind: ServiceKind::Rail,
            service_class: ServiceClass::Regional,
            change_count_estimate: Some(0),
            itinerary: Default::default(),
            source_confidence: 100,
            provenance: vec!["es-renfe-mainline-gtfs:test".to_string()],
        }];
        let mut edge_geometries = EdgeGeometryArtifact {
            geometries: vec![EdgeGeometryRecord {
                from_city_id: gibaja.city_id.clone(),
                to_city_id: udalla.city_id.clone(),
                points: vec![
                    scale_geo_point_e5_for_pipeline(gibaja.location),
                    PolylinePointE5 {
                        lat_e5: 4_350_000,
                        lon_e5: -320_000,
                    },
                    scale_geo_point_e5_for_pipeline(udalla.location),
                ],
                source: EdgeGeometrySource::GtfsShapeSegment,
                provenance: vec!["es-renfe-mainline-gtfs:test".to_string()],
            }],
        };
        let mut issues = Vec::new();

        let rejected = reject_invalid_gtfs_shape_geometries(
            &mut edge_geometries,
            &[gibaja.clone(), udalla.clone()],
            &edges,
            "europe-validated",
            &mut issues,
        );

        assert_eq!(rejected, 1);
        assert_eq!(
            edge_geometries.geometries[0].source,
            EdgeGeometrySource::StraightLineFallback
        );
        assert!(
            edge_geometries.geometries[0]
                .provenance
                .iter()
                .any(|entry| entry == INVALID_GTFS_SHAPE_GEOMETRY_REJECTED_PROVENANCE)
        );
        assert_eq!(
            edge_geometries.geometries[0].points,
            vec![
                scale_geo_point_e5_for_pipeline(gibaja.location),
                scale_geo_point_e5_for_pipeline(udalla.location),
            ]
        );
        assert_eq!(issues.len(), 1);
    }
}

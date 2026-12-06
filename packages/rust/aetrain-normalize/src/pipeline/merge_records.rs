use super::*;

pub(super) fn recompute_duplicates(
    generated_at: &str,
    cities: &[aetrain_domain::City],
) -> DuplicateCityReport {
    let mut grouped = BTreeMap::<String, Vec<&aetrain_domain::City>>::new();
    for city in cities {
        grouped
            .entry(city_identity_key(&city.display_name))
            .or_default()
            .push(city);
    }

    let mut candidates = Vec::new();
    for (normalized_name, group) in grouped {
        for left_index in 0..group.len() {
            for right_index in (left_index + 1)..group.len() {
                let left = group[left_index];
                let right = group[right_index];
                let distance_meters =
                    geo_distance_meters(left.location, right.location).round() as u32;
                if distance_meters <= crate::DEFAULT_DUPLICATE_DISTANCE_METERS {
                    candidates.push(crate::DuplicateCityCandidate {
                        left_city_id: left.city_id.clone(),
                        left_display_name: left.display_name.clone(),
                        right_city_id: right.city_id.clone(),
                        right_display_name: right.display_name.clone(),
                        normalized_name: normalized_name.clone(),
                        distance_meters,
                    });
                }
            }
        }
    }

    DuplicateCityReport {
        generated_at: generated_at.to_string(),
        threshold_meters: crate::DEFAULT_DUPLICATE_DISTANCE_METERS,
        candidates,
    }
}

pub(super) fn merge_edge_record(
    existing: &mut aetrain_domain::TravelEdge,
    incoming: &aetrain_domain::TravelEdge,
) {
    let incoming_is_better = incoming.duration_min < existing.duration_min
        || (incoming.duration_min == existing.duration_min
            && incoming.source_confidence > existing.source_confidence);

    if incoming_is_better {
        existing.duration_min = incoming.duration_min;
        existing.service_kind = incoming.service_kind.clone();
        existing.service_class = incoming.service_class;
        existing.itinerary = incoming.itinerary.clone();
    }

    existing.change_count_estimate = merge_optional_u8_min(
        existing.change_count_estimate,
        incoming.change_count_estimate,
    );
    existing.source_confidence = existing.source_confidence.max(incoming.source_confidence);
    merge_string_vec(&mut existing.provenance, &incoming.provenance);
}

pub(super) fn merge_edge_geometry_record(
    existing: &mut EdgeGeometryRecord,
    incoming: &EdgeGeometryRecord,
) {
    let existing_rank = edge_geometry_merge_rank(existing);
    let incoming_rank = edge_geometry_merge_rank(incoming);
    let incoming_is_better = incoming_rank < existing_rank
        || (incoming_rank == existing_rank && incoming.points.len() > existing.points.len());

    if incoming_is_better {
        existing.points = incoming.points.clone();
        existing.source = incoming.source.clone();
    }

    merge_string_vec(&mut existing.provenance, &incoming.provenance);
}

/// Merge rank of a geometry: its source rank, except that a drawn geometry
/// whose polyline is degenerate ranks with straight lines, so it never wins
/// over a real railway path or shape from another feed because of its label.
pub(super) fn edge_geometry_merge_rank(geometry: &EdgeGeometryRecord) -> u8 {
    if edge_geometry_is_degenerate_drawn(geometry) {
        return edge_geometry_source_rank(&EdgeGeometrySource::StraightLineFallback);
    }
    edge_geometry_source_rank(&geometry.source)
}

pub(super) fn edge_geometry_source_rank(source: &EdgeGeometrySource) -> u8 {
    match source {
        EdgeGeometrySource::InfrastructureGraphFallback => 0,
        EdgeGeometrySource::OsmGraphFallbackPlanned => 1,
        EdgeGeometrySource::GtfsShapeSegment => 2,
        EdgeGeometrySource::StraightLineFallback => 3,
    }
}

pub(super) fn merge_geo_points(
    left: aetrain_domain::GeoPoint,
    right: aetrain_domain::GeoPoint,
) -> aetrain_domain::GeoPoint {
    crate::geo::derived_point(
        (left.lat() + right.lat()) / 2.0,
        (left.lon() + right.lon()) / 2.0,
    )
}

pub(super) fn merge_optional_u64(left: Option<u64>, right: Option<u64>) -> Option<u64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.max(right)),
        (Some(left), None) => Some(left),
        (None, Some(right)) => Some(right),
        (None, None) => None,
    }
}

pub(super) fn merge_optional_u8(left: Option<u8>, right: Option<u8>) -> Option<u8> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.max(right)),
        (Some(left), None) => Some(left),
        (None, Some(right)) => Some(right),
        (None, None) => None,
    }
}

pub(super) fn merge_optional_u8_min(left: Option<u8>, right: Option<u8>) -> Option<u8> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (Some(left), None) => Some(left),
        (None, Some(right)) => Some(right),
        (None, None) => None,
    }
}

pub(super) fn merge_string_vec(target: &mut Vec<String>, values: &[String]) {
    let mut seen = target.iter().cloned().collect::<BTreeSet<_>>();
    for value in values {
        if seen.insert(value.clone()) {
            target.push(value.clone());
        }
    }
    target.sort();
}

pub(super) fn merge_station_ids(
    target: &mut Vec<aetrain_domain::StationId>,
    values: &[aetrain_domain::StationId],
) {
    let mut seen = target
        .iter()
        .map(|station_id| station_id.as_str().to_string())
        .collect::<BTreeSet<_>>();
    for value in values {
        if seen.insert(value.as_str().to_string()) {
            target.push(value.clone());
        }
    }
}

pub(super) fn merge_strings(target: &mut Vec<String>, values: &[String]) {
    let mut seen = target.iter().cloned().collect::<BTreeSet<_>>();
    for value in values {
        if seen.insert(value.clone()) {
            target.push(value.clone());
        }
    }
    target.sort();
}

pub(super) fn merge_source_refs(
    target: &mut Vec<aetrain_domain::SourceRef>,
    values: &[aetrain_domain::SourceRef],
) {
    let mut seen = target
        .iter()
        .map(|source_ref| (source_ref.source_id.clone(), source_ref.raw_id.clone()))
        .collect::<BTreeSet<_>>();
    for value in values {
        let key = (value.source_id.clone(), value.raw_id.clone());
        if seen.insert(key) {
            target.push(value.clone());
        }
    }
    target.sort_by(|left, right| {
        left.source_id
            .cmp(&right.source_id)
            .then_with(|| left.raw_id.cmp(&right.raw_id))
    });
}

//! Per-document id scoping.
//!
//! Some national deliveries (Czech CIS JR) publish one self-contained file per train
//! and reuse local ids such as `DayType:1` or `ServiceJourneyPattern:1` in every
//! file. In that mode the ids of document-local entity classes, and every reference
//! to them, are prefixed with the document index so they cannot collide. Stable
//! shared ids (stop places, quays, operators, scheduled stop points, lines, routes,
//! service journeys) are left untouched.

use crate::xml::Node;

/// Entity classes whose ids are local to a document.
const LOCAL_ENTITIES: &[&str] = &[
    "DayType",
    "DayTypeAssignment",
    "OperatingPeriod",
    "UicOperatingPeriod",
    "OperatingDay",
    "JourneyPattern",
    "ServiceJourneyPattern",
    "StopPointInJourneyPattern",
    "DestinationDisplay",
];

/// References that point at those classes.
const LOCAL_REFS: &[&str] = &[
    "DayTypeRef",
    "OperatingPeriodRef",
    "UicOperatingPeriodRef",
    "OperatingDayRef",
    "FromOperatingDayRef",
    "ToOperatingDayRef",
    "JourneyPatternRef",
    "ServiceJourneyPatternRef",
    "StopPointInJourneyPatternRef",
    "PointInJourneyPatternRef",
    "DestinationDisplayRef",
];

fn prefixed(prefix: &str, value: &str) -> String {
    format!("{prefix}{value}")
}

/// Rewrites ids and references in `node` (recursively) for document `document`.
pub fn scope_node(node: &mut Node, document: usize) {
    let prefix = format!("d{document}~");
    scope_with(node, &prefix);
}

fn scope_with(node: &mut Node, prefix: &str) {
    let key = if LOCAL_ENTITIES.contains(&node.name.as_str()) {
        Some("id")
    } else if LOCAL_REFS.contains(&node.name.as_str()) {
        Some("ref")
    } else {
        None
    };
    if let Some(key) = key {
        for (name, value) in &mut node.attrs {
            if name == key {
                *value = prefixed(prefix, value);
            }
        }
    }
    for child in &mut node.children {
        scope_with(child, prefix);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::{NodeLimits, stream_entities};

    #[test]
    fn prefixes_local_ids_and_refs_only() {
        let xml = r#"<ServiceJourney id="SJ"><dayTypes><DayTypeRef ref="DT"/></dayTypes><OperatorRef ref="OP"/><passingTimes><TimetabledPassingTime id="T"><StopPointInJourneyPatternRef ref="P1"/></TimetabledPassingTime></passingTimes></ServiceJourney>"#;
        let mut nodes = Vec::new();
        stream_entities(
            xml.as_bytes(),
            &NodeLimits::default(),
            &|n| n == "ServiceJourney",
            &mut |n| {
                nodes.push(n);
                Ok(())
            },
        )
        .unwrap();
        let mut node = nodes.remove(0);
        scope_node(&mut node, 7);
        assert_eq!(node.id(), Some("SJ"));
        assert_eq!(
            node.child("dayTypes")
                .unwrap()
                .child("DayTypeRef")
                .unwrap()
                .attr("ref"),
            Some("d7~DT")
        );
        assert_eq!(node.ref_of("OperatorRef"), Some("OP"));
        let tpt = node
            .child("passingTimes")
            .unwrap()
            .child("TimetabledPassingTime")
            .unwrap();
        assert_eq!(tpt.ref_of("StopPointInJourneyPatternRef"), Some("d7~P1"));
    }
}

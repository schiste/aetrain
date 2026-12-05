//! Streaming XML layer.
//!
//! National NeTEx deliveries can be many gigabytes, so the whole document is never
//! materialised. Instead [`stream_entities`] walks the event stream and builds a
//! tiny owned [`Node`] tree for one *entity* at a time (a `StopPlace`, a `Line`, a
//! `ServiceJourney`, ...), hands it to the caller and drops it. Memory is bounded
//! by the largest single entity, not by the file.

use std::io::BufRead;

use anyhow::{Context, Result, bail};
use quick_xml::{Reader, events::BytesStart, events::Event};

/// A small owned element tree. Names are namespace-prefix free.
#[derive(Debug, Default, Clone)]
pub struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub text: String,
    pub children: Vec<Node>,
}

impl Node {
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    pub fn id(&self) -> Option<&str> {
        self.attr("id")
    }

    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|child| child.name == name)
    }

    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |child| child.name == name)
    }

    /// Trimmed text of a direct child, `None` when absent or empty.
    pub fn text_of(&self, name: &str) -> Option<&str> {
        self.child(name)
            .map(|child| child.text.trim())
            .filter(|text| !text.is_empty())
    }

    /// The `ref` attribute of a direct child such as `<LineRef ref="..."/>`.
    pub fn ref_of(&self, name: &str) -> Option<&str> {
        self.child(name)
            .and_then(|child| child.attr("ref"))
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }
}

fn local_name(raw: &[u8]) -> String {
    let local = match raw.iter().rposition(|byte| *byte == b':') {
        Some(index) => &raw[index + 1..],
        None => raw,
    };
    String::from_utf8_lossy(local).into_owned()
}

fn node_from_start(start: &BytesStart<'_>) -> Result<Node> {
    let mut attrs = Vec::new();
    for attr in start.attributes() {
        let attr = attr.context("malformed XML attribute")?;
        let key = local_name(attr.key.as_ref());
        let value = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .context("malformed XML attribute value")?
            .into_owned();
        attrs.push((key, value));
    }
    Ok(Node {
        name: local_name(start.name().as_ref()),
        attrs,
        text: String::new(),
        children: Vec::new(),
    })
}

/// Hard bounds on a single entity subtree so hostile input cannot exhaust memory.
#[derive(Debug, Clone, Copy)]
pub struct NodeLimits {
    /// Deepest element nesting inside one entity.
    pub max_depth: usize,
    /// Total elements inside one entity.
    pub max_nodes: usize,
    /// Total text bytes inside one entity.
    pub max_text_bytes: usize,
}

impl Default for NodeLimits {
    fn default() -> Self {
        Self {
            max_depth: 64,
            max_nodes: 200_000,
            max_text_bytes: 4 << 20,
        }
    }
}

fn read_subtree<R: BufRead>(
    reader: &mut Reader<R>,
    start: &BytesStart<'_>,
    buf: &mut Vec<u8>,
    limits: &NodeLimits,
) -> Result<Node> {
    let mut stack = vec![node_from_start(start)?];
    let mut nodes = 1usize;
    let mut text_bytes = 0usize;
    loop {
        buf.clear();
        match reader.read_event_into(buf)? {
            Event::Start(element) => {
                nodes += 1;
                if nodes > limits.max_nodes || stack.len() >= limits.max_depth {
                    bail!(
                        "<{}> exceeds the element count or depth limit",
                        stack[0].name
                    );
                }
                stack.push(node_from_start(&element)?);
            }
            Event::Empty(element) => {
                nodes += 1;
                if nodes > limits.max_nodes {
                    bail!("<{}> exceeds the element count limit", stack[0].name);
                }
                let node = node_from_start(&element)?;
                stack
                    .last_mut()
                    .expect("stack is never empty inside a subtree")
                    .children
                    .push(node);
            }
            Event::Text(text) => {
                let decoded = text.decode().context("invalid XML text encoding")?;
                text_bytes += decoded.len();
                if text_bytes > limits.max_text_bytes {
                    bail!("<{}> exceeds the text size limit", stack[0].name);
                }
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&decoded);
                }
            }
            Event::GeneralRef(reference) => {
                let name = reference.decode().context("invalid XML entity")?;
                let resolved = match reference.resolve_char_ref()? {
                    Some(ch) => Some(ch),
                    None => match name.as_ref() {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "apos" => Some('\''),
                        "quot" => Some('"'),
                        _ => None,
                    },
                };
                text_bytes += 4;
                if text_bytes > limits.max_text_bytes {
                    bail!("<{}> exceeds the text size limit", stack[0].name);
                }
                if let (Some(ch), Some(top)) = (resolved, stack.last_mut()) {
                    top.text.push(ch);
                }
            }
            Event::CData(text) => {
                let decoded = text.decode().context("invalid XML CDATA encoding")?;
                text_bytes += decoded.len();
                if text_bytes > limits.max_text_bytes {
                    bail!("<{}> exceeds the text size limit", stack[0].name);
                }
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&decoded);
                }
            }
            Event::End(_) => {
                let finished = stack.pop().expect("stack is never empty inside a subtree");
                match stack.last_mut() {
                    Some(parent) => parent.children.push(finished),
                    None => return Ok(finished),
                }
            }
            Event::Eof => bail!("unexpected end of XML inside <{}>", stack[0].name),
            _ => {}
        }
    }
}

/// Streams `reader` and invokes `on_entity` for every element whose local name
/// satisfies `wanted`. Unwanted elements (frames, member lists, ...) are descended
/// into transparently; wanted elements are consumed whole, so nested wanted names
/// are never reported separately.
pub fn stream_entities<R: BufRead>(
    reader: R,
    limits: &NodeLimits,
    wanted: &dyn Fn(&str) -> bool,
    on_entity: &mut dyn FnMut(Node) -> Result<()>,
) -> Result<()> {
    let mut xml = Reader::from_reader(reader);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match xml.read_event_into(&mut buf)? {
            Event::Start(element) => {
                let name = local_name(element.name().as_ref());
                if wanted(&name) {
                    let owned = element.into_owned();
                    let mut scratch = Vec::new();
                    let node = read_subtree(&mut xml, &owned, &mut scratch, limits)?;
                    on_entity(node)?;
                }
            }
            Event::Empty(element) => {
                let name = local_name(element.name().as_ref());
                if wanted(&name) {
                    on_entity(node_from_start(&element)?)?;
                }
            }
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_wanted_entities_through_namespaced_wrappers() {
        let xml = r#"<n:PublicationDelivery xmlns:n="x"><n:frames><n:Line id="L1"><n:Name>A &amp; B</n:Name><n:OperatorRef ref="O1"/></n:Line><n:Other><n:Line id="L2"/></n:Other></n:frames></n:PublicationDelivery>"#;
        let mut seen = Vec::new();
        stream_entities(
            xml.as_bytes(),
            &NodeLimits::default(),
            &|name| name == "Line",
            &mut |node| {
                seen.push(node);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].id(), Some("L1"));
        assert_eq!(seen[0].text_of("Name"), Some("A & B"));
        assert_eq!(seen[0].ref_of("OperatorRef"), Some("O1"));
        assert_eq!(seen[1].id(), Some("L2"));
    }

    #[test]
    fn truncated_entity_is_an_error() {
        let xml = "<Root><Line id=\"L1\"><Name>x";
        let result = stream_entities(
            xml.as_bytes(),
            &NodeLimits::default(),
            &|name| name == "Line",
            &mut |_| Ok(()),
        );
        assert!(result.is_err());
    }

    #[test]
    fn oversized_entities_are_rejected() {
        let tight = NodeLimits {
            max_depth: 4,
            max_nodes: 10,
            max_text_bytes: 16,
        };
        let run =
            |xml: &str| stream_entities(xml.as_bytes(), &tight, &|n| n == "L", &mut |_| Ok(()));
        assert!(run(&format!("<L>{}</L>", "<a/>".repeat(20))).is_err());
        assert!(run(&format!("<L>{}{}</L>", "<a>".repeat(8), "</a>".repeat(8))).is_err());
        assert!(run(&format!("<L><a>{}</a></L>", "x".repeat(64))).is_err());
        assert!(run("<L><a>ok</a></L>").is_ok());
    }
}

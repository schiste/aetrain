//! Streaming XML layer.
//!
//! National NeTEx deliveries can be many gigabytes, so the whole document is never
//! materialised. Instead [`stream_entities`] walks the event stream and builds a
//! tiny owned [`Node`] tree for one *entity* at a time (a `StopPlace`, a `Line`, a
//! `ServiceJourney`, ...), hands it to the caller and drops it. Memory is bounded
//! by the largest single entity, not by the file.

use std::io::{self, BufRead, Read};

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

fn local_name(raw: &str) -> String {
    let local = raw.rsplit_once(':').map_or(raw, |(_, local)| local);
    local.to_owned()
}

/// Builds a node from a start tag. Attribute names and values count toward the
/// entity's `budget` (checked on the raw bytes, before anything is cloned), so a
/// huge attribute cannot allocate past the per-entity cap.
fn node_from_start(start: &BytesStart<'_>, budget: &mut usize, entity: &str) -> Result<Node> {
    let name = local_name(start.name().as_ref());
    let mut attrs = Vec::new();
    for attr in start.attributes() {
        let attr = attr.context("malformed XML attribute")?;
        let cost = attr.key.as_ref().len().saturating_add(attr.value.len());
        if cost > *budget {
            bail!("<{entity}> exceeds the entity byte limit (attributes)");
        }
        *budget -= cost;
        let key = local_name(attr.key.as_ref());
        let value = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .context("malformed XML attribute value")?
            .into_owned();
        attrs.push((key, value));
    }
    Ok(Node {
        name,
        attrs,
        text: String::new(),
        children: Vec::new(),
    })
}

/// `BufRead` adapter that fails once more than `max` bytes have been consumed
/// since the last [`LimitedReader::reset`]. The parser resets it before every
/// event, so a single oversized start tag, text node, comment or CDATA section
/// can never grow the event buffer past the cap (plus one read chunk).
struct LimitedReader<R> {
    inner: R,
    consumed: usize,
    max: usize,
}

impl<R> LimitedReader<R> {
    fn reset(&mut self) {
        self.consumed = 0;
    }
}

impl<R: Read> Read for LimitedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf)
    }
}

impl<R: BufRead> BufRead for LimitedReader<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.consumed > self.max {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a single XML event exceeds the size limit",
            ));
        }
        // Never expose more than the remaining allowance (+1 so overflow is
        // detected), even when the inner reader holds the whole document in memory.
        let allowance = self.max.saturating_add(1).saturating_sub(self.consumed);
        let chunk = self.inner.fill_buf()?;
        Ok(&chunk[..chunk.len().min(allowance)])
    }

    fn consume(&mut self, amount: usize) {
        self.consumed = self.consumed.saturating_add(amount);
        self.inner.consume(amount);
    }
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
    /// Largest single raw XML event (start tag, text node, comment, CDATA).
    pub max_event_bytes: usize,
}

impl Default for NodeLimits {
    fn default() -> Self {
        Self {
            max_depth: 64,
            max_nodes: 200_000,
            max_text_bytes: 4 << 20,
            max_event_bytes: 8 << 20,
        }
    }
}

fn read_subtree<R: BufRead>(
    reader: &mut Reader<LimitedReader<R>>,
    start: &BytesStart<'_>,
    buf: &mut Vec<u8>,
    limits: &NodeLimits,
) -> Result<Node> {
    // Attributes share the text budget so one entity's total payload is bounded.
    let mut budget = limits.max_text_bytes;
    let entity = local_name(start.name().as_ref());
    let mut stack = vec![node_from_start(start, &mut budget, &entity)?];
    let mut nodes = 1usize;
    let mut text_bytes = 0usize;
    loop {
        buf.clear();
        reader.get_mut().reset();
        match reader.read_event_into(buf)? {
            Event::Start(element) => {
                nodes += 1;
                if nodes > limits.max_nodes || stack.len() >= limits.max_depth {
                    bail!(
                        "<{}> exceeds the element count or depth limit",
                        stack[0].name
                    );
                }
                stack.push(node_from_start(&element, &mut budget, &entity)?);
            }
            Event::Empty(element) => {
                nodes += 1;
                if nodes > limits.max_nodes {
                    bail!("<{}> exceeds the element count limit", stack[0].name);
                }
                let node = node_from_start(&element, &mut budget, &entity)?;
                stack
                    .last_mut()
                    .expect("stack is never empty inside a subtree")
                    .children
                    .push(node);
            }
            Event::Text(text) => {
                text_bytes += text.len();
                if text_bytes > limits.max_text_bytes {
                    bail!("<{}> exceeds the text size limit", stack[0].name);
                }
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&text);
                }
            }
            Event::GeneralRef(reference) => {
                let resolved = match reference.resolve_char_ref()? {
                    Some(ch) => Some(ch),
                    None => match &*reference {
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
                text_bytes += text.len();
                if text_bytes > limits.max_text_bytes {
                    bail!("<{}> exceeds the text size limit", stack[0].name);
                }
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&text);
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
    let mut xml = Reader::from_reader(LimitedReader {
        inner: reader,
        consumed: 0,
        max: limits.max_event_bytes,
    });
    let mut buf = Vec::new();
    loop {
        buf.clear();
        xml.get_mut().reset();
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
                    let mut budget = limits.max_text_bytes;
                    on_entity(node_from_start(&element, &mut budget, &name)?)?;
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
    fn invalid_utf8_is_an_error() {
        let cases: [&[u8]; 4] = [
            b"<L><a>\xff</a></L>",
            b"<L><a><![CDATA[\xff]]></a></L>",
            b"<L a=\"\xff\"/>",
            b"<L><\xff/></L>",
        ];
        for xml in cases {
            let result =
                stream_entities(xml, &NodeLimits::default(), &|n| n == "L", &mut |_| Ok(()));
            assert!(result.is_err(), "{}", String::from_utf8_lossy(xml));
        }
    }

    #[test]
    fn multibyte_text_survives_small_read_chunks() {
        let xml = "<n:L><n:a b=\"Zürich\">Köln – Łódź</n:a><n:c><![CDATA[Århus]]></n:c></n:L>";
        let reader = std::io::BufReader::with_capacity(1, xml.as_bytes());
        let mut seen = Vec::new();
        stream_entities(reader, &NodeLimits::default(), &|n| n == "L", &mut |node| {
            seen.push(node);
            Ok(())
        })
        .unwrap();
        assert_eq!(seen[0].text_of("a"), Some("Köln – Łódź"));
        assert_eq!(seen[0].child("a").unwrap().attr("b"), Some("Zürich"));
        assert_eq!(seen[0].text_of("c"), Some("Århus"));
    }

    #[test]
    fn oversized_entities_are_rejected() {
        let tight = NodeLimits {
            max_depth: 4,
            max_nodes: 10,
            max_text_bytes: 16,
            max_event_bytes: 1 << 20,
        };
        let run =
            |xml: &str| stream_entities(xml.as_bytes(), &tight, &|n| n == "L", &mut |_| Ok(()));
        assert!(run(&format!("<L>{}</L>", "<a/>".repeat(20))).is_err());
        assert!(run(&format!("<L>{}{}</L>", "<a>".repeat(8), "</a>".repeat(8))).is_err());
        assert!(run(&format!("<L><a>{}</a></L>", "x".repeat(64))).is_err());
        assert!(run("<L><a>ok</a></L>").is_ok());
    }

    #[test]
    fn hostile_attribute_and_text_are_rejected_before_cloning() {
        let tight = NodeLimits {
            max_depth: 8,
            max_nodes: 100,
            max_text_bytes: 1024,
            max_event_bytes: 4096,
        };
        let run =
            |xml: &str| stream_entities(xml.as_bytes(), &tight, &|n| n == "L", &mut |_| Ok(()));
        // Attribute over the entity budget but under the event cap.
        let attr = format!("<L a=\"{}\"/>", "x".repeat(2000));
        assert!(run(&attr).is_err());
        let nested_attr = format!("<L><c a=\"{}\"/></L>", "x".repeat(2000));
        assert!(run(&nested_attr).is_err());
        // Many modest attributes add up across the entity.
        let many: String = (0..40)
            .map(|i| format!(" k{i}=\"{}\"", "v".repeat(40)))
            .collect();
        assert!(run(&format!("<L>{}</L>", format!("<c{many}/>").repeat(2))).is_err());
        // A single raw event far beyond the event cap fails without being buffered whole.
        let huge_attr = format!("<L a=\"{}\"/>", "x".repeat(16 << 20));
        let error = run(&huge_attr).unwrap_err();
        assert!(format!("{error:#}").contains("size limit"), "{error:#}");
        let huge_text = format!("<L><a>{}</a></L>", "x".repeat(16 << 20));
        assert!(run(&huge_text).is_err());
        // Oversized text between entities is bounded as well.
        let huge_outside = format!("<R>{}<L/></R>", "y".repeat(16 << 20));
        assert!(run(&huge_outside).is_err());
        assert!(run("<L a=\"ok\"><a>fine</a></L>").is_ok());
    }
}

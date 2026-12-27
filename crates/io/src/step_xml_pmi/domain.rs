//! The small E4 Domain Model profile consumed by the bore resolver. The root and
//! the values of xsi:type are qualified. Local elements in this profile are not.

use std::collections::BTreeMap;

use quick_xml::events::{BytesStart, Event};
use quick_xml::name::{Namespace, QName, ResolveResult};
use quick_xml::{NsReader, XmlVersion};

use super::{Result, invalid};

const E4: &[u8] = b"https://standards.iso.org/iso/ts/10303/-4442/ed-5/tech/xml-schema/domain_model";
const XSI: &[u8] = b"http://www.w3.org/2001/XMLSchema-instance";

// Independent of the assembly loader's budget. No external resolution, DTDs or custom entities.
const MAX_BYTES: usize = 2 << 20;
const MAX_ELEMENTS: usize = 16_384;
const MAX_DEPTH: usize = 48;

#[derive(Default)]
pub(super) struct Element {
    pub tag: String,
    ty: Option<String>,
    attrs: BTreeMap<String, String>,
    text: String,
    pub children: Vec<Element>,
}

pub(super) fn unique<T>(mut values: impl Iterator<Item = T>, what: &str) -> Result<T> {
    let first = values.next().ok_or_else(|| invalid(format!("missing {what}")))?;
    if values.next().is_some() {
        return Err(invalid(format!("ambiguous {what}")));
    }
    Ok(first)
}

impl Element {
    pub fn kind(&self) -> &str {
        self.ty.as_deref().unwrap_or(&self.tag)
    }

    pub fn require(&self, tag: &str, kind: &str) -> Result<&Self> {
        if self.tag != tag || self.kind() != kind {
            let id = self.attrs.get("uid").map(String::as_str).unwrap_or(tag);
            return Err(invalid(format!("'{id}': expected {tag} of type {kind}, found {} of type {}", self.tag, self.kind())));
        }
        Ok(self)
    }

    pub fn attr(&self, name: &str) -> Result<&str> {
        self.attrs.get(name).map(String::as_str).filter(|s| !s.is_empty()).ok_or_else(|| invalid(format!("{} needs {name}", self.tag)))
    }

    pub fn uid(&self) -> Result<&str> {
        self.attr("uid")
    }

    pub fn named<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a Self> {
        self.children.iter().filter(move |e| e.tag == tag)
    }

    pub fn one(&self, tag: &str) -> Result<&Self> {
        unique(self.children.iter().filter(|e| e.tag == tag), tag)
    }

    pub fn value(&self, tag: &str) -> Result<&str> {
        let child = self.one(tag)?;
        let text = child.text.trim();
        if !child.children.is_empty() || text.is_empty() {
            return Err(invalid(format!("expected text in {tag}")));
        }
        Ok(text)
    }

    pub fn reference(&self, tag: &str) -> Result<&str> {
        self.one(tag)?.attr("uidRef")
    }

    // Refuse additional constraints we cannot compare, instead of reporting
    // agreement after dropping part of the requirement.
    pub fn only(&self, fields: &[&str]) -> Result<()> {
        if let Some(other) = self.children.iter().find(|e| !fields.contains(&e.tag.as_str())) {
            return Err(invalid(format!("unsupported {} on {}", other.tag, self.kind())));
        }
        Ok(())
    }
}

// Keep both type and parent: even a correctly typed target in a different
// part must not be used. Build once so forward references cost the same.
pub(super) struct Targets<'a>(BTreeMap<&'a str, (&'a Element, &'a Element)>);

impl<'a> Targets<'a> {
    pub fn new(root: &'a Element) -> Result<Self> {
        let mut ids = BTreeMap::new();
        let mut stack = vec![(root, root)];
        while let Some((parent, node)) = stack.pop() {
            if let Some(uid) = node.attrs.get("uid")
                && (uid.is_empty() || node.attrs.contains_key("uidRef") || ids.insert(uid.as_str(), (parent, node)).is_some())
            {
                return Err(invalid(format!("invalid or duplicate uid '{uid}'")));
            }
            stack.extend(node.children.iter().map(|child| (node, child)));
        }
        Ok(Self(ids))
    }

    pub fn get(&self, owner: &Element, uid: &str, tag: &str, kind: &str) -> Result<&'a Element> {
        let &(parent, node) = self.0.get(uid).ok_or_else(|| invalid(format!("missing {kind} target '{uid}'")))?;
        node.require(tag, kind)?;
        if !std::ptr::eq(parent, owner) {
            return Err(invalid(format!("'{uid}' is outside the expected {}", owner.tag)));
        }
        Ok(node)
    }
}

fn element(reader: &NsReader<&[u8]>, start: &BytesStart<'_>, root: bool) -> Result<Element> {
    let resolver = reader.resolver();
    let (ns, name) = resolver.resolve_element(start.name());
    if root {
        if ns != ResolveResult::Bound(Namespace(E4)) || name.as_ref() != b"Uos" {
            return Err(invalid("expected the E4 Domain Model Uos namespace"));
        }
    } else if ns != ResolveResult::Unbound {
        return Err(invalid("expected an unqualified local element"));
    }
    let mut node = Element { tag: std::str::from_utf8(name.as_ref()).map_err(invalid)?.to_owned(), ..Element::default() };
    for (i, attr) in start.attributes().enumerate() {
        if i >= 16 {
            return Err(invalid("too many attributes"));
        }
        let attr = attr.map_err(invalid)?;
        if attr.key.as_namespace_binding().is_some() {
            continue;
        }
        let (ns, key) = resolver.resolve_attribute(attr.key);
        let value = attr.decoded_and_normalized_value(XmlVersion::Implicit1_0, reader.decoder()).map_err(invalid)?;
        if value.len() > 1024 {
            return Err(invalid("attribute too long"));
        }
        if ns == ResolveResult::Bound(Namespace(XSI)) && key.as_ref() == b"type" {
            let (ns, local) = resolver.resolve_element(QName(value.trim().as_bytes()));
            if ns != ResolveResult::Bound(Namespace(E4)) || node.ty.is_some() {
                return Err(invalid("invalid E4 xsi:type"));
            }
            node.ty = Some(std::str::from_utf8(local.as_ref()).map_err(invalid)?.to_owned());
        } else if ns == ResolveResult::Unbound {
            node.attrs.insert(std::str::from_utf8(key.as_ref()).map_err(invalid)?.to_owned(), value.into_owned());
        } else if matches!(ns, ResolveResult::Unknown(_)) || matches!(key.as_ref(), b"type" | b"base" | b"nil") {
            return Err(invalid("unexpected attribute namespace"));
        }
    }
    Ok(node)
}

pub(super) fn read(xml: &str) -> Result<Element> {
    if xml.len() > MAX_BYTES {
        return Err(invalid("XML byte limit exceeded"));
    }
    let mut reader = NsReader::from_str(xml);
    reader.config_mut().expand_empty_elements = true;
    let mut stack = Vec::new();
    let mut count = 0;
    let mut root = None;
    loop {
        match reader.read_event().map_err(invalid)? {
            Event::Start(start) => {
                count += 1;
                if root.is_some() || count > MAX_ELEMENTS || stack.len() >= MAX_DEPTH {
                    return Err(invalid("multiple roots or XML element/depth limit exceeded"));
                }
                stack.push(element(&reader, &start, stack.is_empty())?);
            }
            Event::End(_) => {
                let node = stack.pop().ok_or_else(|| invalid("unexpected closing tag"))?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                } else {
                    root = Some(node);
                }
            }
            Event::Text(text) => {
                let value = text.decode().map_err(invalid)?;
                if let Some(parent) = stack.last_mut() {
                    parent.text.push_str(&value);
                } else if !value.trim().is_empty() {
                    return Err(invalid("text outside Uos"));
                }
            }
            Event::GeneralRef(reference) => {
                let parent = stack.last_mut().ok_or_else(|| invalid("reference outside Uos"))?;
                if let Some(ch) = reference.resolve_char_ref().map_err(invalid)? {
                    // A Rust char can still be forbidden in XML 1.0.
                    if matches!(ch, '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}') {
                        return Err(invalid("invalid XML character reference"));
                    }
                    parent.text.push(ch);
                } else {
                    let name = reference.decode().map_err(invalid)?;
                    parent.text.push_str(quick_xml::escape::resolve_xml_entity(&name).ok_or_else(|| invalid("unknown XML entity"))?);
                }
            }
            Event::Decl(_) if count == 0 => {}
            Event::Comment(_) => {}
            Event::Eof if stack.is_empty() => return root.ok_or_else(|| invalid("missing Uos")),
            _ => return Err(invalid("incomplete or unsupported XML content")),
        }
    }
}

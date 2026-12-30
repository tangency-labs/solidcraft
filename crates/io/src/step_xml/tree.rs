//! The elements of a STEP XML file the reader looks at, in one compact table. The file is untrusted
//! and can be large (a product structure with all its properties), so an element the reader has no
//! use for is passed over with everything inside it: only how many there were is kept, by type.
//!
//! Nothing is fetched and nothing is expanded: a document type definition is refused, and so is a
//! reference to any entity but XML's own five and character references.

use std::cell::Cell;
use std::collections::BTreeMap;

use quick_xml::events::{BytesRef, BytesStart, Event};

use super::{Error, Result, inspection, schema};

/// Most elements read, looked at or passed over.
const MAX_ELEMENTS: usize = 20_000_000;
/// Most elements kept in the table.
const MAX_KEPT: usize = 4_000_000;
/// Deepest nesting of elements; the schema needs about twenty levels.
const MAX_NESTING: usize = 256;
/// Most attributes of one element. Each is compared with the ones before it.
const MAX_ATTRIBUTES: usize = 256;

/// Most steps from one element to another while the table is looked through. A file made so that a
/// long list is gone through again for each of many elements reaches it; see [`Tree::is_exhausted`].
const MAX_STEPS: u64 = 200_000_000;

/// The elements the reader looks at, sorted. An element of another name is passed over.
const KEPT: &[&str] = &[
    "ApplicationDomain",
    "AssignedDocument",
    "AuxiliaryGeometry",
    "Axis",
    "CartesianTransformation",
    "CharacterString",
    "Class",
    "ClassString",
    "Classification",
    "ClassifiedAs",
    "DataContainer",
    "DataFormat",
    "DefaultUnit",
    "DefiningGeometry",
    "Descriptor",
    "DigitalFile",
    "Document",
    "DocumentAssignment",
    "DocumentDefinition",
    "DocumentVersion",
    "ExchangeContext",
    "ExternalFile",
    "ExternalId",
    "ExternalItem",
    "File",
    "FileFormat",
    "FileLocationIdentification",
    "FileLocations",
    "FileType",
    "Files",
    "FormatProperty",
    "GeometricModel",
    "GeometricRepresentationRelationship",
    "Header",
    "Id",
    "Identifier",
    "IdentifierSet",
    "IdentifierString",
    "InitialContext",
    "Items",
    "LocalizedString",
    "Locations",
    "Name",
    "Occurrence",
    "Origin",
    "OriginatingSystem",
    "Part",
    "PartVersion",
    "PartView",
    "Placement",
    "Position",
    "Prefix",
    "PreprocessorVersion",
    "ProxyString",
    "Quantity",
    "RefDirection",
    "Related",
    "Representation",
    "RepresentationContext",
    "RepresentationItem",
    "RepresentationRelationship",
    "Representations",
    "Role",
    "RotationMatrix",
    "Scale",
    "Source",
    "SourceId",
    "Target",
    "Text",
    "TimeStamp",
    "Transformation",
    "TranslationVector",
    "Unit",
    "Units",
    "Versions",
    "ViewContext",
    "ViewOccurrenceRelationship",
    "Views",
];

/// Kinds of object that only say in whose terms a name or a class holds. They describe nothing of
/// the product, so passing over one leaves nothing of it out.
const CONTEXT: &[&str] = &["ExternalClassSystem", "Organization"];

/// A piece of [`Tree::text`].
#[derive(Clone, Copy, Debug, Default)]
struct Span {
    start: u32,
    len: u32,
}

/// No element.
const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
struct Node {
    name: &'static str,
    parent: u32,
    first: u32,
    last: u32,
    next: u32,
    uid: Span,
    uid_ref: Span,
    /// `xsi:type`, without its prefix.
    kind: Span,
    id: Span,
    /// `idRoleRef` of an `Identifier`.
    role: Span,
    text: Span,
}

/// The kept elements, each by its place in the table. The root is 0.
#[derive(Debug, Default)]
pub(super) struct Tree {
    nodes: Vec<Node>,
    text: String,
    pub schema: schema::Schema,
    pub has_evaluations: bool,
    /// How many objects of each type were passed over.
    pub passed: BTreeMap<String, usize>,
    /// Steps taken from one element to another so far, of [`MAX_STEPS`].
    steps: Cell<u64>,
}

impl Tree {
    /// Read the XML `text`.
    pub fn read(text: &str) -> Result<Tree> {
        Self::parse(text, None)
    }

    pub fn inspections(text: &str) -> Result<Tree> {
        Self::parse(text, Some(inspection::Binding::default()))
    }

    fn parse(text: &str, mut inspection: Option<inspection::Binding>) -> Result<Tree> {
        let mut reader = quick_xml::Reader::from_str(text);
        let mut tree = Tree::default();
        // The kept elements that are open, then how many are open inside one passed over.
        let mut open: Vec<u32> = Vec::new();
        let mut inside = 0usize;
        let mut seen = 0usize;
        loop {
            let event = match reader.read_event() {
                Ok(event) => event,
                Err(e) => return Err(broken(&e, reader.error_position())),
            };
            let at = reader.buffer_position();
            let (element, empty) = match event {
                Event::Start(e) => (e, false),
                Event::Empty(e) => (e, true),
                Event::End(_) => {
                    if inside > 0 {
                        inside -= 1;
                    } else {
                        open.pop();
                    }
                    continue;
                }
                Event::Text(t) => {
                    if inside == 0 {
                        tree.add_text(open.last(), &t.decode().map_err(|e| Error::Syntax { at, why: e.to_string() })?)?;
                    }
                    continue;
                }
                Event::CData(t) => {
                    if inside == 0 {
                        tree.add_text(open.last(), &t.decode().map_err(|e| Error::Syntax { at, why: e.to_string() })?)?;
                    }
                    continue;
                }
                Event::GeneralRef(r) => {
                    let c = character(&r)?;
                    if inside == 0 {
                        tree.add_text(open.last(), c.encode_utf8(&mut [0; 4]))?;
                    }
                    continue;
                }
                Event::DocType(_) => return Err(Error::DocType),
                Event::Decl(_) | Event::PI(_) | Event::Comment(_) => continue,
                Event::Eof => break,
            };
            seen += 1;
            if seen > MAX_ELEMENTS || tree.nodes.len() >= MAX_KEPT {
                return Err(Error::TooManyElements);
            }
            if open.len() + inside >= MAX_NESTING {
                return Err(Error::TooDeep(MAX_NESTING));
            }
            // The inspection view keeps every wrapper and UID, including those outside
            // the assembly vocabulary. Limit that extra work on large files.
            if inspection.is_some() && seen > 250_000 {
                return Err(Error::Inspection("more than 250000 elements in this member".into()));
            }
            tree.has_evaluations |= element.local_name().as_ref() == b"EvaluatedCharacteristic";
            if inside > 0 {
                inside += usize::from(!empty);
                continue;
            }
            let node = if tree.nodes.is_empty() {
                tree.schema = match &mut inspection {
                    Some(binding) => binding.root(&element, at)?,
                    None => schema::of_root(&element, at)?,
                };
                Some(tree.push(NONE, "Uos", &element, at)?)
            } else {
                let Some(parent) = open.last().copied() else {
                    return Err(Error::Syntax { at, why: "there is more after the end of the file's root element".into() });
                };
                let name = std::str::from_utf8(element.local_name().into_inner()).unwrap_or_default();
                let kept = match &mut inspection {
                    Some(binding) => Some(binding.element(&element, at, open.len())?),
                    None => KEPT.binary_search(&name).ok().and_then(|i| KEPT.get(i)).copied(),
                };
                match kept {
                    Some(name) => Some(tree.push(parent, name, &element, at)?),
                    None => {
                        tree.pass_over(&element, name, at)?;
                        None
                    }
                }
            };
            match node {
                Some(node) if !empty => open.push(node),
                None if !empty => inside = 1,
                _ => {}
            }
        }
        if !open.is_empty() || inside > 0 {
            return Err(Error::Truncated);
        }
        if tree.nodes.is_empty() {
            return Err(Error::Truncated);
        }
        Ok(tree)
    }

    fn push(&mut self, parent: u32, name: &'static str, e: &BytesStart, at: u64) -> Result<u32> {
        let mut node = Node {
            name,
            parent,
            first: NONE,
            last: NONE,
            next: NONE,
            uid: Span::default(),
            uid_ref: Span::default(),
            kind: Span::default(),
            id: Span::default(),
            role: Span::default(),
            text: Span::default(),
        };
        attributes(e, at, |key, value| {
            let slot = match key {
                "uid" => &mut node.uid,
                "uidRef" => &mut node.uid_ref,
                "xsi:type" => &mut node.kind,
                "id" => &mut node.id,
                "idRoleRef" => &mut node.role,
                _ => return Ok(()),
            };
            *slot = self.keep(value.trim())?;
            Ok(())
        })?;
        let index = u32::try_from(self.nodes.len()).map_err(|_| Error::TooManyElements)?;
        self.nodes.push(node);
        if let Some(p) = self.nodes.get_mut(parent as usize) {
            let last = std::mem::replace(&mut p.last, index);
            if last == NONE {
                p.first = index;
            } else if let Some(before) = self.nodes.get_mut(last as usize) {
                before.next = index;
            }
        }
        Ok(index)
    }

    /// Count an element that is passed over when it is an object of its own: one with a `uid`.
    fn pass_over(&mut self, e: &BytesStart, name: &str, at: u64) -> Result<()> {
        let (mut kind, mut object) = (name.to_string(), false);
        attributes(e, at, |key, value| {
            match key {
                "uid" => object = true,
                "xsi:type" => kind = value.trim().to_string(),
                _ => {}
            }
            Ok(())
        })?;
        if object && !CONTEXT.contains(&kind.as_str()) {
            count(&mut self.passed, &kind);
        }
        Ok(())
    }

    fn keep(&mut self, piece: &str) -> Result<Span> {
        let start = u32::try_from(self.text.len()).map_err(|_| Error::TooManyElements)?;
        let len = u32::try_from(piece.len()).map_err(|_| Error::TooManyElements)?;
        self.text.push_str(piece);
        Ok(Span { start, len })
    }

    /// Add character data to the element `node`: what follows an element inside it is not part of
    /// its text, and space before the first other character is not kept.
    fn add_text(&mut self, node: Option<&u32>, piece: &str) -> Result<()> {
        let Some(index) = node.map(|n| *n as usize) else { return Ok(()) };
        let Some(node) = self.nodes.get(index).copied() else { return Ok(()) };
        if node.text.len == 0 && piece.trim().is_empty() {
            return Ok(());
        }
        let added = if node.text.len == 0 {
            self.keep(piece)?
        } else if (node.text.start as usize).saturating_add(node.text.len as usize) == self.text.len() {
            let more = self.keep(piece)?;
            Span { start: node.text.start, len: node.text.len.checked_add(more.len).ok_or(Error::TooManyElements)? }
        } else {
            node.text
        };
        if let Some(node) = self.nodes.get_mut(index) {
            node.text = added;
        }
        Ok(())
    }

    fn piece(&self, node: usize, span: impl Fn(&Node) -> Span) -> Option<&str> {
        let span = span(self.nodes.get(node)?);
        let start = span.start as usize;
        self.text.get(start..start.checked_add(span.len as usize)?).map(str::trim).filter(|s| !s.is_empty())
    }

    pub fn name(&self, node: usize) -> &'static str {
        self.nodes.get(node).map_or("", |n| n.name)
    }
    pub fn uid(&self, node: usize) -> Option<&str> {
        self.piece(node, |n| n.uid)
    }
    pub fn uid_ref(&self, node: usize) -> Option<&str> {
        self.piece(node, |n| n.uid_ref)
    }
    /// The type `xsi:type` gives the element, without its prefix.
    pub fn kind(&self, node: usize) -> Option<&str> {
        self.piece(node, |n| n.kind)
    }
    pub fn id(&self, node: usize) -> Option<&str> {
        self.piece(node, |n| n.id)
    }
    pub fn role(&self, node: usize) -> Option<&str> {
        self.piece(node, |n| n.role)
    }
    pub fn text(&self, node: usize) -> Option<&str> {
        self.piece(node, |n| n.text)
    }

    /// Every kept element, in the order of the file.
    pub fn all(&self) -> std::ops::Range<usize> {
        0..self.nodes.len()
    }

    pub fn children(&self, node: usize) -> impl Iterator<Item = usize> + '_ {
        let link = |i: u32| (i != NONE).then_some(i as usize);
        let mut at = self.nodes.get(node).and_then(|n| link(n.first));
        std::iter::from_fn(move || {
            let now = at.filter(|_| self.step())?;
            at = self.nodes.get(now).and_then(|n| link(n.next));
            Some(now)
        })
    }

    /// The children called `name`.
    pub fn each<'a>(&'a self, node: usize, name: &'a str) -> impl Iterator<Item = usize> + 'a {
        self.children(node).filter(move |c| self.name(*c) == name)
    }

    /// The first child called `name`.
    pub fn child(&self, node: usize, name: &str) -> Option<usize> {
        self.children(node).find(|c| self.name(*c) == name)
    }

    pub fn parent(&self, node: usize) -> Option<usize> {
        self.nodes.get(node).map(|n| n.parent).filter(|p| *p != NONE).map(|p| p as usize)
    }

    /// The nearest element called `name` around `node`.
    pub fn around(&self, node: usize, name: &str) -> Option<usize> {
        let mut at = node;
        while self.step() {
            at = self.parent(at)?;
            if self.name(at) == name {
                return Some(at);
            }
        }
        None
    }

    /// Count a step; false once there have been too many.
    pub fn step(&self) -> bool {
        self.steps.set(self.steps.get().saturating_add(1));
        !self.is_exhausted()
    }

    /// [`Self::step`] for `n` steps at once: something that is as long as that.
    pub fn steps(&self, n: usize) -> bool {
        self.steps.set(self.steps.get().saturating_add(u64::try_from(n).unwrap_or(u64::MAX)));
        !self.is_exhausted()
    }

    /// Leave only `steps` of [`MAX_STEPS`] from here on.
    #[cfg(test)]
    pub fn leave_steps(&self, steps: u64) {
        self.steps.set(MAX_STEPS.saturating_sub(steps));
    }

    /// Whether [`MAX_STEPS`] was reached: searches since then found nothing, whatever is there.
    pub fn is_exhausted(&self) -> bool {
        self.steps.get() > MAX_STEPS
    }
}

/// One more object of type `kind` in `kinds`. A made-up file can name any number of types: past a few
/// hundred they go under one name.
pub(super) fn count(kinds: &mut BTreeMap<String, usize>, kind: &str) {
    let short: String = kind.chars().take(80).collect();
    if let Some(n) = kinds.get_mut(&short) {
        *n += 1;
    } else {
        let name = if kinds.len() < 300 { short } else { "other".into() };
        *kinds.entry(name).or_default() += 1;
    }
}

/// Hand each attribute of an element to `take`: `xsi:type` by that name whatever its prefix, with the
/// prefix of its value left out, another by its name without a prefix.
pub(super) fn attributes(e: &BytesStart, at: u64, mut take: impl FnMut(&str, &str) -> Result<()>) -> Result<()> {
    raw_attributes(e, at, |key, value| match key.split_once(':') {
        Some((prefix, "type")) if prefix != "xmlns" => take("xsi:type", value.rsplit(':').next().unwrap_or_default()),
        _ => take(key, value),
    })
}

pub(super) fn raw_attributes(e: &BytesStart, at: u64, mut take: impl FnMut(&str, &str) -> Result<()>) -> Result<()> {
    for (i, attribute) in e.attributes().enumerate() {
        if i >= MAX_ATTRIBUTES {
            return Err(Error::Syntax { at, why: format!("an element has more than {MAX_ATTRIBUTES} attributes") });
        }
        let attribute = attribute.map_err(|e| Error::Syntax { at, why: e.to_string() })?;
        let key = std::str::from_utf8(attribute.key.into_inner()).unwrap_or_default();
        let value = attribute.normalized_value(quick_xml::XmlVersion::Implicit1_0).map_err(|e| broken(&e, at))?;
        take(key, &value)?;
    }
    Ok(())
}

/// The character a reference in a text stands for: a character reference (`&#172;`) or one of XML's
/// five named ones. Only a document type definition could say what another name stands for.
fn character(r: &BytesRef) -> Result<char> {
    let name = || r.decode().map(|n| n.chars().take(80).collect::<String>()).unwrap_or_default();
    if let Ok(Some(c)) = r.resolve_char_ref() {
        return Ok(c);
    }
    let name = name();
    quick_xml::escape::resolve_predefined_entity(&name).and_then(|c| c.chars().next()).ok_or(Error::Entity(name))
}

/// Why the XML can't be read on, with where.
fn broken(e: &quick_xml::Error, at: u64) -> Error {
    use quick_xml::errors::SyntaxError;
    use quick_xml::escape::EscapeError;
    match e {
        quick_xml::Error::Escape(EscapeError::UnrecognizedEntity(_, name)) => Error::Entity(name.chars().take(80).collect()),
        quick_xml::Error::Syntax(SyntaxError::InvalidBangMarkup) => Error::Syntax { at, why: e.to_string() },
        // Every other one is markup whose end is missing.
        quick_xml::Error::Syntax(_) => Error::Truncated,
        e => Error::Syntax { at, why: e.to_string() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kept_names_are_sorted() {
        assert!(KEPT.is_sorted());
    }
}

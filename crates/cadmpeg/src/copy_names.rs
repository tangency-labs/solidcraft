//! The names of a FreeCAD file's placed copies (its links, link arrays and groups). cadmpeg 0.7.13
//! names each after the internal id of the object that places it (`fcstd:native:object#Link001`);
//! here it takes that object's label, the name FreeCAD's tree shows (#45433).

use std::collections::HashMap;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::IdentityKey;
use quick_xml::events::{BytesStart, Event};

/// What starts the id of a FreeCAD object in cadmpeg's model; the object's internal name follows.
const OBJECT: &str = "fcstd:native:object#";

/// Name each placed copy of a FreeCAD file after its object's label. A copy in a link array takes
/// the label of its own element where the file keeps the elements as objects, else the array's.
/// An object without a label gives its internal name. Other formats' names stay as they are.
pub(crate) fn name_copies(ir: &mut CadIr) {
    let Some(objects) = ir.native.namespace("fcstd").and_then(|n| n.arenas().get("objects")) else { return };
    let records: HashMap<&str, _> = objects.iter().filter_map(|r| Some((r.id().strip_prefix(OBJECT)?, r))).collect();
    // Each object is read once: an array's copies, up to a million, all name the array.
    let mut read: HashMap<String, Named> = HashMap::new();
    let load = |read: &mut HashMap<String, Named>, object: &str| {
        if !read.contains_key(object) {
            let xml = records.get(object).and_then(|r| r.field("raw_xml"));
            let named = xml.as_ref().and_then(|x| x.as_str()).map(Named::read).unwrap_or_default();
            read.insert(object.to_string(), named);
        }
    };
    for copy in &mut ir.model.occurrences {
        let Some(object) = copy.native_ref.as_ref().and_then(|id| id.as_str().strip_prefix(OBJECT)) else { continue };
        load(&mut read, object);
        let element = element_index(copy.id.as_str()).and_then(|i| read.get(object)?.elements.get(i).cloned());
        if let Some(element) = &element {
            load(&mut read, element);
        }
        let label = |object: &str| read.get(object).and_then(|n| n.label.clone());
        // The id spells letters outside ASCII `%C3%9F`; the record has the name as written.
        let internal = || records.get(object).and_then(|r| r.field("name")).and_then(|n| n.as_str().map(str::to_string));
        let name = element.and_then(|e| label(&e)).or_else(|| label(object)).or_else(internal).unwrap_or_else(|| object.to_string());
        copy.name = Some(name);
    }
}

/// Which copy of a link array the placed copy `id` is (`fcstd:model:occurrence#<object>:<index>`,
/// with `/<group>` after it in a second group that lists the array). `None` for a single copy.
fn element_index(id: &str) -> Option<usize> {
    let (_, child) = id.rsplit_once(':')?;
    child.split('/').next()?.parse().ok()
}

/// What a FreeCAD object's element of `Document.xml` says of its copies' names.
#[derive(Default)]
struct Named {
    /// The `Label` property; `None` when there is none or it is blank.
    label: Option<String>,
    /// A link array's elements, in order (the `ElementList` property): each the internal name as
    /// an id spells it, what follows [`OBJECT`].
    elements: Vec<String>,
}

impl Named {
    /// Read `xml`, as far as it can be read:
    /// `<Property name="Label" ...><String value="Left foot"/></Property>` and
    /// `<Property name="ElementList" ...><LinkList count="1"><Link value="Link_i0"/></LinkList></Property>`.
    fn read(xml: &str) -> Named {
        let mut out = Named::default();
        let mut reader = quick_xml::Reader::from_str(xml);
        let mut property = String::new();
        while let Ok(event) = reader.read_event() {
            match event {
                Event::Start(e) if e.name().as_ref() == b"Property" => property = attribute(&e, "name").unwrap_or_default(),
                Event::End(e) if e.name().as_ref() == b"Property" => property.clear(),
                Event::Start(e) | Event::Empty(e) => match (property.as_str(), e.name().as_ref()) {
                    ("Label", b"String") => out.label = attribute(&e, "value").map(|v| v.trim().to_string()).filter(|v| !v.is_empty()),
                    // A link to nothing is no element: cadmpeg leaves it out of the array too.
                    ("ElementList", b"Link") => {
                        let name = attribute(&e, "value").filter(|v| !v.is_empty());
                        out.elements.extend(name.map(|n| IdentityKey::encode_segment(&n).into_string()));
                    }
                    _ => {}
                },
                Event::Eof => break,
                _ => {}
            }
        }
        out
    }
}

fn attribute(e: &BytesStart, key: &str) -> Option<String> {
    let a = e.try_get_attribute(key).ok()??;
    Some(a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok()?.into_owned())
}

/// The name a copy called `name` shows in the design: none where the name says nothing (empty, a
/// number, or a stock name such as `Body001`), and the design then numbers the copy after its
/// part. SolidCraft's STEP reader goes by the same rule, so a file read either way has the same
/// names.
pub(crate) fn shown_name(name: &str) -> Option<String> {
    let name = name.trim();
    let lower = name.to_ascii_lowercase();
    let counted = |rest: &str| rest.chars().all(|c| c.is_ascii_digit() || c.is_ascii_whitespace() || matches!(c, '_' | '-' | '(' | ')'));
    // A label a board tool makes from the copy's place in its own document: `=>[0:1:1:9]`.
    let writers = |tag: &str| tag.split(':').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
    let says_nothing = name.starts_with('(')
        || name.strip_prefix("=>[").and_then(|s| s.strip_suffix(']')).is_some_and(writers)
        || ["import", "unnamed", "none", "next assembly relationship"].contains(&lower.as_str())
        || lower.contains("step translator")
        || lower.contains("step processor")
        || lower.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '_' | ' '))
        || ["body", "solid", "shell"].iter().any(|word| lower.strip_prefix(word).is_some_and(counted));
    (!says_nothing).then(|| name.to_string())
}

/// `step`, a FreeCAD file as cadmpeg's STEP writer wrote it, with its placed copies numbered. The
/// writer gives each the id it has in cadmpeg's model, and a STEP reader names a copy by its id
/// where its name says nothing: `NAUO1`, as other programs number them, is no name.
pub(crate) fn number_copies(step: String) -> String {
    const COPY: &str = "NEXT_ASSEMBLY_USAGE_OCCURRENCE('";
    let mut parts = step.split(COPY);
    let mut out = String::with_capacity(step.len());
    out.push_str(parts.next().unwrap_or_default());
    for (i, part) in parts.enumerate() {
        out.push_str(COPY);
        match part.split_once('\'') {
            Some((id, rest)) if id.starts_with("fcstd:") => {
                out.push_str(&format!("NAUO{}'", i + 1));
                out.push_str(rest);
            }
            _ => out.push_str(part),
        }
    }
    out
}

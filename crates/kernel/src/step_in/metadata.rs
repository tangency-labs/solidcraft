//! Product metadata a STEP file gives (part number, description, revision, material, finish, free
//! properties), read from the exchange scx parsed (`scx_p21`): each `PRODUCT_DEFINITION`'s own
//! fields, its formation's and its product's, and the `PROPERTY_DEFINITION`s that name it through
//! a `PRODUCT_DEFINITION_SHAPE` or a `SHAPE_ASPECT`, each with the text of its representation's
//! descriptive item. Mapped to SolidCraft's names, with the file's placeholders and bad values
//! left out and said.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::StepMetadata;
use super::p21::{Exchange, Param};

/// Most free properties a product keeps, and the longest text and name, matching
/// `solidcraft_doc::metadata`'s limits (the kernel cannot depend on the design crate).
const METADATA_MAX_KEYS: usize = 256;
const METADATA_MAX_TEXT_BYTES: usize = 4096;
const METADATA_MAX_NAME_BYTES: usize = 128;

/// SolidCraft's own property names: a STEP property of one of these names is mapped to the
/// matching field, never kept as a free property.
const METADATA_KNOWN: &[&str] = &[
    "project",
    "part_number",
    "revision",
    "author",
    "organization",
    "description",
    "material",
    "finish",
    "license",
    "bom_type",
    "bom_quantity",
    "virtual",
];

/// The fields that are [`StepMetadata`]'s own, not free properties.
const FIELDS: [&str; 5] = ["part_number", "description", "revision", "material", "finish"];

/// The file's properties, by the product definition they belong to, and what reading them said.
pub(super) struct Properties {
    /// Product definition → its properties, `(name, value)` in file order.
    by_definition: HashMap<u64, Vec<(String, String)>>,
    /// What indexing the properties found wrong with the file.
    pub(super) warnings: Vec<String>,
}

impl Properties {
    /// Every property `ex` gives a product definition.
    pub(super) fn index(ex: &Exchange) -> Properties {
        // A shape (PRODUCT_DEFINITION_SHAPE, SHAPE_ASPECT) or property → what it defines.
        let mut defines: HashMap<u64, u64> = HashMap::new();
        let mut defs: BTreeMap<u64, (String, String, u64)> = BTreeMap::new(); // property → (name, description, definition)
        let mut reps: HashMap<u64, u64> = HashMap::new(); // property → representation
        for (id, e) in ex.instances() {
            let p = e.params();
            let rf = |i: usize| p.get(i).and_then(Param::as_ref_id);
            match e.name() {
                "PRODUCT_DEFINITION_SHAPE" | "SHAPE_ASPECT" | "PROPERTY_DEFINITION" => {
                    let Some(d) = rf(2) else { continue };
                    defines.insert(id, d);
                    if e.name() == "PROPERTY_DEFINITION" {
                        defs.insert(id, (text_param(p.first()), text_param(p.get(1)), d));
                    }
                }
                "PROPERTY_DEFINITION_REPRESENTATION" => {
                    if let (Some(property), Some(representation)) = (rf(0), rf(1)) {
                        reps.insert(property, representation);
                    }
                }
                _ => {}
            }
        }
        let mut out = Properties { by_definition: HashMap::new(), warnings: Vec::new() };
        for (property, (name, description, definition)) in defs {
            // A material property (its name and density, the CAx-IF practice) is the body's
            // physical material, read by `scx_step::material`, not a text property.
            if name.trim().eq_ignore_ascii_case("material property") {
                continue;
            }
            // What a file states to check its tolerances and datums by (their counts), which scx's
            // writer states with them: read with the PMI, never a property of a part.
            if name.trim().eq_ignore_ascii_case("pmi validation property") {
                continue;
            }
            let Some(representation) = reps.get(&property).copied() else { continue };
            let shown = if name.is_empty() { description.clone() } else { name.clone() };
            let Some(value) = property_value(ex, representation) else {
                // The figures a file states for its parts and assemblies, which scx reads (`validation`).
                if !["geometric validation property", "assembly validation property"].iter().any(|n| name.eq_ignore_ascii_case(n)) {
                    out.warnings.push(format!("property `{shown}` has no text value; skipped"));
                }
                continue;
            };
            let Some(pd) = product_definition_of(ex, definition, &defines) else {
                out.warnings.push(format!("property `{shown}` names no product; skipped"));
                continue;
            };
            out.by_definition.entry(pd).or_default().push((name, value));
        }
        out
    }

    /// The metadata the file gives product definition `pd`: its own fields and its properties,
    /// mapped to SolidCraft's names, with the file's placeholders and bad values left out; `warn`
    /// is told what was left out and why.
    pub(super) fn metadata(&self, ex: &Exchange, pd: u64, warn: &mut dyn FnMut(String)) -> StepMetadata {
        let fields = product_fields(ex, pd);
        let mut props: BTreeMap<String, String> = BTreeMap::new();
        let mut seen: HashSet<String> = HashSet::new();
        for (name, value) in self.by_definition.get(&pd).map(Vec::as_slice).unwrap_or_default() {
            let key = normalize_property_name(name);
            if !seen.insert(key.to_ascii_lowercase()) {
                warn(format!("property `{name}` is given more than once; the first is kept"));
                continue;
            }
            let is_field = FIELDS.contains(&key.as_str());
            if !is_field && METADATA_KNOWN.iter().any(|k| k.eq_ignore_ascii_case(&key)) {
                warn(format!("property `{name}` is a SolidCraft property name; skipped"));
                continue;
            }
            props.insert(key, value.clone());
        }
        let prop = |k: &str| props.get(k).map_or("", String::as_str);
        // The product's own id first (main #30509): a product definition's id names a view of it
        // (`design`), not the part. An explicit property may be a name a generic one would be.
        let part_number = [(fields.product_id.as_str(), false), (prop("part_number"), true), (prop("drawing_number"), true)]
            .into_iter()
            .find(|(v, explicit)| !placeholder_identifier(v) && (*explicit || !generic_name(v)) && metadata_text_ok(v))
            .map(|(v, _)| v.to_string());
        let description =
            [fields.pd_description.as_str(), fields.product_description.as_str(), fields.formation_description.as_str(), prop("description")]
                .into_iter()
                .find(|v| usable(v) && metadata_text_ok(v))
                .map(str::to_string);
        let revision = props.get("revision").filter(|v| usable_identifier(v) && metadata_text_ok(v)).cloned().or_else(|| {
            let id = fields.formation_id.trim();
            (usable_identifier(id) && metadata_text_ok(id)).then(|| id.to_string())
        });
        let material = props.get("material").filter(|v| !v.trim().is_empty()).cloned();
        let finish = props.get("finish").filter(|v| !v.trim().is_empty()).cloned();
        let mut keep = |what: &str, value: Option<String>| match value {
            Some(v) if metadata_text_ok(&v) => v,
            Some(_) => {
                warn(format!("{what} is longer than {METADATA_MAX_TEXT_BYTES} bytes or has a control character; skipped"));
                String::new()
            }
            None => String::new(),
        };
        let mut meta = StepMetadata {
            part_number: keep("part number", part_number),
            description: keep("description", description),
            revision: keep("revision", revision),
            material: keep("material", material),
            finish: keep("finish", finish),
            properties: BTreeMap::new(),
        };
        for (name, value) in props {
            if FIELDS.contains(&name.as_str()) {
                continue;
            }
            if !metadata_name_ok(&name) {
                let shown: String = name.chars().take(64).collect();
                warn(format!("property name `{shown}` is not usable; skipped"));
                continue;
            }
            if !metadata_text_ok(&value) {
                warn(format!("property `{name}` is longer than {METADATA_MAX_TEXT_BYTES} bytes or has a control character; skipped"));
                continue;
            }
            if meta.properties.len() >= METADATA_MAX_KEYS {
                warn(format!("more than {METADATA_MAX_KEYS} free properties; the rest are skipped"));
                break;
            }
            meta.properties.insert(name, value);
        }
        meta
    }
}

/// The text of the first descriptive item in representation `rep` (`None`: no text item).
fn property_value(ex: &Exchange, rep: u64) -> Option<String> {
    let items = ex.get(rep)?.params().get(1)?.as_list()?;
    for item in items.iter().filter_map(Param::as_ref_id) {
        let Some(e) = ex.get(item) else { continue };
        let p = e.params();
        let nonblank = |i: usize| p.get(i).and_then(Param::as_str).map(str::trim).filter(|s| !s.is_empty());
        let text = match e.name() {
            "DESCRIPTIVE_REPRESENTATION_ITEM" => nonblank(1).or_else(|| nonblank(0)),
            "REPRESENTATION_ITEM" => nonblank(0),
            _ => None,
        };
        if let Some(text) = text {
            return Some(text.to_string());
        }
    }
    None
}

/// The product definition `definition` names, through a `PRODUCT_DEFINITION_SHAPE` or a
/// `SHAPE_ASPECT` (`None`: it names none).
fn product_definition_of(ex: &Exchange, definition: u64, defines: &HashMap<u64, u64>) -> Option<u64> {
    let mut d = definition;
    for _ in 0..3 {
        match ex.get(d)?.name() {
            "PRODUCT_DEFINITION" => return Some(d),
            "PRODUCT_DEFINITION_SHAPE" | "SHAPE_ASPECT" => d = *defines.get(&d)?,
            _ => return None,
        }
    }
    None
}

/// The product definition's own fields, as the file gives them.
#[derive(Default)]
struct ProductFields {
    pd_description: String,
    formation_id: String,
    formation_description: String,
    product_id: String,
    product_description: String,
}

/// The product definition's own fields: its id and description, its formation's id and
/// description, and its product's id and description.
fn product_fields(ex: &Exchange, pd: u64) -> ProductFields {
    let mut fields = ProductFields::default();
    let Some(pd_e) = ex.get(pd) else { return fields };
    let p = pd_e.params();
    fields.pd_description = text_param(p.get(1));
    let Some(pdf) = p.get(2).and_then(Param::as_ref_id).and_then(|id| ex.get(id)) else { return fields };
    let pp = pdf.params();
    fields.formation_id = text_param(pp.first());
    fields.formation_description = text_param(pp.get(1));
    let Some(prod) = pp.get(2).and_then(Param::as_ref_id).and_then(|id| ex.get(id)) else { return fields };
    let pr = prod.params();
    fields.product_id = text_param(pr.first());
    fields.product_description = text_param(pr.get(2));
    fields
}

/// A parameter's trimmed text (empty when it is not a string).
fn text_param(p: Option<&Param>) -> String {
    p.and_then(Param::as_str).map(str::trim).unwrap_or("").to_string()
}

/// A property name mapped to SolidCraft's spelling for its known aliases; other names keep the
/// file's spelling.
fn normalize_property_name(name: &str) -> String {
    let n = name.trim();
    match n.to_ascii_lowercase().as_str() {
        "part_number" | "part no" | "part number" => "part_number".into(),
        "description" => "description".into(),
        "revision" | "rev" => "revision".into(),
        "material" => "material".into(),
        "finish" => "finish".into(),
        "drawing_number" | "drawing no" | "drawing number" | "numer rysunku" => "drawing_number".into(),
        _ => n.to_string(),
    }
}

/// A name that says nothing about its product: empty, a placeholder an exporter gives, or a bare
/// number (the same rule `solidcraft_io` uses, kept here because the kernel cannot depend on it).
fn placeholder_name(n: &str) -> bool {
    let n = n.trim();
    let lower = n.to_ascii_lowercase();
    generic_name(n)
        || lower.contains("step translator")
        || lower.contains("step processor")
        || n.eq_ignore_ascii_case("none")
        || n.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '_' | ' '))
}

/// A name no product goes by: empty, parenthesised, `Import`, `Unnamed`, or a body, solid or
/// shell numbered.
fn generic_name(n: &str) -> bool {
    let n = n.trim();
    n.is_empty()
        || n.starts_with('(')
        || n.eq_ignore_ascii_case("import")
        || n.eq_ignore_ascii_case("unnamed")
        || ["body", "solid", "shell"].iter().any(|prefix| {
            n.get(..prefix.len()).is_some_and(|s| s.eq_ignore_ascii_case(prefix))
                && n.get(prefix.len()..)
                    .is_some_and(|s| s.chars().all(|c| c.is_ascii_digit() || c.is_ascii_whitespace() || matches!(c, '_' | '-' | '(' | ')')))
        })
}

/// An occurrence name that says nothing about the occurrence: a [`placeholder_name`], or a label a
/// writer makes from the place of the occurrence in its own document (`=>[0:1:1:9]`, which board
/// tools' exports give inner occurrences).
pub(super) fn placeholder_occurrence(n: &str) -> bool {
    // Creo's boilerplate occurrence name (main #34564).
    placeholder_name(n) || writer_label(n) || n.trim().eq_ignore_ascii_case("next assembly relationship")
}

/// `=>[` and `]` around numbers joined by `:`.
pub(super) fn writer_label(n: &str) -> bool {
    n.trim()
        .strip_prefix("=>[")
        .and_then(|s| s.strip_suffix(']'))
        .is_some_and(|tag| tag.split(':').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())))
}

fn usable(text: &str) -> bool {
    !placeholder_name(text)
}

/// An identifier that names nothing: empty, or an explicit placeholder an exporter gives
/// (`NONE`, `UNKNOWN`, `ANY`, a translator's name; main #30509). Unlike [`placeholder_name`], a
/// bare number is a valid identifier (a part number or a revision), so it is kept.
fn placeholder_identifier(n: &str) -> bool {
    let n = n.trim();
    let lower = n.to_ascii_lowercase();
    n.is_empty()
        || lower.contains("step translator")
        || lower.contains("step processor")
        || ["none", "unknown", "any"].iter().any(|v| n.eq_ignore_ascii_case(v))
}

pub(super) fn usable_identifier(text: &str) -> bool {
    !generic_name(text) && !placeholder_identifier(text)
}

/// A metadata text: at most [`METADATA_MAX_TEXT_BYTES`], with line breaks and tabs but no other
/// control character.
fn metadata_text_ok(text: &str) -> bool {
    text.len() <= METADATA_MAX_TEXT_BYTES && !text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

/// A free property's name: 1 to [`METADATA_MAX_NAME_BYTES`] bytes, no control character.
fn metadata_name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= METADATA_MAX_NAME_BYTES && !name.chars().any(char::is_control)
}

#[cfg(test)]
mod creo_occurrence_name_tests {
    use super::placeholder_occurrence;

    #[test]
    fn creo_boilerplate_occurrence_name_is_a_placeholder() {
        assert!(placeholder_occurrence("Next assembly relationship"));
        assert!(placeholder_occurrence("next assembly relationship"));
        assert!(!placeholder_occurrence("SPACER"));
    }
}

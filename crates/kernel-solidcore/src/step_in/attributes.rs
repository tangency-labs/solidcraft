//! The attributes, part numbers and material values a STEP file states, each with what the import
//! made of it (#36637). The file's own are read by [`solidcore_step::attributes`]. What becomes of
//! one is told from what the read made: the metadata of its part's component, and the material of
//! its part's bodies.

use std::collections::{BTreeMap, HashMap, HashSet};

use solidcore_step::attributes::{Attribute, Class, On, Source, Value, placed_part, read};
use solidcore_step::material;
use solidcore_step::p21::Param;
use solidcraft_kernel_api::import::{
    AttributeClass, AttributeFate, AttributeOn, AttributeUnused as Unused, AttributeValue, FileAttribute, FileAttributes,
};

use super::{METADATA_KNOWN, Reader, StepMetadata, metadata_name_ok, metadata_text_ok, normalize_property_name, usable, usable_identifier};

/// The longest text shown of a value, and of a name (bytes).
const SHOWN_VALUE_BYTES: usize = 1024;
const SHOWN_NAME_BYTES: usize = 256;

/// The properties that are a field of a part's metadata, by their name in the design.
pub(super) const FIELDS: [&str; 5] = ["part_number", "description", "revision", "material", "finish"];

/// A text property of a part ([`Reader::pd_properties`]).
#[derive(Clone)]
pub(super) struct TextProperty {
    /// Its `PROPERTY_DEFINITION`.
    pub entity: u64,
    /// The representation item that is its value.
    pub item: u64,
    pub name: String,
    pub value: String,
}

/// `text` as far as `most` bytes of it, whole characters.
pub(super) fn first_bytes(text: &str, most: usize) -> &str {
    let mut end = most.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or_default()
}

/// `text` as it is shown: cut to `most` bytes, and then ending in `…`.
fn shown(text: &str, most: usize) -> String {
    let text = text.trim();
    let cut = first_bytes(text, most);
    if cut.len() == text.len() { text.to_string() } else { format!("{cut}…") }
}

/// What became of the text property `name` of a part with the metadata `meta`.
fn property_fate(name: &str, value: &str, meta: &StepMetadata) -> AttributeFate {
    let key = normalize_property_name(name);
    let field = match key.as_str() {
        "part_number" => Some(&meta.part_number),
        "description" => Some(&meta.description),
        "revision" => Some(&meta.revision),
        "material" => Some(&meta.material),
        "finish" => Some(&meta.finish),
        _ => None,
    };
    if field.or_else(|| meta.properties.get(&key)).is_some_and(|kept| kept == value) {
        return AttributeFate::Metadata;
    }
    let another = match field {
        Some(kept) => !kept.is_empty(),
        None => meta.properties.keys().any(|k| k.eq_ignore_ascii_case(&key)),
    };
    AttributeFate::Unused(if another {
        Unused::OtherValueKept
    } else if field.is_none() && METADATA_KNOWN.iter().any(|k| k.eq_ignore_ascii_case(&key)) {
        Unused::ReservedName
    } else if !metadata_name_ok(&key) {
        Unused::NameNotUsable
    } else if field.is_some() || !metadata_text_ok(value) {
        Unused::ValueNotUsable
    } else {
        Unused::TooMany
    })
}

/// The rows and counts of [`FileAttributes`] as they are gathered.
#[derive(Default)]
struct Gathered {
    counts: BTreeMap<AttributeFate, usize>,
    /// How many are listed in the metadata, in a material and nowhere.
    listed: [usize; 3],
    rows: Vec<FileAttribute>,
}

impl Gathered {
    /// Count one of `fate`, and list it as `row` makes it while there is room for its kind.
    fn add(&mut self, fate: AttributeFate, row: impl FnOnce() -> FileAttribute) {
        *self.counts.entry(fate).or_default() += 1;
        let [metadata, material, unused] = &mut self.listed;
        let listed = match fate {
            AttributeFate::Metadata => metadata,
            AttributeFate::Material(_) => material,
            AttributeFate::Unused(_) => unused,
        };
        if *listed < FileAttributes::LISTED {
            *listed += 1;
            self.rows.push(row());
        }
    }
}

impl Reader {
    /// The attributes, part numbers and material values the file states, with what became of each;
    /// those of the definition `only` alone, when given. To be asked once the bodies are read.
    pub(super) fn file_attributes(&self, only: Option<Option<u64>>) -> FileAttributes {
        let stated = read(&self.ex);
        let texts: HashMap<u64, (u64, &TextProperty)> =
            self.pd_properties.iter().flat_map(|(pd, all)| all.iter().map(move |p| (p.entity, (*pd, p)))).collect();
        let aspects = if stated.iter().any(|a| a.class == Class::Material && matches!(a.on, On::Shape(_))) {
            material::aspect_items(&self.ex)
        } else {
            BTreeMap::new()
        };
        let mut out = Gathered::default();
        for a in &stated {
            let of = match a.on {
                On::Part(pd) | On::Shape(Some(pd)) => Some(pd),
                _ => None,
            };
            if only.is_some_and(|only| of.is_none() || of != only) {
                continue;
            }
            let value = a.value(&self.ex);
            let fate = if a.class == Class::Material { self.material_fate(a, value, &aspects) } else { self.text_fate(a, of, value, &texts) };
            out.add(fate, || self.attribute_row(a, value, fate));
        }
        let mut parts: Vec<u64> = self.metadata.keys().copied().filter(|pd| only.is_none_or(|only| only == Some(*pd))).collect();
        parts.sort_unstable();
        for pd in parts {
            self.part_fields(pd, &mut out);
        }
        FileAttributes { listed: out.rows, counts: out.counts.into_iter().collect() }
    }

    /// What became of an attribute that is no material's. `of`: the definition it is on, or whose
    /// shape.
    fn text_fate(&self, a: &Attribute, of: Option<u64>, value: Value<'_>, texts: &HashMap<u64, (u64, &TextProperty)>) -> AttributeFate {
        let text = matches!(value, Value::Text(_));
        let why = match (texts.get(&a.entity), value) {
            (_, Value::Missing) => Unused::NoValue,
            (_, Value::Unread) => Unused::NotRead,
            (Some((pd, p)), _) if a.item == Some(p.item) => match self.metadata.get(pd) {
                Some(meta) => return property_fate(&p.name, &p.value, meta),
                None => Unused::NoComponent,
            },
            _ => match of {
                None => Unused::NotOnAPart,
                Some(pd) if !self.metadata.contains_key(&pd) => Unused::NoComponent,
                Some(_) if text => Unused::OtherValueKept,
                Some(_) => Unused::NotText,
            },
        };
        AttributeFate::Unused(why)
    }

    /// What became of a material's value. `aspects`: the items of each shape aspect.
    fn material_fate(&self, a: &Attribute, value: Value<'_>, aspects: &BTreeMap<u64, Vec<u64>>) -> AttributeFate {
        let unused = AttributeFate::Unused;
        match value {
            Value::Missing => return unused(Unused::NoValue),
            Value::Unread => return unused(Unused::NotRead),
            _ => {}
        }
        if a.source != Source::Property {
            return unused(Unused::MaterialForm);
        }
        let (name, density) = match a.item {
            Some(item) => (material::material_name(&self.ex, item), material::density_of(&self.ex, item)),
            None => (None, None),
        };
        if name.is_none() && density.is_none() {
            return unused(Unused::MaterialValue);
        }
        let body = match a.on {
            On::Part(pd) => self.material_bodies.get(&(pd, None)),
            On::Shape(Some(pd)) => {
                let aspect = self.ex.get(a.entity).and_then(|e| e.record("PROPERTY_DEFINITION")?.get(2)?.as_ref_id());
                let items = aspect.and_then(|aspect| aspects.get(&aspect)).map(Vec::as_slice).unwrap_or_default();
                items.iter().find_map(|item| self.material_bodies.get(&(pd, Some(*item))))
            }
            _ => return unused(Unused::NotOnAPart),
        };
        let Some((index, given)) = body.and_then(|k| Some((*k, self.bodies.get(*k)?.material.as_ref()?))) else { return unused(Unused::NoBody) };
        if (name.is_some() && name == given.name) || (density.is_some() && density == given.density) {
            AttributeFate::Material(index)
        } else {
            unused(Unused::MaterialValue)
        }
    }

    /// The attribute as it is listed.
    fn attribute_row(&self, a: &Attribute, value: Value<'_>, fate: AttributeFate) -> FileAttribute {
        let (on, part) = match a.on {
            On::Part(pd) => (AttributeOn::Part, Some(pd)),
            On::Occurrence(id) => (AttributeOn::Occurrence, placed_part(&self.ex, id)),
            On::Shape(pd) => (AttributeOn::Shape, pd),
            On::Pmi => (AttributeOn::Pmi, None),
            On::Other => (AttributeOn::Other, None),
        };
        let mut unit = None;
        let value = match value {
            Value::Text(text) => Some(AttributeValue::Text(shown(text, SHOWN_VALUE_BYTES))),
            Value::Integer(n) => Some(AttributeValue::Integer(n)),
            Value::Number(x) => Some(AttributeValue::Real(x)),
            Value::Boolean(b) => Some(AttributeValue::Boolean(b)),
            Value::Measure { value, unit: of } => {
                unit = of.and_then(|of| solidcore_step::units::name(&self.ex, of));
                Some(AttributeValue::Measure(value))
            }
            Value::Missing | Value::Unread => None,
        };
        FileAttribute {
            part: self.shown_part(part),
            on,
            occurrence: match a.on {
                On::Occurrence(id) => self.occurrence_name(id).map(|name| shown(&name, SHOWN_NAME_BYTES)),
                _ => None,
            },
            name: shown(a.name(&self.ex), SHOWN_NAME_BYTES),
            component: Some(shown(a.component(&self.ex), SHOWN_NAME_BYTES)).filter(|name| !name.is_empty()),
            class: match a.class {
                Class::User => AttributeClass::User,
                Class::Pdm => AttributeClass::Pdm,
                Class::System => AttributeClass::System,
                Class::Material => AttributeClass::Material,
            },
            value,
            unit,
            fate,
        }
    }

    /// The file's name for the part of definition `pd`, as it is shown.
    fn shown_part(&self, pd: Option<u64>) -> String {
        pd.and_then(|pd| self.given_product_name(pd)).map(|name| shown(&name, SHOWN_NAME_BYTES)).unwrap_or_default()
    }

    /// The part number, revision and description the file gives the part of definition `pd` itself.
    /// One that says nothing, or only repeats the part's name, is none.
    fn part_fields(&self, pd: u64, out: &mut Gathered) {
        let Some(meta) = self.metadata.get(&pd) else { return };
        let given = self.product_fields(pd);
        let name = self.given_product_name(pd).unwrap_or_default();
        let says = |text: &str, usable: fn(&str) -> bool| usable(text) && text.trim() != name;
        let mut seen: HashSet<&str> = HashSet::new();
        for (field, text, usable, kept) in [
            ("part_number", &given.product_id, usable_identifier as fn(&str) -> bool, &meta.part_number),
            ("revision", &given.formation_id, usable_identifier, &meta.revision),
            ("description", &given.pd_description, usable, &meta.description),
            ("description", &given.product_description, usable, &meta.description),
            ("description", &given.formation_description, usable, &meta.description),
        ] {
            if !says(text, usable) || (field == "description" && !seen.insert(text)) {
                continue;
            }
            let fate = if kept.trim() == text.trim() {
                AttributeFate::Metadata
            } else {
                AttributeFate::Unused(if metadata_text_ok(text) { Unused::OtherValueKept } else { Unused::ValueNotUsable })
            };
            out.add(fate, || FileAttribute {
                part: shown(&name, SHOWN_NAME_BYTES),
                on: AttributeOn::Part,
                occurrence: None,
                name: field.to_string(),
                component: None,
                class: AttributeClass::Pdm,
                value: Some(AttributeValue::Text(shown(text, SHOWN_VALUE_BYTES))),
                unit: None,
                fate,
            });
        }
    }

    /// What is said of the properties skipped for one reason: `(alone, several)` word it for one
    /// property and for more, `names` are theirs.
    pub(super) fn say_skipped(&mut self, names: &[String], (alone, several): (&str, &str)) {
        let mut distinct: Vec<&str> = Vec::new();
        for name in names {
            if distinct.len() < 3 && !distinct.contains(&name.as_str()) {
                distinct.push(name);
            }
        }
        match distinct.as_slice() {
            [] => {}
            [name] if names.iter().all(|n| n == name) => {
                let message = format!("property `{name}` {alone}; skipped");
                for _ in names {
                    self.warn(message.clone());
                }
            }
            _ => {
                let quoted: Vec<String> = distinct.iter().map(|name| format!("`{}`", shown(name, SHOWN_NAME_BYTES))).collect();
                let more = if names.iter().all(|name| distinct.contains(&name.as_str())) { "" } else { " …" };
                self.warn(format!("{} properties {several}; skipped: {}{more}", names.len(), quoted.join(", ")));
            }
        }
    }
}

/// The text of parameter `p`, as far as a design keeps one and a little more, so one that is too
/// long is still seen to be. Thousands of properties can share one long text.
pub(super) fn text_of(p: Option<&Param>, most: usize) -> String {
    first_bytes(p.and_then(Param::as_str).unwrap_or_default().trim(), most + 4).to_string()
}

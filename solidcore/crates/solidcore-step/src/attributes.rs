//! The attributes a STEP file states: a named value on a part, on one placement of a part, on some
//! of a part's shape or on a record of its PMI (the CAx-IF recommended practices for user defined
//! attributes, version 1.8), and the values it states of a material. [`read`] lists them by entity;
//! what each says is read from the [`Exchange`] when it is asked for ([`Attribute::name`],
//! [`Attribute::value`]), so a list of a million attributes stays small.
//!
//! An attribute is a `PROPERTY_DEFINITION` whose `PROPERTY_DEFINITION_REPRESENTATION`s give its
//! values, one for each item of the representation. A `GENERAL_PROPERTY_ASSOCIATION` marks it as
//! one. Older files leave that out, so a named property alone is one too where its representation
//! is a plain `REPRESENTATION`: one of another kind belongs to what that kind describes.
//!
//! Listed as a material's ([`Class::Material`]):
//! - the values of a property named `material property`, or of a `MATERIAL_PROPERTY`. The material's
//!   name and its density are what [`crate::material`] reads;
//! - a `MATERIAL_DESIGNATION` of a part;
//! - the product a part is made from (`MAKE_FROM_USAGE_OPTION`) where that product is a material:
//!   it is in a material's category or states a material property.
//!
//! Not listed, as each has a reader of its own: a validation property (its name ends in
//! `validation property`) and the text of a PMI note (`semantic text`).
//!
//! Nothing here fails. The list has about as many values as the file has entities at most, however
//! many of its attributes share one long representation; an attribute's first value is always
//! listed, and the last one listed says how many more there are ([`Attribute::further`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::p21::{Entity, Exchange, Param};

/// The names the reader compares a property's with are shorter than this.
const KNOWN_NAME_BYTES: usize = 128;

/// A representation of more items than these is walked once, however many attributes share it.
const LONG_ITEMS: usize = 16;

/// Units of a context that are looked at: one for each kind of quantity is enough.
const CONTEXT_UNITS: usize = 64;

/// The categories of a product that is a material: the PDM schema usage guide's, and the stock
/// materials of the composite materials practice, with a space for `_`.
const MATERIAL_CATEGORIES: [&str; 8] = [
    "raw material",
    "isotropic material",
    "anisotropic material",
    "filament assembly",
    "discontinuous fiber assembly",
    "braided assembly",
    "woven assembly",
    "stock core",
];

/// What an attribute is on. Every id is an entity's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum On {
    /// A part: its `PRODUCT_DEFINITION`.
    Part(u64),
    /// One placement of a part: the usage that places it, or the entity that names one further
    /// down (`SPECIFIED_HIGHER_USAGE_OCCURRENCE`, `MULTI_LEVEL_REFERENCE_DESIGNATOR`).
    Occurrence(u64),
    /// Some of a part's shape, such as a face: the part's `PRODUCT_DEFINITION`, where the file says
    /// it.
    Shape(Option<u64>),
    /// A dimension, a tolerance, a datum or its target.
    Pmi,
    /// Anything else, or an entity the file does not have.
    Other,
}

/// Whose attribute it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// The user's, or the file does not say.
    User,
    /// A product data system's (`PDM property`, `customized PDM property`).
    Pdm,
    /// The writing system's own (`system property`).
    System,
    /// A value of a material.
    Material,
}

/// What states an attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// A `PROPERTY_DEFINITION`, or its subtype for a material.
    Property,
    /// A `MATERIAL_DESIGNATION`.
    Designation,
    /// A `MAKE_FROM_USAGE_OPTION`.
    MadeFrom,
}

/// One value of an attribute, by the entities that state it. The values of one property follow each
/// other in [`read`]'s list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attribute {
    /// The entity that states it.
    pub entity: u64,
    /// What kind of entity that is.
    pub source: Source,
    /// The `GENERAL_PROPERTY` it is associated with, if it is.
    pub general: Option<u64>,
    /// What it is on.
    pub on: On,
    /// Whose it is.
    pub class: Class,
    /// The representation that holds the value.
    pub representation: Option<u64>,
    /// The representation item that is the value.
    pub item: Option<u64>,
    /// How many more values its representation gives that are not listed; on the last one listed.
    pub further: usize,
}

/// What an attribute says, as the file writes it: nothing is converted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value<'a> {
    /// A text.
    Text(&'a str),
    /// A whole number.
    Integer(i64),
    /// A number without a unit.
    Number(f64),
    /// Yes or no.
    Boolean(bool),
    /// A quantity.
    Measure {
        /// How much, in `unit`.
        value: f64,
        /// The unit (entity id, [`crate::units::name`]); `None` when the file gives none.
        unit: Option<u64>,
    },
    /// The file gives no value.
    Missing,
    /// A value of a kind that is not read, or no finite number.
    Unread,
}

/// The attributes the file states, in the order of the entities that state them.
pub fn read(ex: &Exchange) -> Vec<Attribute> {
    let links = Links::new(ex);
    let mut out = Vec::new();
    let mut looks = Looks { left: ex.entities.len(), long: HashMap::new() };
    for &(id, of) in &links.stated {
        let Some(e) = ex.get(id) else { continue };
        match of {
            Source::Property => property(ex, &links, id, e, &mut looks, &mut out),
            Source::Designation => designation(ex, id, e, &mut out),
            Source::MadeFrom => made_from(ex, &links, id, e, &mut out),
        }
    }
    out
}

/// How much of the file's representations is still listed.
struct Looks {
    /// The values still to be listed besides each attribute's first.
    left: usize,
    /// The items of the representations of more than [`LONG_ITEMS`], once walked.
    long: HashMap<u64, Vec<u64>>,
}

/// The relations between the file's properties, gathered in one walk over its entities.
#[derive(Default)]
struct Links {
    /// What may state an attribute, in id order.
    stated: Vec<(u64, Source)>,
    /// Property → representation, sorted by property and then as the file lists them.
    values: Vec<(u64, u64)>,
    /// Property → `GENERAL_PROPERTY`.
    general: BTreeMap<u64, u64>,
    /// The properties and general properties that are a group of others.
    groups: HashSet<u64>,
    /// The products of a material's category.
    materials: BTreeSet<u64>,
    /// The definitions a material property is on.
    with_material: BTreeSet<u64>,
}

impl Links {
    fn new(ex: &Exchange) -> Self {
        let mut out = Self::default();
        for (&id, e) in &ex.entities {
            for r in &e.records {
                let p = r.params.as_slice();
                match r.name.as_str() {
                    "PROPERTY_DEFINITION" | "MATERIAL_PROPERTY" => out.stated.push((id, Source::Property)),
                    "MATERIAL_DESIGNATION" => out.stated.push((id, Source::Designation)),
                    "MAKE_FROM_USAGE_OPTION" => out.stated.push((id, Source::MadeFrom)),
                    "PROPERTY_DEFINITION_REPRESENTATION" | "MATERIAL_PROPERTY_REPRESENTATION" => {
                        if let (Some(property), Some(rep)) = (reference(p, 0), reference(p, 1)) {
                            out.values.push((property, rep));
                        }
                    }
                    "GENERAL_PROPERTY_ASSOCIATION" => {
                        if let (Some(general), Some(property)) = (reference(p, 2), reference(p, 3)) {
                            out.general.entry(property).or_insert(general);
                        }
                    }
                    "GENERAL_PROPERTY_RELATIONSHIP" | "PROPERTY_DEFINITION_RELATIONSHIP" => {
                        if text(p, 0).trim().eq_ignore_ascii_case("decomposition") {
                            out.groups.extend(reference(p, 2));
                        }
                    }
                    "PRODUCT_RELATED_PRODUCT_CATEGORY" if !e.is_complex() && is_material_category(text(p, 0)) => {
                        out.materials.extend(p.get(2).and_then(Param::as_list).unwrap_or_default().iter().filter_map(Param::as_ref_id));
                    }
                    _ => {}
                }
            }
        }
        // A complex instance with two of these names states one attribute.
        out.stated.dedup_by_key(|(id, _)| *id);
        out.values.sort_by_key(|(property, _)| *property);
        for &(id, of) in &out.stated {
            if of == Source::Property
                && let Some(p) = ex.get(id).and_then(params)
                && is_material(ex.get(id), p)
                && let Some(On::Part(definition)) = reference(p, 2).map(|of| on(ex, of))
            {
                out.with_material.insert(definition);
            }
        }
        out
    }

    /// The representations of property `#id`, as the file lists them.
    fn representations(&self, id: u64) -> &[(u64, u64)] {
        let start = self.values.partition_point(|(property, _)| *property < id);
        let rest = self.values.get(start..).unwrap_or_default();
        rest.get(..rest.partition_point(|(property, _)| *property == id)).unwrap_or_default()
    }
}

/// The values of property `#id`.
fn property(ex: &Exchange, links: &Links, id: u64, e: &Entity, looks: &mut Looks, out: &mut Vec<Attribute>) {
    let Some(p) = params(e) else { return };
    let name = known(text(p, 0));
    if ends_with(name, "validation property") || name.eq_ignore_ascii_case("semantic text") {
        return;
    }
    let general = links.general.get(&id).copied();
    let class = if is_material(Some(e), p) { Class::Material } else { class_of(known(text(p, 1))) };
    let on = reference(p, 2).map_or(On::Other, |of| on(ex, of));
    let row = |representation, item| Attribute { entity: id, source: Source::Property, general, on, class, representation, item, further: 0 };
    let given = links.representations(id);
    if given.is_empty() {
        // A property without a value says nothing, unless the file calls it an attribute; one
        // that is a group of others is none itself.
        let group = links.groups.contains(&id) || general.is_some_and(|g| links.groups.contains(&g));
        if general.is_some() && !group {
            out.push(row(None, None));
        }
        return;
    }
    let marked = general.is_some() || class == Class::Material;
    let named = !is_blank(text(p, 0)) || !is_blank(text(p, 1));
    for &(_, rep) in given {
        let held = ex.get(rep);
        let plain = named && held.is_some_and(|r| r.has("REPRESENTATION"));
        if !marked && !plain {
            continue;
        }
        let items = held.and_then(items).unwrap_or_default();
        let refs = || items.iter().filter_map(Param::as_ref_id).collect::<Vec<u64>>();
        let short;
        let values = if items.len() > LONG_ITEMS {
            looks.long.entry(rep).or_insert_with(refs)
        } else {
            short = refs();
            &short
        };
        // The first value is always listed, so an attribute with one never goes without it however
        // many others there are.
        let listed = values.len().min(looks.left.max(1));
        looks.left = looks.left.saturating_sub(listed);
        out.extend(values.iter().take(listed).map(|item| row(Some(rep), Some(*item))));
        if listed == 0 {
            out.push(row(Some(rep), None));
        } else if let Some(last) = out.last_mut() {
            last.further = values.len() - listed;
        }
    }
}

/// The parts `MATERIAL_DESIGNATION` `#id` names a material for.
fn designation(ex: &Exchange, id: u64, e: &Entity, out: &mut Vec<Attribute>) {
    let of = e.record("MATERIAL_DESIGNATION").and_then(|p| p.get(1)?.as_list()).unwrap_or_default();
    let before = out.len();
    out.extend(of.iter().filter_map(Param::as_ref_id).map(|d| Attribute::of_material(id, Source::Designation, on(ex, d))));
    if out.len() == before {
        out.push(Attribute::of_material(id, Source::Designation, On::Other));
    }
}

/// The material product a part is made from, as `MAKE_FROM_USAGE_OPTION` `#id` says; its value is
/// that product's name.
fn made_from(ex: &Exchange, links: &Links, id: u64, e: &Entity, out: &mut Vec<Attribute>) {
    let Some((part, from)) = made_from_ends(e) else { return };
    if !links.with_material.contains(&from) && !product(ex, from).is_some_and(|(id, _)| links.materials.contains(&id)) {
        return;
    }
    out.push(Attribute::of_material(id, Source::MadeFrom, on(ex, part)));
}

impl Attribute {
    /// The material entity `#entity` names as a whole.
    fn of_material(entity: u64, source: Source, on: On) -> Self {
        Self { entity, source, general: None, on, class: Class::Material, representation: None, item: None, further: 0 }
    }

    /// Its name; empty when the file gives none. A material's value is named by the property's
    /// description, as `material property` says nothing of which it is.
    pub fn name<'a>(&self, ex: &'a Exchange) -> &'a str {
        if self.source != Source::Property {
            return "material";
        }
        let own = ex.get(self.entity).and_then(params).unwrap_or_default();
        let general = self.general.and_then(|g| ex.get(g)?.record("GENERAL_PROPERTY")).unwrap_or_default();
        let [first, second] =
            if self.class == Class::Material && known(text(own, 0)).eq_ignore_ascii_case(crate::material::NAME) { [1, 0] } else { [0, 1] };
        [text(own, first), text(general, 1), text(own, second)].into_iter().find(|n| !is_blank(n)).unwrap_or("")
    }

    /// The name the value itself has, where the attribute holds several (a check's result and the
    /// gap it measured); empty when the file gives none.
    pub fn component<'a>(&self, ex: &'a Exchange) -> &'a str {
        let Some(e) = self.item.and_then(|item| ex.get(item)) else { return "" };
        // A plain item's name is its value.
        if is_plain_item(e) { "" } else { text(e.record("REPRESENTATION_ITEM").unwrap_or(e.params()), 0) }
    }

    /// What it says.
    pub fn value<'a>(&self, ex: &'a Exchange) -> Value<'a> {
        let Some(e) = ex.get(self.entity) else { return Value::Missing };
        let named = |name: &'a str| if is_blank(name) { Value::Missing } else { Value::Text(name) };
        match self.source {
            Source::Designation => named(text(e.record("MATERIAL_DESIGNATION").unwrap_or_default(), 0)),
            Source::MadeFrom => {
                let product = made_from_ends(e).and_then(|(_, from)| product(ex, from)).map(|(_, p)| p).unwrap_or_default();
                let (id, name) = (text(product, 0), text(product, 1));
                named(if is_blank(name) { id } else { name })
            }
            Source::Property => match (self.representation, self.item.map(|item| ex.get(item))) {
                (_, Some(Some(item))) => value(ex, item, self.representation),
                (_, Some(None)) | (Some(_), None) => Value::Unread,
                (None, None) => Value::Missing,
            },
        }
    }
}

/// The value of representation item `e`, in representation `#rep`.
fn value<'a>(ex: &'a Exchange, e: &'a Entity, rep: Option<u64>) -> Value<'a> {
    let worded = |s: &'a str| if is_blank(s) { Value::Missing } else { Value::Text(s) };
    if is_plain_item(e) {
        return worded(text(e.params(), 0));
    }
    if let Some(p) = e.record("DESCRIPTIVE_REPRESENTATION_ITEM") {
        // Its name is the text where the description is empty.
        let (name, own) =
            if e.is_complex() { (text(e.record("REPRESENTATION_ITEM").unwrap_or_default(), 0), text(p, 0)) } else { (text(p, 0), text(p, 1)) };
        return worded(if is_blank(own) { name } else { own });
    }
    if let Some(p) = own(e, "MEASURE_REPRESENTATION_ITEM") {
        // A complex item keeps its value and unit in MEASURE_WITH_UNIT.
        let p = if e.is_complex() { e.record("MEASURE_WITH_UNIT").unwrap_or(p) } else { p };
        return measure(p.first(), || reference(p, 1));
    }
    if let Some(p) = own(e, "VALUE_REPRESENTATION_ITEM") {
        let Some(Param::Typed(kind, _)) = p.first() else { return number(p.first(), false) };
        return match kind.as_str() {
            "NUMERIC_MEASURE" => number(p.first(), false),
            "COUNT_MEASURE" => number(p.first(), true),
            // Its unit is the representation context's.
            kind => measure(p.first(), || context_unit(ex, rep?, kind)),
        };
    }
    let literal = |own: &'a [Param], record: &str| own.first().or_else(|| e.record(record)?.first());
    if let Some(p) = own(e, "INTEGER_REPRESENTATION_ITEM") {
        return number(literal(p, "LITERAL_NUMBER"), true);
    }
    if let Some(p) = own(e, "REAL_REPRESENTATION_ITEM") {
        return number(literal(p, "LITERAL_NUMBER"), false);
    }
    if let Some(p) = own(e, "BOOLEAN_REPRESENTATION_ITEM").or_else(|| own(e, "LOGICAL_REPRESENTATION_ITEM")) {
        return match literal(p, "BOOLEAN_LITERAL") {
            None | Some(Param::Null | Param::Derived) => Value::Missing,
            Some(p) => p.as_bool().map_or(Value::Unread, Value::Boolean),
        };
    }
    Value::Unread
}

/// A number: whole where `whole` and it is one, however the file writes it.
fn number(p: Option<&Param>, whole: bool) -> Value<'_> {
    match p {
        None | Some(Param::Null | Param::Derived) => Value::Missing,
        Some(p) => {
            let bare = match p {
                Param::Typed(_, v) => v.first().unwrap_or(p),
                p => p,
            };
            let whole = if whole { bare.as_i64().map(Value::Integer) } else { None };
            whole.or_else(|| bare.as_f64().map(Value::Number)).unwrap_or(Value::Unread)
        }
    }
}

/// The measure `p` in the unit `unit` gives. A descriptive measure is a text.
fn measure(p: Option<&Param>, unit: impl FnOnce() -> Option<u64>) -> Value<'_> {
    match p {
        None | Some(Param::Null | Param::Derived) => Value::Missing,
        Some(p) => match (p.as_f64(), p) {
            (Some(value), _) => Value::Measure { value, unit: unit() },
            (None, Param::Typed(_, v)) => v.first().and_then(Param::as_str).map_or(Value::Unread, Value::Text),
            _ => Value::Unread,
        },
    }
}

/// The unit representation `#rep`'s context gives a value of type `kind`: for a `LENGTH_MEASURE`
/// its `LENGTH_UNIT`.
fn context_unit(ex: &Exchange, rep: u64, kind: &str) -> Option<u64> {
    let kind = kind.strip_suffix("_MEASURE")?;
    let kind = kind.strip_prefix("POSITIVE_").or_else(|| kind.strip_prefix("NON_NEGATIVE_")).unwrap_or(kind);
    let unit = format!("{kind}_UNIT");
    let context = ex.get(rep).and_then(representation)?.get(2)?.as_ref_id()?;
    let units = ex.get(context)?.record("GLOBAL_UNIT_ASSIGNED_CONTEXT")?.first()?.as_list()?;
    units.iter().take(CONTEXT_UNITS).filter_map(Param::as_ref_id).find(|u| ex.get(*u).is_some_and(|e| e.has(&unit)))
}

/// What a property of `#id` is on: that entity, or whose shape it is.
fn on(ex: &Exchange, id: u64) -> On {
    let (mut at, mut of_shape) = (id, false);
    for _ in 0..3 {
        let Some(e) = ex.get(at) else { break };
        if e.has("PRODUCT_DEFINITION") || e.has("PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS") {
            return if of_shape { On::Shape(Some(at)) } else { On::Part(at) };
        }
        if is_usage(e) {
            return if of_shape { On::Shape(None) } else { On::Occurrence(at) };
        }
        if is_pmi(e) {
            return On::Pmi;
        }
        let of = match (e.record("PRODUCT_DEFINITION_SHAPE"), aspect(e)) {
            (Some(p), _) => p,
            (None, Some(p)) => {
                of_shape = true;
                p
            }
            (None, None) => break,
        };
        let Some(next) = reference(of, 2) else { break };
        at = next;
    }
    if of_shape { On::Shape(None) } else { On::Other }
}

/// The part one placement is of: the component the usage `#id` places, or the one it names further
/// down.
pub fn placed_part(ex: &Exchange, id: u64) -> Option<u64> {
    let mut e = ex.get(id)?;
    if let Some(p) = e.record("MULTI_LEVEL_REFERENCE_DESIGNATOR") {
        // It lists the usages from the top down.
        let path = p.iter().rev().find_map(Param::as_list)?;
        e = ex.get(path.last()?.as_ref_id()?)?;
    }
    if let Some(p) = e.record("PRODUCT_DEFINITION_OCCURRENCE") {
        return reference(p, 3);
    }
    let p = if e.is_complex() { e.record("PRODUCT_DEFINITION_RELATIONSHIP")? } else { e.params() };
    reference(p, 4)
}

/// Whether `e` places a part in an assembly, or names one placement further down.
fn is_usage(e: &Entity) -> bool {
    [
        "NEXT_ASSEMBLY_USAGE_OCCURRENCE",
        "ASSEMBLY_COMPONENT_USAGE",
        "QUANTIFIED_ASSEMBLY_COMPONENT_USAGE",
        "SPECIFIED_HIGHER_USAGE_OCCURRENCE",
        "MULTI_LEVEL_REFERENCE_DESIGNATOR",
        "PRODUCT_DEFINITION_USAGE",
        "PRODUCT_DEFINITION_OCCURRENCE",
        "PRODUCT_DEFINITION_SPECIFIED_OCCURRENCE",
    ]
    .iter()
    .any(|n| e.has(n))
}

/// Whether `e` is a dimension, a tolerance, a datum or its target.
fn is_pmi(e: &Entity) -> bool {
    e.records.iter().any(|r| {
        r.name.ends_with("_TOLERANCE")
            || matches!(
                r.name.as_str(),
                "DATUM"
                    | "DATUM_FEATURE"
                    | "DATUM_SYSTEM"
                    | "DATUM_TARGET"
                    | "PLACED_DATUM_TARGET_FEATURE"
                    | "DIMENSIONAL_LOCATION"
                    | "DIMENSIONAL_SIZE"
                    | "ANGULAR_LOCATION"
                    | "ANGULAR_SIZE"
            )
    })
}

/// A shape aspect's parameters: `SHAPE_ASPECT`'s own, which its subtypes have too.
fn aspect(e: &Entity) -> Option<&[Param]> {
    e.record("SHAPE_ASPECT").or_else(|| (!e.is_complex() && e.name().ends_with("SHAPE_ASPECT")).then(|| e.params()))
}

/// The attributes (name, description, definition) of a property definition.
fn params(e: &Entity) -> Option<&[Param]> {
    e.record("PROPERTY_DEFINITION").filter(|p| !p.is_empty()).or_else(|| e.record("MATERIAL_PROPERTY"))
}

/// Whether property `e`, whose attributes are `p`, states a value of a material.
fn is_material(e: Option<&Entity>, p: &[Param]) -> bool {
    e.is_some_and(|e| e.has("MATERIAL_PROPERTY")) || known(text(p, 0)).eq_ignore_ascii_case(crate::material::NAME)
}

/// The part and the product it is made from.
fn made_from_ends(e: &Entity) -> Option<(u64, u64)> {
    let p = if e.is_complex() { e.record("PRODUCT_DEFINITION_RELATIONSHIP")? } else { e.params() };
    Some((reference(p, 3)?, reference(p, 4)?))
}

/// The product of definition `#id`, with its parameters (id, name, …).
fn product(ex: &Exchange, id: u64) -> Option<(u64, &[Param])> {
    let formation = reference(ex.get(id)?.params(), 2)?;
    let product = reference(ex.get(formation)?.params(), 2)?;
    Some((product, ex.get(product)?.record("PRODUCT")?))
}

fn is_material_category(name: &str) -> bool {
    let name = known(name).replace('_', " ");
    MATERIAL_CATEGORIES.iter().any(|c| name.eq_ignore_ascii_case(c))
}

/// A representation's attributes (name, items, context).
fn representation(e: &Entity) -> Option<&[Param]> {
    e.record("REPRESENTATION")
        .or_else(|| e.records.iter().find(|r| r.name.ends_with("REPRESENTATION") && r.params.len() >= 3).map(|r| r.params.as_slice()))
}

/// The items a representation lists.
fn items(e: &Entity) -> Option<&[Param]> {
    representation(e)?.get(1)?.as_list()
}

/// The parameters `e` has of its own as a `name`, after a representation item's name, which a
/// complex instance keeps in its `REPRESENTATION_ITEM` record.
fn own<'a>(e: &'a Entity, name: &str) -> Option<&'a [Param]> {
    let p = e.record(name)?;
    Some(if e.is_complex() { p } else { p.get(1..).unwrap_or_default() })
}

/// Whether `e` is a `REPRESENTATION_ITEM` and nothing more.
fn is_plain_item(e: &Entity) -> bool {
    !e.is_complex() && e.name() == "REPRESENTATION_ITEM"
}

/// The entity parameter `at` names.
fn reference(p: &[Param], at: usize) -> Option<u64> {
    p.get(at).and_then(Param::as_ref_id)
}

/// The text of parameter `at` (empty: none).
fn text(p: &[Param], at: usize) -> &str {
    p.get(at).and_then(Param::as_str).unwrap_or("")
}

/// Whether `s` holds nothing but spaces. A text that begins with a page of them is taken for one,
/// so a file whose attributes share a long one is not looked through for each.
fn is_blank(s: &str) -> bool {
    s.chars().take(KNOWN_NAME_BYTES).all(char::is_whitespace)
}

/// `name` without the spaces around it, to compare with the names this module knows. One longer
/// than those is none of them, and comes back empty.
fn known(name: &str) -> &str {
    if name.len() > KNOWN_NAME_BYTES { "" } else { name.trim() }
}

/// Whether `name` ends in `end`, in either case.
fn ends_with(name: &str, end: &str) -> bool {
    name.len().checked_sub(end.len()).and_then(|at| name.get(at..)).is_some_and(|tail| tail.eq_ignore_ascii_case(end))
}

/// Whose attribute a property's description says it is.
fn class_of(description: &str) -> Class {
    if ["PDM property", "customized PDM property"].iter().any(|c| description.eq_ignore_ascii_case(c)) {
        Class::Pdm
    } else if description.eq_ignore_ascii_case("system property") {
        Class::System
    } else {
        Class::User
    }
}

#[cfg(test)]
#[path = "attributes_tests.rs"]
mod tests;

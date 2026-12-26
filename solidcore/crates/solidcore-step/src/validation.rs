//! The validation properties a STEP file states for its parts (the CAx-IF recommended practice for
//! geometric and assembly validation properties): a part's volume, surface area and centre, which
//! the writing system adds so that a reader can check what it built. [`read`] takes them from the
//! parsed [`Exchange`] in millimetres; [`check`] compares them with what the importer measured of
//! the bodies it built. Each value ends as one [`Row`]: it matches, it differs, or it was not
//! checked, and why. A face left out, a hole not cut or a part placed wrong shows there, where the
//! import would otherwise look whole.
//!
//! A property is a `PROPERTY_DEFINITION` named `geometric validation property` on a part's
//! `PRODUCT_DEFINITION_SHAPE`, whose `PROPERTY_DEFINITION_REPRESENTATION` gives a representation
//! of its values:
//! - `MEASURE_REPRESENTATION_ITEM`s named `volume measure` (a `VOLUME_MEASURE`), and
//!   `surface area measure`, `wetted area measure` (the outer shells' area) and
//!   `independent surface area measure` (the surface models' area), each an `AREA_MEASURE`, in
//!   the unit the item gives (a derived unit of length units);
//! - `CARTESIAN_POINT`s named `centre point` (the solids' centre) and `surface centre point` (the
//!   surface models'), in the length unit of the representation's context.
//!
//! Anything else is not compared, and its row says so: a value of another kind (the length of
//! curves, a bounding box, an assembly's number of children, every property whose name ends in
//! `validation property` but the two above), a value of an assembly, of one placement or of some of
//! a part's geometry, and a value or a unit that cannot be read. Nothing here fails.

use std::collections::{BTreeMap, BTreeSet};

use solidcore::geom::vector3d::Vec3;
use solidcore::math::det;

use crate::p21::{Entity, Exchange, Param};
use crate::units;
use crate::{tessellated, topology};

/// How the name of every validation property ends (`geometric validation property`, …).
const FAMILY: &str = "validation property";

/// The most values [`read`] reads, and the most figures, and rows of values without one, it keeps:
/// an item can be listed by any number of properties, so a small file can state billions of
/// values. What comes after them is counted, as not checked ([`Reason::TooMany`]).
const LIMITS: Limits = Limits { values: 2_000_000, rows: 50_000 };

/// The most characters kept of a name the file gives a value, and the most looked at for them.
const MAX_NAME: usize = 60;
const MAX_NAME_READ: usize = 1000;

/// The items a file lists as solids; every other body item (a surface model, a shell of one, a
/// tessellated shell) is a sheet, whose figures are the independent surface's.
const SOLID_ITEMS: [&str; 4] = ["MANIFOLD_SOLID_BREP", "BREP_WITH_VOIDS", "FACETED_BREP", "TESSELLATED_SOLID"];

/// How far a volume, an area or a centre may be from the file's figure, as a fraction of it (of
/// the part's size, for a centre): validation properties are written to a few significant
/// figures, and the bodies are measured far finer than that.
pub const RELATIVE: f64 = 1e-3;

/// Whether the file lists the item `e` as a solid ([`SOLID_ITEMS`]), any of its partial records
/// counting: its part's volume, area and centre are the solids'.
pub fn is_solid(e: &Entity) -> bool {
    e.records.iter().any(|r| SOLID_ITEMS.contains(&r.name.as_str()))
}

/// What a property states, in millimetres, in the part's coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Quantity {
    /// The solids' volume (mm³).
    Volume(f64),
    /// The solids' surface area, every shell's (mm²).
    Area(f64),
    /// The area of the solids' outer shells (mm²).
    WettedArea(f64),
    /// The surface models' area (mm²).
    SheetArea(f64),
    /// The solids' centre (mm).
    Centre([f64; 3]),
    /// The surface models' centre (mm).
    SheetCentre([f64; 3]),
}

impl Quantity {
    /// What it is a figure of.
    pub fn kind(self) -> Kind {
        match self {
            Quantity::Volume(_) => Kind::Volume,
            Quantity::Area(_) => Kind::Area,
            Quantity::WettedArea(_) => Kind::WettedArea,
            Quantity::SheetArea(_) => Kind::SheetArea,
            Quantity::Centre(_) => Kind::Centre,
            Quantity::SheetCentre(_) => Kind::SheetCentre,
        }
    }

    /// Whether it is a figure of the surface models rather than of the solids.
    fn of_sheets(self) -> bool {
        matches!(self, Quantity::SheetArea(_) | Quantity::SheetCentre(_))
    }
}

/// What a stated value is a value of.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// See [`Quantity::Volume`].
    Volume,
    /// See [`Quantity::Area`].
    Area,
    /// See [`Quantity::WettedArea`].
    WettedArea,
    /// See [`Quantity::SheetArea`].
    SheetArea,
    /// See [`Quantity::Centre`].
    Centre,
    /// See [`Quantity::SheetCentre`].
    SheetCentre,
    /// An assembly's number of children.
    Children,
    /// The centre of the cubes an assembly's children are taken as (the notional solids).
    NotionalCentre,
    /// Anything else, by the file's own name for it (its first 60 characters).
    Other(String),
}

/// What a value is stated for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Subject {
    /// A part or an assembly: its `PRODUCT_DEFINITION` (entity id).
    Product(u64),
    /// Some of a part's geometry, such as one solid or face: the part's `PRODUCT_DEFINITION`.
    Geometry(u64),
    /// One placement of a part: its `NEXT_ASSEMBLY_USAGE_OCCURRENCE`.
    Placement(u64),
    /// Nothing the file holds, or something that is none of these.
    Unknown,
}

/// Why a value was not checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    /// It has no unit, or one whose size cannot be read.
    Unit,
    /// The property has no value, or one that is no number of its kind.
    Value,
    /// The file does not say what part it is for.
    NoPart,
    /// It is of a kind that is not compared.
    Kind,
    /// It is for an assembly, a placement or some of a part's geometry, whose figures are not
    /// compared.
    Subject,
    /// The part, or a body of it, was not imported.
    NotImported,
    /// The part has no body it is a figure of, or none that is shown.
    NoBody,
    /// A solid of the part came in as an open surface.
    Open,
    /// A body of the part is a mesh, whose figures are not those of the exact shape.
    Mesh,
    /// A body of the part has more than one shell, and the outer one's area is not measured alone.
    InnerShells,
    /// A body of the part could not be measured.
    Unmeasured,
    /// The file states more values than are read.
    TooMany,
}

/// How far what was measured is from a stated value, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Compared {
    /// The same figure, of the bodies the importer built.
    pub measured: Quantity,
    /// The difference of the two, or the distance of two centres.
    pub deviation: f64,
    /// The most the deviation may be for the value to match.
    pub limit: f64,
}

/// What came of a stated value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    /// What was measured is within the limit. This says nothing about the shape: two different
    /// shapes can have the same volume, area and centre.
    Matches(Compared),
    /// What was measured is further off than the limit.
    Differs(Compared),
    /// Nothing was compared.
    NotChecked(Reason),
}

/// One value a file states, and what came of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// What it is stated for.
    pub subject: Subject,
    /// What it is a value of.
    pub kind: Kind,
    /// The value, where it is a figure this module reads.
    pub stated: Option<Quantity>,
    /// Whether it matches.
    pub outcome: Outcome,
    /// How many values the row stands for: values without a figure are one row for each subject,
    /// kind and reason.
    pub count: usize,
}

/// The values a file states ([`read`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Values {
    /// The figures of its parts, for [`check`].
    pub stated: Vec<Stated>,
    /// Every other value, not checked.
    pub unchecked: Vec<Row>,
    /// The products (their `PRODUCT_DEFINITION`s) it states a value for, compared or not: a value of
    /// a drawn annotation, an attribute or a mesh is none of the product's.
    pub products: BTreeSet<u64>,
}

impl Values {
    /// Whether the file states none.
    pub fn is_empty(&self) -> bool {
        self.stated.is_empty() && self.unchecked.is_empty()
    }
}

/// One figure a file states for a part.
#[derive(Clone, Debug, PartialEq)]
pub struct Stated {
    /// The `PROPERTY_DEFINITION` (entity id).
    pub property: u64,
    /// The part: the `PRODUCT_DEFINITION` (entity id) whose shape the property is defined on.
    pub definition: u64,
    /// The figure.
    pub quantity: Quantity,
}

/// How much [`read`] reads and keeps ([`LIMITS`]).
#[derive(Clone, Copy)]
struct Limits {
    values: usize,
    rows: usize,
}

/// What a validation property's values are, by its name.
#[derive(Clone, Copy, PartialEq)]
enum Family {
    Geometric,
    Assembly,
    /// Of drawn annotations, attributes, meshes…: none of its values is the product's.
    Other,
}

/// A validation property.
struct Property {
    /// Its name ([`cut`]).
    name: String,
    family: Family,
    /// What its values are stated for ([`Subject::Unknown`] for [`Family::Other`]).
    subject: Subject,
    /// A representation of its values was found.
    answered: bool,
}

/// Values without a figure, counted by subject, kind and reason, and how many came after the limits.
struct Others {
    counts: BTreeMap<(Subject, Kind, Reason), usize>,
    most: usize,
    too_many: usize,
}

impl Others {
    fn add(&mut self, subject: Subject, kind: Kind, reason: Reason, times: usize) {
        let key = (subject, kind, reason);
        let full = self.counts.len() >= self.most;
        let n = match self.counts.get_mut(&key) {
            Some(n) => n,
            None if full => &mut self.too_many,
            None => self.counts.entry(key).or_insert(0),
        };
        *n = n.saturating_add(times);
    }
}

/// Every value the file's validation properties state. The figures of its parts come in the order
/// of their `PROPERTY_DEFINITION_REPRESENTATION`s and, within one, of the representation's items;
/// an item a part's geometric properties, or its assembly properties, list again is read once.
pub fn read(ex: &Exchange) -> Values {
    read_within(ex, LIMITS)
}

fn read_within(ex: &Exchange, limits: Limits) -> Values {
    let mut out = Values::default();
    let mut links: Vec<(u64, u64)> = Vec::new();
    let mut properties: BTreeMap<u64, Property> = BTreeMap::new();
    for (&id, e) in &ex.entities {
        if let Some(link) = e.record("PROPERTY_DEFINITION_REPRESENTATION")
            && let (Some(property), Some(rep)) = (link.first().and_then(Param::as_ref_id), link.get(1).and_then(Param::as_ref_id))
        {
            links.push((property, rep));
        }
        let Some((name, target)) = validation_property(e) else { continue };
        let family = if name.eq_ignore_ascii_case("geometric validation property") {
            Family::Geometric
        } else if name.eq_ignore_ascii_case("assembly validation property") {
            Family::Assembly
        } else {
            Family::Other
        };
        let subject = if family == Family::Other { Subject::Unknown } else { subject(ex, target) };
        if let Subject::Product(product) | Subject::Geometry(product) = subject {
            out.products.insert(product);
        }
        properties.insert(id, Property { name: cut(name), family, subject, answered: false });
    }
    // The items of each representation, its context, and how many entries of its list are no item;
    // `None` for one that lists nothing.
    let mut representations: BTreeMap<u64, Option<(Vec<u64>, Option<u64>, usize)>> = BTreeMap::new();
    let mut lengths: BTreeMap<u64, Option<f64>> = BTreeMap::new();
    // A `centre point` is another value in an assembly property than in a geometric one, so what was
    // read of a subject is kept apart by family.
    let mut lists: BTreeSet<(Subject, bool, u64)> = BTreeSet::new();
    let mut seen: BTreeSet<(Subject, bool, u64)> = BTreeSet::new();
    let mut others = Others { counts: BTreeMap::new(), most: limits.rows, too_many: 0 };
    let mut looked_at = 0usize;
    for (id, rep) in links {
        let Some(property) = properties.get_mut(&id) else { continue };
        let found = representations.entry(rep).or_insert_with(|| {
            let e = ex.get(rep)?;
            let (items, context) = topology::representation(e)?;
            let unread = topology::unread_entries(e);
            (unread > 0 || !items.is_empty()).then_some((items, context, unread))
        });
        let Some((items, context, unread)) = found else { continue };
        property.answered = true;
        if property.family == Family::Other {
            others.add(Subject::Unknown, Kind::Other(property.name.clone()), Reason::Kind, items.len().saturating_add(*unread));
            continue;
        }
        let (subject, assembly) = (property.subject, property.family == Family::Assembly);
        if !lists.insert((subject, assembly, rep)) {
            continue;
        }
        if *unread > 0 {
            others.add(subject, Kind::Other(String::new()), Reason::Value, *unread);
        }
        let length = context.and_then(|c| *lengths.entry(c).or_insert_with(|| units::context_length_mm(ex, c)));
        for (k, item) in items.iter().enumerate() {
            // Values read before are listed again without end only in a file made to be slow: past
            // as many of them as there are values to read, what follows is no longer told apart.
            if looked_at >= limits.values.saturating_mul(2) {
                others.too_many = others.too_many.saturating_add(items.len() - k);
                break;
            }
            looked_at += 1;
            let value_of = (subject, assembly, *item);
            if seen.contains(&value_of) {
                continue;
            }
            if seen.len() >= limits.values {
                others.too_many = others.too_many.saturating_add(1);
                continue;
            }
            seen.insert(value_of);
            let (kind, figure) = value(ex, *item, assembly, length);
            match (figure, subject) {
                (Ok(_), _) if out.stated.len() + out.unchecked.len() >= limits.rows => others.too_many = others.too_many.saturating_add(1),
                (Ok(quantity), Subject::Product(definition)) => out.stated.push(Stated { property: id, definition, quantity }),
                (Ok(quantity), _) => {
                    let reason = if subject == Subject::Unknown { Reason::NoPart } else { Reason::Subject };
                    out.unchecked.push(Row { subject, kind, stated: Some(quantity), outcome: Outcome::NotChecked(reason), count: 1 });
                }
                (Err(reason), _) => others.add(subject, kind, reason, 1),
            }
        }
    }
    for property in properties.into_values().filter(|p| !p.answered) {
        others.add(property.subject, Kind::Other(property.name), Reason::Value, 1);
    }
    if others.too_many > 0 {
        others.counts.insert((Subject::Unknown, Kind::Other(String::new()), Reason::TooMany), others.too_many);
    }
    out.unchecked.extend(others.counts.into_iter().map(|((subject, kind, reason), count)| Row {
        subject,
        kind,
        stated: None,
        outcome: Outcome::NotChecked(reason),
        count,
    }));
    out
}

/// The name of a validation property, and the entity it is defined on; `None` for anything else.
fn validation_property(e: &Entity) -> Option<(&str, Option<u64>)> {
    let p = e.record("PROPERTY_DEFINITION")?;
    let name = p.first().and_then(Param::as_str)?.trim();
    let end = name.len().checked_sub(FAMILY.len())?;
    name.get(end..).is_some_and(|n| n.eq_ignore_ascii_case(FAMILY)).then(|| (name, p.get(2).and_then(Param::as_ref_id)))
}

/// The first characters of a name the file gives, without control characters.
fn cut(name: &str) -> String {
    short(name).chars().filter(|c| !c.is_control()).take(MAX_NAME).collect()
}

/// `name` without the white space round it, of a very long one only its start: many values can share
/// one name, which is then looked at for each.
fn short(name: &str) -> &str {
    let end = name.char_indices().nth(MAX_NAME_READ).map_or(name.len(), |(i, _)| i);
    name.get(..end).unwrap_or(name).trim()
}

/// What a property defined on `target` is a property of.
fn subject(ex: &Exchange, target: Option<u64>) -> Subject {
    let is_product = |e: &Entity| e.has("PRODUCT_DEFINITION") || e.has("PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS");
    let of = |id: u64| {
        let e = ex.get(id)?;
        if is_product(e) {
            return Some(Subject::Product(id));
        }
        let of = e.record("PRODUCT_DEFINITION_SHAPE")?.get(2)?.as_ref_id()?;
        let e = ex.get(of)?;
        if is_product(e) { Some(Subject::Product(of)) } else { e.has("NEXT_ASSEMBLY_USAGE_OCCURRENCE").then_some(Subject::Placement(of)) }
    };
    let found = target.and_then(|id| {
        let Some(aspect) = ex.get(id)?.record("SHAPE_ASPECT") else { return of(id) };
        match of(aspect.get(2)?.as_ref_id()?)? {
            Subject::Product(product) => Some(Subject::Geometry(product)),
            other => Some(other),
        }
    });
    found.unwrap_or(Subject::Unknown)
}

/// What validation item `#id` is a value of, and the figure it states in millimetres (`length`: the
/// millimetres in its representation context's length unit), or why there is none.
/// `assembly`: it belongs to an `assembly validation property`.
fn value(ex: &Exchange, id: u64, assembly: bool, length: Option<f64>) -> (Kind, Result<Quantity, Reason>) {
    let Some(e) = ex.get(id) else { return (Kind::Other(String::new()), Err(Reason::Value)) };
    // A simple item carries its name first; a complex one in its REPRESENTATION_ITEM record.
    let name = if e.is_complex() { e.record("REPRESENTATION_ITEM").and_then(<[Param]>::first) } else { e.params().first() };
    let name = short(name.and_then(Param::as_str).unwrap_or(""));
    let kinds: &[(&str, Kind)] = if assembly {
        &[("number of children", Kind::Children), ("centre point", Kind::NotionalCentre)]
    } else {
        &[
            ("volume measure", Kind::Volume),
            ("surface area measure", Kind::Area),
            ("wetted area measure", Kind::WettedArea),
            ("independent surface area measure", Kind::SheetArea),
            ("centre point", Kind::Centre),
            ("surface centre point", Kind::SheetCentre),
        ]
    };
    let kind = kinds.iter().find(|(n, _)| name.eq_ignore_ascii_case(n)).map_or_else(|| Kind::Other(cut(name)), |(_, kind)| kind.clone());
    let figure = match kind {
        Kind::Volume => measure(ex, e, "VOLUME_MEASURE", 3).map(Quantity::Volume),
        Kind::Area => measure(ex, e, "AREA_MEASURE", 2).map(Quantity::Area),
        Kind::WettedArea => measure(ex, e, "AREA_MEASURE", 2).map(Quantity::WettedArea),
        Kind::SheetArea => measure(ex, e, "AREA_MEASURE", 2).map(Quantity::SheetArea),
        Kind::Centre => point(e, length).map(Quantity::Centre),
        Kind::SheetCentre => point(e, length).map(Quantity::SheetCentre),
        Kind::Children | Kind::NotionalCentre | Kind::Other(_) => Err(Reason::Kind),
    };
    (kind, figure)
}

/// The coordinates of a `CARTESIAN_POINT` in millimetres.
fn point(e: &Entity, length: Option<f64>) -> Result<[f64; 3], Reason> {
    let point = e.record("CARTESIAN_POINT").ok_or(Reason::Value)?;
    let coordinates = if e.is_complex() { point.first() } else { point.get(1) };
    let Some([x, y, z]) = coordinates.and_then(Param::as_list) else { return Err(Reason::Value) };
    let (Some(x), Some(y), Some(z)) = (x.as_f64(), y.as_f64(), z.as_f64()) else { return Err(Reason::Value) };
    let length = length.ok_or(Reason::Unit)?;
    let c = [x * length, y * length, z * length];
    if c.iter().all(|v| v.is_finite()) { Ok(c) } else { Err(Reason::Value) }
}

/// The value of a `MEASURE_REPRESENTATION_ITEM` that is a `name` (`VOLUME_MEASURE`, …), in cubic
/// or square millimetres (`dimension` 3 or 2).
fn measure(ex: &Exchange, e: &Entity, name: &str, dimension: i64) -> Result<f64, Reason> {
    let item = e.record("MEASURE_REPRESENTATION_ITEM").ok_or(Reason::Value)?;
    // A simple item is (name, value, unit); a complex one keeps its value and unit in
    // MEASURE_WITH_UNIT.
    let (value, unit) = if e.is_complex() {
        let with_unit = e.record("MEASURE_WITH_UNIT").ok_or(Reason::Value)?;
        (with_unit.first(), with_unit.get(1))
    } else {
        (item.get(1), item.get(2))
    };
    let value = value.filter(|v| matches!(v, Param::Typed(kind, _) if kind == name)).and_then(Param::as_f64).ok_or(Reason::Value)?;
    let scale = unit.and_then(Param::as_ref_id).and_then(|unit| scale(ex, unit, dimension)).ok_or(Reason::Unit)?;
    let v = value * scale;
    if v.is_finite() { Ok(v) } else { Err(Reason::Value) }
}

/// The cubic or square millimetres in unit `#id`: a derived unit (`DERIVED_UNIT`, `AREA_UNIT`,
/// `VOLUME_UNIT`) of a few length units whose sizes are stated and whose whole-number exponents add
/// up to `dimension`. `None` for any other unit.
fn scale(ex: &Exchange, id: u64, dimension: i64) -> Option<f64> {
    let e = ex.get(id)?;
    let elements = ["DERIVED_UNIT", "AREA_UNIT", "VOLUME_UNIT"].into_iter().find_map(|n| e.record(n)?.first()?.as_list())?;
    if elements.len() > 8 {
        return None;
    }
    let mut scale = 1.0;
    let mut sum = 0;
    for element in elements {
        let p = ex.get(element.as_ref_id()?)?.record("DERIVED_UNIT_ELEMENT")?;
        let mm = units::length_mm(ex, p.first()?.as_ref_id()?)?;
        let exponent = p.get(1)?.as_i64().filter(|x| (-3..=3).contains(x))?;
        sum += exponent;
        scale *= det::powi(mm, i32::try_from(exponent).ok()?);
    }
    (sum == dimension && scale.is_finite() && scale > 0.0).then_some(scale)
}

/// One body the importer built, measured in its part's coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    /// Its volume (mm³; 0 for an open body).
    pub volume: f64,
    /// Its surface area, every shell's (mm²).
    pub area: f64,
    /// How many shells it has.
    pub shells: usize,
    /// Its centre: of its volume, or of its area for an open body (mm).
    pub centroid: [f64; 3],
    /// Whether it is a closed solid.
    pub closed: bool,
}

/// A body item of a part (a solid, a surface model or a shell of one), as the importer read it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartItem {
    /// The file's item (entity id).
    pub item: u64,
    /// The body it became (the caller's index); `None` when it was not imported.
    pub body: Option<usize>,
}

/// A part (a product definition) at one place the importer read it.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// The `PRODUCT_DEFINITION` (entity id).
    pub definition: u64,
    /// It places parts of its own (an assembly).
    pub assembly: bool,
    /// Its own body items at this place, those that came in and those that did not, but those
    /// the file hides.
    pub items: Vec<PartItem>,
}

/// The parts a figure in `stated` is about, each at the first of `parts` that is its definition,
/// but assemblies: a figure on an assembly is a total over the parts it places, which the import
/// does not compose, so it is not compared, rather than compared with the assembly's own bodies
/// alone.
fn checked<'p>(stated: &[Stated], parts: &'p [Part]) -> BTreeMap<u64, &'p Part> {
    let wanted: BTreeSet<u64> = stated.iter().map(|s| s.definition).collect();
    let mut first: BTreeMap<u64, &Part> = BTreeMap::new();
    for part in parts.iter().filter(|p| wanted.contains(&p.definition)) {
        first.entry(part.definition).or_insert(part);
    }
    first.retain(|_, p| !p.assembly);
    first
}

/// The bodies [`check`] needs measured for `stated`: those of the parts its figures are about, in
/// index order.
pub fn covered(stated: &[Stated], parts: &[Part]) -> Vec<usize> {
    let bodies: BTreeSet<usize> = checked(stated, parts).values().flat_map(|p| p.items.iter().filter_map(|i| i.body)).collect();
    bodies.into_iter().collect()
}

/// What a part's bodies of one kind (solids, or sheets) add up to.
enum Totals {
    /// Nothing that can be compared, for this reason.
    Not(Reason),
    /// Their volume and area, their volume- and area-weighted centres (sums, not yet divided), and
    /// whether each has one shell.
    Sum { volume: f64, area: f64, by_volume: Vec3, by_area: Vec3, single_shells: bool },
}

/// The totals of `part`'s solids (`sheets` false) or sheets, from `measured`.
fn totals(ex: &Exchange, part: &Part, sheets: bool, measured: &BTreeMap<usize, Measured>) -> Totals {
    let (mut volume, mut area, mut by_volume, mut by_area, mut single_shells, mut any) = (0.0, 0.0, Vec3::ZERO, Vec3::ZERO, true, false);
    let mut unmeasured = false;
    let mut opened = false;
    let mut mesh = false;
    for i in &part.items {
        let Some(k) = i.body else { return Totals::Not(Reason::NotImported) };
        let e = ex.get(i.item);
        let solid = e.is_some_and(is_solid);
        if solid != sheets && e.is_some_and(tessellated::is_item) {
            mesh = true;
            continue;
        }
        let Some(m) = measured.get(&k).filter(|m| [m.volume, m.area].into_iter().chain(m.centroid).all(f64::is_finite)) else {
            unmeasured = true;
            continue;
        };
        match (solid, sheets) {
            (true, false) if !m.closed => opened = true,
            (true, false) | (false, true) => {
                let c = Vec3::from(m.centroid);
                volume += m.volume;
                area += m.area;
                by_volume += c * m.volume;
                by_area += c * m.area;
                single_shells &= m.shells <= 1;
                any = true;
            }
            _ => {}
        }
    }
    if unmeasured {
        Totals::Not(Reason::Unmeasured)
    } else if opened {
        Totals::Not(Reason::Open)
    } else if mesh {
        Totals::Not(Reason::Mesh)
    } else if !any {
        Totals::Not(Reason::NoBody)
    } else {
        Totals::Sum { volume, area, by_volume, by_area, single_shells }
    }
}

/// What came of each figure in `stated`, in their order: whether the bodies of its part match it,
/// or why it was not checked (a body item of the part did not come in, is a mesh, could not be
/// measured, or is a solid that came in open).
///
/// A part is checked at the first of `parts` that is its definition; an assembly is not
/// ([`covered`] says which bodies that needs). `measured` holds the bodies measured in their
/// part's coordinates. A solid's figures are its solids' totals (a volume-weighted centre), a
/// sheet's its surface models' (an area-weighted centre). A volume or an area matches when it is
/// within a thousandth of the file's figure, a centre when it is within a thousandth of the
/// part's size (the side of a cube of its volume, or of a square of its area); the outer area is
/// compared only when each body has one shell, the measured area being every shell's.
pub fn check(ex: &Exchange, stated: &[Stated], parts: &[Part], measured: &BTreeMap<usize, Measured>) -> Vec<Row> {
    let compared = checked(stated, parts);
    let assemblies: BTreeSet<u64> = parts.iter().filter(|p| p.assembly).map(|p| p.definition).collect();
    let mut sums: BTreeMap<(u64, bool), Totals> = BTreeMap::new();
    let mut outcome = |s: &Stated| {
        let Some(part) = compared.get(&s.definition) else {
            return Outcome::NotChecked(if assemblies.contains(&s.definition) { Reason::Subject } else { Reason::NotImported });
        };
        let sheets = s.quantity.of_sheets();
        match sums.entry((s.definition, sheets)).or_insert_with(|| totals(ex, part, sheets, measured)) {
            Totals::Not(reason) => Outcome::NotChecked(*reason),
            Totals::Sum { volume, area, by_volume, by_area, single_shells } => {
                compare(s.quantity, *volume, *area, *by_volume, *by_area, *single_shells)
            }
        }
    };
    stated
        .iter()
        .map(|s| Row { subject: Subject::Product(s.definition), kind: s.quantity.kind(), stated: Some(s.quantity), outcome: outcome(s), count: 1 })
        .collect()
}

/// `stated` compared with its part's totals ([`Totals::Sum`]).
fn compare(stated: Quantity, volume: f64, area: f64, by_volume: Vec3, by_area: Vec3, single_shells: bool) -> Outcome {
    let result = |measured: Quantity, off: f64, limit: f64| {
        // A distance past the largest number is that far off at least.
        let compared = Compared { measured, deviation: off.min(f64::MAX), limit };
        if off <= limit { Outcome::Matches(compared) } else { Outcome::Differs(compared) }
    };
    let scalar = |stated: f64, measured: f64, make: fn(f64) -> Quantity| result(make(measured), (measured - stated).abs(), RELATIVE * stated.abs());
    let centre = |stated: [f64; 3], weighted: Vec3, weight: f64, size: f64, make: fn([f64; 3]) -> Quantity| {
        let c = weighted * (1.0 / weight);
        if !(weight > 0.0) || ![c.x, c.y, c.z].into_iter().all(f64::is_finite) {
            return Outcome::NotChecked(Reason::Unmeasured);
        }
        result(make([c.x, c.y, c.z]), c.distance(Vec3::from(stated)), RELATIVE * size)
    };
    match stated {
        Quantity::Volume(v) => scalar(v, volume, Quantity::Volume),
        Quantity::Area(a) => scalar(a, area, Quantity::Area),
        Quantity::SheetArea(a) => scalar(a, area, Quantity::SheetArea),
        Quantity::WettedArea(a) if single_shells => scalar(a, area, Quantity::WettedArea),
        Quantity::WettedArea(_) => Outcome::NotChecked(Reason::InnerShells),
        Quantity::Centre(c) => centre(c, by_volume, volume, det::cbrt(volume), Quantity::Centre),
        Quantity::SheetCentre(c) => centre(c, by_area, area, area.sqrt(), Quantity::SheetCentre),
    }
}

#[cfg(test)]
#[path = "validation_tests.rs"]
mod tests;

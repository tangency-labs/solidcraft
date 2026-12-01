//! The geometric validation properties a STEP file states for its parts (the CAx-IF recommended
//! practice for geometric validation properties): a part's volume, surface area and centre, which
//! the writing system adds so that a reader can check what it built. [`read`] takes them from the
//! parsed [`Exchange`] in millimetres; [`check`] compares them with what the importer measured of
//! the bodies it built and words a warning for each part that differs. A face left out, a hole not
//! cut or a part placed wrong shows there, where the import would otherwise look whole.
//!
//! A property is a `PROPERTY_DEFINITION` named `geometric validation property` whose
//! `PROPERTY_DEFINITION_REPRESENTATION` gives a representation of its values:
//! - `MEASURE_REPRESENTATION_ITEM`s named `volume measure` (a `VOLUME_MEASURE`), and
//!   `surface area measure`, `wetted area measure` (the outer shells' area) and
//!   `independent surface area measure` (the surface models' area), each an `AREA_MEASURE`, in
//!   the unit the item gives (a derived unit of length units);
//! - `CARTESIAN_POINT`s named `centre point` (the solids' centre) and `surface centre point` (the
//!   surface models'), in the length unit of the representation's context.
//!
//! It is about a part when it is defined on the part's `PRODUCT_DEFINITION_SHAPE`, and about some
//! of a part's solids when it is defined on a `SHAPE_ASPECT` that identifies them (by a
//! `GEOMETRIC_ITEM_SPECIFIC_USAGE` or `ITEM_IDENTIFIED_REPRESENTATION_USAGE`, or by a
//! `SHAPE_DEFINITION_REPRESENTATION` of a property of the aspect). Anything else (a property of an
//! occurrence, of faces or curves, a figure in a unit that cannot be read) is not read: nothing
//! here fails.

use std::collections::BTreeMap;

use solidcore::geom::step_matrix::{Matrix4, inverse};
use solidcore::math::det;

use crate::p21::{Exchange, Param};
use crate::topology;
use crate::units::{self, UnitKind};

/// The name every geometric validation property carries.
const NAME: &str = "geometric validation property";

/// How far a volume, an area or a centre may be from the file's figure, as a fraction of it (of
/// the part's size, for a centre): validation properties are written to a few significant
/// figures, and the bodies are measured far finer than that.
pub const RELATIVE: f64 = 1e-3;

/// What a property states, in millimetres.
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
    /// The solids' centre, in the part's coordinates (mm).
    Centre([f64; 3]),
    /// The surface models' centre, in the part's coordinates (mm).
    SheetCentre([f64; 3]),
}

impl Quantity {
    /// How a warning names it.
    fn name(self) -> &'static str {
        match self {
            Quantity::Volume(_) => "volume",
            Quantity::Area(_) => "surface area",
            Quantity::WettedArea(_) => "outer surface area",
            Quantity::SheetArea(_) => "sheet area",
            Quantity::Centre(_) => "centre",
            Quantity::SheetCentre(_) => "sheet centre",
        }
    }

    /// Whether it is a figure of the surface models rather than of the solids.
    fn of_sheets(self) -> bool {
        matches!(self, Quantity::SheetArea(_) | Quantity::SheetCentre(_))
    }
}

/// What a property is about.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A part: the `PRODUCT_DEFINITION` (entity id) whose shape the property is defined on.
    Part(u64),
    /// The solids (entity ids, in id order) a shape aspect identifies.
    Solids(Vec<u64>),
}

/// One figure a file states.
#[derive(Clone, Debug, PartialEq)]
pub struct Stated {
    /// The `PROPERTY_DEFINITION` (entity id).
    pub property: u64,
    /// What it is about.
    pub target: Target,
    /// The figure.
    pub quantity: Quantity,
}

/// Every figure the file's geometric validation properties state, in the order of their
/// `PROPERTY_DEFINITION_REPRESENTATION`s and, within one, of the representation's items.
pub fn read(ex: &Exchange) -> Vec<Stated> {
    let mut stated = Vec::new();
    // The solids each shape aspect identifies, found once the file has a property on an aspect.
    let mut aspects: Option<BTreeMap<u64, Vec<u64>>> = None;
    for e in ex.entities.values() {
        let Some(link) = e.record("PROPERTY_DEFINITION_REPRESENTATION") else { continue };
        let (Some(property), Some(rep)) = (link.first().and_then(Param::as_ref_id), link.get(1).and_then(Param::as_ref_id)) else { continue };
        let Some(p) = ex.get(property).and_then(|e| e.record("PROPERTY_DEFINITION")) else { continue };
        if !p.first().and_then(Param::as_str).is_some_and(|n| n.trim().eq_ignore_ascii_case(NAME)) {
            continue;
        }
        let Some(target) = p.get(2).and_then(Param::as_ref_id).and_then(|t| target(ex, t, &mut aspects)) else { continue };
        let Some((items, context)) = ex.get(rep).and_then(topology::representation) else { continue };
        let length = context.map_or(1.0, |c| units::context(ex, c).units.len);
        for item in items {
            if let Some(quantity) = quantity(ex, item, length) {
                stated.push(Stated { property, target: target.clone(), quantity });
            }
        }
    }
    stated
}

/// What the property defined on `#id` is about: a part (on a `PRODUCT_DEFINITION_SHAPE` of a
/// product definition), or the solids a `SHAPE_ASPECT` identifies when every item it identifies
/// but placements is a solid or surface model. `None` for anything else.
fn target(ex: &Exchange, id: u64, aspects: &mut Option<BTreeMap<u64, Vec<u64>>>) -> Option<Target> {
    let e = ex.get(id)?;
    if let Some(p) = e.record("PRODUCT_DEFINITION_SHAPE") {
        let definition = p.get(2)?.as_ref_id()?;
        let d = ex.get(definition)?;
        return (d.has("PRODUCT_DEFINITION") || d.has("PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS")).then_some(Target::Part(definition));
    }
    if !e.has("SHAPE_ASPECT") {
        return None;
    }
    let identified = aspects.get_or_insert_with(|| aspect_items(ex)).get(&id)?;
    let mut solids = Vec::new();
    for &item in identified {
        let name = ex.get(item)?.name();
        if name == "AXIS2_PLACEMENT_3D" || name == "AXIS2_PLACEMENT_2D" {
            continue;
        }
        if !topology::is_solid_item(name) {
            return None;
        }
        solids.push(item);
    }
    solids.sort_unstable();
    solids.dedup();
    (!solids.is_empty()).then_some(Target::Solids(solids))
}

/// The items each shape aspect (by entity id) identifies: the identified items of every
/// `ITEM_IDENTIFIED_REPRESENTATION_USAGE` (a `GEOMETRIC_ITEM_SPECIFIC_USAGE` too) whose definition
/// is the aspect, and the items of every `SHAPE_DEFINITION_REPRESENTATION` whose definition is a
/// property of the aspect.
fn aspect_items(ex: &Exchange) -> BTreeMap<u64, Vec<u64>> {
    let mut items: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for e in ex.entities.values() {
        if let Some(usage) = e.record("GEOMETRIC_ITEM_SPECIFIC_USAGE").or_else(|| e.record("ITEM_IDENTIFIED_REPRESENTATION_USAGE")) {
            let Some(aspect) = usage.get(2).and_then(Param::as_ref_id) else { continue };
            let identified: Vec<u64> = match usage.get(4) {
                Some(Param::Ref(item)) => vec![*item],
                Some(Param::List(list)) => list.iter().filter_map(Param::as_ref_id).collect(),
                _ => continue,
            };
            items.entry(aspect).or_default().extend(identified);
        } else if let Some(sdr) = e.record("SHAPE_DEFINITION_REPRESENTATION") {
            let aspect = sdr
                .first()
                .and_then(Param::as_ref_id)
                .and_then(|p| ex.get(p))
                .and_then(|p| p.record("PROPERTY_DEFINITION").or_else(|| p.record("PRODUCT_DEFINITION_SHAPE")))
                .and_then(|p| p.get(2))
                .and_then(Param::as_ref_id)
                .filter(|a| ex.get(*a).is_some_and(|a| a.has("SHAPE_ASPECT")));
            let Some(aspect) = aspect else { continue };
            let Some((listed, _)) = sdr.get(1).and_then(Param::as_ref_id).and_then(|r| ex.get(r)).and_then(topology::representation) else {
                continue;
            };
            items.entry(aspect).or_default().extend(listed);
        }
    }
    items
}

/// The figure validation item `#id` states, scaled to millimetres (`length`: the millimetres in
/// its representation context's length unit), or `None` when it states none this module reads.
fn quantity(ex: &Exchange, id: u64, length: f64) -> Option<Quantity> {
    let e = ex.get(id)?;
    let named = |name: Option<&Param>, wanted: &str| name.and_then(Param::as_str).is_some_and(|n| n.trim().eq_ignore_ascii_case(wanted));
    if let Some(point) = e.record("CARTESIAN_POINT") {
        // A simple point carries its name first; a complex one in its REPRESENTATION_ITEM record.
        let (name, coordinates) =
            if e.is_complex() { (e.record("REPRESENTATION_ITEM")?.first(), point.first()) } else { (point.first(), point.get(1)) };
        let [x, y, z] = coordinates?.as_list()? else { return None };
        let c = [x.as_f64()? * length, y.as_f64()? * length, z.as_f64()? * length];
        if !c.iter().all(|v| v.is_finite()) {
            return None;
        }
        return if named(name, "centre point") {
            Some(Quantity::Centre(c))
        } else if named(name, "surface centre point") {
            Some(Quantity::SheetCentre(c))
        } else {
            None
        };
    }
    let item = e.record("MEASURE_REPRESENTATION_ITEM")?;
    // A simple item is (name, value, unit); a complex one keeps its name in REPRESENTATION_ITEM
    // and its value and unit in MEASURE_WITH_UNIT.
    let (name, value, unit) = if e.is_complex() {
        let measure = e.record("MEASURE_WITH_UNIT")?;
        (e.record("REPRESENTATION_ITEM")?.first(), measure.first(), measure.get(1))
    } else {
        (item.first(), item.get(1), item.get(2))
    };
    let Some(Param::Typed(kind, _)) = value else { return None };
    let (dimension, make): (i64, fn(f64) -> Quantity) = match kind.as_str() {
        "VOLUME_MEASURE" if named(name, "volume measure") => (3, Quantity::Volume),
        "AREA_MEASURE" if named(name, "surface area measure") => (2, Quantity::Area),
        "AREA_MEASURE" if named(name, "wetted area measure") => (2, Quantity::WettedArea),
        "AREA_MEASURE" if named(name, "independent surface area measure") => (2, Quantity::SheetArea),
        _ => return None,
    };
    let v = value?.as_f64()? * scale(ex, unit?.as_ref_id()?, dimension)?;
    v.is_finite().then(|| make(v))
}

/// The cubic or square millimetres in unit `#id`: a derived unit (`DERIVED_UNIT`, `AREA_UNIT`,
/// `VOLUME_UNIT`) of length units whose whole-number exponents add up to `dimension`. `None` for
/// any other unit.
fn scale(ex: &Exchange, id: u64, dimension: i64) -> Option<f64> {
    let e = ex.get(id)?;
    let elements = ["DERIVED_UNIT", "AREA_UNIT", "VOLUME_UNIT"].into_iter().find_map(|n| e.record(n)?.first()?.as_list())?;
    let mut scale = 1.0;
    let mut sum = 0;
    for element in elements {
        let p = ex.get(element.as_ref_id()?)?.record("DERIVED_UNIT_ELEMENT")?;
        let (UnitKind::Length, mm) = units::unit_factor(ex, p.first()?.as_ref_id()?)? else { return None };
        let exponent = p.get(1)?.as_i64().filter(|x| (-3..=3).contains(x))?;
        sum += exponent;
        scale *= det::powi(mm, i32::try_from(exponent).ok()?);
    }
    (sum == dimension && scale.is_finite() && scale > 0.0).then_some(scale)
}

/// One body the importer built and measured, where it built it (in the world).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    /// Its volume (mm³; 0 for an open body).
    pub volume: f64,
    /// Its surface area, every shell's (mm²).
    pub area: f64,
    /// How many shells it has.
    pub shells: usize,
    /// Its centre: of its volume, or of its area for an open body (mm, world).
    pub centroid: [f64; 3],
    /// Whether it is a closed solid.
    pub closed: bool,
}

/// A solid of a part, as the importer read it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Solid {
    /// The file's item (entity id): a solid or a surface model.
    pub item: u64,
    /// The body it became (the caller's index, for [`check`]'s `measure`); `None` when it was not
    /// imported.
    pub body: Option<usize>,
}

/// A part (a product definition) at one place the importer read it.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// The `PRODUCT_DEFINITION` (entity id).
    pub definition: u64,
    /// Its name, for the warnings (empty: it has none).
    pub name: String,
    /// It places parts of its own (an assembly).
    pub assembly: bool,
    /// Its placement in the world, in the kernel's row convention
    /// ([`solidcore::geom::step_matrix`]).
    pub world: Matrix4,
    /// Its own solids at this place, the ones that came in and the ones that did not, but those
    /// the file hides.
    pub solids: Vec<Solid>,
}

/// A warning for each figure in `stated` that the bodies of `parts` do not match, and for each
/// one that could not be checked because a solid it covers was not imported or came in open.
///
/// A part is checked at the first of `parts` that is its definition, and a shape aspect's solids
/// at the first part that holds each; a centre is compared in the part's coordinates. A figure on
/// an assembly is a total over the parts it places, which the import does not compose: it is not
/// compared, rather than compared with the assembly's own bodies alone. `measure` measures body
/// `k` (each at most once); `None` when it cannot be measured, which leaves its figures
/// unchecked. A volume or an area matches when it is within [`RELATIVE`] of the file's, a
/// centre when it is within [`RELATIVE`] of the part's size (the side of a cube of its volume, or
/// of a square of its area).
pub fn check(ex: &Exchange, stated: &[Stated], parts: &[Part], measure: &mut dyn FnMut(usize) -> Option<Measured>) -> Vec<String> {
    let mut first: BTreeMap<u64, &Part> = BTreeMap::new();
    let mut holder: BTreeMap<u64, &Part> = BTreeMap::new();
    for part in parts {
        first.entry(part.definition).or_insert(part);
        for s in &part.solids {
            holder.entry(s.item).or_insert(part);
        }
    }
    let mut measured: BTreeMap<usize, Option<Measured>> = BTreeMap::new();
    let mut warnings = Vec::new();
    for s in stated {
        // The solids the figure covers, each with the part whose coordinates it is stated in.
        let (name, covered): (&str, Vec<(Solid, &Part)>) = match &s.target {
            Target::Part(definition) => match first.get(definition) {
                Some(part) if !part.assembly => (&part.name, part.solids.iter().map(|s| (*s, *part)).collect()),
                _ => continue,
            },
            Target::Solids(items) => {
                let Some(part) = items.iter().find_map(|i| holder.get(i)) else { continue };
                let mut covered = Vec::new();
                for item in items {
                    match holder.get(item) {
                        Some(p) => covered.extend(p.solids.iter().filter(|s| s.item == *item).map(|s| (*s, *p))),
                        None => covered.push((Solid { item: *item, body: None }, *part)),
                    }
                }
                (&part.name, covered)
            }
        };
        let label = if name.trim().is_empty() { "a part".to_string() } else { format!("part '{}'", name.trim()) };
        let what = s.quantity.name();
        let sheets = s.quantity.of_sheets();
        // Each covered body of the figure's kind, measured, its centre in its part's coordinates.
        let mut bodies: Vec<Measured> = Vec::new();
        let mut missing = false;
        // A solid the reader could not close, come in as an open surface of the faces that read.
        let mut opened = false;
        for (solid, part) in covered {
            let Some(k) = solid.body else {
                missing = true;
                continue;
            };
            let Some(m) = *measured.entry(k).or_insert_with(|| measure(k)) else {
                missing = true;
                continue;
            };
            let Some(centroid) = inverse(&part.world).map(|back| apply(&back, m.centroid)) else {
                missing = true;
                continue;
            };
            let solid_item = ex.get(solid.item).is_some_and(|e| e.name() != "SHELL_BASED_SURFACE_MODEL");
            let sheet = !m.closed || !solid_item;
            if sheet == sheets {
                bodies.push(Measured { centroid, ..m });
            } else if !sheets && solid_item {
                opened = true;
            }
        }
        if missing {
            warnings.push(format!("{label}: its {what} the file states was not checked: some of its bodies were not imported"));
            continue;
        }
        if opened {
            warnings.push(format!("{label}: its {what} the file states was not checked: some of its solids came in as open surfaces"));
            continue;
        }
        if bodies.is_empty() {
            continue;
        }
        let total = |f: fn(&Measured) -> f64| bodies.iter().map(f).sum::<f64>();
        let scalar = |stated: f64, measured: f64, unit: &str| {
            let off = (measured - stated).abs();
            (off > RELATIVE * stated.abs()).then(|| {
                format!(
                    "{label}: the file states its {what} as {stated:.6} {unit}; it imported as {measured:.6} {unit} ({:.3}% off)",
                    100.0 * off / stated.abs().max(f64::MIN_POSITIVE)
                )
            })
        };
        let centre = |stated: [f64; 3], weight: fn(&Measured) -> f64| {
            let w = total(weight);
            if !(w > 0.0) {
                return None;
            }
            let c = bodies.iter().fold([0.0; 3], |[x, y, z], p| {
                let ([px, py, pz], wp) = (p.centroid, weight(p));
                [x + wp * px, y + wp * py, z + wp * pz]
            });
            let c = c.map(|v| v / w);
            let off = c.iter().zip(stated).map(|(a, b)| (a - b) * (a - b)).sum::<f64>().sqrt();
            let size = if sheets { w.sqrt() } else { det::cbrt(w) };
            let [sx, sy, sz] = stated;
            let [cx, cy, cz] = c;
            (off > RELATIVE * size).then(|| {
                format!("{label}: the file states its {what} at ({sx:.4}, {sy:.4}, {sz:.4}) mm; it imported at ({cx:.4}, {cy:.4}, {cz:.4}) mm, {off:.4} mm away")
            })
        };
        let warning = match s.quantity {
            Quantity::Volume(v) => scalar(v, total(|p| p.volume), "mm³"),
            Quantity::Area(a) | Quantity::SheetArea(a) => scalar(a, total(|p| p.area), "mm²"),
            // The outer shells' area: the measured area is every shell's, so only bodies of one
            // shell are compared.
            Quantity::WettedArea(a) if bodies.iter().all(|p| p.shells <= 1) => scalar(a, total(|p| p.area), "mm²"),
            Quantity::WettedArea(_) => None,
            Quantity::Centre(c) => centre(c, |p| p.volume),
            Quantity::SheetCentre(c) => centre(c, |p| p.area),
        };
        warnings.extend(warning);
    }
    warnings
}

/// Point `p` placed by `m` (the kernel's row convention: `p' = p·A + t`).
fn apply(m: &Matrix4, p: [f64; 3]) -> [f64; 3] {
    let [[a0, a1, a2, _], [b0, b1, b2, _], [c0, c1, c2, _], [t0, t1, t2, _]] = *m;
    let [x, y, z] = p;
    [x * a0 + y * b0 + z * c0 + t0, x * a1 + y * b1 + z * c1 + t1, x * a2 + y * b2 + z * c2 + t2]
}

#[cfg(test)]
#[path = "validation_tests.rs"]
mod tests;

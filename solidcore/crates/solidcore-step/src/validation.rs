//! The geometric validation properties a STEP file states for its parts (the CAx-IF recommended
//! practice for geometric validation properties): a part's volume, surface area and centre, which
//! the writing system adds so that a reader can check what it built. [`read`] takes them from the
//! parsed [`Exchange`] in millimetres, for an importer to compare with the bodies it built.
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

use solidcore::math::det;

use crate::p21::{Exchange, Param};
use crate::topology;
use crate::units::{self, UnitKind};

/// The name every geometric validation property carries.
const NAME: &str = "geometric validation property";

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

#[cfg(test)]
#[path = "validation_tests.rs"]
mod tests;

//! The geometric validation properties a STEP file states for its parts (the CAx-IF recommended
//! practice for geometric validation properties): a part's volume, surface area and centre, which
//! the writing system adds so that a reader can check what it built. [`read`] takes them from the
//! parsed [`Exchange`] in millimetres, for an importer to compare with the bodies it built.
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
//! Anything else is not read: a property of a shape aspect (some of a part's solids) or of an
//! occurrence, a figure of faces or curves, a figure in a unit that cannot be read. Nothing here
//! fails.

use std::collections::BTreeSet;

use solidcore::math::det;

use crate::p21::{Exchange, Param};
use crate::topology;
use crate::units::{self, UnitKind};

/// The name every geometric validation property carries.
const NAME: &str = "geometric validation property";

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

/// Every figure the file's geometric validation properties state for its parts, in the order of
/// their `PROPERTY_DEFINITION_REPRESENTATION`s and, within one, of the representation's items;
/// an item a part's properties list again is read once.
pub fn read(ex: &Exchange) -> Vec<Stated> {
    let mut stated = Vec::new();
    let mut seen: BTreeSet<(u64, u64)> = BTreeSet::new();
    for e in ex.entities.values() {
        let Some(link) = e.record("PROPERTY_DEFINITION_REPRESENTATION") else { continue };
        let (Some(property), Some(rep)) = (link.first().and_then(Param::as_ref_id), link.get(1).and_then(Param::as_ref_id)) else { continue };
        let Some(p) = ex.get(property).and_then(|e| e.record("PROPERTY_DEFINITION")) else { continue };
        if !p.first().and_then(Param::as_str).is_some_and(|n| n.trim().eq_ignore_ascii_case(NAME)) {
            continue;
        }
        let Some(definition) = p.get(2).and_then(Param::as_ref_id).and_then(|t| part(ex, t)) else { continue };
        let Some((items, context)) = ex.get(rep).and_then(topology::representation) else { continue };
        let length = context.map_or(1.0, |c| units::context(ex, c).units.len);
        for item in items {
            if !seen.insert((definition, item)) {
                continue;
            }
            if let Some(quantity) = quantity(ex, item, length) {
                stated.push(Stated { property, definition, quantity });
            }
        }
    }
    stated
}

/// The product definition whose shape `#id` is: a `PRODUCT_DEFINITION_SHAPE` of a
/// `PRODUCT_DEFINITION` (not of an occurrence). `None` for anything else.
fn part(ex: &Exchange, id: u64) -> Option<u64> {
    let definition = ex.get(id)?.record("PRODUCT_DEFINITION_SHAPE")?.get(2)?.as_ref_id()?;
    let d = ex.get(definition)?;
    (d.has("PRODUCT_DEFINITION") || d.has("PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS")).then_some(definition)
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

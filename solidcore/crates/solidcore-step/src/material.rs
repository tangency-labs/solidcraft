//! The physical materials a STEP file states for its parts (the CAx-IF recommended practices for
//! material identification and density, "material as property", their section 4): a material's
//! name and its density, which the writing system adds so that a reader can weigh what it built.
//! [`read`] takes them from the parsed [`Exchange`], the density in grams per cubic centimetre.
//!
//! A material is stated by `PROPERTY_DEFINITION`s named `material property`, each with a
//! `PROPERTY_DEFINITION_REPRESENTATION` that gives a representation of its values:
//! - a `DESCRIPTIVE_REPRESENTATION_ITEM`, whose description is the material's name and whose name
//!   is its id (the name is the id when the description is empty);
//! - a `MEASURE_REPRESENTATION_ITEM` whose unit is a `DERIVED_UNIT` of a mass unit to the power 1
//!   and length units to the powers -3 in all: the density, in that unit.
//!
//! The name and the density usually come in two properties of the same definition. A property is
//! of a part: its `PRODUCT_DEFINITION` or that definition's `PRODUCT_DEFINITION_SHAPE`; or of some
//! of its solids: a `SHAPE_ASPECT` whose own shape (a `PROPERTY_DEFINITION` of the aspect) a
//! `SHAPE_DEFINITION_REPRESENTATION` gives as a representation of those solids. Anything else is
//! not read: the "material as product" form (a material product the part is made from), a
//! property of an occurrence, a density in a unit that cannot be read. Nothing here fails.

use std::collections::BTreeMap;

use solidcore::math::det;

use crate::p21::{Exchange, Param};
use crate::topology;
use crate::units;

/// The name every material property carries.
pub(crate) const NAME: &str = "material property";

/// The most elements a unit of density is read with: a mass and one to three lengths are usual.
const DENSITY_ELEMENTS: usize = 16;

/// What a material property is about.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Target {
    /// A part: its `PRODUCT_DEFINITION` (entity id), every body of it.
    Definition(u64),
    /// Some of a part's solids: the `PRODUCT_DEFINITION` whose shape the `SHAPE_ASPECT` is of
    /// (`None` when it is not of a part's shape), and the items (entity ids) the aspect's
    /// representations list. The material is theirs where that part holds them, not where
    /// another part shares them.
    Items {
        /// The part whose shape the aspect is of.
        definition: Option<u64>,
        /// The items the aspect's shape lists.
        items: Vec<u64>,
    },
}

/// A material a file states, by what it is about.
#[derive(Clone, Debug, PartialEq)]
pub struct Stated {
    /// What it is about.
    pub target: Target,
    /// The material's name; `None` when the file gives only a density.
    pub name: Option<String>,
    /// Its density in grams per cubic centimetre; `None` when the file gives only a name.
    pub density: Option<f64>,
}

/// Every material the file states, one per target, in the order of the first
/// `PROPERTY_DEFINITION_REPRESENTATION` of each; a target's name and density come from its first
/// property that gives each.
pub fn read(ex: &Exchange) -> Vec<Stated> {
    let aspects = aspect_items(ex);
    let mut stated: Vec<Stated> = Vec::new();
    for e in ex.entities.values() {
        let Some(link) = e.record("PROPERTY_DEFINITION_REPRESENTATION") else { continue };
        let (Some(property), Some(rep)) = (link.first().and_then(Param::as_ref_id), link.get(1).and_then(Param::as_ref_id)) else { continue };
        let Some(p) = ex.get(property).and_then(|e| e.record("PROPERTY_DEFINITION")) else { continue };
        if !p.first().and_then(Param::as_str).is_some_and(|n| n.trim().eq_ignore_ascii_case(NAME)) {
            continue;
        }
        let Some(of) = p.get(2).and_then(Param::as_ref_id) else { continue };
        let target = match part(ex, of) {
            Some(definition) => Target::Definition(definition),
            None => match aspects.get(&of) {
                Some(items) if !items.is_empty() => {
                    let definition = ex.get(of).and_then(|e| e.record("SHAPE_ASPECT")).and_then(|a| a.get(2)).and_then(Param::as_ref_id);
                    Target::Items { definition: definition.and_then(|d| part(ex, d)), items: items.clone() }
                }
                _ => continue,
            },
        };
        let Some((items, _)) = ex.get(rep).and_then(topology::representation) else { continue };
        let (mut name, mut density) = (None, None);
        for item in items {
            name = name.or_else(|| material_name(ex, item).map(str::to_string));
            density = density.or_else(|| density_of(ex, item));
        }
        if name.is_none() && density.is_none() {
            continue;
        }
        match stated.iter_mut().find(|s| s.target == target) {
            Some(s) => {
                s.name = s.name.take().or(name);
                s.density = s.density.or(density);
            }
            None => stated.push(Stated { target, name, density }),
        }
    }
    stated
}

/// The product definition `#id` is, or whose shape it is: a `PRODUCT_DEFINITION` itself, or a
/// `PRODUCT_DEFINITION_SHAPE` of one (not of an occurrence). `None` for anything else.
fn part(ex: &Exchange, id: u64) -> Option<u64> {
    let is_definition = |id: u64| ex.get(id).is_some_and(|d| d.has("PRODUCT_DEFINITION") || d.has("PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS"));
    if is_definition(id) {
        return Some(id);
    }
    let definition = ex.get(id)?.record("PRODUCT_DEFINITION_SHAPE")?.get(2)?.as_ref_id()?;
    is_definition(definition).then_some(definition)
}

/// Each `SHAPE_ASPECT` with the items its shape's representations list: the representations a
/// `SHAPE_DEFINITION_REPRESENTATION` gives for a `PROPERTY_DEFINITION` of the aspect, in file
/// order, each item once.
pub fn aspect_items(ex: &Exchange) -> BTreeMap<u64, Vec<u64>> {
    let mut out: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for e in ex.entities.values() {
        let Some(link) = e.record("SHAPE_DEFINITION_REPRESENTATION") else { continue };
        let (Some(shape), Some(rep)) = (link.first().and_then(Param::as_ref_id), link.get(1).and_then(Param::as_ref_id)) else { continue };
        let Some(aspect) = ex.get(shape).and_then(|e| e.record("PROPERTY_DEFINITION")).and_then(|p| p.get(2)).and_then(Param::as_ref_id) else {
            continue;
        };
        if !ex.get(aspect).is_some_and(|e| e.has("SHAPE_ASPECT")) {
            continue;
        }
        let Some((items, _)) = ex.get(rep).and_then(topology::representation) else { continue };
        let list = out.entry(aspect).or_default();
        for item in items {
            if !list.contains(&item) {
                list.push(item);
            }
        }
    }
    out
}

/// The material name item `#id` gives: a `DESCRIPTIVE_REPRESENTATION_ITEM`'s description, else
/// its name (the id), trimmed; `None` for anything else or a blank name.
pub fn material_name(ex: &Exchange, id: u64) -> Option<&str> {
    let p = ex.get(id)?.record("DESCRIPTIVE_REPRESENTATION_ITEM")?;
    let text = |i: usize| p.get(i).and_then(Param::as_str).map(str::trim).filter(|t| !t.is_empty());
    text(1).or_else(|| text(0))
}

/// The density item `#id` gives, in grams per cubic centimetre: a `MEASURE_REPRESENTATION_ITEM`
/// whose unit is a density ([`grams_per_cm3`]) and whose value is a finite number above 0.
pub fn density_of(ex: &Exchange, id: u64) -> Option<f64> {
    let e = ex.get(id)?;
    let item = e.record("MEASURE_REPRESENTATION_ITEM")?;
    // A simple item is (name, value, unit); a complex one keeps its value and unit in
    // MEASURE_WITH_UNIT.
    let (value, unit) = if e.is_complex() {
        let measure = e.record("MEASURE_WITH_UNIT")?;
        (measure.first(), measure.get(1))
    } else {
        (item.get(1), item.get(2))
    };
    let (above, below) = grams_per_cm3(ex, unit?.as_ref_id()?)?;
    let v = value?.as_f64()? * above / below;
    (v.is_finite() && v > 0.0).then_some(v)
}

/// Grams per cubic centimetre in unit `#id`, as a quotient (above, below): a `DERIVED_UNIT` of one
/// mass unit to the power 1 and length units whose whole-number powers add up to -3. `None` for
/// any other unit.
///
/// The caller multiplies by `above` and then divides by `below`, so that a unit of whole
/// multiples (kilograms per cubic metre: 1000 g over 100³ cm³) scales a density without the
/// rounding of a power of a tenth: 7850 kg/m³ reads as the number 7.85 is.
fn grams_per_cm3(ex: &Exchange, id: u64) -> Option<(f64, f64)> {
    let elements = ex.get(id)?.record("DERIVED_UNIT")?.first()?.as_list()?;
    // Thousands of densities can share one unit, so a long one is not looked through for each.
    if elements.len() > DENSITY_ELEMENTS {
        return None;
    }
    let (mut above, mut below, mut length, mut masses) = (1.0, 1.0, 0, 0);
    for element in elements {
        let p = ex.get(element.as_ref_id()?)?.record("DERIVED_UNIT_ELEMENT")?;
        let unit = p.first()?.as_ref_id()?;
        let exponent = p.get(1)?.as_i64().filter(|x| (-3..=3).contains(x))?;
        if let Some(grams) = units::grams(ex, unit) {
            if exponent != 1 {
                return None;
            }
            masses += 1;
            above *= grams;
        } else {
            let mm = units::length_mm(ex, unit)?;
            length += exponent;
            // The unit in centimetres (10 mm), to the power's size.
            let power = det::powi(mm / 10.0, i32::try_from(exponent.abs()).ok()?);
            if exponent < 0 {
                below *= power;
            } else {
                above *= power;
            }
        }
    }
    let fine = |x: f64| x.is_finite() && x > 0.0;
    (masses == 1 && length == -3 && fine(above) && fine(below)).then_some((above, below))
}

#[cfg(test)]
#[path = "material_tests.rs"]
mod tests;

//! Whether a toleranced size on the model limits the form of its feature too (#36548): what the
//! dimension says itself, else what its component's standard says. ISO 8015 keeps size and form
//! independent, ASME Y14.5's Rule #1 holds the form within the envelope of perfect form at most
//! material. Both let one size say otherwise.
//!
//! The envelope is stated only for what the exact model shows it applies to: a cylinder, and two
//! flat faces opposite each other. For any other size, and where another tolerance can lift the
//! envelope, the answer is "unchecked", with why.

use std::cell::LazyCell;

use solidcraft_doc::annotations::{AnnotationPlane, Annotations, ModelControls, size_form_by};
use solidcraft_doc::drawing::dimension::ReferencePart;
use solidcraft_geom::gdt::{Characteristic, Standard};
use solidcraft_sketch::{Constraint, ConstraintKind, DimensionRole, SizeForm};

use super::annotation::{PlaneNow, dimension_text, plane_now};
use super::annotation_check::not_a_size;
use super::annotation_rules::measured;
use crate::Session;
use crate::schema::annotation_form::{FormChange, FormSource, SizeFormResult};

/// Whether `c` can limit a form at all: a length, neither basic nor auxiliary.
fn is_toleranced_length(c: &Constraint) -> bool {
    c.kind.is_dimension() && !c.kind.is_angle() && c.role.is_normal()
}

/// What dimension `c` of `plane`, which reads in `standard`, says of its feature's form. `None` for
/// one without a tolerance that says nothing itself, for an angle, a basic or an auxiliary
/// dimension, and for one that measures no size or whose feature is gone.
pub(super) fn form_of(s: &Session, plane: &AnnotationPlane, now: &PlaneNow, c: &Constraint, standard: Standard) -> Option<SizeFormResult> {
    let form = form_in_use(s, plane, now, c, standard)?;
    Some(SizeFormResult {
        form: form.into(),
        source: if c.size_form.is_some() { FormSource::Dimension } else { FormSource::Standard },
        unchecked: unchecked(s, plane, now, c, standard, form),
    })
}

/// The form of [`form_of`] alone, without looking whether it can be checked.
pub(super) fn form_in_use(s: &Session, plane: &AnnotationPlane, now: &PlaneNow, c: &Constraint, standard: Standard) -> Option<SizeForm> {
    let asked = is_toleranced_length(c) && (c.tolerance.is_some() || c.size_form.is_some());
    if !asked || now.is_lost(&c.id) || not_a_size(s, plane, now, &c.id).is_some() {
        return None;
    }
    Some(c.size_form.unwrap_or_else(|| size_form_by(standard)))
}

/// Why it can't be told whether `form` holds for `c`. ISO's independency holds for every size.
fn unchecked(s: &Session, plane: &AnnotationPlane, now: &PlaneNow, c: &Constraint, standard: Standard, form: SizeForm) -> Option<String> {
    if (standard, form) == (Standard::Iso1101_2017Iso5459_2024, SizeForm::Independent) {
        return None;
    }
    if c.tolerance.is_none() {
        return Some("it has no tolerance of its own; a general tolerance isn't checked".into());
    }
    if matches!(c.kind, ConstraintKind::Radius { .. }) {
        return Some("whether the rule holds for a radius isn't checked".into());
    }
    // One wall of a cylinder, or two flat faces; a round edge by itself is neither.
    let parts = measured(s, plane, now, &c.id).filter(|parts| match parts.as_slice() {
        [round] => round.is_face(),
        [_, _] => true,
        _ => false,
    });
    let Some(parts) = parts else {
        return Some("the model doesn't show it as a cylinder or as two flat faces opposite each other".into());
    };
    if form == SizeForm::Independent {
        return None;
    }
    let lifted = s.doc.annotations.planes.iter().any(|on| lifts_envelope(s, on, plane, now, c, &parts));
    lifted.then(|| "a straightness or flatness tolerance on this size can let the form past the envelope".into())
}

/// Whether a straightness or flatness tolerance of plane `on` is on the feature that size `c` of `plane`
/// measures, `parts` of the model: on `c` itself, or on another size of the same feature.
fn lifts_envelope(s: &Session, on: &AnnotationPlane, plane: &AnnotationPlane, now: &PlaneNow, c: &Constraint, parts: &[ReferencePart]) -> bool {
    let mut sizes = on.frames.iter().filter_map(|f| match (&f.controls, f.characteristic) {
        (ModelControls::Dimension { constraint }, Characteristic::Straightness | Characteristic::Flatness) => Some(constraint),
        _ => None,
    });
    if on.id == plane.id {
        return sizes.any(|id| *id == c.id || measured(s, plane, now, id).is_some_and(|other| other == parts));
    }
    // Found on the model only for a plane that has such a tolerance.
    let there = LazyCell::new(|| plane_now(s, on));
    sizes.any(|id| measured(s, on, &there, id).is_some_and(|other| other == parts))
}

/// The toleranced sizes that leave their form to the standard and read in another one with `after`
/// in a design in `units_after`: each means something else then, with the same numbers. In plane
/// order.
pub fn form_changes(s: &Session, before: &Annotations, units: &str, after: &Annotations, units_after: &str) -> Vec<FormChange> {
    let mut out = Vec::new();
    for plane in &after.planes {
        let (was, is) = (before.standard_in_use(plane.component, units), after.standard_in_use(plane.component, units_after));
        let left_to_it = |c: &&Constraint| is_toleranced_length(c) && c.tolerance.is_some() && c.size_form.is_none();
        if size_form_by(was) == size_form_by(is) || !plane.sketch.constraints.iter().any(|c| left_to_it(&c)) {
            continue;
        }
        let now = plane_now(s, plane);
        let scale = solidcraft_doc::display_units::unit_scale(units_after).0;
        for c in plane.sketch.constraints.iter().filter(left_to_it) {
            let Some(found) = form_of(s, plane, &now, c, is) else { continue };
            let text = now
                .dimension(plane, &c.id)
                .and_then(|(sketch, c)| Some(dimension_text(c, solidcraft_sketch::measure_dimension(sketch, &c.kind)?, scale, is)));
            out.push(FormChange { plane: plane.id, dimension: c.id.clone(), text, form: found.form, unchecked: found.unchecked });
        }
    }
    out
}

/// Whether `key` names dimension `c`, by its id or its parameter.
pub(super) fn is_dimension_named(c: &Constraint, key: &str) -> bool {
    c.kind.is_dimension() && (c.id == key || c.param.as_deref() == Some(key))
}

/// Why the dimension of annotation plane `plane` that `key` names, by its id or its parameter, can't say
/// itself whether it limits the form once it has `role`; none keeps the one it has.
pub(super) fn cannot_say(s: &Session, plane: u64, key: &str, role: Option<DimensionRole>) -> Option<String> {
    let Some(plane) = s.doc.annotations.plane(plane) else {
        return Some("only a dimension on an annotation plane says whether its size limits the form".into());
    };
    let c = plane.sketch.constraints.iter().find(|c| is_dimension_named(c, key))?;
    if c.kind.is_angle() || !role.unwrap_or(c.role).is_normal() {
        return Some("an angle, an auxiliary or an exact dimension limits no form".into());
    }
    not_a_size(s, plane, &plane_now(s, plane), &c.id)
}

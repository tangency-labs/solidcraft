//! Whether a toleranced size on the model limits the form of its feature too (#36548): what the
//! dimension says itself, else what its component's standard says. ISO 8015 keeps size and form
//! independent, ASME Y14.5's Rule #1 holds the form within the envelope of perfect form at most
//! material. Both let one size say otherwise.
//!
//! The envelope is stated only for what the exact model shows it applies to: a cylinder, and two
//! flat faces opposite each other. For any other size, and where another tolerance can lift the
//! envelope, the answer is "unchecked", with why.

use solidcraft_doc::annotations::{AnnotationPlane, Annotations, ModelControls, size_form_by};
use solidcraft_geom::gdt::{Characteristic, Standard};
use solidcraft_sketch::{Constraint, ConstraintKind, SizeForm};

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
    let asked = is_toleranced_length(c) && (c.tolerance.is_some() || c.size_form.is_some());
    if !asked || now.is_lost(&c.id) || not_a_size(s, plane, now, &c.id).is_some() {
        return None;
    }
    let form = c.size_form.unwrap_or_else(|| size_form_by(standard));
    Some(SizeFormResult {
        form: form.into(),
        source: if c.size_form.is_some() { FormSource::Dimension } else { FormSource::Standard },
        unchecked: unchecked(s, plane, now, c, standard, form),
    })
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
    let known = measured(s, plane, now, &c.id).is_some_and(|parts| match parts.as_slice() {
        [round] => round.is_face(),
        [_, _] => true,
        _ => false,
    });
    if !known {
        return Some("the model doesn't show it as a cylinder or as two flat faces opposite each other".into());
    }
    let lifted = plane.frames.iter().any(|f| {
        matches!(&f.controls, ModelControls::Dimension { constraint } if *constraint == c.id)
            && matches!(f.characteristic, Characteristic::Straightness | Characteristic::Flatness)
    });
    lifted.then(|| "a straightness or flatness tolerance on this size can let the form past the envelope".into())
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

/// Why dimension `constraint` of annotation plane `plane` can't say itself whether it limits the form.
pub(super) fn cannot_say(s: &Session, plane: u64, constraint: &str) -> Option<String> {
    let Some(plane) = s.doc.annotations.plane(plane) else {
        return Some("only a dimension on an annotation plane says whether its size limits the form".into());
    };
    let c = plane.sketch.constraints.iter().find(|c| c.id == constraint)?;
    if !is_toleranced_length(c) {
        return Some("an angle, an auxiliary or an exact dimension limits no form".into());
    }
    not_a_size(s, plane, &plane_now(s, plane), constraint)
}

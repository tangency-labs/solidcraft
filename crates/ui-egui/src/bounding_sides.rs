//! A Bounding Solid with a margin for each side (#17043): the sides, where their arrows stand and
//! the note about a side that goes into the part.

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use cad_values::Vec3;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::{apply_point, apply_vector};
use solidcraft_engine::geom::{Aabb3, prelude::*};

/// The sides in the order of the command's `margins`: the row's id, its label and the way out.
pub(crate) const SIDES: [(&str, &str, Vec3); 6] = [
    ("margin_x_min", "-X", Vec3::new(-1.0, 0.0, 0.0)),
    ("margin_x_max", "+X", Vec3::new(1.0, 0.0, 0.0)),
    ("margin_y_min", "-Y", Vec3::new(0.0, -1.0, 0.0)),
    ("margin_y_max", "+Y", Vec3::new(0.0, 1.0, 0.0)),
    ("margin_z_min", "-Z", Vec3::new(0.0, 0.0, -1.0)),
    ("margin_z_max", "+Z", Vec3::new(0.0, 0.0, 1.0)),
];

/// Where each side's arrow starts and points: the middle of that side of the bodies' own box, as
/// the feature finds the box. `None` without a margin for each side, for a component's envelope,
/// and for picks that aren't bodies of the model.
pub(crate) fn arrow_bases(app: &SolveApp, d: &Dialog) -> Option<[(Vec3, Vec3); 6]> {
    if !matches!(d.kind, Kind::Stock { each_side: true, .. }) || d.extra.contains_key("component") {
        return None;
    }
    let st = app.session.model.state();
    let picks = &d.inputs.first()?.items;
    let mut bounds = Aabb3::EMPTY;
    if picks.is_empty() {
        for body in &st.bodies {
            bounds = bounds.union(&body.mesh().bounds());
        }
    } else {
        for pick in picks {
            let Sel::Body { name } = pick else { return None };
            bounds = bounds.union(&st.body(name)?.mesh().bounds());
        }
    }
    if bounds.is_empty() {
        return None;
    }
    let frame = app.session.active_component_frame();
    let (centre, half) = (bounds.center(), bounds.size() * 0.5);
    Some(SIDES.map(|(_, _, out)| {
        let base = centre + Vec3::new(out.x * half.x, out.y * half.y, out.z * half.z);
        (apply_point(&frame, base), apply_vector(&frame, out))
    }))
}

/// The note that names the sides whose margin is negative, so that the box cuts into the bodies.
pub(crate) fn inward_note(app: &SolveApp, d: &Dialog) -> Option<String> {
    let Kind::Stock { each_side: true, sides, .. } = &d.kind else { return None };
    let inward: Vec<String> = SIDES
        .iter()
        .zip(sides)
        .filter(|(_, side)| crate::length_input::eval(&app.session.doc, side, ValueKind::Length).is_ok_and(|v| v < 0.0))
        .map(|((_, label, _), _)| solidcraft_ui_text::tr_label(label).to_string())
        .collect();
    (!inward.is_empty()).then(|| tr!("ui.bounding_solid.into_bodies", sides = &inward.join(", ")).to_string())
}

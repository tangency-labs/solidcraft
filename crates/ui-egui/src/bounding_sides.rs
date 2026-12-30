//! A Bounding Solid with a margin for each side (#17043): the sides, where their arrows stand and
//! the note about a side that goes into the part.

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use cad_values::Vec3;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::{apply_point, apply_vector};
use solidcraft_engine::geom::{Aabb3, prelude::*};

/// The sides in the order of the command's `margins`: the row's id, its label, the way out and
/// the middle of the side, in fractions of the box from its least corner.
pub(crate) const SIDES: [(&str, &str, Vec3, Vec3); 6] = [
    ("margin_x_min", "-X", Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 0.5, 0.5)),
    ("margin_x_max", "+X", Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 0.5, 0.5)),
    ("margin_y_min", "-Y", Vec3::new(0.0, -1.0, 0.0), Vec3::new(0.5, 0.0, 0.5)),
    ("margin_y_max", "+Y", Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.5, 1.0, 0.5)),
    ("margin_z_min", "-Z", Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.5, 0.5, 0.0)),
    ("margin_z_max", "+Z", Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.5, 0.5, 1.0)),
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
            let names = match pick {
                Sel::Body { name } => vec![name.as_str()],
                Sel::Feature { id } => st.feature_body_names(*id),
                _ => return None,
            };
            for name in names {
                bounds = bounds.union(&st.body(name)?.mesh().bounds());
            }
        }
    }
    if bounds.is_empty() {
        return None;
    }
    // A box that is edited stands in its own component, which needn't be the active one.
    let component = match d.editing {
        Some((id, _)) => app.session.doc.feature(id)?.component,
        None => app.session.active_component,
    };
    let frame = crate::dialogs::feature_frame(&app.session, component);
    Some(SIDES.map(|(_, _, out, middle)| (apply_point(&frame, bounds.point_at_fractions(middle)), apply_vector(&frame, out))))
}

/// The note that names the sides whose margin is negative, so that the box cuts into the bodies.
pub(crate) fn inward_note(app: &SolveApp, d: &Dialog) -> Option<String> {
    let Kind::Stock { each_side: true, sides, .. } = &d.kind else { return None };
    let inward: Vec<String> = SIDES
        .iter()
        .zip(sides)
        .filter(|(_, side)| crate::length_input::eval(&app.session.doc, side, ValueKind::Length).is_ok_and(|v| v < 0.0))
        .map(|((_, label, ..), _)| solidcraft_ui_text::tr_label(label).to_string())
        .collect();
    (!inward.is_empty()).then(|| tr!("ui.bounding_solid.into_bodies", sides = &inward.join(", ")).to_string())
}

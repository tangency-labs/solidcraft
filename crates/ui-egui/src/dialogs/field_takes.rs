//! Whether a pick field takes a pick: the one answer for a hover, a click, a selection made before
//! the dialog opened and a box selection (#39314).
//!
//! It asks for what the field itself says: its kinds, what its purpose leaves out, that a face is
//! flat where only flat ones count, and that an axis field's pick has an axis. What one dialog asks
//! besides that (a joint's alignment, a sweep's path), and whether the field has room for one more,
//! stays with the caller. Which kinds the open environment and the running tool let through is
//! asked before any field is.
//!
//! Under the pointer a pick can stand for another one first: a sketch point or a round edge's
//! centre for its place on the face there. Only the pointer has that face. So a field for a place
//! on a face holds a sketch point selected before as the point, which its window builds on.
//!
//! Section Analysis does not ask here: what a pick means for its cut, and so whether it takes it,
//! `section::reference` says for every way.

use super::{FACES, Kind, SelInput, axis_input_takes, coil_takes_as_axis, edge_circle, fits, planar_face, sketch_plane_face};
use crate::selection::{EDGES, POINTS, Purpose};
use solidcraft_engine::{Sel, Session};

/// What `input`, a field of a `kind` dialog, holds when it is given `sel`: a round edge's centre in
/// a field for one point ([`centre`]), else the pick itself. `None` where it does not take it.
pub(crate) fn pick(s: &Session, kind: &Kind, input: &SelInput, sel: &Sel) -> Option<Sel> {
    centre(s, kind, input, sel).or_else(|| takes(s, kind, input, sel).then(|| sel.clone()))
}

/// Can `input`, a field of a `kind` dialog, take `sel` as it is?
pub(crate) fn takes(s: &Session, kind: &Kind, input: &SelInput, sel: &Sel) -> bool {
    takes_with(s, kind, input, sel, |body, face| flat_face(s, kind, body, face))
}

/// [`takes`], where the caller may know already whether a face is `flat`.
pub(crate) fn takes_with(s: &Session, kind: &Kind, input: &SelInput, sel: &Sel, flat: impl Fn(&str, usize) -> bool) -> bool {
    of_a_kind(kind, input, sel)
        && !input.rejects(sel)
        && match sel {
            Sel::Face { body, index, .. } => input.accept & FACES != 0 || flat(body, *index),
            _ => !lacks_a_centre(s, input, sel),
        }
        && has_an_axis(s, kind, input, sel)
}

/// Is `sel` of one of the kinds `input` takes?
fn of_a_kind(kind: &Kind, input: &SelInput, sel: &Sel) -> bool {
    fits(input.accept, sel)
        // Align's From and To take a point on another copy where the tab offers no snap points, too.
        || (matches!(kind, Kind::Align { .. }) && input.accept & POINTS != 0 && matches!(sel, Sel::PlacedSketchPoint { .. }))
}

/// Has `sel` the axis `input` needs, if it is an axis field?
fn has_an_axis(s: &Session, kind: &Kind, input: &SelInput, sel: &Sel) -> bool {
    match kind {
        _ if !input.is_axis() => true,
        // The Coil's Axis takes a flat end face too.
        Kind::Primitive { cmd: "solid.coil", .. } => coil_takes_as_axis(s, sel),
        _ => axis_input_takes(s, input, sel),
    }
}

/// Is `sel` a sketch curve without a centre (a line, a spline), where `input` takes round ones as
/// their centre?
pub(crate) fn lacks_a_centre(s: &Session, input: &SelInput, sel: &Sel) -> bool {
    use solidcraft_engine::sketch::CurveKind;
    let Sel::SketchCurve { id, sketch } = sel else { return false };
    input.takes_curve_centres()
        && !crate::open_meshing::session_world(s).sketches.iter().filter(|ss| sketch.is_none_or(|sketch| ss.feature == sketch)).any(|ss| {
            let curve = ss.sketch.curve_index(id).and_then(|i| ss.sketch.curves.get(i));
            curve.is_some_and(|c| matches!(c.kind, CurveKind::Circle { .. } | CurveKind::Arc { .. } | CurveKind::Ellipse { .. }))
        })
}

/// Is this face flat, for a `kind` dialog? Create Sketch also takes one a sketch can lie on.
pub(crate) fn flat_face(s: &Session, kind: &Kind, body: &str, face: usize) -> bool {
    if matches!(kind, Kind::Sketch) { sketch_plane_face(s, body, face) } else { planar_face(s, body, face) }.is_some()
}

/// The centre a round edge stands for in `input`, a field for one point of the model
/// ([`SelInput::point`]). `None` for any other pick or field.
pub(crate) fn centre(s: &Session, kind: &Kind, input: &SelInput, sel: &Sel) -> Option<Sel> {
    (input.purpose == Purpose::Point && input.accept & EDGES == 0).then(|| circle_centre(s, kind, sel)).flatten()
}

/// A round edge as its centre: a window that builds on the point keeps the edge (its centre is
/// found again as the model changes), any other takes the centre as a point.
pub(super) fn circle_centre(s: &Session, kind: &Kind, sel: &Sel) -> Option<Sel> {
    let Sel::Edge { body, index, .. } = sel else { return None };
    let (point, ..) = edge_circle(s, body, *index)?;
    Some(if matches!(kind, Kind::Construct { .. } | Kind::OffsetPlane { .. }) { sel.clone() } else { Sel::Vertex { body: body.clone(), point } })
}

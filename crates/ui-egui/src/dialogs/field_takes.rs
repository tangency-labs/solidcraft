//! Whether a pick field takes a pick: the one answer for a hover, a click, a selection made before
//! the dialog opened and a box selection (#39314).
//!
//! It asks for what the field itself says: its kinds, what its purpose leaves out, that a face is
//! flat where only flat ones count, and that an axis field's pick has an axis. What one dialog asks
//! besides that (a joint's alignment, a sweep's path), and whether the field has room for one more,
//! stays with the caller. Which kinds the open environment and the running tool let through is
//! asked before any field is.
//!
//! Section Analysis does not ask here: what a pick means for its cut, and so whether it takes it,
//! `section::reference` says for every way.

use super::{FACES, Kind, SelInput, axis_input_takes, coil_takes_as_axis, fits, planar_face, sketch_plane_face};
use solidcraft_engine::{Sel, Session};

/// How a pick reaches a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    /// Under the pointer, for a hover and for the click there: `SelInput::accepts` made the pick
    /// from the hit.
    Pointer,
    /// Selected before the dialog opened, or kept while Plane, Axis or Point changes its method.
    Selected,
    /// Inside a box or a lasso.
    Boxed,
}

/// What a field asks of a pick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    /// The pick is of one of the field's kinds.
    Kind,
    /// The purpose has a use for it ([`SelInput::rejects`]).
    Use,
    /// A face is flat, where the field takes flat ones only.
    Flat,
    /// An axis field's pick has an axis.
    Axis,
}

/// What a way does not ask. This list only gets shorter: a way that asks less takes picks which
/// the others refuse.
/// - A pointer's pick has its kind and its flat face from `SelInput::accepts`, which reads the hit.
///   That takes the origin and a point on another copy of a part in fields where [`fits`] does not.
/// - A box takes an edge without an axis into an axis field. It collects no faces for a field that
///   takes flat ones only.
pub(crate) const NOT_ASKED: [(Way, Ask); 4] =
    [(Way::Pointer, Ask::Kind), (Way::Pointer, Ask::Flat), (Way::Boxed, Ask::Flat), (Way::Boxed, Ask::Axis)];

/// Can `input`, a field of a `kind` dialog, take `sel`, which reaches it by `way`?
pub(crate) fn takes(s: &Session, kind: &Kind, input: &SelInput, sel: &Sel, way: Way) -> bool {
    [Ask::Kind, Ask::Use, Ask::Flat, Ask::Axis].into_iter().all(|ask| NOT_ASKED.contains(&(way, ask)) || answers(s, kind, input, sel, ask))
}

/// Does `sel` answer what `input` asks of it?
fn answers(s: &Session, kind: &Kind, input: &SelInput, sel: &Sel, ask: Ask) -> bool {
    match ask {
        Ask::Kind => fits(input.accept, sel),
        Ask::Use => !input.rejects(sel),
        Ask::Flat => match sel {
            Sel::Face { body, index, .. } => input.accept & FACES != 0 || flat_face(s, kind, body, *index),
            _ => true,
        },
        Ask::Axis if !input.is_axis() => true,
        // The Coil's Axis takes a flat end face too.
        Ask::Axis if matches!(kind, Kind::Primitive { cmd: "solid.coil", .. }) => coil_takes_as_axis(s, sel),
        Ask::Axis => axis_input_takes(s, input, sel),
    }
}

/// Is this face flat, for a `kind` dialog? Create Sketch also takes one a sketch can lie on.
pub(crate) fn flat_face(s: &Session, kind: &Kind, body: &str, face: usize) -> bool {
    if matches!(kind, Kind::Sketch) { sketch_plane_face(s, body, face) } else { planar_face(s, body, face) }.is_some()
}

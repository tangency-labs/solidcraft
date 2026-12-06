//! Round-tube copes: a tube's straight end cut to fit the outside cylinders of mating tubes, and
//! the cut unwrapped as a 1:1 template. Every quantity is [`crate::tube_cope`]'s, on the
//! record's values; only the end of a swept path is taken here from its section plane.

use cad_values::Plane;

use crate::Result;
use crate::tube_cope as k;
pub use crate::tube_cope::{AXIS_SNAP, MIN_SINE, Refusal, TemplateRefusal, arc_box, ends_cross, fit, line_box, mate_ok, template, terminal_ok};
/// The cope's data, the record's ([`crate::tube_cope_data`]).
pub use crate::tube_cope_data::{Box3, Cope, Fit, Mate, Template, Terminal};

/// The end of a swept path as a [`Terminal`] ([`k::terminal_at`]): from the section plane there
/// (its normal along the path) and the straight length from it; `at_end` for the path's end.
///
/// # Errors
/// The refusal of a plane that is not orthonormal or a length out of range.
pub fn terminal_at(plane: &Plane, length: f64, at_end: bool) -> Result<Terminal> {
    k::terminal_at(plane.origin, plane.x, plane.y, length, at_end)
}

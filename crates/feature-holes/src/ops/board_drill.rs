//! Drilled holes on a printed circuit board: a slot's direction and whether a hole reaches the
//! board's edge or a cutout ([`crate::board_drill`]).

pub use crate::board_drill::{direction_angle, hole_reaches_loops, side_on_hole_wall};

//! The shaft splines the app asks for: a spline on a shaft and in its hub planned from plain
//! numbers, what a caller needs of an outline to cut it, where a seat lies on a round face, and how
//! the stretch past a round face's end is carried. Each function is the crate's own
//! ([`crate::ops`]).

pub use crate::ops::round_face::{end_carried, end_run_out, end_run_past, far_end, shut_end};
pub use crate::ops::shaft_spline::{
    axis_gap, bezier_pieces, chamfer_plane, chamfer_section, copy_turn, cutter_radius, cutter_section, fit_to_shaft_within, lies_inward, lies_turned_back,
    module_for_major_radius, moved_out, off_cylinder, outline_loop, outline_points, plan, points_apart, quarter_turn_in, same_size, seat_frame,
    space_region, space_section, start_candidates, tool_margin, tooth_at, turn_tells_sense,
};

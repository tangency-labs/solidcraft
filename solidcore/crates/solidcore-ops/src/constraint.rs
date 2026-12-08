//! Constraint recipes over the kernel's derivative-aware geometric primitives.
//! The caller owns operand lookup and constraint state; ops only selects and converts.

use solidcore::eval::constraint as k;
use solidcore_record::Plane;

pub use k::{
    circumcenter, circumradius, plane_angle, plane_angle_residual, plane_distance, plane_reversed,
    size, unit, weight, Dual, NoCorner, Num, N, V,
};

/// The recipes on the record's values are cad-geom's (one implementation, which a sketch without
/// a kernel runs too).
pub use cad_geom::constraint::values::{
    arc_circle_points, circle_points, corner_round, of, plane_normal, plane_point, point_on_curve,
};

/// Whether two planes lie on the same support, independent of their orientation.
pub fn same_plane(a: &Plane, b: &Plane) -> bool {
    k::same_plane(&solidcore_convert::plane(a), &solidcore_convert::plane(b))
}

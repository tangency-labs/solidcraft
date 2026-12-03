//! The router's placement maths ([`solidcraft_kernel_api::Affine`]), as `solidcraft_kernel::affine`:
//! affine maps as row-vector matrices, points, axes and lines through them, reaches along a
//! direction, parallelograms on a plane, and the planar angle and curve helpers placement reads.

use solidcore_record::{Loop2, Region2, Seg2, Vec2};
use solidcraft_kernel_api::{Affine, OpKind, Probes};

pub use solidcraft_kernel_api::affine::{AffineRefused, AxisRefusal, LoopPlacement, Matrix, OffsetQuad, SignedArea};

use super::{Which, which};
use crate::backend::Solidcore;

/// Signed volume scale of the linear part.
pub fn linear_determinant(matrix: &Matrix) -> f64 {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.linear_determinant(matrix),
    }
}

/// Unit direction with the input's sense.
pub fn directed_unit(axis: [f64; 3]) -> Option<[f64; 3]> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.directed_unit(axis),
    }
}

/// Point carried by a displacement in the same frame.
pub fn translated_point(point: [f64; 3], by: [f64; 3]) -> [f64; 3] {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.translated_point(point, by),
    }
}

/// Apply the first turn and then the world-space turn.
pub fn compose_turn(first: [f64; 3], radians: f64, world: [f64; 3], turn: f64) -> Option<([f64; 3], f64)> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.compose_turn(first, radians, world, turn),
    }
}

/// The move by `by`.
pub fn translation(by: [f64; 3]) -> Result<Matrix, AffineRefused> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.translation(by),
    }
}

/// The turn by `angle` radians, right-handed about `axis` (any length but none), about the
/// line through `point` along it.
pub fn rotation(point: [f64; 3], axis: [f64; 3], angle: f64) -> Result<Matrix, AffineRefused> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.rotation(point, axis, angle),
    }
}

/// The uniform scale by `factor`, keeping `center` in place.
pub fn scaling(center: [f64; 3], factor: f64) -> Result<Matrix, AffineRefused> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.scaling(center, factor),
    }
}

/// `first`, then `second`: steps stacked into one map.
pub fn then(first: &Matrix, second: &Matrix) -> Result<Matrix, AffineRefused> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.then(first, second),
    }
}

/// The map that undoes `matrix`.
pub fn inverse(matrix: &Matrix) -> Result<Matrix, AffineRefused> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.inverse(matrix),
    }
}

/// The map that undoes `matrix` by the kernel's own inversion, without [`inverse`]'s check that
/// the map is regular first.
pub fn inverse_unchecked(matrix: &Matrix) -> Result<Matrix, AffineRefused> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.inverse_unchecked(matrix),
    }
}

/// The solution of `A x = right` for a banded `size` by `size` matrix of half-width `band` (`rows`:
/// `size` rows of `2 * band + 1` numbers, row `i` holding `A[i][j]` at `j - i + band`), by LU
/// decomposition, the equations scaled so the kernel's least pivot stands for the share
/// `least_pivot` of the largest diagonal number. `None` for no unknowns, a number not finite, sizes
/// that disagree, or a matrix not positive definite to within that share.
#[must_use]
pub fn solve_banded(size: usize, band: usize, rows: &[f64], right: &[f64], least_pivot: f64) -> Option<Vec<f64>> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.solve_banded(size, band, rows, right, least_pivot),
    }
}

/// `point` under `matrix`.
pub fn apply_point(matrix: &Matrix, point: [f64; 3]) -> [f64; 3] {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.apply_point(matrix, point),
    }
}

/// The translation that brings `from` to `to`.
pub fn translation_between(from: [f64; 3], to: [f64; 3]) -> Result<Matrix, AffineRefused> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.translation_between(from, to),
    }
}

/// Whether `matrix` is a rotation or reflection and a translation, with the axis and
/// homogeneous-entry tolerances given. A map not finite, or a tolerance not valid, is not.
pub fn is_rigid(matrix: &Matrix, axis_tol: f64, affine_tol: f64) -> bool {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.is_rigid(matrix, axis_tol, affine_tol),
    }
}

/// The change from placement `seen` to placement `now` in the orthonormal plane frame
/// `origin`, `x`, `y`, as an in-plane 2 × 2 map and a move. `None` for an unchanged map, a
/// singular `seen`, a tilt or an in-plane reflection.
pub fn projection_motion(seen: &Matrix, now: &Matrix, origin: [f64; 3], x: [f64; 3], y: [f64; 3]) -> Option<([[f64; 2]; 2], [f64; 2])> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.projection_motion(seen, now, origin, x, y),
    }
}

/// The orthonormal axes along `x` and in the plane of `x` and `y`, on `y`'s side (a direction
/// the kernel chooses when `y` runs along `x` or has no length).
pub fn orthonormal_axes(x: [f64; 3], y: [f64; 3]) -> Result<[[f64; 3]; 2], AffineRefused> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.orthonormal_axes(x, y),
    }
}

/// The axes `x` and `y` of a frame whose normal runs along `d`: `y` along `v`'s part square to
/// `d` and `x = y × unit(d)`, both unit. Refused for numbers not finite, no length, or a `v` whose part
/// square to `d` is within its own rounding.
pub fn frame_axes(d: [f64; 3], v: [f64; 3]) -> Result<[[f64; 3]; 2], AffineRefused> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.frame_axes(d, v),
    }
}

/// A plane's axes with the coordinates smaller than `noise` dropped, each unit again. `None`
/// when nothing sound is left; the caller keeps its own axes.
pub fn axis_squared_axes(x: [f64; 3], y: [f64; 3], noise: f64) -> Option<[[f64; 3]; 2]> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.axis_squared_axes(x, y, noise),
    }
}

/// The signed angle about unit `normal` from unit `start` to unit `end`, in radians (a half
/// turn is positive).
pub fn signed_unit_angle(normal: [f64; 3], start: [f64; 3], end: [f64; 3]) -> Result<f64, AffineRefused> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.signed_unit_angle(normal, start, end),
    }
}

/// The line through `origin` along `direction`, carried by `frame`.
pub fn line_in_frame(frame: &Matrix, origin: [f64; 3], direction: [f64; 3]) -> Result<([f64; 3], [f64; 3]), AffineRefused> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.line_in_frame(frame, origin, direction),
    }
}

/// An undirected axis oriented by its largest component.
pub fn canonical_axis_direction(direction: [f64; 3]) -> [f64; 3] {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.canonical_axis_direction(direction),
    }
}

/// `direction` as a unit axis direction, oriented by its largest component; `None` shorter
/// than `min_length` or not finite.
pub fn unit_axis_direction(direction: [f64; 3], min_length: f64) -> Option<[f64; 3]> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.unit_axis_direction(direction, min_length),
    }
}

/// A definition's axis carried into world coordinates by `definition_to_world`, oriented
/// there, and expressed in the authoring frame by `world_to_author`.
pub fn placed_axis(
    definition_to_world: &Matrix,
    world_to_author: &Matrix,
    origin: [f64; 3],
    direction: [f64; 3],
) -> Result<([f64; 3], [f64; 3]), AffineRefused> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.placed_axis(definition_to_world, world_to_author, origin, direction),
    }
}

/// The dot product of `point - origin` with `direction`: the distance from `origin` along a
/// unit `direction` (a longer one scales it by its length); negative behind `origin`.
pub fn distance_along(origin: [f64; 3], direction: [f64; 3], point: [f64; 3]) -> f64 {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.distance_along(origin, direction, point),
    }
}

/// The signed parameter where a line meets a plane, or none when it is parallel or invalid.
pub fn line_plane_parameter(origin: [f64; 3], direction: [f64; 3], plane_origin: [f64; 3], normal: [f64; 3], min_abs_dot: f64) -> Option<f64> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.line_plane_parameter(origin, direction, plane_origin, normal, min_abs_dot),
    }
}

/// The parameters kept on the non-positive side of a plane.
pub fn line_halfspace_interval(
    origin: [f64; 3],
    direction: [f64; 3],
    plane_origin: [f64; 3],
    normal: [f64; 3],
    min_abs_dot: f64,
) -> Option<(f64, f64)> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.line_halfspace_interval(origin, direction, plane_origin, normal, min_abs_dot),
    }
}

/// The point at `parameter` along a line.
pub fn line_point_at(origin: [f64; 3], direction: [f64; 3], parameter: f64) -> [f64; 3] {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.line_point_at(origin, direction, parameter),
    }
}

/// The closed part of a line's parameter window inside a padded axis-aligned box.
pub fn clipped_line_box_interval(
    bounds: [[f64; 3]; 2],
    origin: [f64; 3],
    direction: [f64; 3],
    window: (f64, f64),
    padding: (f64, f64),
    parallel_cutoff: f64,
) -> Option<(f64, f64)> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.clipped_line_box_interval(bounds, origin, direction, window, padding, parallel_cutoff),
    }
}

/// A parameter measured from the start of `window`, mapped into the original line's frame.
pub fn line_parameter_from_start(window: (f64, f64), relative: f64) -> Option<f64> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.line_parameter_from_start(window, relative),
    }
}

/// The kernel's zone tolerance, in mm, for a model of size `size`: the distance below which two
/// points of such a model are one.
#[must_use]
pub fn zone_tolerance_for_size(size: f64) -> f64 {
    match which(OpKind::Affine) {
        Which::Solidcore => Probes::zone_tolerance_for_size(&Solidcore, size),
    }
}

/// How far the box from `min` to `max` reaches from `origin` along `direction`, `[low,
/// high]`.
pub fn span_along(min: [f64; 3], max: [f64; 3], origin: [f64; 3], direction: [f64; 3]) -> Result<[f64; 2], AffineRefused> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.span_along(min, max, origin, direction),
    }
}

/// How far the turn in `matrix` (a translation in it ignored) moves `pivot`: the move to add
/// to the turn about the origin to make it the turn about `pivot`.
pub fn pivot_displacement(matrix: &Matrix, pivot: [f64; 3]) -> Result<[f64; 3], AffineRefused> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.pivot_displacement(matrix, pivot),
    }
}

/// `direction`, reversed when it points more than a right angle away from `like`. `None`
/// when either has no length or a number not finite.
pub fn same_sense(direction: [f64; 3], like: [f64; 3]) -> Option<[f64; 3]> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.same_sense(direction, like),
    }
}

/// The corners (bottom-left, bottom-right, top-right, top-left) of a parallelogram on a plane:
/// its bottom edge from `bl` to `br`, its top-left corner `top_left` when it may stretch, else
/// `aspect` (height over width) times as high as wide. `None` for no area.
pub fn rect_of_aspect(bl: [f64; 2], br: [f64; 2], top_left: Option<[f64; 2]>, aspect: f64) -> Option<[[f64; 2]; 4]> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.rect_of_aspect(bl, br, top_left, aspect),
    }
}

/// The plane through `origin` with the unit, square axes `x` and `y` brought onto the line
/// through `at` along the unit direction `dir`: tilted by the least turn that makes it parallel
/// to the line, then moved along its normal until it holds the line; a plane that already holds
/// it comes back unchanged. The new origin and axes; `None` for a number not finite or a line
/// square to the plane.
pub fn plane_onto_line(origin: [f64; 3], x: [f64; 3], y: [f64; 3], at: [f64; 3], dir: [f64; 3]) -> Option<([f64; 3], [[f64; 3]; 2])> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.plane_onto_line(origin, x, y, at, dir),
    }
}

/// The opposite corner of an axis-aligned rectangle from its anchor `a` and cursor `h`.
/// Width and height are full side lengths, also when `centered`. A square uses the larger
/// cursor extent or one supplied size; two sizes override it. `None` for invalid sizes,
/// non-finite or overflowing numbers, or a collapsed square. A normal rectangle may have
/// a collapsed extent during placement.
pub fn rectangle_corner(a: [f64; 2], h: [f64; 2], centered: bool, square: bool, width: Option<f64>, height: Option<f64>) -> Option<[f64; 2]> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.rectangle_corner(a, h, centered, square, width, height),
    }
}

/// A rectangle's base length and signed perpendicular cursor height. A zero height is valid;
/// a zero base, non-finite input or overflowing arithmetic returns `None`.
pub fn rectangle_three_point_dimensions(a: [f64; 2], b: [f64; 2], h: [f64; 2]) -> Option<(f64, f64)> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.rectangle_three_point_dimensions(a, b, h),
    }
}

/// The corners `[a, b, far_from_b, far_from_a]` on an edge and the cursor's side. A square keeps
/// the first edge's length; otherwise the cursor sets the perpendicular height. A cursor on
/// the edge chooses its left for a square. `None` for collapsed or bad geometry.
pub fn rectangle_three_point(a: [f64; 2], b: [f64; 2], h: [f64; 2], square: bool) -> Option<[[f64; 2]; 4]> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.rectangle_three_point(a, b, h, square),
    }
}

/// How a rectangle `aspect` times as high as wide fits a frame pinned at `bl`, `br` and `tl`:
/// its width, and whether the frame stretches it. `None` for no area.
pub fn fit_aspect(bl: [f64; 3], br: [f64; 3], tl: [f64; 3], aspect: f64) -> Option<(f64, bool)> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.fit_aspect(bl, br, tl, aspect),
    }
}

/// The quad `corners` offset `lift` from its own plane on both sides. `None` for numbers not
/// finite or no area.
pub fn offset_quad(corners: [[f64; 3]; 4], lift: f64) -> Option<OffsetQuad> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.offset_quad(corners, lift),
    }
}

/// The point `s` along edge `u` and `t` along edge `v` of the parallelogram at `corner`.
pub fn parallelogram_point(corner: [f64; 3], u: [f64; 3], v: [f64; 3], s: f64, t: f64) -> [f64; 3] {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.parallelogram_point(corner, u, v, s, t),
    }
}

/// A planar point in units of the axis-aligned chord from `leading_x` to `trailing_x`, its
/// nose at x = 0.
pub fn chord_coordinates(point: Vec2, leading_x: f64, trailing_x: f64) -> Result<Vec2, AffineRefused> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.chord_coordinates(point, leading_x, trailing_x),
    }
}

/// The counter-clockwise angle from ray `start` to ray `end` about `center`, in radians
/// modulo one turn. `None` for a ray not finite or of no length.
pub fn counterclockwise_sweep(center: Vec2, start: Vec2, end: Vec2) -> Option<f64> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.counterclockwise_sweep(center, start, end),
    }
}

/// Whether the cubic `piece` is a trimmed interval of the cubic `source`, either way round.
/// Other segment kinds are not.
pub fn cubic_contains(source: &Seg2, piece: &Seg2) -> bool {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.cubic_contains(source, piece),
    }
}

/// The circle of a loop of arcs making one directed turn on one stored support: its centre
/// and radius.
pub fn loop_circle(lp: &Loop2) -> Option<(Vec2, f64)> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.loop_circle(lp),
    }
}

/// Whether `lp` holds `p` by the even-odd rule, decided exactly: `None` when `p` is on the
/// loop or within rounding of it.
pub fn loop_holds(lp: &Loop2, p: Vec2) -> Option<bool> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.loop_holds(lp, p),
    }
}

/// Where the closed loop `a` lies against `b`, two loops within `tol` of each other counting as
/// meeting: `None` where the kernel cannot decide.
pub fn loop_placement(a: &Loop2, b: &Loop2, tol: f64) -> Option<LoopPlacement> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.loop_placement(a, b, tol),
    }
}

/// How far `region` reaches along the unit `d`, each end within `eps`: `None` for a malformed
/// region or direction.
pub fn region_extent_along(region: &Region2, d: Vec2, eps: f64) -> Option<(f64, f64)> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.region_extent_along(region, d, eps),
    }
}

/// The signed area of the closed loop `lp` with the bound the kernel proves on its rounding. A
/// malformed segment is refused, in the kernel's words.
pub fn loop_signed_area(lp: &Loop2) -> Result<SignedArea, AffineRefused> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.loop_signed_area(lp),
    }
}

/// The point a fraction `t` of the way along `seg`'s parameter (an arc's angle, a Bézier's own
/// parameter), as the kernel evaluates the segment: a point that is no number for a malformed
/// segment.
pub fn segment_point(seg: &Seg2, t: f64) -> Vec2 {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.segment_point(seg, t),
    }
}

/// Whether the closed loop `lp` of lines and arcs crosses or touches itself away from its
/// joins, pieces within `tol` counting as meeting: `None` where the kernel cannot decide.
pub fn loop_crosses_itself(lp: &Loop2, tol: f64) -> Option<bool> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.loop_crosses_itself(lp, tol),
    }
}

/// The parameters along the segment from `a` to `b` of those of `points` that lie on it within
/// `tol`, in order along it.
pub fn points_along_segment(a: Vec2, b: Vec2, points: &[Vec2], tol: f64) -> Vec<f64> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.points_along_segment(a, b, points, tol),
    }
}

/// How far `p` is from `seg`, exactly, for a line or a circular arc: the foot clamped to a
/// line's ends; on an arc the radial distance where `p` is within its angles, else the
/// distance to the nearer end. `None` for a free-form segment or a point that is no number.
pub fn segment_distance(seg: &Seg2, p: Vec2) -> Option<f64> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.segment_distance(seg, p),
    }
}

/// The points where the lines or circles carrying `a` and `b` cross: none for parallel
/// lines or circles that miss, two for a line through a circle or two circles that meet in
/// two places.
pub fn segment_crossings(a: &Seg2, b: &Seg2) -> Vec<Vec2> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.segment_crossings(a, b),
    }
}

/// The least distance between the closed loops `a` and `b` (in one frame): zero where they
/// cross or touch within `tolerance`. `None` for a loop of other than lines and arcs, an
/// empty or oversized loop, or a `tolerance` that is not positive and finite.
pub fn loop_distance(a: &Loop2, b: &Loop2, tolerance: f64) -> Option<f64> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.loop_distance(a, b, tolerance),
    }
}

/// Whether the circles `a` and `b` (centre and radius) are one hole: their centres and their
/// radii each less than `tol` apart.
pub fn same_circle(a: (Vec2, f64), b: (Vec2, f64), tol: f64) -> bool {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.same_circle(a, b, tol),
    }
}

/// Where a note `height` high stands to name the circle `at` (centre and radius), level with
/// its centre and clear of its rim on the right: its lower left corner.
pub fn note_beside(at: (Vec2, f64), height: f64) -> Vec2 {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.note_beside(at, height),
    }
}

/// How far the box from `min` to `max` reaches along `axis` once placed by `placement`.
pub fn extent_along(min: [f64; 3], max: [f64; 3], placement: &Matrix, axis: [f64; 3]) -> Result<f64, AxisRefusal> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.extent_along(min, max, placement, axis),
    }
}

/// Whether `axis` runs along one of the own axes of a body placed by `placement`.
pub fn along_own_axes(placement: &Matrix, axis: [f64; 3]) -> Result<bool, AxisRefusal> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.along_own_axes(placement, axis),
    }
}

/// Where a flat face of a body placed by `placement` cuts the unit `axis`, if square to it.
pub fn square_plane_offset(placement: &Matrix, origin: [f64; 3], normal: [f64; 3], axis: [f64; 3]) -> Result<Option<f64>, AxisRefusal> {
    match which(OpKind::Affine) {
        Which::Solidcore => Solidcore.square_plane_offset(placement, origin, normal, axis),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_ops::{affine as ops, prism};

    #[test]
    fn routed_placement_maths_is_solidcores() {
        let turn = rotation([1.0, 2.0, 3.0], [0.0, 0.0, 2.0], 0.7).unwrap();
        assert_eq!(turn, ops::rotation([1.0, 2.0, 3.0], [0.0, 0.0, 2.0], 0.7).unwrap());
        let back = inverse(&turn).unwrap();
        assert_eq!(back, ops::inverse(&turn).unwrap());
        assert_eq!(then(&turn, &back).unwrap(), ops::then(&turn, &back).unwrap());
        assert_eq!(apply_point(&turn, [4.0, 5.0, 6.0]), ops::apply_point(&turn, [4.0, 5.0, 6.0]));
        assert!(is_rigid(&turn, 1e-6, 1e-12));
        assert_eq!(pivot_displacement(&turn, [1.0, 2.0, 3.0]).unwrap(), ops::pivot_displacement(&turn, [1.0, 2.0, 3.0]).unwrap());
        assert_eq!(distance_along([0.0; 3], [0.0, 0.0, 2.0], [1.0, 1.0, 3.0]), 6.0);
        let line = ([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]);
        assert_eq!(line_plane_parameter(line.0, line.1, [0.0; 3], [0.0, 0.0, 1.0], 1e-12), Some(1.0));
        assert_eq!(line_halfspace_interval(line.0, line.1, [0.0; 3], [0.0, 0.0, 1.0], 1e-12), Some((1.0, f64::INFINITY)));
        assert_eq!(line_point_at(line.0, line.1, 1.0), [0.0; 3]);
        let window = (0.0, 3.0);
        assert_eq!(line_parameter_from_start(window, 2.0), Some(2.0));
        assert_eq!(clipped_line_box_interval([[0.0; 3], [1.0; 3]], [-1.0, 0.5, 0.5], [1.0, 0.0, 0.0], window, (0.0, 0.0), 1e-12), Some((1.0, 2.0)));
        assert_eq!(span_along([0.0; 3], [1.0, 2.0, 3.0], [0.0; 3], [0.0, 0.0, 1.0]).unwrap(), [0.0, 3.0]);
        let (c, s, e) = (Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0));
        assert_eq!(counterclockwise_sweep(c, s, e), prism::counterclockwise_sweep(c, s, e));
        // a refusal carries solidcore's words whole
        let words = ops::rotation([0.0; 3], [0.0; 3], 1.0).unwrap_err().to_string();
        assert_eq!(rotation([0.0; 3], [0.0; 3], 1.0), Err(AffineRefused(words)));
        let words = ops::chord_coordinates(Vec2::new(0.5, 0.0), 1.0, 1.0).unwrap_err().to_string();
        assert_eq!(chord_coordinates(Vec2::new(0.5, 0.0), 1.0, 1.0), Err(AffineRefused(words)));
        // a loop's exact area and a segment's point are solidcore's, its refusal in its words
        let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(2.0, 2.0), Vec2::new(0.0, 2.0)]);
        let area = prism::loop_area(&square).unwrap();
        assert_eq!(loop_signed_area(&square), Ok(SignedArea { value: area.value, bound: area.bound }));
        assert_eq!(loop_signed_area(&square).unwrap().sign(), Some(true));
        let bad = Loop2 { segs: vec![Seg2::Arc { center: c, radius: f64::NAN, start: 0.0, sweep: 1.0 }] };
        let words = prism::loop_area(&bad).unwrap_err().to_string();
        assert_eq!(loop_signed_area(&bad), Err(AffineRefused(words)));
        let arc = Seg2::Arc { center: c, radius: 2.0, start: 0.0, sweep: std::f64::consts::PI };
        assert_eq!(segment_point(&arc, 0.5), prism::segment_point(&arc, 0.5));
        let cubic = Seg2::Cubic { p0: c, p1: s, p2: e, p3: Vec2::new(1.0, 1.0) };
        assert_eq!(segment_point(&cubic, 0.25), prism::segment_point(&cubic, 0.25));
        // the axis queries' refusals keep their kinds
        let id = ops::translation([0.0; 3]).unwrap();
        let flat = [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let (lo, hi) = ([0.0; 3], [1.0, 2.0, 3.0]);
        assert_eq!(extent_along(lo, hi, &id, [0.0, 0.0, 1.0]), Ok(ops::extent_along(lo, hi, &id, [0.0, 0.0, 1.0]).unwrap()));
        assert_eq!(extent_along(lo, hi, &id, [0.0; 3]), Err(AxisRefusal::ZeroAxis));
        assert_eq!(along_own_axes(&flat, [1.0, 0.0, 0.0]), Err(AxisRefusal::FlatMap));
        assert_eq!(extent_along([f64::NAN, 0.0, 0.0], hi, &id, [1.0, 0.0, 0.0]), Err(AxisRefusal::NotFinite));
        assert_eq!(
            square_plane_offset(&id, [0.0, 0.0, 2.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]),
            Ok(ops::square_plane_offset(&id, [0.0, 0.0, 2.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]).unwrap())
        );
    }

    #[test]
    fn routed_segment_crossings_and_loop_distance_are_solidcores() {
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        assert_eq!(segment_crossings(&line((0.0, 0.0), (2.0, 2.0)), &line((0.0, 2.0), (2.0, 0.0))), vec![Vec2::new(1.0, 1.0)]);
        assert!(segment_crossings(&line((0.0, 0.0), (1.0, 0.0)), &line((0.0, 1.0), (1.0, 1.0))).is_empty());
        let square = |x: f64| Loop2::polygon(&[Vec2::new(x, 0.0), Vec2::new(x + 1.0, 0.0), Vec2::new(x + 1.0, 1.0), Vec2::new(x, 1.0)]);
        let gap = loop_distance(&square(0.0), &square(3.0), 1e-9).unwrap();
        assert!((gap - 2.0).abs() < 1e-9, "{gap}");
        assert_eq!(loop_distance(&square(0.0), &square(3.0), 1e-9), prism::loop_distance(&square(0.0), &square(3.0), 1e-9));
        assert_eq!(loop_distance(&square(0.0), &square(3.0), 0.0), None);
    }

    #[test]
    fn routed_unchecked_inverse_and_banded_solve_are_solidcores() {
        let m = translation([1.0, 2.0, 3.0]).unwrap();
        assert_eq!(inverse_unchecked(&m).unwrap(), solidcore_ops::affine::inverse_unchecked(&m).unwrap());
        assert_eq!(inverse_unchecked(&m).unwrap(), inverse(&m).unwrap());
        let rows = [0.0, 2.0, -1.0, -1.0, 2.0, -1.0, -1.0, 2.0, 0.0];
        let x = solve_banded(3, 1, &rows, &[1.0, 0.0, 1.0], 1e-14).unwrap();
        assert!(x.iter().all(|v| (v - 1.0).abs() < 1e-12), "{x:?}");
        assert_eq!(solve_banded(2, 1, &[0.0, 1.0, 1.0, 1.0, 1.0, 0.0], &[1.0, 1.0], 1e-14), None);
    }
}

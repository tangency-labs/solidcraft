//! The router's placement maths ([`solidcraft_kernel_api::Affine`]), as `solidcraft_kernel::affine`:
//! affine maps as row-vector matrices, points, axes and lines through them, reaches along a
//! direction, parallelograms on a plane, and the planar angle and curve helpers placement reads.
//!
//! The plain-value maths every build needs, kernel or none (compose and apply maps, translations,
//! reaches along a direction), comes from the neutral `cad-geom` directly: the same code solidcore
//! runs, so the answers are the same, and the stub build (no kernel) has it too.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::record::{Loop2, Region2, Seg2, Vec2};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::{Affine, Probes};

pub use solidcraft_kernel_api::affine::{AffineRefused, AxisRefusal, LoopPlacement, Matrix, OffsetQuad, SignedArea};

#[cfg(not(feature = "solidcore"))]
use crate::stub::{NO_KERNEL, unanswered};
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// Signed volume scale of the linear part.
pub fn linear_determinant(matrix: &Matrix) -> f64 {
    cad_geom::affine::linear_determinant(matrix)
}

/// The scale by `factors` that keeps `fixed`, along X, Y and Z or, with `turn`, along the
/// directions that rotation gives them.
pub fn scaling_along(fixed: [f64; 3], factors: [f64; 3], turn: Option<&Matrix>) -> Matrix {
    cad_geom::affine::scaling(fixed, factors, turn)
}

/// Unit direction with the input's sense.
pub fn directed_unit(axis: [f64; 3]) -> Option<[f64; 3]> {
    cad_geom::affine::directed_unit(axis)
}

/// Point carried by a displacement in the same frame.
pub fn translated_point(point: [f64; 3], by: [f64; 3]) -> [f64; 3] {
    cad_geom::affine::translated_point(point, by)
}

/// Apply the first turn and then the world-space turn.
pub fn compose_turn(first: [f64; 3], radians: f64, world: [f64; 3], turn: f64) -> Option<([f64; 3], f64)> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.compose_turn(first, radians, world, turn),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The move by `by`.
pub fn translation(by: [f64; 3]) -> Result<Matrix, AffineRefused> {
    cad_geom::affine::translation(by).map_err(|r| AffineRefused(r.to_string()))
}

/// The turn by `angle` radians, right-handed about `axis` (any length but none), about the
/// line through `point` along it.
pub fn rotation(point: [f64; 3], axis: [f64; 3], angle: f64) -> Result<Matrix, AffineRefused> {
    cad_geom::affine::rotation(point, axis, angle).map_err(|_| AffineRefused(cad_geom::Refused.to_string()))
}

/// The uniform scale by `factor`, keeping `center` in place.
pub fn scaling(center: [f64; 3], factor: f64) -> Result<Matrix, AffineRefused> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.scaling(center, factor),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(AffineRefused(NO_KERNEL.into())),
    }
}

/// `first`, then `second`: steps stacked into one map.
pub fn then(first: &Matrix, second: &Matrix) -> Result<Matrix, AffineRefused> {
    cad_geom::affine::then(first, second).map_err(|r| AffineRefused(r.to_string()))
}

/// The map that undoes `matrix`.
pub fn inverse(matrix: &Matrix) -> Result<Matrix, AffineRefused> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.inverse(matrix),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(AffineRefused(NO_KERNEL.into())),
    }
}

/// The map that undoes `matrix` by the kernel's own inversion, without [`inverse`]'s check that
/// the map is regular first.
pub fn inverse_unchecked(matrix: &Matrix) -> Result<Matrix, AffineRefused> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.inverse_unchecked(matrix),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(AffineRefused(NO_KERNEL.into())),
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
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.solve_banded(size, band, rows, right, least_pivot),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// `point` under `matrix`.
pub fn apply_point(matrix: &Matrix, point: [f64; 3]) -> [f64; 3] {
    cad_geom::affine::apply_point(matrix, point)
}

/// The part of the way from rigid move `from` to rigid move `to` that an eased move shows at `t`
/// (0 to 1 of its time), eased out: the turn by the shortest arc, `centre` (the moved bodies'
/// middle) along a straight line. At `t >= 1`, `to` itself.
pub fn eased_pose(from: &Matrix, to: &Matrix, centre: [f64; 3], t: f64) -> Matrix {
    cad_geom::affine::eased_pose(from, to, centre, t)
}

/// The translation that brings `from` to `to`.
pub fn translation_between(from: [f64; 3], to: [f64; 3]) -> Result<Matrix, AffineRefused> {
    cad_geom::affine::translation_between(from, to).map_err(|r| AffineRefused(r.to_string()))
}

/// Whether `matrix` is a rotation or reflection and a translation, with the axis and
/// homogeneous-entry tolerances given. A map not finite, or a tolerance not valid, is not.
pub fn is_rigid(matrix: &Matrix, axis_tol: f64, affine_tol: f64) -> bool {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.is_rigid(matrix, axis_tol, affine_tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("affine::is_rigid", false),
    }
}

/// The change from placement `seen` to placement `now` in the orthonormal plane frame
/// `origin`, `x`, `y`, as an in-plane 2 × 2 map and a move. `None` for an unchanged map, a
/// singular `seen`, a tilt or an in-plane reflection.
pub fn projection_motion(seen: &Matrix, now: &Matrix, origin: [f64; 3], x: [f64; 3], y: [f64; 3]) -> Option<([[f64; 2]; 2], [f64; 2])> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.projection_motion(seen, now, origin, x, y),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The orthonormal axes along `x` and in the plane of `x` and `y`, on `y`'s side (a direction
/// the kernel chooses when `y` runs along `x` or has no length).
pub fn orthonormal_axes(x: [f64; 3], y: [f64; 3]) -> Result<[[f64; 3]; 2], AffineRefused> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.orthonormal_axes(x, y),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(AffineRefused(NO_KERNEL.into())),
    }
}

/// The axes `x` and `y` of a frame whose normal runs along `d`: `y` along `v`'s part square to
/// `d` and `x = y × unit(d)`, both unit. Refused for numbers not finite, no length, or a `v` whose part
/// square to `d` is within its own rounding.
pub fn frame_axes(d: [f64; 3], v: [f64; 3]) -> Result<[[f64; 3]; 2], AffineRefused> {
    cad_geom::affine::frame_axes(d, v).ok_or_else(|| AffineRefused(cad_geom::Refused.to_string()))
}

/// A coordinate system's unit axes X, Y and Z: X along the part of `x` square to `z` (without
/// one, the model's X, or its Y when Z runs along X), and Y = Z × X. Refused for numbers not
/// finite, a direction of no length, or an `x` along `z`.
pub fn coordinate_axes(z: [f64; 3], x: Option<[f64; 3]>) -> Result<[[f64; 3]; 3], AffineRefused> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.coordinate_axes(z, x),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(AffineRefused(NO_KERNEL.into())),
    }
}

/// How far `at` is from the nearest piece of the polyline `line`, and that piece's unit
/// direction; none when no piece has a length.
pub fn nearest_piece(line: &[[f64; 3]], at: [f64; 3]) -> Option<(f64, [f64; 3])> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.nearest_piece(line, at),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// A plane's axes with the coordinates smaller than `noise` dropped, each unit again. `None`
/// when nothing sound is left; the caller keeps its own axes.
pub fn axis_squared_axes(x: [f64; 3], y: [f64; 3], noise: f64) -> Option<[[f64; 3]; 2]> {
    cad_geom::affine::axis_squared_axes(x, y, noise)
}

/// The signed angle about unit `normal` from unit `start` to unit `end`, in radians (a half
/// turn is positive).
pub fn signed_unit_angle(normal: [f64; 3], start: [f64; 3], end: [f64; 3]) -> Result<f64, AffineRefused> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.signed_unit_angle(normal, start, end),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(AffineRefused(NO_KERNEL.into())),
    }
}

/// The line through `origin` along `direction`, carried by `frame`.
pub fn line_in_frame(frame: &Matrix, origin: [f64; 3], direction: [f64; 3]) -> Result<([f64; 3], [f64; 3]), AffineRefused> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.line_in_frame(frame, origin, direction),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(AffineRefused(NO_KERNEL.into())),
    }
}

/// An undirected axis oriented by its largest component.
pub fn canonical_axis_direction(direction: [f64; 3]) -> [f64; 3] {
    cad_geom::affine::canonical_axis_direction(direction)
}

/// `direction` as a unit axis direction, oriented by its largest component; `None` shorter
/// than `min_length` or not finite.
pub fn unit_axis_direction(direction: [f64; 3], min_length: f64) -> Option<[f64; 3]> {
    cad_geom::affine::unit_axis_direction(direction, min_length)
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
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.placed_axis(definition_to_world, world_to_author, origin, direction),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(AffineRefused(NO_KERNEL.into())),
    }
}

/// The dot product of `point - origin` with `direction`: the distance from `origin` along a
/// unit `direction` (a longer one scales it by its length); negative behind `origin`.
pub fn distance_along(origin: [f64; 3], direction: [f64; 3], point: [f64; 3]) -> f64 {
    cad_geom::affine::distance_along(origin, direction, point)
}

/// The kernel's zone tolerance, in mm, for a model of size `size`: the distance below which two
/// points of such a model are one.
#[must_use]
pub fn zone_tolerance_for_size(size: f64) -> f64 {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Probes::zone_tolerance_for_size(&Solidcore, size),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("affine::zone_tolerance_for_size", f64::NAN),
    }
}

/// How far the box from `min` to `max` reaches from `origin` along `direction`, `[low,
/// high]`.
pub fn span_along(min: [f64; 3], max: [f64; 3], origin: [f64; 3], direction: [f64; 3]) -> Result<[f64; 2], AffineRefused> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.span_along(min, max, origin, direction),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(AffineRefused(NO_KERNEL.into())),
    }
}

/// How far the turn in `matrix` (a translation in it ignored) moves `pivot`: the move to add
/// to the turn about the origin to make it the turn about `pivot`.
pub fn pivot_displacement(matrix: &Matrix, pivot: [f64; 3]) -> Result<[f64; 3], AffineRefused> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.pivot_displacement(matrix, pivot),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(AffineRefused(NO_KERNEL.into())),
    }
}

/// `direction`, reversed when it points more than a right angle away from `like`. `None`
/// when either has no length or a number not finite.
pub fn same_sense(direction: [f64; 3], like: [f64; 3]) -> Option<[f64; 3]> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.same_sense(direction, like),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The least turn taking direction `from` onto `to`: the unit axis it turns about, along `from` ×
/// `to`, and its angle, 0 to pi. Where they are parallel or opposite the axis is one square to
/// `from`, so a half turn about it reverses `from`. `None` when either has no length or a number
/// not finite.
pub fn turn_between(from: [f64; 3], to: [f64; 3]) -> Option<([f64; 3], f64)> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.turn_between(from, to),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The corners (bottom-left, bottom-right, top-right, top-left) of a parallelogram on a plane:
/// its bottom edge from `bl` to `br`, its top-left corner `top_left` when it may stretch, else
/// `aspect` (height over width) times as high as wide. `None` for no area.
pub fn rect_of_aspect(bl: [f64; 2], br: [f64; 2], top_left: Option<[f64; 2]>, aspect: f64) -> Option<[[f64; 2]; 4]> {
    // The picture's plane is the sketch's, z = 0 with its normal along z.
    let on = |[x, y]: [f64; 2]| [x, y, 0.0];
    let corners = cad_geom::affine::rect_of_aspect(on(bl), on(br), top_left.map(on), [0.0, 0.0, 1.0], aspect)?;
    Some(corners.map(|[x, y, _]| [x, y]))
}

/// The plane through `origin` with the unit, square axes `x` and `y` brought onto the line
/// through `at` along the unit direction `dir`: tilted by the least turn that makes it parallel
/// to the line, then moved along its normal until it holds the line; a plane that already holds
/// it comes back unchanged. The new origin and axes; `None` for a number not finite or a line
/// square to the plane.
pub fn plane_onto_line(origin: [f64; 3], x: [f64; 3], y: [f64; 3], at: [f64; 3], dir: [f64; 3]) -> Option<([f64; 3], [[f64; 3]; 2])> {
    cad_geom::affine::plane_onto_line(origin, x, y, at, dir).map(|(o, x, y)| (o, [x, y]))
}

/// The opposite corner of an axis-aligned rectangle from its anchor `a` and cursor `h`.
/// Width and height are full side lengths, also when `centered`. A square uses the larger
/// cursor extent or one supplied size; two sizes override it. `None` for invalid sizes,
/// non-finite or overflowing numbers, or a collapsed square. A normal rectangle may have
/// a collapsed extent during placement.
pub fn rectangle_corner(a: [f64; 2], h: [f64; 2], centered: bool, square: bool, width: Option<f64>, height: Option<f64>) -> Option<[f64; 2]> {
    cad_geom::planar::rectangle_corner(a, h, centered, square, width, height)
}

/// A rectangle's base length and signed perpendicular cursor height. A zero height is valid;
/// a zero base, non-finite input or overflowing arithmetic returns `None`.
pub fn rectangle_three_point_dimensions(a: [f64; 2], b: [f64; 2], h: [f64; 2]) -> Option<(f64, f64)> {
    cad_geom::planar::rectangle_three_point_dimensions(a, b, h)
}

/// The corners `[a, b, far_from_b, far_from_a]` on an edge and the cursor's side. A square keeps
/// the first edge's length; otherwise the cursor sets the perpendicular height. A cursor on
/// the edge chooses its left for a square. `None` for collapsed or bad geometry.
pub fn rectangle_three_point(a: [f64; 2], b: [f64; 2], h: [f64; 2], square: bool) -> Option<[[f64; 2]; 4]> {
    cad_geom::planar::rectangle_three_point(a, b, h, square)
}

/// How a rectangle `aspect` times as high as wide fits a frame pinned at `bl`, `br` and `tl`:
/// its width, and whether the frame stretches it. `None` for no area.
pub fn fit_aspect(bl: [f64; 3], br: [f64; 3], tl: [f64; 3], aspect: f64) -> Option<(f64, bool)> {
    cad_geom::affine::fit_aspect(bl, br, tl, aspect)
}

/// The quad `corners` offset `lift` from its own plane on both sides. `None` for numbers not
/// finite or no area.
pub fn offset_quad(corners: [[f64; 3]; 4], lift: f64) -> Option<OffsetQuad> {
    cad_geom::affine::offset_quad(corners, lift)
}

/// The point `s` along edge `u` and `t` along edge `v` of the parallelogram at `corner`.
pub fn parallelogram_point(corner: [f64; 3], u: [f64; 3], v: [f64; 3], s: f64, t: f64) -> [f64; 3] {
    cad_geom::affine::parallelogram_point(corner, u, v, s, t)
}

/// A planar point in units of the axis-aligned chord from `leading_x` to `trailing_x`, its
/// nose at x = 0.
pub fn chord_coordinates(point: Vec2, leading_x: f64, trailing_x: f64) -> Result<Vec2, AffineRefused> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.chord_coordinates(point, leading_x, trailing_x),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(AffineRefused(NO_KERNEL.into())),
    }
}

/// The counter-clockwise angle from ray `start` to ray `end` about `center`, in radians
/// modulo one turn. `None` for a ray not finite or of no length.
pub fn counterclockwise_sweep(center: Vec2, start: Vec2, end: Vec2) -> Option<f64> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.counterclockwise_sweep(center, start, end),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Whether the cubic `piece` is a trimmed interval of the cubic `source`, either way round.
/// Other segment kinds are not.
pub fn cubic_contains(source: &Seg2, piece: &Seg2) -> bool {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.cubic_contains(source, piece),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("affine::cubic_contains", false),
    }
}

/// The circle of a loop of arcs making one directed turn on one stored support: its centre
/// and radius.
pub fn loop_circle(lp: &Loop2) -> Option<(Vec2, f64)> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.loop_circle(lp),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Whether `lp` holds `p` by the even-odd rule, decided exactly: `None` when `p` is on the
/// loop or within rounding of it.
pub fn loop_holds(lp: &Loop2, p: Vec2) -> Option<bool> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.loop_holds(lp, p),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Where the closed loop `a` lies against `b`, two loops within `tol` of each other counting as
/// meeting: `None` where the kernel cannot decide.
pub fn loop_placement(a: &Loop2, b: &Loop2, tol: f64) -> Option<LoopPlacement> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.loop_placement(a, b, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// How far `region` reaches along the unit `d`, each end within `eps`: `None` for a malformed
/// region or direction.
pub fn region_extent_along(region: &Region2, d: Vec2, eps: f64) -> Option<(f64, f64)> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.region_extent_along(region, d, eps),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// How far `region` reaches behind the point `p` against the unit `d` (`d · p` less its least
/// coordinate along `d`, within `eps`): `None` for a malformed region, direction or point.
pub fn region_reach_behind(region: &Region2, p: Vec2, d: Vec2, eps: f64) -> Option<f64> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.region_reach_behind(region, p, d, eps),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The signed area of the closed loop `lp` with the bound the kernel proves on its rounding. A
/// malformed segment is refused, in the kernel's words.
pub fn loop_signed_area(lp: &Loop2) -> Result<SignedArea, AffineRefused> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.loop_signed_area(lp),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(AffineRefused(NO_KERNEL.into())),
    }
}

/// The point a fraction `t` of the way along `seg`'s parameter (an arc's angle, a Bézier's own
/// parameter), as the kernel evaluates the segment: a point that is no number for a malformed
/// segment.
pub fn segment_point(seg: &Seg2, t: f64) -> Vec2 {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.segment_point(seg, t),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("affine::segment_point", Vec2::new(f64::NAN, f64::NAN)),
    }
}

/// Whether the closed loop `lp` of lines and arcs crosses or touches itself away from its
/// joins, pieces within `tol` counting as meeting: `None` where the kernel cannot decide.
pub fn loop_crosses_itself(lp: &Loop2, tol: f64) -> Option<bool> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.loop_crosses_itself(lp, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The parameters along the segment from `a` to `b` of those of `points` that lie on it within
/// `tol`, in order along it.
pub fn points_along_segment(a: Vec2, b: Vec2, points: &[Vec2], tol: f64) -> Vec<f64> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.points_along_segment(a, b, points, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("affine::points_along_segment", Vec::new()),
    }
}

/// The projected endpoints and interior split parameters of an opposing segment on a support.
pub fn opposed_segment_splits(support: [Vec2; 2], mate: [Vec2; 2], existing: &[f64], tol: f64) -> Option<([Vec2; 2], [Option<f64>; 2])> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.opposed_segment_splits(support, mate, existing, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// How far `p` is from `seg`, exactly, for a line or a circular arc: the foot clamped to a
/// line's ends; on an arc the radial distance where `p` is within its angles, else the
/// distance to the nearer end. `None` for a free-form segment or a point that is no number.
pub fn segment_distance(seg: &Seg2, p: Vec2) -> Option<f64> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.segment_distance(seg, p),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The points where the lines or circles carrying `a` and `b` cross: none for parallel
/// lines or circles that miss, two for a line through a circle or two circles that meet in
/// two places.
pub fn segment_crossings(a: &Seg2, b: &Seg2) -> Vec<Vec2> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.segment_crossings(a, b),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("affine::segment_crossings", Vec::new()),
    }
}

/// The least distance between the closed loops `a` and `b` (in one frame): zero where they
/// cross or touch within `tolerance`. `None` for a loop of other than lines and arcs, an
/// empty or oversized loop, or a `tolerance` that is not positive and finite.
pub fn loop_distance(a: &Loop2, b: &Loop2, tolerance: f64) -> Option<f64> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.loop_distance(a, b, tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Whether the circles `a` and `b` (centre and radius) are one hole: their centres and their
/// radii each less than `tol` apart.
pub fn same_circle(a: (Vec2, f64), b: (Vec2, f64), tol: f64) -> bool {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.same_circle(a, b, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("affine::same_circle", false),
    }
}

/// Where a note `height` high stands to name the circle `at` (centre and radius), level with
/// its centre and clear of its rim on the right: its lower left corner.
pub fn note_beside(at: (Vec2, f64), height: f64) -> Vec2 {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.note_beside(at, height),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("affine::note_beside", Vec2::new(f64::NAN, f64::NAN)),
    }
}

/// How far the box from `min` to `max` reaches along `axis` once placed by `placement`.
pub fn extent_along(min: [f64; 3], max: [f64; 3], placement: &Matrix, axis: [f64; 3]) -> Result<f64, AxisRefusal> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.extent_along(min, max, placement, axis),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(AxisRefusal::NoKernel),
    }
}

/// Whether `axis` runs along one of the own axes of a body placed by `placement`.
pub fn along_own_axes(placement: &Matrix, axis: [f64; 3]) -> Result<bool, AxisRefusal> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.along_own_axes(placement, axis),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(AxisRefusal::NoKernel),
    }
}

/// Where a flat face of a body placed by `placement` cuts the unit `axis`, if square to it.
pub fn square_plane_offset(placement: &Matrix, origin: [f64; 3], normal: [f64; 3], axis: [f64; 3]) -> Result<Option<f64>, AxisRefusal> {
    match which(OpKind::Affine) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.square_plane_offset(placement, origin, normal, axis),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(AxisRefusal::NoKernel),
    }
}

#[cfg(all(test, feature = "solidcore"))]
mod tests {
    use super::*;

    /// The maths from cad-geom refuses in the words the kernel interface always used.
    #[test]
    fn cad_geom_refusals_read_as_before() {
        let words = AffineRefused("invalid argument".into());
        assert_eq!(rotation([0.0; 3], [0.0; 3], 1.0), Err(words.clone()));
        assert_eq!(rotation([f64::NAN, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0), Err(words.clone()));
        assert_eq!(frame_axes([0.0, 0.0, 1.0], [0.0, 0.0, 3.0]), Err(words.clone()));
        assert_eq!(translation([f64::INFINITY, 0.0, 0.0]), Err(words));
        assert_eq!(frame_axes([0.0, 0.0, 2.0], [0.0, 3.0, 5.0]), Ok([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]));
    }
}

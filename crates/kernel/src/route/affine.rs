//! The router's placement maths, as `solidcraft_kernel::affine`: affine maps as row-vector
//! matrices, points, axes and lines through them, reaches along a direction, parallelograms on a
//! plane, and the planar angle and curve helpers placement reads (`scx_num`, `scx_algo`,
//! `scx_planar`, `scx_profile`, `scx_sheetmetal`).

use scx_num::certified::Verdict;
use scx_num::extent3d::Extent3d;
use scx_num::frame::Frame;
use scx_num::math::{self, Affine as Map};
use scx_num::units::Resolution;
use scx_num::vector2d::{Point2, Vec2 as XVec2};
use scx_num::vector3d::{Point3, Vec3 as XVec3};
use solidcraft_values::{Loop2, Region2, Seg2, Vec2};

pub use solidcraft_kernel_api::affine::{AffineRefused, AxisRefusal, LoopPlacement, Matrix, OffsetQuad, SignedArea};

use super::planar::{checked_segments, loose_loop, loose_seg, pt, v2};

/// How small a map's scale may be against its largest entry before it counts as flat, as a
/// placement's inverse refuses it.
const REGULAR_RATIO: f64 = 1e-9;

fn v([x, y, z]: [f64; 3]) -> XVec3 {
    XVec3::new(x, y, z)
}

fn p([x, y, z]: [f64; 3]) -> Point3 {
    Point3::new(x, y, z)
}

fn a3(v: XVec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn pa(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn q2([x, y]: [f64; 2]) -> Point2 {
    Point2::new(x, y)
}

fn a2(p: Point2) -> [f64; 2] {
    [p.x, p.y]
}

fn finite(v: &[f64]) -> bool {
    v.iter().all(|x| x.is_finite())
}

fn refused(e: impl std::fmt::Display) -> AffineRefused {
    AffineRefused(e.to_string())
}

fn not_finite() -> AffineRefused {
    AffineRefused("a number is not finite".into())
}

/// `matrix` as scx's affine map, refused for a projective fourth column.
fn map(matrix: &Matrix) -> Result<Map, AffineRefused> {
    Map::try_from(*matrix).map_err(refused)
}

/// The affine part of `matrix`: its first three columns, the fourth ignored.
fn affine_part(m: &Matrix) -> Map {
    let row = |r: [f64; 4]| XVec3::new(r[0], r[1], r[2]);
    Map::from_axes(row(m[0]), row(m[1]), row(m[2]), row(m[3]).to_point())
}

fn matrix(map: Map) -> Matrix {
    map.into()
}

fn axis_refusal(e: math::AxisRefusal) -> AxisRefusal {
    match e {
        math::AxisRefusal::ZeroAxis => AxisRefusal::ZeroAxis,
        math::AxisRefusal::FlatMap => AxisRefusal::FlatMap,
        math::AxisRefusal::NotFinite => AxisRefusal::NotFinite,
    }
}

/// Signed volume scale of the linear part.
pub fn linear_determinant(matrix: &Matrix) -> f64 {
    math::det3(&[matrix[0], matrix[1], matrix[2]])
}

/// Unit direction with the input's sense.
pub fn directed_unit(axis: [f64; 3]) -> Option<[f64; 3]> {
    v(axis).length_and_unit().map(|(_, u)| a3(*u))
}

/// Point carried by a displacement in the same frame.
pub fn translated_point(point: [f64; 3], by: [f64; 3]) -> [f64; 3] {
    pa(p(point) + v(by))
}

/// Apply the first turn and then the world-space turn. Collinear turns keep the first axis and
/// the full signed angle (winding included).
pub fn compose_turn(first: [f64; 3], radians: f64, world: [f64; 3], turn: f64) -> Option<([f64; 3], f64)> {
    use scx_num::fmath::{atan2, sin_cos};
    if !radians.is_finite() || !turn.is_finite() {
        return None;
    }
    let (_, a) = v(first).length_and_unit()?;
    let (_, b) = v(world).length_and_unit()?;
    let (a, b) = (*a, *b);
    if a == b || a == -b {
        let sum = radians + if a == b { turn } else { -turn };
        return sum.is_finite().then_some((a3(a), sum));
    }
    if radians == 0.0 {
        return Some((a3(b), turn));
    }
    // The product of the two turns' quaternions, the world turn on the left as it acts last.
    let (s, c) = sin_cos(radians * 0.5);
    let (t, d) = sin_cos(turn * 0.5);
    let (u, w) = (a * s, b * t);
    let vector = u * d + w * c + w.cross(u);
    Some(match vector.length_and_unit() {
        Some((len, axis)) => (a3(*axis), 2.0 * atan2(len, c * d - w.dot(u))),
        None => (a3(b), 0.0),
    })
}

/// The move by `by`.
pub fn translation(by: [f64; 3]) -> Result<Matrix, AffineRefused> {
    if !finite(&by) {
        return Err(not_finite());
    }
    Ok(matrix(Map::translation(v(by))))
}

/// The turn by `angle` radians, right-handed about `axis` (any length but none), about the
/// line through `point` along it.
pub fn rotation(point: [f64; 3], axis: [f64; 3], angle: f64) -> Result<Matrix, AffineRefused> {
    Map::rotation(p(point), v(axis), angle).map(matrix).map_err(refused)
}

/// The uniform scale by `factor`, keeping `center` in place.
pub fn scaling(center: [f64; 3], factor: f64) -> Result<Matrix, AffineRefused> {
    Map::uniform_scaling(p(center), factor).map(matrix).map_err(refused)
}

/// The scale by `factors` that keeps `fixed`, along X, Y and Z or, with `turn`, along the images of
/// X, Y and Z under that rotation (main's, #37968). Along a direction `t` by the factor `k` it adds
/// `(k - 1) t tᵀ` to the identity, so a direction with the factor 1 stays exactly as it was.
pub fn scaling_along(fixed: [f64; 3], factors: [f64; 3], turn: Option<&Matrix>) -> Matrix {
    let [kx, ky, kz] = factors;
    let Some(turn) = turn else {
        let [x, y, z] = fixed;
        return [[kx, 0.0, 0.0, 0.0], [0.0, ky, 0.0, 0.0], [0.0, 0.0, kz, 0.0], [x * (1.0 - kx), y * (1.0 - ky), z * (1.0 - kz), 1.0]];
    };
    let mut out = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let [x, y, z, _] = *turn;
    for ([a, b, c, _], k) in [(x, kx), (y, ky), (z, kz)] {
        let [fx, fy, fz] = fixed;
        let shares = [a, b, c, -(a * fx + b * fy + c * fz)];
        for (row, share) in out.iter_mut().zip(shares) {
            for (to, t) in row.iter_mut().zip([a, b, c]) {
                *to += share * t * (k - 1.0);
            }
        }
    }
    out
}

/// `first`, then `second`: steps stacked into one map.
pub fn then(first: &Matrix, second: &Matrix) -> Result<Matrix, AffineRefused> {
    if !finite(first.as_flattened()) || !finite(second.as_flattened()) {
        return Err(not_finite());
    }
    let both = matrix(map(second)? * map(first)?);
    if finite(both.as_flattened()) { Ok(both) } else { Err(not_finite()) }
}

/// The map that undoes `matrix`.
pub fn inverse(matrix: &Matrix) -> Result<Matrix, AffineRefused> {
    let m = map(matrix)?;
    if m.is_regular(REGULAR_RATIO) != Verdict::Yes {
        return Err(AffineRefused("the map is not proved regular".into()));
    }
    inverted(m)
}

fn inverted(m: Map) -> Result<Matrix, AffineRefused> {
    let back = m.inverse().ok_or_else(|| AffineRefused("the map has no inverse".into()))?;
    let back = matrix(back);
    if finite(back.as_flattened()) { Ok(back) } else { Err(not_finite()) }
}

/// The map that undoes `matrix` by the kernel's own inversion, without [`inverse`]'s check that
/// the map is regular first.
pub fn inverse_unchecked(matrix: &Matrix) -> Result<Matrix, AffineRefused> {
    inverted(map(matrix)?)
}

/// The solution of `A x = right` for a banded `size` by `size` matrix of half-width `band` (`rows`:
/// `size` rows of `2 * band + 1` numbers, row `i` holding `A[i][j]` at `j - i + band`), by LU
/// decomposition, the equations scaled so the kernel's least pivot stands for the share
/// `least_pivot` of the largest diagonal number. `None` for no unknowns, a number not finite, sizes
/// that disagree, or a matrix not positive definite to within that share.
#[must_use]
pub fn solve_banded(size: usize, band: usize, rows: &[f64], right: &[f64], least_pivot: f64) -> Option<Vec<f64>> {
    scx_num::banded::solve_banded(size, band, rows, right, least_pivot).ok()
}

/// `point` under `matrix`.
pub fn apply_point(matrix: &Matrix, point: [f64; 3]) -> [f64; 3] {
    pa(affine_part(matrix).apply(p(point)))
}

/// The translation that brings `from` to `to`.
pub fn translation_between(from: [f64; 3], to: [f64; 3]) -> Result<Matrix, AffineRefused> {
    if !finite(&from) || !finite(&to) {
        return Err(not_finite());
    }
    translation(a3(p(to) - p(from)))
}

/// Whether `matrix` is a rotation or reflection and a translation, with the axis and
/// homogeneous-entry tolerances given. A map not finite, or a tolerance not valid, is not.
pub fn is_rigid(matrix: &Matrix, axis_tol: f64, affine_tol: f64) -> bool {
    let [x, y, z, t] = matrix;
    affine_tol.is_finite()
        && affine_tol > 0.0
        && finite(matrix.as_flattened())
        && [x, y, z].iter().all(|r| r[3].abs() < affine_tol)
        && (t[3] - 1.0).abs() < affine_tol
        && affine_part(matrix).is_rigid(axis_tol)
}

/// The change from placement `seen` to placement `now` in the orthonormal plane frame
/// `origin`, `x`, `y`, as an in-plane 2 × 2 map and a move. `None` for an unchanged map, a
/// singular `seen`, a tilt or an in-plane reflection.
pub fn projection_motion(seen: &Matrix, now: &Matrix, origin: [f64; 3], x: [f64; 3], y: [f64; 3]) -> Option<([[f64; 2]; 2], [f64; 2])> {
    let back = map(seen).ok()?.inverse()?;
    let moved = map(now).ok()? * back;
    let (a, b) = moved.plane_motion(p(origin), v(x), v(y), 1e-9, 1e-12)?;
    Some((a, [b.x, b.y]))
}

/// The orthonormal axes along `x` and in the plane of `x` and `y`, on `y`'s side (a direction
/// the kernel chooses when `y` runs along `x` or has no length).
pub fn orthonormal_axes(x: [f64; 3], y: [f64; 3]) -> Result<[[f64; 3]; 2], AffineRefused> {
    if !finite(&x) || !finite(&y) {
        return Err(not_finite());
    }
    let [x, y] = math::orthonormal_frame(v(x), v(y)).map_err(refused)?;
    Ok([a3(x), a3(y)])
}

/// The axes `x` and `y` of a frame whose normal runs along `d`: `y` along `v`'s part square to
/// `d` and `x = y × unit(d)`, both unit. Refused for numbers not finite, no length, or a `v` whose part
/// square to `d` is within its own rounding.
pub fn frame_axes(d: [f64; 3], y_hint: [f64; 3]) -> Result<[[f64; 3]; 2], AffineRefused> {
    let frame = Frame::toward_y(Point3::ORIGIN, v(d), v(y_hint)).ok_or_else(|| AffineRefused("no frame toward that direction".into()))?;
    Ok([a3(*frame.x()), a3(*frame.y())])
}

/// A plane's axes with the coordinates smaller than `noise` dropped, each unit again. `None`
/// when nothing sound is left; the caller keeps its own axes.
pub fn axis_squared_axes(x: [f64; 3], y: [f64; 3], noise: f64) -> Option<[[f64; 3]; 2]> {
    let [x, y] = math::axis_squared_frame(v(x), v(y), noise)?;
    Some([a3(x), a3(y)])
}

/// The signed angle about unit `normal` from unit `start` to unit `end`, in radians (a half
/// turn is positive).
pub fn signed_unit_angle(normal: [f64; 3], start: [f64; 3], end: [f64; 3]) -> Result<f64, AffineRefused> {
    v(normal).signed_unit_angle(v(start), v(end)).map_err(refused)
}

/// The line through `origin` along `direction`, carried by `frame`.
pub fn line_in_frame(frame: &Matrix, origin: [f64; 3], direction: [f64; 3]) -> Result<([f64; 3], [f64; 3]), AffineRefused> {
    let back = map(&inverse(frame)?)?;
    let (o, d) = back.apply_line(p(origin), v(direction));
    let (o, d) = (pa(o), a3(d));
    if finite(&o) && finite(&d) { Ok((o, d)) } else { Err(not_finite()) }
}

/// An undirected axis oriented by its largest component.
pub fn canonical_axis_direction(direction: [f64; 3]) -> [f64; 3] {
    a3(v(direction).canonical_axis_direction())
}

/// `direction` as a unit axis direction, oriented by its largest component; `None` shorter
/// than `min_length` or not finite.
pub fn unit_axis_direction(direction: [f64; 3], min_length: f64) -> Option<[f64; 3]> {
    v(direction).unit_axis_direction(min_length).map(|u| a3(*u))
}

/// A definition's axis carried into world coordinates by `definition_to_world`, oriented
/// there, and expressed in the authoring frame by `world_to_author`.
pub fn placed_axis(
    definition_to_world: &Matrix,
    world_to_author: &Matrix,
    origin: [f64; 3],
    direction: [f64; 3],
) -> Result<([f64; 3], [f64; 3]), AffineRefused> {
    let (o, d) = affine_part(definition_to_world).apply_axis(p(origin), v(direction)).map_err(refused)?;
    let (o, d) = affine_part(world_to_author).apply_line(o, d);
    let (o, d) = (pa(o), a3(d));
    if finite(&o) && finite(&d) { Ok((o, d)) } else { Err(not_finite()) }
}

/// The dot product of `point - origin` with `direction`: the distance from `origin` along a
/// unit `direction` (a longer one scales it by its length); negative behind `origin`.
pub fn distance_along(origin: [f64; 3], direction: [f64; 3], point: [f64; 3]) -> f64 {
    p(point).distance_along(p(origin), v(direction))
}

/// The kernel's zone tolerance, in mm, for a model of size `size`: the distance below which two
/// points of such a model are one.
#[must_use]
pub fn zone_tolerance_for_size(size: f64) -> f64 {
    scx_num::tol::zone_for_size(size).mm()
}

/// How far the box from `min` to `max` reaches from `origin` along `direction`, `[low,
/// high]`.
pub fn span_along(min: [f64; 3], max: [f64; 3], origin: [f64; 3], direction: [f64; 3]) -> Result<[f64; 2], AffineRefused> {
    if !finite(&min) || !finite(&max) || !finite(&origin) || !finite(&direction) {
        return Err(not_finite());
    }
    let boxed = Extent3d::from_bounds(min[0], min[1], min[2], max[0], max[1], max[2]).ok_or_else(|| AffineRefused("the box is empty".into()))?;
    let span = boxed.span_along(p(origin), v(direction));
    if finite(&span) { Ok(span) } else { Err(not_finite()) }
}

/// How far the turn in `matrix` (a translation in it ignored) moves `pivot`: the move to add
/// to the turn about the origin to make it the turn about `pivot`.
pub fn pivot_displacement(matrix: &Matrix, pivot: [f64; 3]) -> Result<[f64; 3], AffineRefused> {
    if !finite(matrix.as_flattened()) || !finite(&pivot) {
        return Err(not_finite());
    }
    let d = a3(affine_part(matrix).pivot_displacement(v(pivot)));
    if finite(&d) { Ok(d) } else { Err(not_finite()) }
}

/// `direction`, reversed when it points more than a right angle away from `like`. `None`
/// when either has no length or a number not finite.
pub fn same_sense(direction: [f64; 3], like: [f64; 3]) -> Option<[f64; 3]> {
    v(direction).with_sense_of(v(like)).map(a3)
}

/// The least turn taking direction `from` onto `to`: the unit axis it turns about, along `from` ×
/// `to`, and its angle, 0 to pi. Where they are parallel or opposite (the cross product of the
/// units no longer than 1e-9) the axis is one square to `from`, so a half turn about it reverses
/// `from`. `None` when either has no length or a number not finite.
pub fn turn_between(from: [f64; 3], to: [f64; 3]) -> Option<([f64; 3], f64)> {
    if !finite(&from) || !finite(&to) {
        return None;
    }
    let (_, a) = v(from).length_and_unit()?;
    let (_, b) = v(to).length_and_unit()?;
    let (a, b) = (*a, *b);
    let cross = a.cross(b);
    let dot = a.dot(b);
    match cross.length_and_unit() {
        Some((len, axis)) if len > 1e-9 => Some((a3(*axis), scx_num::fmath::atan2(len, dot))),
        _ => {
            // Square to `from`: its cross with the world axis it leans along least.
            let least = if a.x.abs() <= a.y.abs() && a.x.abs() <= a.z.abs() {
                XVec3::new(1.0, 0.0, 0.0)
            } else if a.y.abs() <= a.z.abs() {
                XVec3::new(0.0, 1.0, 0.0)
            } else {
                XVec3::new(0.0, 0.0, 1.0)
            };
            let (_, square) = a.cross(least).length_and_unit()?;
            Some((a3(*square), if dot > 0.0 { 0.0 } else { std::f64::consts::PI }))
        }
    }
}

/// The rotation part of rigid `m` as a unit quaternion `[w, x, y, z]` (row-vector matrix: row `i`
/// is the image of axis `i`).
fn turn_of(m: &Matrix) -> [f64; 4] {
    let (c0, c1, c2) = ([m[0][0], m[0][1], m[0][2]], [m[1][0], m[1][1], m[1][2]], [m[2][0], m[2][1], m[2][2]]);
    let trace = c0[0] + c1[1] + c2[2];
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [0.25 * s, (c1[2] - c2[1]) / s, (c2[0] - c0[2]) / s, (c0[1] - c1[0]) / s]
    } else if c0[0] > c1[1] && c0[0] > c2[2] {
        let s = (1.0 + c0[0] - c1[1] - c2[2]).sqrt() * 2.0;
        [(c1[2] - c2[1]) / s, 0.25 * s, (c1[0] + c0[1]) / s, (c2[0] + c0[2]) / s]
    } else if c1[1] > c2[2] {
        let s = (1.0 + c1[1] - c0[0] - c2[2]).sqrt() * 2.0;
        [(c2[0] - c0[2]) / s, (c1[0] + c0[1]) / s, 0.25 * s, (c2[1] + c1[2]) / s]
    } else {
        let s = (1.0 + c2[2] - c0[0] - c1[1]).sqrt() * 2.0;
        [(c0[1] - c1[0]) / s, (c2[0] + c0[2]) / s, (c2[1] + c1[2]) / s, 0.25 * s]
    };
    quat_unit(q)
}

fn quat_dot(a: [f64; 4], b: [f64; 4]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]
}

fn quat_unit(q: [f64; 4]) -> [f64; 4] {
    let l = quat_dot(q, q).sqrt();
    if l > 0.0 { q.map(|c| c / l) } else { [1.0, 0.0, 0.0, 0.0] }
}

/// Shortest-arc spherical interpolation of unit quaternions.
fn quat_slerp(a: [f64; 4], b: [f64; 4], t: f64) -> [f64; 4] {
    let mut d = quat_dot(a, b);
    let b = if d < 0.0 {
        d = -d;
        b.map(|c| -c)
    } else {
        b
    };
    let mix = |ka: f64, kb: f64| [a[0] * ka + b[0] * kb, a[1] * ka + b[1] * kb, a[2] * ka + b[2] * kb, a[3] * ka + b[3] * kb];
    if d > 0.9995 {
        return quat_unit(mix(1.0 - t, t));
    }
    let th = scx_num::fmath::acos(d.clamp(-1.0, 1.0));
    let s = scx_num::fmath::sin(th);
    quat_unit(mix(scx_num::fmath::sin((1.0 - t) * th) / s, scx_num::fmath::sin(t * th) / s))
}

/// The images of the X, Y and Z axes under the turn of a unit quaternion.
fn turn_axes([w, x, y, z]: [f64; 4]) -> [[f64; 3]; 3] {
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)],
        [2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)],
        [2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)],
    ]
}

/// The part of the way from rigid move `from` to rigid move `to` that an eased move shows at `t`
/// (0 to 1 of its time), eased out (`1 - (1 - t)^3`): the turn by the shortest arc, `centre` (the
/// moved bodies' middle) along a straight line. At `t >= 1`, `to` itself; before 0, `from`.
pub fn eased_pose(from: &Matrix, to: &Matrix, centre: [f64; 3], t: f64) -> Matrix {
    if t >= 1.0 {
        return *to;
    }
    let u = 1.0 - t.max(0.0);
    let e = 1.0 - u * u * u;
    let [c0, c1, c2] = turn_axes(quat_slerp(turn_of(from), turn_of(to), e));
    let (a, b) = (apply_point(from, centre), apply_point(to, centre));
    let at = [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * e);
    let [cx, cy, cz] = centre;
    let turned = [0, 1, 2].map(|i| c0[i] * cx + c1[i] * cy + c2[i] * cz);
    let [sx, sy, sz] = [0, 1, 2].map(|i| at[i] - turned[i]);
    [[c0[0], c0[1], c0[2], 0.0], [c1[0], c1[1], c1[2], 0.0], [c2[0], c2[1], c2[2], 0.0], [sx, sy, sz, 1.0]]
}

/// The corners (bottom-left, bottom-right, top-right, top-left) of a parallelogram on a plane:
/// its bottom edge from `bl` to `br`, its top-left corner `top_left` when it may stretch, else
/// `aspect` (height over width) times as high as wide. `None` for no area.
pub fn rect_of_aspect(bl: [f64; 2], br: [f64; 2], top_left: Option<[f64; 2]>, aspect: f64) -> Option<[[f64; 2]; 4]> {
    let on = |[x, y]: [f64; 2]| Point3::new(x, y, 0.0);
    let corners = math::rect_of_aspect(on(bl), on(br), top_left.map(on), XVec3::new(0.0, 0.0, 1.0), aspect)?;
    Some(corners.map(|c| [c.x, c.y]))
}

/// The plane through `origin` with the unit, square axes `x` and `y` brought onto the line
/// through `at` along the unit direction `dir`: tilted by the least turn that makes it parallel
/// to the line, then moved along its normal until it holds the line; a plane that already holds
/// it comes back unchanged. The new origin and axes; `None` for a number not finite or a line
/// square to the plane.
pub fn plane_onto_line(origin: [f64; 3], x: [f64; 3], y: [f64; 3], at: [f64; 3], dir: [f64; 3]) -> Option<([f64; 3], [[f64; 3]; 2])> {
    let base = Frame::new(p(origin), v(x).cross(v(y)), v(x))?;
    let (_, dir) = v(dir).length_and_unit()?;
    let moved = scx_algo::geom::datum::plane_onto_line(&base, p(at), dir).ok()?;
    Some((pa(moved.origin()), [a3(*moved.x()), a3(*moved.y())]))
}

/// The opposite corner of an axis-aligned rectangle from its anchor `a` and cursor `h`.
/// Width and height are full side lengths, also when `centered`. A square uses the larger
/// cursor extent or one supplied size; two sizes override it. `None` for invalid sizes,
/// non-finite or overflowing numbers, or a collapsed square. A normal rectangle may have
/// a collapsed extent during placement.
pub fn rectangle_corner(a: [f64; 2], h: [f64; 2], centered: bool, square: bool, width: Option<f64>, height: Option<f64>) -> Option<[f64; 2]> {
    math::rectangle_corner(q2(a), q2(h), centered, square, width, height).map(a2)
}

/// A rectangle's base length and signed perpendicular cursor height. A zero height is valid;
/// a zero base, non-finite input or overflowing arithmetic returns `None`.
pub fn rectangle_three_point_dimensions(a: [f64; 2], b: [f64; 2], h: [f64; 2]) -> Option<(f64, f64)> {
    math::rectangle_three_point_dimensions(q2(a), q2(b), q2(h))
}

/// The corners `[a, b, far_from_b, far_from_a]` on an edge and the cursor's side. A square keeps
/// the first edge's length; otherwise the cursor sets the perpendicular height. A cursor on
/// the edge chooses its left for a square. `None` for collapsed or bad geometry.
pub fn rectangle_three_point(a: [f64; 2], b: [f64; 2], h: [f64; 2], square: bool) -> Option<[[f64; 2]; 4]> {
    math::rectangle_three_point(q2(a), q2(b), q2(h), square).map(|c| c.map(a2))
}

/// How a rectangle `aspect` times as high as wide fits a frame pinned at `bl`, `br` and `tl`:
/// its width, and whether the frame stretches it. `None` for no area.
pub fn fit_aspect(bl: [f64; 3], br: [f64; 3], tl: [f64; 3], aspect: f64) -> Option<(f64, bool)> {
    math::fit_aspect(p(bl), p(br), p(tl), aspect)
}

/// The quad `corners` offset `lift` from its own plane on both sides. `None` for numbers not
/// finite or no area.
pub fn offset_quad(corners: [[f64; 3]; 4], lift: f64) -> Option<OffsetQuad> {
    let (normal, up, down) = math::offset_quad(corners.map(p), lift)?;
    Some((a3(normal), up.map(pa), down.map(pa)))
}

/// The point `s` along edge `u` and `t` along edge `v` of the parallelogram at `corner`.
pub fn parallelogram_point(corner: [f64; 3], u: [f64; 3], w: [f64; 3], s: f64, t: f64) -> [f64; 3] {
    pa(math::parallelogram_point(p(corner), v(u), v(w), s, t))
}

/// A planar point in units of the axis-aligned chord from `leading_x` to `trailing_x`, its
/// nose at x = 0.
pub fn chord_coordinates(point: Vec2, leading_x: f64, trailing_x: f64) -> Result<Vec2, AffineRefused> {
    scx_planar::chord_coordinates(pt(point), leading_x, trailing_x).map(v2).map_err(refused)
}

/// The counter-clockwise angle from ray `start` to ray `end` about `center`, in radians
/// modulo one turn. `None` for a ray not finite or of no length.
pub fn counterclockwise_sweep(center: Vec2, start: Vec2, end: Vec2) -> Option<f64> {
    let (ax, ay) = (start.x - center.x, start.y - center.y);
    let (bx, by) = (end.x - center.x, end.y - center.y);
    if !finite(&[ax, ay, bx, by]) || (ax == 0.0 && ay == 0.0) || (bx == 0.0 && by == 0.0) {
        return None;
    }
    let atan2 = scx_num::fmath::atan2;
    Some((atan2(by, bx) - atan2(ay, ax)).rem_euclid(std::f64::consts::TAU))
}

/// Whether the cubic `piece` is a trimmed interval of the cubic `source`, either way round,
/// within control-point roundoff (`scx_planar::Segment::contains_piece`). Other segment kinds
/// are not.
///
/// # Errors
///
/// When a control point is not finite.
pub fn cubic_contains(source: &Seg2, piece: &Seg2) -> Result<bool, AffineRefused> {
    let cubic = |s: &Seg2| match *s {
        Seg2::Cubic { p0, p1, p2, p3 } => Some((p0, p1, p2, p3)),
        _ => None,
    };
    let (Some(s), Some(c)) = (cubic(source), cubic(piece)) else {
        return Ok(false);
    };
    let segment = |(p0, p1, p2, p3): (Vec2, Vec2, Vec2, Vec2)| {
        finite(&[p0.x, p0.y, p1.x, p1.y, p2.x, p2.y, p3.x, p3.y]).then(|| scx_planar::Segment::Cubic {
            start: pt(p0),
            c1: pt(p1),
            c2: pt(p2),
            end: pt(p3),
        })
    };
    let (Some(source), Some(piece)) = (segment(s), segment(c)) else {
        return Err(not_finite());
    };
    Ok(source.contains_piece(&piece))
}

/// Whether the conic arc `piece` is a trimmed interval of the conic arc `source` (rational
/// quadratics of end weights 1), either way round, within control-point roundoff and the
/// weight that moves the piece by it (`scx_planar::Segment::contains_piece`, PF5122). Other
/// segment kinds are not.
///
/// # Errors
///
/// When a control point or a weight is not finite, or a weight is not positive.
pub fn conic_contains(source: &Seg2, piece: &Seg2) -> Result<bool, AffineRefused> {
    let conic = |s: &Seg2| match *s {
        Seg2::Conic { a, apex, b, w } => Some((a, apex, b, w)),
        _ => None,
    };
    let (Some(s), Some(c)) = (conic(source), conic(piece)) else {
        return Ok(false);
    };
    let segment = |(a, apex, b, w): (Vec2, Vec2, Vec2, f64)| {
        (finite(&[a.x, a.y, apex.x, apex.y, b.x, b.y, w]) && w > 0.0).then(|| scx_planar::Segment::Conic {
            start: pt(a),
            apex: pt(apex),
            end: pt(b),
            weight: w,
        })
    };
    let (Some(source), Some(piece)) = (segment(s), segment(c)) else {
        return Err(not_finite());
    };
    Ok(source.contains_piece(&piece))
}

/// The circle of a loop of arcs making one directed turn on one stored support: its centre
/// and radius.
pub fn loop_circle(lp: &Loop2) -> Option<(Vec2, f64)> {
    let c = scx_planar::loop_circle(&loose_loop(lp)?)?;
    Some((v2(c.centre), c.radius))
}

/// The resolution [`loop_holds`] classifies at (mm): far below any distance a caller probes at.
const HOLDS_RESOLUTION: f64 = 1e-9;

/// Whether `lp` holds `p` by the even-odd rule, decided exactly: `None` when `p` is on the
/// loop or within rounding of it.
pub fn loop_holds(lp: &Loop2, at: Vec2) -> Option<bool> {
    let loose = scx_profile::Region2::new(loose_loop(lp)?, Vec::new());
    // Classify against a resolution at rounding scale, not the 1e-5 mm default: callers probe
    // points a millionth of an edge in from a corner.
    let region = scx_planar::Region::from_loose(&loose, Resolution::new(scx_num::units::Length::from_mm(HOLDS_RESOLUTION))?).ok()?;
    match region.classify(pt(at)).ok()? {
        scx_planar::Place::Inside => Some(true),
        scx_planar::Place::Outside => Some(false),
        scx_planar::Place::Boundary => None,
    }
}

/// Where the closed loop `a` lies against `b`, two loops within `tol` of each other counting as
/// meeting: `None` where the kernel cannot decide.
pub fn loop_placement(a: &Loop2, b: &Loop2, tol: f64) -> Option<LoopPlacement> {
    let (a, b) = (checked_segments(a)?, checked_segments(b)?);
    Some(match scx_planar::placement(&a, &b, tol).ok()? {
        scx_planar::LoopPlacement::Inside => LoopPlacement::Inside,
        scx_planar::LoopPlacement::Outside => LoopPlacement::Outside,
        scx_planar::LoopPlacement::Coincident => LoopPlacement::Coincident,
        scx_planar::LoopPlacement::Crossing => LoopPlacement::Crossing,
    })
}

/// How far `region` reaches along the unit `d`, each end within `eps`: `None` for a malformed
/// region or direction.
pub fn region_extent_along(region: &Region2, d: Vec2, eps: f64) -> Option<(f64, f64)> {
    let outer = loose_loop(&region.outer)?;
    let d = XVec2::new(d.x, d.y).normalized()?;
    outer.extent_along(d, eps).ok()
}

/// How far `region` reaches behind the point `p` against the unit `d`: `d · p` less its least
/// coordinate along `d` ([`region_extent_along`], within `eps`). `None` where
/// [`region_extent_along`] is, or for a `p` that is not finite.
pub fn region_reach_behind(region: &Region2, p: Vec2, d: Vec2, eps: f64) -> Option<f64> {
    if !(p.x.is_finite() && p.y.is_finite()) {
        return None;
    }
    let (least, _) = region_extent_along(region, d, eps)?;
    Some(d.x * p.x + d.y * p.y - least)
}

/// The signed area of the closed loop `lp` with the bound the kernel proves on its rounding. A
/// malformed segment is refused, in the kernel's words. The loop is read as a sketch draws it
/// (`scx_planar::Region::drawn`): a cubic turning a half turn or more is halved into parts that
/// enclose the same area; a loop that is not one loop as drawn (a whole circle in it among other
/// segments) is refused.
pub fn loop_signed_area(lp: &Loop2) -> Result<SignedArea, AffineRefused> {
    let loose = loose_loop(lp).ok_or_else(|| AffineRefused("a Bézier segment scx does not hold".into()))?;
    let res = Resolution::DEFAULT;
    let segments = loose
        .segs
        .iter()
        .enumerate()
        .map(|(segment, s)| {
            scx_planar::Segment::from_loose(s, res).map_err(|f| refused(f.at(scx_planar::SegmentRef { in_loop: scx_planar::LoopId::Outer, segment })))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let drawn = scx_planar::Region::drawn(segments, Vec::new(), res).map_err(refused)?;
    if !drawn.lobes().is_empty() || !drawn.region().holes().is_empty() {
        return Err(AffineRefused("the loop passes a point twice: it bounds more than one loop".into()));
    }
    let region = drawn.region();
    let (value, bound) = region.outer().signed_area_bounded();
    let value = if region.outer_reversed() { -value } else { value };
    Ok(SignedArea { value, bound })
}

/// The point a fraction `t` of the way along `seg`'s parameter (an arc's angle, a Bézier's own
/// parameter), as the kernel evaluates the segment: a point that is no number for a malformed
/// segment.
pub fn segment_point(seg: &Seg2, t: f64) -> Vec2 {
    loose_seg(seg)
        .and_then(|s| scx_planar::Segment::from_loose(&s, Resolution::DEFAULT).ok())
        .map_or(Vec2::new(f64::NAN, f64::NAN), |s| v2(s.point_at(t)))
}

/// Whether the closed loop `lp` of lines and arcs crosses or touches itself away from its
/// joins, pieces within `tol` counting as meeting: `None` where the kernel cannot decide.
///
/// The loop is built as a region's outer loop at the resolution `tol`: a crossing or a touch
/// away from a shared end it refuses is a yes, a loop it builds a no. `None` for a `tol` that is
/// not above 0, a loop that is open or malformed, or one the certified arithmetic cannot settle.
pub fn loop_crosses_itself(lp: &Loop2, tol: f64) -> Option<bool> {
    let res = Resolution::new(scx_num::units::Length::from_mm(tol))?;
    let loose = scx_profile::Region2::new(loose_loop(lp)?, Vec::new());
    match scx_planar::Region::from_loose(&loose, res) {
        Ok(_) => Some(false),
        Err(scx_planar::PlanarError::Crossing { .. } | scx_planar::PlanarError::Touching { .. }) => Some(true),
        Err(_) => None,
    }
}

/// The parameters along the segment from `a` to `b` of those of `points` that lie on it within
/// `tol`, in order along it.
pub fn points_along_segment(a: Vec2, b: Vec2, points: &[Vec2], tol: f64) -> Vec<f64> {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = scx_num::fmath::hypot(dx, dy);
    let mut ts: Vec<f64> = Vec::new();
    if len.is_finite() && tol.is_finite() && len > tol {
        for q in points {
            let (vx, vy) = (q.x - a.x, q.y - a.y);
            let t = (vx * dx + vy * dy) / (len * len);
            if t * len > tol && (1.0 - t) * len > tol && (vx * dy - vy * dx).abs() <= tol * len {
                ts.push(t);
            }
        }
    }
    ts.sort_by(f64::total_cmp);
    ts.dedup_by(|x, y| (*x - *y).abs() * len <= tol);
    ts
}

/// Where the ends of `mate`, running against the straight `support`, cut it: each mate end's
/// foot on the support (clamped to its ends) and, for a foot inside the support clear of its
/// ends, of `existing` cuts and of the first end's cut by `tol`, that cut as a fraction along
/// it. `None` when there is nothing to cut, or for a `tol` that is not positive and finite or a
/// coordinate that is no number (scx's `line_split::opposed_segment_splits`).
pub fn opposed_segment_splits(support: [Vec2; 2], mate: [Vec2; 2], existing: &[f64], tol: f64) -> Option<([Vec2; 2], [Option<f64>; 2])> {
    let splits = scx_planar::line_split::opposed_segment_splits(support.map(pt), mate.map(pt), existing, tol).ok()??;
    Some((splits.feet.map(v2), splits.cuts))
}

/// How far `p` is from `seg`, exactly, for a line or a circular arc: the foot clamped to a
/// line's ends; on an arc the radial distance where `p` is within its angles, else the
/// distance to the nearer end. `None` for a free-form segment or a point that is no number.
pub fn segment_distance(seg: &Seg2, at: Vec2) -> Option<f64> {
    let s = scx_planar::Segment::from_loose(&loose_seg(seg)?, Resolution::DEFAULT).ok()?;
    s.distance_to(pt(at))
}

/// The points where the lines or circles carrying `a` and `b` cross: none for parallel
/// lines or circles that miss, two for a line through a circle or two circles that meet in
/// two places.
pub fn segment_crossings(a: &Seg2, b: &Seg2) -> Vec<Vec2> {
    let checked = |s: &Seg2| scx_planar::Segment::from_loose(&loose_seg(s)?, Resolution::DEFAULT).ok();
    let (Some(a), Some(b)) = (checked(a), checked(b)) else { return Vec::new() };
    scx_planar::carrier_crossings(&a, &b).unwrap_or_default().into_iter().map(v2).collect()
}

/// The least distance between the closed loops `a` and `b` (in one frame): zero where they
/// cross or touch within `tolerance`. `None` for a loop of other than lines and arcs, an
/// empty or oversized loop, or a `tolerance` that is not positive and finite.
pub fn loop_distance(a: &Loop2, b: &Loop2, tolerance: f64) -> Option<f64> {
    let (a, b) = (checked_segments(a)?, checked_segments(b)?);
    scx_planar::loop_nearest(&a, &b, tolerance).ok()
}

/// Whether the circles `a` and `b` (centre and radius) are one hole: their centres and their
/// radii each less than `tol` apart.
pub fn same_circle(a: (Vec2, f64), b: (Vec2, f64), tol: f64) -> bool {
    let circle = |(c, r): (Vec2, f64)| scx_sheetmetal::Circle { centre: pt(c), radius: r };
    scx_sheetmetal::same_circle(circle(a), circle(b), tol)
}

/// Where a note `height` high stands to name the circle `at` (centre and radius), level with
/// its centre and clear of its rim on the right: its lower left corner.
pub fn note_beside(at: (Vec2, f64), height: f64) -> Vec2 {
    Vec2::new(at.0.x + at.1 + height * 0.5, at.0.y - height * 0.5)
}

/// How far the box from `min` to `max` reaches along `axis` once placed by `placement`.
pub fn extent_along(min: [f64; 3], max: [f64; 3], placement: &Matrix, axis: [f64; 3]) -> Result<f64, AxisRefusal> {
    let placement = map(placement).map_err(|_| AxisRefusal::NotFinite)?;
    math::box_extent_along(p(min), p(max), &placement, v(axis)).map_err(axis_refusal)
}

/// Whether `axis` runs along one of the own axes of a body placed by `placement`.
pub fn along_own_axes(placement: &Matrix, axis: [f64; 3]) -> Result<bool, AxisRefusal> {
    let placement = map(placement).map_err(|_| AxisRefusal::NotFinite)?;
    math::axis_along_own_axes(&placement, v(axis)).map_err(axis_refusal)
}

/// Where a flat face of a body placed by `placement` cuts the unit `axis`, if square to it.
pub fn square_plane_offset(placement: &Matrix, origin: [f64; 3], normal: [f64; 3], axis: [f64; 3]) -> Result<Option<f64>, AxisRefusal> {
    let placement = map(placement).map_err(|_| AxisRefusal::NotFinite)?;
    math::plane_offset_square_to(&placement, p(origin), v(normal), v(axis)).map_err(axis_refusal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_maths_maps_and_undoes() {
        let turn = rotation([1.0, 2.0, 3.0], [0.0, 0.0, 2.0], 0.7).unwrap();
        let back = inverse(&turn).unwrap();
        let both = then(&turn, &back).unwrap();
        let q = apply_point(&both, [4.0, 5.0, 6.0]);
        assert!(q.iter().zip([4.0, 5.0, 6.0]).all(|(a, b)| (a - b).abs() < 1e-12), "{q:?}");
        // The pivot stays put to rounding (scx builds the turn as a matrix, not about the pivot).
        let pivot = apply_point(&turn, [1.0, 2.0, 3.0]);
        assert!(pivot.iter().zip([1.0, 2.0, 3.0]).all(|(a, b)| (a - b).abs() < 1e-12), "{pivot:?}");
        assert!(is_rigid(&turn, 1e-6, 1e-12));
        assert!(!is_rigid(&scaling([0.0; 3], 2.0).unwrap(), 1e-6, 1e-12));
        let d = pivot_displacement(&turn, [1.0, 2.0, 3.0]).unwrap();
        let t = apply_point(&turn, [0.0; 3]);
        assert!((0..3).all(|i| (d[i] - t[i]).abs() < 1e-12), "{d:?} {t:?}");
        assert_eq!(distance_along([0.0; 3], [0.0, 0.0, 2.0], [1.0, 1.0, 3.0]), 6.0);
        assert_eq!(span_along([0.0; 3], [1.0, 2.0, 3.0], [0.0; 3], [0.0, 0.0, 1.0]).unwrap(), [0.0, 3.0]);
        let (c, s, e) = (Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0));
        assert!(counterclockwise_sweep(c, s, e).is_some_and(|a| (a - std::f64::consts::FRAC_PI_2).abs() < 1e-15));
        assert_eq!(counterclockwise_sweep(c, c, e), None);
        assert!(rotation([0.0; 3], [0.0; 3], 1.0).is_err());
        assert!(chord_coordinates(Vec2::new(0.5, 0.0), 1.0, 1.0).is_err());
        let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(2.0, 2.0), Vec2::new(0.0, 2.0)]);
        let area = loop_signed_area(&square).unwrap();
        assert!((area.value - 4.0).abs() <= area.bound + 1e-12);
        assert_eq!(area.sign(), Some(true));
        assert_eq!(loop_holds(&square, Vec2::new(1.0, 1.0)), Some(true));
        assert_eq!(loop_holds(&square, Vec2::new(3.0, 1.0)), Some(false));
        let arc = Seg2::Arc { center: c, radius: 2.0, start: 0.0, sweep: std::f64::consts::PI };
        let mid = segment_point(&arc, 0.5);
        assert!((mid.x).abs() < 1e-12 && (mid.y - 2.0).abs() < 1e-12, "{mid:?}");
        let id = translation([0.0; 3]).unwrap();
        let flat = [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let (lo, hi) = ([0.0; 3], [1.0, 2.0, 3.0]);
        assert_eq!(extent_along(lo, hi, &id, [0.0, 0.0, 1.0]), Ok(3.0));
        assert_eq!(extent_along(lo, hi, &id, [0.0; 3]), Err(AxisRefusal::ZeroAxis));
        assert_eq!(along_own_axes(&flat, [1.0, 0.0, 0.0]), Err(AxisRefusal::FlatMap));
        assert_eq!(extent_along([f64::NAN, 0.0, 0.0], hi, &id, [1.0, 0.0, 0.0]), Err(AxisRefusal::NotFinite));
        assert_eq!(square_plane_offset(&id, [0.0, 0.0, 2.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]), Ok(Some(2.0)));
    }

    /// Along the axes the scale is the diagonal of its factors; along axes turned 45 degrees about Z,
    /// a stretch by 3 along (1, 1) takes (1, 0) to (2, 1) and leaves (1, -1). `fixed` stays.
    #[test]
    fn a_scale_along_turned_directions_stretches_them_only() {
        let fixed = [1.0, 2.0, 3.0];
        let near = |a: [f64; 3], b: [f64; 3]| assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-12), "{a:?} vs {b:?}");
        let plain = scaling_along(fixed, [2.0, 1.0, 0.5], None);
        near(apply_point(&plain, fixed), fixed);
        near(apply_point(&plain, [2.0, 3.0, 5.0]), [3.0, 3.0, 4.0]);
        let turn = rotation([0.0; 3], [0.0, 0.0, 1.0], std::f64::consts::FRAC_PI_4).unwrap();
        let along = scaling_along(fixed, [3.0, 1.0, 1.0], Some(&turn));
        near(apply_point(&along, fixed), fixed);
        near(apply_point(&along, [2.0, 2.0, 3.0]), [3.0, 3.0, 3.0]);
        near(apply_point(&along, [2.0, 1.0, 3.0]), [2.0, 1.0, 3.0]);
    }

    #[test]
    fn segment_crossings_and_loop_distance() {
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let x = segment_crossings(&line((0.0, 0.0), (2.0, 2.0)), &line((0.0, 2.0), (2.0, 0.0)));
        assert!(x.len() == 1 && (x[0].x - 1.0).abs() < 1e-12 && (x[0].y - 1.0).abs() < 1e-12, "{x:?}");
        assert!(segment_crossings(&line((0.0, 0.0), (1.0, 0.0)), &line((0.0, 1.0), (1.0, 1.0))).is_empty());
        let square = |x: f64| Loop2::polygon(&[Vec2::new(x, 0.0), Vec2::new(x + 1.0, 0.0), Vec2::new(x + 1.0, 1.0), Vec2::new(x, 1.0)]);
        let gap = loop_distance(&square(0.0), &square(3.0), 1e-9).unwrap();
        assert!((gap - 2.0).abs() < 1e-9, "{gap}");
        assert_eq!(loop_distance(&square(0.0), &square(3.0), 0.0), None);
    }

    #[test]
    fn unchecked_inverse_and_banded_solve() {
        let m = translation([1.0, 2.0, 3.0]).unwrap();
        assert_eq!(inverse_unchecked(&m).unwrap(), inverse(&m).unwrap());
        let rows = [0.0, 2.0, -1.0, -1.0, 2.0, -1.0, -1.0, 2.0, 0.0];
        let x = solve_banded(3, 1, &rows, &[1.0, 0.0, 1.0], 1e-14).unwrap();
        assert!(x.iter().all(|v| (v - 1.0).abs() < 1e-12), "{x:?}");
        assert_eq!(solve_banded(2, 1, &[0.0, 1.0, 1.0, 1.0, 1.0, 0.0], &[1.0, 1.0], 1e-14), None);
    }
}

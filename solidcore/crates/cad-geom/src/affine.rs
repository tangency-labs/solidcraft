//! Affine maps as the row-vector 4×4 matrix `m[row][col]`: a point `p` maps to
//! `[p.x p.y p.z 1] · m`. Rows 0..3 are the images of the X, Y and Z axes; row 3 is the
//! translation.

use crate::Refused;
use crate::interval::{Interval, norm3_upper, round_up};
use crate::vector;
use cad_values::Vec2;

/// An affine map, `m[row][col]`, in the row-vector convention above.
pub type Matrix = [[f64; 4]; 4];

/// The identity map.
pub const IDENTITY: Matrix = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

fn finite(v: &[f64]) -> bool {
    v.iter().all(|x| x.is_finite())
}

/// The images of the X, Y and Z axes, and the translation.
#[inline]
fn rows(m: &Matrix) -> [[f64; 3]; 4] {
    [
        [m[0][0], m[0][1], m[0][2]],
        [m[1][0], m[1][1], m[1][2]],
        [m[2][0], m[2][1], m[2][2]],
        [m[3][0], m[3][1], m[3][2]],
    ]
}

/// Signed volume scale of the linear part (translation ignored); a reflection reverses its sign.
#[must_use]
#[inline]
pub fn linear_determinant(m: &Matrix) -> f64 {
    let [x, y, z, _] = rows(m);
    vector::triple_product(x, y, z)
}

/// The most the linear part of `m` lengthens any distance, rounded up and never down, for a bound
/// that is a length. Exactly 1 for a map that turns or mirrors the axes onto each other, whose
/// numbers keep every length exactly. A turn by any other angle keeps lengths only to the rounding
/// of its sines and cosines, and a matrix that is a rigid motion only within some tolerance can
/// stretch by as much: each has its own number, just above 1.
///
/// The square of the largest singular value of L is the largest eigenvalue of `LᵀL`, whose entries
/// are the dot products of the images of the axes; no eigenvalue is past the largest absolute row
/// sum. For a uniform scale with any turn or mirror, and for scales along the axes, that sum is
/// the eigenvalue itself; for a shear it is above it.
///
/// Rounding: a dot product of three terms is out by at most about 3 u of the sum of its terms'
/// magnitudes (u = ε/2), and a row's sum of those by 2 u more; such a row is at most
/// ‖L‖₁ ‖L‖∞ ≤ 3 σ². So σ² is out by 15 u, σ by 7.5 u, under 4 ε; `8 ε` also takes in the root, the
/// products after it, and the division of each number by the largest before it, 1 u more.
///
/// That division keeps the squares in range: of the numbers of a scale by 1e-170 they would all be 0,
/// and of one by 1e170 infinite. What is still below the smallest normal number is rounded up by one
/// step. A matrix with a number that is not finite stretches without bound.
#[must_use]
pub fn most_stretch(m: &Matrix) -> f64 {
    let [x, y, z, _] = rows(m);
    let images = [x, y, z];
    if !images.iter().all(|image| finite(image)) {
        return f64::INFINITY;
    }
    let size = images
        .iter()
        .flatten()
        .fold(0.0, |s: f64, c| s.max(c.abs()));
    if size == 0.0 {
        return 0.0;
    }
    let images = images.map(|image| image.map(|c| c / size));
    let largest = images
        .iter()
        .map(|a| {
            images
                .iter()
                .map(|b| vector::dot(*a, *b).abs())
                .sum::<f64>()
        })
        .fold(0.0, f64::max);
    // Products and sums of these numbers are exact, so the sum of 1 is no rounding.
    let whole = images.iter().flatten().all(|c| *c == 0.0 || c.abs() == 1.0);
    if whole && largest == 1.0 && size == 1.0 {
        return 1.0;
    }
    let stretch = largest.sqrt() * (1.0 + 8.0 * f64::EPSILON) * size;
    if stretch < f64::MIN_POSITIVE {
        stretch.next_up()
    } else {
        stretch
    }
}

/// A pure translation by `d`, whatever its numbers.
#[must_use]
#[inline]
pub const fn translation_of(d: [f64; 3]) -> Matrix {
    let mut m = IDENTITY;
    m[3] = [d[0], d[1], d[2], 1.0];
    m
}

/// The map that takes the X, Y and Z axes to `axes`, in that order, and the origin to `origin`,
/// whatever their numbers.
#[must_use]
#[inline]
pub const fn from_axes([x, y, z]: [[f64; 3]; 3], origin: [f64; 3]) -> Matrix {
    [
        [x[0], x[1], x[2], 0.0],
        [y[0], y[1], y[2], 0.0],
        [z[0], z[1], z[2], 0.0],
        [origin[0], origin[1], origin[2], 1.0],
    ]
}

/// The translation by `by`.
///
/// # Errors
/// [`Refused`] for a displacement that is not finite.
pub fn translation(by: [f64; 3]) -> Result<Matrix, Refused> {
    if !finite(&by) {
        return Err(Refused);
    }
    Ok(translation_of(by))
}

/// The translation that brings `from` to `to`.
///
/// # Errors
/// [`Refused`] for a displacement (`to - from`) that is not finite.
pub fn translation_between(from: [f64; 3], to: [f64; 3]) -> Result<Matrix, Refused> {
    let displacement = vector::sub(to, from);
    if !finite(&displacement) {
        return Err(Refused);
    }
    Ok(translation_of(displacement))
}

/// `point` carried by the displacement `by` in the same frame.
#[must_use]
#[inline]
pub fn translated_point(point: [f64; 3], by: [f64; 3]) -> [f64; 3] {
    vector::add(point, by)
}

/// `a · b`: apply `a`, then `b`. Each entry sums `0.0 + a[i][0] b[0][j] + … + a[i][3] b[3][j]`
/// in that order.
#[must_use]
#[inline]
pub fn concat(a: &Matrix, b: &Matrix) -> Matrix {
    let mut r = [[0.0; 4]; 4];
    for (r_row, a_row) in r.iter_mut().zip(a.iter()) {
        for (a_val, b_row) in a_row.iter().zip(b.iter()) {
            for (r_val, b_val) in r_row.iter_mut().zip(b_row.iter()) {
                *r_val += a_val * b_val;
            }
        }
    }
    r
}

/// Apply `first`, then `second`, as one map.
///
/// # Errors
/// [`Refused`] when either map, or the map they make, has a number that is not finite.
pub fn then(first: &Matrix, second: &Matrix) -> Result<Matrix, Refused> {
    if !finite(first.as_flattened()) || !finite(second.as_flattened()) {
        return Err(Refused);
    }
    let both = concat(first, second);
    if !finite(both.as_flattened()) {
        return Err(Refused);
    }
    Ok(both)
}

/// Place both frames relative to the first translation and bound the distance
/// lost to rounding the second translation.
///
/// # Errors
/// [`Refused`] when either frame is non-affine or the result has no finite bound.
pub fn recenter_pair(a: &Matrix, b: &Matrix) -> Result<([Matrix; 2], f64), Refused> {
    let affine_column = |m: &Matrix| [m[0][3], m[1][3], m[2][3], m[3][3]] == [0.0, 0.0, 0.0, 1.0];
    if !affine_column(a) || !affine_column(b) {
        return Err(Refused);
    }
    let [x, y, z, _] = a[3];
    let local = translation_between([x, y, z], [0.0; 3])?;
    let a_local = then(a, &local)?;
    let b_local = then(b, &local)?;
    let coordinate_error = |first: f64, second: f64, rounded: f64| {
        if first == second || first == 0.0 || second == 0.0 {
            return 0.0;
        }
        let exact = Interval::point(second).sub(Interval::point(first));
        round_up((rounded - exact.lo).max(exact.hi - rounded))
    };
    let [bx, by, bz, _] = b[3];
    let [lx, ly, lz, _] = b_local[3];
    let error = norm3_upper([
        coordinate_error(x, bx, lx),
        coordinate_error(y, by, ly),
        coordinate_error(z, bz, lz),
    ]);
    if !error.is_finite() {
        return Err(Refused);
    }
    Ok(([a_local, b_local], error))
}

/// `p` under `m`: `t + x a + y b + z c` per coordinate, summed in that order (`a`, `b`, `c` the
/// axes' images, `t` the translation).
#[must_use]
#[inline]
pub fn apply_point(m: &Matrix, p: [f64; 3]) -> [f64; 3] {
    let [tx, ty, tz, td] = rows(m);
    [
        td[0] + p[0] * tx[0] + p[1] * ty[0] + p[2] * tz[0],
        td[1] + p[0] * tx[1] + p[1] * ty[1] + p[2] * tz[1],
        td[2] + p[0] * tx[2] + p[1] * ty[2] + p[2] * tz[2],
    ]
}

/// How far `point` lies along `direction` from `origin` ([`vector::distance_along`]).
#[must_use]
#[inline]
pub fn distance_along(origin: [f64; 3], direction: [f64; 3], point: [f64; 3]) -> f64 {
    vector::distance_along(point, origin, direction)
}

/// A chord of the line through `on` along `axis` that spans the projection of the box onto
/// that line, with its midpoint nearest the box's centre.
#[must_use]
pub fn line_covering_box(
    on: [f64; 3],
    axis: [f64; 3],
    low: [f64; 3],
    high: [f64; 3],
) -> Option<[[f64; 3]; 3]> {
    let axis = directed_unit(axis)?;
    let size = vector::sub(high, low);
    let reach = vector::length(size);
    let center = vector::add(low, vector::scaled(size, 0.5));
    let middle = vector::add(on, vector::scaled(axis, distance_along(on, axis, center)));
    let offset = vector::scaled(axis, reach);
    let start = vector::sub(middle, offset);
    let end = vector::add(middle, offset);
    (reach > 0.0 && finite3(start) && finite3(end) && start != end).then_some([start, middle, end])
}

/// Whether `to` places a body as `from` does but for a turn about the line through `on` along
/// `dir` (any length), both in the body's own frame: two points of that line `reach` apart stay
/// within `tol` of where `from` put them, and a point `reach` off it stays as far from each of
/// them, within `tol`. A body that is a whole solid of revolution about that line fills the same
/// space under both. `false` for a `dir` of no length or a number that is not finite.
#[must_use]
pub fn turned_about_axis(
    from: &Matrix,
    to: &Matrix,
    on: [f64; 3],
    dir: [f64; 3],
    reach: f64,
    tol: f64,
) -> bool {
    let Ok([along, side, _]) = vector::unit_ortho_vectors(dir, None) else {
        return false;
    };
    let apart = |a: [f64; 3], b: [f64; 3]| vector::length(vector::sub(a, b));
    let (p, q) = (on, vector::add(on, vector::scaled(along, reach)));
    let off = vector::add(on, vector::scaled(side, reach));
    let still = |v: [f64; 3]| apart(apply_point(from, v), apply_point(to, v)) <= tol;
    let (pf, qf) = (apply_point(from, p), apply_point(from, q));
    let (off_from, off_to) = (apply_point(from, off), apply_point(to, off));
    still(p)
        && still(q)
        && (apart(off_from, pf) - apart(off_to, pf)).abs() <= tol
        && (apart(off_from, qf) - apart(off_to, qf)).abs() <= tol
}

/// Whether every coordinate is finite.
fn finite3(v: [f64; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

/// The unit direction of `axis`, with its sense, however long or short it is; `None` for a zero
/// or non-finite axis.
#[must_use]
pub fn directed_unit(axis: [f64; 3]) -> Option<[f64; 3]> {
    vector::length_and_unit(axis).map(|(_, v)| v)
}

/// The cosine of the angle between directions `a` and `b` ([`vector::direction_cosine`]), each
/// longer than 1e-9.
#[must_use]
pub fn direction_cosine(a: [f64; 3], b: [f64; 3]) -> Option<f64> {
    vector::direction_cosine(a, b, 1e-9)
}

/// The unit meridian generator of a cone with `axis` and `half_angle` on the side `way` (when
/// `way` is square to `axis` within `square_tol`), together with the unit normal to the plane of
/// that meridian and the axis (`meridian × axis`). `None` when the cone angle is outside
/// `(1e-9, π/2 - 1e-9)`, either vector is zero/non-finite, or `way` is not square to `axis`.
#[must_use]
pub fn cone_meridian(
    axis: [f64; 3],
    half_angle: f64,
    way: [f64; 3],
    square_tol: f64,
) -> Option<([f64; 3], [f64; 3])> {
    if !(half_angle.is_finite()
        && half_angle > 1e-9
        && half_angle < std::f64::consts::FRAC_PI_2 - 1e-9
        && square_tol.is_finite()
        && square_tol >= 0.0)
    {
        return None;
    }
    let axis = directed_unit(axis)?;
    let way = directed_unit(way)?;
    if vector::dot(axis, way).abs() > square_tol {
        return None;
    }
    let (sin, cos) = crate::det::sin_cos(half_angle);
    let meridian = vector::add(vector::scaled(axis, cos), vector::scaled(way, sin));
    let normal = directed_unit(vector::cross(meridian, axis))?;
    Some((meridian, normal))
}

/// An upper bound on the distance from `origin` to every point in the axis-aligned box `[min, max]`:
/// distance from `origin` to the box centre plus half the box diagonal. `None` if non-finite or
/// non-positive.
#[must_use]
pub fn bounds_reach(origin: [f64; 3], min: [f64; 3], max: [f64; 3]) -> Option<f64> {
    if !(finite3(origin) && finite3(min) && finite3(max)) {
        return None;
    }
    let size = vector::sub(max, min);
    let center = vector::add(min, vector::scaled(size, 0.5));
    let reach = vector::length(vector::sub(origin, center)) + vector::length(size) * 0.5;
    (reach.is_finite() && reach > 0.0).then_some(reach)
}

/// Lines within this angle (radians) of each other, either way along, are one direction: a
/// hundredth of a degree. An app comparing edges that run parallel passes it to
/// [`directions_parallel`].
pub const PARALLEL_ANGLE: f64 = 0.01 * std::f64::consts::PI / 180.0;

/// How far (mm) a point may lie from a body of size `size` (mm) and still be on it: a billionth of
/// that size, but at least a millionth of a millimetre. An app that asks what is at a point it has
/// from the body itself, such as a corner or an edge's end, takes this as the distance to accept.
#[must_use]
pub fn on_body_tolerance(size: f64) -> f64 {
    (size * 1e-9).max(1e-6)
}

/// Whether the directions `a` and `b` run parallel, either way along, within `angle` radians: the
/// cosine of the angle between them ([`direction_cosine`]) against the cosine of `angle`. A
/// direction of no length, or one with numbers that are not finite, is parallel to nothing.
#[must_use]
pub fn directions_parallel(a: [f64; 3], b: [f64; 3], angle: f64) -> bool {
    direction_cosine(a, b).is_some_and(|c| c.abs() >= crate::det::cos(angle))
}

/// The angle in degrees, from 0 to 90, between two lines along `a` and `b`, whichever way along each
/// is given, and so between two planes by their normals: the arctangent of the sine over the
/// cosine, exact for tiny angles. `None` for a direction of no length or with numbers that are not
/// finite.
#[must_use]
pub fn lines_angle_deg(a: [f64; 3], b: [f64; 3]) -> Option<f64> {
    let (sine, cosine) = lines_sine_cosine(a, b)?;
    Some(crate::det::atan2(sine, cosine).to_degrees())
}

/// The angle in degrees, from 0 to 90, between a line along `line` and a plane with normal `normal`:
/// 0 for a line in the plane, 90 for one square to it. As [`lines_angle_deg`] otherwise.
#[must_use]
pub fn line_plane_angle_deg(line: [f64; 3], normal: [f64; 3]) -> Option<f64> {
    let (sine, cosine) = lines_sine_cosine(line, normal)?;
    Some(crate::det::atan2(cosine, sine).to_degrees())
}

/// The sine and the cosine of the angle from 0 to 90 degrees between lines along `a` and `b`.
fn lines_sine_cosine(a: [f64; 3], b: [f64; 3]) -> Option<(f64, f64)> {
    let (a, b) = (directed_unit(a)?, directed_unit(b)?);
    Some((vector::length(vector::cross(a, b)), vector::dot(a, b).abs()))
}

/// The map with axes' images `x`, `y`, `z` that keeps `fixed` where it is.
#[must_use]
pub fn about(fixed: [f64; 3], x: [f64; 3], y: [f64; 3], z: [f64; 3]) -> Matrix {
    let image = vector::add(
        vector::add(vector::scaled(x, fixed[0]), vector::scaled(y, fixed[1])),
        vector::scaled(z, fixed[2]),
    );
    let t = vector::sub(fixed, image);
    [
        [x[0], x[1], x[2], 0.0],
        [y[0], y[1], y[2], 0.0],
        [z[0], z[1], z[2], 0.0],
        [t[0], t[1], t[2], 1.0],
    ]
}

/// The scale by `factors` along X, Y and Z, or along the images of X, Y and Z under the rotation
/// `turn`, that keeps `fixed` where it is. Along a direction `t` by the factor `k` it adds
/// `(k - 1) t tᵀ` to the identity, so a direction with the factor 1 stays exactly as it was.
#[must_use]
pub fn scaling(fixed: [f64; 3], factors: [f64; 3], turn: Option<&Matrix>) -> Matrix {
    let [kx, ky, kz] = factors;
    let Some(turn) = turn else {
        return [
            [kx, 0.0, 0.0, 0.0],
            [0.0, ky, 0.0, 0.0],
            [0.0, 0.0, kz, 0.0],
            [
                fixed[0] * (1.0 - kx),
                fixed[1] * (1.0 - ky),
                fixed[2] * (1.0 - kz),
                1.0,
            ],
        ];
    };
    let [x, y, z, _] = rows(turn);
    let mut out = IDENTITY;
    for (t, k) in [(x, kx), (y, ky), (z, kz)] {
        let shares = [t[0], t[1], t[2], -vector::dot(t, fixed)];
        for (row, share) in out.iter_mut().zip(shares) {
            row[0] += share * t[0] * (k - 1.0);
            row[1] += share * t[1] * (k - 1.0);
            row[2] += share * t[2] * (k - 1.0);
        }
    }
    out
}

/// Why [`rotation`] refuses a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnRefused {
    /// The point, the axis or the angle has a number that is not finite.
    NotFinite,
    /// The axis's squared length is below [`vector::EFF_ZERO_SQ`].
    NoAxis,
}

/// The turn by `angle` radians, right-handed about `axis` (any length, made unit here), about the
/// line through `point` along it: Rodrigues' formula, `R = c I + s [k]x + (1 - c) k kᵀ` with `k`
/// the unit axis, transposed for the row-vector convention.
///
/// # Errors
/// [`TurnRefused`]: numbers that are not finite, or an axis of no length.
pub fn rotation(point: [f64; 3], axis: [f64; 3], angle: f64) -> Result<Matrix, TurnRefused> {
    if !(finite3(point) && finite3(axis) && angle.is_finite()) {
        return Err(TurnRefused::NotFinite);
    }
    let [x, y, z] = vector::unit(axis).ok_or(TurnRefused::NoAxis)?;
    let (s, c) = crate::det::sin_cos(angle);
    let v = 1.0 - c;
    Ok(about(
        point,
        [c + x * x * v, x * y * v + z * s, x * z * v - y * s],
        [x * y * v - z * s, c + y * y * v, y * z * v + x * s],
        [x * z * v + y * s, y * z * v - x * s, c + z * z * v],
    ))
}

/// What [`frame_axes`] refuses: taking the unit `v`'s part along the unit `d` out leaves a
/// remainder of length `sin` of the angle between them, but for rounding; a remainder this short
/// is `v` along `d`.
pub const FRAME_LEAN: f64 = 16.0 * f64::EPSILON;

/// The plane's x and y axes for the direction `d` square to it and `v` in it: `y` is `v` made
/// square to `d`, `x = y × d`, then `d × x`, all unit. `None` for numbers that are not finite, a
/// direction of no length, or `v` along `d`.
#[must_use]
pub fn frame_axes(d: [f64; 3], v: [f64; 3]) -> Option<[[f64; 3]; 2]> {
    if !(finite3(d) && finite3(v)) {
        return None;
    }
    let (_, d) = vector::length_and_unit(d)?;
    let (_, v) = vector::length_and_unit(v)?;
    let (square, y) =
        vector::length_and_unit(vector::sub(v, vector::scaled(d, vector::dot(v, d))))?;
    if square <= FRAME_LEAN {
        return None;
    }
    let (_, x) = vector::length_and_unit(vector::cross(y, d))?;
    Some([x, vector::cross(d, x)])
}

/// The corners of a parallelogram on a plane (a picture pinned to points of a sketch): its bottom
/// edge from `bl` to `br`; its top-left corner `top_left` when it may stretch, else `aspect`
/// (height over width) times the bottom edge's length from `bl`, square to the edge and on its
/// left looking down the unit `normal`. Bottom-left, bottom-right, top-right, top-left; `None`
/// when they give no area (an edge not finite or under a nanometre, or the edges within a
/// microradian of one line).
#[must_use]
pub fn rect_of_aspect(
    bl: [f64; 3],
    br: [f64; 3],
    top_left: Option<[f64; 3]>,
    normal: [f64; 3],
    aspect: f64,
) -> Option<[[f64; 3]; 4]> {
    let along = vector::sub(br, bl);
    let up = match top_left {
        Some(tl) => vector::sub(tl, bl),
        None => vector::scaled(vector::cross(normal, along), aspect),
    };
    let (width, height) = (vector::length(along), vector::length(up));
    let ok = width > 1e-9
        && height > 1e-9
        && width.is_finite()
        && height.is_finite()
        && vector::length(vector::cross(along, up)) > 1e-6 * width * height;
    if !ok {
        return None;
    }
    Some([bl, br, vector::add(br, up), vector::add(bl, up)])
}

/// How a rectangle `aspect` times as high as wide fits a frame pinned at `bl`, `br` and `tl`: its
/// width, and whether `tl` lies off the rectangle's own top-left corner by more than a millionth
/// of (1 + its larger side). `None` when the frame gives no area ([`rect_of_aspect`]).
#[must_use]
pub fn fit_aspect(bl: [f64; 3], br: [f64; 3], tl: [f64; 3], aspect: f64) -> Option<(f64, bool)> {
    let (along, up) = (vector::sub(br, bl), vector::sub(tl, bl));
    let normal = vector::unit(vector::cross(along, up))?;
    rect_of_aspect(bl, br, Some(tl), normal, aspect)?;
    let width = vector::length(along);
    let height = width * aspect;
    let own = vector::add(bl, vector::scaled(vector::cross(normal, along), aspect));
    let stretched = vector::length(vector::sub(tl, own)) > 1e-6 * (1.0 + width.max(height));
    Some((width, stretched))
}

/// A quad's unit normal, and its corners moved along and against it ([`offset_quad`]).
pub type OffsetQuad = ([f64; 3], [[f64; 3]; 4], [[f64; 3]; 4]);

/// A quad lifted off its own plane on both sides (a decal drawn just off its face): `corners`
/// bottom-left, bottom-right, top-right, top-left. Its unit normal (bottom edge × left edge), the
/// corners moved `lift` along it and `lift` against it; `None` for numbers that are not finite or
/// edges that give no normal.
#[must_use]
pub fn offset_quad(corners: [[f64; 3]; 4], lift: f64) -> Option<OffsetQuad> {
    if !(corners.iter().all(|p| finite3(*p)) && lift.is_finite()) {
        return None;
    }
    let [bl, br, _, tl] = corners;
    let normal = vector::unit(vector::cross(vector::sub(br, bl), vector::sub(tl, bl)))?;
    let off = vector::scaled(normal, lift);
    Some((
        normal,
        corners.map(|p| vector::add(p, off)),
        corners.map(|p| vector::sub(p, off)),
    ))
}

/// `corner + s u + t v`: a point of the parallelogram on `u` and `v` at texture coordinates.
#[must_use]
pub fn parallelogram_point(corner: [f64; 3], u: [f64; 3], v: [f64; 3], s: f64, t: f64) -> [f64; 3] {
    vector::add(
        vector::add(corner, vector::scaled(u, s)),
        vector::scaled(v, t),
    )
}

/// The sine of the angle to a plane's normal below which [`plane_onto_line`] takes a line as
/// square to the plane.
pub const PLANE_ONTO_LINE_SQUARE_SIN: f64 = 1e-6;

/// The plane through `origin` with unit square axes `x`, `y`, brought onto the line through `at`
/// along the unit `dir`: tilted by the least turn that makes it parallel to the line, then moved
/// along its normal to hold it. The new origin and axes; `None` for numbers that are not finite or
/// a line within [`PLANE_ONTO_LINE_SQUARE_SIN`] of the normal.
#[must_use]
pub fn plane_onto_line(
    origin: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
    at: [f64; 3],
    dir: [f64; 3],
) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    if ![origin, x, y, at, dir].into_iter().all(finite3) {
        return None;
    }
    let n = vector::cross(x, y);
    let along = vector::sub(n, vector::scaled(dir, vector::dot(dir, n)));
    if vector::length(along) <= PLANE_ONTO_LINE_SQUARE_SIN {
        return None;
    }
    let to = vector::unit(along)?;
    let k = vector::cross(n, to);
    let (sin, cos) = (vector::length(k), vector::dot(n, to));
    let (x, y) = match vector::unit(k) {
        Some(k) if sin > 1e-12 => {
            let tilt = |v: [f64; 3]| {
                vector::add(
                    vector::add(
                        vector::scaled(v, cos),
                        vector::scaled(vector::cross(k, v), sin),
                    ),
                    vector::scaled(k, vector::dot(k, v) * (1.0 - cos)),
                )
            };
            (tilt(x), tilt(y))
        }
        _ => (x, y),
    };
    Some((
        vector::sub(
            origin,
            vector::scaled(to, vector::dot(to, vector::sub(origin, at))),
        ),
        x,
        y,
    ))
}

/// `direction` with the sense that makes its largest coordinate (the first within a billionth of
/// the largest) positive: one sign for an axis however it was drawn.
#[must_use]
pub fn canonical_axis_direction(direction: [f64; 3]) -> [f64; 3] {
    let largest = direction
        .iter()
        .fold(0.0_f64, |size, coordinate| size.max(coordinate.abs()));
    match direction
        .iter()
        .find(|coordinate| coordinate.abs() >= largest * (1.0 - 1e-9))
    {
        Some(coordinate) if *coordinate < 0.0 => [-direction[0], -direction[1], -direction[2]],
        _ => direction,
    }
}

/// `direction` made unit and given its canonical sense ([`canonical_axis_direction`]); `None` for
/// a length not above `min_length` or not finite.
#[must_use]
pub fn unit_axis_direction(direction: [f64; 3], min_length: f64) -> Option<[f64; 3]> {
    let length = vector::length(direction);
    (length > min_length && length.is_finite()).then(|| {
        canonical_axis_direction([
            direction[0] / length,
            direction[1] / length,
            direction[2] / length,
        ])
    })
}

/// A plane's axes `x` and `y` with the coordinates smaller than `noise` dropped, each unit again:
/// a flat face's plane tilted only by rounding made exactly square to the world axes it lies
/// along. `None` for axes not finite, of no length or parallel once cleaned, or a bad `noise`.
#[must_use]
pub fn axis_squared_axes(x: [f64; 3], y: [f64; 3], noise: f64) -> Option<[[f64; 3]; 2]> {
    if !(finite3(x) && finite3(y) && noise.is_finite() && noise >= 0.0) {
        return None;
    }
    let clean = |v: [f64; 3]| {
        let c = |a: f64| if a.abs() < noise { 0.0 } else { a };
        vector::unit([c(v[0]), c(v[1]), c(v[2])])
    };
    let (x, y) = (clean(x)?, clean(y)?);
    vector::unit(vector::cross(x, y))?;
    Some([x, y])
}

/// The point the plane similarity `q -> (c·q.x - s·q.y, s·q.x + c·q.y) + shift` takes to `p`: moved
/// back, turned back and scaled back. `c` and `s` are the cosine and sine of its turn, each times its
/// scale, so `c² + s²` is the scale squared. Not finite when that is 0 or a number is not finite.
#[must_use]
pub fn similarity_preimage(c: f64, s: f64, shift: Vec2, p: Vec2) -> Vec2 {
    let (x, y) = (p.x - shift.x, p.y - shift.y);
    let inverse_scale2 = 1.0 / (c * c + s * s);
    Vec2::new(
        (c * x + s * y) * inverse_scale2,
        (c * y - s * x) * inverse_scale2,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (1, 0, 0) and (cos 30°, sin 30°, 0) are 30° apart, also with either turned round or longer. A
    /// line along the one is 60° from the plane whose normal is the other. A millionth of a degree
    /// from the X axis reads a millionth of a degree, where an arc cosine would lose it.
    #[test]
    fn lines_and_planes_are_at_an_angle_of_0_to_90_degrees_whichever_way_they_are_given() {
        let near =
            |angle: Option<f64>, wanted: f64| angle.is_some_and(|a| (a - wanted).abs() < 1e-12);
        let at = |deg: f64| {
            [
                crate::det::cos(deg.to_radians()),
                crate::det::sin(deg.to_radians()),
                0.0,
            ]
        };
        for b in [at(30.0), at(210.0), at(30.0).map(|v| v * 1e3)] {
            assert!(near(lines_angle_deg([1.0, 0.0, 0.0], b), 30.0), "{b:?}");
            assert!(
                near(line_plane_angle_deg([-1.0, 0.0, 0.0], b), 60.0),
                "{b:?}"
            );
        }
        assert!(near(
            lines_angle_deg([1.0, 0.0, 0.0], [0.0, 0.0, -2.0]),
            90.0
        ));
        assert!(near(
            line_plane_angle_deg([1.0, 0.0, 0.0], [0.0, 0.0, -2.0]),
            0.0
        ));
        let tiny = lines_angle_deg([1.0, 0.0, 0.0], at(1e-6)).unwrap();
        assert!((tiny - 1e-6).abs() < 1e-15, "{tiny}");
        assert_eq!(lines_angle_deg([0.0; 3], [1.0, 0.0, 0.0]), None);
        assert_eq!(
            line_plane_angle_deg([1.0, 0.0, 0.0], [f64::NAN, 0.0, 0.0]),
            None
        );
    }

    /// A billionth of 1000 mm is the least distance, a millionth of a millimetre: up to that size it
    /// stays there, also for a body with no size to tell, and above it grows with the body.
    #[test]
    fn a_point_is_on_a_body_within_a_billionth_of_its_size() {
        for size in [0.0, 90.0, 1e3, f64::NAN] {
            assert!((on_body_tolerance(size) - 1e-6).abs() < 1e-18, "{size}");
        }
        assert!((on_body_tolerance(5e3) - 5e-6).abs() < 1e-18);
    }

    /// A quarter turn about Z sends X to Y, so the factor 2 of X acts along Y: (1, 3, 5) about
    /// (1, 1, 0) goes to (1, 1 + 2·2, 5). Turned by a, the direction u = (cos a, sin a, 0) is
    /// doubled and the one square to it stays.
    #[test]
    fn a_turned_scale_acts_along_the_turned_axes_and_keeps_its_point() {
        let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(p, q)| (p - q).abs() < 1e-12);
        let fixed = [1.0, 1.0, 0.0];
        let quarter = rotation([0.0; 3], [0.0, 0.0, 1.0], std::f64::consts::FRAC_PI_2).unwrap();
        let m = scaling(fixed, [2.0, 1.0, 1.0], Some(&quarter));
        assert!(near(apply_point(&m, [1.0, 3.0, 5.0]), [1.0, 5.0, 5.0]));
        let m = scaling(fixed, [2.0, 1.0, 1.0], None);
        assert!(near(apply_point(&m, [3.0, 3.0, 5.0]), [5.0, 3.0, 5.0]));

        let angle = std::f64::consts::FRAC_PI_6;
        let turn = rotation([0.0; 3], [0.0, 0.0, 1.0], angle).unwrap();
        let (s, c) = crate::det::sin_cos(angle);
        let m = scaling(fixed, [2.0, 1.0, 1.0], Some(&turn));
        assert!(near(apply_point(&m, fixed), fixed));
        assert!(near(
            apply_point(&m, [1.0 + c, 1.0 + s, 0.0]),
            [1.0 + 2.0 * c, 1.0 + 2.0 * s, 0.0]
        ));
        assert!(near(
            apply_point(&m, [1.0 - s, 1.0 + c, 4.0]),
            [1.0 - s, 1.0 + c, 4.0]
        ));
        assert!((linear_determinant(&m) - 2.0).abs() < 1e-12);
    }

    // The angle matches may miss by in these tests: 0.001 mm over 100 mm.
    const LEAN: f64 = 1e-5;

    /// Imported faces are square or parallel only to the digits their file has. That noise turns
    /// no part and refuses no match (review of #37748).
    #[test]
    fn rigid_matches_take_a_noisy_direction_for_the_one_it_is_meant_as() {
        use crate::rigid_match::{Reference::*, fit};
        let (origin, z) = ([0.; 3], [0., 0., 1.]);
        let near = |p: Matrix, from, to| {
            let off = vector::length(vector::sub(apply_point(&p, from), to));
            assert!(off < 1e-4, "{off}");
        };
        let axis = (Line(origin, z), Line([30., 0., 0.], z));
        for lean in [0., 5e-10, 2e-9, 1e-8, 1e-7, 1e-6] {
            let (a, b) = ([lean, 0., 1.], [0., lean, 1.]);
            for (from, to) in [(a, z), (z, b), (a, b)] {
                let seat = (Plane(origin, from), Plane([30., 0., 6.], to));
                let p = fit(&[axis, seat], 1e-7, LEAN).expect("a hair off square still seats");
                assert_eq!((p.slides, p.turns), (0, 1), "{lean}");
                near(p.matrix, [10., 0., 0.], [40., 0., 6.]);
                // Two bores with such axes still fix the turn between them, and leave the slide.
                let second = (Line([17., 0., 5.], from), Line([30., 17., 5.], to));
                let p = fit(&[axis, second], 1e-7, LEAN).expect("two bores fit");
                assert_eq!((p.slides, p.turns), (1, 0), "{lean}");
                near(p.matrix, [17., 0., 0.], [30., 17., 0.]);
            }
        }
        // A lean that is no noise is still a conflict, and a clear one still sets the turn.
        let seat = |from, to| [axis, (Plane(origin, from), Plane([30., 0., 6.], to))];
        assert!(fit(&seat([1e-4, 0., 1.], z), 1e-7, LEAN).is_none());
        let p = fit(&seat([0.1, 0., 1.], [0., 0.1, 1.]), 1e-7, LEAN).unwrap();
        assert_eq!(p.turns, 0);
        near(p.matrix, [10., 0., 0.], [30., 10., 6.]);
    }

    /// Unit directions a tiny angle `t` apart have a cross product of length `t`, which is too
    /// short for `rotation` to take as an axis (review of #37748). The turn by `t` that carries
    /// (t, 0, 1) to Z runs from Z towards -X, so X rises by `t`: the point 1000 along it ends
    /// 1000 t above the seat. The turn back lowers it by as much. Onto -Z it is the turn by
    /// pi - t about +Y, which takes X to -X and lowers it by `t`.
    #[test]
    fn rigid_matches_turn_by_a_lean_far_below_the_shortest_axis() {
        use crate::rigid_match::{Reference::Plane, fit};
        let (origin, up, down) = ([0.; 3], [0., 0., 1.], [0., 0., -1.]);
        for t in [1e-14, 1e-13, 9e-13] {
            let lean = [t, 0., 1.];
            for (from, to, x, rise) in [
                (lean, up, 1000., 1000. * t),
                (up, lean, 1000., -1000. * t),
                (lean, down, -1000., -1000. * t),
            ] {
                let seat = (Plane(origin, from), Plane([0., 0., 6.], to));
                let p = fit(&[seat], 1e-7, LEAN).expect("a tiny lean still seats");
                assert_eq!((p.slides, p.turns), (2, 1), "{from:?} to {to:?}");
                let end = apply_point(&p.matrix, [1000., 0., 0.]);
                assert!((end[0] - x).abs() < 1e-9 && end[1].abs() < 1e-9, "{end:?}");
                assert!((end[2] - 6. - rise).abs() < 2e-12, "{end:?}, not {rise} up");
            }
        }
    }

    #[test]
    fn rigid_matches_retain_axis_roll_and_height_and_refuse_incompatible_pairs() {
        use crate::rigid_match::{Reference::*, fit};
        let (x, y, z) = ([1., 0., 0.], [0., 1., 0.], [0., 0., 1.]);
        let origin = [0.; 3];
        let axis = (Line(origin, z), Line([30., 0., 6.], z));
        let flat = (Plane(x, x), Plane([30., 1., 0.], y));
        let seat = (Plane(origin, z), Plane([0., 0., 6.], z));
        let p = fit(&[axis], 1e-7, LEAN).unwrap();
        assert_eq!((p.slides, p.turns), (1, 1));
        assert_eq!(apply_point(&p.matrix, origin), [30., 0., 0.]);
        let p = fit(&[axis, flat, seat], 1e-7, LEAN).unwrap();
        assert_eq!((p.slides, p.turns), (0, 0));
        assert_eq!(apply_point(&p.matrix, x), [30., 1., 6.]);
        let wrong = (Point(origin), Point([40., 0., 6.]));
        assert!(fit(&[axis, flat, seat, wrong], 1e-7, LEAN).is_none());
        assert!(fit(&[seat, axis, flat, seat], 1e-7, LEAN).is_some());
        assert!(fit(&[axis, (seat.0, seat.1.reversed())], 1e-7, LEAN).is_none());
        assert!(fit(&[(Point(origin), Line(x, z))], 1e-7, LEAN).is_none());
        assert!(fit(&[(Point(origin), Point([f64::NAN; 3]))], 1e-7, LEAN).is_none());
        assert!(fit(&[(Line(x, origin), Line(y, z))], 1e-7, LEAN).is_none());
    }

    #[test]
    fn rigid_matches_use_the_long_baseline_in_every_pick_order() {
        use crate::rigid_match::{Reference::Point, fit};
        let turn = rotation([0.; 3], [0., 0., 1.], 0.2).unwrap();
        let m = then(&turn, &translation_of([30.; 3])).unwrap();
        let points = [[0.; 3], [5e-7, 0., 0.], [0., 200., 0.]];
        let [a, b, c] = points.map(|p| (Point(p), Point(apply_point(&m, p))));
        for order in [
            [a, b, c],
            [a, c, b],
            [b, a, c],
            [b, c, a],
            [c, a, b],
            [c, b, a],
        ] {
            let pose = fit(&order, 1e-7, LEAN).expect("all orders of the same three points fit");
            assert_eq!(pose.turns, 0);
            for p in points {
                assert!(
                    vector::length(vector::sub(
                        apply_point(&pose.matrix, p),
                        apply_point(&m, p)
                    )) <= 1e-7
                );
            }
        }
    }

    /// Normals a hair apart are one direction (review of #37748). Planes 1e-10 rad and 1e-6 mm
    /// apart do meet, 1e-6 / 1e-10 = 10 000 mm away, but the part does not slide there: the second
    /// pair fits where the first one put the part and takes no slide, or it is a conflict.
    #[test]
    fn rigid_matches_distinguish_tilted_planes_from_parallel_planes() {
        use crate::rigid_match::{Reference::Plane, fit};
        let (o, z) = ([0.; 3], [0., 0., 1.]);
        let base = (Plane(o, z), Plane(o, z));
        // The part's face through `from` onto the face through `to`, both with the normal (t, 0, 1).
        let fitted = |t: f64, from, to| {
            let n = [t, 0., 1.];
            fit(&[base, (Plane(from, n), Plane(to, n))], 1e-7, LEAN)
        };
        for t in [0., 1e-10, 1e-8, 1e-6] {
            // Picks 50 mm apart along X are 50 t apart square to the planes. A lean of t explains
            // up to 2 t (50 + 50) = 200 t: over the distance of the pick from the first one, and
            // over the distance from it to its target.
            let p = fitted(t, [50., 0., 0.], o).expect("the pair fits where the part is");
            assert_eq!((p.slides, p.turns), (2, 1), "{t}");
            assert_eq!(apply_point(&p.matrix, o), o, "{t}");
            // A real gap stays a conflict: 1e-6 mm at one place, and 0.001 mm between picks 100 mm
            // apart, where the lean explains 2 t (100 + 100) = 400 t, at most 0.0004 mm.
            assert!(fitted(t, o, [0., 0., 1e-6]).is_none(), "{t}");
            assert!(fitted(t, o, [100., 0., 1e-3]).is_none(), "{t}");
        }
        // 0.01 rad is no noise. The target plane 0.01 x + z = 1 meets z = 0 at x = 100, so the
        // part slides 100 mm along X and keeps the slide along Y alone. Two directions fix the turn.
        let p = fitted(0.01, o, [0., 0., 1.]).expect("sliding along X satisfies both planes");
        assert_eq!((p.slides, p.turns), (1, 0));
        let end = apply_point(&p.matrix, o);
        assert!(
            vector::length(vector::sub(end, [100., 0., 0.])) < 1e-9,
            "{end:?}"
        );
    }

    /// A third direction that follows from two earlier ones but for noise fixes no slide either
    /// (review of #37748). All three do meet, with 1e-10 rad and 1e-6 mm as far as 10 000 mm away.
    /// The part stays: the third pair fits there, or it is a conflict.
    #[test]
    fn rigid_matches_do_not_slide_by_the_noise_in_a_third_direction() {
        use crate::rigid_match::{Reference::*, fit};
        let (o, x, z) = ([0.; 3], [1., 0., 0.], [0., 0., 1.]);
        let flat = |n| (Plane(o, n), Plane(o, n));
        let half = 0.75_f64.sqrt();
        for t in [0., 1e-10, 1e-8, 1e-6] {
            // The two first pairs, the third at a point, how far apart its picks are along the
            // direction that stays free, and a gap.
            let cases = [
                // A second side, and an axis along the edge of the seat and the side.
                (
                    [flat(z), flat(x)],
                    Plane(o, [1., t, 0.]),
                    [0., 50., 0.],
                    [1e-6, 0., 0.],
                ),
                (
                    [flat(z), flat(x)],
                    Line(o, [t, 1., 0.]),
                    [0., 50., 0.],
                    [1e-6, 0., 0.],
                ),
                // Three sides of a hexagon: the third normal is the second less the first.
                (
                    [flat(x), flat([0.5, half, 0.])],
                    Plane(o, [-0.5, half, t]),
                    [0., 0., 50.],
                    [-1e-6, 0., 0.],
                ),
                // An axis in a seat (matched twice) whose normal is 0.01 rad off one of the two
                // normals square to the axis. Only 0.01 of that one is left, with t of noise in it.
                (
                    [flat([0., 1., 0.01]), flat([0., 1., 0.01])],
                    Line(o, [1., t, 0.]),
                    [50., 0., 0.],
                    [0., 1e-6, 0.],
                ),
            ];
            for (i, ([a, b], third, apart, gap)) in cases.into_iter().enumerate() {
                let at = |p| match third {
                    Point(_) => Point(p),
                    Line(_, d) => Line(p, d),
                    Plane(_, n) => Plane(p, n),
                };
                // The picks stand 50 t off, and the lean of t explains up to 2 t (50 + 50).
                let p = fit(&[a, b, (at(apart), third)], 1e-7, LEAN).expect("it fits in place");
                assert_eq!((p.slides, p.turns), (1, 0), "{i}, {t}");
                let end = apply_point(&p.matrix, o);
                assert!(vector::length(end) < 1e-9, "{i}, {t}: {end:?}");
                // At one place the lean explains nothing.
                assert!(
                    fit(&[a, b, (third, at(gap))], 1e-7, LEAN).is_none(),
                    "{i}, {t}"
                );
            }
            // An axis, then a seat square to it but for t. The seat keeps its own normal: with the
            // axis's direction in its place, picks 50 mm apart would leave the part 50 t off.
            let bore = (Line(o, [t, 0., 1.]), Line(o, [t, 0., 1.]));
            let seat = (Plane([50., 0., 0.], z), Plane(o, z));
            let p = fit(&[bore, seat], 1e-7, LEAN).expect("the axis and the seat fit");
            assert_eq!((p.slides, p.turns), (0, 1), "{t}");
            let end = apply_point(&p.matrix, o);
            assert!(vector::length(end) < 1e-9, "{t}: {end:?}");
        }
        // 0.01 rad is no noise. The plane x + 0.01 y = 1 meets x = 0 at y = 100.
        let tilted = (Plane(o, [1., 0.01, 0.]), Plane(x, [1., 0.01, 0.]));
        let p = fit(&[flat(z), flat(x), tilted], 1e-7, LEAN).expect("the three planes meet");
        assert_eq!((p.slides, p.turns), (0, 0));
        let end = apply_point(&p.matrix, o);
        assert!(
            vector::length(vector::sub(end, [0., 100., 0.])) < 1e-9,
            "{end:?}"
        );
    }

    #[test]
    fn rigid_matches_infer_roll_from_distinct_points_and_parallel_lines() {
        use crate::rigid_match::{Reference::*, fit};
        let (x, y, z) = ([1., 0., 0.], [0., 1., 0.], [0., 0., 1.]);
        let origin = [0.; 3];
        for pairs in [
            vec![
                (Point(origin), Point(origin)),
                (Point(x), Point(y)),
                (Point(z), Point(z)),
            ],
            vec![(Point(x), Point(y)), (Line(origin, z), Line(origin, z))],
            vec![(Line(origin, z), Line(origin, z)), (Line(x, z), Line(y, z))],
        ] {
            let p = fit(&pairs, 1e-7, LEAN).unwrap();
            assert_eq!(p.turns, 0);
            assert_eq!(apply_point(&p.matrix, x), y);
            assert_eq!(apply_point(&p.matrix, z), z);
        }
        let p = fit(
            &[(Point(origin), Point(x)), (Point(x), Point(origin))],
            1e-7,
            LEAN,
        )
        .unwrap();
        assert_eq!((p.slides, p.turns), (0, 1));
        assert!(vector::length(apply_point(&p.matrix, x)) < 1e-12);
        assert!(
            fit(
                &[(Point(origin), Point(x)), (Point(x), Point(x))],
                1e-7,
                LEAN
            )
            .is_none()
        );
    }

    #[test]
    fn recentring_encloses_a_displacement_smaller_than_one_ulp() {
        let far = 9e11;
        let small = 2.5e-5;
        let a = translation_of([far, 0.0, 0.0]);
        let b = translation_of([-small, 0.0, 0.0]);
        let ([a_local, b_local], error) = recenter_pair(&a, &b).unwrap();
        assert_eq!(a_local, IDENTITY);
        assert_eq!(b_local[3], [-far, 0.0, 0.0, 1.0]);
        assert!(error >= small && error < 2e-4, "{error}");
    }

    /// The preimage undoes the similarity at every scale and turn, far points included.
    #[test]
    fn a_similarity_preimage_gives_each_point_back() {
        let shift = Vec2::new(185.0, -143.5);
        for (scale, angle) in [
            (0.5_f64, 0.0_f64),
            (2.0, 1.0),
            (1e-3, -2.5),
            (1e3, std::f64::consts::PI),
        ] {
            let (sin, cos) = crate::det::sin_cos(angle);
            let (c, s) = (cos * scale, sin * scale);
            for q in [
                Vec2::new(0.0, 0.0),
                Vec2::new(-40.0, 10.0),
                Vec2::new(1e6, -3.0),
            ] {
                let p = Vec2::new(c * q.x - s * q.y + shift.x, s * q.x + c * q.y + shift.y);
                let back = similarity_preimage(c, s, shift, p);
                let error = crate::det::hypot(back.x - q.x, back.y - q.y);
                assert!(
                    error <= 1e-9 * crate::det::hypot(q.x, q.y).max(1.0),
                    "{scale} {angle}: {q:?} -> {back:?}"
                );
            }
        }
    }

    /// A similarity with no scale has no preimage: the result is not finite, never a panic.
    #[test]
    fn a_similarity_with_no_scale_gives_no_finite_point() {
        let back = similarity_preimage(0.0, 0.0, Vec2::ZERO, Vec2::new(1.0, 2.0));
        assert!(!back.x.is_finite() || !back.y.is_finite());
        let nan = similarity_preimage(f64::NAN, 1.0, Vec2::ZERO, Vec2::new(1.0, 2.0));
        assert!(!nan.x.is_finite());
    }
}

/// A unit quaternion `[w, x, y, z]` of the turn whose matrix has the rows `m[0..3]` (the images
/// of the axes) as an orthonormal right-handed basis.
fn turn_of(m: &Matrix) -> [f64; 4] {
    let [c0, c1, c2, _] = rows(m);
    let tr = c0[0] + c1[1] + c2[2];
    let q = if tr > 0.0 {
        let s = crate::det::sqrt(tr + 1.0) * 2.0;
        [
            0.25 * s,
            (c1[2] - c2[1]) / s,
            (c2[0] - c0[2]) / s,
            (c0[1] - c1[0]) / s,
        ]
    } else if c0[0] > c1[1] && c0[0] > c2[2] {
        let s = crate::det::sqrt(1.0 + c0[0] - c1[1] - c2[2]) * 2.0;
        [
            (c1[2] - c2[1]) / s,
            0.25 * s,
            (c1[0] + c0[1]) / s,
            (c2[0] + c0[2]) / s,
        ]
    } else if c1[1] > c2[2] {
        let s = crate::det::sqrt(1.0 + c1[1] - c0[0] - c2[2]) * 2.0;
        [
            (c2[0] - c0[2]) / s,
            (c1[0] + c0[1]) / s,
            0.25 * s,
            (c2[1] + c1[2]) / s,
        ]
    } else {
        let s = crate::det::sqrt(1.0 + c2[2] - c0[0] - c1[1]) * 2.0;
        [
            (c0[1] - c1[0]) / s,
            (c2[0] + c0[2]) / s,
            (c2[1] + c1[2]) / s,
            0.25 * s,
        ]
    };
    quat_unit(q)
}

fn quat_unit(q: [f64; 4]) -> [f64; 4] {
    let l = crate::det::sqrt(quat_dot(q, q));
    if l > 0.0 {
        q.map(|v| v / l)
    } else {
        [1.0, 0.0, 0.0, 0.0]
    }
}

fn quat_dot(a: [f64; 4], b: [f64; 4]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]
}

/// Shortest-arc spherical interpolation of unit quaternions.
fn quat_slerp(a: [f64; 4], b: [f64; 4], t: f64) -> [f64; 4] {
    let mut d = quat_dot(a, b);
    let b = if d < 0.0 {
        d = -d;
        b.map(|v| -v)
    } else {
        b
    };
    let mix = |ka: f64, kb: f64| {
        let [aw, ax, ay, az] = a;
        let [bw, bx, by, bz] = b;
        [
            aw * ka + bw * kb,
            ax * ka + bx * kb,
            ay * ka + by * kb,
            az * ka + bz * kb,
        ]
    };
    if d > 0.9995 {
        return quat_unit(mix(1.0 - t, t));
    }
    let th = crate::det::acos(d.clamp(-1.0, 1.0));
    let s = crate::det::sin(th);
    quat_unit(mix(
        crate::det::sin((1.0 - t) * th) / s,
        crate::det::sin(t * th) / s,
    ))
}

/// The images of the X, Y and Z axes under the turn of a unit quaternion.
fn turn_axes([w, x, y, z]: [f64; 4]) -> [[f64; 3]; 3] {
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + w * z),
            2.0 * (x * z - w * y),
        ],
        [
            2.0 * (x * y - w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + w * x),
        ],
        [
            2.0 * (x * z + w * y),
            2.0 * (y * z - w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}

/// The squared length of the allowed part of a unit turn at or below which [`match_frames`]
/// refuses. Below 1e-6 in length, what is left of the turn is noise of the picked faces.
const MIN_ALLOWED_TURN_SQ: f64 = 1.0e-12;

/// A rigid placement between two right-handed frames, limited to selected
/// translations and turns in the initial source axes. The first three entries
/// enable travel, the last three enable components of the rotation axis.
/// With `same_z` false the frames meet face to face, keeping X aligned.
/// `angle` adds a turn about the original target Z before applying the limits.
///
/// # Errors
/// Invalid frames, non-finite motion, or a half turn whose axis is entirely
/// locked, or so nearly that at most 1e-6 of the unit turn is left. In that
/// case no closest allowed turn stands out from the noise of the frames.
pub fn match_frames(
    from: &Matrix,
    to: &Matrix,
    same_z: bool,
    angle: f64,
    enabled: [bool; 6],
) -> Result<Matrix, Refused> {
    let [x, y, z, p] = rows(from);
    let [u, v, w, q] = rows(to);
    if !crate::frame::proper_axes([x, y, z], 1e-10)
        || !crate::frame::proper_axes([u, v, w], 1e-10)
        || !angle.is_finite()
        || !enabled.contains(&true)
    {
        return Err(Refused);
    }
    let [tx, ty, tz, rx, ry, rz] = enabled;
    let offset = vector::sub(q, p);
    let mut travel = [0.0; 3];
    for (basis, keep) in [(x, tx), (y, ty), (z, tz)] {
        if keep {
            travel = vector::add(travel, vector::scaled(basis, vector::dot(offset, basis)));
        }
    }
    if !(rx || ry || rz) {
        return translation(travel);
    }

    // Work in the source basis with its pivot at zero. Conjugate the allowed
    // turn back to world coordinates only once, after all restrictions.
    let origin = [0.0; 3];
    let basis = about(origin, x, y, z);
    let back = about(
        origin,
        [x[0], y[0], z[0]],
        [x[1], y[1], z[1]],
        [x[2], y[2], z[2]],
    );
    let side = if same_z { 1.0 } else { -1.0 };
    let target = about(origin, u, vector::scaled(v, side), vector::scaled(w, side));
    let extra = rotation(origin, w, angle).map_err(|_| Refused)?;
    let target = concat(&target, &extra);
    let turn = if rx && ry && rz {
        concat(&back, &target)
    } else {
        // Among unit quaternions with locked coordinates zero, the normalised
        // projection maximises |dot| with the requested turn (Cauchy-Schwarz).
        // This minimises angular error without choosing an Euler order.
        let mut allowed = turn_of(&concat(&target, &back));
        for (c, keep) in allowed.iter_mut().skip(1).zip([rx, ry, rz]) {
            if !keep {
                *c = 0.0;
            }
        }
        if quat_dot(allowed, allowed) <= MIN_ALLOWED_TURN_SQ {
            return Err(Refused);
        }
        let [a, b, c] = turn_axes(quat_unit(allowed));
        concat(&concat(&back, &about(origin, a, b, c)), &basis)
    };
    let [a, b, c, _] = rows(&turn);
    then(&about(p, a, b, c), &translation(travel)?)
}

/// The part of the way from the rigid map `from` to the rigid map `to` that an eased move shows
/// at `t` (0 to 1 of its time), eased out (`1 - (1 - t)^3`): the turn by the shortest arc, and
/// `centre` (the moved bodies' middle) along a straight line. At `t >= 1`, `to` itself; before 0,
/// `from`.
#[must_use]
pub fn eased_pose(from: &Matrix, to: &Matrix, centre: [f64; 3], t: f64) -> Matrix {
    if t >= 1.0 {
        return *to;
    }
    let u = 1.0 - t.max(0.0);
    let e = 1.0 - u * u * u;
    let [c0, c1, c2] = turn_axes(quat_slerp(turn_of(from), turn_of(to), e));
    let (a, b) = (apply_point(from, centre), apply_point(to, centre));
    let at = vector::add(a, vector::scaled(vector::sub(b, a), e));
    let [cx, cy, cz] = centre;
    let turned = vector::add(
        vector::add(vector::scaled(c0, cx), vector::scaled(c1, cy)),
        vector::scaled(c2, cz),
    );
    let [sx, sy, sz] = vector::sub(at, turned);
    [
        [c0[0], c0[1], c0[2], 0.0],
        [c1[0], c1[1], c1[2], 0.0],
        [c2[0], c2[1], c2[2], 0.0],
        [sx, sy, sz, 1.0],
    ]
}

/// Whether the axis-aligned bounding box `min..=max` straddles or touches the plane through
/// `origin` with normal `normal` (within `tol` along `normal`).
#[must_use]
pub fn aabb_straddles_plane(
    min: [f64; 3],
    max: [f64; 3],
    origin: [f64; 3],
    normal: [f64; 3],
    tol: f64,
) -> bool {
    let mut lo_d = f64::INFINITY;
    let mut hi_d = f64::NEG_INFINITY;
    for &x in &[min[0], max[0]] {
        for &y in &[min[1], max[1]] {
            for &z in &[min[2], max[2]] {
                let d = vector::dot(vector::sub([x, y, z], origin), normal);
                lo_d = lo_d.min(d);
                hi_d = hi_d.max(d);
            }
        }
    }
    lo_d <= tol && hi_d >= -tol
}

/// Proper rigid-body 3×4 transform (`[[f64; 4]; 3]`, row-major `[R | t]` for `solid.move`) that
/// translates the center of `min..=max` to `[0, 0, 0]` and permutes/signs axes so extents satisfy
/// `Lx >= Ly >= Lz` with `det(R) = +1` (never a reflection). When `flip_z` is `true`, applies an
/// additional 180° rotation about the new X axis (`Y -> -Y`, `Z -> -Z`).
#[must_use]
pub fn canonical_pose_matrix(min: [f64; 3], max: [f64; 3], flip_z: bool) -> [[f64; 4]; 3] {
    let ext = vector::sub(max, min);
    let center = vector::scaled(vector::add(min, max), 0.5);
    let mut axes = [
        (0usize, ext[0], [1.0, 0.0, 0.0]),
        (1usize, ext[1], [0.0, 1.0, 0.0]),
        (2usize, ext[2], [0.0, 0.0, 1.0]),
    ];
    axes.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let r0 = axes[0].2;
    let mut r1 = axes[1].2;
    let mut r2 = axes[2].2;
    if vector::triple_product(r0, r1, r2) < 0.0 {
        r2 = vector::scaled(r2, -1.0);
    }
    if flip_z {
        r1 = vector::scaled(r1, -1.0);
        r2 = vector::scaled(r2, -1.0);
    }
    [
        [r0[0], r0[1], r0[2], -vector::dot(r0, center)],
        [r1[0], r1[1], r1[2], -vector::dot(r1, center)],
        [r2[0], r2[1], r2[2], -vector::dot(r2, center)],
    ]
}

/// Cofactor-scaled inverse-transpose of the linear 3×3 map given by `columns` (up to positive
/// scale), in row-vector convention so [`apply_point`] transforms a surface normal consistently
/// with the linear map `p ↦ p.x * columns[0] + p.y * columns[1] + p.z * columns[2]`.
///
/// Uses per-column normalization so extreme aspect ratios and tiny mirrored scales never overflow
/// or underflow. Returns the zero matrix for non-finite or singular inputs.
#[must_use]
pub fn normal_matrix(columns: [[f64; 3]; 3]) -> Matrix {
    let zero = [[0.0; 4]; 4];
    let [c0, c1, c2] = columns;
    if !finite3(c0) || !finite3(c1) || !finite3(c2) {
        return zero;
    }
    let (s0, s1, s2) = (
        vector::max_dimension(c0),
        vector::max_dimension(c1),
        vector::max_dimension(c2),
    );
    if s0 == 0.0 || s1 == 0.0 || s2 == 0.0 {
        return zero;
    }
    let c0 = c0.map(|v| v / s0);
    let c1 = c1.map(|v| v / s1);
    let c2 = c2.map(|v| v / s2);
    let tp = vector::triple_product(c0, c1, c2);
    if !tp.is_finite() || tp == 0.0 {
        return zero;
    }
    let s = tp.signum();
    let s_min = s0.min(s1).min(s2);
    let r0 = vector::scaled(vector::cross(c1, c2), s * (s_min / s0));
    let r1 = vector::scaled(vector::cross(c2, c0), s * (s_min / s1));
    let r2 = vector::scaled(vector::cross(c0, c1), s * (s_min / s2));
    [
        [r0[0], r0[1], r0[2], 0.0],
        [r1[0], r1[1], r1[2], 0.0],
        [r2[0], r2[1], r2[2], 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

#[cfg(test)]
mod eased_pose_tests {
    use super::*;

    fn quarter_turn_about_z() -> Matrix {
        [
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [5.0, 0.0, 0.0, 1.0],
        ]
    }

    #[test]
    fn frame_match_projects_about_the_source_not_the_world_origin() {
        let source = translation_of([9., -3., 2.]);
        let mut target = quarter_turn_about_z();
        target[3] = [70., 15., -3., 1.];
        let turn = match_frames(
            &source,
            &target,
            true,
            0.,
            [false, false, false, false, false, true],
        )
        .unwrap();
        let image = apply_point(&turn, [10., -3., 2.]);
        assert!(vector::length_squared(vector::sub(image, [9., -2., 2.])) < 1e-22);

        // A face-to-face match needs a half turn about X. Only Z is available.
        assert!(
            match_frames(
                &source,
                &source,
                false,
                0.,
                [false, false, false, false, false, true]
            )
            .is_err()
        );
        assert!(match_frames(&source, &source, true, f64::NAN, [true; 6]).is_err());
        let aligned = match_frames(
            &source,
            &target,
            false,
            -std::f64::consts::FRAC_PI_2,
            [true; 6],
        )
        .unwrap();
        let image = apply_point(&aligned, [10., -2., 3.]);
        assert!(vector::length_squared(vector::sub(image, [71., 14., -4.])) < 1e-22);
    }

    #[test]
    fn frame_match_refuses_a_turn_left_over_from_a_tiny_lean() {
        let source = translation_of([9., -3., 2.]);
        let only_z = [false, false, false, false, false, true];
        for (lean_x, lean_y) in [(1e-9, 1e-9), (1e-9, 0.), (0., 1e-9)] {
            let z = vector::unit([lean_x, lean_y, 1.]).unwrap();
            let x = vector::unit(vector::cross([0., 1., 0.], z)).unwrap();
            let mut target = about([0.; 3], x, vector::cross(z, x), z);
            target[3] = [70., 15., -3., 1.];

            // Face to face needs a half turn about X; Z gets only what the lean leaves over.
            assert!(
                match_frames(&source, &target, false, 0., only_z).is_err(),
                "{lean_x} {lean_y}"
            );
            // The same way round, the lean is just a tiny turn and the part stays in place.
            let kept = match_frames(&source, &target, true, 0., only_z).unwrap();
            let point = [10., -2., 3.];
            let image = apply_point(&kept, point);
            assert!(
                vector::length_squared(vector::sub(image, point)) < 1e-16,
                "{lean_x} {lean_y}: {image:?}"
            );
        }
    }

    #[test]
    fn the_ends_are_the_two_poses() {
        let to = quarter_turn_about_z();
        assert_eq!(eased_pose(&IDENTITY, &to, [1.0, 2.0, 3.0], 1.0), to);
        let start = eased_pose(&IDENTITY, &to, [1.0, 2.0, 3.0], 0.0);
        for r in 0..4 {
            for c in 0..4 {
                assert!((start[r][c] - IDENTITY[r][c]).abs() < 1e-12, "{start:?}");
            }
        }
    }

    #[test]
    fn the_middle_is_half_the_turn_with_the_centre_on_its_line() {
        let to = quarter_turn_about_z();
        let centre = [1.0, 2.0, 3.0];
        let e = 1.0 - 0.5_f64 * 0.5 * 0.5;
        let m = eased_pose(&IDENTITY, &to, centre, 0.5);
        let angle = e * std::f64::consts::FRAC_PI_2;
        assert!(
            (m[0][0] - crate::det::cos(angle)).abs() < 1e-12
                && (m[0][1] - crate::det::sin(angle)).abs() < 1e-12,
            "{m:?}"
        );
        let (a, b) = (apply_point(&IDENTITY, centre), apply_point(&to, centre));
        let at = apply_point(&m, centre);
        for i in 0..3 {
            assert!((at[i] - (a[i] + (b[i] - a[i]) * e)).abs() < 1e-12, "{at:?}");
        }
    }
}

#[cfg(test)]
mod turned_about_axis_tests {
    use super::*;

    /// A turn about the line through (5, 0, 0) along Z leaves that line where it was; the same
    /// turn about the origin moves it, and so does a shift along X.
    #[test]
    fn only_a_turn_about_the_line_keeps_it() {
        let (on, dir) = ([5.0, 0.0, 0.0], [0.0, 0.0, 2.0]);
        let about_line = rotation(on, dir, 1.0);
        let about_origin = rotation([0.0; 3], dir, 1.0);
        assert!(about_line.is_ok_and(|m| turned_about_axis(&IDENTITY, &m, on, dir, 50.0, 1e-9)));
        assert!(about_origin.is_ok_and(|m| !turned_about_axis(&IDENTITY, &m, on, dir, 50.0, 1e-6)));
        let shifted = translation([0.01, 0.0, 0.0]);
        assert!(shifted.is_ok_and(|m| !turned_about_axis(&IDENTITY, &m, on, dir, 50.0, 1e-3)));
        assert!(!turned_about_axis(
            &IDENTITY, &IDENTITY, on, [0.0; 3], 50.0, 1e-3
        ));
    }

    /// Both placements may move the body: only how the second differs from the first counts.
    #[test]
    fn a_common_placement_cancels() {
        let (on, dir) = ([0.0, 3.0, 0.0], [1.0, 0.0, 0.0]);
        let place = rotation([1.0, 2.0, 3.0], [0.0, 1.0, 1.0], 0.7);
        let turn = rotation(on, dir, 2.5);
        let (Ok(place), Ok(turn)) = (place, turn) else {
            panic!("rotations")
        };
        let turned = concat(&turn, &place);
        assert!(
            turned_about_axis(&place, &turned, on, dir, 20.0, 1e-9),
            "{turned:?}"
        );
    }

    #[test]
    fn cone_meridian_and_bounds_reach() {
        let (meridian, normal) = cone_meridian(
            [0.0, 0.0, -1.0],
            std::f64::consts::FRAC_PI_4,
            [1.0, 0.0, 0.0],
            1e-9,
        )
        .unwrap();
        let s = std::f64::consts::FRAC_1_SQRT_2;
        assert!(
            (meridian[0] - s).abs() < 1e-12
                && meridian[1].abs() < 1e-12
                && (meridian[2] + s).abs() < 1e-12
        );
        assert!(
            normal[0].abs() < 1e-12
                && (normal[1].abs() - 1.0).abs() < 1e-12
                && normal[2].abs() < 1e-12
        );
        assert!(
            cone_meridian(
                [0.0, 0.0, 1.0],
                std::f64::consts::FRAC_PI_4,
                [0.0, 0.0, 1.0],
                1e-9
            )
            .is_none()
        );
        assert!(cone_meridian([0.0, 0.0, 1.0], 0.0, [1.0, 0.0, 0.0], 1e-9).is_none());
        let reach = bounds_reach([0.0; 3], [0.0; 3], [3.0, 4.0, 0.0]).unwrap();
        assert!((reach - 5.0).abs() < 1e-12);
    }

    /// By hand, the largest singular value rounded up: 1 for a turn and for a mirror; 2 for a
    /// scale of 2, turned or mirrored too; the largest of three scales along the axes. A shear by
    /// 1 stretches its long diagonal by (1 + √5)/2 = 1.618; its `LᵀL` is [[1, 1], [1, 2]], whose row
    /// sum gives √3 = 1.732, above it.
    #[test]
    fn the_most_a_map_stretches_is_never_below_what_it_does() {
        let scaled = |by: [f64; 3], turn: f64| {
            let (s, c) = crate::det::sin_cos(turn);
            [
                [by[0] * c, by[0] * s, 0.0, 0.0],
                [-by[1] * s, by[1] * c, 0.0, 0.0],
                [0.0, 0.0, by[2], 0.0],
                [7.0, -3.0, 5.0, 1.0],
            ]
        };
        for turn in [0.0, 0.7, 2.0] {
            for (by, want) in [
                ([1.0; 3], 1.0),
                ([-1.0, 1.0, 1.0], 1.0),
                ([2.0; 3], 2.0),
                ([-2.0, 2.0, 2.0], 2.0),
                ([0.1; 3], 0.1),
                ([1.0, 3.0, 0.5], 3.0),
                ([0.5, 0.25, 0.125], 0.5),
            ] {
                let got = most_stretch(&scaled(by, turn));
                let unmoved = turn == 0.0 && by.iter().all(|b| b.abs() == 1.0);
                let above = if unmoved { got == 1.0 } else { got > want };
                assert!(
                    above && got <= want * (1.0 + 1e-14),
                    "{by:?} turned {turn}: {got}"
                );
            }
        }
        let mut shear = IDENTITY;
        shear[1][0] = 1.0;
        let got = most_stretch(&shear);
        assert!(
            got >= (1.0 + 5f64.sqrt()) / 2.0 && (got - 3f64.sqrt()).abs() < 1e-14,
            "{got}"
        );
    }

    /// A scale whose numbers have squares out of range stretches by what it is all the same: 1e-170
    /// (squared, 0) and 1e170 (squared, infinite), evenly and beside a scale of its own size, and
    /// 1e-310, which is itself below the smallest normal number. A map of everything to a point
    /// stretches by 0, and one with a number that is not finite without bound.
    #[test]
    fn a_very_small_or_large_scale_stretches_by_its_own_size() {
        for by in [1.0e-310, 1.0e-170, 1.0e-160, 1.0e160, 1.0e170] {
            for scale in [[by; 3], [by, 0.5 * by, -by], [0.0, by, 0.0]] {
                let mut m = IDENTITY;
                for (i, s) in scale.into_iter().enumerate() {
                    m[i][i] = s;
                }
                let got = most_stretch(&m);
                assert!(got > by && got <= by * (1.0 + 1e-13), "{scale:?}: {got}");
            }
        }
        let mut m = [[0.0; 4]; 4];
        assert_eq!(most_stretch(&m), 0.0);
        m[1][2] = f64::NAN;
        assert_eq!(most_stretch(&m), f64::INFINITY);
    }

    /// Only a map whose numbers keep every length exactly stretches by exactly 1: a quarter turn
    /// and a mirror along an axis. diag(-1.0000000001, 1, 1) is a mirror within 1e-9, but makes a
    /// length along x 1e-10 longer, and says so; diag(0.9999999999, 1, 1) still keeps lengths
    /// along y, so it is 1, rounded up.
    #[test]
    fn a_map_that_is_nearly_rigid_stretches_by_what_its_numbers_say() {
        let quarter = [
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [4.0, 5.0, 6.0, 1.0],
        ];
        let along_x = |by: f64| {
            let mut m = IDENTITY;
            m[0][0] = by;
            m
        };
        assert_eq!(most_stretch(&quarter), 1.0);
        assert_eq!(most_stretch(&along_x(-1.0)), 1.0);
        let longer = most_stretch(&along_x(-1.0000000001));
        assert!(
            (1.0000000001..1.0000000001 + 1e-14).contains(&longer),
            "{longer}"
        );
        let shorter = most_stretch(&along_x(0.9999999999));
        assert!((1.0..1.0 + 1e-14).contains(&shorter), "{shorter}");
    }

    #[test]
    fn normal_matrix_handles_anisotropic_reflection_and_singular() {
        let nm = normal_matrix([[2.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        let n = vector::unit(apply_point(&nm, [1.0, 1.0, 0.0])).unwrap();
        let want = vector::unit([0.5, 1.0, 0.0]).unwrap();
        assert!(vector::length_squared(vector::sub(n, want)) < 1e-24);

        let reflected = normal_matrix([[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        let nr = vector::unit(apply_point(&reflected, [1.0, 0.0, 0.0])).unwrap();
        assert!(vector::length_squared(vector::sub(nr, [-1.0, 0.0, 0.0])) < 1e-24);

        assert_eq!(normal_matrix([[0.0; 3]; 3]), [[0.0; 4]; 4]);
        assert_eq!(
            normal_matrix([[f64::NAN, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]),
            [[0.0; 4]; 4]
        );
    }
}

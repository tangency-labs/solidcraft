//! Affine maps as the row-vector 4×4 matrix `m[row][col]`: a point `p` maps to
//! `[p.x p.y p.z 1] · m`. Rows 0..3 are the images of the X, Y and Z axes; row 3 is the
//! translation.

use crate::Refused;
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

/// A pure translation by `d`, whatever its numbers.
#[must_use]
#[inline]
pub const fn translation_of(d: [f64; 3]) -> Matrix {
    let mut m = IDENTITY;
    m[3] = [d[0], d[1], d[2], 1.0];
    m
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

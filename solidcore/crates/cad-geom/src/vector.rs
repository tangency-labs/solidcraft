//! Points and directions as `[x, y, z]`.

/// `a - b`, component by component.
#[must_use]
#[inline]
pub(crate) fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// `a + b`, component by component.
#[must_use]
#[inline]
pub(crate) fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// The dot product, summed x, y, z in that order.
#[must_use]
#[inline]
pub fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] * b[0]) + (a[1] * b[1]) + (a[2] * b[2])
}

/// `a · (b × c)`: the signed volume of the box the three span.
#[must_use]
#[inline]
pub fn triple_product(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> f64 {
    a[0] * ((b[1] * c[2]) - (b[2] * c[1]))
        + a[1] * ((b[2] * c[0]) - (b[0] * c[2]))
        + a[2] * ((b[0] * c[1]) - (b[1] * c[0]))
}

/// How far `point` lies along `direction` from `origin`: `(point - origin) · direction` (the
/// distance itself for a unit `direction`).
#[must_use]
#[inline]
pub fn distance_along(point: [f64; 3], origin: [f64; 3], direction: [f64; 3]) -> f64 {
    dot(sub(point, origin), direction)
}

/// Squared length, summed x, y, z in that order.
#[must_use]
#[inline]
pub fn length_squared(v: [f64; 3]) -> f64 {
    (v[0] * v[0]) + (v[1] * v[1]) + (v[2] * v[2])
}

/// The largest absolute coordinate.
#[must_use]
#[inline]
pub fn max_dimension(v: [f64; 3]) -> f64 {
    let mut d = if v[0].abs() > v[1].abs() {
        v[0].abs()
    } else {
        v[1].abs()
    };
    if v[2].abs() > d {
        d = v[2].abs();
    }
    d
}

/// The cross product `a × b`.
#[must_use]
#[inline]
pub fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        (a[1] * b[2]) - (a[2] * b[1]),
        (a[2] * b[0]) - (a[0] * b[2]),
        (a[0] * b[1]) - (a[1] * b[0]),
    ]
}

/// `v * d`, component by component.
#[must_use]
#[inline]
pub fn scaled(v: [f64; 3], d: f64) -> [f64; 3] {
    [v[0] * d, v[1] * d, v[2] * d]
}

/// A squared length within this of zero is no length: [`unit`] refuses it.
pub const EFF_ZERO_SQ: f64 = 1.0e-24;

/// The square root, with every input not above zero giving `0.0`.
#[must_use]
#[inline]
pub fn non_negative_sqrt(x: f64) -> f64 {
    if x <= 0.0 { 0.0 } else { crate::det::sqrt(x) }
}

/// `v` divided by `sqrt(len_sq)`, its squared length; `v` itself when that is already 1 to within
/// [`EFF_ZERO_SQ`].
#[inline]
fn unit_of_nonzero(v: [f64; 3], len_sq: f64) -> [f64; 3] {
    if (len_sq - 1.0).abs() > EFF_ZERO_SQ {
        let len = non_negative_sqrt(len_sq);
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        v
    }
}

/// `v` made unit; `None` for a squared length below [`EFF_ZERO_SQ`].
#[must_use]
pub fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let len_sq = length_squared(v);
    if len_sq < EFF_ZERO_SQ {
        return None;
    }
    Some(unit_of_nonzero(v, len_sq))
}

/// `v`'s length and its unit, however large or small `v` is: it is scaled by its largest
/// coordinate first. `None` for a vector that is zero or not finite.
#[must_use]
pub fn length_and_unit(v: [f64; 3]) -> Option<(f64, [f64; 3])> {
    let finite = v[0].is_finite() && v[1].is_finite() && v[2].is_finite();
    let scale = max_dimension(v);
    if !(finite && scale > 0.0) {
        return None;
    }
    let scaled = [v[0] / scale, v[1] / scale, v[2] / scale];
    let len_sq = length_squared(scaled);
    Some((
        scale * non_negative_sqrt(len_sq),
        unit_of_nonzero(scaled, len_sq),
    ))
}

/// The length, `sqrt` of [`length_squared`] (no scaling: see [`length_and_unit`] for that).
#[must_use]
#[inline]
pub fn length(v: [f64; 3]) -> f64 {
    non_negative_sqrt(length_squared(v))
}

/// `v` made unit, or `[0, 0, 1]` for a squared length below [`EFF_ZERO_SQ`].
#[must_use]
pub fn unit_or_z(v: [f64; 3]) -> [f64; 3] {
    unit(v).unwrap_or([0.0, 0.0, 1.0])
}

/// Why [`unit_ortho_vectors`] refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrthoRefused {
    /// The vector's squared length is below [`EFF_ZERO_SQ`].
    NoLength,
    /// No perpendicular was found (a vector whose square overflows).
    NoPerpendicular,
}

/// An orthonormal frame `[x, y, z]` with `x` along `v`: `y` in the plane of `v` and `y_reference`
/// (on its side) when that is given and not parallel to `v`, else perpendicular to `x` trying
/// `(0, 1, 0)` then `(0, 0, 1)`; `z = x × y`.
///
/// # Errors
/// [`OrthoRefused`]: `v` of no length, or no perpendicular found.
pub fn unit_ortho_vectors(
    v: [f64; 3],
    y_reference: Option<[f64; 3]>,
) -> Result<[[f64; 3]; 3], OrthoRefused> {
    let x_axis = unit(v).ok_or(OrthoRefused::NoLength)?;
    if let Some(y_ref) = y_reference {
        let z_axis = cross(x_axis, y_ref);
        let len_sq = length_squared(z_axis);
        if len_sq > EFF_ZERO_SQ {
            let z_axis = unit_or_z(z_axis);
            let y_axis = unit_or_z(cross(z_axis, x_axis));
            return Ok([x_axis, y_axis, z_axis]);
        }
    }
    let mut z_axis = cross(x_axis, [0.0, 1.0, 0.0]);
    let len_sq = length_squared(z_axis);
    if len_sq < EFF_ZERO_SQ {
        z_axis = cross(x_axis, [0.0, 0.0, 1.0]);
        if length_squared(z_axis) < EFF_ZERO_SQ {
            return Err(OrthoRefused::NoPerpendicular);
        }
    }
    let z_axis = unit_or_z(z_axis);
    let y_axis = unit_or_z(cross(z_axis, x_axis));
    Ok([x_axis, y_axis, z_axis])
}

/// The signed angle in radians about the unit `normal`, from the unit `start` to the unit `end`
/// (both square to `normal`, to 1e-9), in `(-PI, PI]`: a half turn is `PI`. `None` for inputs that
/// are not unit or not square to the normal.
#[must_use]
pub fn signed_unit_angle(normal: [f64; 3], start: [f64; 3], end: [f64; 3]) -> Option<f64> {
    if ![normal, start, end]
        .iter()
        .all(|v| (length_squared(*v) - 1.0).abs() <= 1e-9)
        || dot(normal, start).abs() > 1e-9
        || dot(normal, end).abs() > 1e-9
    {
        return None;
    }
    let sin = dot(normal, cross(start, end));
    let cos = dot(start, end).clamp(-1.0, 1.0);
    Some(if cos < 0.0 && sin.abs() < 1e-12 {
        core::f64::consts::PI
    } else {
        crate::det::atan2(sin, cos)
    })
}

/// Arc cosine clamped to `0` / `PI` for arguments outside `(-1, 1)`.
#[must_use]
pub fn clamped_acos(x: f64) -> f64 {
    if x >= 1.0 {
        return 0.0;
    }
    if x <= -1.0 {
        return core::f64::consts::PI;
    }
    crate::det::acos(x)
}

/// Arc sine clamped to `±PI/2` for arguments outside `(-1, 1)`.
#[must_use]
pub fn clamped_asin(x: f64) -> f64 {
    if x >= 1.0 {
        return core::f64::consts::PI / 2.0;
    }
    if x <= -1.0 {
        return -core::f64::consts::PI / 2.0;
    }
    crate::det::asin(x)
}

/// The angle between `a` and `o` in `[0, PI]`, by the arc cosine of their cosine, or for near
/// parallel vectors (cosine squared at least 0.81) the arc sine of their sine. `zero_sq` is the
/// caller's tolerance: a vector whose squared length is within it of zero has no direction
/// (`None`). A kernel passes its own tolerance context's squared zero.
#[must_use]
pub fn angle_between(a: [f64; 3], o: [f64; 3], zero_sq: f64) -> Option<f64> {
    let v1_len_sq = length_squared(a);
    let v2_len_sq = length_squared(o);
    if v1_len_sq.abs() <= zero_sq || v2_len_sq.abs() <= zero_sq {
        return None;
    }
    let dot_prep = dot(a, o);
    let dot_sign = if dot_prep < 0.0 { -1.0 } else { 1.0 };
    let dot_squared = (dot_prep * dot_prep) / v1_len_sq / v2_len_sq;
    let cosine = dot_sign * non_negative_sqrt(dot_squared);
    Some(if dot_squared < 0.81 {
        clamped_acos(cosine)
    } else {
        let crs = cross(a, o);
        let crs_norm = length_squared(crs);
        let mag = non_negative_sqrt(crs_norm / v1_len_sq / v2_len_sq);
        if cosine < 0.0 {
            core::f64::consts::PI - clamped_asin(mag)
        } else {
            clamped_asin(mag)
        }
    })
}

/// Whether `a` and `o` are parallel to within `ang_tol_deg` degrees either way, and whether they
/// point against each other (`Some(true)` past a right angle, `None` when either has no length).
/// `zero_sq` as for [`angle_between`]; an angle it cannot give counts as 0.
#[must_use]
pub fn parallel_sense(
    a: [f64; 3],
    o: [f64; 3],
    ang_tol_deg: f64,
    zero_sq: f64,
) -> (bool, Option<bool>) {
    let mut parallel = false;
    let mut anti = None;
    if length_squared(a) > EFF_ZERO_SQ && length_squared(o) > EFF_ZERO_SQ {
        let mut ang = angle_between(a, o, zero_sq).unwrap_or(0.0);
        if ang > core::f64::consts::PI / 2.0 {
            ang = core::f64::consts::PI - ang;
            anti = Some(true);
        } else {
            anti = Some(false);
        }
        if ang < ang_tol_deg * (core::f64::consts::PI / 180.0) {
            parallel = true;
        }
    }
    (parallel, anti)
}

/// `v` with the sense of `like`: itself, or reversed when they point against each other. `None`
/// for numbers that are not finite or either of no length. `zero_sq` as for [`angle_between`].
#[must_use]
pub fn with_sense_of(v: [f64; 3], like: [f64; 3], zero_sq: f64) -> Option<[f64; 3]> {
    let finite = |v: [f64; 3]| v[0].is_finite() && v[1].is_finite() && v[2].is_finite();
    if !finite(v) || !finite(like) {
        return None;
    }
    if length_squared(v) <= EFF_ZERO_SQ || length_squared(like) <= EFF_ZERO_SQ {
        return None;
    }
    let scale = |v: [f64; 3]| scaled(v, 1.0 / v[0].abs().max(v[1].abs()).max(v[2].abs()));
    let anti = parallel_sense(scale(v), scale(like), 0.0, zero_sq).1?;
    Some(if anti { [-v[0], -v[1], -v[2]] } else { v })
}

/// The unit direction from `from` to `to`; `None` when they are one point (as [`unit`]) or a
/// coordinate is not finite.
#[must_use]
pub fn direction_between(from: [f64; 3], to: [f64; 3]) -> Option<[f64; 3]> {
    length_and_unit(sub(to, from)).map(|(_, u)| u)
}

/// How far the nearest and the furthest of `points` lie along the unit `direction`, measured
/// from the origin (`[least, greatest]` of [`dot`]); `None` for no points or a result that is not
/// finite.
#[must_use]
pub fn reach_along(points: &[[f64; 3]], direction: [f64; 3]) -> Option<[f64; 2]> {
    let mut span: Option<[f64; 2]> = None;
    for &p in points {
        let d = dot(p, direction);
        if !d.is_finite() {
            return None;
        }
        span = Some(span.map_or([d, d], |[lo, hi]| [lo.min(d), hi.max(d)]));
    }
    span
}

#[cfg(test)]
mod select_tests {
    use super::{direction_between, reach_along};

    #[test]
    fn direction_between_is_the_unit_from_one_point_to_the_other() {
        assert_eq!(
            direction_between([1.0, 2.0, 3.0], [1.0, 2.0, 7.0]),
            Some([0.0, 0.0, 1.0])
        );
        let d = direction_between([0.0, 0.0, 0.0], [-3.0, 4.0, 0.0]).unwrap_or_default();
        assert!((d[0] + 0.6).abs() < 1e-15 && (d[1] - 0.8).abs() < 1e-15 && d[2] == 0.0);
        assert_eq!(direction_between([5.0, 5.0, 5.0], [5.0, 5.0, 5.0]), None);
        assert_eq!(
            direction_between([0.0, 0.0, 0.0], [f64::NAN, 0.0, 1.0]),
            None
        );
    }

    #[test]
    fn reach_along_is_the_least_and_greatest_projection() {
        let pts = [[0.0, 0.0, 8.0], [100.0, 60.0, 8.0], [10.0, -5.0, 2.0]];
        assert_eq!(reach_along(&pts, [0.0, 0.0, 1.0]), Some([2.0, 8.0]));
        assert_eq!(reach_along(&pts, [0.0, 0.0, -1.0]), Some([-8.0, -2.0]));
        assert_eq!(reach_along(&pts, [1.0, 0.0, 0.0]), Some([0.0, 100.0]));
        assert_eq!(reach_along(&[], [1.0, 0.0, 0.0]), None);
        assert_eq!(
            reach_along(&[[f64::INFINITY, 0.0, 0.0]], [1.0, 0.0, 0.0]),
            None
        );
    }
}

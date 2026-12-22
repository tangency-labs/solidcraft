//! Proper orthonormal frames from a first axis and a second direction, the check that three
//! axes form one, and the parallel transport of a perpendicular from one tangent to the next, on
//! plain `[x, y, z]` numbers. The arithmetic is solidcore's (`geom::affine_fit`,
//! `geom::form_pipe::sweep`) operation for operation, and those modules call these, so the two
//! give the same bits.

use crate::vector::{add, cross, dot, length, length_and_unit, length_squared, scaled, sub};

/// A parameter immediately inside an interval at the selected end. This avoids
/// taking the next piece's derivative at a kink on a trimmed curve.
pub fn inside_end([a, b]: [f64; 2], end: bool) -> Option<f64> {
    let (at, toward) = if end { (b, a) } else { (a, b) };
    if !at.is_finite() || !toward.is_finite() || at == toward {
        return None;
    }
    let t = if toward > at {
        at.next_up()
    } else {
        at.next_down()
    };
    ((t > a.min(b)) && (t < a.max(b))).then_some(t)
}

/// A direction whose length is not above this has no direction for [`frame`].
pub const DIRECTION_EPS: f64 = 1e-9;

fn finite(v: [f64; 3]) -> bool {
    v.iter().all(|x| x.is_finite())
}

/// `v` over its length, when that length is finite and above [`DIRECTION_EPS`].
fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let len = length(v);
    (len > DIRECTION_EPS && len.is_finite()).then(|| [v[0] / len, v[1] / len, v[2] / len])
}

/// Whether `x`, `y` and `z` are a proper (right-handed) orthonormal frame to within `tolerance`:
/// each finite and of squared length within `tolerance` of 1, each pair's dot product within
/// `tolerance` of 0 and `(x × y) · z` at least `1 - tolerance`. `tolerance` must be finite and in
/// `[0, 1)`.
#[must_use]
pub fn proper_axes([x, y, z]: [[f64; 3]; 3], tolerance: f64) -> bool {
    tolerance.is_finite()
        && (0.0..1.0).contains(&tolerance)
        && [x, y, z]
            .iter()
            .all(|&v| finite(v) && (length_squared(v) - 1.0).abs() <= tolerance)
        && dot(x, y).abs() <= tolerance
        && dot(y, z).abs() <= tolerance
        && dot(z, x).abs() <= tolerance
        && dot(cross(x, y), z) >= 1.0 - tolerance
}

/// The proper frame `[x, y, z]` whose `x` is along `x` and whose xy-plane holds `xy`; `None`
/// when `x`, or `x × xy`, has no direction.
#[must_use]
pub fn frame(x: [f64; 3], xy: [f64; 3]) -> Option<[[f64; 3]; 3]> {
    let x = unit(x)?;
    let z = unit(cross(x, xy))?;
    Some([x, cross(z, x), z])
}

/// The unit axes and the major radius of the ellipse about `center` lying in the plane of
/// `normal`, its major axis running to `major_end`: `x` is the unit direction from `center` to
/// `major_end`, `y` is the unit `normal` crossed with `x`, and the radius is the distance to
/// `major_end`. `None` for a `major_end` on `center` or a `normal` with no length, or numbers
/// that are not finite.
#[must_use]
pub fn ellipse_axes(
    center: [f64; 3],
    major_end: [f64; 3],
    normal: [f64; 3],
) -> Option<([f64; 3], [f64; 3], f64)> {
    let (radius, x) = length_and_unit(sub(major_end, center))?;
    let (_, n) = length_and_unit(normal)?;
    Some((x, cross(n, x), radius))
}

/// Why [`transport`] gives no direction. Its words are the kernel's Form pipe words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportRefused {
    /// The next tangent turns back on the previous one.
    Reverses,
    /// The carried direction lies along the next tangent.
    LostPerpendicular,
}

impl std::fmt::Display for TransportRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Reverses => "pipe path reverses direction",
            Self::LostPerpendicular => "pipe frame lost a perpendicular direction",
        })
    }
}

impl std::error::Error for TransportRefused {}

/// Carries `u`, perpendicular to the unit tangent `a`, to the unit tangent `b`: it turns `u` by
/// the rotation taking `a` to `b` (`u + k × u + k × (k × u) / (1 + a · b)` with `k = a × b`,
/// and `1 + a · b` as `|k|² / (1 - a · b)` past a quarter turn), then takes the part perpendicular
/// to `b` and makes it unit.
///
/// # Errors
///
/// [`TransportRefused::Reverses`] when `a · b` is within `1e-10` of `-1`;
/// [`TransportRefused::LostPerpendicular`] when the result has no direction.
pub fn transport(u: [f64; 3], a: [f64; 3], b: [f64; 3]) -> Result<[f64; 3], TransportRefused> {
    let along = dot(a, b).clamp(-1.0, 1.0);
    if along < -1.0 + 1e-10 {
        return Err(TransportRefused::Reverses);
    }
    let axis = cross(a, b);
    let turned = cross(axis, cross(axis, u));
    // 1 + a · b, written as |a × b|² / (1 - a · b) when the turn is past a quarter (equal for unit
    // tangents, as |a × b|² = 1 - (a · b)²), so a tangent just short of reversing does not lose k
    // to cancellation and the turn stays a rotation to rounding, as in [`z_frame`].
    let k = if along < 0.0 {
        length_squared(axis) / (1.0 - along)
    } else {
        1.0 + along
    };
    let rotated = add(
        add(u, cross(axis, u)),
        [turned[0] / k, turned[1] / k, turned[2] / k],
    );
    unit(sub(rotated, scaled(b, dot(rotated, b)))).ok_or(TransportRefused::LostPerpendicular)
}

/// The x axis of a frame on a planar face at `mid` of one of its edges: along the edge, with the
/// frame's y square to it on the side `centroid` (the face's) lies. That side is where the
/// material is on a convex face, but not on every edge of a face with a cutout or a concave
/// corner. A centroid on the edge's own line gives the side `normal` x `along`.
pub fn planar_edge_x(
    along: cad_values::Vec3,
    normal: cad_values::Vec3,
    mid: cad_values::Vec3,
    centroid: cad_values::Vec3,
) -> Option<cad_values::Vec3> {
    use crate::vec_geom::Vec3Geom;
    let y = normal.cross(along);
    let y = if y.dot(centroid - mid) < 0.0 { -y } else { y };
    y.cross(normal).normalized()
}

/// [`planar_edge_x`] as joints saved before exact tangents worked it out, to the last bit: y is
/// the part of the way to `centroid` square to `normal` and to `along`, and x = y x `normal`,
/// not made unit (the frame it goes into does that).
pub fn flattened_edge_x(
    along: cad_values::Vec3,
    normal: cad_values::Vec3,
    mid: cad_values::Vec3,
    centroid: cad_values::Vec3,
) -> cad_values::Vec3 {
    use crate::vec_geom::Vec3Geom;
    let to_c = centroid - mid;
    let across = to_c - along * to_c.dot(along);
    let y = (across - normal * across.dot(normal))
        .normalized()
        .unwrap_or_else(|| normal.cross(along));
    y.cross(normal)
}

/// Right-handed x axis at the intersection of two planar edge tangents.
pub fn planar_corner_x(
    normal: cad_values::Vec3,
    a: cad_values::Vec3,
    b: cad_values::Vec3,
) -> Option<cad_values::Vec3> {
    use crate::vec_geom::Vec3Geom;
    let flat = |v: cad_values::Vec3| (v - normal * v.dot(normal)).normalized();
    let (a, b) = (flat(a)?, flat(b)?);
    Some(if normal.dot(a.cross(b)) >= 0.0 { a } else { b })
}

/// Unit direction oriented towards a reference direction.
pub fn oriented_direction(
    run: cad_values::Vec3,
    want: cad_values::Vec3,
) -> Option<cad_values::Vec3> {
    use crate::vec_geom::Vec3Geom;
    let run = run.normalized()?;
    Some(if run.dot(want) < 0.0 { -run } else { run })
}

/// Closest shared endpoint of two sets of curve ends, within `tolerance`.
pub fn meeting_ends(
    e: &[cad_values::Vec3],
    f: &[cad_values::Vec3],
    tolerance: f64,
) -> Option<cad_values::Vec3> {
    use crate::vec_geom::Vec3Geom;
    e.iter()
        .flat_map(|a| f.iter().map(move |b| (*a, a.dist(*b))))
        .filter(|(_, d)| *d <= tolerance)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(a, _)| a)
}

/// Halfway between a line's endpoints.
pub fn line_middle(a: cad_values::Vec3, b: cad_values::Vec3) -> cad_values::Vec3 {
    a * 0.5 + b * 0.5
}

/// Why [`z_frame`] has no frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZFrameRefused {
    /// `z` is zero or not finite.
    NoZ,
    /// The `x` given is zero or not finite.
    NoX,
    /// The `x` given lies along `z` (its part across `z` is not above [`DIRECTION_EPS`] of its
    /// length).
    XAlongZ,
}

/// The proper frame `[x, y, z]` of something placed with its +z along `z` (any finite non-zero
/// length). With `x`, it is turned about `z` so that its x is `x`'s part across `z`. With none,
/// it is the shortest turn taking +Z to `z` (`k = Z × z`, `R = I + [k]× + [k]×² / (1 + Z · z)`),
/// and a half turn about +X when `z` is within `1e-12` of -Z.
///
/// # Errors
///
/// [`ZFrameRefused`] for a `z` or `x` with no direction, or an `x` along `z`.
pub fn z_frame(z: [f64; 3], x: Option<[f64; 3]>) -> Result<[[f64; 3]; 3], ZFrameRefused> {
    let (_, z) = length_and_unit(z).ok_or(ZFrameRefused::NoZ)?;
    if let Some(x) = x {
        let (_, x) = length_and_unit(x).ok_or(ZFrameRefused::NoX)?;
        let x = unit(sub(x, scaled(z, dot(x, z)))).ok_or(ZFrameRefused::XAlongZ)?;
        return Ok([x, cross(z, x), z]);
    }
    let [a, b, c] = z;
    // 1 + c, written as (a² + b²) / (1 - c) on the lower half (equal for a unit z), so a z just
    // off -Z does not lose k to cancellation and the frame stays orthonormal to rounding.
    let k = if c < 0.0 {
        (a * a + b * b) / (1.0 - c)
    } else {
        1.0 + c
    };
    if k <= 1e-12 {
        return Ok([[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]]);
    }
    Ok([
        [1.0 - a * a / k, -a * b / k, -a],
        [-a * b / k, 1.0 - b * b / k, -b],
        z,
    ])
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The edge x = 360 of a cutout, run either way, on a face whose centroid is at x = 193:
    /// y points to -X, the centroid's side, so x = y x z is +Y.
    #[test]
    fn an_edge_frame_takes_the_side_of_the_centroid_whichever_way_the_edge_runs() {
        use cad_values::Vec3;
        let (mid, centroid) = (Vec3::new(360.0, 150.0, 2.0), Vec3::new(193.0, 150.0, 2.0));
        for along in [Vec3::Y, -Vec3::Y] {
            assert_eq!(
                planar_edge_x(along, Vec3::Z, mid, centroid).unwrap(),
                Vec3::Y
            );
        }
    }

    #[test]
    fn a_z_frame_is_proper_takes_the_shortest_turn_and_keeps_a_given_x() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        // Already +Z, a quarter turn onto +X, a half turn onto -Z, and an oblique axis.
        assert_eq!(
            z_frame([0.0, 0.0, 2.0], None).unwrap(),
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        );
        assert_eq!(
            z_frame([3.0, 0.0, 0.0], None).unwrap(),
            [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]
        );
        assert_eq!(
            z_frame([0.0, 0.0, -1.0], None).unwrap(),
            [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]]
        );
        let oblique = z_frame([1.0, 1.0, 1.0], None).unwrap();
        assert!(proper_axes(oblique, 1e-12));
        // The shortest turn leaves Z × z where it is.
        let k = unit(cross([0.0, 0.0, 1.0], oblique[2])).unwrap();
        let turned =
            [0, 1, 2].map(|i| oblique[0][i] * k[0] + oblique[1][i] * k[1] + oblique[2][i] * k[2]);
        assert!(
            (0..3).all(|i| (turned[i] - k[i]).abs() < 1e-12),
            "{turned:?}"
        );
        // Just off -Z (2e-6 rad on x, 3e-6 rad on y), where 1 + c would cancel: still proper,
        // and its z is the z given.
        for z in [[2e-6, 0.0, -1.0], [0.0, 3e-6, -1.0]] {
            let near = z_frame(z, None).unwrap();
            assert!(proper_axes(near, 1e-12), "{z:?}: {near:?}");
            let (_, unit_z) = length_and_unit(z).unwrap();
            assert!(
                (0..3).all(|i| (near[2][i] - unit_z[i]).abs() < 1e-15),
                "{z:?}: {near:?}"
            );
        }
        // A given x: its part across z.
        let given = z_frame([0.0, 0.0, 1.0], Some([1.0, 1.0, 5.0])).unwrap();
        assert!(proper_axes(given, 1e-12));
        assert!(
            (given[0][0] - s).abs() < 1e-12
                && (given[0][1] - s).abs() < 1e-12
                && given[0][2] == 0.0
        );
        assert_eq!(z_frame([0.0; 3], None), Err(ZFrameRefused::NoZ));
        assert_eq!(z_frame([f64::NAN, 0.0, 1.0], None), Err(ZFrameRefused::NoZ));
        assert_eq!(
            z_frame([0.0, 0.0, 1.0], Some([0.0; 3])),
            Err(ZFrameRefused::NoX)
        );
        assert_eq!(
            z_frame([0.0, 0.0, 1.0], Some([0.0, 0.0, -3.0])),
            Err(ZFrameRefused::XAlongZ)
        );
    }

    #[test]
    fn a_frame_is_proper_and_keeps_its_first_axis() {
        let axes = frame([2.0, 0.0, 0.0], [1.0, 3.0, 0.0]).unwrap();
        assert_eq!(axes, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        assert!(proper_axes(axes, 1e-12));
        assert!(!proper_axes([axes[1], axes[0], axes[2]], 1e-12));
        assert!(frame([1.0, 0.0, 0.0], [2.0, 0.0, 0.0]).is_none());
        assert!(frame([1e-10, 0.0, 0.0], [0.0, 1.0, 0.0]).is_none());
        assert!(!proper_axes(axes, 1.0));
    }

    #[test]
    fn an_ellipse_has_its_major_direction_and_the_normal_crossed_with_it() {
        let (x, y, radius) =
            ellipse_axes([1.0, 2.0, 3.0], [1.0, 9.0, 3.0], [0.0, 0.0, 2.0]).unwrap();
        assert_eq!((x, y, radius), ([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], 7.0));
        assert!(ellipse_axes([1.0, 2.0, 3.0], [1.0, 2.0, 3.0], [0.0, 0.0, 1.0]).is_none());
        assert!(ellipse_axes([1.0, 2.0, 3.0], [1.0, 9.0, 3.0], [0.0; 3]).is_none());
    }

    #[test]
    fn transport_turns_a_perpendicular_with_its_tangent() {
        let x = transport([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]).unwrap();
        assert!(dot(x, [0.0, 0.0, -1.0]) > 1.0 - 1e-15);
        assert_eq!(
            transport([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]),
            Err(TransportRefused::Reverses)
        );
        assert_eq!(
            transport([0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]),
            Err(TransportRefused::LostPerpendicular)
        );
    }

    #[test]
    fn transport_just_short_of_reversing_is_the_exact_turn() {
        // a = +Z turned by pi - eps about +Y onto b = (sin eps, 0, -cos eps). The turn takes
        // +X to (cos(pi - eps), 0, -sin(pi - eps)) = (b_z, 0, -b_x) and leaves +Y, so u = (X + Y)
        // / sqrt 2 goes to ((b_z, 0, -b_x) + Y) / sqrt 2, written from b's own components. With
        // 1 + a · b ~ eps² / 2 down to 1e-10, that sum keeps only ~6 digits and the old form was
        // off by up to ~1e-6; the |a × b|² / (1 - a · b) form keeps it to rounding.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let u = [s, s, 0.0];
        let mut worst = 0.0_f64;
        for i in 0..200 {
            let eps = 1.5e-5 + f64::from(i) * 1.3e-7;
            let b = unit([crate::det::sin(eps), 0.0, -crate::det::cos(eps)]).unwrap();
            assert!(dot([0.0, 0.0, 1.0], b) >= -1.0 + 1e-10, "{eps}");
            let carried = transport(u, [0.0, 0.0, 1.0], b).unwrap();
            let expected = unit([s * b[2], s, -s * b[0]]).unwrap();
            worst = worst.max(length(sub(carried, expected)));
            assert!(dot(carried, b).abs() < 1e-15, "{eps}: {carried:?}");
        }
        assert!(worst < 1e-12, "worst {worst:e}");
    }
}

//! A proper frame from two directions ([`frame`]), and the one of something placed with its +z along
//! a direction ([`z_frame`]): main's
//! cad-geom `frame::z_frame` (#33934, Insert Part at many poses), carried here on plain
//! `[x, y, z]` numbers. With a given x the frame is scx's (`Frame::new`: x the hint's part across
//! z); scx has no shortest turn from +Z, so that part is copied (scx PF6092 decides how scx gives
//! it).

use crate::vector::{cross, length_and_unit};
use scx_num::frame::Frame;
use scx_num::vector3d::{Point3, Vec3};

/// Why [`z_frame`] has no frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZFrameRefused {
    /// `z` is zero or not finite.
    NoZ,
    /// The `x` given is zero or not finite.
    NoX,
    /// The `x` given lies along `z` (its part across `z` has no direction, as scx's
    /// `Frame::new` finds it).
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
        // scx's frame from a hint: x the hint's part across z, made unit.
        let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
        let frame = Frame::new(Point3::new(0.0, 0.0, 0.0), v(z), v(x)).ok_or(ZFrameRefused::XAlongZ)?;
        let x = frame.x().as_vec();
        let x = [x.x, x.y, x.z];
        return Ok([x, cross(z, x), z]);
    }
    let [a, b, c] = z;
    // 1 + c, written as (a² + b²) / (1 - c) on the lower half (equal for a unit z), so a z just
    // off -Z does not lose k to cancellation and the frame stays orthonormal to rounding.
    let k = if c < 0.0 { (a * a + b * b) / (1.0 - c) } else { 1.0 + c };
    if k <= 1e-12 {
        return Ok([[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]]);
    }
    Ok([[1.0 - a * a / k, -a * b / k, -a], [-a * b / k, 1.0 - b * b / k, -b], z])
}

/// The proper frame `[x, y, z]` whose `x` is along `x` and whose xy-plane holds `xy`; `None`
/// when `x`, or `x × xy`, has no direction.
#[must_use]
pub fn frame(x: [f64; 3], xy: [f64; 3]) -> Option<[[f64; 3]; 3]> {
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    Some(scx_num::affine_fit::frame(v(x), v(xy))?.map(|a| [a.x, a.y, a.z]))
}

/// Two z axes nearer than this (the sine of the angle between them) count as parallel in
/// [`tilt_turns`].
///
/// A part that leans by more tilts towards its lean, the one nearest way. So two parts that lean by
/// a little less and a little more than this can tilt about different lines: no choice of line for
/// parallel axes agrees with every direction of lean.
pub const PARALLEL_Z: f64 = 1e-6;

/// The turns `[turn, spin]` that take the axes `[x, y, z]` of a part, in the coordinates of a
/// base, to the nearest axes whose z is tilted by `tilt` from the base's z (from its opposite when
/// `against`). `turn` is about the base's z and `spin` about the part's own; the tilted axes are
/// the rows of `Rz(spin) · Rx(tilt) · F · Rz(turn)` for row vectors, where `F` is a half turn
/// about x when `against` and nothing otherwise.
///
/// The part tilts about the line square to both z axes, which is the least it can turn. When the
/// two z axes are parallel (to [`PARALLEL_Z`]), every line square to them is as near as the others.
/// Then it is always the line halfway between the two x axes, which does not depend on `tilt`, so
/// a small change of the tilt is a small change of the axes. `None` for numbers that are not finite.
#[must_use]
pub fn tilt_turns([x, y, z]: [[f64; 3]; 3], against: bool, tilt: f64) -> Option<[f64; 2]> {
    let ([xx, xy, _], [yx, yy, _], [zx, zy, _]) = (x, y, z);
    let turn = if crate::det::hypot(zx, zy) > PARALLEL_Z {
        // Towards the side the part leans to. A tilt past a half turn leans the other way.
        let side = if against == (crate::det::sin(tilt) < 0.0) { 1.0 } else { -1.0 };
        crate::det::atan2(side * zx, -side * zy)
    } else {
        // Opposite x axes, a hair either way, count as a half turn one way.
        let apart = crate::det::atan2(xy, xx);
        let opposite = apart < PARALLEL_Z - std::f64::consts::PI;
        0.5 * if opposite { apart + std::f64::consts::TAU } else { apart }
    };
    // The line the part tilts about keeps its place in the part.
    let (s, c) = (crate::det::sin(turn), crate::det::cos(turn));
    let spin = crate::det::atan2(-(yx * c + yy * s), xx * c + xy * s);
    let finite = |v: [f64; 3]| v.iter().all(|x| x.is_finite());
    (finite(x) && finite(y) && finite(z) && turn.is_finite() && spin.is_finite() && tilt.is_finite()).then_some([turn, spin])
}

/// Whether `x`, `y` and `z` are a proper (right-handed) orthonormal frame to within `tolerance`:
/// each finite and of squared length within `tolerance` of 1, each pair's dot product within
/// `tolerance` of 0 and `(x × y) · z` at least `1 - tolerance`. `tolerance` must be finite and in
/// `[0, 1)`.
#[must_use]
pub(crate) fn proper_axes(axes: [[f64; 3]; 3], tolerance: f64) -> bool {
    scx_num::affine_fit::proper_axes(axes.map(|v| Vec3::new(v[0], v[1], v[2])), tolerance)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::vector::dot;

    /// Main's test of `z_frame` (#33934).
    #[test]
    fn a_z_frame_is_proper_takes_the_shortest_turn_and_keeps_a_given_x() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        // Already +Z, a quarter turn onto +X, a half turn onto -Z, and an oblique axis.
        assert_eq!(z_frame([0.0, 0.0, 2.0], None).unwrap(), [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        assert_eq!(z_frame([3.0, 0.0, 0.0], None).unwrap(), [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]);
        assert_eq!(z_frame([0.0, 0.0, -1.0], None).unwrap(), [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]]);
        let oblique = z_frame([1.0, 1.0, 1.0], None).unwrap();
        assert!(proper_axes(oblique, 1e-12));
        // The shortest turn leaves Z × z where it is.
        let (_, k) = length_and_unit(cross([0.0, 0.0, 1.0], oblique[2])).unwrap();
        let turned = [0, 1, 2].map(|i| oblique[0][i] * k[0] + oblique[1][i] * k[1] + oblique[2][i] * k[2]);
        assert!((0..3).all(|i| (turned[i] - k[i]).abs() < 1e-12), "{turned:?}");
        // Just off -Z (2e-6 rad on x, 3e-6 rad on y), where 1 + c would cancel: still proper,
        // and its z is the z given.
        for z in [[2e-6, 0.0, -1.0], [0.0, 3e-6, -1.0]] {
            let near = z_frame(z, None).unwrap();
            assert!(proper_axes(near, 1e-12), "{z:?}: {near:?}");
            let (_, unit_z) = length_and_unit(z).unwrap();
            assert!((0..3).all(|i| (near[2][i] - unit_z[i]).abs() < 1e-15), "{z:?}: {near:?}");
        }
        // A given x: its part across z.
        let given = z_frame([0.0, 0.0, 1.0], Some([1.0, 1.0, 5.0])).unwrap();
        assert!(proper_axes(given, 1e-12));
        assert!((given[0][0] - s).abs() < 1e-12 && (given[0][1] - s).abs() < 1e-12 && given[0][2] == 0.0);
        assert_eq!(z_frame([0.0; 3], None), Err(ZFrameRefused::NoZ));
        assert_eq!(z_frame([f64::NAN, 0.0, 1.0], None), Err(ZFrameRefused::NoZ));
        assert_eq!(z_frame([0.0, 0.0, 1.0], Some([0.0; 3])), Err(ZFrameRefused::NoX));
        assert_eq!(z_frame([0.0, 0.0, 1.0], Some([0.0, 0.0, -3.0])), Err(ZFrameRefused::XAlongZ));
    }

    type Axes = [[f64; 3]; 3];

    fn rows(a: Axes, b: Axes) -> Axes {
        a.map(|r| [0, 1, 2].map(|k| r[0] * b[0][k] + r[1] * b[1][k] + r[2] * b[2][k]))
    }
    fn about_z(a: f64) -> Axes {
        let (s, c) = (crate::det::sin(a), crate::det::cos(a));
        [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]]
    }
    fn about_x(a: f64) -> Axes {
        let (s, c) = (crate::det::sin(a), crate::det::cos(a));
        [[1.0, 0.0, 0.0], [0.0, c, s], [0.0, -s, c]]
    }
    fn tilted(now: Axes, against: bool, tilt: f64) -> Axes {
        let [turn, spin] = tilt_turns(now, against, tilt).unwrap();
        let half = about_x(if against { std::f64::consts::PI } else { 0.0 });
        rows(rows(about_z(spin), about_x(tilt)), rows(half, about_z(turn)))
    }

    #[test]
    fn a_tilt_turns_the_part_the_least_it_can() {
        // The least turn that takes one z to another is the angle between them. The trace of the
        // turn from the axes as they were to the tilted ones is 1 + 2 cos of its angle.
        let pi = std::f64::consts::PI;
        for against in [false, true] {
            for lean in [0.0, 1e-7, 1e-5, 1e-3, 0.4, 1.5, 3.0, pi] {
                for (turn, spin) in [(0.0, 0.0), (0.7, -1.9), (-2.8, 3.0), (pi, 0.0)] {
                    let now = rows(rows(about_z(spin), about_x(lean)), about_z(turn));
                    for degrees in [-150, -20, 0, 44, 45, 64, 90, 179, 180, 200, 330] {
                        let tilt = f64::from(degrees).to_radians();
                        let got = tilted(now, against, tilt);
                        let z = crate::det::cos(tilt) * if against { -1.0 } else { 1.0 };
                        assert!((got[2][2] - z).abs() < 1e-12, "{against} {lean} {degrees}");
                        let trace: f64 = got.iter().zip(&now).map(|(a, b)| dot(*a, *b)).sum();
                        let least = crate::det::acos(z.clamp(-1.0, 1.0)) - lean;
                        assert!(
                            ((trace - 1.0) / 2.0 - crate::det::cos(least)).abs() < 1e-6,
                            "{against}, lean {lean}, turn {turn}, spin {spin}, {degrees} deg"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_small_change_of_a_tilt_from_parallel_axes_is_a_small_turn() {
        // One degree more of tilt about one line moves a unit axis by at most 2 sin(0.5 deg).
        let most = 2.0 * crate::det::sin(0.5_f64.to_radians()) + 1e-9;
        for against in [false, true] {
            for facing in [0.0, std::f64::consts::PI] {
                for turned in (0..360).step_by(15) {
                    let now = rows(about_z(f64::from(turned).to_radians()), about_x(facing));
                    let at = |degrees: i32| tilted(now, against, f64::from(degrees).to_radians());
                    for degrees in 1..179 {
                        for (a, b) in at(degrees).into_iter().zip(at(degrees + 1)) {
                            let moved = crate::vector::length([a[0] - b[0], a[1] - b[1], a[2] - b[2]]);
                            assert!(moved < most, "{against} {facing} {turned}, {degrees} deg: {moved}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_tilt_of_numbers_that_are_not_finite_has_no_turns() {
        let now = about_z(0.3);
        assert_eq!(tilt_turns(now, true, f64::NAN), None);
        assert_eq!(tilt_turns(now, true, f64::INFINITY), None);
        assert_eq!(tilt_turns([[f64::NAN; 3]; 3], true, 0.5), None);
    }
}

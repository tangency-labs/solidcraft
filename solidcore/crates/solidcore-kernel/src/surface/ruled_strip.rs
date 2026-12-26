//! The numbers a ruled strip along a chain of edges is checked and refined by, for the law
//! extension (a strip leaving the edges at a constant angle to their surface) and the ruled
//! surface it is built as. Each strip has an edge (its base curve) and a far edge, with one
//! parameter between them, joined by straight rulings.
//!
//! - The angle: the law extension's angle to the surface, `±`[`ANGLE_LIMIT`] (a right angle:
//!   perpendicular to the surface) at most, as the angle from the surface's normal a ruled
//!   surface takes ([`ruling_angle`]).
//! - Folding: where the far edge runs against the edge (or stands still), the rulings between
//!   have crossed and the strip overlaps itself ([`folds`], [`strip_folds`] at
//!   [`FOLD_SAMPLES`] parameters).
//! - Closeness: a free far edge is fitted to its rulings' ends; it strays when it passes more
//!   than a tolerance ([`far_tolerance`]) from them at any of [`STRAY_SAMPLES`] parameters
//!   ([`strays`]; sampled only, no whole-span bound: see its notes). The edge's spans are then
//!   halved ([`crate::nurbs::knots::span_midpoints`]), at most [`MAX_HALVINGS`] times.
//! - A straight strip whose corners leave no length along its edge ([`cut_away`]).
//! - Two strips that overlap at a corner ([`overlap`]) may both end where their rulings' ends meet
//!   ([`meeting`]): exactly the strips cut there when they lie in one plane ([`in_one_plane`]), and
//!   otherwise as far off the strips their rulings sweep as [`tilt`] measures.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use crate::geom::vector3d::Vec3;

/// The largest law-extension angle (radians, either way): a right angle, where the strip stands
/// along the surface's normal (a perpendicular extension). An angle past it within
/// [`ANGLE_ROUNDING`] (a right angle typed in degrees and converted) is taken as the right angle.
pub const ANGLE_LIMIT: f64 = std::f64::consts::FRAC_PI_2;

/// How far past [`ANGLE_LIMIT`] (radians) an angle is still taken as the right angle: the
/// rounding of a right angle converted from degrees, with room to spare.
pub const ANGLE_ROUNDING: f64 = 1e-12;

/// How near its rulings' ends a law strip's far edge passes, in parts of the body's size and the
/// strip's length together ([`far_tolerance`]).
pub const FAR_TOLERANCE: f64 = 1e-5;

/// Parameters along a strip, ends included, where [`strip_folds`] compares its far edge with
/// its edge.
pub const FOLD_SAMPLES: usize = 64;

/// Parameters along a free strip, ends included, where [`strays`] measures its far edge against
/// its rulings' ends.
pub const STRAY_SAMPLES: usize = 64;

/// Most rounds of halving a free strip's spans while its far edge strays.
pub const MAX_HALVINGS: usize = 6;

/// The angle from the surface's normal, turned away from the face, that a ruled surface takes
/// for a law extension at `angle` to the surface (0: tangent to it, positive toward the side the
/// face's normal points to): `π/2 − angle`. `None` for an angle that is not finite or lies past
/// `±`[`ANGLE_LIMIT`] by more than [`ANGLE_ROUNDING`]; within it, the right angle itself (0 or
/// `π` from the normal: along it, or against it).
#[must_use]
pub fn ruling_angle(angle: f64) -> Option<f64> {
    (angle.is_finite() && angle.abs() <= ANGLE_LIMIT + ANGLE_ROUNDING)
        .then(|| std::f64::consts::FRAC_PI_2 - angle.clamp(-ANGLE_LIMIT, ANGLE_LIMIT))
}

/// How near its rulings' ends the far edge of a law strip `length` long, on a body of `size`,
/// must pass: [`FAR_TOLERANCE`] of the two together.
#[must_use]
pub fn far_tolerance(size: f64, length: f64) -> f64 {
    FAR_TOLERANCE * (size + length)
}

/// Whether a strip folds where its edge runs along `along` and its far edge, at the same
/// parameter, along `far`: the far edge does not run forward with the edge (its tangent's
/// component along the edge's is not positive, past rounding), so the rulings there have
/// crossed. A tangent that is not a number folds.
#[must_use]
pub fn folds(along: Vec3, far: Vec3) -> bool {
    let ahead = far.dot(along).partial_cmp(&(1e-9 * along.length_squared()));
    ahead != Some(std::cmp::Ordering::Greater)
}

/// Whether a strip folds anywhere at [`FOLD_SAMPLES`] parameters `f` from 0 to 1, `at(f)`
/// giving its edge's and its far edge's tangents there ([`folds`]). `None` where `at` cannot
/// evaluate one.
pub fn strip_folds(mut at: impl FnMut(f64) -> Option<(Vec3, Vec3)>) -> Option<bool> {
    for i in 0..=FOLD_SAMPLES {
        let (along, far) = at(i as f64 / FOLD_SAMPLES as f64)?;
        if folds(along, far) {
            return Some(true);
        }
    }
    Some(false)
}

/// Whether a far edge strays more than `tol` from its rulings' ends at any of [`STRAY_SAMPLES`]
/// parameters `f` from 0 to 1, `at(f)` giving the far edge's point and the ruling's end there.
/// `None` where `at` cannot evaluate one, where a distance is not a number, or for a tolerance
/// that is not a finite, non-negative number: nothing is accepted that was not measured.
///
/// What `Some(false)` guarantees, and what it does not (a known limit, not a certificate):
/// - Guaranteed: at each of the `STRAY_SAMPLES + 1` parameters `f = i / STRAY_SAMPLES`
///   (`i = 0 ..= 64`) the far edge lies within `tol` of the ruling's end, every distance
///   measured finite. The law extension passes `tol` = [`far_tolerance`]
///   (`FAR_TOLERANCE · (size + length)`).
/// - Only sampled: between two of those parameters nothing is measured, so a far edge that
///   leaves `tol` and comes back between samples is not caught. This is no whole-span
///   enclosure (control-point, Bernstein or interval bound) of the deviation.
/// - Why: `at` gives points only, and the rulings' ends are the edge pushed along a direction
///   taken from its face's normal (an offset-like curve with no spline form here). Bounding the
///   gap between samples needs a bound on how fast those ends move, that is on the face's
///   curvature along the edge, which this function is not given. A hull bound on the fitted far
///   edge alone would not bound the difference.
/// - Exact strips (on planes, cylinders, cones) are built in closed form and never checked here.
pub fn strays(tol: f64, mut at: impl FnMut(f64) -> Option<(Vec3, Vec3)>) -> Option<bool> {
    if !(tol.is_finite() && tol >= 0.0) {
        return None;
    }
    for i in 0..=STRAY_SAMPLES {
        let (far, end) = at(i as f64 / STRAY_SAMPLES as f64)?;
        let off = (far - end).length();
        if !off.is_finite() {
            return None;
        }
        if off > tol {
            return Some(true);
        }
    }
    Some(false)
}

/// Whether two strips overlap at a corner, the one ending there with its edge along `along_a` and
/// its last ruling `ruling_a`, the other starting there along `along_b` with `ruling_b` (all unit):
/// each ruling leans over the other's edge, not away from it.
#[must_use]
pub fn overlap(along_a: Vec3, ruling_a: Vec3, along_b: Vec3, ruling_b: Vec3) -> bool {
    ruling_b.dot(along_a) - ruling_a.dot(along_b) < -1e-9
}

/// Whether four unit directions lie in one plane, that of the first two (which must not be
/// parallel).
#[must_use]
pub fn in_one_plane(dirs: [Vec3; 4]) -> bool {
    let [a, b, c, d] = dirs;
    a.cross(b)
        .unitize()
        .is_ok_and(|n| n.dot(c).abs() <= 1e-9 && n.dot(d).abs() <= 1e-9)
}

/// Most steps [`meeting`] takes.
pub const MEETING_STEPS: usize = 50;
/// The step of a curve's parameter its slope is read over ([`meeting`]).
const SLOPE_STEP: f64 = 1e-4;

/// Where the curve `first` (its parameter from 0 to 1), followed back from its end, meets
/// `second`, followed on from its start: both parameters and the point, midway between the two
/// where curves in space pass each other. Each step goes along both tangents to where they come
/// nearest, until neither parameter moves by more than 1e-9. Two curves that all but run along one
/// another meet as sharply as any, since nothing is held to a distance.
///
/// `None` where they don't meet so within their ends, run parallel, or can't be evaluated.
pub fn meeting(
    mut first: impl FnMut(f64) -> Option<Vec3>,
    mut second: impl FnMut(f64) -> Option<Vec3>,
) -> Option<(f64, f64, Vec3)> {
    let (mut s, mut t) = (1.0_f64, 0.0_f64);
    for _ in 0..MEETING_STEPS {
        let (p, u) = point_and_slope(&mut first, s)?;
        let (q, v) = point_and_slope(&mut second, t)?;
        let w = p - q;
        let (uu, uv, vv) = (u.dot(u), u.dot(v), v.dot(v));
        let (uw, vw) = (u.dot(w), v.dot(w));
        let den = uu * vv - uv * uv;
        if den.partial_cmp(&(1e-14 * uu * vv)) != Some(std::cmp::Ordering::Greater) {
            return None;
        }
        let (ds, dt) = ((uv * vw - vv * uw) / den, (uu * vw - uv * uw) / den);
        (s, t) = (s + ds, t + dt);
        if !((0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&t)) {
            return None;
        }
        if ds.abs().max(dt.abs()) <= 1e-9 {
            return Some((s, t, (first(s)? + second(t)?) * 0.5));
        }
    }
    None
}

/// A curve's point at `f` and its slope there, read over [`SLOPE_STEP`] towards its middle.
fn point_and_slope(at: &mut impl FnMut(f64) -> Option<Vec3>, f: f64) -> Option<(Vec3, Vec3)> {
    let h = if f > 0.5 { -SLOPE_STEP } else { SLOPE_STEP };
    let (p, q, r) = (at(f)?, at(f + h)?, at(f + 2.0 * h)?);
    Some((p, (q * 4.0 - p * 3.0 - r) * (0.5 / h)))
}

/// Parameters along a strip, ends included, where [`tilt`] measures it.
pub const TILT_SAMPLES: usize = 32;

/// How far a strip lies off the one its rulings sweep, `at(f)` giving the edge's point and the
/// ruling's end at the parameter `f` from 0 to 1, when its far edge runs over the rulings' ends from
/// the parameter `from` to `to` only, the edge's whole length still under it: every straight line
/// across it then leans a little from its ruling. `a` and `b` are the far edge's own ends.
///
/// The largest distance of its points to the swept strip, at [`TILT_SAMPLES`] + 1 lines across it
/// and four places on each: measured there only, not bounded between. `None` where `at` can't
/// evaluate one or a distance is not a number.
pub fn tilt(
    mut at: impl FnMut(f64) -> Option<(Vec3, Vec3)>,
    [from, to]: [f64; 2],
    [a, b]: [Vec3; 2],
) -> Option<f64> {
    let mut worst = 0.0_f64;
    for i in 0..=TILT_SAMPLES {
        let f = i as f64 / TILT_SAMPLES as f64;
        let over = from + (to - from) * f;
        let edge = at(f)?.0;
        let far = match i {
            0 => a,
            TILT_SAMPLES => b,
            _ => at(over)?.1,
        };
        for v in [0.25, 0.5, 0.75, 1.0] {
            let point = edge + (far - edge) * v;
            // The swept strip's nearest point, from the one as far across, a few steps along both
            // of its directions.
            let (mut s, mut t) = (f + (over - f) * v, v);
            for _ in 0..4 {
                let h = if s > 0.5 { -1e-6 } else { 1e-6 };
                let ((p, q), (p1, q1)) = (at(s)?, at(s + h)?);
                let on = p + (q - p) * t;
                let (u, w) = ((p1 + (q1 - p1) * t - on) * (1.0 / h), q - p);
                let r = point - on;
                let (uu, uw, ww) = (u.dot(u), u.dot(w), w.dot(w));
                let den = uu * ww - uw * uw;
                if den.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                    return None;
                }
                let (ur, wr) = (u.dot(r), w.dot(r));
                s = (s + (ww * ur - uw * wr) / den).clamp(0.0, 1.0);
                t = (t + (uu * wr - uw * ur) / den).clamp(0.0, 1.0);
            }
            let (p, q) = at(s)?;
            let off = (point - (p + (q - p) * t)).length();
            if !off.is_finite() {
                return None;
            }
            worst = worst.max(off);
        }
    }
    Some(worst)
}

/// The next, longer length tried for an extension up to a target that it missed, short of any
/// that was too long: twice `length` (a caller holds it under its longest).
#[must_use]
pub fn doubled_length(length: f64) -> f64 {
    2.0 * length
}

/// The next, shorter length tried for a strip up to a target while it folds: half of `length`.
#[must_use]
pub fn halved_length(length: f64) -> f64 {
    0.5 * length
}

/// The length halfway between a strip `lo` long that the target missed and one `hi` long that
/// folded, tried next; halved first, so lengths near the largest finite number do not overflow.
#[must_use]
pub fn length_between(lo: f64, hi: f64) -> f64 {
    0.5 * lo + 0.5 * hi
}

/// Whether a straight strip's far edge, from corner to corner (`step`), leaves no more than
/// `eps` along its edge's direction `direction`: the corners have cut the strip away.
#[must_use]
pub fn cut_away(step: Vec3, direction: Vec3, eps: f64) -> bool {
    step.dot(direction) <= eps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_6};

    #[test]
    fn the_ruling_angle_is_measured_from_the_normal() {
        assert_eq!(ruling_angle(0.0), Some(FRAC_PI_2));
        assert_eq!(ruling_angle(FRAC_PI_6), Some(FRAC_PI_2 - FRAC_PI_6));
        assert_eq!(ruling_angle(-FRAC_PI_3), Some(FRAC_PI_2 + FRAC_PI_3));
        // A right angle stands along the normal, either way: perpendicular to the surface.
        assert_eq!(ruling_angle(FRAC_PI_2), Some(0.0));
        assert_eq!(ruling_angle(-FRAC_PI_2), Some(std::f64::consts::PI));
        assert_eq!(ruling_angle(90f64.to_radians() + 1e-15), Some(0.0));
        for a in [
            FRAC_PI_2 + 1e-6,
            -FRAC_PI_2 - 1e-6,
            2.0,
            f64::NAN,
            f64::INFINITY,
        ] {
            assert_eq!(ruling_angle(a), None, "{a}");
        }
    }

    #[test]
    fn the_far_tolerance_grows_with_size_and_length() {
        assert_eq!(far_tolerance(10.0, 5.0), FAR_TOLERANCE * 15.0);
        assert!((far_tolerance(10.0, 5.0) - 1.5e-4).abs() < 1e-18);
    }

    #[test]
    fn a_far_edge_running_against_its_edge_folds() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        assert!(!folds(x, x));
        assert!(!folds(x, Vec3::new(0.5, 3.0, 0.0)));
        assert!(folds(x, Vec3::new(-0.5, 3.0, 0.0)));
        assert!(folds(x, Vec3::new(0.0, 0.0, 0.0)));
        assert!(folds(x, Vec3::new(f64::NAN, 0.0, 0.0)));
    }

    /// A quarter arc of radius 10 (tangent 10 (−sin φ, cos φ) per unit of φ = f π/2), its rulings
    /// leaning in 60° over a length `l`: the far edge is the arc of radius 10 − l sin 60°, which
    /// runs backward past l = 10 / sin 60° = 11.547 (its rulings cross on the axis).
    #[test]
    fn an_arc_leaning_in_folds_past_its_axis() {
        let strip = |l: f64| {
            let r = 10.0 - l * det::sin(FRAC_PI_3);
            strip_folds(|f| {
                let phi = f * FRAC_PI_2;
                let t = Vec3::new(-det::sin(phi), det::cos(phi), 0.0);
                Some((t * 10.0, t * r))
            })
        };
        assert_eq!(strip(5.0), Some(false));
        assert_eq!(strip(11.5), Some(false));
        assert_eq!(strip(11.6), Some(true));
        assert_eq!(strip(15.0), Some(true));
        assert_eq!(strip_folds(|_| None), None);
    }

    /// A far edge 1e-4 off its rulings' ends in the middle only (f = 1/2): it strays past 5e-5,
    /// not past 2e-4.
    #[test]
    fn a_far_edge_strays_where_it_passes_beyond_the_tolerance() {
        let at = |f: f64| {
            let off = if f == 0.5 { 1e-4 } else { 0.0 };
            Some((Vec3::new(f, off, 0.0), Vec3::new(f, 0.0, 0.0)))
        };
        assert_eq!(strays(5e-5, at), Some(true));
        assert_eq!(strays(2e-4, at), Some(false));
        assert_eq!(strays(1.0, |_| None), None);
    }

    /// A distance that is not a number (a NaN point), or a tolerance that is not a finite,
    /// non-negative number, is no measurement: `None`, never an accepted far edge. A tolerance of
    /// 0 still accepts a far edge exactly on its rulings' ends.
    #[test]
    fn a_far_edge_not_measured_is_not_accepted() {
        let on = |f: f64| Some((Vec3::new(f, 0.0, 0.0), Vec3::new(f, 0.0, 0.0)));
        let nan = |f: f64| Some((Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(f, 0.0, 0.0)));
        assert_eq!(strays(1.0, nan), None);
        for tol in [f64::NAN, f64::INFINITY, -1.0] {
            assert_eq!(strays(tol, on), None, "{tol}");
        }
        assert_eq!(strays(0.0, on), Some(false));
    }

    /// Halved: 2000 → 1000; between 7.8125 and 15.625: 11.71875 (all exact in binary); between
    /// 1e308 and 1.6e308, whose sum overflows: 1.3e308.
    #[test]
    fn lengths_are_halved_and_bisected() {
        assert_eq!(halved_length(2000.0), 1000.0);
        assert_eq!(length_between(7.8125, 15.625), 11.71875);
        assert!((length_between(1e308, 1.6e308) / 1.3e308 - 1.0).abs() < 1e-15);
    }

    /// Two edges along X and, turned by `a` to the left, on from there; rulings to the left overlap,
    /// to the right they don't, and rulings that agree do neither.
    #[test]
    fn strips_overlap_on_the_inside_of_a_corner() {
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        for a in [1e-6_f64, 0.1, 1.5] {
            let along = Vec3::new(det::cos(a), det::sin(a), 0.0);
            let left = Vec3::new(-det::sin(a), det::cos(a), 0.0);
            assert!(overlap(x, y, along, left), "{a}");
            assert!(!overlap(x, y * -1.0, along, left * -1.0), "{a}");
        }
        assert!(!overlap(x, y, x, y));
        assert!(in_one_plane([x, y, x + y, x - y]));
        assert!(!in_one_plane([x, y, x, Vec3::new(0.0, 1.0, 1e-6)]));
        assert!(!in_one_plane([x, x, x, y]));
    }

    /// The line y = 1 to (0, 1), 10 long, and the line that starts at (-a, 1), where a = sin(turn),
    /// 1 to the left of an edge turned by `turn`: they cross at x = -tan(turn / 2), at every turn
    /// from a hundred-thousandth of a radian up. A line beside the first crosses it nowhere, nor
    /// does one that starts past it.
    #[test]
    fn far_edges_meet_at_the_bisector_however_blunt_the_corner() {
        let first = |f: f64| Some(Vec3::new(10.0 * f - 10.0, 1.0, 0.0));
        for turn in [1e-5_f64, 1e-3, 0.02, 0.5, 1.5] {
            let (c, s) = (det::cos(turn), det::sin(turn));
            let second = |f: f64| Some(Vec3::new(10.0 * f * c - s, 10.0 * f * s + c, 0.0));
            let back = det::tan(turn / 2.0);
            let (f, g, p) = meeting(first, second).unwrap();
            assert!(
                (p - Vec3::new(-back, 1.0, 0.0)).length() < 1e-8,
                "{turn}: {p:?}"
            );
            assert!((10.0 * (1.0 - f) - back).abs() < 1e-8, "{turn}: {f}");
            assert!((10.0 * g - back).abs() < 1e-8, "{turn}: {g}");
        }
        let beside = |f: f64| Some(Vec3::new(10.0 * f, 2.0, 0.0));
        assert_eq!(meeting(first, beside), None);
        let past = |f: f64| Some(Vec3::new(1.0 + f, 1.0 + f, 0.0));
        assert_eq!(meeting(first, past), None);
        assert_eq!(meeting(first, |_| None), None);
    }

    /// The edge (t, 0, 0) with rulings to (t, 1, t) sweeps z = x y. With its far edge over the first
    /// nine tenths only, the line across it at t runs from (t, 0, 0) to (0.9 t, 1, 0.9 t), 0.1 t v
    /// (1 - v) under that surface: most at its last line's middle, 0.025 along z and
    /// 0.025 / √(1 + 0.95² + 0.5²) = 0.017038 square to it. Over all of it, it lies on it.
    #[test]
    fn a_strip_over_part_of_its_rulings_is_as_far_off_as_its_lines_lean() {
        let at = |t: f64| Some((Vec3::new(t, 0.0, 0.0), Vec3::new(t, 1.0, t)));
        let off = tilt(
            at,
            [0.0, 0.9],
            [Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.9, 1.0, 0.9)],
        )
        .unwrap();
        assert!((off - 0.017038).abs() < 2e-4, "{off}");
        let on = tilt(
            at,
            [0.0, 1.0],
            [Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 1.0)],
        )
        .unwrap();
        assert!(on < 1e-12, "{on}");
        assert_eq!(
            tilt(|_| None, [0.0, 1.0], [Vec3::new(0.0, 0.0, 0.0); 2]),
            None
        );
    }

    #[test]
    fn corners_meeting_past_each_other_cut_a_strip_away() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        assert!(!cut_away(Vec3::new(2.0, 1.0, 0.0), x, 1e-9));
        assert!(cut_away(Vec3::new(0.0, 1.0, 0.0), x, 1e-9));
        assert!(cut_away(Vec3::new(-2.0, 0.0, 0.0), x, 1e-9));
    }
}

//! The numbers a ruled strip along a chain of edges is checked and refined by, for the law
//! extension (a strip leaving the edges at a constant angle to their surface) and the ruled
//! surface it is built as. Each strip has an edge (its base curve) and a far edge, with one
//! parameter between them, joined by straight rulings.
//!
//! - The angle: the law extension's angle to the surface, `±`[`ANGLE_LIMIT`] (a right angle:
//!   perpendicular to the surface) at most, as the angle from the surface's normal a ruled
//!   surface takes ([`ruling_angle`]).
//! - Turning back: a flat strip whose rulings all run one way folds, however narrow it is, where
//!   its edge turns round against that way's side ([`turns_back`]).
//! - Folding: where the far edge runs against the edge (or stands still), the rulings between
//!   have crossed and the strip overlaps itself ([`folds`], [`strip_folds`] at
//!   [`FOLD_SAMPLES`] parameters).
//! - Closeness: a free far edge is fitted to its rulings' ends; it strays when it passes more
//!   than a tolerance ([`far_tolerance`]) from them at any of [`STRAY_SAMPLES`] parameters
//!   ([`strays`]; sampled only, no whole-span bound: see its notes). The edge's spans are then
//!   halved ([`crate::nurbs::knots::span_midpoints`]), at most [`MAX_HALVINGS`] times.
//! - A straight strip whose corners leave no length along its edge ([`cut_away`]).
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use crate::eval::query::{bezier_spans, halves};
use crate::eval::vec::VecExt;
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

/// Most halvings of one Bézier piece of an edge in [`turns_back`]: past them a piece is as good as
/// its two ends.
const TURN_HALVINGS: u32 = 48;
/// The part of the tolerance a piece may run back unread in [`turns_back`].
const TURN_UNREAD: f64 = 1.0 / 64.0;

/// Whether the edge of a flat strip turns back by more than `tol`, so that the strip, its rulings
/// all along `direction`, lies on itself from there on. The rulings sweep the strip's plane
/// sideways as the edge runs, one way until the edge runs along them; past that they come back
/// over the part already swept, whatever the strip's width. False too where the edge and
/// `direction` lie in no one plane (within `tol`: such a strip bends with its edge, as a wall
/// does). The edge is the B-spline on `knots` with homogeneous control points `ctrl` over
/// `[t0, t1]`; `None` where it is not a valid one or a direction has no length.
///
/// Read on the edge's Bézier pieces, not at samples. Where the control points of a piece run one
/// way sideways, so does the piece (it crosses no line more often than they do, its weights being
/// positive), and its ends say how far. Any other piece is halved until it does, or until its
/// control points span no more than [`TURN_UNREAD`] of `tol`: that much of a turn goes unread.
pub fn turns_back(
    knots: &[f64],
    ctrl: &[[f64; 4]],
    range: [f64; 2],
    direction: Vec3,
    tol: f64,
) -> Option<bool> {
    let along = direction.normalized()?;
    let pieces: Vec<Vec<[f64; 4]>> = bezier_spans(knots, ctrl, range)?
        .into_iter()
        .map(|(_, piece)| piece)
        .collect();
    let place = |h: &[f64; 4]| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
    let start = place(pieces.first()?.first()?);
    // How far beside the first ruling's line each point lies, and which way.
    let beside = |h: &[f64; 4]| {
        let from = place(h) - start;
        from - along * from.dot(along)
    };
    let farthest = pieces
        .iter()
        .flatten()
        .map(beside)
        .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))?;
    let Some(side) = farthest.normalized().filter(|_| farthest.length() > tol) else {
        return Some(false);
    };
    let off = |h: &[f64; 4]| {
        let b = beside(h);
        (b - side * b.dot(side)).length()
    };
    let mut left: Vec<(Vec<[f64; 4]>, u32)> = pieces.iter().map(|c| (c.clone(), 0)).collect();
    while let Some((c, depth)) = left.pop() {
        if [c.first()?, c.last()?].into_iter().any(|h| off(h) > tol) {
            return Some(false);
        }
        if depth < TURN_HALVINGS && c.iter().any(|h| off(h) > tol) {
            let (a, b) = halves(&c);
            left.extend([(b, depth + 1), (a, depth + 1)]);
        }
    }
    // The farthest the edge has come each way, and whether it has come back from there.
    let (mut low, mut high) = (0.0_f64, 0.0_f64);
    let (mut rises, mut falls) = (false, false);
    let mut left: Vec<(Vec<[f64; 4]>, u32)> = pieces.into_iter().rev().map(|c| (c, 0)).collect();
    while let Some((c, depth)) = left.pop() {
        let across: Vec<f64> = c.iter().map(|h| beside(h).dot(side)).collect();
        let runs = |way: f64| {
            across
                .iter()
                .zip(across.iter().skip(1))
                .all(|(a, b)| (b - a) * way >= 0.0)
        };
        let least = across.iter().copied().fold(f64::INFINITY, f64::min);
        let most = across.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let unread = most - least <= TURN_UNREAD * tol;
        if depth < TURN_HALVINGS && !unread && !runs(1.0) && !runs(-1.0) {
            let (a, b) = halves(&c);
            left.extend([(b, depth + 1), (a, depth + 1)]);
            continue;
        }
        let end = *across.last()?;
        (low, high) = (low.min(end), high.max(end));
        rises |= end - low > tol;
        falls |= high - end > tol;
        if rises && falls {
            return Some(true);
        }
    }
    Some(false)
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

    /// Whether an arc of radius 10 from 0 to `end` degrees in the plane z = 3, in six exact pieces,
    /// turns back beside `direction`.
    fn arc(end: f64, direction: Vec3) -> Option<bool> {
        let half = end.to_radians() / 12.0;
        let w = det::cos(half);
        let mut ctrl = Vec::new();
        for i in 0..=12 {
            let t = half * f64::from(i);
            // The points between the pieces' ends stand where the tangents there meet.
            let (r, w) = if i % 2 == 0 {
                (10.0, 1.0)
            } else {
                (10.0 / w, w)
            };
            ctrl.push([r * det::cos(t) * w, r * det::sin(t) * w, 3.0 * w, w]);
        }
        let mut knots = vec![0.0];
        for i in 0..=6 {
            knots.extend([f64::from(i); 2]);
        }
        knots.push(6.0);
        turns_back(&knots, &ctrl, [0.0, 6.0], direction, 1e-5)
    }

    /// #41874: past 90 degrees an arc comes back in y, so a strip along x lies on itself there. By
    /// 0.1 degree past it, the edge comes back 10 (1 - cos 0.1°) = 1.5e-5.
    #[test]
    fn an_arc_past_a_quarter_turns_back_along_x() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        for end in [1.0, 60.0, 85.0, 90.0, 90.001, 90.08] {
            assert_eq!(arc(end, x), Some(false), "{end}");
        }
        for end in [90.1, 95.0, 120.0, 180.0, 270.0, 360.0] {
            for direction in [x, x * -7.0] {
                assert_eq!(arc(end, direction), Some(true), "{end}");
            }
        }
        // Along y an arc from 0 turns back past a half turn; out of its plane it never does.
        let y = Vec3::new(0.0, 1.0, 0.0);
        assert_eq!(arc(179.0, y), Some(false));
        assert_eq!(arc(181.0, y), Some(true));
        for direction in [Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.5)] {
            assert_eq!(arc(270.0, direction), Some(false));
        }
        assert_eq!(arc(120.0, Vec3::new(0.0, 0.0, 0.0)), None);
        assert_eq!(turns_back(&[], &[], [0.0, 1.0], x, 1e-5), None);
        let line = [[0.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]];
        for knots in [[0.0, 0.0, 1.0, 0.5], [0.0, 0.0, 1.0, f64::NAN]] {
            assert_eq!(turns_back(&knots, &line, [0.0, 1.0], x, 1e-5), None);
        }
    }

    /// The Bézier cubic (10 t, c0 t + c1 t² + c2 t³) as one span, turned back beside x or not.
    fn cubic(c: [f64; 3], tol: f64) -> Option<bool> {
        let ys = [
            0.0,
            c[0] / 3.0,
            (2.0 * c[0] + c[1]) / 3.0,
            c[0] + c[1] + c[2],
        ];
        let ctrl: Vec<[f64; 4]> = (0..4)
            .zip(ys)
            .map(|(i, y)| [10.0 * f64::from(i) / 3.0, y, 0.0, 1.0])
            .collect();
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        turns_back(&knots, &ctrl, [0.0, 1.0], Vec3::new(1.0, 0.0, 0.0), tol)
    }

    /// A line has one way to run, and one along its rulings sweeps nothing; a wave that keeps
    /// rising does not turn back, one that dips does, however short the dip.
    #[test]
    fn a_wave_turns_back_only_where_it_dips() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        let line = |d: Vec3| {
            let ctrl = [[0.0, 0.0, 0.0, 1.0], [d.x, d.y, d.z, 1.0]];
            turns_back(&[0.0, 0.0, 1.0, 1.0], &ctrl, [0.0, 1.0], x, 1e-9)
        };
        assert_eq!(line(Vec3::new(1.0, 2.0, 0.0)), Some(false));
        assert_eq!(line(x), Some(false));
        // The height's slope 1000 ((t - a)² - h²) is below zero only within h of a: there it dips by
        // 1000 · 4 h³ / 3. With + h² it never does.
        for a in [33.0 / 64.0, 0.3, 0.77] {
            for h in [0.1_f64, 0.006, 0.001] {
                let dip = 4000.0 * h * h * h / 3.0;
                let wave = |sign: f64, tol: f64| {
                    let c0 = 1000.0 * (a * a + sign * h * h);
                    cubic([c0, -1000.0 * a, 1000.0 / 3.0], tol)
                };
                assert_eq!(wave(-1.0, 0.95 * dip), Some(true), "{a} {h}");
                assert_eq!(wave(-1.0, 1.05 * dip), Some(false), "{a} {h}");
                assert_eq!(wave(1.0, 1e-9), Some(false), "{a} {h}");
            }
        }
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

    #[test]
    fn corners_meeting_past_each_other_cut_a_strip_away() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        assert!(!cut_away(Vec3::new(2.0, 1.0, 0.0), x, 1e-9));
        assert!(cut_away(Vec3::new(0.0, 1.0, 0.0), x, 1e-9));
        assert!(cut_away(Vec3::new(-2.0, 0.0, 0.0), x, 1e-9));
    }
}

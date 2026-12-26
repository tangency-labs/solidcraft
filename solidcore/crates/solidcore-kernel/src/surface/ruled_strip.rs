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
//! - The widest strip: how wide a strip may be before it folds ([`fold_limit`]), and whether a
//!   flat one runs into itself further along ([`flat_strip_crosses`]).
//! - A straight strip whose corners leave no length along its edge ([`cut_away`]).
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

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

/// Parameters in each span of an edge, ends included, where [`fold_limit`] reads its bend.
pub const BEND_SAMPLES: usize = 16;

/// Rounds of narrowing down the tightest bend between two of [`BEND_SAMPLES`]' parameters.
const BEND_ROUNDS: usize = 14;

/// How wide a strip may be where its edge runs along `along` and its unit ruling turns by `turn`
/// (both by one parameter): at the width `w` the far edge runs along `along + w turn`, and the
/// strip folds there once that no longer runs forward with the edge ([`folds`]). Infinite where
/// the rulings spread or keep their distance.
#[must_use]
pub fn unfolded_width(along: Vec3, turn: Vec3) -> f64 {
    let closing = -turn.dot(along);
    if closing > 0.0 {
        along.length_squared() / closing
    } else {
        f64::INFINITY
    }
}

/// The widest strip an edge takes before it folds ([`unfolded_width`]) and the parameter where
/// the edge bends that tightly; an infinite width where the rulings close in nowhere. `spans`
/// are the edge's parameter spans, `along(t)` its tangent (by its parameter) and `ruling(t)` its
/// unit ruling at `t`. `None` where one cannot be evaluated.
///
/// Each span is read on its own, just inside its ends: the curvature may jump from one to the
/// next, and a cubic's is often tightest there. Sampled, not a certificate: a bend that is tight
/// between two neighbouring parameters only is missed.
pub fn fold_limit(
    spans: &[(f64, f64)],
    mut along: impl FnMut(f64) -> Option<Vec3>,
    mut ruling: impl FnMut(f64) -> Option<Vec3>,
) -> Option<(f64, f64)> {
    let mut least = (f64::INFINITY, spans.first().map_or(0.0, |s| s.0));
    for &(from, to) in spans {
        let inset = (to - from) * 1e-6;
        let (a, b) = (from + inset, to - inset);
        let h = (b - a) * 1e-5;
        let mut width = |t: f64| {
            let (t0, t1) = ((t - h).max(a), (t + h).min(b));
            let turn = (ruling(t1)? - ruling(t0)?) * (1.0 / (t1 - t0));
            Some(unfolded_width(along(t)?, turn))
        };
        let step = (b - a) / BEND_SAMPLES as f64;
        let mut here = (f64::INFINITY, a);
        for i in 0..=BEND_SAMPLES {
            let t = (a + step * i as f64).min(b);
            let w = width(t)?;
            if w < here.0 {
                here = (w, t);
            }
        }
        if here.0 * 0.5 >= least.0 {
            continue;
        }
        let (mut lo, mut hi) = ((here.1 - step).max(a), (here.1 + step).min(b));
        for _ in 0..BEND_ROUNDS {
            let third = (hi - lo) / 3.0;
            let (m0, m1) = (lo + third, hi - third);
            let (w0, w1) = (width(m0)?, width(m1)?);
            for found in [(w0, m0), (w1, m1)] {
                if found.0 < here.0 {
                    here = found;
                }
            }
            if w0 < w1 {
                hi = m1;
            } else {
                lo = m0;
            }
        }
        if here.0 < least.0 {
            least = here;
        }
    }
    Some(least)
}

/// Whether a flat strip runs into itself: `edge` and `far` the points of its edge and of its far
/// edge at the same parameters, `along` and `across` two directions its plane holds (the edge's
/// and a ruling's). Its outline (the edge, the last ruling, the far edge back, the first ruling)
/// crosses itself where two pieces pass more than `tol` through each other; pieces that only
/// meet or touch do not count, so neither does a closed edge's strip along the ruling where it
/// starts and ends.
#[must_use]
pub fn flat_strip_crosses(
    edge: &[Vec3],
    far: &[Vec3],
    along: Vec3,
    across: Vec3,
    tol: f64,
) -> bool {
    let (Some(&o), Some(x)) = (edge.first(), along.normalized()) else {
        return false;
    };
    let Some(y) = (across - x * across.dot(x)).normalized() else {
        return false;
    };
    let mut outline: Vec<[f64; 2]> = edge
        .iter()
        .chain(far.iter().rev())
        .map(|p| [(*p - o).dot(x), (*p - o).dot(y)])
        .collect();
    outline.extend(outline.first().copied());
    let mut pieces: Vec<([f64; 2], [f64; 2])> = outline
        .iter()
        .zip(outline.iter().skip(1))
        .map(|(a, b)| (*a, *b))
        .collect();
    pieces.sort_by(|a, b| a.0[0].min(a.1[0]).total_cmp(&b.0[0].min(b.1[0])));
    // How far `p` lies to the left of the line from `a` to `b`.
    let left = |(a, b): ([f64; 2], [f64; 2]), p: [f64; 2]| {
        let d = [b[0] - a[0], b[1] - a[1]];
        let length = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if length > 0.0 {
            (d[0] * (p[1] - a[1]) - d[1] * (p[0] - a[0])) / length
        } else {
            0.0
        }
    };
    let parted = |line: ([f64; 2], [f64; 2]), piece: ([f64; 2], [f64; 2])| {
        let (d0, d1) = (left(line, piece.0), left(line, piece.1));
        (d0 > tol && d1 < -tol) || (d0 < -tol && d1 > tol)
    };
    pieces.iter().enumerate().any(|(i, &p)| {
        let end = p.0[0].max(p.1[0]);
        pieces
            .iter()
            .skip(i + 1)
            .take_while(|q| q.0[0].min(q.1[0]) <= end)
            .any(|&q| parted(p, q) && parted(q, p))
    })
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

    /// A parabola y = c x² (tightest at its foot, radius 1/(2c)) with rulings along its normal
    /// on the inside: a strip up to that radius wide does not fold, read in one span whose
    /// middle is off the foot or in two that meet there. On the outside the rulings spread.
    #[test]
    fn a_parabola_takes_a_strip_as_wide_as_its_tightest_bend() {
        let c = 0.12;
        let along = |x: f64| Some(Vec3::new(1.0, 2.0 * c * x, 0.0));
        let inward = |x: f64| Vec3::new(-2.0 * c * x, 1.0, 0.0).normalized();
        for spans in [vec![(-10.0, 7.3)], vec![(-10.0, 0.0), (0.0, 7.3)]] {
            let (w, x) = fold_limit(&spans, along, inward).unwrap();
            assert!((w - 1.0 / (2.0 * c)).abs() < 1e-5, "{spans:?}: {w}");
            assert!(x.abs() < 1e-2, "{spans:?}: {x}");
            let outward = |x: f64| inward(x).map(|n| n * -1.0);
            assert_eq!(fold_limit(&spans, along, outward).unwrap().0, f64::INFINITY);
        }
        assert_eq!(fold_limit(&[(0.0, 1.0)], along, |_| None), None);
    }

    /// An arc of radius 10 whose rulings lean in 60°: 10 / sin 60° wide, as
    /// `an_arc_leaning_in_folds_past_its_axis` finds by trying widths. A straight run beside it
    /// sets no limit, and the corner between the two is not read as a bend.
    #[test]
    fn an_arc_s_limit_is_where_its_rulings_cross() {
        let (s, k) = (det::sin(FRAC_PI_3), det::cos(FRAC_PI_3));
        let turned = |t: f64| (det::sin(t * FRAC_PI_2), det::cos(t * FRAC_PI_2));
        let along = |t: f64| {
            let (sn, cs) = turned(t);
            Some(if t < 1.0 {
                Vec3::new(-sn, cs, 0.0) * (10.0 * FRAC_PI_2)
            } else {
                Vec3::new(1.0, 0.0, 0.0)
            })
        };
        let ruling = |t: f64| {
            let (sn, cs) = turned(t);
            Some(if t < 1.0 {
                Vec3::new(-cs * s, -sn * s, k)
            } else {
                Vec3::new(0.0, 0.0, 1.0)
            })
        };
        let (w, t) = fold_limit(&[(0.0, 1.0), (1.0, 2.0)], along, ruling).unwrap();
        assert!((w - 10.0 / s).abs() < 1e-6, "{w}");
        assert!(t < 1.0);
    }

    /// A strip inside a horseshoe of radius 10 whose legs lean in to a neck 8 wide: 3 wide it
    /// stays clear of the other leg, 5 wide the two run through each other at the neck. A full
    /// circle's strip only touches itself along the ruling it starts and ends on.
    #[test]
    fn a_horseshoe_s_strip_crosses_itself_at_the_neck() {
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let circle = |r: f64, open: f64| -> Vec<Vec3> {
            let turn = 2.0 * std::f64::consts::PI - 2.0 * open;
            (0..=200)
                .map(|i| {
                    let a = open + turn * f64::from(i) / 200.0;
                    Vec3::new(r * det::cos(a), r * det::sin(a), 0.0)
                })
                .collect()
        };
        // Half the neck, 4, is 10 sin(open) at the arc's ends; a leg runs on from each.
        let open = det::atan2(4.0, 84f64.sqrt());
        let horseshoe = |w: f64| {
            let mut p = circle(10.0 - w, open);
            let leg = |y: f64| Vec3::new(20.0, y, 0.0);
            p.insert(0, leg(4.0 - w));
            p.push(leg(w - 4.0));
            p
        };
        let crosses = |w: f64| flat_strip_crosses(&horseshoe(0.0), &horseshoe(w), x, y, 1e-6);
        assert!(!crosses(3.0));
        assert!(crosses(5.0));
        for w in [3.0, -3.0] {
            assert!(!flat_strip_crosses(
                &circle(10.0, 0.0),
                &circle(10.0 - w, 0.0),
                x,
                y,
                1e-6
            ));
        }
        assert!(!flat_strip_crosses(&[], &[], x, y, 1e-6));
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

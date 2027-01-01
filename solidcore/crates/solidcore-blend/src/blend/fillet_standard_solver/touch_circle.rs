//! A variable round as the union of its balls (opt-in, not upstream): the knots where a
//! round's curves turn.
//!
//! Not in the pinned upstream: the SolidCraft fork's `source/SMLib/src/SmFilletSection.cpp`
//! (`sm_FilletCurveCorners`, from tangency-labs/smlib@6eecf04), called by
//! `SmGnSectionFSG::CircleSurface`, the fork's circular section (WR-685, #2250).
//!
//! | Rust                      | Fork (`SmFilletSection.cpp`) |
//! |---------------------------|------------------------------|
//! | [`fillet_curve_corners`]  | `sm_FilletCurveCorners`      |
//!
//! Deviations: the out-param `rCorners` is a return value. Every loop is bounded by the
//! rails' knots.

use crate::blend::fillet_standard_solver::p2::CircleBall;
use crate::error::blend::trace::defect;
use crate::error::Result;
use crate::intersect::surface_intersector::p1::TsectPnt;
use crate::math::{Vec3, EFF_ZERO_SQ, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve::BSplineCurve;

const OP_CORNERS: &str = "blend::fillet_standard_solver::touch_circle::fillet_curve_corners";

/// Position and first derivative of `c` at `t`.
fn pv(c: &BSplineCurve, t: f64, from_left: bool) -> Result<(Vec3, Vec3)> {
    let v = c.evaluate(t, 1, from_left, false)?;
    match *v.as_slice() {
        [p, d, ..] => Ok((p, d)),
        _ => Err(defect(
            OP_CORNERS,
            "an evaluation asked for one derivative returns the point and the derivative",
        )),
    }
}

/// `sm_FilletCurveCorners`: the interior knots of the first rail, ascending, where the
/// centre line or a rail turns, its tangents before and after the knot differing by more
/// than `ang_tol_rad`. The three curves share their knots; a turn comes from a corner in
/// the radius.
///
/// # Errors
///
/// Those of `GetKnots`, `Evaluate` and `AngleBetween`.
pub fn fillet_curve_corners(
    center_line: &BSplineCurve,
    rail1: &BSplineCurve,
    rail2: &BSplineCurve,
    ang_tol_rad: f64,
) -> Result<Vec<f64>> {
    let mut corners = Vec::new();
    let (knots, _) = rail1.knots(None)?;
    let ivl = rail1.natural_interval();
    let tol = EFF_ZERO_SQRT * (1.0 + ivl.min().abs() + ivl.max().abs());
    let curves = [center_line, rail1, rail2];
    let mut previous: Option<f64> = None;
    for &knot in &knots {
        let repeated = previous == Some(knot);
        previous = Some(knot);
        if repeated || knot < ivl.min() + tol || knot > ivl.max() - tol {
            continue;
        }
        let mut corner = false;
        for c in curves {
            if corner {
                break;
            }
            if !c.natural_interval().contains_value(knot, 0.0) {
                continue;
            }
            let (_, before) = pv(c, knot, false)?;
            let (_, after) = pv(c, knot, true)?;
            if before.length_squared() < EFF_ZERO_SQ || after.length_squared() < EFF_ZERO_SQ {
                continue;
            }
            if before.angle_between(after)? > ang_tol_rad {
                corner = true;
            }
        }
        if corner {
            corners.push(knot);
        }
    }
    Ok(corners)
}

/// The first rail's interior knots, ascending, where a round has a corner: where one of its
/// three curves turns ([`fillet_curve_corners`], the fork's test), and, not the fork's, where
/// its radius law has a corner, however little the curves turn there. The law knows its corners
/// ([`FilletLaw::corner_parameters`]) and the trace puts a station on each, whose
/// `curve_parameter` is the rails' knot. A corner under the angle tolerance (half a degree at
/// most) was taken for a smooth knot, and the round was built smoothly across it, off its balls
/// by up to the slope's jump times a share of the span.
///
/// One piece of a round between its law's corners ([`LawBall::span`]) has none inside it, so
/// only its curves are looked at. A law fitted along its edge's arc length has none either
/// ([`FilletLaw::joins_smoothly`]): where the slopes at its knots differ it is by rounding, and a
/// round split at such knots, hundred-thousandths of the edge apart, can come out off its own
/// edges. Each such knot is counted ([`smooth_law_knots_found`]), and the round is split there
/// unless [`with_smooth_laws_whole`] runs. Under [`with_law_corners_as_before`], only the curves are
/// looked at for any round, as before; each corner found through the law alone is counted
/// ([`law_only_corners_found`]).
///
/// # Errors
///
/// Those of [`fillet_curve_corners`] and `GetKnots`.
///
/// [`FilletLaw::corner_parameters`]: crate::blend::fillet_law::FilletLaw::corner_parameters
/// [`FilletLaw::joins_smoothly`]: crate::blend::fillet_law::FilletLaw::joins_smoothly
/// [`LawBall::span`]: crate::blend::fillet_standard_solver::p2::LawBall::span
pub fn round_corners(
    center_line: &BSplineCurve,
    rail1: &BSplineCurve,
    rail2: &BSplineCurve,
    points: &[TsectPnt],
    ball: &CircleBall,
) -> Result<Vec<f64>> {
    let mut corners =
        fillet_curve_corners(center_line, rail1, rail2, corner_angle(ball.ang_tol_rad))?;
    if law_corners_as_before() {
        return Ok(corners);
    }
    let Some(law) = ball.law.as_ref().filter(|law| law.span.is_none()) else {
        return Ok(corners);
    };
    let smooth = law.law.joins_smoothly;
    // (none where the law cannot say, as the solver's `is_at_radius_corner` has it)
    let Ok(law_corners) = law.law.corner_parameters(&law.interval, law.reverse) else {
        return Ok(corners);
    };
    if law_corners.is_empty() {
        return Ok(corners);
    }
    // a station on a corner of the law, as `is_at_radius_corner` tells one
    let on_law = 1.0e-9 * (1.0 + law.interval.min().abs() + law.interval.max().abs());
    let ivl = rail1.natural_interval();
    let tol = EFF_ZERO_SQRT * (1.0 + ivl.min().abs() + ivl.max().abs());
    let (knots, _) = rail1.knots(None)?;
    for point in points {
        let t = point.user_doubles.first().copied().unwrap_or(f64::NAN);
        if !law_corners.iter().any(|&c| (t - c).abs() <= on_law) {
            continue;
        }
        let at = point.curve_parameter;
        let knot = knots
            .iter()
            .copied()
            .filter(|&knot| knot >= ivl.min() + tol && knot <= ivl.max() - tol)
            .filter(|&knot| (knot - at).abs() <= tol)
            .min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()));
        if let Some(knot) = knot.filter(|knot| !corners.contains(knot)) {
            if smooth {
                note_smooth_law_knot();
                if smooth_laws_whole() {
                    continue;
                }
            } else {
                note_law_only_corner();
            }
            corners.push(knot);
        }
    }
    corners.sort_by(f64::total_cmp);
    Ok(corners)
}

// solidcore keeps its state in the `Kernel` (solidcore/AGENTS.md). These cross a retry that
// solidcore-ops makes as a second call, which may run on another kernel, so they are kept per
// thread, as `fillet_executive::session` keeps its count of chains chamfered station by station
// for the same kind of retry (T-7073). Only `with_law_corners_as_before` and
// `with_smooth_laws_whole` set the switches, and they put them back on return and on a panic; the
// counts only grow and are read as differences.
std::thread_local! {
    /// [`with_law_corners_as_before`] is running on this thread.
    static LAW_CORNERS_AS_BEFORE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How many corners this thread's rounds have found through their laws alone
    /// ([`law_only_corners_found`]).
    static LAW_ONLY_CORNERS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// [`with_smooth_laws_whole`] is running on this thread.
    static SMOOTH_LAWS_WHOLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How many knots of smooth laws where the slopes differ this thread's rounds have met
    /// ([`smooth_law_knots_found`]).
    static SMOOTH_LAW_KNOTS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many corners [`round_corners`] has found on this thread through a radius law alone,
/// where the angle test on the round's curves saw none: a count that only grows. A caller whose
/// blend failed with the count moved knows a round was split at such a corner, and may try the
/// blend again with the curves' test alone ([`with_law_corners_as_before`]).
#[must_use]
pub fn law_only_corners_found() -> u64 {
    LAW_ONLY_CORNERS.with(std::cell::Cell::get)
}

/// `f`, with the rounds it makes on this thread split at the corners the angle test on their
/// curves finds and no others ([`fillet_curve_corners`]), as before the law's own corners were
/// read: a corner of the law too slight for that test is built smoothly across.
pub fn with_law_corners_as_before<T>(f: impl FnOnce() -> T) -> T {
    /// Puts the setting before back when dropped: on return and on a panic out of `f` alike.
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            LAW_CORNERS_AS_BEFORE.with(|c| c.set(before));
        }
    }
    let _restore = Restore(LAW_CORNERS_AS_BEFORE.with(|c| c.replace(true)));
    f()
}

/// How many knots of laws that join smoothly [`round_corners`] has met on this thread where the
/// law's slopes differ by rounding, split there or not: a count that only grows. A caller whose
/// round came out off its edges or was refused with the count moved may try it again in one piece
/// ([`with_smooth_laws_whole`]).
#[must_use]
pub fn smooth_law_knots_found() -> u64 {
    SMOOTH_LAW_KNOTS.with(std::cell::Cell::get)
}

/// `f`, with the rounds it makes on this thread not split at the knots of a smooth law where its
/// slopes differ by rounding.
pub fn with_smooth_laws_whole<T>(f: impl FnOnce() -> T) -> T {
    /// Puts the setting before back when dropped: on return and on a panic out of `f` alike.
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            SMOOTH_LAWS_WHOLE.with(|c| c.set(before));
        }
    }
    let _restore = Restore(SMOOTH_LAWS_WHOLE.with(|c| c.replace(true)));
    f()
}

/// Whether [`with_smooth_laws_whole`] is running on this thread.
fn smooth_laws_whole() -> bool {
    SMOOTH_LAWS_WHOLE.with(std::cell::Cell::get)
}

/// Count one knot of a smooth law where its slopes differ ([`smooth_law_knots_found`]).
fn note_smooth_law_knot() {
    SMOOTH_LAW_KNOTS.with(|c| c.set(c.get().wrapping_add(1)));
}

/// Whether [`with_law_corners_as_before`] is running on this thread.
fn law_corners_as_before() -> bool {
    LAW_CORNERS_AS_BEFORE.with(std::cell::Cell::get)
}

/// Count one corner found through a law alone ([`law_only_corners_found`]).
fn note_law_only_corner() {
    LAW_ONLY_CORNERS.with(|c| c.set(c.get().wrapping_add(1)));
}

/// The angle above which a knot is a corner in `SmGnSectionFSG::CircleSurface`:
/// `smos_Min(GetThisAngTolRad(), SM_DEG2RAD(SM_CONTINUITY_ANGLE))`.
#[must_use]
pub fn corner_angle(ang_tol_rad: f64) -> f64 {
    let continuity = crate::geom::tol::ANG_TOL_DEG * (crate::math::PI / 180.0);
    if continuity < ang_tol_rad {
        continuity
    } else {
        ang_tol_rad
    }
}

/// The parts of a knot span [`rails_fold`] compares.
const FOLD_SAMPLES: u32 = 4;

/// Whether the strip between two rails folds over itself: over some stretch one rail runs back
/// through its sections, by more than `tol`, while the other runs on. `across(t)` is a normal of the
/// section's plane at `t`, of any length and either side. The rails share their parameter. Where
/// neither runs back, no point between them does.
///
/// The rails' own directions do not tell: where a setback changes fast, they lie more than a right
/// angle apart on a strip that does not fold.
///
/// # Errors
///
/// Those of `GetKnots`, `Evaluate` and `across`.
pub fn rails_fold(
    rails: [&BSplineCurve; 2],
    tol: f64,
    mut across: impl FnMut(f64) -> Result<Vec3>,
) -> Result<bool> {
    let [rail1, rail2] = rails;
    let (knots, _) = rail1.knots(None)?;
    let mut back = 0.0;
    for (&a, &b) in knots.iter().zip(knots.iter().skip(1)) {
        if b <= a {
            continue;
        }
        let step = (b - a) / f64::from(FOLD_SAMPLES);
        for i in 0..FOLD_SAMPLES {
            let t = a + step * (f64::from(i) + 0.5);
            let normal = across(t)?;
            let length = normal.length();
            if length * length < EFF_ZERO_SQ {
                continue;
            }
            let (_, u) = pv(rail1, t, false)?;
            let (_, v) = pv(rail2, t, false)?;
            let (u, v) = (u.dot(normal) / length, v.dot(normal) / length);
            if u * v < 0.0 {
                back += step * u.abs().min(v.abs());
                if back > tol {
                    return Ok(true);
                }
            } else {
                back = 0.0;
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corner_angle_is_the_smaller() {
        assert_eq!(corner_angle(1.0), 0.5 * (crate::math::PI / 180.0));
        assert_eq!(corner_angle(1e-3), 1e-3);
    }

    /// The quadratic with x = 2 t (1 - t) `bend` + t^2 `end`: past `end` / 2 along `bend` it turns
    /// back before its end, reaching `bend^2 / (2 bend - end)`.
    fn rail(bend: f64, end: f64) -> BSplineCurve {
        use crate::nurbs::math::{CPoint, NOW};
        BSplineCurve::from_nurb(
            crate::nurbs::crv_basic::Curve::new(
                [0.0, bend, end]
                    .map(|x| CPoint::new(x, 0.0, 0.0, NOW))
                    .to_vec(),
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        )
    }

    #[test]
    fn a_strip_folds_where_one_rail_runs_back() {
        let folds = |a: &BSplineCurve, b: &BSplineCurve, tol: f64| {
            // either side of the section's plane, of any length
            let [on, off] = [2.0, -0.5]
                .map(|x| rails_fold([a, b], tol, |_| Ok(Vec3::new(x, 0.0, 0.0))).unwrap());
            assert_eq!(on, off);
            on
        };
        let on = rail(1.5, 3.0);
        // turns back by 1.125 - 1
        let back = rail(1.5, 1.0);
        assert!(folds(&on, &back, 1e-3));
        assert!(folds(&back, &on, 1e-3));
        assert!(!folds(&on, &back, 0.2));
        // slows to a stop at its end, and no further
        assert!(!folds(&on, &rail(1.0, 1.0), 1e-9));
        // both run back together: the strip does not fold
        assert!(!folds(&back, &back, 1e-3));
    }

    /// Both run on through sections square to (1, 1, 0), one along x and one along -x + 3 y: their
    /// directions lie more than a right angle apart.
    #[test]
    fn rails_that_part_steeply_do_not_fold() {
        let line = |x: f64, y: f64| {
            BSplineCurve::create_line_segment(3, Vec3::ZERO, Vec3::new(x, y, 0.0)).unwrap()
        };
        let across = |_: f64| Ok(Vec3::new(1.0, 1.0, 0.0));
        assert!(!rails_fold([&line(1.0, 0.0), &line(-1.0, 3.0)], 1e-6, across).unwrap());
        assert!(rails_fold([&line(1.0, 0.0), &line(-3.0, 1.0)], 1e-6, across).unwrap());
    }
}

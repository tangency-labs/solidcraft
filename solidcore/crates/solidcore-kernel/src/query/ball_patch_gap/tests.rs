//! The closed bound of a curve's gap to a ball patch face (#21124): the inputs it declines (a
//! face box that is not finite, more segments than it may bound), and its entry through
//! `curve_face_gap_bound`, tried only where the bisection would bound the gap and spending none
//! of the caller's fuel.

use super::*;
use crate::error::SolidError;
use crate::geom::extent1d::Extent1d;
use crate::kernel::CancelToken;
use crate::math::Point3;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::CPoint;
use crate::query::curve_surface_gap::curve_face_gap_bound_within_counted;
use crate::surface::ball_patch::BallPatch;
use crate::topology::edgeuse::p3::curve_face_gap_bound;
use crate::topology::{Brep, FaceId};

/// The sphere's radius (its centre is the origin).
const R: f64 = 2.0;

/// The tolerance the cover asks of an edge on the patch.
const TOL: f64 = 2.0e-7;

/// The weight of a quarter circle's middle point.
const W: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// The directions of a quarter circle's points about z, from x to y, and their weights.
const QUARTER: [(f64, f64, f64); 3] = [(1.0, 0.0, 1.0), (1.0, 1.0, W), (0.0, 1.0, 1.0)];

/// The octant `x, y, z >= 0` of the sphere as a ball patch: a rational biquadratic net, its row
/// `u = 0` the equator's quarter from x to y, its row `u = 1` collapsed to the pole.
fn octant() -> Surface {
    // (the profile from the equator to the pole: radius about z, height, weight)
    let profile = [(1.0, 0.0, 1.0), (1.0, 1.0, W), (0.0, 1.0, 1.0)];
    let rows: Vec<Vec<CPoint>> = profile
        .iter()
        .map(|&(r, z, wi)| {
            QUARTER
                .iter()
                .map(|&(dx, dy, wj)| {
                    let w = wi * wj;
                    CPoint {
                        x: w * R * r * dx,
                        y: w * R * r * dy,
                        z: w * R * z,
                        w,
                    }
                })
                .collect()
        })
        .collect();
    let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let net = BSplineSurface::from_data(2, 2, 2, 2, 5, 5, &rows, &knots, &knots).unwrap();
    Surface::from(BallPatch::create(&net, Point3::ZERO, R).unwrap())
}

/// The equator's quarter (the patch's side `u = 0`), moved out from the centre by the factor
/// `scale`: its gap to the patch is `R (scale - 1)`.
fn equator(scale: f64) -> BSplineCurve {
    let pw: Vec<CPoint> = QUARTER
        .iter()
        .map(|&(dx, dy, w)| CPoint {
            x: w * R * scale * dx,
            y: w * R * scale * dy,
            z: 0.0,
            w,
        })
        .collect();
    BSplineCurve::from_data(3, 2, 5, 2, &pw, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap()
}

/// The chord polygon of the equator's quarter in `spans` equal steps of angle, on `[0, 1]`: a
/// chain of `spans` linear Bezier segments, each within its sagitta (about `1.5e-4` for 64) of
/// the patch's side.
fn chords(spans: usize) -> BSplineCurve {
    let pw: Vec<CPoint> = (0..=spans)
        .map(|i| {
            let t = std::f64::consts::FRAC_PI_2 * (i as f64) / (spans as f64);
            CPoint {
                x: R * det::cos(t),
                y: R * det::sin(t),
                z: 0.0,
                w: 1.0,
            }
        })
        .collect();
    let mut knots = vec![0.0];
    knots.extend((0..=spans).map(|i| (i as f64) / (spans as f64)));
    knots.push(1.0);
    BSplineCurve::from_data(3, spans, spans + 2, 1, &pw, &knots).unwrap()
}

/// A face domain that holds the net's whole box.
fn everywhere() -> Extent2d {
    Extent2d::from_bounds(-1.0e9, -1.0e9, 1.0e9, 1.0e9)
}

/// A kernel and a sheet of the octant, with its face.
fn octant_sheet() -> (Kernel, Brep, FaceId) {
    let mut k = Kernel::default();
    let (b, f) = crate::topology::brep::sheet::sheet_on(&mut k, octant(), 1.0e-5).unwrap();
    (k, b, f)
}

/// What `curve_face_gap_bound` answered for a B-spline before the closed bound: the bisection
/// alone, with the cover's floor (a thousandth of `fit`).
fn bisection_alone(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    curve: &BSplineCurve,
    fit: f64,
    [within, over]: [f64; 2],
) -> Result<Option<f64>> {
    let enough = within / (1.0 + 4.0 * f64::EPSILON);
    let (gap, _) = curve_face_gap_bound_within_counted(
        k,
        b,
        f,
        curve,
        [0.0, 1.0],
        1.0e-3 * fit,
        [enough, over],
    )?;
    Ok(gap.map(|g| g * (1.0 + 4.0 * f64::EPSILON)))
}

/// A face box with an end that is NaN or infinite is declined before any piece: `f64::max`
/// and `f64::min` would otherwise take the net's end for it and measure the whole patch.
#[test]
fn a_face_box_with_an_end_not_finite_is_declined() {
    let k = Kernel::default();
    let s = octant();
    let curve = equator(1.0);
    let target = [TOL, f64::INFINITY];
    let (whole, pieces) =
        ball_patch_gap_bound(&k, &s, &everywhere(), &curve, [0.0, 1.0], target).unwrap();
    assert!(whole.is_some_and(|g| g <= TOL), "{whole:?}");
    assert!(pieces > 0);
    let finite = [-1.0e9, -1.0e9, 1.0e9, 1.0e9];
    for at in 0..4 {
        let away = if at < 2 {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
        for bad in [f64::NAN, away] {
            let mut e = finite;
            e[at] = bad;
            let domain = Extent2d::from_bounds(e[0], e[1], e[2], e[3]);
            let got = ball_patch_gap_bound(&k, &s, &domain, &curve, [0.0, 1.0], target).unwrap();
            assert_eq!(got, (None, 0), "end {at} at {bad}");
        }
    }
}

/// A chain of more segments in the range than [`MAX_PIECES`] is declined before any of them is
/// copied or bounded (it could only end at the limit); one of [`MAX_PIECES`] is bounded, and a
/// range that meets only some segments of a longer chain counts only those.
#[test]
fn a_chain_past_the_piece_limit_is_declined_before_any_piece() {
    let k = Kernel::default();
    let s = octant();
    let target = [1.0, f64::INFINITY];
    let at_limit = chords(MAX_PIECES);
    let (gap, pieces) =
        ball_patch_gap_bound(&k, &s, &everywhere(), &at_limit, [0.0, 1.0], target).unwrap();
    assert!(gap.is_some_and(|g| g < 1.0e-3), "{gap:?}");
    assert_eq!(pieces, MAX_PIECES);
    let past = chords(MAX_PIECES + 1);
    let got = ball_patch_gap_bound(&k, &s, &everywhere(), &past, [0.0, 1.0], target).unwrap();
    assert_eq!(got, (None, 0));
    let hi = 10.0 / ((MAX_PIECES + 1) as f64);
    let (gap, pieces) =
        ball_patch_gap_bound(&k, &s, &everywhere(), &past, [0.0, hi], target).unwrap();
    assert!(gap.is_some(), "{gap:?}");
    assert_eq!(pieces, 10);
}

/// `curve_face_gap_bound` tries the closed bound only where the bisection would bound the gap
/// (`curve_face_gap_bound_within_counted`'s checks): a `fit` that is NaN, negative or infinite,
/// a target that is not finite, or a range that is empty, reversed or not finite gives what it
/// gave before, without the closed bound and without looking the face up (`Ok(None)` for a
/// dangling face with such a range); a dangling face with a valid range is the bisection's
/// error, as before.
#[test]
fn the_closed_bound_is_tried_only_where_the_bisection_would_bound_the_gap() {
    let (k, b, f) = octant_sheet();
    let spline = equator(1.0);
    let curve = Curve::from(spline.clone_exact());
    let whole = Extent1d::from_raw(0.0, 1.0);
    let target = [TOL, f64::INFINITY];
    let tried = |k: &Kernel| k.work_counters.ball_patch_gap_pieces();
    // a valid call: the closed bound answers
    let before = tried(&k);
    let gap = curve_face_gap_bound(&k, &b, (&curve, &whole), f, TOL, target).unwrap();
    assert!(gap.is_some_and(|g| g <= TOL), "{gap:?}");
    assert!(tried(&k) > before);
    for fit in [f64::NAN, -1.0, -TOL, f64::INFINITY, f64::NEG_INFINITY] {
        let before = tried(&k);
        let gap = curve_face_gap_bound(&k, &b, (&curve, &whole), f, fit, target).unwrap();
        assert_eq!(gap, None, "fit {fit}");
        assert_eq!(
            gap,
            bisection_alone(&k, &b, f, &spline, fit, target).unwrap()
        );
        assert_eq!(tried(&k), before, "fit {fit}");
    }
    let before = tried(&k);
    let gap = curve_face_gap_bound(&k, &b, (&curve, &whole), f, TOL, [f64::INFINITY; 2]).unwrap();
    assert_eq!(
        gap,
        bisection_alone(&k, &b, f, &spline, TOL, [f64::INFINITY; 2]).unwrap()
    );
    assert_eq!(tried(&k), before, "a target that is not finite");
    let dangling = FaceId::from_index(9_999);
    for (lo, hi) in [
        (0.5, 0.5),
        (1.0, 0.0),
        (f64::NAN, 1.0),
        (0.0, f64::INFINITY),
    ] {
        let range = Extent1d::from_raw(lo, hi);
        let before = tried(&k);
        for face in [f, dangling] {
            let gap = curve_face_gap_bound(&k, &b, (&curve, &range), face, TOL, target).unwrap();
            assert_eq!(gap, None, "range {lo}..{hi}");
        }
        assert_eq!(tried(&k), before, "range {lo}..{hi}");
    }
    let lost = curve_face_gap_bound(&k, &b, (&curve, &whole), dangling, TOL, target);
    assert!(matches!(lost, Err(SolidError::NotFound { .. })), "{lost:?}");
    assert!(bisection_alone(&k, &b, dangling, &spline, TOL, target).is_err());
}

/// Review of #21124: a closed bound that declines spends none of the caller's fuel. The
/// equator lifted `2e-6` off the patch is past the tolerance, so the closed bound declines and
/// the bisection answers; given just the fuel the bisection alone spends, the call through
/// `curve_face_gap_bound` gives the same answer instead of running out.
#[test]
fn a_declined_closed_bound_spends_none_of_the_callers_fuel() {
    let spline = equator(1.0 + 1.0e-6);
    let curve = Curve::from(spline.clone_exact());
    let whole = Extent1d::from_raw(0.0, 1.0);
    let target = [TOL, f64::INFINITY];
    let (mut k, b, f) = octant_sheet();
    let counter = CancelToken::after_polls(u64::MAX);
    k.set_cancel_token(counter.clone());
    let alone = bisection_alone(&k, &b, f, &spline, TOL, target).unwrap();
    let polls = counter.polls().unwrap();
    assert!(polls > 0);
    assert!(alone.is_some_and(|g| g >= 1.9e-6), "{alone:?}");
    let (mut k, b, f) = octant_sheet();
    k.set_cancel_token(CancelToken::with_fuel(polls));
    let gap = curve_face_gap_bound(&k, &b, (&curve, &whole), f, TOL, target).unwrap();
    assert_eq!(gap, alone);
    // (the closed bound was tried, and declined)
    assert!(k.work_counters.ball_patch_gap_pieces() > 0);
    assert_eq!(k.work_counters.ball_patch_gap_bounds(), 0);
}

/// An answer of the closed bound polls the caller's token once, as the bisection's first poll
/// would: a run out of fuel, or cancelled, stops there as before; one poll of fuel is enough.
#[test]
fn an_answer_polls_the_callers_token_once() {
    let curve = Curve::from(equator(1.0));
    let whole = Extent1d::from_raw(0.0, 1.0);
    let target = [TOL, f64::INFINITY];
    let (mut k, b, f) = octant_sheet();
    k.set_cancel_token(CancelToken::with_fuel(0));
    let spent = curve_face_gap_bound(&k, &b, (&curve, &whole), f, TOL, target);
    assert!(
        matches!(spent, Err(SolidError::OutOfFuel { .. })),
        "{spent:?}"
    );
    let (mut k, b, f) = octant_sheet();
    let cancelled = CancelToken::new();
    cancelled.cancel();
    k.set_cancel_token(cancelled);
    let stopped = curve_face_gap_bound(&k, &b, (&curve, &whole), f, TOL, target);
    assert!(
        matches!(stopped, Err(SolidError::Cancelled { .. })),
        "{stopped:?}"
    );
    let (mut k, b, f) = octant_sheet();
    k.set_cancel_token(CancelToken::with_fuel(1));
    let gap = curve_face_gap_bound(&k, &b, (&curve, &whole), f, TOL, target).unwrap();
    assert!(gap.is_some_and(|g| g <= TOL), "{gap:?}");
    assert_eq!(k.work_counters.ball_patch_gap_bounds(), 1);
    assert_eq!(k.work_counters.face_gap_pieces(), 0);
}

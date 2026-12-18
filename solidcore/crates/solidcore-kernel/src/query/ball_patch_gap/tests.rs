//! The closed bound of a curve's gap to a ball patch face (#21124): soundness on rotated/translated
//! octants, patch sides, half-domain boxes, lifted sides, random arcs, input validation, and zero
//! caller fuel spent when declined.

use super::*;
use crate::curve::curve::Curve;
use crate::error::SolidError;
use crate::geom::extent1d::Extent1d;
use crate::kernel::CancelToken;
use crate::math::Point3;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::CPoint;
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
    sphere_patch(
        Point3::ZERO,
        R,
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    )
}

/// An octant of the sphere `(center, radius)` oriented along orthonormal `frame` axes: rational
/// biquadratic net whose sides lie on `frame[0] -> frame[1]` (`u = 0`) and collapse to the pole
/// `frame[2]` (`u = 1`).
fn sphere_patch(center: Point3, radius: f64, frame: [[f64; 3]; 3]) -> Surface {
    let profile = [(1.0, 0.0, 1.0), (1.0, 1.0, W), (0.0, 1.0, 1.0)];
    let rows: Vec<Vec<CPoint>> = profile
        .iter()
        .map(|&(r, z, wi)| {
            QUARTER
                .iter()
                .map(|&(dx, dy, wj)| {
                    let w = wi * wj;
                    let lx = radius * r * dx;
                    let ly = radius * r * dy;
                    let lz = radius * z;
                    CPoint {
                        x: w * (center.x + lx * frame[0][0] + ly * frame[1][0] + lz * frame[2][0]),
                        y: w * (center.y + lx * frame[0][1] + ly * frame[1][1] + lz * frame[2][1]),
                        z: w * (center.z + lx * frame[0][2] + ly * frame[1][2] + lz * frame[2][2]),
                        w,
                    }
                })
                .collect()
        })
        .collect();
    let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let net = BSplineSurface::from_data(2, 2, 2, 2, 5, 5, &rows, &knots, &knots).unwrap();
    Surface::from(BallPatch::create(&net, center, radius).unwrap())
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit3(v: [f64; 3]) -> [f64; 3] {
    let n = dot3(v, v).sqrt();
    [v[0] / n, v[1] / n, v[2] / n]
}

/// Exact rational quadratic Bezier arc between unit directions `d0` and `d1` (angle < pi) on the
/// sphere about `center` of radius `radius * scale`.
fn arc_on_sphere(
    center: Point3,
    radius: f64,
    d0: [f64; 3],
    d1: [f64; 3],
    scale: f64,
) -> BSplineCurve {
    let w1 = (0.5 * (1.0 + dot3(d0, d1))).sqrt();
    let mid = unit3([d0[0] + d1[0], d0[1] + d1[1], d0[2] + d1[2]]);
    let r = radius * scale;
    let pw = [
        CPoint {
            x: center.x + r * d0[0],
            y: center.y + r * d0[1],
            z: center.z + r * d0[2],
            w: 1.0,
        },
        CPoint {
            x: w1 * center.x + r * mid[0],
            y: w1 * center.y + r * mid[1],
            z: w1 * center.z + r * mid[2],
            w: w1,
        },
        CPoint {
            x: center.x + r * d1[0],
            y: center.y + r * d1[1],
            z: center.z + r * d1[2],
            w: 1.0,
        },
    ];
    BSplineCurve::from_data(3, 2, 5, 2, &pw, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap()
}

/// Exact analytical lower bound on `dist(p, patch)` for `sphere_patch(center, radius, frame)`:
/// every point `q` of the patch lies on the sphere (`|q - center| == radius`) AND in the positive
/// octant (`(q - center) · frame[i] >= 0`), so `|p - q| >= max(||p - center| - radius|, d_cone)`.
/// Subtracting `16 * EPS * (radius + |p - center|)` covers only IEEE-754 curve evaluation and local
/// frame projection rounding (no closest-point search heuristic).
fn exact_octant_lower_bound(center: Point3, radius: f64, frame: &[[f64; 3]; 3], p: Point3) -> f64 {
    let d = [p.x - center.x, p.y - center.y, p.z - center.z];
    let norm = dot3(d, d).sqrt();
    let d_sphere = (norm - radius).abs();
    let cone_sq: f64 = frame
        .iter()
        .map(|ax| dot3(d, *ax).min(0.0))
        .map(|neg| neg * neg)
        .sum();
    let d_cone = cone_sq.sqrt();
    let round = 16.0 * f64::EPSILON * (radius + norm);
    (d_sphere.max(d_cone) - round).max(0.0)
}

/// Deterministic LCG in `[0, 1)` for random arc soundness checks.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 11) as f64) / ((1_u64 << 53) as f64)
    }
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn orthonormal_frame(rng: &mut Lcg) -> [[f64; 3]; 3] {
    let e0 = unit3([rng.next() - 0.5, rng.next() - 0.5, rng.next() + 0.25]);
    let raw = [rng.next() - 0.5, rng.next() + 0.3, rng.next() - 0.5];
    let proj = dot3(raw, e0);
    let e1 = unit3([
        raw[0] - proj * e0[0],
        raw[1] - proj * e0[1],
        raw[2] - proj * e0[2],
    ]);
    let e2 = unit3(cross3(e0, e1));
    [e0, e1, e2]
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
    let gap = crate::query::curve_surface_gap::bisected_face_gap_bound(
        k,
        b,
        f,
        curve,
        [0.0, 1.0],
        1.0e-3 * fit,
        [enough, over],
        &std::cell::Cell::new(0),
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
    // `curve_face_gap_bound` enters `curve_face_gap_bound_within_counted`, which adds 1 outer
    // `check_cancelled` poll before calling `ball_patch_gap_bound` and `bisected_face_gap_bound`.
    // Because `ball_patch_gap_bound` runs on `optional_proof_view` (`observation_only`), it
    // spends 0 caller fuel when declined, so `polls + 1` is exact.
    let (mut k, b, f) = octant_sheet();
    k.set_cancel_token(CancelToken::with_fuel(polls + 1));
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

/// Every side of a rotated/translated octant patch is certified within 2e-7 in 1 piece per side
/// (ceiling `4` leaves a 4x margin for rotated pole sides while catching any loss of cubic/quintic
/// convergence), and exceeds the exact analytical lower bound at 200 samples with no search slack.
#[test]
fn a_patchs_own_sides_are_within_the_tolerance_in_a_few_pieces() {
    let k = Kernel::default();
    let center = Point3::new(1.0, -2.0, 3.0);
    let frame = [
        unit3([1.0, 0.2, 0.0]),
        unit3([-0.2, 1.0, 0.1]),
        unit3([0.02, -0.1, 1.019607843]),
    ];
    // Gram-Schmidt ensure strict orthonormality to machine precision.
    let e0 = frame[0];
    let d10 = dot3(frame[1], e0);
    let e1 = unit3([
        frame[1][0] - d10 * e0[0],
        frame[1][1] - d10 * e0[1],
        frame[1][2] - d10 * e0[2],
    ]);
    let e2 = unit3(cross3(e0, e1));
    let frame = [e0, e1, e2];
    let s = sphere_patch(center, R, frame);
    for (i, j) in [(0, 1), (1, 2), (2, 0)] {
        let curve = arc_on_sphere(center, R, frame[i], frame[j], 1.0);
        let (bound, pieces) = ball_patch_gap_bound(
            &k,
            &s,
            &everywhere(),
            &curve,
            [0.0, 1.0],
            [TOL, f64::INFINITY],
        )
        .unwrap();
        let bound = bound.expect("side of the patch is certified within TOL");
        assert!(bound <= TOL, "side {i}-{j}: bound {bound}");
        assert!(pieces <= 4, "side {i}-{j}: pieces {pieces}");
        let eval = Curve::from(curve);
        for sample in 0..=200 {
            let t = f64::from(sample) / 200.0;
            let p = eval.evaluate_point(&k, t).unwrap();
            let lower = exact_octant_lower_bound(center, R, &frame, p);
            assert!(
                bound >= lower,
                "side {i}-{j} sample {sample}: bound {bound} < lower {lower}"
            );
        }
    }
}

/// A face domain clipped to half the net (`u in [0, 0.5]`) certifies only the side inside that
/// half (`1` accepted, `2` declined), and an out-of-box domain declines every side.
#[test]
fn a_face_on_half_of_the_net_is_measured_to_that_half() {
    let k = Kernel::default();
    let frame = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let s = sphere_patch(Point3::ZERO, R, frame);
    let half = Extent2d::from_bounds(0.0, 0.0, 0.5, 1.0);
    let (mut inside, mut refused) = (0, 0);
    for (i, j) in [(0, 1), (1, 2), (2, 0)] {
        let curve = arc_on_sphere(Point3::ZERO, R, frame[i], frame[j], 1.0);
        let (whole, _) = ball_patch_gap_bound(
            &k,
            &s,
            &everywhere(),
            &curve,
            [0.0, 1.0],
            [TOL, f64::INFINITY],
        )
        .unwrap();
        assert!(whole.is_some(), "side {i}-{j} on whole patch");
        let (part, _) =
            ball_patch_gap_bound(&k, &s, &half, &curve, [0.0, 1.0], [TOL, f64::INFINITY]).unwrap();
        if part.is_some() {
            inside += 1;
        } else {
            refused += 1;
        }
    }
    assert_eq!((inside, refused), (1, 2));
    let off = Extent2d::from_bounds(2.0, 2.0, 3.0, 3.0);
    let (none, _) = ball_patch_gap_bound(
        &k,
        &s,
        &off,
        &equator(1.0),
        [0.0, 1.0],
        [1.0, f64::INFINITY],
    )
    .unwrap();
    assert!(none.is_none());
}

/// Equator lifted off the sphere by exact `gap = R * lift`: certified iff `gap <= TOL` and the
/// proved bound satisfies `b >= gap - 16 * EPS * (R + gap)` (only the IEEE-754 rounding of
/// constructing the scaled control points and evaluating the witness; zero heuristic slack).
#[test]
fn the_bound_majorizes_a_lifted_side_and_refuses_one_past_the_tolerance() {
    let k = Kernel::default();
    let s = octant();
    for (lift, within) in [
        (1.0e-9, true),
        (2.0e-8, true),
        (3.0e-7, false),
        (1.0e-6, false),
    ] {
        let curve = equator(1.0 + lift);
        let gap = R * lift;
        let round = 16.0 * f64::EPSILON * (R + gap);
        let (bound, _) = ball_patch_gap_bound(
            &k,
            &s,
            &everywhere(),
            &curve,
            [0.0, 1.0],
            [TOL, f64::INFINITY],
        )
        .unwrap();
        assert_eq!(bound.is_some(), within, "lift {lift}: {bound:?}");
        if let Some(b) = bound {
            assert!(
                b >= gap - round,
                "bound {b} below exact gap {gap} - {round}"
            );
            assert!(b <= TOL, "bound {b} past target {TOL}");
        }
    }
}

/// 80 deterministic random arcs (random center, radius, frame, on-patch and past-side endpoints,
/// random radial lifts): every certified bound exceeds the analytical lower bound across 300
/// curve samples (no Newton search-error slack needed) and at least 30 arcs certify within `1e-3`.
#[test]
fn the_bound_majorizes_the_gap_of_random_arcs() {
    let k = Kernel::default();
    let mut rng = Lcg(0x5eed_21124);
    let mut answered = 0usize;
    for _ in 0..80 {
        let center = Point3::new(
            rng.next() * 4.0 - 2.0,
            rng.next() * 4.0 - 2.0,
            rng.next() * 4.0 - 2.0,
        );
        let radius = 0.5 + rng.next() * 3.0;
        let frame = orthonormal_frame(&mut rng);
        let s = sphere_patch(center, radius, frame);
        let sample_dir = |rng: &mut Lcg| {
            let w = [
                rng.next() * 1.15 - 0.15,
                rng.next() * 1.15 - 0.15,
                rng.next() * 1.15 - 0.15,
            ];
            let sum = w[0] + w[1] + w[2];
            if sum < 0.2 {
                return frame[0];
            }
            unit3([
                (w[0] * frame[0][0] + w[1] * frame[1][0] + w[2] * frame[2][0]) / sum,
                (w[0] * frame[0][1] + w[1] * frame[1][1] + w[2] * frame[2][1]) / sum,
                (w[0] * frame[0][2] + w[1] * frame[1][2] + w[2] * frame[2][2]) / sum,
            ])
        };
        let (d0, d1) = (sample_dir(&mut rng), sample_dir(&mut rng));
        if dot3(d0, d1) < -0.95 || dot3(d0, d1) > 0.999999 {
            continue;
        }
        let lift = [0.0, 1.0e-9, 1.0e-8, 1.0e-7, 1.0e-6][(rng.next() * 5.0) as usize];
        let curve = arc_on_sphere(
            center,
            radius,
            d0,
            d1,
            1.0 + lift * (rng.next() * 2.0 - 1.0),
        );
        let (bound, _) = ball_patch_gap_bound(
            &k,
            &s,
            &everywhere(),
            &curve,
            [0.0, 1.0],
            [1.0e-3, f64::INFINITY],
        )
        .unwrap();
        let Some(b) = bound else { continue };
        answered += 1;
        let eval = Curve::from(curve);
        for sample in 0..=300 {
            let t = f64::from(sample) / 300.0;
            let p = eval.evaluate_point(&k, t).unwrap();
            let lower = exact_octant_lower_bound(center, radius, &frame, p);
            assert!(
                b >= lower,
                "sample {sample}: bound {b} < exact lower bound {lower}"
            );
        }
    }
    assert!(answered >= 30, "only {answered} random arcs were answered");
}

use super::*;
use crate::math::{det, Vec3};

/// `knots` inserted `times` times each into `c` (sorted, as [`Curve::refine`] takes them).
fn refined(c: &Curve, knots: &[f64], times: usize) -> Curve {
    let mut x: Vec<f64> = knots
        .iter()
        .flat_map(|u| std::iter::repeat_n(*u, times))
        .collect();
    x.sort_by(f64::total_cmp);
    c.refine(&x).unwrap()
}

fn bezier(points: &[[f64; 3]]) -> Curve {
    let pw = points
        .iter()
        .map(|&[x, y, z]| CPoint::new(x, y, z, NOW))
        .collect();
    let p = points.len() - 1;
    let mut k = vec![0.0; p + 1];
    k.extend(vec![1.0; p + 1]);
    Curve::new(pw, p, k).unwrap()
}

/// The quarter of the unit circle from (1, 0) to (0, 1), the rational quadratic raised to a cubic.
fn quarter_circle() -> Curve {
    let w = 0.5_f64.sqrt();
    let pw = vec![
        CPoint::new(1.0, 0.0, 0.0, 1.0),
        CPoint::new(w, w, 0.0, w),
        CPoint::new(0.0, 1.0, 0.0, 1.0),
    ];
    Curve::new(pw, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0])
        .unwrap()
        .elevate_degree(1)
        .unwrap()
}

/// A 2D curve: `c`'s x and y.
fn plane(c: &Curve) -> Curve {
    let pw = c
        .cpts()
        .iter()
        .map(|q| CPoint::new(q.x, q.y, NOZ, NOW))
        .collect();
    Curve::new(pw, c.degree(), c.knots().to_vec()).unwrap()
}

/// The piecewise cubic Hermite interpolant of `(t, sin t, 0)` at `n + 1` even stations on `[0, len]`,
/// its inner knots held three times (one Bézier piece per span).
fn sine_hermite(n: usize, len: f64) -> Curve {
    let h = len / n as f64;
    let f = |t: f64| Vec3::new(t, det::sin(t), 0.0);
    let df = |t: f64| Vec3::new(1.0, det::cos(t), 0.0);
    let mut pts = Vec::new();
    let mut knots = vec![0.0; 4];
    for i in 0..n {
        let (a, b) = (i as f64 * h, (i + 1) as f64 * h);
        let (fa, fb) = (f(a), f(b));
        if i == 0 {
            pts.push(fa);
        }
        pts.push(fa + df(a) * (h / 3.0));
        pts.push(fb - df(b) * (h / 3.0));
        pts.push(fb);
        if i + 1 < n {
            knots.extend([b, b, b]);
        }
    }
    knots.extend([len; 4]);
    let pw = pts
        .iter()
        .map(|p| CPoint::new(p.x, p.y, p.z, NOW))
        .collect();
    Curve::new(pw, 3, knots).unwrap()
}

fn distinct(knots: &[f64]) -> Vec<f64> {
    breaks_of(knots)
}

#[test]
fn one_cubic_written_as_dense_hermite_pieces_comes_back_as_its_one_bezier() {
    // closed form: a cubic Bézier, a 2D copy of it and the rational quarter circle, each cut at
    // 19 knots held three times (piecewise Bézier on 20 spans, 61 control points). The fit's space
    // on no inner knot holds all three exactly, so the search stops at its first fit.
    let p = [
        [0.0, 0.0, 0.0],
        [1.0, 2.0, 0.0],
        [3.0, 2.0, 1.0],
        [4.0, 0.0, 0.0],
    ];
    let cut: Vec<f64> = (1..20).map(|i| f64::from(i) / 20.0).collect();
    let space = refined(&bezier(&p), &cut, 3);
    let circle = refined(&quarter_circle(), &cut, 3);
    let flat = plane(&space);
    assert_eq!(space.cpts().len(), 61);
    let fit = fit_shared_knots(
        &[space, flat, circle.clone()],
        &[1e-9, 1e-9, 1e-9],
        &[],
        true,
    )
    .unwrap();
    assert_eq!(fit.knots, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
    assert_eq!(fit.fits, 1);
    assert!(fit.within(&[1e-9; 3]), "{:?}", fit.bounds);
    for (q, want) in fit.curves[0].cpts().iter().zip(&p) {
        let d = Vec3::new(q.x - want[0], q.y - want[1], q.z - want[2]).length();
        assert!(d < 1e-12, "{d}");
    }
    for (q, want) in fit.curves[1].cpts().iter().zip(&p) {
        assert!((q.x - want[0]).abs() < 1e-12 && (q.y - want[1]).abs() < 1e-12);
        assert_eq!(q.z, NOZ);
    }
    // the circle's fit is on the unit circle, within its bound, and the bound holds the fit's
    // sampled distance from the source
    let c = &fit.curves[2];
    for i in 0..=400 {
        let t = f64::from(i) / 400.0;
        let at = c.eval(t, Side::Left).unwrap();
        assert!((at.length() - 1.0).abs() <= fit.bounds[2] + 1e-13, "{t}");
        let d = (at - circle.eval(t, Side::Left).unwrap()).length();
        assert!(d <= fit.bounds[2], "{t}: {d} > {}", fit.bounds[2]);
    }
}

#[test]
fn a_hermite_sine_is_fitted_on_fewer_knots_within_its_budget_and_its_closed_form() {
    // the cubic Hermite interpolant of the sine on 64 even spans over [0, 2 pi], 193 control
    // points; its own error from the sine is at most h^4/384 max|sin''''| = h^4/384 (h = pi/32)
    let len = 2.0 * std::f64::consts::PI;
    let n = 64;
    let src = sine_hermite(n, len);
    let h = len / n as f64;
    let hermite = h * h * h * h / 384.0;
    let budget = 1e-6;
    let fit = fit_shared_knots(std::slice::from_ref(&src), &[budget], &[], true).unwrap();
    assert!(fit.within(&[budget]), "{:?}", fit.bounds);
    let c = &fit.curves[0];
    // a fit is handed back only with fewer control points than its source (else the source is,
    // bound 0): this one is a fit
    assert!(fit.bounds[0] > 0.0);
    assert!(
        c.cpts().len() < src.cpts().len(),
        "{} of {}",
        c.cpts().len(),
        src.cpts().len()
    );
    // its knots are among the source's
    let own = distinct(src.knots());
    assert!(distinct(&fit.knots).iter().all(|u| own.contains(u)));
    for i in 0..=4000 {
        let t = len * f64::from(i) / 4000.0;
        let at = c.eval(t, Side::Left).unwrap();
        let d = (at - src.eval(t, Side::Left).unwrap()).length();
        assert!(d <= fit.bounds[0], "{t}: {d}");
        let exact = Vec3::new(t, det::sin(t), 0.0);
        let e = (at - exact).length();
        assert!(e <= fit.bounds[0] + hermite + 1e-12, "{t}: {e}");
    }
    // the end derivatives are the source's
    let (d0, d1) = (
        c.derivs(0.0, Side::Right, 1).unwrap()[1],
        src.derivs(0.0, Side::Right, 1).unwrap()[1],
    );
    assert!((d0 - d1).length() < 1e-12, "{d0:?} {d1:?}");
    let (e0, e1) = (
        c.derivs(len, Side::Left, 1).unwrap()[1],
        src.derivs(len, Side::Left, 1).unwrap()[1],
    );
    assert!((e0 - e1).length() < 1e-12, "{e0:?} {e1:?}");
}

#[test]
fn a_held_knot_stays_as_many_times_as_asked() {
    let len = 2.0 * std::f64::consts::PI;
    let src = sine_hermite(64, len);
    let at = distinct(src.knots())[32];
    let fit = fit_shared_knots(
        std::slice::from_ref(&src),
        &[1e-6],
        &[HeldKnot {
            at,
            multiplicity: 2,
        }],
        false,
    )
    .unwrap();
    assert!(fit.within(&[1e-6]));
    assert!(fit.knots.iter().filter(|u| **u == at).count() >= 2);
}

#[test]
fn a_budget_below_rounding_gives_the_source_back_as_it_is() {
    // no fit is within 1e-300 of a curve of size 1 (its rounding alone is about 1e-16): the
    // search holds every knot as often as the source does, where a fit has the source's control
    // points, and the source itself is returned, bound 0
    let src = sine_hermite(16, 1.0);
    let fit = fit_shared_knots(std::slice::from_ref(&src), &[1e-300], &[], true).unwrap();
    assert!(fit.within(&[1e-300]));
    assert_eq!(fit.bounds, vec![0.0]);
    assert_eq!(fit.curves[0], src);
    assert_eq!(fit.knots, src.knots());
}

#[test]
fn hostile_input_is_refused_not_a_panic() {
    let src = sine_hermite(8, 1.0);
    let other = sine_hermite(9, 1.0);
    let one = std::slice::from_ref(&src);
    assert!(fit_shared_knots(&[], &[], &[], true).is_err());
    assert!(fit_shared_knots(one, &[], &[], true).is_err());
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(fit_shared_knots(one, &[bad], &[], true).is_err());
    }
    assert!(fit_shared_knots(&[src.clone(), other], &[1e-6, 1e-6], &[], true).is_err());
    let not_a_knot = HeldKnot {
        at: 0.3,
        multiplicity: 1,
    };
    assert!(fit_shared_knots(one, &[1e-6], &[not_a_knot], true).is_err());
    let too_many = HeldKnot {
        at: 0.5,
        multiplicity: 4,
    };
    assert!(fit_shared_knots(one, &[1e-6], &[too_many], true).is_err());
    let mut nan = src.cpts().to_vec();
    nan[3].y = f64::NAN;
    let nan = Curve::new(nan, 3, src.knots().to_vec()).unwrap();
    assert!(fit_shared_knots(&[nan], &[1e-6], &[], true).is_err());
    let mut neg = quarter_circle().cpts().to_vec();
    neg[1].w = -0.5;
    let neg = Curve::new(neg, 3, quarter_circle().knots().to_vec()).unwrap();
    assert!(fit_shared_knots(&[neg], &[1e-6], &[], true).is_err());
    let mut mixed = src.cpts().to_vec();
    mixed[2].z = NOZ;
    let mixed = Curve::new(mixed, 3, src.knots().to_vec()).unwrap();
    assert!(fit_shared_knots(&[mixed], &[1e-6], &[], true).is_err());
    let unclamped = Curve::new(src.cpts().to_vec(), 3, {
        let mut k = src.knots().to_vec();
        k[0] = -1.0;
        k
    })
    .unwrap();
    assert!(fit_shared_knots(&[unclamped], &[1e-6], &[], true).is_err());
    // an end held five times, an inner knot four times (degree 3)
    let mut k = src.knots().to_vec();
    k.insert(0, 0.0);
    let mut pts = src.cpts().to_vec();
    pts.insert(0, pts[0]);
    let five = Curve::new(pts, 3, k).unwrap();
    assert!(fit_shared_knots(&[five], &[1e-6], &[], true).is_err());
    let four = refined(&src, &[0.5], 1);
    assert!(fit_shared_knots(&[four], &[1e-6], &[], true).is_err());
}

#[test]
fn the_rational_bound_holds_the_sampled_distance_and_is_rounding_for_a_curve_and_itself() {
    let a = quarter_circle();
    let same = certified_rational_distance_by_span(&a, &a).unwrap();
    // a curve of size 1 against itself: only the rounding terms, each a few dozen units in the
    // last place of 1 (2.2e-16)
    assert!(same.iter().all(|s| s.bound < 1e-13), "{same:?}");
    // the middle weights changed: a conic that is not the circle
    let mut pw = a.cpts().to_vec();
    for q in pw.iter_mut().skip(1).take(2) {
        let f = 1.1;
        *q = CPoint::new(q.x * f, q.y * f, q.z * f, q.w * f);
    }
    let b = refined(
        &Curve::new(pw, 3, a.knots().to_vec()).unwrap(),
        &[0.25, 0.5],
        1,
    );
    let spans = certified_rational_distance_by_span(&a, &b).unwrap();
    assert_eq!(spans.len(), 3);
    for i in 0..=1000 {
        let t = f64::from(i) / 1000.0;
        let d = (a.eval(t, Side::Left).unwrap() - b.eval(t, Side::Left).unwrap()).length();
        let s = spans.iter().find(|s| s.from <= t && t <= s.to).unwrap();
        assert!(d <= s.bound, "{t}: {d} > {}", s.bound);
    }
    assert!(certified_rational_distance_by_span(&a, &bezier(&[[0.0; 3], [1.0; 3]])).is_err());
}

/// `add_middle` reads only the knots of the span and those near a candidate; what it adds is what
/// reading every knot for every candidate adds.
#[test]
fn the_middle_knot_added_is_the_one_a_search_of_every_knot_finds() {
    let every = |inner: &[(f64, usize)], mult: &[usize], (a, b): (f64, f64), min_span: f64| {
        let mid = 0.5 * a + 0.5 * b;
        let mut best: Option<(usize, f64)> = None;
        for (i, (u, _)) in inner.iter().enumerate() {
            let spaced = *u >= min_span
                && 1.0 - *u >= min_span
                && (inner.iter().zip(mult)).all(|((v, _), m)| *m == 0 || (u - v).abs() >= min_span);
            let d = (*u - mid).abs();
            if *u > a && *u < b && mult[i] == 0 && spaced && best.is_none_or(|(_, e)| d < e) {
                best = Some((i, d));
            }
        }
        best.map(|(i, _)| i)
    };
    // knots at uneven steps, some of them much closer together than the others
    let mut inner = Vec::new();
    let mut u = 0.0;
    for i in 0..200_u32 {
        u += [1.0, 0.01, 0.4, 0.4, 0.003][(i * i % 7 % 5) as usize];
        inner.push((u, 1));
    }
    for k in &mut inner {
        k.0 /= u + 1.0;
    }
    let mut added = [0_usize; 3];
    for (n, min_span) in added.iter_mut().zip([0.0, 0.002, 0.02]) {
        let mut mult = vec![0; inner.len()];
        loop {
            // every span of the fit in turn, until none takes a knot
            let mut ends = vec![0.0];
            ends.extend(
                inner
                    .iter()
                    .zip(&mult)
                    .filter(|(_, m)| **m > 0)
                    .map(|((u, _), _)| *u),
            );
            ends.push(1.0);
            let before = *n;
            for w in ends.windows(2) {
                let want = every(&inner, &mult, (w[0], w[1]), min_span);
                let mut held = mult.clone();
                if let Some(i) = want {
                    held[i] = 1;
                    *n += 1;
                }
                let grew = add_middle(&inner, &mut mult, (w[0], w[1]), (0.0, 1.0), min_span);
                assert_eq!((grew, &mult), (want.is_some(), &held), "{w:?} {min_span}");
            }
            if *n == before {
                break;
            }
        }
    }
    // with no spacing asked for every knot goes in; spacing leaves some out
    assert_eq!(added[0], inner.len());
    assert!(
        added[1] < added[0] && added[2] < added[1] && added[2] > 0,
        "{added:?}"
    );
}

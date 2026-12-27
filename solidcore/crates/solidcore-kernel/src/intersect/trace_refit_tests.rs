use super::*;
use crate::math::{det, Vec3};
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::srf_basic::Surface as NlSurface;

/// `S(u, v) = (2 u, 3 v, u v / 2)` over the unit square: the bilinear patch on its four corners.
fn saddle() -> Surface {
    let rows = vec![
        vec![
            CPoint::new(0.0, 0.0, 0.0, 1.0),
            CPoint::new(0.0, 3.0, 0.0, 1.0),
        ],
        vec![
            CPoint::new(2.0, 0.0, 0.0, 1.0),
            CPoint::new(2.0, 3.0, 0.5, 1.0),
        ],
    ];
    let net = NlSurface::new(
        rows,
        1,
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
    )
    .unwrap();
    Surface::from(BSplineSurface::from_nurb(net, false))
}

fn image(u: f64, v: f64) -> Vec3 {
    Vec3::new(2.0 * u, 3.0 * v, 0.5 * u * v)
}

/// The UV path `(0.2 + 0.6 t, 0.5 + 0.2 sin 3t)` and its derivative.
fn path(t: f64) -> ([f64; 2], [f64; 2]) {
    (
        [0.2 + 0.6 * t, 0.5 + 0.2 * det::sin(3.0 * t)],
        [0.6, 0.6 * det::cos(3.0 * t)],
    )
}

/// A trace as the intersector writes it: stations with tiny first steps and a tiny run next to
/// the end, each span a cubic Hermite piece (inner knots three times), the 3D curve the path's
/// image and the UV curve the path, on one knot vector.
fn trace() -> (Vec<f64>, Curve, Curve) {
    trace_of(path)
}

/// [`trace`] along any UV path (a point and its derivative at each parameter).
type Path = fn(f64) -> ([f64; 2], [f64; 2]);

fn trace_of(path: Path) -> (Vec<f64>, Curve, Curve) {
    let mut ts = vec![0.0, 1e-7, 3e-6, 5e-5, 1e-3];
    ts.extend((1..40).map(|i| f64::from(i) / 40.0));
    ts.extend([1.0 - 4e-5, 1.0 - 1e-6, 1.0]);
    let mut knots = vec![0.0; 4];
    let (mut p3, mut p2) = (Vec::new(), Vec::new());
    for (i, w) in ts.windows(2).enumerate() {
        let (a, b) = (w[0], w[1]);
        let h = b - a;
        let ((qa, da), (qb, db)) = (path(a), path(b));
        let xa = image(qa[0], qa[1]);
        let xb = image(qb[0], qb[1]);
        let dx = |q: [f64; 2], d: [f64; 2]| {
            Vec3::new(2.0 * d[0], 3.0 * d[1], 0.5 * (d[0] * q[1] + q[0] * d[1]))
        };
        let (ta, tb) = (dx(qa, da), dx(qb, db));
        if i == 0 {
            p3.push(CPoint::new(xa.x, xa.y, xa.z, NOW));
            p2.push(CPoint::new(qa[0], qa[1], NOZ, NOW));
        }
        for x in [xa + ta * (h / 3.0), xb - tb * (h / 3.0), xb] {
            p3.push(CPoint::new(x.x, x.y, x.z, NOW));
        }
        for q in [
            [qa[0] + da[0] * h / 3.0, qa[1] + da[1] * h / 3.0],
            [qb[0] - db[0] * h / 3.0, qb[1] - db[1] * h / 3.0],
            qb,
        ] {
            p2.push(CPoint::new(q[0], q[1], NOZ, NOW));
        }
        knots.extend(if b < 1.0 { vec![b; 3] } else { vec![b; 4] });
    }
    let c3 = NlCurve::new(p3, 3, knots.clone()).unwrap();
    let c2 = NlCurve::new(p2, 3, knots).unwrap();
    (
        ts,
        Curve::from(BSplineCurve::from_nurb(c3, 3, false)),
        Curve::from(BSplineCurve::from_nurb(c2, 2, false)),
    )
}

fn nl(c: &Curve) -> NlCurve {
    let CurveKind::BSpline(b) = c.kind() else {
        panic!("a B-spline")
    };
    let n = b.nurb_ref().unwrap();
    let pw = n
        .cpts()
        .iter()
        .map(|q| CPoint::new(q.x, q.y, if q.z == NOZ { 0.0 } else { q.z }, NOW))
        .collect();
    NlCurve::new(pw, n.degree(), n.knots().to_vec()).unwrap()
}

fn at(c: &NlCurve, t: f64) -> Vec3 {
    c.derivs(t, Side::Right, 0).unwrap()[0]
}

#[test]
fn a_trace_with_tiny_steps_is_refitted_compact_within_its_budget_and_keeps_its_ends() {
    let k = Kernel::default();
    let s = saddle();
    let (ts, c3, c2) = trace();
    let budget = 1e-4;
    let floor = 1e-3;
    let fit = refit_trace(
        &k,
        &[TraceMember::Space(&c3), TraceMember::OnSurface(&c2, &s)],
        budget,
        floor,
    )
    .unwrap()
    .expect("a compact refit");
    assert!(
        fit.after < fit.before / 3,
        "{} -> {}",
        fit.before,
        fit.after
    );
    assert!(fit.bounds.iter().all(|b| *b <= budget), "{:?}", fit.bounds);
    let (f3, f2) = (nl(&fit.curves[0]), nl(&fit.curves[1]));
    let (s3, s2) = (nl(&c3), nl(&c2));
    // one knot vector, no span under the floor
    assert_eq!(f3.knots(), f2.knots());
    let mut breaks = f3.knots().to_vec();
    breaks.dedup();
    assert!(
        breaks.windows(2).all(|w| w[1] - w[0] >= floor),
        "{breaks:?}"
    );
    // the ends are the source's, exactly
    for (f, src) in [(&f3, &s3), (&f2, &s2)] {
        assert_eq!(f.cpts().first(), src.cpts().first());
        assert_eq!(f.cpts().last(), src.cpts().last());
    }
    // the bounds hold the sampled distances: in space, and for the UV curve its image
    let mut samples: Vec<f64> = (0..=2000).map(|i| f64::from(i) / 2000.0).collect();
    samples.extend(ts.iter().copied());
    for t in samples {
        assert!(
            (at(&f3, t) - at(&s3, t)).length() <= fit.bounds[0],
            "3D at {t}"
        );
        let (a, b) = (at(&f2, t), at(&s2, t));
        let gap = (image(a.x, a.y) - image(b.x, b.y)).length();
        assert!(
            gap <= fit.bounds[1],
            "UV image at {t}: {gap} > {}",
            fit.bounds[1]
        );
    }
}

#[test]
fn a_member_off_any_proved_surface_or_off_the_family_is_left_as_it_is() {
    let k = Kernel::default();
    let s = saddle();
    let (_, c3, c2) = trace();
    // members on different knots
    let line = NlCurve::new(
        vec![
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(1.0, 0.0, 0.0, NOW),
        ],
        1,
        vec![0.0, 0.0, 1.0, 1.0],
    )
    .unwrap();
    let other = Curve::from(BSplineCurve::from_nurb(line, 3, false));
    let none = refit_trace(
        &k,
        &[TraceMember::Space(&c3), TraceMember::Space(&other)],
        1e-4,
        0.0,
    );
    assert!(none.unwrap().is_none());
    // a budget under rounding: nothing is proved within, the source stays
    let tiny = refit_trace(&k, &[TraceMember::OnSurface(&c2, &s)], 1e-300, 0.0);
    assert!(tiny.unwrap().is_none());
    // hostile numbers are refused, not a panic
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(refit_trace(&k, &[TraceMember::Space(&c3)], bad, 0.0).is_err());
        assert!(refit_trace(&k, &[TraceMember::Space(&c3)], 1e-4, -bad.abs() - 1.0).is_err());
    }
    assert!(refit_trace(&k, &[], 1e-4, 0.0).is_err());
}

/// The path `(0.6 t, 0.5 + 0.2 sin 3t)`: it starts on the domain's edge `u = 0`.
fn from_the_edge(t: f64) -> ([f64; 2], [f64; 2]) {
    (
        [0.6 * t, 0.5 + 0.2 * det::sin(3.0 * t)],
        [0.6, 0.6 * det::cos(3.0 * t)],
    )
}

/// The path `(0, 0.1 + 0.8 t + 0.05 sin 3t)`: it runs along the domain's edge `u = 0`.
fn along_the_edge(t: f64) -> ([f64; 2], [f64; 2]) {
    (
        [0.0, 0.1 + 0.8 * t + 0.05 * det::sin(3.0 * t)],
        [0.0, 0.8 + 0.15 * det::cos(3.0 * t)],
    )
}

#[test]
fn a_trace_touching_the_domain_edge_is_refitted_inside_the_domain_or_left_as_it_is() {
    let k = Kernel::default();
    let s = saddle();
    for path in [from_the_edge as Path, along_the_edge] {
        let (ts, c3, c2) = trace_of(path);
        let refit = refit_trace(
            &k,
            &[TraceMember::Space(&c3), TraceMember::OnSurface(&c2, &s)],
            1e-4,
            1e-3,
        )
        .unwrap();
        let Some(fit) = refit else {
            continue;
        };
        let (f2, s2) = (nl(&fit.curves[1]), nl(&c2));
        // never outside the surface's domain: every control point in the unit square
        for q in f2.cpts() {
            assert!(
                (0.0..=1.0).contains(&q.x) && (0.0..=1.0).contains(&q.y),
                "{q:?}"
            );
        }
        assert_eq!(f2.cpts().first(), s2.cpts().first());
        let mut samples: Vec<f64> = (0..=2000).map(|i| f64::from(i) / 2000.0).collect();
        samples.extend(ts.iter().copied());
        for t in samples {
            let (a, b) = (at(&f2, t), at(&s2, t));
            let gap = (image(a.x, a.y) - image(b.x, b.y)).length();
            assert!(
                gap <= fit.bounds[1],
                "UV image at {t}: {gap} > {}",
                fit.bounds[1]
            );
        }
    }
}

#[test]
fn a_family_left_as_it_is_says_why() {
    let k = Kernel::default();
    let s = saddle();
    let (_, c3, c2) = trace();
    let line = NlCurve::new(
        vec![
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(1.0, 0.0, 0.0, NOW),
        ],
        1,
        vec![0.0, 0.0, 1.0, 1.0],
    )
    .unwrap();
    let other = Curve::from(BSplineCurve::from_nurb(line, 3, false));
    let why = |members: &[TraceMember<'_>], budget: f64| {
        refit_trace_or_skip(&k, members, budget, 0.0).unwrap().err()
    };
    assert_eq!(
        why(&[TraceMember::Space(&c3), TraceMember::Space(&other)], 1e-4),
        Some(TraceSkip::KnotsDiffer)
    );
    assert!(matches!(
        why(&[TraceMember::OnSurface(&c2, &s)], 1e-300),
        Some(TraceSkip::PastBudget { member: 0, .. } | TraceSkip::NotFewer)
    ));
    // a uv curve off the saddle's unit square
    let shifted = {
        let n = nl(&c2);
        let pw = n
            .cpts()
            .iter()
            .map(|q| CPoint::new(q.x + 1.0, q.y, NOZ, NOW))
            .collect();
        Curve::from(BSplineCurve::from_nurb(
            NlCurve::new(pw, n.degree(), n.knots().to_vec()).unwrap(),
            2,
            false,
        ))
    };
    assert_eq!(
        why(&[TraceMember::OnSurface(&shifted, &s)], 1e-4),
        Some(TraceSkip::OffDomain { member: 0 })
    );
    // and the families it refits are refit_trace's
    let ok = refit_trace_or_skip(
        &k,
        &[TraceMember::Space(&c3), TraceMember::OnSurface(&c2, &s)],
        1e-4,
        1e-3,
    )
    .unwrap();
    assert!(ok.is_ok());
}

/// The path `(0.8 + 0.24 t, 0.3 + 0.4 t + 0.05 sin 3t)`: it runs past the saddle's `u = 1`.
fn past_the_edge(t: f64) -> ([f64; 2], [f64; 2]) {
    (
        [0.8 + 0.24 * t, 0.3 + 0.4 * t + 0.05 * det::sin(3.0 * t)],
        [0.24, 0.4 + 0.15 * det::cos(3.0 * t)],
    )
}

/// An offset that evaluates past its base's domain on its extension (the shell's extended
/// offsets): a uv curve running past the base's `u = 1` is bounded by the base's partials inside
/// and the extension's outside, and its image stays within the bound.
#[test]
fn a_trace_past_an_offsets_base_is_bounded_on_its_extension() {
    use crate::geom::extent2d::SS_NONE;
    use crate::geom::vector2d::Point2;
    use crate::surface::offset_surface::OffsetSurface;
    let k = Kernel::default();
    let mut off = OffsetSurface::new(&k, 0.5, saddle(), true, SS_NONE).unwrap();
    off.set_allow_extension(true);
    let s = Surface::from(off);
    // an evaluation past the base makes the extension the offset then holds
    s.evaluate_point(&k, Point2::new(1.06, 0.5)).unwrap();
    let (ts, _, c2) = trace_of(past_the_edge);
    let fit = match refit_trace_or_skip(&k, &[TraceMember::OnSurface(&c2, &s)], 1e-4, 1e-3).unwrap()
    {
        Ok(fit) => fit,
        Err(why) => panic!("left as it is: {why:?}"),
    };
    assert!(fit.after < fit.before, "{} -> {}", fit.before, fit.after);
    let (f2, s2) = (nl(&fit.curves[0]), nl(&c2));
    let mut samples: Vec<f64> = (0..=1000).map(|i| f64::from(i) / 1000.0).collect();
    samples.extend(ts.iter().copied());
    for t in samples {
        let (a, b) = (at(&f2, t), at(&s2, t));
        let pa = s.evaluate_point(&k, Point2::new(a.x, a.y)).unwrap();
        let pb = s.evaluate_point(&k, Point2::new(b.x, b.y)).unwrap();
        let gap = (pa - pb).length();
        assert!(gap <= fit.bounds[0], "at {t}: {gap} > {}", fit.bounds[0]);
    }
}

/// An offset with no extension reads its base's net only: a trace starting on the base's edge
/// `u = 0` is refitted with its span boxes and its fit inside the base's domain (a closed loft's
/// offset wraps at its seam rather than extending: the boxes the growth carries past the seam are
/// cut back to the base), or left as it is.
#[test]
fn an_offsets_trace_on_its_bases_edge_stays_on_the_base() {
    use crate::geom::extent2d::SS_NONE;
    use crate::geom::vector2d::Point2;
    use crate::surface::offset_surface::OffsetSurface;
    let k = Kernel::default();
    let s = Surface::from(OffsetSurface::new(&k, 0.5, saddle(), true, SS_NONE).unwrap());
    let (ts, _, c2) = trace_of(from_the_edge);
    let fit = match refit_trace_or_skip(&k, &[TraceMember::OnSurface(&c2, &s)], 1e-4, 1e-3).unwrap()
    {
        Ok(fit) => fit,
        Err(why) => panic!("left as it is: {why:?}"),
    };
    let (f2, s2) = (nl(&fit.curves[0]), nl(&c2));
    for q in f2.cpts() {
        assert!(
            (0.0..=1.0).contains(&q.x) && (0.0..=1.0).contains(&q.y),
            "{q:?}"
        );
    }
    let mut samples: Vec<f64> = (0..=1000).map(|i| f64::from(i) / 1000.0).collect();
    samples.extend(ts.iter().copied());
    for t in samples {
        let (a, b) = (at(&f2, t), at(&s2, t));
        let pa = s.evaluate_point(&k, Point2::new(a.x, a.y)).unwrap();
        let pb = s.evaluate_point(&k, Point2::new(b.x, b.y)).unwrap();
        assert!((pa - pb).length() <= fit.bounds[0], "at {t}");
    }
}

/// The saddle's net with a knot line at `u = 1/2` of multiplicity its degree (1), the middle
/// row `mid`: the saddle itself (refined there, G1 across the line) for its own middle row,
/// a net that turns at the line for another.
fn saddle_with_line(mid: [[f64; 3]; 2]) -> Surface {
    saddle_with_line_weighted(mid, 1.0)
}

/// [`saddle_with_line`] with its middle row's weight `w` (homogeneous points `(x w, y w, z w)`).
fn saddle_with_line_weighted(mid: [[f64; 3]; 2], w: f64) -> Surface {
    let p = |q: [f64; 3]| CPoint::new(q[0] * w, q[1] * w, q[2] * w, w);
    let rows = vec![
        vec![
            CPoint::new(0.0, 0.0, 0.0, 1.0),
            CPoint::new(0.0, 3.0, 0.0, 1.0),
        ],
        vec![p(mid[0]), p(mid[1])],
        vec![
            CPoint::new(2.0, 0.0, 0.0, 1.0),
            CPoint::new(2.0, 3.0, 0.5, 1.0),
        ],
    ];
    let net = NlSurface::new(
        rows,
        1,
        1,
        vec![0.0, 0.0, 0.5, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
    )
    .unwrap();
    Surface::from(BSplineSurface::from_nurb(net, false))
}

/// An offset whose base holds a knot line of multiplicity its degree (only C0 by its knots:
/// the shell's extended base, whose old end knots are inside its domain) is refitted across
/// the line where its net is G1 there (the legs either side in one ratio): the span boxes are
/// cut at the line and the offset's jump across it, proved to rounding, comes off the budget;
/// the image stays within the bound. Where the net turns at the line the offset's normal
/// jumps, and the box is left unproved.
#[test]
fn an_offset_is_refitted_across_its_bases_g1_knot_line_and_not_across_a_turn() {
    use crate::geom::extent2d::SS_NONE;
    use crate::geom::vector2d::Point2;
    use crate::intersect::surface_drop_lib::boundary_moves::SpeedRefusal;
    use crate::surface::offset_surface::OffsetSurface;
    let k = Kernel::default();
    // (the path runs u from 0.2 to 0.8, across the line)
    let (ts, _, c2) = trace_of(path);
    let smooth = Surface::from(
        OffsetSurface::new(
            &k,
            0.5,
            saddle_with_line([[1.0, 0.0, 0.0], [1.0, 3.0, 0.25]]),
            true,
            SS_NONE,
        )
        .unwrap(),
    );
    let fit = match refit_trace_or_skip(&k, &[TraceMember::OnSurface(&c2, &smooth)], 1e-4, 1e-3)
        .unwrap()
    {
        Ok(fit) => fit,
        Err(why) => panic!("left as it is: {why:?}"),
    };
    assert!(fit.after < fit.before, "{} -> {}", fit.before, fit.after);
    let (f2, s2) = (nl(&fit.curves[0]), nl(&c2));
    let mut samples: Vec<f64> = (0..=1000).map(|i| f64::from(i) / 1000.0).collect();
    samples.extend(ts.iter().copied());
    for t in samples {
        let (a, b) = (at(&f2, t), at(&s2, t));
        let pa = smooth.evaluate_point(&k, Point2::new(a.x, a.y)).unwrap();
        let pb = smooth.evaluate_point(&k, Point2::new(b.x, b.y)).unwrap();
        let gap = (pa - pb).length();
        assert!(gap <= fit.bounds[0], "at {t}: {gap} > {}", fit.bounds[0]);
    }
    // a polynomial net stored with weights a rounding off 1 (as a shell's extended base is):
    // refitted across the line the same way
    let rounded = Surface::from(
        OffsetSurface::new(
            &k,
            0.5,
            saddle_with_line_weighted(
                [[1.0, 0.0, 0.0], [1.0, 3.0, 0.25]],
                1.0 + 6.0 * f64::EPSILON,
            ),
            true,
            SS_NONE,
        )
        .unwrap(),
    );
    match refit_trace_or_skip(&k, &[TraceMember::OnSurface(&c2, &rounded)], 1e-4, 1e-3).unwrap() {
        Ok(fit) => assert!(fit.after < fit.before),
        Err(why) => panic!("left as it is: {why:?}"),
    }
    let turned = Surface::from(
        OffsetSurface::new(
            &k,
            0.5,
            saddle_with_line([[1.0, 0.0, 0.3], [1.0, 3.0, 0.3]]),
            true,
            SS_NONE,
        )
        .unwrap(),
    );
    // (where the net turns, the spans across the line are kept as they are and the parts
    // either side refitted: never a fit across the turn)
    let fit = match refit_trace_or_skip(&k, &[TraceMember::OnSurface(&c2, &turned)], 1e-4, 1e-3)
        .unwrap()
    {
        Ok(fit) => fit,
        Err(why) => panic!("left as it is: {why:?}"),
    };
    assert!(fit.after < fit.before, "{} -> {}", fit.before, fit.after);
    let (f2, s2) = (nl(&fit.curves[0]), nl(&c2));
    assert_kept_across(&f2, &s2, 0.5);
    for t in (0..=1000).map(|i| f64::from(i) / 1000.0) {
        let (a, b) = (at(&f2, t), at(&s2, t));
        let pa = turned.evaluate_point(&k, Point2::new(a.x, a.y)).unwrap();
        let pb = turned.evaluate_point(&k, Point2::new(b.x, b.y)).unwrap();
        assert!((pa - pb).length() <= fit.bounds[0], "at {t}");
    }
    // a smooth source across the turn (no C0 joint to cut it at) stays unproved
    let smooth_across = Curve::from(BSplineCurve::from_nurb(
        NlCurve::new(
            (0..7)
                .map(|i| CPoint::new(0.2 + 0.1 * f64::from(i), 0.5, NOZ, NOW))
                .collect(),
            3,
            vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0],
        )
        .unwrap(),
        2,
        false,
    ));
    match refit_trace_or_skip(
        &k,
        &[TraceMember::OnSurface(&smooth_across, &turned)],
        1e-4,
        1e-3,
    )
    .unwrap()
    {
        Err(TraceSkip::SpeedUnproved {
            part: 0,
            why: SpeedRefusal::KnotJump,
            ..
        }) => {}
        other => panic!("refitted across a turn: {other:?}"),
    }
}

/// Every span of the source `s` whose polygon reaches both sides of the line `u = kn` (or onto
/// it, but for the curve's ends) is in the fit `f` exactly: the same points at its parameters.
fn assert_kept_across(f: &NlCurve, s: &NlCurve, kn: f64) {
    let (p, knots, pts) = (s.degree(), s.knots(), s.cpts());
    let mut kept = 0;
    for i in p..pts.len() {
        let (a, b) = (knots[i], knots[i + 1]);
        if a >= b {
            continue;
        }
        let poly = &pts[i - p..=i];
        let inner = |q: &&CPoint| q != &&pts[0] && q != &&pts[pts.len() - 1];
        let below = poly.iter().filter(inner).any(|q| q.x <= kn);
        let above = poly.iter().filter(inner).any(|q| q.x >= kn);
        let lo = poly.iter().any(|q| q.x < kn);
        let hi = poly.iter().any(|q| q.x > kn);
        if !((lo && hi) || (below && above)) {
            continue;
        }
        kept += 1;
        for j in 0..16 {
            let t = a + (b - a) * f64::from(j) / 16.0;
            assert_eq!(at(f, t), at(s, t), "span [{a}, {b}] at {t}");
        }
    }
    assert!(kept > 0, "no span across the line");
}

/// The UV path `(0.5 - 2.3e-6 + 0.35 t, 0.5 + 0.2 sin 3t)`: as [`beside_the_line`], but
/// starting a rounding on the near side of the line (as the T-5017 vase's traces end next to
/// its flutes' creases).
fn from_past_the_line(t: f64) -> ([f64; 2], [f64; 2]) {
    (
        [0.5 - 2.3e-6 + 0.35 * t, 0.5 + 0.2 * det::sin(3.0 * t)],
        [0.35, 0.6 * det::cos(3.0 * t)],
    )
}

/// A trace that starts a sliver on the wrong side of a crease of an offset's base and crosses
/// it in its first steps is refitted with the spans across the crease kept as they are (its
/// end with them, exactly) and the rest refitted on its side; the image stays within the bound.
#[test]
fn an_offsets_trace_starting_a_sliver_past_a_crease_keeps_its_crossing_and_is_refitted() {
    use crate::geom::extent2d::SS_NONE;
    use crate::geom::vector2d::Point2;
    use crate::surface::offset_surface::OffsetSurface;
    let k = Kernel::default();
    let turned = Surface::from(
        OffsetSurface::new(
            &k,
            0.5,
            saddle_with_line([[1.0, 0.0, 0.3], [1.0, 3.0, 0.3]]),
            true,
            SS_NONE,
        )
        .unwrap(),
    );
    let (ts, c3, c2) = trace_of(from_past_the_line);
    let fit = match refit_trace_or_skip(
        &k,
        &[
            TraceMember::Space(&c3),
            TraceMember::OnSurface(&c2, &turned),
        ],
        1e-4,
        1e-3,
    )
    .unwrap()
    {
        Ok(fit) => fit,
        Err(why) => panic!("left as it is: {why:?}"),
    };
    assert!(fit.after < fit.before, "{} -> {}", fit.before, fit.after);
    let (f3, s3) = (nl(&fit.curves[0]), nl(&c3));
    let (f2, s2) = (nl(&fit.curves[1]), nl(&c2));
    assert_eq!(f2.cpts().first(), s2.cpts().first());
    assert_eq!(f2.cpts().last(), s2.cpts().last());
    assert_eq!(f3.knots(), f2.knots());
    assert_kept_across(&f2, &s2, 0.5);
    let mut samples: Vec<f64> = (0..=1000).map(|i| f64::from(i) / 1000.0).collect();
    samples.extend(ts.iter().copied());
    for t in samples {
        assert!(
            (at(&f3, t) - at(&s3, t)).length() <= fit.bounds[0],
            "3D at {t}"
        );
        let (a, b) = (at(&f2, t), at(&s2, t));
        let pa = turned.evaluate_point(&k, Point2::new(a.x, a.y)).unwrap();
        let pb = turned.evaluate_point(&k, Point2::new(b.x, b.y)).unwrap();
        assert!((pa - pb).length() <= fit.bounds[1], "at {t}");
    }
}

/// A net joined at a knot line (the knot once more than its degree, its two rows there one
/// row twice, as a surface joined to its extension is) is refitted across the line as one that
/// runs through the row, where it is G1 there.
#[test]
fn an_offset_is_refitted_across_its_bases_joined_g1_knot_line() {
    use crate::geom::extent2d::SS_NONE;
    use crate::geom::vector2d::Point2;
    use crate::surface::offset_surface::OffsetSurface;
    let k = Kernel::default();
    let (ts, _, c2) = trace_of(path);
    let row = |x: f64, z: f64| vec![CPoint::new(x, 0.0, 0.0, 1.0), CPoint::new(x, 3.0, z, 1.0)];
    let net = NlSurface::new(
        vec![row(0.0, 0.0), row(1.0, 0.25), row(1.0, 0.25), row(2.0, 0.5)],
        1,
        1,
        vec![0.0, 0.0, 0.5, 0.5, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
    )
    .unwrap();
    let joined = Surface::from(
        OffsetSurface::new(
            &k,
            0.5,
            Surface::from(BSplineSurface::from_nurb(net, false)),
            true,
            SS_NONE,
        )
        .unwrap(),
    );
    let fit = match refit_trace_or_skip(&k, &[TraceMember::OnSurface(&c2, &joined)], 1e-4, 1e-3)
        .unwrap()
    {
        Ok(fit) => fit,
        Err(why) => panic!("left as it is: {why:?}"),
    };
    let (f2, s2) = (nl(&fit.curves[0]), nl(&c2));
    let mut samples: Vec<f64> = (0..=1000).map(|i| f64::from(i) / 1000.0).collect();
    samples.extend(ts.iter().copied());
    for t in samples {
        let (a, b) = (at(&f2, t), at(&s2, t));
        let pa = joined.evaluate_point(&k, Point2::new(a.x, a.y)).unwrap();
        let pb = joined.evaluate_point(&k, Point2::new(b.x, b.y)).unwrap();
        assert!((pa - pb).length() <= fit.bounds[0], "at {t}");
    }
}

/// The UV path `(0.5 + 0.35 t, 0.5 + 0.2 sin 3t)`: it starts on the line `u = 1/2` and keeps
/// to its far side.
fn beside_the_line(t: f64) -> ([f64; 2], [f64; 2]) {
    (
        [0.5 + 0.35 * t, 0.5 + 0.2 * det::sin(3.0 * t)],
        [0.35, 0.6 * det::cos(3.0 * t)],
    )
}

/// A trace that keeps to one side of a crease of an offset's base (a knot line where the net
/// turns, the offset's normal jumping there), starting on it, is refitted with its boxes cut to
/// that side and its fit kept there; the image stays within the bound.
#[test]
fn an_offsets_trace_beside_a_crease_of_its_base_is_refitted_on_its_side() {
    use crate::geom::extent2d::SS_NONE;
    use crate::geom::vector2d::Point2;
    use crate::surface::offset_surface::OffsetSurface;
    let k = Kernel::default();
    let turned = Surface::from(
        OffsetSurface::new(
            &k,
            0.5,
            saddle_with_line([[1.0, 0.0, 0.3], [1.0, 3.0, 0.3]]),
            true,
            SS_NONE,
        )
        .unwrap(),
    );
    let (ts, _, c2) = trace_of(beside_the_line);
    let fit = match refit_trace_or_skip(&k, &[TraceMember::OnSurface(&c2, &turned)], 1e-4, 1e-3)
        .unwrap()
    {
        Ok(fit) => fit,
        Err(why) => panic!("left as it is: {why:?}"),
    };
    assert!(fit.after < fit.before, "{} -> {}", fit.before, fit.after);
    let (f2, s2) = (nl(&fit.curves[0]), nl(&c2));
    for q in f2.cpts() {
        assert!(q.x >= 0.5, "{q:?}");
    }
    let mut samples: Vec<f64> = (0..=1000).map(|i| f64::from(i) / 1000.0).collect();
    samples.extend(ts.iter().copied());
    for t in samples {
        let (a, b) = (at(&f2, t), at(&s2, t));
        let pa = turned.evaluate_point(&k, Point2::new(a.x, a.y)).unwrap();
        let pb = turned.evaluate_point(&k, Point2::new(b.x, b.y)).unwrap();
        assert!((pa - pb).length() <= fit.bounds[0], "at {t}");
    }
}

/// A trace whose stations hold runs of spans under the floor (at its start, a span of `2e-8`
/// in its middle between two stations held three times, and at its end), as a fit keeps them
/// where they sit between held knots, has each run collapsed into one C0 joint: no span under
/// the floor, the ends exact, fewer control points, and each member within its bound of its
/// source at every parameter (the 3D curve in space, the UV curve's image). A budget under
/// the runs' image sizes keeps the family as it is.
#[test]
fn a_run_of_spans_under_the_floor_is_collapsed_into_one_joint_within_its_bound() {
    let k = Kernel::default();
    let s = saddle();
    let (c3, c2) = {
        // the trace's stations with a 2e-8 span after 0.5
        let (_, c3, c2) = trace();
        let (s3, s2) = (nl(&c3), nl(&c2));
        let mid = 0.5;
        let ins = vec![mid + 2e-8; 3];
        let r3 = s3.refine(&ins).unwrap();
        let mut r2 = s2.refine(&ins).unwrap();
        for q in r2.cpts_mut() {
            q.z = NOZ;
        }
        (
            Curve::from(BSplineCurve::from_nurb(r3, 3, false)),
            Curve::from(BSplineCurve::from_nurb(r2, 2, false)),
        )
    };
    let floor = 1e-3;
    let (s3, s2) = (nl(&c3), nl(&c2));
    let before = s3.cpts().len();
    let refit = TraceRefit {
        curves: vec![c3.clone(), c2.clone()],
        bounds: vec![0.0, 0.0],
        before: before + 1,
        after: before,
    };
    let members = [TraceMember::Space(&c3), TraceMember::OnSurface(&c2, &s)];
    let budget = 1e-2;
    let out = collapse_short_runs(&k, &members, refit.clone(), budget, floor);
    let (f3, f2) = (nl(&out.curves[0]), nl(&out.curves[1]));
    assert!(out.after < before, "{} -> {}", before, out.after);
    assert_eq!(f3.knots(), f2.knots());
    let mut breaks = f3.knots().to_vec();
    breaks.dedup();
    assert!(
        breaks.windows(2).all(|w| w[1] - w[0] >= floor),
        "{breaks:?}"
    );
    assert_eq!(breaks.first(), Some(&0.0));
    assert_eq!(breaks.last(), Some(&1.0));
    for (f, src) in [(&f3, &s3), (&f2, &s2)] {
        assert_eq!(f.cpts().first(), src.cpts().first());
        assert_eq!(f.cpts().last(), src.cpts().last());
    }
    assert!(out.bounds.iter().all(|b| *b <= budget), "{:?}", out.bounds);
    let mut samples: Vec<f64> = (0..=4000).map(|i| f64::from(i) / 4000.0).collect();
    samples.extend([
        1e-7,
        3e-6,
        5e-5,
        1e-3,
        0.5,
        0.5 + 1e-8,
        0.5 + 2e-8,
        1.0 - 4e-5,
        1.0 - 1e-6,
    ]);
    for t in samples {
        let gap = (at(&f3, t) - at(&s3, t)).length();
        assert!(
            gap <= out.bounds[0],
            "3D at {t}: {gap:e} > {:e}",
            out.bounds[0]
        );
        let (a, b) = (at(&f2, t), at(&s2, t));
        let gap = (image(a.x, a.y) - image(b.x, b.y)).length();
        assert!(
            gap <= out.bounds[1],
            "UV image at {t}: {gap:e} > {:e}",
            out.bounds[1]
        );
    }
    // a budget under the runs' image sizes: nothing collapsed
    let kept = collapse_short_runs(&k, &members, refit, 1e-9, floor);
    assert_eq!(nl(&kept.curves[0]).knots(), s3.knots());
    assert_eq!(kept.after, before);
}

/// Two runs under the floor inside one trace piece (simple knots between the stations `0.5`
/// and `0.525`) are each collapsed over the run and the one span after it, so their moves do
/// not meet: the family's bound with both collapsed is the larger of the two alone, not their
/// sum, and each member stays within it of its source at every parameter.
#[test]
fn runs_under_the_floor_in_one_piece_are_collapsed_over_parameters_that_do_not_meet() {
    let k = Kernel::default();
    let s = saddle();
    let (_, c3, c2) = trace();
    let (t3, t2) = (nl(&c3), nl(&c2));
    let family = |ins: &[f64]| {
        let r3 = t3.refine(ins).unwrap();
        let mut r2 = t2.refine(ins).unwrap();
        for q in r2.cpts_mut() {
            q.z = NOZ;
        }
        (
            Curve::from(BSplineCurve::from_nurb(r3, 3, false)),
            Curve::from(BSplineCurve::from_nurb(r2, 2, false)),
        )
    };
    let (floor, budget) = (1e-3, 1e-2);
    let collapsed = |ins: &[f64]| {
        let (c3, c2) = family(ins);
        let before = nl(&c3).cpts().len();
        let refit = TraceRefit {
            curves: vec![c3.clone(), c2.clone()],
            bounds: vec![0.0, 0.0],
            // (a dense source: the joints inserted at the runs and past them add points)
            before: before + 100,
            after: before,
        };
        let members = [TraceMember::Space(&c3), TraceMember::OnSurface(&c2, &s)];
        (
            collapse_short_runs(&k, &members, refit, budget, floor),
            c3,
            c2,
        )
    };
    let (one, _, _) = collapsed(&[0.505, 0.505 + 2e-8, 0.52]);
    let (two, _, _) = collapsed(&[0.515, 0.515 + 2e-8, 0.52]);
    let (both, c3, c2) = collapsed(&[0.505, 0.505 + 2e-8, 0.515, 0.515 + 2e-8, 0.52]);
    let mut breaks = nl(&both.curves[0]).knots().to_vec();
    breaks.dedup();
    assert!(
        breaks.windows(2).all(|w| w[1] - w[0] >= floor),
        "{breaks:?}"
    );
    for m in 0..2 {
        let (a, b, ab) = (one.bounds[m], two.bounds[m], both.bounds[m]);
        assert!(a > 0.0 && b > 0.0, "{a:e} {b:e}");
        assert!(
            ab <= a.max(b) * (1.0 + 1e-9),
            "member {m}: {ab:e} past {a:e}, {b:e}"
        );
    }
    let (f3, f2, s3, s2) = (nl(&both.curves[0]), nl(&both.curves[1]), nl(&c3), nl(&c2));
    let mut samples: Vec<f64> = (0..=4000)
        .map(|i| 0.49 + 0.04 * f64::from(i) / 4000.0)
        .collect();
    samples.extend([
        0.505,
        0.505 + 1e-8,
        0.505 + 2e-8,
        0.515,
        0.515 + 1e-8,
        0.515 + 2e-8,
    ]);
    for t in samples {
        let gap = (at(&f3, t) - at(&s3, t)).length();
        assert!(
            gap <= both.bounds[0],
            "3D at {t}: {gap:e} > {:e}",
            both.bounds[0]
        );
        let (a, b) = (at(&f2, t), at(&s2, t));
        let gap = (image(a.x, a.y) - image(b.x, b.y)).length();
        assert!(
            gap <= both.bounds[1],
            "UV image at {t}: {gap:e} > {:e}",
            both.bounds[1]
        );
    }
}

/// A trace collapsed as it is, with no fit ([`collapse_trace`]): its runs under the floor are
/// gone, every other span is the source's own (its knots past the runs and its ends kept), and
/// each member is within its bound of its source at every parameter. A trace with no span
/// under the floor is left (`None`).
#[test]
fn a_trace_is_collapsed_as_it_is_within_its_bound() {
    let k = Kernel::default();
    let s = saddle();
    let (_, c3, c2) = trace();
    let (s3, s2) = (nl(&c3), nl(&c2));
    let members = [TraceMember::Space(&c3), TraceMember::OnSurface(&c2, &s)];
    let (floor, budget) = (1e-3, 1e-2);
    let out = collapse_trace(&k, &members, budget, floor)
        .unwrap()
        .unwrap();
    let (f3, f2) = (nl(&out.curves[0]), nl(&out.curves[1]));
    assert!(out.after < s3.cpts().len());
    let mut breaks = f3.knots().to_vec();
    breaks.dedup();
    assert!(
        breaks.windows(2).all(|w| w[1] - w[0] >= floor),
        "{breaks:?}"
    );
    // the stations away from the runs are the source's own knots
    for i in 2..39 {
        let x = f64::from(i) / 40.0;
        assert!(breaks.contains(&x), "{x}");
    }
    for (f, src) in [(&f3, &s3), (&f2, &s2)] {
        assert_eq!(f.cpts().first(), src.cpts().first());
        assert_eq!(f.cpts().last(), src.cpts().last());
    }
    assert!(out.bounds.iter().all(|b| *b <= budget), "{:?}", out.bounds);
    let mut samples: Vec<f64> = (0..=4000).map(|i| f64::from(i) / 4000.0).collect();
    samples.extend([1e-7, 3e-6, 5e-5, 1e-3, 1.0 - 4e-5, 1.0 - 1e-6]);
    for t in samples {
        let gap = (at(&f3, t) - at(&s3, t)).length();
        assert!(
            gap <= out.bounds[0],
            "3D at {t}: {gap:e} > {:e}",
            out.bounds[0]
        );
        let (a, b) = (at(&f2, t), at(&s2, t));
        let gap = (image(a.x, a.y) - image(b.x, b.y)).length();
        assert!(
            gap <= out.bounds[1],
            "UV image at {t}: {gap:e} > {:e}",
            out.bounds[1]
        );
    }
    // nothing under a floor below the shortest span
    assert!(collapse_trace(&k, &members, budget, 1e-8)
        .unwrap()
        .is_none());
}

/// The path `(0.6 + (0.4 + 1e-7) t, 0.3 + 0.4 t + 0.05 sin 3t)`: it ends `1e-7` past the
/// saddle's `u = 1`.
fn a_rounding_past(t: f64) -> ([f64; 2], [f64; 2]) {
    (
        [
            0.6 + (0.4 + 1e-7) * t,
            0.3 + 0.4 * t + 0.05 * det::sin(3.0 * t),
        ],
        [0.4 + 1e-7, 0.4 + 0.15 * det::cos(3.0 * t)],
    )
}

/// An offset that may not extend evaluates a point past its base at that point clamped: a UV
/// curve ending a rounding past the base's `u = 1` is fitted with its control points clamped
/// into the domain, the move charged to its bound, its 3D ends the same points and its image
/// within the bound. An offset that may extend holds no such clamp: it is left as it is.
#[test]
fn a_trace_a_rounding_past_a_clamping_offset_is_clamped_and_charged() {
    use crate::geom::extent2d::SS_NONE;
    use crate::geom::vector2d::Point2;
    use crate::surface::offset_surface::OffsetSurface;
    let k = Kernel::default();
    let off = OffsetSurface::new(&k, 0.5, saddle(), true, SS_NONE).unwrap();
    assert!(!off.allow_extension());
    let s = Surface::from(off);
    let (ts, _, c2) = trace_of(a_rounding_past);
    let fit = match refit_trace_or_skip(&k, &[TraceMember::OnSurface(&c2, &s)], 1e-4, 1e-3).unwrap()
    {
        Ok(fit) => fit,
        Err(why) => panic!("left as it is: {why:?}"),
    };
    assert!(fit.after < fit.before, "{} -> {}", fit.before, fit.after);
    let (f2, s2) = (nl(&fit.curves[0]), nl(&c2));
    assert!(f2.cpts().iter().all(|q| q.x <= 1.0));
    let image = |c: &NlCurve, t: f64| {
        let a = at(c, t);
        s.evaluate_point(&k, Point2::new(a.x, a.y)).unwrap()
    };
    assert_eq!(image(&f2, 0.0), image(&s2, 0.0));
    assert_eq!(image(&f2, 1.0), image(&s2, 1.0));
    let mut samples: Vec<f64> = (0..=1000).map(|i| f64::from(i) / 1000.0).collect();
    samples.extend(ts.iter().copied());
    for t in samples {
        let gap = (image(&f2, t) - image(&s2, t)).length();
        assert!(gap <= fit.bounds[0], "at {t}: {gap} > {}", fit.bounds[0]);
    }
    // an offset that may extend: left as it is
    let mut ext = OffsetSurface::new(&k, 0.5, saddle(), true, SS_NONE).unwrap();
    ext.set_allow_extension(true);
    let ext = Surface::from(ext);
    assert!(matches!(
        refit_trace_or_skip(&k, &[TraceMember::OnSurface(&c2, &ext)], 1e-4, 1e-3).unwrap(),
        Err(TraceSkip::OffDomain { member: 0 })
    ));
}

/// A trace whose last short span hooks round (its end tangent turned a quarter turn, as past a
/// crease of the surface it is drawn on) gets one smooth span there: the curve's ends and
/// parameters stay, the long part is the source's, and the last span leaves the joint along the
/// path and turns by no more than the path does. A trace with no short end is left alone.
#[test]
fn a_hooked_short_run_at_an_end_is_drawn_as_one_smooth_span() {
    let (_, _, uv) = trace();
    let source = nl(&uv);
    let mut pts = source.cpts().to_vec();
    let n = pts.len();
    // the end tangent turned: the path runs down and to the right there, the hook straight up
    let end = pts[n - 1];
    pts[n - 2] = CPoint::new(end.x, end.y - 1e-6, end.z, end.w);
    let hooked = NlCurve::new(pts, 3, source.knots().to_vec()).unwrap();
    let hooked = Curve::from(BSplineCurve::from_nurb(hooked, 2, false));
    let made = nl(&smooth_short_ends(&hooked, 1e-3).expect("two short ends"));
    assert!(same_ends(&made, &source));
    let mut breaks = made.knots().to_vec();
    breaks.dedup();
    // each run is the one end span now, as long as the run was; every span between is long
    let inner = &breaks[1..breaks.len() - 1];
    assert!(inner.windows(2).all(|w| w[1] - w[0] >= 1e-3), "{breaks:?}");
    for i in 0..=1000 {
        let t = f64::from(i) / 1000.0;
        let (q, d) = path(t);
        let p = at(&made, t);
        // (the parabola over a run of 5e-5 to 1e-3 leaves the path by its third-order term, and
        // the Hermite spans of 1/40 by their fourth: 0.2 * 81 / 384 / 40^4 = 1.7e-8)
        assert!(det::hypot(p.x - q[0], p.y - q[1]) < 5e-8, "{t}: {p:?}");
        let v = made.derivs(t, Side::Left, 1).unwrap()[1];
        assert!(det::hypot(v.x - d[0], v.y - d[1]) < 5e-3, "{t}: {v:?}");
    }
    let whole = Curve::from(BSplineCurve::from_nurb(made, 2, false));
    // (the shortest end run is 4e-5 long)
    assert!(smooth_short_ends(&whole, 1e-5).is_none());
}

//! A chain as a side reads it: a circle's and an ellipse's exact splines lie on them at the
//! angle `conic_angle` gives, with its derivative, on the record's interval; the side's
//! orientation by the smaller sum of distances; the split points by arc length; which places are
//! one, on a curve and on a side; and where the joints and the smooth vertices fall.

use super::super::targets::curve_knots;
use super::*;

/// The Euclidean point of `c` at `s`.
fn point(c: &Curve, s: f64) -> Vec3 {
    let (_, hi) = c.param_bounds();
    let side = if s >= hi { Side::Right } else { Side::Left };
    let p = c.eval_pt(s, side).unwrap();
    Vec3::new(p.x, p.y, p.z) / p.w
}

#[test]
fn a_conics_spline_lies_on_it_at_the_angle_given() {
    let origin = Vec3::new(1.0, -2.0, 3.0);
    let (x, y) = (Vec3::new(0.6, 0.8, 0.0), Vec3::new(-0.8, 0.6, 0.0));
    for (radii, interval, arcs) in [
        ([5.0, 5.0], [0.3, 3.3], 2),
        ([7.0, 2.0], [-1.0, 4.0], 4),
        ([3.0, 3.0], [0.0, std::f64::consts::TAU], 4),
        ([4.0, 1.0], [2.0, 2.5], 1),
    ] {
        let c = conic_nurbs(origin, x, y, radii, interval).unwrap();
        assert_eq!(c.degree(), 2);
        assert_eq!(c.param_bounds(), (interval[0], interval[1]));
        assert_eq!(c.cpts().len(), 2 * arcs + 1, "{interval:?}");
        assert!(c.cpts().iter().all(|p| p.w > 0.0));
        let on = |t: f64| {
            let (s, co) = det::sin_cos(t);
            origin + x * (radii[0] * co) + y * (radii[1] * s)
        };
        let [a, b] = interval;
        for i in 0..=40 {
            let s = a + (b - a) * f64::from(i) / 40.0;
            let [t, dt, _] = conic_angle(&c, s).unwrap();
            assert!(t >= a && t <= b);
            let p = point(&c, s);
            assert!(
                (p - on(t)).length() <= 1e-12 * radii[0],
                "s = {s}: {p:?} {:?}",
                on(t)
            );
            // the angle's derivative, against a central difference
            if i > 0 && i < 40 {
                let h = 1e-6;
                let fd = (conic_angle(&c, s + h).unwrap()[0] - conic_angle(&c, s - h).unwrap()[0])
                    / (2.0 * h);
                assert!((fd - dt).abs() <= 1e-6 * dt.abs(), "s = {s}: {fd} {dt}");
            }
        }
        assert_eq!(conic_angle(&c, a).unwrap()[0], a);
        assert_eq!(conic_angle(&c, b).unwrap()[0], b);
    }
    assert!(conic_nurbs(origin, x, y, [1.0, 1.0], [0.0, 30.0]).is_err());
    assert!(conic_nurbs(origin, x, y, [0.0, 1.0], [0.0, 1.0]).is_err());
}

#[test]
fn a_side_runs_with_the_chain_whose_ends_are_nearer() {
    let side = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)];
    let near = [Vec3::new(0.0, -1.0, 0.0), Vec3::new(9.0, 0.0, 0.0)];
    assert!(runs_with_chain(side, near));
    assert!(!runs_with_chain(side, [near[1], near[0]]));
}

#[test]
fn the_vertices_fall_on_the_side_by_arc_length() {
    let line = |a: Vec3, b: Vec3| {
        Curve::new(
            vec![CPoint::from_point(a), CPoint::from_point(b)],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap()
    };
    let a = line(Vec3::ZERO, Vec3::new(0.0, 2.0, 0.0));
    let b = line(Vec3::new(0.0, 2.0, 0.0), Vec3::new(10.0, 2.0, 0.0));
    let at = split_points(&[&a, &b], [0.0, 4.0]).unwrap();
    assert_eq!(at.len(), 3);
    assert_eq!((at[0], at[2]), (0.0, 4.0));
    assert!((at[1] - 4.0 / 6.0).abs() <= 1e-9, "{at:?}");
    assert!(split_points(&[], [0.0, 1.0]).is_err());
}

/// A place on a curve is one with a knot by the distance in space, whatever the parameter's scale:
/// on a polyline of three sides `size` long, over spans `span` of parameter, a place `off` beside
/// the first joint is the joint within the tolerance, and stays where it is past it; an interval
/// inside one tolerance keeps both its ends.
#[test]
fn a_place_on_a_curve_is_its_knot_within_a_distance() {
    for size in [1.0, 7.0, 500.0] {
        for span in [1e-3, 1.0, 1e3] {
            let pts = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [2.0, 1.0]]
                .map(|[x, y]| CPoint::from_point(Vec3::new(x, y, 0.0) * size))
                .to_vec();
            let knots = [0.0, 0.0, 1.0, 2.0, 3.0, 3.0].map(|k| k * span).to_vec();
            let c = Curve::new(pts, 1, knots).unwrap();
            let beside = |off: f64| span + off / size * span;
            let to = 1.5 * span;
            for off in [-0.9e-6, 0.9e-6] {
                let r = settled_range(&c, [beside(off), to], 1e-6).unwrap();
                assert_eq!(r, [span, to], "size {size}, span {span}, off {off}");
            }
            for off in [-1.1e-6, 1.1e-6] {
                let kept = [beside(off), to];
                assert_eq!(settled_range(&c, kept, 1e-6).unwrap(), kept);
            }
            let short = [beside(-0.4e-6), beside(0.4e-6)];
            assert_eq!(settled_range(&c, short, 1e-6).unwrap(), short);
        }
    }
}

/// A place on a side goes on the grid's line it lies beside, by the fraction of the span: a side
/// and its scaled copy settle alike. The ends stay, a line takes the nearest of two places beside
/// it, and a place further off than [`SETTLE`] of the shorter span beside the line stays.
#[test]
fn a_place_on_a_side_goes_on_the_line_beside_it() {
    let lines = [0.0, 1.0, 2.0, 2.5, 4.0];
    for k in [1e-3, 1.0, 1e3] {
        let scaled = |x: &[f64]| x.iter().map(|x| x * k).collect::<Vec<_>>();
        let lines = scaled(&lines);
        for (places, want) in [
            // within a 64th of 1, and 1/100 past 2.5, whose shorter span is a half
            (vec![0.0, 1.01, 2.51, 4.0], vec![0.0, 1.0, 2.51, 4.0]),
            (vec![0.0, 0.999, 1.002, 4.0], vec![0.0, 1.0, 1.002, 4.0]),
            (vec![0.0, 1.0 + 1e-15, 3.0, 4.0], vec![0.0, 1.0, 3.0, 4.0]),
            // the ends, though beside a line
            (vec![0.999, 2.0 - 1e-9, 3.999], vec![0.999, 2.0, 3.999]),
        ] {
            assert_eq!(settled(&scaled(&places), &lines), scaled(&want));
        }
    }
}

/// A joint falls where the edge's speed along the side is continuous: pieces of a line on the
/// parameters `d`, each covering `x`, run at `x / d`, so equal speeds make the widths as the `x`, in
/// either direction and at every size. An edge whose pieces already run at one speed keeps the affine
/// places bit for bit, a joint of speed 0 the affine map about it, and a place that is a line to
/// rounding is the line.
#[test]
fn a_joint_falls_where_the_speed_is_continuous() {
    // a cubic of straight pieces, each at a constant speed, `x` long over `d`
    let edge = |pieces: &[(f64, f64)]| {
        let (mut p, mut s) = (0.0, 0.0);
        let mut pts = vec![CPoint::from_point(Vec3::ZERO)];
        let mut knots = vec![0.0; 4];
        for &(x, d) in pieces {
            for i in 1..=3 {
                pts.push(CPoint::from_point(Vec3::new(
                    p + x * f64::from(i) / 3.0,
                    0.0,
                    0.0,
                )));
            }
            (p, s) = (p + x, s + d);
            knots.extend([s; 3]);
        }
        knots.push(s);
        Curve::new(pts, 3, knots).unwrap()
    };
    for k in [0.1, 1.0, 1e3] {
        let c = edge(&[(k, 1.0), (3.0 * k, 1.0), (4.0 * k, 0.5)]);
        let up = joint_places(&c, &[1.0, 2.0], [0.0, 2.5], [0.0, 8.0], &[]).unwrap();
        let down = joint_places(&c, &[2.0, 1.0], [2.5, 0.0], [0.0, 8.0], &[]).unwrap();
        for (got, want) in [(up, [1.0, 4.0]), (down, [4.0, 7.0])] {
            for (&(u, turns), want) in got.iter().zip(want) {
                assert!(
                    turns && (u - want).abs() <= 1e-13,
                    "size {k}: {u}, not {want}"
                );
            }
        }
        let even = edge(&[(0.3 * k, 0.3), (0.7 * k, 0.7), (1.1 * k, 1.1)]);
        let to = even.param_bounds().1;
        let at = curve_knots(&even);
        for (&s, got) in at
            .iter()
            .zip(joint_places(&even, &at, [0.0, to], [0.0, 5.0], &[]).unwrap())
        {
            assert_eq!(got, (s / to * 5.0, false), "size {k}");
        }
    }
    let c = edge(&[(1.0, 1.0), (3.0, 1.0)]);
    let beside = [0.0, 1.0 + 1e-15, 2.0, 4.0];
    let placed = joint_places(&c, &[1.0], [0.0, 2.0], [0.0, 4.0], &beside).unwrap();
    assert_eq!(placed, [(beside[1], true)]);
    // off the line, it stays off it however thin the span: the speed would jump again
    let off = [0.0, 1.0 + 1e-4, 2.0, 4.0];
    let placed = joint_places(&c, &[1.0], [0.0, 2.0], [0.0, 4.0], &off).unwrap();
    assert!((placed[0].0 - 1.0).abs() <= 1e-14, "{placed:?}");
    let mut stopped = c.clone();
    if let Some(p) = stopped.cpts_mut().get_mut(4) {
        *p = CPoint::from_point(Vec3::new(1.0, 0.0, 0.0));
    }
    let placed = joint_places(&stopped, &[1.0], [0.0, 2.0], [0.0, 4.0], &[]).unwrap();
    assert_eq!(placed, [(2.0, false)]);
}

/// A smooth vertex falls where the chain's speed along the side is continuous, a line `x` long and one
/// three times as long on equal parameters at `x` of `x + 3x`, whichever way the second runs. On a line
/// where no face ends it goes by the joints' measure; where one ends, within [`SLIVER_PLACE`] of the
/// span or [`SLIVER_POINT`] of the chain, so no face is cut thinner than both. A vertex that is not
/// smooth goes on the line as [`settled`] puts it.
#[test]
fn a_smooth_vertex_falls_where_the_chains_speed_is_continuous() {
    let line = |a: f64, b: f64| {
        let ends = [a, b].map(|x| CPoint::from_point(Vec3::new(x, 0.0, 0.0)));
        Curve::new(ends.to_vec(), 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap()
    };
    // spans of `k` of chain; the vertex `off` of a span past the line at 1
    for (k, off, joins, sliver) in [
        (1.0, 0.0, true, true),
        (1.0, 1e-3, false, false),
        (1.0, 5e-5, false, true),
        (1.0, -5e-5, false, true),
        (1e3, 5e-5, false, true),
        (1e-2, 5e-3, false, true),
        (1e-2, 5e-2, false, false),
        (1.0, 5e-7, true, true),
        (1e-2, 5e-5, true, true),
    ] {
        let (at, end) = ((1.0 + off) * k, 4.0 * k);
        let (first, second, back) = (line(0.0, at), line(at, end), line(end, at));
        let lines = [0.0, 1.0, 2.0, 3.0, 4.0];
        for (curve, ends) in [(&second, [0.0, 1.0]), (&back, [1.0, 0.0])] {
            let chain = [
                Along {
                    curve: &first,
                    ends: [0.0, 1.0],
                },
                Along { curve, ends },
            ];
            assert!(runs_on(&chain[0], &chain[1]).unwrap());
            let placed = |smooth: bool, face_ends: &[f64]| {
                let smooth = [false, smooth, false];
                vertex_places(&[0.0, 1.01, 4.0], &chain, &smooth, (&lines, face_ends)).unwrap()[1]
            };
            for (face_ends, on) in [(&[][..], joins), (&[1.0][..], sliver)] {
                let u = placed(true, face_ends);
                let name = format!("size {k}, {off:e} off, faces end at {face_ends:?}: {u}");
                assert_eq!(u == 1.0, on, "{name}");
                assert!(on || (u - 1.0 - off).abs() <= 1e-14, "{name}");
            }
            assert_eq!(placed(false, &[]), 1.0);
        }
    }
}

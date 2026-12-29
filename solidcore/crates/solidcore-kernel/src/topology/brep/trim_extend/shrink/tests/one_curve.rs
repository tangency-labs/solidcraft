//! A picked edge that is one piece of a curve kept in several edges, and edges that run on smoothly
//! into one another and are not.

use super::narrow::{drawn, on_half_cylinder, with_hole, Go};
use super::seam::slanted_rim;
use super::*;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::math::CPoint;

/// The Bezier curve on z = 0 of these points, each with its weight.
fn bezier(net: &[([f64; 2], f64)]) -> Curve {
    let degree = net.len() - 1;
    let points: Vec<CPoint> = net
        .iter()
        .map(|&([x, y], w)| CPoint {
            x: x * w,
            y: y * w,
            z: 0.0,
            w,
        })
        .collect();
    let mut knots = vec![0.0; degree + 1];
    knots.extend(vec![1.0; degree + 1]);
    let last = knots.len() - 1;
    Curve::from(BSplineCurve::from_data(3, degree, last, degree, &points, &knots).unwrap())
}

/// The ellipse of semiaxes `a` along x and `b` along y about the origin, as a sketch draws it: its
/// four quarters from (a, 0) round, each an exact rational quadratic.
fn quarters(a: f64, b: f64) -> Vec<Curve> {
    let ends = [[a, 0.0], [0.0, b], [-a, 0.0], [0.0, -b]];
    (0..4)
        .map(|i| {
            let (p, q) = (ends[i], ends[(i + 1) % 4]);
            let apex = [p[0] + q[0], p[1] + q[1]];
            bezier(&[(p, 1.0), (apex, std::f64::consts::FRAC_1_SQRT_2), (q, 1.0)])
        })
        .collect()
}

/// The closed uniform B-spline of `degree` 2 or 3 of the polygon `p`, a Bezier piece a span.
fn spans(p: &[[f64; 2]], degree: usize) -> Vec<Curve> {
    let n = p.len();
    let mix = |of: &[(usize, f64)]| {
        let sum = |axis: usize| of.iter().map(|&(i, w)| p[i % n][axis] * w).sum::<f64>();
        ([sum(0), sum(1)], 1.0)
    };
    (0..n)
        .map(|i| {
            if degree == 2 {
                bezier(&[
                    mix(&[(i, 0.5), (i + 1, 0.5)]),
                    mix(&[(i + 1, 1.0)]),
                    mix(&[(i + 1, 0.5), (i + 2, 0.5)]),
                ])
            } else {
                let sixth = 1.0 / 6.0;
                bezier(&[
                    mix(&[(i, sixth), (i + 1, 4.0 * sixth), (i + 2, sixth)]),
                    mix(&[(i + 1, 4.0 * sixth), (i + 2, 2.0 * sixth)]),
                    mix(&[(i + 1, 2.0 * sixth), (i + 2, 4.0 * sixth)]),
                    mix(&[(i + 1, sixth), (i + 2, 4.0 * sixth), (i + 3, sixth)]),
                ])
            }
        })
        .collect()
}

/// The middle of `c` by its parameter.
fn middle(k: &Kernel, c: &Curve) -> [f64; 3] {
    let p = c
        .evaluate_point(k, c.natural_interval().evaluate(0.5))
        .unwrap();
    [p.x, p.y, p.z]
}

/// The edges of `s` through the points `at` pulled back `d` are refused as one piece of a curve.
fn is_a_piece(k: &mut Kernel, (b, f): &(Brep, FaceId), at: &[[f64; 3]], d: f64) {
    let edges: Vec<EdgeId> = at.iter().map(|&p| edge_at(k, b, p)).collect();
    match shrink_trim(k, b, *f, &edges, d) {
        Err(SolidError::Unsupported { reason, .. }) => {
            assert!(
                reason.contains("one piece of a curve"),
                "{at:?} by {d}: {reason}"
            );
        }
        Err(e) => panic!("{at:?} by {d}: {e:?}"),
        Ok(mut out) => panic!("{at:?} by {d} built: {}", area(k, &mut out.brep, out.face)),
    }
}

/// The area of the planar face within `outline` once its edge through `at` is pulled back `d`.
fn left_of(k: &mut Kernel, outline: &[Curve], at: [f64; 2], d: f64) -> f64 {
    let b = create_planar_faces(k, outline).unwrap();
    let f = *b.face_list().first().unwrap();
    let e = edge_at(k, &b, [at[0], at[1], 0.0]);
    let mut out = shrink_trim(k, &b, f, &[e], d).unwrap_or_else(|e| panic!("{at:?} by {d}: {e:?}"));
    area(k, &mut out.brep, out.face)
}

/// Curves that bound a planar face in several edges, one edge picked. Moved alone it leaves the
/// others behind: the ellipse of 40 by 24 pulled back 1 so came out 721.355, where the whole curve
/// moved leaves 655.016. Refused, whichever edge is picked and however far, also past the bend of
/// the curve (7.2 at the ends of the ellipse), and at other sizes (all of its edges picked, it moves
/// whole: [`a_curve_with_all_its_pieces_picked_moves_whole`]):
/// - the ellipse in its quarters;
/// - a circle in three arcs, the third a twentieth of a degree long;
/// - a circle in two halves;
/// - a closed cubic spline in its spans, which bend alike where they join;
/// - a closed spline of degree 2, whose bend jumps there.
#[test]
fn one_piece_of_a_curve_is_refused() {
    let mut k = Kernel::default();
    let polygon = [
        [20.0, 0.0],
        [14.0, 13.0],
        [-3.0, 11.0],
        [-18.0, 4.0],
        [-9.0, -12.0],
        [8.0, -10.0],
    ];
    let arcs = vec![
        arc(0.0, 0.0, 10.0, 0.0, 200.0),
        arc(0.0, 0.0, 10.0, 200.0, 359.95),
        arc(0.0, 0.0, 10.0, 359.95, 360.0),
    ];
    let halves = vec![
        arc(0.0, 0.0, 10.0, 0.0, 180.0),
        arc(0.0, 0.0, 10.0, 180.0, 360.0),
    ];
    for (outline, by) in [
        (quarters(20.0, 12.0), vec![1e-3, 1.0, 8.0, 30.0]),
        (quarters(0.2, 0.12), vec![0.01]),
        (quarters(2000.0, 1200.0), vec![100.0]),
        (arcs, vec![1.0, 12.0]),
        (halves, vec![1.0, 12.0]),
        (spans(&polygon, 3), vec![1.0]),
        (spans(&polygon, 2), vec![1.0]),
    ] {
        let b = create_planar_faces(&mut k, &outline).unwrap();
        let f = *b.face_list().first().unwrap();
        let s = (b, f);
        assert_eq!(s.0.edge_list().len(), outline.len());
        for c in &outline {
            let at = middle(&k, c);
            for &d in &by {
                is_a_piece(&mut k, &s, &[at], d);
            }
        }
    }
}

/// Half a tube of radius 10 cut at a slant, by z = 14 + 0.3 y: its rim half the ellipse of semiaxes
/// 10 and sqrt(109), in two edges that join at its top (0, 10, 17). Unrolled the rim is
/// z = 14 + 3 sin(s / 10), and both bend alike there. Either is refused.
#[test]
fn one_piece_of_an_ellipse_on_a_cylinder_is_refused() {
    let mut k = Kernel::default();
    let rim = slanted_rim();
    let part = |a: f64, z: f64| {
        let mut c = rim.copy(&k).unwrap();
        c.trim(&k, &mut Extent1d::from_raw(a, z), TrimMode::Silent)
            .unwrap();
        c
    };
    // its four quarters lie over the parameters 0 to 4
    let (near, far) = (part(0.0, 1.0), part(1.0, 2.0));
    let surface = half_cylinder(&k);
    let s = face_on(
        &mut k,
        surface,
        vec![
            (arc_at(0.0, 10.0), OrientType::Same),
            (
                line([-10.0, 0.0, 0.0], [-10.0, 0.0, 14.0]),
                OrientType::Same,
            ),
            (far, OrientType::Opposite),
            (near, OrientType::Opposite),
            (line([10.0, 0.0, 14.0], [10.0, 0.0, 0.0]), OrientType::Same),
        ],
    );
    let c = 10.0 * det::cos(PI / 4.0);
    for x in [c, -c] {
        is_a_piece(&mut k, &s, &[[x, c, 14.0 + 0.3 * c]], 1.0);
    }
}

/// The 20 by 20 square whose side x = 20 runs from y = 14 on into a corner that starts as straight
/// as it is: the cubic x = 20 - 6 t^3, y = 14 + 6 t, to (14, 20). The whole is 280 + 111. The side is
/// an edge of its own: pulled back 0.75 it cuts the cubic at t = 1/2, and 14 (0.75) and the integral
/// of (0.75 - 6 t^3) 6 from 0 to 1/2, 1.6875, go. By 6.5 the corner goes whole: 13.5 by 20 = 270.
#[test]
fn a_side_that_runs_into_a_corner_of_continuous_curvature_is_pulled_back() {
    let mut k = Kernel::default();
    let corner = [[20.0, 14.0], [20.0, 16.0], [20.0, 18.0], [14.0, 20.0]];
    let outline = [
        flat([0.0, 0.0], [20.0, 0.0]),
        flat([20.0, 0.0], [20.0, 14.0]),
        bezier(&corner.map(|p| (p, 1.0))),
        flat([14.0, 20.0], [0.0, 20.0]),
        flat([0.0, 20.0], [0.0, 0.0]),
    ];
    for (d, want) in [(0.75, 391.0 - 12.1875), (6.5, 270.0)] {
        let a = left_of(&mut k, &outline, [20.0, 7.0], d);
        assert!((a - want).abs() < 1e-6, "{d}: {a} not {want}");
    }
}

/// An arc that runs smoothly into a tighter one is an edge of its own: the quarter circle of radius
/// 10 about the origin, from (10, 0) to (0, 10), the quarter of radius 5 about (0, 5) on to (-5, 5),
/// and the sides down to y = 0. Pulled back 1 its radius is 9, and it is carried on along y = 9 to
/// the tighter one at x = -3: what is left is 81 pi / 4, the square of 5, and the tighter quarter
/// less half its circle's segment above y = 9, (25 acos(4/5) - 12) / 2.
#[test]
fn an_arc_that_runs_into_a_tighter_one_is_pulled_back() {
    let mut k = Kernel::default();
    let outline = [
        flat([-5.0, 0.0], [10.0, 0.0]),
        arc(0.0, 0.0, 10.0, 0.0, 90.0),
        arc(0.0, 5.0, 5.0, 90.0, 180.0),
        flat([-5.0, 5.0], [-5.0, 0.0]),
    ];
    let c = 10.0 * det::cos(PI / 4.0);
    let a = left_of(&mut k, &outline, [c, c], 1.0);
    let want = 81.0 * PI / 4.0 + 25.0 + 25.0 * PI / 4.0 - (25.0 * det::acos(0.8) - 12.0) / 2.0;
    assert!((a - want).abs() < 1e-6, "{a} not {want}");
}

/// So is one that runs on into a circle hardly tighter, 9.9: its quarter about (0, 0.1), from
/// (0, 10) on to (-9.9, 0.1), and the sides down to y = 0. The bends, 0.1 and 0.10101, are within 2
/// parts in 100, and the circles part by 0.2 in the end. The arc of 10 pulled back 1 has the radius 9 and is carried on along y = 9 to the other
/// at x = -h, h^2 = 9.9^2 - 8.9^2 = 18.8: what is left is 81 pi / 4, the other quarter with the strip
/// of 0.1 under it, 98.01 pi / 4 + 0.99, less its half segment above y = 9,
/// (98.01 acos(8.9 / 9.9) - 8.9 h) / 2. The same circle in two arcs is one curve still.
#[test]
fn an_arc_that_runs_into_one_hardly_tighter_is_pulled_back() {
    let mut k = Kernel::default();
    let outline = [
        flat([-9.9, 0.0], [10.0, 0.0]),
        arc(0.0, 0.0, 10.0, 0.0, 90.0),
        arc(0.0, 0.1, 9.9, 90.0, 180.0),
        flat([-9.9, 0.1], [-9.9, 0.0]),
    ];
    let c = 10.0 * det::cos(PI / 4.0);
    let a = left_of(&mut k, &outline, [c, c], 1.0);
    let segment = 0.5 * (98.01 * det::acos(8.9 / 9.9) - 8.9 * 18.8_f64.sqrt());
    let want = 81.0 * PI / 4.0 + 98.01 * PI / 4.0 + 0.99 - segment;
    assert!((a - want).abs() < 1e-6, "{a} not {want}");
    let one = [
        flat([-10.0, 0.0], [10.0, 0.0]),
        arc(0.0, 0.0, 10.0, 0.0, 90.0),
        arc(0.0, 0.0, 10.0, 90.0, 180.0),
    ];
    let b = create_planar_faces(&mut k, &one).unwrap();
    let f = *b.face_list().first().unwrap();
    is_a_piece(&mut k, &(b, f), &[[c, c, 0.0]], 1.0);
}

/// A curve whose bends are nothing at every point read is not flat for that: y = 2^20 (t (t - 1/4)
/// (t - 1/2) (t - 3/4) (t - 1))^3 over x = t has triple roots at the quarters of its span, so its
/// bend is 0 there, but at t = 1/16 it is 0.0378 off (1/16, 3/16, 7/16, 11/16 and 15/16 multiply to
/// 3465 / 2^20, whose cube times 2^20 is 3465^3 / 2^40). Two such spans in a row, x from 0 to 2, are
/// one curve: neither moves alone.
#[test]
fn spans_that_bend_only_between_the_points_read_are_one_curve() {
    let mut k = Kernel::default();
    // the Bezier poles of (t - r) are -r and 1 - r; of a product, as the products' weights say
    let choose = |n: usize, k: usize| (0..k).fold(1.0, |c, i| c * (n - i) as f64 / (i + 1) as f64);
    let mut y = vec![1_048_576.0];
    for root in [0.0, 0.25, 0.5, 0.75, 1.0] {
        for _ in 0..3 {
            let n = y.len() - 1;
            y = (0..=n + 1)
                .map(|m| {
                    let low = if m <= n {
                        choose(n, m) * y[m] * -root
                    } else {
                        0.0
                    };
                    let high = if m > 0 {
                        choose(n, m - 1) * y[m - 1] * (1.0 - root)
                    } else {
                        0.0
                    };
                    (low + high) / choose(n + 1, m)
                })
                .collect();
        }
    }
    let span = |x: f64| {
        let net: Vec<([f64; 2], f64)> = (0..16)
            .map(|i| ([x + i as f64 / 15.0, y[i]], 1.0))
            .collect();
        bezier(&net)
    };
    let first = span(0.0);
    let at = first.evaluate_point(&k, 0.0625).unwrap();
    let off = det::powi(3465.0, 3) / det::powi(2.0, 40);
    assert!((at.y.abs() - off).abs() < 1e-9 && off > 0.0378, "{at:?}");
    let outline = [
        first,
        span(1.0),
        flat([2.0, 0.0], [2.0, 5.0]),
        flat([2.0, 5.0], [0.0, 5.0]),
        flat([0.0, 5.0], [0.0, 0.0]),
    ];
    let b = create_planar_faces(&mut k, &outline).unwrap();
    let f = *b.face_list().first().unwrap();
    is_a_piece(&mut k, &(b, f), &[[0.5, 0.0, 0.0]], 1e-3);
}

/// A side beside a rounded corner on a curved face: drawn on the half cylinder of radius 10
/// unrolled, x along its circles, the rectangle x from -8 to 8 and y from 0 to 10 with its corner
/// (8, 10) rounded from (8, 8) to (6, 10): at t from 0 to 1 at the height 8 + 4 t - 2 t^2, and at
/// x = 20 atan(u), `u` running from tan(0.4) to tan(0.3) as t^2 ([`on_half_cylinder`]). The ruling
/// x = 8 pulled back 1 cuts it: what is left is the integral over the height of the lesser of 7 and
/// its x, plus 8. By 5 the corner goes whole: 11 by 10.
#[test]
fn a_side_beside_a_rounded_corner_on_a_cylinder_is_pulled_back() {
    let mut k = Kernel::default();
    let at = |x: f64, z: f64| [-10.0 * det::sin(x / 10.0), 10.0 * det::cos(x / 10.0), z];
    let corner = drawn([8.0, 8.0], [0.0, 1.0], &[Go::Left(2.0)]);
    let top = drawn([6.0, 10.0], [-1.0, 0.0], &[Go::On(14.0)]);
    let foot = drawn([-8.0, 0.0], [1.0, 0.0], &[Go::On(16.0)]);
    let surface = half_cylinder(&k);
    let (b, f) = face_on(
        &mut k,
        surface,
        vec![
            (on_half_cylinder(&corner), OrientType::Same),
            (on_half_cylinder(&top), OrientType::Same),
            (line(at(-8.0, 10.0), at(-8.0, 0.0)), OrientType::Same),
            (on_half_cylinder(&foot), OrientType::Same),
            (line(at(8.0, 0.0), at(8.0, 8.0)), OrientType::Same),
        ],
    );
    let e = edge_at(&k, &b, at(8.0, 4.0));
    let (from, to) = (det::tan(0.4), det::tan(0.3));
    let beside: f64 = (0..4000)
        .map(|i| {
            let t = (f64::from(i) + 0.5) / 4000.0;
            let x = 20.0 * det::atan(from + (to - from) * t * t);
            (x.min(7.0) + 8.0) * (4.0 - 4.0 * t) / 4000.0
        })
        .sum();
    for (d, want) in [(1.0, 8.0 * 15.0 + beside), (5.0, 110.0)] {
        let mut out = shrink_trim(&mut k, &b, f, &[e], d).unwrap_or_else(|e| panic!("{d}: {e:?}"));
        let a = area(&k, &mut out.brep, out.face);
        assert!((a - want).abs() < 1e-5 * want, "{d}: {a} not {want}");
    }
}

/// The curves of [`one_piece_of_a_curve_is_refused`] with all their edges picked: pulled back `d`,
/// the face loses their length times `d`, less pi d^2 (Steiner; no curve bends within `d`). The
/// ellipse of 40 by 24, 102.108 long, by 1: 655.0158. Three of its quarters are still refused.
#[test]
fn a_curve_with_all_its_pieces_picked_moves_whole() {
    let mut k = Kernel::default();
    let polygon = [
        [20.0, 0.0],
        [14.0, 13.0],
        [-3.0, 11.0],
        [-18.0, 4.0],
        [-9.0, -12.0],
        [8.0, -10.0],
    ];
    for (outline, d) in [
        (quarters(20.0, 12.0), 1.0),
        (quarters(20.0, 12.0), 5.0),
        (spans(&polygon, 3), 1.0),
        (spans(&polygon, 2), 1.0),
    ] {
        let (long, at) = long_and_middles(&k, &outline);
        let mut s = holed(&mut k, outline, vec![]);
        let whole = area(&k, &mut s.0, s.1);
        let (a, added) = moved(&mut k, &s, &at, -d);
        let want = whole - long * d + PI * d * d;
        assert!((a - want).abs() < 1e-5 * want, "{d}: {a} not {want}");
        assert_eq!(added, 0);
    }
    let ellipse = quarters(20.0, 12.0);
    let (_, at) = long_and_middles(&k, &ellipse);
    let s = holed(&mut k, ellipse, vec![]);
    let (a, _) = moved(&mut k, &s, &at, -1.0);
    assert!((a - 655.0158340615).abs() < 1e-3, "{a}");
    let three: Vec<[f64; 3]> = at.iter().take(3).map(|p| [p[0], p[1], 0.0]).collect();
    is_a_piece(&mut k, &s, &three, 1.0);
}

/// The length of `curves`, all on z = 0, and the middle of each.
fn long_and_middles(k: &Kernel, curves: &[Curve]) -> (f64, Vec<[f64; 2]>) {
    curves.iter().fold((0.0, vec![]), |(long, mut at), c| {
        let [x, y, _] = middle(k, c);
        at.push([x, y]);
        (long + c.length(k, &c.natural_interval(), 1e-9).unwrap(), at)
    })
}

/// The hole of semiaxes 8 and 5, in its quarters, in a sheet of 40 by 30: one of them, or two, moved
/// into the hole or into the face is refused, all four move it whole: its area plus or less its
/// length times `d`, and pi d^2 (it bends within 25 / 8 at its ends).
#[test]
fn an_elliptical_hole_moves_with_all_its_pieces_picked() {
    let mut k = Kernel::default();
    let hole = quarters(8.0, 5.0);
    let (long, at) = long_and_middles(&k, &hole);
    let s = holed(&mut k, rectangle(-20.0, -15.0, 20.0, 15.0), vec![hole]);
    for d in [1.0, 2.0, -1.0, -2.0] {
        for some in [&at[..1], &at[1..3]] {
            let e = edges_at(&k, &s.0, some);
            let out = if d > 0.0 {
                extend_hole_trim(&mut k, &s.0, s.1, &e, d)
            } else {
                shrink_trim(&mut k, &s.0, s.1, &e, -d)
            };
            match out {
                Err(SolidError::Unsupported { reason, .. }) => {
                    assert!(reason.contains("one piece of a curve"), "{d}: {reason}");
                }
                Err(e) => panic!("{d}: {e:?}"),
                Ok(_) => panic!("{d}: a part of the hole moved"),
            }
        }
        let (a, added) = moved(&mut k, &s, &at, d);
        let want = 1200.0 - 40.0 * PI + long * d - PI * d * d;
        assert!((a - want).abs() < 1e-5 * want, "{d}: {a} not {want}");
        assert_eq!(added, 0);
    }
}

/// A round hole on a curved face, in four edges that bend alike where they join: drawn on the half
/// cylinder of radius 10 unrolled, 8 by 8 about the middle of the face, each a parabola whose bend
/// is at most sqrt(2) / 4. One moved is refused, all four by 1 take their length and pi more off
/// the face, or give it back less pi.
#[test]
fn a_hole_in_pieces_on_a_cylinder_moves_with_all_of_them_picked() {
    let mut k = Kernel::default();
    let round = drawn([0.0, 6.0], [1.0, 0.0], &[Go::Left(4.0); 4]);
    let hole: Vec<Curve> = (0..4)
        .map(|i| on_half_cylinder(&round[2 * i..2 * i + 3]))
        .collect();
    let long: f64 = hole
        .iter()
        .map(|c| c.length(&k, &c.natural_interval(), 1e-9).unwrap())
        .sum();
    let at: Vec<[f64; 3]> = hole.iter().map(|c| middle(&k, c)).collect();
    let outline = vec![
        (arc_at(0.0, 10.0), OrientType::Same),
        (
            line([-10.0, 0.0, 0.0], [-10.0, 0.0, 20.0]),
            OrientType::Same,
        ),
        (arc_at(20.0, 10.0), OrientType::Opposite),
        (line([10.0, 0.0, 20.0], [10.0, 0.0, 0.0]), OrientType::Same),
    ];
    let surface = half_cylinder(&k);
    let mut s = with_hole(&mut k, surface, outline, hole);
    let whole = area(&k, &mut s.0, s.1);
    let e: Vec<EdgeId> = at.iter().map(|&p| edge_at(&k, &s.0, p)).collect();
    is_a_piece(&mut k, &s, &at[..1], 1.0);
    match extend_hole_trim(&mut k, &s.0, s.1, &e[..1], 1.0) {
        Err(SolidError::Unsupported { reason, .. }) => {
            assert!(reason.contains("one piece of a curve"), "{reason}");
        }
        Err(e) => panic!("{e:?}"),
        Ok(_) => panic!("a part of the hole moved"),
    }
    for (out, want) in [
        (shrink_trim(&mut k, &s.0, s.1, &e, 1.0), whole - long - PI),
        (
            extend_hole_trim(&mut k, &s.0, s.1, &e, 1.0),
            whole + long - PI,
        ),
    ] {
        let mut out = out.unwrap();
        let a = area(&k, &mut out.brep, out.face);
        assert!((a - want).abs() < 1e-5 * want, "{a} not {want}");
    }
}

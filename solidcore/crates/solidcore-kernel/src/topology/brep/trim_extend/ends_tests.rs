//! Tests of a moved edge that ends past its own ends, square to itself or on its neighbour. Every
//! sheet lies in z = 0; where a corner should be is worked out in each test's comment.

use super::super::{extend_trim, extend_trim_through, TrimExtension};
use super::*;
use crate::nurbs::math::CPoint;
use crate::primitive::api_curves::create_arc;
use crate::primitive::api_trim_ops::create_planar_faces;
use crate::topology::{Brep, EdgeId, FaceId};

fn at(p: [f64; 2]) -> Point3 {
    Point3::new(p[0], p[1], 0.0)
}

/// The arc of radius `r` about `c` that passes from `a` counter-clockwise to `z`.
fn arc(c: [f64; 2], r: f64, a: [f64; 2], z: [f64; 2]) -> Curve {
    let deg = |p: [f64; 2]| det::atan2(p[1] - c[1], p[0] - c[0]).to_degrees();
    let from = deg(a);
    let mut to = deg(z);
    if to <= from {
        to += 360.0;
    }
    Curve::from(create_arc(at(c), r, from, to).expect("arc"))
}

/// The straight sides through `points`, one after another.
fn sides(points: &[[f64; 2]]) -> Vec<Curve> {
    points
        .windows(2)
        .map(|w| Curve::from(create_line_segment(at(w[0]), at(w[1])).expect("line")))
        .collect()
}

fn planar(k: &mut Kernel, curves: &[Curve]) -> (Brep, FaceId) {
    let b = create_planar_faces(k, curves).expect("planar face");
    let f = *b.face_list().first().expect("a face");
    (b, f)
}

/// The edge of `b` whose ends are `p` and `q`, either way round.
fn edge_between(b: &Brep, p: [f64; 2], q: [f64; 2]) -> EdgeId {
    let on = |v, w: [f64; 2]| (b.vertex(v).expect("vertex").point - at(w)).length() < 1e-6;
    *b.edge_list()
        .iter()
        .find(|&&e| {
            let [a, z] = b.edge(e).expect("edge").vertices;
            (on(a, p) && on(z, q)) || (on(a, q) && on(z, p))
        })
        .unwrap_or_else(|| panic!("no edge {p:?}-{q:?}"))
}

/// `b`'s vertices are `want`, in any order, within 1e-6.
fn assert_corners(b: &Brep, want: &[[f64; 2]]) {
    let got: Vec<Point3> = b
        .vertex_list()
        .iter()
        .map(|&v| b.vertex(v).expect("vertex").point)
        .collect();
    assert_eq!(got.len(), want.len(), "{got:?}");
    for w in want {
        assert!(
            got.iter().any(|p| (*p - at(*w)).length() < 1e-6),
            "no corner at {w:?}: {got:?}"
        );
    }
}

/// The area the face's outer loop runs round, its curves sampled at 2000 points each (within a
/// millionth of it for the arcs here).
fn area(k: &Kernel, b: &Brep, f: FaceId) -> f64 {
    let loops = super::super::loops_of(k, b, f).expect("loops");
    let mut points = Vec::new();
    for u in &loops[0] {
        let (a, z) = (u.interval.min(), u.interval.max());
        for i in 0..2000 {
            let s = f64::from(i) / 2000.0;
            let s = if u.same { s } else { 1.0 - s };
            points.push(u.curve.evaluate_point(k, a + (z - a) * s).expect("point"));
        }
    }
    let twice: f64 = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(p, q)| p.x * q.y - q.x * p.y)
        .sum();
    0.5 * twice.abs()
}

fn assert_area(k: &Kernel, out: &TrimExtension, want: f64) {
    let got = area(k, &out.brep, out.face);
    assert!((got - want).abs() < 1e-4 * want, "{got}, not {want}");
}

/// The middle of the edge `old` became.
fn middle_of_new(k: &Kernel, out: &TrimExtension, old: EdgeId) -> Point3 {
    let new = out
        .edges
        .iter()
        .find(|(o, _)| *o == old)
        .expect("the edge's new one")
        .1;
    let e = out.brep.edge(new).expect("edge");
    e.curve
        .as_ref()
        .expect("curve")
        .evaluate_point(k, e.interval.evaluate(0.5))
        .expect("point")
}

fn refusal(r: Result<TrimExtension>) -> ExtendRefusal {
    match r {
        Err(SolidError::ExtendRefused {
            refusal,
            distance: None,
            ..
        }) => refusal,
        other => panic!("{other:?}"),
    }
}

/// The sheet over the arc (0, 0)-(20, 5)-(40, 0), its sides straight up to y = 25: the arc's
/// circle has radius (20^2 + 5^2) / 10 = 42.5 about (20, -37.5).
fn over_an_arc(k: &mut Kernel) -> (Brep, FaceId) {
    let mut curves = sides(&[[40.0, 0.0], [40.0, 25.0], [0.0, 25.0], [0.0, 0.0]]);
    curves.push(arc([20.0, -37.5], 42.5, [40.0, 0.0], [0.0, 0.0]));
    planar(k, &curves)
}

/// An arc curving into the sheet, moved out `d`, is the circle of radius 42.5 - d, running on to
/// the sides x = 0 and x = 40 at y = -37.5 + sqrt((42.5 - d)^2 - 20^2). The area is
/// 40 (25 + 37.5) less that under the circle, 20 sqrt(R^2 - 400) + R^2 asin(20 / R).
#[test]
fn an_arc_curving_in_runs_on_along_its_circle_to_straight_sides() {
    let mut k = Kernel::default();
    let (b, f) = over_an_arc(&mut k);
    let e = edge_between(&b, [0.0, 0.0], [40.0, 0.0]);
    for d in [0.01, 1.0, 10.0, 20.0] {
        let out = extend_trim(&mut k, &b, f, e, d).unwrap_or_else(|e| panic!("{d}: {e:?}"));
        let r = 42.5 - d;
        let root = det::sqrt(r * r - 400.0);
        let y = -37.5 + root;
        assert_corners(&out.brep, &[[0.0, y], [40.0, y], [40.0, 25.0], [0.0, 25.0]]);
        assert_eq!((out.edges.len(), out.added.len()), (4, 0));
        let top = middle_of_new(&k, &out, e);
        assert!((top - at([20.0, 5.0 - d])).length() < 1e-6, "{d}: {top:?}");
        assert_area(&k, &out, 2500.0 - 20.0 * root - r * r * det::asin(20.0 / r));
    }
    // past 22.5 the circle is narrower than the sheet, and at 42.5 it is gone
    assert_eq!(
        refusal(extend_trim(&mut k, &b, f, e, 23.0)),
        ExtendRefusal::NeverMeets
    );
    for d in [42.5, 50.0, 90.0] {
        assert_eq!(
            refusal(extend_trim(&mut k, &b, f, e, d)),
            ExtendRefusal::Folds,
            "{d}"
        );
    }
}

/// An arc curving out between sides that lean out past its own normals: the circle about
/// (20, -30) through (40, 20) and (0, 20) has radius sqrt(2900) = 53.85, its normal at (40, 20)
/// along (20, 50), the side from (30, 0) along (10, 20). Moved out 5, the circle meets the side
/// at (40 + s, 20 + 2 s) with (20 + s)^2 + (50 + 2 s)^2 = R^2: 5 s^2 + 240 s + 2900 - R^2 = 0.
#[test]
fn an_arc_curving_out_runs_on_to_sides_that_lean_out() {
    let mut k = Kernel::default();
    let r0 = det::sqrt(2900.0);
    let mut curves = sides(&[[0.0, 20.0], [10.0, 0.0], [30.0, 0.0], [40.0, 20.0]]);
    curves.push(arc([20.0, -30.0], r0, [40.0, 20.0], [0.0, 20.0]));
    let (b, f) = planar(&mut k, &curves);
    let e = edge_between(&b, [40.0, 20.0], [0.0, 20.0]);
    let out = extend_trim(&mut k, &b, f, e, 5.0).expect("extended");
    let r = r0 + 5.0;
    let s = (-240.0 + det::sqrt(240.0 * 240.0 - 20.0 * (2900.0 - r * r))) / 10.0;
    let y = 20.0 + 2.0 * s;
    assert_corners(
        &out.brep,
        &[[10.0, 0.0], [30.0, 0.0], [40.0 + s, y], [-s, y]],
    );
}

/// A spline curving in, the cubic Bezier (0, 0), (10, 4), (30, 4), (40, 0): its end tangent is
/// (10, 4) / sqrt 116. Moved out 1, its start is at (4, -10) / sqrt 116 and runs on straight
/// back along that tangent to x = 0, 0.4 * 4 / sqrt 116 lower: y = -11.6 / sqrt 116.
#[test]
fn a_spline_curving_in_runs_on_straight() {
    let mut k = Kernel::default();
    let net = [[0.0, 0.0], [10.0, 4.0], [30.0, 4.0], [40.0, 0.0]]
        .map(|[x, y]| CPoint::new(x, y, 0.0, 1.0));
    let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let bow = BSplineCurve::from_data(3, 3, 7, 3, &net, &knots).expect("cubic");
    let mut curves = sides(&[[40.0, 0.0], [40.0, 25.0], [0.0, 25.0], [0.0, 0.0]]);
    curves.push(Curve::from(bow));
    let (b, f) = planar(&mut k, &curves);
    let e = edge_between(&b, [0.0, 0.0], [40.0, 0.0]);
    let out = extend_trim(&mut k, &b, f, e, 1.0).expect("extended");
    let y = -11.6 / det::sqrt(116.0);
    assert_corners(&out.brep, &[[0.0, y], [40.0, y], [40.0, 25.0], [0.0, 25.0]]);
    // its middle, y = 3, moves straight down
    let middle = middle_of_new(&k, &out, e);
    assert!((middle - at([20.0, 2.0])).length() < 1e-4, "{middle:?}");
    // its tightest bend is at its ends: C' = (30, 12) and C'' = (60, -24) at the start, so the
    // radius there is |C'|^3 / |C' x C''| = 1044^(3/2) / 1440 = 23.43
    assert_eq!(
        refusal(extend_trim(&mut k, &b, f, e, 24.0)),
        ExtendRefusal::Folds
    );
}

/// A 20 by 20 sheet with its lower corners rounded at radius 3.
fn rounded(k: &mut Kernel) -> (Brep, FaceId) {
    let mut curves = sides(&[[3.0, 0.0], [17.0, 0.0]]);
    curves.extend(sides(&[[20.0, 3.0], [20.0, 20.0], [0.0, 20.0], [0.0, 3.0]]));
    curves.push(arc([17.0, 3.0], 3.0, [17.0, 0.0], [20.0, 3.0]));
    curves.push(arc([3.0, 3.0], 3.0, [0.0, 3.0], [3.0, 0.0]));
    planar(k, &curves)
}

/// The side between two rounded corners moves out square to itself, 14 long: 28 mm^2 for 2 mm on
/// 400 - 2 (1 - pi / 4) 9, its two new sides added and the rounds kept.
#[test]
fn a_side_between_rounded_corners_moves_out_square() {
    let mut k = Kernel::default();
    let (b, f) = rounded(&mut k);
    let e = edge_between(&b, [3.0, 0.0], [17.0, 0.0]);
    let out = extend_trim(&mut k, &b, f, e, 2.0).expect("extended");
    assert_corners(
        &out.brep,
        &[
            [3.0, -2.0],
            [17.0, -2.0],
            [17.0, 0.0],
            [3.0, 0.0],
            [20.0, 3.0],
            [20.0, 20.0],
            [0.0, 20.0],
            [0.0, 3.0],
        ],
    );
    assert_eq!((out.edges.len(), out.added.len()), (6, 2));
    let rounds = 18.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    assert_area(&k, &out, 428.0 - rounds);
}

/// The sides beside a round moved out first, then the round: it takes the sides' square ends
/// away, and the outline is the sheet's true offset: 22 by 22 with one corner rounded at 5.
#[test]
fn a_round_moved_after_its_sides_takes_their_square_ends_away() {
    let mut k = Kernel::default();
    let mut curves = sides(&[
        [20.0, 3.0],
        [20.0, 20.0],
        [0.0, 20.0],
        [0.0, 0.0],
        [17.0, 0.0],
    ]);
    curves.push(arc([17.0, 3.0], 3.0, [17.0, 0.0], [20.0, 3.0]));
    let (b, f) = planar(&mut k, &curves);
    let mut out = {
        let e = edge_between(&b, [0.0, 0.0], [17.0, 0.0]);
        extend_trim(&mut k, &b, f, e, 2.0).expect("the lower side")
    };
    for (p, q) in [([20.0, 3.0], [20.0, 20.0]), ([17.0, 0.0], [20.0, 3.0])] {
        let e = edge_between(&out.brep, p, q);
        out = extend_trim(&mut k, &out.brep, out.face, e, 2.0)
            .unwrap_or_else(|e| panic!("{p:?}-{q:?}: {e:?}"));
    }
    assert_corners(
        &out.brep,
        &[
            [0.0, -2.0],
            [17.0, -2.0],
            [22.0, 3.0],
            [22.0, 20.0],
            [0.0, 20.0],
        ],
    );
    let round = 25.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    assert_area(&k, &out, 484.0 - round);
}

/// An L, its inside corner at (20, 10): the step's top (40, 10)-(20, 10) moved up `d` ends on the
/// wall x = 20, which gets shorter, is gone at 15 (its height) and is passed after that.
#[test]
fn a_side_at_an_inside_corner_ends_on_its_neighbour() {
    let mut k = Kernel::default();
    let (b, f) = planar(
        &mut k,
        &sides(&[
            [0.0, 0.0],
            [40.0, 0.0],
            [40.0, 10.0],
            [20.0, 10.0],
            [20.0, 25.0],
            [0.0, 25.0],
            [0.0, 0.0],
        ]),
    );
    let e = edge_between(&b, [40.0, 10.0], [20.0, 10.0]);
    let base = [[0.0, 0.0], [40.0, 0.0], [20.0, 25.0], [0.0, 25.0]];
    let out = extend_trim(&mut k, &b, f, e, 3.0).expect("shortened");
    assert_corners(
        &out.brep,
        &[&base[..], &[[40.0, 13.0], [20.0, 13.0]]].concat(),
    );
    assert_eq!((out.edges.len(), out.added.len()), (6, 0));
    assert_area(&k, &out, 760.0);
    let out = extend_trim(&mut k, &b, f, e, 15.0).expect("gone");
    assert_corners(&out.brep, &[&base[..], &[[40.0, 25.0]]].concat());
    assert_eq!((out.edges.len(), out.added.len()), (5, 0));
    assert_eq!(
        refusal(extend_trim(&mut k, &b, f, e, 16.0)),
        ExtendRefusal::CrossesOutline
    );
    // moved through a point, a side's neighbours are carried on, not cut back
    assert!(matches!(
        extend_trim_through(&mut k, &b, f, e, at([20.0, 13.0])),
        Err(SolidError::Unsupported { .. })
    ));
}

/// The L with its inside corner filled at radius 5 about (25, 15): the step's top, from
/// (40, 10) to (25, 10), runs into the fill, which curves up out of the face. Moved up 3 it ends
/// on the fill at x = 25 - sqrt(5^2 - 2^2); at 5 the fill is gone.
#[test]
fn a_side_ends_on_a_neighbour_that_curves_away_from_the_face() {
    let mut k = Kernel::default();
    let mut curves = sides(&[
        [20.0, 15.0],
        [20.0, 25.0],
        [0.0, 25.0],
        [0.0, 0.0],
        [40.0, 0.0],
        [40.0, 10.0],
        [25.0, 10.0],
    ]);
    curves.push(arc([25.0, 15.0], 5.0, [20.0, 15.0], [25.0, 10.0]));
    let (b, f) = planar(&mut k, &curves);
    let e = edge_between(&b, [40.0, 10.0], [25.0, 10.0]);
    let base = [
        [20.0, 15.0],
        [20.0, 25.0],
        [0.0, 25.0],
        [0.0, 0.0],
        [40.0, 0.0],
    ];
    let out = extend_trim(&mut k, &b, f, e, 3.0).expect("cut back");
    let x = 25.0 - det::sqrt(21.0);
    assert_corners(&out.brep, &[&base[..], &[[40.0, 13.0], [x, 13.0]]].concat());
    assert_eq!((out.edges.len(), out.added.len()), (7, 0));
    assert_eq!(
        refusal(extend_trim(&mut k, &b, f, e, 6.0)),
        ExtendRefusal::CrossesOutline
    );
    // the fill itself moved out 2: radius 3 about the same centre, square to both its ends
    let fill = edge_between(&b, [20.0, 15.0], [25.0, 10.0]);
    let out = extend_trim(&mut k, &b, f, fill, 2.0).expect("the fill");
    assert_corners(
        &out.brep,
        &[
            &base[..],
            &[[40.0, 10.0], [25.0, 10.0], [22.0, 15.0], [25.0, 12.0]],
        ]
        .concat(),
    );
    assert_eq!(out.added.len(), 2);
}

/// The Bezier curve on `net`, of as many points as its degree and one.
fn bezier(net: &[[f64; 2]]) -> Curve {
    let points: Vec<CPoint> = net
        .iter()
        .map(|[x, y]| CPoint::new(*x, *y, 0.0, 1.0))
        .collect();
    let n = net.len();
    let mut knots = vec![0.0; n];
    knots.extend(vec![1.0; n]);
    Curve::from(
        BSplineCurve::from_data(3, n - 1, 2 * n - 1, n - 1, &points, &knots).expect("bezier"),
    )
}

/// The L filled by the cubic Bezier (25, 10), (23, 10), (21, 10), (20, 15), which leaves the step's
/// top without curvature: y = 10 + 5 t^3 and x = 25 (1 - t)^3 + 69 t (1 - t)^2 + 63 t^2 (1 - t) +
/// 20 t^3. Moved up 3, the top still ends on it, at t = 0.6^(1/3).
#[test]
fn a_side_ends_on_a_neighbour_that_curves_away_from_no_curvature() {
    let mut k = Kernel::default();
    let mut curves = sides(&[
        [20.0, 15.0],
        [20.0, 25.0],
        [0.0, 25.0],
        [0.0, 0.0],
        [40.0, 0.0],
        [40.0, 10.0],
        [25.0, 10.0],
    ]);
    curves.push(bezier(&[
        [25.0, 10.0],
        [23.0, 10.0],
        [21.0, 10.0],
        [20.0, 15.0],
    ]));
    let (b, f) = planar(&mut k, &curves);
    let e = edge_between(&b, [40.0, 10.0], [25.0, 10.0]);
    let out = extend_trim(&mut k, &b, f, e, 3.0).expect("cut back");
    let t = det::cbrt(0.6);
    let s = 1.0 - t;
    let x = 25.0 * s * s * s + 69.0 * t * s * s + 63.0 * t * t * s + 20.0 * t * t * t;
    assert_corners(
        &out.brep,
        &[
            [20.0, 15.0],
            [20.0, 25.0],
            [0.0, 25.0],
            [0.0, 0.0],
            [40.0, 0.0],
            [40.0, 13.0],
            [x, 13.0],
        ],
    );
    assert!(out.added.is_empty());
}

/// A neighbour that winds back over the moved side, the Bezier (25, 10), (5, 10), (14, 32),
/// (30, -8), (34, 20), (34, 30): the line y = 13 meets it at x = 15.37, 24.39 and 25.77, so the
/// side cut back to the first would cross the rest of it.
#[test]
fn a_side_that_would_cross_its_own_neighbour_again_is_refused() {
    let mut k = Kernel::default();
    let mut curves = sides(&[
        [34.0, 30.0],
        [34.0, 40.0],
        [0.0, 40.0],
        [0.0, 0.0],
        [40.0, 0.0],
        [40.0, 10.0],
        [25.0, 10.0],
    ]);
    curves.push(bezier(&[
        [25.0, 10.0],
        [5.0, 10.0],
        [14.0, 32.0],
        [30.0, -8.0],
        [34.0, 20.0],
        [34.0, 30.0],
    ]));
    let (b, f) = planar(&mut k, &curves);
    let e = edge_between(&b, [40.0, 10.0], [25.0, 10.0]);
    assert_eq!(
        refusal(extend_trim(&mut k, &b, f, e, 3.0)),
        ExtendRefusal::CrossesOutline
    );
}

/// The arc curving in drawn as two halves that meet at (20, 5): each moves out 1 with a square end
/// there, and the second takes the first's away, so both give the whole arc's outline, its corners
/// at y = -37.5 + sqrt(41.5^2 - 20^2) and (20, 4) between them.
#[test]
fn an_arc_drawn_in_two_extends_half_by_half() {
    let mut k = Kernel::default();
    let mut curves = sides(&[[40.0, 0.0], [40.0, 25.0], [0.0, 25.0], [0.0, 0.0]]);
    curves.push(arc([20.0, -37.5], 42.5, [40.0, 0.0], [20.0, 5.0]));
    curves.push(arc([20.0, -37.5], 42.5, [20.0, 5.0], [0.0, 0.0]));
    let (b, f) = planar(&mut k, &curves);
    let y = -37.5 + det::sqrt(41.5 * 41.5 - 400.0);
    let e = edge_between(&b, [0.0, 0.0], [20.0, 5.0]);
    let one = extend_trim(&mut k, &b, f, e, 1.0).expect("the left half");
    assert_corners(
        &one.brep,
        &[
            [0.0, y],
            [20.0, 4.0],
            [20.0, 5.0],
            [40.0, 0.0],
            [40.0, 25.0],
            [0.0, 25.0],
        ],
    );
    let e = edge_between(&one.brep, [20.0, 5.0], [40.0, 0.0]);
    let two = extend_trim(&mut k, &one.brep, one.face, e, 1.0).expect("the right half");
    assert_corners(
        &two.brep,
        &[[0.0, y], [20.0, 4.0], [40.0, y], [40.0, 25.0], [0.0, 25.0]],
    );
}

/// A quarter round of radius 3 between the sides beside it, moved out alone: a little way (1), the
/// sides carried on still meet it, at (17 + sqrt(4^2 - 3^2), 0) and (20, 3 - sqrt 7). By 2 they
/// have crossed before it (past 3 (sqrt 2 - 1) = 1.24), and it ends square to itself instead: a
/// quarter of radius 5, from (17, -2) to (22, 3).
#[test]
fn a_round_moved_past_where_its_sides_cross_ends_square() {
    let mut k = Kernel::default();
    let (b, f) = rounded(&mut k);
    let e = edge_between(&b, [17.0, 0.0], [20.0, 3.0]);
    let kept = [[3.0, 0.0], [20.0, 20.0], [0.0, 20.0], [0.0, 3.0]];
    let out = extend_trim(&mut k, &b, f, e, 1.0).expect("carried");
    let root = det::sqrt(7.0);
    assert_corners(
        &out.brep,
        &[&kept[..], &[[17.0 + root, 0.0], [20.0, 3.0 - root]]].concat(),
    );
    let out = extend_trim(&mut k, &b, f, e, 2.0).expect("square");
    assert_corners(
        &out.brep,
        &[
            &kept[..],
            &[[17.0, 0.0], [20.0, 3.0], [17.0, -2.0], [22.0, 3.0]],
        ]
        .concat(),
    );
    assert_eq!(out.added.len(), 2);
}

/// A hook over the lower arm: the arm's top (30, 5)-(5, 5) moved up 8 passes under the hook's end
/// (20, 15)-(30, 15), and moved up 12 would cross it.
#[test]
fn a_side_that_would_cross_the_outline_is_refused() {
    let mut k = Kernel::default();
    let (b, f) = planar(
        &mut k,
        &sides(&[
            [0.0, 0.0],
            [30.0, 0.0],
            [30.0, 5.0],
            [5.0, 5.0],
            [5.0, 30.0],
            [20.0, 30.0],
            [20.0, 15.0],
            [30.0, 15.0],
            [30.0, 40.0],
            [0.0, 40.0],
            [0.0, 0.0],
        ]),
    );
    let e = edge_between(&b, [30.0, 5.0], [5.0, 5.0]);
    let before = area(&k, &b, f);
    let out = extend_trim(&mut k, &b, f, e, 8.0).expect("below the hook");
    assert_area(&k, &out, before + 200.0);
    assert_eq!(
        refusal(extend_trim(&mut k, &b, f, e, 12.0)),
        ExtendRefusal::CrossesOutline
    );
}

/// Two curves of an outline that do not adjoin: one that stops half a thousandth short of the
/// other, which the intersector takes for meeting it, crosses it no more than one that stops well
/// short; one that runs through it does.
#[test]
fn a_near_miss_of_two_sides_is_no_crossing() {
    let k = Kernel::default();
    let crossed = |stop: f64| {
        let ends = [
            [[0.0, 0.0], [10.0, 0.0]],
            [[10.0, 0.0], [10.0, 10.0]],
            [[5.0, 10.0], [5.0, stop]],
            [[-5.0, 20.0], [0.0, 20.0]],
            [[0.0, 10.0], [0.0, 0.0]],
        ];
        let curves: Vec<(NewCurve, bool)> = ends
            .iter()
            .enumerate()
            .map(|(i, [a, z])| {
                let curve = create_line_segment(at(*a), at(*z)).expect("line");
                let curve = NewCurve {
                    from: None,
                    curve: Curve::from(curve),
                    orientation: OrientType::Same,
                };
                (curve, i == 0)
            })
            .collect();
        crosses(&k, &curves, 1e-6).expect("intersected")
    };
    assert!(!crossed(1.0));
    assert!(!crossed(5e-4));
    assert!(crossed(-1.0));
}

/// An arc of radius 20 whose lowest point is `gap` above a line, met a few tenths beside it, where
/// the intersector starts a stretch of the two a thousandth apart: 5e-7 is within the tolerance of
/// 1e-6, though they have no point in common to settle on, and 5e-5 is not.
#[test]
fn curves_that_touch_within_the_tolerance_are_held() {
    let k = Kernel::default();
    for (gap, touch) in [(5e-7, true), (5e-5, false)] {
        let line = create_line_segment(at([-10.0, 0.0]), at([10.0, 0.0])).expect("line");
        let line = Curve::from(line);
        let c = [0.0, 20.0 + gap];
        let round = arc(c, 20.0, [-10.0, c[1] - 10.0], [10.0, c[1] - 10.0]);
        let on_round = round.natural_interval().evaluate(0.512);
        let p = round.evaluate_point(&k, on_round).expect("read");
        assert!(p.x > 0.1 && p.x < 0.5 && p.y > 5e-4, "{p:?}");
        let on_line = line.natural_interval().evaluate(0.5 + p.x / 20.0);
        let met = held(&k, &round, &line, (p, on_line, on_round), 1e-6).expect("read");
        assert_eq!(met.is_some(), touch, "{gap}: {met:?}");
    }
}

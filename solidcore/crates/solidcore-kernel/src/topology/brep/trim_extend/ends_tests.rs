//! Tests of a moved edge that ends square to itself or on its neighbour. Every sheet lies in z = 0;
//! where a corner should be is worked out in each test's comment.

use super::super::{extend_trim, extend_trim_at_corners, extend_trim_through, TrimExtension};
use super::*;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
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

/// An offset is refused as too long from where it folds: the arc (0, 0)-(20, 5)-(40, 0) curving into
/// the sheet above it, of radius (20^2 + 5^2) / 10 = 42.5, from there; the cubic Bezier (0, 0),
/// (10, 4), (30, 4), (40, 0) from its tightest bend, at its ends: C' = (30, 12) and C'' = (60, -24)
/// at the start, so the radius there is |C'|^3 / |C' x C''| = 1044^(3/2) / 1440 = 23.43.
#[test]
fn an_offset_that_folds_is_refused() {
    let mut k = Kernel::default();
    let round = arc([20.0, -37.5], 42.5, [40.0, 0.0], [0.0, 0.0]);
    let bow = bezier(&[[0.0, 0.0], [10.0, 4.0], [30.0, 4.0], [40.0, 0.0]]);
    for (side, far) in [(round, [42.5, 50.0, 90.0]), (bow, [24.0, 30.0, 40.0])] {
        let mut curves = sides(&[[40.0, 0.0], [40.0, 25.0], [0.0, 25.0], [0.0, 0.0]]);
        curves.push(side);
        let (b, f) = planar(&mut k, &curves);
        let e = edge_between(&b, [0.0, 0.0], [40.0, 0.0]);
        for d in far {
            let out = extend_trim(&mut k, &b, f, e, d);
            assert_eq!(refusal(out), ExtendRefusal::Folds, "{d}");
        }
    }
}

/// The parabola x = 10 y^2 from (0.244, -0.156) up to (969, 9.84), the sheet to its left: outward it
/// bends on a radius of 1 / 20 at y = 0, a 64th of the way along its parameter, and on 1.77 at its start
/// and a 32nd along. The side after it runs on along its tangent there, (1968.75, 10), so that the edge
/// ends square. Moved out 0.1 it folds.
#[test]
fn an_offset_that_folds_between_two_steps_is_refused() {
    let mut k = Kernel::default();
    // (1000 s^2, 10 s) with s = t - 1/64
    let s = 1.0 / 64.0;
    let [from, to] = [
        [1000.0 * s * s, -10.0 * s],
        [1000.0 * (1.0 - s) * (1.0 - s), 10.0 * (1.0 - s)],
    ];
    let on = [to[0] + 98.4375, to[1] + 0.5];
    let mut curves = sides(&[
        to,
        on,
        [on[0], 20.0],
        [-10.0, 20.0],
        [-10.0, -20.0],
        [from[0], -20.0],
        from,
    ]);
    curves.push(bezier(&[from, [from[0] - 1000.0 * s, 5.0 - 10.0 * s], to]));
    let (b, f) = planar(&mut k, &curves);
    let e = edge_between(&b, from, to);
    let out = extend_trim(&mut k, &b, f, e, 0.1);
    assert_eq!(refusal(out), ExtendRefusal::Folds);
}

/// An L whose step's top dips, the arc (20, 10)-(40, 10) of radius 50 / 3 about (30, 70 / 3), its end
/// normals along (3, 4) / 5 and (-3, 4) / 5. Moved out `d` it ends at (20 + 0.6 d, 10 + 0.8 d) and runs
/// on from there at 3 in 4 to the wall x = 20, at y = 10 + 1.25 d, as it does to the side x = 40. The
/// sheet grows by the ring between the arcs and a triangle at each end, legs `d` and 0.75 d. The wall,
/// 15 high, is gone at 12 and passed after that.
#[test]
fn a_curved_side_at_an_inside_corner_runs_on_straight_to_its_neighbour() {
    let mut k = Kernel::default();
    let (centre, radius) = ([30.0, 70.0 / 3.0], 50.0 / 3.0);
    let base = [[0.0, 0.0], [40.0, 0.0], [20.0, 25.0], [0.0, 25.0]];
    let mut curves = sides(&[
        [20.0, 10.0],
        [20.0, 25.0],
        [0.0, 25.0],
        [0.0, 0.0],
        [40.0, 0.0],
        [40.0, 10.0],
    ]);
    curves.push(arc(centre, radius, [20.0, 10.0], [40.0, 10.0]));
    let (b, f) = planar(&mut k, &curves);
    let e = edge_between(&b, [20.0, 10.0], [40.0, 10.0]);
    let before = area(&k, &b, f);
    let out = extend_trim(&mut k, &b, f, e, 4.0).expect("cut back");
    let top = [[20.0, 15.0], [22.4, 13.2], [37.6, 13.2], [40.0, 15.0]];
    assert_corners(&out.brep, &[&base[..], &top].concat());
    assert_eq!((out.edges.len(), out.added.len()), (6, 2));
    assert_eq!(out.run_on, out.added);
    let ring = det::asin(0.6) * (radius * radius - (radius - 4.0) * (radius - 4.0));
    assert_area(&k, &out, before + ring + 12.0);
    let out = extend_trim(&mut k, &b, f, e, 12.0).expect("gone");
    let top = [[27.2, 19.6], [32.8, 19.6], [40.0, 25.0]];
    assert_corners(&out.brep, &[&base[..], &top].concat());
    assert_eq!((out.edges.len(), out.run_on.len()), (5, 2));
    assert_eq!(
        refusal(extend_trim(&mut k, &b, f, e, 12.5)),
        ExtendRefusal::CrossesOutline
    );

    // the wall an arc, of radius 25 about (45, 10): the line on from (22.4, 13.2), y = 15 - 0.75 u at
    // x = 20 + u, meets it where 1.5625 u^2 - 57.5 u + 25 = 0
    let mut curves = sides(&[
        [25.0, 25.0],
        [0.0, 25.0],
        [0.0, 0.0],
        [40.0, 0.0],
        [40.0, 10.0],
    ]);
    curves.push(arc(centre, radius, [20.0, 10.0], [40.0, 10.0]));
    curves.push(arc([45.0, 10.0], 25.0, [25.0, 25.0], [20.0, 10.0]));
    let (b, f) = planar(&mut k, &curves);
    let e = edge_between(&b, [20.0, 10.0], [40.0, 10.0]);
    let out = extend_trim(&mut k, &b, f, e, 4.0).expect("cut back on an arc");
    let u = (57.5 - det::sqrt(3150.0)) / 3.125;
    assert_corners(
        &out.brep,
        &[
            [25.0, 25.0],
            [0.0, 25.0],
            [0.0, 0.0],
            [40.0, 0.0],
            [40.0, 15.0],
            [37.6, 13.2],
            [22.4, 13.2],
            [20.0 + u, 15.0 - 0.75 * u],
        ],
    );
}

/// A side that dips from (20, 10) at 45 degrees and climbs past the wall there, 10 long at 60 degrees:
/// the wall's line meets it far over the wall too. Moved out 2 the side runs on to the wall itself,
/// 2 / cos 15 along it, from (20, 10) + 2 (1, 1) / sqrt 2.
#[test]
fn a_side_ends_on_its_neighbour_where_it_first_meets_it() {
    let mut k = Kernel::default();
    let root = det::sqrt(3.0);
    let top = [25.0, 10.0 + 5.0 * root];
    let base = [
        top,
        [0.0, top[1]],
        [0.0, -20.0],
        [60.0, -20.0],
        [60.0, 60.0],
    ];
    let mut curves = sides(&[&[[20.0, 10.0]], &base[..], &[[40.0, 60.0]]].concat());
    curves.push(bezier(&[
        [20.0, 10.0],
        [30.0, 0.0],
        [40.0, 0.0],
        [40.0, 60.0],
    ]));
    let (b, f) = planar(&mut k, &curves);
    let e = edge_between(&b, [20.0, 10.0], [40.0, 60.0]);
    let out = extend_trim(&mut k, &b, f, e, 2.0).expect("cut back");
    let (s, r) = (2.0 / det::cos(15.0_f64.to_radians()), det::sqrt(2.0));
    let ends = [
        [20.0 + 0.5 * s, 10.0 + 0.5 * root * s],
        [20.0 + r, 10.0 + r],
        [38.0, 60.0],
    ];
    assert_corners(&out.brep, &[&base[..], &ends].concat());
}

/// A deep dip, the arc (20, 10)-(40, 10) of radius 12.5 about (30, 17.5), beside a side that leans in
/// along (-2, 1): that side carried on passes sqrt 5 under the centre. Moved out 5 the arc still meets
/// it, `s` steps on, where (10 - 2 s)^2 + (s - 7.5)^2 = 7.5^2: 5 s^2 - 55 s + 100 = 0; moved out 11, 1.5 of its radius left, it does not, and the side runs on into the other one.
#[test]
fn a_neighbour_that_passes_under_the_moved_edge_is_refused() {
    let mut k = Kernel::default();
    let mut curves = sides(&[
        [20.0, 10.0],
        [20.0, 0.0],
        [50.0, 0.0],
        [50.0, 5.0],
        [40.0, 10.0],
    ]);
    curves.push(arc([30.0, 17.5], 12.5, [20.0, 10.0], [40.0, 10.0]));
    let (b, f) = planar(&mut k, &curves);
    let e = edge_between(&b, [20.0, 10.0], [40.0, 10.0]);
    let out = extend_trim(&mut k, &b, f, e, 5.0).expect("met");
    let s = 5.5 - 0.1 * det::sqrt(1025.0);
    assert_corners(
        &out.brep,
        &[
            [20.0, 0.0],
            [50.0, 0.0],
            [50.0, 5.0],
            [40.0 - 2.0 * s, 10.0 + s],
            [24.0, 13.0],
            [20.0, 10.0 + 5.0 / 0.6],
        ],
    );
    assert_eq!(
        refusal(extend_trim(&mut k, &b, f, e, 11.0)),
        ExtendRefusal::CrossesOutline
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

/// The L's step moved up past the wall beside it, for a target to cut back: the wall's line goes on
/// from its top, (20, 25). Moved up 20 the sheet is 40 by 30 with the corner over the wall's left
/// side out, 1100. The top, moved up 20 after that, ends on that line and passes its end: 40 by 30 and
/// 20 by 15, 1500, as moved first. Where the wall is a wall of a pocket whose ceiling the
/// moved step would cross, it is refused. A wall drawn in two, (20, 10)-(20, 17)-(20, 25), is one: a
/// step moved up 12 ends on its second part.
#[test]
fn a_side_goes_on_past_its_neighbour_where_it_may() {
    let mut k = Kernel::default();
    let ell = [
        [0.0, 0.0],
        [40.0, 0.0],
        [40.0, 10.0],
        [20.0, 10.0],
        [20.0, 25.0],
        [0.0, 25.0],
        [0.0, 0.0],
    ];
    let (b, f) = planar(&mut k, &sides(&ell));
    let past = InsideCorner::PastTheRun;
    let step = edge_between(&b, [40.0, 10.0], [20.0, 10.0]);
    let one = extend_trim_at_corners(&mut k, &b, f, step, 20.0, past).expect("past the wall");
    let left = [[0.0, 0.0], [40.0, 0.0], [0.0, 25.0], [20.0, 25.0]];
    assert_corners(
        &one.brep,
        &[&left[..], &[[40.0, 30.0], [20.0, 30.0]]].concat(),
    );
    assert_eq!((one.edges.len(), one.added.len()), (5, 1));
    assert!(one.run_on.is_empty());
    assert_area(&k, &one, 1100.0);
    let top = edge_between(&one.brep, [20.0, 25.0], [0.0, 25.0]);
    let two = extend_trim_at_corners(&mut k, &one.brep, one.face, top, 20.0, past).expect("top");
    let corners = [
        [0.0, 0.0],
        [40.0, 0.0],
        [40.0, 30.0],
        [20.0, 30.0],
        [20.0, 45.0],
        [0.0, 45.0],
    ];
    assert_corners(&two.brep, &corners);
    assert_area(&k, &two, 1500.0);

    let pocket = [
        [0.0, 0.0],
        [40.0, 0.0],
        [40.0, 10.0],
        [20.0, 10.0],
        [20.0, 25.0],
        [35.0, 25.0],
        [35.0, 35.0],
        [0.0, 35.0],
        [0.0, 0.0],
    ];
    let (b, f) = planar(&mut k, &sides(&pocket));
    let step = edge_between(&b, [40.0, 10.0], [20.0, 10.0]);
    for d in [20.0, 30.0] {
        let out = extend_trim_at_corners(&mut k, &b, f, step, d, past);
        assert_eq!(refusal(out), ExtendRefusal::CrossesOutline, "{d}");
    }

    let halves = [&ell[..4], &[[20.0, 17.0]], &ell[4..]].concat();
    let (b, f) = planar(&mut k, &sides(&halves));
    let step = edge_between(&b, [40.0, 10.0], [20.0, 10.0]);
    let out = extend_trim(&mut k, &b, f, step, 12.0).expect("on the second part");
    let ends = [[40.0, 22.0], [20.0, 22.0]];
    assert_corners(&out.brep, &[&left[..], &ends].concat());
    assert_area(&k, &out, 940.0);
}

/// The L with its inside corner filled at radius 5 about (25, 15): the step's top, from
/// (40, 10) to (25, 10), runs into the fill, which curves up out of the face. Moved up 3 it ends
/// on the fill at x = 25 - sqrt(5^2 - 2^2); at 5 the fill is gone. Moved up 6 it ends on the wall
/// x = 20 the fill runs on into, as an L's step without a fill does: the sheet is 40 by 16 and 20 by
/// 9, 820. At 16 the wall is passed too.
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
    let out = extend_trim(&mut k, &b, f, e, 6.0).expect("on the wall");
    assert_corners(
        &out.brep,
        &[&base[1..], &[[40.0, 16.0], [20.0, 16.0]]].concat(),
    );
    assert_eq!((out.edges.len(), out.added.len()), (6, 0));
    assert_area(&k, &out, 820.0);
    assert_eq!(
        refusal(extend_trim(&mut k, &b, f, e, 16.0)),
        ExtendRefusal::CrossesOutline
    );
    // one that may only follow the fill itself has passed it
    let one = extend_trim_at_corners(&mut k, &b, f, e, 6.0, InsideCorner::OneEdge);
    assert_eq!(refusal(one), ExtendRefusal::CrossesOutline);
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

/// The L with its inside corner filled at radius 5 about (25, 15), and with a step's top that dips, the
/// arc of radius 50 / 3 of [`a_curved_side_at_an_inside_corner_runs_on_straight_to_its_neighbour`], each
/// moved past the wall x = 20, whose line goes on from its top (20, 25). The filled L moved up 20 is 40
/// by 30 with 20 by 5 over the wall out, 1100, the fill and the wall both gone. The dipping top moved
/// out 14 ends at (20 + 0.6 * 14, 10 + 0.8 * 14) and runs on to that line at y = 10 + 1.25 * 14.
#[test]
fn a_filled_corner_and_a_curved_side_go_on_past_the_wall_too() {
    let mut k = Kernel::default();
    let past = InsideCorner::PastTheRun;
    let base = [[20.0, 25.0], [0.0, 25.0], [0.0, 0.0], [40.0, 0.0]];
    let mut curves = sides(&[&[[20.0, 15.0]], &base[..], &[[40.0, 10.0], [25.0, 10.0]]].concat());
    curves.push(arc([25.0, 15.0], 5.0, [20.0, 15.0], [25.0, 10.0]));
    let (b, f) = planar(&mut k, &curves);
    let e = edge_between(&b, [40.0, 10.0], [25.0, 10.0]);
    let out = extend_trim_at_corners(&mut k, &b, f, e, 20.0, past).expect("past the fill's wall");
    assert_corners(
        &out.brep,
        &[&base[..], &[[40.0, 30.0], [20.0, 30.0]]].concat(),
    );
    assert_eq!((out.edges.len(), out.added.len()), (5, 1));
    assert_area(&k, &out, 1100.0);

    let mut curves = sides(&[&[[20.0, 10.0]], &base[..], &[[40.0, 10.0]]].concat());
    let centre = [30.0, 70.0 / 3.0];
    curves.push(arc(centre, 50.0 / 3.0, [20.0, 10.0], [40.0, 10.0]));
    let (b, f) = planar(&mut k, &curves);
    let e = edge_between(&b, [20.0, 10.0], [40.0, 10.0]);
    let out = extend_trim_at_corners(&mut k, &b, f, e, 14.0, past).expect("past, on its line");
    let top = [[20.0, 27.5], [28.4, 21.2], [31.6, 21.2], [40.0, 27.5]];
    assert_corners(&out.brep, &[&base[..], &top].concat());
    assert_eq!((out.added.len(), out.run_on.len()), (3, 2));
}

/// The L with the top of its wall rounded into the sheet, the arc of radius 3 about (17, 22) from
/// (20, 22) to (17, 25). The step's top moved up 14 is past the wall and ends on the round, at x = 17 +
/// sqrt(3^2 - 2^2), all under y = 24 right of there and under the round left of it. The round ends
/// level, so it is not carried on past its end: moved up 16 the step has passed it, and is refused.
#[test]
fn a_side_ends_on_the_round_after_its_neighbour_and_not_past_where_it_turns_level() {
    let mut k = Kernel::default();
    let base = [[17.0, 25.0], [0.0, 25.0], [0.0, 0.0], [40.0, 0.0]];
    let mut curves = sides(&[&base[..], &[[40.0, 10.0], [20.0, 10.0], [20.0, 22.0]]].concat());
    curves.push(arc([17.0, 22.0], 3.0, [20.0, 22.0], [17.0, 25.0]));
    let (b, f) = planar(&mut k, &curves);
    let e = edge_between(&b, [40.0, 10.0], [20.0, 10.0]);
    let root = det::sqrt(5.0);
    for inside in [InsideCorner::SmoothRun, InsideCorner::PastTheRun] {
        let out = extend_trim_at_corners(&mut k, &b, f, e, 14.0, inside).expect("on the round");
        assert_corners(
            &out.brep,
            &[&base[..], &[[40.0, 24.0], [17.0 + root, 24.0]]].concat(),
        );
        // under the round from x = 17 to 17 + sqrt 5: the integral of 22 + sqrt(9 - u^2)
        let under = 23.0 * root + 4.5 * det::asin(root / 3.0);
        assert_area(&k, &out, 17.0 * 25.0 + under + 24.0 * (23.0 - root));
        let gone = extend_trim_at_corners(&mut k, &b, f, e, 16.0, inside);
        assert_eq!(refusal(gone), ExtendRefusal::CrossesOutline);
    }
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

/// A neighbour that rises beside the picked side's line and falls again between two 32nds of its
/// parameter, (-5 t, 1000 t^2 (1/64 - t)): 5.65e-4 up at t = 1/96, 0.0153 down at 1/32. It leaves
/// outward, wherever the side is moved to: past half a degree, at a slope of up to 0.0122. The arc of
/// radius 3 that falls from a slope of 0.004 rises 2.4e-5 first, within half a degree: a side moved 1
/// ends square beside it, as beside any rounded corner, and one moved 1e-5 ends on it.
#[test]
fn a_neighbour_that_rises_between_two_steps_rises() {
    let k = Kernel::default();
    let a = 1000.0 / 64.0;
    let hump = bezier(&[
        [0.0, 0.0],
        [-5.0 / 3.0, 0.0],
        [-10.0 / 3.0, a / 3.0],
        [-5.0, a - 1000.0],
    ]);
    let (sin, cos) = (0.004, det::sqrt(1.0 - 0.004 * 0.004));
    let round = arc(
        [-3.0 * sin, -3.0 * cos],
        3.0,
        [0.0, 0.0],
        [-3.0 * sin - 3.0, -3.0 * cos],
    );
    let used = |curve: Curve, index: u32| Use {
        edge: EdgeId::from_index(index),
        interval: curve.natural_interval(),
        curve,
        same: true,
    };
    let side = || create_line_segment(at([10.0, 0.0]), at([0.0, 0.0])).expect("line");
    for (neighbour, distance, outward) in [
        (&hump, 2e-4, true),
        (&hump, 1.0, true),
        (&round, 1.0, false),
        (&round, 1e-5, true),
    ] {
        let picked = used(Curve::from(side()), 0);
        let others = [used(neighbour.copy(&k).expect("a copy"), 1)];
        let moved = Moved {
            run: used(Curve::from(side()), 0),
            straight: true,
        };
        let asked = Asked {
            picked: &picked,
            round: &others,
            moved: &moved,
            met: [false, false],
            inside: InsideCorner::SmoothRun,
            normal: Vec3::Z,
            distance,
            size: 1000.0,
            tol: 1e-6,
        };
        let c = Corner {
            at: at([0.0, 0.0]),
            out: Vec3::Y,
            carried: Vec3::X,
            neighbour: &others[0],
            gone: 0,
            before: false,
            met: false,
        };
        assert_eq!(rises(&k, &asked, &c).expect("read"), outward, "{distance}");
    }
}

/// The rise of [`a_neighbour_that_rises_between_two_steps_rises`], a hundred times as large, beside a
/// side 1000 long: (-500 t, 1e5 t^2 (1/64 - t)). At t = 1/256 it is 1e5 * 3 / 2^24 = 0.01788 up, and
/// the side moved that far ends on it there, at x = -500 / 256. It climbs there at 0.0153 in 1, so
/// the kernel's 1e-6 is 7e-5 along it.
#[test]
fn a_side_ends_on_a_neighbour_that_rises_between_two_steps() {
    let mut k = Kernel::default();
    let a = 1e5 / 64.0;
    let low = a - 1e5;
    let mut curves = sides(&[[-500.0, low], [1000.0, low], [1000.0, 0.0], [0.0, 0.0]]);
    curves.push(bezier(&[
        [0.0, 0.0],
        [-500.0 / 3.0, 0.0],
        [-1000.0 / 3.0, a / 3.0],
        [-500.0, low],
    ]));
    let (b, f) = planar(&mut k, &curves);
    let e = edge_between(&b, [1000.0, 0.0], [0.0, 0.0]);
    let up = 3e5 / 16_777_216.0;
    let out = extend_trim(&mut k, &b, f, e, up).expect("cut back");
    let corners = [
        [-500.0, low],
        [1000.0, low],
        [1000.0, up],
        [-500.0 / 256.0, up],
    ];
    let vertices = out.brep.vertex_list();
    assert_eq!(vertices.len(), corners.len());
    for w in corners {
        let near = |v| (out.brep.vertex(v).expect("vertex").point - at(w)).length() < 1e-4;
        assert!(vertices.iter().any(|&v| near(v)), "no corner at {w:?}");
    }
    assert!(out.added.is_empty());
}

/// A step's top 0.02 wide that sags 2e-7 below its chord, the quadratic (5.02, 10), (5.01, 10 - 4e-7),
/// (5, 10), is straight to the kernel's 1e-6. Its own offset outward would fold from its radius,
/// 0.02^2 / (4 * 4e-7) = 250; it moves as its chord, 300 out as anywhere, to the wall beside it.
#[test]
fn a_side_straight_within_the_tolerance_moves_as_its_chord() {
    let mut k = Kernel::default();
    let mut curves = sides(&[
        [5.0, 10.0],
        [5.0, 1000.0],
        [0.0, 1000.0],
        [0.0, 0.0],
        [5.02, 0.0],
        [5.02, 10.0],
    ]);
    curves.push(bezier(&[[5.02, 10.0], [5.01, 10.0 - 4e-7], [5.0, 10.0]]));
    let (b, f) = planar(&mut k, &curves);
    let e = edge_between(&b, [5.0, 10.0], [5.02, 10.0]);
    let out = extend_trim(&mut k, &b, f, e, 300.0).expect("cut back");
    let corners = [
        [5.0, 1000.0],
        [0.0, 1000.0],
        [0.0, 0.0],
        [5.02, 0.0],
        [5.02, 310.0],
        [5.0, 310.0],
    ];
    assert_corners(&out.brep, &corners);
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

/// The arc (0, 0)-(20, 5)-(40, 0) curving into the sheet, of radius 42.5 about (20, -37.5), drawn as
/// two halves that meet at (20, 5): each moves out 1 with a square end there, and the second takes the
/// first's away, so both give the whole arc's outline. Its ends move 1 along their normals, (20, -37.5)
/// / 42.5 at the left one, and run on from there at 20 in 37.5 to the sides, at y = -42.5 / 37.5.
#[test]
fn an_arc_drawn_in_two_extends_half_by_half() {
    let mut k = Kernel::default();
    let mut curves = sides(&[[40.0, 0.0], [40.0, 25.0], [0.0, 25.0], [0.0, 0.0]]);
    curves.push(arc([20.0, -37.5], 42.5, [40.0, 0.0], [20.0, 5.0]));
    curves.push(arc([20.0, -37.5], 42.5, [20.0, 5.0], [0.0, 0.0]));
    let (b, f) = planar(&mut k, &curves);
    let (x, y) = (20.0 / 42.5, -37.5 / 42.5);
    let left = [[0.0, -42.5 / 37.5], [x, y], [20.0, 4.0]];
    let top = [[40.0, 25.0], [0.0, 25.0]];
    let e = edge_between(&b, [0.0, 0.0], [20.0, 5.0]);
    let one = extend_trim(&mut k, &b, f, e, 1.0).expect("the left half");
    assert_corners(
        &one.brep,
        &[&left[..], &top, &[[20.0, 5.0], [40.0, 0.0]]].concat(),
    );
    assert_eq!((one.added.len(), one.run_on.len()), (2, 1));
    let e = edge_between(&one.brep, [20.0, 5.0], [40.0, 0.0]);
    let two = extend_trim(&mut k, &one.brep, one.face, e, 1.0).expect("the right half");
    let right = [[40.0 - x, y], [40.0, -42.5 / 37.5]];
    assert_corners(&two.brep, &[&left[..], &top, &right].concat());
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

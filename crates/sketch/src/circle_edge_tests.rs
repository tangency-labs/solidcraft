//! Distances to the edge of a circle or arc from a point, and between the edges of two circles or
//! arcs (#4064): solved numerically and by construction, measured, drawn between the edge points
//! that face each other, saved, and refused on other kinds of curve.

use cad_values::Vec2;
use solidcraft_geom::prelude::*;

use crate::tests::v;
use crate::*;

/// A circle of radius `r` at `centre`, its radius set by a dimension; its centre fixed when
/// `fixed`. The circle and its centre point.
fn circle(sk: &mut Sketch, centre: Vec2, r: f64, fixed: bool) -> (usize, usize) {
    let c = sk.add_circle(centre, r, None, None).unwrap();
    let CurveKind::Circle { c: ci, .. } = sk.curves[c].kind else { panic!("not a circle") };
    sk.add_constraint(ConstraintKind::Radius { c, value: r }, None).unwrap();
    if fixed {
        sk.add_constraint(ConstraintKind::Fix { p: ci }, None).unwrap();
    }
    (c, ci)
}

/// A fixed circle of radius 5 at (20, 15) and a point at `at`, kept level with the centre (so
/// a distance from the centre places it). The circle, its centre and the point.
fn circle_and_point(at: Vec2) -> (Sketch, usize, usize, usize) {
    let mut sk = Sketch::new();
    let (c, ci) = circle(&mut sk, v(20.0, 15.0), 5.0, true);
    let p = sk.add_point(at, None).unwrap();
    sk.add_constraint(ConstraintKind::HorizontalPoints { p: ci, q: p }, None).unwrap();
    (sk, c, ci, p)
}

/// A fixed circle of radius `ra` at the origin and a free circle of radius `rb` at (`x`, 0),
/// level with it. The sketch, both circles and the free circle's centre.
fn two_circles(ra: f64, x: f64, rb: f64) -> (Sketch, usize, usize, usize) {
    let mut sk = Sketch::new();
    let (a, ca) = circle(&mut sk, v(0.0, 0.0), ra, true);
    let (b, cb) = circle(&mut sk, v(x, 0.0), rb, false);
    sk.add_constraint(ConstraintKind::HorizontalPoints { p: ca, q: cb }, None).unwrap();
    (sk, a, b, cb)
}

fn measured(sk: &Sketch, k: usize) -> f64 {
    solver::measure_dimension(sk, &sk.constraints[k].kind.clone()).unwrap()
}

#[test]
fn a_point_to_circle_distance_places_the_point_its_gap_from_the_edge() {
    let (mut sk, c, _, p) = circle_and_point(v(32.0, 15.0));
    let k = sk.constraints.len();
    sk.add_constraint(ConstraintKind::PointCircleDistance { p, c, value: 7.0, inside: false, far: false, axis: LinearAxis::Aligned }, None).unwrap();
    // As drawn the point is 12 from the centre, 12 − 5 = 7 from the edge.
    assert!((measured(&sk, k) - 7.0).abs() < 1e-9);
    assert!(solve(&mut sk).ok());
    // A gap of 3 puts the point 5 + 3 from the centre, on the side it was drawn on.
    sk.constraints[k].kind.set_value(3.0);
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 0, "{rep:?}");
    assert!(sk.points[p].pos.dist(v(28.0, 15.0)) < 1e-7, "{:?}", sk.points[p].pos);
    assert!((measured(&sk, k) - 3.0).abs() < 1e-7);
    // Zero puts it on the circle.
    sk.constraints[k].kind.set_value(0.0);
    assert!(solve(&mut sk).ok());
    assert!(sk.points[p].pos.dist(v(25.0, 15.0)) < 1e-7, "{:?}", sk.points[p].pos);
}

#[test]
fn a_point_inside_the_circle_measures_how_far_within_the_edge_it_lies() {
    // 2 from the centre, radius 5: 3 within the edge.
    let (mut sk, c, _, p) = circle_and_point(v(22.0, 15.0));
    let k = sk.constraints.len();
    sk.add_constraint(ConstraintKind::PointCircleDistance { p, c, value: 3.0, inside: true, far: false, axis: LinearAxis::Aligned }, None).unwrap();
    assert!((measured(&sk, k) - 3.0).abs() < 1e-9);
    assert!(solve(&mut sk).ok());
    // 1 within the edge is 4 from the centre: the point stays inside.
    sk.constraints[k].kind.set_value(1.0);
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert!(sk.points[p].pos.dist(v(24.0, 15.0)) < 1e-7, "{:?}", sk.points[p].pos);
}

#[test]
fn two_circles_apart_are_placed_their_gap_from_each_other() {
    // Centres 20 apart, radii 5 and 3: a gap of 12.
    let (mut sk, a, b, cb) = two_circles(5.0, 20.0, 3.0);
    let k = sk.constraints.len();
    sk.add_constraint(ConstraintKind::CircleCircleDistance { a, b, value: 12.0, circles: TwoCircles::Apart, axis: crate::LinearAxis::Aligned }, None)
        .unwrap();
    assert!((measured(&sk, k) - 12.0).abs() < 1e-9);
    assert!(solve(&mut sk).ok());
    sk.constraints[k].kind.set_value(4.0);
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 0, "{rep:?}");
    assert!(sk.points[cb].pos.dist(v(12.0, 0.0)) < 1e-7, "{:?}", sk.points[cb].pos);
    // Tangent: a gap of zero.
    sk.constraints[k].kind.set_value(0.0);
    assert!(solve(&mut sk).ok());
    assert!(sk.points[cb].pos.dist(v(8.0, 0.0)) < 1e-7, "{:?}", sk.points[cb].pos);
}

#[test]
fn crossing_circles_measure_how_far_they_overlap() {
    // Centres 6 apart, radii 5 and 3: they overlap by 5 + 3 − 6 = 2.
    let (mut sk, a, b, cb) = two_circles(5.0, 6.0, 3.0);
    let k = sk.constraints.len();
    sk.add_constraint(
        ConstraintKind::CircleCircleDistance { a, b, value: 2.0, circles: TwoCircles::Crossing, axis: crate::LinearAxis::Aligned },
        None,
    )
    .unwrap();
    assert!((measured(&sk, k) - 2.0).abs() < 1e-9);
    sk.constraints[k].kind.set_value(1.0);
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert!(sk.points[cb].pos.dist(v(7.0, 0.0)) < 1e-7, "{:?}", sk.points[cb].pos);
}

#[test]
fn nested_circles_measure_the_narrowest_gap_between_them() {
    // A radius 3 circle 4 off the centre of a radius 10 one: the wall is 10 − 3 − 4 = 3 at its
    // narrowest, whichever circle is named first.
    for swap in [false, true] {
        let (mut sk, a, b, cb) = two_circles(10.0, 4.0, 3.0);
        let (a, b) = if swap { (b, a) } else { (a, b) };
        let k = sk.constraints.len();
        sk.add_constraint(
            ConstraintKind::CircleCircleDistance { a, b, value: 3.0, circles: TwoCircles::Nested, axis: crate::LinearAxis::Aligned },
            None,
        )
        .unwrap();
        assert!((measured(&sk, k) - 3.0).abs() < 1e-9);
        sk.constraints[k].kind.set_value(1.0);
        let rep = solve(&mut sk);
        assert!(rep.ok(), "{rep:?}");
        assert!(sk.points[cb].pos.dist(v(6.0, 0.0)) < 1e-7, "{swap}: {:?}", sk.points[cb].pos);
    }
}

#[test]
fn how_two_circles_lie_and_their_gap() {
    use TwoCircles::*;
    for (d, ra, rb, lie, gap) in [
        (20.0, 5.0, 3.0, Apart, 12.0),
        (8.0, 5.0, 3.0, Apart, 0.0),
        (6.0, 5.0, 3.0, Crossing, 2.0),
        (4.0, 10.0, 3.0, Nested, 3.0),
        (0.0, 3.0, 10.0, Nested, 7.0),
    ] {
        assert_eq!(TwoCircles::of(d, ra, rb), lie, "{d} {ra} {rb}");
        assert!((lie.gap(d, ra, rb) - gap).abs() < 1e-12, "{d} {ra} {rb}");
        assert!((lie.centres_apart(gap, ra, rb) - d).abs() < 1e-12, "{d} {ra} {rb}");
    }
}

/// A diameter edit must keep the same circle outside: the unsigned wall gap also has a
/// solution with the radii reversed, which would turn a tube's selected outer loop into a disc.
#[test]
fn nested_circles_keep_their_radius_order_after_diameter_edits() {
    for swap in [false, true] {
        for dimension_first in [false, true] {
            for drive_inner in [false, true] {
                let mut sk = Sketch::new();
                let outer = sk.add_circle(Vec2::ZERO, 20.0, Some(0), None).unwrap();
                let inner = sk.add_circle(Vec2::ZERO, 10.0, Some(0), None).unwrap();
                let (a, b) = if swap { (inner, outer) } else { (outer, inner) };
                let wall = ConstraintKind::CircleCircleDistance { a, b, value: 10.0, circles: TwoCircles::Nested, axis: crate::LinearAxis::Aligned };
                let diameter = ConstraintKind::Diameter { c: if drive_inner { inner } else { outer }, value: if drive_inner { 20.0 } else { 40.0 } };
                let kinds = if dimension_first { [diameter, wall] } else { [wall, diameter] };
                for kind in kinds {
                    sk.add_constraint(kind, None).unwrap();
                }
                assert!(solve(&mut sk).keeps_orientation());
                let di = usize::from(!dimension_first);
                let diameters = if drive_inner { [50.0, 6.0, 100.0, 20.0] } else { [24.0, 200.0, 40.0, 30.0] };
                for diameter in diameters {
                    let old = sk.driving_values();
                    sk.constraints[di].kind.set_value(diameter);
                    let rep = solve_after_value_edit(&mut sk, &old);
                    assert!(rep.keeps_orientation(), "{swap} {dimension_first} {drive_inner} {diameter}: {rep:?}");
                    let expected_inner = if drive_inner { diameter / 2.0 } else { diameter / 2.0 - 10.0 };
                    assert!((sk.radius(inner).unwrap() - expected_inner).abs() < 1e-6, "{sk:?}");
                    assert!((sk.radius(outer).unwrap() - expected_inner - 10.0).abs() < 1e-6, "{sk:?}");
                }
            }
        }
    }
}

#[test]
fn arcs_are_measured_to_their_circles() {
    let mut sk = Sketch::new();
    let p = sk.add_point(v(20.0, 0.0), None).unwrap();
    // Centre (20, 20), radius 6.
    let arc = sk.add_arc(v(20.0, 20.0), v(26.0, 20.0), v(14.0, 20.0), [None; 3], None).unwrap();
    let c = sk.add_circle(v(40.0, 20.0), 4.0, None, None).unwrap();
    let k = sk.constraints.len();
    sk.add_constraint(ConstraintKind::PointCircleDistance { p, c: arc, value: 14.0, inside: false, far: false, axis: LinearAxis::Aligned }, None)
        .unwrap();
    sk.add_constraint(
        ConstraintKind::CircleCircleDistance { a: arc, b: c, value: 10.0, circles: TwoCircles::Apart, axis: crate::LinearAxis::Aligned },
        None,
    )
    .unwrap();
    assert!((measured(&sk, k) - 14.0).abs() < 1e-9);
    // Centres 20 apart, radii 6 and 4.
    assert!((measured(&sk, k + 1) - 10.0).abs() < 1e-9);
}

#[test]
fn the_dimensions_need_circles_or_arcs() {
    let mut sk = Sketch::new();
    let l = sk.add_line(v(0.0, 0.0), v(40.0, 0.0), None, None, None).unwrap();
    let c = sk.add_circle(v(20.0, 20.0), 5.0, None, None).unwrap();
    let (ec, em) = (sk.add_point(v(60.0, 20.0), None).unwrap(), sk.add_point(v(70.0, 20.0), None).unwrap());
    let e = sk.add_curve(CurveKind::Ellipse { c: ec, m: em, r: 4.0 }, None).unwrap();
    let p = sk.add_point(v(0.0, 30.0), None).unwrap();
    for c in [l, e] {
        assert!(
            sk.add_constraint(ConstraintKind::PointCircleDistance { p, c, value: 1.0, inside: false, far: false, axis: LinearAxis::Aligned }, None)
                .is_err(),
            "{c}"
        );
    }
    for (a, b) in [(c, c), (c, l), (l, c), (c, e)] {
        let k = ConstraintKind::CircleCircleDistance { a, b, value: 1.0, circles: TwoCircles::Apart, axis: crate::LinearAxis::Aligned };
        assert!(sk.add_constraint(k, None).is_err(), "{a} {b}");
    }
    for value in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(
            sk.add_constraint(ConstraintKind::PointCircleDistance { p, c, value, inside: false, far: false, axis: LinearAxis::Aligned }, None)
                .is_err(),
            "{value}"
        );
    }
}

#[test]
fn the_dimensions_survive_a_round_trip_and_a_renumbering() {
    let (mut sk, a, b, _) = two_circles(10.0, 4.0, 3.0);
    let p = sk.add_point(v(30.0, 0.0), None).unwrap();
    sk.add_constraint(ConstraintKind::PointCircleDistance { p, c: a, value: 1.0, inside: true, far: false, axis: LinearAxis::Aligned }, None)
        .unwrap();
    sk.add_constraint(ConstraintKind::CircleCircleDistance { a, b, value: 3.0, circles: TwoCircles::Nested, axis: crate::LinearAxis::Aligned }, None)
        .unwrap();
    let json = serde_json::to_value(&sk).unwrap();
    let saved = json["constraints"].as_array().unwrap();
    let (point, circles) = (&saved[saved.len() - 2], &saved[saved.len() - 1]);
    assert_eq!(point["type"], "point_circle_distance", "{point}");
    assert_eq!(point["inside"], true, "{point}");
    assert_eq!(circles["type"], "circle_circle_distance", "{circles}");
    assert_eq!(circles["circles"], "nested", "{circles}");
    let back: Sketch = serde_json::from_value(json).unwrap();
    assert_eq!(back.constraints, sk.constraints);
    // The defaults (a point outside, circles apart) are left out.
    let outside = ConstraintKind::PointCircleDistance { p, c: a, value: 1.0, inside: false, far: false, axis: LinearAxis::Aligned };
    assert!(serde_json::to_value(&outside).unwrap().get("inside").is_none());
    let apart = ConstraintKind::CircleCircleDistance { a, b, value: 1.0, circles: TwoCircles::Apart, axis: crate::LinearAxis::Aligned };
    assert!(serde_json::to_value(&apart).unwrap().get("circles").is_none());
    let mut k = outside;
    assert!(k.remap(&|q| Some(q + 1), &|i| Some(i + 10)));
    assert_eq!(k.indices(), (vec![p + 1], vec![a + 10]));
    assert!(!k.remap(&|_| None, &|i| Some(i)));
    let mut k = apart;
    assert!(k.remap(&|q| Some(q), &|i| Some(i + 10)));
    assert_eq!(k.indices(), (vec![], vec![a + 10, b + 10]));
    assert!(!k.remap(&|q| Some(q), &|_| None));
}

/// With a radius known and the other coordinate set, the seed places the point or the centre
/// exactly, before the numerical solver runs.
#[test]
fn the_seed_places_them_by_construction() {
    // The point 5 right of the centre and 8 from the edge: 13 from the centre, so 12 above it.
    let (mut sk, c, ci, p) = circle_and_point(v(24.0, 15.0));
    sk.constraints.retain(|k| !matches!(k.kind, ConstraintKind::HorizontalPoints { .. }));
    sk.points[p].pos = v(24.0, 26.0);
    sk.add_constraint(ConstraintKind::DistanceX { p: ci, q: p, value: 5.0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointCircleDistance { p, c, value: 8.0, inside: false, far: false, axis: LinearAxis::Aligned }, None).unwrap();
    let out = crate::tests::seed_of(&sk);
    assert!(out.placed_by[p].is_some_and(crate::construct::Placement::anchors), "{out:?}");
    assert!(out.pos[p].unwrap().dist(v(25.0, 27.0)) < 1e-9, "{out:?}");
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 0, "{rep:?}");
    assert!(sk.points[p].pos.dist(v(25.0, 27.0)) < 1e-9, "{:?}", sk.points[p].pos);
    // Circles apart by 4, radii 5 and 3: the free centre 12 along the level line.
    let (mut sk, a, b, cb) = two_circles(5.0, 20.0, 3.0);
    sk.add_constraint(ConstraintKind::CircleCircleDistance { a, b, value: 4.0, circles: TwoCircles::Apart, axis: crate::LinearAxis::Aligned }, None)
        .unwrap();
    let out = crate::tests::seed_of(&sk);
    assert!(out.placed_by[cb].is_some_and(crate::construct::Placement::anchors), "{out:?}");
    assert!(out.pos[cb].unwrap().dist(v(12.0, 0.0)) < 1e-9, "{out:?}");
}

/// The dimension line runs between the edge points that face each other: from the edge to the
/// point along the radius, and along the line through two centres.
#[test]
fn the_dimensions_are_drawn_between_the_facing_edge_points() {
    let linear = |sk: &Sketch, k: &ConstraintKind| match dim_frame(sk, k) {
        Some(DimFrame::Linear { p0, p1, dir }) => (p0, p1, dir),
        f => panic!("{f:?}"),
    };
    let (sk, c, _, p) = circle_and_point(v(32.0, 15.0));
    let (p0, p1, dir) = linear(&sk, &ConstraintKind::PointCircleDistance { p, c, value: 7.0, inside: false, far: false, axis: LinearAxis::Aligned });
    assert!(p0.dist(v(25.0, 15.0)) < 1e-12 && p1.dist(v(32.0, 15.0)) < 1e-12 && dir.dist(Vec2::X) < 1e-12, "{p0:?} {p1:?} {dir:?}");
    // Apart: from a's edge towards b to b's edge towards a.
    let (sk, a, b, _) = two_circles(5.0, 20.0, 3.0);
    let (p0, p1, _) =
        linear(&sk, &ConstraintKind::CircleCircleDistance { a, b, value: 12.0, circles: TwoCircles::Apart, axis: crate::LinearAxis::Aligned });
    assert!(p0.dist(v(5.0, 0.0)) < 1e-12 && p1.dist(v(17.0, 0.0)) < 1e-12, "{p0:?} {p1:?}");
    // Nested, either way round: across the narrowest part of the wall, from 7 to 10.
    let (sk, a, b, _) = two_circles(10.0, 4.0, 3.0);
    for (a, b) in [(a, b), (b, a)] {
        let (p0, p1, _) =
            linear(&sk, &ConstraintKind::CircleCircleDistance { a, b, value: 3.0, circles: TwoCircles::Nested, axis: crate::LinearAxis::Aligned });
        let (lo, hi) = if p0.x < p1.x { (p0, p1) } else { (p1, p0) };
        assert!(lo.dist(v(7.0, 0.0)) < 1e-12 && hi.dist(v(10.0, 0.0)) < 1e-12, "{p0:?} {p1:?}");
    }
}

/// #26202: a dimension can take either circle, or both, to its far edge: the side that faces
/// away from the other circle. Both far edges are the overall extent of the two.
#[test]
fn far_edges_of_two_circles_measure_past_their_centres() {
    use TwoCircles::*;
    // Centres 20 apart, radii 5 and 3.
    for (far_a, far_b, edges, value) in
        [(true, true, Overall, 28.0), (true, false, FarA, 22.0), (false, true, FarB, 18.0), (false, false, Apart, 12.0)]
    {
        assert_eq!(TwoCircles::picked(20.0, 5.0, 3.0, far_a, far_b), edges);
        assert_eq!((edges.far_a(), edges.far_b()), (far_a, far_b));
        assert!((edges.gap(20.0, 5.0, 3.0) - value).abs() < 1e-12, "{edges:?}");
        assert!((edges.centres_apart(value, 5.0, 3.0) - 20.0).abs() < 1e-12, "{edges:?}");
    }
    // Driven, an overall extent of 30 puts the free circle's centre 30 − 5 − 3 = 22 away.
    let (mut sk, a, b, cb) = two_circles(5.0, 20.0, 3.0);
    let k = sk.constraints.len();
    sk.add_constraint(ConstraintKind::CircleCircleDistance { a, b, value: 28.0, circles: Overall, axis: crate::LinearAxis::Aligned }, None).unwrap();
    assert!((measured(&sk, k) - 28.0).abs() < 1e-9);
    sk.constraints[k].kind.set_value(30.0);
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 0, "{rep:?}");
    assert!(sk.points[cb].pos.dist(v(22.0, 0.0)) < 1e-7, "{:?}", sk.points[cb].pos);
    // Drawn from the far edge of each circle: x = −5 to x = 25.
    let Some(DimFrame::Linear { p0, p1, .. }) = dim_frame(&sk, &sk.constraints[k].kind.clone()) else { panic!("no frame") };
    assert!(p0.dist(v(-5.0, 0.0)) < 1e-7 && p1.dist(v(25.0, 0.0)) < 1e-7, "{p0:?} {p1:?}");
    // Saved by name, and only when set.
    let saved = serde_json::to_string(&sk.constraints[k].kind).unwrap();
    assert!(saved.contains("\"overall\""), "{saved}");
}

/// #26202: the side of a circle a click is on, from another circle or from a line.
/// A driven far-edge dimension still reads the distance between its edge points after the
/// circles move one inside the other (radii 1 and 10): 3 with centres 12 apart, 7 with
/// centres 2 apart, in both orders.
#[test]
fn a_far_edge_dimension_reads_a_distance_after_the_circles_nest() {
    for small_first in [true, false] {
        let (mut sk, a, b, cb) = two_circles(1.0, 12.0, 10.0);
        let k = sk.constraints.len();
        let kind = if small_first {
            ConstraintKind::CircleCircleDistance { a, b, value: 3.0, circles: TwoCircles::FarA, axis: crate::LinearAxis::Aligned }
        } else {
            ConstraintKind::CircleCircleDistance { a: b, b: a, value: 3.0, circles: TwoCircles::FarB, axis: crate::LinearAxis::Aligned }
        };
        sk.add_constraint(kind, None).unwrap();
        assert!((measured(&sk, k) - 3.0).abs() < 1e-9, "{small_first}");
        sk.points[cb].pos = v(2.0, 0.0);
        assert!((measured(&sk, k) - 7.0).abs() < 1e-9, "{small_first}: {}", measured(&sk, k));
    }
}

#[test]
fn a_click_on_the_half_facing_away_is_the_far_side() {
    let (sk, a, b, _) = two_circles(5.0, 20.0, 3.0);
    assert!(picked_far_side(&sk, a, b, v(-5.0, 0.0)));
    assert!(!picked_far_side(&sk, a, b, v(5.0, 0.0)));
    assert!(picked_far_side(&sk, b, a, v(23.0, 0.0)));
    assert!(!picked_far_side(&sk, b, a, v(17.0, 0.0)));
    // A click on the side, square to the other circle, or a hair past it, keeps the near edge.
    assert!(!picked_far_side(&sk, a, b, v(0.0, -5.0)));
    assert!(!picked_far_side(&sk, a, b, v(-0.1, -5.0)));
    // Not for the same circle twice, nor between concentric ones.
    assert!(!picked_far_side(&sk, a, a, v(-5.0, 0.0)));
    let mut sk = Sketch::new();
    let (a, _) = circle(&mut sk, v(0.0, 0.0), 5.0, true);
    let (b, _) = circle(&mut sk, v(0.0, 0.0), 8.0, true);
    assert!(!picked_far_side(&sk, a, b, v(-5.0, 0.0)));
    // From a line along x, the far side of a circle above it is its upper half.
    let l = sk.add_line(v(-20.0, -10.0), v(20.0, -10.0), None, None, None).unwrap();
    assert!(picked_far_side(&sk, a, l, v(0.0, 5.0)));
    assert!(!picked_far_side(&sk, a, l, v(0.0, -5.0)));
}

/// A fixed circle of radius 5 at the origin and a free one of radius 3 at (20, 12), its centre
/// held 12 above the first. The sketch, both circles and the free circle's centre.
fn two_circles_off_level() -> (Sketch, usize, usize, usize) {
    let mut sk = Sketch::new();
    let (a, ca) = circle(&mut sk, v(0.0, 0.0), 5.0, true);
    let (b, cb) = circle(&mut sk, v(20.0, 12.0), 3.0, false);
    sk.add_constraint(ConstraintKind::DistanceY { p: ca, q: cb, value: 12.0 }, None).unwrap();
    (sk, a, b, cb)
}

/// A dimension between two circles can measure along x or y: between the circles' leftmost
/// and rightmost points, or their lowest and highest, with the edges `circles` takes. Centres
/// 20 apart along x and 12 along y, radii 5 and 3: the near edges are 12 apart along x and 4
/// along y, the far edges 28 along x.
#[test]
fn a_dimension_between_two_circles_measures_along_x_or_y() {
    use LinearAxis::{Horizontal, Vertical};
    let (sk, a, b, _) = two_circles_off_level();
    for (circles, axis, value, p0, p1) in [
        (TwoCircles::Apart, Horizontal, 12.0, v(5.0, 0.0), v(17.0, 12.0)),
        (TwoCircles::Overall, Horizontal, 28.0, v(-5.0, 0.0), v(23.0, 12.0)),
        (TwoCircles::FarA, Horizontal, 22.0, v(-5.0, 0.0), v(17.0, 12.0)),
        (TwoCircles::Apart, Vertical, 4.0, v(0.0, 5.0), v(20.0, 9.0)),
    ] {
        let k = ConstraintKind::CircleCircleDistance { a, b, value, circles, axis };
        assert!((solver::measure_dimension(&sk, &k).unwrap() - value).abs() < 1e-9, "{circles:?} {axis:?}");
        let Some(DimFrame::Linear { p0: q0, p1: q1, dir }) = dim_frame(&sk, &k) else { panic!("no frame") };
        assert!(q0.dist(p0) < 1e-12 && q1.dist(p1) < 1e-12, "{circles:?} {axis:?}: {q0:?} {q1:?}");
        assert!(dir.dist(axis.dir().unwrap()) < 1e-12, "{dir:?}");
    }
    // Measured from the second circle, the dimension runs the other way along x.
    let k = ConstraintKind::CircleCircleDistance { a: b, b: a, value: 12.0, circles: TwoCircles::Apart, axis: Horizontal };
    assert!((solver::measure_dimension(&sk, &k).unwrap() - 12.0).abs() < 1e-9);
    let Some(DimFrame::Linear { dir, .. }) = dim_frame(&sk, &k) else { panic!("no frame") };
    assert!(dir.dist(-Vec2::X) < 1e-12, "{dir:?}");
}

/// Driven along x, a gap of 10 moves the free circle's centre to x = 5 + 10 + 3 = 18 and leaves
/// its height alone; a gap past the first circle's other side would need the free circle to
/// change sides, which it keeps: it stays to the right.
#[test]
fn a_horizontal_gap_between_circles_moves_one_along_x_and_keeps_its_side() {
    let (mut sk, a, b, cb) = two_circles_off_level();
    let k = sk.constraints.len();
    sk.add_constraint(ConstraintKind::CircleCircleDistance { a, b, value: 12.0, circles: TwoCircles::Apart, axis: LinearAxis::Horizontal }, None)
        .unwrap();
    assert!(solve(&mut sk).ok());
    sk.constraints[k].kind.set_value(10.0);
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 0, "{rep:?}");
    assert!(sk.points[cb].pos.dist(v(18.0, 12.0)) < 1e-7, "{:?}", sk.points[cb].pos);
    sk.constraints[k].kind.set_value(2.0);
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert!(sk.points[cb].pos.dist(v(10.0, 12.0)) < 1e-7, "{:?}", sk.points[cb].pos);
    // Saved with its axis; an aligned one saves none, as before.
    let saved = serde_json::to_string(&sk.constraints[k].kind).unwrap();
    assert!(saved.contains("\"axis\":\"horizontal\""), "{saved}");
    let aligned = ConstraintKind::CircleCircleDistance { a, b, value: 12.0, circles: TwoCircles::Apart, axis: LinearAxis::Aligned };
    assert!(!serde_json::to_string(&aligned).unwrap().contains("axis"));
    let back: ConstraintKind = serde_json::from_str(&saved).unwrap();
    assert_eq!(back, sk.constraints[k].kind);
}

/// A dimension along x between two circles whose centres line up across it still moves them:
/// the solver opens the centres along x, as for two points, the second centre past the first.
/// Radii 5 and 3, the first fixed at (0, 0), the second 12 above it: along x the second lies
/// within the first, 5 − 3 − 0 = 2 from its edge, and the two cross by 5 + 3 − 0 = 8. A nested
/// value of 1 or a crossing one of 7 moves the second centre to x = 1, past the first (both
/// gaps shrink as the centres move apart). Started 0.5 along x, it keeps that side.
#[test]
fn a_dimension_along_x_opens_circles_whose_centres_line_up() {
    for (circles, from, to) in [(TwoCircles::Nested, 2.0, 1.0), (TwoCircles::Crossing, 8.0, 7.0)] {
        for start in [0.0, 0.5] {
            let mut sk = Sketch::new();
            let (a, ca) = circle(&mut sk, v(0.0, 0.0), 5.0, true);
            let (b, cb) = circle(&mut sk, v(start, 12.0), 3.0, false);
            sk.add_constraint(ConstraintKind::DistanceY { p: ca, q: cb, value: 12.0 }, None).unwrap();
            let k = sk.constraints.len();
            let kind = ConstraintKind::CircleCircleDistance { a, b, value: from - start, circles, axis: LinearAxis::Horizontal };
            sk.add_constraint(kind, None).unwrap();
            assert!(solve(&mut sk).ok());
            sk.constraints[k].kind.set_value(to);
            let rep = solve(&mut sk);
            assert!(rep.ok() && rep.dof == 0, "{circles:?} {start}: {rep:?}");
            assert!((sk.points[cb].pos.x - 1.0).abs() < 1e-7, "{circles:?} {start}: {:?}", sk.points[cb].pos);
            assert!((sk.points[cb].pos.y - 12.0).abs() < 1e-7);
        }
    }
}

/// With both centres fixed and lined up across the axis, a dimension along x between the
/// circles changes the free radius instead: radii 5 and 3 at (0, 0) and (0, 12), nested 2 apart
/// along x; a value of 1 makes the second radius 4.
#[test]
fn a_dimension_along_x_between_fixed_centres_changes_the_free_radius() {
    let mut sk = Sketch::new();
    let (a, _) = circle(&mut sk, v(0.0, 0.0), 5.0, true);
    let b = sk.add_circle(v(0.0, 12.0), 3.0, None, None).unwrap();
    let CurveKind::Circle { c: cb, .. } = sk.curves[b].kind else { panic!("not a circle") };
    sk.add_constraint(ConstraintKind::Fix { p: cb }, None).unwrap();
    let k = sk.constraints.len();
    let kind = ConstraintKind::CircleCircleDistance { a, b, value: 2.0, circles: TwoCircles::Nested, axis: LinearAxis::Horizontal };
    sk.add_constraint(kind, None).unwrap();
    assert!(solve(&mut sk).ok());
    sk.constraints[k].kind.set_value(1.0);
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    let CurveKind::Circle { r, .. } = sk.curves[b].kind else { panic!("not a circle") };
    assert!((r - 4.0).abs() < 1e-7, "{r}");
    assert!(sk.points[cb].pos.dist(v(0.0, 12.0)) < 1e-9);
}

/// The text of a dimension between two circles chooses its axis as for two points, with the
/// circles' reach along the line through their centres (the centres and the measured edges)
/// for the points: across from it aligned, pulled past an end up or down horizontal, sideways
/// vertical. Centres (0, 0) and (20, 12), radii 5 and 3.
#[test]
fn where_the_text_is_chooses_the_axis_of_a_dimension_between_circles() {
    use LinearAxis::{Aligned, Horizontal, Vertical};
    let (sk, a, b, _) = two_circles_off_level();
    let gap = ConstraintKind::CircleCircleDistance { a, b, value: 0.0, circles: TwoCircles::Apart, axis: Aligned };
    let overall = ConstraintKind::CircleCircleDistance { a, b, value: 0.0, circles: TwoCircles::Overall, axis: Aligned };
    for (at, near, far) in [
        (v(4.0, 16.0), Aligned, Aligned),
        (v(30.0, 30.0), Horizontal, Horizontal),
        (v(40.0, 10.0), Vertical, Vertical),
        (v(-10.0, -12.0), Horizontal, Horizontal),
        (v(-12.0, -1.0), Vertical, Vertical),
        // Past the second centre but across from its far edge: only the overall extent reaches.
        (v(22.0, 16.0), Horizontal, Aligned),
    ] {
        assert_eq!(circles_axis(&sk, &gap, at), near, "{at:?}");
        assert_eq!(circles_axis(&sk, &overall, at), far, "{at:?}");
    }
}

/// A fixed circle of radius 5 at (20, 15) and a free point at `at`. The sketch, the circle and
/// the point.
fn circle_and_free_point(at: Vec2) -> (Sketch, usize, usize) {
    let mut sk = Sketch::new();
    let (c, _) = circle(&mut sk, v(20.0, 15.0), 5.0, true);
    let p = sk.add_point(at, None).unwrap();
    (sk, c, p)
}

/// A distance from a point goes to either edge of a circle, along the line through its centre or
/// along x or y. The point (32, 24) is 12 right of the centre, 9 above it and 15 from it, the
/// radius 5: 10 or 20 aligned, 7 or 17 along x, 4 or 14 along y, between the edge point and the
/// point. From (23, 40), 3 right of the centre, the circle's rightmost point is 2 past the point
/// and its leftmost one 8 before it. From (22, 15), inside, the edge across the centre is 7 away.
#[test]
fn a_point_measures_to_either_edge_of_a_circle_aligned_or_along_an_axis() {
    use LinearAxis::{Aligned, Horizontal, Vertical};
    for (at, inside, far, axis, value, edge) in [
        (v(32.0, 24.0), false, false, Aligned, 10.0, v(24.0, 18.0)),
        (v(32.0, 24.0), false, true, Aligned, 20.0, v(16.0, 12.0)),
        (v(32.0, 24.0), false, false, Horizontal, 7.0, v(25.0, 15.0)),
        (v(32.0, 24.0), false, true, Horizontal, 17.0, v(15.0, 15.0)),
        (v(32.0, 24.0), false, false, Vertical, 4.0, v(20.0, 20.0)),
        (v(32.0, 24.0), false, true, Vertical, 14.0, v(20.0, 10.0)),
        (v(23.0, 40.0), true, false, Horizontal, 2.0, v(25.0, 15.0)),
        (v(23.0, 40.0), false, true, Horizontal, 8.0, v(15.0, 15.0)),
        (v(22.0, 15.0), false, true, Aligned, 7.0, v(15.0, 15.0)),
    ] {
        let (sk, c, p) = circle_and_free_point(at);
        let k = ConstraintKind::PointCircleDistance { p, c, value, inside, far, axis };
        assert!((solver::measure_dimension(&sk, &k).unwrap() - value).abs() < 1e-9, "{k:?}");
        let Some(DimFrame::Linear { p0, p1, dir }) = dim_frame(&sk, &k) else { panic!("no frame") };
        assert!(p0.dist(edge) < 1e-9 && p1.dist(at) < 1e-12, "{k:?}: {p0:?} {p1:?}");
        assert!(((p1 - p0).dot(dir).abs() - value).abs() < 1e-9, "{k:?}: {dir:?}");
        // Saved with what it needs only, and read back the same.
        let saved = serde_json::to_value(&k).unwrap();
        assert_eq!((saved.get("far").is_some(), saved.get("axis").is_some()), (far, axis != Aligned), "{saved}");
        assert_eq!(serde_json::from_value::<ConstraintKind>(saved).unwrap(), k);
    }
}

/// Driven to a new value, each of them moves the point along its own direction and keeps it on
/// its side of the centre (20, 15), radius 5. From 12 right and 9 above: aligned and far, 25 puts
/// it 20 from the centre, at (36, 27); along x it goes to x = 20 + 5 + 3 or 20 − 5 + 13, along y to
/// y = 15 + 5 + 3. Left of the centre it stays left. 3 right of the centre, within the circle's
/// reach along x, a value of 4 puts it 1 right of the centre.
#[test]
fn a_distance_to_a_circles_edge_drives_the_point_and_keeps_its_side() {
    use LinearAxis::{Aligned, Horizontal, Vertical};
    for (at, inside, far, axis, value, want) in [
        (v(32.0, 24.0), false, true, Aligned, 25.0, v(36.0, 27.0)),
        (v(32.0, 24.0), false, false, Horizontal, 3.0, v(28.0, 24.0)),
        (v(32.0, 24.0), false, true, Horizontal, 13.0, v(28.0, 24.0)),
        (v(32.0, 24.0), false, false, Vertical, 3.0, v(32.0, 23.0)),
        (v(8.0, 24.0), false, false, Horizontal, 3.0, v(12.0, 24.0)),
        (v(8.0, 24.0), false, true, Horizontal, 30.0, v(-5.0, 24.0)),
        (v(23.0, 40.0), true, false, Horizontal, 4.0, v(21.0, 40.0)),
        (v(23.0, 40.0), false, true, Horizontal, 6.0, v(21.0, 40.0)),
    ] {
        let (mut sk, c, p) = circle_and_free_point(at);
        let mut k = ConstraintKind::PointCircleDistance { p, c, value: 0.0, inside, far, axis };
        k.set_value(solver::measure_dimension(&sk, &ConstraintKind::PointCircleDistance { p, c, value: 0.0, inside, far, axis }).unwrap());
        let i = sk.constraints.len();
        sk.add_constraint(k, None).unwrap();
        let rep = solve(&mut sk);
        assert!(rep.ok() && rep.dof == 1, "{axis:?} {far}: {rep:?}");
        assert!(sk.points[p].pos.dist(at) < 1e-9, "a dimension at its own value moves nothing");
        sk.constraints[i].kind.set_value(value);
        let rep = solve(&mut sk);
        assert!(rep.ok(), "{axis:?} {far}: {rep:?}");
        assert!(sk.points[p].pos.dist(want) < 1e-6, "{axis:?} {far} {at:?}: {:?}", sk.points[p].pos);
    }
}

/// A point straight above the centre is the radius, 5, from the circle's leftmost and rightmost
/// points. A dimension along x holds it there, and a new value moves it off: 4 from the near
/// edge, or 6 from the far one, is 1 from the centre's line.
#[test]
fn a_dimension_along_x_holds_and_opens_a_point_level_with_the_centre() {
    for (inside, far, value) in [(true, false, 4.0), (false, true, 6.0)] {
        let (mut sk, c, p) = circle_and_free_point(v(20.0, 40.0));
        let i = sk.constraints.len();
        let k = ConstraintKind::PointCircleDistance { p, c, value: 5.0, inside, far, axis: LinearAxis::Horizontal };
        sk.add_constraint(k, None).unwrap();
        let rep = solve(&mut sk);
        assert!(rep.ok() && rep.dof == 1, "{far}: {rep:?}");
        sk.constraints[i].kind.set_value(value);
        let rep = solve(&mut sk);
        assert!(rep.ok(), "{far}: {rep:?}");
        assert!(sk.points[p].pos.dist(v(21.0, 40.0)) < 1e-6, "{far}: {:?}", sk.points[p].pos);
    }
}

/// With its radius known, the seed places a point along x from the circle's far edge by
/// construction: 17 from x = 15, at the 40 the other dimension gives it.
#[test]
fn the_seed_places_a_point_along_x_from_the_far_edge() {
    let (mut sk, c, p) = circle_and_free_point(v(30.0, 41.0));
    let CurveKind::Circle { c: ci, .. } = sk.curves[c].kind else { panic!("not a circle") };
    sk.add_constraint(ConstraintKind::DistanceY { p: ci, q: p, value: 25.0 }, None).unwrap();
    let k = ConstraintKind::PointCircleDistance { p, c, value: 17.0, inside: false, far: true, axis: LinearAxis::Horizontal };
    sk.add_constraint(k, None).unwrap();
    let out = crate::tests::seed_of(&sk);
    assert!(out.pos[p].unwrap().dist(v(32.0, 40.0)) < 1e-9, "{out:?}");
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 0, "{rep:?}");
}

/// A reference dimension reads a distance after its point has crossed the circle's edge.
#[test]
fn a_distance_to_a_circles_edge_reads_a_distance_after_the_point_crosses_it() {
    let (mut sk, c, p) = circle_and_free_point(v(32.0, 15.0));
    for (inside, at, want) in [(false, v(23.0, 15.0), 2.0), (true, v(32.0, 15.0), 7.0)] {
        sk.points[p].pos = at;
        let k = ConstraintKind::PointCircleDistance { p, c, value: 0.0, inside, far: false, axis: LinearAxis::Aligned };
        assert!((solver::measure_dimension(&sk, &k).unwrap() - want).abs() < 1e-9);
    }
}

/// The text of a dimension from a point to a circle chooses its axis as for two points: across
/// from the two aligned, pulled past an end up or down horizontal, sideways vertical. The centre
/// is (20, 15), the point (40, 27), the radius 5; the far edge takes the reach past the centre.
#[test]
fn where_the_text_is_chooses_the_axis_of_a_dimension_from_a_point_to_a_circle() {
    use LinearAxis::{Aligned, Horizontal, Vertical};
    let (sk, c, p) = circle_and_free_point(v(40.0, 27.0));
    let aligned = |far| ConstraintKind::PointCircleDistance { p, c, value: 0.0, inside: false, far, axis: Aligned };
    for (at, near, far) in [
        (v(24.0, 31.0), Aligned, Aligned),
        (v(50.0, 45.0), Horizontal, Horizontal),
        (v(60.0, 25.0), Vertical, Vertical),
        (v(10.0, 0.0), Horizontal, Horizontal),
        (v(19.0, 11.0), Horizontal, Aligned),
    ] {
        assert_eq!(circles_axis(&sk, &aligned(false), at), near, "{at:?}");
        assert_eq!(circles_axis(&sk, &aligned(true), at), far, "{at:?}");
    }
}

/// A click on a circle picks the edge for a dimension from a point: the half facing away, or
/// along an axis the side of the centre away from the point. A line has no far edge.
#[test]
fn a_click_picks_a_circles_edge_for_a_dimension_from_a_point() {
    let (mut sk, c, p) = circle_and_free_point(v(17.0, 40.0));
    assert!(picked_far_edge_from_point(&sk, c, p, v(20.0, 10.0), LinearAxis::Aligned));
    assert!(!picked_far_edge_from_point(&sk, c, p, v(25.0, 15.0), LinearAxis::Aligned));
    assert!(picked_far_edge_from_point(&sk, c, p, v(25.0, 15.0), LinearAxis::Horizontal));
    assert!(!picked_far_edge_from_point(&sk, c, p, v(15.0, 15.0), LinearAxis::Horizontal));
    let l = sk.add_line(v(0.0, 0.0), v(40.0, 0.0), None, None, None).unwrap();
    assert!(!picked_far_edge_from_point(&sk, l, p, v(20.0, 0.0), LinearAxis::Aligned));
}

/// An arc's radius grows and shrinks as its centre moves. Its ends are fixed at (5, 0) and
/// (0, 5), so its centre lies at (a, a), and the point at (0, 10), level with the centre along
/// y at the start. 4 from the near edge along x: radius − a = 4 with radius² = (5 − a)² + a², so
/// a² − 18a + 9 = 0 and a = 9 − √72.
#[test]
fn a_dimension_along_x_opens_an_arcs_centre_level_with_the_point() {
    let mut sk = Sketch::new();
    let arc = sk.add_arc(v(0.0, 0.0), v(5.0, 0.0), v(0.0, 5.0), [None; 3], None).unwrap();
    let CurveKind::Arc { c: centre, a, b, .. } = sk.curves[arc].kind else { panic!("not an arc") };
    let p = sk.add_point(v(0.0, 10.0), None).unwrap();
    for q in [a, b, p] {
        sk.add_constraint(ConstraintKind::Fix { p: q }, None).unwrap();
    }
    let k = ConstraintKind::PointCircleDistance { p, c: arc, value: 4.0, inside: true, far: false, axis: LinearAxis::Horizontal };
    sk.add_constraint(k, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    let at = 9.0 - 72f64.sqrt();
    assert!(sk.points[centre].pos.dist(v(at, at)) < 1e-6, "{:?}", sk.points[centre].pos);
}

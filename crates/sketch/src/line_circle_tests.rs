//! The distance from a line to the edge of a circle or arc (#1803): solved numerically and by
//! construction, measured, kept on its side of the line through edits, and refused on other
//! kinds of curve. And distances to lines, points and circles that can only just be kept (#44849).

use cad_geom::det::DetMath;
use cad_values::Vec2;
use solidcraft_geom::prelude::*;

use crate::tests::v;
use crate::*;

/// A fixed line along x from (0, 0) to (40, 0) and a circle of radius `r` at `centre` (its
/// centre free, its radius set by a dimension). The line, the circle and the centre point.
fn line_and_circle(centre: Vec2, r: f64) -> (Sketch, usize, usize, usize) {
    let mut sk = Sketch::new();
    let l = sk.add_line(v(0.0, 0.0), v(40.0, 0.0), None, None, None).unwrap();
    let (a, b) = sk.curves[l].kind.ends().unwrap();
    for p in [a, b] {
        sk.add_constraint(ConstraintKind::Fix { p }, None).unwrap();
    }
    let c = sk.add_circle(centre, r, None, None).unwrap();
    let CurveKind::Circle { c: ci, .. } = sk.curves[c].kind else { panic!("not a circle") };
    sk.add_constraint(ConstraintKind::Radius { c, value: r }, None).unwrap();
    (sk, l, c, ci)
}

fn kind_at(sk: &Sketch, k: usize) -> ConstraintKind {
    sk.constraints[k].kind.clone()
}

#[test]
fn a_line_to_circle_distance_places_the_circle_its_gap_from_the_line() {
    let (mut sk, l, c, ci) = line_and_circle(v(20.0, 15.0), 5.0);
    let k = sk.constraints.len();
    sk.add_constraint(ConstraintKind::LineCircleDistance { l, c, value: 10.0, inside: false, far: false }, None).unwrap();
    // As drawn the gap is 15 − 5 = 10: the sketch already holds it.
    assert!((solver::measure_dimension(&sk, &kind_at(&sk, k)).unwrap() - 10.0).abs() < 1e-9);
    assert!(solve(&mut sk).ok());
    // A gap of 7 puts the centre 7 + 5 = 12 from the line, on the side it was drawn on.
    sk.constraints[k].kind.set_value(7.0);
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    let centre = sk.points[ci].pos;
    assert!((centre.y - 12.0).abs() < 1e-7, "{centre:?}");
    assert!((solver::measure_dimension(&sk, &kind_at(&sk, k)).unwrap() - 7.0).abs() < 1e-7);
    // Tangent: a gap of zero.
    sk.constraints[k].kind.set_value(0.0);
    assert!(solve(&mut sk).ok());
    assert!((sk.points[ci].pos.y - 5.0).abs() < 1e-7, "{:?}", sk.points[ci].pos);
}

#[test]
fn a_circle_below_the_line_stays_below_it() {
    let (mut sk, l, c, ci) = line_and_circle(v(20.0, -15.0), 5.0);
    let k = sk.constraints.len();
    sk.add_constraint(ConstraintKind::LineCircleDistance { l, c, value: 10.0, inside: false, far: false }, None).unwrap();
    assert!(solve(&mut sk).ok());
    sk.constraints[k].kind.set_value(3.0);
    assert!(solve(&mut sk).ok());
    assert!((sk.points[ci].pos.y + 8.0).abs() < 1e-7, "{:?}", sk.points[ci].pos);
}

#[test]
fn a_line_that_cuts_the_circle_measures_how_far_its_edge_reaches_past_it() {
    // Centre 3 above the line, radius 5: the edge reaches 5 − 3 = 2 below the line.
    let (mut sk, l, c, ci) = line_and_circle(v(20.0, 3.0), 5.0);
    let k = sk.constraints.len();
    sk.add_constraint(ConstraintKind::LineCircleDistance { l, c, value: 2.0, inside: true, far: false }, None).unwrap();
    assert!((solver::measure_dimension(&sk, &kind_at(&sk, k)).unwrap() - 2.0).abs() < 1e-9);
    assert!(solve(&mut sk).ok());
    // Reaching 4 past the line leaves the centre 5 − 4 = 1 above it.
    sk.constraints[k].kind.set_value(4.0);
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert!((sk.points[ci].pos.y - 1.0).abs() < 1e-7, "{:?}", sk.points[ci].pos);
}

#[test]
fn an_arc_is_measured_to_its_circle() {
    let mut sk = Sketch::new();
    let l = sk.add_line(v(0.0, 0.0), v(40.0, 0.0), None, None, None).unwrap();
    let a = sk.add_arc(v(20.0, 20.0), v(26.0, 20.0), v(14.0, 20.0), [None; 3], None).unwrap();
    let k = sk.constraints.len();
    sk.add_constraint(ConstraintKind::LineCircleDistance { l, c: a, value: 14.0, inside: false, far: false }, None).unwrap();
    // Centre 20 above the line, radius 6.
    assert!((solver::measure_dimension(&sk, &kind_at(&sk, k)).unwrap() - 14.0).abs() < 1e-9);
}

#[test]
fn the_dimension_needs_a_line_and_a_circle_or_arc() {
    let mut sk = Sketch::new();
    let l = sk.add_line(v(0.0, 0.0), v(40.0, 0.0), None, None, None).unwrap();
    let m = sk.add_line(v(0.0, 10.0), v(40.0, 10.0), None, None, None).unwrap();
    let c = sk.add_circle(v(20.0, 20.0), 5.0, None, None).unwrap();
    for (l, c) in [(m, l), (c, c), (c, l)] {
        assert!(sk.add_constraint(ConstraintKind::LineCircleDistance { l, c, value: 1.0, inside: false, far: false }, None).is_err(), "{l} {c}");
    }
    for value in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(sk.add_constraint(ConstraintKind::LineCircleDistance { l, c, value, inside: false, far: false }, None).is_err(), "{value}");
    }
}

#[test]
fn the_dimension_survives_a_round_trip_and_a_renumbering() {
    let (mut sk, l, c, _) = line_and_circle(v(20.0, 3.0), 5.0);
    sk.add_constraint(ConstraintKind::LineCircleDistance { l, c, value: 2.0, inside: true, far: false }, None).unwrap();
    let json = serde_json::to_value(&sk).unwrap();
    let saved = json["constraints"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(saved["type"], "line_circle_distance", "{saved}");
    assert_eq!(saved["inside"], true, "{saved}");
    let back: Sketch = serde_json::from_value(json).unwrap();
    assert_eq!(back.constraints, sk.constraints);
    // `inside` is left out when false.
    let outside = ConstraintKind::LineCircleDistance { l, c, value: 2.0, inside: false, far: false };
    assert!(serde_json::to_value(&outside).unwrap().get("inside").is_none());
    let mut k = outside;
    assert!(k.remap(&|p| Some(p), &|i| Some(i + 10)));
    assert_eq!(k.indices(), (vec![], vec![l + 10, c + 10]));
    assert!(!k.remap(&|p| Some(p), &|_| None));
}

/// A circle tangent to both lines of an angle and drawn inside it must stay inside when a length
/// dimension is added to one of the lines (#18364). The new dimension has no entry in the old
/// driving values, so the solve cannot compare the circle's side with the one it was drawn on.
#[test]
fn adding_a_length_dimension_keeps_a_tangent_circle_inside_the_angle() {
    let mut sk = Sketch::new();
    let bottom_left = sk.add_point(v(0.0, 0.0), None).unwrap();
    let top_left = sk.add_point(v(0.0, 200.0), None).unwrap();
    let top_mid = sk.add_point(v(35.0, 200.0), None).unwrap();
    let bottom_right = sk.add_point(v(71.24, 0.0), None).unwrap();
    let _left = sk.add_line(v(0.0, 0.0), v(0.0, 200.0), Some(bottom_left), Some(top_left), None).unwrap();
    let _top = sk.add_line(v(0.0, 200.0), v(35.0, 200.0), Some(top_left), Some(top_mid), None).unwrap();
    let diagonal = sk.add_line(v(35.0, 200.0), v(71.24, 0.0), Some(top_mid), Some(bottom_right), None).unwrap();
    let bottom = sk.add_line(v(0.0, 0.0), v(71.24, 0.0), Some(bottom_left), Some(bottom_right), None).unwrap();
    sk.add_constraint(ConstraintKind::Fix { p: bottom_left }, None).unwrap();
    sk.add_constraint(ConstraintKind::VerticalPoints { p: bottom_left, q: top_left }, None).unwrap();
    sk.add_constraint(ConstraintKind::HorizontalPoints { p: top_left, q: top_mid }, None).unwrap();
    sk.add_constraint(ConstraintKind::HorizontalPoints { p: bottom_left, q: bottom_right }, None).unwrap();
    sk.add_constraint(ConstraintKind::Distance { p: bottom_left, q: top_left, value: 200.0 }, None).unwrap();
    let centre = sk.add_point(v(59.27, 10.0), None).unwrap();
    let c = sk.add_circle(v(59.27, 10.0), 10.0, Some(centre), None).unwrap();
    sk.add_constraint(ConstraintKind::Radius { c, value: 10.0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: bottom, b: c }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: diagonal, b: c }, None).unwrap();
    assert!(solve(&mut sk).ok());
    assert!(sk.points[centre].pos.x < 71.24, "{:?}", sk.points[centre].pos);

    // Assigning 60mm to the bottom edge moves its far end and must keep the circle inside the
    // angle, i.e. to the left of the diagonal.
    let old = sk.driving_values();
    sk.add_constraint(ConstraintKind::Distance { p: bottom_left, q: bottom_right, value: 60.0 }, None).unwrap();
    let rep = solve_after_edit(&mut sk, &old, None);
    eprintln!("report: {rep:?}");
    eprintln!("centre after: {:?}", sk.points[centre].pos);
    assert!(rep.ok(), "{rep:?}");
    assert!(sk.points[centre].pos.x < 60.0, "the circle jumped outside the angle: {:?}", sk.points[centre].pos);
}

/// With the centre's x set too, the seed places the centre exactly (its offset line from the
/// dimension crossing the line of its x), before the numerical solver runs.
#[test]
fn the_seed_places_the_centre_by_construction() {
    for (drawn, inside, value, want) in [(v(20.0, 15.0), false, 7.0, v(20.0, 12.0)), (v(20.0, 3.0), true, 4.0, v(20.0, 1.0))] {
        let (mut sk, l, c, ci) = line_and_circle(drawn, 5.0);
        let (a, _) = sk.curves[l].kind.ends().unwrap();
        sk.add_constraint(ConstraintKind::DistanceX { p: a, q: ci, value: 20.0 }, None).unwrap();
        sk.add_constraint(ConstraintKind::LineCircleDistance { l, c, value, inside, far: false }, None).unwrap();
        let out = crate::tests::seed_of(&sk);
        assert!(out.placed_by[ci].is_some_and(crate::construct::Placement::anchors), "{out:?}");
        assert!(out.pos[ci].unwrap().dist(want) < 1e-9, "{out:?}");
        let rep = solve(&mut sk);
        assert!(rep.ok() && rep.dof == 0, "{rep:?}");
        assert!(sk.points[ci].pos.dist(want) < 1e-9, "{:?}", sk.points[ci].pos);
    }
}

/// #26202: to the far edge of the circle, the distance from the line is the centre's distance
/// plus the radius, kept on its side of the line, and drawn to the edge point farthest from it.
#[test]
fn a_line_to_the_far_edge_of_a_circle_places_the_circle() {
    let (mut sk, l, c, ci) = line_and_circle(v(20.0, 15.0), 5.0);
    let k = sk.constraints.len();
    sk.add_constraint(ConstraintKind::LineCircleDistance { l, c, value: 20.0, inside: false, far: true }, None).unwrap();
    assert!((solver::measure_dimension(&sk, &kind_at(&sk, k)).unwrap() - 20.0).abs() < 1e-9);
    sk.constraints[k].kind.set_value(30.0);
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert!((sk.points[ci].pos.y - 25.0).abs() < 1e-7, "{:?}", sk.points[ci].pos);
    let Some(DimFrame::Linear { p0, p1, .. }) = dim_frame(&sk, &kind_at(&sk, k)) else { panic!("no frame") };
    assert!((p0.y).abs() < 1e-7 && (p1.y - 30.0).abs() < 1e-7, "{p0:?} {p1:?}");
}

/// How a sketch lies in its plane: turned, mirrored and moved.
#[derive(Clone, Copy, Debug)]
struct Laid {
    degrees: f64,
    mirrored: bool,
    moved: Vec2,
}

impl Laid {
    fn at(self, x: f64, y: f64) -> Vec2 {
        let (s, c) = self.degrees.to_radians().det_sin_cos();
        let y = if self.mirrored { -y } else { y };
        self.moved + Vec2::new(c * x - s * y, s * x + c * y)
    }

    fn all() -> impl Iterator<Item = Laid> {
        [0.0, 30.0, 90.0, 123.4, 200.0].into_iter().flat_map(|degrees| {
            [false, true]
                .into_iter()
                .flat_map(move |mirrored| [Vec2::ZERO, Vec2::new(-37.3, 12.9)].into_iter().map(move |moved| Laid { degrees, mirrored, moved }))
        })
    }
}

/// A sketch in which only one place is left, to second order, for its last point, and where.
struct AtItsReach {
    name: &'static str,
    sk: Sketch,
    points: Vec<(usize, Vec2)>,
}

fn at_their_reach(laid: Laid, start: f64) -> Vec<AtItsReach> {
    let fixed = |sk: &mut Sketch, x: f64, y: f64| {
        let p = sk.add_point(laid.at(x, y), None).unwrap();
        sk.points[p].fixed = true;
        p
    };
    let wall = |sk: &mut Sketch, x: f64| {
        let (a, b) = (fixed(sk, x, -50.0), fixed(sk, x, 50.0));
        sk.add_line_pts(a, b, None).unwrap()
    };
    let mut out = Vec::new();

    // The shortest way from the origin to the line x = 10 is 10 mm: the foot is all that is left.
    let mut sk = Sketch::new();
    let (o, l) = (fixed(&mut sk, 0.0, 0.0), wall(&mut sk, 10.0));
    let p = sk.add_point(laid.at(10.0, start), None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p, c: l }, None).unwrap();
    sk.add_constraint(ConstraintKind::Distance { p: o, q: p, value: 10.0 }, None).unwrap();
    out.push(AtItsReach { name: "a point on a line", sk, points: vec![(p, laid.at(10.0, 0.0))] });

    // 5 mm from the origin and 7 mm from the line x = 12.
    let mut sk = Sketch::new();
    let (o, l) = (fixed(&mut sk, 0.0, 0.0), wall(&mut sk, 12.0));
    let p = sk.add_point(laid.at(4.0, start), None).unwrap();
    sk.add_constraint(ConstraintKind::Distance { p: o, q: p, value: 5.0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointLineDistance { p, l, value: 7.0 }, None).unwrap();
    out.push(AtItsReach { name: "a distance to a line", sk, points: vec![(p, laid.at(5.0, 0.0))] });

    // A circle of radius 4 with its centre on the line x = 10 touches one of radius 6 at the origin.
    let mut sk = Sketch::new();
    let l = wall(&mut sk, 10.0);
    let [big, small] = [(laid.at(0.0, 0.0), 6.0), (laid.at(10.0, start), 4.0)].map(|(at, r)| {
        let c = sk.add_circle(at, r, None, None).unwrap();
        sk.add_constraint(ConstraintKind::Radius { c, value: r }, None).unwrap();
        c
    });
    let centre = |c: usize| {
        let CurveKind::Circle { c, .. } = sk.curves[c].kind else { panic!("not a circle") };
        c
    };
    let (o, p) = (centre(big), centre(small));
    sk.points[o].fixed = true;
    sk.add_constraint(ConstraintKind::PointOnCurve { p, c: l }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: big, b: small }, None).unwrap();
    out.push(AtItsReach { name: "touching circles", sk, points: vec![(p, laid.at(10.0, 0.0))] });

    // Links of 10, 6 and 8 mm between points 24 mm apart lie stretched along one line.
    let mut sk = Sketch::new();
    let (a, b) = (fixed(&mut sk, 0.0, 0.0), fixed(&mut sk, 24.0, 0.0));
    let (p, q) = (sk.add_point(laid.at(9.0, start), None).unwrap(), sk.add_point(laid.at(15.0, -0.4 * start), None).unwrap());
    for (p, q, value) in [(a, p, 10.0), (p, q, 6.0), (q, b, 8.0)] {
        sk.add_constraint(ConstraintKind::Distance { p, q, value }, None).unwrap();
    }
    out.push(AtItsReach { name: "stretched links", sk, points: vec![(p, laid.at(10.0, 0.0)), (q, laid.at(16.0, 0.0))] });
    out
}

/// How far the points are from their places.
fn beside(sk: &Sketch, points: &[(usize, Vec2)]) -> f64 {
    points.iter().map(|(p, at)| sk.points[*p].pos.dist(*at)).fold(0.0, f64::max)
}

/// Its own values, each `times` as large.
fn scale_values(sk: &mut Sketch, times: f64) {
    for c in &mut sk.constraints {
        if let Some(value) = c.kind.value() {
            c.kind.set_value(value * times);
        }
    }
}

/// A distance that can only just be kept leaves one place for the point, and the solve ends there
/// and not beside it (#44849): off that place the distance changes with the square of the way, so
/// a residual of 1e-9 mm is still 1.4e-4 mm away.
#[test]
fn a_distance_that_can_only_just_be_kept_is_met_at_its_one_place() {
    for laid in Laid::all() {
        for start in [3.0, -0.7] {
            for AtItsReach { name, mut sk, points } in at_their_reach(laid, start) {
                let rep = solve(&mut sk);
                assert!(rep.ok(), "{name} {laid:?}: {rep:?}");
                let off = beside(&sk, &points);
                assert!(off < 1e-9, "{name} {laid:?} from {start}: {off:e}");
                assert_eq!((rep.dof, rep.redundant.len()), (0, 0), "{name} {laid:?}: {rep:?}");
                assert!(points.iter().all(|(p, _)| rep.point_determined[*p]), "{name} {laid:?}: {rep:?}");
            }
        }
    }
}

/// So does the solve after the values are typed, and a point that is dragged there and let go.
#[test]
fn a_distance_edited_or_dragged_to_the_end_of_its_reach_is_met_there() {
    for laid in Laid::all() {
        for AtItsReach { name, mut sk, points } in at_their_reach(laid, 3.0) {
            // The others can't be kept with every value larger.
            if !["a point on a line", "stretched links"].contains(&name) {
                continue;
            }
            scale_values(&mut sk, 1.2);
            let rep = solve(&mut sk);
            assert!(rep.ok() && beside(&sk, &points) > 1.0, "{name} {laid:?}: {rep:?}");
            let old = sk.driving_values();
            scale_values(&mut sk, 1.0 / 1.2);
            let rep = solve_after_value_edit(&mut sk, &old);
            let off = beside(&sk, &points);
            assert!(rep.ok() && off < 1e-9, "{name} {laid:?} edited: {off:e} {rep:?}");

            for to in [Vec2::new(2.0, 1.5), Vec2::new(-0.3, -1.0)] {
                let (p, at) = points[0];
                move_point_towards(&mut sk, p, at + to, 5.0, Some(&mut Budget::frame()), |_, _| true);
                let off = beside(&sk, &points);
                assert!(off < 1e-9, "{name} {laid:?} dragged by {to:?}: {off:e}");
                assert!(solve(&mut sk).ok());
                let off = beside(&sk, &points);
                assert!(off < 1e-9, "{name} {laid:?} released from {to:?}: {off:e}");
            }
        }
    }
}

/// A distance a little longer than the shortest is kept beside that place, on the side the point
/// was on, and one that is too short is still refused with the same constraints.
#[test]
fn a_distance_a_little_off_the_end_of_its_reach_is_not_taken_there() {
    let laid = Laid { degrees: 30.0, mirrored: false, moved: v(-37.3, 12.9) };
    for start in [3.0, -3.0] {
        for by in [5e-10, 1e-8, 1e-6, 1e-3, 0.05] {
            let AtItsReach { mut sk, points, .. } = at_their_reach(laid, start).swap_remove(0);
            let k = sk.constraints.iter().position(|c| c.kind.value().is_some()).unwrap();
            sk.constraints[k].kind.set_value(10.0 + by);
            let rep = solve(&mut sk);
            assert!(rep.ok() && rep.dof == 0, "{by:e}: {rep:?}");
            // The distance's residual of up to 1e-9 mm lets the point end nearer.
            let across = ((10.0 + by) * (10.0 + by) - 100.0).sqrt();
            let off = sk.points[points[0].0].pos.dist(laid.at(10.0, across.copysign(start)));
            assert!(off <= 1e-9 * 10.0 / across + 1e-9, "{by:e}: {off:e} from a place {across:e} beside");
        }
        let AtItsReach { mut sk, .. } = at_their_reach(laid, start).swap_remove(0);
        let k = sk.constraints.iter().position(|c| c.kind.value().is_some()).unwrap();
        sk.constraints[k].kind.set_value(9.9);
        let rep = solve(&mut sk);
        let ids: Vec<String> = sk.constraints.iter().map(|c| c.id.clone()).collect();
        assert!(!rep.ok() && rep.dof == 1, "{rep:?}");
        assert_eq!((&rep.failing, &rep.redundant), (&ids, &vec![ids[k].clone()]));
    }
}

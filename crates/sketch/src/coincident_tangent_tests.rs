//! A line and an arc that meet at two separate points tied by `Coincident` (not at one shared
//! point), plus `Tangent`. The tangency has to be read at that touch point: the touch-free form
//! (distance from the centre equals the radius) is a double root there, so it converged to only
//! sqrt(residual) of tangent and lost a row of rank when the start already was tangent.

use cad_geom::det::DetMath;
use cad_values::Vec2;
use solidcraft_geom::prelude::*;

use crate::tests::{Lcg, v};
use crate::*;

/// Circumcentre of three points.
fn circumcentre(a: Vec2, t: Vec2, b: Vec2) -> Vec2 {
    let d = 2.0 * (a.x * (t.y - b.y) + t.x * (b.y - a.y) + b.x * (a.y - t.y));
    let (a2, t2, b2) = (a.len().det_powi(2), t.len().det_powi(2), b.len().det_powi(2));
    Vec2::new((a2 * (t.y - b.y) + t2 * (b.y - a.y) + b2 * (a.y - t.y)) / d, (a2 * (b.x - t.x) + t2 * (a.x - b.x) + b2 * (t.x - a.x)) / d)
}

struct Joint {
    sk: Sketch,
    line: usize,
    arc: usize,
    line_end: usize,
    arc_start: usize,
}

/// Line (0,0)-(10,0) and the arc through (10,0), (15,5), (10,10), each coordinate moved by `j`.
fn joint(j: [f64; 10]) -> Joint {
    let mut sk = Sketch::new();
    let line = sk.add_line(v(j[0], j[1]), v(10.0 + j[2], j[3]), None, None, Some("l")).unwrap();
    let (a, t, b) = (v(10.0 + j[4], j[5]), v(15.0 + j[6], 5.0 + j[7]), v(10.0 + j[8], 10.0 + j[9]));
    let arc = sk.add_arc(circumcentre(a, t, b), a, b, [None, None, None], Some("a")).unwrap();
    let (CurveKind::Line { b: line_end, .. }, CurveKind::Arc { a: arc_start, .. }) = (sk.curves[line].kind.clone(), sk.curves[arc].kind.clone())
    else {
        panic!("a line and an arc")
    };
    sk.add_constraint(ConstraintKind::Coincident { p: line_end, q: arc_start }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: line, b: arc }, None).unwrap();
    Joint { sk, line, arc, line_end, arc_start }
}

/// The centre-to-joint radius's component along the line: the tangency error in mm.
fn tangency_error(jt: &Joint) -> f64 {
    let (p0, p1) = match jt.sk.curves[jt.line].kind {
        CurveKind::Line { a, b } => (jt.sk.points[a].pos, jt.sk.points[b].pos),
        _ => panic!("line"),
    };
    let d = p1 - p0;
    (jt.sk.points[jt.arc_start].pos - jt.sk.center(jt.arc).unwrap()).dot(d) / d.len()
}

#[test]
fn coincident_tangent_holds_in_the_stored_points() {
    let mut rng = Lcg(12345);
    for amp in [0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0] {
        let mut j = [0.0; 10];
        for x in &mut j {
            *x = rng.range(-amp, amp);
        }
        let mut jt = joint(j);
        let rep = solve(&mut jt.sk);
        assert!(rep.ok(), "amp {amp}: {rep:?}");
        let err = tangency_error(&jt);
        // Was 5e-5 .. 1e-4 mm with a reported residual of 1e-10.
        assert!(err.abs() < 1e-8, "amp {amp}: tangency error {err}");
        let gap = jt.sk.points[jt.line_end].pos.dist(jt.sk.points[jt.arc_start].pos);
        assert!(gap < 1e-8, "amp {amp}: gap {gap}");
        assert_eq!(rep.dof, 6, "amp {amp}: {rep:?}");
        assert!(rep.redundant.is_empty(), "amp {amp}: {rep:?}");
    }
}

#[test]
fn coincident_tangent_dof_does_not_depend_on_the_start() {
    let rough = [0.03, -0.04, 0.02, 0.05, -0.05, 0.04, 0.04, -0.03, -0.02, 0.05];
    let mut reports = Vec::new();
    for j in [[0.0; 10], rough] {
        let mut jt = joint(j);
        reports.push(solve(&mut jt.sk));
    }
    for rep in &reports {
        // 4 (line) + 5 (arc) - 2 (coincident) - 1 (tangent).
        assert_eq!(rep.dof, 6, "{rep:?}");
        assert!(rep.redundant.is_empty(), "{rep:?}");
        assert!(rep.failing.is_empty(), "{rep:?}");
    }
}

#[test]
fn a_coincident_chain_still_finds_the_touch_point() {
    let mut jt = joint([0.03, -0.04, 0.02, 0.05, -0.05, 0.04, 0.04, -0.03, -0.02, 0.05]);
    // The line end is tied to the arc start only through a third point.
    let mid = jt.sk.add_point(v(10.0, 0.0), None).unwrap();
    jt.sk.constraints.remove(0);
    jt.sk.add_constraint(ConstraintKind::Coincident { p: jt.line_end, q: mid }, None).unwrap();
    jt.sk.add_constraint(ConstraintKind::Coincident { p: mid, q: jt.arc_start }, None).unwrap();
    let rep = solve(&mut jt.sk);
    assert!(rep.ok(), "{rep:?}");
    let err = tangency_error(&jt);
    assert!(err.abs() < 1e-8, "tangency error {err}");
}

#[test]
fn a_duplicate_dimension_beside_the_tangent_joint_is_still_redundant() {
    let mut jt = joint([0.0; 10]);
    let l = jt.line;
    jt.sk.add_constraint(ConstraintKind::Length { l, value: 10.0 }, None).unwrap();
    jt.sk.add_constraint(ConstraintKind::Length { l, value: 10.0 }, None).unwrap();
    let rep = solve(&mut jt.sk);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.redundant.len(), 1, "{rep:?}");
    assert_eq!(rep.dof, 5, "{rep:?}");
}

#[test]
fn conflicting_dimensions_beside_the_tangent_joint_still_fail() {
    let mut jt = joint([0.0; 10]);
    let l = jt.line;
    jt.sk.add_constraint(ConstraintKind::Length { l, value: 10.0 }, None).unwrap();
    jt.sk.add_constraint(ConstraintKind::Length { l, value: 12.0 }, None).unwrap();
    let rep = solve(&mut jt.sk);
    assert_eq!(rep.status, SolveStatus::Failed, "{rep:?}");
    assert!(!rep.failing.is_empty(), "{rep:?}");
}

/// A line at y = 5 and a circle of radius 5 at the origin; the contact is a free point.
struct FreePoint {
    sk: Sketch,
    line: usize,
    circle: usize,
    p: usize,
}

fn free_point_contact(j: [f64; 8], tied_to_line_end: bool) -> FreePoint {
    let mut sk = Sketch::new();
    let line =
        sk.add_line(v(-8.0 + j[0], 5.0 + j[1]), v(if tied_to_line_end { 0.0 } else { 8.0 } + j[2], 5.0 + j[3]), None, None, Some("l")).unwrap();
    let circle = sk.add_circle(v(j[4], j[5]), 5.0, None, Some("c")).unwrap();
    let p = sk.add_point(v(j[6], 5.0 + j[7]), None).unwrap();
    let CurveKind::Line { b: line_end, .. } = sk.curves[line].kind.clone() else { panic!("line") };
    if tied_to_line_end {
        // S10: line end ~ free point p, p on the circle.
        sk.add_constraint(ConstraintKind::Coincident { p, q: line_end }, None).unwrap();
    } else {
        // S2b: p on the line and on the circle.
        sk.add_constraint(ConstraintKind::PointOnCurve { p, c: line }, None).unwrap();
    }
    sk.add_constraint(ConstraintKind::PointOnCurve { p, c: circle }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: line, b: circle }, None).unwrap();
    sk.add_constraint(ConstraintKind::Radius { c: circle, value: 5.0 }, None).unwrap();
    FreePoint { sk, line, circle, p }
}

fn free_point_error(f: &FreePoint) -> f64 {
    let CurveKind::Line { a, b } = f.sk.curves[f.line].kind else { panic!("line") };
    let d = f.sk.points[b].pos - f.sk.points[a].pos;
    (f.sk.points[f.p].pos - f.sk.center(f.circle).unwrap()).dot(d) / d.len()
}

#[test]
fn a_free_point_contact_is_tangent_and_counted_the_same_from_every_start() {
    // 9 variables (line 4, circle 3, point 2); equations: point on circle, tangent, radius, plus either
    // the coincidence (2, S10: dof 4) or the point on the line (1, S2b: dof 5).
    let mut rng = Lcg(2024);
    for tied in [true, false] {
        for amp in [0.0, 0.01, 0.05, 0.5, 1.0] {
            let mut j = [0.0; 8];
            for x in &mut j {
                *x = if amp == 0.0 { 0.0 } else { rng.range(-amp, amp) };
            }
            let mut f = free_point_contact(j, tied);
            let rep = solve(&mut f.sk);
            assert!(rep.ok(), "tied {tied} amp {amp}: {rep:?}");
            assert_eq!(rep.dof, if tied { 4 } else { 5 }, "tied {tied} amp {amp}: {rep:?}");
            assert!(rep.redundant.is_empty(), "tied {tied} amp {amp}: {rep:?}");
            let err = free_point_error(&f);
            assert!(err.abs() < 1e-8, "tied {tied} amp {amp}: contact perpendicular {err}");
        }
    }
}

#[test]
fn a_tangent_to_a_collapsed_round_curve_fails() {
    // The line passes through the arc's centre while the joint is tangent: only a radius of 0 holds.
    let mut jt = joint([0.03, -0.04, 0.02, 0.05, -0.05, 0.04, 0.04, -0.03, -0.02, 0.05]);
    let CurveKind::Arc { c, .. } = jt.sk.curves[jt.arc].kind else { panic!("arc") };
    jt.sk.add_constraint(ConstraintKind::PointOnCurve { p: c, c: jt.line }, None).unwrap();
    let rep = solve(&mut jt.sk);
    assert_eq!(rep.status, SolveStatus::Failed, "{rep:?}");
    assert!(rep.failing.contains(&"k2".to_string()), "{rep:?}");
}

#[test]
fn an_infeasible_tangent_joint_names_the_tangent_too() {
    let mut jt = joint([0.03, -0.04, 0.02, 0.05, -0.05, 0.04, 0.04, -0.03, -0.02, 0.05]);
    let CurveKind::Arc { c, .. } = jt.sk.curves[jt.arc].kind else { panic!("arc") };
    jt.sk.add_constraint(ConstraintKind::Radius { c: jt.arc, value: 5.0 }, None).unwrap();
    jt.sk.add_constraint(ConstraintKind::PointLineDistance { p: c, l: jt.line, value: 4.0 }, None).unwrap();
    let rep = solve(&mut jt.sk);
    assert_eq!(rep.status, SolveStatus::Failed, "{rep:?}");
    // k1 is the coincident, k2 the tangent.
    assert!(rep.failing.contains(&"k2".to_string()), "{rep:?}");
}

/// The unsolved sketch of the critic's c2_t6: the tangent is violated because the Coincident is.
#[test]
fn constraint_residual_still_shows_a_violated_tying_constraint() {
    let mut sk = Sketch::new();
    let l = sk.add_line(v(-5.0, 3.0), v(5.0, 3.0), None, None, Some("l")).unwrap();
    let c = sk.add_circle(v(0.0, 0.0), 5.0, None, Some("c")).unwrap();
    let q = sk.add_point(v(0.0, 5.0), None).unwrap();
    let CurveKind::Line { b: end, .. } = sk.curves[l].kind.clone() else { panic!("line") };
    sk.add_constraint(ConstraintKind::PointOnCurve { p: q, c }, None).unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: end, q }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: l, b: c }, None).unwrap();
    let r = constraint_residual(&sk, 2).unwrap();
    // The distance from the centre to the line is 3 against a radius of 5.
    assert!((r - 2.0).abs() < 1e-12, "{r}");
}

#[test]
fn a_midpoint_contact_is_tangent_and_counted_the_same_from_every_start() {
    let mut rng = Lcg(5);
    for amp in [0.0, 0.05, 0.5] {
        let mut j = [0.0; 6];
        for x in &mut j {
            *x = if amp == 0.0 { 0.0 } else { rng.range(-amp, amp) };
        }
        let mut sk = Sketch::new();
        let l = sk.add_line(v(-8.0 + j[0], 5.0 + j[1]), v(8.0 + j[2], 5.0 + j[3]), None, None, Some("l")).unwrap();
        let c = sk.add_circle(v(j[4], j[5]), 5.0, None, Some("c")).unwrap();
        let m = sk.add_point(v(0.0, 5.0), None).unwrap();
        sk.add_constraint(ConstraintKind::Midpoint { p: m, l }, None).unwrap();
        sk.add_constraint(ConstraintKind::PointOnCurve { p: m, c }, None).unwrap();
        sk.add_constraint(ConstraintKind::Tangent { a: l, b: c }, None).unwrap();
        let rep = solve(&mut sk);
        assert!(rep.ok(), "amp {amp}: {rep:?}");
        // 4 + 3 + 2 = 9 variables, midpoint 2, on circle 1, tangent 1.
        assert_eq!(rep.dof, 5, "amp {amp}: {rep:?}");
        assert!(rep.redundant.is_empty(), "amp {amp}: {rep:?}");
        let CurveKind::Line { a, b } = sk.curves[l].kind else { panic!("line") };
        let d = sk.points[b].pos - sk.points[a].pos;
        let err = (sk.points[m].pos - sk.center(c).unwrap()).dot(d) / d.len();
        assert!(err.abs() < 1e-8, "amp {amp}: {err}");
    }
}

#[test]
fn a_tangent_is_never_failing_while_the_sketch_is_solved() {
    let mut rng = Lcg(31);
    for trial in 0..60 {
        let amp = [0.05, 0.4, 1.0][trial % 3];
        let mut j = [0.0; 10];
        for x in &mut j {
            *x = rng.range(-amp, amp);
        }
        let mut jt = joint(j);
        let rep = solve(&mut jt.sk);
        if rep.status == SolveStatus::Solved {
            assert!(rep.failing.is_empty(), "trial {trial}: {rep:?}");
        }
    }
}

/// Fixed lines y = -12 (two pieces, the second ending at x = 16.8) and x = 20, and an arc from
/// that end to a point on x = 20, tangent to both lines. Its start is held on y = -12 only by
/// being fixed there. Touching y = -12 at (16.8, -12) puts the centre at x = 16.8; touching
/// x = 20 at the end gives r = 20 - 16.8 = 3.2, so the centre is at y = -12 + 3.2 = -8.8.
fn held_end_fillet() -> (Sketch, usize) {
    let mut sk = Sketch::new();
    let l1 = sk.add_line(v(10.0, -12.0), v(20.0, -12.0), None, None, None).unwrap();
    let l2 = sk.add_line(v(20.0, -12.0), v(20.0, 0.0), None, None, None).unwrap();
    let l3 = sk.add_line(v(0.0, -12.0), v(16.8, -12.0), None, None, None).unwrap();
    for l in [l1, l2, l3] {
        sk.curves[l].fixed = true;
    }
    let CurveKind::Line { b: start, .. } = sk.curves[l3].kind.clone() else { panic!("line") };
    let arc = sk.add_arc(v(17.4, -9.2), v(16.8, -12.0), v(20.0, -9.2), [None, Some(start), None], None).unwrap();
    let CurveKind::Arc { b: end, .. } = sk.curves[arc].kind.clone() else { panic!("arc") };
    sk.add_constraint(ConstraintKind::PointOnCurve { p: end, c: l2 }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: arc, b: l1 }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: arc, b: l2 }, None).unwrap();
    (sk, arc)
}

#[test]
fn a_tangent_at_an_end_held_partway_along_a_fixed_line_is_exact() {
    let (mut sk, arc) = held_end_fillet();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    let centre = sk.center(arc).unwrap();
    assert!(centre.dist(v(16.8, -8.8)) < 1e-9, "{centre:?}");
    assert!((sk.radius(arc).unwrap() - 3.2).abs() < 1e-9);
    assert_eq!(rep.dof, 0, "{rep:?}");
    assert!(rep.redundant.is_empty(), "{rep:?}");
}

#[test]
fn a_vertical_beside_the_held_end_tangent_is_redundant() {
    let (mut sk, arc) = held_end_fillet();
    let CurveKind::Arc { c, a, .. } = sk.curves[arc].kind.clone() else { panic!("arc") };
    sk.add_constraint(ConstraintKind::VerticalPoints { p: c, q: a }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert!(sk.center(arc).unwrap().dist(v(16.8, -8.8)) < 1e-9);
    assert_eq!(rep.dof, 0, "{rep:?}");
    assert_eq!(rep.redundant.len(), 1, "{rep:?}");
}

#[test]
fn an_arc_tangent_at_an_end_held_on_a_fixed_circle_is_exact() {
    // The arc starts at the fixed point (3, 4) of the fixed circle of radius 5 at the origin
    // (9 + 16 = 25) and its centre is on y = 8. Touching there puts the centre on the line
    // through the origin and (3, 4): (6, 8), radius 5.
    let mut sk = Sketch::new();
    let circle = sk.add_circle(v(0.0, 0.0), 5.0, None, None).unwrap();
    let line = sk.add_line(v(0.0, 8.0), v(20.0, 8.0), None, None, None).unwrap();
    for c in [circle, line] {
        sk.curves[c].fixed = true;
    }
    let p = sk.add_point(v(3.0, 4.0), None).unwrap();
    sk.add_constraint(ConstraintKind::Fix { p }, None).unwrap();
    let arc = sk.add_arc(v(6.4, 7.7), v(3.0, 4.0), v(11.2, 8.1), [None, Some(p), None], None).unwrap();
    let CurveKind::Arc { c, .. } = sk.curves[arc].kind.clone() else { panic!("arc") };
    sk.add_constraint(ConstraintKind::PointOnCurve { p: c, c: line }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: arc, b: circle }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    let centre = sk.center(arc).unwrap();
    assert!(centre.dist(v(6.0, 8.0)) < 1e-9, "{centre:?}");
    assert!((sk.radius(arc).unwrap() - 5.0).abs() < 1e-9);
    // Centre 2 + end 2, less the arc's own equation, the centre on the line and the tangent.
    assert_eq!(rep.dof, 1, "{rep:?}");
    assert!(rep.redundant.is_empty(), "{rep:?}");
}

#[test]
fn a_gap_far_from_the_origin_is_not_a_touch_point() {
    // The line is y = 0 around x = 1e8. A start 1e-5 above it is not on it; one at y = 0 is.
    for (y, held) in [(1e-5, false), (0.0, true)] {
        let mut sk = Sketch::new();
        let line = sk.add_line(v(1e8 - 10.0, 0.0), v(1e8 + 10.0, 0.0), None, None, None).unwrap();
        sk.curves[line].fixed = true;
        let start = sk.add_point(v(1e8, y), None).unwrap();
        sk.add_constraint(ConstraintKind::Fix { p: start }, None).unwrap();
        let arc = sk.add_arc(v(1e8, 1.0), v(1e8, y), v(1e8 + 1.0, 1.0), [None, Some(start), None], None).unwrap();
        let on_curve = crate::solver::points_on_curves(&sk);
        let k = ConstraintKind::Tangent { a: arc, b: line };
        assert_eq!(crate::solver::touch_point(&sk, &k, &on_curve, &mut None), held.then_some(start), "y = {y}");
    }
}

#[test]
fn a_point_left_on_the_line_by_the_solver_is_a_touch_point() {
    // The line is y = 0. The solver takes a sketch as solved up to 1e-9, so a point held 9e-10 off
    // the line is on it; one 2e-9 off is not.
    for (y, held) in [(9e-10, true), (-9e-10, true), (2e-9, false)] {
        let mut sk = Sketch::new();
        let line = sk.add_line(v(-10.0, 0.0), v(10.0, 0.0), None, None, None).unwrap();
        sk.curves[line].fixed = true;
        let start = sk.add_point(v(0.0, y), None).unwrap();
        sk.add_constraint(ConstraintKind::Fix { p: start }, None).unwrap();
        let arc = sk.add_arc(v(0.0, 1.0), v(0.0, y), v(1.0, 1.0), [None, Some(start), None], None).unwrap();
        let on_curve = crate::solver::points_on_curves(&sk);
        let k = ConstraintKind::Tangent { a: arc, b: line };
        assert_eq!(crate::solver::touch_point(&sk, &k, &on_curve, &mut None), held.then_some(start), "y = {y}");
    }
}

#[test]
fn a_driven_point_on_curve_is_not_a_touch_point() {
    // The fixed circle of radius 1 at (0, 10) is 9 clear of the fixed line y = 0. A driven
    // point-on-curve holds nothing, so the fixed point (0, 0) is not on the circle.
    let mut sk = Sketch::new();
    let circle = sk.add_circle(v(0.0, 10.0), 1.0, None, None).unwrap();
    let line = sk.add_line(v(-10.0, 0.0), v(10.0, 0.0), None, None, None).unwrap();
    for c in [circle, line] {
        sk.curves[c].fixed = true;
    }
    let p = sk.add_point(v(0.0, 0.0), None).unwrap();
    sk.add_constraint(ConstraintKind::Fix { p }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p, c: circle }, None).unwrap();
    sk.constraints.last_mut().unwrap().driven = true;
    sk.add_constraint(ConstraintKind::Tangent { a: line, b: circle }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(!rep.ok(), "{rep:?}");
}

#[test]
fn line_on_two_equal_circles_vertical_horizontal_and_angled_is_fully_constrained() {
    for (angle, label) in [(0.0_f64, "vertical"), (std::f64::consts::FRAC_PI_2, "horizontal"), (30.0_f64.to_radians(), "30deg")] {
        let rot = |p: Vec2| -> Vec2 {
            let (s, c) = angle.det_sin_cos();
            Vec2::new(p.x * c - p.y * s, p.x * s + p.y * c)
        };
        for (start, end, case_name) in [(v(-4.0, -3.0), v(-4.0, -23.0), "away"), (v(-5.0, 0.0), v(-5.0, -20.0), "at_tangent")] {
            let mut sk = Sketch::new();
            let c1 = sk.add_circle(rot(v(0.0, 0.0)), 5.0, None, Some("c1")).unwrap();
            let c2 = sk.add_circle(rot(v(0.0, -20.0)), 5.0, None, Some("c2")).unwrap();
            sk.curves[c1].fixed = true;
            sk.curves[c2].fixed = true;
            if let CurveKind::Circle { c, .. } = sk.curves[c1].kind {
                sk.points[c].fixed = true;
            }
            if let CurveKind::Circle { c, .. } = sk.curves[c2].kind {
                sk.points[c].fixed = true;
            }
            let l1 = sk.add_line(rot(start), rot(end), None, None, Some("l1")).unwrap();
            let CurveKind::Line { a, b } = sk.curves[l1].kind else { panic!("line") };
            match label {
                "vertical" => sk.add_constraint(ConstraintKind::Vertical { l: l1 }, None).unwrap(),
                "horizontal" => sk.add_constraint(ConstraintKind::Horizontal { l: l1 }, None).unwrap(),
                _ => sk.add_constraint(ConstraintKind::LineAngle { l: l1, value: -std::f64::consts::FRAC_PI_2 + angle }, None).unwrap(),
            };
            sk.add_constraint(ConstraintKind::PointOnCurve { p: a, c: c1 }, None).unwrap();
            sk.add_constraint(ConstraintKind::PointOnCurve { p: b, c: c2 }, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: l1, b: c1 }, None).unwrap();
            let rep = solve(&mut sk);
            assert!(rep.ok(), "{label} {case_name}: {rep:?}");
            assert_eq!(rep.dof, 0, "{label} {case_name}: {rep:?}");
            assert!(rep.redundant.is_empty(), "{label} {case_name}: {rep:?}");
            assert!(rep.point_determined[a], "{label} {case_name}: start determined");
            assert!(rep.point_determined[b], "{label} {case_name}: end determined");
            assert!(rep.curve_determined[l1], "{label} {case_name}: line determined");
            for ci in 0..sk.constraints.len() {
                assert!(determined_by(&sk, ci).is_empty(), "{label} {case_name}: constraint {ci} should not be redundant");
            }
            let tol = if case_name == "away" { 2e-4 } else { 1e-7 };
            assert!(sk.points[a].pos.dist(rot(v(-5.0, 0.0))) < tol, "{label} {case_name}: {:?}", sk.points[a].pos);
            assert!(sk.points[b].pos.dist(rot(v(-5.0, -20.0))) < tol, "{label} {case_name}: {:?}", sk.points[b].pos);
        }
    }
}

#[test]
fn line_on_two_equal_circles_with_free_equal_radii_has_one_dof() {
    let mut sk = Sketch::new();
    let c1 = sk.add_circle(v(0.0, 0.0), 5.0, None, Some("c1")).unwrap();
    let c2 = sk.add_circle(v(0.0, -20.0), 5.0, None, Some("c2")).unwrap();
    if let CurveKind::Circle { c, .. } = sk.curves[c1].kind {
        sk.points[c].fixed = true;
    }
    if let CurveKind::Circle { c, .. } = sk.curves[c2].kind {
        sk.points[c].fixed = true;
    }
    sk.add_constraint(ConstraintKind::Equal { a: c1, b: c2 }, None).unwrap();
    let l1 = sk.add_line(v(-5.0, 0.0), v(-5.0, -20.0), None, None, Some("l1")).unwrap();
    let CurveKind::Line { a, b } = sk.curves[l1].kind else { panic!("line") };
    sk.add_constraint(ConstraintKind::Vertical { l: l1 }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: a, c: c1 }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: b, c: c2 }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: l1, b: c1 }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof, 1, "{rep:?}");
    assert!(rep.redundant.is_empty(), "{rep:?}");
}

#[test]
fn point_on_circle_with_tangent_distance_x_is_fully_constrained() {
    let mut sk = Sketch::new();
    let c1 = sk.add_circle(v(0.0, 0.0), 5.0, None, Some("c1")).unwrap();
    sk.curves[c1].fixed = true;
    let origin = if let CurveKind::Circle { c, .. } = sk.curves[c1].kind {
        sk.points[c].fixed = true;
        c
    } else {
        panic!("circle");
    };
    let p = sk.add_point(v(5.0, 0.0), Some("p")).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p, c: c1 }, None).unwrap();
    sk.add_constraint(ConstraintKind::DistanceX { p: origin, q: p, value: 5.0 }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof, 0, "{rep:?}");
    // #43692: held by the touch alone, and firmly once its height is given too.
    assert_eq!(rep.touching, 1, "{rep:?}");
    assert!(rep.point_determined[p], "{rep:?}");
    assert!(rep.redundant.is_empty(), "{rep:?}");
    for ci in 0..sk.constraints.len() {
        assert!(determined_by(&sk, ci).is_empty(), "constraint {ci} should not be redundant");
    }
    sk.add_constraint(ConstraintKind::DistanceY { p: origin, q: p, value: 0.0 }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 0 && rep.touching == 0, "{rep:?}");
}

#[test]
fn point_on_two_tangent_circles_is_fully_constrained_but_identical_circles_stay_redundant() {
    // Externally tangent circles at (5, 0) and internally tangent circles at (5, 0).
    for (c2_center, c2_radius, label) in [(v(10.0, 0.0), 5.0, "external"), (v(2.0, 0.0), 3.0, "internal")] {
        let mut sk = Sketch::new();
        let c1 = sk.add_circle(v(0.0, 0.0), 5.0, None, Some("c1")).unwrap();
        let c2 = sk.add_circle(c2_center, c2_radius, None, Some("c2")).unwrap();
        for c in [c1, c2] {
            sk.curves[c].fixed = true;
            if let CurveKind::Circle { c: center, .. } = sk.curves[c].kind {
                sk.points[center].fixed = true;
            }
        }
        let p = sk.add_point(v(5.0, 0.0), Some("p")).unwrap();
        sk.add_constraint(ConstraintKind::PointOnCurve { p, c: c1 }, None).unwrap();
        sk.add_constraint(ConstraintKind::PointOnCurve { p, c: c2 }, None).unwrap();
        let rep = solve(&mut sk);
        assert!(rep.ok(), "{label}: {rep:?}");
        assert_eq!(rep.dof, 0, "{label}: {rep:?}");
        assert!(rep.point_determined[p], "{label}: {rep:?}");
        assert!(rep.redundant.is_empty(), "{label}: {rep:?}");
    }

    // Identical circles: still 1 DOF and 1 redundant constraint.
    let mut sk = Sketch::new();
    let c1 = sk.add_circle(v(0.0, 0.0), 5.0, None, Some("c1")).unwrap();
    let c2 = sk.add_circle(v(0.0, 0.0), 5.0, None, Some("c2")).unwrap();
    for c in [c1, c2] {
        sk.curves[c].fixed = true;
        if let CurveKind::Circle { c: center, .. } = sk.curves[c].kind {
            sk.points[center].fixed = true;
        }
    }
    let p = sk.add_point(v(5.0, 0.0), Some("p")).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p, c: c1 }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p, c: c2 }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof, 1, "{rep:?}");
    assert_eq!(rep.redundant.len(), 1, "{rep:?}");
}

#[test]
fn duplicate_constraint_beside_second_order_lock_stays_redundant() {
    let mut sk = Sketch::new();
    let c1 = sk.add_circle(v(0.0, 0.0), 5.0, None, Some("c1")).unwrap();
    let c2 = sk.add_circle(v(0.0, -20.0), 5.0, None, Some("c2")).unwrap();
    for c in [c1, c2] {
        sk.curves[c].fixed = true;
        if let CurveKind::Circle { c: center, .. } = sk.curves[c].kind {
            sk.points[center].fixed = true;
        }
    }
    let l1 = sk.add_line(v(-5.0, 0.0), v(-5.0, -20.0), None, None, Some("l1")).unwrap();
    let CurveKind::Line { a, b } = sk.curves[l1].kind else { panic!("line") };
    sk.add_constraint(ConstraintKind::Vertical { l: l1 }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: a, c: c1 }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: b, c: c2 }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: l1, b: c1 }, None).unwrap();
    let dup = sk.add_constraint(ConstraintKind::VerticalPoints { p: a, q: b }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof, 0, "{rep:?}");
    assert_eq!(rep.redundant, vec![dup], "{rep:?}");
}

#[test]
fn line_on_two_equal_circles_with_extra_free_circles_keeps_free_dofs() {
    let mut sk = Sketch::new();
    let c1 = sk.add_circle(v(0.0, 0.0), 5.0, None, Some("c1")).unwrap();
    let c2 = sk.add_circle(v(0.0, -20.0), 5.0, None, Some("c2")).unwrap();
    for c in [c1, c2] {
        sk.curves[c].fixed = true;
        if let CurveKind::Circle { c: center, .. } = sk.curves[c].kind {
            sk.points[center].fixed = true;
        }
    }
    let l1 = sk.add_line(v(-5.0, 0.0), v(-5.0, -20.0), None, None, Some("l1")).unwrap();
    let CurveKind::Line { a, b } = sk.curves[l1].kind else { panic!("line") };
    sk.add_constraint(ConstraintKind::Vertical { l: l1 }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: a, c: c1 }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: b, c: c2 }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: l1, b: c1 }, None).unwrap();

    // Two free-radius circles constrained through `a` add 2*(3 - 1) = 4 free DOFs directly
    // inside the same connected residual-block component as `l1` and the tangent constraint.
    let fc1 = sk.add_circle(v(-15.0, 0.0), 10.0, None, Some("fc1")).unwrap();
    let fc2 = sk.add_circle(v(-5.0, 12.0), 12.0, None, Some("fc2")).unwrap();
    let CurveKind::Circle { c: p1, .. } = sk.curves[fc1].kind else { panic!("circle") };
    let CurveKind::Circle { c: p2, .. } = sk.curves[fc2].kind else { panic!("circle") };
    sk.add_constraint(ConstraintKind::PointOnCurve { p: a, c: fc1 }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: a, c: fc2 }, None).unwrap();

    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof, 4, "{rep:?}");
    assert!(rep.redundant.is_empty(), "{rep:?}");
    assert!(rep.point_determined[a], "l1.start determined");
    assert!(rep.point_determined[b], "l1.end determined");
    assert!(!rep.point_determined[p1], "free circle center 1 not determined");
    assert!(!rep.point_determined[p2], "free circle center 2 not determined");
}

/// A line from a held point where a held free-form curve ends, as two projections of one corner
/// give, and `Tangent` between them (#44590). The two curves meet there without sharing a point,
/// so the tangency is read at that end: as a touch anywhere along the curve it was a double root,
/// which left one degree of freedom unexplained and a re-added tangent marked redundant.
#[test]
fn tangent_where_a_held_spline_ends_beside_the_line_start() {
    for line_first in [true, false] {
        let mut sk = Sketch::new();
        let pts: Vec<usize> =
            [v(16.0, -72.0), v(9.0, -55.0), v(2.0, -30.0), v(0.0, -12.0), v(0.0, 0.0)].map(|at| sk.add_point(at, None).unwrap()).to_vec();
        let end = pts[4];
        let kind = CurveKind::Spline { pts: pts.clone(), control: true, degree: 3, periodic: false, handles: Vec::new(), nurbs: None };
        let spline = sk.add_curve(kind, Some("s")).unwrap();
        let corner = sk.add_point(v(-3e-13, 5e-13), None).unwrap();
        for p in pts.iter().copied().chain([corner]) {
            sk.points[p].fixed = true;
        }
        let line = sk.add_line(v(-3e-13, 5e-13), v(0.5, 11.9), Some(corner), None, Some("l")).unwrap();
        sk.add_constraint(ConstraintKind::Length { l: line, value: 12.0 }, None).unwrap();
        let (a, b) = if line_first { (line, spline) } else { (spline, line) };
        sk.add_constraint(ConstraintKind::Tangent { a, b }, None).unwrap();

        let rep = solve(&mut sk);
        assert!(rep.ok(), "{rep:?}");
        assert_eq!(rep.dof, 0, "{rep:?}");
        assert!(rep.redundant.is_empty(), "{rep:?}");
        let CurveKind::Line { b: free_end, .. } = sk.curves[line].kind else { panic!("line") };
        // The control polygon ends upwards, so the line runs straight on from the corner.
        let at = sk.points[free_end].pos;
        assert!(at.dist(v(0.0, 12.0)) < 1e-8, "{at:?} from {end}");
    }
}

/// Two splines whose held ends meet at two places, as separate points: the tangency is read at one
/// of them, the same one whichever curve is named first.
#[test]
fn tangent_between_splines_meeting_at_two_held_places_ignores_the_order() {
    let solved = [true, false].map(|first| {
        let mut sk = Sketch::new();
        let mut spline = |at: [Vec2; 4], name: &str| {
            let pts = at.map(|at| sk.add_point(at, None).unwrap()).to_vec();
            let kind = CurveKind::Spline { pts: pts.clone(), control: true, degree: 3, periodic: false, handles: Vec::new(), nurbs: None };
            (sk.add_curve(kind, Some(name)).unwrap(), pts)
        };
        let (s, s_pts) = spline([v(0.0, 0.0), v(3.0, 4.0), v(7.0, 4.0), v(10.0, 0.0)], "s");
        // Runs the other way, so its first end is the second place.
        let (t, t_pts) = spline([v(10.0 + 3e-13, 0.0), v(8.0, 3.0), v(2.0, 2.0), v(-3e-13, 5e-13)], "t");
        let free = s_pts[1];
        for p in s_pts.iter().chain(&t_pts).copied().filter(|p| *p != free) {
            sk.points[p].fixed = true;
        }
        let (a, b) = if first { (s, t) } else { (t, s) };
        sk.add_constraint(ConstraintKind::Tangent { a, b }, None).unwrap();

        let rep = solve(&mut sk);
        assert!(rep.ok(), "{rep:?}");
        assert!(rep.redundant.is_empty(), "{rep:?}");
        (rep.dof, sk.points[free].pos)
    });
    assert_eq!(solved[0].0, 1, "{solved:?}");
    assert_eq!(solved[1].0, 1, "{solved:?}");
    assert!(solved[0].1.dist(solved[1].1) < 1e-9, "{solved:?}");
    // Along the other spline's end direction at the first place.
    assert!((solved[0].1.x - solved[0].1.y).abs() < 1e-8, "{solved:?}");
}

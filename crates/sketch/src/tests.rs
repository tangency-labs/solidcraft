use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::f64::consts::{FRAC_PI_2, PI};

use cad_values::{Plane, Seg2, Vec2, Vec3};

use crate::*;

pub(crate) fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

/// Deterministic pseudo-random numbers for the solver harnesses.
pub(crate) struct Lcg(pub u64);

impl Lcg {
    pub(crate) fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    pub(crate) fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + self.next() * (hi - lo)
    }
    /// ±1, evenly.
    pub(crate) fn sign(&mut self) -> f64 {
        if self.next() < 0.5 { 1.0 } else { -1.0 }
    }
}

thread_local! {
    pub(crate) static ID_SEARCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A linear search of a sketch's points, curves or pattern relations on this thread (a call of
/// `point_index`, `curve_index` or `pattern_relation_ids`).
pub(crate) fn count_id_search() {
    ID_SEARCHES.with(|c| c.set(c.get() + 1));
}

thread_local! {
    static ID_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A search of every id in a sketch (is this id taken?) on this thread.
pub(crate) fn count_id_scan() {
    ID_SCANS.with(|c| c.set(c.get() + 1));
}

/// The searches of every id counted on this thread since the last call.
pub(crate) fn take_id_scans() -> usize {
    ID_SCANS.with(|c| c.replace(0))
}

thread_local! {
    static CHAIN_CANDIDATES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A curve `Sketch::chain` looks at as a neighbour of the curve it reached, on this thread.
pub(crate) fn count_chain_candidate() {
    CHAIN_CANDIDATES.with(|c| c.set(c.get() + 1));
}

thread_local! {
    static CONSTRAINT_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A search of every constraint in a sketch (`same_constraint`) on this thread.
pub(crate) fn count_constraint_scan() {
    CONSTRAINT_SCANS.with(|c| c.set(c.get() + 1));
}

thread_local! {
    static CONSTRAINT_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static ARRAY_COPIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The solver works out how far one constraint is from being met, on this thread.
pub(crate) fn count_constraint_check() {
    CONSTRAINT_CHECKS.with(|c| c.set(c.get() + 1));
}

/// A copy of a sketch's points or curves on this thread.
pub(crate) fn count_array_copy() {
    ARRAY_COPIES.with(|c| c.set(c.get() + 1));
}

/// Run `f` with the constructive seed on or off, without the seed-on/seed-off comparison (for
/// tests that measure the difference).
pub(crate) fn seeded<T>(on: bool, f: impl FnOnce() -> T) -> T {
    use crate::construct::switch;
    switch::without_differential(|| if on { f() } else { switch::without_seed(f) })
}

/// The points that are constants for a plain solve.
pub(crate) fn given(sk: &Sketch) -> Vec<bool> {
    crate::solver::held_points(sk, &Hold::default())
}

/// The constructive seed of a plain solve.
pub(crate) fn seed_of(sk: &Sketch) -> crate::construct::Seed {
    crate::construct::seed(sk, &given(sk), None, true, &crate::solver::points_on_curves(sk), &mut crate::decompose::Budget::full())
}

/// Rough rectangle from four lines sharing corner points.
fn rect(sk: &mut Sketch, p: [Vec2; 4]) -> [usize; 4] {
    let a = sk.add_point(p[0], None).unwrap();
    let b = sk.add_point(p[1], None).unwrap();
    let c = sk.add_point(p[2], None).unwrap();
    let d = sk.add_point(p[3], None).unwrap();
    [
        sk.add_line_pts(a, b, None).unwrap(),
        sk.add_line_pts(b, c, None).unwrap(),
        sk.add_line_pts(c, d, None).unwrap(),
        sk.add_line_pts(d, a, None).unwrap(),
    ]
}

fn line_pts(sk: &Sketch, l: usize) -> (Vec2, Vec2) {
    match sk.curves[l].kind {
        CurveKind::Line { a, b } => (sk.points[a].pos, sk.points[b].pos),
        _ => panic!(),
    }
}

#[test]
fn fully_constrained_rectangle() {
    let mut sk = Sketch::new();
    let l = rect(&mut sk, [v(0.3, -0.2), v(38.0, 1.0), v(41.0, 29.0), v(-1.0, 31.0)]);
    use ConstraintKind::*;
    sk.add_constraint(Horizontal { l: l[0] }, None).unwrap();
    sk.add_constraint(Horizontal { l: l[2] }, None).unwrap();
    sk.add_constraint(Vertical { l: l[1] }, None).unwrap();
    sk.add_constraint(Vertical { l: l[3] }, None).unwrap();
    let (a, _) = match sk.curves[l[0]].kind {
        CurveKind::Line { a, b } => (a, b),
        _ => panic!(),
    };
    sk.add_constraint(Coincident { p: a, q: 0 }, None).unwrap();
    sk.add_constraint(Length { l: l[0], value: 40.0 }, Some("d1".into())).unwrap();
    sk.add_constraint(Length { l: l[1], value: 30.0 }, Some("d2".into())).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof, 0, "{rep:?}");
    assert!(rep.point_determined.iter().all(|d| *d));
    let (p0, p1) = line_pts(&sk, l[0]);
    assert!(p0.dist(v(0.0, 0.0)) < 1e-7, "{p0:?}");
    assert!(p1.dist(v(40.0, 0.0)) < 1e-7, "{p1:?}");
    let (_, p2) = line_pts(&sk, l[1]);
    assert!(p2.dist(v(40.0, 30.0)) < 1e-7, "{p2:?}");
    // Change a dimension and re-solve.
    sk.constraints[5].kind.set_value(55.0);
    assert!(solve(&mut sk).ok());
    let (_, p1) = line_pts(&sk, l[0]);
    assert!(p1.dist(v(55.0, 0.0)) < 1e-7);
}

#[test]
fn zero_distance_matches_coincident() {
    for seed in [false, true] {
        seeded(seed, || {
            for fixed in [false, true] {
                for value in [0.0, 1e-12] {
                    let mut sk = Sketch::new();
                    let p = if fixed { 0 } else { sk.add_point(v(2.0, 3.0), None).unwrap() };
                    let q = sk.add_point(sk.point(p).unwrap(), None).unwrap();
                    let mut equivalent = sk.clone();
                    let id = sk.add_constraint(ConstraintKind::Distance { p, q, value }, None).unwrap();
                    equivalent.add_constraint(ConstraintKind::Coincident { p, q }, None).unwrap();
                    let report = solve(&mut sk);
                    let expected = solve(&mut equivalent);
                    assert!(report.ok() && expected.ok(), "{report:?}, {expected:?}");
                    assert_eq!(report.dof, if fixed { 0 } else { 2 }, "{report:?}");
                    assert_eq!(report.dof, expected.dof);
                    assert_eq!(report.point_determined, expected.point_determined);
                    assert!(!report.redundant.contains(&id), "{report:?}");
                    assert!(determined_by(&sk, 0).is_empty());
                    assert!(sk.point(q).unwrap().dist(equivalent.point(q).unwrap()) < 1e-8);
                    sk.add_constraint(ConstraintKind::Coincident { p, q }, None).unwrap();
                    assert_eq!(solve(&mut sk).redundant.len(), 1);
                    assert_eq!(determined_by(&sk, 1), vec![0]);
                }
            }
        });
    }
}

#[test]
fn zero_distance_to_line_matches_point_on_line() {
    for seed in [false, true] {
        seeded(seed, || {
            for value in [0.0, 1e-12] {
                for start in [v(2.0, 2.0), v(3.0, 1.0)] {
                    let mut sk = Sketch::new();
                    let l = sk.add_line(v(1.0, 1.0), v(4.0, 4.0), None, None, None).unwrap();
                    sk.curves[l].fixed = true;
                    let p = sk.add_point(start, None).unwrap();
                    let mut equivalent = sk.clone();
                    let id = sk.add_constraint(ConstraintKind::PointLineDistance { p, l, value }, None).unwrap();
                    equivalent.add_constraint(ConstraintKind::PointOnCurve { p, c: l }, None).unwrap();
                    let report = solve(&mut sk);
                    let expected = solve(&mut equivalent);
                    assert!(report.ok() && expected.ok(), "{report:?}, {expected:?}");
                    assert_eq!(report.dof, 1, "{report:?}");
                    assert_eq!(report.dof, expected.dof);
                    assert_eq!(report.point_determined, expected.point_determined);
                    assert!(!report.redundant.contains(&id), "{report:?}");
                    assert!(determined_by(&sk, 0).is_empty());
                    assert!(sk.point(p).unwrap().dist(equivalent.point(p).unwrap()) < 1e-8);
                    sk.add_constraint(ConstraintKind::PointOnCurve { p, c: l }, None).unwrap();
                    assert_eq!(solve(&mut sk).redundant.len(), 1);
                    assert_eq!(determined_by(&sk, 1), vec![0]);
                }
            }
        });
    }
}

#[test]
fn zero_distance_edits_preserve_dimension_rank() {
    for seed in [false, true] {
        seeded(seed, || {
            for point_line in [false, true] {
                for direction in [Vec2::X, Vec2::Y, v(1.0, -1.0) / 2.0_f64.sqrt()] {
                    let mut sk = Sketch::new();
                    let p = sk.add_point(direction * 5.0, None).unwrap();
                    let kind = if point_line {
                        let along = direction.perp() * 10.0;
                        let l = sk.add_line(along * -1.0, along, None, None, None).unwrap();
                        sk.curves[l].fixed = true;
                        ConstraintKind::PointLineDistance { p, l, value: 5.0 }
                    } else {
                        ConstraintKind::Distance { p: 0, q: p, value: 5.0 }
                    };
                    let id = sk.add_constraint(kind, None).unwrap();
                    let alignment = if direction == Vec2::X {
                        ConstraintKind::HorizontalPoints { p: 0, q: p }
                    } else if direction == Vec2::Y {
                        ConstraintKind::VerticalPoints { p: 0, q: p }
                    } else {
                        let l = sk.add_line(direction * -10.0, direction * 10.0, None, None, None).unwrap();
                        sk.curves[l].fixed = true;
                        ConstraintKind::PointOnCurve { p, c: l }
                    };
                    sk.add_constraint(alignment, None).unwrap();
                    for value in [5.0, 0.0, 5.0] {
                        let old = sk.driving_values();
                        sk.constraints[0].kind.set_value(value);
                        let report = solve_after_value_edit(&mut sk, &old);
                        assert!(report.ok(), "{point_line}, {direction:?}, {value}: {report:?}");
                        assert_eq!(report.dof, 0, "{point_line}, {direction:?}, {value}: {report:?}");
                        assert!(report.point_determined[p]);
                        assert!(!report.redundant.contains(&id), "{report:?}");
                        assert!(determined_by(&sk, 0).is_empty());
                        assert!(constraint_residual(&sk, 0).unwrap() < 1e-6);
                        assert!((sk.point(p).unwrap().len() - value).abs() < 1e-6);
                    }
                }
            }
        });
    }
}

/// A horizontal or vertical distance edited from 0 to a positive value moves the point off the
/// axis again, on the side the dimension measures towards (`q` past the origin).
#[test]
fn component_distance_edited_from_zero_opens_again() {
    for seed in [false, true] {
        seeded(seed, || {
            for vertical in [false, true] {
                let mut sk = Sketch::new();
                let q = sk.add_point(v(3.0, 4.0), None).unwrap();
                let (edited, other) = if vertical {
                    (ConstraintKind::DistanceY { p: 0, q, value: 4.0 }, ConstraintKind::DistanceX { p: 0, q, value: 3.0 })
                } else {
                    (ConstraintKind::DistanceX { p: 0, q, value: 3.0 }, ConstraintKind::DistanceY { p: 0, q, value: 4.0 })
                };
                let id = sk.add_constraint(edited, None).unwrap();
                sk.add_constraint(other, None).unwrap();
                let last = sk.constraints.len() - 2;
                for value in [0.0, 0.5, 0.0, 3.0] {
                    let old = sk.driving_values();
                    sk.constraints[last].kind.set_value(value);
                    let report = solve_after_value_edit(&mut sk, &old);
                    assert!(report.ok(), "{vertical}, {value}: {report:?}");
                    assert_eq!(report.dof, 0, "{vertical}, {value}: {report:?}");
                    assert!(!report.redundant.contains(&id), "{report:?}");
                    assert!(constraint_residual(&sk, last).unwrap() < 1e-6);
                    let at = sk.point(q).unwrap();
                    assert!(((if vertical { at.y } else { at.x }) - value).abs() < 1e-6, "{vertical}, {value}: {at:?}");
                }
            }
        });
    }
}

/// A length dimension of zero still constrains the sketch: the two ends of the line meet, and
/// the dimension holds them together instead of leaving a degree of freedom behind (#5505).
#[test]
fn zero_length_keeps_the_line_constrained() {
    for seed in [false, true] {
        seeded(seed, || {
            let mut sk = Sketch::new();
            let a = sk.add_point(v(0.0, 0.0), None).unwrap();
            let b = sk.add_point(v(10.0, 0.0), None).unwrap();
            let l = sk.add_line_pts(a, b, None).unwrap();
            sk.add_constraint(ConstraintKind::Fix { p: a }, None).unwrap();
            let id = sk.add_constraint(ConstraintKind::Length { l, value: 0.0 }, None).unwrap();
            let report = solve(&mut sk);
            assert!(report.ok(), "{report:?}");
            assert_eq!(report.dof, 0, "a zero length holds the line's ends together: {report:?}");
            assert!(!report.redundant.contains(&id), "a zero length is not redundant: {report:?}");
            assert!(sk.point(b).unwrap().dist(v(0.0, 0.0)) < 1e-6, "{:?}", sk.point(b));
        });
    }
}

#[test]
fn equal_circles_tangent_to_parallel_lines_keep_their_freedom() {
    for length in [4.0, 40.0, 400.0, 4000.0] {
        let mut sk = Sketch::new();
        let start = sk.add_point(v(0.0, 0.0), None).unwrap();
        let a = sk.add_line(v(0.0, 0.0), v(length, 0.0), Some(start), None, None).unwrap();
        let b = sk.add_line(v(0.0, 10.0), v(length, 10.5), None, None, None).unwrap();
        let c = sk.add_circle(v(length * 0.25, 5.0), 4.8, None, None).unwrap();
        let d = sk.add_circle(v(length * 0.75, 5.3), 4.5, None, None).unwrap();
        sk.add_constraint(ConstraintKind::Fix { p: start }, None).unwrap();
        sk.add_constraint(ConstraintKind::Parallel { a, b }, None).unwrap();
        for circle in [c, d] {
            for line in [a, b] {
                sk.add_constraint(ConstraintKind::Tangent { a: circle, b: line }, None).unwrap();
            }
        }
        let before = solve(&mut sk);
        assert!(before.ok(), "{length} mm: {before:?}");
        assert_eq!(before.dof, 7, "{length} mm before Equal");

        let equal = sk.add_constraint(ConstraintKind::Equal { a: c, b: d }, None).unwrap();
        let after = solve(&mut sk);
        assert!(after.ok(), "{length} mm: {after:?}");
        assert_eq!(after.dof, before.dof, "{length} mm after Equal");
        assert_eq!(after.redundant, vec![equal], "{length} mm");
        assert_eq!(determined_by(&sk, 6), vec![1, 2, 3, 4, 5], "{length} mm");
    }
}

#[test]
fn under_constrained_reports_dof() {
    let mut sk = Sketch::new();
    let l = sk.add_line(v(0.0, 0.0), v(10.0, 1.0), None, None, None).unwrap();
    sk.add_constraint(ConstraintKind::Horizontal { l }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok());
    assert_eq!(rep.dof, 3);
    let (a, b) = line_pts(&sk, l);
    assert!((a.y - b.y).abs() < 1e-9);
    // Minimal movement: the line moved by about half a unit each.
    assert!((a.y - 0.5).abs() < 0.05 && (b.y - 0.5).abs() < 0.05, "{a:?} {b:?}");
}

/// A distance at its longest reads as fixing more than it does. A point on a vertical line is
/// held 10 from the origin, level with it, so the distance runs square to the line. The point
/// can still slide along the line while the line moves in. To first order that slide leaves the
/// distance unchanged, and the line's place looks fixed. A point dimensioned from the line moves
/// with it, so it is not determined. Shown as determined, it moved anyway when another point was
/// dragged, and only then turned free. The count of freedoms is the same either way.
#[test]
fn a_distance_at_its_longest_leaves_what_hangs_off_it_free() {
    use ConstraintKind::*;
    let build = |q_at: Vec2| {
        let mut sk = Sketch::new();
        let r = sk.add_line(v(q_at.x, -5.0), v(q_at.x, 5.0), None, None, None).unwrap();
        let q = sk.add_point(q_at, None).unwrap();
        let h = sk.add_line(v(0.0, 0.0), v(20.0, 0.0), None, None, None).unwrap();
        let t = sk.add_point(v(q_at.x + 4.0, 0.0), None).unwrap();
        let CurveKind::Line { a: h0, .. } = sk.curves[h].kind else { panic!() };
        sk.add_constraint(Coincident { p: h0, q: 0 }, None).unwrap();
        sk.add_constraint(Horizontal { l: h }, None).unwrap();
        sk.add_constraint(Vertical { l: r }, None).unwrap();
        sk.add_constraint(PointOnCurve { p: q, c: r }, None).unwrap();
        sk.add_constraint(Distance { p: 0, q, value: 10.0 }, None).unwrap();
        sk.add_constraint(PointOnCurve { p: t, c: h }, None).unwrap();
        sk.add_constraint(PointLineDistance { p: t, l: r, value: 4.0 }, None).unwrap();
        (sk, t)
    };
    let (mut level, t) = build(v(10.0, 0.0));
    let at_longest = solve(&mut level);
    let (mut slanted, _) = build(v(8.0, 6.0));
    let generic = solve(&mut slanted);
    assert!(at_longest.ok() && generic.ok(), "{at_longest:?} {generic:?}");
    assert_eq!(at_longest.dof, generic.dof, "{at_longest:?} {generic:?}");
    assert!(!generic.point_determined[t], "{generic:?}");
    assert!(!at_longest.point_determined[t], "the point follows the line, which can move in: {at_longest:?}");
}

#[test]
fn conflicting_constraints_fail_and_restore() {
    let mut sk = Sketch::new();
    let l = sk.add_line(v(0.0, 0.0), v(10.0, 0.0), None, None, None).unwrap();
    sk.add_constraint(ConstraintKind::Horizontal { l }, None).unwrap();
    sk.add_constraint(ConstraintKind::Vertical { l }, None).unwrap();
    sk.add_constraint(ConstraintKind::Length { l, value: 10.0 }, None).unwrap();
    let before = sk.clone();
    let rep = solve(&mut sk);
    assert_eq!(rep.status, SolveStatus::Failed);
    assert!(!rep.failing.is_empty());
    assert_eq!(sk.points, before.points);
}

/// A solve under a cancelled token ([`crate::cancel`], the app's Cancel) stops before
/// its first iteration: the sketch fails and keeps its geometry. The same solve uncancelled
/// iterates and solves.
#[test]
fn cancelled_solve_stops_and_restores() {
    let build = || {
        let mut sk = Sketch::new();
        let l = rect(&mut sk, [v(0.3, -0.2), v(38.0, 1.0), v(41.0, 29.0), v(-1.0, 31.0)]);
        use ConstraintKind::*;
        sk.add_constraint(Horizontal { l: l[0] }, None).unwrap();
        sk.add_constraint(Horizontal { l: l[2] }, None).unwrap();
        sk.add_constraint(Vertical { l: l[1] }, None).unwrap();
        sk.add_constraint(Vertical { l: l[3] }, None).unwrap();
        sk.add_constraint(Length { l: l[0], value: 40.0 }, None).unwrap();
        sk.add_constraint(Length { l: l[1], value: 30.0 }, None).unwrap();
        sk
    };
    let token = crate::cancel::CancelToken::new();
    token.cancel();
    let mut sk = build();
    let before = sk.points.clone();
    let rep = seeded(false, || crate::cancel::within(&token, || solve(&mut sk)));
    assert_eq!(rep.status, SolveStatus::Failed, "{rep:?}");
    assert_eq!(rep.iterations, 0, "{rep:?}");
    assert_eq!(sk.points, before);
    let mut sk = build();
    let rep = seeded(false, || solve(&mut sk));
    assert!(rep.ok() && rep.iterations > 0, "{rep:?}");
}

/// Cancel stops a solve part way: a long chain whose last link conflicts keeps LM iterating
/// over every link; cancelled at a fixed point of its work (the token's 2,000th check, inside
/// its first iterations), it stops there, with fewer iterations than it does uncancelled,
/// failed, and its geometry as it was.
#[test]
fn cancel_stops_a_solve_part_way() {
    let mut sk = Sketch::new();
    let mut prev = 0usize;
    let mut last = 0;
    for i in 0..400 {
        let p = sk.add_point(v((i + 1) as f64 * 10.0 + 0.3, if i % 2 == 0 { 0.4 } else { -0.2 }), None).unwrap();
        last = sk.add_line_pts(prev, p, None).unwrap();
        sk.add_constraint(ConstraintKind::Horizontal { l: last }, None).unwrap();
        sk.add_constraint(ConstraintKind::Length { l: last, value: 10.0 }, None).unwrap();
        prev = p;
    }
    sk.add_constraint(ConstraintKind::Vertical { l: last }, None).unwrap();
    let free = seeded(false, || solve(&mut sk.clone()));
    assert!(free.iterations > 2, "{free:?}");
    let before = sk.points.clone();
    let token = crate::cancel::CancelToken::after_polls(2_000);
    let rep = seeded(false, || crate::cancel::within(&token, || solve(&mut sk)));
    assert_eq!(rep.status, SolveStatus::Failed, "{rep:?}");
    assert!(rep.iterations < free.iterations, "{} iterations cancelled, {} not", rep.iterations, free.iterations);
    assert_eq!(sk.points, before);
}

#[test]
fn circles_tangent_equal_concentric() {
    let mut sk = Sketch::new();
    let c1 = sk.add_circle(v(0.0, 0.0), 5.0, Some(0), None).unwrap();
    let c2 = sk.add_circle(v(12.0, 1.0), 3.0, None, None).unwrap();
    use ConstraintKind::*;
    sk.add_constraint(Radius { c: c1, value: 10.0 }, None).unwrap();
    sk.add_constraint(Equal { a: c1, b: c2 }, None).unwrap();
    sk.add_constraint(Tangent { a: c1, b: c2 }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert!((sk.radius(c2).unwrap() - 10.0).abs() < 1e-7);
    assert!((sk.center(c2).unwrap().len() - 20.0).abs() < 1e-7);
    let c3 = sk.add_circle(v(3.0, 3.0), 2.0, None, None).unwrap();
    sk.add_constraint(Concentric { a: c3, b: c2 }, None).unwrap();
    assert!(solve(&mut sk).ok());
    assert!(sk.center(c3).unwrap().dist(sk.center(c2).unwrap()) < 1e-7);
}

#[test]
fn equal_to_an_arc_opens_a_collapsed_line() {
    for length in [0.0, 0.001] {
        let mut sk = Sketch::new();
        let a = sk.add_line(v(0.0, 10.0), v(length, 10.0), None, None, None).unwrap();
        let b = sk.add_arc(Vec2::ZERO, v(5.0, 0.0), v(-5.0, 0.0), [Some(0), None, None], None).unwrap();
        sk.curves[b].fixed = true;
        sk.add_constraint(ConstraintKind::EqualLineArc { a, b }, None).unwrap();
        let report = solve(&mut sk);
        assert!(report.ok(), "{report:?}");
        let (p, q) = sk.curves[a].kind.ends().unwrap();
        assert!((sk.points[p].pos.dist(sk.points[q].pos) - 5.0 * PI).abs() < 1e-6);
        if length > 0.0 {
            assert!((sk.points[p].pos.y - sk.points[q].pos.y).abs() < 1e-6);
        }
    }
}

/// #37699: the free end starts within a derivative step of the start, on either side.
/// With radius 5 the line calls for a quarter turn or three quarters of a turn.
#[test]
fn equal_line_arc_solves_on_both_sides_of_a_full_turn() {
    for (dy, sweep, y) in [(1e-8, FRAC_PI_2, 5.0), (-1e-8, 3.0 * FRAC_PI_2, -5.0)] {
        let mut sk = Sketch::new();
        let a = sk.add_line(v(0.0, 10.0), v(5.0 * sweep, 10.0), None, None, None).unwrap();
        sk.curves[a].fixed = true;
        let b = sk.add_arc(Vec2::ZERO, v(5.0, 0.0), v(5.0, dy), [Some(0), None, None], None).unwrap();
        let (start, end) = sk.curves[b].kind.ends().unwrap();
        sk.points[start].fixed = true;
        sk.add_constraint(ConstraintKind::EqualLineArc { a, b }, None).unwrap();
        let report = solve(&mut sk);
        assert!(report.ok() && report.dof == 0, "{report:?}");
        assert!(sk.points[end].pos.dist(v(0.0, y)) < 1e-6, "{:?}", sk.points[end].pos);
    }
}

/// The major and minor half-axes of ellipse `e`.
fn ellipse_axes(sk: &Sketch, e: usize) -> (f64, f64) {
    let CurveKind::Ellipse { c, m, r } = sk.curves[e].kind else { panic!("not an ellipse") };
    (sk.points[c].pos.dist(sk.points[m].pos), r)
}

/// #24228: Equal on two ellipses gives them one size, both half-axes, and takes two degrees of
/// freedom. Before, it was accepted and did nothing: it read both minor radii as 0.
#[test]
fn equal_ellipses_take_one_size() {
    use ConstraintKind::*;
    let mut sk = Sketch::new();
    let (c1, m1) = (sk.add_point(v(0.0, 0.0), None).unwrap(), sk.add_point(v(30.0, 0.0), None).unwrap());
    let e1 = sk.add_curve(CurveKind::Ellipse { c: c1, m: m1, r: 15.0 }, None).unwrap();
    let (c2, m2) = (sk.add_point(v(60.0, 0.0), None).unwrap(), sk.add_point(v(80.0, 5.0), None).unwrap());
    let e2 = sk.add_curve(CurveKind::Ellipse { c: c2, m: m2, r: 8.0 }, None).unwrap();
    sk.add_constraint(Radius { c: e1, value: 12.0 }, None).unwrap();
    let free = solve(&mut sk).dof;
    sk.add_constraint(Equal { a: e1, b: e2 }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof + 2, free, "the major and the minor half-axis");
    let ((major1, minor1), (major2, minor2)) = (ellipse_axes(&sk, e1), ellipse_axes(&sk, e2));
    assert!((minor1 - 12.0).abs() < 1e-7 && (minor2 - 12.0).abs() < 1e-7, "minor {minor1} {minor2}");
    assert!((major1 - major2).abs() < 1e-7, "major {major1} {major2}");
}

/// #24228: an Equal between two splines, as designs saved before could hold it, still solves and
/// changes nothing. The Equal command refuses such a pair now; the sketch keeps what was saved.
#[test]
fn a_saved_equal_between_two_splines_still_solves_and_changes_nothing() {
    let mut sk = Sketch::new();
    let mut spline = |y: f64| {
        let pts = [v(0.0, y), v(10.0, y + 5.0), v(20.0, y)].map(|p| sk.add_point(p, None).unwrap()).to_vec();
        sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap()
    };
    let (s1, s2) = (spline(0.0), spline(30.0));
    let before: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
    sk.add_constraint(ConstraintKind::Equal { a: s1, b: s2 }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    let after: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
    assert!(before.iter().zip(&after).all(|(a, b)| a.dist(*b) < 1e-9), "nothing moves");
}

/// The least and greatest of `gap` over many points along a free-form curve, read from its own
/// definition (not the solver's polyline).
fn freeform_gap_range(sk: &Sketch, c: usize, gap: impl Fn(Vec2) -> f64) -> (f64, f64) {
    let p = |i: usize| sk.points[i].pos;
    let n = 20_000;
    let at: Box<dyn Fn(f64) -> Vec2> = match sk.curves[c].kind {
        CurveKind::Ellipse { c, m, r } => Box::new(move |t| crate::curves::ellipse_point(p(c), p(m), r, t * 2.0 * PI)),
        CurveKind::Conic { a, b, apex, rho } => Box::new(move |t| crate::curves::conic_point(p(a), p(apex), p(b), rho, t)),
        _ => panic!("not an ellipse or a conic"),
    };
    (0..=n).map(|i| gap(at(i as f64 / n as f64))).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), g| (lo.min(g), hi.max(g)))
}

/// Touching means the gap reaches zero on one side only: `(least, greatest)` crossing zero is a
/// crossing.
fn assert_touches(what: &str, (lo, hi): (f64, f64)) {
    let near = if lo.abs() < hi.abs() { lo } else { hi };
    assert!(near.abs() < 1e-3 && (lo > -1e-3 || hi < 1e-3), "{what}: the gap runs from {lo} to {hi}");
}

/// A tangent to an ellipse or a conic keeps the curves touching, also once the geometry moves:
/// a crossing has a zero gap as well, and was taken for a touch (#11535).
#[test]
fn a_tangent_to_an_ellipse_or_a_conic_touches_and_never_crosses() {
    use ConstraintKind::*;
    let side = |a: Vec2, b: Vec2| move |q: Vec2| (b - a).cross(q - a) / a.dist(b);
    // A line on an ellipse (a 30, b 15), then the line's end dragged to (38, 6).
    let mut sk = Sketch::new();
    let (ec, em) = (sk.add_point(v(0.0, 0.0), None).unwrap(), sk.add_point(v(30.0, 0.0), None).unwrap());
    let e = sk.add_curve(CurveKind::Ellipse { c: ec, m: em, r: 15.0 }, None).unwrap();
    let l = sk.add_line(v(-20.0, 25.0), v(40.0, 20.0), None, None, None).unwrap();
    sk.add_constraint(Tangent { a: l, b: e }, None).unwrap();
    assert!(solve(&mut sk).ok());
    let (a, b) = line_pts(&sk, l);
    assert_touches("the line", freeform_gap_range(&sk, e, side(a, b)));
    let CurveKind::Line { b: end, .. } = sk.curves[l].kind else { panic!("a line") };
    sk.points[end].pos = v(38.0, 6.0);
    let hold = Hold { points: vec![ec, em, end], radii: vec![e] };
    assert!(solve_holding(&mut sk, &hold).ok());
    let (a, b) = line_pts(&sk, l);
    assert_touches("the line dragged", freeform_gap_range(&sk, e, side(a, b)));

    // A circle of radius 10 on the same ellipse, then the major axis's end dragged from 30 to 36.
    let mut sk = Sketch::new();
    let (ec, em) = (sk.add_point(v(0.0, 0.0), None).unwrap(), sk.add_point(v(30.0, 0.0), None).unwrap());
    let e = sk.add_curve(CurveKind::Ellipse { c: ec, m: em, r: 15.0 }, None).unwrap();
    let c = sk.add_circle(v(45.0, 12.0), 10.0, None, None).unwrap();
    sk.add_constraint(Radius { c, value: 10.0 }, None).unwrap();
    sk.add_constraint(Tangent { a: e, b: c }, None).unwrap();
    assert!(solve(&mut sk).ok());
    let round = |sk: &Sketch| {
        let (cc, r) = (sk.center(c).unwrap(), sk.radius(c).unwrap());
        move |q: Vec2| q.dist(cc) - r
    };
    assert_touches("the circle", freeform_gap_range(&sk, e, round(&sk)));
    sk.points[em].pos = v(36.0, 0.0);
    assert!(solve_holding(&mut sk, &Hold { points: vec![ec, em], radii: vec![e] }).ok());
    assert_touches("the circle on the longer ellipse", freeform_gap_range(&sk, e, round(&sk)));

    // A line on a conic arch, then the line's end dragged down to (45, 2).
    let mut sk = Sketch::new();
    let [ca, cb, apex] = [v(0.0, 0.0), v(40.0, 0.0), v(20.0, 20.0)].map(|p| sk.add_point(p, None).unwrap());
    let k = sk.add_curve(CurveKind::Conic { a: ca, b: cb, apex, rho: 0.5 }, None).unwrap();
    let l = sk.add_line(v(-10.0, 15.0), v(50.0, 12.0), None, None, None).unwrap();
    sk.add_constraint(Tangent { a: l, b: k }, None).unwrap();
    assert!(solve(&mut sk).ok());
    let (a, b) = line_pts(&sk, l);
    assert_touches("the line on the conic", freeform_gap_range(&sk, k, side(a, b)));
    let CurveKind::Line { b: end, .. } = sk.curves[l].kind else { panic!("a line") };
    sk.points[end].pos = v(45.0, 2.0);
    assert!(solve_holding(&mut sk, &Hold { points: vec![ca, cb, apex, end], radii: vec![] }).ok());
    let (a, b) = line_pts(&sk, l);
    assert_touches("the line on the conic dragged", freeform_gap_range(&sk, k, side(a, b)));

    // A line that crosses the arch from end to end (x = 20 through the apex's span): the gap is
    // monotone and ~0 at the crossing, which is not a touch.
    let mut sk = Sketch::new();
    let [ca, cb, apex] = [v(0.0, 0.0), v(40.0, 0.0), v(20.0, 20.0)].map(|p| sk.add_point(p, None).unwrap());
    let k = sk.add_curve(CurveKind::Conic { a: ca, b: cb, apex, rho: 0.5 }, None).unwrap();
    let l = sk.add_line(v(20.0, -10.0), v(20.0, 40.0), None, None, None).unwrap();
    sk.add_constraint(Tangent { a: l, b: k }, None).unwrap();
    // The solver may report it cannot do it, but it must never call the crossing a touch.
    if solve(&mut sk).ok() {
        let (a, b) = line_pts(&sk, l);
        assert_touches("the line across the conic", freeform_gap_range(&sk, k, side(a, b)));
    }
}

/// How far open curve `c`, read from its exact pieces, is from touching the other curve: the least
/// `gap` where the gap turns along the curve, or at an end where the two directions agree.
/// `across(q, u)` is the sine between the curve's direction `u` at `q` and the other curve's.
fn touch_miss(sk: &Sketch, c: usize, gap: impl Fn(Vec2) -> f64, across: impl Fn(Vec2, Vec2) -> f64) -> f64 {
    let n = 20_000;
    let segs = sk.exact_segs(c).unwrap();
    let at: Vec<(Vec2, Vec2)> = segs
        .iter()
        .flat_map(|seg| (0..=n).map(move |i| i as f64 / n as f64).map(move |t| (seg.point_at(t), seg.derivative(t).normalized().unwrap())))
        .collect();
    let turns = at.windows(2).filter(|w| across(w[0].0, w[0].1) * across(w[1].0, w[1].1) <= 0.0).map(|w| gap(w[0].0).abs());
    let ends = [at[0], at[at.len() - 1]].into_iter().filter(|(q, u)| across(*q, *u).abs() < 1e-3).map(|(q, _)| gap(q).abs());
    turns.chain(ends).fold(f64::INFINITY, f64::min)
}

/// A control-point spline over `at`, held where it is.
fn held_control_spline(sk: &mut Sketch, at: &[Vec2]) -> usize {
    let pts = at.iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
    for p in &mut sk.points {
        p.fixed = true;
    }
    sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap()
}

/// A circle tangent to an open spline touches it, however small it is beside the spline's samples:
/// one of radius 3 mm ended up 0.5 mm inside the spline (#39671).
#[test]
fn a_circle_tangent_to_a_spline_touches_it_at_any_size() {
    let mut wrong = Vec::new();
    for r in [1.0, 3.0, 6.0, 10.0, 20.0] {
        for at in [v(-30.0, 20.0), v(100.0, 30.0), v(-10.0, 40.0), v(40.0, 60.0)] {
            let mut sk = Sketch::new();
            let s = held_control_spline(&mut sk, &[v(0.0, 0.0), v(20.0, 40.0), v(60.0, 40.0), v(80.0, 0.0)]);
            let c = sk.add_circle(at, r, None, None).unwrap();
            sk.add_constraint(ConstraintKind::Radius { c, value: r }, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: c, b: s }, None).unwrap();
            let rep = solve(&mut sk);
            let center = sk.center(c).unwrap();
            let miss = touch_miss(&sk, s, |q| q.dist(center) - r, |q, u| (q - center).normalized().unwrap_or(Vec2::X).dot(u));
            if !rep.ok() || miss > 1e-3 {
                wrong.push(format!("radius {r} from {at:?}: solved {}, {miss:.4} mm from touching, centre {center:?}", rep.ok()));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The same beside every kind of free-form curve, a weighted cubic spline among them, by its exact
/// piece and as an older design draws it (in chords, so without one), and within the last of the
/// solver's steps before a spline's end; the tangent takes one freedom each time (#39671).
#[test]
fn a_small_circle_touches_every_kind_of_freeform_curve() {
    let arch = [v(0.0, 0.0), v(20.0, 40.0), v(60.0, 40.0), v(80.0, 0.0)];
    let weights = [1.0, 2.0, 1.0, 1.0];
    for (kind, at) in [
        ("control spline", v(12.0, 26.0)),
        ("near the end", v(81.5, 2.2)),
        ("fit spline", v(12.0, 26.0)),
        ("weighted spline", v(12.0, 30.0)),
        ("weighted spline in chords", v(12.0, 30.0)),
        ("closed control spline", v(12.0, 26.0)),
        ("conic", v(12.0, 26.0)),
        ("ellipse", v(12.0, 26.0)),
    ] {
        let mut sk = Sketch::new();
        let pts: Vec<usize> = arch.iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
        let weighted = kind.starts_with("weighted spline");
        let curve = match kind {
            "conic" => CurveKind::Conic { a: pts[0], apex: pts[1], b: pts[3], rho: 0.5 },
            "ellipse" => CurveKind::Ellipse { c: pts[0], m: pts[3], r: 15.0 },
            _ => CurveKind::Spline {
                pts: pts.clone(),
                control: kind != "fit spline",
                degree: 3,
                periodic: kind == "closed control spline",
                nurbs: weighted.then(|| Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], weights: weights.to_vec() }),
                handles: Vec::new(),
            },
        };
        let s = sk.add_curve(curve, None).unwrap();
        for p in &mut sk.points {
            p.fixed = true;
        }
        sk.curves[s].fixed = true;
        sk.curves[s].chords = kind.ends_with("in chords");
        assert_eq!(sk.exact_segs(s).is_none(), kind.ends_with("in chords"), "{kind}");
        let c = sk.add_circle(at, 2.0, None, None).unwrap();
        sk.add_constraint(ConstraintKind::Radius { c, value: 2.0 }, None).unwrap();
        let free = solve(&mut sk).dof;
        sk.add_constraint(ConstraintKind::Tangent { a: c, b: s }, None).unwrap();
        let rep = solve(&mut sk);
        assert!(rep.ok(), "{kind}: {rep:?}");
        assert_eq!(rep.dof + 1, free, "{kind}: the tangent takes one freedom");
        let center = sk.center(c).unwrap();
        let miss = if weighted {
            (rational_bezier_tangent_nearest(arch, weights, center).1 - 2.0).abs()
        } else {
            touch_miss(&sk, s, |q| q.dist(center) - 2.0, |q, u| (q - center).normalized().unwrap_or(Vec2::X).dot(u))
        };
        assert!(miss < 1e-5, "{kind}: {miss} mm from touching, centre {center:?}");
    }
}

/// The unit tangent of free-form curve `c` where its exact pieces pass nearest `q`, and the gap
/// to it.
fn tangent_nearest(sk: &Sketch, c: usize, q: Vec2) -> (Vec2, f64) {
    let mut best = (Vec2::X, f64::INFINITY);
    for seg in sk.exact_segs(c).unwrap() {
        let t = seg.closest_param(q);
        let gap = q.dist(seg.point_at(t));
        if gap < best.1 {
            best = (seg.derivative(t).normalized().unwrap(), gap);
        }
    }
    best
}

/// The unit tangent of the rational cubic Bézier `ctrl` (weights `w`) where it passes nearest `q`,
/// and the gap to it: sampled from its definition, the tangent by a central difference.
fn rational_bezier_tangent_nearest(ctrl: [Vec2; 4], w: [f64; 4], q: Vec2) -> (Vec2, f64) {
    let at = |t: f64| {
        let u = 1.0 - t;
        let b = [u * u * u, 3.0 * t * u * u, 3.0 * t * t * u, t * t * t];
        let den: f64 = (0..4).map(|i| b[i] * w[i]).sum();
        (0..4).fold(Vec2::ZERO, |sum, i| sum + ctrl[i] * (b[i] * w[i] / den))
    };
    let gap = |t: f64| q.dist(at(t));
    let n = 10_000;
    let i = (0..=n).min_by(|i, j| gap(*i as f64 / n as f64).total_cmp(&gap(*j as f64 / n as f64))).unwrap();
    // Narrow the nearest sample down by thirds.
    let (mut lo, mut hi) = ((i as f64 - 1.0) / n as f64, (i as f64 + 1.0) / n as f64);
    for _ in 0..100 {
        let (m1, m2) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
        if gap(m1) < gap(m2) { hi = m2 } else { lo = m1 }
    }
    let t = 0.5 * (lo + hi);
    ((at(t + 1e-6) - at(t - 1e-6)).normalized().unwrap(), gap(t))
}

/// A fixed spline (fit, control, closed control or weighted), conic or ellipse, a line whose end is
/// held on it partway along, as the end-tangent command leaves them: a Tangent then turns the line
/// along the curve at that end. An open spline was read at its first point instead, a closed
/// control spline and a conic not at all, and an ellipse along a chord of its display polyline
/// (0.9° off here), so the line stayed across the curve and the solve said it was tangent.
#[test]
fn a_line_end_held_on_a_spline_conic_or_ellipse_is_tangent_there() {
    use ConstraintKind::*;
    for kind in ["fit spline", "control spline", "closed control spline", "weighted spline", "conic", "ellipse"] {
        let mut sk = Sketch::new();
        let points = |sk: &mut Sketch, at: &[Vec2]| at.iter().map(|p| sk.add_point(*p, None).unwrap()).collect::<Vec<_>>();
        let c = match kind {
            "conic" => {
                let [a, apex, b] = points(&mut sk, &[v(0.0, 0.0), v(10.0, 20.0), v(20.0, 0.0)])[..] else { panic!("three points") };
                sk.add_curve(CurveKind::Conic { a, b, apex, rho: 0.5 }, None).unwrap()
            }
            "ellipse" => {
                let [c, m] = points(&mut sk, &[v(10.0, 0.0), v(22.0, 0.0)])[..] else { panic!("two points") };
                sk.add_curve(CurveKind::Ellipse { c, m, r: 10.0 }, None).unwrap()
            }
            _ => {
                let (control, periodic) = (kind != "fit spline", kind == "closed control spline");
                let at: &[Vec2] = match kind {
                    "fit spline" => &[v(0.0, 0.0), v(10.0, 10.0), v(20.0, 0.0)],
                    "control spline" | "weighted spline" => &[v(0.0, 0.0), v(5.0, 15.0), v(15.0, 15.0), v(20.0, 0.0)],
                    _ => &[v(0.0, 0.0), v(5.0, 15.0), v(15.0, 15.0), v(20.0, 0.0), v(10.0, -8.0)],
                };
                let pts = points(&mut sk, at);
                // Unequal weights on a cubic: a rational curve with no exact Bézier or conic pieces.
                let nurbs = (kind == "weighted spline")
                    .then(|| Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], weights: vec![1.0, 2.0, 1.0, 1.0] });
                sk.add_curve(CurveKind::Spline { pts, control, degree: 3, periodic, nurbs, handles: Vec::new() }, None).unwrap()
            }
        };
        for p in &mut sk.points {
            p.fixed = true;
        }
        let l = sk.add_line(v(-5.0, 25.0), v(8.0, 9.5), None, None, None).unwrap();
        let (_, end) = sk.curves[l].kind.ends().unwrap();
        sk.add_constraint(PointOnCurve { p: end, c }, None).unwrap();
        let on = solve(&mut sk);
        assert!(on.ok(), "{kind}: {on:?}");
        sk.add_constraint(Tangent { a: l, b: c }, None).unwrap();
        let rep = solve(&mut sk);
        assert!(rep.ok(), "{kind}: {rep:?}");
        assert_eq!(rep.dof + 1, on.dof, "{kind}: the tangent takes one freedom");
        let (a, b) = line_pts(&sk, l);
        let (along, gap) = if kind == "weighted spline" {
            let CurveKind::Spline { ref pts, .. } = sk.curves[c].kind else { panic!("a spline") };
            let ctrl = [0, 1, 2, 3].map(|i| sk.points[pts[i]].pos);
            rational_bezier_tangent_nearest(ctrl, [1.0, 2.0, 1.0, 1.0], b)
        } else {
            tangent_nearest(&sk, c, b)
        };
        let sine = (b - a).normalized().unwrap().cross(along);
        assert!(gap < 1e-6, "{kind}: the end is {gap} off the curve");
        assert!(sine.abs() < 1e-6, "{kind}: the line crosses the curve at its end (sine {sine})");
    }
}

/// Two fit splines whose ends are joined by Coincident (not one shared point), the second drawn
/// from its far end: a Tangent lines them up at the joint. It compared the first spline's end
/// with the second's start, a whole spline away.
#[test]
fn splines_joined_by_coincident_ends_are_tangent_at_the_joint() {
    use ConstraintKind::*;
    for reversed in [false, true] {
        let mut sk = Sketch::new();
        let spline = |sk: &mut Sketch, at: &[Vec2]| {
            let pts: Vec<usize> = at.iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
            let ends = (pts[0], pts[pts.len() - 1]);
            (
                sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap(),
                ends,
            )
        };
        let (a, (_, a_end)) = spline(&mut sk, &[v(0.0, 0.0), v(10.0, 8.0), v(20.0, 0.0)]);
        for p in &mut sk.points {
            p.fixed = true;
        }
        let mut second = vec![v(20.5, 0.5), v(30.0, 10.0), v(40.0, -5.0)];
        if reversed {
            second.reverse();
        }
        let (b, (b_start, b_end)) = spline(&mut sk, &second);
        sk.add_constraint(Coincident { p: a_end, q: if reversed { b_end } else { b_start } }, None).unwrap();
        sk.add_constraint(Tangent { a, b }, None).unwrap();
        let rep = solve(&mut sk);
        assert!(rep.ok(), "reversed {reversed}: {rep:?}");
        let joint = sk.points[a_end].pos;
        let sine = tangent_nearest(&sk, a, joint).0.cross(tangent_nearest(&sk, b, joint).0);
        assert!(sine.abs() < 1e-6, "reversed {reversed}: the splines meet at an angle (sine {sine})");
    }
}

#[test]
fn line_tangent_to_circle_and_angles() {
    let mut sk = Sketch::new();
    let c = sk.add_circle(v(0.0, 0.0), 10.0, Some(0), None).unwrap();
    use ConstraintKind::*;
    sk.add_constraint(Radius { c, value: 10.0 }, None).unwrap();
    let l = sk.add_line(v(-20.0, 12.0), v(20.0, 11.0), None, None, None).unwrap();
    sk.add_constraint(Tangent { a: l, b: c }, None).unwrap();
    sk.add_constraint(Horizontal { l }, None).unwrap();
    assert!(solve(&mut sk).ok());
    let (a, _) = line_pts(&sk, l);
    assert!((a.y.abs() - 10.0).abs() < 1e-7, "{a:?}");
    let m = sk.add_line(v(0.0, 0.0), v(10.0, 3.0), Some(0), None, None).unwrap();
    sk.add_constraint(Angle { a: l, b: m, value: PI / 6.0, flip: false }, None).unwrap();
    sk.add_constraint(Length { l: m, value: 8.0 }, None).unwrap();
    assert!(solve(&mut sk).ok());
    let (p, q) = line_pts(&sk, m);
    let (la, lb) = line_pts(&sk, l);
    assert!(((q - p).angle() - (lb - la).angle() - PI / 6.0).abs() < 1e-7, "{la:?} {lb:?} {p:?} {q:?}");
    let n2 = sk.add_line(v(1.0, 1.0), v(2.0, 5.0), None, None, None).unwrap();
    sk.add_constraint(Perpendicular { a: m, b: n2 }, None).unwrap();
    sk.add_constraint(Parallel { a: n2, b: n2 }, None).unwrap();
    assert!(solve(&mut sk).ok());
    let (p2, q2) = line_pts(&sk, n2);
    assert!(((q2 - p2).angle() - (PI / 6.0 + FRAC_PI_2)).abs() < 1e-6 || ((q2 - p2).angle() - (PI / 6.0 - FRAC_PI_2)).abs() < 1e-6);
}

/// Line `a` along x from the origin and line `b` from it at `at` degrees, every point fixed, with
/// an angle between them. `inwards` draws `b` towards the corner, so the angle takes its flip.
fn fixed_corner(at: f64, value: f64, driven: bool, inwards: bool) -> Sketch {
    let mut sk = Sketch::new();
    let corner = 0;
    let (x, end) = (sk.add_point(v(10.0, 0.0), None).unwrap(), sk.add_point(v(7.0, 0.0), None).unwrap());
    let a = sk.add_line_pts(corner, x, None).unwrap();
    let b = if inwards { sk.add_line_pts(end, corner, None) } else { sk.add_line_pts(corner, end, None) }.unwrap();
    sk.points.iter_mut().for_each(|p| p.fixed = true);
    sk.add_constraint(ConstraintKind::Angle { a, b, value: value.to_radians(), flip: inwards }, None).unwrap();
    sk.constraints[0].driven = driven;
    turn_corner(&mut sk, at);
    sk
}

/// Points line `b` of a [`fixed_corner`] at `at` degrees and solves.
fn turn_corner(sk: &mut Sketch, at: f64) {
    sk.points.last_mut().unwrap().pos = Vec2::from_angle(at.to_radians()) * 7.0;
    let report = solve(sk);
    assert!(report.ok(), "at {at}: {report:?}");
}

/// What the corner's angle is stored with, measures and is drawn over, in degrees: all the same.
fn corner_reads(sk: &Sketch) -> f64 {
    let k = &sk.constraints[0].kind;
    let Some(DimFrame::Angular { sweep, .. }) = dim_frame(sk, k) else { panic!("no arc for {k:?}") };
    let stored = k.value().unwrap();
    let apart = (stored - measure_dimension(sk, k).unwrap()).abs().max((stored - sweep).abs());
    assert!(apart < 1e-9, "stored {stored}, arc {sweep}: {k:?}");
    stored.to_degrees()
}

/// #39568: a driven angle that reads the angle between its lines goes on doing so when they pass
/// each other, either way, in line with each other and opposite: never 360° less it.
#[test]
fn a_driven_angle_reads_the_angle_between_its_lines_after_they_pass_each_other() {
    for inwards in [false, true] {
        let mut sk = fixed_corner(33.7, 33.7, true, inwards);
        for (at, want) in [
            (33.7, 33.7),
            (-33.7, 33.7),
            (33.7, 33.7),
            (0.0, 0.0),
            (-20.0, 20.0),
            (-100.0, 100.0),
            (100.0, 100.0),
            (170.0, 170.0),
            (190.0, 170.0),
            (180.0, 180.0),
            (170.0, 170.0),
        ] {
            turn_corner(&mut sk, at);
            assert!((corner_reads(&sk) - want).abs() < 1e-9, "inwards {inwards}, at {at}: {}", corner_reads(&sk));
            // A second solve of the same lines changes nothing, also where rounding could.
            let settled = sk.constraints.clone();
            assert!(solve(&mut sk).ok());
            assert_eq!(sk.constraints, settled, "inwards {inwards}, at {at}");
        }
        // Made driving after they passed, it holds the lines where they are.
        turn_corner(&mut sk, -33.7);
        sk.constraints[0].driven = false;
        assert!(solve(&mut sk).ok());
        assert!((corner_reads(&sk) - 33.7).abs() < 1e-9);
    }
}

/// #39568: an angle above 180° is only ever asked for. Typed, it keeps its lines and its value,
/// and made driven it goes on reading the outside of the corner while that is above 180°. Once an
/// edit brings it to 180° or less it is a driven angle like any other.
#[test]
fn an_angle_above_half_a_turn_stays_when_it_drives_and_when_it_is_made_driven() {
    for inwards in [false, true] {
        let mut sk = fixed_corner(270.0, 270.0, false, inwards);
        let typed = sk.constraints.clone();
        assert!((corner_reads(&sk) - 270.0).abs() < 1e-9);
        assert_eq!(typed[0].kind, ConstraintKind::Angle { a: 0, b: 1, value: 270f64.to_radians(), flip: inwards }, "it stays as typed");
        sk.constraints[0].driven = true;
        for at in [270.0, 200.0, 326.3] {
            turn_corner(&mut sk, at);
            assert!((corner_reads(&sk) - at).abs() < 1e-9, "inwards {inwards}, at {at}: {}", corner_reads(&sk));
        }
        assert_eq!(sk.constraints[0].kind.indices(), typed[0].kind.indices(), "its lines keep their order");
        for (at, want) in [(170.0, 170.0), (200.0, 160.0)] {
            turn_corner(&mut sk, at);
            assert!((corner_reads(&sk) - want).abs() < 1e-9, "inwards {inwards}, at {at}: {}", corner_reads(&sk));
        }
    }
}

#[test]
fn midpoint_symmetry_point_on_curve_arc() {
    let mut sk = Sketch::new();
    use ConstraintKind::*;
    let l = sk.add_line(v(-5.0, 0.0), v(5.0, 0.0), None, None, None).unwrap();
    let p = sk.add_point(v(1.0, 1.0), None).unwrap();
    sk.add_constraint(Midpoint { p, l }, None).unwrap();
    let a = sk.add_arc(v(0.0, 0.0), v(4.0, 0.0), v(0.0, 4.0), [None, None, None], None).unwrap();
    sk.add_constraint(Radius { c: a, value: 6.0 }, None).unwrap();
    let q = sk.add_point(v(3.0, 3.0), None).unwrap();
    sk.add_constraint(PointOnCurve { p: q, c: a }, None).unwrap();
    let s1 = sk.add_point(v(-2.0, 1.0), None).unwrap();
    let s2 = sk.add_point(v(3.0, -1.5), None).unwrap();
    let axis = sk.add_line(v(0.0, -10.0), v(0.0, 10.0), None, None, None).unwrap();
    sk.add_constraint(Vertical { l: axis }, None).unwrap();
    sk.add_constraint(Symmetric { p: s1, q: s2, l: axis }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    let (la, lb) = line_pts(&sk, l);
    assert!(sk.points[p].pos.dist((la + lb) * 0.5) < 1e-7);
    assert!((sk.radius(a).unwrap() - 6.0).abs() < 1e-7);
    let c = sk.center(a).unwrap();
    assert!((sk.points[q].pos.dist(c) - 6.0).abs() < 1e-7);
    let (ax, _) = line_pts(&sk, axis);
    assert!((sk.points[s1].pos.x + sk.points[s2].pos.x - 2.0 * ax.x).abs() < 1e-7);
    assert!((sk.points[s1].pos.y - sk.points[s2].pos.y).abs() < 1e-7);
}

/// Four closed strips laid out as a # shut off a 6 x 6 square inside none of them: the one gap
/// (#19963). Four open lines laid out as a # close off the same square, which was drawn by them,
/// so it is no gap; neither is a region inside a strip or where two strips cross.
#[test]
fn enclosed_gaps_are_regions_crossing_closed_loops_shut_off() {
    let mut sk = Sketch::new();
    for (x0, y0, x1, y1) in [(-6.0, 3.0, 6.0, 4.0), (-6.0, -4.0, 6.0, -3.0), (-4.0, -6.0, -3.0, 6.0), (3.0, -6.0, 4.0, 6.0)] {
        rect(&mut sk, [v(x0, y0), v(x1, y0), v(x1, y1), v(x0, y1)]);
    }
    let ps = find_profiles(&sk);
    let gaps = enclosed_gaps(&sk, &ps);
    assert_eq!(gaps.len(), ps.len());
    let found: Vec<f64> = ps.iter().zip(&gaps).filter(|(_, g)| **g).map(|(p, _)| p.area).collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!((found[0] - 36.0).abs() < 1e-9, "{found:?}");
    assert!(ps.iter().zip(&gaps).filter(|(_, g)| !**g).all(|(p, _)| !p.region.contains(v(0.0, 0.0))));

    let mut open = Sketch::new();
    for (a, b) in [(v(-6.0, 3.0), v(6.0, 3.0)), (v(-6.0, -3.0), v(6.0, -3.0)), (v(-3.0, -6.0), v(-3.0, 6.0)), (v(3.0, -6.0), v(3.0, 6.0))] {
        open.add_line(a, b, None, None, None).unwrap();
    }
    let ps = find_profiles(&open);
    assert_eq!(ps.len(), 1, "{ps:?}");
    assert_eq!(enclosed_gaps(&open, &ps), [false]);
}

/// Nine 5 x 5 squares in a 3 x 3 grid, 3 apart, cover [0, 11]² with no gap. The centre cell
/// [5, 6]² is bounded only by the four squares beside the middle one, which do not hold it, but the
/// middle square [3, 8]² holds it, so it is no gap (#24857).
#[test]
fn enclosed_gaps_leave_a_cell_another_crossing_loop_holds() {
    let mut sk = Sketch::new();
    for x in [0.0, 3.0, 6.0] {
        for y in [0.0, 3.0, 6.0] {
            rect(&mut sk, [v(x, y), v(x + 5.0, y), v(x + 5.0, y + 5.0), v(x, y + 5.0)]);
        }
    }
    let ps = find_profiles(&sk);
    let centre: Vec<f64> = ps.iter().filter(|p| p.region.contains(v(5.5, 5.5))).map(|p| p.area).collect();
    assert_eq!(centre.len(), 1, "{centre:?}");
    assert!((centre[0] - 1.0).abs() < 1e-9, "{centre:?}");
    let gaps: Vec<f64> = ps.iter().zip(enclosed_gaps(&sk, &ps)).filter(|(_, g)| *g).map(|(p, _)| p.area).collect();
    assert!(gaps.is_empty(), "{gaps:?}");
}

/// Only loops that cross the ones around a gap can hold it (#24857). The # of four strips from
/// `enclosed_gaps_are_regions_crossing_closed_loops_shut_off` inside an outline [-10, 10]² that
/// crosses none of them keeps its 6 x 6 gap: the outline counts only through nesting. A square
/// [-5, 5]² that crosses all four strips holds the middle, so there is no gap.
#[test]
fn enclosed_gaps_ask_only_loops_crossing_the_ones_around_them() {
    let strips = |sk: &mut Sketch| {
        for (x0, y0, x1, y1) in [(-6.0, 3.0, 6.0, 4.0), (-6.0, -4.0, 6.0, -3.0), (-4.0, -6.0, -3.0, 6.0), (3.0, -6.0, 4.0, 6.0)] {
            rect(sk, [v(x0, y0), v(x1, y0), v(x1, y1), v(x0, y1)]);
        }
    };
    let gaps = |sk: &Sketch| -> Vec<f64> {
        let ps = find_profiles(sk);
        ps.iter().zip(enclosed_gaps(sk, &ps)).filter(|(_, g)| *g).map(|(p, _)| p.area).collect()
    };
    let mut outlined = Sketch::new();
    strips(&mut outlined);
    rect(&mut outlined, [v(-10.0, -10.0), v(10.0, -10.0), v(10.0, 10.0), v(-10.0, 10.0)]);
    let found = gaps(&outlined);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!((found[0] - 36.0).abs() < 1e-9, "{found:?}");

    let mut crossed = Sketch::new();
    strips(&mut crossed);
    rect(&mut crossed, [v(-5.0, -5.0), v(5.0, -5.0), v(5.0, 5.0), v(-5.0, 5.0)]);
    let found = gaps(&crossed);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn profiles_rectangle_with_hole_and_split() {
    let mut sk = Sketch::new();
    rect(&mut sk, [v(0.0, 0.0), v(40.0, 0.0), v(40.0, 30.0), v(0.0, 30.0)]);
    sk.add_circle(v(20.0, 15.0), 5.0, None, None).unwrap();
    let ps = find_profiles(&sk);
    assert_eq!(ps.len(), 2, "{ps:?}");
    let big = ps.iter().find(|p| p.region.holes.len() == 1).unwrap();
    assert!((big.area - (1200.0 - PI * 25.0)).abs() < 1e-6);
    let disc = ps.iter().find(|p| p.region.holes.is_empty()).unwrap();
    assert!((disc.area - PI * 25.0).abs() < 1e-6);
    assert_eq!(big.hole_curves.len(), 1);

    // A line across the rectangle splits it into two regions (with the hole in one).
    let mut sk2 = Sketch::new();
    let l = rect(&mut sk2, [v(0.0, 0.0), v(40.0, 0.0), v(40.0, 30.0), v(0.0, 30.0)]);
    let (b0, _) = line_pts(&sk2, l[0]);
    let _ = b0;
    let pa = sk2.add_point(v(10.0, 0.0), None).unwrap();
    let pb = sk2.add_point(v(10.0, 30.0), None).unwrap();
    // Re-split bottom and top edges at x = 10 by rebuilding the sketch as 7 lines.
    let mut s3 = Sketch::new();
    let pts = [v(0.0, 0.0), v(10.0, 0.0), v(40.0, 0.0), v(40.0, 30.0), v(10.0, 30.0), v(0.0, 30.0)];
    let ids: Vec<usize> = pts.iter().map(|p| s3.add_point(*p, None).unwrap()).collect();
    for i in 0..6 {
        s3.add_line_pts(ids[i], ids[(i + 1) % 6], None).unwrap();
    }
    s3.add_line_pts(ids[1], ids[4], None).unwrap();
    let _ = (pa, pb);
    let ps = find_profiles(&s3);
    assert_eq!(ps.len(), 2);
    let mut areas: Vec<f64> = ps.iter().map(|p| p.area).collect();
    areas.sort_by(f64::total_cmp);
    assert!((areas[0] - 300.0).abs() < 1e-9 && (areas[1] - 900.0).abs() < 1e-9, "{areas:?}");
}

#[test]
fn profile_with_arcs_and_construction_ignored() {
    // Slot: two lines and two half arcs.
    let mut sk = Sketch::new();
    let p = [v(0.0, 0.0), v(20.0, 0.0), v(20.0, 10.0), v(0.0, 10.0)];
    let ids: Vec<usize> = p.iter().map(|q| sk.add_point(*q, None).unwrap()).collect();
    sk.add_line_pts(ids[0], ids[1], None).unwrap();
    sk.add_arc(v(20.0, 5.0), p[1], p[2], [None, Some(ids[1]), Some(ids[2])], None).unwrap();
    sk.add_line_pts(ids[2], ids[3], None).unwrap();
    sk.add_arc(v(0.0, 5.0), p[3], p[0], [None, Some(ids[3]), Some(ids[0])], None).unwrap();
    let c = sk.add_line(v(-5.0, -5.0), v(30.0, 20.0), None, None, None).unwrap();
    sk.curves[c].construction = true;
    let ps = find_profiles(&sk);
    assert_eq!(ps.len(), 1, "{ps:?}");
    assert!((ps[0].area - (200.0 + PI * 25.0)).abs() < 1e-6, "{}", ps[0].area);
    assert_eq!(ps[0].outer_curves.len(), 4);
}

#[test]
fn profiles_join_unconstrained_nearby_line_arc_endpoints() {
    let mut sk = Sketch::new();
    let bottom_left = sk.add_point(v(0.0, 0.0), None).unwrap();
    let bottom_right = sk.add_point(v(20.0, 0.0), None).unwrap();
    let arc_start = sk.add_point(v(20.00004, 5.0 - (25.0_f64 - 0.00004_f64.det_powi(2)).sqrt()), None).unwrap();
    let center = sk.add_point(v(20.0, 5.0), None).unwrap();
    let top_right = sk.add_point(v(20.0, 10.0), None).unwrap();
    let top_left = sk.add_point(v(0.0, 10.0), None).unwrap();
    let left_center = sk.add_point(v(0.0, 5.0), None).unwrap();

    sk.add_line_pts(bottom_left, bottom_right, None).unwrap();
    sk.add_arc(v(20.0, 5.0), sk.points[arc_start].pos, v(20.0, 10.0), [Some(center), Some(arc_start), Some(top_right)], None).unwrap();
    sk.add_line_pts(top_right, top_left, None).unwrap();
    sk.add_arc(v(0.0, 5.0), v(0.0, 10.0), v(0.0, 0.0), [Some(left_center), Some(top_left), Some(bottom_left)], None).unwrap();

    let profiles = find_profiles(&sk);
    assert_eq!(profiles.len(), 1, "{profiles:?}");
    assert!(profiles[0].region.outer.is_closed(1e-6), "{:?}", profiles[0].region.outer.segs);
    assert!((profiles[0].area - (200.0 + PI * 25.0)).abs() < 1e-6, "{}", profiles[0].area);
}

/// #14512: the reporter's sketch, a Ø3 circle cut off by three lines that touch it. Splitting the
/// circle at the 135-degree line, which touches it at 225 degrees, left two arcs of 0.00003 and
/// 0.00001 mm next to the corner. With them the sketch had no profile at all.
#[test]
fn profiles_ignore_near_zero_arcs_left_by_a_split_at_a_touching_line() {
    let mut sk = Sketch::new();
    let centre = v(0.0, 0.0);
    let p = |sk: &mut Sketch, x: f64, y: f64| sk.add_point(v(x, y), None).unwrap();
    let bottom_left = p(&mut sk, -0.6213203435596425, -1.5);
    let bottom_right = p(&mut sk, 0.6213203435596425, -1.5);
    let right = p(&mut sk, 1.0606601717798214, -1.0606601717798212);
    let corner = p(&mut sk, -1.0606821956789731, -1.060638147870911);
    let sliver = p(&mut sk, -1.0606633888849604, -1.0606569546649243);
    let sliver_end = p(&mut sk, -1.060656954688482, -1.0606633888614028);
    let arc = |sk: &mut Sketch, a: usize, b: usize| {
        let (pa, pb) = (sk.points[a].pos, sk.points[b].pos);
        sk.add_arc(centre, pa, pb, [None, Some(a), Some(b)], None).unwrap()
    };
    sk.add_line_pts(bottom_left, bottom_right, None).unwrap();
    sk.add_line_pts(bottom_right, right, None).unwrap();
    sk.add_line_pts(bottom_left, corner, None).unwrap();
    arc(&mut sk, right, corner);
    arc(&mut sk, corner, sliver);
    arc(&mut sk, sliver, sliver_end);

    // The 270-degree sector and the polygon from the centre through the four line ends.
    let r = 1.5;
    let polygon = 1.8639610306789276;
    let ps = find_profiles(&sk);
    assert_eq!(ps.len(), 1, "{ps:?}");
    assert!((ps[0].area - (0.75 * PI * r * r + polygon)).abs() < 1e-6, "{}", ps[0].area);
}

/// The end plate of #14256: an outline whose 25 mm arc meets a horizontal and a vertical line
/// tangentially, each joint held by two "point on curve" constraints instead of one shared point.
/// The solver leaves the arc's ends on the lines only to its 1e-9 mm residual, which along the
/// tangent puts them 5e-5 mm and 2.25e-4 mm from the lines' ends. The horizontal line is raised
/// by `lift`.
fn tangent_joint_end_plate(lift: f64) -> Sketch {
    let mut sk = Sketch::new();
    let knee = (50.0_f64.det_powi(2) - 11.125_f64.det_powi(2)).sqrt();
    let mut point = |x: f64, y: f64| sk.add_point(v(x, y), None).unwrap();
    let top_left = point(-14.0, 90.0);
    let top_right = point(14.0, 90.0);
    let shoulder = point(14.0, 48.0);
    let knee = point(knee, 11.125);
    let right_top = point(90.0, 11.125);
    let right_bottom = point(90.0, -11.125);
    let step_bottom = point(25.0, -11.125);
    let step_top = point(25.0, 0.0);
    let arc_start = point(24.999999999949498, 5.025035674136865e-5);
    let arc_end = point(0.0002252128472149822, 24.999999999324313);
    let ledge_right = point(0.0, 25.0 + lift);
    let ledge_left = point(-14.0, 25.0 + lift);
    let big_centre = point(0.0, 0.0);
    let small_centre = point(0.0, 0.0);
    sk.add_line_pts(top_left, top_right, None).unwrap();
    sk.add_line_pts(top_right, shoulder, None).unwrap();
    sk.add_arc(v(0.0, 0.0), sk.points[knee].pos, sk.points[shoulder].pos, [Some(big_centre), Some(knee), Some(shoulder)], None).unwrap();
    sk.add_line_pts(right_top, knee, None).unwrap();
    sk.add_line_pts(right_bottom, right_top, None).unwrap();
    sk.add_line_pts(step_bottom, right_bottom, None).unwrap();
    sk.add_line_pts(step_top, step_bottom, None).unwrap();
    sk.add_arc(v(0.0, 0.0), sk.points[arc_start].pos, sk.points[arc_end].pos, [Some(small_centre), Some(arc_start), Some(arc_end)], None).unwrap();
    sk.add_line_pts(ledge_left, ledge_right, None).unwrap();
    sk.add_line_pts(top_left, ledge_left, None).unwrap();
    sk
}

#[test]
fn profiles_join_line_and_arc_ends_that_lie_on_each_other_at_a_tangent_joint() {
    let profiles = find_profiles(&tangent_joint_end_plate(0.0));
    assert_eq!(profiles.len(), 1, "{profiles:?}");
    assert!(profiles[0].region.outer.is_closed(1e-9), "{:?}", profiles[0].region.outer.segs);
    assert_eq!(profiles[0].outer_curves.len(), 10, "{:?}", profiles[0].outer_curves);
    // The polygon through the corners, plus the segment the 50 mm arc adds, less the quarter
    // disc's segment the 25 mm arc takes away.
    let knee = (50.0_f64.det_powi(2) - 11.125_f64.det_powi(2)).sqrt();
    let corners = [
        (25.0, -11.125),
        (90.0, -11.125),
        (90.0, 11.125),
        (knee, 11.125),
        (14.0, 48.0),
        (14.0, 90.0),
        (-14.0, 90.0),
        (-14.0, 25.0),
        (0.0, 25.0),
        (25.0, 0.0),
    ];
    let polygon = (0..corners.len()).map(|i| {
        let ((x0, y0), (x1, y1)) = (corners[i], corners[(i + 1) % corners.len()]);
        x0 * y1 - x1 * y0
    });
    let segment = |r: f64, sweep: f64| r * r / 2.0 * (sweep - sweep.det_sin());
    let area = polygon.sum::<f64>() / 2.0 + segment(50.0, 48.0_f64.det_atan2(14.0) - 11.125_f64.det_atan2(knee)) - segment(25.0, FRAC_PI_2);
    assert!((profiles[0].area - area).abs() < 1e-6, "{} vs {area}", profiles[0].area);

    // Raised 1e-5 mm, the line's end is off the arc's circle and the arc's end off the line:
    // the 2.5e-4 mm gap is a real one and the outline stays open.
    let open = find_profiles(&tangent_joint_end_plate(1e-5));
    assert!(open.is_empty(), "{open:?}");
}

#[test]
fn removal_and_references() {
    let mut sk = Sketch::new();
    let l1 = sk.add_line(v(0.0, 0.0), v(1.0, 0.0), None, None, Some("l1")).unwrap();
    let e = sk.resolve_point("l1.end").unwrap();
    let l2 = sk.add_line(v(1.0, 0.0), v(1.0, 1.0), Some(e), None, Some("l2")).unwrap();
    sk.add_constraint(ConstraintKind::Horizontal { l: l1 }, None).unwrap();
    sk.add_constraint(ConstraintKind::Vertical { l: l2 }, None).unwrap();
    assert!(sk.add_line(v(0.0, 0.0), v(1.0, 0.0), None, None, Some("l1")).is_err());
    sk.remove_curves(&[l1]);
    assert_eq!(sk.curves.len(), 1);
    assert_eq!(sk.constraints.len(), 1);
    assert!(sk.resolve_point("l2.start").is_some());
    assert!(sk.resolve_point("l1.start").is_none());
    assert_eq!(sk.points.len(), 3, "origin + l2's two points");
    assert!(solve(&mut sk).ok());
    let json = serde_json::to_string(&sk).unwrap();
    let back: Sketch = serde_json::from_str(&json).unwrap();
    assert_eq!(back, sk);
}

#[test]
fn a_point_past_the_range_of_a_sketch_is_refused_with_the_range() {
    let mut sk = Sketch::new();
    let before = sk.points.len();
    // A point a long way off, such as the centre of a nearly straight arc, names where it is and
    // how far a sketch reaches, not just the numbers.
    let e = sk.add_point(v(5.0, 2.5e9), None).unwrap_err().to_string();
    assert!(e.contains("[5.0, 2500000000.0]") && e.contains("outside the range of a sketch (±1000000000 mm)"), "{e}");
    let e = sk.add_point(v(f64::NAN, 0.0), None).unwrap_err().to_string();
    assert!(e.contains("finite"), "{e}");
    assert_eq!(sk.points.len(), before);
}

#[test]
fn hostile_values_rejected() {
    let mut sk = Sketch::new();
    assert!(sk.add_point(v(f64::NAN, 0.0), None).is_err());
    assert!(sk.add_circle(v(0.0, 0.0), -1.0, None, None).is_err());
    assert!(sk.add_circle(v(0.0, 0.0), f64::INFINITY, None, None).is_err());
    assert!(sk.add_constraint(ConstraintKind::Horizontal { l: 99 }, None).is_err());
    let c = sk.add_circle(v(0.0, 0.0), 1.0, None, None).unwrap();
    assert!(sk.add_constraint(ConstraintKind::Horizontal { l: c }, None).is_err());
    assert!(sk.add_constraint(ConstraintKind::Radius { c, value: f64::NAN }, None).is_err());
    assert!(sk.add_constraint(ConstraintKind::Radius { c, value: -2.0 }, None).is_err());
}

#[test]
fn profiles_split_at_crossings_and_touch_points() {
    // A line across a circle: two half discs.
    let mut sk = Sketch::new();
    sk.add_circle(v(0.0, 0.0), 10.0, None, None).unwrap();
    sk.add_line(v(-15.0, 0.0), v(15.0, 0.0), None, None, None).unwrap();
    let ps = find_profiles(&sk);
    assert_eq!(ps.len(), 2, "{ps:?}");
    for p in &ps {
        assert!((p.area - PI * 50.0).abs() < 1e-6, "{}", p.area);
    }
    // Belt: two circles joined by two tangent lines whose ends sit on the circles.
    let mut b = Sketch::new();
    let c1 = b.add_circle(v(0.0, 0.0), 20.0, Some(0), None).unwrap();
    let c2 = b.add_circle(v(50.0, 0.0), 10.0, None, None).unwrap();
    let l1 = b.add_line(v(3.0, 19.0), v(47.0, 13.0), None, None, None).unwrap();
    let l2 = b.add_line(v(1.0, -22.0), v(44.0, -8.0), None, None, None).unwrap();
    use ConstraintKind::*;
    for (l, end, c) in [(l1, "start", c1), (l1, "end", c2), (l2, "start", c1), (l2, "end", c2)] {
        let p = b.resolve_point(&format!("{}.{end}", b.curves[l].id)).unwrap();
        b.add_constraint(PointOnCurve { p, c }, None).unwrap();
    }
    for (l, c) in [(l1, c1), (l1, c2), (l2, c1), (l2, c2)] {
        b.add_constraint(Tangent { a: l, b: c }, None).unwrap();
    }
    b.add_constraint(Radius { c: c1, value: 20.0 }, None).unwrap();
    b.add_constraint(Radius { c: c2, value: 10.0 }, None).unwrap();
    let r = solve(&mut b);
    assert!(r.ok(), "{r:?}");
    let ps = find_profiles(&b);
    assert_eq!(ps.len(), 3, "two discs and the band between them: {:?}", ps.iter().map(|p| p.area).collect::<Vec<_>>());
    let total: f64 = ps.iter().map(|p| p.area).sum();
    assert!(total > PI * 500.0, "{total}");
}

/// Two lines cutting the same circle close three regions even when their crossings are close.
#[test]
fn close_parallel_chords_split_a_circle_into_three_profiles() {
    let radius: f64 = 10.0;
    let half_width: f64 = 0.0001;
    let strip = 2.0 * (radius * radius * (half_width / radius).det_asin() + half_width * (radius * radius - half_width * half_width).sqrt());
    let cap = (PI * radius * radius - strip) / 2.0;

    for angle in [0.0, PI / 4.0, PI / 2.0] {
        let along = v(angle.det_cos(), angle.det_sin());
        let across = along.perp();
        let on_circle = (radius * radius - half_width * half_width).sqrt();
        for ends in [[13.0, 13.0], [on_circle, 13.0], [on_circle, on_circle]] {
            for duplicate in [false, true] {
                let mut sk = Sketch::new();
                sk.add_circle(v(0.0, 0.0), radius, None, None).unwrap();
                for side in [-half_width, half_width].into_iter().chain(duplicate.then_some(-half_width)) {
                    let midpoint = across * side;
                    sk.add_line(midpoint - along * ends[0], midpoint + along * ends[1], None, None, None).unwrap();
                }
                let mut areas: Vec<f64> = find_profiles(&sk).iter().map(|profile| profile.area).collect();
                areas.sort_by(f64::total_cmp);
                assert_eq!(areas.len(), 3, "angle {angle}, ends {ends:?}, duplicate {duplicate}: {areas:?}");
                for (actual, expected) in areas.into_iter().zip([strip, cap, cap]) {
                    assert!((actual - expected).abs() < 1e-8, "angle {angle}, ends {ends:?}, duplicate {duplicate}: {actual} vs {expected}");
                }
            }
        }
    }
}

/// Two chords that cross just outside the circle still bound three closed regions inside it.
#[test]
fn chords_crossing_just_outside_a_circle_keep_its_three_regions() {
    let mut sk = Sketch::new();
    let radius: f64 = 10.0;
    let gap = 0.0001; // Ten times the profile graph's node merge tolerance.
    let x = radius + gap;
    sk.add_circle(v(0.0, 0.0), radius, None, None).unwrap();
    // Draw the two lines in opposite directions so the crossing outside the circle comes
    // before the crossing on the circle on one line and after it on the other.
    sk.add_line(v(x - 20.0, -20.0), v(x + 2.0, 2.0), None, None, None).unwrap();
    sk.add_line(v(x + 2.0, -2.0), v(x - 20.0, 20.0), None, None, None).unwrap();

    let profiles = find_profiles(&sk);
    let (inside, outside): (Vec<_>, Vec<_>) = profiles.iter().partition(|profile| profile.centroid.x < radius);
    assert_eq!(inside.len(), 3, "{:?}", inside.iter().map(|profile| profile.area).collect::<Vec<_>>());
    // The two lines and the short circular arc also enclose a small region outside the disc.
    // Its area is bounded by the triangle with height less than sqrt(2) times the gap.
    assert_eq!(outside.len(), 1);
    assert!(outside[0].area > 0.0 && outside[0].area < 2.0 * gap * gap, "{}", outside[0].area);
    let disc = PI * radius * radius;
    let d = x / 2.0_f64.sqrt();
    let cap = radius * radius * (d / radius).det_acos() - d * (radius * radius - d * d).sqrt();
    let mut areas: Vec<_> = inside.iter().map(|profile| profile.area).collect();
    assert!((areas.iter().sum::<f64>() - disc).abs() < 1e-8, "{areas:?}");
    areas.sort_by(f64::total_cmp);
    for (actual, expected) in areas.into_iter().zip([cap, cap, disc - 2.0 * cap]) {
        assert!((actual - expected).abs() < 1e-8, "{actual} vs {expected}");
    }
    for profile in &profiles {
        assert!(profile.region.outer.joints().all(|(a, b)| a.end().dist(b.start()) < 1e-8), "open profile: {:?}", profile.region.outer);
    }
}

/// Curves made tangent by the solver touch within rounding noise, either side of exact (#588):
/// the touch still splits them. Lines running past their tangent points close the band between
/// two circles, and a square's side tangent to a circle closes the square off from the disc.
#[test]
fn solver_tangencies_split_profiles() {
    use ConstraintKind::*;
    // Two fixed circles and two free lines, longer than the band, made tangent to both.
    for (r1, r2, d) in [(15.0, 8.0, 40.0), (20.0, 10.0, 50.0), (7.3, 7.3, 21.1)] {
        let mut b = Sketch::new();
        let c1 = b.add_circle(v(0.0, 0.0), r1, None, None).unwrap();
        let c2 = b.add_circle(v(d, 0.0), r2, None, None).unwrap();
        let l1 = b.add_line(v(-r1, r1 + 2.0), v(d + r2 + 5.0, r2 - 1.0), None, None, None).unwrap();
        let l2 = b.add_line(v(-r1, -r1 - 2.0), v(d + r2 + 5.0, 1.0 - r2), None, None, None).unwrap();
        for c in [c1, c2] {
            let p = b.resolve_point(&format!("{}.center", b.curves[c].id)).unwrap();
            b.add_constraint(Fix { p }, None).unwrap();
        }
        b.add_constraint(Radius { c: c1, value: r1 }, None).unwrap();
        b.add_constraint(Radius { c: c2, value: r2 }, None).unwrap();
        for (l, c) in [(l1, c1), (l1, c2), (l2, c1), (l2, c2)] {
            b.add_constraint(Tangent { a: l, b: c }, None).unwrap();
        }
        assert!(solve(&mut b).ok());
        let ps = find_profiles(&b);
        // The band: the trapezoid between the tangent points less the circular segments the
        // circles take from it (as exact sums: the hull less the two discs).
        let alpha = ((r1 - r2) / d).det_asin();
        let tangent_len = (d * d - (r1 - r2).det_powi(2)).sqrt();
        let hull = r1 * r1 * (PI / 2.0 + alpha) + r2 * r2 * (PI / 2.0 - alpha) + (r1 + r2) * tangent_len;
        let total: f64 = ps.iter().map(|p| p.area).sum();
        assert_eq!(ps.len(), 3, "r {r1}, {r2}: {:?}", ps.iter().map(|p| p.area).collect::<Vec<_>>());
        assert!((total - hull).abs() < 1e-6 * hull, "r {r1}, {r2}: {total} vs {hull}");
    }
    // A square tangent to a circle inside it and outside it, the circle placed by the solver.
    for (inside, centre) in [(true, v(5.0, 6.3)), (false, v(5.0, 16.7))] {
        let mut s = Sketch::new();
        let sides = [v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)];
        let mut lines = Vec::new();
        for k in 0..4 {
            lines.push(s.add_line(sides[k], sides[(k + 1) % 4], None, None, None).unwrap());
        }
        for k in 0..4 {
            let (a, b) = (
                s.resolve_point(&format!("{}.end", s.curves[lines[k]].id)).unwrap(),
                s.resolve_point(&format!("{}.start", s.curves[lines[(k + 1) % 4]].id)).unwrap(),
            );
            s.add_constraint(Coincident { p: a, q: b }, None).unwrap();
            s.add_constraint(Fix { p: a }, None).unwrap();
        }
        let c = s.add_circle(centre, 3.7, None, None).unwrap();
        s.add_constraint(Radius { c, value: 3.7 }, None).unwrap();
        s.add_constraint(Tangent { a: lines[2], b: c }, None).unwrap();
        assert!(solve(&mut s).ok());
        let ps = find_profiles(&s);
        let disc = PI * 3.7 * 3.7;
        let mut areas: Vec<f64> = ps.iter().map(|p| p.area).collect();
        areas.sort_by(f64::total_cmp);
        let want = if inside { [disc, 100.0 - disc] } else { [disc, 100.0] };
        let mut want = want.to_vec();
        want.sort_by(f64::total_cmp);
        assert_eq!(areas.len(), 2, "inside {inside}: {areas:?}");
        for (a, w) in areas.iter().zip(&want) {
            assert!((a - w).abs() < 1e-6, "inside {inside}: {areas:?} vs {want:?}");
        }
    }
}

/// Sorted curve ids.
fn id_set(sk: &Sketch, curves: &[usize]) -> Vec<String> {
    let mut ids: Vec<String> = curves.iter().map(|c| sk.curves[*c].id.clone()).collect();
    ids.sort();
    ids
}

#[test]
fn open_line_preserves_whole_boundary_only_when_it_does_not_divide_the_region() {
    for (end, profile_count) in [(v(5.0, 5.0), 1), (v(15.0, 5.0), 2)] {
        let mut sk = Sketch::new();
        let sides = rect(&mut sk, [v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)]);
        sk.add_line(v(-5.0, 5.0), end, None, None, None).unwrap();
        let profiles = find_profiles(&sk);
        assert_eq!(profiles.len(), profile_count);
        if profile_count == 1 {
            assert_eq!(profiles[0].whole_curve_boundaries(), Some((id_set(&sk, &sides), vec![])));
        } else {
            assert!(profiles.iter().all(|p| p.whole_curve_boundaries().is_none()));
        }
    }
}

/// A projected line of `a`–`b` in `sk`.
fn reference_line(sk: &mut Sketch, a: Vec2, b: Vec2) -> usize {
    let link = sk.add_link(LinkKind::Project, LinkSource::SketchCurve { sketch: 1, curve: "edge".into() }, &[LinkGeom::Line(a, b)]).unwrap();
    sk.link_curves(&link)[0]
}

/// #28810: Sketch 6's right side, dragged onto projected edges that are straight conics.
/// The outline around (80, 80) is one of the eight closed areas. It has to stay one after the
/// side lies on those conics, including a hair off them (the overlap tolerance). A conic that
/// actually bows off its chord still bounds the thin region under it.
#[test]
fn a_side_on_projected_straight_conics_keeps_the_outline() {
    let probe = v(80.0, 80.0);
    let open = issue_28810_sketch(None);
    assert!(find_profiles(&open).iter().any(|p| p.area > 1.0 && p.contains(probe)), "the outline is missing before the drag");
    for x in [96.0, 96.0 + 5e-6, 96.0 - 1e-6] {
        let on_guide = issue_28810_sketch(Some(x));
        let ps = find_profiles(&on_guide);
        assert!(
            ps.iter().any(|p| p.area > 1.0 && p.contains(probe)),
            "side at x = {x}: the outline around (80, 80) disappeared ({})",
            ps.iter().filter(|p| p.area > 1.0).count()
        );
    }

    // Height 8e-6, the flat cubic's bow: the strip between the conic and its chord is a region.
    let s = 8e-6;
    let mut sk = Sketch::new();
    let (a, b) = (sk.add_point(v(0.0, 0.0), None).unwrap(), sk.add_point(v(10.0, 0.0), None).unwrap());
    let apex = sk.add_point(v(5.0, s), None).unwrap();
    sk.add_curve(CurveKind::Conic { a, b, apex, rho: 0.5 }, None).unwrap();
    sk.add_line_pts(b, a, None).unwrap();
    let ps = find_profiles(&sk);
    assert_eq!(ps.len(), 1, "bowed conic: {:?}", ps.iter().map(|p| p.area).collect::<Vec<_>>());
    // A rational quadratic at rho 0.5 reaches 1/2 of the apex height. Area is (2/3)*chord*that height.
    assert!((ps[0].area - 2.0 / 3.0 * 10.0 * (s / 2.0)).abs() < 1e-9, "{}", ps[0].area);
}

/// Sketch 6 of #28810. `side_x` moves the right side onto the projected conics.
fn issue_28810_sketch(side_x: Option<f64>) -> Sketch {
    let mut xy = [
        (94.261_817_958_559_1, 99.75620047360972),
        (65.71120439569525, 135.2276132519692),
        (69.18120075741885, 130.9164739128762),
        (127.3923052212402, 177.7700559515196),
        (73.07623493730576, 134.0515510630456),
        (84.362_512_678_102_1, 120.0294280156036),
        (57.09727341915589, 98.08388796412504),
        (45.81099567824082, 112.1060110116835),
        (78.09235837765966, 127.8194963752936),
        (50.8271191187056, 105.8739563238076),
        (65.71120439569526, 66.39144013348675),
        (94.26181795855891, 66.39144013348675),
        (96.00000000020866, 42.63932022526002),
        (96.00000000004019, 66.66858199919234),
        (96.00000000002659, 45.04821619181202),
        (96.00000000023685, 87.4845057515612),
        (96.00000000005379, 88.28894780657266),
        (96.00000000041992, 65.00000000000003),
        (96.00000000041992, 86.68006369654974),
        (96.00000000041992, 65.00000000000001),
        (96.00000000025092, 42.63932022520549),
        (96.00000000041992, 44.87538820251668),
    ];
    if let Some(x) = side_x {
        xy[0].0 = x;
        xy[11].0 = x;
    }
    let mut sk = Sketch::new();
    let mut id = vec![0usize];
    for (x, y) in xy {
        id.push(sk.add_point(v(x, y), None).unwrap());
    }
    let line = |sk: &mut Sketch, a: usize, b: usize, center: bool| {
        let c = sk.add_line_pts(id[a], id[b], None).unwrap();
        sk.curves[c].centerline = center;
    };
    line(&mut sk, 1, 2, false);
    line(&mut sk, 3, 4, true);
    line(&mut sk, 5, 6, false);
    line(&mut sk, 6, 7, false);
    line(&mut sk, 7, 8, false);
    line(&mut sk, 8, 5, false);
    line(&mut sk, 9, 10, false);
    line(&mut sk, 11, 12, false);
    line(&mut sk, 1, 12, false);
    line(&mut sk, 11, 2, false);
    for (a, apex, b, rho) in
        [(13, 15, 14, 0.4186404614567351), (14, 17, 16, 0.4186404614567351), (16, 19, 18, 0.4186404614567351), (20, 22, 21, 0.4270509831238194)]
    {
        sk.add_curve(CurveKind::Conic { a: id[a], b: id[b], apex: id[apex], rho }, None).unwrap();
    }
    sk
}

/// A circle whose top lies a few millionths of a millimetre over a line crosses it twice, about
/// 0.01 mm apart. A second line drawn on the first from the touch, between the two crossings,
/// lies on both curves there. The disc and the plate around it stay regions, whichever curve is
/// drawn first and wherever between the crossings the second line starts. The areas are those of
/// the circle and of the rectangle less the circle. The cap over the line is under 3e-8 mm2, and
/// pieces that join up to 3e-6 mm apart change an area by up to that times half the plate's
/// diagonal of 45 mm, 7e-5 mm2.
#[test]
fn a_line_ending_where_a_circle_touches_a_side_keeps_the_disc() {
    let disc = std::f64::consts::PI * 16.0;
    for rise in [3e-6, 1e-6, 0.0, -3e-6] {
        for start in [10.0, 10.0015, 9.998, 10.004] {
            for circle_first in [false, true] {
                let mut sk = Sketch::new();
                let circle = |sk: &mut Sketch| {
                    let c = sk.add_point(v(10.0, 16.0 + rise), None).unwrap();
                    sk.add_curve(CurveKind::Circle { c, r: 4.0 }, None).unwrap();
                };
                if circle_first {
                    circle(&mut sk);
                }
                for (a, b) in [
                    (v(0.0, 0.0), v(40.0, 0.0)),
                    (v(40.0, 0.0), v(40.0, 20.0)),
                    (v(40.0, 20.0), v(0.0, 20.0)),
                    (v(0.0, 20.0), v(0.0, 0.0)),
                    (v(start, 20.0), v(40.0, 20.0)),
                ] {
                    let (a, b) = (sk.add_point(a, None).unwrap(), sk.add_point(b, None).unwrap());
                    sk.add_line_pts(a, b, None).unwrap();
                }
                if !circle_first {
                    circle(&mut sk);
                }
                let ps = find_profiles(&sk);
                let case = format!("rise {rise:e}, start {start}, circle first {circle_first}");
                for (at, area) in [(v(10.0, 13.0), disc), (v(30.0, 5.0), 800.0 - disc)] {
                    let found = ps.iter().find(|p| p.contains(at)).unwrap_or_else(|| panic!("{case}: no region at {at:?}"));
                    assert!((found.area - area).abs() < 1e-4, "{case}: area {} at {at:?}, not {area}", found.area);
                }
            }
        }
    }
}

/// A circle of radius 5 whose top lies a hair over a line crosses it twice, about 0.004 mm apart.
/// Where the cap between the two is thinner than the merge tolerance, it is no region of its own:
/// the disc and what is around it are, they still make up the whole plate, and the disc is found by
/// the curves it was picked by. A cap that is wider stays a region of 2/3 of its width times its
/// height. The rectangle's top is the line, or the line divides a taller rectangle.
#[test]
fn a_circle_a_hair_over_a_line_leaves_no_region_without_width() {
    let disc = 25.0 * PI;
    for (rise, cap) in [(5e-7, false), (1e-6, false), (1e-5, true), (1e-4, true)] {
        for (height, circle_first) in [(15.0, false), (15.0, true), (20.0, false), (20.0, true)] {
            let divided = height > 15.0;
            let mut sk = Sketch::new();
            let circle = |sk: &mut Sketch| sk.add_circle(v(10.0, 10.0 + rise), 5.0, None, None).unwrap();
            if circle_first {
                circle(&mut sk);
            }
            rect(&mut sk, [v(0.0, height), v(0.0, 0.0), v(20.0, 0.0), v(20.0, height)]);
            if divided {
                sk.add_line(v(0.0, 15.0), v(20.0, 15.0), None, None, None).unwrap();
            }
            if !circle_first {
                circle(&mut sk);
            }
            let case = format!("rise {rise:e}, height {height}, circle first {circle_first}");
            let ps = find_profiles(&sk);
            let areas = sorted_areas(&ps);
            assert_eq!(areas.len(), 2 + usize::from(divided) + usize::from(cap), "{case}: {areas:?}");
            assert_areas_at(&sk, &[(v(10.0, 10.0), disc), (v(1.0, 1.0), 300.0 - disc)], &case);
            if cap {
                let want = 2.0 / 3.0 * 2.0 * (10.0 * rise - rise * rise).sqrt() * rise;
                assert!((areas[0] - want).abs() < 1e-4 * want, "{case}: cap {} not {want}", areas[0]);
                continue;
            }
            let whole = merge_regions(&ps.iter().map(|p| p.region.clone()).collect::<Vec<_>>());
            assert_eq!(whole.len(), 1, "{case}");
            assert!(whole[0].holes.is_empty() && (whole[0].area() - 20.0 * height).abs() < 1e-7, "{case}: {}", whole[0].area());
            let id = |wanted: &dyn Fn(&CurveKind) -> bool| sk.curves.iter().rev().find(|c| wanted(&c.kind)).map(|c| c.id.clone()).unwrap();
            if divided {
                let picked = [id(&|k| matches!(k, CurveKind::Circle { .. })), id(&|k| matches!(k, CurveKind::Line { .. }))];
                let found = profile_by_curves(&ps, &picked).unwrap_or_else(|e| panic!("{case}: {e:?}"));
                assert!((ps[found].area - disc).abs() < 1e-4, "{case}: {}", ps[found].area);
            }
        }
    }
}

/// A curve of [`rectangle_with`]: a line from point to point, or a circle's centre and radius.
#[derive(Clone, Copy)]
enum Drawn {
    Line(Vec2, Vec2),
    Circle(Vec2, f64),
}

/// A rectangle from `lo` to `hi`, with lines and circles drawn after it in the order given.
fn rectangle_with(lo: Vec2, hi: Vec2, lines_and_circles: &[Drawn]) -> Sketch {
    let mut sk = Sketch::new();
    let corners = [lo, v(hi.x, lo.y), hi, v(lo.x, hi.y)].map(|p| sk.add_point(p, None).unwrap());
    for i in 0..4 {
        sk.add_line_pts(corners[i], corners[(i + 1) % 4], None).unwrap();
    }
    for curve in lines_and_circles {
        match *curve {
            Drawn::Line(a, b) => {
                let (a, b) = (sk.add_point(a, None).unwrap(), sk.add_point(b, None).unwrap());
                sk.add_line_pts(a, b, None).unwrap();
            }
            Drawn::Circle(c, r) => {
                let c = sk.add_point(c, None).unwrap();
                sk.add_curve(CurveKind::Circle { c, r }, None).unwrap();
            }
        }
    }
    sk
}

/// The regions at `at` have these areas.
fn assert_areas_at(sk: &Sketch, at: &[(Vec2, f64)], case: &str) {
    let ps = find_profiles(sk);
    let areas: Vec<f64> = ps.iter().map(|p| p.area).collect();
    for (at, area) in at {
        let found = ps.iter().find(|p| p.contains(*at)).unwrap_or_else(|| panic!("{case}: no region at {at:?}, only {areas:?}"));
        assert!((found.area - area).abs() < 1e-4, "{case}: area {} at {at:?}, not {area}", found.area);
    }
}

/// A circle touches the top side, a line runs down from the touch, and a second line on the side
/// starts 0.0007 mm (0.0009 mm in the second sketch) before the touch. The side is not cut where
/// the second line starts, so with that line's piece standing for the circle's beside it too, the
/// region to the left would be lost. It stays, as 0.70.0 finds it.
///
/// By hand, with half the disc h = pi r^2 / 2:
/// - r = 0.3422: h = 0.18394157. Left of the line 5.90022248 x 2.2 - h = 12.79654789, right of it
///   (6.711 - 5.90022248) x 2.2 - h = 1.59976897. With one half disc 14.58025843 in all.
/// - r = 0.9302: h = 1.35916614. Left 1.81028251 x 5.6 - h = 8.77841590, right
///   3.68971749 x 5.6 - h = 19.30325181.
///
/// The left half disc is not asked for: a region is missing there in 0.70.0 too.
#[test]
fn a_second_line_starting_before_a_touch_keeps_the_region_beside_the_circle() {
    struct Case {
        lo: Vec2,
        hi: Vec2,
        touch: f64,
        r: f64,
        center_y: f64,
        start: f64,
        left: f64,
        right: f64,
    }
    let cases = [
        Case {
            lo: v(0.0, 0.0),
            hi: v(6.711, 2.2),
            touch: 5.900222482760112,
            r: 0.3422,
            center_y: 1.8578,
            start: 5.89954953470425,
            left: 12.79654789,
            right: 1.59976897,
        },
        Case {
            lo: v(-222.44740646058426, -178.90402351922955),
            hi: v(-216.94740646058426, -173.30402351922956),
            touch: -220.6371239522649,
            r: 0.9302,
            center_y: -174.23422351922954,
            start: -220.63806191371893,
            left: 8.7784159,
            right: 19.30325181,
        },
    ];
    for c in cases {
        let half = std::f64::consts::PI * c.r * c.r / 2.0;
        let down = Drawn::Line(v(c.touch, c.hi.y), v(c.touch, c.lo.y));
        let second = Drawn::Line(v(c.start, c.hi.y), c.hi);
        let circle = Drawn::Circle(v(c.touch, c.center_y), c.r);
        let at = [(v(c.lo.x + 0.1, c.lo.y + 0.1), c.left), (v(c.hi.x - 0.1, c.lo.y + 0.1), c.right), (v(c.touch + c.r / 2.0, c.center_y), half)];
        for (order, curves) in
            [("circle last", [down, second, circle]), ("line last", [second, circle, down]), ("line second", [second, down, circle])]
        {
            let sk = rectangle_with(c.lo, c.hi, &curves);
            assert_areas_at(&sk, &at, &format!("r {}, {order}", c.r));
        }
    }
}

/// Two more lines on the side, starting 0.0007 mm and 0.0017 mm left of the touch, and a circle
/// 6e-8 mm under the side. The plate less the disc is the region 0.70.0 finds and stays:
/// 6.6 x 3.1 - pi x 0.7121^2 = 20.46 - 1.59306 = 18.86694. The disc is not asked for: it is
/// missing in 0.70.0 too.
#[test]
fn two_lines_starting_beside_a_touch_keep_the_plate_around_the_disc() {
    let circle = Drawn::Circle(v(2.3612530231031177, 2.3878999381447366), 0.7121);
    let first = Drawn::Line(v(2.3606011143124768, 3.099999928051718), v(6.6, 3.099999954742438));
    let second = Drawn::Line(v(2.3595725346672554, 3.1), v(2.3683740355847154, 3.1));
    let plate = 6.6 * 3.1 - std::f64::consts::PI * 0.7121 * 0.7121;
    for (order, curves) in [("circle first", [circle, first, second]), ("circle last", [first, second, circle])] {
        let sk = rectangle_with(v(0.0, 0.0), v(6.6, 3.1), &curves);
        assert_areas_at(&sk, &[(v(5.0, 1.0), plate)], order);
    }
}

/// Two circles touch one side: joining the side and the arc gives the left circle its disc, and
/// at the right one, with a line down from the touch, it would lose the plate between them. Only
/// the right touch keeps its pieces apart. By hand on 40 x 20 with r = 4: the left disc is 16 pi,
/// the plate left of the line 30 x 20 - 16 pi - 8 pi, right of it 10 x 20 - 8 pi.
#[test]
fn a_touch_that_would_lose_a_region_leaves_the_other_touch_its_disc() {
    let pi = std::f64::consts::PI;
    let left = [Drawn::Line(v(10.0, 20.0), v(15.0, 20.0)), Drawn::Circle(v(10.0, 16.000_003), 4.0)];
    let right = [Drawn::Line(v(30.0, 20.0), v(30.0, 0.0)), Drawn::Line(v(29.9993, 20.0), v(35.0, 20.0)), Drawn::Circle(v(30.0, 16.0), 4.0)];
    for (order, curves) in [("left first", [&left[..], &right[..]].concat()), ("right first", [&right[..], &left[..]].concat())] {
        let sk = rectangle_with(v(0.0, 0.0), v(40.0, 20.0), &curves);
        let at = [(v(10.0, 13.0), 16.0 * pi), (v(20.0, 5.0), 600.0 - 24.0 * pi), (v(38.0, 5.0), 200.0 - 8.0 * pi)];
        assert_areas_at(&sk, &at, order);
    }
}

/// An arc over its chord bounds a region with it, also where it rises only 8 millionths of a
/// millimetre: it leaves the line at one end and comes back at the other. Over a chord 100 mm long
/// it leaves the line by less than the angle that counts as one direction, at both ends alike.
#[test]
fn a_flat_arc_over_its_chord_stays_a_region() {
    let rise = 8e-6_f64;
    for half in [0.5_f64, 5.0, 50.0] {
        let r = (half * half + rise * rise) / (2.0 * rise);
        let mut sk = Sketch::new();
        let (a, b) = (sk.add_point(v(-half, 0.0), None).unwrap(), sk.add_point(v(half, 0.0), None).unwrap());
        let c = sk.add_point(v(0.0, rise - r), None).unwrap();
        sk.add_line_pts(a, b, None).unwrap();
        sk.add_curve(CurveKind::Arc { c, a: b, b: a }, None).unwrap();
        let ps = find_profiles(&sk);
        assert_eq!(ps.len(), 1, "half {half}: {:?}", ps.iter().map(|p| p.area).collect::<Vec<_>>());
        // A flat circular segment: 2/3 of chord times rise.
        let area = 2.0 / 3.0 * 2.0 * half * rise;
        assert!((ps[0].area - area).abs() < 1e-6 * half.max(1.0), "half {half}: {} not {area}", ps[0].area);
    }
}

/// #635: a side constrained onto a longer projected line lies on it only up to the solver's
/// round-off. Where they overlap they are one edge of the drawing, so the rectangle is still a
/// closed profile, and the curve that came first names that edge, as when the side lies on the
/// line exactly.
#[test]
fn a_side_on_a_projected_line_still_closes_its_rectangle() {
    // Round-off left on the side's two ends (the first pair as solved in #635), and none.
    for (y0, y1) in
        [(1.6e-12, 2.2e-12), (2.2e-12, 1.6e-12), (-1e-12, 1e-12), (1e-12, -1e-12), (-3e-11, -1e-11), (-3e-10, 3e-10), (2e-10, 4e-10), (0.0, 0.0)]
    {
        for reference_first in [true, false] {
            for (ra, rb) in [(v(40.0, 0.0), v(-10.0, 0.0)), (v(-10.0, 0.0), v(40.0, 0.0))] {
                let mut sk = Sketch::new();
                let early = reference_first.then(|| reference_line(&mut sk, ra, rb));
                let sides = rect(&mut sk, [v(5.0, y0), v(25.0, y1), v(25.0, 15.0), v(5.0, 15.0)]);
                let reference = early.unwrap_or_else(|| reference_line(&mut sk, ra, rb));
                let case = format!("ends at y {y0}, {y1}; reference {} {ra:?} to {rb:?}", if reference_first { "first" } else { "last" });
                let ps = find_profiles(&sk);
                assert_eq!(ps.len(), 1, "{case}: {:?}", ps.iter().map(|p| (p.area, &p.outer_curves)).collect::<Vec<_>>());
                assert!((ps[0].area - 300.0).abs() < 1e-6, "{case}: {}", ps[0].area);
                let mut got = ps[0].outer_curves.clone();
                got.sort();
                let want = id_set(&sk, &[if reference_first { reference } else { sides[0] }, sides[1], sides[2], sides[3]]);
                assert_eq!(got, want, "{case}");
                // Whole curves make a lasting identity; a piece of the reference cut at the corners does not.
                let whole = (!reference_first).then(|| (want, Vec::new()));
                assert_eq!(ps[0].whole_curve_boundaries(), whole, "{case}");
            }
        }
    }
}

/// A third curve meeting a side and the projected line under it would meet each a little apart:
/// a circle touching the line from inside the rectangle (it misses or crosses the side by the
/// round-off), and a line crossing both at a shallow angle (the crossings 3e-5 mm apart). It
/// meets both where it meets the first of them, so they still make one edge, whichever way the
/// side runs.
#[test]
fn a_curve_meeting_a_side_on_a_projected_line_meets_both_at_once() {
    for y0 in [3e-10, -3e-10, 0.0] {
        for reference_first in [true, false] {
            for reversed in [false, true] {
                let case = format!("side at y {y0}, reference {}, side reversed {reversed}", if reference_first { "first" } else { "last" });
                let corners = |x1: f64| {
                    let (a, b) = if reversed { (x1, 5.0) } else { (5.0, x1) };
                    [v(a, y0), v(b, y0), v(b, 15.0), v(a, 15.0)]
                };
                let mut sk = Sketch::new();
                let early = reference_first.then(|| reference_line(&mut sk, v(-10.0, 0.0), v(40.0, 0.0)));
                rect(&mut sk, corners(25.0));
                sk.add_circle(v(15.0, 5.0), 5.0, None, None).unwrap();
                early.unwrap_or_else(|| reference_line(&mut sk, v(-10.0, 0.0), v(40.0, 0.0)));
                let mut areas: Vec<f64> = find_profiles(&sk).iter().map(|p| p.area).collect();
                areas.sort_by(f64::total_cmp);
                assert_eq!(areas.len(), 2, "touching circle, {case}: {areas:?}");
                assert!((areas[0] - 25.0 * PI).abs() < 1e-6 && (areas[1] - (300.0 - 25.0 * PI)).abs() < 1e-6, "touching circle, {case}: {areas:?}");

                let mut sk = Sketch::new();
                let early = reference_first.then(|| reference_line(&mut sk, v(-10.0, 0.0), v(440.0, 0.0)));
                rect(&mut sk, corners(405.0));
                // Through (200, 0), rising 1e-5 per mm: a sliver of 205 x 0.00205 / 2 under it.
                sk.add_line(v(0.0, -0.002), v(430.0, 0.0023), None, None, None).unwrap();
                early.unwrap_or_else(|| reference_line(&mut sk, v(-10.0, 0.0), v(440.0, 0.0)));
                let mut areas: Vec<f64> = find_profiles(&sk).iter().map(|p| p.area).collect();
                areas.sort_by(f64::total_cmp);
                assert_eq!(areas.len(), 2, "shallow line, {case}: {areas:?}");
                assert!((areas[0] - 0.210125).abs() < 1e-6 && (areas[1] - (6000.0 - 0.210125)).abs() < 1e-6, "shallow line, {case}: {areas:?}");
            }
        }
    }
}

/// The same for drawn curves on drawn curves: two rectangles drawn side by side, the second's
/// side solved onto the first's; and a quarter disc whose arc is solved onto a projected circle.
#[test]
fn curves_solved_onto_each_other_keep_the_regions_on_both_sides() {
    for (x0, x1) in [(1e-12, -1e-12), (-2e-12, -1e-12), (2.2e-12, 1.6e-12), (0.0, 0.0)] {
        let mut sk = Sketch::new();
        let a = rect(&mut sk, [v(0.0, 0.0), v(20.0, 0.0), v(20.0, 15.0), v(0.0, 15.0)]);
        let b = rect(&mut sk, [v(20.0 + x0, 0.0), v(40.0, 0.0), v(40.0, 15.0), v(20.0 + x1, 15.0)]);
        let ps = find_profiles(&sk);
        let areas: Vec<f64> = ps.iter().map(|p| p.area).collect();
        assert_eq!(ps.len(), 2, "{x0}, {x1}: {areas:?}");
        assert!(areas.iter().all(|a| (a - 300.0).abs() < 1e-6), "{x0}, {x1}: {areas:?}");
        // The shared side is the first rectangle's (it was there first).
        let mut first = ps[0].outer_curves.clone();
        first.sort();
        assert_eq!(first, id_set(&sk, &a), "{x0}, {x1}");
        let mut second = ps[1].outer_curves.clone();
        second.sort();
        assert_eq!(second, id_set(&sk, &[b[0], b[1], b[2], a[1]]), "{x0}, {x1}");
    }
    let hole = |sk: &mut Sketch| {
        let link = sk
            .add_link(LinkKind::Project, LinkSource::SketchCurve { sketch: 1, curve: "hole".into() }, &[LinkGeom::Circle(v(0.0, 0.0), 10.0)])
            .unwrap();
        sk.link_curves(&link)[0]
    };
    for (dx, dr) in [(1e-12, 2e-12), (-1e-12, -1e-12), (0.0, 0.0)] {
        for circle_first in [true, false] {
            let mut sk = Sketch::new();
            let early = circle_first.then(|| hole(&mut sk));
            let c = sk.add_point(v(dx, -dx), None).unwrap();
            let (p0, p1) = (sk.add_point(v(10.0 + dr, 0.0), None).unwrap(), sk.add_point(v(0.0, 10.0 + dr), None).unwrap());
            let arc = sk.add_arc(v(dx, -dx), v(10.0 + dr, 0.0), v(0.0, 10.0 + dr), [Some(c), Some(p0), Some(p1)], None).unwrap();
            let (l0, l1) = (sk.add_line_pts(c, p0, None).unwrap(), sk.add_line_pts(p1, c, None).unwrap());
            let circle = early.unwrap_or_else(|| hole(&mut sk));
            let case = format!("{dx}, {dr}, circle {}", if circle_first { "first" } else { "last" });
            let ps = find_profiles(&sk);
            let areas: Vec<f64> = ps.iter().map(|p| p.area).collect();
            assert_eq!(ps.len(), 2, "{case}: {areas:?}");
            let quarter = ps.iter().find(|p| p.area < 100.0).unwrap();
            assert!((quarter.area - 25.0 * PI).abs() < 1e-6, "{case}: {areas:?}");
            // One piece each: round-off alone does not cut the arc where it crosses the circle.
            let mut got = quarter.outer_curves.clone();
            got.sort();
            assert_eq!(got, id_set(&sk, &[if circle_first { circle } else { arc }, l0, l1]), "{case}");
            let rest = ps.iter().find(|p| p.area > 100.0).unwrap();
            assert!((rest.area - 75.0 * PI).abs() < 1e-6, "{case}: {areas:?}");
        }
    }
}

/// What does not run along one path stays apart: a chord and an arc bulging past it by about
/// the merge tolerance still bound their thin region, and two whole circles further apart than
/// it are still cut where they cross, into a lens and two crescents. Closer than it, their
/// halves are one path: one disc.
#[test]
fn near_overlaps_that_are_not_one_path_keep_their_regions() {
    let s = 1.5e-5;
    let r = (25.0 + s * s) / (2.0 * s);
    let mut sk = Sketch::new();
    let (a, b) = (sk.add_point(v(-5.0, 0.0), None).unwrap(), sk.add_point(v(5.0, 0.0), None).unwrap());
    let chord = sk.add_line_pts(a, b, None).unwrap();
    let arc = sk.add_arc(v(0.0, s - r), v(5.0, 0.0), v(-5.0, 0.0), [None, Some(b), Some(a)], None).unwrap();
    let ps = find_profiles(&sk);
    assert_eq!(ps.len(), 1, "{:?}", ps.iter().map(|p| p.area).collect::<Vec<_>>());
    // Two thirds of chord times height, to well within the rounding of the area.
    assert!((ps[0].area - 2.0 / 3.0 * 10.0 * s).abs() < 1e-8, "{}", ps[0].area);
    let mut got = ps[0].outer_curves.clone();
    got.sort();
    assert_eq!(got, id_set(&sk, &[chord, arc]));

    // The same with a free-form curve: a flat cubic (height s) over its chord. It takes part as
    // sampled pieces, one of them on the chord, but its exact curve bounds the region.
    let s = 8e-6;
    let mut sk = Sketch::new();
    let ids: Vec<usize> = [v(-5.0, 0.0), v(-5.0 / 3.0, 4.0 * s / 3.0), v(5.0 / 3.0, 4.0 * s / 3.0), v(5.0, 0.0)]
        .iter()
        .map(|p| sk.add_point(*p, None).unwrap())
        .collect();
    sk.add_curve(CurveKind::Spline { pts: ids.clone(), control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
    sk.add_line_pts(ids[3], ids[0], None).unwrap();
    let ps = find_profiles(&sk);
    assert_eq!(ps.len(), 1, "{:?}", ps.iter().map(|p| p.area).collect::<Vec<_>>());
    assert!((ps[0].area - 20.0 * s / 3.0).abs() < 1e-9, "{}", ps[0].area);

    // An arc a little off a circle, more than the merge tolerance apart at its ends (so they
    // don't cut the circle): the two still cut each other where they cross, and no profile is
    // the uncut circle.
    let mut sk = Sketch::new();
    let circle = sk.add_circle(v(0.0, 0.0), 10.0, None, None).unwrap();
    let (c, r) = (v(8e-6, 0.0), 10.0 + 6e-6);
    let (p0, p1) = (c + Vec2::from_angle(PI / 4.0) * r, c + Vec2::from_angle(-PI / 4.0) * r);
    let (a0, a1, tip) = (sk.add_point(p0, None).unwrap(), sk.add_point(p1, None).unwrap(), sk.add_point(v(30.0, 0.0), None).unwrap());
    sk.add_arc(c, p0, p1, [None, Some(a0), Some(a1)], None).unwrap();
    sk.add_line_pts(a1, tip, None).unwrap();
    sk.add_line_pts(tip, a0, None).unwrap();
    let ps = find_profiles(&sk);
    let circle_id = sk.curves[circle].id.clone();
    assert!(ps.iter().all(|p| p.outer_curves != [circle_id.clone()] && p.whole_curve_boundaries().is_none()), "{ps:?}");
    // Profiles don't overlap: together they cover the disc and the arc's region once, that is the
    // disc and the triangle to the tip less the disc's segment inside it (to within the slivers
    // between arc and circle).
    let beyond = 0.5 * (p0 - v(30.0, 0.0)).cross(p1 - v(30.0, 0.0)).abs() - 50.0 * (PI / 2.0 - 1.0);
    let covered = ps.iter().map(|p| p.area).sum::<f64>();
    assert!((covered - PI * 100.0 - beyond).abs() < 1e-2, "{:?}", ps.iter().map(|p| p.area).collect::<Vec<_>>());

    let r = 10.0_f64;
    for (d, regions) in [(1e-3, 3), (1e-4, 3), (8e-6, 1)] {
        let mut sk = Sketch::new();
        let first = sk.add_circle(v(0.0, 0.0), r, None, None).unwrap();
        sk.add_circle(v(d, 0.0), r, None, None).unwrap();
        let ps = find_profiles(&sk);
        let areas: Vec<f64> = ps.iter().map(|p| p.area).collect();
        assert_eq!(ps.len(), regions, "{d}: {areas:?}");
        let lens = 2.0 * r * r * (d / (2.0 * r)).det_acos() - d / 2.0 * (4.0 * r * r - d * d).sqrt();
        let union = if regions == 1 { PI * r * r } else { 2.0 * PI * r * r - lens };
        assert!((areas.iter().sum::<f64>() - union).abs() < 1e-6, "{d}: {areas:?}");
        // Cut where they cross: no whole-circle identity.
        assert!(ps.iter().all(|p| p.whole_curve_boundaries().is_none()), "{d}");
        if regions == 1 {
            assert_eq!(ps[0].outer_curves, vec![sk.curves[first].id.clone(); 2], "{d}: the first circle's halves");
        }
    }
}

/// Curves count as lying on one another only within the merge tolerance of the one carrying
/// them, not along a chain: an arc between two whole circles 1.6e-5 apart (each within 8e-6 of
/// it) does not stop the circles cutting each other where they cross.
#[test]
fn curves_lying_on_one_another_do_not_chain_past_the_tolerance() {
    let (d, r) = (16e-6, 10.0_f64);
    let mut sk = Sketch::new();
    sk.add_circle(v(0.0, 0.0), r, None, None).unwrap();
    sk.add_circle(v(d, 0.0), r, None, None).unwrap();
    let c = v(d / 2.0, 0.0);
    let (p0, p1) = (c + Vec2::from_angle(PI / 4.0) * r, c + Vec2::from_angle(3.0 * PI / 4.0) * r);
    sk.add_arc(c, p0, p1, [None, None, None], None).unwrap();
    let areas: Vec<f64> = find_profiles(&sk).iter().map(|p| p.area).collect();
    let lens = 2.0 * r * r * (d / (2.0 * r)).det_acos() - d / 2.0 * (4.0 * r * r - d * d).sqrt();
    // The discs' union once, not each disc whole.
    assert!((areas.iter().sum::<f64>() - (2.0 * PI * r * r - lens)).abs() < 1e-6, "{areas:?}");

    // Two dividers of a square, each carried by a short line 8e-6 off it that does not reach
    // their crossing: they still cross at one node, and the square has four quarters.
    let mut sk = Sketch::new();
    sk.add_line(v(-20.0, 0.0), v(-10.0, 0.0), None, None, None).unwrap();
    sk.add_line(v(0.0, -20.0), v(0.0, -10.0), None, None, None).unwrap();
    rect(&mut sk, [v(-15.0, -15.0), v(15.0, -15.0), v(15.0, 15.0), v(-15.0, 15.0)]);
    sk.add_line(v(-15.0, 8e-6), v(15.0, 8e-6), None, None, None).unwrap();
    sk.add_line(v(8e-6, -15.0), v(8e-6, 15.0), None, None, None).unwrap();
    let areas: Vec<f64> = find_profiles(&sk).iter().map(|p| p.area).collect();
    assert_eq!(areas.len(), 4, "{areas:?}");
    assert!((areas.iter().sum::<f64>() - 900.0).abs() < 1e-6, "{areas:?}");
}

#[test]
fn merging_adjacent_regions() {
    let a = cad_values::Region2 { outer: cad_values::Loop2::polygon(&[v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)]), holes: vec![] };
    let b = cad_values::Region2 { outer: cad_values::Loop2::polygon(&[v(10.0, 0.0), v(20.0, 0.0), v(20.0, 10.0), v(10.0, 10.0)]), holes: vec![] };
    let c = cad_values::Region2 { outer: cad_values::Loop2::polygon(&[v(50.0, 0.0), v(60.0, 0.0), v(60.0, 10.0)]), holes: vec![] };
    let m = merge_regions(&[a, b, c]);
    assert_eq!(m.len(), 2);
    let mut areas: Vec<f64> = m.iter().map(|r| r.area()).collect();
    areas.sort_by(f64::total_cmp);
    assert!((areas[0] - 50.0).abs() < 1e-9 && (areas[1] - 200.0).abs() < 1e-9, "{areas:?}");
    // The two squares make one rectangle: the outline isn't left split where the shared edge was.
    let sides = m.iter().map(|r| r.outer.segs.len()).collect::<Vec<_>>();
    assert!(sides.contains(&4) && sides.contains(&3), "{sides:?}");
}

/// Two regions on either side of an arc whose end is a tangent touch: the sketch splits the
/// touch into two corners a few hundredths of a micron apart, so each region's copy of the arc
/// ends at its own corner (#12612, 3e-5 to 6e-5 mm apart). Ends that close are one corner of a
/// profile ([`ENDPOINT_JOIN_TOL`]), so the arc is a shared boundary and the merged region is the
/// square without it. Before, the copies were not matched (within 1e-5 mm only) and stayed in the
/// outline as a slit, out along the arc and back, which SMLib's extrusion refused (status 1005).
#[test]
fn regions_sharing_an_arc_whose_tangent_end_is_split_merge_without_a_slit() {
    let delta: f64 = 5e-6; // radians on r 10: 5e-5 mm
    let q = v(10.0 * delta.det_cos(), 10.0 * delta.det_sin());
    let quarter = cad_values::Region2 {
        outer: cad_values::Loop2 {
            segs: vec![
                Seg2::Line { a: v(0.0, 0.0), b: v(10.0, 0.0) },
                Seg2::Arc { center: v(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 },
                Seg2::Line { a: v(0.0, 10.0), b: v(0.0, 0.0) },
            ],
        },
        holes: vec![],
    };
    let rest = cad_values::Region2 {
        outer: cad_values::Loop2 {
            segs: vec![
                Seg2::Line { a: q, b: v(20.0, 0.0) },
                Seg2::Line { a: v(20.0, 0.0), b: v(20.0, 20.0) },
                Seg2::Line { a: v(20.0, 20.0), b: v(0.0, 20.0) },
                Seg2::Line { a: v(0.0, 20.0), b: v(0.0, 10.0) },
                Seg2::Arc { center: v(0.0, 0.0), radius: 10.0, start: FRAC_PI_2, sweep: -(FRAC_PI_2 - delta) },
            ],
        },
        holes: vec![],
    };
    let m = merge_regions(&[quarter, rest]);
    assert_eq!(m.len(), 1, "{m:?}");
    let r = &m[0];
    assert!(r.holes.is_empty(), "{r:?}");
    assert!((r.area() - 400.0).abs() < 1e-3, "{}", r.area());
    assert!(r.outer.segs.iter().all(|s| matches!(s, Seg2::Line { .. })), "the arc is left in the outline: {r:?}");
    assert_eq!(r.outer.segs.len(), 4, "{r:?}");
    // Every corner closes exactly: each side starts where the one before it ends.
    let n = r.outer.segs.len();
    for i in 0..n {
        let (s, t) = (r.outer.segs[i], r.outer.segs[(i + 1) % n]);
        assert_eq!(s.end(), t.start(), "corner {i}: {r:?}");
    }
}

/// A sketch holding `text` the way `sketch.text` makes it: one text link of the built-in font's
/// outlines.
fn text_sketch(text: &str, at: Vec2, height: f64) -> Sketch {
    let mut sk = Sketch::new();
    let source =
        LinkSource::Text { text: text.into(), at, height, angle: 0.0, font: None, color: None, style: Default::default(), exprs: Default::default() };
    sk.add_link(LinkKind::Text, source, &text_geometry(text, at, height, 0.0).unwrap()).unwrap();
    sk
}

fn sorted_areas(ps: &[Profile]) -> Vec<f64> {
    let mut a: Vec<f64> = ps.iter().map(|p| p.area).collect();
    a.sort_by(f64::total_cmp);
    a
}

fn assert_areas(got: &[f64], mut want: Vec<f64>) {
    want.sort_by(f64::total_cmp);
    assert_eq!(got.len(), want.len(), "{got:?} against {want:?}");
    for (g, w) in got.iter().zip(&want) {
        assert!((g - w).abs() < 2e-3, "{got:?} against {want:?}");
    }
}

#[test]
fn text_counters_are_holes_of_their_letters_not_profiles_of_their_own() {
    // Areas in mm² at a capital height of 10 mm, summed from the Liberation Sans contours (shoelace
    // formula, quadratic pieces flattened finely): a glyph's outer contour, then its counters.
    //   O: 83.3133 - 47.4584   A: 39.2159 - 9.0647   B: 68.9283 - 12.9336 - 16.6277
    //   8: 56.8394 - 10.6451 - 13.7347
    let (o, o_counter) = (83.3133 - 47.4584, 47.4584);
    let (a, a_counter) = (39.2159 - 9.0647, 9.0647);
    let (b, b_counters) = (68.9283 - 12.9336 - 16.6277, [12.9336, 16.6277]);
    let (eight, eight_counters) = (56.8394 - 10.6451 - 13.7347, [10.6451, 13.7347]);
    let check = |text: &str, letters: Vec<f64>, counters: Vec<f64>| {
        let sk = text_sketch(text, Vec2::ZERO, 10.0);
        let all = find_drawn_profiles(&sk);
        // Every counter is a closed region of its own, next to its letter with the hole in it...
        assert_areas(&sorted_areas(&all), letters.iter().chain(&counters).copied().collect());
        // ...and "all profiles" of text means the letters.
        assert_areas(&sorted_areas(&without_text_counters(&sk, all)), letters);
    };
    check("O", vec![o], vec![o_counter]);
    check("8", vec![eight], eight_counters.to_vec());
    check("AB", vec![a, b], [vec![a_counter], b_counters.to_vec()].concat());
    // A letter without a counter is untouched.
    check("I", vec![13.5557], vec![]);
}

#[test]
fn text_beside_other_curves_is_drawn_geometry() {
    // A 30 x 20 rectangle with an "I" (a 10 mm tall bar, 13.5557 mm² in Liberation Sans) beside it.
    let mut sk = text_sketch("I", v(40.0, 0.0), 10.0);
    for (p, q) in [((0.0, 0.0), (30.0, 0.0)), ((30.0, 0.0), (30.0, 20.0)), ((30.0, 20.0), (0.0, 20.0)), ((0.0, 20.0), (0.0, 0.0))] {
        sk.add_line(v(p.0, p.1), v(q.0, q.1), None, None, None).unwrap();
    }
    assert_areas(&sorted_areas(&find_drawn_profiles(&sk)), vec![13.5557, 600.0]);
    // Projected reference geometry still doesn't count as drawn.
    let square = |x: f64, s: f64| {
        vec![
            LinkGeom::Line(v(x, 0.0), v(x + s, 0.0)),
            LinkGeom::Line(v(x + s, 0.0), v(x + s, s)),
            LinkGeom::Line(v(x + s, s), v(x, s)),
            LinkGeom::Line(v(x, s), v(x, 0.0)),
        ]
    };
    sk.add_link(LinkKind::Project, LinkSource::Origin, &square(100.0, 5.0)).unwrap();
    assert_eq!(find_profiles(&sk).len(), 3);
    assert_areas(&sorted_areas(&find_drawn_profiles(&sk)), vec![13.5557, 600.0]);
    sk.add_link(LinkKind::Intersect, LinkSource::Origin, &square(110.0, 7.0)).unwrap();
    assert_areas(&sorted_areas(&find_drawn_profiles(&sk)), vec![13.5557, 49.0, 600.0]);
}

#[test]
fn a_letter_merged_with_its_counter_is_the_filled_letter() {
    // The ring of an O and its counter share the counter's two conics; merged, they cancel along it.
    let sk = text_sketch("O", Vec2::ZERO, 10.0);
    let regions: Vec<_> = find_profiles(&sk).into_iter().map(|p| p.region).collect();
    assert_eq!(regions.len(), 2);
    let merged = merge_regions(&regions);
    assert_eq!(merged.len(), 1, "{} regions", merged.len());
    assert!(merged[0].holes.is_empty(), "{} holes", merged[0].holes.len());
    assert!((merged[0].area() - 83.3133).abs() < 2e-3, "{}", merged[0].area());
}

#[test]
fn links_update_in_place_rebuild_and_break() {
    use crate::{LinkGeom, LinkKind, LinkSource};
    let mut sk = Sketch::new();
    let src = LinkSource::Origin;
    let sq = |s: f64| {
        vec![
            LinkGeom::Line(v(0.0, 0.0), v(s, 0.0)),
            LinkGeom::Line(v(s, 0.0), v(s, s)),
            LinkGeom::Line(v(s, s), v(0.0, s)),
            LinkGeom::Line(v(0.0, s), v(0.0, 0.0)),
        ]
    };
    let j = sk.add_link(LinkKind::Project, src, &sq(10.0)).unwrap();
    assert_eq!(sk.link_curves(&j).len(), 4);
    // Corners are shared: 4 points, all fixed.
    let pts = sk.link_points(&j);
    assert_eq!(pts.len(), 4);
    assert!(pts.iter().all(|p| sk.points[*p].fixed));
    // A free line dimensioned to a projected corner keeps its constraint across an update.
    let l = sk.add_line(v(3.0, 3.0), v(5.0, 7.0), None, None, None).unwrap();
    let (la, _) = match sk.curves[l].kind {
        CurveKind::Line { a, b } => (a, b),
        _ => panic!(),
    };
    sk.add_constraint(ConstraintKind::Coincident { p: la, q: pts[2] }, None).unwrap();
    let ids: Vec<String> = sk.link_curves(&j).iter().map(|c| sk.curves[*c].id.clone()).collect();
    assert!(!sk.update_link(&j, &sq(20.0)).unwrap(), "same shape updates in place");
    let ids2: Vec<String> = sk.link_curves(&j).iter().map(|c| sk.curves[*c].id.clone()).collect();
    assert_eq!(ids, ids2);
    assert!(solve(&mut sk).ok());
    assert!(sk.points[la].pos.dist(v(20.0, 20.0)) < 1e-9);
    assert_eq!(find_profiles(&sk).len(), 1);
    // A different shape rebuilds (the coincidence on the old corner goes).
    assert!(sk.update_link(&j, &[LinkGeom::Circle(v(1.0, 1.0), 4.0)]).unwrap());
    assert_eq!(sk.link_curves(&j).len(), 1);
    assert_eq!(sk.constraints.len(), 0);
    // Linked circles keep their radius in the solver.
    let c = sk.link_curves(&j)[0];
    let rep = solve(&mut sk);
    assert!(rep.curve_determined[c], "{rep:?}");
    // Breaking the link frees it.
    sk.break_link(&j).unwrap();
    assert!(sk.links.is_empty());
    assert!(sk.curves[c].link.is_none());
    let rep = solve(&mut sk);
    assert!(!rep.curve_determined[c]);
    // Deleting all of a link's curves removes the link.
    let j2 = sk.add_link(LinkKind::Project, LinkSource::Origin, &[LinkGeom::Line(v(0.0, 0.0), v(1.0, 0.0))]).unwrap();
    let cs = sk.link_curves(&j2);
    sk.remove_curves(&cs);
    assert!(sk.link(&j2).is_none());
    // Nothing to project is an error, not an empty link.
    assert!(sk.add_link(LinkKind::Project, LinkSource::Origin, &[LinkGeom::Line(v(0.0, 0.0), v(0.0, 0.0))]).is_err());
    // Round trip through JSON.
    let j3 = sk.add_link(LinkKind::Intersect, LinkSource::Axis { name: "X".into() }, &[LinkGeom::Point(v(2.0, 2.0))]).unwrap();
    let back: Sketch = serde_json::from_str(&serde_json::to_string(&sk).unwrap()).unwrap();
    assert_eq!(back, sk);
    assert_eq!(back.link(&j3).unwrap().kind, LinkKind::Intersect);
}

/// A reference that names no body describes itself by its kind alone: the message must not
/// end in "face of " with nothing after the "of" (#4929).
#[test]
fn a_source_without_a_body_name_names_its_kind_alone() {
    use cad_values::Vec3;
    let at = Vec3::ZERO;
    for (source, expected) in [
        (LinkSource::Edge { body: String::new(), at }, "edge"),
        (LinkSource::Face { body: String::new(), at }, "face"),
        (LinkSource::Vertex { body: String::new(), at }, "vertex"),
        (LinkSource::Iso { body: String::new(), at, dir: "u".into() }, "isoparametric curve"),
        (LinkSource::Spun { body: String::new(), origin: at, dir: Vec3::X }, "spun profile"),
    ] {
        assert_eq!(source.describe(), expected, "{source:?}");
    }
    // A named body keeps its name.
    assert_eq!(LinkSource::Face { body: "Body1".into(), at }.describe(), "face of Body1");
}

/// A view edge is saved with the drawing edge reference's keys, its path only when it has one, and
/// reads back the same.
#[test]
fn a_view_edge_saves_as_the_drawings_edge_reference() {
    let edge = |path: Vec<u64>| LinkSource::ViewEdge { body: "Body1".into(), origin_feature: 3, name: "F3:e#2".into(), path };
    let own = serde_json::to_value(edge(Vec::new())).unwrap();
    assert_eq!(own, serde_json::json!({ "type": "view_edge", "body": "Body1", "origin_feature": 3, "name": "F3:e#2" }));
    let placed = serde_json::to_value(edge(vec![7, 9])).unwrap();
    assert_eq!(placed["path"], serde_json::json!([7, 9]));
    for source in [edge(Vec::new()), edge(vec![7, 9])] {
        let back: LinkSource = serde_json::from_value(serde_json::to_value(&source).unwrap()).unwrap();
        assert_eq!(back, source);
    }
    assert_eq!(edge(Vec::new()).describe(), "edge of Body1");
    assert_eq!(edge(Vec::new()).bodies(), ["Body1"]);
    let unnamed = LinkSource::ViewEdge { body: String::new(), origin_feature: 3, name: "F3:e#2".into(), path: Vec::new() };
    assert_eq!(unnamed.describe(), "edge");
}

/// A boundary segment becomes the link geometry of the same curve: an arc runs counter-clockwise
/// whichever way it was swept, a conic keeps its shape, and a Bézier past the largest degree is
/// none.
#[test]
fn a_boundary_segment_becomes_the_same_link_curve() {
    use std::f64::consts::TAU;
    let near = |p: Vec2, q: Vec2| p.dist(q) < 1e-12;
    let c = v(1.0, 1.0);
    assert_eq!(LinkGeom::from_seg(&Seg2::Line { a: v(0.0, 0.0), b: v(4.0, 0.0) }), Some(LinkGeom::Line(v(0.0, 0.0), v(4.0, 0.0))));
    for sweep in [TAU, -TAU] {
        assert_eq!(LinkGeom::from_seg(&Seg2::Arc { center: c, radius: 2.0, start: 0.3, sweep }), Some(LinkGeom::Circle(c, 2.0)));
    }
    // The quarter from (3, 1) to (1, 3), swept either way.
    for (start, sweep) in [(0.0, FRAC_PI_2), (FRAC_PI_2, -FRAC_PI_2)] {
        match LinkGeom::from_seg(&Seg2::Arc { center: c, radius: 2.0, start, sweep }) {
            Some(LinkGeom::Arc { c: centre, a, b }) => {
                assert_eq!(centre, c);
                assert!(near(a, v(3.0, 1.0)) && near(b, v(1.0, 3.0)), "{start} {sweep}: {a:?} {b:?}");
            }
            other => panic!("{start} {sweep}: {other:?}"),
        }
    }
    let (a, apex, b) = (v(0.0, 0.0), v(1.0, 1.0), v(2.0, 0.0));
    for (w, rho) in [(1.0, 0.5), (3.0, 0.75)] {
        assert_eq!(LinkGeom::from_seg(&Seg2::Conic { a, apex, b, w }), Some(LinkGeom::Conic { a, apex, b, rho }));
    }
    let pts = [v(0.0, 0.0), v(1.0, 2.0), v(3.0, 2.0), v(4.0, 0.0)];
    assert_eq!(
        LinkGeom::from_seg(&Seg2::Cubic { p0: pts[0], p1: pts[1], p2: pts[2], p3: pts[3] }),
        Some(LinkGeom::Spline { pts: pts.to_vec(), control: true, degree: 3, periodic: false, nurbs: None })
    );
    let mut p = [Vec2::ZERO; cad_values::MAX_BEZIER_CTRL];
    for (i, q) in p.iter_mut().enumerate() {
        *q = v(i as f64, (i % 2) as f64);
    }
    assert_eq!(
        LinkGeom::from_seg(&Seg2::Bezier { n: 4, p }),
        Some(LinkGeom::Spline { pts: p[..=4].to_vec(), control: true, degree: 4, periodic: false, nurbs: None })
    );
    assert_eq!(LinkGeom::from_seg(&Seg2::Bezier { n: cad_values::MAX_BEZIER_CTRL as u8, p }), None);
}

/// Many independent constrained rectangles solve quickly (per-component work).
#[test]
fn large_sketch_solves_fast() {
    let mut sk = Sketch::new();
    for i in 0..150 {
        let o = v(i as f64 * 50.0, 0.0);
        let l = rect(&mut sk, [o, o + v(40.0, 0.5), o + v(40.5, 30.0), o + v(-0.3, 30.2)]);
        use ConstraintKind::*;
        sk.add_constraint(Horizontal { l: l[0] }, None).unwrap();
        sk.add_constraint(Horizontal { l: l[2] }, None).unwrap();
        sk.add_constraint(Vertical { l: l[1] }, None).unwrap();
        sk.add_constraint(Vertical { l: l[3] }, None).unwrap();
        sk.add_constraint(Length { l: l[0], value: 40.0 }, None).unwrap();
        sk.add_constraint(Length { l: l[1], value: 30.0 }, None).unwrap();
    }
    // CPU time: other tests running beside this one stretch wall-clock time, not this.
    let t = solidcraft_testkit::CpuClock::start();
    let rep = solve(&mut sk);
    let ms = t.elapsed().as_millis();
    assert!(rep.ok());
    assert_eq!(rep.dof, 300);
    assert!(ms < 10_000, "{ms} ms");
    eprintln!("large sketch: {ms} ms");
}

/// The work of one solve, counted: the same on every machine, however busy.
#[derive(Debug)]
struct TurnWork {
    /// How often the solver worked out how far a constraint is from being met.
    checks: usize,
    /// The variables LM worked on, summed over its iterations.
    lm: usize,
    /// The variables of the largest system LM solved.
    largest: usize,
    /// Copies of the sketch's points or curves.
    copies: usize,
}

/// `n` line symmetries in one fixed axis, each source line fixed at its start, dimensioned to
/// 10 and turned from vertical to 60 degrees; returns the work of that solve.
fn turn_mirrored_lines(n: usize) -> TurnWork {
    use crate::solver::lm_work;
    use ConstraintKind::*;
    let mut sk = Sketch::new();
    let axis = sk.add_line(v(0.0, 0.0), v(0.0, 1.0), None, None, None).unwrap();
    let (a0, a1) = sk.curves[axis].kind.ends().unwrap();
    sk.add_constraint(Fix { p: a0 }, None).unwrap();
    sk.add_constraint(Fix { p: a1 }, None).unwrap();
    for i in 0..n {
        let y = 20.0 * i as f64;
        let a = sk.add_line(v(-3.0, y), v(-3.0, y + 10.0), None, None, None).unwrap();
        let b = sk.add_line(v(3.0, y), v(3.0, y + 10.0), None, None, None).unwrap();
        let (s, _) = sk.curves[a].kind.ends().unwrap();
        sk.add_constraint(Fix { p: s }, None).unwrap();
        sk.add_constraint(Length { l: a, value: 10.0 }, None).unwrap();
        sk.add_constraint(LineAngle { l: a, value: FRAC_PI_2 }, None).unwrap();
        sk.add_constraint(SymmetricLines { a, b, l: axis }, None).unwrap();
    }
    assert!(solve(&mut sk).ok());
    let old = sk.driving_values();
    for c in &mut sk.constraints {
        if let LineAngle { value, .. } = &mut c.kind {
            *value = 60f64.to_radians();
        }
    }
    let _ = (CONSTRAINT_CHECKS.take(), ARRAY_COPIES.take(), lm_work::take(), lm_work::take_largest());
    let rep = solve_after_value_edit(&mut sk, &old);
    let work = TurnWork { checks: CONSTRAINT_CHECKS.take(), lm: lm_work::take(), largest: lm_work::take_largest(), copies: ARRAY_COPIES.take() };
    assert!(rep.ok(), "{rep:?}");
    for c in &sk.constraints {
        if let SymmetricLines { b, .. } = c.kind {
            let (p, q) = sk.curves[b].kind.ends().unwrap();
            let len = sk.points[p].pos.dist(sk.points[q].pos);
            assert!((len - 10.0).abs() < 1e-9, "mirrored line length {len}");
        }
    }
    work
}

/// Turning many mirrored sources at once costs the same per symmetry at any count: with eight times
/// the symmetries the solver checks constraints and iterates eight times as often (twice that is
/// allowed for; work that grows with the square is 64 times), in systems no larger, and copies the
/// sketch no more often.
#[test]
fn many_line_symmetries_solve_in_linear_time() {
    let (small, large) = (turn_mirrored_lines(40), turn_mirrored_lines(320));
    eprintln!("line symmetries: 40 take {small:?}, 320 take {large:?}");
    assert!(small.checks >= 40 && small.lm >= 40 && small.largest > 0 && small.copies > 0, "counted: {small:?}");
    assert!(large.checks <= 16 * small.checks, "40 symmetries: {small:?}, 320: {large:?}");
    assert!(large.lm <= 16 * small.lm, "40 symmetries: {small:?}, 320: {large:?}");
    assert_eq!(large.largest, small.largest, "each symmetry is solved on its own. 40 symmetries: {small:?}, 320: {large:?}");
    assert_eq!(large.copies, small.copies, "40 symmetries: {small:?}, 320: {large:?}");
}

#[test]
fn long_connected_chain_solves() {
    let mut sk = Sketch::new();
    let n = 300;
    let mut prev = 0usize;
    for i in 0..n {
        let p = sk.add_point(v((i + 1) as f64 * 10.0 + 0.3, if i % 2 == 0 { 0.4 } else { -0.2 }), None).unwrap();
        let l = sk.add_line_pts(prev, p, None).unwrap();
        sk.add_constraint(ConstraintKind::Horizontal { l }, None).unwrap();
        sk.add_constraint(ConstraintKind::Length { l, value: 10.0 }, None).unwrap();
        prev = p;
    }
    // CPU time: other tests running beside this one stretch wall-clock time (70 s against this
    // 10 s bound with every test binary running at once), not this.
    let t = solidcraft_testkit::CpuClock::start();
    let rep = solve(&mut sk);
    let ms = t.elapsed().as_millis();
    eprintln!("chain: {ms} ms, iters {}", rep.iterations);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof, 0);
    assert!(ms < 10_000, "{ms} ms");
}

/// Free-form curves stay exact in profiles: a degree-5 spline closed by a line, and a fit spline
/// cut in two by a line through it (each side gets an exact sub-curve ending on the line).
#[test]
fn exact_profiles_for_high_degree_and_cut_free_form_curves() {
    use cad_values::Seg2;
    let exact_loop = |p: &Profile| p.region.outer.segs.iter().all(|s| !matches!(s, Seg2::Line { .. }) || s.length() > 1.0);
    let closed = |p: &Profile| p.region.outer.joints().all(|(a, b)| a.end().dist(b.start()) < 1e-9);
    // Degree 5 over six points, closed by a line.
    let mut sk = Sketch::default();
    let ids: Vec<usize> = [v(0.0, 0.0), v(4.0, 10.0), v(10.0, 12.0), v(16.0, 12.0), v(22.0, 10.0), v(26.0, 0.0)]
        .iter()
        .map(|p| sk.add_point(*p, None).unwrap())
        .collect();
    sk.add_curve(CurveKind::Spline { pts: ids.clone(), control: true, degree: 5, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
    sk.add_line_pts(ids[5], ids[0], None).unwrap();
    let pr = find_profiles(&sk);
    assert_eq!(pr.len(), 1);
    assert!(pr[0].region.outer.segs.iter().any(|s| matches!(s, Seg2::Bezier { n: 5, .. })), "{:?}", pr[0].region.outer.segs);
    assert!(closed(&pr[0]));
    // A fit spline arch over a base line, cut by a vertical line at x = 10.
    let mut sk = Sketch::default();
    let ids: Vec<usize> = [v(0.0, 0.0), v(6.0, 9.0), v(14.0, 9.0), v(20.0, 0.0)].iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
    sk.add_curve(CurveKind::Spline { pts: ids.clone(), control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
    sk.add_line_pts(ids[3], ids[0], None).unwrap();
    let (a, b) = (sk.add_point(v(10.0, -5.0), None).unwrap(), sk.add_point(v(10.0, 20.0), None).unwrap());
    sk.add_line_pts(a, b, None).unwrap();
    let pr = find_profiles(&sk);
    assert_eq!(pr.len(), 2, "{pr:?}");
    let whole: f64 = pr.iter().map(|p| p.area).sum();
    for p in &pr {
        assert!(closed(p), "{:?}", p.region.outer.segs);
        assert!(exact_loop(p), "polyline pieces left: {:?}", p.region.outer.segs);
        // The crossing lies on the line x = 10.
        assert!(
            p.region
                .outer
                .segs
                .iter()
                .any(|s| matches!(s, Seg2::Cubic { .. }) && ((s.start().x - 10.0).abs() < 1e-9 || (s.end().x - 10.0).abs() < 1e-9))
        );
    }
    // Same total area as the uncut arch.
    sk.curves.pop();
    let uncut: f64 = find_profiles(&sk).iter().map(|p| p.area).sum();
    assert!((whole - uncut).abs() < 1e-6 * uncut, "{whole} vs {uncut}");
}

/// A face boundary saved with stations along its straight edges (#1049: booleans used to leave
/// vertices nothing else used) keeps its saved pieces when the face comes back with each
/// straight edge whole: the same region, and features that name the pieces still find them.
#[test]
fn projected_boundary_keeps_its_pieces_when_only_stations_go() {
    use crate::{LinkGeom, LinkKind, LinkSource};
    let mut sk = Sketch::new();
    let v = Vec2::new;
    let split = vec![
        LinkGeom::Line(v(0.0, 0.0), v(5.0, 0.0)),
        LinkGeom::Line(v(5.0, 0.0), v(10.0, 0.0)),
        LinkGeom::Line(v(10.0, 0.0), v(10.0, 4.0)),
        LinkGeom::Line(v(10.0, 4.0), v(10.0, 10.0)),
        LinkGeom::Line(v(10.0, 10.0), v(0.0, 10.0)),
        LinkGeom::Line(v(0.0, 10.0), v(0.0, 0.0)),
    ];
    let j = sk.add_link(LinkKind::Project, LinkSource::Origin, &split).unwrap();
    let ids: Vec<String> = sk.link_curves(&j).iter().map(|c| sk.curves[*c].id.clone()).collect();
    let whole = vec![
        LinkGeom::Line(v(0.0, 0.0), v(10.0, 0.0)),
        LinkGeom::Line(v(10.0, 0.0), v(10.0, 10.0)),
        LinkGeom::Line(v(10.0, 10.0), v(0.0, 10.0)),
        LinkGeom::Line(v(0.0, 10.0), v(0.0, 0.0)),
    ];
    assert!(!sk.update_link(&j, &whole).unwrap(), "only the stations went: the pieces stay");
    let kept: Vec<String> = sk.link_curves(&j).iter().map(|c| sk.curves[*c].id.clone()).collect();
    assert_eq!(ids, kept);
    // A boundary that really changed is rebuilt.
    let smaller = vec![
        LinkGeom::Line(v(0.0, 0.0), v(8.0, 0.0)),
        LinkGeom::Line(v(8.0, 0.0), v(8.0, 10.0)),
        LinkGeom::Line(v(8.0, 10.0), v(0.0, 10.0)),
        LinkGeom::Line(v(0.0, 10.0), v(0.0, 0.0)),
    ];
    assert!(sk.update_link(&j, &smaller).unwrap());
    assert_eq!(sk.link_curves(&j).len(), 4);
}

/// A projection that changes shape is rebuilt, and what was drawn on it stays: a line from a
/// projected corner starts at that corner again, points held on a side or a corner stay held
/// there (on a piece of a side that was split), and a line whose corner is gone is left where
/// it was, loose, instead of being deleted with the corner.
#[test]
fn rebuilt_projection_keeps_the_lines_drawn_on_it() {
    use crate::{LinkGeom, LinkKind, LinkSource};
    let mut sk = Sketch::new();
    let square = |s: f64| {
        vec![
            LinkGeom::Line(v(0.0, 0.0), v(s, 0.0)),
            LinkGeom::Line(v(s, 0.0), v(s, s)),
            LinkGeom::Line(v(s, s), v(0.0, s)),
            LinkGeom::Line(v(0.0, s), v(0.0, 0.0)),
        ]
    };
    let j = sk.add_link(LinkKind::Project, LinkSource::Origin, &square(10.0)).unwrap();
    let sides = sk.link_curves(&j);
    let corner = |sk: &Sketch, at: Vec2| sk.link_points(&j).into_iter().find(|p| sk.points[*p].pos.dist(at) < 1e-9).unwrap();
    let ends = |sk: &Sketch, id: &str| match sk.curves[sk.curve_index(id).unwrap()].kind {
        CurveKind::Line { a, b } => (a, b),
        _ => panic!("{id} is not a line"),
    };
    // A line drawn from the top right corner shares the projected point.
    let from_corner = sk.add_line(v(10.0, 10.0), v(20.0, 20.0), Some(corner(&sk, v(10.0, 10.0))), None, None).unwrap();
    // Lines held on the bottom side, on the right side and on the top left corner.
    let on_bottom = sk.add_line(v(4.0, 0.0), v(4.0, -6.0), None, None, None).unwrap();
    let on_right = sk.add_line(v(10.0, 3.0), v(16.0, 3.0), None, None, None).unwrap();
    let to_corner = sk.add_line(v(-5.0, 15.0), v(0.0, 10.0), None, None, None).unwrap();
    let ids: Vec<String> = [from_corner, on_bottom, on_right, to_corner].iter().map(|c| sk.curves[*c].id.clone()).collect();
    let (bottom_foot, _) = ends(&sk, &ids[1]);
    let (right_foot, _) = ends(&sk, &ids[2]);
    let (_, tip) = ends(&sk, &ids[3]);
    sk.add_constraint(ConstraintKind::PointOnCurve { p: bottom_foot, c: sides[0] }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: right_foot, c: sides[1] }, None).unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: tip, q: corner(&sk, v(0.0, 10.0)) }, None).unwrap();
    let (corner_id, bottom_id) = (sk.points[corner(&sk, v(10.0, 10.0))].id.clone(), sk.curves[sides[0]].id.clone());
    // The projection grows and its right side comes in two pieces: another shape, rebuilt.
    let grown = vec![
        LinkGeom::Line(v(0.0, 0.0), v(15.0, 0.0)),
        LinkGeom::Line(v(15.0, 0.0), v(15.0, 7.0)),
        LinkGeom::Line(v(15.0, 7.0), v(15.0, 15.0)),
        LinkGeom::Line(v(15.0, 15.0), v(0.0, 15.0)),
        LinkGeom::Line(v(0.0, 15.0), v(0.0, 0.0)),
    ];
    assert!(sk.update_link(&j, &grown).unwrap());
    assert_eq!(sk.link_curves(&j).len(), 5);
    for id in &ids {
        assert!(sk.curve_index(id).is_some(), "{id} was deleted with the projection");
    }
    let (start, _) = ends(&sk, &ids[0]);
    assert_eq!(sk.points[start].link.as_deref(), Some(j.as_str()), "the line starts at the new projected corner");
    assert!(sk.points[start].pos.dist(v(15.0, 15.0)) < 1e-9);
    // The corner and the side that were matched keep their ids: they moved, they are not new.
    assert_eq!(sk.points[start].id, corner_id);
    assert!(sk.curve_index(&bottom_id).is_some_and(|c| sk.is_linked_curve(c)));
    assert_eq!(sk.constraints.len(), 3, "{:?}", sk.constraints);
    assert!(solve(&mut sk).ok());
    let at = |sk: &Sketch, id: &str, end: usize| {
        let (a, b) = ends(sk, id);
        sk.points[if end == 0 { a } else { b }].pos
    };
    assert!(at(&sk, &ids[1], 0).y.abs() < 1e-9, "held on the bottom side");
    assert!((at(&sk, &ids[2], 0).x - 15.0).abs() < 1e-9, "held on the right side");
    assert!(at(&sk, &ids[3], 1).dist(v(0.0, 15.0)) < 1e-9, "held on the top left corner");
    // The projection becomes a circle: no corner or side is left to hold the lines. They stay
    // where they were, and the one that shared a corner gets a point of its own there.
    let before: Vec<(Vec2, Vec2)> = ids.iter().map(|id| (at(&sk, id, 0), at(&sk, id, 1))).collect();
    assert!(sk.update_link(&j, &[LinkGeom::Circle(v(7.5, 7.5), 4.0)]).unwrap());
    for (id, (a, b)) in ids.iter().zip(&before) {
        assert!(sk.curve_index(id).is_some(), "{id} was deleted with the projection");
        assert_eq!((at(&sk, id, 0), at(&sk, id, 1)), (*a, *b));
    }
    let (start, _) = ends(&sk, &ids[0]);
    assert!(sk.points[start].link.is_none() && !sk.points[start].fixed);
    assert!(sk.constraints.is_empty(), "{:?}", sk.constraints);
    assert!(solve(&mut sk).ok());
}

#[test]
fn closed_control_polygon_shares_points_including_the_closing_side() {
    let mut sketch = Sketch::default();
    let pts = [v(10.0, 10.0), v(30.0, 10.0), v(30.0, 30.0), v(10.0, 30.0)].map(|point| sketch.add_point(point, None).unwrap()).to_vec();
    let spline = sketch
        .add_curve(CurveKind::Spline { pts: pts.clone(), control: true, degree: 3, periodic: true, nurbs: None, handles: Vec::new() }, None)
        .unwrap();
    let sides = sketch.add_spline_control_polygon(spline).unwrap();
    assert_eq!(sides.len(), 4);
    assert_eq!(sketch.points.len(), 5);
    assert!(matches!(sketch.curves[sides[3]].kind, CurveKind::Line { a, b } if a == pts[3] && b == pts[0]));
    assert!(sketch.validate_spline_handles().is_ok());
    assert!(sketch.add_spline_control_polygon(spline).is_err());
    sketch.add_constraint(ConstraintKind::Horizontal { l: sides[0] }, None).unwrap();
    sketch.add_constraint(ConstraintKind::Length { l: sides[0], value: 26.0 }, None).unwrap();
    let solved = solve(&mut sketch);
    assert!(solved.ok(), "{solved:?}");
    let a = sketch.point(pts[0]).unwrap();
    let b = sketch.point(pts[1]).unwrap();
    assert!((a.dist(b) - 26.0).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6);
    sketch.remove_points(&[pts[0]]);
    assert!(sketch.curves.is_empty());
    assert!(sketch.validate_spline_handles().is_ok());
}

#[test]
fn control_polygon_ownership_round_trips_from_the_original_field() {
    let mut sketch = Sketch::default();
    let pts = [v(0.0, 10.0), v(10.0, 20.0), v(20.0, 10.0)].map(|point| sketch.add_point(point, None).unwrap()).to_vec();
    let spline =
        sketch.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
    let sides = sketch.add_spline_control_polygon(spline).unwrap();

    let mut old = serde_json::to_value(&sketch).unwrap();
    for side in sides {
        let curve = old["curves"][side].as_object_mut().unwrap();
        assert!(!curve.contains_key("spline_handle_of"));
        let owner = curve.remove("spline_control_polygon_of").unwrap();
        curve.insert("spline_handle_of".into(), owner);
    }
    let reopened: Sketch = serde_json::from_value(old).unwrap();
    assert_eq!(reopened, sketch);
    reopened.validate_spline_handles().unwrap();
}

#[test]
fn a_degree_nine_control_spline_stays_exact_and_closes_a_profile_exactly() {
    // A G4 blend curve is one degree-9 Bézier; a sketch keeps it as a control spline whose exact
    // piece is that Bézier, and profile measurement must keep using the curve, not its chords.
    let mut sk = Sketch::new();
    let bump =
        [v(0.0, 0.0), v(1.5, 4.0), v(3.0, 7.0), v(5.0, 9.5), v(7.5, 11.0), v(12.5, 11.0), v(15.0, 9.5), v(17.0, 7.0), v(18.5, 4.0), v(20.0, 0.0)];
    let pts: Vec<usize> = bump.iter().map(|q| sk.add_point(*q, None).unwrap()).collect();
    let s = sk
        .add_curve(CurveKind::Spline { pts: pts.clone(), control: true, degree: 9, periodic: false, nurbs: None, handles: Vec::new() }, None)
        .unwrap();
    let pieces = sk.exact_pieces(s);
    assert_eq!(pieces.len(), 1, "{pieces:?}");
    let Seg2::Bezier { n, p } = pieces[0] else { panic!("{:?}", pieces[0]) };
    assert_eq!(n, 9, "the highest degree a sketch piece can carry");
    for (i, q) in bump.iter().enumerate() {
        assert!(p[i].dist(*q) < 1e-12, "control {i}");
    }
    // Evaluation and the exact piece agree at the spline's real degree (a degree clamp would show
    // here), and a line's own exact piece still comes back as a line.
    let exact = pieces[0];
    for k in 0..=10 {
        let t = k as f64 / 10.0;
        assert!(crate::curves::spline_point(&bump, true, 9, t).dist(exact.point_at(t)) < 1e-9, "t={t}");
    }
    let l = sk.add_line(v(-5.0, 0.0), v(-2.0, 1.0), None, None, None).unwrap();
    assert!(matches!(sk.exact_pieces(l).as_slice(), [Seg2::Line { .. }]));
    // Close the loop: the region's area is the shoelace integral of the exact pieces, which a fine
    // sampling of the piece reproduces (a chord approximation would miss the bump's sagitta).
    sk.add_line(v(20.0, 0.0), v(0.0, 0.0), Some(pts[9]), Some(pts[0]), None).unwrap();
    let ps = find_profiles(&sk);
    assert_eq!(ps.len(), 1, "{ps:?}");
    let n = 20_000;
    let mut sampled = 0.0;
    for i in 0..n {
        let (t0, t1) = (i as f64 / n as f64, (i + 1) as f64 / n as f64);
        let (a, b) = (exact.point_at(t0), exact.point_at(t1));
        sampled += 0.5 * a.cross(b);
    }
    sampled -= 0.5 * v(20.0, 0.0).cross(v(0.0, 0.0));
    assert!((ps[0].area - sampled.abs()).abs() < 1e-5, "{} vs {sampled}", ps[0].area);
    assert!((ps[0].area - 100.0).abs() > 1e-3, "the region is not its chord: {}", ps[0].area);
    // A degree above the cap is still refused.
    let mut high: Vec<usize> = pts.clone();
    high.push(sk.add_point(v(21.0, -2.0), None).unwrap());
    assert!(
        sk.add_curve(CurveKind::Spline { pts: high, control: true, degree: 10, periodic: false, nurbs: None, handles: Vec::new() }, None).is_err()
    );
}

#[test]
fn point_on_high_degree_control_spline_solves_accurately_across_open_periodic_and_c0_nurbs() {
    // #25984: 10 points constrained onto a 28-control-point degree-5 spline plus 10 free points
    // must solve accurately onto the exact spline while leaving unrelated free points untouched.
    let mut sk = Sketch::new();
    let ctrl: Vec<usize> = (0..28)
        .map(|i| {
            let x = i as f64 * 4.0;
            let y = 12.0 * ((i as f64) * 0.45).det_sin();
            sk.add_point(v(x, y), None).unwrap()
        })
        .collect();
    let spline = sk
        .add_curve(CurveKind::Spline { pts: ctrl.clone(), control: true, degree: 5, periodic: false, nurbs: None, handles: Vec::new() }, None)
        .unwrap();
    let mut constrained = Vec::new();
    for j in 0..10 {
        let x = 8.0 + j as f64 * 10.0;
        let y = 12.0 * ((x / 4.0) * 0.45).det_sin() + if j % 2 == 0 { 1.5 } else { -1.5 };
        let p = sk.add_point(v(x, y), None).unwrap();
        sk.add_constraint(ConstraintKind::PointOnCurve { p, c: spline }, None).unwrap();
        constrained.push(p);
    }
    let free_starts: Vec<(usize, Vec2)> = (0..10)
        .map(|j| {
            let pos = v(5.0 + j as f64 * 9.0, 40.0 + j as f64);
            (sk.add_point(pos, None).unwrap(), pos)
        })
        .collect();
    let solved = solve(&mut sk);
    assert_eq!(solved.status, SolveStatus::Solved, "{solved:?}");
    assert!(solved.max_residual < 1e-6, "residual={}", solved.max_residual);
    for &p in &constrained {
        let q = sk.point(p).unwrap();
        assert!(off_curve(&sk, spline, q) < 1e-6, "point {p} at {q:?} off spline");
    }
    for (p, start) in free_starts {
        assert!(sk.point(p).unwrap().dist(start) < 1e-12, "free point {p} drifted");
    }

    // Closed periodic degree-5 control spline.
    let mut periodic_sk = Sketch::new();
    let loop_pts: Vec<usize> = (0..10)
        .map(|i| {
            let a = std::f64::consts::TAU * (i as f64) / 10.0;
            let r = 20.0 + 3.0 * (2.0 * a).det_cos();
            periodic_sk.add_point(v(r * a.det_cos(), r * a.det_sin()), None).unwrap()
        })
        .collect();
    let periodic_spline = periodic_sk
        .add_curve(CurveKind::Spline { pts: loop_pts, control: true, degree: 5, periodic: true, nurbs: None, handles: Vec::new() }, None)
        .unwrap();
    let qp = periodic_sk.add_point(v(24.0, 2.0), None).unwrap();
    periodic_sk.add_constraint(ConstraintKind::PointOnCurve { p: qp, c: periodic_spline }, None).unwrap();
    let periodic_solved = solve(&mut periodic_sk);
    assert_eq!(periodic_solved.status, SolveStatus::Solved, "{periodic_solved:?}");
    assert!(off_curve(&periodic_sk, periodic_spline, periodic_sk.point(qp).unwrap()) < 1e-6);

    // Non-rational custom-knot NURBS with a C0 triple interior knot at u = 0.5 and an open-end
    // point: both the C0 corner and open-end fallbacks must solve cleanly.
    let mut nurbs_sk = Sketch::new();
    let npts_pos = [v(0.0, 0.0), v(4.0, 6.0), v(8.0, 6.0), v(12.0, 0.0), v(16.0, 6.0), v(20.0, 6.0), v(24.0, 0.0)];
    let npts: Vec<usize> = npts_pos.iter().map(|q| nurbs_sk.add_point(*q, None).unwrap()).collect();
    for &p in &npts {
        nurbs_sk.points[p].fixed = true;
    }
    let nurbs = crate::nurbs::Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0], weights: vec![1.0; npts.len()] };
    let ncurve = nurbs_sk
        .add_curve(CurveKind::Spline { pts: npts, control: true, degree: 3, periodic: false, nurbs: Some(nurbs), handles: Vec::new() }, None)
        .unwrap();
    let p_corner = nurbs_sk.add_point(v(12.0, -1.0), None).unwrap();
    let p_end = nurbs_sk.add_point(v(-1.0, 0.5), None).unwrap();
    let p_mid = nurbs_sk.add_point(v(6.0, 3.0), None).unwrap();
    for p in [p_corner, p_end, p_mid] {
        nurbs_sk.add_constraint(ConstraintKind::PointOnCurve { p, c: ncurve }, None).unwrap();
    }
    let nurbs_solved = solve(&mut nurbs_sk);
    assert_eq!(nurbs_solved.status, SolveStatus::Solved, "{nurbs_solved:?}");
    for p in [p_corner, p_end, p_mid] {
        assert!(off_curve(&nurbs_sk, ncurve, nurbs_sk.point(p).unwrap()) < 1e-6, "nurbs point {p} off curve");
    }
}

/// #38663: a tangency between two splines that share no point (their ends only lie at the same
/// place) asks for the distance of every sample of one to the other, twice per variable in each
/// Jacobian, and every solve of the sketch does, also after an unrelated circle is added. It
/// measured every pair of a sample and a segment. A degree-5 spline of 30 points has 25 spans of
/// 24 samples, so 600 segments in 38 boxes of 16: a sample near one box tests the 38 boxes and
/// measures one to a few boxes' segments, some 11 times less than the 600.
#[test]
fn a_tangency_of_two_splines_measures_few_of_their_segments() {
    let mut sk = Sketch::new();
    let mut spline = |x0: f64| {
        let pts = (0..30)
            .map(|i| {
                let t = f64::from(i) / 29.0;
                sk.add_point(v(x0 + 80.0 * t, 6.0 * (std::f64::consts::TAU * t).det_sin()), None).unwrap()
            })
            .collect();
        let knots = (0..36_i32).map(|i| f64::from((i - 5).clamp(0, 25)) / 25.0).collect();
        let nurbs = Some(crate::Nurbs { knots, weights: Vec::new() });
        sk.add_curve(CurveKind::Spline { pts, control: true, degree: 5, periodic: false, nurbs, handles: Vec::new() }, None).unwrap()
    };
    let (a, b) = (spline(0.0), spline(80.0));
    sk.add_constraint(ConstraintKind::Tangent { a, b }, None).unwrap();
    // The ends already meet, so the tangency takes one of the 120 freedoms; the circle adds 3.
    for dof in [119, 122] {
        if dof == 122 {
            sk.add_circle(v(0.0, 60.0), 3.0, None, None).unwrap();
        }
        crate::curves::dist_work::take();
        let rep = solve(&mut sk);
        assert!(rep.ok(), "{rep:?}");
        assert_eq!(rep.dof, dof);
        let (measured, pairs) = crate::curves::dist_work::take();
        // One Jacobian alone evaluates the tangency's 601 samples over 200 times.
        assert!(pairs >= 200 * 601 * 600, "the tangency was not evaluated: {pairs}");
        assert!(measured * 8 <= pairs, "measured {measured} of {pairs} pairs");
    }
}

/// How far apart two curves run: the largest distance from a sample of either to the other.
fn curves_apart(a: &[Vec2], b: &[Vec2]) -> f64 {
    let one_way = |from: &[Vec2], to: &[Vec2]| from.iter().map(|q| crate::curves::polyline_signed_dist(to, *q).abs()).fold(0.0, f64::max);
    one_way(a, b).max(one_way(b, a))
}

/// A fit spline through five points, its points and curve index.
fn wave_spline(sk: &mut Sketch, periodic: bool) -> (Vec<usize>, usize) {
    let mut shape = vec![v(0.0, 0.0), v(10.0, 12.0), v(25.0, 4.0), v(38.0, 15.0), v(50.0, 0.0)];
    if periodic {
        shape.push(v(0.0, 0.0));
    }
    let mut pts: Vec<usize> = shape.iter().map(|q| sk.add_point(*q, None).unwrap()).collect();
    if periodic {
        pts.pop();
        pts.push(pts[0]);
    }
    let s =
        sk.add_curve(CurveKind::Spline { pts: pts.clone(), control: false, degree: 3, periodic, nurbs: None, handles: Vec::new() }, None).unwrap();
    (pts, s)
}

/// The distance from `q` to the exact curve `ci`.
fn off_curve(sk: &Sketch, ci: usize, q: Vec2) -> f64 {
    sk.exact_pieces(ci).iter().map(|seg| seg.point_at(seg.closest_param(q)).dist(q)).fold(f64::INFINITY, f64::min)
}

/// #6533: a fit point added to a spline lands on the curve where it was asked for, in order
/// between its neighbours. The curve still runs through every old point and the new one, and
/// elsewhere barely moves: most where interpolation through one more point bends the end span.
#[test]
fn a_fit_point_inserted_into_a_spline_keeps_the_curve_through_its_points() {
    let mut sk = Sketch::new();
    let (pts, s) = wave_spline(&mut sk, false);
    let before = sk.polyline(s);
    let old: Vec<Vec2> = pts.iter().map(|i| sk.point(*i).unwrap()).collect();
    for (at, slot, apart) in [(v(18.0, 9.0), 2, 0.05), (v(31.0, 9.0), 3, 0.05), (v(44.0, 9.0), 4, 1.0)] {
        let mut k = sk.clone();
        let p = k.insert_spline_point(s, at).unwrap();
        let new = k.point(p).unwrap();
        assert!(off_curve(&sk, s, new) < 1e-9, "the new point is on the old curve: {new:?}");
        assert!(new.dist(at) < 2.0, "near the spot asked for: {new:?}");
        let CurveKind::Spline { pts: now, control, periodic, .. } = &k.curves[s].kind else { panic!() };
        assert!(!control && !periodic);
        assert_eq!(now.len(), pts.len() + 1);
        assert_eq!(now[slot], p, "between its neighbours: {now:?}");
        assert_eq!(now.iter().filter(|i| **i != p).copied().collect::<Vec<_>>(), pts, "the old points keep their order");
        for q in old.iter().chain([&new]) {
            assert!(off_curve(&k, s, *q) < 1e-9, "the new curve runs through {q:?}");
        }
        let moved = curves_apart(&before, &k.polyline(s));
        assert!(moved < apart, "at {at:?} the curve moved {moved}");
    }
    // A spot on an existing point, a control point spline and something not a spline are refused.
    let mut k = sk.clone();
    assert!(k.insert_spline_point(s, old[2]).is_err());
    assert_eq!(k, sk, "a refused insertion changes nothing");
    let cv: Vec<usize> = old.iter().map(|q| k.add_point(*q + v(0.0, 30.0), None).unwrap()).collect();
    let c = k.add_curve(CurveKind::Spline { pts: cv, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
    assert!(k.insert_spline_point(c, v(20.0, 38.0)).is_err());
    let l = k.add_line(v(0.0, -10.0), v(50.0, -10.0), None, None, None).unwrap();
    assert!(k.insert_spline_point(l, v(20.0, -10.0)).is_err());
    assert!(k.insert_spline_point(s, v(f64::NAN, 0.0)).is_err());
}

/// #6533: a closed spline takes a point in its closing span too, before the repeated first point,
/// and stays closed.
#[test]
fn a_fit_point_inserted_into_a_closed_spline_keeps_it_closed() {
    let mut sk = Sketch::new();
    let (pts, s) = wave_spline(&mut sk, true);
    let p = sk.insert_spline_point(s, v(25.0, -8.0)).unwrap();
    let CurveKind::Spline { pts: now, periodic, .. } = &sk.curves[s].kind else { panic!() };
    assert!(periodic);
    assert_eq!(now.len(), pts.len() + 1);
    assert_eq!((now[now.len() - 2], now.first(), now.last()), (p, Some(&pts[0]), Some(&pts[0])));
    assert!(off_curve(&sk, s, sk.point(p).unwrap()) < 1e-9);
    assert!(sk.extend_spline(s, v(60.0, 0.0), false).is_err(), "a closed spline has no end");
}

/// #6533: a spline runs on to a new first or last point, unless that end is joined to something.
#[test]
fn a_spline_extends_to_a_new_end_unless_the_end_is_joined() {
    let mut sk = Sketch::new();
    let (pts, s) = wave_spline(&mut sk, false);
    let end = sk.extend_spline(s, v(60.0, 10.0), false).unwrap();
    let start = sk.extend_spline(s, v(-10.0, 5.0), true).unwrap();
    let CurveKind::Spline { pts: now, .. } = &sk.curves[s].kind else { panic!() };
    assert_eq!((now.first(), now.last(), now.len()), (Some(&start), Some(&end), pts.len() + 2));
    assert_eq!(sk.curves[s].kind.ends(), Some((start, end)));
    // A line from the end: the end is shared, so the spline does not run past it.
    sk.add_line(v(60.0, 10.0), v(70.0, 10.0), Some(end), None, None).unwrap();
    assert!(sk.extend_spline(s, v(65.0, 20.0), false).is_err());
    assert!(sk.extend_spline(s, v(-10.0, 5.0), true).is_err(), "already a point there");
}

/// Where spline `s`'s points are, in order.
fn spline_places(sk: &Sketch, s: usize) -> Vec<Vec2> {
    let CurveKind::Spline { pts, .. } = &sk.curves[s].kind else { panic!("{s} is no spline") };
    pts.iter().map(|i| sk.point(*i).unwrap()).collect()
}

/// #10783: a spline gives up one of its points. The curve runs through the others, in order, and
/// the point goes with the constraints on it; a point a line also ends at stays, for the line.
#[test]
fn a_point_removed_from_a_spline_goes_and_the_curve_keeps_the_others() {
    let mut sk = Sketch::new();
    let (pts, s) = wave_spline(&mut sk, false);
    let mut others = spline_places(&sk, s);
    let gone = others.remove(2);
    // A free point held on the one that goes: the constraint goes, the free point stays.
    let free = sk.add_point(gone, None).unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: pts[2], q: free }, None).unwrap();
    let count = sk.points.len();
    assert_eq!(sk.remove_spline_point(s, pts[2]), Ok(true));
    assert_eq!(spline_places(&sk, s), others);
    for q in &others {
        assert!(off_curve(&sk, s, *q) < 1e-9, "the curve still runs through {q:?}");
    }
    assert!(matches!(sk.curves[s].kind, CurveKind::Spline { control: false, periodic: false, .. }));
    assert_eq!(sk.points.len(), count - 1, "the point went");
    assert!(sk.constraints.is_empty(), "the constraint on it went: {:?}", sk.constraints);
    // A free end goes too: the spline starts at the next point.
    let start = sk.curves[s].kind.ends().unwrap().0;
    assert_eq!(sk.remove_spline_point(s, start), Ok(true));
    others.remove(0);
    assert_eq!(spline_places(&sk, s), others);
    // An inner point a line also ends at stays, for the line.
    let CurveKind::Spline { pts: now, .. } = sk.curves[s].kind.clone() else { panic!() };
    let line = sk.add_line(others[1], v(40.0, 30.0), Some(now[1]), None, None).unwrap();
    assert_eq!(sk.remove_spline_point(s, now[1]), Ok(false));
    assert!(sk.curves[line].kind.uses(now[1]) && !sk.curves[s].kind.uses(now[1]));
    others.remove(1);
    assert_eq!(spline_places(&sk, s), others);
    // Two points are as few as a spline keeps.
    assert_eq!(others.len(), 2);
    let before = sk.clone();
    assert!(sk.remove_spline_point(s, sk.curves[s].kind.ends().unwrap().1).is_err());
    assert_eq!(sk, before, "a refused removal changes nothing");
}

/// #10783: what a spline keeps: an end joined to a line or held by a constraint, a closed
/// spline's closing point and its last three points. A control point spline gives up a point as a
/// fit point spline does.
#[test]
fn a_spline_keeps_its_joined_ends_and_closing_point() {
    let mut sk = Sketch::new();
    let (pts, s) = wave_spline(&mut sk, false);
    let line = sk.add_line(sk.point(pts[4]).unwrap(), v(60.0, 0.0), Some(pts[4]), None, None).unwrap();
    let tied = sk.add_point(sk.point(pts[0]).unwrap(), None).unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: pts[0], q: tied }, None).unwrap();
    let before = sk.clone();
    assert!(sk.remove_spline_point(s, pts[4]).is_err(), "a line ends there");
    assert!(sk.remove_spline_point(s, pts[0]).is_err(), "a constraint holds the start");
    assert!(sk.remove_spline_point(s, tied).is_err(), "not one of the spline's points");
    assert!(sk.remove_spline_point(line, pts[4]).is_err(), "a line has no spline points");
    assert_eq!(sk, before, "a refused removal changes nothing");

    let mut sk = Sketch::new();
    let (pts, s) = wave_spline(&mut sk, true);
    assert!(sk.remove_spline_point(s, pts[0]).is_err(), "the closing point");
    assert_eq!(sk.remove_spline_point(s, pts[2]), Ok(true));
    assert_eq!(sk.remove_spline_point(s, pts[1]), Ok(true));
    let CurveKind::Spline { pts: now, periodic, .. } = sk.curves[s].kind.clone() else { panic!() };
    assert!(periodic);
    assert_eq!(now.len(), 4, "three points and the closing one: {now:?}");
    assert!(sk.remove_spline_point(s, now[1]).is_err(), "a closed spline keeps three points");
    sk.validate_periodic_splines().unwrap();

    let mut sk = Sketch::new();
    let places = [v(0.0, 0.0), v(10.0, 10.0), v(20.0, -10.0), v(30.0, 0.0)];
    let cv: Vec<usize> = places.iter().map(|q| sk.add_point(*q, None).unwrap()).collect();
    let c = sk
        .add_curve(CurveKind::Spline { pts: cv.clone(), control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None)
        .unwrap();
    assert_eq!(sk.remove_spline_point(c, cv[1]), Ok(true));
    assert!(matches!(sk.curves[c].kind, CurveKind::Spline { control: true, .. }));
    assert_eq!(spline_places(&sk, c), vec![places[0], places[2], places[3]]);
}

/// #34855: a control point spline that shows its control polygon gives up a point too. The two
/// polygon sides at an inner point become one side across it, the one side at a free end goes,
/// and the other sides stay with the constraints on them.
#[test]
fn a_point_removed_from_a_control_spline_rebuilds_its_control_polygon() {
    let mut sk = Sketch::new();
    let places = [v(0.0, 0.0), v(10.0, 10.0), v(20.0, -10.0), v(30.0, 0.0), v(40.0, 0.0)];
    let cv: Vec<usize> = places.iter().map(|q| sk.add_point(*q, None).unwrap()).collect();
    let c = sk
        .add_curve(CurveKind::Spline { pts: cv.clone(), control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None)
        .unwrap();
    let sides = sk.add_spline_control_polygon(c).unwrap();
    let last = sk.curves[sides[3]].id.clone();
    sk.add_constraint(ConstraintKind::Horizontal { l: sides[3] }, None).unwrap();
    let polygon = |sk: &Sketch| -> Vec<(Vec2, Vec2)> {
        let mut out: Vec<_> = sk
            .curves
            .iter()
            .filter(|l| l.spline_control_polygon_of.as_deref() == Some(sk.curves[c].id.as_str()))
            .map(|l| {
                let CurveKind::Line { a, b } = l.kind else { panic!("a polygon side is a line") };
                (sk.point(a).unwrap(), sk.point(b).unwrap())
            })
            .collect();
        out.sort_by(|p, q| p.0.x.total_cmp(&q.0.x));
        out
    };

    assert_eq!(sk.remove_spline_point(c, cv[1]), Ok(true));
    assert_eq!(spline_places(&sk, c), vec![places[0], places[2], places[3], places[4]]);
    assert_eq!(polygon(&sk), vec![(places[0], places[2]), (places[2], places[3]), (places[3], places[4])]);
    sk.validate_spline_handles().unwrap();
    let kept = sk.curve_index(&last).expect("an untouched side keeps its name");
    assert!(sk.constraints.iter().any(|k| k.kind == ConstraintKind::Horizontal { l: kept }), "and its constraint: {:?}", sk.constraints);

    let start = sk.curves[c].kind.ends().unwrap().0;
    assert_eq!(sk.remove_spline_point(c, start), Ok(true));
    assert_eq!(polygon(&sk), vec![(places[2], places[3]), (places[3], places[4])]);
    sk.validate_spline_handles().unwrap();

    // A spline through the same control point twice, [a, b, a, c]: without b, a would follow
    // itself and no polygon side can join them, so b stays.
    let mut sk = Sketch::new();
    let [a, b, c] = [v(0.0, 0.0), v(10.0, 10.0), v(20.0, 0.0)].map(|q| sk.add_point(q, None).unwrap());
    let s = sk
        .add_curve(CurveKind::Spline { pts: vec![a, b, a, c], control: true, degree: 2, periodic: false, nurbs: None, handles: Vec::new() }, None)
        .unwrap();
    sk.add_spline_control_polygon(s).unwrap();
    let before = sk.clone();
    assert!(sk.remove_spline_point(s, b).is_err());
    assert_eq!(sk, before, "a refused removal changes nothing");
}

/// #755: a line drawn through a junction of a loop, but 2e-5 off it, still splits the loop. The
/// junction lies on the loop's two curves only, so it cuts neither of them where the line
/// crosses, and that crossing, next to the junction, was taken for one already cut there: the
/// line crossed the loop without meeting it, and the sketch had no profiles at all.
#[test]
fn profiles_line_passing_next_to_a_junction_splits_the_loop() {
    let o = v(0.0, 0.0);
    let at = |r: f64, a: f64| v(r * a.det_cos(), r * a.det_sin());
    // A slot: half circles of radius 1 round (0, 0) and (-5, 0), joined by the lines y = 1 and
    // y = -1, which meet the arcs tangentially at (0, 1) and (0, -1).
    let mut sk = Sketch::new();
    let right = sk.add_arc(o, v(0.0, -1.0), v(0.0, 1.0), [None; 3], None).unwrap();
    let left = sk.add_arc(v(-5.0, 0.0), v(-5.0, 1.0), v(-5.0, -1.0), [None; 3], None).unwrap();
    let ends = |i: usize| match sk.curves[i].kind {
        CurveKind::Arc { a, b, .. } => (a, b),
        _ => panic!("an arc"),
    };
    let ((r0, r1), (l0, l1)) = (ends(right), ends(left));
    sk.add_line_pts(r1, l0, None).unwrap();
    sk.add_line_pts(l1, r0, None).unwrap();
    // Lines from (0, 0) through the junctions to an arc of radius 2. The upper one is turned by
    // 2e-5 rad, so it passes 2e-5 from (0, 1) and crosses the line y = 1 next to it.
    let d = 2e-5;
    let (top, bottom) = (at(2.0, FRAC_PI_2 + d), v(0.0, -2.0));
    sk.add_line(o, top, None, None, None).unwrap();
    sk.add_line(o, bottom, None, None, None).unwrap();
    sk.add_arc(o, bottom, top, [None; 3], None).unwrap();
    let mut areas: Vec<f64> = find_profiles(&sk).iter().map(|p| p.area).collect();
    areas.sort_by(f64::total_cmp);
    // The right half disc, the band round it out to radius 2, and the rest of the slot.
    let want = [FRAC_PI_2, FRAC_PI_2 * (4.0 - 1.0), 10.0 + FRAC_PI_2];
    assert_eq!(areas.len(), 3, "{areas:?}");
    for (got, want) in areas.iter().zip(want) {
        assert!((got - want).abs() < 1e-3, "{areas:?} against {want}");
    }
}

/// A line ending 2e-5 from a corner, next to a crossing there: the corner, where the side of the
/// square meets the long line, stays a cut of the long line, and the square stays a profile.
#[test]
fn profiles_crossing_next_to_a_corner_keeps_the_corner() {
    let mut sk = Sketch::new();
    let (a, b) = (sk.add_point(v(1.0, 0.0), None).unwrap(), sk.add_point(v(2.0, 0.0), None).unwrap());
    let (c, d) = (sk.add_point(v(2.0, 1.0), None).unwrap(), sk.add_point(v(1.0, 1.0), None).unwrap());
    // The square's base is part of a longer line, which its sides end on.
    sk.add_line(v(0.0, 0.0), v(3.0, 0.0), None, None, None).unwrap();
    for (p, q) in [(b, c), (c, d), (d, a)] {
        sk.add_line_pts(p, q, None).unwrap();
    }
    // A line hanging across the long one, 2e-5 from the square's corner (1, 0).
    sk.add_line(v(1.0 - 2e-5, -0.5), v(1.0 - 2e-5, 0.5), None, None, None).unwrap();
    let areas: Vec<f64> = find_profiles(&sk).iter().map(|p| p.area).collect();
    assert_eq!(areas.len(), 1, "{areas:?}");
    assert!(areas.iter().all(|x| (x - 1.0).abs() < 1e-9), "{areas:?}");
}

/// A line across a rectangle, and a stray line ending on it 1e-3 from where it crosses the
/// rectangle's side: both the crossing and that end cut the long line, and the rectangle is
/// split into its two halves.
#[test]
fn profiles_crossing_next_to_a_stray_end_still_splits() {
    let mut sk = Sketch::new();
    rect(&mut sk, [v(0.0, -1.0), v(1.0, -1.0), v(1.0, 1.0), v(0.0, 1.0)]);
    sk.add_line(v(-1.0, 0.0), v(2.0, 0.0), None, None, None).unwrap();
    sk.add_line(v(0.00099998, 0.0000099), v(0.3, 0.6), None, None, None).unwrap();
    let areas: Vec<f64> = find_profiles(&sk).iter().map(|p| p.area).collect();
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!(areas.iter().all(|x| (x - 1.0).abs() < 1e-9), "{areas:?}");
}

/// A line whose own end overshoots a crossing line by 2e-5, with a rectangle standing on it 1e-3
/// further on: the crossing next to that end gives way to the rectangle's corner, which still
/// cuts the line, and the rectangle stays a profile.
#[test]
fn profiles_crossing_next_to_an_overshooting_end_keeps_the_corner_beside_it() {
    let mut sk = Sketch::new();
    sk.add_line(v(-2e-5, 0.0), v(3.0, 0.0), None, None, None).unwrap();
    sk.add_line(v(0.0, -0.5), v(0.0, 0.5), None, None, None).unwrap();
    let x = 0.00099999;
    let p = [v(x, 0.0000099), v(x, 1.0), v(2.0, 1.0), v(2.0, 0.0)].map(|q| sk.add_point(q, None).unwrap());
    for w in p.windows(2) {
        sk.add_line_pts(w[0], w[1], None).unwrap();
    }
    let areas: Vec<f64> = find_profiles(&sk).iter().map(|p| p.area).collect();
    assert_eq!(areas.len(), 1, "{areas:?}");
    assert!(areas.iter().all(|a| (a - (2.0 - x)).abs() < 1e-4), "{areas:?}");
}

#[test]
fn zero_component_dimensions_keep_independent_rank() {
    for vertical in [false, true] {
        for value in [0.0, 0.5, 1.0] {
            let mut sk = Sketch::new();
            let q = sk.add_point(if vertical { v(10.0, 3.0) } else { v(3.0, 10.0) }, None).unwrap();
            let existing =
                if vertical { ConstraintKind::DistanceX { p: 0, q, value: 10.0 } } else { ConstraintKind::DistanceY { p: 0, q, value: 10.0 } };
            sk.add_constraint(existing, None).unwrap();
            assert_eq!(solve(&mut sk).dof, 1);
            let added = if vertical { ConstraintKind::DistanceY { p: 0, q, value } } else { ConstraintKind::DistanceX { p: 0, q, value } };
            let id = sk.add_constraint(added, None).unwrap();
            let report = solve(&mut sk);
            assert!(report.ok(), "{report:?}");
            assert_eq!(report.dof, 0, "{vertical}, {value}: {report:?}");
            assert!(!report.redundant.contains(&id), "{report:?}");
            let ci = sk.constraints.iter().position(|c| c.id == id).unwrap();
            assert!(determined_by(&sk, ci).is_empty());
            assert!(constraint_residual(&sk, ci).unwrap() < 1e-6);
        }
    }
}

/// A fillet as `sketch.fillet` makes it: `l1` from (10, 10) to (35, 10), the arc round
/// (35, 15) from (35, 10) to (40, 15), `l2` from (40, 15) to (40, 30); horizontal, vertical,
/// radius 5, tangent at both ends. Returns (l1, arc, l2, l1's far point, l2's far point).
fn filleted_corner() -> (Sketch, usize, usize, usize, usize, usize) {
    let mut sk = Sketch::new();
    let l1 = sk.add_line(v(10.0, 10.0), v(35.0, 10.0), None, None, None).unwrap();
    let CurveKind::Line { a: far1, b: ta } = sk.curves[l1].kind else { panic!() };
    let arc = sk.add_arc(v(35.0, 15.0), v(35.0, 10.0), v(40.0, 15.0), [None, Some(ta), None], None).unwrap();
    let CurveKind::Arc { b: tb, .. } = sk.curves[arc].kind else { panic!() };
    let l2 = sk.add_line(v(40.0, 15.0), v(40.0, 30.0), Some(tb), None, None).unwrap();
    let CurveKind::Line { b: far2, .. } = sk.curves[l2].kind else { panic!() };
    use ConstraintKind::*;
    sk.add_constraint(Horizontal { l: l1 }, None).unwrap();
    sk.add_constraint(Vertical { l: l2 }, None).unwrap();
    sk.add_constraint(Radius { c: arc, value: 5.0 }, None).unwrap();
    sk.add_constraint(Tangent { a: l1, b: arc }, None).unwrap();
    sk.add_constraint(Tangent { a: l2, b: arc }, None).unwrap();
    assert!(solve(&mut sk).ok());
    (sk, l1, arc, l2, far1, far2)
}

/// The arc's counter-clockwise sweep from its stored `a` to `b`, degrees.
fn sweep_deg(sk: &Sketch, arc: usize) -> f64 {
    let CurveKind::Arc { c, a, b } = sk.curves[arc].kind else { panic!() };
    let (c, a, b) = (sk.points[c].pos, sk.points[a].pos, sk.points[b].pos);
    ((b - c).angle() - (a - c).angle()).rem_euclid(2.0 * PI).to_degrees()
}

/// Each line leaves the arc at its touch point along the arc's travel (a smooth path, not a
/// line cutting back through the arc).
fn lines_leave_the_arc(sk: &Sketch, arc: usize, lines: [usize; 2]) -> bool {
    let CurveKind::Arc { c, a, b } = sk.curves[arc].kind else { panic!() };
    lines.iter().all(|&l| {
        let CurveKind::Line { a: la, b: lb } = sk.curves[l].kind else { panic!() };
        let (p, far) = if la == a || la == b { (la, lb) } else { (lb, la) };
        let outward = if p == b { 1.0 } else { -1.0 };
        (sk.points[p].pos - sk.points[c].pos).perp().dot(sk.points[far].pos - sk.points[p].pos) * outward > 1e-6
    })
}

#[test]
fn a_fillet_follows_its_corner_when_the_corner_mirrors() {
    // Pin the vertical line's far end to a point below the horizontal line: the corner mirrors.
    // The fillet is the quarter arc on the other side, not a line through its arc or a
    // three-quarter arc.
    let (mut sk, l1, arc, l2, _, far2) = filleted_corner();
    let q = sk.add_point(v(40.0, -20.0), None).unwrap();
    sk.points[q].fixed = true;
    sk.add_constraint(ConstraintKind::Coincident { p: far2, q }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert!((sweep_deg(&sk, arc) - 90.0).abs() < 1e-6, "sweep {}", sweep_deg(&sk, arc));
    assert!(lines_leave_the_arc(&sk, arc, [l1, l2]));
    assert!(sk.center(arc).unwrap().dist(v(35.0, 5.0)) < 1e-6, "{:?}", sk.center(arc));
    let (_, q1) = line_pts(&sk, l1);
    let (p2, _) = line_pts(&sk, l2);
    assert!(q1.dist(v(35.0, 10.0)) < 1e-6 && p2.dist(v(40.0, 5.0)) < 1e-6, "{q1:?} {p2:?}");
    // Dragged back up (a move against the positions before it), it mirrors again.
    sk.constraints.retain(|c| !matches!(c.kind, ConstraintKind::Coincident { .. }));
    let reference: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
    sk.points[far2].pos = v(40.0, 30.0);
    let rep = solve_with(&mut sk, &Hold { points: vec![far2], radii: Vec::new() }, Some(&reference), Analysis::Full, None);
    assert!(rep.ok(), "{rep:?}");
    assert!((sweep_deg(&sk, arc) - 90.0).abs() < 1e-6, "sweep {}", sweep_deg(&sk, arc));
    assert!(lines_leave_the_arc(&sk, arc, [l1, l2]));
    assert!(sk.center(arc).unwrap().dist(v(35.0, 15.0)) < 1e-6, "{:?}", sk.center(arc));
}

/// #39568: the corner above mirrors in two solves, and the first is given up. A driven angle is
/// read from a line at the end of the arc (from (60, 10)) to one at the far end of the vertical
/// line (from (60, -20)). Before, the lines point at 166.0° and 111.8°, so it reads 305.8°, chosen
/// that way round. The first solve moves only the far end, to (40, -20): 180° - 166.0° = 14.0°. The
/// second has the arc's end at (40, 5) as well: 180° - 194.0° = 346.0°. An angle left at the 14.0°
/// that was given up would have its lines swapped there and read 14.0°.
#[test]
fn a_driven_angle_above_half_a_turn_stays_when_a_corner_mirrors_in_two_solves() {
    let (mut sk, _, arc, _, _, far2) = filleted_corner();
    let CurveKind::Arc { b: tb, .. } = sk.curves[arc].kind else { panic!() };
    let [a, b] = [(v(60.0, 10.0), tb), (v(60.0, -20.0), far2)].map(|(from, to)| {
        let p = sk.add_point(from, None).unwrap();
        sk.points[p].fixed = true;
        sk.add_line_pts(p, to, None).unwrap()
    });
    let k = sk.constraints.len();
    sk.add_constraint(ConstraintKind::Angle { a, b, value: 305.8f64.to_radians(), flip: false }, None).unwrap();
    sk.constraints[k].driven = true;
    let reads = |sk: &Sketch| match sk.constraints[k].kind {
        ConstraintKind::Angle { a, b, value, .. } => (a, b, value.to_degrees()),
        _ => panic!("{:?}", sk.constraints[k]),
    };
    assert!(solve(&mut sk).ok());
    assert!((reads(&sk).2 - 305.838).abs() < 1e-3, "{:?}", reads(&sk));
    let q = sk.add_point(v(40.0, -20.0), None).unwrap();
    sk.points[q].fixed = true;
    sk.add_constraint(ConstraintKind::Coincident { p: far2, q }, None).unwrap();
    assert!(solve(&mut sk).ok());
    assert!(sk.points[tb].pos.dist(v(40.0, 5.0)) < 1e-6, "the corner mirrored: {:?}", sk.points[tb].pos);
    let (first, second, degrees) = reads(&sk);
    assert_eq!((first, second), (a, b), "its lines keep their order");
    assert!((degrees - 345.964).abs() < 1e-3, "{degrees}");
}

#[test]
fn a_midpoint_on_a_fillet_stays_satisfied_when_the_corner_mirrors() {
    // The fillet carries a point at its middle. When the corner mirrors, the arc is stored the
    // other way round (its ends swapped), which puts the middle at the opposite end of the
    // circle: the solve must either keep the point at the middle of the arc or fail.
    let (mut sk, _, arc, _, _, far2) = filleted_corner();
    let m = sk.add_point(v(38.0, 12.0), None).unwrap();
    let id = sk.add_constraint(ConstraintKind::Midpoint { p: m, l: arc }, None).unwrap();
    let q = sk.add_point(v(40.0, -20.0), None).unwrap();
    sk.points[q].fixed = true;
    sk.add_constraint(ConstraintKind::Coincident { p: far2, q }, None).unwrap();
    let rep = solve(&mut sk);
    let ci = sk.constraints.iter().position(|c| c.id == id).unwrap();
    let residual = constraint_residual(&sk, ci).unwrap();
    assert!(!rep.ok() || residual < 1e-6, "reported ok with the midpoint {residual} off: {rep:?}");
}

#[test]
fn a_midpoint_on_a_fillet_stays_satisfied_when_the_solve_swaps_its_ends() {
    // The corner of `a_fillet_the_solve_leaves_in_place_keeps_its_short_arc_against_a_mirrored_reference`
    // with a point at the arc's middle: judged against a mirrored reference the arc is swapped
    // after the solve. The point must end at the middle of the arc that stays, or the solve fails.
    let mut sk = Sketch::new();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let l1 = sk.add_line(v(10.0, 10.0), v(35.0, 10.0), None, None, None).unwrap();
    let CurveKind::Line { b: ta, .. } = sk.curves[l1].kind else { panic!() };
    let end = v(35.0 + 5.0 * s, 15.0 - 5.0 * s);
    let arc = sk.add_arc(v(35.0, 15.0), v(35.0, 10.0), end, [None, Some(ta), None], None).unwrap();
    let CurveKind::Arc { b: tb, .. } = sk.curves[arc].kind else { panic!() };
    let l2 = sk.add_line(end, end + v(10.0, 10.0), Some(tb), None, None).unwrap();
    sk.add_constraint(ConstraintKind::Radius { c: arc, value: 5.0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: l1, b: arc }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: l2, b: arc }, None).unwrap();
    for p in &mut sk.points {
        p.fixed = true;
    }
    let m = sk.add_point(v(37.0, 11.0), None).unwrap();
    let id = sk.add_constraint(ConstraintKind::Midpoint { p: m, l: arc }, None).unwrap();
    assert!(solve(&mut sk).ok());
    let mirrored: Vec<Vec2> = sk.points.iter().map(|p| v(80.0 - p.pos.x, p.pos.y)).collect();
    let rep = solve_with(&mut sk, &Hold::default(), Some(&mirrored), Analysis::Full, None);
    let ci = sk.constraints.iter().position(|c| c.id == id).unwrap();
    let residual = constraint_residual(&sk, ci).unwrap();
    assert!(!rep.ok() || residual < 1e-6, "reported ok with the midpoint {residual} off: {rep:?}");
}

#[test]
fn a_fillet_folded_through_flat_is_refused_like_a_fold() {
    // Without the horizontal and vertical, the second line turns about the corner: the arc
    // shrinks towards flat (the lines collinear) and the lines keep leaving it. Past flat the
    // only arc left is the loop the other way round; that step is refused as a fold and the
    // sketch stays where it was.
    let (mut sk, l1, arc, l2, _, far2) = filleted_corner();
    sk.constraints.retain(|c| !matches!(c.kind, ConstraintKind::Horizontal { .. } | ConstraintKind::Vertical { .. }));
    let hold = Hold { points: vec![far2], radii: Vec::new() };
    let mut refused = None;
    for step in 1..=16 {
        let t = step as f64 / 16.0 * PI;
        let reference: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
        // From straight up, round through the right towards straight down, 15 mm from the corner.
        sk.points[far2].pos = v(40.0, 10.0) + Vec2::from_angle(FRAC_PI_2 - t) * 15.0;
        let rep = solve_with(&mut sk, &hold, Some(&reference), Analysis::Full, None);
        if !rep.ok() {
            assert!(!rep.folded.is_empty(), "step {step}: {rep:?}");
            let stays = sk.points.iter().enumerate().filter(|(i, _)| *i != far2).all(|(i, p)| p.pos == reference[i]);
            assert!(stays, "step {step}: the sketch stays");
            refused = Some(step);
            break;
        }
        let sweep = sweep_deg(&sk, arc);
        assert!(sweep < 90.0 + 1e-6, "step {step}: sweep {sweep}");
        assert!(lines_leave_the_arc(&sk, arc, [l1, l2]), "step {step}: sweep {sweep}");
    }
    assert!(refused.is_some_and(|s| (7..=9).contains(&s)), "refused at {refused:?}");
}

/// A sketch's bounds reach a circle's and an arc's extremes, not only the points of their
/// polylines: a whole circle is one arc whose chords start at its start angle, and a circle of
/// radius 5 at (-300, 0) spans x from -305 exactly.
#[test]
fn bounds_reach_the_extremes_of_circles_and_arcs() {
    let mut sk = Sketch::new();
    sk.add_circle(v(-300.0, 0.0), 5.0, None, None).unwrap();
    let (lo, hi) = sk.bounds().unwrap();
    assert!(lo.dist(v(-305.0, -5.0)) < 1e-9 && hi.dist(v(-295.0, 5.0)) < 1e-9, "{lo:?} {hi:?}");
    // A quarter arc from (10, 0) to (0, 10) about the origin: its corners, no more.
    let mut sk = Sketch::new();
    sk.add_arc(v(0.0, 0.0), v(10.0, 0.0), v(0.0, 10.0), [None; 3], None).unwrap();
    let (lo, hi) = sk.bounds().unwrap();
    assert!(lo.dist(v(0.0, 0.0)) < 1e-9 && hi.dist(v(10.0, 10.0)) < 1e-9, "{lo:?} {hi:?}");
}

#[test]
fn spline_link_refresh_updates_degree_together_with_knots() {
    let mut sk = Sketch::default();
    let pts = vec![v(0., 0.), v(5., 10.), v(10., -5.), v(15., 0.)];
    let geometry = |degree, knots| LinkGeom::Spline {
        pts: pts.clone(),
        control: true,
        degree,
        periodic: false,
        nurbs: Some(Nurbs { knots, weights: Vec::new() }),
    };
    let id = sk
        .add_link(LinkKind::Project, LinkSource::SketchCurve { sketch: 1, curve: "s1".into() }, &[geometry(3, vec![0., 0., 0., 0., 1., 1., 1., 1.])])
        .unwrap();
    sk.update_link(&id, &[geometry(2, vec![0., 0., 0., 0.5, 1., 1., 1.])]).unwrap();
    let ci = sk.link_curves(&id)[0];
    let CurveKind::Spline { degree, nurbs: Some(nurbs), .. } = &sk.curves[ci].kind else { panic!("not an exact spline") };
    assert_eq!(*degree, 2);
    nurbs.check(4, *degree).unwrap();
}

#[test]
fn spline_link_refresh_keeps_small_control_and_knot_edits_at_large_coordinates() {
    let mut sk = Sketch::default();
    let mut controls = vec![v(100000., 0.), v(100005., 10.), v(100010., -5.), v(100015., 3.), v(100020., 0.)];
    let mut nurbs = Nurbs { knots: vec![0., 0., 0., 0., 0.3, 1., 1., 1., 1.], weights: vec![1e-20; 5] };
    let geometry = |controls: &Vec<Vec2>, nurbs: &Nurbs| LinkGeom::Spline {
        pts: controls.clone(),
        control: true,
        degree: 3,
        periodic: false,
        nurbs: Some(nurbs.clone()),
    };
    let id = sk.add_link(LinkKind::Project, LinkSource::SketchCurve { sketch: 1, curve: "s1".into() }, &[geometry(&controls, &nurbs)]).unwrap();
    let ci = sk.link_curves(&id)[0];
    let curve_id = sk.curves[ci].id.clone();
    for edit in 0..3 {
        match edit {
            0 => controls[1].y += 0.05,
            1 => nurbs.knots[4] += 5e-8,
            _ => nurbs.weights[1] *= 2.,
        }
        assert!(!sk.update_link(&id, &[geometry(&controls, &nurbs)]).unwrap());
        assert_eq!(sk.curves[ci].id, curve_id);
        let CurveKind::Spline { pts, nurbs: Some(actual), .. } = &sk.curves[ci].kind else { panic!("not a knotted spline") };
        let points: Vec<_> = pts.iter().map(|p| sk.point(*p).unwrap()).collect();
        assert_eq!(*actual, nurbs);
        assert_eq!(points, controls);
        for i in 0..=32 {
            let t = i as f64 / 32.;
            assert!(actual.point(&points, 3, t).unwrap().dist(nurbs.point(&controls, 3, t).unwrap()) < 1e-12);
        }
    }
}

#[test]
fn reversing_a_spline_preserves_a_narrow_end_knot() {
    let mut sk = Sketch::default();
    let controls = [v(0., 0.), v(1., 2.), v(2., -1.), v(3., 0.)];
    let nurbs = Nurbs { knots: vec![0., 0., 0., 1e-18, 1., 1., 1.], weights: vec![1., 2., 3., 1.] };
    nurbs.check(4, 2).unwrap();
    let pts = controls.iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
    let ci = sk
        .add_curve(CurveKind::Spline { pts, control: true, degree: 2, periodic: false, nurbs: Some(nurbs.clone()), handles: Vec::new() }, None)
        .unwrap();
    sk.reverse_spline(ci).unwrap();
    let CurveKind::Spline { pts, nurbs: Some(back), .. } = &sk.curves[ci].kind else { panic!("not an exact spline") };
    back.check(4, 2).unwrap();
    let reversed: Vec<_> = pts.iter().map(|p| sk.point(*p).unwrap()).collect();
    for t in [0., 0.1, 0.5, 0.9, 1.] {
        assert!(nurbs.point(&controls, 2, t).unwrap().dist(back.point(&reversed, 2, 1. - t).unwrap()) < 1e-12);
    }
    let source_spans = nurbs.segs(&controls, 2).unwrap();
    let back_spans = back.segs(&reversed, 2).unwrap();
    assert_eq!(source_spans.len(), 2);
    for (a, b) in source_spans.iter().zip(back_spans.iter().rev()) {
        for t in [0., 0.1, 0.5, 0.9, 1.] {
            assert!(a.point_at(t).dist(b.point_at(1. - t)) < 1e-12);
        }
    }
    sk.reverse_spline(ci).unwrap();
    let CurveKind::Spline { nurbs: Some(twice), .. } = &sk.curves[ci].kind else { panic!("not an exact spline") };
    assert_eq!(*twice, nurbs);
}

#[test]
fn reversing_a_spline_with_large_finite_knots_keeps_valid_geometry() {
    let nurbs = Nurbs { knots: vec![8e307, 8e307, 9e307, 1e308, 1e308], weights: vec![1., 2., 1.] };
    let points = [v(0., 0.), v(1., 1.), v(2., 0.)];
    nurbs.check(3, 1).unwrap();
    let back = nurbs.reversed();
    back.check(3, 1).unwrap();
    let reversed: Vec<_> = points.into_iter().rev().collect();
    let twice = back.reversed();
    assert_eq!(twice.knots.first(), nurbs.knots.first());
    assert_eq!(twice.knots.last(), nurbs.knots.last());
    for i in 0..=20 {
        let t = i as f64 / 20.;
        let source = nurbs.point(&points, 1, t).unwrap();
        assert!(source.dist(back.point(&reversed, 1, 1. - t).unwrap()) < 1e-12);
        assert!(source.dist(twice.point(&points, 1, t).unwrap()) < 1e-12);
    }
}

#[test]
fn collinear_nurbs_ranges_ignore_uniform_weight_scale() {
    let controls = [v(0., 0.), v(90., 0.), v(17., 0.), v(0., 0.)];
    let t = (978.0 - f64::sqrt(978.0 * 978.0 - 4.0 * 657.0 * 270.0)) / (2.0 * 657.0);
    let maximum = 270.0 * t - 489.0 * t * t + 219.0 * t * t * t;
    for scale in [1e-320, 1., 1e300] {
        let nurbs = Nurbs { knots: vec![0., 0., 0., 0., 1., 1., 1., 1.], weights: vec![scale; 4] };
        let [a, b] = nurbs.linear_image(&controls, 3, 1e-12).unwrap().unwrap();
        assert!(a.x <= 0. && a.x > -1e-8, "{a:?}");
        assert!(b.x >= maximum && b.x - maximum < 1e-8, "{b:?}");
        assert!((nurbs.point(&controls, 3, t).unwrap().x - maximum).abs() < 1e-12);
    }
    let tiny = [v(0., 0.), v(1e-4, 0.)];
    let nurbs = Nurbs { knots: vec![0., 0., 1., 1.], weights: vec![1e-320; 2] };
    let [a, b] = nurbs.linear_image(&tiny, 1, 1e-14).unwrap().unwrap();
    assert!(a.x <= 0. && b.x >= 1e-4 && b.x - a.x < 1.00001e-4);
}

#[test]
fn fit_splines_keep_their_spans_in_compact_control_form() {
    for periodic in [false, true] {
        for count in [4usize, 8, 168, 498, 500] {
            let mut points: Vec<Vec2> = (0..count)
                .map(|i| {
                    if periodic {
                        let a = std::f64::consts::TAU * i as f64 / (count - 1) as f64;
                        Vec2::new(10.0 * a.det_cos(), 7.0 * a.det_sin())
                    } else {
                        Vec2::new(0.01 * (i * i) as f64 + i as f64 * 0.1, (i as f64 * 0.37).det_sin() * 3.0)
                    }
                })
                .collect();
            if periodic {
                points[count - 1] = points[0];
            }
            let expected = crate::fit_beziers_mode(&points, periodic).unwrap();
            let curves = crate::Nurbs::from_fit_points(&points, periodic).unwrap();
            if count == 168 {
                assert_eq!(curves.len(), 1);
                assert_eq!(curves[0].0.len(), count + 2);
            }
            let mut actual = Vec::new();
            for (controls, nurbs) in curves {
                assert!(controls.len() <= crate::MAX_SPLINE_POINTS);
                actual.extend(nurbs.segs(&controls, 3).unwrap());
            }
            assert_eq!(actual.len(), expected.len(), "count={count}, periodic={periodic}");
            for (actual, [p0, p1, p2, p3]) in actual.into_iter().zip(expected) {
                let source = Seg2::Cubic { p0, p1, p2, p3 };
                for i in 0..=16 {
                    let t = f64::from(i) / 16.0;
                    assert!(
                        actual.derivative(t).dist(source.derivative(t)) < 1e-8,
                        "source tangent changed: count={count}, periodic={periodic}, t={t}"
                    );
                    assert!(actual.point_at(t).dist(source.point_at(t)) < 1e-8, "count={count}, periodic={periodic}, t={t}");
                }
            }
        }
    }
}

/// A control spline with its own knots and weights (a projected free-form edge): its exact pieces
/// are its knot spans, a rational quadratic's are conics, its points follow its knots, it reads
/// back from a saved design the same, and knots that don't fit it are refused.
#[test]
fn a_spline_with_its_own_knots_is_its_spans_exactly() {
    let mut sk = Sketch::new();
    // Two cubic Béziers end to end (the joint knot three times), the second twice as long in
    // parameter: (0,0) (1,2) (2,2) (3,0) then (3,0) (4,-2) (5,-2) (6,0).
    let ctrl = [v(0.0, 0.0), v(1.0, 2.0), v(2.0, 2.0), v(3.0, 0.0), v(4.0, -2.0), v(5.0, -2.0), v(6.0, 0.0)];
    let nurbs = Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 3.0, 3.0, 3.0, 3.0], weights: Vec::new() };
    let pts: Vec<usize> = ctrl.iter().map(|q| sk.add_point(*q, None).unwrap()).collect();
    let kind = CurveKind::Spline { pts: pts.clone(), control: true, degree: 3, periodic: false, nurbs: Some(nurbs.clone()), handles: Vec::new() };
    let s = sk.add_curve(kind.clone(), None).unwrap();
    let pieces = sk.exact_pieces(s);
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    let Seg2::Cubic { p0, p1, p2, p3 } = pieces[1] else { panic!("{:?}", pieces[1]) };
    for (got, want) in [(p0, ctrl[3]), (p1, ctrl[4]), (p2, ctrl[5]), (p3, ctrl[6])] {
        assert!(got.dist(want) < 1e-12, "{got:?} {want:?}");
    }
    // t runs over the knots: a third of the way is the joint, where the uniform spline over the
    // same points would not be.
    assert!(nurbs.point(&ctrl, 3, 1.0 / 3.0).unwrap().dist(ctrl[3]) < 1e-12);
    assert!(crate::curves::spline_point(&ctrl, true, 3, 1.0 / 3.0).dist(ctrl[3]) > 1e-3);
    let back = nurbs.reversed();
    let rev: Vec<Vec2> = ctrl.iter().rev().copied().collect();
    for k in 0..=12 {
        let t = k as f64 / 12.0;
        assert!(nurbs.point(&ctrl, 3, t).unwrap().dist(back.point(&rev, 3, 1.0 - t).unwrap()) < 1e-12, "t={t}");
    }
    let poly = sk.polyline(s);
    assert!(poly.first().unwrap().dist(ctrl[0]) < 1e-12 && poly.last().unwrap().dist(ctrl[6]) < 1e-12);
    // Saved and read back: the same curve.
    let json = serde_json::to_string(&kind).unwrap();
    assert_eq!(serde_json::from_str::<CurveKind>(&json).unwrap(), kind);
    // A quarter circle of radius 2 as a rational quadratic: one conic, its middle point on the circle.
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let quarter = Nurbs { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], weights: vec![1.0, w, 1.0] };
    let arc = [v(2.0, 0.0), v(2.0, 2.0), v(0.0, 2.0)];
    let [Seg2::Conic { w: cw, .. }] = quarter.segs(&arc, 2).unwrap()[..] else { panic!("conic") };
    assert!((cw - w).abs() < 1e-12);
    assert!((quarter.point(&arc, 2, 0.5).unwrap().len() - 2.0).abs() < 1e-12);
    // Chords follow every knot span, however short: here the middle one, a millionth of the domain, is
    // a loop 40 mm high that even steps over the whole domain step over.
    let short = Nurbs { knots: vec![0.0, 0.0, 0.0, 0.5, 0.5, 0.500_001, 0.500_001, 1.0, 1.0, 1.0], weights: vec![1.0, 2.0, 1.0, 3.0, 1.0, 2.0, 1.0] };
    let loops = [v(0.0, 0.0), v(5.0, 1.0), v(10.0, 0.0), v(15.0, 40.0), v(20.0, 0.0), v(25.0, 1.0), v(30.0, 0.0)];
    let top = short.point(&loops, 2, 0.500_000_5).unwrap();
    assert!((top.y - 30.0).abs() < 1e-3, "{top:?}");
    assert!((0..=1000).all(|i| short.point(&loops, 2, f64::from(i) / 1000.0).unwrap().y < 1.0), "stepped over");
    let (points, left) = short.chords(&loops, 2, 0.01).unwrap();
    assert!(left > 0.0 && left <= 0.01, "{left}");
    let high = points.iter().map(|p| p.y).fold(0.0, f64::max);
    assert!((high - 30.0).abs() < 0.01, "{high}");
    assert!(points.first().unwrap().dist(loops[0]) < 1e-12 && points.last().unwrap().dist(loops[6]) < 1e-12);
    // Knots that don't fit: the wrong count, not clamped, decreasing, not finite, an interior knot
    // past the degree, a weight that isn't positive; and knots on a fit spline.
    let bad = [
        Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0], weights: Vec::new() },
        Nurbs { knots: vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 3.0, 3.0, 3.0, 3.0], weights: Vec::new() },
        Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 2.0, 1.0, 1.0, 3.0, 3.0, 3.0, 3.0], weights: Vec::new() },
        Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, f64::NAN, 1.0, 1.0, 3.0, 3.0, 3.0, 3.0], weights: Vec::new() },
        Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 3.0, 3.0, 3.0, 3.0], weights: Vec::new() },
        Nurbs { knots: nurbs.knots.clone(), weights: vec![1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0] },
    ];
    for (i, k) in bad.iter().enumerate() {
        assert!(k.check(ctrl.len(), 3).is_err(), "{i}");
        assert!(
            sk.add_curve(
                CurveKind::Spline { pts: pts.clone(), control: true, degree: 3, periodic: false, nurbs: Some(k.clone()), handles: Vec::new() },
                None,
            )
            .is_err(),
            "{i}"
        );
        assert!(k.point(&ctrl, 3, 0.5).is_none() && k.segs(&ctrl, 3).is_none() && k.polyline(&ctrl, 3).is_empty(), "{i}");
        assert!(k.chords(&ctrl, 3, 0.01).is_none(), "{i}");
    }
    let fourfold = Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 3.0, 3.0, 3.0, 3.0], weights: Vec::new() };
    assert!(fourfold.check(8, 3).is_err());
    assert!(
        sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: Some(nurbs), handles: Vec::new() }, None).is_err()
    );
}

/// T-4688: a projected rim the kernel carries as a rational cubic (an ellipse's quarters raised
/// from conics, each joint knot three times) is its conics exactly, one a span, not 24 chords a
/// span: an extrusion of the chords had a flat wall each (11,522 faces, 144 s). A rational cubic
/// that is not a raised conic is its rational cubic spans (#34064).
#[test]
fn a_rational_cubic_raised_from_conics_is_its_conics() {
    let mut sk = Sketch::new();
    let w = std::f64::consts::FRAC_1_SQRT_2;
    // Two quarters of the ellipse of semi-axes 5 and 2 about (9, 1), each the conic (a, apex, b)
    // of middle weight w, raised to a cubic in homogeneous points.
    let (c, a, b) = (v(9.0, 1.0), v(5.0, 0.0), v(0.0, 2.0));
    let quarters = [[c + a, c + a + b, c + b], [c + b, c + b - a, c - a]];
    let mut ctrl = Vec::new();
    let mut weights = Vec::new();
    for (k, [p0, p1, p2]) in quarters.iter().enumerate() {
        let h = [(*p0, 1.0), (*p1, w), (*p2, 1.0)];
        let raised = [h[0], blend(h[0], h[1], 2.0 / 3.0), blend(h[1], h[2], 1.0 / 3.0), h[2]];
        for (i, (p, wt)) in raised.iter().enumerate() {
            if k == 1 && i == 0 {
                continue; // the joint, shared
            }
            ctrl.push(*p);
            weights.push(*wt);
        }
    }
    fn blend((p, wp): (Vec2, f64), (q, wq): (Vec2, f64), t: f64) -> (Vec2, f64) {
        let wt = wp * (1.0 - t) + wq * t;
        ((p * (wp * (1.0 - t)) + q * (wq * t)) * (1.0 / wt), wt)
    }
    let nurbs = Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0], weights };
    let pts: Vec<usize> = ctrl.iter().map(|q| sk.add_point(*q, None).unwrap()).collect();
    let s = sk
        .add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: Some(nurbs.clone()), handles: Vec::new() }, None)
        .unwrap();
    let pieces = sk.exact_pieces(s);
    assert_eq!(pieces.len(), 2, "one conic a span: {pieces:?}");
    for (piece, [p0, p1, p2]) in pieces.iter().zip(&quarters) {
        let Seg2::Conic { a, apex, b, w: cw } = *piece else { panic!("{piece:?}") };
        for (got, want) in [(a, *p0), (apex, *p1), (b, *p2)] {
            assert!(got.dist(want) < 1e-12, "{got:?} {want:?}");
        }
        assert!((cw - w).abs() < 1e-12, "{cw}");
    }
    // Every point of the spline lies on the ellipse.
    for k in 0..=40 {
        let q = nurbs.point(&ctrl, 3, k as f64 / 40.0).unwrap() - c;
        assert!(((q.x / 5.0).det_powi(2) + (q.y / 2.0).det_powi(2) - 1.0).abs() < 1e-12, "{k}");
    }
    // One weight moved: a cubic no conic was raised to. Its first span is a rational cubic and
    // its second, untouched, still the raised conic; each piece's point at t is the spline's at
    // (k + t) / 2, the knot 0.5 between the spans.
    let mut bent = nurbs.clone();
    bent.weights[1] *= 1.01;
    let pieces = bent.segs(&ctrl, 3).unwrap();
    assert!(matches!(pieces.as_slice(), [Seg2::Rational { n: 3, .. }, Seg2::Conic { .. }]), "{pieces:?}");
    for (k, piece) in pieces.iter().enumerate() {
        for i in 0..=8 {
            let t = i as f64 / 8.0;
            let want = bent.point(&ctrl, 3, (k as f64 + t) / 2.0).unwrap();
            assert!(piece.point_at(t).dist(want) < 1e-12, "{k} {t}");
        }
    }
}

/// #34064 (review): a span is read as the conic it was raised from only where each of its points
/// is, against that point's own weight. The first span here, controls (0, 0), (10, 10),
/// (10, 10), (1, 0) with weights 2·10⁻¹², 1, 1, 2·10⁻¹², misses the conic its first three
/// points give by 2·10⁻¹² in x at its last point (the lowered `Q₂ = 3 P₂ − 2 Q₁` has x
/// `30 − 2 · 15 = 0` and weight `3 − 2 · (3 − 2·10⁻¹²) / 2 = 2·10⁻¹²`, P₃ has x 2·10⁻¹²): all of
/// that point's weight, so read as the conic it ended at (0, 0), not (1, 0). Both spans are
/// rational cubics, meeting at (1, 0), each piece's point at t the spline's at (k + t) / 2.
#[test]
fn a_span_is_its_conic_only_where_each_of_its_points_is() {
    let ctrl = [v(0.0, 0.0), v(10.0, 10.0), v(10.0, 10.0), v(1.0, 0.0), v(2.0, 2.0), v(3.0, 2.0), v(4.0, 0.0)];
    let knots = vec![0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0];
    let nurbs = Nurbs { knots, weights: vec![2e-12, 1.0, 1.0, 2e-12, 1.0, 0.5, 1.0] };
    let pieces = nurbs.segs(&ctrl, 3).unwrap();
    assert!(matches!(pieces[..], [Seg2::Rational { n: 3, .. }, Seg2::Rational { n: 3, .. }]), "{pieces:?}");
    assert!(pieces[0].end().dist(v(1.0, 0.0)) < 1e-12 && pieces[1].start().dist(v(1.0, 0.0)) < 1e-12, "{pieces:?}");
    for (k, piece) in pieces.iter().enumerate() {
        for i in 0..=8 {
            let t = f64::from(i) / 8.0;
            let want = nurbs.point(&ctrl, 3, (k as f64 + t) / 2.0).unwrap();
            assert!(piece.point_at(t).dist(want) < 1e-9, "{k} {t}: {:?} {want:?}", piece.point_at(t));
        }
    }
}

/// #34064 (review): half an ellipse is a conic whose middle weight is 0 (its end tangents are
/// parallel and meet nowhere), so raised to a cubic it stays the rational cubic it is: controls
/// (1, 0), (1, 2), (−1, 2), (−1, 0) with weights 1, 1/3, 1/3, 1 are the upper unit half circle. So
/// does one whose middle weight, 10⁻¹⁰, is below what a profile's conic holds: apex (0, 10¹⁰),
/// raised to inner weights (1 + 2·10⁻¹⁰)/3 and points (±1, 2)/(1 + 2·10⁻¹⁰), within 10⁻⁹ of that
/// circle. A saved spline's stays chords. A quarter circle is still its conic.
#[test]
fn a_raised_half_circle_is_its_rational_cubic() {
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    for middle in [0.0, 1e-10] {
        let (w, k) = ((1.0 + 2.0 * middle) / 3.0, 1.0 / (1.0 + 2.0 * middle));
        let ctrl = [v(1.0, 0.0), v(k, 2.0 * k), v(-k, 2.0 * k), v(-1.0, 0.0)];
        let half = Nurbs { knots: knots.clone(), weights: vec![1.0, w, w, 1.0] };
        let pieces = half.segs(&ctrl, 3).unwrap();
        let [piece @ Seg2::Rational { n: 3, .. }] = pieces[..] else { panic!("{pieces:?}") };
        for i in 0..=16 {
            let q = piece.point_at(f64::from(i) / 16.0);
            assert!((q.len() - 1.0).abs() < 1e-9 && q.y > -1e-12, "{middle} {i}: {q:?}");
        }
    }
    let half = Nurbs { knots: knots.clone(), weights: vec![1.0, 1.0 / 3.0, 1.0 / 3.0, 1.0] };
    assert_eq!(half.segs_as(&[v(1.0, 0.0), v(1.0, 2.0), v(-1.0, 2.0), v(-1.0, 0.0)], 3, true), None);
    let m = 2.0 * std::f64::consts::FRAC_1_SQRT_2;
    let quarter = Nurbs { knots, weights: vec![1.0, (1.0 + m) / 3.0, (1.0 + m) / 3.0, 1.0] };
    let ctrl = [v(1.0, 0.0), v(1.0, m / (1.0 + m)), v(m / (1.0 + m), 1.0), v(0.0, 1.0)];
    let pieces = quarter.segs(&ctrl, 3).unwrap();
    assert!(matches!(pieces[..], [Seg2::Conic { .. }]), "{pieces:?}");
}

/// #34064 (review): a weighted spline of one span that ends where it starts is two rational
/// pieces, as a segment of a profile ends apart from its start: controls (0, 0), (20, 20),
/// (−20, 20), (0, 0) with weights 1, 2, 2, 1 split at t = ½, the point (0, 120/7), each half's point
/// at t the spline's at (k + t) / 2. Its one region has the area `(4800/7)(3 − 4J)`, `J = (2/√21)
/// ln((5 + √21)/2)`: `k = 1 + 3v`, `v = t(1 − t)`, `y = 120 v / k` and `x = (1 − 2t) y`, so
/// `½ ∮ (x y′ − y x′) dt = ∫ y² dt = 1600 ∫ (1 − 1/k)² dt = 1600 (1 − 2J + 2(1 + J)/7)`.
#[test]
fn a_closed_weighted_span_is_two_pieces() {
    let ctrl = [v(0.0, 0.0), v(20.0, 20.0), v(-20.0, 20.0), v(0.0, 0.0)];
    let drop = Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], weights: vec![1.0, 2.0, 2.0, 1.0] };
    let pieces = drop.segs(&ctrl, 3).unwrap();
    let [a @ Seg2::Rational { n: 3, .. }, b @ Seg2::Rational { n: 3, .. }] = pieces[..] else { panic!("{pieces:?}") };
    assert_eq!(a.end(), b.start());
    assert!(a.end().dist(v(0.0, 120.0 / 7.0)) < 1e-12, "{a:?}");
    for (k, piece) in pieces.iter().enumerate() {
        for i in 0..=8 {
            let t = f64::from(i) / 8.0;
            let want = drop.point(&ctrl, 3, (k as f64 + t) / 2.0).unwrap();
            assert!(piece.point_at(t).dist(want) < 1e-12, "{k} {t}");
        }
    }
    let mut sk = Sketch::new();
    let start = sk.add_point(ctrl[0], None).unwrap();
    let inner: Vec<usize> = ctrl[1..3].iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
    let pts = vec![start, inner[0], inner[1], start];
    sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: Some(drop), handles: Vec::new() }, None).unwrap();
    let profiles = find_profiles(&sk);
    let [profile] = &profiles[..] else { panic!("{} profiles", profiles.len()) };
    assert_eq!(profile.region.outer.segs.len(), 2);
    let r = 21f64.sqrt();
    let want = 4800.0 / 7.0 * (3.0 - 8.0 / r * ((5.0 + r) / 2.0).det_ln());
    assert!((profile.region.area() - want).abs() < 1e-9 * want, "{} {want}", profile.region.area());
}

/// #34064 (review): a weighted spline of one span that also passes its own end in the middle, a
/// figure of eight: the quintic over (0, 0), (10, 10), (10, −10), (−10, 10), (−10, −10), (0, 0) with
/// weights 1, 2, 1, 1, 2, 1, which turns into itself about (0, 0), so t = ½ is there. Split there
/// alone, each half still ended where it starts. It is four pieces, two a round, joined end to end,
/// the first and the last end the spline's own.
#[test]
fn a_weighted_span_through_its_own_end_is_two_pieces_a_round() {
    let ctrl = [v(0.0, 0.0), v(10.0, 10.0), v(10.0, -10.0), v(-10.0, 10.0), v(-10.0, -10.0), v(0.0, 0.0)];
    let eight = Nurbs { knots: [[0.0; 6], [1.0; 6]].concat(), weights: vec![1.0, 2.0, 1.0, 1.0, 2.0, 1.0] };
    let pieces = eight.segs(&ctrl, 5).unwrap();
    assert_eq!(pieces.len(), 4, "{pieces:?}");
    assert!(pieces.iter().all(|s| matches!(s, Seg2::Rational { n: 5, .. }) && s.start().dist(s.end()) > 1.0), "{pieces:?}");
    assert!(pieces.windows(2).all(|w| w[0].end().dist(w[1].start()) < 1e-14), "{pieces:?}");
    assert!(pieces[1].end().dist(v(0.0, 0.0)) < 1e-14, "{pieces:?}");
    assert_eq!((pieces[0].start(), pieces[3].end()), (ctrl[0], ctrl[5]));
}

/// #34064, with the pieces `sketch.inspect` gives of a profile (#27924): the cubic of
/// `a_weighted_span_that_crosses_itself_bounds_its_loop_and_the_region_beside_it`, its ends joined by a
/// line, passes (15, 8) at `t = (1 ∓ √(23/27)) / 2`. Its round is one piece from the one parameter to the
/// other, though it is two segments of the region, and the region beside it has the spline's two
/// ends. A closed drop whose end weights are 1 and 8, two pieces split at t = 1/3, is one piece from 0 to 1.
#[test]
fn the_pieces_of_a_weighted_spline_have_its_own_parameters() {
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let drawn = |ctrl: [Vec2; 4], weights: Vec<f64>| {
        let mut sk = Sketch::new();
        let pts: Vec<usize> = ctrl.iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
        let (first, last) = (pts[0], pts[3]);
        let nurbs = Some(Nurbs { knots: knots.clone(), weights });
        sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs, handles: Vec::new() }, Some("s1")).unwrap();
        if ctrl[0] != ctrl[3] {
            sk.add_line_pts(last, first, Some("l1")).unwrap();
        }
        sk
    };
    let of_the_spline = |sk: &Sketch, p: &Profile| -> Vec<(Vec2, Vec2, [f64; 2])> {
        let mut all: Vec<_> = p.outer_pieces(sk).unwrap().into_iter().filter(|q| q.curve == "s1").map(|q| (q.start, q.end, q.params)).collect();
        // the way the spline runs
        for q in all.iter_mut().filter(|q| q.2[0] > q.2[1]) {
            *q = (q.1, q.0, [q.2[1], q.2[0]]);
        }
        all.sort_by(|a, b| a.2[0].total_cmp(&b.2[0]));
        all
    };

    let eye = drawn([v(0.0, 0.0), v(80.0, 40.0), v(-50.0, 40.0), v(30.0, 0.0)], vec![1.0, 2.0, 2.0, 1.0]);
    let (s, at) = (0.5 * (1.0 - (23.0f64 / 27.0).sqrt()), v(15.0, 8.0));
    let profiles = by_area(&eye);
    let [beside, round] = &profiles[..] else { panic!("{} profiles", profiles.len()) };
    let is = |got: &[(Vec2, Vec2, [f64; 2])], want: &[(Vec2, Vec2, [f64; 2])]| {
        assert_eq!(got.len(), want.len(), "{got:?}");
        for (g, w) in got.iter().zip(want) {
            assert!(g.0.dist(w.0) < 1e-5 && g.1.dist(w.1) < 1e-5, "{got:?}");
            assert!((g.2[0] - w.2[0]).abs() < 1e-6 && (g.2[1] - w.2[1]).abs() < 1e-6, "{got:?}");
        }
    };
    is(&of_the_spline(&eye, round), &[(at, at, [s, 1.0 - s])]);
    is(&of_the_spline(&eye, beside), &[(v(0.0, 0.0), at, [0.0, s]), (at, v(30.0, 0.0), [1.0 - s, 1.0])]);

    let o = v(0.0, 0.0);
    let drop = drawn([o, v(20.0, 20.0), v(-20.0, 20.0), o], vec![1.0, 2.0, 4.0, 8.0]);
    let profiles = find_profiles(&drop);
    let [whole] = &profiles[..] else { panic!("{} profiles", profiles.len()) };
    assert_eq!(whole.region.outer.segs.len(), 2);
    is(&of_the_spline(&drop, whole), &[(o, o, [0.0, 1.0])]);
}

/// The product of two polynomials given by their coefficients, lowest first.
fn times(a: &[f64], b: &[f64]) -> Vec<f64> {
    let mut out = vec![0.0; a.len() + b.len() - 1];
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            out[i + j] += x * y;
        }
    }
    out
}

/// `k` times the product of the polynomials `factors`.
fn product(k: f64, factors: &[&[f64]]) -> Vec<f64> {
    factors.iter().fold(vec![k], |out, f| times(&out, f))
}

/// The control points of the polynomial curve of degree `n` with these coefficients:
/// `c_i = Σ_j C(i, j) / C(n, j) a_j`.
fn controls_of(n: usize, x: &[f64], y: &[f64]) -> Vec<Vec2> {
    let choose = |n: usize, k: usize| (0..k).fold(1.0, |c, i| c * (n - i) as f64 / (i + 1) as f64);
    let at = |a: &[f64], i: usize| (0..=i).map(|j| choose(i, j) / choose(n, j) * a.get(j).copied().unwrap_or(0.0)).sum::<f64>();
    (0..=n).map(|i| v(at(x, i), at(y, i))).collect()
}

/// A spline of `ctrl` in spans of the `degree`, each full: its inner knots have the multiplicity
/// `degree`. Its weights are `ratioⁱ`, which draw the same curve as weights 1 (each span's parameter
/// runs along it unevenly), so its areas are the plain curve's.
fn spans_of(ctrl: &[Vec2], degree: usize, ratio: f64) -> Nurbs {
    let spans = (ctrl.len() - 1) / degree;
    let mut knots = vec![0.0; degree + 1];
    (1..spans).for_each(|k| knots.extend(vec![k as f64; degree]));
    knots.extend(vec![spans as f64; degree + 1]);
    Nurbs { knots, weights: (0..ctrl.len()).map(|i| ratio.det_powi(i as i32)).collect() }
}

/// Adds a spline of these control points (plain without `nurbs`), and a line from its end to its
/// start where these lie apart.
fn add_spline(sk: &mut Sketch, ctrl: &[Vec2], degree: usize, nurbs: Option<Nurbs>) {
    let mut pts: Vec<usize> = Vec::new();
    let closed = ctrl[0].dist(ctrl[ctrl.len() - 1]) < 1e-9;
    let count = ctrl.len() - usize::from(closed);
    pts.extend(ctrl[..count].iter().map(|p| sk.add_point(*p, None).unwrap()));
    let (start, end) = (pts[0], pts[count - 1]);
    if closed {
        pts.push(start);
    }
    sk.add_curve(CurveKind::Spline { pts, control: true, degree: degree as u8, periodic: false, nurbs, handles: Vec::new() }, None).unwrap();
    if !closed {
        sk.add_curve(CurveKind::Line { a: end, b: start }, None).unwrap();
    }
}

/// The profiles of a sketch with that spline alone, by area.
fn regions_of_spline(ctrl: &[Vec2], degree: usize, nurbs: Nurbs) -> Vec<Profile> {
    let mut sk = Sketch::new();
    add_spline(&mut sk, ctrl, degree, Some(nurbs));
    by_area(&sk)
}

fn by_area(sk: &Sketch) -> Vec<Profile> {
    let mut profiles = find_profiles(sk);
    profiles.sort_by(|a, b| a.region.area().total_cmp(&b.region.area()));
    profiles
}

/// Checks the regions of the curve with those controls against `areas` (rising): with weights `2ⁱ`
/// and `0.4ⁱ`, drawn both ways, as given, and turned by 37° at a tenth of the size, ten times it
/// and a hundred times it. Each is bounded by the curve itself, not by chords of it: the only
/// lines are the `lines` drawn, and each segment ends apart from its start.
fn check_regions_of_spline(ctrl: &[Vec2], degree: usize, areas: &[f64], lines: usize) {
    let (sin, cos) = (37f64.to_radians().det_sin(), 37f64.to_radians().det_cos());
    for (size, turned) in [(1.0, false), (0.1, true), (10.0, true), (100.0, true)] {
        for backwards in [false, true] {
            let mut placed: Vec<Vec2> =
                ctrl.iter().map(|p| if turned { v(cos * p.x - sin * p.y, sin * p.x + cos * p.y) } else { *p } * size).collect();
            if backwards {
                placed.reverse();
            }
            for ratio in [2.0, 0.4] {
                let case = format!("size {size}, backwards {backwards}, weights {ratio}^i");
                let profiles = regions_of_spline(&placed, degree, spans_of(&placed, degree, ratio));
                let got: Vec<f64> = profiles.iter().map(|p| p.region.area() / (size * size)).collect();
                assert_eq!(got.len(), areas.len(), "{case}: {got:?}");
                for (g, want) in got.iter().zip(areas) {
                    assert!((g - want).abs() < 1e-6 * want, "{case}: {got:?} against {areas:?}");
                }
                assert!(profiles.iter().all(|p| p.region.holes.is_empty()), "{case}");
                let segs = || profiles.iter().flat_map(|p| &p.region.outer.segs);
                assert_eq!(segs().filter(|s| matches!(s, Seg2::Line { .. })).count(), lines, "{case}: chords");
                assert!(segs().count() <= 4 * areas.len(), "{case}: {} segments", segs().count());
                assert!(segs().all(|s| s.start().dist(s.end()) > 1e-3 * size), "{case}: a closed segment");
            }
        }
    }
}

/// The curve `(1, 0.2) b + (−0.6, 2.2) t b`, `b = k t (t − r₁) (t − r₂) …`, is at the origin at each
/// root and nowhere else, and its direction from there turns one way by less than half a turn, so it
/// has no other crossing. Between two roots it closes a round of the area
/// `½ |∫ (x y′ − y x′) dt| = ½ (1 · 2.2 + 0.2 · 0.6) ∫ b² dt`, as `x y′ − y x′` of `f b` and `g b` is
/// `(f g′ − g f′) b²`. Gives the control points and the rounds' areas, rising; the integral is
/// the difference of the antiderivative of `b²`.
fn rounds(k: f64, roots: &[f64], closed: bool) -> (Vec<Vec2>, Vec<f64>) {
    let mut b = product(k, &[&[0.0, 1.0]]);
    roots.iter().for_each(|r| b = times(&b, &[-r, 1.0]));
    if closed {
        b = times(&b, &[-1.0, 1.0]);
    }
    let ctrl = {
        let mut ctrl = controls_of(b.len(), &times(&b, &[1.0, -0.6]), &times(&b, &[0.2, 2.2]));
        let last = ctrl.len() - 1;
        if closed {
            assert!(ctrl[last].len() < 1e-9 * k, "{ctrl:?}");
            ctrl[last] = ctrl[0];
        }
        ctrl
    };
    let square = times(&b, &b);
    let upto = |t: f64| square.iter().rev().enumerate().fold(0.0, |s, (i, a)| s * t + a / (square.len() - i) as f64) * t;
    let mut at = vec![0.0];
    at.extend(roots);
    if closed {
        at.push(1.0);
    }
    let mut areas: Vec<f64> = at.windows(2).map(|w| 0.5 * 2.32 * (upto(w[1]) - upto(w[0]))).collect();
    areas.sort_by(f64::total_cmp);
    (ctrl, areas)
}

/// #34064 (review): a closed weighted span that passes its own end inside itself bounds one region
/// a round, wherever on it that is. Its parameter there was looked for along the whole
/// span, which names one pass only: of the quintic through its end at t = ¼ and 0.7 a sketch
/// lost two of three regions. The areas ([`rounds`], `1.16 k² ∫ Π (t − rᵢ)² dt`) in numbers: 22.0971,
/// 57.1147 and 94.2704 for that one with k = 1500.
#[test]
fn a_span_through_its_own_end_bounds_a_region_a_round() {
    let (ctrl, areas) = rounds(1500.0, &[0.25, 0.7], true);
    for (got, want) in areas.iter().zip([22.0971, 57.1147, 94.2704]) {
        assert!((got - want).abs() < 1e-3, "{areas:?}");
    }
    check_regions_of_spline(&ctrl, 5, &areas, 0);
    for (k, roots) in [(300.0, vec![0.3]), (300.0, vec![0.35]), (300.0, vec![0.5]), (1500.0, vec![0.3, 0.5])] {
        let (ctrl, areas) = rounds(k, &roots, true);
        check_regions_of_spline(&ctrl, ctrl.len() - 1, &areas, 0);
    }
}

/// #34064 (review): a closed weighted span with no such pass is one region, bounded by the span
/// itself and not by chords of it, drawn either way round: `b = 300 t (1 − t)` closes `1.16 · 300² / 30 =
/// 3480`. So is a spline whose start lies on it further along, a loop with a tail: `b = 100 t (t −
/// 0.6)` closes `1.16 · 100² · 0.6⁵ / 30 = 30.06720`, and the tail bounds nothing.
#[test]
fn a_loop_that_ends_on_itself_is_drawn_exactly_both_ways_round() {
    let (ctrl, areas) = rounds(300.0, &[], true);
    assert!((areas[0] - 3480.0).abs() < 1e-8, "{areas:?}");
    check_regions_of_spline(&ctrl, 3, &areas, 0);

    let (ctrl, areas) = rounds(100.0, &[0.6], false);
    assert!((areas[0] - 30.0672).abs() < 1e-8, "{areas:?}");
    for backwards in [false, true] {
        let mut ctrl = ctrl.clone();
        if backwards {
            ctrl.reverse();
        }
        for ratio in [2.0, 0.4] {
            let mut sk = Sketch::new();
            let pts = ctrl.iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
            let nurbs = Some(spans_of(&ctrl, 3, ratio));
            sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs, handles: Vec::new() }, None).unwrap();
            let profiles = find_profiles(&sk);
            let [profile] = &profiles[..] else { panic!("{backwards} {ratio}: {} profiles", profiles.len()) };
            assert!((profile.region.area() - areas[0]).abs() < 1e-6 * areas[0], "{backwards} {ratio}: {}", profile.region.area());
            assert!(profile.region.outer.segs.len() <= 2, "{backwards} {ratio}: chords");
        }
    }
}

/// #34064 (review): an open weighted span that crosses itself, closed by a line, bounds its loop and the
/// region between its two tails and the line. The cubic (0, 0), (80, 40), (−50, 40), (30, 0) has,
/// with `u = 1 − 2t`, `y = 30 (1 − u²)` and `x = 15 + u (37.5 − 52.5 u²)`, so it crosses itself at
/// `u² = 5/7`, the point (15, 60/7). The integral of `y dx` from `−u` to `u` is `F(u) = 60 (37.5 u −
/// 65 u³ + 31.5 u⁵)`: the loop is `F(√(5/7)) = (3000/7) √(5/7) = 362.20897` and the other region that
/// less `F(1) = 240`: 122.20897. As two spans cut at t = ½ (the points of de Casteljau's halves),
/// the crossing lies between the two.
#[test]
fn an_open_span_that_crosses_itself_bounds_its_loop_and_the_region_beside_it() {
    let ctrl = [v(0.0, 0.0), v(80.0, 40.0), v(-50.0, 40.0), v(30.0, 0.0)];
    let round = 3000.0 / 7.0 * (5.0f64 / 7.0).sqrt();
    let areas = [round - 240.0, round];
    check_regions_of_spline(&ctrl, 3, &areas, 1);
    let halves = [v(0.0, 0.0), v(40.0, 20.0), v(27.5, 30.0), v(15.0, 30.0), v(2.5, 30.0), v(-10.0, 20.0), v(30.0, 0.0)];
    check_regions_of_spline(&halves, 3, &areas, 1);
}

/// #34064 (review): two crossings in one weighted span. The quintic `x = 100 u (u² − 0.2)(u² − 0.6)`, `y = 40 (1
/// − u²)`, `u = 1 − 2t`, is the same height at `±u` only, so it crosses itself at `u² = 0.2` and at
/// `u² = 0.6`, both on `x = 0`, and nowhere else. A line along `y = 0` joins its ends. The two sides
/// lie `2 |x|` apart, so with `G(u) = u⁷/7 − 0.16 u⁵ + 0.04 u³` the regions between the heights are
/// `2 ∫ |x y′| du = 16000 |G(u₂) − G(u₁)|`: its loop, the lens between the crossings, and the region at
/// the line.
#[test]
fn a_span_that_crosses_itself_twice_bounds_three_regions() {
    let u = [1.0, -2.0];
    let square = times(&u, &u);
    let less = |a: f64| vec![square[0] - a, square[1], square[2]];
    let x = product(100.0, &[&u, &less(0.2), &less(0.6)]);
    let y: Vec<f64> = less(1.0).iter().map(|c| -40.0 * c).collect();
    let ctrl = controls_of(5, &x, &y);
    let g = |u2: f64| u2 * u2.sqrt() * (u2 * u2 / 7.0 - 0.16 * u2 + 0.04);
    let mut areas = [16000.0 * g(0.2), 16000.0 * (g(0.2) - g(0.6)), 16000.0 * (g(1.0) - g(0.6))];
    assert!(areas.iter().all(|a| *a > 1.0), "{areas:?}");
    areas.sort_by(f64::total_cmp);
    check_regions_of_spline(&ctrl, 5, &areas, 1);
}

/// #34064 (review): a plain spline across a weighted one that crosses itself. The weighted cubic is the
/// one above ([`an_open_span_that_crosses_itself_bounds_its_loop_and_the_region_beside_it`]), the
/// plain one the parabola `y = a − 0.02 X²`, `X = x − 15` from −40 to 40, raised to a cubic, through the points of
/// the loop at `u² = r² = 0.3`: `y = 21`, `X = ±q`, `q = r (37.5 − 52.5 · 0.3) = 21.75 r`, so `a = 21 + 0.02 q²`. It
/// meets the curve nowhere else: with `w = u²` the curve lies `30 (1 − w) − a + 0.02 w (37.5 − 52.5 w)²` above it,
/// which falls from `w = 0` on and only rises again past 5/7, to −19.3 at `w = 1`. And it passes `y = 0` at
/// `|X| > 34`, off the line. So it cuts the loop in two, the upper part `F(r) − 2 (a q − 0.02 q³ / 3)`, and the region
/// beside the loop stays whole. The plain one's two loose ends bound nothing.
#[test]
fn a_plain_spline_across_a_weighted_one_that_crosses_itself_cuts_its_loop() {
    let ctrl = [v(0.0, 0.0), v(80.0, 40.0), v(-50.0, 40.0), v(30.0, 0.0)];
    let (r, round) = (0.3f64.sqrt(), 3000.0 / 7.0 * (5.0f64 / 7.0).sqrt());
    let q = 21.75 * r;
    let a = 21.0 + 0.02 * q * q;
    let upper = 60.0 * r * (37.5 - 65.0 * 0.3 + 31.5 * 0.09) - 2.0 * (a * q - 0.02 * q * q * q / 3.0);
    let mut areas = [round - 240.0, upper, round - upper];
    assert!(areas.iter().all(|a| *a > 1.0), "{areas:?}");
    areas.sort_by(f64::total_cmp);
    // y = (a − 32) + 128 t − 128 t² from X = −40 to 40, as t runs from 0 to 1.
    let across = controls_of(3, &[-25.0, 80.0], &[a - 32.0, 128.0, -128.0]);
    for ratio in [2.0, 0.4] {
        for plain_first in [false, true] {
            let mut sk = Sketch::new();
            let plain = |sk: &mut Sketch| {
                let pts = across.iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
                sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
            };
            if plain_first {
                plain(&mut sk);
            }
            add_spline(&mut sk, &ctrl, 3, Some(spans_of(&ctrl, 3, ratio)));
            if !plain_first {
                plain(&mut sk);
            }
            let case = format!("weights {ratio}^i, plain first {plain_first}");
            let profiles = by_area(&sk);
            let got: Vec<f64> = profiles.iter().map(|p| p.region.area()).collect();
            assert_eq!(got.len(), 3, "{case}: {got:?}");
            for (g, want) in got.iter().zip(areas) {
                assert!((g - want).abs() < 1e-6 * want, "{case}: {got:?} against {areas:?}");
            }
            let lines = profiles.iter().flat_map(|p| &p.region.outer.segs).filter(|s| matches!(s, Seg2::Line { .. })).count();
            assert_eq!(lines, 1, "{case}: chords");
        }
    }
}

/// #34064 (review), #41751: the cubic above drawn without weights bounds its loop, one piece of the
/// curve, and the region between the crossing and the line. A weighted spline in the same sketch
/// leaves both as they are to the bit, and has its own two regions of the same areas, its loop in
/// two pieces as a weighted one ends apart from its start.
#[test]
fn a_plain_spline_that_crosses_itself_is_as_it_was_beside_a_weighted_one() {
    let ctrl = [v(0.0, 0.0), v(80.0, 40.0), v(-50.0, 40.0), v(30.0, 0.0)];
    let moved = ctrl.map(|p| p + v(200.0, 0.0));
    let round = 3000.0 / 7.0 * (5.0f64 / 7.0).sqrt();
    let mut sk = Sketch::new();
    add_spline(&mut sk, &ctrl, 3, None);
    let alone = by_area(&sk);
    let [beside, inside] = &alone[..] else { panic!("{} profiles", alone.len()) };
    for (got, area, pieces) in [(beside, round - 240.0, 3), (inside, round, 1)] {
        assert!((got.region.area() - area).abs() < 1e-6 * area, "{} against {area}", got.region.area());
        assert_eq!(got.region.outer.segs.len(), pieces, "{area}");
    }

    add_spline(&mut sk, &moved, 3, Some(spans_of(&moved, 3, 2.0)));
    let both = by_area(&sk);
    assert_eq!(both.len(), 4);
    let near = |p: &&Profile| p.region.outer.segs.iter().all(|s| s.start().x < 100.0);
    let (plain, weighted): (Vec<&Profile>, Vec<&Profile>) = both.iter().partition(near);
    assert_eq!(plain.len(), 2);
    for (now, was) in plain.iter().zip(&alone) {
        assert_eq!(format!("{:?}", now.region), format!("{:?}", was.region));
        assert_eq!(now.outer_curves, was.outer_curves);
    }
    for (got, area, pieces) in [(weighted[0], round - 240.0, 3), (weighted[1], round, 2)] {
        assert!((got.region.area() - area).abs() < 1e-6 * area, "{} against {area}", got.region.area());
        assert_eq!(got.region.outer.segs.len(), pieces, "{area}");
    }
}

/// #34064 (review): the same with weights that bend the curve: the cubic (0, 0), (80, 40), (−50, 40),
/// (30, 0) with weights 1, 2, 2, 1. With `v = t (1 − t)`, `k = 1 + 3v` it is `y = 240 v / k`, `x = 15 +
/// (1 − 2t)(405 v − 15) / k`, so it crosses itself at `v = 1/27`, the point (15, 8). Its areas are
/// `∫ y dx` between the two passes and that less the integral from end to end, here by Simpson's
/// rule from these formulas.
#[test]
fn a_weighted_span_that_crosses_itself_bounds_its_loop_and_the_region_beside_it() {
    let ctrl = [v(0.0, 0.0), v(80.0, 40.0), v(-50.0, 40.0), v(30.0, 0.0)];
    // y dx/dt: with v' = 1 − 2t = u, x' = (405 u² − 2 (405 v − 15)) / k − 3 u² (405 v − 15) / k²
    let slice = |t: f64| {
        let (v, u) = (t * (1.0 - t), 1.0 - 2.0 * t);
        let (k, p) = (1.0 + 3.0 * v, 405.0 * v - 15.0);
        240.0 * v / k * ((405.0 * u * u - 2.0 * p) / k - 3.0 * u * u * p / (k * k))
    };
    let simpson = |a: f64, b: f64| {
        let n = 2000;
        let at = |i: usize| slice(a + (b - a) * i as f64 / n as f64);
        let inner: f64 = (1..n).map(|i| if i % 2 == 1 { 4.0 } else { 2.0 } * at(i)).sum();
        (at(0) + inner + at(n)) * (b - a) / (3 * n) as f64
    };
    // v = 1/27 at t = (1 ± √(1 − 4/27)) / 2
    let s = 0.5 * (1.0 - (23.0f64 / 27.0).sqrt());
    let (round, all) = (simpson(s, 1.0 - s).abs(), simpson(0.0, 1.0).abs());
    let nurbs = Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], weights: vec![1.0, 2.0, 2.0, 1.0] };
    for backwards in [false, true] {
        let mut ctrl = ctrl;
        if backwards {
            ctrl.reverse();
        }
        let profiles = regions_of_spline(&ctrl, 3, nurbs.clone());
        let [beside, inside] = &profiles[..] else { panic!("{backwards}: {} profiles", profiles.len()) };
        for (got, want) in [(beside.region.area(), round - all), (inside.region.area(), round)] {
            assert!((got - want).abs() < 1e-6 * want, "{backwards}: {got} against {want}");
        }
        assert!(beside.region.outer.segs.len() == 3 && inside.region.outer.segs.len() == 2, "{backwards}: chords");
    }
}

/// #34064 (review): a spline's record carries its weights as given where they lie within the
/// kernel's 10⁻⁹…10⁹ (1, 2, 2, 1), and otherwise each over the largest times the scale making the
/// least and largest reciprocal: for 10⁻³¹⁰, 2·10⁻³¹⁰, 2·10⁻³¹⁰, 10⁻³¹⁰ (subnormal, ratio 2, which
/// the spline check takes) that is 0.5, 1, 1, 0.5 times √2. The factor `√2 / 2·10⁻³¹⁰` taking
/// them there in one step overflows, which gave no record. (Subnormals keep about 44 bits, so
/// the ratio is 2 to about 10⁻¹⁴.)
#[test]
fn a_record_keeps_its_weights_or_brings_tiny_ones_into_range() {
    let ctrl = [v(0.0, 0.0), v(10.0, 10.0), v(20.0, 10.0), v(30.0, 0.0)];
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let r = std::f64::consts::SQRT_2;
    for (given, want) in [([1.0, 2.0, 2.0, 1.0], [1.0, 2.0, 2.0, 1.0]), ([1e-310, 2e-310, 2e-310, 1e-310], [r / 2.0, r, r, r / 2.0])] {
        let spline = Nurbs { knots: knots.clone(), weights: given.to_vec() };
        let Some(solidcraft_kernel::api::record::brep::Curve::RationalSpline { homogeneous, .. }) = spline.rational_record(&ctrl, 3) else {
            panic!("{given:?}: no record")
        };
        for ((h, p), w) in homogeneous.iter().zip(&ctrl).zip(want) {
            assert!((h[3] - w).abs() <= 1e-12 * w, "{given:?}: {homogeneous:?}");
            assert!((h[0] - p.x * h[3]).abs() <= 1e-12 * p.x.abs() && (h[1] - p.y * h[3]).abs() <= 1e-12 * p.y.abs(), "{homogeneous:?}");
        }
    }
}

/// #34064: a spline of every degree from 3 with weights 1 has exactly the pieces of the same
/// spline without weights (the polynomial path, bit for bit); with unequal weights each span is
/// a rational Bézier of the spline's degree, and a degree-1 weighted spline is its sides.
#[test]
fn weights_at_any_degree_give_rational_pieces_and_weight_one_changes_nothing() {
    for degree in 3u8..=5 {
        // three spans (inner knots 1 and 2) need the degree plus three control points
        let n = usize::from(degree) + 3;
        let ctrl: Vec<Vec2> = (0..n).map(|i| v(i as f64 * 10.0, if i % 2 == 0 { 0.0 } else { 7.0 })).collect();
        let mut knots = vec![0.0; usize::from(degree) + 1];
        knots.extend([1.0, 2.0]);
        knots.extend(vec![3.0; usize::from(degree) + 1]);
        let plain = Nurbs { knots: knots.clone(), weights: Vec::new() }.segs(&ctrl, degree).unwrap();
        let ones = Nurbs { knots: knots.clone(), weights: vec![1.0; n] }.segs(&ctrl, degree).unwrap();
        assert_eq!(plain, ones, "degree {degree}");
        let mut weights = vec![1.0; n];
        weights[1] = 3.0;
        let weighted = Nurbs { knots, weights };
        let pieces = weighted.segs(&ctrl, degree).unwrap();
        assert_eq!(pieces.len(), 3);
        for (k, piece) in pieces.iter().enumerate() {
            assert!(matches!(piece, Seg2::Rational { n, .. } if *n == degree), "{piece:?}");
            for i in 0..=4 {
                let t = i as f64 / 4.0;
                let want = weighted.point(&ctrl, degree, (k as f64 + t) / 3.0).unwrap();
                assert!(piece.point_at(t).dist(want) < 1e-11, "{degree} {k} {t}");
            }
        }
    }
    let ctrl = [v(0.0, 0.0), v(4.0, 3.0), v(9.0, 3.0)];
    let lines = Nurbs { knots: vec![0.0, 0.0, 1.0, 2.0, 2.0], weights: vec![1.0, 5.0, 2.0] }.segs(&ctrl, 1).unwrap();
    let [Seg2::Line { a: a0, b: b0 }, Seg2::Line { a: a1, b: b1 }] = lines[..] else { panic!("{lines:?}") };
    for (got, want) in [(a0, ctrl[0]), (b0, ctrl[1]), (a1, ctrl[1]), (b1, ctrl[2])] {
        assert!(got.dist(want) < 1e-12, "{got:?} {want:?}");
    }
}

/// #34064: a spline marked [`Curve::chords`], one of a design saved before the rational pieces, is
/// drawn as it was then, so the walls named after its chords stay: no exact pieces and 24 chords
/// a knot span, each corner the spline's point at k / 24 of its span. That holds at degree 1
/// too, and for a span that is a conic beside one that is not. Unmarked, each span is one piece.
/// The mark changes nothing where there were exact pieces: weights all equal, none, or every span
/// a conic.
#[test]
fn a_spline_marked_chords_is_drawn_as_before_it_had_rational_pieces() {
    let open = |degree: usize, inner: &[f64], end: f64| [vec![0.0; degree + 1], inner.to_vec(), vec![end; degree + 1]].concat();
    // The conic (0, 0), (0, 12), (12, 12) with weights 1, 2, 1 as a cubic: inner weights
    // (1 + 2 * 2) / 3 and inner points (end + 4 apex) / 5.
    let conic = [v(0.0, 0.0), v(0.0, 9.6), v(2.4, 12.0), v(12.0, 12.0)];
    let raised = [1.0, 5.0 / 3.0, 5.0 / 3.0, 1.0];
    let both = [&conic[..], &[v(22.0, 12.0), v(32.0, 16.0), v(40.0, 0.0)]].concat();
    let cases = [
        (3, conic.to_vec(), vec![1.0, 2.0, 2.5, 1.0], open(3, &[], 1.0), 1, 24),
        (3, both, [&raised[..], &[2.0, 2.5, 1.0]].concat(), open(3, &[1.0, 1.0, 1.0], 2.0), 2, 48),
        (1, vec![v(0.0, 0.0), v(4.0, 3.0), v(9.0, 3.0)], vec![1.0, 5.0, 2.0], open(1, &[1.0], 2.0), 2, 48),
        (3, conic.to_vec(), raised.to_vec(), open(3, &[], 1.0), 1, 1),
        (3, conic.to_vec(), vec![2.0; 4], open(3, &[], 1.0), 1, 1),
        (3, conic.to_vec(), Vec::new(), open(3, &[], 1.0), 1, 1),
    ];
    for (degree, ctrl, weights, knots, spans, drawn) in cases {
        let nurbs = Nurbs { knots, weights };
        let mut sk = Sketch::new();
        let pts: Vec<usize> = ctrl.iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
        let kind = CurveKind::Spline { pts, control: true, degree, periodic: false, nurbs: Some(nurbs.clone()), handles: Vec::new() };
        let ci = sk.add_curve(kind, None).unwrap();
        assert!(!sk.curves[ci].chords, "a curve made now is not marked");
        let exact = sk.exact_segs(ci).unwrap();
        assert_eq!(exact.len(), spans, "{nurbs:?}");
        sk.curves[ci].chords = true;
        if drawn == spans {
            // the marked conic ends within rounding of the span's last point, the other on it
            let marked = sk.exact_segs(ci).unwrap();
            assert_eq!(marked.len(), spans, "{nurbs:?}");
            for (m, e) in marked.iter().zip(&exact) {
                assert_eq!(std::mem::discriminant(m), std::mem::discriminant(e), "{nurbs:?}");
                assert!((0..=8).map(|i| f64::from(i) / 8.0).all(|t| m.point_at(t).dist(e.point_at(t)) < 1e-12), "{m:?} {e:?}");
            }
            continue;
        }
        assert_eq!(sk.exact_segs(ci), None, "{nurbs:?}");
        let segs = sk.segs(ci);
        assert_eq!(segs.len(), drawn, "{nurbs:?}");
        for (k, seg) in segs.iter().enumerate() {
            let Seg2::Line { a, b } = *seg else { panic!("{seg:?}") };
            let at = |k: usize| nurbs.point(&ctrl, degree, k as f64 / drawn as f64).unwrap();
            assert!(a.dist(at(k)) < 1e-12 && b.dist(at(k + 1)) < 1e-12, "{nurbs:?} {k}: {a:?} {b:?}");
        }
    }
}

/// #34064: a marked spline is also held to being a conic as before, against the whole span's
/// largest point and weight. The span (0, 0), (10, 10), (10, 10), (1, 0) with weights 2·10⁻¹², 1, 1,
/// 2·10⁻¹² (see `a_span_is_its_conic_only_where_each_of_its_points_is`) misses the conic its
/// first three points give by 2·10⁻¹² against 10, so it is that conic, which ends at (0, 0).
#[test]
fn a_spline_marked_chords_is_a_conic_where_it_was_one() {
    let ctrl = [v(0.0, 0.0), v(10.0, 10.0), v(10.0, 10.0), v(1.0, 0.0)];
    let nurbs = Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], weights: vec![2e-12, 1.0, 1.0, 2e-12] };
    let before = nurbs.segs_as(&ctrl, 3, true).unwrap();
    let [Seg2::Conic { b, .. }] = before[..] else { panic!("{before:?}") };
    assert!(b.dist(v(0.0, 0.0)) < 1e-2, "{b:?}");
    let now = nurbs.segs(&ctrl, 3).unwrap();
    assert!(matches!(now[..], [Seg2::Rational { n: 3, .. }]) && now[0].end().dist(v(1.0, 0.0)) < 1e-12, "{now:?}");
}

/// #34064: the mark is saved with the curve, and only where it is set.
#[test]
fn the_chords_mark_is_saved_only_where_it_is_set() {
    let mut sk = Sketch::new();
    let (a, b) = (sk.add_point(v(0.0, 0.0), None).unwrap(), sk.add_point(v(1.0, 0.0), None).unwrap());
    let line = sk.add_curve(CurveKind::Line { a, b }, None).unwrap();
    assert!(!serde_json::to_string(&sk).unwrap().contains("chords"));
    sk.curves[line].chords = true;
    let back: Sketch = serde_json::from_str(&serde_json::to_string(&sk).unwrap()).unwrap();
    assert!(back.curves[line].chords);
}

/// #34064: a rational piece keeps its spline's weights where they lie within the kernel's
/// 10⁻⁹…10⁹ (1, 2, 2, 1 as given), and brings weights reaching outside it (1, 10¹⁰, 10¹⁰, 1, a
/// ratio the spline check takes) within 10⁻⁶…10⁶ by a common factor, which leaves the curve: 1/√10¹⁰
/// and √10¹⁰ here, the piece's points still the spline's.
#[test]
fn rational_pieces_keep_their_weights_within_the_kernels_range() {
    let ctrl = [v(0.0, 0.0), v(10.0, 10.0), v(20.0, 10.0), v(30.0, 0.0)];
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    for (given, want) in [([1.0, 2.0, 2.0, 1.0], [1.0, 2.0, 2.0, 1.0]), ([1.0, 1e10, 1e10, 1.0], [1e-5, 1e5, 1e5, 1e-5])] {
        let spline = Nurbs { knots: knots.clone(), weights: given.to_vec() };
        let pieces = spline.segs(&ctrl, 3).unwrap();
        let [Seg2::Rational { n: 3, w, .. }] = pieces[..] else { panic!("{pieces:?}") };
        for (got, want) in w.iter().zip(want) {
            assert!((got - want).abs() <= 1e-12 * want, "{w:?}");
        }
        for i in 0..=8 {
            let t = f64::from(i) / 8.0;
            let at = spline.point(&ctrl, 3, t).unwrap();
            assert!(pieces[0].point_at(t).dist(at) < 1e-9, "{t}");
        }
    }
}

/// #8639: two rounded rectangles drawn as closed control-point splines with the same straight
/// sides and different corners (as a DXF can carry an outline twice). Where the sides lie on each
/// other the two curves' sampled pieces end a few millionths apart; every profile must still close
/// within the 1e-6 a solid needs, or the region around them can't be extruded or shown.
#[test]
fn rounded_rectangles_sharing_their_sides_leave_every_profile_closed() {
    // Control points of a rounded rectangle 17.6 by 17.6, corner `r`, sides split in thirds.
    fn rounded(sk: &mut Sketch, r: f64) {
        let (lo, hi) = (0.0, 17.6);
        let k = r * 0.448;
        let mut pts = Vec::new();
        for (cx, cy, dx, dy) in [(hi, hi, 1.0, 1.0), (hi, lo, 1.0, -1.0), (lo, lo, -1.0, -1.0), (lo, hi, -1.0, 1.0)] {
            // Into the corner along the side, round it, out along the next side (clockwise).
            let (a, b) = if dx * dy > 0.0 { ((cx - dx * r, cy), (cx, cy - dy * r)) } else { ((cx, cy - dy * r), (cx - dx * r, cy)) };
            let (ka, kb) = if dx * dy > 0.0 { ((cx - dx * k, cy), (cx, cy - dy * k)) } else { ((cx, cy - dy * k), (cx - dx * k, cy)) };
            pts.extend([v(a.0, a.1), v(ka.0, ka.1), v(kb.0, kb.1), v(b.0, b.1)]);
            // Two more points along the next side, so it is straight.
            let (nx, ny) = if dx * dy > 0.0 { (cx, cy - dy * (hi - r)) } else { (cx - dx * (hi - r), cy) };
            let t = |f: f64| v(b.0 + (nx - b.0) * f, b.1 + (ny - b.1) * f);
            pts.extend([t(1.0 / 3.0), t(2.0 / 3.0)]);
        }
        let mut ids: Vec<usize> = pts.iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
        ids.push(ids[0]);
        sk.add_curve(CurveKind::Spline { pts: ids, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
    }
    let mut sk = Sketch::new();
    rounded(&mut sk, 0.55);
    rounded(&mut sk, 0.8);
    sk.add_circle(v(8.8, 8.8), 10.0, None, None).unwrap();
    let ps = find_profiles(&sk);
    assert!(!ps.is_empty());
    for p in &ps {
        for lp in std::iter::once(&p.region.outer).chain(&p.region.holes) {
            let n = lp.segs.len();
            let gap = (0..n).map(|i| lp.segs[i].end().dist(lp.segs[(i + 1) % n].start())).fold(0.0, f64::max);
            assert!(lp.is_closed(1e-6), "a loop of {:?} is open by {gap:.3e}", crate::distinct_curves(&p.outer_curves));
        }
    }
}

/// A Pierce constraint holds a point of this sketch where a curve of another sketch crosses
/// the plane of this one (#3599): the point of the XY sketch sits where the XZ sketch's line
/// crosses it, and stays there.
#[test]
fn a_pierce_constraint_holds_its_point_where_the_other_sketches_curve_crosses_this_plane() {
    let mut sk = Sketch::new();
    let p = sk.add_point(v(20.0, 20.0), None).unwrap();
    // The other sketch's line on the XZ plane: it crosses the XY plane at (5, 0, 0).
    let world = vec![Vec3::new(5.0, 0.0, -5.0), Vec3::new(5.0, 0.0, 5.0)];
    sk.add_constraint(ConstraintKind::Pierce { p, sketch: 7, curve: "l1".into(), plane: Plane::XY, world }, None).unwrap();
    let report = solve(&mut sk);
    assert!(report.ok(), "{report:?}");
    let at = sk.points[p].pos;
    assert!((at.x - 5.0).abs() < 1e-9 && at.y.abs() < 1e-9, "{at:?}");
    // The point sits in the plane: nothing off it.
    assert!(Plane::XY.height(Plane::XY.to_world(at)).abs() < 1e-9);
}

/// The point follows the curve of the other sketch: the curve moves across this plane, the
/// pierced point moves with it.
#[test]
fn a_pierced_point_follows_the_curve_of_the_other_sketch() {
    let mut sk = Sketch::new();
    let p = sk.add_point(v(20.0, 20.0), None).unwrap();
    let world = vec![Vec3::new(5.0, 0.0, -5.0), Vec3::new(5.0, 0.0, 5.0)];
    sk.add_constraint(ConstraintKind::Pierce { p, sketch: 7, curve: "l1".into(), plane: Plane::XY, world }, None).unwrap();
    solve(&mut sk);
    assert!((sk.points[p].pos.x - 5.0).abs() < 1e-9, "{:?}", sk.points[p].pos);

    // The other sketch's line moves across this plane.
    if let ConstraintKind::Pierce { world, .. } = &mut sk.constraints[0].kind {
        *world = vec![Vec3::new(7.0, 0.0, -5.0), Vec3::new(7.0, 0.0, 5.0)];
    }
    solve(&mut sk);
    assert!((sk.points[p].pos.x - 7.0).abs() < 1e-9, "{:?}", sk.points[p].pos);
}

/// A pierce needs a curve that meets this sketch's plane: a curve that never crosses it has
/// no point to pierce, and the constraint is refused.
#[test]
fn a_pierce_constraint_whose_curve_never_crosses_the_plane_is_refused() {
    let mut sk = Sketch::new();
    let p = sk.add_point(v(20.0, 20.0), None).unwrap();
    // A line on the XZ plane that stays above the XY plane: it never reaches it.
    let world = vec![Vec3::new(5.0, 0.0, 1.0), Vec3::new(5.0, 0.0, 5.0)];
    let e = sk.add_constraint(ConstraintKind::Pierce { p, sketch: 7, curve: "l1".into(), plane: Plane::XY, world }, None).unwrap_err().to_string();
    assert!(e.contains("cross"), "{e}");
}

/// A pierce renumbers with the sketch: its point is renumbered, the curve of the other
/// sketch is not (it has no index here).
#[test]
fn a_pierce_constraint_remaps_its_point() {
    let mut kind = ConstraintKind::Pierce { p: 3, sketch: 7, curve: "l1".into(), plane: Plane::XY, world: vec![] };
    assert!(kind.remap(&|i| Some(i + 1), &|_| Some(0)));
    assert!(matches!(kind, ConstraintKind::Pierce { p: 4, .. }), "{kind:?}");
    // A point with no new number leaves the constraint partly renumbered: it must go.
    let mut kind = ConstraintKind::Pierce { p: 3, sketch: 7, curve: "l1".into(), plane: Plane::XY, world: vec![] };
    assert!(!kind.remap(&|_| None, &|_| Some(0)));
}

/// A drag step that cannot succeed gives up once the iteration has stalled (#6606). Holding
/// the two right corners of a rectangle further apart than its dimensioned left side leaves the
/// left corners a least-squares valley (the perpendicular repeats what horizontal and vertical
/// already say), along which the iteration crawled for its whole allowance.
#[test]
fn a_held_solve_that_cannot_succeed_stops_once_it_stalls() {
    let mut sk = Sketch::new();
    let [bottom, right, top, left] = rect(&mut sk, [v(-6.0, -20.0), v(23.5, -20.8), v(23.5, 0.0), v(-6.0, 0.0)]);
    for kind in [
        ConstraintKind::Horizontal { l: bottom },
        ConstraintKind::Horizontal { l: top },
        ConstraintKind::Vertical { l: right },
        ConstraintKind::Vertical { l: left },
        ConstraintKind::Length { l: left, value: 20.0 },
        ConstraintKind::Perpendicular { a: top, b: left },
    ] {
        sk.add_constraint(kind, None).unwrap();
    }
    let hold = Hold { points: sk.curves[right].kind.point_ids(), radii: vec![] };
    let reference: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
    let solve = |analysis| {
        let mut moved = sk.clone();
        let rep = solve_with(&mut moved, &hold, Some(&reference), analysis, None);
        assert!(!rep.ok());
        assert_eq!(moved.points, sk.points, "a failed solve leaves the geometry as it was");
        rep.iterations
    };
    let stalled = solve(Analysis::StatusOnly);
    assert!(stalled < 100, "a held solve gives up once stalled: {stalled} iterations");
    // A solve whose report names the violated constraints still iterates to the end.
    assert!(solve(Analysis::Full) >= 500);
}

/// Pattern upkeep runs before every solve, each drag frame included. It once looked up every
/// copy and its arc points by a linear search over all ids, so dragging anything in a sketch
/// with a large pattern of arcs spent most of each frame there; its searches must not grow
/// with the copies. The copies still follow their seed's arc direction.
#[test]
fn pattern_upkeep_does_not_search_ids_per_copy() {
    let mut sk = Sketch::new();
    let center = sk.add_point(v(0.0, 0.0), None).unwrap();
    let arc = sk.add_arc(v(20.0, 0.0), v(23.0, 0.0), v(20.0, 3.0), [None, None, None], None).unwrap();
    let entities = vec![sk.curves[arc].id.clone()];
    let kind = SketchPatternKind::Circular {
        center: sk.points[center].id.clone(),
        count: 50,
        angle: 360.0,
        alignment: PatternAlignment::Right,
        reversed: false,
    };
    let id = sk.fresh("pat").unwrap();
    sk.patterns.push(SketchPattern {
        id,
        entities,
        kind: kind.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![],
    });
    sk.update_pattern(0, kind).unwrap();
    assert_eq!(sk.curves.len(), 50);
    sk.curves[arc].reversed = true;
    ID_SEARCHES.with(|c| c.set(0));
    sk.refresh_pattern_shapes();
    assert_eq!(ID_SEARCHES.with(std::cell::Cell::get), 0, "id searches in pattern upkeep");
    assert!(sk.curves.iter().all(|c| c.reversed));
}

/// #23878: a rectangular pattern direction with `offsets` puts each slot at its offset along the
/// direction, not at a multiple of the spacing, and keeps it there when the pattern is rebuilt.
/// Offsets that don't fit the count or are out of range are refused.
#[test]
fn rectangular_pattern_rows_place_copies_at_their_offsets() {
    let mut sk = Sketch::new();
    let circle = sk.add_circle(v(5.0, 5.0), 1.0, None, None).unwrap();
    let entities = vec![sk.curves[circle].id.clone()];
    let kind = |count: usize, offsets: Vec<f64>, offsets2: Vec<f64>| SketchPatternKind::Rectangular {
        dir: v(0.0, 1.0),
        dir2: Some(v(1.0, 0.0)),
        direction: None,
        direction2: None,
        count,
        spacing: 10.0,
        count2: 2,
        spacing2: 7.0,
        alignment: PatternAlignment::Right,
        alignment2: PatternAlignment::Right,
        reversed: false,
        reversed2: false,
        row: Box::new(SketchPatternRow { distance: PatternDistance::CountList, offsets, ..Default::default() }),
        row2: Box::new(SketchPatternRow { offsets: offsets2, ..Default::default() }),
    };
    let id = sk.fresh("pat").unwrap();
    let first = kind(3, vec![0.0, 10.0, 30.0], vec![]);
    sk.patterns.push(SketchPattern {
        id,
        entities,
        kind: first.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![],
    });
    sk.update_pattern(0, first).unwrap();
    sk.validate_patterns().unwrap();
    let centres = |sk: &Sketch| -> Vec<([usize; 2], Vec2)> {
        sk.patterns[0].instances.iter().map(|i| (i.index, sk.point(sk.resolve_point(&format!("{}.center", i.curves[0])).unwrap()).unwrap())).collect()
    };
    let at = |sk: &Sketch, slot: [usize; 2]| centres(sk).into_iter().find(|(index, _)| *index == slot).unwrap().1;
    assert!(at(&sk, [1, 0]).dist(v(5.0, 15.0)) < 1e-9 && at(&sk, [2, 0]).dist(v(5.0, 35.0)) < 1e-9);
    // The second direction has no offsets: its slot stands at the spacing.
    assert!(at(&sk, [2, 1]).dist(v(12.0, 35.0)) < 1e-9);
    let ids: Vec<String> = sk.patterns[0].instances.iter().map(|i| i.curves[0].clone()).collect();
    sk.update_pattern(0, kind(3, vec![0.0, 4.0, 6.0], vec![0.0, -3.0])).unwrap();
    assert_eq!(sk.patterns[0].instances.iter().map(|i| i.curves[0].clone()).collect::<Vec<_>>(), ids);
    assert!(at(&sk, [2, 1]).dist(v(2.0, 11.0)) < 1e-9);
    sk.follow_pattern_seeds();
    assert!(at(&sk, [1, 0]).dist(v(5.0, 9.0)) < 1e-9);
    let before = sk.clone();
    for (offsets, offsets2) in
        [(vec![0.0, 4.0], vec![]), (vec![0.0, 4.0, f64::NAN], vec![]), (vec![0.0, 4.0, 1e300], vec![]), (vec![], vec![0.0, 1.0, 2.0])]
    {
        assert!(sk.update_pattern(0, kind(3, offsets, offsets2)).is_err());
        assert!(sk == before, "a refused edit changes nothing");
    }
}

/// A sketch shaped like a hostile design file. One circular pattern copy names, at every
/// reference, the last of `n` points, `n` curves and `2n` constraints, the last a pattern relation.
/// Then `m` patterns that need no copies (a circular one of count 1 and a 1 by 1 rectangular one
/// in turn) each name the last curve, by its start point as the centre or as both directions.
fn sketch_naming_its_last_ids(n: usize, m: usize) -> Sketch {
    let mut sk = Sketch::new();
    let a = sk.add_point(v(1.0, 0.0), None).unwrap();
    let line = sk.add_line_pts(0, a, None).unwrap();
    let (point, curve) = (sk.points[a].clone(), sk.curves[line].clone());
    sk.points.extend((0..n).map(|i| SPoint { id: format!("q{i}"), ..point.clone() }));
    sk.curves.extend((0..n).map(|i| Curve { id: format!("c{i}"), ..curve.clone() }));
    let constraint = |id: String, kind| Constraint {
        id,
        kind,
        param: None,
        driven: false,
        driven_param: None,
        text: None,
        tolerance: None,
        role: Default::default(),
        count: None,
    };
    sk.constraints.extend((0..2 * n - 1).map(|i| constraint(format!("k{i}"), ConstraintKind::Fix { p: a })));
    let relation = ConstraintKind::PatternPoint { p: 0, q: a, center: Some(0), angle: PI, offset: Vec2::ZERO, directions: [None, None] };
    sk.constraints.push(constraint("kz".into(), relation));
    let (p, c) = (format!("q{}", n - 1), format!("c{}", n - 1));
    let instance = PatternInstance {
        index: [1, 0],
        curves: vec![c.clone(); n],
        points: vec![(p.clone(), p); n],
        constraints: vec!["kz".into(); 2 * n],
        groups: vec![],
    };
    let kind = SketchPatternKind::Circular { center: "origin".into(), count: 2, angle: 180.0, alignment: PatternAlignment::Right, reversed: false };
    sk.patterns.push(SketchPattern {
        id: "pat".into(),
        entities: vec![c.clone()],
        kind,
        count_expression: None,
        instances: vec![instance],
        expressions: Default::default(),
        groups: vec![],
    });
    sk.patterns.extend((0..m).map(|i| {
        let kind = if i % 2 == 0 {
            SketchPatternKind::Circular { center: format!("{c}.start"), count: 1, angle: 180.0, alignment: PatternAlignment::Right, reversed: false }
        } else {
            SketchPatternKind::Rectangular {
                dir: v(1.0, 0.0),
                dir2: None,
                direction: Some(c.clone()),
                direction2: Some(c.clone()),
                count: 1,
                spacing: 1.0,
                count2: 1,
                spacing2: 1.0,
                alignment: PatternAlignment::Right,
                alignment2: PatternAlignment::Right,
                reversed: false,
                reversed2: false,
                row: Default::default(),
                row2: Default::default(),
            }
        };
        SketchPattern {
            id: format!("pat{i}"),
            entities: vec![c.clone()],
            kind,
            count_expression: None,
            instances: vec![],
            expressions: Default::default(),
            groups: vec![],
        }
    }));
    sk
}

/// Reading a design checks each sketch pattern's centre or direction lines, and that each pattern
/// copy names curves, points and pattern relations its sketch has. Each was once found by a
/// linear search over the sketch's ids, so a hostile file within the size limits took many
/// minutes per sketch to read. One such file has a copy naming the last of 200 000 curves,
/// 200 000 points and 400 000 constraints at every reference. Another has 400 000 patterns that
/// need no copies, each naming the last curve. The checks must not search per reference or per
/// pattern, and they accept and refuse exactly what they did.
#[test]
fn pattern_checks_do_not_search_ids_per_reference() {
    fn changed(sk: &Sketch, change: impl FnOnce(&mut Sketch)) -> Sketch {
        let mut sk = sk.clone();
        change(&mut sk);
        sk
    }
    // The centre of the last circular pattern and the second direction of the last rectangular one.
    fn centre(sk: &mut Sketch) -> &mut String {
        sk.patterns
            .iter_mut()
            .rev()
            .find_map(|p| if let SketchPatternKind::Circular { center, .. } = &mut p.kind { Some(center) } else { None })
            .unwrap()
    }
    fn direction(sk: &mut Sketch) -> &mut Option<String> {
        sk.patterns
            .iter_mut()
            .rev()
            .find_map(|p| if let SketchPatternKind::Rectangular { direction2, .. } = &mut p.kind { Some(direction2) } else { None })
            .unwrap()
    }
    let n = 20_000;
    let sk = sketch_naming_its_last_ids(n, n);
    let last = format!("c{}", n - 1);
    let refused = || Err("invalid value: invalid sketch pattern instance".to_string());
    let unset = || Err("invalid value: invalid sketch pattern settings".to_string());
    let circle = |sk: &mut Sketch| sk.curves[0].kind = CurveKind::Circle { c: 0, r: 1.0 };
    let cases = [
        ("every reference found", sk.clone(), Ok(())),
        ("an unknown curve", changed(&sk, |sk| sk.patterns[0].instances[0].curves[n / 2] = "c-1".into()), refused()),
        ("an unknown point", changed(&sk, |sk| sk.patterns[0].instances[0].points[n / 2].1 = "q-1".into()), refused()),
        ("a constraint that is no pattern relation", changed(&sk, |sk| sk.patterns[0].instances[0].constraints[n] = "k0".into()), refused()),
        // An id two constraints share counts when either of them is a pattern relation.
        ("an id a fix shares with the relation", changed(&sk, |sk| sk.constraints[0].id = "kz".into()), Ok(())),
        // The relations themselves are checked after the copies. The hostile file's pattern
        // radius between a line and itself is refused there.
        (
            "a pattern radius between a line and itself",
            changed(&sk, |sk| sk.constraints[2 * n - 1].kind = ConstraintKind::PatternRadius { a: 0, b: 0 }),
            Err("invalid value: pattern radius needs two circles or ellipses".to_string()),
        ),
        ("a centre on an unknown curve", changed(&sk, |sk| *centre(sk) = "c-1.start".into()), unset()),
        ("a centre a line does not have", changed(&sk, |sk| *centre(sk) = format!("{last}.center")), unset()),
        // A point id comes first, even one named like a curve's point.
        (
            "a point named like a centre a line does not have",
            changed(&sk, |sk| {
                sk.points[1].id = format!("{last}.center");
                *centre(sk) = format!("{last}.center");
            }),
            Ok(()),
        ),
        ("the origin as a centre", changed(&sk, |sk| *centre(sk) = "origin".into()), Ok(())),
        // Of two curves with one id, the first decides, as `curve_index` finds it. A circle has
        // no start point.
        (
            "a circle before the last curve with its id",
            changed(&sk, |sk| {
                circle(sk);
                sk.curves[0].id.clone_from(&last);
            }),
            unset(),
        ),
        ("a direction on an unknown curve", changed(&sk, |sk| *direction(sk) = Some("c-1".into())), unset()),
        (
            "a direction that is no line",
            changed(&sk, |sk| {
                circle(sk);
                let id = sk.curves[0].id.clone();
                *direction(sk) = Some(id);
            }),
            unset(),
        ),
    ];
    let mut searches = Vec::new();
    for (what, sk, expected) in cases {
        ID_SEARCHES.with(|c| c.set(0));
        assert_eq!(sk.validate_patterns().map_err(|e| e.to_string()), expected, "{what}");
        searches.push((what, ID_SEARCHES.with(std::cell::Cell::get)));
    }
    // One walk of the constraints builds the set of pattern relations. Nothing else searches,
    // neither per reference nor per pattern.
    assert!(searches.iter().all(|(_, count)| *count <= 1), "id searches in one check of the patterns {searches:?}");
}

/// Pruning drops each pattern that names a curve the sketch no longer has, with the relations
/// its copies made, and keeps every other pattern and constraint. It once looked each pattern up
/// in a list of the dropped ones, so a design with many patterns to drop took minutes at its
/// first solve.
#[test]
fn pruning_drops_exactly_the_patterns_that_lost_a_curve() {
    let m = 20_000;
    let mut sk = Sketch::new();
    let a = sk.add_point(v(1.0, 0.0), None).unwrap();
    let line = sk.add_line_pts(0, a, None).unwrap();
    let c = sk.curves[line].id.clone();
    let before = sk.constraints.len();
    sk.constraints.extend((0..m).map(|i| Constraint {
        id: format!("f{i}"),
        kind: ConstraintKind::Fix { p: a },
        param: None,
        driven: false,
        driven_param: None,
        text: None,
        tolerance: None,
        role: Default::default(),
        count: None,
    }));
    sk.patterns.extend((0..m).map(|i| SketchPattern {
        id: format!("pat{i}"),
        // Every other pattern copies a curve that is gone.
        entities: vec![if i % 2 == 0 { c.clone() } else { "gone".into() }],
        kind: SketchPatternKind::Rectangular {
            dir: v(1.0, 0.0),
            dir2: None,
            direction: Some(c.clone()),
            direction2: None,
            count: 2,
            spacing: 1.0,
            count2: 1,
            spacing2: 1.0,
            alignment: PatternAlignment::Right,
            alignment2: PatternAlignment::Right,
            reversed: false,
            reversed2: false,
            row: Default::default(),
            row2: Default::default(),
        },
        count_expression: None,
        instances: vec![PatternInstance { index: [1, 0], curves: vec![], points: vec![], constraints: vec![format!("f{i}")], groups: vec![] }],
        expressions: Default::default(),
        groups: vec![],
    }));
    sk.prune_patterns();
    let kept: Vec<_> = sk.patterns.iter().map(|p| p.id.clone()).collect();
    assert_eq!(kept, (0..m).step_by(2).map(|i| format!("pat{i}")).collect::<Vec<_>>());
    let fixes: Vec<_> = sk.constraints[before..].iter().map(|k| k.id.clone()).collect();
    assert_eq!(fixes, (0..m).step_by(2).map(|i| format!("f{i}")).collect::<Vec<_>>());
}

/// A profile for group tests: a 40 × 20 rectangle at (10, 5) held by horizontals, verticals and
/// its two lengths, and a circle of radius 5 at its centre held by a radius. Returns the
/// rectangle's sides and the circle.
fn group_profile(sk: &mut Sketch) -> ([usize; 4], usize) {
    use ConstraintKind::*;
    let l = rect(sk, [v(10.0, 5.0), v(50.0, 5.0), v(50.0, 25.0), v(10.0, 25.0)]);
    sk.add_constraint(Horizontal { l: l[0] }, None).unwrap();
    sk.add_constraint(Horizontal { l: l[2] }, None).unwrap();
    sk.add_constraint(Vertical { l: l[1] }, None).unwrap();
    sk.add_constraint(Vertical { l: l[3] }, None).unwrap();
    sk.add_constraint(Length { l: l[0], value: 40.0 }, None).unwrap();
    sk.add_constraint(Length { l: l[1], value: 20.0 }, None).unwrap();
    let c = sk.add_circle(v(30.0, 15.0), 5.0, None, None).unwrap();
    sk.add_constraint(Radius { c, value: 5.0 }, None).unwrap();
    (l, c)
}

fn group_ids(sk: &Sketch, curves: &[usize]) -> Vec<String> {
    curves.iter().map(|c| sk.curves[*c].id.clone()).collect()
}

/// Every pairwise distance between the sketch's points `pts`.
fn spans(sk: &Sketch, pts: &[usize]) -> Vec<f64> {
    pts.iter().flat_map(|a| pts.iter().map(move |b| (*a, *b))).map(|(a, b)| sk.points[a].pos.dist(sk.points[b].pos)).collect()
}

/// A group's frame rows leave a rigid group three freedoms and a free one four, whatever the
/// held constraints inside it said; ungrouping it makes them drive again, and the axis stays as a
/// plain construction line.
#[test]
fn a_group_keeps_its_shape_with_three_freedoms_or_four_when_free() {
    for (scale, dof) in [(GroupScale::Fixed, 3), (GroupScale::Free, 4)] {
        let mut sk = Sketch::new();
        let (l, c) = group_profile(&mut sk);
        let before = solve(&mut sk);
        assert!(before.ok() && before.dof == 4, "{before:?}");
        let mut ids = group_ids(&sk, &l);
        ids.push(sk.curves[c].id.clone());
        let made = sk.make_group(&ids, scale, None, Some("Plate".into())).unwrap();
        assert_eq!(made.held.len(), 7, "every constraint of the profile is held: {made:?}");
        let group = sk.groups[0].clone();
        assert_eq!(group.length, 20.0, "half the box diagonal, 22.4, rounded to a tidy length");
        let origin = sk.point_index(&made.origin).unwrap();
        assert!(sk.points[origin].pos.dist(v(30.0, 15.0)) < 1e-12, "the origin goes at the box centre");
        let rep = solve(&mut sk);
        assert!(rep.ok(), "{rep:?}");
        assert_eq!(rep.dof, dof, "{scale:?}: {rep:?}");
        assert!(rep.redundant.is_empty(), "held constraints are not solved, so none is redundant: {rep:?}");
        let (restored_curves, released) = sk.ungroup(&made.group).unwrap();
        assert_eq!(restored_curves, ids);
        assert_eq!(released.restored, made.held);
        assert!(released.dropped.is_empty());
        assert!(sk.curve_index(&made.axis).is_some_and(|a| sk.curves[a].construction), "the axis stays");
        let rep = solve(&mut sk);
        assert!(rep.ok() && rep.dof == 4 + 4, "the profile's own freedoms and the free axis line: {rep:?}");
    }
}

/// Coincident on the group origin and horizontal on its axis take all three freedoms of a rigid
/// group: everything in it is determined.
#[test]
fn a_rigid_group_placed_by_its_origin_and_axis_is_fully_constrained() {
    let mut sk = Sketch::new();
    let (l, c) = group_profile(&mut sk);
    let mut ids = group_ids(&sk, &l);
    ids.push(sk.curves[c].id.clone());
    let CurveKind::Line { a: corner, .. } = sk.curves[l[0]].kind else { panic!("a line") };
    let made = sk.make_group(&ids, GroupScale::Fixed, Some(corner), None).unwrap();
    let axis = sk.curve_index(&made.axis).unwrap();
    let o = sk.point_index(&made.origin).unwrap();
    assert!(sk.points[o].pos.dist(v(10.0, 5.0)) < 1e-12, "the origin goes on the point given");
    sk.add_constraint(ConstraintKind::Coincident { p: o, q: 0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::Horizontal { l: axis }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof, 0, "{rep:?}");
    assert!(rep.point_determined.iter().all(|d| *d) && rep.curve_determined.iter().all(|d| *d), "{rep:?}");
    assert!(sk.points[corner].pos.dist(v(0.0, 0.0)) < 1e-9, "the group moved as a whole onto the origin");
    let (_, far) = line_pts(&sk, l[1]);
    assert!(far.dist(v(40.0, 20.0)) < 1e-9, "{far:?}");
    assert!((sk.radius(c).unwrap() - 5.0).abs() < 1e-9);
}

/// In a free group one length between members sets the size, keeping the proportions; a second
/// that disagrees conflicts and one that agrees is redundant.
#[test]
fn a_free_group_takes_its_size_from_one_length() {
    let mut sk = Sketch::new();
    let (l, c) = group_profile(&mut sk);
    let mut ids = group_ids(&sk, &l);
    ids.push(sk.curves[c].id.clone());
    sk.make_group(&ids, GroupScale::Free, None, None).unwrap();
    let size = sk.add_constraint(ConstraintKind::Length { l: l[0], value: 80.0 }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof, 3, "{rep:?}");
    let (a, b) = line_pts(&sk, l[1]);
    assert!((a.dist(b) - 40.0).abs() < 1e-9, "the proportions stay");
    assert!((sk.radius(c).unwrap() - 10.0).abs() < 1e-9, "the radius scales too");
    let mut agrees = sk.clone();
    let second = agrees.add_constraint(ConstraintKind::Length { l: l[1], value: 40.0 }, None).unwrap();
    let rep = solve(&mut agrees);
    assert!(rep.ok() && rep.dof == 3, "{rep:?}");
    assert_eq!(rep.redundant, vec![second], "the redundancy names the constraint, never the group or its own rows");
    let mut conflicts = sk.clone();
    conflicts.add_constraint(ConstraintKind::Length { l: l[1], value: 30.0 }, None).unwrap();
    let rep = solve(&mut conflicts);
    assert!(!rep.ok(), "a second size conflicts: {rep:?}");
    assert!(!rep.failing.contains(&size) || rep.failing.len() > 1, "{rep:?}");
}

/// A length between members of a rigid group that agrees with its shape is redundant; one that
/// disagrees fails.
#[test]
fn a_length_inside_a_rigid_group_is_redundant_or_conflicts() {
    let mut sk = Sketch::new();
    let (l, c) = group_profile(&mut sk);
    let mut ids = group_ids(&sk, &l);
    ids.push(sk.curves[c].id.clone());
    let made = sk.make_group(&ids, GroupScale::Fixed, None, None).unwrap();
    let mut agrees = sk.clone();
    let same = agrees.add_constraint(ConstraintKind::Length { l: l[2], value: 40.0 }, None).unwrap();
    let rep = solve(&mut agrees);
    assert!(rep.ok() && rep.dof == 3, "{rep:?}");
    assert_eq!(rep.redundant, vec![same.clone()], "{rep:?}");
    assert!(!rep.redundant.contains(&made.group));
    let ci = agrees.constraints.iter().position(|k| k.id == same).unwrap();
    assert!(crate::determined_by(&agrees, ci).iter().all(|k| !made.held.contains(&agrees.constraints[*k].id)), "held constraints do not drive");
    let mut conflicts = sk.clone();
    conflicts.add_constraint(ConstraintKind::Length { l: l[2], value: 41.0 }, None).unwrap();
    assert!(!solve(&mut conflicts).ok());
}

/// Holding one member somewhere else moves the whole group rigidly, as a drag does.
#[test]
fn holding_one_member_elsewhere_moves_the_whole_group_rigidly() {
    let mut sk = Sketch::new();
    let (l, c) = group_profile(&mut sk);
    let mut ids = group_ids(&sk, &l);
    ids.push(sk.curves[c].id.clone());
    sk.make_group(&ids, GroupScale::Fixed, None, None).unwrap();
    assert!(solve(&mut sk).ok());
    let members: Vec<usize> = sk.groups[0].points.iter().map(|(p, _)| sk.point_index(p).unwrap()).collect();
    let before = spans(&sk, &members);
    let CurveKind::Line { a: corner, .. } = sk.curves[l[0]].kind else { panic!("a line") };
    let stored: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
    sk.points[corner].pos = v(-20.0, 40.0);
    let rep = solve_with(&mut sk, &Hold { points: vec![corner], radii: vec![] }, Some(&stored), Analysis::StatusOnly, None);
    assert!(rep.ok(), "{rep:?}");
    for (a, b) in spans(&sk, &members).iter().zip(&before) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }
    assert!((sk.radius(c).unwrap() - 5.0).abs() < 1e-9);
    assert!(sk.points[corner].pos.dist(v(-20.0, 40.0)) < 1e-12);
}

/// Removing a member takes it out of the group; removing the last one removes the group and its
/// axis; removing the axis ungroups the group.
#[test]
fn removing_members_prunes_the_group_and_its_axis_goes_with_the_last() {
    let mut sk = Sketch::new();
    let (l, c) = group_profile(&mut sk);
    let ids = group_ids(&sk, &[l[0], l[1], c]);
    let made = sk.make_group(&ids, GroupScale::Fixed, None, None).unwrap();
    sk.remove_curves(&[c]);
    assert_eq!(sk.groups[0].curves, ids[..2].to_vec());
    assert_eq!(sk.groups[0].points.len(), 3);
    assert!(sk.groups[0].radii.is_empty());
    let rest: Vec<usize> = ids[..2].iter().map(|id| sk.curve_index(id).unwrap()).collect();
    sk.remove_curves(&rest);
    assert!(sk.groups.is_empty());
    assert!(sk.curve_index(&made.axis).is_none(), "the axis goes with the last member");
    let mut sk = Sketch::new();
    let (l, _) = group_profile(&mut sk);
    let ids = group_ids(&sk, &l);
    let made = sk.make_group(&ids, GroupScale::Fixed, None, None).unwrap();
    sk.remove_curves(&[sk.curve_index(&made.axis).unwrap()]);
    assert!(sk.groups.is_empty(), "no axis, no group");
    assert_eq!(sk.curves.len(), 5, "the members stay");
    assert!(sk.held_mask().is_none());
}

/// What cannot be a member is refused, with why.
#[test]
fn a_group_refuses_what_cannot_be_a_member() {
    let mut sk = Sketch::new();
    let (l, _) = group_profile(&mut sk);
    let ids = group_ids(&sk, &l);
    let refused = |sk: &mut Sketch, ids: &[String]| sk.clone().make_group(ids, GroupScale::Fixed, None, None).unwrap_err().to_string();
    assert!(refused(&mut sk, &[]).contains("name the curves"));
    assert!(refused(&mut sk, &["nope".into()]).contains("nope"));
    let made = sk.make_group(&ids[..2], GroupScale::Fixed, None, None).unwrap();
    assert!(refused(&mut sk, &ids[1..3]).contains("already part of group"));
    assert!(refused(&mut sk, std::slice::from_ref(&made.axis)).contains("axis"));
}

/// A placed rigid group of [`group_profile`] with its origin on the rectangle's first corner
/// (coincident with the sketch origin, axis horizontal), and an outside line whose end is
/// coincident with the rectangle's top right corner: (sketch, sides, circle, made, outside line).
fn placed_group_with_outside_line() -> (Sketch, [usize; 4], usize, GroupMade, usize) {
    let mut sk = Sketch::new();
    let (l, c) = group_profile(&mut sk);
    let mut ids = group_ids(&sk, &l);
    ids.push(sk.curves[c].id.clone());
    let CurveKind::Line { a: corner, .. } = sk.curves[l[0]].kind else { panic!("a line") };
    let made = sk.make_group(&ids, GroupScale::Fixed, Some(corner), Some("Plate".into())).unwrap();
    let o = sk.point_index(&made.origin).unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: o, q: 0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::Horizontal { l: sk.curve_index(&made.axis).unwrap() }, None).unwrap();
    let outside = sk.add_line(v(80.0, 40.0), v(60.0, 30.0), None, None, None).unwrap();
    let (_, end) = line_ends(&sk, outside);
    let (top_right, _) = line_ends(&sk, l[2]);
    sk.add_constraint(ConstraintKind::Coincident { p: end, q: top_right }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 2, "only the outside line's start is free: {rep:?}");
    (sk, l, c, made, outside)
}

fn line_ends(sk: &Sketch, l: usize) -> (usize, usize) {
    let CurveKind::Line { a, b } = sk.curves[l].kind else { panic!("a line") };
    (a, b)
}

/// #4069: a group opened to edit its contents stays where it is: its axis and everything outside
/// it hold still, its held constraints drive and a dimension inside it can change; closing it
/// captures the new shape into the same group, the outside constraints unchanged and satisfied.
#[test]
fn a_group_opened_for_its_contents_keeps_its_place_and_closes_into_the_same_group() {
    let (mut sk, l, c, made, outside) = placed_group_with_outside_line();
    let axis = sk.curve_index(&made.axis).unwrap();
    let (o, x) = line_ends(&sk, axis);
    let still = |sk: &Sketch| [sk.points[o].pos, sk.points[x].pos, sk.points[line_ends(sk, outside).0].pos, sk.points[line_ends(sk, outside).1].pos];
    let before = still(&sk);
    let placing: Vec<String> = sk.constraints.iter().filter(|k| !sk.is_held(&k.id)).map(|k| k.id.clone()).collect();
    let l0 = sk.groups[0].length;
    let (released, closed) = sk.open_group(&made.group).unwrap();
    assert!(closed.is_none());
    assert_eq!(released.restored, made.held, "every held constraint drives again");
    assert!(sk.groups[0].is_open() && sk.groups[0].held.is_empty() && sk.frame_rows().is_empty());
    assert!(sk.group_refusal(&made.held[0]).is_none() && sk.group_refusal(&sk.curves[l[0]].id).is_none(), "members can be edited");
    let length = sk.constraints.iter_mut().find(|k| matches!(k.kind, ConstraintKind::Length { value, .. } if value == 40.0)).unwrap();
    length.kind.set_value(30.0);
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(still(&sk), before, "the axis and the outside line do not move");
    let (a, b) = line_pts(&sk, l[0]);
    assert!((a.dist(b) - 30.0).abs() < 1e-9, "the dimension inside changed the shape");
    let shut = sk.close_group(&made.group).unwrap();
    let again = shut.made.unwrap();
    assert_eq!((again.group.as_str(), again.axis.as_str()), (made.group.as_str(), made.axis.as_str()), "the same group and axis");
    let mut held = again.held.clone();
    held.sort();
    let mut was = made.held.clone();
    was.sort();
    assert_eq!(held, was, "the constraints inside are held again");
    assert!(shut.added.is_empty() && shut.left_out.is_empty());
    assert!(!sk.groups[0].is_open() && sk.groups[0].length == l0, "a fixed group keeps its axis length");
    assert!(placing.iter().all(|id| sk.constraints.iter().any(|k| k.id == *id) && !sk.is_held(id)), "the outside constraints stay");
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 2, "placed again as before: {rep:?}");
    assert_eq!(still(&sk), before);
    let (a, b) = line_pts(&sk, l[0]);
    assert!((a.dist(b) - 30.0).abs() < 1e-9, "the new shape is kept");
    assert!((sk.radius(c).unwrap() - 5.0).abs() < 1e-9);
    assert!(sk.close_group(&made.group).unwrap_err().to_string().contains("not open"));
}

/// Curves drawn while a group is open join it when it closes, deleted members leave it, and a
/// group whose every curve was deleted goes with its axis; a free group's driving size stays
/// driving; opening another group closes the open one; the open state saves and loads, and
/// closing every open group (as opening a design does) captures it.
#[test]
fn curves_drawn_or_deleted_while_a_group_is_open_join_or_leave_it() {
    let (mut sk, l, c, made, outside) = placed_group_with_outside_line();
    sk.open_group(&made.group).unwrap();
    let (_, top_right) = line_ends(&sk, l[1]);
    let new = sk.add_line(v(0.0, 0.0), v(20.0, 30.0), Some(top_right), None, None).unwrap();
    let new_id = sk.curves[new].id.clone();
    let circle = sk.curves[c].id.clone();
    let outside = sk.curves[outside].id.clone();
    sk.remove_curves(&[c]);
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    let saved = serde_json::to_string(&sk).unwrap();
    let mut back: Sketch = serde_json::from_str(&saved).unwrap();
    assert!(back.groups[0].is_open(), "the open state is saved");
    let mut as_saved = back.clone();
    as_saved.close_open_groups_as_saved();
    assert!(!as_saved.groups[0].is_open() && !as_saved.groups[0].curves.contains(&new_id), "a design opened takes in nothing unlisted");
    back.close_open_groups();
    let shut = sk.close_group(&made.group).unwrap();
    assert_eq!(shut.added, vec![new_id.clone()]);
    assert!(sk.groups[0].curves.contains(&new_id) && !sk.groups[0].curves.contains(&circle), "{:?}", sk.groups[0].curves);
    assert!(sk.groups[0].radii.is_empty());
    assert_eq!(back.groups, sk.groups, "closing on load captures the same group");
    assert!(!sk.groups[0].curves.contains(&outside));
    assert!(solve(&mut sk).ok());

    // Every member deleted while open: the group stays open, and goes with its axis on closing.
    let (mut sk, l, c, made, _) = placed_group_with_outside_line();
    sk.open_group(&made.group).unwrap();
    sk.remove_curves(&[l[0], l[1], l[2], l[3], c]);
    assert!(sk.groups[0].is_open() && sk.groups[0].curves.is_empty());
    let shut = sk.close_group(&made.group).unwrap();
    assert!(shut.made.is_none() && sk.groups.is_empty() && sk.curve_index(&made.axis).is_none());

    // A free group's driving size keeps driving; the rest is held again.
    let mut sk = Sketch::new();
    let (l, c) = group_profile(&mut sk);
    let mut ids = group_ids(&sk, &l);
    ids.push(sk.curves[c].id.clone());
    let made = sk.make_group(&ids, GroupScale::Free, None, None).unwrap();
    let size = sk.add_constraint(ConstraintKind::Length { l: l[0], value: 80.0 }, None).unwrap();
    assert_eq!(solve(&mut sk).dof, 3);
    let (released, _) = sk.open_group(&made.group).unwrap();
    assert!(released.dropped.is_empty(), "the held dimensions are scaled to the group's size first: {released:?}");
    assert_eq!(sk.groups[0].open.as_ref().unwrap().driving, vec![size.clone()]);
    assert!(solve(&mut sk).ok());
    let shut = sk.close_group(&made.group).unwrap();
    assert!(!shut.made.unwrap().held.contains(&size));
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 3, "{rep:?}");
    assert!((sk.groups[0].length - 40.0).abs() < 1e-9, "the free group's length is its size now: {}", sk.groups[0].length);

    // Opening another group closes the open one first.
    let mut sk = Sketch::new();
    let (l, c) = group_profile(&mut sk);
    let first = sk.make_group(&group_ids(&sk, &l[..2]), GroupScale::Fixed, None, None).unwrap();
    let second = sk.make_group(&group_ids(&sk, &[l[2], l[3], c]), GroupScale::Fixed, None, None).unwrap();
    sk.open_group(&first.group).unwrap();
    let (_, closed) = sk.open_group(&second.group).unwrap();
    assert_eq!(closed, Some(first.group.clone()));
    assert!(!sk.groups[0].is_open() && sk.groups[1].is_open() && sk.open_group_now().is_some_and(|b| b.id == second.group));
}

/// Groups are saved with the sketch and read back as they were; a sketch without one saves as
/// before.
#[test]
fn groups_save_and_load_with_the_sketch() {
    let mut sk = Sketch::new();
    let (l, c) = group_profile(&mut sk);
    let plain = serde_json::to_value(&sk).unwrap();
    assert!(plain.get("groups").is_none());
    let mut ids = group_ids(&sk, &l);
    ids.push(sk.curves[c].id.clone());
    sk.make_group(&ids, GroupScale::Free, None, Some("Plate".into())).unwrap();
    let saved = serde_json::to_string(&sk).unwrap();
    let back: Sketch = serde_json::from_str(&saved).unwrap();
    assert_eq!(back, sk);
    assert_eq!(back.groups[0].scale, GroupScale::Free);
    assert!(back.validate_groups().is_ok());
    let mut bad = back.clone();
    bad.groups[0].length = f64::NAN;
    assert!(bad.validate_groups().is_err());
}

/// A group of 300 points (150 separate lines) solves within the budget of many small sketches.
#[test]
fn a_group_of_three_hundred_points_solves_fast() {
    let mut sk = Sketch::new();
    let mut ids = Vec::new();
    for i in 0..150 {
        let x = i as f64 * 3.0;
        let l = sk.add_line(v(x, 0.0), v(x + 2.0, 1.0 + (i % 7) as f64), None, None, None).unwrap();
        ids.push(sk.curves[l].id.clone());
    }
    let made = sk.make_group(&ids, GroupScale::Fixed, None, None).unwrap();
    let o = sk.point_index(&made.origin).unwrap();
    sk.points[o].pos += v(0.5, -0.25);
    let t = std::time::Instant::now();
    let rep = solve(&mut sk);
    let ms = t.elapsed().as_millis();
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof, 3);
    eprintln!("300-point group: {ms} ms");
}

/// A group placed by position and angle (as Insert as group makes one) starts at that point,
/// along that angle, with its members where they were; making a group of a thousand curves
/// looks each up without a search of the sketch.
#[test]
fn a_group_made_at_a_point_and_angle_keeps_its_members_and_searches_no_ids() {
    let mut sk = Sketch::new();
    let mut ids = Vec::new();
    // 1800 points: with the axis, within what the solver takes in one group.
    let n = 900;
    for i in 0..n {
        let x = i as f64 * 0.1;
        let l = sk.add_line(v(x, 0.0), v(x + 0.05, 1.0 + (i % 3) as f64), None, None, None).unwrap();
        ids.push(sk.curves[l].id.clone());
    }
    for bad in [f64::NAN, f64::INFINITY] {
        assert!(sk.clone().make_group_at(&ids[..1], GroupScale::Fixed, v(0.0, 0.0), bad, None).is_err());
        assert!(sk.clone().make_group_at(&ids[..1], GroupScale::Fixed, v(bad, 0.0), 0.0, None).is_err());
    }
    let before: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
    ID_SEARCHES.with(|c| c.set(0));
    let made = sk.make_group_at(&ids, GroupScale::Fixed, v(-20.0, 5.0), 40f64.to_radians(), None).unwrap();
    let searches = ID_SEARCHES.with(std::cell::Cell::get);
    assert!(searches <= 4, "{searches} id searches for {n} curves");
    assert_eq!(sk.groups[0].curves.len(), n);
    assert!(sk.points.iter().zip(&before).all(|(p, b)| p.pos == *b), "nothing moved");
    let o = sk.point_index(&made.origin).unwrap();
    let (a, b) = line_pts(&sk, sk.curve_index(&made.axis).unwrap());
    assert_eq!(sk.points[o].pos, v(-20.0, 5.0));
    assert!(a.dist(v(-20.0, 5.0)) < 1e-12 && ((b - a).angle() - 40f64.to_radians()).abs() < 1e-12);
    assert!((a.dist(b) - sk.groups[0].length).abs() < 1e-9);
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 3, "{rep:?}");
}

/// A profile as an import brings it: a closed polyline of `n` points around a wavy circle, made
/// one rigid group. Returns the group and the polyline's points in order.
fn polyline_group(n: usize) -> (Sketch, GroupMade, Vec<usize>) {
    polyline_group_of(n, GroupScale::Fixed)
}

/// [`polyline_group`] made one group of `scale`.
fn polyline_group_of(n: usize, scale: GroupScale) -> (Sketch, GroupMade, Vec<usize>) {
    let mut sk = Sketch::new();
    let pts: Vec<usize> = (0..n)
        .map(|i| {
            let t = i as f64 / n as f64 * std::f64::consts::TAU;
            let r = 40.0 + 3.0 * (7.0 * t).det_sin();
            sk.add_point(v(60.0 + r * t.det_cos(), 25.0 + r * t.det_sin()), None).unwrap()
        })
        .collect();
    let lines: Vec<usize> = (0..n).map(|i| sk.add_line_pts(pts[i], pts[(i + 1) % n], None).unwrap()).collect();
    let ids = group_ids(&sk, &lines);
    let made = sk.make_group(&ids, scale, None, None).unwrap();
    (sk, made, pts)
}

/// A 300-point profile group placed by its origin and axis is constructed whole by the seed (LM
/// gets nothing), and solving it, dragging it and moving it stay fast and keep its shape.
#[test]
fn a_profile_group_of_three_hundred_points_is_constructed_dragged_and_moved() {
    use std::time::Instant;
    let (sk, made, pts) = polyline_group(300);
    let o = sk.point_index(&made.origin).unwrap();
    let axis = sk.curve_index(&made.axis).unwrap();
    let probe: Vec<usize> = pts.iter().step_by(15).copied().collect();
    let shape = spans(&sk, &probe);
    let same_shape = |sk: &Sketch| spans(sk, &probe).iter().zip(&shape).all(|(a, b)| (a - b).abs() < 1e-9);

    // Placed: coincident on the sketch origin, the axis at 40°.
    let mut placed = sk.clone();
    placed.add_constraint(ConstraintKind::Coincident { p: o, q: 0 }, None).unwrap();
    placed.add_constraint(ConstraintKind::LineAngle { l: axis, value: 40f64.to_radians() }, None).unwrap();
    let mut plain = placed.clone();
    crate::solver::lm_vars::take();
    let t = Instant::now();
    let rep = seeded(true, || solve(&mut placed));
    let place_ms = t.elapsed().as_secs_f64() * 1e3;
    let lm = crate::solver::lm_vars::take();
    let t = Instant::now();
    let without = seeded(false, || solve(&mut plain));
    let plain_ms = t.elapsed().as_secs_f64() * 1e3;

    // Free to move: a member held at the cursor for 20 drag frames.
    let mut free = sk.clone();
    assert!(solve(&mut free).ok());
    let grip = pts[0];
    let start = free.points[grip].pos;
    let t = Instant::now();
    for f in 1..=20 {
        let before: Vec<Vec2> = free.points.iter().map(|p| p.pos).collect();
        free.points[grip].pos = start + v(f as f64 * 0.5, f as f64 * 0.3);
        let hold = Hold { points: vec![grip], radii: vec![] };
        let frame = seeded(true, || solve_with(&mut free, &hold, Some(&before), Analysis::StatusOnly, Some(&mut Budget::frame())));
        assert!(frame.ok(), "frame {f}: {frame:?}");
    }
    let drag_ms = t.elapsed().as_secs_f64() * 1e3 / 20.0;

    // Moved as Move moves a group: every point of it turned and shifted, then solved.
    let mut moved = free.clone();
    let (turn, shift) = (Vec2::from_angle(30f64.to_radians()), v(15.0, -4.0));
    let group_points: Vec<usize> = pts.iter().copied().chain([o, line_pts_ids(&moved, axis).1]).collect();
    for p in &group_points {
        let q = moved.points[*p].pos;
        moved.points[*p].pos = v(q.x * turn.x - q.y * turn.y, q.x * turn.y + q.y * turn.x) + shift;
    }
    let after_move: Vec<Vec2> = moved.points.iter().map(|p| p.pos).collect();
    let t = Instant::now();
    let rep_moved = seeded(true, || solve(&mut moved));
    let move_ms = t.elapsed().as_secs_f64() * 1e3;
    eprintln!(
        "300-point profile group: placed {place_ms:.1} ms ({lm} LM variables; without the seed {plain_ms:.1} ms), drag frame {drag_ms:.1} ms, move {move_ms:.1} ms"
    );

    assert!(rep.ok() && rep.dof == 0, "{rep:?}");
    assert!(rep.point_determined.iter().all(|d| *d), "{rep:?}");
    assert_eq!(lm, 0, "the seed constructs the whole group");
    assert_eq!((without.status, without.dof), (rep.status, rep.dof));
    assert!(same_shape(&placed) && same_shape(&plain) && same_shape(&free) && same_shape(&moved));
    assert!(placed.points.iter().zip(&plain.points).all(|(a, b)| a.pos.dist(b.pos) < 1e-9), "the seeded and the plain solve agree");
    assert!(placed.points[o].pos.dist(v(0.0, 0.0)) < 1e-12);
    assert!(free.points[grip].pos.dist(start + v(10.0, 6.0)) < 1e-12);
    assert!(rep_moved.ok() && rep_moved.dof == 3, "{rep_moved:?}");
    assert!(moved.points.iter().zip(&after_move).all(|(a, b)| a.pos.dist(*b) < 1e-9), "a moved group is solved where it was put");
}

/// A group of any size moves, turns and (when free) scales as a whole without being fixed: its
/// members follow its axis outside the solve, so the solver's group holds only the axis. Placed
/// by its origin and an angle (and a free one by its axis length) it is fully determined;
/// unplaced it keeps three freedoms, or four; a member held at the cursor drags it whole, and a
/// moved group solves where it was put.
#[test]
fn an_unfixed_group_of_five_thousand_points_is_placed_dragged_and_moved() {
    for (scale, freedoms) in [(GroupScale::Fixed, 3), (GroupScale::Free, 4)] {
        let (sk, made, pts) = polyline_group_of(5000, scale);
        let o = sk.point_index(&made.origin).unwrap();
        let axis = sk.curve_index(&made.axis).unwrap();
        let (_, x) = line_pts_ids(&sk, axis);
        let l0 = sk.groups[0].length;
        let probe: Vec<usize> = pts.iter().step_by(250).copied().collect();
        let shape = spans(&sk, &probe);
        // Every span `size` times what it was: the shape kept.
        let shaped = |sk: &Sketch, size: f64| spans(sk, &probe).iter().zip(&shape).all(|(a, b)| (a - b * size).abs() < 1e-7 * b.max(1.0));
        assert_eq!(crate::solver::left_out_points(&sk), pts, "every member is left out of the solve");

        let mut unplaced = sk.clone();
        let rep = solve(&mut unplaced);
        assert!(rep.ok() && rep.oversized.is_none(), "{scale:?}: {rep:?}");
        assert_eq!(rep.dof, freedoms, "{scale:?}");
        assert!(pts.iter().all(|p| !rep.point_determined[*p]), "{scale:?}: a group free to move determines no member");
        assert!(unplaced.points.iter().zip(&sk.points).all(|(a, b)| a.pos.dist(b.pos) < 1e-9), "{scale:?}: a solved group stays put");

        let mut placed = sk.clone();
        placed.add_constraint(ConstraintKind::Coincident { p: o, q: 0 }, None).unwrap();
        placed.add_constraint(ConstraintKind::LineAngle { l: axis, value: 40f64.to_radians() }, None).unwrap();
        let grown = if scale == GroupScale::Free {
            placed.add_constraint(ConstraintKind::Length { l: axis, value: 1.5 * l0 }, None).unwrap();
            1.5
        } else {
            1.0
        };
        let rep = solve(&mut placed);
        assert!(rep.ok() && rep.dof == 0, "{scale:?}: {rep:?}");
        assert!(rep.point_determined.iter().all(|d| *d) && rep.curve_determined.iter().all(|d| *d), "{scale:?}");
        assert!(placed.points[o].pos.dist(v(0.0, 0.0)) < 1e-12 && shaped(&placed, grown), "{scale:?}");
        let (a, b) = (placed.points[o].pos, placed.points[x].pos);
        assert!(((b - a).angle() - 40f64.to_radians()).abs() < 1e-12 && (a.dist(b) - grown * l0).abs() < 1e-9, "{scale:?}");
        let frame = placed.frame_rows().remove(0);
        let d = b - a;
        for (p, [u, w]) in &frame.points {
            assert!(placed.points[*p].pos.dist(a + d * *u + d.perp() * *w) < 1e-9, "{scale:?}: member {p} off its place");
        }

        // A member held at the cursor, as a drag holds it, frame after frame.
        let mut dragged = sk.clone();
        let grip = pts[0];
        let start = dragged.points[grip].pos;
        for f in 1..=5 {
            let before: Vec<Vec2> = dragged.points.iter().map(|p| p.pos).collect();
            dragged.points[grip].pos = start + v(f as f64 * 2.0, f as f64 * -1.5);
            let hold = Hold { points: vec![grip], radii: vec![] };
            let frame = solve_with(&mut dragged, &hold, Some(&before), Analysis::StatusOnly, Some(&mut Budget::frame()));
            assert!(frame.ok(), "{scale:?} frame {f}: {frame:?}");
        }
        assert!(dragged.points[grip].pos.dist(start + v(10.0, -7.5)) < 1e-12, "{scale:?}");
        let size = dragged.points[o].pos.dist(dragged.points[x].pos) / l0;
        assert!(shaped(&dragged, size), "{scale:?}: the drag moves the group whole");
        // A rigid group follows the member by moving (turning it about the member moves the rest
        // further); a free one by stretching too, as a drag of one point of it always did.
        if scale == GroupScale::Fixed {
            assert!((size - 1.0).abs() < 1e-9);
            let moved_by = dragged.points[pts[2500]].pos - sk.points[pts[2500]].pos;
            assert!(moved_by.dist(v(10.0, -7.5)) < 1e-6, "{moved_by:?}");
        }

        // Turned and shifted as Move moves a whole group, then solved.
        let mut moved = sk.clone();
        let (turn, shift) = (Vec2::from_angle(30f64.to_radians()), v(15.0, -4.0));
        for p in pts.iter().copied().chain([o, x]) {
            let q = moved.points[p].pos;
            moved.points[p].pos = v(q.x * turn.x - q.y * turn.y, q.x * turn.y + q.y * turn.x) + shift;
        }
        let put: Vec<Vec2> = moved.points.iter().map(|p| p.pos).collect();
        let rep = solve(&mut moved);
        assert!(rep.ok() && rep.dof == freedoms, "{scale:?}: {rep:?}");
        assert!(moved.points.iter().zip(&put).all(|(a, b)| a.pos.dist(*b) < 1e-9), "{scale:?}: a moved group is solved where it was put");
        assert!(shaped(&moved, 1.0));
    }
}

/// A group placed by its origin and an angle, with a horizontal on its axis too: the horizontal
/// is redundant, and what it is redundant to is the angle. With its members left out of the solve
/// the group is the axis alone, so a 300-point group (600 unknowns kept in, past what the
/// redundancy check takes) is checked as a 100-point one is, and the explanation reads the same
/// rows as the solve.
#[test]
fn a_redundant_constraint_on_a_large_group_is_found_and_explained() {
    for n in [100, 300] {
        let (mut sk, made, _) = polyline_group(n);
        let o = sk.point_index(&made.origin).unwrap();
        let axis = sk.curve_index(&made.axis).unwrap();
        sk.add_constraint(ConstraintKind::Coincident { p: o, q: 0 }, None).unwrap();
        let angle = sk.add_constraint(ConstraintKind::LineAngle { l: axis, value: 0.0 }, None).unwrap();
        let level = sk.add_constraint(ConstraintKind::Horizontal { l: axis }, None).unwrap();
        let (_, rep) = same_as_kept_in_where_checked(&sk);
        assert!(rep.ok() && rep.dof == 0, "{n}: {rep:?}");
        assert_eq!(rep.redundant, vec![level.clone()], "{n}");
        let ci = sk.constraints.iter().position(|c| c.id == level).unwrap();
        let by: Vec<String> = crate::determined_by(&sk, ci).iter().map(|k| sk.constraints[*k].id.clone()).collect();
        assert_eq!(by, vec![angle.clone()], "{n}: the explanation names what the solve found");
    }
}

/// [`same_as_kept_in`], comparing what is redundant only where the solve that keeps the members
/// checks it (its group within `MAX_REDUNDANCY_VARS`).
fn same_as_kept_in_where_checked(sk: &Sketch) -> (Sketch, SolveReport) {
    let mut out = sk.clone();
    let rep = seeded(false, || solve(&mut out));
    let mut kept = sk.clone();
    let whole = crate::solver::carried_switch::without(|| seeded(false, || solve(&mut kept)));
    assert_eq!((rep.status, rep.dof, &rep.point_determined), (whole.status, whole.dof, &whole.point_determined), "{rep:?}");
    let checked = !crate::solver::kept_in_skips_checks(sk, &Hold::default());
    if checked {
        assert_eq!(rep.redundant, whole.redundant);
    } else {
        // Kept in, the oversized component is not checked, while the sketch's other components are.
        assert!(whole.redundant.iter().all(|c| rep.redundant.contains(c)), "kept in {whole:?}, left out {rep:?}");
    }
    for (a, b) in out.points.iter().zip(&kept.points) {
        assert!(a.pos.dist(b.pos) < 1e-8, "left out {:?}, kept in {:?}", a.pos, b.pos);
    }
    (out, rep)
}

/// A group's members that other constraints also hold stay in the solve with its axis, so a
/// group of more than 2000 of them is one component too large to solve: the solve fails and says why.
/// Fixing both ends of its axis splits that component into one per member.
#[test]
fn a_group_whose_members_are_all_held_by_other_constraints_can_still_be_too_large() {
    let (mut sk, made, pts) = polyline_group(2100);
    for p in &pts {
        let q = sk.add_point(sk.points[*p].pos + v(1.0, 0.0), None).unwrap();
        sk.add_constraint(ConstraintKind::DistanceX { p: *p, q, value: 1.0 }, None).unwrap();
    }
    let rep = solve(&mut sk);
    assert!(!rep.ok() && rep.oversized.is_some() && rep.oversized_group, "{:?} {:?}", rep.status, rep.oversized);
    let why = rep.failure(|f| f.to_string());
    assert!(why.contains("a sketch group joins to its axis") && why.contains("fix both ends of its axis"), "{why}");
    let axis = sk.curve_index(&made.axis).unwrap();
    let (o, x) = line_pts_ids(&sk, axis);
    sk.add_constraint(ConstraintKind::Fix { p: o }, None).unwrap();
    sk.add_constraint(ConstraintKind::Fix { p: x }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.oversized.is_none(), "{:?} {:?}", rep.status, rep.oversized);
}

/// Solve `sk` from the plain start (no seed) with group members left out of the solve and kept
/// in it: the same outcome and, when it is fully determined, the same positions and radii to
/// 1e-8 (the solve that keeps them stops once every row holds to 1e-9, and an axis end off by
/// that puts a member a few axis lengths away off by a few times it; the one that leaves them
/// out solves the axis to a thousandth of that). Where freedoms are left, the iterations take
/// different paths to the pose they settle on (see the drag below): a group moved 11 mm onto
/// the origin turns by 2° to move least either way, and the two turns differ by 3e-5 rad: to
/// 1e-2. Returns the solved sketch and its report.
fn same_as_kept_in(sk: &Sketch) -> (Sketch, SolveReport) {
    let (mut out, mut kept) = (sk.clone(), sk.clone());
    let rep = seeded(false, || solve(&mut out));
    let whole = crate::solver::carried_switch::without(|| seeded(false, || solve(&mut kept)));
    assert_eq!(
        (rep.status, rep.dof, &rep.point_determined, &rep.curve_determined, &rep.redundant),
        (whole.status, whole.dof, &whole.point_determined, &whole.curve_determined, &whole.redundant),
        "{rep:?}"
    );
    let tol = if rep.dof == 0 { 1e-8 } else { 1e-2 };
    for (a, b) in out.points.iter().zip(&kept.points) {
        assert!(a.pos.dist(b.pos) < tol, "left out {:?}, kept in {:?}", a.pos, b.pos);
    }
    for (a, b) in out.curves.iter().zip(&kept.curves) {
        if let (CurveKind::Circle { r: ra, .. }, CurveKind::Circle { r: rb, .. }) = (&a.kind, &b.kind) {
            assert!((ra - rb).abs() < tol, "radius {ra} left out, {rb} kept in");
        }
    }
    (out, rep)
}

/// Leaving group members out of the solve changes no result: the rect-and-circle group placed
/// by its origin and angle (rigid) or by its origin, axis direction and one length (free); a
/// member with a constraint to something outside stays in the solve; points two groups share
/// stay in it; and an unplaced group keeps its freedoms. (Every solve in this crate's tests
/// also checks this for sketches of up to a thousand points.)
#[test]
fn leaving_group_members_out_of_the_solve_changes_no_result() {
    for scale in [GroupScale::Fixed, GroupScale::Free] {
        let (sk, l, c, o, axis) = profile_group(scale);
        let members = member_points(&sk);
        let (corner, _) = line_pts_ids(&sk, l[0]);
        let center = match sk.curves[c].kind {
            CurveKind::Circle { c, .. } => c,
            _ => panic!("a circle"),
        };

        let (_, rep) = same_as_kept_in(&sk);
        assert!(rep.ok() && rep.dof == if scale == GroupScale::Fixed { 3 } else { 4 }, "{scale:?}: {rep:?}");
        assert_eq!(crate::solver::left_out_points(&sk), {
            let mut m = members.clone();
            m.sort_unstable();
            m
        });

        // Dragged by a member from the plain start: the freedom the held member leaves is taken
        // the same way, the members' moves still weighing on the axis. Not to the last digit:
        // kept in, a member lags its axis within each step and the iteration takes another path
        // to the same kind of pose (a rigid group's turn about the member differs by about 1e-6
        // rad). With the seed both follow the member exactly.
        let before: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
        let (mut out, mut kept) = (sk.clone(), sk.clone());
        for d in [&mut out, &mut kept] {
            d.points[corner].pos += v(3.0, -2.0);
        }
        let hold = Hold { points: vec![corner], radii: vec![] };
        let rep = seeded(false, || solve_with(&mut out, &hold, Some(&before), Analysis::StatusOnly, None));
        let whole =
            crate::solver::carried_switch::without(|| seeded(false, || solve_with(&mut kept, &hold, Some(&before), Analysis::StatusOnly, None)));
        assert!(rep.ok() && whole.ok(), "{rep:?} {whole:?}");
        for (a, b) in out.points.iter().zip(&kept.points) {
            assert!(a.pos.dist(b.pos) < 1e-3, "{scale:?} dragged: left out {:?}, kept in {:?}", a.pos, b.pos);
        }

        let mut placed = sk.clone();
        placed.add_constraint(ConstraintKind::Coincident { p: o, q: 0 }, None).unwrap();
        placed.add_constraint(ConstraintKind::LineAngle { l: axis, value: 25f64.to_radians() }, None).unwrap();
        if scale == GroupScale::Free {
            placed.add_constraint(ConstraintKind::Length { l: l[0], value: 80.0 }, None).unwrap();
        }
        let (solved, rep) = same_as_kept_in(&placed);
        assert!(rep.ok() && rep.dof == 0, "{scale:?}: {rep:?}");
        if scale == GroupScale::Free {
            assert!((solved.radius(c).unwrap() - 10.0).abs() < 1e-9, "the radius scales with the group");
            assert!(!crate::solver::left_out_points(&placed).contains(&corner), "a member a length reads stays in");
        }

        // A member tied to a fixed point outside the group stays in the solve; the rest follow.
        let mut tied = sk.clone();
        let g = tied.add_point(v(-50.0, -12.0), None).unwrap();
        tied.add_constraint(ConstraintKind::Fix { p: g }, None).unwrap();
        tied.add_constraint(ConstraintKind::Coincident { p: o, q: 0 }, None).unwrap();
        match scale {
            GroupScale::Fixed => {
                let reach = sk.points[corner].pos.dist(sk.points[o].pos);
                tied.add_constraint(ConstraintKind::Distance { p: corner, q: g, value: (v(-50.0, -12.0).len() - reach).abs() + 5.0 }, None).unwrap();
            }
            GroupScale::Free => {
                tied.add_constraint(ConstraintKind::Coincident { p: corner, q: g }, None).unwrap();
            }
        }
        let left_out = crate::solver::left_out_points(&tied);
        assert!(!left_out.contains(&corner) && left_out.contains(&center) && left_out.len() == members.len() - 1, "{left_out:?}");
        let (_, rep) = same_as_kept_in(&tied);
        assert!(rep.ok() && rep.dof == 0, "{scale:?}: {rep:?}");

        // A group turning about its origin, a member on the origin: that member stays put, so it
        // alone is determined.
        let mut turning = Sketch::new();
        let (tl, tc) = group_profile(&mut turning);
        let mut ids = group_ids(&turning, &tl);
        ids.push(turning.curves[tc].id.clone());
        let (on_origin, _) = line_pts_ids(&turning, tl[0]);
        let made = turning.make_group(&ids, scale, Some(on_origin), None).unwrap();
        let to = turning.point_index(&made.origin).unwrap();
        turning.add_constraint(ConstraintKind::Coincident { p: to, q: 0 }, None).unwrap();
        assert!(crate::solver::left_out_points(&turning).contains(&on_origin));
        let (_, rep) = same_as_kept_in(&turning);
        assert!(rep.ok() && rep.dof == if scale == GroupScale::Fixed { 1 } else { 2 }, "{scale:?}: {rep:?}");
        assert!(rep.point_determined[on_origin], "{scale:?}: {rep:?}");
        assert_eq!(member_points(&turning).iter().filter(|p| rep.point_determined[**p]).count(), 1, "{scale:?}: {rep:?}");

        // Two groups of one rectangle, sharing two corners: the shared corners stay in.
        let mut sk2 = Sketch::new();
        let r = rect(&mut sk2, [v(10.0, 5.0), v(50.0, 5.0), v(50.0, 25.0), v(10.0, 25.0)]);
        let first = sk2.make_group(&group_ids(&sk2, &r[..2]), scale, None, None).unwrap();
        sk2.make_group(&group_ids(&sk2, &r[2..]), scale, None, None).unwrap();
        let (a, _) = line_pts_ids(&sk2, r[0]);
        let (b, cc) = line_pts_ids(&sk2, r[1]);
        let (_, d) = line_pts_ids(&sk2, r[2]);
        let left_out = crate::solver::left_out_points(&sk2);
        assert!(left_out.contains(&b) && left_out.contains(&d) && !left_out.contains(&a) && !left_out.contains(&cc), "{left_out:?}");
        let (_, rep) = same_as_kept_in(&sk2);
        assert!(rep.ok() && rep.dof == if scale == GroupScale::Fixed { 3 } else { 4 }, "{scale:?}: {rep:?}");
        let o1 = sk2.point_index(&first.origin).unwrap();
        let axis1 = sk2.curve_index(&first.axis).unwrap();
        sk2.add_constraint(ConstraintKind::Coincident { p: o1, q: 0 }, None).unwrap();
        sk2.add_constraint(ConstraintKind::LineAngle { l: axis1, value: 10f64.to_radians() }, None).unwrap();
        if scale == GroupScale::Free {
            sk2.add_constraint(ConstraintKind::Length { l: axis1, value: 30.0 }, None).unwrap();
        }
        let (_, rep) = same_as_kept_in(&sk2);
        assert!(rep.ok() && rep.dof == 0, "{scale:?}: {rep:?}");
    }
}

/// The point indices of line `l`'s ends.
fn line_pts_ids(sk: &Sketch, l: usize) -> (usize, usize) {
    match sk.curves[l].kind {
        CurveKind::Line { a, b } => (a, b),
        _ => panic!("a line"),
    }
}

/// The rect-and-circle profile of [`group_profile`] made one group of `scale`; returns the
/// sketch's rectangle sides, circle, group origin and axis.
fn profile_group(scale: GroupScale) -> (Sketch, [usize; 4], usize, usize, usize) {
    let mut sk = Sketch::new();
    let (l, c) = group_profile(&mut sk);
    let mut ids = group_ids(&sk, &l);
    ids.push(sk.curves[c].id.clone());
    let made = sk.make_group(&ids, scale, None, None).unwrap();
    let (o, axis) = (sk.point_index(&made.origin).unwrap(), sk.curve_index(&made.axis).unwrap());
    (sk, l, c, o, axis)
}

/// The group's member points, by index.
fn member_points(sk: &Sketch) -> Vec<usize> {
    sk.groups[0].points.iter().map(|(p, _)| sk.point_index(p).unwrap()).collect()
}

/// Solve `sk` with and without the constructive seed: the seeded solve gives LM nothing, both
/// agree on every position, and the seeded one is returned.
fn constructed_whole(sk: &mut Sketch) -> SolveReport {
    let mut plain = sk.clone();
    crate::solver::lm_vars::take();
    let rep = seeded(true, || solve(sk));
    assert_eq!(crate::solver::lm_vars::take(), 0, "LM gets nothing: {rep:?}");
    let without = seeded(false, || solve(&mut plain));
    assert_eq!((without.status, without.dof, &without.point_determined), (rep.status, rep.dof, &rep.point_determined));
    for (a, b) in sk.points.iter().zip(&plain.points) {
        assert!(a.pos.dist(b.pos) < 1e-9, "seeded {:?}, plain {:?}", a.pos, b.pos);
    }
    for (a, b) in sk.curves.iter().zip(&plain.curves) {
        if let (CurveKind::Circle { r: ra, .. }, CurveKind::Circle { r: rb, .. }) = (&a.kind, &b.kind) {
            assert!((ra - rb).abs() < 1e-9);
        }
    }
    rep
}

/// A rigid group placed by coincident on its origin and an angle on its axis is constructed by
/// the seed: the axis end from the axis length and direction, every member from the frame, the
/// circle's radius from the group's length. The frame rows hold there exactly.
#[test]
fn the_seed_constructs_a_rigid_group_from_its_origin_and_axis_angle() {
    use crate::construct::Placement;
    let (mut sk, l, c, o, axis) = profile_group(GroupScale::Fixed);
    sk.add_constraint(ConstraintKind::Coincident { p: o, q: 0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::LineAngle { l: axis, value: 25f64.to_radians() }, None).unwrap();
    let shape = spans(&sk, &member_points(&sk));
    let seed = seed_of(&sk);
    let (_, x) = line_pts_ids(&sk, axis);
    assert_eq!(seed.placed_by[o], Some(Placement::TwoLoci { a: 0, b: 0, transversal: true }));
    assert_eq!(seed.placed_by[x], Some(Placement::TwoLoci { a: o, b: o, transversal: true }), "{seed:?}");
    for p in member_points(&sk) {
        assert_eq!(seed.placed_by[p], Some(Placement::TwoLoci { a: o, b: o, transversal: true }), "member {p}: {seed:?}");
    }
    assert_eq!(seed.radius[c], Some(5.0));
    let rows = sk.frame_rows();
    let at = |i: usize| seed.pos[i].unwrap();
    let d = at(x) - at(o);
    assert!((d.len() - rows[0].length).abs() < 1e-12 && (d.angle() - 25f64.to_radians()).abs() < 1e-12);
    for (p, [u, w]) in &rows[0].points {
        assert!(at(*p).dist(at(o) + d * *u + d.perp() * *w) < 1e-12);
    }
    let rep = constructed_whole(&mut sk);
    assert!(rep.ok() && rep.dof == 0 && rep.iterations == 0, "{rep:?}");
    assert!(spans(&sk, &member_points(&sk)).iter().zip(&shape).all(|(a, b)| (a - b).abs() < 1e-9));
    let (a, b) = line_pts(&sk, l[0]);
    assert!(((b - a).angle() - 25f64.to_radians()).abs() < 1e-9, "the group turned with its axis");
}

/// A rigid group whose two corners are coincident with two fixed points is a cluster (its axis
/// pair grown by the frame) that lands on them exactly.
#[test]
fn the_seed_lands_a_rigid_group_on_two_fixed_points() {
    use crate::construct::Placement;
    let (mut sk, l, c, o, axis) = profile_group(GroupScale::Fixed);
    let (corner, _) = line_pts_ids(&sk, l[0]);
    let (_, far) = line_pts_ids(&sk, l[1]);
    let diagonal = sk.points[far].pos - sk.points[corner].pos;
    let g1 = sk.add_point(v(100.0, -30.0), None).unwrap();
    let turn = Vec2::from_angle(25f64.to_radians());
    let g2 = sk.add_point(v(100.0, -30.0) + turn * diagonal.x + turn.perp() * diagonal.y, None).unwrap();
    for (g, p) in [(g1, corner), (g2, far)] {
        sk.add_constraint(ConstraintKind::Fix { p: g }, None).unwrap();
        sk.add_constraint(ConstraintKind::Coincident { p: g, q: p }, None).unwrap();
    }
    let shape = spans(&sk, &member_points(&sk));
    let seed = seed_of(&sk);
    let (_, x) = line_pts_ids(&sk, axis);
    for p in member_points(&sk).into_iter().filter(|p| ![corner, far].contains(p)).chain([o, x]) {
        assert_eq!(seed.placed_by[p], Some(Placement::Cluster), "point {p}: {seed:?}");
    }
    let rep = constructed_whole(&mut sk);
    assert!(rep.ok() && rep.dof == 0 && rep.iterations == 0, "{rep:?}");
    assert!(spans(&sk, &member_points(&sk)).iter().zip(&shape).all(|(a, b)| (a - b).abs() < 1e-9));
    assert!(sk.points[corner].pos.dist(v(100.0, -30.0)) < 1e-12);
    assert!((sk.radius(c).unwrap() - 5.0).abs() < 1e-12);
}

/// A free group sized by a length between members has no rigid pair to construct from: LM
/// places it. With its origin and one member pinned, the frame gives the axis end, and the seed
/// constructs it after all, its circle's radius included.
#[test]
fn a_free_group_is_left_to_lm_unless_two_of_its_points_are_placed() {
    use crate::construct::Placement;
    let (sk, l, c, o, axis) = profile_group(GroupScale::Free);
    let (_, x) = line_pts_ids(&sk, axis);
    let mut sized = sk.clone();
    sized.add_constraint(ConstraintKind::Coincident { p: o, q: 0 }, None).unwrap();
    sized.add_constraint(ConstraintKind::Horizontal { l: axis }, None).unwrap();
    sized.add_constraint(ConstraintKind::Length { l: l[0], value: 80.0 }, None).unwrap();
    let seed = seed_of(&sized);
    assert!(seed.placed_by[x].is_none() && member_points(&sized).iter().all(|p| seed.placed_by[*p].is_none()), "{seed:?}");
    assert!(seed.radius[c].is_none());
    crate::solver::lm_vars::take();
    let rep = seeded(true, || solve(&mut sized));
    assert!(crate::solver::lm_vars::take() > 0);
    assert!(rep.ok() && rep.dof == 0, "{rep:?}");
    let (a, b) = line_pts(&sized, l[1]);
    assert!((a.dist(b) - 40.0).abs() < 1e-9 && (sized.radius(c).unwrap() - 10.0).abs() < 1e-9);

    let mut pinned = sk.clone();
    let (corner, _) = line_pts_ids(&pinned, l[0]);
    let g = pinned.add_point(v(-50.0, -12.0), None).unwrap();
    pinned.add_constraint(ConstraintKind::Fix { p: g }, None).unwrap();
    pinned.add_constraint(ConstraintKind::Coincident { p: o, q: 0 }, None).unwrap();
    pinned.add_constraint(ConstraintKind::Coincident { p: corner, q: g }, None).unwrap();
    let seed = seed_of(&pinned);
    assert_eq!(seed.placed_by[x], Some(Placement::TwoLoci { a: corner, b: corner, transversal: true }), "{seed:?}");
    let grown = v(-50.0, -12.0).len() / v(10.0, 5.0).dist(v(30.0, 15.0));
    assert!(seed.radius[c].is_some_and(|r| (r - 5.0 * grown).abs() < 1e-9), "{:?}", seed.radius[c]);
    let rep = constructed_whole(&mut pinned);
    assert!(rep.ok() && rep.dof == 0 && rep.iterations == 0, "{rep:?}");
}

/// The constraints a group holds are not read by the seed: a group turned off them (its
/// horizontals no longer hold) is constructed from its frame alone.
#[test]
fn the_seed_reads_no_constraint_a_group_holds() {
    let (mut sk, l, _, o, axis) = profile_group(GroupScale::Fixed);
    let slope =
        sk.add_line(v(-50.0, 0.0), v(-50.0 + 30f64.to_radians().det_cos() * 20.0, 30f64.to_radians().det_sin() * 20.0), None, None, None).unwrap();
    sk.curves[slope].fixed = true;
    sk.add_constraint(ConstraintKind::Parallel { a: axis, b: slope }, None).unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: o, q: 0 }, None).unwrap();
    let seed = seed_of(&sk);
    assert!(member_points(&sk).iter().all(|p| seed.placed_by[*p].is_some()), "{seed:?}");
    let rep = constructed_whole(&mut sk);
    assert!(rep.ok() && rep.dof == 0, "{rep:?}");
    let (a, b) = line_pts(&sk, l[0]);
    assert!(((b - a).angle() - 30f64.to_radians()).abs() < 1e-9, "the held horizontal no longer holds");
}

/// Ungrouping a free group that a length resized scales its held plain dimensions with it; they
/// all hold, and the sketch stays solved.
#[test]
fn ungrouping_a_resized_free_group_keeps_its_dimensions_at_the_new_size() {
    let mut sk = Sketch::new();
    let (l, c) = group_profile(&mut sk);
    let mut ids = group_ids(&sk, &l);
    ids.push(sk.curves[c].id.clone());
    let made = sk.make_group(&ids, GroupScale::Free, None, None).unwrap();
    sk.add_constraint(ConstraintKind::Length { l: l[0], value: 80.0 }, None).unwrap();
    assert!(solve(&mut sk).ok());
    let (_, released) = sk.ungroup(&made.group).unwrap();
    assert_eq!(released.restored, made.held, "{released:?}");
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    let value = |sk: &Sketch, kind: fn(&ConstraintKind) -> bool| sk.constraints.iter().find(|k| kind(&k.kind)).and_then(|k| k.kind.value());
    assert!(value(&sk, |k| matches!(k, ConstraintKind::Radius { .. })).is_some_and(|r| (r - 10.0).abs() < 1e-9));
    let (a, b) = line_pts(&sk, l[1]);
    assert!((a.dist(b) - 40.0).abs() < 1e-9);
}

/// Ungrouping a rigid group turned by a constraint outside it drops the held relations that no
/// longer hold (the rectangle's horizontals and verticals) and keeps the rest; the sketch stays
/// solved.
#[test]
fn ungrouping_a_turned_group_drops_the_relations_that_no_longer_hold() {
    let mut sk = Sketch::new();
    let (l, c) = group_profile(&mut sk);
    let mut ids = group_ids(&sk, &l);
    ids.push(sk.curves[c].id.clone());
    let made = sk.make_group(&ids, GroupScale::Fixed, None, None).unwrap();
    let slope =
        sk.add_line(v(-50.0, 0.0), v(-50.0 + 30f64.to_radians().det_cos() * 20.0, 30f64.to_radians().det_sin() * 20.0), None, None, None).unwrap();
    sk.curves[slope].fixed = true;
    sk.add_constraint(ConstraintKind::Parallel { a: l[0], b: slope }, None).unwrap();
    assert!(solve(&mut sk).ok());
    let (_, released) = sk.ungroup(&made.group).unwrap();
    assert_eq!(released.dropped.len(), 4, "the horizontals and verticals: {released:?}");
    assert_eq!(released.restored.len(), 3, "the lengths and the radius: {released:?}");
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
}

/// The axis length is set from how far the curves reach from the origin, so a tiny shape far from
/// a given origin still makes a group a design can be read back with.
#[test]
fn a_group_far_from_its_origin_stays_readable() {
    let mut sk = Sketch::new();
    let l = sk.add_line(v(5000.0, 0.0), v(5000.002, 0.0), None, None, None).unwrap();
    let ids = group_ids(&sk, &[l]);
    sk.make_group(&ids, GroupScale::Fixed, Some(0), None).unwrap();
    assert!(sk.validate_groups().is_ok(), "{:?}", sk.groups);
    assert_eq!(sk.groups[0].length, 5000.0);
    // A curve in no group takes a name at the limit and refuses one past it, for the name.
    let free = sk.add_line(v(0.0, 0.0), v(10.0, 0.0), None, None, None).unwrap();
    let free = group_ids(&sk, &[free]);
    assert!(sk.clone().make_group(&free, GroupScale::Fixed, None, Some("x".repeat(MAX_GROUP_NAME))).is_ok());
    let err = sk.clone().make_group(&free, GroupScale::Fixed, None, Some("x".repeat(MAX_GROUP_NAME + 1))).unwrap_err();
    assert!(err.to_string().contains("name"), "{err}");
}

/// A deleted member leaves the group with only the points its other members use.
#[test]
fn a_removed_members_own_points_leave_the_group() {
    let mut sk = Sketch::new();
    let (l, _) = group_profile(&mut sk);
    let ids = group_ids(&sk, &l[..2]);
    sk.make_group(&ids, GroupScale::Fixed, None, None).unwrap();
    let CurveKind::Line { a: corner, .. } = sk.curves[l[0]].kind else { panic!("a line") };
    let corner = sk.points[corner].id.clone();
    sk.remove_curves(&[l[0]]);
    assert!(sk.point_index(&corner).is_some(), "the left side still uses it");
    assert!(sk.groups[0].points.iter().all(|(p, _)| *p != corner), "{:?}", sk.groups[0].points);
    assert_eq!(sk.groups[0].points.len(), 2);
}

/// A scale this version doesn't know reads as fixed, so the sketch still opens.
#[test]
fn an_unknown_group_scale_reads_as_fixed() {
    let mut sk = Sketch::new();
    let (l, _) = group_profile(&mut sk);
    let ids = group_ids(&sk, &l);
    sk.make_group(&ids, GroupScale::Free, None, None).unwrap();
    let saved = serde_json::to_string(&sk).unwrap().replace("\"free\"", "\"elastic\"");
    let back: Sketch = serde_json::from_str(&saved).unwrap();
    assert_eq!(back.groups[0].scale, GroupScale::Fixed);
}

#[test]
fn a_group_axis_gets_a_tidy_length() {
    use crate::group::tidy;
    assert_eq!(tidy(7.07), 5.0);
    assert_eq!(tidy(8.0), 10.0);
    assert_eq!(tidy(1.4), 1.0);
    assert_eq!(tidy(0.03), 0.02);
    assert_eq!(tidy(160.0), 200.0);
}

/// Inserting a dense drawing searched the whole sketch for every new id, so the insert took time
/// in proportion to the square of its size (about 40 s for 60000 lines). A batch searches no
/// sketch for an id, and gives the points and curves exactly the ids, checks and refusals that
/// adding them one at a time does, including after ids a damaged counter would reuse.
#[test]
fn a_batch_adds_points_and_curves_without_searching_for_ids() {
    let mut base = Sketch::new();
    base.add_point(v(0.0, 0.0), Some("p2")).unwrap();
    base.add_point(v(1.0, 0.0), Some("l1")).unwrap();
    let mut one_by_one = base.clone();
    let mut batched = base.clone();
    let lines = 2000;
    for i in 0..lines {
        let (x, y) = (f64::from(i % 50), f64::from(i / 50));
        let a = one_by_one.add_point(v(x, y), None).unwrap();
        let b = one_by_one.add_point(v(x + 0.5, y + 0.5), None).unwrap();
        one_by_one.add_curve(CurveKind::Line { a, b }, None).unwrap();
    }
    ID_SCANS.with(|c| c.set(0));
    {
        let mut batch = batched.batch();
        for i in 0..lines {
            let (x, y) = (f64::from(i % 50), f64::from(i / 50));
            let a = batch.add_point(v(x, y), None).unwrap();
            let b = batch.add_point(v(x + 0.5, y + 0.5), None).unwrap();
            batch.add_curve(CurveKind::Line { a, b }, None).unwrap();
        }
        assert!(matches!(batch.add_point(v(0.0, 0.0), Some("p2")), Err(SketchError::Duplicate(_))), "a taken id is refused");
        assert!(matches!(batch.add_curve(CurveKind::Line { a: 0, b: usize::MAX }, None), Err(SketchError::Invalid(_))), "the same checks");
        assert_eq!(batch.sketch().points.len(), one_by_one.points.len());
    }
    assert_eq!(ID_SCANS.with(std::cell::Cell::get), 0, "id searches of the whole sketch in a batch");
    assert_eq!(batched, one_by_one, "the same ids as one at a time");
    assert_eq!(batched.fresh("p").unwrap(), one_by_one.fresh("p").unwrap(), "the counters carry on alike");
}

/// #28869: a link refused partway (its link and id already made when the sketch has no room for
/// its curves) is dropped whole by going back to the mark taken before it, id counters
/// included; a link that fits is made after it exactly as on the sketch it was never tried on.
#[test]
fn dropping_what_a_failed_link_added_gives_the_sketch_back() {
    use crate::{LinkGeom, LinkKind, LinkSource};
    let mut sk = Sketch::new();
    let c = sk.add_point(v(0.0, 0.0), None).unwrap();
    {
        let mut batch = sk.batch();
        for _ in 1..crate::limits::max_curves() {
            batch.add_curve(CurveKind::Circle { c, r: 1.0 }, None).unwrap();
        }
    }
    let before = sk.clone();
    let mark = sk.added_mark();
    let two = [LinkGeom::Line(v(0.0, 5.0), v(9.0, 5.0)), LinkGeom::Line(v(0.0, 7.0), v(9.0, 7.0))];
    assert!(matches!(sk.add_link(LinkKind::Project, LinkSource::Origin, &two), Err(SketchError::TooLarge)));
    assert_eq!(sk.links.len(), 1, "the link was made before its curves were refused");
    sk.drop_added(mark);
    assert_eq!(sk, before, "points, curves, links and counters as before");
    let one = &two[..1];
    let mut untried = before.clone();
    assert_eq!(
        sk.add_link(LinkKind::Project, LinkSource::Origin, one).unwrap(),
        untried.add_link(LinkKind::Project, LinkSource::Origin, one).unwrap()
    );
    assert_eq!(sk, untried);
}

/// A fillet whose corner the solve leaves where it is stays that corner's arc, even when the
/// reference it is judged against (the positions before a move, here the corner mirrored) shows
/// it the other way round: ending its sweep where it started is no turn of the corner, and
/// swapping its ends would make the fillet its long complement. A corner of 135° (lines turning
/// by 45°), all its points fixed.
#[test]
fn a_fillet_the_solve_leaves_in_place_keeps_its_short_arc_against_a_mirrored_reference() {
    let mut sk = Sketch::new();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let l1 = sk.add_line(v(10.0, 10.0), v(35.0, 10.0), None, None, None).unwrap();
    let CurveKind::Line { b: ta, .. } = sk.curves[l1].kind else { panic!() };
    let end = v(35.0 + 5.0 * s, 15.0 - 5.0 * s);
    let arc = sk.add_arc(v(35.0, 15.0), v(35.0, 10.0), end, [None, Some(ta), None], None).unwrap();
    let CurveKind::Arc { b: tb, .. } = sk.curves[arc].kind else { panic!() };
    let l2 = sk.add_line(end, end + v(10.0, 10.0), Some(tb), None, None).unwrap();
    sk.add_constraint(ConstraintKind::Radius { c: arc, value: 5.0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: l1, b: arc }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: l2, b: arc }, None).unwrap();
    for p in &mut sk.points {
        p.fixed = true;
    }
    assert!(solve(&mut sk).ok());
    assert!((sweep_deg(&sk, arc) - 45.0).abs() < 1e-6, "sweep {}", sweep_deg(&sk, arc));
    let mirrored: Vec<Vec2> = sk.points.iter().map(|p| v(80.0 - p.pos.x, p.pos.y)).collect();
    let rep = solve_with(&mut sk, &Hold::default(), Some(&mirrored), Analysis::Full, None);
    assert!(rep.ok(), "{rep:?}");
    assert!((sweep_deg(&sk, arc) - 45.0).abs() < 1e-6, "sweep {}", sweep_deg(&sk, arc));
    assert!(lines_leave_the_arc(&sk, arc, [l1, l2]));
}

/// A fillet over three quarters of a turn (the round end of a drop shape) whose corner really
/// mirrored, its arc's ends as they were, stays the long arc its lines leave: judged against the
/// corner before the mirror its sweep jumps, but its lines already leave it, so no swap makes it
/// the short complement with both lines cutting back through it.
#[test]
fn a_mirrored_fillet_over_three_quarters_of_a_turn_stays_the_arc_its_lines_leave() {
    let mut sk = Sketch::new();
    let (fa, fb) = (-FRAC_PI_2, -FRAC_PI_2 + 300f64.to_radians());
    let (pa, pb) = (Vec2::from_angle(fa) * 5.0, Vec2::from_angle(fb) * 5.0);
    let (da, db) = (v(-fa.det_sin(), fa.det_cos()), v(-fb.det_sin(), fb.det_cos()));
    let l1 = sk.add_line(pa - da * 10.0, pa, None, None, None).unwrap();
    let CurveKind::Line { b: ta, .. } = sk.curves[l1].kind else { panic!() };
    let arc = sk.add_arc(v(0.0, 0.0), pa, pb, [None, Some(ta), None], None).unwrap();
    let CurveKind::Arc { b: tb, .. } = sk.curves[arc].kind else { panic!() };
    let l2 = sk.add_line(pb, pb + db * 10.0, Some(tb), None, None).unwrap();
    sk.add_constraint(ConstraintKind::Radius { c: arc, value: 5.0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: l1, b: arc }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: l2, b: arc }, None).unwrap();
    assert!(lines_leave_the_arc(&sk, arc, [l1, l2]));
    let before: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
    for p in &mut sk.points {
        p.pos = v(-p.pos.x, p.pos.y);
        p.fixed = true;
    }
    let rep = solve_with(&mut sk, &Hold::default(), Some(&before), Analysis::Full, None);
    assert!(rep.ok(), "{rep:?}");
    assert!((sweep_deg(&sk, arc) - 300.0).abs() < 1e-6, "sweep {}", sweep_deg(&sk, arc));
    assert!(lines_leave_the_arc(&sk, arc, [l1, l2]));
}

/// #10521: a circle drawn twice inside a ring is one hole of the ring, not two. The ring between
/// the outer circles keeps the area of the disc less that hole once.
#[test]
fn a_circle_drawn_twice_is_one_hole() {
    for twin_radius in [1.6, 1.6 + 8.9e-11, 1.6 - 8.9e-11] {
        let mut b = Sketch::new();
        let inner = b.add_circle(v(0.0, 0.0), 1.6, None, None).unwrap();
        let twin = b.add_circle(v(0.0, 0.0), twin_radius, None, None).unwrap();
        let middle = b.add_circle(v(0.0, 0.0), 3.25, None, None).unwrap();
        let outer = b.add_circle(v(0.0, 0.0), 4.0, None, None).unwrap();
        let ps = find_profiles(&b);
        let disc = |r: f64| PI * r * r;
        let of = |c: usize| ps.iter().find(|p| p.outer_curves == vec![b.curves[c].id.clone()]).unwrap_or_else(|| panic!("no profile for curve {c}"));
        assert!((of(inner).area - disc(1.6)).abs() < 1e-6);
        assert!((of(twin).area - disc(1.6)).abs() < 1e-6);
        // The ring around the twins has one hole: 33.18 - 8.04.
        let ring = of(middle);
        assert_eq!(ring.hole_curves.len(), 1, "radius {twin_radius}: {:?}", ring.hole_curves);
        assert!((ring.area - (disc(3.25) - disc(1.6))).abs() < 1e-6, "radius {twin_radius}: {}", ring.area);
        assert!((of(outer).area - (disc(4.0) - disc(3.25))).abs() < 1e-6);
    }
}

/// A short piece with no other piece beside it is a gap, not a point (#14520 review): a square
/// whose top-left ends miss by 0.00003 splits its left side where the top line ends, and the
/// 0.00003 piece left above that stays open, as the import's tighter join tolerance asked.
#[test]
fn profiles_keep_a_lone_short_piece_open() {
    let mut sk = Sketch::new();
    let p = |sk: &mut Sketch, x: f64, y: f64| sk.add_point(v(x, y), None).unwrap();
    let bottom_left = p(&mut sk, 0.0, 0.0);
    let bottom_right = p(&mut sk, 10.0, 0.0);
    let right_bottom = p(&mut sk, 10.00005, 0.0);
    let top_right = p(&mut sk, 10.0, 10.0);
    let top_left = p(&mut sk, 0.0, 10.0);
    let left_top = p(&mut sk, 0.0, 10.00003);
    let left_bottom = p(&mut sk, 0.0, 0.00004);
    sk.add_line_pts(bottom_left, bottom_right, None).unwrap();
    sk.add_line_pts(right_bottom, top_right, None).unwrap();
    sk.add_line_pts(top_right, top_left, None).unwrap();
    sk.add_line_pts(left_top, left_bottom, None).unwrap();
    let ps = find_profiles(&sk);
    assert!(ps.is_empty(), "{ps:?}");
}

/// Scaling a fit spline's points and tangent handles scales its curve alike: a handle is measured
/// against the chords beside its point, not an absolute length (#6502).
#[test]
fn scaling_a_spline_with_handles_scales_its_curve() {
    let p = [Vec2::new(0.0, 0.0), Vec2::new(8.0, 6.0), Vec2::new(17.0, 2.0), Vec2::new(25.0, 10.0)];
    let mut handles = crate::curves::fit_tangent_handles(&p, false).unwrap();
    // A turned handle, so the curve is not the natural one.
    handles[1] += Vec2::new(1.5, -2.0);
    let before = crate::curves::fit_beziers_with_handles(&p, &handles, false).unwrap();
    for f in [0.1, 3.0] {
        let scaled: Vec<Vec2> = p.iter().map(|q| *q * f).collect();
        let scaled_handles: Vec<Vec2> = handles.iter().map(|q| *q * f).collect();
        let after = crate::curves::fit_beziers_with_handles(&scaled, &scaled_handles, false).unwrap();
        for (a, b) in after.iter().zip(&before) {
            for (x, y) in a.iter().zip(b) {
                assert!(x.dist(*y * f) < 1e-9 * f.max(1.0), "scale {f}: {x:?} vs {:?}", *y * f);
            }
        }
    }
}

/// Deleting a point a spline with tangent handles needs removes the spline, its tangent lines
/// and its handle points: the sketch stays valid (#6502).
#[test]
fn deleting_a_fit_point_takes_the_splines_tangent_lines() {
    let mut sk = Sketch::new();
    let pts: Vec<usize> = [v(0.0, 0.0), v(8.0, 6.0), v(17.0, 2.0), v(25.0, 10.0)].iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
    let fit = pts[1];
    let spline = sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
    sk.add_spline_handles(spline).unwrap();
    let before = sk.points.len();
    sk.remove_points(&[fit]);
    assert!(sk.curves.iter().all(|c| c.spline_handle_of.is_none()), "no tangent line is left without its spline");
    assert!(!sk.curves.iter().any(|c| matches!(c.kind, CurveKind::Spline { .. })));
    assert_eq!(sk.points.len(), before - 1 - 4, "the point and the four handle points go");
    sk.validate_spline_handles().unwrap();
}

/// #6502: a fit spline without stored handles previews them where storing them puts them; a
/// spline with handles, or a control point spline, previews none.
#[test]
fn spline_handle_preview_matches_the_stored_handles() {
    let mut sk = Sketch::new();
    let fit = [Vec2::new(-40.0, 0.0), Vec2::new(-15.0, 20.0), Vec2::new(15.0, -10.0), Vec2::new(40.0, 10.0)];
    let pts: Vec<usize> = fit.iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
    let spline = sk.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
    let preview = sk.spline_handle_preview(spline).expect("a fit spline previews its handles");
    assert_eq!(preview.len(), fit.len());
    sk.add_spline_handles(spline).unwrap();
    let CurveKind::Spline { handles, .. } = &sk.curves[spline].kind else { panic!("a fit spline") };
    for (shown, stored) in preview.iter().zip(handles) {
        assert!(shown.dist(sk.point(*stored).unwrap()) < 1e-12, "{shown:?}");
    }
    assert!(sk.spline_handle_preview(spline).is_none(), "stored handles are not previewed");
    let control_pts: Vec<usize> = fit.iter().map(|p| sk.add_point(*p + Vec2::new(0.0, 50.0), None).unwrap()).collect();
    let control = sk
        .add_curve(CurveKind::Spline { pts: control_pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None)
        .unwrap();
    assert!(sk.spline_handle_preview(control).is_none(), "a control point spline has no tangent handles");
}

/// #18208: a circle, two lines from its centre out through it, and a control point spline that
/// starts and ends on the circle where the lines cross it, leaving it almost along it. The
/// spline's first end lies on the circle 3e-5 from where a line crosses it: both meet the circle,
/// at points of their own, and the circle's inside is the two sectors between the lines, not one
/// undivided disc.
#[test]
fn a_spline_ending_where_two_lines_cross_a_circle_does_not_stop_the_cut() {
    let mut sk = Sketch::new();
    let r = 2.08;
    sk.add_circle(v(0.0, 0.0), r, None, Some("c1")).unwrap();
    let cv = [
        (-1.727760430510585, 1.1581208460545203),
        (-1.7704551754195035, 1.094427793845791),
        (-1.8602686108707067, 0.9619954455824853),
        (-2.0082668311785956, 0.7482309290893508),
        (-2.219918047810436, 0.42227985400531376),
        (-2.4408969965995033, -0.09621730104241367),
        (-2.5360940677424186, -0.7532678214689044),
        (-2.4340454808767036, -1.5175745701115857),
        (-2.0845665468250067, -2.3055516872134776),
        (-1.4616201843226249, -3.0142984576608765),
        (-0.5691438973918427, -3.545842586159598),
        (0.5535051037034185, -3.8351698654996227),
        (1.8252405439979082, -3.876806028057485),
        (3.1374196092359834, -3.7063066966936202),
        (4.367267459489966, -3.3826441317751934),
        (5.391205060448057, -2.970995008891002),
        (6.098209331164398, -2.525713439011632),
        (6.403442080233015, -2.0733146725545795),
        (6.262610660565516, -1.5949276792607097),
        (5.661213970461664, -1.0413092615229984),
        (4.604324454961728, -0.3477302113751667),
        (3.406490096727586, 0.37153166754270006),
        (2.3171321631198345, 1.02664386274606),
        (1.5071019575283753, 1.5177797574350105),
        (1.0811389357099106, 1.7769464262380543),
    ];
    let pts: Vec<usize> = cv.iter().map(|&(x, y)| sk.add_point(v(x, y), None).unwrap()).collect();
    sk.add_curve(CurveKind::Spline { pts, control: true, degree: 5, periodic: false, nurbs: None, handles: Vec::new() }, Some("s1")).unwrap();
    sk.add_line(v(0.0, 0.0), v(-2.3016510816076967, 1.5428434089881773), None, None, Some("l1")).unwrap();
    sk.add_line(v(0.0, 0.0), v(1.440261156344587, 2.367194814046595), None, None, Some("l2")).unwrap();
    let areas: Vec<f64> = find_profiles(&sk).iter().map(|p| p.area).collect();
    // The two sectors and the band between the circle and the spline.
    assert_eq!(areas.len(), 3, "{areas:?}");
    // The sectors' areas in mm² as the issue reports them for the circle and the two lines alone
    // (87.5° and the rest of the disc of radius 2.08, given to four decimals). On main the disc
    // stays whole, one profile of 13.5918.
    for want in [3.3029, 10.2889] {
        assert!(areas.iter().any(|a| (a - want).abs() < 1e-4), "no sector of {want}: {areas:?}");
    }
}

/// A band of rounded caps over the top of a ring (two arcs of radius 15 tangent to the ring's
/// sides, joined by a line). On the left the cap's arc and the ring's corner arc leave the ring's
/// side along one tangent, apart only by the solver's round-off; on the right the cap's arc ends
/// a hair short of the top line's end. Both corners must still close the band.
#[test]
fn a_cap_whose_arcs_leave_a_ring_along_its_sides_closes_a_profile() {
    for lift in [1e-6, -1e-6] {
        let mut sk = Sketch::new();
        let p = |sk: &mut Sketch, x: f64, y: f64| sk.add_point(v(x, y), None).unwrap();
        // The ring: sides from y = -100 to 0, corners of radius 6, top at y = 6.
        let (bl, left, left_top) = (p(&mut sk, 0.0, -100.0), p(&mut sk, 0.0, 0.0), p(&mut sk, 6.0, 6.0));
        let (right_top, right, br) = (p(&mut sk, 94.0, 6.0), p(&mut sk, 100.0, 0.0), p(&mut sk, 100.0, -100.0));
        sk.add_line_pts(bl, left, None).unwrap();
        sk.add_arc(v(6.0, 0.0), v(6.0, 6.0), v(0.0, 0.0), [None, Some(left_top), Some(left)], None).unwrap();
        sk.add_line_pts(left_top, right_top, None).unwrap();
        sk.add_arc(v(94.0, 0.0), v(100.0, 0.0), v(94.0, 6.0), [None, Some(right), Some(right_top)], None).unwrap();
        sk.add_line_pts(right, br, None).unwrap();
        sk.add_line_pts(br, bl, None).unwrap();
        // The cap: its left arc's centre a round-off off the ring's side, its right arc ending
        // 2e-5 along the top line from the line's end.
        let (cap_left, cap_right) = (p(&mut sk, 15.0, 15.0), p(&mut sk, 85.0, 15.0));
        sk.add_arc(v(15.0, lift), v(15.0, 15.0), v(0.0, 0.0), [None, Some(cap_left), Some(left)], None).unwrap();
        sk.add_line_pts(cap_right, cap_left, None).unwrap();
        let short = v(85.0 + 2e-5, (225.0 - 4e-10_f64).sqrt());
        sk.add_arc(v(85.0, 0.0), v(100.0, 0.0), short, [None, Some(right), None], None).unwrap();
        let ps = find_profiles(&sk);
        let band = ps.iter().find(|p| p.outer_curves.contains(&sk.curves[6].id));
        let Some(band) = band else { panic!("lift {lift}: no profile through the cap: {ps:?}") };
        // The cap less the ring's rounded top: 70 x 15 + two quarter discs of 15 - (88 x 6 + two of 6).
        let want = 70.0 * 15.0 + PI * 225.0 / 2.0 - (88.0 * 6.0 + PI * 36.0 / 2.0);
        assert!((band.area - want).abs() < 1e-3, "lift {lift}: {} vs {want}", band.area);
        for p in &ps {
            assert!(p.region.outer.is_closed(1e-6), "lift {lift}: {:?}", p.outer_curves);
        }
    }
}

/// #44850: two arcs whose ends miss by 2e-5 at a corner, where the second starts on the first a
/// hair short of its end. The second arc's start lies 5.9e-6 inside the first one's circle, and
/// it is 1.9e-5 back from that arc's end; the two circles cross 2.5e-5 back from it. Drawn in
/// either order, the profile is the first arc up to the crossing and the second arc whole. With the
/// first arc drawn first, the outline also ran on to the first arc's end and back to the crossing,
/// a third piece, and an extrusion with a taper was refused.
#[test]
fn an_arc_starting_on_another_short_of_its_end_meets_it_where_they_cross() {
    let (c0, s0) = (v(-0.1635039705907087, -5.518077011735267), v(8.875008325668947, -4.602083832065425));
    let e0 = v(-9.13192380149508, -4.068527505343759);
    let (c1, s1) = (v(0.06206633061310751, 2.0943099551591935), v(-9.131914955288222, -4.068509568102494));
    let (r0, r1, d) = (c0.dist(s0), c1.dist(s1), c0.dist(c1));
    // The circles' common chord is square to the line of centres, `a` from c0 and `d - a` from
    // c1, and `h` long on each side of it. Its end at this corner is the one nearer e0.
    let a = (d * d + r0 * r0 - r1 * r1) / (2.0 * d);
    let h = (r0 * r0 - a * a).sqrt();
    let (along, across) = ((c1 - c0) / d, (c1 - c0).perp() / d);
    let crossing = [c0 + along * a + across * h, c0 + along * a - across * h].into_iter().min_by(|p, q| p.dist(e0).total_cmp(&q.dist(e0))).unwrap();
    // Each arc is the part of its circle inside the other circle, so the region is where the two
    // discs overlap: the segment of each disc beyond the chord, a sector less a triangle.
    let lens = r0 * r0 * (a / r0).det_acos() - a * h + r1 * r1 * ((d - a) / r1).det_acos() - (d - a) * h;
    for first in [0, 1] {
        let mut sk = Sketch::new();
        let shared = sk.add_point(s0, None).unwrap();
        for k in [first, 1 - first] {
            match k {
                0 => sk.add_arc(c0, s0, e0, [None, Some(shared), None], Some("c0")),
                _ => sk.add_arc(c1, s1, s0, [None, None, Some(shared)], Some("c1")),
            }
            .unwrap();
        }
        let ps = find_profiles(&sk);
        assert_eq!(ps.len(), 1, "arc {first} first: {ps:?}");
        assert!((ps[0].area - lens).abs() < 1e-9, "arc {first} first: {} vs {lens}", ps[0].area);
        let pieces = ps[0].outer_pieces(&sk).unwrap();
        let piece = |id: &str| pieces.iter().find(|p| p.curve == id).unwrap();
        assert_eq!(pieces.len(), 2, "arc {first} first: {pieces:?}");
        assert!(piece("c0").start.dist(s0) < 1e-9 && piece("c0").end.dist(crossing) < 1e-9, "arc {first} first: {pieces:?}");
        assert!(piece("c1").start.dist(crossing) < 1e-9 && piece("c1").end.dist(s0) < 1e-9, "arc {first} first: {pieces:?}");
    }
}

/// #44850 with more curves at that corner: a line from the first arc's end, and a chord from the
/// second arc's start to a point further along that arc, so that two curves start there. Drawn in
/// any of the 24 orders, and mirrored (the first arc then runs from that corner, not to it), the
/// profiles are the same two: the segment the chord cuts off the second arc, and the rest of the
/// lens. No piece of either runs on past the crossing to the first arc's end. With the line drawn
/// before the first arc, the second arc's start took the corner's node before the cut had one, and
/// a curve that started there later took the cut's node: one point was two nodes.
#[test]
fn curves_at_the_corner_of_an_arc_starting_on_another_meet_there_in_any_order() {
    let (c0, s0) = (v(-0.1635039705907087, -5.518077011735267), v(8.875008325668947, -4.602083832065425));
    let e0 = v(-9.13192380149508, -4.068527505343759);
    let (c1, s1) = (v(0.06206633061310751, 2.0943099551591935), v(-9.131914955288222, -4.068509568102494));
    let (r0, r1, d) = (c0.dist(s0), c1.dist(s1), c0.dist(c1));
    // The lens the two arcs bound, as in the test above; the chord splits it in two. The chord's
    // start goes onto the corner, which can be as far from it as the 2e-5 between the two arcs'
    // ends: over the chord's 2 r1 sin 0.3 = 6.5 mm, that moves the areas by 2e-5 * 6.5 / 2 at most.
    let a = (d * d + r0 * r0 - r1 * r1) / (2.0 * d);
    let h = (r0 * r0 - a * a).sqrt();
    let lens = r0 * r0 * (a / r0).det_acos() - a * h + r1 * r1 * ((d - a) / r1).det_acos() - (d - a) * h;
    // The chord's far end, on the second arc 0.6 rad on from its start.
    let q = c1 + Vec2::from_angle((s1 - c1).angle() + 0.6) * r1;
    let line_end = e0 + v(-3.0, 0.5);
    for mirror in [false, true] {
        let m = |p: Vec2| if mirror { v(-p.x, p.y) } else { p };
        let mut seen: Option<Vec<(Vec<String>, f64)>> = None;
        let mut orders: Vec<Vec<usize>> = vec![vec![0]];
        for k in 1..4 {
            orders = orders.into_iter().flat_map(|o| (0..=k).map(move |at| [&o[..at], &[k], &o[at..]].concat())).collect();
        }
        assert_eq!(orders.len(), 24);
        for order in orders {
            let mut sk = Sketch::new();
            let [shared, corner, start, far, chord_end] = [s0, e0, s1, line_end, q].map(|p| sk.add_point(m(p), None).unwrap());
            for k in &order {
                match (k, mirror) {
                    (0, false) => sk.add_arc(c0, s0, e0, [None, Some(shared), Some(corner)], Some("c0")),
                    (0, true) => sk.add_arc(m(c0), m(e0), m(s0), [None, Some(corner), Some(shared)], Some("c0")),
                    (1, false) => sk.add_arc(c1, s1, s0, [None, Some(start), Some(shared)], Some("c1")),
                    (1, true) => sk.add_arc(m(c1), m(s0), m(s1), [None, Some(shared), Some(start)], Some("c1")),
                    (2, _) => sk.add_line_pts(corner, far, Some("line")),
                    _ => sk.add_line_pts(start, chord_end, Some("chord")),
                }
                .unwrap();
            }
            let what = format!("mirrored {mirror}, order {order:?}");
            let ps = find_profiles(&sk);
            let mut got: Vec<(Vec<String>, f64)> = ps
                .iter()
                .map(|p| {
                    let pieces = p.outer_pieces(&sk).unwrap();
                    assert!(pieces.iter().all(|x| x.start.dist(x.end) > ENDPOINT_JOIN_TOL), "{what}: {pieces:?}");
                    let mut ids: Vec<String> = pieces.iter().map(|x| x.curve.clone()).collect();
                    ids.sort();
                    (ids, p.area)
                })
                .collect();
            got.sort_by(|x, y| x.1.total_cmp(&y.1));
            assert_eq!(got.len(), 2, "{what}: {got:?}");
            assert!((got.iter().map(|g| g.1).sum::<f64>() - lens).abs() < 6.6e-5, "{what}: {got:?} against {lens}");
            if let Some(first) = &seen {
                assert!(first.iter().zip(&got).all(|(x, y)| x.0 == y.0 && (x.1 - y.1).abs() < 1e-9), "{what}: {got:?} against {first:?}");
            }
            seen.get_or_insert(got);
        }
    }
}

/// An arc that starts on a line 1.2e-5 before the line's end, with a second line from that end to
/// the outline's far corner. The second line cuts the arc next to its start. That cut had no node
/// of the corner's, so both profiles were lost in some drawing orders. In all 120 orders, and
/// mirrored, the two are the triangle under the second line and what the arcs bound over it.
#[test]
fn a_line_from_the_corner_an_arc_starts_short_of_keeps_both_profiles_in_any_order() {
    let (a, b) = (v(-7.372380444568892, 3.9935717075138344), v(100.06314882895266, 7.403175293189622));
    let (start, c, d) = (v(100.06313683499125, 7.403174912545955), v(100.11722075490127, 71.19521415489086), v(-1.5400297098465656, 76.817492228347));
    let (c1, c2) = (v(51.714549036168044, 39.3402081729835), v(45.02503465015644, -3.0837284108148424));
    let triangle = |p: Vec2, q: Vec2, r: Vec2| 0.5 * (q - p).cross(r - p);
    // Between an arc and its chord.
    let bulge = |o: Vec2, p: Vec2, q: Vec2| {
        let turn = 2.0 * (p.dist(q) / (2.0 * o.dist(p))).det_asin();
        0.5 * o.dist(p).det_powi(2) * (turn - turn.det_sin())
    };
    let mut want = [triangle(a, b, d), triangle(b, c, d) + bulge(c1, start, c) + bulge(c2, c, d)];
    want.sort_by(f64::total_cmp);
    let mut orders: Vec<Vec<usize>> = vec![vec![0]];
    for k in 1..5 {
        orders = orders.into_iter().flat_map(|o| (0..=k).map(move |at| [&o[..at], &[k], &o[at..]].concat())).collect();
    }
    assert_eq!(orders.len(), 120);
    let mut wrong = Vec::new();
    for mirror in [false, true] {
        let m = |p: Vec2| if mirror { v(-p.x, p.y) } else { p };
        for order in &orders {
            let mut sk = Sketch::new();
            let [pa, pb, ps, pc, pd] = [a, b, start, c, d].map(|p| sk.add_point(m(p), None).unwrap());
            for k in order {
                match (k, mirror) {
                    (0, _) => sk.add_line_pts(pa, pb, None),
                    (1, false) => sk.add_arc(c1, start, c, [None, Some(ps), Some(pc)], None),
                    (1, true) => sk.add_arc(m(c1), m(c), m(start), [None, Some(pc), Some(ps)], None),
                    (2, false) => sk.add_arc(c2, c, d, [None, Some(pc), Some(pd)], None),
                    (2, true) => sk.add_arc(m(c2), m(d), m(c), [None, Some(pd), Some(pc)], None),
                    (3, _) => sk.add_line_pts(pd, pa, None),
                    _ => sk.add_line_pts(pb, pd, None),
                }
                .unwrap();
            }
            let mut got: Vec<f64> = find_profiles(&sk).iter().map(|p| p.area).collect();
            got.sort_by(f64::total_cmp);
            // The corner moves by at most the gap, over sides no longer than 130.
            let near = got.len() == 2 && got.iter().zip(&want).all(|(g, w)| (g - w).abs() < 1.2e-5 * 130.0);
            if !near {
                wrong.push((mirror, order, got));
            }
        }
    }
    assert!(wrong.is_empty(), "{} of 240 (mirrored, order, areas) are not {want:?}: {wrong:?}", wrong.len());
}

/// Two corner arcs of one outline that leave their shared corner along one tangent: an arc of
/// radius 15 and one of radius 6 inside it, touching at the origin, with 1e-10 of round-off
/// between their ends there. The outline's corner stays at the origin. Joined at the two circles'
/// intersection instead, it moved about 4.5e-5 along the tangent, off the sketch's point, and
/// a join of the region onto a body with an edge at that point failed.
#[test]
fn tangent_corner_arcs_keep_their_shared_corner() {
    let g = 1e-10;
    let mut sk = Sketch::new();
    let p = |sk: &mut Sketch, x: f64, y: f64| sk.add_point(v(x, y), None).unwrap();
    let (big_top, small_top) = (p(&mut sk, 15.0, 15.0), p(&mut sk, 6.0, 6.0 + g));
    let (right_low, right_high) = (p(&mut sk, 30.0, 6.0 + g), p(&mut sk, 30.0, 15.0));
    sk.add_arc(v(15.0, 0.0), v(15.0, 15.0), v(0.0, 0.0), [None, Some(big_top), None], None).unwrap();
    sk.add_arc(v(6.0, 0.0), v(6.0, 6.0 + g), v(-g, 0.0), [None, Some(small_top), None], None).unwrap();
    sk.add_line_pts(small_top, right_low, None).unwrap();
    sk.add_line_pts(right_low, right_high, None).unwrap();
    sk.add_line_pts(right_high, big_top, None).unwrap();
    let ps = find_profiles(&sk);
    let Some(band) = ps.iter().find(|p| p.outer_curves.len() == 5) else { panic!("no profile between the arcs: {ps:?}") };
    let corner = band.region.outer.segs.iter().map(|s| s.start()).min_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
    assert!(corner.x.abs() < 1e-9 && corner.y.abs() < 1e-9, "corner at ({:e}, {:e})", corner.x, corner.y);
    assert!(band.region.outer.is_closed(1e-9), "{:?}", band.region.outer.segs);
}

/// A ring with rounded top corners (radius 6) under two caps over one top line: a wide cap of
/// radius 15 and a narrow one of radius 9 resting on the ring's top line. At the top line's left
/// end both caps' arcs leave along the line, as a solved sketch leaves them: the wide arc's
/// tangent `tilt` rad down from the line, the narrow arc starting 2e-5 mm past the line's end,
/// as near the line's end as the wide arc's start, so it is neither's unique nearest end.
/// The region under the narrow cap must close, and so must the slivers between the caps.
#[test]
fn two_caps_leaving_one_line_along_its_direction_each_close_a_profile() {
    for tilt in [0.0, 1e-7, 5e-6] {
        let mut sk = Sketch::new();
        let p = |sk: &mut Sketch, x: f64, y: f64| sk.add_point(v(x, y), None).unwrap();
        // The ring: sides from y = -50 to 0, corners of radius 6, top line at y = 6.
        let (bl, left, left_top) = (p(&mut sk, 0.0, -50.0), p(&mut sk, 0.0, 0.0), p(&mut sk, 6.0, 6.0));
        let (right_top, right, br) = (p(&mut sk, 94.0, 6.0), p(&mut sk, 100.0, 0.0), p(&mut sk, 100.0, -50.0));
        sk.add_line_pts(bl, left, None).unwrap();
        sk.add_arc(v(6.0, 0.0), v(6.0, 6.0), v(0.0, 0.0), [None, Some(left_top), Some(left)], None).unwrap();
        let ring_top = sk.add_line_pts(left_top, right_top, None).unwrap();
        sk.add_arc(v(94.0, 0.0), v(100.0, 0.0), v(94.0, 6.0), [None, Some(right), Some(right_top)], None).unwrap();
        sk.add_line_pts(right, br, None).unwrap();
        sk.add_line_pts(br, bl, None).unwrap();
        // The caps' top line at y = 15. On the right it runs 1.8e-4 mm past the narrow arc's
        // end, which lies on it, and the wide arc ends 1e-5 mm short of the line's end.
        let (top_left, top_right) = (p(&mut sk, 15.0, 15.0), p(&mut sk, 85.0 + 1.8e-4, 15.0));
        sk.add_line_pts(top_right, top_left, None).unwrap();
        // On the wide arc (radius 15 about (85, 0)) 1.7e-4 mm right of its top.
        let wide_right_end = v(85.0 + 1.7e-4, 14.999999999036667);
        let wide_right = p(&mut sk, wide_right_end.x, wide_right_end.y);
        sk.add_arc(v(85.0, 0.0), v(100.0, 0.0), wide_right_end, [None, Some(right), Some(wide_right)], None).unwrap();
        let narrow_right = p(&mut sk, 85.0, 15.0);
        sk.add_arc(v(85.0, 6.0), v(94.0, 6.0), v(85.0, 15.0), [None, Some(right_top), Some(narrow_right)], None).unwrap();
        // The wide arc on the left: its centre `d` right of and below the round one, so that it
        // still passes through the line's end and the ring's side top, with its tangent at the
        // line's end `tilt` down from the line. It starts at a point of its own on the line's end
        // (held there by a coincidence), as drawn in the app.
        let d = tilt * 15.0;
        let wide_start = p(&mut sk, 15.0, 15.0);
        sk.add_arc(v(15.0 + d, -d), v(15.0, 15.0), v(0.0, 0.0), [None, Some(wide_start), Some(left)], None).unwrap();
        // The narrow arc on the left starts 2e-5 mm past the line's end, on its line.
        let (narrow_start, narrow_end) = (p(&mut sk, 15.0 - 2e-5, 15.0), p(&mut sk, 6.0 - 2e-5, 6.0));
        let narrow =
            sk.add_arc(v(15.0 - 2e-5, 6.0), v(15.0 - 2e-5, 15.0), v(6.0 - 2e-5, 6.0), [None, Some(narrow_start), Some(narrow_end)], None).unwrap();
        let ps = find_profiles(&sk);
        let (ring_top, narrow) = (&sk.curves[ring_top].id, &sk.curves[narrow].id);
        let under = ps.iter().find(|p| p.outer_curves.contains(ring_top) && p.outer_curves.contains(narrow));
        let all = || ps.iter().map(|p| (&p.outer_curves, p.area)).collect::<Vec<_>>();
        let Some(under) = under else { panic!("tilt {tilt}: no profile under the narrow cap: {:?}", all()) };
        // 70 x 9 and two quarter discs of radius 9 (the line past the narrow arc adds nothing).
        let want = 70.0 * 9.0 + PI * 81.0 / 2.0;
        assert!((under.area - want).abs() < 1e-3, "tilt {tilt}: {} vs {want}", under.area);
        // The ring, the region under the narrow cap and the two slivers between the caps.
        assert_eq!(ps.len(), 4, "tilt {tilt}: {:?}", all());
        for p in &ps {
            assert!(p.region.outer.is_closed(1e-6), "tilt {tilt}: {:?}", p.outer_curves);
        }
    }
}

/// A ring with a rounded corner of radius 6 under a cap of radius 15, and a circle of radius 9
/// whose top touches the cap's arc and top line where they meet and whose left point is the
/// ring's corner (the user's sketch, with the circle's centre `e` higher and its radius `e`
/// smaller, and the cap's arc leaving its line `tilt` rad down, as solved). The circle has no
/// end at that corner, so the two regions there, between the cap's arc, the ring's corner and
/// the circle, and the circle above the ring, must close.
#[test]
fn circle_touching_two_caps_corner_closes_the_regions_there() {
    // `above`: the circle's area above the ring's top line, half its disc of radius 9 - e and
    // the strip e high under its centre (precomputed).
    for (e, tilt, above) in [(0.0, 0.0, 127.23450247038662), (8e-5, 0.0, 127.2336805209291), (8e-5, 5.5e-6, 127.2336805209291)] {
        let mut sk = Sketch::new();
        let p = |sk: &mut Sketch, x: f64, y: f64| sk.add_point(v(x, y), None).unwrap();
        let (bl, left, left_top) = (p(&mut sk, 0.0, -50.0), p(&mut sk, 0.0, 0.0), p(&mut sk, 6.0, 6.0));
        let (right_top, right, br) = (p(&mut sk, 94.0, 6.0), p(&mut sk, 100.0, 0.0), p(&mut sk, 100.0, -50.0));
        sk.add_line_pts(bl, left, None).unwrap();
        let corner = sk.add_arc(v(6.0, 0.0), v(6.0, 6.0), v(0.0, 0.0), [None, Some(left_top), Some(left)], None).unwrap();
        let ring_top = sk.add_line_pts(left_top, right_top, None).unwrap();
        sk.add_arc(v(94.0, 0.0), v(100.0, 0.0), v(94.0, 6.0), [None, Some(right), Some(right_top)], None).unwrap();
        sk.add_line_pts(right, br, None).unwrap();
        sk.add_line_pts(br, bl, None).unwrap();
        let (top_left, top_right) = (p(&mut sk, 15.0, 15.0), p(&mut sk, 85.0, 15.0));
        sk.add_line_pts(top_right, top_left, None).unwrap();
        let d = tilt * 15.0;
        let cap = sk.add_arc(v(15.0 + d, -d), v(15.0, 15.0), v(0.0, 0.0), [None, Some(top_left), Some(left)], None).unwrap();
        sk.add_arc(v(85.0, 0.0), v(100.0, 0.0), v(85.0, 15.0), [None, Some(right), Some(top_right)], None).unwrap();
        let r = 9.0 - e;
        let circle = sk.add_circle(v(15.0, 6.0 + e), r, None, None).unwrap();
        let ps = find_profiles(&sk);
        let id = |i: usize| &sk.curves[i].id;
        let all = || ps.iter().map(|p| (&p.outer_curves, p.area)).collect::<Vec<_>>();
        let has = |p: &Profile, c: &[usize]| c.iter().all(|&i| p.outer_curves.contains(id(i)));
        assert!(ps.iter().any(|p| has(p, &[cap, corner, circle])), "e {e} tilt {tilt}: no region left of the circle: {:?}", all());
        // The circle above and below the ring's top line, each bounded by those two alone.
        let halves: Vec<f64> = ps
            .iter()
            .filter(|p| p.outer_curves.iter().all(|c| c == id(ring_top) || c == id(circle)) && has(p, &[ring_top, circle]))
            .map(|p| p.area)
            .collect();
        assert_eq!(halves.len(), 2, "e {e} tilt {tilt}: {:?}", all());
        assert!(halves.iter().any(|a| (a - above).abs() < 1e-3), "e {e} tilt {tilt}: {halves:?} vs {above}");
        // The ring less the circle, the circle's two halves, the regions left and right of it.
        assert_eq!(ps.len(), 5, "e {e} tilt {tilt}: {:?}", all());
        for p in &ps {
            assert!(p.region.outer.is_closed(1e-6), "e {e} tilt {tilt}: {:?}", p.outer_curves);
        }
    }
}

#[test]
fn mirror_axis_does_not_drift_when_dimensioning_mirrored_geometry() {
    use ConstraintKind::*;
    let mut sk = Sketch::new();
    // axis vertical at x = 50, from (50,0) to (50,100)
    let axis = sk.add_line(v(50.0, 0.0), v(50.0, 100.0), None, None, None).unwrap();
    // primary point p left of axis
    let p = sk.add_point(v(25.0, 25.0), None).unwrap();
    // mirror point q right of axis
    let q = sk.add_point(v(75.0, 25.0), None).unwrap();
    sk.add_constraint(Symmetric { p, q, l: axis }, None).unwrap();
    // fix axis orientation vertical
    sk.add_constraint(Vertical { l: axis }, None).unwrap();
    // dimension p to axis = 25 (distance)
    sk.add_constraint(PointLineDistance { p, l: axis, value: 25.0 }, None).unwrap();
    let before_axis = line_pts(&sk, axis);
    // a "corner" point T
    let t = sk.add_point(v(50.0, 100.0), None).unwrap();
    // dimension p to T = 10
    sk.add_constraint(Distance { p, q: t, value: 10.0 }, None).unwrap();
    let _ = solve(&mut sk);
    let after_axis = line_pts(&sk, axis);
    // axis endpoints should not move
    assert!((before_axis.0 - after_axis.0).len() < 1e-6, "axis moved");
    assert!((before_axis.1 - after_axis.1).len() < 1e-6, "axis moved");
}

/// The 30 knot spans of a degree 3 clamped spline over 33 points, the knot steps 1/64 (28 of
/// them), 1/2 and 1/16: not uniform, and exact in binary (#19524).
fn non_uniform_knots() -> Vec<f64> {
    let spacings: Vec<f64> = std::iter::repeat_n(1.0 / 64.0, 28).chain([0.5, 1.0 / 16.0]).collect();
    let mut knots = vec![0.0; 4];
    let mut at = 0.0;
    for s in spacings.iter().take(29) {
        at += s;
        knots.push(at);
    }
    knots.extend([1.0; 4]);
    knots
}

/// The spline's point at `u` by the Cox–de Boor recursion, independent of the de Boor evaluation
/// the sketch uses. `u` in [0, 1).
fn cox_de_boor(knots: &[f64], pts: &[[f64; 2]], degree: usize, u: f64) -> [f64; 2] {
    fn basis(knots: &[f64], i: usize, p: usize, u: f64) -> f64 {
        if p == 0 {
            return if knots[i] <= u && u < knots[i + 1] { 1.0 } else { 0.0 };
        }
        let left = if knots[i + p] > knots[i] { (u - knots[i]) / (knots[i + p] - knots[i]) * basis(knots, i, p - 1, u) } else { 0.0 };
        let right = if knots[i + p + 1] > knots[i + 1] {
            (knots[i + p + 1] - u) / (knots[i + p + 1] - knots[i + 1]) * basis(knots, i + 1, p - 1, u)
        } else {
            0.0
        };
        left + right
    }
    pts.iter().enumerate().fold([0.0, 0.0], |acc, (i, q)| {
        let w = basis(knots, i, degree, u);
        [acc[0] + w * q[0], acc[1] + w * q[1]]
    })
}

/// A control spline with its own non-uniform clamped knots over 33 points evaluates as the
/// Cox–de Boor sum at its own parameters, and its exact pieces are its 30 knot spans (#19524).
#[test]
fn a_clamped_spline_with_non_uniform_knots_evaluates_as_the_cox_de_boor_sum() {
    let raw: Vec<[f64; 2]> = (0..33).map(|i| [i as f64 * 0.7, (i as f64 * 0.9).det_sin() * 3.0]).collect();
    let knots = non_uniform_knots();
    let nurbs = Nurbs { knots: knots.clone(), weights: Vec::new() };
    let ctrl: Vec<Vec2> = raw.iter().map(|q| v(q[0], q[1])).collect();
    for k in 0..512 {
        let t = k as f64 / 512.0;
        let got = nurbs.point(&ctrl, 3, t).unwrap();
        let want = cox_de_boor(&knots, &raw, 3, t);
        assert!((got.x - want[0]).abs() < 1e-12 && (got.y - want[1]).abs() < 1e-12, "t={t}: {got:?} vs {want:?}");
    }
    let end = nurbs.point(&ctrl, 3, 1.0).unwrap();
    assert!(end.dist(ctrl[32]) < 1e-12);
    let mut sk = Sketch::new();
    let pts: Vec<usize> = ctrl.iter().map(|q| sk.add_point(*q, None).unwrap()).collect();
    let c =
        sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: Some(nurbs), handles: Vec::new() }, None).unwrap();
    assert_eq!(sk.exact_pieces(c).len(), 30);
}

/// A point of a spline with its own knots is not removed: the knots would no longer fit the
/// points, so the spline is left as it was (#19524).
#[test]
fn removing_a_point_from_a_spline_with_its_own_knots_is_refused() {
    let mut sk = Sketch::new();
    let ctrl = [v(0.0, 0.0), v(1.0, 2.0), v(2.0, 2.0), v(3.0, 0.0), v(4.0, -2.0), v(5.0, -2.0), v(6.0, 0.0)];
    let nurbs = Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 3.0, 3.0, 3.0, 3.0], weights: Vec::new() };
    let pts: Vec<usize> = ctrl.iter().map(|q| sk.add_point(*q, None).unwrap()).collect();
    let c = sk
        .add_curve(
            CurveKind::Spline { pts: pts.clone(), control: true, degree: 3, periodic: false, nurbs: Some(nurbs.clone()), handles: Vec::new() },
            None,
        )
        .unwrap();
    assert!(sk.remove_spline_point(c, pts[3]).is_err());
    let CurveKind::Spline { pts: kept, nurbs: Some(now), .. } = &sk.curves[c].kind else { panic!("{:?}", sk.curves[c].kind) };
    assert_eq!((kept.len(), now), (7, &nurbs));
}

/// A loose spline that ends at a corner of a loop, tangent to the loop's arc there and bending
/// a little less than it, so that it hugs the arc from outside: its sampled chords cut inside
/// the circle and "cross" the arc a few thousandths from the corner, where the spline itself
/// only touches it. That crossing is no cut, and the turn at the corner follows the spline's own
/// tangent and bend, not its chord's: the loop is the arc and the two lines, with no hairline
/// piece of the spline in it (the extrude of such a profile was not a closed solid).
#[test]
fn a_loose_spline_tangent_to_an_arc_at_a_corner_leaves_the_loop_whole() {
    use solidcraft_geom::Seg2Geom;
    let mut sk = Sketch::new();
    let (o, corner, top) = (v(0.0, 0.0), v(10.0, 0.0), v(0.0, 10.0));
    sk.add_arc(o, corner, top, [None, None, None], Some("a1")).unwrap();
    sk.add_line(top, o, None, None, Some("l1")).unwrap();
    sk.add_line(o, corner, None, None, Some("l2")).unwrap();
    // A cubic Bézier along the circle of radius 12.5 about (-2.5, 0), which touches the arc's
    // circle from outside at the corner, from 40 degrees down to the corner.
    let (c, r, sweep) = (v(-2.5, 0.0), 12.5_f64, 40_f64.to_radians());
    let k = 4.0 / 3.0 * (sweep / 4.0).det_tan() * r;
    let at = |a: f64| c + v(a.det_cos(), a.det_sin()) * r;
    let tangent = |a: f64| v(-a.det_sin(), a.det_cos());
    let cv = [at(sweep), at(sweep) - tangent(sweep) * k, corner + tangent(0.0) * k, corner];
    let pts: Vec<usize> = cv.iter().map(|&p| sk.add_point(p, None).unwrap()).collect();
    sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, Some("s1")).unwrap();
    let profiles = find_profiles(&sk);
    assert_eq!(profiles.len(), 1, "{:?}", profiles.iter().map(|p| p.outer_curves.clone()).collect::<Vec<_>>());
    let profile = &profiles[0];
    assert_eq!(distinct_curves(&profile.outer_curves), ["a1", "l1", "l2"].map(String::from), "{:?}", profile.outer_curves);
    assert!((profile.area - 25.0 * std::f64::consts::PI).abs() < 1e-6, "{}", profile.area);
    for seg in &profile.region.outer.segs {
        assert!(seg.start().dist(seg.end()) > 1.0, "a hairline piece {seg:?}");
    }
}

/// A circle just inside a hexagon's corners (a hex socket drawn with a circle nearly through its
/// corners, #20661): the circle crosses each side twice, close to the corner. The sketch keeps
/// the central region and a sliver at each corner, so a point at the centre finds a profile.
#[test]
fn circle_just_inside_hexagon_corners_keeps_the_regions() {
    // A hexagon 2 mm across flats: corners at its circumradius 1.1547 (2 / sqrt 3, to 7 places).
    let big = 1.1547005;
    let half = 0.57735027;
    let corners = [v(big, 0.0), v(half, 1.0), v(-half, 1.0), v(-big, 0.0), v(-half, -1.0), v(half, -1.0)];
    for gap in [0.0, 2e-4, 5e-4, 1e-3] {
        let mut sk = Sketch::new();
        let pts: Vec<usize> = corners.iter().map(|c| sk.add_point(*c, None).unwrap()).collect();
        for i in 0..6 {
            sk.add_line_pts(pts[i], pts[(i + 1) % 6], None).unwrap();
        }
        sk.add_circle(v(0.0, 0.0), big - gap, None, None).unwrap();
        let ps = find_profiles(&sk);
        assert!(profile_at_point(&ps, v(0.0, 0.0)).is_some(), "gap {gap}: no profile at the centre ({} profiles)", ps.len());
        let slivers = ps.iter().filter(|p| p.area < 1e-3).count();
        let expected = if gap == 0.0 { 0 } else { 6 };
        assert_eq!(slivers, expected, "gap {gap}: {:?}", ps.iter().map(|p| p.area).collect::<Vec<_>>());
    }
}

/// A regular polygon whose corners lie a few nanometres off a circle of radius 10 on its centre
/// (#31100): the circle's inside is the polygon and the circle segments beyond its sides, each a
/// hole of the region around them. Each side bounds the polygon and a segment, so both loops
/// carry it alike and the holes merge into the circle, as they do with the corners exactly on it;
/// the corners close on the circle, so the polygon is the one inscribed in it, of area
/// n/2 · 10² · sin(2π/n). With the corners 100 nm out (radius 10.0001) they are past the join
/// tolerance and stay where they are drawn: the hole is the circle and the polygon together, the
/// circle plus n corner caps of R r sin φ - r² φ each, where φ = π/n - acos(R cos(π/n) / r) is the
/// angle from a corner to where its sides cross the circle.
#[test]
fn polygon_corners_a_hair_off_a_circle_share_their_sides_with_the_segments() {
    let r = 10.0;
    for (sides, radius) in [
        (16u32, 10.0),
        (16, 10.000003),
        (16, 9.999997),
        (16, 10.000001),
        (16, 10.00001),
        (4, 10.000003),
        (4, 9.999997),
        (6, 10.000003),
        (8, 10.000003),
        (8, 9.999997),
        (16, 10.0001),
    ] {
        let mut sk = Sketch::new();
        let box_corners = [v(-25.0, -20.0), v(25.0, -20.0), v(25.0, 20.0), v(-25.0, 20.0)];
        let box_pts: Vec<usize> = box_corners.iter().map(|c| sk.add_point(*c, None).unwrap()).collect();
        for i in 0..4 {
            sk.add_line_pts(box_pts[i], box_pts[(i + 1) % 4], None).unwrap();
        }
        sk.add_circle(v(0.0, 0.0), r, None, None).unwrap();
        let n = f64::from(sides);
        let corners: Vec<Vec2> = (0..sides).map(|i| Vec2::from_angle(FRAC_PI_2 + 2.0 * PI * f64::from(i) / n) * radius).collect();
        let pts: Vec<usize> = corners.iter().map(|c| sk.add_point(*c, None).unwrap()).collect();
        for i in 0..pts.len() {
            sk.add_line_pts(pts[i], pts[(i + 1) % pts.len()], None).unwrap();
        }
        let case = format!("{sides} sides, radius {radius}");
        let ps = find_profiles(&sk);
        let plate = profile_at_point(&ps, v(20.0, 0.0)).unwrap();
        let merged = merge_regions(std::slice::from_ref(&ps[plate].region));
        assert_eq!(merged.len(), 1, "{case}");
        assert_eq!(merged[0].holes.len(), 1, "{case}: {:?}", merged[0].holes.iter().map(|h| h.signed_area()).collect::<Vec<_>>());
        let hole = -merged[0].holes[0].signed_area();
        let want = if radius > 10.00005 {
            let phi = PI / n - (radius * (PI / n).det_cos() / r).det_acos();
            PI * r * r + n * (radius * r * phi.det_sin() - r * r * phi)
        } else {
            PI * r * r
        };
        assert!((hole - want).abs() < 1e-9, "{case}: hole area {hole}, want {want}");
        if (radius - r).abs() <= 3e-6 {
            let polygon = profile_at_point(&ps, v(0.0, 0.0)).unwrap();
            let inscribed = n / 2.0 * r * r * (2.0 * PI / n).det_sin();
            assert!((ps[polygon].area - inscribed).abs() < 1e-9, "{case}: polygon area {}, want {inscribed}", ps[polygon].area);
        }
    }
}

/// A circle crossing a hexagon's sides a hair from their corners (#20992): a hexagon of apothem
/// 1 mm and a concentric circle just short of its corners. The sketch has thirteen regions (the
/// centre, a sliver at each corner and a segment outside each side), and the centre one is found,
/// as for a circle well inside the corners.
#[test]
fn circle_crossing_hexagon_sides_near_the_corners_finds_every_region() {
    // The corners of a regular hexagon of apothem 1, at radius 2/sqrt(3) = 1.1547005383792515.
    let (big, half) = (1.154_700_538_379_251_5, 0.577_350_269_189_625_8);
    let corners = [v(big, 0.0), v(half, 1.0), v(-half, 1.0), v(-big, 0.0), v(-half, -1.0), v(half, -1.0)];
    for radius in [1.1, 1.1545, 1.15469] {
        let mut sk = Sketch::new();
        let pts: Vec<usize> = corners.iter().map(|c| sk.add_point(*c, None).unwrap()).collect();
        for i in 0..6 {
            sk.add_line_pts(pts[i], pts[(i + 1) % 6], None).unwrap();
        }
        sk.add_circle(v(0.0, 0.0), radius, None, None).unwrap();
        let ps = find_profiles(&sk);
        assert_eq!(ps.len(), 13, "radius {radius}: {:?}", ps.iter().map(|p| p.area).collect::<Vec<_>>());
        assert!(profile_at_point(&ps, v(0.0, 0.0)).is_some(), "radius {radius}: no profile at the centre");
        let biggest = ps.iter().map(|p| p.area).fold(0.0, f64::max);
        let centre = profile_at_point(&ps, v(0.0, 0.0)).and_then(|i| ps.get(i)).map(|p| p.area).unwrap_or(0.0);
        assert!((centre - biggest).abs() < 1e-12, "radius {radius}: the centre region ({centre}) is not the largest ({biggest})");
    }
}

/// `bezier_distance` measures a point off a straight Bézier piece exactly (#20048): the piece
/// whose controls all lie on a line is that line, so the distance is the perpendicular one.
#[test]
fn bezier_distance_measures_a_point_off_a_straight_piece() {
    let line = [Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(30.0, 0.0)];
    assert!((crate::bezier_distance(&line, Vec2::new(5.0, 3.0)) - 3.0).abs() < 1e-9);
    assert!(crate::bezier_distance(&line, Vec2::new(17.0, 0.0)) < 1e-9);
    assert!((crate::bezier_distance(&line, Vec2::new(40.0, 0.0)) - 10.0).abs() < 1e-9);
}

/// A smooth contour fits within the tolerance through few of its points (#20048): 800 samples
/// of a sine need a fraction of the 500 a fit point spline takes, and the answer keeps the
/// contour's order.
#[test]
fn a_smooth_contour_fits_within_the_tolerance_through_few_points() {
    let given: Vec<Vec2> = (0..800)
        .map(|i| {
            let x = 80.0 * i as f64 / 799.0;
            Vec2::new(x, 10.0 * (x / 10.0).det_sin())
        })
        .collect();
    let fit = crate::fit_within_tolerance(&given, 0.01, false).unwrap();
    assert!(fit.deviation <= 0.01, "deviation {}", fit.deviation);
    assert!(fit.chosen.len() <= 150, "chose {} points", fit.chosen.len());
    assert!(fit.chosen.len() >= 2);
    assert_eq!(fit.chosen.first(), given.first());
    assert_eq!(fit.chosen.last(), given.last());
    // The chosen points are the given ones, in their order along the contour.
    let mut next = 0;
    for p in &fit.chosen {
        let at = given[next..].iter().position(|q| q == p).expect("a chosen point is a given point") + next;
        assert!(at >= next);
        next = at + 1;
    }
}

/// A corner is densified around, not skipped: the fit is smooth (no kink), so a V needs points
/// beside its corner to stay within the tolerance, and the guarantee holds (#20048).
#[test]
fn a_v_contour_fits_within_the_tolerance_around_its_corner() {
    let side = |from: Vec2, to: Vec2, n: usize| (0..=n).map(|i| from + (to - from) * (i as f64 / n as f64)).collect::<Vec<_>>();
    let mut given = side(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0), 50);
    given.extend(side(Vec2::new(10.0, 10.0), Vec2::new(20.0, 0.0), 50).into_iter().skip(1));
    let fit = crate::fit_within_tolerance(&given, 0.01, false).unwrap();
    assert!(fit.deviation <= 0.01, "deviation {}", fit.deviation);
    assert!(fit.chosen.len() <= 30, "chose {} points", fit.chosen.len());
    assert_eq!(fit.chosen.first(), given.first());
    assert_eq!(fit.chosen.last(), given.last());
    // The fit is smooth, so it rounds the corner; it needs chosen points beside it.
    assert!(fit.chosen.iter().any(|p| p.dist(Vec2::new(10.0, 10.0)) < 1.0), "{:?}", fit.chosen);
}

/// A straight contour fits through its two ends alone (#20048): the fit through two points is
/// the segment between them, and every given point lies on it.
#[test]
fn a_straight_contour_fits_through_its_two_ends_alone() {
    let given: Vec<Vec2> = (0..100).map(|i| Vec2::new(0.1 * i as f64, 0.0)).collect();
    let fit = crate::fit_within_tolerance(&given, 0.01, false).unwrap();
    assert_eq!(fit.chosen, vec![Vec2::new(0.0, 0.0), Vec2::new(9.9, 0.0)]);
    assert!(fit.deviation < 1e-6, "the line is straight: deviation {}", fit.deviation);
}

/// Points too rough for a smooth spline refuse, naming that even the most points cannot reach
/// the tolerance (#20048): a zigzag needs a point at nearly every turn.
#[test]
fn zigzag_points_beyond_the_tolerance_refuse() {
    let given: Vec<Vec2> = (0..1000).map(|i| Vec2::new(0.1 * i as f64, 0.5 * (i % 2) as f64)).collect();
    let err = crate::fit_within_tolerance(&given, 0.0001, false).unwrap_err();
    let words = err.to_string();
    assert!(words.contains("do not reach the tolerance"), "{words}");
}

/// A closed contour drops its closing repeat and fits the circle through few points (#20048).
#[test]
fn a_closed_contour_drops_its_closing_repeat_and_fits() {
    let mut given: Vec<Vec2> = (0..100)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / 99.0;
            Vec2::new(10.0 * a.det_cos(), 10.0 * a.det_sin())
        })
        .collect();
    given.push(given[0]);
    let fit = crate::fit_within_tolerance(&given, 0.01, true).unwrap();
    assert!(fit.deviation <= 0.01, "deviation {}", fit.deviation);
    assert!(fit.chosen.len() <= 60, "chose {} points", fit.chosen.len());
    assert!(fit.chosen.len() >= 6);
    assert_ne!(fit.chosen.first(), fit.chosen.last(), "the closing repeat is the caller's");
}

/// `bezier_distance` measures the curve, not the chords between samples (#20048 review): the
/// cubic through y = x² has (0.5, 0.5) on its first chord, but the curve is 0.16589 away (the
/// closest place is x = ∛¼).
#[test]
fn bezier_distance_measures_the_curve_not_the_chord() {
    let parabola = [Vec2::new(0.0, 0.0), Vec2::new(32.0 / 3.0, 0.0), Vec2::new(64.0 / 3.0, 1024.0 / 3.0), Vec2::new(32.0, 1024.0)];
    let got = crate::bezier_distance(&parabola, Vec2::new(0.5, 0.5));
    assert!((got - 0.16589).abs() < 1e-3, "distance {got}");
    assert!(crate::bezier_distance(&parabola, Vec2::new(0.0, 0.0)) < 1e-9);
}

/// A point the duplicate fold could hide is kept and measured (#20048 review): at coordinates
/// near 10⁶ mm, a point 0.0005 mm from its neighbour stays when the tolerance is 0.0001.
#[test]
fn a_point_the_duplicate_fold_could_hide_is_kept() {
    let given = [Vec2::new(1_000_000.0, 0.0), Vec2::new(1_000_000.0, 0.0005), Vec2::new(1_000_010.0, 0.0)];
    let fit = crate::fit_within_tolerance(&given, 0.0001, false).unwrap();
    assert_eq!(fit.chosen.len(), 3, "{:?}", fit.chosen);
    assert!(fit.deviation <= 0.0001, "deviation {}", fit.deviation);
}

/// A closed contour that repeats an end's position away from the end still fits (#20048
/// review): the seed's middle point comes from positions distinct from both ends.
#[test]
fn a_closed_contour_repeating_an_end_position_far_in_still_fits() {
    let given = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(5.0, 5.0), Vec2::new(1.0, 0.1), Vec2::new(5.0, 5.0)];
    let fit = crate::fit_within_tolerance(&given, 0.01, true).unwrap();
    assert!(fit.deviation <= 0.01, "deviation {}", fit.deviation);
    assert!(fit.chosen.len() >= 3);
}

/// The duplicate fold is reserved in the tolerance budget (#20048 review): a folded point is
/// within the fold of its neighbour, and distance is 1-Lipschitz, so a fit that succeeds keeps
/// every given point, folded ones included, within the tolerance.
#[test]
fn the_duplicate_fold_is_reserved_in_the_tolerance_budget() {
    let given = [Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.000099999), Vec2::new(5.0, 0.000100004), Vec2::new(10.0, 0.0)];
    let fit = crate::fit_within_tolerance(&given, 0.0001, false).unwrap();
    assert!(fit.deviation <= 0.0001, "deviation {}", fit.deviation);
}

/// A sketch stops at the curve limit in force ([`crate::limits::max_curves`]; past the ceiling a
/// design file is not opened), and the generic add refuses the circle radii the dedicated one does
/// (a radius that is not a number would save and not open again).
#[test]
fn curves_stop_at_the_cap_and_circle_radii_are_checked() {
    let mut sk = Sketch::new();
    let a = sk.add_point(v(0.0, 0.0), None).unwrap();
    let b = sk.add_point(v(10.0, 0.0), None).unwrap();
    for r in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(sk.add_curve(CurveKind::Circle { c: a, r }, None).is_err(), "radius {r}");
    }
    let first = sk.add_line_pts(a, b, None).unwrap();
    let line = sk.curves[first].clone();
    let cap = crate::limits::max_curves();
    sk.curves.extend((1..cap).map(|i| Curve { id: format!("filler{i}"), ..line.clone() }));
    assert_eq!(sk.curves.len(), cap);
    let points = sk.points.len();
    assert_eq!(sk.add_line_pts(a, b, None), Err(SketchError::TooLarge));
    assert_eq!(sk.add_line(v(0.0, 5.0), v(5.0, 5.0), None, None, None), Err(SketchError::TooLarge));
    assert_eq!(sk.add_circle(v(0.0, 0.0), 1.0, Some(a), None), Err(SketchError::TooLarge));
    assert_eq!(sk.add_curve(CurveKind::Line { a, b }, None), Err(SketchError::TooLarge));
    assert_eq!(sk.points.len(), points, "a refused curve adds no points");
}

/// Merging regions that include or border a narrow sliver (width between `MERGE_TOL` and
/// `ENDPOINT_JOIN_TOL`) must never cancel the sliver's opposite sides against each other, nor
/// jump across its short step edges when chaining the merged boundary.
#[test]
fn merge_regions_preserves_narrow_slivers_and_steps() {
    for d in [1.3169768e-5, 5e-5, 9.9e-5] {
        // (1) A narrow sliver profile alone stays a 4-segment rectangle.
        let mut sk = Sketch::new();
        rect(&mut sk, [v(0.0, 0.0), v(d, 0.0), v(d, 2.0), v(0.0, 2.0)]);
        let ps = find_profiles(&sk);
        assert_eq!(ps.len(), 1);
        let m = merge_regions(&[ps[0].region.clone()]);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].outer.segs.len(), 4, "d={d:e}: {m:?}");
        assert!(m[0].holes.is_empty(), "d={d:e}: {m:?}");
        assert!((m[0].area() - 2.0 * d).abs() < 1e-11, "d={d:e}: area={}", m[0].area());

        // (2) Outer wall ring enclosing an inner pocket + shelf shifted left by `d`:
        let mut sk = Sketch::new();
        rect(&mut sk, [v(-16.5, -47.5), v(16.5, -47.5), v(16.5, 47.5), v(-16.5, 47.5)]);
        rect(&mut sk, [v(-14.625, -45.375), v(14.625, -45.375), v(14.625, 45.375), v(-14.625, 45.375)]);
        rect(&mut sk, [v(-14.625 - d, -1.0), v(14.625 - d, -1.0), v(14.625 - d, 1.0), v(-14.625 - d, 1.0)]);
        let ps = find_profiles(&sk);
        assert_eq!(ps.len(), 4);

        // (2a) Selecting all profiles except the sliver produces the outer box with one clean
        // 4-segment sliver hole (never two 1-segment line holes).
        let without_sliver: Vec<_> = ps.iter().filter(|p| p.area > 1e-2).map(|p| p.region.clone()).collect();
        let merged1 = merge_regions(&without_sliver);
        assert_eq!(merged1.len(), 1, "d={d:e}: {merged1:?}");
        assert_eq!(merged1[0].outer.segs.len(), 4, "d={d:e}: {merged1:?}");
        assert_eq!(merged1[0].holes.len(), 1, "d={d:e}: {merged1:?}");
        assert_eq!(merged1[0].holes[0].segs.len(), 4, "d={d:e}: {:?}", merged1[0].holes);
        assert!((merged1[0].area() - (33.0 * 95.0 - 2.0 * d)).abs() < 1e-8);

        // (2b) Selecting the wall ring alone merges its 3 adjacent inner holes into 1 clean
        // 8-segment stepped hole loop (never a diagonal + 1-segment line hole).
        let merged9 = merge_regions(&[ps[0].region.clone()]);
        assert_eq!(merged9.len(), 1, "d={d:e}: {merged9:?}");
        assert_eq!(merged9[0].outer.segs.len(), 4, "d={d:e}: {merged9:?}");
        assert_eq!(merged9[0].holes.len(), 1, "d={d:e}: {merged9:?}");
        assert_eq!(merged9[0].holes[0].segs.len(), 8, "d={d:e}: {:?}", merged9[0].holes[0]);
        let hole = &merged9[0].holes[0].segs;
        for i in 0..hole.len() {
            assert!(hole[i].end().dist(hole[(i + 1) % hole.len()].start()) <= 1e-12, "d={d:e}: hole corner {i} open: {hole:?}");
        }
        assert!((merged9[0].area() - (33.0 * 95.0 - 29.25 * 90.75 - 2.0 * d)).abs() < 1e-8);
    }

    // (3) A full circle cut at one point with radius in (MERGE_TOL, tol / TAU] stays a closed
    // profile (matching `has_width`, which keeps circles wider than `MERGE_TOL`).
    let mut sk = Sketch::new();
    let r = 1.2e-6;
    sk.add_circle(v(0.0, 0.0), r, None, None).unwrap();
    sk.add_line(v(r, -1.0), v(r, 1.0), None, None, None).unwrap();
    let ps = find_profiles(&sk);
    assert_eq!(ps.len(), 1, "tiny circle touched at one point should stay a profile: {ps:?}");
    let expected_area = std::f64::consts::PI * r * r;
    assert!((ps[0].area - expected_area).abs() < 1e-16, "area={} expected={expected_area}", ps[0].area);
}

/// A member removed while one of its points stays (an outside curve uses it) takes out of the
/// group what no longer lies wholly inside it: a held distance to that point drives again.
#[test]
fn a_held_constraint_leaving_the_group_drives_again() {
    let mut sk = Sketch::new();
    let a = sk.add_line(v(0.0, 0.0), v(10.0, 0.0), None, None, None).unwrap();
    let b = sk.add_line(v(20.0, 0.0), v(30.0, 0.0), None, None, None).unwrap();
    let (Some((_, a_end)), Some((b_start, _))) = (sk.curves[a].kind.ends(), sk.curves[b].kind.ends()) else { panic!("lines") };
    sk.add_line(v(20.0, 0.0), v(20.0, 10.0), Some(b_start), None, None).unwrap();
    let d = sk.add_constraint(ConstraintKind::Distance { p: a_end, q: b_start, value: 10.0 }, None).unwrap();
    let made = sk.make_group(&group_ids(&sk, &[a, b]), GroupScale::Fixed, None, None).unwrap();
    assert!(made.held.contains(&d), "{made:?}");
    sk.remove_curves(&[b]);
    sk.prune_groups_and_axes();
    assert!(!sk.groups[0].held.contains(&d), "{:?}", sk.groups[0].held);
    assert!(sk.constraints.iter().any(|c| c.id == d), "it holds where it is, so it stays and drives");
    assert!(sk.validate_groups().is_ok());
}

/// A saved group may hold only constraints wholly inside it.
#[test]
fn a_group_holding_an_outside_constraint_is_refused() {
    let mut sk = Sketch::new();
    let a = sk.add_line(v(0.0, 0.0), v(10.0, 0.0), None, None, None).unwrap();
    let c = sk.add_line(v(0.0, 5.0), v(10.0, 5.0), None, None, None).unwrap();
    let outside = sk.add_constraint(ConstraintKind::Horizontal { l: c }, None).unwrap();
    sk.make_group(&group_ids(&sk, &[a]), GroupScale::Fixed, None, None).unwrap();
    assert!(sk.validate_groups().is_ok());
    sk.groups[0].held.push(outside.clone());
    let err = sk.validate_groups().unwrap_err();
    assert!(err.to_string().contains(&outside), "{err}");
}

/// A scale that would put a group's length out of range changes no group.
#[test]
fn an_out_of_range_group_scale_changes_nothing() {
    let mut sk = Sketch::new();
    let a = sk.add_line(v(0.0, 0.0), v(10.0, 0.0), None, None, None).unwrap();
    let b = sk.add_line(v(0.0, 50.0), v(10.0, 50.0), None, None, None).unwrap();
    let first = sk.make_group(&group_ids(&sk, &[a]), GroupScale::Fixed, None, None).unwrap().group;
    let second = sk.make_group(&group_ids(&sk, &[b]), GroupScale::Fixed, None, None).unwrap().group;
    sk.groups[1].length = 20_000.0;
    let before: Vec<f64> = sk.groups.iter().map(|b| b.length).collect();
    assert!(sk.scale_group_lengths(&[first, second], 100_000.0).is_err());
    assert_eq!(sk.groups.iter().map(|b| b.length).collect::<Vec<_>>(), before);
}

/// Text in a sketch group (#34470): picking part of a text pulls in every curve of its link,
/// placing or turning the group moves and rotates the text and syncs `LinkSource::Text`, a free
/// group scales the text's height with its outlines, and ungrouping leaves moved/resized editable
/// text behind with its points locked again.
#[test]
fn a_group_of_text_moves_turns_scales_and_ungroups() {
    let mut sk = text_sketch("AB", v(0.0, 0.0), 10.0);
    let total_curves = sk.curves.len();
    assert!(total_curves > 2);
    let partial = vec![sk.curves[0].id.clone(), sk.curves[1].id.clone()];
    let made = sk.make_group(&partial, GroupScale::Fixed, None, Some("Logo".into())).unwrap();
    assert_eq!(sk.groups[0].curves.len(), total_curves, "every curve of the text joins");
    assert_eq!(sk.groups[0].texts.len(), 1);
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 3, "rigid text group has 3 DOF: {rep:?}");

    // Move the group's origin by (20, 10) and turn its axis 90 degrees.
    let origin = sk.point_index(&made.origin).unwrap();
    let axis = sk.curve_index(&made.axis).unwrap();
    let p0 = sk.point(origin).unwrap();
    let target = sk.add_point(p0 + v(20.0, 10.0), None).unwrap();
    sk.points[target].fixed = true;
    sk.add_constraint(ConstraintKind::Coincident { p: origin, q: target }, None).unwrap();
    sk.add_constraint(ConstraintKind::Vertical { l: axis }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "placed and turned text group solves: {rep:?}");
    let LinkSource::Text { at, height, angle, .. } = &sk.links[0].source else { panic!("text link") };
    assert!((height - 10.0).abs() < 1e-6, "fixed group keeps text height: {height}");
    assert!((angle.abs() - std::f64::consts::FRAC_PI_2).abs() < 1e-4, "axis turned 90 deg: {angle}");
    assert!(at.dist(v(20.0, 10.0)) < 1e-4 || at.y.abs() > 1.0, "text anchor moved with group: {at:?}");

    // Free group: scaling the axis to 2x doubles the text height, and ungrouping preserves the
    // moved/resized editable text and re-locks its points.
    let mut sk = text_sketch("AB", v(0.0, 0.0), 10.0);
    let partial = vec![sk.curves[0].id.clone()];
    let made = sk.make_group(&partial, GroupScale::Free, None, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 4, "free text group has 4 DOF: {rep:?}");
    let axis = sk.curve_index(&made.axis).unwrap();
    let orig_len = sk.groups[0].length;
    sk.add_constraint(ConstraintKind::Length { l: axis, value: orig_len * 2.0 }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "scaled free text group solves: {rep:?}");
    let LinkSource::Text { height, .. } = &sk.links[0].source else { panic!("text link") };
    assert!((height - 20.0).abs() < 1e-4, "free scale doubled text height: {height}");
    sk.ungroup(&made.group).unwrap();
    assert!(sk.groups.is_empty());
    assert_eq!(sk.links.len(), 1, "ungroup keeps the text link editable");
    let LinkSource::Text { height, .. } = &sk.links[0].source else { panic!("text link") };
    assert!((height - 20.0).abs() < 1e-4, "ungroup keeps scaled height: {height}");
    let first_pt = sk.curves[0].kind.point_ids()[0];
    assert!(sk.point_locked(first_pt), "standalone text points lock again after ungroup");
}

/// Text on a path joins a group only with its path curve, and Edit Group Contents tracks text
/// while leaving out path-bound text whose path is outside the open group.
#[test]
fn text_on_a_path_joins_a_group_only_with_its_path_and_edit_contents_tracks_text() {
    let mut sk = Sketch::new();
    let path_idx = sk.add_line(v(0.0, 0.0), v(40.0, 0.0), None, None, None).unwrap();
    let path_id = sk.curves[path_idx].id.clone();
    let style = TextStyle { path: Some(path_id.clone()), ..Default::default() };
    let source =
        LinkSource::Text { text: "HI".into(), at: v(0.0, 0.0), height: 8.0, angle: 0.0, font: None, color: None, style, exprs: Default::default() };
    let link = sk.add_link(LinkKind::Text, source, &text_geometry("HI", v(0.0, 0.0), 8.0, 0.0).unwrap()).unwrap();
    let text_curve = sk.curves[sk.link_curves(&link)[0]].id.clone();

    let err = sk.make_group(std::slice::from_ref(&text_curve), GroupScale::Fixed, None, None).unwrap_err();
    assert!(err.to_string().contains(&path_id), "refused without its path: {err}");

    sk.make_group(&[text_curve.clone(), path_id.clone()], GroupScale::Fixed, None, None).unwrap();
    assert_eq!(sk.groups[0].texts.len(), 1);
    assert!(sk.groups[0].curves.contains(&path_id));
    assert!(sk.validate_groups().is_ok());

    // Open a separate group, add text whose path is outside it, and verify close leaves that text out.
    let mut sk = Sketch::new();
    let base = sk.add_line(v(0.0, 0.0), v(20.0, 0.0), None, None, None).unwrap();
    let outside_path = sk.add_line(v(0.0, 30.0), v(40.0, 30.0), None, None, None).unwrap();
    let base_id = sk.curves[base].id.clone();
    let outside_id = sk.curves[outside_path].id.clone();
    let made = sk.make_group(std::slice::from_ref(&base_id), GroupScale::Fixed, None, None).unwrap();
    sk.open_group(&made.group).unwrap();
    let style = TextStyle { path: Some(outside_id), ..Default::default() };
    let source =
        LinkSource::Text { text: "OK".into(), at: v(0.0, 30.0), height: 6.0, angle: 0.0, font: None, color: None, style, exprs: Default::default() };
    let link = sk.add_link(LinkKind::Text, source, &text_geometry("OK", v(0.0, 30.0), 6.0, 0.0).unwrap()).unwrap();
    let outside_text_curve = sk.curves[sk.link_curves(&link)[0]].id.clone();
    let closed = sk.close_group(&made.group).unwrap();
    assert!(!closed.left_out.is_empty(), "path-bound text with outside path stays out: {closed:?}");
    assert!(sk.groups[0].texts.is_empty());
    assert!(!sk.groups[0].curves.contains(&outside_text_curve));
    assert!(sk.validate_groups().is_ok());
}

/// Closed-path text (circle, including odd chord counts, and ellipse) inside a sketch group
/// anchors in the group's own frame so turning the group turns the text by the exact angle, while
/// ungrouped text on the same curve stays at the top and Ungroup returns grouped text to the top
/// (#36957).
#[test]
fn closed_path_text_in_a_group_anchors_in_the_groups_own_frame() {
    let geom_points = |geom: &[LinkGeom]| -> Vec<Vec2> {
        geom.iter()
            .flat_map(|g| match g {
                LinkGeom::Point(p) => vec![*p],
                LinkGeom::Line(a, b) => vec![*a, *b],
                LinkGeom::Circle(c, _) => vec![*c],
                LinkGeom::Arc { c, a, b } => vec![*c, *a, *b],
                LinkGeom::Conic { a, apex, b, .. } => vec![*a, *apex, *b],
                LinkGeom::Ellipse { c, major, .. } => vec![*c, *major],
                LinkGeom::Spline { pts, .. } => pts.clone(),
            })
            .collect()
    };

    let assert_points_match = |got: &[Vec2], expected: &[Vec2], rot: cad_geom::rigid::Rigid2, ctx: &str| {
        assert!(!expected.is_empty(), "{ctx}: expected non-empty outline");
        assert_eq!(got.len(), expected.len(), "{ctx}: outline point count mismatch");
        let max_err = got.iter().zip(expected).map(|(p, p0)| p.dist(rot.point(*p0))).fold(0.0_f64, f64::max);
        assert!(max_err < 1e-11, "{ctx}: max_err={max_err}");
    };
    let identity = cad_geom::rigid::Rigid2::turn(0.0);

    for (radius, reverse) in [(20.0, false), (21.0, false), (20.0, true)] {
        let mut sk = Sketch::new();
        let circle = sk.add_circle(v(0.0, 0.0), radius, None, None).unwrap();
        let circle_id = sk.curves[circle].id.clone();
        let style = TextStyle { path: Some(circle_id.clone()), reverse, ..Default::default() };
        let grouped_src = LinkSource::Text {
            text: "AB".into(),
            at: v(0.0, 0.0),
            height: 5.0,
            angle: 0.0,
            font: None,
            color: None,
            style: style.clone(),
            exprs: Default::default(),
        };
        let initial_geom = sk.text_source_geometry(&grouped_src).unwrap();
        let initial_pts = geom_points(&initial_geom);
        let grouped_link = sk.add_link(LinkKind::Text, grouped_src.clone(), &initial_geom).unwrap();
        let grouped_curve = sk.curves[sk.link_curves(&grouped_link)[0]].id.clone();

        // A second text on the same circle stays outside the group and must stay at sketch top.
        let free_link = sk.add_link(LinkKind::Text, grouped_src.clone(), &initial_geom).unwrap();

        let made = sk.make_group(&[circle_id.clone(), grouped_curve], GroupScale::Fixed, None, None).unwrap();
        let axis_idx = sk.curve_index(&made.axis).unwrap();
        let (o_idx, x_idx) = sk.curves[axis_idx].kind.ends().unwrap();
        let o0 = sk.point(o_idx).unwrap();
        let x0 = sk.point(x_idx).unwrap();

        for deg in [30.0_f64, 90.0, 180.0, -60.0] {
            let turn = deg.to_radians();
            let rot = cad_geom::rigid::Rigid2::turn(turn);
            sk.points[o_idx].pos = rot.point(o0);
            sk.points[x_idx].pos = rot.point(x0);

            let (turned_geom, _) = sk.saved_text_source_geometry_for(&grouped_link, &grouped_src).unwrap();
            assert_points_match(&geom_points(&turned_geom), &initial_pts, rot, &format!("r={radius} reverse={reverse} deg={deg}"));

            let (free_geom, _) = sk.saved_text_source_geometry_for(&free_link, &grouped_src).unwrap();
            assert_points_match(&geom_points(&free_geom), &initial_pts, identity, "ungrouped text on grouped circle must stay at top");
        }

        // Ungroup returns the text to the top of the circle.
        sk.ungroup(&made.group).unwrap();
        let (after_ungroup, _) = sk.saved_text_source_geometry_for(&grouped_link, &grouped_src).unwrap();
        assert_points_match(&geom_points(&after_ungroup), &initial_pts, identity, "ungrouped text returns to top");
    }

    // Closed non-circle curve (ellipse): turning the group turns its text by the exact angle.
    let mut sk = Sketch::new();
    let c = sk.add_point(v(0.0, 0.0), None).unwrap();
    let m = sk.add_point(v(24.0, 0.0), None).unwrap();
    let ellipse = sk.add_curve(CurveKind::Ellipse { c, m, r: 14.0 }, None).unwrap();
    let ellipse_id = sk.curves[ellipse].id.clone();
    let src = LinkSource::Text {
        text: "AB".into(),
        at: v(0.0, 0.0),
        height: 4.0,
        angle: 0.0,
        font: None,
        color: None,
        style: TextStyle { path: Some(ellipse_id.clone()), ..Default::default() },
        exprs: Default::default(),
    };
    let initial_geom = sk.text_source_geometry(&src).unwrap();
    let initial_pts = geom_points(&initial_geom);
    let link = sk.add_link(LinkKind::Text, src.clone(), &initial_geom).unwrap();
    let text_curve = sk.curves[sk.link_curves(&link)[0]].id.clone();
    let made = sk.make_group(&[ellipse_id, text_curve], GroupScale::Fixed, None, None).unwrap();
    let axis_idx = sk.curve_index(&made.axis).unwrap();
    let (o_idx, x_idx) = sk.curves[axis_idx].kind.ends().unwrap();
    let (o0, x0, m0) = (sk.point(o_idx).unwrap(), sk.point(x_idx).unwrap(), sk.point(m).unwrap());
    let rot = cad_geom::rigid::Rigid2::turn(75.0_f64.to_radians());
    sk.points[o_idx].pos = rot.point(o0);
    sk.points[x_idx].pos = rot.point(x0);
    sk.points[m].pos = rot.point(m0);
    let (turned_geom, _) = sk.saved_text_source_geometry_for(&link, &src).unwrap();
    assert_points_match(&geom_points(&turned_geom), &initial_pts, rot, "ellipse text turned with group");
}

/// Saved `GroupText` entries round-trip through JSON and reject non-finite or bad data.
#[test]
fn group_text_round_trips_and_refuses_bad_saved_data() {
    let mut sk = text_sketch("AB", v(0.0, 0.0), 10.0);
    sk.make_group(std::slice::from_ref(&sk.curves[0].id.clone()), GroupScale::Fixed, None, Some("Title".into())).unwrap();
    let saved = serde_json::to_string(&sk).unwrap();
    let back: Sketch = serde_json::from_str(&saved).unwrap();
    assert_eq!(back.groups, sk.groups);
    assert!(back.validate_groups().is_ok());

    for bad in [
        |g: &mut SketchGroup| g.texts[0].height = 0.0,
        |g: &mut SketchGroup| g.texts[0].height = f64::NAN,
        |g: &mut SketchGroup| g.texts[0].at = [f64::INFINITY, 0.0],
        |g: &mut SketchGroup| g.texts[0].link = "missing".into(),
    ] {
        let mut broken = back.clone();
        bad(&mut broken.groups[0]);
        assert!(broken.validate_groups().is_err(), "invalid GroupText must be refused");
    }
}

/// Rectangular pattern inside a sketch group (#38115): naming only a copy pulls in the seed and
/// all copies with exact DOF, rotating turns `dir`/`dir2` and detaches an external direction line,
/// ungrouping leaves a live pattern at the rotated pose, and Free scaling doubles the pattern's
/// spacings while dropping mismatched parameter-driven `PatternSpacing` and keeping driven ones.
#[test]
fn a_group_of_a_rectangular_pattern_moves_turns_scales_and_ungroups() {
    let build_rect_grid = |with_dir_line: bool| -> (Sketch, String, String, String, String) {
        let mut sk = Sketch::new();
        let dir_line_id = if with_dir_line {
            let end = sk.add_point(v(10.0, 0.0), None).unwrap();
            sk.points[end].fixed = true;
            let l = sk.add_line_pts(0, end, None).unwrap();
            sk.curves[l].construction = true;
            Some(sk.curves[l].id.clone())
        } else {
            None
        };
        let seed = sk.add_circle(v(10.0, 10.0), 3.0, None, None).unwrap();
        let seed_id = sk.curves[seed].id.clone();
        let pat_id = sk.fresh("pat").unwrap();
        let kind = SketchPatternKind::Rectangular {
            dir: v(1.0, 0.0),
            dir2: Some(v(0.0, 1.0)),
            direction: dir_line_id,
            direction2: None,
            count: 2,
            spacing: 20.0,
            count2: 2,
            spacing2: 15.0,
            alignment: PatternAlignment::Right,
            alignment2: PatternAlignment::Right,
            reversed: false,
            reversed2: false,
            row: Default::default(),
            row2: Default::default(),
        };
        sk.patterns.push(SketchPattern {
            id: pat_id.clone(),
            entities: vec![seed_id],
            kind: kind.clone(),
            count_expression: None,
            instances: vec![],
            expressions: Default::default(),
            groups: vec![],
        });
        sk.update_pattern(0, kind).unwrap();
        let sp1 = sk.add_constraint(ConstraintKind::PatternSpacing { pattern: pat_id.clone(), second: false, value: 20.0 }, None).unwrap();
        let sp2 = sk.add_constraint(ConstraintKind::PatternSpacing { pattern: pat_id.clone(), second: true, value: 15.0 }, None).unwrap();
        let copy_curve = sk.patterns[0].instances[0].curves[0].clone();
        (sk, pat_id, copy_curve, sp1, sp2)
    };

    // Fixed group created by naming only one copy curve of a 2x2 rectangular pattern with an
    // external direction line.
    let (mut sk, pat_id, copy_curve, sp1, sp2) = build_rect_grid(true);
    let made = sk.make_group(std::slice::from_ref(&copy_curve), GroupScale::Fixed, None, Some("Grid".into())).unwrap();
    assert_eq!(sk.groups[0].curves.len(), 4, "all seed and copy curves joined");
    assert_eq!(sk.groups[0].patterns.len(), 1);
    assert_eq!(sk.groups[0].patterns[0].pattern, pat_id);
    assert!(sk.validate_groups().is_ok());
    assert!(sk.validate_patterns().is_ok());

    let (_, rep_parity) = same_as_kept_in(&sk);
    assert!(rep_parity.ok() && rep_parity.dof == 3 && rep_parity.redundant.is_empty(), "{rep_parity:?}");
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 3 && rep.redundant.is_empty(), "{rep:?}");

    // Place origin and rotate axis 90 degrees: dir/dir2 turn, external direction line detaches,
    // and ungrouping leaves a live pattern solving cleanly at the rotated pose.
    let origin = sk.point_index(&made.origin).unwrap();
    let axis = sk.curve_index(&made.axis).unwrap();
    let target = sk.add_point(sk.point(origin).unwrap() + v(25.0, -10.0), None).unwrap();
    sk.points[target].fixed = true;
    sk.add_constraint(ConstraintKind::Coincident { p: origin, q: target }, None).unwrap();
    sk.add_constraint(ConstraintKind::LineAngle { l: axis, value: FRAC_PI_2 }, None).unwrap();
    let (_, rep_placed) = same_as_kept_in(&sk);
    assert!(rep_placed.ok() && rep_placed.dof == 0 && rep_placed.redundant.is_empty(), "{rep_placed:?}");
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 0 && rep.redundant.is_empty(), "{rep:?}");
    assert!(sk.validate_groups().is_ok());
    assert!(sk.validate_patterns().is_ok());
    let SketchPatternKind::Rectangular { dir, dir2, direction, spacing, spacing2, .. } = &sk.patterns[0].kind else {
        panic!("expected rectangular pattern");
    };
    assert!(direction.is_none(), "external direction line detaches when the group turns");
    assert!(dir.dist(v(0.0, 1.0)) < 1e-6, "dir turned 90 deg: {dir:?}");
    assert!(dir2.is_some_and(|d| d.dist(v(-1.0, 0.0)) < 1e-6), "dir2 turned 90 deg: {dir2:?}");
    assert!((*spacing - 20.0).abs() < 1e-6 && (*spacing2 - 15.0).abs() < 1e-6);

    let (curves_out, released) = sk.ungroup(&made.group).unwrap();
    assert_eq!(curves_out.len(), 4);
    assert!(sk.groups.is_empty());
    assert_eq!(sk.patterns.len(), 1, "ungroup restores a live pattern");
    assert!(released.dropped.is_empty() && released.restored.contains(&sp1) && released.restored.contains(&sp2), "{released:?}");
    assert!(sk.validate_patterns().is_ok());
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.redundant.is_empty(), "live rotated pattern solves cleanly: {rep:?}");
    let seed_c = sk.point(sk.resolve_point(&format!("{}.center", sk.patterns[0].entities[0])).unwrap()).unwrap();
    let c10_id = sk.patterns[0].instances.iter().find(|i| i.index == [1, 0]).unwrap().curves[0].clone();
    let c01_id = sk.patterns[0].instances.iter().find(|i| i.index == [0, 1]).unwrap().curves[0].clone();
    let c10 = sk.point(sk.resolve_point(&format!("{c10_id}.center")).unwrap()).unwrap();
    let c01 = sk.point(sk.resolve_point(&format!("{c01_id}.center")).unwrap()).unwrap();
    assert!((c10 - seed_c).dist(v(0.0, 20.0)) < 1e-6, "slot [1, 0] offset after ungroup: {:?}", c10 - seed_c);
    assert!((c01 - seed_c).dist(v(-15.0, 0.0)) < 1e-6, "slot [0, 1] offset after ungroup: {:?}", c01 - seed_c);

    // Free group: scaling the axis to 2x doubles pattern spacings, and ungrouping keeps 2x spacing.
    let (mut sk, _, copy_curve, sp1, sp2) = build_rect_grid(false);
    let made = sk.make_group(std::slice::from_ref(&copy_curve), GroupScale::Free, None, Some("FreeGrid".into())).unwrap();
    let (_, rep) = same_as_kept_in(&sk);
    assert!(rep.ok() && rep.dof == 4 && rep.redundant.is_empty(), "{rep:?}");
    let axis = sk.curve_index(&made.axis).unwrap();
    let orig_len = sk.groups[0].length;
    sk.add_constraint(ConstraintKind::Length { l: axis, value: orig_len * 2.0 }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 3 && rep.redundant.is_empty(), "{rep:?}");
    let SketchPatternKind::Rectangular { spacing, spacing2, .. } = &sk.patterns[0].kind else { panic!("rect") };
    assert!((*spacing - 40.0).abs() < 1e-6 && (*spacing2 - 30.0).abs() < 1e-6, "spacings doubled: {spacing}, {spacing2}");
    let (_, released) = sk.ungroup(&made.group).unwrap();
    assert_eq!(sk.patterns.len(), 1);
    assert!(released.dropped.is_empty() && released.restored.contains(&sp1) && released.restored.contains(&sp2), "{released:?}");
    let SketchPatternKind::Rectangular { spacing, spacing2, .. } = &sk.patterns[0].kind else { panic!("rect") };
    assert!((*spacing - 40.0).abs() < 1e-6 && (*spacing2 - 30.0).abs() < 1e-6);
    assert!(sk.validate_patterns().is_ok());
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.redundant.is_empty(), "{rep:?}");

    // Free scaling with a parameter-driven PatternSpacing (dropped on ungroup when mismatched)
    // and a driven PatternSpacing (kept on ungroup and measuring 2x).
    let (mut sk, _, copy_curve, sp1, sp2) = build_rect_grid(false);
    sk.constraints.iter_mut().find(|c| c.id == sp1).unwrap().param = Some("pitch".into());
    sk.constraints.iter_mut().find(|c| c.id == sp2).unwrap().driven = true;
    let made = sk.make_group(std::slice::from_ref(&copy_curve), GroupScale::Free, None, None).unwrap();
    let axis = sk.curve_index(&made.axis).unwrap();
    let orig_len = sk.groups[0].length;
    sk.add_constraint(ConstraintKind::Length { l: axis, value: orig_len * 2.0 }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 3 && rep.redundant.is_empty(), "{rep:?}");
    let (_, released) = sk.ungroup(&made.group).unwrap();
    assert_eq!(sk.patterns.len(), 1, "pattern survives at 2x spacing");
    assert!(released.dropped.contains(&sp1) && !sk.constraints.iter().any(|c| c.id == sp1), "param spacing dropped: {released:?}");
    assert!(released.restored.contains(&sp2) && sk.constraints.iter().any(|c| c.id == sp2 && c.driven), "driven spacing stays: {released:?}");
    let SketchPatternKind::Rectangular { spacing, spacing2, .. } = &sk.patterns[0].kind else { panic!("rect") };
    assert!((*spacing - 40.0).abs() < 1e-6 && (*spacing2 - 30.0).abs() < 1e-6);
    assert!(sk.validate_patterns().is_ok());
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.redundant.is_empty(), "{rep:?}");
    let sp2_val = sk.constraints.iter().find(|c| c.id == sp2).unwrap().kind.value().unwrap();
    assert!((sp2_val - 30.0).abs() < 1e-6, "driven spacing measures 2x: {sp2_val}");

    // Free-scale group carrying `SpacingExtent` (occupied span 20, authored extent 25 mm) and
    // `CountList` (count 2, full cycle `[10 mm, 20 mm]`): scaling by 2x scales the authored
    // extent to `50 mm` (not `40 mm`) and preserves the complete `[20 mm, 40 mm]` spacing cycle.
    let mut sk = Sketch::new();
    let c1 = sk.add_circle(v(0.0, 0.0), 1.0, None, None).unwrap();
    let c1_id = sk.curves[c1].id.clone();
    let se_id = sk.fresh("pat").unwrap();
    let se_kind = SketchPatternKind::Rectangular {
        dir: v(1.0, 0.0),
        dir2: None,
        direction: None,
        direction2: None,
        count: 3,
        spacing: 10.0,
        count2: 1,
        spacing2: 10.0,
        alignment: PatternAlignment::Right,
        alignment2: PatternAlignment::Right,
        reversed: false,
        reversed2: false,
        row: Box::new(crate::pattern::SketchPatternRow {
            distance: crate::pattern::PatternDistance::SpacingExtent,
            extent: Some("25 mm".into()),
            spacing_list: Vec::new(),
            copy_at_end: false,
            offsets: vec![0.0, 10.0, 20.0],
        }),
        row2: Default::default(),
    };
    sk.patterns.push(SketchPattern {
        id: se_id,
        entities: vec![c1_id.clone()],
        kind: se_kind.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![],
    });
    sk.update_pattern(0, se_kind).unwrap();

    let c2 = sk.add_circle(v(0.0, 15.0), 1.0, None, None).unwrap();
    let c2_id = sk.curves[c2].id.clone();
    let cl_id = sk.fresh("pat").unwrap();
    let cl_kind = SketchPatternKind::Rectangular {
        dir: v(1.0, 0.0),
        dir2: None,
        direction: None,
        direction2: None,
        count: 2,
        spacing: 10.0,
        count2: 1,
        spacing2: 10.0,
        alignment: PatternAlignment::Right,
        alignment2: PatternAlignment::Right,
        reversed: false,
        reversed2: false,
        row: Box::new(crate::pattern::SketchPatternRow {
            distance: crate::pattern::PatternDistance::CountList,
            extent: None,
            spacing_list: vec!["10 mm".into(), "20 mm".into()],
            copy_at_end: false,
            offsets: vec![0.0, 10.0],
        }),
        row2: Default::default(),
    };
    sk.patterns.push(SketchPattern {
        id: cl_id,
        entities: vec![c2_id.clone()],
        kind: cl_kind.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![],
    });
    sk.update_pattern(1, cl_kind).unwrap();

    let made = sk.make_group(&[c1_id, c2_id], GroupScale::Free, None, None).unwrap();
    let axis = sk.curve_index(&made.axis).unwrap();
    let l0 = sk.groups[0].length;
    sk.add_constraint(ConstraintKind::Length { l: axis, value: l0 * 2.0 }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.redundant.is_empty(), "{rep:?}");
    let SketchPatternKind::Rectangular { row: se_row, .. } = &sk.patterns[0].kind else { panic!("rect") };
    assert_eq!(se_row.extent.as_deref(), Some("50 mm"), "SpacingExtent must scale authored extent 25->50, not occupied span 40");
    let SketchPatternKind::Rectangular { row: cl_row, .. } = &sk.patterns[1].kind else { panic!("rect") };
    assert_eq!(cl_row.spacing_list, vec!["20 mm", "40 mm"], "CountList must preserve and scale the complete authored cycle");

    // `scale_group_lengths` (used by `sketch.scale` and uniform `sketch.transform`) also updates
    // captured `extent` and `spacing_list` baselines before `sync_group_sources`.
    let mut scaled_sk = sk.clone();
    let gid = scaled_sk.groups[0].id.clone();
    let (ao, ax) = scaled_sk.curves[axis].kind.ends().unwrap();
    let o_pos = scaled_sk.points[ao].pos;
    scaled_sk.points[ax].pos = o_pos + (scaled_sk.points[ax].pos - o_pos) * 1.5;
    scaled_sk.scale_group_lengths(std::slice::from_ref(&gid), 1.5).unwrap();
    assert!(scaled_sk.sync_group_sources());
    let SketchPatternKind::Rectangular { row: se_row, .. } = &scaled_sk.patterns[0].kind else { panic!("rect") };
    assert_eq!(se_row.extent.as_deref(), Some("75 mm"), "scale_group_lengths + sync_group_sources must scale captured extent");
    let SketchPatternKind::Rectangular { row: cl_row, .. } = &scaled_sk.patterns[1].kind else { panic!("rect") };
    assert_eq!(cl_row.spacing_list, vec!["30 mm", "60 mm"], "scale_group_lengths + sync_group_sources must scale full spacing list");

    // Composed displacement validation: scaling a Free group carrying a 10-copy pattern so
    // `spacing <= MAX_COORD` yet `(count - 1) * spacing > MAX_COORD` must fail `sync_group_sources`
    // atomically without writing out-of-range offsets into `PatternPoint` constraints.
    let mut overflow = Sketch::new();
    let oc = overflow.add_circle(v(0.0, 0.0), 1.0, None, None).unwrap();
    let oc_id = overflow.curves[oc].id.clone();
    let op_id = overflow.fresh("pat").unwrap();
    let op_kind = SketchPatternKind::Rectangular {
        dir: v(1.0, 0.0),
        dir2: None,
        direction: None,
        direction2: None,
        count: 10,
        spacing: 10.0,
        count2: 1,
        spacing2: 10.0,
        alignment: PatternAlignment::Right,
        alignment2: PatternAlignment::Right,
        reversed: false,
        reversed2: false,
        row: Default::default(),
        row2: Default::default(),
    };
    overflow.patterns.push(SketchPattern {
        id: op_id,
        entities: vec![oc_id.clone()],
        kind: op_kind.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![],
    });
    overflow.update_pattern(0, op_kind).unwrap();
    let omade = overflow.make_group(&[oc_id], GroupScale::Free, None, None).unwrap();
    let oaxis = overflow.curve_index(&omade.axis).unwrap();
    let (oo, ox) = overflow.curves[oaxis].kind.ends().unwrap();
    let base_vec = overflow.points[ox].pos - overflow.points[oo].pos;
    // Scale so spacing becomes 0.25 * MAX_COORD (<= MAX_COORD) while 9 * spacing = 2.25 * MAX_COORD (> MAX_COORD).
    overflow.points[ox].pos = overflow.points[oo].pos + base_vec * (crate::MAX_COORD * 0.25 / 10.0);
    let pats_before = overflow.patterns.clone();
    let cons_before = overflow.constraints.clone();
    assert!(!overflow.sync_group_sources(), "composed pattern displacement past MAX_COORD must reject");
    assert_eq!(overflow.patterns, pats_before, "rejected sync_group_sources must leave patterns untouched");
    assert_eq!(overflow.constraints, cons_before, "rejected sync_group_sources must leave constraints untouched");
}

/// Circular pattern inside a sketch group (#38115): a free loose center point is adopted into
/// `group.loose`, moves and turns with the group, and stays valid after ungroup; the sketch origin
/// (`p0`) and fixed/pinned centers are not adopted into `group.loose`.
#[test]
fn a_group_of_a_circular_pattern_carries_loose_center_and_spares_origin() {
    // Free (loose) center point: adopted into group.loose and carried along when moving/turning.
    let mut sk = Sketch::new();
    let center = sk.add_point(v(10.0, 5.0), None).unwrap();
    let center_id = sk.points[center].id.clone();
    let seed = sk.add_circle(v(25.0, 5.0), 2.0, None, None).unwrap();
    let pat_id = sk.fresh("pat").unwrap();
    let kind = SketchPatternKind::Circular { center: center_id.clone(), count: 3, angle: 180.0, alignment: PatternAlignment::Right, reversed: false };
    sk.patterns.push(SketchPattern {
        id: pat_id,
        entities: vec![sk.curves[seed].id.clone()],
        kind: kind.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![],
    });
    sk.update_pattern(0, kind).unwrap();
    let copy_curve = sk.patterns[0].instances[0].curves[0].clone();
    let made = sk.make_group(std::slice::from_ref(&copy_curve), GroupScale::Fixed, None, Some("Arc".into())).unwrap();
    assert_eq!(sk.groups[0].curves.len(), 3);
    assert_eq!(sk.groups[0].patterns.len(), 1);
    assert_eq!(sk.groups[0].loose, vec![center_id.clone()]);
    assert!(sk.groups[0].points.iter().any(|(id, _)| id == &center_id));
    assert!(sk.validate_groups().is_ok());
    assert!(sk.validate_patterns().is_ok());
    let (_, rep) = same_as_kept_in(&sk);
    assert!(rep.ok() && rep.dof == 3 && rep.redundant.is_empty(), "{rep:?}");

    let origin = sk.point_index(&made.origin).unwrap();
    let axis = sk.curve_index(&made.axis).unwrap();
    let o0 = sk.point(origin).unwrap();
    let c_rel = sk.point(center).unwrap() - o0;
    let target_pos = o0 + v(30.0, 20.0);
    let target = sk.add_point(target_pos, None).unwrap();
    sk.points[target].fixed = true;
    sk.add_constraint(ConstraintKind::Coincident { p: origin, q: target }, None).unwrap();
    sk.add_constraint(ConstraintKind::LineAngle { l: axis, value: FRAC_PI_2 }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 0 && rep.redundant.is_empty(), "{rep:?}");
    let expected_center = target_pos + v(-c_rel.y, c_rel.x);
    assert!(sk.point(center).unwrap().dist(expected_center) < 1e-6, "center moved with group: {:?} vs {expected_center:?}", sk.point(center));

    let (_, released) = sk.ungroup(&made.group).unwrap();
    assert!(sk.groups.is_empty());
    assert_eq!(sk.patterns.len(), 1, "circular pattern stays valid at the new center");
    assert!(released.dropped.is_empty(), "{released:?}");
    assert!(sk.validate_patterns().is_ok());
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.redundant.is_empty(), "{rep:?}");
    assert!(sk.point(center).unwrap().dist(expected_center) < 1e-6);

    // Center == sketch origin (p0): must NOT be adopted into group.loose.
    let mut sk = Sketch::new();
    let seed = sk.add_circle(v(20.0, 0.0), 2.0, None, None).unwrap();
    let seed_id = sk.curves[seed].id.clone();
    let origin_id = sk.points[0].id.clone();
    let pat_id = sk.fresh("pat").unwrap();
    let kind = SketchPatternKind::Circular { center: origin_id.clone(), count: 3, angle: 360.0, alignment: PatternAlignment::Right, reversed: false };
    sk.patterns.push(SketchPattern {
        id: pat_id,
        entities: vec![seed_id.clone()],
        kind: kind.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![],
    });
    sk.update_pattern(0, kind).unwrap();
    sk.make_group(std::slice::from_ref(&seed_id), GroupScale::Fixed, None, None).unwrap();
    assert!(sk.groups[0].loose.is_empty(), "origin p0 must not join group.loose");
    assert!(!sk.groups[0].points.iter().any(|(id, _)| id == &origin_id));
    assert_eq!(sk.groups[0].patterns.len(), 1);
    assert!(sk.validate_groups().is_ok());
    assert!(sk.validate_patterns().is_ok());
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 3 && rep.redundant.is_empty(), "{rep:?}");

    // Fixed center point (both fixed flag and Fix constraint): must NOT be adopted into group.loose.
    for use_fix_constraint in [false, true] {
        let mut sk = Sketch::new();
        let cp = sk.add_point(v(10.0, 10.0), None).unwrap();
        if use_fix_constraint {
            sk.add_constraint(ConstraintKind::Fix { p: cp }, None).unwrap();
        } else {
            sk.points[cp].fixed = true;
        }
        let cp_id = sk.points[cp].id.clone();
        let seed = sk.add_circle(v(25.0, 10.0), 2.0, None, None).unwrap();
        let seed_id = sk.curves[seed].id.clone();
        let pat_id = sk.fresh("pat").unwrap();
        let kind = SketchPatternKind::Circular { center: cp_id.clone(), count: 3, angle: 360.0, alignment: PatternAlignment::Right, reversed: false };
        sk.patterns.push(SketchPattern {
            id: pat_id,
            entities: vec![seed_id.clone()],
            kind: kind.clone(),
            count_expression: None,
            instances: vec![],
            expressions: Default::default(),
            groups: vec![],
        });
        sk.update_pattern(0, kind).unwrap();
        sk.make_group(std::slice::from_ref(&seed_id), GroupScale::Fixed, None, None).unwrap();
        assert!(sk.groups[0].loose.is_empty(), "fixed center must not join group.loose (fix={use_fix_constraint})");
        assert!(!sk.groups[0].points.iter().any(|(id, _)| id == &cp_id));
        assert_eq!(sk.groups[0].patterns.len(), 1);
        assert!(sk.validate_groups().is_ok());
        assert!(sk.validate_patterns().is_ok());
        let rep = solve(&mut sk);
        assert!(rep.ok() && rep.dof == 3 && rep.redundant.is_empty(), "{rep:?}");
    }
}

/// Patterning closed sketch groups (#38115): rectangular and circular group patterns keep exact
/// DOF and zero redundancy, propagate Free scaling to copy groups, sync open/edit/close edits on
/// the seed group to every copy group, and compose cleanly with a pattern carried inside the group.
#[test]
fn a_closed_group_patterns_rectangularly_and_circularly_with_exact_dof() {
    // 1. Closed Fixed group patterned 3x rectangularly.
    let (mut sk, _l, c, o, axis) = profile_group(GroupScale::Fixed);
    let seed_gid = sk.groups[0].id.clone();
    let pat_id = sk.fresh("pat").unwrap();
    let rect_kind = SketchPatternKind::Rectangular {
        dir: v(1.0, 0.0),
        dir2: None,
        direction: None,
        direction2: None,
        count: 3,
        spacing: 60.0,
        count2: 1,
        spacing2: 60.0,
        alignment: PatternAlignment::Right,
        alignment2: PatternAlignment::Right,
        reversed: false,
        reversed2: false,
        row: Default::default(),
        row2: Default::default(),
    };
    sk.patterns.push(SketchPattern {
        id: pat_id,
        entities: sk.groups[0].curves.clone(),
        kind: rect_kind.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![seed_gid.clone()],
    });
    sk.update_pattern(0, rect_kind).unwrap();
    assert_eq!(sk.groups.len(), 3);
    assert_eq!(sk.patterns[0].instances.len(), 2);
    assert!(sk.validate_groups().is_ok());
    assert!(sk.validate_patterns().is_ok());

    let (_, rep) = same_as_kept_in(&sk);
    assert!(rep.ok() && rep.dof == 3 && rep.redundant.is_empty(), "{rep:?}");

    let mut placed = sk.clone();
    placed.add_constraint(ConstraintKind::Coincident { p: o, q: 0 }, None).unwrap();
    placed.add_constraint(ConstraintKind::LineAngle { l: axis, value: 30f64.to_radians() }, None).unwrap();
    let (solved, rep) = same_as_kept_in(&placed);
    assert!(rep.ok() && rep.dof == 0 && rep.redundant.is_empty(), "{rep:?}");
    for (k, inst) in solved.patterns[0].instances.iter().enumerate() {
        let shift = v(60.0 * (k + 1) as f64, 0.0);
        for (seed_pid, copy_pid) in &inst.points {
            let sp = solved.point(solved.point_index(seed_pid).unwrap()).unwrap();
            let cp = solved.point(solved.point_index(copy_pid).unwrap()).unwrap();
            assert!(cp.dist(sp + shift) < 1e-7, "copy {k} point {copy_pid}: {cp:?} vs {:?}", sp + shift);
        }
        let copy_grp = solved.groups.iter().find(|b| b.id == inst.groups[0].1).unwrap();
        let copy_circle = solved.curve_index(&copy_grp.radii[0].0).unwrap();
        assert!((solved.radius(copy_circle).unwrap() - 5.0).abs() < 1e-7);
    }

    // 2. Open the patterned seed group, delete a curve and add a line, close: copies update to match.
    let seed_c_id = sk.curves[c].id.clone();
    let old_copy_lines: Vec<Vec<String>> = sk.patterns[0]
        .instances
        .iter()
        .map(|inst| {
            let cg = sk.groups.iter().find(|b| b.id == inst.groups[0].1).unwrap();
            cg.curves[..4].to_vec()
        })
        .collect();
    sk.open_group(&seed_gid).unwrap();
    let c_idx = sk.curve_index(&seed_c_id).unwrap();
    sk.remove_curves(&[c_idx]);
    let diag = sk.add_line(v(15.0, 10.0), v(45.0, 20.0), None, None, None).unwrap();
    let diag_id = sk.curves[diag].id.clone();
    let closed = sk.close_group(&seed_gid).unwrap();
    assert!(closed.made.is_some());
    assert!(closed.added.contains(&diag_id));
    assert_eq!(sk.patterns.len(), 1, "pattern survives editing open seed group");
    assert!(sk.validate_groups().is_ok());
    assert!(sk.validate_patterns().is_ok());
    let seed_grp = sk.groups.iter().find(|b| b.id == seed_gid).unwrap();
    assert_eq!(seed_grp.curves.len(), 5);
    assert!(seed_grp.radii.is_empty());
    for (k, inst) in sk.patterns[0].instances.iter().enumerate() {
        let copy_grp = sk.groups.iter().find(|b| b.id == inst.groups[0].1).unwrap();
        assert_eq!(copy_grp.curves.len(), 5, "copy {k} curve count matches edited seed");
        assert!(copy_grp.radii.is_empty(), "deleted circle removed from copy {k}");
        assert_eq!(&copy_grp.curves[..4], old_copy_lines[k].as_slice(), "surviving copy curve ids preserved");
        let copy_diag = sk.curve_index(&copy_grp.curves[4]).unwrap();
        let (da, db) = line_pts(&sk, copy_diag);
        let shift = v(60.0 * (k + 1) as f64, 0.0);
        assert!(da.dist(v(15.0, 10.0) + shift) < 1e-6 && db.dist(v(45.0, 20.0) + shift) < 1e-6);
    }
    let (_, rep) = same_as_kept_in(&sk);
    assert!(rep.ok() && rep.dof == 3 && rep.redundant.is_empty(), "{rep:?}");

    // 3. Closed Free group patterned 3x circularly around a free center point (4 + 2 = 6 DOF).
    let (mut sk, l, c, _o, axis) = profile_group(GroupScale::Free);
    let seed_gid = sk.groups[0].id.clone();
    let center = sk.add_point(v(-20.0, 15.0), None).unwrap();
    let center_id = sk.points[center].id.clone();
    let pat_id = sk.fresh("pat").unwrap();
    let circ_kind = SketchPatternKind::Circular { center: center_id, count: 3, angle: 360.0, alignment: PatternAlignment::Right, reversed: false };
    sk.patterns.push(SketchPattern {
        id: pat_id,
        entities: sk.groups[0].curves.clone(),
        kind: circ_kind.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![seed_gid],
    });
    sk.update_pattern(0, circ_kind).unwrap();
    assert_eq!(sk.groups.len(), 3);
    assert_eq!(sk.patterns[0].instances.len(), 2);
    assert!(sk.validate_groups().is_ok());
    assert!(sk.validate_patterns().is_ok());

    let (_, rep) = same_as_kept_in(&sk);
    assert!(rep.ok() && rep.dof == 6 && rep.redundant.is_empty(), "Free group (4) + free center (2) = 6 DOF: {rep:?}");

    let orig_len = sk.groups[0].length;
    sk.add_constraint(ConstraintKind::Length { l: axis, value: orig_len * 2.0 }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok() && rep.dof == 5 && rep.redundant.is_empty(), "{rep:?}");
    assert!((sk.radius(c).unwrap() - 10.0).abs() < 1e-6);
    let (sa, sb) = line_pts(&sk, l[0]);
    assert!((sa.dist(sb) - 80.0).abs() < 1e-6);
    let c_pos = sk.point(center).unwrap();
    for (k, inst) in sk.patterns[0].instances.iter().enumerate() {
        let copy_grp = sk.groups.iter().find(|b| b.id == inst.groups[0].1).unwrap();
        let copy_axis = sk.curve_index(&copy_grp.axis).unwrap();
        let (ao, ax) = line_pts(&sk, copy_axis);
        assert!((ao.dist(ax) - orig_len * 2.0).abs() < 1e-6, "copy {k} axis scaled 2x: {}", ao.dist(ax));
        let copy_circle = sk.curve_index(&copy_grp.radii[0].0).unwrap();
        assert!((sk.radius(copy_circle).unwrap() - 10.0).abs() < 1e-6, "copy {k} circle scaled 2x");
        let copy_side = sk.curve_index(&copy_grp.curves[0]).unwrap();
        let (ca, cb) = line_pts(&sk, copy_side);
        assert!((ca.dist(cb) - 80.0).abs() < 1e-6, "copy {k} side scaled 2x");
        let ang = (120.0 * (k + 1) as f64).to_radians();
        let (sin, cos) = ang.det_sin_cos();
        for (seed_pid, copy_pid) in &inst.points {
            let sp = sk.point(sk.point_index(seed_pid).unwrap()).unwrap();
            let cp = sk.point(sk.point_index(copy_pid).unwrap()).unwrap();
            let d = sp - c_pos;
            let expected = c_pos + v(d.x * cos - d.y * sin, d.x * sin + d.y * cos);
            assert!(cp.dist(expected) < 1e-6, "copy {k} point {copy_pid}: {cp:?} vs {expected:?}");
        }
    }
    assert!(sk.validate_groups().is_ok());
    assert!(sk.validate_patterns().is_ok());

    // 4. Combined: a closed group carrying a 2x1 pattern, itself patterned 2x into a copy group.
    let mut sk = Sketch::new();
    let seed_c = sk.add_circle(v(5.0, 5.0), 2.0, None, None).unwrap();
    let seed_c_id = sk.curves[seed_c].id.clone();
    let inner_id = sk.fresh("pat").unwrap();
    let inner_kind = SketchPatternKind::Rectangular {
        dir: v(1.0, 0.0),
        dir2: None,
        direction: None,
        direction2: None,
        count: 2,
        spacing: 15.0,
        count2: 1,
        spacing2: 15.0,
        alignment: PatternAlignment::Right,
        alignment2: PatternAlignment::Right,
        reversed: false,
        reversed2: false,
        row: Default::default(),
        row2: Default::default(),
    };
    sk.patterns.push(SketchPattern {
        id: inner_id.clone(),
        entities: vec![seed_c_id.clone()],
        kind: inner_kind.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![],
    });
    sk.update_pattern(0, inner_kind).unwrap();
    let made = sk.make_group(std::slice::from_ref(&seed_c_id), GroupScale::Fixed, None, Some("Pair".into())).unwrap();
    assert_eq!(sk.groups[0].curves.len(), 2);
    assert_eq!(sk.groups[0].patterns.len(), 1);
    assert_eq!(sk.groups[0].patterns[0].pattern, inner_id);

    let outer_id = sk.fresh("pat").unwrap();
    let outer_kind = SketchPatternKind::Rectangular {
        dir: v(0.0, 1.0),
        dir2: None,
        direction: None,
        direction2: None,
        count: 2,
        spacing: 25.0,
        count2: 1,
        spacing2: 25.0,
        alignment: PatternAlignment::Right,
        alignment2: PatternAlignment::Right,
        reversed: false,
        reversed2: false,
        row: Default::default(),
        row2: Default::default(),
    };
    sk.patterns.push(SketchPattern {
        id: outer_id,
        entities: sk.groups[0].curves.clone(),
        kind: outer_kind.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![made.group.clone()],
    });
    sk.update_pattern(1, outer_kind).unwrap();
    assert_eq!(sk.groups.len(), 2);
    assert_eq!(sk.patterns[1].instances.len(), 1);
    assert_eq!(sk.patterns[1].instances[0].groups.len(), 1);
    assert!(sk.validate_groups().is_ok());
    assert!(sk.validate_patterns().is_ok());

    let (_, rep) = same_as_kept_in(&sk);
    assert!(rep.ok() && rep.dof == 3 && rep.redundant.is_empty(), "{rep:?}");

    let origin = sk.point_index(&made.origin).unwrap();
    let axis = sk.curve_index(&made.axis).unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: origin, q: 0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::LineAngle { l: axis, value: FRAC_PI_2 }, None).unwrap();
    let (solved, rep) = same_as_kept_in(&sk);
    assert!(rep.ok() && rep.dof == 0 && rep.redundant.is_empty(), "{rep:?}");
    assert!(solved.validate_groups().is_ok());
    assert!(solved.validate_patterns().is_ok());
    let SketchPatternKind::Rectangular { dir: inner_dir, .. } = &solved.patterns[0].kind else { panic!("rect") };
    assert!(inner_dir.dist(v(0.0, 1.0)) < 1e-6, "inner pattern rotated 90 deg: {inner_dir:?}");
    for (seed_pid, copy_pid) in &solved.patterns[1].instances[0].points {
        let sp = solved.point(solved.point_index(seed_pid).unwrap()).unwrap();
        let cp = solved.point(solved.point_index(copy_pid).unwrap()).unwrap();
        assert!(cp.dist(sp + v(0.0, 25.0)) < 1e-7, "copy group shifted by (0, 25): {cp:?} vs {:?}", sp + v(0.0, 25.0));
    }

    // Group created on an existing axis whose member shares an axis endpoint (`make_group_on`):
    // patterning reuses the copied axis endpoints (exact DOF = 3, zero redundancy) and editing
    // contents keeps reusing them cleanly.
    let mut sk = Sketch::new();
    let axis_i = sk.add_line(v(0.0, 0.0), v(10.0, 0.0), None, None, None).unwrap();
    let axis_id = sk.curves[axis_i].id.clone();
    let (ao, _) = sk.curves[axis_i].kind.ends().unwrap();
    let tip = sk.add_point(v(0.0, 8.0), None).unwrap();
    let leg_i = sk.add_curve(CurveKind::Line { a: ao, b: tip }, None).unwrap();
    let leg_id = sk.curves[leg_i].id.clone();
    let made = sk.make_group_on(std::slice::from_ref(&leg_id), &axis_id, GroupScale::Fixed, None).unwrap();
    let pat_id = sk.fresh("pat").unwrap();
    let kind = SketchPatternKind::Rectangular {
        dir: v(1.0, 0.0),
        dir2: None,
        direction: None,
        direction2: None,
        count: 2,
        spacing: 25.0,
        count2: 1,
        spacing2: 25.0,
        alignment: PatternAlignment::Right,
        alignment2: PatternAlignment::Right,
        reversed: false,
        reversed2: false,
        row: Default::default(),
        row2: Default::default(),
    };
    sk.patterns.push(SketchPattern {
        id: pat_id,
        entities: vec![leg_id.clone()],
        kind: kind.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![made.group.clone()],
    });
    let idx = sk.patterns.len() - 1;
    sk.update_pattern(idx, kind).unwrap();
    let copy_gid = sk.patterns[idx].instances[0].groups[0].1.clone();
    let copy_group = sk.groups.iter().find(|b| b.id == copy_gid).unwrap();
    let (copy_ao, _) = sk.curves[sk.curve_index(&copy_group.axis).unwrap()].kind.ends().unwrap();
    let copy_leg = &sk.curves[sk.curve_index(&copy_group.curves[0]).unwrap()];
    assert!(copy_leg.kind.point_ids().contains(&copy_ao), "copy member reuses copied axis endpoint");
    let (_, rep) = same_as_kept_in(&sk);
    assert!(rep.ok() && rep.dof == 3 && rep.redundant.is_empty(), "{rep:?}");

    // Count-1 mixed pattern `[group, plain]` preserves the plain sibling curve across group edits.
    let plain_i = sk.add_circle(v(0.0, 20.0), 3.0, None, None).unwrap();
    let plain_id = sk.curves[plain_i].id.clone();
    let single_pat_id = sk.fresh("pat").unwrap();
    sk.patterns.push(SketchPattern {
        id: single_pat_id.clone(),
        entities: vec![leg_id.clone(), plain_id.clone()],
        kind: SketchPatternKind::Rectangular {
            dir: v(0.0, 1.0),
            dir2: None,
            direction: None,
            direction2: None,
            count: 1,
            spacing: 20.0,
            count2: 1,
            spacing2: 20.0,
            alignment: PatternAlignment::Right,
            alignment2: PatternAlignment::Right,
            reversed: false,
            reversed2: false,
            row: Default::default(),
            row2: Default::default(),
        },
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![made.group.clone()],
    });
    sk.edit_group(&made.group, None, Some(Some("Renamed".into())), &[], &[]).unwrap();
    let single = sk.patterns.iter().find(|p| p.id == single_pat_id).unwrap();
    assert!(single.entities.contains(&plain_id), "count-1 plain sibling must survive group edit: {:?}", single.entities);

    // Two-level chained group pattern A -> B -> C: removing one member curve from A updates both
    // B and C cleanly without retiring the B -> C pattern before B is processed.
    let mut chain = Sketch::new();
    let la = chain.add_line(v(0.0, 0.0), v(10.0, 0.0), None, None, None).unwrap();
    let lb = chain.add_line(v(0.0, 4.0), v(10.0, 4.0), None, None, None).unwrap();
    let la_id = chain.curves[la].id.clone();
    let lb_id = chain.curves[lb].id.clone();
    let ga = chain.make_group(&[la_id.clone(), lb_id.clone()], GroupScale::Fixed, None, None).unwrap().group;
    let rect_kind = |dx: f64, dy: f64| SketchPatternKind::Rectangular {
        dir: v(dx, dy).normalized().unwrap(),
        dir2: None,
        direction: None,
        direction2: None,
        count: 2,
        spacing: v(dx, dy).len(),
        count2: 1,
        spacing2: 10.0,
        alignment: PatternAlignment::Right,
        alignment2: PatternAlignment::Right,
        reversed: false,
        reversed2: false,
        row: Default::default(),
        row2: Default::default(),
    };
    let p_ab = chain.fresh("pat").unwrap();
    let k_ab = rect_kind(20.0, 0.0);
    chain.patterns.push(SketchPattern {
        id: p_ab,
        entities: vec![la_id.clone(), lb_id.clone()],
        kind: k_ab.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![ga.clone()],
    });
    let idx_ab = chain.patterns.len() - 1;
    chain.update_pattern(idx_ab, k_ab).unwrap();
    let gb = chain.patterns[idx_ab].instances[0].groups[0].1.clone();
    let gb_curves = chain.groups.iter().find(|b| b.id == gb).unwrap().curves.clone();
    let p_bc = chain.fresh("pat").unwrap();
    let k_bc = rect_kind(0.0, 20.0);
    chain.patterns.push(SketchPattern {
        id: p_bc,
        entities: gb_curves,
        kind: k_bc.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![gb.clone()],
    });
    let idx_bc = chain.patterns.len() - 1;
    chain.update_pattern(idx_bc, k_bc).unwrap();
    let gc = chain.patterns[idx_bc].instances[0].groups[0].1.clone();
    chain.open_group(&ga).unwrap();
    let drop_i = chain.curve_index(&lb_id).unwrap();
    chain.remove_curves(&[drop_i]);
    chain.close_group(&ga).unwrap();
    assert_eq!(chain.patterns.len(), 2, "both A->B and B->C patterns survive deleting a curve from A");
    assert_eq!(chain.groups.iter().find(|b| b.id == gb).unwrap().curves.len(), 1);
    assert_eq!(chain.groups.iter().find(|b| b.id == gc).unwrap().curves.len(), 1);
    assert!(chain.validate_groups().is_ok());
    assert!(chain.validate_patterns().is_ok());

    // `sync_group_sources` is atomic: a collapsed pattern group leaves an earlier text group's
    // link source unchanged when sync returns `false`.
    let mut atomic = text_sketch("AB", v(0.0, 0.0), 8.0);
    let tcurve = atomic.curves[0].id.clone();
    let tmade = atomic.make_group(&[tcurve], GroupScale::Fixed, None, None).unwrap();
    let p_seed = atomic.add_circle(v(40.0, 0.0), 2.0, None, None).unwrap();
    let p_seed_id = atomic.curves[p_seed].id.clone();
    let pid = atomic.fresh("pat").unwrap();
    let pkind = SketchPatternKind::Rectangular {
        dir: v(1.0, 0.0),
        dir2: None,
        direction: None,
        direction2: None,
        count: 2,
        spacing: 10.0,
        count2: 1,
        spacing2: 10.0,
        alignment: PatternAlignment::Right,
        alignment2: PatternAlignment::Right,
        reversed: false,
        reversed2: false,
        row: Default::default(),
        row2: Default::default(),
    };
    atomic.patterns.push(SketchPattern {
        id: pid,
        entities: vec![p_seed_id.clone()],
        kind: pkind.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![],
    });
    let pi = atomic.patterns.len() - 1;
    atomic.update_pattern(pi, pkind).unwrap();
    let pmade = atomic.make_group(&[p_seed_id], GroupScale::Free, None, None).unwrap();
    // Move the text group's axis so `sync_group_texts` would mutate `links`, while collapsing the
    // second group's axis to zero length so `sync_group_patterns` rejects.
    let (to, tx) = atomic.curves[atomic.curve_index(&tmade.axis).unwrap()].kind.ends().unwrap();
    atomic.points[to].pos += v(5.0, 0.0);
    atomic.points[tx].pos += v(5.0, 0.0);
    let (po, px) = atomic.curves[atomic.curve_index(&pmade.axis).unwrap()].kind.ends().unwrap();
    atomic.points[px].pos = atomic.points[po].pos;
    let links_before = atomic.links.clone();
    assert!(!atomic.sync_group_sources(), "collapsed axis must fail sync_group_sources");
    assert_eq!(atomic.links, links_before, "failed sync_group_sources must roll back earlier text link changes");
}

/// Saved `GroupPattern` entries and patterned groups (`SketchPattern::groups` /
/// `PatternInstance::groups`) round-trip through JSON and refuse hostile or malformed saved data.
#[test]
fn group_patterns_and_patterned_groups_round_trip_and_reject_hostile_data() {
    let mut sk = Sketch::new();
    let seed_c = sk.add_circle(v(5.0, 5.0), 2.0, None, None).unwrap();
    let seed_c_id = sk.curves[seed_c].id.clone();
    let inner_id = sk.fresh("pat").unwrap();
    let inner_kind = SketchPatternKind::Rectangular {
        dir: v(1.0, 0.0),
        dir2: None,
        direction: None,
        direction2: None,
        count: 2,
        spacing: 15.0,
        count2: 1,
        spacing2: 15.0,
        alignment: PatternAlignment::Right,
        alignment2: PatternAlignment::Right,
        reversed: false,
        reversed2: false,
        row: Default::default(),
        row2: Default::default(),
    };
    sk.patterns.push(SketchPattern {
        id: inner_id,
        entities: vec![seed_c_id.clone()],
        kind: inner_kind.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![],
    });
    sk.update_pattern(0, inner_kind).unwrap();
    let made = sk.make_group(std::slice::from_ref(&seed_c_id), GroupScale::Fixed, None, Some("Pair".into())).unwrap();

    let outer_id = sk.fresh("pat").unwrap();
    let outer_kind = SketchPatternKind::Rectangular {
        dir: v(0.0, 1.0),
        dir2: None,
        direction: None,
        direction2: None,
        count: 3,
        spacing: 25.0,
        count2: 1,
        spacing2: 25.0,
        alignment: PatternAlignment::Right,
        alignment2: PatternAlignment::Right,
        reversed: false,
        reversed2: false,
        row: Default::default(),
        row2: Default::default(),
    };
    sk.patterns.push(SketchPattern {
        id: outer_id,
        entities: sk.groups[0].curves.clone(),
        kind: outer_kind.clone(),
        count_expression: None,
        instances: vec![],
        expressions: Default::default(),
        groups: vec![made.group.clone()],
    });
    sk.update_pattern(1, outer_kind).unwrap();

    let g0 = sk.groups[0].id.clone();
    let g1 = sk.groups[1].id.clone();
    let g2 = sk.groups[2].id.clone();

    let saved = serde_json::to_string(&sk).unwrap();
    let back: Sketch = serde_json::from_str(&saved).unwrap();
    assert_eq!(back, sk);
    assert_eq!(back.groups[0].patterns.len(), 1);
    assert_eq!(back.patterns[1].groups, vec![g0.clone()]);
    assert_eq!(back.patterns[1].instances[0].groups, vec![(g0.clone(), g1.clone())]);
    assert_eq!(back.patterns[1].instances[1].groups, vec![(g0, g2)]);
    assert!(back.validate_groups().is_ok());
    assert!(back.validate_patterns().is_ok());

    let group_cases: &[(&str, fn(&mut Sketch))] = &[
        ("NaN dir", |s| s.groups[0].patterns[0].dir = Some(v(f64::NAN, 0.0))),
        ("infinite dir", |s| s.groups[0].patterns[0].dir = Some(v(f64::INFINITY, 0.0))),
        ("zero dir", |s| s.groups[0].patterns[0].dir = Some(Vec2::ZERO)),
        ("non-unit dir", |s| s.groups[0].patterns[0].dir = Some(v(2.0, 0.0))),
        ("NaN spacing", |s| s.groups[0].patterns[0].spacing = f64::NAN),
        ("infinite spacing", |s| s.groups[0].patterns[0].spacing = f64::INFINITY),
        ("NaN spacing2", |s| s.groups[0].patterns[0].spacing2 = f64::NAN),
        ("missing pattern id", |s| s.groups[0].patterns[0].pattern = "missing_pat".into()),
        ("empty pattern id", |s| s.groups[0].patterns[0].pattern.clear()),
        ("open group with non-empty patterns", |s| s.groups[0].open = Some(GroupOpen::default())),
        ("two groups claiming the same pattern", |s| {
            let dup = s.groups[0].patterns[0].clone();
            s.groups[1].patterns.push(dup);
        }),
        ("group carrying a group-pattern", |s| {
            let outer = s.patterns[1].id.clone();
            s.groups[0].patterns[0].pattern = outer;
        }),
    ];
    for &(label, corrupt) in group_cases {
        let mut broken = back.clone();
        corrupt(&mut broken);
        assert!(broken.validate_groups().is_err(), "validate_groups must refuse: {label}");
    }

    let pattern_cases: &[(&str, fn(&mut Sketch))] = &[
        ("unknown seed group in pat.groups", |s| s.patterns[1].groups[0] = "missing_seed".into()),
        ("duplicate seed group in pat.groups", |s| {
            let g = s.patterns[1].groups[0].clone();
            s.patterns[1].groups.push(g);
        }),
        ("unknown copy group in inst.groups", |s| s.patterns[1].instances[0].groups[0].1 = "missing_copy".into()),
        ("unknown seed group in inst.groups", |s| s.patterns[1].instances[0].groups[0].0 = "missing_seed".into()),
        ("open copy group in inst.groups", |s| s.groups[1].open = Some(GroupOpen::default())),
        ("self-pair (g, g)", |s| {
            let g = s.groups[0].id.clone();
            s.patterns[1].instances[0].groups[0] = (g.clone(), g);
        }),
        ("cycle g0 -> g1 -> g0", |s| {
            let (g0, g1) = (s.groups[0].id.clone(), s.groups[1].id.clone());
            s.patterns[1].groups.push(g1.clone());
            if let SketchPatternKind::Rectangular { count, .. } = &mut s.patterns[1].kind {
                *count = 2;
            }
            s.patterns[1].instances.truncate(1);
            s.patterns[1].instances[0].groups.push((g1, g0));
        }),
        ("same copy group in two instances", |s| {
            let g1 = s.groups[1].id.clone();
            s.patterns[1].instances[1].groups[0].1 = g1;
        }),
        ("same copy group in two patterns", |s| {
            let mut dup = s.patterns[1].clone();
            dup.id = "pat_dup".into();
            s.patterns.push(dup);
        }),
        ("cleared instance.groups with declared pat.groups", |s| {
            s.patterns[1].instances[0].groups.clear();
        }),
        ("undeclared seed group in instance.groups", |s| {
            let g2 = s.groups[2].id.clone();
            s.patterns[1].instances[0].groups[0].0 = g2;
        }),
    ];
    for &(label, corrupt) in pattern_cases {
        let mut broken = back.clone();
        corrupt(&mut broken);
        let Err(err) = broken.validate_patterns() else {
            panic!("validate_patterns must refuse: {label}");
        };
        if label.starts_with("cycle") {
            assert!(err.to_string().contains("cyclic"), "expected cyclic error, got: {err}");
        }
    }

    // `follow_pattern_seeds` places each pattern's copied group members before downstream
    // patterns read them (e.g. a later circular pattern centered on a copied group member point).
    let mut seq = Sketch::new();
    let p0 = seq.add_point(v(0.0, 0.0), None).unwrap();
    let p1 = seq.add_point(v(10.0, 0.0), None).unwrap();
    let l1 = seq.add_line_pts(p0, p1, Some("s1")).unwrap();
    let l1_id = seq.curves[l1].id.clone();
    let g_made = seq.make_group(std::slice::from_ref(&l1_id), GroupScale::Fixed, None, None).unwrap();
    let g_id = g_made.group.clone();
    let rect_kind = SketchPatternKind::Rectangular {
        dir: Vec2::X,
        dir2: None,
        direction: None,
        direction2: None,
        count: 2,
        spacing: 20.0,
        count2: 1,
        spacing2: 20.0,
        alignment: PatternAlignment::Right,
        alignment2: PatternAlignment::Right,
        reversed: false,
        reversed2: false,
        row: Box::default(),
        row2: Box::default(),
    };
    seq.patterns.push(SketchPattern {
        id: "pat_g".into(),
        entities: vec![l1_id],
        kind: rect_kind.clone(),
        instances: Vec::new(),
        expressions: std::collections::BTreeMap::new(),
        count_expression: None,
        groups: vec![g_id.clone()],
    });
    seq.update_pattern(0, rect_kind).unwrap();
    let copy_group_id = seq.patterns[0].instances[0].groups[0].1.clone();
    let copy_curve_id = seq.groups.iter().find(|b| b.id == copy_group_id).unwrap().curves[0].clone();
    let copy_end_idx = seq.curves[seq.curve_index(&copy_curve_id).unwrap()].kind.ends().unwrap().1;
    let copy_end_id = seq.points[copy_end_idx].id.clone();
    assert!((seq.points[copy_end_idx].pos.x - 30.0).abs() < 1e-6);
    let sat_pt = seq.add_point(v(50.0, 0.0), Some("sat")).unwrap();
    let sat_id = seq.points[sat_pt].id.clone();
    let circ_kind = SketchPatternKind::Circular { center: copy_end_id, count: 2, angle: 180.0, alignment: PatternAlignment::Right, reversed: false };
    seq.patterns.push(SketchPattern {
        id: "pat_c".into(),
        entities: vec![sat_id],
        kind: circ_kind.clone(),
        instances: Vec::new(),
        expressions: std::collections::BTreeMap::new(),
        count_expression: None,
        groups: Vec::new(),
    });
    seq.update_pattern(1, circ_kind).unwrap();
    let sat_copy_id = seq.patterns[1].instances[0].points[0].1.clone();
    // Move seed group's axis by (+10, 0): copy member moves from (30, 0) to (40, 0), so rotating
    // (50, 0) by 180° around (40, 0) must land `sat_copy` at (30, 0) in a single follow pass.
    let axis_id = seq.groups.iter().find(|b| b.id == g_id).unwrap().axis.clone();
    let (ao, ax) = seq.curves[seq.curve_index(&axis_id).unwrap()].kind.ends().unwrap();
    seq.points[ao].pos += v(10.0, 0.0);
    seq.points[ax].pos += v(10.0, 0.0);
    seq.follow_pattern_seeds();
    let copy_end_pos = seq.points[copy_end_idx].pos;
    let sat_copy_pos = seq.points[seq.point_index(&sat_copy_id).unwrap()].pos;
    assert!((copy_end_pos.x - 40.0).abs() < 1e-6 && copy_end_pos.y.abs() < 1e-6, "copy member moved: {copy_end_pos:?}");
    assert!(
        (sat_copy_pos.x - 30.0).abs() < 1e-6 && sat_copy_pos.y.abs() < 1e-6,
        "downstream circular copy must read updated copy-group member center: {sat_copy_pos:?}"
    );
    // Reverse storage order (consumer `pat_c` before producer `pat_g` in `seq.patterns`):
    // moving the seed group by (+10, 0) again puts the copy member at (50, 0) and rotating
    // (50, 0) by 180° around (50, 0) must land `sat_copy` at (50, 0) in a single follow pass.
    seq.patterns.swap(0, 1);
    seq.points[ao].pos += v(10.0, 0.0);
    seq.points[ax].pos += v(10.0, 0.0);
    seq.follow_pattern_seeds();
    let copy_end_pos = seq.points[copy_end_idx].pos;
    let sat_copy_pos = seq.points[seq.point_index(&sat_copy_id).unwrap()].pos;
    assert!((copy_end_pos.x - 50.0).abs() < 1e-6 && copy_end_pos.y.abs() < 1e-6, "copy member moved: {copy_end_pos:?}");
    assert!(
        (sat_copy_pos.x - 50.0).abs() < 1e-6 && sat_copy_pos.y.abs() < 1e-6,
        "reverse-order consumer must still read updated copy-group member center: {sat_copy_pos:?}"
    );

    // Removing a carried pattern from a 2x-resized Free group via `edit_group` must capture
    // `was_rescaled` before `rescale_held` so it keeps the scaled spacing (20) and drops the
    // stale parameterized spacing constraint (10) instead of reverting the pattern to 10.
    let mut rs = Sketch::new();
    let a = rs.add_point(v(0.0, 0.0), None).unwrap();
    let b = rs.add_point(v(5.0, 0.0), None).unwrap();
    let l1 = rs.add_line_pts(a, b, Some("rl1")).unwrap();
    let l1_id = rs.curves[l1].id.clone();
    let pa = rs.add_point(v(0.0, 20.0), None).unwrap();
    let pb = rs.add_point(v(5.0, 20.0), None).unwrap();
    let plain = rs.add_line_pts(pa, pb, Some("rplain")).unwrap();
    let plain_id = rs.curves[plain].id.clone();
    let rk = SketchPatternKind::Rectangular {
        dir: Vec2::X,
        dir2: None,
        direction: None,
        direction2: None,
        count: 3,
        spacing: 10.0,
        count2: 1,
        spacing2: 10.0,
        alignment: PatternAlignment::Right,
        alignment2: PatternAlignment::Right,
        reversed: false,
        reversed2: false,
        row: Box::default(),
        row2: Box::default(),
    };
    rs.patterns.push(SketchPattern {
        id: "rpat".into(),
        entities: vec![l1_id.clone()],
        kind: rk.clone(),
        instances: Vec::new(),
        expressions: std::collections::BTreeMap::new(),
        count_expression: None,
        groups: Vec::new(),
    });
    rs.update_pattern(0, rk).unwrap();
    let sp_id = rs.add_constraint(ConstraintKind::PatternSpacing { pattern: "rpat".into(), second: false, value: 10.0 }, Some("sp".into())).unwrap();
    let gmade = rs.make_group(&[l1_id.clone(), plain_id], GroupScale::Free, None, None).unwrap();
    let rgid = gmade.group.clone();
    // Double the Free group's size and solve so `sync_group_sources` scales spacing 10 -> 20.
    let raxis = rs.groups[0].axis.clone();
    let (ro, rx) = rs.curves[rs.curve_index(&raxis).unwrap()].kind.ends().unwrap();
    let o_pos = rs.points[ro].pos;
    let x_pos = rs.points[rx].pos;
    rs.points[rx].pos = o_pos + (x_pos - o_pos) * 2.0;
    let rep = solve(&mut rs);
    assert_eq!(rep.status, SolveStatus::Solved, "{rep:?}");
    let (_, released) = rs.edit_group(&rgid, None, None, &[], std::slice::from_ref(&l1_id)).unwrap();
    assert!(released.dropped.contains(&sp_id), "scaled Free group drops incompatible parameterized spacing: {released:?}");
    assert!(rs.constraints.iter().all(|c| c.id != sp_id));
    let SketchPatternKind::Rectangular { spacing, .. } = rs.patterns[0].kind else {
        panic!("expected rectangular pattern");
    };
    assert!((spacing - 20.0).abs() < 1e-4, "released pattern must keep scaled spacing 20, not revert to 10: {spacing}");

    // On an unscaled group, if a deferred parameterized PatternSpacing update would exceed
    // `MAX_COORD` (3 slots * 6e8 -> slot 2 at 1.2e9 > 1e9), releasing must roll back atomically
    // so the pattern and its copies stay intact at spacing 10 while dropping the invalid spacing.
    let mut of = Sketch::new();
    let oa = of.add_point(v(0.0, 0.0), None).unwrap();
    let ob = of.add_point(v(5.0, 0.0), None).unwrap();
    let ol1 = of.add_line_pts(oa, ob, Some("ol1")).unwrap();
    let ol1_id = of.curves[ol1].id.clone();
    let ok = SketchPatternKind::Rectangular {
        dir: Vec2::X,
        dir2: None,
        direction: None,
        direction2: None,
        count: 3,
        spacing: 10.0,
        count2: 1,
        spacing2: 10.0,
        alignment: PatternAlignment::Right,
        alignment2: PatternAlignment::Right,
        reversed: false,
        reversed2: false,
        row: Box::default(),
        row2: Box::default(),
    };
    of.patterns.push(SketchPattern {
        id: "opat".into(),
        entities: vec![ol1_id.clone()],
        kind: ok.clone(),
        instances: Vec::new(),
        expressions: std::collections::BTreeMap::new(),
        count_expression: None,
        groups: Vec::new(),
    });
    of.update_pattern(0, ok).unwrap();
    let osp_id =
        of.add_constraint(ConstraintKind::PatternSpacing { pattern: "opat".into(), second: false, value: 10.0 }, Some("osp".into())).unwrap();
    let ogid = of.make_group(std::slice::from_ref(&ol1_id), GroupScale::Fixed, None, None).unwrap().group;
    let copy1_pt = of.patterns[0].instances[0].points[0].1.clone();
    let copy1_before = of.points[of.point_index(&copy1_pt).unwrap()].pos;
    if let Some(c) = of.constraints.iter_mut().find(|c| c.id == osp_id)
        && let ConstraintKind::PatternSpacing { value, .. } = &mut c.kind
    {
        *value = 600_000_000.0;
    }
    let (_, of_rel) = of.ungroup(&ogid).unwrap();
    assert!(of_rel.dropped.contains(&osp_id), "out-of-range deferred spacing must be dropped: {of_rel:?}");
    assert_eq!(of.patterns.len(), 1, "pattern must survive failed deferred spacing update");
    assert_eq!(of.points[of.point_index(&copy1_pt).unwrap()].pos, copy1_before, "copy must not be partially moved on failed update");
    of.validate_patterns().unwrap();
}

/// An outline that folds back on itself for a few micrometres (an imported SVG's coast, #22630):
/// two cubics cross a hair from the end they share, leaving a lobe 3.6 µm round and 6e-6 mm wide
/// on average. Neither the outline's region nor any region of its own keeps it: a face bounded
/// by it would have two coincident edges, which the kernel refuses, and extruded alone it is no
/// closed solid.
#[test]
fn an_outline_folding_back_for_micrometres_has_no_spur_and_no_lobe_region() {
    let mut sk = Sketch::new();
    let cubic = |sk: &mut Sketch, a: usize, ctrl: [Vec2; 3]| -> usize {
        let mut ids = vec![a];
        ids.extend(ctrl.iter().map(|p| sk.add_point(*p, None).unwrap()));
        let end = ids[3];
        sk.add_curve(CurveKind::Spline { pts: ids, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
        end
    };
    // The curves s193, s194 and s195 of the reporter's sketch, closed by two lines clear of them.
    let start = sk.add_point(v(-4.40374, -7.86433), None).unwrap();
    let a = cubic(&mut sk, start, [v(-4.52194, -7.73448), v(-3.75452, -7.79009), v(-3.69260, -7.70315)]);
    let b = cubic(&mut sk, a, [v(-3.72686, -7.75118), v(-3.68916, -7.45021), v(-3.67333, -7.49464)]);
    let c = cubic(&mut sk, b, [v(-3.78961, -7.16718), v(-4.31691, -7.50127), v(-4.44598, -7.18056)]);
    let far = sk.add_point(v(-5.5, -7.5), None).unwrap();
    sk.add_line_pts(c, far, None).unwrap();
    sk.add_line_pts(far, start, None).unwrap();
    let ps = find_profiles(&sk);
    assert_eq!(ps.len(), 1, "{:?}", ps.iter().map(|p| (p.area, p.centroid)).collect::<Vec<_>>());
    // The outline passes each of its corners once: no stretch out to the fold and back.
    let starts: Vec<Vec2> = ps[0].region.outer.segs.iter().map(Seg2::start).collect();
    for (i, p) in starts.iter().enumerate() {
        for q in starts.iter().skip(i + 1) {
            assert!(p.dist(*q) > 1e-6, "the outline comes back to {p:?}: {:?}", ps[0].region.outer.segs);
        }
    }
    assert!(ps[0].area > 0.5, "{}", ps[0].area);
}

/// A thin region drawn on its own that touches another outline at one point stays a region, from
/// outside the outline or from inside it (#22630): it touches at its own corner, the end of its
/// curves, where a fold of one outline back across itself (above) touches where two curves cross.
#[test]
fn a_thin_region_touching_an_outline_at_one_corner_stays_a_region() {
    let w = 1.5e-5;
    // Outside the square, at the square's corner.
    let mut sk = Sketch::new();
    rect(&mut sk, [v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)]);
    rect(&mut sk, [v(0.0, 0.0), v(0.0, -w), v(-1.0, -w), v(-1.0, 0.0)]);
    let ps = find_profiles(&sk);
    let mut areas: Vec<f64> = ps.iter().map(|p| p.area).collect();
    areas.sort_by(f64::total_cmp);
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!((areas[0] - w).abs() < 1e-10, "{areas:?}");
    assert!((areas[1] - 100.0).abs() < 1e-9, "{areas:?}");
    // Inside the square, its corner on the middle of the square's bottom side: a hole in the
    // square's region that touches its outline, and a region of its own.
    let d = w / 2.0_f64.sqrt();
    let mut sk = Sketch::new();
    rect(&mut sk, [v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)]);
    rect(&mut sk, [v(5.0, 0.0), v(6.0, 1.0), v(6.0 - d, 1.0 + d), v(5.0 - d, d)]);
    let ps = find_profiles(&sk);
    let mut areas: Vec<f64> = ps.iter().map(|p| p.area).collect();
    areas.sort_by(f64::total_cmp);
    let thin = 2.0_f64.sqrt() * w;
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!((areas[0] - thin).abs() < 1e-10, "{areas:?}");
    assert!((areas[1] - (100.0 - thin)).abs() < 1e-9, "{areas:?}");
}

/// #21119: the radius of an arc that lies on the chord of its ends is at a turning point: it
/// does not change, to first order, when the centre moves off the chord. A radius dimension on
/// such an arc drives the sketch all the same: it takes the centre's last freedom, and the
/// sketch is fully constrained.
#[test]
fn a_radius_dimension_on_an_exact_half_circle_drives_the_sketch() {
    use ConstraintKind::*;
    let mut sk = Sketch::new();
    let l = sk.add_line(v(0.0, 0.0), v(20.0, 0.0), None, None, None).unwrap();
    let CurveKind::Line { a, b } = sk.curves[l].kind else { panic!("the line") };
    let arc = sk.add_arc(v(10.0, 0.0), v(20.0, 0.0), v(0.0, 0.0), [None, None, None], None).unwrap();
    let CurveKind::Arc { c, a: start, b: end } = sk.curves[arc].kind else { panic!("the arc") };
    sk.add_constraint(Coincident { p: b, q: start }, None).unwrap();
    sk.add_constraint(Coincident { p: a, q: end }, None).unwrap();
    sk.add_constraint(Horizontal { l }, None).unwrap();
    sk.add_constraint(Length { l, value: 20.0 }, None).unwrap();
    // The half circle: the line's place and the centre's height are free.
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof, 3, "{rep:?}");
    // A radius dimension on it drives: the centre cannot keep another radius on its chord.
    sk.add_constraint(Radius { c: arc, value: 10.0 }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof, 2, "{rep:?}");
    assert!(rep.redundant.is_empty(), "{rep:?}");
    // The half circle did not move.
    assert_eq!(sk.points[c].pos, v(10.0, 0.0), "the centre left the chord");
    // Another radius moves the centre off the chord: the solver has a direction to move it in.
    if let Some(k) = sk.constraints.last_mut() {
        k.kind.set_value(12.0);
    }
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof, 2, "{rep:?}");
    let radius = sk.radius(arc).unwrap();
    assert!((radius - 12.0).abs() < 1e-7, "the radius did not take: {radius}");
    assert!(sk.points[c].pos.y.abs() > 1e-6, "the centre stayed on the chord: {:?}", sk.points[c].pos);
}

// Every editor spline representation must keep the loader's handle invariant, including
// deleting the third of six tangent lines from the reported layout (#24089).
#[test]
fn spline_variants_round_trip_after_deleting_guides_and_points() {
    for (control, periodic, with_handles) in [(false, false, false), (false, false, true), (false, true, true), (true, false, false)] {
        let mut sk = Sketch::new();
        let mut pts: Vec<_> = [v(0.0, 0.0), v(8.0, 6.0), v(17.0, 2.0), v(25.0, 10.0), v(20.0, 18.0), v(3.0, 15.0)]
            .into_iter()
            .map(|p| sk.add_point(p, None).unwrap())
            .collect();
        if periodic {
            pts.push(pts[0]);
        }
        let spline = sk.add_curve(CurveKind::Spline { pts, control, degree: 3, periodic, nurbs: None, handles: Vec::new() }, Some("s1")).unwrap();
        if with_handles {
            sk.add_spline_handles(spline).unwrap();
        } else if control {
            sk.add_spline_control_polygon(spline).unwrap();
        }
        let round_trip = |sk: &Sketch| {
            sk.validate_spline_handles().unwrap();
            let back: Sketch = serde_json::from_str(&serde_json::to_string(sk).unwrap()).unwrap();
            back.validate_spline_handles().unwrap();
            assert_eq!(back.curves.len(), sk.curves.len());
        };
        round_trip(&sk);
        if with_handles || control {
            let guides: Vec<_> = sk.curves.iter().enumerate().filter(|(_, c)| c.spline_guide_owner() == Some("s1")).map(|(i, _)| i).collect();
            let mut deleted = sk.clone();
            deleted.remove_curves(&[guides[2]]);
            round_trip(&deleted);
            let parent = &deleted.curves[deleted.curve_index("s1").unwrap()];
            assert!(matches!(&parent.kind, CurveKind::Spline { handles, .. } if handles.is_empty()));
            assert!(deleted.curves.iter().all(|c| c.spline_guide_owner().is_none()));
        }
        for handle in [false, true] {
            let CurveKind::Spline { pts, handles, .. } = &sk.curves[spline].kind else { panic!("spline") };
            let point = if handle {
                let Some(point) = handles.get(2) else { continue };
                *point
            } else {
                pts[2]
            };
            let mut deleted = sk.clone();
            deleted.remove_points(&[point]);
            round_trip(&deleted);
            assert!(deleted.curve_index("s1").is_none());
        }
    }
}

/// Curvature continuity (G2) between two cubic control point splines that share an end solves,
/// for a tightly and a gently curved pair, and for one that starts tangent already. The pair
/// turns through a fuselage outline 51 mm long; its second spline is free. The constraint asked
/// for the whole curvature difference, along the tangent too, where both curves' measured
/// curvatures differ by their finite step: the rows had no common zero, the solve stopped at
/// 2e-6 (8e-6 at a tenth of the size) and the edit was refused as over-constrained.
#[test]
fn curvature_continuity_between_two_control_splines_solves_at_any_size() {
    let user = [[0.0, 0.0], [13.5, -10.0], [42.5, -2.0], [51.0, 9.5], [58.5, 19.0], [61.0, 28.0], [61.0, 41.0]];
    let mut tangent = user;
    let l = 7.5f64.det_hypot(9.5) / 8.5f64.det_hypot(11.5);
    tangent[4] = [51.0 + 8.5 * l, 9.5 + 11.5 * l];
    for (what, scale, pts) in [("as drawn", 1.0, user), ("a tenth", 0.1, user), ("ten times", 10.0, user), ("tangent", 1.0, tangent)] {
        let mut sk = Sketch::new();
        let ids: Vec<usize> = pts.iter().map(|p| sk.add_point(v(p[0] * scale, p[1] * scale), None).unwrap()).collect();
        let spline =
            |pts: &[usize]| CurveKind::Spline { pts: pts.to_vec(), control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
        let a = sk.add_curve(spline(&ids[..4]), None).unwrap();
        let b = sk.add_curve(spline(&ids[3..]), None).unwrap();
        for i in &ids[..4] {
            sk.add_constraint(ConstraintKind::Fix { p: *i }, None).unwrap();
        }
        sk.add_constraint(ConstraintKind::Smooth { a, b }, None).unwrap();
        let rep = solve(&mut sk);
        assert_eq!(rep.status, SolveStatus::Solved, "{what}: {rep:?}");
        // Bezier ends: the tangent along the end legs; the signed curvature 2/3 of the next leg's
        // reach across the end leg over the end leg squared. The solve matches the curvatures as
        // measured with a finite step, a few parts in a million off these.
        let p = |i: usize| sk.points[ids[i]].pos;
        let (ta, tb) = ((p(3) - p(2)).normalized().unwrap(), (p(4) - p(3)).normalized().unwrap());
        assert!(ta.cross(tb).abs() < 1e-9 && ta.dot(tb) > 0.0, "{what}: not tangent, {ta:?} {tb:?}");
        let ka = 2.0 / 3.0 * ta.cross(p(1) - p(2)) / (p(3) - p(2)).len2();
        let kb = 2.0 / 3.0 * tb.cross(p(5) - p(4)) / (p(4) - p(3)).len2();
        assert!((ka - kb).abs() < 1e-5 * ka.abs().max(kb.abs()), "{what}: curvature {ka} vs {kb}");
        for (i, q) in pts.iter().enumerate().take(4) {
            assert!(p(i).dist(v(q[0] * scale, q[1] * scale)) < 1e-9, "{what}: the fixed spline moved");
        }
    }
}

/// Curvature continuity between two control point splines whose end legs at the joint have no
/// length: neither has a tangent there, so there is no direction to measure the curvature across,
/// and the constraint still asks for both components of the curvature difference. The second
/// spline is the first turned half a turn about the joint, so their curvatures point opposite ways.
#[test]
fn curvature_continuity_without_a_tangent_at_the_joint_still_compares_the_curvatures() {
    let mut sk = Sketch::new();
    let pts = [[-2.0, 1.0], [-1.0, 0.0], [0.0, 0.0], [0.0, 0.0], [0.0, 0.0], [1.0, 0.0], [2.0, -1.0]];
    let ids: Vec<usize> = pts.iter().map(|p| sk.add_point(v(p[0], p[1]), None).unwrap()).collect();
    let spline = |pts: &[usize]| CurveKind::Spline { pts: pts.to_vec(), control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
    let a = sk.add_curve(spline(&ids[..4]), None).unwrap();
    let b = sk.add_curve(spline(&ids[3..]), None).unwrap();
    let r = kind_residual(&sk, &ConstraintKind::Smooth { a, b });
    assert!(r > CONSISTENT, "opposite curvatures at a joint without a tangent read as continuous: {r}");
}

/// #43035: Curvature between a line and a cubic control point spline leaves the spline without
/// curvature at the joint: its third control point on the line.
#[test]
fn curvature_with_a_line_leaves_the_splines_third_control_point_on_the_line() {
    let mut sk = Sketch::new();
    let pts: Vec<usize> = [[0.0, 0.0], [10.0, 6.0], [22.0, 5.0], [30.0, -4.0]].iter().map(|p| sk.add_point(v(p[0], p[1]), None).unwrap()).collect();
    let spline = CurveKind::Spline { pts: pts.clone(), control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
    let b = sk.add_curve(spline, None).unwrap();
    let end = sk.add_point(v(-14.0, -9.0), None).unwrap();
    let a = sk.add_line_pts(pts[0], end, None).unwrap();
    sk.add_constraint(ConstraintKind::Smooth { a, b }, None).unwrap();
    solve(&mut sk);
    let at = |i: usize| sk.points[i].pos;
    let u = (at(end) - at(pts[0])).normalized().unwrap();
    let off = u.cross(at(pts[2]) - at(pts[0])).abs();
    assert!(off < 1e-8, "{off:e}");
}

#[test]
fn unchanged_sketch_clones_share_point_and_curve_storage() {
    let mut sketch = Sketch::new();
    sketch.add_line(Vec2::ZERO, Vec2::new(10.0, 0.0), None, None, None).unwrap();
    let mut copy = sketch.clone();
    // One unchanged sketch in history must retain one allocation per array,
    // independent of the number of document snapshots.
    assert_eq!(sketch.points.as_ptr(), copy.points.as_ptr());
    assert_eq!(sketch.curves.as_ptr(), copy.curves.as_ptr());
    copy.points[1].pos.x = 20.0;
    assert_ne!(sketch.points[1].pos.x, copy.points[1].pos.x);
    copy.curves[0].construction = true;
    assert!(!sketch.curves[0].construction);
    assert_eq!(serde_json::to_value(&sketch).unwrap(), serde_json::to_value(sketch.clone()).unwrap());
}

#[test]
fn a_dimension_keeps_its_tolerance_role_and_count_and_an_older_one_reads_with_none() {
    // RFC 0025: one tolerance record for sketch, model and drawing dimensions, saved as drawings
    // always saved it.
    let mut c = Constraint {
        id: "c1".into(),
        kind: ConstraintKind::Radius { c: 0, value: 5.0 },
        param: Some("d1".into()),
        driven: false,
        driven_param: None,
        text: None,
        tolerance: Some(DimensionTolerance::PlusMinus { plus: 0.05, minus: 0.05 }),
        role: DimensionRole::Normal,
        count: Some(4),
    };
    let json = serde_json::to_value(&c).unwrap();
    assert_eq!(json["tolerance"], serde_json::json!({"plus": 0.05, "minus": 0.05}));
    assert_eq!(json["count"], 4);
    assert!(json.get("role").is_none(), "a normal role is not written: {json}");
    assert_eq!(serde_json::from_value::<Constraint>(json).unwrap(), c);
    c.role = DimensionRole::Exact;
    c.tolerance = None;
    let json = serde_json::to_value(&c).unwrap();
    assert_eq!(json["role"], "exact");
    assert_eq!(serde_json::from_value::<Constraint>(json).unwrap(), c);
    // A constraint an older build saved has none of them.
    let old: Constraint = serde_json::from_value(serde_json::json!({"id": "c2", "type": "radius", "c": 0, "value": 5.0})).unwrap();
    assert_eq!((old.tolerance, old.role, old.count), (None, DimensionRole::Normal, None));
    // Limits and fits write the drawing's shapes.
    for (t, shape) in [
        (DimensionTolerance::Limits { upper: 20.1, lower: 19.9 }, serde_json::json!({"upper": 20.1, "lower": 19.9})),
        (DimensionTolerance::Fit { fit: "H7".into() }, serde_json::json!({"fit": "H7"})),
    ] {
        assert_eq!(serde_json::to_value(&t).unwrap(), shape);
        assert_eq!(serde_json::from_value::<DimensionTolerance>(shape).unwrap(), t);
    }
}

#[test]
fn a_tolerance_follows_the_dimension_rules_whatever_holds_it() {
    use crate::tolerance::check_annotation;
    let pm = |plus, minus| DimensionTolerance::PlusMinus { plus, minus };
    assert!(check_annotation(DimensionRole::Normal, Some(&pm(0.1, 0.1)), None, false).is_ok());
    assert!(check_annotation(DimensionRole::Normal, Some(&pm(0.1, -0.2)), None, false).unwrap_err().contains("greater than"));
    assert!(check_annotation(DimensionRole::Normal, Some(&pm(2e6, 0.0)), None, false).unwrap_err().contains("at most 1e6"));
    assert!(check_annotation(DimensionRole::Normal, Some(&pm(f64::NAN, 0.1)), None, false).is_err());
    assert!(check_annotation(DimensionRole::Exact, Some(&pm(0.1, 0.1)), None, false).unwrap_err().contains("no tolerance"));
    assert!(check_annotation(DimensionRole::Auxiliary, None, None, false).is_ok());
    let fit = DimensionTolerance::Fit { fit: "H7".into() };
    assert!(check_annotation(DimensionRole::Normal, Some(&fit), None, false).is_ok());
    assert!(check_annotation(DimensionRole::Normal, Some(&fit), None, true).unwrap_err().contains("angle"));
    assert!(check_annotation(DimensionRole::Normal, Some(&DimensionTolerance::Fit { fit: "Hq7".into() }), None, false).is_err());
    let limits = DimensionTolerance::Limits { upper: 19.9, lower: 20.1 };
    assert!(check_annotation(DimensionRole::Normal, Some(&limits), None, false).unwrap_err().contains("upper limit"));
    assert!(check_annotation(DimensionRole::Normal, None, Some(1), false).is_err());
    assert!(check_annotation(DimensionRole::Normal, None, Some(4), false).is_ok());
    // Each deviation is written with its own sign; both may lie above (or below) the nominal.
    let mm = |v: f64| v;
    assert_eq!(pm(0.05, 0.05).suffix(mm), " ±0.05");
    assert_eq!(pm(0.1, 0.05).suffix(mm), " +0.1/−0.05");
    assert_eq!(pm(0.1, -0.05).suffix(mm), " +0.1/+0.05");
    assert_eq!(pm(-0.05, 0.1).suffix(mm), " −0.05/−0.1");
    assert_eq!(pm(0.1, 0.0).suffix(mm), " +0.1/0");
    assert_eq!(pm(0.1, 0.00004).suffix(mm), " +0.1/0", "no sign where the rounded number is zero");
    let limits = |upper, lower| DimensionTolerance::Limits { upper, lower }.suffix(mm);
    assert_eq!(limits(20.1, 19.9), " (20.1/19.9)");
    assert_eq!(limits(0.1, -0.1), " (0.1/−0.1)", "a limit below zero has the same minus sign");
}

/// A value shown without its sign, or an angle less a half turn, keeps the range its tolerance
/// allows (#39134): -30° +1°/-2° allows 29° to 32° either way, 210° within 211° and 209° allows 29° to
/// 31° between the lines. What reads as it is saved keeps its tolerance to the bit.
#[test]
fn a_tolerance_allows_the_same_range_beside_a_value_shown_without_its_sign_or_half_turn() {
    let pm = |plus, minus| DimensionTolerance::PlusMinus { plus, minus };
    let limits = |upper, lower| DimensionTolerance::Limits { upper, lower };
    let fit = DimensionTolerance::Fit { fit: "H7".into() };
    for (saved, value, shown, reads) in [
        (pm(1.0, 2.0), 30.0, 30.0, pm(1.0, 2.0)),
        (limits(30.1, 29.7), 30.0, 30.0, limits(30.1, 29.7)),
        (pm(1.0, 2.0), -30.0, 30.0, pm(2.0, 1.0)),
        (limits(-29.0, -32.0), -30.0, 30.0, limits(32.0, 29.0)),
        (pm(1.0, 2.0), 210.0, 30.0, pm(1.0, 2.0)),
        (limits(211.0, 209.0), 210.0, 30.0, limits(31.0, 29.0)),
        (pm(1.0, 2.0), -210.0, 30.0, pm(2.0, 1.0)),
        (limits(-209.0, -212.0), -210.0, 30.0, limits(32.0, 29.0)),
        (fit.clone(), -20.0, 20.0, fit),
    ] {
        assert_eq!(saved.beside(value, shown), reads, "{saved:?} of {value} beside {shown}");
        assert!(reads.validate(false).is_ok());
    }
}

/// `Sketch::chain` follows each curve to the curves at its ends' roots (#28657).
mod chain_adjacency {
    use super::*;
    use crate::union_find::{find, union};

    /// The old `Sketch::chain`, kept as the reference: each curve reached is compared with every
    /// curve. `pairs` counts those comparisons.
    fn chain_old(sk: &Sketch, ci: usize, pairs: &mut usize) -> Vec<usize> {
        if ci >= sk.curves.len() {
            return Vec::new();
        }
        let mut root: Vec<usize> = (0..sk.points.len()).collect();
        for c in &sk.constraints {
            if let ConstraintKind::Coincident { p, q } = c.kind {
                union(&mut root, p, q);
            }
        }
        let ends: Vec<Vec<usize>> =
            sk.curves.iter().map(|c| c.kind.ends().map(|(a, b)| vec![find(&mut root, a), find(&mut root, b)]).unwrap_or_default()).collect();
        let ellipses: Vec<Vec<usize>> = (0..sk.curves.len())
            .filter_map(|e| {
                let (major, minor) = sk.ellipse_axis_lines(e)?;
                Some(std::iter::once(e).chain(major.map(|(l, _)| l)).chain(minor.map(|(l, ..)| l)).collect())
            })
            .collect();
        let mut seen = vec![false; sk.curves.len()];
        let (mut stack, mut out) = (vec![ci], Vec::new());
        while let Some(i) = stack.pop() {
            if seen.get(i).copied().unwrap_or(true) {
                continue;
            }
            seen[i] = true;
            out.push(i);
            let mine = ends[i].clone();
            for (j, e) in ends.iter().enumerate() {
                *pairs += 1;
                if !seen[j] && e.iter().any(|p| mine.contains(p)) {
                    stack.push(j);
                }
            }
            for group in ellipses.iter().filter(|g| g.contains(&i)) {
                stack.extend(group);
            }
        }
        let first = out[0];
        out.sort_unstable();
        out.retain(|x| *x != first);
        out.insert(0, first);
        out
    }

    fn curve(sk: &mut Sketch, kind: CurveKind) -> usize {
        let id = format!("t{}", sk.curves.len());
        sk.curves.push(Curve {
            id,
            kind,
            construction: false,
            reversed: false,
            link: None,
            centerline: false,
            fixed: false,
            infinite: false,
            spline_handle_of: None,
            spline_control_polygon_of: None,
            cut_from: None,
            chords: false,
        });
        sk.curves.len() - 1
    }

    fn constraint(sk: &mut Sketch, kind: ConstraintKind, driven: bool) {
        let id = format!("k{}", sk.constraints.len());
        sk.constraints.push(Constraint {
            id,
            kind,
            param: None,
            driven,
            driven_param: None,
            text: None,
            tolerance: None,
            role: DimensionRole::Normal,
            count: None,
        });
    }

    /// `n` curves over few points, so ends are often shared: every curve kind, ellipses with
    /// both, one or none of their axes, coincident constraints (some driven, some to a point out
    /// of range) and lines with an end out of range.
    fn random_sketch(rnd: &mut Lcg, n: usize) -> Sketch {
        let mut sk = Sketch::new();
        let np = n / 2 + 2;
        for _ in 0..np {
            sk.add_point(v(rnd.range(-50.0, 50.0), rnd.range(-50.0, 50.0)), None).unwrap();
        }
        let pick = |rnd: &mut Lcg, k: usize| ((rnd.next() * k as f64) as usize).min(k - 1);
        for _ in 0..n {
            let (a, b, c) = (pick(rnd, np), pick(rnd, np), pick(rnd, np));
            let spline = |periodic| CurveKind::Spline { pts: vec![a, c, b], control: true, degree: 2, periodic, nurbs: None, handles: Vec::new() };
            match pick(rnd, 9) {
                0 | 1 => curve(&mut sk, CurveKind::Line { a, b }),
                2 => curve(&mut sk, CurveKind::Arc { c, a, b }),
                3 => curve(&mut sk, CurveKind::Circle { c, r: 2.0 }),
                4 => curve(&mut sk, CurveKind::Conic { a, b, apex: c, rho: 0.5 }),
                5 => curve(&mut sk, spline(rnd.next() < 0.3)),
                6 => curve(&mut sk, CurveKind::Line { a: np + pick(rnd, 3), b }),
                _ => {
                    let e = curve(&mut sk, CurveKind::Ellipse { c, m: a, r: 3.0 });
                    if rnd.next() < 0.7 {
                        let major = curve(&mut sk, CurveKind::Line { a: b, b: a });
                        constraint(&mut sk, ConstraintKind::Midpoint { p: c, l: major }, rnd.next() < 0.1);
                    }
                    if rnd.next() < 0.7 {
                        let q = pick(rnd, np);
                        let minor = curve(&mut sk, CurveKind::Line { a: q, b: pick(rnd, np) });
                        constraint(&mut sk, ConstraintKind::Midpoint { p: c, l: minor }, false);
                        constraint(&mut sk, ConstraintKind::PointOnCurve { p: q, c: e }, rnd.next() < 0.1);
                    }
                    e
                }
            };
        }
        for _ in 0..n / 4 {
            let (p, q) = (pick(rnd, np + 3), pick(rnd, np + 3));
            constraint(&mut sk, ConstraintKind::Coincident { p, q }, rnd.next() < 0.2);
        }
        sk
    }

    #[test]
    fn chain_matches_the_old_scan() {
        let mut rnd = Lcg(28657);
        for round in 0..60 {
            let sk = random_sketch(&mut rnd, 2 + round % 30);
            for ci in 0..=sk.curves.len() {
                assert_eq!(sk.chain(ci), chain_old(&sk, ci, &mut 0), "round {round}, curve {ci}");
            }
        }
        // An empty sketch, and a curve past the end.
        assert!(Sketch::new().chain(0).is_empty());
        assert!(random_sketch(&mut rnd, 5).chain(usize::MAX).is_empty());
    }

    #[test]
    fn a_long_outline_looks_at_its_neighbours_only() {
        // A closed outline of 2000 lines, an ellipse with its axes on it and a circle apart.
        let n = 2000;
        let mut sk = Sketch::new();
        for k in 0..n {
            let t = k as f64 / n as f64 * std::f64::consts::TAU;
            sk.add_point(v(100.0 * t.det_cos(), 100.0 * t.det_sin()), None).unwrap();
        }
        for k in 0..n {
            sk.add_line_pts(k, (k + 1) % n, None).unwrap();
        }
        let c = sk.add_point(v(0.0, 0.0), None).unwrap();
        let e = curve(&mut sk, CurveKind::Ellipse { c, m: 0, r: 50.0 });
        let major = sk.add_line_pts(n / 2, 0, None).unwrap();
        constraint(&mut sk, ConstraintKind::Midpoint { p: c, l: major }, false);
        sk.add_circle(v(300.0, 0.0), 5.0, None, None).unwrap();
        let mut pairs = 0;
        let old = chain_old(&sk, 1, &mut pairs);
        CHAIN_CANDIDATES.with(|k| k.set(0));
        assert_eq!(sk.chain(1), old);
        let candidates = CHAIN_CANDIDATES.with(std::cell::Cell::get);
        assert_eq!(old.len(), n + 2, "the outline, the ellipse and its axis");
        assert!(old.contains(&e));
        assert!(candidates * 200 < pairs, "{candidates} neighbours looked at, the old scan compared {pairs} pairs");
    }
}

/// #28843: an infinite construction line has no ends, so where its two defining points sit along
/// it is no freedom of the drawing. A vertical infinite line through the origin is fully defined:
/// none shown (`dof` still counts the two slides, so a constraint that ties a point removes a
/// freedom), and the line counts as determined though its points may slide. On its own it shows
/// the two freedoms of a line in the plane, its angle and offset, and vertical leaves its offset,
/// which leaves the line undetermined. A segment keeps its four. A point whose slide a row reads
/// (a distance to a free point) keeps that freedom; the line's other point's slide is none.
#[test]
fn an_infinite_lines_points_sliding_along_it_are_no_freedom() {
    let infinite = |sk: &mut Sketch, a: Vec2, b: Vec2| {
        let p = sk.add_point(a, None).unwrap();
        let q = sk.add_point(b, None).unwrap();
        let l = sk.add_line_pts(p, q, None).unwrap();
        sk.curves[l].infinite = true;
        sk.curves[l].construction = true;
        (p, q, l)
    };
    // The report's sketch: vertical, through the origin.
    let mut sk = Sketch::new();
    let (p, q, l) = infinite(&mut sk, v(0.0, 20.65), v(0.0, -20.0));
    sk.add_constraint(ConstraintKind::Vertical { l }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: 0, c: l }, None).unwrap();
    let rep = crate::solve(&mut sk);
    assert!(rep.ok() && (rep.shown_dof(), rep.dof, rep.sliding) == (0, 2, 2), "{rep:?}");
    assert!(rep.curve_determined[l] && !rep.point_determined[p] && !rep.point_determined[q], "{rep:?}");
    // Free, then vertical only.
    let mut sk = Sketch::new();
    let (_, _, l) = infinite(&mut sk, v(3.0, -10.0), v(4.0, 10.0));
    assert_eq!(crate::solve(&mut sk).shown_dof(), 2);
    sk.add_constraint(ConstraintKind::Vertical { l }, None).unwrap();
    let rep = crate::solve(&mut sk);
    assert_eq!((rep.shown_dof(), rep.dof), (1, 3), "{rep:?}");
    assert!(!rep.curve_determined[l], "the offset is free: {rep:?}");
    // A segment.
    let mut sk = Sketch::new();
    let a = sk.add_point(v(3.0, -10.0), None).unwrap();
    let b = sk.add_point(v(4.0, 10.0), None).unwrap();
    sk.add_line_pts(a, b, None).unwrap();
    assert_eq!(crate::solve(&mut sk).shown_dof(), 4);
    // A slanted line through the origin at a fixed angle: determined, its points sliding.
    let mut sk = Sketch::new();
    let (_, _, l) = infinite(&mut sk, v(-3.0, -5.196), v(3.0, 5.196));
    sk.add_constraint(ConstraintKind::LineAngle { l, value: 60f64.to_radians() }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: 0, c: l }, None).unwrap();
    let rep = crate::solve(&mut sk);
    assert!(rep.ok() && rep.shown_dof() == 0 && rep.curve_determined[l], "{rep:?}");
    // A point a row reads: the distance from it to a free point keeps its slide (with the free
    // point's two freedoms less the one distance); the line's other point's slide is none.
    let mut sk = Sketch::new();
    let (p, _, l) = infinite(&mut sk, v(0.0, 5.0), v(0.0, -5.0));
    sk.add_constraint(ConstraintKind::Vertical { l }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: 0, c: l }, None).unwrap();
    let free = sk.add_point(v(7.0, 9.0), None).unwrap();
    sk.add_constraint(ConstraintKind::Distance { p, q: free, value: 10.0 }, None).unwrap();
    let rep = crate::solve(&mut sk);
    assert_eq!((rep.shown_dof(), rep.sliding), (2, 1), "p's slide and the free point on its circle: {rep:?}");
}

/// #28843: a slanted infinite line fixed by its angle and its distance from the origin shows no
/// freedom and counts as determined, whatever the angle, the distance and where its two points
/// sit along it: the rows' central differences are not exactly zero along a slanted slide, so
/// the slide is judged to the rank analysis' own tolerance.
#[test]
fn a_slanted_infinite_line_fixed_by_angle_and_offset_shows_no_freedom_wherever_its_points_sit() {
    for degrees in [7.0_f64, 23.0, 45.0, 60.0, 89.5, 133.0] {
        for offset in [0.5, 20.0, 200.0] {
            for spread in [0.7, 3.0, 40.0] {
                let d = v(degrees.to_radians().det_cos(), degrees.to_radians().det_sin());
                let foot = v(-d.y, d.x) * offset;
                let mut sk = Sketch::new();
                let a = sk.add_point(foot + d * spread, None).unwrap();
                let b = sk.add_point(foot - d * (2.3 * spread), None).unwrap();
                let l = sk.add_line_pts(a, b, None).unwrap();
                sk.curves[l].infinite = true;
                sk.curves[l].construction = true;
                sk.add_constraint(ConstraintKind::LineAngle { l, value: degrees.to_radians() }, None).unwrap();
                sk.add_constraint(ConstraintKind::PointLineDistance { p: 0, l, value: offset }, None).unwrap();
                let rep = crate::solve(&mut sk);
                let at = format!("{degrees} deg, offset {offset}, spread {spread}");
                assert!(rep.ok() && rep.shown_dof() == 0 && rep.curve_determined[l], "{at}: {rep:?}");
            }
        }
    }
}

/// #28954: the freedoms without those of construction geometry. A 20 x 10 rectangle on the origin
/// is placed; a construction line from its corner with a loose end has two freedoms, a loose
/// construction circle three, and neither moves the drawing. A rectangle that slides, or that a
/// loose construction line carries, still shows that freedom.
#[test]
fn freedoms_that_move_construction_geometry_only_can_be_left_out() {
    use crate::drawing_dof;
    let rectangle = |tied: bool| {
        let mut sk = Sketch::new();
        let at = [v(0.0, 0.0), v(20.0, 0.0), v(20.0, 10.0), v(0.0, 10.0)];
        let p: Vec<usize> = at.iter().map(|q| sk.add_point(*q, None).unwrap()).collect();
        let l: Vec<usize> = (0..4).map(|i| sk.add_line_pts(p[i], p[(i + 1) % 4], None).unwrap()).collect();
        for (i, l) in l.iter().enumerate() {
            let k = if i % 2 == 0 { ConstraintKind::Horizontal { l: *l } } else { ConstraintKind::Vertical { l: *l } };
            sk.add_constraint(k, None).unwrap();
        }
        sk.add_constraint(ConstraintKind::Distance { p: p[0], q: p[1], value: 20.0 }, None).unwrap();
        sk.add_constraint(ConstraintKind::Distance { p: p[1], q: p[2], value: 10.0 }, None).unwrap();
        if tied {
            sk.add_constraint(ConstraintKind::Coincident { p: p[0], q: 0 }, None).unwrap();
        }
        (sk, p, l)
    };
    let counts = |sk: &mut Sketch| {
        let rep = crate::solve(sk);
        assert!(rep.ok(), "{rep:?}");
        (rep.shown_dof(), drawing_dof(sk, &rep))
    };
    let (mut sk, p, _) = rectangle(true);
    assert_eq!(counts(&mut sk), (0, 0));
    let end = sk.add_point(v(31.0, 22.0), None).unwrap();
    let aid = sk.add_line_pts(p[2], end, None).unwrap();
    assert_eq!(counts(&mut sk), (2, 2), "a line of the drawing counts");
    sk.curves[aid].construction = true;
    assert_eq!(counts(&mut sk), (2, 0));
    let circle = sk.add_circle(v(40.0, 5.0), 3.0, None, None).unwrap();
    assert_eq!(counts(&mut sk), (5, 3));
    sk.curves[circle].construction = true;
    assert_eq!(counts(&mut sk), (5, 0));
    let parts = sk.construction_parts();
    assert!(parts.point(end) && !parts.point(p[2]) && !parts.point(0) && parts.curve(aid) && !parts.curve(0), "{parts:?}");

    // The rectangle itself slides: its two freedoms stay, the loose end's go.
    let (mut sk, p, _) = rectangle(false);
    let end = sk.add_point(v(31.0, 22.0), None).unwrap();
    let aid = sk.add_line_pts(p[2], end, None).unwrap();
    sk.curves[aid].construction = true;
    assert_eq!(counts(&mut sk), (4, 2));

    // Carried by a construction line from the origin that may turn: that one freedom moves the
    // drawing, so it counts.
    let (mut sk, p, _) = rectangle(false);
    let aid = sk.add_line_pts(0, p[2], None).unwrap();
    sk.curves[aid].construction = true;
    let long = 500f64.sqrt();
    sk.add_constraint(ConstraintKind::Distance { p: 0, q: p[2], value: long }, None).unwrap();
    assert_eq!(counts(&mut sk), (1, 1));

    // A point on its own can place a hole: it counts.
    let mut sk = Sketch::new();
    sk.add_point(v(3.0, 4.0), None).unwrap();
    assert_eq!(counts(&mut sk), (2, 2));

    // An infinite line's slides were never shown, and its angle and offset are its own.
    let (mut sk, _, _) = rectangle(true);
    let a = sk.add_point(v(-3.0, 1.0), None).unwrap();
    let b = sk.add_point(v(-5.0, 9.0), None).unwrap();
    let l = sk.add_line_pts(a, b, None).unwrap();
    (sk.curves[l].infinite, sk.curves[l].construction) = (true, true);
    assert_eq!(counts(&mut sk), (2, 0));
}

/// #28843: freedoms that are not a slide stay. Two free infinite lines kept parallel have an
/// angle and two offsets (3), and a free point at a distance from an infinite line's point ties
/// that point, which then keeps its slide: the line's two freedoms, the point's slide and the
/// free point's one (4).
#[test]
fn freedoms_that_are_not_a_slide_along_an_infinite_line_stay() {
    let infinite = |sk: &mut Sketch, a: Vec2, b: Vec2| {
        let p = sk.add_point(a, None).unwrap();
        let q = sk.add_point(b, None).unwrap();
        let l = sk.add_line_pts(p, q, None).unwrap();
        sk.curves[l].infinite = true;
        sk.curves[l].construction = true;
        (p, l)
    };
    let mut sk = Sketch::new();
    let (_, l) = infinite(&mut sk, v(1.0, 2.0), v(9.0, 7.0));
    let (_, m) = infinite(&mut sk, v(-3.0, 8.0), v(5.0, 13.0));
    sk.add_constraint(ConstraintKind::Parallel { a: l, b: m }, None).unwrap();
    assert_eq!(crate::solve(&mut sk).shown_dof(), 3);
    let mut sk = Sketch::new();
    let (p, _) = infinite(&mut sk, v(1.0, 2.0), v(9.0, 7.0));
    let x = sk.add_point(v(4.0, 12.0), None).unwrap();
    sk.add_constraint(ConstraintKind::Distance { p, q: x, value: 10.0 }, None).unwrap();
    assert_eq!(crate::solve(&mut sk).shown_dof(), 4);
    // The same with the free point square across the line from the tied point: the distance
    // reads the point's slide only to second order there, and it still keeps it.
    let mut sk = Sketch::new();
    let d = v(0.8, 0.6);
    let (p, _) = infinite(&mut sk, v(1.0, 2.0), v(1.0, 2.0) + d * 10.0);
    let x = sk.add_point(v(1.0, 2.0) + v(-d.y, d.x) * 10.0, None).unwrap();
    sk.add_constraint(ConstraintKind::Distance { p, q: x, value: 10.0 }, None).unwrap();
    assert_eq!(crate::solve(&mut sk).shown_dof(), 4);
    // The same with the tied point fixed and far off, square across: the distance reads the
    // slide to second order so weakly that a pose a short way off barely sees it. Only the
    // other point's slide is no freedom.
    for far in [100.0, 1000.0] {
        let mut sk = Sketch::new();
        let (p, _) = infinite(&mut sk, v(0.0, 0.0), v(10.0, 0.0));
        let r = sk.add_point(v(0.0, far), None).unwrap();
        sk.add_constraint(ConstraintKind::Fix { p: r }, None).unwrap();
        sk.add_constraint(ConstraintKind::Distance { p, q: r, value: far }, None).unwrap();
        let rep = crate::solve(&mut sk);
        assert!(rep.ok() && (rep.dof, rep.sliding, rep.shown_dof()) == (3, 1, 2), "{far}: {rep:?}");
    }
    // A line through the origin still free to turn about it, with a point on it held at a height:
    // its turn is its one freedom (the point slides along the line as it turns).
    let mut sk = Sketch::new();
    let (_, l) = infinite(&mut sk, v(-4.0, -3.0), v(8.0, 6.0));
    sk.add_constraint(ConstraintKind::PointOnCurve { p: 0, c: l }, None).unwrap();
    let x = sk.add_point(v(20.0 / 3.0, 5.0), None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: x, c: l }, None).unwrap();
    sk.add_constraint(ConstraintKind::DistanceY { p: 0, q: x, value: 5.0 }, None).unwrap();
    assert_eq!(crate::solve(&mut sk).shown_dof(), 1);
}

/// Adding many constraints searched every constraint (is it already said?) and every id for each
/// one (#28858). A batch gives the same results one at a time does: the same checks and errors,
/// the same ids in the same order, the first same constraint returned, the same refusal at the
/// limit, with no search of the sketch for a constraint a table answers.
#[test]
fn a_batch_adds_constraints_as_one_at_a_time_does() {
    use ConstraintKind::*;
    let mut base = Sketch::new();
    let lines = rect(&mut base, [v(0.0, 0.0), v(4.0, 0.0), v(4.0, 3.0), v(0.0, 3.0)]);
    base.add_arc(v(10.0, 0.0), v(12.0, 0.0), v(10.0, 2.0), [None; 3], None).unwrap();
    // An id the `k` counter comes to next is taken, so the next constraint skips it.
    base.add_point(v(7.0, 7.0), Some("k3")).unwrap();
    base.add_constraint(Fix { p: 1 }, None).unwrap();
    base.add_constraint(Horizontal { l: lines[0] }, None).unwrap();
    let (np, nc) = (base.points.len(), base.curves.len());
    // Indices up to one past the last, which is refused.
    let mut rng = Lcg(28858);
    let mut pick = |n: usize| (rng.next() * (n + 1) as f64) as usize;
    let world = vec![Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 1.0)];
    let kinds: Vec<ConstraintKind> = (0..3000)
        .map(|_| {
            let (p, q, a, b, l) = (pick(np), pick(np), pick(nc), pick(nc), pick(nc));
            match pick(8) {
                0 => Fix { p },
                1 => Coincident { p, q },
                2 => Horizontal { l },
                3 => Vertical { l },
                4 => Parallel { a, b },
                5 => Symmetric { p, q, l },
                6 => Distance { p, q, value: 1.0 },
                7 => Pierce { p, sketch: 7, curve: format!("l{a}"), plane: Plane::XY, world: world.clone() },
                _ => Equal { a, b },
            }
        })
        .collect();
    let mut one_by_one = base.clone();
    let mut batched = base.clone();
    let want: Vec<_> = kinds.iter().map(|k| one_by_one.add_constraint(k.clone(), None)).collect();
    let mut batch = batched.batch();
    let got: Vec<_> = kinds.iter().map(|k| batch.add_constraint(k.clone(), None)).collect();
    assert_eq!(got, want);
    assert!(want.iter().any(Result::is_err) && want.iter().filter(|r| r.as_deref() == Ok("k1")).count() > 1, "refusals and repeats");
    assert_eq!(batched, one_by_one, "the same constraints, ids and order");
    assert_eq!(batched.fresh("k").unwrap(), one_by_one.fresh("k").unwrap(), "the counters carry on alike");

    // At the limit, what the sketch already says is still returned and anything new refused.
    for sk in [&mut one_by_one, &mut batched] {
        let mut extra = sk.constraints[0].clone();
        extra.kind = Distance { p: 0, q: 1, value: 2.0 };
        sk.constraints.resize(limits::max_constraints(), extra);
    }
    let at_limit = [Fix { p: 1 }, Length { l: lines[1], value: 3.0 }];
    let want: Vec<_> = at_limit.iter().map(|k| one_by_one.add_constraint(k.clone(), None)).collect();
    let mut batch = batched.batch();
    let got: Vec<_> = at_limit.iter().map(|k| batch.add_constraint(k.clone(), None)).collect();
    assert_eq!(got, want);
    assert_eq!(want, [Ok("k1".to_string()), Err(SketchError::TooLarge)]);

    // A Fix on each of many points: no search of every constraint or id for any of them.
    let mut one_by_one = Sketch::new();
    for i in 0..2000 {
        one_by_one.add_point(v(f64::from(i), 0.0), None).unwrap();
    }
    let mut batched = one_by_one.clone();
    let counts = |f: &mut dyn FnMut()| {
        CONSTRAINT_SCANS.with(|c| c.set(0));
        ID_SCANS.with(|c| c.set(0));
        f();
        (CONSTRAINT_SCANS.with(std::cell::Cell::get), ID_SCANS.with(std::cell::Cell::get))
    };
    let before = counts(&mut || {
        for p in 0..2000 {
            one_by_one.add_constraint(Fix { p }, None).unwrap();
        }
    });
    let mut batch = batched.batch();
    let after = counts(&mut || {
        for p in 0..2000 {
            batch.add_constraint(Fix { p }, None).unwrap();
        }
    });
    assert_eq!((before, after), ((2000, 2000), (0, 0)), "searches of every constraint and of every id");
    assert_eq!(batched, one_by_one);
}

/// A component too large for a pose a short way off (over 400 unknowns): a slide some row reads
/// stays a freedom there. The line's point `p` has a distance to each of 201 free points straight
/// above it, which read its slide only to second order; only `q`'s slide, which nothing reads, is
/// left out.
#[test]
fn a_read_slide_stays_a_freedom_in_a_component_too_large_to_step() {
    let mut sk = Sketch::new();
    let p = sk.add_point(v(0.0, 0.0), None).unwrap();
    let q = sk.add_point(v(10.0, 0.0), None).unwrap();
    let l = sk.add_line_pts(p, q, None).unwrap();
    sk.curves[l].infinite = true;
    sk.curves[l].construction = true;
    for i in 1..=201 {
        let x = sk.add_point(v(0.0, i as f64), None).unwrap();
        sk.add_constraint(ConstraintKind::Distance { p, q: x, value: i as f64 }, None).unwrap();
    }
    let rep = crate::solve(&mut sk);
    assert!(rep.ok() && (rep.dof, rep.sliding, rep.shown_dof()) == (205, 1, 204), "{rep:?}");
}

/// #28864: `sketch.line` added each segment with `Sketch::add_line`, which searched the whole
/// sketch for an id four to six times, so a long polyline took time in proportion to the square
/// of its length. A batch's `add_line` searches none and makes the same points, curves, ids and
/// refusals as the old code (kept here as the reference).
mod line_batch {
    use super::*;
    use std::cell::Cell;

    type Added = std::result::Result<usize, SketchError>;

    /// `Sketch::add_line` before #28864.
    fn add_line_before(sk: &mut Sketch, p0: Vec2, p1: Vec2, a: Option<usize>, b: Option<usize>, id: Option<&str>) -> Added {
        Sketch::check_pos(p0)?;
        Sketch::check_pos(p1)?;
        let id = sk.curve_id(id, "l", None)?;
        let own = |sk: &mut Sketch, role: &str, p: Vec2| {
            let own = format!("{id}.{role}");
            if sk.id_taken(&own) { sk.add_point(p, None) } else { sk.add_point(p, Some(&own)) }
        };
        let a = match a {
            Some(i) if i < sk.points.len() => i,
            _ => own(sk, "start", p0)?,
        };
        let b = match b {
            Some(i) if i < sk.points.len() && i != a => i,
            _ => own(sk, "end", p1)?,
        };
        sk.add_line_pts(a, b, Some(&id))
    }

    fn pick(rng: &mut Lcg, n: u32) -> u32 {
        (rng.next() * f64::from(n)) as u32
    }

    fn scans() -> usize {
        ID_SCANS.with(Cell::get)
    }

    /// Random calls on a sketch already holding ids a line would take: grid positions (so ends
    /// meet), now and then out of range; reused points in and out of range, or equal; ids free,
    /// taken, empty, or forcing an end point to a fallback `p` id.
    #[test]
    fn a_batch_adds_lines_as_the_old_code_did_without_searching_for_ids() {
        const IDS: [&str; 8] = ["l1", "l3", "p2", "p7", "l2.start", "l4.end", "x", ""];
        let mut base = Sketch::new();
        base.add_point(v(0.0, 0.0), Some("p2")).unwrap();
        base.add_point(v(1.0, 0.0), Some("l2.start")).unwrap();
        let (mut before, mut one_by_one, mut batched) = (base.clone(), base.clone(), base);
        let mut batch = batched.batch();
        let mut rng = Lcg(28864);
        let (mut scans_before, mut ok, mut refused) = (0, 0, 0);
        for _ in 0..600 {
            let pos = |rng: &mut Lcg| match pick(rng, 40) {
                0 => v(f64::NAN, 0.0),
                1 => v(0.0, 1e300),
                k => v(f64::from(k % 6), f64::from(k / 6)),
            };
            let (p0, p1) = (pos(&mut rng), pos(&mut rng));
            let n = u32::try_from(before.points.len()).unwrap() + 2;
            let end = |rng: &mut Lcg| (rng.next() < 0.5).then(|| pick(rng, n) as usize);
            let (a, b) = (end(&mut rng), end(&mut rng));
            let id = (rng.next() < 0.3).then(|| IDS[pick(&mut rng, 8) as usize]);
            let start = scans();
            let want = add_line_before(&mut before, p0, p1, a, b, id);
            scans_before += scans() - start;
            let start = scans();
            let got = batch.add_line(p0, p1, a, b, id);
            assert_eq!(scans(), start, "id searches of the whole sketch in a batch");
            assert_eq!(format!("{got:?}"), format!("{want:?}"), "{p0:?} {p1:?} {a:?} {b:?} {id:?}");
            assert_eq!(format!("{:?}", one_by_one.add_line(p0, p1, a, b, id)), format!("{want:?}"));
            if want.is_ok() { ok += 1 } else { refused += 1 }
        }
        assert!(ok > 300 && refused > 50, "{ok} added, {refused} refused");
        assert!(scans_before >= 2 * ok, "{scans_before} searches before for {ok} lines");
        assert_eq!(batch.sketch(), &before);
        assert_eq!(one_by_one, before);
        assert_eq!(batched.fresh("l").unwrap(), before.fresh("l").unwrap(), "the counters carry on alike");
    }

    /// The size limits refuse at the same call and step: a point past the limit after the line's
    /// first point was added, a curve past it before any point.
    #[test]
    fn a_batch_refuses_lines_past_the_limits_as_the_old_code_did() {
        let max = crate::limits::max_points();
        let mut full_points = Sketch::new();
        let mut batch = full_points.batch();
        while batch.sketch().points.len() < max - 3 {
            batch.add_point(v(0.0, 0.0), None).unwrap();
        }
        let mut full_curves = Sketch::new();
        let mut batch = full_curves.batch();
        let (a, b) = (batch.add_point(v(0.0, 0.0), None).unwrap(), batch.add_point(v(1.0, 0.0), None).unwrap());
        while batch.sketch().curves.len() < max - 1 {
            batch.add_curve(CurveKind::Line { a, b }, None).unwrap();
        }
        for base in [full_points, full_curves] {
            let (mut before, mut batched) = (base.clone(), base);
            let mut batch = batched.batch();
            let mut last = String::new();
            for k in 0..3 {
                let (p0, p1) = (v(5.0, f64::from(k)), v(6.0, f64::from(k)));
                last = format!("{:?}", add_line_before(&mut before, p0, p1, None, None, None));
                assert_eq!(format!("{:?}", batch.add_line(p0, p1, None, None, None)), last);
            }
            assert_eq!(last, "Err(TooLarge)");
            assert_eq!(batch.sketch(), &before);
        }
    }
}

/// A line from the origin held perpendicular to an exact horizontal line is exactly vertical,
/// however the profile tied to its far end was drawn. LM stops once every residual is below
/// its tolerance, and a perpendicular's residual has no length in it: it left the line
/// 1.6e-10 rad off vertical, so a revolve about it came out tilted (#30677). A Vertical line
/// in its place, and the profile drawn at its solved size, are the controls.
#[test]
fn a_line_perpendicular_to_an_exact_horizontal_one_is_exactly_vertical() {
    use ConstraintKind::*;
    // The far end of the axis line, solved from a square ring section drawn `off` from its
    // size, its axis held perpendicular to the horizontal line or vertical.
    let axis_end = |off: f64, perpendicular: bool| {
        let mut sk = Sketch::new();
        let base = sk.add_line(v(0.0, 0.0), v(20.0, 0.0), None, None, None).unwrap();
        let axis = sk.add_line(v(0.0, 0.0), v(0.0, -12.0), None, None, None).unwrap();
        let [b0, b1] = [sk.curves[base].kind.point_ids()[0], sk.curves[base].kind.point_ids()[1]];
        let [a0, a1] = [sk.curves[axis].kind.point_ids()[0], sk.curves[axis].kind.point_ids()[1]];
        let corners = [v(5.0 + off, -2.0 - off), v(15.0 - off, -2.0 - off), v(15.0 - off, -12.0 + off), v(5.0 + off, -12.0 + off)];
        let top = sk.add_line(corners[0], corners[1], None, None, None).unwrap();
        let right = sk.add_line(corners[1], corners[2], sk.curves[top].kind.point_ids().get(1).copied(), None, None).unwrap();
        let bottom = sk.add_line(corners[2], corners[3], sk.curves[right].kind.point_ids().get(1).copied(), None, None).unwrap();
        let left = sk
            .add_line(
                corners[3],
                corners[0],
                sk.curves[bottom].kind.point_ids().get(1).copied(),
                sk.curves[top].kind.point_ids().first().copied(),
                None,
            )
            .unwrap();
        let top_start = sk.curves[top].kind.point_ids()[0];
        let [bottom_start, bottom_end] = [sk.curves[bottom].kind.point_ids()[0], sk.curves[bottom].kind.point_ids()[1]];
        let held = if perpendicular { Perpendicular { a: axis, b: base } } else { Vertical { l: axis } };
        for kind in [
            Coincident { p: b0, q: 0 },
            Coincident { p: a0, q: 0 },
            Horizontal { l: base },
            Distance { p: b0, q: b1, value: 20.0 },
            held,
            Horizontal { l: top },
            Vertical { l: right },
            Horizontal { l: bottom },
            Vertical { l: left },
            PointLineDistance { p: top_start, l: axis, value: 5.0 },
            PointLineDistance { p: top_start, l: base, value: 2.0 },
            HorizontalPoints { p: bottom_end, q: a1 },
            Equal { a: top, b: right },
            PointLineDistance { p: bottom_start, l: base, value: 12.0 },
        ] {
            sk.add_constraint(kind, None).unwrap();
        }
        let rep = solve(&mut sk);
        assert!(rep.ok() && rep.dof == 0, "{rep:?}");
        sk.points[a1].pos
    };
    for (off, perpendicular) in [(0.5, true), (0.5, false), (0.0, true)] {
        let end = axis_end(off, perpendicular);
        // Solved to rounding: every residual below 64 units in the last place of the largest
        // coordinate (20), so the cosine is too and the 12 mm line's end is within 12 times that
        // of x = 0 (3.4e-12; LM stopping at its tolerance of 1e-9 left it 8.9e-11 off).
        let rounding = 12.0 * 20.0 * 64.0 * f64::EPSILON;
        assert!(end.x.abs() < rounding && (end.y + 12.0).abs() < rounding, "off {off}, perpendicular {perpendicular}: {end:?}");
    }
}

/// A closed polygon of 1000 sides (the most `crossing_loops` checks) crosses nowhere, and the
/// check finds that without a search of the curves by id: it holds every piece's index.
#[test]
fn crossing_loops_of_a_large_simple_polygon_search_for_no_curve() {
    let n = 1000;
    let mut sk = Sketch::new();
    let points: Vec<usize> = (0..n)
        .map(|i| {
            let t = std::f64::consts::TAU * i as f64 / n as f64;
            sk.add_point(Vec2::new(100.0 * t.det_cos(), 100.0 * t.det_sin()), None).unwrap()
        })
        .collect();
    for i in 0..n {
        sk.add_line_pts(points[i], points[(i + 1) % n], None).unwrap();
    }
    ID_SEARCHES.with(|c| c.set(0));
    assert_eq!(crossing_loops(&sk), Vec::new());
    assert_eq!(ID_SEARCHES.with(std::cell::Cell::get), 0, "id searches in the crossing check");
}

/// A closed outline of cubic splines, each from its first point to the next one's.
fn cubic_outline(sk: &mut Sketch, curves: &[[Vec2; 4]]) {
    for controls in curves {
        let pts = controls.iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
        sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
    }
}

/// The area inside a closed outline of cubic splines, by Green's theorem.
fn cubic_area(curves: &[[Vec2; 4]]) -> f64 {
    const WEIGHTS: [[f64; 4]; 4] = [[0.0, 6.0, 3.0, 1.0], [-6.0, 0.0, 3.0, 3.0], [-3.0, -3.0, 0.0, 6.0], [-1.0, -3.0, -6.0, 0.0]];
    curves.iter().map(|c| (0..4).flat_map(|i| (0..4).map(move |j| (i, j))).map(|(i, j)| WEIGHTS[i][j] * c[i].x * c[j].y).sum::<f64>() / 20.0).sum()
}

fn cubic_split(c: [Vec2; 4], t: f64) -> [[Vec2; 4]; 2] {
    let mid = |a: Vec2, b: Vec2| a + (b - a) * t;
    let (a, b, d) = (mid(c[0], c[1]), mid(c[1], c[2]), mid(c[2], c[3]));
    let (e, f) = (mid(a, b), mid(b, d));
    let m = mid(e, f);
    [[c[0], a, e, m], [m, f, d, c[3]]]
}

/// #38512: the report's outline, in the sketch twice with its long side split at two places and
/// its points rounded to four decimals, is one area and no crumbs. A pick saved with the names of
/// the second drawing's curves, or of both, finds it.
#[test]
fn an_outline_drawn_twice_a_hair_apart_is_one_area() {
    let drawing = |curves: [[(f64, f64); 4]; 4]| curves.map(|c| c.map(|(x, y)| v(x, y)));
    let first = drawing([
        [(11.2791, 0.0), (11.3213, 0.7989), (9.8347, 2.039), (7.7645, 3.2718)],
        [(7.7645, 3.2718), (3.8659, 5.5936), (-2.1021, 7.8896), (-3.8258, 7.1651)],
        [(-3.8258, 7.1651), (-6.4648, 6.0558), (-7.0724, -5.4615), (-4.5549, -6.6557)],
        [(-4.5549, -6.6557), (-2.0374, -7.8499), (11.1576, -2.3035), (11.2791, 0.0)],
    ]);
    let second = drawing([
        [(11.2791, 0.0), (11.3128, 0.6376), (10.3727, 1.5562), (8.9394, 2.5278)],
        [(8.9394, 2.5278), (5.1945, 5.0665), (-1.9173, 7.9673), (-3.8258, 7.1651)],
        [(-3.8258, 7.1651), (-6.4648, 6.0558), (-7.0724, -5.4615), (-4.5549, -6.6557)],
        [(-4.5549, -6.6557), (-2.0374, -7.8499), (11.1576, -2.3035), (11.2791, 0.0)],
    ]);
    let mut sk = Sketch::new();
    cubic_outline(&mut sk, &first);
    cubic_outline(&mut sk, &second);
    let ps = find_profiles(&sk);
    let areas: Vec<f64> = ps.iter().map(|p| p.area).collect();
    assert_eq!(ps.len(), 1, "{areas:?}");
    assert!((areas[0] - cubic_area(&first)).abs() < 1e-6, "{areas:?} for {}", cubic_area(&first));
    let name = |i: usize| sk.curves[i].id.clone();
    // Sides 3 and 4 are the same in both drawings, so the sketch names them after the first.
    let of_both: Vec<String> = [0, 4, 0, 4, 5, 1, 5, 2, 3].map(name).to_vec();
    assert_eq!(pick_drawn_twice(&ps, &of_both), Some(DrawnTwicePick::Profile(0)));
    assert_eq!(pick_drawn_twice(&ps, &[4, 5, 2, 3].map(name)), Some(DrawnTwicePick::Profile(0)));
    assert_eq!(pick_drawn_twice(&ps, &[1, 5].map(name)), Some(DrawnTwicePick::Crumb));
    assert_eq!(pick_drawn_twice(&ps, &[1].map(name)), None, "the first drawing's own curves");
    // A round hole that is in the sketch twice as well changes nothing about that (#42633).
    for _ in 0..2 {
        sk.add_circle(v(1.0, 0.0), 2.5, None, None).unwrap();
    }
    let hole = PI * 2.5 * 2.5;
    let areas = sorted_areas(&find_profiles(&sk));
    let near = |want: &[f64]| areas.len() == want.len() && areas.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    assert!(near(&[hole, hole, cubic_area(&first) - hole]), "{areas:?}");
}

/// Letters drawn twice a tenth of a micron apart: the `d` and the `h` have a side too short to run
/// along anything by itself, and each is one area with no crumbs, as drawn once. The `K` has
/// straight sides, which are cut exactly where they cross: its two drawings keep their crumbs.
#[test]
fn letters_with_a_short_side_drawn_twice_are_one_area_each() {
    for (text, at) in [("Owsd", v(0.0001, -4.7152524090479035e-05)), ("KDh", v(0.0001, -9.9171266631736e-05))] {
        let once = text_sketch(text, v(0.0, 0.0), 20.0);
        let mut twice = once.clone();
        let source = LinkSource::Text {
            text: text.into(),
            at,
            height: 20.0,
            angle: 0.0,
            font: None,
            color: None,
            style: Default::default(),
            exprs: Default::default(),
        };
        twice.add_link(LinkKind::Text, source, &text_geometry(text, at, 20.0, 0.0).unwrap()).unwrap();
        let (once, twice) = (sorted_areas(&find_profiles(&once)), sorted_areas(&find_profiles(&twice)));
        let (crumbs, areas): (Vec<f64>, Vec<f64>) = twice.iter().partition(|a| **a < 0.01);
        assert_eq!(areas.len(), once.len(), "{text}: {twice:?} for {once:?}");
        let mut straight = 0;
        for (a, b) in areas.iter().zip(&once) {
            // A tenth of a micron along the K's 80 mm of outline is less than 0.01 mm².
            straight += usize::from((a - b).abs() >= 1e-6);
            assert!((a - b).abs() < 0.01, "{text}: {twice:?} for {once:?}");
        }
        assert_eq!((straight, crumbs.is_empty()), if text == "KDh" { (1, false) } else { (0, true) }, "{text}: {twice:?} for {once:?}");
    }
}

/// Texts drawn twice 0.0001 mm apart, where the corners of the two drawings are as near each other
/// as ends that meet: every letter and every hole is an area, as drawn once. The ring of the `q`
/// was left out with its hole still there, and the `z`, with straight sides only, altogether.
#[test]
fn every_letter_drawn_twice_a_tenth_of_a_micron_apart_is_an_area() {
    let mut wrong = Vec::new();
    for text in ["q", "Z3f", "Sz", "z", "V", "L", "%", "SolidCraft", "1qOzI", "I4", "F", "IM", "adegop", "NKWX", "A4", "HTE", "&@R$"] {
        for (height, angle) in [(20.0, 0.0), (20.0, 30.0), (5.0, 0.0), (60.0, 30.0)] {
            let areas = |places: &[Vec2]| {
                let mut sk = Sketch::new();
                for at in places {
                    let source = LinkSource::Text {
                        text: text.into(),
                        at: *at,
                        height,
                        angle,
                        font: None,
                        color: None,
                        style: Default::default(),
                        exprs: Default::default(),
                    };
                    sk.add_link(LinkKind::Text, source, &text_geometry(text, *at, height, angle).unwrap()).unwrap();
                }
                sorted_areas(&find_profiles(&sk)).into_iter().filter(|a| *a > 0.02).collect::<Vec<f64>>()
            };
            let once = areas(&[v(0.0, 0.0)]);
            for at in [v(0.0001, 0.0), v(0.0, 0.0001), v(0.0001, 0.0001), v(-5.1822771587611484e-05, 8.552426757931487e-05)] {
                let twice = areas(&[v(0.0, 0.0), at]);
                // The width between the two drawings along no more than 60 times the height.
                let near = |(a, b): (&f64, &f64)| (a - b).abs() < 0.00015 * 60.0 * height;
                if twice.len() != once.len() || !twice.iter().zip(&once).all(near) {
                    wrong.push(format!("{text} {height} mm at {angle} deg, {at:?}: {twice:?} for {once:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// #38512: outlines of three to five splines drawn twice, up to 0.005 mm apart: rounded to three,
/// four or six decimals, or each point moved a little, with one side split at another place, the
/// other way round in every second one. Each is its own area, whole.
#[test]
fn outlines_drawn_twice_up_to_five_thousandths_apart_keep_their_area() {
    let mut numbers = Lcg(38512);
    let mut random = |lo: f64, hi: f64| numbers.range(lo, hi);
    let mut lost = Vec::new();
    for case in 0..210 {
        let n = 3 + case % 3;
        let size = random(5.0, 14.0);
        let corners: Vec<(Vec2, f64)> = (0..n)
            .map(|i| {
                let turn = (i as f64 + random(-0.2, 0.2)) * 2.0 * PI / n as f64;
                (Vec2::from_angle(turn) * (size * random(0.75, 1.25)), turn)
            })
            .collect();
        let whole: Vec<[Vec2; 4]> = (0..n)
            .map(|i| {
                let ((a, ta), (b, tb)) = (corners[i], corners[(i + 1) % n]);
                let reach = 0.36 * a.dist(b);
                [a, a + Vec2::from_angle(ta + PI / 2.0) * reach, b - Vec2::from_angle(tb + PI / 2.0) * reach, b]
            })
            .collect();
        let mut again = whole.clone();
        let split = cubic_split(whole[0], random(0.3, 0.7));
        again.splice(0..1, split);
        let (digits, moved) = [(3, 0.0), (4, 0.0), (6, 0.0), (0, 0.0002), (0, 0.001), (0, 0.002), (0, 0.0045)][case % 7];
        let mut place = |curves: &[[Vec2; 4]], moved: f64| -> Vec<[Vec2; 4]> {
            let mut placed: Vec<(Vec2, Vec2)> = Vec::new();
            let mut at = |p: Vec2| {
                if let Some((_, q)) = placed.iter().find(|(from, _)| *from == p) {
                    return *q;
                }
                let scale = 10_f64.det_powi(digits);
                let q = if digits > 0 {
                    v((p.x * scale).round() / scale, (p.y * scale).round() / scale)
                } else {
                    p + Vec2::from_angle(random(0.0, 2.0 * PI)) * random(0.0, moved)
                };
                placed.push((p, q));
                q
            };
            curves.iter().map(|c| c.map(&mut at)).collect()
        };
        let first = place(&whole, 0.0);
        let mut second = place(&again, moved);
        if case % 2 == 1 {
            second.reverse();
            second.iter_mut().for_each(|c| c.reverse());
        }
        let mut sk = Sketch::new();
        cubic_outline(&mut sk, &first);
        cubic_outline(&mut sk, &second);
        let areas: Vec<f64> = find_profiles(&sk).iter().map(|p| p.area).collect();
        let (want, largest) = (cubic_area(&first), areas.iter().copied().fold(0.0, f64::max));
        // Half the strip between the two, at most 0.0025 mm wide over a boundary of about 8 sizes.
        if (largest - want).abs() > 0.02 * size {
            lost.push(format!("{case}: {areas:?} for {want}"));
        }
    }
    assert!(lost.is_empty(), "{} lost:\n{}", lost.len(), lost.join("\n"));
}

/// #44824: a plate with a rounded corner, split in two by a line, whose corner arc is in the sketch
/// a second time: a shorter arc from the same start, `apart` off at its middle, that ends beside
/// the first. Some lines run past the outline, as in converted drawings. Both areas are found,
/// however far apart the two are and whichever comes first, also turned. The area with the arc was
/// lost, as the one beside it hid that anything was missing. Drawn once, the plate has the same two.
#[test]
fn an_area_beside_another_is_found_with_its_corner_arc_drawn_twice() {
    // Width, height, the line that splits the plate, corner radius, how far in the left side is,
    // and the second arc's sweep: the report's plate and another.
    let plates = [(60.0, 30.0, 20.0, 5.0, 4.0, 12.5_f64), (85.0, 42.0, 31.0, 8.0, 6.5, 14.0)];
    // By hand: the corner takes the area over the arc from the left side to where the arc starts.
    let corner = |r: f64, side: f64| {
        let w = r - side;
        r * w - (w * (r * r - w * w).sqrt() + r * r * (w / r).det_asin()) / 2.0
    };
    let mut lost = Vec::new();
    for (width, height, split, r, side, sweep) in plates {
        let want = [(split - side) * height - corner(r, side), (width - split) * height];
        let middle = v(r, height - r);
        let on = |angle: f64, off: f64| middle + Vec2::from_angle(angle.to_radians()) * r + v(0.0, off);
        let apart = [0.0, 1e-5, 5e-5, 1e-4, 2e-4, 5e-4, 1e-3, 2e-3, 3e-3, 4e-3, -1e-4, -1e-3, -3e-3];
        for (off, first, turn) in apart.into_iter().flat_map(|o| [true, false].into_iter().flat_map(move |f| [0.0, 0.4, 2.0].map(|t| (o, f, t)))) {
            for twice in [true, false] {
                let at = |p: Vec2| Vec2::from_angle(turn) * p.x + Vec2::from_angle(turn + FRAC_PI_2) * p.y;
                let mut sk = Sketch::new();
                let mut arcs = vec![[on(90.0, 0.0), on(135.0, 0.0), on(180.0, 0.0)]];
                if twice {
                    arcs.push([on(90.0, 0.0), on(90.0 + sweep / 2.0, off), on(90.0 + sweep, 0.0)]);
                }
                if !first {
                    arcs.reverse();
                }
                for [a, m, b] in arcs {
                    let (a, m, b) = (at(a), at(m), at(b));
                    let (p, q) = (m - a, b - a);
                    let across = 2.0 * (p.x * q.y - p.y * q.x);
                    let c = a + v(q.y * p.dot(p) - p.y * q.dot(q), p.x * q.dot(q) - q.x * p.dot(p)) * (1.0 / across);
                    let [c, a, b] = [c, a, b].map(|p| sk.add_point(p, None).unwrap());
                    sk.add_curve(CurveKind::Arc { c, a, b }, None).unwrap();
                }
                let lines = [
                    [v(width, height), v(r, height)],
                    [v(side, height + 2.0), v(side, 0.0)],
                    [v(side, 0.0), v(width, 0.0)],
                    [v(width, 0.0), v(width, height)],
                    [v(split, height + 2.0), v(split, -2.0)],
                ];
                for [a, b] in lines {
                    sk.add_line(at(a), at(b), None, None, None).unwrap();
                }
                let areas: Vec<f64> = sorted_areas(&find_profiles(&sk)).into_iter().filter(|a| *a > 1.0).collect();
                // The strip between two arcs 2 mm long is less than 0.01 mm².
                if areas.len() != 2 || areas.iter().zip(want).any(|(a, w)| (a - w).abs() > 0.01) {
                    lost.push(format!("{width} wide, {off} apart, twice {twice}, first {first}, turned {turn}: {areas:?} for {want:?}"));
                }
            }
        }
    }
    assert!(lost.is_empty(), "{} lost:\n{}", lost.len(), lost.join("\n"));
}

/// #42633: a plate with a small block on its top edge and a curved side beside it, the block's top
/// and the curved side drawn again `gap` lower. The line down the block's side ends at the second
/// drawing, so without that one it stops short of the first. The block, the plate and the area
/// under the second curve are areas of their own.
#[test]
fn areas_divided_by_a_line_that_ends_at_a_second_drawing_stay_apart() {
    // The block's top once more from each side: with one of the two the plate itself was lost at first.
    let cases = [0.000_06, 0.0005, 0.0011, 0.003]
        .into_iter()
        .flat_map(|gap| [(false, false), (true, false), (false, true), (true, true)].map(|again| (gap, again)));
    for (gap, (there, back)) in cases {
        let mut sk = Sketch::new();
        let line = |sk: &mut Sketch, a: (f64, f64), b: (f64, f64)| {
            sk.add_line(v(a.0, a.1), v(b.0, b.1), None, None, None).unwrap();
        };
        let curve = |sk: &mut Sketch, right: f64, down: f64| {
            let through = [
                (73.0, 15.0),
                (73.0, 20.0),
                (70.0, 28.0),
                (66.0, 29.0),
                (63.0, 29.6),
                (61.0, 28.0),
                (60.0, 26.0),
                (59.0, 24.0),
                (56.0, 22.99),
                (51.9994, 23.0),
            ];
            let pts = through.map(|(x, y)| sk.add_point(v(x - right, y - down), None).unwrap()).to_vec();
            let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0].to_vec();
            let nurbs = Some(crate::Nurbs { knots, weights: Vec::new() });
            sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs, handles: Vec::new() }, None).unwrap();
        };
        let (side, top) = (51.999385, 23.0 - gap);
        for (a, b) in [((40.0, 19.0), (5.0, 19.0)), ((5.0, 19.0), (5.0, 0.0)), ((5.0, 0.0), (73.0, 0.0)), ((40.0, 23.0), (40.0, 19.0))] {
            line(&mut sk, a, b);
        }
        // Ends of splines join only when much closer than ends of lines (0.00001 for 0.0001).
        let spline_top = gap < 1e-4;
        if spline_top {
            cubic_outline(&mut sk, &[[v(51.9994, 23.0), v(48.0, 23.0), v(44.0, 23.0), v(40.0, 23.0)]]);
        } else {
            line(&mut sk, (51.9994, 23.0), (40.0, 23.0));
        }
        curve(&mut sk, 0.0, 0.0);
        line(&mut sk, (73.0, 0.0), (73.0, 15.0));
        line(&mut sk, (side, top), (side, 20.003));
        line(&mut sk, (72.0, 15.0 - gap), (66.0, 20.003));
        line(&mut sk, (side, 20.003003), (66.0, 20.003003));
        line(&mut sk, (72.999985, 15.0 - gap), (72.0, 15.0 - gap));
        curve(&mut sk, 0.000015, gap);
        line(&mut sk, (side, top), (40.0, 23.0));
        line(&mut sk, (side, 20.003), (39.999385, 20.003));
        if there {
            line(&mut sk, (40.0, 23.0), (52.0, 23.0));
        }
        if back {
            line(&mut sk, (52.0, 23.0), (40.0, 23.0));
        }
        let areas: Vec<f64> = sorted_areas(&find_profiles(&sk)).into_iter().filter(|a| *a > 1.0).collect();
        // The block is 11.999385 wide, and its top falls by `gap` from one side to the other.
        let block = 11.999385 * (2.997 - gap / 2.0);
        let case = format!("{gap} {there} {back}: {areas:?}");
        assert!((areas[0] - block).abs() < 1e-3, "{case} for {block}");
        if spline_top {
            // The area under the curve is not always found here, but it is never part of another.
            assert!((areas[areas.len() - 1] - 1_305.087).abs() < 0.02, "{case}");
            continue;
        }
        assert_eq!(areas.len(), 3, "{case}");
        // Together they fill the outline with the first curve, worked out from its control points.
        assert!((areas.iter().sum::<f64>() - 1_477.367_68).abs() < 1e-3, "{case}");
    }
}

/// #42633: a divider drawn twice, or a side drawn twice that a line ends at, where the search without
/// the second drawing has a gap no corner of the curve left out shows: the line ends at the middle of
/// it, the divider that stays stops short of the side, or it is two halves with a step between them.
#[test]
fn areas_divided_beside_a_gap_in_one_drawing_stay_apart() {
    let square = |sk: &mut Sketch, open_top: bool| {
        let corners = [(0.0, 20.0), (0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)];
        for w in corners.windows(2).take(if open_top { 3 } else { 4 }) {
            sk.add_line(v(w[0].0, w[0].1), v(w[1].0, w[1].1), None, None, None).unwrap();
        }
    };
    let areas = |sk: &Sketch| -> Vec<f64> { sorted_areas(&find_profiles(sk)).into_iter().filter(|a| *a > 1.0).collect() };
    let apart = |sk: &Sketch, want: [f64; 2], case: &str| {
        let found = areas(sk);
        assert!(found.len() == 2 && found.iter().zip(want).all(|(a, w)| (a - w).abs() < 0.1), "{case}: {found:?} for {want:?}");
    };

    let mut sk = Sketch::new();
    square(&mut sk, true);
    let top = |up: f64| [v(0.0, 20.0), v(13.0, 24.0 + up), v(27.0, 16.0 - 3.0 * up), v(40.0, 20.0)];
    cubic_outline(&mut sk, &[top(0.0), top(0.002)]);
    sk.add_line(v(20.0, 0.0), v(20.0, 19.9985), None, None, None).unwrap();
    // Half of the top's wave, 15 mm², is above 20 on the left and below it on the right.
    apart(&sk, [385.0, 415.0], "a line up to the middle of the second top");

    let mut sk = Sketch::new();
    square(&mut sk, false);
    let short = [v(0.0, 10.0), v(13.0, 14.006), v(27.0, 5.994), v(39.998, 10.0)];
    let divider = [v(0.0, 10.0), v(13.0, 14.0), v(27.0, 6.0), v(40.0, 10.0)];
    cubic_outline(&mut sk, &[short, divider]);
    apart(&sk, [400.0, 400.0], "the first divider stops short of the side");

    let mut sk = Sketch::new();
    square(&mut sk, false);
    let [mut left, mut right] = cubic_split(divider, 0.5);
    left.iter_mut().for_each(|p| p.y -= 0.00025);
    right.iter_mut().for_each(|p| p.y += 0.00025);
    cubic_outline(&mut sk, &[left, right, divider]);
    apart(&sk, [400.0, 400.0], "the first divider is two halves with a step");
}

/// #42633: what stands on the second drawing alone. A tab at the middle of a side is open without
/// that side, and the areas are found with it; the two triangles that touch a corner each stay, and
/// the outline is one area.
#[test]
fn a_shape_on_the_second_drawing_stays_beside_the_outline() {
    let point = |(x, y): (f64, f64)| v(x, y);
    let found = |curves: &[[(f64, f64); 4]], lines: &[[(f64, f64); 2]]| -> Vec<f64> {
        let mut sk = Sketch::new();
        cubic_outline(&mut sk, &curves.iter().map(|c| c.map(point)).collect::<Vec<_>>());
        for [a, b] in lines {
            sk.add_line(point(*a), point(*b), None, None, None).unwrap();
        }
        sorted_areas(&find_profiles(&sk)).into_iter().filter(|a| *a > 0.3).collect()
    };
    let near = |found: &[f64], want: &[f64], within: f64| found.len() == want.len() && found.iter().zip(want).all(|(a, b)| (a - b).abs() < within);
    let tab = found(
        &[
            [(44.8514, 10.2702), (40.7838, 28.0339), (50.2618, 50.716), (34.4728, 59.8155)],
            [(34.4728, 59.8155), (4.889, 76.8652), (-39.325, 61.0992), (-55.9852, 31.2943)],
            [(-55.9852, 31.2943), (-67.0353, 11.5258), (-65.1383, -12.0528), (-53.6527, -31.5715)],
            [(-53.6527, -31.5715), (-39.036, -56.4111), (-4.7699, -67.7698), (22.1232, -57.4056)],
            [(22.1232, -57.4056), (46.1046, -48.1636), (50.5879, -14.7819), (44.8514, 10.2702)],
            [(44.8506, 10.2705), (43.3731, 16.7227), (43.6848, 23.8282), (43.9201, 30.6944)],
            [(43.9201, 30.6944), (44.3357, 42.7239), (44.5242, 54.0224), (34.4715, 59.8167)],
            [(34.4715, 59.8167), (4.8879, 76.865), (-39.325, 61.0993), (-55.9854, 31.2945)],
            [(-55.9854, 31.2945), (-67.0373, 11.5257), (-65.1384, -12.0531), (-53.6514, -31.5725)],
            [(-53.6514, -31.5725), (-39.0361, -56.4129), (-4.7698, -67.7714), (22.1221, -57.4041)],
            [(22.1221, -57.4041), (46.1049, -48.1637), (50.5879, -14.7834), (44.8506, 10.2705)],
        ],
        &[[(44.6314, -29.4968), (45.5986, -29.7508)], [(45.5986, -29.7508), (45.7982, -28.9906)], [(45.7982, -28.9906), (44.831, -28.7366)]],
    );
    // The areas inside the first and the second drawing are 11507.90 and 11507.94.
    assert!(near(&tab, &[0.7855, 11_507.92], 0.1), "{tab:?}");
    let triangles = found(
        &[
            [(10.6764, 1.9319), (9.8083, 6.7292), (4.8016, 10.2031), (-0.0734, 10.1679)],
            [(-0.0734, 10.1679), (-5.8151, 10.1264), (-10.9078, 2.5134), (-9.1444, -2.951)],
            [(-9.1444, -2.951), (-8.0991, -6.1902), (-5.3939, -8.4808), (-2.073, -9.2269)],
            [(-2.073, -9.2269), (3.8781, -10.5639), (11.7625, -4.0701), (10.6764, 1.9319)],
            [(10.6759, 1.9329), (11.7621, -4.0698), (3.8777, -10.5671), (-2.0728, -9.2247)],
            [(-2.0728, -9.2247), (-5.3929, -8.4844), (-8.0962, -6.1919), (-9.1451, -2.952)],
            [(-9.1451, -2.952), (-10.9078, 2.5118), (-5.8127, 10.1281), (-0.0729, 10.1663)],
            [(-0.0729, 10.1663), (2.829, 10.1908), (5.7833, 8.9662), (7.8776, 6.9561)],
            [(7.8776, 6.9561), (9.2978, 5.5957), (10.3266, 3.8717), (10.6759, 1.9329)],
        ],
        &[
            [(-9.1444, -2.951), (-12.3369, -6.0828)],
            [(-12.3369, -6.0828), (-13.5653, -2.2761)],
            [(-13.5653, -2.2761), (-9.1444, -2.951)],
            [(-0.0729, 10.1663), (-2.1015, 14.1519)],
            [(-2.1015, 14.1519), (1.8984, 14.1806)],
            [(1.8984, 14.1806), (-0.0729, 10.1663)],
        ],
    );
    assert!(near(&triangles, &[8.0, 8.0, 303.4434], 1e-2), "{triangles:?}");
}

/// #42633: a triangle inside the outline that touches it at a corner is a loop in it for one search
/// and a part of the outline for the other. That is no reason to keep the crumbs.
#[test]
fn a_triangle_at_a_corner_inside_an_outline_drawn_twice_leaves_no_crumbs() {
    let point = |(x, y): (f64, f64)| v(x, y);
    let mut sk = Sketch::new();
    let curves: [[(f64, f64); 4]; 7] = [
        [(7.1624, 0.2655), (6.9829, 5.1073), (-0.7025, 9.4533), (-4.6719, 6.6751)],
        [(-4.6719, 6.6751), (-7.7209, 4.5411), (-6.8474, -0.775), (-4.498, -3.6613)],
        [(-4.498, -3.6613), (-1.7018, -7.0965), (7.3265, -4.1608), (7.1624, 0.2655)],
        [(7.1623, 0.2664), (7.3256, -4.1644), (-1.7025, -7.1), (-4.4967, -3.6628)],
        [(-4.4967, -3.6628), (-6.8475, -0.7749), (-7.7208, 4.5387), (-4.672, 6.6749)],
        [(-4.672, 6.6749), (-3.2259, 7.6888), (-1.2813, 7.7515), (0.6139, 7.1917)],
        [(0.6139, 7.1917), (3.909, 6.2129), (7.0503, 3.3399), (7.1623, 0.2664)],
    ];
    cubic_outline(&mut sk, &curves.map(|c| c.map(point)));
    let lines: [[(f64, f64); 2]; 6] = [
        [(-4.498, -3.6613), (-6.3376, -7.7376)],
        [(-6.3376, -7.7376), (-8.8628, -4.6354)],
        [(-8.8628, -4.6354), (-4.498, -3.6613)],
        [(-4.672, 6.6749), (-0.7398, 4.5447)],
        [(-0.7398, 4.5447), (-4.0168, 2.251)],
        [(-4.0168, 2.251), (-4.672, 6.6749)],
    ];
    for [a, b] in lines {
        sk.add_line(point(a), point(b), None, None, None).unwrap();
    }
    let areas = sorted_areas(&find_profiles(&sk));
    let near = |want: &[f64]| areas.len() == want.len() && areas.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-2);
    assert!(near(&[8.0, 8.0, 127.8323]), "{areas:?}");
}

/// #38512: a layer 0.004 mm thick under a free-form top, drawn as a second curve that never
/// crosses the first, is a region of its own: it was drawn, unlike the crumbs of a second outline.
#[test]
fn a_layer_thinner_than_two_drawings_of_one_outline_stays_a_region() {
    let mut sk = Sketch::new();
    let top = |dy: f64| [v(0.0, 10.0 - dy), v(10.0, 14.0 - dy), v(20.0, 12.0 - dy), v(30.0, 10.0 - dy)];
    cubic_outline(&mut sk, &[top(0.0), top(0.004)]);
    for (a, b) in [(v(0.0, 10.0), v(0.0, 0.0)), (v(0.0, 0.0), v(30.0, 0.0)), (v(30.0, 0.0), v(30.0, 10.0))] {
        sk.add_line(a, b, None, None, None).unwrap();
    }
    let mut areas: Vec<f64> = find_profiles(&sk).iter().map(|p| p.area).collect();
    areas.sort_by(f64::total_cmp);
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!((areas[0] - 30.0 * 0.004).abs() < 1e-6, "{areas:?}");
}

/// #38512: the bottoms of two overlapping plates, conics up to 0.0001 mm apart that cross. A short
/// one runs along the other plate's all the way, but it ends at the second plate's side, which
/// would end 0.00007 mm off the conic without it. It stays, and the second plate stays closed.
#[test]
fn a_curve_a_side_ends_at_is_not_left_out_for_one_that_passes_beside_the_corner() {
    let mut sk = Sketch::new();
    let conic = |sk: &mut Sketch, a: Vec2, apex: Vec2, b: Vec2| {
        let [a, apex, b] = [a, apex, b].map(|p| sk.add_point(p, None).unwrap());
        sk.add_curve(CurveKind::Conic { a, b, apex, rho: 0.5 }, None).unwrap()
    };
    conic(&mut sk, v(0.0, 0.0), v(1.2, -6.989e-5), v(2.4, -6.14e-6));
    let short = conic(&mut sk, v(2.0, 7.006e-5), v(2.1, -1.17e-6), v(2.2, -2.336e-5));
    conic(&mut sk, v(2.2, -2.336e-5), v(3.1, -4.669e-5), v(4.0, 0.0));
    for side in [[v(2.4, -6.14e-6), v(2.4, 0.6), v(0.0, 0.6), v(0.0, 0.0)], [v(4.0, 0.0), v(4.0, 0.61), v(2.0, 0.61), v(2.0, 7.006e-5)]] {
        for ends in side.windows(2) {
            sk.add_line(ends[0], ends[1], None, None, None).unwrap();
        }
    }
    let curves: Vec<usize> = (0..sk.curves.len()).collect();
    let mut drawings = crate::drawn_twice::Drawings::new(&sk, &curves, false).expect("the short conic runs along the long one");
    for leave_out in [crate::drawn_twice::LeaveOut::Crossing, crate::drawn_twice::LeaveOut::Any] {
        assert!(drawings.once(leave_out).is_none_or(|once| once.contains(&short)));
    }
    let area: f64 = find_profiles(&sk).iter().map(|p| p.area).sum();
    assert!((area - (2.0 * 0.6 + 2.0 * 0.61)).abs() < 2e-4, "{area}");
}

/// Areas a rounding apart are of one size, and so are those between which a row of such steps leads; an area
/// larger by more is not, though it is the next in the list.
#[test]
fn areas_a_rounding_apart_are_of_one_size() {
    // Five rooms 10 deep over one bottom line, `wide` wide.
    let rooms = |wide: [f64; 5]| {
        let mut sk = Sketch::new();
        let mut line = |a: (f64, f64), b: (f64, f64)| sk.add_line(v(a.0, a.1), v(b.0, b.1), None, None, None).unwrap();
        let end: f64 = wide.iter().sum();
        line((0.0, 0.0), (end, 0.0));
        line((0.0, 10.0), (end, 10.0));
        line((0.0, 0.0), (0.0, 10.0));
        let mut x = 0.0;
        for w in wide {
            x += w;
            line((x, 0.0), (x, 10.0));
        }
        let profiles = find_profiles(&sk);
        assert_eq!(profiles.len(), 5);
        crate::runs_of_one_size(&sk, &profiles)
    };
    // 0.8e-9 of the area between neighbours: the first and the third are 1.6e-9 apart.
    let step = 8.0 * 0.8e-9;
    let (middle_three, two) = (1..4, 2..4);
    assert_eq!(rooms([9.0, 8.0 + 2.0 * step, 8.0 + step, 8.0, 7.0]), [middle_three]);
    assert_eq!(rooms([9.0, 8.0 + 1e-6, 8.0, 8.0, 7.0]), [two], "a millionth wider is another size");
}

/// Closing an offset's ends with half circles leaves its source where it is when the distance
/// changes (#14925): the half circles go along with the ends, and the solve has nothing to do.
#[test]
fn half_circles_on_an_offsets_ends_leave_its_source_where_it_is() {
    let line = |sk: &mut Sketch, p: usize, q: usize| sk.add_line_pts(p, q, None).unwrap();
    // Each case: the source's corners, or the centre and ends of an arc.
    for (what, at) in [
        ("line", vec![v(5., 5.), v(35., 12.)]),
        ("corner", vec![v(5., 5.), v(35., 12.), v(30., 40.)]),
        ("arc", vec![v(3., -20.), v(23., -5.), v(-12., 0.)]),
    ] {
        let mut sk = Sketch::new();
        let (mut sources, mut outputs, mut centre) = (Vec::new(), Vec::new(), None);
        // The offset is drawn anywhere: its refresh places it.
        for (own, by) in [(true, v(0., 0.)), (false, v(1., 3.))] {
            let p: Vec<usize> = at.iter().map(|p| sk.add_point(*p + by, None).unwrap()).collect();
            let list = if own { &mut sources } else { &mut outputs };
            if what == "arc" {
                // Round the source's own centre.
                let c = *centre.get_or_insert(p[0]);
                list.push(sk.add_arc(at[0], at[1], at[2], [Some(c), Some(p[1]), Some(p[2])], None).unwrap());
            } else {
                list.extend(p.windows(2).map(|w| line(&mut sk, w[0], w[1])));
            }
        }
        let id = |sk: &Sketch, c: &usize| sk.curves[*c].id.clone();
        let distance = if what == "arc" { -2. } else { 2. };
        sk.offsets.push(crate::OffsetChain {
            sources: sources.iter().map(|c| (id(&sk, c), true)).collect(),
            outputs: outputs.iter().map(|c| id(&sk, c)).collect(),
            distance,
            closed: false,
            free_ends: false,
            topology: None,
            left_out: Default::default(),
        });
        let output = id(&sk, &outputs[0]);
        sk.add_constraint(ConstraintKind::OffsetDistance { output, value: 2., reverse: distance < 0. }, None).unwrap();
        sk.refresh_offsets().unwrap();
        let ends = |sk: &Sketch, list: &[usize]| {
            let (first, last) = (sk.curves[list[0]].kind.ends().unwrap(), sk.curves[*list.last().unwrap()].kind.ends().unwrap());
            [first.0, last.1]
        };
        let (from, to) = (ends(&sk, &sources), ends(&sk, &outputs));
        let mut caps = Vec::new();
        for (k, curve) in [outputs[0], *outputs.last().unwrap()].into_iter().enumerate() {
            let (p, q) = (sk.points[from[k]].pos, sk.points[to[k]].pos);
            // Counter-clockwise round the end, away from the source.
            let (p, q, own, other) = if (k == 0) == (distance > 0.) { (q, p, to[k], from[k]) } else { (p, q, from[k], to[k]) };
            let arc = sk.add_arc(p.lerp(q, 0.5), p, q, [None, Some(own), Some(other)], None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: curve, b: arc }, None).unwrap();
            caps.push(arc);
        }
        let source_points: Vec<usize> = sources.iter().flat_map(|c| sk.curves[*c].kind.point_ids()).collect();
        let before: Vec<Vec2> = source_points.iter().map(|p| sk.points[*p].pos).collect();
        for wanted in [3., 0.5, 8.] {
            let old = sk.driving_values();
            let stored: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
            for c in &mut sk.constraints {
                if matches!(c.kind, ConstraintKind::OffsetDistance { .. }) {
                    c.kind.set_value(wanted);
                }
            }
            sk.refresh_offsets().unwrap();
            let report = solve_after_edit(&mut sk, &old, Some(&stored));
            assert!(report.keeps_orientation(), "{what} {wanted}: {report:?}");
            let now: Vec<Vec2> = source_points.iter().map(|p| sk.points[*p].pos).collect();
            assert!(before.iter().zip(&now).all(|(a, b)| a.dist(*b) < 1e-9), "{what} {wanted}: {before:?} became {now:?}");
            for (arc, own) in caps.iter().zip([sources[0], *sources.last().unwrap()]) {
                assert!((sk.radius(*arc).unwrap() - wanted / 2.).abs() < 1e-9, "{what} {wanted}: {:?}", sk.radius(*arc));
                // It goes round outside the end.
                let [c, a, _] = sk.curves[*arc].kind.point_ids()[..] else { panic!("an arc") };
                let (c, a, (p, q)) = (sk.points[c].pos, sk.points[a].pos, sk.curves[own].kind.ends().unwrap());
                let middle = sk.points[p].pos.lerp(sk.points[q].pos, 0.5);
                assert!((c + (a - c).perp()).dist(middle) > c.dist(middle), "{what} {wanted}");
            }
        }
    }
}

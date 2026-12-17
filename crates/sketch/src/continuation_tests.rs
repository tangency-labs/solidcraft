//! Dimension continuation (`solve_after_value_edit`): the triconnected linkage family (two
//! triangles joined by three links, left to the iteration by the construction) under random
//! dimension edits from its previous solved state, with every failure that remains proven
//! infeasible; an edit the continuation cannot reach, solved in steps; and the solve without
//! continuation when nothing it could help with changed.
use cad_geom::det::DetMath;
use cad_values::Vec2;
use solidcraft_geom::prelude::*;

use crate::construct::switch;
use crate::model::{ConstraintKind, CurveKind, Sketch};
use crate::solver::{
    DrivingValues, edit_work_override, follow_override, followed_points, lm_work, reach_probe, soft_sides_of, solve, solve_after_value_edit,
};

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + self.next() * (hi - lo)
    }
}

/// The linkage's solved layout: base triangle 0 1 2 (0 fixed, 0–1 horizontal), top triangle
/// 3 4 5, links 0–3, 1–4, 2–5.
const LAYOUT: [(f64, f64); 6] = [(0.0, 0.0), (40.0, 0.0), (18.0, 30.0), (8.0, 55.0), (52.0, 48.0), (30.0, 80.0)];
const PAIRS: [(usize, usize); 9] = [(0, 1), (1, 2), (2, 0), (3, 4), (4, 5), (5, 3), (0, 3), (1, 4), (2, 5)];

/// The linkage in its solved layout with every distance edited by `lo..hi`×, and the values
/// the layout was solved for (per constraint). With `lines`, each triangle side is a line of
/// its own (end points coincident with the corners) with a length dimension.
fn linkage(rng: &mut Lcg, lo: f64, hi: f64, lines: bool) -> (Sketch, DrivingValues) {
    let mut sk = Sketch::new();
    let ids: Vec<usize> = LAYOUT.iter().map(|p| sk.add_point(Vec2::new(p.0, p.1), None).unwrap()).collect();
    sk.add_constraint(ConstraintKind::Fix { p: ids[0] }, None).unwrap();
    let l = sk.add_line_pts(ids[0], ids[1], None).unwrap();
    sk.add_constraint(ConstraintKind::Horizontal { l }, None).unwrap();
    for (k, (a, b)) in PAIRS.into_iter().enumerate() {
        let (pa, pb) = (sk.points[ids[a]].pos, sk.points[ids[b]].pos);
        if lines && k < 6 {
            let l = sk.add_line(pa, pb, None, None, None).unwrap();
            let (s, e) = sk.curves[l].kind.ends().unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: s, q: ids[a] }, None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: e, q: ids[b] }, None).unwrap();
            sk.add_constraint(ConstraintKind::Length { l, value: pa.dist(pb) }, None).unwrap();
        } else {
            sk.add_constraint(ConstraintKind::Distance { p: ids[a], q: ids[b], value: pa.dist(pb) }, None).unwrap();
        }
    }
    let old = sk.driving_values();
    for c in &mut sk.constraints {
        if let Some(v) = c.kind.value() {
            c.kind.set_value(v * rng.range(lo, hi));
        }
    }
    (sk, old)
}

/// The nine distances of a linkage sketch, in `PAIRS` order.
fn distances(sk: &Sketch) -> Vec<f64> {
    sk.constraints.iter().filter_map(|c| c.kind.value()).collect()
}

/// Turn of both triangles (layout point `i` is sketch point `i + 1`, after the origin).
fn turns(sk: &Sketch) -> [bool; 2] {
    let p = |i: usize| sk.points[i + 1].pos;
    [(p(1) - p(0)).cross(p(2) - p(0)) > 0.0, (p(4) - p(3)).cross(p(5) - p(3)) > 0.0]
}

/// Both intersections of two circles; `None` when they miss by more than rounding.
fn circles(c0: Vec2, r0: f64, c1: Vec2, r1: f64) -> Option<[Vec2; 2]> {
    let d = c0.dist(c1);
    let a = (r0 * r0 - r1 * r1 + d * d) / (2.0 * d);
    let h2 = r0 * r0 - a * a;
    if h2 < -1e-9 * r0 * r0 {
        return None;
    }
    let u = (c1 - c0) / d;
    let m = c0 + u * a;
    let h = h2.max(0.0).sqrt();
    Some([m + u.perp() * h, m - u.perp() * h])
}

/// Whether the linkage with distances `d` (`PAIRS` order) has a real solution, decided by
/// branch and bound. With the base triangle placed (one of its four mirror images) and the
/// top triangle's shape fixed (one of two), a solution is an angle φ of link 0–3 and a turn θ
/// of the top triangle where the links 1–4 and 2–5 have their lengths. Over a cell of
/// half-width w in (φ, θ) the points move at most (d03 + top radius)·w, so a cell whose centre
/// misses both lengths by more than that holds no solution: when every cell is discarded so,
/// none exists. A cell that cannot be discarded down to w ≈ 1e-10 holds one within rounding.
/// `keep`: only solutions with both triangles turning so. `near`: only solutions with every
/// point within the distance of the given layout (discarded the same way).
fn feasible(d: &[f64], keep: Option<[bool; 2]>, near: Option<(&[Vec2], f64)>) -> bool {
    let [d01, d12, d20, d34, d45, d53, d03, d14, d25] = d.try_into().unwrap();
    let Some(tops) = circles(Vec2::ZERO, d53, Vec2::new(d34, 0.0), d45) else { return false };
    let q4 = Vec2::new(d34, 0.0);
    let lip = d03 + d34.max(d53);
    let far = |i: usize, at: Vec2, slack: f64| near.is_some_and(|(layout, r)| layout[i].dist(at) > r + slack);
    for s1 in [1.0, -1.0] {
        let p1 = Vec2::new(s1 * d01, 0.0);
        let Some(p2s) = circles(Vec2::ZERO, d20, p1, d12) else { return false };
        for p2 in p2s.into_iter().filter(|p2| keep.is_none_or(|k| (p1.cross(*p2) > 0.0) == k[0])) {
            if far(1, p1, 0.0) || far(2, p2, 0.0) {
                continue;
            }
            for q5 in tops.into_iter().filter(|q5| keep.is_none_or(|k| (q4.cross(*q5) > 0.0) == k[1])) {
                let miss = |phi: f64, theta: f64, w: f64| {
                    let rot = |q: Vec2| Vec2::new(q.x * theta.det_cos() - q.y * theta.det_sin(), q.x * theta.det_sin() + q.y * theta.det_cos());
                    let p3 = Vec2::from_angle(phi) * d03;
                    let (p4, p5) = (p3 + rot(q4), p3 + rot(q5));
                    if far(3, p3, lip * w) || far(4, p4, lip * w) || far(5, p5, lip * w) {
                        return f64::INFINITY;
                    }
                    (p1.dist(p4) - d14).abs().max((p2.dist(p5) - d25).abs())
                };
                let n = 64;
                let w0 = std::f64::consts::PI / n as f64;
                let mut stack: Vec<(f64, f64, f64)> = Vec::new();
                for i in 0..n {
                    for j in 0..n {
                        stack.push(((2 * i + 1) as f64 * w0, (2 * j + 1) as f64 * w0, w0));
                    }
                }
                while let Some((phi, theta, w)) = stack.pop() {
                    if miss(phi, theta, w) > lip * w * (1.0 + 1e-9) + 1e-12 {
                        continue;
                    }
                    if w < 1e-10 {
                        return true;
                    }
                    let h = w / 2.0;
                    for (a, b) in [(-h, -h), (-h, h), (h, -h), (h, h)] {
                        stack.push((phi + a, theta + b, h));
                    }
                }
            }
        }
    }
    false
}

/// The edit's distances `t` of the way from old to new.
fn along(old: &[f64], new: &[f64], t: f64) -> Vec<f64> {
    old.iter().zip(new).map(|(o, n)| o + t * (n - o)).collect()
}

/// Outcome counts over the family.
#[derive(Debug, Default)]
struct Count {
    one_jump_failed: usize,
    one_jump_folded: usize,
    /// Turned a triangle over (named in the report, for a value edit to refuse).
    refused: usize,
    /// Failed otherwise.
    failed: usize,
    /// Of the refused and failed: the new values have no solution.
    infeasible: usize,
    /// The new values are solved only with a triangle mirrored.
    only_mirrored: usize,
    /// The sketch's own solution ends on the straight value path: followed in 1/4096 steps
    /// it fails or folds at some t < 1, and no orientation-keeping solution for the values at
    /// t lies within 1 mm of where it was one step before (a fold of the path, or no solution).
    branch_ends: usize,
    /// Refused or failed cases none of the above explains: old and new distances.
    unexplained: Vec<(Vec<f64>, Vec<f64>)>,
}

/// The linkage's distances set to `d`.
fn set_distances(sk: &mut Sketch, d: &[f64]) {
    for (c, v) in sk.constraints.iter_mut().filter(|c| c.kind.value().is_some()).zip(d) {
        c.kind.set_value(*v);
    }
}

/// The value path from `old` to `new` in 1/4096 steps, each solved by the iteration alone
/// from the previous solution: where it fails or folds a triangle (t and the layout one step
/// before), or `None` when it reaches the new values.
fn fine_path(sk: &Sketch, old: &[f64], new: &[f64]) -> Option<(f64, Vec<Vec2>)> {
    let mut s = sk.clone();
    for (p, xy) in s.points.iter_mut().skip(1).zip(LAYOUT) {
        p.pos = Vec2::new(xy.0, xy.1);
    }
    let before = turns(&s);
    let n = 4096;
    for k in 1..=n {
        let t = k as f64 / n as f64;
        let last: Vec<Vec2> = s.points.iter().skip(1).map(|p| p.pos).collect();
        set_distances(&mut s, &along(old, new, t));
        let rep = switch::without_differential(|| switch::without_seed(|| solve(&mut s)));
        if !rep.ok() || turns(&s) != before {
            return Some((t, last));
        }
    }
    None
}

/// `n` edits of the family: the one-jump solve (LM from the layout) against
/// `solve_after_value_edit`, which must solve keeping both triangles' turn or refuse with the
/// layout kept; every refusal and failure is explained (see [`Count`]).
fn run_family(seed: u64, n: usize, lo: f64, hi: f64, lines: bool) -> Count {
    let mut rng = Lcg(seed);
    let mut count = Count::default();
    for _ in 0..n {
        let (sk, old) = linkage(&mut rng, lo, hi, lines);
        let before = turns(&sk);
        let (mut jump, mut cont) = (sk.clone(), sk.clone());
        let (a, b) = switch::without_differential(|| (solve(&mut jump), solve_after_value_edit(&mut cont, &old)));
        count.one_jump_failed += usize::from(!a.ok());
        count.one_jump_folded += usize::from(a.ok() && turns(&jump) != before);
        if a.ok() && turns(&jump) == before {
            assert_eq!(jump.points, cont.points, "a one-jump solve that keeps its triangles is the result");
        }
        if b.keeps_orientation() {
            assert_eq!(turns(&cont), before, "an accepted edit keeps every triangle's turn");
            continue;
        }
        if b.folded.is_empty() {
            count.failed += 1;
            assert_eq!(cont.points, sk.points, "a failed solve keeps the layout");
        } else {
            // Solved, turned over: kept as the best result, named for a command to refuse.
            count.refused += 1;
            assert!(b.ok() && turns(&cont) != before, "{b:?}");
            let dims: Vec<&str> = sk.constraints.iter().filter(|c| c.kind.value().is_some()).map(|c| c.id.as_str()).collect();
            assert!(b.folded.iter().all(|id| dims.contains(&id.as_str()) && b.failing.contains(id)), "{b:?}");
        }
        let new = distances(&sk);
        let old: Vec<f64> = sk.constraints.iter().filter_map(|c| old.get(&c.id).copied()).collect();
        if !feasible(&new, None, None) {
            count.infeasible += 1;
        } else if !feasible(&new, Some(before), None) {
            count.only_mirrored += 1;
        } else if let Some((t, last)) = fine_path(&sk, &old, &new)
            && !feasible(&along(&old, &new, t), Some(before), Some((&last, 1.0)))
        {
            count.branch_ends += 1;
        } else {
            count.unexplained.push((old, new));
        }
    }
    count
}

fn report(name: &str, c: &Count) {
    eprintln!(
        "{name}: one jump failed {} folded {}; continuation refused {} failed {} (infeasible {}, only mirrored {}, branch ends {}, unexplained {})",
        c.one_jump_failed,
        c.one_jump_folded,
        c.refused,
        c.failed,
        c.infeasible,
        c.only_mirrored,
        c.branch_ends,
        c.unexplained.len()
    );
    for u in c.unexplained.iter().take(3) {
        eprintln!("  {u:?}");
    }
}

#[test]
fn feasibility_check_agrees_with_the_layout() {
    let d: Vec<f64> = PAIRS.iter().map(|&(a, b)| Vec2::new(LAYOUT[a].0, LAYOUT[a].1).dist(Vec2::new(LAYOUT[b].0, LAYOUT[b].1))).collect();
    assert!(feasible(&d, None, None));
    let mut long = d.clone();
    long[7] = 500.0;
    assert!(!feasible(&long, None, None));
    let mut flat = d;
    flat[0] = flat[1] + flat[2] + 1.0;
    assert!(!feasible(&flat, None, None));
}

#[test]
fn linkage_edits_are_solved_by_continuation_or_refused_with_reason() {
    // The first 40 edits of the two families of `linkage_family_counter`, with every refusal
    // and failure explained.
    let c = run_family(2026, 40, 0.8, 1.25, false);
    report("linkage 0.8–1.25× (40)", &c);
    assert!(c.unexplained.is_empty() && c.branch_ends > 0 && c.failed + c.refused < c.one_jump_failed + c.one_jump_folded, "{c:?}");
    let c = run_family(7, 40, 0.5, 2.5, true);
    report("linkage 0.5–2.5× lines (40)", &c);
    assert!(c.unexplained.is_empty() && c.refused > 0, "{c:?}");
}

/// Measurement, not a gate: the two families, 500 edits each, every refusal and failure
/// explained (run with `--ignored --nocapture`).
#[test]
#[ignore]
fn linkage_family_counter() {
    for (seed, lo, hi, lines) in [(2026, 0.8, 1.25, false), (7, 0.5, 2.5, true)] {
        let c = run_family(seed, 500, lo, hi, lines);
        report(&format!("linkage {lo}–{hi}× lines {lines} (500)"), &c);
        assert!(c.unexplained.is_empty(), "{c:?}");
    }
}

#[test]
fn edits_from_an_unsolved_state_are_not_continued() {
    // Old values the layout is not solved for: no solved state to step from, nor orientations
    // to keep; the one-jump result stands.
    let mut rng = Lcg(2026);
    let mut tried = 0;
    for _ in 0..200 {
        let (sk, old) = linkage(&mut rng, 0.8, 1.25, false);
        let wrong: DrivingValues = old.iter().map(|(k, v)| (k.clone(), v * 1.1)).collect();
        let (mut a, mut b) = (sk.clone(), sk.clone());
        let (ra, rb) = (solve(&mut a), solve_after_value_edit(&mut b, &wrong));
        if ra.ok() {
            continue;
        }
        tried += 1;
        assert_eq!(rb.continuations, 0, "{rb:?}");
        assert!(rb.folded.is_empty());
        assert_eq!(a.points, b.points);
    }
    assert!(tried > 0);
}

#[test]
fn unchanged_values_solve_as_without_old_values() {
    let mut rng = Lcg(1);
    for _ in 0..20 {
        let (sk, _) = linkage(&mut rng, 0.8, 1.25, true);
        let current = sk.driving_values();
        let (mut a, mut b) = (sk.clone(), sk.clone());
        let (ra, rb) = (solve(&mut a), solve_after_value_edit(&mut b, &current));
        assert_eq!((ra.status, ra.iterations, ra.dof), (rb.status, rb.iterations, rb.dof));
        assert_eq!(rb.continuations, 0);
        assert_eq!(a.points, b.points);
    }
}

#[test]
fn hostile_old_values_never_panic() {
    let mut rng = Lcg(3);
    let (sk, old) = linkage(&mut rng, 0.5, 2.5, false);
    let all = |v: f64| -> DrivingValues { old.keys().map(|k| (k.clone(), v)).collect() };
    let unknown: DrivingValues = (0..20).map(|i| (format!("nope{i}"), 1.0)).collect();
    for bad in [DrivingValues::new(), all(f64::NAN), all(f64::INFINITY), all(-1e300), all(0.0), unknown, old.clone()] {
        let mut s = sk.clone();
        let rep = solve_after_value_edit(&mut s, &bad);
        assert!(rep.max_residual.is_finite());
        assert!(s.points.iter().all(|p| p.pos.x.is_finite() && p.pos.y.is_finite()));
    }
}

#[test]
fn an_edit_continuation_cannot_reach_is_solved_in_steps() {
    // Every distance of the linkage changed at once, by 0.6× to 2.3×. The one-jump solve fails
    // and so does the continuation from the layout (its branch ends); the edit made in steps
    // reaches the new values with both triangles turning as before.
    let new = [54.0, 59.0, 72.0, 31.0, 78.0, 76.0, 33.0, 61.0, 82.0];
    let mut rng = Lcg(1);
    let (mut sk, old) = linkage(&mut rng, 1.0, 1.0, false);
    set_distances(&mut sk, &new);
    let before = turns(&sk);
    let mut jump = sk.clone();
    assert!(!switch::without_differential(|| solve(&mut jump)).ok());
    let mut edit = sk.clone();
    let report = switch::without_differential(|| solve_after_value_edit(&mut edit, &old));
    assert!(report.keeps_orientation(), "{report:?}");
    assert_eq!(turns(&edit), before);
    for (&(a, b), d) in PAIRS.iter().zip(new) {
        let measured = edit.points[a + 1].pos.dist(edit.points[b + 1].pos);
        assert!((measured - d).abs() < 1e-6, "{a}-{b}: {measured} for {d}");
    }
}

/// The edit above, solved with each repeated LM run taken from the first (the step tries
/// start from the same layout, so their first sub-steps repeat runs made before): the same
/// geometry bit for bit and the same report as solved with every run made again.
#[test]
fn an_edit_solved_in_steps_is_the_same_with_repeated_runs_taken_again() {
    let new = [54.0, 59.0, 72.0, 31.0, 78.0, 76.0, 33.0, 61.0, 82.0];
    let mut rng = Lcg(1);
    let (mut sk, old) = linkage(&mut rng, 1.0, 1.0, false);
    set_distances(&mut sk, &new);
    let ((plain, plain_report), (remembered, report), hits) = switch::without_differential(|| crate::solver::solve_after_value_edit_both(&sk, &old));
    assert!(hits > 0, "the step tries repeat runs");
    assert_eq!(remembered.points, plain.points);
    assert_eq!(format!("{report:?}"), format!("{plain_report:?}"));
}

/// #15766: a horizontal and a vertical distance from a fixed point to a free one drawn on their
/// negative sides, each edited to zero and back. At zero the two points are level; the next
/// value puts the free point back on the side it was drawn on, not on the mirrored one.
#[test]
fn an_axis_distance_edited_through_zero_keeps_its_side() {
    let mut sk = Sketch::new();
    let o = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let p = sk.add_point(Vec2::new(-10.0, -5.0), None).unwrap();
    sk.add_constraint(ConstraintKind::Fix { p: o }, None).unwrap();
    let dx = sk.add_constraint(ConstraintKind::DistanceX { p: o, q: p, value: 10.0 }, None).unwrap();
    let dy = sk.add_constraint(ConstraintKind::DistanceY { p: o, q: p, value: 5.0 }, None).unwrap();
    assert!(solve(&mut sk).ok());
    let index = |id: &str| sk.constraints.iter().position(|c| c.id == id).unwrap();
    let (dx, dy) = (index(&dx), index(&dy));
    for (c, value, want) in [(dy, 0.0, (-10.0, 0.0)), (dy, 5.0, (-10.0, -5.0)), (dx, 0.0, (0.0, -5.0)), (dx, 4.0, (-4.0, -5.0))] {
        let old = sk.driving_values();
        sk.constraints[c].kind.set_value(value);
        let rep = solve_after_value_edit(&mut sk, &old);
        let at = sk.points[p].pos;
        assert!(rep.ok() && (at.x - want.0).abs() < 1e-6 && (at.y - want.1).abs() < 1e-6, "{value}: {at:?} {rep:?}");
    }
}

/// #18024: a point-to-point distance between two points held plumb (or level) is a distance along
/// that axis, so editing it to zero and back keeps the free point on the side it was drawn on.
#[test]
fn an_aligned_point_distance_edited_through_zero_keeps_its_side() {
    for vertical in [true, false] {
        let mut sk = Sketch::new();
        let o = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let p = sk.add_point(if vertical { Vec2::new(0.0, -5.0) } else { Vec2::new(-5.0, 0.0) }, None).unwrap();
        sk.add_constraint(ConstraintKind::Fix { p: o }, None).unwrap();
        let kind = if vertical { ConstraintKind::VerticalPoints { p: o, q: p } } else { ConstraintKind::HorizontalPoints { p: o, q: p } };
        sk.add_constraint(kind, None).unwrap();
        let id = sk.add_constraint(ConstraintKind::Distance { p: o, q: p, value: 5.0 }, None).unwrap();
        assert!(solve(&mut sk).ok());
        let c = sk.constraints.iter().position(|c| c.id == id).unwrap();
        for (value, want) in [(0.0, (0.0, 0.0)), (5.0, if vertical { (0.0, -5.0) } else { (-5.0, 0.0) })] {
            let old = sk.driving_values();
            sk.constraints[c].kind.set_value(value);
            let rep = solve_after_value_edit(&mut sk, &old);
            let at = sk.points[p].pos;
            assert!(rep.ok() && (at.x - want.0).abs() < 1e-6 && (at.y - want.1).abs() < 1e-6, "{vertical} {value}: {at:?} {rep:?}");
        }
    }
}

/// A line's length dimension edited to zero and back: the ends part again at the new length,
/// for a free line and a horizontal one. A length has no slope where the ends meet, and only a
/// point-to-point distance was given a direction to open in, so the edit back was refused as a
/// conflict and the line stayed a point.
#[test]
fn a_line_length_edited_to_zero_and_back_parts_its_ends() {
    for horizontal in [false, true] {
        let mut sk = Sketch::new();
        let o = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let l = sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(-6.0, 3.0), Some(o), None, None).unwrap();
        let CurveKind::Line { b: end, .. } = sk.curves[l].kind else { panic!("a line") };
        sk.add_constraint(ConstraintKind::Fix { p: o }, None).unwrap();
        if horizontal {
            sk.add_constraint(ConstraintKind::Horizontal { l }, None).unwrap();
        }
        let id = sk.add_constraint(ConstraintKind::Length { l, value: 5.0 }, None).unwrap();
        assert!(solve(&mut sk).ok());
        let c = sk.constraints.iter().position(|c| c.id == id).unwrap();
        for value in [0.0, 5.0, 7.0] {
            let old = sk.driving_values();
            sk.constraints[c].kind.set_value(value);
            let rep = solve_after_value_edit(&mut sk, &old);
            let at = sk.points[end].pos;
            assert!(rep.ok(), "horizontal {horizontal}, length {value}: {rep:?}");
            assert!((at.len() - value).abs() < 1e-6, "horizontal {horizontal}, length {value}: the end is at {at:?}");
            assert!(!horizontal || at.y.abs() < 1e-6, "length {value}: the line left the horizontal ({at:?})");
        }
        // A plain solve from ends that meet opens them too.
        sk.points[end].pos = Vec2::new(0.0, 0.0);
        sk.constraints[c].kind.set_value(4.0);
        let rep = solve(&mut sk);
        assert!(rep.ok() && (sk.points[end].pos.len() - 4.0).abs() < 1e-6, "horizontal {horizontal}: {:?} {rep:?}", sk.points[end].pos);
    }
}

/// Two hexagons, each on a construction circle centred on an end of a horizontal construction
/// line whose midpoint is the origin: the line made four times as long in one edit (100 to 400)
/// moves each hexagon out with its end. The seed put each circle's centre on its new end and
/// left the corners where they were, 150 mm away from a circle of radius 8; the iteration then
/// met every constraint by pulling a hexagon's six corners into one, its sides squeezed to
/// points (#19301). Carried with the centre, the corners start on the circle.
#[test]
fn a_large_edit_moves_hexagons_on_a_lines_ends_instead_of_squeezing_their_sides() {
    let mut sk = Sketch::new();
    let axis = sk.add_line(Vec2::new(50.0, 0.0), Vec2::new(-50.0, 0.0), None, None, None).unwrap();
    sk.add_constraint(ConstraintKind::Midpoint { p: 0, l: axis }, None).unwrap();
    sk.add_constraint(ConstraintKind::Length { l: axis, value: 100.0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::Horizontal { l: axis }, None).unwrap();
    let (start, end) = sk.curves[axis].kind.ends().unwrap();
    let mut sides = Vec::new();
    for (x, on) in [(-50.0, end), (50.0, start)] {
        let center = Vec2::new(x, 0.0);
        let circle = sk.add_circle(center, 8.0, None, None).unwrap();
        let CurveKind::Circle { c, .. } = sk.curves[circle].kind else { panic!("a circle") };
        sk.add_constraint(ConstraintKind::Coincident { p: on, q: c }, None).unwrap();
        sk.add_constraint(ConstraintKind::Radius { c: circle, value: 8.0 }, None).unwrap();
        let corners: Vec<usize> = (0..6)
            .map(|k| {
                let a = std::f64::consts::FRAC_PI_3 * (k + 4) as f64;
                sk.add_point(center + Vec2::new(a.det_cos(), a.det_sin()) * 8.0, None).unwrap()
            })
            .collect();
        let lines: Vec<usize> = (0..6).map(|k| sk.add_line_pts(corners[k], corners[(k + 1) % 6], None).unwrap()).collect();
        for k in 0..5 {
            sk.add_constraint(ConstraintKind::Equal { a: lines[k], b: lines[k + 1] }, None).unwrap();
        }
        for &p in &corners {
            sk.add_constraint(ConstraintKind::PointOnCurve { p, c: circle }, None).unwrap();
        }
        sk.add_constraint(ConstraintKind::Horizontal { l: lines[3] }, None).unwrap();
        sides.extend(lines);
    }
    assert!(solve(&mut sk).ok());
    let old = sk.driving_values();
    for c in &mut sk.constraints {
        if let ConstraintKind::Length { value, .. } = &mut c.kind {
            *value = 400.0;
        }
    }
    let rep = solve_after_value_edit(&mut sk, &old);
    assert!(rep.ok(), "{rep:?}");
    for &l in &sides {
        let (a, b) = sk.curves[l].kind.ends().unwrap();
        let side = sk.points[a].pos.dist(sk.points[b].pos);
        assert!((side - 8.0).abs() < 1e-6, "{}: {side}", sk.curves[l].id);
    }
}

/// `k` copies of the linkage 60 mm apart, copy 0 fixed, each joined to the one before by two distances.
fn chained(k: usize) -> (Sketch, DrivingValues) {
    let mut sk = Sketch::new();
    let mut ids: Vec<Vec<usize>> = Vec::new();
    for i in 0..k {
        let dx = 60.0 * i as f64;
        let row: Vec<usize> = LAYOUT.iter().map(|p| sk.add_point(Vec2::new(p.0 + dx, p.1), None).unwrap()).collect();
        if i == 0 {
            sk.add_constraint(ConstraintKind::Fix { p: row[0] }, None).unwrap();
        }
        let l = sk.add_line_pts(row[0], row[1], None).unwrap();
        sk.add_constraint(ConstraintKind::Horizontal { l }, None).unwrap();
        if i > 0 {
            let prev = &ids[i - 1];
            for (a, b) in [(prev[1], row[0]), (prev[4], row[3])] {
                let d = sk.points[a].pos.dist(sk.points[b].pos);
                sk.add_constraint(ConstraintKind::Distance { p: a, q: b, value: d }, None).unwrap();
            }
        }
        for (a, b) in PAIRS {
            let d = sk.points[row[a]].pos.dist(sk.points[row[b]].pos);
            sk.add_constraint(ConstraintKind::Distance { p: row[a], q: row[b], value: d }, None).unwrap();
        }
        ids.push(row);
    }
    let old = sk.driving_values();
    (sk, old)
}

/// The last copy's nine distances of a `chained` sketch, set to `new` (`PAIRS` order).
fn set_last_copy(sk: &mut Sketch, new: &[f64; 9]) {
    let n = sk.constraints.len();
    for (j, d) in new.iter().enumerate() {
        sk.constraints[n - 9 + j].kind.set_value(*d);
    }
}

/// The LM work one value edit may spend on `chained(20)`: about 2x the fix's, well below main's.
const EDIT_LM_BOUND: usize = 250_000;

/// #17905: one value edit on a large chained linkage spends a bounded amount of LM work (the
/// variables LM works on, summed over its iterations), and either solves keeping its orientation or is
/// refused with the sketch's geometry unchanged.
#[test]
fn a_value_edit_on_a_large_sketch_spends_a_bounded_amount_of_solver_work() {
    let new = [54.0, 59.0, 72.0, 31.0, 78.0, 76.0, 33.0, 61.0, 82.0];
    let (mut sk, old) = chained(20);
    assert!(solve(&mut sk.clone()).ok());
    set_last_copy(&mut sk, &new);
    let before: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
    lm_work::take();
    edit_work_override::set(Some(4_000_000_000));
    let report = switch::without_differential(|| solve_after_value_edit(&mut sk, &old));
    edit_work_override::set(None);
    let work = lm_work::take();
    assert!(work <= EDIT_LM_BOUND, "LM work {work} over the bound {EDIT_LM_BOUND}");
    assert!(sk.points.iter().all(|p| p.pos.x.is_finite() && p.pos.y.is_finite()));
    let unchanged = sk.points.iter().map(|p| p.pos).eq(before.iter().copied());
    assert!(report.keeps_orientation() || (!report.ok() && unchanged), "{report:?}");
}

/// #17905: a small value edit, stepped as before, still solves keeping its orientation.
#[test]
fn small_value_edits_solve_as_before() {
    let new = [54.0, 59.0, 72.0, 31.0, 78.0, 76.0, 33.0, 61.0, 82.0];
    let (mut sk, old) = chained(1);
    assert!(solve(&mut sk.clone()).ok());
    set_last_copy(&mut sk, &new);
    let report = solve_after_value_edit(&mut sk, &old);
    assert!(report.keeps_orientation(), "{report:?}");
    for (&(a, b), d) in PAIRS.iter().zip(new) {
        let measured = sk.points[a + 1].pos.dist(sk.points[b + 1].pos);
        assert!((measured - d).abs() < 1e-6, "{a}-{b}: {measured} for {d}");
    }
}

/// #17905: a small value edit on a large chained linkage still solves, keeping its orientation.
#[test]
fn a_small_edit_on_a_large_sketch_still_solves() {
    for k in [40, 80] {
        let (mut sk, old) = chained(k);
        assert!(solve(&mut sk.clone()).ok());
        let n = sk.constraints.len();
        let mut new = [0.0; 9];
        for (j, d) in new.iter_mut().enumerate() {
            *d = sk.constraints[n - 9 + j].kind.value().expect("a distance") * 1.02;
        }
        set_last_copy(&mut sk, &new);
        let report = switch::without_differential(|| solve_after_value_edit(&mut sk, &old));
        assert!(report.ok() && report.keeps_orientation(), "k={k}: {report:?}");
        let base = 1 + 6 * (k - 1);
        for (&(a, b), d) in PAIRS.iter().zip(new) {
            let measured = sk.points[base + a].pos.dist(sk.points[base + b].pos);
            assert!((measured - d).abs() < 1e-6, "k={k} {a}-{b}: {measured} for {d}");
        }
    }
}

// --- A line that shrinks through zero and grows again the other way (the turning line) ---
//
// Each test says whether today's main gets it wrong (it must fail there at an assertion) or
// is a control (right today, and must stay right). Shapes are made up; the expected positions
// are worked out by hand in the helper that builds each shape.

/// The tangent line's angle to the x axis: 40 degrees, downwards.
const TANGENT_ANGLE: f64 = 40.0;

/// Helper height at which the tangent line is exactly zero long.
fn tangent_zero_height() -> f64 {
    let t = TANGENT_ANGLE.to_radians();
    30.0 * t.det_tan() - 5.0 / t.det_cos()
}

/// For helper height `h`: the x of the line's start on the x axis, and the line's signed length
/// along its first direction (negative past zero).
fn tangent_exact(h: f64) -> (f64, f64) {
    let t = TANGENT_ANGLE.to_radians();
    let x = (5.0 + h * t.det_cos()) / t.det_sin();
    let b = x * t.det_cos();
    (x, -b + (b * b - x * x + 900.0).sqrt())
}

/// A circle of radius 30 about the fixed origin; a helper circle of radius 5 at height `h` on
/// the y axis; a line at 40 degrees down, touching the helper circle, from the x axis to the big
/// circle. The line is zero long at `tangent_zero_height()` (about 18.65). Returns the sketch,
/// the tangent line and the index of the height dimension.
fn tangent_through_zero(h: f64) -> (Sketch, usize, usize) {
    let t = TANGENT_ANGLE.to_radians();
    let d = Vec2::new(t.det_cos(), -t.det_sin());
    let (x, s) = tangent_exact(h);
    let mut sk = Sketch::new();
    let o = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    sk.add_constraint(ConstraintKind::Fix { p: o }, None).unwrap();
    let big = sk.add_circle(Vec2::new(0.0, 0.0), 30.0, Some(o), None).unwrap();
    sk.add_constraint(ConstraintKind::Radius { c: big, value: 30.0 }, None).unwrap();
    let hc = sk.add_point(Vec2::new(0.0, h), None).unwrap();
    let small = sk.add_circle(Vec2::new(0.0, h), 5.0, Some(hc), None).unwrap();
    sk.add_constraint(ConstraintKind::Radius { c: small, value: 5.0 }, None).unwrap();
    let axis_up = sk.add_line_pts(o, hc, None).unwrap();
    sk.add_constraint(ConstraintKind::Vertical { l: axis_up }, None).unwrap();
    let base = sk.add_line(Vec2::new(-30.0, 0.0), Vec2::new(x, 0.0), None, None, None).unwrap();
    let tangent = sk.add_line(Vec2::new(x, 0.0), Vec2::new(x, 0.0) + d * s, None, None, None).unwrap();
    let guide = sk.add_line(Vec2::new(0.0, 0.0), d * 20.0, Some(o), None, None).unwrap();
    let ends = |sk: &Sketch, l: usize| sk.curves[l].kind.ends().unwrap();
    let ((m0, m1), (p, e)) = (ends(&sk, base), ends(&sk, tangent));
    for k in [
        ConstraintKind::Length { l: guide, value: 20.0 },
        ConstraintKind::Horizontal { l: base },
        ConstraintKind::Coincident { p: m1, q: p },
        ConstraintKind::PointOnCurve { p: o, c: base },
        ConstraintKind::PointOnCurve { p: m0, c: big },
        ConstraintKind::PointOnCurve { p: e, c: big },
        ConstraintKind::Angle { a: base, b: guide, value: -t, flip: false },
        ConstraintKind::Parallel { a: tangent, b: guide },
        ConstraintKind::Tangent { a: small, b: tangent },
    ] {
        sk.add_constraint(k, None).unwrap();
    }
    let k = sk.constraints.len();
    sk.add_constraint(ConstraintKind::Length { l: axis_up, value: h }, None).unwrap();
    let rep = solve(&mut sk);
    assert!(rep.ok(), "{rep:?}");
    (sk, tangent, k)
}

/// Sets the helper height to `h` as one edit; returns whether the edit was accepted with its
/// sides kept, and the start x and signed length the line got.
fn tangent_edit(sk: &mut Sketch, tangent: usize, k: usize, h: f64) -> (bool, f64, f64) {
    let old = sk.driving_values();
    let keep = sk.clone();
    sk.constraints[k].kind.set_value(h);
    let rep = solve_after_value_edit(sk, &old);
    let t = TANGENT_ANGLE.to_radians();
    let (a, b) = sk.curves[tangent].kind.ends().unwrap();
    let signed = (sk.points[b].pos - sk.points[a].pos).dot(Vec2::new(t.det_cos(), -t.det_sin()));
    let (accepted, x) = (rep.keeps_orientation(), sk.points[a].pos.x);
    if !accepted {
        *sk = keep;
    }
    (accepted, x, signed)
}

/// Rule 1 to 7: the tangent line shrinks through zero and grows the other way. The helper
/// circle stays on the same side of the line, counted along the line as it turns. Today: refused
/// ("would flip the sketch over"). Fails on main.
#[test]
fn a_tangent_line_shrunk_through_zero_grows_the_other_way() {
    let zero = tangent_zero_height();
    for path in [vec![18.7], vec![19.0], vec![22.0], vec![26.0], vec![19.0, 10.0], vec![26.0, 18.0, 22.0, 10.0], vec![zero - 2e-6, zero + 2e-6, 19.0]]
    {
        let (mut sk, tangent, k) = tangent_through_zero(10.0);
        for &h in &path {
            let (accepted, x, signed) = tangent_edit(&mut sk, tangent, k, h);
            let (want_x, want_signed) = tangent_exact(h);
            let near_zero = (h - zero).abs() < 1e-4;
            if near_zero {
                // A step this close to zero may be refused (rule "exactly zero"); the next one decides.
                continue;
            }
            assert!(
                accepted && (x - want_x).abs() < 1e-5 && (signed - want_signed).abs() < 1e-5,
                "{path:?} at {h}: accepted {accepted}, start x {x} for {want_x}, signed length {signed} for {want_signed}"
            );
        }
    }
}

/// Control: edits on one side of zero, right today. Drawn at 10, set to 18.6; drawn at 22 or 26,
/// set to the other; and exactly zero, which stays refused.
#[test]
fn a_tangent_line_edited_on_one_side_of_zero_stays_right() {
    for (from, to) in [(10.0, 18.6), (22.0, 26.0), (26.0, 22.0), (26.0, 19.0)] {
        let (mut sk, tangent, k) = tangent_through_zero(from);
        let (accepted, x, signed) = tangent_edit(&mut sk, tangent, k, to);
        let (want_x, want_signed) = tangent_exact(to);
        assert!(
            accepted && (x - want_x).abs() < 1e-5 && (signed - want_signed).abs() < 1e-5,
            "{from} to {to}: accepted {accepted}, {x} for {want_x}, {signed} for {want_signed}"
        );
    }
    let (mut sk, tangent, k) = tangent_through_zero(10.0);
    let (accepted, _, _) = tangent_edit(&mut sk, tangent, k, tangent_zero_height());
    assert!(!accepted, "a line of exactly zero length is refused");
}

/// Rule 3, third bar, and rule 1's wider trigger: a line passes zero while it turns about 82
/// degrees in one edit, so its first and last directions are not opposite. F is fixed at
/// (-50, 0); Q lies on a circle of radius 10 about the origin with Q.x = F.x + `h`; P lies on
/// y = 10 with P.x = F.x + `h` / 2 + 25, so P.x = Q.x / 2. At `h` = 50 both are at (0, 10).
/// R is 6 from Q and 2 from the line, drawn left of P to Q and beyond Q; it goes round with the
/// line. Today: R at its mirror place, accepted, no message (run on the command line program
/// built on 1725bc44d9: from 58.66 to 41.34, R at (-10.852, -0.585)). Fails on main.
#[test]
fn a_line_that_passes_zero_while_it_turns_takes_its_point_round() {
    let made = |h: f64| {
        let (qx, px) = (h - 50.0, (h - 50.0) / 2.0);
        let q = Vec2::new(qx, (100.0 - qx * qx).sqrt());
        let p = Vec2::new(px, 10.0);
        let mut sk = Sketch::new();
        let o = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let f = sk.add_point(Vec2::new(-50.0, 0.0), None).unwrap();
        for p in [o, f] {
            sk.add_constraint(ConstraintKind::Fix { p }, None).unwrap();
        }
        let c = sk.add_circle(Vec2::new(0.0, 0.0), 10.0, Some(o), None).unwrap();
        sk.add_constraint(ConstraintKind::Radius { c, value: 10.0 }, None).unwrap();
        let l = sk.add_line(p, q, None, None, None).unwrap();
        let (pi, qi) = sk.curves[l].kind.ends().unwrap();
        let u = (q - p).normalized().unwrap();
        let along = 32.0_f64.sqrt();
        let r = sk.add_point(q + u * along + Vec2::new(-u.y, u.x) * 2.0, None).unwrap();
        for k in [
            ConstraintKind::PointOnCurve { p: qi, c },
            ConstraintKind::DistanceY { p: o, q: pi, value: 10.0 },
            ConstraintKind::Distance { p: qi, q: r, value: 6.0 },
            ConstraintKind::PointLineDistance { p: r, l, value: 2.0 },
        ] {
            sk.add_constraint(k, None).unwrap();
        }
        let kq = sk.constraints.len();
        sk.add_constraint(ConstraintKind::DistanceX { p: f, q: qi, value: h }, None).unwrap();
        sk.add_constraint(ConstraintKind::DistanceX { p: f, q: pi, value: h / 2.0 + 25.0 }, None).unwrap();
        assert!(solve(&mut sk).ok());
        (sk, r, kq, l)
    };
    // Where R belongs at `h`: beyond Q along the line's direction as it was drawn, which turns
    // over once the line has passed zero (`h` below 50), and 2 to the left of that direction.
    let truth = |h: f64| {
        let qx = h - 50.0;
        let (q, p) = (Vec2::new(qx, (100.0 - qx * qx).sqrt()), Vec2::new(qx / 2.0, 10.0));
        let u = (q - p).normalized().unwrap() * if h < 50.0 { -1.0 } else { 1.0 };
        q + u * 32.0_f64.sqrt() + Vec2::new(-u.y, u.x) * 2.0
    };
    for path in [vec![41.34], vec![45.0], vec![48.0], vec![41.34, 58.66], vec![52.0]] {
        let (mut sk, r, kq, l) = made(58.66);
        let name = format!("{} turned round; check the sketch", sk.curves[l].id);
        let mut was = 58.66;
        for &h in &path {
            let old = sk.driving_values();
            sk.constraints[kq].kind.set_value(h);
            sk.constraints[kq + 1].kind.set_value(h / 2.0 + 25.0);
            let rep = solve_after_value_edit(&mut sk, &old);
            let at = sk.points[r].pos;
            // Refused is allowed (rule 7 keeps today's result with a warning where the walk does
            // not arrive); accepted with R at its mirror place is not.
            assert!(!rep.keeps_orientation() || at.dist(truth(h)) < 1e-5, "{path:?} at {h}: R at {at:?}, belongs at {:?}; {rep:?}", truth(h));
            // Rule 7: an edit that took the line through zero names it, whatever the line's first
            // and last directions are; one that did not says nothing.
            let through = (was - 50.0) * (h - 50.0) < 0.0;
            assert_eq!(rep.turned.contains(&name), through, "{path:?} at {h}: {:?}", rep.turned);
            was = h;
        }
    }
}

/// Rule 8, Soren's 2 mm jump: a point on the line x = 0, 1 mm from a level line whose height
/// goes from 5 (or 0.001) to 100 and back. It stays on the side it was drawn on. Control: right
/// today (main records the side; command line program: 101, and 99 when drawn below; back at 5:
/// 6 and 4). The new walk must keep it.
#[test]
fn a_point_one_away_from_a_level_line_moved_far_keeps_its_side() {
    for (h0, below) in [(5.0, false), (5.0, true), (0.001, false), (0.001, true)] {
        let side = if below { -1.0 } else { 1.0 };
        let mut sk = Sketch::new();
        let o = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        sk.add_constraint(ConstraintKind::Fix { p: o }, None).unwrap();
        let level = sk.add_line(Vec2::new(-50.0, h0), Vec2::new(50.0, h0), None, None, None).unwrap();
        let (start, _) = sk.curves[level].kind.ends().unwrap();
        let p = sk.add_point(Vec2::new(0.0, h0 + side), None).unwrap();
        for k in [
            ConstraintKind::Horizontal { l: level },
            ConstraintKind::Length { l: level, value: 100.0 },
            ConstraintKind::DistanceX { p: o, q: start, value: 50.0 },
            ConstraintKind::VerticalPoints { p: o, q: p },
            ConstraintKind::PointLineDistance { p, l: level, value: 1.0 },
        ] {
            sk.add_constraint(k, None).unwrap();
        }
        let k = sk.constraints.len();
        sk.add_constraint(ConstraintKind::DistanceY { p: o, q: start, value: h0 }, None).unwrap();
        assert!(solve(&mut sk).ok());
        for h in [100.0, 5.0] {
            let old = sk.driving_values();
            sk.constraints[k].kind.set_value(h);
            let rep = solve_after_value_edit(&mut sk, &old);
            let at = sk.points[p].pos;
            assert!(rep.keeps_orientation() && at.dist(Vec2::new(0.0, h + side)) < 1e-6, "drawn at {h0}, below {below}, set to {h}: {at:?} {rep:?}");
        }
    }
}

/// A line from P, which slides along y = `miss`, to the fixed point Q at `at`. It never gets
/// shorter than `miss`: it swings half round. R is 20 from Q and 4 from the line, beyond Q and
/// on the line's left. Returns the line, R and the index of the dimension that places P.
fn add_near_miss(sk: &mut Sketch, at: Vec2, p0: f64, miss: f64) -> (usize, usize, usize) {
    let q = sk.add_point(at, None).unwrap();
    let w = sk.add_point(at + Vec2::new(-100.0, miss), None).unwrap();
    for p in [q, w] {
        sk.add_constraint(ConstraintKind::Fix { p }, None).unwrap();
    }
    let p = sk.add_point(at + Vec2::new(p0, miss), None).unwrap();
    let rail = sk.add_line_pts(w, p, None).unwrap();
    sk.add_constraint(ConstraintKind::Horizontal { l: rail }, None).unwrap();
    let l = sk.add_line_pts(p, q, None).unwrap();
    let dir = Vec2::new(-p0, -miss).normalized().unwrap();
    let along = (400.0_f64 - 16.0).sqrt();
    let r = sk.add_point(at + dir * along + Vec2::new(-dir.y, dir.x) * 4.0, None).unwrap();
    sk.add_constraint(ConstraintKind::Distance { p: q, q: r, value: 20.0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointLineDistance { p: r, l, value: 4.0 }, None).unwrap();
    let k = sk.constraints.len();
    sk.add_constraint(ConstraintKind::Length { l: rail, value: 100.0 + p0 }, None).unwrap();
    (l, r, k)
}

/// Where R of `add_near_miss` belongs with P at `p`: it swings with the line.
fn near_miss_truth(at: Vec2, p: f64, miss: f64) -> Vec2 {
    let dir = Vec2::new(-p, -miss).normalized().unwrap();
    at + dir * (400.0_f64 - 16.0).sqrt() + Vec2::new(-dir.y, dir.x) * 4.0
}

/// Control: a line that only comes close to zero swings half round, and R swings with it. Right
/// today for every miss from 3 down to 0.001 mm; the trial walk got 0.1 mm (16 to -5) wrong, which
/// rule 8 must prevent. Below 0.001 mm a swing cannot be told from a pass and is not tested.
#[test]
fn a_line_that_only_comes_close_to_zero_swings_its_point_round() {
    for miss in [3.0, 1.0, 0.5, 0.2, 0.1, 0.05, 0.01, 1e-3] {
        for (from, to) in [(16.0, -16.0), (16.0, -5.0), (16.0, -0.5), (3.0, -16.0)] {
            let mut sk = Sketch::new();
            let (_, r, k) = add_near_miss(&mut sk, Vec2::new(0.0, 0.0), from, miss);
            assert!(solve(&mut sk).ok());
            let old = sk.driving_values();
            sk.constraints[k].kind.set_value(100.0 + to);
            let rep = solve_after_value_edit(&mut sk, &old);
            let (at, want) = (sk.points[r].pos, near_miss_truth(Vec2::new(0.0, 0.0), to, miss));
            assert!(rep.keeps_orientation() && at.dist(want) < 1e-5, "miss {miss}, P from {from} to {to}: R at {at:?}, belongs at {want:?}; {rep:?}");
        }
    }
}

/// Rule 8 and rule 1: the tangent shape and a near miss in one sketch, both changed by one edit
/// (helper height 10 to 32, P from 16 to -0.5). Today: miss 0.4 is accepted with R at its mirror
/// place and no message (command line program, 14 December); miss 0.3 is refused. The tangent
/// line must come out right, and R must swing (refused is allowed, a wrong R is not). Fails on
/// main.
#[test]
fn a_turning_line_and_a_near_miss_in_one_edit_keep_every_point() {
    for (h, miss) in [(32.0, 0.4), (32.0, 0.3), (19.0, 0.3), (26.0, 0.3)] {
        let (mut sk, tangent, kh) = tangent_through_zero(10.0);
        let at = Vec2::new(200.0, 0.0);
        let (_, r, kp) = add_near_miss(&mut sk, at, 16.0, miss);
        assert!(solve(&mut sk).ok());
        let old = sk.driving_values();
        sk.constraints[kh].kind.set_value(h);
        sk.constraints[kp].kind.set_value(100.0 - 0.5);
        let rep = solve_after_value_edit(&mut sk, &old);
        let (rat, want) = (sk.points[r].pos, near_miss_truth(at, -0.5, miss));
        assert!(!rep.keeps_orientation() || rat.dist(want) < 1e-5, "H {h}, miss {miss}: R at {rat:?}, belongs at {want:?}; {rep:?}");
        if rep.keeps_orientation() {
            let t = TANGENT_ANGLE.to_radians();
            let (a, b) = sk.curves[tangent].kind.ends().unwrap();
            let signed = (sk.points[b].pos - sk.points[a].pos).dot(Vec2::new(t.det_cos(), -t.det_sin()));
            assert!((signed - tangent_exact(h).1).abs() < 1e-5, "H {h}, miss {miss}: tangent signed length {signed}");
        }
    }
}

/// The report names a line the edit turned round (its name, then "turned round; check the
/// sketch"), and says nothing of an edit that turned none. It does not refuse the edit.
#[test]
fn the_report_names_a_line_the_edit_turned_round() {
    let edit = |h: f64| {
        let (mut sk, _, k) = tangent_through_zero(10.0);
        assert!(solve(&mut sk).ok());
        let old = sk.driving_values();
        sk.constraints[k].kind.set_value(h);
        solve_after_value_edit(&mut sk, &old)
    };
    let past = edit(30.0);
    assert!(past.keeps_orientation() && past.turned == ["l3 turned round; check the sketch"], "{past:?}");
    let short = edit(12.0);
    assert!(short.keeps_orientation() && short.turned.is_empty(), "{short:?}");
    // A line that swings half round past a fixed point is named too, with the name it has in the sketch.
    let mut sk = Sketch::new();
    let (_, _, k) = add_near_miss(&mut sk, Vec2::new(0.0, 0.0), 16.0, 3.0);
    assert!(solve(&mut sk).ok());
    let old = sk.driving_values();
    sk.constraints[k].kind.set_value(100.0 - 5.0);
    let swung = solve_after_value_edit(&mut sk, &old);
    assert!(swung.keeps_orientation() && swung.turned == ["l2 turned round; check the sketch"], "{swung:?}");
}

/// The report also carries the bare ids of the lines turned round (`turned_lines`) and whether the
/// walk was needed to keep them (`walk_saved`: the plain way would have put one on its other side),
/// for a pick that has to show the turn. An edit that turned none carries neither. Where the walk
/// does save a line, the engine's chord test (`profile_fallback_tests`) covers it: that edit is
/// refused only because `walk_saved` is set.
#[test]
fn the_report_says_which_lines_turned_and_whether_the_walk_kept_them() {
    let edit = |h: f64| {
        let (mut sk, _, k) = tangent_through_zero(10.0);
        assert!(solve(&mut sk).ok());
        let old = sk.driving_values();
        sk.constraints[k].kind.set_value(h);
        solve_after_value_edit(&mut sk, &old)
    };
    let past = edit(30.0);
    assert_eq!(past.turned_lines, ["l3"], "{past:?}");
    // `walk_saved` is what the solve refused before the walk. The tangent keeps its circle on one
    // side of a line that turns round, so the walk carries that side's sign over: the way before
    // the walk is judged by the sign as stored, under which 18.7 and 30 were refused and 32 taken.
    for (h, refused_then) in [(18.7, true), (30.0, true), (32.0, false)] {
        let report = edit(h);
        assert_eq!(report.walk_saved, refused_then, "H {h}: {report:?}");
    }
    let short = edit(12.0);
    assert!(short.turned_lines.is_empty() && !short.walk_saved, "{short:?}");
    // A line that swings half round past a fixed point is named with the name it has in the sketch.
    let mut sk = Sketch::new();
    let (_, _, k) = add_near_miss(&mut sk, Vec2::new(0.0, 0.0), 16.0, 3.0);
    assert!(solve(&mut sk).ok());
    let old = sk.driving_values();
    sk.constraints[k].kind.set_value(100.0 - 5.0);
    let swung = solve_after_value_edit(&mut sk, &old);
    assert_eq!(swung.turned_lines, ["l2"], "{swung:?}");
    assert!(!swung.walk_saved, "the plain way keeps this turn too: {swung:?}");
    // A report read from an older save has neither.
    let plain = solve(&mut tangent_through_zero(10.0).0);
    assert!(plain.turned_lines.is_empty() && !plain.walk_saved, "{plain:?}");
}

/// Rule 3, "only for covered points": a point at the crossing of a known line and a known circle
/// has two places, so it is followed only where its side along the line is recorded. A point
/// that stands alone on both (no line end, no offset) has its side recorded all the same; one
/// right under the centre (no side to speak of) has none and is not followed.
#[test]
fn a_point_on_a_known_line_and_a_known_circle_is_followed_only_with_its_side_recorded() {
    let crossing = |x: f64, radius: f64| {
        let mut sk = Sketch::new();
        let o = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let (a, b) = (sk.add_point(Vec2::new(-10.0, 4.0), None).unwrap(), sk.add_point(Vec2::new(10.0, 4.0), None).unwrap());
        for p in [o, a, b] {
            sk.add_constraint(ConstraintKind::Fix { p }, None).unwrap();
        }
        let line = sk.add_line_pts(a, b, None).unwrap();
        let c = sk.add_circle(Vec2::new(0.0, 0.0), radius, Some(o), None).unwrap();
        sk.add_constraint(ConstraintKind::Radius { c, value: radius }, None).unwrap();
        let p = sk.add_point(Vec2::new(x, 4.0), None).unwrap();
        sk.add_constraint(ConstraintKind::PointOnCurve { p, c: line }, None).unwrap();
        sk.add_constraint(ConstraintKind::PointOnCurve { p, c }, None).unwrap();
        (sk, p)
    };
    let (sk, p) = crossing(3.0, 5.0);
    assert!(followed_points(&sk)[p], "the other crossing is (-3, 4): the side along the line is the choice");
    let (sk, p) = crossing(0.0, 4.0);
    assert!(!followed_points(&sk)[p], "tangent: no side to keep, so not followed");
}

/// Rule 3 and the recording clearance: a side that is a hair from nothing at the size of the sketch
/// is no side to keep, so the point is not followed; the same crossing at a clear offset is. And
/// two lines along one another are no pair: a point on both is still anywhere along them.
#[test]
fn a_side_under_the_clearance_and_a_condition_given_twice_do_not_cover_a_point() {
    let crossing = |x: f64, radius: f64| {
        let h = (radius * radius - x * x).sqrt();
        let mut sk = Sketch::new();
        let o = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let (a, b) = (sk.add_point(Vec2::new(-radius, h), None).unwrap(), sk.add_point(Vec2::new(radius, h), None).unwrap());
        for p in [o, a, b] {
            sk.add_constraint(ConstraintKind::Fix { p }, None).unwrap();
        }
        let line = sk.add_line_pts(a, b, None).unwrap();
        let c = sk.add_circle(Vec2::new(0.0, 0.0), radius, Some(o), None).unwrap();
        sk.add_constraint(ConstraintKind::Radius { c, value: radius }, None).unwrap();
        let p = sk.add_point(Vec2::new(x, h), None).unwrap();
        sk.add_constraint(ConstraintKind::PointOnCurve { p, c: line }, None).unwrap();
        sk.add_constraint(ConstraintKind::PointOnCurve { p, c }, None).unwrap();
        (sk, p)
    };
    let (sk, p) = crossing(300.0, 1000.0);
    assert!(followed_points(&sk)[p], "a clear side along the line is recorded");
    let (sk, p) = crossing(0.01, 1000.0);
    assert!(!followed_points(&sk)[p], "0.01 at a size of 1000 is no side to keep");
    // Two lines that lie along one another place nothing, however many are given: the point is
    // on both, and still anywhere along them.
    let mut sk = Sketch::new();
    let mut lines = Vec::new();
    for reach in [10.0, 20.0] {
        let (a, b) = (sk.add_point(Vec2::new(-reach, 4.0), None).unwrap(), sk.add_point(Vec2::new(reach, 4.0), None).unwrap());
        for p in [a, b] {
            sk.add_constraint(ConstraintKind::Fix { p }, None).unwrap();
        }
        lines.push(sk.add_line_pts(a, b, None).unwrap());
    }
    assert_ne!(lines[0], lines[1], "two lines of their own, not one given twice");
    let p = sk.add_point(Vec2::new(3.0, 4.0), None).unwrap();
    for &c in &lines {
        sk.add_constraint(ConstraintKind::PointOnCurve { p, c }, None).unwrap();
    }
    assert!(!followed_points(&sk)[p], "two lines along one another do not place a point");
    // Lines that cross do.
    let mut sk = Sketch::new();
    let mut lines = Vec::new();
    for ((x0, y0), (x1, y1)) in [((-10.0, 4.0), (10.0, 4.0)), ((3.0, -9.0), (3.0, 9.0))] {
        let (a, b) = (sk.add_point(Vec2::new(x0, y0), None).unwrap(), sk.add_point(Vec2::new(x1, y1), None).unwrap());
        for p in [a, b] {
            sk.add_constraint(ConstraintKind::Fix { p }, None).unwrap();
        }
        lines.push(sk.add_line_pts(a, b, None).unwrap());
    }
    let p = sk.add_point(Vec2::new(3.0, 4.0), None).unwrap();
    for &c in &lines {
        sk.add_constraint(ConstraintKind::PointOnCurve { p, c }, None).unwrap();
    }
    assert!(followed_points(&sk)[p], "two lines that cross place a point");
}

/// A point is placed by one pair of its conditions, and followed only when that pair's own
/// two-way choice has a side recorded. A point two circles meet in has the turn of its two
/// centres; a side recorded for something else about it (here the way it lies up from one centre)
/// does not make up for a turn that is not listed, and the list stops at its cap.
#[test]
fn a_point_is_followed_only_through_the_side_of_its_own_locating_pair() {
    let build = |fillers: usize| {
        let mut sk = Sketch::new();
        let fixed = |sk: &mut Sketch, x: f64, y: f64| {
            let p = sk.add_point(Vec2::new(x, y), None).unwrap();
            sk.add_constraint(ConstraintKind::Fix { p }, None).unwrap();
            p
        };
        let (a, b) = (fixed(&mut sk, 0.0, 0.0), fixed(&mut sk, 0.0, 8.0));
        let p = sk.add_point(Vec2::new(3.0, 4.0), None).unwrap();
        // Each filler is a point on a line of its own, at a distance from `p`: the way along its
        // line is one more side, and a connected one, listed before `p`'s turn.
        for i in 0..fillers {
            let reach = 500.0 + i as f64;
            let (u, v) = (fixed(&mut sk, -reach, 10.0), fixed(&mut sk, reach, 10.0));
            let line = sk.add_line_pts(u, v, None).unwrap();
            let q = sk.add_point(Vec2::new(13.0 + i as f64, 10.0), None).unwrap();
            sk.add_constraint(ConstraintKind::PointOnCurve { p: q, c: line }, None).unwrap();
            let far = (10.0 + i as f64).det_hypot(6.0);
            sk.add_constraint(ConstraintKind::Distance { p, q, value: far }, None).unwrap();
        }
        sk.add_constraint(ConstraintKind::Distance { p: a, q: p, value: 5.0 }, None).unwrap();
        sk.add_constraint(ConstraintKind::Distance { p: b, q: p, value: 5.0 }, None).unwrap();
        sk.add_constraint(ConstraintKind::DistanceY { p: a, q: p, value: 4.0 }, None).unwrap();
        (sk, p)
    };
    let (sk, p) = build(0);
    assert!(followed_points(&sk)[p], "with room in the list, the turn of the two centres is recorded and the point followed");
    let (sk, p) = build(256);
    assert!(soft_sides_of(&sk) >= 256, "the list is full of the fillers' sides");
    assert!(!followed_points(&sk)[p], "the turn is not listed, and the way up from one centre is another choice");
}

/// Rule 7, nothing accepted today becomes refused: the walk that follows the lines spends its
/// own allowance, and where it does not arrive the way before it starts with the allowance it
/// would have had without the walk. The walk is given a few iterations (enough to spend work,
/// not to arrive); the allowance the way before it starts with is read, and must be the one
/// before the walk, not what the walk left of it.
#[test]
fn a_walk_that_does_not_arrive_leaves_the_way_before_it_its_whole_budget() {
    let (mut sk, _, k) = tangent_through_zero(10.0);
    assert!(solve(&mut sk).ok());
    let old = sk.driving_values();
    sk.constraints[k].kind.set_value(30.0);
    follow_override::take_fallbacks();
    follow_override::set(Some(5));
    edit_work_override::set(Some(4_000_000_000));
    let report = switch::without_differential(|| solve_after_value_edit(&mut sk, &old));
    edit_work_override::set(None);
    follow_override::set(None);
    let falls = follow_override::take_fallbacks();
    assert!(report.ok(), "{report:?}");
    assert!(!falls.is_empty(), "the walk was to run out before it arrived");
    for (before, start) in falls {
        assert!(before.is_some() && before == start, "the way before the walk started with {start:?} of the {before:?} it had");
    }
}

/// A walk that does not arrive names the lines it was asked about, though the way before it leaves
/// every line the way it began: the warning is for the unfinished walk, not for a line that
/// came out turned. Short of the height where the line is zero long, the line is the same way
/// round at the end, so only the unfinished walk can name it.
#[test]
fn an_unfinished_walk_names_its_lines_though_none_ends_turned() {
    let (mut sk, tangent, k) = tangent_through_zero(10.0);
    assert!(solve(&mut sk).ok());
    let old = sk.driving_values();
    let ends = |sk: &Sketch| {
        let (a, b) = sk.curves[tangent].kind.ends().unwrap();
        sk.points[b].pos - sk.points[a].pos
    };
    let before = ends(&sk);
    sk.constraints[k].kind.set_value(15.0);
    follow_override::take_walks();
    follow_override::set(Some(5));
    edit_work_override::set(Some(4_000_000_000));
    let report = switch::without_differential(|| solve_after_value_edit(&mut sk, &old));
    edit_work_override::set(None);
    follow_override::set(None);
    let walks = follow_override::take_walks();
    assert!(report.ok(), "{report:?}");
    assert!(walks.iter().any(|w| !w.arrived), "the walk was to run out before it arrived: {walks:?}");
    assert!(before.dot(ends(&sk)) > 0.0, "the line ends the way round it began");
    assert!(report.turned.iter().any(|t| t.contains("turned round")), "the unfinished walk is named: {report:?}");
}

/// Rule 7 for the components after it: the walk that follows the lines spends an allowance of its
/// own whether it arrives or not, whether the one-jump result held or not, and leaves the edit's
/// allowance as it found it, so the next component starts with all of it. Edits to several
/// heights, with the walk allowed its whole length and then a few iterations, make walks that
/// arrive and walks that do not; each is asked for the work it spent and what it left.
#[test]
fn a_walk_never_takes_from_the_edits_allowance_whether_or_not_it_arrives() {
    let mut walks = Vec::new();
    for limit in [None, Some(5)] {
        for h in [15.0, 22.0, 30.0, 40.0] {
            let (mut sk, _, k) = tangent_through_zero(10.0);
            assert!(solve(&mut sk).ok());
            let old = sk.driving_values();
            sk.constraints[k].kind.set_value(h);
            follow_override::take_walks();
            follow_override::set(limit);
            edit_work_override::set(Some(4_000_000_000));
            switch::without_differential(|| solve_after_value_edit(&mut sk, &old));
            edit_work_override::set(None);
            follow_override::set(None);
            walks.extend(follow_override::take_walks().into_iter().map(|w| (limit, h, w)));
        }
    }
    assert!(walks.iter().any(|(_, _, w)| w.arrived && w.spent > 0), "a walk that arrived and did work: {walks:?}");
    assert!(walks.iter().any(|(_, _, w)| !w.arrived && !w.held && w.spent > 0), "a walk that did not arrive and did work: {walks:?}");
    assert!(
        walks.iter().any(|(_, _, w)| !w.arrived && w.held && w.spent > 0),
        "a walk that did not arrive, with the one-jump result held: {walks:?}"
    );
    for (limit, h, w) in &walks {
        assert!(
            w.edit_before.is_some() && w.edit_before == w.edit_after,
            "limit {limit:?}, height {h}: the walk took from the edit's allowance: {w:?}"
        );
    }
}

/// Rule 7 at the edge of what the edit may spend: an edit that the way before the walk solves with
/// the least allowance it solves with (the walk given no iterations) is solved with the same
/// allowance when the walk is asked for first, whether the walk arrives or not, and the walk did
/// work of its own.
#[test]
fn an_edit_the_old_way_solves_with_its_least_allowance_is_solved_with_the_walk_too() {
    let edit = |work: u64, limit: Option<usize>| {
        let (mut sk, _, k) = tangent_through_zero(10.0);
        assert!(solve(&mut sk).ok());
        let old = sk.driving_values();
        sk.constraints[k].kind.set_value(30.0);
        follow_override::take_walks();
        follow_override::set(limit);
        edit_work_override::set(Some(work as usize));
        let report = switch::without_differential(|| solve_after_value_edit(&mut sk, &old));
        edit_work_override::set(None);
        follow_override::set(None);
        (report.ok(), follow_override::take_walks())
    };
    let mut work = 1_000u64;
    while work < 4_000_000_000 && !edit(work, Some(0)).0 {
        work *= 2;
    }
    assert!(work < 4_000_000_000 && edit(work, Some(0)).0, "the old way solves it with some allowance");
    // The doubling gives a pass and the fail before it; the least allowance is found between them
    // to a hundredth, and the walk is compared at the passing end of that pair.
    let grid = work;
    let (mut lo, mut hi) = (work / 2, work);
    while hi - lo > hi / 100 {
        let mid = lo + (hi - lo) / 2;
        if edit(mid, Some(0)).0 {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    assert!(!edit(lo, Some(0)).0 && edit(hi, Some(0)).0, "an adjacent fail and pass: {lo} and {hi}");
    let work = hi;
    for limit in [None, Some(5)] {
        let (ok, walks) = edit(work, limit);
        assert!(ok, "the old way solves it with {work}; with the walk first (limit {limit:?}) it is refused");
        assert!(walks.iter().all(|w| w.edit_before == w.edit_after), "{walks:?}");
    }
    // At the least allowance the one-jump solve leaves the walk nothing to spend; at the grid's
    // pass, which has room, the walk is shown to do work of its own.
    let (ok, walks) = edit(grid, None);
    assert!(ok && walks.iter().any(|w| w.spent > 0), "the walk did work of its own at {grid}: {walks:?}");
}

/// Rule 6: the proof (the reach tests and the halving through zero) has an allowance of its own for
/// the whole walk, and each of its solves is cut to what is left of it.
#[test]
fn the_proof_of_a_walk_never_spends_more_than_its_allowance() {
    let (mut sk, _, k) = tangent_through_zero(10.0);
    assert!(solve(&mut sk).ok());
    let old = sk.driving_values();
    sk.constraints[k].kind.set_value(30.0);
    follow_override::take_proofs();
    follow_override::set_proof(Some(30));
    edit_work_override::set(Some(4_000_000_000));
    let report = switch::without_differential(|| solve_after_value_edit(&mut sk, &old));
    edit_work_override::set(None);
    follow_override::set_proof(None);
    let spent = follow_override::take_proofs();
    assert!(report.ok(), "{report:?}");
    assert!(!spent.is_empty(), "the walk was to be asked for");
    for s in spent {
        assert!(s <= 30, "the proof spent {s} of the 30 it had");
    }
}

/// A point with a distance to every end of a great many lines has more sides than may be recorded;
/// the listing stops at the cap and does not look at every pair the constraints make.
#[test]
fn listing_the_sides_stops_at_its_cap_and_does_not_scan_every_pair() {
    let mut sk = Sketch::new();
    let hub = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    for i in 0..400 {
        let far = sk.add_point(Vec2::new(10.0 + i as f64, 3.0), None).unwrap();
        sk.add_line_pts(hub, far, None).unwrap();
        sk.add_constraint(ConstraintKind::Distance { p: hub, q: far, value: 10.0 + i as f64 }, None).unwrap();
    }
    follow_override::take_scans();
    let sides = soft_sides_of(&sk);
    let scans = follow_override::take_scans();
    assert_eq!(sides, 256, "the listing is capped at 256");
    assert!(scans <= 4 * 256, "{scans} looks to list 256 sides of 400 lines");
}

/// The same two points given a great many distances (a sketch may be made of such a pile of
/// dimensions, hostile or not) make no more sides than the one pair of them, and the listing does
/// not look at every pair of the pile: its looks stay a small multiple of what may be recorded.
#[test]
fn listing_the_sides_of_a_pile_of_distances_between_two_points_does_not_scan_every_pair() {
    let mut sk = Sketch::new();
    let a = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let p = sk.add_point(Vec2::new(5.0, 0.0), None).unwrap();
    for i in 0..400 {
        sk.add_constraint(ConstraintKind::Distance { p, q: a, value: 5.0 + i as f64 * 1e-6 }, None).unwrap();
    }
    assert!(sk.constraints.len() >= 400, "the pile is all there: {}", sk.constraints.len());
    follow_override::take_scans();
    soft_sides_of(&sk);
    let scans = follow_override::take_scans();
    assert!(scans <= 4 * 256, "{scans} looks at a pile of 400 distances between two points");
}

/// Points all at a distance from every other (no turn to record between any two, they are joined)
/// make a great many pairs and no sides: the listing still takes only so many looks.
#[test]
fn listing_the_sides_of_points_all_dimensioned_to_one_another_takes_a_bounded_number_of_looks() {
    let mut sk = Sketch::new();
    let pts: Vec<usize> = (0..60).map(|i| sk.add_point(Vec2::new(i as f64, (i * i % 7) as f64), None).unwrap()).collect();
    for (i, &p) in pts.iter().enumerate() {
        for &q in &pts[i + 1..] {
            sk.add_constraint(ConstraintKind::Distance { p, q, value: 3.0 + (p * 100 + q) as f64 * 1e-3 }, None).unwrap();
        }
    }
    follow_override::take_scans();
    soft_sides_of(&sk);
    let scans = follow_override::take_scans();
    assert!(scans <= 8 * 256 + 1, "{scans} looks at 1770 dimensions between 60 points");
}

/// Rule 3 and rule 8 at small sizes (Soren's tiny steps): P slides along a line through Q (a miss
/// of exactly none), so the line passes zero length. From 0.001 and from 0.016 to the same on the
/// other side, the line turns and R stays where it was (main swings it to the mirror place). Smaller
/// steps (0.0002) keep today's way, inside the bar, and are not tested.
#[test]
fn a_line_that_passes_zero_in_a_tiny_step_turns_and_its_point_stays() {
    for size in [16.0, 0.016, 0.001] {
        for sign in [1.0, -1.0] {
            let (from, to) = (sign * size, -sign * size);
            let mut sk = Sketch::new();
            let (l, r, k) = add_near_miss(&mut sk, Vec2::new(0.0, 0.0), from, 0.0);
            assert!(solve(&mut sk).ok());
            let (before, name) = (sk.points[r].pos, format!("{} turned round; check the sketch", sk.curves[l].id));
            let old = sk.driving_values();
            sk.constraints[k].kind.set_value(100.0 + to);
            let rep = solve_after_value_edit(&mut sk, &old);
            let at = sk.points[r].pos;
            assert!(rep.keeps_orientation() && at.dist(before) < 1e-5, "P from {from} to {to}: R at {at:?}, stays at {before:?}; {rep:?}");
            assert!(rep.turned.contains(&name), "P from {from} to {to}: {:?}", rep.turned);
        }
    }
}

/// Rule 8: the reach test's middle must keep the sides the walk records, as the two ends do.
/// A small edit that turns nothing reaches its values by the straight way with its own signs, and
/// not with any one of them turned over (the middle shows the turned side as lost).
#[test]
fn the_middle_of_a_reach_keeps_the_recorded_sides() {
    let (mut sk, _, k) = tangent_through_zero(10.0);
    assert!(solve(&mut sk).ok());
    let before = sk.clone();
    let old = sk.driving_values();
    sk.constraints[k].kind.set_value(10.5);
    let rep = solve_after_value_edit(&mut sk, &old);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(reach_probe(&before, &sk, false), Some(true), "its own signs are kept in the middle");
    assert_eq!(reach_probe(&before, &sk, true), Some(false), "a side turned over is not kept in the middle");
}

/// A line that is exactly nothing at a step of the walk is taken beside it: P goes from 16 to -16
/// and the line is of no length at the halfway step, then turns and R stays.
#[test]
fn a_line_of_no_length_at_a_step_of_the_walk_is_taken_beside_it() {
    for sign in [1.0, -1.0] {
        let (from, to) = (sign * 16.0, -sign * 16.0);
        let mut sk = Sketch::new();
        let (l, r, k) = add_near_miss(&mut sk, Vec2::new(0.0, 0.0), from, 0.0);
        assert!(solve(&mut sk).ok());
        let (before, name) = (sk.points[r].pos, format!("{} turned round; check the sketch", sk.curves[l].id));
        let old = sk.driving_values();
        sk.constraints[k].kind.set_value(100.0 + to);
        let rep = solve_after_value_edit(&mut sk, &old);
        let at = sk.points[r].pos;
        assert!(rep.keeps_orientation() && at.dist(before) < 1e-5, "P from {from} to {to}: R at {at:?}, stays at {before:?}; {rep:?}");
        assert!(rep.turned.contains(&name), "P from {from} to {to}: {:?}", rep.turned);
    }
}

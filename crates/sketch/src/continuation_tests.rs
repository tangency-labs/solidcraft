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
use crate::solver::{DrivingValues, edit_work_override, lm_work, solve, solve_after_value_edit};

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
                    let (st, ct) = theta.det_sin_cos();
                    let rot = |q: Vec2| Vec2::new(q.x * ct - q.y * st, q.x * st + q.y * ct);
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
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut rng = Lcg(seed);
    let cases: Vec<(Sketch, DrivingValues)> = (0..n).map(|_| linkage(&mut rng, lo, hi, lines)).collect();
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |w| w.get()).min(cases.len().max(1));
    let partials: Vec<Count> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let next = &next;
            let cases = &cases;
            handles.push(scope.spawn(move || {
                let mut count = Count::default();
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    if idx >= cases.len() {
                        break;
                    }
                    let (sk, old) = &cases[idx];
                    let before = turns(sk);
                    let (mut jump, mut cont) = (sk.clone(), sk.clone());
                    let (a, b) = switch::without_differential(|| (solve(&mut jump), solve_after_value_edit(&mut cont, old)));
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
                    let new = distances(sk);
                    let old_vals: Vec<f64> = sk.constraints.iter().filter_map(|c| old.get(&c.id).copied()).collect();
                    if !feasible(&new, None, None) {
                        count.infeasible += 1;
                    } else if !feasible(&new, Some(before), None) {
                        count.only_mirrored += 1;
                    } else if let Some((t, last)) = fine_path(sk, &old_vals, &new)
                        && !feasible(&along(&old_vals, &new, t), Some(before), Some((&last, 1.0)))
                    {
                        count.branch_ends += 1;
                    } else {
                        count.unexplained.push((old_vals, new));
                    }
                }
                count
            }));
        }
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut total = Count::default();
    for part in partials {
        total.one_jump_failed += part.one_jump_failed;
        total.one_jump_folded += part.one_jump_folded;
        total.refused += part.refused;
        total.failed += part.failed;
        total.infeasible += part.infeasible;
        total.only_mirrored += part.only_mirrored;
        total.branch_ends += part.branch_ends;
        total.unexplained.extend(part.unexplained);
    }
    total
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

/// #39568: the edit above, and with it a ray turned from -170° to 170° beside a line fixed at
/// -20°. The steps take the ray through 0°, and what the driven angles between the two read there
/// must not decide which way round they read at the end.
#[test]
fn an_edit_solved_in_steps_reads_driven_angles_from_its_start() {
    let new = [54.0, 59.0, 72.0, 31.0, 78.0, 76.0, 33.0, 61.0, 82.0];
    let mut rng = Lcg(1);
    let (mut sk, _) = linkage(&mut rng, 1.0, 1.0, false);
    let from = Vec2::new(200.0, 0.0);
    let ray_at = |deg: f64| from + Vec2::from_angle(deg.to_radians()) * 30.0;
    let fixed = sk.add_line(from, ray_at(-20.0), None, None, None).unwrap();
    let ray = sk.add_line(from, ray_at(-170.0), None, None, None).unwrap();
    let ((f0, f1), (r0, _)) = (sk.curves[fixed].kind.ends().unwrap(), sk.curves[ray].kind.ends().unwrap());
    for p in [f0, f1, r0] {
        sk.points[p].fixed = true;
    }
    sk.add_constraint(ConstraintKind::Length { l: ray, value: 30.0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::LineAngle { l: ray, value: (-170.0_f64).to_radians() }, None).unwrap();
    let turned = sk.constraints.len() - 1;
    // An angle is the direction of `b` less that of `a`. From the fixed line to the ray:
    // -170 + 20 = -150, which is 210, at the start, 0 + 20 = 20 half way, 170 + 20 = 190 at the
    // end. It was asked for above half a turn and stays there.
    let above = sk.constraints.len();
    sk.add_constraint(ConstraintKind::Angle { a: fixed, b: ray, value: 210.0_f64.to_radians(), flip: false }, None).unwrap();
    // From the ray to the fixed line: -20 + 170 = 150 at the start, -20 - 0 = -20, which is 340,
    // half way, -20 - 170 = -190, which is 170, at the end. Its lines keep their order.
    let below = sk.constraints.len();
    sk.add_constraint(ConstraintKind::Angle { a: ray, b: fixed, value: 150.0_f64.to_radians(), flip: false }, None).unwrap();
    for c in [above, below] {
        sk.constraints[c].driven = true;
    }
    let old = sk.driving_values();
    set_distances(&mut sk, &new);
    sk.constraints[turned].kind.set_value(170.0_f64.to_radians());
    let mut jump = sk.clone();
    assert!(!switch::without_differential(|| solve(&mut jump)).ok());
    let mut edit = sk.clone();
    let report = switch::without_differential(|| solve_after_value_edit(&mut edit, &old));
    assert!(report.keeps_orientation(), "{report:?}");
    for (c, lines, want) in [(above, (fixed, ray), 190.0), (below, (ray, fixed), 170.0)] {
        let ConstraintKind::Angle { a, b, value, .. } = edit.constraints[c].kind else { panic!("not an angle") };
        assert_eq!((a, b), lines, "{want}");
        assert!((value.to_degrees() - want).abs() < 1e-5, "{} for {want}", value.to_degrees());
    }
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

/// A profile with a bevel of `c` at each end of its top line, held by lengths alone (#41635): the
/// sketch at the length `from` with the values for `to`, and the values it is solved for. With
/// `apart` each line has end points of its own, held coincident.
fn beveled(r: f64, c: f64, from: f64, to: f64, apart: bool) -> (Sketch, DrivingValues) {
    let at = |l: f64| [(0.0, 0.0), (0.0, r - c), (c, r), (c + l, r), (l + 2.0 * c, r - c), (l + 2.0 * c, 0.0)].map(|(x, y)| Vec2::new(x, y));
    let corners = at(from);
    let mut sk = Sketch::new();
    let shared = corners.map(|p| sk.add_point(p, None).unwrap());
    sk.add_constraint(ConstraintKind::Fix { p: shared[0] }, None).unwrap();
    let lines: Vec<usize> = (0..6)
        .map(|i| {
            let (a, b) = (i, (i + 1) % 6);
            if !apart {
                return sk.add_line_pts(shared[a], shared[b], None).unwrap();
            }
            let l = sk.add_line(corners[a], corners[b], None, None, None).unwrap();
            let (p, q) = sk.curves[l].kind.ends().unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p, q: shared[a] }, None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: q, q: shared[b] }, None).unwrap();
            l
        })
        .collect();
    for (i, upright) in [(0, true), (2, false), (4, true), (5, false)] {
        let l = lines[i];
        sk.add_constraint(if upright { ConstraintKind::Vertical { l } } else { ConstraintKind::Horizontal { l } }, None).unwrap();
    }
    for (i, &l) in lines.iter().enumerate() {
        sk.add_constraint(ConstraintKind::Length { l, value: corners[i].dist(corners[(i + 1) % 6]) }, None).unwrap();
    }
    let old = sk.driving_values();
    for (i, value) in [(2, to), (5, to + 2.0 * c)] {
        let l = lines[i];
        let dimension = sk.constraints.iter_mut().find(|x| matches!(x.kind, ConstraintKind::Length { l: of, .. } if of == l)).unwrap();
        dimension.kind.set_value(value);
    }
    (sk, old)
}

/// #41635: the top line made shorter or longer in one edit, with the bottom line following: the
/// corners are where the lengths put them with both bevels leaning out, worked out by hand.
#[test]
fn a_dimensioned_bevel_at_each_end_keeps_its_side_when_the_line_between_changes() {
    for apart in [false, true] {
        for (r, c, from, to) in [
            (30.0, 5.0, 50.0, 40.0),
            (30.0, 5.0, 50.0, 25.0),
            (40.0, 8.0, 80.0, 40.0),
            (40.0, 8.0, 80.0, 20.0),
            (40.0, 8.0, 80.0, 1.0),
            (40.0, 0.5, 80.0, 20.0),
            (300.0, 5.0, 400.0, 60.0),
            (40.0, 8.0, 80.0, 160.0),
        ] {
            let case = format!("apart {apart}, r {r}, c {c}, {from} to {to}");
            let (mut sk, old) = beveled(r, c, from, to, apart);
            let report = solve_after_value_edit(&mut sk, &old);
            assert!(report.keeps_orientation() && report.fully_constrained(), "{case}: {report:?}");
            let want = [(0.0, 0.0), (0.0, r - c), (c, r), (c + to, r), (to + 2.0 * c, r - c), (to + 2.0 * c, 0.0)];
            for (i, (x, y)) in want.into_iter().enumerate() {
                let at = sk.points[i + 1].pos;
                assert!(at.dist(Vec2::new(x, y)) < 1e-6, "{case}: corner {i} at {at:?}, not ({x}, {y})");
            }
        }
    }
}

/// #41635: the same with the bevels made longer as well, which moves the top line along a curve: the
/// bevels are 8 wide and 17 long, so 15 high (8, 15, 17), on sides 32 high.
#[test]
fn longer_bevels_beside_a_shorter_line_keep_their_side() {
    let (mut sk, old) = beveled(40.0, 8.0, 80.0, 40.0, false);
    for c in &mut sk.constraints {
        if matches!(c.kind, ConstraintKind::Length { value, .. } if (value - 128f64.sqrt()).abs() < 1e-9) {
            c.kind.set_value(17.0);
        }
    }
    let report = solve_after_value_edit(&mut sk, &old);
    assert!(report.keeps_orientation() && report.fully_constrained(), "{report:?}");
    for (i, (x, y)) in [(0.0, 0.0), (0.0, 32.0), (8.0, 47.0), (48.0, 47.0), (56.0, 32.0), (56.0, 0.0)].into_iter().enumerate() {
        let at = sk.points[i + 1].pos;
        assert!(at.dist(Vec2::new(x, y)) < 1e-6, "corner {i} at {at:?}, not ({x}, {y})");
    }
}

/// An edit that has to turn a corner still does: a step down in a profile whose right side grows
/// past the left one becomes a step up.
#[test]
fn a_corner_that_has_to_turn_over_still_turns() {
    let mut sk = Sketch::new();
    let corners = [(0.0, 0.0), (0.0, 20.0), (10.0, 20.0), (10.0, 12.0), (30.0, 12.0), (30.0, 0.0)].map(|(x, y)| Vec2::new(x, y));
    let points = corners.map(|p| sk.add_point(p, None).unwrap());
    sk.add_constraint(ConstraintKind::Fix { p: points[0] }, None).unwrap();
    let lines: Vec<usize> = (0..6).map(|i| sk.add_line_pts(points[i], points[(i + 1) % 6], None).unwrap()).collect();
    for (i, &l) in lines.iter().enumerate() {
        sk.add_constraint(if i % 2 == 0 { ConstraintKind::Vertical { l } } else { ConstraintKind::Horizontal { l } }, None).unwrap();
    }
    for (i, value) in [(0, 20.0), (1, 10.0), (4, 12.0), (5, 30.0)] {
        sk.add_constraint(ConstraintKind::Length { l: lines[i], value }, None).unwrap();
    }
    let old = sk.driving_values();
    let right = sk.constraints.iter_mut().find(|x| matches!(x.kind, ConstraintKind::Length { l, .. } if l == lines[4])).unwrap();
    right.kind.set_value(28.0);
    let report = solve_after_value_edit(&mut sk, &old);
    assert!(report.keeps_orientation(), "{report:?}");
    for (i, (x, y)) in [(0.0, 0.0), (0.0, 20.0), (10.0, 20.0), (10.0, 28.0), (30.0, 28.0), (30.0, 0.0)].into_iter().enumerate() {
        let at = sk.points[i + 1].pos;
        assert!(at.dist(Vec2::new(x, y)) < 1e-6, "corner {i} at {at:?}, not ({x}, {y})");
    }
}

/// A line from `a`, whose place two dimensions set, through the fixed point (150, 40) to the fixed
/// upright line x = 170, solved with `a` at (`x`, 120); its midpoint too. The line is upright at
/// x = 150, where its end leaves through infinity (#29608).
fn held_through_a_point(x: f64) -> Sketch {
    let mut sk = Sketch::new();
    let fixed = [(0.0, 0.0), (150.0, 40.0), (170.0, 0.0), (170.0, 50.0)].map(|(x, y)| {
        let p = sk.add_point(Vec2::new(x, y), None).unwrap();
        sk.add_constraint(ConstraintKind::Fix { p }, None).unwrap();
        p
    });
    let upright = sk.add_line_pts(fixed[2], fixed[3], None).unwrap();
    let a = Vec2::new(x, 120.0);
    let e = Vec2::new(170.0, far_end(x));
    let (pa, pe) = (sk.add_point(a, None).unwrap(), sk.add_point(e, None).unwrap());
    let line = sk.add_line_pts(pa, pe, None).unwrap();
    let middle = sk.add_point((a + e) * 0.5, None).unwrap();
    for k in [
        ConstraintKind::DistanceY { p: fixed[0], q: pa, value: 120.0 },
        ConstraintKind::DistanceX { p: fixed[0], q: pa, value: x },
        ConstraintKind::PointOnCurve { p: fixed[1], c: line },
        ConstraintKind::PointOnCurve { p: pe, c: upright },
        ConstraintKind::Midpoint { p: middle, l: line },
    ] {
        sk.add_constraint(k, None).unwrap();
    }
    sk
}

/// Where that line meets x = 170: (150, 40) and (`x`, 120) are on it.
fn far_end(x: f64) -> f64 {
    40.0 + 80.0 * 20.0 / (x - 150.0)
}

#[test]
fn a_line_end_far_away_comes_back() {
    // From ends up to 160 m away, on either side of where the lines are parallel, to values on
    // both sides, a small step and a large one.
    for from in [130.0, 149.0, 149.99, 150.01, 151.0, 190.0] {
        for to in [100.0, 130.0, 148.0, 152.0, 175.0, 230.0] {
            let mut sk = held_through_a_point(from);
            assert!(solve(&mut sk).ok(), "{from}");
            let old = sk.driving_values();
            for c in &mut sk.constraints {
                if matches!(c.kind, ConstraintKind::DistanceX { .. }) {
                    c.kind.set_value(to);
                }
            }
            let report = solve_after_value_edit(&mut sk, &old);
            assert!(report.keeps_orientation(), "{from} to {to}: {report:?}");
            let end = sk.points.iter().map(|p| p.pos).find(|p| (p.x - 170.0).abs() < 1e-6 && (p.y - far_end(to)).abs() < 1e-6);
            assert!(end.is_some(), "{from} to {to}: the end is not at {}: {:?}", far_end(to), sk.points);
        }
    }
}

/// A level line from the origin into an arc of radius 10, and that into an arc of radius 30
/// turning the same way, both joints tangent; the line's length and the far end (30, 35) are
/// dimensioned. Solved for a length of 30, with the line, the arcs and the length's constraint.
fn line_into_two_arcs() -> (Sketch, [usize; 3], usize) {
    let mut sk = Sketch::new();
    let line = sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Some(0), None, None).unwrap();
    let (_, line_end) = sk.curves[line].kind.ends().unwrap();
    let small = sk.add_arc(Vec2::new(30.0, 10.0), Vec2::new(30.0, 0.0), Vec2::new(40.0, 10.0), [None, Some(line_end), None], None).unwrap();
    let (_, joint) = sk.curves[small].kind.ends().unwrap();
    let large = sk.add_arc(Vec2::new(10.0, 10.0), Vec2::new(40.0, 10.0), Vec2::new(26.2091, 35.2441), [None, Some(joint), None], None).unwrap();
    let (_, far) = sk.curves[large].kind.ends().unwrap();
    sk.add_constraint(ConstraintKind::Horizontal { l: line }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: line, b: small }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: small, b: large }, None).unwrap();
    sk.add_constraint(ConstraintKind::Radius { c: small, value: 10.0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::Radius { c: large, value: 30.0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::DistanceX { p: 0, q: far, value: 30.0 }, None).unwrap();
    sk.add_constraint(ConstraintKind::DistanceY { p: 0, q: far, value: 35.0 }, None).unwrap();
    let length = sk.constraints.len();
    sk.add_constraint(ConstraintKind::Length { l: line, value: 30.0 }, None).unwrap();
    let report = switch::without_differential(|| solve(&mut sk));
    assert!(report.ok(), "{report:?}");
    (sk, [line, small, large], length)
}

fn arc_centre(sk: &Sketch, arc: usize) -> Vec2 {
    let CurveKind::Arc { c, .. } = sk.curves[arc].kind else { panic!("an arc") };
    sk.points[c].pos
}

/// #39655: an arc of radius 10 runs smoothly into one of radius 30 turning the same way where the
/// centres are 30 - 10 = 20 apart; 30 + 10 = 40 apart, the second doubles back at the joint. One
/// large change of the line's length went to the second solution, the same change in steps did not.
#[test]
fn two_tangent_arcs_stay_smooth_through_a_large_edit_and_come_back() {
    for length in [20.0, 15.0, 12.0, 10.0, 8.0, 5.0] {
        let (mut sk, [_, small, large], k) = line_into_two_arcs();
        let drawn: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
        for value in [length, 30.0] {
            let old = sk.driving_values();
            sk.constraints[k].kind.set_value(value);
            let report = switch::without_differential(|| solve_after_value_edit(&mut sk, &old));
            assert!(report.keeps_orientation(), "{length}, {value}: {report:?}");
            let centre = arc_centre(&sk, small);
            assert!(centre.dist(Vec2::new(value, 10.0)) < 1e-6, "{length}, {value}: {centre:?}");
            let apart = centre.dist(arc_centre(&sk, large));
            assert!((apart - 20.0).abs() < 1e-6, "{length}, {value}: the centres are {apart} apart");
        }
        for (p, was) in sk.points.iter().zip(&drawn) {
            assert!(p.pos.dist(*was) < 1e-6, "{length}: {} is at {:?}, was at {was:?}", p.id, p.pos);
        }
    }
}

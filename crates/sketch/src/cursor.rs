//! Feasible cursor motion: optimize only within the design Jacobian's null space, then
//! retract to the constraint manifold. Mouse error never competes with design residuals.
use super::{
    ACCEPT, Hold, Layout, State, TOL, build_blocks, columns, initial_x, layout, lm_capped_with_budget, local_system, max_abs, points_on_curves,
    residual_work, system, within_budget,
};
use crate::{
    Budget, CurveKind, Sketch,
    linalg::{Mat, rref},
    union_find::{find, union},
};
use cad_geom::det::DetMath;
use cad_values::Vec2;
use solidcraft_geom::prelude::*;

const MAX_VARIABLES: usize = 400;
const MAX_STEPS: usize = 96;
const CORRECTION_ITERS: usize = 16;
const TOTAL_CORRECTION_ITERS: usize = 256;
/// Pivot tolerance of the null space, on the Jacobian equilibrated to unit rows and columns.
/// Redundant constraints (a parallelogram held both parallel and equal on each pair of sides)
/// are dependent only at an exact solution; a pose corrected to `TOL` leaves their rows
/// independent by about that much, and a tighter tolerance counts that as rank and finds no
/// freedom (#4585). The solver's rank analysis, which reports the sketch's degrees of freedom,
/// uses 1e-7 too.
const NULL_SPACE_TOL: f64 = 1e-7;

/// Move a point toward `target` using freedom left by the design constraints. `max_step`
/// bounds the full variable displacement before constraint correction; `valid` can reject
/// a corrected candidate (for example, an arc crossing its own start). Only feasible,
/// cursor-improving candidates are committed. False leaves the sketch unchanged when the
/// input is unsolved, invalid or outside the dense-work limit. Work is bounded; true may
/// retain the best feasible pose when the iteration or optional shared frame-work budget is
/// exhausted. The work budget includes Jacobian, null-space and LM arithmetic, not wall time.
pub fn move_point_towards(
    sk: &mut Sketch,
    point: usize,
    target: Vec2,
    max_step: f64,
    budget: Option<&mut Budget>,
    valid: impl Fn(&Sketch, &Sketch) -> bool,
) -> bool {
    move_cursor_towards(sk, &[(point, Vec2::X)], target, max_step, budget, |a, b, _| valid(a, b), None)
}

/// Move a grabbed position attached to a line toward the cursor. `grab.x` is its fraction
/// along the line (0 at its start, 1 at its end); `grab.y` is the signed perpendicular offset,
/// also divided by the line's length. The offset rotates and scales with the line.
/// The line may rotate: its endpoints are not independently pinned to a translation.
/// Feasibility, work limits and the return value have the same meaning as [`move_point_towards`].
pub fn move_line_towards(
    sk: &mut Sketch,
    line: usize,
    grab: Vec2,
    target: Vec2,
    max_step: f64,
    budget: Option<&mut Budget>,
    valid: impl Fn(&Sketch, &Sketch) -> bool,
) -> bool {
    let Some(pair) = line_axes(sk, line, grab) else { return false };
    move_cursor_towards(sk, &pair, target, max_step, budget, |a, b, _| valid(a, b), None)
}

fn line_axes(sk: &Sketch, line: usize, grab: Vec2) -> Option<[(usize, Vec2); 2]> {
    if !grab.is_finite() {
        return None;
    }
    let CurveKind::Line { a, b } = &sk.curves.get(line)?.kind else { return None };
    let (pa, pb) = (sk.point(*a)?, sk.point(*b)?);
    let d = pb - pa;
    if !(d.len2() > 1e-18 && crate::model::in_range(pa + weighted(d, grab))) {
        return None;
    }
    Some([(*a, Vec2::new(1.0 - grab.x, -grab.y)), (*b, grab)])
}

/// A single material point of a linkage. Line coordinates are as in [`move_line_towards`].
pub enum LinkageGrip {
    Point(usize),
    Line { line: usize, grab: Vec2 },
}

/// Try a live step along a single remaining freedom. Use the previous solution only
/// to suggest coordinates to hold constant. Check the reduced tangent at each step
/// and every constraint before accepting the new pose. The caller must
/// provide the report for this sketch. `None` leaves it unchanged. The probe
/// limit is `max_step`. A finite `physical_step` bounds longer predictions.
/// On success return the indices of equal lines that stopped further motion
/// at the length floor. An ordinary successful drag returns an empty list.
/// The validator's third argument lists lines already rejected at the
/// length floor. Such trials can explain a stop but are never accepted.
pub fn move_linkage_towards(
    sk: &mut Sketch,
    grip: LinkageGrip,
    report: &super::SolveReport,
    target: Vec2,
    max_step: f64,
    physical_step: f64,
    budget: &mut Budget,
    valid: impl Fn(&Sketch, &Sketch, &[usize]) -> bool,
) -> Option<Vec<usize>> {
    if super::cancelled()
        || !report.ok()
        || report.dof != 1
        || report.sliding != 0
        || report.point_determined.len() != sk.points.len()
        || report.curve_determined.len() != sk.curves.len()
    {
        return None;
    }
    let points = report.point_determined.iter().enumerate().filter_map(|(i, &yes)| yes.then_some(i)).collect();
    let radii = sk
        .curves
        .iter()
        .zip(&report.curve_determined)
        .enumerate()
        .filter_map(|(i, (c, &yes))| (yes && matches!(c.kind, CurveKind::Circle { .. } | CurveKind::Ellipse { .. })).then_some(i))
        .collect();
    let hold = Hold { points, radii };
    let pair;
    let axes: &[(usize, Vec2)] = match grip {
        LinkageGrip::Point(p) => &[(p, Vec2::X)],
        LinkageGrip::Line { line, grab } => {
            let weights = line_axes(sk, line, grab)?;
            pair = weights;
            &pair
        }
    };
    let mut limit = Vec::new();
    let linkage = Linkage { hold: &hold, physical_step, limit: &mut limit };
    move_cursor_towards(sk, axes, target, max_step, Some(budget), valid, Some(linkage)).then_some(limit)
}

struct Linkage<'a> {
    hold: &'a Hold,
    physical_step: f64,
    limit: &'a mut Vec<usize>,
}

// Both callers' endpoint weights sum to (1, 0): translating the anchors translates the grab.
fn move_cursor_towards(
    sk: &mut Sketch,
    points: &[(usize, Vec2)],
    target: Vec2,
    max_step: f64,
    mut budget: Option<&mut Budget>,
    valid: impl Fn(&Sketch, &Sketch, &[usize]) -> bool,
    mut linkage: Option<Linkage<'_>>,
) -> bool {
    let (hold, prediction) = linkage.as_ref().map_or((None, max_step), |l| (Some(l.hold), l.physical_step));
    let setup_work = sk.points.len().saturating_add(sk.curves.len()).saturating_add(sk.constraints.len()).max(1);
    if !within_budget(&mut budget, setup_work) {
        return false;
    }
    if !crate::model::in_range(target) || !max_step.is_finite() || max_step <= 0.0 || !in_range(sk) {
        return false;
    }
    let problem = sk.clone();
    let lay = layout(&problem, hold.unwrap_or(&Hold::default()));
    let active: Vec<_> =
        points.iter().filter(|(_, w)| w.x != 0.0 || w.y != 0.0).filter_map(|(p, w)| Some((lay.pvar.get(*p).copied().flatten()?, *w))).collect();
    let Some(&(px, _)) = active.first() else { return false };
    let (blocks, _) = build_blocks(&problem, &lay, &points_on_curves(&problem));
    let mut parent: Vec<usize> = (0..lay.n).collect();
    for &(v, _) in &active {
        union(&mut parent, px, v);
        union(&mut parent, px, v + 1);
    }
    for (_, vars) in &blocks {
        if let Some(&first) = vars.first() {
            for &v in vars.iter().skip(1) {
                union(&mut parent, first, v);
            }
        }
    }
    let root = find(&mut parent, px);
    let vars: Vec<usize> = (0..lay.n).filter(|v| find(&mut parent, *v) == root).collect();
    if vars.len() > MAX_VARIABLES {
        return false;
    }
    let sub: Vec<_> =
        blocks.iter().filter(|(_, v)| v.iter().any(|i| vars.binary_search(i).is_ok())).map(|(b, v)| (super::copy_block(b), v.clone())).collect();
    // Reserve both initial and final all-block validation before starting cursor work.
    // An exhausted search can then keep its best feasible pose, including unrelated blocks.
    if !within_budget(&mut budget, residual_work(&lay, &blocks).saturating_mul(2)) {
        return false;
    }
    let mut x = initial_x(&problem, &lay);
    let initial_residual = max_abs(&system(&problem, &lay, &blocks, &mut x, false).0);
    if initial_residual >= ACCEPT {
        return false;
    }
    let mut col = vec![usize::MAX; lay.n];
    columns(&mut col, &vars, &vars);
    let axes: Vec<_> = active.iter().filter_map(|(v, w)| Some((vars.binary_search(v).ok()?, *w))).collect();
    let position = |x: &[f64]| {
        let state = State { sk: &problem, lay: &lay, x };
        // Relative coordinates avoid cancellation when a small line is far from the origin.
        let base = points.first().map_or(Vec2::ZERO, |(p, _)| state.p(*p));
        points.iter().fold(base, |at, (p, w)| at + weighted(state.p(*p) - base, *w))
    };
    // A grab near a pivot can move less than the linkage. Allow four times
    // the cursor distance for prediction, subject to driving dimensions.
    let prediction = if prediction.is_finite() { prediction.min(4.0 * target.dist(position(&x)).max(max_step)).max(max_step) } else { max_step };
    // Equal lengths can vary together. Bound their change locally rather
    // than applying the shortest one to the motion of the entire linkage.
    let mut equal = Vec::new();
    if hold.is_some() {
        for (block, _) in &sub {
            if let super::Block::User(_, crate::ConstraintKind::Equal { a, b }) = block {
                for &line in [a, b] {
                    if let Some(CurveKind::Line { a, b }) = problem.curves.get(line).map(|c| &c.kind) {
                        equal.push((line, (*a, *b)));
                    }
                }
            }
        }
    }
    let vector = |sk: &Sketch, (a, b): (usize, usize)| sk.point(b).unwrap_or_default() - sk.point(a).unwrap_or_default();
    // Keep a direction at the engine's 1 µm collapse threshold.
    const MIN_EQUAL_LENGTH: f64 = 1e-3;
    let mut handled = false;
    let mut best = problem.clone();
    let mut spent = 0;
    // Held feasibility solves accept up to ACCEPT. A tiny, nearly feasible hard pin can
    // precede a failed step; refine it before constructing a tangent, rather than losing
    // the cursor objective just because the previous pose is between TOL and ACCEPT.
    // An ill-conditioned sketch (a near-zero-length construction line makes its angle row
    // unsolvable to TOL, #7635) stalls that refinement between TOL and ACCEPT. The solver
    // itself calls such a pose solved, so the cursor keeps working from it and accepts its
    // corrected trials at the same tolerance the final validation uses.
    let mut trial_tol = TOL;
    if initial_residual >= TOL {
        let Some((its, residual)) = lm_capped_with_budget(&problem, &lay, &sub, &vars, &mut x, &col, CORRECTION_ITERS, budget.as_deref_mut()) else {
            return false;
        };
        spent += its.max(1);
        if residual >= ACCEPT {
            return false;
        }
        if residual >= TOL {
            trial_tol = ACCEPT;
        }
        apply(&mut best, &lay, &x);
        if !in_range(&best) || !valid(&problem, &best, &[]) {
            return false;
        }
    }
    let mut origin = None;
    let mut steps = 0;
    let mut gain = 1.0_f64;
    for _ in 0..MAX_STEPS {
        let at = position(&x);
        let error = target - at;
        if (error.len() < 1e-7 && (hold.is_none() || steps > 0)) || spent >= TOTAL_CORRECTION_ITERS {
            break;
        }
        let n = vars.len();
        let jacobian_work = residual_work(&lay, &sub).saturating_mul(n.saturating_mul(2).saturating_add(1));
        if !within_budget(&mut budget, jacobian_work) {
            break;
        }
        let (residual, j, _) = local_system(&problem, &lay, &sub, &mut x, &col, n);
        if hold.is_some() {
            origin.get_or_insert(residual);
        }
        let Some((z, corrector)) = null_space(j, &mut budget, hold.is_some()) else { break };
        if z.is_empty() {
            break;
        }
        let mut direction = target_step(&z, &axes, error);
        let old_cost = error.dot(error);
        let minimum_gain = 1e-14 * old_cost.max(1.0);
        // At the closest point, an ordinary hard pin can force a small
        // off-path error into the design. Still probe both directions below:
        // a circle's farthest point is stationary too.
        let stationary = hold.is_some()
            && z.first().is_some_and(|q| {
                let axis = cursor_direction(q, &axes);
                let projected = cursor_direction(&direction, &axes);
                axis.len2() > 1e-12 && projected.len2() <= minimum_gain
            });
        let norm = length(&direction);
        // Adapt to curvature of the reachable locus. Inside a circle the Gauss-Newton
        // cursor step can be arbitrarily small although useful freedom remains.
        let mut scale = if norm > 0.0 { gain.min(prediction / norm) } else { gain };
        if !equal.is_empty() {
            if !within_budget(&mut budget, equal.len().saturating_mul(16)) {
                break;
            }
            let delta = |p: usize| {
                let Some(i) = lay.pvar.get(p).copied().flatten().and_then(|v| col.get(v)).copied().filter(|&i| i < n) else {
                    return Vec2::ZERO;
                };
                Vec2::new(direction.get(i).copied().unwrap_or_default(), direction.get(i + 1).copied().unwrap_or_default())
            };
            for &(_, (a, b)) in &equal {
                let change = (delta(b) - delta(a)).len();
                // Predict at most 20% to leave room for correction up to 25%.
                if change > 0.0 {
                    scale = scale.min(0.20 * vector(&best, (a, b)).len() / change);
                }
            }
        }
        for v in &mut direction {
            *v *= scale;
        }
        let mut directions = vec![(direction, false)];
        // A cursor across a circular locus has (nearly) zero first derivative at the
        // farthest point. If line search stalls, probe both tangent directions. Testing
        // only an exactly zero gradient would strand reversed drags after rounding.
        let influence = |v: &&Vec<f64>| cursor_direction(v, &axes).len();
        let mut probes: Vec<_> = z.iter().collect();
        probes.sort_by(|a, b| influence(b).total_cmp(&influence(a)));
        for v in probes.into_iter().take(2) {
            directions.push((v.iter().map(|x| x * max_step).collect(), true));
            directions.push((v.iter().map(|x| -x * max_step).collect(), true));
        }
        let mut accepted = None;
        // Evidence belongs to this search only. A successful backtrack
        // discards it, even if the next iteration runs out of work.
        let mut blocked = Vec::new();
        'search: for (direction, probe) in directions {
            if length(&direction) < 1e-12 {
                continue;
            }
            for backtrack in 0..if probe { 1 } else { 8 } {
                if spent >= TOTAL_CORRECTION_ITERS {
                    break 'search;
                }
                let alpha = 0.5_f64.det_powi(backtrack);
                let mut trial = x.clone();
                for (&v, d) in vars.iter().zip(&direction) {
                    if let Some(t) = trial.get_mut(v) {
                        *t += alpha * d;
                    }
                }
                // A failed chord iteration leaves the predictor intact for LM.
                let quick = corrector.as_ref().and_then(|matrix| {
                    let eval = residual_work(&lay, &sub);
                    let bound = alpha * length(&direction) * 0.25;
                    retract(&mut spent, matrix, origin.as_deref()?, z.first()?, &vars, &mut trial, bound, trial_tol, &mut budget, eval, |v| {
                        system(&problem, &lay, &sub, v, false).0
                    })
                });
                let residual = if let Some(error) = quick {
                    error
                } else {
                    if hold.is_some() && (spent >= TOTAL_CORRECTION_ITERS || super::cancelled() || budget.as_ref().is_some_and(|b| b.exhausted())) {
                        break 'search;
                    }
                    // Only the chord correction bounds its displacement. Shorten
                    // a longer prediction before allowing LM to correct it.
                    if prediction > max_step && alpha * length(&direction) > max_step {
                        continue;
                    }
                    let Some((its, residual)) = lm_capped_with_budget(
                        &problem,
                        &lay,
                        &sub,
                        &vars,
                        &mut trial,
                        &col,
                        CORRECTION_ITERS.min(TOTAL_CORRECTION_ITERS - spent),
                        budget.as_deref_mut(),
                    ) else {
                        break 'search;
                    };
                    spent += its.max(1);
                    residual
                };
                if !(residual < trial_tol) {
                    if budget.as_ref().is_some_and(|b| b.exhausted()) {
                        break 'search;
                    }
                    continue;
                }
                let next = position(&trial);
                let cost = (target - next).dot(target - next);
                // The cursor itself must move. Retracting onto the constraints moves it by
                // rounding even along freedom that can't reach it (the far end of a line held only
                // by its direction): taking such a step for the rounding moved that end a whole
                // step, and step after step it walked away or collapsed its line to a point (#8944).
                if !cost.is_finite() || cost >= old_cost - minimum_gain || next.dist(at) < trial_tol {
                    continue;
                }
                if !within_budget(&mut budget, setup_work.saturating_mul(4)) {
                    break 'search;
                }
                let mut candidate = best.clone();
                apply(&mut candidate, &lay, &trial);
                let mut too_far = false;
                let mut short = Vec::new();
                for &(curve, line) in &equal {
                    let before = vector(&best, line);
                    let after = vector(&candidate, line);
                    if after.dist(before) > 0.25 * before.len() {
                        too_far = true;
                        break;
                    }
                    if after.len() < before.len().min(MIN_EQUAL_LENGTH) {
                        short.push(curve);
                    }
                }
                handled |= too_far || !short.is_empty();
                if too_far || !in_range(&candidate) || !valid(&best, &candidate, &short) {
                    continue;
                }
                if !short.is_empty() {
                    blocked = short;
                    continue;
                }
                accepted = Some((trial, candidate, ((if probe { 1.0 } else { scale }) * alpha * 1.5).clamp(1e-8, 1e8)));
                break 'search;
            }
        }
        let Some((next, candidate, next_gain)) = accepted else {
            if spent < TOTAL_CORRECTION_ITERS && !budget.as_ref().is_some_and(|b| b.exhausted()) {
                handled |= stationary;
                if !blocked.is_empty()
                    && let Some(l) = &mut linkage
                {
                    blocked.sort_unstable();
                    blocked.dedup();
                    *l.limit = blocked;
                }
            }
            break;
        };
        steps += 1;
        x = next;
        best = candidate;
        // In one dimension, recompute the projection at the new pose. Carrying
        // over a clipped gain makes short drags crawl, or overshoot and oscillate.
        gain = if hold.is_some() { 1.0 } else { next_gain };
    }
    if hold.is_some() {
        if super::cancelled() {
            return false;
        }
        // Keep the current pose at a limit or a settled projection.
        if steps == 0 {
            return handled;
        }
    }
    // Full constraint validation includes constant blocks and disconnected components.
    if max_abs(&system(&best, &lay, &blocks, &mut x, false).0) >= ACCEPT {
        return false;
    }
    // A long linkage with small steps can reach the iteration limit before
    // spending its work allowance. Signal the cut for a retry without
    // charging the steps twice. The engine also checks for actual motion.
    if hold.is_some()
        && (steps == MAX_STEPS || spent >= TOTAL_CORRECTION_ITERS)
        && position(&x).dist(target) >= 1e-7
        && let Some(budget) = budget
    {
        budget.charge(0, true);
    }
    super::refresh_driven_dimensions(&mut best);
    *sk = best;
    true
}

fn length(v: &[f64]) -> f64 {
    v.iter().map(|x| x * x).sum::<f64>().sqrt()
}

fn in_range(sk: &Sketch) -> bool {
    sk.points.iter().all(|p| crate::model::in_range(p.pos))
        && sk
            .curves
            .iter()
            .all(|c| !matches!(c.kind, CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. } if !crate::model::radius_in_range(r)))
}

fn null_space(j: Mat, budget: &mut Option<&mut Budget>, linkage: bool) -> Option<(Vec<Vec<f64>>, Option<Mat>)> {
    let n = j.cols;
    // Bound both dimensions before making the augmented matrix.
    if linkage && (n > 64 || j.rows > 96 || !j.data.iter().all(|x| x.is_finite())) {
        return None;
    }
    let width = if linkage { n + j.rows } else { n };
    // A pivot processes at most all rows and columns. A rectangular matrix has at
    // most as many pivots as its smaller dimension.
    let reduction_work = j.rows.saturating_mul(width).saturating_mul(j.rows.min(j.cols));
    if !within_budget(budget, reduction_work) {
        return None;
    }
    // Equilibrate before the rank analysis. A near-zero-length construction line makes its
    // angle row's entries on that line ~1e7 while the same row's entries on the line it
    // measures are ~1: per-row scaling alone hides those (physically meaningful) small
    // entries below the pivot tolerance, and the null space then lets the measured line
    // rotate freely (#7635). Scaling each column by its largest entry first brings the
    // row's entries onto one scale; the null vectors are mapped back afterwards.
    let mut col = vec![0.0_f64; j.cols];
    for (c, m) in col.iter_mut().enumerate() {
        for r in 0..j.rows {
            *m = m.max(j.get(r, c).abs());
        }
    }
    let inv: Vec<f64> = col.iter().map(|m| 1.0 / m.max(1.0)).collect();
    let mut a = Mat::zeros(j.rows, width);
    for r in 0..j.rows {
        let scale = (0..j.cols).map(|c| j.get(r, c).abs() * inv[c]).fold(0.0_f64, f64::max);
        if scale > 0.0 {
            if linkage {
                a.set(r, n + r, 1.0 / scale);
            }
            for (c, &ic) in inv.iter().enumerate() {
                a.set(r, c, j.get(r, c) * ic / scale);
            }
        }
    }
    let pivots = if linkage { crate::linalg::rref_with_rhs(&mut a, n, NULL_SPACE_TOL)? } else { rref(&mut a, NULL_SPACE_TOL) };
    if linkage && pivots.len() + 1 != n {
        return None;
    }
    // Only the free directions are orthogonalized. In a nearly determined sketch,
    // reserving work for a full basis could consume the frame before any motion.
    let free = n.saturating_sub(pivots.len());
    let basis_work = n.saturating_mul(free).saturating_mul(free);
    if !within_budget(budget, basis_work) {
        return None;
    }
    let mut z: Vec<Vec<f64>> = Vec::new();
    for free in (0..n).filter(|c| !pivots.contains(c)) {
        let mut v = vec![0.0; n];
        if let Some(x) = v.get_mut(free) {
            *x = 1.0;
        }
        for (row, &pivot) in pivots.iter().enumerate() {
            if let Some(x) = v.get_mut(pivot) {
                *x = -a.get(row, free);
            }
        }
        for (x, &ic) in v.iter_mut().zip(&inv) {
            *x *= ic;
        }
        for _ in 0..2 {
            for q in &z {
                let d: f64 = v.iter().zip(q).map(|(a, b)| a * b).sum();
                for (a, b) in v.iter_mut().zip(q) {
                    *a -= d * b;
                }
            }
        }
        let norm = length(&v);
        if norm.is_finite() && norm > 1e-10 {
            for x in &mut v {
                *x /= norm;
            }
            z.push(v);
        }
    }
    let corrector = if linkage {
        if z.len() != 1 || j.rows == 0 || !within_budget(budget, n * j.rows) {
            return None;
        }
        // The right block maps residuals to a particular solution in pivot
        // coordinates. Undo column scaling before removing tangential motion.
        let mut map = Mat::zeros(n, j.rows);
        for (r, &p) in pivots.iter().enumerate() {
            for c in 0..j.rows {
                map.set(p, c, -a.get(r, n + c) * inv.get(p)?);
            }
        }
        Some(map)
    } else {
        None
    };
    Some((z, corrector))
}

/// Modified Newton steps with the Jacobian of the predictor's starting pose.
/// Only publish a converged result. Otherwise LM starts from the original trial.
fn retract(
    spent: &mut usize,
    map: &Mat,
    origin: &[f64],
    tangent: &[f64],
    vars: &[usize],
    trial: &mut [f64],
    bound: f64,
    tol: f64,
    budget: &mut Option<&mut Budget>,
    eval: usize,
    residual: impl Fn(&mut [f64]) -> Vec<f64>,
) -> Option<f64> {
    let mut x = trial.to_vec();
    let mut last = f64::INFINITY;
    let mut distance = 0.0;
    if map.cols == 0 || map.cols != origin.len() {
        return None;
    }
    for i in 0..=6 {
        if *spent >= TOTAL_CORRECTION_ITERS || super::cancelled() || !within_budget(budget, eval.saturating_add(map.rows * (map.cols + 6))) {
            return None;
        }
        *spent += 1;
        let mut r = residual(&mut x);
        if r.len() != map.cols || !r.iter().all(|a| a.is_finite()) {
            return None;
        }
        let error = max_abs(&r);
        if error < tol {
            trial.copy_from_slice(&x);
            return Some(error);
        }
        if error >= last || i == 6 {
            return None;
        }
        last = error;
        // A redundant system can be solved within tolerance without having
        // an exact zero once the determined coordinates are held. Correct
        // only the change since the first pose. Test absolute errors above.
        for (v, base) in r.iter_mut().zip(origin) {
            *v -= base;
        }
        let mut delta: Vec<f64> = map.data.chunks_exact(map.cols).map(|row| row.iter().zip(&r).map(|(a, b)| a * b).sum()).collect();
        let along: f64 = delta.iter().zip(tangent).map(|(a, b)| a * b).sum();
        for (a, b) in delta.iter_mut().zip(tangent) {
            *a -= along * b;
        }
        distance += length(&delta);
        if !(distance <= bound) {
            return None;
        }
        for (&v, d) in vars.iter().zip(delta) {
            *x.get_mut(v)? += d;
        }
    }
    None
}

/// The second weight component multiplies a 90-degree rotation of the endpoint.
fn weighted(v: Vec2, w: Vec2) -> Vec2 {
    if w.y == 0.0 { v * w.x } else { Vec2::new(v.x * w.x - v.y * w.y, v.y * w.x + v.x * w.y) }
}

fn cursor_direction(v: &[f64], axes: &[(usize, Vec2)]) -> Vec2 {
    axes.iter().fold(Vec2::ZERO, |at, (i, w)| at + weighted(Vec2::new(v.get(*i).copied().unwrap_or(0.0), v.get(*i + 1).copied().unwrap_or(0.0)), *w))
}

fn target_step(z: &[Vec<f64>], axes: &[(usize, Vec2)], error: Vec2) -> Vec<f64> {
    let mut a = 0.0;
    let mut b = 0.0;
    let mut c = 0.0;
    for q in z {
        let Vec2 { x, y } = cursor_direction(q, axes);
        a += x * x;
        b += x * y;
        c += y * y;
    }
    let high = 0.5 * (a + c + (a - c).det_hypot(2.0 * b));
    let low = if high > 0.0 { (a * c - b * b).max(0.0) / high } else { 0.0 };
    let axis = if a >= c { Vec2::new(high - c, b) } else { Vec2::new(b, high - a) }.normalized().unwrap_or(if a >= c { Vec2::X } else { Vec2::Y });
    let other = Vec2::new(-axis.y, axis.x);
    let mut u = if high > 1e-12 { axis * (axis.dot(error) / high) } else { Vec2::ZERO };
    if low > high * 1e-8 {
        u += other * (other.dot(error) / low);
    }
    let mut step = vec![0.0; z.first().map_or(0, Vec::len)];
    for q in z {
        let d = cursor_direction(q, axes).dot(u);
        for (x, v) in step.iter_mut().zip(q) {
            *x += d * v;
        }
    }
    step
}

fn apply(sk: &mut Sketch, lay: &Layout, x: &[f64]) {
    for (i, p) in sk.points.iter_mut().enumerate() {
        if let Some(v) = lay.pvar.get(i).copied().flatten()
            && let (Some(a), Some(b)) = (x.get(v), x.get(v + 1))
        {
            p.pos = Vec2::new(*a, *b);
        }
    }
    for (i, c) in sk.curves.iter_mut().enumerate() {
        if let Some(v) = lay.rvar.get(i).copied().flatten()
            && let Some(value) = x.get(v)
            && let CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. } = &mut c.kind
        {
            *r = *value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConstraintKind, solve};

    #[test]
    fn translating_a_short_perpendicular_does_not_lock_a_slider() {
        for x in [0., 5000.] {
            let mut s = Sketch::new();
            let p = Vec2::new(x, 25.);
            let d = Vec2::new(0.6, 0.8);
            let a = s.add_point(p, None).unwrap();
            let b = s.add_point(p + d.perp() * 20., None).unwrap();
            let c = s.add_point(p + d * 20., None).unwrap();
            let q = s.add_point(p + d * 0.2, None).unwrap();
            for i in [a, b, c] {
                s.points[i].fixed = true;
            }
            let line = |s: &mut Sketch, r| s.add_line(p, s.point(r).unwrap(), Some(a), Some(r), None).unwrap();
            let upright = line(&mut s, b);
            let guide = line(&mut s, c);
            let short = line(&mut s, q);
            s.add_constraint(ConstraintKind::PointOnCurve { p: q, c: guide }, None).unwrap();
            s.add_constraint(ConstraintKind::Perpendicular { a: upright, b: short }, None).unwrap();
            let r = solve(&mut s);
            let target = p + d * 1.5;
            let ok = move_linkage_towards(&mut s, LinkageGrip::Point(q), &r, target, 0.3, 1., &mut Budget::frame(), |_, _, _| true);

            assert_eq!(r.dof, 1, "offset {x}");
            assert!(ok == Some(Vec::new()) && s.point(q).unwrap().dist(target) < 1e-7);
        }
    }
    #[test]
    fn equal_links_stop_before_collapse_and_extend_on_reversal() {
        let mut sk = Sketch::new();
        let mut lines = Vec::new();
        for y in [0., 10.] {
            let a = Vec2::new(0., y);
            let i = sk.add_point(a, None).unwrap();
            sk.points[i].fixed = true;
            let line = sk.add_line(a, a + Vec2::X * 0.1, Some(i), None, None).unwrap();
            sk.add_constraint(ConstraintKind::Horizontal { l: line }, None).unwrap();
            lines.push(line);
        }
        sk.add_constraint(ConstraintKind::Equal { a: lines[0], b: lines[1] }, None).unwrap();
        let p = sk.curves[lines[0]].kind.ends().unwrap().1;
        let report = solve(&mut sk);
        assert_eq!(report.dof, 1);
        for to in [-1., -1., 5.] {
            let mut budget = Budget::frame();
            let step = (sk.point(p).unwrap().x.abs() * 0.125).max(0.001);
            let ok = move_linkage_towards(&mut sk, LinkageGrip::Point(p), &report, Vec2::X * to, step, 1., &mut budget, |_, _, _| true);

            assert_eq!(ok.as_deref(), Some(if to < 0. { &lines[..] } else { &[] }));
            for &line in &lines {
                let end = sk.curves[line].kind.ends().unwrap().1;
                let x = sk.point(end).unwrap().x;
                if to < 0. {
                    assert!((0.001..0.002).contains(&x), "{x}");
                } else {
                    assert!((x - to).abs() < 1e-7, "{x}");
                }
            }
        }
    }

    #[test]
    fn a_linkage_step_checks_the_actual_freedom_and_commits_only_valid_motion() {
        let mut sk = Sketch::new();
        let p = sk.add_point(Vec2::new(10.0, 0.0), None).unwrap();
        sk.add_constraint(ConstraintKind::Distance { p: 0, q: p, value: 10.0 }, None).unwrap();
        let report = solve(&mut sk);
        assert_eq!(report.dof, 1);
        let attempt = |sk: &mut Sketch, budget: &mut Budget, allow| {
            move_linkage_towards(sk, LinkageGrip::Point(p), &report, Vec2::new(10.0, 2.0), 1.0, 1.0, budget, |_, _, _| allow).is_some()
        };
        let before = sk.clone();
        assert!(!attempt(&mut sk, &mut Budget::new(0), true));
        assert!(!attempt(&mut sk, &mut Budget::frame(), false));
        let token = crate::cancel::CancelToken::new();
        token.cancel();
        assert!(!crate::cancel::within(&token, || attempt(&mut sk, &mut Budget::frame(), true)));
        assert_eq!(sk, before);

        // A stale report cannot turn a two-dimensional null space into a linkage.
        let mut free = sk.clone();
        free.constraints.clear();
        let start = free.clone();
        assert!(!attempt(&mut free, &mut Budget::frame(), true));
        assert_eq!(free, start);

        assert!(attempt(&mut sk, &mut Budget::frame(), true));
        let at = sk.point(p).unwrap();
        assert!((at.len() - 10.0).abs() < TOL);
        assert!(at.dist(Vec2::new(10.0, 2.0).normalized().unwrap() * 10.0) < 1e-5);
    }

    #[test]
    fn a_settled_linkage_skips_the_pin_but_can_still_reverse() {
        let mut sk = Sketch::new();
        let p = sk.add_point(Vec2::new(10., 0.), None).unwrap();
        sk.add_constraint(ConstraintKind::Distance { p: 0, q: p, value: 10. }, None).unwrap();
        let report = solve(&mut sk);
        let drag =
            |sk: &mut Sketch, target| move_linkage_towards(sk, LinkageGrip::Point(p), &report, target, 1., 1., &mut Budget::frame(), |_, _, _| true);
        let before = sk.clone();
        for _ in 0..3 {
            assert_eq!(drag(&mut sk, Vec2::new(10.00005, 0.)), Some(vec![]));
            assert_eq!(sk, before);
        }
        assert!(drag(&mut sk, Vec2::new(-10., 0.)).is_some());
        assert!(sk.point(p).unwrap().x < 0.);
        assert!(drag(&mut sk, Vec2::new(-10., 1.)).is_some());
        assert!(sk.point(p).unwrap().y > 0.);
    }

    #[test]
    fn correcting_a_redundant_row_keeps_the_initial_error_distribution() {
        // A tiny angular error already within tolerance on a long side. Driving
        // that angle to exactly zero would violate the opposite side's length.
        let mut map = Mat::zeros(2, 2);
        map.set(0, 0, -1000.0);
        let mut trial = [0.001, 1.0];
        let error = retract(&mut 0, &map, &[3e-11, 0.0], &[0.0, 1.0], &[0, 1], &mut trial, 0.25, TOL, &mut Some(&mut Budget::frame()), 2, |v| {
            vec![v[0] / 1000.0 + 3e-11, v[0]]
        });
        assert!(error.is_some_and(|e| e < TOL));
        assert!(trial[0].abs() < TOL);
        assert_eq!(trial[1], 1.0);
    }
}

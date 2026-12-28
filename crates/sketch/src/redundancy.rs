//! Redundant constraints: ones whose equations are already implied by the others where the
//! sketch is now (two rectangles sharing a side both say the side is vertical; a coincidence
//! between two corners that equal sizes already put together). They remove no degree of freedom
//! but they do not conflict either: the solver satisfies them along with the rest.
//!
//! The test is the Jacobian's: walking the rows in order (the curves' own relations, then the
//! constraints in the order they were added), a row that adds no rank to the rows before it is
//! dependent on them. A constraint none of whose rows add rank is redundant. Whether a
//! redundant constraint is consistent is a question of its residual (see
//! [`constraint_residual`]): zero where the other constraints hold means it is implied, not in
//! conflict.

use std::collections::HashMap;

use super::{ACCEPT, Block, Hold, Layout, State, block_residuals, build_blocks, columns, initial_x, layout, local_system, max_abs, points_on_curves};
use crate::linalg::{Mat, Reduced, solve as lin_solve, symmetric_eigen};
use crate::model::Sketch;
#[cfg(feature = "solver-profiling")]
use crate::profiling::{self, Phase};
use crate::union_find::{find, union};

#[cfg(test)]
#[path = "redundancy_tests.rs"]
mod tests;

/// A row is dependent on the rows before it when what is left of it, once their directions are
/// taken out, is below this share of its length (the rank analysis' pivot tolerance is 1e-7 on
/// rows of a comparable scale).
const DEPENDENT: f64 = 1e-6;
/// Variables in one component past which its constraints are not checked for redundancy: the
/// worst case is still dense, rows × rank × variables.
pub(super) const MAX_REDUNDANCY_VARS: usize = 400;
/// A constraint's residual (mm, or radians for angles) below which it holds.
pub const CONSISTENT: f64 = 1e-6;

/// The constraint a block stands for.
pub(super) fn block_constraint(b: &Block) -> Option<usize> {
    match b {
        Block::User(ci, _) | Block::TangentAt(ci, _, _) => Some(*ci),
        Block::Closure { .. }
        | Block::Arc { .. }
        | Block::Frame { .. }
        | Block::FrameLength { .. }
        | Block::FrameRadius { .. }
        | Block::Carried(_)
        | Block::Offset(_)
        | Block::Pattern(_) => None,
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Keep exact nonzeros in column order; never drop a small coefficient. Dense directions
/// retain the contiguous loop when indexing a sparse representation would cost more.
enum Direction {
    Dense(Vec<f64>),
    Sparse(Vec<(usize, f64)>),
}

impl Direction {
    fn new(w: &[f64], length: f64) -> Self {
        let dense: Vec<f64> = w.iter().map(|v| v / length).collect();
        let nonzero = dense.iter().filter(|v| **v != 0.0).count();
        if nonzero < dense.len() / 2 { Self::Sparse(dense.into_iter().enumerate().filter(|(_, v)| *v != 0.0).collect()) } else { Self::Dense(dense) }
    }

    fn remove_from(&self, w: &mut [f64]) {
        let _ = self.project_and_remove(w);
    }

    fn project_and_remove(&self, w: &mut [f64]) -> f64 {
        match self {
            Self::Dense(q) => {
                let d = dot(q, w);
                for (wk, qk) in w.iter_mut().zip(q) {
                    *wk -= d * qk;
                }
                d
            }
            Self::Sparse(q) => {
                // Same reduction order as the dense dot product, omitting only exact zeros.
                let d: f64 = q.iter().filter_map(|(i, v)| w.get(*i).map(|wk| v * wk)).sum();
                if d != 0.0 {
                    for &(i, v) in q {
                        if let Some(wk) = w.get_mut(i) {
                            *wk -= d * v;
                        }
                    }
                }
                d
            }
        }
    }
}

/// Second-order isolation locks discovered on first-order null directions (`ker(J)`): when a
/// dependent constraint row vanishes to first order along `ker(J)` at the solved pose (for
/// example, a point constrained to a circle where it meets a line tangentially), its second-order
/// quadratic form along `ker(J)` can still be definite and isolate the solution.
pub(super) struct SecondOrderLocks {
    pub(super) locked_rank: usize,
    pub(super) locking_blocks: Vec<usize>,
    pub(super) remaining_null: Vec<Vec<f64>>,
}

impl SecondOrderLocks {
    fn empty(null_basis: Vec<Vec<f64>>) -> Self {
        Self { locked_rank: 0, locking_blocks: Vec::new(), remaining_null: null_basis }
    }
}

/// Orthonormalize `vecs` (each of length `dim`) via twice-iterated modified Gram–Schmidt,
/// dropping vectors whose remaining norm is below `1e-10`.
fn orthonormalize(vecs: &[Vec<f64>], dim: usize) -> Vec<Vec<f64>> {
    let mut out: Vec<Vec<f64>> = Vec::new();
    for v in vecs {
        if v.len() != dim || v.iter().any(|x| !x.is_finite()) {
            continue;
        }
        let mut w = v.clone();
        for _ in 0..2 {
            for q in &out {
                let d = dot(q, &w);
                for (wi, qi) in w.iter_mut().zip(q) {
                    *wi -= d * qi;
                }
            }
        }
        let n = dot(&w, &w).sqrt();
        if n.is_finite() && n > 1e-10 {
            for wi in &mut w {
                *wi /= n;
            }
            out.push(w);
        }
    }
    out
}

/// Second-order isolation analysis for a solved component's Jacobian `j` (`j.rows × vars.len()`).
/// Identifies constraints whose first-order rows are linearly dependent at `x` (`ker(J^T)`),
/// computes the Hessian of their residual combination on `ker(J)` restricted to the active
/// columns, and iteratively locks directions where the quadratic form is strictly definite and
/// smooth.
#[allow(clippy::too_many_arguments)]
pub(super) fn second_order_locks(
    sk: &Sketch,
    lay: &Layout,
    blocks: &[(Block, Vec<usize>)],
    vars: &[usize],
    col: &[usize],
    x: &[f64],
    r_here: &[f64],
    j: &Mat,
    owner: &[usize],
    reduced: &Reduced,
    first_order_rank: usize,
) -> SecondOrderLocks {
    let ncols = vars.len();
    if ncols == 0 || ncols > MAX_REDUNDANCY_VARS || first_order_rank >= ncols || j.rows <= first_order_rank || j.rows > 4 * MAX_REDUNDANCY_VARS {
        return SecondOrderLocks::empty(reduced.null_basis());
    }
    let raw_null = reduced.null_basis();
    let null_basis = orthonormalize(&raw_null, ncols);
    let d = null_basis.len();
    if d == 0 {
        return SecondOrderLocks::empty(raw_null);
    }

    // 1. Left null space ker(J^T): walk rows with twice-iterated MGS tracking row combinations.
    let row_slice = |k: usize| -> &[f64] { j.data.get(k * ncols..(k + 1) * ncols).unwrap_or_default() };
    let mut row_norms = Vec::with_capacity(j.rows);
    let mut q: Vec<Direction> = Vec::new();
    let mut q_comb: Vec<Vec<f64>> = Vec::new();
    // Each accepted left-null vector: ([(row_idx, coeff)], block_idx, row_scale).
    let mut left_null: Vec<(Vec<(usize, f64)>, usize, f64)> = Vec::new();

    for k in 0..j.rows {
        let v = row_slice(k);
        let norm = dot(v, v).sqrt();
        row_norms.push(if norm.is_finite() { norm } else { 0.0 });
        let mut w = v.to_vec();
        let mut t = vec![0.0; k + 1];
        if let Some(slot) = t.get_mut(k) {
            *slot = 1.0;
        }
        if norm.is_finite() && norm > 1e-7 {
            for _ in 0..2 {
                for (qi, ti) in q.iter().zip(&q_comb) {
                    let proj = qi.project_and_remove(&mut w);
                    if proj != 0.0 {
                        for (tj, tij) in t.iter_mut().zip(ti.iter()) {
                            *tj -= proj * tij;
                        }
                    }
                }
            }
        }
        let left = dot(&w, &w).sqrt();
        if norm.is_finite() && left.is_finite() && norm > 1e-7 && left > 1e-7_f64.max(DEPENDENT * norm) {
            q.push(Direction::new(&w, left));
            for tj in &mut t {
                *tj /= left;
            }
            q_comb.push(t);
        } else if norm.is_finite() {
            let u_norm = dot(&t, &t).sqrt();
            if !u_norm.is_finite() || u_norm <= 1e-12 {
                continue;
            }
            let u_entries: Vec<(usize, f64)> =
                t.iter().enumerate().filter_map(|(i, &val)| ((val / u_norm).abs() > 1e-12).then_some((i, val / u_norm))).collect();
            if u_entries.is_empty() {
                continue;
            }
            // Every participating row must be satisfied at `x` (so lifted chord-arc or failed rows never trigger).
            if !u_entries.iter().all(|&(i, _)| r_here.get(i).is_some_and(|rv| rv.is_finite() && rv.abs() < ACCEPT)) {
                continue;
            }
            let row_scale = u_entries.iter().map(|&(i, ui)| ui.abs() * row_norms.get(i).copied().unwrap_or(0.0)).fold(1.0_f64, f64::max);
            let mut jt_u_ok = true;
            for c in 0..ncols {
                let s: f64 = u_entries.iter().map(|&(i, ui)| ui * j.get(i, c)).sum();
                if !s.is_finite() || s.abs() > 1e-6 * row_scale {
                    jt_u_ok = false;
                    break;
                }
            }
            if jt_u_ok && let Some(&bi) = owner.get(k) {
                left_null.push((u_entries, bi, row_scale));
            }
        }
    }
    if left_null.is_empty() {
        return SecondOrderLocks::empty(null_basis);
    }

    // 2. Active restriction of ker(J) onto active columns of active blocks.
    let mut block_first_row: HashMap<usize, usize> = HashMap::new();
    for (row_idx, &bi) in owner.iter().enumerate() {
        block_first_row.entry(bi).or_insert(row_idx);
    }
    let mut active_rows: Vec<usize> = left_null.iter().flat_map(|(u, _, _)| u.iter().map(|&(i, _)| i)).collect();
    active_rows.sort_unstable();
    active_rows.dedup();

    let mut active_blocks: Vec<usize> = active_rows.iter().filter_map(|i| owner.get(*i).copied()).collect();
    active_blocks.sort_unstable();
    active_blocks.dedup();

    let mut active_cols: Vec<usize> = active_blocks
        .iter()
        .filter_map(|bi| blocks.get(*bi))
        .flat_map(|(_, bvars)| bvars.iter().filter_map(|&v| col.get(v).copied().filter(|&c| c < ncols)))
        .collect();
    active_cols.sort_unstable();
    active_cols.dedup();
    if active_cols.is_empty() {
        return SecondOrderLocks::empty(null_basis);
    }

    let v_act_rows: Vec<Vec<f64>> = active_cols.iter().map(|&c| null_basis.iter().map(|nl| nl.get(c).copied().unwrap_or(0.0)).collect()).collect();
    let w_basis = orthonormalize(&v_act_rows, d);
    let p = w_basis.len();
    if p == 0 || p > 24 {
        return SecondOrderLocks::empty(null_basis);
    }

    let z: Vec<Vec<f64>> = w_basis
        .iter()
        .map(|wa| {
            let mut vec = vec![0.0; ncols];
            for (l, &wal) in wa.iter().enumerate() {
                if let Some(nl) = null_basis.get(l) {
                    for (vi, &nli) in vec.iter_mut().zip(nl) {
                        *vi += wal * nli;
                    }
                }
            }
            vec
        })
        .collect();

    // 3. Evaluate second derivatives on active_blocks only.
    let coord_scale = active_cols.iter().filter_map(|&c| vars.get(c).and_then(|&v| x.get(v))).fold(1.0_f64, |s, v| s.max(v.abs()));
    let base_h = 1e-4 * coord_scale.sqrt();
    let mut x_work = x.to_vec();

    let eval_active = |x_work: &mut [f64], dir: &[f64], scale_t: f64| -> Vec<f64> {
        for &c in &active_cols {
            if let Some(&v) = vars.get(c)
                && let (Some(&dc), Some(&x0)) = (dir.get(c), x.get(v))
                && let Some(slot) = x_work.get_mut(v)
            {
                *slot = x0 + scale_t * dc;
            }
        }
        let mut out = vec![0.0; active_rows.len()];
        let mut buf = Vec::new();
        for &bi in &active_blocks {
            let (Some((block, _)), Some(&start_row)) = (blocks.get(bi), block_first_row.get(&bi)) else {
                continue;
            };
            buf.clear();
            block_residuals(&State { sk, lay, x: x_work }, block, &mut buf);
            for (k, &val) in buf.iter().enumerate() {
                if let Ok(pos) = active_rows.binary_search(&(start_row + k))
                    && let Some(slot) = out.get_mut(pos)
                {
                    *slot = val;
                }
            }
        }
        for &c in &active_cols {
            if let Some(&v) = vars.get(c)
                && let Some(&x0) = x.get(v)
                && let Some(slot) = x_work.get_mut(v)
            {
                *slot = x0;
            }
        }
        out
    };

    let mut r_active0 = vec![0.0; active_rows.len()];
    for (pos, &ri) in active_rows.iter().enumerate() {
        if let (Some(slot), Some(&val)) = (r_active0.get_mut(pos), r_here.get(ri)) {
            *slot = val;
        }
    }

    let max_active = |dir: &[f64]| -> f64 { active_cols.iter().filter_map(|&c| dir.get(c).map(|v| v.abs())).fold(0.0_f64, f64::max) };

    let d2_diag = |x_work: &mut [f64], dir: &[f64]| -> Vec<f64> {
        let m = max_active(dir);
        if !(m > 1e-12) {
            return vec![0.0; active_rows.len()];
        }
        let step = base_h / m;
        let rp = eval_active(x_work, dir, step);
        let rm = eval_active(x_work, dir, -step);
        let inv_h2 = 1.0 / (step * step);
        rp.iter().zip(&rm).zip(&r_active0).map(|((&p, &m), &z0)| (p - 2.0 * z0 + m) * inv_h2).collect()
    };

    let mut d2_diag_vecs: Vec<Vec<f64>> = Vec::with_capacity(p);
    for za in &z {
        d2_diag_vecs.push(d2_diag(&mut x_work, za));
    }

    let mut d2_mat: Vec<Vec<Vec<f64>>> = vec![vec![Vec::new(); p]; p];
    for a in 0..p {
        let Some(diag_a) = d2_diag_vecs.get(a) else { continue };
        if let Some(slot) = d2_mat.get_mut(a).and_then(|row| row.get_mut(a)) {
            *slot = diag_a.clone();
        }
        let Some(za) = z.get(a) else { continue };
        for b in a + 1..p {
            let (Some(zb), Some(diag_b)) = (z.get(b), d2_diag_vecs.get(b)) else { continue };
            let sum_dir: Vec<f64> = za.iter().zip(zb).map(|(&va, &vb)| va + vb).collect();
            let d2_sum = d2_diag(&mut x_work, &sum_dir);
            let cross_d2: Vec<f64> = d2_sum.iter().zip(diag_a.iter().zip(diag_b)).map(|(&ds, (&da, &db))| 0.5 * (ds - da - db)).collect();
            if let Some(slot) = d2_mat.get_mut(a).and_then(|row| row.get_mut(b)) {
                *slot = cross_d2.clone();
            }
            if let Some(slot) = d2_mat.get_mut(b).and_then(|row| row.get_mut(a)) {
                *slot = cross_d2;
            }
        }
    }

    // Form p × p Hessian matrices H_k for each left-null vector.
    let mut hessians: Vec<Mat> = Vec::with_capacity(left_null.len());
    for (u_entries, _, _) in &left_null {
        let mut h = Mat::zeros(p, p);
        for (a, d2_row) in d2_mat.iter().enumerate() {
            for (b, d2_ab) in d2_row.iter().enumerate().skip(a) {
                let mut val = 0.0;
                for &(ri, ui) in u_entries {
                    if let Ok(pos) = active_rows.binary_search(&ri) {
                        val += ui * d2_ab.get(pos).copied().unwrap_or(0.0);
                    }
                }
                h.set(a, b, val);
                h.set(b, a, val);
            }
        }
        hessians.push(h);
    }

    // 4. Fixpoint locking of strictly definite, smooth directions.
    let mut free_cols: Vec<Vec<f64>> = (0..p)
        .map(|i| {
            let mut e = vec![0.0; p];
            if let Some(slot) = e.get_mut(i) {
                *slot = 1.0;
            }
            e
        })
        .collect();
    let mut used = vec![false; left_null.len()];
    let mut locked_dirs: Vec<Vec<f64>> = Vec::new();
    let mut locking_blocks: Vec<usize> = Vec::new();

    let mut progress = true;
    while progress && !free_cols.is_empty() {
        progress = false;
        for (idx, ((u_entries, bi, row_scale), hk)) in left_null.iter().zip(&hessians).enumerate() {
            if used.get(idx).copied().unwrap_or(true) || free_cols.is_empty() {
                continue;
            }
            let m = free_cols.len();
            let mut h_sub = Mat::zeros(m, m);
            for (a, fa_vec) in free_cols.iter().enumerate() {
                for (b, fb_vec) in free_cols.iter().enumerate().skip(a) {
                    let mut val = 0.0;
                    for (i, &fa) in fa_vec.iter().enumerate() {
                        if fa == 0.0 {
                            continue;
                        }
                        for (j_col, &fb) in fb_vec.iter().enumerate() {
                            val += fa * hk.get(i, j_col) * fb;
                        }
                    }
                    h_sub.set(a, b, val);
                    h_sub.set(b, a, val);
                }
            }
            let Some((evals, evecs)) = symmetric_eigen(&h_sub) else { continue };
            let lmin = evals.iter().copied().fold(f64::INFINITY, f64::min);
            let lmax = evals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let curv_tol = 1e-6 * row_scale;
            let (sign, selected): (f64, Vec<usize>) = if lmax > curv_tol && lmin >= -1e-4 * lmax {
                (1.0, evals.iter().enumerate().filter_map(|(j_col, &ev)| (ev > 1e-4 * lmax).then_some(j_col)).collect())
            } else if lmin < -curv_tol && lmax <= 1e-4 * (-lmin) {
                (-1.0, evals.iter().enumerate().filter_map(|(j_col, &ev)| (ev < -1e-4 * (-lmin)).then_some(j_col)).collect())
            } else {
                continue;
            };
            if selected.is_empty() {
                continue;
            }

            let map_evec = |j_col: usize| -> Vec<f64> {
                let mut cand_p = vec![0.0; p];
                for (a, fc) in free_cols.iter().enumerate() {
                    let ca = evecs.get(a, j_col);
                    for (ci, &fa) in cand_p.iter_mut().zip(fc) {
                        *ci += ca * fa;
                    }
                }
                cand_p
            };

            let mut cands_p: Vec<Vec<f64>> = Vec::with_capacity(selected.len());
            let mut all_smooth = true;
            for &j_col in &selected {
                let cand_p = map_evec(j_col);
                let mut w = vec![0.0; ncols];
                for (cpa, za) in cand_p.iter().zip(&z) {
                    for (wi, &zai) in w.iter_mut().zip(za) {
                        *wi += cpa * zai;
                    }
                }
                let max_act = max_active(&w);
                if !(max_act > 1e-12) {
                    all_smooth = false;
                    break;
                }
                let step = base_h / max_act;
                let half = 0.5 * step;
                let delta = |r_vec: &[f64]| -> f64 {
                    u_entries
                        .iter()
                        .map(|&(ri, ui)| {
                            active_rows
                                .binary_search(&ri)
                                .ok()
                                .and_then(|pos| r_vec.get(pos).zip(r_active0.get(pos)).map(|(&rv, &r0)| ui * (rv - r0)))
                                .unwrap_or(0.0)
                        })
                        .sum()
                };
                let dp = delta(&eval_active(&mut x_work, &w, step));
                let dm = delta(&eval_active(&mut x_work, &w, -step));
                let dp2 = delta(&eval_active(&mut x_work, &w, half));
                let dm2 = delta(&eval_active(&mut x_work, &w, -half));
                let q1 = (dp + dm) / (step * step);
                let q2 = (dp2 + dm2) / (half * half);
                if !(dp * sign > 0.0 && dm * sign > 0.0 && q1 * sign > curv_tol && q2 * sign > 0.1 * q1.abs() && q2.abs() <= 1.5 * q1.abs()) {
                    all_smooth = false;
                    break;
                }
                cands_p.push(cand_p);
            }
            if !all_smooth {
                continue;
            }
            locked_dirs.extend(cands_p);
            // Exact orthonormal complement in `free_cols`: the unselected eigenvectors of `H_sub`.
            let next_free_raw: Vec<Vec<f64>> = (0..m).filter(|j_col| !selected.contains(j_col)).map(map_evec).collect();
            free_cols = orthonormalize(&next_free_raw, p);
            if let Some(slot) = used.get_mut(idx) {
                *slot = true;
            }
            if *bi != usize::MAX && !locking_blocks.contains(bi) {
                locking_blocks.push(*bi);
            }
            progress = true;
        }
    }

    if locked_dirs.is_empty() {
        return SecondOrderLocks::empty(null_basis);
    }

    // 5. Reconstruct remaining_null in R^{ncols}.
    let locked_d_raw: Vec<Vec<f64>> = locked_dirs
        .iter()
        .map(|ld| {
            let mut vd = vec![0.0; d];
            for (lda, wa) in ld.iter().zip(&w_basis) {
                for (vi, &wai) in vd.iter_mut().zip(wa) {
                    *vi += lda * wai;
                }
            }
            vd
        })
        .collect();
    let locked_d = orthonormalize(&locked_d_raw, d);
    let target_rem = d.saturating_sub(locked_d.len());
    let mut rem_d: Vec<Vec<f64>> = Vec::with_capacity(target_rem);
    for i in 0..d {
        if rem_d.len() == target_rem {
            break;
        }
        let mut e = vec![0.0; d];
        if let Some(slot) = e.get_mut(i) {
            *slot = 1.0;
        }
        for _ in 0..2 {
            for ld in &locked_d {
                let proj = dot(ld, &e);
                for (ei, &ldi) in e.iter_mut().zip(ld) {
                    *ei -= proj * ldi;
                }
            }
            for rd in &rem_d {
                let proj = dot(rd, &e);
                for (ei, &rdi) in e.iter_mut().zip(rd) {
                    *ei -= proj * rdi;
                }
            }
        }
        let n = dot(&e, &e).sqrt();
        if n.is_finite() && n > 1e-6 {
            for ei in &mut e {
                *ei /= n;
            }
            rem_d.push(e);
        }
    }

    let remaining_null: Vec<Vec<f64>> = rem_d
        .iter()
        .map(|rd| {
            let mut vn = vec![0.0; ncols];
            for (l, &rdl) in rd.iter().enumerate() {
                if let Some(nl) = null_basis.get(l) {
                    for (vi, &nli) in vn.iter_mut().zip(nl) {
                        *vi += rdl * nli;
                    }
                }
            }
            vn
        })
        .collect();

    SecondOrderLocks { locked_rank: locked_d.len(), locking_blocks, remaining_null }
}

/// Per block of `blocks` (in order, over the variables `vars`): whether every one of its rows
/// is a combination of the rows before it. With `support`, also for the block at that index
/// (when redundant) the earlier blocks its rows combine.
///
/// The blocks are judged in ONE basis, at ONE pose: the lifted one (see
/// [`super::lifted_pose`]) where the sketch has it, because there the geometry is well posed.
/// The radius of an arc that lies on its chord is at a turning point there and nowhere else, so
/// a dimension on it is judged against a row that says something.
///
/// One pose, one basis: each block is judged against the rows of the blocks before it, so two
/// poses would answer two different questions. The own pose and the lifted one disagree about
/// an arc that lies on its chord: at the own pose its radius row is empty, and the block after
/// it takes the rank the radius leaves; at the lifted one the radius takes that rank itself.
/// Intersecting the two answers marks neither block redundant, and the constraint the radius
/// and the arc's own geometry already imply (the centre on the chord) is not reported any
/// more.
pub(super) fn dependent_blocks(
    sk: &Sketch,
    lay: &Layout,
    blocks: &[(Block, Vec<usize>)],
    vars: &[usize],
    x: &mut [f64],
    lifted: Option<&mut [f64]>,
    support: Option<usize>,
) -> (Vec<bool>, Vec<usize>) {
    #[cfg(feature = "solver-profiling")]
    let _timer = {
        profiling::count(|c| c.redundancy_checks += 1);
        profiling::timer(Phase::Redundancy)
    };
    let mut col = vec![usize::MAX; lay.n];
    columns(&mut col, vars, vars);
    // The lifted pose: the arcs that lie on their chord have their centres off them there, so
    // their radius rows are rows, and the dimension on such an arc drives the sketch.
    let (r, j, owner, pose) = match lifted {
        None => {
            let (r, j, owner) = {
                #[cfg(feature = "solver-profiling")]
                let _timer = profiling::timer(Phase::RedundancyJacobian);
                local_system(sk, lay, blocks, x, &col, vars.len())
            };
            (r, j, owner, &*x)
        }
        Some(lifted) => {
            let (r, j, owner) = {
                #[cfg(feature = "solver-profiling")]
                let _timer = profiling::timer(Phase::RedundancyJacobian);
                local_system(sk, lay, blocks, lifted, &col, vars.len())
            };
            (r, j, owner, &*lifted)
        }
    };
    let (mut dependent, mut by) = classify_rows(&j, &owner, blocks.len(), support);
    if dependent.iter().any(|d| *d) && vars.len() <= MAX_REDUNDANCY_VARS {
        let reduced = Reduced::of(&j, 1e-7);
        let (_, first_order_rank) = reduced.determined();
        if first_order_rank < vars.len() && j.rows > first_order_rank {
            let locks = second_order_locks(sk, lay, blocks, vars, &col, pose, &r, &j, &owner, &reduced, first_order_rank);
            for bi in locks.locking_blocks {
                if let Some(slot) = dependent.get_mut(bi) {
                    *slot = false;
                }
            }
            if support.is_some_and(|t| !dependent.get(t).copied().unwrap_or(false)) {
                by.clear();
            }
        }
    }
    (dependent, by)
}

fn classify_rows(j: &Mat, owner: &[usize], block_count: usize, support: Option<usize>) -> (Vec<bool>, Vec<usize>) {
    #[cfg(feature = "solver-profiling")]
    let classification_timer = profiling::timer(Phase::RedundancyClassification);
    let n = j.cols;
    let row = |k: usize| -> &[f64] { j.data.get(k * n..(k + 1) * n).unwrap_or_default() };
    // Orthonormal directions of the independent rows so far, and those rows with their block.
    let mut q: Vec<Direction> = Vec::new();
    let mut basis: Vec<(Vec<f64>, usize)> = Vec::new();
    let mut has_rows = vec![false; block_count];
    let mut adds_rank = vec![false; block_count];
    let mut target_rows: Vec<Vec<f64>> = Vec::new();
    for k in 0..j.rows {
        let Some(&b) = owner.get(k) else { continue };
        let v = row(k);
        let norm = dot(v, v).sqrt();
        let mut w = v.to_vec();
        // A non-finite or zero norm cannot add rank, regardless of its projections. Skipping
        // those rows also keeps non-finite inputs out of the exact-zero sparse fast path.
        if norm.is_finite() && norm > 0.0 {
            // Twice, for the orthogonality lost to rounding. Preserve row/direction order.
            for _ in 0..2 {
                for qi in &q {
                    qi.remove_from(&mut w);
                }
            }
        }
        let left = dot(&w, &w).sqrt();
        if let Some(h) = has_rows.get_mut(b) {
            *h = true;
        }
        if norm.is_finite() && left.is_finite() && norm > 0.0 && left > DEPENDENT * norm {
            q.push(Direction::new(&w, left));
            // Original rows are used only by explanation queries, never ordinary reports.
            if support.is_some() {
                basis.push((v.to_vec(), b));
            }
            if let Some(a) = adds_rank.get_mut(b) {
                *a = true;
            }
        } else if Some(b) == support {
            target_rows.push(v.to_vec());
        }
    }
    let dependent: Vec<bool> = has_rows.iter().zip(&adds_rank).map(|(h, a)| *h && !*a).collect();
    #[cfg(feature = "solver-profiling")]
    drop(classification_timer);
    #[cfg(feature = "solver-profiling")]
    let _support_timer = profiling::timer(Phase::RedundancySupport);
    let mut by = Vec::new();
    if let Some(t) = support
        && dependent.get(t).copied().unwrap_or(false)
        && !basis.is_empty()
    {
        // The combination of the independent rows that gives each of the target's rows: the
        // least-squares solution of Bᵀ a = v, from (B Bᵀ) a = B v (B has full row rank).
        let m = basis.len();
        let mut g = Mat::zeros(m, m);
        for (r, (br, _)) in basis.iter().enumerate() {
            for (c, (bc, _)) in basis.iter().enumerate() {
                g.set(r, c, dot(br, bc));
            }
        }
        for v in &target_rows {
            let rhs: Vec<f64> = basis.iter().map(|(b, _)| dot(b, v)).collect();
            let Some(a) = lin_solve(g.clone(), rhs) else { continue };
            let big = a.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
            for (ak, (_, b)) in a.iter().zip(&basis) {
                if ak.abs() > 1e-6 * big && !by.contains(b) {
                    by.push(*b);
                }
            }
        }
        by.sort_unstable();
    }
    (dependent, by)
}

/// How far the constraint at index `ci` is from holding where the sketch is now: its largest
/// residual (mm, or radians for angles). Zero for a constraint that holds, so a constraint that
/// removes no degree of freedom but holds is redundant, not conflicting. `None` for a driven
/// dimension (it constrains nothing) or an unknown index.
pub fn constraint_residual(sk: &Sketch, ci: usize) -> Option<f64> {
    let c = sk.constraints.get(ci).filter(|c| !c.driven)?;
    Some(kind_residual(sk, &c.kind))
}

/// [`constraint_residual`] of a constraint of kind `k` on the sketch's entities, whether or not
/// the sketch holds it.
pub fn kind_residual(sk: &Sketch, k: &crate::ConstraintKind) -> f64 {
    let ci = usize::MAX;
    let fixed = Layout {
        pvar: vec![None; sk.points.len()],
        rvar: vec![None; sk.curves.len()],
        n: 0,
        points: 0,
        slide: Vec::new(),
        heavy: Vec::new(),
        reads: Vec::new(),
        stretches: std::collections::BTreeMap::new(),
    };
    let on_curve = points_on_curves(sk);
    let b = match super::touch_point(sk, k, &on_curve, &mut None) {
        Some(p) => Block::TangentAt(ci, k, p),
        None => Block::User(ci, k),
    };
    let state = State { sk, lay: &fixed, x: &[] };
    let mut r = Vec::new();
    block_residuals(&state, &b, &mut r);
    // A tangency read at its touch point holds there when the curves only touch at a point that
    // is not on both: the touch-free form (distance from the centre equals the radius) shows a
    // violated tying constraint as well, so the larger of the two is the constraint's distance.
    if matches!(b, Block::TangentAt(..)) {
        super::residuals(&state, k, &mut r);
    }
    max_abs(&r)
}

/// The constraints (indices) that already determine what the constraint at index `ci` asks
/// for, where the sketch is now: the ones whose equations its own are a combination of. Empty
/// when it is not redundant (it removes a degree of freedom), or when its component is too
/// large to check.
pub fn determined_by(sk: &Sketch, ci: usize) -> Vec<usize> {
    let lay = layout(sk, &Hold::default());
    let mut x = initial_x(sk, &lay);
    let on_curve = points_on_curves(sk);
    let (blocks, constant) = build_blocks(sk, &lay, &on_curve);
    // The rows the solve reads: without the group members it leaves out, as it judged redundancy.
    let (blocks, _, _) = super::carried::carry(sk, &lay, blocks, constant);
    let Some(t) = blocks.iter().position(|(b, _)| block_constraint(b) == Some(ci)) else { return Vec::new() };
    let mut parent: Vec<usize> = (0..lay.n).collect();
    for (_, vars) in &blocks {
        if let Some(&first) = vars.first() {
            for &v in vars.iter().skip(1) {
                union(&mut parent, first, v);
            }
        }
    }
    let Some(root) = blocks.get(t).and_then(|(_, v)| v.first().copied()).map(|v| find(&mut parent, v)) else { return Vec::new() };
    let vars: Vec<usize> = (0..lay.n).filter(|v| find(&mut parent, *v) == root).collect();
    if vars.len() > MAX_REDUNDANCY_VARS {
        return Vec::new();
    }
    // The component's other blocks in order, then the constraint asked about.
    let mut order: Vec<usize> = (0..blocks.len())
        .filter(|bi| *bi != t && blocks.get(*bi).and_then(|(_, v)| v.first()).is_some_and(|v| find(&mut parent, *v) == root))
        .collect();
    order.push(t);
    let sub: Vec<(Block, Vec<usize>)> = order.iter().filter_map(|bi| blocks.get(*bi).map(|(b, v)| (super::copy_block(b), v.clone()))).collect();
    let mut lifted = super::lifted_pose(sk, &lay, &x);
    let (_, by) = dependent_blocks(sk, &lay, &sub, &vars, &mut x, lifted.as_deref_mut(), Some(sub.len().saturating_sub(1)));
    let mut out: Vec<usize> = by.iter().filter_map(|k| sub.get(*k).and_then(|(b, _)| block_constraint(b))).collect();
    out.sort_unstable();
    out.dedup();
    out
}

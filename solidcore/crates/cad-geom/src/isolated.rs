//! Solutions that stand alone although their equations leave a direction open to first order.
//!
//! Where an equation is at a turning point, its derivative says nothing about the direction it turns
//! in. A point 12 mm along X and 16 mm along Y from another, held 20 mm from it, has z² = 20² - 12² -
//! 16² = 0: moving it along Z changes the distance only to second order, yet it cannot move at all.
//! A rank of the first derivatives counts that direction as free. [`isolated`] finds the directions
//! the second derivatives close, and [`land`] goes to a turning point an iteration nears slowly.
//!
//! The equations come in blocks (a constraint's), each with one or more rows.

use std::collections::HashMap;

/// Unknowns past which [`isolated`] closes nothing: its work grows with rows × rank × unknowns.
pub const MAX_UNKNOWNS: usize = 400;
/// A row depends on the rows before it when what is left of it, once their directions are taken out,
/// is below this share of its length.
pub const DEPENDENT: f64 = 1e-6;

/// The equations, by block.
pub trait Blocks {
    /// The unknowns `block` reads.
    fn columns(&self, block: usize) -> Vec<usize>;
    /// The residuals of each of `blocks` with the unknowns at `x`.
    fn residuals(&mut self, x: &[f64], blocks: &[usize]) -> Vec<Vec<f64>>;
}

/// Equations at a solution of them.
#[derive(Clone, Copy, Debug)]
pub struct Solution<'a> {
    /// The unknowns.
    pub x: &'a [f64],
    /// The first derivatives, row by row.
    pub jacobian: &'a [f64],
    /// Each row's residual there. A block's rows follow one another.
    pub residuals: &'a [f64],
    /// The block of each row.
    pub owner: &'a [usize],
    /// A residual below this holds.
    pub accept: f64,
}

/// What the second derivatives close of the directions the first ones leave open.
#[derive(Clone, Debug, PartialEq)]
pub struct Isolated {
    /// How many directions they close.
    pub rank: usize,
    /// The blocks that do.
    pub blocks: Vec<usize>,
    /// A basis of the directions still open.
    pub free: Vec<Vec<f64>>,
}

impl Isolated {
    fn none(free: Vec<Vec<f64>>) -> Self {
        Self {
            rank: 0,
            blocks: Vec::new(),
            free,
        }
    }
}

/// The sum of the products, in order.
pub fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Keep exact nonzeros in column order; never drop a small coefficient. Dense directions
/// retain the contiguous loop when indexing a sparse representation would cost more.
pub enum Direction {
    /// Every entry.
    Dense(Vec<f64>),
    /// The entries that are not zero, by column.
    Sparse(Vec<(usize, f64)>),
}

impl Direction {
    /// `w` over its `length`.
    pub fn new(w: &[f64], length: f64) -> Self {
        let dense: Vec<f64> = w.iter().map(|v| v / length).collect();
        let nonzero = dense.iter().filter(|v| **v != 0.0).count();
        if nonzero < dense.len() / 2 {
            Self::Sparse(
                dense
                    .into_iter()
                    .enumerate()
                    .filter(|(_, v)| *v != 0.0)
                    .collect(),
            )
        } else {
            Self::Dense(dense)
        }
    }

    /// Take out of `w` what it has along this.
    pub fn remove_from(&self, w: &mut [f64]) {
        let _ = self.project_and_remove(w);
    }

    /// [`Self::remove_from`], returning how much that was.
    pub fn project_and_remove(&self, w: &mut [f64]) -> f64 {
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
                let d: f64 = q
                    .iter()
                    .filter_map(|(i, v)| w.get(*i).map(|wk| v * wk))
                    .sum();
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

/// Orthonormalize `vecs` (each of length `dim`) via twice-iterated modified Gram–Schmidt,
/// dropping vectors whose remaining norm is below `1e-10`.
pub fn orthonormalize(vecs: &[Vec<f64>], dim: usize) -> Vec<Vec<f64>> {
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

/// The directions the second derivatives close at `solution`, of `null_basis`, a basis of those the
/// first derivatives leave open. A combination of rows whose first derivatives cancel is a function
/// that is at a turning point there. Where its second derivative along the open directions has one
/// sign, any move along them makes that combination wrong, so there is no other solution nearby.
/// Rows that say the same as others cancel to nothing and close no direction.
pub fn isolated(solution: &Solution, null_basis: &[Vec<f64>], blocks: &mut dyn Blocks) -> Isolated {
    let Solution {
        x,
        jacobian,
        residuals: r_here,
        owner,
        accept,
    } = *solution;
    let (ncols, rows) = (x.len(), r_here.len());
    let null_basis = orthonormalize(null_basis, ncols);
    let d = null_basis.len();
    if d == 0
        || ncols > MAX_UNKNOWNS
        || rows > 4 * MAX_UNKNOWNS
        || rows + d <= ncols
        || jacobian.len() != rows * ncols
    {
        return Isolated::none(null_basis);
    }

    // 1. Left null space ker(J^T): walk rows with twice-iterated MGS tracking row combinations.
    let row_slice =
        |k: usize| -> &[f64] { jacobian.get(k * ncols..(k + 1) * ncols).unwrap_or_default() };
    let mut row_norms = Vec::with_capacity(rows);
    let mut q: Vec<Direction> = Vec::new();
    let mut q_comb: Vec<Vec<f64>> = Vec::new();
    let mut left_null: Vec<LeftNull> = Vec::new();

    for k in 0..rows {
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
        if norm.is_finite()
            && left.is_finite()
            && norm > 1e-7
            && left > 1e-7_f64.max(DEPENDENT * norm)
        {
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
            let u_entries: Vec<(usize, f64)> = t
                .iter()
                .enumerate()
                .filter_map(|(i, &val)| ((val / u_norm).abs() > 1e-12).then_some((i, val / u_norm)))
                .collect();
            if u_entries.is_empty() {
                continue;
            }
            // Every participating row must be satisfied at `x` (so lifted chord-arc or failed rows never trigger).
            if !u_entries.iter().all(|&(i, _)| {
                r_here
                    .get(i)
                    .is_some_and(|rv| rv.is_finite() && rv.abs() < accept)
            }) {
                continue;
            }
            let row_scale = u_entries
                .iter()
                .map(|&(i, ui)| ui.abs() * row_norms.get(i).copied().unwrap_or(0.0))
                .fold(1.0_f64, f64::max);
            let mut jt_u_ok = true;
            for c in 0..ncols {
                let s: f64 = u_entries
                    .iter()
                    .map(|&(i, ui)| ui * row_slice(i).get(c).copied().unwrap_or(0.0))
                    .sum();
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
        return Isolated::none(null_basis);
    }

    // 2. Active restriction of ker(J) onto active columns of active blocks.
    let mut block_first_row: HashMap<usize, usize> = HashMap::new();
    for (row_idx, &bi) in owner.iter().enumerate() {
        block_first_row.entry(bi).or_insert(row_idx);
    }
    let mut active_rows: Vec<usize> = left_null
        .iter()
        .flat_map(|(u, _, _)| u.iter().map(|&(i, _)| i))
        .collect();
    active_rows.sort_unstable();
    active_rows.dedup();

    let mut active_blocks: Vec<usize> = active_rows
        .iter()
        .filter_map(|i| owner.get(*i).copied())
        .collect();
    active_blocks.sort_unstable();
    active_blocks.dedup();

    let mut active_cols: Vec<usize> = active_blocks
        .iter()
        .flat_map(|bi| blocks.columns(*bi))
        .filter(|c| *c < ncols)
        .collect();
    active_cols.sort_unstable();
    active_cols.dedup();
    if active_cols.is_empty() {
        return Isolated::none(null_basis);
    }

    let v_act_rows: Vec<Vec<f64>> = active_cols
        .iter()
        .map(|&c| {
            null_basis
                .iter()
                .map(|nl| nl.get(c).copied().unwrap_or(0.0))
                .collect()
        })
        .collect();
    let w_basis = orthonormalize(&v_act_rows, d);
    let p = w_basis.len();
    if p == 0 || p > 24 {
        return Isolated::none(null_basis);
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
    let coord_scale = active_cols
        .iter()
        .filter_map(|&c| x.get(c))
        .fold(1.0_f64, |s, v| s.max(v.abs()));
    let base_h = 1e-4 * coord_scale.sqrt();
    let mut eval_active = |dir: &[f64], scale_t: f64| -> Vec<f64> {
        let mut moved = x.to_vec();
        for &c in &active_cols {
            if let (Some(&dc), Some(slot)) = (dir.get(c), moved.get_mut(c)) {
                *slot += scale_t * dc;
            }
        }
        let mut out = vec![0.0; active_rows.len()];
        for (bi, values) in active_blocks
            .iter()
            .zip(blocks.residuals(&moved, &active_blocks))
        {
            let Some(&start_row) = block_first_row.get(bi) else {
                continue;
            };
            for (k, &val) in values.iter().enumerate() {
                if let Ok(pos) = active_rows.binary_search(&(start_row + k))
                    && let Some(slot) = out.get_mut(pos)
                {
                    *slot = val;
                }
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

    let max_active = |dir: &[f64]| -> f64 {
        active_cols
            .iter()
            .filter_map(|&c| dir.get(c).map(|v| v.abs()))
            .fold(0.0_f64, f64::max)
    };

    let mut d2_diag = |dir: &[f64]| -> Vec<f64> {
        let m = max_active(dir);
        if m.is_nan() || m <= 1e-12 {
            return vec![0.0; active_rows.len()];
        }
        let step = base_h / m;
        let rp = eval_active(dir, step);
        let rm = eval_active(dir, -step);
        let inv_h2 = 1.0 / (step * step);
        rp.iter()
            .zip(&rm)
            .zip(&r_active0)
            .map(|((&p, &m), &z0)| (p - 2.0 * z0 + m) * inv_h2)
            .collect()
    };

    let mut d2_diag_vecs: Vec<Vec<f64>> = Vec::with_capacity(p);
    for za in &z {
        d2_diag_vecs.push(d2_diag(za));
    }

    let mut d2_mat: Vec<Vec<Vec<f64>>> = vec![vec![Vec::new(); p]; p];
    for a in 0..p {
        let Some(diag_a) = d2_diag_vecs.get(a) else {
            continue;
        };
        if let Some(slot) = d2_mat.get_mut(a).and_then(|row| row.get_mut(a)) {
            slot.clone_from(diag_a);
        }
        let Some(za) = z.get(a) else { continue };
        for b in a + 1..p {
            let (Some(zb), Some(diag_b)) = (z.get(b), d2_diag_vecs.get(b)) else {
                continue;
            };
            let sum_dir: Vec<f64> = za.iter().zip(zb).map(|(&va, &vb)| va + vb).collect();
            let d2_sum = d2_diag(&sum_dir);
            let cross_d2: Vec<f64> = d2_sum
                .iter()
                .zip(diag_a.iter().zip(diag_b))
                .map(|(&ds, (&da, &db))| 0.5 * (ds - da - db))
                .collect();
            if let Some(slot) = d2_mat.get_mut(a).and_then(|row| row.get_mut(b)) {
                slot.clone_from(&cross_d2);
            }
            if let Some(slot) = d2_mat.get_mut(b).and_then(|row| row.get_mut(a)) {
                *slot = cross_d2;
            }
        }
    }

    // Form p × p Hessian matrices H_k for each left-null vector.
    let mut hessians: Vec<Square> = Vec::with_capacity(left_null.len());
    for (u_entries, _, _) in &left_null {
        let mut h = Square::zeros(p);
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
            let mut h_sub = Square::zeros(m);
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
            let Some((evals, evecs)) = symmetric_eigen(&h_sub) else {
                continue;
            };
            let lmin = evals.iter().copied().fold(f64::INFINITY, f64::min);
            let lmax = evals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let curv_tol = 1e-6 * row_scale;
            let (sign, selected): (f64, Vec<usize>) = if lmax > curv_tol && lmin >= -1e-4 * lmax {
                (
                    1.0,
                    evals
                        .iter()
                        .enumerate()
                        .filter_map(|(j_col, &ev)| (ev > 1e-4 * lmax).then_some(j_col))
                        .collect(),
                )
            } else if lmin < -curv_tol && lmax <= 1e-4 * (-lmin) {
                (
                    -1.0,
                    evals
                        .iter()
                        .enumerate()
                        .filter_map(|(j_col, &ev)| (ev < -1e-4 * (-lmin)).then_some(j_col))
                        .collect(),
                )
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
                if max_act.is_nan() || max_act <= 1e-12 {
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
                                .and_then(|pos| {
                                    r_vec
                                        .get(pos)
                                        .zip(r_active0.get(pos))
                                        .map(|(&rv, &r0)| ui * (rv - r0))
                                })
                                .unwrap_or(0.0)
                        })
                        .sum()
                };
                let dp = delta(&eval_active(&w, step));
                let dm = delta(&eval_active(&w, -step));
                let dp2 = delta(&eval_active(&w, half));
                let dm2 = delta(&eval_active(&w, -half));
                let q1 = (dp + dm) / (step * step);
                let q2 = (dp2 + dm2) / (half * half);
                if !(dp * sign > 0.0
                    && dm * sign > 0.0
                    && q1 * sign > curv_tol
                    && q2 * sign > 0.1 * q1.abs()
                    && q2.abs() <= 1.5 * q1.abs())
                {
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
            let next_free_raw: Vec<Vec<f64>> = (0..m)
                .filter(|j_col| !selected.contains(j_col))
                .map(map_evec)
                .collect();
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
        return Isolated::none(null_basis);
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

    Isolated {
        rank: locked_d.len(),
        blocks: locking_blocks,
        free: remaining_null,
    }
}

/// Where an iteration that came to `x` by `step` and nears a turning point slowly is going: Newton's
/// step to a double root goes half the way, so an iteration gets there by halves and stops where the
/// residual is below its tolerance, which is far from the root. For the point above, 1e-10 mm of
/// distance is 6e-5 mm of height.
///
/// `rows` are the first derivatives at `x`: the unknowns each row reads, and its derivative by each.
/// `solve` gives the y with `(JᵀJ + damp)·y` = its argument, with `damp` far above the curvature of the
/// directions the iteration is slow in and far below that of the others. `residuals` gives every
/// row's residual. The other unknowns are off by the square of the way gone, which one more step of
/// the iteration takes away. `None` where nothing turns along the step.
pub fn land(
    x: &[f64],
    step: &[f64],
    rows: &[(&[usize], &[f64])],
    damp: f64,
    mut solve: impl FnMut(&[f64]) -> Option<Vec<f64>>,
    residuals: impl Fn(&[f64]) -> Vec<f64>,
) -> Option<Vec<f64>> {
    // The step leads there, less what it moved for the other rows.
    let slow: Vec<f64> = step.iter().map(|d| damp * d).collect();
    let step = solve(&slow)?;
    let along = |t: f64| -> Vec<f64> { x.iter().zip(&step).map(|(x, d)| x + t * d).collect() };
    // What is left of a change of the residuals once the unknowns make up for what they can.
    let stiff = |change: &[f64]| -> Option<Vec<f64>> {
        let mut pull = vec![0.0; x.len()];
        for ((cols, row), v) in rows.iter().zip(change) {
            for (c, d) in cols.iter().zip(*row) {
                if let Some(slot) = pull.get_mut(*c) {
                    *slot += d * v;
                }
            }
        }
        let made_up = solve(&pull)?;
        let moved = |(cols, row): &(&[usize], &[f64])| -> f64 {
            cols.iter()
                .zip(*row)
                .filter_map(|(c, d)| Some(d * made_up.get(*c)?))
                .sum()
        };
        Some(
            rows.iter()
                .zip(change)
                .map(|(row, v)| v - moved(row))
                .collect(),
        )
    };
    let t = turning_point(
        &residuals(&along(-1.0)),
        &residuals(x),
        &residuals(&along(1.0)),
        stiff,
    )?;
    Some(along(t))
}

/// How far along a step the turning point is, in steps: 1 where the step leads, -1 where it came
/// from. `before`, `here` and `after` are the residuals at those places and between them. `stiff`
/// takes out of a change of the residuals what moving the other unknowns can make up for: of the
/// rows' bend it leaves the combination that only this step changes, which is c·(s - t)². `None`
/// where that does not bend.
fn turning_point(
    before: &[f64],
    here: &[f64],
    after: &[f64],
    stiff: impl FnOnce(&[f64]) -> Option<Vec<f64>>,
) -> Option<f64> {
    let slope: Vec<f64> = before
        .iter()
        .zip(after)
        .map(|(b, a)| 0.5 * (a - b))
        .collect();
    let bend: Vec<f64> = before
        .iter()
        .zip(here)
        .zip(after)
        .map(|((b, h), a)| 0.5 * (a + b) - h)
        .collect();
    let across = stiff(&bend)?;
    let t = -0.5 * dot(&slope, &across) / dot(&bend, &across);
    t.is_finite().then_some(t)
}

/// A combination of rows whose first derivatives cancel: each row with its factor, the block it is
/// about and its scale.
type LeftNull = (Vec<(usize, f64)>, usize, f64);

/// A square matrix, row by row.
#[derive(Clone, Debug)]
pub struct Square {
    n: usize,
    data: Vec<f64>,
}

impl Square {
    /// An `n × n` matrix of zeros.
    pub fn zeros(n: usize) -> Self {
        Self {
            n,
            data: vec![0.0; n * n],
        }
    }
    /// The entry in row `r`, column `c`; 0 past the end.
    pub fn get(&self, r: usize, c: usize) -> f64 {
        self.data.get(r * self.n + c).copied().unwrap_or(0.0)
    }
    /// Set the entry in row `r`, column `c`; past the end nothing.
    pub fn set(&mut self, r: usize, c: usize, v: f64) {
        if let Some(slot) = self.data.get_mut(r * self.n + c) {
            *slot = v;
        }
    }
}

/// The largest matrix [`symmetric_eigen`] takes.
pub const MAX_EIGEN: usize = 32;

/// Eigenvalues and eigenvectors of a small symmetric matrix (`n <= MAX_EIGEN`) by cyclic Jacobi rotations,
/// column `j` of the vectors matching value `j`; `None` for a larger or non-finite one.
pub fn symmetric_eigen(a: &Square) -> Option<(Vec<f64>, Square)> {
    let n = a.n;
    if n > MAX_EIGEN || a.data.len() != n * n || a.data.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let mut m = a.clone();
    for i in 0..n {
        for j in i + 1..n {
            let avg = 0.5 * (m.get(i, j) + m.get(j, i));
            m.set(i, j, avg);
            m.set(j, i, avg);
        }
    }
    let mut v = Square::zeros(n);
    for i in 0..n {
        v.set(i, i, 1.0);
    }
    if n <= 1 {
        let evals = if n == 1 {
            vec![m.get(0, 0)]
        } else {
            Vec::new()
        };
        return Some((evals, v));
    }
    for _sweep in 0..64 {
        let mut max_diag = 0.0_f64;
        let mut max_off = 0.0_f64;
        for i in 0..n {
            max_diag = max_diag.max(m.get(i, i).abs());
            for j in i + 1..n {
                max_off = max_off.max(m.get(i, j).abs());
            }
        }
        if max_off <= 1e-15 * max_diag.max(1e-30) {
            break;
        }
        for p in 0..n {
            for q in p + 1..n {
                let apq = m.get(p, q);
                if apq.abs() <= 1e-15 * max_diag.max(1e-30) {
                    continue;
                }
                let app = m.get(p, p);
                let aqq = m.get(q, q);
                let tau = (aqq - app) / (2.0 * apq);
                let t = if tau >= 0.0 {
                    1.0 / (tau + (1.0 + tau * tau).sqrt())
                } else {
                    -1.0 / (-tau + (1.0 + tau * tau).sqrt())
                };
                let c = 1.0 / (1.0 + t * t).sqrt();
                let s = t * c;
                let h = s / (1.0 + c);

                m.set(p, q, 0.0);
                m.set(q, p, 0.0);
                m.set(p, p, app - t * apq);
                m.set(q, q, aqq + t * apq);
                for r in 0..n {
                    if r == p || r == q {
                        continue;
                    }
                    let arp = m.get(r, p);
                    let arq = m.get(r, q);
                    let nrp = arp - s * (arq + h * arp);
                    let nrq = arq + s * (arp - h * arq);
                    m.set(r, p, nrp);
                    m.set(p, r, nrp);
                    m.set(r, q, nrq);
                    m.set(q, r, nrq);
                }
                for r in 0..n {
                    let vrp = v.get(r, p);
                    let vrq = v.get(r, q);
                    v.set(r, p, vrp - s * (vrq + h * vrp));
                    v.set(r, q, vrq + s * (vrp - h * vrq));
                }
            }
        }
    }
    let evals: Vec<f64> = (0..n).map(|i| m.get(i, i)).collect();
    if !evals.iter().all(|x| x.is_finite()) || !v.data.iter().all(|x| x.is_finite()) {
        return None;
    }
    Some((evals, v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det;

    /// One row per block, each a function of all unknowns.
    struct Rows(Vec<fn(&[f64]) -> f64>, usize);

    impl Blocks for Rows {
        fn columns(&self, _: usize) -> Vec<usize> {
            (0..self.1).collect()
        }
        fn residuals(&mut self, x: &[f64], blocks: &[usize]) -> Vec<Vec<f64>> {
            blocks.iter().map(|b| vec![self.0[*b](x)]).collect()
        }
    }

    /// [`isolated`] of `rows` at `x`, where their first derivatives are `jacobian` and vanish along
    /// `open`.
    fn at(x: &[f64], rows: &[fn(&[f64]) -> f64], jacobian: &[f64], open: &[&[f64]]) -> Isolated {
        let residuals: Vec<f64> = rows.iter().map(|r| r(x)).collect();
        let owner: Vec<usize> = (0..rows.len()).collect();
        let solution = Solution {
            x,
            jacobian,
            residuals: &residuals,
            owner: &owner,
            accept: 1e-9,
        };
        isolated(
            &solution,
            &open.iter().map(|v| v.to_vec()).collect::<Vec<_>>(),
            &mut Rows(rows.to_vec(), x.len()),
        )
    }

    fn far(p: &[f64]) -> f64 {
        (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt()
    }

    /// The point of the module's words: X and Y are held, and the distance closes Z. The distance's
    /// derivative at (12, 16, 0) is (12, 16, 0) / 20.
    #[test]
    fn a_distance_at_its_shortest_closes_the_last_direction() {
        let held: [fn(&[f64]) -> f64; 3] = [|p| p[0] - 12.0, |p| p[1] - 16.0, |p| far(p) - 20.0];
        let found = at(
            &[12.0, 16.0, 0.0],
            &held,
            &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.6, 0.8, 0.0],
            &[&[0.0, 0.0, 1.0]],
        );
        assert_eq!((found.rank, found.free.len()), (1, 0), "{found:?}");
        assert_eq!(found.blocks, [2], "the last row that depends on the others");
    }

    /// The same distance twice leaves the sphere: neither of its directions closes.
    #[test]
    fn a_row_said_twice_closes_nothing() {
        let twice: [fn(&[f64]) -> f64; 2] = [|p| far(p) - 20.0, |p| far(p) - 20.0];
        let found = at(
            &[12.0, 16.0, 0.0],
            &twice,
            &[0.6, 0.8, 0.0, 0.6, 0.8, 0.0],
            &[&[-0.8, 0.6, 0.0], &[0.0, 0.0, 1.0]],
        );
        assert_eq!((found.rank, found.free.len()), (0, 2), "{found:?}");
    }

    /// x² + y² = 0 is a point, x² = 0 a line along Y, and x² - y² = 0 two lines through the point.
    #[test]
    fn only_a_second_derivative_of_one_sign_closes_a_direction() {
        let open: [&[f64]; 2] = [&[1.0, 0.0], &[0.0, 1.0]];
        let both = at(
            &[0.0, 0.0],
            &[|p| p[0] * p[0] + p[1] * p[1]],
            &[0.0, 0.0],
            &open,
        );
        assert_eq!((both.rank, both.free.len()), (2, 0), "{both:?}");
        let one = at(&[0.0, 0.0], &[|p| p[0] * p[0]], &[0.0, 0.0], &open);
        assert_eq!((one.rank, one.free.len()), (1, 1), "{one:?}");
        assert!(
            one.free[0][0].abs() < 1e-9 && (one.free[0][1].abs() - 1.0).abs() < 1e-9,
            "{one:?}"
        );
        let none = at(
            &[0.0, 0.0],
            &[|p| p[0] * p[0] - p[1] * p[1]],
            &[0.0, 0.0],
            &open,
        );
        assert_eq!((none.rank, none.free.len()), (0, 2), "{none:?}");
    }

    #[test]
    fn hostile_numbers_close_nothing() {
        let nan: [fn(&[f64]) -> f64; 1] = [|_| f64::NAN];
        assert_eq!(at(&[0.0], &nan, &[0.0], &[&[1.0]]).rank, 0);
        assert_eq!(
            at(&[f64::INFINITY], &[|p| p[0]], &[f64::NAN], &[&[1.0]]).rank,
            0
        );
        assert_eq!(at(&[], &[], &[], &[]).rank, 0);
    }

    /// Rows 3(s - 1)² and -(s - 1)², read at s = -1, 0 and 1.
    #[test]
    fn the_turning_point_is_where_every_row_turns() {
        let alone = |v: &[f64]| Some(v.to_vec());
        let t = turning_point(&[12.0, -4.0], &[3.0, -1.0], &[0.0, 0.0], alone).unwrap();
        assert!((t - 1.0).abs() < 1e-12, "{t}");
        assert_eq!(
            turning_point(&[-1.0], &[0.0], &[1.0], alone),
            None,
            "a straight row does not turn"
        );
        assert_eq!(turning_point(&[f64::NAN], &[0.0], &[1.0], alone), None);
        assert_eq!(turning_point(&[], &[], &[], alone), None);
        assert_eq!(turning_point(&[1.0], &[0.0], &[1.0], |_| None), None);
    }

    /// Two rows of an unknown y that goes along with the step as y = 0.3s: y, and y + (s - 1)². Their
    /// difference (s - 1)² turns at 1; the second alone, s² - 1.7s + 1, would at 0.85.
    #[test]
    fn what_another_unknown_makes_up_for_does_not_move_the_turning_point() {
        let rows = |s: f64| [0.3 * s, 0.3 * s + (s - 1.0) * (s - 1.0)];
        let stiff = |v: &[f64]| Some(vec![0.5 * (v[0] - v[1]), 0.5 * (v[1] - v[0])]);
        let t = turning_point(&rows(-1.0), &rows(0.0), &rows(1.0), stiff).unwrap();
        assert!((t - 1.0).abs() < 1e-12, "{t}");
        let t = turning_point(&rows(-1.0), &rows(0.0), &rows(1.0), |v| Some(v.to_vec())).unwrap();
        assert!((t - 0.85).abs() < 1e-12, "{t}");
    }

    /// A point 12 mm along X from another and held 12 mm from it, 2 µm too high after a step that
    /// halved its height: y is 0 where the distance is 12. The step also moved it 1e-9 mm along X.
    #[test]
    fn an_iteration_that_halves_what_is_left_lands_on_the_turning_point() {
        let residuals = |x: &[f64]| vec![x[0] - 12.0, det::hypot(x[0], x[1]) - 12.0];
        let x = [12.0, 2e-3];
        let slope = [12.0, 2e-3].map(|v| v / det::hypot(12.0, 2e-3));
        let rows: [(&[usize], &[f64]); 2] = [(&[0], &[1.0]), (&[0, 1], &slope)];
        let damp = 1e-4;
        // (JᵀJ + damp)y = b by Cramer's rule.
        let solve = |b: &[f64]| {
            let (a, c, d) = (
                1.0 + slope[0] * slope[0] + damp,
                slope[0] * slope[1],
                slope[1] * slope[1] + damp,
            );
            let det = a * d - c * c;
            Some(vec![
                (d * b[0] - c * b[1]) / det,
                (a * b[1] - c * b[0]) / det,
            ])
        };
        let there = land(&x, &[1e-9, -2e-3], &rows, damp, solve, residuals).unwrap();
        assert!(there[1].abs() < 1e-6, "{there:?}");
        assert!((there[0] - 12.0).abs() < 1e-6, "{there:?}");
        // No step leads nowhere, and neither does a system without a solution.
        assert_eq!(land(&x, &[0.0, 0.0], &rows, damp, solve, residuals), None);
        assert_eq!(
            land(&x, &[1e-9, -2e-3], &rows, damp, |_| None, residuals),
            None
        );
    }

    #[test]
    fn symmetric_eigen_handles_small_and_hostile_matrices() {
        assert_eq!(
            symmetric_eigen(&Square::zeros(0)).unwrap().0,
            Vec::<f64>::new()
        );
        let mut m1 = Square::zeros(1);
        m1.set(0, 0, -3.5);
        let (e1, v1) = symmetric_eigen(&m1).unwrap();
        assert_eq!(e1, vec![-3.5]);
        assert_eq!(v1.get(0, 0), 1.0);

        let mut m2 = Square::zeros(2);
        m2.set(0, 0, 2.0);
        m2.set(0, 1, 1.0);
        m2.set(1, 0, 1.0);
        m2.set(1, 1, 2.0);
        let (mut e2, v2) = symmetric_eigen(&m2).unwrap();
        e2.sort_by(f64::total_cmp);
        assert!((e2[0] - 1.0).abs() < 1e-12 && (e2[1] - 3.0).abs() < 1e-12);
        let (evals2, _) = symmetric_eigen(&m2).unwrap();
        for (col, &eval) in evals2.iter().enumerate() {
            for r in 0..2 {
                let prod = (0..2).map(|c| m2.get(r, c) * v2.get(c, col)).sum::<f64>();
                assert!((prod - eval * v2.get(r, col)).abs() < 1e-12);
            }
        }

        // 4x4 repeated eigenvalues and indefinite eigenvalues.
        let mut m4 = Square::zeros(4);
        for i in 0..4 {
            m4.set(i, i, if i < 2 { 5.0 } else { -2.0 });
        }
        m4.set(0, 1, 0.0);
        m4.set(2, 3, 1.0);
        m4.set(3, 2, 1.0);
        let (mut e4, _) = symmetric_eigen(&m4).unwrap();
        e4.sort_by(f64::total_cmp);
        assert!((e4[0] + 3.0).abs() < 1e-12);
        assert!((e4[1] + 1.0).abs() < 1e-12);
        assert!((e4[2] - 5.0).abs() < 1e-12);
        assert!((e4[3] - 5.0).abs() < 1e-12);

        assert!(symmetric_eigen(&Square::zeros(33)).is_none());
        let mut nan_m = Square::zeros(2);
        nan_m.set(0, 0, f64::NAN);
        assert!(symmetric_eigen(&nan_m).is_none());
    }
}

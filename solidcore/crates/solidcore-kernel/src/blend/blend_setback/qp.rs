//! The strictly convex quadratic programmes of a G1 fill's heights (the fork's `sm_SbDualQP`,
//! `sm_SbDualQPRows`, tangency-labs/smlib 08d4b02, f1d81f4; smlib#104): the dual active-set
//! method (Goldfarb and Idnani).
//!
//! Deviations: the status and the solution are one return value ([`QpOutcome`]); the fork's
//! `*pbProven` is its field. `std::partial_sort` of the violated rows is a full sort of the
//! pairs `(slack, row)`, a total order on distinct rows, so the rows taken are the same.

use super::{el, el_mut, past_table, smax, smin};
use crate::error::Result;
use crate::geom::vector3d::sqrt;
use crate::math::det;
use core::cell::Cell;

/// Deterministic work done by a constraint-source solve.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct QpStats {
    /// Exact row materialization attempts, including slots found to have no row.
    pub rows_built: usize,
    /// Maximum number of selected rows held by the working set.
    pub peak_rows_held: usize,
    /// Dual active-set iterations, including the final feasibility scan.
    pub steps: usize,
}

/// What a programme came to.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum QpOutcome {
    /// `SM_SUCCESS`: every constraint holds within the tolerance, at `y`.
    Solved(Vec<f64>),
    /// `SM_ERR`: no `y` meets the constraints, or no progress within the step limit;
    /// `proven` (`*pbProven`): shown infeasible from the rows themselves.
    Infeasible {
        /// `*pbProven`.
        proven: bool,
    },
    /// `SM_ERR_INVALID_INPUT`: `G` is not positive definite.
    NotDefinite,
}

/// A row-major element `m[i n + j]`, `SM_ERR` past its end.
fn at(m: &[f64], i: usize) -> Result<f64> {
    el(m, i)
}

/// Row `i` of the row-major `C` with `n` columns: the scans read it as one slice, the
/// same coefficients in the same order as indexing each.
fn row_of(cm: &[f64], i: usize, n: usize) -> Result<&[f64]> {
    let start = i.checked_mul(n).ok_or_else(past_table)?;
    let end = start.checked_add(n).ok_or_else(past_table)?;
    cm.get(start..end).ok_or_else(past_table)
}

/// The dual method's state (`sm_SbDualQP`'s locals): `J` (`J' G J = I`, turned as
/// constraints join), the solution, the active rows and their multipliers, and `R`. Kept
/// between calls, it continues the method on more rows ([`dual_qp_rows`] beside a curved
/// face, #2343).
pub(super) struct DualState {
    jm: Vec<f64>,
    y: Vec<f64>,
    active: Vec<usize>,
    u: Vec<f64>,
    rm: Vec<f64>,
}

/// `out = J' v` for the row-major `n x n` `J`: `out[c]` sums `J[k][c] v[k]` over `k` in order,
/// a row of `J` at a time, so memory is read along its rows and the columns' sums run abreast.
fn transposed_product(jm: &[f64], v: &[f64], n: usize, out: &mut [f64]) -> Result<()> {
    out.fill(0.0);
    let v = v.get(..n).ok_or_else(past_table)?;
    for (row, &vk) in jm.chunks_exact(n.max(1)).zip(v) {
        for (s, &x) in out.iter_mut().zip(row) {
            *s += x * vk;
        }
    }
    Ok(())
}

/// `out[k]`, the sum of `J[k][c] v[c]` over `c` from `q` in order, for the row-major `n x n` `J`:
/// [`LANES`] rows abreast, as [`scan_rows`] sums them.
fn product_from(jm: &[f64], v: &[f64], n: usize, q: usize, out: &mut [f64]) -> Result<()> {
    let v = v.get(q..n).ok_or_else(past_table)?;
    let mut rows = jm.chunks_exact(n.max(1)).map(|row| row.get(q..n));
    let mut next = || rows.next().flatten().ok_or_else(past_table);
    for four in out.chunks_mut(LANES) {
        if let [z0, z1, z2, z3] = four {
            let (r0, r1, r2, r3) = (next()?, next()?, next()?, next()?);
            let mut s = [0.0; LANES];
            for ((((&a, &b), &c), &d), &x) in r0.iter().zip(r1).zip(r2).zip(r3).zip(v) {
                s[0] += a * x;
                s[1] += b * x;
                s[2] += c * x;
                s[3] += d * x;
            }
            [*z0, *z1, *z2, *z3] = s;
            continue;
        }
        for z in four {
            let mut s = 0.0;
            for (&a, &x) in next()?.iter().zip(v) {
                s += a * x;
            }
            *z = s;
        }
    }
    Ok(())
}

/// The rotations `(j, cs, sn)` of columns `j - 1` and `j`, in order, on every row of the row-major
/// `n x n` `J`, [`TURNED`] rows abreast: each row is turned by the same operations in the same
/// order as one rotation at a time over all of them, and is in memory once instead of once for
/// each rotation.
fn turn_columns(jm: &mut [f64], n: usize, turns: &[(usize, f64, f64)]) -> Result<()> {
    let Some(&(last, _, _)) = turns.first() else {
        return Ok(());
    };
    let mut left_over = n;
    for rows in jm.chunks_mut(TURNED * n.max(1)) {
        let lanes = left_over.min(TURNED);
        left_over -= lanes;
        // column j as turned so far, one value a row
        let mut carried = [0.0; TURNED];
        for (r, c) in carried.iter_mut().enumerate().take(lanes) {
            *c = at(rows, r * n + last)?;
        }
        for &(j, cs, sn) in turns {
            let left = j.checked_sub(1).ok_or_else(past_table)?;
            for (r, c) in carried.iter_mut().enumerate().take(lanes) {
                let pair = rows
                    .get_mut(r * n + left..=r * n + j)
                    .ok_or_else(past_table)?;
                let [a, right] = pair else {
                    return Err(past_table());
                };
                let (x, b) = (*a, *c);
                *right = -sn * x + cs * b;
                *c = cs * x + sn * b;
            }
        }
        let first = turns.last().map_or(last, |t| t.0);
        let left = first.checked_sub(1).ok_or_else(past_table)?;
        for (r, &c) in carried.iter().enumerate().take(lanes) {
            *el_mut(rows, r * n + left)? = c;
        }
    }
    Ok(())
}

/// The rows [`turn_columns`] turns side by side.
const TURNED: usize = 8;

/// `sm_SbDualQP`'s start: `G = L L'`, `J = L^-T` and the unconstrained minimum; `None` where
/// `G` is not positive definite.
fn dual_start(gm: &[f64], g: &[f64], n: usize) -> Result<Option<DualState>> {
    // G = L L', J = L^-T (J' G J = I), J[r n + c] its column c. Every sum below is taken over
    // whole rows at a time, its terms in the order of the sum itself, so it comes to the same bits.
    let mut l = gm.get(..n * n).ok_or_else(past_table)?.to_vec();
    let mut column = vec![0.0; n];
    for k in 0..n {
        let s = at(&l, k * n + k)?;
        if !(s > 0.0) {
            return Ok(None);
        }
        let pivot = sqrt(s);
        *el_mut(&mut l, k * n + k)? = pivot;
        for i in k + 1..n {
            let x = el_mut(&mut l, i * n + k)?;
            *x /= pivot;
            *el_mut(&mut column, i)? = *x;
        }
        // column k's share of every element right of it, on and below the diagonal
        for i in k + 1..n {
            let lik = at(&column, i)?;
            let ljk = column.get(k + 1..=i).ok_or_else(past_table)?;
            let row = l
                .get_mut(i * n + k + 1..=i * n + i)
                .ok_or_else(past_table)?;
            for (x, &ljk) in row.iter_mut().zip(ljk) {
                *x -= lik * ljk;
            }
        }
    }
    let mut jm = vec![0.0; n * n];
    for i in (0..n).rev() {
        let (above, below) = jm
            .split_at_mut_checked((i + 1) * n)
            .ok_or_else(past_table)?;
        let row = above.get_mut(i * n..).ok_or_else(past_table)?;
        *el_mut(row, i)? = 1.0;
        for (k, solved) in (i + 1..n).zip(below.chunks_exact(n)) {
            let lki = at(&l, k * n + i)?;
            for (s, &x) in row.iter_mut().zip(solved) {
                *s -= lki * x;
            }
        }
        let lii = at(&l, i * n + i)?;
        for s in row.iter_mut() {
            *s /= lii;
        }
    }
    // the unconstrained minimum, y = -J J' g
    let mut y = vec![0.0; n];
    {
        let mut t = vec![0.0; n];
        transposed_product(&jm, g, n, &mut t)?;
        for (yr, row) in y.iter_mut().zip(jm.chunks_exact(n.max(1))) {
            for (&x, &tc) in row.iter().zip(&t) {
                *yr -= x * tc;
            }
        }
    }
    Ok(Some(DualState {
        jm,
        y,
        active: Vec::new(),
        u: Vec::new(),
        rm: vec![0.0; n * n],
    }))
}

/// `sm_SbDualQP`'s steps from `st`, over the rows `C y >= b` (`C` `m x n`, row-major); `rounding`
/// takes a row as violated only past its own rounding bound ([`violation`]). `parts`: what the rows
/// are made of, where known: the same rows are picked, with fewer of them summed.
#[allow(clippy::too_many_lines, clippy::many_single_char_names)] // the fork's one function
fn dual_run(
    st: &mut DualState,
    cm: &[f64],
    b: &[f64],
    n: usize,
    m: usize,
    tol: f64,
    rounding: bool,
    parts: Option<&Parts>,
    steps: &mut usize,
) -> Result<QpOutcome> {
    let DualState {
        jm,
        y,
        active,
        u,
        rm,
    } = st;
    let mut d = vec![0.0; n];
    let mut z = vec![0.0; n];
    let mut r = vec![0.0; n];
    let mut turns = Vec::new();
    let slack = |y: &[f64], i: usize| -> Result<f64> {
        let ci = row_of(cm, i, n)?;
        let mut s = -at(b, i)?;
        for (&c, &yk) in ci.iter().zip(y) {
            s += c * yk;
        }
        Ok(s)
    };
    let givens = |a: &mut f64, b: &mut f64| -> (f64, f64) {
        let h = det::hypot(*a, *b);
        if h == 0.0 {
            return (1.0, 0.0);
        }
        let (cs, sn) = (*a / h, *b / h);
        *a = h;
        *b = 0.0;
        (cs, sn)
    };
    // the rows a scan sums: all of them, or those `parts` leaves
    let mut left: Vec<usize> = (0..m).collect();
    let max_steps = 50 * (m + n) + 1000;
    for _ in 0..max_steps {
        if super::attempt_stopped() {
            return Err(super::attempt_stop_error());
        }
        *steps = steps.saturating_add(1);
        if let Some(parts) = parts {
            parts.can_be_worst(b, y, n, tol, &mut left)?;
        }
        let mut p = m;
        let mut worst = -tol;
        for four in left.chunks(LANES) {
            let values = scan_rows(cm, b, y, four, n, rounding)?;
            for (&i, &s) in four.iter().zip(&values) {
                if s < worst {
                    worst = s;
                    p = i;
                }
            }
        }
        if p == m {
            return Ok(QpOutcome::Solved(y.clone()));
        }
        let mut up = 0.0;
        loop {
            let q = active.len();
            transposed_product(jm, row_of(cm, p, n)?, n, &mut d)?;
            // the step in y, z = J2 d2, and in the multipliers, r = R^-1 d1
            let mut dz = 0.0;
            product_from(jm, &d, n, q, &mut z)?;
            for zk in &z {
                dz = smax(dz, zk.abs());
            }
            for i in (0..q).rev() {
                let mut s = at(&d, i)?;
                let row = rm.get(i * n + i + 1..i * n + q).ok_or_else(past_table)?;
                let solved = r.get(i + 1..q).ok_or_else(past_table)?;
                for (&x, &rj) in row.iter().zip(solved) {
                    s -= x * rj;
                }
                *el_mut(&mut r, i)? = s / at(rm, i * n + i)?;
            }
            let mut t1 = f64::INFINITY;
            let mut drop = q;
            for k in 0..q {
                let (rk, uk) = (at(&r, k)?, at(u, k)?);
                if rk > 0.0 && uk / rk < t1 {
                    t1 = uk / rk;
                    drop = k;
                }
            }
            let mut zn = 0.0;
            for (k, &zk) in z.iter().enumerate() {
                zn += zk * at(cm, p * n + k)?;
            }
            let t2 = if dz > 1.0e-14 && zn > 0.0 {
                -slack(y, p)? / zn
            } else {
                f64::INFINITY
            };
            let t = smin(t1, t2);
            if t == f64::INFINITY {
                // no step: n_p = N_A r (z = 0) with every r_k <= 0. For any feasible y,
                // n_p . y = sum r_k n_k . y <= sum r_k b_k: proven infeasible when b_p
                // exceeds that (checked here on the rows themselves, not trusted from the
                // factors)
                if !(dz <= 1.0e-14) {
                    return Ok(QpOutcome::Infeasible { proven: false });
                }
                let (mut resid, mut scale, mut bound) = (0.0, 1.0, 0.0);
                for k in 0..n {
                    let mut s = at(cm, p * n + k)?;
                    for (a, &act) in active.iter().enumerate() {
                        s -= at(&r, a)? * at(cm, act * n + k)?;
                    }
                    resid = smax(resid, s.abs());
                }
                for (a, &act) in active.iter().enumerate() {
                    bound += at(&r, a)? * at(b, act)?;
                    scale = smax(scale, at(&r, a)?.abs());
                }
                let bp = at(b, p)?;
                let proven = resid <= 1.0e-9 * scale && bp - bound > 1.0e-9 * (scale + bp.abs());
                return Ok(QpOutcome::Infeasible { proven });
            }
            if t2 != f64::INFINITY {
                for (yk, &zk) in y.iter_mut().zip(&z) {
                    *yk += t * zk;
                }
            }
            for (uk, &rk) in u.iter_mut().zip(&r) {
                *uk -= t * rk;
            }
            up += t;
            if t2 != f64::INFINITY && t == t2 {
                // p joins: d[q + 1 ..] rotated into d[q], J's columns alike
                let mut j = n.checked_sub(1).ok_or_else(past_table)?;
                turns.clear();
                while j > q {
                    let (mut dj1, mut dj) = (at(&d, j - 1)?, at(&d, j)?);
                    let (cs, sn) = givens(&mut dj1, &mut dj);
                    *el_mut(&mut d, j - 1)? = dj1;
                    *el_mut(&mut d, j)? = dj;
                    turns.push((j, cs, sn));
                    j -= 1;
                }
                turn_columns(jm, n, &turns)?;
                if !(at(&d, q)?.abs() > 1.0e-14) {
                    return Ok(QpOutcome::Infeasible { proven: false });
                }
                for i in 0..=q {
                    *el_mut(rm, i * n + q)? = at(&d, i)?;
                }
                active.push(p);
                u.push(up);
                break;
            }
            // drop leaves: its column out of R, R made triangular again by rotations of its
            // rows (J's columns alike)
            if drop >= active.len() {
                return Err(past_table());
            }
            active.remove(drop);
            u.remove(drop);
            for i in 0..q {
                for j in drop..q.saturating_sub(1) {
                    *el_mut(rm, i * n + j)? = at(rm, i * n + j + 1)?;
                }
                *el_mut(rm, i * n + q - 1)? = 0.0;
            }
            for j in drop..q.saturating_sub(1) {
                let (mut a, mut bb) = (at(rm, j * n + j)?, at(rm, (j + 1) * n + j)?);
                let (cs, sn) = givens(&mut a, &mut bb);
                *el_mut(rm, j * n + j)? = a;
                *el_mut(rm, (j + 1) * n + j)? = 0.0;
                for k in j + 1..q.saturating_sub(1) {
                    let (x1, x2) = (at(rm, j * n + k)?, at(rm, (j + 1) * n + k)?);
                    *el_mut(rm, j * n + k)? = cs * x1 + sn * x2;
                    *el_mut(rm, (j + 1) * n + k)? = -sn * x1 + cs * x2;
                }
                for k in 0..n {
                    let (x1, x2) = (at(jm, k * n + j)?, at(jm, k * n + j + 1)?);
                    *el_mut(jm, k * n + j)? = cs * x1 + sn * x2;
                    *el_mut(jm, k * n + j + 1)? = -sn * x1 + cs * x2;
                }
            }
        }
    }
    Ok(QpOutcome::Infeasible { proven: false })
}

/// `sm_SbDualQP`: the strictly convex quadratic programme `min 1/2 y' G y + g' y` subject to
/// `C y >= b`, by the dual active-set method (from the unconstrained minimum, adding the
/// most violated constraint each step and dropping those whose multipliers would turn
/// negative): `G` `n x n`, `C` `m x n`, row-major.
#[cfg(test)]
pub(super) fn dual_qp(
    gm: &[f64],
    g: &[f64],
    cm: &[f64],
    b: &[f64],
    n: usize,
    m: usize,
    tol: f64,
    rounding: bool,
) -> Result<QpOutcome> {
    let Some(mut st) = dual_start(gm, g, n)? else {
        return Ok(QpOutcome::NotDefinite);
    };
    dual_run(&mut st, cm, b, n, m, tol, rounding, None, &mut 0)
}

/// The rows a scan sums side by side ([`scan_rows`]).
const LANES: usize = 4;

/// The values a scan compares for the rows `of` (at most [`LANES`]): [`violation`] when
/// `rounding`, else the slack `C_i y - b_i`, each row summed in the same order with the same
/// operations as those compute it. Only the rows' sums are interleaved, so the processor
/// overlaps four dependent chains of additions instead of waiting on one.
fn scan_rows(
    cm: &[f64],
    b: &[f64],
    y: &[f64],
    of: &[usize],
    n: usize,
    rounding: bool,
) -> Result<[f64; LANES]> {
    let mut out = [0.0; LANES];
    let &[i0, i1, i2, i3] = of else {
        for (o, &i) in out.iter_mut().zip(of) {
            *o = if rounding {
                violation(cm, b, y, i, n)?
            } else {
                let ci = row_of(cm, i, n)?;
                let mut s = -at(b, i)?;
                for (&c, &yk) in ci.iter().zip(y) {
                    s += c * yk;
                }
                s
            };
        }
        return Ok(out);
    };
    let (r0, r1, r2, r3) = (
        row_of(cm, i0, n)?,
        row_of(cm, i1, n)?,
        row_of(cm, i2, n)?,
        row_of(cm, i3, n)?,
    );
    let bs = [at(b, i0)?, at(b, i1)?, at(b, i2)?, at(b, i3)?];
    let mut s = bs.map(|v| -v);
    let rows = r0.iter().zip(r1).zip(r2).zip(r3).zip(y);
    if rounding {
        let mut size = bs.map(f64::abs);
        for ((((&c0, &c1), &c2), &c3), &yk) in rows {
            let t = [c0 * yk, c1 * yk, c2 * yk, c3 * yk];
            for ((sj, zj), tj) in s.iter_mut().zip(size.iter_mut()).zip(t) {
                *sj += tj;
                *zj += tj.abs();
            }
        }
        for ((o, sj), zj) in out.iter_mut().zip(s).zip(size) {
            *o = sj + (n + 1) as f64 * f64::EPSILON * zj;
        }
    } else {
        for ((((&c0, &c1), &c2), &c3), &yk) in rows {
            s[0] += c0 * yk;
            s[1] += c1 * yk;
            s[2] += c2 * yk;
            s[3] += c3 * yk;
        }
        out = s;
    }
    Ok(out)
}

/// How a row is made: the sum of three vectors its group shares, each times the row's own weight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Made {
    /// The group, as its [`QpRows`] numbers it.
    pub group: usize,
    pub weights: [f64; 3],
}

/// The working set's rows by the vectors they are made of. Many rows share the same three, so
/// the three products of each group with `y` give every row's value to within a proven error, for
/// a fraction of the work of summing the rows; only those that can be the most violated by that
/// are then summed.
#[derive(Default)]
struct Parts {
    /// Each group's index in `vectors`, by its number.
    at: std::collections::BTreeMap<usize, usize>,
    /// Three vectors of `n` a group, one after the other.
    vectors: Vec<f64>,
    rows: Vec<Option<Made>>,
}

impl Parts {
    /// The next row of the working set.
    fn push(&mut self, rows: &impl QpRows, made: Option<Made>) -> Result<()> {
        let made = match made {
            Some(Made { group, weights }) => {
                let next = self.at.len();
                let index = *self.at.entry(group).or_insert(next);
                if index == next {
                    rows.vectors(group, &mut self.vectors)?;
                }
                Some(Made {
                    group: index,
                    weights,
                })
            }
            None => None,
        };
        self.rows.push(made);
        Ok(())
    }

    /// The rows, in order, that can have the least value under `-tol` at `y`, into `left`.
    ///
    /// A row's value `s` as [`scan_rows`] sums it is `c . y - b` to within `(2 n + 3) eps A`,
    /// `A = sum_f |c_f y_f| + |b|` (the sum's rounding, and with `rounding` the bound added to
    /// it). Its estimate here is `sum_k w_k (v_k . y) - b`, each `v_k . y` to within
    /// `n eps |v_k| . |y|`, and `c_f` is `sum_k w_k v_kf` to within `8 eps sum_k |w_k v_kf|`
    /// (its three products, two sums and the scaling, in the row and in `w`). So the two differ by
    /// less than `(3 n + 20) eps B`, `B = sum_k |w_k| (|v_k| . |y|) + |b| >= A` to rounding; four
    /// times `(n + 16)` leaves room for `B`'s own. Numbers too small to hold add far less than
    /// the `1e-150` parts ([`QpRows::row_made`] gives no weights where a row's are extreme). A
    /// row whose estimate is no number is left in, as is one not known to be made of vectors.
    fn can_be_worst(
        &self,
        b: &[f64],
        y: &[f64],
        n: usize,
        tol: f64,
        left: &mut Vec<usize>,
    ) -> Result<()> {
        let y_size = y.iter().fold(0.0, |s, v| s + v.abs());
        let slop = 4.0 * (n + 16) as f64 * f64::EPSILON;
        let tiny = 1.0e-150 * (1.0 + y_size);
        let mut products = Vec::with_capacity(self.at.len());
        for three in self.vectors.chunks_exact((3 * n).max(1)) {
            let (v0, rest) = three.split_at_checked(n).ok_or_else(past_table)?;
            let (v1, v2) = rest.split_at_checked(n).ok_or_else(past_table)?;
            let (mut sum, mut size) = ([0.0; 3], [0.0; 3]);
            for (((&x0, &x1), &x2), &yf) in v0.iter().zip(v1).zip(v2).zip(y) {
                let t = [x0 * yf, x1 * yf, x2 * yf];
                for ((s, z), tk) in sum.iter_mut().zip(size.iter_mut()).zip(t) {
                    *s += tk;
                    *z += tk.abs();
                }
            }
            products.push((sum, size));
        }
        let mut limit = -tol;
        let mut least = Vec::with_capacity(self.rows.len());
        for (row, &bi) in self.rows.iter().zip(b) {
            let Some(Made { group, weights }) = *row else {
                least.push(f64::NEG_INFINITY);
                continue;
            };
            let (sum, size) = el(&products, group)?;
            let (mut value, mut bound) = (-bi, bi.abs());
            for ((w, s), z) in weights.iter().zip(sum).zip(size) {
                value += w * s;
                bound += w.abs() * z;
            }
            let err = slop * bound + tiny;
            let (lo, hi) = (value - err, value + err);
            if hi.is_finite() {
                limit = smin(limit, hi);
            }
            least.push(lo);
        }
        left.clear();
        for (i, &lo) in least.iter().enumerate() {
            // (not `<=`: an estimate that is no number leaves its row in)
            let above = lo > limit;
            if !above {
                left.push(i);
            }
        }
        Ok(())
    }
}

/// Row `i`'s slack `C_i y - b_i` past its own rounding bound: the slack plus
/// `(n + 1) eps (sum_k |C_ik y_k| + |b_i|)`, the bound of its dot product's rounding. Negative
/// only where the row is violated by more than its rounding can account for.
fn violation(cm: &[f64], b: &[f64], y: &[f64], i: usize, n: usize) -> Result<f64> {
    let ci = row_of(cm, i, n)?;
    let bi = at(b, i)?;
    let mut s = -bi;
    let mut size = bi.abs();
    for (&c, &yk) in ci.iter().zip(y) {
        let t = c * yk;
        s += t;
        size += t.abs();
    }
    Ok(s + (n + 1) as f64 * f64::EPSILON * size)
}

/// Constraints addressed by stable slots, including slots that contain no row.
///
/// Row generation must be deterministic: a slot's coefficients and right-hand side
/// cannot change between a violation scan and its addition to the working set.
pub(super) trait QpRows {
    /// The number of stable slots, including skipped ones.
    fn slot_count(&self) -> usize;

    /// Cumulative exact materialization attempts, for deterministic work accounting.
    /// Providers without work instrumentation may leave this at zero.
    fn rows_built(&self) -> usize {
        0
    }

    /// Write a slot's coefficients into reusable scratch and return its right-hand side.
    /// `None` denotes a skipped slot; its scratch contents are unspecified. A present
    /// row has exactly as many coefficients as the programme has unknowns.
    fn row(&self, slot: usize, scratch: &mut Vec<f64>) -> Result<Option<f64>>;

    /// [`QpRows::row`], and what the row is made of where that is known and its weights are of
    /// ordinary size: the coefficients are then the group's three vectors
    /// ([`QpRows::vectors`]) times the weights, summed, to within `8 eps` of their terms' sizes.
    fn row_made(&self, slot: usize, scratch: &mut Vec<f64>) -> Result<Option<(f64, Option<Made>)>> {
        Ok(self.row(slot, scratch)?.map(|b| (b, None)))
    }

    /// Append group `group`'s three vectors, one after the other.
    fn vectors(&self, _group: usize, _out: &mut Vec<f64>) -> Result<()> {
        Err(past_table())
    }

    /// The first `most` of [`QpRows::violated`] in the order of slack, then slot.
    fn most_violated(
        &self,
        y: &[f64],
        tol: f64,
        taken: &[bool],
        native: bool,
        most: usize,
    ) -> Result<Vec<(f64, usize)>> {
        Ok(first_violated(self.violated(y, tol, taken, native)?, most))
    }

    /// Find unselected violated rows, retaining their stable slot identities.
    /// Providers may omit exact construction only when a bound proves a row satisfied.
    /// `native` adds the curved fill's dot-product rounding bound to the slack.
    fn violated(
        &self,
        y: &[f64],
        tol: f64,
        taken: &[bool],
        native: bool,
    ) -> Result<Vec<(f64, usize)>> {
        let mut out = Vec::new();
        let mut row = Vec::new();
        for slot in 0..self.slot_count() {
            if *taken.get(slot).ok_or_else(past_table)? {
                continue;
            }
            let Some(b) = self.row(slot, &mut row)? else {
                continue;
            };
            if row.len() != y.len() {
                return Err(past_table());
            }
            let mut slack = -b;
            let mut size = b.abs();
            for (&c, &yk) in row.iter().zip(y) {
                let t = c * yk;
                slack += t;
                if native {
                    size += t.abs();
                }
            }
            if native {
                slack += (y.len() + 1) as f64 * f64::EPSILON * size;
            }
            if slack < -tol {
                out.push((slack, slot));
            }
        }
        Ok(out)
    }
}

/// The first `most` of the violated rows, by slack and then slot: a total order on distinct rows,
/// so they are the same rows in the same order whether or not the rest is sorted behind them.
pub(super) fn first_violated(mut violated: Vec<(f64, usize)>, most: usize) -> Vec<(f64, usize)> {
    let order = |a: &(f64, usize), b: &(f64, usize)| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1));
    if most < violated.len() {
        violated.select_nth_unstable_by(most, order);
        violated.truncate(most);
    }
    violated.sort_unstable_by(order);
    violated
}

/// Dense constraints for margin probes and stored-versus-generated comparisons.
struct DenseRows<'a> {
    c: &'a [f64],
    b: &'a [f64],
    n: usize,
    m: usize,
    builds: Cell<usize>,
}

impl QpRows for DenseRows<'_> {
    fn slot_count(&self) -> usize {
        self.m
    }

    fn row(&self, slot: usize, scratch: &mut Vec<f64>) -> Result<Option<f64>> {
        self.builds.set(self.builds.get().saturating_add(1));
        let start = slot.checked_mul(self.n).ok_or_else(past_table)?;
        let end = start.checked_add(self.n).ok_or_else(past_table)?;
        let row = self.c.get(start..end).ok_or_else(past_table)?;
        scratch.clear();
        scratch.extend_from_slice(row);
        Ok(Some(at(self.b, slot)?))
    }

    fn rows_built(&self) -> usize {
        self.builds.get()
    }
}

/// `sm_SbDualQPRows`: a dual QP over many rows, few of which bind: solved on a working set
/// of rows, those violated at its solution added (the most violated first, up to a block at
/// a time) until none is. Its answer is the full programme's: a solution meets every row; a
/// set of rows with no solution is one the full set has none of either (`proven` as
/// the dense dual solver's).
///
/// Each round continues the dual method from the last round's state on the rows added
/// ([`DualState`]) instead of solving the working set afresh. The method adds rows to a
/// dual-feasible state as it goes, so the state solving one set starts the next; the
/// programme being strictly convex, its solution is the same. Planar (not `native`), that
/// state only chooses the rows: the answer is a fresh start's on the rows taken, as the
/// fork's (solidcore#3574). `native` (the curved fill's, #2343; not the fork): a row counts as
/// violated only past its own rounding bound ([`violation`]), and the continued state answers.
#[cfg(test)]
pub(super) fn dual_qp_rows(
    gm: &[f64],
    g: &[f64],
    cm: &[f64],
    b: &[f64],
    n: usize,
    m: usize,
    tol: f64,
    native: bool,
) -> Result<QpOutcome> {
    dual_qp_rows_with_stats(gm, g, cm, b, n, m, tol, native, &mut QpStats::default())
}

/// Solve a dense row source while retaining its working-set work counters.
pub(super) fn dual_qp_rows_with_stats(
    gm: &[f64],
    g: &[f64],
    cm: &[f64],
    b: &[f64],
    n: usize,
    m: usize,
    tol: f64,
    native: bool,
    stats: &mut QpStats,
) -> Result<QpOutcome> {
    dual_qp_source(
        gm,
        g,
        &DenseRows {
            c: cm,
            b,
            n,
            m,
            builds: Cell::new(0),
        },
        n,
        tol,
        native,
        stats,
    )
}

/// Solve a programme while holding only selected constraint rows. Stable source slots
/// preserve the dense programme's violation ordering even when some slots are skipped.
/// The curved fill retains its rounding-aware scan and continued dual state.
pub(super) fn dual_qp_source(
    gm: &[f64],
    g: &[f64],
    rows: &impl QpRows,
    n: usize,
    tol: f64,
    native: bool,
    stats: &mut QpStats,
) -> Result<QpOutcome> {
    let before = rows.rows_built();
    let result = dual_qp_source_inner(gm, g, rows, n, tol, native, stats);
    stats.rows_built = stats
        .rows_built
        .saturating_add(rows.rows_built().saturating_sub(before));
    result
}

fn dual_qp_source_inner(
    gm: &[f64],
    g: &[f64],
    rows: &impl QpRows,
    n: usize,
    tol: f64,
    native: bool,
    stats: &mut QpStats,
) -> Result<QpOutcome> {
    const BLOCK: usize = 2000;
    let mut taken = vec![false; rows.slot_count()];
    let mut set: Vec<usize> = Vec::new();
    // y at the unconstrained minimum: the empty set's solution
    let Some(mut state) = dual_start(gm, g, n)? else {
        // SER: the empty programme's status (SM_ERR_INVALID_INPUT; with no rows it is
        // never infeasible)
        return Ok(QpOutcome::NotDefinite);
    };
    // The unconstrained programme completes one feasibility scan with no rows.
    stats.steps = stats.steps.saturating_add(1);
    let mut y = state.y.clone();
    let mut sc: Vec<f64> = Vec::new();
    let mut sb: Vec<f64> = Vec::new();
    let mut row = Vec::new();
    let mut parts = Parts::default();
    // A planar programme continues its dual state over each block of rows to choose the next
    // block, as the curved one does; its answer (and a verdict of no solution) comes from a
    // fresh start on the rows taken, as solving each block afresh gives it. The continued
    // state's solution is the same up to rounding, so it takes the same rows, and the answer
    // is the same bits (solidcore#3574). `fresh`: the state is a fresh start's on the rows
    // taken (no rows, or the first block's run from the start, or a fresh answer).
    let mut fresh = true;
    for _ in 0..200 {
        let mut violated = rows.most_violated(&y, tol, &taken, native, BLOCK)?;
        if violated.is_empty() && !native && !fresh {
            match fresh_run(
                gm,
                g,
                &sc,
                &sb,
                n,
                set.len(),
                tol,
                &parts,
                &mut state,
                stats,
            )? {
                // the same bits: the scan just made is the one the fresh answer's would be
                QpOutcome::Solved(next) if same_bits(&next, &y) => {}
                QpOutcome::Solved(next) => {
                    y = next;
                    violated = rows.most_violated(&y, tol, &taken, native, BLOCK)?;
                }
                other => return Ok(other),
            }
        }
        if violated.is_empty() {
            return Ok(QpOutcome::Solved(y));
        }
        let take = violated.len();
        for &(_, i) in &violated {
            *el_mut(&mut taken, i)? = true;
            set.push(i);
            let (b, made) = rows.row_made(i, &mut row)?.ok_or_else(past_table)?;
            parts.push(rows, made)?;
            if row.len() != n {
                return Err(past_table());
            }
            sc.extend_from_slice(&row);
            sb.push(b);
        }
        stats.peak_rows_held = stats.peak_rows_held.max(set.len());
        // the dual state continued over the grown row set (each block's rows appended, so the
        // active indices stay valid)
        let outcome = dual_run(
            &mut state,
            &sc,
            &sb,
            n,
            set.len(),
            tol,
            native,
            Some(&parts),
            &mut stats.steps,
        )?;
        // the first block's run, from the start, is a fresh start's on its rows
        fresh = set.len() == take;
        match outcome {
            QpOutcome::Solved(next) => y = next,
            other if native || fresh => return Ok(other),
            _ => match fresh_run(
                gm,
                g,
                &sc,
                &sb,
                n,
                set.len(),
                tol,
                &parts,
                &mut state,
                stats,
            )? {
                QpOutcome::Solved(next) => {
                    y = next;
                    fresh = true;
                }
                other => return Ok(other),
            },
        }
    }
    Ok(QpOutcome::Infeasible { proven: false })
}

/// Whether two solutions are the same bits.
fn same_bits(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

/// A planar programme's solve of the rows `cm`, `b` (`m` of them) from a fresh start, as the
/// fork solves each working set; `state` becomes its state.
#[allow(clippy::too_many_arguments)] // the programme, its rows, tolerance, state and counters
fn fresh_run(
    gm: &[f64],
    g: &[f64],
    cm: &[f64],
    b: &[f64],
    n: usize,
    m: usize,
    tol: f64,
    parts: &Parts,
    state: &mut DualState,
    stats: &mut QpStats,
) -> Result<QpOutcome> {
    let Some(start) = dual_start(gm, g, n)? else {
        return Ok(QpOutcome::NotDefinite);
    };
    *state = start;
    dual_run(
        state,
        cm,
        b,
        n,
        m,
        tol,
        false,
        Some(parts),
        &mut stats.steps,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// The row-at-a-time sums and turns come to the last bit of the sums they are written for,
    /// one element at a time, whatever the size (whole groups of rows or not).
    #[test]
    fn sums_by_rows_are_the_same_bits_as_element_by_element() {
        let mut state = 7_u64;
        let mut next = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 11) as f64 / (1_u64 << 53) as f64 - 0.5
        };
        let same = |a: &[f64], b: &[f64]| assert!(same_bits(a, b), "{a:?} {b:?}");
        for n in 1..=21_usize {
            let a: Vec<f64> = (0..n * n).map(|_| next()).collect();
            let g: Vec<f64> = (0..n).map(|_| next()).collect();
            // A A' and a little on the diagonal: positive definite
            let mut gm = vec![0.0; n * n];
            for i in 0..n {
                for j in 0..n {
                    gm[i * n + j] = (0..n).map(|k| a[i * n + k] * a[j * n + k]).sum();
                }
                gm[i * n + i] += 1.0e-3;
            }
            let mut l = vec![0.0; n * n];
            for j in 0..n {
                for i in j..n {
                    let mut t = gm[i * n + j];
                    for k in 0..j {
                        t -= l[i * n + k] * l[j * n + k];
                    }
                    l[i * n + j] = if i == j { sqrt(t) } else { t / l[j * n + j] };
                }
            }
            let mut jm = vec![0.0; n * n];
            for c in 0..n {
                for i in (0..n).rev() {
                    let mut s = if i == c { 1.0 } else { 0.0 };
                    for k in i + 1..n {
                        s -= l[k * n + i] * jm[k * n + c];
                    }
                    jm[i * n + c] = s / l[i * n + i];
                }
            }
            let mut t = vec![0.0; n];
            for (c, tc) in t.iter_mut().enumerate() {
                for r in 0..n {
                    *tc += jm[r * n + c] * g[r];
                }
            }
            let mut y = vec![0.0; n];
            for (r, yr) in y.iter_mut().enumerate() {
                for (c, tc) in t.iter().enumerate() {
                    *yr -= jm[r * n + c] * tc;
                }
            }
            let start = dual_start(&gm, &g, n).unwrap().expect("positive definite");
            same(&start.jm, &jm);
            same(&start.y, &y);

            for q in 0..=n {
                let mut z = vec![0.0; n];
                product_from(&jm, &t, n, q, &mut z).unwrap();
                for (k, zk) in z.iter().enumerate() {
                    let mut s = 0.0;
                    for c in q..n {
                        s += jm[k * n + c] * t[c];
                    }
                    assert_eq!(s.to_bits(), zk.to_bits());
                }
            }

            let turns: Vec<(usize, f64, f64)> = (1..n)
                .rev()
                .map(|j| {
                    let turn = 3.0 * next();
                    (j, det::cos(turn), det::sin(turn))
                })
                .collect();
            for count in 0..=turns.len() {
                let (mut each, mut rows) = (a.clone(), a.clone());
                for &(j, cs, sn) in &turns[..count] {
                    for k in 0..n {
                        let (x, b) = (each[k * n + j - 1], each[k * n + j]);
                        each[k * n + j - 1] = cs * x + sn * b;
                        each[k * n + j] = -sn * x + cs * b;
                    }
                }
                turn_columns(&mut rows, n, &turns[..count]).unwrap();
                same(&rows, &each);
            }
        }
    }

    /// Every other slot is absent, so source indices differ from dense indices.
    struct SparseRows {
        dense: Vec<(Vec<f64>, f64)>,
    }

    impl QpRows for SparseRows {
        fn slot_count(&self) -> usize {
            2 * self.dense.len()
        }

        fn row(&self, slot: usize, scratch: &mut Vec<f64>) -> Result<Option<f64>> {
            if slot & 1 == 1 {
                return Ok(None);
            }
            let (c, b) = &self.dense[slot / 2];
            scratch.clear();
            scratch.extend_from_slice(c);
            Ok(Some(*b))
        }
    }

    fn compare(gm: &[f64], g: &[f64], rows: &SparseRows, native: bool) -> QpOutcome {
        let c: Vec<f64> = rows.dense.iter().flat_map(|(c, _)| c.clone()).collect();
        let b: Vec<f64> = rows.dense.iter().map(|(_, b)| *b).collect();
        let expected = dual_qp(gm, g, &c, &b, g.len(), b.len(), 1.0e-13, native).unwrap();
        let streamed = dual_qp_source(
            gm,
            g,
            rows,
            g.len(),
            1.0e-13,
            native,
            &mut QpStats::default(),
        )
        .unwrap();
        assert_eq!(streamed, expected);
        assert_eq!(
            streamed,
            dual_qp_rows(gm, g, &c, &b, g.len(), b.len(), 1.0e-13, native).unwrap()
        );
        streamed
    }

    #[test]
    fn generated_rows_preserve_skips_ties_and_selection() {
        let rows = SparseRows {
            dense: vec![(vec![1.0], 1.0); 4],
        };
        let mut taken = vec![false; rows.slot_count()];
        assert_eq!(
            rows.violated(&[0.0], 1.0e-13, &taken, false).unwrap(),
            vec![(-1.0, 0), (-1.0, 2), (-1.0, 4), (-1.0, 6)]
        );
        taken[0] = true;
        assert_eq!(
            rows.violated(&[0.0], 1.0e-13, &taken, false).unwrap(),
            vec![(-1.0, 2), (-1.0, 4), (-1.0, 6)]
        );
        for native in [false, true] {
            assert_eq!(
                compare(&[1.0], &[0.0], &rows, native),
                QpOutcome::Solved(vec![1.0])
            );
        }
    }

    #[test]
    fn generated_rows_preserve_infeasibility_and_nondefinite_status() {
        let rows = SparseRows {
            dense: vec![(vec![1.0], 1.0), (vec![-1.0], 0.0)],
        };
        for native in [false, true] {
            assert_eq!(
                compare(&[1.0], &[0.0], &rows, native),
                QpOutcome::Infeasible { proven: true }
            );
            assert_eq!(
                compare(&[0.0], &[0.0], &rows, native),
                QpOutcome::NotDefinite
            );
        }
    }

    #[test]
    fn native_scan_uses_the_existing_dot_product_rounding_bound() {
        let b = f64::from_bits(1.0_f64.to_bits() + 1);
        let rows = SparseRows {
            dense: vec![(vec![1.0], b)],
        };
        let taken = vec![false; rows.slot_count()];
        let raw = rows.violated(&[1.0], 0.0, &taken, false).unwrap();
        assert_eq!(raw, vec![(1.0 - b, 0)]);
        assert!(rows.violated(&[1.0], 0.0, &taken, true).unwrap().is_empty());
        let y = [0.5];
        assert_eq!(
            rows.violated(&y, 0.0, &taken, true).unwrap(),
            vec![(violation(&[1.0], &[b], &y, 0, 1).unwrap(), 0)]
        );
    }

    /// Records the selected stable slots at each scan. Rows of the first family all
    /// constrain x >= 1; once they bind, the second family requires y - x >= 0.
    struct BlockRows {
        scans: RefCell<Vec<Vec<usize>>>,
    }

    impl QpRows for BlockRows {
        fn slot_count(&self) -> usize {
            8002
        }

        fn row(&self, slot: usize, scratch: &mut Vec<f64>) -> Result<Option<f64>> {
            if slot & 1 == 1 {
                return Ok(None);
            }
            scratch.clear();
            if slot < 4002 {
                scratch.extend_from_slice(&[1.0, 0.0]);
                Ok(Some(1.0))
            } else {
                scratch.extend_from_slice(&[-1.0, 1.0]);
                Ok(Some(0.0))
            }
        }

        fn violated(
            &self,
            y: &[f64],
            tol: f64,
            taken: &[bool],
            native: bool,
        ) -> Result<Vec<(f64, usize)>> {
            self.scans.borrow_mut().push(
                taken
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &v)| v.then_some(i))
                    .collect(),
            );
            // Independent dense scan retains the source slot identity.
            let mut out = Vec::new();
            for (slot, &selected) in taken.iter().enumerate() {
                if selected || slot & 1 == 1 {
                    continue;
                }
                let (c, b) = if slot < 4002 {
                    ([1.0, 0.0], 1.0)
                } else {
                    ([-1.0, 1.0], 0.0)
                };
                let s = if native {
                    violation(&c, &[b], y, 0, 2)?
                } else {
                    -b + c[0] * y[0] + c[1] * y[1]
                };
                if s < -tol {
                    out.push((s, slot));
                }
            }
            Ok(out)
        }
    }

    #[test]
    fn generated_working_set_preserves_two_thousand_row_blocks_and_warm_starts() {
        for native in [false, true] {
            let rows = BlockRows {
                scans: RefCell::new(Vec::new()),
            };
            let mut stats = QpStats::default();
            let result = dual_qp_source(
                &[1.0, 0.0, 0.0, 1.0],
                &[0.0, 0.0],
                &rows,
                2,
                1.0e-13,
                native,
                &mut stats,
            )
            .unwrap();
            let reference = dual_qp(
                &[1.0, 0.0, 0.0, 1.0],
                &[0.0, 0.0],
                &[1.0, 0.0, -1.0, 1.0],
                &[1.0, 0.0],
                2,
                2,
                1.0e-13,
                native,
            )
            .unwrap();
            assert_eq!(result, reference);
            let QpOutcome::Solved(y) = result else {
                panic!("feasible two-row programme");
            };
            assert!(y.iter().all(|&v| (v - 1.0).abs() <= 4.0 * f64::EPSILON));
            assert_eq!(stats.peak_rows_held, 4000);
            assert!(stats.steps > 0);
            let scans = rows.scans.borrow();
            assert_eq!(scans.len(), 3);
            assert!(scans[0].is_empty());
            assert_eq!(scans[1], (0..4000).step_by(2).collect::<Vec<_>>());
            assert_eq!(scans[2].len(), 4000);
            assert!(!scans[2].contains(&4000));
            assert_eq!(
                &scans[2][2000..],
                &(4002..8002).step_by(2).collect::<Vec<_>>()
            );
        }
    }
}

//! Equilibrated null spaces and bounded correction normal to a tangent.
use crate::linalg::{rref, rref_with_rhs, Mat};

/// Euclidean length of a displacement.
pub fn length(v: &[f64]) -> f64 {
    v.iter().map(|x| x * x).sum::<f64>().sqrt()
}

/// Orthonormal basis for the kernel of a Jacobian. With `correct`, require
/// a one-dimensional kernel and also return the residual correction map.
/// Stop before each stage if `charge` refuses its work estimate.
pub fn null_space(
    j: &Mat,
    tol: f64,
    correct: bool,
    mut charge: impl FnMut(usize) -> bool,
) -> Option<(Vec<Vec<f64>>, Option<Mat>)> {
    let n = j.cols;
    if j.rows.checked_mul(n) != Some(j.data.len())
        || (correct && !j.data.iter().all(|x| x.is_finite()))
    {
        return None;
    }
    let width = if correct { n.checked_add(j.rows)? } else { n };
    j.rows.checked_mul(width)?;
    // A pivot processes at most all rows and columns. A rectangular matrix has at
    // most as many pivots as its smaller dimension.
    let reduction_work = j
        .rows
        .saturating_mul(width)
        .saturating_mul(j.rows.min(j.cols));
    if !charge(reduction_work) {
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
        let scale = inv
            .iter()
            .enumerate()
            .map(|(c, ic)| j.get(r, c).abs() * ic)
            .fold(0.0_f64, f64::max);
        if scale > 0.0 {
            if correct {
                a.set(r, n + r, 1.0 / scale);
            }
            for (c, &ic) in inv.iter().enumerate() {
                a.set(r, c, j.get(r, c) * ic / scale);
            }
        }
    }
    let pivots = if correct {
        rref_with_rhs(&mut a, n, tol)?
    } else {
        rref(&mut a, tol)
    };
    if correct && pivots.len() + 1 != n {
        return None;
    }
    // Only the free directions are orthogonalized. In a nearly determined sketch,
    // reserving work for a full basis could consume the frame before any motion.
    let free = n.saturating_sub(pivots.len());
    let basis_work = n.saturating_mul(free).saturating_mul(free);
    if !charge(basis_work) {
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
    let corrector = if correct {
        if z.len() != 1 || j.rows == 0 || !charge(n * j.rows) {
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
/// `vars` maps the rows of `map` and the unit tangent into `trial`.
/// `origin` contains the initial residuals. Before each evaluation,
/// `charge` may stop the iteration, leaving the trial untouched.
pub fn retract(
    map: &Mat,
    origin: &[f64],
    tangent: &[f64],
    vars: &[usize],
    trial: &mut [f64],
    bound: f64,
    tol: f64,
    mut charge: impl FnMut(usize) -> bool,
    residual: impl Fn(&mut [f64]) -> Vec<f64>,
) -> Option<f64> {
    let mut x = trial.to_vec();
    let mut last = f64::INFINITY;
    let mut distance = 0.0;
    if map.cols == 0
        || map.cols != origin.len()
        || map.rows != tangent.len()
        || map.rows != vars.len()
        || map.rows.checked_mul(map.cols) != Some(map.data.len())
        || vars.iter().any(|&v| v >= trial.len())
    {
        return None;
    }
    for i in 0..=6 {
        if !charge(map.rows.saturating_mul(map.cols.saturating_add(6))) {
            return None;
        }
        let mut r = residual(&mut x);
        if r.len() != map.cols || !r.iter().all(|a| a.is_finite()) {
            return None;
        }
        let error = r.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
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
        let mut delta: Vec<f64> = map
            .data
            .chunks_exact(map.cols)
            .map(|row| row.iter().zip(&r).map(|(a, b)| a * b).sum())
            .collect();
        let along: f64 = delta.iter().zip(tangent).map(|(a, b)| a * b).sum();
        for (a, b) in delta.iter_mut().zip(tangent) {
            *a -= along * b;
        }
        distance += length(&delta);
        if !distance.is_finite() || bound.is_nan() || distance > bound {
            return None;
        }
        for (&v, d) in vars.iter().zip(delta) {
            *x.get_mut(v)? += d;
        }
    }
    None
}

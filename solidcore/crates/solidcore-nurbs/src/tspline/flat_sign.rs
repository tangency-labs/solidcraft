//! Whether a flat polynomial patch keeps one side up: its Jacobian determinant bounded from below by
//! its own Bernstein coefficients, never by samples.
//!
//! A Bézier patch of degrees `p` and `q` with points `c_ij` in the plane has `S_s` of degrees
//! `(p − 1, q)` and `S_t` of `(p, q − 1)`, so `D = S_s × S_t` is a polynomial of degrees
//! `(2p − 1, 2q − 1)`, and its Bernstein coefficients are the products' ones:
//!
//! `D_kl = Σ C(p−1,i) C(p,k−i) / C(2p−1,k) · C(q,j) C(q−1,l−j) / C(2q−1,l) · (a_ij × b_(k−i)(l−j))`,
//!
//! `a` and `b` the coefficients of `S_s` and `S_t`. A polynomial lies in the hull of its
//! coefficients, so it is above a level where they all are; and a corner coefficient is a value, so
//! one at or below the level settles it the other way. Between the two the patch is halved both ways
//! (de Casteljau) and asked again, up to [`MAX_PIECES`]. What is not settled by then is not above.
//!
//! **Rounding.** Every coefficient is a sum of at most `4 (p + 1)(q + 1)` products of two
//! differences of the points, with weights that sum to 1, so its error is within `γ` of the count
//! below times `p q (2 m)²`, `m` the largest coordinate; halving takes means, which add a few
//! roundings of the same size. The level is raised by that.

use cad_geom::interval::gamma;

/// The most pieces a patch is halved into.
const MAX_PIECES: usize = 4096;
/// The roundings counted in a coefficient (module notes): the points' own sums over the functions
/// that reach a square (at most 64 of three operations), the products and the halvings.
const ROUNDINGS: usize = 1024;

fn choose(n: usize, k: usize) -> f64 {
    (0..k).fold(1.0, |c, i| c * (n - i) as f64 / (i + 1) as f64)
}

/// Whether the determinant of the patch of degrees `[p, q]` with `points` (`j (p + 1) + i`), over the
/// unit square, is shown to be above `level` everywhere. `false` for a count that does not fit.
pub(super) fn above(points: &[[f64; 2]], [p, q]: [usize; 2], level: f64) -> bool {
    if p == 0 || q == 0 || points.len() != (p + 1) * (q + 1) {
        return false;
    }
    let at = |i: usize, j: usize| {
        points
            .get(j * (p + 1) + i)
            .copied()
            .unwrap_or([f64::NAN; 2])
    };
    let step = |a: [f64; 2], b: [f64; 2], n: usize| {
        [0, 1].map(|c: usize| {
            let of = |v: [f64; 2]| if c == 0 { v[0] } else { v[1] };
            n as f64 * (of(b) - of(a))
        })
    };
    let (m, n) = (2 * p, 2 * q);
    let mut coefs = vec![0.0; m * n];
    for j in 0..=q {
        for i in 0..p {
            let a = step(at(i, j), at(i + 1, j), p);
            for l in 0..q {
                for k in 0..=p {
                    let b = step(at(k, l), at(k, l + 1), q);
                    let weight = choose(p - 1, i) * choose(p, k) / choose(m - 1, i + k)
                        * (choose(q, j) * choose(q - 1, l) / choose(n - 1, j + l));
                    if let Some(c) = coefs.get_mut((j + l) * m + i + k) {
                        *c += weight * (a[0] * b[1] - a[1] * b[0]);
                    }
                }
            }
        }
    }
    let far = points.iter().flatten().fold(0.0f64, |f, c| f.max(c.abs()));
    let level = level + gamma(ROUNDINGS) * (4 * p * q) as f64 * far * far;
    let mut pieces = 1;
    let mut open = vec![coefs];
    while let Some(c) = open.pop() {
        if c.iter().all(|&v| v > level) {
            continue;
        }
        let corners = [0, m - 1, m * (n - 1), m * n - 1];
        let held = |&k: &usize| c.get(k).is_some_and(|&v| v > level);
        pieces += 3;
        if !corners.iter().all(held) || pieces > MAX_PIECES {
            return false;
        }
        for half in halved(&c, m, false) {
            open.extend(halved(&half, m, true));
        }
    }
    true
}

/// A net of rows of `m` coefficients halved along its rows, or across them.
fn halved(net: &[f64], m: usize, across: bool) -> [Vec<f64>; 2] {
    let rows = net.len() / m.max(1);
    let (lines, count) = if across { (m, rows) } else { (rows, m) };
    let place = |line: usize, k: usize| if across { k * m + line } else { line * m + k };
    let mut out = [vec![0.0; net.len()], vec![0.0; net.len()]];
    for line in 0..lines {
        let mut row: Vec<f64> = (0..count)
            .map(|k| net.get(place(line, k)).copied().unwrap_or(f64::NAN))
            .collect();
        for k in 0..count {
            let ends = [
                (k, row.first().copied()),
                (count - 1 - k, row.last().copied()),
            ];
            for (half, (at, v)) in out.iter_mut().zip(ends) {
                if let (Some(slot), Some(v)) = (half.get_mut(place(line, at)), v) {
                    *slot = v;
                }
            }
            row = row
                .windows(2)
                .map(|w| w.iter().sum::<f64>() * 0.5)
                .collect();
        }
    }
    out
}

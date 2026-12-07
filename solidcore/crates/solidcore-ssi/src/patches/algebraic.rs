//! Implicit forms for B-spline patches: a polynomial F(x, y, z) whose zero set
//! holds the patch exactly, so that a NURBS cylinder, sphere or torus, or a
//! constructed free-form sheet of low implicit degree, gets a field like an
//! analytic surface's (`field::Field`).
//!
//! F is the null vector of the patch's composition matrix: column m holds the
//! Bernstein coefficients of monomial m composed with the patch's Bézier
//! pieces, built from their control points (no sampling), so F composed with
//! the patch is zero exactly when the matrix times F's coefficients is.
//! Degrees are tried lowest first, and one is taken only where the matrix's
//! least singular value is at the rounding (1e-13 of its largest): an exact
//! form, not a close one (a bicubic sheet's generic implicit degree is 18, but
//! the constructed sheets of the ssi-corpus have exact forms of degree 3 to
//! 10, their singular values falling 1e4-fold there and decaying smoothly
//! for a merely close fit). Then proved: composed with every piece, each
//! coefficient within 1e-11 of the terms' scale (`PROOF`). The fit proposes F; the
//! composition decides.

use crate::patches::field::Bern;
use crate::patches::patch::Patch;
use crate::patches::piece::{add_up, div_up, mul_up, norm, sub, sub_dn, Piece, V3};
use solidcore::math::det;

/// An implicit polynomial of total degree `degree` in coordinates centered on
/// `center` and scaled by `length`: Σ coef[k] x^a y^b z^c over `monomials`.
#[derive(Clone, Debug)]
pub struct Algebraic {
    /// The total degree of F.
    pub degree: usize,
    /// The largest |F| the proof met on the patch's pieces, over the scale of
    /// the terms there: how exact F is, at most `PROOF`.
    pub residual: f64,
    /// Global upper bound `max_piece (max |W^d F(P)| / w_min^d)` on `|F(P(u, v))|`
    /// across every Bézier piece of the fitted patch (independent of evaluation
    /// point `p`, so near-center `term_size` shrinkage never underestimates `|F|`).
    pub(crate) max_f_on_patch: f64,
    center: V3,
    length: f64,
    monomials: Vec<[usize; 3]>,
    coef: Vec<f64>,
}

/// A quadric's coefficients (`Algebraic::quadric`).
pub(crate) struct Quadric {
    pub center: V3,
    pub length: f64,
    pub m: [[f64; 3]; 3],
    pub w: V3,
    pub c: f64,
}

/// The highest degree tried.
pub(crate) const MAX_DEGREE: usize = 10;

/// The least singular value of the composition matrix, over its largest, at
/// which a degree has an exact form: rounding, with the matrix's conditioning.
const EXACT: f64 = 1e-13;

/// The largest coefficient of F composed with the patch, over the terms'
/// scale, that proves the patch on F = 0. Exact forms from all the rows come
/// to 1e-15 or so, from a quarter of them to 1e-12 (1e-13 sent those back to
/// all the rows, half again a hard pair's time). The subset must keep four
/// rows a column: from two, a near form, not the exact one, passed this
/// bound, and missed a touch point told to the rounding (ssi-corpus
/// `y23_fig1b_two_arcs_and_point`).
const PROOF: f64 = 1e-11;

impl Algebraic {
    /// The patch's implicit form of lowest degree, when one up to `MAX_DEGREE` is proved.
    pub fn of(patch: &Patch, index: usize) -> Option<Algebraic> {
        let mut fitter = Fitter::new(patch, index)?;
        while fitter.open() {
            if let Some(form) = fitter.next() {
                return Some(form);
            }
        }
        None
    }

    /// g = W^k F(X / W) on the piece, a Bernstein polynomial of degree k times
    /// the piece's, and the scale of its terms.
    pub fn compose(&self, piece: &Piece) -> (Bern, f64) {
        let Some(terms) = terms(piece, self.center, self.length, self.degree) else {
            // Every monomial of the degree is built (`Powers::raise`), so this
            // is not reached; a field of NaN proves nothing either way.
            let (du, dv) = (self.degree * piece.du, self.degree * piece.dv);
            let c = vec![f64::NAN; (du + 1) * (dv + 1)];
            return (Bern { du, dv, c }, f64::NAN);
        };
        let weighted: Vec<(f64, &Bern)> = self.coef.iter().copied().zip(&terms).collect();
        let m = (0..4)
            .map(|d| coordinate(piece, self.center, self.length, d).max_abs())
            .fold(0.0_f64, f64::max);
        (Bern::sum(&weighted), det::powi(m, self.degree as i32))
    }

    /// A form of degree 2 as x^T M x + 2 w · x + c in its scaled coordinates
    /// x = (p − center) / length, with that center and length.
    pub(crate) fn quadric(&self) -> Option<Quadric> {
        if self.degree != 2 {
            return None;
        }
        let mut q = Quadric {
            center: self.center,
            length: self.length,
            m: [[0.0; 3]; 3],
            w: [0.0; 3],
            c: 0.0,
        };
        for (e, &k) in self.monomials.iter().zip(&self.coef) {
            let axes: Vec<usize> = e
                .iter()
                .enumerate()
                .flat_map(|(i, &n)| std::iter::repeat_n(i, n))
                .collect();
            match axes[..] {
                [] => q.c = k,
                [i] => *q.w.get_mut(i)? = 0.5 * k,
                [i, j] if i == j => *q.m.get_mut(i)?.get_mut(i)? = k,
                [i, j] => {
                    *q.m.get_mut(i)?.get_mut(j)? = 0.5 * k;
                    *q.m.get_mut(j)?.get_mut(i)? = 0.5 * k;
                }
                _ => return None,
            }
        }
        Some(q)
    }

    /// F, its gradient (in space, not the scaled coordinates), and the size of
    /// its terms at p, Σ |c x^a y^b z^c|, for its rounding.
    pub(crate) fn value(&self, p: V3) -> (f64, V3, f64) {
        let x = [
            (p[0] - self.center[0]) / self.length,
            (p[1] - self.center[1]) / self.length,
            (p[2] - self.center[2]) / self.length,
        ];
        let power = |v: f64, e: usize| if e == 0 { 1.0 } else { det::powi(v, e as i32) };
        let mut f = 0.0;
        let mut size = 0.0;
        let mut g = [0.0; 3];
        for (m, c) in self.monomials.iter().zip(&self.coef) {
            let t = [power(x[0], m[0]), power(x[1], m[1]), power(x[2], m[2])];
            f += c * t[0] * t[1] * t[2];
            size += (c * t[0] * t[1] * t[2]).abs();
            for (k, ((gk, &mk), &xk)) in g.iter_mut().zip(m).zip(&x).enumerate() {
                if mk > 0 {
                    let d = mk as f64 * power(xk, mk - 1);
                    let others: f64 = t
                        .iter()
                        .enumerate()
                        .filter(|&(j, _)| j != k)
                        .map(|(_, &tj)| tj)
                        .product();
                    *gk += c * d * others / self.length;
                }
            }
        }
        (f, g, size)
    }

    /// The point of F = 0 that Newton reaches from p along F's gradient: p's foot
    /// to first order, for the gap at a contact. A point where F is zero to its
    /// rounding is its own foot: stepping on from there, where the gradient is
    /// small (a shell's pole), walked 0.08 away (ssi-corpus `y23_fig1g_three_points`).
    pub fn foot(&self, p: V3) -> V3 {
        let mut q = p;
        for _ in 0..50 {
            let (f, g, size) = self.value(q);
            let g2 = g[0] * g[0] + g[1] * g[1] + g[2] * g[2];
            if !(g2 > 0.0) || f.abs() <= 64.0 * f64::EPSILON * size {
                break;
            }
            let step = f / g2;
            q = [q[0] - step * g[0], q[1] - step * g[1], q[2] - step * g[2]];
            if (step * g2.sqrt()).abs() <= 1e-16 * self.length {
                break;
            }
        }
        q
    }
}

/// The search for a patch's implicit form a degree at a time, lowest first
/// (`Algebraic::of`; several patches in step, `intersect_bodies`).
impl Algebraic {
    /// Rigorous upper bound on `|W_true^d F(P_true) - W_piece^d F(P_piece)|`
    /// caused by `piece.hom_err` relative to the authoritative `Patch`.
    pub(crate) fn hom_compose_err(&self, piece: &Piece) -> Option<f64> {
        algebraic_hom_err(
            self.degree,
            self.center,
            self.length,
            &self.monomials,
            &self.coef,
            piece,
        )
    }
}

fn algebraic_hom_err(
    degree: usize,
    center: V3,
    length: f64,
    monomials: &[[usize; 3]],
    coef: &[f64],
    piece: &Piece,
) -> Option<f64> {
    if piece.is_exact_from_patch() || degree == 0 {
        return Some(0.0);
    }
    if !(length > 0.0
        && length.is_finite()
        && piece.hom_err.iter().all(|e| e.is_finite() && *e >= 0.0))
    {
        return None;
    }
    let eh = piece.hom_err;
    let ex = [
        div_up(add_up(eh[0], mul_up(center[0].abs(), eh[3])), length),
        div_up(add_up(eh[1], mul_up(center[1].abs(), eh[3])), length),
        div_up(add_up(eh[2], mul_up(center[2].abs(), eh[3])), length),
    ];
    let ew = eh[3];
    let mut m_all = 0.0_f64;
    for h in &piece.c {
        if !h.iter().all(|v| v.is_finite()) {
            return None;
        }
        for ((&hk, &ck), &ek) in h.iter().take(3).zip(&center).zip(&ex) {
            let xk = div_up(add_up(hk.abs(), mul_up(ck.abs(), h[3].abs())), length);
            m_all = m_all.max(add_up(xk, ek));
        }
        m_all = m_all.max(add_up(h[3].abs(), ew));
    }
    let mut m_pow = 1.0_f64;
    for _ in 0..degree.saturating_sub(1) {
        m_pow = mul_up(m_pow, m_all);
    }
    let mut tot = 0.0_f64;
    for (&[a, b, c], &ck) in monomials.iter().zip(coef) {
        let e = degree.saturating_sub(a + b + c);
        let d_term = add_up(
            add_up(mul_up(a as f64, ex[0]), mul_up(b as f64, ex[1])),
            add_up(mul_up(c as f64, ex[2]), mul_up(e as f64, ew)),
        );
        tot = add_up(tot, mul_up(ck.abs(), mul_up(d_term, m_pow)));
    }
    tot.is_finite().then_some(tot)
}

pub(crate) struct Fitter {
    pieces: Vec<Piece>,
    center: V3,
    length: f64,
    /// A tensor patch of degree (m, n) has an implicit form of degree 2 m n at most.
    cap: usize,
    powers: Vec<Powers>,
    degree: usize,
}

impl Fitter {
    pub fn new(patch: &Patch, index: usize) -> Option<Fitter> {
        let pieces = patch.bezier_pieces(index).ok()?;
        Self::from_pieces(pieces)
    }

    pub(crate) fn from_pieces(pieces: Vec<Piece>) -> Option<Fitter> {
        let points: Vec<V3> = pieces
            .iter()
            .flat_map(|piece| piece.points().to_vec())
            .collect();
        let mut center = [0.0; 3];
        for p in &points {
            for (ck, pk) in center.iter_mut().zip(p) {
                *ck += pk / points.len() as f64;
            }
        }
        let length = points
            .iter()
            .fold(0.0_f64, |m, p| m.max(norm(sub(*p, center))));
        if !(length > 0.0) {
            return None;
        }
        let first = pieces.first()?;
        let cap = MAX_DEGREE.min(2 * first.du * first.dv).max(1);
        let powers = pieces
            .iter()
            .map(|piece| Powers::new(piece, center, length))
            .collect();
        Some(Fitter {
            pieces,
            center,
            length,
            cap,
            powers,
            degree: 0,
        })
    }

    /// Whether degrees remain to try.
    pub fn open(&self) -> bool {
        self.degree < self.cap
    }

    /// The next degree's proved form, when it has one.
    pub fn next(&mut self) -> Option<Algebraic> {
        self.degree += 1;
        let degree = self.degree;
        let monomials = monomials(degree);
        // Column per monomial: its composition's coefficients over every piece.
        let mut columns = vec![Vec::new(); monomials.len()];
        for p in &mut self.powers {
            p.raise();
            for (column, term) in columns.iter_mut().zip(p.terms(&monomials)?) {
                column.extend_from_slice(&term.c);
            }
        }
        let full = &columns;
        let proved = |columns: &[Vec<f64>]| -> Result<Algebraic, bool> {
            let Some((coef, ratio)) = null_vector(columns) else {
                return Err(false);
            };
            if ratio > EXACT {
                return Err(false);
            }
            // The proof: F composed with every piece, from the compositions of
            // the monomials already made (each piece's coefficients a run of
            // the columns), not composed again.
            let mut start = 0;
            let mut residual = 0.0_f64;
            let mut max_f_on_patch = 0.0_f64;
            for (piece, p) in self.pieces.iter().zip(&self.powers) {
                let n = (degree * piece.du + 1) * (degree * piece.dv + 1);
                let scale = det::powi(
                    p.base.iter().fold(0.0_f64, |m, b| m.max(b.max_abs())),
                    degree as i32,
                );
                let mut largest = 0.0_f64;
                for r in start..start + n {
                    let Some(row) = full
                        .iter()
                        .zip(&coef)
                        .map(|(column, c)| column.get(r).map(|x| c * x))
                        .sum::<Option<f64>>()
                    else {
                        return Err(false);
                    };
                    largest = largest.max(row.abs());
                }
                if largest > PROOF * scale {
                    return Err(true);
                }
                let w_min = piece.c.iter().fold(f64::INFINITY, |w, h| w.min(h[3]));
                let w_min_true = sub_dn(w_min, piece.hom_err[3]);
                let hom_g_err =
                    algebraic_hom_err(degree, self.center, self.length, &monomials, &coef, piece)
                        .unwrap_or(f64::INFINITY);
                let largest_true = add_up(largest, hom_g_err);
                let w_pow = if w_min_true > 0.0 && w_min_true.is_finite() {
                    let mut p = 1.0_f64;
                    for _ in 0..degree {
                        p = crate::patches::piece::mul_dn(p, w_min_true);
                    }
                    p
                } else {
                    0.0
                };
                let f_bnd = if w_pow > 0.0 && w_pow.is_finite() && largest_true.is_finite() {
                    div_up(largest_true, w_pow)
                } else {
                    f64::INFINITY
                };
                residual = residual.max(largest / scale);
                max_f_on_patch = max_f_on_patch.max(f_bnd);
                start += n;
            }
            Ok(Algebraic {
                degree,
                residual,
                max_f_on_patch,
                center: self.center,
                length: self.length,
                monomials: monomials.clone(),
                coef,
            })
        };
        // The null vector from every stride-th row, about four a column; where
        // that one fails the proof, from them all (a sphere's pole pieces
        // repeat their coefficients, and a strided subset of them lost rank:
        // its null vector was not the sphere's, and the sphere times a plane
        // was proved at the next degree, ssi-corpus c4n_viviani_nurbs).
        let rows = columns.first().map_or(0, Vec::len);
        let stride = (rows / (4 * monomials.len())).max(1);
        if stride > 1 {
            let some: Vec<Vec<f64>> = columns
                .iter()
                .map(|c| c.iter().step_by(stride).copied().collect())
                .collect();
            match proved(&some) {
                Ok(form) => return Some(form),
                Err(false) => return None,
                Err(true) => {}
            }
        }
        proved(&columns).ok()
    }
}

/// The piece's homogeneous coordinate d (x, y, z scaled about the center, then W).
fn coordinate(piece: &Piece, center: V3, length: f64, d: usize) -> Bern {
    Bern {
        du: piece.du,
        dv: piece.dv,
        c: piece
            .c
            .iter()
            .map(|h| match (h.get(d), center.get(d)) {
                (Some(&hd), Some(&cd)) if d < 3 => (hd - cd * h[3]) / length,
                _ => h[3],
            })
            .collect(),
    }
}

/// Each monomial of `monomials(degree)`, x^a y^b z^c, composed with the piece
/// and homogenized: X^a Y^b Z^c W^(degree - a - b - c). Built a coordinate at
/// a time, each monomial of one degree from one of the degree below (a
/// product per monomial: from powers, degree 10 took three large products
/// each, most of a second a piece).
fn terms(piece: &Piece, center: V3, length: f64, degree: usize) -> Option<Vec<Bern>> {
    let mut powers = Powers::new(piece, center, length);
    for _ in 0..degree {
        powers.raise();
    }
    Some(
        powers
            .terms(&monomials(degree))?
            .into_iter()
            .cloned()
            .collect(),
    )
}

/// The homogeneous monomials of one degree composed with a piece, raised a
/// degree at a time (fitting tries every degree up to the form's, and from
/// the start each time took five times as long).
struct Powers {
    base: Vec<Bern>,
    degree: usize,
    /// Exponents [a, b, c, w], each raised in coordinate order so each is built once.
    level: std::collections::HashMap<[usize; 4], Bern>,
}

impl Powers {
    fn new(piece: &Piece, center: V3, length: f64) -> Powers {
        let base = (0..4)
            .map(|d| coordinate(piece, center, length, d))
            .collect();
        Powers {
            base,
            degree: 0,
            level: std::collections::HashMap::from([(
                [0; 4],
                Bern {
                    du: 0,
                    dv: 0,
                    c: vec![1.0],
                },
            )]),
        }
    }

    fn raise(&mut self) {
        let mut next = std::collections::HashMap::with_capacity(self.level.len() * 2);
        for (e, b) in &self.level {
            let last = e.iter().rposition(|&x| x > 0).unwrap_or(0);
            for (i, coordinate) in self.base.iter().enumerate().skip(last) {
                let mut raised = *e;
                if let Some(r) = raised.get_mut(i) {
                    *r += 1;
                }
                next.insert(raised, b.mul(coordinate));
            }
        }
        self.level = next;
        self.degree += 1;
    }

    /// Each of `monomials` (of this degree), x^a y^b z^c, homogenized; None
    /// when one is above the degree.
    fn terms(&self, monomials: &[[usize; 3]]) -> Option<Vec<&Bern>> {
        let k = self.degree;
        monomials
            .iter()
            .map(|&[a, b, c]| self.level.get(&[a, b, c, k.checked_sub(a + b + c)?]))
            .collect()
    }
}

/// The exponents [a, b, c] with a + b + c at most `degree`.
fn monomials(degree: usize) -> Vec<[usize; 3]> {
    let mut out = Vec::new();
    for total in 0..=degree {
        for a in (0..=total).rev() {
            for b in (0..=total - a).rev() {
                out.push([a, b, total - a - b]);
            }
        }
    }
    out
}

/// The unit null vector of the matrix with these columns, and its least
/// singular value over its largest; None with fewer rows than columns (a null
/// vector there says nothing). Householder QR, whose R has the matrix's
/// singular values, then inverse iteration with R for the least (two
/// triangular solves a step, a zero pivot raised to the rounding) and power
/// iteration for the largest: a few times the QR's m n^2, where a Jacobi SVD
/// of a 961 x 286 matrix took seconds.
fn null_vector(columns: &[Vec<f64>]) -> Option<(Vec<f64>, f64)> {
    let n = columns.len();
    let m = columns.first()?.len();
    if m < n || columns.iter().any(|c| c.len() != m) {
        return None;
    }
    let mut a = columns.to_vec();
    for j in 0..n {
        let head = a.get(j)?.get(j..)?;
        let norm = head.iter().map(|x| x * x).sum::<f64>().sqrt();
        if norm == 0.0 {
            continue;
        }
        let alpha = if *head.first()? > 0.0 { -norm } else { norm };
        let mut v = head.to_vec();
        *v.first_mut()? -= alpha;
        let v2: f64 = v.iter().map(|x| x * x).sum();
        if v2 == 0.0 {
            continue;
        }
        for column in a.iter_mut().skip(j) {
            let tail = column.get_mut(j..)?;
            let f = 2.0 * v.iter().zip(tail.iter()).map(|(x, y)| x * y).sum::<f64>() / v2;
            for (x, y) in tail.iter_mut().zip(&v) {
                *x -= f * y;
            }
        }
    }
    // R, upper triangular: r[i][j] = a[j][i] for i <= j (every i, j < n is
    // inside a, which has n columns of m >= n rows).
    let r = |i: usize, j: usize| {
        a.get(j)
            .and_then(|column| column.get(i))
            .copied()
            .unwrap_or(f64::NAN)
    };
    let largest_pivot = (0..n).fold(0.0_f64, |p, i| p.max(r(i, i).abs()));
    if !(largest_pivot > 0.0) {
        return None;
    }
    let floor = 1e-300_f64.max(f64::EPSILON * 1e-3 * largest_pivot);
    let pivot = |i: usize| {
        let d = r(i, i);
        if d.abs() < floor {
            floor.copysign(if d == 0.0 { 1.0 } else { d })
        } else {
            d
        }
    };
    let times = |x: &[f64]| -> Vec<f64> {
        (0..n)
            .map(|i| {
                x.iter()
                    .enumerate()
                    .skip(i)
                    .map(|(j, xj)| r(i, j) * xj)
                    .sum()
            })
            .collect()
    };
    let unit = |mut x: Vec<f64>| {
        let l = x.iter().map(|v| v * v).sum::<f64>().sqrt();
        for v in &mut x {
            *v /= l;
        }
        x
    };
    let mut x = unit((0..n).map(|i| 1.0 + 0.1 * det::sin(i as f64)).collect());
    for _ in 0..6 {
        // R^T y = x, then R z = y.
        let mut y: Vec<f64> = Vec::with_capacity(n);
        for (i, xi) in x.iter().enumerate() {
            let s: f64 = y.iter().enumerate().map(|(k, yk)| r(k, i) * yk).sum();
            y.push((xi - s) / pivot(i));
        }
        let mut z = vec![0.0; n];
        for (i, yi) in y.iter().enumerate().rev() {
            let s: f64 = z
                .iter()
                .enumerate()
                .skip(i + 1)
                .map(|(k, zk)| r(i, k) * zk)
                .sum();
            if let Some(zi) = z.get_mut(i) {
                *zi = (yi - s) / pivot(i);
            }
        }
        if !z.iter().all(|v| v.is_finite()) {
            return None;
        }
        x = unit(z);
    }
    let least = times(&x).iter().map(|v| v * v).sum::<f64>().sqrt();
    let mut big = unit(vec![1.0; n]);
    let mut most = 0.0;
    for _ in 0..30 {
        let y = times(&big);
        let back: Vec<f64> = (0..n)
            .map(|j| {
                y.iter()
                    .enumerate()
                    .take(j + 1)
                    .map(|(i, yi)| r(i, j) * yi)
                    .sum()
            })
            .collect();
        most = back.iter().map(|v| v * v).sum::<f64>().sqrt().sqrt();
        big = unit(back);
    }
    (most > 0.0).then(|| (x, least / most))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_null_vector_of_points_on_a_sphere_is_the_sphere() {
        let ms = monomials(2);
        let points: Vec<[f64; 3]> = (0..40)
            .map(|k| {
                let (a, b) = (f64::from(k) * 0.37, f64::from(k) * 0.91);
                [
                    0.8 * det::cos(a) * det::sin(b),
                    0.8 * det::sin(a) * det::sin(b),
                    0.8 * det::cos(b),
                ]
            })
            .collect();
        let columns: Vec<Vec<f64>> = ms
            .iter()
            .map(|m| {
                points
                    .iter()
                    .map(|x| {
                        det::powi(x[0], m[0] as i32)
                            * det::powi(x[1], m[1] as i32)
                            * det::powi(x[2], m[2] as i32)
                    })
                    .collect()
            })
            .collect();
        let (v, ratio) = null_vector(&columns).expect("a sphere");
        assert!(ratio < 1e-14, "{ratio}");
        // x^2 + y^2 + z^2 - 0.64, up to scale.
        let at = |e: [usize; 3]| v[ms.iter().position(|m| *m == e).unwrap()];
        let unit = at([0, 0, 0]) / -0.64;
        for e in [[2, 0, 0], [0, 2, 0], [0, 0, 2]] {
            assert!((at(e) - unit).abs() < 1e-12, "{e:?}");
        }
        for e in [
            [1, 0, 0],
            [0, 1, 0],
            [0, 0, 1],
            [1, 1, 0],
            [1, 0, 1],
            [0, 1, 1],
        ] {
            assert!(at(e).abs() < 1e-12, "{e:?}");
        }
    }
}

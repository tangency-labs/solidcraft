//! Tensor-product Bernstein polynomials on the unit square: the exact algebra the
//! offset certificates bound (products, derivatives, subdivision, coefficient bounds).
//!
//! Upstream: none (not upstream; solidcore-native, tangency-labs/solidcore#2350 §1.1).
//!
//! | Rust              | Upstream |
//! |-------------------|----------|
//! | [`Bernstein2`]    | none     |
//! | [`Binomials`]     | none     |
//! | [`Bounded`]       | none     |
//!
//! A polynomial of degrees `(du, dv)` is `sum c[i][j] B_i^du(s) B_j^dv(t)` on
//! `[0, 1]^2`. Its values lie in the convex hull of its coefficients, so
//! [`Bernstein2::min_coefficient`] and [`Bernstein2::max_coefficient`] bound it
//! (Farouki & Rajan 1987); subdividing tightens the bound.
//!
//! A [`Bounded`] polynomial carries, beside the coefficients floating point gave it, a bound
//! of their distance from the exact polynomial's: a running error bound (Higham 2002, §3.3),
//! each operation's rounding counted as `gamma` of the magnitudes it combines
//! ([`product_rounding`]) and the errors of its operands carried through.
//!
//! Deviations: none (new code). Degrees are bounded by [`MAX_DEGREE`].

use crate::error::{Result, SolidError};
use crate::nurbs::math::gamma;

const OP: &str = "offset::construction::bernstein";

/// The largest degree in either direction a product may reach: above the certificates'
/// degrees, the highest of which is the regularity test's tangent bound on a G2 round's
/// rational septic net, `q1 (x2 + c^2)` of degree 100 (`sheets::RegularityForms`).
pub const MAX_DEGREE: usize = 128;

fn invalid(reason: &'static str) -> SolidError {
    SolidError::InvalidInput {
        operation: OP,
        reason,
    }
}

/// Binomial coefficients `C(n, k)` for `n <= MAX_DEGREE * 2`, as `f64`.
#[derive(Debug, Clone)]
pub struct Binomials {
    rows: Vec<Vec<f64>>,
}

impl Default for Binomials {
    fn default() -> Self {
        Self::new()
    }
}

impl Binomials {
    /// Pascal's triangle up to `2 * MAX_DEGREE`.
    #[must_use]
    pub fn new() -> Self {
        let mut rows: Vec<Vec<f64>> = Vec::new();
        let mut row = vec![1.0];
        for _ in 0..=2 * MAX_DEGREE {
            let next: Vec<f64> = core::iter::once(1.0)
                .chain(row.windows(2).map(|w| match *w {
                    [a, b] => a + b,
                    _ => 0.0,
                }))
                .chain(core::iter::once(1.0))
                .collect();
            rows.push(row);
            row = next;
        }
        Self { rows }
    }

    /// `C(n, k)`; zero for `k > n`.
    #[must_use]
    pub fn get(&self, n: usize, k: usize) -> f64 {
        self.rows
            .get(n)
            .and_then(|r| r.get(k))
            .copied()
            .unwrap_or(0.0)
    }

    /// Row `n` (`C(n, 0..=n)`), or empty if `n` is out of bounds.
    #[must_use]
    pub fn row(&self, n: usize) -> &[f64] {
        self.rows.get(n).map_or(&[], Vec::as_slice)
    }
}

/// The rows [`Bernstein2::values_on`] keeps on hand for a low degree.
const LOW_ROWS: usize = 8;

/// A tensor-product Bernstein polynomial on `[0, 1]^2`.
#[derive(Debug, Clone, PartialEq)]
pub struct Bernstein2 {
    du: usize,
    dv: usize,
    /// `c[i * (dv + 1) + j]`.
    c: Vec<f64>,
}

impl Bernstein2 {
    /// The polynomial of degrees `(du, dv)` with coefficients `c` (row `i` holds
    /// `c[i][0..=dv]`).
    ///
    /// # Errors
    ///
    /// `InvalidInput` when `c` does not hold `(du + 1) (dv + 1)` values or a degree
    /// exceeds [`MAX_DEGREE`].
    pub fn new(du: usize, dv: usize, c: Vec<f64>) -> Result<Self> {
        if du > MAX_DEGREE || dv > MAX_DEGREE {
            return Err(invalid("Bernstein degree too large"));
        }
        if c.len() != (du + 1) * (dv + 1) {
            return Err(invalid("Bernstein coefficient count"));
        }
        Ok(Self { du, dv, c })
    }

    /// The constant `x`.
    #[must_use]
    pub fn constant(x: f64) -> Self {
        Self {
            du: 0,
            dv: 0,
            c: vec![x],
        }
    }

    /// The degrees `(du, dv)`.
    #[must_use]
    pub const fn degrees(&self) -> (usize, usize) {
        (self.du, self.dv)
    }

    /// The coefficients, row by row.
    #[must_use]
    pub fn coefficients(&self) -> &[f64] {
        &self.c
    }

    fn rows(&self) -> impl Iterator<Item = &[f64]> + '_ {
        self.c.chunks(self.dv + 1)
    }

    /// The smallest coefficient: a lower bound of the polynomial on the square.
    #[must_use]
    pub fn min_coefficient(&self) -> f64 {
        self.c.iter().copied().fold(f64::INFINITY, f64::min)
    }

    /// The largest coefficient: an upper bound of the polynomial on the square.
    #[must_use]
    pub fn max_coefficient(&self) -> f64 {
        self.c.iter().copied().fold(f64::NEG_INFINITY, f64::max)
    }

    /// Whether every coefficient is finite. An overflow leaves an infinite or NaN coefficient,
    /// which the coefficients' extremes pass over (`f64::min` and `f64::max` drop a NaN), so a
    /// form that is not finite bounds nothing.
    #[must_use]
    pub fn is_finite(&self) -> bool {
        self.c.iter().all(|x| x.is_finite())
    }

    /// The largest coefficient magnitude: a bound of `|f|` on the square.
    #[must_use]
    pub fn max_abs_coefficient(&self) -> f64 {
        self.c.iter().fold(0.0, |m, x| m.max(x.abs()))
    }

    /// `x * self`.
    #[must_use]
    pub fn scale(&self, x: f64) -> Self {
        Self {
            du: self.du,
            dv: self.dv,
            c: self.c.iter().map(|c| c * x).collect(),
        }
    }

    /// The product `self * other`, of degrees the sums of theirs.
    ///
    /// # Errors
    ///
    /// `InvalidInput` when a degree of the product exceeds [`MAX_DEGREE`].
    pub fn mul(&self, other: &Self, b: &Binomials) -> Result<Self> {
        const STACK_SCALED: usize = 1024;
        let (du, dv) = (self.du + other.du, self.dv + other.dv);
        if du > MAX_DEGREE || dv > MAX_DEGREE {
            return Err(invalid("Bernstein product degree too large"));
        }
        let width_a = self.dv + 1;
        let width_b = other.dv + 1;
        let out_width = dv + 1;

        // Pre-scale both factors' coefficients (`c * C(du, i) * C(dv, j)`, in that exact
        // multiplication order) using direct row slices. Small/medium factors stay on the stack.
        let mut a_stack = [0.0_f64; STACK_SCALED];
        let mut b_stack = [0.0_f64; STACK_SCALED];
        let mut a_heap = Vec::new();
        let mut b_heap = Vec::new();
        let a_scaled: &mut [f64] = if let Some(s) = a_stack.get_mut(..self.c.len()) {
            s
        } else {
            a_heap.resize(self.c.len(), 0.0);
            &mut a_heap
        };
        let b_scaled: &mut [f64] = if let Some(s) = b_stack.get_mut(..other.c.len()) {
            s
        } else {
            b_heap.resize(other.c.len(), 0.0);
            &mut b_heap
        };

        let row_au = b.row(self.du);
        let row_av = b.row(self.dv);
        for ia in 0..=self.du {
            let bu = row_au.get(ia).copied().unwrap_or(0.0);
            let start = ia * width_a;
            if let (Some(ra), Some(dst_row)) = (
                self.c.get(start..start + width_a),
                a_scaled.get_mut(start..start + width_a),
            ) {
                for ((dst, &x), &bv) in dst_row.iter_mut().zip(ra).zip(row_av) {
                    *dst = x * bu * bv;
                }
            }
        }

        let row_bu = b.row(other.du);
        let row_bv = b.row(other.dv);
        let mut other_all_finite = true;
        for ib in 0..=other.du {
            let bu = row_bu.get(ib).copied().unwrap_or(0.0);
            let start = ib * width_b;
            if let (Some(rb), Some(dst_row)) = (
                other.c.get(start..start + width_b),
                b_scaled.get_mut(start..start + width_b),
            ) {
                for ((dst, &y), &bv) in dst_row.iter_mut().zip(rb).zip(row_bv) {
                    let s = y * bu * bv;
                    other_all_finite &= s.is_finite();
                    *dst = s;
                }
            }
        }

        let row_du = b.row(du);
        let row_dv = b.row(dv);
        let mut out = vec![0.0; (du + 1) * out_width];
        let mut row_acc = [0.0_f64; MAX_DEGREE + 1];

        // Compute one output row `i` at a time in a stack-resident L1D buffer, walking `ia`
        // (and `ja` within each `(ia, ib)` pair) in strictly increasing order so every cell's
        // floating-point addition order is bit-for-bit identical to the reference loop.
        for i in 0..=du {
            let Some(acc) = row_acc.get_mut(..out_width) else {
                continue;
            };
            acc.fill(0.0);
            let ia_lo = i.saturating_sub(other.du);
            let ia_hi = i.min(self.du);
            for ia in ia_lo..=ia_hi {
                let ib = i - ia;
                let (Some(ra), Some(rb)) = (
                    a_scaled.get(ia * width_a..(ia + 1) * width_a),
                    b_scaled.get(ib * width_b..(ib + 1) * width_b),
                ) else {
                    continue;
                };
                let mut ja = 0;
                if width_b >= 4 {
                    if let (
                        Some(&[rb0, rb1, rb2]),
                        Some(&[rb_m3, rb_m2, rb_m1]),
                        Some(r0),
                        Some(r1),
                        Some(r2),
                        Some(r3),
                    ) = (
                        rb.first_chunk::<3>(),
                        rb.last_chunk::<3>(),
                        rb.get(3..width_b),
                        rb.get(2..width_b - 1),
                        rb.get(1..width_b - 2),
                        rb.get(0..width_b - 3),
                    ) {
                        while let Some(&[x0, x1, x2, x3]) =
                            ra.get(ja..ja + 4).and_then(|s| s.first_chunk::<4>())
                        {
                            if other_all_finite && x0 == 0.0 && x1 == 0.0 && x2 == 0.0 && x3 == 0.0
                            {
                                ja += 4;
                                continue;
                            }
                            if let Some(a_win) = acc.get_mut(ja..ja + width_b + 3) {
                                if let Some([a0, a1, a2]) = a_win.first_chunk_mut::<3>() {
                                    *a0 += x0 * rb0;
                                    *a1 = (*a1 + x0 * rb1) + x1 * rb0;
                                    *a2 = ((*a2 + x0 * rb2) + x1 * rb1) + x2 * rb0;
                                }
                                if let Some(dst) = a_win.get_mut(3..width_b) {
                                    for ((((slot, &y0), &y1), &y2), &y3) in
                                        dst.iter_mut().zip(r0).zip(r1).zip(r2).zip(r3)
                                    {
                                        *slot = (((*slot + x0 * y0) + x1 * y1) + x2 * y2) + x3 * y3;
                                    }
                                }
                                if let Some([ae0, ae1, ae2]) = a_win.last_chunk_mut::<3>() {
                                    *ae0 = ((*ae0 + x1 * rb_m1) + x2 * rb_m2) + x3 * rb_m3;
                                    *ae1 = (*ae1 + x2 * rb_m1) + x3 * rb_m2;
                                    *ae2 += x3 * rb_m1;
                                }
                            }
                            ja += 4;
                        }
                    }
                }
                while let Some(&x) = ra.get(ja) {
                    if !(other_all_finite && x == 0.0) {
                        if let Some(dst) = acc.get_mut(ja..ja + width_b) {
                            for (slot, &y) in dst.iter_mut().zip(rb) {
                                *slot += x * y;
                            }
                        }
                    }
                    ja += 1;
                }
            }
            let b_du_i = row_du.get(i).copied().unwrap_or(0.0);
            if let Some(out_row) = out.get_mut(i * out_width..(i + 1) * out_width) {
                for ((dst, &val), &b_dv_j) in out_row.iter_mut().zip(acc.iter()).zip(row_dv) {
                    *dst = val / (b_du_i * b_dv_j);
                }
            }
        }
        Self::new(du, dv, out)
    }

    /// The same polynomial written in degrees `(du, dv)` (at least its own).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a degree below the polynomial's own or above [`MAX_DEGREE`].
    pub fn elevate(&self, du: usize, dv: usize, b: &Binomials) -> Result<Self> {
        if du < self.du || dv < self.dv {
            return Err(invalid("Bernstein elevation below the degree"));
        }
        if du == self.du && dv == self.dv {
            return Ok(self.clone());
        }
        let ones = Self::new(
            du - self.du,
            dv - self.dv,
            vec![1.0; (du - self.du + 1) * (dv - self.dv + 1)],
        )?;
        self.mul(&ones, b)
    }

    /// `self + x * other`, in the larger of the two degrees.
    ///
    /// # Errors
    ///
    /// Those of [`Self::elevate`].
    pub fn add_scaled(&self, other: &Self, x: f64, b: &Binomials) -> Result<Self> {
        let (du, dv) = (self.du.max(other.du), self.dv.max(other.dv));
        let a = self.elevate(du, dv, b)?;
        let o = other.elevate(du, dv, b)?;
        let c = a.c.iter().zip(&o.c).map(|(p, q)| p + x * q).collect();
        Self::new(du, dv, c)
    }

    /// `self + other`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::elevate`].
    pub fn add(&self, other: &Self, b: &Binomials) -> Result<Self> {
        self.add_scaled(other, 1.0, b)
    }

    /// `self - other`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::elevate`].
    pub fn sub(&self, other: &Self, b: &Binomials) -> Result<Self> {
        self.add_scaled(other, -1.0, b)
    }

    /// The partial derivative in the first parameter (degree `du - 1`; the zero
    /// polynomial of degree `(0, dv)` for a constant in it).
    #[must_use]
    pub fn deriv_u(&self) -> Self {
        if self.du == 0 {
            return Self {
                du: 0,
                dv: self.dv,
                c: vec![0.0; self.dv + 1],
            };
        }
        let k = self.du as f64;
        let width = self.dv + 1;
        let mut c = vec![0.0; self.du * width];
        for i in 0..self.du {
            if let (Some(a), Some(b), Some(dst)) = (
                self.c.get(i * width..(i + 1) * width),
                self.c.get((i + 1) * width..(i + 2) * width),
                c.get_mut(i * width..(i + 1) * width),
            ) {
                for ((out, &x), &y) in dst.iter_mut().zip(a).zip(b) {
                    *out = k * (y - x);
                }
            }
        }
        Self {
            du: self.du - 1,
            dv: self.dv,
            c,
        }
    }

    /// The partial derivative in the second parameter.
    #[must_use]
    pub fn deriv_v(&self) -> Self {
        if self.dv == 0 {
            return Self {
                du: self.du,
                dv: 0,
                c: vec![0.0; self.du + 1],
            };
        }
        let k = self.dv as f64;
        let mut c = vec![0.0; (self.du + 1) * self.dv];
        let mut dst = c.iter_mut();
        for r in self.rows() {
            for w in r.windows(2) {
                if let (&[x, y], Some(slot)) = (w, dst.next()) {
                    *slot = k * (y - x);
                }
            }
        }
        Self {
            du: self.du,
            dv: self.dv - 1,
            c,
        }
    }

    fn transpose(&self) -> Self {
        let mut c = Vec::with_capacity(self.c.len());
        for j in 0..=self.dv {
            c.extend(self.c.iter().skip(j).step_by(self.dv + 1));
        }
        Self {
            du: self.dv,
            dv: self.du,
            c,
        }
    }

    /// `self(v, u)`: swaps the two parameters.
    #[must_use]
    pub fn transpose_uv(&self) -> Self {
        self.transpose()
    }

    /// `self(u, 1 - v)`: reverses the second parameter.
    #[must_use]
    pub fn flip_v(&self) -> Self {
        let mut c = Vec::new();
        for row in self.rows() {
            c.extend(row.iter().rev().copied());
        }
        Self {
            du: self.du,
            dv: self.dv,
            c,
        }
    }

    /// The linear polynomial `1 - v` on `[0, 1]^2`.
    #[must_use]
    pub fn one_minus_v() -> Self {
        Self {
            du: 0,
            dv: 1,
            c: vec![1.0, 0.0],
        }
    }

    /// Exact quotient `self(u, v) / (1 - v)` when `self.dv >= 1` and every `v = 1`
    /// coefficient is `0.0`: each surviving coefficient is `c[i][j] * dv / (dv - j)`.
    #[must_use]
    pub fn div_v1(&self) -> Option<Self> {
        if self.dv == 0 {
            return None;
        }
        let mut c = Vec::new();
        #[allow(clippy::cast_precision_loss)]
        let dv_f = self.dv as f64;
        for row in self.rows() {
            let (&last, head) = row.split_last()?;
            if last != 0.0 {
                return None;
            }
            for (j, &val) in head.iter().enumerate() {
                #[allow(clippy::cast_precision_loss)]
                let denom = (self.dv - j) as f64;
                c.push((val * dv_f) / denom);
            }
        }
        Some(Self {
            du: self.du,
            dv: self.dv - 1,
            c,
        })
    }

    /// The two halves of the polynomial split at `t` of the second parameter, each
    /// reparametrised to `[0, 1]` (de Casteljau).
    #[must_use]
    pub fn split_v(&self, t: f64) -> (Self, Self) {
        let width = self.dv + 1;
        let mut left = vec![0.0; self.c.len()];
        let mut right = vec![0.0; self.c.len()];
        let mut cur = [0.0_f64; MAX_DEGREE + 1];
        if let Some(cur_slice) = cur.get_mut(..width) {
            for (i, row) in self.rows().enumerate() {
                let start = i * width;
                if let (Some(l_row), Some(r_row)) = (
                    left.get_mut(start..start + width),
                    right.get_mut(start..start + width),
                ) {
                    split_1d_into(row, t, cur_slice, l_row, r_row);
                }
            }
        }
        (
            Self {
                du: self.du,
                dv: self.dv,
                c: left,
            },
            Self {
                du: self.du,
                dv: self.dv,
                c: right,
            },
        )
    }

    /// The two halves split at `t` of the first parameter.
    #[must_use]
    pub fn split_u(&self, t: f64) -> (Self, Self) {
        let rows = self.du + 1;
        let cols = self.dv + 1;
        let mut left = vec![0.0; self.c.len()];
        let mut right = vec![0.0; self.c.len()];
        let mut col = [0.0_f64; MAX_DEGREE + 1];
        let mut cur = [0.0_f64; MAX_DEGREE + 1];
        let mut l_col = [0.0_f64; MAX_DEGREE + 1];
        let mut r_col = [0.0_f64; MAX_DEGREE + 1];
        if let (Some(col_s), Some(cur_s), Some(l_s), Some(r_s)) = (
            col.get_mut(..rows),
            cur.get_mut(..rows),
            l_col.get_mut(..rows),
            r_col.get_mut(..rows),
        ) {
            for j in 0..cols {
                for (i, slot) in col_s.iter_mut().enumerate() {
                    if let Some(&v) = self.c.get(i * cols + j) {
                        *slot = v;
                    }
                }
                split_1d_into(col_s, t, cur_s, l_s, r_s);
                for (i, (&lv, &rv)) in l_s.iter().zip(r_s.iter()).enumerate() {
                    if let Some(slot) = left.get_mut(i * cols + j) {
                        *slot = lv;
                    }
                    if let Some(slot) = right.get_mut(i * cols + j) {
                        *slot = rv;
                    }
                }
            }
        }
        (
            Self {
                du: self.du,
                dv: self.dv,
                c: left,
            },
            Self {
                du: self.du,
                dv: self.dv,
                c: right,
            },
        )
    }

    /// The polynomial on `[u0, u1] x [v0, v1]` (inside the square), reparametrised to
    /// the unit square.
    #[must_use]
    pub fn restrict(&self, u0: f64, u1: f64, v0: f64, v1: f64) -> Self {
        let mut p = self.clone();
        if u0 > 0.0 {
            p = p.split_u(u0).1;
        }
        if u1 < 1.0 {
            p = p.split_u((u1 - u0) / (1.0 - u0)).0;
        }
        if v0 > 0.0 {
            p = p.split_v(v0).1;
        }
        if v1 < 1.0 {
            p = p.split_v((v1 - v0) / (1.0 - v0)).0;
        }
        p
    }

    /// The values at every `(us[i], vs[j])`, as `out[i][j]`, from the Bernstein basis tables
    /// `bu` (`bu[k][i]`: basis function `k` of degree `du` at `us[i]`, [`basis_table`]) and
    /// `bv` (the same for `dv` at `vs[j]`): one tensor product, where [`Self::eval`] runs de
    /// Casteljau at each point. The same polynomial, its rounding differing by a few ULPs.
    /// `None` where the tables are not of this polynomial's degrees.
    #[must_use]
    pub fn values_on<const N: usize>(
        &self,
        bu: &[[f64; N]],
        bv: &[[f64; N]],
    ) -> Option<[[f64; N]; N]> {
        if bu.len() != self.du + 1 || bv.len() != self.dv + 1 {
            return None;
        }
        // a low degree's rows in a small array: clearing one for the highest degree the forms
        // take cost more than the product itself
        if self.du < LOW_ROWS {
            self.values_by_rows::<N, LOW_ROWS>(bu, bv)
        } else {
            self.values_by_rows::<N, { MAX_DEGREE + 1 }>(bu, bv)
        }
    }

    /// [`Self::values_on`] with room for `ROWS` rows of coefficients, at least `du + 1`.
    fn values_by_rows<const N: usize, const ROWS: usize>(
        &self,
        bu: &[[f64; N]],
        bv: &[[f64; N]],
    ) -> Option<[[f64; N]; N]> {
        // along v first: row k of the coefficients at every vs[j]
        let mut along_v = [[0.0; N]; ROWS];
        for (row, out) in self.rows().zip(along_v.iter_mut()) {
            for (&cj, b) in row.iter().zip(bv) {
                for (o, &bj) in out.iter_mut().zip(b) {
                    *o += cj * bj;
                }
            }
        }
        let mut out = [[0.0; N]; N];
        for (k, b) in bu.iter().enumerate() {
            let col = along_v.get(k)?;
            for (o_row, &bk) in out.iter_mut().zip(b) {
                for (o, &x) in o_row.iter_mut().zip(col) {
                    *o += bk * x;
                }
            }
        }
        Some(out)
    }

    /// The value at `(u, v)` (de Casteljau).
    #[must_use]
    pub fn eval(&self, u: f64, v: f64) -> f64 {
        // up to MAX_DEGREE both ways on the stack (the same steps, no allocation)
        const STACK: usize = MAX_DEGREE + 1;
        if self.du < STACK && self.dv < STACK && self.c.len() == (self.du + 1) * (self.dv + 1) {
            let mut column = [0.0; STACK];
            let mut cur = [0.0; STACK];
            for (slot, r) in column.iter_mut().zip(self.rows()) {
                *slot = eval_1d_in(r, v, &mut cur);
            }
            return eval_1d_in(column.get(..=self.du).unwrap_or(&[]), u, &mut cur);
        }
        let mut scratch = Vec::new();
        let column: Vec<f64> = self.rows().map(|r| eval_1d(r, v, &mut scratch)).collect();
        eval_1d(&column, u, &mut scratch)
    }
}

/// de Casteljau's halves of the Bernstein coefficients `c` at `t`, reduced in place in `cur`
/// without heap allocation (`left`, `right`, and `cur` all have length `c.len()`).
fn split_1d_into(c: &[f64], t: f64, cur: &mut [f64], left: &mut [f64], right: &mut [f64]) {
    let n = c.len();
    if n == 0 || cur.len() < n || left.len() < n || right.len() < n {
        return;
    }
    for (dst, &src) in cur.iter_mut().zip(c) {
        *dst = src;
    }
    let one_minus_t = 1.0 - t;
    for (step, l_slot) in left.iter_mut().take(n).enumerate() {
        let len = n - step;
        if let Some(active) = cur.get_mut(..len) {
            if let Some(&first) = active.first() {
                *l_slot = first;
            }
            if let (Some(&last), Some(r_slot)) = (active.last(), right.get_mut(len - 1)) {
                *r_slot = last;
            }
            for i in 0..len.saturating_sub(1) {
                if let Some([a, b]) = active
                    .get_mut(i..=i + 1)
                    .and_then(|s| s.first_chunk_mut::<2>())
                {
                    *a = one_minus_t * *a + t * *b;
                }
            }
        }
    }
}

/// [`eval_1d`] in the buffer `buf` (at least as long as `c`, else in a new one).
fn eval_1d_in(c: &[f64], t: f64, buf: &mut [f64]) -> f64 {
    match buf.get_mut(..c.len()) {
        Some(cur) => {
            for (slot, &x) in cur.iter_mut().zip(c) {
                *slot = x;
            }
            casteljau(cur, t)
        }
        None => eval_1d(c, t, &mut Vec::new()),
    }
}

/// The value at `t` of the Bernstein coefficients `c` (de Casteljau), reduced in place in
/// `cur` (its contents are replaced; passed in so one buffer serves many calls).
fn eval_1d(c: &[f64], t: f64, cur: &mut Vec<f64>) -> f64 {
    cur.clear();
    cur.extend_from_slice(c);
    casteljau(cur, t)
}

/// de Casteljau's value at `t` of the coefficients in `cur`, overwriting them. Each level
/// replaces `cur[i]` by `(1 - t) cur[i] + t cur[i + 1]`, walking down from the end so each
/// right neighbour is still the previous level's.
fn casteljau(cur: &mut [f64], t: f64) -> f64 {
    let mut len = cur.len();
    while len > 1 {
        len -= 1;
        let Some((last, head)) = cur.get_mut(..=len).and_then(<[f64]>::split_last_mut) else {
            break;
        };
        let mut right = *last;
        for x in head.iter_mut().rev() {
            let a = *x;
            *x = (1.0 - t) * a + t * right;
            right = a;
        }
    }
    cur.first().copied().unwrap_or(0.0)
}

/// A vector of three [`Bernstein2`]: a polynomial map of the square into space.
pub type Bernstein3 = [Bernstein2; 3];

/// `a . b`.
///
/// # Errors
///
/// Those of [`Bernstein2::mul`].
pub fn dot(a: &Bernstein3, b: &Bernstein3, bi: &Binomials) -> Result<Bernstein2> {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    ax.mul(bx, bi)?
        .add(&ay.mul(by, bi)?, bi)?
        .add(&az.mul(bz, bi)?, bi)
}

/// `a x b`.
///
/// # Errors
///
/// Those of [`Bernstein2::mul`].
pub fn cross(a: &Bernstein3, b: &Bernstein3, bi: &Binomials) -> Result<Bernstein3> {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    Ok([
        ay.mul(bz, bi)?.sub(&az.mul(by, bi)?, bi)?,
        az.mul(bx, bi)?.sub(&ax.mul(bz, bi)?, bi)?,
        ax.mul(by, bi)?.sub(&ay.mul(bx, bi)?, bi)?,
    ])
}

/// `a + b`, componentwise.
///
/// # Errors
///
/// Those of [`Bernstein2::add`].
pub fn add3(a: &Bernstein3, b: &Bernstein3, bi: &Binomials) -> Result<Bernstein3> {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    Ok([ax.add(bx, bi)?, ay.add(by, bi)?, az.add(bz, bi)?])
}

/// `x * a`, componentwise.
#[must_use]
pub fn scale3(a: &Bernstein3, x: f64) -> Bernstein3 {
    let [ax, ay, az] = a;
    [ax.scale(x), ay.scale(x), az.scale(x)]
}

/// `a - b`, componentwise.
///
/// # Errors
///
/// Those of [`Bernstein2::sub`].
pub fn sub3(a: &Bernstein3, b: &Bernstein3, bi: &Binomials) -> Result<Bernstein3> {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    Ok([ax.sub(bx, bi)?, ay.sub(by, bi)?, az.sub(bz, bi)?])
}

/// `a * s`, componentwise by the scalar polynomial `s`.
///
/// # Errors
///
/// Those of [`Bernstein2::mul`].
pub fn mul3(a: &Bernstein3, s: &Bernstein2, bi: &Binomials) -> Result<Bernstein3> {
    let [ax, ay, az] = a;
    Ok([ax.mul(s, bi)?, ay.mul(s, bi)?, az.mul(s, bi)?])
}

/// The componentwise first-parameter derivative.
#[must_use]
pub fn deriv_u3(a: &Bernstein3) -> Bernstein3 {
    let [x, y, z] = a;
    [x.deriv_u(), y.deriv_u(), z.deriv_u()]
}

/// The componentwise second-parameter derivative.
#[must_use]
pub fn deriv_v3(a: &Bernstein3) -> Bernstein3 {
    let [x, y, z] = a;
    [x.deriv_v(), y.deriv_v(), z.deriv_v()]
}

/// The componentwise restriction ([`Bernstein2::restrict`]).
#[must_use]
pub fn restrict3(a: &Bernstein3, u0: f64, u1: f64, v0: f64, v1: f64) -> Bernstein3 {
    let [x, y, z] = a;
    [
        x.restrict(u0, u1, v0, v1),
        y.restrict(u0, u1, v0, v1),
        z.restrict(u0, u1, v0, v1),
    ]
}

/// The componentwise value.
#[must_use]
pub fn eval3(a: &Bernstein3, u: f64, v: f64) -> crate::math::Vec3 {
    let [x, y, z] = a;
    crate::math::Vec3::new(x.eval(u, v), y.eval(u, v), z.eval(u, v))
}

/// The rounded operations behind one coefficient of a Bernstein product of degrees
/// `(du, dv)` ([`Bernstein2::mul`]), relative to the product of the factors' largest
/// coefficient magnitudes. Each of the at most `(du + 1)(dv + 1)` terms multiplies each
/// factor's coefficient by two binomials and the two together, five products; the binomials
/// come from Pascal's triangle, sums of positive numbers rounded past `2^53`, so one of row
/// `n` is within `gamma(n)`, and the four of a term are of rows adding to `du + dv`. The sum
/// takes a rounding per term, and the quotient two binomials of rows `du` and `dv` and two
/// divisions. By Vandermonde's identity the weights of each sum add to 1, so the terms'
/// magnitudes add to at most the factors' largest magnitudes multiplied. A degree elevation
/// is a product with ones and counts the same.
#[must_use]
pub fn product_rounding(du: usize, dv: usize) -> usize {
    let terms = du.saturating_add(1).saturating_mul(dv.saturating_add(1));
    du.saturating_add(dv)
        .saturating_mul(2)
        .saturating_add(terms)
        .saturating_add(7)
}

/// `x` raised past the rounding of the few operations that computed it from nonnegative
/// terms (at most 8, each within the unit roundoff of its value), so a bound computed in
/// floating point is a bound, and past underflow. Below the normal range a rounding is
/// absolute, at most half the least subnormal, in the operation counted as well as in the
/// bound's own arithmetic; one `f64::MIN_POSITIVE` (2^-1022) covers far more of them than
/// any form takes (2^51 times the least subnormal).
pub(crate) fn rounded_up(x: f64) -> f64 {
    x * (1.0 + gamma(16)) + f64::MIN_POSITIVE
}

/// A polynomial as floating point computed it, and `err`, a bound of every coefficient's
/// distance from the coefficient the same operations on the exact operands give (a running
/// error bound, Higham 2002, §3.3; underflow aside, as in the standard model).
#[derive(Debug, Clone)]
pub struct Bounded {
    /// The polynomial as computed.
    pub f: Bernstein2,
    /// The bound of its coefficients' distance from the exact ones.
    pub err: f64,
}

impl Bounded {
    /// `f`, exact.
    #[must_use]
    pub const fn exact(f: Bernstein2) -> Self {
        Self { f, err: 0.0 }
    }

    /// Whether every coefficient and the bound are finite ([`Bernstein2::is_finite`]).
    #[must_use]
    pub fn is_finite(&self) -> bool {
        self.err.is_finite() && self.f.is_finite()
    }

    /// The product: the operands' errors carried (`|a| e_b + e_a |b| + e_a e_b`) and the
    /// product's own rounding ([`product_rounding`]).
    ///
    /// # Errors
    ///
    /// Those of [`Bernstein2::mul`].
    pub fn mul(&self, other: &Self, b: &Binomials) -> Result<Self> {
        let f = self.f.mul(&other.f, b)?;
        let (ma, mb) = (self.f.max_abs_coefficient(), other.f.max_abs_coefficient());
        let (du, dv) = f.degrees();
        let carried = ma * other.err + self.err * mb + self.err * other.err;
        // `ma * mb` first: `gamma * ma` alone can underflow before the larger factor
        let err = rounded_up(carried + gamma(product_rounding(du, dv)) * (ma * mb));
        Ok(Self { f, err })
    }

    /// `self + x * other` ([`Bernstein2::add_scaled`]): both raised to the larger degrees
    /// (a product with ones each), then two roundings per coefficient.
    ///
    /// # Errors
    ///
    /// Those of [`Bernstein2::add_scaled`].
    pub fn add_scaled(&self, other: &Self, x: f64, b: &Binomials) -> Result<Self> {
        let f = self.f.add_scaled(&other.f, x, b)?;
        let (du, dv) = f.degrees();
        let size = self.f.max_abs_coefficient() + x.abs() * other.f.max_abs_coefficient();
        let ops = product_rounding(du, dv).saturating_add(2);
        let err = rounded_up(self.err + x.abs() * other.err + gamma(ops) * size);
        Ok(Self { f, err })
    }

    /// `self - other`.
    ///
    /// # Errors
    ///
    /// Those of [`Bernstein2::add_scaled`].
    pub fn sub(&self, other: &Self, b: &Binomials) -> Result<Self> {
        self.add_scaled(other, -1.0, b)
    }

    /// `self + other`.
    ///
    /// # Errors
    ///
    /// Those of [`Bernstein2::add_scaled`].
    pub fn add(&self, other: &Self, b: &Binomials) -> Result<Self> {
        self.add_scaled(other, 1.0, b)
    }

    /// `x * self`: one rounding.
    #[must_use]
    pub fn scale(&self, x: f64) -> Self {
        let f = self.f.scale(x);
        let err = rounded_up(x.abs() * self.err + gamma(1) * f.max_abs_coefficient());
        Self { f, err }
    }

    /// The first-parameter derivative: each coefficient `n (c_(i+1) - c_i)`, two roundings
    /// of its own value, and twice `n` times the carried error.
    #[must_use]
    pub fn deriv_u(&self) -> Self {
        let f = self.f.deriv_u();
        #[allow(clippy::cast_precision_loss)]
        let n = self.f.degrees().0 as f64;
        let err = rounded_up(2.0 * n * self.err + gamma(2) * f.max_abs_coefficient());
        Self { f, err }
    }

    /// The second-parameter derivative, as [`Self::deriv_u`].
    #[must_use]
    pub fn deriv_v(&self) -> Self {
        let f = self.f.deriv_v();
        #[allow(clippy::cast_precision_loss)]
        let n = self.f.degrees().1 as f64;
        let err = rounded_up(2.0 * n * self.err + gamma(2) * f.max_abs_coefficient());
        Self { f, err }
    }

    /// One quarter of the square: `[0, 1/2]` in the first parameter, or `[1/2, 1]` where
    /// `upper_u`, and the same in the second with `upper_v` ([`Bernstein2::restrict`]): one
    /// de Casteljau split at 1/2 in each parameter, `du + dv` levels that each halve exactly
    /// and add with one rounding, convex combinations that carry the error unchanged.
    #[must_use]
    pub fn quarter(&self, upper_u: bool, upper_v: bool) -> Self {
        let (u0, u1) = if upper_u { (0.5, 1.0) } else { (0.0, 0.5) };
        let (v0, v1) = if upper_v { (0.5, 1.0) } else { (0.0, 0.5) };
        let f = self.f.restrict(u0, u1, v0, v1);
        let (du, dv) = f.degrees();
        let err = rounded_up(self.err + gamma(du + dv) * self.f.max_abs_coefficient());
        Self { f, err }
    }

    /// The halves `[0, 1/2]` and `[1/2, 1]` of the first parameter (`along_u`) or of the
    /// second ([`Bernstein2::split_u`], [`Bernstein2::split_v`]): one de Casteljau split, as
    /// [`Self::quarter`] in one parameter, its levels each halving exactly and adding with one
    /// rounding, convex combinations that carry the error unchanged.
    #[must_use]
    pub fn halves(&self, along_u: bool) -> (Self, Self) {
        let (du, dv) = self.f.degrees();
        let (low, high, levels) = if along_u {
            let (l, h) = self.f.split_u(0.5);
            (l, h, du)
        } else {
            let (l, h) = self.f.split_v(0.5);
            (l, h, dv)
        };
        let err = rounded_up(self.err + gamma(levels) * self.f.max_abs_coefficient());
        (Self { f: low, err }, Self { f: high, err })
    }

    /// One half of the square along `u`: `[0, 1/2]` or `[1/2, 1]` (`du` de Casteljau levels).
    #[must_use]
    pub fn half_u(&self, upper: bool) -> Self {
        let (u0, u1) = if upper { (0.5, 1.0) } else { (0.0, 0.5) };
        let f = self.f.restrict(u0, u1, 0.0, 1.0);
        let (du, _) = f.degrees();
        let err = rounded_up(self.err + gamma(du) * self.f.max_abs_coefficient());
        Self { f, err }
    }

    /// One half of the square along `v`: `[0, 1/2]` or `[1/2, 1]` (`dv` de Casteljau levels).
    #[must_use]
    pub fn half_v(&self, upper: bool) -> Self {
        let (v0, v1) = if upper { (0.5, 1.0) } else { (0.0, 0.5) };
        let f = self.f.restrict(0.0, 1.0, v0, v1);
        let (_, dv) = f.degrees();
        let err = rounded_up(self.err + gamma(dv) * self.f.max_abs_coefficient());
        Self { f, err }
    }

    /// The polynomial on `[u0, u1] x [v0, v1]` (inside the square), reparametrised to the
    /// unit square ([`Bernstein2::restrict`]): at most two de Casteljau splits in each
    /// parameter, `2 (du + dv)` levels in all, each a convex combination `(1 - t) a + t b`
    /// rounded three times (`1 - t`, the products, the sum; `gamma(3)` of the coefficients'
    /// size) that carries the error with weights summing to within `gamma(1)` of one. The
    /// split points are rounded, so the polynomial is that on a box within a few ulps of the
    /// one asked for; a caller that must cover a box widens it by that much.
    #[must_use]
    pub fn restrict(&self, u0: f64, u1: f64, v0: f64, v1: f64) -> Self {
        let f = self.f.restrict(u0, u1, v0, v1);
        let (du, dv) = f.degrees();
        let levels = 2 * (du + dv);
        let err = rounded_up(
            self.err * (1.0 + gamma(levels))
                + gamma(3 * levels) * self.f.max_abs_coefficient().max(f.max_abs_coefficient()),
        );
        Self { f, err }
    }

    /// `self(v, u)` with the same error bound.
    #[must_use]
    pub fn transpose_uv(&self) -> Self {
        Self {
            f: self.f.transpose_uv(),
            err: self.err,
        }
    }

    /// `self(u, 1 - v)` with the same error bound.
    #[must_use]
    pub fn flip_v(&self) -> Self {
        Self {
            f: self.f.flip_v(),
            err: self.err,
        }
    }

    /// Exact quotient `self / (1 - v)` when the exact polynomial vanishes identically on `v = 1`
    /// (every `v = 1` coefficient of `self.f` is `0.0`). Each surviving coefficient is multiplied
    /// by `dv / (dv - j) <= dv`, so the carried error grows by at most `dv`, plus two roundings
    /// of the quotient.
    #[must_use]
    pub fn div_v1(&self) -> Option<Self> {
        let f = self.f.div_v1()?;
        #[allow(clippy::cast_precision_loss)]
        let dv = self.f.degrees().1 as f64;
        let err = rounded_up(dv * self.err + gamma(2) * f.max_abs_coefficient());
        Some(Self { f, err })
    }
}

/// A vector of three [`Bounded`].
pub type Bounded3 = [Bounded; 3];

/// `a . b` with its error bound, as [`dot`].
///
/// # Errors
///
/// Those of [`Bernstein2::mul`].
pub fn dot_bounded(a: &Bounded3, b: &Bounded3, bi: &Binomials) -> Result<Bounded> {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    ax.mul(bx, bi)?
        .add(&ay.mul(by, bi)?, bi)?
        .add(&az.mul(bz, bi)?, bi)
}

/// `a x b` with its error bound, as [`cross`].
///
/// # Errors
///
/// Those of [`Bernstein2::mul`].
pub fn cross_bounded(a: &Bounded3, b: &Bounded3, bi: &Binomials) -> Result<Bounded3> {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    Ok([
        ay.mul(bz, bi)?.sub(&az.mul(by, bi)?, bi)?,
        az.mul(bx, bi)?.sub(&ax.mul(bz, bi)?, bi)?,
        ax.mul(by, bi)?.sub(&ay.mul(bx, bi)?, bi)?,
    ])
}

/// `a - b` with its error bound, as [`sub3`].
///
/// # Errors
///
/// Those of [`Bernstein2::sub`].
pub fn sub3_bounded(a: &Bounded3, b: &Bounded3, bi: &Binomials) -> Result<Bounded3> {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    Ok([ax.sub(bx, bi)?, ay.sub(by, bi)?, az.sub(bz, bi)?])
}

/// `a * s` with its error bound, as [`mul3`].
///
/// # Errors
///
/// Those of [`Bernstein2::mul`].
pub fn mul3_bounded(a: &Bounded3, s: &Bounded, bi: &Binomials) -> Result<Bounded3> {
    let [ax, ay, az] = a;
    Ok([ax.mul(s, bi)?, ay.mul(s, bi)?, az.mul(s, bi)?])
}

/// The componentwise first-parameter derivative with its error bound.
#[must_use]
pub fn deriv_u3_bounded(a: &Bounded3) -> Bounded3 {
    let [x, y, z] = a;
    [x.deriv_u(), y.deriv_u(), z.deriv_u()]
}

/// The componentwise second-parameter derivative with its error bound.
#[must_use]
pub fn deriv_v3_bounded(a: &Bounded3) -> Bounded3 {
    let [x, y, z] = a;
    [x.deriv_v(), y.deriv_v(), z.deriv_v()]
}

/// `a + b` componentwise with its error bound.
///
/// # Errors
///
/// Those of [`Bernstein2::add`].
pub fn add3_bounded(a: &Bounded3, b: &Bounded3, bi: &Binomials) -> Result<Bounded3> {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    Ok([ax.add(bx, bi)?, ay.add(by, bi)?, az.add(bz, bi)?])
}

/// `x * a` componentwise with its error bound.
#[must_use]
pub fn scale3_bounded(a: &Bounded3, x: f64) -> Bounded3 {
    let [ax, ay, az] = a;
    [ax.scale(x), ay.scale(x), az.scale(x)]
}

/// `a(u, 1 - v)` componentwise.
#[must_use]
pub fn flip_v3(a: &Bernstein3) -> Bernstein3 {
    let [x, y, z] = a;
    [x.flip_v(), y.flip_v(), z.flip_v()]
}

/// `a(v, u)` componentwise.
#[must_use]
pub fn transpose_uv3(a: &Bernstein3) -> Bernstein3 {
    let [x, y, z] = a;
    [x.transpose_uv(), y.transpose_uv(), z.transpose_uv()]
}

/// `a / (1 - v)` componentwise when every component vanishes on `v = 1`.
#[must_use]
pub fn div_v1_3(a: &Bernstein3) -> Option<Bernstein3> {
    let [x, y, z] = a;
    Some([x.div_v1()?, y.div_v1()?, z.div_v1()?])
}

/// `a / (1 - v)` componentwise with its error bound when every component vanishes on `v = 1`.
#[must_use]
pub fn div_v1_3_bounded(a: &Bounded3) -> Option<Bounded3> {
    let [x, y, z] = a;
    Some([x.div_v1()?, y.div_v1()?, z.div_v1()?])
}

/// The polynomials of `a`, without their bounds.
#[must_use]
pub fn unbounded3(a: Bounded3) -> Bernstein3 {
    let [x, y, z] = a;
    [x.f, y.f, z.f]
}

/// The Bernstein basis of degree `n` at the parameters `ts`: `out[k][i]` is
/// `C(n, k) ts[i]^k (1 - ts[i])^(n - k)`, for [`Bernstein2::values_on`]. `None` past
/// [`MAX_DEGREE`].
#[must_use]
pub fn basis_table<const N: usize>(n: usize, ts: &[f64; N]) -> Option<Vec<[f64; N]>> {
    if n > MAX_DEGREE {
        return None;
    }
    let mut out = Vec::new();
    let mut binom = 1.0_f64;
    for k in 0..=n {
        let mut row = [0.0; N];
        for (slot, &t) in row.iter_mut().zip(ts) {
            let (mut a, mut b) = (1.0_f64, 1.0_f64);
            for _ in 0..k {
                a *= t;
            }
            for _ in k..n {
                b *= 1.0 - t;
            }
            *slot = binom * a * b;
        }
        out.push(row);
        // C(n, k + 1) = C(n, k) (n - k) / (k + 1)
        #[allow(clippy::cast_precision_loss)] // n <= MAX_DEGREE
        {
            binom = binom * (n - k) as f64 / (k + 1) as f64;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    /// The tensor product of basis tables is the de Casteljau value at every grid point, to a
    /// few ULPs of the coefficients' size, for each degree pair up to cubic by quartic.
    #[test]
    fn values_on_a_grid_are_de_casteljau_s() {
        let ts: [f64; 7] = core::array::from_fn(|i| (i as f64 + 0.5) / 7.0);
        for du in 0..=3 {
            for dv in 0..=4 {
                let c: Vec<f64> = (0..(du + 1) * (dv + 1))
                    .map(|k| ((k * 7919) % 101) as f64 * 0.37 - 15.0)
                    .collect();
                let scale = c.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
                let p = Bernstein2::new(du, dv, c).unwrap();
                let (bu, bv) = (basis_table(du, &ts).unwrap(), basis_table(dv, &ts).unwrap());
                let grid = p.values_on(&bu, &bv).unwrap();
                for (i, row) in grid.iter().enumerate() {
                    for (j, &x) in row.iter().enumerate() {
                        let want = p.eval(ts[i], ts[j]);
                        assert!(
                            (x - want).abs() <= 1e-14 * scale.max(1.0),
                            "{du} {dv} {i} {j}: {x} {want}"
                        );
                    }
                }
                // tables of other degrees are refused
                assert!(p
                    .values_on(&basis_table(du + 1, &ts).unwrap(), &bv)
                    .is_none());
            }
        }
    }

    use super::*;
    use crate::geom::expansion;
    use crate::math::det;

    fn poly(du: usize, dv: usize, f: impl Fn(usize, usize) -> f64) -> Bernstein2 {
        let mut c = Vec::new();
        for i in 0..=du {
            for j in 0..=dv {
                c.push(f(i, j));
            }
        }
        Bernstein2::new(du, dv, c).unwrap()
    }

    /// The product, written as it was before its second factor's scaled coefficients were
    /// made once: every coefficient of both factors scaled inside the loop.
    fn mul_reference(a: &Bernstein2, o: &Bernstein2, b: &Binomials) -> Vec<f64> {
        let (du, dv) = (a.du + o.du, a.dv + o.dv);
        let mut out = vec![0.0; (du + 1) * (dv + 1)];
        for (ia, ra) in a.rows().enumerate() {
            for (ja, &x) in ra.iter().enumerate() {
                let x = x * b.get(a.du, ia) * b.get(a.dv, ja);
                for (ib, rb) in o.rows().enumerate() {
                    let row = (ia + ib) * (dv + 1);
                    for (jb, &y) in rb.iter().enumerate() {
                        let y = y * b.get(o.du, ib) * b.get(o.dv, jb);
                        if let Some(slot) = out.get_mut(row + ja + jb) {
                            *slot += x * y;
                        }
                    }
                }
            }
        }
        for (i, row) in out.chunks_mut(dv + 1).enumerate() {
            for (j, slot) in row.iter_mut().enumerate() {
                *slot /= b.get(du, i) * b.get(dv, j);
            }
        }
        out
    }

    /// The product is the same bits as the product computed with every coefficient scaled in
    /// the loop, over degrees from constants to unequal (3, 5) by (4, 2) and ones (elevation).
    #[test]
    fn the_product_keeps_its_bits() {
        let b = Binomials::new();
        let wobble = |seed: f64| {
            move |i: usize, j: usize| {
                #[allow(clippy::cast_precision_loss)]
                let (x, y) = (i as f64, j as f64);
                det::sin(seed * (x + 1.3) * (y + 0.7))
                    * det::powi(10f64, (i + 2 * j) as i32 % 5 - 2)
                    + seed
            }
        };
        for (da, db) in [
            ((0, 0), (0, 0)),
            ((0, 0), (2, 3)),
            ((1, 0), (1, 1)),
            ((3, 5), (4, 2)),
            ((2, 2), (2, 2)),
            ((6, 1), (0, 7)),
            ((9, 11), (10, 8)),
            ((16, 13), (12, 15)),
        ] {
            for seed in [0.37, -1.9, 12.25] {
                let a = poly(da.0, da.1, wobble(seed));
                let o = poly(db.0, db.1, wobble(seed * 0.5 + 0.1));
                let ones = poly(db.0, db.1, |_, _| 1.0);
                let sparse = poly(da.0, da.1, |i, j| {
                    if (i + j) % 3 == 0 {
                        0.0
                    } else {
                        wobble(seed)(i, j)
                    }
                });
                for (lhs, other) in [(&a, &o), (&a, &ones), (&sparse, &o)] {
                    let got = lhs.mul(other, &b).unwrap();
                    let want = mul_reference(lhs, other, &b);
                    let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
                    assert_eq!(
                        bits(got.coefficients()),
                        bits(&want),
                        "{da:?} {db:?} {seed}"
                    );
                }
            }
        }
    }

    const SAMPLES: [f64; 5] = [0.0, 0.2, 0.5, 0.7, 1.0];

    #[test]
    fn product_derivative_split_and_elevation_agree_with_values() {
        let b = Binomials::new();
        let p = poly(2, 1, |i, j| (i as f64) * 1.5 - (j as f64) + 0.25);
        let q = poly(1, 3, |i, j| det::sin((i + 2 * j) as f64));
        let pq = p.mul(&q, &b).unwrap();
        let e = p.elevate(4, 3, &b).unwrap();
        let du = pq.deriv_u();
        let (l, r) = pq.split_u(0.3);
        let s = pq.restrict(0.1, 0.6, 0.2, 0.9);
        let h = 1e-6;
        for &u in &SAMPLES {
            for &v in &SAMPLES {
                let want = p.eval(u, v) * q.eval(u, v);
                assert!((pq.eval(u, v) - want).abs() < 1e-12);
                assert!((e.eval(u, v) - p.eval(u, v)).abs() < 1e-12);
                let fd = (pq.eval((u + h).min(1.0), v) - pq.eval((u - h).max(0.0), v))
                    / ((u + h).min(1.0) - (u - h).max(0.0));
                assert!((du.eval(u, v) - fd).abs() < 1e-5, "{u} {v}");
                let lv = l.eval(u, v);
                assert!((lv - pq.eval(0.3 * u, v)).abs() < 1e-12);
                assert!((r.eval(u, v) - pq.eval(0.3 + 0.7 * u, v)).abs() < 1e-12);
                let sv = s.eval(u, v);
                assert!((sv - pq.eval(0.1 + 0.5 * u, 0.2 + 0.7 * v)).abs() < 1e-12);
                assert!(pq.min_coefficient() <= want && want <= pq.max_coefficient());
            }
        }
    }

    #[test]
    fn degrees_past_the_bound_are_refused() {
        let b = Binomials::new();
        let p = poly(MAX_DEGREE, 0, |_, _| 1.0);
        assert!(p.mul(&poly(1, 0, |_, _| 1.0), &b).is_err());
        assert!(Bernstein2::new(1, 1, vec![0.0; 3]).is_err());
    }

    /// The row width `dv + 1` is never zero and cannot overflow: `new` refuses a
    /// degree past [`MAX_DEGREE`] before it counts coefficients, and splitting,
    /// restricting and transposing keep the degrees.
    #[test]
    fn extreme_degrees_neither_panic_nor_change_values() {
        assert!(Bernstein2::new(usize::MAX, usize::MAX, Vec::new()).is_err());
        assert!(Bernstein2::new(0, MAX_DEGREE + 1, vec![0.0; MAX_DEGREE + 2]).is_err());
        let k = Bernstein2::constant(2.5);
        let wide = poly(0, MAX_DEGREE, |_, j| 1.0 + (j as f64) * 0.01);
        let tall = poly(MAX_DEGREE, 0, |i, _| 1.0 - (i as f64) * 0.01);
        for p in [&k, &wide, &tall] {
            let (lu, ru) = p.split_u(0.4);
            let (lv, rv) = p.split_v(0.4);
            let s = p.restrict(0.1, 0.9, 0.2, 0.8);
            for &u in &SAMPLES {
                for &v in &SAMPLES {
                    assert!((lu.eval(u, v) - p.eval(0.4 * u, v)).abs() < 1e-9);
                    assert!((ru.eval(u, v) - p.eval(0.4 + 0.6 * u, v)).abs() < 1e-9);
                    assert!((lv.eval(u, v) - p.eval(u, 0.4 * v)).abs() < 1e-9);
                    assert!((rv.eval(u, v) - p.eval(u, 0.4 + 0.6 * v)).abs() < 1e-9);
                    assert!((s.eval(u, v) - p.eval(0.1 + 0.8 * u, 0.2 + 0.6 * v)).abs() < 1e-9);
                }
            }
            assert_eq!(lu.degrees(), p.degrees());
            assert_eq!(rv.degrees(), p.degrees());
        }
    }

    /// Whether `|c - e / den| <= err`, exactly: `|c den - e| <= err den` in expansions,
    /// `e` the exact numerator and `den > 0` exact.
    fn within(c: f64, e: &[f64], den: f64, err: f64) -> bool {
        let diff = expansion::sub(&expansion::product(c, den).unwrap(), e);
        let room = expansion::product(err, den).unwrap();
        expansion::sign(&expansion::sub(&room, &diff)) >= 0
            && expansion::sign(&expansion::add(&room, &diff)) >= 0
    }

    /// Coefficients of both signs over five decades, none a short binary fraction.
    fn mixed(du: usize, dv: usize, seed: f64) -> Bernstein2 {
        poly(du, dv, |i, j| {
            let k = (i * (dv + 1) + j) as f64;
            det::sin((k + seed) * 0.7) * det::powi(10f64, (i + 2 * j) as i32 % 5 - 2) + 1.0 / 3.0
        })
    }

    /// The weights of the exact half `[0, 1/2]` (`left`) or `[1/2, 1]` of degree `n` on
    /// coefficient `j` of the new coefficient `i`, dyadic, so exact.
    fn half_weight(b: &Binomials, n: usize, i: usize, j: usize, left: bool) -> f64 {
        let (k, m) = if left {
            (i, j)
        } else {
            (n - i, j.wrapping_sub(i))
        };
        if m > k {
            return 0.0;
        }
        b.get(k, m) * det::powi(0.5f64, k as i32)
    }

    /// The exact product of `fa` and `fb`, coefficient by coefficient (row by row): the
    /// numerator, an expansion, and the denominator `C(du, i) C(dv, j)`, exact.
    fn exact_product(b: &Binomials, fa: &Bernstein2, fb: &Bernstein2) -> Vec<(Vec<f64>, f64)> {
        let ((au, av), (bu, bv)) = (fa.degrees(), fb.degrees());
        let (du, dv) = (au + bu, av + bv);
        let mut out = Vec::new();
        for i in 0..=du {
            for j in 0..=dv {
                let mut sum = vec![0.0];
                for (ia, ra) in fa.rows().enumerate() {
                    for (ja, &x) in ra.iter().enumerate() {
                        for (ib, rb) in fb.rows().enumerate() {
                            for (jb, &y) in rb.iter().enumerate() {
                                if ia + ib != i || ja + jb != j {
                                    continue;
                                }
                                let w =
                                    b.get(au, ia) * b.get(av, ja) * b.get(bu, ib) * b.get(bv, jb);
                                let xy = expansion::product(x, y).unwrap();
                                sum = expansion::add(&sum, &expansion::scale(&xy, w).unwrap());
                            }
                        }
                    }
                }
                out.push((sum, b.get(du, i) * b.get(dv, j)));
            }
        }
        out
    }

    /// [`Bounded::mul`] and [`Bounded::quarter`] hold each coefficient within their bound of
    /// the exact one, checked in exact arithmetic (`geom::expansion`): the product's
    /// coefficient times `C(du, i) C(dv, j)` against the exact sum of its terms, and a
    /// quarter of the product, taken as exact, against its exact de Casteljau weights. The
    /// rounding happens (some coefficient is off the exact one) and is counted.
    #[test]
    fn the_counted_rounding_holds_the_exact_coefficients() {
        let b = Binomials::new();
        let (fa, fb) = (mixed(3, 2, 0.1), mixed(4, 3, 0.9));
        let p = Bounded::exact(fa.clone())
            .mul(&Bounded::exact(fb.clone()), &b)
            .unwrap();
        let (du, dv) = p.f.degrees();
        let mut rounded = 0;
        for (k, (sum, den)) in exact_product(&b, &fa, &fb).iter().enumerate() {
            let c = p.f.coefficients()[k];
            assert!(within(c, sum, *den, p.err), "product {k}");
            rounded += usize::from(!within(c, sum, *den, 0.0));
        }
        assert!(rounded > 0);
        for (u0, v0) in [(0.0, 0.5), (0.5, 0.0)] {
            let q = Bounded::exact(p.f.clone()).quarter(u0 > 0.0, v0 > 0.0);
            let mut rounded = 0;
            for i in 0..=du {
                for j in 0..=dv {
                    let mut sum = vec![0.0];
                    for (k, row) in p.f.rows().enumerate() {
                        for (l, &x) in row.iter().enumerate() {
                            let w = half_weight(&b, du, i, k, u0 == 0.0)
                                * half_weight(&b, dv, j, l, v0 == 0.0);
                            if w != 0.0 {
                                sum = expansion::add(&sum, &expansion::product(x, w).unwrap());
                            }
                        }
                    }
                    let c = q.f.coefficients()[i * (dv + 1) + j];
                    assert!(within(c, &sum, 1.0, q.err), "quarter {u0} {v0} {i} {j}");
                    rounded += usize::from(!within(c, &sum, 1.0, 0.0));
                }
            }
            assert!(rounded > 0);
        }
    }

    /// Below the normal range a rounding is absolute, not relative: half the least
    /// subnormal `t` rounds to 0. The half split of `[t, t]` (exactly `t` on the square)
    /// gives its second coefficient as 0, and the bound covers that.
    #[test]
    fn a_rounding_below_the_normal_range_is_counted() {
        let t = f64::from_bits(1);
        let f = Bounded::exact(Bernstein2::new(1, 0, vec![t, t]).unwrap());
        let q = f.quarter(false, false);
        assert_eq!(q.f.coefficients(), &[t, 0.0]);
        for &c in q.f.coefficients() {
            assert!((c - t).abs() <= q.err, "{c} {}", q.err);
        }
        // `3 t` times `(1 + 2^-52) 2^1023` is `3 2^-51 + 3 2^-103` exactly, rounded by
        // `2^-103`, while `gamma * 3 t` alone underflows to 0
        let (a, b) = (3.0 * t, (1.0 + f64::EPSILON) * det::powi(2f64, 1023));
        let p = Bounded::exact(Bernstein2::constant(a))
            .mul(&Bounded::exact(Bernstein2::constant(b)), &Binomials::new())
            .unwrap();
        let exact = [3.0 * det::powi(2f64, -103), 3.0 * det::powi(2f64, -51)];
        let c = p.f.coefficients()[0];
        assert!(!within(c, &exact, 1.0, 0.0));
        assert!(within(c, &exact, 1.0, p.err), "{}", p.err);
    }

    /// [`Bounded::add_scaled`], [`Bounded::scale`], the derivatives and [`Bounded::mul`] of
    /// an operand that is itself off the exact polynomial `g` by up to its bound: each result
    /// is within its bound of the same operation on `g`, in exact arithmetic, so the operands'
    /// bounds are carried as well as each operation's own rounding counted.
    #[test]
    fn the_counted_rounding_carries_through_sums_scalings_and_derivatives() {
        let b = Binomials::new();
        let (g, h) = (mixed(3, 2, 0.1), mixed(3, 2, 0.9));
        let e = 8.0 * f64::EPSILON * g.max_abs_coefficient();
        let off = poly(3, 2, |i, j| {
            let c = g.coefficients()[i * 3 + j];
            if (i + j) % 2 == 0 {
                c + 0.5 * e
            } else {
                c - 0.25 * e
            }
        });
        let a = Bounded { f: off, err: e };
        let x = -0.7;
        let gc = g.coefficients();
        let s = a.add_scaled(&Bounded::exact(h.clone()), x, &b).unwrap();
        for (k, &c) in s.f.coefficients().iter().enumerate() {
            let want = expansion::add(
                &[gc[k]],
                &expansion::product(x, h.coefficients()[k]).unwrap(),
            );
            assert!(within(c, &want, 1.0, s.err), "sum {k}");
        }
        let t = a.scale(x);
        for (k, &c) in t.f.coefficients().iter().enumerate() {
            let want = expansion::product(x, gc[k]).unwrap();
            assert!(within(c, &want, 1.0, t.err), "scale {k}");
        }
        let du = a.deriv_u();
        for i in 0..3 {
            for j in 0..3 {
                let step = expansion::sub(&[gc[(i + 1) * 3 + j]], &[gc[i * 3 + j]]);
                let want = expansion::scale(&step, 3.0).unwrap();
                assert!(
                    within(du.f.coefficients()[i * 3 + j], &want, 1.0, du.err),
                    "u {i} {j}"
                );
            }
        }
        let dv = a.deriv_v();
        for i in 0..4 {
            for j in 0..2 {
                let step = expansion::sub(&[gc[i * 3 + j + 1]], &[gc[i * 3 + j]]);
                let want = expansion::scale(&step, 2.0).unwrap();
                assert!(
                    within(dv.f.coefficients()[i * 2 + j], &want, 1.0, dv.err),
                    "v {i} {j}"
                );
            }
        }
        let p = a.mul(&Bounded::exact(h.clone()), &b).unwrap();
        for (k, (sum, den)) in exact_product(&b, &g, &h).iter().enumerate() {
            assert!(
                within(p.f.coefficients()[k], sum, *den, p.err),
                "product {k}"
            );
        }
    }

    /// [`Bernstein2::transpose_uv`], [`Bernstein2::flip_v`], [`Bernstein2::one_minus_v`],
    /// [`Bernstein2::div_v1`] and [`Bounded::div_v1`]: exact algebraic identities and counted
    /// error propagation across pole factoring.
    #[test]
    fn pole_factoring_helpers_are_exact_with_counted_rounding() {
        let b = Binomials::new();
        let q = mixed(3, 2, 0.35);
        let l = Bernstein2::one_minus_v();
        let p = q.mul(&l, &b).unwrap();

        // Exact quotient recovers q to rounding, and non-vanishing polynomials return None.
        let q_back = p.div_v1().unwrap();
        assert_eq!(q_back.degrees(), q.degrees());
        for (&a, &c) in q_back.coefficients().iter().zip(q.coefficients()) {
            assert!(
                (a - c).abs() <= gamma(8) * q.max_abs_coefficient(),
                "{a} vs {c}"
            );
        }
        assert!(q.div_v1().is_none());
        assert!(Bernstein2::constant(0.0).div_v1().is_none());

        // Transpose and flip_v match parameter evaluation exactly.
        let qt = q.transpose_uv();
        let qf = q.flip_v();
        for u in [0.0, 0.25, 0.7, 1.0] {
            for v in [0.0, 0.3, 0.85, 1.0] {
                assert!((qt.eval(u, v) - q.eval(v, u)).abs() < 1e-14);
                assert!((qf.eval(u, v) - q.eval(u, 1.0 - v)).abs() < 1e-14);
            }
        }

        // Bounded::div_v1 carries operand error through `dv / (dv - j)` and covers exact q.
        let e = 8.0 * f64::EPSILON * p.max_abs_coefficient();
        let (du, dv) = p.degrees();
        let stride = dv + 1;
        let perturbed = poly(du, dv, |i, j| {
            let c = p.coefficients()[i * stride + j];
            if j == dv {
                0.0
            } else if (i + j) % 2 == 0 {
                c + 0.5 * e
            } else {
                c - 0.25 * e
            }
        });
        let qb = Bounded {
            f: perturbed,
            err: e,
        }
        .div_v1()
        .unwrap();
        for (idx, (&got, &want)) in qb.f.coefficients().iter().zip(q.coefficients()).enumerate() {
            assert!(
                (got - want).abs() <= qb.err,
                "coeff {idx}: {got} vs {want} (err {})",
                qb.err
            );
        }
    }
}

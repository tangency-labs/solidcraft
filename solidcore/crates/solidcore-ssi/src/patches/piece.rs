//! Rational Bézier pieces: evaluation, halving, hulls, normal cones, and the
//! tests that part two pieces or prove their pair loop-free.

use solidcore::math::det;
use std::cell::OnceCell;

/// Outward coordinate interval bounds `[x_lo..x_hi, y_lo..y_hi, z_lo..z_hi]`.
pub type Bounds3 = [(f64, f64); 3];

/// A homogeneous point (w x, w y, w z, w).
pub type H = [f64; 4];
/// An outward-rounded interval enclosure of a homogeneous point.
pub(crate) type HIvl = [(f64, f64); 4];
/// A point or direction in space.
pub type V3 = [f64; 3];

/// The highest degree a piece may have (the Bernstein scratch arrays' size).
pub const MAX_DEGREE: usize = 31;

/// a - b.
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
/// a + b.
pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
/// The dot product.
pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
/// The cross product.
pub fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
/// The Euclidean length.
pub fn norm(a: V3) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}
/// a times s.
pub fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
/// a scaled to length 1.
pub fn unit(a: V3) -> V3 {
    scale(a, 1.0 / norm(a))
}

/// The point h / w of a homogeneous point h.
fn project(h: H) -> V3 {
    [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
}

/// The derivative of the projection at `point` (= h / w, w = h[3]), from the
/// homogeneous derivative d.
fn projected_derivative(d: H, point: V3, w: f64) -> V3 {
    [
        (d[0] - point[0] * d[3]) / w,
        (d[1] - point[1] * d[3]) / w,
        (d[2] - point[2] * d[3]) / w,
    ]
}

/// Bernstein values and derivatives of degree n at t, written into `out` and
/// `dout`; nothing is written when they hold fewer than n + 1 values.
fn bernstein_into(n: usize, t: f64, out: &mut [f64], dout: &mut [f64]) {
    let (Some(out), Some(dout)) = (out.get_mut(..=n), dout.get_mut(..=n)) else {
        return;
    };
    let s = 1.0 - t;
    if let Some(first) = out.first_mut() {
        *first = 1.0;
    }
    if n == 0 {
        if let Some(first) = dout.first_mut() {
            *first = 0.0;
        }
    }
    for k in 1..=n {
        if k == n {
            // dout[i] = n (out[i - 1] - out[i]), out[-1] and out[n] taken as 0.
            let mut left = 0.0;
            for (i, d) in dout.iter_mut().enumerate() {
                let right = if i < n {
                    out.get(i).copied().unwrap_or(0.0)
                } else {
                    0.0
                };
                *d = n as f64 * (left - right);
                left = right;
            }
        }
        let mut saved = 0.0;
        for o in out.iter_mut().take(k) {
            let temp = *o;
            *o = saved + s * temp;
            saved = t * temp;
        }
        if let Some(o) = out.get_mut(k) {
            *o = saved;
        }
    }
}

/// The two halves at `x` of the control points of a Bézier curve (homogeneous):
/// de Casteljau on `work`, which holds the curve and is used up.
fn split_into_at(
    work: &mut [H],
    x: f64,
    mut left: impl FnMut(usize, H),
    mut right: impl FnMut(usize, H),
) {
    let n = work.len().saturating_sub(1);
    let ox = 1.0 - x;
    for r in 0..=n {
        if let Some(&w) = work.first() {
            left(r, w);
        }
        if let Some(&w) = work.get(n - r) {
            right(n - r, w);
        }
        for i in 0..n - r {
            if let Some([a, b]) = work.get_mut(i..i + 2) {
                for (ac, bc) in a.iter_mut().zip(*b) {
                    *ac = ox * (*ac) + x * bc;
                }
            }
        }
    }
}

/// The two halves at 1/2 of the control points of a Bézier curve (homogeneous):
/// de Casteljau on `work`, which holds the curve and is used up.
fn halve_into(work: &mut [H], left: impl FnMut(usize, H), right: impl FnMut(usize, H)) {
    split_into_at(work, 0.5, left, right);
}

/// Directed interval de Casteljau split at interval parameter `x` on `work`,
/// enclosing every normal and subnormal rounding step down to `2^-1074`.
fn split_ivl_into_at(
    work: &mut [HIvl],
    x: (f64, f64),
    mut left: impl FnMut(usize, HIvl),
    mut right: impl FnMut(usize, HIvl),
) {
    let n = work.len().saturating_sub(1);
    for r in 0..=n {
        if let Some(&w) = work.first() {
            left(r, w);
        }
        if let Some(&w) = work.get(n - r) {
            right(n - r, w);
        }
        for i in 0..n - r {
            if let Some([a, b]) = work.get_mut(i..i + 2) {
                for (ac, &bc) in a.iter_mut().zip(b.iter()) {
                    *ac = ivl_lerp_t(*ac, bc, x);
                }
            }
        }
    }
}

/// Builds per-control-point homogeneous interval enclosures from nominal `c`
/// and optional per-pole `c_err` (falling back to `hom_err`).
fn hom_ivls_of(c: &[H], c_err: Option<&[[f64; 4]]>, hom_err: [f64; 4]) -> Vec<HIvl> {
    let mut out = Vec::with_capacity(c.len());
    for (idx, &h) in c.iter().enumerate() {
        let e = c_err.and_then(|v| v.get(idx).copied()).unwrap_or(hom_err);
        let mut row = [(0.0, 0.0); 4];
        for ((slot, &v), &ek) in row.iter_mut().zip(&h).zip(&e) {
            *slot = if !(v.is_finite() && ek.is_finite() && ek >= 0.0) {
                (f64::NEG_INFINITY, f64::INFINITY)
            } else if ek == 0.0 {
                (v, v)
            } else {
                (sub_dn(v, ek), add_up(v, ek))
            };
        }
        out.push(row);
    }
    out
}

/// Computes `(hom_err, Option<c_err>)` measuring the directed worst-case deviation
/// between nominal homogeneous coefficients `c` and their outward interval
/// enclosures `ivls`.
fn err_from_hom_ivls(c: &[H], ivls: &[HIvl]) -> ([f64; 4], Option<Vec<[f64; 4]>>) {
    if c.len() != ivls.len() {
        return ([f64::INFINITY; 4], None);
    }
    let mut hom_err = [0.0_f64; 4];
    let mut c_err_vec = Vec::with_capacity(c.len());
    for (hf, hiv) in c.iter().zip(ivls) {
        let mut pt_err = [0.0_f64; 4];
        for ((e_slot, pe_slot), (&v, &(lo, hi))) in
            hom_err.iter_mut().zip(&mut pt_err).zip(hf.iter().zip(hiv))
        {
            if !(v.is_finite() && lo.is_finite() && hi.is_finite() && lo <= hi) {
                *pe_slot = f64::INFINITY;
                *e_slot = f64::INFINITY;
            } else if lo != hi || lo != v {
                let d_lo = sub_up(v, lo).max(0.0);
                let d_hi = sub_up(hi, v).max(0.0);
                let d = d_lo.max(d_hi);
                *pe_slot = d;
                *e_slot = e_slot.max(d);
            }
        }
        c_err_vec.push(pt_err);
    }
    let c_err_opt = (hom_err != [0.0; 4]).then_some(c_err_vec);
    (hom_err, c_err_opt)
}

/// A cone of directions: every unit vector within `angle` of `axis`.
#[derive(Clone, Copy, Debug)]
pub struct Cone {
    /// The unit axis.
    pub axis: V3,
    /// The half-angle (radians).
    pub angle: f64,
}

/// The cone holding every direction of positive combinations of `vectors`, or
/// None when they do not fit in an open half-space. Vectors shorter than 1e-12
/// of the longest are ignored: they are a collapsed edge's zero differences,
/// not directions.
pub fn cone_of(vectors: &[V3]) -> Option<Cone> {
    let longest = vectors.iter().map(|&v| norm(v)).fold(0.0, f64::max);
    let tiny = 1e-12 * longest;
    let mut units = Vec::with_capacity(vectors.len());
    let mut sum = [0.0; 3];
    for &v in vectors {
        let length = norm(v);
        if !(length > tiny) {
            continue;
        }
        let u = scale(v, 1.0 / length);
        sum = add(sum, u);
        units.push(u);
    }
    let length = norm(sum);
    if units.is_empty() || !(length > 1e-12 * units.len() as f64) {
        return None;
    }
    let axis = scale(sum, 1.0 / length);
    let least = units.iter().map(|&u| dot(u, axis)).fold(1.0, f64::min);
    if !(least > 1e-9) {
        return None;
    }
    Some(Cone {
        axis,
        angle: det::acos(least.min(1.0)),
    })
}

/// A point and its first derivatives on a piece.
#[derive(Clone, Copy, Debug)]
pub struct Eval {
    /// The point.
    pub point: V3,
    /// The derivative in s.
    pub ds: V3,
    /// The derivative in t.
    pub dt: V3,
}

/// A rational Bézier piece of patch `patch` over [u0, u1] × [v0, v1], degrees
/// (du, dv), homogeneous coefficients `c` with (i, j) at i * (dv + 1) + j.
/// `above[d]` says the surface goes on past the piece's high end in u (d = 0)
/// or v (d = 1): another piece of the patch lies there, or the patch closes
/// on itself (a seam). Its projected points, box, normal cone and halves are
/// computed once.
#[derive(Clone)]
pub struct Piece {
    /// The index of the patch the piece is cut from.
    pub patch: usize,
    /// The low end of the piece's knot interval in u.
    pub u0: f64,
    /// The high end in u.
    pub u1: f64,
    /// The low end in v.
    pub v0: f64,
    /// The high end in v.
    pub v1: f64,
    /// The degree in u.
    pub du: usize,
    /// The degree in v.
    pub dv: usize,
    /// The (du + 1) (dv + 1) homogeneous coefficients, (i, j) at i * (dv + 1) + j.
    pub c: Vec<H>,
    /// Whether the surface goes on past the high end in u and in v.
    pub above: [bool; 2],
    /// Rigorous componentwise upper bound `|H_true[k] - H_piece[k]| <= hom_err[k]`
    /// on every homogeneous control point relative to the authoritative input `Patch`
    /// (covering homogenization `w * pole` and Boehm knot insertion).
    /// `[0.0; 4]` certifies bit-exact lossless extraction from the authoritative `Patch`.
    pub(crate) hom_err: [f64; 4],
    /// Optional per-control-point preprocessing error bounds (same length as `c`) when
    /// extraction is non-exact, so localized rounding (e.g. equator `w * d` on a sphere
    /// cut `5e-15` from its pole) never smears across distant poles during `eval_ivl` or
    /// `deriv_bounds_on`.
    pub(crate) c_err: Option<Vec<[f64; 4]>>,
    points: OnceCell<Vec<V3>>,
    bounds: OnceCell<[f64; 6]>,
    cone: OnceCell<Option<Cone>>,
    halves: [OnceCell<Box<[Piece; 2]>>; 2],
}

impl Piece {
    /// The piece of `patch` over [u0, u1] × [v0, v1] with degrees (du, dv) and
    /// coefficients `c`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        patch: usize,
        u0: f64,
        u1: f64,
        v0: f64,
        v1: f64,
        du: usize,
        dv: usize,
        c: Vec<H>,
        above: [bool; 2],
    ) -> Piece {
        Piece {
            patch,
            u0,
            u1,
            v0,
            v1,
            du,
            dv,
            c,
            above,
            hom_err: [0.0; 4],
            c_err: None,
            points: OnceCell::new(),
            bounds: OnceCell::new(),
            cone: OnceCell::new(),
            halves: [OnceCell::new(), OnceCell::new()],
        }
    }

    /// Attaches a certified preprocessing error bound relative to the authoritative `Patch`.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_hom_err(mut self, hom_err: [f64; 4]) -> Piece {
        self.hom_err = hom_err;
        self.c_err = None;
        self
    }

    /// Attaches both per-piece max and per-control-point certified preprocessing error bounds.
    #[must_use]
    pub(crate) fn with_hom_errs(
        mut self,
        hom_err: [f64; 4],
        c_err: Option<Vec<[f64; 4]>>,
    ) -> Piece {
        self.hom_err = hom_err;
        self.c_err = c_err;
        self
    }

    #[inline]
    pub(crate) fn ctrl_err(&self, idx: usize) -> [f64; 4] {
        self.c_err
            .as_ref()
            .and_then(|v| v.get(idx).copied())
            .unwrap_or(self.hom_err)
    }

    /// Per-control-point homogeneous error along boundary edge `e` (`0..4`), or
    /// `None` when the edge is bit-exact (`edge_hom_err(e) == [0.0; 4]`).
    pub(crate) fn edge_c_err(&self, e: usize) -> Option<Vec<[f64; 4]>> {
        if self.hom_err == [0.0; 4] {
            return None;
        }
        let (du, dv) = (self.du, self.dv);
        let count = if e < 2 { dv + 1 } else { du + 1 };
        let mut out = Vec::with_capacity(count);
        let mut any_nonzero = false;
        for k in 0..count {
            let (i, j) = match e {
                0 => (0, k),
                1 => (du, k),
                2 => (k, 0),
                _ => (k, dv),
            };
            let ce = self.ctrl_err(i * (dv + 1) + j);
            if ce != [0.0; 4] {
                any_nonzero = true;
            }
            out.push(ce);
        }
        any_nonzero.then_some(out)
    }

    /// Maximum componentwise homogeneous error along boundary edge `e` (`0..4`).
    pub(crate) fn edge_hom_err(&self, e: usize) -> [f64; 4] {
        if self.hom_err == [0.0; 4] {
            return [0.0; 4];
        }
        let (du, dv) = (self.du, self.dv);
        let count = if e < 2 { dv + 1 } else { du + 1 };
        let mut max_e = [0.0_f64; 4];
        for k in 0..count {
            let (i, j) = match e {
                0 => (0, k),
                1 => (du, k),
                2 => (k, 0),
                _ => (k, dv),
            };
            let ce = self.ctrl_err(i * (dv + 1) + j);
            for (slot, &v) in max_e.iter_mut().zip(&ce) {
                *slot = if slot.is_finite() && v.is_finite() {
                    slot.max(v)
                } else {
                    f64::INFINITY
                };
            }
        }
        max_e
    }

    /// Whether every homogeneous control point of this piece was extracted bit-exactly
    /// with ZERO rounding from the authoritative input `Patch` (`hom_err == [0.0; 4]`).
    #[inline]
    pub(crate) fn is_exact_from_patch(&self) -> bool {
        self.hom_err == [0.0; 4]
    }

    /// Certified upper bound on `||P_true(s, t) - P_piece(s, t)||_∞` over `[0, 1]^2`
    /// caused by `self.hom_err` (homogenization / Boehm knot-insertion / de Casteljau
    /// preprocessing rounding). Returns `Some(0.0)` when `self.is_exact_from_patch()`.
    pub(crate) fn hom_cartesian_err(&self) -> Option<f64> {
        if self.hom_err == [0.0; 4] {
            return Some(0.0);
        }
        if !self.hom_err.iter().all(|e| e.is_finite() && *e >= 0.0) {
            return None;
        }
        let mut w_min = f64::INFINITY;
        let mut p_max = [0.0_f64; 3];
        for h in &self.c {
            if !(h.iter().all(|v| v.is_finite()) && h[3] > 0.0) {
                return None;
            }
            w_min = w_min.min(h[3]);
            for (pm, &hk) in p_max.iter_mut().zip(h.iter().take(3)) {
                *pm = pm.max(div_up(hk.abs(), h[3]));
            }
        }
        let w_min_true = sub_dn(w_min, self.hom_err[3]);
        if !(w_min_true > 0.0 && w_min_true.is_finite()) {
            return None;
        }
        let mut err = 0.0_f64;
        for (&eh, &pm) in self.hom_err.iter().take(3).zip(&p_max) {
            let num = add_up(eh, mul_up(pm, self.hom_err[3]));
            let ek = add_up(div_up(num, w_min_true), mul_up(2.0 * f64::EPSILON, pm));
            if !ek.is_finite() {
                return None;
            }
            err = err.max(ek);
        }
        Some(err)
    }

    /// The projected control points.
    pub fn points(&self) -> &[V3] {
        self.points
            .get_or_init(|| self.c.iter().map(|&h| project(h)).collect())
    }

    /// [min x, min y, min z, max x, max y, max z] of the control points, expanded
    /// outward by `hom_cartesian_err()` so the box holds the authoritative `Patch` piece.
    pub fn bounds(&self) -> &[f64; 6] {
        self.bounds.get_or_init(|| {
            let mut b = box_of(self.points());
            if let Some(e) = self.hom_cartesian_err() {
                if e > 0.0 {
                    for slot in b.iter_mut().take(3) {
                        *slot = sub_dn(*slot, e);
                    }
                    for slot in b.iter_mut().skip(3) {
                        *slot = add_up(*slot, e);
                    }
                }
            } else {
                b = [
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                    f64::INFINITY,
                    f64::INFINITY,
                    f64::INFINITY,
                ];
            }
            b
        })
    }

    /// The diagonal of the control points' box.
    pub fn size(&self) -> f64 {
        let b = self.bounds();
        norm([b[3] - b[0], b[4] - b[1], b[5] - b[2]])
    }

    /// A cone holding every normal Su × Sv of the piece, or None when none
    /// narrower than a half-space is known. Su is a positive multiple of a
    /// polynomial whose Bernstein coefficients bound its directions: for a
    /// polynomial piece the u differences of the control points, and for a
    /// rational one the numerator w Hu - wu H (degree 2du - 1 by 2dv), whose
    /// coefficients come from the Bernstein product rule. Su × Sv is bilinear,
    /// so the normals lie in the cone of the cross products of the two sets.
    pub fn cone(&self) -> Option<Cone> {
        *self.cone.get_or_init(|| {
            let w0 = self.c.first().map_or(f64::NAN, |h| h[3]);
            let rational = self.c.iter().any(|h| (h[3] - w0).abs() > 1e-12 * w0.abs());
            let (gu, gv) = if rational {
                (derivative_numerator(self, 0), derivative_numerator(self, 1))
            } else {
                (differences(self, 0), differences(self, 1))
            };
            let mut normals = Vec::with_capacity(gu.len() * gv.len());
            for &a in &gu {
                for &b in &gv {
                    normals.push(cross(a, b));
                }
            }
            cone_of(&normals)
        })
    }

    /// The control polygon's longest run along u (dir 0) or v (dir 1).
    pub fn extent(&self, dir: usize) -> f64 {
        let row_length = self.dv + 1;
        let p = self.points();
        let run = |line: &mut dyn Iterator<Item = &V3>| {
            let mut run = 0.0;
            let mut last = line.next();
            for y in line {
                if let Some(x) = last {
                    run += norm(sub(*y, *x));
                }
                last = Some(y);
            }
            run
        };
        let mut longest: f64 = 0.0;
        if dir == 0 {
            for j in 0..row_length {
                longest = longest.max(run(&mut p.iter().skip(j).step_by(row_length)));
            }
        } else {
            for row in p.chunks(row_length) {
                longest = longest.max(run(&mut row.iter()));
            }
        }
        longest
    }

    /// The two halves along u (dir 0) or v (dir 1), by de Casteljau at 1/2; computed once.
    pub fn halves(&self, dir: usize) -> &[Piece; 2] {
        let cell = if dir == 0 {
            &self.halves[0]
        } else {
            &self.halves[1]
        };
        cell.get_or_init(|| {
            let (du, dv) = (self.du, self.dv);
            let (n, m) = if dir == 0 { (du, dv) } else { (dv, du) };
            let index = |i: usize, j: usize| {
                if dir == 0 {
                    i * (dv + 1) + j
                } else {
                    j * (dv + 1) + i
                }
            };
            let mut left = vec![[0.0; 4]; self.c.len()];
            let mut right = vec![[0.0; 4]; self.c.len()];
            let mut left_ivl = vec![[(0.0, 0.0); 4]; self.c.len()];
            let mut right_ivl = vec![[(0.0, 0.0); 4]; self.c.len()];
            let in_ivl = hom_ivls_of(&self.c, self.c_err.as_deref(), self.hom_err);
            let mut work = vec![[0.0; 4]; n + 1];
            let mut work_ivl = vec![[(0.0, 0.0); 4]; n + 1];
            for j in 0..=m {
                for (i, (w, wi)) in work.iter_mut().zip(&mut work_ivl).enumerate() {
                    let idx = index(i, j);
                    if let Some(&c) = self.c.get(idx) {
                        *w = c;
                    }
                    if let Some(&iv) = in_ivl.get(idx) {
                        *wi = iv;
                    }
                }
                halve_into(
                    &mut work,
                    |r, w| {
                        if let Some(x) = left.get_mut(index(r, j)) {
                            *x = w;
                        }
                    },
                    |r, w| {
                        if let Some(x) = right.get_mut(index(r, j)) {
                            *x = w;
                        }
                    },
                );
                split_ivl_into_at(
                    &mut work_ivl,
                    (0.5, 0.5),
                    |r, w| {
                        if let Some(x) = left_ivl.get_mut(index(r, j)) {
                            *x = w;
                        }
                    },
                    |r, w| {
                        if let Some(x) = right_ivl.get_mut(index(r, j)) {
                            *x = w;
                        }
                    },
                );
            }
            let (u0, u1, v0, v1) = (self.u0, self.u1, self.v0, self.v1);
            // The low half always has the high half above it.
            let mut low_above = self.above;
            if let Some(a) = low_above.get_mut(dir) {
                *a = true;
            }
            let (left_err, left_c_err) = err_from_hom_ivls(&left, &left_ivl);
            let (right_err, right_c_err) = err_from_hom_ivls(&right, &right_ivl);
            let halves = if dir == 0 {
                let um = (u0 + u1) / 2.0;
                [
                    Piece::new(self.patch, u0, um, v0, v1, du, dv, left, low_above)
                        .with_hom_errs(left_err, left_c_err),
                    Piece::new(self.patch, um, u1, v0, v1, du, dv, right, self.above)
                        .with_hom_errs(right_err, right_c_err),
                ]
            } else {
                let vm = (v0 + v1) / 2.0;
                [
                    Piece::new(self.patch, u0, u1, v0, vm, du, dv, left, low_above)
                        .with_hom_errs(left_err, left_c_err),
                    Piece::new(self.patch, u0, u1, vm, v1, du, dv, right, self.above)
                        .with_hom_errs(right_err, right_c_err),
                ]
            };
            Box::new(halves)
        })
    }

    /// The point and first derivatives at local (s, t) in [0, 1]^2.
    pub fn evaluate(&self, s: f64, t: f64) -> Eval {
        let (du, dv) = (self.du, self.dv);
        let (mut bu, mut dbu, mut bv, mut dbv) = (
            [0.0; MAX_DEGREE + 1],
            [0.0; MAX_DEGREE + 1],
            [0.0; MAX_DEGREE + 1],
            [0.0; MAX_DEGREE + 1],
        );
        bernstein_into(du, s, &mut bu, &mut dbu);
        bernstein_into(dv, t, &mut bv, &mut dbv);
        let (mut h, mut hs, mut ht) = ([0.0; 4], [0.0; 4], [0.0; 4]);
        for (row, (&bi, &dbi)) in self.c.chunks(dv + 1).zip(bu.iter().zip(&dbu)).take(du + 1) {
            for (c, (&bj, &dbj)) in row.iter().zip(bv.iter().zip(&dbv)) {
                let (w, ws, wt) = (bi * bj, dbi * bj, bi * dbj);
                for (((hk, hsk), htk), ck) in h.iter_mut().zip(&mut hs).zip(&mut ht).zip(c) {
                    *hk += w * ck;
                    *hsk += ws * ck;
                    *htk += wt * ck;
                }
            }
        }
        let w = h[3];
        let point = [h[0] / w, h[1] / w, h[2] / w];
        let ds = projected_derivative(hs, point, w);
        let dt = projected_derivative(ht, point, w);
        Eval { point, ds, dt }
    }

    /// Local (s, t) in this piece of a point at local (s, t) of `other`, a piece inside this one.
    pub fn local_of(&self, other: &Piece, s: f64, t: f64) -> (f64, f64) {
        let u = other.u0 + s * (other.u1 - other.u0);
        let v = other.v0 + t * (other.v1 - other.v0);
        (
            (u - self.u0) / (self.u1 - self.u0),
            (v - self.v0) / (self.v1 - self.v0),
        )
    }

    /// The boundary curve: s = 0, s = 1, t = 0 or t = 1 (edges 0 to 3), as homogeneous points along the other parameter.
    pub fn edge(&self, e: usize) -> Vec<H> {
        let (du, dv) = (self.du, self.dv);
        let count = if e < 2 { dv + 1 } else { du + 1 };
        (0..count)
            .filter_map(|k| {
                let (i, j) = match e {
                    0 => (0, k),
                    1 => (du, k),
                    2 => (k, 0),
                    _ => (k, dv),
                };
                self.c.get(i * (dv + 1) + j).copied()
            })
            .collect()
    }

    /// Restricts this piece to local sub-rectangle `[s0, s1] × [t0, t1]` via
    /// directed interval de Casteljau, tracking exact per-pole `c_err` and `hom_err`
    /// across both normal and subnormal ranges and collar extrapolations.
    #[must_use]
    pub fn restrict(&self, s0: f64, s1: f64, t0: f64, t1: f64) -> Piece {
        if s0 == 0.0 && s1 == 1.0 && t0 == 0.0 && t1 == 1.0 {
            return self.clone_shallow();
        }
        let mut c = self.c.clone();
        let mut ivl = hom_ivls_of(&self.c, self.c_err.as_deref(), self.hom_err);
        let mut ivl_ok = s0.is_finite() && s1.is_finite() && t0.is_finite() && t1.is_finite();
        let (du, dv) = (self.du, self.dv);
        let split_dir = |buf: &[H],
                         buf_ivl: &[HIvl],
                         dir: usize,
                         x: f64,
                         x_ivl: Option<(f64, f64)>,
                         take_left: bool|
         -> (Vec<H>, Vec<HIvl>, bool) {
            let (n, m) = if dir == 0 { (du, dv) } else { (dv, du) };
            let index = |i: usize, j: usize| {
                if dir == 0 {
                    i * (dv + 1) + j
                } else {
                    j * (dv + 1) + i
                }
            };
            let mut out = vec![[0.0; 4]; buf.len()];
            let mut out_ivl = vec![[(0.0, 0.0); 4]; buf.len()];
            let mut work = vec![[0.0; 4]; n + 1];
            let mut work_ivl = vec![[(0.0, 0.0); 4]; n + 1];
            let ok = x_ivl.is_some_and(|(a, b)| a.is_finite() && b.is_finite() && a <= b);
            for j in 0..=m {
                for (i, (w, wi)) in work.iter_mut().zip(&mut work_ivl).enumerate() {
                    let idx = index(i, j);
                    *w = buf.get(idx).copied().unwrap_or([0.0; 4]);
                    *wi = buf_ivl
                        .get(idx)
                        .copied()
                        .unwrap_or([(f64::NEG_INFINITY, f64::INFINITY); 4]);
                }
                if take_left {
                    split_into_at(
                        &mut work,
                        x,
                        |r, w| {
                            if let Some(slot) = out.get_mut(index(r, j)) {
                                *slot = w;
                            }
                        },
                        |_, _| {},
                    );
                    if let Some(xi) = x_ivl {
                        split_ivl_into_at(
                            &mut work_ivl,
                            xi,
                            |r, w| {
                                if let Some(slot) = out_ivl.get_mut(index(r, j)) {
                                    *slot = w;
                                }
                            },
                            |_, _| {},
                        );
                    }
                } else {
                    split_into_at(
                        &mut work,
                        x,
                        |_, _| {},
                        |r, w| {
                            if let Some(slot) = out.get_mut(index(r, j)) {
                                *slot = w;
                            }
                        },
                    );
                    if let Some(xi) = x_ivl {
                        split_ivl_into_at(
                            &mut work_ivl,
                            xi,
                            |_, _| {},
                            |r, w| {
                                if let Some(slot) = out_ivl.get_mut(index(r, j)) {
                                    *slot = w;
                                }
                            },
                        );
                    }
                }
            }
            (out, out_ivl, ok)
        };
        for (dir, lo, hi) in [(0, s0, s1), (1, t0, t1)] {
            if (1.0 - lo).abs() >= hi.abs() {
                if lo != 0.0 {
                    let (nc, ni, ok) = split_dir(&c, &ivl, dir, lo, Some((lo, lo)), false);
                    c = nc;
                    ivl = ni;
                    ivl_ok = ivl_ok && ok;
                }
                if hi != 1.0 {
                    let x_ivl = ivl_div_1ulp(
                        ivl_sub_1ulp((hi, hi), (lo, lo)),
                        ivl_sub_1ulp((1.0, 1.0), (lo, lo)),
                    );
                    let (nc, ni, ok) =
                        split_dir(&c, &ivl, dir, (hi - lo) / (1.0 - lo), x_ivl, true);
                    c = nc;
                    ivl = ni;
                    ivl_ok = ivl_ok && ok;
                }
            } else {
                if hi != 1.0 {
                    let (nc, ni, ok) = split_dir(&c, &ivl, dir, hi, Some((hi, hi)), true);
                    c = nc;
                    ivl = ni;
                    ivl_ok = ivl_ok && ok;
                }
                if lo != 0.0 {
                    let x_ivl = ivl_div_1ulp((lo, lo), (hi, hi));
                    let (nc, ni, ok) = split_dir(&c, &ivl, dir, lo / hi, x_ivl, false);
                    c = nc;
                    ivl = ni;
                    ivl_ok = ivl_ok && ok;
                }
            }
        }
        let u0 = self.u0 + s0 * (self.u1 - self.u0);
        let u1 = self.u0 + s1 * (self.u1 - self.u0);
        let v0 = self.v0 + t0 * (self.v1 - self.v0);
        let v1 = self.v0 + t1 * (self.v1 - self.v0);
        let (new_err, new_c_err) = if ivl_ok {
            err_from_hom_ivls(&c, &ivl)
        } else {
            ([f64::INFINITY; 4], None)
        };
        Piece::new(self.patch, u0, u1, v0, v1, du, dv, c, self.above)
            .with_hom_errs(new_err, new_c_err)
    }

    /// Clones the piece's geometric data with empty caches.
    #[must_use]
    pub fn clone_shallow(&self) -> Piece {
        Piece::new(
            self.patch,
            self.u0,
            self.u1,
            self.v0,
            self.v1,
            self.du,
            self.dv,
            self.c.clone(),
            self.above,
        )
        .with_hom_errs(self.hom_err, self.c_err.clone())
    }

    /// Outward interval bounds on `∂P/∂s` and `∂P/∂t` over `[0, 1]^2`.
    pub fn deriv_bounds(&self) -> (Bounds3, Bounds3) {
        if self.hom_err != [0.0; 4] {
            return self.deriv_bounds_on(0.0, 1.0, 0.0, 1.0).unwrap_or((
                [(f64::NEG_INFINITY, f64::INFINITY); 3],
                [(f64::NEG_INFINITY, f64::INFINITY); 3],
            ));
        }
        let w0 = self.c.first().map_or(1.0, |h| h[3]);
        let rational = self.c.iter().any(|h| h[3] != w0);
        let (w_min, w_max) = self.c.iter().fold((f64::INFINITY, 0.0_f64), |(lo, hi), h| {
            (lo.min(h[3]), hi.max(h[3]))
        });
        let bound = |dir: usize| {
            let deg = if dir == 0 { self.du } else { self.dv } as f64;
            if rational {
                let (nums, num_err) = derivative_numerator_with_err(self, dir);
                scaled_rational_bounds(&nums, num_err, deg, w_min, w_max)
            } else {
                let pairs = hom_differences(self, dir);
                scaled_const_weight_bounds(&pairs, deg, w0)
            }
        };
        (bound(0), bound(1))
    }

    /// Exact outward-rounded interval evaluation of `P(s, t)` via de Casteljau
    /// using 1-ULP IEEE outward rounding (`next_dn_1ulp` / `next_up_1ulp`).
    /// Recentered at `p_ref = self.evaluate(s, t).point` via exact `two_prod` +
    /// `two_sum` (`X/W = p_ref + (X - p_ref * W) / W`), eliminating rational
    /// interval dependency bloat between numerator `X` and weight `W`.
    pub fn eval_ivl(&self, s: f64, t: f64) -> Option<Bounds3> {
        if !(s.is_finite() && t.is_finite()) {
            return None;
        }
        let w0 = self.c.first()?.get(3).copied()?;
        if !(w0.is_finite() && w0 > 0.0) {
            return None;
        }
        let p_ref = self.evaluate(s, t).point;
        if !p_ref.iter().all(|x| x.is_finite()) {
            return None;
        }
        if !self.hom_err.iter().all(|e| e.is_finite() && *e >= 0.0) {
            return None;
        }
        let rational = self.c.iter().any(|h| h[3] != w0);
        let nu = self.du + 1;
        let nv = self.dv + 1;
        if !rational && self.hom_err == [0.0; 4] {
            let mut out = [(0.0, 0.0); 3];
            let mut row = Vec::with_capacity(nv);
            let mut col = Vec::with_capacity(nu);
            for (c_idx, (slot, &pk)) in out.iter_mut().zip(&p_ref).enumerate() {
                col.clear();
                for i in 0..nu {
                    row.clear();
                    for j in 0..nv {
                        let val = self.c.get(i * nv + j)?.get(c_idx).copied()?;
                        if !val.is_finite() {
                            return None;
                        }
                        let rec = if w0 == 1.0 {
                            let (dh, dl) = two_sum_exact(val, -pk);
                            if !(dh.is_finite() && dl.is_finite()) {
                                return None;
                            }
                            if dl == 0.0 {
                                (dh, dh)
                            } else {
                                let e = dl.abs();
                                (sub_dn(dh, e), add_up(dh, e))
                            }
                        } else {
                            let Some(r) = exact_hom_recenter_ivl(val, pk, w0) else {
                                return self.eval_ivl_direct(s, t);
                            };
                            r
                        };
                        row.push(rec);
                    }
                    col.push(casteljau_eval_1ulp(&row, t)?);
                }
                let diff = casteljau_eval_1ulp(&col, s)?;
                let delta = if w0 == 1.0 {
                    diff
                } else {
                    ivl_div_1ulp(diff, (w0, w0))?
                };
                *slot = if delta == (0.0, 0.0) {
                    (pk, pk)
                } else {
                    (add_dn(pk, delta.0), add_up(pk, delta.1))
                };
            }
            return Some(out);
        }

        let mut row = Vec::with_capacity(nv);
        let mut col = Vec::with_capacity(nu);
        for i in 0..nu {
            row.clear();
            for j in 0..nv {
                let idx = i * nv + j;
                let w = self.c.get(idx)?.get(3).copied()?;
                if !w.is_finite() {
                    return None;
                }
                let ew = self.ctrl_err(idx)[3];
                if !ew.is_finite() {
                    return None;
                }
                row.push(if ew > 0.0 {
                    (sub_dn(w, ew), add_up(w, ew))
                } else {
                    (w, w)
                });
            }
            col.push(casteljau_eval_1ulp(&row, t)?);
        }
        let w_ivl = casteljau_eval_1ulp(&col, s)?;
        if !(w_ivl.0 > 0.0 && w_ivl.1.is_finite()) {
            return None;
        }
        let mut out = [(0.0, 0.0); 3];
        for (c_idx, (slot, &pk)) in out.iter_mut().zip(&p_ref).enumerate() {
            col.clear();
            for i in 0..nu {
                row.clear();
                for j in 0..nv {
                    let idx = i * nv + j;
                    let h = *self.c.get(idx)?;
                    let hk = h.get(c_idx).copied()?;
                    if !(hk.is_finite() && h[3].is_finite()) {
                        return None;
                    }
                    let ce = self.ctrl_err(idx);
                    let ek = ce.get(c_idx).copied().unwrap_or(f64::INFINITY);
                    let ew = ce[3];
                    let e_rec = if ek > 0.0 || ew > 0.0 {
                        add_up(ek, mul_up(pk.abs(), ew))
                    } else {
                        0.0
                    };
                    if !e_rec.is_finite() {
                        return None;
                    }
                    let Some(mut rec) = exact_hom_recenter_ivl(hk, pk, h[3]) else {
                        return self.eval_ivl_direct(s, t);
                    };
                    if e_rec > 0.0 {
                        rec = (sub_dn(rec.0, e_rec), add_up(rec.1, e_rec));
                    }
                    row.push(rec);
                }
                col.push(casteljau_eval_1ulp(&row, t)?);
            }
            let num = casteljau_eval_1ulp(&col, s)?;
            let delta = ivl_div_1ulp(num, w_ivl)?;
            *slot = if delta == (0.0, 0.0) {
                (pk, pk)
            } else {
                (add_dn(pk, delta.0), add_up(pk, delta.1))
            };
        }
        Some(out)
    }

    fn eval_ivl_direct(&self, s: f64, t: f64) -> Option<Bounds3> {
        if !self.hom_err.iter().all(|e| e.is_finite() && *e >= 0.0) {
            return None;
        }
        let nu = self.du + 1;
        let nv = self.dv + 1;
        let mut h_out = [(0.0, 0.0); 4];
        let mut row = Vec::with_capacity(nv);
        let mut col = Vec::with_capacity(nu);
        for (c_idx, slot) in h_out.iter_mut().enumerate() {
            col.clear();
            for i in 0..nu {
                row.clear();
                for j in 0..nv {
                    let idx = i * nv + j;
                    let val = self.c.get(idx)?.get(c_idx).copied()?;
                    if !val.is_finite() {
                        return None;
                    }
                    let ec = self
                        .ctrl_err(idx)
                        .get(c_idx)
                        .copied()
                        .unwrap_or(f64::INFINITY);
                    if !ec.is_finite() {
                        return None;
                    }
                    row.push(if ec > 0.0 {
                        (sub_dn(val, ec), add_up(val, ec))
                    } else {
                        (val, val)
                    });
                }
                col.push(casteljau_eval_1ulp(&row, t)?);
            }
            *slot = casteljau_eval_1ulp(&col, s)?;
        }
        if !(h_out[3].0 > 0.0 && h_out[3].1.is_finite()) {
            return None;
        }
        Some([
            ivl_div_1ulp(h_out[0], h_out[3])?,
            ivl_div_1ulp(h_out[1], h_out[3])?,
            ivl_div_1ulp(h_out[2], h_out[3])?,
        ])
    }

    /// Outward interval bounds on `∂P/∂s` and `∂P/∂t` (in this piece's original
    /// `[0, 1]^2` parameterization) across any sub-box `[s0, s1] × [t0, t1]`
    /// (including small collar extrapolations outside `[0, 1]^2`).
    ///
    /// For equal-weight polynomial pieces, computes exact Knuth `two_sum`
    /// difference derivative nets FIRST and restricts those interval nets with
    /// outward-rounded interval de Casteljau — eliminating `2^40` translation
    /// cancellation that occurs when restricting point coordinates first.
    /// For non-uniform rational pieces, recenters homogeneous coordinates at the
    /// box midpoint with exact `two_prod_exact` + `two_sum` before outward
    /// interval restriction and rational quotient differentiation.
    pub fn deriv_bounds_on(
        &self,
        s0: f64,
        s1: f64,
        t0: f64,
        t1: f64,
    ) -> Option<(Bounds3, Bounds3)> {
        if !(s0.is_finite()
            && s1.is_finite()
            && t0.is_finite()
            && t1.is_finite()
            && s1 > s0
            && t1 > t0)
        {
            return None;
        }
        let w0 = self.c.first()?.get(3).copied()?;
        if !(w0.is_finite() && w0 > 0.0) {
            return None;
        }
        if !self.hom_err.iter().all(|e| e.is_finite() && *e >= 0.0) {
            return None;
        }
        let rational = self.c.iter().any(|h| h[3] != w0);
        let nv = self.dv + 1;
        if !rational && self.hom_err == [0.0; 4] {
            let ds_bnd = if self.du == 0 {
                [(0.0, 0.0); 3]
            } else {
                let deg = self.du as f64;
                let mut net = Vec::with_capacity(self.du * nv);
                for i in 0..self.du {
                    for j in 0..nv {
                        let a = *self.c.get(i * nv + j)?;
                        let b = *self.c.get((i + 1) * nv + j)?;
                        net.push(const_weight_diff_ivl(a, b, deg, w0)?);
                    }
                }
                let sub = restrict2_ivl3(&net, self.du, nv, s0, s1, t0, t1)?;
                hull_ivl3(&sub)?
            };
            let dt_bnd = if self.dv == 0 {
                [(0.0, 0.0); 3]
            } else {
                let deg = self.dv as f64;
                let mut net = Vec::with_capacity((self.du + 1) * self.dv);
                for i in 0..=self.du {
                    for j in 0..self.dv {
                        let a = *self.c.get(i * nv + j)?;
                        let b = *self.c.get(i * nv + j + 1)?;
                        net.push(const_weight_diff_ivl(a, b, deg, w0)?);
                    }
                }
                let sub = restrict2_ivl3(&net, self.du + 1, self.dv, s0, s1, t0, t1)?;
                hull_ivl3(&sub)?
            };
            return Some((ds_bnd, dt_bnd));
        }

        // Non-uniform rational piece: recenter homogeneous coordinates at box midpoint
        // with exact two_prod + two_sum before outward interval restriction.
        let p0 = self.evaluate(0.5 * (s0 + s1), 0.5 * (t0 + t1)).point;
        if !p0.iter().all(|x| x.is_finite()) {
            return None;
        }
        let nu = self.du + 1;
        let mut h_net: Vec<[(f64, f64); 4]> = Vec::with_capacity(nu * nv);
        for (idx, &h) in self.c.iter().enumerate() {
            if !(h.iter().all(|x| x.is_finite()) && h[3] > 0.0) {
                return None;
            }
            let ce = self.ctrl_err(idx);
            let ew = ce[3];
            let mut row = [(0.0, 0.0); 4];
            for (slot, ((&hk, &pk), &ek)) in row
                .iter_mut()
                .take(3)
                .zip(h.iter().take(3).zip(&p0).zip(ce.iter().take(3)))
            {
                let mut rec = exact_hom_recenter_ivl(hk, pk, h[3]).unwrap_or_else(|| {
                    ivl_sub_1ulp((hk, hk), ivl_mul_1ulp((pk, pk), (h[3], h[3])))
                });
                if !(rec.0.is_finite() && rec.1.is_finite()) {
                    return None;
                }
                if ek > 0.0 || ew > 0.0 {
                    let er = add_up(ek, mul_up(pk.abs(), ew));
                    if !er.is_finite() {
                        return None;
                    }
                    rec = (sub_dn(rec.0, er), add_up(rec.1, er));
                }
                *slot = rec;
            }
            row[3] = if ew > 0.0 {
                (sub_dn(h[3], ew), add_up(h[3], ew))
            } else {
                (h[3], h[3])
            };
            h_net.push(row);
        }
        let sub_h = restrict2_ivl4(&h_net, nu, nv, s0, s1, t0, t1)?;
        let mut w_lo = f64::INFINITY;
        let mut w_hi = f64::NEG_INFINITY;
        let mut x_rng = [(f64::INFINITY, f64::NEG_INFINITY); 3];
        for pt in &sub_h {
            w_lo = w_lo.min(pt[3].0);
            w_hi = w_hi.max(pt[3].1);
            for (slot, &iv) in x_rng.iter_mut().zip(pt.iter().take(3)) {
                slot.0 = slot.0.min(iv.0);
                slot.1 = slot.1.max(iv.1);
            }
        }
        if !(w_lo > 0.0 && w_hi.is_finite()) {
            return None;
        }
        let w_ivl = (w_lo, w_hi);
        let w2_ivl = ivl_mul(w_ivl, w_ivl);
        if !(w2_ivl.0 > 0.0 && w2_ivl.1.is_finite()) {
            return None;
        }

        // Form exact homogeneous derivative nets BEFORE restricting so small boxes
        // (`s1 - s0 ~ 1e-15`) never divide restricted differences by `s1 - s0`.
        let deriv_dir = |dir: usize| -> Option<Bounds3> {
            let sub_d = if dir == 0 {
                if self.du == 0 {
                    return Some([(0.0, 0.0); 3]);
                }
                let deg = self.du as f64;
                let mut d_net = Vec::with_capacity(self.du * nv);
                for i in 0..self.du {
                    for j in 0..nv {
                        let a = *h_net.get(i * nv + j)?;
                        let b = *h_net.get((i + 1) * nv + j)?;
                        d_net.push([
                            ivl_mul((deg, deg), ivl_sub(b[0], a[0])),
                            ivl_mul((deg, deg), ivl_sub(b[1], a[1])),
                            ivl_mul((deg, deg), ivl_sub(b[2], a[2])),
                            ivl_mul((deg, deg), ivl_sub(b[3], a[3])),
                        ]);
                    }
                }
                restrict2_ivl4(&d_net, self.du, nv, s0, s1, t0, t1)?
            } else {
                if self.dv == 0 {
                    return Some([(0.0, 0.0); 3]);
                }
                let deg = self.dv as f64;
                let mut d_net = Vec::with_capacity(nu * self.dv);
                for i in 0..nu {
                    for j in 0..self.dv {
                        let a = *h_net.get(i * nv + j)?;
                        let b = *h_net.get(i * nv + j + 1)?;
                        d_net.push([
                            ivl_mul((deg, deg), ivl_sub(b[0], a[0])),
                            ivl_mul((deg, deg), ivl_sub(b[1], a[1])),
                            ivl_mul((deg, deg), ivl_sub(b[2], a[2])),
                            ivl_mul((deg, deg), ivl_sub(b[3], a[3])),
                        ]);
                    }
                }
                restrict2_ivl4(&d_net, nu, self.dv, s0, s1, t0, t1)?
            };
            let mut dx_rng = [(f64::INFINITY, f64::NEG_INFINITY); 3];
            let mut dw_rng = (f64::INFINITY, f64::NEG_INFINITY);
            for pt in &sub_d {
                dw_rng = (dw_rng.0.min(pt[3].0), dw_rng.1.max(pt[3].1));
                for (slot, &iv) in dx_rng.iter_mut().zip(pt.iter().take(3)) {
                    slot.0 = slot.0.min(iv.0);
                    slot.1 = slot.1.max(iv.1);
                }
            }
            let mut out = [(0.0, 0.0); 3];
            for ((slot, &dxk), &xk) in out.iter_mut().zip(&dx_rng).zip(&x_rng) {
                let num = ivl_sub(ivl_mul(dxk, w_ivl), ivl_mul(xk, dw_rng));
                *slot = ivl_div(num, w2_ivl)?;
            }
            Some(out)
        };
        Some((deriv_dir(0)?, deriv_dir(1)?))
    }
}

/// Smallest IEEE-754 `f64` strictly greater than `x` (`±0.0` -> `+5e-324`,
/// `+inf` -> `+inf`, `NaN` -> `NaN`). MSRV 1.85.0 compatible, zero `unsafe`.
pub(crate) fn next_up_1ulp(x: f64) -> f64 {
    if x.is_nan() || x == f64::INFINITY {
        return x;
    }
    if x == 0.0 {
        return f64::from_bits(1);
    }
    let bits = x.to_bits();
    if x > 0.0 {
        f64::from_bits(bits + 1)
    } else {
        f64::from_bits(bits - 1)
    }
}

/// Largest IEEE-754 `f64` strictly less than `x` (`±0.0` -> `-5e-324`,
/// `-inf` -> `-inf`, `NaN` -> `NaN`).
pub(crate) fn next_dn_1ulp(x: f64) -> f64 {
    -next_up_1ulp(-x)
}

/// Directed lower bound on exact `a + b` (exact via Knuth `TwoSum` when no
/// rounding occurs; 1-ULP directed outward otherwise; overflow-safe).
pub(crate) fn add_dn(a: f64, b: f64) -> f64 {
    if !(a.is_finite() && b.is_finite()) {
        return f64::NAN;
    }
    if a == 0.0 {
        return b;
    }
    if b == 0.0 {
        return a;
    }
    if a == -b {
        return 0.0;
    }
    if a.abs().max(b.abs()) <= 1e300 {
        let (s, e) = two_sum_exact(a, b);
        if e >= 0.0 {
            s
        } else {
            next_dn_1ulp(s)
        }
    } else {
        let s = a + b;
        if !s.is_finite() {
            return s;
        }
        next_dn_1ulp(s)
    }
}

/// Directed upper bound on exact `a + b` (exact via Knuth `TwoSum` when no
/// rounding occurs; 1-ULP directed outward otherwise; overflow-safe).
pub(crate) fn add_up(a: f64, b: f64) -> f64 {
    if !(a.is_finite() && b.is_finite()) {
        return f64::NAN;
    }
    if a == 0.0 {
        return b;
    }
    if b == 0.0 {
        return a;
    }
    if a == -b {
        return 0.0;
    }
    if a.abs().max(b.abs()) <= 1e300 {
        let (s, e) = two_sum_exact(a, b);
        if e <= 0.0 {
            s
        } else {
            next_up_1ulp(s)
        }
    } else {
        let s = a + b;
        if !s.is_finite() {
            return s;
        }
        next_up_1ulp(s)
    }
}

#[inline]
fn half_dn(x: f64) -> f64 {
    if !x.is_finite() {
        return f64::NAN;
    }
    if x == 0.0 || x.abs() >= 2.0 * f64::MIN_POSITIVE {
        0.5 * x
    } else {
        mul_dn(0.5, x)
    }
}

#[inline]
fn half_up(x: f64) -> f64 {
    if !x.is_finite() {
        return f64::NAN;
    }
    if x == 0.0 || x.abs() >= 2.0 * f64::MIN_POSITIVE {
        0.5 * x
    } else {
        mul_up(0.5, x)
    }
}

#[inline]
fn ivl_half(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    if a == b {
        return a;
    }
    let lo = half_dn(add_dn(a.0, b.0));
    let hi = half_up(add_up(a.1, b.1));
    if lo.is_finite() && hi.is_finite() {
        (lo, hi)
    } else {
        ivl_add_1ulp((half_dn(a.0), half_up(a.1)), (half_dn(b.0), half_up(b.1)))
    }
}

#[inline]
fn ivl_lerp_t(a: (f64, f64), b: (f64, f64), t: (f64, f64)) -> (f64, f64) {
    if a.0 == a.1 && b.0 == b.1 && a.0 == b.0 && t.0.is_finite() && t.1.is_finite() {
        return a;
    }
    if t == (0.5, 0.5) {
        return ivl_half(a, b);
    }
    if t == (0.0, 0.0) {
        return a;
    }
    if t == (1.0, 1.0) {
        return b;
    }
    if (0.0..=1.0).contains(&t.0) && (0.0..=1.0).contains(&t.1) && a == b {
        return a;
    }
    let omt = ivl_sub_1ulp((1.0, 1.0), t);
    ivl_add_1ulp(ivl_mul_1ulp(omt, a), ivl_mul_1ulp(t, b))
}

/// Directed lower bound on exact `a - b`.
pub(crate) fn sub_dn(a: f64, b: f64) -> f64 {
    add_dn(a, -b)
}

/// Directed upper bound on exact `a - b`.
pub(crate) fn sub_up(a: f64, b: f64) -> f64 {
    add_up(a, -b)
}

/// Directed lower bound on exact `a * b`: returns `0.0` only when `a == 0 || b == 0`
/// or the exact product is strictly positive and underflows; a negative underflowing
/// product rounds down to `-5e-324`.
pub(crate) fn mul_dn(a: f64, b: f64) -> f64 {
    if !(a.is_finite() && b.is_finite()) {
        return f64::NAN;
    }
    if a == 0.0 || b == 0.0 {
        return 0.0;
    }
    if a == 1.0 {
        return b;
    }
    if b == 1.0 {
        return a;
    }
    if a == -1.0 {
        return -b;
    }
    if b == -1.0 {
        return -a;
    }
    let p = a * b;
    if !p.is_finite() {
        return p;
    }
    if p == 0.0 {
        if (a > 0.0) == (b > 0.0) {
            0.0
        } else {
            next_dn_1ulp(0.0)
        }
    } else {
        next_dn_1ulp(p)
    }
}

/// Directed upper bound on exact `a * b`: returns `0.0` only when `a == 0 || b == 0`
/// or the exact product is strictly negative and underflows; a positive underflowing
/// product (e.g. `2^-600 * 2^-600`) rounds up to `+5e-324`.
pub(crate) fn mul_up(a: f64, b: f64) -> f64 {
    if !(a.is_finite() && b.is_finite()) {
        return f64::NAN;
    }
    if a == 0.0 || b == 0.0 {
        return 0.0;
    }
    if a == 1.0 {
        return b;
    }
    if b == 1.0 {
        return a;
    }
    if a == -1.0 {
        return -b;
    }
    if b == -1.0 {
        return -a;
    }
    let p = a * b;
    if !p.is_finite() {
        return p;
    }
    if p == 0.0 {
        if (a > 0.0) == (b > 0.0) {
            next_up_1ulp(0.0)
        } else {
            0.0
        }
    } else {
        next_up_1ulp(p)
    }
}

/// Directed lower bound on exact `a / b` (`b != 0` finite).
pub(crate) fn div_dn(a: f64, b: f64) -> f64 {
    if !(a.is_finite() && b.is_finite()) || b == 0.0 {
        return f64::NAN;
    }
    if a == 0.0 {
        return 0.0;
    }
    if b == 1.0 {
        return a;
    }
    if b == -1.0 {
        return -a;
    }
    let q = a / b;
    if !q.is_finite() {
        return q;
    }
    if q == 0.0 {
        if (a > 0.0) == (b > 0.0) {
            0.0
        } else {
            next_dn_1ulp(0.0)
        }
    } else {
        next_dn_1ulp(q)
    }
}

/// Directed upper bound on exact `a / b` (`b != 0` finite).
pub(crate) fn div_up(a: f64, b: f64) -> f64 {
    if !(a.is_finite() && b.is_finite()) || b == 0.0 {
        return f64::NAN;
    }
    if a == 0.0 {
        return 0.0;
    }
    if b == 1.0 {
        return a;
    }
    if b == -1.0 {
        return -a;
    }
    let q = a / b;
    if !q.is_finite() {
        return q;
    }
    if q == 0.0 {
        if (a > 0.0) == (b > 0.0) {
            next_up_1ulp(0.0)
        } else {
            0.0
        }
    } else {
        next_up_1ulp(q)
    }
}

fn ivl_add_1ulp(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (add_dn(a.0, b.0), add_up(a.1, b.1))
}

fn ivl_sub_1ulp(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (sub_dn(a.0, b.1), sub_up(a.1, b.0))
}

fn ivl_mul_1ulp(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let lo = mul_dn(a.0, b.0)
        .min(mul_dn(a.0, b.1))
        .min(mul_dn(a.1, b.0))
        .min(mul_dn(a.1, b.1));
    let hi = mul_up(a.0, b.0)
        .max(mul_up(a.0, b.1))
        .max(mul_up(a.1, b.0))
        .max(mul_up(a.1, b.1));
    (lo, hi)
}

fn ivl_div_1ulp(a: (f64, f64), b: (f64, f64)) -> Option<(f64, f64)> {
    if !(b.0.is_finite() && b.1.is_finite()) || (b.0 <= 0.0 && b.1 >= 0.0) {
        return None;
    }
    let lo = div_dn(a.0, b.0)
        .min(div_dn(a.0, b.1))
        .min(div_dn(a.1, b.0))
        .min(div_dn(a.1, b.1));
    let hi = div_up(a.0, b.0)
        .max(div_up(a.0, b.1))
        .max(div_up(a.1, b.0))
        .max(div_up(a.1, b.1));
    (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
}

fn casteljau_eval_1ulp(net: &[(f64, f64)], t: f64) -> Option<(f64, f64)> {
    let n = net.len();
    if n == 0 {
        return None;
    }
    if t == 0.0 {
        return net.first().copied();
    }
    if t == 1.0 {
        return net.last().copied();
    }
    let lerp_point = |x: f64, y: f64, s: f64| -> (f64, f64) {
        if x == y {
            return (x, x);
        }
        let (dh, dl) = two_sum_exact(y, -x);
        let diff = if dl == 0.0 {
            (dh, dh)
        } else {
            (next_dn_1ulp(dh - dl.abs()), next_up_1ulp(dh + dl.abs()))
        };
        if s <= 0.5 {
            let step = ivl_mul_1ulp((s, s), diff);
            ivl_add_1ulp((x, x), step)
        } else {
            // For `0.5 < s <= 1.0`, `1.0 - s` is bit-exact by Sterbenz's lemma.
            let om = 1.0 - s;
            let step = ivl_mul_1ulp((om, om), diff);
            ivl_sub_1ulp((y, y), step)
        }
    };
    let mut work = net.to_vec();
    let t_ivl = (t, t);
    let omt = ivl_sub_1ulp((1.0, 1.0), t_ivl);
    let in_unit = (0.0..=1.0).contains(&t);
    for r in 1..n {
        for i in 0..(n - r) {
            let a = *work.get(i)?;
            let b = *work.get(i + 1)?;
            let next = if a == b {
                // Identical endpoints `(1 - t) * a + t * a === a` identically over ℝ.
                a
            } else if in_unit {
                // Monotone endpoint evaluation in `[0, 1]`:
                // `lo = (1 - t) * a.0 + t * b.0`, `hi = (1 - t) * a.1 + t * b.1`,
                // anchored at the nearer endpoint (`a` for `t <= 0.5`, `b` for `t > 0.5`).
                let lo = lerp_point(a.0, b.0, t).0;
                let hi = lerp_point(a.1, b.1, t).1;
                (lo, hi)
            } else {
                ivl_add_1ulp(ivl_mul_1ulp(omt, a), ivl_mul_1ulp(t_ivl, b))
            };
            if !(next.0.is_finite() && next.1.is_finite()) {
                return None;
            }
            if let Some(dst) = work.get_mut(i) {
                *dst = next;
            }
        }
    }
    work.first().copied()
}

fn ivl_add(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    ivl_add_1ulp(a, b)
}

fn ivl_sub(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    ivl_sub_1ulp(a, b)
}

fn ivl_mul(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    ivl_mul_1ulp(a, b)
}

fn ivl_div(a: (f64, f64), b: (f64, f64)) -> Option<(f64, f64)> {
    ivl_div_1ulp(a, b)
}

fn ivl_lerp(a: (f64, f64), b: (f64, f64), t: (f64, f64)) -> (f64, f64) {
    let omt = ivl_sub((1.0, 1.0), t);
    ivl_add(ivl_mul(omt, a), ivl_mul(t, b))
}

fn two_sum_exact(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let z = s - a;
    (s, (a - (s - z)) + (b - z))
}

fn two_prod_local(a: f64, b: f64) -> Option<(f64, f64)> {
    const SPLIT: f64 = 134_217_729.0;
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    if a == 0.0 || b == 0.0 {
        return Some((0.0, 0.0));
    }
    let prod = a * b;
    if !prod.is_finite() || a.abs() > 1e140 || b.abs() > 1e140 || prod.abs() < 1e-140 {
        return None;
    }
    let ca = SPLIT * a;
    let a_hi = ca - (ca - a);
    let a_lo = a - a_hi;
    let cb = SPLIT * b;
    let b_hi = cb - (cb - b);
    let b_lo = b - b_hi;
    let err = ((a_hi * b_hi - prod) + a_hi * b_lo + a_lo * b_hi) + a_lo * b_lo;
    err.is_finite().then_some((prod, err))
}

fn exact_hom_recenter_ivl(hk: f64, pk: f64, w: f64) -> Option<(f64, f64)> {
    let (p_hi, p_lo) = two_prod_local(pk, w)?;
    let (s_hi, s_lo) = two_sum_exact(hk, -p_hi);
    if !(s_hi.is_finite() && s_lo.is_finite()) {
        return None;
    }
    let (rem_hi, rem_lo) = two_sum_exact(s_lo, -p_lo);
    let (d_hi, d_lo) = two_sum_exact(s_hi, rem_hi);
    if !(d_hi.is_finite() && d_lo.is_finite() && rem_lo.is_finite()) {
        return None;
    }
    if d_lo == 0.0 && rem_lo == 0.0 {
        return Some((d_hi, d_hi));
    }
    let err = add_up(d_lo.abs(), rem_lo.abs());
    Some((sub_dn(d_hi, err), add_up(d_hi, err)))
}

fn const_weight_diff_ivl(a: H, b: H, deg: f64, w0: f64) -> Option<[(f64, f64); 3]> {
    let mut out = [(0.0, 0.0); 3];
    for ((slot, &ak), &bk) in out.iter_mut().zip(a.iter().take(3)).zip(b.iter().take(3)) {
        if !(ak.is_finite() && bk.is_finite()) {
            return None;
        }
        let (dh, dh_err) = two_sum_exact(bk, -ak);
        if !(dh.is_finite() && dh_err.is_finite()) {
            return None;
        }
        let diff_ivl = if dh_err == 0.0 {
            (dh, dh)
        } else {
            let e = dh_err.abs();
            (sub_dn(dh, e), add_up(dh, e))
        };
        let scaled = ivl_mul((deg, deg), diff_ivl);
        *slot = if w0 == 1.0 {
            scaled
        } else {
            ivl_div(scaled, (w0, w0))?
        };
    }
    Some(out)
}

fn casteljau_left_ivl(net: &[(f64, f64)], t: (f64, f64)) -> Vec<(f64, f64)> {
    let n = net.len();
    let mut work = net.to_vec();
    let mut out = Vec::with_capacity(n);
    for r in 0..n {
        if let Some(&first) = work.first() {
            out.push(first);
        }
        for i in 0..n.saturating_sub(1 + r) {
            if let (Some(&a), Some(&b)) = (work.get(i), work.get(i + 1)) {
                if let Some(dst) = work.get_mut(i) {
                    *dst = ivl_lerp(a, b, t);
                }
            }
        }
    }
    out
}

fn casteljau_right_ivl(net: &[(f64, f64)], t: (f64, f64)) -> Vec<(f64, f64)> {
    let n = net.len();
    let mut work = net.to_vec();
    let mut out = vec![(0.0, 0.0); n];
    for r in 0..n {
        if let (Some(slot), Some(&last)) = (out.get_mut(n - 1 - r), work.get(n - 1 - r)) {
            *slot = last;
        }
        for i in 0..n.saturating_sub(1 + r) {
            if let (Some(&a), Some(&b)) = (work.get(i), work.get(i + 1)) {
                if let Some(dst) = work.get_mut(i) {
                    *dst = ivl_lerp(a, b, t);
                }
            }
        }
    }
    out
}

fn restrict1_ivl(net: &[(f64, f64)], a: f64, b: f64) -> Option<Vec<(f64, f64)>> {
    let out = if a < 0.5 {
        let right = casteljau_right_ivl(net, (a, a));
        let u = ivl_div(ivl_sub((b, b), (a, a)), ivl_sub((1.0, 1.0), (a, a)))?;
        casteljau_left_ivl(&right, u)
    } else {
        let left = casteljau_left_ivl(net, (b, b));
        let u = ivl_div((a, a), (b, b))?;
        casteljau_right_ivl(&left, u)
    };
    out.iter()
        .all(|&(lo, hi)| lo.is_finite() && hi.is_finite())
        .then_some(out)
}

fn restrict2_ivl3(
    net: &[[(f64, f64); 3]],
    nu: usize,
    nv: usize,
    s0: f64,
    s1: f64,
    t0: f64,
    t1: f64,
) -> Option<Vec<[(f64, f64); 3]>> {
    let mut mid = vec![[(0.0, 0.0); 3]; nu * nv];
    let mut row = Vec::with_capacity(nv);
    for i in 0..nu {
        for c in 0..3 {
            row.clear();
            for j in 0..nv {
                row.push(net.get(i * nv + j)?.get(c).copied()?);
            }
            let r = restrict1_ivl(&row, t0, t1)?;
            for (j, &iv) in r.iter().enumerate() {
                *mid.get_mut(i * nv + j)?.get_mut(c)? = iv;
            }
        }
    }
    let mut out = vec![[(0.0, 0.0); 3]; nu * nv];
    let mut col = Vec::with_capacity(nu);
    for j in 0..nv {
        for c in 0..3 {
            col.clear();
            for i in 0..nu {
                col.push(mid.get(i * nv + j)?.get(c).copied()?);
            }
            let r = restrict1_ivl(&col, s0, s1)?;
            for (i, &iv) in r.iter().enumerate() {
                *out.get_mut(i * nv + j)?.get_mut(c)? = iv;
            }
        }
    }
    Some(out)
}

fn restrict2_ivl4(
    net: &[[(f64, f64); 4]],
    nu: usize,
    nv: usize,
    s0: f64,
    s1: f64,
    t0: f64,
    t1: f64,
) -> Option<Vec<[(f64, f64); 4]>> {
    let mut mid = vec![[(0.0, 0.0); 4]; nu * nv];
    let mut row = Vec::with_capacity(nv);
    for i in 0..nu {
        for c in 0..4 {
            row.clear();
            for j in 0..nv {
                row.push(net.get(i * nv + j)?.get(c).copied()?);
            }
            let r = restrict1_ivl(&row, t0, t1)?;
            for (j, &iv) in r.iter().enumerate() {
                *mid.get_mut(i * nv + j)?.get_mut(c)? = iv;
            }
        }
    }
    let mut out = vec![[(0.0, 0.0); 4]; nu * nv];
    let mut col = Vec::with_capacity(nu);
    for j in 0..nv {
        for c in 0..4 {
            col.clear();
            for i in 0..nu {
                col.push(mid.get(i * nv + j)?.get(c).copied()?);
            }
            let r = restrict1_ivl(&col, s0, s1)?;
            for (i, &iv) in r.iter().enumerate() {
                *out.get_mut(i * nv + j)?.get_mut(c)? = iv;
            }
        }
    }
    Some(out)
}

fn hull_ivl3(net: &[[(f64, f64); 3]]) -> Option<Bounds3> {
    if net.is_empty() {
        return None;
    }
    let mut out = [(f64::INFINITY, f64::NEG_INFINITY); 3];
    for pt in net {
        for (slot, &(lo, hi)) in out.iter_mut().zip(pt) {
            if !(lo.is_finite() && hi.is_finite()) {
                return None;
            }
            slot.0 = slot.0.min(lo);
            slot.1 = slot.1.max(hi);
        }
    }
    Some(out)
}

/// Exact-before-division outward bounds for equal-weight homogeneous differences `(b - a) * deg / w0`.
/// Avoids non-injective `project(b) - project(a)` collapse when `w0 != 1` (e.g. `w0 = 3`,
/// `1.515625 / 3 == next_up(1.515625) / 3`).
fn scaled_const_weight_bounds(pairs: &[(H, H)], deg: f64, w0: f64) -> [(f64, f64); 3] {
    if pairs.is_empty() {
        return [(0.0, 0.0); 3];
    }
    if !(w0.is_finite() && w0 > 0.0 && deg.is_finite() && deg >= 0.0) {
        return [(f64::NEG_INFINITY, f64::INFINITY); 3];
    }
    let mut out = [(f64::INFINITY, f64::NEG_INFINITY); 3];
    for &(a, b) in pairs {
        for ((slot, &ak), &bk) in out.iter_mut().zip(a.iter().take(3)).zip(b.iter().take(3)) {
            if !(ak.is_finite() && bk.is_finite()) {
                return [(f64::NEG_INFINITY, f64::INFINITY); 3];
            }
            let dh = bk - ak;
            // By Sterbenz's Lemma, `bk - ak` is exact when `ak` and `bk` share sign and
            // lie within a factor of 2 (including `ak == bk` and adjacent floats).
            let sterbenz = ak == bk
                || (ak > 0.0 && bk > 0.0 && 0.5 * ak <= bk && bk <= 2.0 * ak)
                || (ak < 0.0 && bk < 0.0 && 2.0 * ak <= bk && bk <= 0.5 * ak);
            let e_sub = if sterbenz {
                0.0
            } else {
                2.0 * f64::EPSILON * (ak.abs() + bk.abs())
            };
            let q = dh / w0;
            let val = deg * q;
            let pad = if dh == 0.0 && e_sub == 0.0 {
                0.0
            } else {
                let e_sub_div = if e_sub == 0.0 {
                    0.0
                } else {
                    let r = e_sub / w0;
                    if r == 0.0 {
                        f64::MIN_POSITIVE
                    } else {
                        r * (1.0 + 4.0 * f64::EPSILON)
                    }
                };
                let e_div = if dh != 0.0 && q == 0.0 {
                    f64::MIN_POSITIVE
                } else {
                    4.0 * f64::EPSILON * q.abs()
                };
                let e_q = e_sub_div + e_div;
                deg * e_q + 16.0 * f64::EPSILON * val.abs() + f64::MIN_POSITIVE
            };
            slot.0 = slot.0.min(val - pad);
            slot.1 = slot.1.max(val + pad);
        }
    }
    out
}

fn scaled_rational_bounds(
    nums: &[V3],
    num_err: V3,
    deg: f64,
    w_min: f64,
    w_max: f64,
) -> [(f64, f64); 3] {
    if nums.is_empty() || !(w_min > 0.0) {
        return [(f64::NEG_INFINITY, f64::INFINITY); 3];
    }
    let (w2_lo, w2_hi) = (w_min * w_min, w_max * w_max);
    if !(w2_lo > 0.0 && w2_hi.is_finite()) {
        return [(f64::NEG_INFINITY, f64::INFINITY); 3];
    }
    let mut out = [(f64::INFINITY, f64::NEG_INFINITY); 3];
    for v in nums {
        for ((slot, &vk), &ek) in out.iter_mut().zip(v).zip(&num_err) {
            let val_lo = deg * (vk - ek);
            let val_hi = deg * (vk + ek);
            slot.0 = slot.0.min(val_lo);
            slot.1 = slot.1.max(val_hi);
        }
    }
    for slot in &mut out {
        let lo = if slot.0 >= 0.0 {
            slot.0 / w2_hi
        } else {
            slot.0 / w2_lo
        };
        let hi = if slot.1 >= 0.0 {
            slot.1 / w2_lo
        } else {
            slot.1 / w2_hi
        };
        let pad = 64.0 * f64::EPSILON * lo.abs().max(hi.abs())
            + if slot.0 != 0.0 || slot.1 != 0.0 {
                f64::MIN_POSITIVE
            } else {
                0.0
            };
        *slot = (lo - pad, hi + pad);
    }
    out
}

/// Outward interval bounds on the first derivative `E'(t)` of a rational Bézier
/// curve `c` over `[0, 1]`.
pub fn curve_deriv_bounds(c: &[H]) -> [(f64, f64); 3] {
    let n = c.len().saturating_sub(1);
    if n == 0 {
        return [(0.0, 0.0); 3];
    }
    let w0 = c.first().map_or(1.0, |h| h[3]);
    let rational = c.iter().any(|h| h[3] != w0);
    if !rational {
        let pairs: Vec<(H, H)> = c
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some((*a, *b)),
                _ => None,
            })
            .collect();
        return scaled_const_weight_bounds(&pairs, n as f64, w0);
    }
    let origin = c.first().map_or([0.0; 3], |&h| project(h));
    let mut shift_err = [0.0_f64; 3];
    let shifted: Vec<H> = c
        .iter()
        .map(|&h| {
            let mut out_h = [0.0; 4];
            out_h[3] = h[3];
            for (((&ok, &hk), out_k), se) in origin
                .iter()
                .zip(h.iter().take(3))
                .zip(out_h.iter_mut().take(3))
                .zip(&mut shift_err)
            {
                let ow = ok * h[3];
                *out_k = hk - ow;
                let e = 4.0 * f64::EPSILON * (hk.abs() + ow.abs());
                *se = se.max(e);
            }
            out_h
        })
        .collect();
    let (w_min, w_max) = shifted
        .iter()
        .fold((f64::INFINITY, 0.0_f64), |(lo, hi), h| {
            (lo.min(h[3]), hi.max(h[3]))
        });
    let k_deg = n - 1;
    let out_deg = n + k_deg;
    let mut nums = vec![[0.0; 3]; out_deg + 1];
    let mut num_err = [0.0_f64; 3];
    for (i, &hi) in shifted.iter().enumerate() {
        for (k, pair) in shifted.windows(2).enumerate() {
            let [a, b] = pair else {
                continue;
            };
            let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2], b[3] - a[3]];
            let alpha = binomial(n, i) * binomial(k_deg, k) / binomial(out_deg, i + k);
            if let Some(o) = nums.get_mut(i + k) {
                for (((om, &dm), &hm), (ne, &se)) in o
                    .iter_mut()
                    .zip(d.iter().take(3))
                    .zip(hi.iter().take(3))
                    .zip(num_err.iter_mut().zip(&shift_err))
                {
                    let t1 = hi[3] * dm;
                    let t2 = d[3] * hm;
                    *om += alpha * (t1 - t2);
                    *ne += alpha
                        * (2.0 * hi[3].abs() * se
                            + d[3].abs() * se
                            + 8.0 * f64::EPSILON * (t1.abs() + t2.abs()));
                }
            }
        }
    }
    scaled_rational_bounds(&nums, num_err, n as f64, w_min, w_max)
}

/// [min x, min y, min z, max x, max y, max z] of the points.
pub fn box_of(points: &[V3]) -> [f64; 6] {
    let mut b = [
        f64::INFINITY,
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    let (lo, hi) = b.split_at_mut(3);
    for p in points {
        for ((l, h), &x) in lo.iter_mut().zip(hi.iter_mut()).zip(p) {
            *l = l.min(x);
            *h = h.max(x);
        }
    }
    b
}

/// C(n, k), exact in f64 for the degrees a piece can have.
fn binomial(n: usize, k: usize) -> f64 {
    let mut r = 1.0;
    for i in 1..=k {
        r = r * (n - k + i) as f64 / i as f64;
    }
    r
}

/// A polynomial piece's control-point differences along u (dir 0) or v (dir 1): Su or Sv's Bernstein directions.
fn differences(piece: &Piece, dir: usize) -> Vec<V3> {
    let rows = piece.points().chunks(piece.dv + 1);
    let mut out = Vec::new();
    if dir == 0 {
        for (r0, r1) in rows.clone().zip(rows.skip(1)) {
            for (x, y) in r0.iter().zip(r1) {
                out.push(sub(*y, *x));
            }
        }
    } else {
        for row in rows {
            for w in row.windows(2) {
                if let [x, y] = w {
                    out.push(sub(*y, *x));
                }
            }
        }
    }
    out
}

/// Adjacent homogeneous pole pairs along u (`dir == 0`) or v (`dir == 1`).
fn hom_differences(piece: &Piece, dir: usize) -> Vec<(H, H)> {
    let rows = piece.c.chunks(piece.dv + 1);
    let mut out = Vec::new();
    if dir == 0 {
        for (r0, r1) in rows.clone().zip(rows.skip(1)) {
            for (&x, &y) in r0.iter().zip(r1) {
                out.push((x, y));
            }
        }
    } else {
        for row in rows {
            for w in row.windows(2) {
                if let [x, y] = w {
                    out.push((*x, *y));
                }
            }
        }
    }
    out
}

/// A rational piece's `w H' - w' H` along u (dir 0) or v (dir 1) plus an outward
/// rounding error bound on every numerator component.
fn derivative_numerator_with_err(piece: &Piece, dir: usize) -> (Vec<V3>, V3) {
    let (du, dv) = (piece.du, piece.dv);
    let origin = piece.c.first().map_or([0.0; 3], |&h| project(h));
    let mut shift_err = [0.0_f64; 3];
    for raw in &piece.c {
        for ((&ok, &rk), se) in origin.iter().zip(raw.iter().take(3)).zip(&mut shift_err) {
            let ow = ok * raw[3];
            *se = se.max(4.0 * f64::EPSILON * (rk.abs() + ow.abs()));
        }
    }
    let h = |i: usize, j: usize| {
        let raw = piece
            .c
            .get(i * (dv + 1) + j)
            .copied()
            .unwrap_or([f64::NAN; 4]);
        [
            raw[0] - origin[0] * raw[3],
            raw[1] - origin[1] * raw[3],
            raw[2] - origin[2] * raw[3],
            raw[3],
        ]
    };
    let (ku, kv) = if dir == 0 {
        (du.saturating_sub(1), dv)
    } else {
        (du, dv.saturating_sub(1))
    };
    let d = |k: usize, l: usize| {
        let (a, b) = if dir == 0 {
            (h(k + 1, l), h(k, l))
        } else {
            (h(k, l + 1), h(k, l))
        };
        [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
    };
    let (nu, nv) = (du + ku, dv + kv);
    let mut out = vec![[0.0; 3]; (nu + 1) * (nv + 1)];
    let mut num_err = [0.0_f64; 3];
    for i in 0..=du {
        for j in 0..=dv {
            let hij = h(i, j);
            for k in 0..=ku {
                for l in 0..=kv {
                    let dkl = d(k, l);
                    let alpha = (binomial(du, i) * binomial(ku, k) / binomial(nu, i + k))
                        * (binomial(dv, j) * binomial(kv, l) / binomial(nv, j + l));
                    if let Some(o) = out.get_mut((i + k) * (nv + 1) + j + l) {
                        for (((om, &dm), &hm), (ne, &se)) in o
                            .iter_mut()
                            .zip(dkl.iter().take(3))
                            .zip(hij.iter().take(3))
                            .zip(num_err.iter_mut().zip(&shift_err))
                        {
                            let t1 = hij[3] * dm;
                            let t2 = dkl[3] * hm;
                            *om += alpha * (t1 - t2);
                            *ne += alpha
                                * (2.0 * hij[3].abs() * se
                                    + dkl[3].abs() * se
                                    + 8.0 * f64::EPSILON * (t1.abs() + t2.abs()));
                        }
                    }
                }
            }
        }
    }
    (out, num_err)
}

/// A rational piece's w H' - w' H along u (dir 0) or v (dir 1), as Bernstein
/// coefficients: a positive multiple of Su or Sv everywhere.
fn derivative_numerator(piece: &Piece, dir: usize) -> Vec<V3> {
    derivative_numerator_with_err(piece, dir).0
}

/// Outward interval projection of a single homogeneous point `h` with
/// componentwise error bound `err`.
pub(crate) fn hom_proj_ivl(h: H, err: [f64; 4]) -> Option<Bounds3> {
    if !(h.iter().all(|v| v.is_finite()) && err.iter().all(|e| e.is_finite() && *e >= 0.0)) {
        return None;
    }
    let w_ivl = if err[3] == 0.0 {
        (h[3], h[3])
    } else {
        (sub_dn(h[3], err[3]), add_up(h[3], err[3]))
    };
    if !(w_ivl.0 > 0.0 && w_ivl.1.is_finite()) {
        return None;
    }
    let mut out = [(0.0, 0.0); 3];
    for ((slot, &hk), &ek) in out.iter_mut().zip(h.iter().take(3)).zip(err.iter().take(3)) {
        let num = if ek == 0.0 {
            (hk, hk)
        } else {
            (sub_dn(hk, ek), add_up(hk, ek))
        };
        *slot = if w_ivl == (1.0, 1.0) {
            num
        } else {
            ivl_div_1ulp(num, w_ivl)?
        };
    }
    Some(out)
}

/// Certified upper bound on `||E_true(t) - E_curve(t)||_∞` over `[0, 1]` caused
/// by homogeneous control-point error `hom_err`.
pub(crate) fn curve_hom_cartesian_err(c: &[H], hom_err: [f64; 4]) -> Option<f64> {
    if hom_err == [0.0; 4] {
        return Some(0.0);
    }
    if c.is_empty() || !hom_err.iter().all(|e| e.is_finite() && *e >= 0.0) {
        return None;
    }
    let mut w_min = f64::INFINITY;
    let mut p_max = [0.0_f64; 3];
    for h in c {
        if !(h.iter().all(|v| v.is_finite()) && h[3] > 0.0) {
            return None;
        }
        w_min = w_min.min(h[3]);
        for (pm, &hk) in p_max.iter_mut().zip(h.iter().take(3)) {
            *pm = pm.max(div_up(hk.abs(), h[3]));
        }
    }
    let w_min_true = sub_dn(w_min, hom_err[3]);
    if !(w_min_true > 0.0 && w_min_true.is_finite()) {
        return None;
    }
    let mut err = 0.0_f64;
    for (&eh, &pm) in hom_err.iter().take(3).zip(&p_max) {
        let num = add_up(eh, mul_up(pm, hom_err[3]));
        let ek = add_up(div_up(num, w_min_true), mul_up(2.0 * f64::EPSILON, pm));
        if !ek.is_finite() {
            return None;
        }
        err = err.max(ek);
    }
    Some(err)
}

/// Outward directed-interval evaluation of a rational Bézier curve `c(t)`
/// enclosing both evaluation rounding and per-pole/curve `hom_err`.
pub(crate) fn curve_eval_ivl(
    c: &[H],
    c_err: Option<&[[f64; 4]]>,
    hom_err: [f64; 4],
    t: f64,
) -> Option<Bounds3> {
    if c.is_empty() || !t.is_finite() || !hom_err.iter().all(|e| e.is_finite() && *e >= 0.0) {
        return None;
    }
    let ctrl_e =
        |idx: usize| -> [f64; 4] { c_err.and_then(|v| v.get(idx).copied()).unwrap_or(hom_err) };
    let p_ref = curve_at(c, t).0;
    if !p_ref.iter().all(|x| x.is_finite()) {
        return curve_eval_ivl_direct(c, c_err, hom_err, t);
    }
    let mut w_net = Vec::with_capacity(c.len());
    for (idx, h) in c.iter().enumerate() {
        if !(h.iter().all(|v| v.is_finite()) && h[3] > 0.0) {
            return None;
        }
        let ew = ctrl_e(idx)[3];
        if !(ew.is_finite() && ew >= 0.0) {
            return None;
        }
        w_net.push(if ew > 0.0 {
            (sub_dn(h[3], ew), add_up(h[3], ew))
        } else {
            (h[3], h[3])
        });
    }
    let w_ivl = casteljau_eval_1ulp(&w_net, t)?;
    if !(w_ivl.0 > 0.0 && w_ivl.1.is_finite()) {
        return None;
    }
    let mut out = [(0.0, 0.0); 3];
    let mut row = Vec::with_capacity(c.len());
    for (c_idx, (slot, &pk)) in out.iter_mut().zip(&p_ref).enumerate() {
        row.clear();
        for (idx, h) in c.iter().enumerate() {
            let hk = h.get(c_idx).copied()?;
            let ce = ctrl_e(idx);
            let ek = ce.get(c_idx).copied().unwrap_or(f64::INFINITY);
            let ew = ce[3];
            if !(ek.is_finite() && ek >= 0.0 && ew.is_finite() && ew >= 0.0) {
                return None;
            }
            let Some(mut rec) = exact_hom_recenter_ivl(hk, pk, h[3]) else {
                return curve_eval_ivl_direct(c, c_err, hom_err, t);
            };
            if ek > 0.0 || ew > 0.0 {
                let er = add_up(ek, mul_up(pk.abs(), ew));
                if !er.is_finite() {
                    return None;
                }
                rec = (sub_dn(rec.0, er), add_up(rec.1, er));
            }
            row.push(rec);
        }
        let num = casteljau_eval_1ulp(&row, t)?;
        let delta = ivl_div_1ulp(num, w_ivl)?;
        *slot = if delta == (0.0, 0.0) {
            (pk, pk)
        } else {
            (add_dn(pk, delta.0), add_up(pk, delta.1))
        };
    }
    Some(out)
}

fn curve_eval_ivl_direct(
    c: &[H],
    c_err: Option<&[[f64; 4]]>,
    hom_err: [f64; 4],
    t: f64,
) -> Option<Bounds3> {
    let ivls = hom_ivls_of(c, c_err, hom_err);
    let mut h_out = [(0.0, 0.0); 4];
    let mut row = Vec::with_capacity(c.len());
    for (c_idx, slot) in h_out.iter_mut().enumerate() {
        row.clear();
        for iv in &ivls {
            let cur = iv.get(c_idx).copied()?;
            if !(cur.0.is_finite() && cur.1.is_finite()) {
                return None;
            }
            row.push(cur);
        }
        *slot = casteljau_eval_1ulp(&row, t)?;
    }
    if !(h_out[3].0 > 0.0 && h_out[3].1.is_finite()) {
        return None;
    }
    Some([
        ivl_div_1ulp(h_out[0], h_out[3])?,
        ivl_div_1ulp(h_out[1], h_out[3])?,
        ivl_div_1ulp(h_out[2], h_out[3])?,
    ])
}

/// Outward interval bounds on `E'(t)` over `[0, 1]` enclosing homogeneous
/// control-point preprocessing/subdivision errors `(c_err, hom_err)` on both
/// coordinates and weights.
pub(crate) fn curve_deriv_bounds_with_err(
    c: &[H],
    c_err: Option<&[[f64; 4]]>,
    hom_err: [f64; 4],
) -> Option<Bounds3> {
    if c.is_empty() || !hom_err.iter().all(|e| e.is_finite() && *e >= 0.0) {
        return None;
    }
    let n = c.len().saturating_sub(1);
    if n == 0 {
        return Some([(0.0, 0.0); 3]);
    }
    if hom_err == [0.0; 4] {
        let b = curve_deriv_bounds(c);
        return b
            .iter()
            .all(|&(lo, hi)| lo.is_finite() && hi.is_finite())
            .then_some(b);
    }
    let ctrl_e =
        |idx: usize| -> [f64; 4] { c_err.and_then(|v| v.get(idx).copied()).unwrap_or(hom_err) };
    let p0 = curve_at(c, 0.5).0;
    if !p0.iter().all(|x| x.is_finite()) {
        return None;
    }
    let mut h_net: Vec<HIvl> = Vec::with_capacity(c.len());
    for (idx, &h) in c.iter().enumerate() {
        if !(h.iter().all(|v| v.is_finite()) && h[3] > 0.0) {
            return None;
        }
        let ce = ctrl_e(idx);
        let ew = ce[3];
        if !ew.is_finite() {
            return None;
        }
        let mut row = [(0.0, 0.0); 4];
        for (slot, ((&hk, &pk), &ek)) in row
            .iter_mut()
            .take(3)
            .zip(h.iter().take(3).zip(&p0).zip(ce.iter().take(3)))
        {
            if !ek.is_finite() {
                return None;
            }
            let mut rec = exact_hom_recenter_ivl(hk, pk, h[3])
                .unwrap_or_else(|| ivl_sub_1ulp((hk, hk), ivl_mul_1ulp((pk, pk), (h[3], h[3]))));
            if !(rec.0.is_finite() && rec.1.is_finite()) {
                return None;
            }
            if ek > 0.0 || ew > 0.0 {
                let er = add_up(ek, mul_up(pk.abs(), ew));
                if !er.is_finite() {
                    return None;
                }
                rec = (sub_dn(rec.0, er), add_up(rec.1, er));
            }
            *slot = rec;
        }
        row[3] = if ew > 0.0 {
            (sub_dn(h[3], ew), add_up(h[3], ew))
        } else {
            (h[3], h[3])
        };
        h_net.push(row);
    }
    let mut w_lo = f64::INFINITY;
    let mut w_hi = f64::NEG_INFINITY;
    let mut x_rng = [(f64::INFINITY, f64::NEG_INFINITY); 3];
    for pt in &h_net {
        w_lo = w_lo.min(pt[3].0);
        w_hi = w_hi.max(pt[3].1);
        for (slot, &iv) in x_rng.iter_mut().zip(pt.iter().take(3)) {
            slot.0 = slot.0.min(iv.0);
            slot.1 = slot.1.max(iv.1);
        }
    }
    if !(w_lo > 0.0 && w_hi.is_finite()) {
        return None;
    }
    let w_ivl = (w_lo, w_hi);
    let w2_ivl = ivl_mul_1ulp(w_ivl, w_ivl);
    if !(w2_ivl.0 > 0.0 && w2_ivl.1.is_finite()) {
        return None;
    }
    let deg = n as f64;
    let mut dx_rng = [(f64::INFINITY, f64::NEG_INFINITY); 3];
    let mut dw_rng = (f64::INFINITY, f64::NEG_INFINITY);
    for w in h_net.windows(2) {
        let [a, b] = w else {
            continue;
        };
        let dw = ivl_mul_1ulp((deg, deg), ivl_sub_1ulp(b[3], a[3]));
        dw_rng = (dw_rng.0.min(dw.0), dw_rng.1.max(dw.1));
        for (slot, (&ak, &bk)) in dx_rng
            .iter_mut()
            .zip(a.iter().take(3).zip(b.iter().take(3)))
        {
            let dx = ivl_mul_1ulp((deg, deg), ivl_sub_1ulp(bk, ak));
            slot.0 = slot.0.min(dx.0);
            slot.1 = slot.1.max(dx.1);
        }
    }
    let mut out = [(0.0, 0.0); 3];
    for ((slot, &dxk), &xk) in out.iter_mut().zip(&dx_rng).zip(&x_rng) {
        let num = ivl_sub_1ulp(ivl_mul_1ulp(dxk, w_ivl), ivl_mul_1ulp(xk, dw_rng));
        *slot = ivl_div_1ulp(num, w2_ivl)?;
    }
    Some(out)
}

/// Halves a homogeneous curve at `0.5` with directed interval de Casteljau,
/// returning `(curve, hom_err, c_err)` for both halves.
#[allow(clippy::type_complexity)]
pub(crate) fn split_curve_with_err(
    c: &[H],
    c_err: Option<&[[f64; 4]]>,
    hom_err: [f64; 4],
) -> (
    (Vec<H>, [f64; 4], Option<Vec<[f64; 4]>>),
    (Vec<H>, [f64; 4], Option<Vec<[f64; 4]>>),
) {
    let mut left = vec![[0.0; 4]; c.len()];
    let mut right = vec![[0.0; 4]; c.len()];
    let mut left_ivl = vec![[(0.0, 0.0); 4]; c.len()];
    let mut right_ivl = vec![[(0.0, 0.0); 4]; c.len()];
    let mut work = c.to_vec();
    let mut work_ivl = hom_ivls_of(c, c_err, hom_err);
    split_into_at(
        &mut work,
        0.5,
        |r, w| {
            if let Some(slot) = left.get_mut(r) {
                *slot = w;
            }
        },
        |r, w| {
            if let Some(slot) = right.get_mut(r) {
                *slot = w;
            }
        },
    );
    split_ivl_into_at(
        &mut work_ivl,
        (0.5, 0.5),
        |r, w| {
            if let Some(slot) = left_ivl.get_mut(r) {
                *slot = w;
            }
        },
        |r, w| {
            if let Some(slot) = right_ivl.get_mut(r) {
                *slot = w;
            }
        },
    );
    let (le, lce) = err_from_hom_ivls(&left, &left_ivl);
    let (re, rce) = err_from_hom_ivls(&right, &right_ivl);
    ((left, le, lce), (right, re, rce))
}

/// Restricts a homogeneous curve to `[t0, t1]` with directed interval de Casteljau,
/// returning `(curve, hom_err, c_err)`.
#[allow(clippy::type_complexity)]
pub(crate) fn restrict_curve_with_err(
    c: &[H],
    c_err: Option<&[[f64; 4]]>,
    hom_err: [f64; 4],
    t0: f64,
    t1: f64,
) -> (Vec<H>, [f64; 4], Option<Vec<[f64; 4]>>) {
    if t0 == 0.0 && t1 == 1.0 {
        return (c.to_vec(), hom_err, c_err.map(<[[f64; 4]]>::to_vec));
    }
    let split_one = |buf: &[H],
                     buf_ivl: &[HIvl],
                     x: f64,
                     x_ivl: Option<(f64, f64)>,
                     take_left: bool|
     -> (Vec<H>, Vec<HIvl>, bool) {
        let mut out = vec![[0.0; 4]; buf.len()];
        let mut out_ivl = vec![[(0.0, 0.0); 4]; buf.len()];
        let mut work = buf.to_vec();
        let mut work_ivl = buf_ivl.to_vec();
        let ok = x_ivl.is_some_and(|(a, b)| a.is_finite() && b.is_finite() && a <= b);
        if take_left {
            split_into_at(
                &mut work,
                x,
                |r, w| {
                    if let Some(slot) = out.get_mut(r) {
                        *slot = w;
                    }
                },
                |_, _| {},
            );
            if let Some(xi) = x_ivl {
                split_ivl_into_at(
                    &mut work_ivl,
                    xi,
                    |r, w| {
                        if let Some(slot) = out_ivl.get_mut(r) {
                            *slot = w;
                        }
                    },
                    |_, _| {},
                );
            }
        } else {
            split_into_at(
                &mut work,
                x,
                |_, _| {},
                |r, w| {
                    if let Some(slot) = out.get_mut(r) {
                        *slot = w;
                    }
                },
            );
            if let Some(xi) = x_ivl {
                split_ivl_into_at(
                    &mut work_ivl,
                    xi,
                    |_, _| {},
                    |r, w| {
                        if let Some(slot) = out_ivl.get_mut(r) {
                            *slot = w;
                        }
                    },
                );
            }
        }
        (out, out_ivl, ok)
    };
    let mut cur = c.to_vec();
    let mut ivl = hom_ivls_of(c, c_err, hom_err);
    let mut ok = t0.is_finite() && t1.is_finite();
    if (1.0 - t0).abs() >= t1.abs() {
        if t0 != 0.0 {
            let (nc, ni, sok) = split_one(&cur, &ivl, t0, Some((t0, t0)), false);
            cur = nc;
            ivl = ni;
            ok = ok && sok;
        }
        if t1 != 1.0 {
            let x_ivl = ivl_div_1ulp(
                ivl_sub_1ulp((t1, t1), (t0, t0)),
                ivl_sub_1ulp((1.0, 1.0), (t0, t0)),
            );
            let (nc, ni, sok) = split_one(&cur, &ivl, (t1 - t0) / (1.0 - t0), x_ivl, true);
            cur = nc;
            ivl = ni;
            ok = ok && sok;
        }
    } else {
        if t1 != 1.0 {
            let (nc, ni, sok) = split_one(&cur, &ivl, t1, Some((t1, t1)), true);
            cur = nc;
            ivl = ni;
            ok = ok && sok;
        }
        if t0 != 0.0 {
            let x_ivl = ivl_div_1ulp((t0, t0), (t1, t1));
            let (nc, ni, sok) = split_one(&cur, &ivl, t0 / t1, x_ivl, false);
            cur = nc;
            ivl = ni;
            ok = ok && sok;
        }
    }
    let (err, ce) = if ok {
        err_from_hom_ivls(&cur, &ivl)
    } else {
        ([f64::INFINITY; 4], None)
    };
    (cur, err, ce)
}

/// A rational Bézier curve (homogeneous points) at t: point and derivative.
pub fn curve_at(c: &[H], t: f64) -> (V3, V3) {
    let n = c.len().saturating_sub(1);
    let (mut b, mut db) = ([0.0; MAX_DEGREE + 1], [0.0; MAX_DEGREE + 1]);
    bernstein_into(n, t, &mut b, &mut db);
    let (mut h, mut hd) = ([0.0; 4], [0.0; 4]);
    for (ci, (&bi, &dbi)) in c.iter().zip(b.iter().zip(&db)) {
        for ((hk, hdk), &ck) in h.iter_mut().zip(&mut hd).zip(ci) {
            *hk += bi * ck;
            *hdk += dbi * ck;
        }
    }
    let w = h[3];
    let point = [h[0] / w, h[1] / w, h[2] / w];
    (point, projected_derivative(hd, point, w))
}

/// The two halves of a homogeneous curve at `x`.
pub fn split_curve_at(c: &[H], x: f64) -> (Vec<H>, Vec<H>) {
    let mut left = vec![[0.0; 4]; c.len()];
    let mut right = vec![[0.0; 4]; c.len()];
    let mut work = c.to_vec();
    split_into_at(
        &mut work,
        x,
        |r, w| {
            if let Some(slot) = left.get_mut(r) {
                *slot = w;
            }
        },
        |r, w| {
            if let Some(slot) = right.get_mut(r) {
                *slot = w;
            }
        },
    );
    (left, right)
}

/// Restricts a homogeneous curve to `[t0, t1]` via de Casteljau.
pub fn restrict_curve(c: &[H], t0: f64, t1: f64) -> Vec<H> {
    if (1.0 - t0).abs() >= t1.abs() {
        let right = if t0 == 0.0 {
            c.to_vec()
        } else {
            split_curve_at(c, t0).1
        };
        if t1 == 1.0 {
            right
        } else {
            split_curve_at(&right, (t1 - t0) / (1.0 - t0)).0
        }
    } else {
        let left = if t1 == 1.0 {
            c.to_vec()
        } else {
            split_curve_at(c, t1).0
        };
        if t0 == 0.0 {
            left
        } else {
            split_curve_at(&left, t0 / t1).1
        }
    }
}

/// The two halves of a homogeneous curve at 1/2.
pub fn split_curve(c: &[H]) -> (Vec<H>, Vec<H>) {
    split_curve_at(c, 0.5)
}

/// Projected points, box, size and tangent cone of a homogeneous curve.
pub struct Hull {
    /// The projected control points.
    pub points: Vec<V3>,
    /// Their box, as [`box_of`] gives it.
    pub bounds: [f64; 6],
    /// The box's diagonal.
    pub size: f64,
    /// A cone holding every tangent, when one narrower than a half-space is known.
    pub cone: Option<Cone>,
}

/// The hull of a homogeneous curve's control points.
pub fn curve_hull(c: &[H]) -> Hull {
    let points: Vec<V3> = c.iter().map(|&h| project(h)).collect();
    let bounds = box_of(&points);
    let differences: Vec<V3> = points
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => Some(sub(*b, *a)),
            _ => None,
        })
        .collect();
    let size = norm([
        bounds[3] - bounds[0],
        bounds[4] - bounds[1],
        bounds[5] - bounds[2],
    ]);
    Hull {
        cone: cone_of(&differences),
        points,
        bounds,
        size,
    }
}

/// Whether two boxes ([`box_of`]) are more than `pad` apart along an axis.
pub fn boxes_apart(a: &[f64; 6], b: &[f64; 6], pad: f64) -> bool {
    a[0] > b[3] + pad
        || b[0] > a[3] + pad
        || a[1] > b[4] + pad
        || b[1] > a[4] + pad
        || a[2] > b[5] + pad
        || b[2] > a[5] + pad
}

/// The range of `points` along `axis`.
fn range_along(points: &[V3], axis: V3) -> (f64, f64) {
    points
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), &p| {
            let d = dot(p, axis);
            (low.min(d), high.max(d))
        })
}

/// Whether a slab across `axis` separates two point sets.
pub fn slab_apart(a: &[V3], b: &[V3], axis: V3, pad: f64) -> bool {
    let (a0, a1) = range_along(a, axis);
    let (b0, b1) = range_along(b, axis);
    a1 + pad < b0 || b1 + pad < a0
}

/// Whether two pieces are proved more than `pad` apart: by their boxes, or by
/// a slab across either one's normal axis (widened outward by both pieces'
/// certified `hom_cartesian_err()`).
pub fn pieces_apart(a: &Piece, b: &Piece, pad: f64) -> bool {
    if boxes_apart(a.bounds(), b.bounds(), pad) {
        return true;
    }
    let (Some(ea), Some(eb)) = (a.hom_cartesian_err(), b.hom_cartesian_err()) else {
        return false;
    };
    let slab_pad = add_up(pad, mul_up(2.0, add_up(ea, eb)));
    if !slab_pad.is_finite() {
        return false;
    }
    // Slabs across each piece's own normal axis, tight for a nearly flat piece.
    for piece in [a, b] {
        if let Some(cone) = piece.cone() {
            if slab_apart(a.points(), b.points(), cone.axis, slab_pad) {
                return true;
            }
        }
    }
    false
}

/// No normal of `a` is parallel to a normal of `b`, so no curve closes in the
/// pair and every crossing is transversal (Sederberg and Meyers's loop test).
pub fn loop_free(a: &Piece, b: &Piece) -> bool {
    let (Some(ca), Some(cb)) = (a.cone(), b.cone()) else {
        return false;
    };
    let theta = det::acos(dot(ca.axis, cb.axis).clamp(-1.0, 1.0));
    let spread = ca.angle + cb.angle + 1e-9;
    theta > spread && theta < std::f64::consts::PI - spread
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Doot Round 7c #3: equal-weight `w = 3` poles with `1.515625` and
    /// `next_up(1.515625)` divide to the same `f64`; derivative bounds MUST
    /// subtract homogeneous numerators before division so they strictly enclose
    /// the true derivative `(next_up(q) - q) / 3 ≈ 7.40e-17` rather than `[0, 0]`.
    #[test]
    fn doot_r7c_equal_weight_deriv_bounds_enclose_nonzero_derivative() {
        let q = 1.515625_f64;
        let q_next = q.next_up();
        assert_eq!(q / 3.0, q_next / 3.0, "precondition: divisions collapse");
        let true_deriv = (q_next - q) / 3.0;
        assert!(true_deriv > 7.0e-17);

        let curve = [[q, 0.0, 0.0, 3.0], [q_next, 0.0, 0.0, 3.0]];
        let cb = curve_deriv_bounds(&curve);
        assert!(
            cb[0].0 <= true_deriv && true_deriv <= cb[0].1 && cb[0].1 > 0.0,
            "curve_deriv_bounds missed true derivative {true_deriv:e}: {:?}",
            cb[0]
        );

        let piece = Piece::new(
            0,
            0.0,
            1.0,
            0.0,
            1.0,
            1,
            1,
            vec![
                [q, 0.0, 0.0, 3.0],
                [q, 3.0, 0.0, 3.0],
                [q_next, 0.0, 0.0, 3.0],
                [q_next, 3.0, 0.0, 3.0],
            ],
            [false, false],
        );
        let (du_b, _) = piece.deriv_bounds();
        assert!(
            du_b[0].0 <= true_deriv && true_deriv <= du_b[0].1 && du_b[0].1 > 0.0,
            "Piece::deriv_bounds missed true derivative {true_deriv:e}: {:?}",
            du_b[0]
        );
    }

    /// Doot Round 7d #1: translated unit-weight bilinear patch `P(s, t) = (2^40 + 1.5s, 16t, 0)`
    /// restricted onto the collar `[-1e-4, 1e-4] x [0, 0.125]` MUST keep `∂x/∂s` enclosed around
    /// `1.5` (never inflating to `~1.83` from floating-point coordinate restriction).
    #[test]
    fn doot_r7d_translated_bilinear_collar_deriv_bounds_exact() {
        let base = 1099511627776.0_f64; // 2^40
        let piece = Piece::new(
            0,
            0.0,
            1.0,
            0.0,
            1.0,
            1,
            1,
            vec![
                [base, 0.0, 0.0, 1.0],
                [base, 16.0, 0.0, 1.0],
                [base + 1.5, 0.0, 0.0, 1.0],
                [base + 1.5, 16.0, 0.0, 1.0],
            ],
            [false, false],
        );
        let (ds, dt) = piece.deriv_bounds_on(-1e-4, 1e-4, 0.0, 0.125).unwrap();
        assert!(
            ds[0].0 <= 1.5 && 1.5 <= ds[0].1 && ds[0].1 - ds[0].0 <= 1e-12,
            "expected ∂x/∂s tightly enclosing 1.5, got {:?}",
            ds[0]
        );
        assert!(
            dt[1].0 <= 16.0 && 16.0 <= dt[1].1 && dt[1].1 - dt[1].0 <= 1e-12,
            "expected ∂y/∂t tightly enclosing 16.0, got {:?}",
            dt[1]
        );
    }

    /// Doot Round 7k #2: subnormal de Casteljau underflow counterexample
    /// (`η = 2^-1074`, degree-(5,1) unit-weight patch with `z_i = η * [-1, 6, -1, -2, 7, -5]`).
    /// Exact `z(1/2) = 29η/32`, whereas binary64 halving stores `4η` (error `99η/32`).
    /// Both `Piece::halves` and `Piece::restrict` MUST enclose `29η/32` rigorously!
    #[test]
    fn doot_r7k_subnormal_halves_and_restrict_enclose_exact_value() {
        let eta = f64::from_bits(1);
        let z_row = [-1.0, 6.0, -1.0, -2.0, 7.0, -5.0].map(|k| k * eta);
        let mut c = Vec::with_capacity(12);
        for (i, &z) in z_row.iter().enumerate() {
            let x = (i as f64) / 8.0;
            c.push([x, 0.0, z, 1.0]);
            c.push([x, 1.0, z, 1.0]);
        }
        let piece = Piece::new(0, 0.0, 1.0, 0.0, 1.0, 5, 1, c, [false, false]);
        // Exact z(1/2) = 29η/32 ∈ (0, η), strictly between 0 and 1*η.
        let [left, right] = piece.halves(0);
        // Nominal float midpoint pole on left[5, 0] and right[0, 0]:
        let z_left_end = left.c[5 * 2][2];
        let z_right_start = right.c[0][2];
        let e_left_end = left.ctrl_err(5 * 2)[2];
        let e_right_start = right.ctrl_err(0)[2];
        // Since 29η/32 < η, we must have z_stored - err <= 0 < 29η/32 < η <= z_stored + err
        // (and specifically err >= 4η - 0 = 4η when z_stored == 4η, i.e., |z_stored - 29η/32| <= err).
        let exact_lo = 0.0_f64;
        let exact_hi = eta;
        assert!(
            sub_dn(z_left_end, e_left_end) <= exact_lo
                && add_up(z_left_end, e_left_end) >= exact_hi,
            "left half failed to enclose 29η/32: stored={z_left_end:e}, err={e_left_end:e}"
        );
        assert!(
            sub_dn(z_right_start, e_right_start) <= exact_lo
                && add_up(z_right_start, e_right_start) >= exact_hi,
            "right half failed to enclose 29η/32: stored={z_right_start:e}, err={e_right_start:e}"
        );
        let z_ivl_l = left.eval_ivl(1.0, 0.5).unwrap()[2];
        let z_ivl_r = right.eval_ivl(0.0, 0.5).unwrap()[2];
        assert!(
            z_ivl_l.0 <= exact_lo && z_ivl_l.1 >= exact_hi,
            "left eval_ivl failed to enclose 29η/32: {z_ivl_l:?}"
        );
        assert!(
            z_ivl_r.0 <= exact_lo && z_ivl_r.1 >= exact_hi,
            "right eval_ivl failed to enclose 29η/32: {z_ivl_r:?}"
        );

        let sub = piece.restrict(0.0, 0.5, 0.0, 1.0);
        let z_sub_end = sub.c[5 * 2][2];
        let e_sub_end = sub.ctrl_err(5 * 2)[2];
        assert!(
            sub_dn(z_sub_end, e_sub_end) <= exact_lo && add_up(z_sub_end, e_sub_end) >= exact_hi,
            "restrict(0..0.5) failed to enclose 29η/32: stored={z_sub_end:e}, err={e_sub_end:e}"
        );
    }

    /// Doot Round 7k #1 support: `curve_eval_ivl` and `curve_deriv_bounds_with_err`
    /// MUST enclose both coordinate and weight homogeneous perturbations `hom_err`.
    #[test]
    fn doot_r7k_curve_eval_and_deriv_bounds_enclose_hom_err() {
        let delta = 1.0_f64 / 1_048_576.0; // 2^-20
        let edge = [[0.0, 0.5, -0.5, 1.0], [0.0, 0.5, 0.5, 1.0]];
        let hom_err = [delta, 0.0, 0.0, 0.0];
        let ev = curve_eval_ivl(&edge, None, hom_err, 0.5).unwrap();
        assert!(
            ev[0].0 <= -delta && ev[0].1 >= delta,
            "curve_eval_ivl x must enclose [-delta, +delta]: {:?}",
            ev[0]
        );
        let db = curve_deriv_bounds_with_err(&edge, None, hom_err).unwrap();
        // True x'(t) for E*(t) = ((1-t)*(-δ) + t*(+δ)) has derivative +2δ.
        assert!(
            db[0].0 <= -2.0 * delta && db[0].1 >= 2.0 * delta,
            "curve_deriv_bounds_with_err x' must enclose [-2δ, +2δ]: {:?}",
            db[0]
        );
    }
}

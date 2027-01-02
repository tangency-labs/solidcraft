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

/// Reference nominal midpoint splitter for the bitwise subdivision regression.
#[cfg(test)]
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

/// The directed interval for one rounded homogeneous control pole.
fn hom_pole_ivl(h: H, e: H) -> HIvl {
    let [x, y, z, w] = h;
    let [ex, ey, ez, ew] = e;
    let enclosure = |v: f64, ek: f64| {
        if !(v.is_finite() && ek.is_finite() && ek >= 0.0) {
            (f64::NEG_INFINITY, f64::INFINITY)
        } else if ek == 0.0 {
            (v, v)
        } else {
            (sub_dn(v, ek), add_up(v, ek))
        }
    };
    [
        enclosure(x, ex),
        enclosure(y, ey),
        enclosure(z, ez),
        enclosure(w, ew),
    ]
}

/// Builds per-control-point homogeneous interval enclosures from nominal `c`
/// and optional per-pole `c_err` (falling back to `hom_err`).
fn hom_ivls_of(c: &[H], c_err: Option<&[[f64; 4]]>, hom_err: [f64; 4]) -> Vec<HIvl> {
    let mut out = Vec::with_capacity(c.len());
    for (idx, &h) in c.iter().enumerate() {
        let e = c_err.and_then(|v| v.get(idx).copied()).unwrap_or(hom_err);
        out.push(hom_pole_ivl(h, e));
    }
    out
}

/// Reduce a directed control-pole interval to the symmetric error used by Piece.
fn hom_pole_err(h: H, ivl: HIvl, hom_err: &mut H) -> H {
    let mut out = [0.0; 4];
    for ((e_slot, pe_slot), (v, (lo, hi))) in
        hom_err.iter_mut().zip(&mut out).zip(h.into_iter().zip(ivl))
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
    for (&hf, &hiv) in c.iter().zip(ivls) {
        c_err_vec.push(hom_pole_err(hf, hiv, &mut hom_err));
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
    cone_rows(vectors, std::iter::once(Some(vectors)), 1)
}

// Repeated rows share lengths, unit directions and extrema. Repeat only the
// ordered additions, including every retained occurrence in the tiny-count test.
#[inline]
fn cone_rows<'a>(
    vectors: &'a [V3],
    rows: impl Iterator<Item = Option<&'a [V3]>>,
    repeats: usize,
) -> Option<Cone> {
    let longest = vectors.iter().map(|&v| norm(v)).fold(0.0, f64::max);
    let tiny = 1e-12 * longest;
    let mut units = Vec::with_capacity(vectors.len());
    let mut sum = [0.0; 3];
    for row in rows {
        let start = units.len();
        for &v in row? {
            let length = norm(v);
            if !(length > tiny) {
                continue;
            }
            let u = scale(v, 1.0 / length);
            sum = add(sum, u);
            units.push(u);
        }
        for _ in 1..repeats {
            for &u in units.get(start..)? {
                sum = add(sum, u);
            }
        }
    }
    let length = norm(sum);
    if units.is_empty() || !(length > 1e-12 * (units.len() * repeats) as f64) {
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
    cartesian_err: OnceCell<Option<f64>>,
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
            cartesian_err: OnceCell::new(),
            points: OnceCell::new(),
            bounds: OnceCell::new(),
            cone: OnceCell::new(),
            halves: [OnceCell::new(), OnceCell::new()],
        }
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
        // These caches depend on the preprocessing enclosures.
        self.cartesian_err = OnceCell::new();
        self.bounds = OnceCell::new();
        self.halves = [OnceCell::new(), OnceCell::new()];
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
    pub fn is_exact_from_patch(&self) -> bool {
        self.hom_err == [0.0; 4]
    }

    /// Certified upper bound on `||P_true(s, t) - P_piece(s, t)||_∞` over `[0, 1]^2`
    /// caused by `self.hom_err` (homogenization / Boehm knot-insertion / de Casteljau
    /// preprocessing rounding). Returns `Some(0.0)` when `self.is_exact_from_patch()`.
    pub(crate) fn hom_cartesian_err(&self) -> Option<f64> {
        self.hom_cartesian_err_for_unit_box(None)
    }

    /// `unit_box` is the nominal box of a nonempty control net proved finite
    /// with all weights exactly one and zero weight error. Its axis extrema
    /// give the same maxima of |X/W| as the general scan.
    fn hom_cartesian_err_for_unit_box(&self, unit_box: Option<&[f64; 6]>) -> Option<f64> {
        if self.hom_err == [0.0; 4] {
            return Some(0.0);
        }
        *self.cartesian_err.get_or_init(|| {
            if let Some(b) = unit_box {
                if !self.hom_err.iter().all(|e| e.is_finite() && *e >= 0.0) {
                    return None;
                }
                let p_max = [
                    b[0].abs().max(b[3].abs()),
                    b[1].abs().max(b[4].abs()),
                    b[2].abs().max(b[5].abs()),
                ];
                self.cartesian_err_from_extrema(1.0, p_max)
            } else {
                self.compute_cartesian_err()
            }
        })
    }
    fn compute_cartesian_err(&self) -> Option<f64> {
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
        self.cartesian_err_from_extrema(w_min_true, p_max)
    }

    fn cartesian_err_from_extrema(&self, w_min_true: f64, p_max: V3) -> Option<f64> {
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
            let points = self.points();
            let mut b = box_of(points);
            // An exact homogeneous net can still round during projection.
            // A non-extremal rounded projection cannot cross an adjacent
            // floating-point bound, so direct only potential extrema.
            let mut finite_unit_net = self.hom_err != [0.0; 4]
                && self.hom_err[3] == 0.0
                && self.c.len() == points.len()
                && !self.c.is_empty();
            let (lo, hi) = b.split_at_mut(3);
            for (&h, &point) in self.c.iter().zip(points) {
                if h[3] == 1.0 {
                    if finite_unit_net {
                        finite_unit_net = h.iter().take(3).all(|x| x.is_finite());
                    }
                    continue;
                }
                finite_unit_net = false;
                for ((lb, ub), (&x, &projected)) in
                    lo.iter_mut().zip(hi.iter_mut()).zip(h.iter().zip(&point))
                {
                    if projected <= *lb {
                        *lb = lb.min(div_dn(x, h[3]));
                    }
                    if projected >= *ub {
                        *ub = ub.max(div_up(x, h[3]));
                    }
                }
            }
            if let Some(e) = self.hom_cartesian_err_for_unit_box(finite_unit_net.then_some(&b)) {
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
            if let Some(tile) = normal_tile(self) {
                let rows = (0..self.du).map(|i| tile.get(i * self.dv..(i + 1) * self.dv));
                return cone_rows(&tile, rows, (self.du + 1) * (self.dv + 1));
            }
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
            let mut left_c_err = vec![[0.0; 4]; self.c.len()];
            let mut right_c_err = vec![[0.0; 4]; self.c.len()];
            let mut left_err = [0.0; 4];
            let mut right_err = [0.0; 4];
            let mut work = vec![([0.0; 4], [(0.0, 0.0); 4]); n + 1];

            // Each source pole is read once. Walk the paired de Casteljau
            // triangle, reducing each exposed interval immediately to c_err.
            let emit = |idx, (h, ivl), net: &mut [H], errors: &mut [H], max_err: &mut H| {
                if let Some((pole, err)) = net.get_mut(idx).zip(errors.get_mut(idx)) {
                    *pole = h;
                    *err = hom_pole_err(h, ivl, max_err);
                }
            };
            for j in 0..=m {
                for (i, (w, wi)) in work.iter_mut().enumerate() {
                    let idx = index(i, j);
                    if let Some(&h) = self.c.get(idx) {
                        *w = h;
                        *wi = hom_pole_ivl(h, self.ctrl_err(idx));
                    }
                }
                for r in 0..=n {
                    if let Some(&edge) = work.first() {
                        emit(index(r, j), edge, &mut left, &mut left_c_err, &mut left_err);
                    }
                    if let Some(&edge) = work.get(n - r) {
                        emit(
                            index(n - r, j),
                            edge,
                            &mut right,
                            &mut right_c_err,
                            &mut right_err,
                        );
                    }
                    for i in 0..n - r {
                        if let Some([(a, ai), (b, bi)]) = work.get_mut(i..i + 2) {
                            for (((x, &y), xi), &yi) in
                                a.iter_mut().zip(b.iter()).zip(ai).zip(bi.iter())
                            {
                                *x = 0.5 * *x + 0.5 * y;
                                *xi = ivl_half(*xi, yi);
                            }
                        }
                    }
                }
            }
            let (u0, u1, v0, v1) = (self.u0, self.u1, self.v0, self.v1);
            // The low half always has the high half above it.
            let mut low_above = self.above;
            if let Some(a) = low_above.get_mut(dir) {
                *a = true;
            }
            let left_c_err = (left_err != [0.0; 4]).then_some(left_c_err);
            let right_c_err = (right_err != [0.0; 4]).then_some(right_c_err);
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
        self.deriv_bounds_on(0.0, 1.0, 0.0, 1.0)
            .unwrap_or((UNBOUNDED_DERIVATIVE, UNBOUNDED_DERIVATIVE))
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

pub(crate) use solidcore::geom::certified::{next_down as next_dn_1ulp, next_up as next_up_1ulp};
use solidcore::geom::certified::{product_bounds, quotient_bounds, sum_bounds};
use solidcore::geom::expansion::{two_product as two_prod_local, two_sum as two_sum_exact};

/// Directed lower bound on exact `a + b` (exact via Knuth `TwoSum` when no
/// rounding occurs; 1-ULP directed outward otherwise; overflow-safe).
pub(crate) fn add_dn(a: f64, b: f64) -> f64 {
    sum_bounds(a, b).0
}

/// Directed upper bound on exact `a + b` (exact via Knuth `TwoSum` when no
/// rounding occurs; 1-ULP directed outward otherwise; overflow-safe).
pub(crate) fn add_up(a: f64, b: f64) -> f64 {
    sum_bounds(a, b).1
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
    sum_bounds(a, -b).0
}

/// Directed upper bound on exact `a - b`.
pub(crate) fn sub_up(a: f64, b: f64) -> f64 {
    sum_bounds(a, -b).1
}

/// Directed lower bound on exact `a * b`: returns `0.0` only when `a == 0 || b == 0`
/// or the exact product is strictly positive and underflows; a negative underflowing
/// product rounds down to `-5e-324`.
pub(crate) fn mul_dn(a: f64, b: f64) -> f64 {
    product_bounds(a, b).0
}

/// Directed upper bound on exact `a * b`: returns `0.0` only when `a == 0 || b == 0`
/// or the exact product is strictly negative and underflows; a positive underflowing
/// product (e.g. `2^-600 * 2^-600`) rounds up to `+5e-324`.
pub(crate) fn mul_up(a: f64, b: f64) -> f64 {
    product_bounds(a, b).1
}

/// Directed lower bound on exact `a / b` (`b != 0` finite).
pub(crate) fn div_dn(a: f64, b: f64) -> f64 {
    quotient_bounds(a, b).0
}

/// Directed upper bound on exact `a / b` (`b != 0` finite).
pub(crate) fn div_up(a: f64, b: f64) -> f64 {
    quotient_bounds(a, b).1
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
            let next = if a == b && (in_unit || a.0 == a.1) {
                // Equal ranges stay equal under a convex blend. Extrapolation can widen
                // them unless both inputs are the same exact value.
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

const UNBOUNDED_DERIVATIVE: Bounds3 = [(f64::NEG_INFINITY, f64::INFINITY); 3];

/// Outward interval bounds on the first derivative of a rational Bézier curve.
/// Reuse the directed tensor-product proof with degree zero in the other axis.
pub fn curve_deriv_bounds(c: &[H]) -> Bounds3 {
    let Some(degree) = c.len().checked_sub(1) else {
        return UNBOUNDED_DERIVATIVE;
    };
    if degree == 0 {
        return [(0.0, 0.0); 3];
    }
    if degree > MAX_DEGREE {
        return UNBOUNDED_DERIVATIVE;
    }
    Piece::new(0, 0.0, 1.0, 0.0, 1.0, degree, 0, c.to_vec(), [false; 2])
        .deriv_bounds()
        .0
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

// A translation net gives each u difference dv+1 identical copies,
// and repeats the entire v row du+1 times. Test both on the actual
// projected points of this piece, never by inheritance: rounding can
// break either equality when the parent is split.
fn normal_tile(piece: &Piece) -> Option<Vec<V3>> {
    fn steps(row: &[V3]) -> impl Iterator<Item = V3> + '_ {
        row.iter().zip(row.iter().skip(1)).map(|(&a, &b)| sub(b, a))
    }
    let (du, dv) = (piece.du, piece.dv);
    if !(1..=MAX_DEGREE).contains(&du)
        || !(1..=MAX_DEGREE).contains(&dv)
        || piece.c.len() != (du + 1) * (dv + 1)
    {
        return None;
    }
    let w = piece.c.first()?[3];
    if !(w > 0.0 && w.is_finite() && piece.c.iter().all(|h| h[3] == w)) {
        return None;
    }
    let points = piece.points();
    if points.len() != piece.c.len() {
        return None;
    }
    let (first, mut rest) = points.split_at_checked(dv + 1)?;
    let mut prev = first;
    let mut tile = Vec::new();
    while !rest.is_empty() {
        let (row, tail) = rest.split_at_checked(dv + 1)?;
        let u = sub(*row.first()?, *prev.first()?);
        if !row
            .iter()
            .zip(prev)
            .skip(1)
            .all(|(&b, &a)| sub(b, a).map(f64::to_bits) == u.map(f64::to_bits))
            || !steps(row)
                .zip(steps(first))
                .all(|(a, b)| a.map(f64::to_bits) == b.map(f64::to_bits))
        {
            return None;
        }
        tile.extend(steps(first).map(|v| cross(u, v)));
        prev = row;
        rest = tail;
    }
    tile.iter().flatten().all(|x| x.is_finite()).then_some(tile)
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

/// A rational piece's `w H' - w' H` along u (dir 0) or v (dir 1)
/// as nominal Bernstein coefficients for the normal-cone heuristic.
fn derivative_numerator(piece: &Piece, dir: usize) -> Vec<V3> {
    let (du, dv) = (piece.du, piece.dv);
    let origin = piece.c.first().map_or([0.0; 3], |&h| project(h));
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
    for i in 0..=du {
        for j in 0..=dv {
            let hij = h(i, j);
            for k in 0..=ku {
                for l in 0..=kv {
                    let dkl = d(k, l);
                    let alpha = (binomial(du, i) * binomial(ku, k) / binomial(nu, i + k))
                        * (binomial(dv, j) * binomial(kv, l) / binomial(nv, j + l));
                    if let Some(o) = out.get_mut((i + k) * (nv + 1) + j + l) {
                        for ((om, &dm), &hm) in
                            o.iter_mut().zip(dkl.iter().take(3)).zip(hij.iter().take(3))
                        {
                            let t1 = hij[3] * dm;
                            let t2 = dkl[3] * hm;
                            *om += alpha * (t1 - t2);
                        }
                    }
                }
            }
        }
    }
    out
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

    #[test]
    fn equal_interval_poles_widen_when_extrapolated() {
        let ranges = [(-1.0, 1.0); 2];
        for t in [-0.25, 1.25] {
            let (lo, hi) = casteljau_eval_1ulp(&ranges, t).unwrap();
            assert!(lo <= -1.5 && hi >= 1.5, "{t}: [{lo}, {hi}]");
            assert_eq!(casteljau_eval_1ulp(&[(2.0, 2.0); 2], t), Some((2.0, 2.0)));
        }
        assert_eq!(casteljau_eval_1ulp(&ranges, 0.25), Some((-1.0, 1.0)));
    }

    #[test]
    fn both_weighted_evaluators_enclose_equal_interval_extrapolations() {
        let piece = Piece::new(
            0,
            0.0,
            1.0,
            0.0,
            1.0,
            1,
            1,
            vec![
                [0.0, 0.0, 0.0, 2.0],
                [0.0, 3.0, 0.0, 3.0],
                [0.0, 0.0, 2.0, 2.0],
                [0.0, 3.0, 3.0, 3.0],
            ],
            [false; 2],
        )
        .with_hom_errs([1.0, 0.0, 0.0, 0.0], None);
        for t in [-0.25, 1.25] {
            // Each x numerator permits [-1, 1]. Opposite exact endpoints give
            // +/-1.5 when extrapolated; the positive interpolated weight is 2+t.
            let extreme = 1.5 / (2.0 + t);
            for enclosure in [piece.eval_ivl(0.5, t), piece.eval_ivl_direct(0.5, t)] {
                let (lo, hi) = enclosure.unwrap()[0];
                assert!(lo <= -extreme && hi >= extreme, "{t}: [{lo}, {hi}]");
            }
        }
    }

    #[test]
    fn translation_tile_matches_expanded_cone_or_declines() {
        let patch = |c| Piece::new(0, 0.0, 1.0, 0.0, 1.0, 3, 3, c, [false; 2]);
        let bits = |cone: Option<Cone>| cone.map(|c| (c.axis.map(f64::to_bits), c.angle.to_bits()));
        let compare = |p: &Piece| {
            let v = differences(p, 1);
            let full: Vec<_> = differences(p, 0)
                .into_iter()
                .flat_map(|a| v.iter().map(move |&b| cross(a, b)))
                .collect();
            assert_eq!(full.len(), 144);
            assert_eq!(normal_tile(p).unwrap().len(), 9);
            assert_eq!(bits(p.cone()), bits(cone_of(&full)));
        };
        // Nonplanar and asymmetric, including collapsed rows, tiny
        // differences and an entirely zero net.
        let mut c = Vec::new();
        for i in [0.0, 1.0, 3.0, 7.0] {
            for j in [0.0, 1.0, 2.0, 4.0] {
                c.push([i, j, (i * i - 3.0 * j * j) / 32.0, 1.0]);
            }
        }
        compare(&patch(c.clone()));
        compare(&patch(c.iter().map(|h| h.map(|x| x * 2.0)).collect()));
        compare(&patch(vec![[0.0, 0.0, 0.0, 1.0]; 16]));
        let mut tiny = Vec::new();
        for i in [0.0, 0.0, 1e-14, 1.0] {
            for j in [0.0, 1.0, 2.0, 3.0] {
                tiny.push([i, j, j * j, 1.0]);
            }
        }
        compare(&patch(tiny));

        let mut bad = c.clone();
        bad[15][1] = f64::from_bits(bad[15][1].to_bits() + 1);
        assert!(normal_tile(&patch(bad)).is_none());
        let mut bad = c.clone();
        bad[0][3] = 1.0 + f64::EPSILON;
        assert!(normal_tile(&patch(bad)).is_none());
        let mut bad = vec![[0.0, 0.0, 0.0, 1.0]; 16];
        bad[4][0] = -0.0;
        assert!(normal_tile(&patch(bad)).is_none());
        // U differences all round to (1, 0, 0), yet the first v
        // difference includes a small x step only on the first row.
        let mut uneven = Vec::new();
        for i in 0..4 {
            for j in 0..4 {
                let x = if i == 0 && j == 1 {
                    f64::EPSILON / 8.0
                } else {
                    f64::from(i)
                };
                uneven.push([x, f64::from(j), 0.0, 1.0]);
            }
        }
        let p = patch(uneven);
        assert!(differences(&p, 0).iter().all(|a| *a == [1.0, 0.0, 0.0]));
        assert!(normal_tile(&p).is_none());
        c.pop();
        assert!(normal_tile(&patch(c)).is_none());

        // Parent steps all equal. With a tie at 1 + eps/2, rounding
        // produces steps of zero and one ulp in adjacent columns.
        let mut input = Vec::new();
        for i in 0..4 {
            for j in 0..4 {
                input.push([
                    1.0 + f64::from(i + j) * f64::EPSILON,
                    f64::from(i),
                    f64::from(j),
                    1.0,
                ]);
            }
        }
        let parent = patch(input);
        compare(&parent);
        let mut child = parent.c.clone();
        for j in 0..4 {
            let mut work: [H; 4] = std::array::from_fn(|i| parent.c[4 * i + j]);
            halve_into(&mut work, |i, h| child[4 * i + j] = h, |_, _| {});
        }
        assert!(normal_tile(&patch(child)).is_none());
    }

    /// equal-weight `w = 3` poles with `1.515625` and
    /// `next_up(1.515625)` divide to the same `f64`; derivative bounds MUST
    /// subtract homogeneous numerators before division so they strictly enclose
    /// the true derivative `(next_up(q) - q) / 3 ≈ 7.40e-17` rather than `[0, 0]`.
    #[test]
    fn equal_weight_deriv_bounds_enclose_nonzero_derivative() {
        let q = 1.515625_f64;
        let q_next = next_up_1ulp(q);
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

    #[test]
    fn nominal_unit_box_reuses_the_identical_cartesian_error_bound() {
        let eta = f64::from_bits(1);
        let e = det::powi(2.0, -46);
        for (weight, weight_err, far) in [
            (1.0, 0.0, 2.0),
            (1.0, 0.0, eta),
            (1.0, 0.0, f64::MAX),
            (1.0, 0.0, f64::NAN),
            (1.0, e, 2.0),
            (1.5, 0.0, 2.0),
        ] {
            let piece = Piece::new(
                0,
                0.0,
                1.0,
                0.0,
                1.0,
                1,
                1,
                vec![
                    [-far, eta, -0.0, 1.0],
                    [eta, 0.5, 0.25, 1.0],
                    [0.4, -3.0, 1.0, weight],
                    [0.25, -0.0, -eta, 1.0],
                ],
                [false; 2],
            )
            .with_hom_errs([e, eta, 0.0, weight_err], None);
            let by_scan = piece.clone_shallow();
            let err = by_scan.hom_cartesian_err();
            let first_box = piece.bounds().map(f64::to_bits);
            assert_eq!(piece.cartesian_err.get(), Some(&err));
            assert_eq!(first_box, by_scan.bounds().map(f64::to_bits));
        }
    }

    #[test]
    fn fused_halves_are_bitwise_identical_to_the_two_pass_split() {
        // Reconstruct the previous implementation without the fused traversal.
        let legacy = |piece: &Piece, dir| {
            let (n, m) = if dir == 0 {
                (piece.du, piece.dv)
            } else {
                (piece.dv, piece.du)
            };
            let idx = |i, j| {
                if dir == 0 {
                    i * (piece.dv + 1) + j
                } else {
                    j * (piece.dv + 1) + i
                }
            };
            let mut l = vec![[0.0; 4]; piece.c.len()];
            let mut r = l.clone();
            let mut li = vec![[(0.0, 0.0); 4]; piece.c.len()];
            let mut ri = li.clone();
            let ivls = hom_ivls_of(&piece.c, piece.c_err.as_deref(), piece.hom_err);
            for j in 0..=m {
                let mut w: Vec<H> = (0..=n).map(|i| piece.c[idx(i, j)]).collect();
                let mut wi: Vec<HIvl> = (0..=n).map(|i| ivls[idx(i, j)]).collect();
                halve_into(&mut w, |i, h| l[idx(i, j)] = h, |i, h| r[idx(i, j)] = h);
                split_ivl_into_at(
                    &mut wi,
                    (0.5, 0.5),
                    |i, h| li[idx(i, j)] = h,
                    |i, h| ri[idx(i, j)] = h,
                );
            }
            let le = err_from_hom_ivls(&l, &li);
            let re = err_from_hom_ivls(&r, &ri);
            [(l, le), (r, re)]
        };

        let eta = f64::from_bits(1);
        let max = f64::MAX;
        let coords = [
            0.0,
            -0.0,
            eta,
            -eta,
            5.0 * eta,
            -7.0 * eta,
            f64::MIN_POSITIVE,
            -f64::MIN_POSITIVE,
            0.625,
            -3.125,
            max,
            max * 0.75,
            -max,
            -max * 0.75,
        ];
        let weights = [eta, f64::MIN_POSITIVE, 0.125, 1.0, 1.5, 2.0];
        for (du, dv) in [(1, 1), (2, 3), (4, 2), (MAX_DEGREE, 2)] {
            let n = (du + 1) * (dv + 1);
            for phase in 0..coords.len() {
                let c: Vec<H> = (0..n)
                    .map(|i| {
                        [
                            coords[(phase + i) % coords.len()],
                            coords[(phase + 3 * i + 1) % coords.len()],
                            coords[(phase + 7 * i + 2) % coords.len()],
                            weights[(phase + i) % weights.len()],
                        ]
                    })
                    .collect();
                let e = [eta, det::powi(2.0, -54), f64::MIN_POSITIVE, 0.0];
                let local = (0..n)
                    .map(|i| if (i + phase) % 3 == 0 { e } else { [0.0; 4] })
                    .collect();
                let piece = Piece::new(0, 0.0, 1.0, 0.0, 1.0, du, dv, c, [false; 2]);
                let piece = match phase % 3 {
                    0 => piece,
                    1 => piece.with_hom_errs(e, None),
                    _ => piece.with_hom_errs(e, Some(local)),
                };
                for dir in 0..2 {
                    for (child, (ctrl, err)) in piece.halves(dir).iter().zip(legacy(&piece, dir)) {
                        assert_eq!(child.c.len(), ctrl.len());
                        for (&a, b) in child.c.iter().zip(ctrl) {
                            assert_eq!(
                                a.map(f64::to_bits),
                                b.map(f64::to_bits),
                                "dir={dir} phase={phase}"
                            );
                        }
                        assert_eq!(
                            (child.hom_err, child.c_err.as_ref()),
                            (err.0, err.1.as_ref())
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn cached_cartesian_error_and_derived_bounds_invalidate_on_new_enclosures() {
        let e = det::powi(2.0, -40);
        let piece = Piece::new(
            0,
            0.0,
            1.0,
            0.0,
            1.0,
            1,
            1,
            vec![
                [0.0, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 1.0],
                [1.0, 0.0, 0.0, 1.0],
                [1.0, 1.0, 0.0, 1.0],
            ],
            [false; 2],
        )
        .with_hom_errs([e, 0.0, 0.0, 0.0], None);
        let prev = piece.hom_cartesian_err().unwrap();
        let low = piece.bounds()[0];
        let half_err = piece.halves(0)[0].hom_err[0];

        let piece = piece.with_hom_errs([4.0 * e, 0.0, 0.0, 0.0], None);
        assert!(piece.hom_cartesian_err().unwrap() > prev);
        assert!(piece.bounds()[0] < low);
        assert!(piece.halves(0)[0].hom_err[0] > half_err);
    }

    #[test]
    fn astra_rational_derivative_bounds_survive_small_homogeneous_scale() {
        // The represented edge is x(s) = 2^-31 s/(1+s) for both scales.
        // At 2^-530 the old W ΔX and ΔW X rounded to zero, but W² did not.
        let dx = det::powi(2.0, -31);
        for w in [1.0, det::powi(2.0, -530)] {
            let h0 = [0.0, 0.0, 0.0, w];
            let h1 = [dx * w, 0.0, 0.0, 2.0 * w];
            // Exercise the public Cartesian-pole extraction path as well.
            let patch = crate::patches::Patch {
                u_degree: 1,
                v_degree: 1,
                u_count: 2,
                v_count: 2,
                poles: vec![
                    [0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0],
                    [dx / 2.0, 0.0, 0.0],
                    [dx / 2.0, 1.0, 0.0],
                ],
                weights: Some(vec![w, w, 2.0 * w, 2.0 * w]),
                u_knots: vec![0.0, 0.0, 1.0, 1.0],
                v_knots: vec![0.0, 0.0, 1.0, 1.0],
                analytic: None,
            };
            let pieces = patch.bezier_pieces(0).unwrap();
            let piece = &pieces[0];
            assert!(piece.is_exact_from_patch());
            for (lo, hi) in [curve_deriv_bounds(&[h0, h1])[0], piece.deriv_bounds().0[0]] {
                assert!(lo.is_finite() && hi.is_finite());
                assert!(lo <= dx / 4.0 && dx <= hi, "bounds: [{lo}, {hi}]");
            }
        }
    }

    #[test]
    fn astra_exact_half_net_has_outward_cartesian_hull() {
        // The left half has endpoint X/W = 1/(3/2), which rounds down.
        let piece = Piece::new(
            0,
            0.0,
            1.0,
            0.0,
            1.0,
            1,
            1,
            vec![
                [0.0, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 1.0],
                [2.0, 0.0, 0.0, 2.0],
                [2.0, 2.0, 0.0, 2.0],
            ],
            [false; 2],
        );
        let half = &piece.halves(0)[0];
        assert!(half.is_exact_from_patch());
        assert_eq!(half.bounds()[3], next_up_1ulp(2.0 / 3.0));
        assert_eq!(half.bounds()[0], 0.0);
    }

    /// translated unit-weight bilinear patch `P(s, t) = (2^40 + 1.5s, 16t, 0)`
    /// restricted onto the collar `[-1e-4, 1e-4] x [0, 0.125]` MUST keep `∂x/∂s` enclosed around
    /// `1.5` (never inflating to `~1.83` from floating-point coordinate restriction).
    #[test]
    fn translated_bilinear_collar_deriv_bounds_exact() {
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

    /// subnormal de Casteljau underflow counterexample
    /// (`η = 2^-1074`, degree-(5,1) unit-weight patch with `z_i = η * [-1, 6, -1, -2, 7, -5]`).
    /// Exact `z(1/2) = 29η/32`, whereas binary64 halving stores `4η` (error `99η/32`).
    /// Both `Piece::halves` and `Piece::restrict` MUST enclose `29η/32` rigorously!
    #[test]
    fn subnormal_halves_and_restrict_enclose_exact_value() {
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
}

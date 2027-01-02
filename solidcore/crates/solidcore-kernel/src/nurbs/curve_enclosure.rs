//! Interval enclosures of a NURBS curve's derivatives over an interval of its parameter
//! ([`curve_derivs_over`] and its shifted forms), with the B-spline basis they are built on:
//! [`knot`], [`span`] and [`ders_basis_flat`] over a [`Mat`].
//!
//! Moved, unchanged, from `blend::fillet_section::certificate` (the curve's enclosures and
//! [`NurbsCurve`]) and `blend::fillet_section::station` (the basis), which re-export them: the
//! B-spline curve's own check reads the enclosures ([`crate::nurbs::b_spline_curve`]'s kink
//! bounds), and the nurbs layer does not reach into the blend. The errors keep the operation
//! name they had there, so no message changes.
//!
//! Fork: `sm_NurbsCurve`, `sm_NurbsCurveOf`, `sm_CurveDerivsOver`, `sm_Span` and `sm_DersBasis`
//! in `source/SMLib/src/SmFilletSection.cpp` (tangency-labs/smlib).

use crate::blend::fillet_section::interval::{cmax, cmin, Ivl};
use crate::blend::fillet_section::series::{v_hull, GnScalar, V3, VZ};
use crate::error::blend::{BlendFailure, SectionDegeneracy, SectionLimit};
use crate::error::{Result, SolidError};
use crate::geom::nurbs_enclosure::{at1, pw_at, IZ};
use crate::nurbs::b_spline_curve::BSplineCurve;

/// The operation the errors name: the module these came from (no message changes).
const OP: &str = "blend::fillet_section::certificate";

/// A row-major matrix read and written by signed indices, as the fork's nested vectors
/// are; an index outside it reads 0 and is not written (the fork's indices stay inside).
#[derive(Clone, Debug)]
pub struct Mat<T> {
    cols: usize,
    pub(crate) data: Vec<T>,
}

impl<T: GnScalar> Mat<T> {
    /// A `rows` by `cols` matrix of zeros.
    pub fn zeros(rows: usize, cols: usize) -> Self {
        Self {
            cols,
            data: vec![T::of(0.0); rows * cols],
        }
    }

    fn index(&self, i: isize, j: isize) -> Option<usize> {
        let i = usize::try_from(i).ok()?;
        let j = usize::try_from(j).ok()?;
        if j >= self.cols {
            return None;
        }
        Some(i * self.cols + j)
    }

    /// The entry at `(i, j)`, 0 outside the matrix.
    pub fn at(&self, i: isize, j: isize) -> T {
        self.index(i, j)
            .and_then(|x| self.data.get(x))
            .copied()
            .unwrap_or_else(|| T::of(0.0))
    }

    /// Sets the entry at `(i, j)`; an index outside the matrix is not written.
    pub fn set(&mut self, i: isize, j: isize, v: T) {
        if let Some(x) = self.index(i, j).and_then(|x| self.data.get_mut(x)) {
            *x = v;
        }
    }
}

/// `crU[i]` of a knot vector by a signed index (NaN outside it: never, for the fork's
/// indices, and a NaN shows in the result if it did).
#[inline]
pub fn knot(u: &[f64], i: isize) -> f64 {
    usize::try_from(i)
        .ok()
        .and_then(|i| u.get(i))
        .copied()
        .unwrap_or(f64::NAN)
}

/// `sm_Span`: the span k (`U[k] <= u < U[k+1]`, `p <= k < n`) of a parameter, the end spans
/// continued past the knots' range.
#[must_use]
pub fn span(u: &[f64], p: usize, n: usize, x: f64) -> usize {
    // the knots after the first span's start and before the last one's end, in increasing order:
    // each one at or before `x` moves the span on by one. A long edge has tens of thousands, and
    // every point asked of it looks its span up.
    let inner = u.get(p.saturating_add(1)..n.min(u.len())).unwrap_or(&[]);
    let mut k = p + inner.partition_point(|&t| x >= t);
    while k > p && knot(u, k as isize) >= knot(u, k as isize + 1) {
        k -= 1;
    }
    k
}

/// Maximum B-spline degree handled with stack buffers in [`ders_basis_into`].
pub(crate) const MAX_STACK_DEG: usize = 8;
const MAX_STACK_DIM: usize = MAX_STACK_DEG + 1;

/// Shared B-spline basis-derivative recurrence operating on caller-provided scratch slices
/// (`ndu` of length `(p + 1)^2`, `left`/`right` of length `p + 1`, `a` of length `2 * (p + 1)`).
#[inline]
#[allow(clippy::too_many_arguments)]
fn ders_basis_with_scratch<T: GnScalar>(
    u: &[f64],
    k: usize,
    p: usize,
    x: T,
    d: usize,
    ndu: &mut [T],
    left: &mut [T],
    right: &mut [T],
    a: &mut [T],
    out: &mut [T],
) {
    let stride = p + 1;
    let zero = T::of(0.0);
    let ki = k as isize;
    let at = |s: &[T], idx: usize| s.get(idx).copied().unwrap_or(zero);
    let set = |s: &mut [T], idx: usize, v: T| {
        if let Some(slot) = s.get_mut(idx) {
            *slot = v;
        }
    };
    set(ndu, 0, T::of(1.0));
    for j in 1..=p {
        let ji = j as isize;
        set(left, j, x - T::of(knot(u, ki + 1 - ji)));
        set(right, j, T::of(knot(u, ki + ji)) - x);
        let mut saved = zero;
        for r in 0..j {
            let ri = r as isize;
            // the knots are exact: their difference is rounded in T (outward for an
            // interval), never as a double first (#2559)
            let denom = T::of(knot(u, ki + ri + 1)) - T::of(knot(u, ki + 1 - ji + ri));
            set(ndu, j * stride + r, denom);
            let temp = at(ndu, r * stride + (j - 1)) / denom;
            set(ndu, r * stride + j, saved + at(right, r + 1) * temp);
            saved = at(left, j - r) * temp;
        }
        set(ndu, j * stride + j, saved);
    }
    for j in 0..=p {
        set(out, j, at(ndu, j * stride + p));
    }
    let du = d.min(p);
    if du == 0 {
        return;
    }
    for r in 0..=p {
        let (mut s1, mut s2) = (0usize, 1usize);
        set(a, 0, T::of(1.0));
        for kk in 1..=du {
            let mut dd = zero;
            let rk = r as isize - kk as isize;
            let pk = p - kk;
            if r >= kk {
                let rku = rk as usize;
                let v = at(a, s1 * stride) / at(ndu, (pk + 1) * stride + rku);
                set(a, s2 * stride, v);
                dd = v * at(ndu, rku * stride + pk);
            }
            let j1 = if rk >= -1 { 1usize } else { (-rk) as usize };
            let j2 = if (r as isize) - 1 <= pk as isize {
                kk - 1
            } else {
                p - r
            };
            for j in j1..=j2 {
                let rkj = (rk + j as isize) as usize;
                let v = (at(a, s1 * stride + j) - at(a, s1 * stride + (j - 1)))
                    / at(ndu, (pk + 1) * stride + rkj);
                set(a, s2 * stride + j, v);
                dd = dd + v * at(ndu, rkj * stride + pk);
            }
            if r <= pk {
                let v = (zero - at(a, s1 * stride + (kk - 1))) / at(ndu, (pk + 1) * stride + r);
                set(a, s2 * stride + kk, v);
                dd = dd + v * at(ndu, r * stride + pk);
            }
            set(out, kk * stride + r, dd);
            core::mem::swap(&mut s1, &mut s2);
        }
    }
    let mut f = p as f64;
    for kk in 1..=du {
        let tf = T::of(f);
        let row = kk * stride;
        for j in 0..=p {
            let v = at(out, row + j) * tf;
            set(out, row + j, v);
        }
        f *= (p - kk) as f64;
    }
}

/// Fast path of [`ders_basis_into`] for `p <= 3` (compact 4-element scratch buffers).
fn ders_basis_into_deg3<T: GnScalar>(u: &[f64], k: usize, p: usize, x: T, d: usize, out: &mut [T]) {
    const DIM: usize = 4;
    let zero = T::of(0.0);
    let mut ndu = [zero; DIM * DIM];
    let mut left = [zero; DIM];
    let mut right = [zero; DIM];
    let mut a = [zero; 2 * DIM];
    ders_basis_with_scratch(u, k, p, x, d, &mut ndu, &mut left, &mut right, &mut a, out);
}

/// Heap-backed fallback of [`ders_basis_into`] for `p > MAX_STACK_DEG`.
fn ders_basis_into_heap<T: GnScalar>(u: &[f64], k: usize, p: usize, x: T, d: usize, out: &mut [T]) {
    let stride = p + 1;
    let zero = T::of(0.0);
    let mut ndu = vec![zero; stride * stride];
    let mut left = vec![zero; stride];
    let mut right = vec![zero; stride];
    let mut a = vec![zero; 2 * stride];
    ders_basis_with_scratch(u, k, p, x, d, &mut ndu, &mut left, &mut right, &mut a, out);
}

/// Computes `ders[r * (p + 1) + j]` for `0 <= r <= d`, `0 <= j <= p` into `out` (which must
/// have length at least `(d + 1) * (p + 1)`), using stack buffers for `p <= MAX_STACK_DEG`.
pub(crate) fn ders_basis_into<T: GnScalar>(
    u: &[f64],
    k: usize,
    p: usize,
    x: T,
    d: usize,
    out: &mut [T],
) {
    let stride = p + 1;
    let total = (d + 1) * stride;
    let zero = T::of(0.0);
    if let Some(slice) = out.get_mut(..total) {
        slice.fill(zero);
    } else {
        out.fill(zero);
    }
    if p <= 3 {
        ders_basis_into_deg3(u, k, p, x, d, out);
        return;
    }
    if p > MAX_STACK_DEG {
        ders_basis_into_heap(u, k, p, x, d, out);
        return;
    }
    let mut ndu = [zero; MAX_STACK_DIM * MAX_STACK_DIM];
    let mut left = [zero; MAX_STACK_DIM];
    let mut right = [zero; MAX_STACK_DIM];
    let mut a = [zero; 2 * MAX_STACK_DIM];
    ders_basis_with_scratch(u, k, p, x, d, &mut ndu, &mut left, &mut right, &mut a, out);
}

/// [`ders_basis_ivl_into_slice`] for `p <= 3`: keeps all scratch on the stack, avoids
/// `Option<Ivl>` unwrapping on valid knot spans, and returns early when `d == 0`.
/// Bit-for-bit identical to [`ders_basis_ivl_with_scratch`].
fn ders_basis_ivl_deg3(u: &[f64], k: usize, p: usize, x: Ivl, d: usize, out: &mut [Ivl]) {
    let stride = p + 1;
    let ki = k as isize;
    let mut ndu = [IZ; 16];
    let mut inv = [IZ; 16];
    let mut left = [IZ; 4];
    let mut right = [IZ; 4];
    let mut all_valid = true;

    ndu[0] = Ivl::from(1.0);
    for j in 1..=p {
        let ji = j as isize;
        if let Some(lj) = left.get_mut(j) {
            *lj = x - Ivl::from(knot(u, ki + 1 - ji));
        }
        if let Some(rj) = right.get_mut(j) {
            *rj = Ivl::from(knot(u, ki + ji)) - x;
        }
        let mut saved = IZ;
        for r in 0..j {
            let ri = r as isize;
            let denom = Ivl::from(knot(u, ki + ri + 1)) - Ivl::from(knot(u, ki + 1 - ji + ri));
            let temp = if denom.lo > 0.0 || denom.hi < 0.0 {
                let by = Ivl::checked(1.0 / denom.hi, 1.0 / denom.lo);
                if let Some(slot) = inv.get_mut(j * stride + r) {
                    *slot = by;
                }
                at1(&ndu, r * stride + (j - 1), IZ) * by
            } else {
                all_valid = false;
                Ivl::whole()
            };
            if let Some(slot) = ndu.get_mut(r * stride + j) {
                *slot = saved + at1(&right, r + 1, IZ) * temp;
            }
            saved = at1(&left, j - r, IZ) * temp;
        }
        if let Some(slot) = ndu.get_mut(j * stride + j) {
            *slot = saved;
        }
    }
    if !all_valid {
        // Rare degenerate knot span: fall back to exact generic path with `Option<Ivl>`.
        ders_basis_ivl_on_stack::<4>(u, k, p, x, d, out);
        return;
    }
    for j in 0..=p {
        if let Some(slot) = out.get_mut(j) {
            *slot = at1(&ndu, j * stride + p, IZ);
        }
    }
    let du = d.min(p);
    if du == 0 {
        return;
    }
    let mut a = [IZ; 8];
    for r in 0..=p {
        let (mut s1, mut s2) = (0usize, 1usize);
        a[0] = Ivl::from(1.0);
        for kk in 1..=du {
            let mut dd = IZ;
            let rk = r as isize - kk as isize;
            let pk = p - kk;
            let inv_row = (pk + 1) * stride;
            if r >= kk {
                let rku = rk as usize;
                let v = at1(&a, s1 * stride, IZ) * at1(&inv, inv_row + rku, IZ);
                if let Some(slot) = a.get_mut(s2 * stride) {
                    *slot = v;
                }
                dd = v * at1(&ndu, rku * stride + pk, IZ);
            }
            let j1 = if rk >= -1 { 1usize } else { (-rk) as usize };
            let j2 = if (r as isize) - 1 <= pk as isize {
                kk - 1
            } else {
                p - r
            };
            for j in j1..=j2 {
                let rkj = (rk + j as isize) as usize;
                let v = (at1(&a, s1 * stride + j, IZ) - at1(&a, s1 * stride + (j - 1), IZ))
                    * at1(&inv, inv_row + rkj, IZ);
                if let Some(slot) = a.get_mut(s2 * stride + j) {
                    *slot = v;
                }
                dd = dd + v * at1(&ndu, rkj * stride + pk, IZ);
            }
            if r <= pk {
                let v = (IZ - at1(&a, s1 * stride + (kk - 1), IZ)) * at1(&inv, inv_row + r, IZ);
                if let Some(slot) = a.get_mut(s2 * stride + kk) {
                    *slot = v;
                }
                dd = dd + v * at1(&ndu, r * stride + pk, IZ);
            }
            if let Some(slot) = out.get_mut(kk * stride + r) {
                *slot = dd;
            }
            core::mem::swap(&mut s1, &mut s2);
        }
    }
    let mut f = p as f64;
    for kk in 1..=du {
        let tf = Ivl::from(f);
        let row = kk * stride;
        for j in 0..=p {
            if let Some(slot) = out.get_mut(row + j) {
                *slot = *slot * tf;
            }
        }
        f *= (p - kk) as f64;
    }
}

/// [`ders_basis_into`] for intervals, with the same bits: the outward rounded reciprocal of
/// each knot difference is taken once and multiplied by, where the generic loop divides by the
/// difference every time.
pub(crate) fn ders_basis_ivl_into_slice(
    u: &[f64],
    k: usize,
    p: usize,
    x: Ivl,
    d: usize,
    out: &mut [Ivl],
) {
    out.fill(IZ);
    if p <= 3 {
        ders_basis_ivl_deg3(u, k, p, x, d, out);
    } else if p <= MAX_STACK_DEG {
        ders_basis_ivl_on_stack::<MAX_STACK_DIM>(u, k, p, x, d, out);
    } else {
        let stride = p + 1;
        let mut ndu = vec![IZ; stride * stride];
        let mut inv = vec![None; stride * stride];
        let mut left = vec![IZ; stride];
        let mut right = vec![IZ; stride];
        let mut a = vec![IZ; 2 * stride];
        ders_basis_ivl_with_scratch(
            u, k, p, x, d, &mut ndu, &mut inv, &mut left, &mut right, &mut a, out,
        );
    }
}

/// [`ders_basis_ivl_into_slice`] with its scratch on the stack, for `p < DIM`.
fn ders_basis_ivl_on_stack<const DIM: usize>(
    u: &[f64],
    k: usize,
    p: usize,
    x: Ivl,
    d: usize,
    out: &mut [Ivl],
) {
    let mut ndu = [[IZ; DIM]; DIM];
    let mut inv = [[None; DIM]; DIM];
    let mut left = [IZ; DIM];
    let mut right = [IZ; DIM];
    let mut a = [[IZ; DIM]; 2];
    ders_basis_ivl_with_scratch(
        u,
        k,
        p,
        x,
        d,
        ndu.as_flattened_mut(),
        inv.as_flattened_mut(),
        &mut left,
        &mut right,
        a.as_flattened_mut(),
        out,
    );
}

/// The reciprocal of `d`, `None` where `d` holds 0.
#[inline]
fn ivl_reciprocal(d: Ivl) -> Option<Ivl> {
    (d.lo > 0.0 || d.hi < 0.0).then(|| Ivl::checked(1.0 / d.hi, 1.0 / d.lo))
}

/// `num / d` with the bits of the division, `inv` being [`ivl_reciprocal`] of `d`.
#[inline]
fn ivl_mul_recip(num: Ivl, inv: Option<Ivl>) -> Ivl {
    match inv {
        Some(r) => num * r,
        None => Ivl::whole(),
    }
}

/// [`ders_basis_with_scratch`] over intervals; `inv` (of `ndu`'s length) holds the reciprocals
/// of the knot differences in `ndu`'s lower half, at the same places.
#[inline]
#[allow(clippy::too_many_arguments)]
fn ders_basis_ivl_with_scratch(
    u: &[f64],
    k: usize,
    p: usize,
    x: Ivl,
    d: usize,
    ndu: &mut [Ivl],
    inv: &mut [Option<Ivl>],
    left: &mut [Ivl],
    right: &mut [Ivl],
    a: &mut [Ivl],
    out: &mut [Ivl],
) {
    let stride = p + 1;
    let ki = k as isize;
    let at = |s: &[Ivl], idx: usize| s.get(idx).copied().unwrap_or(IZ);
    let recip = |s: &[Option<Ivl>], idx: usize| s.get(idx).copied().flatten();
    let set = |s: &mut [Ivl], idx: usize, v: Ivl| {
        if let Some(slot) = s.get_mut(idx) {
            *slot = v;
        }
    };
    set(ndu, 0, Ivl::from(1.0));
    for j in 1..=p {
        let ji = j as isize;
        set(left, j, x - Ivl::from(knot(u, ki + 1 - ji)));
        set(right, j, Ivl::from(knot(u, ki + ji)) - x);
        let mut saved = IZ;
        for r in 0..j {
            let ri = r as isize;
            let denom = Ivl::from(knot(u, ki + ri + 1)) - Ivl::from(knot(u, ki + 1 - ji + ri));
            let by = ivl_reciprocal(denom);
            if let Some(slot) = inv.get_mut(j * stride + r) {
                *slot = by;
            }
            let temp = ivl_mul_recip(at(ndu, r * stride + (j - 1)), by);
            set(ndu, r * stride + j, saved + at(right, r + 1) * temp);
            saved = at(left, j - r) * temp;
        }
        set(ndu, j * stride + j, saved);
    }
    for j in 0..=p {
        set(out, j, at(ndu, j * stride + p));
    }
    let du = d.min(p);
    if du == 0 {
        return;
    }
    for r in 0..=p {
        let (mut s1, mut s2) = (0usize, 1usize);
        set(a, 0, Ivl::from(1.0));
        for kk in 1..=du {
            let mut dd = IZ;
            let rk = r as isize - kk as isize;
            let pk = p - kk;
            if r >= kk {
                let rku = rk as usize;
                let v = ivl_mul_recip(at(a, s1 * stride), recip(inv, (pk + 1) * stride + rku));
                set(a, s2 * stride, v);
                dd = v * at(ndu, rku * stride + pk);
            }
            let j1 = if rk >= -1 { 1usize } else { (-rk) as usize };
            let j2 = if (r as isize) - 1 <= pk as isize {
                kk - 1
            } else {
                p - r
            };
            for j in j1..=j2 {
                let rkj = (rk + j as isize) as usize;
                let v = ivl_mul_recip(
                    at(a, s1 * stride + j) - at(a, s1 * stride + (j - 1)),
                    recip(inv, (pk + 1) * stride + rkj),
                );
                set(a, s2 * stride + j, v);
                dd = dd + v * at(ndu, rkj * stride + pk);
            }
            if r <= pk {
                let v = ivl_mul_recip(
                    IZ - at(a, s1 * stride + (kk - 1)),
                    recip(inv, (pk + 1) * stride + r),
                );
                set(a, s2 * stride + kk, v);
                dd = dd + v * at(ndu, r * stride + pk);
            }
            set(out, kk * stride + r, dd);
            core::mem::swap(&mut s1, &mut s2);
        }
    }
    let mut f = p as f64;
    for kk in 1..=du {
        let tf = Ivl::from(f);
        let row = kk * stride;
        for j in 0..=p {
            let v = at(out, row + j) * tf;
            set(out, row + j, v);
        }
        f *= (p - kk) as f64;
    }
}

/// Flat matrix version of the station's `ders_basis`, returning `ders.at(r, j)` for
/// `0 <= r <= d`, `0 <= j <= p` without allocating a `Vec<Vec<T>>`.
#[must_use]
pub fn ders_basis_flat<T: GnScalar>(u: &[f64], k: usize, p: usize, x: T, d: usize) -> Mat<T> {
    let mut ders = Mat::zeros(d + 1, p + 1);
    ders_basis_into(u, k, p, x, d, &mut ders.data);
    ders
}

/// `sm_NurbsCurve`: a NURBS curve's data (the leader), as the station's `Nurbs`.
#[derive(Clone, Debug, PartialEq)]
pub struct NurbsCurve {
    /// The degree.
    pub p: usize,
    /// The number of control points.
    pub n: usize,
    /// The full knot vector.
    pub u: Vec<f64>,
    /// The homogeneous control points `(x w, y w, z w, w)`.
    pub pw: Vec<f64>,
}

impl NurbsCurve {
    /// `sm_NurbsCurveOf`: the data of a B-spline curve.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the curve has no NURB, its degree, knots and control points do not
    /// agree, or a weight is not positive.
    pub fn of(c: &BSplineCurve) -> Result<Self> {
        let (knots, mult) = c.knots(None)?;
        let (cps, ws) = c.control_polygon()?;
        let p = c.degree()?;
        let n = cps.len();
        let mut u = Vec::new();
        for (&k, &m) in knots.iter().zip(&mult) {
            for _ in 0..m {
                u.push(k);
            }
        }
        // "SmGnSectionFSG: the centre line's NURBS data do not agree"
        if p < 1 {
            return Err(SolidError::blend(
                OP,
                BlendFailure::SectionUnsupported(SectionLimit::DegreeBelowOne),
            ));
        }
        if u.len() != n + p + 1 {
            return Err(SolidError::blend(
                OP,
                BlendFailure::Defect {
                    why: "the curve's knots do not number its control points plus its order: \
                          a B-spline curve the kernel holds keeps the two consistent",
                },
            ));
        }
        let rational = ws.len() == cps.len();
        let mut pw = Vec::new();
        for (i, cp) in cps.iter().enumerate() {
            let w = if rational {
                ws.get(i).copied().unwrap_or(f64::NAN)
            } else {
                1.0
            };
            let positive = w > 0.0;
            if !positive {
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::SectionUnsupported(SectionLimit::CurveWeightNotPositive),
                ));
            }
            pw.extend_from_slice(&[cp.x * w, cp.y * w, cp.z * w, w]);
        }
        Ok(Self { p, n, u, pw })
    }
}

/// `sm_CurveDerivsOver`: the derivatives `D[0..=ld]` of the curve's polynomial piece
/// `piece` (the span of the knots it starts at; `None`: each piece `s` covers) for every
/// parameter in `s`, enclosed (hulled over the pieces).
///
/// # Errors
///
/// `SM_ERR` when no piece covers `s`.
pub fn curve_derivs_over(
    cn: &NurbsCurve,
    s: Ivl,
    ld: usize,
    piece: Option<usize>,
) -> Result<Vec<V3<Ivl>>> {
    derivs_over(cn, s, ld, piece, CurveShift::None)
}

/// [`curve_derivs_over`] of the curve moved by `−about`: the derivatives of `C − about`,
/// the homogeneous curve's point derivatives taken less `about` times the weight's, in
/// intervals, before the quotient. The derivatives of order above 0 are those of `C`;
/// enclosed about a point near `s` they are far narrower where the weights vary (the
/// quotient's `w_i C` terms are of the size of `C − about`, not of `C`'s distance from the
/// origin), as [`nurbs_partials_over_piece_about`](crate::geom::nurbs_enclosure::nurbs_partials_over_piece_about) encloses a surface's partials.
///
/// # Errors
///
/// As [`curve_derivs_over`].
pub fn curve_derivs_over_about(
    cn: &NurbsCurve,
    s: Ivl,
    ld: usize,
    piece: Option<usize>,
    about: [f64; 3],
) -> Result<Vec<V3<Ivl>>> {
    derivs_over(cn, s, ld, piece, CurveShift::About(about))
}

/// [`curve_derivs_over`], the rational quotient on each non-degenerate piece taken about the
/// curve's point at the piece's middle `o` and added back to `D[0]` (`(C − o) + o`), with no
/// extra basis evaluation. On a rational curve far from the origin every derivative is far
/// narrower than from the origin (as the certificate's `nurbs_partials_within_span_centred` centres a
/// surface's partials); a single-point interval (`a == b`), or a piece where `o` is not
/// finite, is enclosed identically to [`curve_derivs_over`].
///
/// # Errors
///
/// As [`curve_derivs_over`].
pub fn curve_derivs_over_centred(
    cn: &NurbsCurve,
    s: Ivl,
    ld: usize,
    piece: Option<usize>,
) -> Result<Vec<V3<Ivl>>> {
    derivs_over(cn, s, ld, piece, CurveShift::Middle)
}

/// Enclose the curve on a closed subinterval by its restricted Bernstein controls.
/// Each knot piece is converted from its homogeneous Taylor polynomial to Bernstein
/// form using interval arithmetic. Positive restricted weights make its Euclidean
/// curve a convex combination of those controls. Refuse nonpositive weights or a
/// span outside the knots; no sampling is used.
pub fn curve_control_box(cn: &NurbsCurve, s: Ivl) -> Option<V3<Ivl>> {
    if cn.p > solidcore_nurbs::MAX_SPLINE_DEGREE
        || cn.n <= cn.p
        || cn.n.checked_mul(4) != Some(cn.pw.len())
        || cn.n.checked_add(cn.p)?.checked_add(1)? != cn.u.len()
        || cn.u.iter().chain(&cn.pw).any(|x| !x.is_finite())
        || cn.u.windows(2).any(|pair| matches!(pair, [a, b] if a > b))
        || !s.lo.is_finite()
        || !s.hi.is_finite()
    {
        return None;
    }
    if cn
        .pw
        .chunks_exact(4)
        .any(|c| c.get(3).is_none_or(|w| !w.is_finite() || *w <= 0.0))
    {
        return None;
    }
    let cuts = crate::geom::nurbs_enclosure::knot_cuts(&cn.u, cn.p, cn.n, s.lo, s.hi, 0).ok()?;
    let mut out = None;
    for (a, b, k) in cuts {
        let basis = ders_basis_flat(&cn.u, k, cn.p, Ivl::from(a), cn.p);
        let mut derivatives = Vec::new();
        for d in 0..=cn.p {
            let mut h = [IZ; 4];
            for i in 0..=cn.p {
                let control = k.checked_add(i)?.checked_sub(cn.p)?.checked_mul(4)?;
                let coefficient = basis.at(d as isize, i as isize);
                for (axis, value) in h.iter_mut().enumerate() {
                    *value =
                        *value + coefficient * Ivl::from(*cn.pw.get(control.checked_add(axis)?)?);
                }
            }
            derivatives.push(h);
        }
        for j in 0..=cn.p {
            let mut h = [IZ; 4];
            let mut factor = Ivl::from(1.0);
            for (d, derivative) in derivatives.iter().take(j + 1).enumerate() {
                if d > 0 {
                    factor = factor * (Ivl::from(b) - Ivl::from(a)) * Ivl::from((j + 1 - d) as f64)
                        / Ivl::from((cn.p + 1 - d) as f64)
                        / Ivl::from(d as f64);
                }
                for (value, term) in h.iter_mut().zip(derivative) {
                    *value = *value + factor * *term;
                }
            }
            let [x, y, z, w] = h;
            if w.lo <= 0.0 || !w.lo.is_finite() || !w.hi.is_finite() {
                return None;
            }
            let point = V3 {
                x: x / w,
                y: y / w,
                z: z / w,
            };
            out = Some(match out {
                None => point,
                Some(previous) => v_hull(previous, point),
            });
        }
    }
    out
}

/// The point the rational quotient of [`derivs_over`] is taken about.
#[derive(Clone, Copy)]
enum CurveShift {
    /// The origin: the derivatives of `C`.
    None,
    /// `about`: the derivatives of `C − about` ([`curve_derivs_over_about`]).
    About([f64; 3]),
    /// Each non-degenerate piece's midpoint `o`, added back to `D[0]`
    /// ([`curve_derivs_over_centred`]).
    Middle,
}

/// `Ivl::from(1.0) / Ivl::from(s! as f64)` for `0 <= s <= 16` (`1/16! ~= 4.78e-14 >> WIDEN_TINY`),
/// bit-for-bit identical to runtime [`Ivl`] division.
const fn inv_fact_at(s: usize) -> Ivl {
    const WIDEN_REL: f64 = 2.3e-16;
    const WIDEN_ABS: f64 = 1.0e-300;
    let mut f = 1.0_f64;
    let mut i = 1usize;
    while i <= s {
        f *= i as f64;
        i += 1;
    }
    let q = 1.0 / f;
    let w1 = q * WIDEN_REL + WIDEN_ABS;
    let r_lo = q - w1;
    let r_hi = q + w1;
    let w_lo = r_lo * WIDEN_REL + WIDEN_ABS;
    let w_hi = r_hi * WIDEN_REL + WIDEN_ABS;
    Ivl::new(r_lo - w_lo, r_hi + w_hi)
}

/// Constant table of `Ivl::from(1.0) / Ivl::from(s! as f64)` for `s = 0..17`.
const INV_FACT: [Ivl; 17] = [
    inv_fact_at(0),
    inv_fact_at(1),
    inv_fact_at(2),
    inv_fact_at(3),
    inv_fact_at(4),
    inv_fact_at(5),
    inv_fact_at(6),
    inv_fact_at(7),
    inv_fact_at(8),
    inv_fact_at(9),
    inv_fact_at(10),
    inv_fact_at(11),
    inv_fact_at(12),
    inv_fact_at(13),
    inv_fact_at(14),
    inv_fact_at(15),
    inv_fact_at(16),
];

/// Evaluates one span `[a, b]` of [`derivs_over`] using a precomputed basis table `nb` at
/// `m = 0.5 * (a + b)` and precomputed Taylor `steps` (when `compute_steps` is false).
#[allow(clippy::too_many_arguments)]
fn derivs_over_span_with_basis(
    cn: &NurbsCurve,
    k: usize,
    a: f64,
    b: f64,
    m: f64,
    ld: usize,
    shift: CurveShift,
    nb: &[Ivl],
    am: &mut [V3<Ivl>],
    wm: &mut [Ivl],
    av: &mut [V3<Ivl>],
    wv: &mut [Ivl],
    cv: &mut [V3<Ivl>],
    steps: &mut [Ivl],
    compute_steps: bool,
    rd: &mut [V3<Ivl>],
    first: &mut bool,
) {
    let p = cn.p;
    let stride = p + 1;
    for d in 0..=p {
        let (mut x, mut y, mut z, mut w) = (IZ, IZ, IZ, IZ);
        let row = d * stride;
        for j in 0..=p {
            // k >= p (sm_Span)
            let li = 4 * (k + j - p);
            let nj = nb.get(row + j).copied().unwrap_or(IZ);
            let weight = pw_at(&cn.pw, li + 3);
            let coordinate = |axis: usize| {
                let value = Ivl::from(pw_at(&cn.pw, li + axis));
                match shift {
                    // Subtract before summing derivatives. At collapsed
                    // polynomial endpoints this preserves the exact zero
                    // controls instead of subtracting two wide sums.
                    CurveShift::About(o) => {
                        let origin = Ivl::from(o.get(axis).copied().unwrap_or(f64::NAN));
                        value
                            - if weight == 1.0 {
                                origin
                            } else {
                                origin * Ivl::from(weight)
                            }
                    }
                    _ => value,
                }
            };
            x = x + nj * coordinate(0);
            y = y + nj * coordinate(1);
            z = z + nj * coordinate(2);
            w = w + nj * Ivl::from(weight);
        }
        if let (Some(ad), Some(wd)) = (am.get_mut(d), wm.get_mut(d)) {
            *ad = V3 { x, y, z };
            *wd = w;
        }
    }
    let (about, add_back) = match shift {
        CurveShift::None | CurveShift::About(_) => (None, false),
        CurveShift::Middle if a == b => (None, false),
        CurveShift::Middle => {
            // The curve's point at the piece's middle, as doubles: any finite point is
            // sound, and this makes C − o smallest over [a, b].
            let a0 = at1(am, 0, VZ);
            let w0 = at1(wm, 0, IZ).mid();
            let o = [a0.x.mid() / w0, a0.y.mid() / w0, a0.z.mid() / w0];
            let finite = o.iter().all(|x| x.is_finite());
            (finite.then_some(o), finite)
        }
    };
    if let Some([ox, oy, oz]) = about {
        for (ad, &w) in am.iter_mut().zip(wm.iter()).take(stride) {
            // (A − o w): the homogeneous form of C − o
            ad.x = ad.x - Ivl::from(ox) * w;
            ad.y = ad.y - Ivl::from(oy) * w;
            ad.z = ad.z - Ivl::from(oz) * w;
        }
    }
    if compute_steps {
        let dt = Ivl::new(a, b) - Ivl::from(m);
        // the Taylor steps `dt^s / s!`, shared by the derivatives
        let (mut pwr, mut f) = (Ivl::from(1.0), 1.0_f64);
        for (s, step) in steps.iter_mut().take(stride).enumerate() {
            if s > 0 {
                pwr = pwr * dt;
                f *= s as f64;
            }
            let inv = INV_FACT
                .get(s)
                .copied()
                .unwrap_or_else(|| Ivl::from(1.0) / Ivl::from(f));
            *step = pwr * inv;
        }
    }
    for d in 0..=ld {
        let (mut x, mut y, mut z, mut w) = (IZ, IZ, IZ, IZ);
        for j in d..=p {
            let c = at1(steps, j - d, IZ);
            let aj = at1(am, j, VZ);
            x = x + aj.x * c;
            y = y + aj.y * c;
            z = z + aj.z * c;
            w = w + at1(wm, j, IZ) * c;
        }
        if let (Some(ad), Some(wd)) = (av.get_mut(d), wv.get_mut(d)) {
            *ad = V3 { x, y, z };
            *wd = w;
        }
    }
    let by_w0 = ivl_reciprocal(at1(wv, 0, IZ));
    for d in 0..=ld {
        let mut v = at1(av, d, VZ);
        let mut c = 1.0_f64;
        for i in 1..=d {
            c = c * (d - i + 1) as f64 / i as f64;
            let wi = at1(wv, i, IZ);
            let cdi = at1(cv, d - i, VZ);
            let cwi = Ivl::from(c) * wi;
            v.x = v.x - cwi * cdi.x;
            v.y = v.y - cwi * cdi.y;
            v.z = v.z - cwi * cdi.z;
        }
        if let Some(cd) = cv.get_mut(d) {
            *cd = V3 {
                x: ivl_mul_recip(v.x, by_w0),
                y: ivl_mul_recip(v.y, by_w0),
                z: ivl_mul_recip(v.z, by_w0),
            };
        }
    }
    if let (true, Some([ox, oy, oz])) = (add_back, about) {
        // C = (C − o) + o, rounded outward
        if let Some(c0) = cv.first_mut() {
            c0.x = c0.x + Ivl::from(ox);
            c0.y = c0.y + Ivl::from(oy);
            c0.z = c0.z + Ivl::from(oz);
        }
    }
    for (r, c) in rd.iter_mut().zip(cv.iter().take(ld + 1)) {
        if *first {
            *r = *c;
        } else {
            *r = v_hull(*r, *c);
        }
    }
    *first = false;
}

/// Evaluates one span `[a, b]` of [`derivs_over`] using caller-supplied scratch slices
/// (`nb` of len >= `(p+1)^2`, `am`/`wm` >= `p+1`, `av`/`wv`/`cv` >= `ld+1`).
#[allow(clippy::too_many_arguments)]
fn derivs_over_span_with_scratch(
    cn: &NurbsCurve,
    k: usize,
    a: f64,
    b: f64,
    ld: usize,
    shift: CurveShift,
    nb: &mut [Ivl],
    am: &mut [V3<Ivl>],
    wm: &mut [Ivl],
    av: &mut [V3<Ivl>],
    wv: &mut [Ivl],
    cv: &mut [V3<Ivl>],
    steps: &mut [Ivl],
    rd: &mut [V3<Ivl>],
    first: &mut bool,
) {
    let p = cn.p;
    let m = 0.5 * (a + b);
    ders_basis_ivl_into_slice(&cn.u, k, p, Ivl::from(m), p, nb);
    derivs_over_span_with_basis(
        cn, k, a, b, m, ld, shift, nb, am, wm, av, wv, cv, steps, true, rd, first,
    );
}

/// [`curve_derivs_over`] written into a caller-supplied slice `rd` (length >= `ld + 1`),
/// avoiding heap allocation for the output vector. Bit-for-bit identical to [`curve_derivs_over`].
pub(crate) fn curve_derivs_over_into(
    cn: &NurbsCurve,
    s: Ivl,
    ld: usize,
    piece: Option<usize>,
    rd: &mut [V3<Ivl>],
) -> Result<()> {
    derivs_over_into(cn, s, ld, piece, CurveShift::None, rd)
}

/// Return type of [`curve_plain_and_about_single_span`]: plain derivative enclosures, plus the
/// midpoint and centred derivative enclosures when the midpoint is finite.
pub(crate) type SingleSpanPlainAndAbout = (Vec<V3<Ivl>>, Option<([f64; 3], Vec<V3<Ivl>>)>);

/// Evaluates `plain = curve_derivs_over(wn, s, ld, None)`, `middle = curve_derivs_over(wn, Ivl::from(s.mid()), 0, None)`,
/// and `about = curve_derivs_over_about(wn, s, ld, None, c)` sharing the B-spline basis matrix
/// `nb` and Taylor `steps` when `s` lies on a single span (`k0 == k1`). Returns `None` when
/// multi-span (caller falls back to the three calls), or `Some((plain, c, about))` bit-for-bit
/// identical to calling all three separately.
pub(crate) fn curve_plain_and_about_single_span(
    wn: &NurbsCurve,
    s: Ivl,
    ld: usize,
) -> Option<SingleSpanPlainAndAbout> {
    if s.lo >= s.hi {
        return None;
    }
    let p = wn.p;
    let k0 = span(&wn.u, p, wn.n, s.lo);
    let k1 = span(&wn.u, p, wn.n, s.hi);
    if k0 != k1 || p > MAX_STACK_DEG || ld > MAX_STACK_DEG {
        return None;
    }
    let ki = k0 as isize;
    if knot(&wn.u, ki).partial_cmp(&knot(&wn.u, ki + 1)) != Some(core::cmp::Ordering::Less) {
        return None;
    }
    let a = if k0 == p {
        s.lo
    } else {
        cmax(s.lo, knot(&wn.u, ki))
    };
    let b = if k0 + 1 == wn.n {
        s.hi
    } else {
        cmin(s.hi, knot(&wn.u, ki + 1))
    };
    if a >= b {
        return None;
    }
    let m = 0.5 * (a + b);
    // `s.mid()` is `0.5 * (s.lo + s.hi)`. Only reuse `nb` for `middle` when `m == s.mid()`
    // and `span(m) == k0` (always true when `a == s.lo && b == s.hi`, the 99.9% case).
    if a.to_bits() != s.lo.to_bits()
        || b.to_bits() != s.hi.to_bits()
        || span(&wn.u, p, wn.n, m) != k0
    {
        return None;
    }
    let stride = p + 1;
    let mut nb = [IZ; MAX_STACK_DIM * MAX_STACK_DIM];
    let mut am = [VZ; MAX_STACK_DIM];
    let mut wm = [IZ; MAX_STACK_DIM];
    let mut av = [VZ; MAX_STACK_DIM];
    let mut wv = [IZ; MAX_STACK_DIM];
    let mut cv = [VZ; MAX_STACK_DIM];
    let mut steps = [IZ; MAX_STACK_DIM];
    let nb_slice = nb.get_mut(..stride * stride)?;
    let am_s = am.get_mut(..stride)?;
    let wm_s = wm.get_mut(..stride)?;
    let av_s = av.get_mut(..=ld)?;
    let wv_s = wv.get_mut(..=ld)?;
    let cv_s = cv.get_mut(..=ld)?;
    let steps_s = steps.get_mut(..stride)?;
    ders_basis_ivl_into_slice(&wn.u, k0, p, Ivl::from(m), p, nb_slice);

    let mut plain = vec![VZ; ld + 1];
    let mut first = true;
    derivs_over_span_with_basis(
        wn,
        k0,
        a,
        b,
        m,
        ld,
        CurveShift::None,
        nb_slice,
        am_s,
        wm_s,
        av_s,
        wv_s,
        cv_s,
        steps_s,
        true,
        &mut plain,
        &mut first,
    );

    // `middle` at `Ivl::from(m)` uses the exact same `nb_slice`, `am_s`, `wm_s`
    // just computed above! Only its `dt = Ivl::new(m, m) - Ivl::from(m)` Taylor step differs.
    let mut mid_steps = [IZ; MAX_STACK_DIM];
    let dt_mid = Ivl::new(m, m) - Ivl::from(m);
    let mut pwr = Ivl::from(1.0);
    for (idx, step) in mid_steps.iter_mut().take(stride).enumerate() {
        if idx > 0 {
            pwr = pwr * dt_mid;
        }
        let inv = INV_FACT.get(idx).copied().unwrap_or(IZ);
        *step = pwr * inv;
    }
    let (mut mx, mut my, mut mz, mut mw) = (IZ, IZ, IZ, IZ);
    for ((&c, &aj), &wj) in mid_steps
        .iter()
        .take(stride)
        .zip(am_s.iter())
        .zip(wm_s.iter())
    {
        mx = mx + aj.x * c;
        my = my + aj.y * c;
        mz = mz + aj.z * c;
        mw = mw + wj * c;
    }
    let by_mw = ivl_reciprocal(mw);
    let mid_pt = V3 {
        x: ivl_mul_recip(mx, by_mw),
        y: ivl_mul_recip(my, by_mw),
        z: ivl_mul_recip(mz, by_mw),
    };
    let c = [mid_pt.x.mid(), mid_pt.y.mid(), mid_pt.z.mid()];
    if !c.iter().all(|x| x.is_finite()) {
        return Some((plain, None));
    }
    // `about` reuses BOTH `nb_slice` AND `steps_s` (zero basis or Taylor recomputation!).
    let mut about = vec![VZ; ld + 1];
    let mut first_about = true;
    derivs_over_span_with_basis(
        wn,
        k0,
        a,
        b,
        m,
        ld,
        CurveShift::About(c),
        nb_slice,
        am_s,
        wm_s,
        av_s,
        wv_s,
        cv_s,
        steps_s,
        false,
        &mut about,
        &mut first_about,
    );
    Some((plain, Some((c, about))))
}

/// [`curve_derivs_over`], the quotient taken about the point `shift` names.
fn derivs_over(
    cn: &NurbsCurve,
    s: Ivl,
    ld: usize,
    piece: Option<usize>,
    shift: CurveShift,
) -> Result<Vec<V3<Ivl>>> {
    let ld_len = ld.checked_add(1).ok_or_else(|| {
        SolidError::blend(
            OP,
            BlendFailure::Defect {
                why:
                    "the curve's degree or the derivative order is past what its scratch can hold: \
                      a B-spline curve the kernel holds has more control points than its degree",
            },
        )
    })?;
    let mut rd = vec![VZ; ld_len];
    derivs_over_into(cn, s, ld, piece, shift, &mut rd)?;
    Ok(rd)
}

/// [`derivs_over`] writing into caller-supplied `rd` (length >= `ld + 1`).
fn derivs_over_into(
    cn: &NurbsCurve,
    s: Ivl,
    ld: usize,
    piece: Option<usize>,
    shift: CurveShift,
    rd: &mut [V3<Ivl>],
) -> Result<()> {
    let k0 = piece.unwrap_or_else(|| span(&cn.u, cn.p, cn.n, s.lo));
    let k1 = piece.unwrap_or_else(|| span(&cn.u, cn.p, cn.n, s.hi));
    let fixed = piece.is_some();
    let p = cn.p;
    // The part of span `k` that `s` covers, `None` where it covers none of it.
    let covered = |k: usize| -> Option<(f64, f64)> {
        let ki = k as isize;
        let has_span = knot(&cn.u, ki) < knot(&cn.u, ki + 1);
        if !has_span {
            return None; // a knot repeated: no span
        }
        let a = if k == p || fixed {
            s.lo
        } else {
            cmax(s.lo, knot(&cn.u, ki))
        };
        let b = if k + 1 == cn.n || fixed {
            s.hi
        } else {
            cmin(s.hi, knot(&cn.u, ki + 1))
        };
        // an interval that ends on a knot is the span it lies in, not also the next one's
        // end point
        if a > b || (a == b && s.lo < s.hi) {
            return None;
        }
        Some((a, b))
    };
    // No span covered: refused before any scratch is sized from the curve's degree (a curve's
    // fields are public, so its degree is checked only for the spans it has).
    if !(k0..=k1).any(|k| covered(k).is_some()) {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionDegenerate(SectionDegeneracy::NoSpanCoversInterval),
        ));
    }
    let sizes = p
        .checked_add(1)
        .and_then(|stride| Some((stride, stride.checked_mul(stride)?, ld.checked_add(1)?)));
    let Some((stride, stride_sq, ld_len)) = sizes else {
        return Err(SolidError::blend(
            OP,
            BlendFailure::Defect {
                why:
                    "the curve's degree or the derivative order is past what its scratch can hold: \
                      a B-spline curve the kernel holds has more control points than its degree",
            },
        ));
    };
    let mut first = true;
    let rd = match rd.split_at_mut_checked(ld_len) {
        Some((head, _)) => head,
        None => rd,
    };
    rd.fill(VZ);

    let mut run_spans = |nb: &mut [Ivl],
                         am: &mut [V3<Ivl>],
                         wm: &mut [Ivl],
                         av: &mut [V3<Ivl>],
                         wv: &mut [Ivl],
                         cv: &mut [V3<Ivl>],
                         steps: &mut [Ivl]| {
        for k in k0..=k1 {
            let Some((a, b)) = covered(k) else {
                continue;
            };
            derivs_over_span_with_scratch(
                cn, k, a, b, ld, shift, nb, am, wm, av, wv, cv, steps, rd, &mut first,
            );
        }
    };

    if p <= 3 && ld <= 3 {
        const DIM: usize = 4;
        let mut nb = [IZ; DIM * DIM];
        let mut am = [VZ; DIM];
        let mut wm = [IZ; DIM];
        let mut av = [VZ; DIM];
        let mut wv = [IZ; DIM];
        let mut cv = [VZ; DIM];
        let mut steps = [IZ; DIM];
        run_spans(
            &mut nb, &mut am, &mut wm, &mut av, &mut wv, &mut cv, &mut steps,
        );
    } else if p <= MAX_STACK_DEG && ld <= MAX_STACK_DEG {
        let mut nb = [IZ; MAX_STACK_DIM * MAX_STACK_DIM];
        let mut am = [VZ; MAX_STACK_DIM];
        let mut wm = [IZ; MAX_STACK_DIM];
        let mut av = [VZ; MAX_STACK_DIM];
        let mut wv = [IZ; MAX_STACK_DIM];
        let mut cv = [VZ; MAX_STACK_DIM];
        let mut steps = [IZ; MAX_STACK_DIM];
        run_spans(
            &mut nb, &mut am, &mut wm, &mut av, &mut wv, &mut cv, &mut steps,
        );
    } else {
        let mut nb = vec![IZ; stride_sq];
        let mut am = vec![VZ; stride];
        let mut wm = vec![IZ; stride];
        let mut av = vec![VZ; ld_len];
        let mut wv = vec![IZ; ld_len];
        let mut cv = vec![VZ; ld_len];
        let mut steps = vec![IZ; stride];
        run_spans(
            &mut nb, &mut am, &mut wm, &mut av, &mut wv, &mut cv, &mut steps,
        );
    }

    if first {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionDegenerate(SectionDegeneracy::NoSpanCoversInterval),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The clamped knots of `n` control points of degree `p` over [0, 1], evenly spaced.
    fn even_knots(p: usize, n: usize) -> Vec<f64> {
        let mut u = vec![0.0; p + 1];
        u.extend((1..n - p).map(|i| i as f64 / (n - p) as f64));
        u.extend(std::iter::repeat_n(1.0, p + 1));
        u
    }

    /// The span looked up in the sorted knots is the one a walk from the first finds, at the
    /// knots, between them, past both ends, and at no number.
    #[test]
    fn a_span_is_the_one_a_walk_along_the_knots_finds() {
        let walk = |u: &[f64], p: usize, n: usize, x: f64| {
            let mut k = p;
            while k + 1 < n && x >= knot(u, k as isize + 1) {
                k += 1;
            }
            while k > p && knot(u, k as isize) >= knot(u, k as isize + 1) {
                k -= 1;
            }
            k
        };
        // (a chain of cubic arcs, single knots, a knot met twice, one span)
        let arcs: Vec<f64> = (0..=40)
            .flat_map(|i| std::iter::repeat_n(f64::from(i), 3))
            .collect();
        let chain = [&[0.0][..], &arcs, &[40.0]].concat();
        let twice = vec![0.0, 0.0, 0.0, 0.25, 0.5, 0.5, 0.75, 1.0, 1.0, 1.0];
        for (u, p) in [
            (chain, 3),
            (even_knots(2, 9), 2),
            (twice, 2),
            (even_knots(3, 4), 3),
        ] {
            let n = u.len() - p - 1;
            let mut at: Vec<f64> = u.clone();
            at.extend(u.windows(2).map(|w| 0.5 * (w[0] + w[1])));
            at.extend([-1.0, 41.0, f64::NAN]);
            for x in at {
                assert_eq!(span(&u, p, n, x), walk(&u, p, n, x), "{x} of {u:?}");
            }
        }
    }

    fn same_bits(a: &Ivl, b: &Ivl) -> bool {
        a.lo.to_bits() == b.lo.to_bits() && a.hi.to_bits() == b.hi.to_bits()
    }

    /// The basis with its scratch on the stack, and the interval form with stored reciprocals,
    /// against the generic loop on heap scratch, for degrees on both sides of the stack limit.
    #[test]
    fn stack_ders_basis_matches_heap_bit_for_bit() {
        for p in [1_usize, 2, 3, 4, 5, 7, 8, 9, 10] {
            let n = p + 3;
            let u = even_knots(p, n);
            for x in [
                Ivl::from(0.125),
                Ivl::from(0.4),
                Ivl::from(0.99),
                Ivl::new(0.4, 0.6),
            ] {
                let sp = span(&u, p, n, x.lo);
                for d in 0..=p {
                    let mut expected = vec![IZ; (d + 1) * (p + 1)];
                    ders_basis_into_heap(&u, sp, p, x, d, &mut expected);
                    let flat = ders_basis_flat(&u, sp, p, x, d).data;
                    // stale scratch is not read
                    let mut stored = vec![Ivl::from(7.0); (d + 1) * (p + 1)];
                    ders_basis_ivl_into_slice(&u, sp, p, x, d, &mut stored);
                    for got in [&flat, &stored] {
                        assert_eq!(got.len(), expected.len());
                        for (a, b) in got.iter().zip(&expected) {
                            assert!(same_bits(a, b), "p={p} d={d} x={x:?}: {a:?} {b:?}");
                        }
                    }
                }
            }
        }
    }

    /// The loop over one span as it was before it kept its Taylor steps and reciprocals: every
    /// step, product and quotient taken where it is used.
    #[allow(clippy::too_many_arguments)]
    fn old_span_loop(
        cn: &NurbsCurve,
        k: usize,
        a: f64,
        b: f64,
        ld: usize,
        shift: CurveShift,
        nb: &mut [Ivl],
        am: &mut [V3<Ivl>],
        wm: &mut [Ivl],
        av: &mut [V3<Ivl>],
        wv: &mut [Ivl],
        cv: &mut [V3<Ivl>],
        rd: &mut [V3<Ivl>],
        first: &mut bool,
    ) {
        let p = cn.p;
        let stride = p + 1;
        // the homogeneous curve is a polynomial of degree p on the span: its derivatives
        // over [a, b] are its Taylor polynomials at the middle m, from exact point
        // derivatives (rounding only)
        let m = 0.5 * (a + b);
        ders_basis_into(&cn.u, k, p, Ivl::from(m), p, nb);
        for d in 0..=p {
            let (mut x, mut y, mut z, mut w) = (IZ, IZ, IZ, IZ);
            let row = d * stride;
            for j in 0..=p {
                // k >= p (sm_Span)
                let li = 4 * (k + j - p);
                let nj = nb.get(row + j).copied().unwrap_or(IZ);
                let weight = pw_at(&cn.pw, li + 3);
                let coordinate = |axis: usize| {
                    let value = Ivl::from(pw_at(&cn.pw, li + axis));
                    match shift {
                        // Subtract before summing derivatives. At collapsed
                        // polynomial endpoints this preserves the exact zero
                        // controls instead of subtracting two wide sums.
                        CurveShift::About(o) => {
                            let origin = Ivl::from(o.get(axis).copied().unwrap_or(f64::NAN));
                            value
                                - if weight == 1.0 {
                                    origin
                                } else {
                                    origin * Ivl::from(weight)
                                }
                        }
                        _ => value,
                    }
                };
                x = x + nj * coordinate(0);
                y = y + nj * coordinate(1);
                z = z + nj * coordinate(2);
                w = w + nj * Ivl::from(weight);
            }
            if let (Some(ad), Some(wd)) = (am.get_mut(d), wm.get_mut(d)) {
                *ad = V3 { x, y, z };
                *wd = w;
            }
        }
        let (about, add_back) = match shift {
            CurveShift::None | CurveShift::About(_) => (None, false),
            CurveShift::Middle if a == b => (None, false),
            CurveShift::Middle => {
                // The curve's point at the piece's middle, as doubles: any finite point is
                // sound, and this makes C − o smallest over [a, b].
                let a0 = at1(am, 0, VZ);
                let w0 = at1(wm, 0, IZ).mid();
                let o = [a0.x.mid() / w0, a0.y.mid() / w0, a0.z.mid() / w0];
                let finite = o.iter().all(|x| x.is_finite());
                (finite.then_some(o), finite)
            }
        };
        if let Some([ox, oy, oz]) = about {
            for (ad, &w) in am.iter_mut().zip(wm.iter()).take(stride) {
                // (A − o w): the homogeneous form of C − o
                ad.x = ad.x - Ivl::from(ox) * w;
                ad.y = ad.y - Ivl::from(oy) * w;
                ad.z = ad.z - Ivl::from(oz) * w;
            }
        }
        let dt = Ivl::new(a, b) - Ivl::from(m);
        for d in 0..=ld {
            let (mut x, mut y, mut z, mut w, mut pwr) = (IZ, IZ, IZ, IZ, Ivl::from(1.0));
            let mut f = 1.0_f64;
            for j in d..=p {
                if j > d {
                    pwr = pwr * dt;
                    f *= (j - d) as f64;
                }
                let c = pwr * (Ivl::from(1.0) / Ivl::from(f));
                let aj = at1(am, j, VZ);
                x = x + aj.x * c;
                y = y + aj.y * c;
                z = z + aj.z * c;
                w = w + at1(wm, j, IZ) * c;
            }
            if let (Some(ad), Some(wd)) = (av.get_mut(d), wv.get_mut(d)) {
                *ad = V3 { x, y, z };
                *wd = w;
            }
        }
        let w0 = at1(wv, 0, IZ);
        for d in 0..=ld {
            let mut v = at1(av, d, VZ);
            let mut c = 1.0_f64;
            for i in 1..=d {
                c = c * (d - i + 1) as f64 / i as f64;
                let wi = at1(wv, i, IZ);
                let cdi = at1(cv, d - i, VZ);
                v.x = v.x - Ivl::from(c) * wi * cdi.x;
                v.y = v.y - Ivl::from(c) * wi * cdi.y;
                v.z = v.z - Ivl::from(c) * wi * cdi.z;
            }
            if let Some(cd) = cv.get_mut(d) {
                *cd = V3 {
                    x: v.x / w0,
                    y: v.y / w0,
                    z: v.z / w0,
                };
            }
        }
        if let (true, Some([ox, oy, oz])) = (add_back, about) {
            // C = (C − o) + o, rounded outward
            if let Some(c0) = cv.first_mut() {
                c0.x = c0.x + Ivl::from(ox);
                c0.y = c0.y + Ivl::from(oy);
                c0.z = c0.z + Ivl::from(oz);
            }
        }
        for (r, c) in rd.iter_mut().zip(cv.iter().take(ld + 1)) {
            if *first {
                *r = *c;
            } else {
                *r = v_hull(*r, *c);
            }
        }
        *first = false;
    }

    /// [`derivs_over`] with [`old_span_loop`], over the spans the interval covers.
    fn old_derivs_over(
        cn: &NurbsCurve,
        s: Ivl,
        ld: usize,
        piece: Option<usize>,
        shift: CurveShift,
    ) -> Vec<V3<Ivl>> {
        let (p, n) = (cn.p, cn.n);
        let (mut rd, mut first) = (vec![VZ; ld + 1], true);
        let spans = match piece {
            Some(k) => k..=k,
            None => span(&cn.u, p, n, s.lo)..=span(&cn.u, p, n, s.hi),
        };
        for k in spans {
            let (from, to) = (knot(&cn.u, k as isize), knot(&cn.u, k as isize + 1));
            let a = if k == p || piece.is_some() {
                s.lo
            } else {
                cmax(s.lo, from)
            };
            let b = if k + 1 == n || piece.is_some() {
                s.hi
            } else {
                cmin(s.hi, to)
            };
            if from < to && a <= b && (a < b || s.lo == s.hi) {
                let (ivls, points) = (|| vec![IZ; (p + 1) * (p + 1)], || vec![VZ; p + ld + 1]);
                old_span_loop(
                    cn,
                    k,
                    a,
                    b,
                    ld,
                    shift,
                    &mut ivls(),
                    &mut points(),
                    &mut ivls(),
                    &mut points(),
                    &mut vec![IZ; ld + 1],
                    &mut points(),
                    &mut rd,
                    &mut first,
                );
            }
        }
        assert!(!first);
        rd
    }

    /// The point at `t` by de Boor in intervals: it holds the exact point.
    fn de_boor(cn: &NurbsCurve, t: f64) -> [Ivl; 3] {
        let (p, k, t) = (cn.p, span(&cn.u, cn.p, cn.n, t), Ivl::from(t));
        let u = |i: usize| Ivl::from(cn.u[i]);
        let mut d: Vec<[Ivl; 4]> = (k - p..=k)
            .map(|i| core::array::from_fn(|c| Ivl::from(cn.pw[4 * i + c])))
            .collect();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = j + k - p;
                let alpha = (t - u(i)) / (u(i + 1 + p - r) - u(i));
                let (q, h) = (d[j - 1], d[j]);
                d[j] = core::array::from_fn(|c| (Ivl::from(1.0) - alpha) * q[c] + alpha * h[c]);
            }
        }
        let [x, y, z, w] = d[p];
        [x / w, y / w, z / w]
    }

    /// Every bound of a rational curve's derivatives is the old loop's bit for bit, and the
    /// curve's own points lie in the enclosure, for degrees on both sides of both stack limits.
    #[test]
    fn derivs_over_has_the_bits_of_the_old_loop_and_covers_the_curve() {
        for p in [1_usize, 2, 3, 4, 5, 7, 8, 9, 10] {
            let n = p + 4;
            let mut pw = Vec::new();
            for i in 0..n {
                let t = i as f64 / (n - 1) as f64;
                let w = 1.0 + 0.3 * (i % 3) as f64;
                let y = [1.0, -0.5, 2.0, 0.25][i % 4];
                pw.extend([(3.0 * t - 1.0) * w, y * w, (0.1 + t * t) * w, w]);
            }
            let u = even_knots(p, n);
            let cn = NurbsCurve { p, n, u, pw };
            let wide = Ivl::new(0.2, 0.7);
            let one = span(&cn.u, p, n, 0.3);
            let about = CurveShift::About([0.4, 0.2, 0.1]);
            for shift in [CurveShift::None, CurveShift::Middle, about] {
                for (s, piece) in [
                    (wide, None),
                    (Ivl::new(0.0, 1.0), None),
                    (Ivl::from(0.3), None),
                    (Ivl::new(0.26, 0.31), Some(one)),
                ] {
                    for ld in 0..=3 {
                        let got = derivs_over(&cn, s, ld, piece, shift).unwrap();
                        let old = old_derivs_over(&cn, s, ld, piece, shift);
                        assert_eq!(got.len(), ld + 1);
                        for (a, b) in got.iter().zip(&old) {
                            for (a, b) in [(a.x, b.x), (a.y, b.y), (a.z, b.z)] {
                                assert!(a.is_finite(), "p={p} ld={ld} {s:?}");
                                assert!(same_bits(&a, &b), "p={p} ld={ld} {s:?}: {a:?} {b:?}");
                            }
                        }
                    }
                }
            }
            let over = derivs_over(&cn, wide, 0, None, CurveShift::Middle).unwrap();
            for i in 0..=50 {
                let t = 0.2 + 0.5 * (f64::from(i) / 50.0);
                let point = de_boor(&cn, t.min(0.7));
                for (a, b) in point.iter().zip([over[0].x, over[0].y, over[0].z]) {
                    assert!(b.lo <= a.hi && a.lo <= b.hi, "p={p} t={t}: {a:?} {b:?}");
                }
            }
        }
    }

    /// A curve's fields are public: a degree no scratch can hold is refused with the curve's
    /// other faults. Where no span covers the interval that is the answer, whatever the degree;
    /// where one does, the degree is refused, never a panic sizing its scratch.
    #[test]
    fn a_degree_past_the_scratch_is_refused_after_the_spans() {
        let no_span = NurbsCurve {
            p: usize::MAX - 1,
            n: 0,
            u: Vec::new(),
            pw: Vec::new(),
        };
        let err = curve_derivs_over(&no_span, Ivl::new(0.0, 1.0), 0, Some(0)).unwrap_err();
        assert!(
            err.to_string()
                .contains(SectionDegeneracy::NoSpanCoversInterval.what()),
            "{err}"
        );
        let spanned = NurbsCurve {
            p: usize::MAX,
            n: 0,
            u: vec![0.0, 1.0],
            pw: Vec::new(),
        };
        let err = curve_derivs_over(&spanned, Ivl::new(0.0, 1.0), 0, Some(0)).unwrap_err();
        assert!(err.to_string().contains("scratch"), "{err}");
        let order = NurbsCurve {
            p: 1,
            n: 2,
            u: vec![0.0, 0.0, 1.0, 1.0],
            pw: vec![0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0],
        };
        assert!(curve_derivs_over(&order, Ivl::new(0.0, 1.0), usize::MAX, None).is_err());
    }

    #[test]
    fn ders_basis_into_and_derivs_over_cover_deg3_stack_and_heap_paths() {
        // Test degrees 1, 2, 3 (deg-3 stack), 5 (deg-8 stack), and 9 (heap fallback).
        for p in [1usize, 2, 3, 5, 9] {
            let n = p + 2;
            let mut u = vec![0.0; p + 1];
            u.push(0.5);
            u.extend(std::iter::repeat_n(1.0, p + 1));
            let k = span(&u, p, n, 0.25);
            let x = Ivl::from(0.25);
            let d = p.min(3);
            let flat = ders_basis_flat(&u, k, p, x, d);
            let mut heap_out = vec![IZ; (d + 1) * (p + 1)];
            ders_basis_into_heap(&u, k, p, x, d, &mut heap_out);
            assert_eq!(flat.data.len(), heap_out.len());
            for (a, b) in flat.data.iter().zip(&heap_out) {
                assert_eq!(a.lo.to_bits(), b.lo.to_bits(), "p={p}");
                assert_eq!(a.hi.to_bits(), b.hi.to_bits(), "p={p}");
            }
            // Partition of unity for 0th derivatives.
            let sum: Ivl = (0..=p).fold(IZ, |acc, j| acc + flat.at(0, j as isize));
            assert!(sum.lo <= 1.0 && 1.0 <= sum.hi, "p={p}, sum={sum:?}");

            // Check curve_derivs_over on a straight rational curve of degree `p`.
            let mut pw = Vec::new();
            for i in 0..n {
                let t = (i as f64) / ((n - 1) as f64);
                let w = if i % 2 == 1 { 1.25 } else { 1.0 };
                pw.extend_from_slice(&[t * w, 2.0 * t * w, -0.5 * t * w, w]);
            }
            let cn = NurbsCurve { p, n, u, pw };
            let ds = curve_derivs_over(&cn, Ivl::new(0.1, 0.4), d, None).unwrap();
            assert_eq!(ds.len(), d + 1);
            assert!(ds[0].x.is_finite() && ds[1].x.lo > 0.0);
            let centred = curve_derivs_over_centred(&cn, Ivl::new(0.1, 0.4), d, None).unwrap();
            assert_eq!(centred.len(), d + 1);
            assert!(centred[0].x.is_finite() && centred[1].x.lo > 0.0);
        }
    }

    #[test]
    fn inv_fact_const_matches_interval_division_bit_for_bit() {
        let mut f = 1.0_f64;
        for (s, &got) in INV_FACT.iter().enumerate() {
            if s > 0 {
                f *= s as f64;
            }
            let want = Ivl::from(1.0) / Ivl::from(f);
            assert_eq!(got.lo.to_bits(), want.lo.to_bits(), "lo mismatch at s={s}");
            assert_eq!(got.hi.to_bits(), want.hi.to_bits(), "hi mismatch at s={s}");
        }
    }

    #[test]
    fn curve_plain_and_about_single_span_matches_three_calls_bit_for_bit() {
        let eq_v3 = |a: &[V3<Ivl>], b: &[V3<Ivl>], label: &str| {
            assert_eq!(a.len(), b.len(), "{label}: len");
            for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
                assert_eq!(x.x.lo.to_bits(), y.x.lo.to_bits(), "{label}[{i}].x.lo");
                assert_eq!(x.x.hi.to_bits(), y.x.hi.to_bits(), "{label}[{i}].x.hi");
                assert_eq!(x.y.lo.to_bits(), y.y.lo.to_bits(), "{label}[{i}].y.lo");
                assert_eq!(x.y.hi.to_bits(), y.y.hi.to_bits(), "{label}[{i}].y.hi");
                assert_eq!(x.z.lo.to_bits(), y.z.lo.to_bits(), "{label}[{i}].z.lo");
                assert_eq!(x.z.hi.to_bits(), y.z.hi.to_bits(), "{label}[{i}].z.hi");
            }
        };

        // Single-span polynomial cubic on [0, 1].
        let poly_single = NurbsCurve {
            p: 3,
            n: 4,
            u: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            pw: vec![
                0.0, 0.0, 0.0, 1.0, 1.2, 2.5, -0.3, 1.0, 3.1, 1.8, 0.9, 1.0, 4.7, -0.6, 1.4, 1.0,
            ],
        };
        // Single-span rational quadratic quarter-circle-like arc on [0, 1].
        let w1 = core::f64::consts::FRAC_1_SQRT_2;
        let rat_single = NurbsCurve {
            p: 2,
            n: 3,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            pw: vec![
                10.0,
                0.0,
                1.0,
                1.0,
                10.0 * w1,
                10.0 * w1,
                1.5 * w1,
                w1,
                0.0,
                10.0,
                2.0,
                1.0,
            ],
        };
        // Two-span polynomial cubic ([0, 0.5] and [0.5, 1.0]).
        let poly_two = NurbsCurve {
            p: 3,
            n: 5,
            u: vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
            pw: vec![
                0.0, 0.0, 0.0, 1.0, 1.2, 2.5, -0.3, 1.0, 3.1, 1.8, 0.9, 1.0, 4.7, -0.6, 1.4, 1.0,
                6.0, 0.5, 2.2, 1.0,
            ],
        };
        // Two-span rational quadratic with non-unit weights.
        let w3 = 0.85_f64;
        let rat_two = NurbsCurve {
            p: 2,
            n: 5,
            u: vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
            pw: vec![
                10.0,
                0.0,
                1.0,
                1.0,
                10.0 * w1,
                10.0 * w1,
                1.5 * w1,
                w1,
                0.0,
                10.0,
                2.0,
                1.0,
                -8.0 * w3,
                10.0 * w3,
                2.5 * w3,
                w3,
                -10.0,
                0.0,
                3.0,
                1.0,
            ],
        };

        let check_single = |name: &str, cn: &NurbsCurve, spans: &[(&str, Ivl)]| {
            for &(span_name, s) in spans {
                for ld in [0usize, 1, 2, 3] {
                    let label = format!("{name}/{span_name}/ld={ld}");
                    let (got_plain, got_maybe_about) = curve_plain_and_about_single_span(cn, s, ld)
                        .unwrap_or_else(|| panic!("{label}: expected Some on single span"));
                    let want_plain = curve_derivs_over(cn, s, ld, None).unwrap();
                    eq_v3(&got_plain, &want_plain, &format!("{label}: plain"));

                    let want_mid = curve_derivs_over(cn, Ivl::from(s.mid()), 0, None).unwrap();
                    let want_c = [
                        want_mid[0].x.mid(),
                        want_mid[0].y.mid(),
                        want_mid[0].z.mid(),
                    ];
                    let (got_c, got_about) = got_maybe_about
                        .unwrap_or_else(|| panic!("{label}: expected finite midpoint"));
                    for axis in 0..3 {
                        assert_eq!(
                            got_c[axis].to_bits(),
                            want_c[axis].to_bits(),
                            "{label}: mid[{axis}]"
                        );
                    }
                    let want_about = curve_derivs_over_about(cn, s, ld, None, want_c).unwrap();
                    eq_v3(&got_about, &want_about, &format!("{label}: about"));
                }
            }
        };

        check_single(
            "poly_single",
            &poly_single,
            &[("whole", Ivl::new(0.0, 1.0)), ("sub", Ivl::new(0.18, 0.73))],
        );
        check_single(
            "rat_single",
            &rat_single,
            &[("whole", Ivl::new(0.0, 1.0)), ("sub", Ivl::new(0.18, 0.73))],
        );
        for (name, cn) in [("poly_two", &poly_two), ("rat_two", &rat_two)] {
            check_single(
                name,
                cn,
                &[
                    ("sub_first", Ivl::new(0.12, 0.37)),
                    ("whole_second", Ivl::new(0.5, 1.0)),
                    ("sub_second", Ivl::new(0.6, 0.85)),
                ],
            );
            // Multi-span returns None so the caller falls back to the general path.
            assert!(
                curve_plain_and_about_single_span(cn, Ivl::new(0.25, 0.75), 2).is_none(),
                "{name}: multi-span should return None"
            );
        }
    }
}

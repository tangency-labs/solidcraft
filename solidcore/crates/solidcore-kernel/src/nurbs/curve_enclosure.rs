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
    let mut k = p;
    while k + 1 < n && x >= knot(u, k as isize + 1) {
        k += 1;
    }
    while k > p && knot(u, k as isize) >= knot(u, k as isize + 1) {
        k -= 1;
    }
    k
}

/// Maximum curve/derivative degree handled on the stack without heap allocations.
const STACK_DEG: usize = 7;
/// Buffer stride for degrees up to [`STACK_DEG`].
const STACK_CAP: usize = STACK_DEG + 1;

/// Fixed-stride mutable slice view of a row-major matrix, matching [`Mat`]'s signed indexing.
struct MatMut<'a, T> {
    cols: usize,
    data: &'a mut [T],
}

impl<T: GnScalar> MatMut<'_, T> {
    #[inline]
    fn index(&self, i: isize, j: isize) -> Option<usize> {
        let i = usize::try_from(i).ok()?;
        let j = usize::try_from(j).ok()?;
        if j >= self.cols {
            return None;
        }
        Some(i * self.cols + j)
    }

    #[inline]
    fn at(&self, i: isize, j: isize) -> T {
        self.index(i, j)
            .and_then(|x| self.data.get(x))
            .copied()
            .unwrap_or_else(|| T::of(0.0))
    }

    #[inline]
    fn set(&mut self, i: isize, j: isize, v: T) {
        if let Some(x) = self.index(i, j).and_then(|x| self.data.get_mut(x)) {
            *x = v;
        }
    }
}

/// Core `ders_basis` kernel writing `(d + 1) x (p + 1)` row-major entries into `ders_out`
/// using caller-supplied scratch slices (stack arrays for `p <= STACK_DEG`, heap otherwise).
#[allow(clippy::too_many_arguments)]
fn ders_basis_core<T: GnScalar>(
    u: &[f64],
    k: usize,
    p: usize,
    x: T,
    d: usize,
    ndu_buf: &mut [T],
    left: &mut [T],
    right: &mut [T],
    a_buf: &mut [T],
    ders_out: &mut [T],
) {
    let (k, p) = (k as isize, p as isize);
    let pu = p as usize;
    let cols = pu + 1;
    let mut ndu = MatMut {
        cols,
        data: ndu_buf,
    };
    let at = |v: &[T], i: isize| {
        usize::try_from(i)
            .ok()
            .and_then(|i| v.get(i))
            .copied()
            .unwrap_or_else(|| T::of(0.0))
    };
    let put = |v: &mut [T], i: isize, val: T| {
        if let Some(y) = usize::try_from(i).ok().and_then(|i| v.get_mut(i)) {
            *y = val;
        }
    };
    ndu.set(0, 0, T::of(1.0));
    for j in 1..=p {
        put(left, j, x - T::of(knot(u, k + 1 - j)));
        put(right, j, T::of(knot(u, k + j)) - x);
        let mut saved = T::of(0.0);
        for r in 0..j {
            // the knots are exact: their difference is rounded in T (outward for an
            // interval), never as a double first (#2559)
            ndu.set(
                j,
                r,
                T::of(knot(u, k + r + 1)) - T::of(knot(u, k + 1 - j + r)),
            );
            let temp = ndu.at(r, j - 1) / ndu.at(j, r);
            ndu.set(r, j, saved + at(right, r + 1) * temp);
            saved = at(left, j - r) * temp;
        }
        ndu.set(j, j, saved);
    }
    let mut ders = MatMut {
        cols,
        data: ders_out,
    };
    for j in 0..=p {
        ders.set(0, j, ndu.at(j, p));
    }
    let mut a = MatMut { cols, data: a_buf };
    let du = if (d as isize) < p { d as isize } else { p };
    for r in 0..=p {
        let (mut s1, mut s2) = (0_isize, 1_isize);
        a.set(0, 0, T::of(1.0));
        for kk in 1..=du {
            let mut dd = T::of(0.0);
            let rk = r - kk;
            let pk = p - kk;
            if r >= kk {
                a.set(s2, 0, a.at(s1, 0) / ndu.at(pk + 1, rk));
                dd = a.at(s2, 0) * ndu.at(rk, pk);
            }
            let j1 = if rk >= -1 { 1 } else { -rk };
            let j2 = if r - 1 <= pk { kk - 1 } else { p - r };
            for j in j1..=j2 {
                a.set(
                    s2,
                    j,
                    (a.at(s1, j) - a.at(s1, j - 1)) / ndu.at(pk + 1, rk + j),
                );
                dd = dd + a.at(s2, j) * ndu.at(rk + j, pk);
            }
            if r <= pk {
                a.set(s2, kk, (T::of(0.0) - a.at(s1, kk - 1)) / ndu.at(pk + 1, r));
                dd = dd + a.at(s2, kk) * ndu.at(r, pk);
            }
            ders.set(kk, r, dd);
            core::mem::swap(&mut s1, &mut s2);
        }
    }
    let mut f = p as f64;
    for kk in 1..=du {
        for j in 0..=p {
            ders.set(kk, j, ders.at(kk, j) * T::of(f));
        }
        f *= (p - kk) as f64;
    }
}

/// Evaluates `ders_basis` into caller-owned row-major slice `ders_out` (length `(d + 1) * (p + 1)`),
/// keeping all scratch storage on the stack for `p <= STACK_DEG`.
pub(crate) fn ders_basis_into_slice<T: GnScalar>(
    u: &[f64],
    k: usize,
    p: usize,
    x: T,
    d: usize,
    ders_out: &mut [T],
) {
    let cols = p + 1;
    let zero = T::of(0.0);
    ders_out.fill(zero);
    if p <= STACK_DEG {
        let mut ndu = [zero; STACK_CAP * STACK_CAP];
        let mut left = [zero; STACK_CAP];
        let mut right = [zero; STACK_CAP];
        let mut a = [zero; 2 * STACK_CAP];
        if let (Some(ndu_s), Some(left_s), Some(right_s), Some(a_s)) = (
            ndu.get_mut(..cols * cols),
            left.get_mut(..cols),
            right.get_mut(..cols),
            a.get_mut(..2 * cols),
        ) {
            ders_basis_core(u, k, p, x, d, ndu_s, left_s, right_s, a_s, ders_out);
            return;
        }
    }
    let mut ndu = vec![zero; cols * cols];
    let mut left = vec![zero; cols];
    let mut right = vec![zero; cols];
    let mut a = vec![zero; 2 * cols];
    ders_basis_core(
        u, k, p, x, d, &mut ndu, &mut left, &mut right, &mut a, ders_out,
    );
}

/// Interval specialization of [`ders_basis_into_slice`] that precomputes the outward-rounded
/// reciprocal of each knot-span denominator `ndu(j, r)` once and multiplies in the derivative
/// loop, producing bit-identical `Ivl` results to `Ivl::div` with far fewer divisions and
/// widenings per span.
pub(crate) fn ders_basis_ivl_into_slice(
    u: &[f64],
    k: usize,
    p: usize,
    x: Ivl,
    d: usize,
    ders_out: &mut [Ivl],
) {
    let cols = p + 1;
    ders_out.fill(IZ);
    if p <= STACK_DEG {
        let mut ndu = [IZ; STACK_CAP * STACK_CAP];
        let mut inv_ndu = [None; STACK_CAP * STACK_CAP];
        let mut left = [IZ; STACK_CAP];
        let mut right = [IZ; STACK_CAP];
        let mut a = [IZ; 2 * STACK_CAP];
        if let (Some(ndu_s), Some(inv_s), Some(left_s), Some(right_s), Some(a_s)) = (
            ndu.get_mut(..cols * cols),
            inv_ndu.get_mut(..cols * cols),
            left.get_mut(..cols),
            right.get_mut(..cols),
            a.get_mut(..2 * cols),
        ) {
            ders_basis_ivl_core(u, k, p, x, d, ndu_s, inv_s, left_s, right_s, a_s, ders_out);
            return;
        }
    }
    let mut ndu = vec![IZ; cols * cols];
    let mut inv_ndu = vec![None; cols * cols];
    let mut left = vec![IZ; cols];
    let mut right = vec![IZ; cols];
    let mut a = vec![IZ; 2 * cols];
    ders_basis_ivl_core(
        u,
        k,
        p,
        x,
        d,
        &mut ndu,
        &mut inv_ndu,
        &mut left,
        &mut right,
        &mut a,
        ders_out,
    );
}

#[inline]
fn ivl_reciprocal(d: Ivl) -> Option<Ivl> {
    (d.lo > 0.0 || d.hi < 0.0).then(|| Ivl::checked(1.0 / d.hi, 1.0 / d.lo))
}

#[inline]
fn ivl_mul_recip(num: Ivl, inv: Option<Ivl>) -> Ivl {
    match inv {
        Some(r) => num * r,
        None => Ivl::whole(),
    }
}

#[allow(clippy::too_many_arguments)]
fn ders_basis_ivl_core(
    u: &[f64],
    k: usize,
    p: usize,
    x: Ivl,
    d: usize,
    ndu_buf: &mut [Ivl],
    inv_buf: &mut [Option<Ivl>],
    left: &mut [Ivl],
    right: &mut [Ivl],
    a_buf: &mut [Ivl],
    ders_out: &mut [Ivl],
) {
    let (k, p) = (k as isize, p as isize);
    let pu = p as usize;
    let cols = pu + 1;
    let mut ndu = MatMut {
        cols,
        data: ndu_buf,
    };
    let at = |v: &[Ivl], i: isize| {
        usize::try_from(i)
            .ok()
            .and_then(|i| v.get(i))
            .copied()
            .unwrap_or(IZ)
    };
    let put = |v: &mut [Ivl], i: isize, val: Ivl| {
        if let Some(y) = usize::try_from(i).ok().and_then(|i| v.get_mut(i)) {
            *y = val;
        }
    };
    let set_inv = |v: &mut [Option<Ivl>], i: isize, j: isize, val: Option<Ivl>| {
        if let (Ok(iu), Ok(ju)) = (usize::try_from(i), usize::try_from(j)) {
            if ju < cols {
                if let Some(slot) = v.get_mut(iu * cols + ju) {
                    *slot = val;
                }
            }
        }
    };
    let get_inv = |v: &[Option<Ivl>], i: isize, j: isize| -> Option<Ivl> {
        let iu = usize::try_from(i).ok()?;
        let ju = usize::try_from(j).ok()?;
        if ju >= cols {
            return None;
        }
        v.get(iu * cols + ju).copied().flatten()
    };

    ndu.set(0, 0, Ivl::from(1.0));
    for j in 1..=p {
        put(left, j, x - Ivl::from(knot(u, k + 1 - j)));
        put(right, j, Ivl::from(knot(u, k + j)) - x);
        let mut saved = IZ;
        for r in 0..j {
            let denom = Ivl::from(knot(u, k + r + 1)) - Ivl::from(knot(u, k + 1 - j + r));
            ndu.set(j, r, denom);
            let inv = ivl_reciprocal(denom);
            set_inv(inv_buf, j, r, inv);
            let temp = ivl_mul_recip(ndu.at(r, j - 1), inv);
            ndu.set(r, j, saved + at(right, r + 1) * temp);
            saved = at(left, j - r) * temp;
        }
        ndu.set(j, j, saved);
    }
    let mut ders = MatMut {
        cols,
        data: ders_out,
    };
    for j in 0..=p {
        ders.set(0, j, ndu.at(j, p));
    }
    let mut a = MatMut { cols, data: a_buf };
    let du = if (d as isize) < p { d as isize } else { p };
    for r in 0..=p {
        let (mut s1, mut s2) = (0_isize, 1_isize);
        a.set(0, 0, Ivl::from(1.0));
        for kk in 1..=du {
            let mut dd = IZ;
            let rk = r - kk;
            let pk = p - kk;
            if r >= kk {
                a.set(
                    s2,
                    0,
                    ivl_mul_recip(a.at(s1, 0), get_inv(inv_buf, pk + 1, rk)),
                );
                dd = a.at(s2, 0) * ndu.at(rk, pk);
            }
            let j1 = if rk >= -1 { 1 } else { -rk };
            let j2 = if r - 1 <= pk { kk - 1 } else { p - r };
            for j in j1..=j2 {
                a.set(
                    s2,
                    j,
                    ivl_mul_recip(
                        a.at(s1, j) - a.at(s1, j - 1),
                        get_inv(inv_buf, pk + 1, rk + j),
                    ),
                );
                dd = dd + a.at(s2, j) * ndu.at(rk + j, pk);
            }
            if r <= pk {
                a.set(
                    s2,
                    kk,
                    ivl_mul_recip(IZ - a.at(s1, kk - 1), get_inv(inv_buf, pk + 1, r)),
                );
                dd = dd + a.at(s2, kk) * ndu.at(r, pk);
            }
            ders.set(kk, r, dd);
            core::mem::swap(&mut s1, &mut s2);
        }
    }
    let mut f = p as f64;
    for kk in 1..=du {
        let fk = Ivl::from(f);
        for j in 0..=p {
            ders.set(kk, j, ders.at(kk, j) * fk);
        }
        f *= (p - kk) as f64;
    }
}

/// Flat matrix version of the station's `ders_basis`, returning `ders.at(r, j)` for
/// `0 <= r <= d`, `0 <= j <= p` without allocating a `Vec<Vec<T>>`.
#[must_use]
pub fn ders_basis_flat<T: GnScalar>(u: &[f64], k: usize, p: usize, x: T, d: usize) -> Mat<T> {
    let mut ders = Mat::zeros(d + 1, p + 1);
    ders_basis_into_slice(u, k, p, x, d, &mut ders.data);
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

/// [`curve_derivs_over`], the quotient taken about the point `shift` names.
fn derivs_over(
    cn: &NurbsCurve,
    s: Ivl,
    ld: usize,
    piece: Option<usize>,
    shift: CurveShift,
) -> Result<Vec<V3<Ivl>>> {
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
        .and_then(|p_len| Some((p_len, p_len.checked_mul(p_len)?, ld.checked_add(1)?)));
    let Some((p_len, nb_len, ld_len)) = sizes else {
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
    let mut rd = vec![VZ; ld_len];

    // Stack-allocated scratch for the common degree/derivative range (`p <= 7, ld <= 7`);
    // higher degrees allocate once outside the span loop and reuse across spans.
    let mut nb_stack = [IZ; STACK_CAP * STACK_CAP];
    let mut am_stack = [VZ; STACK_CAP];
    let mut wm_stack = [IZ; STACK_CAP];
    let mut av_stack = [VZ; STACK_CAP];
    let mut wv_stack = [IZ; STACK_CAP];
    let mut cv_stack = [VZ; STACK_CAP];
    let mut nb_heap = Vec::new();
    let mut am_heap = Vec::new();
    let mut wm_heap = Vec::new();
    let mut av_heap = Vec::new();
    let mut wv_heap = Vec::new();
    let mut cv_heap = Vec::new();
    let (nb_buf, am, wm): (&mut [Ivl], &mut [V3<Ivl>], &mut [Ivl]) =
        if let (Some(nb), Some(a_s), Some(w_s)) = (
            nb_stack.get_mut(..nb_len),
            am_stack.get_mut(..p_len),
            wm_stack.get_mut(..p_len),
        ) {
            (nb, a_s, w_s)
        } else {
            nb_heap.resize(nb_len, IZ);
            am_heap.resize(p_len, VZ);
            wm_heap.resize(p_len, IZ);
            (&mut nb_heap, &mut am_heap, &mut wm_heap)
        };
    let (av, wv, cv): (&mut [V3<Ivl>], &mut [Ivl], &mut [V3<Ivl>]) =
        if let (Some(a_s), Some(w_s), Some(c_s)) = (
            av_stack.get_mut(..ld_len),
            wv_stack.get_mut(..ld_len),
            cv_stack.get_mut(..ld_len),
        ) {
            (a_s, w_s, c_s)
        } else {
            av_heap.resize(ld_len, VZ);
            wv_heap.resize(ld_len, IZ);
            cv_heap.resize(ld_len, VZ);
            (&mut av_heap, &mut wv_heap, &mut cv_heap)
        };

    for k in k0..=k1 {
        let Some((a, b)) = covered(k) else {
            continue;
        };
        // the homogeneous curve is a polynomial of degree p on the span: its derivatives
        // over [a, b] are its Taylor polynomials at the middle m, from exact point
        // derivatives (rounding only)
        let m = 0.5 * (a + b);
        ders_basis_ivl_into_slice(&cn.u, k, p, Ivl::from(m), p, nb_buf);
        for d in 0..=p {
            let (mut x, mut y, mut z, mut w) = (IZ, IZ, IZ, IZ);
            let row_off = d * p_len;
            for j in 0..=p {
                // k >= p (sm_Span)
                let li = 4 * (k + j - p);
                let nj = nb_buf.get(row_off + j).copied().unwrap_or(IZ);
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
            for (ad, &w) in am.iter_mut().zip(wm.iter()) {
                // (A − o w): the homogeneous form of C − o
                ad.x = ad.x - Ivl::from(ox) * w;
                ad.y = ad.y - Ivl::from(oy) * w;
                ad.z = ad.z - Ivl::from(oz) * w;
            }
        }
        let dt = Ivl::new(a, b) - Ivl::from(m);
        // Precompute `dt^s * (1 / s!)` once per span for `s = 0..=p` instead of recomputing
        // the power and interval division for every `(d, j)` pair with `s = j - d`.
        let mut c_step_stack = [IZ; STACK_CAP];
        let mut c_step_heap = Vec::new();
        let c_step: &mut [Ivl] = if let Some(s) = c_step_stack.get_mut(..p_len) {
            s
        } else {
            c_step_heap.resize(p_len, IZ);
            &mut c_step_heap
        };
        let mut pwr = Ivl::from(1.0);
        let mut fact = 1.0_f64;
        for (s, slot) in c_step.iter_mut().enumerate() {
            if s > 0 {
                pwr = pwr * dt;
                fact *= s as f64;
            }
            *slot = pwr * (Ivl::from(1.0) / Ivl::from(fact));
        }
        for d in 0..=ld {
            let (mut x, mut y, mut z, mut w) = (IZ, IZ, IZ, IZ);
            for j in d..=p {
                let c = c_step.get(j - d).copied().unwrap_or(IZ);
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
        let inv_w0 = ivl_reciprocal(w0);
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
                    x: ivl_mul_recip(v.x, inv_w0),
                    y: ivl_mul_recip(v.y, inv_w0),
                    z: ivl_mul_recip(v.z, inv_w0),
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
        for (r, c) in rd.iter_mut().zip(cv.iter()) {
            if first {
                *r = *c;
            } else {
                *r = v_hull(*r, *c);
            }
        }
        first = false;
    }
    if first {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionDegenerate(SectionDegeneracy::NoSpanCoversInterval),
        ));
    }
    Ok(rd)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference_ders_basis<T: GnScalar>(u: &[f64], k: usize, p: usize, x: T, d: usize) -> Mat<T> {
        let cols = p + 1;
        let mut ndu = vec![T::of(0.0); cols * cols];
        let mut left = vec![T::of(0.0); cols];
        let mut right = vec![T::of(0.0); cols];
        let mut a = vec![T::of(0.0); 2 * cols];
        let mut out = Mat::zeros(d + 1, cols);
        ders_basis_core(
            u,
            k,
            p,
            x,
            d,
            &mut ndu,
            &mut left,
            &mut right,
            &mut a,
            &mut out.data,
        );
        out
    }

    #[test]
    fn stack_ders_basis_matches_heap_bit_for_bit() {
        for p in [1_usize, 2, 3, 5, 7, 8] {
            let n = p + 3;
            let mut u = vec![0.0; p + 1];
            for i in 1..(n - p) {
                u.push(i as f64 / (n - p) as f64);
            }
            u.extend(std::iter::repeat_n(1.0, p + 1));
            for &t in &[0.125, 0.4, 0.73, 0.99] {
                let sp = span(&u, p, n, t);
                let got = ders_basis_flat(&u, sp, p, Ivl::from(t), p);
                let expected = reference_ders_basis(&u, sp, p, Ivl::from(t), p);
                assert_eq!(got.data.len(), expected.data.len());
                for (a, b) in got.data.iter().zip(&expected.data) {
                    assert_eq!(a.lo.to_bits(), b.lo.to_bits(), "p={p} t={t}");
                    assert_eq!(a.hi.to_bits(), b.hi.to_bits(), "p={p} t={t}");
                }
                let mut got_ivl = vec![IZ; (p + 1) * (p + 1)];
                ders_basis_ivl_into_slice(&u, sp, p, Ivl::from(t), p, &mut got_ivl);
                for (a, b) in got_ivl.iter().zip(&expected.data) {
                    assert_eq!(a.lo.to_bits(), b.lo.to_bits(), "ivl p={p} t={t}");
                    assert_eq!(a.hi.to_bits(), b.hi.to_bits(), "ivl p={p} t={t}");
                }
            }
        }
    }

    #[test]
    fn stack_and_heap_derivs_over_cover_exact_points() {
        for p in [1_usize, 3, 7, 8] {
            let n = p + 2;
            let mut u = vec![0.0; p + 1];
            u.push(0.5);
            u.extend(std::iter::repeat_n(1.0, p + 1));
            let mut pw = Vec::with_capacity(4 * n);
            for i in 0..n {
                let t = i as f64 / (n - 1) as f64;
                let w = 1.0 + 0.1 * (i % 3) as f64;
                pw.extend_from_slice(&[t * w, (t * t) * w, (0.25 * t) * w, w]);
            }
            let cn = NurbsCurve { p, n, u, pw };
            let d_mid = curve_derivs_over(&cn, Ivl::new(0.2, 0.7), 2, None).unwrap();
            let d_about =
                curve_derivs_over_about(&cn, Ivl::new(0.2, 0.7), 2, None, [0.4, 0.2, 0.1]).unwrap();
            assert_eq!(d_mid.len(), 3);
            assert_eq!(d_about.len(), 3);
            for v in &d_mid {
                assert!(v.x.lo <= v.x.hi && v.y.lo <= v.y.hi && v.z.lo <= v.z.hi);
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
}

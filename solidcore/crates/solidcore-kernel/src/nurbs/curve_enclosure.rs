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

/// Flat matrix version of the station's `ders_basis`, returning `ders.at(r, j)` for
/// `0 <= r <= d`, `0 <= j <= p` without allocating a `Vec<Vec<T>>`.
#[must_use]
pub fn ders_basis_flat<T: GnScalar>(u: &[f64], k: usize, p: usize, x: T, d: usize) -> Mat<T> {
    let (k, p) = (k as isize, p as isize);
    let pu = p as usize;
    let mut ndu = Mat::zeros(pu + 1, pu + 1);
    let mut left = vec![T::of(0.0); pu + 1];
    let mut right = vec![T::of(0.0); pu + 1];
    let at = |v: &[T], i: isize| {
        usize::try_from(i)
            .ok()
            .and_then(|i| v.get(i))
            .copied()
            .unwrap_or_else(|| T::of(0.0))
    };
    let put = |v: &mut [T], i: isize, x: T| {
        if let Some(y) = usize::try_from(i).ok().and_then(|i| v.get_mut(i)) {
            *y = x;
        }
    };
    ndu.set(0, 0, T::of(1.0));
    for j in 1..=p {
        put(&mut left, j, x - T::of(knot(u, k + 1 - j)));
        put(&mut right, j, T::of(knot(u, k + j)) - x);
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
            ndu.set(r, j, saved + at(&right, r + 1) * temp);
            saved = at(&left, j - r) * temp;
        }
        ndu.set(j, j, saved);
    }
    let mut ders = Mat::zeros(d + 1, pu + 1);
    for j in 0..=p {
        ders.set(0, j, ndu.at(j, p));
    }
    let mut a = Mat::zeros(2, pu + 1);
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
    let mut first = true;
    let mut rd = vec![VZ; ld + 1];
    for k in k0..=k1 {
        let ki = k as isize;
        let has_span = knot(&cn.u, ki) < knot(&cn.u, ki + 1);
        if !has_span {
            continue; // a knot repeated: no span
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
            continue;
        }
        // the homogeneous curve is a polynomial of degree p on the span: its derivatives
        // over [a, b] are its Taylor polynomials at the middle m, from exact point
        // derivatives (rounding only)
        let m = 0.5 * (a + b);
        let nb = ders_basis_flat(&cn.u, k, p, Ivl::from(m), p);
        let mut am = vec![VZ; p + 1];
        let mut wm = vec![IZ; p + 1];
        for d in 0..=p {
            let (mut x, mut y, mut z, mut w) = (IZ, IZ, IZ, IZ);
            for j in 0..=p {
                // k >= p (sm_Span)
                let li = 4 * (k + j - p);
                let nj = nb.at(d as isize, j as isize);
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
                let a0 = at1(&am, 0, VZ);
                let w0 = at1(&wm, 0, IZ).mid();
                let o = [a0.x.mid() / w0, a0.y.mid() / w0, a0.z.mid() / w0];
                let finite = o.iter().all(|x| x.is_finite());
                (finite.then_some(o), finite)
            }
        };
        if let Some([ox, oy, oz]) = about {
            for (ad, &w) in am.iter_mut().zip(&wm) {
                // (A − o w): the homogeneous form of C − o
                ad.x = ad.x - Ivl::from(ox) * w;
                ad.y = ad.y - Ivl::from(oy) * w;
                ad.z = ad.z - Ivl::from(oz) * w;
            }
        }
        let dt = Ivl::new(a, b) - Ivl::from(m);
        let mut av = vec![VZ; ld + 1];
        let mut wv = vec![IZ; ld + 1];
        for d in 0..=ld {
            let (mut x, mut y, mut z, mut w, mut pwr) = (IZ, IZ, IZ, IZ, Ivl::from(1.0));
            let mut f = 1.0_f64;
            for j in d..=p {
                if j > d {
                    pwr = pwr * dt;
                    f *= (j - d) as f64;
                }
                let c = pwr * (Ivl::from(1.0) / Ivl::from(f));
                let aj = at1(&am, j, VZ);
                x = x + aj.x * c;
                y = y + aj.y * c;
                z = z + aj.z * c;
                w = w + at1(&wm, j, IZ) * c;
            }
            if let (Some(ad), Some(wd)) = (av.get_mut(d), wv.get_mut(d)) {
                *ad = V3 { x, y, z };
                *wd = w;
            }
        }
        let w0 = at1(&wv, 0, IZ);
        let mut cv = vec![VZ; ld + 1];
        for d in 0..=ld {
            let mut v = at1(&av, d, VZ);
            let mut c = 1.0_f64;
            for i in 1..=d {
                c = c * (d - i + 1) as f64 / i as f64;
                let wi = at1(&wv, i, IZ);
                let cdi = at1(&cv, d - i, VZ);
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
        for (r, c) in rd.iter_mut().zip(&cv) {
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

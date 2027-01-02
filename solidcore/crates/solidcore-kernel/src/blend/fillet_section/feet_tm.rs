//! The feet over a piece of a G^n section, enclosed by Taylor models in s (not upstream,
//! #14405): the certificate's [`super::certificate::gn_enclose_over`] with every quantity a
//! [`TmN`] in `t = (s - m) / delta` over the piece `[m - delta, m + delta]` instead of one
//! interval over it.
//!
//! The interval enclosure takes the feet's box over the whole piece, the faces' partials
//! over that box and the leader's derivatives over the piece as independent ranges, and so
//! each Taylor coefficient of the feet over the piece. Those ranges move together along s;
//! the residual of each order sums terms that cancel, and its enclosure is orders of
//! magnitude over the coefficient's true range (on a rational face, `1e3` to `1e8` times at
//! a piece of a few thousandths, which the Hermite remainder then carries). Here the feet
//! are a polynomial in t plus a remainder box (a tube about the polynomial), and the faces'
//! partials and the leader at them are Taylor models of t too: the common motion cancels,
//! and only the tube's radius, the models' truncation and rounding are left over.
//!
//! - **The tube (Krawczyk's operator for each t).** `p0(t)`, the feet's Taylor polynomial at
//!   the middle (from its point enclosure, any polynomial would do), and `Y`, the inverse
//!   of the system's Jacobian there. For a box `R` about 0, where `-Y G(p0(t), t)` and
//!   `I - Y J(p0(t) + R, t)` lie in `D` and `C` for every t (their models' ranges), and
//!   `D + C R` lies in R's interior, the operator `K_t = p0(t) - Y G(p0(t), t) +
//!   (I - Y J(X_t, t)) (X_t - p0(t))` maps `X_t = p0(t) + R` into its interior for every t:
//!   by Krawczyk's theorem (Rump's form) G has exactly one root in `X_t`, and it lies in
//!   `p0(t) + (D + C R)`. The contraction `q = |C|` is required below 1, as the interval
//!   enclosure requires it: its row sums, or where those are not below 1, the row sums in
//!   the unknowns' own scales ([`crate::geom::krawczyk::contraction_in`]; any norm proves
//!   the theorem), and the coefficients' `|x - P|` below is bounded in that norm. The tube
//!   at the middle (t = 0) must hold the middle's point enclosure: its root there is then
//!   the middle's, and the one root of every `X_t` (none on its boundary) is the feet's
//!   branch continued from the middle.
//! - **The coefficients, order by order.** Each order's coefficients solve `J x = -R_i`,
//!   `R_i` the residual of the lower orders (exact algebra of the series, enclosed by the
//!   models for every t): `x = b + C x`, `b = -Y R_i`. `P`, a polynomial close to the root
//!   (`b + C P` iterated on the models' middles), leaves the defect `D = b + C P - P`; for
//!   every t, `|x - P| <= |D| / (1 - q)` (rows' maximum), so `x` lies in
//!   `P + D + C [-e, e]`, `e` that bound per unknown ([`crate::geom::krawczyk::radii_in`]).
//! - **Rounding.** Every model's coefficients and remainder are outward-rounded intervals
//!   ([`TmN`]); the faces' partials are their polynomial pieces' Taylor polynomials at the
//!   tube's middle (exact point derivatives) about a local origin (the middle's point:
//!   `S - c = (A - c w) / w`, so the quotient's rounding is the local size's, not the
//!   coordinates'), the leader's likewise.
//!
//! The faces' and the leader's polynomial pieces are those [`super::certificate::gn_enclose`]
//! takes (the middle's, continued: the stations hold their knots). A face that is a blend by
//! its definition takes its partials' Taylor expansion at the feet's middle
//! ([`super::definition_box::definition_partials_tm`]); where that is refused the caller
//! keeps the interval enclosure.
//!
//! | Rust                       | Interval form (`certificate.rs`) |
//! |----------------------------|-----------------------------------|
//! | [`gn_enclose_tm`]          | [`super::certificate::gn_enclose_over`] |
//! | [`nurbs_partials_tm`]      | [`super::certificate::nurbs_partials_over_piece`] |
//! | [`curve_derivs_tm`]        | [`super::certificate::curve_derivs_over`] |
//! | [`leader_series_tm`]       | [`super::certificate::leader_series_over`] |
//! | [`law_series_tm`]          | [`super::certificate::law_series_over`] |
//!
//! Deviations: not the fork's (no counterpart); every loop has a fixed count (8 tube steps,
//! 4 polynomial steps per order), no recursion. `I - Y J`, `-Y G` and the sums `D + C R`,
//! `b + C P` are the crate's one Krawczyk operator's pieces ([`crate::geom::krawczyk`]'s
//! `contraction`, `start_minus_y` and `plus_c_times`, over [`Ft`]), in the order this
//! module's own copies had (tangency-labs/solidcraft#15140).

use super::certificate::{inverse4, Enclosure, GnLaw, NurbsCurve, OneRoot, SpanAt};
use super::definition_box::{definition_partials_tm, GnDefFace};
use super::form::binom;
use super::interval::{cmax, round_down, round_up, Ivl};
use super::series::{Ser, Trunc, VSer, MAX_S, V3};
use super::shared_profile::StationRule;
use super::station::{
    ders_basis_flat, gn_jacobian_ref, gn_linearize_ref, gn_top_jets, knot, span, GnIncremental,
    GnSystem, Nurbs, Partials,
};
use super::taylor_model::TmN;
use crate::error::blend::{BlendFailure, SectionDegeneracy, SectionProof};
use crate::error::{Result, SolidError};
use crate::geom::krawczyk::{contraction_in, plus_c_times, radii_in, start_minus_y};
use crate::kernel::Kernel;

const OP: &str = "blend::fillet_section::feet_tm";

/// The number of coefficients of the feet's Taylor models (degree one less): enough that a
/// piece's truncation, `(delta / rho)^N` of the feet's size for a radius of convergence
/// rho, is far below the bounds the certificate takes from them, and few enough that the
/// series' many products stay cheap. Measured on `issue_2406` r1 (#14405, goldens profile):
/// 3, 4 and 6 coefficients took 3.47, 3.44 and 4.24 s.
pub const FEET_TM_N: usize = 4;

/// A Taylor model of the feet's enclosure.
pub type Ft = TmN<FEET_TM_N>;

const IZ: Ivl = Ivl::new(0.0, 0.0);

/// `SM_GN_TRY`: a failed evaluation proves nothing (`Ok(None)`); a cancel ends the
/// operation.
macro_rules! tm_try {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => return Err(e),
            Err(_) => return Ok(None),
        }
    };
}

fn zero_v() -> V3<Ft> {
    V3 {
        x: Ft::constant(IZ),
        y: Ft::constant(IZ),
        z: Ft::constant(IZ),
    }
}

/// The homogeneous control point `(x w, y w, z w, w)` at `li`, NaN past the net.
fn pw4(pw: &[f64], li: usize) -> [Ivl; 4] {
    let at = |i: usize| Ivl::from(pw.get(i).copied().unwrap_or(f64::NAN));
    [at(li), at(li + 1), at(li + 2), at(li + 3)]
}

/// The local origin of a homogeneous point `h`: its Euclidean point's middle, or 0 where
/// that is not finite.
fn origin(h: &[Ivl; 4]) -> [f64; 3] {
    let [x, y, z, w] = *h;
    let wm = w.mid();
    let c = [x.mid() / wm, y.mid() / wm, z.mid() / wm];
    if c.iter().all(|v| v.is_finite()) {
        c
    } else {
        [0.0; 3]
    }
}

/// A NURBS face's partials `P[a][b]`, `a + b <= lk`, at the feet `(u(t), v(t))` given as
/// Taylor models: the face's polynomial piece `(ku, kv)`, continued (as
/// [`super::certificate::nurbs_partials_over_piece`] takes it), enclosed for every t. The
/// homogeneous piece is its Taylor polynomial at `(um, vm)`, the middles of the models'
/// constant terms, from exact point derivatives there; `(u - um, v - vm)` are models, so
/// is every monomial; the quotient (the NURBS book's A4.4) is taken about the local origin
/// `c`, the point at `(um, vm)`: `S - c = (A - c w) / w`.
///
/// # Errors
///
/// `SM_ERR` where the weight is not proved positive over the models' ranges.
#[allow(clippy::too_many_arguments)]
pub fn nurbs_partials_tm(
    cn: &Nurbs,
    ku: usize,
    kv: usize,
    u: Ft,
    v: Ft,
    lk: usize,
) -> Result<Partials<Ft>> {
    let um = u.c.first().map_or(f64::NAN, |c| c.mid());
    let vm = v.c.first().map_or(f64::NAN, |c| c.mid());
    if !(um.is_finite() && vm.is_finite()) {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionNotProved(SectionProof::BoundFinite),
        ));
    }
    let nu = ders_basis_flat(&cn.u, ku, cn.p, Ivl::from(um), cn.p);
    let nv = ders_basis_flat(&cn.v, kv, cn.q, Ivl::from(vm), cn.q);
    let (la, lb) = (cn.p, cn.q);
    let hm_cols = lb + 1;
    // homogeneous point derivatives at the middle, Hm[a][b] (x, y, z, w)
    let mut hm = vec![[IZ; 4]; (la + 1) * hm_cols];
    for a in 0..=la {
        for b in 0..=lb {
            let mut h = [IZ; 4];
            for i in 0..=cn.p {
                for j in 0..=cn.q {
                    // ku >= p and kv >= q (sm_Span)
                    let li = 4 * ((ku + i - cn.p) * cn.nv + (kv + j - cn.q));
                    let c = nu.at(a as isize, i as isize) * nv.at(b as isize, j as isize);
                    for (he, x) in h.iter_mut().zip(pw4(&cn.pw, li)) {
                        *he = *he + c * x;
                    }
                }
            }
            if let Some(hab) = hm.get_mut(a * hm_cols + b) {
                *hab = h;
            }
        }
    }
    // about the local origin c: A - c w and its partials (the weight's unchanged)
    let c0 = origin(hm.first().unwrap_or(&[IZ; 4]));
    for hab in &mut hm {
        let [_, _, _, w] = *hab;
        for (he, &cq) in hab.iter_mut().zip(&c0) {
            *he = *he - Ivl::from(cq) * w;
        }
    }
    // (u - um)^i / i! and (v - vm)^j / j!, then their products
    let du = u.add_ivl(Ivl::from(-um));
    let dv = v.add_ivl(Ivl::from(-vm));
    let mut pu = vec![Ft::constant(Ivl::from(1.0)); la + 1];
    let mut pv = vec![Ft::constant(Ivl::from(1.0)); lb + 1];
    for i in 1..=la {
        let prev = pu.get(i - 1).copied().unwrap_or_else(Ft::whole);
        if let Some(x) = pu.get_mut(i) {
            *x = (prev * du).scale(Ivl::from(1.0) / Ivl::from(i as f64));
        }
    }
    for j in 1..=lb {
        let prev = pv.get(j - 1).copied().unwrap_or_else(Ft::whole);
        if let Some(x) = pv.get_mut(j) {
            *x = (prev * dv).scale(Ivl::from(1.0) / Ivl::from(j as f64));
        }
    }
    let mut mono = vec![Ft::constant(IZ); (la + 1) * hm_cols];
    for (i, &a) in pu.iter().enumerate() {
        for (j, &b) in pv.iter().enumerate() {
            if let Some(slot) = mono.get_mut(i * hm_cols + j) {
                *slot = a * b;
            }
        }
    }
    let mono_at = |i: usize, j: usize| {
        mono.get(i * hm_cols + j)
            .copied()
            .unwrap_or_else(|| Ft::constant(IZ))
    };
    // the homogeneous partials A_ab, w_ab at the feet, a + b <= lk (0 past the degrees)
    let k_cols = lk + 1;
    let mut av = vec![[Ft::constant(IZ); 4]; k_cols * k_cols];
    for a in 0..=lk {
        for b in 0..=(lk - a) {
            let mut h = [Ft::constant(IZ); 4];
            for i in a..=la {
                for j in b..=lb {
                    let m = mono_at(i - a, j - b);
                    let hij = hm.get(i * hm_cols + j).copied().unwrap_or([IZ; 4]);
                    for (he, &x) in h.iter_mut().zip(&hij) {
                        if !(x.lo == 0.0 && x.hi == 0.0) {
                            *he = *he + m.scale(x);
                        }
                    }
                }
            }
            if let Some(x) = av.get_mut(a * k_cols + b) {
                *x = h;
            }
        }
    }
    let hat = |a: usize, b: usize, e: usize| {
        av.get(a * k_cols + b)
            .and_then(|h| h.get(e))
            .copied()
            .unwrap_or_else(|| Ft::constant(IZ))
    };
    let w00 = hat(0, 0, 3);
    if !w00.range().is_positive() {
        // "SmGnSectionFSG: a face's weights are not positive over a box"
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionNotProved(SectionProof::FaceWeightPositive),
        ));
    }
    let inv_w = w00.recip();
    let mut out = Partials::<Ft>::with_order(lk);
    for a in 0..=lk {
        for b in 0..=(lk - a) {
            let mut v3 = [hat(a, b, 0), hat(a, b, 1), hat(a, b, 2)];
            for i in 0..=a.min(la) {
                for j in 0..=b.min(lb) {
                    if i == 0 && j == 0 {
                        continue;
                    }
                    let wij = hat(i, j, 3);
                    if wij.is_exact_zero() {
                        continue;
                    }
                    let c = wij.scale(Ivl::from(binom(a, i) * binom(b, j)));
                    let pij = out.at(a - i, b - j);
                    for (vq, pq) in v3.iter_mut().zip([pij.x, pij.y, pij.z]) {
                        if !pq.is_exact_zero() {
                            *vq = *vq - c * pq;
                        }
                    }
                }
            }
            let [x, y, z] = v3.map(|q| q * inv_w);
            out.set(a, b, V3 { x, y, z });
        }
    }
    let p0 = out.at(0, 0);
    out.set(
        0,
        0,
        V3 {
            x: p0.x.add_ivl(Ivl::from(c0[0])),
            y: p0.y.add_ivl(Ivl::from(c0[1])),
            z: p0.z.add_ivl(Ivl::from(c0[2])),
        },
    );
    Ok(out)
}

/// A NURBS curve's derivatives `D[0..=ld]` at `s = m + delta t`, `t` in `[-1, 1]`, as
/// Taylor models: its polynomial piece `piece` (continued), the homogeneous curve's Taylor
/// polynomial in t at m from exact point derivatives (a polynomial of degree p: rounding
/// only), the quotient about the local origin `c`, the point at m.
///
/// # Errors
///
/// `SM_ERR` where the weight is not proved positive.
pub fn curve_derivs_tm(
    cn: &NurbsCurve,
    m: f64,
    delta: f64,
    ld: usize,
    piece: usize,
) -> Result<Vec<V3<Ft>>> {
    let p = cn.p;
    let has_span = knot(&cn.u, piece as isize) < knot(&cn.u, piece as isize + 1);
    if !has_span || piece < p {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionDegenerate(SectionDegeneracy::NoSpanCoversInterval),
        ));
    }
    let nb = ders_basis_flat(&cn.u, piece, p, Ivl::from(m), p);
    let mut am = vec![[IZ; 4]; p + 1];
    for (d, ad) in am.iter_mut().enumerate() {
        let mut h = [IZ; 4];
        for j in 0..=p {
            let nj = nb.at(d as isize, j as isize);
            for (he, x) in h.iter_mut().zip(pw4(&cn.pw, 4 * (piece + j - p))) {
                *he = *he + nj * x;
            }
        }
        *ad = h;
    }
    let c0 = origin(am.first().unwrap_or(&[IZ; 4]));
    for ad in &mut am {
        let [_, _, _, w] = *ad;
        for (he, &cq) in ad.iter_mut().zip(&c0) {
            *he = *he - Ivl::from(cq) * w;
        }
    }
    // A^(d)(m + delta t) = sum_j A^(d + j)(m) (delta t)^j / j!
    let dl = Ivl::from(delta);
    let mut hd = vec![[Ft::constant(IZ); 4]; ld + 1];
    for (d, hdd) in hd.iter_mut().enumerate() {
        for (e, he) in hdd.iter_mut().enumerate() {
            let mut coeffs = Vec::new();
            let mut pow = Ivl::from(1.0);
            let mut f = 1.0_f64;
            for j in 0..=(p.saturating_sub(d)) {
                if d + j > p {
                    break;
                }
                if j > 0 {
                    pow = pow * dl;
                    f *= j as f64;
                }
                let a = am.get(d + j).and_then(|h| h.get(e)).copied().unwrap_or(IZ);
                coeffs.push(a * pow * (Ivl::from(1.0) / Ivl::from(f)));
            }
            if d <= p {
                *he = Ft::from_poly(&coeffs, IZ);
            }
        }
    }
    let w0 = hd.first().map_or_else(Ft::whole, |&[_, _, _, w]| w);
    if !w0.range().is_positive() {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionNotProved(SectionProof::CurveWeightPositive),
        ));
    }
    let inv_w = w0.recip();
    let mut out: Vec<V3<Ft>> = vec![zero_v(); ld + 1];
    for d in 0..=ld {
        let [hx, hy, hz, _] = hd.get(d).copied().unwrap_or_else(|| [Ft::constant(IZ); 4]);
        let mut v = [hx, hy, hz];
        for i in 1..=d {
            let wi = hd
                .get(i)
                .map_or_else(|| Ft::constant(IZ), |&[_, _, _, w]| w);
            if wi.is_exact_zero() {
                continue;
            }
            let c = wi.scale(Ivl::from(binom(d, i)));
            let prev = out.get(d - i).copied().unwrap_or_else(zero_v);
            for (vq, pq) in v.iter_mut().zip([prev.x, prev.y, prev.z]) {
                if !pq.is_exact_zero() {
                    *vq = *vq - c * pq;
                }
            }
        }
        let [x, y, z] = v.map(|q| q * inv_w);
        if let Some(o) = out.get_mut(d) {
            *o = V3 { x, y, z };
        }
    }
    if let Some(o) = out.first_mut() {
        o.x = o.x.add_ivl(Ivl::from(c0[0]));
        o.y = o.y.add_ivl(Ivl::from(c0[1]));
        o.z = o.z.add_ivl(Ivl::from(c0[2]));
    }
    Ok(out)
}

/// The leader's point and unit tangent at `s = m + delta t` as series in sigma to `tr.s`,
/// their coefficients Taylor models in t ([`super::certificate::leader_series_over`]'s,
/// on the piece `piece` or, `None`, the one m lies in).
///
/// # Errors
///
/// Those of [`curve_derivs_tm`]; `SM_ERR` where the tangent is not proved non-zero.
pub fn leader_series_tm(
    leader: &NurbsCurve,
    m: f64,
    delta: f64,
    tr: Trunc,
    piece: Option<usize>,
) -> Result<(VSer<Ft>, VSer<Ft>)> {
    let sigma = Trunc::new(tr.s(), 0)?;
    let piece = piece.unwrap_or_else(|| span(&leader.u, leader.p, leader.n, m));
    let d = curve_derivs_tm(leader, m, delta, tr.s() + 1, piece)?;
    let mut l = VSer::constant(zero_v());
    let mut d1 = l.clone();
    let mut fact = 1.0_f64;
    for j in 0..=tr.s() {
        if j > 0 {
            fact *= j as f64;
        }
        let f = Ivl::from(1.0) / Ivl::from(fact);
        let dj = d.get(j).copied().unwrap_or_else(zero_v);
        let dj1 = d.get(j + 1).copied().unwrap_or_else(zero_v);
        let cl = [dj.x, dj.y, dj.z];
        let cd = [dj1.x, dj1.y, dj1.z];
        for ((la, da), (&x, &y)) in l.a.iter_mut().zip(d1.a.iter_mut()).zip(cl.iter().zip(&cd)) {
            la.set(j, 0, x.scale(f));
            da.set(j, 0, y.scale(f));
        }
    }
    let inv = d1.dot(&d1, sigma).inv_sqrt(sigma)?;
    let t = d1.times(&inv, sigma);
    Ok((l, t))
}

/// A radius law's r at `s = m + delta t` to order `order` in sigma, its coefficients
/// Taylor models in t ([`super::certificate::law_series_over`]'s).
///
/// # Errors
///
/// Those of [`curve_derivs_tm`]; `SM_ERR` where r is not proved positive.
pub fn law_series_tm(law: &GnLaw<'_>, m: f64, delta: f64, order: usize) -> Result<Ser<Ft>> {
    let GnLaw::Curve { n: law, .. } = law else {
        return Err(SolidError::invalid_input(
            OP,
            "only a radius prescribed along the leader is a series in it",
        ));
    };
    let mut r = Ser::constant(Ft::constant(IZ));
    let piece = span(&law.u, law.p, law.n, m);
    let d = curve_derivs_tm(law, m, delta, order, piece)?;
    let mut fact = 1.0_f64;
    // (`curve_derivs_tm` returns the orders 0 to `order`, each one)
    for (i, di) in d.iter().take(order + 1).enumerate() {
        if i > 0 {
            fact *= i as f64;
        }
        r.set(i, 0, di.x.scale(Ivl::from(1.0) / Ivl::from(fact)));
    }
    if !r.at(0, 0).range().is_positive() {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionNotProved(SectionProof::RadiusPositive),
        ));
    }
    Ok(r)
}

/// The system over the partials `p` at the feet's models.
fn system_tm<'a>(
    p: &'a [Partials<Ft>; 2],
    leader: &VSer<Ft>,
    tangent: &VSer<Ft>,
    r: [f64; 2],
    side: [f64; 2],
    law: Option<&'a Ser<Ft>>,
    rule: Option<StationRule>,
) -> GnSystem<'a, Ft> {
    let [p0, p1] = p;
    GnSystem {
        p: [p0, p1],
        leader: leader.clone(),
        tangent: tangent.clone(),
        r,
        side,
        hold: false,
        law,
        rule,
    }
}

/// `I - Y J` ([`contraction_in`] over models, `jm` the Jacobian `Y` inverts), its models'
/// ranges, its norm over those ranges (`q`), and the norm's scales (`None`: the row sums,
/// the maximum norm; #13692).
#[allow(clippy::type_complexity)]
fn contraction_ranges(
    y: &[[f64; 4]; 4],
    jac: &[[Ft; 4]; 4],
    jm: &[[f64; 4]; 4],
) -> ([[Ft; 4]; 4], [[Ivl; 4]; 4], f64, Option<[f64; 4]>) {
    let (cm, q, d) = contraction_in(y, jac, jm);
    (cm, cm.map(|row| row.map(|c| c.range())), q, d)
}

/// `-Y g` as models ([`start_minus_y`] from 0).
fn minus_y_times(y: &[[f64; 4]; 4], g: &[Ft; 4]) -> [Ft; 4] {
    start_minus_y([Ft::constant(IZ); 4], y, g)
}

/// The feet's series over `at.s`, to order `order_s` in s and `n` in tau, enclosed by
/// Taylor models in s (see the [module](self)); `None` where the tube is not proved (or an
/// evaluation fails: nothing is proved). `mid`: the piece's middle, the models' expansion
/// point; `seed`: the feet's series there (a point enclosure: their middles make the
/// tube's polynomial). The faces' pieces are `at.ku`, `at.kv`, the leader's `at.leader`
/// (as [`super::certificate::gn_enclose`] sets them). The returned [`Enclosure`] holds each
/// model's range over the piece.
///
/// # Errors
///
/// `InvalidInput` when `order_s` or `n` exceeds the series' size.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn gn_enclose_tm(
    k: &Kernel,
    faces_n: [&Nurbs; 2],
    leader_n: &NurbsCurve,
    at: &SpanAt,
    r: [f64; 2],
    side: [f64; 2],
    n: usize,
    order_s: usize,
    law: Option<&GnLaw<'_>>,
    mid: f64,
    seed: &[Ser<Ivl>; 4],
    defs: [Option<&mut GnDefFace<'_>>; 2],
) -> Result<Option<Enclosure>> {
    crate::profile::profile_scope!(k, "blend::certificate::gn_enclose_tm");
    k.check_cancelled(OP)?;
    let tr = Trunc::new(order_s, n)?;
    // [mid - delta, mid + delta] holds the piece
    let delta = round_up(cmax(at.s.hi - mid, mid - at.s.lo));
    if !(delta.is_finite() && delta >= 0.0 && mid.is_finite()) {
        return Ok(None);
    }
    let rule = law.and_then(GnLaw::rule);
    let law_r = match law {
        Some(law @ GnLaw::Curve { .. }) => Some(tm_try!(law_series_tm(law, mid, delta, order_s))),
        _ => None,
    };
    let law_r = law_r.as_ref();
    let (leader, tangent) = tm_try!(leader_series_tm(leader_n, mid, delta, tr, at.leader));
    let [ku0, ku1] = at.ku;
    let [kv0, kv1] = at.kv;
    let [mut d0, mut d1] = defs;
    let mut partials = |x: &[Ft; 4], lk: usize| -> Result<[Partials<Ft>; 2]> {
        let [n0, n1] = faces_n;
        let [x0, x1, x2, x3] = *x;
        let p0 = match d0.as_deref_mut() {
            Some(d) => definition_partials_tm(k, d, n0, ku0, kv0, x0, x1, lk)?,
            None => nurbs_partials_tm(n0, ku0, kv0, x0, x1, lk)?,
        };
        let p1 = match d1.as_deref_mut() {
            Some(d) => definition_partials_tm(k, d, n1, ku1, kv1, x2, x3, lk)?,
            None => nurbs_partials_tm(n1, ku1, kv1, x2, x3, lk)?,
        };
        Ok([p0, p1])
    };

    // the tube's polynomial: the middle's coefficients, x_j(m) (delta t)^j
    let mut p0 = [Ft::constant(IZ); 4];
    for (pc, sc) in p0.iter_mut().zip(seed) {
        let mut coeffs = [0.0_f64; FEET_TM_N];
        let mut pow = 1.0_f64;
        for (j, cj) in coeffs.iter_mut().enumerate().take(MAX_S + 1) {
            if j > 0 {
                pow *= delta;
            }
            *cj = sc.at(j, 0).mid() * pow;
        }
        if !coeffs.iter().all(|c| c.is_finite()) {
            return Ok(None);
        }
        *pc = Ft::from_points(&coeffs);
    }
    // G at the polynomial for every t, and the preconditioner: Y, the inverse of the
    // Jacobian there at t = 0
    let pz = tm_try!(partials(&p0, 2));
    let [pz0, pz1] = &pz;
    let (g0, jac0) = tm_try!(gn_linearize_ref(
        [pz0, pz1],
        &p0,
        &leader,
        &tangent,
        r,
        side,
        law_r,
        rule,
    ));
    let jm = jac0.map(|row| row.map(|j| j.c.first().map_or(f64::NAN, |c| c.mid())));
    let y = tm_try!(inverse4(&jm));
    let dm = minus_y_times(&y, &g0);
    let dr = dm.map(|d| d.range());
    // the tube: a box R about the polynomial whose Krawczyk image lies inside it
    let (_, cr0, q0, _) = contraction_ranges(&y, &jac0, &jm);
    let next_radii = |cr: &[[Ivl; 4]; 4], q: f64| -> Option<[f64; 4]> {
        let contracts = q < 1.0;
        if !contracts {
            return None;
        }
        // K's radii are at most d + |C| w: w = (I - |C|)^-1 d holds them; a half more, to
        // clear rounding and the change of C with the tube
        let d = dr.map(Ivl::mag);
        let mut w = d;
        for _ in 0..200 {
            let mut wn = [0.0_f64; 4];
            for ((wni, &di), ci) in wn.iter_mut().zip(&d).zip(cr) {
                *wni = di;
                for (cij, &wj) in ci.iter().zip(&w) {
                    *wni += cij.mag() * wj;
                }
            }
            w = wn;
        }
        let mut rr = [0.0_f64; 4];
        for ((ri, &wi), pc) in rr.iter_mut().zip(&w).zip(&p0) {
            let m0 = pc.c.first().map_or(f64::NAN, |c| c.mid());
            *ri = 1.5 * wi + 1.0e-13 * (1.0 + m0.abs());
        }
        rr.iter().all(|x| x.is_finite()).then_some(rr)
    };
    let Some(mut rr) = next_radii(&cr0, q0) else {
        return Ok(None);
    };
    let mut proved: Option<[Ivl; 4]> = None;
    for _ in 0..8 {
        let mut tube = p0;
        for (tc, &ri) in tube.iter_mut().zip(&rr) {
            *tc = tc.with_rem(Ivl::new(-ri, ri));
        }
        let pt = tm_try!(partials(&tube, 2));
        let [pt0, pt1] = &pt;
        let jac = tm_try!(gn_jacobian_ref(
            [pt0, pt1],
            &tube,
            &leader,
            &tangent,
            r,
            side,
            law_r,
            rule,
        ));
        let (_, cr, q, _) = contraction_ranges(&y, &jac, &jm);
        let contracts = q < 1.0;
        if !contracts {
            return Ok(None);
        }
        // K's remainder about the polynomial: D + C R
        let kk = plus_c_times(dr, &cr, &rr.map(|rj| Ivl::new(-rj, rj)));
        let inside = kk.iter().zip(&rr).all(|(v, &ri)| v.lo > -ri && v.hi < ri);
        if inside {
            proved = Some(kk);
            break;
        }
        // a larger tube (never a smaller one) from this one's contraction
        let Some(next) = next_radii(&cr, q) else {
            return Ok(None);
        };
        for (ri, &ni) in rr.iter_mut().zip(&next) {
            *ri = cmax(*ri, ni);
        }
    }
    let Some(kk) = proved else {
        return Ok(None);
    };
    // the branch: the tube at the middle (t = 0, the polynomial its constant) holds the
    // middle's root, so the tube's one root for every t is the feet's continued from there
    for ((pc, sc), &ri) in p0.iter().zip(seed).zip(&rr) {
        let c0 = pc.c.first().copied().unwrap_or_else(Ivl::whole) + Ivl::new(-ri, ri);
        let e = sc.at(0, 0);
        if !(c0.lo <= e.lo && e.hi <= c0.hi) {
            return Ok(None);
        }
    }
    // what is handed out ([`OneRoot`]): the tube at the middle, rounded inward
    let mut within = [IZ; 4];
    for ((w, pc), &ri) in within.iter_mut().zip(&p0).zip(&rr) {
        let c = pc.c.first().copied().unwrap_or_else(Ivl::whole);
        *w = Ivl::new(round_up(c.hi - ri), round_down(c.lo + ri));
    }
    let root = OneRoot {
        at: SpanAt {
            s: Ivl::from(mid),
            ..*at
        },
        within,
    };
    // the root, for every t: p0(t) plus K's remainder (within R)
    let mut x0 = p0;
    for ((xc, &ki), &ri) in x0.iter_mut().zip(&kk).zip(&rr) {
        let lo = cmax(ki.lo, -ri);
        let hi = if ki.hi < ri { ki.hi } else { ri };
        *xc = xc.with_rem(Ivl::new(lo, hi));
    }

    // the coefficients, order by order: x = b + C x, b = -Y R, C over the root's tube
    let lk = tr.s() + tr.e() + 1;
    let pk = tm_try!(partials(&x0, lk.max(2)));
    let [pk0, pk1] = &pk;
    let jk = tm_try!(gn_jacobian_ref(
        [pk0, pk1],
        &x0,
        &leader,
        &tangent,
        r,
        side,
        law_r,
        rule,
    ));
    let (cm, cr, q, scales) = contraction_ranges(&y, &jk, &jm);
    // 1 - q rounded down: the quotient rounded up is then at least the exact one
    let gap = round_down(1.0 - q);
    if !(gap.is_finite() && gap > 0.0) {
        return Ok(None);
    }
    let sysk = system_tm(&pk, &leader, &tangent, r, side, law_r, rule);
    let mut sx = x0.map(Ser::constant);
    // each order's G takes the lower orders' series as the last one left them: they are
    // kept, and only the coefficients x's new ones reach are computed (bit for bit a
    // whole evaluation's)
    let mut series = GnIncremental::new(&sysk);
    let eps_solved = if n >= 1 { tr.e().min(n - 1) } else { tr.e() };
    for tot in 1..=(tr.s() + tr.e()) {
        let eps = eps_solved.min(tot);
        if tot > tr.s() + eps {
            continue;
        }
        let before = series.computed();
        let evaluated = series.evaluate_g(&sx, tr.computing(tot, eps));
        let mut early_err = None;
        let mut not_finite = false;
        match evaluated {
            Ok(sg) => {
                for i in 0..=tr.s().min(tot) {
                    let kk = tot - i;
                    // the section's jets of order n are the face curve's
                    if kk > tr.e() || (n >= 1 && kk >= n) {
                        continue;
                    }
                    let b = minus_y_times(&y, &sg.each_ref().map(|g| g.at(i, kk)));
                    // P: close to the root, b + C P iterated on the middles
                    let mut pp = b.map(|x| x.mid_poly());
                    for _ in 0..4 {
                        pp = plus_c_times(b, &cm, &pp).map(|x| x.mid_poly());
                    }
                    // the defect D = b + C P - P, and |x - P| <= |D| / (1 - q), in the norm
                    // q was taken in (#13692)
                    let mut b_minus_p = b;
                    for (bp, &pi) in b_minus_p.iter_mut().zip(&pp) {
                        *bp = *bp - pi;
                    }
                    let dd = plus_c_times(b_minus_p, &cm, &pp).map(|v| v.range());
                    let e = radii_in(&dd.map(Ivl::mag), gap, scales.as_ref());
                    if !e.iter().all(|x| x.is_finite()) {
                        not_finite = true;
                        break;
                    }
                    let rems = plus_c_times(dd, &cr, &e.map(|ej| Ivl::new(-ej, ej)));
                    for ((sxc, &pc), &rem) in sx.iter_mut().zip(&pp).zip(&rems) {
                        sxc.set(i, kk, pc.with_rem(rem));
                    }
                }
            }
            Err(err) => early_err = Some(err),
        }
        k.work_counters
            .add_feet_tm_coefficients(series.computed().saturating_sub(before));
        if let Some(err) = early_err {
            return match err {
                e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. }) => Err(e),
                _ => Ok(None),
            };
        }
        if not_finite {
            return Ok(None);
        }
    }
    let need_top = n >= 1 && n <= tr.e();
    let before = series.computed();
    let evaluated = series.evaluate_final(&sx, tr, need_top);
    k.work_counters
        .add_feet_tm_coefficients(series.computed().saturating_sub(before));
    tm_try!(evaluated);
    let (mut f, v, nrm) = series.into_fv(tr, need_top);
    if let Some(nrm) = nrm {
        gn_top_jets(n, tr, &nrm, &mut f);
    }
    let range_ser = |s: &Ser<Ft>| {
        let mut o = Ser::constant(IZ);
        for i in 0..=tr.s() {
            for kk in 0..=tr.e() {
                o.set(i, kk, s.at(i, kk).range());
            }
        }
        o
    };
    let range_vser = |s: &VSer<Ft>| VSer {
        a: s.a.each_ref().map(range_ser),
    };
    let mut ds = [[0.0_f64; 2]; 2];
    let mut ds_lo = [[0.0_f64; 2]; 2];
    for ((dsf, dsl), pf) in ds.iter_mut().zip(ds_lo.iter_mut()).zip(&pk) {
        let (su, sv) = (pf.at(1, 0), pf.at(0, 1));
        let len = |c: V3<Ft>, f: fn(Ivl) -> f64| {
            let (x, y, z) = (f(c.x.range()), f(c.y.range()), f(c.z.range()));
            crate::geom::vector3d::sqrt(x * x + y * y + z * z)
        };
        *dsf = [len(su, Ivl::mag), len(sv, Ivl::mag)];
        *dsl = [len(su, Ivl::mig), len(sv, Ivl::mig)];
    }
    Ok(Some(Enclosure {
        f: f.each_ref().map(range_vser),
        x: sx.each_ref().map(range_ser),
        ds,
        ds_lo,
        v: range_vser(&v),
        root,
    }))
}

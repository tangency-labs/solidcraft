//! Boundary-only contact of parallel extrusions of polynomial quadratic Béziers.
//!
//! Not upstream. Work modulo the common extrusion direction E. From a shared
//! endpoint each profile has the form P + 2t D + t² Q, 0 <= t <= 1. If D's
//! are parallel after projection and Q's are parallel after projection, the
//! linear coordinate along E × Q fixes the parameter ratio. At corresponding
//! parameters only the quadratic terms can differ. A nonzero difference at the
//! end of the common range therefore proves there is no other intersection.
//! All equalities and the distance bound use bounded exact rationals.

use super::ExactRat as R;
use crate::curve::curve::{Curve, CurveKind};
use crate::math::Vec3;
use crate::nurbs::math::{NOW, NOZ};
use crate::nurbs::nurbs_crv::is_clamped;

type V = [R; 3];

fn vector(x: f64, y: f64, z: f64) -> Option<V> {
    Some([R::from_f64(x)?, R::from_f64(y)?, R::from_f64(z)?])
}

fn sub([a, b, c]: &V, [x, y, z]: &V) -> Option<V> {
    Some([a.sub(x)?, b.sub(y)?, c.sub(z)?])
}

fn scale([a, b, c]: &V, r: &R) -> Option<V> {
    Some([a.mul(r)?, b.mul(r)?, c.mul(r)?])
}

fn cross([a, b, c]: &V, [x, y, z]: &V) -> Option<V> {
    Some([
        b.mul(z)?.sub(&c.mul(y)?)?,
        c.mul(x)?.sub(&a.mul(z)?)?,
        a.mul(y)?.sub(&b.mul(x)?)?,
    ])
}

fn dot([a, b, c]: &V, [x, y, z]: &V) -> Option<R> {
    a.mul(x)?.add(&b.mul(y)?)?.add(&c.mul(z)?)
}

struct End {
    param: f64,
    point: V,
    d: V,
    q: V,
}

fn ends(curve: &Curve) -> Option<[End; 2]> {
    let CurveKind::BSpline(b) = curve.kind() else {
        return None;
    };
    let net = b.gw_nurb()?;
    let [a, m, b] = net.cpts() else { return None };
    let (lo, hi) = net.param_bounds();
    if !(net.degree() == 2
        && net.knots().len() == 6
        && is_clamped(net.knots(), 2)
        && lo.is_finite()
        && hi.is_finite()
        && lo < hi
        && (a.w == NOW || a.w == 1.0)
        && [a, m, b].iter().all(|p| p.z != NOZ && p.w == a.w))
    {
        return None;
    }
    let a = vector(a.x, a.y, a.z)?;
    let m = vector(m.x, m.y, m.z)?;
    let b = vector(b.x, b.y, b.z)?;
    let da = sub(&m, &a)?;
    let db = sub(&m, &b)?;
    let q = sub(&sub(&b, &m)?, &da)?;
    Some([
        End {
            param: lo,
            point: a,
            d: da,
            q: q.clone(),
        },
        End {
            param: hi,
            point: b,
            d: db,
            q,
        },
    ])
}

// The supporting plane at t has normal E × (D + t Q). Every point at u
// lies on the side (u-t)² N·Q. A point on the opposite side by more than
// tol is farther than tol from the entire surface, even along a different ruling.
fn outside(e: &V, end: &End, t: &R, gap: &V, tol: &R) -> Option<bool> {
    let [x, y, z] = scale(&end.q, t)?;
    let [dx, dy, dz] = &end.d;
    let n = cross(e, &[dx.add(&x)?, dy.add(&y)?, dz.add(&z)?])?;
    let h = dot(&n, gap)?;
    Some(
        h.signum() != dot(&n, &end.q)?.signum()
            && h.mul(&h)?
                .cmp_val(&tol.mul(tol)?.mul(&dot(&n, &n)?)?)?
                .is_gt(),
    )
}

fn separated(e: &V, a: &End, b: &End, tol: &R) -> Option<bool> {
    if !cross(e, &sub(&a.point, &b.point)?)?.iter().all(R::is_zero)
        || !dot(&cross(e, &a.d)?, &b.d)?.is_zero()
    {
        return Some(false);
    }
    // E × Q is a common linear coordinate only for parallel projected
    // quadratic terms. Otherwise the curves can cross again.
    let axis = cross(e, &a.q)?;
    if cross(e, &b.q)?.iter().all(R::is_zero) || !dot(&axis, &b.q)?.is_zero() {
        return Some(false);
    }
    let x = dot(&axis, &a.d)?;
    let y = dot(&axis, &b.d)?;
    if x.is_zero() || x.signum() != y.signum() {
        return Some(false);
    }
    // A is the longer graph. B(1) corresponds to A(r).
    let (a, b, r) = if x.abs().cmp_val(&y.abs())?.is_lt() {
        (b, a, x.div(&y)?)
    } else {
        (a, b, y.div(&x)?)
    };
    // Modulo E the linear terms now agree. At every u in [0,1],
    // B(u) - A(ru) = u² (Q_b - r² Q_a).
    let scaled_q = scale(&a.q, &r.mul(&r)?)?;
    Some(
        outside(e, a, &r, &sub(&b.q, &scaled_q)?, tol)?
            || outside(e, b, &R::one(), &sub(&scaled_q, &b.q)?, tol)?,
    )
}

/// Unique projected generator intersection at a common tangent endpoint,
/// provided the walls separate beyond tolerance over the shared range.
pub(crate) fn tangent_end(a: &Curve, ea: Vec3, b: &Curve, eb: Vec3, tol: f64) -> Option<[f64; 2]> {
    if !(tol.is_finite() && tol >= 0.) {
        return None;
    }
    let a = ends(a)?;
    let b = ends(b)?;
    let e = vector(ea.x, ea.y, ea.z)?;
    let f = vector(eb.x, eb.y, eb.z)?;
    if e.iter().all(R::is_zero)
        || f.iter().all(R::is_zero)
        || !cross(&e, &f)?.iter().all(R::is_zero)
    {
        return None;
    }
    let tol = R::from_f64(tol)?;
    for p in &a {
        for q in &b {
            if separated(&e, p, q, &tol)? {
                return Some([p.param, q.param]);
            }
        }
    }
    None
}

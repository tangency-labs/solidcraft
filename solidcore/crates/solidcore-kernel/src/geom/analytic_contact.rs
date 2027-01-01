//! Exact contact of analytic surfaces, with no tolerance: whether two spheres, a plane and a
//! sphere, two planes, a plane and a cylinder, or two cylinders are apart, touch or cross
//! ([`sphere_sphere`], [`plane_sphere`], [`plane_plane`], [`plane_cylinder`],
//! [`cylinder_cylinder`]), and how many points a line shares with a sphere or a cylinder, or a
//! circle with a plane ([`line_sphere`], [`line_cylinder`], [`circle_plane`]): at a tangent the
//! two points are one double point, one vertex, not two a tolerance happened to merge.
//!
//! Each answer reads the exact signs of polynomials in the stored doubles, filtered and then
//! evaluated exactly as in [`super::analytic_sign`] (the same window, the same count of
//! operations and the same `(n + 1) u` bound; that module's documentation derives it).
//! Parallel directions are told by the exact sign of each component of their cross product
//! ([`cad_geom::exact::diff_products_sign`]). Every polynomial here is homogeneous in each
//! direction it reads, so a normal or axis of any nonzero length gives the same answer as its
//! unit vector.
//!
//! A radius is a length: the caller gives it zero or positive. Its sign is not checked, and the
//! polynomials read it as it stands, so a negative one swaps `s` and `t` below.
//!
//! The polynomials, with `w` the vector between the two origins or centres and `s = r1 + r2`,
//! `t = r1 - r2`:
//! - spheres: `|w|^2 - s^2` (apart, touching, or overlapping) and `|w|^2 - t^2` (crossing,
//!   touching inside, or one inside the other);
//! - plane and sphere: `(n . w)^2 - r^2 |n|^2`;
//! - plane and cylinder: the plane and the axis are parallel when `n . a = 0`, and then the
//!   plane-and-sphere polynomial of any point of the axis;
//! - cylinders with skew axes, `c = a1 x a2`: `(w . c)^2 - s^2 |c|^2` and
//!   `(w . c)^2 - t^2 |c|^2` (the squared distance between the axes, times `|c|^2`, against
//!   `s^2` and `t^2`);
//! - cylinders with parallel axes: `|w|^2 |a1|^2 - (w . a1)^2` against `s^2 |a1|^2` and
//!   `t^2 |a1|^2`;
//! - line `p + u v` and sphere: the quarter discriminant `(v . d)^2 - |v|^2 (|d|^2 - r^2)`,
//!   `d = p - c`;
//! - line and cylinder, `d = p - o`: `b^2 - alpha gamma` with
//!   `b = (v . d) |a|^2 - (d . a)(v . a)`, `alpha = |v|^2 |a|^2 - (v . a)^2` and
//!   `gamma = |d|^2 |a|^2 - (d . a)^2 - r^2 |a|^2`; for a line parallel to the axis, `gamma`;
//! - circle about `c` with normal `m` and radius `r`, and plane, `g = n . (c - o)`:
//!   `r^2 (|n|^2 |m|^2 - (n . m)^2) - g^2 |m|^2`; for a circle in a parallel plane, `g`.
//!
//! Upstream: none (no upstream counterpart).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::cmp::Ordering;

use super::analytic_sign::{
    decide, err, in_window, plane_side, vec_in_window, x_diff, x_diff3, x_dot, x_mul, x_norm2,
    x_sign, x_sum,
};
use crate::math::Vec3;

/// How two analytic surfaces meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Contact {
    /// They share no point.
    Apart,
    /// They touch from outside: at one point, or along one line or circle.
    Touching,
    /// They cross.
    Crossing,
    /// They touch from inside: one point or line where the gap between them equals the
    /// difference of their radii (two cylinders whose axes meet and whose radii are equal
    /// cross and touch at two points).
    TouchingInside,
    /// One lies inside the other and they share no point.
    Inside,
    /// They are one surface.
    Same,
}

/// How many points a line or circle shares with a surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Meets {
    /// None.
    Never,
    /// One double point: the line or circle is tangent.
    Once,
    /// Two points.
    Twice,
    /// It lies on the surface.
    Along,
}

/// Whether `a` and `b` are parallel (their cross product is zero), exactly; `None` for a
/// component that is not finite.
fn parallel(a: Vec3, b: Vec3) -> Option<bool> {
    use cad_geom::exact::diff_products_sign as dps;
    Some(
        dps(a.y, b.z, a.z, b.y)? == 0
            && dps(a.z, b.x, a.x, b.z)? == 0
            && dps(a.x, b.y, a.y, b.x)? == 0,
    )
}

fn nonzero(v: Vec3) -> bool {
    v.x != 0.0 || v.y != 0.0 || v.z != 0.0
}

/// The contact from the outer sign (`|w|^2 - s^2`) and inner sign (`|w|^2 - t^2`) of two round
/// surfaces, `same` when the inner polynomial is zero because they coincide.
fn round_contact(
    outer: Ordering,
    inner: impl FnOnce() -> Option<Ordering>,
    same: bool,
) -> Option<Contact> {
    Some(match outer {
        Ordering::Greater => Contact::Apart,
        Ordering::Equal => Contact::Touching,
        Ordering::Less => match inner()? {
            Ordering::Greater => Contact::Crossing,
            Ordering::Equal if same => Contact::Same,
            Ordering::Equal => Contact::TouchingInside,
            Ordering::Less => Contact::Inside,
        },
    })
}

/// How the spheres about `c1` of radius `r1` and about `c2` of radius `r2` meet. `None` for an
/// input outside the window.
#[must_use]
pub fn sphere_sphere(c1: Vec3, r1: f64, c2: Vec3, r2: f64) -> Option<Contact> {
    let (wx, wy, wz) = (c2.x - c1.x, c2.y - c1.y, c2.z - c1.z);
    if !(in_window(wx) && in_window(wy) && in_window(wz) && in_window(r1) && in_window(r2)) {
        return None;
    }
    // |w|^2: 5; s, t: 1; squares 3; differences 6
    let ww = (wx * wx + wy * wy) + wz * wz;
    let (s, t) = (r1 + r2, r1 - r2);
    let sa = r1.abs() + r2.abs();
    let a = ww + sa * sa;
    let outer = match decide(ww - s * s, err(6) * a) {
        Some(side) => side,
        None => sphere_pair_exact(c1, r1, c2, r2, false)?,
    };
    let inner = || match decide(ww - t * t, err(6) * a) {
        Some(side) => Some(side),
        None => sphere_pair_exact(c1, r1, c2, r2, true),
    };
    round_contact(outer, inner, ww == 0.0 && t == 0.0)
}

/// `|c2 - c1|^2 - (r1 + r2)^2`, or with `r1 - r2` when `inner`, exactly.
fn sphere_pair_exact(c1: Vec3, r1: f64, c2: Vec3, r2: f64, inner: bool) -> Option<Ordering> {
    let w = x_diff3(c2, c1)?;
    let s = if inner {
        x_diff(&[r1], &[r2])?
    } else {
        x_sum(&[r1], &[r2])?
    };
    Some(x_sign(&x_diff(&x_norm2(&w)?, &x_mul(&s, &s)?)?))
}

/// How the plane through `origin` with normal `normal` (nonzero, any length) and the sphere
/// about `centre` of radius `radius` meet: [`Contact::Apart`], [`Contact::Touching`] or
/// [`Contact::Crossing`]. `None` for a zero normal or an input outside the window.
#[must_use]
pub fn plane_sphere(origin: Vec3, normal: Vec3, centre: Vec3, radius: f64) -> Option<Contact> {
    let (dx, dy, dz) = (
        centre.x - origin.x,
        centre.y - origin.y,
        centre.z - origin.z,
    );
    if !(nonzero(normal)
        && in_window(dx)
        && in_window(dy)
        && in_window(dz)
        && vec_in_window(normal)
        && in_window(radius))
    {
        return None;
    }
    // g = n . d: 4; g^2: 9; |n|^2: 3; r^2 |n|^2: 5; difference 10
    let (tx, ty, tz) = (normal.x * dx, normal.y * dy, normal.z * dz);
    let g = (tx + ty) + tz;
    let ga = (tx.abs() + ty.abs()) + tz.abs();
    let nn = (normal.x * normal.x + normal.y * normal.y) + normal.z * normal.z;
    let rn = (radius * radius) * nn;
    let side = match decide(g * g - rn, err(10) * (ga * ga + rn)) {
        Some(side) => side,
        None => plane_sphere_exact(origin, normal, centre, radius)?,
    };
    Some(match side {
        Ordering::Greater => Contact::Apart,
        Ordering::Equal => Contact::Touching,
        Ordering::Less => Contact::Crossing,
    })
}

fn plane_sphere_exact(origin: Vec3, normal: Vec3, centre: Vec3, radius: f64) -> Option<Ordering> {
    let g = x_dot(&x_diff3(centre, origin)?, normal)?;
    let n = [vec![normal.x], vec![normal.y], vec![normal.z]];
    let rn = x_mul(&x_mul(&[radius], &[radius])?, &x_norm2(&n)?)?;
    Some(x_sign(&x_diff(&x_mul(&g, &g)?, &rn)?))
}

/// How the planes through `o1` and `o2` with normals `n1` and `n2` (nonzero, any length) meet:
/// [`Contact::Crossing`], [`Contact::Apart`] (parallel) or [`Contact::Same`]. `None` for a zero
/// normal or an input outside the window (a NaN normal or origin included, which the cross
/// product alone could call crossing).
#[must_use]
pub fn plane_plane(o1: Vec3, n1: Vec3, o2: Vec3, n2: Vec3) -> Option<Contact> {
    let (wx, wy, wz) = (o2.x - o1.x, o2.y - o1.y, o2.z - o1.z);
    if !(nonzero(n1)
        && nonzero(n2)
        && vec_in_window(n1)
        && vec_in_window(n2)
        && in_window(wx)
        && in_window(wy)
        && in_window(wz))
    {
        return None;
    }
    if !parallel(n1, n2)? {
        return Some(Contact::Crossing);
    }
    Some(match plane_side(o2, o1, n1)? {
        Ordering::Equal => Contact::Same,
        _ => Contact::Apart,
    })
}

/// How the plane through `origin` with normal `normal` and the cylinder about `axis` through
/// `axis_origin` of radius `radius` (normal and axis nonzero, any length) meet: crossing unless
/// the axis is parallel to the plane, and then as the plane and a sphere of that radius about a
/// point of the axis. `None` for a zero normal or axis or an input outside the window.
#[must_use]
pub fn plane_cylinder(
    origin: Vec3,
    normal: Vec3,
    axis_origin: Vec3,
    axis: Vec3,
    radius: f64,
) -> Option<Contact> {
    let (dx, dy, dz) = (
        axis_origin.x - origin.x,
        axis_origin.y - origin.y,
        axis_origin.z - origin.z,
    );
    if !(nonzero(normal)
        && nonzero(axis)
        && vec_in_window(normal)
        && vec_in_window(axis)
        && in_window(dx)
        && in_window(dy)
        && in_window(dz)
        && in_window(radius))
    {
        return None;
    }
    if plane_side(axis, Vec3::ZERO, normal)? != Ordering::Equal {
        return Some(Contact::Crossing);
    }
    plane_sphere(origin, normal, axis_origin, radius)
}

/// How the cylinders about `a1` through `o1` of radius `r1` and about `a2` through `o2` of radius
/// `r2` (axes nonzero, any length) meet. Skew axes give [`Contact::Apart`], [`Contact::Touching`],
/// [`Contact::Crossing`] or [`Contact::TouchingInside`]; parallel axes also [`Contact::Inside`]
/// and [`Contact::Same`]. `None` for a zero axis or an input outside the window.
#[must_use]
pub fn cylinder_cylinder(
    o1: Vec3,
    a1: Vec3,
    r1: f64,
    o2: Vec3,
    a2: Vec3,
    r2: f64,
) -> Option<Contact> {
    let (wx, wy, wz) = (o2.x - o1.x, o2.y - o1.y, o2.z - o1.z);
    if !(nonzero(a1)
        && nonzero(a2)
        && in_window(wx)
        && in_window(wy)
        && in_window(wz)
        && vec_in_window(a1)
        && vec_in_window(a2)
        && in_window(r1)
        && in_window(r2))
    {
        return None;
    }
    let (s, t) = (r1 + r2, r1 - r2);
    let sa = r1.abs() + r2.abs();
    let (ss, tt, ssa) = (s * s, t * t, sa * sa);
    if parallel(a1, a2)? {
        // |w|^2: 5; |a|^2: 3; product 9; w . a: 4, squared 9; P: 10; s^2 |a|^2: 7; difference 11
        let ww = (wx * wx + wy * wy) + wz * wz;
        let aa = (a1.x * a1.x + a1.y * a1.y) + a1.z * a1.z;
        let wwaa = ww * aa;
        let (px, py, pz) = (wx * a1.x, wy * a1.y, wz * a1.z);
        let wa = (px + py) + pz;
        let waa = (px.abs() + py.abs()) + pz.abs();
        let p = wwaa - wa * wa;
        let a = (wwaa + waa * waa) + ssa * aa;
        let outer = match decide(p - ss * aa, err(11) * a) {
            Some(side) => side,
            None => parallel_pair_exact(o1, a1, r1, o2, r2, false)?,
        };
        let inner = || match decide(p - tt * aa, err(11) * a) {
            Some(side) => Some(side),
            None => parallel_pair_exact(o1, a1, r1, o2, r2, true),
        };
        // P = 0 exactly when t = 0 and the inner polynomial is 0: the axes coincide
        return round_contact(outer, inner, t == 0.0);
    }
    // c = a1 x a2: 2; w . c: 4, sums 5 and 6; squared 13; |c|^2: 5, 6, 7; s^2 |c|^2: 11;
    // difference 14
    let (c1, c2) = (a1.y * a2.z, a1.z * a2.y);
    let (c3, c4) = (a1.z * a2.x, a1.x * a2.z);
    let (c5, c6) = (a1.x * a2.y, a1.y * a2.x);
    let (cx, cy, cz) = (c1 - c2, c3 - c4, c5 - c6);
    let (cxa, cya, cza) = (
        c1.abs() + c2.abs(),
        c3.abs() + c4.abs(),
        c5.abs() + c6.abs(),
    );
    let d = (wx * cx + wy * cy) + wz * cz;
    let da = (wx.abs() * cxa + wy.abs() * cya) + wz.abs() * cza;
    let dd = d * d;
    let cc = (cx * cx + cy * cy) + cz * cz;
    let cca = (cxa * cxa + cya * cya) + cza * cza;
    let a = da * da + ssa * cca;
    let outer = match decide(dd - ss * cc, err(14) * a) {
        Some(side) => side,
        None => skew_pair_exact(o1, a1, r1, o2, a2, r2, false)?,
    };
    Some(match outer {
        Ordering::Greater => Contact::Apart,
        Ordering::Equal => Contact::Touching,
        Ordering::Less => {
            let inner = match decide(dd - tt * cc, err(14) * a) {
                Some(side) => side,
                None => skew_pair_exact(o1, a1, r1, o2, a2, r2, true)?,
            };
            if inner == Ordering::Equal {
                Contact::TouchingInside
            } else {
                Contact::Crossing
            }
        }
    })
}

/// `|w|^2 |a1|^2 - (w . a1)^2 - (r1 +- r2)^2 |a1|^2`, `w = o2 - o1`, exactly.
fn parallel_pair_exact(
    o1: Vec3,
    a1: Vec3,
    r1: f64,
    o2: Vec3,
    r2: f64,
    inner: bool,
) -> Option<Ordering> {
    let w = x_diff3(o2, o1)?;
    let a = [vec![a1.x], vec![a1.y], vec![a1.z]];
    let aa = x_norm2(&a)?;
    let wa = x_dot(&w, a1)?;
    let p = x_diff(&x_mul(&x_norm2(&w)?, &aa)?, &x_mul(&wa, &wa)?)?;
    let s = if inner {
        x_diff(&[r1], &[r2])?
    } else {
        x_sum(&[r1], &[r2])?
    };
    Some(x_sign(&x_diff(&p, &x_mul(&x_mul(&s, &s)?, &aa)?)?))
}

/// `(w . c)^2 - (r1 +- r2)^2 |c|^2`, `w = o2 - o1`, `c = a1 x a2`, exactly.
fn skew_pair_exact(
    o1: Vec3,
    a1: Vec3,
    r1: f64,
    o2: Vec3,
    a2: Vec3,
    r2: f64,
    inner: bool,
) -> Option<Ordering> {
    let w = x_diff3(o2, o1)?;
    let c = [
        x_diff(&x_mul(&[a1.y], &[a2.z])?, &x_mul(&[a1.z], &[a2.y])?)?,
        x_diff(&x_mul(&[a1.z], &[a2.x])?, &x_mul(&[a1.x], &[a2.z])?)?,
        x_diff(&x_mul(&[a1.x], &[a2.y])?, &x_mul(&[a1.y], &[a2.x])?)?,
    ];
    let [cx, cy, cz] = &c;
    let [wx, wy, wz] = &w;
    let d = x_sum(&x_sum(&x_mul(wx, cx)?, &x_mul(wy, cy)?)?, &x_mul(wz, cz)?)?;
    let s = if inner {
        x_diff(&[r1], &[r2])?
    } else {
        x_sum(&[r1], &[r2])?
    };
    let scc = x_mul(&x_mul(&s, &s)?, &x_norm2(&c)?)?;
    Some(x_sign(&x_diff(&x_mul(&d, &d)?, &scc)?))
}

/// How many points the line through `p` along `v` (nonzero) shares with the sphere about
/// `centre` of radius `radius`: [`Meets::Twice`], [`Meets::Once`] (tangent) or
/// [`Meets::Never`]. `None` for a zero direction or an input outside the window.
#[must_use]
pub fn line_sphere(p: Vec3, v: Vec3, centre: Vec3, radius: f64) -> Option<Meets> {
    let (dx, dy, dz) = (p.x - centre.x, p.y - centre.y, p.z - centre.z);
    if !(nonzero(v)
        && in_window(dx)
        && in_window(dy)
        && in_window(dz)
        && vec_in_window(v)
        && in_window(radius))
    {
        return None;
    }
    // v . d: 4, squared 9; |v|^2: 3; |d|^2 - r^2: 6; product 10; difference 11
    let (tx, ty, tz) = (v.x * dx, v.y * dy, v.z * dz);
    let vd = (tx + ty) + tz;
    let vda = (tx.abs() + ty.abs()) + tz.abs();
    let vv = (v.x * v.x + v.y * v.y) + v.z * v.z;
    let dd = (dx * dx + dy * dy) + dz * dz;
    let rr = radius * radius;
    let f = vd * vd - vv * (dd - rr);
    let a = vda * vda + vv * (dd + rr);
    let side = match decide(f, err(11) * a) {
        Some(side) => side,
        None => line_sphere_exact(p, v, centre, radius)?,
    };
    Some(meets(side))
}

fn meets(side: Ordering) -> Meets {
    match side {
        Ordering::Greater => Meets::Twice,
        Ordering::Equal => Meets::Once,
        Ordering::Less => Meets::Never,
    }
}

fn line_sphere_exact(p: Vec3, v: Vec3, centre: Vec3, radius: f64) -> Option<Ordering> {
    let d = x_diff3(p, centre)?;
    let vd = x_dot(&d, v)?;
    let vv = x_norm2(&[vec![v.x], vec![v.y], vec![v.z]])?;
    let g = x_diff(&x_norm2(&d)?, &x_mul(&[radius], &[radius])?)?;
    Some(x_sign(&x_diff(&x_mul(&vd, &vd)?, &x_mul(&vv, &g)?)?))
}

/// How many points the line through `p` along `v` shares with the cylinder about `axis` through
/// `origin` of radius `radius` (direction and axis nonzero, any length): [`Meets::Twice`],
/// [`Meets::Once`] (tangent) or [`Meets::Never`]; a line parallel to the axis meets it
/// [`Meets::Along`] when it lies on it, else [`Meets::Never`]. `None` for a zero direction or
/// axis or an input outside the window.
#[must_use]
pub fn line_cylinder(p: Vec3, v: Vec3, origin: Vec3, axis: Vec3, radius: f64) -> Option<Meets> {
    let (dx, dy, dz) = (p.x - origin.x, p.y - origin.y, p.z - origin.z);
    if !(nonzero(v)
        && nonzero(axis)
        && in_window(dx)
        && in_window(dy)
        && in_window(dz)
        && vec_in_window(v)
        && vec_in_window(axis)
        && in_window(radius))
    {
        return None;
    }
    // gamma = |d|^2 |a|^2 - (d . a)^2 - r^2 |a|^2: |d|^2 5, |a|^2 3, product 9; d . a 4,
    // squared 9; difference 10; r^2 |a|^2 5; gamma 11
    let aa = (axis.x * axis.x + axis.y * axis.y) + axis.z * axis.z;
    let dd = (dx * dx + dy * dy) + dz * dz;
    let (qx, qy, qz) = (dx * axis.x, dy * axis.y, dz * axis.z);
    let da = (qx + qy) + qz;
    let daa = (qx.abs() + qy.abs()) + qz.abs();
    let ddaa = dd * aa;
    let rraa = (radius * radius) * aa;
    let gamma = (ddaa - da * da) - rraa;
    let gamma_a = (ddaa + daa * daa) + rraa;
    if parallel(v, axis)? {
        let side = match decide(gamma, err(11) * gamma_a) {
            Some(side) => side,
            None => line_cylinder_exact(p, v, origin, axis, radius, true)?,
        };
        return Some(if side == Ordering::Equal {
            Meets::Along
        } else {
            Meets::Never
        });
    }
    // b = (v . d)|a|^2 - (d . a)(v . a): v . d 4, times |a|^2 8; v . a 3; (d . a)(v . a) 8;
    // b 9, squared 19; alpha = |v|^2 |a|^2 - (v . a)^2: 7, 7, 8; alpha gamma 20; difference 21
    let (tx, ty, tz) = (v.x * dx, v.y * dy, v.z * dz);
    let vd = (tx + ty) + tz;
    let vda = (tx.abs() + ty.abs()) + tz.abs();
    let (ux, uy, uz) = (v.x * axis.x, v.y * axis.y, v.z * axis.z);
    let va = (ux + uy) + uz;
    let vaa = (ux.abs() + uy.abs()) + uz.abs();
    let b = vd * aa - da * va;
    let ba = vda * aa + daa * vaa;
    let vvaa = ((v.x * v.x + v.y * v.y) + v.z * v.z) * aa;
    let alpha = vvaa - va * va;
    let alpha_a = vvaa + vaa * vaa;
    let f = b * b - alpha * gamma;
    let a = ba * ba + alpha_a * gamma_a;
    let side = match decide(f, err(21) * a) {
        Some(side) => side,
        None => line_cylinder_exact(p, v, origin, axis, radius, false)?,
    };
    Some(meets(side))
}

/// `b^2 - alpha gamma`, or `gamma` alone when `axial`, exactly.
fn line_cylinder_exact(
    p: Vec3,
    v: Vec3,
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    axial: bool,
) -> Option<Ordering> {
    let d = x_diff3(p, origin)?;
    let aa = x_norm2(&[vec![axis.x], vec![axis.y], vec![axis.z]])?;
    let da = x_dot(&d, axis)?;
    let rraa = x_mul(&x_mul(&[radius], &[radius])?, &aa)?;
    let gamma = x_diff(
        &x_diff(&x_mul(&x_norm2(&d)?, &aa)?, &x_mul(&da, &da)?)?,
        &rraa,
    )?;
    if axial {
        return Some(x_sign(&gamma));
    }
    let vd = x_dot(&d, v)?;
    let va = x_dot(&[vec![v.x], vec![v.y], vec![v.z]], axis)?;
    let b = x_diff(&x_mul(&vd, &aa)?, &x_mul(&da, &va)?)?;
    let vv = x_norm2(&[vec![v.x], vec![v.y], vec![v.z]])?;
    let alpha = x_diff(&x_mul(&vv, &aa)?, &x_mul(&va, &va)?)?;
    Some(x_sign(&x_diff(&x_mul(&b, &b)?, &x_mul(&alpha, &gamma)?)?))
}

/// How many points the circle about `centre` with normal `normal` and radius `radius` shares with
/// the plane through `origin` with normal `plane_normal` (normals nonzero, any length):
/// [`Meets::Twice`], [`Meets::Once`] (tangent) or [`Meets::Never`]; a circle in a parallel plane
/// meets it [`Meets::Along`] when it lies in it, else [`Meets::Never`]. `None` for a zero normal
/// or an input outside the window.
#[must_use]
pub fn circle_plane(
    centre: Vec3,
    normal: Vec3,
    radius: f64,
    origin: Vec3,
    plane_normal: Vec3,
) -> Option<Meets> {
    let (n, m) = (plane_normal, normal);
    let (dx, dy, dz) = (
        centre.x - origin.x,
        centre.y - origin.y,
        centre.z - origin.z,
    );
    if !(nonzero(n)
        && nonzero(m)
        && in_window(dx)
        && in_window(dy)
        && in_window(dz)
        && vec_in_window(n)
        && vec_in_window(m)
        && in_window(radius))
    {
        return None;
    }
    if parallel(n, m)? {
        return Some(match plane_side(centre, origin, n)? {
            Ordering::Equal => Meets::Along,
            _ => Meets::Never,
        });
    }
    // g = n . d: 4, squared 9; |m|^2 3; g^2 |m|^2 13; |n|^2 |m|^2 7; (n . m)^2 7; k 8;
    // r^2 k 10; difference 14
    let (tx, ty, tz) = (n.x * dx, n.y * dy, n.z * dz);
    let g = (tx + ty) + tz;
    let ga = (tx.abs() + ty.abs()) + tz.abs();
    let mm = (m.x * m.x + m.y * m.y) + m.z * m.z;
    let nnmm = ((n.x * n.x + n.y * n.y) + n.z * n.z) * mm;
    let (ux, uy, uz) = (n.x * m.x, n.y * m.y, n.z * m.z);
    let nm = (ux + uy) + uz;
    let nma = (ux.abs() + uy.abs()) + uz.abs();
    let rr = radius * radius;
    let f = rr * (nnmm - nm * nm) - (g * g) * mm;
    let a = rr * (nnmm + nma * nma) + (ga * ga) * mm;
    let side = match decide(f, err(14) * a) {
        Some(side) => side,
        None => circle_plane_exact(centre, m, radius, origin, n)?,
    };
    Some(meets(side))
}

fn circle_plane_exact(
    centre: Vec3,
    m: Vec3,
    radius: f64,
    origin: Vec3,
    n: Vec3,
) -> Option<Ordering> {
    let g = x_dot(&x_diff3(centre, origin)?, n)?;
    let mv = [vec![m.x], vec![m.y], vec![m.z]];
    let nv = [vec![n.x], vec![n.y], vec![n.z]];
    let mm = x_norm2(&mv)?;
    let nm = x_dot(&nv, m)?;
    let k = x_diff(&x_mul(&x_norm2(&nv)?, &mm)?, &x_mul(&nm, &nm)?)?;
    let rrk = x_mul(&x_mul(&[radius], &[radius])?, &k)?;
    Some(x_sign(&x_diff(&rrk, &x_mul(&x_mul(&g, &g)?, &mm)?)?))
}

#[cfg(test)]
#[path = "analytic_contact_tests.rs"]
mod tests;

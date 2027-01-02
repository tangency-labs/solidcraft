//! The exact surface of a constant round whose spine is a plane conic (opt-in, not
//! upstream): the spine as rational quadratic segments lying on both offsets, the contacts
//! and the ball's arc between them as Bernstein polynomials in the spine's parameter, and
//! the round as the rational B-spline surface they make.
//!
//! The nodal quartic of two offsets touching at one point is swept the same way, as
//! rational quartic segments.
//!
//! Not in the pinned upstream: the SolidCraft fork's `source/SMLib/src/SmFilletExact.cpp`
//! and `source/SMLib/inc/SmFilletSolver.h` (tangency-labs/smlib@0061c41, with the conic-pair
//! dispatch of tangency-labs/smlib@1b5f1e7 and the nodal quartic and conic span direction
//! of tangency-labs/smlib@dda3b5d), behind
//! [`UpstreamFixes::fillet_exact_round_classes`](crate::kernel::UpstreamFixes::fillet_exact_round_classes)
//! (WR-669).
//!
//! | Rust                                   | Fork                                              |
//! |----------------------------------------|---------------------------------------------------|
//! | `spine_geom::calc_rational_spine_fillet_geom` | `SmFilletSolver::CalcRationalSpineFilletGeom`     |
//! | `Poly`, `VPoly`, `Segment` (private)   | `sm_Poly`, `sm_VPoly`, `sm_Segment`               |
//! | `binom`, `elevate`, `mul`, `add`, `scale`, `eval`, `split` (private) | `sm_Binom`, `sm_Elevate`, `sm_Mul`, `sm_Add`, `sm_Scale`, `sm_Eval`, `sm_Split` |
//! | `v_const`, `v_add`, `v_mul`, `v_scale`, `dot`, `dot_const`, `v_eval` (private) | `sm_VConst`, `sm_VAdd`, `sm_VMul`, `sm_VScale`, `sm_Dot`, `sm_DotConst`, `sm_VEval` |
//! | `Contact`, `contact_of` (private)      | `sm_Contact`, `sm_ContactOf`                      |
//! | `round_rows` (private)                 | `sm_RoundRows`                                    |
//! | `ConicKind`, `Conic`, `plane_section`, `conic_point`, `conic_param`, `conic_segment` (private) | `sm_ConicKind`, `sm_Conic`, `sm_PlaneSection`, `sm_ConicPoint`, `sm_ConicParam`, `sm_ConicSegment` |
//! | `nodal_quartic`, `NodalArc` (private)  | `sm_NodalQuartic` (its out-params)                |
//! | `bil` (private)                       | `sm_NodalQuartic`'s `bil` lambda                  |
//!
//! Failures (#15034): [`BlendFailure::SectionNotConic`],
//! [`BlendFailure::NodalArcUnavailable`], [`BlendFailure::CurveProjectionEmpty`],
//! [`BlendFailure::RationalWeightsUnavailable`] and
//! [`BlendFailure::RationalRoundOutOfTolerance`] carry their measurements;
//! [`BlendFailure::InputMissing`] names caller inputs. Defects explain a zero nodal
//! gradient excluded by classification, the
//! rejection of a pure cross-term tangent cone with two real branches, or a successful
//! order-1 evaluation missing its promised derivative. Impossible checks are deleted:
//! branch choices have two values, builders supply nonempty positive-degree rows,
//! segment spans iterate consecutive knots, and the two rails are built as an array.
//!
//! Deviations:
//! - **A chamfer's two offsets (not the fork, #2950).** `round_rows` takes the spine's offset
//!   from each face: the fork takes one, so an unequal chamfer's rail missed its face.
//! - **Out-params.** `sm_NodalQuartic` returns its construction and branch tangents.
//!   The polynomial helpers return their results; `sm_RoundRows` returns
//!   its rows.
//! - **Storing.** The surface, rails and spine are built first and stored together; the
//!   fork stores the surface and rails before it builds the spine, so a failure of the
//!   spine's `CreateCanonical` leaves them stored before the error propagates (the
//!   fillet operation fails either way).
//! - **Segment count bounded.** A non-finite span, or one needing more than
//!   [`MAX_SPINE_SEGMENTS`] segments, is `SM_ERR` (the fork's `ULONG` conversion of a
//!   non-finite count is undefined and a huge one exhausts memory); geometry never gets
//!   near it (a hyperbola's parameter is an `asinh`).
//! - **Where the edge's middle lies on an ellipse (not the fork's, #18824).** The spine
//!   runs from the trace's first centre to its last the way round an ellipse that passes the
//!   edge's middle. The fork read the middle off the ellipse by its angle about the
//!   ellipse's centre, in the ellipse's plane; here it is read by its angle round the
//!   cylinder's or cone's axis (`ellipse_param_about_axis`), which the edge and the spine
//!   share. A chamfer whose ball nearly fills a 1 mm round has a spine ellipse 0.07 mm
//!   across, its plane 0.97 mm off the edge along a tilted axis: the fork's reading put the
//!   middle outside the short arc, and the round ran the long way round, its rails off
//!   their faces.
//! - No recursion: the weight-positivity halving is the fork's work list (left half
//!   first), at most 6 levels deep, as the fork bounds it.
//! - **Halved where the net zigzags (not the fork, #40911).** The fork halves a segment only
//!   for a weight that is not positive; a round whose net then doubles back on itself is
//!   built again with the segments that do so halved as well, and with the ball's arc halved
//!   where that is not enough.
//! - **Nodal arithmetic.** The nodal quartic is constructed directly in Bernstein form
//!   on each segment, from the cone direction's symmetric bilinear polar form. Its
//!   homogeneous quartic is never expanded in powers and converted back: that lost
//!   precision by cancellation near the last end. This changes its numerics for
//!   correctness; the rational construction and its degree are unchanged.
//! - **Conic arithmetic.** The quadric is restricted in the cutting plane's local
//!   principal frame. Its coefficients and centred constant follow directly from
//!   the rotational quadratic form, avoiding cancellation on shallow cones.

use crate::math::det;
use std::collections::VecDeque;

#[cfg(test)]
use crate::blend::fillet_exact::class::BlendSpine;
use crate::blend::fillet_exact::class::{BlendQuadric, ExactBlend, QuadricKind};
use crate::curve::curve::Curve;
use crate::error::blend::{BlendFailure, NodalArc as NodalArcReason, SectionShape, WeightStep};
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
#[cfg(test)]
use crate::math::PI;
use crate::math::{max2, min2, Point3, Vec3, BIG_DOUBLE, EFF_ZERO};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_surface::{
    BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData, SurfParamType,
};
use crate::surface::surface::assert_valid::{control_line_turns_back, fails_net_fold_test};
use crate::surface::surface::{Surface, SurfaceKind};

/// The operation this module's failures name.
pub const OP: &str = "blend::fillet_exact::rational";

/// The most spine segments a conic is cut into before the weights are made positive.
pub const MAX_SPINE_SEGMENTS: f64 = 1.0e5;

/// The most times a spine segment is halved to make its weights positive (the fork's bound).
const MAX_HALVINGS: u32 = 6;

/// `sm_Poly`: a polynomial by its Bernstein coefficients on `[0, 1]`.
type Poly = Vec<f64>;

/// `sm_VPoly`: three polynomials, a vector's coordinates.
#[derive(Debug, Clone, Default)]
pub(crate) struct VPoly {
    a: [Poly; 3],
}

/// `sm_Segment`: a rational Bezier segment, homogeneous `(M, w)`.
#[derive(Debug, Clone, Default)]
pub struct Segment {
    m: VPoly,
    w: Poly,
}

/// Coefficient `i` (the fork's `[i]`, always in range where it reads).
fn at(p: &[f64], i: usize) -> f64 {
    p.get(i).copied().unwrap_or(0.0)
}

/// Sets coefficient `i` (the fork's `[i] =`).
fn put(p: &mut [f64], i: usize, v: f64) {
    if let Some(x) = p.get_mut(i) {
        *x = v;
    }
}

/// `x > 0.0` (`!positive` is the fork's `!( x > 0.0 )`, true for NaN).
pub fn positive(x: f64) -> bool {
    x.partial_cmp(&0.0) == Some(std::cmp::Ordering::Greater)
}

/// The degree of `p` (`size() - 1`, `0` for none).
fn degree(p: &[f64]) -> usize {
    p.len().saturating_sub(1)
}

/// `sm_Binom`.
fn binom(n: usize, k: usize) -> f64 {
    let mut d = 1.0;
    for i in 1..=k {
        // n - k + i as the fork's int arithmetic (k <= n here)
        let f = (n + i).saturating_sub(k) as f64;
        d = d * f / i as f64;
    }
    d
}

/// `sm_Elevate`: `p` degree-elevated to `to`.
fn elevate(p: &[f64], to: usize) -> Poly {
    let mut sp: Poly = p.to_vec();
    while !sp.is_empty() && degree(&sp) < to {
        let n = degree(&sp);
        let mut q = vec![0.0; n + 2];
        put(&mut q, 0, at(&sp, 0));
        put(&mut q, n + 1, at(&sp, n));
        for i in 1..=n {
            let f = i as f64 / (n + 1) as f64;
            put(&mut q, i, f * at(&sp, i - 1) + (1.0 - f) * at(&sp, i));
        }
        sp = q;
    }
    sp
}

/// `sm_Mul`.
fn mul(a: &[f64], b: &[f64]) -> Poly {
    let (m, n) = (degree(a), degree(b));
    let mut c = vec![0.0; m + n + 1];
    for (i, &ai) in a.iter().enumerate() {
        for (j, &bj) in b.iter().enumerate() {
            if let Some(cij) = c.get_mut(i + j) {
                *cij += binom(m, i) * binom(n, j) / binom(m + n, i + j) * ai * bj;
            }
        }
    }
    c
}

/// `sm_Add(crA, crB, dB)`: `a + db b`.
fn add(a: &[f64], b: &[f64], db: f64) -> Poly {
    let n = a.len().max(b.len()).saturating_sub(1);
    let mut sa = elevate(a, n);
    let sb = elevate(b, n);
    for (x, &y) in sa.iter_mut().zip(sb.iter()) {
        *x += db * y;
    }
    sa
}

/// `sm_Scale`.
fn scale(a: &[f64], d: f64) -> Poly {
    a.iter().map(|&x| x * d).collect()
}

/// `sm_Eval`: de Casteljau at `t`.
fn eval(p: &[f64], t: f64) -> f64 {
    let mut s: Poly = p.to_vec();
    let len = s.len();
    for k in 1..len {
        for i in 0..len - k {
            let v = (1.0 - t) * at(&s, i) + t * at(&s, i + 1);
            put(&mut s, i, v);
        }
    }
    at(&s, 0)
}

/// `sm_Split`: the halves of a polynomial (de Casteljau at 1/2).
fn split(p: &[f64]) -> (Poly, Poly) {
    let n = p.len();
    let mut s: Poly = p.to_vec();
    let mut l = vec![0.0; n];
    let mut r = vec![0.0; n];
    if n == 0 {
        return (l, r);
    }
    put(&mut l, 0, at(&s, 0));
    put(&mut r, n - 1, at(&s, n - 1));
    for k in 1..n {
        for i in 0..n - k {
            let v = 0.5 * (at(&s, i) + at(&s, i + 1));
            put(&mut s, i, v);
        }
        put(&mut l, k, at(&s, 0));
        put(&mut r, n - 1 - k, at(&s, n - 1 - k));
    }
    (l, r)
}

/// `sm_Const`.
fn konst(d: f64) -> Poly {
    vec![d]
}

/// `sm_VConst`.
fn v_const(v: Vec3) -> VPoly {
    VPoly {
        a: [konst(v.x), konst(v.y), konst(v.z)],
    }
}

/// `sm_VAdd(crA, crB, dB)`.
fn v_add(a: &VPoly, b: &VPoly, db: f64) -> VPoly {
    let [a0, a1, a2] = &a.a;
    let [b0, b1, b2] = &b.a;
    VPoly {
        a: [add(a0, b0, db), add(a1, b1, db), add(a2, b2, db)],
    }
}

/// `sm_VMul`.
fn v_mul(a: &VPoly, b: &[f64]) -> VPoly {
    let [a0, a1, a2] = &a.a;
    VPoly {
        a: [mul(a0, b), mul(a1, b), mul(a2, b)],
    }
}

/// `sm_VScale`.
fn v_scale(a: &VPoly, d: f64) -> VPoly {
    let [a0, a1, a2] = &a.a;
    VPoly {
        a: [scale(a0, d), scale(a1, d), scale(a2, d)],
    }
}

/// `sm_Dot`.
pub(crate) fn dot(a: &VPoly, b: &VPoly) -> Poly {
    let [a0, a1, a2] = &a.a;
    let [b0, b1, b2] = &b.a;
    add(&add(&mul(a0, b0), &mul(a1, b1), 1.0), &mul(a2, b2), 1.0)
}

/// `sm_DotConst`.
fn dot_const(a: &VPoly, v: Vec3) -> Poly {
    let [a0, a1, a2] = &a.a;
    add(
        &add(&scale(a0, v.x), &scale(a1, v.y), 1.0),
        &scale(a2, v.z),
        1.0,
    )
}

/// `sm_VEval`.
fn v_eval(a: &VPoly, t: f64) -> Point3 {
    let [a0, a1, a2] = &a.a;
    Point3::new(eval(a0, t), eval(a1, t), eval(a2, t))
}

/// `sm_Contact`: the contact of the ball with one face along a spine segment, the unit
/// direction from the centre to it `E / D`. `bw`: `D` is the spine's own weight (or 1).
#[derive(Debug, Clone)]
struct Contact {
    e: VPoly,
    d: Poly,
    bw: bool,
    plane: bool,
}

/// `sm_ContactOf(crO, dContact, crS)`.
fn contact_of(o: &BlendQuadric, contact: f64, s: &Segment) -> Contact {
    let ds = contact * o.side;
    // V = M - p w
    let v = v_add(&s.m, &v_mul(&v_const(o.point), &s.w), -1.0);
    match o.kind {
        QuadricKind::Plane => Contact {
            e: v_const(o.dir * contact),
            d: konst(1.0),
            bw: true,
            plane: true,
        },
        QuadricKind::Sphere => Contact {
            e: v_scale(&v, ds / o.radius),
            d: s.w.clone(),
            bw: true,
            plane: false,
        },
        QuadricKind::Cylinder => {
            let h = dot_const(&v, o.dir);
            let r = v_add(&v, &v_mul(&v_const(o.dir), &h), -1.0);
            Contact {
                e: v_scale(&r, ds / o.radius),
                d: s.w.clone(),
                bw: true,
                plane: false,
            }
        }
        // SM_BQ_CONE (the fork's default): n = ((V - H d) cos^2 a - H d sin^2 a) / (H sin a)
        _ => {
            let (c, sn) = (det::cos(o.angle), det::sin(o.angle));
            let h = dot_const(&v, o.dir);
            let r = v_add(&v, &v_mul(&v_const(o.dir), &h), -1.0);
            let n = v_add(&v_scale(&r, c * c), &v_mul(&v_const(o.dir), &h), -sn * sn);
            Contact {
                e: v_scale(&n, ds),
                d: scale(&h, sn),
                bw: false,
                plane: false,
            }
        }
    }
}

/// `sm_RoundRows(crA, crB, crS, dR, bArc, rX, rW)`: the homogeneous rows `(X, W)` of the
/// round over one spine segment from contact `a` to contact `b`: three for the ball's arc
/// (the rational quadratic through the meeting point of its end tangents, weights
/// `2 G L`, `G L`, `Da Db L` with `G = Da Db (1 + cos)`), two for a chamfer's line. Face
/// `a` is a plane, sphere or cylinder when either is. `radii` are the spine's offsets from
/// `a` and `b`: the ball's radius twice for an arc; a chamfer's two (the fork takes one).
fn round_rows(
    a: &Contact,
    b: &Contact,
    s: &Segment,
    radii: [f64; 2],
    arc: bool,
) -> (Vec<VPoly>, Vec<Poly>) {
    let [ra, rb] = radii;
    let mut rx = Vec::new();
    let mut rw = Vec::new();
    // contact numerators: A over w (bW) or w Da
    let num = |c: &Contact, r: f64| {
        if c.plane {
            v_add(&s.m, &v_mul(&c.e, &s.w), r)
        } else if c.bw {
            v_add(&s.m, &c.e, r)
        } else {
            v_add(&v_mul(&s.m, &c.d), &v_mul(&c.e, &s.w), r)
        }
    };
    let na = num(a, ra);
    let nb = num(b, rb);
    if !arc {
        // a chamfer: the line from contact to contact, each row over its own denominator
        rx.push(na);
        rw.push(if a.bw { s.w.clone() } else { mul(&s.w, &a.d) });
        rx.push(nb);
        rw.push(if b.bw { s.w.clone() } else { mul(&s.w, &b.d) });
        return (rx, rw);
    }
    let dadb = mul(&a.d, &b.d);
    let g = add(&dadb, &dot(&a.e, &b.e), 1.0);
    // r w (Ea Db + Eb Da), the middle row's offset from G M
    let mid = v_mul(
        &v_add(&v_mul(&a.e, &b.d), &v_mul(&b.e, &a.d), 1.0),
        &scale(&s.w, ra),
    );
    if a.bw {
        // L = w
        rx.push(v_scale(&v_mul(&na, &g), 2.0));
        rw.push(scale(&mul(&g, &s.w), 2.0));
        rx.push(v_add(&v_mul(&s.m, &g), &mid, 1.0));
        rw.push(mul(&g, &s.w));
        if b.bw {
            rx.push(v_mul(&nb, &dadb));
        } else {
            rx.push(v_mul(&nb, &a.d));
        }
        rw.push(mul(&dadb, &s.w));
    } else {
        // both cones: L = w Da
        rx.push(v_scale(&v_mul(&na, &g), 2.0));
        rw.push(scale(&mul(&mul(&g, &s.w), &a.d), 2.0));
        rx.push(v_mul(&v_add(&v_mul(&s.m, &g), &mid, 1.0), &a.d));
        rw.push(mul(&mul(&g, &s.w), &a.d));
        let da2 = mul(&a.d, &a.d);
        rx.push(v_mul(&nb, &da2));
        rw.push(mul(&mul(&da2, &b.d), &s.w));
    }
    (rx, rw)
}

/// `sm_ConicKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConicKind {
    /// `C + cos t A1 + sin t A2`.
    Ellipse,
    /// `C + s (cosh t A1 + sinh t A2)` on the branch `s`.
    Hyperbola,
    /// `C + t A2 + t^2 A1`.
    Parabola,
}

/// `sm_Conic`: ellipse `C + cos t A1 + sin t A2`, hyperbola `C + s (cosh t A1 + sinh t A2)`
/// on the branch `s = +-1`, parabola `C + t A2 + t^2 A1`.
#[derive(Debug, Clone, Copy)]
pub struct Conic {
    /// Which conic.
    pub kind: ConicKind,
    /// The centre `C` (a parabola's vertex).
    pub c: Point3,
    /// The axis `A1`.
    pub a1: Vec3,
    a2: Vec3,
    /// A hyperbola's branch `s = +-1`.
    pub branch: f64,
}

/// `sm_PlaneSection(crPoint, crNormal, crQ, rConic)`: the conic in which the plane through
/// `point` with unit `normal` meets the quadric `q`.
///
/// In the principal frame, with `p = q.point - point`, the restriction is
/// `R (x-pu)^2 + L (y-pv)^2 - 2 B pn (y-pv) + N pn^2 - k0`.
/// Here `L = R t² + H s²`, `B = (H-R) st`, `N = R s² + H t²`,
/// and `s²+t² = 1`. Thus `L N - B² = R H`: completing the square gives
/// the centred constant `R H pn²/L - k0` directly, without a matrix eigensolve.
///
/// # Errors
///
/// As [`plane_section_near`].
pub fn plane_section(point: Point3, normal: Vec3, q: &BlendQuadric) -> Result<Conic> {
    plane_section_near(point, normal, q, point)
}

/// The frame a plane's section of a rotational quadric is diagonal in, and the section's
/// coefficients in it, shared by [`plane_section_near`] and [`AnchoredSection`].
#[derive(Debug, Clone, Copy)]
struct SectionFrame {
    /// The plane's unit normal.
    normal: Vec3,
    /// The principal direction square to the quadric's axis.
    u: Vec3,
    /// The principal direction in the plane of the axis and the normal.
    v: Vec3,
    /// The radial coefficient R.
    radial: f64,
    /// The axial coefficient H.
    axial: f64,
    /// The quadric's constant.
    k0: f64,
    /// The axis along `v`.
    s: f64,
    /// The axis along the normal.
    t: f64,
    /// The coefficient along `u`, R.
    l0: f64,
    /// The coefficient along `v`, `R t^2 + H s^2`.
    l1: f64,
    /// The cross term `(H - R) s t`.
    coupling: f64,
}

/// The [`SectionFrame`] of the plane with `normal` through `q`.
///
/// # Errors
///
/// [`BlendFailure::SectionNotConic`] for a quadric without a rotational form; unitisation
/// errors on degenerate directions.
#[allow(clippy::many_single_char_names)]
fn section_frame(normal: Vec3, q: &BlendQuadric) -> Result<SectionFrame> {
    // A rotational quadric has radial coefficient R and axial coefficient H.
    // Use the cutting plane's principal directions: u perpendicular to the
    // quadric's axis, v in the plane containing that axis and the plane normal.
    // Its restriction is diagonal in this frame, even on a shallow cone.
    let normal = normal.unitize()?;
    let (axis, radial, axial, k0) = match q.kind {
        QuadricKind::Sphere => (normal, 1.0, 1.0, q.radius * q.radius),
        QuadricKind::Cylinder => (q.dir.unitize()?, 1.0, 0.0, q.radius * q.radius),
        QuadricKind::Cone => {
            let (sin, cos) = det::sin_cos(q.angle);
            (q.dir.unitize()?, cos * cos, -sin * sin, 0.0)
        }
        _ => {
            return Err(SolidError::blend(
                OP,
                BlendFailure::SectionNotConic {
                    reason: SectionShape::NoQuadraticForm,
                    quadratic_scale: 0.0,
                    discriminant: None,
                    centered_value: None,
                },
            ))
        }
    };
    // The principal direction u is square to the axis and in the plane. It is built from
    // the axis's in-plane part `axis - (axis . n) n`, not from `n x axis`. Either has an
    // absolute rounding error of about 1e-16, so a part of length l has its direction to
    // 1e-16 / l. But u = -(part / l) x n is square to the part up to 1e-16 whatever l is
    // (the part's own error is along the part's perpendicular, which u is not), and the
    // section's coefficients assume `axis . u = 0`. Reading u from `n x axis` instead left
    // `axis . u` at 1e-16 / l: a plane square to the axis up to rounding gave an arbitrary u
    // and a different conic. Below `EFF_ZERO` the part is rounding noise: the plane is square
    // to the axis, any in-plane direction is principal (a circle), and u is chosen from the
    // plane alone. The section is then the circle of the axis taken square to the plane, off
    // by at most `EFF_ZERO` times the distance to the quadric's point, which the exact checks
    // of the round refuse where it matters.
    let in_plane = axis - normal * axis.dot(normal);
    let u = match in_plane.length_and_unit() {
        Some((length, direction)) if length > EFF_ZERO => (direction * -1.0).cross(normal),
        _ => {
            // A plane square to the axis cuts a circle: either in-plane direction
            // is principal. Choose the coordinate least aligned with its normal.
            let seed = if normal.x.abs() <= normal.y.abs() && normal.x.abs() <= normal.z.abs() {
                Vec3::new(1.0, 0.0, 0.0)
            } else if normal.y.abs() <= normal.z.abs() {
                Vec3::new(0.0, 1.0, 0.0)
            } else {
                Vec3::new(0.0, 0.0, 1.0)
            };
            normal.cross(seed)
        }
    }
    .unitize()?;
    let v = normal.cross(u).unitize()?;
    let (s, t) = (axis.dot(v), axis.dot(normal));
    let (l0, l1) = (radial, radial * t * t + axial * s * s);
    let coupling = (axial - radial) * s * t;
    Ok(SectionFrame {
        normal,
        u,
        v,
        radial,
        axial,
        k0,
        s,
        t,
        l0,
        l1,
        coupling,
    })
}

/// [`plane_section`] anchored near `near`: when `L` is below `EFF_ZERO * dscale` (a
/// near-parabolic section, e.g. a shallow cone cut parallel to a generator), the small-`L`
/// linearization expands `(y - pv)^2` around `near` projected onto the plane instead of
/// around `point`, so the dropped `L y^2` remainder stays local to `near` and does not depend
/// on where `point` lies in the plane (#25714).
///
/// # Errors
///
/// [`BlendFailure::SectionNotConic`] when the plane and quadric do not meet in a conic, or
/// unitisation errors on degenerate directions.
#[allow(clippy::many_single_char_names)]
pub fn plane_section_near(
    point: Point3,
    normal: Vec3,
    q: &BlendQuadric,
    near: Point3,
) -> Result<Conic> {
    let SectionFrame {
        normal,
        u,
        v,
        radial,
        axial,
        k0,
        s,
        t,
        l0,
        l1,
        coupling,
    } = section_frame(normal, q)?;
    let p = q.point - point;
    let (pu, pv, pn) = (p.dot(u), p.dot(v), p.dot(normal));
    let dscale = max2(l0.abs(), l1.abs());
    if dscale <= 0.0 || l0 <= EFF_ZERO * dscale {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionNotConic {
                reason: SectionShape::NoQuadraticForm,
                quadratic_scale: dscale,
                discriminant: None,
                centered_value: None,
            },
        ));
    }
    if l1.abs() <= EFF_ZERO * dscale {
        // Project `near` onto the plane so the small-l1 linearization expands
        // `(y - pv)^2 = y^2 - 2 pv y + pv^2` locally around `near`: this keeps the
        // constant (l1 pv^2) and linear (-2 l1 pv y) terms for a distant cone apex (#25714)
        // while keeping the dropped remainder `l1 y^2` local to `near` and invariant to
        // sliding `point` along the plane.
        let anchor = near - normal * (near - point).dot(normal);
        let p = q.point - anchor;
        let (pu, pv, pn) = (p.dot(u), p.dot(v), p.dot(normal));
        let linear = coupling * pn;
        // `linear` is a length (a dimensionless coefficient times `pn`), `dscale` a
        // dimensionless one. The rounding of `linear` is that of `coupling * pn`, so the
        // bound is relative to `pn` and the quadric's radius, not to where `point` lies
        // within the plane (`pu`, `pv`): sliding it along the plane leaves the section,
        // and so its kind, unchanged.
        let extent = max2(pn.abs(), k0.sqrt());
        if linear.abs() <= EFF_ZERO * dscale * extent {
            // R x^2 + (N pn^2 - k0) = 0: no real roots, or one/two lines.
            let constant = (radial * s * s + axial * t * t) * pn * pn - k0;
            let discriminant = -4.0 * radial * constant;
            return Err(SolidError::blend(
                OP,
                BlendFailure::SectionNotConic {
                    reason: if discriminant < 0.0 {
                        SectionShape::Empty
                    } else {
                        SectionShape::Lines
                    },
                    quadratic_scale: dscale,
                    discriminant: Some(discriminant),
                    centered_value: None,
                },
            ));
        }
        let l1_pv = if l1 == 0.0 { 0.0 } else { l1 * pv };
        let (linear_eff, l1_pv_sq) = if (linear + l1_pv).abs() > 0.5 * linear.abs() {
            (linear + l1_pv, l1_pv * pv)
        } else {
            (linear, 0.0)
        };
        let normal_coefficient = radial * s * s + axial * t * t;
        let vertex = pv + (normal_coefficient * pn * pn - k0 - l1_pv_sq) / (2.0 * linear_eff);
        return Ok(Conic {
            kind: ConicKind::Parabola,
            c: anchor + u * pu + v * vertex,
            a1: v * (radial / (2.0 * linear_eff)),
            a2: u,
            branch: 1.0,
        });
    }
    let c = point + u * pu + v * (pv + coupling * pn / l1);
    // The Schur complement of the v coefficient is R H / l1. Read the
    // centred constant from it, without subtracting squared apex coordinates
    // or subtracting the distant centre from the apex in world coordinates.
    let q0 = radial * axial * pn * pn / l1 - k0;
    let (d0, d1) = (-q0 / l0, -q0 / l1);
    let (kind, a1, a2) = if d0 > 0.0 && d1 > 0.0 {
        (ConicKind::Ellipse, u * d0.sqrt(), v * d1.sqrt())
    } else if d0 > 0.0 {
        (ConicKind::Hyperbola, u * d0.sqrt(), v * (-d1).sqrt())
    } else if d1 > 0.0 {
        (ConicKind::Hyperbola, v * d1.sqrt(), u * (-d0).sqrt())
    } else {
        // At q0 = 0 a definite form is a point; an indefinite form is two lines.
        let reason = if q0 == 0.0 {
            if (l0 > 0.0) == (l1 > 0.0) {
                SectionShape::Point
            } else {
                SectionShape::Lines
            }
        } else {
            SectionShape::Empty
        };
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionNotConic {
                reason,
                quadratic_scale: dscale,
                discriminant: None,
                centered_value: Some(q0),
            },
        ));
    };
    Ok(Conic {
        kind,
        c,
        a1,
        a2,
        branch: 1.0,
    })
}

/// `sm_ConicPoint`.
pub fn conic_point(k: &Conic, t: f64) -> Point3 {
    match k.kind {
        ConicKind::Ellipse => k.c + k.a1 * det::cos(t) + k.a2 * det::sin(t),
        ConicKind::Hyperbola => k.c + (k.a1 * det::cosh(t) + k.a2 * det::sinh(t)) * k.branch,
        ConicKind::Parabola => k.c + k.a2 * t + k.a1 * (t * t),
    }
}

/// `sm_ConicParam`: the conic's parameter of a point on it (or near it).
pub fn conic_param(k: &Conic, x: Point3) -> f64 {
    let d = x - k.c;
    let px = d.dot(k.a1) / k.a1.dot(k.a1);
    let py = d.dot(k.a2) / k.a2.dot(k.a2);
    match k.kind {
        ConicKind::Ellipse => det::atan2(py, px),
        ConicKind::Hyperbola => det::asinh(py * k.branch),
        ConicKind::Parabola => py,
    }
}

/// The parameter of an ellipse `k` on the plane through `at` with unit normal `normal`, a
/// section of `q`, the offset of `face`, that `x` stands at round `q`'s axis: `x` moved
/// along a cylinder's or cone's axis onto the plane, and the conic's point on the half-line
/// to it from where the axis crosses the plane (both keep the angle about the axis, which
/// the conic's points, the faces' and their edges' share). A cylinder offset past its axis
/// (a ball larger than a convex face's radius) lies the other way round it, its `side`
/// turned: there the ball's centre is half a turn from its contact, and `x` is read on the
/// half-line the other way. Not the fork's, which read `x` off the conic about
/// its centre: a point of the edge, far from a small conic against its size, reads there at
/// an angle that has nothing to do with where it lies round the axis. Of another quadric,
/// and of an axis along the plane, `x` is read about the conic's centre
/// ([`conic_param`]).
///
/// # Errors
/// [`BlendFailure::ExactBlendAxisCannotPlaceEdge`], a check of the caller's input with status
/// `SM_ERR`, when the half-line has no direction (`x` on the axis) or does not cross the
/// conic ahead of the axis (the axis crosses the plane outside it, which a plane section of
/// the axis's own cylinder or cone never does): the exact blend given is then not the one of
/// the edge, the way round is unknown, and is not read about the conic's centre instead.
pub fn ellipse_param_about_axis(
    k: &Conic,
    at: Point3,
    normal: Vec3,
    q: &BlendQuadric,
    face: &BlendQuadric,
    x: Point3,
) -> Result<f64> {
    let along = q.dir.dot(normal);
    if !matches!(q.kind, QuadricKind::Cylinder | QuadricKind::Cone) || along.abs() <= EFF_ZERO {
        return Ok(conic_param(k, x));
    }
    let axis_at = q.point + q.dir * ((at - q.point).dot(normal) / along);
    let moved = x - q.dir * ((x - at).dot(normal) / along);
    // in the ellipse's own coordinates, where it is the unit circle
    let coords = |p: Point3| {
        let d = p - k.c;
        (d.dot(k.a1) / k.a1.dot(k.a1), d.dot(k.a2) / k.a2.dot(k.a2))
    };
    let (a0, a1) = coords(axis_at);
    let (m0, m1) = coords(moved);
    let turned = q.kind == QuadricKind::Cylinder
        && face.kind == QuadricKind::Cylinder
        && q.side != face.side;
    let way = if turned { -1.0 } else { 1.0 };
    let (w0, w1) = (way * (m0 - a0), way * (m1 - a1));
    let ww = w0 * w0 + w1 * w1;
    let aw = a0 * w0 + a1 * w1;
    let disc = aw * aw - ww * (a0 * a0 + a1 * a1 - 1.0);
    // in the conic's unit-circle coordinates, a half-line shorter than the kernel's zero
    // has no direction
    let length = ww.sqrt();
    if length <= EFF_ZERO || disc < 0.0 {
        return Err(SolidError::blend(
            OP,
            BlendFailure::ExactBlendAxisCannotPlaceEdge {
                length,
                discriminant: disc,
                crossing: None,
            },
        ));
    }
    // the half-line's own crossing, ahead of the axis
    let mu = (disc.sqrt() - aw) / ww;
    if !positive(mu) {
        return Err(SolidError::blend(
            OP,
            BlendFailure::ExactBlendAxisCannotPlaceEdge {
                length,
                discriminant: disc,
                crossing: Some(mu),
            },
        ));
    }
    Ok(det::atan2(a1 + mu * w1, a0 + mu * w0))
}

/// `sm_ConicSegment`: one rational quadratic segment of the conic from `t0` to `t1`.
pub fn conic_segment(k: &Conic, t0: f64, t1: f64) -> Segment {
    let p0 = conic_point(k, t0);
    let p2 = conic_point(k, t1);
    let tm = 0.5 * (t0 + t1);
    let h = 0.5 * (t1 - t0);
    let mut w = 1.0;
    let p1 = match k.kind {
        ConicKind::Ellipse => {
            w = det::cos(h);
            k.c + (k.a1 * det::cos(tm) + k.a2 * det::sin(tm)) * (1.0 / w)
        }
        ConicKind::Hyperbola => {
            w = det::cosh(h);
            k.c + (k.a1 * det::cosh(tm) + k.a2 * det::sinh(tm)) * (k.branch / w)
        }
        // P(t0) + (t1 - t0)/2 P'(t0)
        ConicKind::Parabola => p0 + (k.a2 + k.a1 * (2.0 * t0)) * h,
    };
    let ap = [p0, p1 * w, p2];
    Segment {
        m: VPoly {
            a: [
                ap.iter().map(|p| p.x).collect(),
                ap.iter().map(|p| p.y).collect(),
                ap.iter().map(|p| p.z).collect(),
            ],
        },
        w: vec![1.0, w, 1.0],
    }
}

/// How far a central conic's spine segments may be from their own size before they are built
/// from an [`AnchoredSection`] instead (#28718): [`Conic::construction_ratio`] above it.
///
/// Built about the centre, a segment's points carry rounding at the conic's size, `ratio`
/// times the spine's, while the exact check of the spine on the faces' offsets allows rounding
/// at the spine's size. Measured on a cone cut near a generator (the test
/// `a_plane_all_but_parallel_to_a_cones_generator_has_segments_the_exact_check_accepts`), they
/// use 0.10 of the check at ratio 4, 0.30 at 14 and 0.33 at 40, and fail from about 130; the
/// anchored segments use at most 0.05 at every ratio. At 16 the central segments that stay
/// keep two thirds of the check in hand, and every conic round of the fillet suites, ratio
/// 6.4 at most, keeps the segments it had.
pub const ANCHOR_RATIO: f64 = 16.0;

impl Conic {
    /// The size of the conic's construction against `size`, the size of the spine built from
    /// it (the largest coordinate size of its points): `(|C| + |A1| + |A2|) / size`, the
    /// rounding of its points against what the spine's own coordinates carry (see
    /// [`ANCHOR_RATIO`]).
    #[must_use]
    pub fn construction_ratio(&self, size: f64) -> f64 {
        ((self.c - Point3::ZERO).length() + self.a1.length() + self.a2.length()) / size
    }
}

/// A plane's section of a rotational quadric written about an anchor in the plane (#28718),
/// for a central conic whose centre lies far from the spine built from it: in the plane's
/// principal frame `(u, v)` of [`plane_section_near`], its origin at the anchor and the
/// quadric's point at `(pu, pv, pn)` from it,
/// `F(x, y) = R (x - pu)^2 + L (y - pv)^2 - 2 B pn (y - pv) + N pn^2 - k0`.
/// Its coefficients are of the size of the quadric's point from the anchor, not of the conic's
/// centre (`B pn / L` away, unbounded as `L` goes to 0), so points solved on it are rounded at
/// the spine's size. The same conic as [`plane_section_near`]'s, the same equation expanded
/// about another point.
#[derive(Debug, Clone, Copy)]
pub struct AnchoredSection {
    anchor: Point3,
    u: Vec3,
    v: Vec3,
    radial: f64,
    l1: f64,
    /// `B pn`.
    linear: f64,
    pu: f64,
    pv: f64,
    /// `N pn^2 - k0`.
    constant: f64,
}

impl AnchoredSection {
    /// The section of `q` by the plane through `point` with `normal`, anchored at `near`
    /// projected onto the plane.
    ///
    /// # Errors
    ///
    /// As [`plane_section_near`]'s frame: [`BlendFailure::SectionNotConic`] for a quadric
    /// without a rotational form, unitisation errors on degenerate directions.
    pub fn new(point: Point3, normal: Vec3, q: &BlendQuadric, near: Point3) -> Result<Self> {
        let frame = section_frame(normal, q)?;
        let anchor = near - frame.normal * (near - point).dot(frame.normal);
        let p = q.point - anchor;
        let (pu, pv, pn) = (p.dot(frame.u), p.dot(frame.v), p.dot(frame.normal));
        let normal_coefficient = frame.radial * frame.s * frame.s + frame.axial * frame.t * frame.t;
        Ok(Self {
            anchor,
            u: frame.u,
            v: frame.v,
            radial: frame.radial,
            l1: frame.l1,
            linear: frame.coupling * pn,
            pu,
            pv,
            constant: normal_coefficient * pn * pn - frame.k0,
        })
    }

    /// The section's symmetric bilinear form `F(a, b)` of two points of the plane, `F(a, a)`
    /// its equation.
    fn form(&self, a: [f64; 2], b: [f64; 2]) -> f64 {
        let (ay, by) = (a[1] - self.pv, b[1] - self.pv);
        self.radial * (a[0] - self.pu) * (b[0] - self.pu) + self.l1 * ay * by
            - self.linear * (ay + by)
            + self.constant
    }

    /// The point's coordinates in the plane's frame about the anchor.
    fn coords(&self, x: Point3) -> [f64; 2] {
        let d = x - self.anchor;
        [d.dot(self.u), d.dot(self.v)]
    }

    /// The point of the plane at coordinates `c`.
    fn world(&self, c: [f64; 2]) -> Point3 {
        self.anchor + self.u * c[0] + self.v * c[1]
    }

    /// The section's point at `c`'s `x` nearest `c` along `v`: `L Y^2 - 2 B pn Y + C = 0` in
    /// `Y = y - pv`, its roots `C / q` and `q / L` with `q = B pn + sign(B pn) sqrt(disc)`
    /// (neither formed by cancelling terms).
    ///
    /// # Errors
    ///
    /// [`BlendFailure::SectionNotConic`] with [`SectionShape::Empty`] where the line along `v`
    /// misses the section.
    fn onto(&self, c: [f64; 2]) -> Result<[f64; 2]> {
        let dx = c[0] - self.pu;
        let cc = self.radial * dx * dx + self.constant;
        let disc = self.linear * self.linear - self.l1 * cc;
        let empty = || {
            SolidError::blend(
                OP,
                BlendFailure::SectionNotConic {
                    reason: SectionShape::Empty,
                    quadratic_scale: max2(self.radial.abs(), self.l1.abs()),
                    discriminant: Some(disc),
                    centered_value: None,
                },
            )
        };
        if disc.is_nan() || disc < 0.0 {
            return Err(empty());
        }
        let root = disc.sqrt();
        let q = self.linear + if self.linear >= 0.0 { root } else { -root };
        let near = c[1] - self.pv;
        let roots = [cc / q, q / self.l1];
        let best = roots
            .into_iter()
            .filter(|y| y.is_finite())
            .min_by(|a, b| (a - near).abs().total_cmp(&(b - near).abs()))
            .ok_or_else(empty)?;
        Ok([c[0], self.pv + best])
    }

    /// The section's tangent direction at its point `c` (the gradient turned a quarter).
    fn tangent(&self, c: [f64; 2]) -> [f64; 2] {
        let gx = self.radial * (c[0] - self.pu);
        let gy = self.l1 * (c[1] - self.pv) - self.linear;
        [-gy, gx]
    }

    /// The rational quadratic segments of the section between consecutive points of `breaks`
    /// (each moved onto the section along `v`): from `P0` to `P2` through `P1`, the meet of
    /// their tangents, with the middle weight `w` of a conic through them,
    /// `F(C(t)) = (1 - t)^2 t^2 (4 w^2 F(P1, P1) + 2 F(P0, P2))` for points on the section
    /// and tangents through `P1`, so `w^2 = -F(P0, P2) / (2 F(P1, P1))`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::onto`]; [`BlendFailure::RationalWeightsUnavailable`] with
    /// [`WeightStep::EndpointWeights`] where the tangents do not meet or `w^2` is not
    /// positive (no conic arc of the section between the points).
    pub fn segments(&self, breaks: &[Point3]) -> Result<Vec<Segment>> {
        let points = breaks
            .iter()
            .map(|x| self.onto(self.coords(*x)))
            .collect::<Result<Vec<_>>>()?;
        let cross = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
        let mut segments = Vec::new();
        for pair in points.windows(2) {
            let &[p0, p2] = pair else { continue };
            let (t0, t2) = (self.tangent(p0), self.tangent(p2));
            let den = cross(t0, t2);
            let alpha = cross([p2[0] - p0[0], p2[1] - p0[1]], t2) / den;
            let p1 = [p0[0] + t0[0] * alpha, p0[1] + t0[1] * alpha];
            let w2 = -self.form(p0, p2) / (2.0 * self.form(p1, p1));
            if !(w2 > 0.0 && w2.is_finite() && p1[0].is_finite() && p1[1].is_finite()) {
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::RationalWeightsUnavailable {
                        step: WeightStep::EndpointWeights,
                        observed: w2,
                        limit: 0.0,
                    },
                ));
            }
            let w = w2.sqrt();
            let ap = [self.world(p0), self.world(p1) * w, self.world(p2)];
            segments.push(Segment {
                m: VPoly {
                    a: [
                        ap.iter().map(|p| p.x).collect(),
                        ap.iter().map(|p| p.y).collect(),
                        ap.iter().map(|p| p.z).collect(),
                    ],
                },
                w: vec![1.0, w, 1.0],
            });
        }
        Ok(segments)
    }
}

/// `x^T M y`, summed row by row as the fork's `bil`.
fn bil(m: &[[f64; 3]; 3], x: &[f64; 3], y: &[f64; 3]) -> f64 {
    let mut s = 0.0;
    for (xi, row) in x.iter().zip(m) {
        for (mij, yj) in row.iter().zip(y) {
            s += xi * mij * yj;
        }
    }
    s
}

/// A nodal quartic's rational cone construction and both branch tangents at its node.
pub struct NodalArc {
    quadric: [[f64; 3]; 3],
    cone: [[f64; 3]; 3],
    node: Point3,
    gradient: Vec3,
    ray: Vec3,
    from: Vec3,
    to: Vec3,
    /// The two branch directions through the node.
    pub branch: [Vec3; 2],
}

impl NodalArc {
    /// The line through the base ray in the cone's projective plane.
    fn direction(&self, t: f64) -> Vec3 {
        self.from * (1.0 - t) + self.to * t
    }

    /// The symmetric bilinear polar form of
    /// `V(w) = (w.C.w) ray - 2 (ray.C.w) w`, so `V(w)` lies on the cone.
    fn polar(&self, u: Vec3, v: Vec3) -> Vec3 {
        let r = [self.ray.x, self.ray.y, self.ray.z];
        let ua = [u.x, u.y, u.z];
        let va = [v.x, v.y, v.z];
        self.ray * bil(&self.cone, &ua, &va)
            - v * bil(&self.cone, &r, &ua)
            - u * bil(&self.cone, &r, &va)
    }

    /// `G = gradient.V` and `W = V.A.V`, evaluated without power coefficients.
    pub fn gw(&self, t: f64) -> (f64, f64) {
        let w = self.direction(t);
        let v = self.polar(w, w);
        let a = [v.x, v.y, v.z];
        (self.gradient.dot(v), bil(&self.quadric, &a, &a))
    }

    /// The exact rational quartic on `[a, b]`, constructed in its own Bernstein basis.
    /// The quadratic direction has controls `polar(u,u), polar(u,v), polar(v,v)`;
    /// Bernstein products give `W = V.A.V` and `M = node W - 2 (gradient.V) V`.
    fn segment(&self, a: f64, b: f64) -> Segment {
        let (u, v) = (self.direction(a), self.direction(b));
        let controls = [self.polar(u, u), self.polar(u, v), self.polar(v, v)];
        let direction = VPoly {
            a: [
                controls.iter().map(|p| p.x).collect(),
                controls.iter().map(|p| p.y).collect(),
                controls.iter().map(|p| p.z).collect(),
            ],
        };
        let g = dot_const(&direction, self.gradient);
        let mut w = konst(0.0);
        for (vi, row) in direction.a.iter().zip(&self.quadric) {
            for (vj, &aij) in direction.a.iter().zip(row) {
                w = add(&w, &mul(vi, vj), aij);
            }
        }
        Segment {
            m: v_add(
                &v_mul(&v_const(self.node), &w),
                &v_mul(&direction, &g),
                -2.0,
            ),
            w,
        }
    }
    /// The builder's 16 nodal segments, with their homogeneous sign chosen at the midpoint.
    pub fn segments(&self, s0: f64, s1: f64) -> Vec<Segment> {
        let mut segs = Vec::new();
        let wsign = if self.gw(0.5).1 > 0.0 { 1.0 } else { -1.0 };
        let n = 16;
        for i in 0..n {
            let a = s0 + (s1 - s0) * f64::from(i) / f64::from(n);
            let bb = s0 + (s1 - s0) * f64::from(i + 1) / f64::from(n);
            let mut sg = self.segment(a, bb);
            sg.m = v_scale(&sg.m, wsign);
            sg.w = scale(&sg.w, wsign);
            segs.push(sg);
        }
        segs
    }
}

/// `sm_NodalQuartic(crO1, crO2, crNode, crFrom, crTo, iBase, aBranch, aX, rW, rG)`: the
/// nodal quartic two offsets meet in, through `node` where they touch, from the direction
/// `from` (from the node) to `to`: the second point of the line from the node along each
/// direction of the cone of directions the two quadrics share there. `second_base` picks
/// the second branch as the sweep's base ray instead of the first.
///
/// `Q1(q + s v) = 2 s g1.v + s^2 v.A1.v` and `Q2` likewise with `g2 = k g1` at the node:
/// they meet again where `v.(A2 - k A1).v = 0`, a cone, swept rationally by the second
/// point on it of the lines through one of its rays `v0` (a branch's tangent there) in
/// the directions `w(s) = (1 - s) from + s to`; the point of the quartic along `v` is
/// `q - 2 (g1.v) / (v.A1.v) v`.
pub fn nodal_quartic(
    o1: &BlendQuadric,
    o2: &BlendQuadric,
    node: Point3,
    from: Vec3,
    to: Vec3,
    second_base: bool,
) -> Result<NodalArc> {
    let (a1, b1, _c1) = o1.implicit();
    let (a2, b2, _c2) = o2.implicit();
    let q = [node.x, node.y, node.z];
    let mut g1 = [0.0; 3];
    let mut g2 = [0.0; 3];
    for (((g1i, g2i), (r1, r2)), (bi1, bi2)) in g1
        .iter_mut()
        .zip(g2.iter_mut())
        .zip(a1.iter().zip(a2.iter()))
        .zip(b1.iter().zip(b2.iter()))
    {
        *g1i = *bi1;
        *g2i = *bi2;
        for ((m1, m2), qj) in r1.iter().zip(r2.iter()).zip(q.iter()) {
            *g1i += m1 * qj;
            *g2i += m2 * qj;
        }
    }
    let [g1x, g1y, g1z] = g1;
    let [g2x, g2y, g2z] = g2;
    let g11 = g1x * g1x + g1y * g1y + g1z * g1z;
    if g11 <= 0.0 {
        return Err(SolidError::blend(
            OP,
            BlendFailure::Defect {
                why: "forming the nodal quartic's tangent cone found a zero gradient on its first \
                      offset, though the nodal classification excludes collapsed sphere and \
                      cylinder offsets and a cone's apex",
            },
        ));
    }
    let kk = (g1x * g2x + g1y * g2y + g1z * g2z) / g11;
    let mut c = [[0.0; 3]; 3];
    for ((ci, r1), r2) in c.iter_mut().zip(a1.iter()).zip(a2.iter()) {
        for ((cij, m1), m2) in ci.iter_mut().zip(r1.iter()).zip(r2.iter()) {
            *cij = m2 - kk * m1;
        }
    }
    // a ray of the cone square to g1: a branch's tangent
    let sn = Vec3::new(g1x, g1y, g1z).unitize()?;
    let mut st1 = if sn.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    st1 = st1 - sn * st1.dot(sn);
    st1 = st1.unitize()?;
    let st2 = sn.cross(st1);
    let t1 = [st1.x, st1.y, st1.z];
    let t2 = [st2.x, st2.y, st2.z];
    let c11 = bil(&c, &t1, &t1);
    let c12 = bil(&c, &t1, &t2);
    let c22 = bil(&c, &t2, &t2);
    // c11 cos^2 + 2 c12 cos sin + c22 sin^2 = 0: the two branches' tangents
    let d = c12 * c12 - c11 * c22;
    if d < 0.0 {
        return Err(SolidError::blend(
            OP,
            BlendFailure::NodalArcUnavailable {
                reason: NodalArcReason::IsolatedNode,
                discriminant: Some(d),
                candidates: 0,
            },
        ));
    }
    if c11 == 0.0 && c22 == 0.0 {
        if c12 == 0.0 {
            return Err(SolidError::blend(
                OP,
                BlendFailure::NodalArcUnavailable {
                    reason: NodalArcReason::HigherOrderContact,
                    discriminant: Some(d),
                    candidates: 0,
                },
            ));
        }
        return Err(SolidError::blend(
            OP,
            BlendFailure::Defect {
                why: "forming the nodal branch tangents rejected a pure cross-term form, whose \
                      positive discriminant gives two real branch tangents",
            },
        ));
    }
    let mut branch = [Vec3::ZERO; 2];
    for (kb, bk) in branch.iter_mut().enumerate() {
        let root = if kb == 0 { 1.0 } else { -1.0 } * d.sqrt();
        // (cos, sin) along (c22, -c12 + root) or (-c12 - root, c11), the better conditioned
        let sb = if c22.abs() >= c11.abs() {
            st1 * c22 + st2 * (-c12 + root)
        } else {
            st1 * (-c12 - root) + st2 * c11
        };
        *bk = sb.unitize()?;
    }
    let [branch0, branch1] = branch;
    Ok(NodalArc {
        quadric: a1,
        cone: c,
        node,
        gradient: Vec3::new(g1x, g1y, g1z),
        ray: if second_base { branch1 } else { branch0 },
        from,
        to,
        branch,
    })
}

/// Build the surface, rails and leader from the rational spine's segments.
///
/// Both the solver and the mixed-quadric regressions use this construction, including
/// endpoint-weight normalization, bounded positive-weight subdivision and knot placement.
/// All arithmetic and traversal orders are preserved from the original builder.
///
/// Not upstream (#40911): a segment is cut only until its weights are positive, and a weight just
/// above zero throws its control points, divided by it, far past their neighbours. The net then
/// zigzags along the spine or across it and fails the surface check ([`fails_net_fold_test`]),
/// though the surface it describes does not fold. The rows' weights carry the factor
/// `1 + n0.n1` of the ball's arc, which all but vanishes where the arc nears half a turn. Such a
/// round is built again with the segments whose nets turn back halved too
/// ([`segment_net_turns_back`]), which brings the control points to the same surface. A round
/// whose net passes is built once, and one still refused after the halvings stays as it was first
/// built.
///
/// Halving along the spine cannot help where the net turns back at a cusp of the middle row, the
/// points where the tangents at the two contacts meet. Between two cylinders of radius `R` whose
/// axes cross, the middle row moves along the spine at the rate `R - r` where the round is
/// widest, so a round of the cylinders' own radius stops it there and sends it back the way it
/// came, in however short segments. The surface goes on past: its points on the arc, the rails
/// among them, keep moving. So the ball's arc is halved too ([`arc_halved`]): the two rows that
/// replace the middle one lie by the surface and move along with it.
///
/// # Errors
///
/// Those of the original construction: nonpositive or excessive weight ranges, invalid
/// canonical data, a surface off its ball or supports, and curve/surface evaluations. Those of
/// the net's test.
pub fn rational_spine_parts(
    k: &Kernel,
    blend: &ExactBlend,
    segs: Vec<Segment>,
    arc: bool,
    tol: f64,
) -> Result<FilletGeomParts> {
    let (parts, turns_back) = spine_parts_cut(k, blend, segs.clone(), arc, tol, false)?;
    if !fails_net_fold_test(k, &parts.surface)? {
        return Ok(parts);
    }
    // with no segment left to halve the second build would repeat the first
    let cut = if turns_back {
        match spine_parts_cut(k, blend, segs, arc, tol, true) {
            Ok((cut, _)) if !fails_net_fold_test(k, &cut.surface)? => return Ok(cut),
            Ok((cut, _)) => Some(cut),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => None,
        }
    } else {
        None
    };
    if arc {
        for built in std::iter::once(&parts).chain(&cut) {
            if let Some(surface) = arc_halved(&built.surface)? {
                if !fails_net_fold_test(k, &surface)? {
                    return Ok(FilletGeomParts {
                        surface,
                        ..built.clone()
                    });
                }
            }
        }
    }
    Ok(parts)
}

/// A round's surface with the ball's arc halved: a knot of full multiplicity put in the middle
/// of v, which keeps the surface, its rails and its parametrisation. `None` for a surface that
/// is no B-spline.
///
/// # Errors
///
/// The knot insertion's.
fn arc_halved(round: &Surface) -> Result<Option<Surface>> {
    let SurfaceKind::BSpline(round) = round.kind() else {
        return Ok(None);
    };
    let mut halved = round.clone();
    let (knots, _) = halved.knots(SurfParamType::V, None)?;
    let &[from, to] = knots.as_slice() else {
        return Ok(None);
    };
    let middle = vec![from + (to - from) * 0.5; halved.degree(SurfParamType::V)];
    halved.insert_knots(SurfParamType::V, &middle)?;
    Ok(Some(Surface::from(halved)))
}

/// Whether the net of a segment's `rows` (homogeneous, of positive weights) turns back on
/// itself, along the spine or across it, as the surface check reads a net.
fn segment_net_turns_back(rows: &[VPoly], weights: &[Poly]) -> bool {
    let deg = rows
        .iter()
        .flat_map(|x| &x.a)
        .chain(weights)
        .fold(0, |d, p| d.max(degree(p)));
    let along: Vec<Vec<Point3>> = rows
        .iter()
        .zip(weights)
        .map(|(x, w)| {
            let [x0, x1, x2] = &x.a;
            let [x0, x1, x2, w] = [x0, x1, x2, w].map(|p| elevate(p, deg));
            (0..=deg)
                .map(|i| {
                    let wi = at(&w, i);
                    Point3::new(at(&x0, i) / wi, at(&x1, i) / wi, at(&x2, i) / wi)
                })
                .collect()
        })
        .collect();
    along.iter().any(|line| control_line_turns_back(line))
        || (0..=deg).any(|i| {
            let across: Vec<Point3> = along.iter().filter_map(|l| l.get(i).copied()).collect();
            control_line_turns_back(&across)
        })
}

/// [`rational_spine_parts`] with the segments halved until every weight is positive and, where
/// `unfold`, also while a segment's net turns back on itself, at most [`MAX_HALVINGS`] times.
/// Also whether a segment that could be halved once more turned back.
///
/// # Errors
///
/// Those of [`rational_spine_parts`].
fn spine_parts_cut(
    k: &Kernel,
    blend: &ExactBlend,
    mut segs: Vec<Segment>,
    arc: bool,
    tol: f64,
    unfold: bool,
) -> Result<(FilletGeomParts, bool)> {
    let r = blend.radius;
    let [o0, o1] = blend.offsets;
    // each segment reparametrised (its weights times c^i) so that its end weights agree,
    // and scaled to meet the one before: the same curve, its weights 1 at every joint
    {
        let mut prev = 1.0;
        for sg in &mut segs {
            let d = degree(&sg.w);
            let (w0, wd) = (at(&sg.w, 0), at(&sg.w, d));
            if !positive(w0) || !positive(wd) {
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::RationalWeightsUnavailable {
                        step: WeightStep::EndpointWeights,
                        observed: if w0.is_nan() { w0 } else { min2(w0, wd) },
                        limit: 0.0,
                    },
                ));
            }
            let c = det::powf(w0 / wd, 1.0 / d as f64);
            let mut ci = prev / w0;
            for i in 0..=d {
                let wi = at(&sg.w, i) * ci;
                put(&mut sg.w, i, wi);
                for row in &mut sg.m.a {
                    let x = at(row, i) * ci;
                    put(row, i, x);
                }
                ci *= c;
            }
            prev = at(&sg.w, d);
        }
    }

    // the rows over each segment, segments halved until every weight is positive
    let ia = usize::from(o0.kind == QuadricKind::Cone && o1.kind != QuadricKind::Cone);
    let (oa, ca, ob, cb) = if ia == 0 {
        (o0, blend.contact[0], o1, blend.contact[1])
    } else {
        (o1, blend.contact[1], o0, blend.contact[0])
    };
    // a chamfer's two offsets; a ball's one radius
    let radii = {
        let [r0, r1] = match blend.inputs {
            Some(inputs) if !arc => inputs.offsets.map(f64::abs),
            _ => [r, r],
        };
        if ia == 0 {
            [r0, r1]
        } else {
            [r1, r0]
        }
    };
    let mut rows_x: Vec<Vec<VPoly>> = Vec::new();
    let mut rows_w: Vec<Vec<Poly>> = Vec::new();
    let mut done: Vec<Segment> = Vec::new();
    let mut done_spans: Vec<f64> = Vec::new();
    let mut turned_back = false;
    for sg in &segs {
        // Every De Casteljau split halves the parent segment's knot span so subdividing a
        // segment for positive weights or net unfolding preserves the exact surface
        // parameterisation (C-infinity across the split knot instead of introducing a
        // chord-ratio speed jump at the split).
        let w0 = eval(&sg.w, 0.0);
        let w1 = eval(&sg.w, 1.0);
        let chord = (v_eval(&sg.m, 1.0) * (1.0 / w1)).distance(v_eval(&sg.m, 0.0) * (1.0 / w0));
        let mut todo: VecDeque<(Segment, u32, f64)> = VecDeque::new();
        todo.push_back((sg.clone(), 0, max2(chord, tol)));
        while let Some((ss, depth, seg_span)) = todo.pop_front() {
            let (mut sx, mut swr) = round_rows(
                &contact_of(&oa, ca, &ss),
                &contact_of(&ob, cb, &ss),
                &ss,
                radii,
                arc,
            );
            let mut all_positive = true;
            for w in &swr {
                for &c in w {
                    if !positive(c) {
                        all_positive = false;
                    }
                }
            }
            for &c in &ss.w {
                if !positive(c) {
                    all_positive = false;
                }
            }
            let turns_back =
                all_positive && depth < MAX_HALVINGS && segment_net_turns_back(&sx, &swr);
            turned_back |= turns_back;
            if !all_positive || (unfold && turns_back) {
                if depth >= MAX_HALVINGS {
                    let least = swr.iter().flatten().chain(ss.w.iter()).fold(
                        f64::INFINITY,
                        |least, &coefficient| {
                            if least.is_nan() {
                                least
                            } else {
                                min2(least, coefficient)
                            }
                        },
                    );
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::RationalWeightsUnavailable {
                            step: WeightStep::PositiveWeights,
                            observed: least,
                            limit: f64::from(depth),
                        },
                    ));
                }
                let mut l = Segment::default();
                let mut rr = Segment::default();
                for ((src, dl), dr) in ss.m.a.iter().zip(l.m.a.iter_mut()).zip(rr.m.a.iter_mut()) {
                    let (a, bb) = split(src);
                    *dl = a;
                    *dr = bb;
                }
                let (lw, rw) = split(&ss.w);
                l.w = lw;
                rr.w = rw;
                let half = 0.5 * seg_span;
                // in order: the left half first
                todo.push_front((rr, depth + 1, half));
                todo.push_front((l, depth + 1, half));
                continue;
            }
            if ia == 1 {
                sx.reverse();
                swr.reverse();
            }
            rows_x.push(sx);
            rows_w.push(swr);
            done.push(ss);
            done_spans.push(seg_span);
        }
    }

    // the surface: u along the spine, its knots at the segments' ends spaced by their
    // chords
    let mut deg = 0usize;
    for (rx, rw) in rows_x.iter().zip(rows_w.iter()) {
        for (x, w) in rx.iter().zip(rw.iter()) {
            deg = deg.max(degree(w));
            for c in &x.a {
                deg = deg.max(degree(c));
            }
        }
    }
    // Conics supply at least two quadratic segments, nodal arcs sixteen quartics;
    // subdivision preserves positive degree and round_rows makes exactly 2 or 3 rows.
    let nv = if arc { 3 } else { 2 };
    let nseg = rows_w.len();
    let nu = nseg * deg + 1;
    let mut cps = vec![Point3::ZERO; nu * nv];
    let mut wts = vec![1.0; nu * nv];
    let mut u_knots: Vec<f64> = Vec::new();
    let mut u_mult: Vec<usize> = Vec::new();
    let mut du = 0.0;
    u_knots.push(du);
    u_mult.push(deg + 1);
    for (kk, ((rx, rw), &seg_span)) in rows_x
        .iter()
        .zip(rows_w.iter())
        .zip(done_spans.iter())
        .enumerate()
    {
        for (j, (x, w)) in rx.iter().zip(rw.iter()).enumerate() {
            let sw = elevate(w, deg);
            let [x0, x1, x2] = &x.a;
            let sx = [elevate(x0, deg), elevate(x1, deg), elevate(x2, deg)];
            for i in 0..=deg {
                let lu = kk * deg + i;
                let wi = at(&sw, i);
                if let (Some(p), Some(wt)) = (cps.get_mut(lu * nv + j), wts.get_mut(lu * nv + j)) {
                    *p = Point3::new(at(&sx[0], i) / wi, at(&sx[1], i) / wi, at(&sx[2], i) / wi);
                    *wt = wi;
                }
            }
        }
        du += max2(seg_span, tol);
        u_knots.push(du);
        u_mult.push(if kk + 1 < nseg { deg } else { deg + 1 });
    }
    // v: from contact 0 to contact 1, about as long as the section
    let vlen = max2(r, tol);
    let v_knots = [0.0, vlen];
    let v_mult = [nv, nv];
    // the weights scaled about 1 (the surface is the same); they must stay within the
    // range a NURBS takes
    // each segment's reparametrisation, t -> c t / ((1 - t) + c t) (none: c = 1)
    let mut mobius = vec![1.0; nseg];
    {
        let range = |wts: &[f64]| {
            wts.iter()
                .fold((BIG_DOUBLE, 0.0), |(lo, hi), &w| (min2(lo, w), max2(hi, w)))
        };
        let (mut wmin, mut wmax) = range(&wts);
        if positive(wmin) && wmax > 1e4 * wmin {
            // Not upstream (#23831): weights that swing from one end of a segment to the
            // other are balanced by reparametrising each segment (the same surface)
            mobius = balance_segment_weights(&mut wts, nseg, deg, nv);
            (wmin, wmax) = range(&wts);
        }
        if !positive(wmin) || wmax > 1e4 * wmin {
            return Err(SolidError::blend(
                OP,
                BlendFailure::RationalWeightsUnavailable {
                    step: WeightStep::WeightRange,
                    observed: if positive(wmin) { wmax / wmin } else { wmin },
                    limit: 1e4,
                },
            ));
        }
        let sc = 1.0 / (wmin * wmax).sqrt();
        for w in &mut wts {
            *w *= sc;
        }
    }
    let round = BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: deg,
        v_degree: nv - 1,
        control_points: &cps,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &u_mult,
        v_multiplicities: &v_mult,
        u_knots: &u_knots,
        v_knots: &v_knots,
        knot_type: KnotType::PiecewiseBezierKnots,
        weights: Some(&wts),
        uv_domain: None,
    })?;
    let round = Surface::from(round);

    // the round is the ball's: its rails on their faces, every point at r from the spine
    // One first knot and one per done segment give each segment exactly one span.
    for ((sd, &c), (&ua, &ub)) in done
        .iter()
        .zip(mobius.iter())
        .zip(u_knots.iter().zip(u_knots.iter().skip(1)))
    {
        for a in 0..=4 {
            let t = f64::from(a) / 4.0;
            // the segment's parameter where the (reparametrised) round is at t
            let s = c * t / ((1.0 - t) + c * t);
            let w = eval(&sd.w, s);
            let m = v_eval(&sd.m, s) * (1.0 / w);
            let u = ua + (ub - ua) * t;
            for bb in 0..=4 {
                let x = round.evaluate_point(k, Point2::new(u, vlen * f64::from(bb) / 4.0))?;
                let off = if arc { (x.distance(m) - r).abs() } else { 0.0 };
                let on_face = if bb == 0 {
                    blend.faces[0].distance(x)
                } else if bb == 4 {
                    blend.faces[1].distance(x)
                } else {
                    0.0
                };
                if off > tol || on_face > tol {
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::RationalRoundOutOfTolerance {
                            radius_error: off,
                            support_error: on_face,
                            tolerance: tol,
                        },
                    ));
                }
            }
        }
    }

    // its rails the v = min and v = max isoparameter curves, and the spine
    let uv = round.natural_uv_domain_with_nurb(k)?;
    let rail = |v| -> Result<Curve> {
        Ok(round
            .create_iso_parametric_curve(k, SurfParamType::V, v, 0.0, None, false)?
            .curve)
    };
    let rails = [rail(uv.min().y)?, rail(uv.max().y)?];
    let rail_ivls = rails.each_ref().map(|c| Some(c.natural_interval()));
    let spine = {
        let sdeg = done.first().map_or(0, |d| degree(&d.w));
        let mut sp: Vec<Point3> = Vec::new();
        let mut sw: Vec<f64> = Vec::new();
        let mut sm: Vec<usize> = Vec::new();
        // the round's reparametrisation carried to the spine: weight i of a segment
        // times c^i, each segment scaled to meet the one before at their joint
        let mut joint = 1.0;
        for (kk, (d, &c)) in done.iter().zip(mobius.iter()).enumerate() {
            let mut ci = 1.0;
            for i in 0..=sdeg {
                if i >= usize::from(kk != 0) {
                    let w = at(&d.w, i);
                    let [m0, m1, m2] = &d.m.a;
                    sp.push(Point3::new(at(m0, i) / w, at(m1, i) / w, at(m2, i) / w));
                    sw.push(w * joint * ci);
                }
                if i < sdeg {
                    ci *= c;
                }
            }
            joint *= ci;
            sm.push(if kk == 0 { sdeg + 1 } else { sdeg });
        }
        sm.push(sdeg + 1);
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: sdeg,
            control_points: &sp,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &sm,
            knots: &u_knots,
            knot_type: KnotType::PiecewiseBezierKnots,
            weights: Some(&sw),
            trim: None,
        })?
    };
    let parts = FilletGeomParts {
        surface: round,
        rails,
        rail_intervals: rail_ivls,
        center_line: Some(Curve::from(spine)),
    };
    Ok((parts, turned_back))
}

/// Balances the weights of a round's `nseg` Bézier segments of degree `deg` in u (`nv`
/// rows in v; `wts[(kk * deg + i) * nv + j]`, all positive) without changing the surface.
/// Each segment is reparametrised in u by t -> c t / ((1 - t) + c t), which multiplies its
/// weight i by c^i and leaves the control points, then scaled by a constant to meet the
/// segment before it at their shared joint; the whole surface is reparametrised in v the
/// same way, row j times d^j, which keeps its rails (v at its ends) and every u
/// section. In logarithms every weight is then its own plus a linear function of the
/// factors, so the spread (the largest minus the smallest) is convex in them: it is
/// brought down coordinate by coordinate, from the factors that make each segment's end
/// weights equal. Returns each segment's c (the u reparametrisation the spine and the
/// round's checks must follow); a non-positive weight leaves everything as it was.
fn balance_segment_weights(wts: &mut [f64], nseg: usize, deg: usize, nv: usize) -> Vec<f64> {
    let identity = vec![1.0; nseg];
    if deg == 0
        || nv == 0
        || wts.len() != (nseg * deg + 1) * nv
        || !wts.iter().all(|&w| positive(w))
    {
        return identity;
    }
    let logs: Vec<f64> = wts.iter().map(|&w| det::ln(w)).collect();
    let lw = |lu: usize, j: usize| logs.get(lu * nv + j).copied().unwrap_or(0.0);
    let (fdeg, fnv) = (deg as f64, nv as f64);
    // the log weight at (segment kk, i, row j) for u factors x (logs of c) and v factor y
    let log_weight = |x: &[f64], y: f64, kk: usize, i: usize, j: usize, joint: f64| {
        lw(kk * deg + i, j) + joint + i as f64 * x.get(kk).copied().unwrap_or(0.0) + j as f64 * y
    };
    let spread = |x: &[f64], y: f64| {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut joint = 0.0;
        for kk in 0..nseg {
            for i in 0..=deg {
                for j in 0..nv {
                    let l = log_weight(x, y, kk, i, j, joint);
                    lo = lo.min(l);
                    hi = hi.max(l);
                }
            }
            joint += fdeg * x.get(kk).copied().unwrap_or(0.0);
        }
        hi - lo
    };
    // the start: each segment's end weights equal (the mean over its rows), v as it is
    let mut x: Vec<f64> = (0..nseg)
        .map(|kk| {
            (0..nv)
                .map(|j| lw(kk * deg, j) - lw(kk * deg + deg, j))
                .sum::<f64>()
                / (fnv * fdeg)
        })
        .collect();
    let mut y = 0.0;
    // one coordinate at a time, a golden-section search of the convex spread along it
    let search = |f: &dyn Fn(f64) -> f64, centre: f64| {
        let (mut a, mut b) = (centre - 25.0, centre + 25.0);
        let g = 0.5 * (5.0_f64.sqrt() - 1.0);
        for _ in 0..80 {
            let (m1, m2) = (b - g * (b - a), a + g * (b - a));
            if f(m1) <= f(m2) {
                b = m2;
            } else {
                a = m1;
            }
        }
        let best = 0.5 * (a + b);
        if f(best) <= f(centre) {
            best
        } else {
            centre
        }
    };
    for _ in 0..40 {
        let before = spread(&x, y);
        y = search(&|v| spread(&x, v), y);
        for kk in 0..nseg {
            let centre = x.get(kk).copied().unwrap_or(0.0);
            let best = search(
                &|v| {
                    let mut trial = x.clone();
                    if let Some(slot) = trial.get_mut(kk) {
                        *slot = v;
                    }
                    spread(&trial, y)
                },
                centre,
            );
            if let Some(slot) = x.get_mut(kk) {
                *slot = best;
            }
        }
        if before - spread(&x, y) < 1e-9 {
            break;
        }
    }
    if !x.iter().all(|v| v.is_finite()) || !y.is_finite() {
        return identity;
    }
    let mut joint = 0.0;
    for kk in 0..nseg {
        for i in 0..=deg {
            for j in 0..nv {
                if let Some(slot) = wts.get_mut((kk * deg + i) * nv + j) {
                    *slot = det::exp(log_weight(&x, y, kk, i, j, joint));
                }
            }
        }
        joint += fdeg * x.get(kk).copied().unwrap_or(0.0);
    }
    x.iter().map(|&v| det::exp(v)).collect()
}

/// The analytic fillet geometry a `Calc*FilletGeom` method builds before storing it into
/// the fillet geometry: the fillet surface (`m_pFilletSurface`), the rail curves
/// (`GetRail(i)->SetCurve`) with the interval each rail edge gets (`SetInterval`, `None`
/// where upstream sets none) and the centre line (`m_pCenterLineCurve`, `None` where
/// upstream sets none).
#[derive(Debug, Clone)]
pub struct FilletGeomParts {
    /// The fillet surface.
    pub surface: Surface,
    /// The rail curves.
    pub rails: [Curve; 2],
    /// The rail edge intervals.
    pub rail_intervals: [Option<Extent1d>; 2],
    /// The centre line.
    pub center_line: Option<Curve>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::fillet_exact::class::{classify_supports, ClassInputs};
    use crate::curve::curve::CurveKind;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::surface::cone::Cone;
    use crate::surface::procedural_blend::convert::{exact_rebuild, exact_to_record};
    use crate::surface::procedural_blend::exact::{ExactClass, ExactRound};
    use crate::surface::sphere::Sphere;

    /// Balancing a round's segment weights (#23831) keeps the round: each row of each
    /// segment, reparametrised by the segment's factor, gives the same points, and the
    /// weight range shrinks from one past the limit to near 1.
    #[test]
    fn balanced_segment_weights_keep_the_round_and_shrink_the_range() {
        let (deg, nv, nseg) = (2usize, 2usize, 2usize);
        // two quadratic segments sharing their joint; weights swinging 1 -> 1e5
        let points = [0.0, 1.0, 3.0, 4.0, 7.0];
        let rows = [[1.0, 3e2, 1e5, 1e3, 1e1], [2.0, 6e2, 2e5, 2e3, 2e1]];
        let mut wts = vec![0.0; (nseg * deg + 1) * nv];
        for lu in 0..=nseg * deg {
            for (j, row) in rows.iter().enumerate() {
                wts[lu * nv + j] = row[lu];
            }
        }
        let original = wts.clone();
        let factors = balance_segment_weights(&mut wts, nseg, deg, nv);
        let value = |w: &[f64], kk: usize, j: usize, t: f64| {
            let b = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t];
            let (mut num, mut den) = (0.0, 0.0);
            for (i, bi) in b.iter().enumerate() {
                let lu = kk * deg + i;
                num += points[lu] * w[lu * nv + j] * bi;
                den += w[lu * nv + j] * bi;
            }
            num / den
        };
        for (kk, &c) in factors.iter().enumerate() {
            for j in 0..nv {
                for a in 0..=8 {
                    let t = f64::from(a) / 8.0;
                    let s = c * t / ((1.0 - t) + c * t);
                    let (now, before) = (value(&wts, kk, j, t), value(&original, kk, j, s));
                    assert!(
                        (now - before).abs() < 1e-9,
                        "segment {kk} row {j} t {t}: {now} vs {before}"
                    );
                }
            }
        }
        let range = |w: &[f64]| {
            w.iter().fold(0.0_f64, |m, &x| m.max(x)) / w.iter().fold(f64::MAX, |m, &x| m.min(x))
        };
        assert!(range(&original) > 1e4);
        assert!(range(&wts) < 1e2, "{}", range(&wts));
    }

    /// A homogeneous quartic segment as the canonical curve the identity checker reads.
    fn segment_curve(segment: &Segment) -> BSplineCurve {
        let [mx, my, mz] = &segment.m.a;
        let points: Vec<_> = segment
            .w
            .iter()
            .enumerate()
            .map(|(j, &weight)| Point3::new(mx[j], my[j], mz[j]) / weight)
            .collect();
        let maximum = segment.w.iter().copied().fold(0.0_f64, f64::max);
        let weights: Vec<_> = segment.w.iter().map(|w| w / maximum).collect();
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 4,
            control_points: &points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[5, 5],
            knots: &[0.0, 1.0],
            knot_type: KnotType::PiecewiseBezierKnots,
            weights: Some(&weights),
            trim: None,
        })
        .unwrap()
    }

    #[test]
    fn bernstein_products_and_halves() {
        // (1 - t + 2t) = 1 + t ; squared = 1 + 2t + t^2 -> Bernstein [1, 2, 4]
        let p = vec![1.0, 2.0];
        let q = mul(&p, &p);
        assert_eq!(q, vec![1.0, 2.0, 4.0]);
        assert!((eval(&q, 0.5) - 2.25).abs() < 1e-15);
        let (l, r) = split(&q);
        assert!((eval(&l, 1.0) - 2.25).abs() < 1e-15);
        assert!((eval(&r, 0.0) - 2.25).abs() < 1e-15);
        assert!((eval(&l, 0.5) - eval(&q, 0.25)).abs() < 1e-15);
        let e = elevate(&q, 4);
        assert!((eval(&e, 0.3) - eval(&q, 0.3)).abs() < 1e-15);
        assert_eq!(add(&p, &konst(1.0), 1.0), vec![2.0, 3.0]);
    }

    #[test]
    fn a_tilted_cylinder_cut_by_a_plane_is_an_ellipse_its_segments_on_it() {
        for tau in [0.0_f64, f64::EPSILON, 0.5] {
            let q = BlendQuadric {
                kind: QuadricKind::Cylinder,
                point: Point3::ZERO,
                dir: Vec3::new(0.0, -det::sin(tau), det::cos(tau)),
                radius: 4.0,
                angle: 0.0,
                side: 1.0,
                tube: 0.0,
                level: None,
            };
            let kc =
                plane_section(Point3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 0.0, 1.0), &q).unwrap();
            assert_eq!(kc.kind, ConicKind::Ellipse);
            for i in 0..8 {
                let t = f64::from(i);
                let s = conic_segment(&kc, t, t + 0.7);
                for j in 0..=10 {
                    let x =
                        v_eval(&s.m, f64::from(j) / 10.0) * (1.0 / eval(&s.w, f64::from(j) / 10.0));
                    assert!((x.z - 1.0).abs() < 1e-13);
                    assert!(q.distance(x).abs() < 1e-13, "{}", q.distance(x));
                }
                let p = conic_point(&kc, t);
                assert!((conic_param(&kc, p) - det::atan2(det::sin(t), det::cos(t))).abs() < 1e-12);
            }
        }
    }

    /// A shallow revolved cone cut by a plane has a hyperbolic round. Its exact
    /// certificate must survive rebuilding the supports from their rational forms.
    #[test]
    fn a_shallow_cone_round_keeps_its_certificate_through_its_record() {
        shallow_cone_round_at(&Axis2Placement::default(), false);
    }

    /// A quarter turn: the placement's axes are exact in floating point, so the plane
    /// parallel to the cone's axis stays exactly parallel to it.
    #[test]
    fn a_rotated_shallow_cone_round_keeps_its_certificate_through_its_record() {
        shallow_cone_round_at(
            &Axis2Placement::new(
                Point3::ZERO,
                Vec3::new(0.0, 0.0, -1.0),
                Vec3::new(0.0, 1.0, 0.0),
            ),
            false,
        );
    }

    /// The 3-4-5 rotation has axes that are not floats, and the cone's apex is 19200 from
    /// its section: the hyperbola's centre is then known to 4e-12 along the plane's normal,
    /// and the exact check of the spine against the plane's offset (about 2e-13 here) refuses
    /// it. The round is refused, never built off its faces.
    #[test]
    fn a_shallow_cone_round_in_a_rotation_of_inexact_axes_is_refused() {
        shallow_cone_round_at(
            &Axis2Placement::new(
                Point3::ZERO,
                Vec3::new(3.0 / 5.0, 0.0, -4.0 / 5.0),
                Vec3::new(0.0, 1.0, 0.0),
            ),
            true,
        );
    }

    #[test]
    fn a_shallow_cone_round_whose_placement_is_a_nanoradian_off_keeps_its_certificate() {
        shallow_cone_round_at(
            &Axis2Placement::new(
                Point3::new(60.0, 0.0, 0.0),
                Vec3::new(-1.0, 1e-9, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
            ),
            false,
        );
    }

    fn shallow_cone_round_at(placement: &Axis2Placement, refused: bool) {
        use crate::surface::plane::Plane;

        let k = Kernel::default();
        let radius = 0.4;
        let slope = 1.0_f64 / 320.0;
        let cone = Surface::from(
            Cone::create_canonical_with_semi_angle(
                &k,
                placement,
                60.0,
                det::atan(slope).to_degrees(),
                Some(6.0),
                false,
                false,
            )
            .unwrap(),
        );
        let cone_uv = cone.natural_uv_domain_with_nurb(&k).unwrap().mid();
        let quadric = BlendQuadric::from_surface(&k, &cone, cone_uv, 1e-5).unwrap();
        let generator = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 1,
            control_points: &[
                placement.transform_point(Point3::new(60.0, 0.0, 0.0)),
                placement.transform_point(Point3::new(60.0 + 6.0 * slope, 0.0, 6.0)),
            ],
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[2, 2],
            knots: &[0.0, 1.0],
            knot_type: KnotType::PiecewiseBezierKnots,
            weights: None,
            trim: None,
        })
        .unwrap();
        assert!(
            crate::surface::implicit::curve_on_quadrics(&generator, &[quadric.implicit(); 2],)
                .unwrap(),
            "the exact generator lies on its cone's implicit equation"
        );
        let plane = Surface::from(
            Plane::create_canonical(&Axis2Placement::new(
                placement.transform_point(Point3::ZERO),
                placement.transform_vector(Vec3::new(0.0, 1.0, 0.0)),
                placement.transform_vector(Vec3::new(0.0, 0.0, 1.0)),
            ))
            .unwrap(),
        );
        let inputs = ClassInputs {
            uv: [
                plane.natural_uv_domain_with_nurb(&k).unwrap().mid(),
                cone.natural_uv_domain_with_nurb(&k).unwrap().mid(),
            ],
            offsets: [-radius, -radius],
            centre: placement.transform_point(Point3::new(-0.4, 59.6, 0.0)),
            tol: 1e-5,
            ball_on_collapsed: false,
            radii_can_change: false,
        };
        let blend = classify_supports(&k, [&plane, &cone], &inputs).unwrap();
        assert_eq!(blend.spine, BlendSpine::Conic);
        let mut conic = plane_section(blend.point, blend.dir, &blend.offsets[1]).unwrap();
        assert_eq!(conic.kind, ConicKind::Hyperbola);
        if (inputs.centre - conic.c).dot(conic.a1) < 0.0 {
            conic.branch = -1.0;
        }
        let t = conic_param(&conic, inputs.centre);
        let parts = rational_spine_parts(
            &k,
            &blend,
            vec![
                conic_segment(&conic, t - 0.0001, t),
                conic_segment(&conic, t, t + 0.0001),
            ],
            true,
            inputs.tol,
        )
        .unwrap();
        let CurveKind::BSpline(leader) = parts.center_line.as_ref().unwrap().kind() else {
            panic!("the conic leader is a rational quadratic");
        };
        let round = ExactRound::create(
            &k,
            ExactClass::Conic,
            [&plane, &cone],
            radius,
            Some(leader),
            inputs,
        )
        .unwrap();
        let mut net = parts.surface;
        let certified = round.recertify(&k, &net);
        if refused {
            let error = certified.unwrap_err();
            assert!(
                matches!(
                    error,
                    SolidError::InvalidInput { reason, .. }
                        if reason == "the spine is off the faces' offsets"
                ),
                "{error:?}"
            );
            return;
        }
        assert_eq!(certified.unwrap(), 0.0);
        net.set_exact_round(Some(round));
        let record = exact_to_record(&k, &net).unwrap();
        let rebuilt = exact_rebuild(&k, &record).unwrap();
        assert_eq!(
            rebuilt.procedural_blend().unwrap().recertify(&k).unwrap(),
            0.0
        );
        let mut off = record;
        let leader = off.leader.as_mut().unwrap();
        let normal = placement.x_axis();
        for (p, w) in leader
            .points
            .iter_mut()
            .zip(leader.weights.as_ref().unwrap())
        {
            p[0] += 0.001 * normal.x * w;
            p[1] += 0.001 * normal.y * w;
            p[2] += 0.001 * normal.z * w;
        }
        let error = exact_rebuild(&k, &off).unwrap_err();
        assert!(
            matches!(
                error,
                SolidError::InvalidInput { reason, .. }
                    if reason == "the spine is off the faces' offsets"
            ),
            "a spine off its plane is refused as off the offsets: {error:?}"
        );
    }

    /// A parabola stays a parabola when the plane's origin slides along the plane: a 45 degree
    /// cone about Z with its apex at the origin, cut by a plane parallel to a generator.
    #[test]
    fn a_parabola_is_found_wherever_the_planes_origin_lies_in_the_plane() {
        let cone = BlendQuadric {
            kind: QuadricKind::Cone,
            point: Point3::ZERO,
            dir: Vec3::new(0.0, 0.0, 1.0),
            radius: 0.0,
            angle: PI / 4.0,
            side: 1.0,
            tube: 0.0,
            level: None,
        };
        let normal = Vec3::new(1.0, 0.0, 1.0).unitize().unwrap();
        let near = det::powi(2.0_f64, -26);
        for slide in [0.0, 65536.0] {
            let conic = plane_section(Point3::new(near, slide, near), normal, &cone).unwrap();
            assert_eq!(conic.kind, ConicKind::Parabola, "origin slid by {slide}");
        }
    }

    /// #25714: a shallow cone (e.g. a 1.5° drafted cylinder whose apex lies ~2000 mm away) cut by
    /// a plane parallel to a generator (same 1.5° draft angle) produces a parabola whose NURBS
    /// segment near the part must pass `curve_on_quadrics` despite sub-ULP rounding in `l1`.
    #[test]
    fn a_shallow_cone_parabola_stays_on_the_cones_implicit_near_the_plane_origin() {
        use crate::surface::implicit::curve_on_quadrics;
        for deg in [1.5_f64, 0.5_f64] {
            let alpha = deg.to_radians();
            // Perturb the cone half-angle by 1 ULP, as `atan(tan(alpha))` round-trip does.
            let cone_angle = alpha + 1.5e-16;
            let apex_y = 55.0 / det::tan(cone_angle);
            let cone = BlendQuadric {
                kind: QuadricKind::Cone,
                point: Point3::new(0.0, apex_y, 0.0),
                dir: Vec3::new(0.0, -1.0, 0.0),
                radius: 0.0,
                angle: cone_angle,
                side: 1.0,
                tube: 0.0,
                level: None,
            };
            let plane_normal = Vec3::new(det::cos(alpha), det::sin(alpha), 0.0)
                .unitize()
                .unwrap();
            let plane_point = Point3::new(25.0, 0.0, 40.0);
            let plane_q = BlendQuadric {
                kind: QuadricKind::Plane,
                point: plane_point,
                dir: plane_normal,
                radius: 0.0,
                angle: 0.0,
                side: 1.0,
                tube: 0.0,
                level: None,
            };
            let conic = plane_section(plane_point, plane_normal, &cone).unwrap();
            assert_eq!(conic.kind, ConicKind::Parabola, "deg={deg}");
            let t0 = conic_param(&conic, plane_point);
            let seg = conic_segment(&conic, t0 - 2.0, t0 + 2.0);
            let [m0, m1, m2] = &seg.m.a;
            let cps: Vec<Point3> = (0..=2)
                .map(|i| {
                    let w = at(&seg.w, i);
                    Point3::new(at(m0, i) / w, at(m1, i) / w, at(m2, i) / w)
                })
                .collect();
            let spine = BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 2,
                control_points: &cps,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[3, 3],
                knots: &[0.0, 1.0],
                knot_type: KnotType::PiecewiseBezierKnots,
                weights: Some(&seg.w),
                trim: None,
            })
            .unwrap();
            assert!(
                curve_on_quadrics(&spine, &[plane_q.implicit(), cone.implicit()]).unwrap(),
                "parabola spine off shallow {deg}° cone offset"
            );

            // Moving the plane's stored origin far from the traced section along either
            // in-plane axis must leave `plane_section_near` on both quadrics.
            let in_plane_v = Vec3::new(-det::sin(alpha), det::cos(alpha), 0.0)
                .unitize()
                .unwrap();
            let in_plane_u = plane_normal.cross(in_plane_v).unitize().unwrap();
            for &(su, sv) in &[
                (100_000.0_f64, 0.0),
                (0.0, 100_000.0),
                (-100_000.0, -100_000.0),
            ] {
                let far_point = plane_point + in_plane_u * su + in_plane_v * sv;
                let far_conic =
                    plane_section_near(far_point, plane_normal, &cone, plane_point).unwrap();
                assert_eq!(far_conic.kind, ConicKind::Parabola);
                let ft0 = conic_param(&far_conic, plane_point);
                let fseg = conic_segment(&far_conic, ft0 - 2.0, ft0 + 2.0);
                let [fm0, fm1, fm2] = &fseg.m.a;
                let fcps: Vec<Point3> = (0..=2)
                    .map(|i| {
                        let w = at(&fseg.w, i);
                        Point3::new(at(fm0, i) / w, at(fm1, i) / w, at(fm2, i) / w)
                    })
                    .collect();
                let far_spine = BSplineCurve::create_canonical(&CanonicalData {
                    dim: 3,
                    degree: 2,
                    control_points: &fcps,
                    form: BSplineCurveForm::Unspecified,
                    knot_multiplicities: &[3, 3],
                    knots: &[0.0, 1.0],
                    knot_type: KnotType::PiecewiseBezierKnots,
                    weights: Some(&fseg.w),
                    trim: None,
                })
                .unwrap();
                assert!(
                    curve_on_quadrics(&far_spine, &[plane_q.implicit(), cone.implicit()]).unwrap(),
                    "parabola spine off shallow {deg}° cone with plane origin shifted ({su}, {sv})"
                );
            }
        }
    }

    /// A plane square to the axis up to rounding cuts a circle, whichever way the rounding
    /// goes: the frame of the section is not read from the rounding of `n x axis` (the 3-4-5
    /// axis, a few ulps off the plane's normal in each coordinate, and 1e-14 off).
    #[test]
    fn a_plane_square_to_the_axis_up_to_rounding_cuts_a_circle() {
        let normal = Vec3::new(0.6, 0.0, 0.8);
        let u = f64::EPSILON;
        let steps = [
            (0.0, 0.0),
            (u, 0.0),
            (-u, 0.0),
            (0.0, u),
            (0.0, -u),
            (u, -u),
            (-u, u),
            (3.0 * u, 2.0 * u),
            (1e-14, -1e-14),
        ];
        for (dx, dz) in steps {
            let dir = Vec3::new(0.6 + dx, 0.0, 0.8 + dz);
            let plane_point = Point3::ZERO + normal * 5.0;
            let cylinder = BlendQuadric {
                kind: QuadricKind::Cylinder,
                point: Point3::ZERO,
                dir,
                radius: 4.0,
                angle: 0.0,
                side: 1.0,
                tube: 0.0,
                level: None,
            };
            let cone = BlendQuadric {
                kind: QuadricKind::Cone,
                point: Point3::ZERO,
                dir,
                radius: 0.0,
                angle: 0.3,
                side: 1.0,
                tube: 0.0,
                level: None,
            };
            for (q, radius) in [(cylinder, 4.0), (cone, 5.0 * det::tan(0.3_f64))] {
                let kc = plane_section(plane_point, normal, &q).unwrap();
                assert_eq!(kc.kind, ConicKind::Ellipse, "{dx:e} {dz:e}");
                assert!((kc.a1.length() - radius).abs() < 1e-9, "{dx:e} {dz:e}");
                assert!((kc.a2.length() - radius).abs() < 1e-9, "{dx:e} {dz:e}");
                assert!(kc.a1.dot(kc.a2).abs() < 1e-9, "{dx:e} {dz:e}");
                assert!((kc.c - plane_point).length() < 1e-9, "{dx:e} {dz:e}");
                for i in 0..8 {
                    let p = conic_point(&kc, f64::from(i));
                    assert!((p - plane_point).dot(normal).abs() < 1e-12, "{dx:e} {dz:e}");
                    assert!(
                        ((p - plane_point).length() - radius).abs() < 1e-9,
                        "{dx:e} {dz:e}"
                    );
                }
            }
        }
    }

    /// A point of a tilted convex cylinder, far along the axis from the plane of the spine
    /// ellipse, reads at the spine parameter of the ball's centre for that point: the same
    /// angle round the axis where the ball is smaller than the cylinder's radius, half a turn
    /// on where it is larger and the offset lies past the axis (#18824).
    #[test]
    fn a_point_of_the_face_reads_where_its_balls_centre_lies_on_the_spine_ellipse() {
        let tau = 0.7f64;
        let axis = Vec3::new(0.0, det::sin(tau), det::cos(tau));
        let e1 = Vec3::new(1.0, 0.0, 0.0);
        let e2 = axis.cross(e1);
        let face = BlendQuadric {
            kind: QuadricKind::Cylinder,
            point: Point3::ZERO,
            dir: axis,
            radius: 1.0,
            angle: 0.0,
            side: 1.0,
            tube: 0.0,
            level: None,
        };
        let normal = Vec3::new(0.0, 1.0, 0.0);
        for ball in [0.3, 0.966, 1.4] {
            let q = face.offset(-ball, 1e-12);
            assert_eq!(q.side < 0.0, ball > 1.0);
            let at = Point3::new(0.0, 0.5, 0.0);
            let kc = plane_section(at, normal, &q).unwrap();
            assert_eq!(kc.kind, ConicKind::Ellipse);
            for i in 0..12 {
                let phi = 0.3 + 0.5 * f64::from(i);
                let radial = e1 * det::cos(phi) + e2 * det::sin(phi);
                // a point of the face 3 along the axis from the plane, and its ball's centre
                // moved along the axis onto the plane
                let x = axis * 3.0 + radial;
                let centre = x - radial * ball;
                let on_plane = centre - axis * ((centre - at).dot(normal) / axis.dot(normal));
                let truth = conic_param(&kc, on_plane);
                let read = ellipse_param_about_axis(&kc, at, normal, &q, &face, x).unwrap();
                let off = det::sin(read - truth).abs() + (1.0 - det::cos(read - truth));
                assert!(
                    off < 1e-12,
                    "ball {ball} phi {phi}: read {read} truth {truth}"
                );
            }
        }
    }

    /// A point the axis reading cannot place is refused as the caller's input, with status
    /// `SM_ERR`, not read about the conic's centre: one on the axis (the half-line from the
    /// axis has no direction) and one read against a cylinder whose axis crosses the plane
    /// outside the conic (the half-line misses it, or crosses it behind the axis).
    #[test]
    fn a_point_the_axis_reading_cannot_place_is_refused() {
        let face = BlendQuadric {
            kind: QuadricKind::Cylinder,
            point: Point3::ZERO,
            dir: Vec3::new(0.0, 0.6, 0.8),
            radius: 1.0,
            angle: 0.0,
            side: 1.0,
            tube: 0.0,
            level: None,
        };
        let q = face.offset(-0.3, 1e-12);
        let (at, normal) = (Point3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let kc = plane_section(at, normal, &q).unwrap();
        // the refusal's numbers: (length, discriminant, crossing)
        let refused = |r: Result<f64>| -> (f64, f64, Option<f64>) {
            let e = r.unwrap_err();
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput, "{e:?}");
            assert_eq!(e.sm_status(), Some(crate::error::SM_ERR), "{e:?}");
            match e.blend_failure() {
                Some(BlendFailure::ExactBlendAxisCannotPlaceEdge {
                    length,
                    discriminant,
                    crossing,
                }) => (*length, *discriminant, *crossing),
                other => panic!("{other:?}"),
            }
        };
        // on the axis, 3 along it from the origin: no direction, no crossing computed
        let (length, _, crossing) = refused(ellipse_param_about_axis(
            &kc,
            at,
            normal,
            &q,
            &face,
            face.dir * 3.0,
        ));
        assert!(length <= EFF_ZERO, "{length}");
        assert_eq!(crossing, None);
        // a cylinder 10 off to the side: its axis crosses the plane outside the conic; a
        // point further out reads along a half-line pointing away from the conic (its line
        // crosses the conic behind the axis), and one off sideways along a half-line that
        // passes the conic by
        let mut far = q;
        far.point = Point3::new(10.0, 0.0, 0.0);
        let read = |x: Point3| {
            refused(ellipse_param_about_axis(
                &kc,
                at,
                normal,
                &far,
                &face,
                x + face.dir * 3.0,
            ))
        };
        let (_, discriminant, crossing) = read(Point3::new(12.0, 0.0, 0.0));
        assert!(discriminant >= 0.0, "{discriminant}");
        assert!(crossing.is_some_and(|mu| mu <= 0.0), "{crossing:?}");
        let (_, discriminant, crossing) = read(Point3::new(10.0, 0.0, 5.0));
        assert!(discriminant < 0.0, "{discriminant}");
        assert_eq!(crossing, None);
    }

    /// A plane that meets the quadric in no conic says how it fails, with status `SM_ERR`.
    #[test]
    fn planes_missing_a_sphere_or_an_axial_cylinder_report_empty_sections() {
        let quadric = |kind: QuadricKind| BlendQuadric {
            kind,
            point: Point3::ZERO,
            dir: Vec3::new(0.0, 0.0, 1.0),
            radius: 4.0,
            angle: 0.0,
            side: 1.0,
            tube: 0.0,
            level: None,
        };
        let missed = plane_section(
            Point3::new(0.0, 0.0, 10.0),
            Vec3::new(0.0, 0.0, 1.0),
            &quadric(QuadricKind::Sphere),
        )
        .unwrap_err();
        assert_eq!(
            missed.blend_failure(),
            Some(&BlendFailure::SectionNotConic {
                reason: SectionShape::Empty,
                quadratic_scale: 1.0,
                discriminant: None,
                centered_value: Some(84.0),
            })
        );
        assert_eq!(missed.sm_status(), Some(crate::error::SM_ERR));
        // a plane along the cylinder's axis, outside it
        let missed_cylinder = plane_section(
            Point3::new(10.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            &quadric(QuadricKind::Cylinder),
        )
        .unwrap_err();
        // y^2 + 84 = 0 has discriminant -336: this is empty, not lines.
        assert_eq!(
            missed_cylinder.blend_failure(),
            Some(&BlendFailure::SectionNotConic {
                reason: SectionShape::Empty,
                quadratic_scale: 1.0,
                discriminant: Some(-336.0),
                centered_value: None,
            })
        );
        assert_eq!(missed_cylinder.sm_status(), Some(crate::error::SM_ERR));
    }

    /// Closed forms distinguish unsupported sections, real lines, and a tangent point.
    #[test]
    fn unusable_sections_distinguish_lines_a_point_and_no_quadratic_form() {
        let sphere = BlendQuadric {
            kind: QuadricKind::Sphere,
            point: Point3::ZERO,
            dir: Vec3::Z,
            radius: 4.0,
            ..BlendQuadric::default()
        };
        let cylinder = BlendQuadric {
            kind: QuadricKind::Cylinder,
            ..sphere
        };
        let cone = BlendQuadric {
            kind: QuadricKind::Cone,
            angle: PI / 4.0,
            ..sphere
        };
        let plane = BlendQuadric {
            kind: QuadricKind::Plane,
            ..sphere
        };
        for (q, point, normal, reason, discriminant, centered_value) in [
            // y^2 - 16 = 0 gives two axial lines, discriminant 64.
            (
                cylinder,
                Point3::ZERO,
                Vec3::X,
                SectionShape::Lines,
                Some(64.0),
                None,
            ),
            // y^2 = 0 gives the cylinder's one tangent line.
            (
                cylinder,
                Vec3::X * 4.0,
                Vec3::X,
                SectionShape::Lines,
                Some(0.0),
                None,
            ),
            // x^2 + y^2 = 0 at the sphere's north pole is a point.
            (
                sphere,
                Vec3::Z * 4.0,
                Vec3::Z,
                SectionShape::Point,
                None,
                Some(0.0),
            ),
            (
                plane,
                Point3::ZERO,
                Vec3::Z,
                SectionShape::NoQuadraticForm,
                None,
                None,
            ),
            // A cone through its apex cut by an axial plane is two lines, not a point.
            (
                cone,
                Point3::ZERO,
                Vec3::X,
                SectionShape::Lines,
                None,
                Some(0.0),
            ),
        ] {
            let result = plane_section(point, normal, &q);
            assert!(result.is_err());
            if let Err(e) = result {
                assert!(
                    matches!(
                        e.blend_failure(),
                        Some(BlendFailure::SectionNotConic {
                            reason: actual,
                            discriminant: actual_discriminant,
                            centered_value: actual_centered,
                            ..
                        }) if *actual == reason && *actual_discriminant == discriminant
                            && *actual_centered == centered_value
                    ),
                    "{e:?}"
                );
                assert_eq!(e.sm_status(), Some(crate::error::SM_ERR));
            }
        }
    }

    /// The three tangent-cone stops stay failures, but no longer share an isolated-node phrase.
    #[test]
    fn nodal_tangent_cones_distinguish_isolated_higher_order_and_pure_cross_terms() {
        let sphere = BlendQuadric {
            kind: QuadricKind::Sphere,
            point: Point3::ZERO,
            radius: 1.0,
            ..BlendQuadric::default()
        };
        let other_sphere = BlendQuadric {
            point: Vec3::Z * 2.0,
            ..sphere
        };
        let diagonal = std::f64::consts::FRAC_1_SQRT_2;
        let cylinder = BlendQuadric {
            kind: QuadricKind::Cylinder,
            dir: Vec3::new(diagonal, diagonal, 0.0),
            ..sphere
        };
        let other_cylinder = BlendQuadric {
            dir: Vec3::new(diagonal, -diagonal, 0.0),
            ..cylinder
        };
        let cases = [
            // At z=1 the spheres' gradients oppose, C=2I and d=-4.
            (sphere, other_sphere, Vec3::Z, BlendFailure::NodalArcUnavailable {
                reason: NodalArcReason::IsolatedNode,
                discriminant: Some(-4.0),
                candidates: 0,
            }),
            // Identical quadrics have C=0 on the tangent plane.
            (sphere, sphere, Vec3::Z, BlendFailure::NodalArcUnavailable {
                reason: NodalArcReason::HigherOrderContact,
                discriminant: Some(0.0),
                candidates: 0,
            }),
            // Equal diagonal terms cancel exactly; the xy terms have opposite signs.
            (cylinder, other_cylinder, Vec3::Z, BlendFailure::Defect {
                why: "forming the nodal branch tangents rejected a pure cross-term form, whose \
                      positive discriminant gives two real branch tangents",
            }),
            (sphere, sphere, Point3::ZERO, BlendFailure::Defect {
                why: "forming the nodal quartic's tangent cone found a zero gradient on its first \
                      offset, though the nodal classification excludes collapsed sphere and \
                      cylinder offsets and a cone's apex",
            }),
        ];
        for (a, b, node, cause) in cases {
            let result = nodal_quartic(&a, &b, node, Vec3::X, Vec3::Y, false);
            assert!(result.is_err());
            if let Err(e) = result {
                assert_eq!(e.blend_failure(), Some(&cause));
                assert_eq!(e.kind(), cause.class());
                assert_eq!(e.sm_status(), Some(crate::error::SM_ERR));
            }
        }
    }

    /// The original nodal pair satisfies both offset equations, including its last end.
    #[test]
    fn two_touching_cylinders_meet_in_a_nodal_quartic_its_segments_on_both() {
        // r3.5 about z and r1.5 about x through (0, 2, 0): touching at (0, 3.5, 0)
        let cyl = |point: Point3, dir: Vec3, radius: f64| BlendQuadric {
            kind: QuadricKind::Cylinder,
            point,
            dir,
            radius,
            angle: 0.0,
            side: 1.0,
            tube: 0.0,
            level: None,
        };
        let a = cyl(Point3::ZERO, Vec3::new(0.0, 0.0, 1.0), 3.5);
        let b = cyl(Point3::new(0.0, 2.0, 0.0), Vec3::new(1.0, 0.0, 0.0), 1.5);
        let node = Point3::new(0.0, 3.5, 0.0);
        let on = |phi: f64| {
            let y = 2.0 + 1.5 * det::cos(phi);
            Point3::new((3.5f64 * 3.5 - y * y).sqrt(), y, 1.5 * det::sin(phi))
        };
        let arc = nodal_quartic(
            &a,
            &b,
            node,
            on(0.3) - node,
            on(2.0 * PI - 0.3) - node,
            false,
        )
        .unwrap();
        // the ends where they were asked for, every point on both
        let end = |s: f64| {
            let point = arc.segment(s, s);
            v_eval(&point.m, 0.0) / eval(&point.w, 0.0)
        };
        let mut worst = 0.0f64;
        for i in 0..=64 {
            let x = end(f64::from(i) / 64.0);
            worst = worst.max(a.distance(x).abs()).max(b.distance(x).abs());
        }
        let seg = arc.segment(0.25, 0.5);
        assert!((v_eval(&seg.m, 0.5) / eval(&seg.w, 0.5)).distance(end(0.375)) < 1e-13);
        // A rational exact-class spine must satisfy the offsets to rounding, including
        // the last end, where the old power-basis construction lost about 1e-10.
        let rounding = crate::nurbs::math::gamma(64) * a.radius;
        assert!(worst < rounding, "{worst:e} exceeds {rounding:e}");
        assert!(end(0.0).distance(on(0.3)) < 1e-14);
        // The supplied end direction is itself rounded and its projection near the
        // cone's base ray is ill-conditioned. Keep the original endpoint-match bar;
        // exactness is proved on both offsets, coefficient by coefficient below.
        assert!(end(1.0).distance(on(2.0 * PI - 0.3)) < 1e-9);
        for i in 0..16 {
            let lo = f64::from(i) / 16.0;
            let hi = f64::from(i + 1) / 16.0;
            let curve = segment_curve(&arc.segment(lo, hi));
            assert!(
                crate::surface::implicit::curve_on_quadrics(&curve, &[a.implicit(), b.implicit()])
                    .unwrap(),
                "segment {i} is not identically on both offsets"
            );
        }
    }

    /// The identities survive changes of scale, frame, ordering and projective chart.
    #[test]
    fn nodal_quartic_identities_hold_at_other_scales_frames_and_directions() {
        for size in [1e-3, 1.0, 1e3] {
            for angle in [0.0_f64, 0.7] {
                let origin = Point3::new(7.0, -4.0, 2.0) * size;
                let rotate = |v: Vec3| {
                    Vec3::new(
                        det::cos(angle) * v.x - det::sin(angle) * v.y,
                        det::sin(angle) * v.x + det::cos(angle) * v.y,
                        v.z,
                    )
                };
                let cylinder = |point: Point3, dir: Vec3, radius: f64| BlendQuadric {
                    kind: QuadricKind::Cylinder,
                    point,
                    dir,
                    radius,
                    angle: 0.0,
                    side: 1.0,
                    tube: 0.0,
                    level: None,
                };
                for (r, rho) in [(3.5, 1.5), (7.0, 1.0)] {
                    let a = cylinder(origin, Vec3::new(0.0, 0.0, 1.0), r * size);
                    let b = cylinder(
                        origin + rotate(Vec3::new(0.0, r - rho, 0.0)) * size,
                        rotate(Vec3::new(1.0, 0.0, 0.0)),
                        rho * size,
                    );
                    let node = origin + rotate(Vec3::new(0.0, r, 0.0)) * size;
                    let from_node = |phi: f64| {
                        let y = r - rho + rho * det::cos(phi);
                        rotate(Vec3::new(
                            (r * r - y * y).sqrt(),
                            y - r,
                            rho * det::sin(phi),
                        )) * size
                    };
                    for (first, second) in [(a, b), (b, a)] {
                        for reversed in [false, true] {
                            let (from, to) = if reversed {
                                (from_node(2.0 * PI - 0.3), from_node(0.3))
                            } else {
                                (from_node(0.3), from_node(2.0 * PI - 0.3))
                            };
                            for base in [false, true] {
                                let arc =
                                    nodal_quartic(&first, &second, node, from, to, base).unwrap();
                                for i in 0..16 {
                                    let lo = f64::from(i) / 16.0;
                                    let hi = f64::from(i + 1) / 16.0;
                                    let curve = segment_curve(&arc.segment(lo, hi));
                                    assert!(
                                        crate::surface::implicit::curve_on_quadrics(&curve, &[first.implicit(), second.implicit()]).unwrap(),
                                        "size {size}, angle {angle}, radii {r}/{rho}, reversed {reversed}, base {base}, segment {i}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Non-cylinder pairs with independent closed-form intersection points.
    ///
    /// The cylinder/sphere has x²+y²=4 and z²=8-4x. For the cone/sphere,
    /// x²+y²=z² and x=-z²/2+3z-2. The cylinder/cone uses the circle
    /// (x-1)²+(z-3)²=2 and y²=z²-x². For the two cones, l=z+x, h=z-x
    /// give lh=y² and l(l-4)²=2√2 y²(y+4); t=(l-4)/y parametrizes them.
    /// Their normals agree at the stated nodes; the two cone axes are skew.
    fn other_nodal_pairs() -> [([BlendQuadric; 2], Point3, [Point3; 2]); 4] {
        let cylinder = |point, dir, radius| BlendQuadric {
            kind: QuadricKind::Cylinder,
            point,
            dir,
            radius,
            ..BlendQuadric::default()
        };
        let sphere = |point, radius| BlendQuadric {
            kind: QuadricKind::Sphere,
            point,
            radius,
            ..BlendQuadric::default()
        };
        let cone = BlendQuadric {
            kind: QuadricKind::Cone,
            dir: Vec3::new(0.0, 0.0, 1.0),
            angle: PI / 4.0,
            ..BlendQuadric::default()
        };
        let cylinder_sphere = |phi: f64| {
            let x = 2.0 * det::cos(phi);
            Point3::new(x, 2.0 * det::sin(phi), (8.0 - 4.0 * x).sqrt())
        };
        let cone_sphere = |z: f64| {
            let x = -0.5 * z * z + 3.0 * z - 2.0;
            Point3::new(x, (z * z - x * x).sqrt(), z)
        };
        let cylinder_cone = |phi: f64| {
            let x = 1.0 + 2.0_f64.sqrt() * det::cos(phi);
            let z = 3.0 + 2.0_f64.sqrt() * det::sin(phi);
            Point3::new(x, (z * z - x * x).sqrt(), z)
        };
        let cone_cone = |t: f64| {
            let c = 2.0 * 2.0_f64.sqrt();
            let y = 4.0 * (c - t * t) / (t * t * t - c);
            let l = 4.0 + t * y;
            let h = y * y / l;
            Point3::new(0.5 * (l - h), y, 0.5 * (l + h))
        };
        [
            (
                [
                    sphere(Point3::new(-2.0, 0.0, 0.0), 4.0),
                    cylinder(Point3::ZERO, Vec3::new(0.0, 0.0, 1.0), 2.0),
                ],
                Point3::new(2.0, 0.0, 0.0),
                [cylinder_sphere(0.4), cylinder_sphere(1.2)],
            ),
            (
                [sphere(Point3::new(-2.0, 0.0, 6.0), 32.0_f64.sqrt()), cone],
                Point3::new(2.0, 0.0, 2.0),
                [cone_sphere(2.6), cone_sphere(3.4)],
            ),
            (
                [
                    cylinder(
                        Point3::new(1.0, 0.0, 3.0),
                        Vec3::new(0.0, 1.0, 0.0),
                        2.0_f64.sqrt(),
                    ),
                    cone,
                ],
                Point3::new(2.0, 0.0, 2.0),
                [
                    cylinder_cone(-PI / 4.0 + 0.3),
                    cylinder_cone(-PI / 4.0 + 0.9),
                ],
            ),
            (
                [
                    cone,
                    BlendQuadric {
                        point: Point3::new(2.0, -4.0, 2.0),
                        dir: Vec3::new(-0.5, std::f64::consts::FRAC_1_SQRT_2, 0.5),
                        ..cone
                    },
                ],
                Point3::new(2.0, 0.0, 2.0),
                [cone_cone(1.6), cone_cone(1.64)],
            ),
        ]
    }

    /// Each accepted mixed pair's quartic is identically on both quadrics in either chart.
    #[test]
    fn nodal_sphere_and_cone_pairs_satisfy_both_offset_identities() {
        for (offsets, node, ends) in other_nodal_pairs() {
            for q in offsets {
                assert!(q.distance(node) < 1e-14);
                for end in ends {
                    assert!(q.distance(end) < 1e-14);
                }
            }
            for reversed in [false, true] {
                let [a, b] = if reversed {
                    [offsets[1], offsets[0]]
                } else {
                    offsets
                };
                let mut blend = ExactBlend {
                    offsets: [a, b],
                    radius: 0.125,
                    ..ExactBlend::default()
                };
                crate::blend::fillet_exact::class::classify_blend_spine(ends[0], 1e-7, &mut blend);
                assert_eq!(blend.spine, BlendSpine::NodalQuartic, "{a:?}, {b:?}");
                assert!(blend.point.distance(node) < 1e-14);
                for base in [false, true] {
                    for [from, to] in [ends, [ends[1], ends[0]]] {
                        let arc =
                            nodal_quartic(&a, &b, node, from - node, to - node, base).unwrap();
                        // The original nodal test's endpoint-correspondence bar: the
                        // supplied ray is rounded. These checks also exclude a constant
                        // node, which would satisfy both quadric equations vacuously.
                        for (t, expected) in [(0.0, from), (1.0, to)] {
                            let end = arc.segment(t, t);
                            let actual = v_eval(&end.m, 0.0) / eval(&end.w, 0.0);
                            assert!(
                                actual.distance(expected) < 1e-9,
                                "{a:?}, {b:?}, base {base}, end {t}"
                            );
                        }
                        for i in 0..16 {
                            let curve = segment_curve(
                                &arc.segment(f64::from(i) / 16.0, f64::from(i + 1) / 16.0),
                            );
                            assert!(
                                crate::surface::implicit::curve_on_quadrics(
                                    &curve,
                                    &[a.implicit(), b.implicit()]
                                )
                                .unwrap(),
                                "{a:?}, {b:?}, base {base}, segment {i}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// The analytic support with the quadric's normal, plus a regular UV for classification.
    fn quadric_support(k: &Kernel, q: BlendQuadric) -> (Surface, Point2) {
        let axis = if q.kind == QuadricKind::Sphere {
            Vec3::new(0.0, 0.0, 1.0)
        } else {
            q.dir
        };
        let x = if axis.x.abs() < 0.9 {
            Vec3::new(1.0, 0.0, 0.0)
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        };
        let x = (x - axis * x.dot(axis)).unitize().unwrap();
        let origin = if q.kind == QuadricKind::Cone {
            q.point + axis
        } else {
            q.point
        };
        let frame = Axis2Placement::new(origin, x, axis.cross(x));
        let mut surface = match q.kind {
            QuadricKind::Sphere => {
                Surface::from(Sphere::create_canonical(k, &frame, q.radius).unwrap())
            }
            QuadricKind::Cylinder => {
                Surface::from(Cone::create_canonical_cylinder(k, &frame, q.radius).unwrap())
            }
            QuadricKind::Cone => Surface::from(
                Cone::create_canonical_with_semi_angle(
                    k,
                    &frame,
                    det::tan(q.angle),
                    q.angle * 180.0 / PI,
                    Some(6.0),
                    false,
                    false,
                )
                .unwrap(),
            ),
            _ => panic!("a mixed nodal support is a sphere, cylinder or cone"),
        };
        if q.side < 0.0 {
            surface.reverse(k, SurfParamType::U).unwrap();
        }
        let uv = surface.natural_uv_domain_with_nurb(k).unwrap().mid();
        let read = BlendQuadric::from_surface(k, &surface, uv, 1e-7).unwrap();
        assert_eq!(read.kind, q.kind);
        assert_eq!(read.side, q.side);
        (surface, uv)
    }

    /// Mixed pairs retain certified definitions for both contact directions and all normal signs.
    #[test]
    fn nodal_sphere_and_cone_rounds_keep_zero_bound_definitions() {
        let k = Kernel::default();
        let radius = 0.125;
        for (offsets, node, [from, to]) in other_nodal_pairs() {
            for swapped in [false, true] {
                let offsets = if swapped {
                    [offsets[1], offsets[0]]
                } else {
                    offsets
                };
                for sides in [[1.0, 1.0], [1.0, -1.0], [-1.0, 1.0], [-1.0, -1.0]] {
                    for toward in [1.0, -1.0] {
                        let offsets = [
                            BlendQuadric {
                                side: sides[0],
                                ..offsets[0]
                            },
                            BlendQuadric {
                                side: sides[1],
                                ..offsets[1]
                            },
                        ];
                        let contact = sides.map(|side| toward * side);
                        let signed = contact.map(|sign| -radius * sign);
                        let faces = [
                            offsets[0].offset(-signed[0], 1e-7),
                            offsets[1].offset(-signed[1], 1e-7),
                        ];
                        let [(a, uv_a), (b, uv_b)] = faces.map(|face| quadric_support(&k, face));
                        let inputs = ClassInputs {
                            uv: [uv_a, uv_b],
                            offsets: signed,
                            centre: from,
                            tol: 1e-7,
                            ball_on_collapsed: false,
                            radii_can_change: false,
                        };
                        let blend = classify_supports(&k, [&a, &b], &inputs).unwrap();
                        assert_eq!(
                            blend.spine,
                            BlendSpine::NodalQuartic,
                            "{offsets:?}, {contact:?}"
                        );
                        assert_eq!(blend.contact, contact);
                        assert_eq!(blend.faces.map(|face| face.side), sides);
                        assert!(blend.point.distance(node) < inputs.tol);
                        let arc = nodal_quartic(
                            &blend.offsets[0],
                            &blend.offsets[1],
                            blend.point,
                            from - blend.point,
                            to - blend.point,
                            false,
                        )
                        .unwrap();
                        let parts = rational_spine_parts(
                            &k,
                            &blend,
                            arc.segments(0.0, 1.0),
                            true,
                            inputs.tol,
                        )
                        .unwrap();
                        let mut net = parts.surface;
                        let center_line = parts.center_line.unwrap();
                        let CurveKind::BSpline(leader) = center_line.kind() else {
                            panic!("the nodal leader is a rational quartic");
                        };
                        let domain = net.natural_uv_domain_with_nurb(&k).unwrap();
                        let round = ExactRound::create(
                            &k,
                            ExactClass::NodalQuartic,
                            [&a, &b],
                            radius,
                            Some(leader),
                            inputs,
                        )
                        .unwrap();
                        if let Err(e) = round.recertify(&k, &net) {
                            panic!("{offsets:?}, {contact:?}: {e}");
                        }
                        net.set_exact_round(Some(round));
                        assert_eq!(
                            net.procedural_blend().unwrap().exact().unwrap().bound(),
                            0.0
                        );
                        assert_eq!(net.procedural_blend().unwrap().recertify(&k).unwrap(), 0.0);
                        for i in 0..=4 {
                            let u = domain.evaluate(f64::from(i) / 4.0, 0.0).x;
                            let centre = leader.evaluate_point(u).unwrap();
                            for j in 0..=4 {
                                let p = net
                                    .evaluate_point(
                                        &k,
                                        Point2::new(u, domain.evaluate(0.0, f64::from(j) / 4.0).y),
                                    )
                                    .unwrap();
                                assert!((p.distance(centre) - radius).abs() < 1e-13);
                                if j == 0 {
                                    assert!(faces[0].distance(p) < 1e-13);
                                }
                                if j == 4 {
                                    assert!(faces[1].distance(p) < 1e-13);
                                }
                            }
                        }
                        let record = exact_to_record(&k, &net).unwrap();
                        let bytes = serde_json::to_vec(&record).unwrap();
                        let record = serde_json::from_slice(&bytes).unwrap();
                        let rebuilt = exact_rebuild(&k, &record).unwrap();
                        assert_eq!(
                            rebuilt.procedural_blend().unwrap().recertify(&k).unwrap(),
                            0.0
                        );
                    }
                }
            }
        }
    }

    /// #28718: the section of a cone with half-angle 30° about +z (apex at the origin) by a
    /// plane through (-1, 0, 0) turned `e` off a generator, and the trace's points on it at
    /// heights 17 and 19 (y > 0): the plane `cos(b) (x + 1) = sin(b) z`, b = 30° + e, meets
    /// the cone where `x = -1 + z tan b` and `y = sqrt(z^2 tan^2 30° - x^2)`.
    fn near_generator_section(e: f64) -> (BlendQuadric, BlendQuadric, [Point3; 2]) {
        let (sb, cb) = det::sin_cos(PI / 6.0 + e);
        let (s30, c30) = det::sin_cos(PI / 6.0);
        let cone = BlendQuadric {
            kind: QuadricKind::Cone,
            point: Point3::ZERO,
            dir: Vec3::new(0.0, 0.0, 1.0),
            radius: 0.0,
            angle: PI / 6.0,
            side: 1.0,
            tube: 0.0,
            level: None,
        };
        let plane = BlendQuadric {
            kind: QuadricKind::Plane,
            point: Point3::new(-1.0, 0.0, 0.0),
            dir: Vec3::new(cb, 0.0, -sb),
            radius: 0.0,
            angle: 0.0,
            side: 1.0,
            tube: 0.0,
            level: None,
        };
        let at = |z: f64| {
            let x = -1.0 + z * sb / cb;
            let r = z * s30 / c30;
            Point3::new(x, ((r - x) * (r + x)).sqrt(), z)
        };
        (cone, plane, [at(17.0), at(19.0)])
    }

    /// One quadratic segment as a curve, its weights as they are.
    fn quadratic_curve(segment: &Segment) -> BSplineCurve {
        let [mx, my, mz] = &segment.m.a;
        let points: Vec<_> = segment
            .w
            .iter()
            .enumerate()
            .map(|(j, &weight)| Point3::new(mx[j], my[j], mz[j]) / weight)
            .collect();
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 2,
            control_points: &points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[3, 3],
            knots: &[0.0, 1.0],
            knot_type: KnotType::PiecewiseBezierKnots,
            weights: Some(&segment.w),
            trim: None,
        })
        .unwrap()
    }

    /// The most of the exact check's rounding (on the plane and the cone) any segment uses, and
    /// whether all pass it.
    fn rounding_used(
        segments: &[Segment],
        plane: &BlendQuadric,
        cone: &BlendQuadric,
    ) -> (bool, f64) {
        let offsets = [plane.implicit(), cone.implicit()];
        segments
            .iter()
            .fold((true, 0.0_f64), |(all, most), segment| {
                let (within, used) = crate::surface::implicit::spine_offsets_rounding(
                    &quadratic_curve(segment),
                    &offsets,
                    [[0.0; 2]; 2],
                )
                .unwrap();
                (all && within, most.max(used))
            })
    }

    /// #28718: near a generator the section's centre runs off to `B pn / L`, and segments
    /// built about it fail the exact check of the spine on the faces' offsets once the
    /// centre is a few hundred times the spine's size; the anchored section's segments between
    /// the same points pass at every angle down to where the parabola takes over. Where both
    /// pass they are the same arcs: their points and weights agree to the check's rounding, so
    /// moving the switch moves nothing. Prints the share of the check's rounding each uses.
    #[test]
    fn a_plane_all_but_parallel_to_a_cones_generator_has_segments_the_exact_check_accepts() {
        let mut old_fails_below = None;
        for e in [
            3e-2, 1e-2, 3e-3, 1e-3, 3e-4, 1e-4, 1e-5, 1e-7, 1e-10, 2e-12, -2e-12, -1e-10, -1e-7,
            -1e-5, -1e-4, -3e-4, -1e-3, -3e-3, -1e-2, -3e-2,
        ] {
            let (cone, plane, [start, end]) = near_generator_section(e);
            let mid = (start + end) * 0.5;
            let kc = plane_section_near(plane.point, plane.dir, &cone, mid).unwrap();
            assert_ne!(kc.kind, ConicKind::Parabola, "e = {e:e}");
            let size = max2(
                (start - Point3::ZERO).length(),
                (end - Point3::ZERO).length(),
            );
            let ratio = kc.construction_ratio(size);
            let mut kc = kc;
            if kc.kind == ConicKind::Hyperbola && (start - kc.c).dot(kc.a1) < 0.0 {
                kc.branch = -1.0;
            }
            let (t0, t1) = (conic_param(&kc, start), conic_param(&kc, end));
            let ts = [t0, 0.5 * (t0 + t1), t1];
            let old = [
                conic_segment(&kc, ts[0], ts[1]),
                conic_segment(&kc, ts[1], ts[2]),
            ];
            let breaks = ts.map(|t| conic_point(&kc, t));
            let section = AnchoredSection::new(plane.point, plane.dir, &cone, mid).unwrap();
            let new = section.segments(&breaks).unwrap();
            let (old_ok, old_used) = rounding_used(&old, &plane, &cone);
            let (new_ok, new_used) = rounding_used(&new, &plane, &cone);
            eprintln!(
                "e {e:+.0e} {:?} ratio {ratio:.3e}: central {old_ok} {old_used:.3}, anchored {new_ok} {new_used:.3}",
                kc.kind
            );
            assert!(
                new_ok,
                "e = {e:e}: the anchored segments use {new_used} of the check"
            );
            if !old_ok && old_fails_below.is_none() {
                old_fails_below = Some(ratio);
            }
            if old_ok {
                // the same arcs: their control points, and their points along them, to the
                // check's rounding at the spine's size; the middle weights, a quotient of two
                // near-cancelling forms, to 1e-11
                let control = |s: &Segment, j: usize| {
                    Point3::new(s.m.a[0][j], s.m.a[1][j], s.m.a[2][j]) / s.w[j]
                };
                let along = |s: &Segment, x: f64| {
                    let basis = [(1.0 - x) * (1.0 - x), 2.0 * x * (1.0 - x), x * x];
                    let coord =
                        |row: &[f64]| row.iter().zip(basis).map(|(m, b)| m * b).sum::<f64>();
                    let weight = coord(&s.w);
                    Point3::new(coord(&s.m.a[0]), coord(&s.m.a[1]), coord(&s.m.a[2])) / weight
                };
                for (a, b) in old.iter().zip(&new) {
                    for j in 0..3 {
                        let gap = (control(a, j) - control(b, j)).length();
                        assert!(gap <= 1e-12 * size, "e = {e:e}, control point {j}: {gap:e}");
                    }
                    for x in [0.125, 0.25, 0.5, 0.75, 0.875] {
                        let gap = (along(a, x) - along(b, x)).length();
                        assert!(gap <= 1e-12 * size, "e = {e:e}, at {x}: {gap:e}");
                    }
                    let gap = (a.w[1] - b.w[1]).abs();
                    assert!(gap <= 1e-11, "e = {e:e}: weights {} and {}", a.w[1], b.w[1]);
                }
            }
        }
        eprintln!("the central segments first fail at ratio {old_fails_below:?}");
        assert!(
            old_fails_below.is_some(),
            "the band of #28718 is reproduced"
        );
    }

    /// #28718: on each side of [`EFF_ZERO`], where the parabola takes the section over, the
    /// round's spine passes the exact check. Here `L` = R t^2 + H s^2 runs at
    /// 2 (R - H) s t = sin 60° = 0.866 per radian off the generator, and the parabola takes over
    /// below `EFF_ZERO` times the section's scale `R` = cos^2 30° = 0.75, that is below 8.7e-13
    /// radians: the parabola about the trace at 5e-13 (`L` = 4.3e-13), the anchored section at
    /// 2e-12 (`L` = 1.7e-12).
    #[test]
    fn the_parabola_and_the_anchored_section_hand_over_where_l_reaches_eff_zero() {
        for (e, kind) in [(5e-13, ConicKind::Parabola), (2e-12, ConicKind::Hyperbola)] {
            for e in [e, -e] {
                let (cone, plane, [start, end]) = near_generator_section(e);
                let mid = (start + end) * 0.5;
                let kc = plane_section_near(plane.point, plane.dir, &cone, mid).unwrap();
                let segments = if kc.kind == ConicKind::Parabola {
                    let (t0, t1) = (conic_param(&kc, start), conic_param(&kc, end));
                    vec![
                        conic_segment(&kc, t0, 0.5 * (t0 + t1)),
                        conic_segment(&kc, 0.5 * (t0 + t1), t1),
                    ]
                } else {
                    AnchoredSection::new(plane.point, plane.dir, &cone, mid)
                        .unwrap()
                        .segments(&[start, mid, end])
                        .unwrap()
                };
                let (ok, used) = rounding_used(&segments, &plane, &cone);
                eprintln!("e {e:+.0e} {:?}: {ok} {used:.3}", kc.kind);
                assert_eq!(
                    kc.kind == ConicKind::Parabola,
                    kind == ConicKind::Parabola,
                    "e = {e:e}: {:?}",
                    kc.kind
                );
                assert!(ok, "e = {e:e}: {used}");
            }
        }
    }

    /// SolidCraft #44305: subdividing a rational spine segment (`unfold = true` in
    /// `spine_parts_cut`) halves the parent segment's knot span so it is exact De Casteljau knot
    /// insertion — preserving the UV domain, surface positions and `∂S/∂u` derivatives across the
    /// split knot instead of introducing a chord-ratio speed jump.
    #[test]
    fn subdividing_a_rational_spine_segment_preserves_its_parameterisation() {
        use crate::blend::fillet_exact::class::{classify_supports, ClassInputs};
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
        use crate::surface::cone::Cone;
        use crate::surface::plane::Plane;
        use crate::surface::surface::SurfaceKind;

        let k = Kernel::default();
        let radius = 0.900;
        let cyl = Surface::from(
            Cone::create_canonical_cylinder(
                &k,
                &Axis2Placement::new(
                    Point3::new(0.0, 8.0, 0.0),
                    Vec3::new(1.0, 0.0, 0.0),
                    Vec3::new(0.0, 0.0, 1.0),
                ),
                5.0,
            )
            .unwrap(),
        );
        let plane = Surface::from(
            Plane::create_canonical(&Axis2Placement::new(
                Point3::new(0.0, 2.0, -1.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 0.948_683_298_050_513_8, -0.316_227_766_016_837_94),
            ))
            .unwrap(),
        );
        let inputs = ClassInputs {
            uv: [
                plane.natural_uv_domain_with_nurb(&k).unwrap().mid(),
                cyl.natural_uv_domain_with_nurb(&k).unwrap().mid(),
            ],
            offsets: [-radius, -radius],
            centre: Point3::new(3.0, 5.0, -2.9),
            tol: 1e-6,
            ball_on_collapsed: false,
            radii_can_change: false,
        };
        let blend = classify_supports(&k, [&plane, &cyl], &inputs).unwrap();
        assert_eq!(blend.spine, BlendSpine::Conic);
        let conic = plane_section(blend.point, blend.dir, &blend.offsets[1]).unwrap();
        assert_eq!(conic.kind, ConicKind::Ellipse);
        let t_mid = conic_param(&conic, inputs.centre);
        // Span covering the near-half-turn end where `segment_net_turns_back` triggers unfolding.
        let segs = vec![
            conic_segment(&conic, t_mid - 1.1, t_mid),
            conic_segment(&conic, t_mid, t_mid + 1.1),
        ];
        let (plain, turned) =
            spine_parts_cut(&k, &blend, segs.clone(), true, inputs.tol, false).unwrap();
        let (cut, _) = spine_parts_cut(&k, &blend, segs, true, inputs.tol, true).unwrap();
        assert!(turned, "expected at least one segment to trigger unfolding");

        let span_count = |s: &Surface| match s.kind() {
            SurfaceKind::BSpline(bs) => bs.knots(SurfParamType::U, None).unwrap().0.len(),
            _ => 0,
        };
        assert!(
            span_count(&cut.surface) > span_count(&plain.surface),
            "expected unfolded surface to have more u knots"
        );

        let d_plain = plain.surface.natural_uv_domain_with_nurb(&k).unwrap();
        let d_cut = cut.surface.natural_uv_domain_with_nurb(&k).unwrap();
        assert!((d_plain.min().x - d_cut.min().x).abs() < 1e-12);
        assert!((d_plain.max().x - d_cut.max().x).abs() < 1e-12);
        assert!((d_plain.min().y - d_cut.min().y).abs() < 1e-12);
        assert!((d_plain.max().y - d_cut.max().y).abs() < 1e-12);

        let flags = EvaluateFlags::default();
        for iu in 0..=16 {
            let u = d_plain.min().x + (d_plain.max().x - d_plain.min().x) * f64::from(iu) / 16.0;
            for iv in 0..=4 {
                let v = d_plain.min().y + (d_plain.max().y - d_plain.min().y) * f64::from(iv) / 4.0;
                let a = plain
                    .surface
                    .evaluate(&k, Point2::new(u, v), 1, 1, flags)
                    .unwrap();
                let b = cut
                    .surface
                    .evaluate(&k, Point2::new(u, v), 1, 1, flags)
                    .unwrap();
                let pos_err = (a[0][0] - b[0][0]).length();
                let du_err = (a[1][0] - b[1][0]).length();
                let dv_err = (a[0][1] - b[0][1]).length();
                assert!(pos_err < 1e-10, "u={u} v={v}: pos_err={pos_err}");
                assert!(du_err < 1e-8, "u={u} v={v}: du_err={du_err}");
                assert!(dv_err < 1e-8, "u={u} v={v}: dv_err={dv_err}");
            }
        }
    }
}

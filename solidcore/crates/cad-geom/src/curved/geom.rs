//! The five surfaces and the two curves a curved part is made of, in closed form: points, the
//! signed distance to a whole surface with its gradient and foot, bounds on its second derivatives,
//! and the same along an edge as a polynomial or trigonometric profile.
use std::f64::consts::{PI, TAU};

use cad_values::Vec3;

use crate::det::DetMath;
use crate::prelude::*;
use crate::rigid::Rigid3;

use super::special::square_to;

/// A unit axis with two unit directions square to it and to each other, `e1 × e2 = a`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub o: Vec3,
    pub a: Vec3,
    pub e1: Vec3,
    pub e2: Vec3,
}

/// How near the axis a point counts as on it, against its distance from the origin.
const ON_AXIS: f64 = 1e-13;

impl Frame {
    pub fn new(o: Vec3, a: Vec3) -> Option<Self> {
        let a = a.normalized()?;
        let e1 = a.any_perp();
        Some(Self {
            o,
            a,
            e1,
            e2: a.cross(e1),
        })
    }

    /// The frame whose first direction is `toward` made square to `a`.
    pub fn toward(o: Vec3, a: Vec3, toward: Vec3) -> Option<Self> {
        let a = a.normalized()?;
        let e1 = (toward - a * toward.dot(a)).normalized()?;
        Some(Self {
            o,
            a,
            e1,
            e2: a.cross(e1),
        })
    }

    /// Height along the axis, distance from it, and the unit direction away from it (`None` on it).
    pub fn cyl(&self, x: Vec3) -> (f64, f64, Option<Vec3>) {
        let w = x - self.o;
        let z = w.dot(self.a);
        let r = w - self.a * z;
        let rho = r.len();
        let unit = (rho > ON_AXIS * (1.0 + w.len())).then(|| r / rho);
        (z, rho, unit)
    }

    /// The direction away from the axis at angle `th`.
    pub fn radial(&self, th: f64) -> Vec3 {
        let (s, c) = th.det_sin_cos();
        self.e1 * c + self.e2 * s
    }

    /// The angle of `x` about the axis, in `[0, 2π)`.
    pub fn angle(&self, x: Vec3) -> f64 {
        let w = x - self.o;
        wrap(w.dot(self.e2).det_atan2(w.dot(self.e1)))
    }

    pub fn moved(&self, t: &Rigid3) -> Self {
        Self {
            o: t.point(self.o),
            a: t.vector(self.a),
            e1: t.vector(self.e1),
            e2: t.vector(self.e2),
        }
    }
}

/// An angle in `[0, 2π)`.
pub(crate) fn wrap(x: f64) -> f64 {
    let y = x.rem_euclid(TAU);
    if y >= TAU { 0.0 } else { y }
}

/// Whether the angle `x` is in the range from `lo` turning `span` (`0 <= span <= 2π`), and how far
/// (radians) it is from the nearer end: positive inside, negative outside.
pub(crate) fn in_turn(x: f64, lo: f64, span: f64) -> f64 {
    if span >= TAU {
        return PI;
    }
    let d = wrap(x - lo);
    if d <= span {
        d.min(span - d)
    } else {
        -(d - span).min(TAU - d)
    }
}

/// The surface kinds. Radii of 0 stand for a line (a cylinder), a point (a sphere) and a circle (a
/// torus), whose distances are what an edge or a vertex is measured against.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    /// The frame's axis is the outward normal, its origin a point of the plane.
    Plane,
    Cylinder {
        r: f64,
    },
    /// Apex at the origin, the axis into the cone, the half-angle (radians).
    Cone {
        half: f64,
    },
    Sphere {
        r: f64,
    },
    Torus {
        big: f64,
        small: f64,
    },
}

/// A whole surface in a frame, and which side its faces' material is on: `sense` is +1 where the
/// outward normal points away from the axis or centre (a boss, a ball), -1 toward it (a bore, a
/// socket). A plane's frame axis is its outward normal, its sense +1.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Surf {
    pub kind: Kind,
    pub f: Frame,
    pub sense: f64,
}

/// A point against a whole surface: its signed distance (positive on the outward side), the unit
/// gradient (the outward normal at the foot), the foot (its nearest point of the surface), and how
/// far it is from where the surface's distance stops being smooth (its axis, centre, apex region).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Near {
    pub g: f64,
    pub n: Option<Vec3>,
    pub foot: Option<Vec3>,
    pub focal: f64,
}

/// Sup norms of a parametrisation's derivatives over a cell: first along each parameter, second
/// (`uu`, `uv`, `vv`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Spread {
    pub su: f64,
    pub sv: f64,
    pub uu: f64,
    pub uv: f64,
    pub vv: f64,
}

fn max_abs_cos(a: f64, b: f64) -> f64 {
    if ((a / PI).floor() - (b / PI).floor()).abs() > 0.0 || a.rem_euclid(PI) == 0.0 {
        1.0
    } else {
        a.det_cos().abs().max(b.det_cos().abs())
    }
}

fn max_abs_sin(a: f64, b: f64) -> f64 {
    max_abs_cos(a - PI / 2.0, b - PI / 2.0)
}

impl Surf {
    pub fn moved(&self, t: &Rigid3) -> Self {
        Self {
            f: self.f.moved(t),
            ..*self
        }
    }

    pub fn near(&self, x: Vec3) -> Near {
        let f = &self.f;
        let s = self.sense;
        match self.kind {
            Kind::Plane => {
                let z = (x - f.o).dot(f.a);
                Near {
                    g: z,
                    n: Some(f.a),
                    foot: Some(x - f.a * z),
                    focal: f64::INFINITY,
                }
            }
            Kind::Cylinder { r } => {
                let (z, rho, e) = f.cyl(x);
                let axis = f.o + f.a * z;
                let foot = if r == 0.0 {
                    Some(axis)
                } else {
                    e.map(|e| axis + e * r)
                };
                Near {
                    g: s * (rho - r),
                    n: e.map(|e| e * s),
                    foot,
                    focal: rho,
                }
            }
            Kind::Cone { half } => {
                let (sn, cs) = half.det_sin_cos();
                let (z, rho, e) = f.cyl(x);
                let tf = rho * sn + z * cs;
                if tf >= 0.0 {
                    let n = e.map(|e| (e * cs - f.a * sn) * s);
                    // On the axis at the apex, that is the nearest point: no circle is as near.
                    let foot = match e {
                        Some(e) => Some(f.o + (e * sn + f.a * cs) * tf),
                        None => (z <= 0.0).then_some(f.o),
                    };
                    Near {
                        g: s * (rho * cs - z * sn),
                        n,
                        foot,
                        focal: rho.min(tf),
                    }
                } else {
                    let d = (x - f.o).len();
                    Near {
                        g: s * d,
                        n: (x - f.o).normalized().map(|u| u * s),
                        foot: Some(f.o),
                        focal: d.min(-tf),
                    }
                }
            }
            Kind::Sphere { r } => {
                let w = x - f.o;
                let d = w.len();
                let u = (d > ON_AXIS * (1.0 + f.o.len())).then(|| w / d);
                let foot = if r == 0.0 {
                    Some(f.o)
                } else {
                    u.map(|u| f.o + u * r)
                };
                Near {
                    g: s * (d - r),
                    n: u.map(|u| u * s),
                    foot,
                    focal: d,
                }
            }
            Kind::Torus { big, small } => {
                let (z, rho, e) = f.cyl(x);
                let u = rho - big;
                let h = u.det_hypot(z);
                let Some(e) = e else {
                    return Near {
                        g: s * (h - small),
                        n: None,
                        foot: None,
                        focal: 0.0,
                    };
                };
                let tube = f.o + e * big;
                let dir = ((e * u + f.a * z) / h).normalized();
                let foot = if small == 0.0 {
                    Some(tube)
                } else {
                    dir.map(|d| tube + d * small)
                };
                Near {
                    g: s * (h - small),
                    n: dir.map(|d| d * s),
                    foot,
                    focal: rho.min(h),
                }
            }
        }
    }

    /// A bound on the norm of the Hessian of the signed distance over the ball of radius `r` about a
    /// point `near` describes; `None` where the ball reaches where it is not smooth.
    pub fn hess_bound(&self, near: &Near, r: f64) -> Option<f64> {
        if matches!(self.kind, Kind::Plane) {
            return Some(0.0);
        }
        let clear = near.focal - r;
        (clear > 0.0).then(|| 1.0 / clear)
    }

    // ---- parametrisation

    pub fn point(&self, u: f64, v: f64) -> Vec3 {
        self.d1(u, v).0
    }

    /// The point at `(u, v)` and its first derivatives.
    pub fn d1(&self, u: f64, v: f64) -> (Vec3, Vec3, Vec3) {
        let f = &self.f;
        match self.kind {
            Kind::Plane => (f.o + f.e1 * u + f.e2 * v, f.e1, f.e2),
            Kind::Cylinder { r } => {
                let (e, t) = (f.radial(u), f.radial(u + PI / 2.0));
                (f.o + e * r + f.a * v, t * r, f.a)
            }
            Kind::Cone { half } => {
                let (sn, cs) = half.det_sin_cos();
                let (e, t) = (f.radial(u), f.radial(u + PI / 2.0));
                (
                    f.o + (e * sn + f.a * cs) * v,
                    t * (v * sn),
                    e * sn + f.a * cs,
                )
            }
            Kind::Sphere { r } => {
                let (e, t) = (f.radial(u), f.radial(u + PI / 2.0));
                let (sp, cp) = v.det_sin_cos();
                (
                    f.o + (e * cp + f.a * sp) * r,
                    t * (r * cp),
                    (e * (-sp) + f.a * cp) * r,
                )
            }
            Kind::Torus { big, small } => {
                let (e, t) = (f.radial(u), f.radial(u + PI / 2.0));
                let (sp, cp) = v.det_sin_cos();
                (
                    f.o + e * (big + small * cp) + f.a * (small * sp),
                    t * (big + small * cp),
                    (e * (-sp) + f.a * cp) * small,
                )
            }
        }
    }

    /// The parameters of a point of the surface.
    pub fn param(&self, p: Vec3) -> [f64; 2] {
        let f = &self.f;
        let w = p - f.o;
        match self.kind {
            Kind::Plane => [w.dot(f.e1), w.dot(f.e2)],
            Kind::Cylinder { .. } => [f.angle(p), w.dot(f.a)],
            Kind::Cone { .. } => [f.angle(p), w.len()],
            Kind::Sphere { r } => [f.angle(p), (w.dot(f.a) / r).clamp(-1.0, 1.0).det_asin()],
            Kind::Torus { big, .. } => {
                let (z, rho, _) = f.cyl(p);
                [f.angle(p), wrap(z.det_atan2(rho - big))]
            }
        }
    }

    /// Sup norms of the derivatives over the cell `lo`..`hi`.
    pub fn spread(&self, lo: [f64; 2], hi: [f64; 2]) -> Spread {
        match self.kind {
            Kind::Plane => Spread {
                su: 1.0,
                sv: 1.0,
                uu: 0.0,
                uv: 0.0,
                vv: 0.0,
            },
            Kind::Cylinder { r } => Spread {
                su: r,
                sv: 1.0,
                uu: r,
                uv: 0.0,
                vv: 0.0,
            },
            Kind::Cone { half } => {
                let sn = half.det_sin();
                let t = lo[1].abs().max(hi[1].abs());
                Spread {
                    su: t * sn,
                    sv: 1.0,
                    uu: t * sn,
                    uv: sn,
                    vv: 0.0,
                }
            }
            Kind::Sphere { r } => {
                let (c, s) = (max_abs_cos(lo[1], hi[1]), max_abs_sin(lo[1], hi[1]));
                Spread {
                    su: r * c,
                    sv: r,
                    uu: r * c,
                    uv: r * s,
                    vv: r,
                }
            }
            Kind::Torus { big, small } => {
                let s = max_abs_sin(lo[1], hi[1]);
                Spread {
                    su: big + small,
                    sv: small,
                    uu: big + small,
                    uv: small * s,
                    vv: small,
                }
            }
        }
    }

    /// The outward normal at a point of the surface.
    pub fn normal(&self, p: Vec3) -> Option<Vec3> {
        self.near(p).n
    }
}

// -------------------------------------------------------------------------------------------------
// Curves

/// An edge's curve: a straight piece from `a` along `d` (unit) for `len`, measured by length; or an
/// arc about the frame's axis from the frame's first direction, turning `span` (radians), measured
/// by angle.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Curve {
    Line { a: Vec3, d: Vec3, len: f64 },
    Arc { f: Frame, r: f64, span: f64 },
}

impl Curve {
    pub fn end(&self) -> f64 {
        match *self {
            Curve::Line { len, .. } => len,
            Curve::Arc { span, .. } => span,
        }
    }

    pub fn point(&self, s: f64) -> Vec3 {
        match *self {
            Curve::Line { a, d, .. } => a + d * s,
            Curve::Arc { f, r, .. } => f.o + f.radial(s) * r,
        }
    }

    /// The derivative along the parameter.
    pub fn deriv(&self, s: f64) -> Vec3 {
        match *self {
            Curve::Line { d, .. } => d,
            Curve::Arc { f, r, .. } => f.radial(s + PI / 2.0) * r,
        }
    }

    /// How fast a point moves with the parameter.
    pub fn speed(&self) -> f64 {
        match *self {
            Curve::Line { .. } => 1.0,
            Curve::Arc { r, .. } => r,
        }
    }

    /// The parameter of the point of the curve nearest `x`, and the point; at an end where the
    /// carrier's nearest point is off the curve.
    pub fn nearest(&self, x: Vec3) -> (f64, Vec3) {
        match *self {
            Curve::Line { a, d, len } => {
                let s = (x - a).dot(d).clamp(0.0, len);
                (s, a + d * s)
            }
            Curve::Arc { f, span, .. } => {
                let (_, rho, _) = f.cyl(x);
                let th = if rho > 0.0 { f.angle(x) } else { 0.0 };
                if th <= span {
                    return (th, self.point(th));
                }
                let (p0, p1) = (self.point(0.0), self.point(span));
                if x.dist(p0) <= x.dist(p1) {
                    (0.0, p0)
                } else {
                    (span, p1)
                }
            }
        }
    }

    /// The parameter of a point of the carrier (line or circle).
    pub fn param_of(&self, p: Vec3) -> f64 {
        match *self {
            Curve::Line { a, d, .. } => (p - a).dot(d),
            Curve::Arc { f, .. } => f.angle(p),
        }
    }

    pub fn moved(&self, t: &Rigid3) -> Self {
        match *self {
            Curve::Line { a, d, len } => Curve::Line {
                a: t.point(a),
                d: t.vector(d),
                len,
            },
            Curve::Arc { f, r, span } => Curve::Arc {
                f: f.moved(t),
                r,
                span,
            },
        }
    }

    /// The carrier as a surface of radius 0: distance to the line or to the circle.
    pub fn carrier(&self) -> Surf {
        match *self {
            Curve::Line { a, d, .. } => {
                let f = Frame::new(a, d).unwrap_or(Frame {
                    o: a,
                    a: Vec3::Z,
                    e1: Vec3::X,
                    e2: Vec3::Y,
                });
                Surf {
                    kind: Kind::Cylinder { r: 0.0 },
                    f,
                    sense: 1.0,
                }
            }
            Curve::Arc { f, r, .. } => Surf {
                kind: Kind::Torus { big: r, small: 0.0 },
                f,
                sense: 1.0,
            },
        }
    }
}

// -------------------------------------------------------------------------------------------------
// Profiles along a curve

/// A function along a curve's parameter: `c0 + c1 s + c2 s²`, or for an arc
/// `c0 + c1 cos s + c2 sin s + c3 cos 2s + c4 sin 2s`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fun {
    c: [f64; 5],
    trig: bool,
}

/// A function's range over an interval and the sup norms of its first two derivatives there.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Range {
    pub lo: f64,
    pub hi: f64,
    pub d1: f64,
    pub d2: f64,
}

impl Fun {
    pub fn at(&self, s: f64) -> (f64, f64) {
        let c = &self.c;
        if self.trig {
            let ((s1, c1), (s2, c2)) = (s.det_sin_cos(), (2.0 * s).det_sin_cos());
            (
                c[0] + c[1] * c1 + c[2] * s1 + c[3] * c2 + c[4] * s2,
                -c[1] * s1 + c[2] * c1 - 2.0 * c[3] * s2 + 2.0 * c[4] * c2,
            )
        } else {
            (c[0] + c[1] * s + c[2] * s * s, c[1] + 2.0 * c[2] * s)
        }
    }

    /// Over `[lo, hi]`.
    pub fn range(&self, lo: f64, hi: f64) -> Range {
        let m = 0.5 * (lo + hi);
        let h = 0.5 * (hi - lo);
        let (v, d) = self.at(m);
        let c = &self.c;
        if self.trig {
            let (m1, m2) = (c[1].det_hypot(c[2]), c[3].det_hypot(c[4]));
            let d2 = m1 + 4.0 * m2;
            let d1 = (d.abs() + d2 * h).min(m1 + 2.0 * m2);
            let spread = d.abs() * h + 0.5 * d2 * h * h;
            let (full_lo, full_hi) = (c[0] - m1 - m2, c[0] + m1 + m2);
            Range {
                lo: (v - spread).max(full_lo),
                hi: (v + spread).min(full_hi),
                d1,
                d2,
            }
        } else {
            let f = |s: f64| c[0] + c[1] * s + c[2] * s * s;
            let (mut a, mut b) = (f(lo).min(f(hi)), f(lo).max(f(hi)));
            if c[2] != 0.0 {
                let vx = -c[1] / (2.0 * c[2]);
                if vx > lo && vx < hi {
                    a = a.min(f(vx));
                    b = b.max(f(vx));
                }
            }
            let d1 = (c[1] + 2.0 * c[2] * lo)
                .abs()
                .max((c[1] + 2.0 * c[2] * hi).abs());
            Range {
                lo: a,
                hi: b,
                d1,
                d2: 2.0 * c[2].abs(),
            }
        }
    }
}

/// A curve against a surface's frame: the height along its axis and either the squared distance
/// from the axis (round surfaces) or from the origin (spheres and points).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Profile {
    pub z: Fun,
    pub q: Fun,
}

pub(crate) fn profile(curve: &Curve, surf: &Surf) -> Profile {
    let (o, ax) = (surf.f.o, surf.f.a);
    let from_centre = matches!(surf.kind, Kind::Sphere { .. });
    match *curve {
        Curve::Line { a, d, .. } => {
            let w = a - o;
            let (z0, z1) = (w.dot(ax), d.dot(ax));
            let z = Fun {
                c: [z0, z1, 0.0, 0.0, 0.0],
                trig: false,
            };
            let q = if from_centre {
                [w.len2(), 2.0 * w.dot(d), 1.0, 0.0, 0.0]
            } else {
                // From what is square to the axis: the squared height taken off the squared length
                // loses the rest where the axis's origin is far along it.
                let (w, d) = (square_to(w, ax), square_to(d, ax));
                [w.len2(), 2.0 * w.dot(d), d.len2(), 0.0, 0.0]
            };
            Profile {
                z,
                q: Fun { c: q, trig: false },
            }
        }
        Curve::Arc { f, r, .. } => {
            let w = f.o - o;
            let (z0, al, be) = (w.dot(ax), r * f.e1.dot(ax), r * f.e2.dot(ax));
            // The squared distance from the origin, `w` being the way from it to the centre; with only
            // what of `w` is square to the axis, the one from the axis, but for the arc's own heights.
            let from = |w: Vec3| {
                [
                    w.len2() + r * r,
                    2.0 * r * w.dot(f.e1),
                    2.0 * r * w.dot(f.e2),
                    0.0,
                    0.0,
                ]
            };
            let z = Fun {
                c: [z0, al, be, 0.0, 0.0],
                trig: true,
            };
            // (al cos + be sin)² = (al² + be²)/2 + (al² - be²)/2 cos 2s + al be sin 2s
            let q = if from_centre {
                from(w)
            } else {
                let d = from(square_to(w, ax));
                [
                    d[0] - 0.5 * (al * al + be * be),
                    d[1],
                    d[2],
                    -0.5 * (al * al - be * be),
                    -al * be,
                ]
            };
            Profile {
                z,
                q: Fun { c: q, trig: true },
            }
        }
    }
}

/// The signed distance from a surface along a curve, at the middle of an interval: its value, its
/// derivative, and a bound on its second derivative over the interval (`None` where the interval
/// reaches where the distance is not smooth).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Along {
    pub f1: f64,
    pub k: Option<f64>,
}

/// `√q` from a function's range: its bounds `(lo, hi)`, and bounds on its first and second
/// derivatives; `None` where `q` may reach 0.
fn root(r: &Range) -> Option<(f64, f64, f64, f64)> {
    if r.lo <= 0.0 {
        return None;
    }
    let (lo, hi) = (r.lo.sqrt(), r.hi.max(r.lo).sqrt());
    let d1 = r.d1 / (2.0 * lo);
    let d2 = r.d2 / (2.0 * lo) + r.d1 * r.d1 / (4.0 * r.lo * lo);
    Some((lo, hi, d1, d2))
}

pub(crate) fn along(surf: &Surf, p: &Profile, lo: f64, hi: f64) -> Along {
    let m = 0.5 * (lo + hi);
    let (zv, z1) = p.z.at(m);
    let (qv, q1) = p.q.at(m);
    let (zr, qr) = (p.z.range(lo, hi), p.q.range(lo, hi));
    let s = surf.sense;
    let rho = qv.max(0.0).sqrt();
    let rho1 = if rho > 0.0 { q1 / (2.0 * rho) } else { 0.0 };
    match surf.kind {
        Kind::Plane => Along {
            f1: z1,
            k: Some(zr.d2),
        },
        Kind::Cylinder { .. } | Kind::Sphere { .. } => Along {
            f1: s * rho1,
            k: root(&qr).map(|x| x.3),
        },
        Kind::Cone { half } => {
            let (sn, cs) = half.det_sin_cos();
            let tf = rho * sn + zv * cs;
            if tf < 0.0 {
                let d = (qv + zv * zv).sqrt();
                let d1 = if d > 0.0 {
                    (0.5 * q1 + zv * z1) / d
                } else {
                    0.0
                };
                return Along {
                    f1: s * d1,
                    k: None,
                };
            }
            let k = root(&qr)
                .filter(|r| r.0 * sn + zr.lo * cs > 0.0)
                .map(|r| r.3 * cs + zr.d2 * sn);
            Along {
                f1: s * (rho1 * cs - z1 * sn),
                k,
            }
        }
        Kind::Torus { big, .. } => {
            let u = rho - big;
            let h = u.det_hypot(zv);
            let f1 = if h > 0.0 {
                (u * rho1 + zv * z1) / h
            } else {
                0.0
            };
            let k = root(&qr).and_then(|(rlo, rhi, r1, r2)| {
                let (ulo, uhi) = (rlo - big, rhi - big);
                let umax = ulo.abs().max(uhi.abs());
                let umin = if ulo <= 0.0 && uhi >= 0.0 {
                    0.0
                } else {
                    ulo.abs().min(uhi.abs())
                };
                let zmax = zr.lo.abs().max(zr.hi.abs());
                let zmin = if zr.lo <= 0.0 && zr.hi >= 0.0 {
                    0.0
                } else {
                    zr.lo.abs().min(zr.hi.abs())
                };
                let hlo = umin.det_hypot(zmin);
                (hlo > 0.0).then(|| {
                    let first = umax * r1 + zmax * zr.d1;
                    (r1 * r1 + umax * r2 + zr.d1 * zr.d1 + zmax * zr.d2) / hlo
                        + first * first / (hlo * hlo * hlo)
                })
            });
            Along { f1: s * f1, k }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The squared distance from an axis along a line and an arc is the same wherever along the axis
    /// its origin is, however far: only what is square to the axis goes into it.
    #[test]
    fn the_distance_from_an_axis_does_not_depend_on_where_its_origin_is() {
        let line = Curve::Line {
            a: Vec3::new(-0.5, 0.5, 0.5),
            d: Vec3::X,
            len: 1.0,
        };
        let arc = Curve::Arc {
            f: Frame::new(Vec3::new(0.4, -0.3, 0.5), Vec3::new(0.3, 0.2, 1.0)).unwrap(),
            r: 0.7,
            span: 2.0,
        };
        for from in [0.0, -1e4, 1e6, -1e8] {
            let axis = Surf {
                kind: Kind::Cylinder { r: 0.1 },
                f: Frame::new(Vec3::Z * from, Vec3::Z).unwrap(),
                sense: 1.0,
            };
            for curve in [line, arc] {
                let q = profile(&curve, &axis).q;
                for i in 0..=8 {
                    let s = curve.end() * f64::from(i) / 8.0;
                    let p = curve.point(s);
                    let (found, truth) = (q.at(s).0, p.x * p.x + p.y * p.y);
                    assert!(
                        (found - truth).abs() < 1e-14,
                        "origin at {from}, {s} along {curve:?}: {found}, true {truth}"
                    );
                }
            }
        }
    }
}

//! Surfaces of portable B-rep faces with a parameter chart, inversion, ray intersection and
//! analytic recognition. Planes are closed form; revolutions are reduced to their 2D profile;
//! spline surfaces use Newton iterations seeded from a sample grid. Records' surfaces are unbounded:
//! a cylinder, cone, sphere, torus or revolution gets its chart's bounds from its face.

// Moved from SolidCraft's `crates/geom/src/hlr` as it was, so the move reads line for line against
// it: the pedantic restyling these would ask for waits for a change of its own. A comparison that
// is not true takes the refusing branch, so a NaN is refused too.
#![allow(
    clippy::neg_cmp_op_on_partial_ord,
    clippy::cast_lossless,
    clippy::single_match_else,
    clippy::manual_let_else,
    clippy::semicolon_if_nothing_returned,
    clippy::type_complexity,
    clippy::match_same_arms,
    clippy::items_after_statements,
    clippy::redundant_closure_for_method_calls,
    clippy::nonminimal_bool,
    clippy::option_if_let_else,
    clippy::map_unwrap_or,
    clippy::unnecessary_wraps,
    clippy::doc_markdown
)]

use super::body::Face;
use super::curve::{as_circle, frame_axes, v3, C3};
use super::spline::{project, Cut, Hom, NurbsSurface};
use super::vec::V3;
use super::HlrError;
use crate::eval::form;
use crate::eval::SurfaceEval;
use crate::eval::{Curve, Frame, Surface};
use crate::math::det;
use crate::math::Vec3;
use crate::nurbs::math::gamma;
use std::sync::OnceLock;

const TAU: f64 = std::f64::consts::TAU;

#[derive(Clone, Debug)]
pub(crate) struct Rev {
    o: Vec3,
    pub a: Vec3,
    e1: Vec3,
    e2: Vec3,
    profile: C3,
    dom: [f64; 2],
    theta: [f64; 2],
    closed: bool,
    /// Profile samples `[s, r, h]`.
    samples: Vec<[f64; 3]>,
    pub rmax: f64,
    hrange: [f64; 2],
    /// A tighter box of the surface when it was charted from a spline patch: that patch's
    /// control hull, which a part turn fills less than the turned profile's box does.
    hull: Option<(Vec3, Vec3)>,
    /// How far the true axis may lie from `o` and `a` (moved and tilted, in length at the
    /// profile): 0 for an axis given as data, the net's proof allowance when the axis was found
    /// from a spline patch ([`one_turn`]).
    axis_slack: f64,
}

#[derive(Clone, Debug)]
pub(crate) struct Nurbs {
    s: NurbsSurface,
    dom: [[f64; 2]; 2],
    pub(super) g: usize,
    /// `(g+1)²` samples, u fastest.
    grid: Vec<Vec3>,
    /// Where the patch lies over each cell of the grid, built by the first ray that needs it.
    cells: OnceLock<Cells>,
}

/// Where a spline patch lies, cell by cell of its sample grid, so a ray looks for a crossing only
/// in the cells it can cross.
///
/// Over one cell the patch lies in the hull of the control points of its part there, so within
/// `reach` of the hull of the cell's four corners, `reach` being the farthest of those control
/// points from a point of that hull. A ray farther than that from the corners' hull does not
/// cross the patch in the cell.
#[derive(Clone, Debug)]
struct Cells {
    /// Of each cell, u fastest; infinite where the part could not be cut.
    reach: Vec<f64>,
    /// Boxes over blocks of two by two cells, then of two by two of those, up to one over all:
    /// the blocks along each side, and the boxes, u fastest.
    levels: Vec<(usize, Vec<(Vec3, Vec3)>)>,
    /// No point of the patch is farther from the origin: what a test's rounding grows with.
    size: f64,
}

#[derive(Clone, Debug)]
pub(crate) enum S3 {
    Plane { o: Vec3, u: Vec3, v: Vec3, n: Vec3 },
    Rev(Box<Rev>),
    Nurbs(Box<Nurbs>),
}

/// What a surface is, when it is a quadric or torus regardless of its record.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Analytic {
    Plane,
    /// A point on the axis, unit axis, radius.
    Cylinder {
        p: Vec3,
        a: Vec3,
        r: f64,
    },
    /// Apex, unit axis (opening direction), half angle.
    Cone {
        apex: Vec3,
        a: Vec3,
        half: f64,
    },
    Sphere {
        c: Vec3,
        r: f64,
    },
    Torus {
        c: Vec3,
        a: Vec3,
        major: f64,
        minor: f64,
    },
    Other,
}

impl Analytic {
    /// Distance from `q` to the whole surface (a cone's nappe near `q`); infinite for planes
    /// and other surfaces, which are not checked this way.
    fn distance(&self, q: Vec3) -> f64 {
        let rh = |o: Vec3, a: Vec3| {
            let w = q - o;
            let h = w.dot(a);
            ((w - a * h).len(), h)
        };
        match *self {
            Analytic::Cylinder { p, a, r } => (rh(p, a).0 - r).abs(),
            Analytic::Cone { apex, a, half } => {
                let (rho, h) = rh(apex, a);
                (rho * det::cos(half) - h * det::sin(half)).abs()
            }
            Analytic::Sphere { c, r } => (q.dist(c) - r).abs(),
            Analytic::Torus { c, a, major, minor } => {
                let (rho, h) = rh(c, a);
                (det::hypot(rho - major, h) - minor).abs()
            }
            Analytic::Plane | Analytic::Other => f64::INFINITY,
        }
    }

    /// The degree of the surface's implicit equation: 2 for quadrics, 4 for a torus.
    fn implicit_degree(&self) -> usize {
        match self {
            Analytic::Torus { .. } => 4,
            _ => 2,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Hit {
    pub lam: f64,
    pub uv: [f64; 2],
    pub grazing: bool,
}

fn perp(a: Vec3) -> Vec3 {
    a.any_perp().normalized().unwrap_or(Vec3::new(1., 0., 0.))
}

impl S3 {
    /// An estimate of the heap the surface owns: a revolution's profile and samples, a spline
    /// patch's net, evaluator and sample grid.
    pub(crate) fn heap_bytes(&self) -> usize {
        use std::mem::size_of;
        match self {
            S3::Plane { .. } => 0,
            S3::Rev(r) => {
                size_of::<Rev>()
                    + r.profile.heap_bytes()
                    + r.samples.capacity() * size_of::<[f64; 3]>()
            }
            S3::Nurbs(n) => {
                size_of::<Nurbs>()
                    + n.s.heap_bytes()
                    + n.grid.capacity() * size_of::<Vec3>()
                    // Its cells' bounds, counted before a ray builds them too: a number a
                    // cell, and a box for every four cells, every four of those, and so on.
                    + n.g * n.g * (size_of::<f64>() + size_of::<(Vec3, Vec3)>() / 3)
            }
        }
    }

    /// The chart of a face: its surface, in its own parameters where it is a plane or a spline
    /// and in angle and height (angle and angle) where it is a cylinder, cone, sphere or torus,
    /// over the part its NURBS form spans ([`Face::domain`]). A ball corner has no (u, v) of its
    /// own: its chart is its NURBS form, the patch, on the sphere [`ball_sphere`] reads from its
    /// label.
    pub fn of_face(face: &Face) -> Result<S3, HlrError> {
        let surface = match (&face.surface, &face.nurbs) {
            (Surface::BallPatch { .. }, Some(patch)) => patch,
            (Surface::BallPatch { .. }, None) => {
                return Err(HlrError::Invalid("ball patch without its form"))
            }
            (label, _) => label,
        };
        Ok(match surface {
            Surface::Plane {
                origin,
                u_axis,
                v_axis,
            } => {
                let (u, v) = (v3(*u_axis), v3(*v_axis));
                let n = u
                    .cross(v)
                    .normalized()
                    .ok_or(HlrError::Unsupported("degenerate plane"))?;
                S3::Plane {
                    o: v3(*origin),
                    u,
                    v,
                    n,
                }
            }
            // The plane through three points: parameter (1, 0) at `u_point`, (0, 1) at `v_point`.
            Surface::PlaneThrough {
                origin,
                u_point,
                v_point,
            } => {
                let o = v3(*origin);
                let (u, v) = (v3(*u_point) - o, v3(*v_point) - o);
                let n = u
                    .cross(v)
                    .normalized()
                    .ok_or(HlrError::Unsupported("degenerate plane"))?;
                S3::Plane { o, u, v, n }
            }
            Surface::Spline {
                u_knots,
                v_knots,
                points,
            } => {
                let h = points
                    .iter()
                    .map(|r| r.iter().map(|p| [p[0], p[1], p[2], 1.]).collect())
                    .collect::<Vec<Vec<_>>>();
                S3::Nurbs(Box::new(Nurbs::new(u_knots, v_knots, &h)?))
            }
            Surface::RationalSpline {
                u_knots,
                v_knots,
                homogeneous,
            } => S3::Nurbs(Box::new(Nurbs::new(u_knots, v_knots, homogeneous)?)),
            Surface::PlacedRevolution { .. } => placed_revolution(face)?,
            label => S3::bounded(label, form_box(face, label)?)?,
        })
    }

    /// A cylinder, cone, sphere or torus over `[angle, along]`: `along` the height on the frame's
    /// axis of a cylinder or cone, the latitude of a sphere, a torus's tube angle from the frame
    /// (its tube start counted in).
    pub fn bounded(s: &Surface, [angle, along]: [[f64; 2]; 2]) -> Result<S3, HlrError> {
        let rev = match s {
            Surface::Cylinder { frame, radius } => {
                let (o, x, _, z) = axes(frame);
                let line = C3::Line {
                    a: o + x * *radius + z * along[0],
                    b: o + x * *radius + z * along[1],
                };
                Rev::new(o, z, Some(x), line, angle)?
            }
            Surface::Cone {
                frame,
                radius_at_origin,
                half_angle,
            } => {
                let (o, x, _, z) = axes(frame);
                let r = |h: f64| radius_at_origin + h * det::tan(*half_angle);
                let line = C3::Line {
                    a: o + x * r(along[0]) + z * along[0],
                    b: o + x * r(along[1]) + z * along[1],
                };
                Rev::new(o, z, Some(x), line, angle)?
            }
            Surface::Sphere { frame, radius } => {
                let (o, x, _, z) = axes(frame);
                let arc = C3::Arc {
                    o,
                    x,
                    y: z,
                    r: [*radius, *radius],
                    range: along,
                };
                Rev::new(o, z, Some(x), arc, angle)?
            }
            Surface::Torus {
                frame,
                major_radius,
                minor_radius,
                ..
            } => {
                let (o, x, _, z) = axes(frame);
                let arc = C3::Arc {
                    o: o + x * *major_radius,
                    x,
                    y: z,
                    r: [*minor_radius, *minor_radius],
                    range: along,
                };
                Rev::new(o, z, Some(x), arc, angle)?
            }
            _ => return Err(HlrError::Unsupported("surface chart")),
        };
        Ok(S3::Rev(Box::new(rev)))
    }

    /// The recognised quadric or torus as a revolution chart: closed-form inversion and exact
    /// points for trimming, whatever record (spline, rational spline) the face was stored as.
    /// `h` bounds the axial extent of cylinders and cones (the face's boundary along the axis) and
    /// the tube angle of a torus ([`outer_tube`], or a whole turn); `toward` points from a sphere's
    /// centre to the face.
    pub fn from_analytic(an: &Analytic, h: [f64; 2], toward: Vec3) -> Option<S3> {
        let rev = match *an {
            Analytic::Cylinder { p, a, r } => {
                let e1 = perp(a);
                Rev::new(
                    p,
                    a,
                    Some(e1),
                    C3::Line {
                        a: p + e1 * r + a * h[0],
                        b: p + e1 * r + a * h[1],
                    },
                    [0., TAU],
                )
            }
            Analytic::Cone { apex, a, half } => {
                let e1 = perp(a);
                let at = |x: f64| apex + a * x + e1 * (x * det::tan(half));
                Rev::new(
                    apex,
                    a,
                    Some(e1),
                    C3::Line {
                        a: at(h[0].max(0.)),
                        b: at(h[1].max(0.)),
                    },
                    [0., TAU],
                )
            }
            Analytic::Sphere { c, r } => {
                // An axis square to the patch's direction keeps the poles off the patch.
                let a = perp(toward);
                let e1 = toward.normalized().unwrap_or_else(|| perp(a));
                let half = std::f64::consts::FRAC_PI_2;
                Rev::new(
                    c,
                    a,
                    Some(e1),
                    C3::Arc {
                        o: c,
                        x: e1,
                        y: a,
                        r: [r, r],
                        range: [-half, half],
                    },
                    [0., TAU],
                )
            }
            Analytic::Torus { c, a, major, minor } => {
                let e1 = perp(a);
                Rev::new(
                    c,
                    a,
                    Some(e1),
                    C3::Arc {
                        o: c + e1 * major,
                        x: e1,
                        y: a,
                        r: [minor, minor],
                        range: h,
                    },
                    [0., TAU],
                )
            }
            Analytic::Plane | Analytic::Other => return None,
        };
        rev.ok().map(|r| S3::Rev(Box::new(r)))
    }

    /// A box that contains the whole surface for certain: the control-point hull of a spline
    /// (weights are positive), the turned profile's hull for a revolution (the spline's hull for
    /// one charted from a spline patch); `None` for planes.
    pub fn bound(&self) -> Option<(Vec3, Vec3)> {
        let hull = |pts: &mut dyn Iterator<Item = Vec3>| {
            pts.fold(None, |acc: Option<(Vec3, Vec3)>, p| {
                Some(acc.map_or((p, p), |(lo, hi)| (lo.min(p), hi.max(p))))
            })
        };
        match self {
            S3::Plane { .. } => None,
            S3::Nurbs(n) => hull(&mut n.s.homogeneous().iter().filter_map(project)),
            S3::Rev(r) if r.hull.is_some() => r.hull,
            S3::Rev(r) => {
                // Radial distance is convex, so its maximum over the profile's hull is at a vertex.
                let pts: Vec<Vec3> = match &r.profile {
                    C3::Line { a, b } => vec![*a, *b],
                    C3::Polyline(p) => p.clone(),
                    C3::Spline { points, .. } => points
                        .iter()
                        .filter(|h| h[3] > 0.)
                        .map(|h| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]))
                        .collect(),
                    C3::Arc {
                        o, x, y, r: rad, ..
                    } => {
                        // The whole circle's bounding square in its plane.
                        let m = rad[0].max(rad[1]);
                        vec![
                            *o + *x * m + *y * m,
                            *o + *x * m - *y * m,
                            *o - *x * m + *y * m,
                            *o - *x * m - *y * m,
                        ]
                    }
                };
                let (mut rmax, mut h0, mut h1) = (0f64, f64::MAX, f64::MIN);
                for p in &pts {
                    let w = *p - r.o;
                    let h = w.dot(r.a);
                    rmax = rmax.max((w - r.a * h).len());
                    h0 = h0.min(h);
                    h1 = h1.max(h);
                }
                if !(h1 >= h0) {
                    return None;
                }
                let (c0, c1) = (r.o + r.a * h0, r.o + r.a * h1);
                let ext = |k: f64| rmax * (1. - k * k).max(0.).sqrt();
                let e = Vec3::new(ext(r.a.x), ext(r.a.y), ext(r.a.z));
                Some((c0.min(c1) - e, c0.max(c1) + e))
            }
        }
    }

    /// Silhouette points of a revolution for direction `d`, traced along the profile: at each
    /// profile parameter the normal is perpendicular to `d` at up to two angles. Returns
    /// polylines of exact points with their chord deviation, and exact circles when `d` is the axis.
    /// With each curve come its turns: the parameters where it may pass from in front to behind on
    /// the surface itself, touching another silhouette there rather than crossing it.
    pub fn rev_silhouette(&self, d: Vec3) -> Vec<(C3, f64, Vec<f64>)> {
        let S3::Rev(r) = self else { return Vec::new() };
        r.silhouette(d)
    }

    /// A spline patch whose control points all lie in one plane (to `tol` of its size) as that
    /// plane; the convex hull property puts the whole patch in it.
    pub fn flat(&self, tol: f64) -> Option<S3> {
        let S3::Nurbs(n) = self else { return None };
        let pts: Vec<Vec3> = n.s.homogeneous().iter().filter_map(project).collect();
        let o = *pts.first()?;
        let far = |key: &dyn Fn(Vec3) -> f64| {
            pts.iter()
                .copied()
                .max_by(|a, b| key(*a).total_cmp(&key(*b)))
        };
        let p1 = far(&|p| p.dist(o))?;
        let u = (p1 - o).normalized()?;
        let p2 = far(&|p| (p - o).cross(u).len())?;
        let nrm = u.cross(p2 - o).normalized()?;
        let size = (p1 - o).len();
        pts.iter()
            .all(|p| (*p - o).dot(nrm).abs() <= tol * size)
            .then(|| S3::Plane {
                o,
                u,
                v: nrm.cross(u),
                n: nrm,
            })
    }

    pub fn domain(&self) -> [[f64; 2]; 2] {
        match self {
            S3::Plane { .. } => [[f64::NEG_INFINITY, f64::INFINITY]; 2],
            S3::Rev(r) => [r.theta, r.dom],
            S3::Nurbs(n) => n.dom,
        }
    }

    pub fn periods(&self) -> [Option<f64>; 2] {
        match self {
            S3::Rev(r) => [
                ((r.theta[1] - r.theta[0]) >= TAU - 1e-9).then_some(TAU),
                r.closed.then_some(r.dom[1] - r.dom[0]),
            ],
            _ => [None, None],
        }
    }

    pub fn point(&self, uv: [f64; 2]) -> Vec3 {
        match self {
            S3::Plane { o, u, v, .. } => *o + *u * uv[0] + *v * uv[1],
            S3::Rev(r) => r.point(uv),
            S3::Nurbs(n) => n.point(uv),
        }
    }

    pub fn partials(&self, uv: [f64; 2]) -> (Vec3, Vec3) {
        match self {
            S3::Plane { u, v, .. } => (*u, *v),
            _ => {
                let d = self.domain();
                let fd = |k: usize| {
                    let span = super::vec::at(d, k)[1] - super::vec::at(d, k)[0];
                    let h = span * 1e-6;
                    let lo = if super::vec::at(self.periods(), k).is_some() {
                        super::vec::at(uv, k) - h
                    } else {
                        (super::vec::at(uv, k) - h).max(super::vec::at(d, k)[0])
                    };
                    let hi = if super::vec::at(self.periods(), k).is_some() {
                        super::vec::at(uv, k) + h
                    } else {
                        (super::vec::at(uv, k) + h).min(super::vec::at(d, k)[1])
                    };
                    let (mut a, mut b) = (uv, uv);
                    super::vec::set(&mut a, k, lo);
                    super::vec::set(&mut b, k, hi);
                    if hi - lo <= 0. {
                        Vec3::ZERO
                    } else {
                        (self.point(b) - self.point(a)) / (hi - lo)
                    }
                };
                (fd(0), fd(1))
            }
        }
    }

    /// The chart normal `Su x Sv`, unit, or `None` at a singular point.
    pub fn normal(&self, uv: [f64; 2]) -> Option<Vec3> {
        match self {
            S3::Plane { n, .. } => Some(*n),
            _ => {
                let (su, sv) = self.partials(uv);
                su.cross(sv).normalized()
            }
        }
    }

    /// Chart coordinates of a point on (or very near) the surface. `hint` guides spline
    /// Newton iterations and the choice of periodic branch.
    pub fn inverse(&self, p: Vec3, hint: Option<[f64; 2]>) -> Option<[f64; 2]> {
        match self {
            S3::Plane { o, u, v, .. } => {
                let w = p - *o;
                let (uu, uv, vv) = (u.dot(*u), u.dot(*v), v.dot(*v));
                let det = uu * vv - uv * uv;
                if det.abs() <= 1e-300 {
                    return None;
                }
                let (bu, bv) = (w.dot(*u), w.dot(*v));
                Some([(bu * vv - bv * uv) / det, (bv * uu - bu * uv) / det])
            }
            S3::Rev(r) => r.inverse(p, hint),
            S3::Nurbs(n) => n.inverse(p, hint),
        }
    }

    /// Ray hits along unit `d` from `p0` with `lam` in `range` (the face's box along the ray).
    pub fn ray(&self, p0: Vec3, d: Vec3, range: [f64; 2], out: &mut Vec<Hit>) {
        match self {
            S3::Plane { n, .. } => {
                let nd = n.dot(d);
                if nd.abs() < 1e-12 {
                    return;
                }
                let lam = n.dot(self.point([0., 0.]) - p0) / nd;
                if lam >= range[0] && lam <= range[1] {
                    if let Some(uv) = self.inverse(p0 + d * lam, None) {
                        out.push(Hit {
                            lam,
                            uv,
                            grazing: nd.abs() < 1e-6,
                        });
                    }
                }
            }
            S3::Rev(r) => r.ray(p0, d, range, out),
            S3::Nurbs(n) => n.ray(p0, d, range, out),
        }
    }

    /// Ray hits using the recognised analytic form when there is one (closed form for
    /// quadrics, a sampled quartic for tori), else the record's own intersection.
    pub fn ray_as(&self, an: &Analytic, p0: Vec3, d: Vec3, range: [f64; 2], out: &mut Vec<Hit>) {
        let lams = match *an {
            Analytic::Cylinder { p, a, r } => {
                let (w, v) = (p0 - p, d - a * d.dot(a));
                let w = w - a * w.dot(a);
                quadratic(v.dot(v), 2. * v.dot(w), w.dot(w) - r * r)
            }
            Analytic::Cone { apex, a, half } => {
                let w = p0 - apex;
                let c2 = det::powi(det::cos(half), 2);
                let (da, wa) = (d.dot(a), w.dot(a));
                let roots = quadratic(
                    da * da - c2,
                    2. * (da * wa - c2 * d.dot(w)),
                    wa * wa - c2 * w.dot(w),
                );
                roots
                    .into_iter()
                    .filter(|(l, _)| (w + d * *l).dot(a) >= 0.)
                    .collect()
            }
            Analytic::Sphere { c, r } => {
                let w = p0 - c;
                quadratic(1., 2. * d.dot(w), w.dot(w) - r * r)
            }
            Analytic::Torus { c, a, major, minor } => {
                torus_roots(p0 - c, d, a, major, minor, range)
            }
            Analytic::Plane | Analytic::Other => return self.ray(p0, d, range, out),
        };
        for (lam, grazing) in lams {
            if lam >= range[0] && lam <= range[1] {
                // The analytic surface extends past this record's domain: keep hits on it only.
                let p = p0 + d * lam;
                if let Some(uv) = self
                    .inverse(p, None)
                    .filter(|uv| self.point(*uv).dist(p) <= 1e-7 * (1. + p.len()))
                {
                    out.push(Hit { lam, uv, grazing });
                }
            }
        }
    }

    /// Where the sight line along `d` through `p`, a point of the outline just past its `cusp`, meets
    /// the sheet that comes back in front of it: near the cusp that is twice as far on the cusp's
    /// other side. `None` where the search from there finds nothing in front of `p`.
    pub fn sheet_in_front(&self, cusp: Vec3, p: Vec3, d: Vec3) -> Option<[f64; 2]> {
        let at = self.inverse(cusp, None)?;
        let q = self.inverse(p, Some(at))?;
        let mut uv = [3. * at[0] - 2. * q[0], 3. * at[1] - 2. * q[1]];
        let depth = (p - cusp).dot(d);
        let ep = perp(d);
        let eq = d.cross(ep);
        for _ in 0..22 {
            let off = self.point(uv) - p;
            let (f, g) = (off.dot(ep), off.dot(eq));
            let (su, sv) = self.partials(uv);
            let (a, b, c, e) = (su.dot(ep), sv.dot(ep), su.dot(eq), sv.dot(eq));
            let det = a * e - b * c;
            let step = [(f * e - g * b) / det, (g * a - f * c) / det];
            uv = [uv[0] - step[0], uv[1] - step[1]];
            if !(uv[0].is_finite() && uv[1].is_finite()) {
                return None;
            }
            // On the sight line, and nearer the viewer than the cusp.
            if f.abs() + g.abs() <= 1e-3 * depth {
                let within = (0..2).all(|k| {
                    let (x, [lo, hi]) = (super::vec::at(uv, k), super::vec::at(self.domain(), k));
                    super::vec::at(self.periods(), k).is_some() || (x >= lo && x <= hi)
                });
                return (within && off.dot(d) < -depth).then_some(uv);
            }
        }
        None
    }

    /// Which analytic surface this is, checked at sample points to `tol` relative to its size.
    pub fn analytic(&self, tol: f64) -> Analytic {
        match self {
            S3::Plane { .. } => Analytic::Plane,
            S3::Rev(r) => r.analytic(tol),
            S3::Nurbs(n) => n.analytic(tol),
        }
    }
}

/// Real roots of `a x^2 + b x + c`, a double root flagged as grazing.
pub(crate) fn quadratic(a: f64, b: f64, c: f64) -> Vec<(f64, bool)> {
    let scale = b * b + (a * c).abs();
    if a.abs() <= 1e-14 * (1. + b.abs()) {
        return if b.abs() > 1e-300 {
            vec![(-c / b, false)]
        } else {
            Vec::new()
        };
    }
    let disc = b * b - 4. * a * c;
    if disc < -1e-12 * scale {
        return Vec::new();
    }
    if disc <= 1e-12 * scale {
        return vec![(-b / (2. * a), true)];
    }
    // Numerically stable pair.
    let q = -0.5 * (b + b.signum() * disc.sqrt());
    vec![(q / a, false), (c / q, false)]
}

/// Roots of the torus implicit function along a ray, by sampling and bisection; dips that
/// touch zero without a sign change are grazing.
pub(crate) fn torus_roots(
    w: Vec3,
    d: Vec3,
    a: Vec3,
    big: f64,
    small: f64,
    range: [f64; 2],
) -> Vec<(f64, bool)> {
    // Signed distance from the tube: distance to the centre circle less the tube radius,
    // computed directly (no quartic), so a thin tube on a large ring keeps its precision.
    let g = |l: f64| {
        let p = w + d * l;
        let z = p.dot(a);
        let rho = (p - a * z).len();
        det::hypot(rho - big, z) - small
    };
    // Sample only where the ray is inside the shell |z| <= r, R - r <= rho <= R + r, in steps
    // of a quarter of the tube radius: the shell is short along any ray, so the steps are few.
    // The shell is padded: a crossing exactly on its surface (rho = R + r at z = 0, say) must
    // fall strictly inside a sampled piece.
    let m = 0.5 * small + 1e-9 * big;
    let (z0, dz) = (w.dot(a), d.dot(a));
    let mut span = range;
    if dz.abs() > 1e-300 {
        let (l0, l1) = ((-small - m - z0) / dz, (small + m - z0) / dz);
        span = [span[0].max(l0.min(l1)), span[1].min(l0.max(l1))];
    } else if z0.abs() > small + m {
        return Vec::new();
    }
    // rho^2 along the ray: |w_perp + l d_perp|^2.
    let (wp, dp) = (w - a * z0, d - a * dz);
    let (qa, qb, qc) = (dp.dot(dp), 2. * wp.dot(dp), wp.dot(wp));
    let within = |r2: f64| -> Option<[f64; 2]> {
        // Where rho^2 <= r2.
        if qa <= 1e-300 {
            return (qc <= r2).then_some([f64::NEG_INFINITY, f64::INFINITY]);
        }
        let disc = qb * qb - 4. * qa * (qc - r2);
        (disc >= 0.).then(|| {
            [
                (-qb - disc.sqrt()) / (2. * qa),
                (-qb + disc.sqrt()) / (2. * qa),
            ]
        })
    };
    let Some(outer) = within(det::powi(big + small + m, 2)) else {
        return Vec::new();
    };
    span = [span[0].max(outer[0]), span[1].min(outer[1])];
    if !(span[1] > span[0]) {
        return Vec::new();
    }
    // Remove the inside of the inner radius, leaving up to two pieces.
    let mut pieces = vec![span];
    if big > small + m {
        if let Some(inner) = within(det::powi(big - small - m, 2)) {
            pieces = vec![
                [span[0], span[1].min(inner[0])],
                [span[0].max(inner[1]), span[1]],
            ];
        }
    }
    // |g| is 1-Lipschitz along the ray: two samples whose values share a sign and add up to
    // more than their distance cannot have a crossing between them. Other pairs are halved down
    // to a thousandth of the tube radius, so a shallow cut through the tube (a chord shorter than
    // the sample step) is still found.
    let fine = 1e-3 * small;
    let mut out = Vec::new();
    for [s0, s1] in pieces.into_iter().filter(|p| p[1] > p[0]) {
        let n = ((s1 - s0) / (0.25 * small)).ceil().clamp(8., 1_000_000.) as usize;
        let at = |i: usize| s0 + (s1 - s0) * i as f64 / n as f64;
        let mut stack: Vec<(f64, f64, f64, f64)> = Vec::new();
        let vals: Vec<f64> = (0..=n).map(|i| g(at(i))).collect();
        for i in 0..n {
            if let (Some(&ga), Some(&gb)) = (vals.get(i), vals.get(i + 1)) {
                stack.push((at(i), at(i + 1), ga, gb));
            }
        }
        stack.reverse();
        let mut budget = 1_000_000usize;
        while let Some((lo0, hi0, ga, gb)) = stack.pop() {
            budget = budget.saturating_sub(1);
            if budget == 0 {
                break;
            }
            if ga != 0. && gb != 0. && ga.signum() != gb.signum() {
                let (mut lo, mut hi, mut glo) = (lo0, hi0, ga);
                for _ in 0..80 {
                    let mid = 0.5 * (lo + hi);
                    let gm = g(mid);
                    if gm.signum() == glo.signum() {
                        lo = mid;
                        glo = gm;
                    } else {
                        hi = mid;
                    }
                }
                out.push((0.5 * (lo + hi), false));
                continue;
            }
            if ga.abs() + gb.abs() > hi0 - lo0 {
                continue;
            }
            if hi0 - lo0 <= fine {
                // Close to the tube without crossing it: a touch when it is a dip inside the shell.
                let m = 0.5 * (lo0 + hi0);
                let gm = g(m);
                if gm > 0.
                    && gm <= ga
                    && gm <= gb
                    && lo0 > s0
                    && hi0 < s1
                    && gm < 1e-4 * small.max(1e-9 * big)
                {
                    out.push((m, true));
                }
                continue;
            }
            let m = 0.5 * (lo0 + hi0);
            let gm = g(m);
            stack.push((m, hi0, gm, gb));
            stack.push((lo0, m, ga, gm));
        }
    }
    out.sort_by(|x, y| x.0.total_cmp(&y.0));
    out.dedup_by(|x, y| (x.0 - y.0).abs() <= fine && x.1 == y.1);
    out
}

/// The sphere a ball corner lies on, as its label gives it: its definition, never recognised from
/// samples of its patch (a sampled fit loses the sphere of a small round on a large body). `None`
/// for every other face.
pub(crate) fn ball_sphere(face: &Face) -> Result<Option<Analytic>, HlrError> {
    let Surface::BallPatch { center, radius } = &face.surface else {
        return Ok(None);
    };
    let c = v3(*center);
    if !([c.x, c.y, c.z, *radius].iter().all(|x| x.is_finite()) && *radius > 0.) {
        return Err(HlrError::Invalid("ball patch sphere"));
    }
    Ok(Some(Analytic::Sphere { c, r: *radius }))
}

/// Steps per direction when a face's NURBS form is read back onto its label: along a direction
/// that turns (at most a turn, in rational quarter arcs) each step stays well within half a turn.
const FORM_STEPS: usize = 16;

/// The tube angles of a torus that lie on the outside of its axis, where the distance from the axis
/// is `major + minor cos s >= 0`: a whole turn on a ring torus, and the angles between the two points
/// where the tube's circle meets the axis when the ring radius is the smaller. Past them the circle
/// comes round on the other side of the axis and turns into a second, inner sheet, only
/// `2 major cos s` inside the first: a chart over both has two answers for a point (#38159). A
/// recognised patch is on the outer sheet, as [`Analytic::distance`] measures it.
pub(crate) fn outer_tube(major: f64, minor: f64) -> [f64; 2] {
    if major < minor {
        let axis = det::acos(-major / minor);
        [-axis, axis]
    } else {
        [0., TAU]
    }
}

/// The angle `x` on the turn nearest `near`.
fn unwrapped(x: f64, near: f64) -> f64 {
    x + TAU * ((near - x) / TAU).round()
}

/// A cylinder, cone, sphere or torus face's box on its label ([`S3::bounded`]): where its form's
/// points over its domain lie on the label's frame, whichever way round the form runs.
fn form_box(face: &Face, label: &Surface) -> Result<[[f64; 2]; 2], HlrError> {
    let frame = match label {
        Surface::Cylinder { frame, .. }
        | Surface::Cone { frame, .. }
        | Surface::Sphere { frame, .. }
        | Surface::Torus { frame, .. } => frame,
        _ => return Err(HlrError::Unsupported("surface chart")),
    };
    let (o, x, y, z) = axes(frame);
    let along = |w: Vec3, rho: f64| match label {
        Surface::Sphere { .. } => det::atan2(w.dot(z), rho),
        Surface::Torus { major_radius, .. } => det::atan2(w.dot(z), rho - major_radius),
        _ => w.dot(z),
    };
    let turns = matches!(label, Surface::Torus { .. });
    let (angle, mut second) = sampled_box(face, turns, &|p| {
        let w = p - o;
        let (a, b) = (w.dot(x), w.dot(y));
        let rho = det::hypot(a, b);
        [rho, det::atan2(b, a), along(w, rho)]
    })?;
    if !(second[0] < second[1]) {
        return Err(HlrError::Invalid("surface form domain"));
    }
    if turns && second[1] - second[0] >= TAU - 1e-9 {
        second[1] = second[0] + TAU;
    }
    Ok([angle, second])
}

/// The range of the angle about the axis and of a second coordinate over a form's points on a grid
/// of the face's domain; `at` gives a point's distance from the axis, angle and second coordinate,
/// the second an angle too when `turns`. Angles are unwrapped from point to point, row after row, so
/// a face that goes round comes to one turn. On the axis (a pole, an apex) there is no angle.
fn sampled_box(
    face: &Face,
    turns: bool,
    at: &dyn Fn(Vec3) -> [f64; 3],
) -> Result<([f64; 2], [f64; 2]), HlrError> {
    let form = face
        .nurbs
        .as_ref()
        .ok_or(HlrError::Invalid("analytic surface without its form"))?;
    let eval = SurfaceEval::new(form).map_err(|_| HlrError::Invalid("surface form"))?;
    let [[u0, u1], [v0, v1]] = face.domain;
    let step = |a: f64, b: f64, k: usize| a + (b - a) * k as f64 / FORM_STEPS as f64;
    let mut samples = Vec::new();
    for j in 0..=FORM_STEPS {
        for i in 0..=FORM_STEPS {
            let p = eval
                .point([step(u0, u1, i), step(v0, v1, j)])
                .filter(|p| p.is_finite())
                .ok_or(HlrError::Invalid("surface form"))?;
            samples.push(at(p));
        }
    }
    let widest = samples.iter().fold(0f64, |m, s| m.max(s[0]));
    let (mut angle, mut second) = (
        [f64::INFINITY, f64::NEG_INFINITY],
        [f64::INFINITY, f64::NEG_INFINITY],
    );
    // Each row starts next to the start of the one before.
    let (mut row_a, mut row_s): (Option<f64>, Option<f64>) = (None, None);
    for row in samples.chunks(FORM_STEPS + 1) {
        let (mut last_a, mut last_s) = (row_a, row_s);
        for (i, &[rho, a, s]) in row.iter().enumerate() {
            if rho > 1e-6 * widest {
                let a = last_a.map_or(a, |l| unwrapped(a, l));
                angle = [angle[0].min(a), angle[1].max(a)];
                last_a = Some(a);
                if i == 0 || row_a.is_none() {
                    row_a = Some(a);
                }
            }
            let s = if turns {
                last_s.map_or(s, |l| unwrapped(s, l))
            } else {
                s
            };
            second = [second[0].min(s), second[1].max(s)];
            last_s = Some(s);
            if i == 0 {
                row_s = Some(s);
            }
        }
    }
    if !(angle[0] < angle[1]) {
        return Err(HlrError::Invalid("surface form domain"));
    }
    Ok((angle, second))
}

/// A rotation (rows of an orthonormal matrix with determinant +1) and a translation.
struct Rigid {
    rotation: [[f64; 3]; 3],
    translation: [f64; 3],
}

/// How far the rotation may be from orthonormal (per entry of RᵀR − I) and its determinant from 1.
const ORTHONORMAL: f64 = 1e-9;

impl Rigid {
    /// The rigid motion of a column-major affine matrix (columns 0–2 the images of x, y and z,
    /// column 3 the translation), or `None` when its linear part scales, shears or reflects.
    fn of_matrix(m: &[[f64; 4]; 4]) -> Option<Rigid> {
        let [c0, c1, c2, c3] = *m;
        if m.iter().flatten().any(|x| !x.is_finite())
            || c0[3] != 0.0
            || c1[3] != 0.0
            || c2[3] != 0.0
            || c3[3] != 1.0
        {
            return None;
        }
        let rotation = [
            [c0[0], c1[0], c2[0]],
            [c0[1], c1[1], c2[1]],
            [c0[2], c1[2], c2[2]],
        ];
        let columns = [
            [c0[0], c0[1], c0[2]],
            [c1[0], c1[1], c1[2]],
            [c2[0], c2[1], c2[2]],
        ];
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        for (i, ci) in columns.iter().enumerate() {
            for (j, cj) in columns.iter().enumerate() {
                let want = if i == j { 1.0 } else { 0.0 };
                if (dot(*ci, *cj) - want).abs() > ORTHONORMAL {
                    return None;
                }
            }
        }
        let [a, b, c] = rotation;
        let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
            + a[2] * (b[0] * c[1] - b[1] * c[0]);
        ((det - 1.0).abs() <= ORTHONORMAL).then_some(Rigid {
            rotation,
            translation: [c3[0], c3[1], c3[2]],
        })
    }
}

/// A placed revolution's chart. Its placement must be rigid: then it is a revolution of the placed
/// profile about the placed axis. Any other (which may scale it unevenly) is refused. The profile's
/// range is `domain` along it: its own parameter, a conic's on its form's quarter grid.
fn placed_revolution(face: &Face) -> Result<S3, HlrError> {
    let Surface::PlacedRevolution {
        profile,
        origin,
        axis,
        matrix,
        forward,
    } = &face.surface
    else {
        return Err(HlrError::Unsupported("surface chart"));
    };
    let Some(rigid) = Rigid::of_matrix(matrix) else {
        return Err(HlrError::Unsupported("placed revolution surface"));
    };
    let along = if *forward {
        face.domain[0]
    } else {
        face.domain[1]
    };
    let range = match profile.as_ref() {
        Curve::Circle { .. } | Curve::Ellipse { .. } => {
            [form::angle(along[0]), form::angle(along[1])]
        }
        _ => along,
    };
    if matches!(
        profile.as_ref(),
        Curve::Circle { .. } | Curve::Ellipse { .. }
    ) && !(range[1] - range[0] <= TAU * (1. + 1e-9))
    {
        return Err(HlrError::Invalid("revolution profile range"));
    }
    let rows = rigid.rotation.map(v3);
    let direction = |d: Vec3| Vec3::new(rows[0].dot(d), rows[1].dot(d), rows[2].dot(d));
    let point = |p: Vec3| direction(p) + v3(rigid.translation);
    let curve = C3::bounded(profile, range)?.placed(&point, &direction)?;
    let (o, a) = (
        point(v3(*origin)),
        direction(v3(*axis))
            .normalized()
            .ok_or(HlrError::Unsupported("zero revolution axis"))?,
    );
    let [t0, _] = curve.domain();
    let start = curve.at(t0) - o;
    let e1 = (start - a * start.dot(a))
        .normalized()
        .unwrap_or_else(|| perp(a));
    let e2 = a.cross(e1);
    let (angle, _) = sampled_box(face, false, &|p| {
        let w = p - o;
        let h = w.dot(a);
        let radial = w - a * h;
        [radial.len(), det::atan2(radial.dot(e2), radial.dot(e1)), h]
    })?;
    Ok(S3::Rev(Box::new(Rev::new(o, a, Some(e1), curve, angle)?)))
}

fn axes(f: &Frame) -> (Vec3, Vec3, Vec3, Vec3) {
    let (o, x, y) = frame_axes(f);
    (o, x, y, x.cross(y))
}

impl Rev {
    pub(super) fn new(
        o: Vec3,
        axis: Vec3,
        e1: Option<Vec3>,
        profile: C3,
        angle: [f64; 2],
    ) -> Result<Rev, HlrError> {
        let a = axis
            .normalized()
            .ok_or(HlrError::Unsupported("zero revolution axis"))?;
        let dom = profile.domain();
        let e1 = e1.unwrap_or_else(|| {
            let w = profile.at(dom[0]) - o;
            (w - a * w.dot(a)).normalized().unwrap_or_else(|| perp(a))
        });
        let e2 = a.cross(e1);
        let closed =
            profile.at(dom[0]).dist(profile.at(dom[1])) <= 1e-9 * (1. + profile.at(dom[0]).dist(o));
        let n = 512;
        let mut samples = Vec::new();
        let (mut rmax, mut hlo, mut hhi) = (0f64, f64::MAX, f64::MIN);
        for i in 0..=n {
            let s = dom[0] + (dom[1] - dom[0]) * i as f64 / n as f64;
            let w = profile.at(s) - o;
            let h = w.dot(a);
            let r = (w - a * h).len();
            rmax = rmax.max(r);
            hlo = hlo.min(h);
            hhi = hhi.max(h);
            samples.push([s, r, h]);
        }
        if !(rmax.is_finite() && hlo.is_finite() && hhi.is_finite()) {
            return Err(HlrError::Unsupported("non-finite revolution profile"));
        }
        // Chart theta is measured from e1; a full turn is [0, 2pi).
        let theta = if angle[1] - angle[0] >= TAU - 1e-9 {
            [0., TAU]
        } else {
            angle
        };
        Ok(Rev {
            o,
            a,
            e1,
            e2,
            profile,
            dom,
            theta,
            closed,
            samples,
            rmax,
            hrange: [hlo, hhi],
            hull: None,
            axis_slack: 0.,
        })
    }

    /// The angle of the half-plane through the axis that holds the whole profile, measured from
    /// `e1` about `a`: a line's ends, an arc's plane and every point of it, or a spline's control
    /// points all in it (a spline lies in the hull of its control points), to the rounding.
    /// `None` for any other profile, or one that reaches across the axis or leaves the
    /// half-plane by more than the rounding, as a profile turned off its meridian does.
    pub(super) fn meridian_angle(&self) -> Option<f64> {
        // To the rounding only, bounded coordinate by coordinate (#27334 review). Radial parts
        // are taken from the axis's foot at the profile's start, not from `o`, which may lie
        // anywhere on the axis. The foot, a point's offset from it and its radial part round to
        // ε of the coordinates they come from, so the rounding of a dot with a unit `dir` is
        // `ROUNDING` times `err(p, dir)`: the coordinates along `dir` only, as a far translation
        // along the axis leaves the coordinates across it exact, plus the offset's own length.
        let (o, a) = (self.o, self.a);
        // A stored point of the profile, not an evaluated one, whose own rounding would not be
        // counted: the line's start, the arc's centre or the spline's first control point.
        let p0 = match &self.profile {
            C3::Line { a, .. } => *a,
            C3::Arc { o, .. } => *o,
            C3::Spline { points, .. } => {
                let [x, y, z, w] = *points.first()?;
                (w > 0.).then(|| Vec3::new(x / w, y / w, z / w))?
            }
            C3::Polyline(_) => return None,
        };
        let t = (p0 - o).dot(a);
        let foot = o + a * t;
        let abs = |v: Vec3| Vec3::new(v.x.abs(), v.y.abs(), v.z.abs());
        let reach_t = t.abs() + (abs(p0) + abs(o)).dot(abs(a));
        let foot_err = abs(o) + abs(a) * reach_t + abs(foot);
        let radial = |p: Vec3| {
            let w = p - foot;
            w - a * w.dot(a)
        };
        let err = |p: Vec3, dir: Vec3| (abs(p) + foot_err).dot(abs(dir)) + 4. * (p - foot).len();
        // The allowance for a dot with `dir`: its rounding, and how far the axis may lie off.
        let tol = |p: Vec3, dir: Vec3| ROUNDING * err(p, dir) + self.axis_slack;
        // A unit `e` from the radial part `r` of `p` is off by err(p, side) / |r| across the
        // plane, which turns into a residual of that times another radial part's length.
        let in_plane = |items: &[(Vec3, f64)], e: Vec3, turn: f64| {
            let side = a.cross(e);
            items
                .iter()
                .all(|&(r, own)| r.dot(side).abs() <= own + r.len() * turn)
        };
        if let C3::Arc {
            o: c,
            x,
            y,
            r,
            range,
        } = &self.profile
        {
            // A circular or elliptic arc in the plane through the axis at its centre's angle, or
            // at its widest point's where its centre is on the axis: c + x r0 cos t + y r1 sin t
            // there, and its distance out along that plane's radial e never below 0 over `range`
            // (the least of A + B cos t + C sin t, at the ends or where the sum turns). The
            // vectors u and v round to ε of their own length.
            let (u, v) = (*x * r[0], *y * r[1]);
            let centre = radial(*c);
            let flat = |w: Vec3| w - a * w.dot(a);
            let (e, turn) = match centre.normalized() {
                Some(e) => (e, tol(*c, a.cross(e)) / centre.len()),
                None => [u, v, u + v, u - v].into_iter().find_map(|w| {
                    let f = flat(w);
                    f.normalized()
                        .map(|e| (e, (ROUNDING * 8. * w.len() + self.axis_slack) / f.len()))
                })?,
            };
            let side = a.cross(e);
            let items = [
                (centre, tol(*c, side)),
                (flat(u), ROUNDING * 4. * u.len() + self.axis_slack),
                (flat(v), ROUNDING * 4. * v.len() + self.axis_slack),
            ];
            if !in_plane(&items, e, turn) {
                return None;
            }
            let (a0, b0, c0) = (centre.dot(e), u.dot(e), v.dot(e));
            let f = |t: f64| {
                let (sin, cos) = det::sin_cos(t);
                a0 + b0 * cos + c0 * sin
            };
            let lowest = det::atan2(-c0, -b0);
            let inside = |t: f64| {
                let k = ((range[0] - t) / std::f64::consts::TAU).ceil();
                t + k * std::f64::consts::TAU <= range[1]
            };
            let least = [range[0], range[1]]
                .into_iter()
                .chain(inside(lowest).then_some(lowest))
                .map(f)
                .fold(f64::INFINITY, f64::min);
            let tol = tol(*c, e) + ROUNDING * 4. * (u.len() + v.len()) + self.axis_slack;
            return (least >= -tol).then(|| det::atan2(e.dot(self.e2), e.dot(self.e1)));
        }
        let pts: Vec<Vec3> = match &self.profile {
            C3::Line { a, b } => vec![*a, *b],
            C3::Spline { points, .. } => points
                .iter()
                .map(|h| (h[3] > 0.).then(|| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])))
                .collect::<Option<_>>()?,
            _ => return None,
        };
        let far = pts
            .iter()
            .copied()
            .max_by(|x, y| radial(*x).len().total_cmp(&radial(*y).len()))?;
        let e = radial(far).normalized()?;
        let side = a.cross(e);
        let turn = tol(far, side) / radial(far).len();
        let items: Vec<(Vec3, f64)> = pts.iter().map(|p| (radial(*p), tol(*p, side))).collect();
        (in_plane(&items, e, turn) && pts.iter().all(|p| radial(*p).dot(e) >= -tol(*p, e)))
            .then(|| det::atan2(e.dot(self.e2), e.dot(self.e1)))
    }

    fn rh(&self, s: f64) -> [f64; 2] {
        let w = self.profile.at(s) - self.o;
        let h = w.dot(self.a);
        [(w - self.a * h).len(), h]
    }

    fn rh_d(&self, s: f64) -> [f64; 2] {
        // Exact for line and arc profiles: a one-sided difference at the domain's ends misses
        // zeros that sit there (a half torus's equators). A difference for the rest.
        let dw = match &self.profile {
            C3::Line { a, b } => Some(*b - *a),
            C3::Arc { x, y, r, .. } => {
                let (sin, cos) = det::sin_cos(s);
                Some(*x * (-r[0] * sin) + *y * (r[1] * cos))
            }
            _ => None,
        };
        if let Some(dw) = dw {
            let w = self.profile.at(s) - self.o;
            let radial = w - self.a * w.dot(self.a);
            let r = radial.len();
            if r > 1e-12 * (1. + self.rmax) {
                return [radial.dot(dw) / r, dw.dot(self.a)];
            }
        }
        let h = (self.dom[1] - self.dom[0]) * 1e-7;
        let (a, b) = ((s - h).max(self.dom[0]), (s + h).min(self.dom[1]));
        if b - a <= 0. {
            return [0., 0.];
        }
        let (p, q) = (self.rh(a), self.rh(b));
        [(q[0] - p[0]) / (b - a), (q[1] - p[1]) / (b - a)]
    }

    fn point(&self, uv: [f64; 2]) -> Vec3 {
        let [r, h] = self.rh(uv[1]);
        let (sin, cos) = det::sin_cos(uv[0]);
        self.o + self.a * h + (self.e1 * cos + self.e2 * sin) * r
    }

    /// Profile parameters where component `k` of the profile's (r, h) tangent vanishes: sign
    /// changes between samples, refined by bisection, exact zeros at samples, and for a closed
    /// profile the change across the seam where its ends meet.
    fn roots(&self, ss: &[f64], k: usize) -> Vec<f64> {
        let f = |s: f64| self.rh_d(s).get(k).copied().unwrap_or(0.);
        let vals: Vec<f64> = ss.iter().map(|s| f(*s)).collect();
        let scale = vals.iter().fold(0f64, |m, v| m.max(v.abs())).max(1e-300);
        let zero = |v: f64| v.abs() <= 1e-12 * scale;
        let mut out: Vec<f64> = Vec::new();
        let mut pairs: Vec<(usize, usize)> = (0..ss.len().saturating_sub(1))
            .map(|i| (i, i + 1))
            .collect();
        if self.closed && ss.len() > 2 {
            // The last sample repeats the first; the pair across the seam is (n-1, 1).
            pairs.push((ss.len() - 2, 1));
        }
        for (i, sv) in vals.iter().enumerate() {
            if zero(*sv) && !(self.closed && i + 1 == vals.len()) {
                if let Some(s0) = ss.get(i) {
                    out.push(*s0);
                }
            }
        }
        for (i, j) in pairs {
            let (Some(&a), Some(&b), Some(&sa), Some(&sb)) =
                (vals.get(i), vals.get(j), ss.get(i), ss.get(j))
            else {
                continue;
            };
            if zero(a) || zero(b) || a.signum() == b.signum() {
                continue;
            }
            // Across the seam, walk sb forward a period so the interval is increasing.
            let sb = if sb < sa {
                sb + (self.dom[1] - self.dom[0])
            } else {
                sb
            };
            let wrap = |x: f64| {
                if x > self.dom[1] {
                    x - (self.dom[1] - self.dom[0])
                } else {
                    x
                }
            };
            let (mut lo, mut hi, mut flo) = (sa, sb, a);
            for _ in 0..60 {
                let mid = 0.5 * (lo + hi);
                let fm = f(wrap(mid));
                if fm.signum() == flo.signum() && !zero(fm) {
                    lo = mid;
                    flo = fm;
                } else {
                    hi = mid;
                }
            }
            out.push(wrap(0.5 * (lo + hi)));
        }
        out.sort_by(f64::total_cmp);
        let span = self.dom[1] - self.dom[0];
        out.dedup_by(|x, y| (*x - *y).abs() <= 1e-9 * span);
        // A closed profile's start and end are one point: one root there, not two.
        if self.closed && out.len() > 1 {
            if let (Some(&first), Some(&last)) = (out.first(), out.last()) {
                if (first + span - last).abs() <= 1e-9 * span {
                    out.pop();
                }
            }
        }
        out
    }

    /// cos(theta - phi) = dr (a.d) / (dh rho) along the profile; see `S3::rev_silhouette`.
    fn silhouette(&self, d: Vec3) -> Vec<(C3, f64, Vec<f64>)> {
        let (d1, d2, da) = (d.dot(self.e1), d.dot(self.e2), d.dot(self.a));
        let rho = (d1 * d1 + d2 * d2).sqrt();
        let phi = det::atan2(d2, d1);
        let n = 720usize;
        let mut ss: Vec<f64> = (0..=n)
            .map(|i| self.dom[0] + (self.dom[1] - self.dom[0]) * i as f64 / n as f64)
            .collect();
        let mut out = Vec::new();
        if rho > 1e-12 {
            // The silhouette exists where |dr (a.d)| <= |dh| rho; near the axis direction those
            // intervals shrink around the zeros of dr, which are sampled so none is stepped over.
            let extra = self.roots(&ss, 0);
            ss.extend(extra);
            ss.sort_by(f64::total_cmp);
            ss.dedup_by(|x, y| (*x - *y).abs() <= 1e-15 * (self.dom[1] - self.dom[0]));
        }
        if rho <= 1e-12 {
            // Along the axis: circles where the profile runs parallel to the axis (dr = 0).
            for s0 in self.roots(&ss, 0) {
                let [r, h] = self.rh(s0);
                if r > 1e-12 {
                    out.push((
                        C3::Arc {
                            o: self.o + self.a * h,
                            x: self.e1,
                            y: self.e2,
                            r: [r, r],
                            range: [0., TAU],
                        },
                        0.,
                        Vec::new(),
                    ));
                }
            }
            return out;
        }
        // Where the profile runs radially (dh = 0), seen square to the axis.
        let mut level = Vec::new();
        if da.abs() <= 1e-12 {
            // Square to the axis: where the profile runs radially (dh = 0) the normal is the
            // axis, square to d for every angle, so the whole parallel circle is a silhouette.
            level = self.roots(&ss, 1);
            for &s0 in &level {
                let [r, h] = self.rh(s0);
                if r > 1e-12 {
                    out.push((
                        C3::Arc {
                            o: self.o + self.a * h,
                            x: self.e1,
                            y: self.e2,
                            r: [r, r],
                            range: [0., TAU],
                        },
                        0.,
                        Vec::new(),
                    ));
                }
            }
        }
        // Square to the axis to the rounding of the dot of two unit vectors (a few ulps), not
        // merely nearly so: off square the r' (a.d) term moves the silhouette off the meridian
        // by r r' (a.d) / |h'|, which grows without bound where the profile runs radially.
        if da.abs() <= 4. * f64::EPSILON {
            // Square to the axis the silhouette is where the meridian plane faces d sideways:
            // h' (d1 cos θ + d2 sin θ) = r' (a.d) = 0 at θ = φ ± π/2 for every profile point.
            // A profile in one half-plane through the axis is then the silhouette turned there,
            // exactly: the profile curve itself under a rotation. Along d the
            // surface curves with its parallel circle: the line of sight stays outside the body
            // where the normal points away from the axis, and enters it where the normal points to
            // the axis. That changes only where dh = 0, on the parallel circle found above.
            if let Some(at) = self.meridian_angle() {
                for sign in [1., -1.] {
                    let turn = phi + sign * std::f64::consts::FRAC_PI_2 - at;
                    let (o, a) = (self.o, self.a);
                    let (s, c) = det::sin_cos(turn);
                    let dir = move |v: Vec3| v * c + a.cross(v) * s + a * (a.dot(v) * (1. - c));
                    let point = move |p: Vec3| o + dir(p - o);
                    if let Ok(turned) = self.profile.placed(&point, &dir) {
                        out.push((turned, 0., level.clone()));
                    }
                }
                return out;
            }
        }
        let c = |s: f64| {
            let t = self.rh_d(s);
            if t[1].abs() <= 1e-300 {
                f64::INFINITY
            } else {
                t[0] * da / (t[1] * rho)
            }
        };
        let at = |sign: f64, s: f64| self.point([phi + sign * det::acos(c(s).clamp(-1., 1.)), s]);
        // The parameter between a (|c| <= 1) and b (|c| > 1) where |c| = 1.
        let edge = |a: f64, b: f64| {
            let (mut lo, mut hi) = (a, b);
            for _ in 0..60 {
                let mid = 0.5 * (lo + hi);
                if c(mid).abs() <= 1. {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            lo
        };
        // Chords are halved where their middle is further than this from the curve; the angle
        // moves fastest where a branch starts or ends, so uniform samples alone are coarse there.
        let target = 1e-7 * (1. + self.rmax + (self.hrange[1] - self.hrange[0]));
        // One polyline per branch while |c| <= 1.
        for sign in [1., -1.] {
            let mut run: Vec<f64> = Vec::new();
            let flush = |run: &mut Vec<f64>, out: &mut Vec<(C3, f64, Vec<f64>)>| {
                if run.len() >= 2 {
                    for _ in 0..40 {
                        let mut next = Vec::new();
                        let mut split = false;
                        for w in run.windows(2) {
                            let (Some(&a), Some(&b)) = (w.first(), w.get(1)) else {
                                continue;
                            };
                            next.push(a);
                            let m = 0.5 * (a + b);
                            if next.len() < 1 << 16
                                && at(sign, m).dist_to_segment(at(sign, a), at(sign, b)) > target
                            {
                                next.push(m);
                                split = true;
                            }
                        }
                        if let Some(&last) = run.last() {
                            next.push(last);
                        }
                        *run = next;
                        if !split {
                            break;
                        }
                    }
                    let pts: Vec<Vec3> = run.iter().map(|s| at(sign, *s)).collect();
                    let mut dev = 0f64;
                    for (w, q) in run.windows(2).zip(pts.windows(2)) {
                        let (Some(a), Some(b), Some(pa), Some(pb)) =
                            (w.first(), w.get(1), q.first(), q.get(1))
                        else {
                            continue;
                        };
                        dev = dev.max(at(sign, 0.5 * (a + b)).dist_to_segment(*pa, *pb));
                    }
                    out.push((C3::Polyline(pts), dev, Vec::new()));
                }
                run.clear();
            };
            for i in 0..ss.len() {
                let Some(&s) = ss.get(i) else { continue };
                let inside = c(s).abs() <= 1.;
                let prev = i.checked_sub(1).and_then(|j| ss.get(j).copied());
                match (inside, prev.map(|p| c(p).abs() <= 1.)) {
                    (true, Some(false)) => {
                        if let Some(p) = prev {
                            run.push(edge(s, p));
                        }
                        run.push(s);
                    }
                    (true, _) => run.push(s),
                    (false, Some(true)) => {
                        if let Some(p) = prev {
                            run.push(edge(p, s));
                        }
                        flush(&mut run, &mut out);
                    }
                    (false, _) => {}
                }
            }
            flush(&mut run, &mut out);
        }
        out
    }

    /// Closest profile parameter to `(r, h)`, with the squared distance.
    fn closest(&self, q: [f64; 2]) -> (f64, f64) {
        if let C3::Line { .. } = self.profile {
            let (p0, p1) = (self.rh(self.dom[0]), self.rh(self.dom[1]));
            let e = [p1[0] - p0[0], p1[1] - p0[1]];
            let l2 = e[0] * e[0] + e[1] * e[1];
            let t = if l2 > 0. {
                (((q[0] - p0[0]) * e[0] + (q[1] - p0[1]) * e[1]) / l2).clamp(0., 1.)
            } else {
                0.
            };
            let s = self.dom[0] + (self.dom[1] - self.dom[0]) * t;
            let p = self.rh(s);
            return (s, det::powi(p[0] - q[0], 2) + det::powi(p[1] - q[1], 2));
        }
        // Coarse scan, then the finer samples around the best coarse one.
        let mut best = (0usize, f64::MAX);
        for (i, smp) in self.samples.iter().enumerate().step_by(8) {
            let d2 = det::powi(smp[1] - q[0], 2) + det::powi(smp[2] - q[1], 2);
            if d2 < best.1 {
                best = (i, d2);
            }
        }
        let mut best = (
            self.samples.get(best.0).map_or(self.dom[0], |s| s[0]),
            best.1,
            best.0,
        );
        for i in best.2.saturating_sub(8)..(best.2 + 9).min(self.samples.len()) {
            if let Some(smp) = self.samples.get(i) {
                let d2 = det::powi(smp[1] - q[0], 2) + det::powi(smp[2] - q[1], 2);
                if d2 < best.1 {
                    best = (smp[0], d2, i);
                }
            }
        }
        self.descend(q, best.0)
    }

    /// Newton's method for the profile parameter closest to `(r, h)`, from `s`, with the
    /// squared distance.
    fn descend(&self, q: [f64; 2], mut s: f64) -> (f64, f64) {
        let on = det::powi(
            1e-13 * (1. + self.rmax + (self.hrange[1] - self.hrange[0])),
            2,
        );
        for _ in 0..30 {
            let p = self.rh(s);
            // On the profile to rounding: no step can do better (along a boundary circle the
            // previous point's parameter is this one's, and no derivative is needed).
            if det::powi(p[0] - q[0], 2) + det::powi(p[1] - q[1], 2) <= on {
                break;
            }
            let d = self.rh_d(s);
            let f = (p[0] - q[0]) * d[0] + (p[1] - q[1]) * d[1];
            let fp = d[0] * d[0] + d[1] * d[1];
            if fp <= 1e-300 {
                break;
            }
            // A closed profile's two ends are one point: a step past one goes on from the other.
            // Held there instead, the points just short of the end are never reached from it. But
            // where the profile has a corner there, that point can be the nearest: the step is
            // held where going on leads no nearer.
            let step = s - f / fp;
            let held = super::vec::clamp_to(step, self.dom[0], self.dom[1]);
            let span = self.dom[1] - self.dom[0];
            let next = if self.closed && held != step && step.is_finite() && span > 0. {
                let on = self.dom[0] + (step - self.dom[0]).rem_euclid(span);
                let far = |s: f64| {
                    let p = self.rh(s);
                    det::powi(p[0] - q[0], 2) + det::powi(p[1] - q[1], 2)
                };
                if far(on) < far(held) {
                    on
                } else {
                    held
                }
            } else {
                held
            };
            if (next - s).abs() <= 1e-15 * (1. + s.abs()) {
                s = next;
                break;
            }
            s = next;
        }
        let p = self.rh(s);
        (s, det::powi(p[0] - q[0], 2) + det::powi(p[1] - q[1], 2))
    }

    fn inverse(&self, p: Vec3, hint: Option<[f64; 2]>) -> Option<[f64; 2]> {
        let w = p - self.o;
        let h = w.dot(self.a);
        let radial = w - self.a * h;
        let r = radial.len();
        let theta = if r > 1e-12 * (1. + self.rmax) {
            det::atan2(radial.dot(self.e2), radial.dot(self.e1))
        } else {
            hint.map_or(0., |u| u[0])
        };
        // Along a boundary the previous point's profile parameter is a start a step or two
        // from this one's. Newton's method from there is taken when it lands on the profile,
        // within 1e-7 of the chart's size (a point off the face by an imported file's
        // tolerance still lands); else the whole profile is searched.
        let near = det::powi(
            1e-7 * (1. + self.rmax + (self.hrange[1] - self.hrange[0])),
            2,
        );
        let (s, _) = hint
            .and_then(|u| u.get(1).copied())
            .filter(|s| s.is_finite())
            .map(|s| self.descend([r, h], super::vec::clamp_to(s, self.dom[0], self.dom[1])))
            .filter(|(_, d2)| *d2 <= near)
            .unwrap_or_else(|| self.closest([r, h]));
        // Of a part of a turn, the copy nearest its middle: an end rounds either way.
        let t = if self.theta[1] - self.theta[0] >= TAU - 1e-9 {
            theta.rem_euclid(TAU)
        } else {
            unwrapped(theta, 0.5 * (self.theta[0] + self.theta[1]))
        };
        Some([t, s])
    }

    /// Signed distance of `(r, h)` from the profile, or `None` beyond an open profile's ends.
    fn signed(&self, q: [f64; 2]) -> Option<f64> {
        let (s, d2) = self.closest(q);
        let at_end = !self.closed
            && ((s - self.dom[0]).abs() <= 1e-12 * (1. + s.abs())
                || (s - self.dom[1]).abs() <= 1e-12 * (1. + s.abs()));
        let p = self.rh(s);
        let t = self.rh_d(s);
        if at_end {
            // Beyond the end the normal distance is undefined unless q projects onto it.
            let along = (q[0] - p[0]) * t[0] + (q[1] - p[1]) * t[1];
            let outward = if (s - self.dom[0]).abs() < (s - self.dom[1]).abs() {
                -along
            } else {
                along
            };
            if outward > 1e-12 * (1. + self.rmax) {
                return None;
            }
        }
        let cross = t[0] * (q[1] - p[1]) - t[1] * (q[0] - p[0]);
        Some(cross.signum() * d2.sqrt())
    }

    fn ray(&self, p0: Vec3, d: Vec3, range: [f64; 2], out: &mut Vec<Hit>) {
        let rh = |lam: f64| {
            let w = p0 + d * lam - self.o;
            let h = w.dot(self.a);
            [(w - self.a * h).len(), h]
        };
        // Clip the ray to the bounding cylinder, coarsely, by sampling.
        let pad = 1e-6 * (1. + self.rmax + (self.hrange[1] - self.hrange[0]));
        let n = 400usize;
        let f = |lam: f64| {
            let q = rh(lam);
            if q[0] > self.rmax + pad || q[1] < self.hrange[0] - pad || q[1] > self.hrange[1] + pad
            {
                None
            } else {
                self.signed(q)
            }
        };
        // Values within the noise floor carry no sign (a ray tangent at its start, say).
        let floor = 1e-9 * (1. + self.rmax + (self.hrange[1] - self.hrange[0]));
        let mut prev: Option<(f64, f64)> = None;
        let mut minima: Vec<(f64, f64)> = Vec::new();
        let mut last: Option<f64> = None;
        let mut falling = false;
        let at = |i: usize| range[0] + (range[1] - range[0]) * i as f64 / n as f64;
        for i in 0..=n {
            let lam = at(i);
            let v = f(lam);
            match (prev, v) {
                (Some((la, fa)), Some(fb))
                    if fa.abs() > floor && fb.abs() > floor && fa.signum() != fb.signum() =>
                {
                    let (mut lo, mut hi, mut flo) = (la, lam, fa);
                    for _ in 0..80 {
                        let mid = 0.5 * (lo + hi);
                        match f(mid) {
                            Some(fm) if fm.signum() == flo.signum() => {
                                lo = mid;
                                flo = fm;
                            }
                            Some(_) => hi = mid,
                            None => break,
                        }
                    }
                    let lam = 0.5 * (lo + hi);
                    if lam >= range[0] {
                        if let Some(uv) = self.inverse(p0 + d * lam, None) {
                            out.push(Hit {
                                lam,
                                uv,
                                grazing: false,
                            });
                        }
                    }
                }
                _ => {}
            }
            // Interior dips only: the range's first sample is never a minimum.
            if let Some(fb) = v {
                let a = fb.abs();
                if let Some(l) = last {
                    if falling && a > l {
                        minima.push((at(i - 1), l));
                    }
                    falling = a < l;
                }
                last = Some(a);
            } else {
                falling = false;
                last = None;
            }
            match v {
                Some(fb) if fb.abs() > floor => prev = Some((lam, fb)),
                Some(_) => {}
                None => prev = None,
            }
        }
        // Near-tangent rays: a dip close to zero without a sign change.
        let tol = 1e-4 * (1. + self.rmax);
        for (lam, a) in minima {
            if a < tol
                && lam >= range[0]
                && !out
                    .iter()
                    .any(|h| (h.lam - lam).abs() < 2. * (range[1] - range[0]) / n as f64)
            {
                if let Some(uv) = self.inverse(p0 + d * lam, None) {
                    out.push(Hit {
                        lam,
                        uv,
                        grazing: true,
                    });
                }
            }
        }
    }

    fn analytic(&self, tol: f64) -> Analytic {
        let size = self.rmax.max(self.hrange[1] - self.hrange[0]).max(1e-9);
        let pts: Vec<[f64; 2]> = self.samples.iter().map(|s| [s[1], s[2]]).collect();
        let (Some(first), Some(last)) = (pts.first(), pts.last()) else {
            return Analytic::Other;
        };
        // A straight profile: cylinder (constant r), cone, or a plane square to the axis.
        let e = [last[0] - first[0], last[1] - first[1]];
        let el = (e[0] * e[0] + e[1] * e[1]).sqrt();
        let straight = el > 0.
            && pts.iter().all(|p| {
                ((p[0] - first[0]) * e[1] - (p[1] - first[1]) * e[0]).abs() / el <= tol * size
            });
        if straight {
            if e[0].abs() <= tol * el {
                return Analytic::Cylinder {
                    p: self.o,
                    a: self.a,
                    r: first[0],
                };
            }
            if e[1].abs() <= tol * el {
                return Analytic::Plane;
            }
            // Apex where r = 0 on the line.
            let t = -first[0] / e[0];
            let h_apex = first[1] + t * e[1];
            let dir = if e[1] * e[0] > 0. { self.a } else { -self.a };
            let half = det::asin(e[0].abs() / el);
            return Analytic::Cone {
                apex: self.o + self.a * h_apex,
                a: dir,
                half,
            };
        }
        // A circular profile: sphere when its centre is on the axis, torus otherwise.
        if let Some((c, _, r)) = as_circle(&self.profile, tol) {
            let w = c - self.o;
            let h = w.dot(self.a);
            let rc = (w - self.a * h).len();
            if rc <= tol * size {
                return Analytic::Sphere {
                    c: self.o + self.a * h,
                    r,
                };
            }
            return Analytic::Torus {
                c: self.o + self.a * h,
                a: self.a,
                major: rc,
                minor: r,
            };
        }
        Analytic::Other
    }
}

/// Whether the origin is farther than `far` from the hull of four points of a plane: a line keeps
/// them apart, square to a side of the hull or to the way to one of its corners.
pub(super) fn apart(pts: [[f64; 2]; 4], far: f64) -> bool {
    let [a, b, c, d] = pts;
    let sides = [(a, b), (b, c), (c, d), (d, a), (a, c), (b, d)];
    let across = sides.map(|(p, q)| [p[1] - q[1], q[0] - p[0]]);
    across.iter().chain(&pts).any(|n| {
        // Any direction may be tried. Its larger part is made 1, so that the squares of a very
        // short side do not vanish and take the distance with them. A side of no length is NaN.
        let most = n[0].abs().max(n[1].abs());
        let n = [n[0] / most, n[1] / most];
        let least = far * (n[0] * n[0] + n[1] * n[1]).sqrt();
        let along = pts.map(|p| p[0] * n[0] + p[1] * n[1]);
        along.iter().all(|x| *x > least) || along.iter().all(|x| *x < -least)
    })
}

impl Nurbs {
    fn new(u: &[f64], v: &[f64], rows: &[Vec<[f64; 4]>]) -> Result<Nurbs, HlrError> {
        let nu = rows.len();
        let nv = rows.first().map_or(0, Vec::len);
        let s = NurbsSurface::new(u, v, rows).ok_or(HlrError::Unsupported("spline surface"))?;
        let dom = s.domain();
        let g = (4 * nu.max(nv)).clamp(16, 64);
        let mut n = Nurbs {
            s,
            dom,
            g,
            grid: Vec::new(),
            cells: OnceLock::new(),
        };
        let mut grid = Vec::new();
        for j in 0..=g {
            for i in 0..=g {
                grid.push(n.point(n.grid_uv(i, j)));
            }
        }
        if grid.iter().any(|p| !p.is_finite()) {
            return Err(HlrError::Unsupported("spline surface evaluation"));
        }
        n.grid = grid;
        Ok(n)
    }

    pub fn grid_uv(&self, i: usize, j: usize) -> [f64; 2] {
        let f = |k: usize, x: usize| {
            super::vec::at(self.dom, k)[0]
                + (super::vec::at(self.dom, k)[1] - super::vec::at(self.dom, k)[0]) * x as f64
                    / self.g as f64
        };
        [f(0, i), f(1, j)]
    }

    fn point(&self, uv: [f64; 2]) -> Vec3 {
        let u = super::vec::clamp_to(uv[0], self.dom[0][0], self.dom[0][1]);
        let v = super::vec::clamp_to(uv[1], self.dom[1][0], self.dom[1][1]);
        self.s
            .eval(u, v)
            .unwrap_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN))
    }

    fn partials(&self, uv: [f64; 2]) -> (Vec3, Vec3) {
        let fd = |k: usize| {
            let h = (super::vec::at(self.dom, k)[1] - super::vec::at(self.dom, k)[0]) * 1e-6;
            let (mut a, mut b) = (uv, uv);
            super::vec::set(
                &mut a,
                k,
                (super::vec::at(uv, k) - h).max(super::vec::at(self.dom, k)[0]),
            );
            super::vec::set(
                &mut b,
                k,
                (super::vec::at(uv, k) + h).min(super::vec::at(self.dom, k)[1]),
            );
            if super::vec::at(b, k) - super::vec::at(a, k) <= 0. {
                Vec3::ZERO
            } else {
                (self.point(b) - self.point(a)) / (super::vec::at(b, k) - super::vec::at(a, k))
            }
        };
        (fd(0), fd(1))
    }

    fn clamp(&self, uv: [f64; 2]) -> [f64; 2] {
        [
            super::vec::clamp_to(uv[0], self.dom[0][0], self.dom[0][1]),
            super::vec::clamp_to(uv[1], self.dom[1][0], self.dom[1][1]),
        ]
    }

    fn inverse(&self, p: Vec3, hint: Option<[f64; 2]>) -> Option<[f64; 2]> {
        let mut uv = match hint {
            Some(h) => self.clamp(h),
            None => {
                let mut best = (0usize, f64::MAX);
                for (k, q) in self.grid.iter().enumerate() {
                    let d = q.dist(p);
                    if d < best.1 {
                        best = (k, d);
                    }
                }
                self.grid_uv(
                    best.0.checked_rem(self.g + 1).unwrap_or(0),
                    best.0.checked_div(self.g + 1).unwrap_or(0),
                )
            }
        };
        for _ in 0..40 {
            let (su, sv) = self.partials(uv);
            let r = self.point(uv) - p;
            let (a, b, c) = (su.dot(su), su.dot(sv), sv.dot(sv));
            let det = a * c - b * b;
            if det.abs() <= 1e-300 {
                break;
            }
            let (gu, gv) = (su.dot(r), sv.dot(r));
            let du = (gu * c - gv * b) / det;
            let dv = (gv * a - gu * b) / det;
            let next = self.clamp([uv[0] - du, uv[1] - dv]);
            let moved = (next[0] - uv[0]).abs() + (next[1] - uv[1]).abs();
            uv = next;
            if moved <= 1e-15 * (1. + uv[0].abs() + uv[1].abs()) {
                break;
            }
        }
        uv[0].is_finite().then_some(uv)
    }

    /// The corners of cell `(i, j)` of the sample grid, in order round it.
    fn corners(&self, i: usize, j: usize) -> [Vec3; 4] {
        [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)].map(|(a, b)| {
            let sample = self.grid.get(b * (self.g + 1) + a).copied();
            sample.unwrap_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN))
        })
    }

    /// The largest coordinate of a control point of the patch, which bounds the patch's own, and
    /// the rounding in a cell's reach (docs/definitions-and-certificates.md §4.4), infinite where
    /// it has no bound.
    ///
    /// With `p` the sum of the degrees, `m` and `w` the net's largest homogeneous coordinate and
    /// weight:
    /// - a part is cut by at most `2 p` levels of knot insertion, `γ_(12 (2 p + 1))` of twice `m`
    ///   (as `nurbs::crv_deviation` counts them), and of twice `w` in the weight;
    /// - a crossing is a point the evaluator computed, `γ_(12 p + 8)` of `m` and of `w`: the
    ///   `γ_(12 p + 4)` of a curve's point along each direction;
    /// - errors `e` and `d` of the homogeneous point and weight move the point by
    ///   `(e + size d) / w'`, `w'` the least weight less `d`, and the division adds `γ_2`;
    /// - the point of the corners' hull and the distance to it take under 32 operations on
    ///   differences of at most `2 size`.
    ///
    /// A coordinate error moves a point by at most twice that.
    fn rounding(&self) -> (f64, f64) {
        let (mut m, mut w, mut least, mut size) = (0f64, 0f64, f64::INFINITY, 0f64);
        for h in self.s.homogeneous() {
            let [x, y, z, weight] = *h;
            let far = x.abs().max(y.abs()).max(z.abs());
            m = m.max(far);
            w = w.max(weight);
            least = least.min(weight);
            size = size.max(far / weight);
        }
        let p: usize = self.s.degree().iter().sum();
        let k = 2. * gamma(12 * (2 * p + 1)) + gamma(12 * p + 8);
        let moved = k * (m + size * w) / (least - k * w) + gamma(2) * size;
        let all = (2. * moved + 2. * gamma(32) * 2. * size) * (1. + gamma(32));
        let bounded = least > k * w && all.is_finite();
        (size, if bounded { all } else { f64::INFINITY })
    }

    /// How far the patch may lie from the hull of each cell's corners ([`Cells::reach`]), with
    /// `rounding` of computing it.
    fn reaches(&self, rounding: f64) -> Vec<f64> {
        let g = self.g;
        let mut reach = vec![f64::INFINITY; g * g];
        let [pu, pv] = self.s.degree();
        let [ku, kv] = self.s.knots();
        let count = |knots: &[f64], p: usize| knots.len().saturating_sub(p + 1);
        let (nu, nv) = (count(ku, pu), count(kv, pv));
        let net = self.s.homogeneous();
        // Each spline is copied once, and its parts are cut from that.
        let rows: Option<Vec<Cut>> = (0..nv)
            .map(|j| Cut::new(pu, ku, net.get(j * nu..(j + 1) * nu)?))
            .collect();
        let Some(rows) = rows else { return reach };
        // A crossing is kept up to 1e-6 of a cell outside it: each part is cut twice that wider.
        // The other half is for the parameters' rounding; where it is too little for that (a
        // domain far from 0 for its length), nothing is said of the cell.
        let span = |k: usize, x: usize| {
            let (a, b) = (self.grid_uv(x, x), self.grid_uv(x + 1, x + 1));
            let (a, b) = (super::vec::at(a, k), super::vec::at(b, k));
            let [lo, hi] = super::vec::at(self.dom, k);
            let more = 2e-6 * (b - a);
            let enough = 0.5 * more > gamma(16) * lo.abs().max(hi.abs());
            enough.then_some([(a - more).max(lo), (b + more).min(hi)])
        };
        for i in 0..g {
            let Some([a, b]) = span(0, i) else { continue };
            // The strip over the cells `(i, _)`: its control points, v fastest.
            let cut: Option<Vec<Vec<Hom>>> = rows.iter().map(|row| row.part(a, b)).collect();
            let Some(cut) = cut else { continue };
            let across = cut.first().map_or(0, Vec::len);
            let lines: Option<Vec<Cut>> = (0..across)
                .map(|k| {
                    let line: Option<Vec<Hom>> = cut.iter().map(|r| r.get(k).copied()).collect();
                    Cut::new(pv, kv, &line?)
                })
                .collect();
            let Some(lines) = lines else { continue };
            for j in 0..g {
                let Some([a, b]) = span(1, j) else { continue };
                let [c00, c10, c11, c01] = self.corners(i, j);
                let mut far = 0f64;
                for (k, line) in lines.iter().enumerate() {
                    let s = k as f64 / (across.max(2) - 1) as f64;
                    let (from, to) = (c00.lerp(c10, s), c01.lerp(c11, s));
                    let Some(part) = line.part(a, b) else {
                        far = f64::INFINITY;
                        break;
                    };
                    for h in &part {
                        // The nearest point of a segment of the corners' hull.
                        let d = project(h).map_or(f64::INFINITY, |q| q.dist_to_segment(from, to));
                        far = if d <= far { far } else { d };
                    }
                }
                if let Some(r) = reach.get_mut(j * g + i).filter(|_| !far.is_nan()) {
                    *r = far + rounding;
                }
            }
        }
        reach
    }

    /// The bounds of the grid's cells, built by the first call.
    fn cells(&self) -> &Cells {
        self.cells.get_or_init(|| {
            let g = self.g;
            let (size, rounding) = self.rounding();
            let reach = self.reaches(rounding);
            let cell = |i: usize, j: usize| {
                let r = reach.get(j * g + i).copied().unwrap_or(f64::INFINITY);
                let c = self.corners(i, j);
                let lo = c.iter().fold(c[0], |a, p| a.min(*p));
                let hi = c.iter().fold(c[0], |a, p| a.max(*p));
                (lo - Vec3::new(r, r, r), hi + Vec3::new(r, r, r))
            };
            let each = |n: usize| (0..n).flat_map(move |j| (0..n).map(move |i| (i, j)));
            let mut below: Vec<_> = each(g).map(|(i, j)| cell(i, j)).collect();
            let (mut n, mut levels) = (g, Vec::new());
            while n > 1 {
                let half = n - n / 2;
                let over = |(i, j): (usize, usize)| {
                    let (i, j) = (2 * i, 2 * j);
                    [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)]
                        .iter()
                        .filter(|(a, b)| *a < n && *b < n)
                        .filter_map(|(a, b)| below.get(b * n + a).copied())
                        .reduce(|p: (Vec3, Vec3), q| (p.0.min(q.0), p.1.max(q.1)))
                };
                let boxes: Vec<_> = each(half).filter_map(over).collect();
                levels.push((half, boxes.clone()));
                (below, n) = (boxes, half);
            }
            // A point is at most √3 of its largest coordinate from the origin.
            let size = 2. * size;
            Cells {
                reach,
                levels,
                size,
            }
        })
    }

    /// The cells, in the grid's order, where the patch may come within `tol` of the line through
    /// `p0` square to the unit vectors `ep` and `eq`. Every other cell is certain not to.
    ///
    /// The tests' rounding (docs/definitions-and-certificates.md §4.4): a point's two coordinates
    /// across the line are each a difference and a product of three terms, `γ_4` of its distance
    /// from `p0`, for a corner and for the crossing; keeping a hull or a box and the line apart
    /// takes under 32 more. All are under `γ_64` of `size + |p0|`. `ep` and `eq` are unit and
    /// square only as far as the ray's direction is (a placement's rotation is accepted up to
    /// 1e-9 from one), so a reach is taken as much longer as they can stretch it.
    pub(super) fn cells_near(
        &self,
        p0: Vec3,
        [ep, eq]: [Vec3; 2],
        tol: f64,
    ) -> Vec<(usize, usize)> {
        let g = self.g;
        let cells = self.cells();
        let tol = tol + gamma(64) * (p0.len() + cells.size);
        let stretch = (ep.dot(ep).max(eq.dot(eq)) + ep.dot(eq).abs()).sqrt() * (1. + gamma(16));
        let meets = |(lo, hi): (Vec3, Vec3)| {
            let (mid, half) = ((lo + hi) * 0.5 - p0, (hi - lo) * 0.5);
            [ep, eq].iter().all(|e| {
                let wide = half.x * e.x.abs() + half.y * e.y.abs() + half.z * e.z.abs();
                // Not "outside", so a box that is not finite is met.
                !(mid.dot(*e).abs() > wide + tol)
            })
        };
        // Down the blocks from the one over all, to those of two by two cells.
        let mut blocks = vec![(0usize, 0usize)];
        for (n, boxes) in cells.levels.iter().rev() {
            let near = |&(i, j): &(usize, usize)| {
                i < *n && j < *n && boxes.get(j * n + i).is_some_and(|b| meets(*b))
            };
            blocks = blocks
                .into_iter()
                .filter(near)
                .flat_map(|(i, j)| {
                    let (i, j) = (2 * i, 2 * j);
                    [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)]
                })
                .collect();
        }
        blocks.retain(|&(i, j)| {
            let reach = cells.reach.get(j * g + i).copied().unwrap_or(f64::INFINITY);
            let on = |p: Vec3| [(p - p0).dot(ep), (p - p0).dot(eq)];
            i < g && j < g && !apart(self.corners(i, j).map(on), reach * stretch + tol)
        });
        blocks.sort_unstable_by_key(|&(i, j)| (j, i));
        blocks
    }

    fn ray(&self, p0: Vec3, d: Vec3, range: [f64; 2], out: &mut Vec<Hit>) {
        let ep = perp(d);
        let cells = self.cells_near(p0, [ep, d.cross(ep)], 2. * self.on_ray());
        self.ray_in(&cells, p0, d, range, out);
    }

    /// How far from the ray a crossing is accepted, as the sum of its two coordinates across it.
    fn on_ray(&self) -> f64 {
        1e-9 * (1. + self.size_hint())
    }

    /// The hits in `cells` of the sample grid, in their order.
    pub(super) fn ray_in(
        &self,
        cells: &[(usize, usize)],
        p0: Vec3,
        d: Vec3,
        range: [f64; 2],
        out: &mut Vec<Hit>,
    ) {
        let ep = perp(d);
        let eq = d.cross(ep);
        let q2 = |p: Vec3| [(p - p0).dot(ep), (p - p0).dot(eq)];
        let start = out.len();
        let on_ray = self.on_ray();
        for &(i, j) in cells {
            let pts = self.corners(i, j).map(q2);
            let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
            for p in &pts {
                lo = [lo[0].min(p[0]), lo[1].min(p[1])];
                hi = [hi[0].max(p[0]), hi[1].max(p[1])];
            }
            let pad = 0.25 * ((hi[0] - lo[0]).max(hi[1] - lo[1]));
            if lo[0] - pad > 0. || hi[0] + pad < 0. || lo[1] - pad > 0. || hi[1] + pad < 0. {
                continue;
            }
            let (a, b) = (self.grid_uv(i, j), self.grid_uv(i + 1, j + 1));
            let mut uv = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
            let mut ok = false;
            for _ in 0..40 {
                let p = self.point(uv);
                let f = q2(p);
                let (su, sv) = self.partials(uv);
                let (j11, j12, j21, j22) = (su.dot(ep), sv.dot(ep), su.dot(eq), sv.dot(eq));
                let det = j11 * j22 - j12 * j21;
                if det.abs() <= 1e-300 {
                    break;
                }
                let du = (f[0] * j22 - f[1] * j12) / det;
                let dv = (f[1] * j11 - f[0] * j21) / det;
                uv = self.clamp([uv[0] - du, uv[1] - dv]);
                if du.abs() + dv.abs() <= 1e-14 * (1. + uv[0].abs() + uv[1].abs()) {
                    let r = q2(self.point(uv));
                    ok = r[0].abs() + r[1].abs() <= on_ray;
                    break;
                }
            }
            // Keep roots inside this cell (with slack) so neighbouring cells don't repeat them.
            let slack = [(b[0] - a[0]) * 1e-6, (b[1] - a[1]) * 1e-6];
            if !ok
                || uv[0] < a[0] - slack[0]
                || uv[0] > b[0] + slack[0]
                || uv[1] < a[1] - slack[1]
                || uv[1] > b[1] + slack[1]
            {
                continue;
            }
            let p = self.point(uv);
            let lam = (p - p0).dot(d);
            if lam >= range[0]
                && lam <= range[1]
                && !out
                    .iter()
                    .skip(start)
                    .any(|h| (h.lam - lam).abs() <= 1e-9 * (1. + lam))
            {
                let (su, sv) = self.partials(uv);
                let grazing = su
                    .cross(sv)
                    .normalized()
                    .is_none_or(|n| n.dot(d).abs() < 1e-6);
                out.push(Hit { lam, uv, grazing });
            }
        }
    }

    fn size_hint(&self) -> f64 {
        self.grid
            .first()
            .zip(self.grid.last())
            .map_or(1., |(a, b)| a.dist(*b))
    }

    /// The recognised form, checked over the whole patch: on each knot span the implicit
    /// equation of a surface of degree d, multiplied out by the weight, is a polynomial of
    /// degree d p by d q in the span's parameters, so it is zero everywhere when zero at
    /// d p + 1 by d q + 1 points. It is checked at d p + 3 by d q + 3 Chebyshev points of
    /// every span and the span's corners. A cone also needs a signed height bound,
    /// since its implicit equation vanishes on both sides of its tip.
    fn analytic(&self, tol: f64) -> Analytic {
        let an = self.candidate(tol);
        if matches!(an, Analytic::Other | Analytic::Plane) {
            return an;
        }
        let pts: Vec<Vec3> = self.s.homogeneous().iter().filter_map(project).collect();
        let hull = pts
            .iter()
            .skip(1)
            .fold(pts.first().map(|p| (*p, *p)), |acc, p| {
                acc.map(|(lo, hi)| (lo.min(*p), hi.max(*p)))
            });
        let size = hull.map_or(1., |(lo, hi)| (hi - lo).len()).max(1e-9);
        let [pu, pv] = self.s.degree();
        let d = an.implicit_degree();
        let spans = |k: usize| -> Vec<[f64; 2]> {
            let (Some(ks), Some(dom)) = (self.s.knots().get(k), self.dom.get(k)) else {
                return Vec::new();
            };
            let mut cuts: Vec<f64> = ks
                .iter()
                .copied()
                .filter(|x| *x > dom[0] && *x < dom[1])
                .collect();
            cuts.push(dom[0]);
            cuts.push(dom[1]);
            cuts.sort_by(f64::total_cmp);
            cuts.dedup();
            cuts.windows(2)
                .filter_map(|w| Some([*w.first()?, *w.get(1)?]))
                .collect()
        };
        let nodes = |deg: usize, s: [f64; 2]| -> Vec<f64> {
            let n = d * deg + 3;
            let (mid, half) = (0.5 * (s[0] + s[1]), 0.5 * (s[1] - s[0]));
            let inner = (0..n).map(move |k| {
                mid + half * det::cos(std::f64::consts::PI * (2 * k + 1) as f64 / (2 * n) as f64)
            });
            [s[0], s[1]].into_iter().chain(inner).collect()
        };
        // As for circles (curve::as_circle): the largest distance at the points, times the
        // tensor Lebesgue constant (below 16) and the weights' spread to the power d, bounds the
        // distance anywhere on the patch.
        let (w_min, w_max) = self
            .s
            .homogeneous()
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), h| {
                (lo.min(h[3]), hi.max(h[3]))
            });
        if !(w_min > 0. && w_max.is_finite()) {
            return Analytic::Other;
        }
        let (su, sv) = (spans(0), spans(1));
        let mut far = 0f64;
        for a in &su {
            let us = nodes(pu, *a);
            for b in &sv {
                for v in nodes(pv, *b) {
                    for u in &us {
                        far = far.max(an.distance(self.point([*u, v])));
                    }
                }
            }
        }
        let bound = 16. * det::powi(w_max / w_min, d as i32) * far;
        if !(bound <= tol * size) {
            return Analytic::Other;
        }
        // A sphere so large that rounding in a point's distance from it (a few ulps of `r`)
        // passes the tolerance tells nothing: four nearly coplanar grid points (a patch closed
        // around an axis, its seam and its poles) give one, and every point then lies "on" it.
        if let Analytic::Sphere { r, .. } = an {
            if !(64. * f64::EPSILON * r <= tol * size) {
                return Analytic::Other;
            }
        }
        if let Analytic::Cone { apex, a, .. } = an {
            // Reflecting a point of negative height onto the opening side moves it
            // twice its depth. Charge that distance to the remaining fit tolerance.
            if !self.s.above_plane(apex, a, 0.5 * (tol * size - bound)) {
                return Analytic::Other;
            }
        }
        an
    }

    /// The patch as a surface of revolution, when it is one: each row of its control net one
    /// way (a row across the profile's direction) the net of a circle about one axis, as a
    /// revolve makes it (rows of rational arcs, a row on the axis where the profile meets it).
    /// Its profile is then the patch's boundary at the start of the turning direction, read
    /// exactly from the net, and its silhouettes are traced along that profile
    /// ([`Rev::silhouette`]) rather than on a grid, which misses one that runs along the seam or
    /// along a grid line (a revolved spline seen square to its axis, #27331). Every grid point
    /// must lie on the revolution to `tol` of the patch's size. `None` otherwise.
    pub(crate) fn revolution(&self, tol: f64) -> Option<Rev> {
        let ctrl = self.s.homogeneous();
        let pts: Vec<Vec3> = ctrl.iter().filter_map(project).collect();
        if pts.len() != ctrl.len() {
            return None;
        }
        let (lo, hi) = pts
            .iter()
            .skip(1)
            .fold(pts.first().map(|p| (*p, *p))?, |(lo, hi), p| {
                (lo.min(*p), hi.max(*p))
            });
        let size = (hi - lo).len().max(1e-9);
        let [pu, pv] = self.s.degree();
        let knots = self.s.knots();
        let nu = knots.first()?.len().checked_sub(pu + 1)?;
        let nv = knots.get(1)?.len().checked_sub(pv + 1)?;
        let at = |i: usize, j: usize| ctrl.get(j * nu + i).copied();
        for k in [0usize, 1] {
            let (nk, nm, pk) = if k == 0 { (nu, nv, pu) } else { (nv, nu, pv) };
            // The boundary at the start of the turning direction is a curve of the net only
            // where the knots are clamped there.
            let kk = knots.get(k)?;
            let first = kk.first()?;
            if kk.iter().take(pk + 1).any(|x| x != first) {
                continue;
            }
            let row = |m: usize| -> Option<Vec<[f64; 4]>> {
                (0..nk)
                    .map(|t| if k == 0 { at(t, m) } else { at(m, t) })
                    .collect()
            };
            // Every row a circle about one axis, or a point (a pole) on it.
            let mut axis: Option<(Vec3, Vec3, C3)> = None;
            let mut poles = Vec::new();
            let mut ok = true;
            for m in 0..nm {
                let Some(r) = row(m) else {
                    ok = false;
                    break;
                };
                let cart: Vec<Vec3> = r.iter().filter_map(project).collect();
                let Some(&first) = cart.first() else {
                    ok = false;
                    break;
                };
                if cart.iter().all(|p| p.dist(first) <= tol * size) {
                    poles.push(first);
                    continue;
                }
                let Ok(curve) = super::curve::spline(kk, r) else {
                    ok = false;
                    break;
                };
                let Some((o, n, _)) = as_circle(&curve, tol) else {
                    ok = false;
                    break;
                };
                match &axis {
                    None => axis = Some((o, n, curve)),
                    Some((o0, a0, _)) => {
                        let w = o - *o0;
                        if n.cross(*a0).len() > 1e-9 || (w - *a0 * w.dot(*a0)).len() > tol * size {
                            ok = false;
                            break;
                        }
                    }
                }
            }
            let Some((o, mut a, circle)) = axis.filter(|_| ok) else {
                continue;
            };
            if poles.iter().any(|p| {
                let w = *p - o;
                (w - a * w.dot(a)).len() > tol * size
            }) {
                continue;
            }
            // Every row the same turn of its start: one angular basis for the whole net, so the
            // patch is the profile turned, between the grid points too (#27334 review).
            let rows: Option<Vec<Vec<[f64; 4]>>> = (0..nm).map(&row).collect();
            let Some(axis_slack) = rows.and_then(|rows| one_turn(&rows, kk, o, a)) else {
                continue;
            };
            // The profile: the boundary at the start of the turn, exactly.
            let column: Option<Vec<[f64; 4]>> = (0..nm)
                .map(|m| if k == 0 { at(0, m) } else { at(m, 0) })
                .collect();
            let profile = super::curve::spline(knots.get(1 - k)?, column?).ok()?;
            // The angle, from the start of a circle row: turning about +a, unwrapped.
            let [t0, t1] = circle.domain();
            let start = circle.at(t0) - o;
            let e1 = (start - a * start.dot(a)).normalized()?;
            let angle = |p: Vec3, a: Vec3| {
                let w = p - o;
                det::atan2(w.dot(a.cross(e1)), w.dot(e1))
            };
            if angle(circle.at(t0 + (t1 - t0) / 64.), a) < 0. {
                a = -a;
            }
            let mut turned = 0f64;
            let mut last = 0f64;
            for i in 1..=256 {
                let t = angle(circle.at(t0 + (t1 - t0) * i as f64 / 256.), a);
                let step = unwrapped(t, last) - last;
                if step < -1e-9 {
                    turned = f64::NAN;
                    break;
                }
                turned += step;
                last = unwrapped(t, last);
            }
            if !(turned > 0. && turned <= TAU + 1e-9) {
                continue;
            }
            let Ok(rev) = Rev::new(o, a, Some(e1), profile, [0., turned.min(TAU)]) else {
                continue;
            };
            let on = self.grid.iter().all(|p| {
                rev.inverse(*p, None)
                    .is_some_and(|uv| rev.point(uv).dist(*p) <= tol * size)
            });
            if on {
                return Some(Rev {
                    hull: Some((lo, hi)),
                    axis_slack,
                    ..rev
                });
            }
        }
        None
    }

    /// Cylinder/cone/sphere/torus candidates from iso-curves and grid samples.
    fn candidate(&self, tol: f64) -> Analytic {
        let size = self.size_hint().max(1e-9);
        let iso = |k: usize, x: f64| -> C3 {
            let n = 24;
            let pts = (0..=n)
                .map(|i| {
                    let t = super::vec::at(self.dom, k)[0]
                        + (super::vec::at(self.dom, k)[1] - super::vec::at(self.dom, k)[0])
                            * i as f64
                            / n as f64;
                    if k == 0 {
                        self.point([t, x])
                    } else {
                        self.point([x, t])
                    }
                })
                .collect();
            C3::Polyline(pts)
        };
        let straight = |c: &C3| {
            let C3::Polyline(p) = c else { return false };
            let (Some(a), Some(b)) = (p.first(), p.last()) else {
                return false;
            };
            let Some(e) = (*b - *a).normalized() else {
                return false;
            };
            p.iter()
                .all(|q| ((*q - *a) - e * (*q - *a).dot(e)).len() <= tol * size)
        };
        let circle_of = |k: usize, x: f64| -> Option<(Vec3, Vec3, f64)> {
            // Fit through exact surface points, then verify densely.
            let at = |f: f64| {
                let t = super::vec::at(self.dom, k)[0]
                    + (super::vec::at(self.dom, k)[1] - super::vec::at(self.dom, k)[0]) * f;
                if k == 0 {
                    self.point([t, x])
                } else {
                    self.point([x, t])
                }
            };
            let pts: Vec<Vec3> = (0..=32).map(|i| at(i as f64 / 32.)).collect();
            let sp = C3::Polyline(pts.clone());
            let (a, m, b) = (
                pts.first().copied()?,
                pts.get(16).copied()?,
                pts.get(8).copied()?,
            );
            let (u, v) = (m - a, b - a);
            let n = u.cross(v);
            let n2 = n.len2();
            // Nearly collinear relative to the points' own spacing.
            if n2 <= 1e-24 * u.len2() * v.len2() {
                return None;
            }
            let c = a + (v * u.len2() - u * v.len2()).cross(n) * (1. / (2. * n2));
            let nn = n.normalized()?;
            let r = c.dist(a);
            let ok = match &sp {
                C3::Polyline(p) => p
                    .iter()
                    .all(|q| (q.dist(c) - r).abs() <= tol * r && (*q - c).dot(nn).abs() <= tol * r),
                _ => false,
            };
            ok.then_some((c, nn, r))
        };
        for (line_dir, circ_dir) in [(1usize, 0usize), (0, 1)] {
            let mids = [0., 0.5, 1.].map(|f| {
                super::vec::at(self.dom, circ_dir)[0]
                    + (super::vec::at(self.dom, circ_dir)[1]
                        - super::vec::at(self.dom, circ_dir)[0])
                        * f
            });
            if !mids.iter().all(|x| straight(&iso(line_dir, *x))) {
                continue;
            }
            let ends = [0., 0.5, 1.].map(|f| {
                super::vec::at(self.dom, line_dir)[0]
                    + (super::vec::at(self.dom, line_dir)[1]
                        - super::vec::at(self.dom, line_dir)[0])
                        * f
            });
            let circles: Option<Vec<_>> = ends.iter().map(|x| circle_of(circ_dir, *x)).collect();
            let Some(circles) = circles else { continue };
            let (Some(c0), Some(c2)) = (circles.first(), circles.last()) else {
                continue;
            };
            let Some(axis) = (c2.0 - c0.0).normalized() else {
                continue;
            };
            if c0.1.cross(axis).len() > tol {
                continue;
            }
            if (c0.2 - c2.2).abs() <= tol * c0.2 {
                return Analytic::Cylinder {
                    p: c0.0,
                    a: axis,
                    r: c0.2,
                };
            }
            let dr = (c2.2 - c0.2) / c0.0.dist(c2.0);
            let half = det::atan(dr.abs());
            let dir = if dr > 0. { axis } else { -axis };
            let apex = c0.0 - dir * (c0.2 / dr.abs());
            return Analytic::Cone { apex, a: dir, half };
        }
        // Sphere: every grid point equidistant from the centre of four spread points. Several
        // spreads are tried: on a patch closed around (a full band) the corners meet at its seam.
        let g = self.g;
        let pick = |i: usize, j: usize| self.grid.get(j * (g + 1) + i).copied();
        let spreads = [
            [(0, 0), (g, 0), (g / 2, g / 2), (0, g)],
            [(0, 0), (g / 2, 0), (g / 4, g), (3 * g / 4, g / 2)],
            [(g / 3, 0), (0, g / 2), (2 * g / 3, g), (g, g / 3)],
        ];
        for q in spreads {
            let (Some(a), Some(b), Some(c), Some(d)) = (
                pick(q[0].0, q[0].1),
                pick(q[1].0, q[1].1),
                pick(q[2].0, q[2].1),
                pick(q[3].0, q[3].1),
            ) else {
                continue;
            };
            let Some(centre) = sphere_centre(a, b, c, d) else {
                continue;
            };
            let r = centre.dist(a);
            if r > 0.
                && self
                    .grid
                    .iter()
                    .all(|p| (p.dist(centre) - r).abs() <= tol * r)
            {
                return Analytic::Sphere { c: centre, r };
            }
        }
        // Torus: circles both ways, a meridian giving the tube's centre and radius and a
        // parallel the axis; then every grid point on that torus.
        let mid = |k: usize| self.dom.get(k).map_or(0., |d| 0.5 * (d[0] + d[1]));
        for (meridian, parallel) in [(0usize, 1usize), (1, 0)] {
            let (Some(m), Some(p)) = (
                circle_of(meridian, mid(parallel)),
                circle_of(parallel, mid(meridian)),
            ) else {
                continue;
            };
            let (a, minor) = (p.1, m.2);
            let c = p.0 + a * (m.0 - p.0).dot(a);
            let major = m.0.dist(c);
            if !(major > 0. && minor > 0.) {
                continue;
            }
            let on = self.grid.iter().all(|q| {
                let w = *q - c;
                let h = w.dot(a);
                (det::hypot((w - a * h).len() - major, h) - minor).abs() <= tol * (major + minor)
            });
            if on {
                return Analytic::Torus { c, a, major, minor };
            }
        }
        Analytic::Other
    }
}

fn sphere_centre(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> Option<Vec3> {
    // Solve 2(p_i - a).x = |p_i|^2 - |a|^2 for i = b, c, d.
    let rows = [b - a, c - a, d - a];
    let rhs = [
        b.len2() - a.len2(),
        c.len2() - a.len2(),
        d.len2() - a.len2(),
    ]
    .map(|v| v * 0.5);
    let [r0, r1, r2] = rows;
    let det = r0.dot(r1.cross(r2));
    if det.abs() <= 1e-18 * (1. + r0.len() * r1.len() * r2.len()) {
        return None;
    }
    let x = (r1.cross(r2) * rhs[0] + r2.cross(r0) * rhs[1] + r0.cross(r1) * rhs[2]) / det;
    x.is_finite().then_some(x)
}

/// The relative rounding allowed in an identity that is exact in real numbers: a few dozen
/// ulps, for the handful of rounded operations between the stored values and the comparison.
pub(super) const ROUNDING: f64 = 64. * f64::EPSILON;

/// Whether `rows` (each a row of homogeneous control points `[x w, y w, z w, w]` across the turn,
/// circles about the axis through `o` along `a`, or points on it) are one turn of their starts:
/// every row's start in one half-plane through the axis, and each control point its start's
/// point turned and scaled as the widest row's is, at its height, with the weights in the same
/// ratios. The net is then the profile's net times one circle's, so the surface is the profile
/// turned exactly, not only where a grid samples it. Both to the rounding only (#27334 review):
/// lengths to `ROUNDING` times the net's reach from the world origin, which bounds every
/// coordinate taken here (each goes through a projection, a difference and a few products and
/// dots, each rounded to ε of that reach), and weight ratios to `ROUNDING`. The widest row,
/// on `knots`, must itself be a circle to the rounding ([`circle_to_rounding`]): the rows only
/// share its turn, so a common swerve in it would pass the comparisons. Returns how far the true
/// axis may lie from the given one, at most, as the net proves it only to the rounding; `None`
/// when the net is no turn.
pub(super) fn one_turn(rows: &[Vec<[f64; 4]>], knots: &[f64], o: Vec3, a: Vec3) -> Option<f64> {
    let cart = |q: &[f64; 4]| {
        let [.., w] = *q;
        project(q).map(|p| (p - o, w))
    };
    let reach = rows
        .iter()
        .flatten()
        .map(|q| project(q).map(|p| p.len()))
        .try_fold(o.len(), |m, l| l.map(|l| m.max(l)))?;
    let (len, rel) = (ROUNDING * 2. * reach, ROUNDING);
    let starts = rows
        .iter()
        .map(|r| r.first().and_then(cart))
        .collect::<Option<Vec<_>>>()?;
    // The reference row: the one whose start is furthest from the axis, setting the half-plane
    // and the circle's basis with the least relative rounding.
    let (reference, radial) = rows
        .iter()
        .zip(&starts)
        .map(|(r, (v, _))| (r, *v - a * v.dot(a)))
        .max_by(|x, y| x.1.len().total_cmp(&y.1.len()))?;
    let e1 = (radial.len() > len)
        .then(|| radial.normalized())
        .flatten()?;
    let b = a.cross(e1);
    let local = |v: Vec3| (v.dot(e1), v.dot(b), v.dot(a));
    let (rv, rw) = reference.first().and_then(cart)?;
    let r0 = local(rv).0;
    // The circle's basis: each control point's place across and along e1 per unit radius, and
    // its weight per the start's.
    let basis = reference
        .iter()
        .map(|q| cart(q).map(|(v, w)| (local(v).0 / r0, local(v).1 / r0, w / rw)))
        .collect::<Option<Vec<_>>>()?;
    if !circle_to_rounding(reference, knots, o, e1, b, r0, reach) {
        return None;
    }
    let same = rows.iter().zip(&starts).all(|(r, (v0, w0))| {
        let (x0, y0, h0) = local(*v0);
        r.len() == basis.len()
            && y0.abs() <= len
            && x0 >= -len
            && r.iter().zip(&basis).all(|(q, (bx, by, bw))| {
                cart(q).is_some_and(|(v, w)| {
                    let (x, y, h) = local(v);
                    (x - x0 * bx).abs() <= len
                        && (y - x0 * by).abs() <= len
                        && (h - h0).abs() <= len
                        && (w - w0 * bw).abs() <= rel * (w0 * bw).abs()
                })
            })
    });
    // How far the true axis may lie from the given one: off by δ, the ring's identity is off
    // by about 2 r0 δ w², within its 12 reach² w² allowance only for δ up to 6 reach² / r0;
    // tilted by α, a row's controls rise by α r0, within `len` only for α up to 2 len / r0,
    // which moves a point up to 2 reach along the axis by 8 reach² / r0, all times `ROUNDING`.
    same.then_some(ROUNDING * (14. * reach * reach / r0 + 2. * reach))
}

/// Whether the row `ctrl` on `knots` is the circle of radius `r0` about the axis through `o` in
/// the plane of `e1` and `b`, to the rounding (#27334 review). On each Bézier piece of degree p,
/// with X, Y its homogeneous coordinates along `e1` and `b` from the axis and W its weight,
/// X² + Y² − r0² W² is a polynomial of degree 2p whose Bernstein coefficients are
/// c_k = Σ_{i+j=k} C(p,i) C(p,j) / C(2p,k) (X_i X_j + Y_i Y_j − r0² W_i W_j). It vanishes
/// identically, and with positive weights the row lies on the circle at every parameter, exactly
/// when every c_k does. Each is a convex combination of products of coordinates within `reach`
/// times the weight, so each rounds to `ROUNDING` times 12 reach² w²; the height is checked by
/// the caller.
fn circle_to_rounding(
    ctrl: &[[f64; 4]],
    knots: &[f64],
    o: Vec3,
    e1: Vec3,
    b: Vec3,
    r0: f64,
    reach: f64,
) -> bool {
    let choose = |n: usize, k: usize| (0..k).fold(1., |c, i| c * (n - i) as f64 / (i + 1) as f64);
    let pieces = super::spline::pieces(knots, ctrl);
    !pieces.is_empty()
        && pieces.iter().all(|(_, piece)| {
            let terms: Vec<(f64, f64, f64)> = piece
                .iter()
                .map(|&[x, y, z, w]| {
                    let v = Vec3::new(x, y, z) - o * w;
                    (v.dot(e1), v.dot(b), w)
                })
                .collect();
            let p = terms.len().saturating_sub(1);
            let w_max = terms.iter().fold(0f64, |m, t| m.max(t.2));
            let tol = ROUNDING * 12. * reach * reach * w_max * w_max;
            terms.iter().all(|t| t.2 > 0.)
                && (0..=2 * p).all(|k| {
                    let c: f64 = terms
                        .iter()
                        .enumerate()
                        .flat_map(|(i, ti)| {
                            terms
                                .iter()
                                .enumerate()
                                .filter(move |(j, _)| i + j == k)
                                .map(move |(j, tj)| {
                                    choose(p, i) * choose(p, j) / choose(2 * p, k)
                                        * (ti.0 * tj.0 + ti.1 * tj.1 - r0 * r0 * ti.2 * tj.2)
                                })
                        })
                        .sum();
                    c.abs() <= tol
                })
        })
}

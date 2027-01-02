//! Points of surfaces in their own parameters, and the parameters of a point on a surface.
//! Planes, splines and revolutions go through [`EvalSurface`]; cylinders, cones, spheres and
//! tori are evaluated and inverted in closed form, in angle and height.
//!
//! Evaluation never panics: a point that cannot be had (a vanishing weight, a parameter that
//! is not finite) is `None`.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests

use super::geometry::{Curve, Curve2, Frame, Surface};
use super::spline::{
    tabulate, trig_derivative, EvalCurve, EvalSurface, Partials, MAX_EVAL_KNOTS, MAX_EVAL_POINTS,
    MAX_SPLINE_DEGREE,
};
use super::uv::{self, Domain};
use super::vec::{v3, VecExt};
use super::{Collapse, CurveEval, EvalError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::math::det;
use crate::math::{Transform, Vec3};
use std::f64::consts::{FRAC_PI_2, TAU};

fn unsupported(what: impl std::fmt::Display) -> EvalError {
    EvalError::Unsupported(what.to_string())
}

/// A frame's origin and axes, z = x × y.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axes {
    /// The origin.
    pub o: Vec3,
    /// The x axis.
    pub x: Vec3,
    /// The y axis.
    pub y: Vec3,
    /// `x × y`.
    pub z: Vec3,
}
impl Axes {
    /// The frame's origin and axes.
    #[must_use]
    pub fn new(f: &Frame) -> Self {
        let (x, y) = (v3(f.x_axis), v3(f.y_axis));
        Axes {
            o: v3(f.origin),
            x,
            y,
            z: x.cross(y),
        }
    }
    /// `p` in the frame: (x, y, z) coordinates.
    #[must_use]
    pub fn local(&self, p: Vec3) -> [f64; 3] {
        let q = p - self.o;
        [q.dot(self.x), q.dot(self.y), q.dot(self.z)]
    }
    /// The radial direction at angle `u` and its derivative.
    fn radial(&self, u: f64) -> (Vec3, Vec3) {
        let (s, c) = det::sin_cos(u);
        (self.x * c + self.y * s, self.y * c - self.x * s)
    }
}

/// The angle of (a, b) in [0, 2π), `near`'s (or 0) on the axis, where it is undefined.
fn angle(a: f64, b: f64, near: Option<f64>) -> f64 {
    if a == 0.0 && b == 0.0 {
        return near.unwrap_or(0.0);
    }
    let u = det::atan2(b, a);
    if u < 0.0 {
        u + TAU
    } else {
        u
    }
}

/// A surface ready to evaluate.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)] // evaluated in place: a box would cost every evaluation a load
pub enum SurfaceEval {
    /// A plane, spline or revolution, with its parameter box.
    Eval(EvalSurface, Domain),
    /// [`Surface::Cylinder`].
    Cylinder {
        /// The frame.
        axes: Axes,
        /// The radius.
        radius: f64,
    },
    /// [`Surface::Cone`].
    Cone {
        /// The frame.
        axes: Axes,
        /// The radius at v = 0.
        radius_at_origin: f64,
        /// The radius's change per unit height, `tan(half_angle)`.
        slope: f64,
    },
    /// [`Surface::Sphere`].
    Sphere {
        /// The frame.
        axes: Axes,
        /// The radius.
        radius: f64,
    },
    /// [`Surface::Torus`].
    Torus {
        /// The frame.
        axes: Axes,
        /// The ring's radius.
        major: f64,
        /// The tube's radius.
        minor: f64,
        /// The tube angle at v = 0 (`Surface::Torus::tube_start`).
        tube: f64,
    },
}

impl SurfaceEval {
    /// The evaluator of `s`.
    pub fn new(s: &Surface) -> Result<Self, EvalError> {
        let eval = |e: EvalSurface| {
            let dom = uv::domain(&e);
            Ok(SurfaceEval::Eval(e, dom))
        };
        match s {
            Surface::Plane {
                origin,
                u_axis,
                v_axis,
            } => eval(EvalSurface::Plane {
                origin: v3(*origin),
                du: v3(*u_axis),
                dv: v3(*v_axis),
            }),
            Surface::PlaneThrough {
                origin,
                u_point,
                v_point,
            } => {
                let o = v3(*origin);
                eval(EvalSurface::Plane {
                    origin: o,
                    du: v3(*u_point) - o,
                    dv: v3(*v_point) - o,
                })
            }
            Surface::Cylinder { frame, radius } => Ok(SurfaceEval::Cylinder {
                axes: Axes::new(frame),
                radius: *radius,
            }),
            Surface::Cone {
                frame,
                radius_at_origin,
                half_angle,
            } => Ok(SurfaceEval::Cone {
                axes: Axes::new(frame),
                radius_at_origin: *radius_at_origin,
                slope: det::tan(*half_angle),
            }),
            Surface::Sphere { frame, radius } => Ok(SurfaceEval::Sphere {
                axes: Axes::new(frame),
                radius: *radius,
            }),
            Surface::Torus {
                frame,
                major_radius,
                minor_radius,
                tube_start,
            } => Ok(SurfaceEval::Torus {
                axes: Axes::new(frame),
                major: *major_radius,
                minor: *minor_radius,
                tube: *tube_start,
            }),
            // A label with no (u, v) of its own: its face evaluates its NURBS form.
            Surface::BallPatch { .. } => Err(unsupported(
                "a ball patch's label (evaluate its NURBS form)",
            )),
            Surface::Spline {
                u_knots,
                v_knots,
                points,
            } => {
                let rows: Vec<Vec<[f64; 4]>> = points
                    .iter()
                    .map(|r| r.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect())
                    .collect();
                eval(nurbs(u_knots, v_knots, &rows)?)
            }
            Surface::RationalSpline {
                u_knots,
                v_knots,
                homogeneous,
            } => eval(nurbs(u_knots, v_knots, homogeneous)?),
            Surface::PlacedRevolution {
                profile,
                origin,
                axis,
                matrix,
                forward,
            } => {
                // An intersection profile is refused on the record, before descending into it:
                // its surfaces may be revolutions of intersections in turn, nested without end.
                if matches!(**profile, Curve::SurfaceIntersection { .. }) {
                    return Err(unsupported(
                        "a revolution of a conic, polyline or intersection profile",
                    ));
                }
                let profile = match CurveEval::new(profile)? {
                    CurveEval::Spline(c) => c,
                    CurveEval::Line { start, end } => EvalCurve::new(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        vec![[start.x, start.y, start.z, 1.0], [end.x, end.y, end.z, 1.0]],
                    ),
                    _ => {
                        return Err(unsupported(
                            "a revolution of a conic, polyline or intersection profile",
                        ));
                    }
                };
                let axis = v3(*axis)
                    .normalized()
                    .ok_or_else(|| EvalError::Invalid("revolution axis".into()))?;
                // Column-major: matrix[column][row].
                let [c0, c1, c2, c3] = *matrix;
                let transform = [0, 1, 2].map(|r| {
                    let at = |c: [f64; 4]| c.get(r).copied().unwrap_or(0.0);
                    [at(c0), at(c1), at(c2), at(c3)]
                });
                eval(EvalSurface::Revolved {
                    profile,
                    origin: v3(*origin),
                    axis,
                    transform,
                    swap: !forward,
                })
            }
        }
    }

    /// The parameter box and periods.
    pub fn domain(&self) -> Domain {
        let turn = (Some((0.0, TAU)), Some(TAU));
        let open = (None, None);
        let ((ru, pu), (rv, pv)) = match self {
            SurfaceEval::Eval(_, dom) => return *dom,
            SurfaceEval::Cylinder { .. } | SurfaceEval::Cone { .. } => (turn, open),
            SurfaceEval::Sphere { .. } => (turn, (Some((-FRAC_PI_2, FRAC_PI_2)), None)),
            SurfaceEval::Torus { .. } => (turn, turn),
        };
        Domain {
            range: [ru, rv],
            period: [pu, pv],
        }
    }

    /// Point and first partial derivatives at (u, v).
    pub fn derivs(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        if !(u.is_finite() && v.is_finite()) {
            return None;
        }
        Some(match self {
            SurfaceEval::Eval(e, _) => return e.derivs(u, v),
            SurfaceEval::Cylinder { axes: a, radius } => {
                let (r, dr) = a.radial(u);
                (a.o + a.z * v + r * *radius, dr * *radius, a.z)
            }
            SurfaceEval::Cone {
                axes: a,
                radius_at_origin,
                slope,
            } => {
                let (r, dr) = a.radial(u);
                let rv = radius_at_origin + v * slope;
                (a.o + a.z * v + r * rv, dr * rv, a.z + r * *slope)
            }
            SurfaceEval::Sphere { axes: a, radius } => {
                let (r, dr) = a.radial(u);
                let (s, c) = det::sin_cos(v);
                (
                    a.o + (r * c + a.z * s) * *radius,
                    dr * (c * radius),
                    (a.z * c - r * s) * *radius,
                )
            }
            SurfaceEval::Torus {
                axes: a,
                major,
                minor,
                tube,
            } => {
                let (r, dr) = a.radial(u);
                let (s, c) = det::sin_cos(v + tube);
                let ring = major + minor * c;
                (
                    a.o + r * ring + a.z * (minor * s),
                    dr * ring,
                    (a.z * c - r * s) * *minor,
                )
            }
        })
    }

    /// The point at `uv`.
    #[must_use]
    pub fn point(&self, uv: [f64; 2]) -> Option<Vec3> {
        self.derivs(uv[0], uv[1]).map(|d| d.0)
    }

    /// Natural normal, including the spline evaluator's limit at a pole.
    pub(super) fn natural_normal(&self, [u, v]: [f64; 2]) -> Option<Vec3> {
        if let Self::Eval(s @ EvalSurface::Nurbs(_), _) = self {
            return s.eval(u, v).ok().map(|(_, n)| n);
        }
        let (_, du, dv) = self.derivs(u, v)?;
        du.cross(dv).normalized()
    }

    /// Whether the natural orientations of two qualified coplanar supports
    /// oppose each other. Each parameter rectangle must have a regular interior.
    pub fn opposed_to(
        &self,
        domain: [[f64; 2]; 2],
        support: &Self,
        support_domain: [[f64; 2]; 2],
    ) -> Option<bool> {
        let normal = |surface: &Self, domain: [[f64; 2]; 2]| {
            let [u, v] = domain.map(|[a, b]| a + (b - a) * 0.37);
            surface.natural_normal([u, v])
        };
        Some(normal(self, domain)?.dot(normal(support, support_domain)?) < 0.0)
    }

    /// The second partial derivatives `(S_uu, S_uv, S_vv)` at (u, v): in closed form on the
    /// analytic surfaces, from the basis functions' own second derivatives on a spline; `None`
    /// for a revolution ([`EvalSurface::second`]).
    pub fn second(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        if !(u.is_finite() && v.is_finite()) {
            return None;
        }
        Some(match self {
            SurfaceEval::Eval(e, _) => return e.second(u, v),
            SurfaceEval::Cylinder { axes: a, radius } => {
                (a.radial(u).0 * -*radius, Vec3::ZERO, Vec3::ZERO)
            }
            SurfaceEval::Cone {
                axes: a,
                radius_at_origin,
                slope,
            } => {
                let (r, dr) = a.radial(u);
                (r * -(radius_at_origin + v * slope), dr * *slope, Vec3::ZERO)
            }
            SurfaceEval::Sphere { axes: a, radius } => {
                let (r, dr) = a.radial(u);
                let (s, c) = det::sin_cos(v);
                (
                    r * (-c * radius),
                    dr * (-s * radius),
                    (r * c + a.z * s) * -*radius,
                )
            }
            SurfaceEval::Torus {
                axes: a,
                major,
                minor,
                tube,
            } => {
                let (r, dr) = a.radial(u);
                let (s, c) = det::sin_cos(v + tube);
                (
                    r * -(major + minor * c),
                    dr * (-s * minor),
                    (r * c + a.z * s) * -*minor,
                )
            }
        })
    }

    /// The first three derivatives of the parameter line `uv + t * direction` on an open spline
    /// ([`EvalSurface::spline_line_derivatives`]): at the boundary, the continuation of the end
    /// span. `None` on every other surface, at an interior knot and outside the knots.
    pub fn spline_line_derivatives(&self, uv: [f64; 2], direction: [f64; 2]) -> Option<[Vec3; 3]> {
        match self {
            SurfaceEval::Eval(e, _) => e.spline_line_derivatives(uv, direction),
            _ => None,
        }
    }

    /// The partials of a spline on the side of a knot a face keeps, where the face's boundary runs
    /// along it ([`EvalSurface::partials_kept`]). `None` elsewhere and on every other surface.
    #[must_use]
    pub fn partials_kept(&self, uv: [f64; 2], run: Vec3, along: Vec3) -> Option<Partials> {
        match self {
            SurfaceEval::Eval(e, _) => e.partials_kept(uv, run, along),
            _ => None,
        }
    }

    /// Whether the line through (u, v) square to `along` in the tangent plane is a straight line
    /// of the surface by its form, not by a reading of its bending: every line of a plane; a
    /// ruling of a cylinder or a cone (`S_v`), or the parameter line of a spline that is one
    /// straight span (degree 1, two controls) in that direction, where `along` is square to that
    /// ruling within `tilt` (the sine of the angle between them). Such a line stays straight as
    /// the surface is continued naturally past its box, so a run along it is flat however far it
    /// goes. False on a sphere, a torus, a revolution, a spline curved both ways, at a point that
    /// cannot be evaluated, or for an `along` that vanishes or is not finite.
    #[must_use]
    pub fn straight_square_to(&self, u: f64, v: f64, along: Vec3, tilt: f64) -> bool {
        let Some(along) = along.normalized() else {
            return false;
        };
        let Some((_, su, sv)) = self.derivs(u, v) else {
            return false;
        };
        let ruling = match self {
            SurfaceEval::Eval(EvalSurface::Plane { .. }, _) => return true,
            SurfaceEval::Cylinder { .. } | SurfaceEval::Cone { .. } => sv,
            SurfaceEval::Eval(EvalSurface::Nurbs(n), _) => match (n.degree(), n.count()) {
                ([_, 1], [_, 2]) => sv,
                ([1, _], [2, _]) => su,
                _ => return false,
            },
            _ => return false,
        };
        let Some(ruling) = ruling.normalized() else {
            return false;
        };
        // `along` square to the ruling: then the line square to `along` in the tangent plane
        // (spanned by both) is the ruling itself.
        along.dot(ruling).abs() <= tilt
    }

    /// The partial derivatives at (u, v) up to the fourth order ([`Partials`]), exactly: in closed
    /// form on the analytic surfaces (angles differentiate as `cos(t + kπ/2)`), on the display
    /// evaluator otherwise ([`EvalSurface::partials`]).
    pub fn partials(&self, u: f64, v: f64) -> Option<Partials> {
        if !(u.is_finite() && v.is_finite()) {
            return None;
        }
        // The i-th derivative of the radial direction at angle u, and the k-th of cos and sin at v.
        let radial = |a: &Axes, i: usize| {
            let (c, s) = trig_derivative(u, i);
            a.x * c + a.y * s
        };
        let at_v = |k: usize| trig_derivative(v, k);
        let lift =
            |a: &Axes, i: usize, j: usize, x: Vec3| if i == 0 && j == 0 { a.o + x } else { x };
        match self {
            SurfaceEval::Eval(e, _) => e.partials(u, v),
            SurfaceEval::Cylinder { axes: a, radius } => tabulate(|i, j| {
                let height = match j {
                    0 if i == 0 => a.z * v,
                    1 if i == 0 => a.z,
                    _ => Vec3::ZERO,
                };
                let ring = if j == 0 {
                    radial(a, i) * *radius
                } else {
                    Vec3::ZERO
                };
                Some(lift(a, i, j, ring + height))
            }),
            SurfaceEval::Cone {
                axes: a,
                radius_at_origin,
                slope,
            } => tabulate(|i, j| {
                let (height, rv) = match j {
                    0 => (
                        if i == 0 { a.z * v } else { Vec3::ZERO },
                        radius_at_origin + v * slope,
                    ),
                    1 => (if i == 0 { a.z } else { Vec3::ZERO }, *slope),
                    _ => (Vec3::ZERO, 0.0),
                };
                Some(lift(a, i, j, radial(a, i) * rv + height))
            }),
            SurfaceEval::Sphere { axes: a, radius } => tabulate(|i, j| {
                let (c, s) = at_v(j);
                let pole = if i == 0 { a.z * s } else { Vec3::ZERO };
                Some(lift(a, i, j, (radial(a, i) * c + pole) * *radius))
            }),
            SurfaceEval::Torus {
                axes: a,
                major,
                minor,
                tube,
            } => tabulate(|i, j| {
                let (c, s) = trig_derivative(v + tube, j);
                let ring = if j == 0 { major + minor * c } else { minor * c };
                let tube = if i == 0 {
                    a.z * (minor * s)
                } else {
                    Vec3::ZERO
                };
                Some(lift(a, i, j, radial(a, i) * ring + tube))
            }),
        }
    }

    /// The parameters of `p`, a point within `accept` of the surface, from `near` when given
    /// (not unwrapped to it).
    pub fn project(&self, p: Vec3, near: Option<[f64; 2]>, accept: f64) -> Option<[f64; 2]> {
        if let SurfaceEval::Eval(e @ EvalSurface::Nurbs(n), dom) = self {
            // The spline's kept grid is over its own domain ([`uv::project`]).
            if *dom == uv::domain(e) {
                return uv::project_with(e, dom, n.starts(), p, near, accept);
            }
        }
        self.project_with(&uv::Starts::default(), p, near, accept)
    }

    /// Whether the point at `uv` is the foot of `p` on the surface: `p` lies off it along the
    /// normal there, the part of `p − S(uv)` in the tangent plane no longer than `reach`. A
    /// projection onto a bounded surface ([`Self::project`]) of a point beyond its parameter box
    /// lands on the box's boundary with `p` off to the side, which is no foot. `None` where the
    /// point cannot be evaluated or the partials are parallel (no tangent plane).
    pub fn is_foot(&self, uv: [f64; 2], p: Vec3, reach: f64) -> Option<bool> {
        let (q, su, sv) = self.derivs(uv[0], uv[1])?;
        let n = su.cross(sv);
        let nn = n.dot(n);
        if !(nn > 0.0) || !nn.is_finite() {
            return None;
        }
        let d = p - q;
        let sideways = d - n * (d.dot(n) / nn);
        Some(sideways.length() <= reach)
    }

    /// Whether this surface's natural normal (`∂S/∂u × ∂S/∂v`) and `other`'s, each at the point of
    /// its surface nearest `p`, lean against each other: are more than a right angle apart. `None`
    /// where a surface has no point for `p` or its partials are parallel there (a pole, an apex).
    pub fn normals_oppose(&self, other: &SurfaceEval, p: Vec3) -> Option<bool> {
        let normal = |s: &SurfaceEval| {
            let [u, v] = s.project(p, None, f64::INFINITY)?;
            let (_, su, sv) = s.derivs(u, v)?;
            let n = su.cross(sv);
            let nn = n.dot(n);
            (nn > 0.0 && nn.is_finite()).then_some(n)
        };
        Some(normal(self)?.dot(normal(other)?) < 0.0)
    }

    /// [`SurfaceEval::project`] with the search grid of a spline or revolution kept in `starts`
    /// ([`uv::project_with`]), which must serve this surface only.
    pub fn project_with(
        &self,
        starts: &uv::Starts,
        p: Vec3,
        near: Option<[f64; 2]>,
        accept: f64,
    ) -> Option<[f64; 2]> {
        let q = match self {
            SurfaceEval::Eval(e, dom) => return uv::project_with(e, dom, starts, p, near, accept),
            SurfaceEval::Cylinder { axes, .. } => {
                let [a, b, h] = axes.local(p);
                [angle(a, b, near.map(|n| n[0])), h]
            }
            SurfaceEval::Cone {
                axes,
                radius_at_origin,
                slope,
            } => {
                // The nearest point of the generator line through p's half-plane.
                let [a, b, h] = axes.local(p);
                [
                    angle(a, b, near.map(|n| n[0])),
                    ((det::hypot(a, b) - radius_at_origin) * slope + h) / (1.0 + slope * slope),
                ]
            }
            SurfaceEval::Sphere { axes, .. } => {
                let [a, b, h] = axes.local(p);
                [
                    angle(a, b, near.map(|n| n[0])),
                    det::atan2(h, det::hypot(a, b)),
                ]
            }
            SurfaceEval::Torus {
                axes, major, tube, ..
            } => {
                let [a, b, h] = axes.local(p);
                let v = (det::atan2(h, det::hypot(a, b) - major) - tube).rem_euclid(TAU);
                [angle(a, b, near.map(|n| n[0])), v]
            }
        };
        (q[0].is_finite() && q[1].is_finite() && self.point(q).is_some_and(|s| s.dist(p) <= accept))
            .then_some(q)
    }

    /// Which directions are collapsed at `uv`, exactly (to rounding), or within `reach` mm
    /// ([`super::collapse`]): a spline or revolution by its iso-lines, an analytic form by the
    /// radius of its circle along the angle in closed form (a cone's apex, a sphere's pole, a
    /// torus's ring or tube of radius zero), within the reach only where its circles are
    /// somewhere wider than the reach ([`Self::pole_within`]). Refused with a typed error where
    /// that cannot be decided.
    pub fn collapse(&self, uv: [f64; 2], reach: f64) -> Result<Collapse, EvalError> {
        super::collapse::check(uv, reach)?;
        let v = uv[1];
        let (g, unit, circle) = (
            crate::nurbs::math::gamma,
            crate::nurbs::math::UNIT,
            super::collapse::circle,
        );
        // The circle along u of radius `r`, rounded within `err`; v moves the point along a
        // straight line or a circle of radius `along_v` (a cylinder's and cone's generator never
        // stands still; a torus's tube does when its radius is zero).
        //
        // A direction is collapsed within the reach only where the surface narrows to a pole
        // there: where its circles are nowhere wider than the reach (a 0.05 mm round, a 0.05 mm
        // ball, in a file of 0.1 mm uncertainty) the surface is thin, not collapsed, and only an
        // exact pole is one. Taken as one everywhere, every point of such a face was on a pole,
        // its box bounded nothing and the face was lost ("a face whose boundary does not lie on
        // its surface").
        let within = |widest: f64| {
            if 2.0 * widest.abs() > reach {
                reach
            } else {
                0.0
            }
        };
        let (u_flag, v_flag) = match self {
            SurfaceEval::Eval(e, _) => return super::collapse::collapse(e, uv, reach),
            SurfaceEval::Cylinder { radius, .. } => (circle(*radius, 0.0, within(*radius))?, false),
            SurfaceEval::Cone {
                radius_at_origin,
                slope,
                ..
            } => {
                let r = radius_at_origin + v * slope;
                let err = g(2) * (radius_at_origin.abs() + (v * slope).abs());
                (circle(r, err, reach)?, false)
            }
            SurfaceEval::Sphere { radius, .. } => {
                // R cos v, its cosine rounded, and the pole's own latitude (π/2) not being a
                // float: the parameter given for it is off by up to its rounding.
                let err = radius.abs() * (g(3) + 2.0 * unit * v.abs());
                (
                    circle(radius * det::cos(v), err, within(*radius))?,
                    circle(*radius, 0.0, within(*radius))?,
                )
            }
            SurfaceEval::Torus {
                major, minor, tube, ..
            } => {
                let w = v + tube;
                let ring = major + minor * det::cos(w);
                let err = g(4) * (major.abs() + minor.abs()) + minor.abs() * 2.0 * unit * w.abs();
                (
                    circle(ring, err, within(major.abs() + minor.abs()))?,
                    circle(*minor, 0.0, within(*minor))?,
                )
            }
        };
        Ok(Collapse::of([u_flag, v_flag]))
    }

    /// Whether moving along each direction at `uv` leaves the point where it is (a pole):
    /// [`Self::collapse`] at no reach.
    pub fn pole(&self, uv: [f64; 2]) -> Result<[bool; 2], EvalError> {
        Ok(self.collapse(uv, 0.0)?.flags())
    }

    /// [`Self::pole`], or within `reach` mm of one: moving along a direction across its whole
    /// range moves the point no more than `reach`, certified (a boundary point that lies at a
    /// pole to within a tolerance, where its periodic parameter is free).
    ///
    /// On an analytic form a direction is collapsed within the reach only where the surface
    /// narrows to a pole: where its circles along that direction are somewhere wider than the
    /// reach (a cone's apex; a sphere's poles when its diameter exceeds the reach; a torus's ring
    /// when it does). A form whose circles are nowhere wider (a cylinder, a sphere's meridian, a
    /// torus's tube, or any of them no more than the reach across) is thin, not collapsed: only
    /// an exact pole is one there. A cylinder never is. Splines and revolutions do not follow
    /// that rule yet: their iso-lines are decided within the reach ([`super::collapse`]).
    ///
    /// A spline's parameters off its knot range (a pcurve's end fitted a little past it) are
    /// asked at the nearest point of the range with the reach less a certified bound on the
    /// shift that move makes ([`super::collapse::collapse_near`]); by the triangle inequality a
    /// pole there is a pole within `reach` at `uv`. A shift not under `reach` is refused
    /// ([`EvalError::OffRange`]), never answered.
    pub fn pole_within(&self, uv: [f64; 2], reach: f64) -> Result<[bool; 2], EvalError> {
        if let SurfaceEval::Eval(e, _) = self {
            return Ok(super::collapse::collapse_near(e, uv, reach)?.flags());
        }
        Ok(self.collapse(uv, reach)?.flags())
    }

    /// [`Self::pole_within`], except that a point off a spline's knot range within the reach
    /// whose certificate (twice the bound on the move onto the range) exceeds it is not
    /// certified a pole, and no pole is answered, not a refusal
    /// ([`super::collapse::collapse_near_certified`]): the stricter no-pole path applies (a
    /// loop's uses must meet within half a period) and a point never read as a pole without a
    /// certificate. Every other refusal stays, a point far past the range (a certificate of
    /// twice the reach or more) and a rational net's off both ranges included.
    pub fn pole_if_certified(&self, uv: [f64; 2], reach: f64) -> Result<[bool; 2], EvalError> {
        if let SurfaceEval::Eval(e, _) = self {
            return Ok(super::collapse::collapse_near_certified(e, uv, reach)?.flags());
        }
        self.pole_within(uv, reach)
    }

    /// Whether the piece of the iso-line along `d` through `uv` over the `d` parameters `range`
    /// lies within `reach` mm of `centre`, certified ([`super::collapse::iso_within`]): where a
    /// loop's uses meet a jump apart at a vertex, the run between them inside its tolerance. A
    /// plane's or a spline's only, any other surface refused.
    pub fn iso_within(
        &self,
        uv: [f64; 2],
        d: usize,
        range: (f64, f64),
        centre: Vec3,
        reach: f64,
    ) -> Result<bool, EvalError> {
        Ok(self.iso_reach(uv, d, range, centre, reach)? == Some(true))
    }

    /// Certify that an iso-line piece lies inside a ball (`Some(true)`) or has a
    /// point outside it (`Some(false)`). `None` means the enclosure leaves the
    /// decision open. Takes the same input as [`Self::iso_within`].
    pub fn iso_reach(
        &self,
        uv: [f64; 2],
        d: usize,
        range: (f64, f64),
        centre: Vec3,
        reach: f64,
    ) -> Result<Option<bool>, EvalError> {
        match self {
            SurfaceEval::Eval(e, _) => super::collapse::iso_reach(e, uv, d, range, centre, reach),
            _ => Err(EvalError::Unevaluable(
                "an iso-line piece of a surface that is not a spline".into(),
            )),
        }
    }

    /// A certified bound on how far the surface moves per unit of parameter `d`, over the
    /// points whose other parameter lies in `across`, or past an end of the range it reaches by
    /// at most `beyond_across`, and whose `d` parameter is on the knot range or past it by at
    /// most `beyond` ([`super::collapse::partial_bound`]); a polynomial spline's only, any other
    /// surface refused.
    pub fn partial_bound(
        &self,
        d: usize,
        across: [f64; 2],
        beyond: f64,
        beyond_across: f64,
    ) -> Result<f64, EvalError> {
        match self {
            SurfaceEval::Eval(e, _) => {
                super::collapse::partial_bound(e, d, across, beyond, beyond_across)
            }
            _ => Err(EvalError::Unevaluable(
                "a partial bound of a surface that is not a spline".into(),
            )),
        }
    }

    /// A certified bound on how far the surface moves when a point of the strip `along` ×
    /// `across` moves along `d` by at most `o` within it
    /// ([`super::collapse::strip_shift_bound`]); a spline's only, any other surface refused.
    pub fn strip_shift_bound(
        &self,
        d: usize,
        along: [f64; 2],
        across: [f64; 2],
        o: f64,
    ) -> Result<f64, EvalError> {
        match self {
            SurfaceEval::Eval(e, _) => super::collapse::strip_shift_bound(e, d, along, across, o),
            _ => Err(EvalError::Unevaluable(
                "a shift bound of a surface that is not a spline".into(),
            )),
        }
    }

    /// A certified bound on how far the surface moves when a point of the strip `along` ×
    /// `across` moves along `d` by at most `o` within it, taken on each knot span the strip
    /// meets by itself ([`super::collapse::piece_shift_bound`]); a spline's only, any other
    /// surface refused.
    pub fn piece_shift_bound(
        &self,
        d: usize,
        along: [f64; 2],
        across: [f64; 2],
        o: f64,
    ) -> Result<f64, EvalError> {
        match self {
            SurfaceEval::Eval(e, _) => super::collapse::piece_shift_bound(e, d, along, across, o),
            _ => Err(EvalError::Unevaluable(
                "a shift bound of a surface that is not a spline".into(),
            )),
        }
    }

    /// A pcurve whose control points run a little past the knot range put on it, with a
    /// certified bound on how far that moves the surface under it, refused past `tolerance`
    /// ([`super::collapse::pcurve_onto_knots`]); `None` when it is on the range. A spline's
    /// only (a rational one past one of its ranges), any other surface refused.
    pub fn pcurve_onto_knots(
        &self,
        pc: &Curve2,
        tolerance: f64,
    ) -> Result<Option<super::collapse::OntoKnots>, EvalError> {
        match self {
            SurfaceEval::Eval(e, _) => super::collapse::pcurve_onto_knots(e, pc, tolerance),
            _ => Err(EvalError::Unevaluable(
                "a pcurve onto the knot range of a surface that is not a spline".into(),
            )),
        }
    }
}

/// A tensor spline's rows (`rows[i][j]`, i along u) as the evaluator's u-fastest array.
fn nurbs(
    u_knots: &[f64],
    v_knots: &[f64],
    rows: &[Vec<[f64; 4]>],
) -> Result<EvalSurface, EvalError> {
    let (nu, nv) = (rows.len(), rows.first().map_or(0, Vec::len));
    let degree = |k: &[f64], n: usize| {
        k.len()
            .checked_sub(n + 1)
            .ok_or_else(|| EvalError::Invalid("spline degree".into()))
    };
    let (pu, pv) = (degree(u_knots, nu)?, degree(v_knots, nv)?);
    if pu.max(pv) > MAX_SPLINE_DEGREE || pu.min(pv) == 0 {
        return Err(unsupported(format!(
            "a spline surface of degree ({pu}, {pv})"
        )));
    }
    if u_knots.len().max(v_knots.len()) > MAX_EVAL_KNOTS || nu.saturating_mul(nv) > MAX_EVAL_POINTS
    {
        return Err(EvalError::TooLarge(format!(
            "a spline surface of {nu} × {nv} points"
        )));
    }
    let mut ctrl = Vec::new();
    ctrl.try_reserve_exact(nu * nv).map_err(|_| {
        EvalError::TooLarge(format!(
            "a spline surface of {nu} × {nv} points: no memory for its net"
        ))
    })?;
    for j in 0..nv {
        for row in rows {
            ctrl.push(
                *row.get(j)
                    .ok_or_else(|| EvalError::Invalid("ragged surface".into()))?,
            );
        }
    }
    Ok(EvalSurface::nurbs(
        [pu, pv],
        [u_knots.to_vec(), v_knots.to_vec()],
        [nu, nv],
        ctrl,
    ))
}

/// Four-point Gauss–Legendre nodes and weights on `[−1, 1]`.
const GAUSS4: [(f64, f64); 4] = [
    (-0.861_136_311_594_052_6, 0.347_854_845_137_453_8),
    (-0.339_981_043_584_856_3, 0.652_145_154_862_546_2),
    (0.339_981_043_584_856_3, 0.652_145_154_862_546_2),
    (0.861_136_311_594_052_6, 0.347_854_845_137_453_8),
];

/// Whether `surface` is one of revolution about the line through `origin` along `axis` (any
/// length): a cylinder, cone, sphere or torus whose frame's z, or a placed revolution whose axis
/// mapped by its matrix, is that line (the axis its seam is a profile about) within `tol` over
/// `reach` either side of the origins ([`Axis2Placement::are_coaxial`]). `false` for any other
/// surface and an axis of no length.
#[must_use]
pub fn turns_about(surface: &Surface, origin: Vec3, axis: Vec3, tol: f64, reach: f64) -> bool {
    let Some((own_origin, own_axis)) = turning_line(surface) else {
        return false;
    };
    let line = |origin: Vec3, axis: Vec3| {
        let mut line = Axis2Placement::from_plane(axis.unit_axis_direction(0.0)?, 0.0);
        line.set_origin(origin);
        Some(line)
    };
    match (line(own_origin, own_axis), line(origin, axis)) {
        (Some(own), Some(line)) => own.are_coaxial(&line, tol, reach),
        _ => false,
    }
}

/// A point on the line `surface` is turned about, and the line's direction (any length): the
/// frame's z of a cylinder, cone, sphere or torus, or a placed revolution's axis mapped by its
/// matrix. `None` for any other surface.
fn turning_line(surface: &Surface) -> Option<(Vec3, Vec3)> {
    match surface {
        Surface::Cylinder { frame, .. }
        | Surface::Cone { frame, .. }
        | Surface::Sphere { frame, .. }
        | Surface::Torus { frame, .. } => {
            let own = Axis2Placement::new(v3(frame.origin), v3(frame.x_axis), v3(frame.y_axis));
            Some((own.origin(), own.z_axis()))
        }
        Surface::PlacedRevolution {
            origin,
            axis,
            matrix,
            ..
        } => Some(Transform { m: *matrix }.transform_line(v3(*origin), v3(*axis))),
        _ => None,
    }
}

/// Whether the curve through `points` (in order, on `surface`) runs down it as the line that closes
/// a turned or an extruded face does: every point lies within `tol` of the line from the first to
/// the last, or of one half plane from the line the surface is turned about. A helix round a coil
/// and the long way round a bent pipe do neither. `false` for fewer than two points, or a curve
/// that starts and ends at one point and is in no such half plane.
#[must_use]
pub fn runs_down(surface: &Surface, points: &[Vec3], tol: f64) -> bool {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return false;
    };
    let straight = (*last - *first)
        .unit_axis_direction(0.0)
        .is_some_and(|along| {
            points
                .iter()
                .all(|p| (*p - *first).cross(along).length() <= tol)
        });
    straight || points.len() > 1 && in_a_half_plane(surface, points, tol) == Some(true)
}

/// Whether `points` lie within `tol` of one half plane from the line `surface` is turned about:
/// that of the point farthest from the line. `None` where it is not turned, or all are on the line.
fn in_a_half_plane(surface: &Surface, points: &[Vec3], tol: f64) -> Option<bool> {
    let (origin, axis) = turning_line(surface)?;
    let axis = axis.unit_axis_direction(0.0)?;
    let out = |p: &Vec3| {
        let from = *p - origin;
        from - axis * from.dot(axis)
    };
    let far = points
        .iter()
        .map(out)
        .max_by(|a, b| a.length().total_cmp(&b.length()))?;
    let way = far.unit_axis_direction(tol)?;
    Some(points.iter().map(out).all(|w| {
        let along = w.dot(way);
        (w - way * along).length() <= tol && along >= -tol
    }))
}

/// Pieces each pcurve is integrated in, and how many Gauss panels cover a v range.
const FLUX_PIECES: usize = 32;
const FLUX_PANELS: usize = 4;

/// The flux of `field` through a face, `∫∫ field(S)·(S_u × S_v) du dv` over the (u, v) region its
/// loops (record convention, each use its pcurve and direction) bound, by Green's theorem:
/// `∮ −G du` with `G(u, v) = ∫ field·N ds` from `v0` to `v`. A quadrature for the sign of a
/// shell's volume (`field = p / 3`) or a winding number, which only has to be right to well
/// under a half: no geometry is made from it. Loops round a periodic direction need no seam
/// edge, as a seam's two runs at constant u add nothing to `∮ G du`.
pub fn face_flux(
    s: &SurfaceEval,
    v0: f64,
    loops: &[Vec<(&Curve2, bool)>],
    field: &dyn Fn(Vec3) -> Vec3,
) -> Option<f64> {
    let loops: Vec<Vec<(&Curve2, bool, usize)>> = loops
        .iter()
        .map(|lp| {
            lp.iter()
                .map(|&(c, forward)| (c, forward, FLUX_PIECES))
                .collect()
        })
        .collect();
    face_flux_resolved(s, v0, &loops, field, &[])
}

/// [`face_flux`] resolved to the surface's and the pcurves' own pieces: `G`'s range in v is cut
/// at each of `v_breaks` (the surface's v knots, sorted) and each part takes its own Gauss panels,
/// and each use `(c, forward, pieces)` cuts its pcurve into `pieces` (at least one). With the breaks and enough pieces
/// to put several in every knot span a pcurve crosses, no feature of a spline face lies between
/// samples. Still a quadrature, with no bound.
pub fn face_flux_resolved(
    s: &SurfaceEval,
    v0: f64,
    loops: &[Vec<(&Curve2, bool, usize)>],
    field: &dyn Fn(Vec3) -> Vec3,
    v_breaks: &[f64],
) -> Option<f64> {
    let g = |u: f64, v: f64| -> Option<f64> {
        let (lo, hi, sign) = if v >= v0 { (v0, v, 1.0) } else { (v, v0, -1.0) };
        let span = hi - lo;
        let mut sum = 0.0;
        let mut a = lo;
        let inner = v_breaks.iter().copied().filter(|x| *x > lo && *x < hi);
        for z in inner.chain(core::iter::once(hi)) {
            // at least one panel in each part, and FLUX_PANELS over the whole range
            let n = if span > 0.0 {
                (FLUX_PANELS as f64 * (z - a) / span).ceil().max(1.0) as usize
            } else {
                1
            };
            let h = (z - a) / n as f64;
            for panel in 0..n {
                let start = a + h * panel as f64;
                for (x, w) in GAUSS4 {
                    let t = start + 0.5 * h * (x + 1.0);
                    let (p, su, sv) = s.derivs(u, t)?;
                    sum += 0.5 * h * w * field(p).dot(su.cross(sv));
                }
            }
            a = z;
        }
        let sum = sign * sum;
        sum.is_finite().then_some(sum)
    };
    let mut total = 0.0;
    for &(c, forward, pieces) in loops.iter().flatten() {
        let [t0, t1] = c.interval()?;
        let count = pieces.max(1);
        let at = |k: f64| {
            let f = k / count as f64;
            // Exactly the ends at f = 0 and 1, whatever the interval's rounding.
            c.eval(if forward {
                t0 * (1.0 - f) + t1 * f
            } else {
                t1 * (1.0 - f) + t0 * f
            })
        };
        for k in 0..count {
            let (a, m, z) = (at(k as f64)?, at(k as f64 + 0.5)?, at(k as f64 + 1.0)?);
            total -= g(m[0], m[1])? * (z[0] - a[0]);
        }
    }
    total.is_finite().then_some(total)
}

/// Which parameter-rectangle side of a face a surface match moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchSide {
    /// The `u = u0` side (runs along `v`).
    U0,
    /// The `u = u1` side (runs along `v`).
    U1,
    /// The `v = v0` side (runs along `u`).
    V0,
    /// The `v = v1` side (runs along `u`).
    V1,
}

/// Why [`SurfaceEval::match_side`] could not unambiguously pick a side to move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchSideError {
    /// The target polyline has no positive-length segments.
    DegenerateTarget,
    /// No non-degenerate side of the face runs along the target chain.
    NoAlignedSide,
    /// Two aligned sides sit equally close to the target chain.
    Ambiguous,
    /// The surface could not be evaluated along one of its boundaries.
    Eval,
}

impl SurfaceEval {
    /// Which parameter-rectangle side of this surface should move to meet `target_poly` in a
    /// surface match (#34799).
    ///
    /// Pairs each non-degenerate side with `target_poly` by arc-length fraction in both
    /// orientations (and across cyclic shifts when the target is closed), comparing positions,
    /// endpoint-to-corner proximity, exact surface tangents, end-to-end chord direction, and
    /// mean alignment and distance against the nearest target segment.
    ///
    /// A side counts as aligned when either its paired alignment (max of mean tangent alignment
    /// and chord alignment) or its mean `|cos|` against the nearest target segment reaches `0.5`,
    /// so a perpendicular side is never twisted onto the target while a side running along part
    /// of a longer open or closed target still qualifies. Aligned sides are ranked by
    /// `paired_distance / alignment`; if the top scores lie within `1%` of the best, the tied
    /// sides are compared by mean nearest-point distance and [`MatchSideError::Ambiguous`] is
    /// returned only when those distances are within `1%` too.
    pub fn match_side(
        &self,
        ranges: [(f64, f64); 2],
        target_poly: &[Vec3],
    ) -> Result<MatchSide, MatchSideError> {
        const SAMPLES: usize = 17;
        const CLOSED_SHIFTS: usize = 16;
        const MIN_ALIGNMENT: f64 = 0.5;
        const AMBIGUITY_REL: f64 = 1e-2;
        const DEGENERATE_LEN: f64 = 1e-9;

        let unit_dir = |v: Vec3| -> Option<Vec3> {
            let max_c = v.x.abs().max(v.y.abs()).max(v.z.abs());
            if !(max_c.is_finite() && max_c > 0.0) {
                return None;
            }
            let scaled = v * (1.0 / max_c);
            let n2 = scaled.dot(scaled);
            if !(n2.is_finite() && n2 > 0.0) {
                return None;
            }
            let u = scaled * (1.0 / det::sqrt(n2));
            (u.x.is_finite() && u.y.is_finite() && u.z.is_finite()).then_some(u)
        };

        let mut segs: Vec<(Vec3, Vec3, f64, f64)> = Vec::new();
        let mut total_len = 0.0_f64;
        for (&a, &b) in target_poly.iter().zip(target_poly.iter().skip(1)) {
            let ab = b - a;
            let len_sq = ab.dot(ab);
            if !(len_sq.is_finite() && len_sq > DEGENERATE_LEN * DEGENERATE_LEN) {
                continue;
            }
            let len = det::sqrt(len_sq);
            let unit = ab * (1.0 / len);
            let start = total_len;
            total_len += len;
            segs.push((a, unit, start, total_len));
        }
        if segs.is_empty() || !(total_len.is_finite() && total_len > DEGENERATE_LEN) {
            return Err(MatchSideError::DegenerateTarget);
        }

        let Some(&(t_start, _, _, _)) = segs.first() else {
            return Err(MatchSideError::DegenerateTarget);
        };
        let Some(&(last_a, last_u, last_s0, last_s1)) = segs.last() else {
            return Err(MatchSideError::DegenerateTarget);
        };
        let t_end = last_a + last_u * (last_s1 - last_s0);
        let t_chord = t_end - t_start;
        let t_chord_len = det::sqrt(t_chord.dot(t_chord));
        let target_closed = t_chord_len <= 1e-6 * total_len;
        let t_chord_unit = if target_closed {
            None
        } else {
            unit_dir(t_chord)
        };

        let sample_target = |frac: f64| -> (Vec3, Vec3) {
            let s = frac.clamp(0.0, 1.0) * total_len;
            let idx = segs
                .partition_point(|&(_, _, _, end)| end < s)
                .min(segs.len().saturating_sub(1));
            let Some(&(a, unit, start, end)) = segs.get(idx).or_else(|| segs.last()) else {
                return (t_start, Vec3::ZERO);
            };
            let local = (s - start).max(0.0).min((end - start).max(0.0));
            (a + unit * local, unit)
        };

        let [(u0, u1), (v0, v1)] = ranges;
        let sides = [
            (MatchSide::U0, true, u0, (v0, v1)),
            (MatchSide::U1, true, u1, (v0, v1)),
            (MatchSide::V0, false, v0, (u0, u1)),
            (MatchSide::V1, false, v1, (u0, u1)),
        ];

        let mut candidates: Vec<(f64, f64, MatchSide)> = Vec::new();

        for (side, is_u, fixed, (a0, a1)) in sides {
            let mut side_samples: Vec<(Vec3, Option<Vec3>, f64)> = Vec::new();
            let mut align_samples = 0_usize;
            let mut side_len = 0.0_f64;
            let mut prev_pt: Option<Vec3> = None;
            let dir_sign = if a1 >= a0 { 1.0 } else { -1.0 };

            for k in 0..SAMPLES {
                let frac = (k as f64) / ((SAMPLES - 1) as f64);
                let along = a0 + (a1 - a0) * frac;
                let (u, v) = if is_u { (fixed, along) } else { (along, fixed) };
                let Some((p, du, dv)) = self.derivs(u, v) else {
                    return Err(MatchSideError::Eval);
                };
                if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
                    return Err(MatchSideError::Eval);
                }
                if let Some(prev) = prev_pt {
                    let dp = p - prev;
                    let d2 = dp.dot(dp);
                    if d2.is_finite() && d2 > 0.0 {
                        side_len += det::sqrt(d2);
                    }
                }
                prev_pt = Some(p);
                let tang = (if is_u { dv } else { du }) * dir_sign;
                let unit_tan = unit_dir(tang);
                if unit_tan.is_some() {
                    align_samples += 1;
                }
                side_samples.push((p, unit_tan, side_len));
            }

            if !(side_len.is_finite() && side_len > DEGENERATE_LEN) || align_samples == 0 {
                continue;
            }
            let (Some(&(side_start, _, _)), Some(&(side_end, _, _))) =
                (side_samples.first(), side_samples.last())
            else {
                continue;
            };
            let s_chord = side_end - side_start;
            let s_chord_len = det::sqrt(s_chord.dot(s_chord));
            let s_chord_unit = if s_chord_len > 1e-6 * side_len {
                unit_dir(s_chord)
            } else {
                None
            };

            let mut sum_nearest_dist = 0.0_f64;
            let mut sum_nearest_align = 0.0_f64;
            for &(pt, tan_opt, _) in &side_samples {
                let mut best_d2 = f64::INFINITY;
                let mut best_unit = Vec3::ZERO;
                for &(a, unit, start, end) in &segs {
                    let seg_len = (end - start).max(0.0);
                    let proj = (pt - a).dot(unit);
                    let clamped = proj.max(0.0).min(seg_len);
                    let closest = a + unit * clamped;
                    let diff = pt - closest;
                    let d2 = diff.dot(diff);
                    if !d2.is_finite() {
                        return Err(MatchSideError::Eval);
                    }
                    if d2 < best_d2 {
                        best_d2 = d2;
                        best_unit = unit;
                    }
                }
                if !best_d2.is_finite() {
                    return Err(MatchSideError::Eval);
                }
                sum_nearest_dist += det::sqrt(best_d2);
                if let Some(st) = tan_opt {
                    let cos_abs = st.dot(best_unit).abs();
                    if cos_abs.is_finite() {
                        sum_nearest_align += cos_abs;
                    }
                }
            }
            let mean_nearest_dist = sum_nearest_dist / (side_samples.len() as f64);
            let mean_nearest_align = sum_nearest_align / (align_samples as f64);
            if !(mean_nearest_dist.is_finite() && mean_nearest_align.is_finite()) {
                return Err(MatchSideError::Eval);
            }

            let shifts = if target_closed { CLOSED_SHIFTS } else { 1 };
            let mut best_side_score = f64::INFINITY;

            for reversed in [false, true] {
                for sh in 0..shifts {
                    let shift = (sh as f64) / (shifts as f64);
                    let mut sum_dist = 0.0_f64;
                    let mut sum_tan = 0.0_f64;
                    for &(pt, tan_opt, cum) in &side_samples {
                        let f = cum / side_len;
                        let mut tf = if reversed { 1.0 - f } else { f };
                        if target_closed {
                            tf = (tf + shift).rem_euclid(1.0);
                        }
                        let (tq, tu) = sample_target(tf);
                        let diff = pt - tq;
                        let d2 = diff.dot(diff);
                        if !d2.is_finite() {
                            return Err(MatchSideError::Eval);
                        }
                        sum_dist += det::sqrt(d2);
                        if let Some(st) = tan_opt {
                            let tu_dir = if reversed { tu * -1.0 } else { tu };
                            let dot = st.dot(tu_dir);
                            if dot.is_finite() {
                                sum_tan += dot;
                            }
                        }
                    }

                    let mean_dist = sum_dist / (side_samples.len() as f64);
                    let mean_tan_align = sum_tan / (align_samples as f64);
                    let (signed_align, paired_dist) = if target_closed {
                        (mean_tan_align, mean_dist)
                    } else {
                        let chord_align = match (s_chord_unit, t_chord_unit) {
                            (Some(sc), Some(tc)) => sc.dot(if reversed { tc * -1.0 } else { tc }),
                            _ => 0.0,
                        };
                        let (e0, e1) = if reversed {
                            (t_end, t_start)
                        } else {
                            (t_start, t_end)
                        };
                        let d0 = side_start - e0;
                        let d1 = side_end - e1;
                        let end_dist = 0.5 * (det::sqrt(d0.dot(d0)) + det::sqrt(d1.dot(d1)));
                        (
                            mean_tan_align.max(chord_align),
                            0.5 * mean_dist + 0.5 * end_dist,
                        )
                    };

                    let align = signed_align.max(mean_nearest_align);
                    if !(align.is_finite() && align >= MIN_ALIGNMENT) {
                        continue;
                    }
                    let score = paired_dist / align;
                    if score.is_finite() && score < best_side_score {
                        best_side_score = score;
                    }
                }
            }

            if best_side_score.is_finite() {
                candidates.push((best_side_score, mean_nearest_dist, side));
            }
        }

        if candidates.is_empty() {
            return Err(MatchSideError::NoAlignedSide);
        }
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
        let Some(&(best_score, _, best_side)) = candidates.first() else {
            return Err(MatchSideError::NoAlignedSide);
        };
        let mut tied: Vec<(f64, MatchSide)> = candidates
            .iter()
            .copied()
            .filter(|&(score, _, _)| {
                let scale = score.max(DEGENERATE_LEN);
                score - best_score <= AMBIGUITY_REL * scale
            })
            .map(|(_, nearest_dist, side)| (nearest_dist, side))
            .collect();
        if tied.len() <= 1 {
            return Ok(best_side);
        }
        tied.sort_by(|a, b| a.0.total_cmp(&b.0));
        let Some(&(best_nd, best_nd_side)) = tied.first() else {
            return Ok(best_side);
        };
        if let Some(&(second_nd, _)) = tied.get(1) {
            let scale = second_nd.max(DEGENERATE_LEN);
            if second_nd - best_nd <= AMBIGUITY_REL * scale {
                return Err(MatchSideError::Ambiguous);
            }
        }
        Ok(best_nd_side)
    }
}

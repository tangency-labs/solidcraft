//! A developable surface's chart: the closed-form map that lays a plane, a right circular
//! cylinder or a right circular cone flat at a depth along its normal, keeping every length
//! (an isometry of its neutral surface).
//!
//! The three closed forms, from the source's (u, v) to the flat's (x, y):
//! - a plane is laid by its linear map `(u, v) -> u a + v b`, with `a` the length of its first
//!   axis along the flat's x and `b` the second axis in the flat's frame;
//! - a right circular cylinder of radius R is laid at depth d as `(R + d) u`, `v`: the flat is
//!   the neutral cylinder of radius `R + d` unrolled, so the angle u becomes a length;
//! - a right circular cone of half angle α is laid as a sector about the flat's origin: its
//!   neutral cone's slant distance from the apex, `rho = (r(v) + d cos α) / |sin α|`, is the
//!   radius, and the angle `-u sin α` the sector's angle (`r(v) = r0 + v tan α`).
//!
//! The flat's orientation is the source's: `det J > 0`, so the source's natural normal
//! `S_u × S_v` lies along the flat's `+z`. Every chart is an isometry of the neutral surface at
//! depth `d` along its natural normal, so the first fundamental form is kept (Theorema
//! Egregium: a developable surface's offset is developable with the same rulings).
//!
//! Exact images: on a plane and a cylinder a straight parameter segment maps to a line and a
//! `Curve2` by its (weighted) control points, since the chart is linear. On a cone a segment of
//! one u (a ruling) maps to a line through the flat's origin, a segment of one v (a parallel) to
//! a circular arc about it; any other segment on a cone has no exact image here
//! ([`DevelopFailure::NoExactImage`]).
//!
//! Refused: a sphere, a ball patch and a torus (their Gaussian curvature is not zero), any other
//! surface kind (the certified class's), and every input the closed forms cannot take: a
//! non-finite number, a radius or a neutral radius not above 0, a half angle outside `(0, π/2)`,
//! a plane whose axes span no area, a frame that is not orthonormal, a point behind the source
//! cone's apex (`BehindApex`), and a point past the neutral surface's apex or axis (`PastApex`).
//!
//! Upstream: none (not in SMLib). The closed forms are the classical developments of the
//! references below.
//!
//! References: M. P. do Carmo, *Differential Geometry of Curves and Surfaces* (1976), §4-2
//! (isometries and developable surfaces), §3-3 (the Gaussian curvature of a sphere and a
//! torus).
//!
//! | Rust                       | Upstream |
//! |----------------------------|----------|
//! | [`Chart::of`]              | (none)   |
//! | [`Chart::point`]           | (none)   |
//! | [`Chart::jacobian`]        | (none)   |
//! | [`Chart::param`]           | (none)   |
//! | [`Chart::normal`]          | (none)   |
//! | [`Chart::lift`]            | (none)   |
//! | [`Chart::segment`]         | (none)   |
//! | [`Chart::curve2`]          | (none)   |
//! | [`Chart::curve_points_bound`] | (none) |
//!
//! Deviations: no upstream counterpart. No recursion.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing comparisons, kept as written

use crate::develop::DevelopFailure;
use crate::eval::{Curve2, Frame, Surface};
use crate::math::{det, Point2, Point3, Vec2, Vec3, HALF_PI, TWO_PI};
use crate::nurbs::math::gamma;
use crate::prism::profile::{frame_is_orthonormal, Seg2};
use crate::{Result, SolidError};

const OP: &str = "develop::chart";

/// A developable surface's chart at a depth along its natural normal: the flat map of its
/// neutral surface (the surface offset by the depth), built in closed form. See the module
/// header for the three forms and the exact images.
#[derive(Clone, Debug, PartialEq)]
pub struct Chart {
    surface: Surface,
    depth: f64,
    form: Form,
}

/// The closed form of one kind of chart, with the source's placement it needs.
#[derive(Clone, Debug, PartialEq)]
enum Form {
    /// `chart(u, v) = u a + v b`; `origin`, `u_axis`, `v_axis` the plane's S, `normal` its unit
    /// normal.
    Plane {
        origin: Point3,
        u_axis: Vec3,
        v_axis: Vec3,
        normal: Vec3,
        a: Vec2,
        b: Vec2,
    },
    /// The cylinder's frame `o, x, y, z = x × y`, its radius R and the neutral radius `R + depth`.
    Cylinder {
        o: Point3,
        x: Vec3,
        y: Vec3,
        z: Vec3,
        radius: f64,
        neutral: f64,
    },
    /// The cone's frame `o, x, y, z = x × y`, its radius `r0` at v = 0, and the sine, cosine and
    /// tangent of its signed half angle α.
    Cone {
        o: Point3,
        x: Vec3,
        y: Vec3,
        z: Vec3,
        r0: f64,
        sin: f64,
        cos: f64,
        tan: f64,
    },
}

fn fail(failure: DevelopFailure) -> SolidError {
    SolidError::develop(OP, failure)
}

fn not_developable(curvature: f64) -> SolidError {
    fail(DevelopFailure::NotDevelopable { curvature })
}

/// The point of three finite coordinates, or `NotFinite`.
fn finite3(p: [f64; 3]) -> Result<Point3> {
    if p.iter().all(|c| c.is_finite()) {
        Ok(Vec3::from_array(p))
    } else {
        Err(fail(DevelopFailure::NotFinite))
    }
}

/// A parameter pair (or a planar point) of two finite coordinates, or `NotFinite`.
fn finite2(p: [f64; 2]) -> Result<[f64; 2]> {
    let [x, y] = p;
    if x.is_finite() && y.is_finite() {
        Ok(p)
    } else {
        Err(fail(DevelopFailure::NotFinite))
    }
}

/// The origin and the orthonormal frame's `x`, `y`, `z = x × y`, or `FrameNotOrthonormal`.
fn frame_axes(frame: &Frame) -> Result<(Point3, Vec3, Vec3, Vec3)> {
    if !frame_is_orthonormal(frame) {
        return Err(fail(DevelopFailure::FrameNotOrthonormal));
    }
    let o = Vec3::from_array(frame.origin);
    let x = Vec3::from_array(frame.x_axis);
    let y = Vec3::from_array(frame.y_axis);
    Ok((o, x, y, x.cross(y)))
}

/// The chart of a plane whose first axis is `u_axis` and second `v_axis` from `origin`.
fn plane_form(origin: Point3, u_axis: Vec3, v_axis: Vec3) -> Result<Form> {
    let lu = u_axis.length();
    let w = u_axis.cross(v_axis);
    let area = w.length();
    if !(lu > 0.0 && area > 0.0) {
        return Err(fail(DevelopFailure::DegenerateAxes));
    }
    let normal = w / area;
    let e1 = u_axis / lu;
    let e2 = normal.cross(e1);
    Ok(Form::Plane {
        origin,
        u_axis,
        v_axis,
        normal,
        a: Vec2::new(lu, 0.0),
        b: Vec2::new(v_axis.dot(e1), v_axis.dot(e2)),
    })
}

/// A cone's radius at `v`, `r0 + v tan α`, refused behind its apex (`r < 0`: `BehindApex`).
fn cone_radius(r0: f64, tan: f64, v: f64) -> Result<f64> {
    let r = r0 + v * tan;
    if !(r >= 0.0) {
        return Err(fail(DevelopFailure::BehindApex { radius: r }));
    }
    Ok(r)
}

/// The flat distance from the apex `rho`, and the sine and cosine of the flat angle `-u sin α`,
/// of the neutral cone at (u, v): `rho = (r(v) + depth cos α) / |sin α|`. Refused when the
/// neutral radius is below 0 (the neutral surface reaches past its apex). A neutral radius of
/// exactly 0 is the apex, the origin of the flat.
fn cone_polar(
    r0: f64,
    sin: f64,
    cos: f64,
    tan: f64,
    depth: f64,
    u: f64,
    v: f64,
) -> Result<(f64, f64, f64)> {
    let r = cone_radius(r0, tan, v)?;
    let rd = r + depth * cos;
    if !(rd >= 0.0) {
        return Err(fail(DevelopFailure::PastApex { radius: rd }));
    }
    let (s, c) = det::sin_cos(-u * sin);
    Ok((rd / sin.abs(), s, c))
}

impl Chart {
    /// The chart of `surface` at `depth` along its natural normal. Refuses a surface that does
    /// not lie flat (a sphere, a ball patch, a torus), one outside the exact class, and every
    /// input the closed form cannot take (see the module header).
    ///
    /// # Errors
    ///
    /// [`DevelopFailure`] through [`SolidError::develop_failure`]: `NotFinite` for a depth or a
    /// number not finite; `NotDevelopable` for a sphere, a ball patch or a torus; `NotExactClass`
    /// for any other kind; `DegenerateAxes` for a plane with no area; `FrameNotOrthonormal`;
    /// `Radius` and `NeutralRadius` for a cylinder; `HalfAngle` for a cone.
    pub fn of(surface: &Surface, depth: f64) -> Result<Chart> {
        if !depth.is_finite() {
            return Err(fail(DevelopFailure::NotFinite));
        }
        let form = match surface {
            Surface::Plane {
                origin,
                u_axis,
                v_axis,
            } => plane_form(finite3(*origin)?, finite3(*u_axis)?, finite3(*v_axis)?)?,
            Surface::PlaneThrough {
                origin,
                u_point,
                v_point,
            } => {
                let o = finite3(*origin)?;
                let p = finite3(*u_point)?;
                let q = finite3(*v_point)?;
                plane_form(o, p - o, q - o)?
            }
            Surface::Cylinder { frame, radius } => {
                let (o, x, y, z) = frame_axes(frame)?;
                if !radius.is_finite() {
                    return Err(fail(DevelopFailure::NotFinite));
                }
                let radius = *radius;
                if !(radius > 0.0) {
                    return Err(fail(DevelopFailure::Radius { radius }));
                }
                let neutral = radius + depth;
                if !(neutral > 0.0) {
                    return Err(fail(DevelopFailure::NeutralRadius { radius: neutral }));
                }
                Form::Cylinder {
                    o,
                    x,
                    y,
                    z,
                    radius,
                    neutral,
                }
            }
            Surface::Cone {
                frame,
                radius_at_origin,
                half_angle,
            } => {
                let (o, x, y, z) = frame_axes(frame)?;
                if !(radius_at_origin.is_finite() && half_angle.is_finite()) {
                    return Err(fail(DevelopFailure::NotFinite));
                }
                let alpha = *half_angle;
                if !(alpha.abs() > 0.0 && alpha.abs() < HALF_PI) {
                    return Err(fail(DevelopFailure::HalfAngle { half_angle: alpha }));
                }
                let (sin, cos) = det::sin_cos(alpha);
                Form::Cone {
                    o,
                    x,
                    y,
                    z,
                    r0: *radius_at_origin,
                    sin,
                    cos,
                    tan: det::tan(alpha),
                }
            }
            // Gauss's curvature of a sphere of radius R is 1/R² (do Carmo §3-3); a torus's is
            // cos w / (r (R + r cos w)), at its outer equator (w = 0): 1/(r (R + r)).
            Surface::Sphere { radius, .. } | Surface::BallPatch { radius, .. } => {
                return Err(not_developable(1.0 / (*radius * *radius)));
            }
            Surface::Torus {
                major_radius,
                minor_radius,
                ..
            } => {
                return Err(not_developable(
                    1.0 / (*minor_radius * (*major_radius + *minor_radius)),
                ));
            }
            // No closed-form chart: the certified class's.
            Surface::Spline { .. }
            | Surface::RationalSpline { .. }
            | Surface::PlacedRevolution { .. } => {
                return Err(fail(DevelopFailure::NotExactClass));
            }
        };
        Ok(Chart {
            surface: surface.clone(),
            depth,
            form,
        })
    }

    /// The source surface this chart lays flat.
    #[must_use]
    pub fn surface(&self) -> &Surface {
        &self.surface
    }

    /// The depth along the natural normal at which the chart lays the surface flat.
    #[must_use]
    pub fn depth(&self) -> f64 {
        self.depth
    }

    /// The cone this chart lays flat, as (its radius at v = 0, its signed half angle); `None` for
    /// a plane or a cylinder, whose charts are linear.
    #[must_use]
    pub fn cone(&self) -> Option<(f64, f64)> {
        match self.surface {
            Surface::Cone {
                radius_at_origin,
                half_angle,
                ..
            } => Some((radius_at_origin, half_angle)),
            _ => None,
        }
    }

    /// The flat point of the source's (u, v), `chart(u, v)`.
    ///
    /// # Errors
    ///
    /// `NotFinite` for a non-finite (u, v); `BehindApex` for a cone point behind the source's apex
    /// (its radius is below 0); `PastApex` for one whose neutral radius is below 0. A neutral
    /// radius of exactly 0 is the apex, the origin; a computed radius a rounding away from 0 falls
    /// on whichever side it lands, with no slack.
    pub fn point(&self, uv: [f64; 2]) -> Result<Point2> {
        let [u, v] = finite2(uv)?;
        match &self.form {
            Form::Plane { a, b, .. } => Ok(*a * u + *b * v),
            Form::Cylinder { neutral, .. } => Ok(Vec2::new(*neutral * u, v)),
            Form::Cone {
                r0, sin, cos, tan, ..
            } => {
                let (rho, s, c) = cone_polar(*r0, *sin, *cos, *tan, self.depth, u, v)?;
                Ok(Vec2::new(rho * c, rho * s))
            }
        }
    }

    /// The partial derivatives of the chart at (u, v): `[∂chart/∂u, ∂chart/∂v]`. At a cone's
    /// apex (neutral radius exactly 0) the u derivative is zero: every angle meets there.
    ///
    /// # Errors
    ///
    /// The same refusals as [`Chart::point`].
    pub fn jacobian(&self, uv: [f64; 2]) -> Result<[Vec2; 2]> {
        let [u, v] = finite2(uv)?;
        match &self.form {
            Form::Plane { a, b, .. } => Ok([*a, *b]),
            Form::Cylinder { neutral, .. } => Ok([Vec2::new(*neutral, 0.0), Vec2::new(0.0, 1.0)]),
            Form::Cone {
                r0, sin, cos, tan, ..
            } => {
                let (rho, s, c) = cone_polar(*r0, *sin, *cos, *tan, self.depth, u, v)?;
                let du = Vec2::new(-s, c) * (-*sin * rho);
                let dv = Vec2::new(c, s) * (*tan / sin.abs());
                Ok([du, dv])
            }
        }
    }

    /// The source's (u, v) of the flat point `p`: the inverse of [`Chart::point`]. On a cone the
    /// angle is taken in the turn nearest `near_u` (the flat angle repeats every full turn of
    /// the source's angle); a plane and a cylinder ignore it.
    ///
    /// # Errors
    ///
    /// `NotFinite` for a non-finite `p` or `near_u`; `AtApex` for the cone's apex, which has no
    /// angle; `BehindApex` for a point whose source cone radius is below 0.
    pub fn param(&self, p: Point2, near_u: f64) -> Result<[f64; 2]> {
        if !(p.x.is_finite() && p.y.is_finite() && near_u.is_finite()) {
            return Err(fail(DevelopFailure::NotFinite));
        }
        match &self.form {
            Form::Plane { a, b, .. } => {
                let v = p.y / b.y;
                let u = (p.x - v * b.x) / a.x;
                Ok([u, v])
            }
            Form::Cylinder { neutral, .. } => Ok([p.x / *neutral, p.y]),
            Form::Cone {
                r0, sin, cos, tan, ..
            } => {
                let rho = det::hypot(p.x, p.y);
                if !(rho > 0.0) {
                    return Err(fail(DevelopFailure::AtApex));
                }
                let phi0 = det::atan2(p.y, p.x);
                let phi_ref = -near_u * *sin;
                let turns = ((phi_ref - phi0) / TWO_PI).round();
                let phi = phi0 + turns * TWO_PI;
                let u = -phi / *sin;
                let r = rho * sin.abs() - self.depth * *cos;
                if !(r >= 0.0) {
                    return Err(fail(DevelopFailure::BehindApex { radius: r }));
                }
                let v = (r - *r0) / *tan;
                Ok([u, v])
            }
        }
    }

    /// The unit natural normal of the source at (u, v), `S_u × S_v / |S_u × S_v|`.
    ///
    /// # Errors
    ///
    /// `NotFinite` for a non-finite (u, v).
    pub fn normal(&self, uv: [f64; 2]) -> Result<Vec3> {
        let [u, _] = finite2(uv)?;
        let (s, c) = det::sin_cos(u);
        match &self.form {
            Form::Plane { normal, .. } => Ok(*normal),
            Form::Cylinder { x, y, .. } => Ok(*x * c + *y * s),
            Form::Cone {
                x, y, z, sin, cos, ..
            } => Ok((*x * c + *y * s) * *cos - *z * *sin),
        }
    }

    /// The point of space at the source's (u, v), `depth` along its natural normal from the
    /// source (not from the neutral surface).
    ///
    /// # Errors
    ///
    /// `NotFinite` for a non-finite (u, v) or depth; `BehindApex` for a cone point whose radius
    /// is below 0; `PastApex` for one whose neutral radius is not above 0.
    pub fn lift(&self, uv: [f64; 2], depth: f64) -> Result<Point3> {
        let [u, v] = finite2(uv)?;
        if !depth.is_finite() {
            return Err(fail(DevelopFailure::NotFinite));
        }
        let (s, c) = det::sin_cos(u);
        match &self.form {
            Form::Plane {
                origin,
                u_axis,
                v_axis,
                normal,
                ..
            } => Ok(*origin + *u_axis * u + *v_axis * v + *normal * depth),
            Form::Cylinder {
                o, x, y, z, radius, ..
            } => Ok(*o + *z * v + (*x * c + *y * s) * (*radius + depth)),
            Form::Cone {
                o,
                x,
                y,
                z,
                r0,
                sin,
                cos,
                tan,
            } => {
                let r = cone_radius(*r0, *tan, v)?;
                // The lifted point's distance from the axis; below 0 it is past the apex.
                let radial = r + depth * *cos;
                if !(radial >= 0.0) {
                    return Err(fail(DevelopFailure::PastApex { radius: radial }));
                }
                let normal = (*x * c + *y * s) * *cos - *z * *sin;
                Ok(*o + *z * v + (*x * c + *y * s) * r + normal * depth)
            }
        }
    }

    /// The flat image of the straight parameter segment from `a` to `b`, exact where the chart
    /// keeps it (see the module header): a line on a plane and a cylinder, a line on a cone's
    /// ruling (one u), an arc about the flat's origin on a cone's parallel (one v). Beside it, the
    /// proved bound of each end's distance from the exact image, `[start, end]`.
    ///
    /// # Errors
    ///
    /// `NoExactImage` for a segment on a cone that is neither a ruling nor a parallel; `NotFinite`
    /// and the refusals of [`Chart::point`] for the end points.
    pub fn segment(&self, a: [f64; 2], b: [f64; 2]) -> Result<(Seg2, [f64; 2])> {
        match &self.form {
            Form::Plane { .. } | Form::Cylinder { .. } => {
                let line = self.line_between(a, b)?;
                Ok((line, [self.point_bound(a)?, self.point_bound(b)?]))
            }
            Form::Cone { sin, .. } => {
                let [au, av] = finite2(a)?;
                let [bu, bv] = finite2(b)?;
                if au == bu {
                    let line = self.line_between(a, b)?;
                    return Ok((line, [self.point_bound(a)?, self.point_bound(b)?]));
                }
                if av == bv {
                    // Every point of one v lies at one radius, so the end's checks hold at both.
                    let rho = self.point(a)?.length();
                    self.point(b)?;
                    let start = -au * *sin;
                    let sweep = -(bu - au) * *sin;
                    // The end's radius is the length of point(a): `gamma(3)` for its rounding and
                    // `gamma(2)` for the libm unit vector; the sum is the start's radius and angle
                    // error (point(a) holds the same angle, so its own bound is kept).
                    let unit = (gamma(3) + gamma(2)) * rho;
                    let start_bound = self.point_bound(a)? + unit;
                    // The end angle is `start + sweep`, whose error is at most `gamma(3)` of the
                    // magnitudes of its two summands.
                    let end_bound = start_bound + gamma(3) * rho * (start.abs() + sweep.abs());
                    let arc = Seg2::Arc {
                        center: Vec2::ZERO,
                        radius: rho,
                        start,
                        sweep,
                    };
                    return Ok((arc, [start_bound, end_bound]));
                }
                Err(fail(DevelopFailure::NoExactImage))
            }
        }
    }

    /// The line from `point(a)` to `point(b)`.
    fn line_between(&self, a: [f64; 2], b: [f64; 2]) -> Result<Seg2> {
        Ok(Seg2::Line {
            a: self.point(a)?,
            b: self.point(b)?,
        })
    }

    /// The bound on the rounding of [`Chart::point`] at `uv`: the distance from the point the
    /// computation stands for, derived from the operations of its closed form.
    ///
    /// # Errors
    ///
    /// The refusals of [`Chart::point`].
    pub fn point_bound(&self, uv: [f64; 2]) -> Result<f64> {
        self.point(uv)?;
        match &self.form {
            Form::Cone {
                r0, sin, tan, cos, ..
            } => {
                let [u, v] = finite2(uv)?;
                // r = r0 + v tan, rd = r + depth cos, rho = rd / |sin|, then rho cos, rho sin:
                // six roundings of the magnitude `radial`, and the angle `-u sin` with the libm
                // unit vector (`gamma(2)`) and its product (`gamma(1)`) on rho.
                let radial = r0.abs() + (v * tan).abs() + (self.depth * cos).abs();
                let rho_max = radial / sin.abs();
                Ok(rho_max * (gamma(6) + gamma(2) + gamma(1) * (u * sin).abs()))
            }
            Form::Plane { .. } | Form::Cylinder { .. } => {
                Ok(linear_bound(self.linear_map()?, finite2(uv)?))
            }
        }
    }

    /// The proved bound of each end of [`Chart::curve2`] for `c`, `[start, end]`: the linear map's
    /// rounding at the end's control point, and for a rational curve the division by its weight.
    ///
    /// # Errors
    ///
    /// `NoExactImage` on a cone, or for a curve with no end or a weight at an end that is zero;
    /// `NotFinite` for a non-finite control point.
    pub fn curve_end_bounds(&self, c: &Curve2) -> Result<[f64; 2]> {
        let m = self.linear_map()?;
        let no_image = || fail(DevelopFailure::NoExactImage);
        match c {
            Curve2::Spline { points, .. } => match (points.first(), points.last()) {
                (Some(&p), Some(&q)) => {
                    Ok([linear_bound(m, finite2(p)?), linear_bound(m, finite2(q)?)])
                }
                _ => Err(no_image()),
            },
            Curve2::RationalSpline { homogeneous, .. } => {
                match (homogeneous.first(), homogeneous.last()) {
                    (Some(&p), Some(&q)) => Ok([rational_bound(m, p)?, rational_bound(m, q)?]),
                    _ => Err(no_image()),
                }
            }
        }
    }

    /// The largest proved rounding bound over every control point of [`Chart::curve2`] for `c`:
    /// the linear map's rounding at the point, and for a rational curve the division by its weight.
    ///
    /// # Errors
    ///
    /// `NoExactImage` on a cone, for a curve with no control point or a zero weight;
    /// `NotFinite` for a non-finite control point.
    pub fn curve_points_bound(&self, c: &Curve2) -> Result<f64> {
        let m = self.linear_map()?;
        let bounds = match c {
            Curve2::Spline { points, .. } => points
                .iter()
                .map(|p| Ok(linear_bound(m, finite2(*p)?)))
                .collect::<Result<Vec<_>>>()?,
            Curve2::RationalSpline { homogeneous, .. } => homogeneous
                .iter()
                .map(|h| rational_bound(m, *h))
                .collect::<Result<Vec<_>>>()?,
        };
        if bounds.is_empty() {
            return Err(fail(DevelopFailure::NoExactImage));
        }
        Ok(bounds.into_iter().fold(0.0, f64::max))
    }

    /// The image of a pcurve on the source, exact on a plane and a cylinder: the chart is linear
    /// there, so a B-spline maps by its control points and a rational one by its weighted
    /// control points (knots kept).
    ///
    /// # Errors
    ///
    /// `NoExactImage` on a cone (its chart is not linear); `NotFinite` for a control point not
    /// finite.
    pub fn curve2(&self, c: &Curve2) -> Result<Curve2> {
        let m = self.linear_map()?;
        match c {
            Curve2::Spline { knots, points } => {
                let points = points
                    .iter()
                    .map(|p| finite2(*p).map(|p| apply(m, p)))
                    .collect::<Result<Vec<_>>>()?;
                Ok(Curve2::Spline {
                    knots: knots.clone(),
                    points,
                })
            }
            Curve2::RationalSpline { knots, homogeneous } => {
                let homogeneous = homogeneous
                    .iter()
                    .map(|h| -> Result<[f64; 3]> {
                        let [x, y, w] = *h;
                        let [mx, my] = apply(m, finite2([x, y])?);
                        if !w.is_finite() {
                            return Err(fail(DevelopFailure::NotFinite));
                        }
                        Ok([mx, my, w])
                    })
                    .collect::<Result<Vec<_>>>()?;
                Ok(Curve2::RationalSpline {
                    knots: knots.clone(),
                    homogeneous,
                })
            }
        }
    }

    /// The chart as a linear map `(u, v) -> (x, y)` as a row-major 2 × 2 matrix, where the
    /// chart is linear (a plane and a cylinder); a cone's is not.
    fn linear_map(&self) -> Result<[[f64; 2]; 2]> {
        match &self.form {
            Form::Plane { a, b, .. } => Ok([[a.x, b.x], [a.y, b.y]]),
            Form::Cylinder { neutral, .. } => Ok([[*neutral, 0.0], [0.0, 1.0]]),
            Form::Cone { .. } => Err(fail(DevelopFailure::NoExactImage)),
        }
    }
}

/// The planar map `m` applied to the point `p`.
fn apply(m: [[f64; 2]; 2], p: [f64; 2]) -> [f64; 2] {
    let [[m00, m01], [m10, m11]] = m;
    let [x, y] = p;
    [m00 * x + m01 * y, m10 * x + m11 * y]
}

/// The bound on the rounding of `apply(m, p)`: each component is a dot product of two terms,
/// `gamma(2)` of the magnitudes, and the sum of the two components' bounds bounds the norm.
fn linear_bound(m: [[f64; 2]; 2], p: [f64; 2]) -> f64 {
    let [[m00, m01], [m10, m11]] = m;
    let [x, y] = p;
    let ex = gamma(2) * (m00.abs() * x.abs() + m01.abs() * y.abs());
    let ey = gamma(2) * (m10.abs() * x.abs() + m11.abs() * y.abs());
    ex + ey
}

/// The bound on the flat end `apply(m, (x, y)) / w` of a rational control point `[x, y, w]`: the
/// linear rounding over `|w|`, and the division's `gamma(1)` of the end's magnitude.
///
/// # Errors
///
/// `NotFinite` for a non-finite coordinate; `NoExactImage` for a zero weight.
fn rational_bound(m: [[f64; 2]; 2], [x, y, w]: [f64; 3]) -> Result<f64> {
    let p = finite2([x, y])?;
    if w == 0.0 || !w.is_finite() {
        return Err(fail(DevelopFailure::NoExactImage));
    }
    let [ex, ey] = apply(m, p);
    let end = gamma(1) * (ex.abs() + ey.abs()) / w.abs();
    Ok(linear_bound(m, p) / w.abs() + end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::SurfaceEval;

    fn std_frame() -> Frame {
        Frame {
            origin: [0.0, 0.0, 0.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        }
    }

    fn tilt() -> Frame {
        Frame {
            origin: [1.0, 2.0, 3.0],
            x_axis: [0.6, 0.8, 0.0],
            y_axis: [0.0, 0.0, 1.0],
        }
    }

    fn cyl_on(frame: Frame, radius: f64) -> Surface {
        Surface::Cylinder { frame, radius }
    }

    fn cone_on(frame: Frame, radius_at_origin: f64, half_angle: f64) -> Surface {
        Surface::Cone {
            frame,
            radius_at_origin,
            half_angle,
        }
    }

    fn plane() -> Surface {
        Surface::Plane {
            origin: [1.0, 2.0, 3.0],
            u_axis: [2.0, 1.0, 0.5],
            v_axis: [1.0, -1.0, 3.0],
        }
    }

    fn plane_through() -> Surface {
        Surface::PlaneThrough {
            origin: [1.0, 2.0, 3.0],
            u_point: [3.0, 3.0, 3.5],
            v_point: [2.0, 1.0, 6.0],
        }
    }

    /// The surfaces of tests 4 to 7: a plane, its three-point form, a cylinder, and cones of
    /// both signs of half angle.
    fn lying_surfaces() -> Vec<Surface> {
        vec![
            plane(),
            plane_through(),
            cyl_on(tilt(), 4.0),
            cone_on(tilt(), 2.0, 0.4),
            cone_on(tilt(), 2.0, -0.4),
        ]
    }

    const UVS: [[f64; 2]; 3] = [[0.3, 0.2], [1.9, 1.1], [-2.5, 0.7]];

    fn close(got: f64, want: f64) -> bool {
        (got - want).abs() <= 1e-12 * want.abs().max(1.0)
    }

    fn assert_close(got: f64, want: f64) {
        assert!(close(got, want), "got {got}, want {want}");
    }

    fn assert_vec2(got: Vec2, want: Vec2) {
        assert_close(got.x, want.x);
        assert_close(got.y, want.y);
    }

    fn assert_vec3(got: Vec3, want: Vec3) {
        assert_close(got.x, want.x);
        assert_close(got.y, want.y);
        assert_close(got.z, want.z);
    }

    fn dot2(a: Vec2, b: Vec2) -> f64 {
        a.x * b.x + a.y * b.y
    }

    fn cross2(a: Vec2, b: Vec2) -> f64 {
        a.x * b.y - a.y * b.x
    }

    fn refusal(r: Result<Chart>) -> DevelopFailure {
        match r {
            Ok(_) => panic!("the chart was built, not refused"),
            Err(e) => *e
                .develop_failure()
                .unwrap_or_else(|| panic!("not a development refusal: {e:?}")),
        }
    }

    #[test]
    fn a_cylinders_quarter_parallel_lies_flat_as_its_length() {
        let c0 = Chart::of(&cyl_on(std_frame(), 10.0), 0.0).unwrap();
        match c0.segment([0.0, 0.0], [HALF_PI, 0.0]).unwrap().0 {
            Seg2::Line { a, b } => {
                assert_vec2(a, Vec2::new(0.0, 0.0));
                assert_vec2(b, Vec2::new(5.0 * std::f64::consts::PI, 0.0));
            }
            other => panic!("not a line: {other:?}"),
        }
        let c1 = Chart::of(&cyl_on(std_frame(), 10.0), 1.0).unwrap();
        match c1.segment([0.0, 0.0], [HALF_PI, 0.0]).unwrap().0 {
            Seg2::Line { b, .. } => {
                assert_vec2(b, Vec2::new(11.0 * std::f64::consts::PI / 2.0, 0.0));
            }
            other => panic!("not a line: {other:?}"),
        }
    }

    #[test]
    fn a_cones_parallel_lies_flat_as_an_arc_about_the_apex() {
        let alpha = std::f64::consts::PI / 6.0;
        let v = 3.0_f64.sqrt();
        let c = Chart::of(&cone_on(std_frame(), 0.0, alpha), 0.0).unwrap();
        match c.segment([0.0, v], [TWO_PI, v]).unwrap().0 {
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                assert_vec2(center, Vec2::ZERO);
                assert_close(radius, 2.0);
                assert_close(start, 0.0);
                assert_close(sweep, -std::f64::consts::PI);
                assert_close(radius * sweep.abs(), TWO_PI);
            }
            other => panic!("not an arc: {other:?}"),
        }
        let c1 = Chart::of(&cone_on(std_frame(), 0.0, alpha), 0.1).unwrap();
        match c1.segment([0.0, v], [TWO_PI, v]).unwrap().0 {
            Seg2::Arc { radius, .. } => {
                assert_close(radius, (1.0 + 0.1 * det::cos(alpha)) / 0.5);
            }
            other => panic!("not an arc: {other:?}"),
        }
    }

    #[test]
    fn a_ruling_lies_flat_as_a_line_from_the_apex() {
        let c = Chart::of(&cone_on(tilt(), 1.0, 0.4), 0.0).unwrap();
        match c.segment([0.7, 0.0], [0.7, 5.0]).unwrap().0 {
            Seg2::Line { a, b } => {
                assert_close(a.distance(b), 5.0 / det::cos(0.4));
                assert!(cross2(a, b).abs() <= 1e-12 * a.length() * b.length());
            }
            other => panic!("not a line: {other:?}"),
        }
    }

    #[test]
    fn each_chart_keeps_the_first_fundamental_form() {
        for s in lying_surfaces() {
            let c = Chart::of(&s, 0.0).unwrap();
            let eval = SurfaceEval::new(&s).unwrap();
            for uv in UVS {
                let [j0, j1] = c.jacobian(uv).unwrap();
                let (_, su, sv) = eval.derivs(uv[0], uv[1]).unwrap();
                assert_close(dot2(j0, j0), su.dot(su));
                assert_close(dot2(j0, j1), su.dot(sv));
                assert_close(dot2(j1, j1), sv.dot(sv));
            }
        }
    }

    /// The neutral surface at `depth`, as a surface of its own with the same (u, v): the plane
    /// moved by `d n`; the cylinder of radius `R + d`; the cone of the same half angle whose
    /// origin moves by `-d sin α` along the axis and whose radius there grows by `d cos α`
    /// (`S + d n`, with `n = cos α (cos u x + sin u y) - sin α z`).
    fn neutral(s: &Surface, depth: f64) -> Surface {
        match s {
            Surface::Cylinder { frame, radius } => cyl_on(frame.clone(), radius + depth),
            Surface::Cone {
                frame,
                radius_at_origin,
                half_angle,
            } => {
                let z = Vec3::from_array(frame.x_axis).cross(Vec3::from_array(frame.y_axis));
                let o = Vec3::from_array(frame.origin) - z * (depth * det::sin(*half_angle));
                let moved = Frame {
                    origin: o.to_array(),
                    ..frame.clone()
                };
                cone_on(
                    moved,
                    radius_at_origin + depth * det::cos(*half_angle),
                    *half_angle,
                )
            }
            Surface::Plane {
                origin,
                u_axis,
                v_axis,
            } => {
                let n = Vec3::from_array(*u_axis).cross(Vec3::from_array(*v_axis));
                let o = Vec3::from_array(*origin) + n * (depth / n.length());
                Surface::Plane {
                    origin: o.to_array(),
                    u_axis: *u_axis,
                    v_axis: *v_axis,
                }
            }
            Surface::PlaneThrough {
                origin,
                u_point,
                v_point,
            } => {
                let o = Vec3::from_array(*origin);
                let (p, q) = (Vec3::from_array(*u_point), Vec3::from_array(*v_point));
                let n = (p - o).cross(q - o);
                let d = n * (depth / n.length());
                Surface::PlaneThrough {
                    origin: (o + d).to_array(),
                    u_point: (p + d).to_array(),
                    v_point: (q + d).to_array(),
                }
            }
            other => panic!("no neutral surface for {other:?}"),
        }
    }

    #[test]
    fn each_chart_keeps_the_first_fundamental_form_of_its_neutral_surface() {
        // At depth 0.5 the chart is an isometry of S + 0.5 n, read off that surface itself, and
        // the lift to the same depth is a point of it.
        for s in lying_surfaces() {
            let depth = 0.5;
            let c = Chart::of(&s, depth).unwrap();
            let n = neutral(&s, depth);
            let eval = SurfaceEval::new(&n).unwrap();
            for uv in UVS {
                let [j0, j1] = c.jacobian(uv).unwrap();
                let (p, su, sv) = eval.derivs(uv[0], uv[1]).unwrap();
                assert_close(dot2(j0, j0), su.dot(su));
                assert_close(dot2(j0, j1), su.dot(sv));
                assert_close(dot2(j1, j1), sv.dot(sv));
                assert_vec3(c.lift(uv, depth).unwrap(), p);
            }
        }
    }

    #[test]
    fn each_chart_keeps_its_orientation() {
        for s in lying_surfaces() {
            let c = Chart::of(&s, 0.0).unwrap();
            for uv in UVS {
                let [j0, j1] = c.jacobian(uv).unwrap();
                assert!(cross2(j0, j1) > 0.0, "{s:?} at {uv:?}");
            }
        }
    }

    #[test]
    fn the_chart_and_its_inverse_agree() {
        for depth in [0.0, 0.3] {
            for s in lying_surfaces() {
                let c = Chart::of(&s, depth).unwrap();
                for uv in UVS {
                    let p = c.point(uv).unwrap();
                    let back = c.param(p, uv[0]).unwrap();
                    for k in 0..2 {
                        let tol = 1e-12 * uv[k].abs().max(1.0);
                        assert!((back[k] - uv[k]).abs() <= tol, "{s:?} {uv:?}: {back:?}");
                    }
                }
            }
        }
    }

    /// A lift whose depth takes it past the cone's apex is refused at that depth; exactly on the
    /// apex it is accepted.
    #[test]
    fn a_lift_past_the_apex_at_its_depth_is_refused() {
        let c = Chart::of(&cone_on(std_frame(), 1.0, 0.4), 0.0).unwrap();
        match c.lift([0.0, 0.0], -10.0).unwrap_err().develop_failure() {
            Some(DevelopFailure::PastApex { radius }) => assert!(*radius < 0.0),
            other => panic!("not past the apex: {other:?}"),
        }
        let apex = Chart::of(&cone_on(std_frame(), 0.0, 0.4), 0.0).unwrap();
        assert!(apex.lift([0.0, 0.0], 0.0).is_ok());
    }

    #[test]
    fn a_lifted_point_lies_at_its_depth() {
        for s in lying_surfaces() {
            let c = Chart::of(&s, 0.0).unwrap();
            let eval = SurfaceEval::new(&s).unwrap();
            for uv in UVS {
                let want = eval.point(uv).unwrap();
                assert_vec3(c.lift(uv, 0.0).unwrap(), want);
            }
        }
        let cy = cyl_on(tilt(), 4.0);
        let c = Chart::of(&cy, 0.5).unwrap();
        let t = tilt();
        let axis_origin = Vec3::from_array(t.origin);
        let z = Vec3::from_array(t.x_axis).cross(Vec3::from_array(t.y_axis));
        for uv in UVS {
            let p = c.lift(uv, 0.5).unwrap();
            let w = p - axis_origin;
            let along = w.dot(z);
            let radial = w - z * along;
            assert_close(radial.length(), 4.5);
        }
        let co = cone_on(tilt(), 2.0, 0.4);
        let c = Chart::of(&co, 0.0).unwrap();
        let eval = SurfaceEval::new(&co).unwrap();
        for uv in UVS {
            let p0 = c.lift(uv, 0.0).unwrap();
            let p1 = c.lift(uv, 0.5).unwrap();
            let n = c.normal(uv).unwrap();
            assert_vec3(p1 - p0, n * 0.5);
            assert_close(n.length(), 1.0);
            let (_, su, sv) = eval.derivs(uv[0], uv[1]).unwrap();
            assert!(n.dot(su).abs() <= 1e-12 * su.length().max(1.0));
            assert!(n.dot(sv).abs() <= 1e-12 * sv.length().max(1.0));
        }
    }

    #[test]
    fn a_helix_pcurve_on_a_cylinder_lies_flat_as_a_line() {
        let c = Chart::of(&cyl_on(std_frame(), 5.0), 0.0).unwrap();
        let helix = Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0, 0.0], [TWO_PI, 30.0]],
        };
        match c.curve2(&helix).unwrap() {
            Curve2::Spline { knots, points } => {
                assert_eq!(knots, vec![0.0, 0.0, 1.0, 1.0]);
                assert_close(points[0][0], 0.0);
                assert_close(points[1][0], 10.0 * std::f64::consts::PI);
                assert_close(points[1][1], 30.0);
            }
            Curve2::RationalSpline { .. } => panic!("not a spline"),
        }
    }

    #[test]
    fn a_rational_pcurve_maps_by_its_weighted_controls() {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let c = Chart::of(&plane(), 0.0).unwrap();
        let arc = Curve2::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![[1.0, 0.0, 1.0], [h, h, h], [0.0, 1.0, 1.0]],
        };
        let mapped = c.curve2(&arc).unwrap();
        for i in 0..=8 {
            let t = f64::from(i) / 8.0;
            let got = mapped.eval(t).unwrap();
            let uv = arc.eval(t).unwrap();
            let want = c.point(uv).unwrap();
            assert_close(got[0], want.x);
            assert_close(got[1], want.y);
        }
    }

    #[test]
    fn the_surfaces_that_do_not_lie_flat_are_refused() {
        let sphere = Surface::Sphere {
            frame: std_frame(),
            radius: 2.0,
        };
        assert_eq!(
            refusal(Chart::of(&sphere, 0.0)),
            DevelopFailure::NotDevelopable { curvature: 0.25 }
        );
        let torus = Surface::Torus {
            frame: std_frame(),
            major_radius: 5.0,
            minor_radius: 1.0,
            tube_start: 0.0,
        };
        assert_eq!(
            refusal(Chart::of(&torus, 0.0)),
            DevelopFailure::NotDevelopable {
                curvature: 1.0 / (1.0 * 6.0)
            }
        );
        let ball = Surface::BallPatch {
            center: [0.0; 3],
            radius: 2.0,
        };
        assert_eq!(
            refusal(Chart::of(&ball, 0.0)),
            DevelopFailure::NotDevelopable { curvature: 0.25 }
        );
        let bilinear = Surface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![
                vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                vec![[1.0, 0.0, 0.0], [1.0, 1.0, 1.0]],
            ],
        };
        assert_eq!(
            refusal(Chart::of(&bilinear, 0.0)),
            DevelopFailure::NotExactClass
        );
    }

    #[test]
    fn out_of_range_input_is_refused_with_its_reason() {
        assert_eq!(
            refusal(Chart::of(&cyl_on(std_frame(), 1.0), -1.0)),
            DevelopFailure::NeutralRadius { radius: 0.0 }
        );
        assert_eq!(
            refusal(Chart::of(&cyl_on(std_frame(), -1.0), 0.0)),
            DevelopFailure::Radius { radius: -1.0 }
        );
        assert_eq!(
            refusal(Chart::of(&cone_on(std_frame(), 1.0, 0.0), 0.0)),
            DevelopFailure::HalfAngle { half_angle: 0.0 }
        );
        assert_eq!(
            refusal(Chart::of(&cone_on(std_frame(), 1.0, HALF_PI), 0.0)),
            DevelopFailure::HalfAngle {
                half_angle: HALF_PI
            }
        );
        let degenerate = Surface::Plane {
            origin: [0.0; 3],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [2.0, 0.0, 0.0],
        };
        assert_eq!(
            refusal(Chart::of(&degenerate, 0.0)),
            DevelopFailure::DegenerateAxes
        );
        assert_eq!(
            refusal(Chart::of(&cyl_on(std_frame(), 1.0), f64::NAN)),
            DevelopFailure::NotFinite
        );
        let skew = Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [1.0, 1.0, 0.0],
        };
        assert_eq!(
            refusal(Chart::of(&cyl_on(skew, 1.0), 0.0)),
            DevelopFailure::FrameNotOrthonormal
        );

        let past = Chart::of(&cone_on(std_frame(), 1.0, 0.4), -10.0).unwrap();
        match past.point([0.0, 0.0]).unwrap_err().develop_failure() {
            Some(DevelopFailure::PastApex { radius }) => {
                assert_close(*radius, 1.0 - 10.0 * det::cos(0.4));
            }
            other => panic!("not past the apex: {other:?}"),
        }
        // Behind the source's apex the point is off the cone, whatever the depth: r(v) < 0.
        let deep = Chart::of(&cone_on(std_frame(), 1.0, 0.4), 10.0).unwrap();
        let behind = 1.0 - 5.0 * det::tan(0.4);
        for refused in [
            deep.point([0.0, -5.0]),
            deep.jacobian([0.0, -5.0]).map(|[a, _]| a),
        ] {
            match refused.unwrap_err().develop_failure() {
                Some(DevelopFailure::BehindApex { radius }) => assert_close(*radius, behind),
                other => panic!("not behind the apex: {other:?}"),
            }
        }
        match deep.lift([0.0, -5.0], 0.0).unwrap_err().develop_failure() {
            Some(DevelopFailure::BehindApex { radius }) => assert_close(*radius, behind),
            other => panic!("not behind the apex: {other:?}"),
        }
        // A flat point whose source radius would be below 0: rho |sin a| - d cos a < 0.
        let shallow = Chart::of(&cone_on(std_frame(), 1.0, 0.4), 1.0).unwrap();
        match shallow
            .param(Vec2::new(0.1, 0.0), 0.0)
            .unwrap_err()
            .develop_failure()
        {
            Some(DevelopFailure::BehindApex { radius }) => {
                assert_close(*radius, 0.1 * det::sin(0.4) - det::cos(0.4));
            }
            other => panic!("not behind the apex: {other:?}"),
        }
        let at_apex = Chart::of(&cone_on(std_frame(), 0.0, 0.4), 0.0).unwrap();
        assert_eq!(
            at_apex
                .param(Vec2::ZERO, 0.0)
                .unwrap_err()
                .develop_failure(),
            Some(&DevelopFailure::AtApex)
        );
        let cone = Chart::of(&cone_on(std_frame(), 1.0, 0.4), 0.0).unwrap();
        assert_eq!(
            cone.segment([0.0, 1.0], [1.0, 2.0])
                .unwrap_err()
                .develop_failure(),
            Some(&DevelopFailure::NoExactImage)
        );
        let helix = Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0, 0.0], [TWO_PI, 30.0]],
        };
        assert_eq!(
            cone.curve2(&helix).unwrap_err().develop_failure(),
            Some(&DevelopFailure::NoExactImage)
        );
    }

    /// The apex of a cone at depth 0 is the flat's origin; at a depth that takes it past the apex it is refused.
    #[test]
    fn the_apex_lies_flat_at_the_origin() {
        let apex = Chart::of(&cone_on(std_frame(), 0.0, 0.4), 0.0).unwrap();
        assert_eq!(apex.point([0.7, 0.0]).unwrap(), Vec2::ZERO);
        let past = Chart::of(&cone_on(std_frame(), 0.0, 0.4), -0.1).unwrap();
        match past.point([0.7, 0.0]).unwrap_err().develop_failure() {
            Some(DevelopFailure::PastApex { .. }) => {}
            other => panic!("not past the apex: {other:?}"),
        }
    }
}

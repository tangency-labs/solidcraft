//! The swept volume of a solid under a rigid motion: everything the solid passes through.
//!
//! For a motion with a constant twist (a slide along a straight line, a turn about a fixed
//! axis), the velocity field is the same in the moving body at every instant, so each point of
//! the solid's boundary is either leaving the solid (`n · v > 0`, a *front* point), entering it
//! (`n · v < 0`, a *back* point) or moving along its own surface (`n · v = 0`). The front and
//! back regions meet along the *characteristic* curves, where `n · v = 0`.
//!
//! A point `p` is swept iff its backward orbit `M(-τ) p`, `τ ∈ [0, 1]`, meets the solid; the
//! first time it does, it crosses the boundary at a front point. So the swept volume is the
//! solid together with the prism `{ M(τ) y : y ∈ R, τ ∈ [0, 1] }` of each connected front region
//! `R`. The boundary of that union, where the pieces do not overlap, is the *envelope shell*:
//! the solid's faces that are not front, the front faces carried to the motion's end, and one
//! *wall* on each edge between a front face and one that is not, the edge's path under the
//! motion.
//!
//! When the pieces do not overlap, that shell bounds the swept volume exactly. This module
//! certifies when they cannot: a convex solid slid ([`bulges_out`], [`edge_turn_constant`],
//! [`edge_convex`]), or a convex solid of revolution turned about a parallel axis that misses it
//! by less than a whole revolution ([`turn_meets_once`]). Otherwise the swept volume is the solid
//! united with the prism of each front face, each prism a solid of its own where every path of the
//! motion meets the face at most twice ([`prism_embeds`]).
//!
//! This module holds the geometry of that construction, as plain data
//! ([`crate::eval::geometry`]): the motion and its velocity, the surfaces that cut a face along
//! its characteristic curves, a vertex's path, an edge's wall and the plane of a flat one, and
//! the certificates above. Every one is exact: the characteristic of a plane, cylinder, cone,
//! sphere or torus under the motions it covers is a set of lines and circles, the plane or
//! cylinder sections given here; a wall is the edge's NURBS carried by the motion (a ruled
//! surface for a slide, a rational surface of revolution for a turn), and a path a line or a
//! rational arc. A face or motion with no exact characteristic here is refused by name
//! ([`Refusal`]); nothing is approximated.
//!
//! The assembly of the shell from a body's faces is `solidcore-ops`' `swept_volume`.
//!
//! Upstream: none (not in SMLib).
//!
//! Deviations: no upstream counterpart.

use crate::eval::geometry::{Curve, Frame, Surface};
use crate::math::det;

/// A rigid motion with a constant twist, from the solid's place (`t = 0`) to its end
/// (`t = 1`).
#[derive(Clone, Debug, PartialEq)]
pub enum Motion {
    /// A slide along the straight line by `by`, without turning.
    Slide {
        /// The move from start to end.
        by: [f64; 3],
    },
    /// A turn by `angle` radians, right-handed about the line through `point` along `axis`.
    Turn {
        /// A point on the axis.
        point: [f64; 3],
        /// The axis (any length but none).
        axis: [f64; 3],
        /// The turn, radians, in `(0, 2π)`.
        angle: f64,
    },
}

/// Why the swept volume of a face or under a motion is not built exactly: the face's kind, or
/// the motion, its characteristic has no exact form here for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A motion that moves nothing, or a number that is not finite.
    Motion,
    /// A turn of a whole revolution or more.
    WholeTurn,
    /// A face whose surface kind has no exact characteristic here (a B-spline, a blend, a
    /// revolution of a free curve).
    SurfaceKind,
    /// A torus slid neither along nor square to its axis: its silhouette is a curve of degree
    /// eight.
    TorusSlidAslant,
    /// A cylinder, cone or torus turned about an axis that neither meets nor parallels its own.
    SkewAxes,
    /// A point the turn does not move (on its axis): its path is a point, and its wall closes.
    OnAxis,
    /// An edge curve with no NURBS form here (a traced intersection).
    CurveKind,
}

impl Refusal {
    /// The refusal in words.
    #[must_use]
    pub fn reason(self) -> &'static str {
        match self {
            Refusal::Motion => "swept volume: the motion moves nothing or is not finite",
            Refusal::WholeTurn => "swept volume: a turn of a whole revolution or more is not built yet",
            Refusal::SurfaceKind => {
                "swept volume: a face whose surface is not a plane, cylinder, cone, sphere or torus has no exact characteristic yet"
            }
            Refusal::TorusSlidAslant => {
                "swept volume: a torus slid neither along nor square to its axis has no exact silhouette"
            }
            Refusal::SkewAxes => {
                "swept volume: a cylinder, cone or torus turned about an axis skew to its own has no exact characteristic yet"
            }
            Refusal::OnAxis => "swept volume: a vertex on the turn's axis is not swept yet",
            Refusal::CurveKind => "swept volume: an edge without a NURBS form",
        }
    }
}

type V = [f64; 3];

fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: V, s: f64) -> V {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: V) -> f64 {
    det::sqrt(dot(a, a))
}
fn unit(a: V) -> Option<V> {
    let n = norm(a);
    (n > 0.0 && n.is_finite()).then(|| mul(a, 1.0 / n))
}
fn finite(a: V) -> bool {
    a.iter().all(|x| x.is_finite())
}

/// How much smaller than the scale a length is taken as none.
const SMALL: f64 = 1e-12;

impl Motion {
    /// The motion with its axis made unit, or why it is refused: not finite, moving nothing,
    /// or a turn of a whole revolution or more.
    ///
    /// # Errors
    /// [`Refusal::Motion`], [`Refusal::WholeTurn`].
    pub fn checked(&self) -> Result<Motion, Refusal> {
        match *self {
            Motion::Slide { by } => {
                if !finite(by) || norm(by) == 0.0 {
                    return Err(Refusal::Motion);
                }
                Ok(Motion::Slide { by })
            }
            Motion::Turn { point, axis, angle } => {
                if !finite(point) || !angle.is_finite() || angle <= 0.0 {
                    return Err(Refusal::Motion);
                }
                if angle >= 2.0 * core::f64::consts::PI {
                    return Err(Refusal::WholeTurn);
                }
                let axis = unit(axis).ok_or(Refusal::Motion)?;
                Ok(Motion::Turn { point, axis, angle })
            }
        }
    }

    /// The velocity at `p` (the derivative of its path at `t = 0`, the same at every `t` in the
    /// moving solid's frame).
    #[must_use]
    pub fn velocity(&self, p: V) -> V {
        match *self {
            Motion::Slide { by } => by,
            Motion::Turn { point, axis, angle } => mul(cross(axis, sub(p, point)), angle),
        }
    }

    /// `n · v` at `p` for the outward normal `n`: positive where the boundary leaves the solid
    /// (a front point), negative where it enters, zero on a characteristic.
    #[must_use]
    pub fn facing(&self, p: V, n: V) -> f64 {
        dot(n, self.velocity(p))
    }

    /// The scale of `facing` at `p` for a unit normal: the speed there.
    #[must_use]
    pub fn speed(&self, p: V) -> f64 {
        norm(self.velocity(p))
    }

    /// Which way the boundary at `p` with the outward unit normal `n` moves: out of the solid,
    /// into it, or along itself (`n · v` within a billionth of the speed of nothing).
    #[must_use]
    pub fn side(&self, p: V, n: V) -> Side {
        let f = self.facing(p, n);
        let tol = 1e-9 * self.speed(p);
        if f > tol {
            Side::Front
        } else if f < -tol {
            Side::Back
        } else {
            Side::Along
        }
    }

    /// `p` moved by the fraction `t` of the motion.
    #[must_use]
    pub fn at(&self, p: V, t: f64) -> V {
        match *self {
            Motion::Slide { by } => add(p, mul(by, t)),
            Motion::Turn { point, axis, angle } => turn(point, axis, angle * t, p),
        }
    }
}

/// Which way a face moves under a motion ([`Motion::side`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Out of the solid: the face sweeps a prism.
    Front,
    /// Into the solid.
    Back,
    /// Along itself.
    Along,
}

/// `p` turned by `angle` about the line through `point` along the unit `axis`.
fn turn(point: V, axis: V, angle: f64, p: V) -> V {
    let r = sub(p, point);
    let (s, c) = det::sin_cos(angle);
    let along = mul(axis, dot(axis, r) * (1.0 - c));
    add(point, add(add(mul(r, c), mul(cross(axis, r), s)), along))
}

/// Where a face's characteristic lies, as surfaces that cut it there.
#[derive(Clone, Debug, PartialEq)]
pub enum Characteristic {
    /// `n · v` keeps its sign over the whole surface (or vanishes at isolated points): the face
    /// is cut nowhere.
    None,
    /// `n · v` vanishes over the whole surface: the motion carries it along itself.
    Along,
    /// The characteristic is where these tools (each a surface over its parameter box) meet the
    /// face. A tool may cut the face where `n · v` does not change sign as well; it never misses
    /// a curve where it does.
    Cut(Vec<(Surface, [[f64; 2]; 2])>),
}

/// The points a tool must reach (a body's vertices) and how far its faces bulge past them (the
/// largest radius of its surfaces).
#[derive(Clone, Copy, Debug)]
pub struct Reach<'a> {
    /// The body's vertices.
    pub points: &'a [V],
    /// How far past them a face may bulge.
    pub bulge: f64,
}

impl Reach<'_> {
    /// Twice the distance from `origin` to the farthest point, with the bulge, and one more.
    fn about(&self, origin: V) -> f64 {
        let far = self
            .points
            .iter()
            .map(|p| norm(sub(*p, origin)))
            .fold(0.0, f64::max);
        2.0 * (far + self.bulge) + 1.0
    }
}

/// The plane through `origin` square to the unit `normal`, over a box past every point of
/// `reach`.
fn plane_tool(origin: V, normal: V, reach: Reach<'_>) -> (Surface, [[f64; 2]; 2]) {
    let reach = reach.about(origin);
    let seed = if normal[0].abs() < 0.6 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = unit(cross(normal, seed)).unwrap_or([0.0, 0.0, 1.0]);
    let v = cross(normal, u);
    (
        Surface::Plane {
            origin,
            u_axis: u,
            v_axis: v,
        },
        [[-reach, reach], [-reach, reach]],
    )
}

/// The frame's z axis.
fn z_of(f: &Frame) -> V {
    cross(f.x_axis, f.y_axis)
}

/// The characteristic of `surface` under `motion` (checked, [`Motion::checked`]), as tools
/// that cross the whole face: each reaches past every point of `reach`.
///
/// # Errors
/// [`Refusal`] for a surface kind or a placement with no exact characteristic here.
pub fn characteristic(
    surface: &Surface,
    motion: &Motion,
    reach: Reach<'_>,
) -> Result<Characteristic, Refusal> {
    match motion {
        Motion::Slide { by } => slide_characteristic(surface, *by, reach),
        Motion::Turn { point, axis, .. } => turn_characteristic(surface, *point, *axis, reach),
    }
}

fn slide_characteristic(s: &Surface, d: V, reach: Reach<'_>) -> Result<Characteristic, Refusal> {
    let len = norm(d);
    let dn = mul(d, 1.0 / len);
    Ok(match s {
        Surface::Plane { u_axis, v_axis, .. } => plane_slid(cross(*u_axis, *v_axis), dn)?,
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => plane_slid(cross(sub(*u_point, *origin), sub(*v_point, *origin)), dn)?,
        Surface::Cylinder { frame, .. } => {
            let z = z_of(frame);
            let perp = sub(dn, mul(z, dot(dn, z)));
            if norm(perp) <= SMALL {
                return Ok(Characteristic::Along);
            }
            // the silhouette lines lie in the plane through the axis square to d's cross part
            let normal = unit(perp).ok_or(Refusal::Motion)?;
            Characteristic::Cut(vec![plane_tool(frame.origin, normal, reach)])
        }
        Surface::Cone {
            frame,
            radius_at_origin,
            half_angle,
        } => {
            let z = z_of(frame);
            let t = det::tan(*half_angle);
            let dz = dot(dn, z);
            let perp = sub(dn, mul(z, dz));
            let p = norm(perp);
            // n ∝ ρ̂ - t z, so n·d = p cos(u - φ) - t dz
            let c = t * dz;
            if p <= SMALL || c.abs() >= p {
                return Ok(Characteristic::None);
            }
            let x = frame.x_axis;
            let y = frame.y_axis;
            let phi = det::atan2(dot(perp, y), dot(perp, x));
            let half = det::acos(c / p);
            let apex = sub(frame.origin, mul(z, radius_at_origin / t));
            let line = |u: f64| {
                let (su, cu) = det::sin_cos(u);
                add(z, mul(add(mul(x, cu), mul(y, su)), t))
            };
            let normal = unit(cross(line(phi + half), line(phi - half))).ok_or(Refusal::Motion)?;
            Characteristic::Cut(vec![plane_tool(apex, normal, reach)])
        }
        Surface::Sphere { frame, .. } => {
            Characteristic::Cut(vec![plane_tool(frame.origin, dn, reach)])
        }
        Surface::Torus {
            frame,
            major_radius,
            ..
        } => {
            let z = z_of(frame);
            let dz = dot(dn, z);
            let perp = sub(dn, mul(z, dz));
            if norm(perp) <= SMALL {
                // the outer and inner equators
                Characteristic::Cut(vec![plane_tool(frame.origin, z, reach)])
            } else if dz.abs() <= SMALL {
                // the two meridians square to d, and the top and bottom circles
                let cylinder = Surface::Cylinder {
                    frame: frame.clone(),
                    radius: *major_radius,
                };
                Characteristic::Cut(vec![
                    plane_tool(frame.origin, dn, reach),
                    (
                        cylinder,
                        [[0.0, 2.0 * core::f64::consts::PI], {
                            let r = reach.about(frame.origin);
                            [-r, r]
                        }],
                    ),
                ])
            } else {
                return Err(Refusal::TorusSlidAslant);
            }
        }
        _ => return Err(Refusal::SurfaceKind),
    })
}

/// A plane of normal `n` slid along the unit `d`: along itself when `d` lies in it.
fn plane_slid(n: V, d: V) -> Result<Characteristic, Refusal> {
    let n = unit(n).ok_or(Refusal::SurfaceKind)?;
    Ok(if dot(n, d).abs() <= SMALL {
        Characteristic::Along
    } else {
        Characteristic::None
    })
}

fn turn_characteristic(
    s: &Surface,
    c: V,
    a: V,
    reach: Reach<'_>,
) -> Result<Characteristic, Refusal> {
    match s {
        Surface::Plane { u_axis, v_axis, .. } => {
            let n = unit(cross(*u_axis, *v_axis)).ok_or(Refusal::SurfaceKind)?;
            plane_turned(n, c, a, reach)
        }
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => {
            let n = unit(cross(sub(*u_point, *origin), sub(*v_point, *origin)))
                .ok_or(Refusal::SurfaceKind)?;
            plane_turned(n, c, a, reach)
        }
        Surface::Sphere { frame, radius } => {
            let m = cross(a, sub(frame.origin, c));
            if norm(m) <= SMALL * radius.max(1.0) {
                return Ok(Characteristic::Along);
            }
            let m = unit(m).ok_or(Refusal::Motion)?;
            Ok(Characteristic::Cut(vec![plane_tool(
                frame.origin,
                m,
                reach,
            )]))
        }
        Surface::Cylinder { frame, .. } => revolution_turned(frame, Profile::Cylinder, c, a, reach),
        Surface::Cone {
            frame,
            radius_at_origin,
            half_angle,
        } => revolution_turned(
            frame,
            Profile::Cone {
                r0: *radius_at_origin,
                t: det::tan(*half_angle),
            },
            c,
            a,
            reach,
        ),
        Surface::Torus {
            frame,
            major_radius,
            minor_radius,
            ..
        } => revolution_turned(
            frame,
            Profile::Torus {
                major: *major_radius,
                minor: *minor_radius,
            },
            c,
            a,
            reach,
        ),
        _ => Err(Refusal::SurfaceKind),
    }
}

/// A plane of unit normal `n` turned about the line through `c` along `a`: `n · (a × (x - c))
/// = (n × a) · (x - c)` vanishes on the plane through `c` square to `n × a`.
fn plane_turned(n: V, c: V, a: V, reach: Reach<'_>) -> Result<Characteristic, Refusal> {
    let m = cross(n, a);
    if norm(m) <= SMALL {
        return Ok(Characteristic::Along);
    }
    let m = unit(m).ok_or(Refusal::Motion)?;
    Ok(Characteristic::Cut(vec![plane_tool(c, m, reach)]))
}

/// A surface of revolution's meridian, as its characteristic needs it.
#[derive(Clone, Copy)]
enum Profile {
    Cylinder,
    /// `r(h) = r0 + h t`.
    Cone {
        r0: f64,
        t: f64,
    },
    Torus {
        major: f64,
        minor: f64,
    },
}

/// A surface of revolution about the frame's z axis turned about the line through `c` along
/// `a`. With `x = o + h e + ρ(h) ρ̂`, `n ∝ ρ̂ - ρ'(h) e`, and the axes meeting at `q = o + h0 e`,
/// `n · (a × (x - q)) ∝ (h - h0 + ρ ρ') · a · (e × ρ̂)`: the characteristic is the meridians in
/// the plane of both axes, and the parallels where the normal line passes through `q`
/// (`h - h0 + ρ ρ' = 0`). With the axes parallel, only the meridians in their plane.
fn revolution_turned(
    frame: &Frame,
    profile: Profile,
    c: V,
    a: V,
    reach: Reach<'_>,
) -> Result<Characteristic, Refusal> {
    let o = frame.origin;
    let e = z_of(frame);
    let ae = cross(a, e);
    let oc = sub(o, c);
    let scale = norm(oc).max(1.0);
    if norm(ae) <= SMALL {
        let w = sub(oc, mul(e, dot(oc, e)));
        if norm(w) <= SMALL * scale {
            return Ok(Characteristic::Along);
        }
        let normal = unit(cross(e, w)).ok_or(Refusal::Motion)?;
        let mut tools = vec![plane_tool(o, normal, reach)];
        if let Profile::Torus { major, .. } = profile {
            // not the characteristic: the tube's inner and outer halves apart, so a circle
            // about the turn's axis meets each piece at most twice ([`prism_embeds`])
            let r = reach.about(o);
            tools.push((
                Surface::Cylinder {
                    frame: frame.clone(),
                    radius: major,
                },
                [[0.0, 2.0 * core::f64::consts::PI], [-r, r]],
            ));
        }
        return Ok(Characteristic::Cut(tools));
    }
    // the axes meet iff (o - c) · (a × e) = 0
    let plane_normal = unit(ae).ok_or(Refusal::Motion)?;
    if dot(oc, plane_normal).abs() > SMALL * scale * 1e3 {
        return Err(Refusal::SkewAxes);
    }
    // q = o + h0 e on both lines: (o + h0 e - c) × a = 0, so h0 = -((o - c) × a) · (e × a) / |e × a|²
    let h0 = -dot(cross(oc, a), cross(e, a)) / dot(ae, ae);
    let mut tools = vec![plane_tool(o, plane_normal, reach)];
    let level = |h: f64| plane_tool(add(o, mul(e, h)), e, reach);
    match profile {
        Profile::Cylinder => tools.push(level(h0)),
        Profile::Cone { r0, t } => {
            let h = (h0 - r0 * t) / (1.0 + t * t);
            if r0 + h * t > 0.0 {
                tools.push(level(h));
            }
        }
        Profile::Torus { major, minor } => {
            // (ρ - R)(h - h0) = ρ h with ρ = R + r cos w, h = r sin w: tan w = -h0 / R
            let w = det::atan2(-h0, major);
            let h = minor * det::sin(w);
            tools.push(level(h));
            if h != 0.0 {
                tools.push(level(-h));
            }
        }
    }
    Ok(Characteristic::Cut(tools))
}

/// A curve's NURBS over `interval` as homogeneous control points and knots: a line's or
/// polyline's of degree one, a spline's as it is.
fn nurbs_of(curve: &Curve, interval: [f64; 2]) -> Result<(Vec<f64>, Vec<[f64; 4]>), Refusal> {
    let h = |p: V| [p[0], p[1], p[2], 1.0];
    Ok(match curve {
        Curve::Line { start, end } => {
            let at = |t: f64| add(*start, mul(sub(*end, *start), t));
            let [t0, t1] = interval;
            (vec![t0, t0, t1, t1], vec![h(at(t0)), h(at(t1))])
        }
        Curve::Polyline { points } => {
            let n = points.len();
            let mut knots = vec![0.0];
            knots.extend((0..n).map(|i| i as f64));
            knots.push((n.saturating_sub(1)) as f64);
            (knots, points.iter().map(|p| h(*p)).collect())
        }
        Curve::Spline { knots, points } => (knots.clone(), points.iter().map(|p| h(*p)).collect()),
        Curve::RationalSpline { knots, homogeneous } => (knots.clone(), homogeneous.clone()),
        _ => return Err(Refusal::CurveKind),
    })
}

/// The rational arc a turn carries `p` along, as homogeneous control points, with the knots
/// over `[0, 1]`: quadratic pieces of at most a quarter turn each.
fn arc(point: V, axis: V, angle: f64, p: V) -> (Vec<f64>, Vec<[f64; 4]>) {
    let pieces = (angle / (core::f64::consts::FRAC_PI_2) - 1e-9)
        .ceil()
        .max(1.0) as usize;
    let step = angle / pieces as f64;
    let w = det::cos(step / 2.0);
    let foot = add(point, mul(axis, dot(axis, sub(p, point))));
    let mut knots = vec![0.0, 0.0, 0.0];
    let mut net = Vec::new();
    for k in 0..pieces {
        let start = turn(point, axis, step * k as f64, p);
        let mid_on = turn(point, axis, step * (k as f64 + 0.5), p);
        let mid = add(foot, mul(sub(mid_on, foot), 1.0 / w));
        net.push([start[0], start[1], start[2], 1.0]);
        net.push([mid[0] * w, mid[1] * w, mid[2] * w, w]);
        if k + 1 < pieces {
            let t = (k + 1) as f64 / pieces as f64;
            knots.push(t);
            knots.push(t);
        }
    }
    let end = turn(point, axis, angle, p);
    net.push([end[0], end[1], end[2], 1.0]);
    knots.extend([1.0, 1.0, 1.0]);
    (knots, net)
}

/// The path of `p` under `motion` (checked), on `[0, 1]`: a line for a slide, a rational arc
/// for a turn.
///
/// # Errors
/// [`Refusal::OnAxis`] for a point a turn does not move.
pub fn path(motion: &Motion, p: V, tolerance: f64) -> Result<Curve, Refusal> {
    match *motion {
        Motion::Slide { by } => Ok(Curve::Line {
            start: p,
            end: add(p, by),
        }),
        Motion::Turn { point, axis, angle } => {
            let r = sub(p, point);
            if norm(sub(r, mul(axis, dot(axis, r)))) <= tolerance {
                return Err(Refusal::OnAxis);
            }
            let (knots, homogeneous) = arc(point, axis, angle, p);
            Ok(Curve::RationalSpline { knots, homogeneous })
        }
    }
}

/// The wall `curve` (over `interval`, in its own parameter) sweeps under `motion` (checked):
/// `u` the curve's parameter, `v` the motion's in `[0, 1]`, so that `v = 0` is the curve, `v =
/// 1` its image at the motion's end, and each `u = const` the path ([`path`]) of that point.
///
/// # Errors
/// [`Refusal::CurveKind`] for a curve with no NURBS here.
pub fn wall(motion: &Motion, curve: &Curve, interval: [f64; 2]) -> Result<Surface, Refusal> {
    let (u_knots, net) = nurbs_of(curve, interval)?;
    let rational = matches!(curve, Curve::RationalSpline { .. });
    match *motion {
        Motion::Slide { by } => {
            let v_knots = vec![0.0, 0.0, 1.0, 1.0];
            if rational {
                let homogeneous = net
                    .iter()
                    .map(|h| {
                        let w = h[3];
                        vec![
                            *h,
                            [h[0] + by[0] * w, h[1] + by[1] * w, h[2] + by[2] * w, w],
                        ]
                    })
                    .collect();
                Ok(Surface::RationalSpline {
                    u_knots,
                    v_knots,
                    homogeneous,
                })
            } else {
                let points = net
                    .iter()
                    .map(|h| {
                        let p = [h[0], h[1], h[2]];
                        vec![p, add(p, by)]
                    })
                    .collect();
                Ok(Surface::Spline {
                    u_knots,
                    v_knots,
                    points,
                })
            }
        }
        Motion::Turn { point, axis, angle } => {
            let mut v_knots = Vec::new();
            let mut homogeneous = Vec::new();
            for h in &net {
                let w = h[3];
                let p = [h[0] / w, h[1] / w, h[2] / w];
                let (knots, ring) = arc(point, axis, angle, p);
                v_knots = knots;
                homogeneous.push(
                    ring.iter()
                        .map(|q| [q[0] * w, q[1] * w, q[2] * w, q[3] * w])
                        .collect(),
                );
            }
            Ok(Surface::RationalSpline {
                u_knots,
                v_knots,
                homogeneous,
            })
        }
    }
}

/// Whether every path of the motion meets one face of `surface`, as [`characteristic`] cuts it,
/// at most twice, once leaving and once entering: then the face's prism (everything the face
/// passes through) is embedded, a solid of its own. A line meets a plane, cylinder, cone or
/// sphere at most twice, and a slid torus piece (cut at its characteristic, along or square to
/// its axis) once; a circle about a turn's axis meets a plane or sphere at most twice, and a
/// cylinder, cone or torus piece about a parallel axis, or a cylinder or cone half about an
/// axis that meets its own (each slice square to the turn's axis a conic, symmetric about the
/// plane of both axes), at most twice.
#[must_use]
pub fn prism_embeds(surface: &Surface, motion: &Motion) -> bool {
    match (surface, motion) {
        (
            Surface::Plane { .. }
            | Surface::PlaneThrough { .. }
            | Surface::Sphere { .. }
            | Surface::Cylinder { .. }
            | Surface::Cone { .. },
            _,
        ) => true,
        (Surface::Torus { frame, .. }, Motion::Slide { by }) => {
            let z = z_of(frame);
            let Some(d) = unit(*by) else { return false };
            let dz = dot(d, z);
            norm(sub(d, mul(z, dz))) <= SMALL || dz.abs() <= SMALL
        }
        (Surface::Torus { frame, .. }, Motion::Turn { axis, .. }) => {
            norm(cross(*axis, z_of(frame))) <= SMALL
        }
        _ => false,
    }
}

/// Whether every circle a turn moves points on meets a convex solid in one arc, and the turn
/// is short enough that no point leaving the solid comes round to it again: the solid's faces
/// all turn about one line `A` parallel to the turn's axis (planes square to it; cylinders,
/// cones, spheres and tori about it), so each slice square to the axis is a disc about `A`,
/// which a circle about the turn's axis meets in at most two points; `A` lies farther from the
/// turn's axis than the solid's widest radius `r` about it (from `points`, the body's vertices,
/// and the surfaces' own radii); and the turn with the widest arc `2 asin(r / D)` falls short of
/// a whole revolution. Then the solid's envelope shell under the turn is embedded.
#[must_use]
pub fn turn_meets_once(surfaces: &[Surface], points: &[V], motion: &Motion) -> bool {
    let Motion::Turn { point, axis, angle } = *motion else {
        return false;
    };
    // the common axis: the first surface of revolution's
    let Some(frame) = surfaces.iter().find_map(|s| match s {
        Surface::Cylinder { frame, .. }
        | Surface::Cone { frame, .. }
        | Surface::Sphere { frame, .. }
        | Surface::Torus { frame, .. } => Some(frame),
        _ => None,
    }) else {
        return false;
    };
    let o = frame.origin;
    let a = axis;
    let on_line = |p: V| {
        let r = sub(p, o);
        norm(cross(r, a)) <= 1e-9 * (1.0 + norm(r))
    };
    let mut widest: f64 = 0.0;
    for s in surfaces {
        let ok = match s {
            Surface::Plane { u_axis, v_axis, .. } => {
                unit(cross(*u_axis, *v_axis)).is_some_and(|n| norm(cross(n, a)) <= 1e-9)
            }
            Surface::Sphere { frame: f, radius } => {
                widest = widest.max(*radius);
                on_line(f.origin)
            }
            Surface::Cylinder { frame: f, radius } => {
                widest = widest.max(*radius);
                on_line(f.origin) && norm(cross(z_of(f), a)) <= 1e-9
            }
            Surface::Torus {
                frame: f,
                major_radius,
                minor_radius,
                ..
            } => {
                widest = widest.max(major_radius + minor_radius);
                on_line(f.origin) && norm(cross(z_of(f), a)) <= 1e-9
            }
            Surface::Cone { frame: f, .. } => on_line(f.origin) && norm(cross(z_of(f), a)) <= 1e-9,
            _ => false,
        };
        if !ok {
            return false;
        }
    }
    for p in points {
        let r = sub(*p, o);
        widest = widest.max(norm(cross(r, a)));
    }
    let r = sub(o, point);
    let d = norm(cross(r, a));
    if d.is_nan() || d <= widest * (1.0 + 1e-9) {
        return false;
    }
    angle + 2.0 * det::asin(widest / d) < 2.0 * core::f64::consts::PI * (1.0 - 1e-9)
}

/// Whether a face of `surface` bulges out of the solid where its outward normal at `p` is `n`:
/// a plane, or a cylinder, cone or sphere with the solid inside it. Any other kind is not
/// certified.
#[must_use]
pub fn bulges_out(surface: &Surface, p: V, n: V) -> bool {
    match surface {
        Surface::Plane { .. } | Surface::PlaneThrough { .. } => true,
        Surface::Sphere { frame, .. } => dot(n, sub(p, frame.origin)) > 0.0,
        Surface::Cylinder { frame, .. } | Surface::Cone { frame, .. } => {
            let z = z_of(frame);
            let r = sub(p, frame.origin);
            let radial = sub(r, mul(z, dot(r, z)));
            match surface {
                Surface::Cone { half_angle, .. } => {
                    // n ∝ ρ̂ - tan(α) z points away from the axis when the solid is inside
                    let t = det::tan(*half_angle);
                    let away = sub(radial, mul(z, t * norm(radial)));
                    dot(n, away) > 0.0
                }
                _ => dot(n, radial) > 0.0,
            }
        }
        _ => false,
    }
}

/// Whether the angle between two faces along an edge on `curve` stays the same all along it:
/// a line on planes, on cylinders it runs along and cones whose apex it passes through; a circle
/// on planes square to its axis, and on cylinders, cones, spheres and tori about that axis.
#[must_use]
pub fn edge_turn_constant(curve: &Curve, faces: [&Surface; 2]) -> bool {
    match curve {
        Curve::Line { start, end } => {
            let Some(d) = unit(sub(*end, *start)) else {
                return false;
            };
            faces.iter().all(|s| match s {
                Surface::Plane { .. } | Surface::PlaneThrough { .. } => true,
                Surface::Cylinder { frame, .. } => norm(cross(d, z_of(frame))) <= 1e-9,
                Surface::Cone {
                    frame,
                    radius_at_origin,
                    half_angle,
                } => {
                    let apex = sub(
                        frame.origin,
                        mul(z_of(frame), radius_at_origin / det::tan(*half_angle)),
                    );
                    let off = sub(apex, *start);
                    norm(cross(off, d)) <= 1e-9 * (1.0 + norm(off))
                }
                _ => false,
            })
        }
        Curve::Circle { frame, .. } => {
            let c = frame.origin;
            let a = z_of(frame);
            let on_axis = |p: V| {
                let r = sub(p, c);
                norm(cross(r, a)) <= 1e-9 * (1.0 + norm(r))
            };
            faces.iter().all(|s| match s {
                Surface::Plane { u_axis, v_axis, .. } => {
                    unit(cross(*u_axis, *v_axis)).is_some_and(|n| norm(cross(n, a)) <= 1e-9)
                }
                Surface::Sphere { frame: f, .. } => on_axis(f.origin),
                Surface::Cylinder { frame: f, .. }
                | Surface::Cone { frame: f, .. }
                | Surface::Torus { frame: f, .. } => {
                    on_axis(f.origin) && norm(cross(z_of(f), a)) <= 1e-9
                }
                _ => false,
            })
        }
        _ => false,
    }
}

/// A point on `curve` inside `interval` and the curve's derivative there.
#[must_use]
pub fn edge_point(curve: &Curve, interval: [f64; 2]) -> Option<(V, V)> {
    let eval = crate::eval::CurveEval::new(curve).ok()?;
    let t = 0.5 * (interval[0] + interval[1]);
    let (p, d) = eval.derivs(t)?;
    Some(([p.x, p.y, p.z], [d.x, d.y, d.z]))
}

/// Whether an edge whose two faces have outward unit normals `n1` and `n2` at a point where
/// the curve's derivative is `t` is convex there: the solid within the wedge of the two faces,
/// or the faces tangent. `along`: the first face's boundary, seen from outside, runs round it
/// the way `t` points.
#[must_use]
pub fn edge_convex(n1: V, n2: V, t: V, along: bool) -> bool {
    let Some(t) = unit(t) else { return false };
    let turn = dot(cross(n1, n2), t);
    if along {
        turn >= -1e-9
    } else {
        turn <= 1e-9
    }
}

/// How far a face on one of `surfaces` may bulge past its vertices: the largest radius among
/// them.
#[must_use]
pub fn bulge(surfaces: &[Surface]) -> f64 {
    surfaces
        .iter()
        .map(|s| match s {
            Surface::Cylinder { radius, .. } | Surface::Sphere { radius, .. } => *radius,
            Surface::Cone {
                radius_at_origin, ..
            } => radius_at_origin.abs(),
            Surface::Torus {
                major_radius,
                minor_radius,
                ..
            } => major_radius + minor_radius,
            _ => 0.0,
        })
        .fold(0.0, f64::max)
}

/// The points of an 8 by 8 grid inside the parameter box `domain`, row by row: where a face is
/// sampled for a point off its characteristic.
#[must_use]
pub fn grid(domain: [[f64; 2]; 2]) -> Vec<[f64; 2]> {
    const STEPS: usize = 9;
    let [[u0, u1], [v0, v1]] = domain;
    let mut out = Vec::new();
    for a in 1..STEPS {
        for c in 1..STEPS {
            let s = a as f64 / STEPS as f64;
            let t = c as f64 / STEPS as f64;
            out.push([u0 + (u1 - u0) * s, v0 + (v1 - v0) * t]);
        }
    }
    out
}

/// Which way the point at `uv` of `surface` moves under `motion`, its outward normal the
/// natural one when `outward` (otherwise reversed); `None` where the surface has no normal or no
/// point.
#[must_use]
pub fn side_at(motion: &Motion, surface: &Surface, uv: [f64; 2], outward: bool) -> Option<Side> {
    let eval = crate::eval::SurfaceEval::new(surface).ok()?;
    let (p, su, sv) = eval.derivs(uv[0], uv[1])?;
    let n = unit(cross([su.x, su.y, su.z], [sv.x, sv.y, sv.z]))?;
    let n = if outward { n } else { mul(n, -1.0) };
    Some(motion.side([p.x, p.y, p.z], n))
}

/// The plane a wall ([`wall`]) lies in when it is flat, with its axes turned so that its normal is
/// the wall's natural normal (`Su × Sv`), and a box of its parameters around the whole wall
/// (around its control net, which bounds it): a line slid, a curve slid in its own plane, a
/// curve turned in a plane square to the axis. `None` for a wall that is not flat.
#[must_use]
pub fn flat_wall(wall: &Surface, domain: [[f64; 2]; 2]) -> Option<(Surface, [[f64; 2]; 2])> {
    let points: Vec<V> = match wall {
        Surface::Spline { points, .. } => points.iter().flatten().copied().collect(),
        Surface::RationalSpline { homogeneous, .. } => homogeneous
            .iter()
            .flatten()
            .filter(|h| h[3] > 0.0)
            .map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]])
            .collect(),
        _ => return None,
    };
    let first = *points.first()?;
    let far = points
        .iter()
        .copied()
        .max_by(|a, b| norm(sub(*a, first)).total_cmp(&norm(sub(*b, first))))?;
    let u = unit(sub(far, first))?;
    let size = norm(sub(far, first));
    let off = points
        .iter()
        .copied()
        .max_by(|a, b| norm(cross(sub(*a, first), u)).total_cmp(&norm(cross(sub(*b, first), u))))?;
    let mut n = unit(cross(u, sub(off, first)))?;
    if points
        .iter()
        .any(|p| dot(sub(*p, first), n).abs() > 1e-12 * size.max(1.0))
    {
        return None;
    }
    // the wall's own normal, in the middle
    let eval = crate::eval::SurfaceEval::new(wall).ok()?;
    let (_, su, sv) = eval.derivs(
        0.5 * (domain[0][0] + domain[0][1]),
        0.5 * (domain[1][0] + domain[1][1]),
    )?;
    let natural = cross([su.x, su.y, su.z], [sv.x, sv.y, sv.z]);
    if dot(natural, n) < 0.0 {
        n = mul(n, -1.0);
    }
    let v = cross(n, u);
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in &points {
        let q = [dot(sub(*p, first), u), dot(sub(*p, first), v)];
        for ((l, h), x) in lo.iter_mut().zip(hi.iter_mut()).zip(q) {
            *l = l.min(x);
            *h = h.max(x);
        }
    }
    let pad = 1e-6 * size.max(1.0);
    Some((
        Surface::Plane {
            origin: first,
            u_axis: u,
            v_axis: v,
        },
        [[lo[0] - pad, hi[0] + pad], [lo[1] - pad, hi[1] + pad]],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: V, b: V) -> bool {
        norm(sub(a, b)) <= 1e-12 * (1.0 + norm(a))
    }

    #[test]
    fn a_turn_moves_a_point_round_its_axis() {
        let m = Motion::Turn {
            point: [1.0, 0.0, 0.0],
            axis: [0.0, 0.0, 2.0],
            angle: core::f64::consts::FRAC_PI_2,
        }
        .checked()
        .unwrap();
        assert!(close(m.at([2.0, 0.0, 3.0], 1.0), [1.0, 1.0, 3.0]));
    }

    #[test]
    fn whole_turns_and_still_motions_are_refused() {
        let turn = |angle| Motion::Turn {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle,
        };
        assert_eq!(turn(7.0).checked(), Err(Refusal::WholeTurn));
        assert_eq!(turn(0.0).checked(), Err(Refusal::Motion));
        assert_eq!(
            Motion::Slide { by: [0.0; 3] }.checked(),
            Err(Refusal::Motion)
        );
    }

    #[test]
    fn a_cylinder_slid_along_its_axis_moves_along_itself() {
        let frame = Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        };
        let s = Surface::Cylinder { frame, radius: 2.0 };
        let m = Motion::Slide {
            by: [0.0, 0.0, 5.0],
        };
        let reach = Reach {
            points: &[[0.0; 3]],
            bulge: 2.0,
        };
        assert_eq!(characteristic(&s, &m, reach), Ok(Characteristic::Along));
    }

    #[test]
    fn a_skew_turn_of_a_cylinder_is_refused() {
        let frame = Frame {
            origin: [0.0, 3.0, 0.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        };
        let s = Surface::Cylinder { frame, radius: 1.0 };
        let m = Motion::Turn {
            point: [0.0; 3],
            axis: [1.0, 0.0, 0.0],
            angle: 1.0,
        };
        let reach = Reach {
            points: &[[0.0; 3]],
            bulge: 2.0,
        };
        assert_eq!(characteristic(&s, &m, reach), Err(Refusal::SkewAxes));
    }

    /// The arc's net lies on the path: its middle evaluates onto the circle.
    #[test]
    fn a_path_runs_round_the_circle() {
        let m = Motion::Turn {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 3.0,
        };
        let Ok(Curve::RationalSpline { knots, homogeneous }) = path(&m, [2.0, 0.0, 1.0], 1e-9)
        else {
            panic!("no arc")
        };
        assert_eq!(knots.first(), Some(&0.0));
        assert_eq!(knots.last(), Some(&1.0));
        let last = homogeneous.last().unwrap();
        assert!(close(
            [last[0], last[1], last[2]],
            turn([0.0; 3], [0.0, 0.0, 1.0], 3.0, [2.0, 0.0, 1.0])
        ));
    }
}

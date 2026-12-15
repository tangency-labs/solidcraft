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
    /// A screw: a turn by `angle` radians, right-handed about the line through `point` along
    /// `axis`, and with it a rise of `rise` along the axis, both at a steady rate (`angle` may
    /// make several turns).
    Screw {
        /// A point on the axis.
        point: [f64; 3],
        /// The axis (any length but none).
        axis: [f64; 3],
        /// The turn, radians, positive.
        angle: f64,
        /// The rise along the axis over the whole motion.
        rise: f64,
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
    /// A cone or torus screwed about an axis parallel to its own but off it, a surface of
    /// revolution screwed about an axis not parallel to its own: its characteristic is no line
    /// or circle.
    ScrewOffAxis,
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
            Refusal::ScrewOffAxis => {
                "swept volume: a cylinder, cone or torus screwed about an axis other than its own has no exact characteristic yet"
            }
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

/// The most turns a screw makes.
pub const MAX_SCREW_TURNS: f64 = 100.0;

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
            Motion::Screw {
                point,
                axis,
                angle,
                rise,
            } => {
                if !finite(point) || !angle.is_finite() || angle <= 0.0 || !rise.is_finite() {
                    return Err(Refusal::Motion);
                }
                if angle > MAX_SCREW_TURNS * 2.0 * core::f64::consts::PI {
                    return Err(Refusal::Motion);
                }
                if rise == 0.0 {
                    return Motion::Turn { point, axis, angle }.checked();
                }
                let axis = unit(axis).ok_or(Refusal::Motion)?;
                Ok(Motion::Screw {
                    point,
                    axis,
                    angle,
                    rise,
                })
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
            Motion::Screw {
                point,
                axis,
                angle,
                rise,
            } => add(mul(cross(axis, sub(p, point)), angle), mul(axis, rise)),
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

    /// The motion's end as an affine matrix in the row form a body's transform takes: rows 0-2
    /// the images of x, y and z, row 3 the move of the origin (`p' = p·A + t`).
    #[must_use]
    pub fn end_matrix(&self) -> [[f64; 4]; 4] {
        let o = self.at([0.0; 3], 1.0);
        let row = |e: V| {
            let q = sub(self.at(e, 1.0), o);
            [q[0], q[1], q[2], 0.0]
        };
        [
            row([1.0, 0.0, 0.0]),
            row([0.0, 1.0, 0.0]),
            row([0.0, 0.0, 1.0]),
            [o[0], o[1], o[2], 1.0],
        ]
    }

    /// How far the motion's end moves `p`: `at(p, 1) - p`.
    #[must_use]
    pub fn shift(&self, p: V) -> V {
        sub(self.at(p, 1.0), p)
    }

    /// `p` moved by the fraction `t` of the motion.
    #[must_use]
    pub fn at(&self, p: V, t: f64) -> V {
        match *self {
            Motion::Slide { by } => add(p, mul(by, t)),
            Motion::Turn { point, axis, angle } => turn(point, axis, angle * t, p),
            Motion::Screw {
                point,
                axis,
                angle,
                rise,
            } => add(turn(point, axis, angle * t, p), mul(axis, rise * t)),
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
        Motion::Screw {
            point,
            axis,
            angle,
            rise,
        } => screw_characteristic(surface, *point, *axis, rise / angle, reach),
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

/// The characteristic under a screw about the line through `c` along the unit `a`, rising
/// `lead` per radian: `n · v = n · (a × (x - c)) + lead n · a` (scaled by the angle).
fn screw_characteristic(
    s: &Surface,
    c: V,
    a: V,
    lead: f64,
    reach: Reach<'_>,
) -> Result<Characteristic, Refusal> {
    // a plane of unit normal n: (n × a) · (x - c) = -lead (n · a), a plane square to n × a
    let plane = |n: V| -> Result<Characteristic, Refusal> {
        let n = unit(n).ok_or(Refusal::SurfaceKind)?;
        let m = cross(n, a);
        let len = norm(m);
        if len <= SMALL {
            return Ok(Characteristic::None);
        }
        let m = mul(m, 1.0 / len);
        let offset = -lead * dot(n, a) / len;
        Ok(Characteristic::Cut(vec![plane_tool(
            add(c, mul(m, offset)),
            m,
            reach,
        )]))
    };
    match s {
        Surface::Plane { u_axis, v_axis, .. } => plane(cross(*u_axis, *v_axis)),
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => plane(cross(sub(*u_point, *origin), sub(*v_point, *origin))),
        Surface::Sphere { frame, .. } => {
            // (x - o) · (a × (o - c) + lead a) = 0: the plane through the centre
            let o = frame.origin;
            let normal = add(cross(a, sub(o, c)), mul(a, lead));
            let normal = unit(normal).ok_or(Refusal::Motion)?;
            Ok(Characteristic::Cut(vec![plane_tool(o, normal, reach)]))
        }
        Surface::Cylinder { frame, .. }
        | Surface::Cone { frame, .. }
        | Surface::Torus { frame, .. } => {
            let o = frame.origin;
            let e = z_of(frame);
            if norm(cross(a, e)) > SMALL {
                return Err(Refusal::ScrewOffAxis);
            }
            let oc = sub(o, c);
            let w = sub(oc, mul(e, dot(oc, e)));
            let coaxial = norm(w) <= SMALL * norm(oc).max(1.0);
            match (s, coaxial) {
                // the screw slides it along itself
                (Surface::Cylinder { .. }, true) => Ok(Characteristic::Along),
                // n · a is the same all round, and n · (a × r) is nought
                (Surface::Cone { .. }, true) => Ok(Characteristic::None),
                // n · v = lead sin w: the equators
                (Surface::Torus { .. }, true) => {
                    Ok(Characteristic::Cut(vec![plane_tool(o, e, reach)]))
                }
                // n · a = 0: as turned, the meridians in the plane of both axes
                (Surface::Cylinder { .. }, false) => {
                    let normal = unit(cross(e, w)).ok_or(Refusal::Motion)?;
                    Ok(Characteristic::Cut(vec![plane_tool(o, normal, reach)]))
                }
                _ => Err(Refusal::ScrewOffAxis),
            }
        }
        _ => Err(Refusal::SurfaceKind),
    }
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
    helix(point, axis, angle, 0.0, quarter_turns(angle), p)
}

/// The pieces of at most a quarter turn each that `angle` takes.
fn quarter_turns(angle: f64) -> usize {
    (angle / (core::f64::consts::FRAC_PI_2) - 1e-9)
        .ceil()
        .max(1.0) as usize
}

/// The most pieces a screw's paths are cut into.
pub const MAX_SCREW_PIECES: usize = 40_000;

/// How many equal pieces a screw's paths take so that each piece's rational quadratic lift (the
/// screw sweep's, [`super::screw`]) strays at most `fit` (the body's tolerance) along the axis
/// from the true helix (the stray is odd about each piece's middle, so a volume it bounds
/// barely moves):
/// at least one per quarter turn.
///
/// # Errors
/// [`Refusal::Motion`] past [`MAX_SCREW_PIECES`].
fn screw_pieces(angle: f64, rise: f64, fit: f64) -> Result<usize, Refusal> {
    let lead = (rise / angle).abs();
    let mut pieces = quarter_turns(angle);
    while lead * super::screw::lift_error(0.5 * angle / pieces as f64) > fit {
        pieces = (pieces as f64 * 1.25).ceil() as usize;
        if pieces > MAX_SCREW_PIECES {
            return Err(Refusal::Motion);
        }
    }
    Ok(pieces)
}

/// The rational path a screw (a turn by `angle` with a rise of `rise`) carries `p` along, in
/// `pieces` equal pieces, as homogeneous control points, with the knots over `[0, 1]`: each
/// piece the exact rational quadratic arc of the turn, its three points lifted by the rise at
/// their angles, so the path keeps the exact distance from the axis and angle and strays only
/// in its rise ([`super::screw::lift_error`]).
fn helix(
    point: V,
    axis: V,
    angle: f64,
    rise: f64,
    pieces: usize,
    p: V,
) -> (Vec<f64>, Vec<[f64; 4]>) {
    let step = angle / pieces as f64;
    let w = det::cos(step / 2.0);
    let lift = |a: f64| mul(axis, rise * a / angle);
    let foot = add(point, mul(axis, dot(axis, sub(p, point))));
    let mut knots = vec![0.0, 0.0, 0.0];
    let mut net = Vec::new();
    for k in 0..pieces {
        let a0 = step * k as f64;
        let am = step * (k as f64 + 0.5);
        let start = add(turn(point, axis, a0, p), lift(a0));
        let mid_on = turn(point, axis, am, p);
        let mid = add(add(foot, mul(sub(mid_on, foot), 1.0 / w)), lift(am));
        net.push([start[0], start[1], start[2], 1.0]);
        net.push([mid[0] * w, mid[1] * w, mid[2] * w, w]);
        if k + 1 < pieces {
            let t = (k + 1) as f64 / pieces as f64;
            knots.push(t);
            knots.push(t);
        }
    }
    let end = add(turn(point, axis, angle, p), lift(angle));
    net.push([end[0], end[1], end[2], 1.0]);
    knots.extend([1.0, 1.0, 1.0]);
    (knots, net)
}

/// The path of `p` under `motion` (checked), on `[0, 1]`: a line for a slide, a rational arc
/// for a turn, a rational path within `fit` (the body's tolerance) of the helix for a
/// screw.
///
/// # Errors
/// [`Refusal::OnAxis`] for a point a turn does not move; [`Refusal::Motion`] for a screw past
/// [`MAX_SCREW_PIECES`].
pub fn path(motion: &Motion, p: V, tolerance: f64, fit: f64) -> Result<Curve, Refusal> {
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
        Motion::Screw {
            point,
            axis,
            angle,
            rise,
        } => {
            let pieces = screw_pieces(angle, rise, fit)?;
            let (knots, homogeneous) = helix(point, axis, angle, rise, pieces, p);
            Ok(Curve::RationalSpline { knots, homogeneous })
        }
    }
}

/// The wall `curve` (over `interval`, in its own parameter) sweeps under `motion` (checked):
/// `u` the curve's parameter, `v` the motion's in `[0, 1]`, so that `v = 0` is the curve, `v =
/// 1` its image at the motion's end, and each `u = const` the path ([`path`]) of that point.
/// A screw's wall is within `fit` (the body's tolerance) of the true helical sweep, exactly as far from the axis and at
/// the angle; the others are exact.
///
/// # Errors
/// [`Refusal::CurveKind`] for a curve with no NURBS here; those of [`path`].
pub fn wall(
    motion: &Motion,
    curve: &Curve,
    interval: [f64; 2],
    fit: f64,
) -> Result<Surface, Refusal> {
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
        Motion::Turn { .. } | Motion::Screw { .. } => {
            let (point, axis, angle, rise) = match *motion {
                Motion::Screw {
                    point,
                    axis,
                    angle,
                    rise,
                } => (point, axis, angle, rise),
                Motion::Turn { point, axis, angle } => (point, axis, angle, 0.0),
                Motion::Slide { .. } => return Err(Refusal::Motion),
            };
            let pieces = if rise == 0.0 {
                quarter_turns(angle)
            } else {
                screw_pieces(angle, rise, fit)?
            };
            let mut v_knots = Vec::new();
            let mut homogeneous = Vec::new();
            for h in &net {
                let w = h[3];
                let p = [h[0] / w, h[1] / w, h[2] / w];
                let (knots, ring) = helix(point, axis, angle, rise, pieces, p);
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

/// The angle, in degrees, under which a wall's corner counts as running along the motion
/// ([`runs_along_at_an_end`]): twice the kernel check's own flat-corner angle (0.5°), so a wall
/// whose corner is near it is never built on that corner.
const ALONG_DEGREES: f64 = 1.0;

/// Whether `curve` (over `interval`) runs within [`ALONG_DEGREES`] of the motion's direction at
/// either end: there the wall [`wall`] builds has its partial derivatives in `u` (along the
/// curve) and in `v` (along the motion) almost parallel at its corners. The wall itself is
/// regular there (a screwed circle's ramp turns upright and meets the neighbouring wall
/// tangentially, at the angle `atan(lead / ρ)` to the curve); only its parameters are close to
/// folding at the corner. Such a wall is built on its curve continued past both ends
/// ([`continued`]), its face trimmed to the edge as before.
#[must_use]
pub fn runs_along_at_an_end(motion: &Motion, curve: &Curve, interval: [f64; 2]) -> bool {
    let Ok(eval) = crate::eval::curve::CurveEval::new(curve) else {
        return false;
    };
    let sine = det::sin(ALONG_DEGREES * core::f64::consts::PI / 180.0);
    interval.iter().any(|&t| {
        let Some((p, d)) = eval.derivs(t) else {
            return false;
        };
        let (p, d) = ([p.x, p.y, p.z], [d.x, d.y, d.z]);
        let v = motion.velocity(p);
        let (nd, nv) = (norm(d), norm(v));
        nd > 0.0 && nv > 0.0 && norm(cross(d, v)) <= sine * nd * nv
    })
}

/// How far past each end [`continued`] carries a curve: this share of its end piece's span.
const CONTINUED_BY: f64 = 0.05;

/// `f` on the matching coordinates of two homogeneous points.
fn mix4(a: [f64; 4], b: [f64; 4], f: impl Fn(f64, f64) -> f64) -> [f64; 4] {
    let ([a0, a1, a2, a3], [b0, b1, b2, b3]) = (a, b);
    [f(a0, b0), f(a1, b1), f(a2, b2), f(a3, b3)]
}

/// Bézier pieces with their knot spans: each span and its homogeneous control points.
type Pieces = Vec<([f64; 2], Vec<[f64; 4]>)>;

/// De Casteljau's split of the homogeneous Bézier `net` at `s` (any real `s`): the nets over
/// `[0, s]` and `[s, 1]`, so `s` past `[0, 1]` continues the curve's own polynomial.
fn bezier_split(net: &[[f64; 4]], s: f64) -> (Vec<[f64; 4]>, Vec<[f64; 4]>) {
    let mut level = net.to_vec();
    let mut left: Vec<[f64; 4]> = level.first().copied().into_iter().collect();
    let mut right: Vec<[f64; 4]> = level.last().copied().into_iter().collect();
    while level.len() > 1 {
        level = level
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some(mix4(*a, *b, |p, q| p + (q - p) * s)),
                _ => None,
            })
            .collect();
        left.extend(level.first().copied());
        right.extend(level.last().copied());
    }
    right.reverse();
    (left, right)
}

/// The Bézier pieces of a clamped NURBS of degree `p` (homogeneous points) with their knot
/// spans, by knot insertion [The NURBS Book, A5.6]. `None` for a knot vector that is not
/// clamped or does not match the points.
fn bezier_pieces(p: usize, knots: &[f64], pts: &[[f64; 4]]) -> Option<Pieces> {
    let kn = |i: usize| knots.get(i).copied();
    let m = knots.len().checked_sub(1)?;
    if p == 0 || knots.len() != pts.len() + p + 1 || pts.len() <= p {
        return None;
    }
    let (first, last) = (kn(0)?, kn(m)?);
    if (0..=p).any(|i| kn(i) != Some(first) || kn(m - i) != Some(last)) || first >= last {
        return None;
    }
    let mix = |alpha: f64, x: [f64; 4], y: [f64; 4]| -> [f64; 4] {
        mix4(x, y, |p, q| alpha * p + (1.0 - alpha) * q)
    };
    let mut pieces = Vec::new();
    let mut q: Vec<[f64; 4]> = pts.get(..=p)?.to_vec();
    let (mut a, mut b) = (p, p + 1);
    while b < m {
        let i = b;
        while b < m && kn(b + 1) == kn(b) {
            b += 1;
        }
        let mult = b - i + 1;
        let mut next = vec![[0.0; 4]; p + 1];
        if mult < p {
            let numer = kn(b)? - kn(a)?;
            let mut alphas = vec![0.0; p + 1];
            for j in (mult + 1..=p).rev() {
                *alphas.get_mut(j - mult - 1)? = numer / (kn(a + j)? - kn(a)?);
            }
            let r = p - mult;
            for j in 1..=r {
                let (save, s) = (r - j, mult + j);
                for k in (s..=p).rev() {
                    let alpha = *alphas.get(k - s)?;
                    *q.get_mut(k)? = mix(alpha, *q.get(k)?, *q.get(k - 1)?);
                }
                *next.get_mut(save)? = *q.get(p)?;
            }
        }
        pieces.push(([kn(a)?, kn(b)?], std::mem::take(&mut q)));
        if b < m {
            for k in p - mult.min(p)..=p {
                *next.get_mut(k)? = *pts.get(b - p + k)?;
            }
            q = next;
            a = b;
            b += 1;
        }
    }
    Some(pieces)
}

/// `curve` over `interval` continued past both ends by [`CONTINUED_BY`] of its end pieces'
/// spans, in the same parameter: its NURBS ([`nurbs_of`]) cut into Bézier pieces, the first and
/// last carried on by their own polynomials (a circle's arc stays on the circle, a line on the
/// line), every weight kept positive. The curve over `interval` is unchanged; only its carrier
/// reaches further.
///
/// # Errors
/// [`Refusal::CurveKind`] for a curve with no NURBS here, or one whose continuation would take a
/// weight to zero.
pub fn continued(curve: &Curve, interval: [f64; 2]) -> Result<Curve, Refusal> {
    let (knots, net) = nurbs_of(curve, interval)?;
    let p = knots
        .len()
        .checked_sub(net.len() + 1)
        .ok_or(Refusal::CurveKind)?;
    let mut pieces = bezier_pieces(p, &knots, &net).ok_or(Refusal::CurveKind)?;
    let count = pieces.len();
    if let Some(([a, b], first)) = pieces.first_mut() {
        let s = -CONTINUED_BY;
        let (_, ahead) = bezier_split(first, s);
        *first = ahead;
        *a -= CONTINUED_BY * (*b - *a);
    }
    if let Some(([a, b], last)) = pieces.last_mut() {
        // a single piece was moved back already: its span now starts earlier, so its own end
        // is at the share of its original span past 1
        let span = if count == 1 {
            (*b - *a) / (1.0 + CONTINUED_BY)
        } else {
            *b - *a
        };
        let s = 1.0 + CONTINUED_BY * span / (*b - *a);
        let (behind, _) = bezier_split(last, s);
        *last = behind;
        *b += CONTINUED_BY * span;
    }
    let mut out_knots = Vec::new();
    let mut out_net: Vec<[f64; 4]> = Vec::new();
    for (i, ([a, b], piece)) in pieces.iter().enumerate() {
        if i == 0 {
            out_knots.extend(std::iter::repeat_n(*a, p + 1));
            out_net.extend(piece.iter().copied());
        } else {
            out_net.extend(piece.iter().skip(1).copied());
        }
        let times = if i + 1 == count { p + 1 } else { p };
        out_knots.extend(std::iter::repeat_n(*b, times));
    }
    if out_net.iter().any(|h| h[3].is_nan() || h[3] <= 0.0) {
        return Err(Refusal::CurveKind);
    }
    let rational = out_net.iter().any(|h| h[3] != 1.0);
    Ok(if rational {
        Curve::RationalSpline {
            knots: out_knots,
            homogeneous: out_net,
        }
    } else {
        Curve::Spline {
            knots: out_knots,
            points: out_net.iter().map(|h| [h[0], h[1], h[2]]).collect(),
        }
    })
}

/// The curve a wall on `curve` (over `interval`) is built on: the curve [`continued`] past its
/// ends where it runs along the motion at one ([`runs_along_at_an_end`]), so that the wall's
/// parameter corner is not there; otherwise, or where it cannot be continued (a spline not
/// clamped, a weight that would not stay positive), the curve itself, as before. Never a
/// refusal of its own.
#[must_use]
pub fn wall_carrier(motion: &Motion, curve: &Curve, interval: [f64; 2]) -> Curve {
    if runs_along_at_an_end(motion, curve, interval) {
        if let Ok(longer) = continued(curve, interval) {
            return longer;
        }
    }
    curve.clone()
}

/// The procedural sweep definition data for a screw wall produced by [`wall`].
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct ScrewWallSpec {
    /// The profile curve in its NURBS form (non-rational or rational 3D spline).
    pub profile: Curve,
    /// A point on the screw axis.
    pub origin: [f64; 3],
    /// The unit screw axis.
    pub axis: [f64; 3],
    /// Signed rise per full turn (right-handed about `axis`).
    pub pitch: f64,
    /// Turn stations across the spans, in radians, strictly ascending.
    pub stations: Vec<f64>,
    /// Each span's half angle, in radians.
    pub half_angles: Vec<f64>,
    /// Total turn angle, in radians (`v` in `[0, 1]` maps to `t = angle * v`).
    pub angle: f64,
}

/// The procedural definition matching the screw wall [`wall`] builds for `curve` over `interval`
/// under a `Motion::Screw`; `None` for any other or invalid motion, coarse span, or curve failure.
#[must_use]
pub fn screw_wall_spec(
    motion: &Motion,
    curve: &Curve,
    interval: [f64; 2],
    fit: f64,
) -> Option<ScrewWallSpec> {
    if !(fit > 0.0 && fit.is_finite()) {
        return None;
    }
    let Motion::Screw {
        point,
        axis,
        angle,
        rise,
    } = motion.checked().ok()?
    else {
        return None;
    };
    let (u_knots, net) = nurbs_of(curve, interval).ok()?;
    let pieces = screw_pieces(angle, rise, fit).ok()?;
    let half = 0.5 * angle / pieces as f64;
    if pieces == 0
        || pieces > MAX_SCREW_PIECES
        || !(half > 0.0 && half <= core::f64::consts::TAU / 16.0)
    {
        return None;
    }
    let profile = if matches!(curve, Curve::RationalSpline { .. }) {
        Curve::RationalSpline {
            knots: u_knots,
            homogeneous: net,
        }
    } else {
        Curve::Spline {
            knots: u_knots,
            points: net.into_iter().map(|h| [h[0], h[1], h[2]]).collect(),
        }
    };
    let pitch = rise * core::f64::consts::TAU / angle;
    if !(pitch.is_finite() && pitch != 0.0) {
        return None;
    }
    Some(ScrewWallSpec {
        profile,
        origin: point,
        axis,
        pitch,
        // the last station is the whole turn, as the net's last knot, never a rounding short of it
        stations: (0..=pieces)
            .map(|k| {
                if k == pieces {
                    angle
                } else {
                    angle * k as f64 / pieces as f64
                }
            })
            .collect(),
        half_angles: vec![half; pieces],
        angle,
    })
}

/// Whether every path of the motion meets one face of `surface`, as [`characteristic`] cuts it,
/// at most twice, once leaving and once entering: then the face's prism (everything the face
/// passes through) is embedded, a solid of its own. A line meets a plane, cylinder, cone or
/// sphere at most twice, and a slid torus piece (cut at its characteristic, along or square to
/// its axis) once; a circle about a turn's axis meets a plane or sphere at most twice, and a
/// cylinder, cone or torus piece about a parallel axis, or a cylinder or cone half about an
/// axis that meets its own (each slice square to the turn's axis a conic, symmetric about the
/// plane of both axes), at most twice.
///
/// Under a screw (rising `pitch` a turn), a helix crosses a plane square to the axis once; a
/// plane along the axis, or a cylinder about a parallel axis, twice a turn, its two leaving
/// crossings a whole turn and so `pitch` apart along the axis: at most once on a face shorter
/// than that along the axis (`edges`, the face's boundary, bound it), or in less than a turn; a
/// leaning plane once wherever the rise outruns the turn (`lead |n · a| > ρ |n × a|` out to the
/// face's farthest point); a coaxial cone or torus half once.
#[must_use]
pub fn prism_embeds(surface: &Surface, motion: &Motion, edges: &[Curve]) -> bool {
    if let Motion::Screw {
        point,
        axis,
        angle,
        rise,
    } = *motion
    {
        return screw_prism_embeds(surface, point, axis, angle, rise, edges);
    }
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

/// The control points of `curves` (each a bound of its curve: the curve lies in their hull).
fn hull_points(curves: &[Curve]) -> Vec<V> {
    let mut out = Vec::new();
    for c in curves {
        match c {
            Curve::Line { start, end } => out.extend([*start, *end]),
            Curve::Polyline { points } | Curve::Spline { points, .. } => out.extend(points),
            Curve::RationalSpline { homogeneous, .. } => out.extend(
                homogeneous
                    .iter()
                    .filter(|h| h[3] > 0.0)
                    .map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]),
            ),
            Curve::Circle { frame, radius } => {
                let r = *radius;
                for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                    out.push(add(
                        frame.origin,
                        add(mul(frame.x_axis, sx * r), mul(frame.y_axis, sy * r)),
                    ));
                }
            }
            Curve::Ellipse { frame, radii } => {
                for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                    out.push(add(
                        frame.origin,
                        add(
                            mul(frame.x_axis, sx * radii[0]),
                            mul(frame.y_axis, sy * radii[1]),
                        ),
                    ));
                }
            }
            Curve::SurfaceIntersection { .. } => {}
        }
    }
    out
}

/// [`prism_embeds`] under a screw.
fn screw_prism_embeds(s: &Surface, c: V, a: V, angle: f64, rise: f64, edges: &[Curve]) -> bool {
    let points = hull_points(edges);
    if points.is_empty() {
        return false;
    }
    let along = |p: &V| dot(sub(*p, c), a);
    let lo = points.iter().map(along).fold(f64::INFINITY, f64::min);
    let hi = points.iter().map(along).fold(f64::NEG_INFINITY, f64::max);
    let reach = points
        .iter()
        .map(|p| norm(cross(sub(*p, c), a)))
        .fold(0.0, f64::max);
    let lead = (rise / angle).abs();
    let pitch = lead * 2.0 * core::f64::consts::PI;
    let short = angle < 2.0 * core::f64::consts::PI || hi - lo < pitch;
    let plane = |n: V| {
        let Some(n) = unit(n) else { return false };
        let na = dot(n, a).abs();
        let np = norm(cross(n, a));
        if np <= SMALL {
            true
        } else if na <= SMALL {
            short
        } else {
            lead * na > np * reach
        }
    };
    match s {
        Surface::Plane { u_axis, v_axis, .. } => plane(cross(*u_axis, *v_axis)),
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => plane(cross(sub(*u_point, *origin), sub(*v_point, *origin))),
        Surface::Cylinder { frame, .. }
        | Surface::Cone { frame, .. }
        | Surface::Torus { frame, .. } => {
            let e = z_of(frame);
            if norm(cross(a, e)) > SMALL {
                return false;
            }
            let oc = sub(frame.origin, c);
            let coaxial = norm(sub(oc, mul(a, dot(oc, a)))) <= SMALL * norm(oc).max(1.0);
            match s {
                Surface::Cylinder { .. } => coaxial || short,
                _ => coaxial,
            }
        }
        _ => false,
    }
}

/// Whether a solid with faces on `surfaces` is a solid of revolution about one line parallel to
/// `axis`: planes square to it, and cylinders, cones, spheres and tori about a common line along
/// it. Such a solid slid without turning round an arc about a line along `axis` (its own line
/// carried round the arc) fills, at every instant, the same set as the solid turned about the
/// arc's centre: the turn differs from the slide only by a turn about its own line, which leaves
/// it as it is. So its swept volume along the arc is its swept volume under that turn.
///
/// Returns a point on that line, or `None` when the solid is not such a solid of revolution.
#[must_use]
pub fn slides_round_as_turned(surfaces: &[Surface], axis: V) -> Option<V> {
    let a = unit(axis)?;
    let mut line: Option<(V, V)> = None;
    for s in surfaces {
        let ok = match s {
            Surface::Plane { u_axis, v_axis, .. } => {
                unit(cross(*u_axis, *v_axis)).is_some_and(|n| norm(cross(n, a)) <= 1e-9)
            }
            Surface::Cylinder { frame, .. }
            | Surface::Cone { frame, .. }
            | Surface::Torus { frame, .. }
            | Surface::Sphere { frame, .. } => {
                let own = z_of(frame);
                if !matches!(s, Surface::Sphere { .. }) && norm(cross(own, a)) > 1e-9 {
                    false
                } else {
                    match line {
                        None => {
                            line = Some((frame.origin, a));
                            true
                        }
                        Some((o, d)) => {
                            let r = sub(frame.origin, o);
                            norm(cross(r, d)) <= 1e-9 * (1.0 + norm(r))
                        }
                    }
                }
            }
            _ => false,
        };
        if !ok {
            return None;
        }
    }
    line.map(|(o, _)| o)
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
        let Ok(Curve::RationalSpline { knots, homogeneous }) =
            path(&m, [2.0, 0.0, 1.0], 1e-9, 1e-9)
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

    /// A screw's path ends where the motion puts the point, and its middle keeps the point's
    /// distance from the axis.
    #[test]
    fn a_screw_path_ends_where_the_motion_does() {
        let m = Motion::Screw {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 9.0,
            rise: 5.0,
        }
        .checked()
        .unwrap();
        let p = [3.0, 1.0, 2.0];
        let Ok(Curve::RationalSpline { homogeneous, .. }) = path(&m, p, 1e-9, 1e-7) else {
            panic!("no path")
        };
        let last = homogeneous.last().unwrap();
        assert!(close([last[0], last[1], last[2]], m.at(p, 1.0)));
        assert!(homogeneous.len() > 13, "{} points", homogeneous.len());
    }

    /// A quarter circle continued past its ends stays on the circle and keeps its own
    /// parameter inside; a screwed circle's edge at the seam runs along the turn and a radial
    /// line does not.
    #[test]
    fn a_continued_arc_stays_on_its_circle() {
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let arc = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [2.0, 0.0, 0.0, 1.0],
                [2.0 * w, 2.0 * w, 0.0, w],
                [0.0, 2.0, 0.0, 1.0],
            ],
        };
        let long = continued(&arc, [0.0, 1.0]).unwrap();
        let (short, longer) = (
            crate::eval::CurveEval::new(&arc).unwrap(),
            crate::eval::CurveEval::new(&long).unwrap(),
        );
        for t in [-0.05, -0.02, 0.0, 0.3, 0.5, 1.0, 1.03, 1.05] {
            let p = longer.point(t).unwrap();
            assert!(
                ((p.x * p.x + p.y * p.y).sqrt() - 2.0).abs() < 1e-12,
                "{t}: {p:?}"
            );
            if (0.0..=1.0).contains(&t) {
                let q = short.point(t).unwrap();
                assert!((p - q).length() < 1e-12, "{t}");
            }
        }
        let screw = Motion::Screw {
            point: [2.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            angle: 1.0,
            rise: 0.01,
        };
        // about (2, 0, 0) the arc's ends move square to the radius from there, not along the
        // arc; about the arc's own centre they move along it
        assert!(!runs_along_at_an_end(&screw, &arc, [0.0, 1.0]));
        let about_centre = Motion::Screw {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 1.0,
            rise: 0.01,
        };
        assert!(runs_along_at_an_end(&about_centre, &arc, [0.0, 1.0]));
    }

    /// A curve that runs along the motion but cannot be continued (its continuation would take
    /// a weight below zero) keeps its own curve for the wall: the continuation never adds a
    /// refusal.
    #[test]
    fn a_curve_that_cannot_be_continued_is_kept_as_it_is() {
        // a rational quadratic from (0, 2, 0) along +x with a heavy middle weight: its weight
        // function 1 - 2u(1 - u)(w - 1) goes below zero just before u = 0
        let heavy = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [0.0, 2.0, 0.0, 1.0],
                [20.0, 40.0, 0.0, 20.0],
                [2.0, 3.0, 0.0, 1.0],
            ],
        };
        assert_eq!(continued(&heavy, [0.0, 1.0]), Err(Refusal::CurveKind));
        // a turn about z moves (0, 2, 0) along -x: the curve runs along the motion there
        let turn = Motion::Screw {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 1.0,
            rise: 0.01,
        };
        assert!(runs_along_at_an_end(&turn, &heavy, [0.0, 1.0]));
        assert_eq!(wall_carrier(&turn, &heavy, [0.0, 1.0]), heavy);
        // a clamped arc about the turn's own centre is continued
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let arc = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [2.0, 0.0, 0.0, 1.0],
                [2.0 * w, 2.0 * w, 0.0, w],
                [0.0, 2.0, 0.0, 1.0],
            ],
        };
        assert_eq!(
            wall_carrier(&turn, &arc, [0.0, 1.0]),
            continued(&arc, [0.0, 1.0]).unwrap()
        );
    }

    /// A plane along the axis screwed: its characteristic plane is the turn's, moved off the
    /// axis by the lead; a cone off the screw's axis is refused.
    #[test]
    fn a_screw_cuts_a_plane_and_refuses_an_offset_cone() {
        let m = Motion::Screw {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 1.0,
            rise: 2.0,
        };
        let reach = Reach {
            points: &[[0.0; 3]],
            bulge: 1.0,
        };
        // the plane x + z = 0: n · v = (n × a) · x + 2 n · a = 0, n × a = (0, -1, 0)/√2
        let plane = Surface::Plane {
            origin: [0.0; 3],
            u_axis: [0.0, 1.0, 0.0],
            v_axis: [1.0, 0.0, -1.0],
        };
        let Ok(Characteristic::Cut(tools)) = characteristic(&plane, &m, reach) else {
            panic!("no cut")
        };
        let Some((Surface::Plane { origin, .. }, _)) = tools.first() else {
            panic!("no plane")
        };
        // -y · √2/2 ... : y = 2 (n · a) / |n × a| · ... the tool passes through y = ±2
        assert!((origin[1].abs() - 2.0).abs() < 1e-12, "{origin:?}");
        let cone = Surface::Cone {
            frame: Frame {
                origin: [5.0, 0.0, 0.0],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius_at_origin: 1.0,
            half_angle: 0.3,
        };
        assert_eq!(characteristic(&cone, &m, reach), Err(Refusal::ScrewOffAxis));
    }
}

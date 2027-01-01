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
//! cylinder sections given here, and a B-spline wall ruled along a slide moves along itself; a
//! wall is the edge's NURBS carried by the motion (a ruled surface for a slide, a rational
//! surface of revolution for a turn), and a path a line or a rational arc. A face or motion with
//! no exact characteristic here is refused by name ([`Refusal`]); nothing is approximated.
//!
//! The assembly of the shell from a body's faces is `solidcore-ops`' `swept_volume`.
//!
//! Upstream: none (not in SMLib).
//!
//! Deviations: no upstream counterpart.

mod arrange;
mod certify;
pub mod moves;
pub mod one_sided;
pub mod planar;
pub mod shadow;
pub mod traced;
pub mod tumbled;
pub mod turned;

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
    /// The region a section sweeps in its plane: no loops put together from its boundary's curves
    /// are shown to bound it (pieces of it meet tangentially, or are shorter than the joining
    /// tolerance).
    Region,
    /// A body that is not a closed convex polyhedron, where only one is swept under a general
    /// motion.
    NotConvex,
    /// A corner on its face's characteristic at the motion's start or end, touching it without
    /// crossing, or two corners of one face crossing it at once: a doubt, refused.
    Grazing,
    /// A flat face whose characteristic bends one way along part of it and the other along the
    /// rest: its sheet has a cusp.
    Cusp,
    /// An envelope not proved to be the swept volume's boundary, as where a body comes back
    /// through where it has been.
    Unproved,
    /// A section given in a plane whose axes are not finite unit vectors square to each other,
    /// a corner that is not finite, or a tolerance that is not finite and positive.
    Section,
    /// A motion that does not keep the plane of the section it moves on itself.
    OutOfPlane,
    /// A path or an envelope that no curve fits within the tolerance.
    Fit,
    /// A path to carry a frame along that is no curve: malformed, or a weight not above zero.
    Path,
    /// A path that leaves the plane square to the frame's z axis.
    PathOutOfPlane,
    /// A path whose tangent vanishes somewhere (a cusp), or is not shown not to: the frame has no
    /// direction there.
    PathStops,
    /// A path with a gap or a corner: the frame would jump there.
    PathCorner,
    /// A motion that turns further than the most intervals it is cut into can follow.
    TurnsTooMuch,
    /// A section, its motion or its plane so far from the origin that rounding hides what is no
    /// smaller than the tolerance.
    FarFromOrigin,
    /// The caller's stop, asked while the region a section sweeps is built.
    Cancelled,
    /// The region a section sweeps takes more work to build and show right than is done for one.
    TooMuchWork,
}

impl Refusal {
    /// The refusal in words.
    #[must_use]
    pub fn reason(self) -> &'static str {
        match self {
            Refusal::Motion => "swept volume: the motion moves nothing or is not finite",
            Refusal::WholeTurn => "swept volume: a whole turn of this tool is not built yet; turn it less than a whole turn",
            Refusal::SurfaceKind => {
                "swept volume: a face whose surface is not a plane, cylinder, cone, sphere or torus has no exact characteristic yet"
            }
            Refusal::TorusSlidAslant => {
                "swept volume: a torus slid neither along nor square to its axis has no exact silhouette"
            }
            Refusal::SkewAxes => {
                "swept volume: a cylinder, cone or torus turned about an axis skew to its own has no exact characteristic yet"
            }
            Refusal::OnAxis => "swept volume: a tool with a corner on the axis is not turned about it yet; move the axis or the tool so that no corner lies on it",
            Refusal::CurveKind => "swept volume: an edge without a NURBS form",
            Refusal::Region => {
                "swept volume: no loops put together are shown to bound the region the section sweeps"
            }
            Refusal::NotConvex => {
                "swept volume: under a general motion only a convex polyhedron is swept yet"
            }
            Refusal::Grazing => {
                "swept volume: a corner meets its face's characteristic at the motion's end, touches it without crossing, or two corners cross it at once"
            }
            Refusal::Cusp => {
                "swept volume: a face's envelope bends both ways along one line, which is not built yet"
            }
            Refusal::Unproved => {
                "swept volume: the envelope is not proved to be the swept volume's boundary; a body that comes back through where it has been is not swept yet"
            }
            Refusal::Section => {
                "swept volume: the section's plane needs finite unit axes square to each other, finite corners and a finite positive tolerance"
            }
            Refusal::OutOfPlane => "swept volume: the motion leaves the plane of the section",
            Refusal::Fit => {
                "swept volume: a path the section's boundary runs along does not fit within the tolerance"
            }
            Refusal::Path => "swept volume: the path is not a curve with weights above zero",
            Refusal::PathOutOfPlane => {
                "swept volume: the path leaves the plane square to the frame's z axis"
            }
            Refusal::PathStops => {
                "swept volume: the path has a cusp, or a place its direction there is not shown to exist"
            }
            Refusal::PathCorner => {
                "swept volume: the path has a gap or a corner, where the frame would jump"
            }
            Refusal::TurnsTooMuch => {
                "swept volume: the motion turns further than is followed yet (some 170 turns)"
            }
            Refusal::FarFromOrigin => {
                "swept volume: the section or its motion is too far from the origin for its numbers to hold the tolerance"
            }
            Refusal::Cancelled => "swept volume: stopped by the caller",
            Refusal::TooMuchWork => {
                "swept volume: showing the region the section sweeps right takes more work than is done for one"
            }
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

/// The most half turns a motion is taken in one at a time ([`Motion::half_turns`]).
pub const MOST_PARTS: usize = 16;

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

    /// How much more the velocity is a step `e` from any point (it is affine in the point).
    #[must_use]
    pub fn velocity_change(&self, e: V) -> V {
        match *self {
            Motion::Slide { .. } => [0.0; 3],
            Motion::Turn { axis, angle, .. } | Motion::Screw { axis, angle, .. } => {
                mul(cross(axis, e), angle)
            }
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

    /// Whether this is a screw about the line through `origin` along the unit `axis`, rising
    /// `pitch` a turn, to rounding: a surface that screw sweeps then slides along itself.
    #[must_use]
    pub fn is_screw(&self, origin: V, axis: V, pitch: f64) -> bool {
        let Ok(Motion::Screw {
            point,
            axis: own,
            angle,
            rise,
        }) = self.checked()
        else {
            return false;
        };
        norm(sub(own, axis)) <= SMALL
            && norm(cross(own, sub(origin, point))) <= SMALL * (norm(origin) + norm(point))
            && (rise * core::f64::consts::TAU - pitch * angle).abs()
                <= SMALL * (pitch * angle).abs()
    }

    /// The first half of the motion; done twice, one after the other, it is the whole.
    #[must_use]
    pub fn half(&self) -> Motion {
        match *self {
            Motion::Slide { by } => Motion::Slide { by: mul(by, 0.5) },
            Motion::Turn { point, axis, angle } => Motion::Turn {
                point,
                axis,
                angle: 0.5 * angle,
            },
            Motion::Screw {
                point,
                axis,
                angle,
                rise,
            } => Motion::Screw {
                point,
                axis,
                angle: 0.5 * angle,
                rise: 0.5 * rise,
            },
        }
    }

    /// The motion taken back: from where this one ends to where it starts, along the same paths.
    #[must_use]
    pub fn back(&self) -> Motion {
        let against = |v: V| mul(v, -1.0);
        match *self {
            Motion::Slide { by } => Motion::Slide { by: against(by) },
            Motion::Turn { point, axis, angle } => Motion::Turn {
                point,
                axis: against(axis),
                angle,
            },
            Motion::Screw {
                point,
                axis,
                angle,
                rise,
            } => Motion::Screw {
                point,
                axis: against(axis),
                angle,
                rise,
            },
        }
    }

    /// The motion's end as an affine matrix in the row form a body's transform takes: rows 0-2
    /// the images of x, y and z, row 3 the move of the origin (`p' = p·A + t`).
    ///
    /// The rows are the directions turned, not differences of moved points: those round at the
    /// size of the axis's distance, and a body turned by axes that far off unit and square has
    /// circles off their own frames.
    #[must_use]
    pub fn end_matrix(&self) -> [[f64; 4]; 4] {
        let o = self.at([0.0; 3], 1.0);
        let row = |e: V| {
            let q = match *self {
                Motion::Slide { .. } => e,
                Motion::Turn { axis, angle, .. } | Motion::Screw { axis, angle, .. } => {
                    turn([0.0; 3], axis, angle, e)
                }
            };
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

    /// A turn of a whole revolution or more ([`Refusal::WholeTurn`]) as the turn of exactly one:
    /// it carries a body through the same points. `None` for any other motion.
    #[must_use]
    pub fn whole_turn(&self) -> Option<Motion> {
        let (Motion::Turn { point, axis, angle }
        | Motion::Screw {
            point,
            axis,
            angle,
            rise: 0.0,
        }) = *self
        else {
            return None;
        };
        let whole = 2.0 * core::f64::consts::PI;
        (finite(point) && angle.is_finite() && angle >= whole).then_some(())?;
        Some(Motion::Turn {
            point,
            axis: unit(axis)?,
            angle: whole,
        })
    }

    /// The motion as that many equal motions one after another, each at most a half turn: the
    /// first of them, and their count. What the motion carries a body through is the union of
    /// what each carries it through from where the one before leaves it. `None` for a slide, for
    /// a motion of a half turn or less, and for one of more than [`MOST_PARTS`] half turns.
    #[must_use]
    pub fn half_turns(&self) -> Option<(Motion, usize)> {
        let count = |angle: f64| {
            (2..=MOST_PARTS).find(|&n| angle <= n as f64 * core::f64::consts::PI * (1.0 + SMALL))
        };
        match *self {
            Motion::Slide { .. } => None,
            Motion::Turn { point, axis, angle } => {
                (angle > core::f64::consts::PI).then_some(())?;
                let n = count(angle)?;
                let part = Motion::Turn {
                    point,
                    axis,
                    angle: angle / n as f64,
                };
                Some((part, n))
            }
            Motion::Screw {
                point,
                axis,
                angle,
                rise,
            } => {
                (angle > core::f64::consts::PI).then_some(())?;
                let n = count(angle)?;
                let part = Motion::Screw {
                    point,
                    axis,
                    angle: angle / n as f64,
                    rise: rise / n as f64,
                };
                Some((part, n))
            }
        }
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
                Characteristic::Cut(vec![torus_slid_aslant(s, dn)?])
            }
        }
        s if ruled_along(s, dn) => Characteristic::Along,
        _ => return Err(Refusal::SurfaceKind),
    })
}

/// Whether a B-spline surface is a general cylinder with its lines along the unit `d`, so that a
/// slide along `d` carries it along itself: the wall an earlier slide along `d` swept
/// ([`wall`]), whatever its edge.
///
/// Read off the control net: along one parameter, every row of control points has one weight and
/// steps the same way along `d`. The derivative in that parameter is then a combination of those
/// steps, none of its coefficients negative (the basis functions of the rows, and those of the
/// degree below along them), so it runs along `d` everywhere and the normal is square to `d`. A
/// step leans off `d` by rounding alone, within the billionth of its length that
/// [`Motion::side`] takes as none.
fn ruled_along(s: &Surface, d: V) -> bool {
    let net: Vec<Vec<[f64; 4]>> = match s {
        Surface::Spline { points, .. } => points
            .iter()
            .map(|row| row.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect())
            .collect(),
        Surface::RationalSpline { homogeneous, .. } => homogeneous.clone(),
        _ => return false,
    };
    let across: Vec<Vec<[f64; 4]>> = (0..net.first().map_or(0, Vec::len))
        .map(|j| net.iter().filter_map(|row| row.get(j).copied()).collect())
        .collect();
    let steps_along = |row: &[[f64; 4]], along: V| {
        row.len() > 1
            && row.iter().zip(row.iter().skip(1)).all(|(a, b)| {
                let (wa, wb) = (a[3], b[3]);
                // (one weight exactly: rows whose weights change at another rate move the surface
                // across the slide)
                if !(wa > 0.0 && wa == wb) {
                    return false;
                }
                let step = sub(
                    [b[0] / wb, b[1] / wb, b[2] / wb],
                    [a[0] / wa, a[1] / wa, a[2] / wa],
                );
                let run = dot(step, along);
                run > 0.0 && norm(cross(step, along)) <= 1e-9 * run
            })
    };
    [net, across].iter().any(|rows| {
        !rows.is_empty()
            && [d, mul(d, -1.0)]
                .iter()
                .any(|&along| rows.iter().all(|row| steps_along(row, along)))
    })
}

/// The tool that cuts a torus slid aslant along its characteristic, exactly.
///
/// With the torus `x = Q(θ) + r n`, `Q = o + R ρ̂(θ)` its core circle and `n = cos w ρ̂ + sin w z`
/// in the meridian plane at `θ`, `n · d = 0` holds where `n` is square to `d` in that plane:
/// `n = ±m / |m|`, `m(θ) = (ρ̂ · d) z − (z · d) ρ̂`. So each meridian plane holds two points of the
/// characteristic, on the line through `Q(θ)` along `m(θ)`, at `±r / |m|`. Those lines make the
/// ruled surface `S(θ, λ) = Q(θ) + λ m(θ)`, which meets the torus exactly there and nowhere else
/// (each line lies in its own meridian half-plane and meets the tube's circle there twice). It is
/// rational: with the core circle's rational quadratic arcs `ρ̂ = P / W`,
/// `S = (W o + R P + λ ((P · d) z − (z · d) P)) / W`, linear in the arcs' homogeneous points, so its
/// net is theirs, quadratic in `θ` and linear in `λ`. The characteristic is the curve of degree
/// eight; the tool that cuts it is exact, and the kernel's intersection traces the cut as it
/// does every other.
///
/// `λ` runs over `±L`, `L = (r + R) / (2 |z · d|)`: past the characteristic (`|m| ≥ |z · d|`, so
/// `r / |m| ≤ r / |z · d| < L`), and short of the torus's axis (the line's distance from it is
/// `R − λ (z · d)`, above 0 while `|λ (z · d)| < R`), which `r < R` allows.
///
/// # Errors
/// [`Refusal::TorusSlidAslant`] for a torus with `r ≥ R` (its tube reaches its axis) or `d`
/// along or square to its axis (those have their own tools).
fn torus_slid_aslant(s: &Surface, d: V) -> Result<(Surface, [[f64; 2]; 2]), Refusal> {
    let Surface::Torus {
        frame,
        major_radius: big,
        minor_radius: small,
        ..
    } = s
    else {
        return Err(Refusal::SurfaceKind);
    };
    let (big, small) = (*big, *small);
    let z = z_of(frame);
    let dz = dot(d, z);
    if !(small > 0.0 && small < big) || dz.abs() <= SMALL || norm(sub(d, mul(z, dz))) <= SMALL {
        return Err(Refusal::TorusSlidAslant);
    }
    let reach = 0.5 * (small + big) / dz.abs();
    // the core circle's unit radius, four quarter arcs: Euclidean points and weights
    let w = core::f64::consts::FRAC_1_SQRT_2;
    let (x, y) = (frame.x_axis, frame.y_axis);
    let circle: [(f64, f64, f64); 9] = [
        (1.0, 0.0, 1.0),
        (1.0, 1.0, w),
        (0.0, 1.0, 1.0),
        (-1.0, 1.0, w),
        (-1.0, 0.0, 1.0),
        (-1.0, -1.0, w),
        (0.0, -1.0, 1.0),
        (1.0, -1.0, w),
        (1.0, 0.0, 1.0),
    ];
    let o = frame.origin;
    let homogeneous = circle
        .iter()
        .map(|&(cx, cy, weight)| {
            // P_i: the homogeneous point of the unit radius, weight × its Euclidean point
            let p = mul(add(mul(x, cx), mul(y, cy)), weight);
            let base = add(mul(o, weight), mul(p, big));
            let along = sub(mul(z, dot(p, d)), mul(p, dz));
            [-reach, reach]
                .iter()
                .map(|&l| {
                    let q = add(base, mul(along, l));
                    [q[0], q[1], q[2], weight]
                })
                .collect()
        })
        .collect();
    let u_knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0];
    Ok((
        Surface::RationalSpline {
            u_knots,
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous,
        },
        [[0.0, 4.0], [0.0, 1.0]],
    ))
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

/// Whether `p` is a point the motion (checked) leaves in place: one within `tolerance` of a
/// turn's axis. A slide or a screw leaves none.
#[must_use]
pub fn stays(motion: &Motion, p: V, tolerance: f64) -> bool {
    let Motion::Turn { point, axis, .. } = *motion else {
        return false;
    };
    let r = sub(p, point);
    norm(sub(r, mul(axis, dot(axis, r)))) <= tolerance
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
            if stays(motion, p, tolerance) {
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
pub(crate) type Pieces = Vec<([f64; 2], Vec<[f64; 4]>)>;

/// De Casteljau's split of the homogeneous Bézier `net` at `s` (any real `s`): the nets over
/// `[0, s]` and `[s, 1]`, so `s` past `[0, 1]` continues the curve's own polynomial.
pub(crate) fn bezier_split(net: &[[f64; 4]], s: f64) -> (Vec<[f64; 4]>, Vec<[f64; 4]>) {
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
pub(crate) fn bezier_pieces(p: usize, knots: &[f64], pts: &[[f64; 4]]) -> Option<Pieces> {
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

/// `surface`, with a cone of no half angle at all (zero, as an offset makes a box's rounded
/// edges; a cone of any slope stays a cone) read as
/// the cylinder it is, the same points on the same parameters; every other surface as it is.
/// A cone's characteristic and apex divide by the tangent of its half angle, so a cylinder held
/// as a cone would be refused, wrongly, as a motion that moves nothing.
#[must_use]
pub fn as_cylinder(surface: Surface) -> Surface {
    match surface {
        Surface::Cone {
            frame,
            radius_at_origin,
            half_angle,
        } if half_angle.abs() < f64::MIN_POSITIVE && radius_at_origin > 0.0 => Surface::Cylinder {
            frame,
            radius: radius_at_origin,
        },
        s => s,
    }
}

/// The line a solid of revolution with faces on `surfaces` turns about, as a point on it and its
/// unit direction: the axis of its first cylinder, cone or torus, every face then checked to turn
/// about that one line ([`slides_round_as_turned`]). `None` for a solid that is not one, or whose
/// faces are only planes and spheres (no axis of its own: a ball is carried as a ball).
#[must_use]
pub fn revolution_axis(surfaces: &[Surface]) -> Option<(V, V)> {
    let axis = surfaces.iter().find_map(|s| match s {
        Surface::Cylinder { frame, .. }
        | Surface::Cone { frame, .. }
        | Surface::Torus { frame, .. } => Some(z_of(frame)),
        _ => None,
    })?;
    let a = unit(axis)?;
    slides_round_as_turned(surfaces, a).map(|p| (p, a))
}

/// Whether a path lies in one plane square to `axis`: every one of `points` (its lines' ends, its
/// arcs' centres, its splines' control points, which hold a spline with positive weights in their
/// plane) at one height along it, and every arc about a line along it.
#[must_use]
pub fn square_to_axis(axis: V, points: &[V], arc_axes: &[V]) -> bool {
    let Some(a) = unit(axis) else {
        return false;
    };
    let Some(first) = points.first() else {
        return false;
    };
    // heights from the path's own first point, within 1e-9 of the path's extent: the same
    // answer wherever the path is placed
    let extent = points
        .iter()
        .map(|p| norm(sub(*p, *first)))
        .fold(0.0, f64::max);
    points
        .iter()
        .all(|p| dot(sub(*p, *first), a).abs() <= 1e-9 * (1.0 + extent))
        && arc_axes
            .iter()
            .all(|n| unit(*n).is_some_and(|n| norm(cross(n, a)) <= 1e-9))
}

/// The point of the line through `point` along the unit `axis` nearest `p`.
#[must_use]
pub fn axis_foot(point: V, axis: V, p: V) -> V {
    add(point, mul(axis, dot(sub(p, point), axis)))
}

/// The plane through `at` square to `tangent`, over a box past every point of `reach`: through a
/// solid of revolution's axis at `at`, square to the path it is carried along there, it cuts the
/// solid into the half behind and the half ahead, each closed by the solid's section. `None` for
/// a tangent of no length.
#[must_use]
pub fn axial_section(at: V, tangent: V, reach: Reach<'_>) -> Option<(Surface, [[f64; 2]; 2])> {
    unit(tangent).map(|n| plane_tool(at, n, reach))
}

/// Whether `surface` is a plane along `axis` (its normal square to it): on a solid of revolution
/// about `axis` cut through its axis, the section; its other planes are square to the axis.
#[must_use]
pub fn along_axis(surface: &Surface, axis: V) -> bool {
    let normal = match surface {
        Surface::Plane { u_axis, v_axis, .. } => cross(*u_axis, *v_axis),
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => cross(sub(*u_point, *origin), sub(*v_point, *origin)),
        _ => return false,
    };
    match (unit(normal), unit(axis)) {
        (Some(n), Some(a)) => dot(n, a).abs() <= 1e-9,
        _ => false,
    }
}

/// The arc of the circle about `origin` in the plane of the unit, square `x` and `y` that runs
/// from `ends[0]` through `middle` to `ends[1]`, as the sweep's arc takes it: the axis it turns
/// right-handed about (`x × y`, or its reverse when the arc runs the other way), and its start
/// and end angles from `x` about that axis, the end past the start by less than a whole turn.
/// Ends that are one point give the whole circle. `None` for numbers not finite.
#[must_use]
pub fn section_arc(origin: V, x: V, y: V, ends: [V; 2], middle: V) -> Option<(V, f64, f64)> {
    let tau = core::f64::consts::TAU;
    let n = cross(x, y);
    let angle = |p: V, yy: V| {
        let d = sub(p, origin);
        det::atan2(dot(d, yy), dot(d, x))
    };
    // `a` moved by whole turns into [from, from + 2π)
    let past = |a: f64, from: f64| {
        let mut a = a;
        while a < from {
            a += tau;
        }
        while a >= from + tau {
            a -= tau;
        }
        a
    };
    let run = |yy: V| {
        let s = angle(ends[0], yy);
        (s, past(angle(middle, yy), s), past(angle(ends[1], yy), s))
    };
    let (s, m, e) = run(y);
    if ends[0] == ends[1] {
        // a closed edge: the whole circle
        return s.is_finite().then_some((n, s, s + tau));
    }
    let (axis, s, e) = if m <= e {
        (n, s, e)
    } else {
        let (s, _, e) = run(mul(y, -1.0));
        (mul(n, -1.0), s, e)
    };
    [s, e].iter().all(|a| a.is_finite()).then_some((axis, s, e))
}

/// A screw's own coordinates, in which it is a slide: a point is `(ρ, θ, ζ)`, its distance from
/// the axis, its angle about it from `x` (right-handed about `axis`) and `ζ = z − lead θ`, its
/// height along the axis less the rise its angle has made. The screw only adds to θ, so a tool
/// screwed by Ω is its own `(ρ, θ, ζ)` slid along θ by Ω, and everything it passes through over
/// a point `(ρ, ζ)` of its **helical shadow** (the tool projected along the helices into one
/// half-plane) is one interval of θ.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrewFrame {
    /// A point on the axis.
    pub origin: V,
    /// The unit axis.
    pub axis: V,
    /// Angle 0, a unit square to the axis.
    pub x: V,
    /// Angle π/2: `axis × x`.
    pub y: V,
    /// The rise per radian of turn.
    pub lead: f64,
}

/// One outline piece's shadow in the half-plane: where it starts and ends.
#[derive(Clone, Copy, Debug)]
pub struct ShadowEnds {
    /// `ζ` at its first point.
    pub first: f64,
    /// `ζ` at its last point.
    pub last: f64,
    /// The corner it starts at; `None` where it comes into the reach there.
    pub from: Option<u32>,
    /// The corner it ends at; `None` where it leaves the reach there.
    pub to: Option<u32>,
}

/// The shadow pieces linked into closed loops of the half-plane, each as the pieces' indices in
/// order. A piece that ends at a corner goes on with the piece that starts at the same corner. One
/// that leaves the reach goes on, along the reach's edge, with the piece that comes back
/// nearest to it the way the outline runs there: the shadow of a face's boundary taken round its
/// outward normal runs with the shadow on its right, so along the reach's edge, where the shadow
/// lies nearer the axis, it runs towards −ζ. `None` where the pieces do not close up, a corner starts two
/// pieces, or two pieces that leave go on with one that comes back: along the reach's edge the
/// ends then do not take turns, and which belong together is not known.
#[must_use]
pub fn link_shadow_pieces(pieces: &[ShadowEnds]) -> Option<Vec<Vec<usize>>> {
    let next_of = |i: usize| -> Option<usize> {
        let p = pieces.get(i)?;
        let Some(corner) = p.to else {
            // the comeback below its end along the reach's edge, nearest it
            return pieces
                .iter()
                .enumerate()
                .filter(|(_, q)| q.from.is_none() && q.first <= p.last)
                .max_by(|a, b| a.1.first.total_cmp(&b.1.first))
                .map(|(j, _)| j);
        };
        let mut found = pieces
            .iter()
            .enumerate()
            .filter(|(_, q)| q.from == Some(corner));
        let one = found.next().map(|(j, _)| j);
        // a corner where two outline pieces start is not one loop's
        found.next().is_none().then_some(one).flatten()
    };
    let mut used = vec![false; pieces.len()];
    let mut loops = Vec::new();
    for start in 0..pieces.len() {
        if used.get(start).copied().unwrap_or(true) {
            continue;
        }
        let mut lp = Vec::new();
        let mut at = start;
        loop {
            if core::mem::replace(used.get_mut(at)?, true) {
                return None;
            }
            lp.push(at);
            at = next_of(at)?;
            if at == start {
                break;
            }
        }
        loops.push(lp);
    }
    Some(loops)
}

impl ScrewFrame {
    /// The frame of a screw motion; `None` for a slide or a turn, or a motion that does not pass
    /// [`Motion::checked`].
    #[must_use]
    pub fn of(motion: &Motion) -> Option<ScrewFrame> {
        let Ok(Motion::Screw {
            point,
            axis,
            angle,
            rise,
        }) = motion.checked()
        else {
            return None;
        };
        let k = unit(axis)?;
        let seed = if k[0].abs() < 0.6 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let x = unit(sub(seed, mul(k, dot(seed, k))))?;
        Some(ScrewFrame {
            origin: point,
            axis: k,
            x,
            y: cross(k, x),
            lead: rise / angle,
        })
    }

    /// `p`'s `(ρ, θ, ζ)`, θ the one of its angles (whole turns apart) nearest `near`. `None` for
    /// a point on the axis (no angle).
    #[must_use]
    pub fn coordinates(&self, p: V, near: f64) -> Option<(f64, f64, f64)> {
        let d = sub(p, self.origin);
        let z = dot(d, self.axis);
        let (a, b) = (dot(d, self.x), dot(d, self.y));
        let rho = det::sqrt(a * a + b * b);
        if rho.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
            return None;
        }
        let tau = core::f64::consts::TAU;
        let mut theta = det::atan2(b, a);
        // whole turns towards `near`
        let turns = ((near - theta) / tau).round();
        theta += turns * tau;
        Some((rho, theta, z - self.lead * theta))
    }

    /// The distance of `p` from the axis.
    #[must_use]
    pub fn radius(&self, p: V) -> f64 {
        let d = sub(p, self.origin);
        norm(sub(d, mul(self.axis, dot(d, self.axis))))
    }

    /// The point with screw coordinates `(ρ, θ, ζ)`.
    #[must_use]
    pub fn point(&self, rho: f64, theta: f64, zeta: f64) -> V {
        let (s, c) = det::sin_cos(theta);
        add(
            add(self.origin, mul(add(mul(self.x, c), mul(self.y, s)), rho)),
            mul(self.axis, zeta + self.lead * theta),
        )
    }

    /// The point's height along the axis.
    #[must_use]
    pub fn height(&self, p: V) -> f64 {
        dot(sub(p, self.origin), self.axis)
    }

    /// The part of the segment from `p0` to `p1` within `reach` of the axis, as the fractions
    /// `[s0, s1]` along it: the distance from the axis is convex along a line, so it is one
    /// interval. `None` where no part of it is.
    #[must_use]
    pub fn within_reach(&self, p0: V, p1: V, reach: f64) -> Option<[f64; 2]> {
        let across = |v: V| sub(v, mul(self.axis, dot(v, self.axis)));
        let a0 = across(sub(p0, self.origin));
        let d = across(sub(p1, p0));
        // |a0 + s d|² ≤ reach², a s² + b s + c ≤ 0
        let a = dot(d, d);
        let b = 2.0 * dot(a0, d);
        let c = dot(a0, a0) - reach * reach;
        let (lo, hi) = if a <= 0.0 {
            if c <= 0.0 {
                (0.0, 1.0)
            } else {
                return None;
            }
        } else {
            let disc = b * b - 4.0 * a * c;
            if disc < 0.0 {
                return None;
            }
            let root = det::sqrt(disc);
            ((-b - root) / (2.0 * a), (-b + root) / (2.0 * a))
        };
        let (s0, s1) = (lo.max(0.0), hi.min(1.0));
        (s0 < s1).then_some([s0, s1])
    }

    /// How far from the axis a body with faces on `surfaces`, edges on `curves` and corners
    /// `points` reaches, where that is known exactly: a plane's farthest points lie on its edges,
    /// a line's at its ends, and a cylinder's, circle's or (with the line of its rim) cone's
    /// about the axis at its radius. `None` for any other face or edge (the caller bounds the
    /// body some other way).
    #[must_use]
    pub fn exact_reach(&self, surfaces: &[Surface], curves: &[Curve], points: &[V]) -> Option<f64> {
        let about_axis = |frame: &Frame| {
            norm(cross(z_of(frame), self.axis)) <= 1e-12 && {
                let d = sub(frame.origin, self.origin);
                norm(sub(d, mul(self.axis, dot(d, self.axis)))) <= 1e-12 * (1.0 + norm(d))
            }
        };
        let mut out: f64 = 0.0;
        for s in surfaces {
            match s {
                Surface::Plane { .. } | Surface::PlaneThrough { .. } => {}
                Surface::Cylinder { frame, radius } if about_axis(frame) => out = out.max(*radius),
                _ => return None,
            }
        }
        for c in curves {
            match c {
                Curve::Line { .. } => {}
                Curve::Circle { frame, radius } if about_axis(frame) => out = out.max(*radius),
                _ => return None,
            }
        }
        for p in points {
            let d = sub(*p, self.origin);
            out = out.max(norm(sub(d, mul(self.axis, dot(d, self.axis)))));
        }
        Some(out)
    }

    /// The lowest and highest heights along the axis of a body with faces on `surfaces`, edges
    /// on `curves` and corners `points`, where they are known exactly: the height is linear, so
    /// on a plane or on a cylinder or cone about the axis (no point of either is a height's
    /// extreme inside it) it is extreme on the face's edges; on a line at its ends, and on a
    /// circle `r · |a − (a · n) n|` either side of its centre's (`n` its axis), which bounds an
    /// arc of it too. `None` for any other face or edge (the caller bounds the body some other
    /// way).
    #[must_use]
    pub fn exact_heights(
        &self,
        surfaces: &[Surface],
        curves: &[Curve],
        points: &[V],
    ) -> Option<[f64; 2]> {
        let about_axis = |frame: &Frame| {
            norm(cross(z_of(frame), self.axis)) <= 1e-12 && {
                let d = sub(frame.origin, self.origin);
                norm(sub(d, mul(self.axis, dot(d, self.axis)))) <= 1e-12 * (1.0 + norm(d))
            }
        };
        for s in surfaces {
            match s {
                Surface::Plane { .. } | Surface::PlaneThrough { .. } => {}
                Surface::Cylinder { frame, .. } | Surface::Cone { frame, .. }
                    if about_axis(frame) => {}
                _ => return None,
            }
        }
        let mut out = [f64::INFINITY, f64::NEG_INFINITY];
        let mut take = |lo: f64, hi: f64| out = [out[0].min(lo), out[1].max(hi)];
        for c in curves {
            match c {
                Curve::Line { .. } => {}
                Curve::Circle { frame, radius } => {
                    let n = z_of(frame);
                    let off = radius * norm(sub(self.axis, mul(n, dot(self.axis, n))));
                    let h = self.height(frame.origin);
                    take(h - off, h + off);
                }
                _ => return None,
            }
        }
        for p in points {
            let h = self.height(*p);
            take(h, h);
        }
        (out[0] <= out[1]).then_some(out)
    }

    /// The lowest and highest heights of a tool's part within the reach, from its shadow there:
    /// its points' `ζ` within `zeta` and their angles within `theta` (radians, unwrapped), so
    /// their heights `ζ + lead · θ` within these.
    #[must_use]
    pub fn heights_within(&self, zeta: [f64; 2], theta: [f64; 2]) -> [f64; 2] {
        let a = self.lead * theta[0];
        let b = self.lead * theta[1];
        [zeta[0] + a.min(b), zeta[1] + a.max(b)]
    }

    /// How far from the axis a body inside the box from `lo` to `hi` can reach: the farthest of
    /// its eight corners.
    #[must_use]
    pub fn box_reach(&self, lo: V, hi: V) -> f64 {
        let mut out: f64 = 0.0;
        for i in 0..8u8 {
            let corner = [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ];
            let d = sub(corner, self.origin);
            out = out.max(norm(sub(d, mul(self.axis, dot(d, self.axis)))));
        }
        out
    }

    /// The rise per whole turn.
    #[must_use]
    pub fn pitch(&self) -> f64 {
        self.lead * core::f64::consts::TAU
    }

    /// The turns the shadow of a tool spanning the angles `theta` (lowest, highest) is swept
    /// through by a screw of `angle`: from its first angle where it starts to its last where it
    /// ends. `None` where the tool spans a whole turn or more.
    #[must_use]
    pub fn shadow_turns(&self, theta: [f64; 2], angle: f64) -> Option<f64> {
        let tau = core::f64::consts::TAU;
        let span = theta[1] - theta[0];
        (span >= 0.0 && span < tau).then_some((angle + span) / tau)
    }

    /// The distance an outline curve's fit may stray from its exact shadow: 2e-7 of the farthest
    /// of `points` from the frame's origin, and at least 2e-7. A cut's volume moves by about this
    /// times its walls' area, a few parts in ten million of it; a tighter fit only adds spans to
    /// every wall the screw sweeps.
    #[must_use]
    pub fn shadow_tolerance(&self, points: &[V]) -> f64 {
        2e-7 * points
            .iter()
            .map(|p| norm(sub(*p, self.origin)))
            .fold(1.0, f64::max)
    }

    /// The lowest and highest heights along the axis of the box from `lo` to `hi`: of its
    /// eight corners, so every point of a body inside the box lies between them.
    #[must_use]
    pub fn box_heights(&self, lo: V, hi: V) -> [f64; 2] {
        let mut out = [f64::INFINITY, f64::NEG_INFINITY];
        for i in 0..8u8 {
            let corner = [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ];
            let h = self.height(corner);
            out = [out[0].min(h), out[1].max(h)];
        }
        out
    }

    /// Whether the stock, its heights along the axis within `stock` (lowest, highest), lies
    /// between the tool where the screw starts and where it ends: the tool, its heights within
    /// `tool` where it starts, wholly before the stock along the screw's rise, and wholly past
    /// it after the screw's `angle`, which lifts every point by `lead · angle`. Then the screw
    /// sweep of the tool's shadow from its first angle to its last angle at the end meets the
    /// stock only where the tool passes: what it adds lies behind the tool where it starts
    /// and beyond it where it ends.
    #[must_use]
    pub fn stock_between(&self, stock: [f64; 2], tool: [f64; 2], angle: f64) -> bool {
        let lift = self.lead * angle;
        if lift >= 0.0 {
            stock[0] >= tool[1] && stock[1] <= tool[0] + lift
        } else {
            stock[1] <= tool[0] && stock[0] >= tool[1] + lift
        }
    }
}

/// Whether an outline edge's shadow, through its points `(ρ, ζ)`, is the straight segment
/// between its ends within `tolerance`: an edge along the axis at one angle (a characteristic
/// line on a face the axis lies in the plane of) shadows a segment along ζ at its radius, which
/// the screw sweep makes an exact cylinder.
#[must_use]
pub fn shadow_straight(points: &[[f64; 2]], tolerance: f64) -> bool {
    let (Some(a), Some(b)) = (points.first(), points.last()) else {
        return false;
    };
    let d = [b[0] - a[0], b[1] - a[1]];
    let len = det::sqrt(d[0] * d[0] + d[1] * d[1]);
    if len.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return false;
    }
    points
        .iter()
        .all(|p| ((p[0] - a[0]) * d[1] - (p[1] - a[1]) * d[0]).abs() <= tolerance * len)
}

/// The tolerance a closest-point solve checking a fit against `tolerance` is run to: a tenth
/// of it.
#[must_use]
pub fn solve_tolerance(tolerance: f64) -> f64 {
    tolerance * 0.1
}

/// The radius a cut is clipped to about a screw's axis: a little past the stock's reach
/// `reach`, so the clip's cylinder never lies on the stock's own faces.
#[must_use]
pub fn clip_reach(reach: f64) -> f64 {
    reach * (1.0 + 1e-3) + 1e-3
}

/// Whether a part `range` of an outline edge comes into the reach at its start and leaves it at
/// its end, as `[enters, leaves]`: an end short of the edge's own.
#[must_use]
pub fn clipped_ends(range: [f64; 2]) -> [bool; 2] {
    [range[0] > 0.0, range[1] < 1.0]
}

/// `n + 1` fractions evenly over `range` of an edge (along the loop), and the `n` halfway between
/// them; each `1 − f` when the edge runs backwards.
#[must_use]
pub fn shadow_stations(n: usize, reversed: bool, range: [f64; 2]) -> (Vec<f64>, Vec<f64>) {
    #[allow(clippy::cast_precision_loss)] // n is at most a few thousand
    let of = |i: usize, half: f64| {
        let along = range[0] + (range[1] - range[0]) * (i as f64 + half) / n as f64;
        if reversed {
            1.0 - along
        } else {
            along
        }
    };
    (
        (0..=n).map(|i| of(i, 0.0)).collect(),
        (0..n).map(|i| of(i, 0.5)).collect(),
    )
}

/// Whether a face of a solid of revolution about the line through `point` along the unit `axis`
/// faces nowhere toward the axis: its outward normal has no part pointing at the axis anywhere on
/// it. `normal` is its outward normal at `at`, a point inside it, and `domain` its parameter box.
/// Every slice of the solid square to its axis is a whole disc exactly when all its faces do:
/// a slice's inner circle, a bore's, is the only boundary whose outward normal points at the
/// axis.
///
/// - A plane (square to the axis on such a solid) has no part along the radius.
/// - A cylinder, cone or sphere about the axis keeps one sign along the radius over the whole
///   face, so its sign at `at` is its sign everywhere.
/// - A torus about the axis turns its normal round its tube: along the radius it is the cosine
///   of the tube angle, with the face's sense. So the face lies on the tube's outer half where
///   the solid is inside the tube, on its inner half where it is outside
///   ([`on_tube_half`], over the face's whole range of that angle). A whole torus is on neither:
///   its hole is a bore.
///
/// `carrier` is the NURBS the face is parameterised on when it has one (the record's `nurbs`;
/// then `domain` is in its parameters, not the torus's angles). A torus's face may run past its
/// half as far as leaves a pit no deeper than `tolerance`: a round drawn through a point typed to
/// a few digits ends a little past straight down.
///
/// Any other surface is not judged (false).
#[must_use]
#[allow(clippy::too_many_arguments)] // a face and the axis it is judged against
pub fn faces_off_axis(
    surface: &Surface,
    carrier: Option<&Surface>,
    domain: [[f64; 2]; 2],
    at: V,
    normal: V,
    point: V,
    axis: V,
    tolerance: f64,
) -> bool {
    let radial = |p: V| {
        let d = sub(p, point);
        unit(sub(d, mul(axis, dot(d, axis))))
    };
    match surface {
        Surface::Plane { u_axis, v_axis, .. } => {
            unit(cross(*u_axis, *v_axis)).is_some_and(|n| norm(cross(n, axis)) <= 1e-9)
        }
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => unit(cross(sub(*u_point, *origin), sub(*v_point, *origin)))
            .is_some_and(|n| norm(cross(n, axis)) <= 1e-9),
        Surface::Cylinder { .. } | Surface::Cone { .. } | Surface::Sphere { .. } => {
            radial(at).is_some_and(|r| dot(normal, r) >= 0.0)
        }
        Surface::Torus {
            frame,
            major_radius,
            ..
        } => {
            let Some(r) = radial(at) else {
                return false;
            };
            // the face's sense: its outward normal against the tube's own at `at`
            let tube_centre = add(frame.origin, mul(r, *major_radius));
            let Some(own) = unit(sub(at, tube_centre)) else {
                return false;
            };
            let sense = dot(normal, own);
            sense != 0.0 && on_tube_half(surface, carrier, domain, sense > 0.0, tolerance)
        }
        _ => false,
    }
}

/// How far a solid of revolution about the line through `point` along the unit `axis` reaches
/// from it: the farthest of its corners `points`, of its edges `curves` (a circle by its centre's
/// distance and its radius, a spline by its control points, which hold it with positive weights,
/// a line by its ends) and of [`bulge`] over its faces `surfaces`. A cone held by its apex has no
/// radius of its own there, so its rim's edge and corners carry its reach.
#[must_use]
pub fn revolution_reach(
    point: V,
    axis: V,
    surfaces: &[Surface],
    curves: &[Curve],
    points: &[V],
) -> f64 {
    let off = |p: V| {
        let d = sub(p, point);
        norm(sub(d, mul(axis, dot(d, axis))))
    };
    let mut out = bulge(surfaces);
    for p in points {
        out = out.max(off(*p));
    }
    for c in curves {
        out = out.max(curve_reach(&off, c));
    }
    out
}

/// How far `curve` reaches, `off` the distance of a point from the axis: a circle by its
/// centre's distance and its radius, a spline by its control points (which hold it with
/// positive weights), a line or polyline by its points, a traced intersection by its leader and
/// its tolerance.
fn curve_reach(off: &impl Fn(V) -> f64, curve: &Curve) -> f64 {
    match curve {
        Curve::Line { start, end } => off(*start).max(off(*end)),
        Curve::Circle { frame, radius } => off(frame.origin) + radius,
        Curve::Ellipse { frame, radii } => off(frame.origin) + radii[0].max(radii[1]),
        Curve::Polyline { points } | Curve::Spline { points, .. } => {
            points.iter().map(|p| off(*p)).fold(0.0, f64::max)
        }
        Curve::RationalSpline { homogeneous, .. } => homogeneous
            .iter()
            .filter(|h| h[3] > 0.0)
            .map(|h| off([h[0] / h[3], h[1] / h[3], h[2] / h[3]]))
            .fold(0.0, f64::max),
        Curve::SurfaceIntersection {
            leader, tolerance, ..
        } => curve_reach(off, leader) + tolerance,
    }
}

/// How far a wall's corner may lean before its curve is carried on past it: the sine of 3°,
/// well clear of the check's own 0.5° for a corner whose two directions are parallel.
const WALL_CORNER_LEAN: f64 = 0.052_335_956_242_943_83;

/// The lean of the unit directions of `a` and `b`: the sine of the angle between them (0 for
/// either of no length).
fn lean(a: V, b: V) -> f64 {
    let (la, lb) = (norm(a), norm(b));
    if la > 0.0 && lb > 0.0 {
        norm(cross(a, b)) / (la * lb)
    } else {
        0.0
    }
}

/// The curve of a slide's wall (the curve slid by `by`), carried on past an end of `interval`
/// where the curve runs (nearly) along the slide: there the wall's corner has its two
/// directions (nearly) parallel, which the check refuses as a flat corner (a mill's rim slid
/// almost along its own plane). The curve is continued by its own end span
/// ([`Continuity::Cmax`](crate::nurbs::crv_adv::p1::Continuity), the same conic or polynomial,
/// its parameters on `interval` unchanged), so the wall is the same surface over the edge and
/// only reaches past it; the face is trimmed as before. A circular arc square to the slide that
/// was cut from a longer one is carried on to whole arcs ([`whole_arcs`]), so that its wall is
/// read as the cylinder it is. `None` where no end needs it, or the
/// curve is not a spline that ends at that end of `interval`, or carrying it on gives a weight
/// that is not positive or does not clear the corner.
#[must_use]
pub fn slide_wall_curve(by: V, curve: &Curve, interval: [f64; 2]) -> Option<Curve> {
    use crate::nurbs::crv_adv::p1::{Continuity, CurveEnd};
    use crate::nurbs::math::CPoint;
    let (knots, net) = match curve {
        Curve::Spline { knots, points } => (
            knots.clone(),
            points
                .iter()
                .map(|p| [p[0], p[1], p[2], 1.0])
                .collect::<Vec<_>>(),
        ),
        Curve::RationalSpline { knots, homogeneous } => (knots.clone(), homogeneous.clone()),
        _ => return None,
    };
    let euclid = |h: &[f64; 4]| [h[0] / h[3], h[1] / h[3], h[2] / h[3]];
    let ends = |net: &[[f64; 4]]| -> Option<(V, V)> {
        let n = net.len();
        let (a, b) = (net.first()?, net.get(1)?);
        let (y, z) = (net.get(n.checked_sub(2)?)?, net.last()?);
        Some((sub(euclid(b), euclid(a)), sub(euclid(z), euclid(y))))
    };
    let degree = knots.len().checked_sub(net.len() + 1)?;
    let (lo, hi) = (*knots.get(degree)?, *knots.get(net.len())?);
    let (t0, t1) = ends(&net)?;
    let start = interval[0] <= lo && lean(t0, by) < WALL_CORNER_LEAN;
    let end = interval[1] >= hi && lean(t1, by) < WALL_CORNER_LEAN;
    if !start && !end {
        return whole_arcs(by, &knots, &net);
    }
    let pw: Vec<CPoint> = net
        .iter()
        .map(|h| CPoint {
            x: h[0],
            y: h[1],
            z: h[2],
            w: h[3],
        })
        .collect();
    let mut c = crate::nurbs::crv_basic::Curve::new(pw, degree, knots).ok()?;
    let length = hi - lo;
    for (wanted, side, at) in [
        (start, CurveEnd::Start, lo - 0.25 * length),
        (end, CurveEnd::End, hi + 0.25 * length),
    ] {
        if wanted {
            c = c.extend_by_param_dist(at, side, Continuity::Cmax).ok()?;
        }
    }
    let net: Vec<[f64; 4]> = c.cpts().iter().map(|p| [p.x, p.y, p.z, p.w]).collect();
    // a rational end span carried on can turn a weight round (a heavy conic): no such curve
    if net
        .iter()
        .any(|h| h[3].partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater))
    {
        return None;
    }
    let (s0, s1) = ends(&net)?;
    let clear =
        (!start || lean(s0, by) >= WALL_CORNER_LEAN) && (!end || lean(s1, by) >= WALL_CORNER_LEAN);
    clear.then(|| Curve::RationalSpline {
        knots: c.knots().to_vec(),
        homogeneous: net,
    })
}

/// The most times longer than itself an arc's end span is made by [`whole_arcs`]: past it the
/// carried-on control points lose more than the rounding the kernel's cylinder proof allows.
const MOST_ARC_GROWTH: f64 = 64.0;

/// A circular arc square to the slide `by`, cut from a longer one (an edge a boolean trimmed), as
/// whole arcs again: its first and last spans carried on, in the same parameter, until each is an
/// arc whose two end weights are one. `None` for any other curve (arcs of several circles among
/// them), and for an arc that is whole already.
///
/// A rational quadratic span of a circle has the weight `w(s)`, a parabola, least at the middle
/// `m` of every arc of it that has equal end weights. Between two spans the arc is whole, so the
/// first span is carried back to the mirror image `2m - 1` of its end, the last on to that of its
/// start, `2m`; a single span is carried on at the one end nearer `m`. The cut arc is the same
/// points at the same parameters but not in the form the kernel's cylinder has, so a wall swept
/// from it would be read as a B-spline; swept from the whole arcs it is read as its cylinder, and
/// the face keeps the edge's own interval of it.
fn whole_arcs(by: V, knots: &[f64], net: &[[f64; 4]]) -> Option<Curve> {
    let spans = net.len().checked_sub(1)? / 2;
    // quadratic, each span its own Bézier piece
    if spans == 0 || net.len() != 2 * spans + 1 || knots.len() != net.len() + 3 {
        return None;
    }
    let mut breaks: Vec<f64> = knots
        .iter()
        .copied()
        .skip(1)
        .step_by(2)
        .take(spans + 1)
        .collect();
    let mut form = vec![*knots.first()?];
    form.extend(breaks.iter().flat_map(|&b| [b, b]));
    form.push(*knots.last()?);
    if form != knots {
        return None;
    }
    // the span over [s0, s1] of its own parameter, by its blossom
    let over = |h: &[[f64; 4]; 3], s0: f64, s1: f64| -> [[f64; 4]; 3] {
        let blossom = |x: f64, y: f64| {
            let c = [(1.0 - x) * (1.0 - y), x * (1.0 - y) + y * (1.0 - x), x * y];
            let mix = |a: [f64; 4], b: [f64; 4], x: f64, y: f64| mix4(a, b, |a, b| x * a + y * b);
            mix(mix(h[0], h[1], c[0], c[1]), h[2], 1.0, c[2])
        };
        [blossom(s0, s0), blossom(s0, s1), blossom(s1, s1)]
    };
    // where the span's weight is least
    let middle = |h: &[[f64; 4]; 3]| -> Option<f64> {
        let bend = h[0][3] - 2.0 * h[1][3] + h[2][3];
        (bend > 0.0).then(|| (h[0][3] - h[1][3]) / bend)
    };
    let mut pieces: Vec<[[f64; 4]; 3]> = (0..spans)
        .map(|i| Some([*net.get(2 * i)?, *net.get(2 * i + 1)?, *net.get(2 * i + 2)?]))
        .collect::<Option<_>>()?;
    let first = pieces.first_mut()?;
    let m = middle(first)?;
    let back = if spans > 1 || m < 0.5 {
        2.0 * m - 1.0
    } else {
        0.0
    };
    let grown_first = over(first, back, 1.0);
    let last_m = middle(pieces.last()?)?;
    let on = if spans > 1 || last_m > 0.5 {
        2.0 * last_m
    } else {
        1.0
    };
    // carried on, never cut; and some end must need it
    let rounding = 1e-9;
    if back > rounding || on < 1.0 - rounding || (back > -rounding && on < 1.0 + rounding) {
        return None;
    }
    // (the first span runs from `back` to 1, the last from 0 to `on`)
    if 1.0 - back > MOST_ARC_GROWTH || on > MOST_ARC_GROWTH {
        return None;
    }
    if back < -rounding {
        let [a, b] = [*breaks.first()?, *breaks.get(1)?];
        *pieces.first_mut()? = grown_first;
        *breaks.first_mut()? = a + (b - a) * back;
    }
    if on > 1.0 + rounding {
        let n = breaks.len();
        let [a, b] = [
            *breaks.get(n.checked_sub(2)?)?,
            *breaks.get(n.checked_sub(1)?)?,
        ];
        let last = pieces.last_mut()?;
        *last = over(last, 0.0, on);
        *breaks.last_mut()? = a + (b - a) * on;
    }
    let slide = unit(by)?;
    // the centre of the circle square to the slide that a piece is an arc of
    let centre = |h: &[[f64; 4]; 3]| -> Option<V> {
        if h.iter().any(|p| p[3].is_nan() || p[3] <= 0.0) {
            return None;
        }
        let p = h.map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]);
        let (a, b) = (sub(p[1], p[0]), sub(p[2], p[1]));
        let (la, lb) = (norm(a), norm(b));
        // the tangents turn by the arc's angle, whose half's cosine is the middle weight
        let c2 = h[1][3] * h[1][3] / (h[0][3] * h[2][3]);
        let circular = (la - lb).abs() <= rounding * la
            && (dot(a, b) / (la * lb) - (2.0 * c2 - 1.0)).abs() <= rounding
            && dot(a, slide).abs() <= rounding * la
            && dot(b, slide).abs() <= rounding * lb;
        // the centre is on the line from the middle control point through the chord's middle
        let inward = mul(sub(b, a), 0.5);
        circular.then(|| add(p[1], mul(inward, la * la / dot(inward, inward))))
    };
    // pieces that follow one another square to the slide share a point and a plane, so those with
    // one centre are on one circle
    let first = pieces.first()?;
    let (o, [x, y, z, w]) = (centre(first)?, *first.first()?);
    let radius = norm(sub([x / w, y / w, z / w], o));
    let same = |h| centre(h).is_some_and(|c| norm(sub(c, o)) <= rounding * radius);
    if !pieces.iter().all(same) {
        return None;
    }
    let mut knots = vec![*breaks.first()?];
    knots.extend(breaks.iter().flat_map(|&b| [b, b]));
    knots.push(*breaks.last()?);
    let mut homogeneous = vec![*pieces.first()?.first()?];
    homogeneous.extend(pieces.iter().flat_map(|h| [h[1], h[2]]));
    Some(Curve::RationalSpline { knots, homogeneous })
}

/// The slide that carries the point `from` onto `to`: a ball carried along a path drawn from
/// elsewhere ([`Motion`]'s points all move alike under a slide) has its canal built on the path
/// and then moved by this onto the ball's centre.
#[must_use]
pub fn slide_onto(from: V, to: V) -> V {
    sub(to, from)
}

/// Whether a path's pieces, each given by where it starts and ends, run end to end within
/// `tolerance`.
#[must_use]
pub fn end_to_end(pieces: &[[V; 2]], tolerance: f64) -> bool {
    pieces.windows(2).all(|w| match w {
        [[_, end], [start, _]] => norm(sub(*start, *end)) <= tolerance,
        _ => true,
    })
}

/// The turn of an arc from the angle `start` to `end`.
#[must_use]
pub fn arc_turn(start: f64, end: f64) -> f64 {
    end - start
}

/// How a ball meets the axis of a turn that passes through it ([`ball_through_axis`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BallOnAxis {
    /// The ball is centred on the axis, to within the tolerance: the turn carries it onto itself.
    Centred,
    /// The axis passes through it beside its centre.
    Beside {
        /// The direction its centre moves in at the start (unit).
        ahead: V,
        /// `-ahead`.
        behind: V,
        /// The unit direction from the axis to its centre.
        out: V,
        /// Where the axis leaves it, along the axis' direction, and where it comes in.
        poles: [V; 2],
        /// Its section by the half-plane from the axis through its centre is bounded by the axis
        /// between the poles and by its great circle about `behind`, between these angles off
        /// `out`.
        arc: [f64; 2],
    },
}

/// How the ball about `centre` of `radius` meets the axis of the turn `motion`, where the axis
/// passes through it; `None` where it does not (or only touches it, to rounding) and for any
/// other motion.
///
/// What such a ball sweeps in a turn of `θ < 2π` is the union of three solids: its section by the
/// half-plane from the axis through its centre, revolved by `θ`; its half behind that plane at the
/// start; and its half ahead of that plane at the end. Each lies in the swept volume. And they
/// cover it: a point at azimuth `ψ` lies in the ball turned by `t` when it is within `radius` of
/// that ball's centre, and all the centres are at one height and one distance from the axis, so
/// it lies in one of the balls exactly when it lies in the one whose centre's azimuth is nearest.
/// For `0 ≤ ψ ≤ θ` that is the ball at `ψ`, whose section there is the revolved one. For any other
/// `ψ` it is the ball at the start or at the end: at the end for `θ < ψ ≤ θ/2 + π`, which is less
/// than a half turn ahead of its centre, and at the start for the rest, less than a half turn
/// behind its own.
#[must_use]
pub fn ball_through_axis(
    centre: V,
    radius: f64,
    tolerance: f64,
    motion: &Motion,
) -> Option<BallOnAxis> {
    let Motion::Turn { point, axis, .. } = *motion else {
        return None;
    };
    let from = sub(centre, point);
    let foot = add(point, mul(axis, dot(from, axis)));
    let off = sub(centre, foot);
    let distance = norm(off);
    // the turn moves the centre, and so every point of the ball's sphere, by twice that at most
    if 2.0 * distance <= tolerance {
        return Some(BallOnAxis::Centred);
    }
    let square = radius * radius - distance * distance;
    if !(distance < radius && square > 0.0) {
        return None;
    }
    let up = mul(axis, det::sqrt(square));
    let out = unit(off)?;
    let ahead = unit(cross(axis, out))?;
    let half = core::f64::consts::PI - det::acos(distance / radius);
    Some(BallOnAxis::Beside {
        ahead,
        behind: mul(ahead, -1.0),
        out,
        poles: [add(foot, up), sub(foot, up)],
        arc: [-half, half],
    })
}

/// The two frames a torus about the line through `centre` along `axis` can have where the NURBS
/// form it is given by starts at the homogeneous point `corner`: its longitude measured from the
/// corner's direction, the form's seam, and turning about `axis` or against it. `None` for a
/// corner on the axis or numbers that give no direction.
#[must_use]
pub fn torus_frames_from_seam(centre: V, axis: V, corner: [f64; 4]) -> Option<[Frame; 2]> {
    let [x, y, z, w] = corner;
    let a = unit(axis)?;
    let out = sub([x / w, y / w, z / w], centre);
    let x_axis = unit(sub(out, mul(a, dot(out, a))))?;
    let y_axis = cross(a, x_axis);
    Some([y_axis, mul(y_axis, -1.0)].map(|y_axis| Frame {
        origin: centre,
        x_axis,
        y_axis,
    }))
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

/// An edge of a solid as [`turn_meets_once_by_slices`] reads it: its curve in the parameter it is
/// modelled on, the interval it spans there, its two vertices (indices into the solid's vertices,
/// at the interval's start and end), and whether it lies between a face that leaves the solid
/// under the turn and one that enters it (on the silhouette).
#[derive(Clone, Copy, Debug)]
pub struct SliceEdge<'a> {
    /// The curve in the edge's own parameter.
    pub curve: &'a Curve,
    /// The modelled interval, min < max.
    pub interval: [f64; 2],
    /// The vertices at the interval's start and end.
    pub vertices: [usize; 2],
    /// Whether the edge lies between a front face and a back face.
    pub silhouette: bool,
}

/// Whether every circle a turn moves points on meets a convex solid in one arc, read slice by
/// slice off the solid's silhouette, and the turn is short enough that no point leaving the solid
/// comes round to it again. Then, as for [`turn_meets_once`], the solid's envelope shell under the
/// turn is embedded. Unlike [`turn_meets_once`], the solid's faces need not turn about a line
/// parallel to the turn's axis: a drum leaning to it is certified too.
///
/// The solid is convex (the caller's premise, as for [`turn_meets_once`]), cut at its
/// characteristics, so each face leaves the solid all over (front) or enters it all over (back),
/// none moves along itself; its faces lie on `surfaces`, its vertices at `points`, its edges are
/// `edges`.
///
/// Each circle meets the solid in one arc:
/// - Take the slice of the solid by a plane square to the axis, a convex region the axis misses
///   (below), and the distance `ρ` from the axis round its boundary. Along the boundary `ρ`
///   changes at the rate `t · r̂` (`t` the unit tangent, `r̂` the unit radius), which is
///   `-(n · v) / |v|` up to the boundary's sense (`n` the boundary's outward normal in the plane,
///   `v = a × (p − o)` the turn's velocity, square to `r̂` and to the axis): `ρ` falls along a run
///   of front points and rises along a run of back points, or the other way round. So it turns
///   (from rising to falling or back) just where the boundary passes from a front face to a back
///   face, on a silhouette edge; nowhere else, since no face moves along itself.
/// - A circle of radius `c` about the axis in the plane meets the region in one arc when `c` is
///   met at two points round the boundary, so when `ρ` turns twice: one maximum and one minimum.
///   It turns at least twice on any slice with an inside (a closed boundary has both).
/// - So it is enough that every plane square to the axis crosses the silhouette at most twice.
///   The silhouette edges must make one closed loop (every vertex on two of them) whose height
///   along the axis, read round the loop as a sequence, climbs once and falls once: each edge's
///   height as a sequence of values between which it is monotone (a line's ends; an arc's ends
///   and its highest and lowest angles within it; a B-spline's Bézier control points over the
///   interval, rational with positive weights, as such a curve crosses a plane no more often
///   than its control polygon), no piece level all along. A step within rounding of level (an
///   arc's end at its highest) neither climbs nor falls. A plane then crosses the loop at most
///   twice, but at the loop's highest and lowest heights, where it touches it.
///
/// The turn is short enough: each face lies on a plane, cylinder or cone, whose line through a
/// point of the face leaves the face at its boundary on both sides, so each face lies in the
/// convex hull of its edges, and the convex solid in that of all its edges. Each edge lies in a
/// ball (a segment's about its middle, an arc's about its centre, a B-spline's about its control
/// points' centroid over the interval), and these in one ball of radius `r` about a point at
/// distance `d` from the axis. With `d > r` the axis misses the solid, which spans at most
/// `2 asin(r / d)` about it; the turn and that span short of a whole revolution keep each
/// circle's arc, carried round, from coming back to its start.
///
/// Any other face or curve, a silhouette that is not one loop, a piece of it level all along, or
/// a bound the numbers do not give is not certified.
#[must_use]
pub fn turn_meets_once_by_slices(
    surfaces: &[Surface],
    points: &[V],
    edges: &[SliceEdge<'_>],
    motion: &Motion,
) -> bool {
    let Motion::Turn { point, axis, angle } = *motion else {
        return false;
    };
    let Some(a) = unit(axis) else { return false };
    // faces on planes, cylinders and cones
    let still = Reach {
        points: &[],
        bulge: 0.0,
    };
    for s in surfaces {
        if !matches!(
            s,
            Surface::Plane { .. }
                | Surface::PlaneThrough { .. }
                | Surface::Cylinder { .. }
                | Surface::Cone { .. }
        ) {
            return false;
        }
        // none carried along itself: a closed-form characteristic, or one traced (no closed
        // form) where the face was cut along it
        match characteristic(s, motion, still) {
            Ok(Characteristic::None | Characteristic::Cut(_))
            | Err(
                Refusal::SurfaceKind
                | Refusal::SkewAxes
                | Refusal::ScrewOffAxis
                | Refusal::TorusSlidAslant,
            ) => {}
            _ => return false,
        }
    }
    let Some(ball) = edges_ball(edges) else {
        return false;
    };
    let (centre, r) = ball;
    let d = norm(cross(sub(centre, point), a));
    if !(d.is_finite() && r.is_finite()) || d <= r * (1.0 + 1e-9) {
        return false;
    }
    let span = angle + 2.0 * det::asin(r / d);
    if span.partial_cmp(&(2.0 * core::f64::consts::PI * (1.0 - 1e-9)))
        != Some(core::cmp::Ordering::Less)
    {
        return false;
    }
    let height = |p: V| dot(sub(p, point), a);
    // a step within rounding of level climbs nor falls (an arc's end where it is highest)
    let level = 1e-9 * r.max(norm(sub(centre, point)));
    let Some(heights) = silhouette_heights(points, edges, &height, level) else {
        return false;
    };
    let steps: Vec<f64> = heights
        .iter()
        .zip(heights.iter().cycle().skip(1))
        .map(|(h0, h1)| h1 - h0)
        .filter(|s| s.abs() > level)
        .collect();
    let turns = steps
        .iter()
        .zip(steps.iter().cycle().skip(1))
        .filter(|(s0, s1)| (**s0 > 0.0) != (**s1 > 0.0))
        .count();
    turns == 2
}

/// The points an edge's curve passes through over its interval are within: the ends' middle and
/// half their distance for a segment, the centre and largest radius for an arc, and the
/// centroid of a B-spline's Bézier control points over the interval (positive weights) and the
/// farthest of them; `None` for any other curve.
fn edge_ball(e: &SliceEdge<'_>) -> Option<(V, f64)> {
    match e.curve {
        Curve::Line { .. } => {
            let eval = crate::eval::CurveEval::new(e.curve).ok()?;
            let p0 = eval.point(e.interval[0])?;
            let p1 = eval.point(e.interval[1])?;
            let (p0, p1) = ([p0.x, p0.y, p0.z], [p1.x, p1.y, p1.z]);
            Some((mul(add(p0, p1), 0.5), 0.5 * norm(sub(p1, p0))))
        }
        Curve::Circle { frame, radius } => Some((frame.origin, radius.abs())),
        Curve::Ellipse { frame, radii } => Some((frame.origin, radii[0].abs().max(radii[1].abs()))),
        Curve::Spline { .. } | Curve::RationalSpline { .. } => {
            let controls: Vec<V> = bezier_controls(e.curve, e.interval)?
                .into_iter()
                .flatten()
                .collect();
            if controls.is_empty() {
                return None;
            }
            let n = controls.len() as f64;
            let centre = mul(controls.iter().fold([0.0; 3], |s, p| add(s, *p)), 1.0 / n);
            let r = controls
                .iter()
                .map(|p| norm(sub(*p, centre)))
                .fold(0.0, f64::max);
            Some((centre, r))
        }
        _ => None,
    }
}

/// One ball holding every edge's ([`edge_ball`]): about the centres' centroid, out to the
/// farthest edge ball.
fn edges_ball(edges: &[SliceEdge<'_>]) -> Option<(V, f64)> {
    let balls = edges.iter().map(edge_ball).collect::<Option<Vec<_>>>()?;
    if balls.is_empty() {
        return None;
    }
    let n = balls.len() as f64;
    let centre = mul(balls.iter().fold([0.0; 3], |s, (c, _)| add(s, *c)), 1.0 / n);
    let r = balls
        .iter()
        .map(|(c, r)| norm(sub(*c, centre)) + r)
        .fold(0.0, f64::max);
    (finite(centre) && r.is_finite()).then_some((centre, r))
}

/// The Bézier pieces of a B-spline curve over `interval`, each as its control points
/// ([`crate::eval::query::bezier_spans`]); `None` where a weight is not positive or a point not
/// finite.
fn bezier_controls(curve: &Curve, interval: [f64; 2]) -> Option<Vec<Vec<V>>> {
    let (knots, homogeneous): (&[f64], Vec<[f64; 4]>) = match curve {
        Curve::Spline { knots, points } => (
            knots,
            points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect(),
        ),
        Curve::RationalSpline { knots, homogeneous } => (knots, homogeneous.clone()),
        _ => return None,
    };
    let spans = crate::eval::query::bezier_spans(knots, &homogeneous, interval)?;
    spans
        .into_iter()
        .map(|(_, piece)| {
            piece
                .into_iter()
                .map(|h| {
                    let p = [h[0] / h[3], h[1] / h[3], h[2] / h[3]];
                    (h[3] > 0.0 && finite(p)).then_some(p)
                })
                .collect::<Option<Vec<V>>>()
        })
        .collect()
}

/// An edge's height as a sequence from its start to its end, monotone between each value and
/// the next ([`turn_meets_once_by_slices`]); `None` for a curve it does not read or a piece of it
/// level all along (heights within `level`: a line square to the axis, an arc in a plane square
/// to it, a Bézier piece whose control points are). A piece not level all along is level over no
/// stretch: its height is a rational function of its parameter, constant on a stretch only where
/// it is constant, so where its control heights all are.
fn edge_heights(e: &SliceEdge<'_>, height: &dyn Fn(V) -> f64, level: f64) -> Option<Vec<f64>> {
    let flat = |hs: &[f64]| {
        let (lo, hi) = hs
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| {
                (lo.min(*h), hi.max(*h))
            });
        (hi - lo).partial_cmp(&level) != Some(core::cmp::Ordering::Greater)
    };
    let [t0, t1] = e.interval;
    if t0.partial_cmp(&t1) != Some(core::cmp::Ordering::Less) {
        return None;
    }
    match e.curve {
        Curve::Line { .. } => {
            let eval = crate::eval::CurveEval::new(e.curve).ok()?;
            let at = |t: f64| eval.point(t).map(|p| height([p.x, p.y, p.z]));
            let hs = vec![at(t0)?, at(t1)?];
            (!flat(&hs)).then_some(hs)
        }
        Curve::Circle { frame, .. } | Curve::Ellipse { frame, .. } => {
            let eval = crate::eval::CurveEval::new(e.curve).ok()?;
            let at = |t: f64| eval.point(t).map(|p| height([p.x, p.y, p.z]));
            // height(t) = h0 + A cos t + B sin t: level where -A sin t + B cos t = 0
            let radii = match e.curve {
                Curve::Circle { radius, .. } => [*radius; 2],
                Curve::Ellipse { radii, .. } => *radii,
                _ => return None,
            };
            let o = height(frame.origin);
            let ca = height(add(frame.origin, mul(frame.x_axis, radii[0]))) - o;
            let cb = height(add(frame.origin, mul(frame.y_axis, radii[1]))) - o;
            if det::hypot(ca, cb).partial_cmp(&level) != Some(core::cmp::Ordering::Greater) {
                return None;
            }
            let mut out = vec![at(t0)?];
            {
                let top = det::atan2(cb, ca);
                let pi = core::f64::consts::PI;
                // the levels within (t0, t1): top + k pi
                let mut k = ((t0 - top) / pi).floor();
                loop {
                    let t = top + k * pi;
                    if t >= t1 {
                        break;
                    }
                    if t > t0 {
                        out.push(at(t)?);
                    }
                    k += 1.0;
                    if k > ((t1 - top) / pi).ceil() + 1.0 {
                        break;
                    }
                }
            }
            out.push(at(t1)?);
            Some(out)
        }
        Curve::Spline { .. } | Curve::RationalSpline { .. } => {
            let pieces = bezier_controls(e.curve, e.interval)?;
            let mut out: Vec<f64> = Vec::new();
            for piece in pieces {
                let hs: Vec<f64> = piece.iter().map(|p| height(*p)).collect();
                if flat(&hs) {
                    return None;
                }
                let skip = usize::from(!out.is_empty());
                out.extend(hs.into_iter().skip(skip));
            }
            (out.len() >= 2).then_some(out)
        }
        _ => None,
    }
}

/// The heights round the silhouette loop as one cyclic sequence, each vertex once
/// ([`turn_meets_once_by_slices`]); `None` when the silhouette edges are not one closed loop or
/// an edge's curve is not read.
fn silhouette_heights(
    points: &[V],
    edges: &[SliceEdge<'_>],
    height: &dyn Fn(V) -> f64,
    level: f64,
) -> Option<Vec<f64>> {
    let silhouette: Vec<&SliceEdge<'_>> = edges.iter().filter(|e| e.silhouette).collect();
    let first = *silhouette.first()?;
    // every vertex on two silhouette edge ends
    let mut ends: Vec<(usize, usize)> = Vec::new();
    for (i, e) in silhouette.iter().enumerate() {
        ends.push((e.vertices[0], i));
        ends.push((e.vertices[1], i));
    }
    for &(v, _) in &ends {
        if ends.iter().filter(|(w, _)| *w == v).count() != 2 {
            return None;
        }
    }
    let mut used = vec![false; silhouette.len()];
    let mut out: Vec<f64> = Vec::new();
    let (mut edge, mut forward) = (0usize, true);
    let start = first.vertices[0];
    loop {
        let e = *silhouette.get(edge)?;
        if std::mem::replace(used.get_mut(edge)?, true) {
            return None;
        }
        let mut hs = edge_heights(e, height, level)?;
        if !forward {
            hs.reverse();
        }
        // each vertex once: the edge's last value is the next edge's first
        let (from, to) = if forward {
            (e.vertices[0], e.vertices[1])
        } else {
            (e.vertices[1], e.vertices[0])
        };
        // the vertices' own heights at the joints
        if let Some(h) = hs.first_mut() {
            *h = height(*points.get(from)?);
        }
        hs.pop();
        out.extend(hs);
        if to == start {
            break;
        }
        let &(_, next) = ends.iter().find(|&&(v, i)| v == to && i != edge)?;
        forward = silhouette.get(next)?.vertices[0] == to;
        edge = next;
    }
    used.iter().all(|u| *u).then_some(out)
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

/// The rounding allowed on a meridian angle read off a point ([`face_bulges_out`]).
const ANGLE_SLACK: f64 = 1e-9;

/// Whether a torus's face over the parameter box `domain` lies on its tube's `outer` half
/// (`cos w ≥ 0` over the face's meridian angles `w`), or on its inner half (`cos w ≤ 0`).
///
/// The meridian angle runs monotonically with `v` across one period, so the angles at the box's
/// two `v` ends and its middle, read off the points there, bound the face's: all three on the
/// half, the middle between the ends, means the whole span is.
///
/// An end the angle `d` past the half leaves the other half's surface no farther than
/// `r (1 - cos d)` from the flat of the tube there: it passes where that is within `pit`.
fn on_tube_half(
    surface: &Surface,
    carrier: Option<&Surface>,
    domain: [[f64; 2]; 2],
    outer: bool,
    pit: f64,
) -> bool {
    let Surface::Torus {
        frame,
        major_radius,
        minor_radius,
        tube_start,
    } = surface
    else {
        return false;
    };
    let (big, z) = (*major_radius, z_of(frame));
    // the meridian angle of a point of the torus: atan2(height, distance from the axis - R), or
    // off the inner equator atan2(height, R - distance)
    let angle_of = |q: V| -> Option<f64> {
        let r = sub(q, frame.origin);
        let h = dot(r, z);
        let rho = norm(sub(r, mul(z, h)));
        let out = if outer { rho - big } else { big - rho };
        (rho > 0.0).then(|| det::atan2(h, out))
    };
    let [[u0, u1], [v0, v1]] = domain;
    let (um, vm) = (0.5 * (u0 + u1), 0.5 * (v0 + v1));
    // the angles along each parameter through the box's middle, ends and middle: the meridian
    // angle runs with one parameter only (round the axis it stays), monotonically over a period
    let triples: Option<[[f64; 3]; 2]> = if let Some(nurbs) = carrier {
        let Ok(eval) = crate::eval::SurfaceEval::new(nurbs) else {
            return false;
        };
        let at = |u: f64, v: f64| {
            eval.derivs(u, v)
                .and_then(|(q, _, _)| angle_of([q.x, q.y, q.z]))
        };
        let along_u = [at(u0, vm), at(um, vm), at(u1, vm)];
        let along_v = [at(um, v0), at(um, vm), at(um, v1)];
        if let ([Some(a), Some(b), Some(c)], [Some(d), Some(e), Some(f)]) = (along_u, along_v) {
            Some([[a, b, c], [d, e, f]])
        } else {
            None
        }
    } else {
        // the torus's own parameters: w = v + tube start, brought into (-π, π]
        if (v1 - v0).is_nan() || v1 - v0 > core::f64::consts::PI {
            return false;
        }
        let side = if outer { 1.0 } else { -1.0 };
        let wrap = |w: f64| det::atan2(det::sin(w), side * det::cos(w));
        let w = [v0, vm, v1].map(|v| wrap(v + tube_start));
        Some([w, w])
    };
    let Some(triples) = triples else {
        return false;
    };
    // angles read off points carry their rounding: a face that ends on the flat end's circle
    // (w = -π/2, where the bend round the axis is nought) reads a hair past it
    let past = det::acos((1.0 - pit / minor_radius).max(0.0)).max(ANGLE_SLACK);
    let half = core::f64::consts::FRAC_PI_2 + past;
    for [a, b, c] in triples {
        let (lo, hi) = (a.min(c), a.max(c));
        if lo < -half || hi > half || b < lo - ANGLE_SLACK || b > hi + ANGLE_SLACK {
            return false;
        }
    }
    true
}

/// [`bulges_out`] for a whole face over the parameter box `domain`: a torus's face bulges out
/// where it lies on the tube's outer half (`cos w ≥ 0` over the face's meridian angles `w`, where
/// both curvatures, `1/r` round the tube and `cos w / (R + r cos w)` round the axis, bend the
/// same way) with the solid inside the tube; any other surface as [`bulges_out`].
///
/// `carrier` is the NURBS the face is parameterised on when it has one (the record's
/// `nurbs`; then `domain` is in its parameters, not the torus's angles); see [`on_tube_half`].
#[must_use]
pub fn face_bulges_out(
    surface: &Surface,
    carrier: Option<&Surface>,
    domain: [[f64; 2]; 2],
    p: V,
    n: V,
) -> bool {
    let Surface::Torus {
        frame,
        major_radius,
        minor_radius,
        ..
    } = surface
    else {
        return bulges_out(surface, p, n);
    };
    let (big, small) = (*major_radius, *minor_radius);
    if !(small > 0.0 && small < big) {
        return false;
    }
    let z = z_of(frame);
    if !on_tube_half(surface, carrier, domain, true, 0.0) {
        return false;
    }
    // the solid inside the tube: the normal points away from the tube's centre near p
    let r = sub(p, frame.origin);
    let Some(radial) = unit(sub(r, mul(z, dot(r, z)))) else {
        return false;
    };
    let centre = add(frame.origin, mul(radial, big));
    dot(n, sub(p, centre)) > 0.0
}

/// A polynomial spline whose control points all lie on the line through its first and last
/// (within 1e-12 of their distance, rounding) as a [`Curve::Line`] between those two: the spline
/// lies in the hull of its control points, so on that line, between its ends where the points run
/// one way along it. `None` for any other curve.
fn straight_spline(curve: &Curve) -> Option<Curve> {
    let Curve::Spline { points, .. } = curve else {
        return None;
    };
    let (&start, &end) = (points.first()?, points.last()?);
    let span = sub(end, start);
    let length = norm(span);
    let d = unit(span)?;
    let mut along = 0.0_f64;
    for &p in points {
        let r = sub(p, start);
        let t = dot(r, d);
        // on the line, and never back along it
        if norm(cross(r, d)) > 1e-12 * length || t < along - 1e-12 * length {
            return None;
        }
        along = along.max(t);
    }
    Some(Curve::Line { start, end })
}

/// Whether the angle between two faces along an edge on `curve` stays the same all along it:
/// a line on planes, on cylinders it runs along and cones whose apex it passes through; a circle
/// on planes square to its axis, and on cylinders, cones, spheres and tori about that axis.
#[must_use]
pub fn edge_turn_constant(curve: &Curve, faces: [&Surface; 2]) -> bool {
    // a polynomial spline whose control points lie on one line is that line's segment (not
    // upstream: a loft's edges are degree-1 splines, and a creased bar lofted at degree 1 was
    // refused its envelope, found by SCX's truth catalogue)
    if let Some(line) = straight_spline(curve) {
        return edge_turn_constant(&line, faces);
    }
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

/// How the two faces of an edge meet at a point of it ([`edge_sense`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeSense {
    /// The solid within the wedge of the two faces: the edge stands out.
    Convex,
    /// The solid round the wedge of the two faces: the edge is cut in.
    Concave,
    /// The faces tangent, within what their normals are known to: neither.
    Tangent,
}

/// The turn of two unit normals about a unit tangent below which an edge's faces are tangent.
const TANGENT_TURN: f64 = 1e-9;

/// How an edge whose two faces have outward unit normals `n1` and `n2` at a point where the
/// curve's derivative is `t` meets there. `along`: the first face's boundary, seen from outside,
/// runs round it the way `t` points. `bound`: how far each normal may be from the exact one (0
/// for normals taken as exact); the faces are tangent where the normals' turn about `t` is no
/// larger than [`TANGENT_TURN`] plus what those errors can make of it. `None` for a derivative
/// with no direction (zero or not finite) or normals that are not finite.
#[must_use]
pub fn edge_sense(n1: V, n2: V, t: V, along: bool, bound: [f64; 2]) -> Option<EdgeSense> {
    let t = unit(t)?;
    let turn = dot(cross(n1, n2), t);
    if !turn.is_finite() {
        return None;
    }
    let turn = if along { turn } else { -turn };
    // |n1 x n2 - (n1 + e1) x (n2 + e2)| <= |e1| + |e2| + |e1| |e2| for unit n1, n2
    let within = TANGENT_TURN + bound[0] + bound[1] + bound[0] * bound[1];
    Some(if turn > within {
        EdgeSense::Convex
    } else if turn < -within {
        EdgeSense::Concave
    } else {
        EdgeSense::Tangent
    })
}

/// Whether an edge whose two faces have outward unit normals `n1` and `n2` at a point where
/// the curve's derivative is `t` is convex there: the solid within the wedge of the two faces,
/// or the faces tangent ([`edge_sense`] with exact normals, not concave). `along`: the first
/// face's boundary, seen from outside, runs round it the way `t` points.
#[must_use]
pub fn edge_convex(n1: V, n2: V, t: V, along: bool) -> bool {
    matches!(
        edge_sense(n1, n2, t, along, [0.0; 2]),
        Some(EdgeSense::Convex | EdgeSense::Tangent)
    )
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

/// The point at `uv` of `surface` and its unit normal, the natural one when `outward` (otherwise
/// reversed); `None` where the surface has no normal or no point.
#[must_use]
pub fn point_and_normal(surface: &Surface, uv: [f64; 2], outward: bool) -> Option<(V, V)> {
    let eval = crate::eval::SurfaceEval::new(surface).ok()?;
    let (p, su, sv) = eval.derivs(uv[0], uv[1])?;
    let n = unit(cross([su.x, su.y, su.z], [sv.x, sv.y, sv.z]))?;
    Some(([p.x, p.y, p.z], if outward { n } else { mul(n, -1.0) }))
}

/// Which way the point at `uv` of `surface` moves under `motion`, its outward normal the
/// natural one when `outward` (otherwise reversed); `None` where the surface has no normal or no
/// point.
#[must_use]
pub fn side_at(motion: &Motion, surface: &Surface, uv: [f64; 2], outward: bool) -> Option<Side> {
    let (p, n) = point_and_normal(surface, uv, outward)?;
    Some(motion.side(p, n))
}

/// The point `by` off `p` along the unit `n`, as the moving solid meets it: moved back to where
/// the solid starts, at times along `motion`. One of them inside the solid says the motion takes
/// the solid over that point.
///
/// The times run from the whole motion towards its start, or its end when `from_end`, each
/// `√2` nearer than the last. Material that grows steadily over `p` from that end on is so met
/// before it is `√2 · by` deep, however soon it has passed.
#[must_use]
pub fn met_beyond(motion: &Motion, p: V, n: V, by: f64, from_end: bool) -> Vec<V> {
    const HALVINGS: usize = 30;
    let q = add(p, mul(n, by));
    let mut whole = 1.0;
    let mut out = Vec::new();
    for _ in 0..HALVINGS {
        for t in [whole, whole * core::f64::consts::FRAC_1_SQRT_2] {
            out.push(motion.at(q, if from_end { t - 1.0 } else { -t }));
        }
        whole *= 0.5;
    }
    out
}

/// A wall on a sphere ([`sphere_wall`]).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct SphereWall {
    /// The surface, a little larger than the wall on every side.
    pub surface: Surface,
    /// Its whole domain, `u` then `v`.
    pub domain: [[f64; 2]; 2],
    /// Whether its natural normal is that of the arc's own [`wall`] (`Su × Sv`).
    pub natural: bool,
}

/// The part of a sphere a circle's arc sweeps as it is turned, for an arc that runs along the
/// motion at an end ([`runs_along_at_an_end`]): the arc is `curve` over `interval`, on the circle
/// `circle`, whose own axis meets the turn's, so every point of it is as far from where they
/// meet. The surface is a [`wall`] on a meridian of that sphere, a little larger than the arc's
/// own wall on every side.
///
/// The arc's own wall folds at that end: the circle's tangent and the motion are one direction,
/// and past that point the arc passes over the same sphere again. The meridian's has no such
/// point. `None` for any other motion, curve or place, an arc that turns back inside `interval`
/// (it would cover part of the sphere twice), one that reaches the axis, and a wall that comes
/// round to itself.
///
/// # Errors
/// Those of [`wall`].
pub fn sphere_wall(
    motion: &Motion,
    circle: &Curve,
    curve: &Curve,
    interval: [f64; 2],
) -> Result<Option<SphereWall>, Refusal> {
    let Some((meridian, round, natural)) = sphere_part(motion, circle, curve, interval) else {
        return Ok(None);
    };
    let unit = [0.0, 1.0];
    let surface = wall(&round, &meridian, unit, 0.0)?;
    Ok(Some(SphereWall {
        surface,
        domain: [unit, unit],
        natural,
    }))
}

/// The meridian [`sphere_wall`] turns, over `[0, 1]`, the turn it makes, and whether the wall they
/// make has the arc's own wall's natural normal.
fn sphere_part(
    motion: &Motion,
    circle: &Curve,
    curve: &Curve,
    interval: [f64; 2],
) -> Option<(Curve, Motion, bool)> {
    let Motion::Turn { point, axis, angle } = *motion else {
        return None;
    };
    let Curve::Circle { frame, radius } = circle else {
        return None;
    };
    if !runs_along_at_an_end(motion, curve, interval) {
        return None;
    }
    let a = unit(axis)?;
    let m = unit(z_of(frame))?;
    // the two axes' nearest points: `point + s a` and `frame.origin + t m`
    // with `point` first brought along the axis beside the circle, so that what is allowed for
    // rounding goes by the circle's size and distance, not by where the axis' point was given
    let point = add(point, mul(a, dot(sub(frame.origin, point), a)));
    let between = sub(frame.origin, point);
    let am = dot(a, m);
    let square = 1.0 - am * am;
    if square < 1e-6 {
        return None;
    }
    let s = (dot(between, a) - am * dot(between, m)) / square;
    let t = (am * dot(between, a) - dot(between, m)) / square;
    let centre = add(point, mul(a, s));
    let size = radius + norm(between);
    if norm(sub(centre, add(frame.origin, mul(m, t)))) > 1e-12 * size + BESIDE {
        return None;
    }
    let ball = det::sqrt(t * t + radius * radius);
    // a circle's height along the axis turns back twice a round: none of its turns lies inside
    // the arc where the height goes one way at both ends (or stands still) and in the middle
    let eval = crate::eval::curve::CurveEval::new(curve).ok()?;
    let at = |u: f64| {
        let (p, d) = eval.derivs(u)?;
        let (p, d) = ([p.x, p.y, p.z], [d.x, d.y, d.z]);
        Some((p, d, dot(unit(d)?, a)))
    };
    let (p, d, rising) = at(0.5 * (interval[0] + interval[1]))?;
    let sine = det::sin(ALONG_DEGREES * core::f64::consts::PI / 180.0);
    for u in interval {
        let (q, _, end) = at(u)?;
        let off = norm(cross(sub(q, centre), a));
        if end * rising < -1e-9 * rising.abs() || off <= sine * ball {
            return None;
        }
    }
    if rising.abs() <= 1e-9 {
        return None;
    }
    // the arc's heights and places round the axis, as angles
    let away = |q: V| {
        let out = sub(q, centre);
        let up = dot(out, a);
        (up, sub(out, mul(a, up)))
    };
    let x = unit(away(p).1)?;
    let y = cross(a, x);
    let height = |u: f64| {
        let (up, flat) = away(at(u)?.0);
        Some(det::atan2(up, norm(flat)))
    };
    let (h0, h1) = (height(interval[0])?, height(interval[1])?);
    let (low, high) = (h0.min(h1), h0.max(h1));
    let (mut least, mut most, mut last, mut step) = (0.0_f64, 0.0_f64, None, 0.0_f64);
    for i in 0..=ROUND_SAMPLES {
        let share = f64::from(i) / f64::from(ROUND_SAMPLES);
        let (_, flat) = away(at(interval[0] + (interval[1] - interval[0]) * share)?.0);
        // from the arc's middle, so it does not wrap: a circle clear of the axis, one way up
        let round = det::atan2(dot(flat, y), dot(flat, x));
        if let Some(was) = last {
            step = step.max(f64::abs(round - was));
        }
        last = Some(round);
        least = least.min(round);
        most = most.max(round);
    }
    if step > 0.25 {
        return None;
    }
    // room on every side, never as far as a pole or round to the other side
    let quarter = core::f64::consts::FRAC_PI_2;
    let room = |to_pole: f64| (0.5 * to_pole).min(ROOM);
    let (bottom, top) = (low - room(low + quarter), high + room(quarter - high));
    let turned = most - least + angle + 2.0 * (ROOM + step);
    if turned >= core::f64::consts::TAU - ROOM {
        return None;
    }
    let first = turn([0.0; 3], a, least - ROOM - step, x);
    let foot = add(
        mul(first, ball * det::cos(bottom)),
        mul(a, ball * det::sin(bottom)),
    );
    let (knots, homogeneous) = arc(centre, cross(first, a), top - bottom, add(centre, foot));
    // the meridian rises and the turn is right-handed: `a × (a × out)` points in
    let natural = dot(cross(d, motion.velocity(p)), sub(p, centre)) < 0.0;
    Some((
        Curve::RationalSpline { knots, homogeneous },
        Motion::Turn {
            point: centre,
            axis: a,
            angle: turned,
        },
        natural,
    ))
}

/// How far apart the circle's axis and the turn's may pass and still count as meeting for
/// [`sphere_wall`]: the wall is then that far from the circle's own, a hundredth of the 1e-6 the
/// kernel joins edges within.
const BESIDE: f64 = 1e-8;

/// The room, in radians, [`sphere_wall`] leaves round the arc's wall.
const ROOM: f64 = 0.05;

/// How many steps along the arc [`sphere_wall`] takes its places round the axis at.
const ROUND_SAMPLES: u32 = 64;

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

    /// A heavy rational end span (weights 1, 1, 0.01: a hyperbolic arc) whose end runs along the
    /// slide: carried on past its end, its weights turn round, so no such curve is given; any
    /// curve that is given has every weight positive.
    #[test]
    fn a_heavy_rational_wall_curve_is_not_carried_on_through_a_weight() {
        let curve = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [0.0, 0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0, 1.0],
                [0.02, 0.0002, 0.0, 0.01],
            ],
        };
        let carried = slide_wall_curve([1.0, 0.0, 0.0], &curve, [0.0, 1.0]);
        match carried {
            None => {}
            Some(Curve::RationalSpline { homogeneous, .. }) => {
                assert!(homogeneous.iter().all(|h| h[3] > 0.0), "{homogeneous:?}");
            }
            Some(other) => panic!("not a rational spline: {other:?}"),
        }
    }

    use super::*;

    /// The rim of a cylinder of radius 3 lying along x, its end 10 from the z axis, turned about
    /// it: each point of the rim is √(100 + 9) from the origin. A quarter or a half of the rim from
    /// its top (where it runs along the turn) sweeps that sphere; one whose circle's axis misses
    /// the turn's does not get one.
    #[test]
    fn a_rim_turned_about_a_crossing_axis_sweeps_a_sphere() {
        let motion = Motion::Turn {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 2.0,
        };
        let rim = |y: f64| Curve::Circle {
            frame: Frame {
                origin: [10.0, y, 0.0],
                x_axis: [0.0, 1.0, 0.0],
                y_axis: [0.0, 0.0, 1.0],
            },
            radius: 3.0,
        };
        // the quarter from (10, y, 3) to (10, y + 3, 0), and the half from the bottom to the top
        let half = core::f64::consts::FRAC_1_SQRT_2;
        let quarter = |y: f64| Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [10.0, y, 3.0, 1.0],
                [10.0 * half, (y + 3.0) * half, 3.0 * half, half],
                [10.0, y + 3.0, 0.0, 1.0],
            ],
        };
        let over = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
            homogeneous: vec![
                [10.0, 0.0, -3.0, 1.0],
                [10.0 * half, -3.0 * half, -3.0 * half, half],
                [10.0, -3.0, 0.0, 1.0],
                [10.0 * half, -3.0 * half, 3.0 * half, half],
                [10.0, 0.0, 3.0, 1.0],
            ],
        };
        let at_wall = |surface: &Surface, uv: [f64; 2]| {
            let eval = crate::eval::SurfaceEval::new(surface).unwrap();
            let (p, su, sv) = eval.derivs(uv[0], uv[1]).unwrap();
            let n = cross([su.x, su.y, su.z], [sv.x, sv.y, sv.z]);
            ([p.x, p.y, p.z], n)
        };
        // the quarter, and the half that rises from the bottom to the top
        for (arc, to) in [(quarter(0.0), 1.0), (over, 2.0)] {
            let own = wall(&motion, &arc, [0.0, to], 0.0).unwrap();
            let made = sphere_wall(&motion, &rim(0.0), &arc, [0.0, to])
                .unwrap()
                .unwrap();
            // everywhere on the sphere, and never folded
            for uv in grid(made.domain) {
                let (p, n) = at_wall(&made.surface, uv);
                assert!((dot(p, p) - 109.0).abs() < 1e-9, "{p:?}");
                assert!(norm(n) > 1.0, "{uv:?} {n:?}");
            }
            // its normal beside the arc's own wall's: both along the radius
            let (p, n) = at_wall(&own, [0.3 * to, 0.5]);
            let (q, m) = at_wall(&made.surface, [0.5, 0.5]);
            assert_eq!((dot(p, n) > 0.0) == (dot(q, m) > 0.0), made.natural);
        }
        // a circle whose axis passes 1 beside the turn's lies on no sphere about it, nor one 1e-7
        // beside; one 5e-9 beside is on the sphere to well within what the kernel joins
        for beside in [1.0, 1e-7] {
            assert_eq!(
                sphere_wall(&motion, &rim(beside), &quarter(beside), [0.0, 1.0]).unwrap(),
                None,
                "{beside}"
            );
        }
        let made = sphere_wall(&motion, &rim(5e-9), &quarter(5e-9), [0.0, 1.0])
            .unwrap()
            .unwrap();
        for uv in grid(made.domain) {
            let (p, _) = at_wall(&made.surface, uv);
            assert!((norm(p) - det::sqrt(109.0)).abs() < 1e-8, "{p:?}");
        }
        // wherever along it the turn's axis is given: a tenth beside is still beside, and one that
        // meets it still sweeps the sphere
        for z in [0.0, 1e3, -1e12] {
            let far = Motion::Turn {
                point: [0.0, 0.0, z],
                axis: [0.0, 0.0, 1.0],
                angle: 2.0,
            };
            assert_eq!(
                sphere_wall(&far, &rim(0.1), &quarter(0.1), [0.0, 1.0]).unwrap(),
                None,
                "{z}"
            );
            let made = sphere_wall(&far, &rim(0.0), &quarter(0.0), [0.0, 1.0])
                .unwrap()
                .unwrap();
            for uv in grid(made.domain) {
                let (p, _) = at_wall(&made.surface, uv);
                assert!((dot(p, p) - 109.0).abs() < 1e-9, "{z}: {p:?}");
            }
        }
        // a slide sweeps no sphere
        let slide = Motion::Slide {
            by: [0.0, 1.0, 0.0],
        };
        assert_eq!(
            sphere_wall(&slide, &rim(0.0), &quarter(0.0), [0.0, 1.0]).unwrap(),
            None
        );
    }

    /// The seam's direction is the corner's, square to the axis, whatever its weight and height.
    #[test]
    fn a_torus_frame_starts_at_its_forms_corner() {
        let [with, against] =
            torus_frames_from_seam([1.0, 2.0, 3.0], [0.0, 0.0, 2.0], [0.5, 2.5, 2.0, 0.5]).unwrap();
        // the corner is (1, 5, 4): along y from the centre
        assert_eq!(with.x_axis, [0.0, 1.0, 0.0]);
        assert_eq!(with.y_axis, [-1.0, 0.0, 0.0]);
        assert_eq!(against.x_axis, with.x_axis);
        assert_eq!(against.y_axis, [1.0, 0.0, 0.0]);
        // on the axis there is no direction
        assert!(torus_frames_from_seam([0.0; 3], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]).is_none());
    }

    /// A turn's or a screw's end matrix is a rotation to rounding however far its axis is, and
    /// moves a point where the motion does.
    #[test]
    fn an_end_matrix_far_from_its_axis_is_a_rotation() {
        let axis = unit([0.48, -0.6, 0.64]).unwrap();
        for (point, axis) in [
            ([0.0, 29.4, 0.0], [0.0, 0.0, 1.0]),
            ([-1300.0, 2100.0, 40_000.0], axis),
        ] {
            for k in 1..60_u8 {
                let angle = 0.1 * f64::from(k);
                for motion in [
                    Motion::Turn { point, axis, angle },
                    Motion::Screw {
                        point,
                        axis,
                        angle,
                        rise: 7.0,
                    },
                ] {
                    let m = motion.end_matrix();
                    let rows = [0, 1, 2].map(|i| [m[i][0], m[i][1], m[i][2]]);
                    for (i, a) in rows.iter().enumerate() {
                        for (j, b) in rows.iter().enumerate() {
                            let expected = if i == j { 1.0 } else { 0.0 };
                            let off = (dot(*a, *b) - expected).abs();
                            assert!(off <= 8.0 * f64::EPSILON, "{motion:?}: {i} {j} {off:e}");
                        }
                    }
                    let p = [3.0, -5.0, 11.0];
                    let to = motion.at(p, 1.0);
                    for c in 0..3 {
                        let q = m[3][c] + (0..3).map(|i| p[i] * m[i][c]).sum::<f64>();
                        assert!(
                            (q - to[c]).abs() <= 1e-15 * 60_000.0,
                            "{motion:?}: {q} {to:?}"
                        );
                    }
                }
            }
        }
    }

    /// The outline's pieces linked by their corners and, where it leaves the reach, by turns along
    /// the reach's edge.
    #[test]
    fn a_shadow_links_by_its_corners_and_its_turns_along_the_reach() {
        let piece = |first: f64, last: f64, from: Option<u32>, to: Option<u32>| ShadowEnds {
            first,
            last,
            from,
            to,
        };
        let bar = [
            piece(1.0, 1.1, None, Some(7)),
            piece(-0.9, -1.0, None, None),
            piece(1.1, 1.0, Some(7), None),
        ];
        // the second leaves with nothing below it to go on with
        assert_eq!(link_shadow_pieces(&bar), None);
        let bar = [
            piece(-1.0, 0.0, None, Some(7)),
            piece(0.0, 1.0, Some(7), None),
        ];
        assert_eq!(link_shadow_pieces(&bar), Some(vec![vec![0, 1]]));
        // two that leave above one that comes back: which goes on with it is not known
        let nested = [piece(-1.0, 2.0, None, None), piece(-2.0, 1.0, None, None)];
        assert_eq!(link_shadow_pieces(&nested), None);
        // corners a hair apart are told apart
        let near = [
            piece(0.0, 1e-9, Some(1), Some(2)),
            piece(1e-9, 0.0, Some(3), Some(1)),
        ];
        assert_eq!(link_shadow_pieces(&near), None);
    }

    /// The way back carries where a motion ends to where it starts through the same points, and two
    /// halves of it are the whole.
    #[test]
    fn a_motion_taken_back_and_in_halves() {
        let (point, axis) = ([1.0, -2.0, 0.5], unit([0.3, -0.5, 0.8]).unwrap());
        let p = [4.0, 1.0, -2.0];
        for motion in [
            Motion::Slide {
                by: [1.0, 2.0, 3.0],
            },
            Motion::Turn {
                point,
                axis,
                angle: 1.1,
            },
            Motion::Screw {
                point,
                axis,
                angle: 1.1,
                rise: 0.7,
            },
        ] {
            let end = motion.at(p, 1.0);
            for t in [0.0, 0.3, 0.5, 1.0] {
                let off = sub(motion.back().at(end, t), motion.at(p, 1.0 - t));
                assert!(norm(off) < 1e-13, "{motion:?} {t}: {off:?}");
            }
            let half = motion.half();
            let off = sub(half.at(half.at(p, 1.0), 1.0), end);
            assert!(norm(off) < 1e-13, "{motion:?}: {off:?}");
        }
    }

    /// Which faces of a torus face nowhere toward its axis, by its own angles: a round (the
    /// outer half, the solid inside the tube) and a fillet (the inner half, the solid outside it),
    /// not the other way about, nor a face that crosses from one half to the other or is the
    /// whole torus.
    #[test]
    fn a_torus_with_a_hole_faces_its_axis() {
        use core::f64::consts::{FRAC_PI_2, PI};
        let z = [0.0, 0.0, 1.0];
        let off = |v: [f64; 2], w: f64, sense: f64| {
            let torus = Surface::Torus {
                frame: Frame {
                    origin: [0.0; 3],
                    x_axis: [1.0, 0.0, 0.0],
                    y_axis: [0.0, 1.0, 0.0],
                },
                major_radius: 3.0,
                minor_radius: 1.0,
                tube_start: 0.0,
            };
            let own = [det::cos(w), 0.0, det::sin(w)];
            let at = add([3.0, 0.0, 0.0], own);
            faces_off_axis(
                &torus,
                None,
                [[0.0, 2.0 * PI], v],
                at,
                mul(own, sense),
                [0.0; 3],
                z,
                1e-6,
            )
        };
        assert!(off([0.0, FRAC_PI_2], 0.5, 1.0) && off([-FRAC_PI_2, FRAC_PI_2], 0.5, 1.0));
        assert!(off([FRAC_PI_2, PI], 2.0, -1.0) && off([FRAC_PI_2, 3.0 * FRAC_PI_2], 3.0, -1.0));
        assert!(!off([0.0, FRAC_PI_2], 0.5, -1.0) && !off([FRAC_PI_2, PI], 2.0, 1.0));
        assert!(!off([0.0, 2.0], 0.5, 1.0) && !off([0.0, 2.0 * PI], 0.5, 1.0));
        // a tube of radius 1 run d past its half leaves a pit 1 - cos d deep: 5e-7 at d = 1e-3,
        // within 1e-6; 2e-6 at d = 2e-3, past it
        assert!(off([-FRAC_PI_2 - 1e-3, 0.0], -0.5, 1.0));
        assert!(!off([-FRAC_PI_2 - 2e-3, 0.0], -0.5, 1.0));
    }

    /// The slice certificate reads the silhouette's heights round its loop: a loop that climbs
    /// once and falls once is certified; one that climbs, falls back, climbs again and falls (a
    /// plane between crosses it four times, so some circle meets the solid twice) is not, nor a
    /// silhouette whose vertex three of its edges meet, nor one with a piece level all along, nor a
    /// turn that would carry the solid round onto itself.
    #[test]
    fn the_slice_certificate_counts_the_silhouettes_turns() {
        let surfaces = [Surface::Plane {
            origin: [5.0, 0.0, 0.0],
            u_axis: [0.0, 1.0, 0.0],
            v_axis: [0.3, 0.0, 1.0],
        }];
        let turn = |angle: f64| Motion::Turn {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle,
        };
        let check = |points: &[V], pairs: &[[usize; 2]], angle: f64| {
            let lines: Vec<Curve> = pairs
                .iter()
                .map(|&[a, b]| Curve::Line {
                    start: points[a],
                    end: points[b],
                })
                .collect();
            let edges: Vec<SliceEdge<'_>> = lines
                .iter()
                .zip(pairs)
                .map(|(curve, &vertices)| SliceEdge {
                    curve,
                    interval: [0.0, 1.0],
                    vertices,
                    silhouette: true,
                })
                .collect();
            turn_meets_once_by_slices(&surfaces, points, &edges, &turn(angle))
        };
        let once = [
            [5.0, 0.0, 0.0],
            [5.5, 0.3, 1.0],
            [5.0, 0.6, 2.0],
            [4.5, 0.3, 1.0],
        ];
        let ring = [[0, 1], [1, 2], [2, 3], [3, 0]];
        assert!(check(&once, &ring, 1.0));
        // run the other way round, or from another vertex: the same loop
        assert!(check(&once, &[[1, 0], [2, 1], [3, 2], [0, 3]], 1.0));
        assert!(check(&once, &[[2, 3], [0, 1], [3, 0], [1, 2]], 1.0));
        // nearly a whole revolution with the solid's span
        assert!(!check(&once, &ring, 6.2));
        let twice = [
            [5.0, 0.0, 0.0],
            [5.5, 0.2, 1.0],
            [5.4, 0.4, 0.5],
            [5.2, 0.6, 2.0],
            [4.6, 0.3, 1.0],
        ];
        assert!(!check(
            &twice,
            &[[0, 1], [1, 2], [2, 3], [3, 4], [4, 0]],
            1.0
        ));
        // a fifth edge from a vertex of the loop: not one loop
        let spur = [
            [5.0, 0.0, 0.0],
            [5.5, 0.3, 1.0],
            [5.0, 0.6, 2.0],
            [4.5, 0.3, 1.0],
            [5.2, 0.3, 1.5],
        ];
        assert!(!check(
            &spur,
            &[[0, 1], [1, 2], [2, 3], [3, 0], [1, 4]],
            1.0
        ));
        // an edge level all along
        let level = [
            [5.0, 0.0, 0.0],
            [5.5, 0.3, 1.0],
            [5.0, 0.6, 1.0],
            [4.5, 0.3, 0.5],
        ];
        assert!(!check(&level, &ring, 1.0));
    }

    /// A degree-1 spline from (0, 0, 0) to (0, 0, 4) between two planes turns between them as the
    /// line does (a lofted bar's edges are such splines); a spline whose middle point stands off
    /// that line, or one that runs back along it, is no line.
    #[test]
    fn a_straight_spline_turns_its_faces_as_its_line_does() {
        let plane = |u: V, v: V| Surface::Plane {
            origin: [0.0; 3],
            u_axis: u,
            v_axis: v,
        };
        let (a, b) = (
            plane([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            plane([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        );
        let spline = |points: Vec<V>| Curve::Spline {
            knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
            points,
        };
        let straight = spline(vec![[0.0; 3], [0.0, 0.0, 2.0], [0.0, 0.0, 4.0]]);
        assert!(edge_turn_constant(&straight, [&a, &b]));
        let bent = spline(vec![[0.0; 3], [0.1, 0.0, 2.0], [0.0, 0.0, 4.0]]);
        assert!(!edge_turn_constant(&bent, [&a, &b]));
        let back = spline(vec![[0.0; 3], [0.0, 0.0, 5.0], [0.0, 0.0, 4.0]]);
        assert!(!edge_turn_constant(&back, [&a, &b]));
    }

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

    /// The wall a slide sweeps moves along itself when it is slid the same way or back again; a
    /// slide leaning off its lines, and a wall whose lines are not parallel, have no closed form.
    #[test]
    fn a_slid_wall_slid_again_moves_along_itself() {
        let by = [0.9, -2.3, 6.7];
        let edges = [
            Curve::Spline {
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                points: vec![
                    [0.0, 0.0, 0.0],
                    [1.3, 2.9, 0.43],
                    [3.7, -1.9, 1.1],
                    [4.7, 0.7, 0.37],
                ],
            },
            Curve::RationalSpline {
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                homogeneous: vec![
                    [4.3, 0.0, 0.23, 1.0],
                    [0.7 * 4.3, 0.7 * 3.7, 0.7 * 0.9, 0.7],
                    [0.0, 3.7, 1.3, 1.0],
                ],
            },
        ];
        let slid = |s: &Surface, d: V| {
            characteristic(
                s,
                &Motion::Slide { by: d },
                Reach {
                    points: &[],
                    bulge: 0.0,
                },
            )
        };
        for edge in &edges {
            let s = wall(&Motion::Slide { by }, edge, [0.0, 1.0], 1e-6).unwrap();
            assert_eq!(slid(&s, by), Ok(Characteristic::Along));
            assert_eq!(slid(&s, mul(by, -0.37)), Ok(Characteristic::Along));
            assert_eq!(slid(&s, [0.9, -2.3, 6.7001]), Err(Refusal::SurfaceKind));
            // one line turned off the others
            let mut bent = s;
            match &mut bent {
                Surface::Spline { points, .. } => points[1][1][0] += 1e-4,
                Surface::RationalSpline { homogeneous, .. } => homogeneous[1][1][0] += 1e-4,
                _ => unreachable!(),
            }
            assert_eq!(slid(&bent, by), Err(Refusal::SurfaceKind));
        }
        // the same lines, one of them with a weight that changes along it: at equal parameters the
        // points of the lines no longer move alike
        let mut uneven = wall(&Motion::Slide { by }, &edges[1], [0.0, 1.0], 1e-6).unwrap();
        let Surface::RationalSpline { homogeneous, .. } = &mut uneven else {
            unreachable!()
        };
        homogeneous[1][1] = homogeneous[1][1].map(|x| x * (1.0 + 5e-13));
        assert_eq!(slid(&uneven, by), Err(Refusal::SurfaceKind));
    }

    /// An arc cut out of a circle is carried on to whole arcs, the same points at the same
    /// parameters; a whole arc, and one that leans across the slide, are left as they are.
    #[test]
    fn a_cut_arc_is_made_whole_for_its_wall() {
        let r = 7.3;
        let c = core::f64::consts::FRAC_1_SQRT_2;
        // two quarters over [0, 2], in the plane z = 1.9
        let whole = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
            homogeneous: [
                [r, 0.0, 1.0],
                [r * c, r * c, c],
                [0.0, r, 1.0],
                [-r * c, r * c, c],
                [-r, 0.0, 1.0],
            ]
            .iter()
            .map(|h| [h[0], h[1], 1.9 * h[2], h[2]])
            .collect(),
        };
        let at = |curve: &Curve, t: f64| {
            let p = crate::eval::CurveEval::new(curve)
                .unwrap()
                .point(t)
                .unwrap();
            [p.x, p.y, p.z]
        };
        assert_eq!(slide_wall_curve([0.0, 0.0, 5.7], &whole, [0.0, 2.0]), None);
        for [a, b] in [[0.63, 1.41], [0.23, 0.57], [0.0, 1.17], [1.31, 1.83]] {
            let cut = cut_curve(&whole, a, b);
            let made = slide_wall_curve([0.0, 0.0, -5.7], &cut, [a, b]).unwrap();
            for i in 0..=8 {
                let t = a + (b - a) * f64::from(i) / 8.0;
                assert!(norm(sub(at(&made, t), at(&whole, t))) < 1e-13 * r);
            }
            let Curve::RationalSpline { homogeneous, .. } = &made else {
                unreachable!()
            };
            // each span's end weights are one
            for h in homogeneous.windows(3).step_by(2) {
                assert!((h[0][3] - h[2][3]).abs() < 1e-13);
            }
            assert_eq!(slide_wall_curve([0.67, 0.0, 5.7], &cut, [a, b]), None);
        }
        // the end of a quarter grows by one over the part of it that is left, and at most 64 times,
        // whichever end that is
        for (left, carried_on) in [(0.016, true), (0.0155, false)] {
            for [a, b] in [[0.0, left], [1.0 - left, 1.0]] {
                let cut = cut_curve(&whole, a, b);
                let made = slide_wall_curve([0.0, 0.0, 5.7], &cut, [a, b]);
                assert_eq!(made.is_some(), carried_on, "[{a}, {b}]");
            }
        }
    }

    /// Two arcs of different circles, joined smoothly and each cut at its free end, are no arc.
    #[test]
    fn arcs_of_two_circles_are_not_carried_on() {
        let c = core::f64::consts::FRAC_1_SQRT_2;
        // a quarter of radius r about the origin, then one of radius q about (0, r - q)
        let two = |r: f64, q: f64| Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
            homogeneous: [
                [r, 0.0, 1.0],
                [r * c, r * c, c],
                [0.0, r, 1.0],
                [-q * c, r * c, c],
                [-q, r - q, 1.0],
            ]
            .iter()
            .map(|h| [h[0], h[1], 1.9 * h[2], h[2]])
            .collect(),
        };
        let carried_on = |r: f64, q: f64| {
            let cut = cut_curve(&two(r, q), 0.23, 1.61);
            slide_wall_curve([0.0, 0.0, 5.7], &cut, [0.23, 1.61]).is_some()
        };
        assert!(carried_on(7.3, 7.3));
        assert!(!carried_on(7.3, 4.1));
        assert!(!carried_on(7.3, 7.3001));
    }

    /// The part over `[a, b]` of a quadratic of whole-number spans.
    fn cut_curve(curve: &Curve, a: f64, b: f64) -> Curve {
        let Curve::RationalSpline { homogeneous, .. } = curve else {
            unreachable!()
        };
        let mut breaks = vec![a];
        breaks.extend((0..3).map(f64::from).filter(|&k| k > a && k < b));
        breaks.push(b);
        let mut net: Vec<[f64; 4]> = Vec::new();
        for w in breaks.windows(2) {
            let i = (0.5 * (w[0] + w[1])).floor();
            let h = &homogeneous[2 * i as usize..][..3];
            let f = |x: f64, y: f64| {
                core::array::from_fn(|k| {
                    (1.0 - x) * (1.0 - y) * h[0][k]
                        + (x * (1.0 - y) + y * (1.0 - x)) * h[1][k]
                        + x * y * h[2][k]
                })
            };
            let (s, e) = (w[0] - i, w[1] - i);
            net.truncate(net.len().saturating_sub(1));
            net.extend([f(s, s), f(s, e), f(e, e)]);
        }
        let mut knots = vec![a];
        knots.extend(breaks.iter().flat_map(|&k| [k, k]));
        knots.push(b);
        Curve::RationalSpline {
            knots,
            homogeneous: net,
        }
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

    /// A box's top edge along +x, the top (normal +z) its first face and the +y side (normal +y)
    /// its second: the top's boundary, seen from above, runs round it along -x, so with the
    /// derivative +x it runs against it. Convex either way round; with the side facing -y (a
    /// floor meeting the wall beyond it) concave; a floor whose neighbour is tangent to it
    /// (normals equal) tangent, which `edge_convex` takes as convex; a derivative of zero has no
    /// sense.
    #[test]
    fn an_edge_sense_is_convex_concave_or_tangent() {
        let (top, side, x) = ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
        let back = [-1.0, 0.0, 0.0];
        assert_eq!(
            edge_sense(top, side, x, false, [0.0; 2]),
            Some(EdgeSense::Convex)
        );
        assert_eq!(
            edge_sense(top, side, back, true, [0.0; 2]),
            Some(EdgeSense::Convex)
        );
        let wall = [0.0, -1.0, 0.0];
        assert_eq!(
            edge_sense(top, wall, x, false, [0.0; 2]),
            Some(EdgeSense::Concave)
        );
        assert_eq!(
            edge_sense(top, top, x, false, [0.0; 2]),
            Some(EdgeSense::Tangent)
        );
        assert!(edge_convex(top, top, x, false));
        assert!(!edge_convex(top, wall, x, false));
        // a turn of 1e-6 within normals known to 1e-6 each is tangent, and convex when exact
        let tilted = [0.0, 1e-6, 1.0];
        assert_eq!(
            edge_sense(top, tilted, x, false, [1e-6; 2]),
            Some(EdgeSense::Tangent)
        );
        assert_eq!(
            edge_sense(top, tilted, x, false, [0.0; 2]),
            Some(EdgeSense::Convex)
        );
        assert_eq!(edge_sense(top, side, [0.0; 3], false, [0.0; 2]), None);
        assert!(!edge_convex(top, side, [0.0; 3], false));
    }
}

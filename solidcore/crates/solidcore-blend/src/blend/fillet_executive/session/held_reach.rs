//! How far the chamfer of a closed rim reaches from its own edge where its size is held at every
//! station, and so which two such chamfers cannot meet (solidcraft#45217).
//!
//! Upstream: not in SMLib. The preparation held a rim's size all round only where no other blend
//! of the call lay near on a face of it, "near" being twice the two sizes together: a distance
//! chosen, not derived. Two rims nearer than that kept one offset each and came out narrow, though
//! most of them have room. Here the room is worked out from the faces.
//!
//! # The faces
//!
//! Every edge of the rim lies between one face `A`, a plane, a round cylinder or a ball, and a wall
//! `B` made of straight lines: along one direction `z`, the same for all its walls (a cylinder along
//! its axis, a straight extrusion, or a plane beside one of those), or, where all its walls are one
//! cone, through that cone's apex, `z` then the direction of the line. Along each such line `B` has
//! one tangent plane, on a cone as far as its apex. The walls meet smoothly at the rim's joints, along
//! a line of both, and the rim is closed: so the line through a point of a wall ends on the rim.
//!
//! # One station
//!
//! The ball of a station touches `A` at `F` and `B` at `W`. The tangent planes there meet in a
//! line, and the setbacks are how far `F` and `W` lie from its foot `X`, the same for both as the
//! three lie in the plane square to it; neither is more than `d`, the larger distance asked. Let
//! `n` be `A`'s unit normal at `F`, `b` that of `B` at `W`, `g = b x z`, `Z = |n . z|`, not 0, and
//! `q = |n . g| / Z`, which is at most `sqrt(1 - Z^2) / Z` whatever `b` is.
//!
//! The line of `B` through `W` lies in `B`'s tangent plane and so meets the line of the two planes,
//! at `E'` say. Going along `z` by `t` goes `t Z / s` across that line and `t |n . g| / s` along
//! it, with `s = |n x b|`, `s^2 = (n . g)^2 + Z^2`. So `E'` is at most `d q` from `X`, and both
//! `F` and `W` are at most `d sqrt(1 + q^2)` from `E'`.
//!
//! - Where `A` is a plane, `E'` is on `A` and on `B`: it is a point `E` of the edge.
//! - Where `A` is a cylinder of radius `R` about `a`, the line goes on from `E'` to a point `E` of
//!   the edge. With `c` the length of `E - F` square to `a`, a chord of `A`'s circle, `E` is
//!   `c^2 / (2 R)` below the tangent plane, so it is `c^2 / (2 R Z)` from `E'`. `E' - F` goes at
//!   most `d |n . (b x a)| / s + d q |a . b| / s` across `a` in the tangent plane, and at most
//!   `d sqrt(1 + q^2)`. So `c <= f(c)`, `f(c)` the lesser of those and `c^2 / (2 R Z)` together.
//!   `n` is `A`'s normal at `E` turned about `a` by the angle whose chord is `c`.
//! - Where `A` is a ball of radius `R`, `c` is the length of `E - F` itself, a chord of the ball: `E`
//!   is `c^2 / (2 R)` below the tangent plane again, whichever way `F` lies, so `c <= f(c)` with
//!   `f(c) = d sqrt(1 + q^2) + c^2 / (2 R Z)`. `n = (F - o) / R` with `o` the ball's centre is
//!   `A`'s normal at `E` moved by `c / R`.
//!
//! So `F`, `W` and the flat between them lie within `reach = d sqrt(1 + q^2) + c^2 / (2 R Z)` of
//! `E`. On a cone `W` lies on the line through `E` no farther from it than that, so where the apex is
//! farther the line's one tangent plane is `B`'s at both.
//!
//! Where `A` is a cylinder and `B` a flat end of it, square to `a`, no line of `B` need be chosen:
//! the ball's two feet and its centre lie in one plane through `a`, with the point `E` of the edge
//! there, and `F` and `W` are their setbacks from it. The reach is `d`, and as the faces are square
//! all round, one offset for the whole rim is as wide as asked.
//!
//! # The whole band
//!
//! Take a `C` with `f < C` for every `n` turned by no more than `C`'s angle. No station of `E`, at
//! this size or a smaller one, has `c = C`, as `f` only falls with the size. At size 0 `c` is 0, so
//! on the band that grows from the edge as the size does `c < C` always. The stations of all the
//! sizes up to the one asked sweep what the chamfer takes or fills, and its strips of `A` and `B`:
//! all of it lies within `reach` of the edge, on whichever face it is. Two rims whose points are
//! farther apart than their two reaches there have chamfers that share no point.
//!
//! # What is worked out
//!
//! The reach over a piece of the edge is an upper bound over the box of the piece's control hull,
//! in interval arithmetic, and the distance of two pieces a lower bound between their boxes; pieces
//! are halved until every pair is told apart, or two of them too small to tell are not. Nothing is
//! read at chosen points, so what is said to be apart is. All else (a cone, a torus or a spline as
//! `A`, a bent wall, a cone's wall beside another, a rim whose walls meet in a crease) has no
//! [`HeldRim`], and the preparation does with it as before.

use super::{aabb_distance_lower, piece_hull_box};
use crate::blend::fillet_section::interval::box3::{self, add, cross, dot, scale, subtract};
use crate::blend::fillet_section::interval::{round_up, Ivl};
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::math::Vec3;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::{edge, Brep, EdgeId, FaceId, VertexId};
use crate::Kernel;

const OP: &str = "blend::fillet_executive::session::held_reach";

/// The rounding of a unit vector's component, and of a dot of two unit vectors.
const UNIT_ROUNDING: f64 = 64.0 * f64::EPSILON;

/// How many pairs of pieces [`chamfers_apart`] bounds before it leaves two rims undecided.
const MAX_PAIRS: usize = 4096;

/// How many trials [`HeldRim::settled`] makes to find a `C` that `f` stays under. Only the search
/// is bounded by it: a `C` is taken by the inequality alone.
const TRIALS: usize = 64;

/// A vector whose components are known to lie in intervals.
type Within = box3::Box3;

/// The point `p`, exactly.
fn point(p: Vec3) -> Within {
    box3::boxed(p.to_array())
}

/// The unit vector `p`, with its rounding.
fn unit(p: Vec3) -> Within {
    [p.x, p.y, p.z].map(|x| Ivl::checked(x - UNIT_ROUNDING, x + UNIT_ROUNDING))
}

/// The face `A` of the module documentation.
#[derive(Clone, Copy, Debug)]
enum Shared {
    Flat {
        normal: Vec3,
    },
    Ball {
        centre: Vec3,
        radius: f64,
    },
    Round {
        origin: Vec3,
        axis: Vec3,
        radius: f64,
    },
}

/// The straight lines a rim's walls are made of.
#[derive(Clone, Copy, Debug)]
enum Lines {
    /// All along this unit vector.
    Along(Vec3),
    /// Through the apex of the one cone the walls are.
    Apex(Taper),
    /// None chosen: the rim is the flat end of a round `A`.
    FlatEnd,
}

/// The cone about the unit `axis` through `origin`, of radius `radius + slope h` at `h` along it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Taper {
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    slope: f64,
}

/// What is known of a cone along the line through a point of it ([`Taper::at`]).
struct Slant {
    /// The line's direction.
    ruling: Within,
    /// The cone's unit normal along it, where that is known.
    normal: Option<Within>,
    /// A lower bound of how far the apex is.
    to_apex: f64,
}

impl Taper {
    /// The line through a point of the cone in `at`; `None` where the apex can be there.
    fn at(&self, at: Within) -> Option<Slant> {
        // the slope is a tangent worked out from an angle, with its rounding
        let slope = Ivl::from(self.slope) * Ivl::checked(1.0 - UNIT_ROUNDING, 1.0 + UNIT_ROUNDING);
        let axis = unit(self.axis);
        let from = subtract(at, point(self.origin));
        // `at` from the apex, which is `radius / slope` back along the axis
        let from_apex = add(from, scale(axis, Ivl::from(self.radius) / slope));
        let far = box3::norm(from_apex);
        if !(far.lo > 0.0 && far.is_finite()) {
            return None;
        }
        let out = subtract(from, scale(axis, dot(from, axis)));
        let round = box3::norm(out);
        // the gradient of the distance to the axis less the radius there, made unit
        let steep = (Ivl::from(1.0) + slope.square()).sqrt();
        let normal = subtract(out.map(|x| x / round), scale(axis, slope)).map(|x| x / steep);
        Some(Slant {
            ruling: from_apex.map(|x| x / far),
            normal: (round.lo > 0.0 && normal.iter().all(|x| x.is_finite())).then_some(normal),
            to_apex: far.lo,
        })
    }
}

/// A wall `B` of the module documentation.
#[derive(Clone, Copy, Debug)]
enum Wall {
    /// A plane along the rulings.
    Flat { normal: Vec3 },
    /// A cylinder about the line through `origin` along them.
    Round { origin: Vec3, radius: f64 },
    /// Any other extrusion: its normal is known only to be square to them.
    Ruled,
    /// A cone, whose lines meet in its apex.
    Tapered(Taper),
}

impl Wall {
    /// The wall on `surface`, with the direction of its rulings where it has one of its own (a
    /// plane has them in every direction in it, a cone in none); `None` for a surface that is no
    /// such wall.
    fn of(surface: &Surface) -> Option<(Self, Option<Vec3>)> {
        match AnalyticSupport::of(surface).map(|a| a.implicit()) {
            Some(Implicit::Plane { normal, .. }) => Some((Self::Flat { normal }, None)),
            Some(Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            }) if tan_angle == 0.0 && radius > 0.0 => {
                Some((Self::Round { origin, radius }, Some(axis)))
            }
            Some(Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            }) if tan_angle != 0.0 && tan_angle.is_finite() => Some((
                Self::Tapered(Taper {
                    origin,
                    axis,
                    radius,
                    slope: tan_angle,
                }),
                None,
            )),
            Some(_) => None,
            None => match surface.kind() {
                SurfaceKind::SurfOfExtrusion(e) => {
                    Some((Self::Ruled, Some(e.extrusion_vector().unitize().ok()?)))
                }
                SurfaceKind::BSpline(s) => Some((Self::Ruled, Some(straight_rows(s)?))),
                _ => None,
            },
        }
    }

    /// Its unit normal along the ruling through a point of it in `at`, where that is known.
    fn normal(&self, at: Within, ruling: Within) -> Option<Within> {
        match *self {
            Self::Flat { normal } => Some(unit(normal)),
            Self::Round { origin, radius } => {
                let from = subtract(at, point(origin));
                let out = subtract(from, scale(ruling, dot(from, ruling)));
                Some(out.map(|x| x / Ivl::from(radius)))
            }
            Self::Ruled | Self::Tapered(_) => None,
        }
    }
}

/// The direction a B-spline surface is extruded in, where it is an extrusion: straight one way
/// between two rows of control points, the one the other moved by one vector to within the rounding
/// of their coordinates, their weights the same.
fn straight_rows(surface: &BSplineSurface) -> Option<Vec3> {
    let net = surface.control_point_net().ok()?;
    let (across, step, count) = if surface.degree(SurfParamType::U) == 1 && net.u_count == 2 {
        (net.v_count, 1, net.v_count)
    } else if surface.degree(SurfParamType::V) == 1 && net.v_count == 2 {
        (1, 2, net.u_count)
    } else {
        return None;
    };
    let size = net.points.iter().fold(0.0_f64, |m, p| {
        m.max(p.x.abs()).max(p.y.abs()).max(p.z.abs())
    });
    let mut by: Option<Vec3> = None;
    for i in 0..count {
        let (near, far) = (i * step, i * step + across);
        if !net.weights.is_empty() && net.weights.get(near)? != net.weights.get(far)? {
            return None;
        }
        let moved = *net.points.get(far)? - *net.points.get(near)?;
        let first = *by.get_or_insert(moved);
        // (a length that is no number fails it too)
        let same = (moved - first).length() <= UNIT_ROUNDING * size;
        if !same {
            return None;
        }
    }
    by?.unitize().ok()
}

/// A closed rim whose chamfer reaches no farther from it than the module documentation works out.
#[derive(Clone, Debug)]
pub(super) struct HeldRim {
    shared: Shared,
    lines: Lines,
    /// The larger distance asked.
    setback: f64,
    sides: Vec<(EdgeId, Wall)>,
    /// How far a point of the edges' curves may lie off the faces: their tolerance.
    off: f64,
}

impl HeldRim {
    /// The closed rim of `edges`, chamfered `setback` or less along each face, `shared` being the
    /// face `A` of every edge of it. `None` where the faces are not those of the module
    /// documentation.
    ///
    /// # Errors
    ///
    /// Those of the topology reads; a cancellation.
    pub(super) fn of(
        k: &Kernel,
        b: &mut Brep,
        edges: &[EdgeId],
        shared: FaceId,
        setback: f64,
    ) -> Result<Option<Self>> {
        if !(setback.is_finite() && setback > 0.0) {
            return Ok(None);
        }
        let Some(face) = shared_face(b, shared)? else {
            return Ok(None);
        };
        let (mut sides, mut walls) = (Vec::new(), Vec::new());
        let mut ruling: Option<Vec3> = None;
        let mut off = 0.0_f64;
        for &id in edges {
            let faces = edge::faces(b, id, None)?;
            let (true, &[one, other]) = (faces.contains(&shared), faces.as_slice()) else {
                return Ok(None);
            };
            let of = if one == shared { other } else { one };
            let Some(surface) = crate::topology::face::p2::surface(b, of)? else {
                return Ok(None);
            };
            let Some((wall, own)) = Wall::of(surface) else {
                return Ok(None);
            };
            if let Some(own) = own {
                let along = *ruling.get_or_insert(own);
                let parallel = along.cross(own).length() <= UNIT_ROUNDING;
                if !parallel {
                    return Ok(None);
                }
            }
            off = off.max(edge::tolerance(b, id)?);
            sides.push((id, wall));
            walls.push((id, of));
        }
        let tapers: Vec<Taper> = sides
            .iter()
            .filter_map(|(_, wall)| match *wall {
                Wall::Tapered(taper) => Some(taper),
                _ => None,
            })
            .collect();
        if let Some(&taper) = tapers.first() {
            // one cone all round, or the lines of two walls can part at their joint
            let one_cone = tapers.len() == sides.len() && tapers.iter().all(|t| *t == taper);
            if !one_cone || !walls_meet_smoothly(k, b, &walls)? {
                return Ok(None);
            }
            return Ok(Some(Self {
                shared: face,
                lines: Lines::Apex(taper),
                setback,
                sides,
                off,
            }));
        }
        let Some(ruling) = ruling else {
            let flat_end = sides.iter().all(|(_, wall)| match (*wall, face) {
                (Wall::Flat { normal }, Shared::Round { axis, .. }) => {
                    normal.cross(axis).length() <= UNIT_ROUNDING
                }
                _ => false,
            });
            return Ok(flat_end.then_some(Self {
                shared: face,
                lines: Lines::FlatEnd,
                setback,
                sides,
                off,
            }));
        };
        let along_the_planes = sides.iter().all(|(_, wall)| match *wall {
            Wall::Flat { normal } => normal.dot(ruling).abs() <= UNIT_ROUNDING,
            Wall::Round { .. } | Wall::Ruled | Wall::Tapered(_) => true,
        });
        if !along_the_planes || !walls_meet_smoothly(k, b, &walls)? {
            return Ok(None);
        }
        Ok(Some(Self {
            shared: face,
            lines: Lines::Along(ruling),
            setback,
            sides,
            off,
        }))
    }

    /// Whether the size asked is measured at the edge itself on every station: `A` is a plane, so
    /// both faces keep one tangent plane from the edge to the feet.
    pub(super) fn on_a_plane(&self) -> bool {
        matches!(self.shared, Shared::Flat { .. })
    }

    /// Whether `A` is a ball.
    pub(super) fn on_a_ball(&self) -> bool {
        matches!(self.shared, Shared::Ball { .. })
    }

    /// Whether the rim is the flat end of a round `A`: one offset is as wide as asked all round it.
    pub(super) fn is_a_flat_end(&self) -> bool {
        matches!(self.lines, Lines::FlatEnd)
    }

    /// An upper bound of the reach of every station whose `E` is in `at`, beside `wall`; `None`
    /// where none is found (`Z` can be 0 there, or no `C` is found, or a cone's apex is in reach).
    fn reach(&self, wall: &Wall, at: &Extent3d) -> Option<f64> {
        let off = self.off;
        let at = [
            Ivl::checked(at.min.x - off, at.max.x + off),
            Ivl::checked(at.min.y - off, at.max.y + off),
            Ivl::checked(at.min.z - off, at.max.z + off),
        ];
        match self.lines {
            Lines::FlatEnd => Some(self.setback),
            Lines::Along(ruling) => {
                let ruling = unit(ruling);
                self.reach_along(at, ruling, wall.normal(at, ruling))
            }
            Lines::Apex(taper) => {
                let line = taper.at(at)?;
                self.reach_along(at, line.ruling, line.normal)
                    .filter(|&reach| reach < line.to_apex)
            }
        }
    }

    /// [`Self::reach`] where the wall's line through a point in `at` goes along `ruling` and its
    /// normal there is `normal`, where that is known.
    fn reach_along(&self, at: Within, ruling: Within, normal: Option<Within>) -> Option<f64> {
        let d = Ivl::from(self.setback);
        let (origin, axis, radius) = match self.shared {
            Shared::Flat { normal: n } => {
                let lean = Lean::of(unit(n), ruling, normal, None)?;
                let reach = (d * lean.slant()).hi;
                return reach.is_finite().then_some(reach);
            }
            Shared::Ball { centre, radius } => {
                let out = subtract(at, point(centre)).map(|x| x / Ivl::from(radius));
                // both `f(c)` and the reach
                return self.settled(|c| {
                    let turn = round_up(c / radius);
                    let n = out.map(|x| x + Ivl::new(-turn, turn));
                    let lean = Lean::of(n, ruling, normal, None)?;
                    let below = Ivl::from(c).square()
                        / (Ivl::from(2.0) * Ivl::from(radius) * Ivl::from(lean.up));
                    let reach = (d * lean.slant() + below).hi;
                    reach.is_finite().then_some((reach, reach))
                });
            }
            Shared::Round {
                origin,
                axis,
                radius,
            } => (point(origin), unit(axis), Ivl::from(radius)),
        };
        let from = subtract(at, origin);
        let out = subtract(from, scale(axis, dot(from, axis))).map(|x| x / radius);
        let turned = cross(axis, out);
        // `f(c)` and the reach for every station with `c` at most `c`
        self.settled(|c| {
            // the sine of half the angle whose chord is `c`, and from it the angle's
            let half = Ivl::from(c) / (Ivl::from(2.0) * radius);
            let square = half.square();
            // past a quarter turn the sine falls again
            let within_a_quarter = square.hi <= 0.5;
            if !within_a_quarter {
                return None;
            }
            let one = Ivl::from(1.0);
            let sine = (Ivl::from(2.0) * half * (one - square).sqrt()).hi;
            let cosine = (one - Ivl::from(2.0) * square).lo;
            let n = add(
                scale(out, Ivl::new(cosine, 1.0)),
                scale(turned, Ivl::new(-sine, sine)),
            );
            let lean = Lean::of(n, ruling, normal, Some(axis))?;
            let below = Ivl::from(c).square() / (Ivl::from(2.0) * radius * Ivl::from(lean.up));
            let across = (d * Ivl::from(lean.across) + below).hi;
            let reach = (d * lean.slant() + below).hi;
            (across.is_finite() && reach.is_finite()).then_some((across, reach))
        })
    }

    /// The reach for a `C` with `f < C`, `bounds` giving an upper bound of `f(c)` and of the reach for
    /// every station with `c` at most the one it is given; `None` where none is found.
    fn settled(&self, bounds: impl Fn(f64) -> Option<(f64, f64)>) -> Option<f64> {
        let mut c = 0.0;
        for _ in 0..TRIALS {
            let (across, reach) = bounds(c)?;
            if across < c {
                return Some(reach);
            }
            c = across + self.setback / 64.0;
        }
        None
    }
}

/// How `A` leans against the rulings, for every pair of normals in a pair of boxes.
struct Lean {
    /// A lower bound of `Z`, over 0.
    up: f64,
    /// An upper bound of `q`.
    along: f64,
    /// An upper bound of how far `E' - F` goes across `A`'s axis, for a setback of 1.
    across: f64,
}

impl Lean {
    /// `n` is `A`'s normal, `b` the wall's where it is known, `axis` that of a round `A`. `None`
    /// where `Z` may be 0.
    fn of(n: Within, ruling: Within, b: Option<Within>, axis: Option<Within>) -> Option<Self> {
        let up = dot(n, ruling);
        let least = up.mig();
        if least == 0.0 {
            return None;
        }
        let z = Ivl::from(least);
        let mut along = ((Ivl::from(1.0) - z.square()).sqrt() / z).hi;
        let mut turn = None;
        if let Some(b) = b {
            let beside = dot(n, cross(b, ruling));
            along = along.min((beside / up).mag());
            turn = Some((b, beside));
        }
        if !along.is_finite() {
            return None;
        }
        let mut across = Self::slant_of(along).hi;
        if let (Some((b, beside)), Some(axis)) = (turn, axis) {
            // `s`, from below
            let s = (Ivl::from(beside.mig()).square() + z.square()).sqrt().lo;
            if s > 0.0 {
                let share = |x: Ivl| (Ivl::from(x.mag()) / Ivl::from(s)).hi.min(1.0);
                let setback = share(dot(n, cross(b, axis)));
                let run = Ivl::from(share(dot(axis, b))) * Ivl::from(along);
                across = across.min((Ivl::from(setback) + run).hi);
            }
        }
        Some(Self {
            up: least,
            along,
            across,
        })
    }

    /// `sqrt(1 + q^2)`.
    fn slant(&self) -> Ivl {
        Self::slant_of(self.along)
    }

    fn slant_of(along: f64) -> Ivl {
        (Ivl::from(1.0) + Ivl::from(along).square()).sqrt()
    }
}

/// `face` as the module documentation's `A`; `None` where it is no plane, cylinder or ball.
fn shared_face(b: &Brep, face: FaceId) -> Result<Option<Shared>> {
    let Some(surface) = crate::topology::face::p2::surface(b, face)? else {
        return Ok(None);
    };
    Ok(match AnalyticSupport::of(surface).map(|a| a.implicit()) {
        Some(Implicit::Plane { normal, .. }) => Some(Shared::Flat { normal }),
        Some(Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        }) if tan_angle == 0.0 && radius > 0.0 => Some(Shared::Round {
            origin,
            axis,
            radius,
        }),
        Some(Implicit::Sphere { centre, radius }) if radius > 0.0 => {
            Some(Shared::Ball { centre, radius })
        }
        _ => None,
    })
}

/// Whether the walls beside the edges of a rim (`walls`: each edge with its wall) have one normal,
/// to within the rounding of two unit vectors' dot, wherever two ends of its edges meet: the two
/// ends of a rim of one closed edge too. No where one cannot be read.
///
/// # Errors
///
/// Those of the topology reads; a cancellation.
fn walls_meet_smoothly(k: &Kernel, b: &mut Brep, walls: &[(EdgeId, FaceId)]) -> Result<bool> {
    let mut ends: Vec<(VertexId, Vec3)> = Vec::new();
    for &(id, wall) in walls {
        let mut beside = None;
        for eu in edge::edgeuses(b, id, None, None)? {
            if eu1::face(b, eu)? == Some(wall) {
                beside = Some(eu);
            }
        }
        let (Some(eu), (Some(start), Some(end))) = (beside, edge::start_end_vertices(b, id)?)
        else {
            return Ok(false);
        };
        let interval = b.edge(id)?.interval;
        for (vertex, t) in [(start, interval.min()), (end, interval.max())] {
            let normal = match evaluate_binormal(k, b, eu, t, false, &BinormalOptions::default()) {
                Ok(at) => at.face_normal.unitize(),
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => return Ok(false),
            };
            let Ok(normal) = normal else {
                return Ok(false);
            };
            // (one wall can be turned over against the next: the line of the normal counts)
            let smooth = ends
                .iter()
                .filter(|(at, _)| *at == vertex)
                .all(|(_, other)| 1.0 - normal.dot(*other).abs() <= UNIT_ROUNDING);
            if !smooth {
                return Ok(false);
            }
            ends.push((vertex, normal));
        }
    }
    Ok(true)
}

/// A piece of a rim's edge, with the box that holds it and how far its chamfer reaches from it.
#[derive(Clone, Copy)]
struct Piece<'a> {
    rim: &'a HeldRim,
    wall: &'a Wall,
    curve: &'a Curve,
    over: Extent1d,
    within: Extent3d,
    reach: Option<f64>,
}

impl<'a> Piece<'a> {
    fn of(rim: &'a HeldRim, wall: &'a Wall, curve: &'a Curve, over: Extent1d) -> Option<Self> {
        let within = piece_hull_box(curve, &over)?;
        Some(Self {
            rim,
            wall,
            curve,
            over,
            within,
            reach: rim.reach(wall, &within),
        })
    }

    fn size(&self) -> f64 {
        self.within.size().length()
    }

    fn halves(&self) -> Option<[Self; 2]> {
        let middle = self.over.evaluate(0.5);
        let half = |over| Self::of(self.rim, self.wall, self.curve, over);
        Some([
            half(Extent1d::from_min_max(self.over.min(), middle))?,
            half(Extent1d::from_min_max(middle, self.over.max()))?,
        ])
    }
}

/// Whether the chamfers of the rims `one` and `other`, both held at their sizes, are proved more
/// than `room` apart everywhere: every point of the one's edge is farther from every point of the
/// other's than their two reaches there and `room` together. Two pieces both smaller than `room`
/// that are not told apart have no more than that between them, and the answer is no; so it is where
/// the pieces run out ([`MAX_PAIRS`]) or an edge has no curve to box.
///
/// # Errors
///
/// Those of the topology reads; a cancellation.
pub(super) fn chamfers_apart(
    k: &Kernel,
    b: &Brep,
    one: &HeldRim,
    other: &HeldRim,
    room: f64,
) -> Result<bool> {
    let mut whole: [Vec<Piece<'_>>; 2] = [Vec::new(), Vec::new()];
    for (rim, pieces) in [one, other].into_iter().zip(&mut whole) {
        for (id, wall) in &rim.sides {
            let edge = b.edge(*id)?;
            let piece = edge
                .curve
                .as_ref()
                .and_then(|curve| Piece::of(rim, wall, curve, edge.interval));
            let Some(piece) = piece else {
                return Ok(false);
            };
            pieces.push(piece);
        }
    }
    let [ones, others] = whole;
    let mut pairs: Vec<(Piece<'_>, Piece<'_>)> = ones
        .iter()
        .flat_map(|p| others.iter().map(move |q| (*p, *q)))
        .collect();
    let mut bounded = 0;
    while let Some((p, q)) = pairs.pop() {
        k.check_cancelled(OP)?;
        if let (Some(r0), Some(r1)) = (p.reach, q.reach) {
            let needed = round_up(round_up(r0 + r1) + room);
            if aabb_distance_lower(&p.within, &q.within) > needed {
                continue;
            }
        }
        bounded += 1;
        if bounded > MAX_PAIRS || p.size().max(q.size()) <= room {
            return Ok(false);
        }
        let first = p.size() >= q.size();
        let Some(halves) = (if first { p.halves() } else { q.halves() }) else {
            return Ok(false);
        };
        pairs.extend(halves.map(|half| if first { (half, q) } else { (p, half) }));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;

    fn at(x: f64, y: f64, z: f64) -> Extent3d {
        Extent3d::from_point(Vec3::new(x, y, z))
    }

    fn rim(shared: Shared, setback: f64) -> HeldRim {
        HeldRim {
            shared,
            lines: Lines::Along(Vec3::new(0.0, 0.0, 1.0)),
            setback,
            sides: Vec::new(),
            off: 0.0,
        }
    }

    /// A wall along z under a plane that rises 0.4 along x, at the point (10, 0). A wall square to
    /// x there falls away from the plane the most: `q = 0.4`, and the reach is `sqrt(1.16)` of the
    /// setback, as for a wall whose normal is not known. One square to y has `q = 0`: the reach is
    /// the setback. Under a plane along the wall there is none.
    #[test]
    fn a_chamfer_under_a_slope_reaches_its_setback_along_the_slope() {
        let lean = det::sqrt(1.16);
        let slope = Shared::Flat {
            normal: Vec3::new(-0.4 / lean, 0.0, 1.0 / lean),
        };
        let rim_there = rim(slope, 1.3);
        let here = at(10.0, 0.0, 4.0);
        let to = |x: f64, y: f64| Wall::Flat {
            normal: Vec3::new(x, y, 0.0),
        };
        for (wall, want) in [
            (Wall::Ruled, 1.3 * lean),
            (to(0.0, 1.0), 1.3 * lean),
            (to(1.0, 0.0), 1.3),
        ] {
            let reach = rim_there.reach(&wall, &here).unwrap();
            assert!(
                reach >= want && reach < want + 1e-9,
                "{wall:?}: {reach} {want}"
            );
        }
        let along = Shared::Flat {
            normal: Vec3::new(1.0, 0.0, 0.0),
        };
        assert_eq!(rim(along, 1.3).reach(&Wall::Ruled, &here), None);
    }

    /// A pin of radius 6 along z on a bar of radius 15 along x, chamfered 1. Where the pin's rim
    /// runs across the bar's top line the walls are square and the reach is the setback. A quarter
    /// turn on, at y = 6, `Z = sqrt(1 - 0.4^2) = 0.9165`, `q` is 0 at the edge, and the foot on the
    /// bar is the setback round it and the bar's fall to there, about `1 / (30 0.9165) = 0.036`: the
    /// reach is that much over the setback, and a little more for the turn of the normal between the
    /// edge and the foot.
    #[test]
    fn a_chamfer_on_a_round_bar_reaches_little_more_than_its_setback() {
        let bar = Shared::Round {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(1.0, 0.0, 0.0),
            radius: 15.0,
        };
        let rim_there = rim(bar, 1.0);
        let pin = Wall::Round {
            origin: Vec3::new(0.0, 0.0, 0.0),
            radius: 6.0,
        };
        let over = rim_there.reach(&pin, &at(6.0, 0.0, 15.0)).unwrap();
        assert!((1.0..1.01).contains(&over), "{over}");
        let beside = rim_there
            .reach(&pin, &at(0.0, 6.0, det::sqrt(225.0 - 36.0)))
            .unwrap();
        assert!((1.036..1.07).contains(&beside), "{beside}");
    }

    /// A pin of radius 5 along z whose axis is 7 from the centre of a ball of radius 20, chamfered
    /// 1.5. At its far side, (12, 0, 16), the wall's normal and the ball's lie in one plane with z:
    /// `q` is 0 at the edge, `Z = 0.8`, and `c` settles about `1.5 + c^2 / 32`, 1.58. The reach is
    /// that or a little more, for the bound on the ball's normal at the foot is a box of its own
    /// size, in which `Z` falls to 0.72 and `q` rises to 0.11.
    #[test]
    fn a_chamfer_on_a_ball_reaches_past_its_setback_by_the_fall_of_the_ball() {
        let ball = Shared::Ball {
            centre: Vec3::new(0.0, 0.0, 0.0),
            radius: 20.0,
        };
        let pin = Wall::Round {
            origin: Vec3::new(7.0, 0.0, 0.0),
            radius: 5.0,
        };
        let far = rim(ball, 1.5).reach(&pin, &at(12.0, 0.0, 16.0)).unwrap();
        assert!((1.57..1.65).contains(&far), "{far}");
    }

    /// A cone whose radius falls from 5 at z = 0 to 0 at z = 10, chamfered on a plate at z = 0. Its
    /// line at (5, 0, 0) leans 0.5 inwards: `Z = 2 / sqrt(5)`, and the wall's normal is square to the
    /// plate's across the edge, so `q` is 0 and the reach the setback. The apex is `sqrt(125) = 11.18`
    /// from the edge: a chamfer of 12 would reach it, and none is found.
    #[test]
    fn a_chamfer_at_a_cone_reaches_its_setback_and_stops_short_of_the_apex() {
        let plate = Shared::Flat {
            normal: Vec3::new(0.0, 0.0, 1.0),
        };
        let taper = Taper {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 5.0,
            slope: -0.5,
        };
        let here = at(5.0, 0.0, 0.0);
        let to = |setback: f64| {
            let mut rim = rim(plate, setback);
            rim.lines = Lines::Apex(taper);
            rim.reach(&Wall::Tapered(taper), &here)
        };
        let reach = to(2.0).unwrap();
        assert!((2.0..2.0 + 1e-9).contains(&reach), "{reach}");
        assert_eq!(to(12.0), None);
    }
}

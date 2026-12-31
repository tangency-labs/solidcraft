//! A concave chamfer that fills past a wall's rim: for an application that builds a chamfer
//! whose leg along the wall would stand proud of the outside surface past the rim (a groove's
//! floor edges chamfered wider than the groove is deep), clipped there
//! (tangency-labs/solidcraft#2695).
//!
//! Not upstream (solidcore's). The chamfer is what the kernel would build on the walls carried
//! on past the rim, less what then stands outside the outside surface: the outside surface
//! grows over the groove up to the chamfer, the walls the chamfer covers are gone, and no new
//! face appears. A chamfer that removes material is not this: its overflow past a rim is the
//! cliff overflow, built as if the faces went on (the owner's ruling of 2026-10-30, d7).
//!
//! [`plan`] decides where the construction applies and measures it. The edges are concave and
//! share one face, the floor, a plane or a cylinder holding the material that faces out up the
//! direction; every face beside the floor's boundary (the walls, the chamfered edges' and the
//! others') is ruled along one direction ([`FillPastRim::direction`]: a plane holding it, a
//! cylinder about it), as the walls of an extruded cut are; the faces the chamfered edges'
//! walls meet across their rims lie on one outside surface, a plane or a cylinder with the
//! material inside, that the walls rise out through. The application then:
//!
//! 1. builds the groove's column: the floor's outline seen along the direction
//!    ([`FillPastRim::profile`], each boundary edge's wall's trace in a plane square to the
//!    direction: a line on a plane wall's own plane, an arc on a cylinder wall's own circle)
//!    extruded along the direction across the box ([`FillPastRim::levels`]). Its sides are the
//!    walls' own surfaces;
//! 2. fills the groove (the column within the outside surface, [`FillPastRim::inside`]), joins
//!    on the box ([`FillPastRim::bounds`], cut back to each plane the floor meets past the
//!    chain's ends, [`FillPastRim::ends`]) less what lies inside the outside surface, and cuts
//!    the groove again: the column less what lies below the floor ([`FillPastRim::below`]).
//!    Each wall is then one face from the floor up past its rim, on its own surface (a wall
//!    joined on at the rim instead need not merge with the part's own wall into one face, the
//!    part's rim edge being looser than the faces);
//! 3. chamfers the edges on that body: the walls go on past where the chamfer reaches, and it
//!    builds as on unbounded walls;
//! 4. keeps, of what the chamfer adds, what lies inside the outside surface, and joins it to
//!    the body. Where a hole touches the floor's outer boundary, the boundary walk is
//!    split at its repeated topological vertex first. Its simple outside is used to
//!    carry the walls on, with the holes closed. After joining the fill, each hole's
//!    column less the original body is cut away. The backing in the original body
//!    keeps that cut manifold, whereas the fill cut by the hole on its own can have
//!    two lobes touching along a line. Limits at unpicked continuations preserve a
//!    selection of only one side of the touching vertex.
//!
//! The walls' ruling, the floor and the outside surface are read from the surfaces' kinds,
//! exact, or, for a B-spline surface, from the plane or cylinder it is within its face's
//! tolerance (`surface::recognise::analytic_of`: a thin cut's corner walls can come out as
//! rational B-splines that are cylinders), and compared at [`SQUARE`]; the profile's ends are
//! the floor's vertices seen along the direction, put on the walls' traces.

use std::collections::{BTreeMap, BTreeSet};

use crate::blend::chamfer_side::outward;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::straight_wedge::{flat_wedge, StraightWedge};
use crate::math::det;
use crate::nurbs::b_spline_curve::BoundingBoxRequest;
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::surface::implicit::Implicit;
use crate::surface::recognise::analytic_of;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::{edge, vertex, EdgeId, FaceId, VertexId};
use crate::{Brep, Kernel, Point3, Result, SolidError, Vec3};

const OP: &str = "blend::fill_past_rim::plan";

/// How far from 0 the cosine between two directions may be for them to be square to each
/// other (a wall's normal and the walls' direction), or from 1 for them to be parallel (two
/// axes); and, times the body's size, how far apart two surfaces' data may be for them to be
/// one surface.
pub const SQUARE: f64 = 1e-9;

/// The least cosine between the walls' direction and the outside surface's outward normal
/// where the walls rise out through it, and between the direction and the way down a wall at
/// its rim: a wall leans at most 60 degrees from square to the outside surface.
pub const RISE: f64 = 0.5;

/// The solid inside the outside surface, within the bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Bound {
    /// What lies behind a plane: the prism of the square `outline` in the plane's frame
    /// (`origin`, `x`, `y`, with `x` × `y` the plane's outward normal) from `from` to `to`
    /// along that normal.
    Prism {
        /// A point of the plane, the frame's origin.
        origin: Point3,
        /// The frame's first unit direction, in the plane.
        x: Vec3,
        /// The frame's second unit direction, in the plane.
        y: Vec3,
        /// The square, in (`x`, `y`) from `origin`.
        outline: [[f64; 2]; 4],
        /// Where the prism starts along the outward normal (behind the plane).
        from: f64,
        /// Where it ends: the plane.
        to: f64,
    },
    /// What lies within a cylinder: from `base` along the unit `axis`, `height` long.
    Cylinder {
        /// The centre of its start.
        base: Point3,
        /// Its unit axis.
        axis: Vec3,
        /// Its radius.
        radius: f64,
        /// Its length along the axis.
        height: f64,
    },
}

/// A piece of the groove's profile, in the profile's frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Piece {
    /// The line from `a` to `b`.
    Line {
        /// Its start.
        a: [f64; 2],
        /// Its end.
        b: [f64; 2],
    },
    /// The arc about `center` from the angle `start`, sweeping `sweep` radians
    /// (counter-clockwise where positive).
    Arc {
        /// Its centre.
        center: [f64; 2],
        /// Its radius.
        radius: f64,
        /// Its start angle.
        start: f64,
        /// Its signed sweep.
        sweep: f64,
    },
}

impl Piece {
    pub(crate) fn ends(&self) -> ([f64; 2], [f64; 2]) {
        match *self {
            Self::Line { a, b } => (a, b),
            Self::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                let at = |t: f64| {
                    [
                        center[0] + radius * det::cos(t),
                        center[1] + radius * det::sin(t),
                    ]
                };
                (at(start), at(start + sweep))
            }
        }
    }

    fn reversed(&self) -> Self {
        match *self {
            Self::Line { a, b } => Self::Line { a: b, b: a },
            Self::Arc {
                center,
                radius,
                start,
                sweep,
            } => Self::Arc {
                center,
                radius,
                start: start + sweep,
                sweep: -sweep,
            },
        }
    }

    /// The most any of its points reaches along the unit `n`: an arc's outermost point where it
    /// passes it, else its further end.
    fn furthest(&self, n: [f64; 2]) -> f64 {
        let level = |p: [f64; 2]| p[0] * n[0] + p[1] * n[1];
        let (a, b) = self.ends();
        let ends = level(a).max(level(b));
        match *self {
            Self::Line { .. } => ends,
            Self::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                let first = start + sweep.min(0.0);
                let past = (det::atan2(n[1], n[0]) - first).rem_euclid(2.0 * crate::math::PI);
                if past <= sweep.abs() {
                    level(center) + radius
                } else {
                    ends
                }
            }
        }
    }

    /// Twice its share of the loop's signed area (Green's theorem: the integral of
    /// `x dy - y dx` along it).
    fn twice_area(&self) -> f64 {
        match *self {
            Self::Line { a, b } => a[0] * b[1] - a[1] * b[0],
            Self::Arc {
                center: [cx, cy],
                radius: r,
                start,
                sweep,
            } => {
                let end = start + sweep;
                r * r * sweep + cx * r * (det::sin(end) - det::sin(start))
                    - cy * r * (det::cos(end) - det::cos(start))
            }
        }
    }
}

/// Where a concave chamfer fills past its walls' rims, and the solids that carry the walls on
/// and clip what the chamfer adds (the module's steps).
#[derive(Debug, Clone, PartialEq)]
pub struct FillPastRim {
    /// The face the edges share.
    pub floor: FaceId,
    /// The chamfered edges' other faces, in the edges' order without repeats.
    pub walls: Vec<FaceId>,
    /// The faces the walls meet across their rims, on the outside surface.
    pub outside: Vec<FaceId>,
    /// The unit direction the walls are ruled along, out through the outside surface.
    pub direction: Vec3,
    /// The profile's frame, square to the direction: its origin and unit `x` and `y`, with
    /// `x` × `y` the direction.
    pub frame: [Vec3; 3],
    /// The floor's outline seen along the direction, in the frame: the outer loop
    /// counter-clockwise first, then the holes clockwise. When the boundary is pinched,
    /// the holes are held in `openings` instead, and this is its simple outside alone.
    pub profile: Vec<Vec<Piece>>,
    /// Holes touching the outer boundary, and the other holes of that floor, excluding
    /// post footprints whose sides rise above it. They are closed while the walls are
    /// carried on and reopened only after joining the fill.
    pub openings: Vec<Vec<Piece>>,
    /// Alternative keep regions for the added material, each the intersection of its
    /// bounds. A picked span stops at a touching hole where its continuation was not picked.
    /// Empty means no additional clipping.
    pub keeps: Vec<Vec<Bound>>,
    /// The column's extent along the direction from the frame's origin, across the box.
    pub levels: [f64; 2],
    /// The box: the edges' box grown each way by four times the reach, and a margin.
    pub bounds: [Point3; 2],
    /// What lies inside the outside surface, within the bounds.
    pub inside: Bound,
    /// What lies below the floor's surface, within the bounds: the column less this is the
    /// groove, cut again in one piece so that each wall is one face from the floor up.
    pub below: Bound,
    /// What lies behind each plane the floor meets past the chain's ends (a slot's end on the
    /// part's end face): the box is cut back to these, so nothing is carried on past the part
    /// there. Only planes that hold the whole chain behind them.
    pub ends: Vec<Bound>,
}

fn invalid(why: &'static str) -> SolidError {
    SolidError::invalid_input(OP, why)
}

/// The outside surface: a plane with its outward normal, or a cylinder holding the material.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Outside {
    Plane {
        origin: Point3,
        normal: Vec3,
    },
    Cylinder {
        origin: Point3,
        axis: Vec3,
        radius: f64,
    },
}

impl Outside {
    /// Of a face's surface, the material side read from the face's outward normal `n` at a
    /// point `p` of it. `None` for another kind of surface, or a cylinder with the material
    /// outside it (a bore's wall).
    fn of(implicit: Implicit, p: Point3, n: Vec3) -> Option<Self> {
        match implicit {
            Implicit::Plane { origin, normal } => Some(Self::Plane {
                origin,
                normal: if normal.dot(n) < 0.0 {
                    normal * -1.0
                } else {
                    normal
                },
            }),
            Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            } if tan_angle == 0.0 && radius > 0.0 => {
                let v = p - origin;
                let radial = v - axis * v.dot(axis);
                (radial.dot(n) > 0.0).then_some(Self::Cylinder {
                    origin,
                    axis,
                    radius,
                })
            }
            _ => None,
        }
    }

    /// The outward normal at `p`.
    fn normal(&self, p: Point3) -> Option<Vec3> {
        match *self {
            Self::Plane { normal, .. } => Some(normal),
            Self::Cylinder { origin, axis, .. } => {
                let v = p - origin;
                (v - axis * v.dot(axis)).unitize().ok()
            }
        }
    }

    /// How far `p` lies inside the surface (negative outside).
    fn depth(&self, p: Point3) -> f64 {
        match *self {
            Self::Plane { origin, normal } => (origin - p).dot(normal),
            Self::Cylinder {
                origin,
                axis,
                radius,
            } => {
                let v = p - origin;
                radius - (v - axis * v.dot(axis)).length()
            }
        }
    }

    /// Whether `other` is the same surface, within `tol`.
    fn same(&self, other: &Self, tol: f64) -> bool {
        match (*self, *other) {
            (
                Self::Plane { origin, normal },
                Self::Plane {
                    origin: o,
                    normal: n,
                },
            ) => normal.dot(n) > 1.0 - SQUARE && (o - origin).dot(normal).abs() <= tol,
            (
                Self::Cylinder {
                    origin,
                    axis,
                    radius,
                },
                Self::Cylinder {
                    origin: o,
                    axis: a,
                    radius: r,
                },
            ) => {
                let v = o - origin;
                axis.cross(a).length() <= SQUARE
                    && (v - axis * v.dot(axis)).length() <= tol
                    && (radius - r).abs() <= tol
            }
            _ => false,
        }
    }

    /// The solid inside the surface within the box `[lo, hi]` of diagonal `diag`: a prism or a
    /// cylinder reaching past the box every way.
    fn bound(&self, lo: Point3, hi: Point3, diag: f64) -> Result<Bound> {
        let centre = (lo + hi) * 0.5;
        match *self {
            Self::Plane { origin, normal } => {
                let x = any_square_to(normal)?;
                let y = normal.cross(x);
                let at = centre - normal * (centre - origin).dot(normal);
                let s = diag;
                Ok(Bound::Prism {
                    origin: at,
                    x,
                    y,
                    outline: [[-s, -s], [s, -s], [s, s], [-s, s]],
                    from: -2.0 * diag,
                    to: 0.0,
                })
            }
            Self::Cylinder {
                origin,
                axis,
                radius,
            } => {
                let h = (centre - origin).dot(axis);
                Ok(Bound::Cylinder {
                    base: origin + axis * (h - diag),
                    axis,
                    radius,
                    height: 2.0 * diag,
                })
            }
        }
    }
}

/// A unit direction square to the unit `n`: the coordinate axis `n` leans along least, less
/// its part along `n`.
pub(crate) fn any_square_to(n: Vec3) -> Result<Vec3> {
    let pick = if n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
        Vec3::new(1.0, 0.0, 0.0)
    } else if n.y.abs() <= n.z.abs() {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    (pick - n * pick.dot(n)).unitize()
}

/// How a face is ruled: a plane's unit normal (a direction it holds is square to it) or a
/// cylinder's unit axis and radius, with a point of the axis.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Ruling {
    /// A plane through `origin` with unit `normal`.
    Plane { normal: Vec3, origin: Point3 },
    Axis {
        origin: Point3,
        axis: Vec3,
        radius: f64,
    },
}

impl Ruling {
    pub(crate) fn holds(&self, d: Vec3) -> bool {
        match *self {
            Self::Plane { normal, .. } => normal.dot(d).abs() <= SQUARE,
            Self::Axis { axis, .. } => axis.cross(d).length() <= SQUARE,
        }
    }
}

/// The plane, cylinder, cone, sphere or torus face `f` lies on: its surface's own kind, or the
/// one a B-spline surface is within the face's tolerance (`surface::recognise::analytic_of`: a
/// wall an exact construction left as its NURBS form, a cylinder held as a rational B-spline).
/// `None` for a face of no such surface.
pub(crate) fn implicit_of(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Implicit>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let within = crate::topology::face::p2::tolerance(b, f)?;
    Ok(analytic_of(k, surface, within)?.map(|r| r.implicit))
}

/// [`implicit_of`] where the face's surface is that surface exactly
/// (`surface::recognise::Recognised::exact`: its own kind, a B-spline of the kind's standard
/// structure, or one on it to the rounding of its stored points), not only within the face's
/// tolerance at the samples checked: for a model decision read off the kind. `None` otherwise.
pub(crate) fn exact_implicit_of(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Implicit>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let within = crate::topology::face::p2::tolerance(b, f)?;
    Ok(analytic_of(k, surface, within)?
        .filter(|r| r.exact)
        .map(|r| r.implicit))
}

pub(crate) fn ruling(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Ruling>> {
    Ok(ruling_of(implicit_of(k, b, f)?))
}

/// [`ruling`] of a face read by [`exact_implicit_of`].
pub(crate) fn exact_ruling(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Ruling>> {
    Ok(ruling_of(exact_implicit_of(k, b, f)?))
}

/// The ruling of a face on the surface `implicit`: a plane's, or a cylinder's axis.
fn ruling_of(implicit: Option<Implicit>) -> Option<Ruling> {
    match implicit {
        Some(Implicit::Plane { origin, normal }) => Some(Ruling::Plane { normal, origin }),
        Some(Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        }) if tan_angle == 0.0 && radius > 0.0 => Some(Ruling::Axis {
            origin,
            axis,
            radius,
        }),
        _ => None,
    }
}

/// The direction the walls are ruled along: a cylinder wall's axis; else the line two planar
/// walls share; else, all walls parallel planes, the way up the first wall square to its edge
/// (`up`). Every wall holds it ([`SQUARE`]). `None` where no direction does.
pub(crate) fn walls_direction(rulings: &[Ruling], up: Vec3) -> Option<Vec3> {
    let mut found = rulings.iter().find_map(|r| match *r {
        Ruling::Axis { axis, .. } => Some(axis),
        Ruling::Plane { .. } => None,
    });
    if found.is_none() {
        let normals: Vec<Vec3> = rulings
            .iter()
            .filter_map(|r| match *r {
                Ruling::Plane { normal, .. } => Some(normal),
                Ruling::Axis { .. } => None,
            })
            .collect();
        let first = *normals.first()?;
        // two planes that are not parallel share one line; parallel ones, the way up the wall
        found = match normals
            .iter()
            .map(|n| first.cross(*n))
            .find(|c| c.length() > SQUARE.sqrt())
        {
            Some(line) => line.unitize().ok(),
            None => (up - first * up.dot(first)).unitize().ok(),
        };
    }
    let d = found?.unitize().ok()?;
    rulings.iter().all(|r| r.holds(d)).then_some(d)
}

/// The profile's frame square to `d` through `origin`: (origin, x, y) with `x` × `y` = `d`.
pub(crate) fn frame_square_to(origin: Point3, d: Vec3) -> Result<[Vec3; 3]> {
    let x = any_square_to(d)?;
    Ok([origin, x, d.cross(x)])
}

/// `p` seen along the frame's normal, in the frame.
pub(crate) fn seen(frame: &[Vec3; 3], p: Point3) -> [f64; 2] {
    let v = p - frame[0];
    [v.dot(frame[1]), v.dot(frame[2])]
}

/// The piece of the profile the floor's edge `e` gives, beside the face ruled as `wall`: a
/// line for a plane, an arc for a cylinder, between the edge's ends seen along the frame's
/// normal and through its middle. `None` where it does not project to one (an arc's ends off
/// its circle).
fn piece(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    floor: FaceId,
    wall: Ruling,
    frame: &[Vec3; 3],
    tol: f64,
) -> Result<Option<(Piece, f64)>> {
    let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
        return Ok(None);
    };
    let (a, z) = (
        seen(frame, vertex::point(b, s)?),
        seen(frame, vertex::point(b, t)?),
    );
    let Some(u) = edge::edgeuse_of_face(b, e, Some(floor))? else {
        return Ok(None);
    };
    let middle = evaluate_binormal(
        k,
        b,
        u,
        b.edge(e)?.interval.evaluate(0.5),
        false,
        &BinormalOptions::default(),
    )?
    .point;
    let m = seen(frame, middle);
    // the edge's points lie on its wall within the edge's and its vertices' tolerances
    let allow = tol
        .max(edge::tolerance(b, e)?)
        .max(vertex::tolerance(b, s)?)
        .max(vertex::tolerance(b, t)?);
    match wall {
        Ruling::Plane { normal, origin } => {
            // the line the wall's own plane leaves on the profile, so the column's side is the
            // wall carried on (a line through the vertices is off it by their tolerance, and the
            // two do not merge into one face)
            let n = [normal.dot(frame[1]), normal.dot(frame[2])];
            let length = det::hypot(n[0], n[1]);
            if s == t || length <= SQUARE {
                return Ok(None);
            }
            let n = [n[0] / length, n[1] / length];
            let o = seen(frame, origin);
            let level = n[0] * o[0] + n[1] * o[1];
            let past = |p: [f64; 2]| n[0] * p[0] + n[1] * p[1] - level;
            if past(a).abs() > allow || past(z).abs() > allow || past(m).abs() > allow {
                return Ok(None);
            }
            let on = |p: [f64; 2]| {
                let h = past(p);
                [p[0] - h * n[0], p[1] - h * n[1]]
            };
            Ok(Some((Piece::Line { a: on(a), b: on(z) }, allow)))
        }
        Ruling::Axis { origin, radius, .. } => {
            let c = seen(frame, origin);
            let angle = |p: [f64; 2]| det::atan2(p[1] - c[1], p[0] - c[0]);
            let off = |p: [f64; 2]| (det::hypot(p[0] - c[0], p[1] - c[1]) - radius).abs() > allow;
            if off(a) || off(z) || off(m) {
                return Ok(None);
            }
            let tau = 2.0 * crate::math::PI;
            let ccw = |from: f64, to: f64| (to - from).rem_euclid(tau);
            let (a0, am, a1) = (angle(a), angle(m), angle(z));
            let sweep = if s == t {
                // a whole circle: its sense is the loop's, set by the area later
                tau
            } else if ccw(a0, am) <= ccw(a0, a1) {
                ccw(a0, a1)
            } else {
                ccw(a0, a1) - tau
            };
            Ok(Some((
                Piece::Arc {
                    center: c,
                    radius,
                    start: a0,
                    sweep,
                },
                allow,
            )))
        }
    }
}

/// A directed boundary piece, retaining the topological endpoints: coincident projections
/// of different vertices are not a reason to split a boundary walk.
#[derive(Clone, Copy)]
struct ProfileEdge {
    piece: Piece,
    vertices: [VertexId; 2],
    // The adjacent side enters the material below the floor, rather than a post above it.
    below: bool,
}

impl ProfileEdge {
    fn ends(&self) -> ([f64; 2], [f64; 2]) {
        self.piece.ends()
    }

    fn reversed(self) -> Self {
        let [a, b] = self.vertices;
        Self {
            piece: self.piece.reversed(),
            vertices: [b, a],
            below: self.below,
        }
    }
}

struct FloorProfile {
    loops: Vec<Vec<Piece>>,
    cycles: Option<Vec<ProfileCycle>>,
    pinches: BTreeSet<VertexId>,
}

/// One simple cycle of the floor walk, with its material-side classification intact.
struct ProfileCycle {
    pieces: Vec<Piece>,
    below: bool,
}

/// Whether the side beside `floor` leaves their common edge below the floor. Use the
/// inward conormal of the side, not its outward normal or its surface kind: a leaning
/// or undercut side can have either sign of normal along the construction's direction.
/// The floor's outward normal makes this independent of the frame, including reflection.
fn side_below_floor(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    floor: FaceId,
    side: FaceId,
) -> Result<bool> {
    let Some(uf) = edge::edgeuse_of_face(b, e, Some(floor))? else {
        return Ok(false);
    };
    let Some(us) = edge::edgeuse_of_face(b, e, Some(side))? else {
        return Ok(false);
    };
    let t = b.edge(e)?.interval.evaluate(0.5);
    let (_, normal) = outward(k, b, uf, t)?;
    let into_side = evaluate_binormal(k, b, us, t, false, &BinormalOptions::default())?.binormal;
    Ok(into_side.dot(normal) < 0.0)
}

/// The floor's loops seen along the frame's normal, each chained end to end (a piece turned
/// round where its start is not the last one's end), the outer one (the largest) first and
/// counter-clockwise, the holes clockwise. `None` where a loop does not close within `tol`, a
/// face beside the floor's boundary is not ruled along the direction, or the outer loop is not
/// the largest.
fn floor_profile(
    k: &Kernel,
    b: &mut Brep,
    floor: FaceId,
    frame: &[Vec3; 3],
    tol: f64,
) -> Result<Option<FloorProfile>> {
    let d = frame[1].cross(frame[2]);
    // each loop's pieces as its edges give them, and the largest allowance among them
    let mut found: Vec<Vec<ProfileEdge>> = Vec::new();
    let mut fit = tol;
    for lp in crate::topology::face::p2::loops(b, floor, false, None)? {
        let mut pieces: Vec<ProfileEdge> = Vec::new();
        for e in crate::topology::face::p4::edges(b, floor, None, true, Some(&[lp]))? {
            let beside = edge::faces(b, e, None)?;
            let Some(&w) = beside.iter().find(|f| **f != floor) else {
                return Ok(None);
            };
            let Some(r) = ruling(k, b, w)? else {
                return Ok(None);
            };
            if !r.holds(d) {
                return Ok(None);
            }
            let Some((p, allow)) = piece(k, b, e, floor, r, frame, tol)? else {
                return Ok(None);
            };
            fit = fit.max(allow);
            let (Some(start), Some(end)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?)
            else {
                return Ok(None);
            };
            pieces.push(ProfileEdge {
                piece: p,
                vertices: [start, end],
                below: side_below_floor(k, b, e, floor, w)?,
            });
        }
        found.push(pieces);
    }
    // chained end to end within twice the largest allowance (two ends' tolerances apart)
    let reach = 2.0 * fit;
    let near = |p: [f64; 2], q: [f64; 2]| det::hypot(p[0] - q[0], p[1] - q[1]) <= reach;
    let mut loops: Vec<(f64, Vec<Piece>)> = Vec::new();
    let mut cycles = Some(Vec::new());
    let mut pinches = BTreeSet::new();
    for given in found {
        let mut pieces: Vec<ProfileEdge> = Vec::new();
        for mut p in given {
            if let Some(last) = pieces.last() {
                let end = last.ends().1;
                if !near(p.ends().0, end) {
                    if near(p.ends().1, end) {
                        p = p.reversed();
                    } else if pieces.len() == 1 && near(p.ends().0, last.ends().0) {
                        // the first piece ran the other way
                        if let Some(first) = pieces.first_mut() {
                            *first = first.reversed();
                        }
                    } else if pieces.len() == 1 && near(p.ends().1, last.ends().0) {
                        if let Some(first) = pieces.first_mut() {
                            *first = first.reversed();
                        }
                        p = p.reversed();
                    } else {
                        return Ok(None);
                    }
                }
            }
            pieces.push(p);
        }
        let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else {
            continue;
        };
        if !near(first.ends().0, last.ends().1) {
            return Ok(None);
        }
        let mut visits = BTreeSet::new();
        for p in &pieces {
            let [start, _] = p.vertices;
            if !visits.insert(start) {
                pinches.insert(start);
            }
        }
        cycles = cycles.zip(profile_cycles(&pieces)).map(|(mut all, next)| {
            all.extend(next);
            all
        });
        let pieces: Vec<_> = pieces.into_iter().map(|p| p.piece).collect();
        let area: f64 = 0.5 * pieces.iter().map(Piece::twice_area).sum::<f64>();
        loops.push((area, pieces));
    }
    Ok(oriented_loops(&loops).map(|loops| FloorProfile {
        loops,
        cycles,
        pinches,
    }))
}

/// The loops (each with its signed area) the outer one (the largest) first and
/// counter-clockwise, the holes clockwise; `None` for no loops.
fn oriented_loops(loops: &[(f64, Vec<Piece>)]) -> Option<Vec<Vec<Piece>>> {
    let (outer, outer_loop) = loops
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.0.abs().total_cmp(&b.0.abs()))?;
    let mut out = Vec::new();
    let oriented = |(area, pieces): &(f64, Vec<Piece>), ccw: bool| -> Vec<Piece> {
        if (*area > 0.0) == ccw {
            pieces.clone()
        } else {
            pieces.iter().rev().map(Piece::reversed).collect()
        }
    };
    out.push(oriented(outer_loop, true));
    for (i, l) in loops.iter().enumerate() {
        if i != outer {
            out.push(oriented(l, false));
        }
    }
    Some(out)
}

/// [`floor_profile`] of a floor held as several faces of one surface (a turned surface's
/// seam crossing it splits it in two): the pieces of the edges between a face of `faces`
/// and a face not among them, chained end to end into loops whatever their order, the edges
/// between two of the faces left out. `None` as for [`floor_profile`], or where a piece's
/// end meets no other piece's.
pub(crate) fn faces_profile(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    frame: &[Vec3; 3],
    tol: f64,
) -> Result<Option<Vec<Vec<Piece>>>> {
    let d = frame[1].cross(frame[2]);
    let mut left: Vec<Piece> = Vec::new();
    let mut fit = tol;
    for &f in faces {
        for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
            let beside = edge::faces(b, e, None)?;
            if beside.iter().all(|g| faces.contains(g)) {
                continue;
            }
            let Some(&w) = beside.iter().find(|g| !faces.contains(g)) else {
                return Ok(None);
            };
            let Some(r) = exact_ruling(k, b, w)? else {
                return Ok(None);
            };
            if !r.holds(d) {
                return Ok(None);
            }
            let Some((p, allow)) = piece(k, b, e, f, r, frame, tol)? else {
                return Ok(None);
            };
            fit = fit.max(allow);
            left.push(p);
        }
    }
    let reach = 2.0 * fit;
    let near = |p: [f64; 2], q: [f64; 2]| det::hypot(p[0] - q[0], p[1] - q[1]) <= reach;
    let mut loops: Vec<(f64, Vec<Piece>)> = Vec::new();
    while let Some(first) = left.pop() {
        let start = first.ends().0;
        let mut pieces = vec![first];
        loop {
            let Some(end) = pieces.last().map(|p| p.ends().1) else {
                return Ok(None);
            };
            if near(end, start) {
                break;
            }
            let Some(i) = left
                .iter()
                .position(|p| near(p.ends().0, end) || near(p.ends().1, end))
            else {
                return Ok(None);
            };
            let p = left.swap_remove(i);
            pieces.push(if near(p.ends().0, end) {
                p
            } else {
                p.reversed()
            });
        }
        let area: f64 = 0.5 * pieces.iter().map(Piece::twice_area).sum::<f64>();
        loops.push((area, pieces));
    }
    Ok(oriented_loops(&loops))
}

/// Split a directed boundary walk only at a repeated topological vertex. Each of
/// the n input pieces is pushed once and popped once. The ordered map costs O(n log n)
/// comparisons and O(n) memory; no geometric search or tolerance change is involved.
fn profile_cycles(profile: &[ProfileEdge]) -> Option<Vec<ProfileCycle>> {
    let mut cycles = Vec::new();
    let mut path: Vec<ProfileEdge> = Vec::new();
    let mut starts = BTreeMap::new();
    let mut previous_end = None;
    for &piece in profile {
        let [start, end] = piece.vertices;
        if previous_end.is_some_and(|v| v != start) || starts.insert(start, path.len()).is_some() {
            return None;
        }
        previous_end = Some(end);
        path.push(piece);
        if let Some(&i) = starts.get(&end) {
            let mut cycle = Vec::new();
            let mut below = false;
            // Each pop removes an input piece, so all these loops together take n pops.
            while path.len() > i {
                let p = path.pop()?;
                let [start, _] = p.vertices;
                starts.remove(&start);
                cycle.push(p.piece);
                below |= p.below;
            }
            cycle.reverse();
            cycles.push(ProfileCycle {
                pieces: cycle,
                below,
            });
        }
    }
    path.is_empty().then_some(cycles)
}

/// The closed outline `cycle` with each run of lines that go on straight into one another
/// (every inner end within `tol` of the whole) as one line, also across its start.
fn joined_lines(cycle: Vec<Piece>, tol: f64) -> Vec<Piece> {
    // A line with the ends inside it, which every longer line is measured against again.
    type Run = (Piece, Vec<[f64; 2]>);
    let whole = |(p, inner): &Run, (q, more): &Run| -> Option<Run> {
        let (Piece::Line { a, b }, Piece::Line { b: c, .. }) = (*p, *q) else {
            return None;
        };
        let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
        let w = [c[0] - a[0], c[1] - a[1]];
        let room = tol * det::hypot(w[0], w[1]);
        let inner: Vec<_> = inner.iter().chain([&b]).chain(more).copied().collect();
        (u[0] * v[0] + u[1] * v[1] > 0.0
            && inner
                .iter()
                .all(|x| (w[0] * (x[1] - a[1]) - w[1] * (x[0] - a[0])).abs() <= room))
        .then_some((Piece::Line { a, b: c }, inner))
    };
    let mut joined: Vec<Run> = Vec::new();
    for piece in cycle {
        let next = (piece, Vec::new());
        match joined.last_mut() {
            Some(last) => match whole(last, &next) {
                Some(line) => *last = line,
                None => joined.push(next),
            },
            None => joined.push(next),
        }
    }
    if joined.len() > 1 {
        let across = joined
            .last()
            .zip(joined.first())
            .and_then(|(p, q)| whole(p, q));
        if let (Some(line), Some(first)) = (across, joined.first_mut()) {
            *first = line;
            joined.pop();
        }
    }
    joined.into_iter().map(|(piece, _)| piece).collect()
}

/// Limits at the pinches for a straight chain between the same two planes. Joining the
/// hole temporarily removes the vertices delimiting the picked spans. Limit each span
/// at every pinch, including a pinch shared by two picks; the union of those intervals
/// keeps a whole picked run without extending it past its far end.
/// Each of the 2e ends looks up its vertex in the ordered pinch set: O(e log n),
/// with e picks and at most n pinches (the floor's boundary-vertex count).
#[allow(clippy::too_many_arguments)]
fn pinch_keeps(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    pinches: &BTreeSet<VertexId>,
    tol: f64,
    bounds: [Point3; 2],
) -> Result<Option<Vec<Vec<Bound>>>> {
    let mut wedges: Vec<StraightWedge> = Vec::new();
    for &e in edges {
        let Some(w) = flat_wedge(k, b, e, tol)? else {
            return Ok(None);
        };
        if let Some(first) = wedges.first() {
            if !w.faces.iter().all(|f| first.faces.contains(f))
                || w.along.cross(first.along).length() > SQUARE
            {
                return Ok(None);
            }
        }
        wedges.push(w);
    }
    let [lo, hi] = bounds;
    let diag = (hi - lo).length();
    let mut keeps = Vec::new();
    for w in &wedges {
        let mut limits = Vec::new();
        let [start, end] = w.vertices;
        for (v, p, into) in [(start, w.start, w.along), (end, w.end, -w.along)] {
            if !pinches.contains(&v) {
                continue;
            }
            limits.push(
                Outside::Plane {
                    origin: p,
                    normal: -into,
                }
                .bound(lo, hi, diag)?,
            );
        }
        // One unrestricted alternative covers the whole fill.
        if limits.is_empty() {
            return Ok(Some(Vec::new()));
        }
        keeps.push(limits);
    }
    Ok(Some(keeps))
}

/// Where a concave chamfer of the edges `edges`, reaching `reach` from them, fills past its
/// walls' rims, with `floor` the face the edges share. `None` where the construction does not
/// apply (the module docs).
#[allow(clippy::too_many_lines)]
fn plan_with_floor(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    floor: FaceId,
    reach: f64,
    tol: f64,
    size: f64,
) -> Result<Option<FillPastRim>> {
    let opts = BinormalOptions::default();
    // each edge's wall, the way up it at the edge's middle, and the edge's points
    let mut walls: Vec<FaceId> = Vec::new();
    let mut ups = Vec::new();
    let mut points = Vec::new();
    let mut floor_side: Option<(Point3, Vec3)> = None;
    for &e in edges {
        let Some(u0) = edge::blend_edgeuse(k, b, e)? else {
            return Ok(None);
        };
        let Some(u1) = eu1::radial(b, u0)? else {
            return Ok(None);
        };
        let interval = b.edge(e)?.interval;
        let (f0, _) = outward(k, b, u0, interval.evaluate(0.5))?;
        let (floor_use, wall_use) = if f0 == floor { (u0, u1) } else { (u1, u0) };
        if floor_side.is_none() {
            let (_, n) = outward(k, b, floor_use, interval.evaluate(0.5))?;
            let p = evaluate_binormal(k, b, floor_use, interval.evaluate(0.5), false, &opts)?.point;
            floor_side = Some((p, n));
        }
        let (wall, _) = outward(k, b, wall_use, interval.evaluate(0.5))?;
        if wall == floor {
            return Ok(None);
        }
        if !walls.contains(&wall) {
            walls.push(wall);
        }
        ups.push(evaluate_binormal(k, b, wall_use, interval.evaluate(0.5), false, &opts)?.binormal);
        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
            points
                .push(evaluate_binormal(k, b, wall_use, interval.evaluate(t), false, &opts)?.point);
        }
    }
    let mut rulings = Vec::new();
    for &w in &walls {
        match ruling(k, b, w)? {
            Some(r) => rulings.push(r),
            None => return Ok(None),
        }
    }
    let Some(&up) = ups.first() else {
        return Ok(None);
    };
    let Some(mut direction) = walls_direction(&rulings, up) else {
        return Ok(None);
    };
    if direction.dot(up) < 0.0 {
        direction *= -1.0;
    }
    // the walls go up the direction from each edge
    if ups.iter().any(|u| u.dot(direction) < RISE) {
        return Ok(None);
    }
    // the faces the walls meet across their rims (the walls' edges where the way down the
    // wall is down the direction), and the outside surface they lie on
    let mut outside: Vec<FaceId> = Vec::new();
    let mut surface: Option<Outside> = None;
    for &w in &walls {
        for e in crate::topology::face::p4::edges(b, w, None, false, None)? {
            if edges.contains(&e) {
                continue;
            }
            let Some(uw) = edge::edgeuse_of_face(b, e, Some(w))? else {
                continue;
            };
            let t = b.edge(e)?.interval.evaluate(0.5);
            let into_wall = evaluate_binormal(k, b, uw, t, false, &opts)?.binormal;
            if into_wall.dot(direction) > -RISE {
                continue;
            }
            let beside = edge::faces(b, e, None)?;
            let Some(&o) = beside.iter().find(|f| **f != w) else {
                return Ok(None);
            };
            if o == floor || walls.contains(&o) {
                return Ok(None);
            }
            let Some(uo) = edge::edgeuse_of_face(b, e, Some(o))? else {
                return Ok(None);
            };
            let (_, n) = outward(k, b, uo, t)?;
            let p = evaluate_binormal(k, b, uo, t, false, &opts)?.point;
            let Some(here) = implicit_of(k, b, o)?.and_then(|a| Outside::of(a, p, n)) else {
                return Ok(None);
            };
            match surface {
                Some(ref known) if !known.same(&here, tol) => return Ok(None),
                Some(_) => {}
                None => surface = Some(here),
            }
            match here.normal(p) {
                Some(out) if out.dot(direction) >= RISE => {}
                _ => return Ok(None),
            }
            if !outside.contains(&o) {
                outside.push(o);
            }
        }
    }
    let Some(surface) = surface else {
        return Ok(None);
    };
    // the floor's surface, a plane or a cylinder holding the material, its way out up the
    // direction at every edge
    let Some((p, n)) = floor_side else {
        return Ok(None);
    };
    let Some(floor_surface) = implicit_of(k, b, floor)?.and_then(|a| Outside::of(a, p, n)) else {
        return Ok(None);
    };
    if points.iter().any(|q| {
        floor_surface
            .normal(*q)
            .is_none_or(|m| m.dot(direction) < RISE)
    }) {
        return Ok(None);
    }
    // the planes the floor meets that are not walls, holding every edge behind them: those an edge
    // ends on, and those the whole floor lies behind. The floor runs on past any other, the side of
    // a tab or a notch beside the edge, and so may the chamfer.
    let mut ends: Vec<Outside> = Vec::new();
    // Every wall of the profile is ruled along the direction, so the floor lies behind one of
    // them where the profile does, by its lines and arcs themselves.
    let Some(&origin) = points.first() else {
        return Ok(None);
    };
    let frame = frame_square_to(origin, direction)?;
    let Some(data) = floor_profile(k, b, floor, &frame, tol)? else {
        return Ok(None);
    };
    for e in crate::topology::face::p4::edges(b, floor, None, false, None)? {
        if edges.contains(&e) {
            continue;
        }
        let Some(&o) = edge::faces(b, e, None)?.iter().find(|f| **f != floor) else {
            continue;
        };
        if walls.contains(&o) {
            continue;
        }
        let Some(uo) = edge::edgeuse_of_face(b, e, Some(o))? else {
            continue;
        };
        let t = b.edge(e)?.interval.evaluate(0.5);
        let (_, n) = outward(k, b, uo, t)?;
        let p = evaluate_binormal(k, b, uo, t, false, &opts)?.point;
        let plane = implicit_of(k, b, o)?.and_then(|a| Outside::of(a, p, n));
        if let Some(end @ Outside::Plane { normal, .. }) = plane {
            // A planar post side is not an end of the floor, even when its half-space
            // contains the entire picked chain. Use the same material-side test as for
            // openings; otherwise a square post's far side clips the fill beyond it.
            if !side_below_floor(k, b, e, floor, o)? {
                continue;
            }
            let behind = |depth: f64| depth >= -1e3 * tol;
            let across = [normal.dot(frame[1]), normal.dot(frame[2])];
            let whole_floor = || {
                let mut pieces = data.loops.iter().flatten();
                pieces.all(|p| behind(end.depth(origin) - p.furthest(across)))
            };
            if points.iter().all(|q| behind(end.depth(*q)))
                && (points.iter().any(|q| end.depth(*q) <= 1e3 * tol) || whole_floor())
                && !ends.iter().any(|x| x.same(&end, tol))
            {
                ends.push(end);
            }
        }
    }
    // every edge lies below the outside surface
    if points.iter().any(|p| surface.depth(*p) <= 1e3 * tol) {
        return Ok(None);
    }
    // the box: the edges' box grown by four times the reach and a margin. Each edge's own box,
    // not its sample points: an arc reaches past the points between them (a circle's quarter
    // points on its diagonals are 0.29 r short of it along each axis).
    let mut lo = Point3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut hi = Point3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    let whole = BoundingBoxRequest {
        normal: true,
        ..Default::default()
    };
    for &e in edges {
        let Some(edge_box) =
            crate::query::edge::calculate_bounding_box(k, b, e, whole, false)?.normal
        else {
            return Ok(None);
        };
        let (a, z) = (edge_box.min, edge_box.max);
        lo = Point3::new(lo.x.min(a.x), lo.y.min(a.y), lo.z.min(a.z));
        hi = Point3::new(hi.x.max(z.x), hi.y.max(z.y), hi.z.max(z.z));
    }
    let grow = 4.0 * reach + size * 1e-3;
    let pad = Vec3::new(grow, grow, grow);
    let (lo, hi) = (lo - pad, hi + pad);
    let diag = (hi - lo).length();
    let mut profile = data.loops;
    let (openings, keeps) = if data.pinches.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        // As in floor_profile, the largest cycle is the outside. Classify the inner
        // cycles by their sides before treating them as holes.
        // A whole-circle edge has no endpoint direction; orient each recovered loop
        // with the same area rule as ordinary inner loops, rather than its seam's sense.
        let Some(cycles) = data.cycles else {
            return Ok(None);
        };
        let outer = cycles
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| {
                let area =
                    |c: &ProfileCycle| c.pieces.iter().map(Piece::twice_area).sum::<f64>().abs();
                area(a).total_cmp(&area(b))
            })
            .map(|(i, _)| i);
        // An inner floor loop can be a post's foot. Only cycles with material below
        // the floor bound a hole to reopen. A hole with a post on its rim still has
        // downward sides; do not infer the whole cycle's kind from its first edge.
        let areas: Vec<_> = cycles
            .into_iter()
            .enumerate()
            .filter(|(i, cycle)| Some(*i) == outer || cycle.below)
            .map(|(_, cycle)| {
                (
                    cycle.pieces.iter().map(Piece::twice_area).sum::<f64>(),
                    cycle.pieces,
                )
            })
            .collect();
        let Some(loops) = oriented_loops(&areas) else {
            return Ok(None);
        };
        let mut loops = loops.into_iter();
        let Some(outer) = loops.next() else {
            return Ok(None);
        };
        let holes = loops
            .map(|cycle| cycle.iter().rev().map(Piece::reversed).collect())
            .collect();
        let Some(keeps) = pinch_keeps(k, b, edges, &data.pinches, tol, [lo, hi])? else {
            return Ok(None);
        };
        // The wall runs on past the touching holes as one line, so that it is carried on as
        // one face and the chamfer runs along one edge.
        profile = vec![joined_lines(outer, tol)];
        (holes, keeps)
    };
    // the column across the box: the box's corners' levels along the direction
    let mut levels = [f64::INFINITY, f64::NEG_INFINITY];
    for i in 0..8 {
        let c = Point3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        );
        let l = (c - origin).dot(direction);
        levels = [levels[0].min(l), levels[1].max(l)];
    }
    let margin = size * 1e-3 + reach;
    Ok(Some(FillPastRim {
        floor,
        walls,
        outside,
        direction,
        frame,
        profile,
        openings,
        keeps,
        levels: [levels[0] - margin, levels[1] + margin],
        bounds: [lo, hi],
        inside: surface.bound(lo, hi, diag)?,
        below: floor_surface.bound(lo, hi, diag)?,
        ends: ends
            .iter()
            .map(|e| e.bound(lo, hi, diag))
            .collect::<Result<_>>()?,
    }))
}

/// Whether the walls' remaining neighbours are ruled along the construction's direction.
/// The floor and outside cap are transverse; the side faces must carry on with the walls.
/// This distinguishes two possible floors without depending on where an edge's seam puts
/// its midpoint. A hole through a planar wall, for example, has a cylindrical neighbour
/// whose axis crosses that direction, even when neither arc's midpoint looks like a rim.
fn has_ruled_wall_sides(k: &Kernel, b: &Brep, plan: &FillPastRim) -> Result<bool> {
    for &wall in &plan.walls {
        for e in crate::topology::face::p4::edges(b, wall, None, false, None)? {
            for face in edge::faces(b, e, None)? {
                if face == plan.floor || plan.walls.contains(&face) || plan.outside.contains(&face)
                {
                    continue;
                }
                if !exact_ruling(k, b, face)?.is_some_and(|r| r.holds(plan.direction)) {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

/// Where a concave chamfer of the chain `edges`, reaching `reach` from them (its larger
/// distance), fills past its walls' rims, and the solids that build it (the module docs).
/// `None` where the construction does not apply: an edge not concave or not between two
/// faces; no face, or two, that every edge has (a lone edge whose two faces both qualify is
/// taken where only one gives a plan, or only one plan has ruled wall sides); a face beside
/// the floor's boundary that is not a plane or a cylinder ruled along the walls' direction;
/// faces across the walls' rims not on one plane or one cylinder holding the material, or a
/// wall that leans more than 60 degrees
/// from square to it ([`RISE`]); an edge not below it; a floor that is not a plane or a
/// cylinder holding the material, facing out up the direction within [`RISE`] at every edge.
///
/// # Errors
/// [`SolidError::InvalidInput`] for no edges or a reach that is not finite and positive; the
/// evaluators' and the topology queries' errors.
pub fn plan(k: &Kernel, b: &mut Brep, edges: &[EdgeId], reach: f64) -> Result<Option<FillPastRim>> {
    if edges.is_empty() {
        return Err(invalid("there is an edge"));
    }
    if !(reach.is_finite() && reach > 0.0) {
        return Err(invalid("the reach is finite and positive"));
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let tol = (size * SQUARE).max(1e-9);
    // the faces every edge has
    let mut common: Option<Vec<FaceId>> = None;
    for &e in edges {
        if !is_concave_edge(k, b, e)? {
            return Ok(None);
        }
        let faces = edge::faces(b, e, None)?;
        let [f0, f1] = faces.as_slice() else {
            return Ok(None);
        };
        if f0 == f1 {
            return Ok(None);
        }
        common = Some(match common {
            None => faces,
            Some(c) => c.into_iter().filter(|f| faces.contains(f)).collect(),
        });
    }
    match common.unwrap_or_default().as_slice() {
        [floor] => plan_with_floor(k, b, edges, *floor, reach, tol, size),
        [a, c] => {
            let first = plan_with_floor(k, b, edges, *a, reach, tol, size)?;
            let second = plan_with_floor(k, b, edges, *c, reach, tol, size)?;
            Ok(match (first, second) {
                (Some(p), None) | (None, Some(p)) => Some(p),
                (Some(p), Some(q)) => {
                    // A midpoint can miss a wall's hole, admitting the swapped floor as well.
                    // Use the complete adjacency and exact surface kinds to resolve that
                    // ambiguity. A sole plan keeps its existing construction.
                    let p_sides = has_ruled_wall_sides(k, b, &p)?;
                    let q_sides = has_ruled_wall_sides(k, b, &q)?;
                    match (p_sides, q_sides) {
                        (true, false) => Some(p),
                        (false, true) => Some(q),
                        _ => None,
                    }
                }
                _ => None,
            })
        }
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square of area 36 with a triangular hole of area 2 touching its left
    /// edge. The boundary visits vertex 4 twice; the two cycles must keep all
    /// eight segments and signed area 36 - 2, whatever segment starts the walk.
    #[test]
    fn a_touching_hole_is_a_cycle_of_the_floor_walk() {
        let points = [
            [0.0, 0.0],
            [6.0, 0.0],
            [6.0, 6.0],
            [0.0, 6.0],
            [0.0, 3.0],
            [2.0, 4.0],
            [2.0, 2.0],
        ];
        let walk = [0, 1, 2, 3, 4, 5, 6, 4, 0];
        let pieces: Vec<_> = walk
            .windows(2)
            .map(|v| ProfileEdge {
                piece: Piece::Line {
                    a: points[v[0]],
                    b: points[v[1]],
                },
                vertices: [
                    VertexId::from_index(v[0] as u32),
                    VertexId::from_index(v[1] as u32),
                ],
                below: true,
            })
            .collect();
        for offset in 0..pieces.len() {
            let mut given = pieces.clone();
            given.rotate_left(offset);
            let cycles = profile_cycles(&given).unwrap();
            assert_eq!(cycles.len(), 2);
            assert_eq!(
                cycles.iter().map(|c| c.pieces.len()).sum::<usize>(),
                pieces.len()
            );
            let mut areas: Vec<_> = cycles
                .iter()
                .map(|c| 0.5 * c.pieces.iter().map(Piece::twice_area).sum::<f64>())
                .collect();
            areas.sort_by(f64::total_cmp);
            assert_eq!(areas, vec![-2.0, 36.0]);
        }
        // An open topological walk is never silently truncated into some cycles.
        assert!(profile_cycles(&pieces[..7]).is_none());
    }

    /// A 6 x 4 rectangle whose bottom is cut at x = 2 and 5, started in the middle of that
    /// side: four lines, the corners kept and the area 24.
    #[test]
    fn a_side_cut_by_touching_holes_is_one_line_again() {
        let points = [
            [2.0, 0.0],
            [5.0, 0.0],
            [6.0, 0.0],
            [6.0, 4.0],
            [0.0, 4.0],
            [0.0, 0.0],
        ];
        let cycle: Vec<_> = (0..points.len())
            .map(|i| Piece::Line {
                a: points[i],
                b: points[(i + 1) % points.len()],
            })
            .collect();
        let joined = joined_lines(cycle, 1e-9);
        assert_eq!(joined.len(), 4);
        assert_eq!(joined.iter().map(Piece::twice_area).sum::<f64>(), 48.0);
        assert_eq!(joined[0].ends(), ([0.0, 0.0], [6.0, 0.0]));
    }

    /// A side of three lines that bends a little at each cut, with 0.01 to stay within. The
    /// whole side from (0, 0) to (30, -0.0126) passes (10, 0.009) at 0.009 + 0.0126/3 = 0.0132,
    /// although it passes (20, 0) at 0.0084: the third line stays apart, also when the outline
    /// starts inside the side. Ending at (30, 0) every cut is within 0.009, and it is one line.
    #[test]
    fn a_side_is_joined_only_while_every_cut_stays_within_the_tolerance() {
        for (end, lines) in [(-0.0126, 5), (0.0, 4)] {
            let points = [
                [0.0, 0.0],
                [10.0, 0.009],
                [20.0, 0.0],
                [30.0, end],
                [30.0, 10.0],
                [0.0, 10.0],
            ];
            for start in 0..points.len() {
                let cycle = (0..points.len())
                    .map(|i| Piece::Line {
                        a: points[(start + i) % points.len()],
                        b: points[(start + i + 1) % points.len()],
                    })
                    .collect();
                let joined = joined_lines(cycle, 0.01);
                assert_eq!(joined.len(), lines, "end {end}, start {start}");
            }
        }
    }

    #[test]
    fn an_arc_reaches_past_its_sample_points() {
        // from -10 to 50 degrees: five points evenly along it miss the outermost, at 0
        let (deg, radius) = (crate::math::PI / 180.0, 5.0);
        let arc = Piece::Arc {
            center: [1.0, 2.0],
            radius,
            start: -10.0 * deg,
            sweep: 60.0 * deg,
        };
        for piece in [arc, arc.reversed()] {
            assert!((piece.furthest([1.0, 0.0]) - 6.0).abs() < 1e-12);
            // up, it ends before its top; left, it starts and ends short of its far side
            assert!(
                (piece.furthest([0.0, 1.0]) - (2.0 + 5.0 * det::sin(50.0 * deg))).abs() < 1e-12
            );
            assert!((piece.furthest([-1.0, 0.0]) + 1.0 + 5.0 * det::cos(50.0 * deg)).abs() < 1e-12);
        }
        let line = Piece::Line {
            a: [1.0, 2.0],
            b: [3.0, -4.0],
        };
        assert_eq!(line.furthest([0.0, 1.0]), 2.0);
        assert_eq!(line.furthest([0.0, -1.0]), 4.0);
    }

    #[test]
    fn the_walls_direction_is_their_common_line() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let x = Vec3::new(1.0, 0.0, 0.0);
        let y = Vec3::new(0.0, 1.0, 0.0);
        let o = Vec3::new(0.0, 0.0, 0.0);
        let flat = |normal| Ruling::Plane { normal, origin: o };
        let about = |axis| Ruling::Axis {
            origin: o,
            axis,
            radius: 1.0,
        };
        // two planar walls, normals x and y: the walls hold z
        let d = walls_direction(&[flat(x), flat(y)], z).unwrap();
        assert!(d.cross(z).length() < 1e-15);
        // a cylinder about z and a plane of normal x
        let d = walls_direction(&[about(z), flat(x)], z).unwrap();
        assert!(d.cross(z).length() < 1e-15);
        // parallel planes: up the wall
        let d = walls_direction(&[flat(y), flat(y * -1.0)], z).unwrap();
        assert!(d.cross(z).length() < 1e-15);
        // a cylinder about z and a plane of normal z: no common line
        assert!(walls_direction(&[about(z), flat(z)], x).is_none());
        // cylinders about x and about z
        assert!(walls_direction(&[about(x), about(z)], x).is_none());
    }

    #[test]
    fn a_cylinder_outside_surface_holds_the_material_inside() {
        let origin = Vec3::new(0.0, 0.0, 0.0);
        let axis = Vec3::new(0.0, 0.0, 1.0);
        let cyl = Implicit::Cone {
            origin,
            axis,
            radius: 10.0,
            tan_angle: 0.0,
        };
        let p = Vec3::new(10.0, 0.0, 3.0);
        let out = Outside::of(cyl, p, Vec3::new(1.0, 0.0, 0.0)).unwrap();
        assert!((out.depth(Vec3::new(9.5, 0.0, 0.0)) - 0.5).abs() < 1e-15);
        assert!((out.depth(Vec3::new(0.0, 10.25, 7.0)) + 0.25).abs() < 1e-15);
        // a bore: the material outside the cylinder
        assert!(Outside::of(cyl, p, Vec3::new(-1.0, 0.0, 0.0)).is_none());
        // a plane's outward normal is the face's
        let plane = Implicit::Plane {
            origin,
            normal: axis,
        };
        let down = Outside::of(plane, origin, axis * -1.0).unwrap();
        assert!((down.depth(Vec3::new(0.0, 0.0, 2.0)) - 2.0).abs() < 1e-15);
    }

    /// A stadium (two lines 20 long, two half circles r 6), its pieces' signed areas summing to
    /// 20 · 12 + 36 pi counter-clockwise, and the negative of that turned round.
    #[test]
    fn a_loop_s_area_is_the_sum_of_its_pieces() {
        use crate::math::PI;
        let pieces = [
            Piece::Line {
                a: [20.0, 9.0],
                b: [40.0, 9.0],
            },
            Piece::Arc {
                center: [40.0, 15.0],
                radius: 6.0,
                start: -PI / 2.0,
                sweep: PI,
            },
            Piece::Line {
                a: [40.0, 21.0],
                b: [20.0, 21.0],
            },
            Piece::Arc {
                center: [20.0, 15.0],
                radius: 6.0,
                start: PI / 2.0,
                sweep: PI,
            },
        ];
        let area: f64 = 0.5 * pieces.iter().map(Piece::twice_area).sum::<f64>();
        let want = 240.0 + 36.0 * PI;
        assert!((area - want).abs() < 1e-11, "{area} vs {want}");
        let back: f64 = 0.5
            * pieces
                .iter()
                .map(|p| p.reversed().twice_area())
                .sum::<f64>();
        assert!((back + want).abs() < 1e-11);
    }
}

//! The flat faces a round of a concave straight edge can be carried on past: for an
//! application that builds a round wider than the flat face beside its edge (a boss's foot
//! on a plate whose face turns into a rounded corner within the round's width,
//! tangency-labs/solidcore#3252) by rounding the edge on the body with that face carried on
//! as a slab behind its plane, and keeping the material the round adds within the face's
//! outline.
//!
//! Not upstream (solidcore's). [`carried_faces`] decides where that construction gives the
//! round the kernel would build on an unbounded face, and measures the slab: the edge is a
//! straight line between two vertices ([`crate::curve::curve::Curve::is_linear`]), concave
//! ([`is_concave_edge`]), a face of it is planar, and at each end of the edge a planar face
//! (other than the edge's own) ends the round: one whose plane holds the carried face's
//! normal and crosses the edge no flatter than [`LEAN`]. The slab is what lies behind the
//! face's plane between those two planes, so each of its ends lies in the plane of the face
//! that ends the round there and adds nothing the round could run into. A face square to
//! the edge is such a face for both faces of the edge, and the slab's outline is then a
//! rectangle; a face that leans (the edge ends on a sloped cut) is one for the face of the
//! edge whose normal its plane holds, and the outline's end follows its trace
//! ([`slab_outline`]). The directions are evaluated at the edge's middle ([`outward`]); the
//! squareness is compared at [`SQUARE`].

use crate::blend::chamfer_side::outward;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::eval::Frame;
use crate::geom::vector2d::Point2;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side as KnotSide;
use crate::prism::profile::{Loop2, Region2, Seg2};
use crate::prism::section::plane_section_regions;
use crate::query::api_queries::{face_get_boundary_loops, face_internal_point};
use crate::query::brep::{
    calculate_bounding_box, face_hits_kept, BoundingBoxOptions, KeptRays, Ray,
};
use crate::surface::cone::Cone;
use crate::surface::implicit::{lies_on, AnalyticSupport, Implicit, SupportKind};
use crate::surface::recognise::analytic_of;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1::faces as faces_of;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2::outer_faceuse;
use crate::topology::face::p4 as face_p4;
use crate::topology::{edge, vertex, EdgeId, FaceId};
use crate::{Brep, Kernel, Point3, Result, SolidError, Vec3};
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

const OP: &str = "blend::carried_face::carried_faces";

/// How far from 0 the cosine between two directions may be for them to be square to each
/// other: the edge and the normal of a face it lies in, the carried face's normal and that
/// of a face whose plane holds it.
pub const SQUARE: f64 = 1e-9;

/// The least cosine between the edge and the normal of a face that ends the round: such a
/// face leans at most 60 degrees from square to the edge, so its trace in the carried face's
/// plane runs at most √3 along the edge for each unit across it.
pub const LEAN: f64 = 0.5;

/// A flat face of a concave straight edge and the slab that carries it on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CarriedFace {
    /// The flat face.
    pub face: FaceId,
    /// The edge's start vertex: the origin of the slab's frame.
    pub origin: Point3,
    /// The unit direction of the edge, from its start to its end.
    pub along: Vec3,
    /// The unit direction in the face's plane square to the edge, with
    /// `along` × `across` the face's outward normal.
    pub across: Vec3,
    /// The slab's outline in (`along`, `across`) from `origin` ([`slab_outline`]): the edge
    /// from the first side to the second, `reach` to either side across it (less on a side
    /// where the ends' traces close on each other), each end along the trace of the face
    /// that ends the round there. A rectangle between square ends.
    pub outline: [[f64; 2]; 4],
    /// The edge's length: how far along it the slab's end lies from its start, on the edge's
    /// line.
    pub length: f64,
    /// How far along the edge the slab's start and its end run for each unit across it: the
    /// traces of the faces that end the round there, 0 for a face square to the edge.
    pub ends: [f64; 2],
    /// The slab's extent along the outward normal: from `-reach` to the face's plane.
    pub depth: [f64; 2],
    /// How far the slab reaches behind the plane and to either side of the edge, and how
    /// far to either side of the plane the face's outline is to be carried: four times the
    /// body's diagonal and the radius together, past everything the round can touch.
    pub reach: f64,
    /// How far from the edge's line a round of the radius asked touches the face's plane, and how far
    /// from it the round stands less than [`LEDGE`] of its radius over that plane.
    pub contact: [f64; 2],
    /// Which way along `across` from the edge's line the other face's material stands, in the
    /// face's plane (`1.0` or `-1.0`): against the other face's outward normal, the edge being
    /// concave.
    pub other_side: f64,
    /// The other face's outward unit normal in the plane square to the edge, along `across` and
    /// along the carried face's normal, where that face is a plane that holds the edge.
    pub other: Option<[f64; 2]>,
    /// Where the other face, a plane, runs on smoothly into a face that turns back behind its
    /// plane (a round of the wall's top edge): how far from the edge's line the first such face
    /// starts, and how far behind the plane the furthest of them reaches.
    pub other_turns: Option<[f64; 2]>,
}

/// Whether `face`'s surface is a plane within `tol`, and then its unit normal (either way).
pub(crate) fn plane_normal(k: &Kernel, b: &Brep, face: FaceId, tol: f64) -> Result<Option<Vec3>> {
    let Some(surface) = b.face(face)?.surface.as_ref() else {
        return Ok(None);
    };
    let planar = surface.is_planar(k, tol)?;
    let len = planar.normal.length();
    if !(planar.is_planar && len > 0.0 && len.is_finite()) {
        return Ok(None);
    }
    Ok(Some(planar.normal * (1.0 / len)))
}

/// The quadrilateral between a slab's two ends from `from` to `to` across the edge, in
/// (`along`, `across`) from the edge's start: the start's corner at `from`, the end's, the
/// end's at `to`, the start's. The start follows the trace `along = start · across` and the
/// end `along = length + end · across`.
fn band(length: f64, [start, end]: [f64; 2], from: f64, to: f64) -> [[f64; 2]; 4] {
    // between square ends (both traces 0) these are exactly 0 and `length`
    let first = |across: f64| 0.0 + start * across;
    let last = |across: f64| length + end * across;
    [
        [first(from), from],
        [last(from), from],
        [last(to), to],
        [first(to), to],
    ]
}

/// The outline of the slab that carries a face on past an edge of length `length`, in the
/// face's plane: (`along`, `across`) from the edge's start, as
/// [`CarriedFace::outline`] lists it (the start's side at `-across`, the end's, the end's
/// at `+across`, the start's). The slab's start follows the trace `along = start · across`
/// of the face that ends the round there and its end `along = length + end · across`
/// (`start` and `end` are 0 for faces square to the edge), out to `reach` on either side.
///
/// Where the traces close on each other on a side they cross `length / |end - start|` from
/// the edge's line, and the slab has nothing past there. On that side it reaches half way
/// from `need` (how far from the edge's line the blend touches the face) to the crossing,
/// so it is past the blend's contact line and short of the crossing by as much. `None`
/// where the crossing is no further than `need`: the blend's contact line has no room
/// between the two faces.
///
/// # Errors
/// [`SolidError::InvalidInput`] for an argument that is not finite.
pub fn slab_outline(
    length: f64,
    start: f64,
    end: f64,
    need: f64,
    reach: f64,
) -> Result<Option<[[f64; 2]; 4]>> {
    if ![length, start, end, need, reach]
        .iter()
        .all(|x| x.is_finite())
    {
        return Err(SolidError::invalid_input(
            "blend::carried_face::slab_outline",
            "the length, the traces, the need and the reach are finite",
        ));
    }
    let closing = end - start;
    // how far the slab reaches at -across and at +across
    let mut sides = [reach, reach];
    if closing != 0.0 {
        let crossing = length / closing.abs();
        if crossing <= need {
            return Ok(None);
        }
        let side = usize::from(closing < 0.0);
        if let Some(s) = sides.get_mut(side) {
            *s = reach.min(0.5 * (need + crossing));
        }
    }
    let [low, high] = sides;
    Ok(Some(band(length, [start, end], -low, high)))
}

/// The outline of the region past the edge's line on the other face's side of it, for a
/// slab of outline `outline` ([`slab_outline`]) on an edge of length `length` whose ends run
/// `ends` along the edge for each unit across it: between the slab's two ends, from the
/// edge's line out to `room`, or to where the slab stops if that is nearer, on the side
/// `other_side` (`1.0` or `-1.0` along `across`). In (`along`, `across`) from the edge's
/// start, as [`band`] lists it. What a blend adds over the other face lies here, not over the
/// carried face's outline.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `room` that is not finite and positive, or another
/// argument that is not finite.
pub fn past_edge_outline(
    length: f64,
    ends: [f64; 2],
    outline: &[[f64; 2]; 4],
    other_side: f64,
    room: f64,
) -> Result<[[f64; 2]; 4]> {
    let finite = [length, ends[0], ends[1], other_side]
        .iter()
        .chain(outline.iter().flatten())
        .all(|x| x.is_finite());
    if !(finite && room.is_finite() && room > 0.0) {
        return Err(SolidError::invalid_input(
            "blend::carried_face::past_edge_outline",
            "the room is finite and positive, and the slab's measures are finite",
        ));
    }
    // the slab reaches from `low` (negative) to `high` across the edge
    let [[_, low], _, [_, high], _] = *outline;
    let (from, to) = if other_side > 0.0 {
        (0.0, room.min(high))
    } else {
        (-room.min(-low), 0.0)
    };
    Ok(band(length, ends, from, to))
}

/// How far the regions that keep a carried-on blend's added material reach, for added
/// material whose exact box runs from `fill_min` to `fill_max` on a body of size `size`. That
/// material touches the edge, so it stands no further off the face's plane or the edge's line
/// than its own box is across: the room is that diagonal and a margin more.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeepRoom {
    /// How far from the face's plane and from the edge's line the kept regions reach: the box's
    /// diagonal, plus a thousandth of the body's size, plus 1.
    pub room: f64,
    /// The thickness the face's sheet is thickened by, to both sides: twice the room.
    pub thickness: f64,
    /// The box past the edge's line runs from this (minus the room) to the room along the
    /// face's normal.
    pub below: f64,
    /// The box the room around the added material's box spans: its corners, the room further
    /// out each way.
    pub block: [[f64; 3]; 2],
}

/// The [`KeepRoom`] of added material whose exact box runs from `fill_min` to `fill_max`, on a
/// body of size `size`.
#[must_use]
pub fn keep_room(fill_min: [f64; 3], fill_max: [f64; 3], size: f64) -> KeepRoom {
    let [x, y, z] = [
        fill_min[0] - fill_max[0],
        fill_min[1] - fill_max[1],
        fill_min[2] - fill_max[2],
    ];
    let room = (x * x + y * y + z * z).sqrt() + size * 1e-3 + 1.0;
    KeepRoom {
        room,
        thickness: 2.0 * room,
        below: -room,
        block: [
            [fill_min[0] - room, fill_min[1] - room, fill_min[2] - room],
            [fill_max[0] + room, fill_max[1] + room, fill_max[2] + room],
        ],
    }
}

/// The space behind the other face of a carried-on edge ([`behind_other`]): `outline` in the
/// frame (`x`, `y`) from the edge's start, extruded along the edge from `along[0]` to `along[1]`.
#[derive(Clone, Debug, PartialEq)]
pub struct BehindOther {
    /// The frame's first unit direction: the carried face's `across`.
    pub x: Vec3,
    /// The frame's second unit direction: the carried face's normal. `x` × `y` runs along the edge.
    pub y: Vec3,
    /// The region's outline, counter-clockwise.
    pub outline: Vec<[f64; 2]>,
    /// Where the region starts and ends along the edge.
    pub along: [f64; 2],
}

/// How far behind the other face's plane [`behind_other`] starts, as a part of `room`: past the
/// blend's own contact with the face, which lies on that plane.
const BEHIND: f64 = 1e-5;

/// The space behind a flat other face of an edge of length `length`, as far as `room` from the
/// edge's line: `other` is that face's outward unit normal along `across` and along the carried
/// face's normal, `along` × `across` ([`CarriedFace::other`]). A blend of a concave edge between
/// two planes adds material in front of both. The slab behind one of them can cut a bore through
/// the other in two, whose end past the slab is then a pocket that the blend may fill: that
/// material lies here.
///
/// `turns` ([`CarriedFace::other_turns`]): from `turns[0]` off the edge's line on, the body itself
/// stands back from the plane, by up to `turns[1]`, and a blend that rolls onto the face there
/// rightly adds material behind the plane. So from there on the space starts that much deeper.
#[must_use]
pub fn behind_other(
    along: Vec3,
    across: Vec3,
    length: f64,
    other: [f64; 2],
    turns: Option<[f64; 2]>,
    room: f64,
) -> BehindOther {
    let [u, w] = other;
    let at = |back: f64, side: f64| [-back * u - side * w, -back * w + side * u];
    let near = BEHIND * room;
    // the way off the edge along the other face, to the carried face's outward side
    let up = if u < 0.0 { -1.0 } else { 1.0 };
    let mut outline = vec![at(near, -room * up)];
    match turns.map(|[from, back]| [from - near, back + near]) {
        Some([from, back]) if from < room => {
            outline.push(at(near, from * up));
            if back < room {
                outline.extend([at(back, from * up), at(back, room * up)]);
                outline.push(at(near + room, room * up));
            } else {
                outline.push(at(near + room, from * up));
            }
        }
        _ => outline.extend([at(near, room * up), at(near + room, room * up)]),
    }
    outline.push(at(near + room, -room * up));
    if up < 0.0 {
        // counter-clockwise, from the same corner as the other way round
        let n = outline.len();
        let turned = outline.iter().rev().cycle().skip(n.saturating_sub(2));
        outline = turned.take(n).copied().collect();
    }
    BehindOther {
        x: across,
        y: along.cross(across),
        outline,
        along: [-room, length + room],
    }
}

/// The space in front of a flat other face, as [`behind_other`] gives the one behind it: where a
/// blend of the edge adds its material.
#[must_use]
pub fn before_other(
    along: Vec3,
    across: Vec3,
    length: f64,
    other: [f64; 2],
    room: f64,
) -> BehindOther {
    behind_other(along, across, length, other.map(|n| -n), None, room)
}

/// A square in the plane of a carried face, in the frame of its slab, that a blend of `reach` on a
/// body of `size` stays inside.
#[must_use]
pub fn all_round(reach: f64, size: f64) -> [[f64; 2]; 4] {
    let far = 2.0 * (size + reach);
    [[-far, -far], [far, -far], [far, far], [-far, far]]
}

impl CarriedFace {
    /// The outline of the region past the edge's line on the other face's side of it, out
    /// to `room` from the line ([`past_edge_outline`]).
    ///
    /// # Errors
    /// As [`past_edge_outline`].
    pub fn past_edge(&self, room: f64) -> Result<[[f64; 2]; 4]> {
        past_edge_outline(self.length, self.ends, &self.outline, self.other_side, room)
    }
}

/// How far `along` a trace runs for each unit `across`, for the planar face at the vertex
/// `v` that ends a round carried on past the face of normal `normal`: a face other than
/// `own` whose plane holds `normal` ([`SQUARE`]) and crosses the edge no flatter than
/// [`LEAN`]; of several, the nearest to square. A face square to the edge ([`SQUARE`]) has
/// the trace 0 exactly, not its normal's rounding, so the slab between square ends is the
/// rectangle to the last bit. `None` without one.
fn end_trace(
    k: &Kernel,
    b: &Brep,
    v: crate::topology::VertexId,
    own: [FaceId; 2],
    frame: [Vec3; 3],
    tol: f64,
) -> Result<Option<f64>> {
    let [along, across, normal] = frame;
    let mut best: Option<f64> = None;
    for f in vertex::faces(b, v)? {
        if own.contains(&f) {
            continue;
        }
        let Some(n) = plane_normal(k, b, f, tol)? else {
            continue;
        };
        let lean = n.dot(along);
        if lean.abs() > 1.0 - SQUARE {
            return Ok(Some(0.0));
        }
        if n.dot(normal).abs() > SQUARE || lean.abs() < LEAN {
            continue;
        }
        let trace = -n.dot(across) / lean;
        if best.is_none_or(|least| trace.abs() < least.abs()) {
            best = Some(trace);
        }
    }
    Ok(best)
}

/// How far from 1 the cosine between two faces' normals may be for one to run on smoothly into
/// the other: half the kernel's angle tolerance (0.25 degrees).
const SMOOTH: f64 = 1e-5;

/// Where the flat face `face` of the edge `e` runs on smoothly into faces that turn back behind
/// its plane ([`CarriedFace::other_turns`]): `normal` is its outward unit normal, `off` the unit
/// direction in it away from the edge, `origin` a point of the edge's line. Such a face is found
/// by its normal at the middle of the edge it shares with `face`, and measured at points along
/// its edges. One that starts at the edge's line itself (a round of the wall's upright edge) is
/// left out, as is one whose edges cannot be evaluated.
fn turns_back(
    k: &Kernel,
    b: &mut Brep,
    (face, e): (FaceId, EdgeId),
    origin: Point3,
    [normal, off]: [Vec3; 2],
    tol: f64,
) -> Result<Option<[f64; 2]>> {
    const STEPS: u32 = 8;
    let points = |b: &Brep, e: EdgeId| -> Result<Vec<Vec3>> {
        let Some(curve) = edge::curve(b, e)? else {
            return Ok(Vec::new());
        };
        let interval = b.edge(e)?.interval;
        let mut out = Vec::new();
        for i in 0..=STEPS {
            let t = interval.evaluate(f64::from(i) / f64::from(STEPS));
            if let Some(p) = curve.evaluate(k, t, 0, true, false)?.first() {
                out.push(Vec3::new(p.x, p.y, p.z) - Vec3::new(origin.x, origin.y, origin.z));
            }
        }
        Ok(out)
    };
    let mut turns: Option<[f64; 2]> = None;
    for shared in face_p4::edges(b, face, None, false, None)? {
        if shared == e {
            continue;
        }
        let middle = b.edge(shared)?.interval.evaluate(0.5);
        for u in edge::edgeuses(b, shared, None, None)? {
            let Ok((next, turned)) = outward(k, b, u, middle) else {
                continue;
            };
            if next == face || turned.dot(normal) < 1.0 - SMOOTH {
                continue;
            }
            let Ok(starts) = points(b, shared) else {
                continue;
            };
            let from = starts.iter().map(|p| p.dot(off)).fold(f64::MAX, f64::min);
            let mut back = 0.0_f64;
            for rim in face_p4::edges(b, next, None, false, None)? {
                for p in points(b, rim).unwrap_or_default() {
                    back = back.max(-p.dot(normal));
                }
            }
            if starts.is_empty() || from <= tol || back <= tol {
                continue;
            }
            turns = Some(turns.map_or([from, back], |[f, d]| [f.min(from), d.max(back)]));
        }
    }
    Ok(turns)
}

/// The flat faces of the straight concave edge `e` that a round of radius `radius` can be
/// carried on past, each with its slab: the face of the edge's blend edge use first. None
/// where the construction does not apply: an edge that is not a straight line between two
/// vertices, not between two faces, or not concave; a face of it that is not planar; an end
/// of the edge without a planar face that ends the round for that face ([`end_trace`]); ends
/// whose traces cross within the round's contact line ([`slab_outline`]). `radius` is how
/// far the blend reaches from the edge: the contact line of a round lies `radius` times the
/// tangent of half the angle between the two faces' normals from it, and no blend is taken
/// to touch the face further off than the larger of the two.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a radius that is not finite and positive; the
/// evaluators' and the topology queries' errors.
pub fn carried_faces(k: &Kernel, b: &mut Brep, e: EdgeId, radius: f64) -> Result<Vec<CarriedFace>> {
    if !(radius.is_finite() && radius > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the radius is finite and positive",
        ));
    }
    let (Some(start), Some(end)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
        return Ok(Vec::new());
    };
    if start == end {
        return Ok(Vec::new());
    }
    let (origin, tip) = (vertex::point(b, start)?, vertex::point(b, end)?);
    let span = tip - origin;
    let length = span.length();
    if !(length > 0.0 && length.is_finite()) {
        return Ok(Vec::new());
    }
    let along = span * (1.0 / length);
    let Some(u0) = edge::blend_edgeuse(k, b, e)? else {
        return Ok(Vec::new());
    };
    let Some(u1) = eu1::radial(b, u0)? else {
        return Ok(Vec::new());
    };
    if !is_concave_edge(k, b, e)? {
        return Ok(Vec::new());
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(Vec::new());
    }
    let tol = (size * 1e-9).max(1e-9);
    // a straight line, whatever curve it is kept as (a prism's upright edge is a B-spline)
    let straight = match edge::curve(b, e)? {
        Some(c) => c.is_linear(k, tol, false)?.linear,
        None => false,
    };
    if !straight {
        return Ok(Vec::new());
    }
    let t = b.edge(e)?.interval.evaluate(0.5);
    let sides = [outward(k, b, u0, t)?, outward(k, b, u1, t)?];
    let own = [sides[0].0, sides[1].0];
    let reach = 4.0 * (size + radius);
    let mut out = Vec::new();
    let [first, second] = sides;
    for ((face, normal), (other_face, other)) in [(first, second), (second, first)] {
        let across = normal.cross(along);
        let other_side = if other.dot(across) < 0.0 { 1.0 } else { -1.0 };
        if plane_normal(k, b, face, tol)?.is_none() || normal.dot(along).abs() > SQUARE {
            continue;
        }
        // the face that ends the round at each end of the edge, for this face
        let frame = [along, across, normal];
        let (Some(at_start), Some(at_end)) = (
            end_trace(k, b, start, own, frame, tol)?,
            end_trace(k, b, end, own, frame, tol)?,
        ) else {
            continue;
        };
        // the contact line of a round between faces whose normals are an angle apart lies
        // the radius times the tangent of half that angle from the edge. Beside a cylinder it is
        // worked out for that; beside any other curved face it is taken as beside the plane that
        // touches it at the edge. It only decides which ways to build the round are tried.
        let cos = normal.dot(other).clamp(-1.0, 1.0);
        let half_tan = ((1.0 - cos) / (1.0 + cos).max(f64::MIN_POSITIVE)).sqrt();
        let contact = match cylinder_curvature(b, other_face, origin, other)? {
            Some(curvature) => contact_beside_a_cylinder(cos, curvature, radius),
            None => None,
        }
        .unwrap_or(radius * half_tan);
        let need = radius * half_tan.max(1.0);
        let Some(outline) = slab_outline(length, at_start, at_end, need, reach)? else {
            continue;
        };
        let flat =
            plane_normal(k, b, other_face, tol)?.is_some() && other.dot(along).abs() <= SQUARE;
        let other_turns = if flat {
            // in the other face, square to the edge, to the carried face's outward side
            let off = other.cross(along);
            let off = if off.dot(normal) < 0.0 { -off } else { off };
            turns_back(k, b, (other_face, e), origin, [other, off], tol)?
        } else {
            None
        };
        out.push(CarriedFace {
            face,
            origin,
            along,
            across,
            outline,
            length,
            ends: [at_start, at_end],
            depth: [-reach, 0.0],
            reach,
            contact: [contact, contact - radius * level_within()],
            other_side,
            other: flat.then(|| [other.dot(across), other.dot(normal)]),
            other_turns,
        });
    }
    Ok(out)
}

/// What stands up on a carried face ([`raised`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Raised {
    /// The face and the faces it runs on into in its own plane ([`run_on_in_plane`]).
    pub faces: Vec<FaceId>,
    /// The edges of its feet on the faces.
    pub rims: Vec<EdgeId>,
    /// Its feet's outlines, in the frame of the face's slab ([`CarriedFace::origin`], `along`,
    /// `across`), each through points of its edges.
    pub feet: Vec<Region2>,
    /// The bores that run down through it past the face, in that frame, each an outline of its own.
    pub bores: Vec<Region2>,
    /// The mouths of the holes in the face that run square into it, in that frame: a blend that
    /// covers one is open over its outline. A mouth wider than the hole under it (a countersink, a
    /// counterbore) is there as it is on the face where its edges are lines and circular arcs, and
    /// is left out where they are not.
    pub open: Vec<Region2>,
    /// The mouths of those of these holes that lean a little ([`BORE_ASIDE`]), each with the two
    /// directions of the plane square to the hole's axis it is drawn in, from the slab's origin: a
    /// blend that covers one is open over it along that axis, their cross product.
    pub open_aside: Vec<([Vec3; 2], Region2)>,
    /// The outlines, square to the face, of what stands beside those holes and covers some of them
    /// ([`leaning_beside_a_foot`]): the blend is not open over these.
    pub aside_feet: Vec<Region2>,
    /// Whether one of the holes in the face is in neither of these: a blend that covers it can't be
    /// opened over it.
    pub unopened: bool,
    /// The lids of those holes that something standing beside them covers in part
    /// ([`open_beside_a_foot`]).
    pub covered: Vec<Region2>,
    /// The bores under those mouths, as they are [`BORE_BELOW`] of the reach further down, each
    /// [`WIDER`] wider where that holds it whole, and the mouths of those of `slanted` with a
    /// [`Slanted::rim`], as much wider.
    pub open_wider: Vec<Region2>,
    /// The mouths of every hole in the face, each a little wider than it is ([`WIDER`]), in
    /// that frame: a thin solid of this outline under the face closes the hole.
    pub lids: Vec<Region2>,
    /// How far along the face's normal the lids go, up to the face: [`LID`] of the round's contact
    /// distance deep.
    pub lid_depth: [f64; 2],
    /// Whether the face ends before the round's contact line ([`CarriedFace::contact`]) somewhere
    /// along the edge: the round itself rolls on over what the face ends at there. Not where only a
    /// hole that cuts the face's straight end does ([`without_bites`]). `false` for a face in more
    /// than one piece ([`Raised::faces`]), which ends where they do together.
    pub short: bool,
    /// Whether it ends so far before it that a round kept over the face alone would end in a ledge
    /// higher than [`LEDGE`] of its radius.
    pub ledge: bool,
    /// The holes that run at an angle to the face, on the face itself or in a foot. The rims of
    /// those with a [`Slanted::bore`] are among `rims`.
    pub slanted: Vec<Slanted>,
}

/// The mouth of a hole in a carried face ([`raised`]).
struct Mouth {
    /// The face with the piece of it the hole is in as its own ([`Raised::faces`]).
    piece: CarriedFace,
    /// Its edges, as that piece uses them.
    rim: Vec<(EdgeId, OrientType)>,
    /// Those the face falls away at. The others are the foot of what stands beside the hole and
    /// covers some of it: the face has one loop round both.
    falls: Vec<(EdgeId, OrientType)>,
    /// Its outline in the frame of the face's slab, a polygon ([`foot_outline`]).
    outline: Loop2,
}

/// A hole that runs at an angle to a carried face ([`Raised::slanted`]): a blend that covers its
/// mouth is open along the hole's own way, not straight over the mouth.
#[derive(Debug, Clone, PartialEq)]
pub struct Slanted {
    /// Its mouth on the face, or the foot it runs through, in the frame of the face's slab. A blend
    /// that adds nothing over this leaves the hole as it is.
    pub mouth: Region2,
    /// The most volume over the mouth with which a blend only grazes it: [`GRAZED`].
    pub grazed: f64,
    /// The hole carried on along its own way; `None` where its walls do not all run one way (a
    /// countersink, a wall of no plain form).
    pub bore: Option<Bore>,
    /// Without a `bore`, the hole's rim and way, where its walls all run one way (an oval hole).
    pub rim: Option<LeaningRim>,
}

/// The rim of a hole at an angle to a carried face, and the way the hole runs: what
/// [`moved_aside`] measures an opening straight over the mouth against.
#[derive(Debug, Clone, PartialEq)]
pub struct LeaningRim {
    /// Points of the rim, one after another all the way round.
    pub points: Vec<Point3>,
    /// The unit direction the hole runs along, out of the face.
    pub way: Vec3,
    /// The face's outward normal.
    pub up: Vec3,
}

/// How far aside of the hole's own rim, at most, that of an opening straight over its mouth may lie
/// and still stand for it ([`moved_aside`]), in mm: a hundredth, and a hundredth of that for what the
/// measure itself, taken at points of the rim, is out by.
pub const STRAIGHT_ENOUGH: f64 = 0.0101;

/// A hole's outline square to the way it runs.
#[derive(Debug, Clone, PartialEq)]
pub struct Bore {
    /// A point of the face, in the hole's mouth: the origin of the outline's frame.
    pub origin: Point3,
    /// The frame's first unit direction.
    pub x: Vec3,
    /// The frame's second unit direction: `x` × `y` runs along the hole, out of the face.
    pub y: Vec3,
    /// The outline.
    pub outline: Region2,
    /// The outline, [`WIDER`] wider where that holds it whole.
    pub wider: Region2,
    /// The cosine between the hole's way and the face's normal.
    pub steep: f64,
    /// How far the hole's mouth reaches from `origin` at most.
    pub width: f64,
}

/// Where a hole of cosine `steep` and mouth `width` ([`Bore`]) starts and ends along its way to
/// pass through everything within `room` of the face's plane, on both sides of it.
#[must_use]
pub fn bore_span(steep: f64, width: f64, room: f64) -> [f64; 2] {
    let far = (room + width) / steep;
    [-far, far]
}

/// How thin what a blend adds over a hole's mouth is where it only grazes the hole, on average as a
/// share of the mouth's width (the root of its area). A hole at an angle moves aside by less than
/// that over so little height, and the opening straight over its mouth is as good as its own.
const GRAZED: f64 = 0.01;

/// A [`Slanted`] hole of outline `mouth` on the face, or in the foot `mouth`.
fn slanted(mouth: Loop2, bore: Option<Bore>, rim: Option<LeaningRim>) -> Result<Slanted> {
    let mouth = left_turning(mouth)?;
    let area = mouth.outer.signed_area()?.value.abs();
    Ok(Slanted {
        mouth,
        grazed: GRAZED * area * crate::math::det::sqrt(area),
        bore,
        rim,
    })
}

/// The least cosine between a hole's way and the face's normal it is carried on at (84 degrees):
/// a flatter one runs along under the face rather than into it.
const LEAST_STEEP: f64 = 0.1;

/// The point and the unit direction of the axis, and the radius, of a face that is a cylinder, also
/// one written as a spline (a hole's wall can come out of a boolean so), where that is proved.
///
/// # Errors
/// A cancellation; any other failure to tell leaves the face as no cylinder.
fn cylinder(k: &Kernel, b: &Brep, face: FaceId) -> Result<Option<(Point3, Vec3, f64)>> {
    let Some(surface) = b.face(face)?.surface.as_ref() else {
        return Ok(None);
    };
    let known = match cylinder_or_other(k, surface) {
        Ok(known) => known,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => None,
    };
    let Some(Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    }) = known
    else {
        return Ok(None);
    };
    let len = axis.length();
    let sound = len > 0.0 && len.is_finite() && radius > 0.0 && radius.is_finite();
    Ok((tan_angle == 0.0 && sound).then(|| (origin, axis * (1.0 / len), radius)))
}

/// The analytic surface `surface` is, a spline's proved on it. A spline is read as a cylinder off
/// its own control circles first: [`analytic_of`] fits the axis to its normals, and on a cylinder
/// two fits are equally good, the axis and none, so it can miss one.
fn cylinder_or_other(k: &Kernel, surface: &Surface) -> Result<Option<Implicit>> {
    if let SurfaceKind::BSpline(form) = surface.kind() {
        match AnalyticSupport::derive(k, SupportKind::Cylinder, form) {
            Ok(support) if lies_on(form, &support.implicit())? => {
                return Ok(Some(support.implicit()));
            }
            Err(e) if e.is_cancelled() => return Err(e),
            _ => {}
        }
    }
    Ok(analytic_of(k, surface, 0.0)?.map(|r| r.implicit))
}

/// The unit directions of a frame square to the way `d` of a hole in the face of `c`.
fn across_way(c: &CarriedFace, d: Vec3) -> Option<(Vec3, Vec3)> {
    let near = if c.along.dot(d).abs() <= c.across.dot(d).abs() {
        c.along
    } else {
        c.across
    };
    let x = near - d * near.dot(d);
    let len = x.length();
    (len > 0.5).then(|| {
        let x = x * (1.0 / len);
        (x, d.cross(x))
    })
}

/// How far aside, over the way it runs, a hole may move and still run square to the face, and two
/// walls may part and still run one way: more than the axis read off a spline is out by.
const ONE_WAY: f64 = 1e-7;

/// Whether a hole that runs along `d` runs square to the face of normal `up`.
fn is_square(d: Vec3, up: Vec3) -> bool {
    d.cross(up).length() <= ONE_WAY
}

/// A [`Bore`] along `d` of the outline `segs` in the frame (`origin`, `x`, `y`), its mouth reaching
/// `width` from `origin`. `None` where the outline does not close or runs too flat.
fn bore_along(
    [origin, d, x, y]: [Vec3; 4],
    up: Vec3,
    segs: Vec<Seg2>,
    width: f64,
) -> Result<Option<Bore>> {
    let steep = d.dot(up);
    let outline = Loop2 { segs };
    if steep < LEAST_STEEP || !width.is_finite() || !outline.is_closed(MIN_SECTION_TOL) {
        return Ok(None);
    }
    let outer = match outline.signed_area()?.sign() {
        Some(true) => outline,
        Some(false) => outline.reversed(),
        None => return Ok(None),
    };
    let region = |outer: Loop2| Region2 {
        outer,
        holes: Vec::new(),
    };
    Ok(Some(Bore {
        origin,
        x,
        y,
        wider: region(widened(&outer, FOOT_SAMPLES)),
        outline: region(outer),
        steep,
        width,
    }))
}

/// The way out of the face of `c` that every wall of the hole of rim `rim` runs along, and the
/// hole's outline square to it: the walls are the faces across the rim from `faces`, planes and
/// cylinders. `None` where they do not all run one way.
fn hole_way(
    k: &Kernel,
    b: &Brep,
    c: &CarriedFace,
    faces: &[FaceId],
    rim: &[(EdgeId, OrientType)],
) -> Result<Option<(Vec3, Option<Bore>)>> {
    let up = c.along.cross(c.across);
    let tol = b.tolerance();
    let mut round = Vec::new();
    let mut flat: Vec<Vec3> = Vec::new();
    for &(e, _) in rim {
        let beyond = edge::faces(b, e, None)?;
        let mut walls = beyond.into_iter().filter(|f| !faces.contains(f));
        let (Some(wall), None) = (walls.next(), walls.next()) else {
            return Ok(None);
        };
        let axis = cylinder(k, b, wall)?;
        if axis.is_none() {
            let Some(n) = plane_normal(k, b, wall, tol)? else {
                return Ok(None);
            };
            flat.push(n);
        }
        round.push(axis);
    }
    let way = round.iter().flatten().map(|&(_, axis, _)| axis).next();
    let way = way.or_else(|| {
        let first = flat.first()?;
        let crossed = flat.iter().map(|n| first.cross(*n));
        let way = crossed.max_by(|a, b| a.length().total_cmp(&b.length()))?;
        (way.length() > 1e-3).then(|| way * (1.0 / way.length()))
    });
    let Some(way) = way else {
        return Ok(None);
    };
    let d = if way.dot(up) < 0.0 { -way } else { way };
    let along = |axis: Vec3| axis.cross(d).length() <= ONE_WAY;
    if !(flat.iter().all(|n| n.dot(d).abs() <= ONE_WAY)
        && round.iter().flatten().all(|&(_, axis, _)| along(axis)))
    {
        return Ok(None);
    }
    let Some((x, y)) = across_way(c, d).filter(|_| !is_square(d, up)) else {
        return Ok(Some((d, None)));
    };
    let mut origin = None;
    let mut width = 0.0_f64;
    let mut segs = Vec::new();
    for (&(e, sense), axis) in rim.iter().zip(&round) {
        let Some(curve) = b.edge(e)?.curve.as_ref() else {
            return Ok(Some((d, None)));
        };
        let span = edge::interval(b, e)?;
        let mut points = Vec::new();
        for i in 0..=FOOT_SAMPLES {
            #[allow(clippy::cast_precision_loss)]
            let t = i as f64 / FOOT_SAMPLES as f64;
            let t = if sense == OrientType::Same {
                t
            } else {
                1.0 - t
            };
            let p = curve.evaluate_point(k, span.evaluate(t))?;
            let q = p - *origin.get_or_insert(p);
            width = width.max(q.length());
            points.push(Point2::new(q.dot(x), q.dot(y)));
        }
        let (Some(&from), Some(&to), Some(&at)) = (points.first(), points.last(), origin.as_ref())
        else {
            return Ok(Some((d, None)));
        };
        segs.push(match *axis {
            None => Seg2::Line { a: from, b: to },
            Some((on, _, radius)) => {
                let on = on - at;
                let center = Point2::new(on.dot(x), on.dot(y));
                Seg2::Arc {
                    center,
                    radius,
                    start: crate::math::det::atan2(from.y - center.y, from.x - center.x),
                    sweep: turned_about(center, &points),
                }
            }
        });
    }
    let Some(origin) = origin else {
        return Ok(Some((d, None)));
    };
    if let Some(whole) = one_circle(&segs, tol) {
        segs = vec![whole];
    }
    Ok(Some((d, bore_along([origin, d, x, y], up, segs, width)?)))
}

/// How many points of a rim [`leaning_rim`] takes: between two of them a round rim bows by a
/// thousandth of its radius.
const RIM_POINTS: usize = 64;

/// At how many points of each of its edges the wall beside a rim is read.
const WALL_READS: usize = 8;

/// How far off square to a hole's way the normals of its walls may be read and the walls still run
/// that way: over a blend's height that moves them far less than [`STRAIGHT_ENOUGH`].
const READ_ONE_WAY: f64 = 1e-5;

/// The rim `rim` of a hole in the face of `c` and the way its walls run, whatever their form: the
/// one direction square to every wall's normal, read at points along the rim. `None` where there is
/// none. `faces` as [`hole_way`]'s.
///
/// # Errors
/// A cancellation; any other failure to read the walls leaves the way as not known.
fn leaning_rim(
    k: &Kernel,
    b: &Brep,
    c: &CarriedFace,
    faces: &[FaceId],
    rim: &[(EdgeId, OrientType)],
) -> Result<Option<LeaningRim>> {
    match read_leaning_rim(k, b, c, faces, rim) {
        Err(e) if !e.is_cancelled() => Ok(None),
        read => read,
    }
}

/// [`leaning_rim`], its failures as they come.
fn read_leaning_rim(
    k: &Kernel,
    b: &Brep,
    c: &CarriedFace,
    faces: &[FaceId],
    rim: &[(EdgeId, OrientType)],
) -> Result<Option<LeaningRim>> {
    let up = c.along.cross(c.across);
    let each = RIM_POINTS
        .checked_div(rim.len())
        .unwrap_or(0)
        .max(WALL_READS);
    let mut points = Vec::new();
    let mut normals: Vec<Vec3> = Vec::new();
    for &(e, sense) in rim {
        let beyond = edge::faces(b, e, None)?;
        let mut walls = beyond.into_iter().filter(|f| !faces.contains(f));
        let (Some(wall), None) = (walls.next(), walls.next()) else {
            return Ok(None);
        };
        let Some(curve) = b.edge(e)?.curve.as_ref() else {
            return Ok(None);
        };
        let span = edge::interval(b, e)?;
        let at = |i: usize, of: usize| {
            #[allow(clippy::cast_precision_loss)]
            let t = i as f64 / of as f64;
            let t = if sense == OrientType::Same {
                t
            } else {
                1.0 - t
            };
            curve.evaluate_point(k, span.evaluate(t))
        };
        for i in 0..each {
            points.push(at(i, each)?);
        }
        for i in 0..WALL_READS {
            let p = at(i, WALL_READS)?;
            let Some(n) = face_normal_at(k, b, wall, p, 10.0 * b.tolerance())? else {
                return Ok(None);
            };
            normals.push(n);
        }
    }
    let crossed = normals
        .iter()
        .enumerate()
        .flat_map(|(i, n)| normals.iter().skip(i + 1).map(|m| n.cross(*m)));
    let Some(way) = crossed.max_by(|a, b| a.length().total_cmp(&b.length())) else {
        return Ok(None);
    };
    let len = way.length();
    if len.is_nan() || len <= 1e-3 {
        return Ok(None);
    }
    let way = way * (1.0 / len);
    let way = if way.dot(up) < 0.0 { -way } else { way };
    let one_way = normals.iter().all(|n| n.dot(way).abs() <= READ_ONE_WAY);
    Ok((one_way && way.dot(up) >= LEAST_STEEP).then_some(LeaningRim { points, way, up }))
}

/// How far aside of the hole's own rim that of an opening straight over the mouth of `hole` lies,
/// at most, where the two come out of `fill`, what a blend adds over the face. Each point of the
/// mouth's rim comes out straight over itself and along the hole's way; between the two, what runs
/// along the rim there moves nothing aside.
///
/// # Errors
/// Those of [`face_hits_kept`].
pub fn moved_aside(k: &Kernel, fill: &mut Brep, hole: &LeaningRim) -> Result<f64> {
    let mut kept = KeptRays::default();
    // (a point the blend does not lie over stays where it is, on the face)
    let mut out = |p: Point3, d: Vec3| -> Result<Point3> {
        let hits = face_hits_kept(k, fill, Ray::new(p, d)?, &mut kept)?;
        Ok(p + d * hits.iter().map(|h| h.distance).fold(0.0, f64::max))
    };
    let mut straight = Vec::new();
    let mut own = Vec::new();
    for &p in &hole.points {
        straight.push(out(p, hole.up)?);
        own.push(out(p, hole.way)?);
    }
    let before = straight
        .iter()
        .cycle()
        .skip(straight.len().saturating_sub(1));
    let after = straight.iter().cycle().skip(1);
    let aside = straight.iter().zip(&own).zip(before.zip(after));
    Ok(aside
        .map(|((s, o), (a, z))| {
            let (off, along) = (*o - *s, *z - *a);
            let len = along.length();
            if len > 0.0 {
                off.cross(along).length() / len
            } else {
                off.length()
            }
        })
        .fold(0.0, f64::max))
}

/// The whole circle that the arcs `segs` go round once between them, each on it within `tol`: the
/// outline of a hole with one round wall, however its rim is split. Their own ends meet only as
/// closely as the rim's edges were made.
fn one_circle(segs: &[Seg2], tol: f64) -> Option<Seg2> {
    let mut whole: Option<(Point2, f64, f64)> = None;
    let mut turned = 0.0;
    for seg in segs {
        let Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } = *seg
        else {
            return None;
        };
        let (at, size, _) = *whole.get_or_insert((center, radius, start));
        if at.distance(center) > tol || (size - radius).abs() > tol {
            return None;
        }
        turned += sweep;
    }
    let (center, radius, start) = whole?;
    let turn = TAU;
    // (a share of a turn: rounding, and the rim's own gaps, are far below it)
    ((turned.abs() - turn).abs() < 1e-3 * turn).then_some(Seg2::Arc {
        center,
        radius,
        start,
        sweep: turn,
    })
}

/// How far `points` turn about `center`, one after another.
fn turned_about(center: Point2, points: &[Point2]) -> f64 {
    let next = points.iter().skip(1);
    points
        .iter()
        .zip(next)
        .map(|(p, q)| {
            let (px, py) = (p.x - center.x, p.y - center.y);
            let (qx, qy) = (q.x - center.x, q.y - center.y);
            crate::math::det::atan2(px * qy - py * qx, px * qx + py * qy)
        })
        .sum()
}

/// The round bore through what stands on the face of `c` that `hole`, its section `depth` below the
/// face, is cut by: the cylinder of the body that every point of the section lies on, and the way
/// out of the face it runs. `None` where no cylinder holds them.
fn round_bore(
    k: &Kernel,
    b: &Brep,
    c: &CarriedFace,
    hole: &Loop2,
    depth: f64,
    tol: f64,
) -> Result<Option<(Vec3, Option<Bore>)>> {
    let up = c.along.cross(c.across);
    let points: Vec<Vec3> = hole
        .segs
        .iter()
        .flat_map(|s| [0.0, 0.25, 0.5, 0.75].map(|t| s.point_at(t)))
        .map(|p| c.origin - up * depth + c.along * p.x + c.across * p.y)
        .collect();
    for face in faces_of(b, None)? {
        let Some((on, axis, radius)) = cylinder(k, b, face)? else {
            continue;
        };
        let off = |p: &Vec3| ((*p - on).cross(axis).length() - radius).abs();
        if points.is_empty() || !points.iter().all(|p| off(p) <= 10.0 * tol) {
            continue;
        }
        let d = if axis.dot(up) < 0.0 { -axis } else { axis };
        let steep = d.dot(up);
        let Some((x, y)) = across_way(c, d).filter(|_| !is_square(d, up) && steep >= LEAST_STEEP)
        else {
            return Ok(Some((d, None)));
        };
        let origin = on + d * ((c.origin - on).dot(up) / steep);
        let circle = Seg2::Arc {
            center: Point2::new(0.0, 0.0),
            radius,
            start: 0.0,
            sweep: TAU,
        };
        let bore = bore_along([origin, d, x, y], up, vec![circle], radius / steep)?;
        return Ok(Some((d, bore)));
    }
    Ok(None)
}

/// How far below the face, as a share of the round's reach, a bore must run to count as one of the
/// part's holes there and not as a pocket in what stands on the face.
const BORE_BELOW: f64 = 1e-3;

/// How far aside, as a share of that depth, a hole's middle may move over the lower half of it and
/// still run square to the face.
const BORE_ASIDE: f64 = 0.01;

/// The middle of the box round `outline`.
fn middle(outline: &Loop2) -> Point2 {
    let [lo, hi] = box_of(outline);
    Point2::new(0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]))
}

/// The least and the greatest corner of the box round `outline`.
fn box_of(outline: &Loop2) -> [[f64; 2]; 2] {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for seg in &outline.segs {
        for i in 0..FOOT_SAMPLES {
            #[allow(clippy::cast_precision_loss)]
            let p = seg.point_at(i as f64 / FOOT_SAMPLES as f64);
            lo = [lo[0].min(p.x), lo[1].min(p.y)];
            hi = [hi[0].max(p.x), hi[1].max(p.y)];
        }
    }
    [lo, hi]
}

/// How much wider than a hole its outline is taken, as a share of its size, where a side on the
/// hole's own wall would be in the way: what the blend lacks over an open bore ends on that wall, and
/// a cut along it can fail or leave a sliver. More than a polygon through [`FOOT_SAMPLES`] points of
/// a circle lies inside it (0.5 %).
const WIDER: f64 = 0.02;

/// `outline` as a polygon through `per` points of each piece, [`WIDER`] wider about its middle. An
/// outline that this does not hold whole (an H: its bars' inner sides move into the opening) stays
/// as it is.
fn widened(outline: &Loop2, per: usize) -> Loop2 {
    let at = middle(outline);
    let wide = |p: Point2| {
        let wider = 1.0 + WIDER;
        Point2::new(at.x + (p.x - at.x) * wider, at.y + (p.y - at.y) * wider)
    };
    #[allow(clippy::cast_precision_loss)]
    let share = |i: usize| i as f64 / per as f64;
    let mut segs = Vec::new();
    let mut sides = Vec::new();
    for seg in &outline.segs {
        for i in 0..per {
            let (from, to) = (seg.point_at(share(i)), seg.point_at(share(i + 1)));
            let between = seg.point_at(0.5 * (share(i) + share(i + 1)));
            let (a, b) = (wide(from), wide(to));
            sides.extend(
                [from, between].map(|p| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)),
            );
            segs.push(Seg2::Line { a, b });
        }
    }
    if sides.iter().all(|&s| s >= 0.0) || sides.iter().all(|&s| s <= 0.0) {
        Loop2 { segs }
    } else {
        outline.clone()
    }
}

/// The lid that closes the hole of mouth `outline`, a polygon: [`WIDER`] wider than it, so that no
/// side of the lid lies on the hole's own wall, and turning to the left.
fn lid(outline: &Loop2) -> Result<Region2> {
    left_turning(widened(outline, 1))
}

/// The region in `outer`, turning to the left.
fn left_turning(outer: Loop2) -> Result<Region2> {
    let right = outer.signed_area()?.sign() == Some(false);
    Ok(Region2 {
        outer: if right { outer.reversed() } else { outer },
        holes: Vec::new(),
    })
}

/// The curvature of `face` across its straight edge through `at`, where it is a cylinder and `normal`
/// is its outward normal there: positive where its material is inside the cylinder. `None` for any
/// other surface.
fn cylinder_curvature(b: &Brep, face: FaceId, at: Point3, normal: Vec3) -> Result<Option<f64>> {
    let support = b.face(face)?.surface.as_ref().and_then(AnalyticSupport::of);
    let Some(AnalyticSupport::Cylinder { placement, radius }) = support else {
        return Ok(None);
    };
    // the axis runs along the edge, so square to the normal
    let out = (at - placement.origin()).dot(normal);
    Ok((radius > 0.0).then(|| out.signum() / radius))
}

/// How far from the edge a round of `radius` touches a flat face beside a cylinder of `curvature`
/// ([`cylinder_curvature`]), `cos` the cosine of the angle between their outward normals at the edge:
/// the distance `d` at which a circle that touches the plane also touches the cylinder's, the root of
/// `d² + 2 (sin d - radius (1 - cos)) / curvature = 0` that is `radius tan(angle / 2)` where the
/// curvature is none. `None` where the round never touches both.
fn contact_beside_a_cylinder(cos: f64, curvature: f64, radius: f64) -> Option<f64> {
    let sin = (1.0 - cos * cos).max(0.0).sqrt();
    let rise = 2.0 * radius * (1.0 - cos);
    let square = sin * sin + curvature * rise;
    let d = rise / (sin + square.max(0.0).sqrt());
    (square >= 0.0 && d.is_finite()).then_some(d)
}

/// How thick a hole's lid is, as a share of the round's contact distance on the face: thick enough
/// for the booleans, and thin beside the part.
const LID: f64 = 0.05;

/// How much wider all round than the hole the lid of one that leans a little is, as a share of the
/// lid's thickness: over that the hole's wall moves aside by up to twice [`BORE_ASIDE`].
const LID_WIDER: f64 = 0.04;

/// How far short of the contact line, as a share of its distance from the edge, a face may end and
/// still hold it.
const ENDS_ON_IT: f64 = 1e-6;

/// The highest ledge, as a share of a round's radius, that counts as none.
pub const LEDGE: f64 = 1e-4;

/// How far from its contact line, as a share of its radius, a round stands [`LEDGE`] of the radius
/// over the plane it touches.
fn level_within() -> f64 {
    (LEDGE * (2.0 - LEDGE)).sqrt()
}

/// Whether the face of `c` whose outer loop is `outline`, a polygon, ends nearer than `reach` to the
/// edge's line somewhere between the slab's two ends ([`Raised::short`]), but for the last
/// [`AT_THE_ENDS`] of the way to each: that line crosses the outline there, or lies outside it.
fn ends_short(c: &CarriedFace, outline: &Loop2, reach: f64) -> bool {
    let across = -c.other_side * reach * (1.0 - ENDS_ON_IT);
    let [start, end] = c.ends;
    let (from, to) = (start * across, c.length + end * across);
    let at = |part: f64| from + (to - from) * part;
    let (first, last) = (at(AT_THE_ENDS), at(1.0 - AT_THE_ENDS));
    let crosses = outline.segs.iter().any(|seg| {
        let (a, b) = (seg.point_at(0.0), seg.point_at(1.0));
        let x = a.x + (b.x - a.x) * ((across - a.y) / (b.y - a.y));
        (a.y > across) != (b.y > across) && x > first.min(last) && x < first.max(last)
    });
    crosses || outline.holds(Point2::new(at(0.5), across)) == Some(false)
}

/// How near the slab's ends, as a share of its length, [`ends_short`] does not look: the face itself
/// ends there, on a side that need not run straight.
const AT_THE_ENDS: f64 = 1.0 / 64.0;

/// How many points of an edge the outline of a foot is read at.
const FOOT_SAMPLES: usize = 32;

/// The face of `c` and every face it runs on into in its own plane, across an edge between two
/// faces and from there on: a coplanar cut or an imprint splits one flat face into such pieces (the
/// wall of a cut across a bend line of an unfolded sheet, tangency-labs/solidcraft#40403), and a
/// blend is kept over all of them as over one. The face of `c` comes first.
///
/// # Errors
/// The evaluators' and the topology queries' errors.
pub fn run_on_in_plane(k: &Kernel, b: &mut Brep, c: &CarriedFace) -> Result<Vec<FaceId>> {
    let up = c.along.cross(c.across);
    let tol = b.tolerance();
    let mut faces = vec![c.face];
    let mut next = 0;
    while let Some(&face) = faces.get(next) {
        next += 1;
        for e in face_p4::edges(b, face, None, false, None)? {
            if !edge::is_manifold(b, e)? {
                continue;
            }
            for f in edge::faces(b, e, None)? {
                if faces.contains(&f) || plane_normal(k, b, f, tol)?.is_none() {
                    continue;
                }
                let p = face_internal_point(k, b, f)?;
                if (p - c.origin).dot(up).abs() > tol {
                    continue;
                }
                if face_normal_at(k, b, f, p, tol)?.is_some_and(|n| n.dot(up) > 1.0 - SAME_PLANE) {
                    faces.push(f);
                }
            }
        }
    }
    Ok(faces)
}

/// What stands up on the face of `c` and the faces it runs on into in its plane
/// ([`run_on_in_plane`]): the inner loops whose every edge rises from it (a pin's or a
/// boss's foot, sharp or rounded; a hole's rim falls away), but not a loop that holds `picked`,
/// the edge the round is of. The part has material over the face inside such a foot, so a round
/// that covers a pin fills the space above it too: the material kept over the face's outline is
/// kept over the pin's foot as well. Not over a bore that runs down through the pin past the face
/// ([`BORE_BELOW`]): that is a hole in the face as any other, and stays open. One that ends higher
/// is a pocket in the pin, covered where the round covers its mouth. And the bores that open on the
/// face itself. A hole that runs at an angle to the face, on it or in a foot, is listed apart
/// ([`Raised::slanted`]): the opening straight over it would leave out some of the round.
///
/// # Errors
/// Those of [`face_get_boundary_loops`], [`is_concave_edge`] and [`plane_section_regions`].
pub fn raised(k: &Kernel, b: &mut Brep, c: &CarriedFace, picked: EdgeId) -> Result<Raised> {
    let up = c.along.cross(c.across);
    let faces = run_on_in_plane(k, b, c)?;
    let mut out = Raised {
        faces: faces.clone(),
        ..Raised::default()
    };
    let mut feet: Vec<Loop2> = Vec::new();
    let mut mouths: Vec<Mouth> = Vec::new();
    // the outlines of those not told by their walls to run at an angle
    let mut plain: Vec<Loop2> = Vec::new();
    // and of those that something beside them covers in part, however they run
    let mut in_part: Vec<Loop2> = Vec::new();
    for &face in &faces {
        let loops = face_get_boundary_loops(b, face)?;
        let mut uses = loops.edges.into_iter().zip(loops.orientations);
        // the first loop is the face's outer one
        for (i, &count) in loops.edge_counts.iter().enumerate() {
            let rim: Vec<(EdgeId, OrientType)> = uses.by_ref().take(count).collect();
            // (a face in several pieces ends where they do together, not where one of them does)
            if i == 0 && faces.len() == 1 {
                let mut sides = Vec::new();
                for &side in &rim {
                    let side = foot_outline(k, b, c, &[side])?;
                    sides.push(side.segs.iter().map(|s| s.point_at(0.0)).collect());
                }
                let outline = without_bites(&sides, b.tolerance().max(MIN_SECTION_TOL));
                let [contact, level] = c.contact;
                out.short = ends_short(c, &outline, contact);
                out.ledge = level > 0.0 && ends_short(c, &outline, level);
            }
            if i == 0 || rim.is_empty() || rim.iter().any(|&(e, _)| e == picked) {
                continue;
            }
            let mut falls = Vec::new();
            // (round another piece of the face, filling a hole in this one, nothing stands or falls)
            let mut piece = true;
            for &(e, way) in &rim {
                let beyond = edge::faces(b, e, None)?;
                piece = piece && beyond.iter().all(|f| faces.contains(f));
                let rises = is_concave_edge(k, b, e)
                    .and_then(|corner| Ok(corner || foot_rises(k, b, face, c, e, up)?));
                // (one edge that falls makes it a hole's, whatever can be told of the others)
                if !(if falls.is_empty() {
                    rises?
                } else {
                    rises.unwrap_or(false)
                }) {
                    falls.push((e, way));
                }
            }
            if piece {
                continue;
            }
            if falls.is_empty() {
                feet.push(foot_outline(k, b, c, &rim)?);
                out.rims.extend(rim.into_iter().map(|(e, _)| e));
                continue;
            }
            let mouth = foot_outline(k, b, c, &rim)?;
            let covered = falls.len() < rim.len();
            mouths.push(Mouth {
                piece: CarriedFace { face, ..*c },
                rim: rim.clone(),
                falls,
                outline: mouth.clone(),
            });
            // (one covered in part is never cut along its own way: the blend stays open straight
            // over the hole and what covers it)
            if covered {
                in_part.push(mouth);
                continue;
            }
            match hole_way(k, b, c, &faces, &rim)? {
                Some((d, bore)) if !is_square(d, up) => {
                    let known = if bore.is_some() {
                        out.rims.extend(rim.into_iter().map(|(e, _)| e));
                        None
                    } else {
                        leaning_rim(k, b, c, &faces, &rim)?
                    };
                    if known.is_some() {
                        out.open_wider.push(left_turning(widened(&mouth, 1))?);
                    }
                    out.slanted.push(slanted(mouth, bore, known)?);
                }
                // walls of no plain form can run one way all the same: an oval hole's
                None => match leaning_rim(k, b, c, &faces, &rim)? {
                    Some(known) if known.way.cross(up).length() > READ_ONE_WAY => {
                        out.open_wider.push(left_turning(widened(&mouth, 1))?);
                        out.slanted.push(slanted(mouth, None, Some(known))?);
                    }
                    _ => plain.push(mouth),
                },
                Some(_) => plain.push(mouth),
            }
        }
    }
    if feet.is_empty() && mouths.is_empty() {
        return Ok(out);
    }
    let [contact, _] = c.contact;
    out.lid_depth = [-LID * contact, 0.0];
    let tol = b.tolerance().max(MIN_SECTION_TOL);
    for m in &mouths {
        // round a hole and what covers it in part the outline turns in, where [`widened`] can't
        // widen it: as a polygon it would leave a gap along every piece of an arc
        let exact = if m.falls.len() < m.rim.len() {
            mouth_outline(k, b, &m.piece, &m.rim, tol)?
        } else {
            None
        };
        let closing = match exact {
            Some(outer) => Region2 {
                outer,
                holes: Vec::new(),
            },
            None => lid(&m.outline)?,
        };
        if m.falls.len() < m.rim.len() {
            out.covered.push(closing.clone());
        }
        out.lids.push(closing);
    }
    let section_at = |depth: f64| -> Result<Vec<Region2>> {
        let at = c.origin - up * depth;
        let below = Frame {
            origin: [at.x, at.y, at.z],
            x_axis: [c.along.x, c.along.y, c.along.z],
            y_axis: [c.across.x, c.across.y, c.across.z],
        };
        plane_section_regions(k, b, &below, tol)
    };
    let holes_at = |depth: f64| -> Result<Vec<Loop2>> {
        let regions = section_at(depth)?;
        Ok(regions.into_iter().flat_map(|r| r.holes).collect())
    };
    let depth = c.reach * BORE_BELOW;
    let (deep, half) = (holes_at(depth)?, holes_at(0.5 * depth)?);
    // most of its corners: one may lie within a sampled outline's own error of the foot
    let foot_of = |hole: &Loop2| {
        feet.iter().find(|foot| {
            let held = hole
                .segs
                .iter()
                .filter(|s| foot.holds(s.point_at(0.5)) == Some(true))
                .count();
            2 * held > hole.segs.len()
        })
    };
    // A hole at an angle to the face, in a foot or beside it, moves aside on its way down.
    let still = |a: &Loop2, b: &Loop2, depth: f64| {
        let (a, b) = (middle(a), middle(b));
        crate::math::det::hypot(a.x - b.x, a.y - b.y) <= BORE_ASIDE * depth
    };
    let square = |hole: &Loop2| half.iter().any(|o| still(hole, o, depth));
    // Where the middle of a hole that moves aside whole, both its sides by as much, comes out on the
    // face: as far on from halfway up as it moved to there, since this far down it may have moved
    // clear of its mouth. (A pocket with one sloping wall moves its middle too, but narrows: it is
    // open straight over its mouth, as on its other sides.)
    let comes_out = |hole: &Loop2| -> Option<Point2> {
        let ([lo, hi], at) = (box_of(hole), middle(hole));
        let as_wide = |o: &Loop2| {
            let [olo, ohi] = box_of(o);
            let sides = lo.iter().zip(&hi).zip(olo.iter().zip(&ohi));
            sides
                .map(|((a, z), (oa, oz))| (z - a) - (oz - oa))
                .all(|d| d.abs() <= BORE_ASIDE * depth)
        };
        let off = |o: &Point2| crate::math::det::hypot(at.x - o.x, at.y - o.y);
        let up_there = half.iter().filter(|o| as_wide(o)).map(middle);
        up_there
            .filter(|o| off(o) <= depth / LEAST_STEEP)
            .min_by(|a, b| off(a).total_cmp(&off(b)))
            .map(|o| Point2::new(2.0 * o.x - at.x, 2.0 * o.y - at.y))
    };
    // Under the mouths the holes are read less far down, by their own size: they may be shallow, or
    // run through a thin lip, however large the part is.
    let shallow = mouth_depth(&mouths, contact, tol).min(depth);
    let (under_mouths, halfway) = if mouths.is_empty() || shallow >= depth {
        (deep.clone(), half.clone())
    } else {
        (holes_at(shallow)?, holes_at(0.5 * shallow)?)
    };
    // (beside a foot none is told where a hole at an angle runs through one)
    let told_apart = feet.is_empty() || deep.iter().all(square);
    out.unopened = !told_apart && !out.lids.is_empty();
    let mut leaning_lids: BTreeMap<usize, Vec<Region2>> = BTreeMap::new();
    for (at, beside) in mouths.iter().enumerate().filter(|_| told_apart) {
        let Mouth {
            piece,
            rim,
            falls,
            outline: mouth,
        } = beside;
        if falls.len() < rim.len() {
            // what can't be read of the part above the face is not known to cover the hole
            let above = section_at(-shallow).ok();
            let open = match above {
                Some(above) => {
                    let leaning = leaning_beside_a_foot(k, b, beside, tol)?;
                    let made_up = match &leaning {
                        // its rim is a circle only within `oval`
                        Some(hole) => {
                            let near = tol + hole.oval;
                            beside_a_foot(k, b, beside, &under_mouths, &above, near)?
                        }
                        None => None,
                    };
                    if let (Some(leaning), Some((open, feet))) = (leaning, made_up) {
                        // a bore in what covers it runs on up as it does over any foot
                        let in_a_foot = |hole: &Region2| {
                            feet.iter().any(|foot| {
                                let mut sides = hole.outer.segs.iter();
                                sides.all(|s| foot.outer.holds(s.point_at(0.5)) == Some(true))
                            })
                        };
                        let bores: Vec<Region2> = open.into_iter().filter(in_a_foot).collect();
                        // its rim is not quite the arcs of the lid read above, whose sides would lie
                        // almost on the hole's walls
                        let mut lids = vec![leaning.lid(LID_WIDER * LID * contact)];
                        for bore in &bores {
                            lids.push(left_turning(widened(&bore.outer, FOOT_SAMPLES))?);
                        }
                        leaning_lids.insert(at, lids);
                        out.open.extend(bores);
                        out.open_aside.push((leaning.plane, leaning.outline));
                        out.aside_feet.extend(feet);
                        continue;
                    }
                    open_beside_a_foot(k, b, beside, &under_mouths, &above, tol)?
                }
                None => None,
            };
            out.unopened |= open.is_none();
            out.open.extend(open.into_iter().flatten());
            continue;
        }
        let mut under = under_mouths.iter().filter(|h| {
            halfway.iter().any(|o| still(h, o, shallow)) && mouth.holds(middle(h)) == Some(true)
        });
        // the axis tells a small lean however shallow the hole is, up to the angle `still` lets by
        // over half the depth
        let leans = hole_axis(k, b, piece, rim)?.filter(|a| {
            let aside = a.cross(up).length();
            aside > SQUARE && aside <= 2.0 * BORE_ASIDE
        });
        let outer = match leans {
            None => None,
            Some(axis) => aside_outline(k, b, piece, rim, axis, tol)?,
        };
        if let Some(aside) = outer {
            out.open_aside.push(aside);
            continue;
        }
        let column = match (under.next(), under.next()) {
            (None, _) => None,
            (Some(hole), None) if same_outline(mouth, hole, tol) => Some(hole.reversed()),
            // wider or narrower at its mouth than further down, or more than one hole under it
            _ => mouth_outline(k, b, piece, rim, tol)?,
        };
        out.unopened |= column.is_none();
        out.open.extend(column.map(|outer| Region2 {
            outer,
            holes: Vec::new(),
        }));
    }
    for hole in deep {
        if let Some(foot) = foot_of(&hole) {
            let way = round_bore(k, b, c, &hole, depth, tol)?;
            let is_slanted = match way {
                Some((d, _)) => !is_square(d, up),
                None => !square(&hole),
            };
            if is_slanted {
                // (it comes out of what stands there somewhere else than it goes in)
                let bore = way.and_then(|(_, bore)| bore);
                out.slanted.push(slanted(foot.clone(), bore, None)?);
            } else {
                out.bores.push(Region2 {
                    outer: hole.reversed(),
                    holes: Vec::new(),
                });
            }
            continue;
        }
        let at = middle(&hole);
        // A bore at an angle has moved aside this far down, out of the foot it runs through: its own
        // way leads back to the face. (Its rim can lie along the foot's own there, where the boss
        // runs into a leaning face, so its middle is asked.)
        if !feet.is_empty() {
            if let Some((d, Some(bore))) = round_bore(k, b, c, &hole, depth, tol)? {
                let back = depth / bore.steep;
                let on = Point2::new(at.x + d.dot(c.along) * back, at.y + d.dot(c.across) * back);
                if let Some(foot) = feet.iter().find(|foot| foot.holds(on) == Some(true)) {
                    out.slanted.push(slanted(foot.clone(), Some(bore), None)?);
                    continue;
                }
            }
        }
        if square(&hole) {
            let mut open = plain.iter().chain(&in_part);
            if !open.any(|m| m.holds(at) == Some(true)) {
                continue;
            }
            out.open_wider.push(Region2 {
                outer: widened(&hole.reversed(), FOOT_SAMPLES),
                holes: Vec::new(),
            });
        } else if let Some(on) = comes_out(&hole) {
            // (one told by its walls is on the list already)
            let over = plain.iter().chain(&feet);
            let mouth = over.into_iter().find(|m| m.holds(on) == Some(true));
            if let Some(mouth) = mouth {
                out.slanted.push(slanted(mouth.clone(), None, None)?);
            }
        }
    }
    if !leaning_lids.is_empty() {
        let read = std::mem::take(&mut out.lids);
        out.covered.clear();
        for (at, (lid, m)) in read.into_iter().zip(&mouths).enumerate() {
            let lids = leaning_lids.remove(&at).unwrap_or_else(|| vec![lid]);
            if m.falls.len() < m.rim.len() {
                out.covered.extend(lids.iter().cloned());
            }
            out.lids.extend(lids);
        }
    }
    for foot in feet {
        out.feet.push(left_turning(foot)?);
    }
    Ok(out)
}

/// The openings over `mouth`, a hole whose mouth what stands beside it covers in part: the holes
/// just `below` the face in it, which the foot has no part of. `None` unless they are open all the way
/// up, square to the face, that is where the walls at the mouth are, the foot's too (the section below
/// a foot that tapers is wider than the foot), and where these holes and what stands just `above` the
/// face in the mouth make up all of it.
fn open_beside_a_foot(
    k: &Kernel,
    b: &Brep,
    mouth: &Mouth,
    below: &[Loop2],
    above: &[Region2],
    tol: f64,
) -> Result<Option<Vec<Region2>>> {
    if !square_walls(k, b, &mouth.piece, &mouth.rim)? {
        return Ok(None);
    }
    Ok(beside_a_foot(k, b, mouth, below, above, tol)?.map(|(open, _)| open))
}

/// Whether the walls beside the edges `rim` of the face of `c` all stand square to it.
fn square_walls(
    k: &Kernel,
    b: &Brep,
    c: &CarriedFace,
    rim: &[(EdgeId, OrientType)],
) -> Result<bool> {
    let up = c.along.cross(c.across);
    for &(e, _) in rim {
        for wall in edge::faces(b, e, None)? {
            let square = wall == c.face
                || match wall_support(k, b, wall)? {
                    Some(AnalyticSupport::Plane { placement, .. }) => {
                        placement.z_axis().dot(up).abs() <= SQUARE
                    }
                    Some(AnalyticSupport::Cylinder { placement, .. }) => {
                        placement.z_axis().cross(up).length() <= SQUARE
                    }
                    _ => false,
                };
            if !square {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// A round hole that leans a little and whose mouth something covers in part
/// ([`leaning_beside_a_foot`]).
struct LeaningHole {
    /// The directions of the plane square to its axis, from the slab's origin.
    plane: [Vec3; 2],
    /// Its circle there.
    outline: Region2,
    /// Where its axis meets the face, in the face's frame.
    middle: Point2,
    /// Its radius.
    radius: f64,
    /// More than its rim on the face, an ellipse, is off its circle.
    oval: f64,
}

impl LeaningHole {
    /// The circle on the face `wider` than the hole all round.
    fn lid(&self, wider: f64) -> Region2 {
        whole_circle(self.middle, self.radius + wider)
    }
}

/// The disc round `center`.
fn whole_circle(center: Point2, radius: f64) -> Region2 {
    let circle = Seg2::Arc {
        center,
        radius,
        start: 0.0,
        sweep: TAU,
    };
    Region2 {
        outer: Loop2 { segs: vec![circle] },
        holes: Vec::new(),
    }
}

/// The opening over `mouth`, a hole that leans a little ([`BORE_ASIDE`]) and whose mouth what stands
/// square to the face beside it covers in part, as in [`Raised::open_aside`]: its whole circle, the
/// covered part too. `None` where the hole is not one cylinder.
fn leaning_beside_a_foot(
    k: &Kernel,
    b: &Brep,
    mouth: &Mouth,
    tol: f64,
) -> Result<Option<LeaningHole>> {
    let c = &mouth.piece;
    let feet: Vec<_> = mouth
        .rim
        .iter()
        .filter(|edge| !mouth.falls.contains(edge))
        .copied()
        .collect();
    if !square_walls(k, b, c, &feet)? {
        return Ok(None);
    }
    let Some(axis) = hole_axis(k, b, c, &mouth.falls)?.filter(|a| {
        let aside = a.cross(c.along.cross(c.across)).length();
        aside > SQUARE && aside <= 2.0 * BORE_ASIDE
    }) else {
        return Ok(None);
    };
    let Ok(along) = (c.along - axis * axis.dot(c.along)).unitize() else {
        return Ok(None);
    };
    let across = axis.cross(along);
    let aside = CarriedFace {
        along,
        across,
        ..*c
    };
    let mut circle: Option<(Point2, f64, Vec3)> = None;
    for &(e, _) in &mouth.falls {
        let Some((middle, radius)) = wall_circle(k, b, &aside, e)? else {
            return Ok(None);
        };
        let d = middle - c.origin;
        let center = Point2::new(d.dot(along), d.dot(across));
        let same = circle.is_none_or(|(at, r, _)| {
            crate::math::det::hypot(at.x - center.x, at.y - center.y) <= tol
                && (r - radius).abs() <= tol
        });
        if !same {
            return Ok(None);
        }
        circle = Some((center, radius, d));
    }
    let up = c.along.cross(c.across);
    Ok(circle.map(|(center, radius, d)| {
        let on_face = d - axis * (d.dot(up) / axis.dot(up));
        let aside = axis.cross(up).length();
        LeaningHole {
            plane: [along, across],
            outline: whole_circle(center, radius),
            middle: Point2::new(on_face.dot(c.along), on_face.dot(c.across)),
            radius,
            oval: radius * aside * aside,
        }
    }))
}

/// The holes just `below` the face in `mouth`, and what stands just `above` the face in it. `None`
/// unless they make up all of it. `tol`: how far off an arc an edge of the mouth may be.
fn beside_a_foot(
    k: &Kernel,
    b: &Brep,
    mouth: &Mouth,
    below: &[Loop2],
    above: &[Region2],
    tol: f64,
) -> Result<Option<(Vec<Region2>, Vec<Region2>)>> {
    let Some(whole) = mouth_outline(k, b, &mouth.piece, &mouth.rim, tol)? else {
        return Ok(None);
    };
    let whole = whole.signed_area()?.value;
    let within = |outline: &Loop2| mouth.outline.holds(middle(outline)) == Some(true);
    let open: Vec<Region2> = below
        .iter()
        .filter(|hole| within(hole))
        .map(|hole| Region2 {
            outer: hole.reversed(),
            holes: Vec::new(),
        })
        .collect();
    let feet: Vec<Region2> = above.iter().filter(|r| within(&r.outer)).cloned().collect();
    let mut made_up = 0.0;
    for region in open.iter().chain(&feet) {
        for outline in std::iter::once(&region.outer).chain(&region.holes) {
            made_up += outline.signed_area()?.value;
        }
    }
    let all = (made_up - whole).abs() <= BORE_BELOW * whole;
    Ok((all && !open.is_empty()).then_some((open, feet)))
}

/// Half the longer side of the box round `outline`, a polygon.
fn half_width(outline: &Loop2) -> f64 {
    let at = middle(outline);
    outline.segs.iter().fold(0.0_f64, |size, s| {
        let p = s.point_at(0.0);
        size.max((p.x - at.x).abs()).max((p.y - at.y).abs())
    })
}

/// How far below the face the holes under `mouths` are read: [`BORE_BELOW`] of the smallest mouth's
/// half width or of the blend's `contact` distance, whichever is less, but far enough for a section
/// exact within `tol` to tell a hole at an angle ([`BORE_ASIDE`]).
fn mouth_depth(mouths: &[Mouth], contact: f64, tol: f64) -> f64 {
    let least = mouths
        .iter()
        .fold(contact, |least, m| least.min(half_width(&m.outline)));
    (BORE_BELOW * least).max(10.0 * tol / BORE_ASIDE)
}

/// Whether `mouth`, a polygon through [`FOOT_SAMPLES`] points of each of its edges
/// ([`foot_outline`]), runs along `hole` all the way: just to either side of each point inside an
/// edge, one is in the hole and the other is not. `tol`: how exact `hole` is.
fn same_outline(mouth: &Loop2, hole: &Loop2, tol: f64) -> bool {
    let points: Vec<Point2> = mouth.segs.iter().map(|s| s.point_at(0.0)).collect();
    let size = half_width(mouth);
    let off = (10.0 * tol).max(1e-6 * size);
    let next = points.iter().skip(1).chain(points.first());
    let before = points.iter().take(1).chain(points.iter());
    points
        .iter()
        .zip(before.zip(next))
        .zip((0..FOOT_SAMPLES).cycle())
        // the first point of each edge may be a corner
        .filter(|&(_, i)| i != 0)
        .all(|((p, (a, b)), _)| {
            let (x, y) = (b.x - a.x, b.y - a.y);
            let len = crate::math::det::hypot(x, y);
            let (x, y) = (x / len * off, y / len * off);
            let left = hole.holds(Point2::new(p.x - y, p.y + x));
            let right = hole.holds(Point2::new(p.x + y, p.y - x));
            matches!(
                (left, right),
                (Some(true), Some(false)) | (Some(false), Some(true))
            )
        })
}

/// The axis of the hole with the mouth `rim` in the face of `c`, a unit vector out of the face: that
/// of the cylinders and cones beside its edges, or the direction all its flat walls run along. `None`
/// where they have no one such direction, or a wall is any other surface.
fn hole_axis(
    k: &Kernel,
    b: &Brep,
    c: &CarriedFace,
    rim: &[(EdgeId, OrientType)],
) -> Result<Option<Vec3>> {
    let mut axis: Option<Vec3> = None;
    let mut flat: Vec<Vec3> = Vec::new();
    for &(e, _) in rim {
        for wall in edge::faces(b, e, None)?
            .into_iter()
            .filter(|&f| f != c.face)
        {
            let here = match wall_support(k, b, wall)? {
                Some(AnalyticSupport::Plane { placement, .. }) => {
                    flat.push(placement.z_axis());
                    continue;
                }
                Some(
                    AnalyticSupport::Cylinder { placement, .. }
                    | AnalyticSupport::Cone { placement, .. },
                ) => placement.z_axis(),
                _ => return Ok(None),
            };
            if axis.is_some_and(|a| a.cross(here).length() > SQUARE) {
                return Ok(None);
            }
            axis = Some(here);
        }
    }
    let first = flat.first().copied();
    let crossed = first.and_then(|n| {
        let across = flat.iter().map(|m| n.cross(*m));
        across.max_by(|a, b| a.length().total_cmp(&b.length()))
    });
    let Some(Ok(axis)) = axis.or(crossed).map(Vec3::unitize) else {
        return Ok(None);
    };
    if flat.iter().any(|n| n.dot(axis).abs() > SQUARE) {
        return Ok(None);
    }
    let out = axis.dot(c.along.cross(c.across)) < 0.0;
    Ok(Some(if out { -axis } else { axis }))
}

/// What the surface of `wall` is, where it is a plane, a cylinder or a cone: as the face says, or as
/// the net of one that says nothing shows (a boolean may leave a drilled wall as its exact net alone).
pub(crate) fn wall_support(k: &Kernel, b: &Brep, wall: FaceId) -> Result<Option<AnalyticSupport>> {
    let Some(surface) = b.face(wall)?.surface.as_ref() else {
        return Ok(None);
    };
    let named = AnalyticSupport::of(surface);
    let made;
    let net = match surface.kind() {
        SurfaceKind::BSpline(net) => net,
        SurfaceKind::SurfOfExtrusion(extrusion) => {
            made = extrusion.base_with_nurb(k)?;
            &made
        }
        _ => return Ok(named),
    };
    // what the readers can't tell is none
    let cylinder = Cone::is_nurb_surface_cylinder(k, net, 1.0).ok().flatten();
    let read = cylinder.or_else(|| Cone::is_nurb_surface_cone(k, net, 1.0).ok().flatten());
    Ok(read.and_then(|c| AnalyticSupport::of(&Surface::from(c))))
}

/// The opening along `axis` over the hole with the mouth `rim` in the face of `c`: the two directions of
/// the plane square to the axis, from the slab's origin, and the outline in it. Where a wall beside the
/// mouth is a cone and another a cylinder (a countersink that leans: part of its rim lies on each), the
/// whole circle of the widest such cylinder, where it holds the mouth. `None` where the outline is not
/// of lines and arcs.
fn aside_outline(
    k: &Kernel,
    b: &Brep,
    c: &CarriedFace,
    rim: &[(EdgeId, OrientType)],
    axis: Vec3,
    tol: f64,
) -> Result<Option<([Vec3; 2], Region2)>> {
    let Ok(along) = (c.along - axis * axis.dot(c.along)).unitize() else {
        return Ok(None);
    };
    let aside = CarriedFace {
        along,
        across: axis.cross(along),
        ..*c
    };
    let mut cone = false;
    let mut circle: Option<(Point2, f64)> = None;
    let mut points = Vec::new();
    let flat = |p: Point3| {
        let d = p - c.origin;
        Point2::new(d.dot(aside.along), d.dot(aside.across))
    };
    for &(e, _) in rim {
        if let Some((middle, radius)) = wall_circle(k, b, &aside, e)? {
            if circle.is_none_or(|(_, widest)| radius > widest) {
                circle = Some((flat(middle), radius));
            }
        }
        if let Some(curve) = b.edge(e)?.curve.as_ref() {
            let span = edge::interval(b, e)?;
            for part in [0.0, 0.25, 0.5, 0.75] {
                points.push(flat(curve.evaluate_point(k, span.evaluate(part))?));
            }
        }
        for wall in edge::faces(b, e, None)? {
            let here = wall_support(k, b, wall)?;
            cone = cone || matches!(here, Some(AnalyticSupport::Cone { .. }));
        }
    }
    let outer = if cone {
        circle
            .filter(|(center, radius)| {
                points.iter().all(|p| {
                    crate::math::det::hypot(p.x - center.x, p.y - center.y) <= radius + 10.0 * tol
                })
            })
            .map(|(center, radius)| Loop2 {
                segs: vec![Seg2::Arc {
                    center,
                    radius,
                    start: 0.0,
                    sweep: TAU,
                }],
            })
    } else {
        mouth_outline(k, b, &aside, rim, tol)?
    };
    let holes = Vec::new();
    Ok(outer.map(|outer| ([aside.along, aside.across], Region2 { outer, holes })))
}

/// The circle, as its middle and radius, that the edge `e` of the face of `c` lies on seen along the
/// normal of `c`'s frame, where the wall beside it is a cylinder about that direction.
fn wall_circle(k: &Kernel, b: &Brep, c: &CarriedFace, e: EdgeId) -> Result<Option<(Point3, f64)>> {
    let up = c.along.cross(c.across);
    for wall in edge::faces(b, e, None)? {
        if let Some(AnalyticSupport::Cylinder { placement, radius }) = wall_support(k, b, wall)? {
            if placement.z_axis().cross(up).length() <= SQUARE {
                return Ok(Some((placement.origin(), radius)));
            }
        }
    }
    Ok(None)
}

/// The loop `rim` of the face of `c` in the frame of its slab, turning to the left, each edge as the
/// line or the circular arc it is within `tol`, or the arc its wall is ([`wall_circle`]); `None` where
/// one is neither. In a frame turned from the face's, the loop as it is seen along that frame's normal.
fn mouth_outline(
    k: &Kernel,
    b: &Brep,
    c: &CarriedFace,
    rim: &[(EdgeId, OrientType)],
    tol: f64,
) -> Result<Option<Loop2>> {
    /// Steps along an arc, each less than half a turn.
    const STEPS: u32 = 8;
    let flat = |p: Point3| {
        let d = p - c.origin;
        Point2::new(d.dot(c.along), d.dot(c.across))
    };
    let mut segs = Vec::new();
    for &(e, way) in rim {
        let Some(curve) = b.edge(e)?.curve.as_ref() else {
            return Ok(None);
        };
        let span = edge::interval(b, e)?;
        let point = |i: u32| -> Result<Point2> {
            let t = f64::from(i) / f64::from(STEPS);
            let t = if way == OrientType::Same { t } else { 1.0 - t };
            Ok(flat(curve.evaluate_point(k, span.evaluate(t))?))
        };
        if curve.is_linear(k, tol, false)?.linear {
            segs.push(Seg2::Line {
                a: point(0)?,
                b: point(STEPS)?,
            });
            continue;
        }
        let arc = match wall_circle(k, b, c, e)? {
            None => curve
                .is_arc(k, 32, tol)?
                .map(|(place, radius, ..)| (place.origin(), radius)),
            circle => circle,
        };
        let Some((middle, radius)) = arc else {
            return Ok(None);
        };
        let center = flat(middle);
        let angle = |p: Point2| crate::math::det::atan2(p.y - center.y, p.x - center.x);
        let start = angle(point(0)?);
        let (mut sweep, mut last) = (0.0, start);
        for i in 1..=STEPS {
            let here = angle(point(i)?);
            let step = here - last;
            sweep += if step > PI {
                step - TAU
            } else if step <= -PI {
                step + TAU
            } else {
                step
            };
            last = here;
        }
        // a circle of one edge, whole
        if rim.len() == 1 {
            sweep = TAU.copysign(sweep);
        }
        segs.push(Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        });
    }
    let out = Loop2 { segs };
    let right = out.signed_area()?.sign() == Some(false);
    Ok(Some(if right { out.reversed() } else { out }))
}

/// The least tolerance a section's pieces are joined within.
const MIN_SECTION_TOL: f64 = 1e-7;

/// Whether the face across `e` from `face`, in the plane of `c`, lies above it along `up`: a foot
/// that rises smoothly out of the face, whose edge is no corner.
fn foot_rises(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    c: &CarriedFace,
    e: EdgeId,
    up: Vec3,
) -> Result<bool> {
    for f in edge::faces(b, e, None)? {
        if f != face {
            let p = face_internal_point(k, b, f)?;
            return Ok((p - c.origin).dot(up) > b.tolerance());
        }
    }
    Ok(false)
}

/// The loop `rim` of the face of `c` in the frame of its slab, as a polygon through
/// [`FOOT_SAMPLES`] points of each edge.
fn foot_outline(
    k: &Kernel,
    b: &Brep,
    c: &CarriedFace,
    rim: &[(EdgeId, OrientType)],
) -> Result<Loop2> {
    let mut points: Vec<Point2> = Vec::new();
    for &(e, way) in rim {
        let Some(curve) = b.edge(e)?.curve.as_ref() else {
            continue;
        };
        let span = edge::interval(b, e)?;
        for i in 0..FOOT_SAMPLES {
            #[allow(clippy::cast_precision_loss)]
            let t = i as f64 / FOOT_SAMPLES as f64;
            let t = if way == OrientType::Same { t } else { 1.0 - t };
            let d = curve.evaluate_point(k, span.evaluate(t))? - c.origin;
            points.push(Point2::new(d.dot(c.along), d.dot(c.across)));
        }
    }
    Ok(polygon_through(&points))
}

/// The polygon through `points`.
fn polygon_through(points: &[Point2]) -> Loop2 {
    let next = points.iter().skip(1).chain(points.first());
    let segs = points.iter().zip(next);
    Loop2 {
        segs: segs.map(|(&a, &b)| Seg2::Line { a, b }).collect(),
    }
}

/// The line through two points.
type Line = (Point2, Point2);

/// The outer loop `sides` of a face (the points along each edge, without its end), as a polygon with
/// what a hole bites out of a straight side put back: curved edges between two pieces of one line,
/// within `tol`, are that line. A countersink that opens over the end of a wall is a hole in the wall
/// like any other. The wall itself is as long as its straight end, and with it a blend that stays
/// below that end does not roll on over it.
fn without_bites(sides: &[Vec<Point2>], tol: f64) -> Loop2 {
    let starts = || sides.iter().filter_map(|s| s.first().copied());
    let ends = starts().skip(1).chain(starts().take(1));
    let off = |(a, b): Line, p: Point2| {
        let (x, y) = (b.x - a.x, b.y - a.y);
        let long = crate::math::det::hypot(x, y);
        (((p.x - a.x) * y - (p.y - a.y) * x) / long).abs() <= tol
    };
    // each edge with the line of its ends where it is straight
    let edges: Vec<(&Vec<Point2>, Option<Line>)> = sides
        .iter()
        .filter(|s| !s.is_empty())
        .zip(starts().zip(ends))
        .map(|(side, line)| (side, side.iter().all(|&p| off(line, p)).then_some(line)))
        .collect();
    let Some(first) = edges.iter().position(|(_, line)| line.is_some()) else {
        return polygon_through(&sides.concat());
    };
    let along = |(a, b): Line| (b.x - a.x, b.y - a.y);
    let one_line = |a: Line, b: Line| {
        let ((ax, ay), (bx, by)) = (along(a), along(b));
        let (long, short) = if ax * ax + ay * ay >= bx * bx + by * by {
            (a, b)
        } else {
            (b, a)
        };
        // `b` goes on from where `a` ends: a face with one straight side comes round to it again
        let on = (b.0.x - a.1.x) * ax + (b.0.y - a.1.y) * ay;
        ax * bx + ay * by > 0.0 && on > 0.0 && off(long, short.0) && off(long, short.1)
    };
    let mut out: Vec<Point2> = Vec::new();
    let mut curved: Vec<Point2> = Vec::new();
    let mut before = None;
    // from one straight edge round to the same one again
    for (i, (side, line)) in (0..=edges.len()).zip(edges.iter().cycle().skip(first)) {
        let Some(line) = *line else {
            curved.extend(side.iter());
            continue;
        };
        if before.is_none_or(|last| !one_line(last, line)) {
            out.append(&mut curved);
        }
        curved.clear();
        if i < edges.len() {
            out.extend(side.iter());
        }
        before = Some(line);
    }
    polygon_through(&out)
}

/// A closed loop of concave edges round a boss's foot on a flat face, and the slab that carries
/// that face on past where it turns away ([`carried_loop`]).
#[derive(Debug, Clone, PartialEq)]
pub struct CarriedLoop {
    /// Every planar face of the body in the loop's plane, facing the way the loop's face does:
    /// the outline the material a round adds is kept over.
    pub faces: Vec<FaceId>,
    /// A point of the plane: the origin of the slab's frame.
    pub origin: Point3,
    /// The frame's first unit direction, in the plane.
    pub x: Vec3,
    /// The frame's second unit direction, in the plane: `x` × `y` is the face's outward normal.
    pub y: Vec3,
    /// The slab's outline in (`x`, `y`) from `origin`: the body's extent seen along the normal,
    /// and a margin of twice the round's reach and more.
    pub outline: [[f64; 2]; 4],
    /// The slab's extent along the outward normal: from behind the plane to the plane.
    pub depth: [f64; 2],
}

/// How close two unit normals' dot product comes to 1 for the faces to lie on one plane.
const SAME_PLANE: f64 = 1e-9;

/// Where a round of the edges `edges` (a closed loop round a boss's foot), reaching `reach`
/// from them, can be built with the flat face it rolls on carried on behind its plane: every
/// edge has a use on a planar face of one plane (a coplanar cut can split the face, and a small
/// face of the foot may face the other way), and the edges close on themselves, each vertex at
/// two of them. Round a boss's foot the round adds material over that plane only, so keeping
/// what it adds within the plane's faces loses nothing past the edges. `None` where that does
/// not apply: fewer than two edges, no common plane, a vertex not at exactly two of the edges,
/// an edge that is not concave, or a body without size.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a reach that is not finite and positive; the evaluators'
/// and the topology queries' errors.
pub fn carried_loop(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    reach: f64,
) -> Result<Option<CarriedLoop>> {
    if !(reach.is_finite() && reach > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the reach is finite and positive",
        ));
    }
    let mut edges = edges.to_vec();
    edges.sort_unstable();
    edges.dedup();
    if edges.len() < 2 {
        return Ok(None);
    }
    let bounds = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?;
    let size = bounds.size().length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let tol = size * 1e-6 + 1e-6;
    let flat = (size * 1e-9).max(1e-9);
    // Each edge's uses on planar faces: the outward normal at the edge's middle and a point of
    // the plane (the edge's start).
    let mut uses: Vec<Vec<(Vec3, Point3)>> = Vec::new();
    for &e in &edges {
        let Some(start) = edge::start_vertex(b, e)? else {
            return Ok(None);
        };
        let at = vertex::point(b, start)?;
        let Some(u0) = edge::blend_edgeuse(k, b, e)? else {
            return Ok(None);
        };
        let Some(u1) = eu1::radial(b, u0)? else {
            return Ok(None);
        };
        let t = b.edge(e)?.interval.evaluate(0.5);
        let mut planes = Vec::new();
        for u in [u0, u1] {
            let (face, normal) = outward(k, b, u, t)?;
            if plane_normal(k, b, face, flat)?.is_some() {
                planes.push((normal, at));
            }
        }
        uses.push(planes);
    }
    let on_plane = |a: (Vec3, Point3), c: (Vec3, Point3)| {
        a.0.dot(c.0).abs() > 1.0 - SAME_PLANE && (c.1 - a.1).dot(a.0).abs() <= tol
    };
    let Some(first) = uses.first() else {
        return Ok(None);
    };
    let Some((normal, origin)) = first.iter().copied().find(|&cand| {
        uses.iter()
            .all(|planes| planes.iter().any(|&p| on_plane(cand, p)))
    }) else {
        return Ok(None);
    };
    // A loop: each vertex at two of the edges (an edge closed on itself has none).
    let mut at_vertex: BTreeMap<crate::topology::VertexId, usize> = BTreeMap::new();
    for &e in &edges {
        let (Some(v0), Some(v1)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
            return Ok(None);
        };
        if v0 != v1 {
            *at_vertex.entry(v0).or_default() += 1;
            *at_vertex.entry(v1).or_default() += 1;
        }
    }
    if at_vertex.values().any(|&n| n != 2) {
        return Ok(None);
    }
    // Round a convex edge (a pocket's rim) the round takes material off: carried on, the face
    // would close the pocket, and nothing the round adds is there to keep.
    for &e in &edges {
        if !is_concave_edge(k, b, e)? {
            return Ok(None);
        }
    }
    // Every planar face of the body on that plane facing that way, read at one of its vertices.
    let mut faces = Vec::new();
    let vertices = b.vertex_list().to_vec();
    for v in vertices {
        let p = vertex::point(b, v)?;
        if (p - origin).dot(normal).abs() > tol {
            continue;
        }
        for f in vertex::faces(b, v)? {
            if faces.contains(&f) || plane_normal(k, b, f, flat)?.is_none() {
                continue;
            }
            if face_normal_at(k, b, f, p, tol)?.is_some_and(|n| n.dot(normal) > 1.0 - SAME_PLANE) {
                faces.push(f);
            }
        }
    }
    if faces.is_empty() {
        return Ok(None);
    }
    faces.sort_unstable();
    let pick = if normal.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let x = pick - normal * pick.dot(normal);
    let len = x.length();
    if !(len > 0.0 && len.is_finite()) {
        return Ok(None);
    }
    let x = x * (1.0 / len);
    let y = normal.cross(x);
    // The body's box seen along the normal, and a margin: the slab's size changes nothing but
    // whether the round fits, as only the added material over the faces is kept.
    let (lo, hi) = (bounds.min, bounds.max);
    let (mut min, mut max) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for i in 0..8_u8 {
        let c = Point3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        );
        let d = c - origin;
        let q = [d.dot(x), d.dot(y)];
        min = [min[0].min(q[0]), min[1].min(q[1])];
        max = [max[0].max(q[0]), max[1].max(q[1])];
    }
    let margin = 2.0 * reach + size * 1e-3 + 1.0;
    let (a, z) = (
        [min[0] - margin, min[1] - margin],
        [max[0] + margin, max[1] + margin],
    );
    Ok(Some(CarriedLoop {
        faces,
        origin,
        x,
        y,
        outline: [[a[0], a[1]], [z[0], a[1]], [z[0], z[1]], [a[0], z[1]]],
        depth: [-(2.0 * reach + 1.0), 0.0],
    }))
}

/// Outward unit normal of `face` at `p` (within `accept` of its surface), or `None` when the
/// face has no surface, no outer face use, no drop point within `accept`, or a degenerate
/// normal.
pub(crate) fn face_normal_at(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    p: Point3,
    accept: f64,
) -> Result<Option<Vec3>> {
    let Some(surface) = b.face(face)?.surface.as_ref() else {
        return Ok(None);
    };
    let Some(fu) = outer_faceuse(b, face)? else {
        return Ok(None);
    };
    let sign = if b.faceuse(fu)?.orientation == OrientType::Same {
        1.0
    } else {
        -1.0
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let dropped = surface.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default())?;
    if !dropped.success || dropped.gap > accept {
        return Ok(None);
    }
    let normal = surface.evaluate_normal(k, dropped.result_uv, KnotSide::Left, KnotSide::Left)?;
    let len = normal.length();
    if !(len > 0.0 && len.is_finite()) {
        return Ok(None);
    }
    Ok(Some(normal * (sign / len)))
}

/// Whether `b` holds a planar face on the plane through `origin` with outward unit normal along
/// `along` × `across` (matching the unit normal within `1 - 1e-6`, and a vertex of its first
/// edge within `1e-4` of the plane).
///
/// # Errors
/// [`SolidError::InvalidInput`] for non-finite frame vectors or collinear `along` and
/// `across`; the topology and surface queries' errors.
pub fn plane_face_survives(
    k: &Kernel,
    b: &Brep,
    origin: Point3,
    along: Vec3,
    across: Vec3,
) -> Result<bool> {
    const SURVIVES_OP: &str = "blend::carried_face::plane_face_survives";
    if ![
        origin.x, origin.y, origin.z, along.x, along.y, along.z, across.x, across.y, across.z,
    ]
    .iter()
    .all(|x| x.is_finite())
    {
        return Err(SolidError::invalid_input(
            SURVIVES_OP,
            "the origin and plane axes are finite",
        ));
    }
    let raw = along.cross(across);
    let len = raw.length();
    if !(len > 0.0 && len.is_finite()) {
        return Err(SolidError::invalid_input(
            SURVIVES_OP,
            "along and across span a plane",
        ));
    }
    let n = raw * (1.0 / len);
    let tol = b.tolerance().max(1e-9);
    for &f in b.face_list() {
        let Some(nat) = plane_normal(k, b, f, tol)? else {
            continue;
        };
        let Some(fu) = outer_faceuse(b, f)? else {
            continue;
        };
        let sign = if b.faceuse(fu)?.orientation == OrientType::Same {
            1.0
        } else {
            -1.0
        };
        if (nat * sign).dot(n) <= 1.0 - 1e-6 {
            continue;
        }
        let Some(first_edge) = face_p4::edges(b, f, None, false, None)?.into_iter().next() else {
            continue;
        };
        let Some(v) = edge::start_vertex(b, first_edge)? else {
            continue;
        };
        let p = vertex::point(b, v)?;
        if (p - origin).dot(n).abs() < 1e-4 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Midpoint and blend-face outward normal for each `(face, edge)` candidate in `rounded` whose
/// edge tangent at its middle aligns with `along` (`|dir · along| > 0.99`).
///
/// # Errors
/// [`SolidError::InvalidInput`] for a non-finite or zero `along`; the topology and surface
/// queries' errors.
pub fn rolled_edge_samples(
    k: &Kernel,
    rounded: &Brep,
    candidates: &[(FaceId, EdgeId)],
    along: Vec3,
) -> Result<Vec<(Point3, Vec3)>> {
    const SAMPLES_OP: &str = "blend::carried_face::rolled_edge_samples";
    let len = along.length();
    if !(len > 0.0 && len.is_finite()) {
        return Err(SolidError::invalid_input(
            SAMPLES_OP,
            "along is finite and non-zero",
        ));
    }
    let along = along * (1.0 / len);
    let mut out = Vec::new();
    for &(bf, ue) in candidates {
        let Some(curve) = edge::curve(rounded, ue)? else {
            continue;
        };
        let mid_t = rounded.edge(ue)?.interval.evaluate(0.5);
        let Ok(pv) = curve.evaluate(k, mid_t, 1, true, false) else {
            continue;
        };
        let [pos, deriv, ..] = pv.as_slice() else {
            continue;
        };
        let dlen = deriv.length();
        if !(dlen > 0.0 && dlen.is_finite()) {
            continue;
        }
        let dir = *deriv * (1.0 / dlen);
        if dir.dot(along).abs() <= 0.99 {
            continue;
        }
        let p = Point3::new(pos.x, pos.y, pos.z);
        if let Some(bn) = face_normal_at(k, rounded, bf, p, 1e-2)? {
            out.push((p, bn));
        }
    }
    Ok(out)
}

/// Whether any `(point, normal)` in `samples` meets `face` on `body` at an angle past half the
/// kernel's angle tolerance from `face`'s outward normal at `point` (`0.25°`).
///
/// # Errors
/// Those of the topology and surface queries.
pub fn any_sample_tilted_from_face(
    k: &Kernel,
    body: &Brep,
    face: FaceId,
    samples: &[(Point3, Vec3)],
) -> Result<bool> {
    let cos_bound = crate::math::det::cos(0.25_f64.to_radians());
    for &(p, bn) in samples {
        if let Some(on) = face_normal_at(k, body, face, p, 1e-2)? {
            if bn.dot(on) < cos_bound {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::curve::Curve;
    use crate::primitive::api_curves::create_line_segment;
    use crate::query::api_queries::edge_closest_point;
    use crate::sweep::api_brep::create_taper_extrude;

    /// The prism of the polygon `pts` (in xy, counter-clockwise) from z = 0 to `h`.
    fn prism(k: &mut Kernel, pts: &[(f64, f64)], h: f64) -> Brep {
        let n = pts.len();
        let curves: Vec<Curve> = (0..n)
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % n]);
                Curve::from(
                    create_line_segment(Vec3::new(a.0, a.1, 0.0), Vec3::new(b.0, b.1, 0.0))
                        .unwrap(),
                )
            })
            .collect();
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        create_taper_extrude(k, &refs, h, 0.0, 3, false).unwrap()
    }

    /// The edge of `b` through `p`.
    fn edge_at(k: &Kernel, b: &Brep, p: Point3) -> EdgeId {
        b.edge_list()
            .iter()
            .copied()
            .find(|&e| edge_closest_point(k, b, e, p).unwrap().closest.distance < 1e-9)
            .unwrap()
    }

    fn lines(points: &[(f64, f64)]) -> Loop2 {
        let at = |i: usize| {
            let (x, y) = points[i % points.len()];
            Point2::new(x, y)
        };
        Loop2 {
            segs: (0..points.len())
                .map(|i| Seg2::Line {
                    a: at(i),
                    b: at(i + 1),
                })
                .collect(),
        }
    }

    /// A 4 × 2 rectangle taken 2 % wider about its middle (5, 3) spans 4.08 × 2.04, whichever way
    /// it runs. An H does not lie inside itself taken wider: its left bar's inner side at x = -1
    /// would move to x = -1.02 and leave that strip out. It stays as it is.
    fn polygon(corners: &[(f64, f64)]) -> Loop2 {
        let p = |&(x, y): &(f64, f64)| Point2::new(x, y);
        let next = corners.iter().skip(1).chain(corners.first());
        Loop2 {
            segs: corners
                .iter()
                .zip(next)
                .map(|(a, b)| Seg2::Line { a: p(a), b: p(b) })
                .collect(),
        }
    }

    /// A face 32 long and 6 deep, whole and with a notch 0.2 wide down to 4 in its middle: a contact
    /// line at 5 runs off the notched one only, one at 3 off neither and one at 7 off both.
    #[test]
    fn a_narrow_notch_ends_a_face_short() {
        let c = CarriedFace {
            face: FaceId::from_index(0),
            origin: Point3::new(0.0, 0.0, 0.0),
            along: Vec3::new(1.0, 0.0, 0.0),
            across: Vec3::new(0.0, 1.0, 0.0),
            outline: [[0.0; 2]; 4],
            length: 32.0,
            ends: [0.0; 2],
            depth: [-500.0, 0.0],
            reach: 500.0,
            contact: [5.0; 2],
            other_side: -1.0,
            other: None,
            other_turns: None,
        };
        let whole = [(0.0, 0.0), (32.0, 0.0), (32.0, 6.0), (0.0, 6.0)];
        let notched = [
            (0.0, 0.0),
            (32.0, 0.0),
            (32.0, 6.0),
            (16.1, 6.0),
            (16.1, 4.0),
            (15.9, 4.0),
            (15.9, 6.0),
            (0.0, 6.0),
        ];
        for (reach, plain, cut) in [(3.0, false, false), (5.0, false, true), (7.0, true, true)] {
            assert_eq!(ends_short(&c, &polygon(&whole), reach), plain, "{reach}");
            assert_eq!(ends_short(&c, &polygon(&notched), reach), cut, "{reach}");
        }
    }

    /// A wall 32 long and 6 high. A countersink of radius 2 about (10, 5) cuts its top where it is
    /// `sqrt(4 - 1)` to either side, and reaches down to 3. The outline without it is the plain
    /// rectangle, wherever the loop starts, so a contact line at 4 stays on the wall and one at 7
    /// does not. A round top (one curved edge between the upright sides) and a square notch are no
    /// bite and stay.
    #[test]
    fn a_hole_that_cuts_a_wall_s_top_does_not_shorten_the_wall() {
        let p = Point2::new;
        let line = |a: Point2, b: Point2| -> Vec<Point2> {
            let at = |i: usize| i as f64 / FOOT_SAMPLES as f64;
            let on = |t: f64| p(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
            (0..FOOT_SAMPLES).map(|i| on(at(i))).collect()
        };
        let half = 3.0_f64.sqrt();
        let turn = crate::math::det::atan2(1.0, half);
        let bite: Vec<Point2> = (0..FOOT_SAMPLES)
            .map(|i| {
                let t = turn - (PI + 2.0 * turn) * i as f64 / FOOT_SAMPLES as f64;
                p(
                    10.0 + 2.0 * crate::math::det::cos(t),
                    5.0 + 2.0 * crate::math::det::sin(t),
                )
            })
            .collect();
        let mut sides = vec![
            line(p(0.0, 0.0), p(32.0, 0.0)),
            line(p(32.0, 0.0), p(32.0, 6.0)),
            line(p(32.0, 6.0), p(10.0 + half, 6.0)),
            bite,
            line(p(10.0 - half, 6.0), p(0.0, 6.0)),
            line(p(0.0, 6.0), p(0.0, 0.0)),
        ];
        let area = |sides: &[Vec<Point2>]| {
            let outline = without_bites(sides, 1e-6);
            let twice = outline.segs.iter().map(|s| {
                let (a, b) = (s.point_at(0.0), s.point_at(1.0));
                a.x * b.y - b.x * a.y
            });
            0.5 * twice.sum::<f64>()
        };
        for _ in 0..sides.len() {
            assert!((area(&sides) - 32.0 * 6.0).abs() < 1e-9);
            sides.rotate_left(1);
        }
        let round_top: Vec<Point2> = (0..FOOT_SAMPLES)
            .map(|i| {
                let t = PI * i as f64 / FOOT_SAMPLES as f64;
                p(
                    16.0 + 16.0 * crate::math::det::cos(t),
                    6.0 - 3.0 * crate::math::det::sin(t),
                )
            })
            .collect();
        let sagging = [
            line(p(0.0, 0.0), p(32.0, 0.0)),
            line(p(32.0, 0.0), p(32.0, 6.0)),
            round_top,
            line(p(0.0, 6.0), p(0.0, 0.0)),
        ];
        assert!(area(&sagging) < 32.0 * 6.0 - 70.0);
        // a half disc of radius 16 on its straight side has nothing beyond its arc to go on to, with
        // that side whole or with a bite in it, wherever the loop starts
        let arc: Vec<Point2> = (0..FOOT_SAMPLES)
            .map(|i| {
                let t = PI * i as f64 / FOOT_SAMPLES as f64;
                p(
                    16.0 + 16.0 * crate::math::det::cos(t),
                    16.0 * crate::math::det::sin(t),
                )
            })
            .collect();
        let notch: Vec<Point2> = (0..FOOT_SAMPLES)
            .map(|i| {
                let t = PI * (1.0 - i as f64 / FOOT_SAMPLES as f64);
                p(
                    16.0 + 2.0 * crate::math::det::cos(t),
                    2.0 * crate::math::det::sin(t),
                )
            })
            .collect();
        let whole = vec![line(p(0.0, 0.0), p(32.0, 0.0)), arc.clone()];
        let bitten = vec![
            line(p(0.0, 0.0), p(14.0, 0.0)),
            notch,
            line(p(18.0, 0.0), p(32.0, 0.0)),
            arc,
        ];
        for mut half_disc in [whole, bitten] {
            for _ in 0..half_disc.len() {
                let got = area(&half_disc);
                assert!((got - 128.0 * PI).abs() < 2.0, "{got}");
                half_disc.rotate_left(1);
            }
        }
        let corners = [
            (0.0, 0.0),
            (32.0, 0.0),
            (32.0, 6.0),
            (17.0, 6.0),
            (17.0, 4.0),
            (15.0, 4.0),
            (15.0, 6.0),
            (0.0, 6.0),
        ];
        let next = corners.iter().skip(1).chain(corners.first());
        let square: Vec<Vec<Point2>> = corners
            .iter()
            .zip(next)
            .map(|(a, b)| line(p(a.0, a.1), p(b.0, b.1)))
            .collect();
        assert!((area(&square) - (32.0 * 6.0 - 4.0)).abs() < 1e-9);
    }

    /// A round of radius 2 on a floor against an upright post of radius 3, its edge where their
    /// normals are square to each other: the centre of the round is 2 up and 3 + 2 from the post's
    /// axis, which is on the floor's own plane 3 behind the edge, so it touches the floor at
    /// sqrt(25 - 4) - 3. Inside a pipe of radius 10 it is 10 - 2 from the axis: 10 - sqrt(64 - 4).
    /// Beside a plane it is 2.
    #[test]
    fn a_round_beside_a_cylinder_touches_the_floor_where_its_circle_does() {
        let near = |a: Option<f64>, b: f64| assert!((a.unwrap() - b).abs() < 1e-12, "{a:?} {b}");
        near(
            contact_beside_a_cylinder(0.0, 1.0 / 3.0, 2.0),
            21.0_f64.sqrt() - 3.0,
        );
        near(
            contact_beside_a_cylinder(0.0, -0.1, 2.0),
            10.0 - 60.0_f64.sqrt(),
        );
        near(contact_beside_a_cylinder(0.0, 0.0, 2.0), 2.0);
        assert_eq!(contact_beside_a_cylinder(0.0, -1.0, 2.0), None);
    }

    #[test]
    fn a_wider_outline_holds_the_whole_of_the_one_it_is_made_of() {
        let corners = [(3.0, 2.0), (7.0, 2.0), (7.0, 4.0), (3.0, 4.0)];
        let mut back = corners;
        back.reverse();
        for corners in [corners, back] {
            let wide = widened(&lines(&corners), 4);
            let at = middle(&wide);
            assert!((at.x - 5.0).abs() < 1e-12 && (at.y - 3.0).abs() < 1e-12);
            let area = wide.signed_area().unwrap().value.abs();
            assert!((area - 4.08 * 2.04).abs() < 1e-12, "{area}");
        }
        let h = lines(&[
            (-3.0, -3.0),
            (-1.0, -3.0),
            (-1.0, -1.0),
            (1.0, -1.0),
            (1.0, -3.0),
            (3.0, -3.0),
            (3.0, 3.0),
            (1.0, 3.0),
            (1.0, 1.0),
            (-1.0, 1.0),
            (-1.0, 3.0),
            (-3.0, 3.0),
        ]);
        assert_eq!(widened(&h, 4), h);
    }

    /// The space behind the other face of an edge along x with the carried face up (`across` is
    /// then y): behind a wall that leans back 3 in 5 (normal (0, -4, 3) / 5), it starts a hair
    /// behind the wall's plane, reaches `room` further back and `room` to either side, runs
    /// counter-clockwise and spans the edge and `room` past each end.
    #[test]
    fn the_space_behind_the_other_face_starts_at_its_plane() {
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let b = behind_other(x, y, 7.0, [-0.8, 0.6], None, 10.0);
        assert_eq!((b.x, b.y), (y, Vec3::new(0.0, 0.0, 1.0)));
        assert_eq!(b.along, [-10.0, 17.0]);
        let off: Vec<f64> = b.outline.iter().map(|p| p[1] * 0.6 - p[0] * 0.8).collect();
        for (off, want) in off.iter().zip([-1e-4, -1e-4, -10.0001, -10.0001]) {
            assert!((off - want).abs() < 1e-12, "{off} against {want}");
        }
        let area: f64 = (0..4)
            .map(|i| {
                let (p, q) = (b.outline[i], b.outline[(i + 1) % 4]);
                (p[0] * q[1] - q[0] * p[1]) / 2.0
            })
            .sum();
        assert!((area - 200.0).abs() < 1e-9, "{area}");
    }

    /// The same wall, rounded from 3 off the edge's line on so that it stands up to 2 behind its
    /// plane there: the space keeps a hair behind the plane below 3, and past it starts 2 deeper,
    /// so it is smaller by 2 times what is left of the 10 past 3 (and the hair, 1e-4, below it).
    /// Rounds that start past the room change nothing; one deeper than the room leaves nothing
    /// past its start. Whichever way the wall faces, the outline runs counter-clockwise.
    #[test]
    fn the_space_behind_a_wall_with_a_round_top_starts_deeper_there() {
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        for u in [-0.8, 0.8] {
            let area = |turns: Option<[f64; 2]>| -> f64 {
                let b = behind_other(x, y, 7.0, [u, 0.6], turns, 10.0);
                for p in &b.outline {
                    let (back, off) =
                        (-p[0] * u - p[1] * 0.6, (p[1] * u - p[0] * 0.6) * u.signum());
                    assert!((1e-4 - 1e-12..=10.0001 + 1e-9).contains(&back), "{back}");
                    if let Some([from, deep]) = turns {
                        assert!(off < from || back > deep || from > 10.0, "{off}, {back}");
                    }
                }
                let n = b.outline.len();
                (0..n)
                    .map(|i| {
                        let (p, q) = (b.outline[i], b.outline[(i + 1) % n]);
                        (p[0] * q[1] - q[0] * p[1]) / 2.0
                    })
                    .sum()
            };
            assert!((area(None) - 200.0).abs() < 1e-9);
            assert!((area(Some([3.0, 2.0])) - (200.0 - 2.0 * 7.0001)).abs() < 1e-9);
            assert!((area(Some([11.0, 2.0])) - 200.0).abs() < 1e-9);
            assert!((area(Some([3.0, 20.0])) - 10.0 * 12.9999).abs() < 1e-9);
        }
    }

    /// A step 10 long whose wall, from the floor at y = 20 up to y = 36, turns back at the top in
    /// a quarter round of 4: seen from the floor's concave edge the wall runs on into a face that
    /// starts 16 off and reaches 4 back. The floor runs into nothing smooth.
    #[test]
    fn a_wall_with_a_round_top_turns_back() {
        let mut k = Kernel::default();
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let line = |a: Vec3, b: Vec3| Curve::from(create_line_segment(a, b).unwrap());
        let round =
            crate::primitive::api_curves::create_arc(at(16.0, 36.0), 4.0, 0.0, 90.0).unwrap();
        let curves = [
            line(at(0.0, 0.0), at(40.0, 0.0)),
            line(at(40.0, 0.0), at(40.0, 20.0)),
            line(at(40.0, 20.0), at(20.0, 20.0)),
            line(at(20.0, 20.0), at(20.0, 36.0)),
            Curve::from(round),
            line(at(16.0, 40.0), at(0.0, 40.0)),
            line(at(0.0, 40.0), at(0.0, 0.0)),
        ];
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let mut b = create_taper_extrude(&mut k, &refs, 10.0, 0.0, 3, false).unwrap();
        let e = edge_at(&k, &b, Point3::new(20.0, 20.0, 5.0));
        let found = carried_faces(&k, &mut b, e, 6.0).unwrap();
        assert_eq!(found.len(), 2);
        for c in &found {
            if c.along.cross(c.across).y > 0.5 {
                let [from, back] = c.other_turns.unwrap();
                assert!(
                    (from - 16.0).abs() < 1e-9 && (back - 4.0).abs() < 1e-9,
                    "{from}, {back}"
                );
            } else {
                assert_eq!(c.other_turns, None);
            }
        }
    }

    /// An L of legs 40 and width 20, 10 high: its inner upright edge at (20, 20) is concave,
    /// between the planes y = 20 (facing +y) and x = 20 (facing +x), and ends on the flat top
    /// and bottom. Both faces can be carried on: the slab's frame starts at the edge's start,
    /// runs the edge's 10 along it, and `along` × `across` is the face's outward normal. The
    /// body's diagonal is √(40² + 40² + 10²) = √3300, so a radius 6 reaches 4 (√3300 + 6).
    #[test]
    fn an_inner_edge_of_an_l_carries_both_its_faces_on() {
        let mut k = Kernel::default();
        let l = [
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 20.0),
            (20.0, 20.0),
            (20.0, 40.0),
            (0.0, 40.0),
        ];
        let mut b = prism(&mut k, &l, 10.0);
        let e = edge_at(&k, &b, Point3::new(20.0, 20.0, 5.0));
        let found = carried_faces(&k, &mut b, e, 6.0).unwrap();
        assert_eq!(found.len(), 2);
        let reach = 4.0 * (3300.0_f64.sqrt() + 6.0);
        let mut normals = Vec::new();
        for c in &found {
            assert!((c.along.length() - 1.0).abs() < 1e-12 && c.along.z.abs() > 1.0 - 1e-12);
            assert!((c.origin - Point3::new(20.0, 20.0, c.origin.z)).length() < 1e-9);
            assert!(c.across.dot(c.along).abs() < 1e-12);
            // the box the kernel measures may be padded: no less than the exact reach, and close
            assert!(
                c.reach >= reach - 1e-9 && c.reach < reach * 1.01,
                "{} vs {reach}",
                c.reach
            );
            assert_eq!(
                c.outline,
                [
                    [0.0, -c.reach],
                    [10.0, -c.reach],
                    [10.0, c.reach],
                    [0.0, c.reach]
                ]
            );
            assert_eq!(c.depth, [-c.reach, 0.0]);
            // the material in the face's plane stands toward the other face's inside: in
            // y = 20 at x < 20, in x = 20 at y < 20
            let n = c.along.cross(c.across);
            let toward = c.across * c.other_side;
            assert!(
                (toward - Vec3::new(-n.y, -n.x, 0.0)).length() < 1e-9,
                "{toward:?} for {n:?}"
            );
            normals.push(n);
        }
        let is = |n: Vec3, x: f64, y: f64| (n - Vec3::new(x, y, 0.0)).length() < 1e-9;
        assert!(
            normals.iter().any(|&n| is(n, 1.0, 0.0)) && normals.iter().any(|&n| is(n, 0.0, 1.0)),
            "{normals:?}"
        );
    }

    /// The slab's outline between square ends is the rectangle of the edge's length and the
    /// reach to either side. Between ends that lean alike (0.5 along for each unit across)
    /// it is a parallelogram as wide. Where only the end leans, by 0.25, the traces close on
    /// the side across is negative and cross 10 / 0.25 = 40 from the edge's line: a blend
    /// that touches the face 6 from the edge has its slab reach (6 + 40) / 2 = 23 there,
    /// where the end's trace has come back 0.25 x 23 = 5.75, and the full reach on the other
    /// side. Leaning the other way the short side is the other one. A blend that touches the
    /// face as far off as the traces cross, or further, has no slab. An argument that is not
    /// finite is refused, not carried into the outline.
    #[test]
    fn the_slabs_outline_follows_its_ends_traces() {
        let reach = 500.0;
        assert_eq!(
            slab_outline(10.0, 0.0, 0.0, 6.0, reach).unwrap(),
            Some([[0.0, -reach], [10.0, -reach], [10.0, reach], [0.0, reach]])
        );
        assert_eq!(
            slab_outline(10.0, 0.5, 0.5, 6.0, reach).unwrap(),
            Some([
                [-250.0, -reach],
                [-240.0, -reach],
                [260.0, reach],
                [250.0, reach]
            ])
        );
        assert_eq!(
            slab_outline(10.0, 0.0, 0.25, 6.0, reach).unwrap(),
            Some([[0.0, -23.0], [4.25, -23.0], [135.0, reach], [0.0, reach]])
        );
        assert_eq!(
            slab_outline(10.0, 0.0, -0.25, 6.0, reach).unwrap(),
            Some([[0.0, -reach], [135.0, -reach], [4.25, 23.0], [0.0, 23.0]])
        );
        // the start leaning toward the end closes the same side as the end leaning back
        assert_eq!(
            slab_outline(10.0, 0.25, 0.0, 6.0, reach).unwrap(),
            Some([[-125.0, -reach], [10.0, -reach], [10.0, 23.0], [5.75, 23.0]])
        );
        // a reach short of the half-way point is the reach
        assert_eq!(
            slab_outline(10.0, 0.0, 0.25, 6.0, 20.0).unwrap(),
            Some([[0.0, -20.0], [5.0, -20.0], [15.0, 20.0], [0.0, 20.0]])
        );
        assert!(slab_outline(10.0, 0.0, 0.25, 39.0, reach)
            .unwrap()
            .is_some());
        assert_eq!(slab_outline(10.0, 0.0, 0.25, 40.0, reach).unwrap(), None);
        assert_eq!(slab_outline(10.0, 0.0, -0.25, 41.0, reach).unwrap(), None);
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for at in 0..5 {
                let mut args = [10.0, 0.0, 0.25, 6.0, reach];
                args[at] = bad;
                let [length, start, end, need, reach] = args;
                assert!(
                    matches!(
                        slab_outline(length, start, end, need, reach),
                        Err(SolidError::InvalidInput { .. })
                    ),
                    "{args:?}"
                );
            }
        }
    }

    /// Past the edge's line, on the other face's side of it, the region lies between the
    /// slab's two ends out to the room asked for: a rectangle between square ends, on the
    /// side the other face is. Where the end leans by 0.25 its far corner follows the trace
    /// (10 + 0.25 x 8 = 12 at 8 across, 10 - 0.25 x 8 = 8 on the other side), and the region
    /// stops where the slab does (23 from the line on the side its traces close on). A room
    /// that is not finite and positive is refused.
    #[test]
    fn the_region_past_the_edge_lies_between_the_slabs_ends() {
        let reach = 500.0;
        let square = slab_outline(10.0, 0.0, 0.0, 6.0, reach).unwrap().unwrap();
        assert_eq!(
            past_edge_outline(10.0, [0.0, 0.0], &square, 1.0, 8.0).unwrap(),
            [[0.0, 0.0], [10.0, 0.0], [10.0, 8.0], [0.0, 8.0]]
        );
        assert_eq!(
            past_edge_outline(10.0, [0.0, 0.0], &square, -1.0, 8.0).unwrap(),
            [[0.0, -8.0], [10.0, -8.0], [10.0, 0.0], [0.0, 0.0]]
        );
        let leaning = slab_outline(10.0, 0.0, 0.25, 6.0, reach).unwrap().unwrap();
        assert_eq!(
            past_edge_outline(10.0, [0.0, 0.25], &leaning, 1.0, 8.0).unwrap(),
            [[0.0, 0.0], [10.0, 0.0], [12.0, 8.0], [0.0, 8.0]]
        );
        assert_eq!(
            past_edge_outline(10.0, [0.0, 0.25], &leaning, -1.0, 8.0).unwrap(),
            [[0.0, -8.0], [8.0, -8.0], [10.0, 0.0], [0.0, 0.0]]
        );
        assert_eq!(
            past_edge_outline(10.0, [0.0, 0.25], &leaning, -1.0, 30.0).unwrap(),
            [[0.0, -23.0], [4.25, -23.0], [10.0, 0.0], [0.0, 0.0]]
        );
        for room in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(
                matches!(
                    past_edge_outline(10.0, [0.0, 0.25], &leaning, 1.0, room),
                    Err(SolidError::InvalidInput { .. })
                ),
                "{room}"
            );
        }
        assert!(matches!(
            past_edge_outline(f64::NAN, [0.0, 0.25], &leaning, 1.0, 8.0),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    /// The rim of the same L's top closes on itself in one plane, as a boss's foot does, but its
    /// edges are convex: a round there takes material off, so no face is carried on.
    #[test]
    fn a_rim_of_convex_edges_is_no_foot() {
        let mut k = Kernel::default();
        let l = [
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 20.0),
            (20.0, 20.0),
            (20.0, 40.0),
            (0.0, 40.0),
        ];
        let mut b = prism(&mut k, &l, 10.0);
        let rim: Vec<EdgeId> = (0..l.len())
            .map(|i| {
                let (p, q) = (l[i], l[(i + 1) % l.len()]);
                let middle = Point3::new(0.5 * (p.0 + q.0), 0.5 * (p.1 + q.1), 10.0);
                edge_at(&k, &b, middle)
            })
            .collect();
        assert_eq!(carried_loop(&k, &mut b, &rim, 2.0).unwrap(), None);
    }

    /// A convex edge of the same L has nothing to carry on, and neither has a concave edge
    /// of an L with tapered sides (the edge leans, so its flat top and bottom are not square
    /// to it). A radius that is not finite and positive is refused.
    #[test]
    fn convex_edges_and_unsquare_ends_carry_nothing() {
        let mut k = Kernel::default();
        let l = [
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 20.0),
            (20.0, 20.0),
            (20.0, 40.0),
            (0.0, 40.0),
        ];
        let mut b = prism(&mut k, &l, 10.0);
        let convex = edge_at(&k, &b, Point3::new(40.0, 0.0, 5.0));
        assert!(carried_faces(&k, &mut b, convex, 6.0).unwrap().is_empty());
        let rim = edge_at(&k, &b, Point3::new(30.0, 20.0, 10.0));
        assert!(carried_faces(&k, &mut b, rim, 6.0).unwrap().is_empty());
        let inner = edge_at(&k, &b, Point3::new(20.0, 20.0, 5.0));
        assert!(carried_faces(&k, &mut b, inner, 0.0).is_err());
        assert!(carried_faces(&k, &mut b, inner, f64::NAN).is_err());
        // tapered sides: the inner edge leans, so the top and bottom are not square to it
        let curves: Vec<Curve> = (0..l.len())
            .map(|i| {
                let (a, z) = (l[i], l[(i + 1) % l.len()]);
                Curve::from(
                    create_line_segment(Vec3::new(a.0, a.1, 0.0), Vec3::new(z.0, z.1, 0.0))
                        .unwrap(),
                )
            })
            .collect();
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let mut tapered = create_taper_extrude(&mut k, &refs, 10.0, 0.1, 3, false).unwrap();
        let edges = tapered.edge_list().to_vec();
        let mut leaning = Vec::new();
        for e in edges {
            if is_concave_edge(&k, &mut tapered, e).unwrap_or(false) {
                leaning.push(e);
            }
        }
        assert!(!leaning.is_empty());
        for e in leaning {
            assert!(carried_faces(&k, &mut tapered, e, 6.0).unwrap().is_empty());
        }
    }
}

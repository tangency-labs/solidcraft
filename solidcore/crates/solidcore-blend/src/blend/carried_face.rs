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
//!
//! [`short_wall`] finds, before any round is built, a face of the edge lower than the round's
//! contact line (a wall the round would roll off onto its far edge), whether the wall can be
//! carried on, and a box about the edge that holds all the round reaches; on a part of the body
//! cut to that box, [`wall_carried_face`] gives the wall's slab and its top. The wall's top, at
//! any angle to the wall, grows in its own plane to meet the round, or, where that plane misses
//! the round (a chamfered top), in the plane square to the wall, a ledge. Where each end of
//! the edge is square to it, [`wall_fill`] gives what the round adds below the wall's top as
//! the prism of its section, with no round built. [`edge_along`] tells a round rolled onto the
//! wall's top edge from one carried on past it.

use crate::blend::chamfer_side::outward;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side as KnotSide;
use crate::query::api_queries::edge_bounding_box;
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2::{loops, outer_faceuse};
use crate::topology::face::p4 as face_p4;
use crate::topology::{edge, vertex, EdgeId, FaceId, VertexId};
use crate::{Brep, Kernel, Point3, Result, SolidError, Vec3};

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
pub fn band(length: f64, [start, end]: [f64; 2], from: f64, to: f64) -> [[f64; 2]; 4] {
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
    v: VertexId,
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
    let Some(StraightConcave {
        start,
        end,
        origin,
        along,
        length,
        sides,
        size,
        tol,
    }) = straight_concave(k, b, e)?
    else {
        return Ok(Vec::new());
    };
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
        // the radius times the tangent of half that angle from the edge
        let cos = normal.dot(other).clamp(-1.0, 1.0);
        let half_tan = ((1.0 - cos) / (1.0 + cos).max(f64::MIN_POSITIVE)).sqrt();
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
            other_side,
            other: flat.then(|| [other.dot(across), other.dot(normal)]),
            other_turns,
        });
    }
    Ok(out)
}

/// What [`carried_faces`] and [`short_wall`] read off a straight concave edge between two
/// faces.
struct StraightConcave {
    start: VertexId,
    end: VertexId,
    /// The start vertex's point.
    origin: Point3,
    /// The unit direction from the start to the end.
    along: Vec3,
    length: f64,
    /// Each face of the edge with its outward unit normal at the edge's middle: the face of
    /// the edge's blend edge use first.
    sides: [(FaceId, Vec3); 2],
    /// The body's diagonal.
    size: f64,
    /// The body's length tolerance: a billionth of its size, at least 1e-9.
    tol: f64,
}

/// The edge `e` as [`StraightConcave`] reads it: `None` for an edge that is not a straight
/// line between two vertices, not between two faces, or not concave.
fn straight_concave(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<Option<StraightConcave>> {
    let (Some(start), Some(end)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
        return Ok(None);
    };
    if start == end {
        return Ok(None);
    }
    let (origin, tip) = (vertex::point(b, start)?, vertex::point(b, end)?);
    let span = tip - origin;
    let length = span.length();
    if !(length > 0.0 && length.is_finite()) {
        return Ok(None);
    }
    let along = span * (1.0 / length);
    let Some(u0) = edge::blend_edgeuse(k, b, e)? else {
        return Ok(None);
    };
    let Some(u1) = eu1::radial(b, u0)? else {
        return Ok(None);
    };
    if !is_concave_edge(k, b, e)? {
        return Ok(None);
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let tol = (size * 1e-9).max(1e-9);
    if !straight(k, b, e, tol)? {
        return Ok(None);
    }
    let t = b.edge(e)?.interval.evaluate(0.5);
    let sides = [outward(k, b, u0, t)?, outward(k, b, u1, t)?];
    Ok(Some(StraightConcave {
        start,
        end,
        origin,
        along,
        length,
        sides,
        size,
        tol,
    }))
}

/// Whether `e` is a straight line within `tol`, whatever curve it is kept as (a prism's upright
/// edge is a B-spline).
fn straight(k: &Kernel, b: &Brep, e: EdgeId, tol: f64) -> Result<bool> {
    Ok(match edge::curve(b, e)? {
        Some(c) => c.is_linear(k, tol, false)?.linear,
        None => false,
    })
}

/// A flat face of a straight concave edge lower than the contact line of a round of the edge
/// on it ([`short_wall`]): the round rolls onto the face's far edge, or is carried on past it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShortWall {
    /// The wall.
    pub wall: FaceId,
    /// The wall's outward unit normal.
    pub normal: Vec3,
    /// The ends of the wall's far edge.
    pub far: [Point3; 2],
    /// How far from the edge the round's contact lines lie: the radius times the tangent of
    /// half the angle between the faces' normals.
    pub contact: f64,
    /// Where the round can be carried on past the wall, the unit direction its top grows in to
    /// meet the round: square to the edge, out past the wall, in the plane of the face past the
    /// far edge, or `normal` where that plane misses the round.
    pub carry: Option<Vec3>,
    /// The body's length tolerance.
    pub tol: f64,
    /// The box that holds all the round reaches.
    pub near: NearBox,
}

/// A box about a short wall's edge that holds the round of the edge and all it touches
/// ([`ShortWall::near`]): the prism of `outline` in the frame (`origin`, `x`, `y`) from
/// `depth[0]` to `depth[1]` along `x` × `y`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NearBox {
    /// The edge's start.
    pub origin: Point3,
    /// The edge's unit direction.
    pub x: Vec3,
    /// The unit direction into the wall, square to the edge.
    pub y: Vec3,
    /// The edge from `reach` √3 before its start to `reach` √3 past its end (past ends leaning
    /// up to [`LEAN`]), `reach` to either side of it.
    pub outline: [[f64; 2]; 4],
    /// `reach` to either side of the frame's plane.
    pub depth: [f64; 2],
    /// A quarter more than the contact lines' distance, and a millionth of the body's size.
    pub reach: f64,
    /// Twice `reach`: how far a fill carried on within the box reaches
    /// (`solidcore_ops::carried_wall_fill`).
    pub fill_reach: f64,
}

/// The wall that a round of radius `radius` of the edge `e` would roll off onto its far edge,
/// decided from the exact faces before any round is built: the edge is straight and concave
/// between two flat faces ([`straight_concave`]), and one face, the wall, has one loop of four
/// edges: `e`, a straight far edge parallel to it sharing no vertex with it, nearer the edge's
/// line than the round's contact line and further than the tolerance, and one at each end
/// ([`far_edge`]). A face whose far edge is concave (a slot's floor) is no wall. It can be
/// carried on where the face past the far edge is flat ([`top_direction`]), its plane or else the
/// plane through the far edge square to the wall meets the round between the contact lines
/// ([`top_meets_round`]) and every edge of the other face that does not touch `e` lies at least
/// the contact line's distance from `e`'s line into that face, or behind the line
/// ([`clear_up_to`]). `None` where there is no such wall.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a radius that is not finite and positive; the
/// evaluators' and the topology queries' errors.
pub fn short_wall(k: &Kernel, b: &mut Brep, e: EdgeId, radius: f64) -> Result<Option<ShortWall>> {
    if !(radius.is_finite() && radius > 0.0) {
        return Err(SolidError::invalid_input(
            "blend::carried_face::short_wall",
            "the radius is finite and positive",
        ));
    }
    let Some(edge_of) = straight_concave(k, b, e)? else {
        return Ok(None);
    };
    let StraightConcave {
        start,
        end,
        origin,
        along,
        length,
        sides,
        size,
        tol,
    } = edge_of;
    let [first, second] = sides;
    if first.0 == second.0 {
        return Ok(None);
    }
    for ((wall, normal), (floor, floor_normal)) in [(first, second), (second, first)] {
        if plane_normal(k, b, wall, tol)?.is_none() || plane_normal(k, b, floor, tol)?.is_none() {
            continue;
        }
        // into each face from the edge, square to it: towards the other face's outside
        let (Some(into), Some(floor_into)) = (
            into_face(normal, along, floor_normal),
            into_face(floor_normal, along, normal),
        ) else {
            continue;
        };
        let Some(section) = round_section(into, floor_into, radius) else {
            continue;
        };
        let [contact, _] = section.center;
        let Some(far) = far_edge(k, b, wall, e, [start, end], along, tol)? else {
            continue;
        };
        if is_concave_edge(k, b, far)? {
            continue;
        }
        let (Some(p), Some(q)) = (edge::start_vertex(b, far)?, edge::end_vertex(b, far)?) else {
            continue;
        };
        let far_ends = [vertex::point(b, p)?, vertex::point(b, q)?];
        let height = (far_ends[0] - origin).dot(into);
        if !(height > tol && height < contact - tol) {
            continue;
        }
        let meets = |out: &Vec3| {
            top_meets_round(&section, height, section.in_frame(into, *out), tol).is_some()
        };
        let grows = top_direction(k, b, wall, far, (along, normal), tol)?
            .and_then(|own| [own, normal].into_iter().find(meets));
        let carry = match grows {
            Some(out)
                if clear_up_to(
                    k,
                    b,
                    floor,
                    e,
                    [start, end],
                    (origin, floor_into),
                    contact - tol,
                    tol,
                )? =>
            {
                Some(out)
            }
            _ => None,
        };
        let reach = 1.25 * contact + size * 1e-6;
        let past = reach * 3f64.sqrt();
        let near = NearBox {
            origin,
            x: along,
            y: into,
            outline: [
                [-past, -reach],
                [length + past, -reach],
                [length + past, reach],
                [-past, reach],
            ],
            depth: [-reach, reach],
            reach,
            fill_reach: 2.0 * reach,
        };
        return Ok(Some(ShortWall {
            wall,
            normal,
            far: far_ends,
            contact,
            carry,
            tol,
            near,
        }));
    }
    Ok(None)
}

/// The unit direction in the plane of normal `normal` square to `along`, towards the side
/// `other` (the other face's outward normal) points to. `None` where the two faces' planes
/// are one.
fn into_face(normal: Vec3, along: Vec3, other: Vec3) -> Option<Vec3> {
    let side = normal.cross(along);
    let lean = side.dot(other);
    if lean.abs() <= SQUARE {
        return None;
    }
    Some(if lean > 0.0 { side } else { side * -1.0 })
}

/// The far edge of `wall`, a face of one loop of four edges: `e` (between the vertices
/// `ends`), a straight edge parallel to it sharing no vertex with it, and two more. `None`
/// otherwise.
fn far_edge(
    k: &Kernel,
    b: &Brep,
    wall: FaceId,
    e: EdgeId,
    ends: [VertexId; 2],
    along: Vec3,
    tol: f64,
) -> Result<Option<EdgeId>> {
    if loops(b, wall, false, None)?.len() != 1 {
        return Ok(None);
    }
    let edges = face_p4::edges(b, wall, None, false, None)?;
    if edges.len() != 4 || !edges.contains(&e) {
        return Ok(None);
    }
    let mut far = None;
    for &x in edges.iter().filter(|&&x| x != e) {
        if parallel(k, b, x, along, tol)? {
            if far.is_some() {
                return Ok(None);
            }
            far = Some(x);
        }
    }
    let Some(far) = far else {
        return Ok(None);
    };
    let vertices = [edge::start_vertex(b, far)?, edge::end_vertex(b, far)?];
    if vertices.iter().any(|v| v.is_none_or(|v| ends.contains(&v))) {
        return Ok(None);
    }
    Ok(Some(far))
}

/// Whether `x` is a straight edge between two distinct vertices running along `along`, either
/// way, within [`SQUARE`].
fn parallel(k: &Kernel, b: &Brep, x: EdgeId, along: Vec3, tol: f64) -> Result<bool> {
    let (Some(p), Some(q)) = (edge::start_vertex(b, x)?, edge::end_vertex(b, x)?) else {
        return Ok(false);
    };
    let span = vertex::point(b, q)? - vertex::point(b, p)?;
    let length = span.length();
    if !(length > tol && length.is_finite() && straight(k, b, x, tol)?) {
        return Ok(false);
    }
    Ok((span.dot(along) / length).abs() > 1.0 - SQUARE)
}

/// The unit direction in which a wall's top, the face past the far edge `far` of `wall`, grows
/// to meet a round carried on past the wall: in that face's plane, square to the edge's direction
/// `along`, to the side of the wall its outward normal `normal` points to. `None` where `far` has
/// not one such face, or that face is not flat or lies in the wall's plane ([`SQUARE`]).
fn top_direction(
    k: &Kernel,
    b: &Brep,
    wall: FaceId,
    far: EdgeId,
    (along, normal): (Vec3, Vec3),
    tol: f64,
) -> Result<Option<Vec3>> {
    let mut past = edge::faces(b, far, None)?
        .into_iter()
        .filter(|&f| f != wall);
    let (Some(top), None) = (past.next(), past.next()) else {
        return Ok(None);
    };
    let Some(m) = plane_normal(k, b, top, tol)? else {
        return Ok(None);
    };
    let line = along.cross(m);
    let out_of_wall = line.dot(normal);
    if out_of_wall.abs() <= SQUARE {
        return Ok(None);
    }
    Ok(Some(line * (out_of_wall.signum() / line.length())))
}

/// A round's section square to its edge, beside a wall: in the frame of the direction up the wall
/// from the edge and `y`, from the edge.
struct RoundSection {
    /// The unit direction square to the wall and to the edge, on the other face's side.
    y: Vec3,
    /// The round's centre: its contact point with the wall's plane, then its radius.
    center: [f64; 2],
    /// Its contact point on the other face.
    on_floor: [f64; 2],
}

impl RoundSection {
    /// `v` in the section's frame, `up` the wall.
    fn in_frame(&self, up: Vec3, v: Vec3) -> [f64; 2] {
        [v.dot(up), v.dot(self.y)]
    }
}

/// The section of a round of radius `radius` between a wall running `up` from the edge and
/// another face running `out` from it (unit directions square to the edge). `None` where the two
/// are one plane.
fn round_section(up: Vec3, out: Vec3, radius: f64) -> Option<RoundSection> {
    let cos_turn = out.dot(up).clamp(-1.0, 1.0);
    let off_wall = out - up * cos_turn;
    let sin_turn = off_wall.length();
    if !(sin_turn > SQUARE && sin_turn.is_finite()) {
        return None;
    }
    let contact = radius * (1.0 + cos_turn) / sin_turn;
    Some(RoundSection {
        y: off_wall * (1.0 / sin_turn),
        center: [contact, radius],
        on_floor: [contact * cos_turn, contact * sin_turn],
    })
}

/// Where a wall's top, grown from `top` up the wall along the unit direction `grows` (in the
/// section's frame, its `y` positive), meets the round: between the two contact points, once, as
/// the one on the wall's plane lies above the top's plane and the one on the other face below it.
/// `None` where either does not, by more than `tol`.
fn top_meets_round(
    section: &RoundSection,
    top: f64,
    grows: [f64; 2],
    tol: f64,
) -> Option<[f64; 2]> {
    let [x, y] = grows;
    let [contact, radius] = section.center;
    let [floor_x, floor_y] = section.on_floor;
    let past_top = contact - top;
    let floor_above = (floor_x - top) * y - floor_y * x;
    if !(past_top > tol && floor_above < -tol) {
        return None;
    }
    // the line's distances to the round solve s² - 2 towards s + past_top² = 0
    let towards = past_top * x + radius * y;
    let half_chord = (towards * towards - past_top * past_top).sqrt();
    let first = past_top * past_top / (towards + half_chord);
    (first > 0.0 && first.is_finite()).then_some([top + first * x, first * y])
}

/// Whether every edge of `face` but `e` and those at its vertices `ends` lies at least `reach`
/// from `e`'s line through `line.0` along `line.1` (the direction into the face square to
/// `e`), or behind that line (within `tol`): nothing of the face's outline, an opening or
/// another wall, stands where a round touching the face up to `reach` from the edge would
/// meet it. A straight edge is bounded by its ends, any other by its box, which holds it.
fn clear_up_to(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    e: EdgeId,
    ends: [VertexId; 2],
    (origin, into): (Point3, Vec3),
    reach: f64,
    tol: f64,
) -> Result<bool> {
    let off = |p: Point3| (p - origin).dot(into);
    for x in face_p4::edges(b, face, None, false, None)? {
        if x == e {
            continue;
        }
        let vertices = [edge::start_vertex(b, x)?, edge::end_vertex(b, x)?];
        if vertices.iter().flatten().any(|v| ends.contains(v)) {
            continue;
        }
        let (lo, hi) = match vertices {
            [Some(p), Some(q)] if p != q && straight(k, b, x, tol)? => {
                let (a, c) = (off(vertex::point(b, p)?), off(vertex::point(b, q)?));
                (a.min(c), a.max(c))
            }
            _ => {
                let bounds = edge_bounding_box(k, b, x, false)?;
                let corner = |pick: [bool; 3]| {
                    let [px, py, pz] = pick;
                    Point3::new(
                        if px { bounds.max.x } else { bounds.min.x },
                        if py { bounds.max.y } else { bounds.min.y },
                        if pz { bounds.max.z } else { bounds.min.z },
                    )
                };
                let low = corner([into.x < 0.0, into.y < 0.0, into.z < 0.0]);
                let high = corner([into.x >= 0.0, into.y >= 0.0, into.z >= 0.0]);
                (off(low), off(high))
            }
        };
        if !(lo.is_finite() && hi.is_finite() && (lo >= reach || hi <= tol)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The top of a short wall as it is carried on ([`wall_carried_face`], [`ShortWall::carry`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WallTop {
    /// How far along [`CarriedFace::across`] the wall's far edge lies, on the side away from
    /// [`CarriedFace::other_side`].
    pub across: f64,
    /// The unit direction in the top's plane square to the edge, with `x` × `y` along the edge.
    pub x: Vec3,
    /// The top's unit normal on the side away from the edge.
    pub y: Vec3,
}

/// The carried face of the straight concave edge `e` ([`carried_faces`]) whose outward normal
/// is `normal` (within [`SQUARE`]): a short wall's ([`short_wall`]) on a part of the body that
/// holds it whole, its far edge's ends `far` each on the trace of a face that ends the slab
/// (within `tol`); with the wall's top, which grows in the direction `carry`. `None` where there
/// is none.
///
/// # Errors
/// As [`carried_faces`].
pub fn wall_carried_face(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    radius: f64,
    (normal, far, carry, tol): (Vec3, [Point3; 2], Vec3, f64),
) -> Result<Option<(CarriedFace, WallTop)>> {
    let found = carried_faces(k, b, e, radius)?;
    let Some(c) = found
        .into_iter()
        .find(|c| c.along.cross(c.across).dot(normal) > 1.0 - SQUARE)
    else {
        return Ok(None);
    };
    let on_an_end = |p: Point3| {
        let (s, t) = ((p - c.origin).dot(c.along), (p - c.origin).dot(c.across));
        (s - c.ends[0] * t).abs() <= tol || (s - c.length - c.ends[1] * t).abs() <= tol
    };
    if !far.iter().all(|p| on_an_end(*p)) {
        return Ok(None);
    }
    let up = far[0] - c.origin;
    let y = c.along.cross(carry);
    let y = if y.dot(up) < 0.0 { y * -1.0 } else { y };
    let top = WallTop {
        across: up.dot(c.across),
        x: y.cross(c.along),
        y,
    };
    Ok(Some((c, top)))
}

/// What a round carried on past a short wall adds below the wall's top, where each end of the
/// edge is square to it ([`wall_fill`]): the prism of a section square to the edge, in the
/// frame (`origin`, `x`, `y`), from `extent[0]` to `extent[1]` along `x` × `y`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WallFill {
    /// The edge's start.
    pub origin: Point3,
    /// The unit direction up the wall from the edge, square to it.
    pub x: Vec3,
    /// The unit direction square to `x` and to the edge, on the other face's side.
    pub y: Vec3,
    /// The section's corners, counter-clockwise in (`x`, `y`): the edge, the wall's top, where
    /// the round meets the top's plane, the round's contact line on the other face. The round
    /// runs from the third to the fourth.
    pub corners: [[f64; 2]; 4],
    /// The round's centre in (`x`, `y`).
    pub center: [f64; 2],
    /// The round's radius.
    pub radius: f64,
    /// The angle from `x` about `center` at which the round leaves the top's plane.
    pub start: f64,
    /// The angle the round turns through to its contact line (negative: clockwise).
    pub sweep: f64,
    /// From the edge's start to its end along `x` × `y`.
    pub extent: [f64; 2],
}

/// What a round of radius `radius` of the edge `e` adds below the top of the short wall
/// `wall` ([`short_wall`]: its far edge's ends `far`, the direction its top grows in `carry`,
/// within `tol`), carried on past it: the material between the two faces, outside the round and
/// below the top's plane, between the planes square to the edge through its ends ([`WallFill`]).
/// At each end a face square to the edge ends the round, and the edges of the wall and of the
/// other face there lie in its plane, so the round runs to it and stops there. `None` where that
/// does not hold, or where the top's plane does not meet the round between its contact lines
/// ([`top_meets_round`]).
///
/// # Errors
/// [`SolidError::InvalidInput`] for a radius that is not finite and positive; the
/// evaluators' and the topology queries' errors.
pub fn wall_fill(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    radius: f64,
    (wall, far, carry, tol): (FaceId, [Point3; 2], Vec3, f64),
) -> Result<Option<WallFill>> {
    if !(radius.is_finite() && radius > 0.0) {
        return Err(SolidError::invalid_input(
            "blend::carried_face::wall_fill",
            "the radius is finite and positive",
        ));
    }
    let Some(StraightConcave {
        start,
        end,
        origin,
        along,
        length,
        sides,
        ..
    }) = straight_concave(k, b, e)?
    else {
        return Ok(None);
    };
    let [first, second] = sides;
    let ((_, normal), (floor, floor_normal)) = if first.0 == wall {
        (first, second)
    } else if second.0 == wall {
        (second, first)
    } else {
        return Ok(None);
    };
    let (Some(up), Some(out)) = (
        into_face(normal, along, floor_normal),
        into_face(floor_normal, along, normal),
    ) else {
        return Ok(None);
    };
    let across = normal.cross(along);
    for (v, at) in [(start, 0.0), (end, length)] {
        if end_trace(k, b, v, [wall, floor], [along, across, normal], tol)? != Some(0.0) {
            return Ok(None);
        }
        let in_end = |p: Point3| ((p - origin).dot(along) - at).abs() <= tol;
        for face in [wall, floor] {
            for x in face_p4::edges(b, face, None, false, None)? {
                let ends = [edge::start_vertex(b, x)?, edge::end_vertex(b, x)?];
                if x == e || !ends.contains(&Some(v)) {
                    continue;
                }
                let [Some(p), Some(q)] = ends else {
                    return Ok(None);
                };
                if !(straight(k, b, x, tol)?
                    && in_end(vertex::point(b, p)?)
                    && in_end(vertex::point(b, q)?))
                {
                    return Ok(None);
                }
            }
        }
    }
    let Some(section) = round_section(up, out, radius) else {
        return Ok(None);
    };
    let top = (far[0] - origin).dot(up);
    let grows = section.in_frame(up, carry);
    let Some(meets_top) = top_meets_round(&section, top, grows, tol).filter(|_| top > tol) else {
        return Ok(None);
    };
    let RoundSection {
        y,
        center,
        on_floor,
    } = section;
    let angle = |p: [f64; 2]| crate::math::det::atan2(p[1] - center[1], p[0] - center[0]);
    let start_angle = angle(meets_top);
    let mut sweep = angle(on_floor) - start_angle;
    if sweep > 0.0 {
        sweep -= 2.0 * std::f64::consts::PI;
    }
    if !(sweep < 0.0 && sweep > -std::f64::consts::PI) {
        return Ok(None);
    }
    let extent = if up.cross(y).dot(along) > 0.0 {
        [0.0, length]
    } else {
        [-length, 0.0]
    };
    Ok(Some(WallFill {
        origin,
        x: up,
        y,
        corners: [[0.0, 0.0], [top, 0.0], meets_top, on_floor],
        center,
        radius,
        start: start_angle,
        sweep,
        extent,
    }))
}

/// Whether a straight edge of `b` lies along the segment `[p, q]` (within the body's length
/// tolerance): a round rolled onto a short wall's top edge keeps one there, where carrying the
/// wall on grows the top past it.
///
/// # Errors
/// The evaluators' and the topology queries' errors.
pub fn edge_along(k: &Kernel, b: &mut Brep, [p, q]: [Point3; 2]) -> Result<bool> {
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    let tol = (size * 1e-9).max(1e-9);
    let span = q - p;
    let length = span.length();
    if !(length > tol && length.is_finite()) {
        return Ok(false);
    }
    let along = span * (1.0 / length);
    let on = |a: Point3| {
        let s = (a - p).dot(along);
        s >= -tol && s <= length + tol && ((a - p) - along * s).length() <= tol
    };
    for &x in b.edge_list() {
        let (Some(v), Some(w)) = (edge::start_vertex(b, x)?, edge::end_vertex(b, x)?) else {
            continue;
        };
        let (a, c) = (vertex::point(b, v)?, vertex::point(b, w)?);
        if (c - a).length() > tol && on(a) && on(c) && straight(k, b, x, tol)? {
            return Ok(true);
        }
    }
    Ok(false)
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
    let mut at_vertex: std::collections::BTreeMap<VertexId, usize> =
        std::collections::BTreeMap::new();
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

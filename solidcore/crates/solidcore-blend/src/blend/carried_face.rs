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
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2::outer_faceuse;
use crate::topology::face::p4 as face_p4;
use crate::topology::{edge, vertex, EdgeId, FaceId};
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
    /// Where the carried face itself ends in a straight edge along this one, on which it runs on
    /// smoothly into a face that turns back behind its plane: how far from the edge's line, and from
    /// where to where along the picked edge, from `origin`, as far as the slab lies beside it. A blend
    /// that touches further off rolls on over that face, not over the slab.
    pub turn: Option<[f64; 3]>,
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

/// The space over the slab past the carried face's own end, `turn` from the edge's line (the
/// first of [`CarriedFace::turn`]), as [`behind_other`] gives the one behind the other face, and as
/// far as `room` to either side of the face's plane. `other_side`: [`CarriedFace::other_side`]. A
/// blend adds material here only where it touches the slab past the face's end.
#[must_use]
pub fn past_turn(
    along: Vec3,
    across: Vec3,
    length: f64,
    other_side: f64,
    turn: f64,
    room: f64,
) -> BehindOther {
    let (near, far) = (turn + BEHIND * room, turn + room);
    let (low, high) = if other_side > 0.0 {
        (-far, -near)
    } else {
        (near, far)
    };
    BehindOther {
        x: across,
        y: along.cross(across),
        outline: vec![[low, -room], [high, -room], [high, room], [low, room]],
        along: [-room, length + room],
    }
}

/// The part of [`past_turn`] where a blend cut off at the carried face's end leaves a ledge there:
/// along the smooth end itself (`turn`, [`CarriedFace::turn`]), not where the face ends in a sharp
/// edge beside it, and as far off the face's plane as past its end. What a blend adds nearer to the
/// plane is thinner than that, and no ledge.
#[must_use]
pub fn ledge_at_turn(
    along: Vec3,
    across: Vec3,
    other_side: f64,
    [turn, from, to]: [f64; 3],
    room: f64,
) -> BehindOther {
    let mut space = past_turn(along, across, 0.0, other_side, turn, room);
    for p in &mut space.outline {
        p[1] = p[1].max(BEHIND * room);
    }
    space.along = [from, to];
    space
}

/// The space in front of both faces of a carried-on edge, a hair off each, as far as `room` from the
/// edge's line: where a blend adds its material, and takes none away. `other_side`:
/// [`CarriedFace::other_side`]; `other`: [`CarriedFace::other`], or `None` for a face that is no
/// plane, which is then taken as square to the carried one.
#[must_use]
pub fn before_both(
    along: Vec3,
    across: Vec3,
    length: f64,
    other_side: f64,
    other: Option<[f64; 2]>,
    room: f64,
) -> BehindOther {
    let off = if other_side > 0.0 { -1.0 } else { 1.0 };
    let [u, w] = other.unwrap_or([off, 0.0]);
    // away from the edge along the carried face, and along the other one to the outward side
    let (a, b) = ([off, 0.0], if u < 0.0 { [w, -u] } else { [-w, u] });
    // the sine of the angle between the two, so that the corner lies a hair off both
    let near = BEHIND * room / u.abs().max(BEHIND);
    let at = |i: f64, j: f64| [i * a[0] + j * b[0], i * a[1] + j * b[1]];
    let far = near + room;
    let mut outline = vec![at(near, near), at(far, near), at(far, far), at(near, far)];
    if off < 0.0 {
        outline.reverse();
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

/// How far apart, as a part of the body's size, two points may lie to be equally far from the
/// edge for [`ends_in_turn`]: a round's contact line is fitted, not exact.
const TURN: f64 = 1e-6;

/// Points along the edge `e`, its ends included, from `origin`.
fn points_along(k: &Kernel, b: &Brep, e: EdgeId, origin: Point3) -> Result<Vec<Vec3>> {
    const STEPS: u32 = 8;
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
}

/// The faces the flat face `face` of the edge `e` runs on smoothly into, `normal` being its
/// outward unit normal: for each, points along the edge it shares with `face`, from `origin`, and
/// how far behind `face`'s plane it reaches. Such a face is found by its normal at the middle of
/// that edge, and measured at points along its edges. One whose shared edge cannot be evaluated
/// is left out.
fn smooth_neighbours(
    k: &Kernel,
    b: &mut Brep,
    (face, e): (FaceId, EdgeId),
    origin: Point3,
    normal: Vec3,
) -> Result<Vec<(Vec<Vec3>, f64)>> {
    let mut found = Vec::new();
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
            let starts = points_along(k, b, shared, origin).unwrap_or_default();
            if starts.is_empty() {
                continue;
            }
            let mut back = 0.0_f64;
            for rim in face_p4::edges(b, next, None, false, None)? {
                for p in points_along(k, b, rim, origin).unwrap_or_default() {
                    back = back.max(-p.dot(normal));
                }
            }
            found.push((starts, back));
        }
    }
    Ok(found)
}

/// Where a flat face runs on smoothly into faces that turn back behind its plane
/// ([`CarriedFace::other_turns`]), of its `neighbours` ([`smooth_neighbours`]): `off` is the unit
/// direction in it away from the edge. One that starts at the edge's line itself (a round of the
/// wall's upright edge) is left out.
fn turns_back(neighbours: &[(Vec<Vec3>, f64)], off: Vec3, tol: f64) -> Option<[f64; 2]> {
    let mut turns: Option<[f64; 2]> = None;
    for (starts, back) in neighbours {
        let from = starts.iter().map(|p| p.dot(off)).fold(f64::MAX, f64::min);
        if from <= tol || *back <= tol {
            continue;
        }
        turns = Some(turns.map_or([from, *back], |[f, d]| [f.min(from), d.max(*back)]));
    }
    turns
}

/// Where the flat face `face` ends in a straight edge along the picked one, on which it runs on
/// smoothly into a face that turns back ([`CarriedFace::turn`]), of its `neighbours`
/// ([`smooth_neighbours`]): `along` is the picked edge's direction from `origin`, `off` the unit
/// direction in the face away from its line. No part of the face lies further off than that edge,
/// within `tol`, so the mouth of a hole in the face is never taken for its end. `beside`: from where
/// to where along the edge the slab reaches, that far off (given to it): a smooth end wholly outside
/// it, such as that of a tower on the wall further along, is none of this blend's.
fn ends_in_turn(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    neighbours: &[(Vec<Vec3>, f64)],
    origin: Point3,
    ([along, off], beside): ([Vec3; 2], impl Fn(f64) -> [f64; 2]),
    tol: f64,
) -> Result<Option<[f64; 3]>> {
    if neighbours.is_empty() {
        return Ok(None);
    }
    let mut far = 0.0_f64;
    for rim in face_p4::edges(b, face, None, false, None)? {
        for p in points_along(k, b, rim, origin).unwrap_or_default() {
            far = far.max(p.dot(off));
        }
    }
    if far <= tol {
        return Ok(None);
    }
    let at_end = neighbours.iter().filter(|(starts, back)| {
        *back > tol && starts.iter().all(|p| (far - p.dot(off)).abs() <= tol)
    });
    let [low, high] = beside(far);
    let mut turn: Option<[f64; 3]> = None;
    for (starts, _) in at_end {
        let (mut start, mut end) = (high, low);
        for at in starts.iter().map(|p| p.dot(along)) {
            (start, end) = (start.min(at.max(low)), end.max(at.min(high)));
        }
        if end - start > tol {
            turn = Some(turn.map_or([far, start, end], |[_, from, to]| {
                [far, from.min(start), to.max(end)]
            }));
        }
    }
    Ok(turn)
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
            let neighbours = smooth_neighbours(k, b, (other_face, e), origin, other)?;
            turns_back(&neighbours, off, tol)
        } else {
            None
        };
        let neighbours = smooth_neighbours(k, b, (face, e), origin, normal)?;
        // the face lies on the side of the edge the other face's material does not
        let off = across * -other_side;
        let beside = |far: f64| {
            let to = -other_side * far;
            [at_start * to, length + at_end * to]
        };
        let dirs = ([along, off], beside);
        let turn = ends_in_turn(k, b, face, &neighbours, origin, dirs, size * TURN)?;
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
            turn,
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
    /// The bores that open on the face itself, clear of its feet, and run square into it, in that
    /// frame: a blend that covers one is open over its outline.
    pub open: Vec<Region2>,
    /// The outlines of `open`, each [`OPEN_WIDER`] wider where that holds it whole.
    pub open_wider: Vec<Region2>,
}

/// How far below the face, as a share of the round's reach, a bore must run to count as one of the
/// part's holes there and not as a pocket in what stands on the face.
const BORE_BELOW: f64 = 1e-3;

/// How far aside, as a share of that depth, a hole's middle may move over the lower half of it and
/// still run square to the face.
const BORE_ASIDE: f64 = 0.01;

/// The middle of the box round `outline`.
fn middle(outline: &Loop2) -> Point2 {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for seg in &outline.segs {
        for i in 0..FOOT_SAMPLES {
            #[allow(clippy::cast_precision_loss)]
            let p = seg.point_at(i as f64 / FOOT_SAMPLES as f64);
            lo = [lo[0].min(p.x), lo[1].min(p.y)];
            hi = [hi[0].max(p.x), hi[1].max(p.y)];
        }
    }
    Point2::new(0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]))
}

/// How much wider than an open bore its outline is taken, as a share of its size: what the blend
/// lacks over the bore ends on the bore's own wall, and a cut along that very wall can fail or
/// leave a sliver of it. More than a polygon through [`FOOT_SAMPLES`] points of a half circle lies
/// inside it (0.12 %).
const OPEN_WIDER: f64 = 0.02;

/// `outline` as a polygon through [`FOOT_SAMPLES`] points of each piece, [`OPEN_WIDER`] wider about
/// its middle. An outline that this does not hold whole (an H: its bars' inner sides move into the
/// opening) stays as it is.
fn widened(outline: &Loop2) -> Loop2 {
    let at = middle(outline);
    let wide = |p: Point2| {
        let wider = 1.0 + OPEN_WIDER;
        Point2::new(at.x + (p.x - at.x) * wider, at.y + (p.y - at.y) * wider)
    };
    #[allow(clippy::cast_precision_loss)]
    let share = |i: usize| i as f64 / FOOT_SAMPLES as f64;
    let mut segs = Vec::new();
    let mut sides = Vec::new();
    for seg in &outline.segs {
        for i in 0..FOOT_SAMPLES {
            let (from, to) = (seg.point_at(share(i)), seg.point_at(share(i + 1)));
            let between = seg.point_at(0.5 * (share(i) + share(i + 1)));
            let (a, b) = (wide(from), wide(to));
            sides.extend(
                [from, between].map(|p| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)),
            );
            segs.push(Seg2::Line { a, b });
        }
    }
    if sides.iter().all(|&s| s > 0.0) || sides.iter().all(|&s| s < 0.0) {
        Loop2 { segs }
    } else {
        outline.clone()
    }
}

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
/// is a pocket in the pin, covered where the round covers its mouth. Nothing where a hole in the face
/// runs at an angle to it ([`BORE_ASIDE`]): the opening straight over it would leave out some of
/// the round. And the bores that open on the face itself, those at an angle left out.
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
    let mut mouths: Vec<Loop2> = Vec::new();
    for &face in &faces {
        let loops = face_get_boundary_loops(b, face)?;
        let mut uses = loops.edges.into_iter().zip(loops.orientations);
        // the first loop is the face's outer one
        for (i, &count) in loops.edge_counts.iter().enumerate() {
            let rim: Vec<(EdgeId, OrientType)> = uses.by_ref().take(count).collect();
            if i == 0 || rim.is_empty() || rim.iter().any(|&(e, _)| e == picked) {
                continue;
            }
            let mut rises = true;
            // (round another piece of the face, filling a hole in this one, nothing stands or falls)
            let mut piece = true;
            for &(e, _) in &rim {
                let beyond = edge::faces(b, e, None)?;
                piece = piece && beyond.iter().all(|f| faces.contains(f));
                rises = rises && (is_concave_edge(k, b, e)? || foot_rises(k, b, face, c, e, up)?);
            }
            if piece {
                continue;
            }
            if rises {
                feet.push(foot_outline(k, b, c, &rim)?);
                out.rims.extend(rim.into_iter().map(|(e, _)| e));
            } else {
                mouths.push(foot_outline(k, b, c, &rim)?);
            }
        }
    }
    if feet.is_empty() && mouths.is_empty() {
        return Ok(out);
    }
    let tol = b.tolerance().max(MIN_SECTION_TOL);
    let holes_at = |depth: f64| -> Result<Vec<Loop2>> {
        let at = c.origin - up * depth;
        let below = Frame {
            origin: [at.x, at.y, at.z],
            x_axis: [c.along.x, c.along.y, c.along.z],
            y_axis: [c.across.x, c.across.y, c.across.z],
        };
        let regions = plane_section_regions(k, b, &below, tol)?;
        Ok(regions
            .into_iter()
            .flat_map(|region| region.holes)
            .collect())
    };
    let depth = c.reach * BORE_BELOW;
    let (deep, half) = (holes_at(depth)?, holes_at(0.5 * depth)?);
    // most of its corners: one may lie within a sampled outline's own error of the foot
    let in_a_foot = |hole: &Loop2| {
        feet.iter().any(|foot| {
            let held = hole
                .segs
                .iter()
                .filter(|s| foot.holds(s.point_at(0.5)) == Some(true))
                .count();
            2 * held > hole.segs.len()
        })
    };
    // A hole at an angle to the face, in a foot or beside it, moves aside on its way down. The
    // opening straight over it is not the hole's, so nothing here is taken as standing on the face.
    let still = |a: &Loop2, b: &Loop2| {
        let (a, b) = (middle(a), middle(b));
        crate::math::det::hypot(a.x - b.x, a.y - b.y) <= BORE_ASIDE * depth
    };
    let square = |hole: &Loop2| half.iter().any(|o| still(hole, o));
    if !feet.is_empty() && !deep.iter().all(square) {
        return Ok(Raised {
            faces,
            ..Raised::default()
        });
    }
    for hole in deep {
        if in_a_foot(&hole) {
            out.bores.push(Region2 {
                outer: hole.reversed(),
                holes: Vec::new(),
            });
            continue;
        }
        let at = middle(&hole);
        if square(&hole) && mouths.iter().any(|m| m.holds(at) == Some(true)) {
            let outer = hole.reversed();
            out.open_wider.push(Region2 {
                outer: widened(&outer),
                holes: Vec::new(),
            });
            out.open.push(Region2 {
                outer,
                holes: Vec::new(),
            });
        }
    }
    for foot in feet {
        let outer = if foot.signed_area()?.sign() == Some(false) {
            foot.reversed()
        } else {
            foot
        };
        out.feet.push(Region2 {
            outer,
            holes: Vec::new(),
        });
    }
    Ok(out)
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
    let next = points.iter().skip(1).chain(points.first());
    Ok(Loop2 {
        segs: points
            .iter()
            .zip(next)
            .map(|(&a, &b)| Seg2::Line { a, b })
            .collect(),
    })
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
    let mut at_vertex: std::collections::BTreeMap<crate::topology::VertexId, usize> =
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
    #[test]
    fn a_wider_outline_holds_the_whole_of_the_one_it_is_made_of() {
        let corners = [(3.0, 2.0), (7.0, 2.0), (7.0, 4.0), (3.0, 4.0)];
        let mut back = corners;
        back.reverse();
        for corners in [corners, back] {
            let wide = widened(&lines(&corners));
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
        assert_eq!(widened(&h), h);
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

    /// The space in front of both faces, 10 from the edge's line: a parallelogram with its sides along
    /// the two faces and its corner 1e-4 off each, so of area 10 * 10 * the sine of the angle between
    /// them, whichever way the faces lie. Its outline runs counter-clockwise.
    #[test]
    fn the_space_before_both_faces_lies_a_hair_off_each() {
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        for (other_side, other, sine) in [
            (1.0, Some([-0.8, 0.6]), 0.8),
            (1.0, Some([-0.8, -0.6]), 0.8),
            (-1.0, Some([0.8, 0.6]), 0.8),
            (-1.0, Some([1.0, 0.0]), 1.0),
            (1.0, None, 1.0),
        ] {
            let s = before_both(x, y, 7.0, other_side, other, 10.0);
            assert_eq!((s.x, s.y), (y, Vec3::new(0.0, 0.0, 1.0)));
            assert_eq!(s.along, [-10.0, 17.0]);
            let [u, w] = other.unwrap_or([-other_side, 0.0]);
            let hair =
                |off: &dyn Fn(&[f64; 2]) -> f64| s.outline.iter().map(off).fold(f64::MAX, f64::min);
            assert!((hair(&|p| p[1]) - 1e-4).abs() < 1e-12);
            assert!((hair(&|p| p[0] * u + p[1] * w) - 1e-4).abs() < 1e-12);
            let area: f64 = (0..4)
                .map(|i| {
                    let (p, q) = (s.outline[i], s.outline[(i + 1) % 4]);
                    (p[0] * q[1] - q[0] * p[1]) / 2.0
                })
                .sum();
            assert!((area - 100.0 * sine).abs() < 1e-9, "{area}");
        }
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
                assert_eq!(c.turn, None);
            } else {
                // the wall carried on: it is the one that ends in the round
                assert_eq!(c.other_turns, None);
                let turn = c.turn.unwrap();
                let whole = [16.0, 0.0, 10.0];
                assert!(
                    turn.iter().zip(whole).all(|(a, b)| (a - b).abs() < 1e-9),
                    "{turn:?}"
                );
                // past its end the space runs up the wall, x across it: from a hair above y = 36,
                // 10 to either side of the wall's plane and past each end of the edge
                let room = 10.0;
                let s = past_turn(c.along, c.across, c.length, c.other_side, turn[0], room);
                let [from, to] = s.along;
                assert!((from + 10.0).abs() < 1e-9 && (to - 20.0).abs() < 1e-9);
                let area: f64 = (0..4)
                    .map(|i| {
                        let (p, q) = (s.outline[i], s.outline[(i + 1) % 4]);
                        (p[0] * q[1] - q[0] * p[1]) / 2.0
                    })
                    .sum();
                assert!((area - 20.0 * (room - 1e-4)).abs() < 1e-9, "{area}");
                for p in &s.outline {
                    let at = Vec3::new(20.0, 20.0, 0.0) + s.x * p[0] + s.y * p[1];
                    let up = (at.y - 36.0001).abs() < 1e-9 || (at.y - 46.0).abs() < 1e-9;
                    let side = ((at.x - 20.0).abs() - 10.0).abs() < 1e-9;
                    assert!(up && side, "{at:?}");
                }
                // a ledge there stands in front of the wall by more than a hair, along the round
                let s = ledge_at_turn(c.along, c.across, c.other_side, [16.0, 2.0, 7.0], room);
                assert_eq!(s.along, [2.0, 7.0]);
                for p in &s.outline {
                    let at = Vec3::new(20.0, 20.0, 0.0) + s.x * p[0] + s.y * p[1];
                    let up = (at.y - 36.0001).abs() < 1e-9 || (at.y - 46.0).abs() < 1e-9;
                    let front = (at.x - 20.0001).abs() < 1e-9 || (at.x - 30.0).abs() < 1e-9;
                    assert!(up && front, "{at:?}");
                }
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

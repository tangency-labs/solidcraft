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
//! ([`slab_outline`]), or, where the face runs on past a trace that leans in over it, stands
//! square to the edge ([`squared`]). The directions are evaluated at the edge's middle ([`outward`]); the
//! squareness is compared at [`SQUARE`].

use crate::blend::chamfer_side::outward;
use crate::blend::fillet_overflow::ContinuedWall;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::ignored;
use crate::eval::Frame;
use crate::geom::vector2d::{Point2, Vec2};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side as KnotSide;
use crate::prism::profile::{Loop2, Region2, Seg2};
use crate::prism::section::plane_section_regions;
use crate::query::api_queries::{face_get_boundary_loops, face_internal_point};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::surface::cone::Cone;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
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
    /// How high over the face the blend stands at most: a round of the radius asked no higher than it
    /// reaches along the face or than its radius. What makes a blend with the face carried on puts what
    /// that blend shows here.
    pub high: f64,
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
    /// Whether a blend of the edge may add material past the edge's line, over the other face. Not
    /// where that face is a plane square to this one ([`SQUARE`]) or hanging over it: what lies in
    /// front of both planes is then all on this face's side of the line.
    pub fills_past: bool,
    /// Whether the slab lies along the line of the edge's two planes, not along the edge's chord
    /// ([`planes_line`]): the same face once more, for where the first way is refused.
    pub on_planes: bool,
    /// Whether an end of the slab is square to the edge, though the face that ends the round there
    /// leans in over the carried face ([`squared`]): the same face once more, for where the slab
    /// between the leaning ends is refused.
    pub squared: bool,
    /// Where the carried face itself ends in a straight edge along this one, on which it runs on
    /// smoothly into a face that turns back behind its plane: how far from the edge's line, and from
    /// where to where along the picked edge, from `origin`, as far as the slab lies beside it. A blend
    /// that touches further off rolls on over that face, not over the slab.
    pub turn: Option<[f64; 3]>,
}

/// The slab's `ends` ([`CarriedFace::ends`]) with each that leans in over the carried face made
/// square to the edge, or `None` where neither does. The face lies on the side `off` across the
/// edge (`1.0` or `-1.0` along `across`), and an end leans in where its trace runs in between the
/// edge's two ends on that side.
///
/// A cut or a fill between the edge's end and the end of the face leans in so (a chamfer of the
/// foot beside this one, round a corner of the wall, tangency-labs/solidcraft#2269). It can stop
/// nearer than the round reaches, and the face runs on past its trace from there: a slab that
/// follows the trace lies behind the face already and carries it on nowhere. One square to the
/// edge at its end holds the whole contact line, and what the blend adds past the face's own
/// outline is left out as at any other end.
fn squared([start, end]: [f64; 2], off: f64) -> Option<[f64; 2]> {
    let (start_in, end_in) = (start * off > 0.0, end * off < 0.0);
    (start_in || end_in).then_some([
        if start_in { 0.0 } else { start },
        if end_in { 0.0 } else { end },
    ])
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

/// Extent of the box `[fill_min, fill_max]` along the normal (`x × y`) of the plane through
/// `origin`, expanded by `margin` on both sides, so an extrusion in that plane clears the box
/// even when a hole lies far from `origin`.
#[must_use]
pub fn span_along(
    origin: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
    fill_min: [f64; 3],
    fill_max: [f64; 3],
    margin: f64,
) -> [f64; 2] {
    let axis = Vec3::new(x[0], x[1], x[2]).cross(Vec3::new(y[0], y[1], y[2]));
    let xs = [fill_min[0], fill_max[0]];
    let ys = [fill_min[1], fill_max[1]];
    let zs = [fill_min[2], fill_max[2]];
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for &px in &xs {
        for &py in &ys {
            for &pz in &zs {
                let d = Vec3::new(px - origin[0], py - origin[1], pz - origin[2]);
                let t = d.dot(axis);
                lo = lo.min(t);
                hi = hi.max(t);
            }
        }
    }
    [lo - margin, hi + margin]
}

/// Whether `kept_vol` (the volume of the material kept inside the carried face's outline) is
/// noticeably smaller than `fill_vol` (the full material added on the carried-on body), showing
/// that clipping to the carried face's outline chopped off part of the blend.
#[must_use]
pub fn fill_clipped_kept(fill_vol: f64, kept_vol: f64) -> bool {
    !(fill_vol.is_finite() && kept_vol.is_finite()) || fill_vol - kept_vol > 1e-6 * fill_vol
}

/// Conservative 2D bounding box `[min, max]` of a circular arc centered at `center` with radius
/// `radius`.
#[must_use]
pub fn arc_bounds_2d(center: [f64; 2], radius: f64) -> ([f64; 2], [f64; 2]) {
    let r = radius.abs();
    (
        [center[0] - r, center[1] - r],
        [center[0] + r, center[1] + r],
    )
}

/// Whether a 2D region with bounding box `[reg_min, reg_max]` in the carried face's `(along,
/// across)` frame overlaps the projection of 3D box `[fill_min, fill_max]` into that frame.
#[must_use]
pub fn bounds_overlap_2d_frame(
    origin: Point3,
    along: Vec3,
    across: Vec3,
    fill_min: [f64; 3],
    fill_max: [f64; 3],
    reg_min: [f64; 2],
    reg_max: [f64; 2],
) -> bool {
    let (mut u_min, mut u_max) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut v_min, mut v_max) = (f64::INFINITY, f64::NEG_INFINITY);
    for xi in 0..2 {
        for yi in 0..2 {
            for zi in 0..2 {
                let p = Point3::new(
                    if xi == 0 { fill_min[0] } else { fill_max[0] },
                    if yi == 0 { fill_min[1] } else { fill_max[1] },
                    if zi == 0 { fill_min[2] } else { fill_max[2] },
                );
                let rel = p - origin;
                let u = rel.dot(along);
                let v = rel.dot(across);
                u_min = u_min.min(u);
                u_max = u_max.max(u);
                v_min = v_min.min(v);
                v_max = v_max.max(v);
            }
        }
    }
    !(reg_max[0] < u_min || reg_min[0] > u_max || reg_max[1] < v_min || reg_min[1] > v_max)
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
pub(crate) const SMOOTH: f64 = 1e-5;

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
/// Each slab lies along the line between the edge's two ends. Where that line leaves the planes of
/// the faces beside it, the same faces follow once more, their slabs along the planes' own line
/// ([`planes_line`], [`CarriedFace::on_planes`]): of a slab that leans a hair and one that doesn't,
/// either may be the one that joins the body cleanly. Where an end leans in over the face, the slab
/// follows last with that end square to the edge ([`squared`], [`CarriedFace::squared`]).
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
    let ends = [start, end];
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
    let mut lines = vec![(false, origin, along, length)];
    if sides.iter().any(|(_, n)| n.dot(along).abs() > SQUARE) {
        let on = planes_line(b, ends, sides, along)?;
        lines.extend(on.map(|(origin, along, length)| (true, origin, along, length)));
    }
    let reach = 4.0 * (size + radius);
    let mut out = Vec::new();
    let [first, second] = sides;
    let ways: Vec<_> = lines
        .into_iter()
        .flat_map(|line| [(line, first, second), (line, second, first)])
        .collect();
    let ways = [false, true]
        .into_iter()
        .flat_map(|square| ways.iter().map(move |&way| (square, way)));
    for (square, (line, (face, normal), (other_face, other))) in ways {
        let (on_planes, origin, along, length) = line;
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
        let (at_start, at_end) = if square {
            let Some([at_start, at_end]) = squared([at_start, at_end], -other_side) else {
                continue;
            };
            (at_start, at_end)
        } else {
            (at_start, at_end)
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
        let plane = plane_normal(k, b, other_face, tol)?.is_some();
        let flat = plane && other.dot(along).abs() <= SQUARE;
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
            contact: [contact, contact - radius * level_within()],
            high: contact.max(radius),
            other_side,
            other: flat.then(|| [other.dot(across), other.dot(normal)]),
            other_turns,
            // (the plane holds the edge to its tolerance, however its ends were merged with others)
            fills_past: !plane || other.dot(normal) > SQUARE,
            on_planes,
            squared: square,
            turn,
        });
    }
    Ok(out)
}

/// The line an edge between two planes lies on, for one whose chord leaves them: an end of the edge
/// that was merged with a corner a hair from it, as a tab's that starts a hair past the end of an
/// older round (solidcraft#41797), lies off the planes within the vertex's tolerance, and a slab laid
/// along the chord would lean with it, by more the longer the slab is. From the point of the line
/// nearest the first of `ends`, along the unit direction nearest `along`, to the point nearest the
/// second: the origin, the direction and the length. `None` where a side is no plane, or where an end
/// lies further from the line than its vertex's tolerance.
fn planes_line(
    b: &Brep,
    ends: [crate::topology::VertexId; 2],
    [(first, n), (second, m)]: [(FaceId, Vec3); 2],
    along: Vec3,
) -> Result<Option<(Point3, Vec3, f64)>> {
    let point = |f: FaceId| {
        let support = b.face(f)?.surface.as_ref().and_then(AnalyticSupport::of);
        Ok::<_, SolidError>(match support {
            Some(AnalyticSupport::Plane { placement, .. }) => Some(placement.origin()),
            _ => None,
        })
    };
    let (Some(p), Some(q)) = (point(first)?, point(second)?) else {
        return Ok(None);
    };
    let cross = n.cross(m);
    let square = cross.dot(cross);
    let line = if cross.dot(along) < 0.0 {
        -cross
    } else {
        cross
    } * (1.0 / square.sqrt());
    let cos = n.dot(m);
    let mut on = [Point3::ZERO; 2];
    for (on, v) in on.iter_mut().zip(ends) {
        let at = vertex::point(b, v)?;
        let (d, g) = ((p - at).dot(n), (q - at).dot(m));
        let by = n * ((d - cos * g) / square) + m * ((g - cos * d) / square);
        // (also where the planes are one, and nothing here is finite)
        let off = by.length();
        if off.is_nan() || off > b.vertex(v)?.tolerance {
            return Ok(None);
        }
        *on = at + by;
    }
    let [origin, tip] = on;
    let length = (tip - origin).dot(line);
    Ok((length > 0.0).then_some((origin, line, length)))
}

/// What stands up on a carried face ([`raised`]).
#[derive(Debug, Clone, Default, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // independent facts about one face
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
    /// The holes in the face whose flat walls lean out or in ([`LeaningMouth`]), each as its outline
    /// just under the face and past the top of the blend, in the frame's directions from the point
    /// given with it: a blend that covers one is open between the two, whose sides are the hole's walls
    /// carried on. Its edges are among [`Raised::rims`]: the face is taken whole over it, as over a foot.
    pub leaning: Vec<[(Point3, Region2); 2]>,
    /// Whether one of the holes in the face is in none of these: a blend that covers it can't be
    /// opened over it.
    pub unopened: bool,
    /// The lids of those holes that something standing beside them covers in part
    /// ([`open_beside_a_foot`]).
    pub covered: Vec<Region2>,
    /// The bores under those mouths, as they are [`BORE_BELOW`] of the reach further down, each
    /// [`WIDER`] wider where that holds it whole.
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
    /// The contact lies past a straight smooth boundary spanning the edge, onto a nonplanar
    /// face. Extending this plane would replace the blend's support instead of carrying it on.
    pub crosses_smooth_boundary: bool,
    /// Whether it ends so far before it that a round kept over the face alone would end in a ledge
    /// higher than [`LEDGE`] of its radius.
    pub ledge: bool,
    /// Whether the entire contact line at the [`LEDGE`] level lies outside the face's outer
    /// boundary (not merely clipped at a rounded end): a low wall whose far edge runs short of the
    /// round along its whole length.
    pub wholly_past_ledge: bool,
    /// Whether the outer boundary has straight, sharp, falling (convex) edge(s) strictly inside
    /// the [`LEDGE`] level spanning the picked edge's band (such as a slot's near rim or a flat
    /// low wall's top, including slots whose far side still lies inside the plate beyond the round,
    /// unlike a curved or notched top).
    pub straight_ledge_edge: bool,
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
    let (crosses, mid_out) = contact_line_outside(c, outline, reach);
    crosses || mid_out
}

/// Whether the entire line at distance `reach` from the edge's line (between [`AT_THE_ENDS`] and
/// `1 - AT_THE_ENDS`) lies outside `outline`: neither crossing `outline` nor containing its
/// midpoint.
fn wholly_short(c: &CarriedFace, outline: &Loop2, reach: f64) -> bool {
    let (crosses, mid_out) = contact_line_outside(c, outline, reach);
    !crosses && mid_out
}

/// `(crosses, mid_out)` for the line at distance `reach` from the edge's line across `outline`.
fn contact_line_outside(c: &CarriedFace, outline: &Loop2, reach: f64) -> (bool, bool) {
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
    (
        crosses,
        outline.holds(Point2::new(at(0.5), across)) == Some(false),
    )
}

/// How near the slab's ends, as a share of its length, [`ends_short`] does not look: the face itself
/// ends there, on a side that need not run straight.
const AT_THE_ENDS: f64 = 1.0 / 64.0;

/// The distances to a straight boundary where it meets the slab's two end planes. Both
/// intersections must be on the boundary segment. In the slab frame those planes are
/// `u = ends[0] * v` and `u = length + ends[1] * v`; solving these affine equations also
/// handles leaning ends and either orientation of the boundary. No section sampling.
fn boundary_widths(c: &CarriedFace, ends: [Point3; 2], tol: f64) -> Option<[f64; 2]> {
    let [a, b] = ends.map(|p| p - c.origin);
    let d = b - a;
    let length = d.length();
    if length <= tol {
        return None;
    }
    let (u, v) = (a.dot(c.along), a.dot(c.across));
    let (du, dv) = (d.dot(c.along), d.dot(c.across));
    let at = |end: f64, lean: f64| {
        let divisor = du - lean * dv;
        if divisor == 0.0 {
            return None;
        }
        let t = (end + lean * v - u) / divisor;
        let margin = tol / length;
        (-margin..=1.0 + margin)
            .contains(&t)
            .then_some(-c.other_side * (v + t * dv))
    };
    Some([at(0.0, c.ends[0])?, at(c.length, c.ends[1])?])
}

/// Whether carrying this plane on would erase a required smooth support change. For a
/// straight seam spanning the edge, its distance from the edge is affine, so the smaller
/// end distance proves whether the contact runs beyond it anywhere. Coplanar splits do
/// not change support. Curved or shorter seams are left undecided here.
fn crosses_smooth_boundary(k: &Kernel, b: &mut Brep, c: &CarriedFace) -> Result<bool> {
    use crate::query::tangent_edge::{tangent_all_along, Tangency};
    let tol = b.tolerance();
    for e in face_p4::edges(b, c.face, None, false, None)? {
        let Some(curve) = edge::curve(b, e)? else {
            continue;
        };
        if !curve.is_linear(k, tol, false)?.linear {
            continue;
        }
        let interval = b.edge(e)?.interval;
        let ends = [
            curve.evaluate_point(k, interval.min())?,
            curve.evaluate_point(k, interval.max())?,
        ];
        let Some([first, last]) = boundary_widths(c, ends, tol) else {
            continue;
        };
        let nearest = first.min(last);
        // (past it by less than a ledge that counts as none, the plane does)
        if nearest <= tol || nearest >= c.contact[1] {
            continue;
        }
        let neighbors = edge::faces(b, e, None)?;
        let Some(&next) = neighbors.iter().find(|&&f| f != c.face) else {
            continue;
        };
        if plane_normal(k, b, next, tol)?.is_some() {
            continue;
        }
        if tangent_all_along(k, b, e, crate::math::det::acos(1.0 - SMOOTH))?
            == Some(Tangency::Tangent)
        {
            return Ok(true);
        }
    }
    Ok(false)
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
    in_plane_from(k, b, c.face, c.origin, c.along.cross(c.across))
}

/// [`run_on_in_plane`] from the flat face `face` through `origin`, with the outward normal `up`.
fn in_plane_from(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    origin: Point3,
    up: Vec3,
) -> Result<Vec<FaceId>> {
    let tol = b.tolerance();
    let mut faces = vec![face];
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
                if (p - origin).dot(up).abs() > tol {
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

/// Chains directed boundary edges `(e, way, face)` of a multi-piece planar face into closed loops,
/// matching each edge's directed end vertex to the next edge's directed start vertex.
fn chain_boundary_loops(
    b: &Brep,
    edges: &[(EdgeId, OrientType, FaceId)],
) -> Result<Vec<Vec<(EdgeId, OrientType, FaceId)>>> {
    let mut endpoints = Vec::new();
    for &(e, way, _) in edges {
        let s = edge::start_vertex(b, e)?;
        let t = edge::end_vertex(b, e)?;
        let directed = if way == OrientType::Same {
            (s, t)
        } else {
            (t, s)
        };
        endpoints.push(directed);
    }
    let mut used: Vec<bool> = edges.iter().map(|_| false).collect();
    let mut loops = Vec::new();
    for start in 0..edges.len() {
        if used.get(start).copied().unwrap_or(true) {
            continue;
        }
        let Some(&(Some(loop_start), Some(mut cur_end))) = endpoints.get(start) else {
            continue;
        };
        if let Some(u) = used.get_mut(start) {
            *u = true;
        }
        let Some(&first_item) = edges.get(start) else {
            continue;
        };
        let mut chain = vec![first_item];
        while cur_end != loop_start {
            let mut next_idx = None;
            for (j, &(js, _)) in endpoints.iter().enumerate() {
                if !used.get(j).copied().unwrap_or(true) && js == Some(cur_end) {
                    next_idx = Some(j);
                    break;
                }
            }
            let Some(j) = next_idx else {
                break;
            };
            if let Some(u) = used.get_mut(j) {
                *u = true;
            }
            if let Some(&item) = edges.get(j) {
                chain.push(item);
            }
            let Some(&(_, Some(nt))) = endpoints.get(j) else {
                break;
            };
            cur_end = nt;
        }
        if cur_end == loop_start {
            loops.push(chain);
        }
    }
    Ok(loops)
}

/// Evaluates `short`, `ledge`, and `wholly_past_ledge` for an outer boundary loop `rim` of `c`.
/// Whether `rim`'s straight, sharp, falling (convex) edges lying strictly on `c`'s face side
/// within `(tol, level)` cover the picked edge's band `[AT_THE_ENDS, 1 - AT_THE_ENDS]` in the
/// slab's affine along-coordinate. Distinguishes a flat low wall or straight slot rim (where
/// carrying the face on and clipping leaves a flat ridge instead of resting on the rim) from a
/// curved or partially notched boundary (#39163).
fn straight_far_edge_covers_band(
    k: &Kernel,
    b: &mut Brep,
    c: &CarriedFace,
    rim: &[(EdgeId, OrientType)],
    picked: EdgeId,
    level: f64,
) -> Result<bool> {
    use crate::blend::fillet_solver::p1::test_manifold_tangent_rollover;
    let tol = b.tolerance().max(MIN_SECTION_TOL);
    let side_dir = c.across * (-c.other_side);
    let mut spans: Vec<(f64, f64)> = Vec::new();
    for &(e, _) in rim {
        if e == picked {
            continue;
        }
        let Some(crv) = edge::curve(b, e)? else {
            continue;
        };
        let Some(lin) = ignored(crv.is_linear(k, tol, false))? else {
            continue;
        };
        if !lin.linear {
            continue;
        }
        let ivl = edge::interval(b, e)?;
        let (t0, t1) = (ivl.min(), ivl.max());
        if !t0.is_finite() || !t1.is_finite() || t0 >= t1 {
            continue;
        }
        let p0 = crv.evaluate_point(k, t0)?;
        let p1 = crv.evaluate_point(k, t1)?;
        let d0 = (p0 - c.origin).dot(side_dir);
        let d1 = (p1 - c.origin).dot(side_dir);
        if !(d0 > tol && d0 < level && d1 > tol && d1 < level) {
            continue;
        }
        let concave = ignored(is_concave_edge(k, b, e))?.unwrap_or(false);
        if concave {
            continue;
        }
        let smooth = ignored(test_manifold_tangent_rollover(k, b, e, 1e-3))?
            .is_some_and(|(tangent, _)| tangent);
        if smooth {
            continue;
        }
        let norm_t = |p: Point3| -> Option<f64> {
            let rel = p - c.origin;
            let u = rel.dot(c.along);
            let v = rel.dot(c.across);
            let from = c.ends[0] * v;
            let to = c.length + c.ends[1] * v;
            let span = to - from;
            (span.abs() > tol).then(|| (u - from) / span)
        };
        let (Some(a), Some(z)) = (norm_t(p0), norm_t(p1)) else {
            continue;
        };
        let (lo, hi) = (a.min(z), a.max(z));
        if hi - lo > 1e-6 {
            spans.push((lo, hi));
        }
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let Some(&(mut cur_lo, mut cur_hi)) = spans.first() else {
        return Ok(false);
    };
    let eps = 1e-4;
    for &(lo, hi) in spans.iter().skip(1) {
        if lo <= cur_hi + eps {
            cur_hi = cur_hi.max(hi);
        } else {
            if cur_lo <= AT_THE_ENDS + eps && cur_hi >= 1.0 - AT_THE_ENDS - eps {
                return Ok(true);
            }
            cur_lo = lo;
            cur_hi = hi;
        }
    }
    Ok(cur_lo <= AT_THE_ENDS + eps && cur_hi >= 1.0 - AT_THE_ENDS - eps)
}

fn outer_short_and_ledge(
    k: &Kernel,
    b: &mut Brep,
    c: &CarriedFace,
    rim: &[(EdgeId, OrientType)],
    picked: EdgeId,
) -> Result<(bool, bool, bool, bool)> {
    let mut sides = Vec::new();
    for &side in rim {
        let side = foot_outline(k, b, c, &[side])?;
        sides.push(side.segs.iter().map(|s| s.point_at(0.0)).collect());
    }
    let outline = without_bites(&sides, b.tolerance().max(MIN_SECTION_TOL));
    let [contact, level] = c.contact;
    let short = ends_short(c, &outline, contact);
    let ledge = level > 0.0 && ends_short(c, &outline, level);
    let wholly_past_ledge = level > 0.0 && wholly_short(c, &outline, level);
    let straight_ledge_edge =
        level > 0.0 && straight_far_edge_covers_band(k, b, c, rim, picked, level)?;
    Ok((short, ledge, wholly_past_ledge, straight_ledge_edge))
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
    for &face in &faces {
        let mut piece = *c;
        piece.face = face;
        out.crosses_smooth_boundary |= crosses_smooth_boundary(k, b, &piece)?;
    }
    let mut feet: Vec<Loop2> = Vec::new();
    let mut mouths: Vec<Mouth> = Vec::new();
    let mut outer_boundary: Vec<(EdgeId, OrientType, FaceId)> = Vec::new();
    for &face in &faces {
        let loops = face_get_boundary_loops(b, face)?;
        let mut uses = loops.edges.into_iter().zip(loops.orientations);
        // the first loop is the face's outer one
        for (i, &count) in loops.edge_counts.iter().enumerate() {
            let rim: Vec<(EdgeId, OrientType)> = uses.by_ref().take(count).collect();
            if i == 0 {
                if faces.len() == 1 {
                    let (short, ledge, wholly_past_ledge, straight_ledge_edge) =
                        outer_short_and_ledge(k, b, c, &rim, picked)?;
                    out.short = short;
                    out.ledge = ledge;
                    out.wholly_past_ledge = wholly_past_ledge;
                    out.straight_ledge_edge = straight_ledge_edge;
                } else {
                    for &(e, way) in &rim {
                        let beyond = edge::faces(b, e, None)?;
                        if !beyond.iter().all(|f| faces.contains(f)) {
                            outer_boundary.push((e, way, face));
                        }
                    }
                }
                continue;
            }
            if rim.is_empty() || rim.iter().any(|&(e, _)| e == picked) {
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
            } else {
                let outline = foot_outline(k, b, c, &rim)?;
                let piece = CarriedFace { face, ..*c };
                mouths.push(Mouth {
                    piece,
                    rim,
                    falls,
                    outline,
                });
            }
        }
    }
    if faces.len() > 1 {
        for cloop in chain_boundary_loops(b, &outer_boundary)? {
            let rim: Vec<(EdgeId, OrientType)> = cloop.iter().map(|&(e, w, _)| (e, w)).collect();
            let outline = foot_outline(k, b, c, &rim)?;
            // In `(c.along, c.across)` with normal `up = c.along × c.across`, the face interior
            // lies to the left of each directed boundary edge: the combined exterior perimeter has
            // positive signed area (`Some(true)`), whereas straddling interior loops (holes or
            // boss feet) have negative signed area (`Some(false)`).
            if outline.signed_area()?.sign() == Some(true) {
                let (short, ledge, wholly_past_ledge, straight_ledge_edge) =
                    outer_short_and_ledge(k, b, c, &rim, picked)?;
                out.short = short;
                out.ledge = ledge;
                out.wholly_past_ledge = wholly_past_ledge;
                out.straight_ledge_edge = straight_ledge_edge;
                continue;
            }
            if rim.iter().any(|&(e, _)| e == picked) {
                continue;
            }
            let mut falls = Vec::new();
            for &(e, way, face) in &cloop {
                let rises = is_concave_edge(k, b, e)
                    .and_then(|corner| Ok(corner || foot_rises(k, b, face, c, e, up)?));
                if !(if falls.is_empty() {
                    rises?
                } else {
                    rises.unwrap_or(false)
                }) {
                    falls.push((e, way));
                }
            }
            if falls.is_empty() {
                feet.push(outline);
                out.rims.extend(rim.into_iter().map(|(e, _)| e));
            } else {
                mouths.push(Mouth {
                    piece: *c,
                    rim,
                    falls,
                    outline,
                });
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
    // the holes whose own walls lean, by mouth
    let mut leaning: Vec<Option<[(Point3, Region2); 2]>> = Vec::new();
    for m in &mouths {
        k.check_cancelled(OP)?;
        // (one whose walls all run one way is opened along it below, and so is one that what stands
        // beside it covers in part)
        let own_ways =
            m.falls.len() == m.rim.len() && hole_axis(k, b, &m.piece, &faces, &m.rim)?.is_none();
        let read = if own_ways {
            // (walls that can't be read are not known to lean)
            ignored(leaning_mouth(k, b, &faces, m, tol))?
        } else {
            None
        };
        let ends = match read.flatten() {
            Some(walls) => walls.ends(k, c.high, tol)?,
            None => None,
        };
        if ends.is_some() {
            out.rims.extend(m.rim.iter().map(|&(e, _)| e));
        }
        leaning.push(ends.map(|ends| ends.map(|(high, outline)| (c.origin + up * high, outline))));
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
    let still = |a: &Loop2, b: &Loop2, depth: f64| {
        let (a, b) = (middle(a), middle(b));
        crate::math::det::hypot(a.x - b.x, a.y - b.y) <= BORE_ASIDE * depth
    };
    let square = |hole: &Loop2| half.iter().any(|o| still(hole, o, depth));
    // just under the face such a hole lies a little inside its mouth, or a little around it
    let leans = |hole: &Loop2| {
        let meets = |a: &Loop2, b: &Loop2| {
            let mut sides = a.segs.iter();
            sides.any(|s| b.holds(s.point_at(0.5)) == Some(true))
        };
        let mut own = mouths.iter().zip(&leaning).filter(|(_, l)| l.is_some());
        own.any(|(m, _)| meets(hole, &m.outline) || meets(&m.outline, hole))
    };
    if !feet.is_empty() && !deep.iter().all(|h| square(h) || leans(h)) {
        // (a foot is filled only where everything on the face is read)
        let rims = mouths.iter().zip(&leaning).filter(|(_, l)| l.is_some());
        return Ok(Raised {
            faces,
            rims: rims
                .flat_map(|(m, _)| m.rim.iter().map(|&(e, _)| e))
                .collect(),
            unopened: !out.lids.is_empty(),
            leaning: leaning.into_iter().flatten().collect(),
            lids: out.lids,
            lid_depth: out.lid_depth,
            short: out.short,
            crosses_smooth_boundary: out.crosses_smooth_boundary,
            ledge: out.ledge,
            wholly_past_ledge: out.wholly_past_ledge,
            straight_ledge_edge: out.straight_ledge_edge,
            ..Raised::default()
        });
    }
    // Under the mouths the holes are read less far down, by their own size: they may be shallow, or
    // run through a thin lip, however large the part is.
    let shallow = mouth_depth(&mouths, contact, tol).min(depth);
    let (under_mouths, halfway) = if mouths.is_empty() || shallow >= depth {
        (deep.clone(), half.clone())
    } else {
        (holes_at(shallow)?, holes_at(0.5 * shallow)?)
    };
    let mut leaning_lids: BTreeMap<usize, Vec<Region2>> = BTreeMap::new();
    for (at, beside) in mouths.iter().enumerate() {
        let Mouth {
            piece,
            rim,
            falls,
            outline: mouth,
        } = beside;
        if let Some(ends) = leaning.get_mut(at).and_then(Option::take) {
            out.leaning.push(ends);
            continue;
        }
        if falls.len() < rim.len() {
            // what can't be read of the part above the face is not known to cover the hole
            let above = section_at(-shallow).ok();
            let open = match above {
                Some(above) => {
                    let leaning = leaning_beside_a_foot(k, b, &faces, beside, tol)?;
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
        // Any prismatic hole leaning off the face's normal (as through a leaning wall,
        // tangency-labs/solidcraft#45474) continues along its own axis rather than square to the
        // face; strip its mouth from the thickened face sheet so `carry_on` opens it along that
        // axis too.
        let leans = hole_axis(k, b, piece, &faces, rim)?.filter(|a| {
            let aside = a.cross(up).length();
            aside > SQUARE && a.dot(up) > 1e-3
        });
        let outer = match leans {
            None => None,
            Some(axis) => aside_outline(k, b, piece, rim, axis, tol)?,
        };
        if let Some(aside) = outer {
            out.rims.extend(rim.iter().map(|&(e, _)| e));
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
        if in_a_foot(&hole) {
            out.bores.push(Region2 {
                outer: hole.reversed(),
                holes: Vec::new(),
            });
            continue;
        }
        let at = middle(&hole);
        if square(&hole) && mouths.iter().any(|m| m.outline.holds(at) == Some(true)) {
            out.open_wider.push(Region2 {
                outer: widened(&hole.reversed(), FOOT_SAMPLES),
                holes: Vec::new(),
            });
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

/// The mouth of a hole whose walls lean: each wall a plane, or a cone or cylinder about the face's
/// normal. As they are carried on out of the face, each side of the mouth moves outwards by its wall's
/// lean, straight with the height, and so do the corners between them.
struct LeaningMouth {
    /// Its sides on the face, turning to the left.
    sides: Vec<Seg2>,
    /// How far each moves out for each unit up.
    leans: Vec<f64>,
}

impl LeaningMouth {
    /// How far the corner between the sides `a` and `b` moves for each unit up: on the line both walls
    /// share. `None` where they share no straight line: a corner between a flat wall and a round one,
    /// or between two round ones, that is no smooth join.
    fn corner(a: (&Seg2, f64), b: (&Seg2, f64), tol: f64, height: f64) -> Option<Vec2> {
        // the outward normal at a side's end or start
        let normal = |side: &Seg2, at: Point2| match *side {
            Seg2::Line { a, b } => {
                let d = b - a;
                Vec2::new(d.y, -d.x) * (1.0 / d.length())
            }
            Seg2::Arc { center, sweep, .. } => {
                let d = at - center;
                d * (sweep.signum() / d.length())
            }
            _ => Vec2::UNDEF,
        };
        let (m, n) = (normal(a.0, a.0.end()), normal(b.0, b.0.start()));
        let turn = m.x * n.y - m.y * n.x;
        if turn.abs() * height <= tol && m.dot(n) > 0.0 {
            return ((a.1 - b.1).abs() * height <= tol).then_some(n * b.1);
        }
        let flat = matches!((a.0, b.0), (Seg2::Line { .. }, Seg2::Line { .. }));
        (flat && turn.abs() * height > tol)
            .then(|| Vec2::new(a.1 * n.y - b.1 * m.y, b.1 * m.x - a.1 * n.x) * (1.0 / turn))
    }

    /// Its outline `up` over the face, its corners moved by `moves`. `None` where a side is no longer
    /// than `tol` there.
    fn at(&self, moves: &[Vec2], up: f64, tol: f64) -> Option<Loop2> {
        let next = moves.iter().skip(1).chain(moves.first());
        let walls = self.sides.iter().zip(&self.leans);
        let mut segs = Vec::new();
        for ((side, lean), (from, to)) in walls.zip(moves.iter().zip(next)) {
            segs.push(match *side {
                Seg2::Line { a, b } => {
                    let (p, q) = (a + *from * up, b + *to * up);
                    if (q - p).dot(b - a) <= tol * (b - a).length() {
                        return None;
                    }
                    Seg2::Line { a: p, b: q }
                }
                Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                } => {
                    let radius = radius + lean * sweep.signum() * up;
                    if radius <= tol {
                        return None;
                    }
                    Seg2::Arc {
                        center,
                        radius,
                        start,
                        sweep,
                    }
                }
                _ => return None,
            });
        }
        Some(Loop2 { segs })
    }

    /// From how far under the face to how far over it every side is there: the length of a flat one and
    /// the radius of a round one change evenly with the height, and the first is gone where its own
    /// runs out.
    fn whole_between(&self, moves: &[Vec2]) -> [f64; 2] {
        let next = moves.iter().skip(1).chain(moves.first());
        let walls = self.sides.iter().zip(&self.leans);
        let (mut under, mut over) = (f64::NEG_INFINITY, f64::INFINITY);
        for ((side, lean), (from, to)) in walls.zip(moves.iter().zip(next)) {
            let (now, more) = match *side {
                Seg2::Line { a, b } => ((b - a).dot(b - a), (*to - *from).dot(b - a)),
                Seg2::Arc { radius, sweep, .. } => (radius, lean * sweep.signum()),
                _ => return [0.0; 2],
            };
            let gone = -now / more;
            if more < 0.0 {
                over = over.min(gone);
            } else if more > 0.0 {
                under = under.max(gone);
            }
        }
        [under, over]
    }

    /// Its outlines a little under the face and a little over `height`, each with how high it lies. Every
    /// side and corner moves straight from one to the other, and no two sides that don't follow each
    /// other come near in between ([`apart`]), so the walls run whole between them. `None` where a side
    /// runs out below `height`, two walls meet in no straight line, or two sides may meet.
    ///
    /// # Errors
    /// A cancellation.
    fn ends(&self, k: &Kernel, height: f64, tol: f64) -> Result<Option<[(f64, Region2); 2]>> {
        let walls = || self.sides.iter().zip(self.leans.iter().copied());
        let before = walls().next_back().into_iter().chain(walls());
        let moves = before
            .zip(walls())
            .map(|(a, b)| Self::corner(a, b, tol, height))
            .collect::<Option<Vec<_>>>();
        let Some(moves) = moves else {
            return Ok(None);
        };
        let [under, over] = self.whole_between(&moves);
        if !(height > 0.0 && over > height && under < 0.0) {
            return Ok(None);
        }
        let past = PAST_BLEND * height;
        let low = -past.min(-0.5 * under);
        let high = height + past.min(0.5 * (over - height));
        let (Some(bottom), Some(top)) = (self.at(&moves, low, tol), self.at(&moves, high, tol))
        else {
            return Ok(None);
        };
        if !apart(k, &bottom, &top, tol)? {
            return Ok(None);
        }
        let region = |outer: Loop2| Region2 {
            outer,
            holes: Vec::new(),
        };
        Ok(Some([(low, region(bottom)), (high, region(top))]))
    }
}

/// How far past the face and past the top of the blend an opening is carried on, as a share of the
/// blend's height. Nothing of the blend lies there: any share cuts the same, and it only keeps the
/// opening's ends off the blend's own faces.
const PAST_BLEND: f64 = 0.01;

/// Whether no two sides of an outline that don't follow each other come within `tol` while it moves
/// evenly from `bottom` to `top`: what each sweeps lies in the hull of its corners in both (for an arc,
/// of its tangents' too), and a line parts the two hulls. `false` where none along a hull's side is
/// found.
///
/// # Errors
/// A cancellation.
fn apart(k: &Kernel, bottom: &Loop2, top: &Loop2, tol: f64) -> Result<bool> {
    let hulls: Vec<Vec<Point2>> = bottom
        .segs
        .iter()
        .zip(&top.segs)
        .map(|(a, b)| {
            let mut points = outside_corners(a);
            points.extend(outside_corners(b).into_iter().rev());
            points
        })
        .collect();
    let parted = |a: &[Point2], b: &[Point2]| {
        let sides = |h: &[Point2]| -> Vec<Vec2> {
            let next = h.iter().skip(1).chain(h.first());
            h.iter().zip(next).map(|(p, q)| *q - *p).collect()
        };
        let span = |h: &[Point2], n: Vec2| {
            h.iter()
                .map(|p| p.dot(n))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), d| {
                    (lo.min(d), hi.max(d))
                })
        };
        sides(a).into_iter().chain(sides(b)).any(|d| {
            let n = Vec2::new(d.y, -d.x);
            let ((a_lo, a_hi), (b_lo, b_hi)) = (span(a, n), span(b, n));
            (b_lo - a_hi).max(a_lo - b_hi) > tol * n.length()
        })
    };
    let last = hulls.len().saturating_sub(1);
    for (i, a) in hulls.iter().enumerate() {
        k.check_cancelled(OP)?;
        for (j, b) in hulls.iter().enumerate().skip(i + 2) {
            // (the last side and the first follow each other)
            let follow = i == 0 && j == last;
            if !(follow || parted(a, b)) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The corners of a polygon round the line or arc `side`: its ends, and for an arc where the tangents
/// at the ends of each quarter of it meet.
fn outside_corners(side: &Seg2) -> Vec<Point2> {
    let Seg2::Arc {
        center,
        radius,
        start,
        sweep,
    } = *side
    else {
        return vec![side.start(), side.end()];
    };
    let mut points = vec![side.start()];
    let quarters = [0.0, 0.25, 0.5, 0.75].map(|share| start + sweep * share);
    let half = 0.125 * sweep;
    for from in quarters {
        // (of a whole turn each is a quarter, so its tangents do meet)
        let (sin, cos) = crate::math::det::sin_cos(from + half);
        let out = radius / crate::math::det::cos(half);
        points.push(center + Vec2::new(cos, sin) * out);
    }
    points.push(side.end());
    points
}

/// The walls of the hole `mouth`, where a flat one leans and all are planes, or cones and cylinders
/// about the face's normal. `None` for any other, for a hole with none but round walls (a drilled one
/// or a countersink, whose blend is open straight over the mouth), and where what leans is no wall of
/// the hole but a chamfer round its mouth ([`chamfers_mouth`]).
fn leaning_mouth(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    mouth: &Mouth,
    tol: f64,
) -> Result<Option<LeaningMouth>> {
    let up = mouth.piece.along.cross(mouth.piece.across);
    let height = mouth.piece.high;
    // each wall, whether it is flat, and how far it runs outwards for each unit up (a round one: how
    // much wider it gets)
    let mut walls = Vec::new();
    for &(e, _) in &mouth.rim {
        let beside = edge::faces(b, e, None)?;
        // (a hole across a split of the flat face is in the outer loops of its pieces)
        if !beside.contains(&mouth.piece.face) {
            return Ok(None);
        }
        let mut across = beside.into_iter().filter(|f| !faces.contains(f));
        let (Some(wall), None) = (across.next(), across.next()) else {
            return Ok(None);
        };
        let (flat, lean) =
            if let Some(ContinuedWall::Plane { outward, .. }) = ContinuedWall::of(k, b, wall)? {
                let rise = outward.dot(up);
                (true, rise / (outward - up * rise).length())
            } else {
                // (a drafted round corner may be there as its exact net alone)
                match wall_support(k, b, wall)?.map(|s| s.implicit()) {
                    Some(Implicit::Cone {
                        axis, tan_angle, ..
                    }) if axis.cross(up).length() * height <= tol => {
                        (false, tan_angle * axis.dot(up).signum())
                    }
                    _ => return Ok(None),
                }
            };
        if !lean.is_finite() {
            return Ok(None);
        }
        walls.push((wall, flat, lean));
    }
    let leans = |lean: f64| lean.abs() * height > tol;
    if !walls.iter().any(|&(_, flat, lean)| flat && leans(lean)) {
        return Ok(None);
    }
    for &(wall, _, lean) in &walls {
        if leans(lean) && chamfers_mouth(k, b, (wall, lean), up, &mouth.rim, tol / height)? {
            return Ok(None);
        }
    }
    let Some(mut sides) = rim_sides(k, b, &mouth.piece, &mouth.rim, tol)? else {
        return Ok(None);
    };
    // turning to the left first: the way an arc turns tells whether the opening lies inside it
    let outline = Loop2 {
        segs: sides.clone(),
    };
    if outline.signed_area()?.sign() == Some(false) {
        sides = outline.reversed().segs;
        walls.reverse();
    }
    let mut leans = Vec::new();
    for (&(_, flat, lean), side) in walls.iter().zip(&sides) {
        leans.push(match (flat, side) {
            (true, Seg2::Line { .. }) => lean,
            (false, Seg2::Arc { sweep, .. }) => lean * sweep.signum(),
            _ => return Ok(None),
        });
    }
    Ok(Some(LeaningMouth { sides, leans }))
}

/// Whether `wall`, a face beside the mouth `rim` of a hole in a face with the normal `up`, is a chamfer
/// round that mouth: at a sharp outside edge it goes over into a wall of the hole that is steeper than
/// it, by more than `least` in what each leans (`lean`, aside for each unit up). The hole's own wall ends
/// at its floor, at an inside or a smooth edge, comes out on another side of the part, or goes over into
/// a wall that leans as much.
fn chamfers_mouth(
    k: &Kernel,
    b: &mut Brep,
    (wall, lean): (FaceId, f64),
    up: Vec3,
    rim: &[(EdgeId, OrientType)],
    least: f64,
) -> Result<bool> {
    let mut corners = Vec::new();
    for &(e, _) in rim {
        let (from, to) = edge::start_end_vertices(b, e)?;
        corners.extend(from.into_iter().chain(to));
    }
    let mut below = false;
    for e in face_p4::edges(b, wall, None, false, None)? {
        let (from, to) = edge::start_end_vertices(b, e)?;
        let at_mouth = from.into_iter().chain(to).any(|v| corners.contains(&v));
        if at_mouth || rim.iter().any(|&(r, _)| r == e) {
            continue;
        }
        if is_concave_edge(k, b, e)? {
            return Ok(false);
        }
        let t = b.edge(e)?.interval.evaluate(0.5);
        let (mut own, mut next) = (None, None);
        for u in edge::edgeuses(b, e, None, None)? {
            let (face, normal) = outward(k, b, u, t)?;
            if face == wall {
                own = Some(normal);
            } else {
                next = Some(normal);
            }
        }
        let (Some(own), Some(next)) = (own, next) else {
            continue;
        };
        let rise = next.dot(up);
        let steeper = rise.abs() / (next - up * rise).length() + least < lean.abs();
        if !steeper || own.dot(next) >= 1.0 - SMOOTH {
            return Ok(false);
        }
        below = true;
    }
    Ok(below)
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
    faces: &[FaceId],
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
    let Some(axis) = hole_axis(k, b, c, faces, &mouth.falls)?.filter(|a| {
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
    faces: &[FaceId],
    rim: &[(EdgeId, OrientType)],
) -> Result<Option<Vec3>> {
    let mut axis: Option<Vec3> = None;
    let mut flat: Vec<Vec3> = Vec::new();
    for &(e, _) in rim {
        for wall in edge::faces(b, e, None)?
            .into_iter()
            .filter(|f| !faces.contains(f))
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
                _ => {
                    if let Some(n) = plane_normal(k, b, wall, b.tolerance())? {
                        flat.push(n);
                        continue;
                    }
                    return Ok(None);
                }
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
    let Some(segs) = rim_sides(k, b, c, rim, tol)? else {
        return Ok(None);
    };
    let out = Loop2 { segs };
    let right = out.signed_area()?.sign() == Some(false);
    Ok(Some(if right { out.reversed() } else { out }))
}

/// The sides of [`mouth_outline`], one for each edge of `rim` in its order and direction.
fn rim_sides(
    k: &Kernel,
    b: &Brep,
    c: &CarriedFace,
    rim: &[(EdgeId, OrientType)],
    tol: f64,
) -> Result<Option<Vec<Seg2>>> {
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
    Ok(Some(segs))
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

/// The straight sharp edge a flat face of an edge ends in ([`sharp_end`]).
struct SharpEnd {
    /// How far along the picked edge and how far from its line it starts and stops.
    at: [[f64; 2]; 2],
    /// The face beyond it, with its outward unit normal at the middle of that end.
    beyond: Option<(FaceId, Vec3)>,
}

/// Where a flat face of an edge ends in a straight sharp edge, seen square to the picked one from its
/// middle.
fn sharp_end(
    k: &Kernel,
    b: &mut Brep,
    (face, e): (FaceId, EdgeId),
    origin: Point3,
    [along, off, normal]: [Vec3; 3],
    middle: f64,
    tol: f64,
) -> Result<Option<SharpEnd>> {
    let mut end = None;
    for rim in face_p4::edges(b, face, None, false, None)? {
        if rim == e {
            continue;
        }
        let points = points_along(k, b, rim, origin)?;
        let points: Vec<[f64; 2]> = points.iter().map(|p| [p.dot(along), p.dot(off)]).collect();
        let crossed = points
            .iter()
            .zip(points.iter().skip(1))
            .filter(|(p, q)| (p[0] > middle) != (q[0] > middle))
            .count();
        if crossed == 0 {
            continue;
        }
        // a second end there: a hole in the face, or a gap past which it goes on
        if crossed > 1 || end.is_some() {
            return Ok(None);
        }
        let (Some(&from), Some(&to)) = (points.first(), points.last()) else {
            return Ok(None);
        };
        end = straight_sharp(k, b, (face, rim), normal, [from, to], tol)?;
        if end.is_none() {
            return Ok(None);
        }
    }
    Ok(end)
}

/// The edge `rim` of the flat face `face`, which starts and stops `at` two points, as a [`SharpEnd`].
/// `None` where it is not straight, or where the face runs on smoothly over it.
fn straight_sharp(
    k: &Kernel,
    b: &mut Brep,
    (face, rim): (FaceId, EdgeId),
    normal: Vec3,
    at: [[f64; 2]; 2],
    tol: f64,
) -> Result<Option<SharpEnd>> {
    let straight = match edge::curve(b, rim)? {
        Some(c) => c.is_linear(k, tol, false)?.linear,
        None => false,
    };
    if !straight {
        return Ok(None);
    }
    let t = b.edge(rim)?.interval.evaluate(0.5);
    let mut beyond = None;
    for u in edge::edgeuses(b, rim, None, None)? {
        let (next, turned) = outward(k, b, u, t)?;
        if next == face {
            continue;
        }
        if turned.dot(normal) >= 1.0 - SMOOTH {
            return Ok(None);
        }
        beyond = Some((next, turned));
    }
    Ok(Some(SharpEnd { at, beyond }))
}

/// The furthest of the edges that a flat face of an edge has across from its middle, as [`sharp_end`]
/// gives it. Nearer ones, the rim of a hole or the foot of a pin, don't end the face.
fn furthest_sharp_end(
    k: &Kernel,
    b: &mut Brep,
    (face, e): (FaceId, EdgeId),
    origin: Point3,
    [along, off, normal]: [Vec3; 3],
    middle: f64,
    tol: f64,
) -> Result<Option<SharpEnd>> {
    let mut last: Option<(f64, EdgeId, [[f64; 2]; 2])> = None;
    for rim in face_p4::edges(b, face, None, false, None)? {
        if rim == e {
            continue;
        }
        let points = seen_along(k, b, rim, origin, [along, off])?;
        let (Some(&from), Some(&to)) = (points.first(), points.last()) else {
            return Ok(None);
        };
        let Some(far) = furthest_between(&points, middle, middle) else {
            continue;
        };
        if last.is_none_or(|(least, ..)| far > least) {
            last = Some((far, rim, [from, to]));
        }
    }
    match last {
        Some((_, rim, at)) => straight_sharp(k, b, (face, rim), normal, at, tol),
        None => Ok(None),
    }
}

/// [`points_along`] in the two directions `dirs`.
fn seen_along(
    k: &Kernel,
    b: &Brep,
    rim: EdgeId,
    origin: Point3,
    dirs: [Vec3; 2],
) -> Result<Vec<[f64; 2]>> {
    let points = points_along(k, b, rim, origin)?;
    Ok(points.iter().map(|p| dirs.map(|d| p.dot(d))).collect())
}

/// The greatest second coordinate of the lines between `points` where the first lies from `low` to
/// `high`. `None` where it never does.
fn furthest_between(points: &[[f64; 2]], low: f64, high: f64) -> Option<f64> {
    points
        .iter()
        .zip(points.iter().skip(1))
        .filter_map(|(&from, &to)| RimHull::Line([from, to]).furthest(low, high))
        .reduce(f64::max)
}

/// Whether the face `face` reaches `width` off the edge's line, along the second of `dirs`, somewhere
/// beside the edge, which runs from `origin` as far as `length` along the first. Its rims are read at
/// points.
fn reaches(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    origin: Point3,
    dirs: [Vec3; 2],
    [length, width]: [f64; 2],
    tol: f64,
) -> Result<bool> {
    for rim in face_p4::edges(b, face, None, false, None)? {
        let points = seen_along(k, b, rim, origin, dirs)?;
        if furthest_between(&points, tol, length - tol).is_some_and(|far| far >= width) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the flat face `face` of the edge `e` runs on smoothly, over a rim beside `e`, into a face that
/// [`reaches`] as far as `width`: the round's rail may lie there.
fn runs_on_to(
    k: &Kernel,
    b: &mut Brep,
    (face, e): (FaceId, EdgeId),
    origin: Point3,
    [along, off, normal]: [Vec3; 3],
    [length, width]: [f64; 2],
    tol: f64,
) -> Result<bool> {
    for rim in face_p4::edges(b, face, None, false, None)? {
        if rim == e {
            continue;
        }
        let points = seen_along(k, b, rim, origin, [along, off])?;
        if furthest_between(&points, tol, length - tol).is_none() {
            continue;
        }
        let t = b.edge(rim)?.interval.evaluate(0.5);
        for u in edge::edgeuses(b, rim, None, None)? {
            let (next, turned) = outward(k, b, u, t)?;
            if next != face
                && turned.dot(normal) >= 1.0 - SMOOTH
                && reaches(k, b, next, origin, [along, off], [length, width], tol)?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// How high the ledge is that a ball of `radius` leaves at the end of a flat face carried on past it.
/// The two faces' normals have the cosine `cos` between them, `own` is how far from the edge the
/// carried face ends and `other` how far the other one does. The ball touches the carried plane, and
/// the other face, or that face's end where it ends before the ball touches it: `past` the carried
/// face's own end it stands `past² / 2r` over it.
fn ledge_of_ball(radius: f64, cos: f64, own: f64, other: f64) -> f64 {
    let sin = (1.0 - cos * cos).max(0.0).sqrt();
    let tangent = radius * ((1.0 - cos) / (1.0 + cos)).sqrt();
    let contact = if other < tangent {
        // the other face's end, in the carried plane and over it: the faces open by 180° less the
        // angle between their normals
        let (x, rise) = (-other * cos, other * sin);
        let below = radius - rise;
        x + (radius * radius - below * below).max(0.0).sqrt()
    } else {
        tangent
    };
    let past = (contact - own).max(0.0);
    past * past / (radius + (radius * radius - past * past).max(0.0).sqrt())
}

/// A straight concave edge between two flat faces that hold its direction.
struct FlatSides {
    /// The edge's ends.
    ends: [crate::topology::VertexId; 2],
    /// The point of the first.
    origin: Point3,
    /// The unit direction to the second.
    along: Vec3,
    /// The edge's length.
    length: f64,
    /// How far apart two points may lie to be one here.
    tol: f64,
    /// The faces, each with its outward unit normal.
    sides: [(FaceId, Vec3); 2],
    /// The cosine between the two normals.
    cos: f64,
}

impl FlatSides {
    /// The edge's direction, the unit direction in `own` away from the edge, on the side `other` looks
    /// to, and `own`'s normal.
    fn frame(&self, own: Vec3, other: Vec3) -> [Vec3; 3] {
        let off = own.cross(self.along);
        let off = if off.dot(other) < 0.0 { -off } else { off };
        [self.along, off, own]
    }
}

/// `e` as [`FlatSides`], for a round of `radius`. `None` where it is no such edge.
fn flat_sides(k: &Kernel, b: &mut Brep, e: EdgeId, radius: f64) -> Result<Option<FlatSides>> {
    let (Some(start), Some(stop)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
        return Ok(None);
    };
    let (origin, to) = (vertex::point(b, start)?, vertex::point(b, stop)?);
    let length = (to - origin).length();
    if !(length > 0.0 && radius > 0.0) {
        return Ok(None);
    }
    let along = (to - origin) * (1.0 / length);
    let Some(u0) = edge::blend_edgeuse(k, b, e)? else {
        return Ok(None);
    };
    let Some(u1) = eu1::radial(b, u0)? else {
        return Ok(None);
    };
    let tol = ((length + radius) * 1e-9).max(1e-9);
    let straight = match edge::curve(b, e)? {
        Some(c) => c.is_linear(k, tol, false)?.linear,
        None => false,
    };
    if !straight || !is_concave_edge(k, b, e)? {
        return Ok(None);
    }
    let t = b.edge(e)?.interval.evaluate(0.5);
    let sides = [outward(k, b, u0, t)?, outward(k, b, u1, t)?];
    let cos = sides[0].1.dot(sides[1].1);
    if cos.abs() > 1.0 - SMOOTH {
        return Ok(None);
    }
    for (face, normal) in sides {
        if plane_normal(k, b, face, tol)?.is_none() || normal.dot(along).abs() > SQUARE {
            return Ok(None);
        }
    }
    Ok(Some(FlatSides {
        ends: [start, stop],
        origin,
        along,
        length,
        tol,
        sides,
        cos,
    }))
}

/// For a round of `radius` of the straight edge `e` between two flat faces that both end before the
/// ball touches them: each face, with the height of the ledge the round leaves at that face's end when
/// it is built with the face carried on ([`carried_faces`]) and cut off there. The ball needs both ends
/// then. With one face carried on it rests on the other's end alone, and stands over the first one's
/// by a hair or by a lot: that height tells which face to carry on, and whether either will do
/// (tangency-labs/solidcraft#43591).
///
/// Empty where the ball does not need both ends, and where it is not known: a face that is not flat, or
/// that ends otherwise than in one straight sharp edge across from the middle of `e`. The height is the
/// greatest along the part of `e` beside both ends.
///
/// # Errors
/// Those of the topology, curve and surface queries.
pub fn ledges_past_both_ends(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    radius: f64,
) -> Result<Vec<(FaceId, f64)>> {
    let Some(flat) = flat_sides(k, b, e, radius)? else {
        return Ok(Vec::new());
    };
    let FlatSides {
        origin,
        length,
        tol,
        sides,
        cos,
        ..
    } = flat;
    let mut ends = Vec::new();
    for ((face, normal), other) in [(sides[0], sides[1].1), (sides[1], sides[0].1)] {
        let frame = flat.frame(normal, other);
        let Some(end) = sharp_end(k, b, (face, e), origin, frame, 0.5 * length, tol)? else {
            return Ok(Vec::new());
        };
        ends.push(end.at);
    }
    let [first, second] = ends.as_slice() else {
        return Ok(Vec::new());
    };
    // how far the end lies from the edge's line, `x` along it
    let far = |[a, b]: &[[f64; 2]; 2], x: f64| a[1] + (b[1] - a[1]) * ((x - a[0]) / (b[0] - a[0]));
    let low = |[a, b]: &[[f64; 2]; 2]| a[0].min(b[0]);
    let high = |[a, b]: &[[f64; 2]; 2]| a[0].max(b[0]);
    let from = low(first).max(low(second)).max(0.0);
    let to = high(first).min(high(second)).min(length);
    let tangent = radius * ((1.0 - cos) / (1.0 + cos)).sqrt();
    let mut both = false;
    let mut ledges = [0.0_f64; 2];
    for x in [from, 0.5 * (from + to), to] {
        let (own, other) = (far(first, x), far(second, x));
        both |= own < tangent && other < tangent;
        ledges[0] = ledges[0].max(ledge_of_ball(radius, cos, own, other));
        ledges[1] = ledges[1].max(ledge_of_ball(radius, cos, other, own));
    }
    if !both {
        return Ok(Vec::new());
    }
    Ok(vec![(sides[0].0, ledges[0]), (sides[1].0, ledges[1])])
}

/// How far the volume a round adds may be from the one worked out for it ([`EndRound::is_added`]), as a
/// share of that one and of the body's: the first for the round's own measure, the second for the
/// rounding in the two bodies' measures. Every face the round leaves alone gives both the same, so
/// their difference is off by about the last bit of the body's volume, and this is some fifty times
/// that. A share fit for the measure itself would let a round on a large body bury what stands in it.
const SAME_VOLUME: [f64; 2] = [1e-6, 1e-14];

/// The round of a straight concave edge whose ball touches one of its flat faces and rolls on the
/// straight sharp edge the other one ends in, as the prism it adds.
///
/// Its section, in the frame (`x`, `y`) from the edge: from the edge along the first face to the
/// contact `(contact, 0)`, round the ball's circle about `(contact, radius)`, clockwise by `turn`, to
/// the sharp edge `end`, and back along the second face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndRound {
    /// The edge's start vertex.
    pub origin: Point3,
    /// The unit direction in the face the ball touches, away from the edge.
    pub x: Vec3,
    /// That face's outward unit normal.
    pub y: Vec3,
    /// From where to where along `x` × `y` the edge runs from `origin`.
    pub run: [f64; 2],
    /// How far from the edge the ball touches the face.
    pub contact: f64,
    /// The sharp edge the ball rolls on.
    pub end: [f64; 2],
    /// The ball's radius.
    pub radius: f64,
    /// How far the ball's circle turns between the two (radians).
    pub turn: f64,
}

impl EndRound {
    /// The volume the round adds.
    ///
    /// The section is the quadrilateral of the edge `O`, the contact `F = (c, 0)`, the centre
    /// `C = (c, r)` and the sharp edge `T = (a, h)`, less the ball's sector `F C T`. By the shoelace
    /// formula the first is `(c r + c h - a r) / 2`; the second is `r² turn / 2`.
    #[must_use]
    pub fn volume(&self) -> f64 {
        let ([a, h], c, r) = (self.end, self.contact, self.radius);
        let section = 0.5 * (c * h + (c - a) * r - r * r * self.turn);
        section * (self.run[1] - self.run[0])
    }

    /// The ball's arc in the section as its start angle about the centre and its turn: from the
    /// contact, straight under the centre, clockwise to the sharp edge.
    #[must_use]
    pub fn arc(&self) -> [f64; 2] {
        [-0.5 * PI, -self.turn]
    }

    /// Whether a body that held `before` and now holds `after` has got this round and nothing else
    /// ([`Self::volume`], within [`SAME_VOLUME`]).
    #[must_use]
    pub fn is_added(&self, before: f64, after: f64) -> bool {
        let want = self.volume();
        let near = SAME_VOLUME[0] * want + SAME_VOLUME[1] * before.abs();
        (after - before - want).abs() <= near
    }
}

/// A flat face of an edge that ends, in a straight sharp edge, before a round's ball touches it
/// anywhere ([`past_sharp_ends`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PastEnd {
    /// The face.
    pub face: FaceId,
    /// How high the ledge is, at the least, that the round leaves along that end when it is built with
    /// the face carried on and cut off there, the ball touching the other face.
    pub ledge: f64,
    /// Whether the ball needs the ends of both faces ([`ledges_past_both_ends`]), or the other face isn't
    /// seen to reach the ball's contact beside the edge: the ball may then rest on that one's end, and
    /// touch this face nearer than it would otherwise.
    pub both: bool,
    /// The round that rolls on that end and touches the other face, where it is certain that this is
    /// the round asked for ([`end_round`]).
    pub round: Option<EndRound>,
}

/// The flat faces of the straight concave edge `e` that a round of `radius` leaves altogether: beside
/// `e`, the ball would touch the face's plane further from the edge than any point of the face lies, and
/// the furthest edge the face has across from the middle of `e` is straight and sharp. The round's rail
/// is then nowhere on that face, so a round built with the face carried on and cut off at its end is not
/// the one asked for: it stands over that end by a ledge. The ball rolls on the end itself
/// (tangency-labs/solidcraft#41855). A hole or a pin nearer than that end changes nothing here, nor does
/// what the face does past the ends of `e`.
///
/// Proved on the face's boundary, not sampled: an edge beside `e` that is neither straight nor held in a
/// certain box ([`crate::curve::curve::Curve::certified_bounding_box`]) leaves the face out. So does an
/// end that is curved, and a face that runs on smoothly into one the rail may lie on.
///
/// # Errors
/// Those of the topology, curve and surface queries.
pub fn past_sharp_ends(k: &Kernel, b: &mut Brep, e: EdgeId, radius: f64) -> Result<Vec<PastEnd>> {
    let Some(flat) = flat_sides(k, b, e, radius)? else {
        return Ok(Vec::new());
    };
    let (origin, length, tol) = (flat.origin, flat.length, flat.tol);
    let tangent = radius * ((1.0 - flat.cos) / (1.0 + flat.cos)).sqrt();
    let need_both = !ledges_past_both_ends(k, b, e, radius)?.is_empty();
    let [first, second] = flat.sides;
    let mut out = Vec::new();
    for (own, other) in [(first, second), (second, first)] {
        let frame = flat.frame(own.1, other.1);
        let [along, off, _] = frame;
        let middle = 0.5 * length;
        let end = furthest_sharp_end(k, b, (own.0, e), origin, frame, middle, tol)?;
        let Some(end) = end else {
            continue;
        };
        let mut far = Some(0.0_f64);
        for rim in face_p4::edges(b, own.0, None, false, None)? {
            let hull = rim_hull(k, b, rim, origin, [along, off], tol)?;
            // (a rim that lies elsewhere along the edge's line says nothing of the face beside it)
            far = far.zip(hull).map(|(far, hull)| {
                let here = hull.furthest(tol, length - tol);
                here.map_or(far, |here| far.max(here))
            });
        }
        let Some(far) = far else {
            continue;
        };
        // (the other face, taken as endless, holds the ball)
        let ledge = ledge_of_ball(radius, flat.cos, far, f64::INFINITY);
        if ledge <= 0.0 || runs_on_to(k, b, (own.0, e), origin, frame, [length, tangent], tol)? {
            continue;
        }
        let [_, across, _] = flat.frame(other.1, own.1);
        let held = reaches(
            k,
            b,
            other.0,
            origin,
            [along, across],
            [length, tangent],
            tol,
        )?;
        out.push(PastEnd {
            face: own.0,
            ledge,
            both: need_both || !held,
            round: end_round(k, b, e, &flat, (own, other), &end, radius)?,
        });
    }
    Ok(out)
}

/// What is certain to hold an edge, seen in a flat face's frame.
enum RimHull {
    /// The straight line between two points.
    Line([[f64; 2]; 2]),
    /// The rectangle between its least and its greatest coordinates.
    Box([[f64; 2]; 2]),
}

impl RimHull {
    /// The greatest second coordinate where the first lies from `low` to `high`. `None` where it never
    /// does.
    fn furthest(&self, low: f64, high: f64) -> Option<f64> {
        match *self {
            Self::Box([[u0, _], [u1, most]]) => (u0 <= high && u1 >= low).then_some(most),
            Self::Line([[u0, v0], [u1, v1]]) => {
                if u0.max(u1) < low || u0.min(u1) > high {
                    return None;
                }
                let d = u1 - u0;
                if d == 0.0 {
                    return Some(v0.max(v1));
                }
                // where the line comes into the band and leaves it, as shares of its length
                let at = |u: f64| v0 + (v1 - v0) * ((u - u0) / d).clamp(0.0, 1.0);
                Some(at(low).max(at(high)))
            }
        }
    }

    /// Whether some of it may lie inside the rectangle from `low` to `high`, its sides left out.
    fn enters(&self, low: [f64; 2], high: [f64; 2]) -> bool {
        match *self {
            Self::Box([least, most]) => {
                let apart = |i: [f64; 4]| i[1] <= i[2] || i[0] >= i[3];
                let ([u0, v0], [u1, v1]) = (least, most);
                !apart([u0, u1, low[0], high[0]]) && !apart([v0, v1, low[1], high[1]])
            }
            Self::Line([from, to]) => {
                // the part of the line between each pair of sides, as shares of its length
                let (mut first, mut last) = (0.0_f64, 1.0_f64);
                let sides = low.into_iter().zip(high);
                for ((p, q), (low, high)) in from.into_iter().zip(to).zip(sides) {
                    let d = q - p;
                    if d == 0.0 {
                        if p <= low || p >= high {
                            return false;
                        }
                        continue;
                    }
                    let (a, c) = ((low - p) / d, (high - p) / d);
                    first = first.max(a.min(c));
                    last = last.min(a.max(c));
                }
                first < last
            }
        }
    }
}

/// The edge `rim` along the two directions `[along, off]` from `origin`. `None` where nothing is certain
/// to hold it.
fn rim_hull(
    k: &Kernel,
    b: &Brep,
    rim: EdgeId,
    origin: Point3,
    [along, off]: [Vec3; 2],
    tol: f64,
) -> Result<Option<RimHull>> {
    let Some(curve) = edge::curve(b, rim)? else {
        return Ok(None);
    };
    let interval = b.edge(rim)?.interval;
    let seen = |p: Point3| {
        let d = p - origin;
        [d.dot(along), d.dot(off)]
    };
    if curve.is_linear(k, tol, false)?.linear {
        return Ok(Some(RimHull::Line([
            seen(curve.evaluate_point(k, interval.min())?),
            seen(curve.evaluate_point(k, interval.max())?),
        ])));
    }
    Ok(curve.certified_bounding_box(k, &interval)?.map(|held| {
        let (mut least, mut most) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for [u, v] in held.corners().map(seen) {
            least = [least[0].min(u), least[1].min(v)];
            most = [most[0].max(u), most[1].max(v)];
        }
        RimHull::Box([least, most])
    }))
}

/// Whether the flat face `face` of the edge `e`, with the faces it runs on into in its own plane
/// ([`in_plane_from`]), holds the whole rectangle that lies beside `e`, `length` along it and `width` off
/// it: `e` is one side of that, and no edge where they end runs inside.
fn holds_beside(
    k: &Kernel,
    b: &mut Brep,
    (face, e): (FaceId, EdgeId),
    origin: Point3,
    [along, off, normal]: [Vec3; 3],
    [length, width]: [f64; 2],
    tol: f64,
) -> Result<bool> {
    let faces = in_plane_from(k, b, face, origin, normal)?;
    for &piece in &faces {
        for rim in face_p4::edges(b, piece, None, false, None)? {
            // (between two of the faces nothing ends)
            let between = edge::faces(b, rim, None)?;
            if rim == e || between.iter().all(|f| faces.contains(f)) {
                continue;
            }
            let hull = rim_hull(k, b, rim, origin, [along, off], tol)?;
            if hull.is_none_or(|hull| hull.enters([tol, tol], [length - tol, width - tol])) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The round of `radius` of the edge `e` between `own`, which ends in the sharp edge `end`, and `other`,
/// its ball touching `other` and rolling on that end. `None` unless all of this is certain:
///
/// - at each end of `e` a face square to it ends the round, for both faces;
/// - the sharp end runs along `e` past both its ends, and `own` is whole up to it;
/// - `other` is whole up to the ball's contact;
/// - the ball passes the end where it would still have to come down on `own`: its centre's foot on `own`'s
///   plane lies past the end, so that the circle meets `own` in the end alone;
/// - the face beyond the end is flat, falls away from `own` there, and the ball does not reach it: the
///   direction from the end to the centre has no part along the way into that face.
///
/// With the frame `x`, `y` of [`EndRound`] and the end at `(a, h)`, the ball touches `y = 0` and passes
/// the end: its centre is `(a + s, radius)` with `s² = radius² - (radius - h)² = h (2 radius - h)`.
fn end_round(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    flat: &FlatSides,
    (own, other): ((FaceId, Vec3), (FaceId, Vec3)),
    end: &SharpEnd,
    radius: f64,
) -> Result<Option<EndRound>> {
    let (origin, length, tol) = (flat.origin, flat.length, flat.tol);
    let (own_frame, other_frame) = (flat.frame(own.1, other.1), flat.frame(other.1, own.1));
    for frame in [own_frame, other_frame] {
        for v in flat.ends {
            let trace = end_trace(k, b, v, [own.0, other.0], frame, tol)?;
            if trace.is_none_or(|trace| trace.abs() > SQUARE) {
                return Ok(None);
            }
        }
    }
    let [along, off, normal] = own_frame;
    let [_, x, y] = other_frame;
    let [[from, near], [to, far]] = end.at;
    if (near - far).abs() > tol || from.min(to) > tol || from.max(to) < length - tol {
        return Ok(None);
    }
    let high = 0.5 * (near + far);
    let top = off * high;
    let (a, h) = (top.dot(x), top.dot(y));
    if !(h > tol && h < 2.0 * radius) {
        return Ok(None);
    }
    let contact = a + (h * (2.0 * radius - h)).sqrt();
    let centre = x * contact + y * radius;
    if contact <= tol || centre.dot(off) < high {
        return Ok(None);
    }
    let Some((beyond, turned)) = end.beyond else {
        return Ok(None);
    };
    if plane_normal(k, b, beyond, tol)?.is_none() || turned.dot(along).abs() > SQUARE {
        return Ok(None);
    }
    // The end's direction runs one way round `own` and the other way round the face beyond, so with
    // `-off` leading into `own` from the end, `off (n · turned) - n (off · turned)` leads into the other.
    let falls = turned.dot(off);
    let into_beyond = off * turned.dot(normal) - normal * falls;
    if falls <= 0.0 || (centre - top).dot(into_beyond) > tol {
        return Ok(None);
    }
    if !holds_beside(k, b, (own.0, e), origin, own_frame, [length, high], tol)?
        || !holds_beside(
            k,
            b,
            (other.0, e),
            origin,
            other_frame,
            [length, contact],
            tol,
        )?
    {
        return Ok(None);
    }
    let run = if x.cross(y).dot(along) > 0.0 {
        [0.0, length]
    } else {
        [-length, 0.0]
    };
    Ok(Some(EndRound {
        origin,
        x,
        y,
        run,
        contact,
        end: [a, h],
        radius,
        turn: crate::math::det::acos(((radius - h) / radius).clamp(-1.0, 1.0)),
    }))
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

    /// The walls of a bent pocket carried on: each side moves out by its own lean for each unit up, and
    /// the corners with them, the inside one too. By hand at the height 4 (carried on a hundredth past
    /// it to 4.04), and as far under the face. A round corner stays round about its own middle.
    #[test]
    fn a_bent_mouth_moves_out_by_the_lean_of_each_of_its_walls() {
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line {
            a: Point2::new(a.0, a.1),
            b: Point2::new(b.0, b.1),
        };
        let bent = [
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 5.0),
            (4.0, 5.0),
            (4.0, 9.0),
            (0.0, 9.0),
        ];
        let sides = |pts: &[(f64, f64)]| -> Vec<Seg2> {
            let next = pts.iter().skip(1).chain(pts.first());
            pts.iter().zip(next).map(|(&a, &b)| line(a, b)).collect()
        };
        let mouth = LeaningMouth {
            sides: sides(&bent),
            leans: vec![0.25, 0.0, 0.5, 0.25, 0.0, -0.25],
        };
        let k = Kernel::default();
        let ends = |mouth: &LeaningMouth| mouth.ends(&k, 4.0, 1e-9).unwrap();
        let found = ends(&mouth).unwrap();
        for (up, region) in found {
            let q = 0.25 * up;
            let by_hand = [
                (q, -q),
                (10.0, -q),
                (10.0, 5.0 + 2.0 * q),
                (4.0 + q, 5.0 + 2.0 * q),
                (4.0 + q, 9.0),
                (q, 9.0),
            ];
            assert_eq!(region.outer.segs.len(), 6);
            for (seg, want) in region.outer.segs.iter().zip(by_hand) {
                let at = seg.start();
                assert!(
                    (at.x - want.0).abs() < 1e-12 && (at.y - want.1).abs() < 1e-12,
                    "{up}: {at:?} for {want:?}"
                );
            }
            assert!((up - 4.04).abs().min((up + 0.04).abs()) < 1e-12, "{up}");
        }
        // a wall that is gone before the top: the side 4 long between two that lean in by half
        let closing = LeaningMouth {
            sides: sides(&bent),
            leans: vec![0.0, 0.0, 0.0, -0.5, 0.0, -0.5],
        };
        assert!(ends(&closing).is_none());
        // a round corner of 1 between two sides, all leaning out by a quarter
        let rounded = |lean: f64| LeaningMouth {
            sides: vec![
                line((0.0, 0.0), (9.0, 0.0)),
                Seg2::Arc {
                    center: Point2::new(9.0, 1.0),
                    radius: 1.0,
                    start: -0.5 * PI,
                    sweep: 0.5 * PI,
                },
                line((10.0, 1.0), (10.0, 6.0)),
                line((10.0, 6.0), (0.0, 6.0)),
                line((0.0, 6.0), (0.0, 0.0)),
            ],
            leans: vec![0.25, lean, 0.25, 0.25, 0.25],
        };
        let [_, (up, top)] = ends(&rounded(0.25)).unwrap();
        let r = 1.0 + 0.25 * up;
        // the square block of the corner less its quarter circle
        let by_hand = (10.0 + 0.5 * up) * (6.0 + 0.5 * up) - r * r * (1.0 - PI / 4.0);
        let area = top.outer.signed_area().unwrap().value;
        assert!((area - by_hand).abs() < 1e-12, "{area} for {by_hand}");
        // one that leans otherwise than the flat walls beside it meets them in no straight line
        assert!(ends(&rounded(0.1)).is_none());
        // a small corner that is gone 0.02 under the face, and one gone 0.02 over the top: carried on
        // half as far
        let small = |radius: f64, lean: f64| {
            let mut mouth = rounded(lean);
            let at = [
                (0.0, 0.0),
                (10.0 - radius, 0.0),
                (10.0, radius),
                (10.0, 6.0),
            ];
            mouth.sides[0] = line(at[0], at[1]);
            mouth.sides[1] = Seg2::Arc {
                center: Point2::new(10.0 - radius, radius),
                radius,
                start: -0.5 * PI,
                sweep: 0.5 * PI,
            };
            mouth.sides[2] = line(at[2], at[3]);
            mouth.leans = vec![lean; 5];
            ends(&mouth).map(|ends| ends.map(|(up, _)| up))
        };
        let near = |a: Option<[f64; 2]>, b: [f64; 2]| {
            a.is_some_and(|a| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() < 1e-12)
        };
        assert!(near(small(0.005, 0.25), [-0.01, 4.04]));
        assert!(near(small(1.005, -0.25), [-0.04, 4.01]));
        assert!(small(0.995, -0.25).is_none());
        // a tongue of the outline that passes another one between the two heights, clear of it at both
        let bars = [
            (0.0, 0.0),
            (20.0, 0.0),
            (20.0, 30.0),
            (16.0, 30.0),
            (16.0, 10.0),
            (10.0, 10.0),
            (10.0, 8.0),
            (18.0, 8.0),
            (18.0, 2.0),
            (2.0, 2.0),
            (2.0, 5.0),
            (8.0, 5.0),
            (8.0, 7.0),
            (0.0, 7.0),
        ];
        let passing = LeaningMouth {
            sides: sides(&bars),
            leans: vec![0., 0., 0., 0., 0., 0., 0., 0., 0., 0., -1.5, 1.0, 1.5, 0.],
        };
        assert!(ends(&passing).is_none());
    }

    /// The ledge at each face's end of an L's inner edge, by hand: the ball of 25 rests on the end of
    /// the face not carried on, `(r² - (r - o)²)^½` along the carried one.
    #[test]
    fn the_ledge_is_measured_at_the_end_of_the_face_carried_on() {
        let mut k = Kernel::default();
        let l = |k: &mut Kernel, high: f64, wide: f64| {
            let (w, h) = (30.0 + wide, 30.0 + high);
            let pts = [
                (0.0, 0.0),
                (w, 0.0),
                (w, 30.0),
                (30.0, 30.0),
                (30.0, h),
                (0.0, h),
            ];
            prism(k, &pts, 60.0)
        };
        let foot = Point3::new(30.0, 30.0, 30.0);
        let (high, wide) = (24.999_813_3, 24.909_003_5);
        let mut b = l(&mut k, high, wide);
        let e = edge_at(&k, &b, foot);
        let found = ledges_past_both_ends(&k, &mut b, e, 25.0).unwrap();
        assert_eq!(found.len(), 2);
        for (face, ledge) in found {
            let normal = face_normal_at(&k, &b, face, foot, 1e-2).unwrap().unwrap();
            let (own, other) = if normal.x > 0.5 {
                (high, wide)
            } else {
                (wide, high)
            };
            let past = (625.0_f64 - (25.0 - other) * (25.0 - other)).sqrt() - own;
            let by_hand = past * past / 50.0;
            assert!(
                (ledge - by_hand).abs() < 1e-3 * by_hand + 1e-13,
                "{ledge} {by_hand}"
            );
            assert_eq!(ledge < 1e-7, normal.x > 0.5, "{ledge}");
        }
        // the ball touches one face, or both: nothing to choose
        for (high, wide) in [(25.5, 24.9), (24.9, 25.5), (26.0, 26.0)] {
            let mut b = l(&mut k, high, wide);
            let e = edge_at(&k, &b, foot);
            let found = ledges_past_both_ends(&k, &mut b, e, 25.0).unwrap();
            assert!(found.is_empty(), "{high} {wide}: {found:?}");
        }
    }

    /// A wall that leans 2 over the floor and ends 3.5 up in a wedge, 8 degrees thin or 90 thick, its
    /// foot along z. A ball of 5 touches the floor and passes the top edge `(2, 3.5)`: its centre is 5
    /// up and `(5² - 1.5²)^½ = 4.769696` on from that edge. The faces open by `atan(3.5 / 2)`, so the
    /// largest ball the wall takes has a radius of `|(2, 3.5)| tan(half of that) = 2.339`.
    #[test]
    fn a_wall_too_low_for_the_ball_gives_the_round_on_its_top_edge() {
        let mut k = Kernel::default();
        let foot = Point3::new(0.0, 0.0, 10.0);
        let slope = crate::math::det::atan2(3.5, 2.0);
        for (wedge, floor, mirrored) in [
            (8.0_f64, 12.0, false),
            (8.0, 12.0, true),
            (90.0, 12.0, false),
            (8.0, 6.7, false), // less than the contact, 6.7697
        ] {
            let back = slope - wedge.to_radians();
            let low = 3.5 - 12.0 * crate::math::det::tan(back);
            let mut pts = vec![
                (-10.0, low),
                (-10.0, -30.0),
                (floor, -30.0),
                (floor, 0.0),
                (0.0, 0.0),
                (2.0, 3.5),
            ];
            if mirrored {
                pts = pts.iter().rev().map(|&(x, y)| (-x, y)).collect();
            }
            let mut b = prism(&mut k, &pts, 20.0);
            let e = edge_at(&k, &b, foot);
            let fits = past_sharp_ends(&k, &mut b, e, 2.33).unwrap();
            assert!(fits.is_empty(), "{wedge}: {fits:?}");
            let found = past_sharp_ends(&k, &mut b, e, 5.0).unwrap();
            if floor < 7.0 {
                // the ball would need the ends of both faces
                assert!(found.iter().all(|p| p.both && p.round.is_none()));
                assert_eq!(found.len(), 2);
                continue;
            }
            let [past] = found.as_slice() else {
                panic!("{wedge}: {found:?}");
            };
            let round = past.round.unwrap();
            assert!(!past.both && past.ledge > 1.0, "{wedge}: {past:?}");
            assert!((round.contact - 6.769_696_007).abs() < 1e-8, "{round:?}");
            assert!((round.end[0] - 2.0).abs() < 1e-9, "{round:?}");
            assert!((round.end[1] - 3.5).abs() < 1e-9, "{round:?}");
            // ((2 + s) 3.5 + 5 s - 25 acos(1.5 / 5)) / 2 along 20, s = 4.769696
            assert!((round.volume() - 158.898_242_407).abs() < 1e-6, "{round:?}");
        }
    }

    /// A wall 4 high beside an edge 20 long, and 8 high further along: beside the edge it is 4, whichever
    /// way its rims run. A line that climbs from 0 to 10 over 20 is at 6 where the band ends at 12. A rim
    /// in a box counts with the box's top wherever it may lie in the band.
    #[test]
    fn a_face_is_as_far_as_its_rims_beside_the_edge() {
        let rims = [
            [[0.0, 0.0], [0.0, 4.0]],
            [[0.0, 4.0], [20.0, 4.0]],
            [[20.0, 4.0], [20.0, 8.0]],
            [[30.0, 8.0], [20.0, 8.0]],
        ];
        let far = |low: f64, high: f64| {
            rims.iter()
                .filter_map(|rim| furthest_between(rim, low, high))
                .reduce(f64::max)
        };
        assert_eq!(far(1e-9, 20.0 - 1e-9), Some(4.0));
        assert_eq!(far(1e-9, 25.0), Some(8.0));
        assert_eq!(far(31.0, 40.0), None);
        assert_eq!(
            furthest_between(&[[0.0, 0.0], [20.0, 10.0]], 2.0, 12.0),
            Some(6.0)
        );
        assert_eq!(
            furthest_between(&[[20.0, 10.0], [0.0, 0.0]], 2.0, 12.0),
            Some(6.0)
        );
        let held = RimHull::Box([[5.0, 1.0], [9.0, 3.0]]);
        assert_eq!(held.furthest(8.0, 12.0), Some(3.0));
        assert_eq!(held.furthest(9.5, 12.0), None);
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
            high: 5.0,
            other_side: -1.0,
            other: None,
            other_turns: None,
            fills_past: false,
            on_planes: false,
            squared: false,
            turn: None,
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

    /// An end that leans in over the face, on the side it lies, is made square to the edge; one that
    /// leans out keeps its trace, and with neither leaning in there is nothing to make square. The
    /// face lies toward `across` with `off` 1 (a start's trace running along the edge there leans
    /// in, an end's leans out) and away from it with -1, where the two are the other way about.
    #[test]
    fn an_end_that_leans_in_over_the_face_is_made_square() {
        assert_eq!(squared([1.0, 0.0], 1.0), Some([0.0, 0.0]));
        assert_eq!(squared([0.0, -0.5], 1.0), Some([0.0, 0.0]));
        assert_eq!(squared([1.0, 0.5], 1.0), Some([0.0, 0.5]));
        assert_eq!(squared([-1.0, -0.5], 1.0), Some([-1.0, 0.0]));
        assert_eq!(squared([-1.0, 0.5], 1.0), None);
        assert_eq!(squared([0.0, 0.0], 1.0), None);
        assert_eq!(squared([-1.0, 0.5], -1.0), Some([0.0, 0.0]));
        assert_eq!(squared([1.0, -0.5], -1.0), None);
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

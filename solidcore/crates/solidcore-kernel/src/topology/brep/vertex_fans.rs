//! Splitting a vertex where the body touches itself into one vertex per fan of faces,
//! and joining such vertices again (the fork's `SplitVertexByFans` / `JoinVertexFans`).
//!
//! Upstream: the fork tangency-labs/smlib `4ecfbab` (`source/SMLib/src/SmBrep.cpp`,
//! `source/SMLib/inc/SmBrep.h`); not in SMLib at the pin.
//!
//! | Rust | Upstream (fork) |
//! |------|-----------------|
//! | [`split_vertex_by_fans`] | `SmBrep::SplitVertexByFans` |
//! | [`join_vertex_fans`] | `SmBrep::JoinVertexFans` |
//! | [`split_pinched_loops`] | none (not in the fork) |
//! | [`split_moved_face_pinches`] | none (not in the fork) |
//! | [`split_kept_face_pinches`] | none (not in the fork) |
//! | [`split_pinched_faces`] | none (not in the fork) |
//!
//! Deviations: the new vertices come back as a `Vec` rather than an out-array. A fan is
//! a `BTreeSet` of edge ids where the fork has a `std::set` of edge pointers; only
//! membership is read, so the order does not reach a result. The new vertex record is
//! built with its point and tolerance and appended to the vertex list as the fork's
//! `new`, `SetPoint`, `SetTolerance(.., FALSE, FALSE)` and `PostInsert` do; no editing
//! notification is sent for it (the fork's vertex is not on the B-rep's lists when it is
//! given its point), and none for the joined vertex's deletion, which the fork deletes
//! directly. Behaviour belongs to callers: on its own neither function is reached by an
//! upstream path; the fillet executive calls them (WR-665). No recursion; each fan walk is bounded
//! by the vertex's use count, as the fork's. [`split_pinched_loops`] is solidcore's own (not in
//! the fork): a face loop through one vertex twice cut there into two loops, so that the vertex
//! comes apart into one per fan; the cuts on a face are bounded by its edge uses.
//! [`split_moved_face_pinches`] is too (solidcraft#18301): the same for a local operation's
//! moved faces, the move read at each vertex, and also where two loops of one face share a
//! vertex; each face's touches are bounded by its edge uses. [`split_kept_face_pinches`] does the
//! same on the faces that keep their surfaces, where a moved face beside the touch takes one
//! side's corner off the vertex and leaves the other's on it. [`split_pinched_faces`] is the
//! boolean's (solidcraft#39636): a face whose loop bounds two lobes that meet at one vertex on
//! the other body's boundary, made two faces.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::topology::TopologyFailure;
use crate::error::{Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::topology::edge::NotifyEnv;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{
    vertex, vertexuse, Brep, EdgeId, EdgeuseId, EdgeuseOwner, FaceId, FaceuseId, Loop, LoopId,
    Loopuse, LoopuseId, LoopuseStart, Vertex, VertexId, VertexuseId,
};

const OP_SPLIT: &str = "topology::brep::vertex_fans::split_vertex_by_fans";
const OP_JOIN: &str = "topology::brep::vertex_fans::join_vertex_fans";
const OP_PINCH: &str = "topology::brep::vertex_fans::split_pinched_loops";

/// `pVertex->Remove(pVU)`.
fn remove_vertexuse(b: &mut Brep, v: VertexId, vu: VertexuseId, op: &'static str) -> Result<()> {
    if b.vertexuse(vu)?.vertex != Some(v) {
        return Err(SolidError::topology(
            op,
            TopologyFailure::Defect {
                why: "the vertex use to move is not on the vertex, though it is read from the \
                      vertex's uses",
            },
        ));
    }
    let index = b
        .vertex(v)?
        .vertexuses
        .iter()
        .position(|&id| id == vu)
        .ok_or_else(|| {
            SolidError::topology(
                op,
                TopologyFailure::Defect {
                    why: "the vertex use is not in its vertex's uses, though it names that vertex",
                },
            )
        })?;
    b.vertex_mut(v)?.vertexuses.remove(index);
    b.vertexuse_mut(vu)?.vertex = None;
    Ok(())
}

/// `pVertex->PostInsert(pVU)`.
fn post_insert_vertexuse(
    b: &mut Brep,
    v: VertexId,
    vu: VertexuseId,
    op: &'static str,
) -> Result<()> {
    b.vertex(v)?;
    if b.vertexuse(vu)?.vertex.is_some() {
        return Err(SolidError::topology(
            op,
            TopologyFailure::Defect {
                why: "the vertex use to insert is already on a vertex, though it was just taken \
                      off its own",
            },
        ));
    }
    b.vertex_mut(v)?.vertexuses.push(vu);
    b.vertexuse_mut(vu)?.vertex = Some(v);
    Ok(())
}

/// `SmBrep::SplitVertexByFans` (the fork's, tangency-labs/smlib `4ecfbab`): a vertex
/// where the body touches itself (its edge uses form several fans, each a cone of faces
/// round the vertex sharing no edge with the others) split into one vertex per fan, all
/// at its point. The vertex keeps the fan of its first vertex use; the vertex uses of
/// each other fan move to a new vertex, returned in fan order. A vertex with one fan, a
/// vertex use not on a loop's edge use (a wire, a vertex loop or shell), or fans sharing
/// an edge is left as it is (no new vertices).
///
/// # Errors
///
/// `SM_ERR` (a [`TopologyFailure`](crate::error::topology::TopologyFailure)) when a fan walk takes more steps than the vertex
/// has uses; [`SolidError::null_pointer`] for an edge use without loop neighbour,
/// radial or edge; [`SolidError::NotFound`] for a dangling id.
pub fn split_vertex_by_fans(b: &mut Brep, v: VertexId) -> Result<Vec<VertexId>> {
    let null = || {
        Failure::new(
            OP_SPLIT,
            TopologyFailure::Defect {
                why: "a loop edge use has no loop neighbour, radial or edge, though the kernel \
                      links every loop edge use to them",
            },
        )
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
    };
    let uses = vertex::vertexuses(b, v)?;
    let mut starts = Vec::new();
    for &vu in &uses {
        if vertexuse::vertexuse_type(b, vu)? != vertexuse::EDGEUSE_TYPE {
            return Ok(Vec::new());
        }
        let Some(eu) = vertexuse::edgeuse(b, vu)? else {
            return Ok(Vec::new());
        };
        if !eu1::is_loop_edgeuse(b, eu)? {
            return Ok(Vec::new());
        }
        starts.push(eu);
    }

    // the fans, as the edges each one's faces meet at the vertex
    let mut fans: Vec<BTreeSet<EdgeId>> = Vec::new();
    let mut fan_of: BTreeMap<EdgeId, usize> = BTreeMap::new();
    for &start in &starts {
        let start_edge = eu1::edge(b, start)?.ok_or_else(null)?;
        if fan_of.contains_key(&start_edge) {
            continue;
        }
        let mut fan = BTreeSet::new();
        let mut eu = start;
        let mut steps = 0usize;
        loop {
            // every step takes two vertex uses' edges: a fan is no longer than the
            // vertex's uses
            if steps > uses.len() {
                return Err(SolidError::topology(
                    OP_SPLIT,
                    TopologyFailure::Defect {
                        why: "a fan walk takes more steps than the vertex has uses, though each \
                              step passes two of its uses",
                    },
                ));
            }
            // the edge use before, ending at the vertex
            let incoming = eu1::cw_edgeuse(b, eu)?.ok_or_else(null)?;
            fan.insert(eu1::edge(b, eu)?.ok_or_else(null)?);
            fan.insert(eu1::edge(b, incoming)?.ok_or_else(null)?);
            // the next face's edge use from the vertex
            eu = eu1::radial(b, incoming)?.ok_or_else(null)?;
            if eu == start {
                break;
            }
            steps += 1;
        }
        if fan.iter().any(|edge| fan_of.contains_key(edge)) {
            // fans sharing an edge: not a vertex the body touches itself at
            return Ok(Vec::new());
        }
        for &edge in &fan {
            fan_of.insert(edge, fans.len());
        }
        fans.push(fan);
    }

    // every fan but the first on a vertex of its own
    let (point, tolerance) = {
        let record = b.vertex(v)?;
        (record.point, record.tolerance)
    };
    let mut made = Vec::new();
    for f in 1..fans.len() {
        let new = b.add_vertex_record(Vertex {
            point,
            ..Vertex::default()
        })?;
        vertex::set_tolerance(b, new, tolerance, false, false)?;
        for (&vu, &eu) in uses.iter().zip(&starts) {
            let edge = eu1::edge(b, eu)?.ok_or_else(null)?;
            // `sFanOf[edge]` (a missing key reads as fan 0)
            if fan_of.get(&edge).copied().unwrap_or(0) != f {
                continue;
            }
            remove_vertexuse(b, v, vu, OP_SPLIT)?;
            post_insert_vertexuse(b, new, vu, OP_SPLIT)?;
        }
        made.push(new);
    }
    Ok(made)
}

/// `SmBrep::JoinVertexFans` (the fork's, tangency-labs/smlib `4ecfbab`): the inverse of
/// [`split_vertex_by_fans`]. `other`'s vertex uses move onto `survivor` and `other` is
/// deleted. The two must be at one point (within the larger of their tolerances) and
/// share no edge.
///
/// # Errors
///
/// `SM_ERR_INVALID_INPUT` (a [`TopologyFailure`](crate::error::topology::TopologyFailure)) for the same vertex twice, a vertex
/// not in `b`, vertices apart or sharing an edge; [`SolidError::NotFound`] for a
/// dangling id.
pub fn join_vertex_fans(b: &mut Brep, survivor: VertexId, other: VertexId) -> Result<()> {
    let invalid = || SolidError::topology(OP_JOIN, TopologyFailure::VerticesNotJoinable);
    if survivor == other || b.vertex(survivor).is_err() || b.vertex(other).is_err() {
        return Err(invalid());
    }
    // smos_Max
    let (a, c) = (
        vertex::tolerance(b, survivor)?,
        vertex::tolerance(b, other)?,
    );
    let tol = if a > c { a } else { c };
    if vertex::point(b, survivor)?.distance(vertex::point(b, other)?) > tol {
        return Err(invalid());
    }
    let edges = vertex::edges(b, survivor, None)?;
    let other_edges = vertex::edges(b, other, None)?;
    if other_edges.iter().any(|edge| edges.contains(edge)) {
        return Err(invalid());
    }
    for vu in vertex::vertexuses(b, other)? {
        remove_vertexuse(b, other, vu, OP_JOIN)?;
        post_insert_vertexuse(b, survivor, vu, OP_JOIN)?;
    }
    b.remove_vertex_record(other)?;
    Ok(())
}

/// (not upstream) Every face loop of `b` that passes through one vertex twice, cut there into
/// two loops, and the vertex split into one vertex per fan ([`split_vertex_by_fans`]), all at
/// its point; the new vertices are returned.
///
/// Such a loop is an outline that touches itself: a pad's corner on the edge of the face it
/// stands on, merged by the boolean into the vertex that splits that edge. Round the vertex the
/// face has two sectors, each between an edge of the outline and an edge of the pad's
/// footprint, and the body's other faces at the vertex lie between them in one fan. Cut, the
/// loop's two passes through the vertex are each joined to themselves: one loop runs on along
/// the outline (its two edges at the vertex now consecutive), the other round the footprint.
/// The fan then comes apart into two that share no edge: the outline's two edges with the face
/// across them, and the footprint's edges with the pad's faces. The body is the same point
/// set, its face's two loops now touching at a point. It is the working copy an offset builds
/// from, where each fan has an offset vertex of its own: the outline's two edges' offsets meet
/// in one point and the footprint's in another.
///
/// A pass through a seam's end (an edge at the vertex used twice in the loop) is no pinch. A
/// cut is made only where its two loops are oriented as the face needs, read from the signed
/// areas of their UV trim curves: from an outer loop one outer and one inner, from an inner
/// loop two inner ones. A pinch whose pieces are two outer loops (two lobes of a face meeting
/// at a point: two faces, not one face with two outer loops; [`split_pinched_faces`]) or whose orientation the UV curves
/// do not decide is left as it is.
///
/// A pinch is cut only where the two sectors' offsets by `distance` meet in two points. The
/// offset of a vertex in a sector is fixed by the normals there of the faces bounding it, so
/// where the faces across the touch on one side have, at the vertex, the normals of those on
/// the other (a cylinder's side tangent to a block's side along the line where its rim's
/// circle touches the block's edge), both sectors' offsets meet in one point and the one
/// vertex stands for them: such a pinch is left as it is. The normals are compared with their
/// proved bounds, against the vertex's tolerance over `|distance|`.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; a [`TopologyFailure::Defect`] for a loop use
/// without mate, face use or vertex uses where the kernel links them, or a mate loop whose
/// edge uses do not run back along the loop's; those of the UV trim curves, of the face
/// normals at the vertex ([`crate::query::api_queries::face_normal_at_vertex`]) and of
/// [`split_vertex_by_fans`].
pub fn split_pinched_loops(k: &Kernel, b: &mut Brep, distance: f64) -> Result<Vec<VertexId>> {
    let mut made = Vec::new();
    for f in crate::topology::brep::p1::faces(b, None)? {
        made.extend(cut_pinches_of_face(
            k,
            b,
            f,
            &mut |_, _, _| Ok(distance),
            &mut |_, _, _, _| Ok(false),
        )?);
    }
    Ok(made)
}

/// The move of a face at one of its vertices, as [`split_moved_face_pinches`] reads it: the
/// kernel, the B-rep and the vertex in, the distance from the vertex to the face's new
/// surface out.
type MoveAtVertex<'a> = dyn FnMut(&Kernel, &Brep, VertexId) -> Result<f64> + 'a;

/// Whether one point of a moved face's new surface stands for both sides of a touch of its
/// boundary, as [`split_moved_face_pinches`] reads it: the kernel, the B-rep, the vertex and
/// the faces across both sides in, whether every one of those faces passes within the
/// vertex's tolerance of the point of the new surface nearest the vertex out.
type WallsMeetAtVertex<'a> = dyn FnMut(&Kernel, &Brep, VertexId, &[FaceId]) -> Result<bool> + 'a;

/// [`split_moved_face_pinches`]' `walls_meet`: [`WallsMeetAtVertex`] for the moved face it
/// names.
pub type WallsMeetOnFace<'a> =
    dyn FnMut(&Kernel, &Brep, FaceId, VertexId, &[FaceId]) -> Result<bool> + 'a;

/// [`split_pinched_loops`] on face `f`: each pinch of its loops cut and its vertex split
/// where the two sectors' offsets by `distance(vertex)` part and `walls_meet` does not keep
/// them at one point; the new vertices.
fn cut_pinches_of_face(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    distance: &mut MoveAtVertex<'_>,
    walls_meet: &mut WallsMeetAtVertex<'_>,
) -> Result<Vec<VertexId>> {
    cut_pinches_where(k, b, f, &mut |k, b, pinch| {
        let reach = distance(k, b, pinch.vertex)?;
        Ok(sectors_offset_apart(k, b, f, pinch, reach)?
            && !sides_meet(k, b, f, pinch.vertex, &pinch_sides(pinch)?, walls_meet)?)
    })
}

/// Each pinch of face `f`'s loops cut and its vertex split where `apart` says its two sides
/// part; the new vertices.
fn cut_pinches_where(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    apart: &mut dyn FnMut(&Kernel, &mut Brep, &Pinch) -> Result<bool>,
) -> Result<Vec<VertexId>> {
    let mut made = Vec::new();
    let Some(fu) = b.face(f)?.faceuse else {
        return Ok(made);
    };
    // every cut makes one more loop, of one edge use or more: no more cuts than uses
    let mut budget = 0usize;
    for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
        if matches!(b.loopuse(lu)?.start, LoopuseStart::Edgeuse(_)) {
            budget = budget.saturating_add(eu1::loopuse_edgeuses(b, lu)?.len());
        }
    }
    // the pinches left as they are, so that the search goes on past them
    let mut kept: Vec<(LoopuseId, VertexId)> = Vec::new();
    while let Some(pinch) = find_pinch(b, fu, &kept)? {
        if budget == 0 {
            return Err(pinch_defect(
                "more pinches cut on a face than it has edge uses, though every cut makes \
                 one more loop of at least one of them",
            ));
        }
        budget -= 1;
        if apart(k, b, &pinch)? && cut_pinched_loop(k, b, f, fu, &pinch)? {
            b.refresh_cached_topology();
            made.extend(split_vertex_by_fans(b, pinch.vertex)?);
            b.refresh_cached_topology();
        } else {
            kept.push((pinch.loopuse, pinch.vertex));
        }
    }
    Ok(made)
}

/// (not upstream, solidcraft#18301) In a local operation, the vertices where the loops of a
/// moved face touch, split into one vertex per fan of faces, all at the vertex's point; the
/// new vertices are returned. `faces` are the moved faces, `moves` the distance from a vertex
/// of one to its new surface.
///
/// A loop through a vertex twice is cut there into two loops first, as
/// [`split_pinched_loops`] does; two loops through one vertex (a hole's rim touching the
/// outer rim within tolerance, merged into one vertex by the boolean) are already apart. Each
/// side of the touch keeps the faces across its own edges: a moved face's new surface meets
/// the walls of one side in one point and those of the other in another, and the one vertex
/// cannot stand for both. Where a hole's wall touches a side that narrows towards the face
/// (a cone), their meeting is tangent to the face at the vertex: the face moved past it cuts
/// that meeting in two points, where the two loops' offsets cross
/// (`offset_executive/crossing_loops.rs`, the lens between them cut out of both walls), and
/// moved the other way it misses it, leaving the loops apart. Split as before only where the
/// two sides' new vertices part: a face across one side whose normal at the vertex no face
/// across the other has, compared with their proved bounds against the vertex's tolerance
/// over the move ([`split_pinched_loops`]). Walls tangent to each other through the vertex
/// (a cylinder touching a block's side along a line) keep the one vertex.
///
/// (#24992) Walls that face each other across the touch have opposite normals there, which
/// part an offset that moves them, but the local operation leaves them where they are: the
/// moved face slides along them. Two pins standing on the face and touching along their sides
/// (or overlapping by so little that the boolean made one touch of it, within the vertex's
/// tolerance) meet along a line across the face, and the new surface meets that line in one
/// point, on the walls of both sides. `walls_meet` (the moved face, the vertex and the faces across both
/// sides in) says whether the point of the face's new surface nearest the vertex lies on
/// every one of those faces within the vertex's tolerance; where it does, the one vertex
/// stands for both sides and is kept.
///
/// # Errors
///
/// As [`split_pinched_loops`]; those of `moves`.
pub fn split_moved_face_pinches(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    moves: &mut dyn FnMut(&Kernel, &Brep, FaceId, VertexId) -> Result<f64>,
    walls_meet: &mut WallsMeetOnFace<'_>,
) -> Result<Vec<VertexId>> {
    let mut made = Vec::new();
    for &f in faces {
        made.extend(cut_pinches_of_face(
            k,
            b,
            f,
            &mut |k, b, v| moves(k, b, f, v),
            &mut |k, b, v, walls| walls_meet(k, b, f, v, walls),
        )?);
        let Some(fu) = b.face(f)?.faceuse else {
            continue;
        };
        let touches = loop_touches(b, fu)?;
        for (v, [one, other]) in touches {
            let reach = moves(k, b, f, v)?;
            if sides_offset_apart(k, b, f, v, [&one, &other], reach)?
                && !sides_meet(k, b, f, v, &[&one, &other], &mut |k, b, v, walls| {
                    walls_meet(k, b, f, v, walls)
                })?
            {
                made.extend(split_vertex_by_fans(b, v)?);
                b.refresh_cached_topology();
            }
        }
    }
    Ok(made)
}

/// The vertices two loops of face use `fu` pass through, each with those loops' edge uses from
/// it round to it.
fn loop_touches(b: &Brep, fu: FaceuseId) -> Result<Vec<(VertexId, [Vec<EdgeuseId>; 2])>> {
    let mut touches: Vec<(VertexId, [Vec<EdgeuseId>; 2])> = Vec::new();
    let mut seen: Vec<(VertexId, LoopuseId)> = Vec::new();
    for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
        if !matches!(b.loopuse(lu)?.start, LoopuseStart::Edgeuse(_)) {
            continue;
        }
        let edgeuses = eu1::loopuse_edgeuses(b, lu)?;
        for (i, &eu) in edgeuses.iter().enumerate() {
            let Some(vu) = eu1::vertexuse(b, eu)? else {
                continue;
            };
            let Some(v) = b.vertexuse(vu)?.vertex else {
                continue;
            };
            let (Some(tail), Some(head)) = (edgeuses.get(i..), edgeuses.get(..i)) else {
                continue;
            };
            let from_v: Vec<EdgeuseId> = tail.iter().chain(head).copied().collect();
            let other = seen
                .iter()
                .find(|&&(w, l)| w == v && l != lu)
                .map(|&(_, l)| l);
            seen.push((v, lu));
            let Some(other) = other else {
                continue;
            };
            if touches.iter().any(|(w, _)| *w == v) {
                continue;
            }
            let others = eu1::loopuse_edgeuses(b, other)?;
            let mut other_from_v = None;
            for (j, &ou) in others.iter().enumerate() {
                let at = eu1::vertexuse(b, ou)?.map(|u| b.vertexuse(u)).transpose()?;
                if at.and_then(|u| u.vertex) == Some(v) {
                    if let (Some(tail), Some(head)) = (others.get(j..), others.get(..j)) {
                        other_from_v = Some(tail.iter().chain(head).copied().collect());
                    }
                    break;
                }
            }
            if let Some(other_from_v) = other_from_v {
                touches.push((v, [from_v, other_from_v]));
            }
        }
    }
    Ok(touches)
}

/// Whether the move takes the corners of a touch's two sides apart, as
/// [`split_kept_face_pinches`] reads it: the kernel, the B-rep, the vertex and the faces across
/// each side in.
pub type SidesPart<'a> = dyn FnMut(&Kernel, &Brep, VertexId, [&[FaceId]; 2]) -> Result<bool> + 'a;

/// (not upstream) In a local operation, the vertices where a loop of a face that keeps its
/// surface passes twice, or where two of its loops meet, split into one vertex per fan of
/// faces, all at the vertex's point, where `parts` says the move takes the corners of the two
/// sides apart; the new vertices are returned. `faces` are the faces that keep their surfaces;
/// `parts` takes the kernel, the B-rep, the vertex and the faces across each side.
///
/// A plate's underside whose outline touches itself where a boss under it meets the corner of
/// a notch: the boss's wall moved in takes the boss's corner off the notch's, and the one
/// vertex, on the notch's walls that stay, cannot stand for both. A loop through the vertex
/// twice is cut there into two loops first, as [`split_pinched_loops`] does.
///
/// # Errors
///
/// As [`split_pinched_loops`]; those of `parts`.
pub fn split_kept_face_pinches(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    parts: &mut SidesPart<'_>,
) -> Result<Vec<VertexId>> {
    let mut made = Vec::new();
    for &f in faces {
        made.extend(cut_pinches_where(k, b, f, &mut |k, b, pinch| {
            let [one, other] = pinch_sides(pinch)?;
            sides_part(k, b, f, pinch.vertex, [&one, &other], parts)
        })?);
        let Some(fu) = b.face(f)?.faceuse else {
            continue;
        };
        for (v, [one, other]) in loop_touches(b, fu)? {
            if sides_part(k, b, f, v, [&one, &other], parts)? {
                made.extend(split_vertex_by_fans(b, v)?);
                b.refresh_cached_topology();
            }
        }
    }
    Ok(made)
}

/// [`split_kept_face_pinches`]' `parts` on the faces other than `f` across each side of a touch.
fn sides_part(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    v: VertexId,
    sides: [&[EdgeuseId]; 2],
    parts: &mut SidesPart<'_>,
) -> Result<bool> {
    let (mut one, mut other) = (Vec::new(), Vec::new());
    across_ids(b, f, sides[0], &mut one)?;
    across_ids(b, f, sides[1], &mut other)?;
    parts(k, b, v, [&one, &other])
}

/// (not upstream) Whether a face loop of `b` passes through one vertex twice, not at a seam's
/// end: a loop [`split_pinched_loops`] would look at.
///
/// # Errors
///
/// As [`split_pinched_loops`]'s search: a dangling id, a loop edge use without vertex use or
/// edge.
pub fn has_pinched_loop(b: &Brep) -> Result<bool> {
    for f in crate::topology::brep::p1::faces(b, None)? {
        if let Some(fu) = b.face(f)?.faceuse {
            if find_pinch(b, fu, &[])?.is_some() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// (not upstream, #39636) Every face of `b` whose loop passes twice through one of `vertices`,
/// split there into two faces where the two passes part it into two lobes that no path of faces
/// joins without crossing an edge of `fence`; the new faces.
///
/// The boolean marks the edges two bodies have in common and gives a face set that reaches
/// none of them one class. A face that is not one piece breaks that: where a thin face narrows
/// to less than the tolerance at the other body's boundary, both its sides meet that boundary
/// in one vertex, no edge crosses the face there, and it stays one face with a lobe on each
/// side. Split, each lobe takes the class of its own side.
///
/// The interior of a face is connected, so a loop that touches itself bounds two faces where its
/// two pieces at the touch both run round material: from an outer loop two outer ones, from an
/// inner loop an outer one (an island in the hole) and an inner one. An outline that touches a
/// hole of its own (one outer, one inner piece) or two holes that touch leave the face in one
/// piece, and it is left as it is. So is a loop whose pieces do not close in UV (a turn round a
/// periodic surface) or whose areas' signs are not certified, a pass through a seam's end, and
/// two lobes that faces outside `fence` join: those take one class either way, and a face that
/// a design pinched on purpose stays one face.
///
/// # Errors
///
/// As [`split_pinched_loops`]'s search and cut; those of the UV trim curves and of
/// [`split_loop_off_face`](crate::topology::brep::p9::split_loop_off_face).
pub fn split_pinched_faces(
    k: &Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    vertices: &BTreeSet<VertexId>,
    fence: &BTreeSet<EdgeId>,
) -> Result<Vec<FaceId>> {
    let mut made = Vec::new();
    let mut open = faces_pinched_at(b, vertices)?;
    while let Some(f) = open.pop() {
        k.check_cancelled(OP_PINCH)?;
        let Some(fu) = crate::topology::face::p2::upward_faceuse(b, f)? else {
            continue;
        };
        let mut kept: Vec<(LoopuseId, VertexId)> = Vec::new();
        while let Some(pinch) = find_pinch(b, fu, &kept)? {
            let lobe = if vertices.contains(&pinch.vertex) && !lobes_joined(b, f, &pinch, fence)? {
                cut_lobe_loop(k, b, f, fu, &pinch)?
            } else {
                None
            };
            if std::env::var_os("SC39636DIAG").is_some() {
                // TEMP
                let at = b.vertex(pinch.vertex)?.point;
                eprintln!(
                    "S39636 {f:?} at {at:?} common {} lobe {lobe:?} of {} uses {}..{}",
                    vertices.contains(&pinch.vertex),
                    pinch.edgeuses.len(),
                    pinch.first,
                    pinch.second
                );
            }
            // each split leaves both faces fewer edge uses, so the splits end
            if let Some(lobe) = lobe {
                let new = crate::topology::brep::p9::split_loop_off_face(k, b, f, lobe, env)?;
                made.push(new);
                open.push(new);
            } else {
                kept.push((pinch.loopuse, pinch.vertex));
            }
        }
    }
    Ok(made)
}

/// The faces of `b` with a loop that passes twice through one of `vertices` (a pass through a
/// seam's end counted too), in the face list's order.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of the topology walks.
pub fn faces_pinched_at(b: &Brep, vertices: &BTreeSet<VertexId>) -> Result<Vec<FaceId>> {
    let mut near = BTreeSet::new();
    for &v in vertices {
        for e in vertex::edges(b, v, None)? {
            near.extend(crate::topology::edge::faces(b, e, None)?);
        }
    }
    let mut found = Vec::new();
    for f in near {
        let Some(fu) = b.face(f)?.faceuse else {
            continue;
        };
        for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
            if !matches!(b.loopuse(lu)?.start, LoopuseStart::Edgeuse(_)) {
                continue;
            }
            let mut passed = BTreeSet::new();
            let mut twice = false;
            for eu in eu1::loopuse_edgeuses(b, lu)? {
                let vu = eu1::vertexuse(b, eu)?
                    .ok_or_else(|| pinch_defect("a loop edge use has no vertex use"))?;
                let v = b
                    .vertexuse(vu)?
                    .vertex
                    .ok_or_else(|| pinch_defect("a loop edge use's vertex use has no vertex"))?;
                twice |= vertices.contains(&v) && !passed.insert(v);
            }
            if twice {
                found.push(f);
                break;
            }
        }
    }
    Ok(found)
}

/// Whether a path of faces from an edge of `pinch`'s one side to an edge of its other side
/// crosses no edge of `fence`, `f` itself left out.
fn lobes_joined(b: &Brep, f: FaceId, pinch: &Pinch, fence: &BTreeSet<EdgeId>) -> Result<bool> {
    let [piece, rest] = pinch_sides(pinch)?;
    let edges = |uses: &[EdgeuseId]| -> Result<BTreeSet<EdgeId>> {
        uses.iter()
            .map(|&eu| eu1::edge(b, eu)?.ok_or_else(|| pinch_defect("an edge use has no edge")))
            .collect()
    };
    let (from, to) = (edges(&piece)?, edges(&rest)?);
    let mut open: Vec<EdgeId> = from.into_iter().collect();
    let mut crossed: BTreeSet<EdgeId> = open.iter().copied().collect();
    let mut passed = BTreeSet::from([f]);
    while let Some(e) = open.pop() {
        if fence.contains(&e) {
            continue;
        }
        if to.contains(&e) {
            return Ok(true);
        }
        for g in crate::topology::edge::faces(b, e, None)? {
            if !passed.insert(g) {
                continue;
            }
            for next in crate::topology::topology_traverser::face_edges(b, g)? {
                if crossed.insert(next) {
                    open.push(next);
                }
            }
        }
    }
    Ok(false)
}

/// Cuts `pinch`'s loop where its two pieces bound two lobes of face `f` ([`split_pinched_faces`]);
/// the loop of the lobe to take off the face, `None` where the loop is left whole.
fn cut_lobe_loop(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    fu: FaceuseId,
    pinch: &Pinch,
) -> Result<Option<LoopId>> {
    let [piece, rest] = pinch_sides(pinch)?;
    if !(closes_in_uv(k, b, &piece)? && closes_in_uv(k, b, &rest)?) {
        if std::env::var_os("SC39636DIAG").is_some() {
            eprintln!("S39636 pieces open in UV"); // TEMP
        }
        return Ok(None);
    }
    let was_outer = b.loopuse(pinch.loopuse)?.orientation == OrientType::Same;
    let piece_o = piece_orientation(k, b, &piece)?;
    let rest_o = piece_orientation(k, b, &rest)?;
    if std::env::var_os("SC39636DIAG").is_some() {
        eprintln!("S39636 outer {was_outer} pieces {piece_o:?} {rest_o:?}"); // TEMP
    }
    let piece_is_lobe = match (was_outer, piece_o, rest_o) {
        (true, OrientType::Same, OrientType::Same)
        | (false, OrientType::Same, OrientType::Opposite) => true,
        (false, OrientType::Opposite, OrientType::Same) => false,
        _ => return Ok(None),
    };
    let old = b
        .loopuse(pinch.loopuse)?
        .loop_
        .ok_or_else(|| pinch_defect("a face's loop use has no loop"))?;
    let new = cut_loop_in_two(b, f, fu, pinch, false)?;
    Ok(Some(if piece_is_lobe { new } else { old }))
}

/// Whether each edge use of the closed walk `edgeuses` starts in UV where the one before it
/// ends, within the vertex's tolerance. A gap along a singular side counts as closed inside the
/// walk, not between its last and its first use, which were not neighbours in the face's loop.
fn closes_in_uv(k: &Kernel, b: &mut Brep, edgeuses: &[EdgeuseId]) -> Result<bool> {
    let Some(&last) = edgeuses.last() else {
        return Ok(false);
    };
    let mut before = last;
    for (i, &eu) in edgeuses.iter().enumerate() {
        let met = crate::topology::face::p2::are_connected(k, b, before, eu, i > 0, false)?;
        if !met.connected {
            return Ok(false);
        }
        before = eu;
    }
    Ok(true)
}

/// A loop through a vertex twice: the loop use (of the face's upward face use), its edge uses
/// in order, and the positions of the two that start at the vertex.
struct Pinch {
    loopuse: LoopuseId,
    edgeuses: Vec<EdgeuseId>,
    first: usize,
    second: usize,
    vertex: VertexId,
}

fn pinch_defect(why: &'static str) -> SolidError {
    Failure::new(OP_PINCH, TopologyFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// The first pass of a loop of `fu` through a vertex it passed before, not a seam's end and
/// not among `kept`.
fn find_pinch(b: &Brep, fu: FaceuseId, kept: &[(LoopuseId, VertexId)]) -> Result<Option<Pinch>> {
    for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
        if !matches!(b.loopuse(lu)?.start, LoopuseStart::Edgeuse(_)) {
            continue;
        }
        let edgeuses = eu1::loopuse_edgeuses(b, lu)?;
        let mut starts = Vec::new();
        let mut edges = Vec::new();
        for &eu in &edgeuses {
            let vu = eu1::vertexuse(b, eu)?
                .ok_or_else(|| pinch_defect("a loop edge use has no vertex use"))?;
            starts.push(
                b.vertexuse(vu)?
                    .vertex
                    .ok_or_else(|| pinch_defect("a loop edge use's vertex use has no vertex"))?,
            );
            edges.push(eu1::edge(b, eu)?.ok_or_else(|| pinch_defect("an edge use has no edge"))?);
        }
        for (first, &v) in starts.iter().enumerate() {
            if kept.contains(&(lu, v)) {
                continue;
            }
            let Some(offset) = starts.iter().skip(first + 1).position(|&w| w == v) else {
                continue;
            };
            // a seam's end: an edge at the vertex used twice in the loop
            let seam_end = edges.iter().zip(&starts).enumerate().any(|(i, (e, &w))| {
                let ends_here = w == v || starts.get(i + 1).or_else(|| starts.first()) == Some(&v);
                ends_here && edges.iter().filter(|&g| g == e).count() > 1
            });
            if seam_end {
                continue;
            }
            return Ok(Some(Pinch {
                loopuse: lu,
                edgeuses,
                first,
                second: first + 1 + offset,
                vertex: v,
            }));
        }
    }
    Ok(None)
}

/// The orientation of the closed UV loop of `edgeuses` on their face (the certified signed
/// area of their UV trim curves, made where missing); `Unknown` where a curve cannot be had or
/// the area does not decide.
fn piece_orientation(k: &Kernel, b: &mut Brep, edgeuses: &[EdgeuseId]) -> Result<OrientType> {
    let mut curves = Vec::new();
    let mut senses = Vec::new();
    for &eu in edgeuses {
        let made = crate::topology::edgeuse::p3::get_or_create_uv_trim_curve(
            k, b, eu, false, false, true,
        )?;
        if made.status.is_err() {
            return Ok(OrientType::Unknown);
        }
        let Some(curve) = eu1::uv_trim_curve(b, eu)?.0 else {
            return Ok(OrientType::Unknown);
        };
        curves.push(curve.clone());
        senses.push(eu1::orientation(b, eu)? == OrientType::Same);
    }
    match crate::topology::face::p3::uv_loop_orientation(k, &curves, &senses, None) {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Ok(o) => Ok(o),
        Err(_) => Ok(OrientType::Unknown),
    }
}

/// Links `cycle`'s edge uses into one loop, in order: each with its counter-clockwise
/// successor and clockwise predecessor.
fn link_cycle(b: &mut Brep, cycle: &[EdgeuseId]) -> Result<()> {
    for (i, &eu) in cycle.iter().enumerate() {
        let next = *cycle
            .get(i + 1)
            .or_else(|| cycle.first())
            .ok_or_else(|| pinch_defect("an empty loop piece"))?;
        let previous = *i
            .checked_sub(1)
            .map_or_else(|| cycle.last(), |p| cycle.get(p))
            .ok_or_else(|| pinch_defect("an empty loop piece"))?;
        let record = b.edgeuse_mut(eu)?;
        record.ccw = Some(next);
        record.cw = Some(previous);
    }
    Ok(())
}

/// The outward unit normals at `v`, each with its proved bound, of the faces other than `f`
/// across the first and the last of `edgeuses`, the edge uses of one side of a pinch at `v`.
fn faces_across(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    v: VertexId,
    edgeuses: &[EdgeuseId],
) -> Result<Vec<(Vec3, f64)>> {
    let mut faces: Vec<FaceId> = Vec::new();
    across_ids(b, f, edgeuses, &mut faces)?;
    let mut normals = Vec::new();
    for g in faces {
        // the face use on the body's outside: its normal faces the exterior
        let Some(gu) = crate::topology::face::p2::outer_faceuse(b, g)? else {
            continue;
        };
        let n = crate::query::api_queries::face_normal_at_vertex(k, b, v, g, gu)?;
        normals.push((n.value, n.bound));
    }
    Ok(normals)
}

/// The faces other than `f` across the first and the last of `edgeuses` (the edge uses of one
/// side of a touch), added to `faces` where not there yet.
fn across_ids(b: &Brep, f: FaceId, edgeuses: &[EdgeuseId], faces: &mut Vec<FaceId>) -> Result<()> {
    for eu in [edgeuses.first(), edgeuses.last()].into_iter().flatten() {
        let e = eu1::edge(b, *eu)?.ok_or_else(|| pinch_defect("an edge use has no edge"))?;
        for u in crate::topology::edge::edgeuses(b, e, None, None)? {
            if let Some(g) = eu1::face(b, u)? {
                if g != f && !faces.contains(&g) {
                    faces.push(g);
                }
            }
        }
    }
    Ok(())
}

/// The two sides of `pinch`: the edge uses from its first pass through the vertex to its
/// second, and the rest of its loop.
fn pinch_sides(pinch: &Pinch) -> Result<[Vec<EdgeuseId>; 2]> {
    let (Some(piece), Some(head), Some(tail)) = (
        pinch.edgeuses.get(pinch.first..pinch.second),
        pinch.edgeuses.get(pinch.second..),
        pinch.edgeuses.get(..pinch.first),
    ) else {
        return Err(pinch_defect("a pinch's passes lie outside its loop"));
    };
    Ok([piece.to_vec(), head.iter().chain(tail).copied().collect()])
}

/// (#24992) Whether one point of the moved face `f`'s new surface stands for both sides of a
/// touch of its boundary at `v` (`sides`, as [`sides_offset_apart`] takes them): `walls_meet`
/// on the faces across both sides. `false` where no face lies across either side.
fn sides_meet<S: AsRef<[EdgeuseId]>>(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    v: VertexId,
    sides: &[S; 2],
    walls_meet: &mut WallsMeetAtVertex<'_>,
) -> Result<bool> {
    let mut walls: Vec<FaceId> = Vec::new();
    for side in sides {
        across_ids(b, f, side.as_ref(), &mut walls)?;
    }
    if walls.is_empty() {
        return Ok(false);
    }
    walls_meet(k, b, v, &walls)
}

/// Whether the two sectors of `pinch` on face `f` have their offsets by `distance` meet in
/// two points: whether a face across the touch on one side has, at the vertex, a normal no
/// face across it on the other side has (see [`split_pinched_loops`]).
fn sectors_offset_apart(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    pinch: &Pinch,
    distance: f64,
) -> Result<bool> {
    let [piece, rest] = pinch_sides(pinch)?;
    sides_offset_apart(k, b, f, pinch.vertex, [&piece, &rest], distance)
}

/// Whether the two sides of a touch of face `f`'s boundary at `v`, each given by its edge
/// uses (the first starting at `v`, the last ending there), have their offsets by
/// `distance` meet in two points: whether a face across one side has, at the vertex, a
/// normal no face across the other has (see [`split_pinched_loops`]).
fn sides_offset_apart(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    v: VertexId,
    sides: [&[EdgeuseId]; 2],
    distance: f64,
) -> Result<bool> {
    let [piece, rest] = sides;
    let one = faces_across(k, b, f, v, piece)?;
    let other = faces_across(k, b, f, v, rest)?;
    if one.is_empty() || other.is_empty() {
        return Ok(true);
    }
    let tolerance = b.vertex(v)?.tolerance;
    let reach = distance.abs();
    // two faces' offsets by `distance` part at the vertex by at most |n_a - n_b| |distance|
    let same = |a: &(Vec3, f64), c: &(Vec3, f64)| {
        (a.0 - c.0).length() * reach <= tolerance + (a.1 + c.1) * reach
    };
    let covered =
        |xs: &[(Vec3, f64)], ys: &[(Vec3, f64)]| xs.iter().all(|x| ys.iter().any(|y| same(x, y)));
    Ok(!(covered(&one, &other) && covered(&other, &one)))
}

/// Cuts `pinch`'s loop (on face use `fu` of face `f`, and its mate on the other face use) at
/// its vertex into two loops, when they are oriented as the face needs (see
/// [`split_pinched_loops`]); whether it was cut.
fn cut_pinched_loop(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    fu: FaceuseId,
    pinch: &Pinch,
) -> Result<bool> {
    let [piece, rest] = pinch_sides(pinch)?;
    // the two pieces' orientations decide whether the cut is one the face can have
    let was_outer = b.loopuse(pinch.loopuse)?.orientation == OrientType::Same;
    let piece_o = piece_orientation(k, b, &piece)?;
    let rest_o = piece_orientation(k, b, &rest)?;
    let piece_outer = match (was_outer, piece_o, rest_o) {
        (true, OrientType::Same, OrientType::Opposite) => true,
        (true, OrientType::Opposite, OrientType::Same)
        | (false, OrientType::Opposite, OrientType::Opposite) => false,
        _ => return Ok(false),
    };
    cut_loop_in_two(b, f, fu, pinch, piece_outer)?;
    Ok(true)
}

/// Cuts `pinch`'s loop (on face use `fu` of face `f`, and its mate on the other face use) at
/// its vertex into the loop of the edge uses from its first pass to its second, a new one, and
/// the rest, which keeps the record. Of an outer loop, the piece is the outer one of the two
/// with `piece_outer`. The new loop.
fn cut_loop_in_two(
    b: &mut Brep,
    f: FaceId,
    fu: FaceuseId,
    pinch: &Pinch,
    piece_outer: bool,
) -> Result<LoopId> {
    let [piece, rest] = pinch_sides(pinch)?;
    let (Some(&piece_start), Some(&rest_start)) = (piece.first(), rest.first()) else {
        return Err(pinch_defect("an empty loop piece"));
    };
    let lu = pinch.loopuse;
    let record = *b.loopuse(lu)?;
    let lm = record
        .mate
        .ok_or_else(|| pinch_defect("a face's loop use has no mate"))?;
    let fm = b
        .loopuse(lm)?
        .faceuse
        .ok_or_else(|| pinch_defect("a mate loop use has no face use"))?;
    let was_outer = record.orientation == OrientType::Same;

    // the mate loop runs back along the loop: the edge use after an edge use's mate is the
    // mate of the edge use before it
    let mut mates = BTreeMap::new();
    for &eu in &pinch.edgeuses {
        let mate = eu1::mate(b, eu)?.ok_or_else(|| pinch_defect("a loop edge use has no mate"))?;
        let before = eu1::cw_edgeuse(b, eu)?
            .ok_or_else(|| pinch_defect("a loop edge use has no clockwise neighbour"))?;
        let before_mate =
            eu1::mate(b, before)?.ok_or_else(|| pinch_defect("a loop edge use has no mate"))?;
        if eu1::loopuse(b, mate)? != Some(lm) || eu1::ccw_edgeuse(b, mate)? != Some(before_mate) {
            return Err(pinch_defect(
                "the mate loop's edge uses do not run back along the loop's, though a face's \
                 two loop uses are each other's reverse",
            ));
        }
        mates.insert(eu, mate);
    }
    let mate_of = |eu: &EdgeuseId| {
        mates
            .get(eu)
            .copied()
            .ok_or_else(|| pinch_defect("a loop edge use has no mate"))
    };
    let piece_mates: Vec<EdgeuseId> = piece.iter().rev().map(mate_of).collect::<Result<_>>()?;
    let rest_mates: Vec<EdgeuseId> = rest.iter().rev().map(mate_of).collect::<Result<_>>()?;

    // the piece's loop, with a loop use on each face use
    let new_loop = b.add_loop_record(Loop {
        face: f,
        edges: Vec::new(),
        loopuse: None,
    })?;
    let new_lu = b.add_loopuse_record(Loopuse {
        faceuse: Some(fu),
        loop_: Some(new_loop),
        mate: None,
        start: LoopuseStart::Edgeuse(Some(piece_start)),
        orientation: OrientType::Opposite,
    })?;
    let new_lm = b.add_loopuse_record(Loopuse {
        faceuse: Some(fm),
        loop_: Some(new_loop),
        mate: Some(new_lu),
        start: LoopuseStart::Edgeuse(Some(mate_of(&piece_start)?)),
        orientation: OrientType::Opposite,
    })?;
    b.loopuse_mut(new_lu)?.mate = Some(new_lm);
    b.loop_mut(new_loop)?.loopuse = Some(new_lu);

    for cycle in [&piece, &rest, &piece_mates, &rest_mates] {
        link_cycle(b, cycle)?;
    }
    for &eu in &piece {
        b.edgeuse_mut(eu)?.owner = EdgeuseOwner::Loopuse(Some(new_lu));
    }
    for &eu in &piece_mates {
        b.edgeuse_mut(eu)?.owner = EdgeuseOwner::Loopuse(Some(new_lm));
    }
    b.loopuse_mut(lu)?.start = LoopuseStart::Edgeuse(Some(rest_start));
    b.loopuse_mut(lm)?.start = LoopuseStart::Edgeuse(Some(mate_of(&rest_start)?));

    // the outer loop's uses labelled same and first in their face uses' lists, the others
    // opposite
    let (outer, inner) = if piece_outer {
        ([new_lu, new_lm], [lu, lm])
    } else {
        ([lu, lm], [new_lu, new_lm])
    };
    if was_outer {
        for side in outer {
            b.loopuse_mut(side)?.orientation = OrientType::Same;
        }
    }
    for side in inner {
        b.loopuse_mut(side)?.orientation = OrientType::Opposite;
    }
    for (face_use, new) in [(fu, new_lu), (fm, new_lm)] {
        let list = &mut b.faceuse_mut(face_use)?.loopuses;
        let ordered: Vec<LoopuseId> = if piece_outer {
            core::iter::once(new).chain(list.iter().copied()).collect()
        } else {
            list.iter().copied().chain(core::iter::once(new)).collect()
        };
        *list = ordered;
    }
    Ok(new_loop)
}

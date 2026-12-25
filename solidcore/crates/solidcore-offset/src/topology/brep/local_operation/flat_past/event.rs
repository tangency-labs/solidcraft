//! Not upstream (#33705): whether flat faces moved along their normal pass a place where the
//! faces of the body no longer meet as they did, decided on the shape before anything is built.
//!
//! Upstream: none (its local operation keeps every face beside a moved one).
//!
//! **The event.** The general move ([`super::super::local_operation`]) gives the moved faces
//! their new plane and extends or trims the faces beside them to it: every face keeps its
//! neighbours and every edge its ends. That holds as long as nothing of the body ends on the
//! way. Where something does, the body past it has other faces beside each other, and
//! [`super::offset_flat_past_neighbours`] builds it by Booleans with the layer between the two
//! planes. So the two never build the same move, and which one does is said here once.
//!
//! **How it is decided** ([`flat_event`]), by closed formulas. Inward ([`behind`]) the layer
//! lies in the body, so the body's own edges say it: the room test found the layer behind the
//! faces not filled; or an edge of a face beside the moved ones, not one of theirs, begins, ends
//! or turns (its lowest or highest point along the move) past the old plane and not past the
//! new one, to the body's tolerance (the corner of a hexagonal bar, the end of a cylinder's
//! seam, the top of a hole's rim); or the cylinder or sphere such a face lies on ends there.
//! Outward ([`passed`]) the layer lies outside the body, where only the surfaces beside the
//! moved faces are known. A plane, a cylinder along or square to the moved plane and a sphere
//! cut each plane of the layer in a line or a circle ([`Wall::cut`]), so the outline of the
//! moved faces is followed on its own lines and circles: a wall ends (a bolt's shaft that is
//! round again); two walls beside each other no longer meet; a side has no length left between
//! its two corners (the sides of a bar that meet); two sides not beside each other cross or run
//! over each other, the inside of both on one side (the two parts of a flat beside a hole that
//! has closed), or a loop is no more inside the one it was in. Each corner keeps its side of the
//! line between the centres, so it is the same one of the two meetings all the way. A wall's
//! section widens up to its axis or centre and narrows past it, so the outline is looked at
//! where each wall turns and at the new plane.
//!
//! **Where it declines** (no event: the general move builds, or refuses and says why). The faces
//! are not on one plane, or face two ways, or run into a round tangentially (a blend on their
//! edge: the general move carries it, the layer would take it along). Inward: a face beside them
//! rises from them (a pocket's floor: its walls bound the move, not the body's end); a plane face
//! at the faces beside them (one of them, or one with an edge on one) lies in the new plane (a
//! square hole's far side: nothing of it is left behind, but the layer ends on it); or a part of
//! the body joined to the far side of a face they lie wholly behind reaches the layer (a flat on
//! a bolt's head alone, moved in past the top of the shaft: the shaft is not behind the flat, and
//! stays), or something stands out of the walls in the layer (a rod on a side, [`stands_out`]),
//! or a round at the foot of what stands on one reaches into it ([`round_in_layer`]).
//! Outward: a wall of another kind, or one askew to the plane, two walls that touch at a corner,
//! sides that only touch at the new plane, though one closes there, a side that closes there
//! between two that run on as one line or circle (a groove's axis under the side of a boss), or
//! an inside corner with another face between the two beside the moved ones (a top creased at the
//! corner, or past it but before the new plane: the crease stays where it is,
//! [`another_beyond`]), or a side that closes between a valley and an outside corner
//! ([`zigzag`]).
//!
//! Deviations: none (no upstream counterpart). No recursion; the searches are bounded by the
//! edges of the faces beside the moved ones and, outward, by the pairs of the outline's sides.

use super::{moved_faces, normal_at, outward, same_surface, Moved};
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::tol::ANG_TOL_DEG;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec2, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::brep::{BrepQuery, Ray};
use crate::surface::implicit::AnalyticSupport;
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p2::is_convex_radial_sector;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::face::p2 as face_ops;
use crate::topology::face::p4 as face4;
use crate::topology::vertex;
use crate::topology::{Brep, EdgeId, FaceId, LoopuseId, VertexId};
use std::f64::consts::TAU;

/// The cosine under which a direction counts as square to another (the sine of its tilt from
/// square): of the cosine 0 the rounding of two unit vectors leaves a few 1e-16; 1e-12 leaves
/// room for the transforms that made them, and takes a tilt of 1e-12 rad.
const SQUARE: f64 = 1e-12;
/// What the cosine of two directions may lack of 1 for them to count as along each other. It
/// is not a sine: 1 - cos t is t² / 2, and a rounded cosine near 1 resolves 1.1e-16 at best (a
/// tilt of 1.5e-8 rad), so no limit in it can be as fine as [`SQUARE`]; 1e-12 takes a tilt of
/// 1.4e-6 rad.
const ALONG: f64 = 1e-12;
/// The sine under which two directions count as parallel: two such lines have no point that
/// means anything where they meet.
const PARALLEL: f64 = 1e-9;

/// Where between two points of a face's edges a line is drawn down on it: at the middle, and
/// near either end, for a face only the rim of which stands out.
const PARTS: [f64; 5] = [0.5, 0.125, 0.875, 0.01, 0.99];

/// What flat faces moved along their normal pass ([`flat_event`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlatEvent {
    /// The room test found the layer behind the faces not filled by the body.
    NoRoom,
    /// The surface of a face beside them ends, at the distance `largest`.
    WallEnds {
        /// The distance at which it ends.
        largest: f64,
    },
    /// An edge beside them ends, or closes to nothing.
    EdgeEnds,
    /// Two edges of them that are not beside each other cross.
    EdgesCross,
}

/// What the plane faces `picked` of the solid `b`, moved `distance` along their outward normal,
/// pass first, or `None` where the general move takes them: nothing, or what the module's
/// comment lists. `room`: whether the room test found material behind them (outward: `true`).
///
/// # Errors
///
/// A cancelled call, or one out of fuel; a dangling id; a curve or surface of the faces beside
/// them whose points, ends or normals the kernel cannot give.
pub fn flat_event(
    k: &Kernel,
    b: &mut Brep,
    picked: &[FaceId],
    distance: f64,
    room: bool,
) -> Result<Option<FlatEvent>> {
    let Some(m) = moved_faces(k, b, picked, distance)? else {
        return Ok(None);
    };
    let depth = distance.abs();
    if !m.adds && runs_into_round(k, b, &m)? {
        return Ok(None);
    }
    if !room {
        let out = !m.adds && stands_out(k, b, &m, depth)?;
        return Ok((!out).then_some(FlatEvent::NoRoom));
    }
    if m.adds {
        let event = passed(k, b, &m, depth)?;
        Ok(if event.is_some() && another_beyond(k, b, &m, depth)? {
            None
        } else {
            event
        })
    } else {
        behind(k, b, &m, depth)
    }
}

/// Whether the moved faces run into a face beside them tangentially: a blend on their edge. The
/// blend's surface can miss the tangent plane by more than the rounding [`convex`] allows, and
/// then its edge counts as convex there.
fn runs_into_round(k: &Kernel, b: &mut Brep, m: &Moved<'_>) -> Result<bool> {
    for &f in m.picked {
        for e in face4::edges(b, f, None, false, None)? {
            let faces = edge::faces(b, e, None)?;
            if faces.iter().any(|g| !m.picked.contains(g))
                && edge::is_tangent_edge(k, b, e, ANG_TOL_DEG, false)?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether past a corner at which a face rises from the moved ones, before the new plane,
/// another face begins that bounds the layer there, not the one the layer would run on (the
/// top of an inside corner of two walls, creased at the corner or a little past it).
fn another_beyond(k: &Kernel, b: &mut Brep, m: &Moved<'_>, depth: f64) -> Result<bool> {
    for &f in m.picked {
        for e in face4::edges(b, f, None, false, None)? {
            let faces = edge::faces(b, e, None)?;
            let Some(&rising) = faces.iter().find(|g| !m.picked.contains(g)) else {
                continue;
            };
            if convex(k, b, e)? {
                continue;
            }
            let (start, end) = edge::start_end_vertices(b, e)?;
            for v in [start, end].into_iter().flatten() {
                if begins_beyond(k, b, m, depth, rising, v)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// [`another_beyond`] for the corner `v` and the face `rising` there: at the corner any face
/// that lies on no edge of the moved ones counts. From there the edge of the rising face is
/// followed out of the old plane, and a face that begins on it counts where it falls away from
/// the rising one. Where it rises further (the far side of a hole) the body is behind it, and
/// the edge is followed on along that face.
fn begins_beyond(
    k: &Kernel,
    b: &mut Brep,
    m: &Moved<'_>,
    depth: f64,
    mut rising: FaceId,
    mut v: VertexId,
) -> Result<bool> {
    let moved = |g: &FaceId| m.picked.contains(g);
    let mut known = Vec::new();
    for e in vertex::edges(b, v, None)? {
        let faces = edge::faces(b, e, None)?;
        if faces.iter().any(moved) {
            known.extend(faces);
        }
    }
    let mut seen: Vec<EdgeId> = Vec::new();
    loop {
        let mut further = vertex::faces(b, v)?;
        further.retain(|g| !known.contains(g));
        if further.len() > 1 || (seen.is_empty() && !further.is_empty()) {
            return Ok(true);
        }
        let next = further.first().copied();
        let mut on = None;
        for e in vertex::edges(b, v, None)? {
            let faces = edge::faces(b, e, None)?;
            if seen.contains(&e)
                || faces.iter().any(moved)
                || !faces.contains(&next.unwrap_or(rising))
            {
                continue;
            }
            if next.is_some() && faces.contains(&rising) {
                if convex(k, b, e)? {
                    return Ok(true);
                }
            } else if faces.iter().any(|g| known.contains(g)) {
                on = Some((e, faces));
            }
        }
        let Some((e, faces)) = on else {
            return Ok(false);
        };
        let Some([low, high, ..]) = heights(k, b, e, m.origin, m.way)? else {
            return Ok(false);
        };
        let (start, end) = edge::start_end_vertices(b, e)?;
        let other = [start, end].into_iter().flatten().find(|&w| w != v);
        let (true, Some(to)) = (low >= -m.tol && high < depth - m.tol, other) else {
            return Ok(false);
        };
        if vertex::faces(b, to)?.iter().any(moved) {
            return Ok(false);
        }
        seen.push(e);
        (rising, v, known) = (next.unwrap_or(rising), to, faces);
    }
}

/// The least and the greatest of the heights of edge `e` over the point `from` the way `along`,
/// and those of its two ends; `None` for an edge with no curve.
fn heights(k: &Kernel, b: &Brep, e: EdgeId, from: Point3, along: Vec3) -> Result<Option<[f64; 4]>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let interval = edge::interval(b, e)?;
    let [low, high] = curve.directional_ends(k, &interval, along)?;
    let start = curve.evaluate_point(k, interval.min())?;
    let end = curve.evaluate_point(k, interval.max())?;
    Ok(Some([low, high, start, end].map(|p| (p - from).dot(along))))
}

/// Whether the faces at edge `e` meet at less than a half turn inside the body, at the middle
/// of the edge.
fn convex(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<bool> {
    // (as the void side sees it: there the faces' normals point out)
    for eu in edge::edgeuses(b, e, None, None)? {
        let region = eu1::faceuse(b, eu)?.map(|fu| eu1::faceuse_region(b, fu));
        if let Some(r) = region.transpose()?.flatten() {
            if b.region(r)?.is_void() != 0 {
                return is_convex_radial_sector(k, b, eu, 1, false, 0.0);
            }
        }
    }
    Ok(true)
}

/// [`flat_event`] inward: what the layer behind the moved faces holds of the faces beside them.
fn behind(k: &Kernel, b: &mut Brep, m: &Moved<'_>, depth: f64) -> Result<Option<FlatEvent>> {
    let mut ends: Option<f64> = None;
    let mut within = false;
    let reached = |h: f64| h > m.tol && h <= depth + m.tol;
    for &g in &m.beside {
        let support = face_ops::surface(b, g)?.and_then(AnalyticSupport::of);
        let wall = match &support {
            Some(AnalyticSupport::Cylinder { placement, radius })
                if placement.z_axis().dot(m.n).abs() <= SQUARE =>
            {
                Some((placement.origin(), radius))
            }
            Some(AnalyticSupport::Sphere { placement, radius }) => {
                Some((placement.origin(), radius))
            }
            _ => None,
        };
        if let Some((middle, radius)) = wall {
            let end = (middle - m.origin).dot(m.way) + radius;
            if reached(end) {
                ends = Some(ends.map_or(end, |e| e.min(end)));
            }
        }
        for e in face4::edges(b, g, None, false, None)? {
            let faces = edge::faces(b, e, None)?;
            if faces.iter().any(|f| m.picked.contains(f)) {
                if !convex(k, b, e)? {
                    return Ok(None);
                }
                continue;
            }
            let Some(at) = heights(k, b, e, m.origin, m.way)? else {
                continue;
            };
            for h in at {
                within = within || reached(h);
            }
        }
    }
    let event = match ends {
        Some(largest) => Some(FlatEvent::WallEnds { largest }),
        None => within.then_some(FlatEvent::EdgeEnds),
    };
    Ok(
        if event.is_some() && (lies_in(k, b, m, depth)? || stands_out(k, b, m, depth)?) {
            None
        } else {
            event
        },
    )
}

/// The edges of the face `g` in the layer behind the moved faces, each with a face beyond it.
fn in_layer(
    k: &Kernel,
    b: &Brep,
    m: &Moved<'_>,
    depth: f64,
    g: FaceId,
) -> Result<Vec<(EdgeId, FaceId)>> {
    let mut out = Vec::new();
    for e in face4::edges(b, g, None, false, None)? {
        let Some([low, high, ..]) = heights(k, b, e, m.origin, m.way)? else {
            continue;
        };
        if high > m.tol && low < depth - m.tol {
            let faces = edge::faces(b, e, None)?;
            let beyond = |f: &FaceId| *f != g && !m.picked.contains(f);
            out.extend(faces.into_iter().filter(beyond).map(|f| (e, f)));
        }
    }
    Ok(out)
}

/// Whether the face `f` goes down from its edge `e`: the edge is convex, along it `f` is as
/// steep as the face beyond or steeper, and nothing of `f` is above it. The cut side of a rod
/// can be one face with a groove's side in the wall the rod is on; the rod's end and its round
/// rise from that side, so they are not the wall's (#33940).
fn goes_down(k: &Kernel, b: &mut Brep, m: &Moved<'_>, e: EdgeId, f: FaceId) -> Result<bool> {
    if !convex(k, b, e)? {
        return Ok(false);
    }
    let Some([top, ..]) = heights(k, b, e, m.origin, m.way)? else {
        return Ok(false);
    };
    for other in face4::edges(b, f, None, false, None)? {
        let at = heights(k, b, other, m.origin, m.way)?;
        if at.is_some_and(|[low, ..]| low < top - m.tol) {
            return Ok(false);
        }
    }
    let interval = edge::interval(b, e)?;
    for eu in edge::edgeuses(b, e, None, None)? {
        let Some(fu) = eu1::faceuse(b, eu)? else {
            continue;
        };
        let region = eu1::faceuse_region(b, fu)?;
        let out = match region {
            Some(r) => b.region(r)?.is_void() != 0,
            None => false,
        };
        if !out || eu1::face(b, eu)? != Some(f) {
            continue;
        }
        let Some(beyond) = eu1::radial(b, eu)? else {
            return Ok(false);
        };
        for t in [0.25, 0.5, 0.75] {
            let t = interval.evaluate(t);
            let steep = |b: &mut Brep, eu| -> Result<f64> {
                let at = evaluate_binormal(k, b, eu, t, false, &BinormalOptions::default())?;
                Ok(at.face_normal.unitize_or_z().dot(m.way))
            };
            if steep(b, eu)? < steep(b, beyond)? - PARALLEL {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    Ok(false)
}

/// Whether a round that the wall `g` runs into smoothly (at the foot of a leg on it) reaches into
/// the layer: an edge there with a tangent face beyond, in a loop of `g` with none of the body's
/// `own` faces on it. [`convex`] cannot tell which side of `g` such a round is on. The general
/// move refuses a round its moved edge would cross (`round_at_crossing`, #38858).
fn round_in_layer(
    k: &Kernel,
    b: &mut Brep,
    m: &Moved<'_>,
    depth: f64,
    g: FaceId,
    own: &[FaceId],
) -> Result<bool> {
    let reached = in_layer(k, b, m, depth, g)?;
    for lu in face4::upward_loopuses(b, g, false, None)? {
        let mut edges = Vec::new();
        let mut apart = true;
        for eu in eu1::loopuse_edgeuses(b, lu)? {
            let Some(e) = eu1::edge(b, eu)? else {
                continue;
            };
            let faces = edge::faces(b, e, None)?;
            apart &= !faces
                .iter()
                .any(|f| *f != g && (own.contains(f) || m.picked.contains(f)));
            edges.push(e);
        }
        if !apart {
            continue;
        }
        for e in edges {
            if reached.iter().any(|(r, _)| *r == e)
                && edge::is_tangent_edge(k, b, e, ANG_TOL_DEG, false)?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether something stands out of the body in the layer (a rod on a wall): it is not behind
/// the moved faces, though it is one piece with what is. The body itself goes down from the
/// moved faces over convex edges ([`goes_down`], `own`: a chamfer, the wall below it). What is
/// joined to it at an edge that is not convex stands out where it is the first of the body met
/// from the old plane down; under a bolt's head, or in a groove, the body is met first. But what
/// ends before the new plane between two walls that face each other (a rung between two legs, a
/// slot's floor) has nothing left to stand on: it goes with the layer.
fn stands_out(k: &Kernel, b: &mut Brep, m: &Moved<'_>, depth: f64) -> Result<bool> {
    let mut own = m.beside.clone();
    let mut next = 0;
    while let Some(&g) = own.get(next) {
        next += 1;
        for (e, f) in in_layer(k, b, m, depth, g)? {
            if !own.contains(&f) && goes_down(k, b, m, e, f)? {
                own.push(f);
            }
        }
    }
    for &g in &own {
        if round_in_layer(k, b, m, depth, g, &own)? {
            return Ok(true);
        }
    }
    let mut walls = own.clone();
    let mut feet: Vec<(FaceId, FaceId)> = Vec::new();
    next = 0;
    while let Some(&g) = walls.get(next) {
        next += 1;
        for (e, f) in in_layer(k, b, m, depth, g)? {
            if convex(k, b, e)? {
                if !walls.contains(&f) {
                    walls.push(f);
                }
            } else if !own.contains(&f) {
                feet.push((g, f));
            }
        }
    }
    let mut joined: Vec<FaceId> = Vec::new();
    for &(_, f) in &feet {
        if joined.contains(&f) {
            continue;
        }
        let (piece, past) = piece_of(k, b, m, depth, f, &own)?;
        let on = feet.iter().filter(|(_, f)| piece.contains(f));
        let on: Vec<FaceId> = on.map(|(g, _)| *g).collect();
        if past || !face_each_other(k, b, m, &on)? {
            joined.extend(piece);
        }
    }
    let query = BrepQuery::of_brep(b);
    for &f in &joined {
        let over = points_over(k, b, m, depth, f)?;
        for (i, &p) in over.iter().enumerate() {
            for &q in over.iter().skip(i + 1) {
                for part in PARTS {
                    let ray = Ray::new(p + (q - p) * part, m.way)?;
                    let Some(hit) = query.first_face_hit(k, b, ray)? else {
                        continue;
                    };
                    if hit.distance > m.tol
                        && hit.distance < depth - m.tol
                        && joined.contains(&hit.face)
                        && normal_at(k, b, hit.face, hit.uv)?
                            .is_some_and(|n| n.dot(m.way) < -PARALLEL)
                    {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}

/// The faces joined to `f` in the layer, without those of `own`, and whether an edge of them
/// reaches past the new plane.
fn piece_of(
    k: &Kernel,
    b: &Brep,
    m: &Moved<'_>,
    depth: f64,
    f: FaceId,
    own: &[FaceId],
) -> Result<(Vec<FaceId>, bool)> {
    let mut piece = vec![f];
    let mut past = false;
    let mut next = 0;
    while let Some(&g) = piece.get(next) {
        next += 1;
        for (e, f) in in_layer(k, b, m, depth, g)? {
            let at = heights(k, b, e, m.origin, m.way)?;
            past = past || at.is_some_and(|[_, high, ..]| high > depth + m.tol);
            if !own.contains(&f) && !piece.contains(&f) {
                piece.push(f);
            }
        }
    }
    Ok((piece, past))
}

/// Whether two plane faces of `walls` face each other: each lies in front of the other.
fn face_each_other(k: &Kernel, b: &Brep, m: &Moved<'_>, walls: &[FaceId]) -> Result<bool> {
    let mut planes: Vec<(Point3, Vec3)> = Vec::new();
    for &g in walls {
        let support = face_ops::surface(b, g)?.and_then(AnalyticSupport::of);
        if matches!(support, Some(AnalyticSupport::Plane { .. })) {
            planes.extend(outward(k, b, g)?);
        }
    }
    let facing = |&(p, n): &(Point3, Vec3), &(q, o): &(Point3, Vec3)| {
        n.dot(o) < -PARALLEL && (q - p).dot(n) > m.tol && (p - q).dot(o) > m.tol
    };
    Ok(planes.iter().any(|a| planes.iter().any(|z| facing(a, z))))
}

/// Points of the edges of `f` in the layer, and where they pass the new plane, seen on the old
/// plane.
fn points_over(k: &Kernel, b: &Brep, m: &Moved<'_>, depth: f64, f: FaceId) -> Result<Vec<Point3>> {
    let mut out: Vec<Point3> = Vec::new();
    for e in face4::edges(b, f, None, false, None)? {
        let Some(curve) = edge::curve(b, e)? else {
            continue;
        };
        let interval = edge::interval(b, e)?;
        let [low, high] = curve.directional_ends(k, &interval, m.way)?;
        let mut points = vec![low, high];
        let mut last: Option<(f64, f64)> = None;
        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let p = curve.evaluate_point(k, interval.evaluate(t))?;
            points.push(p);
            let past = (p - m.origin).dot(m.way) - depth;
            if let Some((mut from, was)) = last.filter(|(_, was)| was * past < 0.0) {
                let mut to = t;
                for _ in 0..50 {
                    let half = 0.5 * (from + to);
                    let p = curve.evaluate_point(k, interval.evaluate(half))?;
                    if ((p - m.origin).dot(m.way) - depth) * was > 0.0 {
                        from = half;
                    } else {
                        to = half;
                    }
                }
                points.push(curve.evaluate_point(k, interval.evaluate(to))?);
            }
            last = Some((t, past));
        }
        for p in points {
            let height = (p - m.origin).dot(m.way);
            let p = p - m.way * height;
            if height > -m.tol
                && height < depth + m.tol
                && out.iter().all(|q| (p - *q).length() > m.tol)
            {
                out.push(p);
            }
        }
    }
    Ok(out)
}

/// Whether a plane face of the body at the faces beside the moved ones (one of them, or one
/// with an edge on one) lies in the new plane, `depth` behind the moved ones.
fn lies_in(k: &Kernel, b: &Brep, m: &Moved<'_>, depth: f64) -> Result<bool> {
    let mut near: Vec<FaceId> = Vec::new();
    for &g in &m.beside {
        for e in face4::edges(b, g, None, false, None)? {
            near.extend(edge::faces(b, e, None)?);
        }
    }
    near.sort_unstable();
    near.dedup();
    near.retain(|f| !m.picked.contains(f));
    for &f in &near {
        if let Some(AnalyticSupport::Plane { placement, .. }) =
            face_ops::surface(b, f)?.and_then(AnalyticSupport::of)
        {
            let across = placement.z_axis().cross(m.n).length();
            if across <= PARALLEL {
                let Some((at, _)) = outward(k, b, f)? else {
                    continue;
                };
                if ((at - m.origin).dot(m.way) - depth).abs() <= m.tol {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// The surface of a face beside the moved ones, as the planes of the layer cut it: in the
/// coordinates of the old plane, at the height `t` along the move.
#[derive(Clone, Copy, Debug)]
enum Wall {
    /// A plane: a line along `dir` through `at + drift * t`.
    Slope { at: Vec2, drift: Vec2, dir: Vec2 },
    /// A cylinder lying along the plane, its axis at the height `mid`: the line along `dir` on
    /// the side `side` (a unit vector square to `dir`) of its axis.
    Lying {
        axis: Vec2,
        side: Vec2,
        dir: Vec2,
        mid: f64,
        radius: f64,
    },
    /// A cylinder square to the plane: a circle.
    Upright { centre: Vec2, radius: f64 },
    /// A sphere, its centre at the height `mid`: a circle.
    Ball { centre: Vec2, mid: f64, radius: f64 },
}

/// A wall's line or circle in one plane of the layer.
#[derive(Clone, Copy, Debug)]
enum Cut {
    Line { at: Vec2, dir: Vec2 },
    Circle { centre: Vec2, radius: f64 },
}

/// The z part of the cross product of two directions of the plane.
fn cross(a: Vec2, b: Vec2) -> f64 {
    a.x * b.y - a.y * b.x
}

impl Wall {
    /// The wall of `support` in the frame `plane`, whose z axis runs along the move, beside an
    /// edge through `p`. `None` for a surface whose sections are no lines or circles.
    fn of(support: &AnalyticSupport, plane: &Axis2Placement, p: Vec2) -> Option<Self> {
        let flat = |v: Vec3| Vec2::new(v.dot(plane.x_axis()), v.dot(plane.y_axis()));
        let z = plane.z_axis();
        match support {
            AnalyticSupport::Plane { placement, .. } => {
                let normal = placement.z_axis();
                let across = flat(normal);
                let s = across.length();
                if s.is_nan() || s <= PARALLEL {
                    return None;
                }
                let unit = across * (1.0 / s);
                let off = (placement.origin() - plane.origin()).dot(normal) / s;
                Some(Self::Slope {
                    at: unit * off,
                    drift: unit * (-normal.dot(z) / s),
                    dir: Vec2::new(-unit.y, unit.x),
                })
            }
            AnalyticSupport::Cylinder { placement, radius } => {
                let centre = flat(placement.origin() - plane.origin());
                let along = placement.z_axis().dot(z).abs();
                if along >= 1.0 - ALONG {
                    return Some(Self::Upright {
                        centre,
                        radius: *radius,
                    });
                }
                if along.is_nan() || along > SQUARE {
                    return None;
                }
                let dir = flat(placement.z_axis());
                let side = Vec2::new(-dir.y, dir.x);
                let on = (p - centre).dot(side) >= 0.0;
                Some(Self::Lying {
                    axis: centre,
                    side: if on { side } else { side * -1.0 },
                    dir,
                    mid: (placement.origin() - plane.origin()).dot(z),
                    radius: *radius,
                })
            }
            AnalyticSupport::Sphere { placement, radius } => Some(Self::Ball {
                centre: flat(placement.origin() - plane.origin()),
                mid: (placement.origin() - plane.origin()).dot(z),
                radius: *radius,
            }),
            _ => None,
        }
    }

    /// Whether the old plane only touches the wall.
    fn tangent(&self, tol: f64) -> bool {
        match self {
            Self::Lying { mid, radius, .. } | Self::Ball { mid, radius, .. } => {
                (mid.abs() - radius).abs() <= tol
            }
            Self::Slope { .. } | Self::Upright { .. } => false,
        }
    }

    /// The height past which no plane of the layer cuts the wall, where there is one.
    fn end(&self) -> Option<f64> {
        match self {
            Self::Lying { mid, radius, .. } | Self::Ball { mid, radius, .. } => Some(mid + radius),
            Self::Slope { .. } | Self::Upright { .. } => None,
        }
    }

    /// The height at which the wall's section turns from widening to narrowing.
    fn turns(&self) -> Option<f64> {
        match self {
            Self::Lying { mid, .. } | Self::Ball { mid, .. } => Some(*mid),
            Self::Slope { .. } | Self::Upright { .. } => None,
        }
    }

    /// The wall's cut at the height `t`, at its end within `tol` the line or point it ends in;
    /// `None` past its end.
    fn cut(&self, t: f64, tol: f64) -> Option<Cut> {
        let half = |mid: f64, radius: f64| {
            let off = (t - mid).abs();
            if (off - radius).abs() <= tol {
                return Some(0.0);
            }
            (off < radius).then(|| (radius * radius - off * off).sqrt())
        };
        Some(match *self {
            Self::Slope { at, drift, dir } => Cut::Line {
                at: at + drift * t,
                dir,
            },
            Self::Lying {
                axis,
                side,
                dir,
                mid,
                radius,
            } => Cut::Line {
                at: axis + side * half(mid, radius)?,
                dir,
            },
            Self::Upright { centre, radius } => Cut::Circle { centre, radius },
            Self::Ball {
                centre,
                mid,
                radius,
            } => Cut::Circle {
                centre,
                radius: half(mid, radius)?,
            },
        })
    }
}

/// The point where `a` and `b` meet on `side` (1 or -1) of the line through their centres, or,
/// where one is a line, of its point nearest the other's centre, and by how much they still
/// meet there (negative: by how much they miss each other, and no point). Two lines meet in
/// one point on either side. `None` for two lines that run together or circles about one
/// centre.
fn meet(a: &Cut, b: &Cut, side: f64) -> Option<(Option<Vec2>, f64)> {
    match (a, b) {
        (Cut::Line { at: p, dir: d }, Cut::Line { at: q, dir: e }) => {
            let s = cross(*d, *e);
            if s.is_nan() || s.abs() <= PARALLEL {
                return None;
            }
            Some((Some(*p + *d * (cross(*q - *p, *e) / s)), f64::INFINITY))
        }
        (Cut::Line { at, dir }, Cut::Circle { centre, radius })
        | (Cut::Circle { centre, radius }, Cut::Line { at, dir }) => {
            let foot = *at + *dir * (*centre - *at).dot(*dir);
            let off = (foot - *centre).length();
            let square = radius * radius - off * off;
            let p = (square >= 0.0).then(|| foot + *dir * (side * square.sqrt()));
            Some((p, radius - off))
        }
        (
            Cut::Circle {
                centre: c,
                radius: r,
            },
            Cut::Circle {
                centre: d,
                radius: s,
            },
        ) => {
            // the same way round whichever circle comes first
            let (c, r, d, s) = if (c.x, c.y) <= (d.x, d.y) {
                (c, r, d, s)
            } else {
                (d, s, c, r)
            };
            let between = *d - *c;
            let l = between.length();
            if l.is_nan() || l <= PARALLEL {
                return None;
            }
            let unit = between * (1.0 / l);
            let x = (l * l + r * r - s * s) / (2.0 * l);
            let square = r * r - x * x;
            let p = (square >= 0.0)
                .then(|| *c + unit * x + Vec2::new(-unit.y, unit.x) * (side * square.sqrt()));
            Some((p, (r + s - l).min(l - (r - s).abs())))
        }
    }
}

/// The side ([`meet`]) of the corner at `v` of `a` and `b`; `None` where they touch there, within
/// the tolerance.
fn corner(a: &Cut, b: &Cut, v: Vec2, tol: f64) -> Option<f64> {
    let (one, other) = (meet(a, b, 1.0)?.0?, meet(a, b, -1.0)?.0?);
    let lines = matches!((a, b), (Cut::Line { .. }, Cut::Line { .. }));
    if !(lines || (one - other).length() > 2.0 * tol) {
        return None;
    }
    let first = (one - v).length() <= (other - v).length();
    Some(if first { 1.0 } else { -1.0 })
}

/// A side of the moved faces' outline: what lies on one wall between two corners.
#[derive(Clone, Copy, Debug)]
struct Side {
    /// The surface of the face beside it.
    support: AnalyticSupport,
    /// That surface in the layer.
    wall: Wall,
    /// Its start and end in the old plane, in the loop's order.
    ends: [Vec2; 2],
    /// A straight side's way along its wall's `dir` (1 or -1); a round one's sense (1:
    /// counterclockwise).
    sense: f64,
    /// How far a round side goes round, in radians, a whole circle 2 pi; 0 for a straight one.
    sweep: f64,
    /// The side ([`meet`]) of the corner where it starts, with the side before it.
    start: f64,
}

/// A side as it lies in one plane of the layer.
#[derive(Clone, Copy, Debug)]
struct Piece {
    cut: Cut,
    ends: [Vec2; 2],
    sense: f64,
    sweep: f64,
    /// Whether it has just closed to nothing.
    closed: bool,
}

/// The angle from `a` round to `b` the way `sense` goes, in `[0, 2 pi)`.
fn round(a: Vec2, b: Vec2, sense: f64) -> f64 {
    let t = sense * det::atan2(cross(a, b), a.dot(b));
    if t < 0.0 {
        t + TAU
    } else {
        t
    }
}

impl Piece {
    /// Whether the point `p` of the piece's line or circle lies on the piece, farther than
    /// `tol` from its ends.
    fn holds(&self, p: Vec2, tol: f64) -> bool {
        let [a, b] = self.ends;
        if self.sweep >= TAU {
            return true;
        }
        (p - a).length() > tol
            && (p - b).length() > tol
            && match self.cut {
                Cut::Line { .. } => (p - a).dot(b - a) > 0.0 && (p - b).dot(a - b) > 0.0,
                Cut::Circle { centre, .. } => {
                    round(a - centre, p - centre, self.sense) < self.sweep
                }
            }
    }

    /// The middle of the piece.
    fn middle(&self) -> Vec2 {
        let [a, b] = self.ends;
        match self.cut {
            Cut::Line { .. } => (a + b) * 0.5,
            Cut::Circle { centre, .. } => {
                centre + (a - centre).rotate(0.5 * self.sense * self.sweep)
            }
        }
    }

    /// Whether two pieces lie on one line or circle.
    fn runs_on(&self, o: &Self, tol: f64) -> bool {
        match (&self.cut, &o.cut) {
            (Cut::Line { at, dir }, Cut::Line { at: p, dir: d }) => {
                cross(*dir, *d).abs() <= PARALLEL && cross(*p - *at, *dir).abs() <= tol
            }
            (
                Cut::Circle { centre, radius },
                Cut::Circle {
                    centre: c,
                    radius: r,
                },
            ) => (*centre - *c).length() <= tol && (radius - r).abs() <= tol,
            _ => false,
        }
    }

    /// Whether two pieces on one line or circle have the outline's inside on the same side.
    fn runs_with(&self, o: &Self) -> bool {
        let same = match (&self.cut, &o.cut) {
            (Cut::Line { dir, .. }, Cut::Line { dir: d, .. }) => dir.dot(*d),
            _ => 1.0,
        };
        self.sense * o.sense * same > 0.0
    }

    /// Whether an end or the middle of one of two pieces lies on the other, off its ends.
    fn laid_on(&self, o: &Self, tol: f64) -> bool {
        let over = |x: &Self, y: &Self| {
            let [a, b] = x.ends;
            [a, b, x.middle()].into_iter().any(|p| y.holds(p, tol))
        };
        over(self, o) || over(o, self)
    }

    /// Whether two pieces only touch: they run over each other with the outline's inside on
    /// either side, or one ends on the other.
    fn touches(&self, o: &Self, tol: f64) -> bool {
        if self.runs_on(o, tol) {
            return !self.runs_with(o) && self.laid_on(o, tol);
        }
        let ends_on = |x: &Self, y: &Self| {
            let off = |p: Vec2| match y.cut {
                Cut::Line { at, dir } => cross(p - at, dir).abs(),
                Cut::Circle { centre, radius } => ((p - centre).length() - radius).abs(),
            };
            x.sweep < TAU && x.ends.iter().any(|&p| off(p) <= tol && y.holds(p, tol))
        };
        ends_on(self, o) || ends_on(o, self)
    }

    /// Whether two pieces cross between their ends, or run over each other with the outline's
    /// inside on one side of both.
    fn crosses(&self, o: &Self, tol: f64) -> bool {
        if self.runs_on(o, tol) {
            return self.runs_with(o) && self.laid_on(o, tol);
        }
        [1.0, -1.0].into_iter().any(|side| {
            meet(&self.cut, &o.cut, side).is_some_and(|(p, room)| {
                room > tol && p.is_some_and(|p| self.holds(p, tol) && o.holds(p, tol))
            })
        })
    }
}

/// Whether the point `p` lies inside the closed `outline`: inside the polygon of its corners,
/// but for what lies between a round side and its chord, where it is the other way round.
fn inside(outline: &[Piece], p: Vec2) -> bool {
    let mut odd = false;
    for side in outline {
        let [a, b] = side.ends.map(|e| e - p);
        if side.sweep < TAU && (a.y > 0.0) != (b.y > 0.0) {
            odd ^= (cross(a, b) > 0.0) == (b.y > a.y);
        }
        if let Cut::Circle { centre, radius } = side.cut {
            let past = side.sweep >= TAU || cross(b - a, a) * side.sense > 0.0;
            odd ^= past && (p - centre).length() < radius;
        }
    }
    odd
}

/// The sides of the loop `lu` of a moved face, in the frame `plane` of the move. `None` where a
/// face beside it has no [`Wall`], or two of them touch at a corner.
fn sides(
    k: &Kernel,
    b: &Brep,
    m: &Moved<'_>,
    lu: LoopuseId,
    plane: &Axis2Placement,
) -> Result<Option<Vec<Side>>> {
    let flat = |p: Point3| {
        let v = p - plane.origin();
        Vec2::new(v.dot(plane.x_axis()), v.dot(plane.y_axis()))
    };
    let mut sides: Vec<Side> = Vec::new();
    for eu in eu1::loopuse_edgeuses(b, lu)? {
        let Some(e) = eu1::edge(b, eu)? else {
            return Ok(None);
        };
        let beside = edge::faces(b, e, None)?;
        let beside = beside.into_iter().find(|g| !m.picked.contains(g));
        let (Some(g), Some(curve)) = (beside, edge::curve(b, e)?) else {
            return Ok(None);
        };
        let interval = edge::interval(b, e)?;
        let at = |s: f64| curve.evaluate_point(k, interval.evaluate(s)).map(flat);
        let (mut ends, middle) = ([at(0.0)?, at(1.0)?], at(0.5)?);
        if eu1::orientation(b, eu)? != OrientType::Same {
            ends.reverse();
        }
        let support = face_ops::surface(b, g)?.and_then(AnalyticSupport::of);
        let wall = support.and_then(|s| Wall::of(&s, plane, middle));
        let cut = wall.and_then(|w| w.cut(0.0, m.tol));
        let (Some(support), Some(wall), Some(cut)) = (support, wall, cut) else {
            return Ok(None);
        };
        let [p, q] = ends;
        let (sense, sweep) = match cut {
            Cut::Line { dir, .. } => (if (q - p).dot(dir) >= 0.0 { 1.0 } else { -1.0 }, 0.0),
            Cut::Circle { .. } if (p - q).length() <= m.tol => (1.0, TAU),
            Cut::Circle { centre, .. } => {
                let whole = round(p - centre, q - centre, 1.0);
                if round(p - centre, middle - centre, 1.0) < whole {
                    (1.0, whole)
                } else {
                    (-1.0, TAU - whole)
                }
            }
        };
        let side = Side {
            support,
            wall,
            ends,
            sense,
            sweep,
            start: 1.0,
        };
        // an edge that goes on along the wall of the one before it is the same side
        match sides.last_mut() {
            Some(last) if last.goes_on(&side, m.tol) => {
                last.ends = [last.ends[0], q];
                last.sweep += sweep;
            }
            _ => sides.push(side),
        }
    }
    if let [first, .., last] = sides.as_mut_slice() {
        if last.goes_on(first, m.tol) {
            first.ends = [last.ends[0], first.ends[1]];
            first.sweep += last.sweep;
            sides.pop();
        }
    }
    if let [whole] = sides.as_mut_slice() {
        // (a loop on one wall goes round it: no line does)
        whole.sweep = TAU;
        return Ok(matches!(whole.wall.cut(0.0, m.tol), Some(Cut::Circle { .. })).then_some(sides));
    }
    let before: Vec<Option<Cut>> = sides.iter().map(|s| s.wall.cut(0.0, m.tol)).collect();
    let last = before.len().saturating_sub(1);
    for (side, cut) in sides.iter_mut().zip(before.iter().cycle().skip(last)) {
        let cuts = cut.as_ref().zip(side.wall.cut(0.0, m.tol));
        let Some(start) = cuts.and_then(|(x, y)| corner(x, &y, side.ends[0], m.tol)) else {
            return Ok(None);
        };
        side.start = start;
    }
    Ok((!sides.is_empty()).then_some(sides))
}

impl Side {
    /// Whether `next`, the side after it, lies on the same wall.
    fn goes_on(&self, next: &Self, tol: f64) -> bool {
        same_surface(&self.support, &next.support, tol)
            && match (self.wall, next.wall) {
                (Wall::Lying { side: a, .. }, Wall::Lying { side: b, .. }) => a.dot(b) > 0.0,
                _ => true,
            }
    }
}

/// The angle at `centre` of a round side's corner `p` with `other`, from a direction that does
/// not turn as the plane moves and that the corner never passes while the two meet.
fn lean(p: Vec2, centre: Vec2, other: &Cut, start: f64) -> f64 {
    let fixed = match other {
        Cut::Line { dir, .. } => *dir * start,
        Cut::Circle { centre: c, .. } => *c - centre,
    };
    let v = p - centre;
    det::atan2(cross(fixed, v), fixed.dot(v))
}

/// One loop's corners in one plane of the layer: each side's cut and where it starts.
fn corners(sides: &[Side], t: f64, tol: f64) -> std::result::Result<Vec<(Cut, Vec2)>, Passed> {
    let cuts: Option<Vec<Cut>> = sides.iter().map(|s| s.wall.cut(t, tol)).collect();
    let cuts = cuts.ok_or(Passed::Untold)?;
    let last = cuts.len().saturating_sub(1);
    let mut out = Vec::new();
    for ((side, cut), before) in sides.iter().zip(&cuts).zip(cuts.iter().cycle().skip(last)) {
        let at = match cut {
            Cut::Circle { centre, radius } if side.sweep >= TAU => {
                Some(*centre + Vec2::new(*radius, 0.0))
            }
            _ => {
                let (p, room) = meet(before, cut, side.start).ok_or(Passed::Untold)?;
                if room < -tol {
                    return Err(Passed::Event(FlatEvent::EdgeEnds));
                }
                p
            }
        };
        out.push((*cut, at.ok_or(Passed::Untold)?));
    }
    Ok(out)
}

/// Why an outline is followed no further.
enum Passed {
    /// It passes this event.
    Event(FlatEvent),
    /// It ends on one, within the tolerance, or cannot be read.
    Untold,
}

/// Whether the outline turns one way at the start of the straight side `i` and the other way at
/// its end, between two straight sides (a top creased in a valley, beside an outside corner).
/// Where such a side closes, the cells of the layer past it are told two ways; the general move
/// lets the two sides beside it meet.
fn zigzag(sides: &[Side], i: usize) -> bool {
    let n = sides.len();
    let way = |j: usize| {
        let side = sides.get(j % n).filter(|s| s.sweep == 0.0)?;
        Some(side.ends[1] - side.ends[0])
    };
    match (way(i + n - 1), way(i), way(i + 1)) {
        (Some(a), Some(s), Some(z)) => cross(a, s) * cross(s, z) < 0.0,
        _ => false,
    }
}

/// The sides of one loop in the plane at the height `t`.
fn pieces(sides: &[Side], t: f64, tol: f64) -> std::result::Result<Vec<Piece>, Passed> {
    let was = corners(sides, 0.0, tol)?;
    let now = corners(sides, t, tol)?;
    let next = |i: usize| if i + 1 < sides.len() { i + 1 } else { 0 };
    let last = sides.len().saturating_sub(1);
    let mut out = Vec::new();
    let mut ended = false;
    for (i, side) in sides.iter().enumerate() {
        let before = if i == 0 { last } else { i - 1 };
        let at = |of: &[(Cut, Vec2)], i: usize| of.get(i).copied().ok_or(Passed::Untold);
        let (cut, a) = at(&now, i)?;
        let (_, b) = match cut {
            // (a whole circle: the point across from its start)
            Cut::Circle { centre, .. } if side.sweep >= TAU => (cut, centre * 2.0 - a),
            _ => at(&now, next(i))?,
        };
        let (length, sweep) = match cut {
            Cut::Line { dir, .. } => ((b - a).dot(dir) * side.sense, 0.0),
            Cut::Circle { radius, .. } if side.sweep >= TAU => (radius, TAU),
            Cut::Circle { centre, radius } => {
                // how far round each end went, from a direction that stands still
                let turn = |corner: usize, with: usize| {
                    let start = sides.get(corner).ok_or(Passed::Untold)?.start;
                    let now = lean(at(&now, corner)?.1, centre, &at(&now, with)?.0, start);
                    let was = lean(at(&was, corner)?.1, centre, &at(&was, with)?.0, start);
                    Ok(now - was)
                };
                let sweep = side.sweep + side.sense * (turn(next(i), next(i))? - turn(i, before)?);
                (radius * sweep.min(TAU - sweep), sweep)
            }
        };
        if length < -tol {
            if zigzag(sides, i) {
                return Err(Passed::Untold);
            }
            ended = true;
        }
        out.push(Piece {
            cut,
            ends: [a, b],
            sense: side.sense,
            sweep,
            closed: length <= tol,
        });
    }
    if ended {
        return Err(Passed::Event(FlatEvent::EdgeEnds));
    }
    Ok(out)
}

/// [`flat_event`] outward: what the outline of the moved faces, on the surfaces of the faces
/// beside them, passes on the way.
fn passed(k: &Kernel, b: &Brep, m: &Moved<'_>, depth: f64) -> Result<Option<FlatEvent>> {
    let plane = super::frame(m.origin, m.way);
    let mut loops: Vec<Vec<Side>> = Vec::new();
    for &f in m.picked {
        for lu in face4::upward_loopuses(b, f, false, None)? {
            let Some(sides) = sides(k, b, m, lu, &plane)? else {
                return Ok(None);
            };
            loops.push(sides);
        }
    }
    let walls = || loops.iter().flatten().map(|s| s.wall);
    // (a round the faces run into, tangent to them from below or, in a bend, from above: the
    // general move carries it)
    if walls().any(|w| w.tangent(m.tol)) {
        return Ok(None);
    }
    let end = walls().filter_map(|w| w.end()).min_by(f64::total_cmp);
    if let Some(largest) = end.filter(|&end| end < depth - m.tol) {
        return Ok(Some(FlatEvent::WallEnds { largest }));
    }
    let mut heights: Vec<f64> = walls().filter_map(|w| w.turns()).collect();
    heights.retain(|&t| t > 0.0 && t < depth);
    heights.sort_by(f64::total_cmp);
    heights.dedup();
    heights.push(depth);
    let at = |t: f64| loops.iter().map(|l| pieces(l, t, m.tol)).collect();
    let was: std::result::Result<Vec<Vec<Piece>>, Passed> = at(0.0);
    let Ok(was) = was else {
        return Ok(None);
    };
    for t in heights {
        let now: Vec<Vec<Piece>> = match at(t) {
            Ok(now) => now,
            Err(Passed::Event(event)) => return Ok(Some(event)),
            Err(Passed::Untold) => return Ok(None),
        };
        let pair = |how: fn(&Piece, &Piece, f64) -> bool| {
            apart(&now).iter().any(|(p, q)| how(p, q, m.tol))
        };
        if pair(Piece::crosses) || turned_out(&was, &now) {
            return Ok(Some(FlatEvent::EdgesCross));
        }
        if now.iter().flatten().any(|p| p.closed) {
            // (one that closes at the new plane, where two others just touch or the two it
            // parted run on as one line or circle: the general move knows that place)
            let joined = t >= depth - m.tol && parted_run_on(&now, m.tol);
            let told = !joined && (t < depth || !pair(Piece::touches));
            return Ok(told.then_some(FlatEvent::EdgeEnds));
        }
    }
    Ok(None)
}

/// Whether the two sides beside each side of the loops `now` that has closed to nothing lie on
/// one line or circle, the outline's inside on the same side of both.
fn parted_run_on(now: &[Vec<Piece>], tol: f64) -> bool {
    now.iter().all(|one| {
        let before = one.iter().cycle().skip(one.len().saturating_sub(1));
        let after = one.iter().cycle().skip(1);
        one.iter()
            .zip(before.zip(after))
            .all(|(p, (a, z))| !p.closed || (a.runs_on(z, tol) && a.runs_with(z)))
    })
}

/// Each two sides of the loops `now` that are not beside each other; one that has closed to
/// nothing is none, and those it parted are beside each other.
fn apart(now: &[Vec<Piece>]) -> Vec<(&Piece, &Piece)> {
    let mut seen: Vec<(usize, usize, &Piece)> = Vec::new();
    let mut out = Vec::new();
    for (i, one) in now.iter().enumerate() {
        let one: Vec<&Piece> = one.iter().filter(|p| !p.closed).collect();
        for (x, &p) in one.iter().enumerate() {
            for &(j, y, q) in &seen {
                if !(i == j && (x == y + 1 || (y == 0 && x + 1 == one.len()))) {
                    out.push((p, q));
                }
            }
            seen.push((i, x, p));
        }
    }
    out
}

/// Whether one of the loops `now` lies no more inside or outside another as it `was`: all its
/// corners, as one may touch the other loop.
fn turned_out(was: &[Vec<Piece>], now: &[Vec<Piece>]) -> bool {
    (0..now.len()).any(|i| {
        (0..now.len()).any(|j| {
            let lies = |of: &[Vec<Piece>]| -> Option<Vec<bool>> {
                let (one, other) = (of.get(i)?, of.get(j)?);
                let ends = one.iter().flat_map(|p| p.ends);
                Some(ends.map(|p| inside(other, p)).collect())
            };
            let turned = lies(was)
                .zip(lies(now))
                .map(|(was, now)| was.iter().zip(&now).all(|(was, now)| was != now));
            i != j && turned == Some(true)
        })
    })
}

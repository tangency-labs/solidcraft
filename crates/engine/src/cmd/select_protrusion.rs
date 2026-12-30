//! `select.protrusion`: the faces of the boss, rib or other shape that stands out of a part, from
//! one of them (#18101), on the body's exact faces and edges.
//!
//! The part is cut into patches along the edges where its surface turns inward: the sharp ones, and
//! the smooth ones a round at a foot begins and ends with. The rim of a hole in a face parts the
//! hole's wall from that face too, so a hole through a boss and its base joins the two no more than
//! the foot does. What is left between those edges is the base, a boss on it, a step on that boss,
//! the ring of a chamfer at its foot, and so on. The patch with the largest area is the base; what
//! still hangs together with the picked face once the base is taken away stands out of it. In a pocket
//! its floor is the base instead.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::vec_geom::nearest_point;
use cad_geom::vector::distance_along;
use solidcraft_kernel::api::topology::TopoLoop;
use solidcraft_kernel::query::Query;

use crate::kernel::Body;

/// Faces that turn by no more than this across an edge (radians, 1°) meet smoothly there.
const SMOOTH: f64 = std::f64::consts::PI / 180.0;

/// Why the picked faces are of no protrusion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    /// The body turns inward nowhere, or only where the parts are joined another way round too, as
    /// by a side they share.
    OnePiece,
    /// The picked face is of the base the others stand on.
    Base,
    /// The picked face is of a hole or a pocket.
    Hollow,
}

/// How two faces meet at an edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Meeting {
    /// They are of one patch.
    Joined,
    /// They turn inward to each other.
    Inward,
    /// The edge is on the rim of a hole in one of them.
    Rim,
}

struct Edge {
    faces: [usize; 2],
    meeting: Meeting,
    /// Which of `faces` have it on an inner loop.
    inner: [bool; 2],
}

/// The faces of the protrusions the faces `picked` of `body` are of, in the body's order.
pub(super) fn faces(body: &Body, picked: &[usize]) -> crate::Result<Result<Vec<usize>, Refusal>> {
    let query = Query::of(body);
    let edges = meetings(&query, (body.ray_tolerance().max(body.size() * 1e-9) * 10.0).max(1e-9), body.size());
    let mut areas = Vec::new();
    for f in 0..query.face_count() {
        areas.push(body.face_area(f)?.unwrap_or(0.0));
    }
    let mut out = BTreeSet::new();
    for &f in picked {
        match protrusion(&areas, &edges, f) {
            Ok(faces) => out.extend(faces),
            Err(refusal) => return Ok(Err(refusal)),
        }
    }
    Ok(Ok(out.into_iter().collect()))
}

/// How the faces of the body meet, at each edge between two of them.
fn meetings(query: &Query<'_>, accept: f64, size: f64) -> Vec<Edge> {
    let mut inner: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut around: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for f in 0..query.face_count() {
        for (l, lp) in query.face_loops(f).unwrap_or_default().iter().enumerate() {
            if let TopoLoop::Edges(edges) = lp {
                for (e, _) in edges {
                    around.entry(f).or_default().push(*e as usize);
                    if l > 0 {
                        inner.insert((f, *e as usize));
                    }
                }
            }
        }
    }
    let every: BTreeSet<usize> = around.values().flatten().copied().collect();
    let edge = |e: &usize| {
        let &[a, b] = query.edge_faces(*e).as_slice() else { return None };
        if a == b {
            return None;
        }
        let on_inner = [inner.contains(&(a, *e)), inner.contains(&(b, *e))];
        let meeting = match query.sharp_edge_side(*e, SMOOTH, accept) {
            Some(false) => Meeting::Inward,
            Some(true) if on_inner.contains(&true) => Meeting::Rim,
            Some(true) => Meeting::Joined,
            None if rises(query, &around, *e, a, b, size) || rises(query, &around, *e, b, a, size) => Meeting::Inward,
            None if on_inner.contains(&true) => Meeting::Rim,
            None => Meeting::Joined,
        };
        Some(Edge { faces: [a, b], meeting, inner: on_inner })
    };
    every.iter().filter_map(edge).collect()
}

/// Whether the face `to` rises out of the side `from` faces to, past the edge `e` they meet at
/// smoothly, as a round at a foot does: its other edges, where they are nearest to the middle of
/// `e`, are in front of `from`.
fn rises(query: &Query<'_>, around: &BTreeMap<usize, Vec<usize>>, e: usize, from: usize, to: usize, size: f64) -> bool {
    let side = || {
        let [t0, t1] = query.edge_interval(e)?;
        let (at, _) = query.edge_at(e, 0.5 * (t0 + t1))?;
        let normal = query.face_normal(from, query.face_uv(from, at, size * 1e-3)?)?;
        let (mut most, mut least) = (0.0_f64, 0.0_f64);
        for other in around.get(&to)?.iter().filter(|other| **other != e) {
            let points = query.edge_points(*other, size * 1e-4)?;
            let near = nearest_point(points, at).and_then(|t| query.edge_at(*other, t))?.0;
            let off = distance_along(near.into(), at.into(), normal.into());
            (most, least) = (most.max(off), least.min(off));
        }
        Some(most > size * 1e-6 && most > -least)
    };
    side().unwrap_or(false)
}

/// The faces that stand out of the rest with the face `picked`, from the faces' areas and how they
/// meet.
fn protrusion(areas: &[f64], edges: &[Edge], picked: usize) -> Result<Vec<usize>, Refusal> {
    let patch = pieces(areas.len(), edges.iter().filter(|e| e.meeting == Meeting::Joined).map(|e| e.faces));
    let mut size: BTreeMap<usize, f64> = BTreeMap::new();
    for (p, a) in patch.iter().zip(areas) {
        *size.entry(*p).or_insert(0.0) += a;
    }
    let largest = |but: Option<usize>| size.iter().filter(|(p, _)| Some(**p) != but).max_by(|a, b| a.1.total_cmp(b.1)).map(|(p, _)| *p);
    let of = |f: usize| patch.get(f).copied();
    // What hangs together with the picked face once the patch `base` is gone, with the edges it
    // meets that patch at.
    let beyond = |base: usize| {
        let apart = pieces(areas.len(), edges.iter().map(|e| e.faces).filter(|f| f.iter().all(|f| of(*f) != Some(base))));
        // the pieces take in the patches whole: their joined edges are among the edges kept
        let piece = apart.get(picked).copied();
        let member = |f: usize| of(f) != Some(base) && apart.get(f).copied() == piece;
        let faces: Vec<usize> = (0..areas.len()).filter(|f| member(*f)).collect();
        // the side of each foot edge that is the base's
        let foot: Vec<(&Edge, usize)> = edges
            .iter()
            .filter_map(|e| match e.faces.map(member) {
                [true, false] if of(e.faces[1]) == Some(base) => Some((e, 1)),
                [false, true] if of(e.faces[0]) == Some(base) => Some((e, 0)),
                _ => None,
            })
            .collect();
        (faces, foot)
    };
    let main = largest(None).filter(|_| size.len() > 1).ok_or(Refusal::OnePiece)?;
    let own = of(picked);
    if own != Some(main) {
        // The largest patch can itself stand in a face of the picked one, as a post on its plate.
        let apart = pieces(areas.len(), edges.iter().map(|e| e.faces).filter(|f| f.iter().all(|f| of(*f) != own)));
        let under = |e: &Edge, side: usize| {
            let [Some(ours), Some(theirs)] = [e.faces.get(side), e.faces.get(1 - side)] else { return false };
            of(*ours) == own && e.inner.get(side) == Some(&true) && apart.get(*theirs) == apart.get(main)
        };
        if edges.iter().any(|e| e.meeting == Meeting::Inward && (under(e, 0) || under(e, 1))) {
            return Err(Refusal::Base);
        }
        let (faces, foot) = beyond(main);
        if foot.iter().any(|(e, _)| e.meeting == Meeting::Inward) {
            return Ok(faces);
        }
        // In a pocket the floor is the base of what stands on it: the most that stands in one patch.
        let on_floor = |floor: usize| {
            let (faces, foot) = beyond(floor);
            let apart = faces.iter().all(|f| of(*f) != Some(main));
            (apart && Some(floor) != own && stands(&foot)).then_some(faces)
        };
        return size.keys().filter_map(|p| on_floor(*p)).max_by_key(Vec::len).ok_or(Refusal::Hollow);
    }
    // A post can be larger than the plate it stands on: its foot is then inside a face of the plate.
    let base = largest(Some(main)).ok_or(Refusal::Base)?;
    let (faces, foot) = beyond(base);
    if stands(&foot) { Ok(faces) } else { Err(Refusal::Base) }
}

/// Whether what meets its base at the edges `foot`, each with the base's side of it, stands inside
/// the base's faces. A hole through both is no part of that.
fn stands(foot: &[(&Edge, usize)]) -> bool {
    let inside = |(e, side): &(&Edge, usize)| e.meeting == Meeting::Inward && e.inner.get(*side) == Some(&true);
    foot.iter().any(inside) && foot.iter().all(|f| inside(f) || f.0.meeting == Meeting::Rim)
}

/// For each of `count` things, the first of the piece it is in, where `joined` holds pairs of one
/// piece.
fn pieces(count: usize, joined: impl Iterator<Item = [usize; 2]>) -> Vec<usize> {
    let mut beside: Vec<Vec<usize>> = vec![Vec::new(); count];
    for [a, b] in joined {
        for (from, to) in [(a, b), (b, a)] {
            if let Some(list) = beside.get_mut(from) {
                list.push(to);
            }
        }
    }
    let mut piece: Vec<Option<usize>> = vec![None; count];
    for first in 0..count {
        let mut open = vec![first];
        while let Some(at) = open.pop() {
            let Some(slot @ None) = piece.get_mut(at) else { continue };
            *slot = Some(first);
            open.extend(beside.get(at).into_iter().flatten());
        }
    }
    piece.into_iter().enumerate().map(|(i, p)| p.unwrap_or(i)).collect()
}

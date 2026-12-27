//! Where a blend on a surface body ends beside a face it does not reach (#41728).
//!
//! What a blend takes off a body is walked face by face from the strips beside its rails, and the
//! walk stops at the edges the blend has in common with the body. On a solid the blend is cut off by
//! the faces at its ends, so those edges close the walk in. On a surface body a face can be joined to
//! the strip's end and lie wholly behind the blend: nothing cuts it, so the walk went through it and
//! back round the rail into what the body keeps. The strip's own end edge bounds what comes off there.

use std::collections::BTreeSet;

use crate::error::Result;
use crate::geom::tol::ANG_TOL_RAD;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::topology::edgeuse::{
    p1 as eu1,
    p2::BinormalEval,
    p3::{evaluate_binormal, BinormalOptions},
};
use crate::topology::{edge, topology_traverser::face_edges, Brep, EdgeId, FaceId, VertexId};

/// The edges of the surface body `target` to stop the walk at, besides the marked ones: each lies at
/// an end of an edge of `picked` (the blended edges as the body has them now) between a face the
/// blend takes off and one that has no marked edge, from which unmarked edges lead to a face the
/// blend keeps.
///
/// A face taken off is one of a picked edge's faces, or one joined to such a face by an unmarked edge
/// that has a marked edge of its own: the bit the blend cuts off a wall it ends in. A face kept is
/// one across a marked edge of those. Where a face taken off is itself joined to a kept one, no edge
/// parts the two, and there is none to stop at: the trim then says so. Nor is there one where the
/// face beyond stands on the blend's own side ([`stands_behind`]): the blend should have cut it.
///
/// # Errors
/// Those of the topology queries.
pub(super) fn sheet_end_edges(
    k: &Kernel,
    target: &mut Brep,
    picked: &[EdgeId],
    marked: impl Fn(EdgeId) -> bool,
) -> Result<Vec<EdgeId>> {
    let mut ends: BTreeSet<VertexId> = BTreeSet::new();
    let mut taken: Vec<FaceId> = Vec::new();
    for &edge in picked {
        let (start, end) = edge::start_end_vertices(target, edge)?;
        ends.extend(start.into_iter().chain(end));
        for face in edge::faces(target, edge, None)? {
            if !taken.contains(&face) {
                taken.push(face);
            }
        }
    }
    let mut kept: BTreeSet<FaceId> = BTreeSet::new();
    let mut beside: Vec<(EdgeId, FaceId, FaceId)> = Vec::new();
    let mut next = 0;
    while let Some(&face) = taken.get(next) {
        next += 1;
        for edge in face_edges(target, face)? {
            for other in edge::faces(target, edge, None)? {
                if other == face {
                    continue;
                }
                if marked(edge) {
                    kept.insert(other);
                } else if face_edges(target, other)?.into_iter().any(&marked) {
                    if !taken.contains(&other) {
                        taken.push(other);
                    }
                } else {
                    beside.push((edge, face, other));
                }
            }
        }
    }
    if taken.iter().any(|face| kept.contains(face)) {
        return Ok(Vec::new());
    }
    let mut stops = Vec::new();
    for (edge, face, beyond) in beside {
        if stops.contains(&edge) || !leads_to(target, beyond, &taken, &kept, &marked)? {
            continue;
        }
        let (start, end) = edge::start_end_vertices(target, edge)?;
        let Some(end) = [start, end]
            .into_iter()
            .flatten()
            .find(|v| ends.contains(v))
        else {
            continue;
        };
        if stands_behind(k, target, picked, end, edge, face, beyond)? {
            stops.push(edge);
        }
    }
    Ok(stops)
}

/// Whether unmarked edges lead from the face `from` to one of `kept`, not through `taken`.
fn leads_to(
    target: &Brep,
    from: FaceId,
    taken: &[FaceId],
    kept: &BTreeSet<FaceId>,
    marked: &impl Fn(EdgeId) -> bool,
) -> Result<bool> {
    let mut seen = BTreeSet::from([from]);
    let mut stack = vec![from];
    while let Some(face) = stack.pop() {
        if kept.contains(&face) {
            return Ok(true);
        }
        for edge in face_edges(target, face)? {
            if marked(edge) {
                continue;
            }
            for other in edge::faces(target, edge, None)? {
                if !taken.contains(&other) && seen.insert(other) {
                    stack.push(other);
                }
            }
        }
    }
    Ok(false)
}

/// Whether the face `beyond`, joined along `edge` to the face `face` the blend takes off, leaves
/// `face` at the vertex `end` away from the blend, or runs on in its direction. The blend lies on
/// the side of `face` that the picked edge's other face is on, or, where `face` is no face of the
/// picked edge that ends at `end` but the wall there, on the side the edge itself is on.
///
/// # Errors
/// Those of the topology queries and the evaluations.
fn stands_behind(
    k: &Kernel,
    target: &mut Brep,
    picked: &[EdgeId],
    end: VertexId,
    edge: EdgeId,
    face: FaceId,
    beyond: FaceId,
) -> Result<bool> {
    for &pick in picked {
        let (start, last) = edge::start_end_vertices(target, pick)?;
        if start != Some(end) && last != Some(end) {
            continue;
        }
        let faces = edge::faces(target, pick, None)?;
        let towards = if faces.contains(&face) {
            let Some(&other) = faces.iter().find(|f| **f != face) else {
                return Ok(false);
            };
            at_vertex(k, target, pick, other, end)?.map(|at| at.binormal)
        } else {
            along_from(k, target, pick, end)?
        };
        let (Some(towards), Some(own), Some(away)) = (
            towards,
            at_vertex(k, target, edge, face, end)?,
            at_vertex(k, target, edge, beyond, end)?,
        ) else {
            return Ok(false);
        };
        let blend_side = own.face_normal.dot(towards);
        let beyond_side = own.face_normal.dot(away.binormal);
        return Ok(blend_side != 0.0 && beyond_side * blend_side.signum() <= ANG_TOL_RAD);
    }
    Ok(false)
}

/// The directions of `edge` and of its face `face` at the edge's end `vertex`; `None` where that
/// face does not use the edge.
fn at_vertex(
    k: &Kernel,
    target: &mut Brep,
    edge: EdgeId,
    face: FaceId,
    vertex: VertexId,
) -> Result<Option<BinormalEval>> {
    let interval = target.edge(edge)?.interval;
    let starts = edge::start_vertex(target, edge)? == Some(vertex);
    let at = if starts {
        interval.min()
    } else {
        interval.max()
    };
    for used in edge::edgeuses(target, edge, None, None)? {
        if eu1::face(target, used)? == Some(face) {
            return evaluate_binormal(k, target, used, at, true, &BinormalOptions::default())
                .map(Some);
        }
    }
    Ok(None)
}

/// The direction of `edge` away from its end `vertex`.
fn along_from(k: &Kernel, target: &Brep, edge: EdgeId, vertex: VertexId) -> Result<Option<Vec3>> {
    let interval = target.edge(edge)?.interval;
    let starts = edge::start_vertex(target, edge)? == Some(vertex);
    let Some(curve) = target.edge(edge)?.curve.as_ref() else {
        return Ok(None);
    };
    let at = if starts {
        interval.min()
    } else {
        interval.max()
    };
    let tangent = curve.evaluate(k, at, 1, starts, true)?.get(1).copied();
    Ok(tangent.map(|t| if starts { t } else { -t }))
}

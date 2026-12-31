//! (not in the fork) A moved plane's edge that a hole or a boss cuts in two, and the corners there.
//!
//! The plane meets the face beside it in one line, and the wall of a hole or a boss stands across
//! that line. Moved until the line has passed the whole wall, the plane and the face beside it meet
//! in front of it or behind it, and the two pieces of the edge are one again. The local operation
//! keeps every edge, so it cannot join them. It is refused there, or it leaves each corner where it
//! was: between the old corners a fin of the face beside the plane stays up, on two walls that were
//! no faces of the body (tangency-labs/solidcraft#43401).
//!
//! Each such corner is on three faces, and none of them meets the plane smoothly. The two that stay
//! meet it in its new place somewhere else, so no vertex of a right result is where the corner was
//! ([`corner_left`]). The move is then made with the hole filled or the boss taken off, which goes
//! back after it (`through_holes`).

use std::collections::BTreeMap;

use super::{edge, face_across, face_edges, vertex, TANGENCY_TOL_DEG};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::offset::offset_executive::consumed;
use crate::topology::{Brep, EdgeId, FaceId, VertexId};

/// A corner at the end of a piece of a cut edge: where it is, and the face that ends the piece.
#[derive(Clone, Copy)]
pub(super) struct CutCorner {
    pub(super) at: Point3,
    pub(super) by: FaceId,
}

/// The corners of the flat faces among `moved` at the ends of the edges they have with a face that
/// they meet in more than one piece. Only corners of three faces, neither of the other two moved or
/// smooth with the plane. Empty, after one look at each edge of the moved planes, where nothing cuts
/// one.
///
/// # Errors
///
/// Those of the topology queries.
pub(super) fn cut_corners(k: &Kernel, b: &mut Brep, moved: &[FaceId]) -> Result<Vec<CutCorner>> {
    let mut found = Vec::new();
    for &f in moved {
        if consumed::plane(b, f)?.is_none() {
            continue;
        }
        let mut pieces: BTreeMap<FaceId, usize> = BTreeMap::new();
        let mut beside: Vec<(EdgeId, FaceId)> = Vec::new();
        for e in face_edges(b, f)? {
            if let Some(g) = face_across(b, e, f)? {
                *pieces.entry(g).or_default() += 1;
                beside.push((e, g));
            }
        }
        if pieces.values().all(|&n| n < 2) {
            continue;
        }
        let mut at: BTreeMap<VertexId, Vec<(EdgeId, FaceId)>> = BTreeMap::new();
        for &(e, g) in &beside {
            if let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? {
                at.entry(s).or_default().push((e, g));
                at.entry(t).or_default().push((e, g));
            }
        }
        for (v, edges) in at {
            let [one, other] = edges.as_slice() else {
                continue;
            };
            let ((_, g), (_, w)) = (*one, *other);
            let cut = |g: FaceId| pieces.get(&g).is_some_and(|&n| n > 1);
            if g == w || moved.contains(&g) || moved.contains(&w) || !(cut(g) || cut(w)) {
                continue;
            }
            if vertex::faces(b, v)?.len() != 3 {
                continue;
            }
            let mut smooth = false;
            for (e, _) in [*one, *other] {
                smooth |= edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)?;
            }
            if smooth {
                continue;
            }
            let point = vertex::point(b, v)?;
            // (either of the two can be the one that is cut)
            for (piece, by) in [(g, w), (w, g)] {
                if cut(piece) {
                    found.push(CutCorner { at: point, by });
                }
            }
        }
    }
    Ok(found)
}

/// Whether a vertex of `b` is where one of `corners` was before the move by `distance`.
///
/// # Errors
///
/// Those of the topology queries.
pub(super) fn corner_left(b: &Brep, corners: &[CutCorner], distance: f64) -> Result<bool> {
    if corners.is_empty() {
        return Ok(false);
    }
    // (a corner that moved is at least the move away)
    let tol: f64 = b.tolerance();
    let near = tol.min(0.5 * distance.abs());
    for &v in b.vertex_list() {
        let at = vertex::point(b, v)?;
        if corners.iter().any(|c| c.at.distance(at) <= near) {
            return Ok(true);
        }
    }
    Ok(false)
}

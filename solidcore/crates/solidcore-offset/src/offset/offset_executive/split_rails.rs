//! The flat faces beside a round that a shell's wall closes, joined into one face where a split
//! between them ends on the round (solidcraft#37950).
//!
//! Not upstream. A round offset inwards by its radius or more leaves no surface, and the insets
//! of the two faces it joins meet across it: each of its rails is mated to the rail on its other
//! side (`edgeuse_across_collapsed_face`). A line drawn on one of those faces with Split Face
//! and kept by the round (`blend/split_lines.rs`) ends on a rail and cuts it in two. The rail on
//! the other side then has two to be mated to, none is taken, and the shell was refused.
//!
//! In the cavity the line bounds nothing: the faces beside it lie in one plane, and so do their
//! insets. So they are joined on the private copy the cavity is made from, as open pieces of one
//! surface are (`open_splits.rs`), and the round has one rail there again. The body the cavity
//! is taken from keeps its line, so the outside of the result does too; the wall behind it is
//! one face.
//!
//! The rule ([`lines_ending_on_a_closed_round`]): a split between two flat faces of one plane,
//! both open or neither, that ends at a vertex on the rail of a face whose inset leaves no
//! surface. It is decided from the input's geometry, before anything is offset. No such shell
//! was built with the line in it, so a shell that builds is never changed. Where the join leaves
//! a line or its end on the rail, the faces stay as they were.
//!
//! Not joined: a line that ends where the round itself is in two faces.
//!
//! Bounds: no recursion; one pass over the edges, and one copy of the body at most.

use std::collections::BTreeSet;

use super::p2::inset_face_collapses;
use crate::error::{ignored, Result};
use crate::kernel::Kernel;
use crate::offset::offset_geometry_creation::OffsetGeometryCreation;
use crate::query::face::p1::faces_on_other_surfaces;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::{p1 as bp1, p5};
use crate::topology::edgeuse::{p1 as eu, p2 as eu2};
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "offset::offset_executive::split_rails";

/// A split between two flat faces of one plane, the two faces, and its ends on the rail of a
/// round the wall closes.
struct Line {
    faces: [FaceId; 2],
    on_rails: Vec<VertexId>,
}

/// Joins the faces of `source` that the module's rule makes one in an inward shell with the wall
/// `wall` > 0 that keeps the faces `open` open, and takes the faces that went out of `open`.
/// Whether any did.
///
/// # Errors
///
/// Those of listing `source`'s edges and copying it; a cancellation, or an unported step, of the
/// tests and the join, whose other failures leave the faces as they were.
pub(super) fn join(
    k: &mut Kernel,
    source: &mut Brep,
    open: &mut Vec<FaceId>,
    wall: f64,
) -> Result<bool> {
    let lines = lines_ending_on_a_closed_round(k, source, open, wall)?;
    if lines.is_empty() {
        return Ok(false);
    }
    // every edge between two faces that become one goes with the lines: another line between
    // them would be left with one face on both its sides
    let groups = groups(&lines);
    let mut out = BTreeSet::new();
    let mut others = Vec::new();
    for e in bp1::edges(source, None)? {
        let faces = edge::faces(source, e, None)?;
        let inside = match faces.as_slice() {
            [f, g] => f != g && groups.iter().any(|all| all.contains(f) && all.contains(g)),
            _ => false,
        };
        if inside {
            out.insert(e);
        } else {
            others.push(e);
        }
    }
    let freed: BTreeSet<VertexId> = lines
        .iter()
        .flat_map(|line| line.on_rails.iter().copied())
        .collect();
    let mut trial = source.clone_standing_for_self_keeping_definitions()?;
    if !ignored(joined(k, &mut trial, &out, &others, &freed))?.unwrap_or(false) {
        return Ok(false);
    }
    open.retain(|&f| trial.face(f).is_ok());
    *source = trial;
    Ok(true)
}

/// Takes the edges `out` and the vertices `freed` out of `b`, and keeps the edges `others`.
/// Whether all of them are gone. `false` and an error leave the body as the failing step did:
/// the caller works on a copy.
fn joined(
    k: &mut Kernel,
    b: &mut Brep,
    out: &BTreeSet<EdgeId>,
    others: &[EdgeId],
    freed: &BTreeSet<VertexId>,
) -> Result<bool> {
    let mut kept = bp1::vertices(b, None)?;
    kept.retain(|v| !freed.contains(v));
    p5::remove_topological_edges_and_vertices(k, b, Some(others), Some(&kept))?;
    // a rail that is no line is two pieces of one curve, each with its own parameters
    for &v in freed {
        if b.vertex(v).is_ok() {
            p5::remove_topological_joins_between_curves(k, b, &[v])?;
        }
    }
    b.refresh_cached_topology();
    Ok(out.iter().all(|&e| b.edge(e).is_err()) && freed.iter().all(|&v| b.vertex(v).is_err()))
}

/// The lines of `b` the module's rule names, for the open faces `open` and the wall `wall`.
fn lines_ending_on_a_closed_round(
    k: &Kernel,
    b: &mut Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<Vec<Line>> {
    let tangency = OffsetGeometryCreation::default_tangency_tol_radians().to_degrees();
    let mut found = Vec::new();
    for e in bp1::edges(b, None)? {
        k.check_cancelled(OP)?;
        let faces = edge::faces(b, e, None)?;
        let &[f, g] = faces.as_slice() else {
            continue;
        };
        if f == g || open.contains(&f) != open.contains(&g) || !is_flat(b, f)? || !is_flat(b, g)? {
            continue;
        }
        if !runs_smoothly_on(k, b, e, f, tangency)?
            || ignored(faces_on_other_surfaces(k, b, f, b, g))?.unwrap_or(true)
        {
            continue;
        }
        let (start, end) = edge::start_end_vertices(b, e)?;
        let mut on_rails = Vec::new();
        for v in [start, end].into_iter().flatten() {
            if ends_on_a_closed_round(k, b, v, [f, g], open, wall, tangency)? {
                on_rails.push(v);
            }
        }
        if !on_rails.is_empty() {
            found.push(Line {
                faces: [f, g],
                on_rails,
            });
        }
    }
    Ok(found)
}

/// Whether both of `pair` run smoothly, at the vertex `v`, into one face that is not open and
/// whose inset by `wall` leaves no surface.
fn ends_on_a_closed_round(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    pair: [FaceId; 2],
    open: &[FaceId],
    wall: f64,
    tangency: f64,
) -> Result<bool> {
    let at = vertex::edges(b, v, None)?;
    for round in vertex::faces(b, v)? {
        if pair.contains(&round) || open.contains(&round) || is_flat(b, round)? {
            continue;
        }
        let mut rails = 0;
        for face in pair {
            for &e in &at {
                let faces = edge::faces(b, e, None)?;
                if faces.len() == 2
                    && faces.contains(&round)
                    && faces.contains(&face)
                    && runs_smoothly_on(k, b, e, face, tangency)?
                {
                    rails += 1;
                    break;
                }
            }
        }
        if rails == 2 && ignored(inset_face_collapses(k, b, round, wall))?.unwrap_or(false) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `face` runs on smoothly over its edge `e` into the face on the other side.
fn runs_smoothly_on(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    face: FaceId,
    tangency: f64,
) -> Result<bool> {
    for u in edge::edgeuses(b, e, None, None)? {
        if eu::face(b, u)? == Some(face) {
            let smooth = eu2::is_tangent_sector(k, b, u, tangency, false, false);
            return Ok(ignored(smooth)?.unwrap_or(false));
        }
    }
    Ok(false)
}

/// Whether `face` of `b` is a plane.
fn is_flat(b: &Brep, face: FaceId) -> Result<bool> {
    Ok(matches!(
        b.face(face)?.surface.as_ref().map(Surface::kind),
        Some(SurfaceKind::Plane(_))
    ))
}

/// The faces of `lines` in groups, each the faces that the lines lead to from one another.
fn groups(lines: &[Line]) -> Vec<BTreeSet<FaceId>> {
    let mut groups: Vec<BTreeSet<FaceId>> = Vec::new();
    for line in lines {
        let mut all = BTreeSet::from(line.faces);
        groups.retain(|group| {
            let apart = group.is_disjoint(&all);
            if !apart {
                all.extend(group.iter().copied());
            }
            apart
        });
        groups.push(all);
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines between faces 1 and 2, 5 and 6, and 2 and 3: two groups, whatever the order, the
    /// last line joining its face to the first group.
    #[test]
    fn lines_that_share_a_face_are_one_group() {
        let line = |f: u32, g: u32| Line {
            faces: [FaceId::from_index(f), FaceId::from_index(g)],
            on_rails: Vec::new(),
        };
        let set = |all: &[u32]| -> BTreeSet<FaceId> {
            all.iter().map(|&i| FaceId::from_index(i)).collect()
        };
        let mut found = groups(&[line(1, 2), line(5, 6), line(2, 3)]);
        found.sort();
        assert_eq!(found, [set(&[1, 2, 3]), set(&[5, 6])]);
    }
}

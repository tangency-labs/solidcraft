//! Not upstream: sheets that meet along an edge two others already share, joined at that edge's
//! ends.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`share_ends_on_shared_edges`] | none |
//!
//! An edge joins at most two faces in a stitch, so a third sheet on the same line, or a further
//! pair, keeps an edge of its own beside the shared one
//! ([`edges_on_shared_edges_or_seams`] finds them: a closed face's seam is such an edge too).
//! Here the ends of such an edge that lie at the shared edge's ends become its vertices: every
//! sheet on the line is then in one shell, however many there are, and no edge has more than two
//! faces. Which two faces share an edge is not looked at and not changed.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::kernel::Kernel;
use crate::query::shared_edges::{edges_on_shared_edges_or_seams, EdgeOnShared};
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p3::{ready_for_next_edit, with_kernel_callbacks};
use crate::topology::brep::p5::glue_with_notifications;
use crate::topology::{edge, vertex, Brep, EdgeId, VertexId};
use crate::Result;

/// The ends of each edge of `b` that lies along an edge two other faces share, glued to that
/// edge's ends where they are within `reach` of them (or the two vertices' tolerances added,
/// where that is more); with how many were. The shared edge's vertex stays. An end that is at
/// neither end of the shared edge is left, and so is one an edge joins to it, which the gluing
/// would close on itself.
///
/// A body with a closed space (a region besides the outside) is left as it is: a sheet that
/// shares a vertex with a closed shell is in no form a solid's record holds.
///
/// # Errors
/// Those of [`edges_on_shared_edges_or_seams`] and [`glue_with_notifications`]; a dangling id; a
/// cancellation.
pub fn share_ends_on_shared_edges(k: &mut Kernel, b: &mut Brep, reach: f64) -> Result<usize> {
    if bp1::regions(b, None)?.len() > 1 {
        return Ok(0);
    }
    let edges = bp1::edges(b, None)?;
    let beside: Vec<(EdgeId, EdgeId)> = edges_on_shared_edges_or_seams(k, b, &edges, reach)?
        .into_iter()
        .filter_map(|EdgeOnShared { edge, shared }| Some((*edges.get(edge)?, *edges.get(shared)?)))
        .collect();
    if beside.is_empty() {
        return Ok(0);
    }
    let glued = with_kernel_callbacks(k, b, |k, b, env| {
        let mut glued = 0;
        for &(edge, shared) in &beside {
            for end in [false, true] {
                // Read anew each time: a gluing before may have given either edge other ends.
                let Some((keep, gone)) = meeting_ends(b, (edge, end), shared, reach)? else {
                    continue;
                };
                ready_for_next_edit(b, env);
                glue_with_notifications(k, b, Some(keep), Some(gone), None, Some(&mut *env))?;
                glued += 1;
            }
        }
        Ok(glued)
    })?;
    // The gluing changes the use links only.
    b.refresh_cached_topology();
    Ok(glued)
}

/// The end of `shared` that `edge`'s start (or its end) lies at, with that end of `edge`; `None`
/// where they are one vertex already, lie apart, or are joined by an edge.
fn meeting_ends(
    b: &Brep,
    (edge, end): (EdgeId, bool),
    shared: EdgeId,
    reach: f64,
) -> Result<Option<(VertexId, VertexId)>> {
    let (start, finish) = edge::start_end_vertices(b, edge)?;
    let Some(own) = (if end { finish } else { start }) else {
        return Ok(None);
    };
    let (first, last) = edge::start_end_vertices(b, shared)?;
    let mut nearest: Option<(f64, VertexId)> = None;
    for v in first.into_iter().chain(last) {
        if v == own {
            return Ok(None);
        }
        let apart = vertex::point(b, own)?.distance(vertex::point(b, v)?);
        let within = reach.max(vertex::tolerance(b, own)? + vertex::tolerance(b, v)?);
        if apart <= within && nearest.is_none_or(|(least, _)| apart < least) {
            nearest = Some((apart, v));
        }
    }
    let Some((_, v)) = nearest else {
        return Ok(None);
    };
    let joined = !vertex::common_edges(b, own, Some(v), None)?.is_empty();
    Ok((!joined).then_some((v, own)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::{create_box, create_plane};
    use crate::query::api_queries::{face_bounding_box, get_faces};
    use crate::topology::brep::p7::copy_faces_carrying;
    use crate::topology::integrity;
    use crate::Point3;

    /// Two faces of a block 10 on a side, its bottom and its side in y = 0, share the edge from
    /// (0, 0, 0) to (10, 0, 0), and a square from y = -10 has a side of its own there: 10 vertices,
    /// 8 once both its ends are shared. The body the caller gets back is whole: no edge still names
    /// a vertex that is gone.
    #[test]
    fn the_ends_glued_are_the_ends_the_edges_name() {
        let mut k = Kernel::default();
        let k = &mut k;
        let mut b = create_plane(k, Point3::new(0.0, -10.0, 0.0), 10.0, 10.0).unwrap();
        let mut block = create_box(k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let mut two = get_faces(&block).unwrap();
        two.retain(|f| {
            let holds = face_bounding_box(k, &block, *f, true).unwrap();
            holds.max.y < 1.0 || holds.max.z < 1.0
        });
        assert_eq!(two.len(), 2);
        copy_faces_carrying(k, &mut block, &two, &mut b).unwrap();
        b.refresh_cached_topology();
        integrity::check(&b).unwrap();
        assert_eq!(bp1::regions(&b, None).unwrap().len(), 1);
        assert_eq!(bp1::vertices(&b, None).unwrap().len(), 10);
        assert_eq!(share_ends_on_shared_edges(k, &mut b, 1e-6).unwrap(), 2);
        integrity::check(&b).unwrap();
        assert_eq!(bp1::vertices(&b, None).unwrap().len(), 8);
        for e in bp1::edges(&b, None).unwrap() {
            let (start, end) = edge::start_end_vertices(&b, e).unwrap();
            let named = b.edge(e).unwrap().vertices.map(Some);
            assert_eq!(named, [start, end], "{e:?}");
        }
        assert_eq!(share_ends_on_shared_edges(k, &mut b, 1e-6).unwrap(), 0);
    }
}

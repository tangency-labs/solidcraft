//! Not upstream: the edges of a body that lie along an edge two other faces share, where a third
//! face (or a further pair) meets two that are already sewn.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`edges_on_shared_edges`], [`EdgeOnShared`] | none |
//!
//! An edge joins at most two faces in a stitch, so the edges of further faces on the same line
//! stay beside the shared one, open or joining a pair of their own. They are found by a sweep
//! along x over the edges' boxes, and each pair near enough is decided by a proof
//! ([`Curve::certified_overlap`](crate::curve::curve::Curve::certified_overlap)), never by a
//! sample.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::curve::curve::CurveKind;
use crate::curve::proximity::Overlap;
use crate::error::query::QueryFailure;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve::p2::BoundingBoxRequest;
use crate::query::edge::calculate_bounding_box;
use crate::topology::edgeuse::p1::edge_is_lamina;
use crate::topology::{edge, Brep, EdgeId, FaceId};
use crate::{Point3, Result, SolidError};

const OP: &str = "query::shared_edges";

/// An edge lying along one two other faces share ([`edges_on_shared_edges`]), both by their
/// places in the list of edges asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdgeOnShared {
    /// The edge.
    pub edge: usize,
    /// The edge of two other faces it lies along, the first such in the list's order.
    pub shared: usize,
}

/// An edge of one face or more with what [`edges_on_shared_edges`] asks of it.
struct Candidate {
    /// Its place in the list.
    index: usize,
    id: EdgeId,
    faces: Vec<FaceId>,
    tolerance: f64,
    /// Its curve's start.
    start: Point3,
    /// A box holding its curve.
    holds: Extent3d,
}

impl Candidate {
    fn shared(&self) -> bool {
        self.faces.len() > 1
    }
}

/// Those of `edges` that lie whole along another of them that two other faces share, in the
/// list's order.
///
/// "Along" is a proof (every point of each curve within the distance of the other) over the whole
/// of the edge; an edge it can't be proved of, or whose curve doesn't evaluate, is not listed. The
/// distance is the two edges' tolerances together; for an edge one face uses it is `reach` where
/// that is more, the distance the edges were paired at. Of two shared edges that lie along each
/// other the later is the one listed. An edge of the faces beside the shared one (the far side of
/// a strip narrower than the distance) is not another face's, and a face's own seam is no shared
/// edge.
///
/// # Errors
/// [`QueryFailure::InvalidReach`] for a `reach` that is not finite and at least zero; a dangling
/// id; a cancellation.
pub fn edges_on_shared_edges(
    k: &Kernel,
    brep: &Brep,
    edges: &[EdgeId],
    reach: f64,
) -> Result<Vec<EdgeOnShared>> {
    if !reach.is_finite() || reach < 0.0 {
        return Err(SolidError::query(OP, QueryFailure::InvalidReach));
    }
    let mut edges = candidates(k, brep, edges)?;
    // Swept along x, so that only edges whose boxes meet there are compared.
    edges.sort_by(|a, c| a.start.x.total_cmp(&c.start.x));
    let mut shared: Vec<&Candidate> = edges.iter().filter(|e| e.shared()).collect();
    shared.sort_by(|a, c| a.holds.min.x.total_cmp(&c.holds.min.x));
    let widest = edges.iter().fold(0.0_f64, |w, e| w.max(e.tolerance));
    let mut ahead = shared.into_iter().peekable();
    let mut near: Vec<&Candidate> = Vec::new();
    let mut found = Vec::new();
    for e in &edges {
        k.check_cancelled(OP)?;
        let slack = reach.max(widest + e.tolerance);
        while let Some(s) = ahead.next_if(|s| s.holds.min.x <= e.start.x + slack) {
            near.push(s);
        }
        // The starts only grow, but the slack need not: no edge is let go within the most.
        near.retain(|s| s.holds.max.x >= e.start.x - reach.max(2.0 * widest));
        let mut on: Option<usize> = None;
        for s in &near {
            if on.is_some_and(|o| o <= s.index) || !lies_along(k, brep, e, s, reach)? {
                continue;
            }
            // Along each other: the later is the one left beside the first.
            if e.shared() && s.index > e.index && lies_along(k, brep, s, e, reach)? {
                continue;
            }
            on = Some(s.index);
        }
        if let Some(shared) = on {
            found.push(EdgeOnShared {
                edge: e.index,
                shared,
            });
        }
    }
    found.sort_by_key(|f| f.edge);
    Ok(found)
}

/// Those of `edges` a face uses and whose curve can be proved to lie along another, but for a
/// face's own seams.
fn candidates(k: &Kernel, brep: &Brep, edges: &[EdgeId]) -> Result<Vec<Candidate>> {
    let request = BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let mut out = Vec::new();
    for (index, &id) in edges.iter().enumerate() {
        let faces = edge::faces(brep, id, None)?;
        if faces.is_empty() || (faces.len() == 1 && !edge_is_lamina(brep, id)?) {
            continue;
        }
        let Some(curve) = edge::curve(brep, id)? else {
            continue;
        };
        // Nothing is proved of a composite curve, which has no evaluation of its own either.
        if matches!(curve.kind(), CurveKind::Composite(_)) {
            continue;
        }
        let Some(start) = known(curve.evaluate_point(k, edge::interval(brep, id)?.min()))? else {
            continue;
        };
        let bounds = calculate_bounding_box(k, brep, id, request, false);
        let Some(holds) = known(bounds)?.and_then(|b| b.normal) else {
            continue;
        };
        out.push(Candidate {
            index,
            id,
            faces,
            tolerance: edge::tolerance(brep, id)?,
            start,
            holds,
        });
    }
    Ok(out)
}

/// `answer`, or `None` where the kernel has none; a cancellation is passed on.
fn known<T>(answer: Result<T>) -> Result<Option<T>> {
    match answer {
        Ok(answer) => Ok(Some(answer)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// Whether the whole of edge `e` is proved to lie along edge `s` of two other faces
/// ([`edges_on_shared_edges`]).
fn lies_along(k: &Kernel, brep: &Brep, e: &Candidate, s: &Candidate, reach: f64) -> Result<bool> {
    let own = e.tolerance + s.tolerance;
    let distance = if e.shared() { own } else { own.max(reach) };
    if !(distance.is_finite() && distance > 0.0)
        || e.faces.iter().any(|f| s.faces.contains(f))
        || !s.holds.contains_point(e.start, distance)
    {
        return Ok(false);
    }
    let (Some(along), Some(onto)) = (edge::curve(brep, e.id)?, edge::curve(brep, s.id)?) else {
        return Ok(false);
    };
    let whole = edge::interval(brep, e.id)?;
    let there = edge::interval(brep, s.id)?;
    let run = match known(along.certified_overlap(k, &whole, onto, &there, distance))? {
        Some(Overlap::Proved(run)) => run,
        Some(Overlap::Apart | Overlap::Unproved(_)) | None => return Ok(false),
    };
    // The run starts and ends at the edge's own ends where those lie on the other edge.
    let [part, _] = run.intervals;
    Ok(part.min() <= whole.min() && part.max() >= whole.max())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::CancelToken;
    use crate::primitive::api_primitives::create_box;
    use crate::query::api_queries::{face_bounding_box, get_edges, get_faces};
    use crate::topology::brep::p7::copy_faces_carrying;

    /// How far the added faces stand off the block's upright edge at (10, 10).
    const GAP: f64 = 1e-3;

    /// A block 10 on a side, with the faces of a second, 5 x 5 x 10 from (10 + [`GAP`], 10, 0),
    /// that lie in the planes named: y = 10, and x = 10 + [`GAP`] too with `pair`. Unsewn, so the
    /// added faces' upright edge at (10 + [`GAP`], 10) stays an edge of its own.
    fn block_and_fins(k: &mut Kernel, pair: bool) -> Brep {
        block_and_longer_fins(k, pair, 0.0)
    }

    /// [`block_and_fins`], the added faces higher than the block by `over`.
    fn block_and_longer_fins(k: &mut Kernel, pair: bool, over: f64) -> Brep {
        let mut block = create_box(k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let mut second =
            create_box(k, Point3::new(10.0 + GAP, 10.0, 0.0), 5.0, 5.0, 10.0 + over).unwrap();
        let mut fins = Vec::new();
        for f in get_faces(&second).unwrap() {
            let holds = face_bounding_box(k, &second, f, true).unwrap();
            if holds.max.y < 10.1 || (pair && holds.max.x < 10.1) {
                fins.push(f);
            }
        }
        assert_eq!(fins.len(), if pair { 2 } else { 1 });
        copy_faces_carrying(k, &mut second, &fins, &mut block).unwrap();
        block
    }

    /// One face beside a block's edge: its own edge there, 1e-3 off, is listed with the block's at
    /// a reach of 1e-2, by their places in the list asked about whichever way that runs, and not
    /// at 1e-4. With a second face on that edge it is no longer free: two shared edges are along
    /// each other only within their own tolerances, which the 1e-3 is past, so none is listed.
    #[test]
    fn a_free_edge_is_listed_with_the_shared_one_it_lies_along_within_the_reach() {
        let mut k = Kernel::default();
        let b = block_and_fins(&mut k, false);
        let mut edges = get_edges(&b).unwrap();
        for _ in 0..2 {
            let on = edges_on_shared_edges(&k, &b, &edges, 1e-2).unwrap();
            let [EdgeOnShared { edge: e, shared }] = on[..] else {
                panic!("{on:?}")
            };
            for (at, faces, x) in [(e, 1, 10.0 + GAP), (shared, 2, 10.0)] {
                let id = edges[at];
                assert_eq!(edge::faces(&b, id, None).unwrap().len(), faces);
                let start = edge::interval(&b, id).unwrap().min();
                let p = edge::curve(&b, id).unwrap().unwrap();
                let p = p.evaluate_point(&k, start).unwrap();
                assert!((p.x - x).abs() < 1e-9 && (p.y - 10.0).abs() < 1e-9, "{p:?}");
            }
            assert!(edges_on_shared_edges(&k, &b, &edges, 1e-4)
                .unwrap()
                .is_empty());
            edges.reverse();
        }
        let b = block_and_fins(&mut k, true);
        let edges = get_edges(&b).unwrap();
        assert!(edges_on_shared_edges(&k, &b, &edges, 1e-2)
            .unwrap()
            .is_empty());
    }

    /// An edge that goes on past the end of the shared one by less than the reach lies whole within
    /// it (solidcraft#44799): 5e-3 at a reach of 1e-2, not at 4e-3, and one that goes on by 2e-2
    /// is not listed at 1e-2.
    #[test]
    fn a_free_edge_a_little_longer_than_the_shared_one_lies_along_it_within_the_reach() {
        let mut k = Kernel::default();
        for (over, reach, listed) in [(5e-3, 1e-2, 1), (5e-3, 4e-3, 0), (2e-2, 1e-2, 0)] {
            let b = block_and_longer_fins(&mut k, false, over);
            let edges = get_edges(&b).unwrap();
            let on = edges_on_shared_edges(&k, &b, &edges, reach).unwrap();
            assert_eq!(on.len(), listed, "{over} at {reach}: {on:?}");
        }
    }

    /// A stop is a stop, never "none found", and a reach that is no distance is refused.
    #[test]
    fn a_stop_and_a_reach_that_is_no_distance_are_errors() {
        let mut k = Kernel::default();
        let b = block_and_fins(&mut k, false);
        let edges = get_edges(&b).unwrap();
        for reach in [-1.0, f64::NAN, f64::INFINITY] {
            assert!(edges_on_shared_edges(&k, &b, &edges, reach).is_err());
        }
        k.set_cancel_token(CancelToken::after_polls(1));
        let stopped = edges_on_shared_edges(&k, &b, &edges, 1e-2).unwrap_err();
        assert!(stopped.is_cancelled(), "{stopped}");
    }
}

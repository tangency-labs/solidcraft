//! What a pick by points chose, as indices (an edge's into the body's record, a face's and a
//! vertex's into the body's own lists): for the operations a trace
//! records ([`crate::trace`]), so the corpus names its edges, faces and corners by topology
//! index as well as by the points the operation was given. Each point is picked alone, by the
//! picker the operation runs (solidcore-ops' [`solidcore_ops::pick`], and the nearest edge or
//! face as the extend and untrim picks take them), on a copy of the body as the operation
//! received it: a pick builds query caches on the body it reads, and the body traced stays as an
//! untraced run leaves it.

use solidcore_ops::measure::Adjacency;
use solidcore_ops::pick::{Miss, Picked};

use super::Body;
use super::call::ops_on;
use crate::Result;
use crate::trace::{Pick, PickKind};

const CALL: &str = "trace pick";

/// The entity each of `points` picks within `tolerance` on `body`, as [`Pick`]s: its index (an
/// edge's in the record a replay has the body from, which it reads its picks in: the one of `read`
/// edges it was read from in the run traced, or else the one it is written as; a face's or a
/// vertex's in the body's own list) (`None` where the point picks none or is ambiguous) and, for an
/// edge, its end points; for a vertex, its point.
pub(crate) fn picks(body: &Body, read: Option<usize>, kind: PickKind, points: &[[f64; 3]], tolerance: f64) -> Result<Vec<Pick>> {
    let b = ops_on(CALL, &[], || body.copy())?;
    let order = b.own_order();
    let adjacency = ops_on(CALL, &[], || b.adjacency(&order))?;
    let recorded = match kind {
        PickKind::Edge | PickKind::NearestEdge => recorded_edges(&b, &order, read)?,
        _ => Vec::new(),
    };
    let mut out = Vec::with_capacity(points.len());
    for p in points {
        let one = std::slice::from_ref(p);
        let pick = match kind {
            PickKind::Edge => picked(ops_on(CALL, &[], || solidcore_ops::pick::edges(&b, one, tolerance))?, |e| ends(&adjacency, e)),
            PickKind::NearestEdge => {
                // in the order the operation meets them: at a corner two edges are equally near
                let candidates = super::trim::candidates(CALL, &b, &order, super::trim::extend_error)?;
                let mut distances = Vec::with_capacity(candidates.len());
                for &e in &candidates {
                    // a closest point the kernel does not find, however it fails, is no distance
                    distances.push(b.edge_closest_point(&order, e, *p).ok().flatten().map(|c| c.distance));
                }
                match super::trim::nearest_within(distances, tolerance).and_then(|i| candidates.get(i).copied()) {
                    Some(e) => Pick { index: Some(e), at: ends(&adjacency, e), miss: None },
                    None => Pick::missed("none"),
                }
            }
            PickKind::NearestFace => {
                let rows = ops_on(CALL, &[], || b.face_distances_within(&order, one, tolerance))?;
                match super::trim::nearest_within(rows.iter().map(|row| row.first().copied().flatten()), tolerance) {
                    Some(f) => Pick { index: Some(f), at: Vec::new(), miss: None },
                    None => Pick::missed("none"),
                }
            }
            PickKind::Face => picked(ops_on(CALL, &[], || solidcore_ops::pick::faces(&b, one, tolerance))?, |_| Vec::new()),
            PickKind::Vertex => picked(ops_on(CALL, &[], || solidcore_ops::pick::vertices(&b, one, tolerance))?, |v| {
                adjacency.vertex_points.get(v).map(|q| vec![*q]).unwrap_or_default()
            }),
        };
        out.push(match (kind, pick.index) {
            (PickKind::Edge | PickKind::NearestEdge, Some(own)) => Pick { index: recorded.get(own).copied().flatten(), ..pick },
            _ => pick,
        });
    }
    Ok(out)
}

/// The edges `indices` of `body`'s own list, which an operation picked itself, as [`picks`] gives an
/// edge's index (`read` as there): none for one whose place in the record is not known.
pub(crate) fn places_in_record(body: &Body, read: Option<usize>, indices: &[usize]) -> Result<Vec<Option<usize>>> {
    let b = ops_on(CALL, &[], || body.copy())?;
    let recorded = recorded_edges(&b, &b.own_order(), read)?;
    Ok(indices.iter().map(|&own| recorded.get(own).copied().flatten()).collect())
}

/// The place of each edge of `b`'s own list in the record a replay has it from. A body read from a
/// record (of `read` edges) lists its edges as that does; where it has fewer or more (edges shared
/// again, or healed) the places are not known. Any other is had from the record it is written as,
/// which lists them in its canonical order. (Of an edge written in several pieces, its first; none
/// for one the record leaves out.)
fn recorded_edges(b: &Body, own: &solidcore_ops::Order, read: Option<usize>) -> Result<Vec<Option<usize>>> {
    if let Some(n) = read {
        return Ok((0..own.edges.len()).map(|i| (n == own.edges.len()).then_some(i)).collect());
    }
    let (_, record) = ops_on(CALL, &[], || b.to_record())?;
    let places = record.record_edges();
    Ok(own.edges.iter().map(|e| places.get(e).map(|&i| i as usize)).collect())
}

/// A one-point pick as a [`Pick`], `at` giving the picked entity's points.
fn picked(p: Picked, at: impl Fn(usize) -> Vec<[f64; 3]>) -> Pick {
    match p {
        Ok(v) => match v.first() {
            Some(&i) => Pick { index: Some(i), at: at(i), miss: None },
            None => Pick::missed("none"),
        },
        Err(Miss::None(_)) => Pick::missed("none"),
        Err(Miss::Ambiguous(_)) => Pick::missed("ambiguous"),
    }
}

/// Edge `e`'s end points.
fn ends(adjacency: &Adjacency, e: usize) -> Vec<[f64; 3]> {
    let Some(Some(vs)) = adjacency.edge_vertices.get(e) else { return Vec::new() };
    vs.iter().filter_map(|v| adjacency.vertex_points.get(*v).copied()).collect()
}

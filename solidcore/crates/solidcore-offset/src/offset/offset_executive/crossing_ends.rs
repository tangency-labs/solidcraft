//! Not upstream: the needle-thin gaps the merge leaves in a face where two cuts of it cross at a
//! small angle, closed.
//!
//! Upstream: none (solidcraft#37585).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`OffsetExecutive::close_crossing_ends`] | none |
//!
//! **The event.** Two faces of an offset, `P` and `Q`, cross at a small angle `a`: the plane of an
//! opening and the wall around a round hole that only just passes it. A third face `F` is cut
//! along both. The two cuts cross at one point `V`, the end of the curve `P ∩ Q`, but they are
//! within the tolerance of one another for a distance of that tolerance over `a`, and the merge
//! ends them at a second vertex `W` where they part. `F` is then left with two edges `V`–`W`, one
//! per cut, a tolerance or less apart. Past `W` the pieces of `P` and `Q` between the cuts have
//! nothing between them, as `F` has no material there: each has an edge no other face is on.
//!
//! Those pieces have one region on both sides, and so has the gap between the two edges, so the
//! region the other faces close is open through it and `make_manifold` drops the walls of the
//! cavity.
//!
//! **What is done.** The pieces of `P` and `Q` that end in nothing at `W` are deleted, which
//! `make_manifold` does to them anyway; the two edges, now `F`'s alone, are glued into one and that
//! one is squeezed into `V`. No other edge moves: at `W` no other is left.
//!
//! No recursion.

use std::collections::{BTreeMap, BTreeSet};

use super::p1::OffsetExecutive;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::topology::brep::{p1 as bp1, p3 as bp3, p5 as bp5, p7 as bp7};
use crate::topology::edgeuse::p1 as eu;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "offset::offset_executive::crossing_ends";

/// A gap between two cuts of one face, to be closed.
struct End {
    /// The two edges, from the crossing to where the cuts part.
    cuts: [EdgeId; 2],
    /// The crossing, which stays.
    crossing: VertexId,
    /// Whether the two edges run the same way.
    same_way: bool,
    /// The farthest the two edges are apart.
    apart: f64,
    /// The pieces that end in nothing where the cuts part.
    pieces: Vec<FaceId>,
}

/// How far apart the two edges are, `None` where that is more than their own tolerances and
/// those of their ends allow. Compared at equal parts of their lengths: the two are nearly
/// straight there and end at the same two vertices.
fn gap(k: &Kernel, b: &Brep, cuts: [EdgeId; 2], same_way: bool) -> Result<Option<f64>> {
    let [one, other] = cuts;
    let (Some(p), Some(q)) = (&b.edge(one)?.curve, &b.edge(other)?.curve) else {
        return Ok(None);
    };
    let (on_p, on_q) = (b.edge(one)?.interval, b.edge(other)?.interval);
    let mut most = edge::tolerance(b, one)?.max(edge::tolerance(b, other)?);
    let (Some(v), Some(w)) = edge::start_end_vertices(b, one)? else {
        return Ok(None);
    };
    most = most
        .max(vertex::tolerance(b, v)?)
        .max(vertex::tolerance(b, w)?);
    let mut apart = 0.0_f64;
    for part in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let there = if same_way { part } else { 1.0 - part };
        let here = p.evaluate_point(k, on_p.evaluate(part))?;
        apart = apart.max(here.distance(q.evaluate_point(k, on_q.evaluate(there))?));
    }
    Ok((apart <= 2.0 * most).then_some(apart))
}

/// The gap between `cuts` as one to close, with `parted` the vertex that goes: `None` unless one
/// face has both edges and every other face there ends in nothing at `parted`.
fn end_at(
    k: &Kernel,
    b: &Brep,
    cuts: [EdgeId; 2],
    [crossing, parted]: [VertexId; 2],
) -> Result<Option<End>> {
    let mut pieces = BTreeSet::new();
    for e in vertex::edges(b, parted, None)? {
        if cuts.contains(&e) {
            continue;
        }
        if !eu::edge_is_lamina(b, e)? {
            return Ok(None);
        }
        pieces.extend(edge::faces(b, e, None)?);
    }
    let [one, other] = cuts;
    let on = |e: EdgeId| -> Result<Vec<FaceId>> {
        let mut faces = edge::faces(b, e, None)?;
        faces.retain(|f| !pieces.contains(f));
        Ok(faces)
    };
    let (on_one, on_other) = (on(one)?, on(other)?);
    if on_one.len() != 1 || on_one != on_other {
        return Ok(None);
    }
    let same_way = edge::start_vertex(b, one)? == edge::start_vertex(b, other)?;
    Ok(gap(k, b, cuts, same_way)?.map(|apart| End {
        cuts,
        crossing,
        same_way,
        apart,
        pieces: pieces.into_iter().collect(),
    }))
}

/// The first gap of `b` to close.
fn next_end(k: &Kernel, b: &Brep) -> Result<Option<End>> {
    let mut between: BTreeMap<[VertexId; 2], Vec<EdgeId>> = BTreeMap::new();
    for e in bp1::edges(b, None)? {
        if let (Some(v), Some(w)) = edge::start_end_vertices(b, e)? {
            if v != w {
                between.entry([v.min(w), v.max(w)]).or_default().push(e);
            }
        }
    }
    for ([v, w], edges) in between {
        k.check_cancelled(OP)?;
        let [one, other] = edges[..] else {
            continue;
        };
        for ends in [[v, w], [w, v]] {
            let end = end_at(k, b, [one, other], ends)?;
            if end.is_some() {
                return Ok(end);
            }
        }
    }
    Ok(None)
}

/// Closes `end` in `b` (module docs).
fn close(k: &mut Kernel, b: &mut Brep, end: &End) -> Result<()> {
    if !end.pieces.is_empty() {
        bp5::remove_faces(k, b, true, &end.pieces)?;
    }
    let [kept, gone] = end.cuts;
    let way = if end.same_way {
        OrientType::Same
    } else {
        OrientType::Opposite
    };
    bp3::edit_brep(k, b, |k, b, scope| {
        bp7::glue_edges_general(
            k,
            b,
            Some(kept),
            way,
            end.apart,
            true,
            Some(gone),
            None,
            scope.env,
        )?;
        bp3::squeeze_edge(k, b, scope.env, kept, end.crossing)
    })
}

impl OffsetExecutive {
    /// Closes the gaps the merge left in the faces of `merged` where two cuts cross at a small
    /// angle (module docs), and says whether there were any. Where one cannot be closed the body
    /// stays as it was before it.
    ///
    /// # Errors
    ///
    /// Those of the topology queries and the evaluations, and the cancel token.
    pub(super) fn close_crossing_ends(
        &mut self,
        kernel: &mut Kernel,
        merged: &mut Brep,
    ) -> Result<bool> {
        let mut closed = false;
        // each pass takes an edge out
        for _ in 0..bp1::edges(merged, None)?.len() {
            let Some(end) = next_end(kernel, merged)? else {
                break;
            };
            let done = merged.with_rollback(|b| close(kernel, b, &end), Result::is_ok);
            if crate::error::ignored(done)?.is_none() {
                break;
            }
            closed = true;
        }
        if closed {
            self.forget_deleted(merged)?;
        }
        Ok(closed)
    }
}

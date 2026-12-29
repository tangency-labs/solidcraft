//! The turns the blends of edges that run on into each other past a step are built in: for an
//! application that builds one blend after another.
//!
//! Not upstream (solidcore's). At a vertex of four edges, two edges to blend run on into each
//! other and share a face T, while their other faces W and C are separated by a face F
//! between the two other edges (a plate's top edge running on into the edge of a leaning wall
//! that stands on the plate, F the wall's front). The blends' rails on T are apart, so no one
//! corner joins them (`CornerStep::EndFaceMitreRailsRunOn`): each blend ends on F's surface,
//! and between their two sections F is laid bare.
//!
//! One after the other builds that, in one order. The two edges' wedges (the material's on
//! convex edges, the open air's on concave ones) share T, so the edge whose faces turn more
//! has its wedge inside the other's, and F bounds what the wider one has past it. The blend of
//! the edge inside goes first: it ends on F carried on into its own section, which the other
//! edge's wedge backs all over. That leaves the other edge ending at a vertex of three edges
//! (F's edge with T now runs on from it), an ordinary end. The other way round, the first
//! blend takes away the vertex the second must end at. [`run_on_turns`] finds such vertices
//! among the edges of one blend and puts the edges in turns.
//!
//! Two edges can also run on into each other and share no face: a convex edge and a concave one,
//! where the material past the vertex is what the open air was before it (a block's edge that
//! runs on as the edge of a notch cut into it from the next side). Both faces of the one end at
//! the vertex, and those of the other start there, so no corner joins their blends and each ends
//! on the faces between them as it does alone. The concave edge goes first, though either order
//! builds that.

use crate::blend::chamfer_side::{wedge_at, SIDES_CHAIN_TURN};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::query::edge_turn::turn_at;
use crate::topology::{edge, vertex, EdgeId, VertexId};
use crate::{Brep, Kernel, Result};
use std::collections::BTreeMap;

/// The edges `edges` of one blend in turns to blend one after another, each edge by its place
/// in `edges`: at every vertex where two of them run on into each other past a step (the
/// module's words), the edge whose blend must be there first in an earlier turn. Edges that meet at any
/// other vertex are joined by a corner and stay in one turn, and edges that meet none go in
/// the first turn they can. `None` where no two edges run on so, or where no order keeps to
/// every such vertex (edges that a corner joins would go in different turns).
///
/// # Errors
/// The topology's and the evaluators' errors.
pub fn run_on_turns(k: &Kernel, b: &mut Brep, edges: &[EdgeId]) -> Result<Option<Vec<Vec<usize>>>> {
    let mut at: BTreeMap<VertexId, Vec<usize>> = BTreeMap::new();
    for (i, &e) in edges.iter().enumerate() {
        let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
        for v in ends.into_iter().flatten() {
            let here = at.entry(v).or_default();
            if !here.contains(&i) {
                here.push(i);
            }
        }
    }
    let mut joined: Vec<(usize, usize)> = Vec::new();
    let mut before: Vec<(usize, usize)> = Vec::new();
    for (v, here) in at {
        if let &[i, j] = here.as_slice() {
            if let (Some(&e), Some(&f)) = (edges.get(i), edges.get(j)) {
                if let Some(e_first) = first_at_step(k, b, e, f, v)? {
                    before.push(if e_first { (i, j) } else { (j, i) });
                    continue;
                }
            }
        }
        joined.extend(here.iter().zip(here.iter().skip(1)).map(|(&i, &j)| (i, j)));
    }
    if before.is_empty() {
        return Ok(None);
    }
    Ok(in_order(edges.len(), &joined, &before))
}

/// Whether `e` is the edge to blend first of `e` and `f`, two edges at `v` that run on into
/// each other past a step there, or that share no face there and are one convex, the other
/// concave (the concave one first); `None` where they do not: a turn of [`SIDES_CHAIN_TURN`] or
/// more from one into the other, or, of two that share a face, not a vertex of four edges and
/// four faces, more than that one face shared, one edge convex and the other concave, or faces
/// that turn alike along both (no step).
fn first_at_step(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    f: EdgeId,
    v: VertexId,
) -> Result<Option<bool>> {
    if e == f || turn_at(k, b, e, f, v)?.is_none_or(|turn| turn >= SIDES_CHAIN_TURN) {
        return Ok(None);
    }
    let (of_e, of_f) = (edge::faces(b, e, None)?, edge::faces(b, f, None)?);
    let shared = of_e.iter().filter(|g| of_f.contains(g)).count();
    if of_e.len() != 2 || of_f.len() != 2 {
        return Ok(None);
    }
    if shared == 0 {
        let concave = is_concave_edge(k, b, e)?;
        return Ok((concave != is_concave_edge(k, b, f)?).then_some(concave));
    }
    if shared != 1 || vertex::edges(b, v, None)?.len() != 4 || vertex::faces(b, v)?.len() != 4 {
        return Ok(None);
    }
    if is_concave_edge(k, b, e)? != is_concave_edge(k, b, f)? {
        return Ok(None);
    }
    let mut wedge = |g: EdgeId| -> Result<f64> {
        let ivl = edge::interval(b, g)?;
        let t = if edge::start_vertex(b, g)? == Some(v) {
            ivl.min()
        } else {
            ivl.max()
        };
        wedge_at(k, b, g, t)
    };
    let (we, wf) = (wedge(e)?, wedge(f)?);
    Ok((we != wf).then_some(we > wf))
}

/// `0..count` in turns: `joined` pairs in one turn, and of each `before` pair the first in an
/// earlier turn than the second, each as early as that allows. `None` where that cannot be.
fn in_order(
    count: usize,
    joined: &[(usize, usize)],
    before: &[(usize, usize)],
) -> Option<Vec<Vec<usize>>> {
    let mut turn = vec![0usize; count];
    // each pass settles at least one more place along the longest chain of pairs, which has
    // no more than `count` places; what still moves after that goes round for ever
    for _ in 0..=count {
        let mut moved = false;
        let pairs = joined
            .iter()
            .flat_map(|&(i, j)| [(i, j, 0), (j, i, 0)])
            .chain(before.iter().map(|&(i, j)| (i, j, 1)));
        for (i, j, later) in pairs {
            let least = turn.get(i)? + later;
            let place = turn.get_mut(j)?;
            if *place < least {
                *place = least;
                moved = true;
            }
        }
        if !moved {
            let last = turn.iter().copied().max()?;
            return Some(
                (0..=last)
                    .map(|t| {
                        turn.iter()
                            .enumerate()
                            .filter(|(_, &at)| at == t)
                            .map(|(i, _)| i)
                            .collect()
                    })
                    .collect(),
            );
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::in_order;

    #[test]
    fn joined_edges_share_a_turn_and_a_round_of_steps_has_none() {
        // 0 and 1 meet at a corner, 1 goes before 2, 2 before 3; 4 meets nothing
        assert_eq!(
            in_order(5, &[(0, 1)], &[(1, 2), (2, 3)]),
            Some(vec![vec![0, 1, 4], vec![2], vec![3]])
        );
        assert_eq!(in_order(2, &[(0, 1)], &[(0, 1)]), None);
        assert_eq!(in_order(3, &[], &[(0, 1), (1, 2), (2, 0)]), None);
    }
}

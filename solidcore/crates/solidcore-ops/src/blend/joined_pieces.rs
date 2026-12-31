//! Not upstream: a blend of the pieces of one crease, built on the crease whole.
//!
//! A crease cut at a point (by an earlier split, or in the file it came from) is two edges that
//! meet at a vertex where no other edge does. Blended as they are, the kernel makes a face for
//! each piece; blended whole, one (tangency-labs/solidcraft#44548: the four creases of two
//! crossed cylinders, each cut near the crossing, made eight faces). So where two edges asked
//! for one size meet at such a vertex and run on into each other ([`join_edges_at`]'s rules),
//! they are joined first, on a copy.
//!
//! [`without_splits_at_picks`](super::without_splits_at_picks) does this where another edge, a
//! split of a face, ends at the vertex too; here nothing else meets there.

use std::collections::HashMap;

use solidcore::topology::{edge, vertex, VertexId};

use super::{index_repeated, size_ok, stops_the_work, with_estimated_sizes, Blended};
use crate::session::{failed_so_far, failure_back, read_body};
use crate::stitch::{join_edges_at, MAX_JOINS};
use crate::{Body, Error, Order, Result};

/// `blend` of `body` with the asked pieces of one crease joined. It is given the joined copy, its
/// order, and the edges left with their sizes. `None`, `body` as it was, where nothing joins or
/// the joined creases are refused: the caller then blends the pieces as they were asked for.
///
/// A crease's first piece reports whether it was dropped, its others `false`
/// ([`Blended::dropped`]).
///
/// # Errors
/// [`Error::Cancelled`], [`Error::OutOfFuel`] and [`Error::ChangedMeanwhile`].
pub(super) fn blend_joined(
    body: &Body,
    order: Option<&Order>,
    edges: &[usize],
    sizes: &[f64],
    blend: impl FnOnce(&Body, &Order, &[usize], &[f64]) -> Result<Blended>,
) -> Result<Option<Blended>> {
    // what the blend refuses as asked, it refuses itself
    if edges.len() < 2
        || index_repeated(edges)
        || !(sizes.len() == 1 || sizes.len() == edges.len())
        || !sizes.iter().all(|&s| size_ok(s))
    {
        return Ok(None);
    }
    let failed = failed_so_far();
    match on_a_copy(body, order, edges, sizes, blend) {
        Ok(Some(made)) => Ok(Some(made)),
        Err(e) if stops_the_work(&e) => Err(e),
        Ok(None) | Err(_) => {
            failure_back(failed);
            Ok(None)
        }
    }
}

/// [`blend_joined`]'s work.
fn on_a_copy(
    body: &Body,
    order: Option<&Order>,
    edges: &[usize],
    sizes: &[f64],
    blend: impl FnOnce(&Body, &Order, &[usize], &[f64]) -> Result<Blended>,
) -> Result<Option<Blended>> {
    let owned;
    let order = if let Some(order) = order {
        order
    } else {
        owned = body.own_order();
        &owned
    };
    let cuts = cuts(body, order, edges, sizes)?;
    if cuts.is_empty() || cuts.len() > MAX_JOINS {
        return Ok(None);
    }
    let (copy, order, seen) = body.copy_counted_with_order(order)?;
    let (joined, history) = join_edges_at(&copy, &order, &cuts)?;
    // the history lists the edges in the record's order
    let (_, order) = joined.to_record()?;
    let home: HashMap<usize, usize> = history
        .edges
        .iter()
        .enumerate()
        .flat_map(|(now, from)| from.iter().map(move |&was| (was, now)))
        .collect();
    let mut left: Vec<usize> = Vec::new();
    let mut left_sizes: Vec<f64> = Vec::new();
    // per edge left, the first of its pieces among the asked
    let mut first: Vec<usize> = Vec::new();
    for (i, was) in edges.iter().enumerate() {
        let Some(&now) = home.get(was) else {
            return Ok(None);
        };
        if left.contains(&now) {
            continue;
        }
        left.push(now);
        first.push(i);
        left_sizes.extend(sizes.get(i).filter(|_| sizes.len() > 1));
    }
    if sizes.len() == 1 {
        left_sizes = sizes.to_vec();
    }
    // no size is named by a refusal that is dropped
    let made = with_estimated_sizes(|| blend(&joined, &order, &left, &left_sizes))?;
    if !body.take_from_unchanged(&joined, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    let dropped = (0..edges.len())
        .map(|i| {
            first
                .iter()
                .position(|&f| f == i)
                .and_then(|place| made.dropped.get(place).copied())
                .unwrap_or(false)
        })
        .collect();
    Ok(Some(Blended { dropped, ..made }))
}

/// The vertices, by index in `order`, where two edges asked for one size meet and no other edge
/// does.
fn cuts(body: &Body, order: &Order, edges: &[usize], sizes: &[f64]) -> Result<Vec<usize>> {
    let found: Vec<VertexId> = read_body("blend_joined_pieces", body, |_, b| {
        let mut ends: HashMap<VertexId, usize> = HashMap::new();
        let mut found = Vec::new();
        for (i, e) in edges.iter().enumerate() {
            let Some(&e) = order.edges.get(*e) else {
                return Ok(Ok::<_, Error>(Vec::new()));
            };
            let (start, end) = edge::start_end_vertices(b, e)?;
            for v in [start, end].into_iter().flatten() {
                let Some(other) = ends.insert(v, i) else {
                    continue;
                };
                // one size for all, or one an edge
                if other != i
                    && (sizes.len() == 1 || sizes.get(other) == sizes.get(i))
                    && vertex::edges(b, v, None)?.len() == 2
                {
                    found.push(v);
                }
            }
        }
        Ok(Ok(found))
    })??;
    Ok(found
        .iter()
        .filter_map(|v| order.vertices.iter().position(|x| x == v))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pieces of a cut edge join where one size is asked for both, given once or for each.
    /// Where the sizes differ they stay two edges, each with the size asked for it.
    #[test]
    fn only_pieces_of_one_size_join() {
        let at = |body: &Body, x: f64| {
            crate::pick::edges(body, &[[x, 0.0, 10.0]], 1e-6)
                .unwrap()
                .unwrap()[0]
        };
        let block = crate::make_box([0.0; 3], [20.0, 20.0, 10.0]).unwrap();
        let cut = (at(&block, 8.0), [8.0, 0.0, 10.0]);
        let (body, _) = crate::trim::split_edges_at(&block, &block.own_order(), &[cut])
            .unwrap()
            .unwrap();
        let pieces = [at(&body, 4.0), at(&body, 14.0)];
        let found = |edges: &[usize], sizes: &[f64]| {
            cuts(&body, &body.own_order(), edges, sizes).unwrap().len()
        };
        assert_eq!(found(&pieces, &[2.0]), 1);
        assert_eq!(found(&pieces, &[2.0, 2.0]), 1);
        assert_eq!(found(&pieces, &[1.0, 2.0]), 0);
        assert_eq!(found(&pieces[..1], &[2.0]), 0);
    }
}

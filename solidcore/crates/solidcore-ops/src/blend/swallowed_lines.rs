//! Not upstream (tangency-labs/solidcraft#46755): a blend wider than a flat side that drawn lines cut
//! in pieces. The blend takes off the side and its lines whole, so the kernel names the lines
//! ([`solidcore::blend::swallowed_lines`], whose note says when), they come out of a copy first, and
//! the blend is the one of the same part without them. Whether a blend is of this kind is read from
//! the body before anything is built.

use solidcore::blend::swallowed_lines::{may_apply, plan};
use solidcore::geom::attribute::{Attribute, Behavior};
use solidcore::topology::brep::p5::remove_topological_joins;
use solidcore::topology::EdgeId;
use solidcore::EntityRef;

use super::wall_carried_down::stops;
use super::{
    blend_impl_in, picked_under, run_out_kind, untagged_under, Asked, Blend, BlendOptions, Blended,
    Corners, EdgeOverflow, EdgeTurn, InTurn, Picked,
};
use crate::body::Body;
use crate::session::{read_body, with_body};
use crate::{Error, Result};

/// The call's name in the session's records.
const CALL: &str = "blend_swallowed_lines";

/// The attribute id of each edge's place, a [`Picked`], while the lines come out, apart from the turns' own: below
/// `ids::USER_1`.
const LINE_PICKED_ID: u64 = solidcore::geom::attribute::ids::USER_1 - 14;

/// A copy of the body without the lines.
struct Cleared {
    body: Body,
    /// The body's count of changes when it was copied.
    seen: u64,
    places: Places,
}

/// Where the copy's edges and vertices were before the lines came out.
struct Places {
    /// For each edge of the copy, its place in the caller's list.
    edges: Vec<Option<usize>>,
    /// For each edge of the copy, its place in the body's own list.
    own_edges: Vec<Option<usize>>,
    /// For each vertex of the copy, its place in the body's own list.
    vertices: Vec<Option<usize>>,
}

/// The blend `asked` for on a copy of `body` without the lines it takes off whole with a narrow side,
/// held to the caller's contract and judge. `body` takes the result.
///
/// `None`, `body` untouched, where there are no such lines, they do not all come out, or a read that
/// looks for them fails. Then the blend goes on as before.
///
/// # Errors
/// Once the lines are out, `body` untouched: the errors of the blend without them, which are its
/// answer, an edge they name by its place in the caller's list. A cancellation, and a session running
/// out of fuel; [`Error::ChangedMeanwhile`] where another call changed `body` since it was first read.
pub(super) fn blend_without_lines(
    body: &Body,
    asked: Asked<'_>,
    kind: Blend,
    corners: Corners,
    options: BlendOptions,
    in_turn: InTurn,
) -> Result<Option<Blended>> {
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    let keeps_far_edge = !matches!(options.edge_overflow, EdgeOverflow::RollPast);
    let Cleared {
        body: copy,
        seen,
        places,
    } = match without_lines(body, asked, kind, keeps_far_edge) {
        Ok(Some(cleared)) => cleared,
        Err(e) if stops(&e) => return Err(e),
        // the blend goes on with nothing of this left
        Ok(None) | Err(_) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            return Ok(None);
        }
    };
    // the picks on the copy: two pieces of one edge, picked both at one size, are one pick there
    let found: Vec<(usize, usize)> = asked
        .edges
        .iter()
        .enumerate()
        .filter_map(|(i, pick)| Some((i, places.edges.iter().position(|p| *p == Some(*pick))?)))
        .collect();
    let edges: Vec<usize> = found.iter().map(|&(_, place)| place).collect();
    let sizes: Vec<f64> = found
        .iter()
        .filter_map(|&(i, _)| asked.each.get(i).copied())
        .collect();
    // (empty where the caller gave none)
    let turns: Vec<EdgeTurn> = found
        .iter()
        .filter_map(|&(i, _)| asked.edge_turns.get(i).copied())
        .collect();
    if found.is_empty() {
        return Ok(None);
    }
    // from here this is the blend's one construction, and where it does not build that is the answer
    let made = blend_impl_in(
        &copy,
        None,
        kind,
        &edges,
        &sizes,
        &turns,
        &[],
        corners,
        options,
        in_turn,
    )
    .map_err(|e| for_caller(e, &places))?;
    if !body.take_from_unchanged(&copy, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    let mut dropped = vec![false; asked.edges.len()];
    for (&(i, _), &was) in found.iter().zip(&made.dropped) {
        if let Some(slot) = dropped.get_mut(i) {
            *slot = was;
        }
    }
    Ok(Some(Blended { dropped, ..made }))
}

/// `e` with the edges and vertices it names by their `places` in the body with the lines: a refused
/// edge in the caller's list, a turn's side edge and a corner's vertex in the body's own.
fn for_caller(mut e: Error, places: &Places) -> Error {
    let named = |edge: &mut usize| {
        if let Some(&Some(place)) = places.edges.get(*edge) {
            *edge = place;
        }
    };
    match &mut e {
        Error::EdgeNotBlendable { edge, .. }
        | Error::RoundTooSmall { edge, .. }
        | Error::ChamferAngleTooLarge { edge, .. } => named(edge),
        Error::ContinuesInto {
            edge,
            continues_into,
        } => {
            named(edge);
            named(continues_into);
        }
        Error::TurnRefused { side_edge, .. } => {
            *side_edge = side_edge.and_then(|at| places.own_edges.get(at).copied().flatten());
        }
        Error::SetbackUncertified { vertex, .. } => {
            *vertex = vertex.and_then(|at| places.vertices.get(at).copied().flatten());
        }
        _ => {}
    }
    e
}

/// A copy of `body` without the lines that the blend `asked` for takes off whole with a narrow side;
/// `None` where there are none, or they do not all come out.
fn without_lines(
    body: &Body,
    asked: Asked<'_>,
    kind: Blend,
    keeps_far_edge: bool,
) -> Result<Option<Cleared>> {
    let Asked {
        order,
        edges,
        each,
        edge_turns,
    } = asked;
    let Some(run_out) = run_out_kind(kind) else {
        return Ok(None);
    };
    // the picks are places in the body's lists as they are now
    let edits = body.edits_now();
    let may = read_body(CALL, body, |k, b| {
        let native = b.edge_list();
        let order = order.map_or(native, |o| o.edges.as_slice());
        let picks: Option<Vec<EdgeId>> = edges
            .iter()
            .map(|&i| order.get(i).copied().filter(|e| native.contains(e)))
            .collect();
        picks.map_or(Ok(false), |picks| may_apply(k, b, &picks))
    })?;
    if !may {
        return Ok(None);
    }
    let (copy, copied, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    if seen != edits {
        return Err(Error::ChangedMeanwhile);
    }
    let places = with_body(CALL, &copy, |k, b| {
        let native = b.edge_list().to_vec();
        let order = copied
            .as_ref()
            .map_or_else(|| native.clone(), |o| o.edges.clone());
        let picks: Option<Vec<EdgeId>> = edges.iter().map(|&i| order.get(i).copied()).collect();
        let Some(picks) = picks else {
            return Ok(None);
        };
        let Some(swallowed) = plan(k, b, &picks, run_out, each, keeps_far_edge)? else {
            return Ok(None);
        };
        // one pick has one rule for how its corners close
        if swallowed
            .joined
            .iter()
            .any(|&[i, j]| edge_turns.get(i) != edge_turns.get(j))
        {
            return Ok(None);
        }
        let vertices = b.vertex_list().to_vec();
        for (place, &e) in native.iter().enumerate() {
            b.add_attribute(
                EntityRef::Edge(e),
                Attribute::application(LINE_PICKED_ID, Behavior::Copy, Picked(place)),
            )?;
        }
        remove_topological_joins(k, b, &swallowed.lines, &swallowed.ends)?;
        let left = b.edge_list().to_vec();
        if swallowed.lines.iter().any(|e| left.contains(e)) {
            return Ok(None);
        }
        let own_edges: Vec<Option<usize>> = left
            .iter()
            .map(|&e| picked_under(b, e, LINE_PICKED_ID).map(|(_, place)| place))
            .collect();
        let places = Places {
            edges: own_edges
                .iter()
                .map(|own| {
                    let was = native.get((*own)?)?;
                    order.iter().position(|e| e == was)
                })
                .collect(),
            own_edges,
            vertices: b
                .vertex_list()
                .iter()
                .map(|v| vertices.iter().position(|was| was == v))
                .collect(),
        };
        untagged_under(b, LINE_PICKED_ID)?;
        Ok(Some(places))
    })?;
    Ok(places.map(|places| Cleared {
        body: copy,
        seen,
        places,
    }))
}

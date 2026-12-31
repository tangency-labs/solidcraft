//! Not upstream (tangency-labs/solidcraft#40562): a constant round that rolls right across a flat
//! strip onto the face its far edge is smooth to, the strip's own short edge rounded too. The
//! kernel builds no corner there, as nothing is left of the short edge to round. The strip does
//! not matter to the result, so the kernel lays out how to take it out of the body first
//! ([`solidcore::blend::strip_under_round`], whose note says why the result is the same), and
//! the rounds are then built on the body without it. Whether a round is of this kind is read from
//! the body before anything is built.

use solidcore::blend::strip_under_round::{may_apply, plan, StripUnderRound};
use solidcore::blend::wall_carried_down::edge_between;
use solidcore::geom::attribute::{Attribute, Behavior};
use solidcore::topology::brep::p5::{
    remove_splits_of_one_surface, remove_topological_joins_between_curves,
};
use solidcore::topology::{vertex, Brep, EdgeId, VertexId};
use solidcore::{EntityRef, Kernel};

use super::wall_carried_down::{bool_op, prism, stops};
use super::{
    blend_impl_in, picked_on, untagged, Asked, Blend, BlendOptions, Blended, Corners, EdgeTurn,
    InTurn, Picked, PICKED_ID,
};
use crate::body::Body;
use crate::boolean::BooleanOp;
use crate::session::{measure_body, read_body, with_body};
use crate::{Error, FitKind, Result, RoomReason};

/// The call's name in the session's records.
const CALL: &str = "blend_strip_under_round";

/// The accuracy the volumes that prove the step are measured to.
const MEASURED: f64 = 1e-11;

/// The body with its strips taken out, and what is rounded on it: the edges by place in its
/// edge list, each with its turn.
struct Cleared {
    body: Body,
    edges: Vec<usize>,
    turns: Vec<EdgeTurn>,
}

/// How many faces, edges and vertices `body` has.
fn counts(body: &Body) -> Result<[usize; 3]> {
    read_body(CALL, body, |_, b| {
        Ok([b.face_list().len(), b.edge_list().len(), b.vertices().len()])
    })
}

/// The splits of `plan` and the vertices they leave in the edges they ended on taken out of `b`,
/// where the boolean has not merged them itself.
fn joined_over(k: &mut Kernel, b: &mut Brep, plan: &StripUnderRound) -> solidcore::Result<()> {
    let mut lines = Vec::new();
    for ends in plan.splits {
        lines.push(edge_between(b, ends, plan.tol)?);
    }
    let kept: Vec<EdgeId> = b
        .edge_list()
        .iter()
        .copied()
        .filter(|&e| !lines.contains(&Some(e)))
        .collect();
    let vertices: Vec<VertexId> = b.vertices().iter().map(|(v, _)| v).collect();
    remove_splits_of_one_surface(k, b, Some(&kept), Some(&vertices))?;
    let mut splits = Vec::new();
    for v in vertices {
        if b.vertices().get(v).is_none() {
            continue;
        }
        let at = vertex::point(b, v)?;
        if plan.ends_a_split(at) {
            splits.push(v);
        }
    }
    remove_topological_joins_between_curves(k, b, &splits)
}

/// `was` with the strip of `plan` taken out; `None` where a step does not build or leaves
/// anything else than the body of the plan: one face, three edges and two vertices fewer, and
/// the wedge's volume more or less.
fn without_strip(
    was: &Cleared,
    plan: &StripUnderRound,
    options: BlendOptions,
) -> Result<Option<Cleared>> {
    let tagged = was.body.copy()?;
    with_body(CALL, &tagged, |_, b| {
        let native = b.edge_list().to_vec();
        for (i, &place) in was.edges.iter().enumerate() {
            let Some(&e) = native.get(place) else {
                return Ok(Err(Error::Exception));
            };
            b.add_attribute(
                EntityRef::Edge(e),
                Attribute::application(PICKED_ID, Behavior::Copy, Picked(i)),
            )?;
        }
        Ok(Ok(()))
    })??;
    let op = if plan.joined {
        BooleanOp::Union
    } else {
        BooleanOp::Subtract
    };
    let Some(body) = bool_op(tagged, prism(&plan.tool)?, op, options)? else {
        return Ok(None);
    };
    // the picks again, by their tags: the round's edge is a new one, where the face beyond meets
    // the wall, and the strip's ends are part of their neighbours
    let found = with_body(CALL, &body, |k, b| {
        joined_over(k, b, plan)?;
        let round = edge_between(b, plan.edge, plan.tol)?;
        let native = b.edge_list().to_vec();
        let mut found = Vec::new();
        for i in 0..was.edges.len() {
            let mut places: Vec<usize> = Vec::new();
            for (place, &e) in native.iter().enumerate() {
                let is = if i == plan.round {
                    round == Some(e)
                } else {
                    picked_on(b, e).is_some_and(|(_, p)| p == i)
                };
                if is {
                    places.push(place);
                }
            }
            match places.as_slice() {
                &[place] => found.push((i, place)),
                [] if plan.ends.contains(&i) => {}
                _ => return Ok(Ok::<_, Error>(None)),
            }
        }
        untagged(b)?;
        Ok(Ok(Some(found)))
    })??;
    let Some(mut found) = found else {
        return Ok(None);
    };
    // where a strip's end and its neighbour are one edge, the end's tag may be the one it kept
    found.sort_by_key(|&(i, place)| (place, i));
    found.dedup_by_key(|&mut (_, place)| place);
    let [faces, edges, vertices] = counts(&was.body)?;
    let [left_faces, left_edges, left_vertices] = counts(&body)?;
    if [faces, edges, vertices] != [left_faces + 1, left_edges + 3, left_vertices + 2]
        || !plan.changes(was.body.volume(MEASURED)?, body.volume(MEASURED)?, MEASURED)
    {
        return Ok(None);
    }
    Ok(Some(Cleared {
        body,
        edges: found.iter().map(|&(_, place)| place).collect(),
        turns: found
            .iter()
            .filter_map(|&(i, _)| was.turns.get(i).copied())
            .collect(),
    }))
}

/// `now` with every strip that a round of radius `size` on it swallows taken out; `None` where
/// there is no such strip, or one cannot be taken out exactly.
fn without_strips(mut now: Cleared, size: f64, options: BlendOptions) -> Result<Option<Cleared>> {
    let mut any = false;
    // each strip taken out takes one pick with it at least, so this ends
    for _ in 0..now.edges.len() {
        let planned = measure_body(CALL, &now.body, |k, b| {
            let native = b.edge_list();
            let picks: Option<Vec<EdgeId>> = now
                .edges
                .iter()
                .map(|&place| native.get(place).copied())
                .collect();
            picks.map_or(Ok(None), |picks| plan(k, b, &picks, size))
        })?;
        let Some(planned) = planned else {
            break;
        };
        let Some(next) = without_strip(&now, &planned, options)? else {
            return Ok(None);
        };
        now = next;
        any = true;
    }
    Ok(any.then_some(now))
}

/// (#40562) The rounds of one radius `asked` for, where one of them swallows a strip under
/// another's edge: every such strip taken out first (the module's note), on a copy of `body`,
/// and the rounds built on that, held to the blends' contract and the caller's judge. `body`
/// takes the result. The faces the rounds made, by index in the result's face list, are
/// [`Blended::made`]. A cheap read of `body`'s topology ([`may_apply`]) comes first, so rounds of
/// any other edges cost no copy.
///
/// `None`, `body` untouched, only where that does not hold: the sizes differ, an index is past
/// the edge list, no pick swallows such a strip, or one cannot be taken out exactly. Then the
/// blend goes on as before.
///
/// # Errors
/// Once the strips are out, `body` untouched: [`Error::TooLarge`] where the rounds do not build
/// without them. A cancellation, and a session running out of fuel; [`Error::ChangedMeanwhile`]
/// where another call changed `body` since it was first read; else the errors of the kernel's
/// reads.
pub(super) fn rounds_without_strips(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
) -> Result<Option<Blended>> {
    let Asked {
        order,
        edges,
        each,
        edge_turns,
        split,
    } = asked;
    let Some((&size, rest)) = each.split_first() else {
        return Ok(None);
    };
    if rest.is_empty() || rest.iter().any(|&s| s != size) {
        return Ok(None);
    }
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
    let (snapshot, copied, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    if seen != edits {
        return Err(Error::ChangedMeanwhile);
    }
    let places = read_body(CALL, &snapshot, |_, b| {
        let native = b.edge_list();
        let order = copied.as_ref().map_or(native, |o| o.edges.as_slice());
        Ok(edges
            .iter()
            .map(|&i| {
                let e = order.get(i)?;
                native.iter().position(|n| n == e)
            })
            .collect::<Option<Vec<usize>>>())
    })?;
    let Some(there) = places else {
        return Ok(None);
    };
    let given = Cleared {
        body: snapshot,
        edges: there,
        turns: edge_turns.to_vec(),
    };
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    let now = match without_strips(given, size, options) {
        Ok(Some(now)) => now,
        Err(e) if stops(&e) => return Err(e),
        // the blend goes on with nothing of this left
        Ok(None) | Err(_) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            return Ok(None);
        }
    };
    // from here this is the rounds' one construction, and where it does not build that is the
    // answer
    let made = blend_impl_in(
        &now.body,
        None,
        Blend::Round,
        &now.edges,
        &[size],
        &now.turns,
        &[],
        Corners::Filled,
        options,
        InTurn::No,
        split,
    )
    .map_err(refusal)?;
    if !body.take_from_unchanged(&now.body, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Blended {
        dropped: vec![false; edges.len()],
        ..made
    }))
}

/// The refusal of rounds that `e` refuses on the body without its strips: that error where it
/// stops the call or names a size, else a corner that is not built. Any other may name an edge
/// by its index in a body the caller does not have.
fn refusal(e: Error) -> Error {
    if stops(&e) || matches!(e, Error::TooLarge { .. }) {
        return e;
    }
    Error::TooLarge {
        size: 0.0,
        kind: FitKind::Radius,
        at: None,
        face: None,
        why: Some(RoomReason::CornerNotBuilt),
        builds: false,
        below: None,
    }
}

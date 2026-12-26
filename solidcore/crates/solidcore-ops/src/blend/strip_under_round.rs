//! Not upstream (tangency-labs/solidcraft#40562): a constant round that rolls right across a flat
//! strip onto the face its far edge is smooth to, the strip's own short edge rounded too. The
//! kernel builds no corner there, as nothing is left of the short edge to round. The strip does
//! not matter to the result, so the kernel lays out how to take it out of the body first
//! ([`solidcore::blend::strip_under_round`], whose note says why the result is the same), and
//! the rounds are then built on the body without it. Tried only once everything else has been
//! refused, so a round that built before builds as it did.

use solidcore::blend::strip_under_round::{plan, StripUnderRound};
use solidcore::blend::wall_carried_down::edge_between;
use solidcore::geom::attribute::{Attribute, Behavior};
use solidcore::topology::brep::p5::{
    remove_splits_of_one_surface, remove_topological_joins_between_curves,
};
use solidcore::topology::{vertex, Brep, EdgeId, VertexId};
use solidcore::{EntityRef, Kernel};

use super::wall_carried_down::{bool_op, prism, stops};
use super::{
    any_swept, blend_impl_in, picked_on, untagged, Blend, BlendOptions, Blended, Corners, EdgeTurn,
    InTurn, Picked, SplitEnds, PICKED_ID,
};
use crate::body::Body;
use crate::boolean::BooleanOp;
use crate::session::{measure_body, read_body, with_body};
use crate::{Error, Result};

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
        if plan
            .splits
            .iter()
            .flatten()
            .any(|&p| (p - at).length() <= plan.tol)
        {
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
        || !plan.changes(was.body.volume(MEASURED)?, body.volume(MEASURED)?)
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

/// (#40562) The rounds of one radius on `edges` of `body`, refused, with every strip that one of them
/// swallows under another's edge taken out first (the module's note): built on a copy, held to
/// the blends' contract and the caller's judge, and `body` takes the result. The faces the
/// rounds made, by index in the result's face list, are [`Blended::made`].
///
/// `None`, `body` untouched, where no pick swallows such a strip, one is not taken out, or the
/// rounds do not build without it either: the refusal stands.
///
/// # Errors
/// A cancellation, and a session running out of fuel; [`Error::ChangedMeanwhile`] where another
/// call changed `body` since the copy; else the errors of the kernel's reads.
pub(super) fn rounds_without_strips(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    sizes: &[f64],
    edge_turns: &[EdgeTurn],
    options: BlendOptions,
) -> Result<Option<Blended>> {
    let Some(&size) = sizes.first() else {
        return Ok(None);
    };
    if edges.len() < 2 || any_swept(options.turn, edge_turns) {
        return Ok(None);
    }
    let (snapshot, copied, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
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
    let mut now = Cleared {
        body: snapshot,
        edges: there,
        turns: edge_turns.to_vec(),
    };
    // each strip taken out takes one pick with it at least, so this ends
    let mut any = false;
    for _ in edges {
        let planned = measure_body(CALL, &now.body, |k, b| {
            let picks: Option<Vec<EdgeId>> = now
                .edges
                .iter()
                .map(|&place| b.edge_list().get(place).copied())
                .collect();
            let Some(picks) = picks else {
                return Ok(Ok::<_, Error>(None));
            };
            Ok(Ok(plan(k, b, &picks, size)?))
        })??;
        let Some(planned) = planned else {
            break;
        };
        let Some(next) = without_strip(&now, &planned, options)? else {
            return Ok(None);
        };
        now = next;
        any = true;
    }
    if !any {
        return Ok(None);
    }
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
        SplitEnds::No,
    )?;
    if !body.take_from_unchanged(&now.body, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Blended {
        dropped: vec![false; edges.len()],
        ..made
    }))
}

/// `made`, and where it is a refusal of rounds of one radius (`plain`), what
/// [`rounds_without_strips`] makes of them; where that makes nothing, the refusal as it was, its
/// notes too.
pub(super) fn or_without_strips(
    made: Result<Blended>,
    plain: bool,
    run: impl FnOnce() -> Result<Option<Blended>>,
) -> Result<Blended> {
    let refused = match made {
        Err(e) if plain && !stops(&e) => e,
        made => return made,
    };
    let (note, failed) = (crate::session::note(), crate::session::failed_so_far());
    match crate::attempts::run_opt("ops.blend.rounds_without_strips", run) {
        Ok(Some(made)) => Ok(made),
        Err(e) if stops(&e) => Err(e),
        Ok(None) | Err(_) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            Err(refused)
        }
    }
}

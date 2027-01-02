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

use super::{
    blend_impl_in, picked_under, run_out_kind, untagged_under, Asked, Blend, BlendOptions, Blended,
    Corners, InTurn, Picked,
};
use crate::body::Body;
use crate::session::{read_body, with_body};
use crate::{Error, Result};

/// The call's name in the session's records.
const CALL: &str = "blend_swallowed_lines";

/// The attribute id of [`Picked`] while the lines come out, apart from the turns' own: below
/// `ids::USER_1`.
const LINE_PICKED_ID: u64 = solidcore::geom::attribute::ids::USER_1 - 14;

/// The blend `asked` for on a copy of `body` without the lines it takes off whole with a narrow side,
/// held to the caller's contract and judge. `body` takes the result.
///
/// `None`, `body` untouched, where there are no such lines, or they do not all come out. Then the
/// blend goes on as before.
///
/// # Errors
/// Once the lines are out, `body` untouched: the errors of the blend without them, which are its
/// answer. A cancellation, and a session running out of fuel; [`Error::ChangedMeanwhile`] where
/// another call changed `body` since it was first read; else the errors of the kernel's reads.
pub(super) fn blend_without_lines(
    body: &Body,
    asked: Asked<'_>,
    kind: Blend,
    corners: Corners,
    options: BlendOptions,
    in_turn: InTurn,
) -> Result<Option<Blended>> {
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
    // the picks' places on the copy without the lines: for each, the first pick it was. Two pieces
    // of one edge, picked both at one size, are one pick there
    let found = with_body(CALL, &copy, |k, b| {
        let native = b.edge_list().to_vec();
        let order = copied
            .as_ref()
            .map_or(native.as_slice(), |o| o.edges.as_slice());
        let picks: Option<Vec<EdgeId>> = edges.iter().map(|&i| order.get(i).copied()).collect();
        let Some(picks) = picks else {
            return Ok(Ok::<_, Error>(None));
        };
        let Some(swallowed) = plan(k, b, &picks, run_out, each)? else {
            return Ok(Ok(None));
        };
        for (i, &e) in picks.iter().enumerate() {
            b.add_attribute(
                EntityRef::Edge(e),
                Attribute::application(LINE_PICKED_ID, Behavior::Copy, Picked(i)),
            )?;
        }
        remove_topological_joins(k, b, &swallowed.lines, &swallowed.ends)?;
        let left = b.edge_list().to_vec();
        if swallowed.lines.iter().any(|e| left.contains(e)) {
            return Ok(Ok(None));
        }
        let mut found: Vec<(usize, usize)> = left
            .iter()
            .enumerate()
            .filter_map(|(place, &e)| picked_under(b, e, LINE_PICKED_ID).map(|(_, i)| (i, place)))
            .collect();
        untagged_under(b, LINE_PICKED_ID)?;
        found.sort_unstable();
        Ok(Ok(Some(found)))
    })??;
    let Some(found) = found.filter(|found| !found.is_empty()) else {
        return Ok(None);
    };
    let places: Vec<usize> = found.iter().map(|&(_, place)| place).collect();
    let sizes: Vec<f64> = found
        .iter()
        .filter_map(|&(i, _)| each.get(i).copied())
        .collect();
    let turns: Vec<_> = found
        .iter()
        .filter_map(|&(i, _)| edge_turns.get(i).copied())
        .collect();
    // from here this is the blend's one construction, and where it does not build that is the answer
    let made = blend_impl_in(
        &copy,
        None,
        kind,
        &places,
        &sizes,
        &turns,
        &[],
        corners,
        options,
        in_turn,
    )?;
    if !body.take_from_unchanged(&copy, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    let mut dropped = vec![false; edges.len()];
    for (&(i, _), &was) in found.iter().zip(&made.dropped) {
        if let Some(slot) = dropped.get_mut(i) {
            *slot = was;
        }
    }
    Ok(Some(Blended { dropped, ..made }))
}

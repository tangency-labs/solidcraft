//! A round or an equal chamfer of an inside corner's edge that ends on another inside corner's
//! blend and runs past it onto the walls beyond (tangency-labs/solidcraft#42647). The blend is
//! refused for want of room at such an end; the kernel lays out what it adds as prisms
//! ([`solidcore::blend::past_blended_corner`]), and [`fill`] intersects them and joins the piece
//! to the body. This module holds the order of the steps; it computes no geometry of its own.

use solidcore::blend::past_blended_corner::{self as kernel, PastBlendedCorner};
use solidcore::EdgeId;

use super::fill_past_flat::copied;
use super::fill_to_mitre::{any_hidden, hide};
use super::wall_carried_down::prism;
use super::{blend_expect, done, tag_step_end_faces, take_step_end_faces, Blend, FinishJudge};
use crate::boolean::boolean_with;
use crate::session::{read_body, with_body};
use crate::{Body, BooleanOp, Contract, Error, Result};

/// The call's name in the session's records.
const CALL: &str = "blend_past_blended_corner";

/// The native edges at `edges` of `all`, if every one is there.
fn picked(all: &[EdgeId], edges: &[usize]) -> Option<Vec<EdgeId>> {
    edges.iter().map(|&i| all.get(i).copied()).collect()
}

/// Blends `body`'s edges `edges` (through `order`, or the body's own edge order) by what the
/// kernel's plan adds, `each` the radius or the distance of each edge. The faces made, or `None`,
/// `body` untouched, where the plan is not for these edges, the piece meets more of the part than
/// the faces it is to stand on, or its join leaves something of a face that is to vanish.
///
/// # Errors
/// The kernel's from the plan and the joins; the contract's refusals; [`Error::ChangedMeanwhile`]
/// where another call changed `body` meanwhile.
pub(super) fn fill(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    contract: Contract,
    judge: Option<FinishJudge>,
) -> Result<Option<Vec<usize>>> {
    let round = match kind {
        Blend::Round => true,
        Blend::Chamfer => false,
        _ => return Ok(None),
    };
    if each.len() != edges.len() || !each.iter().all(|r| r.is_finite() && *r > 0.0) {
        return Ok(None);
    }
    let may = read_body(CALL, body, |_, b| {
        let all = order.map_or_else(|| b.edge_list(), |o| o.edges.as_slice());
        match picked(all, edges) {
            Some(picked) if picked.iter().all(|e| b.edge_list().contains(e)) => {
                kernel::may_apply(b, &picked)
            }
            _ => Ok(false),
        }
    })?;
    if !may {
        return Ok(None);
    }
    let (copy, copy_order, planned_on) = copied(body, order)?;
    let fills = with_body(CALL, &copy, |k, b| {
        let all = copy_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        match picked(&all, edges) {
            Some(picked) => kernel::plan(k, b, &picked, each, round),
            None => Ok(None),
        }
    })?;
    let Some(fills) = fills else {
        return Ok(None);
    };
    // planning may have built trims on the first copy
    let (mut out, seen) = body.copy_counted()?;
    if seen != planned_on {
        return Err(Error::ChangedMeanwhile);
    }
    let solids = out.solid_count()?;
    let expect = with_body(CALL, &out, |k, b| {
        Ok(Ok::<_, Error>(
            blend_expect(k, b, contract)?.judged_by(judge),
        ))
    })??;
    for fill in &fills {
        let Some(piece) = piece(fill, contract)? else {
            return Ok(None);
        };
        // it stands on the walls and in the open: anything of the part inside it is not planned for
        if boolean_with(piece.copy()?, out.copy()?, BooleanOp::Intersect, contract)?.is_some() {
            return Ok(None);
        }
        let [made, hidden] = read_body(CALL, &piece, |k, b| {
            Ok(Ok::<_, Error>(kernel::faces_of(k, b, fill)?))
        })??;
        tag_step_end_faces(&piece, &made)?;
        hide(&piece, &hidden)?;
        let Some(joined) = boolean_with(out, piece, BooleanOp::Union, contract)? else {
            return Ok(None);
        };
        out = joined;
        if any_hidden(&out)? {
            return Ok(None);
        }
    }
    if out.solid_count()? != solids {
        return Ok(None);
    }
    with_body(CALL, &out, |k, b| done(k, b, expect, contract))??;
    let made = take_step_end_faces(&out)?;
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

/// Builds one blend's piece: its section within the space at either end.
fn piece(fill: &PastBlendedCorner, contract: Contract) -> Result<Option<Body>> {
    let [start, end] = &fill.ends;
    let cut = boolean_with(
        prism(&fill.section)?,
        prism(start)?,
        BooleanOp::Intersect,
        contract,
    )?;
    match cut {
        Some(cut) => boolean_with(cut, prism(end)?, BooleanOp::Intersect, contract),
        None => Ok(None),
    }
}

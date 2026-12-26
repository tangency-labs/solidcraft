//! Not upstream: a convex round refused because it ends on a step at the very vertex where the
//! face it rolls on runs on tangentially into the next one, built as the round of the part with
//! its wall carried on past the step, kept on the part's side of the step's plane.
//!
//! The kernel plans it ([`solidcore::blend::past_seam`], whose note gives the construction);
//! here the steps are built with the booleans.

use solidcore::blend::past_opening::edges_through;
use solidcore::blend::past_seam::plan;
use solidcore::geom::attribute::{ids, Attribute, AttributeHandle, AttributeHandlers, Behavior};
use solidcore::{EntityRef, Vec3};

use super::past_opening::{column_of, within};
use super::{
    blend_expect, blend_impl_in, done, edge_point, rounds_cross, Blend, BlendOptions, Corners,
    InTurn, SplitEnds, TURN_OVER_ANGLE,
};
use crate::body::Contract;
use crate::measure::PointClass;
use crate::session::with_body;
use crate::{Body, BooleanOp, Error, Result};

/// The attribute id of the faces the round on the carried-on body made, carried through the
/// booleans; below [`super::round_into_wall`]'s.
const SEAM_MADE_ID: u64 = ids::USER_1 - 10;

/// The mark of [`SEAM_MADE_ID`].
#[derive(Debug, Clone, PartialEq)]
struct SeamMade;

impl AttributeHandlers for SeamMade {}

/// The convex round of `each` (one radius) on the edges at `edges` of `body` (through `order`),
/// refused by every other way of building it, built as the module says. `body` takes the result;
/// the faces the round made, by index in its face list. `None`, `body` untouched, where the
/// kernel plans no such end, a boolean gives nothing, the edges are not found again on the
/// carried-on body or run on past the columns, or the round there is refused.
///
/// # Errors
/// The round's cancellation, the session running out of fuel, the contract's refusals, and
/// [`Error::ChangedMeanwhile`] where `body` changed while this was built.
pub(super) fn round_past_seam(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    each: &[f64],
    options: BlendOptions,
    split: SplitEnds,
) -> Result<Option<Vec<usize>>> {
    let Some(&radius) = each.first() else {
        return Ok(None);
    };
    if each.iter().any(|&r| r != radius) {
        return Ok(None);
    }
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let planned = with_body("round_past_seam", &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut picked = Vec::with_capacity(edges.len());
        for &i in edges {
            match edge_order.get(i) {
                Some(&e) if b.edge_list().contains(&e) => picked.push(e),
                _ => return Ok(Ok(None)),
            }
        }
        let Some(plans) = plan(k, b, &picked, radius)? else {
            return Ok(Ok(None));
        };
        let mut mids = Vec::with_capacity(picked.len());
        for &e in &picked {
            match edge_point(k, b, e)? {
                Some(p) => mids.push(p),
                None => return Ok(Ok(None)),
            }
        }
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some((plans, mids, expect))))
    })??;
    let Some((plans, mids, expect)) = planned else {
        return Ok(None);
    };
    // the wall carried on past each step, under the top's next face
    let mut carried = snapshot.copy()?;
    let mut columns = Vec::with_capacity(plans.len());
    for p in &plans {
        let column = column_of(p.frame, &p.profile, p.levels)?;
        let Some(fill) = within(&column, p.support)? else {
            return Ok(None);
        };
        let beyond = column_of(p.frame, &p.beyond, p.clear)?;
        let Some(cleared) = crate::boolean::boolean(carried, beyond, BooleanOp::Subtract)? else {
            return Ok(None);
        };
        let Some(joined) = crate::boolean::boolean(cleared, fill, BooleanOp::Union)? else {
            return Ok(None);
        };
        carried = joined;
        columns.push(column);
    }
    // the picked edges on that body, and their run-on along the columns
    let tolerance = plans.iter().map(|p| p.tolerance).fold(0.0_f64, f64::max);
    let mut at = with_body("round_past_seam", &carried, |k, b| {
        let native = b.edge_list().to_vec();
        let mut at = Vec::new();
        for m in &mids {
            let through = edges_through(k, b, Vec3::new(m[0], m[1], m[2]), tolerance)?;
            for e in through {
                if let Some(i) = native.iter().position(|&n| n == e) {
                    if !at.contains(&i) {
                        at.push(i);
                    }
                }
            }
        }
        Ok(Ok::<_, Error>(at))
    })??;
    if at.len() != mids.len() {
        return Ok(None);
    }
    let chain = crate::blend::tangent_chain(&carried, None, &at, &[], TURN_OVER_ANGLE)?;
    let mut run_on = vec![false; columns.len()];
    for &i in &chain.members {
        if at.contains(&i) {
            continue;
        }
        let points = with_body("round_past_seam", &carried, |k, b| {
            let Some(&e) = b.edge_list().get(i) else {
                return Ok(Ok::<_, Error>(None));
            };
            let (Some(mid), Some(ends)) = (edge_point(k, b, e)?, super::edge_end_points(b, e)?)
            else {
                return Ok(Ok(None));
            };
            Ok(Ok(Some((mid, ends.map(|p| [p.x, p.y, p.z])))))
        })??;
        let Some((mid, [start, end])) = points else {
            continue;
        };
        for (column, met) in columns.iter().zip(&mut run_on) {
            if column.classify_point(mid)? == PointClass::Outside {
                continue;
            }
            // a run-on joined to an edge past the column would round that edge too
            if column.classify_point(start)? == PointClass::Outside
                || column.classify_point(end)? == PointClass::Outside
            {
                return Ok(None);
            }
            at.push(i);
            *met = true;
            break;
        }
    }
    if run_on.contains(&false) {
        return Ok(None);
    }
    // the caller's judge is asked of the body it keeps, not of the carried-on one
    let inner = BlendOptions {
        judge: None,
        ..options
    };
    let rounded = carried.copy()?;
    let made = match blend_impl_in(
        &rounded,
        None,
        Blend::Round,
        &at,
        &vec![radius; at.len()],
        &[],
        &[],
        Corners::Filled,
        inner,
        InTurn::Yes,
        split,
    ) {
        Ok(made) => made.made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => return Ok(None),
    };
    with_body("round_past_seam", &rounded, |_, b| {
        let faces = b.face_list().to_vec();
        for i in &made {
            if let Some(&f) = faces.get(*i) {
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(SEAM_MADE_ID, Behavior::Copy, SeamMade),
                )?;
            }
        }
        Ok(Ok::<_, Error>(()))
    })??;
    // what the round takes, up to the steps' planes
    let Some(mut taken) = crate::boolean::boolean(carried, rounded, BooleanOp::Subtract)? else {
        return Ok(None);
    };
    for column in columns {
        let Some(kept) = crate::boolean::boolean(taken, column, BooleanOp::Subtract)? else {
            return Ok(None);
        };
        taken = kept;
    }
    let Some(out) = crate::boolean::boolean(snapshot, taken, BooleanOp::Subtract)? else {
        return Ok(None);
    };
    let made = with_body("round_past_seam", &out, |k, b| {
        let mut made = Vec::new();
        let mut faces = Vec::new();
        for (i, f) in b.face_list().to_vec().into_iter().enumerate() {
            let marks: Vec<AttributeHandle> = b
                .entity_attributes(EntityRef::Face(f))
                .iter()
                .filter(|(_, a)| a.attribute_id() == SEAM_MADE_ID)
                .map(|&(h, _)| h)
                .collect();
            if !marks.is_empty() {
                made.push(i);
                faces.push(f);
            }
            for h in marks {
                b.remove_attribute(EntityRef::Face(f), h)?;
            }
        }
        if made.is_empty() {
            return Ok(Ok(None));
        }
        if options.contract == Contract::Proved {
            match rounds_cross(k, b, &faces) {
                Ok(()) => {}
                Err(solidcore::SolidError::RoundRefused { .. }) => return Ok(Ok(None)),
                Err(e) => return Err(e),
            }
        }
        if let Err(e) = done(k, b, expect, options.contract)? {
            return Ok(Err(e));
        }
        Ok(Ok(Some(made)))
    })??;
    let Some(made) = made else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

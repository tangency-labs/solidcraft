//! Rounds of an inside corner's edge that end on two flats, one at each wall's foot
//! (tangency-labs/solidcraft#41764): the kernel finds such ends on the body before the rounds and
//! lays out what each lacks between the flat it is made to end on and the other
//! ([`solidcore::blend::fill_to_mitre`]), and [`join`] adds it to the rounded body. This module
//! holds the order of the steps; it computes no geometry of its own.

use solidcore::blend::fill_to_mitre::{self as kernel, FillToMitre};
use solidcore::geom::attribute::{Attribute, Behavior};
use solidcore::{EdgeId, EntityRef};

use super::fill_past_flat::copied;
use super::wall_carried_down::prism;
use super::{
    blend_expect, done, tag_step_end_faces, take_step_end_faces, BlendOptions, Blended, TurnMade,
    HIDDEN_ID,
};
use crate::boolean::boolean_with;
use crate::session::{read_body, with_body};
use crate::{Body, BooleanOp, Error, PointClass, Result};

/// The call's name in the session's records.
const CALL: &str = "blend_fill_to_mitre";

/// The pieces a pick's rounds may lack, and the copy of its body that the rounds and the pieces
/// are made on: a stop at any point of either leaves the body as it came in.
pub(super) struct Planned {
    /// The copy.
    pub(super) body: Body,
    /// The caller's order on the copy, where it gave one.
    pub(super) order: Option<crate::Order>,
    /// The pieces, at least one.
    pub(super) fills: Vec<FillToMitre>,
    /// How often the body had been open to change when it was copied.
    seen: u64,
}

impl Planned {
    /// Puts the copy, rounded, in the place of `body`, the one it was made of.
    ///
    /// # Errors
    /// [`Error::ChangedMeanwhile`], `body` untouched, where another call changed it meanwhile.
    pub(super) fn install(&self, body: &Body) -> Result<()> {
        if body.take_from_unchanged(&self.body, self.seen) {
            Ok(())
        } else {
            Err(Error::ChangedMeanwhile)
        }
    }
}

/// The native edges at `edges` of `all`, if every one is there.
fn picked(all: &[EdgeId], edges: &[usize]) -> Option<Vec<EdgeId>> {
    edges.iter().map(|&i| all.get(i).copied()).collect()
}

/// The pieces the constant rounds of `body`'s edges `edges` (through `order`, or the body's own
/// edge order) may lack at their ends, `sizes` one radius for all or one an edge. `None` where
/// there is none, for arguments the round refuses (the refusal is its own), and where the plan
/// fails, what it failed with forgotten: its failure refuses nothing, and the rounds stay as they
/// are made. `body` is unchanged, and copied only where an edge's end looks like one.
///
/// # Errors
/// A stop; [`Error::ChangedMeanwhile`] where another call changed `body` meanwhile.
pub(super) fn plan(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    sizes: &[f64],
) -> Result<Option<Planned>> {
    let each: Vec<f64> = match sizes {
        &[one] => vec![one; edges.len()],
        each => each.to_vec(),
    };
    if edges.is_empty()
        || each.len() != edges.len()
        || !each.iter().all(|r| r.is_finite() && *r > 0.0)
    {
        return Ok(None);
    }
    let failed = crate::session::failed_so_far();
    match plan_on_copy(body, order, edges, &each) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(_) => {
            crate::session::failure_back(failed);
            Ok(None)
        }
        planned => planned,
    }
}

/// [`plan`] on a copy of `body`, `each` the radius of each edge. Where it finds a piece, the
/// rounds get a copy of their own: planning may have built trims on the first.
fn plan_on_copy(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    each: &[f64],
) -> Result<Option<Planned>> {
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
            Some(picked) => kernel::plan(k, b, &picked, each).map(Some),
            None => Ok(None),
        }
    })?
    .unwrap_or_default();
    if fills.is_empty() {
        return Ok(None);
    }
    let (copy, copy_order, seen) = copied(body, order)?;
    if seen != planned_on {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Planned {
        body: copy,
        order: copy_order,
        fills,
        seen,
    }))
}

/// The rounded `body` with each of `fills` it lacks joined on, and `blended` with its faces'
/// indices on the result. `None`, `body` untouched, where it lacks none, where a piece does not
/// close against the walls and the flat the round ended on (an opening in one of them), and where
/// a join makes or loses a solid.
///
/// # Errors
/// The kernel's from the joins; the contract's refusals of `options`; [`Error::ChangedMeanwhile`]
/// where another call changed `body` meanwhile.
pub(super) fn join(
    body: &Body,
    blended: &Blended,
    fills: &[FillToMitre],
    options: BlendOptions,
) -> Result<Option<Blended>> {
    let (mut out, seen) = body.copy_counted()?;
    let mut lacking = Vec::new();
    for fill in fills {
        let p = fill.inside;
        if out.classify_point([p.x, p.y, p.z])? == PointClass::Outside {
            lacking.push(fill);
        }
    }
    if lacking.is_empty() {
        return Ok(None);
    }
    let solids = out.solid_count()?;
    let expect = with_body(CALL, &out, |k, b| {
        Ok(Ok::<_, Error>(
            blend_expect(k, b, options.contract)?.judged_by(options.judge),
        ))
    })??;
    tag_step_end_faces(&out, &blended.made)?;
    for fill in lacking {
        let (section, between) = (prism(&fill.section)?, prism(&fill.between)?);
        let Some(piece) = boolean_with(section, between, BooleanOp::Intersect, options.contract)?
        else {
            return Ok(None);
        };
        let [round, hidden] = read_body(CALL, &piece, |k, b| {
            Ok(Ok::<_, Error>(kernel::faces_of(k, b, fill)?))
        })??;
        tag_step_end_faces(&piece, &round)?;
        hide(&piece, &hidden)?;
        let Some(joined) = boolean_with(out, piece, BooleanOp::Union, options.contract)? else {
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
    with_body(CALL, &out, |k, b| done(k, b, expect, options.contract))??;
    let made = take_step_end_faces(&out)?;
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Blended {
        made,
        ..blended.clone()
    }))
}

/// Checks an unfilled result before it replaces the input. An opening across the cap's
/// contact with a rail can prevent the piece's hidden faces from closing. The round then
/// needs a trimmed piece; returning the one-flat cap alone silently loses material.
/// An opening wholly between the flats, such as a duct below the cap, does not cross this
/// junction and retains its existing construction.
///
/// # Errors
/// A classification failure; a typed refusal when a needed foot beside retained support
/// was not built at an opening across the cap's contact with its rail.
pub(super) fn check_unfilled(original: &Body, rounded: &Body, fills: &[FillToMitre]) -> Result<()> {
    for fill in fills {
        let p = fill.inside;
        if rounded.classify_point([p.x, p.y, p.z])? != PointClass::Outside {
            continue;
        }
        let p = fill.support_contact;
        if original.classify_point([p.x, p.y, p.z])? == PointClass::Outside {
            continue;
        }
        let p = fill.cap_contact;
        if original.classify_point([p.x, p.y, p.z])? == PointClass::Outside {
            return Err(Error::Refused {
                operation: CALL,
                reason: "an opening crosses the round's cap at a contact rail and its foot between the two flats was not built",
            });
        }
    }
    Ok(())
}

/// Marks the faces of `piece` at the places `hidden`, which its join must leave nothing of.
fn hide(piece: &Body, hidden: &[usize]) -> Result<()> {
    with_body(CALL, piece, |_, b| {
        for (i, f) in b.face_list().to_vec().into_iter().enumerate() {
            if hidden.contains(&i) {
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(HIDDEN_ID, Behavior::Copy, TurnMade),
                )?;
            }
        }
        Ok(Ok::<_, Error>(()))
    })?
}

/// Whether anything is left of a face [`hide`] marked.
fn any_hidden(out: &Body) -> Result<bool> {
    read_body(CALL, out, |_, b| {
        Ok(b.face_list().iter().any(|&f| {
            b.entity_attributes(EntityRef::Face(f))
                .iter()
                .any(|(_, a)| a.attribute_id() == HIDDEN_ID)
        }))
    })
}

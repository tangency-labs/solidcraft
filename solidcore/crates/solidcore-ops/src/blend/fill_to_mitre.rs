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
use crate::{Body, BooleanOp, Contract, Error, Result};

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
/// indices on the result. `None`, `body` untouched, where a piece cannot be built, does not
/// close against the walls and the flat the round ended on (an opening in one of them), or a
/// join makes or loses a solid. Pieces already present are left alone by exact subtraction;
/// differences certified as openings of `original` stay open without undoing other fills.
///
/// # Errors
/// The kernel's from the joins; the contract's refusals of `options`; [`Error::ChangedMeanwhile`]
/// where another call changed `body` meanwhile.
pub(super) fn join(
    original: &Body,
    body: &Body,
    blended: &Blended,
    fills: &[FillToMitre],
    options: BlendOptions,
) -> Result<Option<Blended>> {
    let (mut out, seen) = body.copy_counted()?;
    let solids = out.solid_count()?;
    let expect = with_body(CALL, &out, |k, b| {
        Ok(Ok::<_, Error>(
            blend_expect(k, b, options.contract)?.judged_by(options.judge),
        ))
    })??;
    tag_step_end_faces(&out, &blended.made)?;
    for fill in fills {
        let Some(piece) = piece(fill, options.contract)? else {
            return Ok(None);
        };
        // The whole piece, not one interior witness, decides whether anything is missing.
        let Some(missing) = boolean_with(
            piece.copy()?,
            out.copy()?,
            BooleanOp::Subtract,
            options.contract,
        )?
        else {
            continue;
        };
        // The other end alternative can already be present except for an opening.
        // Filling that void would put the pocket back and can discard a needed fill
        // joined earlier in this loop. Certify the omission before attempting the union.
        let failed = crate::session::failed_so_far();
        let note = crate::session::note();
        match omitted_in_opening(original, &piece, &missing) {
            Ok(true) => continue,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                return Err(e);
            }
            // An unavailable certificate changes nothing about the ordinary join.
            Ok(false) | Err(_) => {
                crate::session::failure_back(failed);
                crate::session::note_back(note);
            }
        }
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

/// Builds the kernel's whole planned piece, without clipping it to an opening.
fn piece(fill: &FillToMitre, contract: Contract) -> Result<Option<Body>> {
    boolean_with(
        prism(&fill.section)?,
        prism(&fill.between)?,
        BooleanOp::Intersect,
        contract,
    )
}

/// Checks an unfilled result before it replaces the input. Each whole planned piece must
/// already be present, but for what one bounded opening takes from it (its exact difference
/// from the round is empty or certified wholly in that opening), or cover one opening's
/// entire mouth on its supporting wall. A pocket crossing just part of a piece cannot excuse
/// what is missing beside the pocket.
///
/// # Errors
/// A typed refusal when a piece is missing and containment is not proved; cancellation,
/// exhausted fuel or a concurrent change. Other proof errors are refusals, never acceptance.
pub(super) fn check_unfilled(
    original: &Body,
    rounded: &Body,
    fills: &[FillToMitre],
    contract: Contract,
) -> Result<()> {
    match unfilled_in_openings(original, rounded, fills, contract) {
        Ok(true) => Ok(()),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Ok(false) | Err(_) => Err(Error::Refused {
            operation: CALL,
            reason: "an opening crosses the round's cap at a contact rail and its foot between the two flats was not built",
        }),
    }
}

/// The whole-boundary certificates behind [`check_unfilled`]. No point classification participates.
fn unfilled_in_openings(
    original: &Body,
    rounded: &Body,
    fills: &[FillToMitre],
    contract: Contract,
) -> Result<bool> {
    for fill in fills {
        let Some(piece) = piece(fill, contract)? else {
            return Ok(false);
        };
        let Some(missing) = boolean_with(
            piece.copy()?,
            rounded.copy()?,
            BooleanOp::Subtract,
            contract,
        )?
        else {
            continue;
        };
        // A pocket may cut a corner off a piece that is otherwise there: only what is
        // missing has to be the pocket's.
        if omitted_in_opening(original, &piece, &missing)? {
            continue;
        }
        return Ok(false);
    }
    Ok(true)
}

/// Whether the existing opening certificates permit leaving this difference unfilled.
/// Construction and final validation ask the same question of the same whole piece.
fn omitted_in_opening(original: &Body, piece: &Body, missing: &Body) -> Result<bool> {
    let openings = read_body(CALL, original, |k, b| {
        Ok(Ok::<_, Error>(kernel::openings(k, b)?))
    })??;
    Ok(
        read_body(CALL, missing, |k, b| kernel::in_opening(k, b, &openings))?
            || read_body(CALL, piece, |k, b| kernel::covers_opening(k, b, &openings))?,
    )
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

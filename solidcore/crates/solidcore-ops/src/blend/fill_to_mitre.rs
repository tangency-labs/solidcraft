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
    /// The pieces, at least one, each with whether its round is refused without it.
    fills: Vec<(FillToMitre, bool)>,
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

    /// The rounds `blended` made on [`Self::body`], with the pieces they lack joined on, put in
    /// the place of `body`. Where not all can be joined, those that must be alone; where no piece
    /// must, the rounds as they were made.
    ///
    /// # Errors
    /// A stop; why a piece that must be there cannot be joined; and [`Error::ChangedMeanwhile`]
    /// where another call changed `body` meanwhile; `body` is untouched.
    pub(super) fn finish(
        &self,
        body: &Body,
        blended: Blended,
        options: BlendOptions,
    ) -> Result<Blended> {
        let made = self.filled_on(&self.body, body, blended, options)?;
        self.install(body)?;
        Ok(made)
    }

    /// [`Self::finish`] without putting the copy in the place of `original`, for rounds made on
    /// `rounded`: [`Self::body`], or another copy of `original` that a pick's other pieces are
    /// made on too.
    ///
    /// # Errors
    /// As [`Self::finish`].
    pub(super) fn filled_on(
        &self,
        rounded: &Body,
        original: &Body,
        blended: Blended,
        options: BlendOptions,
    ) -> Result<Blended> {
        let filled = if self.fills.iter().all(|(_, must)| *must) {
            None
        } else {
            self.try_all(rounded, &blended, options)?
        };
        let made = if let Some(filled) = filled {
            filled
        } else if self.fills.iter().any(|(_, must)| *must) {
            let must = self.fills.iter().filter(|(_, must)| *must);
            let Some(filled) = join(rounded, &blended, must.map(|(fill, _)| fill), options)? else {
                self.check_openings(original, rounded, options)?;
                return Err(Error::Unsupported(
                    "a round of an inside corner ends on two faces, and its end cannot be run on to both",
                ));
            };
            filled
        } else {
            blended
        };
        self.check_openings(original, rounded, options)?;
        Ok(made)
    }

    /// [`join`] of every piece, or `None` where that fails, what it failed with forgotten.
    ///
    /// # Errors
    /// A stop.
    fn try_all(
        &self,
        rounded: &Body,
        blended: &Blended,
        options: BlendOptions,
    ) -> Result<Option<Blended>> {
        let failed = crate::session::failed_so_far();
        match crate::attempts::run_opt("ops.blend.fill_to_mitre", || {
            join(
                rounded,
                blended,
                self.fills.iter().map(|(fill, _)| fill),
                options,
            )
        }) {
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                Err(e)
            }
            Ok(None) | Err(_) => {
                crate::session::failure_back(failed);
                Ok(None)
            }
            filled => filled,
        }
    }

    /// Refuses the rounds made on `rounded` where an opening of a face at the corner kept them
    /// from ending on both flats, and they are short for certain: the opening's rim comes into the
    /// piece, part of the piece is missing, and that part lies against a wall of `original`, the
    /// body before the rounds, that is there. Where only the opening's own room is missing, the
    /// round is whole; what cannot be shown refuses nothing.
    ///
    /// # Errors
    /// A stop, and the refusal; `original` is unchanged.
    fn check_openings(&self, original: &Body, rounded: &Body, options: BlendOptions) -> Result<()> {
        for (fill, _) in self.fills.iter().filter(|(fill, _)| !fill.rims.is_empty()) {
            let failed = crate::session::failed_so_far();
            match crate::attempts::run("ops.blend.short_at_opening", || {
                short_at_opening(original, rounded, fill, options)
            }) {
                Ok(true) => return Err(Error::Unsupported(OPENING)),
                Ok(false) => {}
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                    return Err(e);
                }
                Err(_) => crate::session::failure_back(failed),
            }
        }
        Ok(())
    }
}

/// Why [`Planned::check_openings`] refuses, and the way round it.
const OPENING: &str =
    "an opening in a wall lies where the fillet runs down onto the faces at its end; \
    make the fillet first, then cut the opening";

/// Whether `rounded` lacks a part of `fill`'s piece that is not only the room of an opening of
/// `original`, the body before the round.
fn short_at_opening(
    original: &Body,
    rounded: &Body,
    fill: &FillToMitre,
    options: BlendOptions,
) -> Result<bool> {
    let (section, between) = (prism(&fill.section)?, prism(&fill.between)?);
    let Some(piece) = boolean_with(section, between, BooleanOp::Intersect, options.contract)?
    else {
        return Ok(false);
    };
    let rims: Vec<[f64; 3]> = fill
        .rims
        .iter()
        .flatten()
        .map(|p| [p.x, p.y, p.z])
        .collect();
    if !any_at(&piece, &rims, |at| at != PointClass::Outside)? {
        return Ok(false);
    }
    let whole = piece.volume(1e-6)?;
    let Some(missing) = boolean_with(
        piece,
        rounded.copy()?,
        BooleanOp::Subtract,
        options.contract,
    )?
    else {
        return Ok(false);
    };
    if kernel::is_leftover(missing.volume(1e-6)?, whole) {
        return Ok(false);
    }
    let behind = read_body(CALL, &missing, |k, b| {
        Ok(Ok::<_, Error>(kernel::behind_walls(k, b, fill)?))
    })??;
    let behind: Vec<[f64; 3]> = behind.iter().map(|p| [p.x, p.y, p.z]).collect();
    any_at(&original.copy()?, &behind, |at| at == PointClass::Inside)
}

/// Whether `is` holds for where one of `points` lies in `body`.
fn any_at(body: &Body, points: &[[f64; 3]], is: impl Fn(PointClass) -> bool) -> Result<bool> {
    for at in body.classify_points(points)? {
        if is(at?) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The native edges at `edges` of `all`, if every one is there.
fn picked(all: &[EdgeId], edges: &[usize]) -> Option<Vec<EdgeId>> {
    edges.iter().map(|&i| all.get(i).copied()).collect()
}

/// The pieces the constant rounds of `body`'s edges `edges` (through `order`, or the body's own
/// edge order) may lack at their ends, `sizes` one radius for all or one an edge. `None` where
/// there is none, for arguments the round refuses (the refusal is its own), and, unless one of
/// `must` holds, where the plan fails, what it failed with forgotten: its failure refuses
/// nothing, and the rounds stay as they are made. `must` says of each edge whether its round is
/// refused where it lacks a piece that cannot be joined on; empty, none is. `body` is unchanged, and copied only where an edge's end looks like one.
///
/// # Errors
/// A stop; [`Error::ChangedMeanwhile`] where another call changed `body` meanwhile; where
/// one of `must` holds, the plan's own.
pub(super) fn plan(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    sizes: &[f64],
    must: &[bool],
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
    match plan_on_copy(body, order, edges, &each, must) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(_) if !must.contains(&true) => {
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
    must: &[bool],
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
    let fills = fills.into_iter().map(|fill| {
        let must = must.get(fill.edge).copied().unwrap_or(false);
        (fill, must)
    });
    Ok(Some(Planned {
        body: copy,
        order: copy_order,
        fills: fills.collect(),
        seen,
    }))
}

/// The rounded `body` with each of `fills` it lacks joined on, and `blended` with its faces'
/// indices on the result, both as they are where it lacks none. `None`, `body` untouched, where a
/// piece does not close against the walls and the flat the round ended on (an opening in one of them), and where
/// a join makes or loses a solid.
///
/// # Errors
/// The kernel's from the joins; the contract's refusals of `options`; [`Error::ChangedMeanwhile`]
/// where another call changed `body` meanwhile.
fn join<'a>(
    body: &Body,
    blended: &Blended,
    fills: impl Iterator<Item = &'a FillToMitre>,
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
        return Ok(Some(blended.clone()));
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

/// Marks the faces of `piece` at the places `hidden`, which its join must leave nothing of.
pub(super) fn hide(piece: &Body, hidden: &[usize]) -> Result<()> {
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
pub(super) fn any_hidden(out: &Body) -> Result<bool> {
    read_body(CALL, out, |_, b| {
        Ok(b.face_list().iter().any(|&f| {
            b.entity_attributes(EntityRef::Face(f))
                .iter()
                .any(|(_, a)| a.attribute_id() == HIDDEN_ID)
        }))
    })
}

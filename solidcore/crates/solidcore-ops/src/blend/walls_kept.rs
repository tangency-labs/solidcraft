//! Not upstream (tangency-labs/solidcraft#41106): a chamfer wider than the strip of a flat face in
//! front of a wall standing on it is carried straight on under the wall by the chamfer
//! executive, and leaves the wall hanging. Where a wall on that face runs on to the end of the
//! part, the chamfer is given back the material the walls stand on, so it stops at their sides,
//! as the chamfer of the part before the walls were added does.
//!
//! The kernel finds the faces ([`walls_to_the_end`]). Here, once the chamfer is made: what stands
//! on the face's plane is taken as a body of its own, its undersides in that plane are moved down
//! past the chamfer (an offset, which carries the walls on along their own surfaces), and
//! what of that the chamfer took is joined back on. The undersides are read from the chamfered
//! body, so a wall chamfered in the same step stands on what is left of it. The chamfer stays as
//! it was made where it took nothing from under a wall, or where one of these steps is refused.

use solidcore::blend::round_into_wall::{
    is_a_piece, larger_setback, undersides, walls_to_the_end, StandingWalls,
};
use solidcore::topology::EdgeId;

use super::round_into_wall::{mark_made, rectangle, swept, take_marks};
use super::{blend_expect, done, BlendOptions, ChamferSecond};
use crate::body::Expect;
use crate::session::with_body;
use crate::{Body, BooleanOp, Error, Result};

/// How finely a volume is measured to tell a piece of the part from the rounding of a cut.
const MEASURED: f64 = 1e-6;

/// The part before a chamfer that can reach in under walls, and the faces they stand on.
struct Before {
    part: Body,
    /// The caller's order, on [`Self::part`].
    order: Option<crate::Order>,
    /// How often the caller's body had been changed when [`Self::part`] was copied from it.
    seen: u64,
    walls: Vec<StandingWalls>,
    expect: Expect,
}

/// The chamfer `chamfer` of the edges of `body` at `edges` (through `order`), `distance` back
/// along one face of each and by `second` on the other, given back what it took from under the
/// walls that run on to the end of the part and what else stands on their faces. `made`: the
/// faces its answer says it made, by index in the face list, where it says so; they are named
/// again on the body given back. Built on a copy that `body` takes at the end, so an error, a
/// cancellation between the two too, leaves `body` as it was: `chamfer` gets the body to
/// chamfer and the order of it.
///
/// # Errors
/// Those of `chamfer`; the cancellation, the session running out of fuel, and
/// [`Error::ChangedMeanwhile`] where `body` changed meanwhile.
pub(super) fn walls_kept<T>(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    (distance, second): (f64, ChamferSecond),
    options: BlendOptions,
    chamfer: impl FnOnce(&Body, Option<&crate::Order>) -> Result<T>,
    made: impl FnOnce(&mut T) -> Option<&mut Vec<usize>>,
) -> Result<T> {
    let Some(before) = or_none(|| before(body, order, edges, (distance, second), options))? else {
        return chamfer(body, order);
    };
    // the chamfer's copy is one of the part, not of `body` again: an edit of `body` by another
    // thread in between would be on one of the two only
    let (work, order) = match &before.order {
        Some(o) => {
            let (work, order) = before.part.copy_with_order(o)?;
            (work, Some(order))
        }
        None => (before.part.copy()?, None),
    };
    let mut chamfered = chamfer(&work, order.as_ref())?;
    let listed = made(&mut chamfered);
    let faces = listed.as_ref().map_or(&[][..], |f| f.as_slice());
    let given = or_none(|| give_back(&work, &before, faces, options))?;
    if let (Some(listed), Some(given)) = (listed, given) {
        *listed = given;
    }
    if body.take_from_unchanged(&work, before.seen) {
        Ok(chamfered)
    } else {
        Err(Error::ChangedMeanwhile)
    }
}

/// What `run` makes, `None` where it is refused, with nothing of the refusal noted: the chamfer
/// stands as it was made then, whatever a boolean or an offset here is refused for, so that no
/// chamfer that builds is refused for what it is to be given back.
/// That holds too for an error that says a boolean's own answer was wrong, as
/// [`Error::EmptyRefuted`]: that answer is thrown away and nothing of it is in the chamfer.
///
/// # Errors
/// The cancellation, the session running out of fuel, [`Error::ChangedMeanwhile`], and
/// [`Error::Internal`], which is no refusal but a fault.
fn or_none<T>(run: impl FnOnce() -> Result<Option<T>>) -> Result<Option<T>> {
    let note = crate::session::note();
    let failed = crate::session::failed_so_far();
    match run() {
        Err(
            e @ (Error::Cancelled
            | Error::OutOfFuel { .. }
            | Error::ChangedMeanwhile
            | Error::Internal(_)),
        ) => Err(e),
        Ok(Some(made)) => Ok(Some(made)),
        Ok(None) | Err(_) => {
            crate::session::note_back(note);
            crate::session::failure_back(failed);
            Ok(None)
        }
    }
}

/// `body` as it is before its chamfer, where the kernel finds walls for it to stop at.
fn before(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    (distance, second): (f64, ChamferSecond),
    options: BlendOptions,
) -> Result<Option<Before>> {
    let (part, order, seen) = if let Some(o) = order {
        let (part, order, seen) = body.copy_counted_with_order(o)?;
        (part, Some(order), seen)
    } else {
        let (part, seen) = body.copy_counted()?;
        (part, None, seen)
    };
    let found = with_body("walls_kept", &part, |k, b| {
        let list = order
            .as_ref()
            .map_or_else(|| b.edge_list(), |o| o.edges.as_slice());
        let picked: Option<Vec<EdgeId>> = edges
            .iter()
            .map(|&i| list.get(i).copied().filter(|e| b.edge_list().contains(e)))
            .collect();
        let Some(picked) = picked else {
            return Ok(Ok(None));
        };
        let setback = match second {
            ChamferSecond::Distance(d) => distance.max(d),
            ChamferSecond::Angle(a) => larger_setback(k, b, &picked, distance, a)?,
        };
        let walls = walls_to_the_end(k, b, &picked, setback)?;
        if walls.is_empty() {
            return Ok(Ok(None));
        }
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some((walls, expect))))
    })??;
    Ok(found.map(|(walls, expect)| Before {
        part,
        order,
        seen,
        walls,
        expect,
    }))
}

/// Gives the chamfered `body` back what its chamfer took from under the walls of `before`:
/// the faces the chamfer made (`made`, by index in the face list) as they are listed then. `None`,
/// `body` as it was, where the chamfer took nothing there or a step gives nothing.
///
/// # Errors
/// Those of the booleans, the offset and the check of the body built;
/// [`Error::ChangedMeanwhile`] where `body` changed meanwhile.
fn give_back(
    body: &Body,
    before: &Before,
    made: &[usize],
    options: BlendOptions,
) -> Result<Option<Vec<usize>>> {
    let (chamfered, seen) = body.copy_counted()?;
    let Some(taken) =
        crate::boolean::boolean(before.part.copy()?, chamfered.copy()?, BooleanOp::Subtract)?
    else {
        return Ok(None);
    };
    let all = taken.volume(MEASURED)?;
    let mut back = Vec::new();
    for walls in &before.walls {
        let Some(carried) = carried_down(&chamfered, walls)? else {
            continue;
        };
        if let Some(under) = crate::boolean::boolean(taken.copy()?, carried, BooleanOp::Intersect)?
        {
            if !is_a_piece(under.volume(MEASURED)?, all) {
                continue;
            }
            let undoes = with_body("walls_kept", &under, |k, b| {
                Ok(Ok::<_, Error>(walls.undoes_another(k, b)?))
            })??;
            if undoes {
                return Ok(None);
            }
            back.push(under);
        }
    }
    if back.is_empty() {
        return Ok(None);
    }
    let solids = chamfered.solid_count()?;
    let mut out = chamfered;
    mark_made(&out, made, 0)?;
    for under in back {
        let Some(joined) = crate::boolean::boolean(out, under, BooleanOp::Union)? else {
            return Ok(None);
        };
        out = joined;
    }
    if out.solid_count()? != solids {
        return Ok(None);
    }
    let faces = with_body("walls_kept", &out, |k, b| {
        if let Err(e) = done(k, b, before.expect, options.contract)? {
            return Ok(Err(e));
        }
        Ok(Ok(take_marks(b)?))
    })??;
    if faces.is_empty() && !made.is_empty() {
        return Ok(None);
    }
    if body.take_from_unchanged(&out, seen) {
        Ok(Some(faces))
    } else {
        Err(Error::ChangedMeanwhile)
    }
}

/// What stands on the plane of `walls` in `chamfered`, carried on down through the plane.
fn carried_down(chamfered: &Body, walls: &StandingWalls) -> Result<Option<Body>> {
    let outer = swept(&rectangle(walls.outline), walls.up, walls.height)?;
    let Some(standing) = crate::boolean::boolean(chamfered.copy()?, outer, BooleanOp::Intersect)?
    else {
        return Ok(None);
    };
    let (_, order) = standing.to_record()?;
    let under = with_body("walls_kept", &standing, |k, b| {
        let under = undersides(k, b, walls)?;
        Ok(Ok::<_, Error>(
            order
                .faces
                .iter()
                .enumerate()
                .filter(|(_, f)| under.contains(f))
                .map(|(i, _)| i)
                .collect::<Vec<usize>>(),
        ))
    })??;
    if under.is_empty() {
        return Ok(None);
    }
    crate::offset::offset_faces(&standing, &order, &under, walls.depth)?;
    Ok(Some(standing))
}

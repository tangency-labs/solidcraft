//! Not upstream (tangency-labs/solidcraft#42295): rounds of one radius on the rim of a recess with
//! flat walls, refused because one of them rolls past the flat face beside its edge and no
//! corner is built between such a round and the next.
//!
//! The kernel plans it ([`solidcore::blend::recess_rim`]: why the rounded part is the union of
//! the recess's sides, each with its own edge rounded). Here the steps are built with the
//! booleans, on pieces round the rim, so the rest of the part costs nothing:
//!
//! 1. the part within the ring round the rim; nothing of it may stand in the recess's opening;
//! 2. for each edge of the rim, the part within a block along it, with the edge rounded alone
//!    from one end of the block to the other;
//! 3. what the ring's piece has and none of the blocks', taken from the part.
//!
//! [`super::taken_whole::at_limit_apart`] is the counterpart for convex corners, where the rounds
//! alone are intersected.

use solidcore::blend::recess_rim::{plan, RecessRim, Side};
use solidcore::{EdgeId, FaceId, Vec3};

use super::taken_whole::{finished, mark_faces};
use super::{
    blend_expect, blend_impl_in, Blend, BlendOptions, Corners, EdgeOverflow, InTurn, SplitEnds,
};
use crate::session::with_body;
use crate::sweep::Curve;
use crate::{Body, BooleanOp, Error, Result};

/// How far apart in direction, in radians, two edges of a side may run on into each other: those
/// of a flat face and of the round it runs into are tangent.
const RUNS_ON: f64 = 1e-3;

/// The rounds of radius `size` on the edges at `edges` of `body` (through `order`), built as the
/// module says. `body` takes the result; the faces the rounds made, by index in its face list.
/// `None`, `body` untouched, where the kernel plans none, something stands in the recess, a side
/// is not rounded whole by the ball, or a step gives nothing.
///
/// # Errors
/// A step's cancellation or failure, the session running out of fuel, and
/// [`Error::ChangedMeanwhile`] where `body` changed while this was built.
pub(super) fn rounded_side_by_side(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    size: f64,
    options: BlendOptions,
) -> Result<Option<Vec<usize>>> {
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let planned = with_body("recess_rim", &snapshot, |k, b| {
        let list = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let Some(picked) = edges
            .iter()
            .map(|&i| list.get(i).copied())
            .collect::<Option<Vec<EdgeId>>>()
        else {
            return Ok(Ok(None));
        };
        let Some(rim) = plan(k, b, &picked, size)? else {
            return Ok(Ok(None));
        };
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(Some((rim, expect))))
    })??;
    let Some((rim, expect)) = planned else {
        return Ok(None);
    };
    let within = |corners: &[Vec3]| -> Result<Option<Body>> {
        let prism = raised(corners, rim.up, rim.height)?;
        crate::boolean::boolean(snapshot.copy()?, prism, BooleanOp::Intersect)
    };
    if within(&rim.opening)?.is_some() {
        return Ok(None);
    }
    let Some(mut taken) = within(&rim.ring)? else {
        return Ok(None);
    };
    for side in &rim.sides {
        let Some(piece) = within(&side.block)? else {
            return Ok(None);
        };
        if side.picked && !rounded(&piece, &rim, side, size, options)? {
            return Ok(None);
        }
        // none left: no round takes anything
        let Some(left) = crate::boolean::boolean(taken, piece, BooleanOp::Subtract)? else {
            return Ok(None);
        };
        taken = left;
    }
    let short = with_body("recess_rim", &taken, |k, b| {
        Ok(Ok::<_, Error>(rim.cut_short(k, b)?))
    })??;
    if short {
        return Ok(None);
    }
    let Some(out) = crate::boolean::boolean(snapshot, taken, BooleanOp::Subtract)? else {
        return Ok(None);
    };
    let Some(made) = finished("taken_whole_at_limit", &out, expect, options.contract, None)? else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

/// The prism over the polygon `corners`, `height` along `up`.
fn raised(corners: &[Vec3], up: Vec3, height: f64) -> Result<Body> {
    let a3 = |v: &Vec3| [v.x, v.y, v.z];
    let lines: Vec<Curve> = corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(a, b)| Curve::Line {
            start: a3(a),
            end: a3(b),
        })
        .collect();
    crate::sweep::extrude(
        &lines,
        a3(&up),
        height,
        0.0,
        crate::sweep::DraftCorner::default(),
        true,
    )
}

/// Rounds the edge of `side` on `cut`, the part within the side's block, with the edges it runs
/// on into, and marks the faces made; whether that rounded it as the ball rolls, from one end
/// of the block to the other.
fn rounded(
    cut: &Body,
    rim: &RecessRim,
    side: &Side,
    size: f64,
    options: BlendOptions,
) -> Result<bool> {
    let first = with_body("recess_rim", cut, |k, b| {
        Ok(Ok::<_, Error>(rim.edge_of(k, b, side)?))
    })??;
    let Some(first) = first else {
        return Ok(false);
    };
    let chain = super::tangent_chain(cut, None, &[first], &[], RUNS_ON)?;
    let whole = with_body("recess_rim", cut, |_, b| {
        let list = b.edge_list().to_vec();
        let chain: Vec<EdgeId> = chain
            .members
            .iter()
            .filter_map(|&i| list.get(i).copied())
            .collect();
        Ok(Ok::<_, Error>(rim.whole_along(b, side, &chain)?))
    })??;
    if !whole {
        return Ok(false);
    }
    let made = crate::attempts::run("ops.blend.recess_side", || {
        blend_impl_in(
            cut,
            None,
            Blend::Round,
            &chain.members,
            &[size],
            &[],
            &[],
            Corners::Filled,
            BlendOptions {
                // the caller's judge is asked of the body it keeps
                judge: None,
                // rounds asked together roll past a face narrower than their radius; one asked
                // alone keeps that face's far edge, another shape
                edge_overflow: EdgeOverflow::RollPast,
                ..options
            },
            InTurn::Yes,
            SplitEnds::No,
        )
    });
    match made {
        Ok(made) => {
            mark_faces("taken_whole_at_limit", cut, &made.made, 0)?;
            with_body("recess_rim", cut, |k, b| {
                let faces: Vec<FaceId> = made
                    .made
                    .iter()
                    .filter_map(|&i| b.face_list().get(i).copied())
                    .collect();
                Ok(Ok::<_, Error>(rim.rolled(k, b, side, &faces)?))
            })?
        }
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Err(_) => Ok(false),
    }
}

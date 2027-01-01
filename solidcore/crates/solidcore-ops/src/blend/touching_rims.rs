//! Not upstream: the rims of openings that only touch each other, blended one after the other.
//!
//! Two bores through a plate that touch along a line: their rims are one tangent chain, and the
//! plate's top between them narrows to a point where they meet, so their blends overlap there and
//! the kernel makes no corner (tangency-labs/solidcraft#46361). The kernel's plan
//! ([`solidcore::blend::touching_rims`]) says which edges are of one rim and why the blends can be
//! built apart; here they are, in its turns or the other way round.
//!
//! What a blend takes off beside the other rim does not depend on the order, but whether it is
//! built can: a wide blend of one rim can take a short edge of the other away whole, and that
//! edge is then not there for its own turn.

use solidcore::blend::touching_rims::plan;
use solidcore::topology::EdgeId;
use solidcore::EntityRef;

use super::{
    in_turns, left_sharp, native_places, Asked, Blend, BlendOptions, Blended, LaterContact,
    OntoEarlier, TurnBuild, TurnFeet, Turned, PICKED_ID, TURN_MADE_ID, TURN_OVER_ANGLE,
};
use crate::session::ask_body;
use crate::{Body, Error, Result};

/// The blends `kind` of `asked` on rims that only touch each other, each rim in its turn.
/// `body` takes the result. `None`, `body` untouched, where no rims touch so, where a turn is
/// refused in both orders, or where a piece of an asked edge is left sharp.
///
/// # Errors
/// The kernel's errors from the plan and the copies, a turn's cancellation, and
/// [`Error::ChangedMeanwhile`] where `body` changed while this was built.
pub(super) fn in_turns_of_rims(
    body: &Body,
    asked: Asked<'_>,
    kind: Blend,
    options: BlendOptions,
) -> Result<Option<Blended>> {
    let Asked {
        order,
        edges,
        each,
        edge_turns,
        split,
    } = asked;
    // everything is read from one copy, and the turns are taken on it: a change to `body`
    // meanwhile is then seen when the result is put in its place
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let Some(places) = native_places(&snapshot, copied_order.as_ref(), edges)? else {
        return Ok(None);
    };
    let planned = ask_body("blend_touching_rims", &snapshot, |k, b| {
        // inside a turn of other blends: these turns would take the marks of the faces that the
        // earlier ones made, which the turns outside still ask for
        let within = b.face_list().iter().any(|&f| {
            b.entity_attributes(EntityRef::Face(f))
                .iter()
                .any(|(_, a)| a.attribute_id() == TURN_MADE_ID)
        });
        if within {
            return Ok(Ok::<_, Error>(None));
        }
        let native = b.edge_list().to_vec();
        let picked: Option<Vec<EdgeId>> = places.iter().map(|&p| native.get(p).copied()).collect();
        Ok(Ok(match picked {
            Some(picked) => plan(k, b, &picked, TURN_OVER_ANGLE)?,
            None => None,
        }))
    })??;
    let Some(turn_of) = planned else {
        return Ok(None);
    };
    let turns = turn_of.iter().max().map_or(0, |&t| t + 1);
    let turn_of: Vec<Option<usize>> = turn_of.into_iter().map(Some).collect();
    let forward: Vec<usize> = (0..turns).collect();
    let backward: Vec<usize> = (0..turns).rev().collect();
    for sequence in [forward, backward] {
        let turned = Turned {
            places: &places,
            turn_of: &turn_of,
            build: TurnBuild::Blend {
                kind,
                each,
                edge_turns,
                options,
                split,
            },
            caps: None,
            whole: false,
            strips: 0,
            measured: false,
            tag: PICKED_ID,
            alone: false,
            later_contact: LaterContact::Allow,
            onto_earlier: OntoEarlier::Allowed,
            feet: TurnFeet::AsMade,
        };
        let Some((out, made, _)) = in_turns(&snapshot, turned, &sequence)? else {
            continue;
        };
        if left_sharp(&snapshot, &places, &out)?.is_some() {
            continue;
        }
        if !body.take_from_unchanged(&out, seen) {
            return Err(Error::ChangedMeanwhile);
        }
        return Ok(Some(Blended {
            dropped: vec![false; edges.len()],
            holes: Vec::new(),
            made,
        }));
    }
    Ok(None)
}

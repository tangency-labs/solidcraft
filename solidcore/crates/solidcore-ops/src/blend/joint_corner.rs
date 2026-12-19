//! Not upstream: constant rounds of two chains that meet at a vertex where their corner's ball
//! rests on a face beyond the vertex's own, past a smooth joint of the side both roll on (a
//! step's edges and an end face's edges meeting where a narrow round runs into a leaning
//! side). That is an event of the geometry, read before the executives run: the kernel decides
//! whether it holds ([`solidcore::blend::joint_corner`], whose note gives the construction).
//! Where it holds, each chain is rounded alone on a copy of the body, where it ends at the
//! vertex as an End past a smooth edge, and the body takes the intersection of the copies: the
//! two rounds cut each other in their mitre. Nothing else is tried.

use solidcore::blend::blend_refusal::chains_among;
use solidcore::blend::fillet_executive::session::BAND_CHAIN_TANGENCY;
use solidcore::blend::joint_corner::{may_apply, plan, JointCorner};
use solidcore::geom::attribute::{Attribute, AttributeHandle, Behavior};
use solidcore::topology::{Brep, EdgeId};
use solidcore::EntityRef;

use super::{
    blend_expect, blend_impl_in, done, Asked, Blend, BlendOptions, Blended, Corners, EdgeTurn,
    InTurn, TurnMade, TURN_MADE_ID, TURN_OVER_ANGLE,
};
use crate::body::{Body, Expect};
use crate::boolean::{boolean_with, BooleanOp};
use crate::session::{read_body, with_body};
use crate::{Error, FitKind, Result, RoomReason};

/// The call's name in the session's records.
const CALL: &str = "blend_joint_corner";

/// The native edges at `edges` of `edge_order`, if every one is an edge of `b`.
fn picked(b: &Brep, edge_order: &[EdgeId], edges: &[usize]) -> Option<Vec<EdgeId>> {
    let mut picked = Vec::new();
    for &i in edges {
        match edge_order.get(i) {
            Some(&e) if b.edge_list().contains(&e) => picked.push(e),
            _ => return None,
        }
    }
    Some(picked)
}

/// Whether `e` stops the call: a cancellation, fuel run out, or `body` changed meanwhile.
fn stops(e: &Error) -> bool {
    matches!(
        e,
        Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile
    )
}

/// Whether every test of `after` (the tests a check failed, by number, each as often as it
/// failed) is one `before` holds at least as often.
fn no_new_failure(before: &[u32], after: &[u32]) -> bool {
    after.iter().all(|test| {
        let times = |tests: &[u32]| tests.iter().filter(|t| *t == test).count();
        times(after) <= times(before)
    })
}

/// The refusal where the event holds and its construction does not build. A chain's own
/// refusal as too large that names a size is the answer as it stands (the blend's own pass
/// builds at it before naming it). Anything else is refused at the corner as too large, its
/// corner not built, naming the radius under which the corner's ball rests on the vertex's
/// own faces, less the fit margin, where the kernel's plan has it (built before it is named,
/// too), with that bound.
fn refusal(corner: &JointCorner, cause: Option<Error>) -> Error {
    if let Some(e @ Error::TooLarge { size, .. }) = cause {
        if size > 0.0 {
            return e;
        }
    }
    Error::TooLarge {
        size: corner.own_fits.unwrap_or(0.0),
        kind: FitKind::Radius,
        at: Some([corner.at.x, corner.at.y, corner.at.z]),
        face: None,
        why: Some(RoomReason::CornerNotBuilt),
        builds: false,
        below: corner.own_below,
    }
}

/// What [`build`] builds from: the copy of the body, each asked edge's place in its native
/// edge list and its turn, the asked sizes and turns of the edges, and how many turns.
#[derive(Clone, Copy)]
struct Laid<'a> {
    snapshot: &'a Body,
    places: &'a [usize],
    turn_of: &'a [usize],
    each: &'a [f64],
    edge_turns: &'a [EdgeTurn],
    turns: usize,
}

/// The rounds of `asked` where the event of the module doc holds, read before the executives
/// run: built as that doc says, on copies of `body` taken before anything else is tried, and
/// `body` takes the result. The faces the rounds made, by index in the result's face list, are
/// [`Blended::made`]. A cheap read of `body`'s topology ([`may_apply`]) comes first, so a
/// round of any other edges costs no copy.
///
/// The chains ([`chains_among`]) take turns so that the two chains of a planned corner are in
/// different ones: each chain the first turn that no chain it meets so has taken, in the
/// body's own edge order, so the turns do not depend on the order of selection. Chains that
/// meet in a corner that is not planned stay in one turn, and that corner is built as before.
///
/// `None`, `body` untouched, only where the event does not hold: an index is past the edge
/// list, or the kernel has no plan. Then the blend goes on as before.
///
/// # Errors
/// Once the event holds, `body` untouched: [`Error::TooLarge`] ([`refusal`]) where a chain
/// alone is refused, the intersection is not built, the rounds take nothing off, the result is
/// not a solid that fails no test of the model check the body passes, or the blends' finish
/// contract (the caller's judge with it) refuses it. A cancellation, and a session running
/// out of fuel; [`Error::ChangedMeanwhile`] where another call changed `body` since the copy.
pub(super) fn rounds_meeting_past_a_joint(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
) -> Result<Option<Blended>> {
    let Asked {
        order,
        edges,
        each,
        edge_turns,
    } = asked;
    let may = read_body(CALL, body, |k, b| {
        let edge_order = order.map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let Some(picked) = picked(b, &edge_order, edges) else {
            return Ok(Ok(false));
        };
        Ok(Ok::<_, Error>(may_apply(k, b, &picked, each)?))
    })??;
    if !may {
        return Ok(None);
    }
    // the plan, the kernel's, on a copy of the body taken once, before anything is tried: the
    // body takes the result only if nothing changed it since
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let planned = with_body(CALL, &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let Some(picked) = picked(b, &edge_order, edges) else {
            return Ok(Ok(None));
        };
        let corners = plan(k, b, &picked, each, TURN_OVER_ANGLE)?;
        if corners.is_empty() {
            return Ok(Ok(None));
        }
        let chain_of = chains_among(k, b, &picked, BAND_CHAIN_TANGENCY)?;
        // each corner's two edges by their places in the asking
        let mut pairs = Vec::new();
        for corner in &corners {
            let at = corner.edges.map(|e| picked.iter().position(|p| *p == e));
            let [Some(first), Some(second)] = at else {
                return Ok(Ok(None));
            };
            pairs.push([first, second]);
        }
        // where the asked edges are in the native edge list, which a copy keeps
        let native = b.edge_list().to_vec();
        let places: Option<Vec<usize>> = picked
            .iter()
            .map(|e| native.iter().position(|n| n == e))
            .collect();
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Ok::<_, Error>(
            places.map(|places| (corners, pairs, chain_of, places, expect)),
        ))
    })??;
    let Some((corners, pairs, chain_of, places, expect)) = planned else {
        return Ok(None);
    };
    let Some(first_corner) = corners.first() else {
        return Ok(None);
    };
    let chain = |i: usize| chain_of.get(i).copied().unwrap_or(i);
    // two edges of one chain have no corner of two rounds between them
    if pairs.iter().any(|&[a, b]| chain(a) == chain(b)) {
        return Ok(None);
    }
    let mut by_place: Vec<usize> = (0..edges.len()).collect();
    by_place.sort_unstable_by_key(|&i| places.get(i).copied().unwrap_or(usize::MAX));
    let mut turn_of: Vec<Option<usize>> = vec![None; edges.len()];
    for &i in &by_place {
        if turn_of.get(i).copied().flatten().is_some() {
            continue;
        }
        let members: Vec<usize> = (0..edges.len()).filter(|&j| chain(j) == chain(i)).collect();
        let taken: Vec<usize> = pairs
            .iter()
            .filter_map(|&[a, b]| {
                let other = if members.contains(&a) {
                    b
                } else if members.contains(&b) {
                    a
                } else {
                    return None;
                };
                turn_of.get(other).copied().flatten()
            })
            .collect();
        // at most as many turns are taken as the chain has planned corners, so one is free
        let first = (0..=taken.len()).find(|t| !taken.contains(t));
        for j in members {
            if let (Some(slot), Some(first)) = (turn_of.get_mut(j), first) {
                *slot = Some(first);
            }
        }
    }
    let turn_of: Vec<usize> = turn_of.into_iter().map(|t| t.unwrap_or(0)).collect();
    let turns = turn_of.iter().max().map_or(0, |&t| t.saturating_add(1));
    // from here the event holds: this is the rounds' one construction, and where it does not
    // build that is the answer
    let laid = Laid {
        snapshot: &snapshot,
        places: &places,
        turn_of: &turn_of,
        each,
        edge_turns,
        turns,
    };
    let (out, made) = match build(laid, options, expect) {
        Ok(Some(built)) => built,
        Err(e) if stops(&e) => return Err(e),
        Ok(None) => return Err(refusal(first_corner, None)),
        Err(e) => return Err(refusal(first_corner, Some(e))),
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Blended {
        dropped: vec![false; edges.len()],
        holes: Vec::new(),
        made,
    }))
}

/// The construction of [`rounds_meeting_past_a_joint`] on its copy, the result checked: the
/// result and the faces the rounds made, by index in its face list. `None` where the
/// intersection leaves nothing or the result is not taken. Each turn's blend builds a body
/// that is not kept, so it runs without the caller's judge; the result is held to the blends'
/// finish contract under `expect`, the judge with it.
///
/// # Errors
/// A turn's refusal; the kernel's from the copies, the marks and the intersections.
fn build(
    laid: Laid<'_>,
    options: BlendOptions,
    expect: Expect,
) -> Result<Option<(Body, Vec<usize>)>> {
    let Laid {
        snapshot,
        places,
        turn_of,
        each,
        edge_turns,
        turns,
    } = laid;
    let contract = options.contract;
    let options = BlendOptions {
        judge: None,
        ..options
    };
    let mut out: Option<Body> = None;
    for turn in 0..turns {
        let (mut at, mut sizes, mut turns_for_at) = (Vec::new(), Vec::new(), Vec::new());
        for (i, &place) in places.iter().enumerate() {
            if turn_of.get(i) != Some(&turn) {
                continue;
            }
            at.push(place);
            sizes.push(each.get(i).copied().unwrap_or(0.0));
            if let Some(&et) = edge_turns.get(i) {
                turns_for_at.push(et);
            }
        }
        if at.is_empty() {
            continue;
        }
        // the copy keeps the order: an edge's place in it is its place in the snapshot
        let rounded = snapshot.copy()?;
        let made = blend_impl_in(
            &rounded,
            None,
            Blend::Round,
            &at,
            &sizes,
            &turns_for_at,
            &[],
            Corners::Filled,
            options,
            InTurn::Yes,
        )?;
        // every edge of the turn rounded whole: a result with an edge left out or a hole left
        // open is not the body with this chain rounded
        if made.dropped.iter().any(|d| *d) || !made.holes.is_empty() {
            return Ok(None);
        }
        with_body(CALL, &rounded, |_, b| {
            let faces = b.face_list().to_vec();
            for &i in &made.made {
                if let Some(&f) = faces.get(i) {
                    b.add_attribute(
                        EntityRef::Face(f),
                        Attribute::application(TURN_MADE_ID, Behavior::Copy, TurnMade),
                    )?;
                }
            }
            Ok(Ok::<_, Error>(()))
        })??;
        out = match out {
            None => Some(rounded),
            Some(so_far) => match boolean_with(so_far, rounded, BooleanOp::Intersect, contract)? {
                Some(both) => Some(both),
                None => return Ok(None),
            },
        };
    }
    let Some(out) = out else {
        return Ok(None);
    };
    // the blends' finish contract on the result, then the faces the rounds made, by index, and
    // the marks off
    let made = with_body(CALL, &out, |k, b| {
        if let Err(e) = done(k, b, expect, contract)? {
            return Ok(Err(e));
        }
        let mut made = Vec::new();
        for (i, f) in b.face_list().to_vec().into_iter().enumerate() {
            let marks: Vec<AttributeHandle> = b
                .entity_attributes(EntityRef::Face(f))
                .iter()
                .filter(|(_, a)| a.attribute_id() == TURN_MADE_ID)
                .map(|&(h, _)| h)
                .collect();
            if !marks.is_empty() {
                made.push(i);
            }
            for h in marks {
                b.remove_attribute(EntityRef::Face(f), h)?;
            }
        }
        Ok(Ok::<_, Error>(made))
    })??;
    // a solid that fails no test of the model check the body passes, with rounds in it, less
    // than the body; a stop in a check or a measure is the answer
    let report = match out.check(crate::CheckLevel::All) {
        Ok(report) => report,
        Err(e) if stops(&e) => return Err(e),
        Err(_) => return Ok(None),
    };
    let valid = report.is_valid()
        || match snapshot.check(crate::CheckLevel::All) {
            Ok(came) => no_new_failure(&came.failed_tests(), &report.failed_tests()),
            Err(e) if stops(&e) => return Err(e),
            Err(_) => false,
        };
    let (before, after) = match (snapshot.volume(1e-9), out.volume(1e-9)) {
        (Ok(before), Ok(after)) => (before, after),
        (Err(e), _) | (_, Err(e)) if stops(&e) => return Err(e),
        _ => return Ok(None),
    };
    if !valid || made.is_empty() || after.partial_cmp(&before) != Some(std::cmp::Ordering::Less) {
        return Ok(None);
    }
    Ok(Some((out, made)))
}

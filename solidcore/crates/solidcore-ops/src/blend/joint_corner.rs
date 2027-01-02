//! Not upstream: constant rounds of two chains that meet at a vertex where their corner's ball
//! rests on a face beyond the vertex's own, past a smooth joint of the side both roll on (a
//! step's edges and an end face's edges meeting where a narrow round runs into a leaning
//! side). That is an event of the geometry, read before the executives run: the kernel decides
//! whether it holds ([`solidcore::blend::joint_corner`], whose note gives the construction).
//! Where it holds, each chain is rounded alone on a copy of the body, where it ends at the
//! vertex as an End past a smooth edge, and the body takes the intersection of the copies: the
//! two rounds cut each other in their mitre. Nothing else is tried. The intersection holds
//! what the rounds take off and nothing a round adds, so the kernel plans only a request
//! whose edges are all convex; chains that have a corner of their own, at a vertex without a
//! planned corner, are rounded on one copy ([`turns_of`]).

use solidcore::blend::blend_refusal::chains_among;
use solidcore::blend::fillet_executive::session::BAND_CHAIN_TANGENCY;
use solidcore::blend::joint_corner::{may_apply, meeting_elsewhere, plan, JointCorner};
use solidcore::geom::attribute::{Attribute, AttributeHandle, Behavior};
use solidcore::topology::{Brep, EdgeId};
use solidcore::EntityRef;

use super::{
    blend_expect, blend_impl_in, done, Asked, Blend, BlendOptions, Blended, Corners, EdgeTurn,
    InTurn, SplitEnds, TurnMade, TURN_MADE_ID, TURN_OVER_ANGLE,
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

/// Whether `e` is the answer as it stands, whatever the corner: a stop ([`stops`]), or a
/// refusal that is not of the size, which the blend's session passes on the same way: a
/// surface not certified in the work its certificate is allowed
/// ([`Error::BlendNotCertified`]: the budget decides it, not the geometry, and a smaller
/// radius is not its remedy), or something the kernel does not build yet. So is a turn's
/// failure the kernel states ([`Error::BlendFailed`]) with a class of its own that a smaller
/// size is not the way out of: it keeps its class, status and statement, as the session
/// keeps them. A failure the kernel gives no reason for (class `Failed`) and one a size that
/// builds is the way out of are the corner's.
fn stands(e: &Error) -> bool {
    stops(e)
        || matches!(
            e,
            Error::BlendNotCertified { .. } | Error::Unsupported(_) | Error::Unported(_)
        )
        || matches!(
            e,
            Error::BlendFailed { class, .. }
                if *class != solidcore::error::ErrorKind::Failed && !class.sized()
        )
}

/// The refusal where the event holds and its construction does not build. A cause that is
/// the answer as it stands ([`stands`]) is passed on, and so is a chain's own refusal as too
/// large that names a size (the blend's own pass builds at it before naming it). Anything
/// else is refused at the corner as too large, its corner not built, naming as the estimate
/// the radius under which the corner's ball rests on the vertex's own faces, less the fit
/// margin, where the kernel's plan has it (built before it is named, too). That radius is
/// where the corner stops being the vertex's own, not a bound of what fits: past it the
/// rounds are built by this construction up to a radius the plan does not know, so the
/// refusal carries no bound.
fn refusal(corner: &JointCorner, cause: Option<Error>) -> Error {
    match cause {
        Some(e) if stands(&e) => return e,
        Some(e @ Error::TooLarge { size, .. }) if size > 0.0 => return e,
        _ => {}
    }
    Error::TooLarge {
        size: corner.own_fits.unwrap_or(0.0),
        kind: FitKind::Radius,
        at: Some([corner.at.x, corner.at.y, corner.at.z]),
        face: None,
        why: Some(RoomReason::CornerNotBuilt),
        builds: false,
        below: None,
    }
}

/// The turn of each asked edge: the copy of the body its round is built on. `chain_of` is
/// the tangent chain of each edge, `planned` the two edges of each planned corner, `meet`
/// the pairs of edges that meet at a vertex without a planned corner, `by_place` the edges in
/// the body's own order.
///
/// Chains joined by `meet`, straight or through other chains, are one group: they have
/// corners of their own, which are built with the rounds together, so a group takes one turn.
/// The two chains of a planned corner are built apart, so their groups take different turns:
/// each group the first turn that no group it has a planned corner with has taken, in the
/// body's own order, so the turns do not depend on the order of selection.
///
/// `None` where a planned corner's two edges are in one group (of one chain, or of chains
/// that also meet elsewhere): no turns build them both apart and together.
fn turns_of(
    chain_of: &[usize],
    planned: &[[usize; 2]],
    meet: &[[usize; 2]],
    by_place: &[usize],
) -> Option<Vec<usize>> {
    let count = chain_of.len();
    // each edge's group, named by the first edge in it: its chain's first, then merged
    let mut group: Vec<usize> = chain_of
        .iter()
        .map(|chain| chain_of.iter().position(|c| c == chain).unwrap_or(0))
        .collect();
    for &[a, b] in meet {
        let (ga, gb) = (group.get(a).copied()?, group.get(b).copied()?);
        let (keep, gone) = (ga.min(gb), ga.max(gb));
        for g in &mut group {
            if *g == gone {
                *g = keep;
            }
        }
    }
    let of = |i: usize| group.get(i).copied();
    if planned
        .iter()
        .any(|&[a, b]| of(a).is_none() || of(b).is_none() || of(a) == of(b))
    {
        return None;
    }
    let mut turn_of: Vec<Option<usize>> = vec![None; count];
    for &i in by_place {
        if turn_of.get(i).copied()?.is_some() {
            continue;
        }
        let mine = of(i)?;
        let taken: Vec<usize> = planned
            .iter()
            .filter_map(|&[a, b]| {
                let other = if of(a) == Some(mine) {
                    b
                } else if of(b) == Some(mine) {
                    a
                } else {
                    return None;
                };
                turn_of.get(other).copied().flatten()
            })
            .collect();
        // at most as many turns are taken as the group has planned corners, so one is free
        let first = (0..=taken.len()).find(|t| !taken.contains(t))?;
        for (slot, g) in turn_of.iter_mut().zip(&group) {
            if *g == mine {
                *slot = Some(first);
            }
        }
    }
    turn_of.into_iter().collect()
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
    split: SplitEnds,
}

/// The rounds of `asked` where the event of the module doc holds, read before the executives
/// run: built as that doc says, on copies of `body` taken before anything else is tried, and
/// `body` takes the result. The faces the rounds made, by index in the result's face list, are
/// [`Blended::made`]. A cheap read of `body`'s topology ([`may_apply`]) comes first, so a
/// round of any other edges costs no copy.
///
/// The chains ([`chains_among`]) take turns ([`turns_of`]) so that the two chains of a planned
/// corner are in different ones, and chains that meet in a corner that is not planned
/// ([`meeting_elsewhere`]) are in one, where that corner is built as before.
///
/// `None`, `body` untouched, only where the event does not hold: an index is past the edge
/// list, the kernel has no plan (it has none for a request with an edge that is not convex,
/// whose round the intersection would lose), or no turns hold the plan (a planned corner
/// between chains that also meet in a corner that is not). Then the blend goes on as before.
///
/// # Errors
/// Once the event holds, `body` untouched: [`Error::TooLarge`] ([`refusal`]) where a chain
/// alone is refused, the intersection is not built, the rounds take nothing off, the result is
/// not a solid that fails no test of the model check the body passes, or the blends' finish
/// contract (the caller's judge with it) refuses it. A turn's refusal that is not of the size
/// as it stands ([`stands`]): [`Error::BlendNotCertified`], and what the kernel does not
/// build yet. A cancellation, and a session running out of fuel;
/// [`Error::ChangedMeanwhile`] where another call changed `body` since the copy.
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
        split,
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
        let meet = meeting_elsewhere(b, &picked, &corners)?;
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
        Ok(Ok::<_, Error>(places.map(|places| {
            (corners, pairs, chain_of, meet, places, expect)
        })))
    })??;
    let Some((corners, pairs, chain_of, meet, places, expect)) = planned else {
        return Ok(None);
    };
    let Some(first_corner) = corners.first() else {
        return Ok(None);
    };
    if chain_of.len() != edges.len() {
        return Ok(None);
    }
    let mut by_place: Vec<usize> = (0..edges.len()).collect();
    by_place.sort_unstable_by_key(|&i| places.get(i).copied().unwrap_or(usize::MAX));
    let Some(turn_of) = turns_of(&chain_of, &pairs, &meet, &by_place) else {
        return Ok(None);
    };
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
        split,
    };
    let (out, made) = match build(laid, options, expect) {
        Ok(Some(built)) => built,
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
        mitred: None,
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
        split,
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
            split,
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

#[cfg(test)]
mod tests {
    use solidcore::topology::{FaceId, VertexId};
    use solidcore::Vec3;

    use super::*;

    /// Edges 0 and 1 are chain B, edges 2 and 3 chain A, and their corner is planned: two
    /// turns, in the body's own order whatever the order asked in.
    #[test]
    fn the_chains_of_a_planned_corner_take_different_turns() {
        let chains = [0, 0, 2, 2];
        let planned = [[1, 2]];
        assert_eq!(
            turns_of(&chains, &planned, &[[0, 1], [2, 3]], &[0, 1, 2, 3]),
            Some(vec![0, 0, 1, 1])
        );
        assert_eq!(
            turns_of(&chains, &planned, &[], &[3, 2, 1, 0]),
            Some(vec![1, 1, 0, 0])
        );
    }

    /// A chain that meets one of a planned corner's chains at another vertex has a corner of
    /// its own with it there, built with the two rounded together: it takes that chain's
    /// turn, wherever it lies in the body's order. Taking each chain the first free turn put
    /// it (edge 4, first in the body's order here) in turn 0 and the chain it meets (edges 2
    /// and 3, last) in turn 1, so their corner was the intersection of the two rounded apart.
    #[test]
    fn chains_that_meet_at_a_corner_that_is_not_planned_take_one_turn() {
        let chains = [0, 0, 2, 2, 4];
        let planned = [[1, 2]];
        let meet = [[3, 4]];
        let turns = turns_of(&chains, &planned, &meet, &[4, 0, 1, 2, 3]).unwrap();
        assert_eq!(turns, [1, 1, 0, 0, 0]);
        let turns = turns_of(&chains, &planned, &meet, &[0, 1, 2, 3, 4]).unwrap();
        assert_eq!(turns, [0, 0, 1, 1, 1]);
        // through a third chain too: 5 meets 4, which meets 3
        let chains = [0, 0, 2, 2, 4, 5];
        let meet = [[3, 4], [4, 5]];
        let turns = turns_of(&chains, &planned, &meet, &[5, 0, 1, 2, 3, 4]).unwrap();
        assert_eq!(turns, [1, 1, 0, 0, 0, 0]);
        // a chain that meets none has no corner: the first turn
        let chains = [0, 0, 2, 2, 4];
        let turns = turns_of(&chains, &planned, &[], &[0, 1, 2, 3, 4]).unwrap();
        assert_eq!(turns, [0, 0, 1, 1, 0]);
    }

    /// No turns hold a planned corner between chains that are also built together: of one
    /// chain, or meeting at another vertex, straight or through a third chain.
    #[test]
    fn a_planned_corner_within_one_group_has_no_turns() {
        assert_eq!(turns_of(&[0, 0], &[[0, 1]], &[], &[0, 1]), None);
        assert_eq!(turns_of(&[0, 1], &[[0, 1]], &[[0, 1]], &[0, 1]), None);
        assert_eq!(
            turns_of(&[0, 1, 2], &[[0, 1]], &[[0, 2], [2, 1]], &[0, 1, 2]),
            None
        );
        // an index past the edges is no plan either
        assert_eq!(turns_of(&[0, 1], &[[0, 2]], &[], &[0, 1]), None);
        assert_eq!(turns_of(&[0, 1], &[[0, 1]], &[[0, 2]], &[0, 1]), None);
    }

    /// Three chains with planned corners between each two take three turns.
    #[test]
    fn three_chains_planned_two_by_two_take_three_turns() {
        let turns = turns_of(&[0, 1, 2], &[[0, 1], [1, 2], [0, 2]], &[], &[2, 1, 0]).unwrap();
        assert_eq!(turns, [2, 1, 0]);
    }

    fn corner() -> JointCorner {
        JointCorner {
            vertex: VertexId::from_index(1),
            at: Vec3::new(15.0, 20.0, 31.0),
            edges: [EdgeId::from_index(1), EdgeId::from_index(2)],
            radius: 2.7,
            centre: Vec3::new(12.3, 18.0, 29.9),
            foot: Vec3::new(12.3, 20.5, 28.8),
            face: FaceId::from_index(1),
            own_below: Some(1.25),
            own_fits: Some(1.249),
        }
    }

    /// A turn whose surface is not certified in its certificate's work is refused as that,
    /// with its counts: the budget decides it, and it is not a refusal of the size. So is
    /// what the kernel does not build yet, and a stop.
    #[test]
    fn a_turn_s_refusal_that_is_not_of_the_size_is_passed_on() {
        let not_certified = Error::BlendNotCertified {
            halvings: 499,
            stations: 523,
        };
        assert_eq!(
            refusal(&corner(), Some(not_certified.clone())),
            not_certified
        );
        for e in [
            Error::Unsupported("a round the kernel does not build"),
            Error::Unported("SmFilletCorner::Compute"),
            Error::Cancelled,
            Error::ChangedMeanwhile,
        ] {
            assert_eq!(refusal(&corner(), Some(e.clone())), e);
        }
    }

    /// A turn's failure the kernel states keeps its class, status and statement where a
    /// smaller size is not the way out of it; one the kernel gives no reason for, and one a
    /// size that builds is the way out of, are the corner's: too large, its corner not built.
    #[test]
    fn a_turn_s_stated_failure_keeps_its_class_unless_a_size_is_its_way_out() {
        use solidcore::error::ErrorKind;
        let failed = |class: ErrorKind| Error::BlendFailed {
            class,
            status: 1001,
            phrase: "a turn's round did not build".to_owned(),
        };
        for class in [
            ErrorKind::Unsupported,
            ErrorKind::NotConverged,
            ErrorKind::RailLeavesFace,
        ] {
            assert!(!class.sized(), "{class:?}");
            let e = failed(class);
            assert_eq!(refusal(&corner(), Some(e.clone())), e);
        }
        let want = Error::TooLarge {
            size: 1.249,
            kind: FitKind::Radius,
            at: Some([15.0, 20.0, 31.0]),
            face: None,
            why: Some(RoomReason::CornerNotBuilt),
            builds: false,
            below: None,
        };
        assert!(ErrorKind::BallDoesNotFit.sized());
        for class in [ErrorKind::Failed, ErrorKind::BallDoesNotFit] {
            assert_eq!(refusal(&corner(), Some(failed(class))), want);
        }
    }

    /// A chain's refusal as too large that names a size is the answer; a failure that names
    /// none is the corner's: too large, its corner not built, naming the radius under which
    /// the corner is the vertex's own as the estimate, and no bound, since larger radii are
    /// built by the construction (the transition is not where the rounds stop fitting).
    #[test]
    fn a_corner_that_does_not_build_is_refused_naming_an_estimate_and_no_bound() {
        let named = Error::TooLarge {
            size: 2.59,
            kind: FitKind::Radius,
            at: None,
            face: None,
            why: None,
            builds: true,
            below: Some(2.6),
        };
        assert_eq!(refusal(&corner(), Some(named.clone())), named);
        let want = Error::TooLarge {
            size: 1.249,
            kind: FitKind::Radius,
            at: Some([15.0, 20.0, 31.0]),
            face: None,
            why: Some(RoomReason::CornerNotBuilt),
            builds: false,
            below: None,
        };
        assert_eq!(refusal(&corner(), None), want);
        assert_eq!(refusal(&corner(), Some(Error::NoEffect)), want);
        let unnamed = Error::TooLarge {
            size: 0.0,
            kind: FitKind::Radius,
            at: None,
            face: None,
            why: None,
            builds: false,
            below: None,
        };
        assert_eq!(refusal(&corner(), Some(unnamed)), want);
    }
}

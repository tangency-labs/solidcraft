//! Not upstream (tangency-labs/solidcraft#29160): a constant round on edges of a flat face that
//! run tangentially into the foot of a taller wall standing on it, the contact line still under
//! the wall past the edge that touches it, which the blend executives refuse as running into the
//! material. The kernel decides where the construction applies and lays out its tools
//! ([`solidcore::blend::wall_carried_down`], whose note gives the construction); this builds it
//! from the kernel's own blends and booleans:
//! - at each touch point, the round of a local model of the three surfaces that meet there,
//!   which the executives build with its tangent end, kept inside a small wedge;
//! - everywhere else, what the round takes off the body less everything above the face it rolls
//!   on (the wedges left out), less the walls' foot carried down, taken off the body;
//! - the pieces joined, the result checked, and the body takes it.

use solidcore::blend::wall_carried_down::{
    edge_between, lie_on, marks_of, plan, same_volume, stands_upright, Prism, Stroke, TangentEnd,
    WallCarriedDown,
};
use solidcore::geom::attribute::{Attribute, AttributeHandle, Behavior};
use solidcore::math::Vec3;
use solidcore::topology::{Brep, EdgeId};
use solidcore::EntityRef;

use super::{
    blend_impl_in, picked_on, untagged, Asked, Blend, BlendOptions, Blended, Corners, EdgeTurn,
    InTurn, Picked, TurnMade, PICKED_ID, TURN_MADE_ID,
};
use crate::body::Body;
use crate::boolean::{boolean_with, BooleanOp};
use crate::session::with_body;
use crate::sweep::{extrude, Curve, DraftCorner};
use crate::{Error, Result, RoomReason};

/// The call's name in the session's records.
const CALL: &str = "blend_wall_carried_down";

/// `[x, y, z]` of a kernel point or vector.
fn xyz(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// A tool of the plan as a body.
fn prism(tool: &Prism) -> Result<Body> {
    let profile: Vec<Curve> = tool
        .profile
        .iter()
        .map(|stroke| match *stroke {
            Stroke::Line { start, end } => Curve::Line {
                start: xyz(start),
                end: xyz(end),
            },
            Stroke::Arc {
                centre,
                axis,
                reference,
                radius,
                angle,
            } => Curve::Arc {
                center: xyz(centre),
                axis: xyz(axis),
                reference: xyz(reference),
                radius,
                start: 0.0,
                end: angle,
            },
        })
        .collect();
    extrude(
        &profile,
        xyz(tool.direction),
        tool.distance,
        0.0,
        DraftCorner::default(),
        true,
    )
}

/// The native edges at `edges` of `edge_order`, if every one is an edge of `b`.
fn picked(b: &Brep, edge_order: &[EdgeId], edges: &[usize]) -> Option<Vec<EdgeId>> {
    let mut picked = Vec::with_capacity(edges.len());
    for &i in edges {
        match edge_order.get(i) {
            Some(&e) if b.edge_list().contains(&e) => picked.push(e),
            _ => return None,
        }
    }
    Some(picked)
}

/// `body`'s faces at `made` (native places) marked [`TurnMade`].
fn mark_made(body: &Body, made: &[usize]) -> Result<()> {
    with_body(CALL, body, |_, b| {
        let faces = b.face_list().to_vec();
        for &i in made {
            if let Some(&f) = faces.get(i) {
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(TURN_MADE_ID, Behavior::Copy, TurnMade),
                )?;
            }
        }
        Ok(Ok::<_, Error>(()))
    })?
}

/// The place, in `body`'s native edge list, of its edge between the points `ends`.
fn place_between(body: &Body, ends: [Vec3; 2], tol: f64) -> Result<Option<usize>> {
    with_body(CALL, body, |_, b| {
        let found = edge_between(b, ends, tol)?;
        Ok(Ok::<_, Error>(
            found.and_then(|e| b.edge_list().iter().position(|n| *n == e)),
        ))
    })?
}

/// The boolean `op` of `a` and `b` under `options`' contract; `None` where it leaves nothing.
fn bool_op(a: Body, b: Body, op: BooleanOp, options: BlendOptions) -> Result<Option<Body>> {
    boolean_with(a, b, op, options.contract)
}

/// `body` less each of `tools`; `None` where nothing is left.
fn less(body: Body, tools: &[Body], options: BlendOptions) -> Result<Option<Body>> {
    let mut left = body;
    for tool in tools {
        match bool_op(left, tool.copy()?, BooleanOp::Subtract, options)? {
            Some(rest) => left = rest,
            None => return Ok(None),
        }
    }
    Ok(Some(left))
}

/// The local model of a tangent end rounded and kept inside its wedge, with the wedge; `None`
/// where the model does not build, does not agree with `body` inside the wedge, or its round is
/// refused.
fn end_piece(
    body: &Body,
    plan: &WallCarriedDown,
    end: &TangentEnd,
    size: f64,
    options: BlendOptions,
) -> Result<Option<(Body, Body)>> {
    let Some(model) = bool_op(
        prism(&end.lower)?,
        prism(&end.upper)?,
        BooleanOp::Union,
        options,
    )?
    else {
        return Ok(None);
    };
    // the body is the model inside the wedge, above the face as below it
    let around = prism(&end.around)?;
    let (Some(of_body), Some(of_model)) = (
        bool_op(body.copy()?, around.copy()?, BooleanOp::Intersect, options)?,
        bool_op(model.copy()?, around, BooleanOp::Intersect, options)?,
    ) else {
        return Ok(None);
    };
    if !same_volume(of_body.volume(1e-9)?, of_model.volume(1e-9)?) {
        return Ok(None);
    }
    let Some(place) = place_between(&model, end.edge, plan.tol)? else {
        return Ok(None);
    };
    let made = blend_impl_in(
        &model,
        None,
        Blend::Round,
        &[place],
        &[size],
        &[],
        &[],
        Corners::Filled,
        options,
        InTurn::Yes,
    )?;
    mark_made(&model, &made.made)?;
    let wedge = prism(&end.wedge)?;
    let Some(piece) = bool_op(model, wedge.copy()?, BooleanOp::Intersect, options)? else {
        return Ok(None);
    };
    Ok(Some((piece, wedge)))
}

/// Whether every test of `after` (the tests a check failed, by number, each as often as it
/// failed) is one `before` holds at least as often.
fn no_new_failure(before: &[u32], after: &[u32]) -> bool {
    after.iter().all(|test| {
        let times = |tests: &[u32]| tests.iter().filter(|t| *t == test).count();
        times(after) <= times(before)
    })
}

/// (#29160) The round of `asked` where the kernel refused it (`refused`) as running into the
/// material and the event of the module doc holds: built as that doc says, on copies, and `body`
/// takes the result. The faces the rounds made, by index in the result's face list, are
/// [`Blended::made`].
///
/// `None`, `body` untouched, where the refusal is another, the event does not hold, a step does
/// not build, or the result fails a test of the model check that the body passes: the kernel's
/// refusal then stands.
///
/// # Errors
/// A cancellation, and a session running out of fuel; [`Error::ChangedMeanwhile`] where another
/// call changed `body` meanwhile.
#[allow(clippy::too_many_lines)] // the steps of one construction, in order
pub(super) fn round_ending_under_a_wall(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
    refused: &Error,
) -> Result<Option<Blended>> {
    let Asked {
        order,
        edges,
        each,
        edge_turns,
    } = asked;
    let Error::TooLarge {
        why: Some(RoomReason::RunsIntoMaterial),
        ..
    } = refused
    else {
        return Ok(None);
    };
    let Some((&size, rest)) = each.split_first() else {
        return Ok(None);
    };
    if rest.iter().any(|&s| s != size) {
        return Ok(None);
    }
    let stop = |e: &Error| {
        matches!(
            e,
            Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile
        )
    };
    // the plan, the kernel's, on a copy of the body taken once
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
        let Some(plan) = plan(k, b, &picked, size)? else {
            return Ok(Ok(None));
        };
        // where the edges to round are in the native edge list, which a copy keeps: the picked
        // ones, then the ones the chain is carried on along, each with its picked edge
        let native = b.edge_list().to_vec();
        let mut places = Vec::with_capacity(picked.len() + plan.carried_on.len());
        for (i, e) in picked.iter().enumerate() {
            places.push((native.iter().position(|n| n == e), i));
        }
        for (e, from) in &plan.carried_on {
            places.push((native.iter().position(|n| n == e), *from));
        }
        let places: Option<Vec<(usize, usize)>> = places
            .into_iter()
            .map(|(place, from)| place.map(|p| (p, from)))
            .collect();
        Ok(Ok::<_, Error>(places.map(|places| (plan, places))))
    })??;
    let Some((plan, places)) = planned else {
        return Ok(None);
    };
    // each step, its failure (but a stop) leaving the refusal the answer
    let attempt = || -> Result<Option<(Body, Vec<usize>)>> {
        // the pieces at the touch points, and their wedges
        let (mut pieces, mut wedges) = (Vec::new(), Vec::new());
        for end in &plan.ends {
            let Some((piece, wedge)) = end_piece(&snapshot, &plan, end, size, options)? else {
                return Ok(None);
            };
            pieces.push(piece);
            wedges.push(wedge);
        }
        // the body less the wedges, then less everything above the face, the edges to round
        // found again by their tags. The wedges go first: each then parts the edge it ends from
        // the edge the second cut lays bare behind the touch point, which would otherwise join
        // it and take its tag
        let tagged = snapshot.copy()?;
        with_body(CALL, &tagged, |_, b| {
            let native = b.edge_list().to_vec();
            for (i, (place, _)) in places.iter().enumerate() {
                let Some(&e) = native.get(*place) else {
                    return Ok(Err(Error::Exception));
                };
                b.add_attribute(
                    EntityRef::Edge(e),
                    Attribute::application(PICKED_ID, Behavior::Copy, Picked(i)),
                )?;
            }
            Ok(Ok(()))
        })??;
        let Some(base) = less(tagged, &wedges, options)? else {
            return Ok(None);
        };
        let above = prism(&plan.above)?;
        let Some(lowered) = bool_op(base.copy()?, above, BooleanOp::Subtract, options)? else {
            return Ok(None);
        };
        let found = with_body(CALL, &lowered, |k, b| {
            let native = b.edge_list().to_vec();
            let (mut at, mut turns): (Vec<usize>, Vec<EdgeTurn>) = (Vec::new(), Vec::new());
            let mut on: Vec<(usize, [Vec3; 3])> = Vec::new();
            for (i, (_, from)) in places.iter().enumerate() {
                let mut left = false;
                for (place, &e) in native.iter().enumerate() {
                    if picked_on(b, e).is_some_and(|(_, p)| p == i) {
                        at.push(place);
                        if let Some(&et) = edge_turns.get(*from) {
                            turns.push(et);
                        }
                        let Some(marks) = marks_of(k, b, e)? else {
                            return Ok(Ok::<_, Error>(None));
                        };
                        on.push((i, marks));
                        left = true;
                    }
                }
                if !left {
                    return Ok(Ok(None));
                }
            }
            untagged(b)?;
            Ok(Ok(Some((at, turns, on))))
        })??;
        let Some((at, turns, on)) = found else {
            return Ok(None);
        };
        // each of them a part of the edge it stands for
        let parts = with_body(CALL, &snapshot, |k, b| {
            let native = b.edge_list().to_vec();
            for (i, marks) in &on {
                let Some(&e) = places.get(*i).and_then(|(place, _)| native.get(*place)) else {
                    return Ok(Ok::<_, Error>(false));
                };
                if !lie_on(k, b, e, marks, plan.tol)? {
                    return Ok(Ok(false));
                }
            }
            Ok(Ok(true))
        })??;
        if !parts {
            return Ok(None);
        }
        // what the round takes off it
        let rounded = lowered.copy()?;
        let sizes = vec![size; at.len()];
        let made = blend_impl_in(
            &rounded,
            None,
            Blend::Round,
            &at,
            &sizes,
            &turns,
            &[],
            Corners::Filled,
            options,
            InTurn::Yes,
        )?;
        mark_made(&rounded, &made.made)?;
        let Some(taken) = bool_op(lowered, rounded, BooleanOp::Subtract, options)? else {
            return Ok(None);
        };
        // none of it deeper than the walls are carried down
        let deep = prism(&plan.deep)?;
        if bool_op(taken.copy()?, deep, BooleanOp::Intersect, options)?.is_some() {
            return Ok(None);
        }
        // the walls' foot: the body's section just above the face, upright that far up, carried
        // down
        let Some(foot) = bool_op(
            snapshot.copy()?,
            prism(&plan.foot)?,
            BooleanOp::Intersect,
            options,
        )?
        else {
            return Ok(None);
        };
        let upright = with_body(CALL, &foot, |_, b| {
            Ok(Ok::<_, Error>(stands_upright(
                b,
                plan.up,
                plan.level,
                plan.foot_height,
                plan.tol,
            )?))
        })??;
        if !upright {
            return Ok(None);
        }
        foot.transform(&plan.down)?;
        let Some(taken) = bool_op(taken, foot, BooleanOp::Subtract, options)? else {
            return Ok(None);
        };
        // off the body, the wedges left out and their pieces put in
        let Some(mut out) = bool_op(base, taken, BooleanOp::Subtract, options)? else {
            return Ok(None);
        };
        for piece in pieces {
            match bool_op(out, piece, BooleanOp::Union, options)? {
                Some(joined) => out = joined,
                None => return Ok(None),
            }
        }
        // the faces the rounds made, by index, and the marks and the tags off
        let made = with_body(CALL, &out, |_, b| {
            untagged(b)?;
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
        Ok(Some((out, made)))
    };
    let (out, made) = match attempt() {
        Ok(Some(built)) => built,
        Err(e) if stop(&e) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    // a solid that fails no test of the model check the body passes, with rounds in it, less
    // than the body
    let valid = match out.check(crate::CheckLevel::All) {
        Ok(report) if report.is_valid() => true,
        Ok(report) => snapshot
            .check(crate::CheckLevel::All)
            .is_ok_and(|came| no_new_failure(&came.failed_tests(), &report.failed_tests())),
        Err(_) => false,
    };
    let (before, after) = match (snapshot.volume(1e-9), out.volume(1e-9)) {
        (Ok(before), Ok(after)) => (before, after),
        (Err(e), _) | (_, Err(e)) if stop(&e) => return Err(e),
        _ => return Ok(None),
    };
    if !valid || made.is_empty() || after.partial_cmp(&before) != Some(std::cmp::Ordering::Less) {
        return Ok(None);
    }
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Blended {
        dropped: vec![false; edges.len()],
        holes: Vec::new(),
        made,
    }))
}

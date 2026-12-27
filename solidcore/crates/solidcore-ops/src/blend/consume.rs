//! Not upstream: a convex round whose bands swallow small faces whole, built as the round of the
//! part with those faces taken out.
//!
//! Where a round is asked on two or more edges of one face (a narrow strip between two picked
//! edges, a small corner cut whose top and both uprights are picked) and is wider than that face,
//! the face lies wholly in what the round takes off: the ball rolls off it onto the faces beyond.
//! The executives refuse that (the bands overlap, a corner is not built). Built as a rolling ball
//! would leave it, the result is the round of the part as if the face were not there. A chamfer's
//! is not: it cuts back from each picked edge, so the chamfer of the healed part is another shape
//! (both edges of a 3 mm corner cut chamfered 3 mm would give the cut itself, the part unchanged,
//! #36478), and its refusal stands. For a round:
//!
//! 1. the faces with two or more picked edges are taken out and their neighbours extended to
//!    meet ([`crate::trim::remove_extending_neighbours`], Delete Face's heal);
//! 2. on that part, the picked edges that were not on those faces (found again through their
//!    middles) and the new edges where two faces across picked edges of them now meet are
//!    blended, as asked;
//! 3. the result is the answer only where it lies wholly within the part as it was: what the
//!    heal added is all taken off again, so the swallowed faces are gone in the blend, not
//!    put back by the heal. Anything else leaves the refusal standing.
//!
//! Every face is the kernel's own (the heal's extensions, the blend's surfaces); nothing here
//! computes geometry.

use std::collections::BTreeSet;

use solidcore::blend::consume::{
    ball_fits, ball_on, larger_ball, plan, swallows_one_set, take_slits_out, Consume,
};
use solidcore::blend::past_opening::edges_through;
use solidcore::blend::run_out::RunOut;
use solidcore::topology::edge;
use solidcore::topology::face::p2::interior_line_samples;

use super::{blend_impl_in, Blend, BlendOptions, Blended, Corners, InTurn, Prism, SplitEnds};
use crate::history::FaceOrigin;
use crate::session::with_body;
use crate::{Body, BooleanOp, Error, Result};

/// The convex round `kind` of `each` (one size) on the edges at `edges` of `body` (through
/// `order`), refused where its bands swallow a face with two or more of the edges, built as the
/// module says. `body` takes the result; the faces the blend made, by index in its face list.
/// `None`, `body` untouched, where a pick would go unanswered (a strip's end edge picked besides
/// its sides, where the blend leaves some of what its own round takes off), `kind` is not a round of circular section, no face has two picked edges, the heal or the blend gives
/// nothing, the blend runs on past an opening on to edges nobody picked, or the blend does not lie within the part.
///
/// # Errors
/// The blend's cancellation, the session running out of fuel, and [`Error::ChangedMeanwhile`]
/// where `body` changed while this was built.
pub(super) fn blend_consuming_faces(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    options: BlendOptions,
    split: SplitEnds,
) -> Result<Option<Vec<usize>>> {
    let Some(&size) = each.first() else {
        return Ok(None);
    };
    // (a face is swallowed between two picked edges: one alone has no plan, and the body is not
    // copied to say so)
    if each.iter().any(|&r| r != size) || kind != Blend::Round || edges.len() < 2 {
        return Ok(None);
    }
    // the heal takes one set of faces out: asked of the body itself, before it is copied
    let one_set = crate::session::read_locked(body, |b| {
        let list = order.map_or_else(|| b.edge_list(), |o| o.edges.as_slice());
        let picked: Option<Vec<_>> = edges.iter().map(|&i| list.get(i).copied()).collect();
        picked.map_or(Ok(true), |picked| swallows_one_set(b, &picked, size))
    });
    if matches!(one_set, Ok(false)) {
        return Ok(None);
    }
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let (_, record_order) = snapshot.to_record()?;
    let planned = with_body("blend_consuming_faces", &snapshot, |k, b| {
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
        Ok(Ok::<_, Error>(plan(k, b, &picked, size)?))
    })??;
    let Some(Consume {
        swallowed,
        rimmed,
        beyond,
        answer,
        kept,
        sharp,
        tolerance,
        outside: within,
    }) = planned
    else {
        return Ok(None);
    };
    let index = |f: &solidcore::FaceId| record_order.faces.iter().position(|g| g == f);
    let swallowed: Option<Vec<usize>> = swallowed.iter().map(index).collect();
    let beyond: Option<BTreeSet<usize>> = beyond.iter().map(index).collect();
    let answer: Option<Vec<(usize, _)>> = answer
        .into_iter()
        .map(|(f, own)| index(&f).map(|i| (i, own)))
        .collect();
    let (Some(swallowed), Some(beyond), Some(answer)) = (swallowed, beyond, answer) else {
        return Ok(None);
    };
    if rimmed && a_ball_rests_on_one(&snapshot, &record_order, &swallowed, size)? {
        return Ok(None);
    }
    let (healed, history) =
        match crate::trim::remove_extending_neighbours(&snapshot, &record_order, &swallowed) {
            Ok(Some(healed)) => healed,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Ok(None) | Err(_) => return Ok(None),
        };
    let (_, healed_order) = healed.to_record()?;
    // the edges to blend on the healed part: the picked edges kept, through their middles, and
    // the new edges between two faces that lay across picked edges of the swallowed faces
    let at = with_body("blend_consuming_faces", &healed, |k, b| {
        let mut at = BTreeSet::new();
        let mut answered = BTreeSet::new();
        let native = b.edge_list().to_vec();
        let record_index = |e: solidcore::EdgeId| healed_order.edges.iter().position(|&n| n == e);
        for &m in &kept {
            let through = edges_through(k, b, m, tolerance)?;
            if through.is_empty() {
                return Ok(Ok::<_, Error>(None));
            }
            for e in through {
                match record_index(e) {
                    Some(i) => {
                        at.insert(i);
                    }
                    None => return Ok(Ok(None)),
                }
            }
        }
        // the faces across picked edges of the swallowed faces a face of the healed part comes from
        let from_beyond = |f: solidcore::FaceId| -> Vec<usize> {
            healed_order
                .faces
                .iter()
                .position(|&g| g == f)
                .and_then(|i| history.faces.get(i))
                .map(|h| {
                    h.origins
                        .iter()
                        .filter_map(|o| match o {
                            FaceOrigin::Face(x) if beyond.contains(x) => Some(*x),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        for e in native {
            let Some(i) = record_index(e) else {
                continue;
            };
            if !history.edges.get(i).is_some_and(Vec::is_empty) {
                continue;
            }
            let faces = edge::faces(b, e, None)?;
            let from: Vec<Vec<usize>> = faces.iter().map(|&f| from_beyond(f)).collect();
            if from.len() == 2 && from.iter().all(|x| !x.is_empty()) {
                answered.extend(from.into_iter().flatten());
                at.insert(i);
            }
        }
        // a picked edge that went with its face and that no edge blended here answers: the pick
        // would be left out without a word, unless the blend leaves nothing its own round would
        // take off, looked at below
        let unanswered: Option<Vec<_>> = answer
            .into_iter()
            .filter(|(f, _)| !answered.contains(f))
            .map(|(_, own)| own)
            .collect();
        Ok(Ok(unanswered.map(|unanswered| {
            (at.into_iter().collect::<Vec<usize>>(), unanswered)
        })))
    })??;
    let Some((at, unanswered)) = at else {
        return Ok(None);
    };
    if at.is_empty() {
        return Ok(None);
    }
    // a line that split a neighbour of a swallowed face now ends within it, where a round
    // trimmed there goes wrong (tangency-labs/solidcraft#39728)
    let edges_at: Vec<_> = at
        .iter()
        .filter_map(|&i| healed_order.edges.get(i).copied())
        .collect();
    with_body("blend_consuming_faces", &healed, |k, b| {
        Ok(Ok::<_, Error>(take_slits_out(k, b)?))
    })??;
    let (_, healed_order) = healed.to_record()?;
    let at: Option<Vec<usize>> = edges_at
        .iter()
        .map(|e| healed_order.edges.iter().position(|x| x == e))
        .collect();
    let Some(at) = at else {
        return Ok(None);
    };
    let sizes = vec![size; at.len()];
    let made = match blend_impl_in(
        &healed,
        Some(&healed_order),
        kind,
        &at,
        &sizes,
        &[],
        &[],
        Corners::Filled,
        options,
        InTurn::Yes,
        split,
    ) {
        Ok(Blended { made, .. }) => made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => return Ok(None),
    };
    // past an opening the edges in line with a picked one were not picked: they are still there
    let still_sharp = with_body("blend_consuming_faces", &healed, |k, b| {
        for &m in &sharp {
            if edges_through(k, b, m, tolerance)?.is_empty() {
                return Ok(Ok::<_, Error>(false));
            }
        }
        Ok(Ok(true))
    })??;
    if !still_sharp {
        return Ok(None);
    }
    // the blend within the part as it was: what the heal added all taken off again
    let outside =
        match crate::boolean::boolean(healed.copy()?, snapshot.copy()?, BooleanOp::Subtract) {
            Ok(None) => 0.0,
            Ok(Some(rest)) => rest.volume(1e-9)?,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Err(_) => return Ok(None),
        };
    if outside.abs() > within || outside.is_nan() {
        return Ok(None);
    }
    for own in &unanswered {
        let left = match left_of(&snapshot, &healed, own) {
            Ok(left) => left,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Err(_) => return Ok(None),
        };
        if left.abs() > within || left.is_nan() {
            return Ok(None);
        }
    }
    if !body.take_from_unchanged(&healed, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

/// Which of a face's interior samples (20 lines across it one way, then 20 the other, each at its
/// middle) [`a_ball_rests_on_one`] tries, in eighths of their list: the middle line each way, and
/// the lines halfway to the sides. The face's one internal point lies on the first line inside it,
/// a 21st of its width from its side, where a ball meets the face beyond.
const TRIED_EIGHTHS: [usize; 6] = [2, 6, 1, 3, 5, 7];

/// Whether a ball a little larger than the round's (radius `size`) lies in `body` and touches one
/// of `faces` inside it: that face is not swallowed. Taking it out adds material over it, and the
/// round leaves all a ball of its radius reaches within the part, so some of what was added over
/// that point stays, outside the part as it was. `false` says nothing. On a copy: the answers
/// leave trims on the body they are asked of.
///
/// # Errors
/// A cancellation and the session running out of fuel; any other failure is no answer.
pub(super) fn a_ball_rests_on_one(
    body: &Body,
    order: &crate::Order,
    faces: &[usize],
    size: f64,
) -> Result<bool> {
    let (copy, order) = body.copy_with_order(order)?;
    let all: Vec<usize> = (0..order.faces.len()).collect();
    let radius = larger_ball(size);
    for &f in faces {
        let rests = || -> Result<bool> {
            let Some(&id) = order.faces.get(f) else {
                return Ok(false);
            };
            let samples = with_body("a_ball_rests_on_one", &copy, |k, b| {
                Ok(Ok::<_, Error>(interior_line_samples(k, b, id, 0.5)?))
            })??;
            let mut at: Vec<usize> = Vec::new();
            for eighths in TRIED_EIGHTHS {
                let i = samples.len() * eighths / 8;
                if !at.contains(&i) {
                    at.push(i);
                }
            }
            let points: Vec<(usize, [f64; 3])> = at
                .iter()
                .filter_map(|&i| samples.get(i))
                .map(|p| (f, [p.x, p.y, p.z]))
                .collect();
            let normals = copy.face_normals_at_points(&order, &points)?;
            let centres: Vec<[f64; 3]> = points
                .iter()
                .zip(normals)
                .filter_map(|(&(_, p), out)| Some(ball_on(p, out?.value, radius)))
                .collect();
            let near = copy.closest_to_points(&order, &all, &centres)?;
            Ok(near.iter().flatten().any(|n| ball_fits(n.distance, radius)))
        };
        match rests() {
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Ok(true) => return Ok(true),
            Ok(false) | Err(_) => {}
        }
    }
    Ok(false)
}

/// The volume of what the round `own` of an edge of `before` takes off it, over the edge's length,
/// that is still in `after`.
///
/// # Errors
/// The kernel's errors from the booleans and the volume.
fn left_of(before: &Body, after: &Body, own: &RunOut) -> Result<f64> {
    let bar = Prism::of(own).body(own)?;
    let Some(taken) = crate::boolean::boolean(before.copy()?, bar, BooleanOp::Intersect)? else {
        return Ok(0.0);
    };
    match crate::boolean::boolean(taken, after.copy()?, BooleanOp::Intersect)? {
        Some(left) => left.volume(1e-9),
        None => Ok(0.0),
    }
}

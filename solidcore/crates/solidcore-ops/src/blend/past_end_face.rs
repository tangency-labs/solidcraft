//! Not upstream (tangency-labs/solidcraft#43998): a chamfer that goes on past the flat face its
//! edge ends on, to the faces behind it. The blend executives end it on that face's plane, and
//! where the face stops at an inside corner within the chamfer, a wedge of the part stays behind
//! the plane with no message.
//!
//! The kernel lays out what each chamfer takes and decides whether that is the chamfer's alone
//! ([`solidcore::blend::run_out::plan_chamfers_to_end_faces`], whose note says when it is); here it
//! is made with one boolean, before the executives run, and only for a chamfer that can go past
//! such a face. The executives then build as always. Where nothing of what the chamfer takes is
//! left in their result, that result stands as it is. Where some is, the chamfers are cut from the
//! part as it was, or, where one of them is not laid out, what is left is cut from the executives'
//! result. Where that cannot be built either, their result stands.

use solidcore::blend::run_out::{
    ends_on_a_leaning_face, leaves_behind, plan_chamfers_to_end_faces, ChamferToEndFaces,
};
use solidcore::geom::attribute::{Attribute, Behavior};
use solidcore::surface::procedural_blend::chamfer::ChamferSize;
use solidcore::EntityRef;

use super::sized_cut::{copied, or_none};
use super::{
    blend_expect, blend_pieces, done, each_once, first_faces, run_out_mark, without_run_out_marks,
    Along, Blended, Prism, RunOutMade, RUN_OUT_MADE_ID,
};
use crate::body::{Body, Contract, Expect, FinishJudge};
use crate::boolean::boolean;
use crate::session::{failed_so_far, failure_back, note, note_back, read_body, with_body};
use crate::{BooleanOp, Error, Result};

const CALL: &str = "chamfer_past_end_face";

/// How close the volumes compared are measured, relative to themselves.
const MEASURED: f64 = 1e-12;

/// The chamfers asked for: `body`'s edges `edges` (through `order`, or the body's own edge order),
/// `sizes` each, the first size along the face `along` names (either where it is `None`: equal
/// distances).
#[derive(Clone, Copy)]
pub(super) struct Asked<'a> {
    pub(super) body: &'a Body,
    pub(super) order: Option<&'a crate::Order>,
    pub(super) edges: &'a [usize],
    pub(super) along: Option<Along<'a>>,
    pub(super) sizes: &'a [ChamferSize],
    pub(super) contract: Contract,
    pub(super) judge: Option<FinishJudge>,
    /// Whether chamfers that meet at a corner are mitred there: what their cuts leave of it.
    pub(super) mitred: bool,
}

/// What one edge's chamfer takes off the part.
struct Cut {
    piece: Body,
    /// Whether it goes past a face its edge ends on.
    past_an_end: bool,
    /// Whether it is all its chamfer takes.
    whole: bool,
}

/// The part as asked, how often it had been opened to change when it was copied, and the cuts laid
/// out on the copy, by edge asked.
struct Planned {
    snapshot: Body,
    seen: u64,
    cuts: Vec<Option<Cut>>,
    expect: Expect,
}

/// The chamfers `asked` as the executives `build` them on the body they are given, less what they
/// leave behind a face at an edge's end.
///
/// # Errors
/// Those of `build`; a cancel, a spent budget or a change of the body meanwhile as it comes.
pub(super) fn completed(
    asked: Asked<'_>,
    build: impl FnOnce(&Body, Option<&crate::Order>) -> Result<Blended>,
) -> Result<Blended> {
    let (noted, failed) = (note(), failed_so_far());
    let laid_out = or_none(planned(asked))?;
    note_back(noted);
    failure_back(failed);
    let Some(planned) = laid_out else {
        return build(asked.body, asked.order);
    };
    // on a copy, so that one result is installed, once, on the body the cuts were planned on
    let (copy, order, now) = copied(asked.body, asked.order)?;
    if now != planned.seen {
        return Err(Error::ChangedMeanwhile);
    }
    let made = build(&copy, order.as_ref())?;
    let (noted, failed) = (note(), failed_so_far());
    let finished = or_none(crate::attempts::run_opt(
        "ops.blend.chamfer_past_end_face",
        || cut_what_is_left(&planned, &copy, &made.made, asked),
    ))?;
    let (out, made) = if let Some((out, faces)) = finished {
        let made = Blended {
            made: faces,
            ..made
        };
        (out, made)
    } else {
        note_back(noted);
        failure_back(failed);
        (copy, made)
    };
    if asked.body.take_from_unchanged(&out, planned.seen) {
        Ok(made)
    } else {
        Err(Error::ChangedMeanwhile)
    }
}

/// The cuts of the chamfers `asked`, laid out on a copy of the body; `None` where none of them goes
/// past a face its edge ends on.
fn planned(asked: Asked<'_>) -> Result<Option<Planned>> {
    // a cheap look first, so a chamfer whose edges end square costs no copy
    let candidate = read_body(CALL, asked.body, |k, b| {
        let list = asked
            .order
            .map_or_else(|| b.edge_list(), |o| o.edges.as_slice());
        for &edge in asked.edges {
            if let Some(&e) = list.get(edge) {
                if b.edge_list().contains(&e) && ends_on_a_leaning_face(k, b, e)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    })?;
    if !candidate {
        return Ok(None);
    }
    let (snapshot, order, seen) = copied(asked.body, asked.order)?;
    let laid_out = with_body(CALL, &snapshot, |k, b| {
        let list = order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        // (edges the executives refuse as input are theirs to refuse)
        let Ok(edges) = each_once(&list, asked.edges) else {
            return Ok(Ok(None));
        };
        let firsts = match asked.along {
            Some(along) => match first_faces(k, b, order.as_ref(), &edges, along)? {
                Some(faces) => Some(faces),
                None => return Ok(Ok(None)),
            },
            None => None,
        };
        let Some(plans) = plan_chamfers_to_end_faces(k, b, &edges, firsts.as_deref(), asked.sizes)?
        else {
            return Ok(Ok(None));
        };
        let expect = blend_expect(k, b, asked.contract)?.judged_by(asked.judge);
        Ok(Ok::<_, Error>(Some((plans, expect))))
    })??;
    let Some((plans, expect)) = laid_out else {
        return Ok(None);
    };
    let mut cuts = Vec::new();
    for plan in plans {
        cuts.push(match plan {
            Some(plan) => cut_of(&snapshot, &plan)?,
            None => None,
        });
    }
    if !cuts.iter().flatten().any(|cut| cut.past_an_end) {
        return Ok(None);
    }
    Ok(Some(Planned {
        snapshot,
        seen,
        cuts,
        expect,
    }))
}

/// What the chamfer of `plan` takes off `part`; `None` where the one piece of it at the edge is not
/// the chamfer's alone.
///
/// # Errors
/// The kernel's errors from the prism, the boolean and the piece.
fn cut_of(part: &Body, plan: &ChamferToEndFaces) -> Result<Option<Cut>> {
    let prism = Prism::of(&plan.run).body(&plan.run)?;
    let Some(within) = boolean(part.copy()?, prism, BooleanOp::Intersect)? else {
        return Ok(None);
    };
    let mut pieces = blend_pieces(&within, &plan.run)?;
    let (Some(piece), true) = (pieces.pop(), pieces.is_empty()) else {
        return Ok(None);
    };
    let read = with_body(CALL, &piece, |k, b| Ok(Ok::<_, Error>(plan.reads(k, b)?)))??;
    let Some(read) = read else {
        return Ok(None);
    };
    let bare = with_body(CALL, part, |k, b| {
        Ok(Ok::<_, Error>(plan.is_bare(k, b, &read)?))
    })??;
    Ok(bare.then_some(Cut {
        piece,
        past_an_end: read.past_an_end,
        whole: plan.whole,
    }))
}

/// The part without what the executives' result `made`, whose faces `faces` are the chamfers', still
/// holds of what a chamfer takes past a face at its edge's end, and the chamfers' faces on it. `None`
/// where it holds nothing of that, or where the part would come apart.
///
/// # Errors
/// The kernel's errors from the booleans, the volumes and the marks, and the contract's refusals.
fn cut_what_is_left(
    planned: &Planned,
    made: &Body,
    faces: &[usize],
    asked: Asked<'_>,
) -> Result<Option<(Body, Vec<usize>)>> {
    let mut behind = false;
    for cut in planned.cuts.iter().flatten().filter(|c| c.past_an_end) {
        let left = boolean(made.copy()?, cut.piece.copy()?, BooleanOp::Intersect)?;
        if let Some(left) = left {
            if leaves_behind(cut.piece.volume(MEASURED)?, left.volume(MEASURED)?) {
                behind = true;
                break;
            }
        }
    }
    if !behind {
        return Ok(None);
    }
    let all = asked.mitred
        && planned
            .cuts
            .iter()
            .all(|cut| cut.as_ref().is_some_and(|cut| cut.whole));
    let mut out = if all {
        planned.snapshot.copy()?
    } else {
        marked(made, faces)?
    };
    let cuts = planned.cuts.iter().flatten();
    for cut in cuts.filter(|cut| all || cut.past_an_end) {
        let Some(next) = boolean(out, cut.piece.copy()?, BooleanOp::Subtract)? else {
            return Ok(None);
        };
        out = next;
    }
    if out.solid_count()? != planned.snapshot.solid_count()? {
        return Ok(None);
    }
    let faces = with_body(CALL, &out, |k, b| {
        if let Err(e) = done(k, b, planned.expect, asked.contract)? {
            return Ok(Err(e));
        }
        let listed = b.face_list().iter().enumerate();
        let faces: Vec<usize> = listed
            .filter(|&(_, &f)| run_out_mark(b, f).is_some())
            .map(|(i, _)| i)
            .collect();
        without_run_out_marks(b)?;
        Ok(Ok(faces))
    })??;
    Ok(Some((out, faces)))
}

/// A copy of `made` with its faces `faces` marked as the blend's ([`RunOutMade`]).
///
/// # Errors
/// The kernel's errors from the copy and the marks.
fn marked(made: &Body, faces: &[usize]) -> Result<Body> {
    let copy = made.copy()?;
    with_body(CALL, &copy, |_, b| {
        let list = b.face_list().to_vec();
        for f in faces.iter().filter_map(|&i| list.get(i)) {
            b.add_attribute(
                EntityRef::Face(*f),
                Attribute::application(RUN_OUT_MADE_ID, Behavior::Copy, RunOutMade),
            )?;
        }
        Ok(Ok::<_, Error>(()))
    })??;
    Ok(copy)
}

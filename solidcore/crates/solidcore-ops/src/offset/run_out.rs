//! Not upstream (solidcraft#37939): a draft that uses a round up part way along its walls, from
//! the kernel's plan ([`solidcore::offset::draft::run_out`]): the round taken off, the other
//! faces drafted, and the corner the round's cone leaves up to its apex put on or cut off.

use solidcore::blend::fillet_removal::delete_fillet_faces;
use solidcore::geom::attribute::Attribute;
use solidcore::offset::draft::run_out::{plan, RunOut};
use solidcore::offset::draft::Draft;
use solidcore::query::face::p1::point_on_face;
use solidcore::{EntityRef, FaceId, Vec3};

use super::{draft_with, faces_of};
use crate::body::{attribute_copies, Body, Contract};
use crate::boolean::{boolean, boolean_with};
use crate::order::Order;
use crate::session::{failed_so_far, failure_back, note, note_back, read_body, with_body};
use crate::sweep::{revolve, Curve};
use crate::{BooleanOp, Error, Result};

/// The faces `faces` of `body` (through `order`) drafted by `draft`, where rounds among them run
/// out between their walls ([`plan`]). Whether `body` was given the result: `false`, `body`
/// untouched, where the plan does not apply or a step of it is refused, so the caller's own
/// refusal stands ([`or_as_refused`]).
///
/// # Errors
/// [`Error::Cancelled`] and [`Error::OutOfFuel`]; [`Error::ChangedMeanwhile`] where another call
/// changed `body` while the draft was built.
pub(super) fn draft_past_apexes(
    body: &Body,
    order: &Order,
    faces: &[usize],
    draft: &Draft,
    contract: Contract,
) -> Result<bool> {
    let (snapshot, copied, seen) = body.copy_counted_with_order(order)?;
    match or_as_refused(|| drafted(snapshot, &copied, faces, draft, contract))? {
        Some(made) if body.take_from_unchanged(&made, seen) => Ok(true),
        Some(_) => Err(Error::ChangedMeanwhile),
        None => Ok(false),
    }
}

/// What `attempt`, made after a refusal, makes. `None` where it makes nothing or fails, the
/// failure's words and code ([`crate::session::take_failure_detail`],
/// [`crate::session::take_failure_code`]) then those of the refusal before it, not of a call
/// inside the attempt.
///
/// # Errors
/// [`Error::Cancelled`] and [`Error::OutOfFuel`], as the attempt answers them.
pub(super) fn or_as_refused<T>(attempt: impl FnOnce() -> Result<Option<T>>) -> Result<Option<T>> {
    let (noted, failed) = (note(), failed_so_far());
    match attempt() {
        Ok(Some(made)) => Ok(Some(made)),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Ok(None) | Err(_) => {
            note_back(noted);
            failure_back(failed);
            Ok(None)
        }
    }
}

/// `body` drafted as [`draft_past_apexes`]; `None` where the plan does not apply.
///
/// # Errors
/// Those of the round's removal, of [`draft_with`], of the revolve and of the booleans.
fn drafted(
    body: Body,
    order: &Order,
    faces: &[usize],
    draft: &Draft,
    contract: Contract,
) -> Result<Option<Body>> {
    let planned = with_body("draft_past_apexes", &body, |k, b| {
        let picked = match faces_of(b, order, faces) {
            Ok(picked) => picked,
            Err(e) => return Ok(Err(e)),
        };
        let Some(outs) = plan(k, b, &picked, draft)? else {
            return Ok(Ok(None));
        };
        let rounds: Vec<FaceId> = outs.iter().map(|out| out.face).collect();
        // what each round's face carries goes to its cone's face: it is the same face, drafted
        let outs: Vec<(RunOut, Vec<Attribute>)> = outs
            .into_iter()
            .map(|out| {
                let carried = attribute_copies(b, EntityRef::Face(out.face));
                (out, carried)
            })
            .collect();
        let editing = b.editing_enabled();
        b.set_editing_enabled(true);
        let taken = delete_fillet_faces(k, b, &rounds, None);
        b.set_editing_enabled(editing);
        taken?;
        let rest: Vec<FaceId> = picked.into_iter().filter(|f| !rounds.contains(f)).collect();
        Ok(Ok::<_, Error>(Some((outs, rest))))
    })??;
    let Some((outs, rest)) = planned else {
        return Ok(None);
    };
    let (_, sharp) = body.to_record()?;
    let Some(rest) = rest
        .iter()
        .map(|f| sharp.faces.iter().position(|g| g == f))
        .collect::<Option<Vec<usize>>>()
    else {
        return Ok(None);
    };
    let a = |v: Vec3| [v.x, v.y, v.z];
    draft_with(
        &body,
        &sharp,
        &rest,
        a(draft.neutral_origin()),
        a(draft.neutral_normal()),
        a(draft.pull()),
        draft.angle(),
        contract,
    )?;
    let mut made = body;
    for (out, carried) in outs {
        let wedge = wedge(&out, carried)?;
        // nothing of the part may be in the wedge's way, however small
        if !clear(&out, &wedge, &made)? {
            return Ok(None);
        }
        // the wedge behind the walls: in the material, or in the air
        let behind = if out.adds {
            boolean(wedge.copy()?, made.copy()?, BooleanOp::Intersect)?
        } else {
            boolean(wedge.copy()?, made.copy()?, BooleanOp::Subtract)?
        };
        let Some(behind) = behind else {
            return Ok(None);
        };
        if !out.leaves_only_the_corner(behind.volume(1e-9)?) {
            return Ok(None);
        }
        let op = if out.adds {
            BooleanOp::Union
        } else {
            BooleanOp::Subtract
        };
        let Some(next) = boolean_with(made, wedge, op, contract)? else {
            return Ok(None);
        };
        made = next;
    }
    Ok(Some(made))
}

/// Whether no face of `made`, the drafted body, reaches into `wedge`, the wedge of `out`, its
/// walls and its flat end apart: the faces whose boxes meet the wedge's, by their distance from
/// its faces on the exact geometry ([`Body::closest_faces`]) and the side they lie on
/// ([`RunOut::is_clear_of`]).
///
/// # Errors
/// The kernel's errors from the faces' boxes, distance and vertices.
fn clear(out: &RunOut, wedge: &Body, made: &Body) -> Result<bool> {
    let near = read_body("draft_past_apexes", made, |k, b| {
        Ok(Ok::<_, Error>(out.faces_in_its_box(k, b)?))
    })??;
    if near.is_empty() {
        return Ok(true);
    }
    let sides = read_body("draft_past_apexes", wedge, |_, b| {
        Ok(Ok::<_, Error>(b.face_list().to_vec()))
    })??;
    let every = |n: usize| (0..n).collect::<Vec<usize>>();
    let (met, bounding) = (every(near.len()), every(sides.len()));
    let of = |faces: Vec<FaceId>| Order {
        faces,
        ..Order::default()
    };
    let (near, sides) = (of(near), of(sides));
    let distance = made
        .closest_faces(&near, &met, wedge, &sides, &bounding)?
        .distance;
    read_body("draft_past_apexes", made, |_, b| {
        out.is_clear_of(b, &near.faces, distance)
    })
}

/// The wedge of `out` ([`RunOut`]), its face on the drafted cone given `carried`.
///
/// # Errors
/// The kernel's errors from the revolve and the face's lookup; [`Error::Exception`] for a wedge
/// with no face on the cone.
fn wedge(out: &RunOut, carried: Vec<Attribute>) -> Result<Body> {
    let a = |v: Vec3| [v.x, v.y, v.z];
    let [apex, near, far] = out.section.map(|p| a(out.at(p)));
    let sides =
        [(apex, near), (near, far), (far, apex)].map(|(start, end)| Curve::Line { start, end });
    let body = revolve(&sides, a(out.apex), a(out.axis), out.turn, true)?;
    with_body("draft_past_apexes", &body, |k, b| {
        for f in b.face_list().to_vec() {
            if point_on_face(k, b, f, out.cone_point(), out.tolerance)?.is_some() {
                for attribute in carried {
                    b.add_attribute(EntityRef::Face(f), attribute)?;
                }
                return Ok(Ok(()));
            }
        }
        Ok(Err(Error::Exception))
    })??;
    Ok(body)
}

//! The plane a Draft or a Parting Draft is about and the way a Draft pulls, as the model is now
//! (#39321). A plane picked as a body's face is saved with its attachment and follows the face, as
//! a mirror's plane does; every other plane stays as it is given.
use std::collections::BTreeMap;

use cad_values::{Plane, Vec3};
use solidcraft_geom::prelude::*;

use crate::expr::Value;
use crate::{DocError, Document, Feature, ModelBody, ModelState, PlaneRef, Result};

/// Where `plane` of the draft `f` is in the model `st`, in the coordinates of the drafted `body`
/// (which a move of the body in its component leaves as they are), with the note of an attachment
/// found by fallback. A face that is gone, or no longer flat, is an error that says so: the draft never
/// goes on with the plane the face had.
pub fn resolve(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    f: &Feature,
    plane: &PlaneRef,
    body: Option<&ModelBody>,
) -> Result<(Plane, Option<String>)> {
    let Some(anchor) = crate::face_anchor::plane_face_anchor(plane) else {
        return Ok((doc.resolve_plane_in(vals, plane, 0, f.component, Some(st))?, None));
    };
    let framed = crate::anchor_frame::state_for_face_anchor_only(doc, st, anchor, f.component)?;
    let (found, note) = doc.resolve_attached_plane_noted(vals, plane, f.component, st, &framed)?;
    let Some(offset) = body.and_then(|b| doc.model_body_offset(b)) else { return Ok((found, note)) };
    let own = crate::mat_inverse(offset)
        .and_then(|inverse| crate::map_plane(&inverse, &found))
        .ok_or_else(|| DocError::Invalid("the drafted body's place in its component is invalid".into()))?;
    Ok((own, note))
}

/// The direction a Draft saved with `pull` pulls in, now that the plane it is about, `plane`, is
/// `now`. A pull square to the picked face (what a Draft pulls along unless it is told otherwise)
/// turns with the face; any other, and one with a plane that follows no face, stays as given.
pub fn pull(plane: &PlaneRef, now: &Plane, pull: Vec3) -> Vec3 {
    let PlaneRef::Face { plane: saved, anchor: Some(_), .. } = plane else { return pull };
    turned(saved.normal(), now, pull)
}

/// `pull` turned with a plane whose normal was `was` and that is `now`: along its normal, or against
/// it, when it was before; as given otherwise.
pub fn turned(was: Vec3, now: &Plane, pull: Vec3) -> Vec3 {
    // Along the face's normal, or against it, but for the rounding of the frames both were mapped
    // through.
    match cad_geom::vector::parallel_sense(pull.into(), was.into(), 1e-7, f64::MIN_POSITIVE) {
        (true, Some(against)) => now.normal() * if against { -1.0 } else { 1.0 },
        _ => pull,
    }
}

/// The direction the Draft `f` pulls in on the model `before` it ([`pull`]): what its editor shows.
/// `None` for another feature, and where its plane or body is gone.
pub fn pull_now(doc: &Document, before: &ModelState, f: &Feature) -> Option<Vec3> {
    let crate::FeatureKind::Draft { neutral, pull: saved, body, .. } = &f.kind else { return None };
    crate::face_anchor::plane_face_anchor(neutral)?;
    let (now, _) = resolve(doc, &doc.evaluation_values(), before, f, neutral, body.as_ref().and_then(|b| before.body(&b.0))).ok()?;
    Some(pull(neutral, &now, saved.0))
}

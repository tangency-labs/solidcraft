//! Presentation/projection state for an exact selected planar source placement.
use crate::{DocError, Document, FaceAnchor, ModelState, Result};
use std::borrow::Cow;

pub fn state_in_face_anchor_frame<'a>(doc: &Document, state: &'a ModelState, anchor: &FaceAnchor, author: u64) -> Result<Cow<'a, ModelState>> {
    let frame = anchor.author_frame(doc, author)?;
    let raw = doc.anchored_body(state, &anchor.target).ok_or_else(|| DocError::Unknown(format!("anchored body `{}`", anchor.target.body)))?;
    let relative = anchor.source_to_author(doc, author, raw)?;
    let mut output = crate::state_in_frame_at(doc, state, author, frame)?.into_owned();
    // In place, the body is the model's own, display mesh included: a sketch projecting the
    // face's edges meshes it once for the features after it too, rather than a copy.
    let body = state.body_in_frame(raw, &relative)?;
    let slot = output.bodies.iter_mut().find(|body| body.name == raw.name).ok_or_else(|| DocError::Unknown("anchored body frame".into()))?;
    *slot = body;
    Ok(Cow::Owned(output))
}

/// Narrower version of [`state_in_face_anchor_frame`] when the feature reads only the anchored
/// body (no other foreign bodies or sketches): avoids moving every unrelated body of an assembly
/// into `author`'s frame.
pub(crate) fn state_for_face_anchor_only<'a>(doc: &Document, state: &'a ModelState, anchor: &FaceAnchor, author: u64) -> Result<Cow<'a, ModelState>> {
    let _frame = anchor.author_frame(doc, author)?;
    let raw = doc.anchored_body(state, &anchor.target).ok_or_else(|| DocError::Unknown(format!("anchored body `{}`", anchor.target.body)))?;
    let relative = anchor.source_to_author(doc, author, raw)?;
    if crate::is_identity(&relative) {
        return Ok(Cow::Borrowed(state));
    }
    let body = state.body_in_frame(raw, &relative)?;
    let mut output = state.clone();
    let slot = output.bodies.iter_mut().find(|body| body.name == raw.name).ok_or_else(|| DocError::Unknown("anchored body frame".into()))?;
    *slot = body;
    Ok(Cow::Owned(output))
}

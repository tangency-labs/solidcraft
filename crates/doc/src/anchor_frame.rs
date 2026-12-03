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
pub fn state_for_face_anchor_only<'a>(doc: &Document, state: &'a ModelState, anchor: &FaceAnchor, author: u64) -> Result<Cow<'a, ModelState>> {
    state_for_face_anchor_bodies(doc, state, anchor, author, &[])
}

/// Narrower version of [`state_in_face_anchor_frame`] when the feature reads only the anchored
/// body and the bodies named in `bodies` (no other foreign bodies or sketches): avoids moving
/// every unrelated body of an assembly into `author`'s frame.
pub fn state_for_face_anchor_bodies<'a>(
    doc: &Document,
    state: &'a ModelState,
    anchor: &FaceAnchor,
    author: u64,
    bodies: &[&str],
) -> Result<Cow<'a, ModelState>> {
    let frame = anchor.author_frame(doc, author)?;
    let raw = doc.anchored_body(state, &anchor.target).ok_or_else(|| DocError::Unknown(format!("anchored body `{}`", anchor.target.body)))?;
    let relative = anchor.source_to_author(doc, author, raw)?;
    let mut moves: Vec<(usize, crate::Mat)> = Vec::new();
    if !crate::is_identity(&relative)
        && let Some(idx) = state.bodies.iter().position(|b| b.name == raw.name)
    {
        moves.push((idx, relative));
    }
    if !bodies.is_empty() && !(doc.occurrences.is_empty() && doc.body_offsets.is_empty()) {
        let inv = crate::mat_inverse(&frame).ok_or_else(|| DocError::Invalid(format!("component {author}'s frame cannot be inverted")))?;
        for &name in bodies {
            if name.is_empty() || name == raw.name {
                continue;
            }
            let Some((idx, b)) = state.bodies.iter().enumerate().find(|(_, b)| b.name == name) else {
                continue;
            };
            if moves.iter().any(|(existing, _)| *existing == idx) {
                continue;
            }
            let comp = doc.model_body_component(b);
            let mut m = crate::mat_mul(&inv, &if comp == author { frame } else { doc.component_transform(comp) });
            if let Some(offset) = doc.model_body_offset(b) {
                m = crate::mat_mul(&m, offset);
            }
            if !crate::is_identity(&m) {
                moves.push((idx, m));
            }
        }
    }
    if moves.is_empty() {
        return Ok(Cow::Borrowed(state));
    }
    let mut output = state.clone();
    for (idx, m) in moves {
        let Some(src) = state.bodies.get(idx) else { continue };
        let moved =
            state.body_in_frame(src, &m).map_err(|e| DocError::Invalid(format!("body `{}` cannot be moved into the frame: {e}", src.name)))?;
        if let Some(slot) = output.bodies.get_mut(idx) {
            *slot = moved;
        }
    }
    Ok(Cow::Owned(output))
}

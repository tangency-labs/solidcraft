//! Joins, cuts and intersections of two solids.

use scx_boolean::BooleanOp;
use scx_brep::op::Cx;
use scx_brep::{Brep, Document, Region};
use solidcraft_kernel_api::{BackendError, BoolOp};

use crate::body::ScxBody;
use crate::call::with_cx;
use crate::refusal::{not_asked, sorted};
use crate::warned;

/// `a` with `b` by `op`, with its history over the two; `None` where nothing is left.
pub(crate) fn make(a: &ScxBody, b: &ScxBody, op: BoolOp) -> Result<Option<ScxBody>, BackendError> {
    let (what, by) = match op {
        BoolOp::Union => ("join", BooleanOp::Union),
        BoolOp::Cut => ("cut", BooleanOp::Subtract),
        BoolOp::Intersect => ("intersection", BooleanOp::Intersect),
    };
    if !(a.brep().regions().any(Region::is_solid) && b.brep().regions().any(Region::is_solid)) {
        return Err(not_asked(what, "one of the bodies is a sheet"));
    }
    let done = with_cx(what, &Document::default(), |cx| {
        let (a, b) = squeezed(a.brep(), b.brep(), cx).map_err(|e| sorted(what, e.kind(), e))?;
        scx_boolean::boolean(&a, &b, by, cx).map_err(|e| sorted(what, e.kind(), e))
    })?;
    let notes = warned::notes(what, &done.report.warnings, &done.body, &[a, b], |_| None)?;
    if done.body.faces().len() == 0 {
        // No body is left to carry a note.
        return match notes.first() {
            None => Ok(None),
            Some(note) => Err(BackendError::Invalid(format!("scx {what}: nothing is left of the bodies: {}", note.text))),
        };
    }
    Ok(Some(ScxBody::from_operands(done.body, &done.changes, &[a, b], |_| None)?.with_notes(notes)))
}

/// The operands as scx's boolean wants them: an edge of one that lies wholly within a vertex's
/// accuracy of the other is made that vertex. The faces and edges that stay keep their ids, so the
/// history still names the operands as they were given.
fn squeezed(a: &Brep, b: &Brep, cx: &mut Cx<'_>) -> Result<(Brep, Brep), scx_repair::RepairError> {
    let b = scx_repair::squeezed_into(b, a, cx)?.body;
    let a = scx_repair::squeezed_into(a, &b, cx)?.body;
    Ok((a, b))
}

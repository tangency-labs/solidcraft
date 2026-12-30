//! Joins, cuts and intersections of two solids.

use scx_boolean::{BooleanError, BooleanOp};
use scx_brep::op::{Cx, Warning, WarningKind};
use scx_brep::{Brep, Document, Region};
use solidcraft_kernel_api::{BackendError, BoolOp};

use crate::body::ScxBody;
use crate::{failed, history, with_cx};

/// `a` with `b` by `op`, with its history over the two; `None` where nothing is left.
pub(crate) fn make(a: &ScxBody, b: &ScxBody, op: BoolOp) -> Result<Option<ScxBody>, BackendError> {
    let (what, by) = match op {
        BoolOp::Union => ("join", BooleanOp::Union),
        BoolOp::Cut => ("cut", BooleanOp::Subtract),
        BoolOp::Intersect => ("intersection", BooleanOp::Intersect),
    };
    if !(a.brep().regions().any(Region::is_solid) && b.brep().regions().any(Region::is_solid)) {
        return Err(BackendError::Unsupported(format!("scx {what}: one of the bodies is a sheet, and only solids are taken yet")));
    }
    let done = with_cx(what, &Document::default(), |cx| {
        let (a, b) = squeezed(a.brep(), b.brep(), cx).map_err(|e| failed(what, e))?;
        scx_boolean::boolean(&a, &b, by, cx).map_err(|e| refusal(what, &e))
    })?;
    if let Some(said) = done.report.warnings.iter().find(|w| !quiet(w)) {
        return Err(unsaid(what, said));
    }
    if done.body.faces().len() == 0 {
        return Ok(None);
    }
    ScxBody::from_operands(done.body, |made| history::of(made, &done.changes, [a, b])).map(Some)
}

/// The operands as scx's boolean wants them: an edge of one that lies wholly within a vertex's
/// accuracy of the other is made that vertex. The faces and edges that stay keep their ids, so the
/// history still names the operands as they were given.
fn squeezed(a: &Brep, b: &Brep, cx: &mut Cx<'_>) -> Result<(Brep, Brep), scx_repair::RepairError> {
    let b = scx_repair::squeezed_into(b, a, cx)?.body;
    let a = scx_repair::squeezed_into(a, &b, cx)?.body;
    Ok((a, b))
}

fn refusal(what: &str, e: &BooleanError) -> BackendError {
    match e {
        BooleanError::Refused(_) => BackendError::Invalid(format!("scx {what}: {e}")),
        BooleanError::Unsupported(_) => BackendError::Unsupported(format!("scx {what}: {e}")),
        BooleanError::Cancelled => BackendError::Cancelled(what.to_owned()),
        _ => failed(what, e),
    }
}

/// Whether `w` is no news to the user: the body is the one asked for, within the model's
/// resolution, and scx only says how it knows.
fn quiet(w: &Warning) -> bool {
    matches!(
        w.kind,
        WarningKind::Sampled { .. }
            | WarningKind::Deferred { .. }
            | WarningKind::Decided { .. }
            | WarningKind::AccuracyRaised
            | WarningKind::Coincident
    )
}

/// A result with a warning is refused with the warning's name: the interface can't hand on what a
/// kernel has to say about a body yet, and a wall left out must not go unsaid.
fn unsaid(what: &str, w: &Warning) -> BackendError {
    let kind = format!("{:?}", w.kind);
    let name = kind.split([' ', '{', '(']).next().unwrap_or_default();
    BackendError::Unsupported(format!("scx {what}: the result comes with a warning that can't be shown yet ({name}), so it isn't used"))
}

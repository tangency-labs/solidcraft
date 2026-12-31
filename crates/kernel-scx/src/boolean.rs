//! Joins, cuts and intersections of two solids.

use scx_boolean::{BooleanError, BooleanOp};
use scx_brep::op::{Cx, Removal, Warning, WarningKind};
use scx_brep::{Brep, Document, Region};
use solidcraft_kernel_api::{BackendError, BoolOp, Note, Place, PlaceOn, Vec3};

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
    let notes = notes(what, &done.report.warnings)?;
    if done.body.faces().len() == 0 {
        // No body is left to carry a note.
        return match notes.first() {
            None => Ok(None),
            Some(note) => Err(BackendError::Unsupported(format!("scx {what}: nothing is left of the bodies: {}", note.text))),
        };
    }
    let made = ScxBody::from_operands(done.body, |made| history::of(made, &done.changes, [a, b]))?;
    Ok(Some(made.with_notes(notes)))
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

/// Whether a warning is no news to the user: the body is the one asked for, within the model's
/// resolution, and scx only says how it knows or how it closed the body.
fn quiet(kind: &WarningKind) -> bool {
    matches!(
        kind,
        WarningKind::Sampled { .. }
            | WarningKind::Deferred { .. }
            | WarningKind::Decided { .. }
            | WarningKind::AccuracyRaised
            | WarningKind::Coincident
            // `FeatureRemoved` comes beside each of these, and is said.
            | WarningKind::LensDropped { .. }
            | WarningKind::ChainedLensDropped { .. }
            | WarningKind::StripDropped { .. }
            // A net put on the sphere it is, by less than the resolution.
            | WarningKind::PolesMadePoints { .. }
    )
}

/// What scx's `warnings` say to the user of the body made. One there are no words for here refuses
/// the body by the warning's name: a wall left out must not go unsaid.
fn notes(what: &str, warnings: &[Warning]) -> Result<Vec<Note>, BackendError> {
    let mut notes: Vec<Note> = Vec::new();
    for w in warnings.iter().filter(|w| !quiet(&w.kind)) {
        let note = note(&w.kind).ok_or_else(|| unsaid(what, w))?;
        if !notes.contains(&note) {
            notes.push(note);
        }
    }
    Ok(notes)
}

fn note(kind: &WarningKind) -> Option<Note> {
    let (text, at) = match *kind {
        WarningKind::Pinched { at } => {
            let text = "the result touches itself at a single point, {at}: what lies on either side of that point is joined there by nothing else";
            (text, Some(at))
        }
        WarningKind::TouchNotJoined { at, proved: true, .. } => {
            ("the bodies touch along a line at {at} and are not joined there: make them overlap to join them", Some(at))
        }
        WarningKind::TouchNotJoined { at, .. } => {
            ("the bodies may touch along a line at {at} and are not joined there: make them overlap to join them", Some(at))
        }
        WarningKind::LineContactKept => {
            ("two parts of the body touch each other along a line, which a later feature may refuse: move the cut a little to avoid it", None)
        }
        WarningKind::FeatureRemoved { how: Removal::Opened } => ("a wall thinner than the model's resolution was opened", None),
        WarningKind::FeatureRemoved { how: Removal::Closed } => ("a gap thinner than the model's resolution was closed", None),
        WarningKind::FeatureRemoved { how: Removal::Collapsed } => {
            ("a face narrower than the model's resolution was merged into the faces beside it", None)
        }
        _ => return None,
    };
    let Some(at) = at else { return Some(Note { text: text.to_owned(), at: Vec::new() }) };
    // A coordinate that shows as zero is shown without a sign.
    let [x, y, z] = at.map(|c| if c.mm().abs() < 5e-4 { 0.0 } else { c.mm() });
    let place = Place { on: PlaceOn::Made, point: Some(Vec3::new(x, y, z)), edge: None, face: None };
    Some(Note { text: text.replace("{at}", &format!("({x:.3}, {y:.3}, {z:.3})")), at: vec![place] })
}

fn unsaid(what: &str, w: &Warning) -> BackendError {
    let kind = format!("{:?}", w.kind);
    let name = kind.split([' ', '{', '(']).next().unwrap_or_default();
    BackendError::Unsupported(format!("scx {what}: the result comes with a warning there are no words for yet ({name}), so it isn't used"))
}

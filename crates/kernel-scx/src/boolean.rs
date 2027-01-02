//! Joins, cuts and intersections of two solids.

use scx_boolean::{BooleanError, BooleanOp};
use scx_brep::op::{Cx, Removal, Removed, Warning, WarningKind};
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
    let notes = notes(what, &done.report.warnings, &left_out(&done.body, [a, b]))?;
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

/// What `made` has left out that its operands had not already: a body carries the records of those
/// it was made from.
fn left_out(made: &Brep, operands: [&ScxBody; 2]) -> Vec<Removed> {
    let mut before: Vec<Removed> = operands.iter().flat_map(|body| body.brep().removed()).copied().collect();
    let new = |r: &Removed| match before.iter().position(|b| b == r) {
        Some(at) => {
            before.swap_remove(at);
            false
        }
        None => true,
    };
    made.removed().iter().copied().filter(new).collect()
}

/// What scx's `warnings` say to the user of the body made, and what was `left_out` of it with its
/// size. A warning there are no words for here refuses the body by the warning's name: it must not
/// go unsaid.
fn notes(what: &str, warnings: &[Warning], left_out: &[Removed]) -> Result<Vec<Note>, BackendError> {
    let mut notes: Vec<Note> = Vec::new();
    for &(how, text) in REMOVALS {
        let named = warnings.iter().any(|w| w.kind == WarningKind::FeatureRemoved { how });
        let of: Vec<Removed> = left_out.iter().copied().filter(|r| r.how == how).collect();
        if named || !of.is_empty() {
            notes.push(Note { text: text.replace("{size}", &size(&of)), at: Vec::new() });
        }
    }
    let said = |kind: &WarningKind| REMOVALS.iter().any(|&(how, _)| *kind == WarningKind::FeatureRemoved { how });
    for w in warnings.iter().filter(|w| !quiet(&w.kind) && !said(&w.kind)) {
        let note = note(&w.kind).ok_or_else(|| unsaid(what, w))?;
        if !notes.contains(&note) {
            notes.push(note);
        }
    }
    Ok(notes)
}

/// The ways a boolean leaves out what is thinner than the model's resolution, and what that did to
/// the shape.
const REMOVALS: &[(Removal, &str)] = &[
    (
        Removal::Opened,
        "a wall or bump too thin for the model's resolution was left out{size}. Where it was a wall, the spaces on either side of it are now one",
    ),
    (
        Removal::Closed,
        "a gap or dent too thin for the model's resolution was filled{size}. Where it was a gap, the parts on either side of it are now joined",
    ),
    (
        Removal::Collapsed,
        "a face or neck too narrow for the model's resolution was left out{size}. What it lay between now meets there directly, and two parts it joined may no longer be joined",
    ),
];

/// The size of what was left out, as scx recorded it: how thick at most, and over how much area.
/// Empty where it recorded none.
fn size(of: &[Removed]) -> String {
    let thick = of.iter().filter(|r| r.area > 0.0).map(|r| r.bound / r.area).fold(0.0, f64::max);
    if thick <= 0.0 || !thick.is_finite() {
        return String::new();
    }
    // Rounded up, as both are upper bounds, but for the rounding they were worked out with.
    let up = |x: f64, steps: f64| (x * steps - 1e-6).ceil().max(1.0) / steps;
    let most = if of.iter().any(|r| r.owed.is_some()) { "about" } else { "at most" };
    let places = if of.len() == 1 { String::new() } else { format!(" in {} places", of.len()) };
    let area = up(of.iter().map(|r| r.area).sum(), 1e3);
    format!("{places} ({most} {} mm thick, over {area} mm²)", up(thick, 1e6))
}

fn note(kind: &WarningKind) -> Option<Note> {
    let (text, at) = match *kind {
        WarningKind::Pinched { at } => (
            "the result touches itself at a single point, {at}: nothing else joins what lies on either side of that point, so the shape may come apart there and a later feature may fail on it. Make the parts overlap, or move them apart",
            Some(at),
        ),
        WarningKind::TouchNotJoined { at, proved, .. } => {
            let text = if proved {
                "the bodies touch along a line at {at} and are not joined there: the result stays in separate parts at that line. Make them overlap to join them"
            } else {
                "the bodies may touch along a line at {at} and are not joined there: the result stays in separate parts at that line. Make them overlap to join them"
            };
            (text, Some(at))
        }
        WarningKind::LineContactKept => (
            "two parts of the result touch each other along a line with no thickness: the shape may come apart there and a later feature may fail on it. Move the cut a little to avoid it",
            None,
        ),
        _ => return None,
    };
    let Some(at) = at else { return Some(Note { text: text.to_owned(), at: Vec::new() }) };
    let [x, y, z] = at.map(|c| c.mm());
    let place = Place { on: PlaceOn::Made, point: Some(Vec3::new(x, y, z)), edge: None, face: None };
    // A coordinate that shows as zero is shown without a sign.
    let [x, y, z] = [x, y, z].map(|c| if c.abs() < 5e-4 { 0.0 } else { c });
    Some(Note { text: text.replace("{at}", &format!("({x:.3}, {y:.3}, {z:.3})")), at: vec![place] })
}

fn unsaid(what: &str, w: &Warning) -> BackendError {
    let kind = format!("{:?}", w.kind);
    let name = kind.split([' ', '{', '(']).next().unwrap_or_default();
    BackendError::Unsupported(format!("scx {what}: the result comes with a warning there are no words for yet ({name}), so it isn't used"))
}

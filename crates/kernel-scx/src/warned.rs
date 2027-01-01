//! The words for scx's warnings: a body is never handed on with something about it unsaid.

use scx_brep::Brep;
use scx_brep::op::{Mm, Removal, Removed, Warning, WarningKind};
use solidcraft_kernel_api::{BackendError, Note, Place, PlaceOn, Vec3};

use crate::body::ScxBody;
use crate::refusal::fault;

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
fn left_out(made: &Brep, operands: &[&ScxBody]) -> Vec<Removed> {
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

/// What one of scx's warnings is to the user.
pub(crate) enum Said {
    /// Nothing: the body is the one asked for.
    #[cfg_attr(not(test), expect(dead_code, reason = "for the operations with quiet warnings of their own"))]
    Quiet,
    #[cfg_attr(not(test), expect(dead_code, reason = "for the operations with warnings of their own"))]
    Note(Note),
}

/// What scx's `warnings` say to the user of the body `made` from `operands`, and what was left out
/// of it, with its size. `own` says what a warning of that operation alone means, from
/// its kind and the face or edge it is about, and is asked first; the words here are for what any
/// operation can bring. A warning with words in neither refuses the body by the warning's name: it
/// must not go unsaid.
pub(crate) fn notes(
    what: &str,
    warnings: &[Warning],
    made: &Brep,
    operands: &[&ScxBody],
    own: impl Fn(&Warning) -> Option<Said>,
) -> Result<Vec<Note>, BackendError> {
    let left_out = left_out(made, operands);
    let mut notes: Vec<Note> = Vec::new();
    for &(how, text) in REMOVALS {
        let named = warnings.iter().any(|w| w.kind == WarningKind::FeatureRemoved { how });
        let of: Vec<Removed> = left_out.iter().copied().filter(|r| r.how == how).collect();
        if named || !of.is_empty() {
            notes.push(Note { text: text.replace("{size}", &size(&of)), at: Vec::new() });
        }
    }
    let said = |kind: &WarningKind| REMOVALS.iter().any(|&(how, _)| *kind == WarningKind::FeatureRemoved { how });
    for w in warnings.iter().filter(|w| !said(&w.kind)) {
        let note = match own(w) {
            Some(Said::Quiet) => continue,
            Some(Said::Note(note)) => note,
            None if quiet(&w.kind) => continue,
            None => note(&w.kind).ok_or_else(|| unsaid(what, w))?,
        };
        if !notes.contains(&note) {
            notes.push(note);
        }
    }
    Ok(notes)
}

/// The ways an operation leaves out what is thinner than the model's resolution, and what that did to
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
    Some(match at {
        Some(at) => note_at(text, at),
        None => Note { text: text.to_owned(), at: Vec::new() },
    })
}

/// The note `text` about the place `at` of the body made: `{at}` in it is that place.
pub(crate) fn note_at(text: &str, at: [Mm; 3]) -> Note {
    let [x, y, z] = at.map(|c| c.mm());
    let place = Place { on: PlaceOn::Made, point: Some(Vec3::new(x, y, z)), edge: None, face: None };
    // A coordinate that shows as zero is shown without a sign.
    let [x, y, z] = [x, y, z].map(|c| if c.abs() < 5e-4 { 0.0 } else { c });
    Note { text: text.replace("{at}", &format!("({x:.3}, {y:.3}, {z:.3})")), at: vec![place] }
}

fn unsaid(what: &str, w: &Warning) -> BackendError {
    let kind = format!("{:?}", w.kind);
    let name = kind.split([' ', '{', '(']).next().unwrap_or_default();
    fault(what, format_args!("the result comes with a warning SolidCraft has no words for ({name}), so it isn't used"))
}

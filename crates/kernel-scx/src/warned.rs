//! The words for scx's warnings: a body is never handed on with something about it unsaid.

use scx_brep::op::{LeftAtEnd, Mm, NotHonoured, Removal, Removed, Warning, WarningKind};
use scx_brep::{Brep, EdgeId, Entity, VertexId};
use solidcraft_kernel_api::{Note, Place, PlaceOn, Vec3};

use crate::body::ScxBody;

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
/// operation can bring. A warning with words in neither is a note with the warning's name: it must not
/// go unsaid, and scx has still built and checked the body.
pub(crate) fn notes(what: &str, warnings: &[Warning], made: &Brep, operands: &[&ScxBody], own: impl Fn(&Warning) -> Option<Said>) -> Vec<Note> {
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
            None => note(&w.kind).or_else(|| note_on(what, w, made, operands.first().copied())).unwrap_or_else(|| unsaid(what, w)),
        };
        if !notes.contains(&note) {
            notes.push(note);
        }
    }
    notes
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

/// The words for what only an operation on one body's own faces and edges brings, `given`, or the
/// making of a body from its faces. The note's places are the faces and edges meant.
fn note_on(what: &str, w: &Warning, made: &Brep, given: Option<&ScxBody>) -> Option<Note> {
    let of_given = |entities: &[Entity]| given.map_or_else(Vec::new, |body| entities.iter().filter_map(|e| place_on(body, *e)).collect());
    let of_made = |faces: &[Entity]| faces.iter().filter_map(|f| place_made(made, *f)).collect();
    let (text, at) = match w.kind {
        WarningKind::BlendLeftLand { length, .. } => (
            format!(
                "the {what} of {} cuts off the corner where two other picked edges met, and leaves a sharp edge {} mm long between their ends. To {what} that edge too, pick it in a feature after this one",
                edge(given, w.entity),
                mm(length.mm())
            ),
            of_given(&[w.entity]),
        ),
        WarningKind::RimBallTooLarge { asked, fits } => {
            let most = if fits.mm() > 0.0 { format!("A radius up to {} mm does", down(fits.mm())) } else { "No radius does".to_owned() };
            (
                format!(
                    "the {what}: a ball of radius {} mm doesn't roll along the short edge where the rounds of the rim meet, so the upright edge was rounded first and the rim's round goes about the new corner. {most}",
                    mm(asked.mm())
                ),
                of_made(&[w.entity]),
            )
        }
        WarningKind::HollowOnWall { wall } => (
            "a hollow of the body touches the wall it lies in: the wall has no thickness there and the hollow is open to the outside. The volume is right, but a later feature may fail there".to_owned(),
            of_made(&[w.entity, Entity::Face(wall)]),
        ),
        WarningKind::PartOfFaceGone { at, after, by } => {
            let less = after.map_or_else(String::new, |after| format!(". Moved by less than {} mm, the face leaves it there", down(after.mm())));
            let mut places = vec![Place { on: PlaceOn::Operand(0), point: Some(vector(at)), edge: None, face: None }];
            places.extend(of_given(&[w.entity, Entity::Face(by)]));
            (format!("the {what}: a part of the face beside the moved one went at once near {}, and the body ends flat there{less}", shown(at)), places)
        }
        WarningKind::EndNotDecided => (
            format!(
                "the {what}: it couldn't be told whether the moved face goes past the end of a face beside it, so something may be left standing there or a gap left open. Look at its ends"
            ),
            of_given(&[w.entity]),
        ),
        WarningKind::StoppedAtEnd { beside, past, left } => {
            let stays = match left {
                LeftAtEnd::Stock => "what lies beyond that end is left standing",
                LeftAtEnd::Gap => "the gap beyond that end stays open",
            };
            (
                format!("the {what} takes the moved face past the end of the face beside it, and it stops where that one ends: {stays}"),
                of_given(&[w.entity, Entity::Face(beside), Entity::Face(past)]),
            )
        }
        WarningKind::PickNotHonoured { why: NotHonoured::EndPlaneDropped { vertex, joint, by } } => (
            format!(
                "the {what} ends flat at {}, but only as far as the corner at {}: past that corner it takes more than on a straight edge, up to {} mm behind the flat end",
                corner(given, vertex),
                corner(given, joint),
                mm(by.mm())
            ),
            of_given(&[w.entity, Entity::Vertex(vertex), Entity::Vertex(joint)]),
        ),
        _ => return None,
    };
    Some(Note { text, at })
}

/// Where `entity` is on `body`, the call's first operand.
fn place_on(body: &ScxBody, entity: Entity) -> Option<Place> {
    let place = Place { on: PlaceOn::Operand(0), point: None, edge: None, face: None };
    match entity {
        Entity::Face(f) => Some(Place { face: Some(body.ids().face(f).ok()?), ..place }),
        Entity::Edge(e) => Some(Place { edge: Some(body.ids().edge(e).ok()?), point: middle(body, e), ..place }),
        Entity::Vertex(v) => Some(Place { point: Some(point(body, v)?), ..place }),
        _ => None,
    }
}

/// Where the face `entity` is on the body made, whose ids are the places in scx's order.
fn place_made(made: &Brep, entity: Entity) -> Option<Place> {
    let Entity::Face(face) = entity else { return None };
    let at = (0..).zip(made.faces()).find(|(_, f)| f.id() == face)?.0;
    Some(Place { on: PlaceOn::Made, point: None, edge: None, face: Some(at) })
}

fn middle(body: &ScxBody, edge: EdgeId) -> Option<Vec3> {
    scx_bodyq::edge_middle(body.brep(), edge).map(|p| Vec3::new(p.x, p.y, p.z))
}

fn point(body: &ScxBody, vertex: VertexId) -> Option<Vec3> {
    body.brep().vertex(vertex).map(|v| v.point()).map(|p| Vec3::new(p.x, p.y, p.z))
}

/// The edge `entity` of the body `given`, in words.
fn edge(given: Option<&ScxBody>, entity: Entity) -> String {
    let at = if let (Some(body), Entity::Edge(e)) = (given, entity) { middle(body, e) } else { None };
    at.map_or_else(|| "a picked edge".to_owned(), |p| format!("the edge at {}", shown([p.x, p.y, p.z].map(Mm::new))))
}

/// The corner `vertex` of the body `given`, in words.
fn corner(given: Option<&ScxBody>, vertex: VertexId) -> String {
    given.and_then(|body| point(body, vertex)).map_or_else(|| "a corner".to_owned(), |p| shown([p.x, p.y, p.z].map(Mm::new)))
}

/// A length for a note: to a millionth, without zeros at its end.
fn mm(length: f64) -> String {
    let all = format!("{length:.6}");
    all.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// [`mm`] of the largest length that still does, never rounded up.
fn down(length: f64) -> String {
    mm((length * 1e6).floor() / 1e6)
}

fn vector(at: [Mm; 3]) -> Vec3 {
    let [x, y, z] = at.map(Mm::mm);
    Vec3::new(x, y, z)
}

/// A place in a note's words.
fn shown(at: [Mm; 3]) -> String {
    // A coordinate that shows as zero is shown without a sign.
    let [x, y, z] = at.map(|c| if c.mm().abs() < 5e-4 { 0.0 } else { c.mm() });
    format!("({x:.3}, {y:.3}, {z:.3})")
}

/// The note `text` about the place `at` of the body made: `{at}` in it is that place.
pub(crate) fn note_at(text: &str, at: [Mm; 3]) -> Note {
    let place = Place { on: PlaceOn::Made, point: Some(vector(at)), edge: None, face: None };
    Note { text: text.replace("{at}", &shown(at)), at: vec![place] }
}

/// The note for a warning SolidCraft has no words for, as a later scx may add: its name, and of a pick
/// that wasn't used the reason's.
fn unsaid(what: &str, w: &Warning) -> Note {
    let kind = match w.kind {
        WarningKind::PickNotHonoured { why } => format!("{why:?}"),
        kind => format!("{kind:?}"),
    };
    let name = kind.split([' ', '{', '(']).next().unwrap_or_default();
    Note {
        text: format!("the {what} was made, but the kernel warns of something SolidCraft has no words for yet ({name}): check the result"),
        at: Vec::new(),
    }
}

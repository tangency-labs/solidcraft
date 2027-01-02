//! What scx says of a blend it built, in words. Only what a fillet of one radius an edge or a chamfer
//! can bring is here; any other warning is left to the words every operation shares.

use std::cell::RefCell;

use scx_brep::op::{LeftUnderRise, Mm, NotHonoured, Warning, WarningKind};
use scx_brep::{Brep, EdgeId, Entity, FaceId, VertexId};
use solidcraft_kernel_api::fit::trimmed_mm;
use solidcraft_kernel_api::{BackendError, Note, Place, PlaceOn, Vec3};

use super::CHAMFER;
use crate::body::ScxBody;
use crate::warned::{Said, note_at};

/// The notes of the blend that made `made` of `body` with scx's `warnings`. `gave_up_edge`: the edge
/// asked kept could not be, and the blend was asked again going past it.
pub(super) fn notes(what: &str, body: &ScxBody, made: &Brep, warnings: &[Warning], gave_up_edge: bool) -> Result<Vec<Note>, BackendError> {
    // One note for all the edges it is true of.
    let went_past = RefCell::new(Vec::new());
    let mut notes = crate::warned::notes(what, warnings, made, &[body], |w| {
        if let WarningKind::PickNotHonoured { why: NotHonoured::EdgeRolledPast } = w.kind {
            went_past.borrow_mut().extend(of(body, w.entity));
            return Some(Said::Quiet);
        }
        said(what, body, w)
    })?;
    let at = went_past.into_inner();
    if gave_up_edge || !at.is_empty() {
        // Solidcore's words.
        let text = if what == CHAMFER {
            "Couldn't keep the edge here, so the chamfer cuts past it."
        } else {
            "Couldn't keep the edge here, so the round rolls past it."
        };
        notes.insert(0, Note { text: text.into(), at });
    }
    Ok(notes)
}

fn said(what: &str, body: &ScxBody, w: &Warning) -> Option<Said> {
    let at_end = |v: VertexId, text: String| Note { text, at: end(body, w.entity, v) };
    let about =
        |text: String, face: Option<FaceId>| Note { text, at: of(body, w.entity).into_iter().chain(face.map(|f| self::face(body, f))).collect() };
    let note = match w.kind {
        WarningKind::PickNotHonoured { why } => return not_honoured(what, body, w, why),
        WarningKind::ChamferRanRound { at } => {
            note_at(&format!("the {what} runs on round the part from the ends of the groove and closes on itself at {{at}}"), at)
        }
        WarningKind::BlendRanPastEnd { end, by } => {
            at_end(end, format!("the {what} runs on{} past the end of its edge, over the opening there, to the wall behind it", by_mm(by)))
        }
        WarningKind::BlendStoppedAtEnd { end, by, .. } => {
            let more = by.map_or_else(|| "may go on past it".to_owned(), |by| format!("goes on {} mm past it", mm(by)));
            at_end(
                end,
                format!(
                    "the {what} stops at the end of its edge, but the face beside it {more} behind the wall there. That part keeps its sharp edge"
                ),
            )
        }
        WarningKind::BlendStoppedUnderRise { end, by, left, .. } => {
            let stays = match left {
                LeftUnderRise::Ledge => "a ledge stays below the higher part",
                LeftUnderRise::Lip => "the sharp corner above it stays, as a lip over the cut",
            };
            at_end(end, format!("the {what} stops level at the end of its edge, but the top beside it rises{} above that end, so {stays}", by_mm(by)))
        }
        WarningKind::RailEndMoved { on, .. } => note_at(&format!("the {what}: a tip thinner than the model's resolution was left out at {{at}}"), on),
        WarningKind::BlendCutEdge { at: [stops, starts], .. } => {
            let text = format!("the {what} cuts through an edge that was not picked");
            Note { text, at: [stops, starts].map(|p| point(PlaceOn::Made, p.map(Mm::mm))).into() }
        }
        WarningKind::BlendCutsUnread => {
            about(format!("could not check whether the {what} cuts through an edge that was not picked: look at the edges beside it"), None)
        }
        WarningKind::BlendLostContact { face, up_to } => {
            // Rounded down, so that the size shown does reach.
            let still = up_to.map_or_else(String::new, |m| format!(". It still does up to {} mm", trimmed_mm((m.mm() * 1e6).floor() / 1e6)));
            about(format!("the {what} no longer reaches one of the faces beside its edge{still}"), Some(face))
        }
        WarningKind::BlendContactsUnread => about(format!("could not check whether the {what} still reaches both faces beside its edge"), None),
        WarningKind::BlendEndUnread { wall } => {
            about(format!("could not check whether the {what} ends rightly at the wall of an opening in its edge: look at it there"), Some(wall))
        }
        WarningKind::PatchCreased { angle } => {
            // The edge is one of the body made, which isn't numbered yet.
            Note {
                text: format!("the {what} has a crease of at least {:.1}° between its own faces at a corner", angle.rad().to_degrees().max(0.1)),
                at: Vec::new(),
            }
        }
        WarningKind::StepFootKeptItsPlace { needs, has } => about(
            format!(
                "the flat below a step is {} mm wide and the {what} there needs {} mm, so that one kept its place and the one on the step's top moved to meet it",
                mm(has),
                mm(needs)
            ),
            None,
        ),
        _ => return None,
    };
    Some(Said::Note(note))
}

/// The words for a pick that scx built otherwise than asked.
fn not_honoured(what: &str, body: &ScxBody, w: &Warning, why: NotHonoured) -> Option<Said> {
    let here = || of(body, w.entity);
    let note = match why {
        // The caller says it, or hands the pick back.
        NotHonoured::TakenByRound { .. } => return Some(Said::Quiet),
        NotHonoured::DistanceStopsAtEdge { edge } => Note {
            text: format!(
                "the {what}'s distance is longer than a face beside its edge, so it stops at that face's far edge and its slope is not the one asked"
            ),
            at: here().into_iter().chain([self::edge(body, edge)]).collect(),
        },
        NotHonoured::CornerAtLarger { by, asked, built } => Note {
            text: format!(
                "two rounds meet across a face too narrow for both, so the corner has one round of {0} mm; the one of {1} mm was not made",
                mm(built),
                mm(asked)
            ),
            at: here().into_iter().chain([self::edge(body, by)]).collect(),
        },
        NotHonoured::FlatChamferCorner { .. } => Note {
            text: format!(
                "the {what} fills one edge and cuts another at a corner where no single flat face fits, so the cut runs through the fill there"
            ),
            at: here().into_iter().collect(),
        },
        NotHonoured::EndFollowsFace { vertex } => Note {
            text: format!("the {what} ends on a face carried on, not straight on from it: the slope of that face changes along the wall"),
            at: end(body, w.entity, vertex),
        },
        NotHonoured::EndNotVerified { vertex } => Note {
            text: format!("could not check whether the {what} ends straight on from the face at its end, or on that face carried on"),
            at: end(body, w.entity, vertex),
        },
        NotHonoured::RoundsNotOnChamfer => Note {
            text: "where rounds and chamfers meet, one curved patch closes the corner, and its shape is approximate".into(),
            at: here().into_iter().collect(),
        },
        _ => return None,
    };
    Some(Said::Note(note))
}

fn mm(length: Mm) -> String {
    trimmed_mm(length.mm())
}

fn by_mm(by: Option<Mm>) -> String {
    by.map_or_else(String::new, |by| format!(" {} mm", mm(by)))
}

// ---- places

/// Edge `e` of `body`, with its middle.
pub(super) fn edge(body: &ScxBody, e: EdgeId) -> Place {
    let middle = scx_bodyq::edge_middle(body.brep(), e).map(|p| Vec3::new(p.x, p.y, p.z)).filter(|p| p.is_finite());
    Place { on: PlaceOn::Operand(0), point: middle, edge: body.ids().edge(e).ok(), face: None }
}

/// Face `f` of `body`.
pub(super) fn face(body: &ScxBody, f: FaceId) -> Place {
    Place { on: PlaceOn::Operand(0), point: None, edge: None, face: body.ids().face(f).ok() }
}

fn point(on: PlaceOn, [x, y, z]: [f64; 3]) -> Place {
    Place { on, point: Some(Vec3::new(x, y, z)), edge: None, face: None }
}

/// The place of `body` that a warning is about, where it is one of `body`'s.
fn of(body: &ScxBody, entity: Entity) -> Option<Place> {
    match entity {
        Entity::Edge(e) => body.ids().edge(e).is_ok().then(|| edge(body, e)),
        Entity::Face(f) => body.ids().face(f).is_ok().then(|| face(body, f)),
        Entity::Vertex(v) => body.brep().vertex(v).map(|v| v.point()).map(|p| point(PlaceOn::Operand(0), [p.x, p.y, p.z])),
        _ => None,
    }
}

/// The end `v` of the edge a warning is about: shown at that corner, on that edge.
fn end(body: &ScxBody, entity: Entity, v: VertexId) -> Vec<Place> {
    let edge = if let Entity::Edge(e) = entity { body.ids().edge(e).ok() } else { None };
    let at = of(body, Entity::Vertex(v));
    at.map(|place| Place { edge, ..place }).into_iter().collect()
}

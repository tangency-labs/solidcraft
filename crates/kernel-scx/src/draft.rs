//! Faces tilted about their lines on a neutral plane.
//!
//! The angle is added to the lean a face has already, as solidcore turns it. Rounds and chamfers
//! beside a tilted face follow it, made again at their size.

use std::f64::consts::{FRAC_PI_2, PI};

use cad_geom::about_line::slope;
use cad_geom::prelude::*;
use scx_brep::Entity;
use scx_brep::op::{Ended, NotHonoured, Undrafted, Warning, WarningKind};
use scx_local::{DraftAngle, DraftRefusal, LocalCause, LocalError, LocalRefusal, MoveUnsupported};
use scx_offset::OffsetError;
use solidcraft_kernel_api::{BackendError, Note, Place, PlaceOn, Plane, Vec3};

use crate::body::ScxBody;
use crate::call::with_cx;
use crate::refusal::sorted;
use crate::warned::Said;
use crate::{frame, picks, warned};

const WHAT: &str = "draft";

/// The largest angle taken, either way: solidcore's bound too.
const MOST: f64 = FRAC_PI_2 - 1e-3;

/// `body` with the faces nearest `faces` tilted by `angle` about their lines on `neutral`, leaning in
/// going along `pull`. A round wall is tilted whole.
pub(crate) fn make(body: &ScxBody, faces: &[Vec3], neutral: &Plane, pull: Vec3, angle: f64) -> Result<ScxBody, BackendError> {
    let refused = |why: &str| BackendError::Invalid(why.to_owned());
    if !angle.is_finite() || angle == 0.0 || angle.abs() >= MOST {
        return Err(refused("draft angle must be between −90° and 90°, and not 0°"));
    }
    let along = frame::direction(pull).ok_or_else(|| refused("pull direction"))?;
    let plane = frame::frame(neutral.origin, neutral.normal(), neutral.x)?;
    if slope(pull, neutral.normal()).is_none_or(|up| up.abs() < 1e-9) {
        return Err(refused("the neutral plane is parallel to the pull direction"));
    }
    let chosen = picks::whole_faces(WHAT, body, faces)?;
    let plane = scx_surface::Plane::new(plane);
    let done = with_cx(WHAT, &scx_brep::Document::default(), |cx| {
        scx_offset::draft_faces(body.brep(), &chosen, &plane, along, DraftAngle::FromFace(angle), cx).map_err(|e| said(&e))
    })?;
    let mut notes: Vec<Note> = Vec::new();
    for note in warned::notes(WHAT, &done.report.warnings, &done.body, &[body], |w| own(body, w).map(Said::Note))? {
        // One note for the faces with the same words.
        match notes.iter_mut().find(|n| n.text == note.text) {
            Some(same) => same.at.extend(note.at),
            None => notes.push(note),
        }
    }
    Ok(ScxBody::from_operands(done.body, &done.changes, &[body], |_| None)?.with_notes(notes))
}

/// What a warning only a draft brings says of a face of `body`; `None` for any other.
fn own(body: &ScxBody, w: &Warning) -> Option<Note> {
    let (mut note, lost) = match (w.entity, w.kind) {
        (Entity::Face(f), WarningKind::PickNotHonoured { why: NotHonoured::NotDrafted { why } }) => {
            let text = format!("a picked face was not drafted, because {}; the other picked faces were", because(why));
            (Note { text, at: Vec::new() }, f)
        }
        (_, WarningKind::EndedShort { at, reached, asked, lost: Some(f), what }) => {
            let reached = reached.map_or(String::new(), |r| format!(" {:.3} mm from the neutral plane", r.mm()));
            let ends = match what {
                Ended::Part | Ended::Arm => "that end is gone, and the part ends there",
                Ended::Opening => "the opening ends there and no longer goes through",
                _ => "that end is gone",
            };
            let text = format!("the drafted walls meet{reached}, at {{at}}, before they reach the end {:.3} mm from it: {ends}", asked.mm());
            (warned::note_at(&text, at), f)
        }
        (Entity::Face(f), WarningKind::FaceUsedUp { at, others, .. }) => {
            let gone = match others {
                0 => "a face".to_owned(),
                n => format!("{} faces", n.saturating_add(1)),
            };
            (warned::note_at(&format!("the draft used up {gone}: the faces beside meet over it, at {{at}}"), at), f)
        }
        _ => return None,
    };
    let face = Some(body.ids().face(lost).ok()?);
    note.at.push(Place { on: PlaceOn::Operand(0), point: None, edge: None, face });
    Some(note)
}

/// Why one of several picked faces can't take the draft.
fn because(why: Undrafted) -> &'static str {
    match why {
        Undrafted::NotPlaneOrCone => "it is a ball or a ring face",
        Undrafted::PlaneAcrossPull => "it lies across the pull direction",
        Undrafted::PlaneParallelToNeutral => "it does not meet the neutral plane",
        Undrafted::HingeAlongPull => "it meets the neutral plane along the pull direction",
        Undrafted::AngleTooSteep => "the angle is too steep for it",
        Undrafted::AxisNotAlongPull => "its axis is not along the pull direction",
        Undrafted::NeutralPlanePastApex => "the neutral plane lies past its tip",
        Undrafted::ConeCloses => "the angle would open it flat",
        Undrafted::WallFolds => "it would fold over itself at that angle",
        _ => "it cannot take that angle",
    }
}

/// scx's refusal of a draft. What scx puts around the cause (an offset's words) is left out.
fn said(e: &OffsetError) -> BackendError {
    let e = match e {
        OffsetError::Local(e) => e,
        OffsetError::Reblend(cause) => {
            return sorted(WHAT, e.kind(), format_args!("a round or chamfer beside a drafted face can't be made again on it: {cause}"));
        }
        e => return sorted(WHAT, e.kind(), e),
    };
    match e {
        LocalError::Unsupported(LocalCause::Move(MoveUnsupported::StopAtPlate { .. })) => {
            sorted(WHAT, e.kind(), "a face would tilt below the one its block stands on; a smaller angle may work")
        }
        LocalError::Refused(LocalRefusal::Draft(DraftRefusal::AngleTooSteep { clear: Some(most), .. })) => {
            // Rounded down, so that the angle shown can be taken.
            let most = (most * (180.0 / PI) * 1e4).trunc() / 1e4;
            sorted(WHAT, e.kind(), format_args!("a face can turn by at most {most}° about its line on the neutral plane"))
        }
        LocalError::Refused(LocalRefusal::Draft(DraftRefusal::BreaksThrough { through: Some(met), .. })) => {
            let at = Vec3::new(met.at.x, met.at.y, met.at.z);
            let why = format!(
                "the drafted face would cut through the face at ({:.3}, {:.3}, {:.3}), which reaches at least {:.3} mm past it without meeting it; use a smaller angle, or move that face farther from the drafted one",
                at.x, at.y, at.z, met.depth
            );
            let place = Place { on: PlaceOn::Operand(0), point: Some(at), edge: None, face: None };
            BackendError::Located { error: Box::new(sorted(WHAT, e.kind(), why)), at: vec![place] }
        }
        e => sorted(WHAT, e.kind(), e),
    }
}

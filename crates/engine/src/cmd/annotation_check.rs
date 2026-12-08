//! `annotation.check` (RFC 0025, S5): what makes a design's model annotations wrong, as data a
//! person or a script acts on, each finding with the fix. Each comes from the rule that already
//! says it: a plane's and a reference's status as `annotation.list` gives it, the GD&T findings
//! ([`solidcraft_doc::annotations::Annotations::findings`]) and a bend note's status as
//! `bend_note.list` gives it. Beside those, one rule of its own: a frame or datum feature names a
//! face or edge of a body of another component than its plane's. Nothing is refused or changed.

use serde_json::Value;
use solidcraft_doc::annotations::{AnnotationPlane, ModelControls};
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::drawing::gdt::Attention;

use super::CommandSpec;
use super::annotation::{plane_now, reference_status};
use crate::schema::annotation::{CheckCount, CheckFinding, CheckKind, CheckParams, CheckResult, CheckedRecord};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CHECK: &str = "annotation.check";
const CONTRACT: TypedContract<CheckParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CHECK, "Check Annotations", crate::checked!("annotation.check", check))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<CheckResult>)
    .params("component?: id (default: every component) → {findings: [{kind, object: {kind: plane|frame|datum|dimension|bend_note, id}, plane?, component, why, fix}], counts: [{kind, count}]}: what makes the model annotations wrong, in plane order (on each plane: the plane, its dimensions, datums, frames), then the bend notes. kind is one of a closed list: lost, ambiguous, suppressed, failed, unmeasurable (a plane, frame, datum, plane dimension or bend note whose reference isn't found as one thing, depends on a suppressed or failed feature, or can't be worked out yet; a plane's dimensions, frames and datums are not listed again for their plane's status), missing_datum (a frame naming a datum letter no datum feature of its component has), invalid_frame (a frame whose grammar its component's standard or its pick refuses), duplicate_datum (a datum feature whose letters another of its component has too), other_component (a frame or datum feature on a face or edge of a body of another component than its plane's). fix says what fixes it and with which command. Lost records are kept, never deleted. Read-only: the same design always gives the same answer.")];

fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let request: CheckParams = crate::schema::read(CHECK, p)?;
    let wanted = |component: u64| request.component.is_none_or(|c| c == component);
    let annotations = &s.doc.annotations;
    let gdt = annotations.findings(&s.doc.units);
    let mut findings = Vec::new();
    for plane in annotations.planes.iter().filter(|p| wanted(p.component)) {
        let on = |kind: CheckKind, record: &str, id: Value, why: String, fix: String| CheckFinding {
            kind,
            object: CheckedRecord { kind: record.into(), id },
            plane: Some(plane.id),
            component: plane.component,
            why,
            fix,
        };
        let plane_status = s.doc.annotation_plane_status(&s.model, plane);
        if let Some((kind, why)) = kind_of(plane_status, "what the plane lies on") {
            findings.push(on(kind, "plane", plane.id.into(), why, status_fix(kind, "plane")));
            // What is on a plane that isn't found reads as its plane does: listed once, for the plane.
            continue;
        }
        let now = plane_now(s, plane);
        for c in plane.sketch.constraints.iter().filter(|c| c.kind.is_dimension() && now.is_lost(&c.id)) {
            let why = "what it measures is gone from the model".to_owned();
            findings.push(on(CheckKind::Lost, "dimension", c.id.clone().into(), why, status_fix(CheckKind::Lost, "dimension")));
        }
        for datum in &plane.datums {
            let mut found = reference_findings(s, plane, &datum.controls, "datum");
            found.extend(gdt.iter().filter_map(|f| match f {
                Attention::DuplicateDatum { datum: id, letters } if *id == datum.id => Some((
                    CheckKind::DuplicateDatum,
                    format!("another datum feature of component {} is lettered {letters} too", plane.component),
                    "letter one of them differently with annotation.datum.edit {datum, set: {letters}}".to_owned(),
                )),
                _ => None,
            }));
            findings.extend(found.into_iter().map(|(kind, why, fix)| on(kind, "datum", datum.id.into(), why, fix)));
        }
        for frame in &plane.frames {
            let mut found = reference_findings(s, plane, &frame.controls, "frame");
            found.extend(gdt.iter().filter_map(|f| match f {
                Attention::MissingDatum { frame: id, letters } if *id == frame.id => Some((
                    CheckKind::MissingDatum,
                    format!("no datum feature of component {} is lettered {letters}", plane.component),
                    format!(
                        "add a datum feature lettered {letters} with annotation.datum.add, or take {letters} out of the frame with annotation.frame.edit {{frame, set: {{datums}}}}"
                    ),
                )),
                Attention::InvalidFrame { frame: id, why } if *id == frame.id => Some((
                    CheckKind::InvalidFrame,
                    why.clone(),
                    "change the frame with annotation.frame.edit, or the component's standard with annotation.standard; annotation.choices says what each pick allows".to_owned(),
                )),
                _ => None,
            }));
            findings.extend(found.into_iter().map(|(kind, why, fix)| on(kind, "frame", frame.id.into(), why, fix)));
        }
    }
    for note in s.doc.bend_notes.iter().filter(|n| wanted(n.component)) {
        let status = s.doc.bend_note_shown(&s.model, note).err().unwrap_or(Status::Ok);
        if let Some((kind, why)) = kind_of(status, "its bend") {
            findings.push(CheckFinding {
                kind,
                object: CheckedRecord { kind: "bend_note".into(), id: note.id.into() },
                plane: note.plane,
                component: note.component,
                why,
                fix: status_fix(kind, "bend_note"),
            });
        }
    }
    let counts = CheckKind::ALL
        .iter()
        .map(|&kind| CheckCount { kind, count: findings.iter().filter(|f| f.kind == kind).count() })
        .filter(|count| count.count > 0)
        .collect();
    serde_json::to_value(CheckResult { findings, counts }).map_err(EngineError::from)
}

/// The finding a status makes, and why, when it is not ok. `what` names what the record depends on.
fn kind_of(status: Status, what: &str) -> Option<(CheckKind, String)> {
    match status {
        Status::Ok | Status::Overridden => None,
        Status::Lost(why, _) => Some((CheckKind::Lost, why)),
        Status::Ambiguous(found) => Some((CheckKind::Ambiguous, format!("{what} finds {} things, and none is chosen", found.len()))),
        Status::Suppressed => Some((CheckKind::Suppressed, format!("a feature {what} depends on is suppressed or rolled back"))),
        Status::Failed(why) => Some((CheckKind::Failed, why)),
        Status::Unmeasurable(why) => Some((CheckKind::Unmeasurable, why)),
    }
}

/// What fixes a status finding on a record of kind `record`.
fn status_fix(kind: CheckKind, record: &str) -> String {
    let again = match record {
        "plane" => "delete it with annotation.plane.delete (its frames, datums and notes go with it), or undo the change that took what it lies on",
        "dimension" => "delete it with sketch.delete on its plane, or undo the change that took what it measures",
        "bend_note" => "delete it with bend_note.delete and add the bend's note again with sheet.bend_notes.add",
        "datum" => "pick its face again with annotation.datum.edit {datum, set: {controls}}, or delete it with annotation.datum.delete",
        _ => "pick its face or edge again with annotation.frame.edit {frame, set: {controls}}, or delete it with annotation.frame.delete",
    };
    match kind {
        CheckKind::Suppressed => "unsuppress the feature, or roll the timeline forward past it".into(),
        CheckKind::Failed => "fix the feature that failed; the record comes back when it works again".into(),
        CheckKind::Unmeasurable => "nothing to do yet: it is kept and shown once it can be worked out".into(),
        CheckKind::Ambiguous if record == "plane" => format!("pick the face it lies on again: {again}"),
        _ => again.into(),
    }
}

/// The findings of what `controls` names on `plane`, for a record of kind `record` (`frame` or
/// `datum`): its reference's status, and a face or edge of a body of another component.
fn reference_findings(s: &Session, plane: &AnnotationPlane, controls: &ModelControls, record: &str) -> Vec<(CheckKind, String, String)> {
    let mut out = Vec::new();
    if let Some((kind, why)) = kind_of(reference_status(s, plane, controls), "its reference") {
        out.push((kind, why, status_fix(kind, record)));
    }
    let body = match controls {
        ModelControls::Face { face, .. } if face.path.is_empty() => Some((&face.body, face.origin_feature)),
        ModelControls::Edge { edge, .. } if edge.path.is_empty() => Some((&edge.body, edge.origin_feature)),
        _ => None,
    };
    if let Some((body, feature)) = body {
        let owner = s.doc.body_component(body, feature);
        if owner != plane.component {
            out.push((
                CheckKind::OtherComponent,
                format!("body `{body}` belongs to component {owner}, and its plane to component {}", plane.component),
                format!(
                    "pick a face or edge of component {} with annotation.{record}.edit {{{record}, set: {{controls}}}}, or add it again on a plane of component {owner}",
                    plane.component
                ),
            ));
        }
    }
    out
}

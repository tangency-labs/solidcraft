//! `annotation.check` (RFC 0025, S5): what makes a design's model annotations wrong, as data a
//! person or a script acts on, each finding with the fix. Each comes from the rule that already
//! says it: a plane's and a reference's status as `annotation.list` gives it, the GD&T findings
//! ([`solidcraft_doc::annotations::Annotations::findings`]) and a bend note's status as
//! `bend_note.list` gives it. Beside those, two rules of its own: a frame or datum feature names a
//! face or edge of a body of another component than its plane's, and one on a plane dimension
//! needs that dimension to measure a feature of size. Whether a frame's type, datums and zone fit
//! what it is on is [`super::annotation_rules`]', which `annotation.choices` asks too. Nothing is
//! refused or changed.

use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_doc::annotations::{AnnotationPlane, ModelControls};
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::drawing::gdt::Attention;
use solidcraft_sketch::{ConstraintKind, Sketch};

use super::CommandSpec;
use super::annotation::{PlaneNow, plane_now, reference_status, standard_of};
use super::annotation_rules::{Asked, Datum, RULES, datums_of, element, fix, judge, named};
use crate::schema::annotation::{CheckCount, CheckFinding, CheckKind, CheckParams, CheckResult, CheckedRecord, UncheckedResult};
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
    .params("component?: id (default: every component) → {findings: [{kind, object: {kind: plane|frame|datum|dimension|bend_note, id}, plane?, component, why, fix}], counts: [{kind, count}], unchecked?: [{rule, object, plane, component, why}]}: what makes the model annotations wrong, in plane order (on each plane: the plane, its dimensions, datums, frames), then the bend notes. kind is one of a closed list: lost, ambiguous, suppressed, failed, unmeasurable (a plane, frame, datum, plane dimension or bend note whose reference isn't found as one thing, depends on a suppressed or failed feature, or can't be worked out yet; a plane's dimensions, frames and datums are not listed again for their plane's status), missing_datum (a frame naming a datum letter no datum feature of its component has), invalid_frame (a frame whose grammar its component's standard or its pick refuses), duplicate_datum (a datum feature whose letters another of its component has too), other_component (a frame or datum feature on a face or edge of a body of another component than its plane's), not_a_size (a frame or datum feature on a plane dimension that measures no feature of size: one end at the centre of a circle or arc, a pattern's spacing, a length along an arc, or two faces that face the same way), shape_mismatch (a form tolerance on a shape it is not the form of, such as flatness on a hole's wall), self_datum (a frame naming its own feature as a datum), angle_mismatch (parallelism or perpendicularity whose first datum with a direction isn't at 0° or 90° to its feature), no_datum_axis (a runout with no datum that gives an axis), zone_shape (a diameter zone on the distance between two flat faces). The last five are read off the exact model and are the rules annotation.choices {plane, controls} answers by; unchecked lists each frame they couldn't judge (a free-form face, a datum not found) and why. fix says what fixes it and with which command. Lost records are kept, never deleted. Read-only: the same design always gives the same answer.")];

fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let request: CheckParams = crate::schema::read(CHECK, p)?;
    let wanted = |component: u64| request.component.is_none_or(|c| c == component);
    let gdt = s.doc.annotations.findings(&s.doc.units);
    let mut findings = Vec::new();
    let mut unchecked = Vec::new();
    // Each component's datum features on the model, read once.
    let mut datums = BTreeMap::new();
    for plane in s.doc.annotations.planes.iter().filter(|p| wanted(p.component)) {
        if let Some(finding) = plane_finding(s, plane) {
            // What is on a plane that isn't found reads as its plane does: listed once, for the plane.
            findings.push(finding);
            continue;
        }
        let on = on_plane(s, plane, &plane_now(s, plane), &gdt, &mut datums);
        findings.extend(on.0);
        unchecked.extend(on.1);
    }
    for note in s.doc.bend_notes.iter().filter(|n| wanted(n.component)) {
        let status = s.doc.bend_note_shown(&s.model, note).err().unwrap_or(Status::Ok);
        if let Some((kind, why)) = kind_of(status, "its bend") {
            findings.push(CheckFinding {
                kind,
                object: CheckedRecord { kind: "bend_note".into(), id: serde_json::json!(note.id) },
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
    serde_json::to_value(CheckResult { findings, counts, unchecked }).map_err(EngineError::from)
}

/// A finding on record `id` of kind `record` on `plane`.
fn finding(plane: &AnnotationPlane, kind: CheckKind, record: &str, id: Value, why: String, fix: String) -> CheckFinding {
    CheckFinding { kind, object: CheckedRecord { kind: record.into(), id }, plane: Some(plane.id), component: plane.component, why, fix }
}

/// What is wrong with annotation plane `plane` itself: what it lies on isn't found.
pub(super) fn plane_finding(s: &Session, plane: &AnnotationPlane) -> Option<CheckFinding> {
    let (kind, why) = kind_of(s.doc.annotation_plane_status(&s.model, plane), "what the plane lies on")?;
    Some(finding(plane, kind, "plane", plane.id.into(), why, status_fix(kind, "plane")))
}

/// What is wrong with the dimensions, datum features and frames on `plane` (`now`, as [`plane_now`]
/// finds it), in that order, and what the rules couldn't judge. `gdt` is the design's grammar
/// findings; `known` keeps each component's datum features on the model, read once.
pub(super) fn on_plane(
    s: &Session,
    plane: &AnnotationPlane,
    now: &PlaneNow,
    gdt: &[Attention],
    known: &mut BTreeMap<u64, Vec<Datum>>,
) -> (Vec<CheckFinding>, Vec<UncheckedResult>) {
    let mut findings = Vec::new();
    let mut unchecked = Vec::new();
    let on = |kind: CheckKind, record: &str, id: Value, why: String, fix: String| finding(plane, kind, record, id, why, fix);
    for id in &now.lost {
        if let Some((kind, why)) = kind_of(now.status(id), "the dimension") {
            findings.push(on(kind, "dimension", id.clone().into(), why, status_fix(kind, "dimension")));
        }
    }
    for datum in &plane.datums {
        let mut found = reference_findings(s, plane, now, &datum.controls, "datum");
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
        let mut found = reference_findings(s, plane, now, &frame.controls, "frame");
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
        // Whether it fits what it is on is asked of a frame that is found and that its standard
        // can write.
        if found.iter().all(|(kind, ..)| matches!(kind, CheckKind::MissingDatum | CheckKind::OtherComponent)) {
            let known = known.entry(plane.component).or_insert_with(|| datums_of(s, plane.component));
            let asked = Asked {
                characteristic: frame.characteristic,
                zone: frame.zone.shape,
                on: &element(s, plane, now, &frame.controls),
                datums: &named(known, frame.datums.iter().map(|d| d.identifier.as_str())),
                named: true,
            };
            let verdict = judge(RULES, standard_of(s, plane.component), &asked);
            if found.is_empty() {
                unchecked.extend(verdict.unchecked.into_iter().map(|(rule, why)| UncheckedResult {
                    rule,
                    object: CheckedRecord { kind: "frame".into(), id: frame.id.into() },
                    plane: plane.id,
                    component: plane.component,
                    why,
                }));
            }
            found.extend(verdict.mismatches.into_iter().map(|(kind, why)| (kind, why, fix(kind))));
        }
        findings.extend(found.into_iter().map(|(kind, why, fix)| on(kind, "frame", frame.id.into(), why, fix)));
    }
    (findings, unchecked)
}

/// The finding a status makes, and why, when it is not ok. `what` names what the record depends on.
pub(super) fn kind_of(status: Status, what: &str) -> Option<(CheckKind, String)> {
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

/// The findings of what `controls` names on `plane` (`now`, as [`plane_now`] finds it), for a
/// record of kind `record` (`frame` or `datum`): its reference's status, a face or edge of a body
/// of another component, and a dimension that measures no feature of size.
fn reference_findings(
    s: &Session,
    plane: &AnnotationPlane,
    now: &PlaneNow,
    controls: &ModelControls,
    record: &str,
) -> Vec<(CheckKind, String, String)> {
    let mut out = Vec::new();
    if let Some((kind, why)) = kind_of(reference_status(s, plane, now, controls), "its reference") {
        out.push((kind, why, status_fix(kind, record)));
    } else if let ModelControls::Dimension { constraint } = controls
        && let Some(why) = not_a_size(s, plane, now, constraint)
    {
        out.push((
            CheckKind::NotASize,
            why,
            format!(
                "put it on a diameter, or on the distance between two faces that face each other, with annotation.{record}.edit {{{record}, set: {{controls}}}}, or on the face itself"
            ),
        ));
    }
    if let Some((body, owner)) = other_component(s, plane, controls) {
        out.push((
            CheckKind::OtherComponent,
            format!("body `{body}` belongs to component {owner}, and its plane to component {}", plane.component),
            format!(
                "pick a face or edge of component {} with annotation.{record}.edit {{{record}, set: {{controls}}}}, or add it again on a plane of component {owner}",
                plane.component
            ),
        ));
    }
    out
}

/// The body whose face or edge `controls` names, and its component, when that is another than
/// `plane`'s.
pub(super) fn other_component<'a>(s: &Session, plane: &AnnotationPlane, controls: &'a ModelControls) -> Option<(&'a str, u64)> {
    let (body, feature) = match controls {
        ModelControls::Face { face, .. } if face.path.is_empty() => (&face.body, face.origin_feature),
        ModelControls::Edge { edge, .. } if edge.path.is_empty() => (&edge.body, edge.origin_feature),
        _ => return None,
    };
    let owner = s.doc.body_component(body, feature);
    (owner != plane.component).then_some((body.as_str(), owner))
}

/// The links to the model that the two ends of a distance are projected from, by the sketch point or
/// curve each measures to; a line's length has its one link twice. `None` for another dimension, or
/// one with an end that isn't projected.
pub(super) fn linked_ends<'a>(sketch: &'a Sketch, kind: &ConstraintKind) -> Option<[&'a str; 2]> {
    let point = |i: usize| sketch.points.get(i).and_then(|p| p.link.as_deref());
    let curve = |i: usize| sketch.curves.get(i).and_then(|c| c.link.as_deref());
    let [a, b] = match *kind {
        ConstraintKind::Distance { p, q, .. } | ConstraintKind::DistanceX { p, q, .. } | ConstraintKind::DistanceY { p, q, .. } => {
            [point(p), point(q)]
        }
        ConstraintKind::PointLineDistance { p, l, .. } => [point(p), curve(l)],
        ConstraintKind::Length { l, .. } => [curve(l), curve(l)],
        _ => return None,
    };
    Some([a?, b?])
}

/// Why plane dimension `constraint` measures no feature of size, when that can be told: one end at
/// the centre of a circle or arc (a location), a pattern's spacing, a length along an arc, or a
/// distance between two faces that face the same way (a step). A diameter or radius is a size, and
/// so is a distance between two faces that face each other, inside or outside the material. A
/// distance that doesn't run between two model edges, faces or corners tells nothing, and nothing
/// is listed.
pub(super) fn not_a_size(s: &Session, plane: &AnnotationPlane, now: &PlaneNow, constraint: &str) -> Option<String> {
    use solidcraft_geom::{PlaneGeom, Vec2Geom};
    use solidcraft_sketch::{CurveKind, DimFrame, LinkSource};
    let sketch = &now.sketch;
    let c = sketch.constraints.iter().find(|c| c.id == constraint)?;
    let centre = |p: &usize| {
        sketch.curves.iter().any(
            |cu| matches!(cu.kind, CurveKind::Circle { c: at, .. } | CurveKind::Arc { c: at, .. } | CurveKind::Ellipse { c: at, .. } if at == *p),
        )
    };
    let (points, _) = c.kind.indices();
    match c.kind {
        ConstraintKind::Radius { .. } | ConstraintKind::Diameter { .. } | ConstraintKind::LinearDiameter { .. } => return None,
        ConstraintKind::PatternSpacing { .. } => return Some("it measures a pattern's spacing, a location and not a size".into()),
        ConstraintKind::ArcLength { .. } => return Some("it measures a length along an arc, not a size".into()),
        _ if points.iter().any(centre) => {
            return Some("one of its ends is the centre of a circle or arc: it locates that centre, and a location is not a size".into());
        }
        _ => {}
    }
    let [a, b] = linked_ends(sketch, &c.kind)?;
    if a == b {
        return None;
    }
    let DimFrame::Linear { dir, .. } = solidcraft_sketch::dim_frame(sketch, &c.kind)? else { return None };
    let st = s.model.state();
    let frame = s.doc.annotation_plane_frame(&s.doc.evaluation_values(), &st, plane).ok()?;
    let (along, across, side) = (frame.dir_to_world(dir), frame.normal(), frame.dir_to_world(dir.perp()));
    // A step a thousandth of the size, within reason: past the end along the dimension, and a
    // step either way across and beside it, for an end on an edge or a corner.
    let step = c.kind.value().map_or(1e-3, |v| (v.abs() * 1e-3).clamp(1e-4, 0.05));
    // Which way along the dimension the material lies from the model point link `id` projects:
    // Some(true) ahead only, Some(false) behind only, None when that can't be told.
    let material_ahead = |id: &str| {
        let link = sketch.links.iter().find(|l| l.id == id)?;
        let (LinkSource::Edge { body, at } | LinkSource::Face { body, at } | LinkSource::Vertex { body, at }) = &link.source else { return None };
        let b = st.body(body)?;
        // A probe the kernel can't classify leaves the end untold.
        let inside = |p| b.body.classify_point(p).ok().map(|class| class == solidcraft_kernel::PointClass::Inside);
        let (mut ahead, mut behind) = (false, false);
        for depth in [-step, 0.0, step] {
            for beside in [-step, 0.0, step] {
                let near = *at + across * depth + side * beside;
                ahead |= inside(near + along * step)?;
                behind |= inside(near - along * step)?;
            }
        }
        (ahead != behind).then_some(ahead)
    };
    (material_ahead(a)? == material_ahead(b)?)
        .then(|| "its two ends are on faces that face the same way, as a step's are: it measures a location, not a size".into())
}

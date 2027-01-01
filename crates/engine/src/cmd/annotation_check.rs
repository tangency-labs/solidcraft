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

use cad_geom::affine::{PARALLEL_ANGLE, directions_parallel};
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::annotations::general::Covers;
use solidcraft_doc::annotations::{AnnotationPlane, ModelControls, PlaneSource, annotated_face};
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::drawing::gdt::Attention;
use solidcraft_doc::model_ref::ModelFace;
use solidcraft_doc::{Document, ModelState};
use solidcraft_geom::PlaneGeom;
use solidcraft_sketch::{ConstraintKind, Sketch};

use super::CommandSpec;
use super::annotation::{PlaneNow, plane_now, reference_status, standard_of};
use super::annotation_coverage::{COMPARE, Recorder, checked, compare};
use super::annotation_rules::{Answer, Asked, Datum, End, RULES, datums_of, element, faces_between, fix, judge_recording, named, shown_on, span};
use crate::schema::annotation::{
    CheckCount, CheckFinding, CheckKind, CheckParams, CheckResult, CheckedRecord, CompareChecks, CoverageDiff, UncheckedResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CHECK: &str = "annotation.check";
const CONTRACT: TypedContract<CheckParams> = TypedContract::new();
const COMPARE_CONTRACT: TypedContract<CompareChecks> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CHECK, "Check Annotations", crate::checked!("annotation.check", check))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<CheckResult>)
    .params("component?: id (default: every component), coverage?: bool (default: false) → {coverage?: report for annotation.check.compare, findings: [{kind, object: {kind: plane|frame|datum|dimension|general|bend_note, id}, plane?, component, why, fix, affects?}], counts: [{kind, count}], unchecked?: [{rule, object, plane, component, why}]}: what makes the model annotations wrong, in plane order (on each plane: the plane, its dimensions, datums, frames), then the dimensions of ordinary sketches that have a tolerance or are exact (sketch: the sketch's id, in place of plane), then the general tolerances, each with the dimensions it leaves without one, then the bend notes. kind is one of a closed list: lost, ambiguous, suppressed, failed, unmeasurable (a plane, frame, datum, dimension or bend note whose reference isn't found as one thing, depends on a suppressed or failed feature, or can't be worked out yet; a plane's dimensions, frames and datums are not listed again for their plane's status), missing_datum (a frame naming a datum letter no datum feature of its component has), invalid_frame (a frame whose grammar its component's standard or its pick refuses), duplicate_datum (a datum feature whose letters another of its component has too), other_component (a frame or datum feature on a face or edge of a body of another component than its plane's), not_a_size (a frame or datum feature on a plane dimension that measures no feature of size: one end at the centre of a circle or arc, a pattern's spacing, a length along an arc, or two faces that face the same way), turned_part (a plane with dimensions that an older version put on a face of a part standing turned: they can measure wrong lengths until the plane and its dimensions are made again), shape_mismatch (a form tolerance on a shape it is not the form of, such as flatness on a hole's wall), self_datum (a frame naming its own feature as a datum), angle_mismatch (parallelism or perpendicularity whose first datum with a direction isn't at 0° or 90° to its feature), no_datum_axis (a runout with no datum that gives an axis), zone_shape (a diameter zone on the distance between two flat faces), and only for a component with a general tolerance: no_tolerance (a dimension without a tolerance of its own that the general one gives none, such as a distance), tolerance_conflict (two dimensions of one feature with different tolerances). A general tolerance itself can have missing_datum and invalid_frame, and affects says which faces that is about. shape_mismatch to zone_shape are read off the exact model and are the rules annotation.choices {plane, controls} answers by; unchecked lists each frame they couldn't judge (a free-form face, a datum not found), and each dimension the model doesn't tell to be a size or a distance, and why. fix says what fixes it and with which command. Lost records are kept, never deleted. Read-only: the same design always gives the same answer."),
    CommandSpec::new(COMPARE, "Compare Annotation Checks", crate::checked!("annotation.check.compare", compare))
        .icon("inspect").noundo().read_only().doc_only().contract(&COMPARE_CONTRACT).output(output_schema_for::<CoverageDiff>)
        .params("before, after: two saved coverage objects from annotation.check → {incompatible, lost_coverage, newly_evaluated, changed_findings, unknown}. Compares only the reports. Missing baseline rows are unknown. No standards certification is implied."),
];

fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let request: CheckParams = crate::schema::read(CHECK, p)?;
    let mut report = request.coverage.then(Recorder::default);
    let wanted = |component: u64| request.component.is_none_or(|c| c == component);
    let annotations = &s.doc.annotations;
    let gdt = annotations.findings(&s.doc.units);
    let mut findings = Vec::new();
    let mut unchecked = Vec::new();
    // Each component's datum features on the model, read once.
    let mut datums = BTreeMap::new();
    for plane in annotations.planes.iter().filter(|p| wanted(p.component)) {
        let issue = plane_finding(s, plane);
        if let Some(r) = &mut report {
            r.plane(s, plane, issue.as_ref().map(|f| f.kind))?;
        }
        if let Some(finding) = issue {
            // What is on a plane that isn't found reads as its plane does: listed once, for the plane.
            findings.push(finding);
            continue;
        }
        let on = on_plane(s, plane, &plane_now(s, plane), &gdt, &mut datums, report.as_mut())?;
        findings.extend(on.0);
        unchecked.extend(on.1);
    }
    findings.extend(super::annotation_sketch::findings(s, request.component, report.as_mut())?);
    let general = super::annotation_general::findings(s, request.component, report.as_mut())?;
    findings.extend(general.0);
    unchecked.extend(general.1);
    for note in s.doc.bend_notes.iter().filter(|n| wanted(n.component)) {
        let status = s.doc.bend_note_shown(&s.model, note).err().unwrap_or(Status::Ok);
        let issue = kind_of(status, "its bend");
        if let Some(r) = &mut report {
            r.bend(s, note, issue.as_ref().map(|f| f.0))?;
        }
        if let Some((kind, why)) = issue {
            findings.push(CheckFinding {
                kind,
                object: CheckedRecord { kind: "bend_note".into(), id: serde_json::json!(note.id) },
                plane: note.plane,
                sketch: None,
                component: note.component,
                why,
                fix: status_fix(kind, "bend_note"),
                affects: None,
            });
        }
    }
    let counts = CheckKind::ALL
        .iter()
        .map(|&kind| CheckCount { kind, count: findings.iter().filter(|f| f.kind == kind).count() })
        .filter(|count| count.count > 0)
        .collect();
    let coverage = report.map(|r| r.finish(s, request.component)).transpose()?;
    serde_json::to_value(CheckResult { findings, counts, unchecked, coverage }).map_err(EngineError::from)
}

/// Whether `plane`, on a face, was saved by a version that didn't keep where its part stood (#43408), and that part is
/// known to have stood turned: the saved plane lies as the face does in the design, and not as it does in the part, where
/// the plane's dimensions are projected. A part turned about the face's normal can't be told: both lie alike. Nor can one
/// turned again since: a plane that lies as the face does in neither can also be on a face that an edit has tilted, and
/// a dimension along such a face is right.
pub(super) fn measures_askew(doc: &Document, state: &ModelState, plane: &AnnotationPlane) -> Option<bool> {
    lies_as_saved(doc, state, plane).map(LiesAsSaved::measures_askew)
}

/// In which frames a plane saved on a face still lies as the face does: the design's, and its part's.
#[derive(Clone, Copy)]
pub(super) struct LiesAsSaved {
    pub in_design: bool,
    pub in_part: bool,
}

impl LiesAsSaved {
    fn measures_askew(self) -> bool {
        self.in_design && !self.in_part
    }
}

/// None for a plane that isn't on a face or was saved with where its part stood, and when it can't be worked out.
fn lies_as_saved(doc: &Document, state: &ModelState, plane: &AnnotationPlane) -> Option<LiesAsSaved> {
    let PlaneSource::Face { face, plane: saved, .. } = &plane.on else { return None };
    if plane.sketch.plane_placement.is_some() {
        return None;
    }
    let body = state.bodies.iter().find(|b| b.name == face.body && b.feature == face.origin_feature)?;
    let normal = body.body.planar_face(annotated_face(body, &face.name)?)?.normal();
    let in_design = solidcraft_doc::apply_vector(&doc.body_frame_at(body, &face.path).ok()?, normal);
    let into_part = solidcraft_doc::mat_inverse(&doc.annotated_part_placement(plane.component, face).ok()?)?;
    let in_part = solidcraft_doc::apply_vector(&into_part, in_design);
    let as_saved = |way: Vec3| directions_parallel(saved.normal().into(), way.into(), PARALLEL_ANGLE);
    Some(LiesAsSaved { in_design: as_saved(in_design), in_part: as_saved(in_part) })
}

/// A finding on record `id` of kind `record` on `plane`.
fn finding(plane: &AnnotationPlane, kind: CheckKind, record: &str, id: Value, why: String, fix: String) -> CheckFinding {
    CheckFinding {
        kind,
        object: CheckedRecord { kind: record.into(), id },
        plane: Some(plane.id),
        sketch: None,
        component: plane.component,
        why,
        fix,
        affects: None,
    }
}

/// What is wrong with annotation plane `plane` itself: what it lies on isn't found.
pub(super) fn plane_finding(s: &Session, plane: &AnnotationPlane) -> Option<CheckFinding> {
    let (kind, why) = kind_of(s.doc.annotation_plane_status(&s.model, plane), "what the plane lies on")?;
    Some(finding(plane, kind, "plane", plane.id.into(), why, status_fix(kind, "plane")))
}

/// What is wrong with what is on `plane` (`now`, as [`plane_now`] finds it): that its dimensions
/// measure a part as it stood before it was turned (a finding on the plane), then the dimensions, datum
/// features and frames, in that order, and what the rules couldn't judge. `gdt` is the design's grammar
/// findings; `known` keeps each component's datum features on the model, read once; `report` takes
/// each check asked, and only it can fail.
pub(super) fn on_plane(
    s: &Session,
    plane: &AnnotationPlane,
    now: &PlaneNow,
    gdt: &[Attention],
    known: &mut BTreeMap<u64, Vec<Datum>>,
    mut report: Option<&mut Recorder>,
) -> Result<(Vec<CheckFinding>, Vec<UncheckedResult>)> {
    let mut findings = Vec::new();
    let mut unchecked = Vec::new();
    let on = |kind: CheckKind, record: &str, id: Value, why: String, fix: String| finding(plane, kind, record, id, why, fix);
    let has_dimensions = plane.sketch.constraints.iter().any(|c| c.kind.is_dimension());
    let lies = if has_dimensions { lies_as_saved(&s.doc, &s.model.state(), plane) } else { None };
    if let Some(r) = &mut report {
        r.turned_part(s, plane, has_dimensions, lies)?;
    }
    if lies.is_some_and(LiesAsSaved::measures_askew) {
        let why = "an older version put it on a face of a part that stood turned: its dimensions measure the face as if seen from another side, so their lengths can be wrong";
        let fix =
            "add a plane on the face again with annotation.plane.add and the dimensions on it, then delete this one with annotation.plane.delete";
        findings.push(on(CheckKind::TurnedPart, "plane", plane.id.into(), why.into(), fix.into()));
    }
    for c in plane.sketch.constraints.iter().filter(|c| c.kind.is_dimension()) {
        let issue = kind_of(now.status(&c.id), "the dimension");
        if let Some(r) = &mut report {
            r.dimension(s, plane.component, Some(plane.id), None, &c.id, checked(issue.as_ref().map(|f| f.0))?)?;
        }
        if let Some((kind, why)) = issue {
            findings.push(on(kind, "dimension", c.id.clone().into(), why, status_fix(kind, "dimension")));
        }
    }
    for datum in &plane.datums {
        let mut checks = reference_findings(s, plane, now, &datum.controls, "datum");
        checks.issues.extend(gdt.iter().filter_map(|f| match f {
            Attention::DuplicateDatum { datum: id, letters } if *id == datum.id => Some((
                CheckKind::DuplicateDatum,
                format!("another datum feature of component {} is lettered {letters} too", plane.component),
                "letter one of them differently with annotation.datum.edit {datum, set: {letters}}".to_owned(),
            )),
            _ => None,
        }));
        if let Some(r) = &mut report {
            r.controls(s, plane, "datum", datum.id, &datum.controls, Some(&checks))?;
        }
        findings.extend(checks.issues.into_iter().map(|(kind, why, fix)| on(kind, "datum", datum.id.into(), why, fix)));
    }
    for frame in &plane.frames {
        let mut checks = reference_findings(s, plane, now, &frame.controls, "frame");
        checks.names_datum = !frame.datums.is_empty();
        checks.issues.extend(gdt.iter().filter_map(|f| match f {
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
        if checks.issues.iter().all(|(kind, ..)| matches!(kind, CheckKind::MissingDatum | CheckKind::OtherComponent)) {
            let known = known.entry(plane.component).or_insert_with(|| datums_of(s, plane.component));
            let asked = Asked {
                characteristic: frame.characteristic,
                zone: frame.zone.shape,
                on: &element(s, plane, now, &frame.controls),
                datums: &named(known, frame.datums.iter().map(|d| d.identifier.as_str())),
                named: true,
            };
            let verdict = judge_recording(RULES, standard_of(s, plane.component), &asked, |rule, answer| {
                if let Some(r) = &mut report {
                    r.observe(rule, answer);
                }
            });
            if checks.issues.is_empty() {
                unchecked.extend(verdict.unchecked.into_iter().map(|(rule, why)| UncheckedResult {
                    rule,
                    object: CheckedRecord { kind: "frame".into(), id: frame.id.into() },
                    plane: plane.id,
                    component: plane.component,
                    why,
                }));
            }
            checks.issues.extend(verdict.mismatches.into_iter().map(|(kind, why)| (kind, why, fix(kind))));
        }
        if let Some(r) = &mut report {
            r.controls(s, plane, "frame", frame.id, &frame.controls, Some(&checks))?;
        }
        findings.extend(checks.issues.into_iter().map(|(kind, why, fix)| on(kind, "frame", frame.id.into(), why, fix)));
    }
    Ok((findings, unchecked))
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
pub(super) fn status_fix(kind: CheckKind, record: &str) -> String {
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

#[derive(Default)]
pub(super) struct Checks {
    pub issues: Vec<(CheckKind, String, String)>,
    pub size_known: bool,
    pub names_datum: bool,
}

/// The findings of what `controls` names on `plane` (`now`, as [`plane_now`] finds it), for a
/// record of kind `record` (`frame` or `datum`): its reference's status, a face or edge of a body
/// of another component, and a dimension that measures no feature of size.
fn reference_findings(s: &Session, plane: &AnnotationPlane, now: &PlaneNow, controls: &ModelControls, record: &str) -> Checks {
    let mut checks = Checks::default();
    if let Some((kind, why)) = kind_of(reference_status(s, plane, || now, controls), "its reference") {
        checks.issues.push((kind, why, status_fix(kind, record)));
    } else if let ModelControls::Dimension { constraint } = controls {
        let answer = size_answer(s, plane, now, constraint);
        checks.size_known = answer.is_some();
        if let Some(Answer::Mismatch(why)) = answer {
            checks.issues.push((
                CheckKind::NotASize,
                why,
                format!(
                    "put it on a diameter, or on the distance between two faces that face each other, with annotation.{record}.edit {{{record}, set: {{controls}}}}, or on the face itself"
                ),
            ));
        }
    }
    if let Some((body, owner)) = other_component(s, plane, controls) {
        checks.issues.push((
            CheckKind::OtherComponent,
            format!("body `{body}` belongs to component {owner}, and its plane to component {}", plane.component),
            format!(
                "pick a face or edge of component {} with annotation.{record}.edit {{{record}, set: {{controls}}}}, or add it again on a plane of component {owner}",
                plane.component
            ),
        ));
    }
    checks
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

/// Whether dimension `kind` of `sketch` is taken from the centre of a circle, an arc or an ellipse.
pub(super) fn from_a_centre(sketch: &Sketch, kind: &ConstraintKind) -> bool {
    use solidcraft_sketch::CurveKind;
    let centre = |p: &usize| {
        sketch.curves.iter().any(
            |cu| matches!(cu.kind, CurveKind::Circle { c: at, .. } | CurveKind::Arc { c: at, .. } | CurveKind::Ellipse { c: at, .. } if at == *p),
        )
    };
    let (points, _) = kind.indices();
    points.iter().any(centre)
}

/// Why plane dimension `constraint` measures no feature of size, when that can be told: one end at
/// the centre of a circle or arc (a location), a pattern's spacing, a length along an arc, or a
/// distance between two faces that face the same way (a step). A diameter or radius is a size, and
/// so is a distance between two faces that face each other, inside or outside the material. A
/// distance that doesn't run between two model edges, faces or corners tells nothing, and nothing
/// is listed.
pub(super) fn not_a_size(s: &Session, plane: &AnnotationPlane, now: &PlaneNow, constraint: &str) -> Option<String> {
    match size_answer(s, plane, now, constraint) {
        Some(Answer::Mismatch(why)) => Some(why),
        _ => None,
    }
}

/// What dimension `constraint` of `plane` counts as for a general tolerance: an angle, a size, or a
/// distance, which is any other length. None for a length the model doesn't tell to be either. One
/// taken along a single edge is a size where flat faces square to it that face opposite ways end it,
/// as a block's width does.
pub(super) fn counts_as(s: &Session, plane: &AnnotationPlane, now: &PlaneNow, constraint: &str) -> Option<Covers> {
    let c = now.sketch.constraints.iter().find(|c| c.id == constraint)?;
    if c.kind.is_angle() {
        return Some(Covers::Angles);
    }
    let size = match size_answer(s, plane, now, constraint) {
        Some(answer) => matches!(answer, Answer::Fits),
        None => {
            let [one, other] = faces_between(s, plane, now, constraint)?;
            face_opposite_ways(s, &one, &other)?
        }
    };
    Some(if size { Covers::Sizes } else { Covers::Distances })
}

/// Whether the flat faces `one`, at one end of a length, and `other`, at its other end, face opposite
/// ways, as the two sides of a width do and those of a step don't. They are square to the length. None
/// where a face isn't found or those at one end face both ways.
pub(super) fn face_opposite_ways(s: &Session, one: &[ModelFace], other: &[ModelFace]) -> Option<bool> {
    let asked: Vec<(&ModelFace, Vec3)> = one.iter().chain(other).map(|face| (face, Vec3::ZERO)).collect();
    let normals: Vec<Vec3> = s.doc.points_on_faces(&s.model, &asked).into_iter().map(|end| end?.normal).collect::<Option<_>>()?;
    let (one, other) = normals.split_at_checked(one.len())?;
    let (first, second) = (one.first()?, other.first()?);
    let same = |a: &Vec3, b: &Vec3| solidcraft_kernel::direction_cosine((*a).into(), (*b).into()).map(|cosine| cosine > 0.0);
    let agree = one.iter().map(|n| same(first, n)).chain(other.iter().map(|n| same(second, n))).all(|same| same == Some(true));
    if agree { same(first, second).map(|same| !same) } else { None }
}

/// None when the geometry does not tell us. Keep that distinct from a proven size.
fn size_answer(s: &Session, plane: &AnnotationPlane, now: &PlaneNow, constraint: &str) -> Option<Answer> {
    let sketch = &now.sketch;
    let c = sketch.constraints.iter().find(|c| c.id == constraint)?;
    match c.kind {
        ConstraintKind::Radius { .. } | ConstraintKind::Diameter { .. } | ConstraintKind::LinearDiameter { .. } => return Some(Answer::Fits),
        ConstraintKind::PatternSpacing { .. } => return Some(Answer::Mismatch("it measures a pattern's spacing, a location and not a size".into())),
        ConstraintKind::ArcLength { .. } => return Some(Answer::Mismatch("it measures a length along an arc, not a size".into())),
        _ if from_a_centre(sketch, &c.kind) => {
            return Some(Answer::Mismatch(
                "one of its ends is the centre of a circle or arc: it locates that centre, and a location is not a size".into(),
            ));
        }
        _ => {}
    }
    let st = s.model.state();
    let (shown, frame) = shown_on(s, plane)?;
    let span = span(s, &shown, plane, sketch, &c.kind, &frame)?;
    if span.one_edge {
        return None;
    }
    // A step a thousandth of the size, within reason: past the end along the dimension, and a
    // step either way across and beside it, for an end on an edge or a corner.
    let step = c.kind.value().map_or(1e-3, |v| (v.abs() * 1e-3).clamp(1e-4, 0.05));
    // Which way along the dimension the material lies from the model point `end` is, looked at in the
    // body's own place: Some(true) ahead only, Some(false) behind only, None when that can't be told.
    let material_ahead = |end: &End<'_>| {
        let b = st.body(end.body)?;
        let [along, across, side] = [span.along, span.through, span.beside].map(|way| solidcraft_doc::apply_vector(&end.own, way));
        // A probe the kernel can't classify leaves the end untold.
        let inside = |p| b.body.classify_point(p).ok().map(|class| class == solidcraft_kernel::PointClass::Inside);
        let (mut ahead, mut behind) = (false, false);
        for depth in [-step, 0.0, step] {
            for beside in [-step, 0.0, step] {
                let near = end.at + across * depth + side * beside;
                ahead |= inside(near + along * step)?;
                behind |= inside(near - along * step)?;
            }
        }
        (ahead != behind).then_some(ahead)
    };
    let [a, b] = &span.ends;
    Some(if material_ahead(a)? == material_ahead(b)? {
        Answer::Mismatch("its two ends are on faces that face the same way, as a step's are: it measures a location, not a size".into())
    } else {
        Answer::Fits
    })
}

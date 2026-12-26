//! `annotation.rebind` (#36556): what would change if one end of a dimension on an annotation plane went
//! on another face or edge. The face it was on is gone, or a step cut it in pieces, and deleting the
//! dimension would take its fit, its tolerances and its datums with it.
//!
//! This is the first step of it: only a preview, so nothing is saved. It makes the plane's sketch as it
//! would be saved, in a copy, and reads that as [`super::annotation::plane_now`] reads any plane. What it
//! says of the dimension before and after is therefore what `annotation.query` and `annotation.check`
//! say, not a second working out.
//!
//! No face is ever chosen here. `to` is what the caller picks, and without it the faces that could take
//! the end are listed, each with its reason, also when there is only one. Whether one could is told by
//! the exact surfaces, edges and placements, never by how near a mesh lies.

use std::borrow::Cow;
use std::collections::BTreeMap;

use cad_geom::affine::{PARALLEL_ANGLE, directions_parallel, on_body_tolerance};
use cad_geom::loop_lines::parallel;
use cad_geom::sketch::apart_along;
use serde_json::{Value, json};
use solidcraft_doc::Document;
use solidcraft_doc::annotations::{AnnotationId, AnnotationPlane, ModelControls, features_named};
use solidcraft_doc::drawing::dimension::{EdgePick, MAX_CANDIDATES, ModelEdge, ModelFace, Reference, ReferenceShape};
use solidcraft_doc::drawing::gdt::{AxisPick, Controls};
use solidcraft_doc::persistent_name::{EdgeName, FaceName, Suffix, same_edge};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::{Plane, Vec2, Vec3};
use solidcraft_kernel::{EdgeCurveKind, FaceSurface};
use solidcraft_sketch::{Constraint, ConstraintKind, CurveKind, DimensionTolerance, LinkKind, Sketch};

use super::CommandSpec;
use super::annotation::{PlaneNow, TakenFrom, body_maker, plane_now, standard_of, taken_from};
use super::annotation_check::{kind_of, plane_finding};
use super::annotation_query::{Findings, Host, Record, Row, body_component, made_by, measured, read_now, standing};
use super::annotation_rules::{Shape, element, is_square, shape_noun, shown_on, way};
use super::sketch::line_pts;
use super::sketch_project::{owner_frame, project_ref};
use crate::params::bad;
use crate::schema::annotation::{CheckKind, KindParam, ReferenceResult};
use crate::schema::annotation_query::{OnParam, StatusWord, TargetResult};
use crate::schema::annotation_rebind::{
    CandidateFace, CandidateReason, Derived, DerivedFeature, DrawingRecord, DrawingUse, FindingAfter, NewTarget, Reading, RebindParams, RebindResult,
    Use, ViewUse,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const REBIND: &str = "annotation.rebind";
const CONTRACT: TypedContract<RebindParams> = TypedContract::new();
/// The most faces that are tried for the list of candidates: each one is projected into a copy of the
/// plane's sketch.
const MAX_TRIED: usize = 64;
/// The most edges of one face that are tried as the one the end is measured to.
const MAX_EDGES_TRIED: usize = 32;
/// How long a given name may be, times the `|` in it: looking an edge up by name reads the name once
/// for each of them on every body, and an edge between two faces has only a few.
const MAX_NAME_READ: usize = 1 << 20;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(REBIND, "Repair Annotation Reference", crate::checked!("annotation.rebind", rebind))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<RebindResult>)
    .params("id: a dimension's id from annotation.query (dimension/4/k1); was: the persistent name of the face, edge or corner its end is on, from targets there; was_body?, was_path?: where two ends have that name; to?: {face: a face} | {edge: an edge} | {name: a persistent name, body?, path?}; dry_run: true → {was, to?, before, after?, findings?, uses, views, drawings?, candidates, notes?}: what would change if that end went on another face or edge. before and after have the text, status, nominal, upper, lower, unit and fit annotation.query gives, and derived, the axis or median plane a tolerance on it controls; findings, what annotation.check would say afterwards; uses, the datums and tolerances on it and those that name one of these datums; views, the annotation planes that show them; drawings, what drawings have on the same face or edge, which this never changes; candidates, the faces that could take the end, the likeliest first, each with reason (same_face, same_place, same_step, same_kind), why and the nominal it would give. None is ever chosen, also when there is only one: pick one and give it as to. Refused: a was the dimension isn't on (it changed since it was read), a to of another kind, direction or part (a flat face for a hole), a boss for a hole, and an end whose step is suppressed or failed, as it comes back with the step. Only a preview so far: without dry_run: true it is refused. Read-only.")];

fn rebind(s: &mut Session, p: &Value) -> Result<Value> {
    let request: RebindParams = crate::schema::read(REBIND, p)?;
    if !request.dry_run {
        return Err(bad(REBIND, "saving is not supported yet: it can only show what would change. Give dry_run: true"));
    }
    let s: &Session = s;
    let (plane, constraint) = dimension(s, &request.id)?;
    if let Some(finding) = plane_finding(s, plane) {
        return Err(bad(REBIND, format!("its annotation plane isn't found: {}. First {}", finding.why, finding.fix)));
    }
    let host = Host { plane, now: plane_now(s, plane) };
    let Some((saved, c)) = host.now.dimension(plane, &constraint) else {
        return Err(bad(REBIND, format!("annotation plane {} has no dimension `{constraint}`", plane.id)));
    };
    let (was, status) = the_end(&host.now, &request, &constraint)?;
    if let Some((kind @ (CheckKind::Suppressed | CheckKind::Failed), why)) = kind_of(status.clone(), "its end") {
        return Err(bad(REBIND, bring_back(s, &was, kind, &why)));
    }
    let end = End::new(s, &host, saved, c, &was, matches!(status, solidcraft_doc::drawing::dimension::Status::Ok))?;

    let mut notes = Vec::new();
    let (mut to, mut after, mut findings) = (None, None, Vec::new());
    if let Some(on) = request.to {
        let target = Target::read(s, on)?;
        let trial = end.takes(&target).map_err(|why| bad(REBIND, format!("`{}` can't take this end: {why}", target.reference.name)))?;
        if target.reference.body != was.body {
            notes.push(format!("it is on body `{}`, and the end was on `{}`", target.reference.body, was.body));
        }
        if end.owner.is_none() {
            notes.push("the step that made the body of the old face is gone, so whether both are on the same part can't be told".to_owned());
        }
        // The plane as it would be saved, read as any plane is.
        let edited = AnnotationPlane { sketch: trial.sketch, ..plane.clone() };
        let then = Host { plane: &edited, now: plane_now(s, &edited) };
        after = reading(s, &then, &constraint);
        findings = findings_on(s, &then, &constraint);
        to = Some(NewTarget {
            made_by: maker(s, &target.reference),
            edge: target.is_face().then(|| edge_result(&trial.edge)),
            reference: target.reference,
        });
    }
    let before = reading(s, &host, &constraint).ok_or_else(|| bad(REBIND, "the dimension can't be read"))?;
    let uses = uses(s, &host, &constraint);
    let (candidates, more_candidates) = end.candidates();
    let gone = kind_of(status, "its end");
    let result = RebindResult {
        dry_run: true,
        id: request.id,
        to,
        before,
        after,
        findings,
        views: views(s, plane, &uses),
        uses,
        drawings: drawings(s, &was),
        candidates,
        more_candidates,
        notes,
        was: TargetResult {
            made_by: maker(s, &was),
            status: gone.as_ref().and_then(|(kind, _)| standing(*kind)).unwrap_or(StatusWord::Ok),
            why: gone.map(|(_, why)| why),
            reference: was,
        },
    };
    serde_json::to_value(result).map_err(EngineError::from)
}

/// The annotation plane and the dimension on it that `id` names.
fn dimension<'a>(s: &'a Session, id: &str) -> Result<(&'a AnnotationPlane, String)> {
    let again = |what: &str, command: &str| {
        Err(bad(REBIND, format!("not supported yet: {what} is no dimension. Pick its face again with {command}, which keeps the rest of it")))
    };
    match AnnotationId::parse(id) {
        Some(AnnotationId::Dimension { plane, constraint }) => {
            let plane = s.doc.annotations.plane(plane).ok_or_else(|| bad(REBIND, format!("no annotation plane {plane}")))?;
            Ok((plane, constraint))
        }
        Some(AnnotationId::Frame(_)) => again("a tolerance", "annotation.frame.edit {frame, set: {controls}}"),
        Some(AnnotationId::Datum(_)) => again("a datum feature", "annotation.datum.edit {datum, set: {controls}}"),
        None => Err(bad(REBIND, "`id` must be a dimension's as annotation.query gives it, such as dimension/4/k1")),
    }
}

/// What `request` calls `was`, one of the faces, edges and corners the dimension is on, and how it stands.
fn the_end(now: &PlaneNow, request: &RebindParams, constraint: &str) -> Result<(ReferenceResult, solidcraft_doc::drawing::dimension::Status)> {
    let on = now.measured(constraint);
    let meant = |r: &ReferenceResult| {
        same_edge(&r.name, &request.was)
            && request.was_body.as_ref().is_none_or(|body| *body == r.body)
            && request.was_path.as_ref().is_none_or(|path| *path == r.path)
    };
    let mut found = on.iter().filter(|(r, _)| meant(r));
    match (found.next(), found.next()) {
        (Some(one), None) => Ok(one.clone()),
        (Some(_), Some(_)) => Err(bad(REBIND, "both ends of the dimension are called that: say which with `was_body` or `was_path`")),
        (None, _) if on.is_empty() => Err(bad(REBIND, "not supported yet: the dimension isn't on a face, an edge or a corner that has a name")),
        (None, _) => {
            let names: Vec<String> = on.iter().map(|(r, _)| format!("`{}`", r.name)).collect();
            Err(bad(REBIND, format!("the dimension isn't on what `was` names, so it changed since it was read. It is on {}", names.join(" and "))))
        }
    }
}

/// What to do about `was`, which is away with a suppressed or a failed step.
fn bring_back(s: &Session, was: &ReferenceResult, kind: CheckKind, why: &str) -> String {
    if kind == CheckKind::Failed {
        return format!("there is nothing to repair: it comes back when the step that failed works again ({why})");
    }
    let mut steps = features_named(&was.name);
    steps.extend(body_maker(s, &was.body));
    let suppressed: Vec<String> = (s.doc.features.iter())
        .filter(|f| f.suppressed && steps.contains(&f.id))
        .map(|f| format!("timeline.suppress {{\"feature\": {}, \"suppressed\": false}} (`{}`)", f.id, f.name))
        .collect();
    let how = if suppressed.is_empty() {
        "unsuppress the step that made it, or roll the timeline forward past it".to_owned()
    } else {
        format!("bring the step back with {}", suppressed.join(" and "))
    };
    format!("there is nothing to repair: {why}, and it comes back with that. {how}")
}

/// The feature that made `reference`: the one its name says, or its body's.
fn maker(s: &Session, reference: &ReferenceResult) -> Option<u64> {
    made_by(s, &reference.name).or_else(|| body_maker(s, &reference.body))
}

fn edge_result(edge: &ModelEdge) -> ReferenceResult {
    ReferenceResult { kind: "edge".into(), body: edge.body.clone(), name: edge.name.clone(), path: edge.path.clone() }
}

fn face_result(face: &ModelFace) -> ReferenceResult {
    ReferenceResult { kind: "face".into(), body: face.body.clone(), name: face.name.clone(), path: face.path.clone() }
}

/// Dimension `constraint` of `host` as it reads.
fn reading(s: &Session, host: &Host<'_>, constraint: &str) -> Option<Reading> {
    let (_, c) = host.now.dimension(host.plane, constraint)?;
    let (text, dimension) = read_now(s, host, c);
    let status = kind_of(host.now.status(constraint), "the dimension").and_then(|(kind, _)| standing(kind)).unwrap_or(StatusWord::Ok);
    let direction = |v: Vec3| Some([v.x, v.y, v.z]);
    let shape = element(s, host.plane, &host.now, &ModelControls::Dimension { constraint: constraint.to_owned() }).shape;
    let derived = match (shape, &c.kind) {
        (Shape::Width(normal), _) => Some(Derived { feature: DerivedFeature::MedianPlane, direction: direction(normal) }),
        (Shape::Diameter(axis), _) => Some(Derived { feature: DerivedFeature::Axis, direction: axis.and_then(direction) }),
        (_, ConstraintKind::Diameter { .. } | ConstraintKind::Radius { .. }) => Some(Derived { feature: DerivedFeature::Axis, direction: None }),
        _ => None,
    };
    Some(Reading { text, status, dimension, derived })
}

/// What `annotation.check` says of dimension `constraint` of `host` and of what is on it.
fn findings_on(s: &Session, host: &Host<'_>, constraint: &str) -> Vec<FindingAfter> {
    let mut wrong = Findings::with(s, host.plane);
    let on_it = host.records().filter(|record| record.constraint() == Some(constraint));
    on_it
        .flat_map(|record| {
            let row = Row { host, record, through: Vec::new() };
            let id = row.id();
            wrong.of(&row).1.into_iter().map(move |finding| FindingAfter { id: id.clone(), finding }).collect::<Vec<_>>()
        })
        .collect()
}

/// The datum features and the tolerances on dimension `constraint` of `host`, then the tolerances of the
/// component that name one of those datums.
fn uses(s: &Session, host: &Host<'_>, constraint: &str) -> Vec<Use> {
    let annotations = &s.doc.annotations;
    let component = host.plane.component;
    let standard = standard_of(s, component);
    let mut out = Vec::new();
    let mut naming: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for record in host.records().filter(|record| record.constraint() == Some(constraint)) {
        let text = match record {
            Record::Dimension(_) => continue,
            Record::Datum(datum) => {
                for frame in annotations.frames_naming(component, &datum.letters) {
                    naming.entry(frame).or_default().push(AnnotationId::Datum(datum.id).to_string());
                }
                Some(datum.letters.clone())
            }
            Record::Frame(frame) => frame.frame(standard).text().ok(),
        };
        let row = Row { host, record, through: Vec::new() };
        out.push(Use { id: row.id(), kind: record.kind(), plane: host.plane.id, text, through: Vec::new() });
    }
    for (id, through) in naming {
        let id_text = AnnotationId::Frame(id).to_string();
        if let Some(on_it) = out.iter_mut().find(|used| used.id == id_text) {
            on_it.through = through;
        } else if let Some((plane, frame)) = annotations.frame(id) {
            out.push(Use { id: id_text, kind: KindParam::Frame, plane: plane.id, text: frame.frame(standard).text().ok(), through });
        }
    }
    out
}

/// The annotation planes that show the dimension, which is on `plane`, or one of `uses`, in the design's
/// order.
fn views(s: &Session, plane: &AnnotationPlane, uses: &[Use]) -> Vec<ViewUse> {
    let planes = s.doc.annotations.planes.iter().filter(|p| p.id == plane.id || uses.iter().any(|used| used.plane == p.id));
    planes.map(|p| ViewUse { plane: p.id, name: p.name.clone(), component: p.component, hidden: p.hidden }).collect()
}

/// What each drawing has on the face or edge `was`: its dimensions, notes, centre marks, tolerances and
/// datum features. A corner has no name of its own there.
fn drawings(s: &Session, was: &ReferenceResult) -> Vec<DrawingUse> {
    let is =
        |kind: &str, body: &str, name: &str, path: &[u64]| was.kind == kind && was.body == body && was.path == path && same_edge(&was.name, name);
    let is_edge = |edge: &ModelEdge| is("edge", &edge.body, &edge.name, &edge.path);
    let is_face = |face: &ModelFace| is("face", &face.body, &face.name, &face.path);
    let on = |reference: Reference<'_>| match reference {
        Reference::Edge(edge) => is_edge(edge),
        Reference::Face(face) => is_face(face),
        Reference::Point(_) => false,
    };
    let controls = |controls: &Controls| match controls {
        Controls::Edge { edge, .. } | Controls::Axis(AxisPick::Edge { edge, .. }) => is_edge(edge),
        Controls::Face { face, .. } | Controls::Axis(AxisPick::Face { face, .. }) => is_face(face),
        Controls::Dimension(_) => false,
    };
    let mut out = Vec::new();
    for d in &s.doc.drawings {
        let mut add = |kind: DrawingRecord, view: u64, id: u64| {
            let [drawing, view, id] = [d.id, view, id].map(solidcraft_doc::ids::encode);
            out.push(DrawingUse { drawing, name: d.name.clone(), view, kind, id });
        };
        for dimension in d.dimensions.iter().filter(|dimension| dimension.kind.references().into_iter().any(on)) {
            add(DrawingRecord::Dimension, dimension.view, dimension.id);
        }
        for frame in d.feature_frames.iter().filter(|frame| controls(&frame.controls)) {
            add(DrawingRecord::FeatureFrame, frame.view, frame.id);
        }
        for datum in d.datum_features.iter().filter(|datum| controls(&datum.controls)) {
            add(DrawingRecord::DatumFeature, datum.view, datum.id);
        }
        for note in d.notes.iter().filter(|note| note.references().any(on)) {
            if let Some(view) = note.anchor.view() {
                add(DrawingRecord::Note, view, note.id);
            }
        }
        for mark in d.centre_marks.iter().filter(|mark| is_edge(&mark.edge)) {
            add(DrawingRecord::CentreMark, mark.view, mark.id);
        }
    }
    out
}

/// A face or an edge of the model, as found now.
struct Target {
    reference: ReferenceResult,
    found: Found,
    /// Its index among its body's faces or edges.
    index: usize,
    shape: ReferenceShape,
    /// The placement it is on, none for the one its component has first.
    place: Vec<u64>,
}

enum Found {
    Face(ModelFace),
    Edge(ModelEdge),
}

impl Target {
    /// The one face or edge that `on` names. A point is looked for on the parts where they are shown.
    fn read(s: &Session, on: OnParam) -> Result<Target> {
        let refused = |e: solidcraft_doc::DocError| bad(REBIND, e.to_string());
        let found = match on {
            OnParam { face: Some(face), edge: None, name: None, body: None, path } if path.is_empty() => {
                Found::Face(s.placed_document().face_reference(&s.model, &face.pick, &face.path).map_err(refused)?)
            }
            OnParam { edge: Some(edge), face: None, name: None, body: None, path } if path.is_empty() => {
                Found::Edge(s.placed_document().edge_reference(&s.model, &edge.pick, &edge.path).map_err(refused)?)
            }
            OnParam { name: Some(name), face: None, edge: None, body, path } => named(s, &name, body.as_deref(), &path)?,
            _ => return Err(bad(REBIND, "`to` takes one of `face`, `edge` and `name`, and `body` and `path` only with `name`")),
        };
        Target::of(s, found).ok_or_else(|| bad(REBIND, "`to` isn't found as one face or edge"))
    }

    fn of(s: &Session, found: Found) -> Option<Target> {
        let (reference, (part, shape)) = match &found {
            Found::Face(face) => (face_result(face), s.doc.reference_shape(&s.model, Reference::Face(face))?),
            Found::Edge(edge) => (edge_result(edge), s.doc.reference_shape(&s.model, Reference::Edge(edge))?),
        };
        Some(Target { reference, found, index: part.index(), shape, place: part.path().to_vec() })
    }

    fn is_face(&self) -> bool {
        matches!(self.found, Found::Face(_))
    }
}

/// The one face or edge called `name`, on `body` where that is given. A name whose face or edge was cut in
/// pieces finds them all, and none is chosen.
fn named(s: &Session, name: &str, body: Option<&str>, path: &[u64]) -> Result<Found> {
    if name.matches('|').count().saturating_mul(name.len()) > MAX_NAME_READ {
        return Err(bad(REBIND, "the name is too long to be looked up: give a point on the face or the edge"));
    }
    let state = s.model.state();
    let mut found: Vec<Found> = Vec::new();
    for b in state.bodies.iter().filter(|b| body.is_none_or(|wanted| wanted == b.name)) {
        let (on, origin_feature) = (b.name.clone(), b.feature);
        let face = ModelFace { body: on.clone(), origin_feature, name: name.to_owned(), path: path.to_vec() };
        let edge = ModelEdge { body: on.clone(), origin_feature, name: name.to_owned(), path: path.to_vec() };
        let pick = |index: usize| EdgePick::Index { body: on.clone(), index };
        let faces = s.doc.reference_parts(&s.model, Reference::Face(&face));
        found.extend(faces.iter().filter_map(|part| s.doc.face_reference(&s.model, &pick(part.index()), path).ok()).map(Found::Face));
        if faces.is_empty() {
            let edges = s.doc.reference_parts(&s.model, Reference::Edge(&edge));
            found.extend(edges.iter().filter_map(|part| s.doc.edge_reference(&s.model, &pick(part.index()), path).ok()).map(Found::Edge));
        }
    }
    match (found.pop(), found.len()) {
        (None, _) => Err(bad(REBIND, format!("no face or edge of the model is called `{name}`"))),
        (Some(one), 0) => Ok(one),
        (Some(_), others) => Err(bad(
            REBIND,
            format!(
                "`{name}` finds {} faces or edges, and none is chosen: give the one you mean by its own name, its body or a point on it",
                others + 1
            ),
        )),
    }
}

/// What a point or a curve of the dimension is on the projection of its end.
#[derive(Clone, Copy, Debug)]
enum Part {
    /// The circle or arc, by its curve.
    Round(usize),
    /// The centre of one: the point.
    Centre(usize),
    /// The line, by its curve.
    Line(usize),
    /// The start (`true`) or the end of a line: the point, and the line.
    LineEnd(usize, usize, bool),
    /// A point by itself: a corner, or an edge seen end on.
    Spot(usize),
}

/// What a projected edge is on the plane.
#[derive(Clone, Copy, Debug)]
enum Seen {
    Round { curve: usize, centre: usize },
    Line { curve: usize, ends: (usize, usize) },
    Spot(usize),
}

/// The end of a dimension that goes on something else.
struct End<'a> {
    s: &'a Session,
    plane: &'a AnnotationPlane,
    now: &'a PlaneNow,
    shown: Cow<'a, Document>,
    frame: Plane,
    /// The sketch the dimension reads in, and the dimension.
    saved: &'a Sketch,
    c: &'a Constraint,
    was: &'a ReferenceResult,
    /// The faces the name of what the end is on holds, as they were called before later steps cut them.
    faces: Vec<FaceName>,
    /// The model still has what the end is on.
    found: bool,
    parts: Vec<Part>,
    /// It is on something round, else on something straight or flat.
    round: bool,
    /// The way a distance runs on the plane.
    dir: Option<Vec2>,
    /// The component of the body the end was on, while that is known.
    owner: Option<u64>,
}

/// The dimension with its end on an edge of the model.
struct Trial {
    /// The plane's sketch as it would be.
    sketch: Sketch,
    edge: ModelEdge,
    /// What it measures, mm.
    value: f64,
    /// The end is where it was: about the same centre, or as far along the dimension.
    same_place: bool,
}

/// Which point, or curve, of the new sketch each old one goes to: the old one and the new one.
type Pairs = Vec<(usize, usize)>;

impl<'a> End<'a> {
    fn new(s: &'a Session, host: &'a Host<'a>, saved: &'a Sketch, c: &'a Constraint, was: &'a ReferenceResult, found: bool) -> Result<End<'a>> {
        let later = |what: &str| bad(REBIND, format!("not supported yet: {what}"));
        if !matches!(
            c.kind,
            ConstraintKind::Radius { .. }
                | ConstraintKind::Diameter { .. }
                | ConstraintKind::Length { .. }
                | ConstraintKind::Distance { .. }
                | ConstraintKind::DistanceX { .. }
                | ConstraintKind::DistanceY { .. }
                | ConstraintKind::PointLineDistance { .. }
                | ConstraintKind::PointCircleDistance { .. }
                | ConstraintKind::LineCircleDistance { .. }
                | ConstraintKind::CircleCircleDistance { .. }
        ) {
            return Err(later("only a diameter, a radius or a straight distance can go on another face"));
        }
        let taken = taken_from(saved, c, was).ok_or_else(|| later("how the dimension is taken from there can't be told"))?;
        if taken.section {
            return Err(later("the dimension is on a section through a body, which follows the body and not one face"));
        }
        let parts = parts_of(saved, c, &taken).ok_or_else(|| later("the end is on an arc's end or on a free-form curve"))?;
        let (shown, frame) = shown_on(s, host.plane).ok_or_else(|| bad(REBIND, "its annotation plane isn't found"))?;
        Ok(End {
            s,
            plane: host.plane,
            now: &host.now,
            shown,
            frame,
            saved,
            c,
            was,
            faces: EdgeName::parse(&was.name).map(|name| name.faces.into_iter().map(whole).collect()).unwrap_or_default(),
            found,
            round: parts.iter().any(|part| matches!(part, Part::Round(_) | Part::Centre(_))),
            parts,
            dir: way(saved, &c.kind),
            owner: body_component(s, &was.body),
        })
    }

    /// The dimension with this end on `target`, or why that can't take it.
    fn takes(&self, target: &Target) -> std::result::Result<Trial, String> {
        let noun = shape_noun(target.shape);
        use ReferenceShape as R;
        match (self.round, target.shape) {
            (true, R::CylinderFace(_) | R::RoundEdge(_)) | (false, R::FlatFace(_) | R::StraightEdge(_) | R::RoundEdge(_)) => {}
            (true, R::ConeFace(_) | R::TorusFace(_)) => {
                return Err(format!("it is {noun}, which has more than one diameter. Give the round edge meant as `to: {{edge}}`"));
            }
            (true, _) => return Err(format!("the end is on something round, and this is {noun}")),
            (false, _) => return Err(format!("the end is on something flat or straight, and this is {noun}")),
        }
        self.same_part(target)?;
        self.same_side(target)?;
        match &target.found {
            Found::Edge(edge) => self.on_edge(edge),
            Found::Face(face) => self.on_face(face, target.index),
        }
    }

    /// Refused on another part, or on another placement of the same one. With the step that made the body
    /// gone the part isn't known any more, but the placement the end was saved with is.
    fn same_part(&self, target: &Target) -> std::result::Result<(), String> {
        let state = self.s.model.state();
        let component = state.body(&target.reference.body).map(|b| self.s.doc.model_body_component(b));
        if let (Some(owner), Some(component)) = (self.owner, component)
            && owner != component
        {
            return Err(format!("it is on a part of component {component}, and the end is on one of component {owner}"));
        }
        // What was saved without a placement is where the plane's component has the part. The part's own
        // place is also named with its path, and `place` is empty there.
        let doc = &self.s.doc;
        let here = match (self.was.path.is_empty(), target.place.is_empty()) {
            (true, _) => doc.is_saved_at(self.owner, self.plane.component, &target.place),
            (false, true) => doc.is_saved_at(component, 0, &self.was.path),
            (false, false) => self.was.path == target.place,
        };
        if here { Ok(()) } else { Err("it is on another placement of the part. Give the `path` of the one the end is on".to_owned()) }
    }

    /// Refused where a boss would take the end of a hole, or a hole that of a boss, when that can be told:
    /// from what the end is on, or by the letter of its fit, a capital one for a hole.
    fn same_side(&self, target: &Target) -> std::result::Result<(), String> {
        if !self.round {
            return Ok(());
        }
        let Some(inward) = self.inward(&target.reference.body, target.is_face(), target.index) else { return Ok(()) };
        let noun = |inward: bool| if inward { "a hole" } else { "a boss or a shaft" };
        let was = self.found.then(|| named(self.s, &self.was.name, Some(&self.was.body), &self.was.path).ok()).flatten();
        let was = was.and_then(|found| Target::of(self.s, found));
        if let Some(was) = was.and_then(|was| self.inward(&was.reference.body, was.is_face(), was.index))
            && was != inward
        {
            return Err(format!("it is {}, and the end is on {}", noun(inward), noun(was)));
        }
        if let Some(DimensionTolerance::Fit { fit }) = &self.c.tolerance
            && let Some(hole) = fit.chars().next().map(|letter| letter.is_ascii_uppercase())
            && matches!(self.c.kind, ConstraintKind::Diameter { .. })
            && hole != inward
        {
            return Err(format!("it is {}, and {fit} is a fit for {}", noun(inward), noun(hole)));
        }
        Ok(())
    }

    /// Whether face or edge `index` of `body` is a whole hole's (`true`) or a whole boss's. `None` for any
    /// other, such as a bore that a keyway cuts open.
    fn inward(&self, body: &str, face: bool, index: usize) -> Option<bool> {
        let state = self.s.model.state();
        let rounds = solidcraft_kernel::like_features(&state.body(body)?.body).ok()?;
        rounds.iter().flatten().find(|round| if face { &round.faces } else { &round.rims }.contains(&index)).map(|round| round.inward)
    }

    /// The dimension with this end on an edge of `face`, face `index` of its body: on a rim of a
    /// cylinder's, which has its diameter at each, or on an edge of a flat one the dimension runs square to,
    /// which is as far along it at every edge. An edge beside a face the end was beside before comes first,
    /// so a size stays on the side of the part it was on.
    fn on_face(&self, face: &ModelFace, index: usize) -> std::result::Result<Trial, String> {
        let nowhere =
            || if self.round { "it has no round edge that shows as a circle on the plane" } else { "it isn't square to the way the dimension runs" };
        let state = self.s.model.state();
        let b = state.body(&face.body).ok_or_else(|| nowhere().to_owned())?;
        if !self.round && !self.is_across(b, index, &face.path) {
            return Err(nowhere().to_owned());
        }
        let mut edges: Vec<usize> = b.body.topology().face_edge_loops(index).into_iter().flatten().flatten().map(|(e, _)| e as usize).collect();
        edges.sort_unstable();
        edges.dedup();
        edges.retain(|e| match b.body.edge_curve_kind(*e) {
            EdgeCurveKind::Circle { .. } => self.round,
            EdgeCurveKind::Line => !self.round,
            _ => false,
        });
        let names = solidcraft_doc::naming::face_names(b);
        let beside = |f: &usize| *f != index && names.get(*f).is_some_and(|name| self.is_old(name));
        edges.sort_by_cached_key(|e| !b.body.topology().edge_faces(*e).iter().any(beside));
        let mut why = None;
        for index in edges.into_iter().take(MAX_EDGES_TRIED) {
            let pick = EdgePick::Index { body: face.body.clone(), index };
            let Ok(edge) = self.s.doc.edge_reference(&self.s.model, &pick, &face.path) else { continue };
            match self.on_edge(&edge) {
                Ok(trial) => return Ok(trial),
                Err(e) => why = Some(e),
            }
        }
        Err(why.unwrap_or_else(|| nowhere().to_owned()))
    }

    /// The way on the plane `dir`, or through it for `None`, in the own place of body `b` placed through
    /// `path`.
    fn way_in_body(&self, b: &solidcraft_doc::ModelBody, dir: Option<Vec2>, path: &[u64]) -> Option<Vec3> {
        let along = dir.map_or_else(|| self.frame.normal(), |dir| self.frame.dir_to_world(dir));
        let world = solidcraft_doc::apply_vector(&owner_frame(self.s, &self.shown, self.plane.component), along);
        let own = solidcraft_doc::mat_inverse(&self.shown.body_frame_at(b, path).ok()?)?;
        Some(solidcraft_doc::apply_vector(&own, world))
    }

    /// Whether face `index` of `b` is flat and square to the way the dimension runs.
    fn is_across(&self, b: &solidcraft_doc::ModelBody, index: usize, path: &[u64]) -> bool {
        let Some((normal, dir)) = b.body.planar_face(index).map(|plane| plane.normal()).zip(self.dir) else { return false };
        self.way_in_body(b, Some(dir), path).is_some_and(|way| directions_parallel(normal.into(), way.into(), PARALLEL_ANGLE))
    }

    /// The dimension with this end on `edge`, projected into a copy of the plane's sketch.
    fn on_edge(&self, edge: &ModelEdge) -> std::result::Result<Trial, String> {
        let s = self.s;
        let unread = || "its edge can't be read".to_owned();
        let state = s.model.state();
        let b = state.body(&edge.body).ok_or_else(unread)?;
        let points = s.doc.exact_edge_points(&s.model, edge).ok_or_else(unread)?;
        let on_it = points.middle.or(points.ends.map(|[start, _]| start)).ok_or_else(unread)?;
        let at = solidcraft_doc::apply_point(&self.shown.body_frame_at(b, &edge.path).map_err(|e| e.to_string())?, on_it);
        let mut pick = json!({"edge": [at.x, at.y, at.z], "body": edge.body});
        if let (false, Some(pick)) = (edge.path.is_empty(), pick.as_object_mut()) {
            pick.insert("path".into(), json!(edge.path));
        }
        let mut sketch = self.now.sketch.clone();
        let id = project_ref(s, &s.doc, self.plane.id, &mut sketch, &pick, REBIND, LinkKind::Project).map_err(|e| e.to_string())?;
        let seen = seen(&sketch, &id).ok_or("it shows as a free-form curve on the plane")?;
        let link = match seen {
            Seen::Round { curve, .. } | Seen::Line { curve, .. } => sketch.curves.get(curve).and_then(|c| c.link.clone()),
            Seen::Spot(point) => sketch.points.get(point).and_then(|p| p.link.clone()),
        };
        let named = link.and_then(|link| sketch.link(&link)?.edge_name.clone());
        if !named.is_some_and(|name| same_edge(&name, &edge.name)) {
            return Err("another edge lies in the same place, and which one is meant can't be told".to_owned());
        }
        let (points, curves) = self.moved(&sketch, seen)?;
        // The other end stays on what it is on: by its ids, as the dimension may read in the saved sketch.
        let point = |old: usize| {
            let same = || sketch.point_index(&self.saved.points.get(old)?.id);
            points.iter().find(|(from, _)| *from == old).map(|(_, to)| *to).or_else(same)
        };
        let curve = |old: usize| {
            let same = || sketch.curve_index(&self.saved.curves.get(old)?.id);
            curves.iter().find(|(from, _)| *from == old).map(|(_, to)| *to).or_else(same)
        };
        let mut kind = self.c.kind.clone();
        if !kind.remap(&point, &curve) {
            return Err("the dimension's other end is gone too, so there is nothing to measure to".to_owned());
        }
        let reach = on_body_tolerance(b.body.size());
        let value = solidcraft_sketch::measure_dimension(&sketch, &kind).ok_or("the dimension can't be measured there")?;
        if value.abs() <= reach {
            return Err("both ends of the dimension would be in the same place".to_owned());
        }
        kind.set_value(value);
        let same_place = self.is_where_it_was(&sketch, &points, &curves, reach);
        let c = Constraint { kind, ..self.c.clone() };
        match sketch.constraints.iter_mut().find(|saved| saved.id == c.id) {
            Some(saved) => *saved = c,
            None => sketch.constraints.push(c),
        }
        Ok(Trial { sketch, edge: edge.clone(), value, same_place })
    }

    /// Which points and which curves of `sketch` the end's go to when it is on what is `seen` there.
    fn moved(&self, sketch: &Sketch, seen: Seen) -> std::result::Result<(Pairs, Pairs), String> {
        let (mut points, mut curves) = (Pairs::new(), Pairs::new());
        // Both ends of a dimension along one edge go to both ends of the other.
        let along = self.parts.iter().filter(|part| matches!(part, Part::LineEnd(..))).count() > 1;
        let line = |sketch: &Sketch, curve: usize| line_pts(sketch, curve).map(|(a, b)| [a, b]);
        let same_way = |old: usize, new: usize| line(self.saved, old).zip(line(sketch, new)).is_some_and(|(old, new)| parallel(old, new));
        let turned = || "it runs another way".to_owned();
        for part in &self.parts {
            match (*part, seen) {
                (Part::Round(old), Seen::Round { curve, .. }) => curves.push((old, curve)),
                (Part::Centre(old), Seen::Round { centre, .. }) => points.push((old, centre)),
                (Part::Round(_) | Part::Centre(_), _) => return Err("its axis isn't square to the plane, so it shows no circle there".to_owned()),
                (_, Seen::Round { .. }) => return Err("it shows as a circle on the plane, and the end is on something straight".to_owned()),
                (Part::Line(old), Seen::Line { curve, .. }) if same_way(old, curve) => curves.push((old, curve)),
                (Part::LineEnd(old, on, first), Seen::Line { curve, ends }) if along => {
                    if !same_way(on, curve) {
                        return Err(turned());
                    }
                    points.push((old, if first { ends.0 } else { ends.1 }));
                }
                (Part::LineEnd(old, ..) | Part::Spot(old), Seen::Line { curve, ends }) => {
                    // The straight way between two corners has no direction of its own to be square to.
                    if matches!(self.c.kind, ConstraintKind::Distance { .. }) {
                        return Err("not supported yet: the dimension runs straight from one corner to another, and an edge is no corner".to_owned());
                    }
                    if !self.dir.is_some_and(|dir| is_square(sketch, curve, dir)) {
                        return Err("it isn't square to the way the dimension runs".to_owned());
                    }
                    points.push((old, ends.0));
                }
                (Part::LineEnd(old, ..) | Part::Spot(old), Seen::Spot(point)) if !along => points.push((old, point)),
                (Part::Line(_) | Part::LineEnd(..) | Part::Spot(_), _) => return Err(turned()),
            }
        }
        Ok((points, curves))
    }

    /// Whether face `name` is one the end was on or beside, or a piece of one.
    fn is_old(&self, name: &str) -> bool {
        FaceName::parse(name).is_ok_and(|name| self.faces.contains(&whole(name)))
    }

    /// Whether the end is where it was: about the same centre, or as far along the dimension. The sketch
    /// keeps where that was after the model lost it.
    fn is_where_it_was(&self, sketch: &Sketch, points: &[(usize, usize)], curves: &[(usize, usize)], reach: f64) -> bool {
        let anchor = |of: &Sketch, curve: usize| match of.curves.get(curve)?.kind {
            CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. } => of.point(c),
            CurveKind::Line { a, .. } => of.point(a),
            _ => None,
        };
        let way = self.dir.filter(|_| !self.round);
        let near = |old: Option<Vec2>, new: Option<Vec2>| old.zip(new).is_some_and(|(old, new)| apart_along(old, new, way).0 <= reach);
        points.iter().all(|(old, new)| near(self.saved.point(*old), sketch.point(*new)))
            && curves.iter().all(|(old, new)| near(anchor(self.saved, *old), anchor(sketch, *new)))
    }

    /// The faces that could take the end, the likeliest first, and whether there are more: those of its
    /// part that are round about an axis square to the plane, or flat and square to the way the dimension
    /// runs, and on which it can be measured.
    fn candidates(&self) -> (Vec<CandidateFace>, bool) {
        let s = self.s;
        let state = s.model.state();
        let step = made_by(s, &self.was.name);
        let owner = self.owner.unwrap_or(self.plane.component);
        let mut faces: Vec<(CandidateReason, String, usize)> = Vec::new();
        for b in state.bodies.iter().filter(|b| !b.body.is_mesh() && s.doc.model_body_component(b) == owner) {
            let axis = self.way_in_body(b, None, &self.was.path);
            for (index, name) in solidcraft_doc::naming::face_names(b).iter().enumerate() {
                let fits = match self.round {
                    true => match solidcraft_kernel::face_surface(&b.body, index) {
                        Some(FaceSurface::Cylinder { axis: own, .. }) => {
                            axis.is_some_and(|axis| directions_parallel(own.vec().into(), axis.into(), PARALLEL_ANGLE))
                        }
                        _ => false,
                    },
                    false => self.is_across(b, index, &self.was.path),
                };
                if !fits || name.is_empty() {
                    continue;
                }
                let reason = if b.name == self.was.body && self.is_old(name) {
                    CandidateReason::SameFace
                } else if step.is_some() && made_by(s, name) == step {
                    CandidateReason::SameStep
                } else {
                    CandidateReason::SameKind
                };
                // The face the end is on now is nothing to repair it with.
                if !(self.found && reason == CandidateReason::SameFace) {
                    faces.push((reason, b.name.clone(), index));
                }
            }
        }
        // Stable, so faces of one reason stay in the model's order.
        faces.sort_by_key(|(reason, ..)| *reason);
        let mut more = faces.len() > MAX_TRIED;
        faces.truncate(MAX_TRIED);
        let mut out: Vec<CandidateFace> = faces.into_iter().filter_map(|(reason, body, index)| self.candidate(reason, body, index)).collect();
        out.sort_by_key(|candidate| candidate.reason);
        more |= out.len() > MAX_CANDIDATES;
        out.truncate(MAX_CANDIDATES);
        (out, more)
    }

    /// Face `index` of `body` as a candidate, when it can take the end.
    fn candidate(&self, reason: CandidateReason, body: String, index: usize) -> Option<CandidateFace> {
        let s = self.s;
        let face = s.doc.face_reference(&s.model, &EdgePick::Index { body, index }, &self.was.path).ok()?;
        let target = Target::of(s, Found::Face(face))?;
        let trial = self.takes(&target).ok()?;
        let reason = if trial.same_place { reason.min(CandidateReason::SamePlace) } else { reason };
        let why = match (reason, self.round) {
            (CandidateReason::SameFace, _) if target.reference.name.contains('#') => "a piece of the face the end was on, which a later step cut",
            (CandidateReason::SameFace, _) => "the face the end was on: only the edge it was measured to is gone",
            (CandidateReason::SamePlace, true) => "round about the same axis as what the end was on",
            (CandidateReason::SamePlace, false) => "flat and in the same plane as what the end was on",
            (CandidateReason::SameStep, _) => "made by the step that made what the end was on",
            (CandidateReason::SameKind, true) => "round about an axis that runs the same way",
            (CandidateReason::SameKind, false) => "flat and square to the way the dimension runs",
        };
        Some(CandidateFace {
            made_by: maker(s, &target.reference),
            face: target.reference,
            reason,
            why: why.to_owned(),
            nominal: measured(self.c, Some(trial.value)).nominal,
        })
    }
}

/// `face` as it was called before later steps cut it in pieces.
fn whole(mut face: FaceName) -> FaceName {
    while matches!(face.suffixes.last(), Some(Suffix::Piece(_) | Suffix::Numbered(_))) {
        face.suffixes.pop();
    }
    face
}

/// What each point and curve dimension `c` of `sketch` has on its end `taken` is there. `None` when one is
/// neither on something round nor on something straight.
fn parts_of(sketch: &Sketch, c: &Constraint, taken: &TakenFrom) -> Option<Vec<Part>> {
    let (_, curves) = c.kind.indices();
    let mut parts = Vec::new();
    for curve in curves.into_iter().filter(|curve| taken.curves.contains(curve)) {
        parts.push(match sketch.curves.get(curve)?.kind {
            CurveKind::Circle { .. } | CurveKind::Arc { .. } => Part::Round(curve),
            CurveKind::Line { .. } => Part::Line(curve),
            _ => return None,
        });
    }
    for point in &taken.points {
        let on = taken.curves.iter().find(|curve| sketch.curves.get(**curve).is_some_and(|of| of.kind.uses(*point)));
        parts.push(match on {
            None => Part::Spot(*point),
            Some(on) => match sketch.curves.get(*on)?.kind {
                CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. } if c == *point => Part::Centre(*point),
                CurveKind::Line { a, .. } => Part::LineEnd(*point, *on, a == *point),
                _ => return None,
            },
        });
    }
    (!parts.is_empty()).then_some(parts)
}

/// What the curve or point `id` of `sketch` is there. `None` for a free-form curve.
fn seen(sketch: &Sketch, id: &str) -> Option<Seen> {
    let Some(curve) = sketch.curve_index(id) else { return sketch.point_index(id).map(Seen::Spot) };
    match sketch.curves.get(curve)?.kind {
        CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. } => Some(Seen::Round { curve, centre: c }),
        CurveKind::Line { a, b } => Some(Seen::Line { curve, ends: (a, b) }),
        _ => None,
    }
}

//! Model annotations (RFC 0025): annotation planes, and feature control frames and datum features on
//! them, attached to faces and edges by persistent name. The records are
//! [`solidcraft_doc::annotations`]'; the grammar is #7362's ([`solidcraft_geom::gdt`]), and the rules
//! and replies follow `drawing.gdt.*` (`cmd/drawing_gdt.rs`), with `plane` in place of `view`.
//!
//! Dimensions on a plane are sketch dimensions, with their tolerance (`sketch.dimension`,
//! `sketch.dimension_tolerance`): there is no `annotation.dimension.*` family.
//!
//! Adding or editing refuses a frame its standard or pick refuses, a datum letter no datum of the
//! component has, and a reference that isn't found as one face or edge, so a record is right when
//! it is made. What later breaks one (a datum deleted or relettered, the standard changed, a face
//! the model lost) never deletes or changes it: `annotation.list` says what needs attention, and a
//! lost reference reads lost.

use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet};

use cad_geom::loop_lines::parallel;
use serde_json::Value;
use solidcraft_doc::annotations::{
    AnnotationPlane, Annotations, FilterOwner, FlatnessFilter, ModelControls, ModelDatum, ModelFrame, PlaneSource, check_name, is_size_dimension,
    missing,
};
use solidcraft_doc::drawing::dimension::{EdgePick, Reference, Status};
use solidcraft_doc::drawing::gdt::{Attention, check_letters, choices};
use solidcraft_doc::expr::Expr;
use solidcraft_doc::model_ref::{ModelEdge, ModelFace};
use solidcraft_doc::{Document, PlaneRef};
use solidcraft_geom::gdt::{Characteristic, DatumReference, Feature, MaterialModifier, Standard, Zone, ZoneShape};
use solidcraft_kernel::api::record::{Plane, Vec3};

use super::CommandSpec;
use super::annotation_rules::{self as rules, Asked, Datum, Element, RULES, Verdict, judge};
use super::drawing_dimension::status_words;
use crate::params::bad;
use crate::schema::annotation::{
    ChangeResult, CheckApplicability, CheckKind, ChoicesParams, ChoicesResult, DatumAddParams, DatumEditParams, DatumLink, DatumMember, DatumParams,
    DatumSystem, DatumSystemListParams, DatumSystemListResult, FlatnessInspection, FrameAddParams, FrameEditParams, FrameParams, ItemResult,
    KindParam, ListParams, ListResult, ModelChoiceResult, ModelControlsParam, ModelPickKind, PlaneAddParams, PlaneEditParams, PlaneListParams,
    PlaneListResult, PlaneOnParam, PlaneParams, PlaneResult, ReferenceResult, StandardParams, StandardResult, UnresolvedFrame,
};
use crate::schema::drawing_gdt::{DatumRefParam, MaterialParam, standard_word};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

#[path = "annotation_import.rs"]
mod import;
pub(super) use import::{add_step_pmi, settle_step_pmi};

const PLANE_ADD: &str = "annotation.plane.add";
const PLANE_EDIT: &str = "annotation.plane.edit";
const PLANE_DELETE: &str = "annotation.plane.delete";
const PLANE_LIST: &str = "annotation.plane.list";
const FRAME_ADD: &str = "annotation.frame.add";
const FRAME_EDIT: &str = "annotation.frame.edit";
const FRAME_DELETE: &str = "annotation.frame.delete";
const FRAME_INSPECT: &str = "annotation.frame.inspect";
const DATUM_ADD: &str = "annotation.datum.add";
const DATUM_EDIT: &str = "annotation.datum.edit";
const DATUM_DELETE: &str = "annotation.datum.delete";
const DATUM_INSPECT: &str = "annotation.datum.inspect";
const DATUM_SYSTEM_LIST: &str = "annotation.datum_system.list";
const STANDARD: &str = "annotation.standard";
const CHOICES: &str = "annotation.choices";
const LIST: &str = "annotation.list";

/// Why a dimension is lost.
const GONE: &str = "what it measures is gone from the model";

const PLANE_ADD_CONTRACT: TypedContract<PlaneAddParams> = TypedContract::new();
const PLANE_EDIT_CONTRACT: TypedContract<PlaneEditParams> = TypedContract::new();
const PLANE_CONTRACT: TypedContract<PlaneParams> = TypedContract::new();
const PLANE_LIST_CONTRACT: TypedContract<PlaneListParams> = TypedContract::new();
const FRAME_ADD_CONTRACT: TypedContract<FrameAddParams> = TypedContract::new();
const FRAME_EDIT_CONTRACT: TypedContract<FrameEditParams> = TypedContract::new();
const FRAME_CONTRACT: TypedContract<FrameParams> = TypedContract::new();
const DATUM_ADD_CONTRACT: TypedContract<DatumAddParams> = TypedContract::new();
const DATUM_EDIT_CONTRACT: TypedContract<DatumEditParams> = TypedContract::new();
const DATUM_CONTRACT: TypedContract<DatumParams> = TypedContract::new();
const DATUM_SYSTEM_LIST_CONTRACT: TypedContract<DatumSystemListParams> = TypedContract::new();
const STANDARD_CONTRACT: TypedContract<StandardParams> = TypedContract::new();
const CHOICES_CONTRACT: TypedContract<ChoicesParams> = TypedContract::new();
const LIST_CONTRACT: TypedContract<ListParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(PLANE_ADD, "Add Annotation Plane", crate::checked!("annotation.plane.add", plane_add))
        .icon("plane").contract(&PLANE_ADD_CONTRACT).output(output_schema_for::<PlaneResult>)
        .params("component?: id (default 0, the root); name?; on: {plane: \"XY\"|\"XZ\"|\"YZ\"|a construction plane's name} | {view: front|back|top|bottom|right|left} (a fixed plane square to that view, through the origin, Z up) | {face: a planar face} (by persistent name; the plane follows it); offset_mm? along its normal → the plane. A Browser item, not a timeline feature: it never rebuilds anything. One undo step."),
    CommandSpec::new(PLANE_EDIT, "Edit Annotation Plane", crate::checked!("annotation.plane.edit", plane_edit))
        .icon("edit").doc_only().contract(&PLANE_EDIT_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("plane: id; set: {name?, hidden?} → what changed. One undo step if changed."),
    CommandSpec::new(PLANE_DELETE, "Delete Annotation Plane", crate::checked!("annotation.plane.delete", plane_delete))
        .icon("delete").contract(&PLANE_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("plane: id → removed, with its dimensions, frames, datums and the notes on it, and needs_attention: frames elsewhere in the component that name its datums' letters. One undo step."),
    CommandSpec::new(PLANE_LIST, "List Annotation Planes", crate::checked!("annotation.plane.list", plane_list))
        .icon("list").noundo().read_only().contract(&PLANE_LIST_CONTRACT).output(output_schema_for::<PlaneListResult>)
        .params("component?: id → planes: [{plane, component, name, on, status (ok|lost|suppressed|failed), why?, frames, datums, dimensions, hidden}]. Read-only."),
    CommandSpec::new(FRAME_ADD, "Add Model Feature Control Frame", crate::checked!("annotation.frame.add", frame_add))
        .at("SOLID", "INSPECT").icon("drawing_gdt").contract(&FRAME_ADD_CONTRACT).output(output_schema_for::<ItemResult>)
        .params("plane: id; controls: {face: a face} | {edge: an edge, along?: 0..1} | {dimension: a size dimension's constraint id on the plane}; at: [x, y] the frame's lower-left corner, mm on the plane; characteristic; tolerance_mm; diameter?; material?: none|maximum|least; projected_height_mm?; datums?: [{letters, material?}] letters of the component's datum features; filters?: [{kind: gaussian, owner: feature|tolerance, parameters: [{mm: length}|{um: length}|{count: integer}]}] cut-off length first, for flatness on a face; dry_run? → the frame, its text, references and status. As drawing.gdt.frame.add: the component's standard (annotation.standard) and the pick decide what is allowed (annotation.choices). One undo step."),
    CommandSpec::new(FRAME_EDIT, "Edit Model Feature Control Frame", crate::checked!("annotation.frame.edit", frame_edit))
        .icon("edit").contract(&FRAME_EDIT_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("frame: id; set: {controls?, at?, characteristic?, tolerance_mm?, diameter?, material?, projected_height_mm? (0 removes it), datums?, filters? ([] removes them)}; dry_run? → what changed. The frame after the change keeps the add rules. One undo step if changed."),
    CommandSpec::new(FRAME_DELETE, "Delete Model Feature Control Frame", crate::checked!("annotation.frame.delete", frame_delete))
        .icon("delete").doc_only().contract(&FRAME_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("frame: id → removed. One undo step."),
    CommandSpec::new(FRAME_INSPECT, "Inspect Model Feature Control Frame", crate::checked!("annotation.frame.inspect", frame_inspect))
        .icon("inspect").noundo().read_only().contract(&FRAME_CONTRACT).output(output_schema_for::<ItemResult>)
        .params("frame: id → the saved record, its text, the faces and edges it references by persistent name, its status (a lost reference reads lost and is kept) and why it needs attention. Read-only."),
    CommandSpec::new(DATUM_ADD, "Add Model Datum Feature", crate::checked!("annotation.datum.add", datum_add))
        .at("SOLID", "INSPECT").icon("drawing_datum").contract(&DATUM_ADD_CONTRACT).output(output_schema_for::<ItemResult>)
        .params("plane: id; controls (as annotation.frame.add); at: [x, y] the middle of the box's lower side, mm on the plane; letters?: one or two capitals without I, O and Q, not used in the component (default: the next free letter); dry_run? → the datum feature. One undo step."),
    CommandSpec::new(DATUM_EDIT, "Edit Model Datum Feature", crate::checked!("annotation.datum.edit", datum_edit))
        .icon("edit").contract(&DATUM_EDIT_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("datum: id; set: {controls?, at?, letters?}; dry_run? → what changed, and needs_attention: the frames that name its old letters, which no datum has now. Frames are never changed by it. One undo step if changed."),
    CommandSpec::new(DATUM_DELETE, "Delete Model Datum Feature", crate::checked!("annotation.datum.delete", datum_delete))
        .icon("delete").contract(&DATUM_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("datum: id → removed, and needs_attention: the frames that name its letters, which stay and need attention. One undo step."),
    CommandSpec::new(DATUM_INSPECT, "Inspect Model Datum Feature", crate::checked!("annotation.datum.inspect", datum_inspect))
        .icon("inspect").noundo().read_only().contract(&DATUM_CONTRACT).output(output_schema_for::<ItemResult>)
        .params("datum: id → the saved record, its references, its status, the frames that name its letters. Read-only."),
    CommandSpec::new(DATUM_SYSTEM_LIST, "List Model Datum Systems", crate::checked!("annotation.datum_system.list", datum_system_list))
        .icon("list").noundo().read_only().doc_only().contract(&DATUM_SYSTEM_LIST_CONTRACT).output(output_schema_for::<DatumSystemListResult>)
        .params("component?: id (default all) → systems: [{component, datums, frames}] in use on the model. Each datum reference gives letters, material (none|maximum|least), status and the datum id when resolved, in the frame's order. unresolved lists each frame with missing or ambiguous letters separately. Read-only."),
    CommandSpec::new(STANDARD, "Set Annotation Standard", crate::checked!("annotation.standard", standard))
        .icon("edit").doc_only().contract(&STANDARD_CONTRACT).output(output_schema_for::<StandardResult>)
        .params("component?: id (default 0); standard: iso|asme|automatic; dry_run? → {component, standard, editions, source: chosen|units, changed, needs_attention}: the standard the component's annotations read in, whether it has chosen it or it goes with the design's units, and the frames it now refuses, which are kept. automatic takes the choice away: a design in inches or feet then reads as ASME and any other as ISO. dry_run says what would need attention and changes nothing. annotation.list and annotation.check name each component's standard the same way, under standards. One undo step if changed."),
    CommandSpec::new(CHOICES, "Annotation Choices", crate::checked!("annotation.choices", choices_of))
        .icon("inspect").noundo().read_only().contract(&CHOICES_CONTRACT).output(output_schema_for::<ChoicesResult>)
        .params("component?: id; pick: surface (a face or an edge) | size (a size dimension); characteristic → as drawing.gdt.choices: the component's standard, each characteristic with why_not, the options with why_not, needs_datum, the component's datum letters and the next free one. Or, in place of pick, plane: id; controls (as annotation.frame.add); datums?: [{letters}], in the frame's order (default: whichever of the component's fits) → the same for the picked face, edge or dimension itself, read off the exact model: shape (flat_face|cylinder_face|cone_face|sphere_face|torus_face|freeform_face|straight_edge|round_edge|diameter|width|unknown), and on a choice that doesn't fit it why_not and rule (shape_mismatch|self_datum|angle_mismatch|no_datum_axis|zone_shape, as annotation.check names them), or unchecked: why that can't be told. annotation.frame.add still accepts a choice a rule objects to; it refuses only a why_not without a rule. Read-only."),
    CommandSpec::new(LIST, "List Annotations", crate::checked!("annotation.list", list))
        .icon("list").noundo().read_only().contract(&LIST_CONTRACT).output(output_schema_for::<ListResult>)
        .params("component?: id; plane?: id; kind?: frame|datum|dimension → items: [{kind, id, plane or sketch, component, record, text, references: [{kind: face|edge, body, name, path}], status, attention, frames}]: every frame, datum and plane dimension, then every dimension of an ordinary sketch that has a tolerance or is exact (sketch: the sketch's id; not with plane given), with the faces and edges it references by persistent name. attention says why one is on no face. Read-only."),
];

pub(super) fn json(value: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(EngineError::from)
}

pub(super) fn has_component(doc: &Document, component: u64) -> bool {
    component == 0 || doc.components.iter().any(|c| c.id == component)
}

/// The plane square to standard view `view` through the origin, Z up: its x and y axes.
fn view_axes(view: &str) -> Option<(Vec3, Vec3, &'static str)> {
    let v = Vec3::new;
    Some(match view.to_ascii_lowercase().as_str() {
        "front" => (v(1.0, 0.0, 0.0), v(0.0, 0.0, 1.0), "Front"),
        "back" => (v(-1.0, 0.0, 0.0), v(0.0, 0.0, 1.0), "Back"),
        "top" => (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), "Top"),
        "bottom" => (v(1.0, 0.0, 0.0), v(0.0, -1.0, 0.0), "Bottom"),
        "right" => (v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0), "Right"),
        "left" => (v(0.0, -1.0, 0.0), v(0.0, 0.0, 1.0), "Left"),
        _ => return None,
    })
}

/// The plane `annotation.plane.add {on: {view}}` makes for standard view `view`: square to it,
/// through the origin, Z up.
pub fn view_plane(view: &str) -> Option<Plane> {
    view_axes(view).map(|(x, y, _)| Plane { origin: Vec3::new(0.0, 0.0, 0.0), x, y })
}

fn plane_add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: PlaneAddParams = crate::schema::read(PLANE_ADD, p)?;
    if !has_component(&s.doc, request.component) {
        return Err(bad(PLANE_ADD, format!("no component {}", request.component)));
    }
    if !request.offset_mm.is_finite() || request.offset_mm.abs() > solidcraft_doc::format::MAX_REAL {
        return Err(bad(PLANE_ADD, "`offset_mm` must be a finite distance"));
    }
    let offset = |base: PlaneRef| {
        if request.offset_mm == 0.0 {
            base
        } else {
            PlaneRef::Offset { base: Box::new(base), distance: Expr::new(format!("{} mm", request.offset_mm)) }
        }
    };
    let (on, default_name, plane_placement) = match &request.on {
        PlaneOnParam::Plane(name) => {
            let plane = super::features::plane_param(s, Some(&Value::String(name.clone())), PLANE_ADD)?;
            (PlaneSource::Plane { plane: offset(plane) }, name.clone(), None)
        }
        PlaneOnParam::View(view) => {
            let (x, y, label) = view_axes(view).ok_or_else(|| bad(PLANE_ADD, "a view is front, back, top, bottom, right or left"))?;
            let plane = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x, y };
            (PlaneSource::Plane { plane: offset(PlaneRef::Custom { plane }) }, label.to_owned(), None)
        }
        PlaneOnParam::Face(face) => {
            let named = s.doc.face_reference(&s.model, &face.pick, &face.path).map_err(|e| bad(PLANE_ADD, e.to_string()))?;
            let (point, normal) = s.doc.face_plane(&s.model, &face.pick, &face.path).map_err(|e| bad(PLANE_ADD, e.to_string()))?;
            let plane =
                <Plane as solidcraft_geom::PlaneGeom>::from_normal(point, normal).ok_or_else(|| bad(PLANE_ADD, "the face's plane is degenerate"))?;
            let name = format!("Face {}", named.name);
            let stands = s.doc.annotated_part_placement(request.component, &named).map_err(|e| bad(PLANE_ADD, e.to_string()))?;
            let stands = Some(stands).filter(|stands| !solidcraft_doc::is_identity(stands));
            (PlaneSource::Face { face: named, plane, offset_mm: request.offset_mm }, name, stands)
        }
    };
    let name = request.name.unwrap_or(default_name);
    check_name(&name).map_err(|e| bad(PLANE_ADD, e.to_string()))?;
    let id = s.doc_mut().allocate_id()?;
    let mut sketch = solidcraft_sketch::Sketch::new();
    sketch.plane_placement = plane_placement;
    let plane = AnnotationPlane { id, component: request.component, name, on, sketch, frames: Vec::new(), datums: Vec::new(), hidden: false };
    let status = s.doc.annotation_plane_status(&s.model, &plane);
    if let Status::Lost(why, _) = status {
        return Err(bad(PLANE_ADD, why));
    }
    let mut probe = s.doc.annotations.clone();
    probe.planes.push(plane.clone());
    probe.validate().map_err(|e| bad(PLANE_ADD, e.to_string()))?;
    s.doc_mut().annotations.planes.push(plane);
    json(plane_reply(s, id)?)
}

fn plane_reply(s: &Session, id: u64) -> Result<PlaneResult> {
    let plane = s.doc.annotations.plane(id).ok_or_else(|| bad(PLANE_LIST, format!("no annotation plane {id}")))?;
    let (word, why, _) = status_words(s.doc.annotation_plane_status(&s.model, plane));
    Ok(PlaneResult {
        plane: id,
        component: plane.component,
        name: plane.name.clone(),
        on: json(&plane.on)?,
        status: word.into(),
        why,
        frames: plane.frames.len(),
        datums: plane.datums.len(),
        dimensions: plane.sketch.constraints.iter().filter(|c| c.kind.is_dimension()).count(),
        hidden: plane.hidden,
    })
}

fn plane_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: PlaneEditParams = crate::schema::read(PLANE_EDIT, p)?;
    let id = request.plane;
    let old = s.doc.annotations.plane(id).ok_or_else(|| bad(PLANE_EDIT, format!("no annotation plane {id}")))?;
    let mut changed = Vec::new();
    if let Some(name) = &request.set.name {
        check_name(name).map_err(|e| bad(PLANE_EDIT, e.to_string()))?;
        if *name != old.name {
            changed.push("name".to_owned());
        }
    }
    if request.set.hidden.is_some_and(|h| h != old.hidden) {
        changed.push("hidden".to_owned());
    }
    if !changed.is_empty() {
        let plane = s.doc_mut().annotations.plane_mut(id).ok_or_else(|| bad(PLANE_EDIT, "the plane no longer exists"))?;
        if let Some(name) = request.set.name {
            plane.name = name;
        }
        if let Some(hidden) = request.set.hidden {
            plane.hidden = hidden;
        }
    }
    json(ChangeResult { id, changed, needs_attention: Vec::new(), dry_run: false })
}

fn plane_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<PlaneParams>(PLANE_DELETE, p)?.plane;
    let plane = s.doc.annotations.plane(id).ok_or_else(|| bad(PLANE_DELETE, format!("no annotation plane {id}")))?.clone();
    let mut after = s.doc.annotations.clone();
    after.planes.retain(|other| other.id != id);
    let needs_attention = missing_after(&s.doc.annotations, &after, plane.component, &s.doc.units);
    let doc = s.doc_mut();
    doc.annotations = after;
    // The notes on it go with it, as its frames and datums do.
    doc.notes.retain(|note| note.plane != Some(id));
    json(ChangeResult { id, changed: vec!["removed".into()], needs_attention, dry_run: false })
}

/// The frames of `component` that name a letter no datum has in `after` but did in `before`.
fn missing_after(
    before: &solidcraft_doc::annotations::Annotations,
    after: &solidcraft_doc::annotations::Annotations,
    component: u64,
    units: &str,
) -> Vec<u64> {
    let missing = |a: &solidcraft_doc::annotations::Annotations| -> Vec<u64> {
        a.findings(units)
            .into_iter()
            .filter_map(|f| match f {
                Attention::MissingDatum { frame, .. } if a.frame(frame).is_some_and(|(p, _)| p.component == component) => Some(frame),
                _ => None,
            })
            .collect()
    };
    let was = missing(before);
    let mut now = missing(after);
    now.retain(|f| !was.contains(f));
    now.dedup();
    now
}

fn plane_list(s: &mut Session, p: &Value) -> Result<Value> {
    let request: PlaneListParams = crate::schema::read(PLANE_LIST, p)?;
    let planes = s
        .doc
        .annotations
        .planes
        .iter()
        .filter(|plane| request.component.is_none_or(|c| plane.component == c))
        .map(|plane| plane_reply(s, plane.id))
        .collect::<Result<Vec<_>>>()?;
    json(PlaneListResult { planes })
}

/// `controls` as the record saves it, read on `plane`: refused when it names nothing, or not one
/// thing, or a dimension that isn't a size dimension on the plane. A point is looked for on the parts
/// where `placed`, the design or the design as it is shown, has them.
fn read_controls(s: &Session, placed: &Document, plane: &AnnotationPlane, controls: &ModelControlsParam, cmd: &str) -> Result<ModelControls> {
    let controls = match controls {
        ModelControlsParam::Face(face) => {
            let named = placed.face_reference(&s.model, &face.pick, &face.path).map_err(|e| bad(cmd, e.to_string()))?;
            let at = match &face.pick {
                EdgePick::Point(at) => *at,
                EdgePick::Index { .. } => placed
                    .face_plane(&s.model, &face.pick, &face.path)
                    .map(|(at, _)| at)
                    .map_err(|_| bad(cmd, "pick a curved face by a point on it, where its leader ends"))?,
            };
            ModelControls::Face { face: named, at }
        }
        ModelControlsParam::Edge { edge, along } => {
            if along.is_some_and(|t| !(0.0..=1.0).contains(&t)) {
                return Err(bad(cmd, "`along` is a part of the edge from 0 to 1"));
            }
            ModelControls::Edge { edge: placed.edge_reference(&s.model, &edge.pick, &edge.path).map_err(|e| bad(cmd, e.to_string()))?, along: *along }
        }
        ModelControlsParam::Dimension(constraint) => {
            if !is_size_dimension(&plane.sketch, constraint) {
                return Err(bad(
                    cmd,
                    format!("the plane has no size dimension `{constraint}`: a frame or datum goes on a size dimension, not an angle"),
                ));
            }
            ModelControls::Dimension { constraint: constraint.clone() }
        }
    };
    let status = s.doc.model_controls_status(&s.model, plane, &controls);
    if !matches!(status, Status::Ok) {
        let (word, why, _) = status_words(status);
        return Err(bad(cmd, why.unwrap_or_else(|| format!("the reference is {word}"))));
    }
    Ok(controls)
}

fn datums(s: &Session, component: u64, given: &[DatumRefParam], cmd: &str) -> Result<Vec<DatumReference>> {
    given
        .iter()
        .map(|d| {
            check_letters(&d.letters).map_err(|e| bad(cmd, e.to_string()))?;
            if s.doc.annotations.datum_lettered(component, &d.letters).is_none() {
                return Err(bad(cmd, format!("no datum feature of the component is lettered {}: add it first (annotation.datum.add)", d.letters)));
            }
            Ok(DatumReference { identifier: d.letters.clone(), material: d.material.and_then(|m| m.modifier()) })
        })
        .collect()
}

pub(super) fn standard_of(s: &Session, component: u64) -> Standard {
    s.doc.annotations.standard_in_use(component, &s.doc.units)
}

fn plane_of(s: &Session, id: u64, cmd: &str) -> Result<AnnotationPlane> {
    s.doc.annotations.plane(id).cloned().ok_or_else(|| bad(cmd, format!("no annotation plane {id}")))
}

fn frame_add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: FrameAddParams = crate::schema::read(FRAME_ADD, p)?;
    let plane = plane_of(s, request.plane, FRAME_ADD)?;
    let controls = read_controls(s, &s.doc, &plane, &request.controls, FRAME_ADD)?;
    let zone = Zone {
        value_mm: request.tolerance_mm,
        shape: if request.diameter { ZoneShape::Diameter } else { ZoneShape::Width },
        material: request.material.and_then(|m| m.modifier()),
        projected_height_mm: request.projected_height_mm,
    };
    let datums = datums(s, plane.component, &request.datums, FRAME_ADD)?;
    let id = s.doc.next_item_id()?;
    let frame = ModelFrame {
        id,
        controls,
        at: request.at,
        characteristic: request.characteristic.0,
        zone,
        datums,
        filters: request.filters,
        checks: Vec::new(),
    };
    frame.frame(standard_of(s, plane.component)).validate().map_err(|e| bad(FRAME_ADD, e.0))?;
    let mut probe = s.doc.annotations.clone();
    probe.plane_mut(plane.id).ok_or_else(|| bad(FRAME_ADD, "the plane no longer exists"))?.frames.push(frame.clone());
    probe.validate().map_err(|e| bad(FRAME_ADD, e.to_string()))?;
    if request.dry_run {
        let mut reply = frame_reply(s, &probe, id)?;
        reply.dry_run = true;
        return json(reply);
    }
    s.doc_mut().allocate_id()?;
    s.doc_mut().annotations = probe;
    json(frame_reply(s, &s.doc.annotations, id)?)
}

fn frame_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: FrameEditParams = crate::schema::read(FRAME_EDIT, p)?;
    let id = request.frame;
    let (plane, old) =
        s.doc.annotations.frame(id).map(|(p, f)| (p.clone(), f.clone())).ok_or_else(|| bad(FRAME_EDIT, format!("no feature control frame {id}")))?;
    let set = &request.set;
    let mut new = old.clone();
    if let Some(controls) = &set.controls {
        new.controls = read_controls(s, &s.doc, &plane, controls, FRAME_EDIT)?;
    }
    if let Some(at) = set.at {
        new.at = at;
    }
    if let Some(c) = set.characteristic {
        new.characteristic = c.0;
    }
    if let Some(value) = set.tolerance_mm {
        new.zone.value_mm = value;
    }
    if let Some(diameter) = set.diameter {
        new.zone.shape = if diameter { ZoneShape::Diameter } else { ZoneShape::Width };
    }
    if let Some(material) = set.material {
        new.zone.material = material.modifier();
    }
    if let Some(height) = set.projected_height_mm {
        new.zone.projected_height_mm = (height != 0.0).then_some(height);
    }
    if let Some(given) = &set.datums {
        new.datums = datums(s, plane.component, given, FRAME_EDIT)?;
    }
    if let Some(filters) = &set.filters {
        new.filters.clone_from(filters);
    } else if let (ModelControls::Face { face: before, .. }, ModelControls::Face { face: after, .. }) = (&old.controls, &new.controls)
        && before != after
        && old.filters.iter().any(|f| matches!(f, FlatnessFilter::Gaussian { owner: FilterOwner::Feature, .. }))
    {
        return Err(bad(FRAME_EDIT, "supply filters for the new face or clear them with filters: []"));
    }
    let changed: Vec<String> = [
        ("controls", new.controls != old.controls),
        ("at", new.at != old.at),
        ("characteristic", new.characteristic != old.characteristic),
        ("zone", new.zone != old.zone),
        ("datums", new.datums != old.datums),
        ("filters", new.filters != old.filters),
    ]
    .into_iter()
    .filter(|(_, differs)| *differs)
    .map(|(field, _)| field.to_owned())
    .collect();
    new.frame(standard_of(s, plane.component)).validate().map_err(|e| bad(FRAME_EDIT, e.0))?;
    let mut probe = s.doc.annotations.clone();
    if let Some(slot) = probe.plane_mut(plane.id).and_then(|p| p.frames.iter_mut().find(|f| f.id == id)) {
        *slot = new;
    }
    probe.validate().map_err(|e| bad(FRAME_EDIT, e.to_string()))?;
    let reply = ChangeResult { id, changed: changed.clone(), needs_attention: Vec::new(), dry_run: request.dry_run };
    if !request.dry_run && !changed.is_empty() {
        s.doc_mut().annotations = probe;
    }
    json(reply)
}

fn frame_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<FrameParams>(FRAME_DELETE, p)?.frame;
    let plane = s.doc.annotations.frame(id).map(|(p, _)| p.id).ok_or_else(|| bad(FRAME_DELETE, format!("no feature control frame {id}")))?;
    if let Some(plane) = s.doc_mut().annotations.plane_mut(plane) {
        plane.frames.retain(|f| f.id != id);
    }
    json(ChangeResult { id, changed: vec!["removed".into()], needs_attention: Vec::new(), dry_run: false })
}

fn frame_inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<FrameParams>(FRAME_INSPECT, p)?.frame;
    json(frame_reply(s, &s.doc.annotations, id)?)
}

/// The faces and edges `controls` references, by persistent name.
pub(super) fn references(controls: &ModelControls) -> Vec<ReferenceResult> {
    match controls {
        ModelControls::Face { face, .. } => {
            vec![ReferenceResult { kind: "face".into(), body: face.body.clone(), name: face.name.clone(), path: face.path.clone() }]
        }
        ModelControls::Edge { edge, .. } => {
            vec![ReferenceResult { kind: "edge".into(), body: edge.body.clone(), name: edge.name.clone(), path: edge.path.clone() }]
        }
        ModelControls::Dimension { .. } => Vec::new(),
    }
}

/// Where what `controls` names on `plane` stands with the model now. A frame on a size dimension
/// is lost, or suppressed, with what the dimension measures: only then is `now`, the plane as
/// [`plane_now`] finds it, asked for.
pub(super) fn reference_status<'n>(s: &Session, plane: &AnnotationPlane, now: impl FnOnce() -> &'n PlaneNow, controls: &ModelControls) -> Status {
    match (s.doc.model_controls_status(&s.model, plane, controls), controls) {
        (Status::Ok, ModelControls::Dimension { constraint }) => match now().status(constraint) {
            Status::Lost(..) => Status::Lost("what its dimension measures is gone from the model".into(), Vec::new()),
            status => status,
        },
        (status, _) => status,
    }
}

/// Why record `id` needs attention, in sentences: its reference's status first, then the findings.
/// `now` as [`reference_status`] takes it.
fn attention<'n>(
    s: &Session,
    annotations: &solidcraft_doc::annotations::Annotations,
    plane: &AnnotationPlane,
    now: impl FnOnce() -> &'n PlaneNow,
    controls: &ModelControls,
    id: u64,
) -> (String, Vec<String>) {
    let mut out = Vec::new();
    let status = reference_status(s, plane, now, controls);
    let lost = !matches!(status, Status::Ok);
    let (word, why, _) = status_words(status);
    if lost {
        out.push(why.unwrap_or_else(|| format!("its reference is {word}")));
    }
    for finding in annotations.findings(&s.doc.units) {
        match finding {
            Attention::MissingDatum { frame, letters } if frame == id => out.push(format!("no datum feature of the component is lettered {letters}")),
            Attention::InvalidFrame { frame, why } if frame == id => out.push(why),
            Attention::DuplicateDatum { datum, letters } if datum == id => {
                out.push(format!("another datum feature of the component is lettered {letters} too"))
            }
            _ => {}
        }
    }
    (word.into(), out)
}

fn frame_reply(s: &Session, annotations: &solidcraft_doc::annotations::Annotations, id: u64) -> Result<ItemResult> {
    let (plane, frame) = annotations.frame(id).ok_or_else(|| bad(FRAME_INSPECT, format!("no feature control frame {id}")))?;
    let now = LazyCell::new(|| plane_now(s, plane));
    frame_item(s, annotations, plane, || &now, frame)
}

/// `frame` of `plane` as a reply says it; `now` as [`reference_status`] takes it.
fn frame_item<'n>(
    s: &Session,
    annotations: &solidcraft_doc::annotations::Annotations,
    plane: &AnnotationPlane,
    now: impl FnOnce() -> &'n PlaneNow,
    frame: &ModelFrame,
) -> Result<ItemResult> {
    let standard = annotations.standard_in_use(plane.component, &s.doc.units);
    let (status, attention) = attention(s, annotations, plane, now, &frame.controls, frame.id);
    Ok(ItemResult {
        kind: "frame".into(),
        id: frame.id.into(),
        plane: Some(plane.id),
        sketch: None,
        component: plane.component,
        record: json(frame)?,
        inspection: (!frame.filters.is_empty() || !frame.checks.is_empty()).then(|| FlatnessInspection {
            standard,
            checks: frame
                .checks
                .iter()
                .map(|check| {
                    if status == "ok" && check.matches_requirement(frame, standard) {
                        CheckApplicability::MatchesRequirement
                    } else {
                        CheckApplicability::Historical
                    }
                })
                .collect(),
        }),
        text: frame.frame(standard).text().ok(),
        references: references(&frame.controls),
        status,
        attention,
        frames: Vec::new(),
        dry_run: false,
    })
}

fn check_free_letters(s: &Session, component: u64, letters: &str, except: Option<u64>, cmd: &str) -> Result<()> {
    check_letters(letters).map_err(|e| bad(cmd, e.to_string()))?;
    match s.doc.annotations.datums_of(component).find(|d| d.letters == letters && Some(d.id) != except) {
        Some(_) => Err(bad(cmd, format!("datum {letters} is already in the component: choose another letter"))),
        None => Ok(()),
    }
}

fn datum_add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: DatumAddParams = crate::schema::read(DATUM_ADD, p)?;
    let plane = plane_of(s, request.plane, DATUM_ADD)?;
    let controls = read_controls(s, &s.doc, &plane, &request.controls, DATUM_ADD)?;
    let letters = match request.letters {
        Some(letters) => letters,
        None => s.doc.annotations.next_datum_letter(plane.component).ok_or_else(|| bad(DATUM_ADD, "every datum letter is taken"))?,
    };
    check_free_letters(s, plane.component, &letters, None, DATUM_ADD)?;
    let id = s.doc.next_item_id()?;
    let datum = ModelDatum { id, controls, at: request.at, letters };
    let mut probe = s.doc.annotations.clone();
    probe.plane_mut(plane.id).ok_or_else(|| bad(DATUM_ADD, "the plane no longer exists"))?.datums.push(datum);
    probe.validate().map_err(|e| bad(DATUM_ADD, e.to_string()))?;
    if request.dry_run {
        let mut reply = datum_reply(s, &probe, id)?;
        reply.dry_run = true;
        return json(reply);
    }
    s.doc_mut().allocate_id()?;
    s.doc_mut().annotations = probe;
    json(datum_reply(s, &s.doc.annotations, id)?)
}

fn datum_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: DatumEditParams = crate::schema::read(DATUM_EDIT, p)?;
    let id = request.datum;
    let (plane, old) =
        s.doc.annotations.datum(id).map(|(p, d)| (p.clone(), d.clone())).ok_or_else(|| bad(DATUM_EDIT, format!("no datum feature {id}")))?;
    let mut new = old.clone();
    if let Some(controls) = &request.set.controls {
        new.controls = read_controls(s, &s.doc, &plane, controls, DATUM_EDIT)?;
    }
    if let Some(at) = request.set.at {
        new.at = at;
    }
    if let Some(letters) = &request.set.letters
        && *letters != old.letters
    {
        check_free_letters(s, plane.component, letters, Some(id), DATUM_EDIT)?;
        new.letters = letters.clone();
    }
    let changed: Vec<String> = [("controls", new.controls != old.controls), ("at", new.at != old.at), ("letters", new.letters != old.letters)]
        .into_iter()
        .filter(|(_, differs)| *differs)
        .map(|(field, _)| field.to_owned())
        .collect();
    let mut probe = s.doc.annotations.clone();
    if let Some(slot) = probe.plane_mut(plane.id).and_then(|p| p.datums.iter_mut().find(|d| d.id == id)) {
        *slot = new;
    }
    probe.validate().map_err(|e| bad(DATUM_EDIT, e.to_string()))?;
    let needs_attention = missing_after(&s.doc.annotations, &probe, plane.component, &s.doc.units);
    let reply = ChangeResult { id, changed: changed.clone(), needs_attention, dry_run: request.dry_run };
    if !request.dry_run && !changed.is_empty() {
        s.doc_mut().annotations = probe;
    }
    json(reply)
}

fn datum_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<DatumParams>(DATUM_DELETE, p)?.datum;
    let plane = s.doc.annotations.datum(id).map(|(p, _)| p.clone()).ok_or_else(|| bad(DATUM_DELETE, format!("no datum feature {id}")))?;
    let mut after = s.doc.annotations.clone();
    if let Some(p) = after.plane_mut(plane.id) {
        p.datums.retain(|d| d.id != id);
    }
    let needs_attention = missing_after(&s.doc.annotations, &after, plane.component, &s.doc.units);
    s.doc_mut().annotations = after;
    json(ChangeResult { id, changed: vec!["removed".into()], needs_attention, dry_run: false })
}

fn datum_inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<DatumParams>(DATUM_INSPECT, p)?.datum;
    json(datum_reply(s, &s.doc.annotations, id)?)
}

fn datum_system_list(s: &mut Session, p: &Value) -> Result<Value> {
    let request: DatumSystemListParams = crate::schema::read(DATUM_SYSTEM_LIST, p)?;
    let planes = s.doc.annotations.planes.iter().filter(|plane| request.component.is_none_or(|c| c == plane.component));

    // A letter can occur on a later plane. Index all matches first, including duplicates in
    // old designs: the first match alone would silently assign the wrong datum (#36551).
    let mut links = BTreeMap::new();
    for plane in planes.clone() {
        for datum in &plane.datums {
            links
                .entry((plane.component, datum.letters.as_str()))
                .and_modify(|link| *link = DatumLink::Ambiguous)
                .or_insert(DatumLink::Resolved { datum: datum.id });
        }
    }

    let mut uses = BTreeMap::<_, Vec<u64>>::new();
    let mut unresolved = Vec::new();
    for plane in planes {
        let component = plane.component;
        for frame in plane.frames.iter().filter(|f| !f.datums.is_empty()) {
            let datums: Vec<_> = frame
                .datums
                .iter()
                .map(|d| DatumMember {
                    letters: d.identifier.clone(),
                    material: match d.material {
                        None => MaterialParam::None,
                        Some(MaterialModifier::Maximum) => MaterialParam::Maximum,
                        Some(MaterialModifier::Least) => MaterialParam::Least,
                    },
                    link: links.get(&(component, d.identifier.as_str())).copied().unwrap_or(DatumLink::Missing),
                })
                .collect();
            // The sequence, including the modifier in each place, is the key. Neither
            // the tolerance value nor the plane a frame is drawn on changes its system.
            if datums.iter().all(|d| matches!(d.link, DatumLink::Resolved { .. })) {
                uses.entry((component, datums)).or_default().push(frame.id);
            } else {
                unresolved.push(UnresolvedFrame { component, frame: frame.id, datums });
            }
        }
    }
    let systems = uses.into_iter().map(|((component, datums), frames)| DatumSystem { component, datums, frames }).collect();
    json(DatumSystemListResult { systems, unresolved })
}

fn datum_reply(s: &Session, annotations: &solidcraft_doc::annotations::Annotations, id: u64) -> Result<ItemResult> {
    let (plane, datum) = annotations.datum(id).ok_or_else(|| bad(DATUM_INSPECT, format!("no datum feature {id}")))?;
    let now = LazyCell::new(|| plane_now(s, plane));
    datum_item(s, annotations, plane, || &now, datum)
}

/// `datum` of `plane` as a reply says it; `now` as [`reference_status`] takes it.
fn datum_item<'n>(
    s: &Session,
    annotations: &solidcraft_doc::annotations::Annotations,
    plane: &AnnotationPlane,
    now: impl FnOnce() -> &'n PlaneNow,
    datum: &ModelDatum,
) -> Result<ItemResult> {
    let (status, attention) = attention(s, annotations, plane, now, &datum.controls, datum.id);
    Ok(ItemResult {
        kind: "datum".into(),
        id: datum.id.into(),
        plane: Some(plane.id),
        sketch: None,
        component: plane.component,
        record: json(datum)?,
        inspection: None,
        text: Some(datum.letters.clone()),
        references: references(&datum.controls),
        status,
        attention,
        frames: annotations.frames_naming(plane.component, &datum.letters),
        dry_run: false,
    })
}

fn standard(s: &mut Session, p: &Value) -> Result<Value> {
    let request: StandardParams = crate::schema::read(STANDARD, p)?;
    let component = request.component;
    if !has_component(&s.doc, component) {
        return Err(bad(STANDARD, format!("no component {component}")));
    }
    let mut after = s.doc.annotations.clone();
    match request.standard {
        Some(wanted) => after.standards.insert(component, wanted.0),
        None => after.standards.remove(&component),
    };
    let changed = after.standards != s.doc.annotations.standards;
    let reply = StandardResult {
        now: crate::schema::annotation_standard::StandardInUse::of(&after, component, &s.doc.units),
        changed,
        needs_attention: s.doc.annotations.newly_refused(&s.doc.units, &after, &s.doc.units),
        dry_run: request.dry_run,
    };
    if changed && !request.dry_run {
        s.doc_mut().annotations = after;
    }
    json(reply)
}

fn choices_of(s: &mut Session, p: &Value) -> Result<Value> {
    let request: ChoicesParams = crate::schema::read(CHOICES, p)?;
    let picked = picked(s, &request)?;
    let component = picked.as_ref().map_or(request.component, |p| p.component);
    let standard = standard_of(s, component);
    let pick = picked.as_ref().map(|p| p.pick).or(request.pick);
    let feature = match pick.ok_or_else(|| bad(CHOICES, "give `pick` (surface or size), or `plane` and `controls`"))? {
        ModelPickKind::Surface => Feature::Surface,
        ModelPickKind::Size => Feature::DerivedFeatureOfSize,
    };
    let found = choices(standard, feature, request.characteristic.0);
    let name = |c: Characteristic| serde_json::to_value(c).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    // What the rules say of the pick itself, when it is given.
    let fits = |characteristic: Characteristic, zone: ZoneShape| {
        picked
            .as_ref()
            .map_or_else(Verdict::default, |p| judge(RULES, standard, &Asked { characteristic, zone, on: &p.on, datums: &p.datums, named: p.named }))
    };
    let round = fits(request.characteristic.0, ZoneShape::Diameter).only(CheckKind::ZoneShape);
    let option = |name: &str, why: Option<String>| choice(name.into(), why, Verdict::default());
    json(ChoicesResult {
        standard: standard_word(standard).into(),
        shape: picked.as_ref().map(|p| p.on.word()),
        characteristics: found.characteristics.into_iter().map(|(c, why)| choice(name(c), why, fits(c, ZoneShape::Width))).collect(),
        options: vec![
            choice("diameter".into(), found.diameter, round),
            option("material", found.material),
            option("projected", found.projected),
            option("datums", found.datums),
        ],
        needs_datum: found.needs_datum,
        letters: s.doc.annotations.datums_of(component).map(|d| d.letters.clone()).collect(),
        next_letter: s.doc.annotations.next_datum_letter(component),
    })
}

/// One choice: the grammar's reason against it first, since a frame like that is refused, then the
/// first rule it breaks, then what couldn't be told.
fn choice(name: String, refused: Option<String>, verdict: Verdict) -> ModelChoiceResult {
    let (why_not, rule) = match (refused, verdict.mismatches.into_iter().next()) {
        (Some(why), _) => (Some(why), None),
        (None, Some((rule, why))) => (Some(why), Some(rule)),
        (None, None) => (None, None),
    };
    let unchecked = if why_not.is_none() { verdict.unchecked.into_iter().next().map(|(_, why)| why) } else { None };
    ModelChoiceResult { name, why_not, rule, unchecked }
}

/// The face, edge or dimension `annotation.choices` is asked about, with the datums a frame on it
/// names (`named`), or could name.
struct Picked {
    component: u64,
    pick: ModelPickKind,
    on: Element,
    datums: Vec<Datum>,
    named: bool,
}

/// What `request` picks; `None` when it asks about a kind of pick only.
fn picked(s: &Session, request: &ChoicesParams) -> Result<Option<Picked>> {
    let (plane, controls) = match (request.plane, &request.controls) {
        (Some(plane), Some(controls)) => (plane_of(s, plane, CHOICES)?, controls),
        (None, None) if request.datums.is_empty() => return Ok(None),
        _ => return Err(bad(CHOICES, "`plane` and `controls` go together, and `datums` with them")),
    };
    let component = plane.component;
    if ![0, component].contains(&request.component) {
        return Err(bad(CHOICES, format!("the plane belongs to component {component}, not {}", request.component)));
    }
    // A point is picked where the part is shown, also after a move that isn't captured.
    let controls = read_controls(s, &s.placed_document(), &plane, controls, CHOICES)?;
    let pick = if matches!(controls, ModelControls::Dimension { .. }) { ModelPickKind::Size } else { ModelPickKind::Surface };
    if request.pick.is_some_and(|p| p != pick) {
        return Err(bad(CHOICES, "`pick` isn't what `controls` names: leave it out"));
    }
    let on = rules::element(s, &plane, &plane_now(s, &plane), &controls);
    let known = rules::datums_of(s, component);
    let asked = datums(s, component, &request.datums, CHOICES)?;
    let named = !asked.is_empty();
    let datums = if named { rules::named(&known, asked.iter().map(|d| d.identifier.as_str())) } else { rules::nameable(&known, &on) };
    Ok(Some(Picked { component, pick, on, datums, named }))
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let request: ListParams = crate::schema::read(LIST, p)?;
    let s: &Session = s;
    let annotations = &s.doc.annotations;
    let wants = |kind: KindParam| request.kind.is_none_or(|k| k == kind);
    let mut items = Vec::new();
    for plane in &annotations.planes {
        if request.component.is_some_and(|c| c != plane.component) || request.plane.is_some_and(|id| id != plane.id) {
            continue;
        }
        // Worked out once, when the first item on one of the plane's dimensions needs it.
        let now = LazyCell::new(|| plane_now(s, plane));
        if wants(KindParam::Dimension) && plane.sketch.constraints.iter().any(|c| c.kind.is_dimension()) {
            // Evaluated now, lazily (RFC 0025): the plane's links found again by name on the model
            // as it is. A lost link marks the dimensions on it lost; the others still read.
            let plane_status = status_words(s.doc.annotation_plane_status(&s.model, plane)).0;
            let scale = solidcraft_doc::display_units::unit_scale(&s.doc.units).0;
            let saved = plane.sketch.constraints.iter().filter(|c| c.kind.is_dimension());
            for (sketch, c) in saved.filter_map(|c| now.dimension(plane, &c.id)) {
                let gone = now.is_lost(&c.id);
                let (word, why, _) = status_words(now.status(&c.id));
                let measured = now.reading(plane, &c.id);
                let references = measured_references(sketch, c).into_iter().map(|(reference, _)| reference);
                let mut attention = Vec::new();
                if gone {
                    attention.push(why.unwrap_or_else(|| format!("what it measures is {word}")));
                }
                items.push(ItemResult {
                    kind: "dimension".into(),
                    id: c.id.clone().into(),
                    plane: Some(plane.id),
                    sketch: None,
                    component: plane.component,
                    record: json(c)?,
                    inspection: None,
                    text: measured.map(|v| dimension_text(c, v, scale)),
                    references: references.filter(|r| r.kind != "vertex").collect(),
                    status: if gone { word.into() } else { plane_status.into() },
                    attention,
                    frames: plane
                        .frames
                        .iter()
                        .filter(|f| matches!(&f.controls, ModelControls::Dimension { constraint } if *constraint == c.id))
                        .map(|f| f.id)
                        .collect(),
                    dry_run: false,
                });
            }
        }
        if wants(KindParam::Datum) {
            for datum in &plane.datums {
                items.push(datum_item(s, annotations, plane, || &now, datum)?);
            }
        }
        if wants(KindParam::Frame) {
            for frame in &plane.frames {
                items.push(frame_item(s, annotations, plane, || &now, frame)?);
            }
        }
    }
    if wants(KindParam::Dimension) && request.plane.is_none() {
        items.extend(super::annotation_sketch::items(s, request.component)?);
    }
    let asked = |component: u64| {
        request.component.is_none_or(|c| c == component)
            && request.plane.is_none_or(|id| annotations.plane(id).is_some_and(|p| p.component == component))
    };
    let standards = crate::schema::annotation_standard::StandardInUse::each(annotations, &s.doc.units, asked);
    json(ListResult { standards, items })
}

/// An annotation plane's sketch as the model is now (RFC 0025: worked out when read): its links found
/// again on the model by name, and which of its dimensions measure geometry the model no longer
/// has. A lost link keeps its last geometry, so a lost dimension stays where it was.
#[derive(Clone, Debug)]
pub struct PlaneNow {
    /// Without a dimension on an edge that is gone from a face projected whole: the face is found,
    /// and its outline is read again without that edge. See [`PlaneNow::dimension`].
    pub sketch: solidcraft_sketch::Sketch,
    /// The ids of the plane's dimensions with a link that finds nothing now (its name does, or the
    /// placed part it was picked on is gone), and of those no longer in `sketch`.
    pub lost: Vec<String>,
    /// The plane's links whose names find nothing now, each with how it stands: lost, or away with a
    /// suppressed or failed feature.
    links: BTreeMap<String, Status>,
    /// The dimensions no longer in `sketch`, each with what it was taken from and how that stands.
    gone: BTreeMap<String, Vec<(ReferenceResult, Status)>>,
}

impl PlaneNow {
    /// Dimension `constraint` measures geometry the model no longer has.
    pub fn is_lost(&self, constraint: &str) -> bool {
        self.lost.iter().any(|c| c == constraint)
    }

    /// What `link` projects is found, so far as the link itself tells: one edge can be gone from the
    /// outline of a face that is there.
    pub(super) fn finds(&self, link: &solidcraft_sketch::Link) -> bool {
        !self.links.contains_key(&link.id)
    }

    /// Dimension `constraint` of `plane` and the sketch it reads in: as found now, or as saved when
    /// `sketch` no longer has it.
    pub fn dimension<'a>(
        &'a self,
        plane: &'a AnnotationPlane,
        constraint: &str,
    ) -> Option<(&'a solidcraft_sketch::Sketch, &'a solidcraft_sketch::Constraint)> {
        [&self.sketch, &plane.sketch].into_iter().find_map(|sketch| Some((sketch, sketch.constraints.iter().find(|c| c.id == constraint)?)))
    }

    /// Where what dimension `constraint` measures stands: ok while the model has it.
    /// A dimension of two is lost when one is: the other coming back with its feature wouldn't bring
    /// the dimension back.
    pub fn status(&self, constraint: &str) -> Status {
        let away: Vec<&Status> = match self.sketch.constraints.iter().find(|c| c.id == constraint) {
            Some(c) => dimension_links(&self.sketch, c).into_iter().filter_map(|l| self.links.get(&l.id)).collect(),
            None => {
                self.gone.get(constraint).into_iter().flatten().map(|(_, status)| status).filter(|status| !matches!(status, Status::Ok)).collect()
            }
        };
        let found = || if self.is_lost(constraint) { Status::Lost(GONE.into(), Vec::new()) } else { Status::Ok };
        away.iter().find(|status| matches!(status, Status::Lost(..))).or(away.first()).map_or_else(found, |status| (*status).clone())
    }

    /// The model faces, edges and corners dimension `constraint` measures, each with how it stands.
    pub(super) fn measured(&self, constraint: &str) -> Vec<(ReferenceResult, Status)> {
        if let Some(gone) = self.gone.get(constraint) {
            return gone.clone();
        }
        let Some(c) = self.sketch.constraints.iter().find(|c| c.id == constraint) else { return Vec::new() };
        let stands = |link: &solidcraft_sketch::Link| self.links.get(&link.id).cloned().unwrap_or(Status::Ok);
        measured_references(&self.sketch, c).into_iter().map(|(reference, link)| (reference, stands(link))).collect()
    }

    /// The bodies that dimension `constraint` of `plane` is taken from where nothing says which face,
    /// edge or corner of them it is, as on the outline of a whole body. Each projection it measures is
    /// asked for itself: the other end can be on an edge that has a name.
    pub(super) fn measured_bodies<'a>(&'a self, plane: &'a AnnotationPlane, constraint: &str) -> Vec<&'a str> {
        let Some((sketch, c)) = self.dimension(plane, constraint) else { return Vec::new() };
        let unnamed = |link: &&solidcraft_sketch::Link| {
            let without = |curve: usize| curve_reference(sketch, link, curve).is_none();
            link_references(sketch, link, c).is_empty() || (is_section(link) && measured_curves(sketch, link, c).into_iter().any(without))
        };
        dimension_links(sketch, c).into_iter().filter(unnamed).flat_map(|link| link.source.bodies()).collect()
    }

    /// What dimension `constraint` of `plane` measures now. One that is lost reads what its plane was
    /// saved with, so changing the model alone doesn't change it. An edit of the plane does, when the
    /// dimension runs between two places: see [`PlaneNow::known_reading`].
    pub fn reading(&self, plane: &AnnotationPlane, constraint: &str) -> Option<f64> {
        let sketch = if self.is_lost(constraint) { &plane.sketch } else { &self.sketch };
        let c = sketch.constraints.iter().find(|c| c.id == constraint)?;
        solidcraft_sketch::measure_dimension(sketch, &c.kind)
    }

    /// [`PlaneNow::reading`], where the model is known to have had that length. A lost dimension
    /// between two links has none: each edit of its plane saves the link still found where it is by
    /// then and the lost one where it last was, and nothing saved tells such a plane from another.
    pub fn known_reading(&self, plane: &AnnotationPlane, constraint: &str) -> Option<f64> {
        let (sketch, c) = self.dimension(plane, constraint)?;
        if self.is_lost(constraint) && dimension_links(sketch, c).len() > 1 {
            return None;
        }
        self.reading(plane, constraint)
    }
}

/// [`PlaneNow`] for `plane`.
pub fn plane_now(s: &Session, plane: &AnnotationPlane) -> PlaneNow {
    plane_reading(s, plane).0
}

/// Keep refresh diagnostics for callers that need positive evidence of a current measurement.
pub(super) fn plane_reading(s: &Session, plane: &AnnotationPlane) -> (PlaneNow, Vec<String>) {
    let mut sketch = plane.sketch.clone();
    let mut lost = Vec::new();
    let warnings = super::sketch_project::refresh_detail(s, &s.doc, plane.id, &mut sketch, &mut lost);
    // A name that says no step, as past the naming depth, leaves the one that made the link's body.
    let stands = |link: &solidcraft_sketch::Link, name: &str| {
        let maker = link.source.bodies().into_iter().find_map(|body| body_maker(s, body));
        missing(&s.doc, &s.model, name, link_path(link), maker, GONE.into())
    };
    let mut links: BTreeMap<String, Status> = lost.iter().filter_map(|l| Some((l.link.clone(), stands(sketch.link(&l.link)?, &l.name)))).collect();
    // A link that can't be read for another reason than its name, such as the placed part it was
    // picked on being deleted, is only marked, and keeps its last geometry.
    for link in sketch.links.iter().filter(|l| l.lost) {
        links.entry(link.id.clone()).or_insert_with(|| stands(link, &link_reference(link).map(|r| r.name).unwrap_or_default()));
    }
    // A link that is found says nothing of one edge of its face's outline, or of one face its section
    // cuts: the model does.
    let has = |reference: &ReferenceResult, link: &solidcraft_sketch::Link| {
        let ReferenceResult { body, name, path, .. } = reference.clone();
        let origin_feature = body_maker(s, &body).unwrap_or_default();
        match reference.kind.as_str() {
            "edge" => s.doc.finds_one(&s.model, Reference::Edge(&ModelEdge { body, origin_feature, name, path })),
            "face" if is_section(link) => s.doc.finds_one(&s.model, Reference::Face(&ModelFace { body, origin_feature, name, path })),
            _ => true,
        }
    };
    let (mut lost, mut gone) = (Vec::new(), BTreeMap::new());
    for saved in plane.sketch.constraints.iter().filter(|c| c.kind.is_dimension()) {
        if let Some(c) = sketch.constraints.iter().find(|c| c.id == saved.id) {
            if dimension_links(&sketch, c).iter().any(|l| links.contains_key(&l.id)) {
                lost.push(saved.id.clone());
            }
            continue;
        }
        // What it measures went from an outline that is found again without it.
        let mut taken_from: Vec<(ReferenceResult, Status)> = Vec::new();
        for (reference, link) in measured_references(&plane.sketch, saved) {
            let status = match links.get(&link.id) {
                Some(status) => status.clone(),
                None if has(&reference, link) => Status::Ok,
                None => stands(link, &reference.name),
            };
            taken_from.push((reference, status));
        }
        gone.insert(saved.id.clone(), taken_from);
        lost.push(saved.id.clone());
    }
    let mut now = PlaneNow { sketch, lost, links, gone };
    // Every dimension on a plane is driven: each reads what it measures on the geometry as found
    // now, whether or not the refresh solved the sketch.
    let dimensions = now.sketch.constraints.iter().enumerate().filter(|(_, c)| c.driven && c.kind.is_dimension());
    let read: Vec<(usize, f64)> = dimensions.filter_map(|(i, c)| Some((i, now.reading(plane, &c.id)?))).collect();
    for (i, v) in read {
        if let Some(c) = now.sketch.constraints.get_mut(i) {
            c.kind.set_value(v);
        }
    }
    (now, warnings)
}

/// The design's annotations as a STEP export writes them: every plane as the model is now
/// ([`plane_now`]), so each dimension says what it measures on the geometry exported, and a line
/// for each dimension left out because its geometry is gone. The export names a plane in what it
/// leaves out, so planes of two components that share a name are told apart ([`name_components`]).
pub(super) fn planes_to_export(s: &Session) -> Result<(Annotations, Vec<String>)> {
    let mut now = s.doc.annotations.clone();
    name_components(&s.doc, &mut now.planes);
    let mut gone = Vec::new();
    for plane in &mut now.planes {
        if solidcraft_doc::progress::cancelled() {
            return Err(EngineError::Cancelled("export".into()));
        }
        let fresh = plane_now(s, plane);
        gone.extend(fresh.lost.iter().map(|id| format!("dimension {id} on {}: the model geometry it measures is gone", plane.name)));
        plane.sketch = fresh.sketch;
        plane.sketch.constraints.retain(|c| !fresh.lost.contains(&c.id));
    }
    Ok((now, gone))
}

/// Each component has a Top of its own: a plane whose name a plane of another component has too
/// gets its component's name after it, and the component's id when that name is not its own either.
fn name_components(doc: &Document, planes: &mut [AnnotationPlane]) {
    let names: BTreeMap<u64, &str> = doc.components.iter().map(|c| (c.id, c.name.as_str())).collect();
    let component =
        |plane: &AnnotationPlane| if plane.component == 0 { doc.name.clone() } else { (*names.get(&plane.component).unwrap_or(&"")).to_owned() };
    let mut sharing: BTreeMap<String, BTreeSet<u64>> = BTreeMap::new();
    let mut namesakes: BTreeMap<(String, String), BTreeSet<u64>> = BTreeMap::new();
    for plane in planes.iter() {
        sharing.entry(plane.name.clone()).or_default().insert(plane.component);
        namesakes.entry((plane.name.clone(), component(plane))).or_default().insert(plane.component);
    }
    for plane in planes.iter_mut().filter(|plane| sharing.get(&plane.name).is_some_and(|components| components.len() > 1)) {
        let key = (plane.name.clone(), component(plane));
        let id = if namesakes.get(&key).is_some_and(|components| components.len() > 1) {
            format!(", component {}", plane.component)
        } else {
            String::new()
        };
        plane.name = format!("{} ({}{id})", key.0, key.1);
    }
}

/// The feature that made body `name`. A suppressed one's body isn't in the model, but the feature
/// keeps its name.
pub(super) fn body_maker(s: &Session, name: &str) -> Option<u64> {
    let made = s.model.state().body(name).map(|b| b.feature);
    made.or_else(|| s.doc.features.iter().find(|f| f.body_names.iter().any(|own| own == name)).map(|f| f.id))
}

/// The links (projected model geometry) dimension `c` of `sketch` measures.
pub(super) fn dimension_links<'a>(sketch: &'a solidcraft_sketch::Sketch, c: &solidcraft_sketch::Constraint) -> Vec<&'a solidcraft_sketch::Link> {
    let (points, curves) = c.kind.indices();
    let mut ids: Vec<&str> = curves.iter().filter_map(|i| sketch.curves.get(*i).and_then(|cu| cu.link.as_deref())).collect();
    ids.extend(points.iter().chain(sketch.constraint_points(&c.kind).iter()).filter_map(|i| sketch.points.get(*i).and_then(|p| p.link.as_deref())));
    ids.sort_unstable();
    ids.dedup();
    sketch.links.iter().filter(|l| ids.contains(&l.id.as_str())).collect()
}

/// The model faces, edges and corners dimension `c` of `sketch` measures, by persistent name, each
/// with the link that projects it.
fn measured_references<'a>(
    sketch: &'a solidcraft_sketch::Sketch,
    c: &solidcraft_sketch::Constraint,
) -> Vec<(ReferenceResult, &'a solidcraft_sketch::Link)> {
    let links = dimension_links(sketch, c).into_iter();
    links.flat_map(|link| link_references(sketch, link, c).into_iter().map(move |reference| (reference, link))).collect()
}

/// What dimension `c` of `sketch` is taken from on `link`, each once. Of a face projected whole it is the
/// edges that `c` is taken from: a hole's rim there gives the hole's size and place, not the face's. Of
/// a section through a body it is the faces, such as the hole's wall. Empty for the outline of a whole
/// body, which has no names.
fn link_references(sketch: &solidcraft_sketch::Sketch, link: &solidcraft_sketch::Link, c: &solidcraft_sketch::Constraint) -> Vec<ReferenceResult> {
    let mut named: Vec<ReferenceResult> = Vec::new();
    for reference in measured_curves(sketch, link, c).into_iter().filter_map(|curve| curve_reference(sketch, link, curve)) {
        // A section can cut one face twice, as a hole's wall along its axis.
        if !named.contains(&reference) {
            named.push(reference);
        }
    }
    if named.is_empty() { link_reference(link).into_iter().collect() } else { named }
}

/// What dimension `c` of `sketch` has on one of the faces, edges and corners it measures.
pub(super) struct TakenFrom {
    /// The curves of `reference`'s projection that `c` is taken from: none for a corner, and for an edge
    /// seen end on.
    pub curves: Vec<usize>,
    /// The points `c` names there.
    pub points: Vec<usize>,
    /// It is the section of a whole body.
    pub section: bool,
}

/// What dimension `c` of `sketch` has on `reference`, one of those [`PlaneNow::measured`] gives. `None`
/// when it has nothing there.
pub(super) fn taken_from(sketch: &solidcraft_sketch::Sketch, c: &solidcraft_sketch::Constraint, reference: &ReferenceResult) -> Option<TakenFrom> {
    let link = dimension_links(sketch, c).into_iter().find(|link| link_references(sketch, link, c).contains(reference))?;
    let mut curves = measured_curves(sketch, link, c);
    curves.retain(|curve| curve_reference(sketch, link, *curve).is_none_or(|on| on == *reference));
    let (mut points, _) = c.kind.indices();
    points.retain(|point| {
        let uses = |curve: &usize| sketch.curves.get(*curve).is_some_and(|of| of.kind.uses(*point));
        sketch.points.get(*point).is_some_and(|p| p.link.as_deref() == Some(link.id.as_str())) && (curves.is_empty() || curves.iter().any(uses))
    });
    Some(TakenFrom { curves, points, section: is_section(link) })
}

/// Whether `link` is the section of a whole body, whose curves are named by the faces they lie on.
pub(super) fn is_section(link: &solidcraft_sketch::Link) -> bool {
    use solidcraft_sketch::{LinkKind, LinkSource};
    link.kind == LinkKind::Intersect && matches!(link.source, LinkSource::Body { .. })
}

/// The curves of `link` that dimension `c` of `sketch` is taken from: those it names, and those with
/// a point it names as their centre or an end. A corner is the end of two lines, and only one is
/// meant where the dimension runs along it, or from it to a line parallel to it. Of a section it is the
/// one the distance ends at ([`rules::section_ends`]).
fn measured_curves(sketch: &solidcraft_sketch::Sketch, link: &solidcraft_sketch::Link, c: &solidcraft_sketch::Constraint) -> Vec<usize> {
    if is_section(link)
        && let Some(ends) = rules::section_ends(sketch, link, &c.kind)
    {
        return ends;
    }
    let (points, named) = c.kind.indices();
    let own = sketch.link_curves(&link.id);
    let uses = |curve: usize, point: usize| sketch.curves.get(curve).is_some_and(|of| of.kind.uses(point));
    if let [a, b] = *points.as_slice()
        && let Some(along) = own.iter().copied().find(|curve| uses(*curve, a) && uses(*curve, b))
    {
        return vec![along];
    }
    let line = |curve: usize| super::sketch::line_pts(sketch, curve).map(|(a, b)| [a, b]);
    let level = |curve: usize| line(curve).is_some_and(|along| named.iter().filter_map(|to| line(*to)).any(|to| parallel(along, to)));
    let mut at_points: Vec<usize> = own.iter().copied().filter(|curve| points.iter().any(|point| uses(*curve, *point))).collect();
    if at_points.iter().any(|curve| level(*curve)) {
        at_points.retain(|curve| level(*curve));
    }
    own.into_iter().filter(|curve| named.contains(curve) || at_points.contains(curve)).collect()
}

/// What curve `curve` of `sketch` was taken from, by the name `link` has for it: the edge, when `link`
/// projects a whole face and the curve is one of its outline, or the face, when it is the section of a
/// body and the curve lies on that.
pub(super) fn curve_reference(sketch: &solidcraft_sketch::Sketch, link: &solidcraft_sketch::Link, curve: usize) -> Option<ReferenceResult> {
    use solidcraft_sketch::{LinkKind, LinkSource};
    let (kind, body) = match &link.source {
        LinkSource::Face { body, .. } if link.kind == LinkKind::Project => ("edge", body),
        LinkSource::Body { body } if is_section(link) => ("face", body),
        _ => return None,
    };
    let at = sketch.link_curves(&link.id).iter().position(|c| *c == curve)?;
    let name = link.curve_edges.get(at).filter(|name| !name.is_empty())?;
    Some(ReferenceResult { kind: kind.into(), body: body.clone(), name: name.clone(), path: link_path(link).to_vec() })
}

/// The occurrences the part `link` was picked on is placed through: empty for a link that reads its
/// source where the plane's component has it.
pub(super) fn link_path(link: &solidcraft_sketch::Link) -> &[u64] {
    link.placement.as_ref().map_or(&[], |placement| placement.source.as_slice())
}

/// The face, edge or corner `link` projects, by persistent name, when it names one.
fn link_reference(link: &solidcraft_sketch::Link) -> Option<ReferenceResult> {
    use solidcraft_sketch::LinkSource;
    let (kind, body, name) = match &link.source {
        LinkSource::Edge { body, .. } => ("edge", body, link.edge_name.as_ref().or(link.curve_edges.first())),
        LinkSource::Face { body, .. } => ("face", body, link.face_name.as_ref()),
        LinkSource::Vertex { body, .. } => ("vertex", body, link.vertex_name.as_ref()),
        _ => return None,
    };
    let name = name.filter(|name| !name.is_empty())?.clone();
    Some(ReferenceResult { kind: kind.into(), body: body.clone(), name, path: link_path(link).to_vec() })
}

/// A plane or sketch dimension's text: its measured number (in the design's length unit, `scale` per mm, as the
/// window shows it, or degrees for an angle; ⌀ for a diameter, R for a radius), then its tolerance as
/// the view shows it.
pub(super) fn dimension_text(c: &solidcraft_sketch::Constraint, value: f64, scale: f64) -> String {
    use solidcraft_sketch::ConstraintKind;
    let angle = c.kind.is_angle();
    let deg = move |v: f64| if angle { v.to_degrees() } else { v * scale };
    let number = format!("{}", (deg(value) * 1e4).round() / 1e4);
    let prefix = match c.kind {
        ConstraintKind::Diameter { .. } | ConstraintKind::LinearDiameter { .. } => solidcraft_doc::tolerance::DIAMETER_SIGN,
        ConstraintKind::Radius { .. } => "R",
        _ => "",
    };
    let unit = if angle { "°" } else { "" };
    let count = c.count.map(|n| format!("{n}× ")).unwrap_or_default();
    let tolerance = c.tolerance.as_ref().map(|t| t.suffix(deg)).unwrap_or_default();
    format!("{count}{prefix}{number}{unit}{tolerance}")
}

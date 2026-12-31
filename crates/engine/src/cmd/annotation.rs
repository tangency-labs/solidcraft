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

use serde_json::Value;
use solidcraft_doc::annotations::{AnnotationPlane, ModelControls, ModelDatum, ModelFrame, PlaneSource, PmiRef, check_name, is_size_dimension};
use solidcraft_doc::drawing::dimension::{EdgePick, Status};
use solidcraft_doc::drawing::gdt::{Attention, check_letters, choices};
use solidcraft_doc::expr::Expr;
use solidcraft_doc::{Document, PlaneRef};
use solidcraft_geom::gdt::{Characteristic, DatumReference, Feature, Standard, Zone, ZoneShape};
use solidcraft_geom::{PlaneGeom, Vec3Geom};
use solidcraft_kernel::api::record::{Plane, Vec2, Vec3};

use super::CommandSpec;
use super::annotation_rules::{self as rules, Asked, Datum, Element, RULES, Verdict, judge};
use super::drawing_dimension::status_words;
use crate::params::bad;
use crate::schema::annotation::{
    ChangeResult, CheckKind, ChoicesParams, ChoicesResult, DatumAddParams, DatumEditParams, DatumParams, FrameAddParams, FrameEditParams,
    FrameParams, ItemResult, KindParam, ListParams, ListResult, ModelChoiceResult, ModelControlsParam, ModelPickKind, MoveParams, MoveResult,
    PlaneAddParams, PlaneEditParams, PlaneListParams, PlaneListResult, PlaneOnParam, PlaneParams, PlaneResult, ReferenceResult, StandardParams,
    StandardResult,
};
use crate::schema::drawing_gdt::{DatumRefParam, standard_word};
use crate::schema::{TypedContract, output_schema_for};
use crate::view_pmi::PmiPick;
use crate::{EngineError, Result, Session};

#[path = "annotation_import.rs"]
mod import;
pub(super) use import::add_step_pmi;

const PLANE_ADD: &str = "annotation.plane.add";
const PLANE_EDIT: &str = "annotation.plane.edit";
const PLANE_DELETE: &str = "annotation.plane.delete";
const MOVE: &str = "annotation.move";
const PLANE_LIST: &str = "annotation.plane.list";
const FRAME_ADD: &str = "annotation.frame.add";
const FRAME_EDIT: &str = "annotation.frame.edit";
const FRAME_DELETE: &str = "annotation.frame.delete";
const FRAME_INSPECT: &str = "annotation.frame.inspect";
const DATUM_ADD: &str = "annotation.datum.add";
const DATUM_EDIT: &str = "annotation.datum.edit";
const DATUM_DELETE: &str = "annotation.datum.delete";
const DATUM_INSPECT: &str = "annotation.datum.inspect";
const STANDARD: &str = "annotation.standard";
const CHOICES: &str = "annotation.choices";
const LIST: &str = "annotation.list";

const PLANE_ADD_CONTRACT: TypedContract<PlaneAddParams> = TypedContract::new();
const PLANE_EDIT_CONTRACT: TypedContract<PlaneEditParams> = TypedContract::new();
const PLANE_CONTRACT: TypedContract<PlaneParams> = TypedContract::new();
const MOVE_CONTRACT: TypedContract<MoveParams> = TypedContract::new();
const PLANE_LIST_CONTRACT: TypedContract<PlaneListParams> = TypedContract::new();
const FRAME_ADD_CONTRACT: TypedContract<FrameAddParams> = TypedContract::new();
const FRAME_EDIT_CONTRACT: TypedContract<FrameEditParams> = TypedContract::new();
const FRAME_CONTRACT: TypedContract<FrameParams> = TypedContract::new();
const DATUM_ADD_CONTRACT: TypedContract<DatumAddParams> = TypedContract::new();
const DATUM_EDIT_CONTRACT: TypedContract<DatumEditParams> = TypedContract::new();
const DATUM_CONTRACT: TypedContract<DatumParams> = TypedContract::new();
const STANDARD_CONTRACT: TypedContract<StandardParams> = TypedContract::new();
const CHOICES_CONTRACT: TypedContract<ChoicesParams> = TypedContract::new();
const LIST_CONTRACT: TypedContract<ListParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(PLANE_ADD, "Add Annotation Plane", crate::checked!("annotation.plane.add", plane_add))
        .icon("plane").contract(&PLANE_ADD_CONTRACT).output(output_schema_for::<PlaneResult>)
        .params("component?: id (default 0, the root); name?; on: {plane: \"XY\"|\"XZ\"|\"YZ\"|a construction plane's name} | {view: front|back|top|bottom|right|left} (a fixed plane square to that view, through the origin, Z up) | {face: a planar face} (by persistent name; the plane follows it); offset_mm? along its normal → the plane. A Browser item, not a timeline feature: it never rebuilds anything. One undo step."),
    CommandSpec::new(PLANE_EDIT, "Edit Annotation Plane", crate::checked!("annotation.plane.edit", plane_edit))
        .icon("edit").doc_only().contract(&PLANE_EDIT_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("plane: id; set: {on? as annotation.plane.add, offset_mm? along its normal (default: as far as it is), name?, hidden?}; dry_run? → what changed. All on the plane goes with it and keeps its ids. Refused, naming them, when a dimension on it would read another value there, as when the plane is tilted. One undo step if changed."),
    CommandSpec::new(PLANE_DELETE, "Delete Annotation Plane", crate::checked!("annotation.plane.delete", plane_delete))
        .icon("delete").contract(&PLANE_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("plane: id → removed, with its dimensions, frames, datums and the notes on it, and needs_attention: frames elsewhere in the component that name its datums' letters. One undo step."),
    CommandSpec::new(MOVE, "Move Annotations to Plane", crate::checked!("annotation.move", move_items))
        .icon("plane").contract(&MOVE_CONTRACT).output(output_schema_for::<MoveResult>)
        .params("items: [{kind: datum|frame, id}] as annotation.list gives them; plane: id, of their component; dry_run? → moved: those that were on another plane. Each keeps its id, what it controls and its views, and goes to the nearest place on the plane. Refused, with nothing moved: a dimension, a datum or frame on a dimension, and an item of another component. One undo step if any moved."),
    CommandSpec::new(PLANE_LIST, "List Annotation Planes", crate::checked!("annotation.plane.list", plane_list))
        .icon("list").noundo().read_only().contract(&PLANE_LIST_CONTRACT).output(output_schema_for::<PlaneListResult>)
        .params("component?: id → planes: [{plane, component, name, on, status (ok|lost), why?, frames, datums, dimensions, hidden}]. Read-only."),
    CommandSpec::new(FRAME_ADD, "Add Model Feature Control Frame", crate::checked!("annotation.frame.add", frame_add))
        .at("SOLID", "INSPECT").icon("drawing_gdt").contract(&FRAME_ADD_CONTRACT).output(output_schema_for::<ItemResult>)
        .params("plane: id; controls: {face: a face} | {edge: an edge, along?: 0..1} | {dimension: a size dimension's constraint id on the plane}; at: [x, y] the frame's lower-left corner, mm on the plane; characteristic; tolerance_mm; diameter?; material?: none|maximum|least; projected_height_mm?; datums?: [{letters, material?}] letters of the component's datum features; views?: [named views the frame joins, by name] (default none); dry_run? → the frame, its text, references and status. As drawing.gdt.frame.add: the component's standard (annotation.standard) and the pick decide what is allowed (annotation.choices). One undo step."),
    CommandSpec::new(FRAME_EDIT, "Edit Model Feature Control Frame", crate::checked!("annotation.frame.edit", frame_edit))
        .icon("edit").contract(&FRAME_EDIT_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("frame: id; set: {controls?, at?, characteristic?, tolerance_mm?, diameter?, material?, projected_height_mm? (0 removes it), datums?}; dry_run? → what changed. The frame after the change keeps the add rules. One undo step if changed."),
    CommandSpec::new(FRAME_DELETE, "Delete Model Feature Control Frame", crate::checked!("annotation.frame.delete", frame_delete))
        .icon("delete").doc_only().contract(&FRAME_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("frame: id → removed. One undo step."),
    CommandSpec::new(FRAME_INSPECT, "Inspect Model Feature Control Frame", crate::checked!("annotation.frame.inspect", frame_inspect))
        .icon("inspect").noundo().read_only().contract(&FRAME_CONTRACT).output(output_schema_for::<ItemResult>)
        .params("frame: id → the saved record, its text, the faces and edges it references by persistent name, its status (a lost reference reads lost and is kept) and why it needs attention. Read-only."),
    CommandSpec::new(DATUM_ADD, "Add Model Datum Feature", crate::checked!("annotation.datum.add", datum_add))
        .at("SOLID", "INSPECT").icon("drawing_datum").contract(&DATUM_ADD_CONTRACT).output(output_schema_for::<ItemResult>)
        .params("plane: id; controls (as annotation.frame.add); at: [x, y] the middle of the box's lower side, mm on the plane; letters?: one or two capitals without I, O and Q, not used in the component (default: the next free letter); views?: [named views the datum joins, by name] (default none); dry_run? → the datum feature. One undo step."),
    CommandSpec::new(DATUM_EDIT, "Edit Model Datum Feature", crate::checked!("annotation.datum.edit", datum_edit))
        .icon("edit").contract(&DATUM_EDIT_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("datum: id; set: {controls?, at?, letters?}; dry_run? → what changed, and needs_attention: the frames that name its old letters, which no datum has now. Frames are never changed by it. One undo step if changed."),
    CommandSpec::new(DATUM_DELETE, "Delete Model Datum Feature", crate::checked!("annotation.datum.delete", datum_delete))
        .icon("delete").contract(&DATUM_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("datum: id → removed, and needs_attention: the frames that name its letters, which stay and need attention. One undo step."),
    CommandSpec::new(DATUM_INSPECT, "Inspect Model Datum Feature", crate::checked!("annotation.datum.inspect", datum_inspect))
        .icon("inspect").noundo().read_only().contract(&DATUM_CONTRACT).output(output_schema_for::<ItemResult>)
        .params("datum: id → the saved record, its references, its status, the frames that name its letters. Read-only."),
    CommandSpec::new(STANDARD, "Set Annotation Standard", crate::checked!("annotation.standard", standard))
        .icon("edit").doc_only().contract(&STANDARD_CONTRACT).output(output_schema_for::<StandardResult>)
        .params("component?: id (default 0); standard: iso|asme → the component's GD&T standard, and needs_attention: frames it now refuses. Unset, a design in inches or feet reads as ASME and any other as ISO. One undo step if changed."),
    CommandSpec::new(CHOICES, "Annotation Choices", crate::checked!("annotation.choices", choices_of))
        .icon("inspect").noundo().read_only().contract(&CHOICES_CONTRACT).output(output_schema_for::<ChoicesResult>)
        .params("component?: id; pick: surface (a face or an edge) | size (a size dimension); characteristic → as drawing.gdt.choices: the component's standard, each characteristic with why_not, the options with why_not, needs_datum, the component's datum letters and the next free one. Or, in place of pick, plane: id; controls (as annotation.frame.add); datums?: [{letters}], in the frame's order (default: whichever of the component's fits) → the same for the picked face, edge or dimension itself, read off the exact model: shape (flat_face|cylinder_face|cone_face|sphere_face|torus_face|freeform_face|straight_edge|round_edge|diameter|width|unknown), and on a choice that doesn't fit it why_not and rule (shape_mismatch|self_datum|angle_mismatch|no_datum_axis|zone_shape, as annotation.check names them), or unchecked: why that can't be told. annotation.frame.add still accepts a choice a rule objects to; it refuses only a why_not without a rule. Read-only."),
    CommandSpec::new(LIST, "List Annotations", crate::checked!("annotation.list", list))
        .icon("list").noundo().read_only().contract(&LIST_CONTRACT).output(output_schema_for::<ListResult>)
        .params("component?: id; plane?: id; kind?: frame|datum|dimension → items: [{kind, id, plane, component, record, text, references: [{kind: face|edge, body, name, path}], status, attention, frames}]: every frame, datum and plane dimension, with the faces and edges it references by persistent name. Read-only."),
];

fn json(value: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(EngineError::from)
}

fn has_component(doc: &Document, component: u64) -> bool {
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

/// `offset_mm` as a plane can keep it.
fn check_offset(offset_mm: f64, cmd: &str) -> Result<()> {
    if !offset_mm.is_finite() || offset_mm.abs() > solidcraft_doc::format::MAX_REAL {
        return Err(bad(cmd, "`offset_mm` must be a finite distance"));
    }
    Ok(())
}

/// `base` moved `offset_mm` along its normal, as [`PlaneSource::Plane`] keeps it.
fn offset_plane(base: PlaneRef, offset_mm: f64) -> PlaneSource {
    let plane = if offset_mm == 0.0 { base } else { PlaneRef::Offset { base: Box::new(base), distance: Expr::new(format!("{offset_mm} mm")) } };
    PlaneSource::Plane { plane }
}

/// What `on` names, moved `offset_mm` along its normal, and the name a plane on it gets by itself.
fn source_on(s: &Session, on: &PlaneOnParam, offset_mm: f64, cmd: &str) -> Result<(PlaneSource, String)> {
    Ok(match on {
        PlaneOnParam::Plane(name) => {
            let plane = super::features::plane_param(s, Some(&Value::String(name.clone())), cmd)?;
            (offset_plane(plane, offset_mm), name.clone())
        }
        PlaneOnParam::View(view) => {
            let (x, y, label) = view_axes(view).ok_or_else(|| bad(cmd, "a view is front, back, top, bottom, right or left"))?;
            let plane = Plane { origin: Vec3::new(0.0, 0.0, 0.0), x, y };
            (offset_plane(PlaneRef::Custom { plane }, offset_mm), label.to_owned())
        }
        PlaneOnParam::Face(face) => {
            let named = s.doc.face_reference(&s.model, &face.pick, &face.path).map_err(|e| bad(cmd, e.to_string()))?;
            let (point, normal) = s.doc.face_plane(&s.model, &face.pick, &face.path).map_err(|e| bad(cmd, e.to_string()))?;
            let plane = <Plane as PlaneGeom>::from_normal(point, normal).ok_or_else(|| bad(cmd, "the face's plane is degenerate"))?;
            let name = format!("Face {}", named.name);
            (PlaneSource::Face { face: named, plane, offset_mm }, name)
        }
    })
}

/// How far `on` lies from what it lies on, in mm: the distance [`offset_plane`] wrote.
pub fn plane_offset(on: &PlaneSource) -> f64 {
    match on {
        PlaneSource::Face { offset_mm, .. } => *offset_mm,
        PlaneSource::Plane { plane } => written_offset(plane).map_or(0.0, |(_, d)| d),
    }
}

/// The plane [`offset_plane`] moved, and how far. None for one it didn't.
fn written_offset(plane: &PlaneRef) -> Option<(&PlaneRef, f64)> {
    let PlaneRef::Offset { base, distance } = plane else { return None };
    Some((base, distance.as_str().strip_suffix(" mm")?.parse().ok()?))
}

/// `on` with its distance from what it lies on set to `offset_mm`.
fn with_offset(on: &PlaneSource, offset_mm: f64) -> PlaneSource {
    match on {
        PlaneSource::Face { face, plane, .. } => PlaneSource::Face { face: face.clone(), plane: *plane, offset_mm },
        PlaneSource::Plane { plane } => offset_plane(written_offset(plane).map_or(plane, |(base, _)| base).clone(), offset_mm),
    }
}

fn plane_add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: PlaneAddParams = crate::schema::read(PLANE_ADD, p)?;
    if !has_component(&s.doc, request.component) {
        return Err(bad(PLANE_ADD, format!("no component {}", request.component)));
    }
    check_offset(request.offset_mm, PLANE_ADD)?;
    let (on, default_name) = source_on(s, &request.on, request.offset_mm, PLANE_ADD)?;
    let name = request.name.unwrap_or(default_name);
    check_name(&name).map_err(|e| bad(PLANE_ADD, e.to_string()))?;
    let id = s.doc_mut().allocate_id()?;
    let plane = AnnotationPlane {
        id,
        component: request.component,
        name,
        on,
        sketch: solidcraft_sketch::Sketch::new(),
        frames: Vec::new(),
        datums: Vec::new(),
        hidden: false,
    };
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
    let mut new = old.clone();
    if let Some(name) = request.set.name {
        check_name(&name).map_err(|e| bad(PLANE_EDIT, e.to_string()))?;
        new.name = name;
    }
    if let Some(hidden) = request.set.hidden {
        new.hidden = hidden;
    }
    let offset_mm = request.set.offset_mm.unwrap_or_else(|| plane_offset(&old.on));
    check_offset(offset_mm, PLANE_EDIT)?;
    let on = match &request.set.on {
        Some(on) => source_on(s, on, offset_mm, PLANE_EDIT)?.0,
        None if request.set.offset_mm.is_some() => with_offset(&old.on, offset_mm),
        None => old.on.clone(),
    };
    if on != old.on {
        put_on(s, old, &mut new, on)?;
    }
    let changed: Vec<String> = [("on", new.on != old.on), ("name", new.name != old.name), ("hidden", new.hidden != old.hidden)]
        .into_iter()
        .filter(|(_, differs)| *differs)
        .map(|(field, _)| field.to_owned())
        .collect();
    if !changed.is_empty() {
        let mut probe = s.doc.annotations.clone();
        if let Some(slot) = probe.plane_mut(id) {
            *slot = new;
        }
        probe.validate().map_err(|e| bad(PLANE_EDIT, e.to_string()))?;
        if !request.dry_run {
            s.doc_mut().annotations = probe;
        }
    }
    json(ChangeResult { id, changed, needs_attention: Vec::new(), dry_run: request.dry_run })
}

/// Lay `new`, a copy of `old`, on `on`, with all that is on it: each frame and datum goes to the
/// nearest place on the plane there, and each dimension is measured again. Refused when a dimension
/// would read another value there or lose what it measures: a value never changes unasked. One that is
/// lost now can't be compared, so it is kept as saved where the plane is only set back, and the plane is
/// not turned meanwhile.
fn put_on(s: &Session, old: &AnnotationPlane, new: &mut AnnotationPlane, on: PlaneSource) -> Result<()> {
    new.on = on;
    if let Status::Lost(why, _) = s.doc.annotation_plane_status(&s.model, new) {
        return Err(bad(PLANE_EDIT, why));
    }
    let (vals, state) = (s.doc.evaluation_values(), s.model.state());
    let to = s.doc.annotation_plane_frame(&vals, &state, new).map_err(|e| bad(PLANE_EDIT, e.to_string()))?;
    let before = plane_now(s, old);
    let text = |sketch: &solidcraft_sketch::Sketch, c| plane_dimension_text(sketch, c, &s.doc.units);
    // A plane whose own place is lost keeps what is on it where it was on the plane.
    if let Ok(from) = s.doc.annotation_plane_frame(&vals, &state, old) {
        for at in new.frames.iter_mut().map(|f| &mut f.at).chain(new.datums.iter_mut().map(|d| &mut d.at)) {
            *at = moved_to(&from, &to, *at);
        }
        if from.x.dist(to.x).max(from.y.dist(to.y)) <= SAME_DIRECTION {
            // What is kept of a lost dimension stays where it was in the model.
            for p in &mut new.sketch.points {
                let [x, y] = moved_to(&from, &to, [p.pos.x, p.pos.y]);
                p.pos = Vec2::new(x, y);
            }
        } else if !before.lost.is_empty() {
            let lost = old.sketch.constraints.iter().filter(|c| before.is_lost(&c.id));
            let lost: Vec<String> = lost.map(|c| text(&old.sketch, c)).collect();
            return Err(bad(
                PLANE_EDIT,
                format!(
                    "{} can't be measured now, so what it would read there can't be told: bring its geometry back first, or change only the offset",
                    lost.join(", ")
                ),
            ));
        }
    }
    let saved = new.sketch.clone();
    let mut doc = (*s.doc).clone();
    if let Some(slot) = doc.annotations.plane_mut(new.id) {
        *slot = new.clone();
    }
    let after = plane_now_in(s, &doc, new);
    let changed: Vec<String> = old
        .sketch
        .constraints
        .iter()
        .filter(|c| c.kind.is_dimension() && !before.is_lost(&c.id))
        .filter_map(|c| {
            let was = before.sketch.constraints.iter().find(|n| n.id == c.id)?;
            let now = after.sketch.constraints.iter().find(|n| n.id == c.id).filter(|_| !after.is_lost(&c.id));
            let same = now.is_some_and(|n| match (was.kind.value(), n.kind.value()) {
                (Some(a), Some(b)) => (a - b).abs() <= SAME_VALUE,
                (a, b) => a == b,
            });
            (!same).then(|| match now {
                Some(n) => format!("{} would read {}", text(&before.sketch, was), text(&after.sketch, n)),
                None => format!("{} can't be measured there", text(&before.sketch, was)),
            })
        })
        .collect();
    if !changed.is_empty() {
        return Err(bad(
            PLANE_EDIT,
            format!("a dimension on the plane reads what the plane sees, and the new place changes it: {}", changed.join(", ")),
        ));
    }
    // As found now it is without a dimension whose geometry is missing: that one stays saved.
    new.sketch = after.sketch;
    new.sketch.keep_dimensions(&saved);
    Ok(())
}

/// How far apart two measurements of one dimension may be and still be the same value, in mm (or
/// radians): what reading the same edges on two planes may differ by.
const SAME_VALUE: f64 = 1e-6;

/// How far apart two unit vectors may be and still be the same direction.
const SAME_DIRECTION: f64 = 1e-9;

/// Where `at` on plane `from` lies on plane `to`: the nearest point there.
fn moved_to(from: &Plane, to: &Plane, at: [f64; 2]) -> [f64; 2] {
    let p = to.to_local(from.to_world(Vec2::new(at[0], at[1])));
    [p.x, p.y]
}

/// Every datum and frame moved is taken off its plane and put on the new one, at the nearest place.
fn move_items(s: &mut Session, p: &Value) -> Result<Value> {
    let request: MoveParams = crate::schema::read(MOVE, p)?;
    if request.items.is_empty() || request.items.len() > crate::view_pmi::MAX_ITEMS {
        return Err(bad(MOVE, format!("`items` must list 1 to {} items", crate::view_pmi::MAX_ITEMS)));
    }
    let target = plane_of(s, request.plane, MOVE)?;
    let (vals, state) = (s.doc.evaluation_values(), s.model.state());
    let to = s.doc.annotation_plane_frame(&vals, &state, &target).map_err(|e| bad(MOVE, e.to_string()))?;
    let mut after = s.doc.annotations.clone();
    let mut moved = Vec::new();
    for item in request.items {
        let (from, word, id, on_dimension) = match &item {
            PmiRef::Datum { id } => {
                let found = after.datum(*id).map(|(plane, d)| (plane, "datum", *id, matches!(d.controls, ModelControls::Dimension { .. })));
                found.ok_or_else(|| bad(MOVE, format!("no datum {id}")))?
            }
            PmiRef::Frame { id } => {
                let found = after.frame(*id).map(|(plane, f)| (plane, "frame", *id, matches!(f.controls, ModelControls::Dimension { .. })));
                found.ok_or_else(|| bad(MOVE, format!("no feature control frame {id}")))?
            }
            PmiRef::Dimension { id, .. } => {
                return Err(bad(MOVE, format!("dimension `{id}` measures what its plane sees, so it stays there")));
            }
        };
        if from.id == target.id {
            continue;
        }
        if from.component != target.component {
            return Err(bad(
                MOVE,
                format!("{word} {id} is in component {}, and plane {} in component {}", from.component, target.id, target.component),
            ));
        }
        if on_dimension {
            return Err(bad(MOVE, format!("{word} {id} is on a dimension, so it stays on the plane with it")));
        }
        let (from_id, from) = (from.id, s.doc.annotation_plane_frame(&vals, &state, from).ok());
        // From a plane whose own place is lost, it goes to the same place on the new one.
        let place = |at| from.as_ref().map_or(at, |from| moved_to(from, &to, at));
        let Some(plane) = after.plane_mut(from_id) else { continue };
        let frame = plane.frames.iter().position(|f| word == "frame" && f.id == id).map(|i| plane.frames.remove(i));
        let datum = plane.datums.iter().position(|d| word == "datum" && d.id == id).map(|i| plane.datums.remove(i));
        let Some(plane) = after.plane_mut(target.id) else { continue };
        plane.frames.extend(frame.map(|f| ModelFrame { at: place(f.at), ..f }));
        plane.datums.extend(datum.map(|d| ModelDatum { at: place(d.at), ..d }));
        moved.push(item);
    }
    after.validate().map_err(|e| bad(MOVE, e.to_string()))?;
    if !request.dry_run && !moved.is_empty() {
        s.doc_mut().annotations = after;
    }
    json(MoveResult { plane: request.plane, moved, dry_run: request.dry_run })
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
    let (status, _) = s.doc.resolve_model_controls(&s.model, plane, &controls);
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
    crate::view_pmi::named(s, &request.views).map_err(|e| bad(FRAME_ADD, e))?;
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
    let frame = ModelFrame { id, controls, at: request.at, characteristic: request.characteristic.0, zone, datums };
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
    crate::view_pmi::add(s, &request.views, &[PmiPick::Item(PmiRef::Frame { id })]).map_err(|e| bad(FRAME_ADD, e))?;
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
    let changed: Vec<String> = [
        ("controls", new.controls != old.controls),
        ("at", new.at != old.at),
        ("characteristic", new.characteristic != old.characteristic),
        ("zone", new.zone != old.zone),
        ("datums", new.datums != old.datums),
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
fn references(controls: &ModelControls) -> Vec<ReferenceResult> {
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
/// is lost with what the dimension measures: only then is `now`, the plane as [`plane_now`] finds it,
/// asked for.
pub(super) fn reference_status<'n>(s: &Session, plane: &AnnotationPlane, now: impl FnOnce() -> &'n PlaneNow, controls: &ModelControls) -> Status {
    match (s.doc.resolve_model_controls(&s.model, plane, controls).0, controls) {
        (Status::Ok, ModelControls::Dimension { constraint }) if now().is_lost(constraint) => {
            Status::Lost("what its dimension measures is gone from the model".into(), Vec::new())
        }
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
        plane: plane.id,
        component: plane.component,
        record: json(frame)?,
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
    crate::view_pmi::named(s, &request.views).map_err(|e| bad(DATUM_ADD, e))?;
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
    crate::view_pmi::add(s, &request.views, &[PmiPick::Item(PmiRef::Datum { id })]).map_err(|e| bad(DATUM_ADD, e))?;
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
        plane: plane.id,
        component: plane.component,
        record: json(datum)?,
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
    let (component, wanted) = (request.component, request.standard.0);
    if !has_component(&s.doc, component) {
        return Err(bad(STANDARD, format!("no component {component}")));
    }
    let changed = s.doc.annotations.standards.get(&component) != Some(&wanted);
    let refused = |a: &solidcraft_doc::annotations::Annotations, units: &str| -> Vec<u64> {
        a.findings(units)
            .into_iter()
            .filter_map(|f| match f {
                Attention::InvalidFrame { frame, .. } => Some(frame),
                _ => None,
            })
            .collect()
    };
    let before = refused(&s.doc.annotations, &s.doc.units);
    if changed {
        s.doc_mut().annotations.standards.insert(component, wanted);
    }
    let after = refused(&s.doc.annotations, &s.doc.units);
    let needs_attention = after.into_iter().filter(|id| !before.contains(id)).collect();
    json(StandardResult { component, standard: standard_word(wanted).into(), changed, needs_attention })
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
                let links = dimension_links(sketch, c);
                let gone = now.is_lost(&c.id);
                let measured = solidcraft_sketch::measure_dimension(sketch, &c.kind);
                let mut attention = Vec::new();
                if gone {
                    attention.push("what it measures is gone from the model".to_owned());
                }
                items.push(ItemResult {
                    kind: "dimension".into(),
                    id: c.id.clone().into(),
                    plane: plane.id,
                    component: plane.component,
                    record: json(c)?,
                    text: measured.map(|v| dimension_text(c, v, scale)),
                    references: links.iter().filter_map(|l| link_reference(l)).collect(),
                    status: if gone { "lost".into() } else { plane_status.into() },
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
    json(ListResult { items })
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
}

impl PlaneNow {
    /// Dimension `constraint` measures geometry the model no longer has.
    pub fn is_lost(&self, constraint: &str) -> bool {
        self.lost.iter().any(|c| c == constraint)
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
}

/// [`PlaneNow`] for `plane`.
pub fn plane_now(s: &Session, plane: &AnnotationPlane) -> PlaneNow {
    plane_now_in(s, &s.doc, plane)
}

/// [`PlaneNow`] for `plane` of `doc`, the design or a copy of it with the plane changed.
fn plane_now_in(s: &Session, doc: &Document, plane: &AnnotationPlane) -> PlaneNow {
    let mut sketch = plane.sketch.clone();
    let mut lost = Vec::new();
    let _ = super::sketch_project::refresh_detail(s, doc, plane.id, &mut sketch, &mut lost);
    // Every dimension on a plane is driven: each reads what it measures on the geometry as found
    // now, whether or not the refresh solved the sketch.
    let measured: Vec<(usize, f64)> = sketch
        .constraints
        .iter()
        .enumerate()
        .filter(|(_, c)| c.driven && c.kind.is_dimension())
        .filter_map(|(i, c)| solidcraft_sketch::measure_dimension(&sketch, &c.kind).map(|v| (i, v)))
        .collect();
    for (i, v) in measured {
        if let Some(c) = sketch.constraints.get_mut(i) {
            c.kind.set_value(v);
        }
    }
    // A link that can't be read for another reason than its name, such as the placed part it was
    // picked on being deleted, is only marked, and keeps its last geometry.
    let marked = sketch.links.iter().filter(|l| l.lost).map(|l| l.id.as_str());
    let lost_links: Vec<&str> = lost.iter().map(|l| l.link.as_str()).chain(marked).collect();
    let is_lost = |saved: &solidcraft_sketch::Constraint| match sketch.constraints.iter().find(|c| c.id == saved.id) {
        Some(c) => dimension_links(&sketch, c).iter().any(|l| lost_links.contains(&l.id.as_str())),
        // What it measures went from an outline that is found again without it.
        None => true,
    };
    let lost = plane.sketch.constraints.iter().filter(|c| c.kind.is_dimension() && is_lost(c)).map(|c| c.id.clone()).collect();
    PlaneNow { sketch, lost }
}

/// The links (projected model geometry) dimension `c` of `sketch` measures.
fn dimension_links<'a>(sketch: &'a solidcraft_sketch::Sketch, c: &solidcraft_sketch::Constraint) -> Vec<&'a solidcraft_sketch::Link> {
    let (points, curves) = c.kind.indices();
    let mut ids: Vec<&str> = curves.iter().filter_map(|i| sketch.curves.get(*i).and_then(|cu| cu.link.as_deref())).collect();
    ids.extend(points.iter().chain(sketch.constraint_points(&c.kind).iter()).filter_map(|i| sketch.points.get(*i).and_then(|p| p.link.as_deref())));
    ids.sort_unstable();
    ids.dedup();
    sketch.links.iter().filter(|l| ids.contains(&l.id.as_str())).collect()
}

/// The face or edge `link` projects, by persistent name, when it names one.
fn link_reference(link: &solidcraft_sketch::Link) -> Option<ReferenceResult> {
    use solidcraft_sketch::LinkSource;
    let (kind, body) = match &link.source {
        LinkSource::Edge { body, .. } => ("edge", body),
        LinkSource::Face { body, .. } => ("face", body),
        _ => return None,
    };
    let name = match kind {
        "edge" => link.edge_name.clone().or_else(|| link.curve_edges.first().cloned()),
        _ => link.face_name.clone(),
    }?;
    Some(ReferenceResult { kind: kind.into(), body: body.clone(), name, path: Vec::new() }).filter(|r| !r.name.is_empty())
}

/// The text of dimension `c`, an annotation plane's, measured in `sketch` as it is, in a design in
/// `units`: as `annotation.list` gives it.
pub fn plane_dimension_text(sketch: &solidcraft_sketch::Sketch, c: &solidcraft_sketch::Constraint, units: &str) -> String {
    let scale = solidcraft_doc::display_units::unit_scale(units).0;
    solidcraft_sketch::measure_dimension(sketch, &c.kind).map(|v| dimension_text(c, v, scale)).unwrap_or_default()
}

/// A plane dimension's text: its measured number (in the design's length unit, `scale` per mm, as the
/// window shows it, or degrees for an angle; ⌀ for a diameter, R for a radius), then its tolerance as
/// the view shows it.
fn dimension_text(c: &solidcraft_sketch::Constraint, value: f64, scale: f64) -> String {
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

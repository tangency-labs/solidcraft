//! GD&T on a drawing (#26059): feature control frames and datum features on its views, and the
//! drawing's ISO or ASME choice. The grammar is #7362's ([`solidcraft_geom::gdt`]); the record and
//! what needs attention are [`solidcraft_doc::drawing::gdt`]'s.
//!
//! Adding or editing refuses a frame its standard or pick refuses, and a datum letter no datum
//! feature has, so a frame is right when it is made. What later breaks one (a datum feature deleted
//! or given another letter, the standard changed, a lost reference) never deletes or changes the
//! frame: the reply lists the frames that now need attention, and so does `drawing.check`.
//!
//! A frame of position or concentricity picked by a rim or the wall of a whole round hole or boss
//! controls its axis (#35507), as it would on its size dimension; any other frame reads the same pick
//! as the surface it shows. An edit that changes the characteristic reads the pick again.
//!
//! A pick, and whether what a record names is still there, is read on the design as the record's view
//! draws it ([`ViewSessions`]), as a dimension's is. Whether a frame fits what it is on is judged by the
//! model's rules ([`super::drawing_gdt_rules`]) and only said: `drawing.gdt.choices` before it is made,
//! `drawing.check` after. No frame is refused for it.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::drawing::gdt::{self, Attention, Controls, DatumFeature, FeatureFrame, check_letters, choices};
use solidcraft_doc::ids;
use solidcraft_geom::gdt::{Characteristic, DatumReference, Standard, Zone, ZoneShape};
use solidcraft_kernel::api::Vec2;

use super::CommandSpec;
use super::annotation_rules::{Verdict, choice_lists};
use super::drawing_dimension::{dimension_lines, status_words};
use super::drawing_gdt_rules::{self, Pick};
use super::drawing_view::check_drawn;
use crate::drawing_scene::gdt::{Laid, datum_on_sheet, frame_on_sheet};
use crate::drawing_view::{ViewOnSheet, ViewSessions, view_on_sheet};
use crate::params::bad;
use crate::schema::drawing_dimension::ArrowResult;
use crate::schema::drawing_gdt::{
    ChangeResult, ChoicesParams, ChoicesResult, ControlsParam, DatumAddParams, DatumEditParams, DatumParams, DatumRefParam, DatumResult,
    FrameAddParams, FrameEditParams, FrameId, FrameParams, FrameResult, GdtLayoutResult, StandardParams, StandardResult, standard_word,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const FRAME_ADD: &str = "drawing.gdt.frame.add";
const FRAME_EDIT: &str = "drawing.gdt.frame.edit";
const FRAME_INSPECT: &str = "drawing.gdt.frame.inspect";
const FRAME_REMOVE: &str = "drawing.gdt.frame.remove";
const DATUM_ADD: &str = "drawing.gdt.datum.add";
const DATUM_EDIT: &str = "drawing.gdt.datum.edit";
const DATUM_INSPECT: &str = "drawing.gdt.datum.inspect";
const DATUM_REMOVE: &str = "drawing.gdt.datum.remove";
const STANDARD: &str = "drawing.gdt.standard";
const CHOICES: &str = "drawing.gdt.choices";

const FRAME_ADD_CONTRACT: TypedContract<FrameAddParams> = TypedContract::new();
const FRAME_EDIT_CONTRACT: TypedContract<FrameEditParams> = TypedContract::new();
const FRAME_CONTRACT: TypedContract<FrameParams> = TypedContract::new();
const DATUM_ADD_CONTRACT: TypedContract<DatumAddParams> = TypedContract::new();
const DATUM_EDIT_CONTRACT: TypedContract<DatumEditParams> = TypedContract::new();
const DATUM_CONTRACT: TypedContract<DatumParams> = TypedContract::new();
const STANDARD_CONTRACT: TypedContract<StandardParams> = TypedContract::new();
const CHOICES_CONTRACT: TypedContract<ChoicesParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(FRAME_ADD, "Add Feature Control Frame", crate::checked!("drawing.gdt.frame.add", frame_add))
        .icon("new").in_drawing().doc_only().contract(&FRAME_ADD_CONTRACT).output(output_schema_for::<FrameResult>)
        .params("view: id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); controls; at: [x, y] the frame's lower-left corner, paper mm from the view's centre; characteristic: straightness|flatness|roundness|cylindricity|line_profile|surface_profile|parallelism|perpendicularity|angularity|position|concentricity|symmetry|circular_runout|total_runout; tolerance_mm; tolerance_text?: words or a mark right after the number, such as TBD (at most 24 capital letters, digits, spaces and . , - / ( ) *, starting with a letter, a bracket or *; the standard's checks don't read it); diameter?: bool; material?: none|maximum|least; projected_height_mm?; datums?: [{letters, material?}] primary to tertiary, letters of the drawing's datum features; dry_run? → what drawing.gdt.frame.inspect answers for it, its layout on the sheet included. The drawing's standard (drawing.gdt.standard) and the pick decide what is allowed (drawing.gdt.choices): an edge or a face is a surface, a size dimension a feature of size; for position or concentricity, a rim (edge) or the wall (face) of a whole round hole or boss is its axis, a feature of size too, saved as controls {axis: {edge|face}}. One undo step."),
    CommandSpec::new(FRAME_EDIT, "Edit Feature Control Frame", crate::checked!("drawing.gdt.frame.edit", frame_edit))
        .icon("edit").in_drawing().doc_only().contract(&FRAME_EDIT_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("frame: id; set: {controls?, at?, characteristic?, tolerance_mm?, tolerance_text? (\"\" removes it), diameter?, material?, projected_height_mm? (0 removes it), datums?}; dry_run? → what changed, and its layout after the change (drawing.gdt.frame.inspect). The frame after the change keeps the add rules: a changed characteristic reads the pick again (a hole's axis for position or concentricity, else the surface it was picked by). One undo step if changed."),
    CommandSpec::new(FRAME_INSPECT, "Inspect Feature Control Frame", crate::checked!("drawing.gdt.frame.inspect", frame_inspect))
        .icon("inspect").in_drawing().noundo().doc_only().contract(&FRAME_CONTRACT).output(output_schema_for::<FrameResult>)
        .params("frame: id → the saved record, its text, its reference's status and why it needs attention (a datum letter no datum feature has, a grammar the standard or pick refuses, a lost reference), and where its sheet draws it now, layout: {text_box: [4 corners], its box in paper mm from the sheet's lower-left corner: start and end along its foot, then end and start along its top; leaders: [[[x, y], [x, y]]], from what it controls to its box (none on a dimension); arrows: [{tip, points: the unit direction}]}, or layout_why: why it isn't drawn. Read-only."),
    CommandSpec::new(FRAME_REMOVE, "Remove Feature Control Frame", crate::checked!("drawing.gdt.frame.remove", frame_remove))
        .icon("delete").in_drawing().doc_only().contract(&FRAME_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("frame: id → removed. One undo step."),
    CommandSpec::new(DATUM_ADD, "Add Datum Feature", crate::checked!("drawing.gdt.datum.add", datum_add))
        .icon("new").in_drawing().doc_only().contract(&DATUM_ADD_CONTRACT).output(output_schema_for::<DatumResult>)
        .params("view: id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); controls; at: [x, y] the middle of the box's lower side, paper mm from the view's centre; letters?: one or two capitals without I, O and Q, not already used (default: the next free letter); dry_run? → what drawing.gdt.datum.inspect answers for it, its layout on the sheet included. One undo step."),
    CommandSpec::new(DATUM_EDIT, "Edit Datum Feature", crate::checked!("drawing.gdt.datum.edit", datum_edit))
        .icon("edit").in_drawing().doc_only().contract(&DATUM_EDIT_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("datum: id; set: {controls?, at?, letters?}; dry_run? → what changed, its layout after the change (drawing.gdt.datum.inspect), and needs_attention: the frames that name its old letters, which no datum feature has now. Frames are never changed by it. One undo step if changed."),
    CommandSpec::new(DATUM_INSPECT, "Inspect Datum Feature", crate::checked!("drawing.gdt.datum.inspect", datum_inspect))
        .icon("inspect").in_drawing().noundo().doc_only().contract(&DATUM_CONTRACT).output(output_schema_for::<DatumResult>)
        .params("datum: id → the saved record, its reference's status, the frames that name its letters, and where its sheet draws it now, layout: {text_box: [4 corners], its box in paper mm from the sheet's lower-left corner: start and end along its foot, then end and start along its top; leaders: [[[x, y], [x, y]]], from what it is on to its box; triangle?: [3 corners], its base's ends either side of its apex; arrows: []}, or layout_why: why it isn't drawn, or has no triangle. Read-only."),
    CommandSpec::new(DATUM_REMOVE, "Remove Datum Feature", crate::checked!("drawing.gdt.datum.remove", datum_remove))
        .icon("delete").in_drawing().doc_only().contract(&DATUM_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("datum: id → removed, and needs_attention: the frames that name its letters, which stay and need attention. One undo step."),
    CommandSpec::new(STANDARD, "Set GD&T Standard", crate::checked!("drawing.gdt.standard", standard))
        .icon("edit").in_drawing().doc_only().contract(&STANDARD_CONTRACT).output(output_schema_for::<StandardResult>)
        .params("standard: iso|asme → the drawing's GD&T standard, saved with it, and needs_attention: frames it refuses (concentricity and symmetry are ISO only). Unset, a drawing on an ISO 216 A-size first sheet reads as ISO, any other as ASME; once it has a dimension, a frame or a datum it keeps the one it reads in when its paper changes. One undo step if changed."),
    CommandSpec::new(CHOICES, "GD&T Choices", crate::checked!("drawing.gdt.choices", choices_of))
        .icon("inspect").in_drawing().noundo().doc_only().contract(&CHOICES_CONTRACT).output(output_schema_for::<ChoicesResult>)
        .params("pick: surface (an edge or a face) | diameter (a cylinder's or a circular edge's diameter dimension, which also takes runout, of the surface it measures) | size (any other size dimension), or view and controls as drawing.gdt.frame.add takes them, or frame: a placed frame, for what it controls; characteristic, datums?: [{letters}] the frame would name (default: whichever fits) → the drawing's standard, each characteristic with why_not when the pick or standard refuses it, the options (diameter, material, projected, datums) with why_not, needs_datum, the datum letters on the drawing and the next free one. With controls or frame, read in the view's own configuration and position, also shape (what is picked, on the exact model), and each choice that doesn't fit it has why_not with rule: shape_mismatch, self_datum, angle_mismatch, no_datum_axis or zone_shape, as annotation.choices and drawing.check name them, or unchecked where that can't be told (a frame with a rule against it is still accepted); unclear: {why, shapes} when the line picked could be more than one face, which is no mismatch; model_frames: the model's own frames on that feature, each with its own standard, and other_standard when the drawing's is another. Read-only: nothing is added, and undo has no new step."),
];

fn json(value: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(EngineError::from)
}

/// The design a pick on view `view` of `record` is read on: `s`, or the copy in the view's own
/// configuration, whose faces and edges are the ones the view shows. Another position or an exploded
/// view moves parts and changes none of them, so a pick there is read where the design has the part.
fn picked_on<'a>(s: &'a Session, sessions: &'a mut ViewSessions<'_>, record: &Drawing, view: u64) -> &'a Session {
    let evaluates = record.resolve_view(view).is_ok_and(|view| sessions.choice(&view).evaluates());
    if evaluates { sessions.of_view(record, view) } else { s }
}

/// `controls` as the record saves it, read on view `view` for a frame of `characteristic` (none for a
/// datum feature, [`for_characteristic`]): refused when it names nothing, or a part the view doesn't
/// draw, or a dimension that isn't a size of the same view.
fn read_controls(
    s: &Session,
    record: &Drawing,
    view: u64,
    controls: &ControlsParam,
    characteristic: Option<Characteristic>,
    cmd: &str,
) -> Result<Controls> {
    let mut sessions = ViewSessions::new(s);
    let on = picked_on(s, &mut sessions, record, view);
    let controls = match controls {
        ControlsParam::Edge(edge) => {
            Controls::Edge { edge: on.doc.edge_reference(&on.model, &edge.pick, &edge.path).map_err(|e| bad(cmd, e.to_string()))?, along: None }
        }
        ControlsParam::Face { face, end } => {
            Controls::Face { face: on.doc.face_reference(&on.model, &face.pick, &face.path).map_err(|e| bad(cmd, e.to_string()))?, end: *end }
        }
        ControlsParam::Dimension(id) => {
            let dimension = record.dimension(id.0).ok_or_else(|| bad(cmd, format!("the drawing has no dimension {}", ids::encode(id.0))))?;
            if dimension.view != view {
                return Err(bad(cmd, "a dimension it controls is in its own view"));
            }
            if !gdt::is_size(&dimension.kind) {
                return Err(bad(cmd, "a frame or datum goes on a size dimension, not an angle or a set"));
            }
            Controls::Dimension(id.0)
        }
    };
    let controls = match characteristic {
        Some(c) => for_characteristic(on, controls, c),
        None => controls,
    };
    if let Some(reference) = controls.reference() {
        check_drawn(s, record, view, [reference], cmd)?;
    }
    let (status, _) = on.doc.resolve_controls(&on.model, record, &controls);
    if !matches!(status, Status::Ok) {
        let (word, why, _) = status_words(status);
        return Err(bad(cmd, why.unwrap_or_else(|| format!("the reference is {word}"))));
    }
    Ok(controls)
}

/// What a frame of `characteristic` controls with `controls`: for position or concentricity
/// ([`gdt::axis_takes`]) a rim or the wall of a whole round hole or boss stands for its axis; for any
/// other an axis is the rim or outline it was picked by again. Anything else stays as it is.
fn for_characteristic(s: &Session, controls: Controls, characteristic: Characteristic) -> Controls {
    match &controls {
        Controls::Axis(_) if !gdt::axis_takes(characteristic) => controls.surface(),
        Controls::Edge { .. } | Controls::Face { .. } if gdt::axis_takes(characteristic) => {
            match controls.reference().map(|r| s.doc.whole_round(&s.model, r)) {
                Some(Ok(())) => controls.axis(),
                _ => controls,
            }
        }
        _ => controls,
    }
}

/// The frame's grammar in the drawing's standard, refused with the rules' words. When the only
/// thing wrong is that its edge or outline is a surface (the frame would stand on an axis), the
/// refusal also says why that pick is no whole round hole's or boss's.
fn check_frame(s: &Session, record: &Drawing, frame: &FeatureFrame, cmd: &str) -> Result<()> {
    let Err(mut why) = record.check_frame(frame) else { return Ok(()) };
    let surface = matches!(frame.controls, Controls::Edge { .. } | Controls::Face { .. });
    let as_axis = FeatureFrame { controls: frame.controls.axis(), ..frame.clone() };
    if surface
        && record.check_frame(&as_axis).is_ok()
        && let Some(Err(status)) = frame.controls.reference().map(|r| {
            let mut sessions = ViewSessions::new(s);
            let on = sessions.of_view(record, frame.view);
            on.doc.whole_round(&on.model, r)
        })
    {
        let (word, reason, _) = status_words(status);
        why = format!("{why}: {}", reason.unwrap_or_else(|| format!("the pick is {word}")));
    }
    Err(bad(cmd, why))
}

fn datums(record: &Drawing, given: &[DatumRefParam], cmd: &str) -> Result<Vec<DatumReference>> {
    given
        .iter()
        .map(|d| {
            check_letters(&d.letters).map_err(|e| bad(cmd, e.to_string()))?;
            if record.datum_lettered(&d.letters).is_none() {
                return Err(bad(cmd, format!("no datum feature on the drawing is lettered {}: add it first (drawing.gdt.datum.add)", d.letters)));
            }
            Ok(DatumReference { identifier: d.letters.clone(), material: d.material.and_then(|m| m.modifier()) })
        })
        .collect()
}

/// The text given to stand beside a tolerance, without spaces around it, or why it can't.
fn beside_tolerance(text: &str, cmd: &str) -> Result<String> {
    let text = text.trim();
    solidcraft_geom::gdt::check_tolerance_text(text).map_err(|e| bad(cmd, e.0))?;
    Ok(text.to_owned())
}

fn frame_add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: FrameAddParams = crate::schema::read(FRAME_ADD, p)?;
    let record = s.drawing(FRAME_ADD)?.clone();
    let view = request.view.resolve(s, FRAME_ADD)?;
    record.view(view).ok_or_else(|| bad(FRAME_ADD, format!("the drawing has no view {}", ids::encode(view))))?;
    let controls = read_controls(s, &record, view, &request.controls, Some(request.characteristic.0), FRAME_ADD)?;
    let zone = Zone {
        value_mm: request.tolerance_mm,
        shape: if request.diameter { ZoneShape::Diameter } else { ZoneShape::Width },
        material: request.material.and_then(|m| m.modifier()),
        projected_height_mm: request.projected_height_mm,
    };
    let tolerance_text = beside_tolerance(request.tolerance_text.as_deref().unwrap_or_default(), FRAME_ADD)?;
    let datums = datums(&record, &request.datums, FRAME_ADD)?;
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(FRAME_ADD, e.to_string()))?;
    let frame = FeatureFrame { id, view, controls, at: request.at, characteristic: request.characteristic.0, zone, tolerance_text, datums };
    check_frame(s, &record, &frame, FRAME_ADD)?;
    let mut probe = (*record).clone();
    probe.feature_frames.add([Arc::new(frame.clone())]);
    probe.validate().map_err(|e| bad(FRAME_ADD, e.to_string()))?;
    if request.dry_run {
        let mut reply = frame_reply(s, &probe, id)?;
        reply.dry_run = true;
        return json(reply);
    }
    s.edit_drawing(FRAME_ADD, |d| {
        d.feature_frames.add([Arc::new(frame)]);
        Ok(())
    })?;
    json(frame_reply(s, s.drawing(FRAME_ADD)?, id)?)
}

fn frame_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: FrameEditParams = crate::schema::read(FRAME_EDIT, p)?;
    let id = request.frame.0;
    let record = s.drawing(FRAME_EDIT)?.clone();
    let old = record.feature_frame(id).ok_or_else(|| bad(FRAME_EDIT, format!("no feature control frame {}", ids::encode(id))))?;
    let set = &request.set;
    let mut new = old.clone();
    let mut changed = Vec::new();
    // The pick is read for the characteristic the frame has after the edit.
    let characteristic = set.characteristic.map_or(old.characteristic, |c| c.0);
    if let Some(controls) = &set.controls {
        new.controls = read_controls(s, &record, old.view, controls, Some(characteristic), FRAME_EDIT)?;
    } else if characteristic != old.characteristic {
        // Only a new characteristic reads the saved pick again: giving the one it has (as the
        // panel does on a move) never changes what an older frame controls; a new pick does.
        new.controls = for_characteristic(ViewSessions::new(s).of_view(&record, old.view), old.controls.clone(), characteristic);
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
    if let Some(text) = &set.tolerance_text {
        new.tolerance_text = beside_tolerance(text, FRAME_EDIT)?;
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
        new.datums = datums(&record, given, FRAME_EDIT)?;
    }
    for (field, differs) in [
        ("controls", new.controls != old.controls),
        ("at", new.at != old.at),
        ("characteristic", new.characteristic != old.characteristic),
        ("zone", new.zone != old.zone),
        ("tolerance_text", new.tolerance_text != old.tolerance_text),
        ("datums", new.datums != old.datums),
    ] {
        if differs {
            changed.push(field.to_owned());
        }
    }
    check_frame(s, &record, &new, FRAME_EDIT)?;
    let put = |d: &mut Drawing| -> Result<()> {
        let index = d.feature_frames.index_of(id).ok_or_else(|| bad(FRAME_EDIT, "the frame no longer exists"))?;
        if let Some(slot) = d.feature_frames.get_mut(index) {
            *slot = Arc::new(new);
        }
        Ok(())
    };
    let edited = !request.dry_run && !changed.is_empty();
    let after = edited_drawing(s, &record, edited, FRAME_EDIT, put)?;
    let frame = after.feature_frame(id).ok_or_else(|| bad(FRAME_EDIT, "the frame no longer exists"))?;
    let (layout, layout_why) = frame_layout(s, &after, frame);
    json(ChangeResult { id: ids::encode(id), changed, needs_attention: Vec::new(), layout, layout_why, dry_run: request.dry_run })
}

/// The open drawing `record` with `put`'s change made: in the session, one undo step, when `keep`,
/// else on a copy checked as the session's is.
fn edited_drawing(
    s: &mut Session,
    record: &Arc<Drawing>,
    keep: bool,
    cmd: &str,
    put: impl FnOnce(&mut Drawing) -> Result<()>,
) -> Result<Arc<Drawing>> {
    if keep {
        s.edit_drawing(cmd, put)?;
        return Ok(s.drawing(cmd)?.clone());
    }
    let mut copy = (**record).clone();
    put(&mut copy)?;
    copy.validate().map_err(|e| bad(cmd, e.to_string()))?;
    Ok(Arc::new(copy))
}

fn frame_remove(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<FrameParams>(FRAME_REMOVE, p)?.frame.0;
    s.edit_drawing(FRAME_REMOVE, |d| {
        let index = d.feature_frames.index_of(id).ok_or_else(|| bad(FRAME_REMOVE, format!("no feature control frame {}", ids::encode(id))))?;
        d.feature_frames.remove(index);
        Ok(())
    })?;
    json(ChangeResult {
        id: ids::encode(id),
        changed: vec!["removed".into()],
        needs_attention: Vec::new(),
        layout: None,
        layout_why: None,
        dry_run: false,
    })
}

fn frame_inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<FrameParams>(FRAME_INSPECT, p)?.frame.0;
    json(frame_reply(s, s.drawing(FRAME_INSPECT)?, id)?)
}

/// Why each GD&T record of `d` needs attention, in a sentence, by its id: its reference's status
/// first, then [`Drawing::gdt_findings`].
pub fn attention(s: &Session, d: &Drawing) -> Vec<(u64, String)> {
    let (mut out, mut sessions) = (Vec::new(), ViewSessions::new(s));
    let mut reference = |view: u64, controls: &Controls| match status_on(&mut sessions, d, view, controls) {
        Status::Ok | Status::Overridden => None,
        status => {
            let (word, why, _) = status_words(status);
            Some(why.unwrap_or_else(|| format!("its reference is {word}")))
        }
    };
    for f in &d.feature_frames {
        out.extend(reference(f.view, &f.controls).map(|why| (f.id, why)));
    }
    for datum in &d.datum_features {
        out.extend(reference(datum.view, &datum.controls).map(|why| (datum.id, why)));
    }
    for finding in d.gdt_findings() {
        out.push(match finding {
            Attention::MissingDatum { frame, letters } => (frame, format!("no datum feature on the drawing is lettered {letters}")),
            Attention::InvalidFrame { frame, why } => (frame, why),
            Attention::DuplicateDatum { datum, letters } => (datum, format!("another datum feature is lettered {letters} too")),
        });
    }
    out
}

/// Where what a record on view `view` of `d` controls stands, on the design as that view draws it.
fn status_on(sessions: &mut ViewSessions, d: &Drawing, view: u64, controls: &Controls) -> Status {
    let on = sessions.of_view(d, view);
    on.doc.resolve_controls(&on.model, d, controls).0
}

/// Where frame `frame` of `d` sits on its sheet now, as the sheet draws it ([`frame_on_sheet`]), or
/// none and why.
fn frame_layout(s: &Session, d: &Drawing, frame: &FeatureFrame) -> (Option<GdtLayoutResult>, Option<String>) {
    let laid = view_on_sheet(s, d, frame.view, false, FRAME_INSPECT)
        .map_err(str::to_owned)
        .and_then(|on| frame_on_sheet(s, d, frame, &on).map(|laid| layout_result(&laid, &on)));
    match laid {
        Ok(layout) => (Some(layout), None),
        Err(why) => (None, Some(why)),
    }
}

/// [`frame_layout`] for datum feature `datum`. One on a dimension that has no dimension line to put
/// its triangle on keeps its box, and says why.
fn datum_layout(s: &Session, d: &Drawing, datum: &DatumFeature) -> (Option<GdtLayoutResult>, Option<String>) {
    let on = match view_on_sheet(s, d, datum.view, false, DATUM_INSPECT) {
        Ok(on) => on,
        Err(why) => return (None, Some(why.to_owned())),
    };
    let (lines, why) = match datum.controls.dimension().map(|id| dimension_lines(s, d, id)) {
        Some(Ok(lines)) => (Some(lines), None),
        Some(Err(why)) => (None, Some(why.unwrap_or_else(|| "the dimension it is on isn't drawn".to_owned()))),
        None => (None, None),
    };
    match datum_on_sheet(s, d, datum, &on, lines.as_deref()) {
        Ok(laid) => (Some(layout_result(&laid, &on)), why),
        Err(why) => (None, Some(why)),
    }
}

/// `laid`, from its view's centre, on the sheet its view stands on as `on` says.
fn layout_result(laid: &Laid, on: &ViewOnSheet) -> GdtLayoutResult {
    // Each point plus the centre, as the sheet moves the group, so the two are the same numbers.
    let at = |p: Vec2| {
        let p = p + on.centre;
        [p.x, p.y]
    };
    GdtLayoutResult {
        text_box: laid.corners.map(at),
        leaders: laid.leader.iter().map(|line| line.map(at).to_vec()).collect(),
        arrows: laid.arrow.iter().map(|(tip, dir)| ArrowResult { tip: at(*tip), points: [dir.x, dir.y], end: None }).collect(),
        triangle: laid.triangle.map(|corners| corners.map(at)),
    }
}

fn frame_reply(s: &Session, d: &Drawing, id: u64) -> Result<FrameResult> {
    let frame = d.feature_frame(id).ok_or_else(|| bad(FRAME_INSPECT, format!("no feature control frame {}", ids::encode(id))))?;
    let standard = d.gdt_standard_in_use();
    let (status, ..) = status_words(status_on(&mut ViewSessions::new(s), d, frame.view, &frame.controls));
    let (layout, layout_why) = frame_layout(s, d, frame);
    Ok(FrameResult {
        frame: ids::encode(id),
        view: ids::encode(frame.view),
        record: json(frame)?,
        standard: standard_word(standard).into(),
        text: frame.check(standard).ok().and_then(|()| frame.frame(standard).text().ok()),
        status: status.into(),
        attention: attention(s, d).into_iter().filter(|(of, _)| *of == id).map(|(_, why)| why).collect(),
        layout,
        layout_why,
        dry_run: false,
    })
}

fn datum_add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: DatumAddParams = crate::schema::read(DATUM_ADD, p)?;
    let record = s.drawing(DATUM_ADD)?.clone();
    let view = request.view.resolve(s, DATUM_ADD)?;
    record.view(view).ok_or_else(|| bad(DATUM_ADD, format!("the drawing has no view {}", ids::encode(view))))?;
    let controls = read_controls(s, &record, view, &request.controls, None, DATUM_ADD)?;
    let letters = match request.letters {
        Some(letters) => letters,
        None => record.next_datum_letter().ok_or_else(|| bad(DATUM_ADD, "every datum letter is taken"))?,
    };
    check_free_letters(&record, &letters, None, DATUM_ADD)?;
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(DATUM_ADD, e.to_string()))?;
    let datum = DatumFeature { id, view, controls, at: request.at, letters };
    let mut probe = (*record).clone();
    probe.datum_features.add([Arc::new(datum.clone())]);
    probe.validate().map_err(|e| bad(DATUM_ADD, e.to_string()))?;
    if request.dry_run {
        let mut reply = datum_reply(s, &probe, id)?;
        reply.dry_run = true;
        return json(reply);
    }
    s.edit_drawing(DATUM_ADD, |d| {
        d.datum_features.add([Arc::new(datum)]);
        Ok(())
    })?;
    json(datum_reply(s, s.drawing(DATUM_ADD)?, id)?)
}

fn check_free_letters(record: &Drawing, letters: &str, except: Option<u64>, cmd: &str) -> Result<()> {
    check_letters(letters).map_err(|e| bad(cmd, e.to_string()))?;
    match record.datum_features.iter().find(|d| d.letters == letters && Some(d.id) != except) {
        Some(_) => Err(bad(cmd, format!("datum {letters} is already on the drawing: choose another letter"))),
        None => Ok(()),
    }
}

/// The frames that name `letters` and that no other datum feature than `gone` would answer.
fn orphaned(d: &Drawing, letters: &str, gone: u64) -> Vec<String> {
    if d.datum_features.iter().any(|other| other.id != gone && other.letters == letters) {
        return Vec::new();
    }
    d.frames_naming(letters).into_iter().map(ids::encode).collect()
}

fn datum_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: DatumEditParams = crate::schema::read(DATUM_EDIT, p)?;
    let id = request.datum.0;
    let record = s.drawing(DATUM_EDIT)?.clone();
    let old = record.datum_feature(id).ok_or_else(|| bad(DATUM_EDIT, format!("no datum feature {}", ids::encode(id))))?;
    let mut new = old.clone();
    if let Some(controls) = &request.set.controls {
        new.controls = read_controls(s, &record, old.view, controls, None, DATUM_EDIT)?;
    }
    if let Some(at) = request.set.at {
        new.at = at;
    }
    let mut needs_attention = Vec::new();
    if let Some(letters) = &request.set.letters
        && *letters != old.letters
    {
        check_free_letters(&record, letters, Some(id), DATUM_EDIT)?;
        needs_attention = orphaned(&record, &old.letters, id);
        new.letters = letters.clone();
    }
    let changed: Vec<String> = [("controls", new.controls != old.controls), ("at", new.at != old.at), ("letters", new.letters != old.letters)]
        .into_iter()
        .filter(|(_, differs)| *differs)
        .map(|(field, _)| field.to_owned())
        .collect();
    let put = |d: &mut Drawing| -> Result<()> {
        let index = d.datum_features.index_of(id).ok_or_else(|| bad(DATUM_EDIT, "the datum feature no longer exists"))?;
        if let Some(slot) = d.datum_features.get_mut(index) {
            *slot = Arc::new(new);
        }
        Ok(())
    };
    let edited = !request.dry_run && !changed.is_empty();
    let after = edited_drawing(s, &record, edited, DATUM_EDIT, put)?;
    let datum = after.datum_feature(id).ok_or_else(|| bad(DATUM_EDIT, "the datum feature no longer exists"))?;
    let (layout, layout_why) = datum_layout(s, &after, datum);
    json(ChangeResult { id: ids::encode(id), changed, needs_attention, layout, layout_why, dry_run: request.dry_run })
}

fn datum_remove(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<DatumParams>(DATUM_REMOVE, p)?.datum.0;
    let record = s.drawing(DATUM_REMOVE)?.clone();
    let datum = record.datum_feature(id).ok_or_else(|| bad(DATUM_REMOVE, format!("no datum feature {}", ids::encode(id))))?;
    let needs_attention = orphaned(&record, &datum.letters, id);
    s.edit_drawing(DATUM_REMOVE, |d| {
        let index = d.datum_features.index_of(id).ok_or_else(|| bad(DATUM_REMOVE, "the datum feature no longer exists"))?;
        d.datum_features.remove(index);
        Ok(())
    })?;
    json(ChangeResult { id: ids::encode(id), changed: vec!["removed".into()], needs_attention, layout: None, layout_why: None, dry_run: false })
}

fn datum_inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<DatumParams>(DATUM_INSPECT, p)?.datum.0;
    json(datum_reply(s, s.drawing(DATUM_INSPECT)?, id)?)
}

fn datum_reply(s: &Session, d: &Drawing, id: u64) -> Result<DatumResult> {
    let datum = d.datum_feature(id).ok_or_else(|| bad(DATUM_INSPECT, format!("no datum feature {}", ids::encode(id))))?;
    let (status, ..) = status_words(status_on(&mut ViewSessions::new(s), d, datum.view, &datum.controls));
    let (layout, layout_why) = datum_layout(s, d, datum);
    Ok(DatumResult {
        datum: ids::encode(id),
        view: ids::encode(datum.view),
        record: json(datum)?,
        letters: datum.letters.clone(),
        status: status.into(),
        attention: attention(s, d).into_iter().filter(|(of, _)| *of == id).map(|(_, why)| why).collect(),
        frames: d.frames_naming(&datum.letters).into_iter().map(ids::encode).collect(),
        layout,
        layout_why,
        dry_run: false,
    })
}

fn standard(s: &mut Session, p: &Value) -> Result<Value> {
    let wanted = crate::schema::read::<StandardParams>(STANDARD, p)?.standard.0;
    let record = s.drawing(STANDARD)?;
    let changed = record.gdt_standard != Some(wanted) || record.keeps_saved_zones();
    let refused = |d: &Drawing| -> Vec<u64> {
        d.gdt_findings().into_iter().filter_map(|f| if let Attention::InvalidFrame { frame, .. } = f { Some(frame) } else { None }).collect()
    };
    let before = refused(record);
    if changed {
        s.edit_drawing(STANDARD, |d| {
            d.gdt_standard = Some(wanted);
            d.use_profile_zones();
            Ok(())
        })?;
    }
    let after = refused(s.drawing(STANDARD)?);
    let needs_attention = after.into_iter().filter(|id| !before.contains(id)).map(ids::encode).collect();
    json(StandardResult { standard: standard_word(wanted).into(), changed, needs_attention })
}

/// `characteristic`'s word, as the record saves it.
pub(super) fn characteristic_word(characteristic: Characteristic) -> String {
    serde_json::to_value(characteristic).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

fn choices_of(s: &mut Session, p: &Value) -> Result<Value> {
    let request: ChoicesParams = crate::schema::read(CHOICES, p)?;
    let d = s.drawing(CHOICES)?;
    let standard: Standard = d.gdt_standard_in_use();
    let characteristic = request.characteristic.0;
    let pick = picked(s, d, &request)?;
    let found = match (&pick, request.pick) {
        (Some(pick), _) => pick.grammar(standard, characteristic),
        (None, Some(kind)) => choices(standard, kind.feature(), characteristic),
        (None, None) => return Err(bad(CHOICES, "give `pick` (surface, diameter or size), or `view` and `controls`, or `frame`")),
    };
    let needs_datum = found.needs_datum;
    let fits = |c: Characteristic, zone: ZoneShape| pick.as_ref().map_or_else(Verdict::default, |pick| pick.fits(standard, c, zone));
    let (characteristics, options) = choice_lists(found, characteristic, fits);
    json(ChoicesResult {
        standard: standard_word(standard).into(),
        shape: pick.as_ref().map(|pick| pick.element(characteristic).word()),
        unclear: pick.as_ref().and_then(Pick::unclear),
        characteristics,
        options,
        needs_datum,
        letters: d.datum_features.iter().map(|datum| datum.letters.clone()).collect(),
        next_letter: d.next_datum_letter(),
        model_frames: pick.map(Pick::into_model_frames).unwrap_or_default(),
    })
}

/// What `request` picks, on the design as its view draws it; `None` when it asks about a kind of pick
/// only.
fn picked(s: &Session, d: &Drawing, request: &ChoicesParams) -> Result<Option<Pick>> {
    let (view, controls) = match (&request.view, &request.controls, request.frame) {
        (Some(view), Some(controls), None) => {
            let view = view.resolve(s, CHOICES)?;
            d.view(view).ok_or_else(|| bad(CHOICES, format!("the drawing has no view {}", ids::encode(view))))?;
            (view, read_controls(s, d, view, controls, None, CHOICES)?)
        }
        (None, None, Some(FrameId(id))) => {
            let frame = d.feature_frame(id).ok_or_else(|| bad(CHOICES, format!("no feature control frame {}", ids::encode(id))))?;
            (frame.view, frame.controls.clone())
        }
        (None, None, None) if request.datums.is_empty() => return Ok(None),
        _ => return Err(bad(CHOICES, "give `view` and `controls` together, or `frame` in place of both, and `datums` with either")),
    };
    if request.pick.is_some_and(|pick| pick.feature() != d.controlled_feature(&controls.surface())) {
        return Err(bad(CHOICES, "`pick` isn't what is picked: leave it out"));
    }
    let letters: Vec<String> = datums(d, &request.datums, CHOICES)?.into_iter().map(|datum| datum.identifier).collect();
    drawing_gdt_rules::pick(s, d, view, &controls, &letters).map(Some).map_err(|why| bad(CHOICES, why))
}

#[cfg(test)]
#[path = "drawing_gdt_tests.rs"]
mod tests;

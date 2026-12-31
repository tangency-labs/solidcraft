//! Sheet-owned sketch lifecycle on the embedded drawing receiver (W38a).
//! Geometry tools reuse cmd::sketch and cmd::sketch_store; there is no second sketcher.
use super::{CommandSpec, sketch_store};
use crate::params::bad;
use crate::schema::{drawing_sketch as contract, output_schema_for};
use crate::{Result, Session, SheetSketchEdit};
use serde::de::DeserializeOwned;
use serde_json::Value;
use solidcraft_doc::drawing::{Owner, SheetSketch};
use solidcraft_doc::ids;
use solidcraft_geom::paper::line::{LineChoice, Weight};
use solidcraft_sketch::Sketch;
use std::sync::Arc;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("drawing.sketch.create", "Create Sheet Sketch", crate::checked!("drawing.sketch.create", create)).begins_edit()
        .in_drawing().enabled(in_drawing_workspace).doc_only().icon("sketch")
        .contract(&contract::CREATE).output(output_schema_for::<contract::Reading>)
        .params("owner: exact sheet or drawing-view id in the open drawing; name?: text; view?: open Sheet tile displaying the owner's sheet. Hosted calls default to the focused or most recent matching Sheet tile and return sketching_view; headless calls omit view and have no tile owner. Creates and enters one sketch: a sheet's in paper XY millimetres, a drawing view's in model millimetres in its plane; one drawing undo step."),
    CommandSpec::new("drawing.sketch.edit", "Edit Sheet Sketch", crate::checked!("drawing.sketch.edit", edit)).begins_edit()
        .in_drawing().enabled(in_drawing_workspace).doc_only().noundo().icon("sketch")
        .contract(&contract::EDIT).output(output_schema_for::<contract::Reading>)
        .params("sketch: exact encoded sketch id in the open drawing; view?: matching open Sheet tile (headless calls omit it). Returns sketching_view for hosted edits, distinct from the encoded drawing view in the reply's view field. Enters that sketch (a sheet's in paper XY millimetres, a drawing view's in model millimetres in its plane) without changing its data or the source design."),
    CommandSpec::new("drawing.sketch.inspect", "Inspect Sheet Sketch", crate::checked!("drawing.sketch.inspect", inspect))
        .in_drawing().doc_only().noundo().icon("inspect")
        .contract(&contract::INSPECT).output(output_schema_for::<contract::Reading>)
        .params("sketch?: exact encoded id, else the active sheet sketch. Reports resolved points in its owner's frame (paper millimetres for a sheet's sketch, model millimetres in the view's plane for a view's), local entity ids and what its lines are drawn with (weights) without adopting the solution."),
    CommandSpec::new("drawing.sketch.line_weight", "Sketch Line Weight", crate::checked!("drawing.sketch.line_weight", line_weight))
        .in_drawing().doc_only().icon("settings")
        .contract(&contract::LINE_WEIGHT).output(output_schema_for::<contract::Reading>)
        .params("sketch: exact encoded sketch id in the open drawing, not being edited and not part of its sheet's format; curves?: [local curve ids] (none: the whole sketch); line: a layer's name (visible, hidden, tangent, centre, dimension, section_line, hatching, section_outline, sketch: drawn as the drawing's weight for it), a width of its own (a number of millimetres from 0.05 to 2.11, or text such as \"0.014 in\"), or null (a curve follows the sketch again, the sketch the drawing's sketch layer). A curve's own choice wins over the sketch's. → the sketch's reading. One drawing undo step, none when nothing changes."),

];

/// A sheet sketch is started or entered only where the sketch tools work on it (#19860): not while
/// the model has the focus ([`Session::model_focus`], the Design and Render workspaces, #19179),
/// where the shared tools, Finish and Cancel work on the model's sketch and would say no sketch is
/// being edited.
fn in_drawing_workspace(s: &Session) -> std::result::Result<(), String> {
    if s.model_focus {
        return Err("a sheet sketch is edited in the Drawing workspace: switch to Drawing first".into());
    }
    Ok(())
}

/// The same refusal, asked before the session finishes an open edit for the command
/// ([`Session::execute`]): refused, `drawing.sketch.create` and `drawing.sketch.edit` leave the
/// model's open sketch as it was.
pub(crate) fn refuse_outside_drawing(s: &Session, spec: &CommandSpec) -> Result<()> {
    if matches!(spec.id, "drawing.sketch.create" | "drawing.sketch.edit") {
        in_drawing_workspace(s).map_err(|why| crate::EngineError::Disabled(spec.id.to_string(), why))?;
    }
    Ok(())
}

fn parsed<T: DeserializeOwned>(cmd: &str, p: &Value) -> Result<T> {
    T::deserialize(p).map_err(|e| bad(cmd, e.to_string()))
}
fn id(cmd: &str, text: &str) -> Result<u64> {
    ids::decode(text).ok_or_else(|| bad(cmd, "an exact encoded drawing object id is required"))
}
fn no_entry(s: &Session, cmd: &str) -> Result<()> {
    if s.active_sheet_sketch.is_some() {
        return Err(bad(cmd, "finish or cancel the sheet sketch before entering another"));
    }
    Ok(())
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.sketch.create";
    let p: contract::Create = parsed(cmd, p)?;
    no_entry(s, cmd)?;
    let owner = s.drawing(cmd)?.clone();
    owner.validate().map_err(|e| bad(cmd, e.to_string()))?;
    // Ids are unique in a drawing, so the id says which kind of owner it is.
    let given = id(cmd, &p.owner)?;
    let place = if owner.sheets.iter().any(|record| record.id == given) {
        Owner::Sheet(given)
    } else if owner.view(given).is_some() {
        Owner::View(given)
    } else {
        return Err(bad(cmd, "the open drawing has no such sheet or view"));
    };
    let sheet = match place {
        Owner::Sheet(sheet) => sheet,
        Owner::View(view) => owner.view(view).map(|record| record.sheet).ok_or_else(|| bad(cmd, "the drawing view's sheet no longer exists"))?,
    };
    let view = s.requested_sheet_view(owner.id, sheet, p.view, cmd)?;
    let name = p.name.unwrap_or_else(|| "Sheet sketch".into());
    // Any object id held by drawing undo/redo must not name a new sketch either.
    let taken: std::collections::BTreeSet<u64> = std::iter::once(owner.as_ref())
        .chain(s.undo.iter().chain(&s.redo).filter_map(|step| step.doc.drawing(owner.id).map(AsRef::as_ref)))
        .flat_map(|drawing| drawing.object_ids())
        .collect();
    let sketch = s.ids.next(&taken).map_err(|e| bad(cmd, e.to_string()))?;
    s.edit_drawing(cmd, |drawing| {
        drawing.sketches.push(Arc::new(SheetSketch {
            id: sketch,
            owner: place,
            name,
            sketch: Sketch::new(),
            format: false,
            weights: Default::default(),
        }));
        Ok(())
    })?;
    s.active_sheet_sketch = Some(Arc::new(SheetSketchEdit { drawing: owner.id, owner: place, view, sketch, original: None }));
    s.clear_selection();
    reading(s, sketch, cmd)
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.sketch.edit";
    let p: contract::Edit = parsed(cmd, p)?;
    let sketch = id(cmd, &p.sketch)?;
    let owner = s.drawing(cmd)?.clone();
    let original = owner.sheet_sketch(sketch).cloned().ok_or_else(|| bad(cmd, "the open drawing has no such sketch"))?;
    if original.format {
        return Err(bad(cmd, "this sketch is part of its sheet's format, so it can't be edited: apply another template to change it"));
    }
    let sheet = owner.sketch_sheet(&original).ok_or_else(|| bad(cmd, "the sketch's sheet no longer exists"))?;
    let requested = p
        .view
        .or_else(|| s.active_sheet_sketch.as_ref().filter(|entry| entry.drawing == owner.id && entry.sketch == sketch).and_then(|entry| entry.view));
    let view = s.requested_sheet_view(owner.id, sheet, requested, cmd)?;
    if let Some(entry) = &s.active_sheet_sketch {
        if entry.drawing == owner.id && entry.sketch == sketch && entry.view == view {
            return reading(s, sketch, cmd); // keep the original cancel boundary
        }
        return Err(bad(cmd, "finish or cancel the sheet sketch before entering another"));
    }
    // Solving first refuses a sketch that can't be edited, before the entry is made. One whose
    // parameter is gone opens at its saved sizes, to be repaired (#39397).
    owner.validate().map_err(|e| bad(cmd, e.to_string()))?;
    owner.open_sheet_sketch(&s.doc, sketch)?;
    s.active_sheet_sketch = Some(Arc::new(SheetSketchEdit { drawing: owner.id, owner: original.owner, view, sketch, original: Some(original) }));
    s.clear_selection();
    s.revision += 1;
    reading(s, sketch, cmd)
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.sketch.inspect";
    let p: contract::Inspect = parsed(cmd, p)?;
    let sketch = match p.sketch {
        Some(text) => id(cmd, &text)?,
        None => sketch_store::sheet_target(s, &Value::Null, cmd)?.sketch,
    };
    reading(s, sketch, cmd)
}

fn line_weight(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.sketch.line_weight";
    let p: contract::LineWeight = parsed(cmd, p)?;
    let sketch = id(cmd, &p.sketch)?;
    let line = match &p.line {
        Value::Null => None,
        Value::String(text) => Some(LineChoice::parse(text).map_err(|why| bad(cmd, format!("`line`: {why}")))?),
        Value::Number(n) => {
            let mm = n.as_f64().ok_or_else(|| bad(cmd, "`line` must be a number"))?;
            Some(LineChoice::Width(Weight::mm(mm).map_err(|why| bad(cmd, format!("`line`: {why}")))?))
        }
        _ => return Err(bad(cmd, "`line` is a layer's name, a width, or null")),
    };
    let owner = s.drawing(cmd)?.clone();
    let record = owner.sheet_sketch(sketch).cloned().ok_or_else(|| bad(cmd, "the open drawing has no such sketch"))?;
    if record.format {
        return Err(bad(cmd, "this sketch is part of its sheet's format, so it can't be changed: apply another template to change it"));
    }
    if s.active_sheet_sketch.as_ref().is_some_and(|entry| entry.drawing == owner.id && entry.sketch == sketch) {
        return Err(bad(cmd, "finish the sketch first, then set its line weight"));
    }
    let mut weights = record.weights.clone();
    match &p.curves {
        None => weights.line = line,
        Some(curves) => {
            for curve in curves {
                if !record.sketch.curves.iter().any(|one| &one.id == curve) {
                    return Err(bad(cmd, format!("the sketch has no curve `{curve}` (drawing.sketch.inspect lists its curves)")));
                }
                match line {
                    Some(line) => weights.curves.insert(curve.clone(), line),
                    None => weights.curves.remove(curve),
                };
            }
        }
    }
    // A curve no longer in the sketch keeps no choice.
    weights.prune(&record.sketch);
    if weights != record.weights {
        s.edit_drawing(cmd, |drawing| {
            let at = drawing.sketches.iter().position(|one| one.id == sketch).ok_or_else(|| bad(cmd, "the open drawing has no such sketch"))?;
            if let Some(one) = drawing.sketches.get_mut(at) {
                Arc::make_mut(one).weights = weights;
            }
            Ok(())
        })?;
    }
    reading(s, sketch, cmd)
}

fn reading(s: &Session, sketch: u64, cmd: &str) -> Result<Value> {
    let owner = s.drawing(cmd)?;
    owner.validate().map_err(|e| bad(cmd, e.to_string()))?;
    let solved = owner.open_sheet_sketch(&s.doc, sketch)?;
    let record = owner.sheet_sketch(sketch).ok_or_else(|| bad(cmd, "the open drawing has no such sketch"))?;
    let reading = contract::Reading {
        drawing: ids::encode(owner.id),
        sheet: ids::encode(solved.sheet),
        view: record.owner.view().map(ids::encode),
        sketching_view: s
            .active_sheet_sketch
            .as_ref()
            .filter(|entry| entry.drawing == owner.id && entry.sketch == sketch)
            .and_then(|entry| entry.view),
        sketch: ids::encode(sketch),
        name: record.name.clone(),
        editing: s
            .active_sheet_sketch
            .as_ref()
            .is_some_and(|active| active.drawing == owner.id && active.owner == record.owner && active.sketch == sketch),
        solved: solved.report.keeps_orientation(),
        dof: solved.report.shown_dof(),
        points: solved
            .sketch
            .points
            .iter()
            .map(|point| contract::Point { id: point.id.clone(), at: [point.pos.x, point.pos.y], fixed: point.fixed })
            .collect(),
        curves: solved.sketch.curves.iter().map(|curve| curve.id.clone()).collect(),
        constraints: solved.sketch.constraints.iter().map(|constraint| constraint.id.clone()).collect(),
        missing_parameters: solved.missing.into_iter().collect(),
        weights: serde_json::to_value(&record.weights).map_err(|e| bad(cmd, e.to_string()))?,
    };
    serde_json::to_value(reading).map_err(|e| bad(cmd, e.to_string()))
}

pub(super) fn finish(s: &mut Session, p: &Value) -> Result<Value> {
    let _: contract::Empty = parsed("sketch.finish", p)?;
    let entry = sketch_store::sheet_target(s, &Value::Null, "sketch.finish")?;
    super::sketch_group::close_on_leaving_checked(s, "sketch.finish")?;
    // A curve the edit took out keeps no line weight (#25625).
    let stale = s.drawing("sketch.finish")?.sheet_sketch(entry.sketch).is_some_and(|record| {
        let mut weights = record.weights.clone();
        weights.prune(&record.sketch)
    });
    if stale {
        s.edit_drawing("sketch.finish", |drawing| {
            if let Some(record) = drawing.sketches.iter_mut().find(|record| record.id == entry.sketch) {
                let record = Arc::make_mut(record);
                record.weights.prune(&record.sketch);
            }
            Ok(())
        })?;
    }
    let mut result = reading(s, entry.sketch, "sketch.finish")?;
    s.active_sheet_sketch = None;
    s.clear_selection();
    s.revision += 1;
    if let Some(object) = result.as_object_mut() {
        object.insert("editing".into(), Value::Bool(false));
        object.remove("sketching_view");
    }
    Ok(result)
}

pub(super) fn cancel(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.cancel";
    let _: contract::Empty = parsed(cmd, p)?;
    let entry = sketch_store::sheet_target(s, &Value::Null, cmd)?;
    let removed = entry.original.is_none();
    // The sheet it is on, read before a new sketch is taken out again.
    let open = s.drawing(cmd)?;
    let sheet = open
        .sheet_sketch(entry.sketch)
        .and_then(|record| open.sketch_sheet(record))
        .ok_or_else(|| bad(cmd, "the edited sheet sketch no longer exists"))?;
    s.edit_drawing(cmd, |drawing| {
        let at = drawing
            .sketches
            .iter()
            .position(|record| record.id == entry.sketch)
            .ok_or_else(|| bad(cmd, "the edited sheet sketch no longer exists"))?;
        match &entry.original {
            Some(original) => {
                let slot = drawing.sketches.get_mut(at).ok_or_else(|| bad(cmd, "the sheet sketch changed while cancelling"))?;
                *slot = original.clone();
            }
            None => {
                drawing.sketches.remove(at);
            }
        }
        Ok(())
    })?;
    s.active_sheet_sketch = None;
    s.clear_selection();
    s.revision += 1;
    serde_json::to_value(contract::Cancelled {
        drawing: ids::encode(entry.drawing),
        sheet: ids::encode(sheet),
        view: entry.owner.view().map(ids::encode),
        sketch: ids::encode(entry.sketch),
        removed,
    })
    .map_err(|e| bad(cmd, e.to_string()))
}

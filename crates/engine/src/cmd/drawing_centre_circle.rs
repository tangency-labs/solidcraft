//! Commands for pitch circles: a centre line circle through three or more holes in one view,
//! with a radial centre line through each hole.

use super::CommandSpec;
use super::drawing_dimension::status_words;
use super::drawing_view::{centre_warning, check_drawn};
use crate::params::bad;
use crate::schema::drawing_centre_circle::{AddParams, ChangeResult, CircleParams, CircleResult, EditParams, HoleResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};
use serde_json::Value;
use solidcraft_doc::drawing::centre_circle::{CentreCircle, MAX_CIRCLE_HOLES, MIN_CIRCLE_HOLES};
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::ids;
use std::sync::Arc;

const ADD: &str = "drawing.center_circle.add";
const EDIT: &str = "drawing.center_circle.edit";
const INSPECT: &str = "drawing.center_circle.inspect";
const REMOVE: &str = "drawing.center_circle.remove";
const ADD_CONTRACT: TypedContract<AddParams> = TypedContract::new();
const EDIT_CONTRACT: TypedContract<EditParams> = TypedContract::new();
const CIRCLE_CONTRACT: TypedContract<CircleParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(ADD, "Add Center Circle", crate::checked!("drawing.center_circle.add", add))
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&ADD_CONTRACT)
        .output(output_schema_for::<CircleResult>)
        .params("view: saved view id; holes: 3 to 1024 rim edge picks, each a circle seen face-on; overshoot_mm: how far each radial line runs past its hole on paper. The hole centres must lie on one circle within the bodies' tolerance: never a best fit. The view must draw the parts and show the assembled design. One undo step."),
    CommandSpec::new(EDIT, "Edit Center Circle", crate::checked!("drawing.center_circle.edit", edit))
        .icon("edit")
        .in_drawing()
        .doc_only()
        .contract(&EDIT_CONTRACT)
        .output(output_schema_for::<ChangeResult>)
        .params("circle: id; overshoot_mm: how far each radial line runs past its hole on paper. One undo step if changed."),
    CommandSpec::new(INSPECT, "Inspect Center Circle", crate::checked!("drawing.center_circle.inspect", inspect))
        .icon("inspect")
        .in_drawing()
        .noundo()
        .doc_only()
        .contract(&CIRCLE_CONTRACT)
        .output(output_schema_for::<CircleResult>)
        .params("circle: id → saved record and the current circle and holes or reference status, with a warning if its view no longer draws a part or draws another configuration or position."),
    CommandSpec::new(REMOVE, "Remove Center Circle", crate::checked!("drawing.center_circle.remove", remove))
        .icon("delete")
        .in_drawing()
        .doc_only()
        .contract(&CIRCLE_CONTRACT)
        .output(output_schema_for::<ChangeResult>)
        .params("circle: id → removed circle. One undo step."),
];

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: AddParams = crate::schema::read(ADD, p)?;
    // Checked before any pick is read, so a hostile list costs nothing.
    if !(MIN_CIRCLE_HOLES..=MAX_CIRCLE_HOLES).contains(&request.holes.len()) {
        return Err(bad(ADD, format!("a centre circle goes through {MIN_CIRCLE_HOLES} to {MAX_CIRCLE_HOLES} holes")));
    }
    let record = s.drawing(ADD)?.clone();
    let view = request.view.0;
    record.view(view).ok_or_else(|| bad(ADD, format!("the drawing has no view {}", ids::encode(view))))?;
    crate::drawing_view::check_centre_view(&record, view, "centre circles", ADD)?;
    let holes = request
        .holes
        .iter()
        .map(|hole| s.doc.edge_reference(&s.model, &hole.pick, &hole.path).map_err(|e| bad(ADD, e.to_string())))
        .collect::<Result<Vec<_>>>()?;
    check_drawn(&record, view, holes.iter().map(|hole| hole.path.as_slice()), ADD)?;
    let id = record.allocate_id(&mut s.ids).map_err(|e| bad(ADD, e.to_string()))?;
    let circle = CentreCircle { id, view, holes, overshoot_mm: request.overshoot_mm };
    let mut probe = (*record).clone();
    probe.add_centre_circles([Arc::new(circle.clone())]);
    probe.validate().map_err(|e| bad(ADD, e.to_string()))?;
    let result = s
        .doc
        .resolve_centre_circles(&s.model, &probe, &[id])
        .map_err(|e| bad(ADD, e.to_string()))?
        .into_iter()
        .next()
        .ok_or_else(|| bad(ADD, "the centre circle could not be resolved"))?;
    if !matches!(&result.status, Status::Ok) {
        let (status, why, _) = status_words(result.status);
        return Err(bad(ADD, why.unwrap_or_else(|| format!("the reference is {status}"))));
    }
    s.edit_drawing(ADD, |d| {
        d.add_centre_circles([Arc::new(circle)]);
        Ok(())
    })?;
    answer(s, ADD, id)
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: EditParams = crate::schema::read(EDIT, p)?;
    let id = request.circle.0;
    let record = s.drawing(EDIT)?;
    let view = record.centre_circle(id).ok_or_else(|| bad(EDIT, format!("no centre circle {}", ids::encode(id))))?.view;
    crate::drawing_view::check_centre_source(record, view, "centre circles", EDIT)?;
    let changed = s.edit_drawing(EDIT, |d| {
        let index = d.centre_circle_index(id).ok_or_else(|| bad(EDIT, format!("no centre circle {}", ids::encode(id))))?;
        let circle = d.centre_circles.get_mut(index).map(Arc::make_mut).ok_or_else(|| bad(EDIT, "centre circle no longer exists"))?;
        if circle.overshoot_mm == request.overshoot_mm {
            return Ok(Vec::new());
        }
        circle.overshoot_mm = request.overshoot_mm;
        Ok(vec!["overshoot_mm".into()])
    })?;
    change_reply(id, changed)
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<CircleParams>(REMOVE, p)?.circle.0;
    s.edit_drawing(REMOVE, |d| {
        let index = d.centre_circle_index(id).ok_or_else(|| bad(REMOVE, format!("no centre circle {}", ids::encode(id))))?;
        d.centre_circles.remove(index);
        Ok(())
    })?;
    change_reply(id, vec!["removed".into()])
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<CircleParams>(INSPECT, p)?.circle.0;
    answer(s, INSPECT, id)
}

fn change_reply(id: u64, changed: Vec<String>) -> Result<Value> {
    serde_json::to_value(ChangeResult { circle: ids::encode(id), changed, param_warnings: Vec::new() }).map_err(EngineError::from)
}

fn answer(s: &Session, cmd: &str, id: u64) -> Result<Value> {
    let d = s.drawing(cmd)?;
    let circle = d.centre_circle(id).ok_or_else(|| bad(cmd, format!("no centre circle {}", ids::encode(id))))?;
    crate::drawing_view::check_centre_source(d, circle.view, "centre circles", cmd)?;
    let r = s
        .doc
        .resolve_centre_circles(&s.model, d, &[id])
        .map_err(|e| bad(cmd, e.to_string()))?
        .into_iter()
        .next()
        .ok_or_else(|| bad(cmd, "the centre circle could not be resolved"))?;
    let (status, why, candidates) = status_words(r.status);
    let found = r.circle.as_ref();
    let reply = CircleResult {
        circle: ids::encode(id),
        view: ids::encode(circle.view),
        record: serde_json::to_value(circle).map_err(EngineError::from)?,
        status: status.into(),
        why,
        centre: found.map(|c| [c.centre.x, c.centre.y, c.centre.z]),
        radius_mm: found.map(|c| c.radius_mm),
        holes: found.map_or_else(Vec::new, |c| {
            c.holes.iter().map(|(at, radius_mm)| HoleResult { centre: [at.x, at.y, at.z], radius_mm: *radius_mm }).collect()
        }),
        exact: r.exact,
        candidates,
        warnings: centre_warning(d, circle.view, circle.holes.iter().map(|hole| hole.path.as_slice())),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(EngineError::from)
}

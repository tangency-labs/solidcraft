//! Commands for pitch circles: a centre line circle through three or more holes in one view,
//! with a radial centre line through each hole. Also the centre mark tool's one command, which
//! makes what the picked holes make: a mark, a line between two marks, or a pitch circle.

use super::CommandSpec;
use super::drawing_centre_mark::rim;
use super::drawing_dimension::status_words;
use super::drawing_view::{centre_warning, check_drawn};
use crate::params::bad;
use crate::schema::drawing_centre_circle::{AddParams, ChangeResult, CircleParams, CircleResult, EditParams, HoleResult, MadeResult};
use crate::schema::drawing_dimension::{EdgeParam, OrFlatHole};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};
use serde_json::Value;
use solidcraft_doc::drawing::centre_circle::{CentreCircle, MAX_CIRCLE_HOLES, MIN_CIRCLE_HOLES, names_a_hole_twice};
use solidcraft_doc::drawing::centre_line::{CentreLine, CentrePoint};
use solidcraft_doc::drawing::centre_mark::{CentreMark, MarkRim};
use solidcraft_doc::drawing::dimension::{CornerPick, ModelEdge, Reference, Status};
use solidcraft_doc::ids;
use std::sync::Arc;

const ADD: &str = "drawing.center_circle.add";
const EDIT: &str = "drawing.center_circle.edit";
const INSPECT: &str = "drawing.center_circle.inspect";
const REMOVE: &str = "drawing.center_circle.remove";
const FROM_HOLES: &str = "drawing.center_marks.from_holes";
const ADD_CONTRACT: TypedContract<AddParams> = TypedContract::new();
const EDIT_CONTRACT: TypedContract<EditParams> = TypedContract::new();
const CIRCLE_CONTRACT: TypedContract<CircleParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(ADD, "Add Center Circle", crate::checked!("drawing.center_circle.add", add))
        .icon("new")
        .in_drawing()
        .contract(&ADD_CONTRACT)
        .output(output_schema_for::<CircleResult>)
        .params("view: saved view id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); holes: 3 to 1024 rim edge picks, each a circle seen face-on; overshoot_mm: how far each radial line runs past its hole on paper. The hole centres must lie on one circle within the bodies' tolerance: never a best fit. The view must draw the parts and show the assembled design. One undo step."),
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
    CommandSpec::new(FROM_HOLES, "Add Center Marks from Holes", crate::checked!("drawing.center_marks.from_holes", from_holes))
        .icon("new")
        .in_drawing()
        .contract(&ADD_CONTRACT)
        .output(output_schema_for::<MadeResult>)
        .params("view: saved view id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); holes: 1 to 1024 face-on rim picks (one or two picks may also be open model arcs seen obliquely, or on a flat pattern view round cut-outs of its flat, each {hole: [x, y]} as drawing.center_mark.add takes one); overshoot_mm: on paper, how far each centre mark and radial line runs past its hole's rim, and a centre line past each hole's centre (its mark's arm already reaches past the rim) → made (mark, line or circle) and the new ids. One hole makes a centre mark; two make a mark on each and a centre line between them; three or more make a pitch circle, as drawing.center_circle.add does. One undo step."),
];

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: AddParams = crate::schema::read(ADD, p)?;
    // Checked before any pick is read, so a hostile list costs nothing.
    if !(MIN_CIRCLE_HOLES..=MAX_CIRCLE_HOLES).contains(&request.holes.len()) {
        return Err(bad(ADD, format!("a centre circle goes through {MIN_CIRCLE_HOLES} to {MAX_CIRCLE_HOLES} holes")));
    }
    let made = add_through_holes(s, ADD, &request)?;
    let id = made.circles.first().map(|circle| circle.id).ok_or_else(|| bad(ADD, "no centre circle was made"))?;
    answer(s, ADD, id)
}

/// The centre mark tool's command: scripts and agents make what the tool makes.
fn from_holes(s: &mut Session, p: &Value) -> Result<Value> {
    let request: AddParams = crate::schema::read(FROM_HOLES, p)?;
    if !(1..=MAX_CIRCLE_HOLES).contains(&request.holes.len()) {
        return Err(bad(FROM_HOLES, format!("pick 1 to {MAX_CIRCLE_HOLES} holes")));
    }
    let made = add_through_holes(s, FROM_HOLES, &request)?;
    let kind = if !made.circles.is_empty() {
        "circle"
    } else if !made.lines.is_empty() {
        "line"
    } else {
        "mark"
    };
    let (marks, lines, circles) = made.ids();
    let encode = |ids: Vec<u64>| ids.into_iter().map(ids::encode).collect();
    let reply = MadeResult { made: kind.into(), marks: encode(marks), lines: encode(lines), circles: encode(circles) };
    serde_json::to_value(reply).map_err(EngineError::from)
}

/// The records one edit adds.
#[derive(Clone, Default)]
struct Made {
    marks: Vec<Arc<CentreMark>>,
    lines: Vec<Arc<CentreLine>>,
    circles: Vec<Arc<CentreCircle>>,
}

impl Made {
    fn ids(&self) -> (Vec<u64>, Vec<u64>, Vec<u64>) {
        (
            self.marks.iter().map(|mark| mark.id).collect(),
            self.lines.iter().map(|line| line.id).collect(),
            self.circles.iter().map(|circle| circle.id).collect(),
        )
    }
}

/// Adds what the holes make, in one edit: one hole a centre mark, two a mark on each and a centre
/// line between their centres, three or more a pitch circle. Every record is resolved against
/// the model first, and nothing is added unless all of them are.
fn add_through_holes(s: &mut Session, cmd: &str, request: &AddParams) -> Result<Made> {
    let circle = request.holes.len() >= MIN_CIRCLE_HOLES;
    let record = s.drawing(cmd)?.clone();
    let view = request.view.resolve(s, cmd)?;
    record.view(view).ok_or_else(|| bad(cmd, format!("the drawing has no view {}", ids::encode(view))))?;
    crate::drawing_view::check_centre_view(&record, view, if circle { "centre circles" } else { "centre marks" }, cmd)?;
    if circle && record.view(view).and_then(crate::drawing_view::no_model_edges).is_some() {
        return Err(bad(cmd, "not supported yet: centre circles on a flat pattern view"));
    }
    let rims = request.holes.iter().map(|hole| rim(s, &record, view, hole, cmd)).collect::<Result<Vec<_>>>()?;
    let edges: Vec<ModelEdge> = rims.iter().filter_map(|rim| rim.edge().cloned()).collect();
    check_drawn(s, &record, view, edges.iter().map(Reference::Edge), cmd)?;
    if names_a_hole_twice(&edges) || matches!(rims.as_slice(), [a, b] if a == b) {
        return Err(bad(cmd, "it names a hole twice"));
    }
    // A centre line joins the holes' centres, which it saves as points of its own.
    let centres = match (request.holes.as_slice(), rims.as_slice()) {
        ([a, b], [on_a, on_b]) => {
            let centre = |hole: &OrFlatHole<EdgeParam>, rim: &MarkRim| match (hole, rim) {
                (_, MarkRim::Flat(hole)) => Ok(CentrePoint::Flat(hole.clone())),
                (OrFlatHole::Model(edge), MarkRim::Edge(_)) => s
                    .doc
                    .corner_reference(&s.model, &CornerPick::Centre(edge.pick.clone()), &edge.path)
                    .map(CentrePoint::Model)
                    .map_err(|e| bad(cmd, e.to_string())),
                (OrFlatHole::Hole(_), MarkRim::Edge(_)) => Err(bad(cmd, "a flat pattern's hole has no model edge")),
            };
            Some((centre(a, on_a)?, centre(b, on_b)?))
        }
        _ => None,
    };
    let overshoot_mm = request.overshoot_mm;
    let mut probe = (*record).clone();
    let mut made = Made::default();
    if circle {
        let id = probe.allocate_id(&mut s.ids).map_err(|e| bad(cmd, e.to_string()))?;
        made.circles.push(Arc::new(CentreCircle { id, view, holes: edges, overshoot_mm }));
        probe.add_centre_circles(made.circles.clone());
    } else {
        for edge in rims {
            let id = probe.allocate_id(&mut s.ids).map_err(|e| bad(cmd, e.to_string()))?;
            let mark = Arc::new(CentreMark { id, view, edge, overshoot_mm, end_overshoot_mm: None });
            probe.add_centre_marks([mark.clone()]);
            made.marks.push(mark);
        }
        if let Some((a, b)) = centres {
            let id = probe.allocate_id(&mut s.ids).map_err(|e| bad(cmd, e.to_string()))?;
            made.lines.push(Arc::new(CentreLine { id, view, a, b, overshoot_mm, end_overshoot_mm: None }));
            probe.add_centre_lines(made.lines.clone());
        }
    }
    probe.validate().map_err(|e| bad(cmd, e.to_string()))?;
    let (marks, lines, circles) = made.ids();
    let mut statuses = Vec::with_capacity(marks.len() + lines.len() + circles.len());
    statuses.extend(s.doc.resolve_centre_marks(&s.model, &probe, &marks).map_err(|e| bad(cmd, e.to_string()))?.into_iter().map(|r| r.status));
    statuses.extend(s.doc.resolve_centre_lines(&s.model, &probe, &lines).map_err(|e| bad(cmd, e.to_string()))?.into_iter().map(|r| r.status));
    statuses.extend(s.doc.resolve_centre_circles(&s.model, &probe, &circles).map_err(|e| bad(cmd, e.to_string()))?.into_iter().map(|r| r.status));
    if let Some(status) = statuses.into_iter().find(|status| !matches!(status, Status::Ok)) {
        let (status, why, _) = status_words(status);
        return Err(bad(cmd, why.unwrap_or_else(|| format!("the reference is {status}"))));
    }
    let added = made.clone();
    s.edit_drawing(cmd, |d| {
        d.add_centre_marks(added.marks);
        d.add_centre_lines(added.lines);
        d.add_centre_circles(added.circles);
        Ok(())
    })?;
    Ok(made)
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
        warnings: centre_warning(s, d, circle.view, circle.holes.iter().map(Reference::Edge)),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(EngineError::from)
}

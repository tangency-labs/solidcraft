//! Preview view breaks on supplied lines or save them on an open drawing's view.
use cad_values::Vec2;
use serde_json::Value;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::dimension::{Dimension, DimensionKind, Resolved};
use solidcraft_doc::drawing::view::ViewBreaks;
use solidcraft_doc::ids;
use solidcraft_geom::drawing_break::{Band, BreakMap, MAX_BREAKS};
use solidcraft_geom::drawing_view::{Scale, ViewFrame};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::drawing_break::{BreakBand, PreviewParams, PreviewResult, ViewBreakParams, ViewBreakResult};
use crate::schema::{TypedContract, output_schema_for, run_checked_as};
use crate::{Result, Session};

const ID: &str = "drawing.break.preview";
const CONTRACT: TypedContract<PreviewParams> = TypedContract::new();
const MAX_LINES: usize = 2000;
const MAX_PIECES: usize = 20_000;
const SAVE: &str = "drawing.view.break";
const SAVE_CONTRACT: TypedContract<ViewBreakParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(ID, "Preview View Breaks", run)
        .icon("inspect")
        .contract(&CONTRACT)
        .output(output_schema_for::<PreviewResult>)
        .noundo()
        .doc_only()
        .params("angle_rad: cut-line angle; shortening_axis?: [x,y] (default [1,0], normalized independently of the cut); scale: paper:model; breaks: [{start,end,gap_mm}] along the cut normal in original view-plane mm, gaps in paper mm along the shortening axis; lines?: [[[x,y],[x,y]]]; paper_points?: [[x,y]] → clipped straight lines, normal-coordinate paper gaps and inverse picks (null inside gaps); read-only preview, no drawing objects"),
    CommandSpec::new(SAVE, "Break View", save)
        .begins_edit()
        .in_drawing()
        .at("DRAWING LAYOUT", "VIEWS")
        .icon("drawing_view_break")
        .contract(&SAVE_CONTRACT)
        .output(output_schema_for::<ViewBreakResult>)
        .params("view: id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority), angle_rad, shortening_axis?: [x,y], breaks: [{start,end,gap_mm}] → {view,count,shortening_mm}. Replace the view's parallel breaks in one undo step. Coordinates along the cut normal are in model mm. Gaps are in paper mm. Pass an empty list to clear the breaks."),
];

fn save(s: &mut Session, value: &Value) -> Result<Value> {
    if value.get("breaks").and_then(Value::as_array).is_some_and(|bands| bands.len() > MAX_BREAKS) {
        return Err(bad(SAVE, "a view can have at most 64 breaks"));
    }
    run_checked_as(s, value, SAVE, set_breaks)
}

fn set_breaks(s: &mut Session, value: &Value) -> Result<Value> {
    let request: ViewBreakParams = crate::schema::read(SAVE, value)?;
    let id = request.view.resolve(s, SAVE)?;
    let definition = ViewBreaks {
        line_angle: request.angle_rad,
        shortening_axis: request.shortening_axis,
        bands: request.breaks.into_iter().map(|b| Band { start: b.start, end: b.end, gap_mm: b.gap_mm }).collect(),
    };
    let count = definition.bands.len();
    let drawing = s.drawing(SAVE)?;
    let at = drawing.view_index(id).ok_or_else(|| bad(SAVE, format!("the drawing has no view {}", ids::encode(id))))?;
    let scale = drawing.resolve_view(id).map_err(|e| bad(SAVE, e.to_string()))?.scale.value;
    let breaks = (count > 0).then_some(definition);
    // A sketch isn't moved with the parts a break brings together (`drawing_sketch::no_sketch`). A file
    // that has both can still change its breaks.
    let unbroken = drawing.views.get(at).is_some_and(|view| view.breaks.is_none());
    if breaks.is_some() && unbroken && drawing.sketches.iter().any(|sketch| sketch.owner.view() == Some(id)) {
        return Err(bad(SAVE, "not supported yet: breaks on a view that has a sketch: delete the view's sketch first"));
    }
    let mut candidate = (**drawing).clone();
    let view = candidate.views.get_mut(at).ok_or_else(|| bad(SAVE, "the view is missing"))?;
    let view = std::sync::Arc::make_mut(view);
    let changed = view.breaks != breaks;
    view.breaks = breaks;
    let shortening_mm = view.break_map(scale).map_err(|e| bad(SAVE, e.to_string()))?.map_or(0.0, |map| map.shortening_mm());
    if changed {
        if count > 0 {
            candidate.validate().map_err(|e| bad(SAVE, e.to_string()))?;
            crate::drawing_scene::validate_broken_view(s, &candidate, id)?;
            check_view_dimension_anchors(s, &candidate, id)?;
        }
        s.edit_drawing(SAVE, |drawing| {
            *drawing = candidate;
            Ok(())
        })?;
    }
    serde_json::to_value(ViewBreakResult { view: ids::encode(id), count, shortening_mm }).map_err(|e| bad(SAVE, e.to_string()))
}

/// A cut must leave each resolved dimension anchor somewhere its extension line can attach.
/// Read all of this view's dimensions together, in the same model state the view draws.
fn check_view_dimension_anchors(s: &Session, drawing: &Drawing, view: u64) -> Result<()> {
    let dimensions: Vec<_> = drawing.dimensions.iter().filter(|dimension| dimension.view == view).collect();
    if dimensions.is_empty() {
        return Ok(());
    }
    let wanted: Vec<_> = dimensions.iter().map(|dimension| (dimension.id, dimension.view)).collect();
    let read = crate::drawing_view::ViewSessions::new(s)
        .read_on(drawing, &wanted, solidcraft_doc::Document::resolve_dimensions)
        .map_err(|why| bad(SAVE, why.to_string()))?;
    if read.len() != dimensions.len() {
        return Err(bad(SAVE, "not every dimension on the view could be read"));
    }
    let Some((frame, map)) = dimension_anchor_frame(drawing, view, SAVE)? else { return Ok(()) };
    for (dimension, resolved) in dimensions.into_iter().zip(&read) {
        check_anchors(dimension, resolved, &frame, &map, SAVE)?;
    }
    Ok(())
}

/// The renderer's anchor rule, without projection or font work: centring the temporary frame at
/// the plane's origin changes no band membership. Lost dimensions have no resolved anchors.
pub(super) fn check_dimension_anchors(drawing: &Drawing, dimension: &Dimension, resolved: &Resolved, cmd: &str) -> Result<()> {
    let Some((frame, map)) = dimension_anchor_frame(drawing, dimension.view, cmd)? else { return Ok(()) };
    check_anchors(dimension, resolved, &frame, &map, cmd)
}

fn dimension_anchor_frame(drawing: &Drawing, id: u64, cmd: &str) -> Result<Option<(ViewFrame, BreakMap)>> {
    let record = drawing.view(id).ok_or_else(|| bad(cmd, "the dimension's view is missing"))?;
    if record.breaks.is_none() {
        return Ok(None);
    }
    let view = drawing.resolve_view(id).map_err(|why| bad(cmd, why.to_string()))?;
    let Some(map) = record.break_map(view.scale.value).map_err(|why| bad(cmd, why.to_string()))? else { return Ok(None) };
    let frame = ViewFrame::new(view.drawn(), view.scale.value, Vec2::ZERO, Vec2::ZERO).map_err(|why| bad(cmd, why.to_string()))?;
    Ok(Some((frame, map)))
}

fn check_anchors(dimension: &Dimension, resolved: &Resolved, frame: &ViewFrame, map: &BreakMap, cmd: &str) -> Result<()> {
    for point in &resolved.points {
        let retained =
            solidcraft_feature_drawing::view_break::paper_point(frame, map, frame.to_paper(*point)).map_err(|why| bad(cmd, why.to_string()))?;
        if retained.is_none() {
            return Err(bad(cmd, format!("dimension {} has an anchor inside a removed break span", ids::encode(dimension.id))));
        }
    }
    // An angle is laid out on its two edges' lines (#34337): a break may move each one, but a
    // line it crosses at a slant would be drawn turned, so the angle shown would not be the one
    // read. A line along the shortening axis only slides along itself.
    if matches!(dimension.kind, DimensionKind::Angle { .. }) {
        for &[a, b] in resolved.points.as_chunks::<2>().0 {
            let kept = solidcraft_feature_drawing::view_break::keeps_direction(frame, map, frame.to_paper(a), frame.to_paper(b))
                .map_err(|why| bad(cmd, why.to_string()))?;
            if !kept {
                return Err(bad(
                    cmd,
                    format!(
                        "angle dimension {} has an edge that crosses a break at a slant, so the view can't show the angle: move the break clear of the edge",
                        ids::encode(dimension.id)
                    ),
                ));
            }
        }
    }
    Ok(())
}

fn run(session: &mut Session, value: &Value) -> Result<Value> {
    // Refuse oversized arrays before the typed parse clones any input.
    for (name, cap) in [("breaks", MAX_BREAKS), ("lines", MAX_LINES), ("paper_points", MAX_LINES)] {
        if value.get(name).and_then(Value::as_array).is_some_and(|v| v.len() > cap) {
            return Err(bad(ID, format!("{name} exceeds its {cap} record limit")));
        }
    }
    if value.get("scale").and_then(Value::as_str).is_some_and(|s| s.len() > 64) {
        return Err(bad(ID, "scale text exceeds 64 bytes"));
    }
    // The bound applies in strict/warn schema modes too, before their typed parse.
    run_checked_as(session, value, ID, preview)
}

fn preview(_session: &mut Session, value: &Value) -> Result<Value> {
    let p: PreviewParams = serde_json::from_value(value.clone()).map_err(|e| bad(ID, e.to_string()))?;
    let scale: Scale = p.scale.parse().map_err(|e: solidcraft_geom::drawing_view::Invalid| bad(ID, e.to_string()))?;
    let bands: Vec<_> = p.breaks.iter().map(|b| Band { start: b.start, end: b.end, gap_mm: b.gap_mm }).collect();
    let map = BreakMap::new(p.angle_rad, Vec2::new(p.shortening_axis[0], p.shortening_axis[1]), scale, &bands).map_err(|e| bad(ID, e.to_string()))?;
    let mut lines = Vec::new();
    for [a, b] in p.lines {
        for [a, b] in map.line(Vec2::new(a[0], a[1]), Vec2::new(b[0], b[1])).map_err(|e| bad(ID, e.to_string()))? {
            if lines.len() == MAX_PIECES {
                return Err(bad(ID, "more than 20,000 output pieces"));
            }
            lines.push([[a.x, a.y], [b.x, b.y]]);
        }
    }
    let model_points = p
        .paper_points
        .into_iter()
        .map(|p| map.to_model(Vec2::new(p[0], p[1])).map(|p| p.map(|p| [p.x, p.y])).map_err(|e| bad(ID, e.to_string())))
        .collect::<Result<Vec<_>>>()?;
    let n = map.normal();
    let axis = map.axis();
    let reply = PreviewResult {
        normal: [n.x, n.y],
        shortening_axis: [axis.x, axis.y],
        shortening_mm: map.shortening_mm(),
        breaks: map.bands().iter().map(|b| BreakBand { start: b.start, end: b.end, gap_mm: b.gap_mm }).collect(),
        gaps: map.paper_gaps(),
        lines,
        model_points,
    };
    serde_json::to_value(reply).map_err(|e| bad(ID, e.to_string()))
}

#[cfg(test)]
#[path = "drawing_break_tests.rs"]
mod tests;

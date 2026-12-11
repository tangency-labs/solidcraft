//! Paint a selection of a point cloud's samples (#14351): the Edit Point Cloud card's brush. A
//! drag over the cloud adds the samples under the brush to the selection, or takes them out; only
//! samples the view shows are taken (the cloud's filters, the section, the front of the scan and
//! not what a body hides), through the cloud's shared pick index.
//!
//! The selection is the session's alone: nothing in the design or the cloud's file records it.
//! It belongs to the samples it was made on, so a reload or another cloud drops it, and undo back
//! to the same samples finds it again (`SampleSelection::fits`). `ui.cloudSelection` reads and
//! paints it, and hands out its sample numbers a page at a time.

use std::collections::HashMap;

use cad_geom::vec_geom::{steps_along, within_radius};
use egui::{Event, PointerButton, Pos2, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::doc::point_cloud::PointCloud;
use solidcraft_engine::point_cloud_select::{BrushReach, SampleSelection, samples_under_brush};

use crate::SolveApp;
use crate::viewport::Proj;

/// The brush's radius on screen (points): its default and its slider's range.
pub const DEFAULT_RADIUS: f32 = 24.0;
pub const RADIUS: std::ops::RangeInclusive<f32> = 2.0..=120.0;
/// The side of the screen cells the front of the scan is found in (points): about a dot.
const CELL: f32 = 4.0;
/// At most this many selected samples are drawn highlighted, and this many marked under the
/// brush; beyond them every so many are.
const MAX_HIGHLIGHT: usize = 50_000;
const MAX_MARKERS: usize = 5_000;
/// The default and largest page of sample numbers `ui.cloudSelection` hands out.
const PAGE: usize = 10_000;
const MAX_PAGE: usize = 100_000;

/// The card's brush: on or off, its radius, whether it takes samples out, the stroke being
/// painted (where the pointer was last), and the samples under it where it rests.
#[derive(Clone, Debug)]
pub struct Brush {
    pub on: bool,
    pub radius: f32,
    pub subtract: bool,
    painting: Option<Pos2>,
    preview: Option<Preview>,
}

impl Default for Brush {
    fn default() -> Self {
        Brush { on: false, radius: DEFAULT_RADIUS, subtract: false, painting: None, preview: None }
    }
}

/// The samples under the brush resting at `at` in view `proj`, over the samples `data` points at.
#[derive(Clone, Debug)]
struct Preview {
    proj: Proj,
    at: Pos2,
    radius: f32,
    data: usize,
    samples: Vec<usize>,
}

fn xy(p: Pos2) -> [f64; 2] {
    [f64::from(p.x), f64::from(p.y)]
}

fn shown(session: &solidcraft_engine::Session, id: u64) -> Option<&PointCloud> {
    solidcraft_engine::view::shown_point_clouds(session).find(|c| c.id == id)
}

fn data_of(c: &PointCloud) -> usize {
    std::sync::Arc::as_ptr(c.points.values()).cast::<f32>() as usize
}

/// Whether the card's brush paints: it is on and its cloud is shown.
pub(crate) fn active(app: &SolveApp) -> bool {
    app.tree.cloud_panel.as_ref().is_some_and(|p| p.brush.on && shown(&app.session, p.cloud).is_some())
}

/// The selection, while it still fits its cloud's samples.
pub(crate) fn selection(app: &SolveApp) -> Option<&SampleSelection> {
    app.tree.cloud_selection.as_ref().filter(|s| app.session.doc.point_clouds.iter().any(|c| s.fits(c)))
}

/// The samples of shown cloud `id` a brush of `radius` points at `at` covers that the view
/// shows, ascending; `None` when the cloud is not shown. Where a body's pick index is still being
/// built (with `feedback`), its cells take nothing.
fn under(app: &SolveApp, proj: &Proj, id: u64, at: Pos2, radius: f32, feedback: Option<&egui::Context>) -> Option<Vec<usize>> {
    let raw = shown(&app.session, id)?;
    let playing = |k: usize| app.tree.cloud_panel.as_ref().and_then(|p| p.playing(id, k));
    let cloud = crate::point_clouds::as_drawn(raw, playing);
    let index = app.viewport.cloud_pick_index.of(raw.points.values());
    let (o, d) = proj.ray(at);
    let (a, b) = crate::pick_index::reach(proj, at, radius);
    let (cell_a, cell_b) = crate::pick_index::reach(proj, at, CELL * 0.5);
    let section = crate::viewport::section_planes(app);
    let faces = crate::view_pick::FaceDepth::new(app, &section);
    let mut covers: HashMap<(i32, i32), Option<f64>> = HashMap::new();
    let cell_of = |s: Pos2| ((s.x / CELL).floor() as i32, (s.y / CELL).floor() as i32);
    let samples = samples_under_brush(
        &cloud,
        index.as_deref(),
        &BrushReach { o, d, a, b, cell_a, cell_b },
        &section,
        |world| proj.to_screen(world).filter(|s| within_radius(xy(*s), xy(at), f64::from(radius))).map(cell_of),
        |cell| {
            *covers.entry(cell).or_insert_with(|| {
                let centre = Pos2::new((cell.0 as f32 + 0.5) * CELL, (cell.1 as f32 + 0.5) * CELL);
                faces.at(proj, centre, feedback).unwrap_or(Some(f64::NEG_INFINITY))
            })
        },
    );
    Some(samples)
}

/// One dab of the brush on cloud `id`: its samples under it added to the selection, or taken out.
/// A selection of another cloud, or of samples the cloud no longer has, is started again. How
/// many samples changed; `None` when the cloud is not shown.
#[allow(clippy::too_many_arguments)]
fn dab(app: &mut SolveApp, proj: &Proj, id: u64, at: Pos2, radius: f32, subtract: bool, feedback: Option<&egui::Context>) -> Option<usize> {
    let samples = under(app, proj, id, at, radius, feedback)?;
    let raw = shown(&app.session, id)?;
    let mut sel = app.tree.cloud_selection.take().filter(|s| s.fits(raw)).unwrap_or_else(|| SampleSelection::new(raw));
    let changed = if subtract { sel.subtract(samples) } else { sel.add(samples) };
    app.tree.cloud_selection = Some(sel);
    Some(changed)
}

/// Dabs from `from` (the stroke's last place) to `to`, half a radius apart so a quick drag leaves
/// no gaps; one at `to` for a stroke's first.
#[allow(clippy::too_many_arguments)]
fn paint_to(app: &mut SolveApp, proj: &Proj, id: u64, from: Option<Pos2>, to: Pos2, radius: f32, subtract: bool, feedback: Option<&egui::Context>) {
    let dabs = match from {
        Some(f) => steps_along(xy(f), xy(to), f64::from(radius * 0.5).max(1.0), 64),
        None => vec![xy(to)],
    };
    for [x, y] in dabs {
        dab(app, proj, id, Pos2::new(x as f32, y as f32), radius, subtract, feedback);
    }
}

/// The viewport's pointer while the brush is on: a press over the view starts a stroke, a drag
/// paints, the release ends it. Navigating, or a view gone out of focus, ends it too.
pub(crate) fn input(app: &mut SolveApp, ui: &egui::Ui, proj: &Proj, inside: bool, navigating: bool) {
    let Some(p) = app.tree.cloud_panel.as_ref().filter(|p| p.brush.on) else { return };
    let (id, radius, subtract, mut painting) = (p.cloud, p.brush.radius, p.brush.subtract, p.brush.painting);
    if navigating || !ui.input(|i| i.focused) {
        painting = None;
    } else {
        if inside {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        for event in ui.input(|i| i.events.clone()) {
            match event {
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. }
                    if inside && proj.rect.contains(pos) && !crate::shell::covered(app, pos) =>
                {
                    paint_to(app, proj, id, None, pos, radius, subtract, Some(ui.ctx()));
                    painting = Some(pos);
                }
                Event::PointerMoved(pos) if let Some(from) = painting => {
                    paint_to(app, proj, id, Some(from), pos, radius, subtract, Some(ui.ctx()));
                    painting = Some(pos);
                }
                Event::PointerButton { button: PointerButton::Primary, pressed: false, .. } | Event::PointerGone => painting = None,
                _ => {}
            }
        }
    }
    if let Some(p) = app.tree.cloud_panel.as_mut() {
        p.brush.painting = painting;
    }
}

/// Draw the selection highlighted over its cloud and, while the brush is on, the brush around the
/// pointer `hover` with the samples it would take (or take out) marked: so the ends of a PLY's
/// segments and triangles, which are not drawn as dots, show too.
pub(crate) fn paint(app: &mut SolveApp, painter: &egui::Painter, proj: &Proj, hover: Option<Pos2>) {
    let t = solidcraft_theme::Tokens::view();
    let dot = |c: &PointCloud| (c.point_size as f32 / painter.ctx().pixels_per_point() * 0.5).max(1.5);
    if let Some(sel) = selection(app)
        && let Some(c) = shown(&app.session, sel.cloud())
    {
        let r = dot(c) + 0.5;
        let stride = sel.count().div_ceil(MAX_HIGHLIGHT).max(1);
        let shapes: Vec<egui::Shape> = sel
            .indices()
            .step_by(stride)
            .filter_map(|i| proj.to_screen(c.world_point(i)?))
            .filter(|q| proj.rect.contains(*q))
            .map(|q| egui::Shape::circle_filled(q, r, t.sel_edge))
            .collect();
        painter.extend(shapes);
    }
    let Some(p) = app.tree.cloud_panel.as_ref().filter(|p| p.brush.on) else { return };
    let (id, radius, subtract) = (p.cloud, p.brush.radius, p.brush.subtract);
    let Some(at) = hover.filter(|h| proj.rect.contains(*h) && !crate::shell::covered(app, *h)) else { return };
    let Some(c) = shown(&app.session, id) else { return };
    let data = data_of(c);
    let fresh = p
        .brush
        .preview
        .as_ref()
        .is_some_and(|v| v.proj.cam == proj.cam && v.proj.rect == proj.rect && v.at == at && v.radius == radius && v.data == data);
    if !fresh {
        let samples = under(app, proj, id, at, radius, Some(painter.ctx())).unwrap_or_default();
        if let Some(p) = app.tree.cloud_panel.as_mut() {
            p.brush.preview = Some(Preview { proj: *proj, at, radius, data, samples });
        }
    }
    let Some(c) = shown(&app.session, id) else { return };
    let Some(preview) = app.tree.cloud_panel.as_ref().and_then(|p| p.brush.preview.as_ref()) else { return };
    let r = dot(c) + 1.5;
    let ink = if subtract { t.hover_edge } else { t.sel_edge_rim };
    let stride = preview.samples.len().div_ceil(MAX_MARKERS).max(1);
    let shapes: Vec<egui::Shape> = preview
        .samples
        .iter()
        .step_by(stride)
        .filter_map(|i| proj.to_screen(c.world_point(*i)?))
        .map(|q| egui::Shape::circle_stroke(q, r, Stroke::new(1.0, ink)))
        .collect();
    painter.extend(shapes);
    painter.circle_stroke(at, radius, Stroke::new(2.0, t.hover_edge_halo));
    painter.circle_stroke(at, radius, Stroke::new(1.0, ink));
}

/// `ui.cloudSelection {action?, …}`: the sample selection.
///
/// - `status` (the default): `cloud`, `count`, `sample_count` and the card's brush.
/// - `stroke {cloud, pixels: [[x, y]…], radius?, mode?: "add"|"subtract"}`: dabs at those window
///   points (as `ui.worldToScreen` gives them) on a shown cloud.
/// - `clear`: no selection.
/// - `indices {offset?, limit?}`: the selected sample numbers, ascending, a page at a time.
pub(crate) fn control(app: &mut SolveApp, p: &Value) -> Result<Value, String> {
    let action = p.get("action").and_then(Value::as_str).unwrap_or("status");
    match action {
        "status" => {}
        "clear" => app.tree.cloud_selection = None,
        "stroke" => stroke(app, p)?,
        "indices" => return indices(app, p),
        other => return Err(format!(r#"ui.cloudSelection: `action` must be "status", "stroke", "clear" or "indices", not {other:?}"#)),
    }
    Ok(status(app))
}

fn status(app: &SolveApp) -> Value {
    let brush =
        app.tree.cloud_panel.as_ref().map(
            |p| json!({"cloud": p.cloud, "on": p.brush.on, "radius": p.brush.radius, "mode": if p.brush.subtract { "subtract" } else { "add" }}),
        );
    match selection(app) {
        Some(s) => json!({"cloud": s.cloud(), "count": s.count(), "sample_count": s.sample_count(), "brush": brush}),
        None => json!({"cloud": null, "count": 0, "sample_count": 0, "brush": brush}),
    }
}

fn stroke(app: &mut SolveApp, p: &Value) -> Result<(), String> {
    let id = p.get("cloud").and_then(Value::as_u64).ok_or("ui.cloudSelection: a stroke needs `cloud`, a point cloud's id")?;
    if shown(&app.session, id).is_none() {
        return Err(format!("ui.cloudSelection: point cloud {id} is not shown"));
    }
    let radius = match p.get("radius") {
        None | Some(Value::Null) => DEFAULT_RADIUS,
        Some(v) => v
            .as_f64()
            .map(|r| r as f32)
            .filter(|r| RADIUS.contains(r))
            .ok_or_else(|| format!("ui.cloudSelection: `radius` must be a number from {} to {}", RADIUS.start(), RADIUS.end()))?,
    };
    let subtract = match p.get("mode").and_then(Value::as_str) {
        None | Some("add") => false,
        Some("subtract") => true,
        Some(other) => return Err(format!(r#"ui.cloudSelection: `mode` must be "add" or "subtract", not {other:?}"#)),
    };
    let pixels = p.get("pixels").and_then(Value::as_array).ok_or("ui.cloudSelection: a stroke needs `pixels`, [[x, y]…]")?;
    let mut points = Vec::with_capacity(pixels.len());
    for q in pixels {
        let x = q.get(0).and_then(Value::as_f64).filter(|v| v.is_finite());
        let y = q.get(1).and_then(Value::as_f64).filter(|v| v.is_finite());
        let (Some(x), Some(y)) = (x, y) else { return Err("ui.cloudSelection: a pixel must be [x, y] numbers".to_string()) };
        points.push(Pos2::new(x as f32, y as f32));
    }
    let rect = app.viewport.rect.ok_or("ui.cloudSelection: a stroke needs a drawn window")?;
    let proj = crate::viewport::projection(app, rect);
    let mut from = None;
    for at in points {
        paint_to(app, &proj, id, from, at, radius, subtract, None);
        from = Some(at);
    }
    Ok(())
}

fn indices(app: &SolveApp, p: &Value) -> Result<Value, String> {
    let offset = match p.get("offset") {
        None | Some(Value::Null) => 0,
        Some(v) => v.as_u64().ok_or("ui.cloudSelection: `offset` must be a whole number")? as usize,
    };
    let limit = match p.get("limit") {
        None | Some(Value::Null) => PAGE,
        Some(v) => v
            .as_u64()
            .filter(|l| (1..=MAX_PAGE as u64).contains(l))
            .ok_or_else(|| format!("ui.cloudSelection: `limit` must be from 1 to {MAX_PAGE}"))? as usize,
    };
    let Some(s) = selection(app) else { return Ok(json!({"cloud": null, "count": 0, "offset": offset, "indices": [], "next": null})) };
    let page: Vec<usize> = s.indices().skip(offset).take(limit).collect();
    let end = offset + page.len();
    Ok(
        json!({"cloud": s.cloud(), "count": s.count(), "offset": offset, "indices": page, "next": if end < s.count() { json!(end) } else { Value::Null }}),
    )
}

#[cfg(test)]
#[path = "cloud_brush_tests.rs"]
mod tests;

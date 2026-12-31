use std::{
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
    sync::Arc,
};

use cad_values::{Plane, Vec3};
use egui::{Color32, Event, PointerButton, Pos2, Response, Shape, Stroke, Ui};
use serde_json::{Value, json};
use solidcraft_engine::brush_shapes::{self, BrushShape, ShapePlane};
use solidcraft_engine::schema::sketch_3d::CopiedInk;
use solidcraft_engine::sketch::MAX_FIT_POINTS;
use solidcraft_engine::{
    Sel,
    doc::{IDENTITY, Mat, ModelState},
    sketch::Wire,
};
use solidcraft_feature_ink::faces::{self as ink_faces, FaceHit};
use solidcraft_kernel::{affine, points};

use crate::ui_kit::BackingTooltipExt;

use crate::{
    SolveApp,
    tools::Kind,
    viewport::{self, Hit, InkPlacement, Proj, ViewTurn},
};

pub(crate) const COMMAND: &str = "sketch.brush_3d";
pub(crate) const ERASE: &str = "sketch.erase_ink";
pub(crate) const EDIT: &str = "sketch.edit_ink";
pub(crate) const SCALE: &str = "sketch.scale_ink";
pub(crate) const SHAPE: &str = "sketch.brush_shape";

/// The occurrence paths of picked strokes, keyed by design session, sketch and wire.
pub(crate) type InkPickPaths = BTreeMap<(u64, u64, String), Vec<u64>>;

pub(crate) fn active(app: &SolveApp) -> bool {
    app.tool.as_ref().is_some_and(|tool| tool.kind == Kind::Brush3d)
}

pub(crate) fn erasing(app: &SolveApp) -> bool {
    app.tool.as_ref().is_some_and(|tool| tool.kind == Kind::Brush3d && tool.brush.mode == Mode::Erase)
}

pub(crate) fn tracks_hover_during_drag(app: &SolveApp) -> bool {
    app.tool.as_ref().is_some_and(|tool| tool.kind == Kind::Brush3d && tool.brush.mode != Mode::Draw)
}

pub(crate) fn select_mode(app: &mut SolveApp, mode: Mode) -> bool {
    let Some(tool) = app.tool.as_mut().filter(|tool| tool.kind == Kind::Brush3d) else { return false };
    if tool.brush.mode != mode {
        tool.brush.mode = mode;
        tool.brush.stroke = None;
        tool.brush.shape = None;
        tool.brush.erase = None;
        let command = if mode == Mode::Erase { ERASE } else { COMMAND };
        app.set_tool_hint(crate::tools::hint(command));
    }
    true
}

/// The face the brush keeps, as a selection to highlight, while Draw on faces is on. It is not
/// in the model selection, so Delete and other commands never act on it.
pub(crate) fn kept_face_highlight(app: &SolveApp) -> Option<Sel> {
    let tool = app.tool.as_ref().filter(|tool| tool.kind == Kind::Brush3d)?;
    let face = tool.brush.kept(app.preferences.brush_draw_on_faces)?;
    Some(Sel::Face { body: face.body, index: face.face, point: tool.brush.face_point? })
}

/// Whether the brush shows its kept face's hint: a face was kept and Draw on faces is on.
pub(crate) fn shows_kept_face(app: &SolveApp) -> bool {
    kept_face_highlight(app).is_some()
}

pub(crate) fn editing(app: &SolveApp) -> bool {
    crate::workspace::focused_sketch(app).is_some_and(|sketch| {
        app.ink_sketches.get(&app.session.uid) == Some(&sketch)
            || app.session.doc.sketch(sketch).is_ok_and(|sk| sk.wires.iter().any(|wire| wire.ink_diameter.is_some()))
    })
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Brush {
    mode: Mode,
    erase: Option<Erase>,
    stroke: Option<Freehand>,
    /// The shape being dragged out, when the brush draws shapes.
    shape: Option<ShapeDrag>,
    depth: Option<Depth>,
    /// The face that was selected when the brush started. While Draw on faces is on, every
    /// stroke lies on it; the brush keeps it for itself, so the model selection stays clear.
    face: Option<BrushFace>,
    /// Where the kept face was picked, for its highlight.
    face_point: Option<Vec3>,
}

/// A body face that strokes lie on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BrushFace {
    body: String,
    face: usize,
}

impl Brush {
    /// Keep a face picked before the brush started, so strokes lie on it.
    pub(crate) fn keep_face(&mut self, selection: &[Sel]) -> bool {
        let [Sel::Face { body, index, point }] = selection else { return false };
        self.face = Some(BrushFace { body: body.clone(), face: *index });
        self.face_point = Some(*point);
        true
    }

    /// The kept face, while Draw on faces is on. Off, every stroke lies on the sheet facing the
    /// view, as it did before faces; the face stays kept for when it is turned back on.
    fn kept(&self, on_faces: bool) -> Option<BrushFace> {
        self.face.clone().filter(|_| on_faces)
    }

    #[cfg(test)]
    pub(crate) fn kept_face(&self) -> bool {
        self.face.is_some()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    Draw,
    PickColor,
    Erase,
}

#[derive(Clone, Debug, Default)]
struct Erase {
    strokes: BTreeSet<String>,
    last: Option<Pos2>,
}

#[derive(Clone, Debug)]
enum Depth {
    Point(Vec3),
    Face { point: Vec3, body: String, face: usize, ray: (Vec3, Vec3) },
}

impl Depth {
    fn point(&self) -> Vec3 {
        match self {
            Self::Point(point) | Self::Face { point, .. } => *point,
        }
    }

    /// Mesh depth is enough for hover and preview. Refine B-rep depth once when saving.
    fn resolve(&self, app: &SolveApp) -> Option<Vec3> {
        let Self::Face { point, body, face, ray: (origin, direction) } = self else { return Some(self.point()) };
        let world = crate::open_meshing::shown_world(app);
        let body = &world.body(body)?.body;
        if body.is_mesh() {
            return Some(*point);
        }
        body.planar_face(*face)
            .and_then(|plane| points::line_plane_point(&plane, *origin, *direction))
            .or_else(|| body.fire_ray(*origin, *direction).ok().flatten().map(|hit| hit.point))
            .filter(|&point| crate::view_pick::section_keeps(&viewport::section_planes(app), point))
    }
}

#[derive(Clone, Debug)]
struct Freehand {
    plane: Plane,
    view: Proj,
    points: Vec<Pos2>,
    tip: Pos2,
    spacing: f32,
    diameter: f64,
    color: Option<[u8; 3]>,
    /// The face the stroke lies on: the face picked before the brush started, or the face under
    /// the pointer when the stroke started, with Draw on faces on.
    face: Option<BrushFace>,
    /// The stroke started on a face with Draw on faces and Follow curvature on and no face kept:
    /// each sample lies on the model under it, so the stroke follows curved faces and runs on
    /// from face to face.
    on_model: bool,
}

pub(crate) fn ink_color(rgb: Option<[u8; 3]>) -> Color32 {
    rgb.map_or_else(|| solidcraft_theme::Tokens::view().sketch, crate::theme::model_color)
}

/// Positive widths are screen points. A negative value is projected at unit eye depth.
pub(crate) fn render_width(proj: &Proj, diameter: f64, extra: f32) -> f32 {
    let height = f64::from(proj.rect.height()).max(1.0);
    let width = diameter * height / (2.0 * proj.cam.half_height()) + f64::from(extra);
    if proj.cam.fov > 0.0 { -(width * proj.cam.distance) as f32 } else { width as f32 }
}

fn ink_width_at(proj: &Proj, width: f32, point: Vec3) -> f32 {
    if width < 0.0 { -width / proj.vp.apply(point)[3].max(1e-6) as f32 } else { width }
}

/// The rail covers strokes half a point to 64 points wide at the view target.
pub(crate) fn width_range(app: &SolveApp) -> RangeInclusive<f64> {
    let mut cam = app.cam;
    cam.fov = app.view_fov();
    let height = app.viewport.rect.map_or(600.0, |rect| f64::from(rect.height()).max(1.0));
    let mm_per_point = 2.0 * cam.half_height() / height;
    (mm_per_point * 0.5).clamp(1e-9, 1e9)..=(mm_per_point * 64.0).clamp(1e-9, 1e9)
}

fn width_label(width: f64, unit: &str) -> String {
    if !(0.001..1e6).contains(&width) {
        return format!("{width:.2e} {unit}");
    }
    format!("{} {unit}", egui::emath::format_with_decimals_in_range(width, 0..=4))
}

/// The design's unit as the width slider works in it: its length in mm, and how a number of it
/// reads. The slider holds numbers of this unit, so a width typed into it is in it too.
fn width_unit(doc: &solidcraft_engine::doc::Document) -> (f64, fn(f64) -> String) {
    let unit = crate::length_input::unit(doc);
    let format: fn(f64) -> String = match unit {
        "cm" => |v| width_label(v, "cm"),
        "m" => |v| width_label(v, "m"),
        "in" => |v| width_label(v, "in"),
        "ft" => |v| width_label(v, "ft"),
        _ => |v| width_label(v, "mm"),
    };
    (solidcraft_engine::doc::expr::unit_info(unit).map_or(1.0, |(_, scale)| scale), format)
}

/// `width` (mm) as a number of the design's unit: `last`, the number the slider set, while it still
/// is that width. `x * scale / scale` need not give `x` back, and the value box drops the text
/// being typed when the number under it moves.
fn in_unit(width: f64, scale: f64, last: Option<f64>) -> f64 {
    last.filter(|v| v * scale == width).unwrap_or(width / scale)
}

/// The ink width's slider. `width` and `range` are in mm.
pub(crate) fn width_slider(ui: &mut Ui, doc: &solidcraft_engine::doc::Document, width: &mut f64, range: RangeInclusive<f64>) -> bool {
    ui.label(tr!("ui.width"));
    let (scale, format) = width_unit(doc);
    let id = ui.scope_id().with("ink_width_typed");
    let mut shown = in_unit(*width, scale, ui.data(|data| data.get_temp(id)));
    let response = crate::ui_kit::slider(
        ui,
        &mut shown,
        range.start() / scale..=range.end() / scale,
        crate::ui_kit::Slider { format, logarithmic: true, ..Default::default() },
    );
    crate::panel_runtime::register_content_focus(ui.ctx(), &response);
    // Unit conversions round, so a width nobody changed is left as it is.
    if response.changed() {
        *width = shown * scale;
        ui.data_mut(|data| data.insert_temp(id, shown));
    }
    response.changed()
}

enum PaletteChoice {
    Color([u8; 3]),
    Mode(Mode),
}

pub(crate) fn palette(app: &mut SolveApp, ui: &mut Ui) {
    let Some(tool) = app.tool.as_ref().filter(|tool| tool.kind == Kind::Brush3d) else { return };
    let mode = tool.brush.mode;
    if let Some(shape) = shape_picker(ui, app.ink_shape) {
        choose_shape(app, shape);
    }
    match color_picker(ui, app.ink_color, mode, true) {
        Some(PaletteChoice::Color(color)) => {
            app.ink_color = Some(color);
            select_mode(app, Mode::Draw);
        }
        Some(PaletteChoice::Mode(mode)) => {
            select_mode(app, mode);
        }
        None => {}
    }
    let mut on_faces = app.preferences.brush_draw_on_faces;
    let response =
        crate::ui_kit::checkbox(ui, tr!("sketch.brush_3d.on_faces"), &mut on_faces).backing_on_hover_text(tr!("sketch.brush_3d.on_faces_help"));
    crate::panel_runtime::register_content_focus(ui.ctx(), &response);
    crate::scenario::publish_handle("brush_3d:on_faces", response.rect.center());
    if response.changed() {
        app.preferences.brush_draw_on_faces = on_faces;
    }
    // Follow curvature refines Draw on faces, so it is available only while that is on.
    let mut follow = app.preferences.brush_follow_curvature;
    let response = ui
        .add_enabled_ui(app.preferences.brush_draw_on_faces, |ui| {
            crate::ui_kit::checkbox(ui, tr!("sketch.brush_3d.follow_curvature"), &mut follow)
                .backing_on_hover_text(tr!("sketch.brush_3d.follow_curvature_help"))
        })
        .inner;
    crate::panel_runtime::register_content_focus(ui.ctx(), &response);
    crate::scenario::publish_handle("brush_3d:follow_curvature", response.rect.center());
    if response.changed() {
        app.preferences.brush_follow_curvature = follow;
    }
}

/// The brush panel's Done: puts the brush down and, when the brush opened its own sketch for
/// the strokes, finishes that sketch too. The strokes are kept, and the sketch panel does not
/// take the brush panel's place.
pub(crate) fn done(app: &mut SolveApp) {
    // Only a sketch the brush created: a sketch the brush was started in stays open.
    let own_sketch = crate::workspace::focused_sketch(app).is_some_and(|sketch| app.brush_sketches.get(&app.session.uid) == Some(&sketch));
    crate::tools::finish(app);
    if own_sketch {
        app.finish_sketch();
    }
}

const INK_SWATCHES: [(&str, [u8; 3]); 6] = [
    ("sketch.brush_3d.white", [255, 255, 255]),
    ("sketch.brush_3d.black", [0, 0, 0]),
    ("color.red", [235, 64, 65]),
    ("sketch.brush_3d.yellow", [245, 203, 45]),
    ("color.green", [47, 175, 92]),
    ("color.blue", [59, 130, 246]),
];

fn color_picker(ui: &mut Ui, shown: Option<[u8; 3]>, mode: Mode, show_eraser: bool) -> Option<PaletteChoice> {
    let mut choice = None;
    ui.label(solidcraft_ui_text::tr_by_id("Colour"));
    let t = solidcraft_theme::Tokens::get();
    let spacing = t.space_3;
    let columns = if show_eraser { 9.0 } else { 8.0 };
    let side = ((ui.available_width() - spacing * (columns - 1.0)) / columns).clamp(16.0, t.control_height);
    let size = egui::Vec2::splat(side);
    let color = ink_color(shown);
    let mut rgb = [color.r(), color.g(), color.b()];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = spacing;
        for (id, swatch) in INK_SWATCHES {
            let name = solidcraft_ui_text::tr_by_id(id);
            let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
            let selected = mode == Mode::Draw && rgb == swatch;
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, name));
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand).backing_on_hover_text(name);
            ui.painter().rect(
                rect.shrink(1.0),
                t.control_radius,
                ink_color(Some(swatch)),
                Stroke::new(if selected { 2.0 } else { 1.0 }, if selected || response.hovered() { t.form_primary } else { t.control_border }),
                egui::StrokeKind::Inside,
            );
            crate::panel_runtime::register_content_focus(ui.ctx(), &response);
            if show_eraser {
                crate::scenario::publish_handle(&format!("brush_3d:swatch:{id}"), rect.center());
            }
            if response.clicked() {
                if show_eraser && response.clicked_by(PointerButton::Primary) {
                    response.surrender_focus();
                }
                rgb = swatch;
                choice = Some(PaletteChoice::Color(swatch));
            }
        }

        let (_, rect) = ui.allocate_space(size);
        let tip = tr!("sketch.brush_3d.eyedropper");
        let eyedropper = crate::ui_kit::icon_button_at(ui, rect, "render_pick_up", tip);
        crate::panel_runtime::register_content_focus(ui.ctx(), &eyedropper);
        if eyedropper.clicked() {
            if show_eraser && eyedropper.clicked_by(PointerButton::Primary) {
                eyedropper.surrender_focus();
            }
            let next = if mode == Mode::PickColor { Mode::Draw } else { Mode::PickColor };
            choice = Some(PaletteChoice::Mode(next));
        }
        if mode == Mode::PickColor {
            ui.painter().rect_stroke(rect, t.control_radius, Stroke::new(1.5, t.form_primary), egui::StrokeKind::Inside);
        }

        let tip = tr!("sketch.brush_3d.custom_color");
        let custom = crate::ui_kit::color_wheel_field(ui, size, &mut rgb, tip);
        crate::panel_runtime::register_content_focus(ui.ctx(), &custom);
        if custom.clicked() && mode == Mode::PickColor {
            choice = Some(PaletteChoice::Mode(Mode::Draw));
        }
        if custom.changed() {
            choice = Some(PaletteChoice::Color(rgb));
        }

        if show_eraser {
            let (_, rect) = ui.allocate_space(size);
            let label = tr!("cmd.sketch.erase_ink");
            let response = crate::ui_kit::icon_button_at(ui, rect, "eraser", label);
            let selected = mode == Mode::Erase;
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, label));
            crate::panel_runtime::register_content_focus(ui.ctx(), &response);
            crate::scenario::publish_handle("brush_3d:erase", rect.center());
            if selected {
                ui.painter().rect_stroke(rect, t.control_radius, Stroke::new(1.5, t.form_primary), egui::StrokeKind::Inside);
            }
            if response.clicked() {
                // A pointer click leaves the brush's shortcuts available.
                if response.clicked_by(PointerButton::Primary) {
                    response.surrender_focus();
                }
                choice = Some(PaletteChoice::Mode(Mode::Erase));
            }
        }
    });
    choice
}

fn sample_style(app: &SolveApp, ui: &Ui, proj: &Proj, inside: bool) -> Option<([u8; 3], Option<f64>)> {
    if inside {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    brush_press(app, ui, proj, inside)?;
    let world = crate::open_meshing::shown_world(app);
    match app.viewport.hover.as_ref()? {
        Hit::SketchCurve { sketch, id, .. } => {
            let wire = ink_wire(&world, *sketch, id)?;
            let (diameter, color) = stroke_edit(app).and_then(|edit| edit.preview(*sketch, wire)).unwrap_or((wire.ink_diameter?, wire.ink_color));
            let color = ink_color(color);
            Some(([color.r(), color.g(), color.b()], Some(diameter)))
        }
        Hit::Face { body, index, .. } => {
            let body = world.body(body)?;
            let color = solidcraft_theme::Tokens::get().body;
            let rgb = app.session.doc.model_face_look(body, *index).map_or([color.r(), color.g(), color.b()], |look| look.color);
            Some((rgb, None))
        }
        _ => None,
    }
}

pub(crate) fn edit_picking(app: &SolveApp) -> bool {
    stroke_edit(app).is_some_and(|edit| edit.picking_color)
}

fn brush_press(app: &SolveApp, ui: &Ui, proj: &Proj, inside: bool) -> Option<Pos2> {
    ui.input(|i| {
        i.events.iter().find_map(|event| match *event {
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } if brush_can_start(app, proj, inside, pos) => Some(pos),
            _ => None,
        })
    })
}

fn brush_can_start(app: &SolveApp, proj: &Proj, inside: bool, pos: Pos2) -> bool {
    inside && proj.rect.contains(pos) && !crate::shell::covered(app, pos)
}

/// Each stroke uses the depth chosen before it starts.
pub(crate) fn input(app: &mut SolveApp, ui: &egui::Ui, proj: &Proj, inside: bool, navigating: bool) {
    if edit_picking(app) {
        if !navigating && ui.input(|i| i.focused) {
            let style = sample_style(app, ui, proj, inside);
            if let Some((color, diameter)) = style
                && let Some(crate::dialogs::Kind::EditInk(edit)) = app.dialog.as_mut().map(|d| &mut d.kind)
            {
                edit.color = Some(color);
                edit.diameter = diameter.or(edit.diameter);
                edit.picking_color = false;
            }
        }
        return;
    }
    let Some(tool) = app.tool.as_ref().filter(|tool| tool.kind == Kind::Brush3d) else { return };
    if tool.brush.mode == Mode::Erase {
        erase_input(app, ui, proj, inside, navigating);
        return;
    }
    if navigating || !ui.input(|i| i.focused) {
        if let Some(tool) = app.tool.as_mut() {
            tool.brush.stroke = None;
            tool.brush.shape = None;
        }
        return;
    }
    let diameter = app.ink_diameter;
    let color = app.ink_color;
    let on_faces = app.preferences.brush_draw_on_faces;
    let follow = on_faces && app.preferences.brush_follow_curvature;
    if tool.brush.mode == Mode::PickColor {
        if let Some((color, diameter)) = sample_style(app, ui, proj, inside) {
            app.ink_color = Some(color);
            if let Some(diameter) = diameter {
                app.ink_diameter = diameter;
            }
            select_mode(app, Mode::Draw);
        }
        return;
    }
    if let Some(shape) = app.ink_shape {
        shape_input(app, ui, proj, inside, shape);
        return;
    }
    let Some(tool) = app.tool.as_ref() else { return };
    let depth = tool.brush.depth.as_ref().map_or(proj.cam.target, Depth::point);
    if inside {
        ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        if let Some(pos) = ui.input(|i| i.pointer.hover_pos()) {
            let width = ink_width_at(proj, render_width(proj, diameter, 0.0), depth).min(1024.0);
            let t = solidcraft_theme::Tokens::view();
            ui.painter().circle_stroke(pos, width * 0.5, Stroke::new(2.0, t.sketch_halo));
            ui.painter().circle_stroke(pos, width * 0.5, Stroke::new(1.0, ink_color(color)));
        }
    }
    let Some(tool) = app.tool.as_mut() else { return };
    if tool.brush.stroke.as_ref().is_some_and(|s| s.view.cam != proj.cam || s.view.rect != proj.rect) {
        tool.brush.stroke = None;
    }
    let events = ui.input(|i| i.events.clone());
    for event in events {
        let starts = matches!(event, Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. }
            if brush_can_start(app, proj, inside, pos));
        // The face under the press itself. Hovering a face leaves its depth behind after the
        // pointer leaves it; a stroke started past it takes that depth but does not lie on it.
        let pressed_face = match &event {
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } if starts && on_faces => {
                match depth_at(app, proj, *pos, ui.ctx(), None) {
                    Some(Hit::Face { body, index, .. }) => Some(BrushFace { body, face: index }),
                    _ => None,
                }
            }
            _ => None,
        };
        let Some(tool) = app.tool.as_mut().filter(|tool| tool.kind == Kind::Brush3d) else { break };
        match event {
            Event::PointerButton { pos, .. } if starts => {
                let origin = tool.brush.depth.as_ref().map_or(proj.cam.target, Depth::point);
                let (x, y, _) = proj.cam.basis();
                let plane = Plane { origin, x, y };
                // A kept face wins. Otherwise a stroke that starts on a face follows the model
                // with Follow curvature on, or keeps to that face with it off.
                let started_on = pressed_face;
                let kept = tool.brush.kept(on_faces);
                let on_model = kept.is_none() && follow && started_on.is_some();
                let face = kept.or(started_on.filter(|_| !follow));
                tool.brush.depth.get_or_insert(Depth::Point(origin));
                tool.brush.stroke = Some(Freehand { plane, view: *proj, points: vec![pos], tip: pos, spacing: 4.0, diameter, color, face, on_model });
            }
            Event::PointerMoved(pos) if let Some(stroke) = &mut tool.brush.stroke => stroke.sample(pos, stroke.spacing),
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, .. } if let Some(mut stroke) = tool.brush.stroke.take() => {
                let spacing = if stroke.points.len() == 1 { 3.0 } else { 1.0 };
                stroke.sample(pos, spacing);
                if stroke.points.len() >= 2 {
                    commit_stroke(app, stroke, ui.ctx());
                }
            }
            Event::PointerGone => tool.brush.stroke = None,
            _ => {}
        }
    }
}

fn commit_stroke(app: &mut SolveApp, mut stroke: Freehand, ctx: &egui::Context) {
    let on_faces = match stroke.face.clone() {
        Some(face) => Some(stroke.on_face(app, &face)),
        None if stroke.on_model => Some(Some(stroke.on_model(app, ctx))),
        None => None,
    };
    if let Some(runs) = on_faces {
        // One stroke for each run of samples on the model, so a stroke never joins two faces
        // across empty space.
        let Some(runs) = runs else {
            app.set_status(tr!("sketch.brush_3d.face_lost"), true);
            return;
        };
        let strokes: Vec<_> = runs.into_iter().filter_map(|run| Some((*run.first()?, stroke.params(run)?))).collect();
        if strokes.is_empty() {
            // The face is there, but too little of the stroke crosses it to draw.
            app.set_status(tr!("sketch.brush_3d.face_missed"), true);
            return;
        }
        for (first, params) in strokes {
            match app.run(COMMAND, params) {
                Ok(reply) => {
                    // The next stroke in empty space starts at this depth once the stroke is in the
                    // sketch: not for a reply that waits for the agent's turn to end.
                    let added = reply["curves"].as_array().is_some_and(|curves| !curves.is_empty()) && reply.get("queued").is_none();
                    if added && let Some(tool) = app.tool.as_mut() {
                        tool.brush.depth = Some(Depth::Point(first));
                    }
                    app.set_tool_hint(crate::tools::hint(COMMAND));
                }
                Err(error) => {
                    app.set_status(error, true);
                    return;
                }
            }
        }
        return;
    }
    if let Some(depth) = app.tool.as_mut().and_then(|tool| tool.brush.depth.take()) {
        let Some(origin) = depth.resolve(app) else {
            app.set_status(tr!("sketch.brush_3d.depth_lost"), true);
            return;
        };
        stroke.plane.origin = origin;
    }
    if let Some(tool) = app.tool.as_mut() {
        tool.brush.depth = Some(Depth::Point(stroke.plane.origin));
    }
    if let Some(params) = stroke.finish() {
        match app.run(COMMAND, params) {
            Ok(_) => app.set_tool_hint(crate::tools::hint(COMMAND)),
            Err(error) => app.set_status(error, true),
        }
    }
}

/// The shapes the brush panel offers, in order: each shape (`None`: freehand strokes), its icon,
/// its name's message id and its scenario handle.
const SHAPES: [(Option<BrushShape>, &str, &str, &str); 5] = [
    (None, "spline", "sketch.brush_3d.freehand", "freehand"),
    (Some(BrushShape::Line), "line", "sketch.brush_3d.line", "line"),
    (Some(BrushShape::Arrow), "drawing_leader", "sketch.brush_3d.arrow", "arrow"),
    (Some(BrushShape::Rectangle), "rect", "sketch.brush_3d.rectangle", "rectangle"),
    (Some(BrushShape::Ellipse), "ellipse", "sketch.brush_3d.ellipse", "ellipse"),
];

/// The least drag, in screen points, that draws a shape: a click alone draws nothing.
const LEAST_SHAPE_DRAG: f32 = 3.0;

/// The brush panel's row of shapes. The shape clicked, if any.
fn shape_picker(ui: &mut Ui, shown: Option<BrushShape>) -> Option<Option<BrushShape>> {
    let mut choice = None;
    ui.label(tr!("sketch.brush_3d.shape"));
    let t = solidcraft_theme::Tokens::get();
    let spacing = t.space_3;
    // The same button size as the colour row's below it.
    let side = ((ui.available_width() - spacing * 8.0) / 9.0).clamp(16.0, t.control_height);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = spacing;
        for (shape, icon, id, handle) in SHAPES {
            let (_, rect) = ui.allocate_space(egui::Vec2::splat(side));
            let label = solidcraft_ui_text::tr_by_id(id);
            let response = crate::ui_kit::icon_button_at(ui, rect, icon, label);
            let selected = shown == shape;
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, label));
            crate::panel_runtime::register_content_focus(ui.ctx(), &response);
            crate::scenario::publish_handle(&format!("brush_3d:shape:{handle}"), rect.center());
            if selected {
                ui.painter().rect_stroke(rect, t.control_radius, Stroke::new(1.5, t.form_primary), egui::StrokeKind::Inside);
            }
            if response.clicked() {
                // A pointer click leaves the brush's shortcuts available.
                if response.clicked_by(PointerButton::Primary) {
                    response.surrender_focus();
                }
                choice = Some(shape);
            }
        }
    });
    choice
}

/// Makes the brush draw `shape` (`None`: freehand strokes) from the next press on.
pub(crate) fn choose_shape(app: &mut SolveApp, shape: Option<BrushShape>) {
    app.ink_shape = shape;
    select_mode(app, Mode::Draw);
    if let Some(tool) = app.tool.as_mut() {
        tool.brush.stroke = None;
        tool.brush.shape = None;
    }
    app.set_tool_hint(if shape.is_some() { tr!("sketch.hint.brush_3d_shape").to_owned() } else { crate::tools::hint(COMMAND) });
}

/// A shape the brush is dragging out ([`brush_shapes`]).
#[derive(Clone, Debug)]
struct ShapeDrag {
    shape: BrushShape,
    view: Proj,
    /// Where the press was in the view.
    press: Pos2,
    /// The pointer's latest place in the view.
    tip: Pos2,
    /// Where the shape starts: the press on the shape's plane.
    from: Vec3,
    /// The plane the shape lies on, through `from`.
    plane: ShapePlane,
    /// How far the shape is lifted off the surface it is drawn on, toward the viewer: half the
    /// brush along the face normal, so the pointer picks both corners on the face itself.
    lift: [f64; 3],
    /// Where the shape ends now: the pointer on the plane, constrained while Shift is held.
    to: Vec3,
    diameter: f64,
    color: Option<[u8; 3]>,
}

impl ShapeDrag {
    /// Moves the shape's end to the pointer on its plane, constrained with `shift`.
    fn aim(&mut self, shift: bool) {
        let (origin, direction) = self.view.ray(self.tip);
        // The pointer on the surface under the shape, then lifted as the first corner was.
        let surface = Vec3::from(affine::parallelogram_point(self.from.into(), self.lift, [0.0; 3], -1.0, 0.0));
        let plane = Plane { origin: surface, x: self.plane.x_axis.into(), y: self.plane.y_axis.into() };
        let Some(point) = points::line_plane_point(&plane, origin, direction) else { return };
        let point = Vec3::from(affine::parallelogram_point(point.into(), self.lift, [0.0; 3], 1.0, 0.0));
        let constrained = shift.then(|| brush_shapes::constrained(self.shape, self.from.into(), point.into(), self.plane).ok()).flatten();
        self.to = constrained.map_or(point, Vec3::from);
    }

    /// The shape's strokes as the command will add them; `None` while it has no size.
    fn strokes(&self) -> Option<Vec<Vec<Vec3>>> {
        if (self.tip - self.press).length() < LEAST_SHAPE_DRAG {
            return None;
        }
        brush_shapes::shape_strokes(self.shape, self.from.into(), self.to.into(), self.plane, self.diameter).ok()
    }

    fn params(&self) -> Value {
        json!({
            "shape": self.shape, "from": <[f64; 3]>::from(self.from), "to": <[f64; 3]>::from(self.to),
            "x_axis": self.plane.x_axis, "y_axis": self.plane.y_axis, "diameter": self.diameter, "color": self.color,
        })
    }

    fn paint(&self, painter: &egui::Painter) {
        let Some(strokes) = self.strokes() else { return };
        let color = ink_color(self.color);
        let width = ink_width_at(&self.view, render_width(&self.view, self.diameter, 0.0), self.from).min(1024.0);
        for stroke in strokes {
            let screen: Vec<Pos2> = stroke.into_iter().filter_map(|point| self.view.to_screen(point)).collect();
            for &end in screen.first().into_iter().chain(screen.last()) {
                painter.circle_filled(end, width * 0.5, color);
            }
            if screen.len() >= 2 {
                painter.add(Shape::line(screen, Stroke::new(width, color)));
            }
        }
    }
}

/// The brush's input while it draws shapes: a press starts the shape where a freehand stroke
/// would start, a drag sizes it, and the release adds it.
fn shape_input(app: &mut SolveApp, ui: &Ui, proj: &Proj, inside: bool, shape: BrushShape) {
    if inside {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    let shift = ui.input(|i| i.modifiers.shift);
    if let Some(tool) = app.tool.as_mut()
        && tool.brush.shape.as_ref().is_some_and(|drag| drag.view.cam != proj.cam || drag.view.rect != proj.rect)
    {
        tool.brush.shape = None;
    }
    let events = ui.input(|i| i.events.clone());
    for event in events {
        match event {
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } if brush_can_start(app, proj, inside, pos) => {
                let drag = start_shape(app, ui.ctx(), proj, pos, shape);
                if let Some(tool) = app.tool.as_mut() {
                    tool.brush.shape = drag;
                }
            }
            Event::PointerMoved(pos) => {
                if let Some(drag) = app.tool.as_mut().and_then(|tool| tool.brush.shape.as_mut())
                    && drag.view.rect.contains(pos)
                {
                    drag.tip = pos;
                }
            }
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers } => {
                if let Some(mut drag) = app.tool.as_mut().and_then(|tool| tool.brush.shape.take()) {
                    if drag.view.rect.contains(pos) {
                        drag.tip = pos;
                    }
                    // Shift as it was at the release, which the frame's last state may no longer show.
                    drag.aim(modifiers.shift);
                    commit_shape(app, &drag);
                }
            }
            Event::PointerGone => {
                if let Some(tool) = app.tool.as_mut() {
                    tool.brush.shape = None;
                }
            }
            _ => {}
        }
    }
    if let Some(drag) = app.tool.as_mut().and_then(|tool| tool.brush.shape.as_mut()) {
        drag.aim(shift);
        ui.ctx().request_repaint();
    }
}

/// The shape a press at `pos` starts, on the plane a freehand stroke would lie on. With Draw on
/// faces on: a flat face (the face picked before the brush started, or the face under the press)
/// lifted by half the brush toward the viewer; for a curved face the sheet facing the view
/// through the press, lifted the same way; else the sheet facing the view at the brush's depth.
fn start_shape(app: &mut SolveApp, ctx: &egui::Context, proj: &Proj, pos: Pos2, shape: BrushShape) -> Option<ShapeDrag> {
    let (diameter, color) = (app.ink_diameter, app.ink_color);
    let ray = proj.ray(pos);
    let (x, y, _) = proj.cam.basis();
    let facing = ShapePlane { x_axis: x.into(), y_axis: y.into() };
    let drag = |from: Vec3, plane: ShapePlane, lift: [f64; 3]| ShapeDrag {
        shape,
        view: *proj,
        press: pos,
        tip: pos,
        from,
        plane,
        lift,
        to: from,
        diameter,
        color,
    };
    let tool = app.tool.as_ref()?;
    // A face kept from before the brush started, while Draw on faces is on: the press found on
    // it, as a freehand stroke finds its points, so a curved face gets the same lifted start as
    // one picked by the press.
    let face = tool.brush.kept(app.preferences.brush_draw_on_faces).map(|face| {
        let hit = kept_face_hit(app, &face, ray);
        (face, hit)
    });
    let face = face.or_else(|| {
        if !app.preferences.brush_draw_on_faces {
            return None;
        }
        match depth_at(app, proj, pos, ctx, None) {
            Some(Hit::Face { body, index, point }) => Some((BrushFace { body, face: index }, Some(point))),
            _ => None,
        }
    });
    let lift = diameter * 0.5;
    if let Some((face, hit)) = face {
        if let Some((from, plane, up)) = flat_face_plane(app, &face, ray, lift) {
            return Some(drag(from, plane, up));
        }
        let toward_eye = points::unit_direction([-ray.1.x, -ray.1.y, -ray.1.z]);
        if let Some((point, toward_eye)) = hit.zip(toward_eye) {
            let up = affine::parallelogram_point([0.0; 3], toward_eye, [0.0; 3], lift, 0.0);
            return Some(drag(Vec3::from(affine::parallelogram_point(point.into(), up, [0.0; 3], 1.0, 0.0)), facing, up));
        }
    }
    let origin = match &tool.brush.depth {
        Some(depth) => depth.resolve(app),
        None => Some(proj.cam.target),
    };
    let Some(origin) = origin else {
        app.set_status(tr!("sketch.brush_3d.depth_lost"), true);
        return None;
    };
    let from = points::line_plane_point(&Plane { origin, x, y }, ray.0, ray.1)?;
    Some(drag(from, facing, [0.0; 3]))
}

/// Where `ray` first meets the kept `face` of its body (any face of a mesh body), if it does.
fn kept_face_hit(app: &SolveApp, face: &BrushFace, ray: (Vec3, Vec3)) -> Option<Vec3> {
    let world = crate::open_meshing::shown_world(app);
    let body = &world.body(&face.body)?.body;
    let mesh = body.is_mesh();
    let hit = body.fire_rays(&[ray]).into_iter().next()?.ok().flatten()?;
    (mesh || hit.face == face.face).then_some(hit.point)
}

/// Where `ray` meets the flat `face`, lifted by `lift` toward the viewer, the face's plane and the
/// lift as a vector along the face normal. `None` for a curved face, a mesh body, a face that is
/// gone or a ray along the face.
fn flat_face_plane(app: &SolveApp, face: &BrushFace, (origin, direction): (Vec3, Vec3), lift: f64) -> Option<(Vec3, ShapePlane, [f64; 3])> {
    let world = crate::open_meshing::shown_world(app);
    let body = &world.body(&face.body)?.body;
    if body.is_mesh() {
        return None;
    }
    let plane = body.planar_face(face.face)?;
    let [x, y] = affine::orthonormal_axes(plane.x.into(), plane.y.into()).ok()?;
    let (point, normal) = ink_faces::plane_hit(&plane, origin, direction)?;
    let toward_eye = affine::same_sense(normal.into(), [-direction.x, -direction.y, -direction.z])?;
    let up = affine::parallelogram_point([0.0; 3], toward_eye, [0.0; 3], lift, 0.0);
    let from = Vec3::from(affine::parallelogram_point(point.into(), up, [0.0; 3], 1.0, 0.0));
    Some((from, ShapePlane { x_axis: x, y_axis: y }, up))
}

fn commit_shape(app: &mut SolveApp, drag: &ShapeDrag) {
    if drag.strokes().is_none() {
        return;
    }
    match app.run(SHAPE, drag.params()) {
        Ok(reply) => {
            // The next stroke in empty space starts at this shape's depth, once the shape is in the
            // sketch: not for a reply that waits for the agent's turn to end.
            let added = reply["curves"].as_array().is_some_and(|curves| !curves.is_empty()) && reply.get("queued").is_none();
            if added && let Some(tool) = app.tool.as_mut() {
                tool.brush.depth = Some(Depth::Point(drag.from));
            }
            app.set_tool_hint(tr!("sketch.hint.brush_3d_shape").to_owned());
        }
        Err(error) => app.set_status(error, true),
    }
}

pub(crate) fn pending_erase(app: &SolveApp) -> Option<(u64, &BTreeSet<String>)> {
    let tool = app.tool.as_ref().filter(|tool| tool.kind == Kind::Brush3d && tool.brush.mode == Mode::Erase)?;
    Some((crate::sketch_view::active_sketch(app)?, &tool.brush.erase.as_ref()?.strokes))
}

fn erase_input(app: &mut SolveApp, ui: &Ui, proj: &Proj, inside: bool, navigating: bool) {
    let Some(sketch) = crate::workspace::focused_sketch(app) else { return };
    let (focused, down) = ui.input(|i| (i.focused, i.pointer.primary_down()));
    if navigating || !focused {
        if let Some(tool) = app.tool.as_mut() {
            tool.brush.erase = None;
        }
        return;
    }
    if inside {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    let events = ui.input(|i| i.events.clone());
    for event in events {
        match event {
            Event::PointerButton { pos, button: PointerButton::Primary, pressed, .. } => {
                if pressed {
                    let start = brush_can_start(app, proj, inside, pos);
                    if let Some(tool) = app.tool.as_mut() {
                        tool.brush.erase = start.then(Erase::default);
                    }
                }
                erase_to(app, ui, proj, sketch, pos);
                if !pressed {
                    let erased = app.tool.as_mut().and_then(|tool| tool.brush.erase.take());
                    if let Some(erase) = erased.filter(|erase| !erase.strokes.is_empty()) {
                        let items: Vec<_> = erase.strokes.into_iter().map(|id| Sel::ExternalSketchCurve { sketch, id }).collect();
                        crate::delete::request(app, json!({"items": items}));
                        return;
                    }
                }
            }
            Event::PointerMoved(pos) => erase_to(app, ui, proj, sketch, pos),
            // Cancel when the original pointer disappears.
            Event::PointerGone => {
                if let Some(tool) = app.tool.as_mut() {
                    tool.brush.erase = None;
                }
            }
            _ => {}
        }
    }
    if !down && let Some(tool) = app.tool.as_mut() {
        tool.brush.erase = None;
    }
}

fn erase_to(app: &mut SolveApp, ui: &Ui, proj: &Proj, sketch: u64, pos: Pos2) {
    let visible = proj.rect.contains(pos) && !crate::shell::covered(app, pos);
    let Some(erase) = app.tool.as_mut().and_then(|tool| tool.brush.erase.as_mut()) else { return };
    let last = std::mem::replace(&mut erase.last, visible.then_some(pos));
    if !visible || last == Some(pos) {
        return;
    }
    let from = last.unwrap_or(pos);
    let Some(contacts) = erase_contacts(app, proj, sketch, from, pos) else { return };
    let strokes = contacts
        .into_iter()
        .filter(|&point| !crate::shell::covered(app, point))
        .filter_map(|point| match depth_at(app, proj, point, ui.ctx(), Some(sketch))? {
            Hit::SketchCurve { id, .. } => Some(id),
            _ => None,
        })
        .collect::<Vec<_>>();
    if !strokes.is_empty()
        && let Some(erase) = app.tool.as_mut().and_then(|tool| tool.brush.erase.as_mut())
    {
        erase.strokes.extend(strokes);
        ui.ctx().request_repaint();
    }
}

fn erase_contacts(app: &SolveApp, proj: &Proj, sketch: u64, from: Pos2, to: Pos2) -> Option<Vec<Pos2>> {
    let world = crate::open_meshing::shown_world(app);
    let mut cache = app.viewport.ink_pick.lock().ok()?;
    cache.update(app, &world, proj);
    let path_bounds = egui::Rect::from_two_pos(from, to).expand(BRUSH_PICK_REACH);
    let pending = pending_erase(app).map(|(_, strokes)| strokes);
    let mut contacts = Vec::new();
    for stroke in &cache.strokes {
        if stroke.sketch != sketch || !stroke.bounds.intersects(path_bounds) || pending.is_some_and(|ids| ids.contains(&stroke.wire)) {
            continue;
        }
        contacts.extend(stroke.segments.iter().filter_map(|&[a, b]| sweep_contact(from, to, a, b)));
    }
    contacts.sort_unstable_by(|a, b| a.distance_sq(from).total_cmp(&b.distance_sq(from)));
    contacts.dedup();
    Some(contacts)
}

impl Freehand {
    fn finish(self) -> Option<serde_json::Value> {
        let points: Vec<_> = self
            .points
            .iter()
            .filter_map(|&pos| {
                let (origin, direction) = self.view.ray(pos);
                points::line_plane_point(&self.plane, origin, direction)
            })
            .collect();
        self.params(points)
    }

    /// Where each sample meets `face`, lifted off it by half the stroke's diameter toward the
    /// viewer, so the stroke lies on the face and is not hidden in it, in runs of samples that
    /// meet it ([`ink_faces::lifted_runs`]). A sample that misses a flat face uses the face's
    /// plane. A sample that misses a curved face ends a run. `None` when the face is gone.
    fn on_face(&self, app: &SolveApp, face: &BrushFace) -> Option<Vec<Vec<Vec3>>> {
        let world = crate::open_meshing::shown_world(app);
        let body = &world.body(&face.body)?.body;
        let mesh = body.is_mesh();
        if !mesh && face.face >= body.face_count() {
            return None;
        }
        let plane = if mesh { None } else { body.planar_face(face.face) };
        let rays: Vec<_> = self.points.iter().map(|&pos| self.view.ray(pos)).collect();
        let hits: Vec<_> = rays
            .iter()
            .zip(body.fire_rays(&rays))
            .map(|(&(origin, direction), hit)| {
                let hit = hit.ok().flatten().filter(|hit| mesh || hit.face == face.face);
                match (&plane, hit) {
                    // A flat face: the exact point on its plane, behind anything in front of it.
                    (Some(plane), _) => ink_faces::plane_hit(plane, origin, direction).map(|(point, normal)| FaceHit { point, normal, body: 0 }),
                    (None, Some(hit)) => Some(FaceHit { point: hit.point, normal: hit.normal, body: 0 }),
                    (None, None) => None,
                }
            })
            .collect();
        Some(self.lifted(&rays, &hits))
    }

    /// Where each sample meets the model under it: the body the pointer picks there, hit by an
    /// exact ray, lifted off its face as [`Freehand::on_face`] does. A sample over no body ends a
    /// run; no runs when no sample meets the model.
    fn on_model(&self, app: &SolveApp, ctx: &egui::Context) -> Vec<Vec<Vec3>> {
        let world = crate::open_meshing::shown_world(app);
        let section = viewport::section_planes(app);
        let rays: Vec<_> = self.points.iter().map(|&pos| self.view.ray(pos)).collect();
        // The pick (on the display mesh) only names the body under each sample; the point and
        // the normal come from the body's exact faces.
        let picked: Vec<Option<String>> = self
            .points
            .iter()
            .map(|&pos| match crate::view_pick::brush_face(app, &world, &self.view, pos, &section, ctx) {
                Some(Some(Hit::Face { body, .. })) => Some(body),
                _ => None,
            })
            .collect();
        let mut hits = vec![None; rays.len()];
        let names: BTreeSet<&String> = picked.iter().flatten().collect();
        for (index, name) in names.into_iter().enumerate() {
            let Some(shown) = world.body(name) else { continue };
            let samples: Vec<usize> = picked.iter().enumerate().filter(|(_, body)| body.as_ref() == Some(name)).map(|(i, _)| i).collect();
            let these: Vec<_> = samples.iter().filter_map(|&i| rays.get(i).copied()).collect();
            for (&i, hit) in samples.iter().zip(shown.body.fire_rays(&these)) {
                if let (Some(slot), Ok(Some(hit))) = (hits.get_mut(i), hit) {
                    *slot = Some(FaceHit { point: hit.point, normal: hit.normal, body: index });
                }
            }
        }
        self.lifted(&rays, &hits)
    }

    /// Each hit lifted by half the stroke's diameter toward the viewer, in runs of samples that
    /// meet the model ([`ink_faces::lifted_runs`]).
    fn lifted(&self, rays: &[(Vec3, Vec3)], hits: &[Option<FaceHit>]) -> Vec<Vec<Vec3>> {
        let directions: Vec<_> = rays.iter().map(|&(_, direction)| direction).collect();
        ink_faces::lifted_runs(&directions, hits, self.diameter * 0.5)
    }

    /// The command's parameters for the stroke through `points`.
    fn params(&self, points: Vec<Vec3>) -> Option<serde_json::Value> {
        // Keep the visible shape while avoiding redundant spline spans.
        let points_per_mm = ink_width_at(&self.view, render_width(&self.view, 1.0, 0.0), points.first().copied().unwrap_or(self.plane.origin));
        let tolerance = 0.75 / f64::from(points_per_mm.max(1e-6));
        let points = points::simplify_polyline(&points, tolerance, 1e-9);
        (points.len() >= 2).then(|| {
            json!({
                "points": points.into_iter().map(|p| [p.x, p.y, p.z]).collect::<Vec<_>>(),
                "diameter": self.diameter, "color": self.color,
            })
        })
    }

    fn sample(&mut self, pos: Pos2, spacing: f32) {
        if !self.view.rect.contains(pos) {
            return;
        }
        self.tip = pos;
        if self.points.last().is_none_or(|last| (pos - *last).length_sq() < spacing * spacing) {
            return;
        }
        if self.points.len() == MAX_FIT_POINTS {
            // Keep both the early and late parts of a very long stroke.
            let mut i = 0;
            self.points.retain(|_| {
                i += 1;
                i % 2 == 1
            });
            self.spacing *= 2.0;
        }
        self.points.push(pos);
    }
}

impl Brush {
    pub(crate) fn paint(&self, painter: &egui::Painter) {
        if let Some(shape) = &self.shape {
            shape.paint(painter);
        }
        let Some(stroke) = &self.stroke else { return };
        let color = ink_color(stroke.color);
        let width = ink_width_at(&stroke.view, render_width(&stroke.view, stroke.diameter, 0.0), stroke.plane.origin).min(1024.0);
        let mut screen = stroke.points.clone();
        if screen.last() != Some(&stroke.tip) {
            screen.push(stroke.tip);
        }
        for &end in screen.first().into_iter().chain(screen.last()) {
            painter.circle_filled(end, width * 0.5, color);
        }
        if screen.len() >= 2 {
            painter.add(Shape::line(screen, Stroke::new(width, color)));
        }
    }
}

/// Only a hit updates the depth. Moving into empty space clears the highlight.
pub(crate) fn depth_hover(app: &mut SolveApp, proj: &Proj, pos: Option<Pos2>, ctx: &egui::Context) -> Option<Hit> {
    let sample = pos.filter(|_| app.tool.as_ref().is_none_or(|tool| tool.brush.stroke.is_none() && tool.brush.shape.is_none()));
    let erase = erasing(app).then(|| crate::workspace::focused_sketch(app)).flatten();
    let pos = sample?;
    let hit = depth_at(app, proj, pos, ctx, erase)?;
    if let Some(tool) = app.tool.as_mut().filter(|tool| tool.kind == Kind::Brush3d && tool.brush.mode != Mode::Erase) {
        tool.brush.depth = match &hit {
            Hit::Face { body, index, point } => Some(Depth::Face { point: *point, body: body.clone(), face: *index, ray: proj.ray(pos) }),
            Hit::SketchCurve { point, .. } => Some(Depth::Point(*point)),
            _ => return None,
        };
    }
    Some(hit)
}

fn depth_at(app: &SolveApp, proj: &Proj, pos: Pos2, ctx: &egui::Context, erase: Option<u64>) -> Option<Hit> {
    let world = crate::open_meshing::shown_world(app);
    let section = viewport::section_planes(app);
    let face = crate::view_pick::brush_face(app, &world, proj, pos, &section, ctx)?;
    let view = proj.cam.view();
    let face_depth = match &face {
        Some(Hit::Face { point, .. }) => Some(view.apply(*point)[2]),
        _ => None,
    };
    if let Some(hit) = nearby_ink(app, &world, proj, pos, BRUSH_PICK_REACH, erase, |point| {
        crate::view_pick::section_keeps(&section, point) && face_depth.is_none_or(|depth| depth - view.apply(point)[2] <= 1e-6)
    }) {
        return Some(hit);
    }
    face.filter(|_| erase.is_none())
}

const BRUSH_PICK_REACH: f32 = 2.0;

#[derive(Default)]
pub(crate) struct InkPickCache {
    key: u64,
    world: std::sync::Weak<ModelState>,
    strokes: Vec<ScreenStroke>,
}

struct ScreenStroke {
    sketch: u64,
    wire: String,
    straight: bool,
    placement: Arc<InkPlacement>,
    bounds: egui::Rect,
    segments: Vec<[ScreenPoint; 2]>,
}

#[derive(Clone, Copy)]
struct ScreenPoint {
    world: Vec3,
    screen: Pos2,
    radius: f32,
}

impl ScreenStroke {
    fn hit(&self, point: Vec3) -> Hit {
        Hit::SketchCurve { sketch: self.sketch, id: self.wire.clone(), straight: self.straight, point, ink_frame: Some(self.placement.clone()) }
    }
}

fn screen_segment_parameter(point: Pos2, a: Pos2, b: Pos2) -> f32 {
    let xy = |p: Pos2| (f64::from(p.x), f64::from(p.y));
    solidcraft_viewport::nearest_on_screen_segment(xy(point), xy(a), xy(b)) as f32
}

/// A point of the pointer path whose pick band intersects the projected ink segment.
fn sweep_contact(from: Pos2, to: Pos2, a: ScreenPoint, b: ScreenPoint) -> Option<Pos2> {
    let bounds = egui::Rect::from_two_pos(a.screen, b.screen).expand(a.radius.max(b.radius) + BRUSH_PICK_REACH);
    if !bounds.intersects(egui::Rect::from_two_pos(from, to)) {
        return None;
    }
    let xy = |p: Pos2| [f64::from(p.x), f64::from(p.y)];
    let radii = [f64::from(a.radius + BRUSH_PICK_REACH), f64::from(b.radius + BRUSH_PICK_REACH)];
    let [x, y] = points::segment_band_contact([xy(from), xy(to)], [xy(a.screen), xy(b.screen)], radii)?;
    Some(Pos2::new(x as f32, y as f32))
}

impl InkPickCache {
    fn update(&mut self, app: &SolveApp, world: &std::sync::Arc<ModelState>, proj: &Proj) {
        use std::hash::{Hash, Hasher};
        let session = &app.session;
        let mut key = std::collections::hash_map::DefaultHasher::new();
        crate::sketch_display::projection_key(proj, 1.0).hash(&mut key);
        session.active_component.hash(&mut key);
        session.active_occurrence_path.hash(&mut key);
        session.active_sketch.hash(&mut key);
        session.visibility.hidden_sketches.hash(&mut key);
        session.visibility.hidden_sketch_copies.hash(&mut key);
        session.visibility.shown_sketches.hash(&mut key);
        session.visibility.hidden_folders.hash(&mut key);
        session.visibility.hidden_occurrences.hash(&mut key);
        let selected: BTreeSet<_> = viewport::selected_ink_sketches(app, world).collect();
        selected.hash(&mut key);
        let edit = stroke_edit(app);
        if let Some(edit) = edit.filter(|edit| edit.diameter.is_some()) {
            edit.strokes.hash(&mut key);
            edit.diameter.map(f64::to_bits).hash(&mut key);
        }
        let key = key.finish();
        if self.key == key && self.world.as_ptr() == std::sync::Arc::as_ptr(world) {
            return;
        }
        self.key = key;
        self.world = std::sync::Arc::downgrade(world);
        self.strokes.clear();
        for ss in &world.sketches {
            if !ss.sketch.wires.iter().any(|wire| wire.ink_diameter.is_some()) {
                continue;
            }
            let sketch = ss.feature;
            for placement in viewport::ink_placements(app, world, sketch, selected.contains(&sketch)) {
                let placement = Arc::new(placement);
                for wire in &ss.sketch.wires {
                    let Some(diameter) = wire.ink_diameter else { continue };
                    let diameter = edit.and_then(|edit| edit.preview(sketch, wire)).map_or(diameter, |(width, _)| width);
                    let width = render_width(proj, diameter, 0.0);
                    let at = |&world: &Vec3| {
                        let world = Vec3::from(affine::apply_point(&placement.frame, world.into()));
                        let screen = proj.to_screen(world)?;
                        Some(ScreenPoint { world, screen, radius: ink_width_at(proj, width, world).min(1024.0) * 0.5 })
                    };
                    let mut bounds = egui::Rect::NOTHING;
                    let mut previous = None;
                    let mut segments = Vec::new();
                    for point in wire.pts.iter().map(at) {
                        if let Some((a, b)) = std::mem::replace(&mut previous, point).zip(point) {
                            bounds = bounds.union(egui::Rect::from_two_pos(a.screen, b.screen).expand(a.radius.max(b.radius)));
                            segments.push([a, b]);
                        }
                    }
                    if !segments.is_empty() {
                        self.strokes.push(ScreenStroke {
                            sketch,
                            wire: wire.id.clone(),
                            straight: wire.fit.len() == 2,
                            placement: placement.clone(),
                            bounds,
                            segments,
                        });
                    }
                }
            }
        }
    }
}

/// The visible stroke nearest the pointer. Intersecting ink takes the frontmost depth;
/// a stroke just outside its width is only eligible within the pick tolerance.
pub(crate) fn nearby_ink(
    app: &SolveApp,
    world: &std::sync::Arc<ModelState>,
    proj: &Proj,
    pos: Pos2,
    tolerance: f32,
    only: Option<u64>,
    visible: impl Fn(Vec3) -> bool,
) -> Option<Hit> {
    let mut hit = None;
    scan_nearby_ink(app, world, proj, InkProbe { pos, tolerance, only }, false, visible, |_, ink| hit = Some(ink));
    hit
}

/// Every displayed stroke near the pointer for Select Other, nearest first.
pub(crate) fn nearby_inks(
    app: &SolveApp,
    world: &Arc<ModelState>,
    proj: &Proj,
    pos: Pos2,
    tolerance: f32,
    visible: impl Fn(Vec3) -> bool,
) -> Vec<Hit> {
    let mut hits = Vec::new();
    scan_nearby_ink(app, world, proj, InkProbe { pos, tolerance, only: None }, true, visible, |rank, hit| hits.push((rank, hit)));
    hits.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    hits.into_iter().map(|(_, hit)| hit).collect()
}

struct InkProbe {
    pos: Pos2,
    tolerance: f32,
    only: Option<u64>,
}

fn scan_nearby_ink(
    app: &SolveApp,
    world: &Arc<ModelState>,
    proj: &Proj,
    probe: InkProbe,
    all: bool,
    visible: impl Fn(Vec3) -> bool,
    mut offer: impl FnMut((f32, f64), Hit),
) {
    let InkProbe { pos, tolerance, only } = probe;
    let Ok(mut cache) = app.viewport.ink_pick.lock() else { return };
    cache.update(app, world, proj);
    let view = proj.cam.view();
    let mut nearest = None;
    let mut nearest_rank = (tolerance, f64::INFINITY);
    let erased = pending_erase(app);
    for stroke in &cache.strokes {
        if only.is_some_and(|sketch| stroke.sketch != sketch)
            || erased.is_some_and(|(sketch, ids)| sketch == stroke.sketch && ids.contains(&stroke.wire))
            || !stroke.bounds.expand(nearest_rank.0).contains(pos)
        {
            continue;
        }
        let mut closest = None;
        let mut rank = nearest_rank;
        for &[a, b] in &stroke.segments {
            let line = b.screen - a.screen;
            let t = screen_segment_parameter(pos, a.screen, b.screen);
            let screen = a.screen + line * t;
            let radius = egui::lerp(a.radius..=b.radius, t);
            let gap = ((pos - screen).length() - radius).max(0.0);
            if gap > rank.0 {
                continue;
            }
            let (o, d) = proj.ray(screen);
            let point = viewport::ray_segment_closest(o, d, a.world, b.world);
            let next = (gap, -view.apply(point)[2]);
            let [_, _, z, w] = proj.vp.apply(point);
            if next < rank && (0.0..=w).contains(&z) && visible(point) {
                closest = Some(point);
                rank = next;
            }
        }
        if let Some(point) = closest {
            if all {
                offer(rank, stroke.hit(point));
            } else {
                nearest = Some((stroke, point));
                nearest_rank = rank;
            }
        }
    }
    if let Some((stroke, point)) = nearest {
        offer(nearest_rank, stroke.hit(point));
    }
}

pub(crate) fn selected_strokes(app: &SolveApp) -> Option<Vec<Value>> {
    let world = crate::open_meshing::shown_world(app);
    Some(stroke_selection(app, &world)?.into_iter().map(|(sketch, wire)| json!({"sketch": sketch, "wire": wire.id})).collect())
}

/// Whether the whole selection can be edited or scaled as strokes.
pub(crate) fn has_stroke_selection(app: &SolveApp) -> bool {
    let selection = &app.session.selection;
    !selection.is_empty() && {
        let world = crate::open_meshing::shown_world(app);
        selection.iter().all(|sel| selection_wires(&world, sel).next().is_some())
    }
}

/// Copy takes directly selected strokes. A Browser sketch still copies as a whole sketch.
pub(crate) fn can_copy_strokes(app: &SolveApp) -> bool {
    app.session.selection.iter().all(|sel| matches!(sel, Sel::ExternalSketchCurve { .. })) && has_stroke_selection(app)
}

/// The owning sketch of a directly picked stroke.
pub(crate) fn stroke_sketch(app: &SolveApp, sel: &Sel) -> Option<u64> {
    let Sel::ExternalSketchCurve { sketch, id } = sel else { return None };
    ink_wire(&crate::open_meshing::shown_world(app), *sketch, id).map(|_| *sketch)
}

fn stroke_selection<'a>(app: &SolveApp, world: &'a ModelState) -> Option<Vec<(u64, &'a Wire)>> {
    let mut strokes = Vec::new();
    let mut seen = BTreeSet::new();
    for sel in &app.session.selection {
        let mut wires = selection_wires(world, sel).peekable();
        wires.peek()?;
        strokes.extend(wires.filter(|(sketch, wire)| seen.insert((*sketch, wire.id.as_str()))));
    }
    (!strokes.is_empty()).then_some(strokes)
}

fn selection_wires<'a>(world: &'a ModelState, sel: &Sel) -> impl Iterator<Item = (u64, &'a Wire)> {
    let (sketch, wires) = match sel {
        Sel::Feature { id } => (*id, world.sketch(*id).map_or(&[][..], |ss| ss.sketch.wires.as_slice())),
        Sel::ExternalSketchCurve { sketch, id } => (*sketch, ink_wire(world, *sketch, id).map_or(&[][..], std::slice::from_ref)),
        _ => (0, &[][..]),
    };
    wires.iter().filter(|wire| wire.ink_diameter.is_some()).map(move |wire| (sketch, wire))
}

/// A stroke under the pointer is part of the selection when its sketch's row is picked.
pub(crate) fn selected_by_sketch(app: &SolveApp, sel: &Sel) -> bool {
    matches!(sel, Sel::ExternalSketchCurve { sketch, id }
        if app.session.selection.contains(&Sel::Feature { id: *sketch })
            && ink_wire(&crate::open_meshing::shown_world(app), *sketch, id).is_some())
}

pub(crate) fn forget_picks(app: &mut SolveApp) {
    if app.viewport.ink_selected_paths.is_empty() {
        return;
    }
    let selected: BTreeSet<_> = app
        .session
        .selection
        .iter()
        .filter_map(|sel| match sel {
            Sel::ExternalSketchCurve { sketch, id } => Some((*sketch, id.as_str())),
            _ => None,
        })
        .collect();
    let other_sessions: BTreeSet<_> = app.docs.background().map(|session| session.uid).collect();
    app.viewport.ink_selected_paths.retain(|(uid, sketch, id), _| {
        if *uid == app.session.uid { selected.contains(&(*sketch, id.as_str())) } else { other_sessions.contains(uid) }
    });
}

/// Record the selected occurrence, so Copy still uses it after the pointer leaves.
pub(crate) fn remember_pick(app: &mut SolveApp, hit: &Hit) {
    let Hit::SketchCurve { sketch, id, ink_frame: Some(placement), .. } = hit else { return };
    remember_ink_placement(app, *sketch, id, placement.path.clone());
}

pub(crate) fn remember_ink_placement(app: &mut SolveApp, sketch: u64, id: &str, path: Vec<u64>) {
    if app.session.selection.iter().any(|sel| matches!(sel, Sel::ExternalSketchCurve { sketch: owner, id: wire } if *owner == sketch && wire == id)) {
        app.viewport.ink_selected_paths.insert((app.session.uid, sketch, id.to_owned()), path);
    }
}

fn copy_frame(app: &SolveApp, world: &ModelState, sketch: u64, id: &str) -> Mat {
    if let Some(path) = app.viewport.ink_selected_paths.get(&(app.session.uid, sketch, id.to_owned())) {
        if app.session.doc.feature(sketch).is_some_and(|feature| app.session.feature_path(feature.component) == *path) {
            return IDENTITY;
        }
        if let Some(copy) = world.sketch_copies.get(&sketch).and_then(|copies| copies.iter().find(|copy| copy.path == *path)) {
            return copy.delta;
        }
    }
    viewport::sketch_frames(app, world, sketch, solidcraft_engine::view::sketch_shown(&app.session, sketch)).first().copied().unwrap_or(IDENTITY)
}

pub(crate) fn copy_strokes(app: &SolveApp) -> Option<Vec<CopiedInk>> {
    app.session.selection.first()?;
    if !app.session.selection.iter().all(|sel| matches!(sel, Sel::ExternalSketchCurve { .. })) {
        return None;
    }
    let world = crate::open_meshing::shown_world(app);
    app.session
        .selection
        .iter()
        .map(|sel| {
            let (sketch, wire) = selected_ink(&world, sel)?;
            let frame = copy_frame(app, &world, sketch, &wire.id);
            Some(CopiedInk {
                points: wire.fit.iter().map(|&point| affine::apply_point(&frame, point.into())).collect(),
                diameter: wire.ink_diameter?,
                color: wire.ink_color,
            })
        })
        .collect()
}

pub(crate) fn paste_strokes(app: &mut SolveApp, at: Option<Pos2>, in_place: bool) -> bool {
    let mut strokes = app.copied_ink.clone();
    if !in_place {
        let Some(transform) = paste_transform(app, at) else { return false };
        for point in strokes.iter_mut().flat_map(|stroke| &mut stroke.points) {
            *point = affine::apply_point(&transform, *point);
        }
    }
    app.run("sketch.paste_ink", json!({"strokes": strokes})).is_ok()
}

fn paste_transform(app: &SolveApp, at: Option<Pos2>) -> Option<Mat> {
    let center = points::point_bounds_center(app.copied_ink.iter().flat_map(|stroke| stroke.points.iter().copied()))?;
    let (x, y, _) = app.cam.basis();
    let half_point = *width_range(app).start();
    let target = at
        .zip(app.viewport.rect)
        .filter(|(pointer, rect)| rect.contains(*pointer) && !crate::shell::covered(app, *pointer))
        .and_then(|(pointer, rect)| {
            let (origin, direction) = viewport::projection(app, rect).ray(pointer);
            points::line_plane_point(&Plane { origin: center.into(), x, y }, origin, direction)
        })
        .filter(|target| points::point_distance(center, (*target).into()).is_ok_and(|distance| distance.value > half_point));
    if let Some(target) = target {
        return affine::translation_between(center, target.into()).ok();
    }
    let offset = 32.0 * half_point;
    affine::translation(affine::parallelogram_point([0.0; 3], x.into(), y.into(), offset, -offset)).ok()
}

pub(crate) fn stroke_edit(app: &SolveApp) -> Option<&EditStroke> {
    let crate::dialogs::Kind::EditInk(edit) = &app.dialog.as_ref()?.kind else { return None };
    Some(edit)
}

#[derive(Clone, Debug)]
pub struct EditStroke {
    strokes: BTreeMap<u64, BTreeSet<String>>,
    initial_width: f64,
    width_range: RangeInclusive<f64>,
    initial_color: Option<[u8; 3]>,
    diameter: Option<f64>,
    /// `diameter` as the slider set it, in the design's unit.
    typed: Option<f64>,
    color: Option<[u8; 3]>,
    picking_color: bool,
}

impl EditStroke {
    pub(crate) fn selected(app: &SolveApp) -> Option<Self> {
        let world = crate::open_meshing::shown_world(app);
        let selection = stroke_selection(app, &world)?;
        let (_, first) = selection.first().copied()?;
        let mut strokes = BTreeMap::<_, BTreeSet<_>>::new();
        let initial_width = first.ink_diameter?;
        let (mut min, mut max) = (initial_width, initial_width);
        for (sketch, wire) in selection {
            let diameter = wire.ink_diameter?;
            min = min.min(diameter);
            max = max.max(diameter);
            strokes.entry(sketch).or_default().insert(wire.id.clone());
        }
        Some(Self {
            strokes,
            initial_width,
            width_range: min..=max,
            initial_color: first.ink_color,
            diameter: None,
            typed: None,
            color: None,
            picking_color: false,
        })
    }

    pub(crate) fn fields(&mut self, app: &SolveApp, host: &mut impl crate::dialogs::tool_body::ToolBody) {
        use crate::tool_form::{Accessory, Content, Control, Field, Swatch};
        let (scale, format) = width_unit(&app.session.doc);
        let mut width = in_unit(self.diameter.unwrap_or(self.initial_width), scale, self.typed);
        let range = width_range(app);
        let range = range.start().min(*self.width_range.start()) / scale..=range.end().max(*self.width_range.end()) / scale;
        let mut width_changed = false;
        host.show([Field::control(
            "ink_width",
            Control::Slider { label: "ui.width", value: &mut width, range, logarithmic: true, format, changed: &mut width_changed },
        )]);
        if width_changed {
            self.diameter = Some(width * scale);
            self.typed = Some(width);
        }
        let color = ink_color(self.color.or(self.initial_color));
        let mut rgb = [color.r(), color.g(), color.b()];
        let before = rgb;
        let mut chosen = None;
        let mut dragged = None;
        let mut picking = self.picking_color;
        let mut custom_color = false;
        let items = INK_SWATCHES
            .iter()
            .map(|(key, [r, g, b])| Swatch {
                key: (*key).into(),
                rgba: [*r, *g, *b, 255],
                tip: solidcraft_ui_text::tr_by_id(key).into(),
                enabled: true,
                selected: !picking && [*r, *g, *b] == before,
                target: None,
            })
            .collect();
        host.show([
            Field::content("ink_colour", Content::Caption(solidcraft_ui_text::tr_by_id("Colour"))),
            Field::accessory("ink_swatches", Accessory::Swatches { items, chosen: &mut chosen, dragged: &mut dragged }),
            Field::toggle("ink_eyedropper", "sketch.brush_3d.eyedropper", &mut picking),
            Field::accessory(
                "ink_custom_colour",
                Accessory::ColorWheel { rgb: &mut rgb, label: "sketch.brush_3d.custom_color", activated: &mut custom_color },
            ),
        ]);
        if let Some((_, swatch)) = INK_SWATCHES.iter().find(|(key, _)| chosen.as_deref() == Some(*key)) {
            rgb = *swatch;
            self.color = Some(rgb);
            picking = false;
        } else if before != rgb {
            self.color = Some(rgb);
            picking = false;
        }
        self.picking_color = picking && !custom_color;
    }

    pub(crate) fn preview(&self, sketch: u64, wire: &Wire) -> Option<(f64, Option<[u8; 3]>)> {
        self.strokes.get(&sketch)?.contains(&wire.id).then_some(())?;
        Some((self.diameter.or(wire.ink_diameter)?, self.color.or(wire.ink_color)))
    }

    pub(crate) fn hash_preview(&self, key: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        self.strokes.hash(key);
        self.diameter.map(f64::to_bits).hash(key);
        self.color.hash(key);
    }

    pub(crate) fn params(&self) -> Option<Value> {
        if self.diameter.is_none() && self.color.is_none() {
            return None;
        }
        let strokes: Vec<_> = self.strokes.iter().flat_map(|(sketch, ids)| ids.iter().map(move |id| json!({"sketch": sketch, "wire": id}))).collect();
        Some(json!({"strokes": strokes, "diameter": self.diameter, "color": self.color}))
    }
}

fn selected_ink<'a>(world: &'a ModelState, sel: &Sel) -> Option<(u64, &'a Wire)> {
    let Sel::ExternalSketchCurve { sketch, id } = sel else { return None };
    Some((*sketch, ink_wire(world, *sketch, id)?))
}

pub(crate) fn ink_wire<'a>(world: &'a ModelState, sketch: u64, id: &str) -> Option<&'a Wire> {
    let sk = &world.sketch(sketch)?.sketch;
    sk.wires.get(sk.wire_index(id)?).filter(|wire| wire.ink_diameter.is_some())
}

pub(crate) struct Move {
    pub(crate) strokes: BTreeMap<u64, BTreeSet<String>>,
    pub(crate) transform: Mat,
    plane: Plane,
    turn: Option<ViewTurn>,
    revision: u64,
}

fn plan_move(app: &SolveApp, proj: &Proj, pos: Pos2, rotating: bool) -> Option<(Move, Option<(Sel, Hit)>)> {
    let (hit @ Hit::SketchCurve { point, ink_frame: Some(_), .. }, sel @ Sel::ExternalSketchCurve { .. }) =
        viewport::candidate(app, &viewport::pick(app, proj, pos))?
    else {
        return None;
    };
    let Sel::ExternalSketchCurve { sketch, id } = &sel else { return None };
    let replace = rotating && !app.session.selection.contains(&sel) && !selected_by_sketch(app, &sel);
    let selection = if replace { std::slice::from_ref(&sel) } else { app.session.selection.as_slice() };
    let world = crate::open_meshing::shown_world(app);
    let wires = || selection.iter().flat_map(|sel| selection_wires(&world, sel));
    let mut strokes = BTreeMap::<_, BTreeSet<_>>::new();
    for (sketch, wire) in wires() {
        strokes.entry(sketch).or_default().insert(wire.id.clone());
    }
    if !strokes.get(sketch).is_some_and(|ids| ids.contains(id)) {
        return None;
    }
    let turn = if rotating {
        let center = points::point_bounds_center(wires().flat_map(|(_, wire)| wire.pts.iter().copied().map(Into::into)))?;
        Some(ViewTurn::new(proj, center.into(), pos)?)
    } else {
        None
    };
    let (x, y, _) = proj.cam.basis();
    let mut plane = Plane { origin: point, x, y };
    let (origin, direction) = proj.ray(pos);
    plane.origin = points::line_plane_point(&plane, origin, direction)?;
    let drag = Move { strokes, plane, turn, revision: app.session.revision, transform: IDENTITY };
    Some((drag, replace.then_some((sel, hit))))
}

pub(crate) fn can_rotate_at(app: &SolveApp, proj: &Proj, pos: Pos2) -> bool {
    plan_move(app, proj, pos, true).is_some()
}

/// Preview the selected strokes together and commit one edit on release.
pub(crate) fn move_input(app: &mut SolveApp, ui: &Ui, proj: &Proj, response: &Response, rotating: bool, available: bool) -> bool {
    let (focused, primary, cancelled) = ui.input(|i| (i.focused, i.pointer.primary_down(), i.key_pressed(egui::Key::Escape)));
    if !available || !focused || cancelled {
        return app.viewport.ink_move.take().is_some();
    }
    if response.drag_started_by(PointerButton::Primary)
        && (rotating || app.session.selection.iter().any(|s| matches!(s, Sel::ExternalSketchCurve { .. } | Sel::Feature { .. })))
        && let Some(pos) = ui.input(|i| i.pointer.press_origin()).filter(|p| proj.rect.contains(*p) && !crate::shell::covered(app, *p))
        && let Some((mut drag, selection)) = plan_move(app, proj, pos, rotating)
    {
        if let Some((sel, hit)) = selection {
            viewport::select(app, Some(sel.clone()), false, false);
            if !app.session.selection.contains(&sel) {
                return false;
            }
            remember_pick(app, &hit);
            drag.revision = app.session.revision;
        }
        app.viewport.ink_move = Some(drag);
    }
    let Some(drag) = &mut app.viewport.ink_move else { return false };
    if drag.revision != app.session.revision {
        app.viewport.ink_move = None;
        return true;
    }
    if let Some(p) = ui.input(|i| i.pointer.interact_pos()).filter(|p| proj.rect.contains(*p)) {
        if let Some(turn) = drag.turn {
            if let Some(matrix) = turn.rotation_at(p).and_then(|angle| turn.matrix(angle)) {
                drag.transform = matrix;
            }
        } else {
            let (o, d) = proj.ray(p);
            if let Some(point) = points::line_plane_point(&drag.plane, o, d)
                && let Ok(matrix) = affine::translation_between(drag.plane.origin.into(), point.into())
            {
                drag.transform = matrix;
            }
        }
    }
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    let released = response.drag_stopped_by(PointerButton::Primary);
    if (released || !primary)
        && let Some(drag) = app.viewport.ink_move.take()
        && released
        && drag.transform != IDENTITY
    {
        let strokes: Vec<_> =
            drag.strokes.into_iter().flat_map(|(sketch, ids)| ids.into_iter().map(move |wire| json!({"sketch": sketch, "wire": wire}))).collect();
        let params = json!({"strokes": strokes, "matrix": crate::dialogs_move::matrix_rows(&drag.transform)});
        if let Err(error) = app.run("sketch.move_ink", params) {
            app.set_status(error, true);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;
    use cad_geom::det::DetMath;

    fn projection(h: &mut Harness, target: [f64; 3]) -> Proj {
        h.step(&json!({"call":"ui.view","params":{"view":"top"}})).unwrap();
        h.step(&json!({"call":"ui.camera","params":{"target":target,"distance":120}})).unwrap();
        viewport::projection(&h.app, h.app.viewport.rect.unwrap())
    }

    fn ink(h: &mut Harness) -> (u64, String) {
        let id = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let stroke = h.app.run(COMMAND, json!({"points":[[0,0,0],[10,0,0]],"diameter":1,"color":[12,34,56]})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();
        (id, stroke)
    }

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
    }

    fn brush_frame(h: &mut Harness, proj: &Proj, events: Vec<Event>) {
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput { screen_rect: Some(proj.rect), events, ..Default::default() }, |ui| {
            input(&mut h.app, ui, proj, true, false);
        })
        .drop_without_applying_deltas();
    }

    /// A 20 x 20 x 10 box seen from the iso view, its top face at z = 10 tilted to the screen,
    /// with Draw on faces turned on.
    fn box_view(h: &mut Harness) -> Proj {
        h.app.preferences.brush_draw_on_faces = true;
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10})).unwrap();
        h.step(&json!({"call":"ui.view","params":{"view":"iso"}})).unwrap();
        h.step(&json!({"call":"ui.camera","params":{"target":[10, 10, 10],"distance":120}})).unwrap();
        viewport::projection(&h.app, h.app.viewport.rect.unwrap())
    }

    /// Drags the brush across the box's top face, from x = `from` to x = `to` along y = 10.
    fn stroke_across_top(h: &mut Harness, proj: &Proj, from: f64, to: f64) -> Vec<Vec3> {
        let screen = |x: f64, y: f64| proj.to_screen(Vec3::new(x, y, 10.0)).unwrap();
        let (start, end) = (screen(from, 10.0), screen(to, 10.0));
        let events = vec![button(start, true), Event::PointerMoved(screen((from + to) / 2.0, 6.0)), Event::PointerMoved(end), button(end, false)];
        brush_frame(h, proj, events);
        let sketch = h.app.session.active_sketch.unwrap();
        let wires = &h.app.session.doc.sketch(sketch).unwrap().wires;
        assert_eq!(wires.len(), 1);
        wires[0].fit.clone()
    }

    #[test]
    fn a_stroke_started_on_a_tilted_face_lies_just_above_it() {
        let mut h = Harness::new();
        let proj = box_view(&mut h);
        h.app.start(COMMAND);
        let start = proj.to_screen(Vec3::new(4.0, 10.0, 10.0)).unwrap();
        assert!(matches!(depth_hover(&mut h.app, &proj, Some(start), &h.ctx), Some(Hit::Face { .. })));
        let fit = stroke_across_top(&mut h, &proj, 4.0, 16.0);
        // Half the 1 mm brush above the face, so the face does not hide the stroke.
        assert!(fit.iter().all(|p| (p.z - 10.5).abs() < 1e-6), "{fit:?}");
        let end = fit[fit.len() - 1];
        assert!((end.x - 16.0).abs() < 1e-4 && (end.y - 10.0).abs() < 1e-4, "{end:?}");
    }

    #[test]
    fn draw_on_faces_off_keeps_strokes_on_the_sheet_facing_the_view() {
        let mut h = Harness::new();
        let proj = box_view(&mut h);
        h.app.preferences.brush_draw_on_faces = false;
        h.app.start(COMMAND);
        let start = proj.to_screen(Vec3::new(4.0, 10.0, 10.0)).unwrap();
        assert!(matches!(depth_hover(&mut h.app, &proj, Some(start), &h.ctx), Some(Hit::Face { .. })));
        let fit = stroke_across_top(&mut h, &proj, 4.0, 16.0);
        assert!((fit[0].z - 10.0).abs() < 1e-4, "{fit:?}");
        assert!((fit[fit.len() - 1].z - 10.0).abs() > 0.1, "the sheet faces the view, not the face: {fit:?}");
    }

    /// Draw on faces and Follow curvature are modes of the brush kept for the next time, across
    /// restarts too, as saved preferences that no Preferences page shows.
    #[test]
    fn draw_on_faces_and_follow_curvature_are_kept_for_the_next_time() {
        let defaults = crate::prefs::Prefs::default();
        assert!(!defaults.brush_draw_on_faces, "strokes lie on the sheet facing the view by default, as before faces");
        assert!(!defaults.brush_follow_curvature, "Follow curvature is off by default");
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10})).unwrap();
        h.app.start(COMMAND);
        h.settle();
        let at = crate::scenario::handle_at("brush_3d:on_faces").expect("the panel shows Draw on faces");
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        assert!(h.app.preferences.brush_draw_on_faces, "the panel's checkbox sets the kept value");
        h.settle();
        let at = crate::scenario::handle_at("brush_3d:follow_curvature").expect("the panel shows Follow curvature");
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        assert!(h.app.preferences.brush_follow_curvature, "the panel's checkbox sets the kept value");
        h.call("ui.prefs", json!({"brush_draw_on_faces": false, "brush_follow_curvature": false}));
        assert!(!h.app.preferences.brush_draw_on_faces && !h.app.preferences.brush_follow_curvature, "set through the control channel");
    }

    #[test]
    fn a_face_picked_before_the_brush_is_kept_by_the_brush_and_takes_every_stroke() {
        let mut h = Harness::new();
        let proj = box_view(&mut h);
        let face = top_face(&h, &proj);
        h.app.session.selection = vec![face.clone()];
        h.app.start(COMMAND);
        // The brush keeps the face for itself and highlights it: the model selection is clear,
        // so Delete or another command does not act on the face.
        assert!(h.app.session.selection.is_empty());
        assert!(h.app.tool.as_ref().is_some_and(|tool| tool.brush.kept_face()));
        assert_eq!(kept_face_highlight(&h.app), Some(face.clone()));
        assert!(h.app.highlighted().contains(&face));
        let hint = h.app.status.as_ref().map(|(text, ..)| text.clone());
        assert_eq!(hint.as_deref(), Some(tr!("sketch.hint.brush_3d_face")));
        // Started past the face's edge, with no depth hovered: the stroke still lies on the face's plane.
        let fit = stroke_across_top(&mut h, &proj, 30.0, 12.0);
        assert!(fit.iter().all(|p| (p.z - 10.5).abs() < 1e-6), "{fit:?}");
    }

    /// The box's top face under the middle of its top, as a selection.
    fn top_face(h: &Harness, proj: &Proj) -> Sel {
        let start = proj.to_screen(Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let Some(Hit::Face { body, index, point }) = depth_at(&h.app, proj, start, &h.ctx, None) else { panic!("the top face is under the pointer") };
        Sel::Face { body, index, point }
    }

    #[test]
    fn with_draw_on_faces_off_a_kept_face_waits_and_strokes_face_the_view() {
        let mut h = Harness::new();
        let proj = box_view(&mut h);
        h.app.session.selection = vec![top_face(&h, &proj)];
        h.app.preferences.brush_draw_on_faces = false;
        h.app.start(COMMAND);
        assert!(h.app.session.selection.is_empty(), "the face leaves the model selection, as before faces");
        assert_eq!(kept_face_highlight(&h.app), None, "no face highlight while Draw on faces is off");
        let hint = h.app.status.as_ref().map(|(text, ..)| text.clone());
        assert_eq!(hint, Some(crate::tools::hint(COMMAND)));
        let fit = stroke_across_top(&mut h, &proj, 30.0, 12.0);
        assert!(fit.iter().any(|p| (p.z - 10.5).abs() > 0.1), "on the sheet facing the view: {fit:?}");
        // Turned back on, the kept face takes the next stroke.
        h.app.preferences.brush_draw_on_faces = true;
        assert!(kept_face_highlight(&h.app).is_some());
        let screen = |x: f64| proj.to_screen(Vec3::new(x, 4.0, 10.0)).unwrap();
        brush_frame(
            &mut h,
            &proj,
            vec![button(screen(30.0), true), Event::PointerMoved(screen(20.0)), Event::PointerMoved(screen(12.0)), button(screen(12.0), false)],
        );
        let sketch = h.app.session.active_sketch.unwrap();
        let wires = &h.app.session.doc.sketch(sketch).unwrap().wires;
        assert_eq!(wires.len(), 2);
        assert!(wires[1].fit.iter().all(|p| (p.z - 10.5).abs() < 1e-6), "{:?}", wires[1].fit);
    }

    #[test]
    fn a_stroke_that_misses_a_kept_curved_face_says_so_and_keeps_the_depth() {
        let mut h = Harness::new();
        let (proj, facing) = cylinder_view(&mut h);
        let side = Vec3::new(10.0 * facing.det_cos(), 10.0 * facing.det_sin(), 10.0);
        let Some(Hit::Face { body, index, point }) = depth_at(&h.app, &proj, proj.to_screen(side).unwrap(), &h.ctx, None) else {
            panic!("the side that faces the view is under the pointer")
        };
        h.app.session.selection = vec![Sel::Face { body, index, point }];
        h.app.start(COMMAND);
        let kept = Vec3::new(1.0, 2.0, 3.0);
        h.app.tool.as_mut().unwrap().brush.depth = Some(Depth::Point(kept));
        // A drag well clear of the cylinder: the face is still there, the stroke misses it.
        let (a, b) =
            (proj.rect.center() + egui::vec2(-proj.rect.width() * 0.4, 0.0), proj.rect.center() + egui::vec2(-proj.rect.width() * 0.3, 20.0));
        brush_frame(&mut h, &proj, vec![button(a, true), Event::PointerMoved(b), button(b, false)]);
        let sketch = h.app.session.active_sketch.unwrap();
        assert!(h.app.session.doc.sketch(sketch).unwrap().wires.is_empty());
        let status = h.app.status.as_ref().map(|(text, ..)| text.clone());
        assert_eq!(status.as_deref(), Some(tr!("sketch.brush_3d.face_missed")), "not the deleted-face message");
        let depth = h.app.tool.as_ref().and_then(|tool| tool.brush.depth.clone());
        assert!(matches!(depth, Some(Depth::Point(point)) if point == kept), "{depth:?}");
    }

    #[test]
    fn a_stroke_across_a_gap_between_two_bodies_is_two_strokes() {
        let mut h = Harness::new();
        let proj = box_view(&mut h);
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [30, 0, 0]})).unwrap();
        h.app.preferences.brush_follow_curvature = true;
        h.app.start(COMMAND);
        let path: Vec<_> = (0..=20).map(|i| proj.to_screen(Vec3::new(5.0 + 2.0 * f64::from(i), 10.0, 10.0)).unwrap()).collect();
        let mut events = vec![button(path[0], true)];
        events.extend(path.iter().skip(1).map(|&pos| Event::PointerMoved(pos)));
        events.push(button(path[path.len() - 1], false));
        brush_frame(&mut h, &proj, events);
        let sketch = h.app.session.active_sketch.unwrap();
        let wires = &h.app.session.doc.sketch(sketch).unwrap().wires;
        assert_eq!(wires.len(), 2, "one stroke on each box, none across the gap: {:?}", wires.iter().map(|w| &w.fit).collect::<Vec<_>>());
        // The first box's points, its side wall's half a brush out from it at x = 20.5; the second
        // box's points on its top. Nothing between.
        assert!(wires[0].fit.iter().all(|p| p.x <= 20.5 + 1e-6), "{:?}", wires[0].fit);
        assert!(wires[1].fit.iter().all(|p| p.x >= 30.0 - 1e-6 && (p.z - 10.5).abs() < 1e-6), "{:?}", wires[1].fit);
    }

    /// A cylinder of radius 10 and height 20 on the XY plane, seen from the iso view, and the
    /// angle round its axis of the side that faces the view.
    fn cylinder_view(h: &mut Harness) -> (Proj, f64) {
        h.app.preferences.brush_draw_on_faces = true;
        h.app.run("solid.cylinder", json!({"radius": 10, "height": 20})).unwrap();
        h.step(&json!({"call":"ui.view","params":{"view":"iso"}})).unwrap();
        h.step(&json!({"call":"ui.camera","params":{"target":[0, 0, 10],"distance":120}})).unwrap();
        let proj = viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let (_, toward_scene) = proj.ray(proj.rect.center());
        (proj, (-toward_scene.y).det_atan2(-toward_scene.x))
    }

    /// Drags the brush through `path` (world points) and returns the one stroke's fit points.
    fn stroke_through(h: &mut Harness, proj: &Proj, path: &[Vec3]) -> Vec<Vec3> {
        let screen: Vec<_> = path.iter().map(|&p| proj.to_screen(p).unwrap()).collect();
        let (first, last) = (screen[0], screen[screen.len() - 1]);
        let mut events = vec![button(first, true)];
        events.extend(screen.iter().skip(1).map(|&pos| Event::PointerMoved(pos)));
        events.push(button(last, false));
        brush_frame(h, proj, events);
        let sketch = h.app.session.active_sketch.unwrap();
        let wires = &h.app.session.doc.sketch(sketch).unwrap().wires;
        assert_eq!(wires.len(), 1);
        wires[0].fit.clone()
    }

    #[test]
    fn a_stroke_on_a_curved_face_follows_the_curve() {
        let mut h = Harness::new();
        let (proj, facing) = cylinder_view(&mut h);
        h.app.preferences.brush_follow_curvature = true;
        h.app.start(COMMAND);
        let side = |angle: f64, z: f64| Vec3::new(10.0 * angle.det_cos(), 10.0 * angle.det_sin(), z);
        let path: Vec<_> = (0..=12).map(|i| side(facing - 0.6 + 0.1 * f64::from(i), 10.0 + 4.0 * (f64::from(i) * 0.5).det_sin())).collect();
        assert!(matches!(depth_hover(&mut h.app, &proj, proj.to_screen(path[0]), &h.ctx), Some(Hit::Face { .. })));
        let fit = stroke_through(&mut h, &proj, &path);
        // Every point half the 1 mm brush off the curved face, out along its radius.
        let radius = |p: &Vec3| p.x.det_hypot(p.y);
        assert!(fit.len() > 2 && fit.iter().all(|p| (radius(p) - 10.5).abs() < 1e-6), "{fit:?}");
    }

    /// A stroke from the middle of the cylinder's top, out over the rim and down the side that
    /// faces the view, drawn with Follow curvature set to `follow`: its fit points.
    fn stroke_over_the_rim(follow: bool) -> Vec<Vec3> {
        let mut h = Harness::new();
        let (proj, facing) = cylinder_view(&mut h);
        h.app.preferences.brush_follow_curvature = follow;
        h.app.start(COMMAND);
        let (c, s) = (facing.det_cos(), facing.det_sin());
        let mut path: Vec<_> = (0..=8).map(|i| Vec3::new(c * f64::from(i), s * f64::from(i), 20.0)).collect();
        path.extend((1..=8).map(|i| Vec3::new(10.0 * c, 10.0 * s, 20.0 - 1.5 * f64::from(i))));
        assert!(matches!(depth_hover(&mut h.app, &proj, proj.to_screen(path[0]), &h.ctx), Some(Hit::Face { .. })));
        stroke_through(&mut h, &proj, &path)
    }

    #[test]
    fn follow_curvature_runs_a_stroke_on_from_a_flat_face_onto_a_curved_one() {
        let fit = stroke_over_the_rim(true);
        let (first, last) = (fit[0], fit[fit.len() - 1]);
        assert!((first.z - 20.5).abs() < 1e-6, "the stroke starts half the brush above the top: {fit:?}");
        assert!((last.x.det_hypot(last.y) - 10.5).abs() < 1e-6, "and ends half the brush off the side: {fit:?}");
        assert!(fit.iter().all(|p| p.z <= 20.5 + 1e-6 && p.x.det_hypot(p.y) <= 10.5 + 1e-6), "no point leaves the cylinder: {fit:?}");
    }

    #[test]
    fn without_follow_curvature_a_stroke_keeps_to_the_face_it_starts_on() {
        let fit = stroke_over_the_rim(false);
        // The flat top's plane, half the brush above it, past the rim too.
        assert!(fit.iter().all(|p| (p.z - 20.5).abs() < 1e-6), "{fit:?}");
        let last = fit[fit.len() - 1];
        assert!(last.x.det_hypot(last.y) > 10.5, "the stroke runs on past the rim on the top's plane: {fit:?}");
    }

    /// Drags the brush from `from` to `to` (world points), Shift held when `shift`, and returns
    /// the fit points of every stroke in the brush's sketch.
    fn shape_drag(h: &mut Harness, proj: &Proj, from: Vec3, to: Vec3, shift: bool) -> Vec<Vec<Vec3>> {
        let (start, end) = (proj.to_screen(from).unwrap(), proj.to_screen(to).unwrap());
        let modifiers = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
        let events = vec![
            Event::ModifiersChanged(modifiers),
            press(start, true),
            Event::PointerMoved(start + (end - start) * 0.5),
            Event::PointerMoved(end),
            press(end, false),
            // Shift let go in the same frame, after the release: the shape keeps it.
            Event::ModifiersChanged(egui::Modifiers::NONE),
        ];
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput { screen_rect: Some(proj.rect), events, ..Default::default() }, |ui| {
            input(&mut h.app, ui, proj, true, false);
        })
        .drop_without_applying_deltas();
        let sketch = h.app.session.active_sketch.unwrap();
        h.app.session.doc.sketch(sketch).unwrap().wires.iter().map(|wire| wire.fit.clone()).collect()
    }

    #[test]
    fn a_rectangle_dragged_on_a_flat_face_lies_just_above_it() {
        let mut h = Harness::new();
        let proj = box_view(&mut h);
        h.app.ink_shape = Some(BrushShape::Rectangle);
        h.app.start(COMMAND);
        let undo = h.app.session.undo.len();
        let strokes = shape_drag(&mut h, &proj, Vec3::new(4.0, 4.0, 10.0), Vec3::new(16.0, 14.0, 10.0), false);
        assert_eq!(strokes.len(), 4, "four straight strokes: {strokes:?}");
        // Half the 1 mm brush above the top face, the corners where the drag started and ended.
        assert!(strokes.iter().flatten().all(|p| (p.z - 10.5).abs() < 1e-6), "{strokes:?}");
        for corner in [[4.0, 4.0], [16.0, 4.0], [16.0, 14.0], [4.0, 14.0]] {
            assert!(strokes.iter().any(|s| (s[0].x - corner[0]).abs() < 1e-3 && (s[0].y - corner[1]).abs() < 1e-3), "{corner:?} in {strokes:?}");
        }
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the whole shape");
    }

    #[test]
    fn with_draw_on_faces_off_a_shape_ignores_a_kept_face() {
        let mut h = Harness::new();
        let proj = box_view(&mut h);
        h.app.session.selection = vec![top_face(&h, &proj)];
        h.app.preferences.brush_draw_on_faces = false;
        h.app.ink_shape = Some(BrushShape::Rectangle);
        h.app.start(COMMAND);
        let strokes = shape_drag(&mut h, &proj, Vec3::new(4.0, 4.0, 10.0), Vec3::new(16.0, 14.0, 10.0), false);
        assert_eq!(strokes.len(), 4);
        // On the sheet facing the view through the brush's depth, not half a brush above the face.
        assert!(strokes.iter().flatten().any(|p| (p.z - 10.5).abs() > 0.1), "{strokes:?}");
    }

    #[test]
    fn shift_draws_a_circle_on_a_flat_face() {
        let mut h = Harness::new();
        let proj = box_view(&mut h);
        h.app.ink_shape = Some(BrushShape::Ellipse);
        h.app.start(COMMAND);
        // A 12 x 6 drag with Shift: a circle 12 mm across, its centre at (10, 10).
        let strokes = shape_drag(&mut h, &proj, Vec3::new(4.0, 4.0, 10.0), Vec3::new(16.0, 10.0, 10.0), true);
        let [points] = strokes.as_slice() else { panic!("one closed stroke: {strokes:?}") };
        assert!(points.iter().all(|p| (p.z - 10.5).abs() < 1e-6 && ((p.x - 10.0).det_hypot(p.y - 10.0) - 6.0).abs() < 1e-3), "{points:?}");
    }

    #[test]
    fn an_arrow_away_from_the_model_lies_on_the_sheet_facing_the_view() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let proj = projection(&mut h, [0.0, 0.0, 0.0]);
        h.app.ink_shape = Some(BrushShape::Arrow);
        h.app.start(COMMAND);
        let strokes = shape_drag(&mut h, &proj, Vec3::new(-10.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0), false);
        assert_eq!(strokes.len(), 3, "the shaft and two head strokes: {strokes:?}");
        let tip = strokes[0][1];
        assert!((tip.x - 10.0).abs() < 1e-3 && tip.y.abs() < 1e-3 && tip.z.abs() < 1e-6, "{tip:?}");
        assert!(
            strokes[1..].iter().all(|wing| {
                let at_tip = [wing[1].x - tip.x, wing[1].y - tip.y, wing[1].z - tip.z].iter().all(|d| d.abs() < 1e-9);
                at_tip && wing[0].x < tip.x
            }),
            "the head points along the drag: {strokes:?}"
        );
    }

    #[test]
    fn a_shape_on_a_curved_face_picked_before_the_brush_starts_at_the_press() {
        let mut h = Harness::new();
        let (proj, facing) = cylinder_view(&mut h);
        let press = Vec3::new(10.0 * facing.det_cos(), 10.0 * facing.det_sin(), 10.0);
        let at = proj.to_screen(press).unwrap();
        let Some(Hit::Face { body, index, point }) = depth_at(&h.app, &proj, at, &h.ctx, None) else {
            panic!("the side that faces the view is under the pointer")
        };
        h.app.session.selection = vec![Sel::Face { body, index, point }];
        h.app.ink_shape = Some(BrushShape::Line);
        h.app.start(COMMAND);
        assert!(h.app.tool.as_ref().is_some_and(|tool| tool.brush.kept_face()));
        let hint = h.app.status.as_ref().map(|(text, ..)| text.clone());
        assert_eq!(hint.as_deref(), Some(tr!("sketch.hint.brush_3d_shape")), "the shape's hint, which names Shift");
        let strokes = shape_drag(&mut h, &proj, press, Vec3::new(press.x, press.y, 16.0), false);
        // The line starts on the side at the press, lifted half the 1 mm brush toward the viewer,
        // not on the sheet through the brush's depth.
        let (_, toward_scene) = proj.ray(at);
        let length = (toward_scene.x.det_powi(2) + toward_scene.y.det_powi(2) + toward_scene.z.det_powi(2)).sqrt();
        let want = press - toward_scene * (0.5 / length);
        let start = strokes[0][0];
        assert!([start.x - want.x, start.y - want.y, start.z - want.z].iter().all(|d| d.abs() < 1e-3), "{start:?} != {want:?}");
    }

    #[test]
    fn a_refused_shape_leaves_the_brush_depth_as_it_was() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let proj = projection(&mut h, [0.0, 0.0, 0.0]);
        h.app.ink_shape = Some(BrushShape::Rectangle);
        h.app.start(COMMAND);
        let kept = Vec3::new(1.0, 2.0, 3.0);
        h.app.tool.as_mut().unwrap().brush.depth = Some(Depth::Point(kept));
        // A brush with no width: the preview draws the rectangle, the command refuses it.
        h.app.ink_diameter = 0.0;
        let strokes = shape_drag(&mut h, &proj, Vec3::new(-10.0, -5.0, 3.0), Vec3::new(10.0, 5.0, 3.0), false);
        assert!(strokes.is_empty(), "{strokes:?}");
        let depth = h.app.tool.as_ref().and_then(|tool| tool.brush.depth.clone());
        assert!(matches!(depth, Some(Depth::Point(point)) if point == kept), "{depth:?}");
    }

    #[test]
    fn a_click_with_no_drag_draws_no_shape() {
        let mut h = Harness::new();
        let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let proj = projection(&mut h, [0.0, 0.0, 0.0]);
        h.app.ink_shape = Some(BrushShape::Rectangle);
        h.app.start(COMMAND);
        let at = proj.to_screen(Vec3::new(2.0, 2.0, 0.0)).unwrap();
        brush_frame(&mut h, &proj, vec![button(at, true), Event::PointerMoved(at + egui::vec2(1.0, 1.0)), button(at + egui::vec2(1.0, 1.0), false)]);
        assert!(h.app.session.doc.sketch(sketch).unwrap().wires.is_empty());
        assert!(h.app.tool.as_ref().is_some_and(|tool| tool.brush.shape.is_none()));
    }

    #[test]
    fn the_panel_picks_a_shape_and_keeps_it_for_the_next_brush() {
        let mut h = Harness::new();
        box_view(&mut h);
        h.app.start(COMMAND);
        h.settle();
        let at = crate::scenario::handle_at("brush_3d:shape:rectangle").expect("the panel shows the shapes");
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        assert_eq!(h.app.ink_shape, Some(BrushShape::Rectangle));
        done(&mut h.app);
        h.app.start(COMMAND);
        assert_eq!(h.app.ink_shape, Some(BrushShape::Rectangle), "kept while the app runs");
        h.settle();
        let at = crate::scenario::handle_at("brush_3d:shape:freehand").expect("the panel shows Freehand");
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        assert_eq!(h.app.ink_shape, None);
    }

    #[test]
    fn done_keeps_the_strokes_and_closes_the_brush_sketch() {
        let mut h = Harness::new();
        let proj = box_view(&mut h);
        h.app.start(COMMAND);
        let sketch = h.app.session.active_sketch.expect("the brush opens a sketch for its strokes");
        let start = proj.to_screen(Vec3::new(4.0, 10.0, 10.0)).unwrap();
        assert!(matches!(depth_hover(&mut h.app, &proj, Some(start), &h.ctx), Some(Hit::Face { .. })));
        stroke_across_top(&mut h, &proj, 4.0, 16.0);
        done(&mut h.app);
        assert!(h.app.tool.is_none());
        assert!(h.app.session.active_sketch.is_none(), "Done finishes the brush's sketch, so the sketch panel does not open");
        assert_eq!(h.app.session.doc.sketch(sketch).unwrap().wires.len(), 1, "the stroke is kept");
    }

    #[test]
    fn done_leaves_a_sketch_the_brush_was_started_in_open() {
        let mut h = Harness::new();
        let proj = box_view(&mut h);
        let sketch = h.app.run("sketch.create3d", json!({"name": "Mine"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.start(COMMAND);
        assert_eq!(h.app.session.active_sketch, Some(sketch), "the brush draws in the open sketch");
        stroke_across_top(&mut h, &proj, 4.0, 16.0);
        done(&mut h.app);
        assert!(h.app.tool.is_none());
        assert_eq!(h.app.session.active_sketch, Some(sketch), "the sketch the brush was started in stays open");
        // Started again in a sketch it created, Done finishes that one, also after a restart.
        h.app.finish_sketch();
        h.app.start(COMMAND);
        let own = h.app.session.active_sketch.unwrap();
        crate::tools::finish(&mut h.app);
        h.app.start(COMMAND);
        assert_eq!(h.app.session.active_sketch, Some(own));
        done(&mut h.app);
        assert!(h.app.session.active_sketch.is_none());
    }

    #[test]
    fn paste_in_place_uses_the_copied_occurrence_after_the_pointer_leaves() {
        let mut h = Harness::new();
        let occurrence = h.app.run("component.create", json!({"name":"Ink Part"})).unwrap()["occurrence"].as_u64().unwrap();
        let (sketch, id) = ink(&mut h);
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        h.app.run("occurrence.copy", json!({"occurrence":occurrence,"translate":[100,0,0]})).unwrap();
        let proj = projection(&mut h, [105.0, 0.0, 0.0]);
        let pos = proj.to_screen(Vec3::new(105.0, 0.0, 0.0)).unwrap();
        h.frame_with(vec![Event::PointerMoved(pos), button(pos, true)]);
        h.frame_with(vec![button(pos, false)]);
        let source = Sel::ExternalSketchCurve { sketch, id };
        assert_eq!(h.app.session.selection.as_slice(), std::slice::from_ref(&source));
        h.frame_with(vec![Event::PointerGone]);
        h.app.copied_ink = copy_strokes(&h.app).unwrap();
        h.app.run("select.clear", json!({})).unwrap();
        h.app.run("select.set", json!({"items":[source]})).unwrap();
        assert_eq!(copy_strokes(&h.app).unwrap()[0].points, [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]]);
        assert!(paste_strokes(&mut h.app, None, true));
        let [Sel::ExternalSketchCurve { sketch: pasted, id }] = h.app.session.selection.as_slice() else { panic!("pasted stroke must be selected") };
        let world = crate::open_meshing::shown_world(&h.app);
        let pasted = ink_wire(&world, *pasted, id).unwrap();
        assert_eq!(pasted.fit, [Vec3::new(100.0, 0.0, 0.0), Vec3::new(110.0, 0.0, 0.0)]);
        assert_eq!(pasted.ink_color, Some([12, 34, 56]));
    }

    #[test]
    fn eyedropper_hits_the_previewed_width_outside_the_saved_stroke() {
        let mut h = Harness::new();
        let (sketch, id) = ink(&mut h);
        h.app.run("sketch.finish", json!({})).unwrap();
        let proj = projection(&mut h, [5.0, 0.0, 0.0]);
        let pos = proj.to_screen(Vec3::new(5.0, 4.0, 0.0)).unwrap();
        assert!(depth_at(&h.app, &proj, pos, &h.ctx, None).is_none());
        h.app.session.selection = vec![Sel::ExternalSketchCurve { sketch, id: id.clone() }];
        h.app.start(EDIT);
        let Some(crate::dialogs::Kind::EditInk(edit)) = h.app.dialog.as_mut().map(|dialog| &mut dialog.kind) else {
            panic!("Edit Stroke should open");
        };
        edit.diameter = Some(20.0);
        edit.picking_color = true;
        assert!(matches!(depth_at(&h.app, &proj, pos, &h.ctx, None), Some(Hit::SketchCurve { id: hit, .. }) if hit == id));
    }

    #[test]
    fn the_width_shows_and_reads_in_the_designs_unit() {
        let mut h = Harness::new();
        h.app.run("document.units", json!({"units":"in"})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.ink_diameter = 2.54;
        h.app.start(COMMAND);
        h.frames(3);
        h.step(&json!({"widget":"0.1 in"})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"text":"0.05"})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(2);
        assert!((h.app.ink_diameter - 1.27).abs() < 1e-9, "{}", h.app.ink_diameter);
    }

    /// 0.12345 cm held in mm and divided back is not 0.12345, and the box must keep what is typed.
    #[test]
    fn typing_a_width_goes_on_where_the_unit_conversion_rounds() {
        let mut h = Harness::new();
        h.app.run("document.units", json!({"units":"cm"})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.ink_diameter = 2.0;
        h.app.start(COMMAND);
        h.frames(3);
        h.step(&json!({"widget":"0.2 cm"})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        for typed in ["0", ".", "1", "2", "3", "4", "5", "6"] {
            h.step(&json!({"text":typed})).unwrap();
            h.frames(2);
        }
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(2);
        assert!((h.app.ink_diameter - 1.23456).abs() < 1e-9, "{}", h.app.ink_diameter);
    }

    #[test]
    fn eraser_catches_a_thin_stroke_between_pointer_events() {
        let mut h = Harness::new();
        let (sketch, id) = ink(&mut h);
        let proj = projection(&mut h, [5.0, 0.0, 0.0]);
        h.app.start(COMMAND);
        h.app.start(ERASE);
        let from = proj.to_screen(Vec3::new(5.0, -12.0, 0.0)).unwrap();
        let to = proj.to_screen(Vec3::new(5.0, 12.0, 0.0)).unwrap();
        assert!(depth_at(&h.app, &proj, from, &h.ctx, Some(sketch)).is_none());
        assert!(depth_at(&h.app, &proj, to, &h.ctx, Some(sketch)).is_none());
        h.frame_with(vec![Event::PointerMoved(from), button(from, true)]);
        h.frame_with(vec![Event::PointerMoved(to)]);
        assert!(pending_erase(&h.app).is_some_and(|(_, ids)| ids.contains(&id)));
        assert!(h.app.session.doc.sketch(sketch).is_ok(), "the sweep is a preview until release");
        h.frame_with(vec![button(to, false)]);
        assert!(h.app.session.doc.sketch(sketch).is_err(), "the last stroke and empty sketch were removed");
    }

    #[test]
    fn covered_click_does_not_consume_a_later_brush_press_in_the_same_frame() {
        let mut h = Harness::new();
        let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let proj = projection(&mut h, [0.0, 0.0, 0.0]);
        h.app.start(COMMAND);
        let covered = proj.to_screen(Vec3::new(0.0, 20.0, 0.0)).unwrap();
        let from = proj.to_screen(Vec3::new(-10.0, 0.0, 0.0)).unwrap();
        let to = proj.to_screen(Vec3::new(10.0, 0.0, 0.0)).unwrap();
        h.app.shell.cards.push(egui::Rect::from_center_size(covered, egui::Vec2::splat(10.0)));
        let events = vec![button(covered, true), button(covered, false), button(from, true), Event::PointerMoved(to), button(to, false)];
        brush_frame(&mut h, &proj, events);
        let wires = &h.app.session.doc.sketch(sketch).unwrap().wires;
        assert_eq!(wires.len(), 1);
        let end = wires[0].fit[1];
        assert!((end.x - 10.0).abs() < 1e-4 && end.y.abs() < 1e-4, "{end:?}");
    }

    #[test]
    fn brush_saves_drags_after_an_uncovered_empty_click_in_the_same_frame() {
        let mut h = Harness::new();
        let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let proj = projection(&mut h, [0.0, 0.0, 0.0]);
        h.app.start(COMMAND);
        let screen = |x, y| proj.to_screen(Vec3::new(x, y, 0.0)).unwrap();
        let empty = screen(0.0, 10.0);
        let mut events = vec![button(empty, true), button(empty, false)];
        for y in [0.0, -10.0] {
            let from = screen(-10.0, y);
            let to = screen(10.0, y);
            events.extend([button(from, true), Event::PointerMoved(to), button(to, false)]);
        }
        brush_frame(&mut h, &proj, events);
        let wires = &h.app.session.doc.sketch(sketch).unwrap().wires;
        assert_eq!(wires.len(), 2);
        for (wire, y) in wires.iter().zip([0.0, -10.0]) {
            let end = wire.fit[1];
            assert!((end.x - 10.0).abs() < 1e-4 && (end.y - y).abs() < 1e-4, "{end:?}");
        }
    }
}

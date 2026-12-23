//! Polygon placement settings, viewport badges and the saved polygon editor.

use egui::{Pos2, Rect, Stroke, Vec2};
use serde_json::{Value, json};
use solidcraft_engine::{
    Sel,
    doc::{Document, expr::Kind as ValueKind},
    geom::PlaneGeom as _,
    sketch::{PolygonMode, Shape, SketchPolygon},
};
use solidcraft_theme::Tokens;

use crate::{
    SolveApp,
    browser::{Row, Spec, node_row},
    dialogs::{Dialog, Kind},
    ui_kit,
    viewport::Proj,
};

pub(crate) const EDIT: &str = "sketch.polygon.edit";
pub(crate) const LABEL: &str = "cmd.sketch.polygon.edit";
const SIDES: &str = "sketch.polygon.sides";
const ROTATION: &str = "sketch.polygon.rotation";

pub(crate) fn side_count(value: f64) -> Option<usize> {
    ((SketchPolygon::MIN_SIDES as f64..=SketchPolygon::MAX_SIDES as f64).contains(&value) && value.fract() == 0.0).then_some(value as usize)
}

pub(crate) fn is_placement(command: &str) -> bool {
    matches!(command, "sketch.polygon.inscribed" | "sketch.polygon.circumscribed" | "sketch.polygon.edge")
}

#[derive(Clone, Debug)]
pub struct Settings {
    sides: String,
    rotation: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self { sides: "6".into(), rotation: String::new() }
    }
}

impl Settings {
    /// Draws the rows. True when the Sides row was edited: its text changed, or Enter took it.
    pub(crate) fn rows(&mut self, ui: &mut egui::Ui, doc: &Document, placement: bool) -> bool {
        let before = self.sides.clone();
        let eval = |text: &str| doc.eval(text, ValueKind::Unitless).ok();
        let limits = ui_kit::Count { min: SketchPolygon::MIN_SIDES as i64, max: SketchPolygon::MAX_SIDES as i64, eval: &eval };
        let sides = ui_kit::count_row(ui, SIDES, &mut self.sides, &limits);
        if placement {
            ui_kit::hint_row(ui, ROTATION, &mut self.rotation, crate::tr!("sketch.polygon.rotation_from_pointer"));
        } else {
            ui_kit::expr_row(ui, ROTATION, &mut self.rotation);
        }
        sides || self.sides != before
    }

    pub(crate) fn sides(&self, doc: &Document) -> Result<usize, String> {
        doc.eval(&self.sides, ValueKind::Unitless).ok().and_then(side_count).ok_or_else(|| crate::tr!("sketch.polygon.invalid_sides").to_owned())
    }

    pub(crate) fn rotation(&self, doc: &Document) -> Result<Option<f64>, String> {
        if self.rotation.trim().is_empty() {
            return Ok(None);
        }
        crate::length_input::eval(doc, &self.rotation, ValueKind::Angle)
            .ok()
            .filter(|a| a.is_finite())
            .map(Some)
            .ok_or_else(|| crate::tr!("sketch.polygon.invalid_rotation").to_owned())
    }
}

#[derive(Clone, Debug)]
pub struct Editor {
    sketch: u64,
    id: String,
    mode: usize,
    settings: Settings,
    /// The turn the field opened with: it is sent only once the field says something else.
    rotation: f64,
}

const MODES: [(&str, &str); 3] =
    [("inscribed", "sketch.polygon.inscribed_mode"), ("circumscribed", "sketch.polygon.circumscribed_mode"), ("edge", "sketch.polygon.edge_mode")];

impl Editor {
    pub(crate) fn rows(&mut self, host: &mut impl crate::dialogs::tool_body::ToolBody, doc: &Document) -> bool {
        use crate::dialogs::tool_body::render;
        use crate::tool_form::{Control, Field};
        let eval = |text: &str| doc.eval(text.trim(), ValueKind::Unitless).ok();
        let modes = MODES.map(|(_, label)| label);
        let range = SketchPolygon::MIN_SIDES as i64..=SketchPolygon::MAX_SIDES as i64;
        render(
            host,
            [
                Field::choice("polygon_mode", "sketch.polygon.mode", &mut self.mode, &modes),
                Field::control("polygon_sides", Control::Count { label: SIDES, value: &mut self.settings.sides, range, evaluate: &eval }),
                Field::expr("polygon_rotation", ROTATION, &mut self.settings.rotation, ""),
                Field::hint("polygon_edit_warning", crate::tr!("sketch.polygon.edit_warning")),
            ],
        )
    }

    pub(crate) fn params(&self, app: &SolveApp) -> Result<Value, String> {
        if app.session.active_sketch != Some(self.sketch) {
            return Err(crate::tr!("sketch.polygon.open_sketch").to_owned());
        }
        let doc = &app.session.doc;
        let sides = self.settings.sides(doc)?;
        let (mode, _) = MODES.get(self.mode).ok_or_else(|| crate::tr!("sketch.polygon.invalid_mode").to_owned())?;
        let mut params = json!({"polygon": self.id, "sides": sides, "mode": mode});
        // An untouched field asks for no rotation: the command keeps the turn the corners have.
        if self.settings.rotation != rotation_text(self.rotation) {
            let rotation = self.settings.rotation(doc)?.ok_or_else(|| crate::tr!("sketch.polygon.invalid_rotation").to_owned())?;
            params["rotation"] = json!(rotation);
        }
        Ok(params)
    }
}

fn rotation_text(rotation: f64) -> String {
    let degrees = rotation.to_degrees();
    if degrees.is_finite() { format!("{degrees} deg") } else { format!("{rotation} rad") }
}

fn edit(app: &mut SolveApp, id: &str) {
    let Some(sketch) = app.session.active_sketch else { return };
    let Ok(sk) = app.session.doc.sketch(sketch) else { return };
    let Some(polygon) = sk.polygons.iter().find(|p| p.id == id) else { return };
    let mode = match polygon.mode {
        PolygonMode::Inscribed => 0,
        PolygonMode::Circumscribed => 1,
        PolygonMode::Edge => 2,
    };
    // The turn it is drawn at now, not the one saved before a drag turned it.
    let rotation = polygon.current_rotation(sk);
    let settings = Settings { sides: polygon.sides.to_string(), rotation: rotation_text(rotation) };
    let editor = Editor { sketch, id: id.to_owned(), mode, settings, rotation };
    app.tool = None;
    app.dialog = Some(Dialog::new(Kind::SketchPolygon(editor), Vec::new()));
}

pub(crate) fn edit_in(app: &mut SolveApp, sketch: u64, id: &str, placement: Option<(u64, &[u64])>) {
    app.edit_sketch_in(sketch, placement);
    if app.session.active_sketch == Some(sketch) {
        edit(app, id);
    }
}

pub(crate) fn has_polygons(app: &SolveApp, sketch: u64) -> bool {
    app.session.doc.sketch(sketch).is_ok_and(|sk| !sk.polygons.is_empty())
}

pub(crate) fn browser_rows(
    app: &mut SolveApp,
    rows: &mut ui_kit::browser::Rows<'_>,
    sketch: u64,
    depth: usize,
    placement: Option<(u64, &[u64])>,
    dim: bool,
) {
    let Ok(sk) = app.session.doc.sketch(sketch) else { return };
    let polygons = sk.polygons.clone();
    let active = app.session.active_sketch == Some(sketch);
    for polygon in polygons {
        let suffix = polygon.id.strip_prefix("polygon").unwrap_or(&polygon.id);
        let label = solidcraft_ui_text::format("sketch.polygon.browser_row", &[("number", suffix)]);
        let key = format!("browser:sketch-polygon:{sketch}:{}", polygon.id);
        let mut items = vec![Sel::Feature { id: sketch }];
        if active {
            items = polygon.curves.into_iter().map(|id| Sel::SketchCurve { id, sketch: None }).collect();
        }
        let selected = active && !items.is_empty() && items.iter().all(|item| app.session.selection.contains(item));
        let response = node_row(
            rows,
            Spec { key: &key, ..Default::default() },
            Row { depth, icon: "polygon", label: &label, name: true, selected, dim, ..Default::default() },
        );
        if let Some(rect) = response.rect {
            crate::scenario::publish_handle(&key, rect.center());
        }
        if response.double {
            edit_in(app, sketch, &polygon.id, placement);
        } else if response.clicked {
            let _ = app.run("select.set", json!({"items": items}));
        }
    }
}

fn badge_rects(app: &SolveApp, proj: &Proj) -> Vec<(String, Rect)> {
    let Some(sid) = crate::sketch_view::active_sketch(app) else { return Vec::new() };
    let state = crate::open_meshing::session_world(&app.session);
    let Some(ss) = state.sketch(sid) else { return Vec::new() };
    let size = Vec2::splat(crate::sketch_tools::glyph_px(app.preferences.constraint_glyph_scale));
    ss.sketch
        .polygons
        .iter()
        .filter_map(|p| {
            let Shape::Round { c: center, .. } = ss.sketch.shape(ss.sketch.curve_index(&p.support_circle)?)? else { return None };
            let at = proj.to_screen(ss.plane.to_world(center))?;
            let rect = Rect::from_center_size(at, size);
            proj.rect.contains_rect(rect).then(|| (p.id.clone(), rect))
        })
        .collect()
}

pub(crate) fn double_click(app: &mut SolveApp, proj: &Proj, at: Pos2) -> bool {
    let Some((id, _)) = badge_rects(app, proj).into_iter().rev().find(|(_, r)| r.contains(at)) else { return false };
    edit(app, &id);
    true
}

pub(crate) fn badges(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let t = Tokens::get();
    for (id, rect) in badge_rects(app, proj) {
        painter.rect_filled(rect, t.radius_sm, t.glyph_bg);
        painter.rect_stroke(rect, t.radius_sm, Stroke::new(1.0, t.glyph_edge), egui::StrokeKind::Inside);
        crate::icons::paint_icon(painter, rect.shrink(t.space_2), "polygon", 1.0);
        crate::scenario::publish_handle(&format!("sketch:polygon-badge:{id}"), rect.center());
    }
}

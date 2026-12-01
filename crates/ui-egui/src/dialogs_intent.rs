//! Manufacturing intent in the app (#21070, RFC 0023). The Manufacturing Intent tool is an
//! editor: the design's fabrication mode, the FDM settings (print direction, layer height), and
//! what a pick does to the item under it (the next of auto, off, on; or one of them), where the
//! first kind is the print bridge. The view draws every visible item that applies in the
//! design's mode as a host overlay (a translucent floor over a hole that would print
//! unsupported) whatever tool is open, with the View menu's Show manufacturing intent on, or
//! while this tool is open. Nothing is added to the model: an overlay is no geometry, so it is
//! never picked, snapped to, measured or sectioned, and an export adds the intent to its own
//! copy. Each change is a command (`intent.mode.set`, `intent.settings.set`, `intent.set`), so
//! it undoes.
use std::cell::RefCell;
use std::rc::Rc;

use egui::{Painter, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{FabricationMode, ManufacturingIntent};
use solidcraft_engine::intent::{Entry, OverlayShape, Overlays};
use solidcraft_kernel::api::Vec3;
use solidcraft_theme::Tokens;

use crate::{
    SolveApp,
    dialogs::{Kind, check},
    selection::{EDGES, FACES, SelInput},
    ui_kit::{choice_row, expr_row, row},
    viewport::Proj,
};

/// The id of the command the dialog is the form of.
const COMMAND: &str = "intent.set";

/// The directions the tool offers, as the layers' up: +Z first (the design default). A design
/// direction that is none of them is kept as it is (the last choice).
const AXES: [[f64; 3]; 6] = [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0]];
/// The index that keeps the design's own direction.
const AS_SET: usize = 6;
/// The modes the picker lists, in order.
const MODES: [FabricationMode; 3] = FabricationMode::ALL;

#[derive(Clone, Debug)]
pub struct Intent {
    /// An index into [`MODES`]: the design's fabrication mode when OK is pressed.
    pub mode: usize,
    /// The layer height, as typed ("0.2 mm").
    pub layer_height: String,
    /// An index into [`AXES`], or [`AS_SET`].
    pub direction: usize,
    /// What a pick does: 0 the next of off, on, auto; 1 auto; 2 on; 3 off.
    pub state: usize,
}

impl Intent {
    fn chosen(&self) -> FabricationMode {
        MODES.get(self.mode).copied().unwrap_or_default()
    }
}

pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    if id != COMMAND {
        return None;
    }
    let intent = &app.session.doc.manufacturing_intent;
    let direction = AXES.iter().position(|a| *a == intent.fdm.direction).unwrap_or(AS_SET);
    // The tool edits print bridges today: a design with no mode starts it in FDM, where they are.
    let mode = if intent.mode.is_none() { FabricationMode::Fdm } else { intent.mode };
    let mode = MODES.iter().position(|m| *m == mode).unwrap_or(1);
    let tool = Intent { mode, layer_height: format!("{} mm", intent.fdm.layer_height), direction, state: 0 };
    Some((Kind::Intent(tool), vec![SelInput::new("ui.intent.items", EDGES | FACES, true)]))
}

pub fn title() -> &'static str {
    "ui.intent_title"
}

pub fn rows(app: &SolveApp, ui: &mut egui::Ui, c: &mut Intent) -> bool {
    let mut enter = false;
    choice_row(
        ui,
        tr!(app, "ui.intent.mode"),
        "intent_mode",
        &mut c.mode,
        &[tr!(app, "ui.intent.mode_none"), tr!(app, "ui.intent.mode_fdm"), tr!(app, "ui.intent.mode_cnc")],
    );
    if c.chosen() == FabricationMode::Fdm {
        let labels = [
            tr!(app, "ui.intent.up_z"),
            tr!(app, "ui.intent.down_z"),
            tr!(app, "ui.intent.up_x"),
            tr!(app, "ui.intent.down_x"),
            tr!(app, "ui.intent.up_y"),
            tr!(app, "ui.intent.down_y"),
            tr!(app, "ui.intent.as_set"),
        ];
        let available = if c.direction == AS_SET { labels.len() } else { labels.len() - 1 };
        choice_row(ui, tr!(app, "ui.intent.direction"), "intent_direction", &mut c.direction, &labels[..available]);
        enter |= expr_row(ui, tr!(app, "ui.intent.layer_height"), &mut c.layer_height);
    }
    choice_row(
        ui,
        tr!(app, "ui.intent.pick_sets"),
        "intent_state",
        &mut c.state,
        &[tr!(app, "ui.intent.next"), tr!(app, "ui.intent.auto"), tr!(app, "ui.intent.on"), tr!(app, "ui.intent.off")],
    );
    let mut shown = app.intent_shown.get();
    row(ui, tr!(app, "ui.intent.show"), |ui| check(ui, &mut shown));
    app.intent_shown.set(shown);
    let shown_now = computed(app, c.chosen());
    let overlays = &shown_now.overlays;
    let message = if c.chosen().is_none() {
        tr!(app, "ui.intent.mode_is_none").to_string()
    } else if overlays.found == 0 {
        tr!(app, "ui.intent.none").to_string()
    } else {
        tr!(app, "ui.intent.found", found = &overlays.found.to_string(), active = &overlays.active.to_string())
    };
    crate::ui_kit::text(ui, &message, crate::ui_kit::Text::Hint("intent_found"));
    enter
}

/// The commands OK runs: the mode, its settings, then one `intent.set` for each pick.
pub fn commands(app: &SolveApp, c: &Intent, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let mode = c.chosen();
    let mut out = Vec::new();
    if mode != app.session.doc.fabrication_mode() {
        out.push(("intent.mode.set".to_string(), json!({"mode": mode.name()})));
    }
    if mode == FabricationMode::Fdm {
        let layer = c.layer_height.trim().trim_end_matches("mm").trim().parse::<f64>().map_err(|_| tr!(app, "error.intent_layer").to_string())?;
        let direction = AXES.get(c.direction).copied().unwrap_or(app.session.doc.manufacturing_intent.fdm.direction);
        out.push(("intent.settings.set".to_string(), json!({"mode": "fdm", "direction": direction, "layer_height": layer})));
    }
    let state = ["toggle", "auto", "on", "off"].get(c.state).copied().unwrap_or("toggle");
    for pick in crate::selection::items(inputs, 0) {
        let (Sel::Face { body, point, .. } | Sel::Edge { body, point, .. }) = pick else { continue };
        out.push((COMMAND.to_string(), json!({"body": body, "point": [point.x, point.y, point.z], "state": state, "mode": mode.name()})));
    }
    Ok(out)
}

/// What the view and the Browser show, worked out again only when the model, the intent or the
/// mode changes.
pub(crate) struct Computed {
    pub overlays: Overlays,
    pub entries: Vec<Entry>,
}

struct Cached {
    model: usize,
    intent: ManufacturingIntent,
    mode: FabricationMode,
    computed: Rc<Computed>,
}

thread_local! {
    static CACHE: RefCell<Option<Cached>> = const { RefCell::new(None) };
}

/// The intent of the design in `mode`: what the kinds find, and what is drawn.
pub(crate) fn computed(app: &SolveApp, mode: FabricationMode) -> Rc<Computed> {
    let empty = || Rc::new(Computed { overlays: Overlays::default(), entries: Vec::new() });
    let Ok(world) = app.session.world_state() else { return empty() };
    let model = std::sync::Arc::as_ptr(&world) as usize;
    let intent = &app.session.doc.manufacturing_intent;
    let hit = CACHE.with(|c| c.borrow().as_ref().filter(|c| c.model == model && c.mode == mode && c.intent == *intent).map(|c| c.computed.clone()));
    if let Some(hit) = hit {
        return hit;
    }
    let doc = &*app.session.doc;
    let entries = solidcraft_engine::intent::report(doc, &world, mode, None).unwrap_or_default();
    let overlays = solidcraft_engine::intent::overlays_of(doc, &world, mode, &entries);
    let made = Rc::new(Computed { overlays, entries });
    CACHE.with(|c| *c.borrow_mut() = Some(Cached { model, intent: intent.clone(), mode, computed: made.clone() }));
    made
}

/// How many things an export applies now: the design's mode's active items.
pub(crate) fn active(app: &SolveApp) -> usize {
    let mode = app.session.doc.fabrication_mode();
    if mode.is_none() { 0 } else { computed(app, mode).overlays.active }
}

/// The tool, when it is open.
fn tool(app: &SolveApp) -> Option<&Intent> {
    app.dialog.as_ref().and_then(|d| if let Kind::Intent(t) = &d.kind { Some(t) } else { None })
}

/// Whether the view shows the intent now: while the tool is open, or with Show manufacturing
/// intent on.
pub(crate) fn shown(app: &SolveApp) -> bool {
    app.intent_shown.get() || tool(app).is_some()
}

/// Draw the intent as a host overlay over the model: what an export applies in the preview
/// colour, what is switched off dim. Drawn by the painter only: it is not in the model, so no
/// pick, snap, measure or section ever meets it.
pub(crate) fn overlay(app: &SolveApp, painter: &Painter, proj: &Proj) {
    if !shown(app) {
        return;
    }
    let mode = tool(app).map_or_else(|| app.session.doc.fabrication_mode(), Intent::chosen);
    if mode.is_none() {
        return;
    }
    let t = Tokens::get();
    let at = |p: [f64; 3]| proj.to_screen(Vec3::new(p[0], p[1], p[2]));
    for item in &computed(app, mode).overlays.items {
        let fill = if item.active { t.preview_add.gamma_multiply(0.45) } else { t.warning.gamma_multiply(0.2) };
        let line = if item.active { t.preview_add } else { t.warning };
        for shape in &item.shapes {
            match shape {
                OverlayShape::Triangles(triangles) => {
                    for [a, b, c] in triangles {
                        let (Some(a), Some(b), Some(c)) = (at(*a), at(*b), at(*c)) else { continue };
                        painter.add(egui::Shape::convex_polygon(vec![a, b, c], fill, Stroke::NONE));
                    }
                }
                OverlayShape::Polyline { points, closed } => {
                    let screen: Vec<egui::Pos2> = points.iter().filter_map(|p| at(*p)).collect();
                    if screen.len() == points.len() && screen.len() >= 2 {
                        let stroke = Stroke::new(1.5, line);
                        painter.add(if *closed { egui::Shape::closed_line(screen, stroke) } else { egui::Shape::line(screen, stroke) });
                    }
                }
                OverlayShape::Label { at: p, text } => {
                    if let Some(pos) = at(*p) {
                        painter.text(pos, egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(12.0), line);
                    }
                }
            }
        }
    }
}

//! Print bridges in the app (#21070): the Print Bridges tool. Pick a hole's wall, the step it
//! opens onto, or the circle between them and say what its one-layer floor does (the next of
//! auto, off, on; or one of them); set the print direction and the layer height; and see the
//! floors as translucent discs in the view while the tool is open, or with Show print intent
//! on. Nothing is added to the model: the floors are print intent, kept apart from the
//! features, and an STL or 3MF export adds them to its own copy. Each change is a command
//! (`intent.print_settings.set`, `intent.print_bridges.set`), so it undoes.
use std::cell::RefCell;

use egui::{Painter, Stroke};
use serde_json::{Value, json};
use solidcore_record::Vec3;
use solidcraft_engine::Sel;
use solidcraft_theme::Tokens;

use crate::{
    SolveApp,
    dialogs::{Kind, check},
    selection::{EDGES, FACES, SelInput},
    ui_kit::{choice_row, expr_row, row},
    viewport::Proj,
};

/// The id of the command the dialog is the form of.
const COMMAND: &str = "intent.print_bridges.set";

/// The directions the tool offers, as the layers' up: +Z first (the design default). A design
/// direction that is none of them is kept as it is (the last choice).
const AXES: [[f64; 3]; 6] = [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0]];
/// The index that keeps the design's own direction.
const AS_SET: usize = 6;

#[derive(Clone, Debug)]
pub struct PrintBridges {
    /// The layer height, as typed ("0.2 mm").
    pub layer_height: String,
    /// An index into [`AXES`], or [`AS_SET`].
    pub direction: usize,
    /// What a pick does: 0 the next of off, on, auto; 1 auto; 2 on; 3 off.
    pub state: usize,
}

pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    if id != COMMAND {
        return None;
    }
    let intent = &app.session.doc.print_intent;
    let direction = AXES.iter().position(|a| *a == intent.direction).unwrap_or(AS_SET);
    let tool = PrintBridges { layer_height: format!("{} mm", intent.layer_height), direction, state: 0 };
    Some((Kind::PrintBridges(tool), vec![SelInput::new("ui.print_bridges.holes", EDGES | FACES, true)]))
}

pub fn title() -> &'static str {
    "ui.print_bridges_title"
}

pub fn rows(app: &SolveApp, ui: &mut egui::Ui, c: &mut PrintBridges) -> bool {
    let mut enter = false;
    let labels = [
        tr!(app, "ui.print_bridges.up_z"),
        tr!(app, "ui.print_bridges.down_z"),
        tr!(app, "ui.print_bridges.up_x"),
        tr!(app, "ui.print_bridges.down_x"),
        tr!(app, "ui.print_bridges.up_y"),
        tr!(app, "ui.print_bridges.down_y"),
        tr!(app, "ui.print_bridges.as_set"),
    ];
    let available = if c.direction == AS_SET { labels.len() } else { labels.len() - 1 };
    choice_row(ui, tr!(app, "ui.print_bridges.direction"), "print_bridges_direction", &mut c.direction, &labels[..available]);
    enter |= expr_row(ui, tr!(app, "ui.print_bridges.layer_height"), &mut c.layer_height);
    choice_row(
        ui,
        tr!(app, "ui.print_bridges.pick_sets"),
        "print_bridges_state",
        &mut c.state,
        &[tr!(app, "ui.print_bridges.next"), tr!(app, "ui.print_bridges.auto"), tr!(app, "ui.print_bridges.on"), tr!(app, "ui.print_bridges.off")],
    );
    let mut shown = app.print_intent_shown.get();
    row(ui, tr!(app, "ui.print_bridges.show"), |ui| check(ui, &mut shown));
    app.print_intent_shown.set(shown);
    let (found, active) = counts(app);
    let message = if found == 0 {
        tr!(app, "ui.print_bridges.none").to_string()
    } else {
        tr!(app, "ui.print_bridges.found", found = &found.to_string(), active = &active.to_string())
    };
    crate::ui_kit::text(ui, &message, crate::ui_kit::Text::Hint("print_bridges_found"));
    enter
}

/// The commands OK runs: the settings, then one `intent.print_bridges.set` for each pick.
pub fn commands(app: &SolveApp, c: &PrintBridges, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let layer = c
        .layer_height
        .trim()
        .trim_end_matches("mm")
        .trim()
        .parse::<f64>()
        .map_err(|_| tr!(app, "error.print_bridges_layer").to_string())?;
    let direction = AXES.get(c.direction).copied().unwrap_or(app.session.doc.print_intent.direction);
    let mut out = vec![("intent.print_settings.set".to_string(), json!({"direction": direction, "layer_height": layer}))];
    let state = ["toggle", "auto", "on", "off"].get(c.state).copied().unwrap_or("toggle");
    for pick in crate::selection::items(inputs, 0) {
        let (Sel::Face { body, point, .. } | Sel::Edge { body, point, .. }) = pick else { continue };
        out.push((COMMAND.to_string(), json!({"body": body, "point": [point.x, point.y, point.z], "state": state})));
    }
    Ok(out)
}

/// One floor to draw: its triangles in the design's coordinates, and whether an export adds it.
#[derive(Clone)]
struct Disc {
    triangles: Vec<[Vec3; 3]>,
    active: bool,
}

/// What the view shows, worked out again only when the model or the print intent changes.
struct Cached {
    model: usize,
    intent: solidcraft_engine::doc::PrintIntent,
    discs: Vec<Disc>,
    found: usize,
}

thread_local! {
    static CACHE: RefCell<Option<Cached>> = const { RefCell::new(None) };
}

/// The floors of the design now, and how many holes the search found.
fn floors(app: &SolveApp) -> (Vec<Disc>, usize) {
    let Ok(world) = app.session.world_state() else { return (Vec::new(), 0) };
    let model = std::sync::Arc::as_ptr(&world) as usize;
    let intent = &app.session.doc.print_intent;
    let hit = CACHE.with(|c| c.borrow().as_ref().filter(|c| c.model == model && c.intent == *intent).map(|c| (c.discs.clone(), c.found)));
    if let Some(hit) = hit {
        return hit;
    }
    let found = app.session.doc.print_bridge_report(&world).unwrap_or_default();
    let mut discs = Vec::new();
    for f in &found {
        let Some(shape) = &f.shape else { continue };
        if shape.room.is_some_and(|room| intent.layer_height >= room) {
            continue;
        }
        let Ok(bodies) = solidcraft_kernel::extrude(&shape.plane, std::slice::from_ref(&shape.profile), 0.0, intent.layer_height) else { continue };
        for body in bodies {
            let mesh = solidcraft_engine::doc::ModelBody::new("Print bridge".into(), body, 0).mesh();
            let triangles: Vec<[Vec3; 3]> = mesh.triangles.iter().filter_map(|t| mesh.tri(t)).collect();
            discs.push(Disc { triangles, active: f.active });
        }
    }
    let count = found.iter().filter(|f| f.detected).count();
    CACHE.with(|c| *c.borrow_mut() = Some(Cached { model, intent: intent.clone(), discs: discs.clone(), found: count }));
    (discs, count)
}

/// How many holes the search finds now, and how many of them get a floor.
fn counts(app: &SolveApp) -> (usize, usize) {
    let (discs, found) = floors(app);
    (found, discs.iter().filter(|d| d.active).count())
}

/// How many floors an export adds now: the design's active print bridges.
pub(crate) fn active(app: &SolveApp) -> usize {
    counts(app).1
}

/// Whether the view shows the floors now: while the tool is open, or with Show print intent on.
pub(crate) fn shown(app: &SolveApp) -> bool {
    app.print_intent_shown.get() || app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::PrintBridges(_)))
}

/// Draw the floors as translucent discs over the model: the ones an export adds in the preview
/// colour, the ones switched off dim. The model is not touched.
pub(crate) fn overlay(app: &SolveApp, painter: &Painter, proj: &Proj) {
    if !shown(app) {
        return;
    }
    let t = Tokens::get();
    let (discs, _) = floors(app);
    for disc in &discs {
        let fill = if disc.active { t.preview_add.gamma_multiply(0.45) } else { t.warning.gamma_multiply(0.2) };
        for [a, b, c] in &disc.triangles {
            let (Some(a), Some(b), Some(c)) = (proj.to_screen(*a), proj.to_screen(*b), proj.to_screen(*c)) else { continue };
            painter.add(egui::Shape::convex_polygon(vec![a, b, c], fill, Stroke::NONE));
        }
    }
}

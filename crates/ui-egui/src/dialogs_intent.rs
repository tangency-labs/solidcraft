//! Manufacturing intent in the app (#21070, RFC 0023). The Manufacturing Intent tool edits what a
//! pick does to the item under it (the next of auto, off, on; or one of them), where the first
//! kind is the print bridge. The design's setups (a process and a profile each) and the active
//! one are saved with the design and edited in Document Settings, Manufacturing
//! (`manufacturing_settings`); whether the view shows the active setup's intent is a view toggle
//! of the viewer toolbar (`intent_shown`, not saved).
//!
//! The view draws every visible item that applies in the active setup as a host overlay
//! whatever tool is open, with the toggle on, or while this tool is open: an active floor is a
//! translucent green solid built into the viewport's scene (`scene`: its faces and a darker line
//! along its edges, depth-tested against the model so the plate hides it where it is in front),
//! and an item set to Off is a dashed ring outline (`overlay`). Nothing is added to the model:
//! an overlay is no geometry, so it is never picked, snapped to, measured or sectioned, and an
//! an export adds the intent to its own copy (from a setup, or File > Export while the view shows it). Each change is a command (`intent.set`), so it
//! undoes.
use std::cell::RefCell;
use std::rc::Rc;

use egui::{Painter, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::ManufacturingIntent;
use solidcraft_engine::intent::{Entry, OverlayShape, Overlays};
use solidcraft_kernel::api::Vec3;
use solidcraft_theme::Tokens;

use crate::{
    SolveApp,
    dialogs::Kind,
    dialogs::tool_body::ToolBody,
    selection::{EDGES, FACES, SelInput},
    tool_form::Field,
    viewport::Proj,
};

/// The id of the command the dialog is the form of.
const COMMAND: &str = "intent.set";

#[derive(Clone, Debug)]
pub struct Intent {
    /// What a pick does: 0 the next of off, on, auto; 1 auto; 2 on; 3 off.
    pub state: usize,
    /// The style a pick gives a print bridge: 0 leaves it as it is, 1 criss-cross, 2 floor.
    pub style: usize,
}

pub fn start(_app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    if id != COMMAND {
        return None;
    }
    Some((Kind::Intent(Intent { state: 0, style: 0 }), vec![SelInput::new("ui.intent.items", EDGES | FACES, true)]))
}

pub fn title() -> &'static str {
    "ui.intent_title"
}

pub fn rows(app: &SolveApp, host: &mut impl ToolBody, c: &mut Intent) -> bool {
    host.show([Field::choice(
        "intent_state",
        tr!(app, "ui.intent.pick_sets"),
        &mut c.state,
        &[tr!(app, "ui.intent.next"), tr!(app, "ui.intent.auto"), tr!(app, "ui.intent.on"), tr!(app, "ui.intent.off")],
    )]);
    let mode = app.session.doc.fabrication_mode();
    // A print bridge's style is a value of the FDM process.
    if mode == solidcraft_engine::doc::FabricationMode::Fdm {
        host.show([Field::choice(
            "intent_style",
            tr!(app, "ui.intent.item_style"),
            &mut c.style,
            &[tr!(app, "ui.intent.style_keep"), tr!(app, "ui.intent.style_criss_cross"), tr!(app, "ui.intent.style_floor")],
        )]);
    }
    let shown_now = computed(app);
    let overlays = &shown_now.overlays;
    let message = if mode.is_none() {
        tr!(app, "ui.intent.mode_is_none").to_string()
    } else if overlays.found == 0 {
        tr!(app, "ui.intent.none").to_string()
    } else {
        tr!(app, "ui.intent.found", found = &overlays.found.to_string(), active = &overlays.active.to_string())
    };
    host.show([Field::hint("intent_found", &message)]);
    false
}

/// The commands OK runs: one `intent.set` for each pick.
pub fn commands(app: &SolveApp, c: &Intent, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let mut out = Vec::new();
    let state = ["toggle", "auto", "on", "off"].get(c.state).copied().unwrap_or("toggle");
    for pick in crate::selection::items(inputs, 0) {
        let (Sel::Face { body, point, .. } | Sel::Edge { body, point, .. }) = pick else { continue };
        let mut p = json!({"body": body, "point": [point.x, point.y, point.z], "state": state});
        if let Some(value) = style_value(app, c) {
            p["value"] = value;
        }
        out.push((COMMAND.to_string(), p));
    }
    Ok(out)
}

/// The `value` a pick gives a print bridge, for the style the tool is set to; none for Keep.
pub(crate) fn style_value(app: &SolveApp, c: &Intent) -> Option<Value> {
    let style = c.style.checked_sub(1).and_then(|i| ["criss_cross", "floor"].get(i))?;
    Some(json!({"mode": app.session.doc.fabrication_mode().name(), "text": style}))
}

/// What the view and the Browser show, worked out again only when the model or the intent (its
/// setups, the active one and the items) changes.
pub(crate) struct Computed {
    pub overlays: Overlays,
    pub entries: Vec<Entry>,
}

struct Cached {
    model: usize,
    intent: ManufacturingIntent,
    computed: Rc<Computed>,
}

thread_local! {
    static CACHE: RefCell<Option<Cached>> = const { RefCell::new(None) };
}

/// The intent of the design's active setup: what the kinds find, and what is drawn.
pub(crate) fn computed(app: &SolveApp) -> Rc<Computed> {
    let empty = || Rc::new(Computed { overlays: Overlays::default(), entries: Vec::new() });
    let Ok(world) = app.session.world_state() else { return empty() };
    let model = std::sync::Arc::as_ptr(&world) as usize;
    let intent = &app.session.doc.manufacturing_intent;
    let hit = CACHE.with(|c| c.borrow().as_ref().filter(|c| c.model == model && c.intent == *intent).map(|c| c.computed.clone()));
    if let Some(hit) = hit {
        return hit;
    }
    let doc = &*app.session.doc;
    let Some(setup) = doc.active_setup() else { return empty() };
    let entries = solidcraft_engine::intent::report(doc, &world, setup, None).unwrap_or_default();
    let overlays = solidcraft_engine::intent::overlays_of(doc, &world, setup, &entries);
    let made = Rc::new(Computed { overlays, entries });
    CACHE.with(|c| *c.borrow_mut() = Some(Cached { model, intent: intent.clone(), computed: made.clone() }));
    made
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

/// What the viewport's scene must be rebuilt for: whether the intent is drawn, and what.
pub(crate) fn scene_key(app: &SolveApp) -> usize {
    let mode = app.session.doc.fabrication_mode();
    if !shown(app) || mode.is_none() {
        return 0;
    }
    // The picked item is drawn apart, so picking one draws the scene again.
    let picked = app.tree.picked_intent.as_ref().map_or(0, |p| {
        use std::hash::{Hash as _, Hasher as _};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        p.hash(&mut h);
        h.finish() as usize
    });
    Rc::as_ptr(&computed(app)) as usize ^ picked
}

/// The active items as a translucent green solid in the viewport's scene: triangles of its top,
/// bottom and side faces in the `intent_floor` token and a darker line along its rims in
/// `intent_floor_edge`. They go in the scene's translucent and line passes, which test depth
/// against the model: the plate hides the floor where it is in front, and a section clips it as
/// it clips the rest. The section's cap is the model's own fill and is not extended over the
/// floor's cut. Not pickable, not snappable: the scene's pick lists never hear of it.
pub(crate) fn scene(app: &SolveApp, sc: &mut crate::gpu::GpuScene) {
    let mode = app.session.doc.fabrication_mode();
    if !shown(app) || mode.is_none() {
        return;
    }
    let t = Tokens::get();
    let fill = sc.color(crate::viewport::c4(t.intent_floor));
    let edge = sc.color(crate::viewport::c4(t.intent_floor_edge));
    let picked = sc.color(crate::viewport::c4(t.accent));
    for item in computed(app).overlays.items.iter().filter(|i| i.active) {
        // The item picked in the Browser: its rims in the accent colour, heavier.
        let (edge, width) = if is_picked(app, item) { (picked, 3.0) } else { (edge, 1.5) };
        for shape in &item.shapes {
            match shape {
                OverlayShape::Solid(solids) => {
                    // The exact floor, tessellated here as any model body is for display.
                    for body in &solids.0 {
                        let mesh = body.mesh();
                        for corners in mesh.triangle_indices().iter().filter_map(|t| mesh.tri(t)) {
                            for p in corners {
                                sc.trans_tri([p.x as f32, p.y as f32, p.z as f32], [0.0; 3], fill);
                            }
                        }
                    }
                }
                OverlayShape::Polyline { points, closed } => {
                    let at = |p: &[f64; 3]| [p[0] as f32, p[1] as f32, p[2] as f32];
                    for w in points.windows(2) {
                        sc.line(at(&w[0]), at(&w[1]), edge, width, false);
                    }
                    if *closed && let (Some(first), Some(last)) = (points.first(), points.last()) {
                        sc.line(at(last), at(first), edge, width, false);
                    }
                }
                OverlayShape::Label { .. } => {}
            }
        }
    }
}

/// Whether `item` is the one picked in the Browser's Manufacturing intent group.
fn is_picked(app: &SolveApp, item: &solidcraft_engine::intent::Overlay) -> bool {
    app.tree.picked_intent.as_ref().is_some_and(|p| p.kind == item.kind && p.body == item.instance && p.face == item.first)
}

/// Draw what the scene does not: an item set to Off is a dashed ring outline (not hidden, not a
/// solid), and the kinds' labels. Painted by the 2D painter, so no pick, snap, measure or section
/// ever meets it.
pub(crate) fn overlay(app: &SolveApp, painter: &Painter, proj: &Proj) {
    if !shown(app) {
        return;
    }
    let mode = app.session.doc.fabrication_mode();
    if mode.is_none() {
        return;
    }
    let t = Tokens::get();
    let at = |p: [f64; 3]| proj.to_screen(Vec3::new(p[0], p[1], p[2]));
    for item in &computed(app).overlays.items {
        for shape in &item.shapes {
            match shape {
                OverlayShape::Polyline { points, closed } if !item.active => {
                    let (colour, width) = if is_picked(app, item) { (t.accent, 3.0) } else { (t.intent_floor_edge, 1.5) };
                    let mut screen: Vec<egui::Pos2> = points.iter().filter_map(|p| at(*p)).collect();
                    if screen.len() == points.len() && screen.len() >= 2 {
                        if *closed && let Some(first) = screen.first().copied() {
                            screen.push(first);
                        }
                        painter.extend(egui::Shape::dashed_line(&screen, Stroke::new(width, colour), 5.0, 4.0));
                    }
                }
                OverlayShape::Label { at: p, text } => {
                    if let Some(pos) = at(*p) {
                        let colour = if item.active { t.intent_floor_edge } else { t.warning };
                        painter.text(pos, egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(t.font_body), colour);
                    }
                }
                _ => {}
            }
        }
    }
}

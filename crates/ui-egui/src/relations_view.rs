//! The Parents and Children window (#26058): a graph of what a feature is built on (its parents,
//! to the left) and what is built on it (its children, to the right), with the feature in the
//! centre. Every feature's menu opens it (`ui.relations`); the answer is `timeline.relations`,
//! read from the design without building it, again whenever the design changes.
//!
//! The graph works like the rest of the app: a click selects a feature in the design (Shift and
//! Ctrl as in the model view, through `tool_modifiers::selection_click`), a drag over empty space
//! selects by window or crossing (`selection::BoxSel`), and the Browser and History show what is
//! selected. Zoom and pan are the model view's (`navigation::handle`, no orbit), as in the
//! Endplate Connector's sketch. A node's menu re-centres the graph on it, shows or hides it in the
//! model view (`browser.visibility`) and finds it in the timeline.

use std::time::Duration;

use egui::{Color32, CornerRadius, PointerButton, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_kernel::services::forms_view_queries::{pixel_distance, pixel_segment_distance};
use solidcraft_theme::Tokens;
use solidcraft_viewport::Camera;
use web_time::Instant;

use crate::SolveApp;
use crate::context_menu::{Target, act};
use crate::selection::BoxSel;
use crate::ui_kit::{self, BackingTooltipExt, Item};

/// The shortest time between two reads of the design.
pub(crate) const REFRESH: Duration = Duration::from_millis(250);

/// A node's size and the room between columns and rows, in graph units (points at zoom 1).
const NODE: Vec2 = vec2(176.0, 30.0);
const COLUMN: f32 = 240.0;
const ROW: f32 = 42.0;
/// How far the zoom goes, in screen points per graph unit.
const ZOOM: std::ops::RangeInclusive<f32> = 0.2..=3.0;

/// What a node stands for.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum NodeKey {
    Feature(u64),
    /// An origin plane, axis or point (`XY`, `X`, `O`).
    Origin(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Node {
    pub key: NodeKey,
    pub name: String,
    pub icon: String,
    /// Levels from the centre: negative for parents.
    pub level: i64,
    /// Its centre, in graph units (y up).
    pub at: [f32; 2],
    pub suppressed: bool,
    pub rolled_back: bool,
    pub failed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Edge {
    pub parent: NodeKey,
    pub child: u64,
    /// Why, as `timeline.relations` names it (`sketch`, `face`…).
    pub kinds: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

/// The open window.
pub struct RelationsView {
    /// The feature in the centre.
    pub centre: u64,
    /// The design it was opened on (`Session::uid`): another design's features have the same ids,
    /// so the window closes when another design takes the window (#26058 review).
    design: u64,
    /// The session revision the graph was read at, and when.
    read: (u64, Instant),
    pub(crate) graph: Result<Graph, String>,
    cam: Option<Camera>,
    /// Fit the graph into the canvas on the next frame (after opening or re-centring).
    fit: bool,
    /// Where a box selection's drag started, and the box.
    drag_from: Option<Pos2>,
    boxsel: Option<BoxSel>,
    /// The pointer was over the graph on the last frame: the Show/Hide key acts on its nodes.
    hovered: bool,
    /// Where the window was drawn on the last frame: the model view takes no pointer input there.
    window: Option<Rect>,
    /// Where the graph was drawn on the last frame: resizing the window leaves the graph's zoom
    /// and its place on screen alone.
    canvas: Option<Rect>,
    /// The user was dragging the window's edge on the last frame.
    resizing: bool,
    /// Frames left in which the window is put in the free bottom-right corner: it is opening for
    /// the first time, and its size settles over its first frames.
    placing: u8,
    /// The graph's own drag under way (which button pans or zooms, a CATIA chord), kept apart
    /// from the model view's.
    drag: Drag,
}

/// The navigation drag state that lasts from frame to frame in `app.viewport`. The graph keeps
/// its own and swaps it in while it navigates: left shared, a CATIA middle drag on the graph went
/// on in the model view on the next frame and moved it too, and a CATIA zoom on the model view
/// (its chord's turn sets `orbit_from`) zoomed the graph. Pan, Orbit and Zoom Mode (a key) are
/// the model view's.
#[derive(Clone, Copy, Default)]
struct Drag {
    nav: Option<crate::viewport::NavMode>,
    primary_nav: Option<crate::viewport::NavMode>,
    button_nav: Option<crate::viewport::ButtonNav>,
    chord_latched: bool,
    chord_press: bool,
    left_chord_press: bool,
    right_chord_press: bool,
    right_drag: bool,
    middle_clicked: bool,
    zoom_shortcut_drag: bool,
    modifier_nav: Option<(crate::viewport::NavMode, Pos2)>,
    nav_toggle: Option<crate::viewport::NavMode>,
    nav_toggle_at: Option<Pos2>,
    orbit_from: Option<crate::navigation::OrbitFrom>,
    orbit_pivot: Option<solidcraft_kernel::api::Vec3>,
    orbit_pivot_at: Option<Pos2>,
    orbit_mark: Option<solidcraft_kernel::api::Vec3>,
    orbit_flip: Option<bool>,
    orbit_roll: Option<bool>,
    axis_drag: Option<Pos2>,
}

impl Drag {
    /// Put this drag state in the viewport and take what was there.
    fn swap(&mut self, app: &mut SolveApp) {
        let v = &mut app.viewport;
        std::mem::swap(&mut self.nav, &mut v.nav);
        std::mem::swap(&mut self.primary_nav, &mut v.primary_nav);
        std::mem::swap(&mut self.button_nav, &mut v.button_nav);
        std::mem::swap(&mut self.chord_latched, &mut v.chord_latched);
        std::mem::swap(&mut self.chord_press, &mut v.chord_press);
        std::mem::swap(&mut self.left_chord_press, &mut v.left_chord_press);
        std::mem::swap(&mut self.right_chord_press, &mut v.right_chord_press);
        std::mem::swap(&mut self.right_drag, &mut v.right_drag);
        std::mem::swap(&mut self.middle_clicked, &mut v.middle_clicked);
        std::mem::swap(&mut self.zoom_shortcut_drag, &mut v.zoom_shortcut_drag);
        std::mem::swap(&mut self.modifier_nav, &mut v.modifier_nav);
        std::mem::swap(&mut self.nav_toggle, &mut v.nav_toggle);
        std::mem::swap(&mut self.nav_toggle_at, &mut v.nav_toggle_at);
        std::mem::swap(&mut self.orbit_from, &mut v.orbit_from);
        std::mem::swap(&mut self.orbit_pivot, &mut v.orbit_pivot);
        std::mem::swap(&mut self.orbit_pivot_at, &mut v.orbit_pivot_at);
        std::mem::swap(&mut self.orbit_mark, &mut v.orbit_mark);
        std::mem::swap(&mut self.orbit_flip, &mut v.orbit_flip);
        std::mem::swap(&mut self.orbit_roll, &mut v.orbit_roll);
        std::mem::swap(&mut self.axis_drag, &mut v.axis_drag);
    }
}

impl RelationsView {
    fn new(app: &mut SolveApp, centre: u64) -> RelationsView {
        RelationsView {
            centre,
            design: app.session.uid,
            read: (app.session.revision, Instant::now()),
            graph: read(app, centre),
            cam: None,
            fit: true,
            drag_from: None,
            boxsel: None,
            hovered: false,
            window: None,
            canvas: None,
            resizing: false,
            placing: 0,
            drag: Drag::default(),
        }
    }
}

/// Open the window on `feature`, or re-centre it there when it is open.
pub fn open(app: &mut SolveApp, feature: u64) {
    if app.session.doc.feature(feature).is_none() {
        return;
    }
    let view = RelationsView::new(app, feature);
    app.relations_view = Some(view);
}

/// The menu entry that opens the window on a feature: on the row it was opened on, even when
/// several features are selected.
pub(crate) fn menu_item(app: &SolveApp, feature: u64) -> Item {
    act("ui.relations", "Parents and Children…", "graph").with(json!({ "feature": feature })).on(app.session.doc.feature(feature).is_some())
}

/// [`menu_item`] with its label already translated, for menus that hold translated labels (the
/// 2D Timeline's chips).
pub(crate) fn menu_item_for(feature: u64) -> Item {
    Item::action("ui.relations", solidcraft_ui_text::tr_label("Parents and Children…"), "graph").with(json!({ "feature": feature }))
}

/// The `ui.relations*` actions of the menus; `false` when `id` is not one.
pub(crate) fn run(app: &mut SolveApp, id: &str, p: &Value) -> bool {
    match id {
        "ui.relations" | "ui.relationsCentre" => {
            if let Some(f) = p.get("feature").and_then(Value::as_u64) {
                open(app, f);
            }
            true
        }
        _ => false,
    }
}

fn read(app: &mut SolveApp, centre: u64) -> Result<Graph, String> {
    let r = app.session.execute("timeline.relations", &json!({ "feature": centre })).map_err(|e| e.to_string())?;
    Ok(graph(app, &r))
}

/// The graph of a `timeline.relations` answer, laid out.
pub(crate) fn graph(app: &SolveApp, r: &Value) -> Graph {
    let mut g = Graph::default();
    let list = |key: &str| r.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
    for o in list("origins") {
        let Some(name) = o.get("name").and_then(Value::as_str) else { continue };
        g.nodes.push(Node {
            key: NodeKey::Origin(name.to_string()),
            name: name.to_string(),
            icon: origin_icon(name).to_string(),
            level: o.get("level").and_then(Value::as_i64).unwrap_or(-1),
            at: [0.0, 0.0],
            suppressed: false,
            rolled_back: false,
            failed: false,
        });
        for child in o.get("children").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64) {
            g.edges.push(Edge { parent: NodeKey::Origin(name.to_string()), child, kinds: vec!["construction".into()] });
        }
    }
    for n in list("nodes") {
        let Some(id) = n.get("id").and_then(Value::as_u64) else { continue };
        let icon = app.session.doc.feature(id).map_or("feature", |f| crate::timeline::icon_of(&f.kind));
        g.nodes.push(Node {
            key: NodeKey::Feature(id),
            name: crate::i18n::tr_name(n.get("name").and_then(Value::as_str).unwrap_or_default()),
            icon: icon.to_string(),
            level: n.get("level").and_then(Value::as_i64).unwrap_or(0),
            at: [0.0, 0.0],
            suppressed: n.get("suppressed").and_then(Value::as_bool).unwrap_or(false),
            rolled_back: n.get("rolled_back").and_then(Value::as_bool).unwrap_or(false),
            failed: n.get("error").is_some_and(|e| !e.is_null()),
        });
    }
    for e in list("edges") {
        let (Some(parent), Some(child)) = (e.get("parent").and_then(Value::as_u64), e.get("child").and_then(Value::as_u64)) else { continue };
        let kinds = e.get("kinds").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        g.edges.push(Edge { parent: NodeKey::Feature(parent), child, kinds });
    }
    layout(&mut g.nodes);
    g
}

/// One column for each level (parents left of the centre, children right of it), each column's
/// nodes from the top in the order given (origins, then timeline order), centred on the row of
/// the centre.
pub(crate) fn layout(nodes: &mut [Node]) {
    let mut levels: Vec<i64> = nodes.iter().map(|n| n.level).collect();
    levels.sort_unstable();
    levels.dedup();
    for level in levels {
        let count = nodes.iter().filter(|n| n.level == level).count();
        let top = (count.saturating_sub(1)) as f32 / 2.0;
        for (row, n) in nodes.iter_mut().filter(|n| n.level == level).enumerate() {
            n.at = [level as f32 * COLUMN, (top - row as f32) * ROW];
        }
    }
}

fn origin_icon(name: &str) -> &'static str {
    match name {
        "X" | "Y" | "Z" => "axis",
        "O" => "point",
        _ => "plane",
    }
}

/// Where graph units land on screen: `scale` points a unit, `pan` the graph origin.
#[derive(Clone, Copy, Debug, PartialEq)]
struct View {
    scale: f32,
    pan: Vec2,
}

impl View {
    fn of(cam: &Camera, rect: Rect) -> View {
        let scale = (f64::from(rect.height().max(1.0)) / (2.0 * cam.half_height().max(1e-9))) as f32;
        View { scale, pan: rect.center().to_vec2() + vec2(-cam.target.x as f32 * scale, cam.target.y as f32 * scale) }
    }

    fn screen(&self, p: [f32; 2]) -> Pos2 {
        pos2(self.pan.x + p[0] * self.scale, self.pan.y - p[1] * self.scale)
    }

    fn node(&self, n: &Node) -> Rect {
        Rect::from_center_size(self.screen(n.at), NODE * self.scale)
    }
}

/// A flat camera showing `[lo, hi]` (graph units) `scale` points a unit, centred in `rect`.
fn camera(rect: Rect, centre: [f32; 2], scale: f32) -> Camera {
    let mut cam = Camera::default();
    cam.set_view(solidcraft_viewport::StandardView::Top);
    cam.fov = 0.0;
    cam.up = solidcraft_viewport::UpAxis::Z;
    cam.target.x = f64::from(centre[0]);
    cam.target.y = f64::from(centre[1]);
    cam.target.z = 0.0;
    // A flat camera's half height is 0.4 of its distance (`Camera::half_height`).
    cam.distance = f64::from(rect.height().max(1.0)) / (2.0 * f64::from(scale)) / 0.4;
    cam
}

/// The camera that fits the whole graph into `rect`, at most at zoom 1.
fn fitted(rect: Rect, g: &Graph) -> Camera {
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for n in &g.nodes {
        lo = [lo[0].min(n.at[0] - NODE.x / 2.0), lo[1].min(n.at[1] - NODE.y / 2.0)];
        hi = [hi[0].max(n.at[0] + NODE.x / 2.0), hi[1].max(n.at[1] + NODE.y / 2.0)];
    }
    if g.nodes.is_empty() {
        (lo, hi) = ([-NODE.x / 2.0, -NODE.y / 2.0], [NODE.x / 2.0, NODE.y / 2.0]);
    }
    let margin = 24.0;
    let fit =
        ((rect.width() - 2.0 * margin).max(20.0) / (hi[0] - lo[0]).max(1.0)).min((rect.height() - 2.0 * margin).max(20.0) / (hi[1] - lo[1]).max(1.0));
    camera(rect, [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0], fit.clamp(*ZOOM.start(), 1.0))
}

/// The shared navigation, moving the graph's camera: no orbit, nothing to pick. The model view
/// keeps its own camera and idea of where the pointer is. Also whether the navigation asked for a
/// fit (a middle double-click, by the user's preference): the graph fits itself then. Returns
/// whether a left drag is free for a box selection (the navigation took no left button), and
/// whether to fit.
fn navigate(app: &mut SolveApp, ui: &mut egui::Ui, rect: Rect, response: &egui::Response, cam: &mut Camera, drag: &mut Drag) -> (bool, bool) {
    let mouse = app.viewport.mouse;
    drag.swap(app);
    let mut out = (true, false);
    crate::navigation::with_camera(app, cam, |app| {
        let input = crate::navigation::handle(app, ui, rect, response, crate::navigation::NavCaps { orbit: false, pick: false });
        // Set aside before the call, so anything here now was asked for by it.
        let fit = app.cam_anim.is_some() || app.pending_fit.is_some();
        out = (input.primary_nav.is_none() && input.mode.is_none(), fit);
    });
    app.viewport.mouse = mouse;
    drag.swap(app);
    out
}

/// What a click (with `held` modifiers) on a feature node makes the design's selection: the
/// model view's rules (`tool_modifiers::selection_click`): replace, or add, or toggle.
pub(crate) fn clicked(selection: &[Sel], feature: u64, add: bool, toggle: bool) -> Vec<Sel> {
    let item = Sel::Feature { id: feature };
    if !add {
        return vec![item];
    }
    let mut out = selection.to_vec();
    if let Some(i) = out.iter().position(|s| *s == item) {
        if toggle {
            out.remove(i);
        }
    } else {
        out.push(item);
    }
    out
}

/// What a box over `features` makes the selection: those, added to the selection with `add`.
pub(crate) fn boxed(selection: &[Sel], features: &[u64], add: bool) -> Vec<Sel> {
    let mut out = if add { selection.to_vec() } else { Vec::new() };
    for id in features {
        let item = Sel::Feature { id: *id };
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

/// Make `items` the design's selection. The Browser's and History's folders stay as they are:
/// moving about the graph opens none of them.
fn select(app: &mut SolveApp, items: Vec<Sel>) {
    let _ = app.run("select.set", json!({ "items": items }));
}

fn selected_features(app: &SolveApp) -> Vec<u64> {
    app.session.selection.iter().filter_map(|s| if let Sel::Feature { id } = s { Some(*id) } else { None }).collect()
}

/// How a node shows and hides in the model view: the `browser.visibility` item (a sketch or a
/// construction feature by id, so a body of the same name is not taken for it; an origin item by
/// name; a feature's bodies by name), and whether it is shown now. `None` for a feature that made no bodies (a fillet changes its body's).
fn visibility(app: &SolveApp, key: &NodeKey) -> Option<(Vec<Value>, bool)> {
    let v = &app.session.visibility;
    match key {
        NodeKey::Origin(name) => Some((vec![json!(name)], !v.hidden_origin.contains(name))),
        NodeKey::Feature(id) => {
            let f = app.session.doc.feature(*id)?;
            match &f.kind {
                FeatureKind::Sketch { .. } => Some((vec![json!(id)], crate::browser::sketch_visible(app, *id))),
                k if k.is_construction() => Some((vec![json!(id)], !v.hidden_origin.contains(&f.name))),
                _ => {
                    let bodies = app.session.feature_bodies(&[*id], None);
                    if bodies.is_empty() {
                        return None;
                    }
                    let shown = bodies.iter().any(|b| !v.hidden_bodies.contains(b));
                    Some((bodies.into_iter().map(Value::from).collect(), shown))
                }
            }
        }
    }
}

/// Show/Hide in the model view for the node right-clicked, or for every selected node in the
/// graph when it is one of them. The node clicked decides: they are all shown when it is hidden,
/// else all hidden (the user's choice in review; V, with no node clicked, goes by `toggle`).
fn visibility_item(app: &SolveApp, key: &NodeKey) -> Item {
    let item = act("browser.visibility", "Show/Hide", "eye").key("V");
    let Some((_, shown)) = visibility(app, key) else {
        return item.off_because(Some(tr!(app, "ui.relations_no_bodies").to_string()));
    };
    let mut keys = vec![key.clone()];
    if let NodeKey::Feature(id) = key
        && let Some(view) = current(app)
        && let Ok(g) = &view.graph
    {
        let selected = selected_features(app);
        if selected.contains(id) {
            keys = g.nodes.iter().filter(|n| matches!(n.key, NodeKey::Feature(f) if selected.contains(&f))).map(|n| n.key.clone()).collect();
        }
    }
    let items: Vec<Value> = keys.iter().filter_map(|k| visibility(app, k)).flat_map(|(items, _)| items).collect();
    item.with(json!({ "items": items, "visible": !shown }))
}

/// The `browser.visibility` parameters the V key sends for these nodes, as V does elsewhere: when
/// some are shown, all are hidden; else all are shown. `None` when none of them has
/// anything to show or hide.
fn toggle(app: &SolveApp, keys: &[NodeKey]) -> Option<Value> {
    let found: Vec<(Vec<Value>, bool)> = keys.iter().filter_map(|k| visibility(app, k)).collect();
    if found.is_empty() {
        return None;
    }
    let hide = found.iter().any(|(_, shown)| *shown);
    let items: Vec<Value> = found.into_iter().flat_map(|(items, _)| items).collect();
    Some(json!({ "items": items, "visible": !hide }))
}

/// Show/Hide (the V key) while the pointer is over the graph: the selected nodes, as their menu's
/// Show/Hide does. When some are shown, all are hidden. `false` when the graph is not under the
/// pointer or none of its nodes is selected: the key then acts as it does elsewhere.
pub(crate) fn toggle_visibility(app: &mut SolveApp) -> bool {
    let Some(view) = current(app).filter(|v| v.hovered) else { return false };
    let Ok(g) = &view.graph else { return false };
    let selected = selected_features(app);
    let keys: Vec<NodeKey> =
        g.nodes.iter().filter(|n| matches!(n.key, NodeKey::Feature(f) if selected.contains(&f))).map(|n| n.key.clone()).collect();
    if keys.is_empty() {
        return false;
    }
    let Some(params) = toggle(app, &keys) else {
        app.set_status(tr!(app, "ui.relations_no_bodies").to_string(), false);
        return true;
    };
    let _ = app.run("browser.visibility", params);
    true
}

/// A feature node's menu.
pub(crate) fn node_items(app: &SolveApp, id: u64) -> Vec<Item> {
    let Some(centre) = current(app).map(|v| v.centre) else { return Vec::new() };
    vec![
        act("ui.relationsCentre", "Show Parents and Children", "graph").with(json!({ "feature": id })).on(centre != id),
        visibility_item(app, &NodeKey::Feature(id)),
        Item::sep(),
        act("ui.findTimeline", "Find in Timeline", "rollback").with(json!({ "feature": id })),
    ]
}

/// An origin node's menu: it can be shown and hidden.
pub(crate) fn origin_items(app: &SolveApp, name: &str) -> Vec<Item> {
    if current(app).is_none() {
        return Vec::new();
    }
    vec![visibility_item(app, &NodeKey::Origin(name.to_string()))]
}

/// Whether the window is open on a graph that has this node, for `ui.menu`'s target.
pub(crate) fn has_node(app: &SolveApp, key: &NodeKey) -> bool {
    current(app).and_then(|v| v.graph.as_ref().ok()).is_some_and(|g| g.nodes.iter().any(|n| n.key == *key))
}

fn kind_text(kind: &str) -> String {
    let key = match kind {
        "sketch" => "ui.relation_sketch",
        "face" => "ui.relation_face",
        "edge" => "ui.relation_edge",
        "construction" => "ui.relation_construction",
        "feature" => "ui.relation_feature",
        "body" => "ui.relation_body",
        "projection" => "ui.relation_projection",
        _ => "ui.relation_order",
    };
    solidcraft_ui_text::tr_by_id(key).to_string()
}

/// Points along an edge from `a` (a parent's right side) to `b` (a child's left side).
fn curve(a: Pos2, b: Pos2) -> [Pos2; 4] {
    let bend = (pixel_distance([a.x, 0.0], [b.x, 0.0]) * 0.5).max(24.0);
    [a, a + vec2(bend, 0.0), b - vec2(bend, 0.0), b]
}

fn near_curve(c: &[Pos2; 4], p: Pos2, within: f32) -> bool {
    let shape = egui::epaint::CubicBezierShape::from_points_stroke(*c, false, Color32::TRANSPARENT, Stroke::NONE);
    shape.flatten(Some(0.5)).windows(2).any(|w| pixel_segment_distance(p.into(), w[0].into(), w[1].into()) <= within)
}

fn dashed_rect(p: &egui::Painter, r: Rect, stroke: Stroke) {
    let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    p.extend(Shape::dashed_line(&corners, stroke, 4.0, 3.0));
}

/// The graph's canvas: input, then drawing.
fn canvas(app: &mut SolveApp, ui: &mut egui::Ui, view: &mut RelationsView, height: f32) {
    let t = Tokens::get();
    view.hovered = false;
    match message(app, view) {
        Some(Ok(gone)) => {
            ui_kit::text(ui, &gone, ui_kit::Text::Cell);
            return;
        }
        Some(Err(e)) => {
            ui_kit::text(ui, &e, ui_kit::Text::Error("error"));
            return;
        }
        None => {}
    }
    let Ok(g) = view.graph.clone() else { return };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
    solidcraft_ui_registry::publish_target("relations:canvas", rect);
    view.hovered = response.contains_pointer();

    let kept = view.cam.filter(|_| !view.fit);
    let mut cam = kept.unwrap_or_else(|| fitted(rect, &g));
    view.fit = false;
    // A resized window shows more or less of the graph at the same zoom (#26058 review): the
    // camera's scale goes with the canvas height otherwise. While the user drags an edge the graph
    // stays where it is on screen; when the window changes size another way (the app's window
    // shrinks and pushes it) the graph keeps its centre in the canvas, so it is not left outside.
    if let Some(was) = view.canvas.replace(rect)
        && kept.is_some()
        && was.size() != rect.size()
    {
        let v = View::of(&cam, was);
        if v.scale.is_finite() && v.scale > 0.0 {
            let centre = if view.resizing {
                // The graph point the new canvas centre was over in the old canvas: the graph stays
                // where it was on screen while the canvas moves under it.
                let at = rect.center() - was.min;
                let (on, _) = cam.ray(f64::from(at.x), f64::from(at.y), f64::from(was.width()), f64::from(was.height()));
                [on.x as f32, on.y as f32]
            } else {
                [cam.target.x as f32, cam.target.y as f32]
            };
            cam = camera(rect, centre, v.scale);
            // Made smaller by the app's window, not the user: a graph that no longer fits is
            // fitted again rather than cut off at the sides.
            if !view.resizing {
                let v = View::of(&cam, rect);
                if g.nodes.iter().any(|n| !rect.contains_rect(v.node(n))) {
                    cam = fitted(rect, &g);
                }
            }
        }
    }
    let mut box_free = true;
    if view.boxsel.is_none() {
        let (free, fit) = navigate(app, ui, rect, &response, &mut cam, &mut view.drag);
        box_free = free;
        if fit {
            cam = fitted(rect, &g);
        }
    }
    // Within the zoom's range, about the same centre.
    let scale = View::of(&cam, rect).scale;
    if !ZOOM.contains(&scale) || !scale.is_finite() {
        let s = if scale.is_finite() { scale.clamp(*ZOOM.start(), *ZOOM.end()) } else { 1.0 };
        cam = camera(rect, [cam.target.x as f32, cam.target.y as f32], s);
    }
    view.cam = Some(cam);
    let v = View::of(&cam, rect);
    let rects: Vec<Rect> = g.nodes.iter().map(|n| v.node(n)).collect();
    for (n, r) in g.nodes.iter().zip(&rects) {
        if let NodeKey::Feature(id) = n.key {
            solidcraft_ui_registry::publish_target(&format!("relations:node:{id}"), r.intersect(rect));
        }
    }
    let node_at = |p: Pos2| rects.iter().position(|r| r.contains(p));

    // Selection: a click on a node, a box over empty space.
    let mods = ui.input(|i| i.modifiers);
    let (add, toggle) =
        crate::tool_modifiers::selection_click(crate::tool_modifiers::Held::from_modifiers(mods), app.preferences.selection_shift_add_only);
    if box_free
        && response.drag_started_by(PointerButton::Primary)
        && let Some(from) = ui.input(|i| i.pointer.press_origin())
        && node_at(from).is_none()
    {
        view.drag_from = Some(from);
    }
    if let (Some(from), Some(at)) = (view.drag_from, response.interact_pointer_pos())
        && response.dragged_by(PointerButton::Primary)
    {
        view.boxsel = Some(match view.boxsel.take() {
            Some(mut lasso) if app.ui.lasso_select && lasso.is_lasso() => {
                lasso.extend(at);
                lasso
            }
            _ if app.ui.lasso_select => BoxSel::lasso(&[from, at]),
            _ => BoxSel::from_drag(from, at),
        });
    }
    if response.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
        view.drag_from = None;
        if let Some(b) = view.boxsel.take() {
            let taken: Vec<u64> = g
                .nodes
                .iter()
                .zip(&rects)
                .filter(|(_, r)| b.takes_rect(**r))
                .filter_map(|(n, _)| if let NodeKey::Feature(id) = n.key { Some(id) } else { None })
                .collect();
            let items = boxed(&app.session.selection, &taken, add);
            select(app, items);
        }
    }
    if response.clicked()
        && let Some(at) = response.interact_pointer_pos()
    {
        match node_at(at).map(|i| &g.nodes[i].key) {
            Some(NodeKey::Feature(id)) => {
                let items = clicked(&app.session.selection, *id, add, toggle);
                select(app, items);
            }
            Some(NodeKey::Origin(_)) => {}
            None if !add => drop(app.run("select.clear", json!({}))),
            None => {}
        }
    }
    if response.secondary_clicked()
        && let Some(at) = response.interact_pointer_pos()
        && let Some(i) = node_at(at)
    {
        let target = match &g.nodes[i].key {
            NodeKey::Feature(id) => Target::RelationsNode { id: *id },
            NodeKey::Origin(name) => Target::RelationsOrigin { name: name.clone() },
        };
        crate::context_menu::open_for(app, at, target);
    }

    // Drawing.
    let p = ui.painter_at(rect);
    // The model view's background (the user's own gradient too), so the graph reads as a view.
    solidcraft_viewport_egui::paint_background(&p, rect, t.viewport_top, t.viewport_middle, t.viewport_bottom);
    p.rect_stroke(rect, CornerRadius::same(t.radius_sm), Stroke::new(1.0, t.border), StrokeKind::Inside);
    let hover = response.hover_pos();
    let rect_of = |key: &NodeKey| g.nodes.iter().position(|n| n.key == *key).map(|i| rects[i]);
    let mut hovered_edge = None;
    for (i, e) in g.edges.iter().enumerate() {
        let (Some(a), Some(b)) = (rect_of(&e.parent), rect_of(&NodeKey::Feature(e.child))) else { continue };
        let c = curve(a.right_center(), b.left_center());
        let hot = hovered_edge.is_none() && hover.is_some_and(|h| node_at(h).is_none() && near_curve(&c, h, 5.0));
        if hot {
            hovered_edge = Some(i);
        }
        let ink = if hot { t.accent } else { t.text_dim };
        p.add(egui::epaint::CubicBezierShape::from_points_stroke(c, false, Color32::TRANSPARENT, Stroke::new(if hot { 2.0 } else { 1.2 }, ink)));
        let tip = c[3];
        let side = 3.5 * v.scale.clamp(0.6, 1.5);
        p.add(Shape::convex_polygon(vec![tip, tip - vec2(2.0 * side, side), tip - vec2(2.0 * side, -side)], ink, Stroke::NONE));
    }
    let selected = selected_features(app);
    let font = egui::FontId::proportional(t.font_body * v.scale.clamp(0.5, 1.6));
    for (n, r) in g.nodes.iter().zip(&rects) {
        if !r.intersects(rect) {
            continue;
        }
        let is_selected = matches!(n.key, NodeKey::Feature(id) if selected.contains(&id));
        let fill = if is_selected { t.selected_bg } else { t.panel };
        let mut ink = if is_selected { t.selected_ink } else { t.text };
        if n.suppressed || n.rolled_back {
            ink = ink.gamma_multiply(0.5);
        }
        let radius = CornerRadius::same(t.radius_sm);
        p.rect_filled(*r, radius, fill);
        let shown = visibility(app, &n.key).is_none_or(|(_, shown)| shown);
        let edge = if n.failed {
            Stroke::new(1.5, t.error)
        } else if hover.is_some_and(|h| r.contains(h)) {
            Stroke::new(1.5, t.accent)
        } else {
            Stroke::new(1.0, t.border)
        };
        if shown {
            p.rect_stroke(*r, radius, edge, StrokeKind::Inside);
        } else {
            dashed_rect(&p, r.shrink(0.5), edge);
        }
        let icon = Rect::from_center_size(pos2(r.left() + r.height() / 2.0, r.center().y), Vec2::splat((r.height() * 0.6).max(4.0)));
        if n.suppressed || n.rolled_back || !shown {
            crate::icons::paint_greyscale(&p, icon, &n.icon, None, 0.6);
        } else {
            crate::icons::paint_icon(&p, icon, &n.icon, 1.0);
        }
        if font.size >= 6.0 {
            let text = p.clip_rect().intersect(Rect::from_min_max(pos2(icon.right() + 4.0 * v.scale, r.top()), r.max));
            let galley = p.layout_no_wrap(n.name.clone(), font.clone(), ink);
            let at = egui::Align2::LEFT_CENTER.anchor_size(pos2(text.left(), r.center().y), galley.size()).min;
            ui.painter_at(text).galley(at, galley, ink);
        }
    }
    if let Some(b) = &view.boxsel {
        let stroke = Stroke::new(1.0, t.accent);
        if b.is_lasso() {
            p.add(Shape::closed_line(b.lasso.clone(), stroke));
        } else if b.crossing {
            dashed_rect(&p, b.rect, stroke);
        } else {
            p.rect_filled(b.rect, CornerRadius::ZERO, t.accent.gamma_multiply(0.08));
            p.rect_stroke(b.rect, CornerRadius::ZERO, stroke, StrokeKind::Inside);
        }
    }
    if let Some(e) = hovered_edge.and_then(|i| g.edges.get(i)) {
        let text: Vec<String> = e.kinds.iter().map(|k| kind_text(k)).collect();
        let _ = response.clone().backing_on_hover_text(text.join("\n"));
    } else if let Some(i) = hover.and_then(node_at) {
        let _ = response.clone().backing_on_hover_text(g.nodes[i].name.clone());
    }
}

/// What the window shows instead of the graph: that its feature is gone (deleted, or undone
/// away), or why the graph could not be read (`Err`).
pub(crate) fn message(app: &SolveApp, view: &RelationsView) -> Option<Result<String, String>> {
    if app.session.doc.feature(view.centre).is_none() {
        return Some(Ok(tr!(app, "ui.relations_gone").to_string()));
    }
    view.graph.as_ref().err().map(|e| Err(e.clone()))
}

/// Where the window's width and graph height are kept once the user drags its edges.
const SIZE: crate::card_resize::CardSize =
    crate::card_resize::CardSize { width: "sc_relations_width", height: "sc_relations_height", handle: "relations" };

/// The window, while it is open: the model view behind it takes no pointer input there, so a pan
/// or zoom the user's mouse preset reads from the buttons (CATIA's middle drag) moves only the
/// graph. `None` while the window draws itself (its view is taken out of the app then), so the
/// graph's own navigation is not shut out.
pub(crate) fn window_rect(app: &SolveApp) -> Option<Rect> {
    current(app).and_then(|v| v.window)
}

/// The open window's view, when it was opened on the design in front: one left from another
/// design (#26058 review) answers nothing, so no menu or key acts on that design's ids here.
fn current(app: &SolveApp) -> Option<&RelationsView> {
    app.relations_view.as_ref().filter(|v| v.design == app.session.uid)
}

/// Close the window, and a menu open or about to open on one of its nodes, once another design
/// is in front. Called every frame, drawn or not (the Clean layout does not draw it).
fn close_if_other_design(app: &mut SolveApp) {
    if app.relations_view.is_none() || current(app).is_some() {
        return;
    }
    app.relations_view = None;
    crate::context_menu::close_on(app, |t| {
        matches!(t, crate::context_menu::Target::RelationsNode { .. } | crate::context_menu::Target::RelationsOrigin { .. })
    });
}

/// The part of the model view that no ribbon, Browser, History or status bar covers: the window
/// first opens in its bottom-right corner (#26058 review), and keeps where the user puts it after.
fn free_area(app: &SolveApp, ctx: &egui::Context) -> Rect {
    let viewport = app.viewport.rect.unwrap_or_else(|| ctx.content_rect());
    let content = crate::shell::workspace_content(app, crate::shell::content_rect(app, viewport));
    let mut free = crate::shell::bottom_readout_rect(app, crate::shell::panel_bounds(app, content));
    let middle = free.center();
    for left in crate::shell::left_panels(app).into_iter().chain(app.shell.browser.filter(|_| app.ui.show_browser)) {
        if left.center().x < middle.x {
            free.min.x = free.min.x.max(left.right());
        }
    }
    if let Some(history) = app.shell.history.filter(|h| h.center().y > middle.y && h.width() > h.height()) {
        free.max.y = free.max.y.min(history.top());
    }
    if free.is_positive() { free } else { content }
}

/// The window is not drawn on this frame (the Clean layout): the model view behind it takes the
/// pointer again where it was.
pub(crate) fn not_drawn(app: &mut SolveApp) {
    close_if_other_design(app);
    if let Some(view) = app.relations_view.as_mut() {
        view.window = None;
    }
}

/// Draw the window when it is open. Called once per frame.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    close_if_other_design(app);
    let Some(mut view) = app.relations_view.take() else { return };
    if view.read.0 != app.session.revision {
        let since = view.read.1.elapsed();
        if since >= REFRESH {
            view.read = (app.session.revision, Instant::now());
            view.graph = read(app, view.centre);
        } else {
            ctx.request_repaint_after(REFRESH - since);
        }
    }
    let title = match app.session.doc.feature(view.centre) {
        Some(f) => tr!(app, "ui.relations_title", name = &crate::i18n::tr_name(&f.name)).to_string(),
        None => tr!(app, "cmd.timeline.relations").to_string(),
    };
    // The size the user dragged the window to, else 2.8 cards wide and about half the screen
    // high, as far as the free part of the model view has room.
    let t = Tokens::get();
    let (free, gap) = (free_area(app, ctx), t.space_12);
    // The window's header, footer and margins round the graph, as drawn on the last frame.
    let chrome = match (view.window, view.canvas) {
        (Some(w), Some(c)) if w.height() > c.height() => w.height() - c.height(),
        _ => ui_kit::header_height() + t.form_footer_height + t.space_24 * 2.0,
    };
    let width = SIZE.width(ctx).unwrap_or_else(|| (t.form_card_width * 2.8).min(free.width() - 2.0 * gap)).max(crate::frame::DIALOG_MIN_W);
    let height = SIZE
        .height(ctx)
        .unwrap_or_else(|| (ctx.content_rect().height() * 0.55).clamp(220.0, 560.0).min(free.height() - 2.0 * gap - chrome).max(120.0));
    let mut border = crate::card_resize::Border::None;
    let mut layer = None;
    let window_id = egui::Id::unique("sc_relations_view");
    // The first time it opens, it goes in the free bottom-right corner; after that it opens where
    // the user left it (egui keeps its place).
    if egui::containers::AreaState::load(ctx, window_id).is_none() {
        view.placing = 3;
    }
    let corner = free.right_bottom() - vec2(gap, gap);
    let (closed, action) = ui_kit::Window::new(window_id, "graph", &title)
        .placed(egui::Align2::RIGHT_BOTTOM, corner)
        .cards(width / t.form_card_width)
        .actions("", tr!("ui.close"), None)
        .show(ctx, true, |ui| {
            canvas(app, ui, &mut view, height);
            // Its outer edge resizes it every way, as far as it was drawn on the last frame; its
            // header, left of the close button, moves it and takes back the automatic size.
            if let Some(window) = view.window {
                let close = t.space_8 + t.form_close_size + t.space_4;
                let header = egui::Rect::from_min_max(window.min, egui::pos2(window.right() - close, window.top() + ui_kit::header_height()));
                border = SIZE.border(ui, window, header);
            }
            layer = Some(ui.layer_id());
        });
    view.resizing = matches!(border, crate::card_resize::Border::Drag { .. });
    let top_left = view.window.map_or(egui::Pos2::ZERO, |w| w.min);
    // A left or top edge moves the window too: the opposite edge stays where it was.
    if let Some(at) = SIZE.apply_border(ctx, border, width, height, top_left, ctx.content_rect())
        && let Some(layer) = layer
        && let Some(mut state) = egui::containers::AreaState::load(ctx, window_id)
    {
        state.set_left_top_pos(at);
        ctx.memory_mut(|m| m.areas_mut().set_state(layer, state));
    }
    // Its first frames' sizes differ (the graph is laid out once it is drawn): it keeps its
    // bottom-right corner in the corner meanwhile.
    if view.placing > 0
        && let Some(layer) = layer
        && let Some(drawn) = ctx.memory(|m| m.area_rect(window_id))
        && let Some(mut state) = egui::containers::AreaState::load(ctx, window_id)
    {
        view.placing -= 1;
        state.set_left_top_pos(corner - drawn.size());
        ctx.memory_mut(|m| m.areas_mut().set_state(layer, state));
        ctx.request_repaint();
    }
    view.window = ctx.memory(|m| m.area_rect(window_id));
    if let Some(window) = view.window {
        solidcraft_ui_registry::publish_rect("relations:window", window);
    }
    if closed || action != ui_kit::Action::None {
        return;
    }
    // A menu item may have opened the window again, on another feature, while it was drawn.
    if app.relations_view.is_none() {
        app.relations_view = Some(view);
    }
}

#[cfg(test)]
#[path = "relations_view_tests.rs"]
mod tests;

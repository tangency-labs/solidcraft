//! Paint a selection of a point cloud's samples (#14351): the Edit Point Cloud card's brush. A
//! drag over the cloud adds the samples under the brush to the selection, or takes them out; only
//! samples the view shows are taken (the cloud's filters, the section, the front of the scan and
//! not what a body hides), through the cloud's shared pick index.
//!
//! The selection is the session's alone: nothing in the design or the cloud's file records it.
//! It belongs to the samples it was made on, so a reload or another cloud drops it, and undo back
//! to the same samples finds it again (`SampleSelection::fits`). `ui.cloudSelection` reads and
//! paints it, and hands out its sample numbers a page at a time.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use cad_geom::vec_geom::{clip_segment, steps_along, within_radius};
use egui::{Event, PointerButton, Pos2, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::SectionPlane;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::point_cloud::{Filter, PointCloud};
use solidcraft_engine::point_cloud_pick::section_keeps;
use solidcraft_engine::point_cloud_select::{BrushReach, Cover, SampleSelection, samples_under_brush};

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
/// The most dabs between two places of a stroke: dabs half a radius (at least a point) apart
/// across any view up to this many points, so a stroke (clipped to the view) never leaves gaps.
const MAX_DABS: usize = 16_384;
/// The most places of strokes kept while they wait for an index (a few megabytes): every place is
/// kept, so the strokes are painted as drawn. With this many waiting (minutes of dragging while an
/// index builds) the stroke stops there, and the brush takes no new one until they are painted.
const MAX_WAITING: usize = 1 << 18;
/// The default and largest page of sample numbers `ui.cloudSelection` hands out.
const PAGE: usize = 10_000;
const MAX_PAGE: usize = 100_000;

/// The card's brush: on or off, its radius, whether it takes samples out, the stroke being
/// painted (where the pointer was last), the strokes still waiting for an index to be built, and
/// the samples under it where it rests.
#[derive(Clone, Debug)]
pub struct Brush {
    pub on: bool,
    pub radius: f32,
    pub subtract: bool,
    painting: Option<Pos2>,
    waiting: Option<Waiting>,
    preview: Option<Preview>,
}

impl Default for Brush {
    fn default() -> Self {
        Brush { on: false, radius: DEFAULT_RADIUS, subtract: false, painting: None, waiting: None, preview: None }
    }
}

/// The places of strokes still waiting for an index to be built, in order: each joined to the one
/// before it (a drag) or not (a stroke's first), after `last`, the place painted last.
#[derive(Clone, Debug, PartialEq)]
struct Waiting {
    last: Option<Pos2>,
    steps: VecDeque<(Pos2, bool)>,
}

impl Waiting {
    /// `waiting` with the place `at` after it, `joined` to the one before (from `last` when
    /// nothing waits yet). `Err` with `waiting` as it was when [`MAX_WAITING`] places already
    /// wait: `at` is not kept, so the stroke must stop before it.
    fn then(waiting: Option<Waiting>, last: Option<Pos2>, at: Pos2, joined: bool) -> Result<Waiting, Waiting> {
        let mut w = waiting.unwrap_or(Waiting { last, steps: VecDeque::new() });
        if w.full() {
            return Err(w);
        }
        w.steps.push_back((at, joined));
        Ok(w)
    }

    /// Whether no more places can wait.
    fn full(&self) -> bool {
        self.steps.len() >= MAX_WAITING
    }
}

/// What the samples a brush may take depend on, besides where it is: the view, the cloud's
/// samples, placement and filters as drawn, the section, and the bodies that may hide them (the
/// world drawn and which of its bodies a pick sees, so hiding or showing one counts too).
#[derive(Clone, Debug, PartialEq)]
struct Eligible {
    cam: solidcraft_viewport::Camera,
    rect: egui::Rect,
    samples: usize,
    revision: u64,
    world: usize,
    bodies: Vec<(String, bool)>,
    filters: Vec<Filter>,
    section: Vec<SectionPlane>,
}

impl Eligible {
    fn of(app: &SolveApp, proj: &Proj, c: &PointCloud) -> Eligible {
        let playing = |k: usize| app.tree.cloud_panel.as_ref().and_then(|p| p.playing(c.id, k));
        let world = crate::open_meshing::shown_world(app);
        Eligible {
            cam: proj.cam,
            rect: proj.rect,
            samples: std::sync::Arc::as_ptr(c.points.samples()) as usize,
            revision: app.session.doc_revision(),
            world: std::sync::Arc::as_ptr(&world) as usize,
            bodies: crate::view_pick::depth_bodies(app, &world),
            filters: crate::point_clouds::as_drawn(c, playing).filters.clone(),
            section: crate::viewport::section_planes(app),
        }
    }
}

/// The samples under the brush resting at `at` with `radius`, while `eligible` holds.
#[derive(Clone, Debug)]
struct Preview {
    eligible: Eligible,
    at: Pos2,
    radius: f32,
    samples: Vec<usize>,
}

/// The selected samples drawn highlighted (their places in the view), while `eligible` holds and
/// the selection is as it was (its edit mark, which no other selection shares).
struct Highlight {
    eligible: Eligible,
    cloud: ObjectId,
    edits: u64,
    count: usize,
    dots: Vec<Pos2>,
}

thread_local! {
    static HIGHLIGHT: RefCell<Option<Highlight>> = const { RefCell::new(None) };
}

fn xy(p: Pos2) -> [f64; 2] {
    [f64::from(p.x), f64::from(p.y)]
}

fn shown(session: &solidcraft_engine::Session, id: ObjectId) -> Option<&PointCloud> {
    solidcraft_engine::view::shown_point_clouds(session).find(|c| c.id == id)
}

/// Whether the card's brush paints: it is on and its cloud is shown.
pub(crate) fn active(app: &SolveApp) -> bool {
    app.tree.cloud_panel.as_ref().is_some_and(|p| p.brush.on && shown(&app.session, p.cloud).is_some())
}

/// The selection, while it still fits its cloud's samples.
pub(crate) fn selection(app: &SolveApp) -> Option<&SampleSelection> {
    app.tree.cloud_selection.as_ref().filter(|s| app.session.doc.point_clouds.iter().any(|c| s.fits(c)))
}

/// What hides a cloud in the view, cell by cell: the nearest face or cut face along the ray
/// through each screen cell's centre, found once per cell. A cell whose bodies are still being
/// indexed (with `feedback`) has no answer yet.
struct Covers<'a> {
    faces: crate::view_pick::FaceDepth<'a>,
    proj: &'a Proj,
    slack: f64,
    feedback: Option<&'a egui::Context>,
    cells: HashMap<(i32, i32), Option<Option<Cover>>>,
    waiting: bool,
}

impl<'a> Covers<'a> {
    fn new(app: &'a SolveApp, proj: &'a Proj, section: &'a [SectionPlane], feedback: Option<&'a egui::Context>) -> Self {
        let faces = crate::view_pick::FaceDepth::new(app, section);
        // A sample on a face (a scan of the very part) is not hidden by it, as for a pick.
        let slack = crate::viewport::scene_pick_slack(app);
        Covers { faces, proj, slack, feedback, cells: HashMap::new(), waiting: false }
    }

    fn cell_of(s: Pos2) -> (i32, i32) {
        ((s.x / CELL).floor() as i32, (s.y / CELL).floor() as i32)
    }

    /// What hides the cloud in `cell`: `None` when nothing does, or (with no answer yet) for now.
    fn at(&mut self, cell: (i32, i32)) -> Option<Cover> {
        let (faces, proj, slack, feedback) = (&self.faces, self.proj, self.slack, self.feedback);
        let found = *self.cells.entry(cell).or_insert_with(|| {
            let centre = Pos2::new((cell.0 as f32 + 0.5) * CELL, (cell.1 as f32 + 0.5) * CELL);
            let (o, d) = proj.ray(centre);
            faces.at(proj, centre, feedback).map(|t| t.map(|t| Cover { o, d, t: t + slack }))
        });
        if found.is_none() {
            self.waiting = true;
        }
        found.flatten()
    }
}

/// The samples a brush covers, or no answer yet while an index they need is being built.
enum Under {
    Samples(Vec<usize>),
    Waiting,
}

/// Whether cloud `c`'s pick index is still being built: then a large cloud is not scanned whole
/// on the window's thread, and the view asks to be drawn again shortly (with `feedback`).
fn cloud_index_pending(app: &SolveApp, c: &PointCloud, feedback: Option<&egui::Context>) -> bool {
    let pending = c.len() > crate::pick_index::CLOUD_AT_ONCE && app.viewport.cloud_pick_index.of(c.points.values()).is_none();
    if pending && let Some(ctx) = feedback {
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
    pending
}

/// The samples of shown cloud `id` a brush of `radius` points at `at` covers that the view
/// shows, ascending; `None` when the cloud is not shown. While the cloud's or a body's pick index
/// is being built there is no answer yet (with `feedback`, the view is drawn again to ask).
fn under(app: &SolveApp, proj: &Proj, id: ObjectId, at: Pos2, radius: f32, feedback: Option<&egui::Context>) -> Option<Under> {
    let raw = shown(&app.session, id)?;
    if cloud_index_pending(app, raw, feedback) {
        return Some(Under::Waiting);
    }
    let playing = |k: usize| app.tree.cloud_panel.as_ref().and_then(|p| p.playing(id, k));
    let cloud = crate::point_clouds::as_drawn(raw, playing);
    let index = app.viewport.cloud_pick_index.of(raw.points.values());
    let (o, d) = proj.ray(at);
    let (a, b) = crate::pick_index::reach(proj, at, radius);
    let (cell_a, cell_b) = crate::pick_index::reach(proj, at, CELL * 0.5);
    let section = crate::viewport::section_planes(app);
    let mut covers = Covers::new(app, proj, &section, feedback);
    let samples = samples_under_brush(
        &cloud,
        index.as_deref(),
        &BrushReach { o, d, a, b, cell_a, cell_b },
        &section,
        |world| proj.to_screen(world).filter(|s| within_radius(xy(*s), xy(at), f64::from(radius))).map(Covers::cell_of),
        |cell| covers.at(cell),
    );
    Some(if covers.waiting { Under::Waiting } else { Under::Samples(samples) })
}

/// One dab of the brush on cloud `id`: its samples under it added to the selection, or taken out.
/// A selection of another cloud, or of samples the cloud no longer has, is started again.
/// `Some(false)` while an index it needs is being built (nothing changed); `None` when the cloud
/// is not shown.
#[allow(clippy::too_many_arguments)]
fn dab(app: &mut SolveApp, proj: &Proj, id: ObjectId, at: Pos2, radius: f32, subtract: bool, feedback: Option<&egui::Context>) -> Option<bool> {
    let Under::Samples(samples) = under(app, proj, id, at, radius, feedback)? else { return Some(false) };
    let raw = shown(&app.session, id)?;
    let mut sel = app.tree.cloud_selection.take().filter(|s| s.fits(raw)).unwrap_or_else(|| SampleSelection::new(raw));
    if subtract {
        sel.subtract(samples);
    } else {
        sel.add(samples);
    }
    app.tree.cloud_selection = Some(sel);
    Some(true)
}

/// Dabs from `from` (the stroke's last place) to `to`, half a radius apart so a quick drag leaves
/// no gaps; one at `to` for a stroke's first. Only the part within a radius of the view is
/// painted, so a drag far outside it neither spreads its dabs thin nor wastes them. False when a
/// dab waits for an index: the dabs before it are done, and painting the same way again later
/// repeats them harmlessly.
#[allow(clippy::too_many_arguments)]
fn paint_to(
    app: &mut SolveApp,
    proj: &Proj,
    id: ObjectId,
    from: Option<Pos2>,
    to: Pos2,
    radius: f32,
    subtract: bool,
    feedback: Option<&egui::Context>,
) -> bool {
    let view = proj.rect.expand(radius);
    let dabs = match from {
        Some(f) => match clip_segment(xy(f), xy(to), xy(view.min), xy(view.max)) {
            // Entering the view: a dab where the drag comes in, then on along it.
            Some((a, b)) => {
                let mut dabs = if a == xy(f) { Vec::new() } else { vec![a] };
                dabs.extend(steps_along(a, b, f64::from(radius * 0.5).max(1.0), MAX_DABS));
                dabs
            }
            None => Vec::new(),
        },
        None => [xy(to)].into_iter().filter(|_| view.contains(to)).collect(),
    };
    dabs.into_iter().all(|[x, y]| dab(app, proj, id, Pos2::new(x as f32, y as f32), radius, subtract, feedback) != Some(false))
}

/// Paint the strokes that waited, in order; what still waits for an index, if anything.
#[allow(clippy::too_many_arguments)]
fn paint_waiting(
    app: &mut SolveApp,
    proj: &Proj,
    id: ObjectId,
    mut waiting: Waiting,
    radius: f32,
    subtract: bool,
    feedback: Option<&egui::Context>,
) -> Option<Waiting> {
    while let Some(&(to, joined)) = waiting.steps.front() {
        if !paint_to(app, proj, id, waiting.last.filter(|_| joined), to, radius, subtract, feedback) {
            return Some(waiting);
        }
        waiting.last = Some(to);
        waiting.steps.pop_front();
    }
    None
}

/// The viewport's pointer while the brush is on: a press over the view starts a stroke, a drag
/// paints, the release ends it. Navigating, or a view gone out of focus, ends it too. A part of a
/// stroke that waits for an index to be built is kept, every place it went in order, and painted
/// once the index is (the release doesn't drop it). With [`MAX_WAITING`] places waiting the stroke
/// stops where its queue did, and the pointer shows the brush takes none until they are painted.
pub(crate) fn input(app: &mut SolveApp, ui: &egui::Ui, proj: &Proj, inside: bool, navigating: bool) {
    let Some(p) = app.tree.cloud_panel.as_mut().filter(|p| p.brush.on) else { return };
    let (id, radius, subtract, mut painting, mut waiting) = (p.cloud, p.brush.radius, p.brush.subtract, p.brush.painting, p.brush.waiting.take());
    let feedback = Some(ui.ctx());
    if navigating || !ui.input(|i| i.focused) {
        (painting, waiting) = (None, None);
    } else {
        waiting = waiting.and_then(|w| paint_waiting(app, proj, id, w, radius, subtract, feedback));
        for event in ui.input(|i| i.events.clone()) {
            // The place to paint next, and the one it is joined to: a press starts a stroke.
            let (at, from) = match event {
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. }
                    if inside && proj.rect.contains(pos) && !crate::shell::covered(app, pos) =>
                {
                    (pos, None)
                }
                Event::PointerMoved(pos) if painting.is_some() => (pos, painting),
                Event::PointerButton { button: PointerButton::Primary, pressed: false, .. } | Event::PointerGone => {
                    painting = None;
                    continue;
                }
                _ => continue,
            };
            match Waiting::then(waiting.take(), from, at, from.is_some()) {
                Ok(w) => {
                    waiting = paint_waiting(app, proj, id, w, radius, subtract, feedback);
                    painting = Some(at);
                }
                // Full: the stroke stops before `at`, which is not painted.
                Err(w) => (waiting, painting) = (Some(w), None),
            }
        }
        if inside {
            let full = waiting.as_ref().is_some_and(Waiting::full);
            ui.ctx().set_cursor_icon(if full { egui::CursorIcon::NotAllowed } else { egui::CursorIcon::Crosshair });
        }
    }
    if let Some(p) = app.tree.cloud_panel.as_mut() {
        (p.brush.painting, p.brush.waiting) = (painting, waiting);
    }
}

/// The places in the view of the selected samples the view shows, by the brush's own rules: those
/// the cloud's filters (as drawn) and the section keep, at the front of the scan in their screen
/// cell and not hidden by a body or cut face, at most [`MAX_HIGHLIGHT`] of them. `None` while an
/// index they need is being built.
fn visible_selected(app: &SolveApp, proj: &Proj, sel: &SampleSelection, raw: &PointCloud, feedback: &egui::Context) -> Option<Vec<Pos2>> {
    if cloud_index_pending(app, raw, Some(feedback)) {
        return None;
    }
    let playing = |k: usize| app.tree.cloud_panel.as_ref().and_then(|p| p.playing(raw.id, k));
    let cloud = crate::point_clouds::as_drawn(raw, playing);
    let filter = cloud.point_filter();
    let section = crate::viewport::section_planes(app);
    let index = app.viewport.cloud_pick_index.of(raw.points.values());
    let mut covers = Covers::new(app, proj, &section, Some(feedback));
    // The selected samples in the view, by the screen cell they lie in.
    let stride = sel.count().div_ceil(MAX_HIGHLIGHT).max(1);
    let mut cells: HashMap<(i32, i32), Vec<(usize, Pos2)>> = HashMap::new();
    for i in sel.indices().step_by(stride) {
        let Some(world) = cloud.world_point(i) else { continue };
        if !filter.keeps(i, world) || !section_keeps(&section, world) {
            continue;
        }
        if let Some(q) = proj.to_screen(world).filter(|q| proj.rect.contains(*q)) {
            cells.entry(Covers::cell_of(q)).or_default().push((i, q));
        }
    }
    // Each cell's samples the view shows, as a brush over just that cell takes them.
    let mut dots = Vec::new();
    for (cell, chosen) in cells {
        let centre = Pos2::new((cell.0 as f32 + 0.5) * CELL, (cell.1 as f32 + 0.5) * CELL);
        let (o, d) = proj.ray(centre);
        // Out to the cell's corners; its front band as the brush's.
        let (a, b) = crate::pick_index::reach(proj, centre, CELL * 0.75);
        let (cell_a, cell_b) = crate::pick_index::reach(proj, centre, CELL * 0.5);
        let shows = samples_under_brush(
            &cloud,
            index.as_deref(),
            &BrushReach { o, d, a, b, cell_a, cell_b },
            &section,
            |world| proj.to_screen(world).map(Covers::cell_of).filter(|c| *c == cell),
            |c| covers.at(c),
        );
        dots.extend(chosen.into_iter().filter(|(i, _)| shows.binary_search(i).is_ok()).map(|(_, q)| q));
    }
    (!covers.waiting).then_some(dots)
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
        let eligible = Eligible::of(app, proj, c);
        let (cloud, edits, count) = (sel.cloud(), sel.edits(), sel.count());
        let fresh =
            HIGHLIGHT.with_borrow(|h| h.as_ref().is_some_and(|h| h.eligible == eligible && (h.cloud, h.edits, h.count) == (cloud, edits, count)));
        if !fresh {
            let dots = visible_selected(app, proj, sel, c, painter.ctx());
            HIGHLIGHT.with_borrow_mut(|h| *h = dots.map(|dots| Highlight { eligible, cloud, edits, count, dots }));
        }
        let r = dot(c) + 0.5;
        HIGHLIGHT.with_borrow(|h| {
            if let Some(h) = h {
                painter.extend(h.dots.iter().map(|q| egui::Shape::circle_filled(*q, r, t.sel_edge)));
            }
        });
    }
    let Some(p) = app.tree.cloud_panel.as_ref().filter(|p| p.brush.on) else { return };
    let (id, radius, subtract) = (p.cloud, p.brush.radius, p.brush.subtract);
    let Some(at) = hover.filter(|h| proj.rect.contains(*h) && !crate::shell::covered(app, *h)) else { return };
    let Some(c) = shown(&app.session, id) else { return };
    let eligible = Eligible::of(app, proj, c);
    let fresh = p.brush.preview.as_ref().is_some_and(|v| v.eligible == eligible && v.at == at && v.radius == radius);
    if !fresh {
        // No answer yet (an index being built): no preview, rather than one that goes stale.
        let preview = match under(app, proj, id, at, radius, Some(painter.ctx())) {
            Some(Under::Samples(samples)) => Some(Preview { eligible, at, radius, samples }),
            Some(Under::Waiting) | None => None,
        };
        if let Some(p) = app.tree.cloud_panel.as_mut() {
            p.brush.preview = preview;
        }
    }
    let Some(c) = shown(&app.session, id) else { return };
    let r = dot(c) + 1.5;
    let ink = if subtract { t.hover_edge } else { t.sel_edge_rim };
    if let Some(preview) = app.tree.cloud_panel.as_ref().and_then(|p| p.brush.preview.as_ref()) {
        let stride = preview.samples.len().div_ceil(MAX_MARKERS).max(1);
        let shapes: Vec<egui::Shape> = preview
            .samples
            .iter()
            .step_by(stride)
            .filter_map(|i| proj.to_screen(c.world_point(*i)?))
            .map(|q| egui::Shape::circle_stroke(q, r, Stroke::new(1.0, ink)))
            .collect();
        painter.extend(shapes);
    }
    painter.circle_stroke(at, radius, Stroke::new(2.0, t.hover_edge_halo));
    painter.circle_stroke(at, radius, Stroke::new(1.0, ink));
}

/// `ui.cloudSelection {action?, …}`: the sample selection.
///
/// - `status` (the default): `cloud`, `count`, `sample_count` and the card's brush (with
///   `waiting`, the places of its strokes still waiting for an index).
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
            |p| json!({"cloud": p.cloud, "on": p.brush.on, "radius": p.brush.radius, "mode": if p.brush.subtract { "subtract" } else { "add" }, "waiting": p.brush.waiting.as_ref().map_or(0, |w| w.steps.len())}),
        );
    match selection(app) {
        Some(s) => json!({"cloud": s.cloud(), "count": s.count(), "sample_count": s.sample_count(), "brush": brush}),
        None => json!({"cloud": null, "count": 0, "sample_count": 0, "brush": brush}),
    }
}

fn stroke(app: &mut SolveApp, p: &Value) -> Result<(), String> {
    let id = p.get("cloud").and_then(ObjectId::from_json).ok_or("ui.cloudSelection: a stroke needs `cloud`, a point cloud's id")?;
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
    if points.iter().any(|q| !rect.contains(*q)) {
        return Err("ui.cloudSelection: every pixel of a stroke must lie in the view".to_string());
    }
    if shown(&app.session, id).is_some_and(|c| cloud_index_pending(app, c, None)) {
        return Err(format!("ui.cloudSelection: point cloud {id} is still being indexed; stroke again shortly"));
    }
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

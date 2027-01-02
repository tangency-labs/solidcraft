//! Explicit assembly Move: only the selected part's allowed joint axes are shown. Distances
//! and angles are relative to the current drag, and each drag is one cancellable undo step.
use cad_geom::det::DetMath;
use cad_values::Vec3;
use solidcraft_engine::geom::prelude::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use egui::{Pos2, Shape, Stroke, vec2};
use serde_json::json;
use solidcraft_engine::{
    DragPreview, Sel,
    doc::{Document, Mat, ModelState, apply_point, joints, mat_inverse, mat_mul},
};

use crate::{
    SolveApp,
    ui_kit::{Container, Surface},
    viewport::Proj,
};
use solidcraft_theme::Tokens;

#[derive(Clone, Debug)]
pub(crate) struct Mode {
    occurrence: u64,
    /// The placement picked, when `occurrence` is inside a linked subassembly: the occurrences
    /// from the top of the assembly down to it. Every occurrence of the subassembly has that
    /// occurrence, each its own copy of it. Empty for any other occurrence: its handles are on
    /// its first placement, as they were before links kept components.
    path: Vec<u64>,
    axes: Vec<joints::MotionAxis>,
    drag: Option<Drag>,
    local_anchor: Vec3,
    doc: Arc<Document>,
}

#[derive(Clone, Debug)]
struct Drag {
    axis: joints::MotionAxis,
    initial: f64,
    turn: Option<joints::Reach>,
    world: Mat,
    last_world: Mat,
    /// Where the part stands in the frame being painted ([`painted`]).
    painted_world: Mat,
    start: f64,
    last: f64,
    raw: f64,
    snapped: f64,
    anchor_raw: f64,
    anchor_value: f64,
    fine: bool,
    actual: f64,
    frames: Frames,
}

#[derive(Clone, Debug)]
enum Frames {
    /// Each frame is solved on the drag's own copy of the design and shown via GPU motions; the
    /// release applies the last pose as one `joint.drive` or planar `joint.reach`.
    Shown(Box<Shown>),
    /// Each frame runs the drive/reach directly on the live design (e.g. with contact sets on).
    /// `step`: the drag's undo step once a frame put it on top of the history, as the history's
    /// length then and the design the step goes back to. The length tells it from an earlier step
    /// that goes back to the same design: hiding or showing something leaves the design as it was.
    Applied { step: Option<(usize, Arc<Document>)>, checkpoint: Option<u64>, history: u64 },
}

#[derive(Clone, Debug)]
struct Shown {
    design: Arc<Document>,
    world: Arc<ModelState>,
    pending: BTreeMap<u64, Mat>,
    pose: Document,
    last_value: Option<f64>,
    last_turn: Option<joints::Reach>,
    carry: joints::FrameCarry,
}

fn on_the_design(app: &SolveApp, coupled_turn: bool) -> bool {
    let s = &app.session;
    s.doc.assembly.contact_enabled
        || !s.pending_moves.is_empty()
        || (s.active_component != 0 && s.active_occurrence_path.is_some())
        // A planar preview can change linked/loop joints too. As in joint_drag, use live
        // frames if the release cannot carry their starting values in `from`.
        || (coupled_turn
            && s.doc.assembly.joints.iter().filter(|j| !j.kind.dofs().is_empty()).count() > solidcraft_engine::cmd::MAX_REACH_JOINTS)
}

pub(crate) fn began_on(app: &SolveApp) -> Option<(&Arc<Document>, &Arc<ModelState>, &BTreeMap<u64, Mat>)> {
    match &app.viewport.joint_handles.as_ref()?.drag.as_ref()?.frames {
        Frames::Shown(sh) => Some((&sh.design, &sh.world, &sh.pending)),
        Frames::Applied { .. } => None,
    }
}

fn moves(design: &Document, pose: &Document) -> BTreeMap<u64, Mat> {
    let mine: BTreeMap<u64, &Mat> = design.occurrences.iter().map(|o| (o.id, &o.transform)).collect();
    pose.occurrences.iter().filter(|o| mine.get(&o.id).is_some_and(|m| **m != o.transform)).map(|o| (o.id, o.transform)).collect()
}

pub(crate) fn selected_occurrence(app: &SolveApp) -> Option<u64> {
    let mut selected = None;
    for item in &app.session.selection {
        let occurrence = match item {
            Sel::Occurrence { path } => *path.last()?,
            Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => {
                crate::dialogs_assembly::occurrence_of_body(&app.session, body)?
            }
            Sel::Body { name } => crate::dialogs_assembly::occurrence_of_body(&app.session, name)?,
            _ => return None,
        };
        if occurrence == 0 || selected.is_some_and(|s| s != occurrence) {
            return None;
        }
        selected = Some(occurrence);
    }
    selected
}

pub(crate) fn selected_path(app: &SolveApp) -> Option<Vec<u64>> {
    match app.session.selection.first()? {
        Sel::Occurrence { path } => Some(path.clone()),
        item => {
            let body = match item {
                Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => body,
                Sel::Body { name } => name,
                _ => return None,
            };
            app.session
                .doc
                .body_frames_with_source(&app.session.model.state())
                .into_iter()
                .find(|(world, ..)| world == body)
                .map(|(_, _, _, path, _)| path)
        }
    }
}

/// Where the world shows occurrence `occurrence`: at the placement `path` when one is given,
/// else at its first.
fn placed_world(doc: &solidcraft_engine::doc::Document, occurrence: u64, path: &[u64]) -> solidcraft_engine::doc::Mat {
    let at_path = if path.is_empty() { None } else { doc.path_placement(path).map(|(_, world)| world) };
    at_path.unwrap_or_else(|| joints::occurrence_world(doc, occurrence))
}

/// The placement the handles are for ([`Mode::path`]), from the selection: the path picked, for
/// an occurrence inside a linked subassembly, where the joints of the occurrence picked move
/// its own copy alone. Empty for any other occurrence, wherever it was picked.
fn picked_path(app: &SolveApp, occurrence: u64) -> Vec<u64> {
    if app.session.doc.link_keeping_occurrence(occurrence).is_none() {
        return Vec::new();
    }
    selected_path(app).filter(|path| path.len() > 1 && path.last() == Some(&occurrence)).unwrap_or_default()
}

/// Shows the handles for `occurrence`, closing an open panel: the Move/Copy panel's Joint
/// Handles button, and Move on a part Move/Copy can't place ([`start`]). Picking a face alone
/// never does. False when it has no axis to move along, or a sketch or a running feature is in
/// the way.
pub(crate) fn begin(app: &mut SolveApp, occurrence: u64) -> bool {
    close(app);
    if app.session.active_sketch.is_some() || app.applying.is_some() {
        return false;
    }
    let path = picked_path(app, occurrence);
    let world = placed_world(&app.session.doc, occurrence, &path);
    let anchor = app
        .session
        .selection
        .iter()
        .find_map(|s| match s {
            Sel::Face { point, .. } | Sel::Edge { point, .. } | Sel::Vertex { point, .. } => Some(*point),
            _ => None,
        })
        .unwrap_or_else(|| apply_point(&world, Vec3::ZERO));
    let Some(inverse) = mat_inverse(&world) else { return false };
    let mut mode = Mode { occurrence, path, axes: Vec::new(), drag: None, local_anchor: apply_point(&inverse, anchor), doc: app.session.doc.clone() };
    mode.refresh(app);
    if mode.axes.is_empty() {
        return false;
    }
    crate::dialogs::cancel(app);
    app.tool = None;
    app.viewport.nav = None;
    app.viewport.primary_nav = None;
    app.home.open = false;
    app.viewport.joint_handles = Some(mode);
    true
}

impl Mode {
    /// Update the joint axes and anchor for the selected placement.
    fn refresh(&mut self, app: &SolveApp) {
        self.axes = joints::motion_axes(&app.session.doc, &app.session.model.state(), self.occurrence, &self.path);
        let anchor = apply_point(&placed_world(&app.session.doc, self.occurrence, &self.path), self.local_anchor);
        // A planar ring stays on the moving frame; other rings retain the true hinge axis.
        // All rings keep the selected face's depth.
        for a in &mut self.axes {
            if let Some(pivot) = a.planar_pivot {
                a.origin = pivot;
            }
            a.origin += a.axis * (anchor - a.origin).dot(a.axis);
        }
        self.doc = app.session.doc.clone();
    }
}

/// A new selection or changed constraints must not leave handles for a stale part or pose.
pub(crate) fn sync(app: &mut SolveApp) {
    // The Move/Copy panel's Joint Handles button, pressed while the panel drew: the panel goes
    // and the handles open for its part, for this move only.
    if let Some((path, picks)) = crate::dialogs_move::take_handles_request(app)
        && let Some(&occurrence) = path.last()
    {
        // The handles are for what is selected: the panel's own picks, or the part itself.
        app.session.selection = picks;
        if selected_occurrence(app) != Some(occurrence) {
            app.session.selection = vec![Sel::Occurrence { path }];
        }
        if !begin(app, occurrence) {
            let blocked = Blocked::of(app, occurrence);
            app.set_status(blocked.reason(app), false);
            app.menu.joint_move_warning = Some(blocked);
        }
    }
    let Some(mut mode) = app.viewport.joint_handles.take() else { return };
    if mode.drag.is_none() {
        if selected_occurrence(app) != Some(mode.occurrence) {
            return;
        }
        // The same occurrence picked in another occurrence of its linked subassembly is another
        // part to move: the handles of the copy picked before must not go on standing for it.
        if !mode.path.is_empty() && picked_path(app, mode.occurrence) != mode.path {
            return;
        }
        if !Arc::ptr_eq(&mode.doc, &app.session.doc) {
            mode.refresh(app);
        }
        if mode.axes.is_empty() {
            return;
        }
    }
    app.viewport.joint_handles = Some(mode);
}

pub(crate) fn start(app: &mut SolveApp) {
    let Some(occurrence) = selected_occurrence(app) else {
        app.set_status(tr!(app, "joint_move.select").to_string(), false);
        return;
    };
    // Move opens the Move/Copy panel, on a jointed part too: the panel keeps it on its joint and
    // offers the handles (its Joint Handles button).
    if let Some(path) = selected_path(app)
        && let Some(item) = crate::context_menu::items(app, &crate::context_menu::Target::Occurrence { path })
            .into_iter()
            .find(|i| i.id == "ui.moveOccurrence" && i.enabled)
    {
        let picks = app.session.selection.clone();
        crate::context_menu::run_item(app, &item, Pos2::ZERO);
        if let Some(d) = app.dialog.as_mut().filter(|d| matches!(d.kind, crate::dialogs::Kind::Move { .. })) {
            crate::dialogs_move::remember_pick(d, &picks);
        }
    } else if begin(app, occurrence) {
        // Move/Copy can't place this part, but its joints move it: a part of a flexible linked
        // subassembly sits where the subassembly's design has it, and only the handles move the
        // copy picked.
    } else {
        let blocked = Blocked::of(app, occurrence);
        app.set_status(blocked.reason(app), false);
        app.menu.joint_move_warning = Some(blocked);
    }
}

/// Why Move found no axis to show for a part, kept for the warning until it is acknowledged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Blocked {
    pub(crate) part: String,
    /// Names of this part's joints the solver reports as conflicting (it can't close their
    /// loop). Empty when the part simply has no free joint value.
    pub(crate) conflicts: Vec<String>,
}

impl Blocked {
    /// A conflicting joint also leaves no axis, but "no movable joint axis" would send the user
    /// to the joint types and limits instead of to the joint that disagrees (#10331). Only
    /// joints on this part count: a conflict elsewhere in the design is not why it is blocked.
    fn of(app: &SolveApp, occurrence: u64) -> Self {
        let doc = &app.session.doc;
        let part = doc.occurrences.iter().find(|o| o.id == occurrence).map(|o| o.name.clone()).unwrap_or_default();
        let on_part: BTreeSet<u64> = doc
            .assembly
            .joints
            .iter()
            .filter(|j| !j.suppressed && (j.a.occurrence == occurrence || j.b.occurrence == occurrence))
            .map(|j| j.id)
            .collect();
        let mut conflicts = Vec::new();
        if !on_part.is_empty() {
            let solution = joints::solve_holding_with_analysis(doc, &app.session.model.state(), &joints::Held::new(), joints::Analysis::Placement);
            for (id, name, _) in solution.conflicts {
                if on_part.contains(&id) && !conflicts.contains(&name) {
                    conflicts.push(name);
                }
            }
        }
        Self { part, conflicts }
    }

    fn reason(&self, app: &SolveApp) -> String {
        if self.conflicts.is_empty() {
            tr!(app, "joint_move.fixed").to_string()
        } else {
            tr!("joint_move.conflict", joint = &self.conflicts.join(", "))
        }
    }
}

/// A blocked Move is a persistent warning, acknowledged with OK, Enter, Escape or Close.
/// It never changes the joint type, grounding, limits or the selected geometry.
pub(crate) fn show_warning(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(blocked) = app.menu.joint_move_warning.clone() else { return };
    let reason = blocked.reason(app);
    let hint = if blocked.conflicts.is_empty() { "joint_move.blocked_hint" } else { "joint_move.conflict_hint" };
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        app.menu.joint_move_warning = None;
        return;
    }
    let (closed, action) =
        crate::ui_kit::Confirm::new(egui::Id::unique("sc_joint_move_blocked"), "status_warning", tr!(app, "joint_move.blocked_title"))
            .tone(crate::ui_kit::Tone::Warning)
            .actions(tr!(app, "ui.heading_ok"), "", None)
            .show(ctx, true, |ui| {
                if !blocked.part.is_empty() {
                    crate::ui_kit::text(ui, &blocked.part, crate::ui_kit::Text::Report("part", false));
                }
                crate::ui_kit::text(ui, &reason, crate::ui_kit::Text::Report("reason", false));
                crate::ui_kit::text(ui, app.tr_by_id(hint), crate::ui_kit::Text::Hint("remedy"));
            });
    app.viewport.dialog_rect = crate::scenario::rect_of("dialog:window");
    if closed || action != crate::ui_kit::Action::None {
        app.menu.joint_move_warning = None;
    }
}

pub(crate) fn visible(app: &SolveApp) -> bool {
    app.viewport.joint_handles.is_some()
        && app.dialog.is_none()
        && app.tool.is_none()
        && app.session.active_sketch.is_none()
        && app.applying.is_none()
        // Its axes stand where the design has the part, not where a release computing shows it.
        && app.released.is_none()
        && !app.home.open
}

pub(crate) fn active(app: &SolveApp) -> bool {
    app.viewport.joint_handles.as_ref().is_some_and(|m| m.drag.is_some())
}

/// The view has painted the frame's model: the part stands where the drag's last frame put it,
/// and the dragged handle is drawn there, however far the pointer takes the part after it.
pub(crate) fn painted(app: &mut SolveApp) {
    if let Some(d) = app.viewport.joint_handles.as_mut().and_then(|m| m.drag.as_mut()) {
        d.painted_world = d.last_world;
    }
}

pub(crate) fn close(app: &mut SolveApp) {
    end_drag(app);
    app.viewport.joint_handles = None;
    app.menu.joint_move_warning = None;
}

/// An accepted Undo or Redo ends ownership even if it returns to the same undo step.
fn owns_applied_history(app: &SolveApp, step: &Option<(usize, Arc<Document>)>, history: u64) -> bool {
    app.session.history_traversals() == history
        && step.as_ref().is_none_or(|(len, doc)| app.session.undo.len() == *len && app.session.undo.last().is_some_and(|s| Arc::ptr_eq(&s.doc, doc)))
}

pub(crate) fn cancel(app: &mut SolveApp) -> bool {
    if app.menu.joint_move_warning.take().is_some() {
        return true;
    }
    let Some(mut mode) = app.viewport.joint_handles.take() else { return false };
    if let Some(d) = mode.drag.take() {
        app.session.drag_preview = None;
        app.viewport.joint_motions = None;
        match d.frames {
            Frames::Shown(_) => crate::weld_drag::cancel(app),
            Frames::Applied { step, checkpoint, history } => {
                let owns_step = step.is_some() && owns_applied_history(app, &step, history);
                if let Some(checkpoint) = checkpoint {
                    let _ = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint":checkpoint,"forget":!owns_step}));
                } else if owns_step {
                    let _ = app.run("edit.undo", json!({}));
                }
            }
        }
        mode.refresh(app);
        app.viewport.joint_handles = Some(mode);
    }
    true
}

fn basis(axis: Vec3) -> Option<(Vec3, Vec3)> {
    let u = axis.any_perp().normalized()?;
    Some((u, axis.cross(u)))
}

fn mm_per_px(proj: &Proj, origin: Vec3) -> Option<f64> {
    let c = proj.to_screen(origin)?;
    // A camera-right step keeps the same depth, even off-centre in perspective.
    let (right, _, _) = proj.cam.basis();
    let pixels = f64::from(c.distance(proj.to_screen(origin + right)?));
    (pixels.is_finite() && pixels > 1e-8).then_some(1.0 / pixels)
}

const HANDLE_RADIUS_POINTS: f64 = 128.0;

fn radius(proj: &Proj, a: &joints::MotionAxis) -> Option<f64> {
    let scale = mm_per_px(proj, a.origin)?;
    Some(scale * HANDLE_RADIUS_POINTS)
}

fn arc(proj: &Proj, a: &joints::MotionAxis, radius: f64, start: f64, sweep: f64) -> Vec<Pos2> {
    let Some((u, v)) = basis(a.axis) else { return Vec::new() };
    (0..=72)
        .filter_map(|i| {
            let th = (start + f64::from(i) * sweep / 72.0).to_radians();
            proj.to_screen(a.origin + (u * th.det_cos() + v * th.det_sin()) * radius)
        })
        .collect()
}

const SHAFT_WIDTH: f32 = 10.0;

/// The same geometry paints and picks the whole arrow, including its broad shoulders.
struct Arrow {
    shaft: Vec<Pos2>,
    head: [Pos2; 3],
}

impl Arrow {
    fn new(shaft: Vec<Pos2>) -> Option<Self> {
        let base = *shaft.last()?;
        let previous = *shaft.get(shaft.len().checked_sub(2)?)?;
        let length: f32 = shaft.windows(2).map(|w| w[0].distance(w[1])).sum();
        let tangent = base - previous;
        if !length.is_finite() || length < 6.0 || tangent.length() < 1e-3 {
            return None;
        }
        let direction = tangent.normalized();
        let normal = vec2(-direction.y, direction.x);
        // Use the complete shaft length, never a short tessellation segment of the arc.
        let head = 32.0_f32.min(length * 0.6);
        Some(Self { shaft, head: [base + direction * head, base + normal * head * 0.58, base - normal * head * 0.58] })
    }

    fn distance(&self, p: Pos2) -> f32 {
        let [a, b, c] = self.head;
        let cross = |u: egui::Vec2, v: egui::Vec2| u.x * v.y - u.y * v.x;
        let sides = [cross(b - a, p - a), cross(c - b, p - b), cross(a - c, p - c)];
        if sides.iter().all(|s| *s >= 0.0) || sides.iter().all(|s| *s <= 0.0) {
            return 0.0;
        }
        self.shaft
            .windows(2)
            .map(|w| segment_distance(p, w[0], w[1]))
            .chain([[a, b], [b, c], [c, a]].map(|w| segment_distance(p, w[0], w[1])))
            .fold(f32::INFINITY, f32::min)
    }

    fn paint(&self, painter: &egui::Painter, color: egui::Color32) {
        let outline = Tokens::view().icons.marker_halo;
        painter.add(Shape::line(self.shaft.clone(), Stroke::new(SHAFT_WIDTH + 4.0, outline)));
        painter.add(Shape::line(self.shaft.clone(), Stroke::new(SHAFT_WIDTH, color)));
        painter.add(Shape::convex_polygon(self.head.to_vec(), color, Stroke::NONE));
        let [tip, left, right] = self.head;
        painter.add(Shape::line(vec![left, tip, right], Stroke::new(2.0, outline)));
        // Outline the shoulders without drawing a seam across the head/shaft join.
        let base = left + (right - left) * 0.5;
        let normal = (left - base).normalized();
        painter.line_segment([left, base + normal * SHAFT_WIDTH * 0.5], Stroke::new(2.0, outline));
        painter.line_segment([right, base - normal * SHAFT_WIDTH * 0.5], Stroke::new(2.0, outline));
    }
}

fn arrows(proj: &Proj, a: &joints::MotionAxis, radius: f64) -> Vec<Arrow> {
    if a.angular {
        // Two separate tangent arrows, with opposing tips as in the approved design.
        [204.0, 384.0].into_iter().filter_map(|start| Arrow::new(arc(proj, a, radius, start, -136.0))).collect()
    } else {
        let Some(center) = proj.to_screen(a.origin) else { return Vec::new() };
        [-1.0, 1.0].into_iter().filter_map(|sign| Arrow::new(vec![center, proj.to_screen(a.origin + a.axis * radius * 1.3 * sign)?])).collect()
    }
}

fn segment_distance(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let d = b - a;
    let t = ((p - a).dot(d) / d.length_sq().max(1e-6)).clamp(0.0, 1.0);
    p.distance(a + d * t)
}

fn hit(app: &SolveApp, proj: &Proj, p: Pos2) -> Option<joints::MotionAxis> {
    if !visible(app) {
        return None;
    }
    app.viewport
        .joint_handles
        .as_ref()?
        .axes
        .iter()
        .rev()
        .filter_map(|a| {
            let r = radius(proj, a)?;
            let distance = arrows(proj, a, r).iter().map(|arrow| arrow.distance(p)).fold(f32::INFINITY, f32::min);
            (distance < 12.0).then_some((distance, a))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, a)| a.clone())
}

pub(crate) fn owns_pointer(app: &SolveApp, proj: &Proj, p: Pos2) -> bool {
    active(app) || hit(app, proj, p).is_some()
}

fn along(proj: &Proj, p: Pos2, a: &joints::MotionAxis) -> Option<f64> {
    let (o, d) = proj.ray(p);
    let w = a.origin - o;
    let b = a.axis.dot(d);
    let den = 1.0 - b * b;
    (den.abs() > 1e-6).then_some((b * d.dot(w) - a.axis.dot(w)) / den)
}

fn polar(proj: &Proj, p: Pos2, a: &joints::MotionAxis) -> Option<(f64, f64)> {
    let (o, d) = proj.ray(p);
    let den = a.axis.dot(d);
    if den.abs() < 1e-5 {
        return None;
    }
    let q = o + d * ((a.origin - o).dot(a.axis) / den) - a.origin;
    let (u, v) = basis(a.axis)?;
    // Ignore the singular centre rather than making an arbitrary half turn through it.
    if q.len() < mm_per_px(proj, a.origin)? * 6.0 {
        return None;
    }
    Some((q.dot(v).det_atan2(q.dot(u)), q.len()))
}

/// Starts a drag when `p` is on a handle: keeps the joint's value, where the part stands and
/// where on the handle the pointer took hold, with a checkpoint for `cancel` to go back to.
/// False when no drag starts.
pub(crate) fn start_drag(app: &mut SolveApp, proj: &Proj, p: Pos2) -> bool {
    let Some(axis) = hit(app, proj, p) else { return false };
    let initial = joints::joint_values(&app.session.doc.active_assembly().assembly).get(&axis.joint).and_then(|q| q.get(axis.index)).copied();
    let Some(initial) = initial else { return false };
    let start = if axis.angular { polar(proj, p, &axis).map(|q| q.0) } else { along(proj, p, &axis) };
    let Some(start) = start else { return false };
    let can_show = app.session.pending_moves.is_empty() && crate::weld_drag::none(app);
    let begin = crate::weld_drag::begin(app, "joint.drive", can_show);
    if begin == crate::weld_drag::Begin::Refused {
        return true;
    }
    let frames = if on_the_design(app, axis.planar_pivot.is_some()) && begin != crate::weld_drag::Begin::Shown {
        let checkpoint = app.session.execute("edit.checkpoint", &json!({})).ok().and_then(|v| v["checkpoint"].as_u64());
        Frames::Applied { step: None, checkpoint, history: app.session.history_traversals() }
    } else {
        let s = &app.session;
        Frames::Shown(Box::new(Shown {
            design: s.doc.clone(),
            world: crate::open_meshing::session_world(s),
            pending: s.pending_moves.clone(),
            pose: (*s.doc).clone(),
            last_value: None,
            last_turn: None,
            carry: joints::FrameCarry::default(),
        }))
    };
    app.viewport.hover = None;
    let Some(mode) = app.viewport.joint_handles.as_mut() else { return false };
    let world = placed_world(&app.session.doc, mode.occurrence, &mode.path);
    let turn = axis.planar_pivot.and_then(|_| {
        let inverse = mat_inverse(&world)?;
        let (direction, _) = basis(axis.axis)?;
        Some(joints::Reach {
            occurrence: mode.occurrence,
            path: mode.path.clone(),
            point: apply_point(&inverse, axis.origin),
            to: axis.origin,
            axis: Some((solidcraft_engine::doc::apply_vector(&inverse, direction), direction)),
            joints: Some(BTreeSet::from([axis.joint])),
            scope: joints::ReachScope::Chain,
        })
    });
    mode.drag = Some(Drag {
        axis,
        turn,
        initial,
        world,
        last_world: world,
        painted_world: world,
        start,
        last: start,
        raw: 0.0,
        snapped: 0.0,
        anchor_raw: 0.0,
        anchor_value: 0.0,
        fine: false,
        actual: 0.0,
        frames,
    });
    true
}

fn wrapped(angle: f64) -> f64 {
    (angle + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI
}

impl Drag {
    fn rotate(&mut self, angle: f64, distance: f64, radius: f64, coarse: f64, fine: f64) -> f64 {
        self.raw += wrapped(angle - self.last);
        self.last = angle;
        // Hysteresis prevents flicker at the 2-radius boundary. Rebase at a switch, so
        // moving radially changes precision without moving the part or losing its pose.
        let next = if self.fine { distance > radius * 1.85 } else { distance > radius * 2.15 };
        if next != self.fine {
            self.fine = next;
            self.anchor_raw = self.raw;
            self.anchor_value = self.actual;
            self.snapped = self.actual;
        }
        let step = if self.fine { fine } else { coarse }.to_radians();
        self.snapped = self.anchor_value + ((self.raw - self.anchor_raw) / step).round() * step;
        self.snapped
    }
}

/// Apply either a scalar drive or a coupled planar turn with the same cancellable undo step.
/// It runs with `frame`: the engine leaves what reads named joint values as it was until the
/// release, and only the drag's first frame adds an undo step.
fn apply_frame(app: &mut SolveApp, step: &mut Option<(usize, Arc<Document>)>, command: &str, mut params: serde_json::Value) {
    params["frame"] = json!(true);
    let own = if step.is_some() { app.session.undo.pop() } else { None };
    let before = app.session.doc.clone();
    let reply = app.run_now(command, params);
    // A frame pushed a step when the one on top goes back to the design before it.
    let pushed = reply.is_ok() && !Arc::ptr_eq(&before, &app.session.doc) && app.session.undo.last().is_some_and(|s| Arc::ptr_eq(&s.doc, &before));
    if let Some(own_step) = own {
        if pushed {
            app.session.undo.pop();
        }
        app.session.undo.push(own_step);
    } else if pushed {
        let undo = &app.session.undo;
        *step = undo.last().map(|s| (undo.len(), s.doc.clone()));
    }
    if let Ok(reply) = reply
        && let Some(why) = crate::dialogs_assembly::drive_stop(&reply)
    {
        app.set_status(why, false);
    }
}

/// The local point and direction of a planar turn, expressed at the command's current pose.
fn turn_params(reach: &joints::Reach, world: &Mat) -> serde_json::Value {
    let at = apply_point(world, reach.point);
    let to = reach.to;
    let mut params = json!({"occurrence":reach.occurrence,"at":[at.x,at.y,at.z],
        "point":[to.x,to.y,to.z],"joints":reach.joints,"quiet":true,"continuous":true});
    if !reach.path.is_empty() {
        params["path"] = json!(reach.path);
    }
    if let Some((local, target)) = reach.axis {
        let axis = solidcraft_engine::doc::apply_vector(world, local);
        params["axis"] = json!([axis.x, axis.y, axis.z]);
        params["z"] = json!([target.x, target.y, target.z]);
    }
    params
}

/// The pointer is at `p` during a drag: drives the handle's joint to the value that follows it,
/// inside the joint's limits. The whole drag stays one undo step however often the joint is
/// driven, and it ends when that step is no longer the last one made.
pub(crate) fn to(app: &mut SolveApp, proj: &Proj, p: Pos2) {
    let Some(mut mode) = app.viewport.joint_handles.take() else { return };
    let Some(mut d) = mode.drag.take() else {
        app.viewport.joint_handles = Some(mode);
        return;
    };
    match &d.frames {
        Frames::Shown(sh) if !Arc::ptr_eq(&sh.design, &app.session.doc) => {
            app.session.drag_preview = None;
            app.viewport.joint_motions = None;
            app.viewport.joint_handles = Some(mode);
            return;
        }
        Frames::Applied { step, history, .. } if !owns_applied_history(app, step, *history) => {
            mode.drag = Some(d);
            app.viewport.joint_handles = Some(mode);
            end_drag(app);
            return;
        }
        _ => {}
    }
    let amount = if d.axis.angular {
        polar(proj, p, &d.axis).and_then(|(a, r)| {
            radius(proj, &d.axis)
                .map(|handle_radius| d.rotate(a, r, handle_radius, app.preferences.joint_rotation_coarse, app.preferences.joint_rotation_fine))
        })
    } else {
        along(proj, p, &d.axis).map(|v| v - d.start)
    };
    if let Some(amount) = amount.filter(|v| v.is_finite() && v.abs() < 1e8) {
        let mut wanted = d.initial + amount / d.axis.scale;
        if let Some(mut reach) = d.turn.clone() {
            if let Some((lo, hi)) =
                app.session.doc.assembly.joints.iter().find(|j| j.id == d.axis.joint).and_then(|j| j.limits.get(d.axis.index).copied().flatten())
            {
                wanted = wanted.clamp(lo.min(hi), lo.max(hi));
            }
            if let Some((local, direction)) = reach.axis {
                let turn = (wanted - d.initial) * d.axis.scale;
                reach.axis = Some((local, cad_geom::path::rotate_about(direction, Vec3::ZERO, d.axis.axis, turn)));
            }
            match &mut d.frames {
                Frames::Shown(sh) => {
                    match solidcraft_engine::cmd::reach_preview(&mut sh.pose, &app.session.model.state(), &reach, &mut sh.carry) {
                        Ok(reached) => {
                            sh.last_turn = Some(reach);
                            if let Some(id) = reached.stopped_by_loop
                                && let Some(joint) = sh.pose.assembly.joints.iter().find(|j| j.id == id)
                                && let Some(why) = crate::dialogs_assembly::drive_stop(&json!({"stopped_by_loop":{"joint":joint.name}}))
                            {
                                app.set_status(why, false);
                            }
                        }
                        Err(error) => {
                            sh.last_turn = None;
                            app.set_status(error, true);
                        }
                    }
                    app.session.drag_preview = Some(DragPreview { design: sh.design.clone(), moves: moves(&sh.design, &sh.pose) });
                }
                Frames::Applied { step, .. } => {
                    let world = placed_world(&app.session.doc, mode.occurrence, &mode.path);
                    apply_frame(app, step, "joint.reach", turn_params(&reach, &world));
                }
            }
        } else {
            match &mut d.frames {
                Frames::Shown(sh) => {
                    let current = joints::joint_values(&sh.pose.active_assembly().assembly);
                    if let (Some(joint), Some(values)) =
                        (sh.pose.assembly.joints.iter().find(|j| j.id == d.axis.joint), current.get(&d.axis.joint).cloned())
                    {
                        if let Some((lo, hi)) = joint.limits.get(d.axis.index).copied().flatten() {
                            wanted = wanted.clamp(lo.min(hi), lo.max(hi));
                        }
                        let changed = values.get(d.axis.index).is_some_and(|v| (v - wanted).abs() > 1e-10);
                        if changed {
                            let (reached, stopped_by_loop) =
                                solidcraft_engine::cmd::drive_preview(&mut sh.pose, &app.session.model.state(), d.axis.joint, d.axis.index, wanted);
                            sh.last_value = Some(reached);
                            app.session.drag_preview = Some(DragPreview { design: sh.design.clone(), moves: moves(&sh.design, &sh.pose) });
                            if let Some(joint_name) = stopped_by_loop {
                                let reply = json!({"stopped_by_loop": {"joint": joint_name}});
                                if let Some(why) = crate::dialogs_assembly::drive_stop(&reply) {
                                    app.set_status(why, false);
                                }
                            }
                        }
                    }
                }
                Frames::Applied { step, .. } => {
                    let current = joints::joint_values(&app.session.doc.active_assembly().assembly);
                    if let (Some(joint), Some(values)) =
                        (app.session.doc.assembly.joints.iter().find(|j| j.id == d.axis.joint), current.get(&d.axis.joint).cloned())
                    {
                        if let Some((lo, hi)) = joint.limits.get(d.axis.index).copied().flatten() {
                            wanted = wanted.clamp(lo.min(hi), lo.max(hi));
                        }
                        let changed = values.get(d.axis.index).is_some_and(|v| (v - wanted).abs() > 1e-10);
                        if changed {
                            let value = if joint.kind.is_angle(d.axis.index) { wanted.to_degrees() } else { wanted };
                            apply_frame(
                                app,
                                step,
                                "joint.drive",
                                json!({"joint":d.axis.joint,"index":d.axis.index,"value":value,"quiet":true,"continuous":true}),
                            );
                        }
                    }
                }
            }
        }
        let pose_doc = match &d.frames {
            Frames::Shown(sh) => &sh.pose,
            Frames::Applied { .. } => &*app.session.doc,
        };
        let now = placed_world(pose_doc, mode.occurrence, &mode.path);
        if d.axis.angular {
            if let Some(inv) = mat_inverse(&d.last_world) {
                let delta = mat_mul(&now, &inv);
                let (u, v) = basis(d.axis.axis).unwrap_or((Vec3::X, Vec3::Y));
                let turn = solidcraft_engine::doc::apply_vector(&delta, u);
                d.actual += turn.dot(v).det_atan2(turn.dot(u));
            }
        } else {
            d.actual = (apply_point(&now, Vec3::ZERO) - apply_point(&d.world, Vec3::ZERO)).dot(d.axis.axis);
        }
        d.last_world = now;
    }
    mode.drag = Some(d);
    app.viewport.joint_handles = Some(mode);
}

pub(crate) fn end_drag(app: &mut SolveApp) {
    let Some(mut mode) = app.viewport.joint_handles.take() else { return };
    if let Some(d) = mode.drag.take() {
        let shown_frame = app.session.drag_preview.take();
        match d.frames {
            Frames::Shown(sh) => {
                if Arc::ptr_eq(&sh.design, &app.session.doc)
                    && let Some(mut reach) = sh.last_turn
                    && !moves(&sh.design, &sh.pose).is_empty()
                {
                    // Commit exactly the pose shown, including a limit/loop-shortened turn.
                    let shown = placed_world(&sh.pose, mode.occurrence, &mode.path);
                    reach.to = apply_point(&shown, reach.point);
                    if let Some((local, _)) = reach.axis {
                        reach.axis = Some((local, solidcraft_engine::doc::apply_vector(&shown, local)));
                    }
                    let mut params = turn_params(&reach, &d.world);
                    params["from"] = solidcraft_engine::cmd::reach_from(&sh.design, &joints::joint_values(&sh.pose.assembly));
                    // The mode is back first: the reach, which may land later, refreshes its handles.
                    app.viewport.joint_handles = Some(mode);
                    if app.weld_ahead.dragging() {
                        crate::joint_drag::behind_beads(app, "joint.reach", params, &sh.design, sh.pose);
                        return;
                    }
                    app.session.drag_preview = shown_frame;
                    crate::joint_drag::release(app, "joint.reach", params, (sh.design, sh.world, sh.pending));
                    return;
                } else if Arc::ptr_eq(&sh.design, &app.session.doc)
                    && let Some(reached) = sh.last_value
                    && (reached - d.initial).abs() > 1e-10
                    && let Some(joint) = app.session.doc.assembly.joints.iter().find(|j| j.id == d.axis.joint)
                {
                    let value = if joint.kind.is_angle(d.axis.index) { reached.to_degrees() } else { reached };
                    let params = json!({"joint":d.axis.joint,"index":d.axis.index,"value":value,"quiet":true,"continuous":true});
                    // The mode is back first: the drive, which may land later, refreshes its handles.
                    app.viewport.joint_handles = Some(mode);
                    if app.weld_ahead.dragging() {
                        crate::joint_drag::behind_beads(app, "joint.drive", params, &sh.design, sh.pose);
                        return;
                    }
                    app.session.drag_preview = shown_frame;
                    crate::joint_drag::release(app, "joint.drive", params, (sh.design, sh.world, sh.pending));
                    return;
                }
                app.viewport.joint_motions = None;
            }
            Frames::Applied { checkpoint, .. } => {
                app.viewport.joint_motions = None;
                // The release builds what reads the joint values the frames held.
                if let Err(e) = app.session.end_joint_value_hold() {
                    app.set_status(e.to_string(), true);
                }
                if let Some(checkpoint) = checkpoint {
                    let _ = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint":checkpoint,"forget":true}));
                }
            }
        }
        mode.refresh(app);
    }
    app.viewport.joint_handles = Some(mode);
}

/// A release's command ran ([`crate::joint_drag::release`]): say what stopped a `joint.drive`
/// short, and put the handles where it left the part.
pub(crate) fn driven(app: &mut SolveApp, result: &Result<serde_json::Value, String>) {
    if let Ok(reply) = result
        && let Some(why) = crate::dialogs_assembly::drive_stop(reply)
    {
        app.set_status(why, false);
    }
    if let Some(mut mode) = app.viewport.joint_handles.take() {
        mode.refresh(app);
        app.viewport.joint_handles = Some(mode);
    }
}

/// Draws the Move handles: each axis with its dashed line and arrows or, during a drag, only the
/// axis dragged, moved along with the part, with a guide and a readout at the pointer of how far
/// the part has gone. The help panel's Done button closes the mode.
pub(crate) fn show(app: &mut SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj) {
    if !visible(app) {
        return;
    }
    let Some(mode) = app.viewport.joint_handles.clone() else { return };
    let tk = Tokens::get();
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let hover = pointer.filter(|p| ui.rect_contains_pointer(proj.rect) && !crate::shell::covered(app, *p)).and_then(|p| hit(app, proj, p));
    let axes = if let Some(d) = &mode.drag {
        let mut axis = d.axis.clone();
        if let Some(inverse) = mat_inverse(&d.world) {
            let delta = mat_mul(&d.painted_world, &inverse);
            axis.origin = apply_point(&delta, axis.origin);
        }
        vec![axis]
    } else {
        mode.axes.clone()
    };
    for a in &axes {
        let Some(r) = radius(proj, a) else { continue };
        let hot = mode.drag.as_ref().is_some_and(|d| d.axis.joint == a.joint && d.axis.index == a.index)
            || hover.as_ref().is_some_and(|d| d.joint == a.joint && d.index == a.index);
        let color = if hot { tk.joint_manipulator.gamma_multiply(1.2) } else { tk.joint_manipulator };
        if let (Some(start), Some(end)) = (proj.to_screen(a.origin - a.axis * r * 2.1), proj.to_screen(a.origin + a.axis * r * 2.1)) {
            painter.add(Shape::dashed_line(&[start, end], Stroke::new(2.0, tk.joint_axis), 10.0, 7.0));
        }
        let arrows = arrows(proj, a, r);
        for arrow in &arrows {
            arrow.paint(painter, color);
        }
        if let Some(arrow) = arrows.last()
            && let Some(p) = arrow.shaft.get(arrow.shaft.len() / 2)
        {
            crate::scenario::publish_handle(&format!("joint-move:{}:{}", a.joint, a.index), *p);
        }
        if let Some(center) = proj.to_screen(a.origin) {
            painter.circle_filled(center, 5.5, tk.joint_axis);
        }
    }
    if active(app) || hover.is_some() {
        ui.ctx().set_cursor_icon(if active(app) { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
    }
    if let Some(d) = &mode.drag {
        crate::tool_modifiers::set_manipulator_dragging(true);
        if d.axis.angular {
            if let Some(handle_radius) = radius(proj, &d.axis) {
                let guide = arc(proj, &d.axis, handle_radius * 2.0, 0.0, 360.0);
                painter.add(Shape::dashed_line(&guide, Stroke::new(1.2, tk.joint_manipulator), 5.0, 4.0));
            }
            if let (Some(c), Some(p)) = (proj.to_screen(d.axis.origin), pointer) {
                painter.add(Shape::dashed_line(&[c, p], Stroke::new(1.0, tk.joint_manipulator), 4.0, 4.0));
            }
        } else if let (Some(a), Some(b)) = (proj.to_screen(d.axis.origin), proj.to_screen(d.axis.origin + d.axis.axis * d.actual)) {
            painter.add(Shape::dashed_line(&[a, b], Stroke::new(2.0, tk.joint_manipulator), 5.0, 4.0));
            painter.circle_stroke(a, 5.0, Stroke::new(1.5, tk.joint_manipulator));
        }
        if let Some(p) = pointer {
            let at = (p + vec2(20.0, 22.0)).clamp(proj.rect.min, proj.rect.max - vec2(260.0, 82.0).min(proj.rect.size()));
            let host = Container::new(ui.ctx(), Surface::Canvas);
            host.area(egui::Id::unique("joint_move_readout")).interactable(false).fixed_pos(at).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
                let frame = host.frame(ui.ctx(), tk.overlay, crate::frame::Side::Right).inner_margin(tk.space_8);
                Container::show_backing(ui, frame, |ui| {
                    let value = if d.axis.angular {
                        format!(
                            "{}{:.precision$}°",
                            if d.actual >= 0.0 { "+" } else { "" },
                            d.actual.to_degrees(),
                            precision = usize::from(app.preferences.angle_decimals)
                                .max(
                                    (if d.fine { app.preferences.joint_rotation_fine } else { app.preferences.joint_rotation_coarse })
                                        .to_string()
                                        .split_once('.')
                                        .map_or(0, |(_, fraction)| fraction.len())
                                )
                                .clamp(1, 6)
                        )
                    } else {
                        format!("{}{}", if d.actual >= 0.0 { "+" } else { "" }, crate::prefs::show_mm(app, d.actual, 1))
                    };
                    ui.set_min_width(200.0);
                    ui.set_max_width(240.0);
                    ui.label(if d.axis.angular { tr!(app, "joint_move.rotation") } else { tr!(app, "joint_move.distance") });
                    ui.label(egui::RichText::new(value).strong());
                    if d.axis.angular {
                        let step = if d.fine { app.preferences.joint_rotation_fine } else { app.preferences.joint_rotation_coarse };
                        ui.label(format!("{} {step}°", tr!(app, "joint_move.step")));
                    }
                });
            });
        }
    }
    let host = Container::new(ui.ctx(), Surface::Canvas);
    let mut done = false;
    host.area(egui::Id::unique("joint_move_help")).fixed_pos(proj.rect.left_bottom() + vec2(16.0, -148.0)).show(ui.ctx(), |ui| {
        let frame = host.frame(ui.ctx(), tk.overlay, crate::frame::Side::Right).inner_margin(tk.space_8);
        Container::show_backing(ui, frame, |ui| {
            ui.label(tr!(app, "joint_move.help"));
            if mode.axes.iter().any(|a| a.angular) {
                ui.label(tr!(app, "joint_move.precision"));
            }
            done = crate::ui_kit::button(ui, tr!(app, "joint_move.done"), crate::ui_kit::Button::Normal).clicked();
        });
    });
    if done {
        close(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{scenario::Harness, test_support::play};
    use cad_geom::det::DetMath;

    /// A harness with the start page closed.
    fn harness() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        h
    }

    /// Move on the selection, then the Move/Copy panel's Joint Handles button: how the handles
    /// open for a part Move/Copy can place. A part it can't gets them from Move alone.
    fn move_with_handles(h: &mut Harness) {
        h.app.start("occurrence.move");
        h.frames(2);
        if let Some(d) = h.app.dialog.as_mut() {
            crate::dialogs_move::ask_handles(d);
        }
        h.frames(2);
    }

    /// A grounded base and an arm joined by a `kind` joint along `axis` (from the arm's side when
    /// `reverse`), with an arm face selected and a top view. Returns the joint.
    fn assembly(kind: &str, axis: Vec3, reverse: bool) -> (Harness, u64) {
        let mut h = harness();
        for (name, corner, size) in [("Base", [-5, -5, 0], [10, 10, 5]), ("Arm", [-3, -3, 5], [63, 6, 5])] {
            h.app.run("component.activate", json!({"component":"root"})).unwrap();
            h.app.run("component.create", json!({"name":name,"grounded":false})).unwrap();
            h.app.run("solid.box", json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner})).unwrap();
        }
        h.app.run("component.activate", json!({"component":"root"})).unwrap();
        h.app.run("occurrence.ground", json!({"occurrence":"Base:1","grounded":true})).unwrap();
        let origin = |name: &str| json!({"occurrence":name,"point":[0,0,5],"z":[axis.x,axis.y,axis.z]});
        let (a, b) = if reverse { (origin("Arm"), origin("Base")) } else { (origin("Base"), origin("Arm")) };
        let joint =
            h.app.run("joint.create", json!({"type":kind,"a":a,"b":b,"flip":true,"angle":0,"name":"Guide"})).unwrap()["joint"].as_u64().unwrap();
        let component = h.app.session.doc.find_component("Arm").unwrap();
        let world = crate::open_meshing::session_world(&h.app.session);
        let body = world.bodies.iter().find(|b| h.app.session.doc.model_body_component(b) == component).unwrap().name.clone();
        h.app.session.selection = vec![Sel::Face { body, index: 0, point: Vec3::new(30., 0., 10.) }];
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 200.0;
        h.frames(4);
        (h, joint)
    }

    fn projection(h: &Harness) -> Proj {
        crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap())
    }
    fn pointer(h: &mut Harness, p: Pos2, pressed: bool) {
        h.app.synthetic.extend(crate::test_support::pointer(p, pressed));
        play(h);
    }
    fn move_to(h: &mut Harness, p: Pos2) {
        h.app.synthetic.push(egui::Event::PointerMoved(p));
        play(h);
    }
    fn angle_point(h: &Harness, axis: &joints::MotionAxis, rad: f64, deg: f64) -> Pos2 {
        let (u, v) = basis(axis.axis).unwrap();
        projection(h).to_screen(axis.origin + (u * deg.to_radians().det_cos() + v * deg.to_radians().det_sin()) * rad).unwrap()
    }
    fn drag_data(h: &Harness) -> &Drag {
        h.app.viewport.joint_handles.as_ref().unwrap().drag.as_ref().unwrap()
    }

    #[test]
    fn planar_rotation_handle_follows_translations_in_both_reference_orders() {
        for reverse in [false, true] {
            for live in [false, true] {
                let (mut h, joint) = assembly("planar", Vec3::Z, reverse);
                if live {
                    h.app.run("contact.enable_sets", json!({"enabled":true})).unwrap();
                }
                move_with_handles(&mut h);
                h.frames(3);
                let mode = h.app.viewport.joint_handles.as_ref().unwrap();
                let occurrence = mode.occurrence;
                let before = placed_world(&h.app.session.doc, occurrence, &[]);
                let pivot = mode.axes.iter().find(|a| a.angular).unwrap().origin;
                let anchor = mode.local_anchor;
                for (index, value) in [(0, 25.0), (1, -15.0)] {
                    h.app.run("joint.drive", json!({"joint":joint,"index":index,"value":value})).unwrap();
                }
                h.frames(3);
                let after = placed_world(&h.app.session.doc, occurrence, &[]);
                let expected = apply_point(&mat_mul(&after, &mat_inverse(&before).unwrap()), pivot);
                let axis = h.app.viewport.joint_handles.as_ref().unwrap().axes.iter().find(|a| a.angular).unwrap().clone();
                assert!((axis.origin - expected).len() < 1e-4, "reverse={reverse}: ring {:?}, expected {:?}", axis.origin, expected);
                let local = apply_point(&mat_inverse(&after).unwrap(), axis.origin);
                let saved = h.app.session.doc.to_json();
                let undo = h.app.session.undo.len();
                let r = radius(&projection(&h), &axis).unwrap();
                let from = angle_point(&h, &axis, r, 135.);
                let to = angle_point(&h, &axis, r, 175.);
                pointer(&mut h, from, true);
                move_to(&mut h, to);
                let drag = drag_data(&h);
                assert!(drag.axis.angular && drag.turn.is_some());
                assert_eq!(matches!(drag.frames, Frames::Applied { .. }), live);
                assert!((drag.actual.to_degrees() - 40.).abs() < 0.002, "{drag:?}");
                let pose = match &drag.frames {
                    Frames::Shown(sh) => &sh.pose,
                    Frames::Applied { .. } => &*h.app.session.doc,
                };
                let preview = placed_world(pose, occurrence, &[]);
                assert!((apply_point(&preview, local) - expected).len() < 1e-3, "turn in place, not orbit the old origin");
                pointer(&mut h, to, false);
                let committed = placed_world(&h.app.session.doc, occurrence, &[]);
                assert!(joints::transform_mismatch(&preview, &committed).0 < 1e-4, "release keeps the shown pose");
                assert!(joints::transform_mismatch(&preview, &committed).1 < 1e-5);
                assert_eq!(h.app.session.undo.len(), undo + 1);
                let turned = h.app.session.doc.to_json();
                let mut selection = h.app.session.selection.clone();
                h.app.run("edit.undo", json!({})).unwrap();
                assert_eq!(h.app.session.doc.to_json(), saved);
                h.app.run("edit.redo", json!({})).unwrap();
                assert_eq!(h.app.session.doc.to_json(), turned);
                // History clears the selection. Pick the moved face and start Move again.
                for item in &mut selection {
                    if let Sel::Face { point, .. } = item {
                        *point = apply_point(&committed, anchor);
                    }
                }
                h.app.session.selection = selection;
                move_with_handles(&mut h);
                h.frames(3);
                let axis = h.app.viewport.joint_handles.as_ref().unwrap().axes.iter().find(|a| a.angular).unwrap().clone();
                assert!((axis.origin - expected).len() < 1e-3);
                let r = radius(&projection(&h), &axis).unwrap();
                let from = angle_point(&h, &axis, r, 135.);
                let to = angle_point(&h, &axis, r, 165.);
                pointer(&mut h, from, true);
                move_to(&mut h, to);
                h.step(&json!({"key":"Escape"})).unwrap();
                assert_eq!(h.app.session.doc.to_json(), turned, "Escape restores the translated and rotated pose");
                assert_eq!(h.app.session.undo.len(), undo + 1);
                pointer(&mut h, to, false);
            }
        }
    }

    #[test]
    fn planar_turn_keeps_angular_limits_after_translation() {
        let (mut h, joint) = assembly("planar", Vec3::Z, true);
        h.app.run("joint.drive", json!({"joint":joint,"index":0,"value":25})).unwrap();
        h.app.run("joint.limits", json!({"joint":joint,"index":2,"min":-5,"max":12})).unwrap();
        move_with_handles(&mut h);
        h.frames(3);
        let axis = h.app.viewport.joint_handles.as_ref().unwrap().axes.iter().find(|a| a.angular).unwrap().clone();
        let r = radius(&projection(&h), &axis).unwrap();
        let from = angle_point(&h, &axis, r, 135.);
        let reaches = |h: &Harness| h.app.issue_report.steps.iter().filter(|s| s["command"] == "joint.reach").count();
        let before = reaches(&h);
        pointer(&mut h, from, true);
        // Turning past a full revolution must keep the upper stop, even when the target
        // direction coincides with the initial direction again.
        for degrees in (165..=525).step_by(30) {
            let to = angle_point(&h, &axis, r, f64::from(degrees));
            move_to(&mut h, to);
            assert!((drag_data(&h).actual.to_degrees() - 12.).abs() < 0.002, "at {degrees} degrees");
        }
        assert_eq!(reaches(&h), before, "preview frames are not report steps");
        let to = angle_point(&h, &axis, r, 525.);
        pointer(&mut h, to, false);
        assert_eq!(reaches(&h), before + 1, "the release is recorded once");
        let recorded = h.app.issue_report.steps.iter().rev().find(|s| s["command"] == "joint.reach").unwrap();
        assert!(recorded["params"]["from"].is_array());
        let value = joints::joint_values(&h.app.session.doc.assembly)[&joint][2].to_degrees();
        assert!(value.abs() <= 12.0001);
    }

    #[test]
    fn planar_live_drag_cancel_preserves_accepted_history() {
        for redo in [false, true] {
            let (mut h, joint) = assembly("planar", Vec3::Z, false);
            h.app.run("joint.drive", json!({"joint":joint,"index":0,"value":25})).unwrap();
            h.app.run("contact.enable_sets", json!({"enabled":true})).unwrap();
            move_with_handles(&mut h);
            h.frames(3);
            let axis = h.app.viewport.joint_handles.as_ref().unwrap().axes.iter().find(|a| a.angular).unwrap().clone();
            let r = radius(&projection(&h), &axis).unwrap();
            let from = angle_point(&h, &axis, r, 135.);
            let to = angle_point(&h, &axis, r, 175.);
            let before = h.app.session.doc.to_json();
            pointer(&mut h, from, true);
            move_to(&mut h, to);
            assert!(matches!(drag_data(&h).frames, Frames::Applied { .. }));
            let turned = h.app.session.doc.to_json();
            assert_ne!(turned, before);
            h.app.run("edit.undo", json!({})).unwrap();
            if redo {
                h.app.run("edit.redo", json!({})).unwrap();
            }
            let expected = if redo { turned } else { before };
            assert_eq!(h.app.session.doc.to_json(), expected);
            let undo = h.app.session.undo.len();
            let redo_steps = h.app.session.redo.len();
            // Cancel can arrive before another pointer motion notices the history change.
            assert!(cancel(&mut h.app));
            assert!(!active(&h.app));
            assert_eq!(h.app.session.doc.to_json(), expected);
            assert_eq!(h.app.session.undo.len(), undo);
            assert_eq!(h.app.session.redo.len(), redo_steps);
            pointer(&mut h, to, false);
        }
    }

    /// Idle Joint Move handles brighten under the pointer, which only a frame draws: pointer
    /// motion onto a handle needs one, though what lights up under it stays the same.
    #[test]
    fn moving_onto_an_idle_handle_needs_a_frame() {
        let (mut h, _) = assembly("slider", Vec3::X, false);
        move_with_handles(&mut h);
        h.frames(3);
        let a = h.app.viewport.joint_handles.as_ref().unwrap().axes[0].clone();
        let proj = projection(&h);
        let r = radius(&proj, &a).unwrap();
        let on_handle = proj.to_screen(a.origin + a.axis * r * 0.7).unwrap();
        assert!(owns_pointer(&h.app, &proj, on_handle));
        let off_handle = on_handle + vec2(0.0, 80.0);
        assert!(!owns_pointer(&h.app, &proj, off_handle));
        move_to(&mut h, off_handle);
        assert!(h.app.viewport.quiet_motion.is_some(), "a still view, only hovered");
        assert!(!crate::viewport::follow_pointer_without_frame(&mut h.app, &h.ctx, on_handle), "onto a handle");
    }

    #[test]
    fn move_is_explicit_and_both_entry_points_hide_when_measuring() {
        let (mut h, _) = assembly("revolute", Vec3::Z, false);
        assert!(!visible(&h.app));
        assert!(
            crate::workspace::layout("ASSEMBLE", "POSITION", &solidcraft_engine_app::command_specs())
                .unwrap()
                .0
                .iter()
                .any(|c| c.id == "occurrence.move")
        );
        let selection = h.app.session.selection.clone();
        h.step(&json!({"click":{"handle":"tab:ASSEMBLE"}})).unwrap();
        h.step(&json!({"click":{"handle":"button:occurrence.move"}})).unwrap();
        h.frames(3);
        assert!(!visible(&h.app), "Move opens the Move/Copy panel first");
        assert!(crate::dialogs_move::moving(&h.app).is_some());
        h.step(&json!({"click":{"handle":"dialog:joint_handles"}})).unwrap();
        h.frames(3);
        assert!(crate::dialogs_move::moving(&h.app).is_none(), "the button closes the panel");
        assert!(visible(&h.app));
        assert_eq!(h.app.viewport.joint_handles.as_ref().unwrap().axes.len(), 1);
        h.app.start("inspect.measure");
        h.frames(3);
        assert!(!visible(&h.app));
        assert!(h.app.viewport.joint_handles.is_none());
        crate::dialogs::cancel(&mut h.app);
        h.app.session.selection = selection;
        h.frames(2);
        let item =
            crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport).into_iter().find(|i| i.id == "occurrence.move").unwrap();
        // Named as the panel it opens for a part without joints (#33258), qualified so it is
        // distinct from Move/Copy Face in the same menu (#45699).
        assert_eq!(item.label, "Move/Copy Occurrence");
        crate::context_menu::run_item(&mut h.app, &item, Pos2::ZERO);
        h.frames(3);
        assert!(!visible(&h.app), "the context menu's Move opens the panel too");
        h.step(&json!({"click":{"handle":"dialog:joint_handles"}})).unwrap();
        h.frames(3);
        assert!(visible(&h.app));
        h.app.start("inspect.measure");
        h.frames(2);
        assert!(h.app.viewport.joint_handles.is_none());
    }

    #[test]
    fn slider_readout_is_actual_distance_with_limits_one_undo_and_redo() {
        let (mut h, joint) = assembly("slider", Vec3::X, false);
        h.app.run("joint.limits", json!({"joint":joint,"min":-5,"max":12})).unwrap();
        move_with_handles(&mut h);
        h.frames(3);
        let axes = &h.app.viewport.joint_handles.as_ref().unwrap().axes;
        assert_eq!(axes.len(), 1);
        let a = axes[0].clone();
        assert!(!a.angular && a.axis.dot(Vec3::X) > 0.999);
        let proj = projection(&h);
        let r = radius(&proj, &a).unwrap();
        let start = a.origin + a.axis * r * 0.7;
        let from = proj.to_screen(start).unwrap();
        let to = proj.to_screen(start + a.axis * 30.).unwrap();
        let before = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        let camera = h.app.cam;
        pointer(&mut h, from, true);
        for k in 1..=12 {
            move_to(&mut h, from + (to - from) * (k as f32 / 12.));
        }
        assert!(active(&h.app));
        assert!((drag_data(&h).actual - 12.).abs() < 1e-5, "readout must stop at the real limit: {:?}", drag_data(&h));
        assert_eq!(h.app.cam, camera, "a handle must own the pointer ahead of navigation");
        assert!(h.app.viewport.boxsel.is_none());
        pointer(&mut h, to, false);
        assert!(!active(&h.app));
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert!(!h.app.session.log.iter().any(|s| s.contains("Drive Joints")), "no echo for every frame");
        let moved = h.app.session.doc.to_json();
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before);
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), moved);
    }

    #[test]
    fn radial_rotation_switches_precision_without_jumps_and_escape_restores() {
        for (coarse, fine) in [(10., 0.1), (15., 0.25)] {
            let (mut h, _) = assembly("revolute", Vec3::Z, false);
            crate::prefs::set(&mut h.app, &json!({"joint_rotation_coarse":coarse,"joint_rotation_fine":fine})).unwrap();
            move_with_handles(&mut h);
            h.frames(3);
            let a = h.app.viewport.joint_handles.as_ref().unwrap().axes[0].clone();
            let r = radius(&projection(&h), &a).unwrap();
            let from = angle_point(&h, &a, r, 180.);
            let near = angle_point(&h, &a, r, 180. + coarse * 0.7);
            let before = h.app.session.doc.to_json();
            let undo = h.app.session.undo.len();
            pointer(&mut h, from, true);
            move_to(&mut h, near);
            assert!(active(&h.app), "the visible ring starts a drag");
            assert!((drag_data(&h).actual.to_degrees() - coarse).abs() < 1e-4, "{:?}", drag_data(&h));
            let far = angle_point(&h, &a, r * 2.8, 180. + coarse * 0.7);
            move_to(&mut h, far);
            assert!(drag_data(&h).fine);
            assert!((drag_data(&h).actual.to_degrees() - coarse).abs() < 1e-4, "radial motion must not rotate");
            let fine_point = angle_point(&h, &a, r * 2.8, 180. + coarse * 0.7 + fine * 2.2);
            move_to(&mut h, fine_point);
            assert!((drag_data(&h).actual.to_degrees() - (coarse + fine * 2.)).abs() < 1e-4, "{:?}", drag_data(&h));
            // Hysteresis: just inside the nominal guide still keeps fine adjustment.
            let boundary = angle_point(&h, &a, r * 1.95, 180. + coarse * 0.7 + fine * 2.2);
            move_to(&mut h, boundary);
            assert!(drag_data(&h).fine);
            h.step(&json!({"key":"Escape"})).unwrap();
            assert!(!active(&h.app));
            assert_eq!(h.app.session.doc.to_json(), before);
            assert_eq!(h.app.session.undo.len(), undo);
            pointer(&mut h, boundary, false);
            h.step(&json!({"key":"Escape"})).unwrap();
            assert!(h.app.viewport.joint_handles.is_none());
        }
    }

    #[test]
    fn fine_rotation_resumes_at_the_actual_limit_instead_of_the_unreached_target() {
        let (mut h, joint) = assembly("revolute", Vec3::Z, false);
        h.app.run("joint.limits", json!({"joint":joint,"min":-5,"max":12})).unwrap();
        move_with_handles(&mut h);
        h.frames(3);
        let a = h.app.viewport.joint_handles.as_ref().unwrap().axes[0].clone();
        let radius = radius(&projection(&h), &a).unwrap();
        let from = angle_point(&h, &a, radius, 180.);
        let near = angle_point(&h, &a, radius, 207.);
        pointer(&mut h, from, true);
        move_to(&mut h, near);
        assert!((drag_data(&h).actual.to_degrees() - 12.).abs() < 1e-4);
        let far = angle_point(&h, &a, radius * 2.8, 207.);
        move_to(&mut h, far);
        assert!((drag_data(&h).actual.to_degrees() - 12.).abs() < 1e-4);
        let back = angle_point(&h, &a, radius * 2.8, 206.8);
        move_to(&mut h, back);
        assert!((drag_data(&h).actual.to_degrees() - 11.8).abs() < 1e-4, "{:?}", drag_data(&h));
        pointer(&mut h, back, false);
    }

    /// The axes Move shows are the joint's own, whichever side of the joint the part is on and
    /// however the axis is tilted: a cylindrical joint gives one to turn about and one to slide
    /// along. Values their limits hold still give no axis, and neither does a rigid joint.
    #[test]
    fn axes_follow_reversed_and_oblique_joints_and_reject_locked_parts() {
        for reverse in [false, true] {
            let expected = Vec3::new(1., 2., 3.).normalized().unwrap();
            let (mut h, joint) = assembly("cylindrical", expected, reverse);
            let occurrence = selected_occurrence(&h.app).unwrap();
            let axes = joints::motion_axes(&h.app.session.doc, &h.app.session.model.state(), occurrence, &[]);
            assert_eq!(axes.len(), 2, "{axes:?}");
            assert!(axes.iter().all(|a| a.axis.dot(expected).abs() > 0.999));
            assert_eq!(axes.iter().filter(|a| a.angular).count(), 1);
            h.app.run("joint.limits", json!({"joint":joint,"index":0,"min":0,"max":0})).unwrap();
            h.app.run("joint.limits", json!({"joint":joint,"index":1,"min":0,"max":0})).unwrap();
            assert!(joints::motion_axes(&h.app.session.doc, &h.app.session.model.state(), occurrence, &[]).is_empty());
        }
        let (h, _) = assembly("rigid", Vec3::Z, false);
        assert!(joints::motion_axes(&h.app.session.doc, &h.app.session.model.state(), selected_occurrence(&h.app).unwrap(), &[]).is_empty());
    }

    #[test]
    fn empty_space_handles_own_the_drag_in_every_navigation_preset() {
        for preset in crate::prefs::NAV_PRESETS {
            let (mut h, _) = assembly("slider", Vec3::X, false);
            h.app.preferences.navigation.nav = preset.id.into();
            // Anchor at the far face so the outward arrow lies beyond the long arm.
            if let Some(Sel::Face { point, .. }) = h.app.session.selection.first_mut() {
                *point = Vec3::new(60., 0., 10.);
            }
            move_with_handles(&mut h);
            h.frames(3);
            let a = h.app.viewport.joint_handles.as_ref().unwrap().axes[0].clone();
            let proj = projection(&h);
            let radius = radius(&proj, &a).unwrap();
            let grab = a.origin + a.axis * radius * 1.1;
            let from = proj.to_screen(grab).unwrap();
            let to = proj.to_screen(grab + a.axis * 8.).unwrap();
            assert!(crate::viewport::pick(&h.app, &proj, from).is_empty(), "handle must be beyond the model");
            let camera = h.app.cam;
            pointer(&mut h, from, true);
            move_to(&mut h, to);
            assert!(active(&h.app), "{}: handle owns the drag", preset.id);
            assert_eq!(h.app.cam, camera, "{} must not navigate on a handle", preset.id);
            assert!((drag_data(&h).actual - 8.).abs() < 1e-4, "{}: {:?}", preset.id, drag_data(&h));
            pointer(&mut h, to, false);
        }
    }

    #[test]
    fn cylindrical_handles_pick_the_nearest_stroke_where_their_hit_areas_overlap() {
        let (mut h, _) = assembly("cylindrical", Vec3::new(1., 2., 1.).normalized().unwrap(), false);
        move_with_handles(&mut h);
        h.frames(3);
        let mode = h.app.viewport.joint_handles.as_ref().unwrap();
        let axis = mode.axes.iter().find(|a| !a.angular).unwrap();
        let angular = mode.axes.iter().find(|a| a.angular).unwrap();
        let proj = projection(&h);
        let r = radius(&proj, axis).unwrap();
        let ring = arrows(&proj, angular, radius(&proj, angular).unwrap());
        let mut overlaps = 0;
        for k in -130..=130 {
            let p = proj.to_screen(axis.origin + axis.axis * r * f64::from(k) / 100.).unwrap();
            let distance = ring.iter().map(|arrow| arrow.distance(p)).fold(f32::INFINITY, f32::min);
            if distance > 1.0 && distance < 11.0 {
                assert!(!hit(&h.app, &proj, p).unwrap().angular, "a line closer than the ring must win");
                overlaps += 1;
            }
        }
        assert!(overlaps > 0, "exercise overlapping handle hit areas");
    }

    #[test]
    fn handles_keep_their_screen_size_across_zoom_levels() {
        for kind in ["revolute", "slider"] {
            let axis_direction = if kind == "revolute" { Vec3::Z } else { Vec3::X };
            let (mut h, _) = assembly(kind, axis_direction, false);
            move_with_handles(&mut h);
            h.frames(3);
            let axis = h.app.viewport.joint_handles.as_ref().unwrap().axes[0].clone();
            h.app.ui.auto_ortho_faces = false;
            for perspective in [false, true] {
                h.app.ui.perspective = perspective;
                assert_eq!(h.app.view_fov() > 0.0, perspective);
                let mut sizes = Vec::new();
                for distance in [90.0, 200.0, 400.0] {
                    h.app.cam.distance = distance;
                    let proj = projection(&h);
                    let r = radius(&proj, &axis).unwrap();
                    let center = proj.to_screen(axis.origin).unwrap();
                    let arrow = arrows(&proj, &axis, r).pop().unwrap();
                    let size = if axis.angular { center.distance(arrow.shaft[0]) } else { center.distance(*arrow.shaft.last().unwrap()) / 1.3 };
                    assert!((100.0..=145.0).contains(&size), "{kind}, perspective={perspective}, distance={distance}: {size} points");
                    if kind == "slider" {
                        let shaft_length = center.distance(*arrow.shaft.last().unwrap());
                        assert!((145.0..=185.0).contains(&shaft_length), "slider shaft: {shaft_length} points");
                        assert!(hit(&h.app, &proj, arrow.head[0]).is_some());
                    }
                    sizes.push(size);
                }
                assert!(sizes.iter().copied().fold(f32::NEG_INFINITY, f32::max) - sizes.iter().copied().fold(f32::INFINITY, f32::min) < 6.0);
            }
        }
    }

    #[test]
    fn broad_arrowheads_remain_pickable_when_zoomed_in() {
        for kind in ["revolute", "slider"] {
            let (mut h, _) = assembly(kind, Vec3::Z, false);
            if kind == "slider" {
                h.call("ui.view", json!({"view":"iso"}));
            }
            h.app.cam.distance = 90.0;
            move_with_handles(&mut h);
            h.frames(3);
            let axis = h.app.viewport.joint_handles.as_ref().unwrap().axes[0].clone();
            let proj = projection(&h);
            let radius = radius(&proj, &axis).unwrap();
            let arrows = arrows(&proj, &axis, radius);
            assert_eq!(arrows.len(), 2);
            for arrow in arrows {
                let [tip, left, right] = arrow.head;
                assert!(left.distance(right) >= 30.0, "heads must have broad visible shoulders");
                let shoulder = tip + (left - tip) * 0.82 + (right - tip) * 0.08;
                assert!(hit(&h.app, &proj, shoulder).is_some(), "the full visible shoulder must be draggable");
                assert!(start_drag(&mut h.app, &proj, shoulder));
                end_drag(&mut h.app);
            }
        }
    }

    /// Out of the box, Move on a jointed part opens Move/Copy from the ribbon's Move and Move/Copy,
    /// the Browser row's Move/Copy and the view's Move, the same as on an unjointed part, and shows
    /// no joint handles.
    #[test]
    fn move_opens_the_move_panel_on_a_jointed_part_by_default() {
        for kind in ["revolute", "slider", "cylindrical"] {
            let (mut h, _) = assembly(kind, Vec3::Z, false);
            let before = h.app.session.doc.to_json();
            let undo = h.app.session.undo.len();
            let selection = h.app.session.selection.clone();
            // Move/Copy takes the selection into its own picks, so the placement is read first.
            let selected = selected_path(&h.app).unwrap();
            for entry in ["occurrence.move", "solid.move", "context", "viewport"] {
                crate::dialogs::cancel(&mut h.app);
                // Move/Copy on the ribbon reaches a part's placement when the part is selected
                // whole, as from its Browser row.
                h.app.session.selection = if entry == "solid.move" { vec![Sel::Occurrence { path: selected.clone() }] } else { selection.clone() };
                h.frames(2);
                if entry == "context" || entry == "viewport" {
                    // The Browser row's Move/Copy, or Move on the selected face in the view.
                    let (target, id) = if entry == "context" {
                        (crate::context_menu::Target::Occurrence { path: selected.clone() }, "ui.moveOccurrence")
                    } else {
                        (crate::context_menu::Target::Viewport, "occurrence.move")
                    };
                    let item = crate::context_menu::items(&h.app, &target).into_iter().find(|item| item.id == id && item.enabled).unwrap();
                    crate::context_menu::run_item(&mut h.app, &item, Pos2::ZERO);
                } else {
                    h.app.start(entry);
                }
                h.frames(2);
                assert!(h.app.viewport.joint_handles.is_none(), "{kind} {entry}: no handles");
                assert!(h.app.menu.joint_move_warning.is_none(), "{kind} {entry}: no handle warning");
                assert!(crate::dialogs_move::moving(&h.app).is_some(), "{kind} {entry}: Move/Copy opens on the component");
                assert_eq!(h.app.session.doc.to_json(), before, "{kind} {entry}: opening Move changes nothing");
                assert_eq!(h.app.session.undo.len(), undo);
            }
        }
    }

    /// The Move/Copy panel names the joint that holds the part and offers its Joint Handles button
    /// for a jointed part only. The button is for this move: nothing is kept, so Move opens the
    /// panel again next time.
    #[test]
    fn the_joint_handles_button_is_for_one_move_of_a_jointed_part() {
        let (mut h, joint) = assembly("revolute", Vec3::Z, false);
        let selection = h.app.session.selection.clone();
        h.app.start("occurrence.move");
        h.frames(3);
        {
            let d = h.app.dialog.as_ref().unwrap();
            let crate::dialogs_move::MoveConstraint::SingleJoint(j) = crate::dialogs_move::constraint(&h.app, d) else {
                panic!("one joint holds the arm")
            };
            assert_eq!(j.joint_name, "Guide", "the panel names the joint");
        }
        assert!(crate::scenario::rect_of("dialog:joint_handles").is_some(), "offered for a jointed part");
        h.step(&json!({"click":{"handle":"dialog:joint_handles"}})).unwrap();
        h.frames(3);
        assert!(visible(&h.app) && crate::dialogs_move::moving(&h.app).is_none());
        close(&mut h.app);
        h.app.session.selection = selection.clone();
        h.app.start("occurrence.move");
        h.frames(3);
        assert!(!visible(&h.app), "nothing is kept: Move opens the panel again");
        assert!(crate::dialogs_move::moving(&h.app).is_some());
        // A part no joint holds has no joint to move along: no button.
        crate::dialogs::cancel(&mut h.app);
        h.app.run("joint.delete", json!({"joint": joint})).unwrap();
        h.app.session.selection = selection;
        h.app.start("occurrence.move");
        h.frames(3);
        assert!(crate::dialogs_move::moving(&h.app).is_some());
        assert!(crate::scenario::rect_of("dialog:joint_handles").is_none(), "no button for a free part");
    }

    #[test]
    fn tools_near_and_far_fields_edit_coarse_and_fine_without_ordering_them() {
        for theme in ["light", "dark"] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.call("ui.prefs", json!({"language":"en","theme":theme,"open":"Tools"}));
            for (query, key, text, expected) in
                [("Near-axis step", "joint_rotation_coarse", "0.025", (0.025, 0.1)), ("Far-axis step", "joint_rotation_fine", "12.5", (0.025, 12.5))]
            {
                h.app.prefs_window.shell.filter = query.into();
                h.frames(5);
                let target = format!("prefs:{key}");
                crate::prefs::reveal_preference(&mut h, &target);
                h.step(&json!({"click":{"handle":target},"double":true})).unwrap();
                h.step(&json!({"key":"A","cmd":true})).unwrap();
                h.step(&json!({"text":text})).unwrap();
                h.step(&json!({"key":"Enter"})).unwrap();
                assert_eq!((h.app.preferences.joint_rotation_coarse, h.app.preferences.joint_rotation_fine), expected, "{theme}: {query}");
            }
            h.call("ui.prefs", json!({"button":"apply"}));
            h.call("ui.prefs", json!({"button":"defaults"}));
            assert_eq!((h.app.preferences.joint_rotation_coarse, h.app.preferences.joint_rotation_fine), (10.0, 0.1));
            h.call("ui.prefs", json!({"button":"cancel"}));
            assert_eq!((h.app.preferences.joint_rotation_coarse, h.app.preferences.joint_rotation_fine), (0.025, 12.5));
        }
    }

    /// The joint step sizes survive a save and refuse bad values; files without them read the
    /// defaults. A file saved with the old handles setting still reads.
    #[test]
    fn precision_settings_persist_validate_and_read_old_preferences() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        for key in ["joint_rotation_coarse", "joint_rotation_fine"] {
            for bad in [json!(0), json!(-1), json!(181), json!("broken"), json!(null)] {
                assert!(crate::prefs::set(&mut app, &json!({key:bad})).is_err());
            }
        }
        crate::prefs::set(&mut app, &json!({"joint_rotation_coarse":12.5,"joint_rotation_fine":0.25})).unwrap();
        let stored = serde_json::to_value(&app.preferences).unwrap();
        let read = crate::prefs::lenient(&stored);
        assert_eq!((read.joint_rotation_coarse, read.joint_rotation_fine), (12.5, 0.25));
        let old = crate::prefs::lenient(&json!({}));
        assert_eq!((old.joint_rotation_coarse, old.joint_rotation_fine), (10., 0.1));
        let older = crate::prefs::lenient(&json!({"assembly_move_handles": true, "joint_rotation_coarse": 12.5}));
        assert_eq!(older.joint_rotation_coarse, 12.5, "the setting that is gone doesn't spoil the rest");
        let invalid = crate::prefs::lenient(&json!({"joint_rotation_coarse":0,"joint_rotation_fine":-3}));
        assert_eq!((invalid.joint_rotation_coarse, invalid.joint_rotation_fine), (10., 0.1));
    }
    /// Two boards held by two planar joints whose faces can never meet (the yellow front against
    /// the red top, #10331): the second joint can't close its loop, so Move names it instead of
    /// saying the part has no movable axis.
    #[test]
    fn blocked_move_names_a_conflicting_joint_of_the_part() {
        let mut h = harness();
        for (name, y) in [("Yellow", 0), ("Red", 300)] {
            h.app.run("component.activate", json!({"component":"root"})).unwrap();
            h.app.run("component.create", json!({"name":name,"grounded":false})).unwrap();
            h.app.run("solid.box", json!({"length":400,"width":100,"height":20,"corner":[0,y,0]})).unwrap();
        }
        h.app.run("component.activate", json!({"component":"root"})).unwrap();
        h.app.run("occurrence.ground", json!({"occurrence":"Yellow:1","grounded":true})).unwrap();
        let planar = |name: &str, a: [i32; 3], b: [i32; 3]| json!({"type":"planar","a":{"occurrence":"Yellow","face":a},"b":{"occurrence":"Red","face":b},"name":name});
        h.app.run("joint.create", planar("Top", [200, 50, 20], [200, 350, 0])).unwrap();
        h.app.run("joint.create", planar("Front", [200, 0, 10], [200, 50, 40])).unwrap();
        let solved = joints::solve(&h.app.session.doc, &h.app.session.model.state());
        let conflicting: Vec<_> = solved.conflicts.iter().map(|(_, name, _)| name.as_str()).collect();
        assert!(!conflicting.is_empty(), "the scenario must conflict: {:?}", solved.conflicts);
        let component = h.app.session.doc.find_component("Red").unwrap();
        let world = h.app.session.world_state().unwrap();
        let body = world.bodies.iter().find(|b| h.app.session.doc.model_body_component(b) == component).unwrap().name.clone();
        h.app.session.selection = vec![Sel::Body { name: body }];
        h.frames(3);
        h.step(&json!({"click":{"handle":"tab:ASSEMBLE"}})).unwrap();
        h.step(&json!({"click":{"handle":"button:occurrence.move"}})).unwrap();
        h.frames(3);
        assert!(h.app.menu.joint_move_warning.is_none(), "Move opens Move/Copy, which says itself why the part is held");
        assert!(crate::dialogs_move::moving(&h.app).is_some());
        // Asked for the joint handles there, Move finds no axis: the warning names the joint that
        // disagrees, and the request is used up rather than asked again every frame.
        crate::dialogs_move::ask_handles(h.app.dialog.as_mut().unwrap());
        h.frames(3);
        let blocked = h.app.menu.joint_move_warning.clone().expect("Move must be blocked");
        assert!(crate::dialogs_move::take_handles_request(&mut h.app).is_none());
        assert_eq!(blocked.part, "Red:1");
        assert_eq!(blocked.conflicts, conflicting);
        let reason = blocked.reason(&h.app);
        assert!(reason.contains("conflicts") && conflicting.iter().all(|n| reason.contains(n)), "{reason}");
        assert_ne!(reason, h.app.tr_by_id("joint_move.fixed"));
        assert!(crate::scenario::rect_of("dialog:window").is_some());
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        h.frames(2);
        assert!(h.app.menu.joint_move_warning.is_none());
        // Without the conflicting joint the part moves again.
        for name in conflicting {
            let id = h.app.session.doc.assembly.joints.iter().find(|j| j.name == name).unwrap().id;
            h.app.run("joint.delete", json!({"joint":id})).unwrap();
        }
        h.frames(2);
        crate::dialogs::cancel(&mut h.app);
        let red = h.app.session.doc.occurrences.iter().find(|o| o.name == "Red:1").unwrap().id;
        h.app.session.selection = vec![Sel::Occurrence { path: vec![red] }];
        move_with_handles(&mut h);
        assert!(h.app.menu.joint_move_warning.is_none());
        assert!(visible(&h.app));
    }

    /// Move on a part its joints don't let move changes nothing: a rigid, a 0..0 limited or a
    /// parameter-driven joint opens Move/Copy, whose own joint check decides, and a grounded part
    /// gets the warning that it can't move.
    #[test]
    fn move_on_a_part_that_cannot_move_changes_nothing() {
        for reason in ["rigid", "grounded", "limited", "parameter"] {
            let (mut h, joint) = assembly(if reason == "rigid" { "rigid" } else { "revolute" }, Vec3::Z, false);
            match reason {
                "grounded" => {
                    h.app.run("occurrence.ground", json!({"occurrence":"Arm:1","grounded":true})).unwrap();
                }
                "limited" => {
                    h.app.run("joint.limits", json!({"joint":joint,"min":0,"max":0})).unwrap();
                }
                "parameter" => {
                    h.app.run("parameters.add", json!({"name":"MoveAngle","expression":"0 deg"})).unwrap();
                    h.app.run("joint.delete", json!({"joint":joint})).unwrap();
                    let at = |name: &str| json!({"occurrence":name,"point":[0,0,5],"z":[0,0,1]});
                    h.app
                        .run("joint.create", json!({"type":"revolute","a":at("Base"),"b":at("Arm"),"flip":true,"angle":0,"values":["MoveAngle"]}))
                        .unwrap();
                }
                _ => {}
            }
            h.frames(3);
            let before = h.app.session.doc.to_json();
            let undo = h.app.session.undo.len();
            h.step(&json!({"click":{"handle":"tab:ASSEMBLE"}})).unwrap();
            h.step(&json!({"click":{"handle":"button:occurrence.move"}})).unwrap();
            h.frames(3);
            assert!(h.app.viewport.joint_handles.is_none(), "{reason}: no handles");
            if reason == "grounded" {
                // It used to be cleared in the next frame while the handles were off, so Move
                // seemed to do nothing.
                assert!(h.app.menu.joint_move_warning.is_some(), "{reason}: the warning");
                assert!(crate::scenario::rect_of("dialog:window").is_some(), "{reason}: the warning is shown");
                assert!(crate::dialogs_move::moving(&h.app).is_none());
                h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
                h.frames(2);
                assert!(h.app.menu.joint_move_warning.is_none(), "{reason}: OK dismisses it");
            } else {
                assert!(h.app.menu.joint_move_warning.is_none(), "{reason}: no handle warning");
                assert!(crate::dialogs_move::moving(&h.app).is_some(), "{reason}: Move/Copy opens and checks the joint itself");
            }
            assert_eq!(h.app.session.doc.to_json(), before, "{reason}: nothing moved");
            assert_eq!(h.app.session.undo.len(), undo);
        }
    }

    #[test]
    fn handle_drag_uses_drag_preview_and_applies_one_drive_on_release() {
        let (mut h, _) = assembly("slider", Vec3::X, false);
        move_with_handles(&mut h);
        h.frames(3);
        let a = h.app.viewport.joint_handles.as_ref().unwrap().axes[0].clone();
        let proj = projection(&h);
        let r = radius(&proj, &a).unwrap();
        let start = a.origin + a.axis * r * 0.7;
        let from = proj.to_screen(start).unwrap();
        let to = proj.to_screen(start + a.axis * 10.).unwrap();
        let before_doc = h.app.session.doc.clone();
        let undo = h.app.session.undo.len();
        pointer(&mut h, from, true);
        move_to(&mut h, to);
        assert!(active(&h.app));
        assert!(began_on(&h.app).is_some(), "handle drag must use Shown preview frames");
        assert!(h.app.session.drag_preview.is_some(), "drag_preview must hold the previewed moves");
        assert!(Arc::ptr_eq(&h.app.session.doc, &before_doc), "live document must stay untouched mid-drag");
        assert!(
            h.app.highlighted().iter().all(|s| matches!(s, Sel::Body { .. } | Sel::Occurrence { .. })),
            "face selection promotes to body during handle drag so GPU motions stay active: {:?}",
            h.app.highlighted()
        );
        pointer(&mut h, to, false);
        assert!(!active(&h.app));
        assert!(h.app.session.drag_preview.is_none());
        assert!(!Arc::ptr_eq(&h.app.session.doc, &before_doc), "release applies the drive to the live document");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the whole handle drag");
    }

    /// A handle's release that takes long to compute lands as a part drag's does
    /// ([`crate::joint_drag::release`]): the last frame stays, the handles come back with it.
    #[test]
    fn a_slow_handle_release_computes_off_the_window_thread() {
        let (mut h, joint) = assembly("slider", Vec3::X, false);
        move_with_handles(&mut h);
        h.frames(3);
        let a = h.app.viewport.joint_handles.as_ref().unwrap().axes[0].clone();
        let proj = projection(&h);
        let start = a.origin + a.axis * radius(&proj, &a).unwrap() * 0.7;
        let (from, to) = (proj.to_screen(start).unwrap(), proj.to_screen(start + a.axis * 10.).unwrap());
        let value = |h: &Harness| joints::joint_values(&h.app.session.doc.assembly).get(&joint).and_then(|q| q.first()).copied();
        let (undo, at_rest) = (h.app.session.undo.len(), value(&h));
        pointer(&mut h, from, true);
        move_to(&mut h, to);
        let (gate, held) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(held)));
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        pointer(&mut h, to, false);
        h.frames(2);
        assert!(h.app.released.is_some() && !active(&h.app) && !visible(&h.app));
        assert!(h.app.session.drag_preview.is_some(), "the last frame stays shown");
        assert_eq!(value(&h), at_rest);
        gate.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.released.is_some() {
            assert!(std::time::Instant::now() < deadline, "the release did not land");
            std::thread::sleep(std::time::Duration::from_millis(1));
            h.frame();
        }
        assert!(h.app.session.drag_preview.is_none() && visible(&h.app));
        assert_ne!(value(&h), at_rest);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        let moved = &h.app.viewport.joint_handles.as_ref().unwrap().axes[0];
        assert!(moved.origin.dist(a.origin) > 1.0, "the handles stand where the part now is");
    }

    /// The turn of a planar joint by its handle computes off the window thread as well.
    #[test]
    fn a_slow_planar_turn_computes_off_the_window_thread() {
        let (mut h, joint) = assembly("planar", Vec3::Z, false);
        move_with_handles(&mut h);
        h.frames(3);
        let axis = h.app.viewport.joint_handles.as_ref().unwrap().axes.iter().find(|a| a.angular).unwrap().clone();
        let r = radius(&projection(&h), &axis).unwrap();
        let (from, to) = (angle_point(&h, &axis, r, 135.), angle_point(&h, &axis, r, 175.));
        let value = |h: &Harness| joints::joint_values(&h.app.session.doc.assembly)[&joint][2].to_degrees();
        let (undo, at_rest) = (h.app.session.undo.len(), value(&h));
        pointer(&mut h, from, true);
        move_to(&mut h, to);
        let (gate, held) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(held)));
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        pointer(&mut h, to, false);
        h.frames(2);
        assert!(h.app.released.is_some() && !active(&h.app) && !visible(&h.app));
        assert!(h.app.session.drag_preview.is_some(), "the last frame stays shown");
        assert_eq!(value(&h), at_rest);
        gate.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.released.is_some() {
            assert!(std::time::Instant::now() < deadline, "the release did not land");
            std::thread::sleep(std::time::Duration::from_millis(1));
            h.frame();
        }
        assert!(h.app.session.drag_preview.is_none() && visible(&h.app));
        assert!(((value(&h) - at_rest).abs() - 40.).abs() < 1., "{}", value(&h));
        assert_eq!(h.app.session.undo.len(), undo + 1);
        let mode = h.app.viewport.joint_handles.as_ref().unwrap();
        assert!(Arc::ptr_eq(&mode.doc, &h.app.session.doc), "the handles stand where the part now is");
    }

    /// Undo during a handle drag whose frames run on the design (contact sets on) takes the drag
    /// back and ends it, and the edit before the drag keeps its own undo step. That edit is a new
    /// parameter, or hiding the joint, which leaves the design as it was: its undo step goes back
    /// to the same design as the drag's, and used to pass for the drag's own, so the drag went on
    /// inside it and one more undo took back both.
    #[test]
    fn undo_during_a_handle_drag_on_the_design_leaves_the_edit_before_it_alone() {
        for hide in [false, true] {
            let (mut h, joint) = assembly("slider", Vec3::X, false);
            h.app.run("contact.enable_sets", json!({"enabled":true})).unwrap();
            let (design, shown_before) = (h.app.session.doc.clone(), h.app.session.visibility.clone());
            if hide {
                h.app.run("browser.visibility", json!({"items":["Guide"],"visible":false})).unwrap();
                assert!(Arc::ptr_eq(&design, &h.app.session.doc), "hiding leaves the design as it was");
                assert_ne!(h.app.session.visibility, shown_before, "the joint is hidden");
            } else {
                h.app.run("parameters.add", json!({"name":"width","expression":"10 mm"})).unwrap();
            }
            move_with_handles(&mut h);
            h.frames(3);
            let a = h.app.viewport.joint_handles.as_ref().unwrap().axes[0].clone();
            let proj = projection(&h);
            let r = radius(&proj, &a).unwrap();
            let start = a.origin + a.axis * r * 0.7;
            let (from, to, halfway) =
                (proj.to_screen(start).unwrap(), proj.to_screen(start + a.axis * 10.).unwrap(), proj.to_screen(start + a.axis * 5.).unwrap());
            let value = |h: &Harness| joints::joint_values(&h.app.session.doc.assembly).get(&joint).and_then(|q| q.first()).copied();
            let (before, undo, at_rest) = (h.app.session.doc.clone(), h.app.session.undo.len(), value(&h));
            pointer(&mut h, from, true);
            move_to(&mut h, to);
            assert!(active(&h.app) && began_on(&h.app).is_none(), "the drag's frames run on the design ({hide})");
            assert!(!Arc::ptr_eq(&h.app.session.doc, &before), "a frame moved the part ({hide})");
            assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag ({hide})");
            h.app.run("edit.undo", json!({})).unwrap();
            assert!(Arc::ptr_eq(&h.app.session.doc, &before), "the undo took the drag back ({hide})");
            move_to(&mut h, halfway);
            pointer(&mut h, halfway, false);
            assert_eq!(h.app.session.undo.len(), undo, "no undo step was added after the undo ({hide})");
            assert_eq!(value(&h), at_rest, "nothing moved the part after the undo ({hide})");
            assert!(Arc::ptr_eq(&h.app.session.doc, &before), "nor changed the design ({hide})");
            assert!(!active(&h.app), "the undo ended the drag ({hide})");
            h.app.run("edit.undo", json!({})).unwrap();
            assert!(!h.app.session.doc.params.iter().any(|p| p.name == "width"), "the next undo takes back that edit ({hide})");
            assert_eq!(h.app.session.visibility, shown_before, "the next undo takes back that edit ({hide})");
            assert_eq!(value(&h), at_rest, "and only that edit ({hide})");
        }
    }

    /// A handle drag on the design sends its frames with `frame`: a box whose height reads the
    /// slider's named value stays as it was while the part moves, the release builds it once for
    /// where the drag ended, and the drag is one undo step on top of the edit before it.
    #[test]
    fn a_handle_drag_on_the_design_leaves_what_reads_the_joint_value_until_the_release() {
        let (mut h, joint) = assembly("slider", Vec3::X, false);
        let selection = h.app.session.selection.clone();
        h.app.run("parameters.name_joint_value", json!({"joint":joint,"name":"slide"})).unwrap();
        h.app.run("component.create", json!({"name":"Reader"})).unwrap();
        h.app.run("solid.box", json!({"length":4,"width":4,"height":"slide + 1 mm","corner":[100,0,0],"body_name":"Reader"})).unwrap();
        h.app.run("component.activate", json!({"component":"root"})).unwrap();
        h.app.run("contact.enable_sets", json!({"enabled":true})).unwrap();
        h.app.session.selection = selection;
        move_with_handles(&mut h);
        h.frames(3);
        let a = h.app.viewport.joint_handles.as_ref().unwrap().axes[0].clone();
        let proj = projection(&h);
        let r = radius(&proj, &a).unwrap();
        let start = a.origin + a.axis * r * 0.7;
        let (from, to) = (proj.to_screen(start).unwrap(), proj.to_screen(start + a.axis * 10.).unwrap());
        let value = |h: &Harness| joints::joint_values(&h.app.session.doc.assembly).get(&joint).and_then(|q| q.first()).copied();
        let reader = |h: &Harness| h.app.session.model.state().body("Reader").and_then(|b| b.volume()).unwrap_or(f64::NAN);
        let (undo, at_rest, volume) = (h.app.session.undo.len(), value(&h), reader(&h));
        assert!(volume.is_finite(), "the reader is built");
        pointer(&mut h, from, true);
        move_to(&mut h, to);
        assert!(active(&h.app) && began_on(&h.app).is_none(), "the drag's frames run on the design");
        assert_ne!(value(&h), at_rest, "a frame moved the part");
        assert!((reader(&h) - volume).abs() < 1e-9, "the reader stays as it was while the drag runs: {} -> {}", volume, reader(&h));
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
        pointer(&mut h, to, false);
        assert!(!active(&h.app), "the release ends the drag");
        let moved = value(&h).unwrap_or(f64::NAN) - at_rest.unwrap_or(f64::NAN);
        let released = reader(&h);
        assert!((released - volume - 16.0 * moved).abs() < 1e-6, "the release builds the reader once for the value: {volume} -> {released}");
        assert_eq!(h.app.session.undo.len(), undo + 1, "the release adds no step");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(value(&h), at_rest, "undo takes the drag back");
        assert!((reader(&h) - volume).abs() < 1e-9, "and the reader with it");
        assert!(h.app.session.doc.find_component("Reader").is_some(), "and only the drag");
    }

    /// Two flexible occurrences of one hinge design, both held still: `hinge:1` where its design
    /// has it and `hinge:2` 100 mm along Y. In the design an arm, the box (0, 8, 5)..(30, 12, 9),
    /// turns on a base about Z through (0, 10). Returns the two occurrences, the arm's own
    /// occurrence, which is in both, and the folder of the design files.
    fn two_hinges(name: &str) -> (Harness, u64, u64, u64, std::path::PathBuf) {
        let folder = std::env::temp_dir().join(format!("solidcraft-joint-handles-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let (base_file, arm_file, hinge_file) = (folder.join("base.sc"), folder.join("arm.sc"), folder.join("hinge.sc"));
        for (file, size, body) in [(&base_file, [40, 20, 5], "Base"), (&arm_file, [30, 4, 4], "Arm")] {
            let mut part = solidcraft_engine_app::session();
            part.execute("solid.box", &json!({"length": size[0], "width": size[1], "height": size[2], "body_name": body})).unwrap();
            part.execute("file.save", &json!({"path": file})).unwrap();
        }
        let mut design = solidcraft_engine_app::session();
        design.execute("component.insert_design", &json!({"path": base_file})).unwrap();
        design.execute("component.insert_design", &json!({"path": arm_file, "translate": [0, 8, 5]})).unwrap();
        let origin = |part: &str| json!({"occurrence": part, "point": [0, 10, 7], "z": [0, 0, 1]});
        let joint = json!({"type": "revolute", "name": "Hinge", "flip": true, "limits": [[-90, 90]], "a": origin("base"), "b": origin("arm")});
        design.execute("joint.create", &joint).unwrap();
        design.execute("file.save", &json!({"path": hinge_file})).unwrap();
        let mut h = harness();
        let one = h.app.run("component.insert_design", json!({"path": hinge_file, "flexible": true})).unwrap()["occurrence"].as_u64().unwrap();
        let again = json!({"path": hinge_file, "reuse": true, "translate": [0, 100, 0], "flexible": true});
        let two = h.app.run("component.insert_design", again).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("occurrence.ground", json!({"occurrence": two, "grounded": true})).unwrap();
        let doc = &h.app.session.doc;
        let arm = doc.find_component("arm").and_then(|c| doc.occurrence_of(c)).map(|o| o.id).unwrap();
        h.frames(4);
        (h, one, two, arm, folder)
    }

    /// The name the world shows the body of the placement `path` under: a pick of that copy.
    fn body_at(h: &Harness, path: &[u64]) -> String {
        let s = &h.app.session;
        let placed = s.doc.body_frames_with_source(&s.model.state());
        placed.into_iter().find(|(_, _, _, at, _)| at.as_slice() == path).map(|(world, ..)| world).unwrap()
    }

    /// Inside a linked subassembly an occurrence is in every occurrence of the subassembly, each
    /// with its own copy. Move is for the copy picked: the handles are that copy's, and they go
    /// when the same occurrence is picked in another copy, as they do for another part.
    #[test]
    fn move_handles_are_for_the_copy_picked_and_go_when_another_copy_is_picked() {
        let (mut h, one, two, arm, folder) = two_hinges("copy");
        h.app.session.selection = vec![Sel::Body { name: body_at(&h, &[two, arm]) }];
        move_with_handles(&mut h);
        h.frames(3);
        let mode = h.app.viewport.joint_handles.as_ref().unwrap();
        assert_eq!(mode.path, [two, arm]);
        // The second hinge's own joint: about Z through (0, 110), its design's (0, 10) moved
        // 100 mm along Y with the occurrence.
        assert_eq!(mode.axes.len(), 1, "{:?}", mode.axes);
        let axis = &mode.axes[0];
        assert!(axis.angular && axis.origin.x.abs() < 1e-6 && (axis.origin.y - 110.0).abs() < 1e-6, "{axis:?}");
        h.app.session.selection = vec![Sel::Body { name: body_at(&h, &[one, arm]) }];
        h.frames(2);
        assert!(h.app.viewport.joint_handles.is_none(), "the handles of the copy picked before must not stay for this one");
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Move opens the handles itself for a part of a flexible linked subassembly: Move/Copy can't
    /// place it (it sits where its design has it), and the handles are the only way to move the
    /// copy picked. They stay while it is picked, and go when another copy is.
    #[test]
    fn move_opens_the_handles_where_move_copy_cannot_place_the_part() {
        let (mut h, one, two, arm, folder) = two_hinges("fallback");
        let picked = vec![Sel::Body { name: body_at(&h, &[two, arm]) }];
        h.app.session.selection = picked.clone();
        let item = crate::context_menu::items(&h.app, &crate::context_menu::Target::Occurrence { path: vec![two, arm] })
            .into_iter()
            .find(|i| i.id == "ui.moveOccurrence")
            .unwrap();
        assert!(!item.enabled, "Move/Copy can't place a part of a linked subassembly");
        move_with_handles(&mut h);
        h.frames(3);
        assert!(h.app.menu.joint_move_warning.is_none(), "no warning: the part can move");
        assert!(crate::dialogs_move::moving(&h.app).is_none());
        let mode = h.app.viewport.joint_handles.as_ref().expect("the handles open, with the setting off");
        assert_eq!((mode.path.clone(), mode.axes.len()), (vec![two, arm], 1));
        h.app.session.selection = vec![Sel::Body { name: body_at(&h, &[one, arm]) }];
        h.frames(2);
        assert!(h.app.viewport.joint_handles.is_none(), "they go when another copy is picked");
        h.app.session.selection = picked;
        h.frames(2);
        assert!(h.app.viewport.joint_handles.is_none(), "and don't come back by themselves");
        let _ = std::fs::remove_dir_all(folder);
    }

    /// #32129: a slide's handle moves with the part. It is painted after the pointer has moved the
    /// part on, so it was drawn where the part goes next, a frame ahead of the part. The drag shown
    /// and run on the design (contact sets on).
    #[test]
    fn a_dragged_handle_stays_on_the_part() {
        for live in [false, true] {
            let (mut h, joint) = assembly("slider", Vec3::X, false);
            h.app.run("contact.enable_sets", json!({"enabled":live})).unwrap();
            move_with_handles(&mut h);
            h.frames(3);
            let name = format!("joint-move:{joint}:0");
            let from = crate::scenario::handle_at(&name).expect("the handle is drawn");
            pointer(&mut h, from, true);
            move_to(&mut h, from + vec2(12.0, 0.0));
            // The joint's own point on the part, wherever the part stands.
            let part = |h: &Harness, world: &Mat| projection(h).to_screen(apply_point(world, Vec3::new(0., 0., 5.))).unwrap();
            let start = part(&h, &drag_data(&h).world);
            let mut moved = 0;
            for k in 3..=10 {
                let painted = part(&h, &drag_data(&h).last_world);
                h.frame_with(vec![egui::Event::PointerMoved(from + vec2(6.0 * k as f32, 0.0))]);
                let handle = crate::scenario::handle_at(&name).expect("the handle is drawn");
                // The handle went as far as the part had when the frame drew it.
                let (went, part_went) = (handle - from, painted - start);
                assert!((went - part_went).length() < 0.05, "live={live}, step {k}: the handle went {went:?}, the part {part_went:?}");
                if part(&h, &drag_data(&h).last_world).distance(painted) > 1.0 {
                    moved += 1;
                }
            }
            assert!(moved > 5, "live={live}: the part moved in only {moved} of 8 frames");
            pointer(&mut h, from + vec2(60.0, 0.0), false);
        }
    }

    #[test]
    fn rotation_handles_stay_the_same_size_off_centre() {
        let (mut h, _, two, arm, folder) = two_hinges("radius");
        h.app.session.selection = vec![Sel::Body { name: body_at(&h, &[two, arm]) }];
        h.call("ui.view", json!({"view":"top"}));
        move_with_handles(&mut h);
        h.frames(3);
        let axis = h.app.viewport.joint_handles.as_ref().unwrap().axes[0].clone();
        let (right, up, _) = h.app.cam.basis();
        h.app.ui.auto_ortho_faces = false;
        for perspective in [false, true] {
            h.app.ui.perspective = perspective;
            h.app.cam.target = axis.origin - right * 16.0 - up * 23.0;
            for distance in [90.0, 200.0, 400.0] {
                h.app.cam.distance = distance;
                let proj = projection(&h);
                assert_eq!(proj.cam.fov > 0.0, perspective);
                let center = proj.to_screen(axis.origin).unwrap();
                assert!(proj.rect.contains(center) && center.distance(proj.rect.center()) > 20.0);
                let r = radius(&proj, &axis).unwrap();
                let arrow = arrows(&proj, &axis, r).pop().unwrap();
                let size = center.distance(arrow.shaft[0]);
                assert!((size - 128.0).abs() < 0.1, "perspective={perspective}, distance={distance}: {size} points");
            }
        }
        let _ = std::fs::remove_dir_all(folder);
    }
}

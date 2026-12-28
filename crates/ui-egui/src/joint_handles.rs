//! Explicit assembly Move: only the selected part's allowed joint axes are shown. Distances
//! and angles are relative to the current drag, and each drag is one cancellable undo step.
pub(crate) mod offsets;
use cad_geom::det::DetMath;
use cad_values::Vec3;
use solidcraft_engine::geom::prelude::*;
use solidcraft_manipulation::{Resolver, Sample, Snap};
use solidcraft_ui_intent::{
    NodeId,
    manipulation::{Binding, Candidate, Datum, ManipulationSet, Motion, Operation, TurnDomain},
};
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
    world: Mat,
    last_world: Mat,
    view: u64,
    projection: Proj,
    travel: Resolver,
    anchor_raw: f64,
    anchor_value: f64,
    fine: bool,
    actual: f64,
    frames: Frames,
}

#[derive(Clone, Debug)]
enum Frames {
    /// Each frame is solved on the drag's own copy of the design and shown via GPU motions; the
    /// release applies the last value as one `joint.drive`.
    Shown(Box<Shown>),
    /// Each frame runs `joint.drive` directly on the live design (e.g. with contact sets on).
    Applied { step: Option<Arc<Document>>, checkpoint: Option<u64> },
}

#[derive(Clone, Debug)]
struct Shown {
    design: Arc<Document>,
    world: Arc<ModelState>,
    pending: BTreeMap<u64, Mat>,
    pose: Document,
    last_value: Option<f64>,
}

fn on_the_design(app: &SolveApp) -> bool {
    let s = &app.session;
    s.doc.assembly.contact_enabled || !s.pending_moves.is_empty() || (s.active_component != 0 && s.active_occurrence_path.is_some())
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

/// Both Assemble > Move and the context menu enter here; picking a face alone never does.
pub(crate) fn begin(app: &mut SolveApp, occurrence: u64) -> bool {
    close(app);
    if !app.preferences.assembly_move_handles || app.session.active_sketch.is_some() || app.applying.is_some() {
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
        // Keep the rotation ring on the selected face's depth, on the true joint axis.
        for a in &mut self.axes {
            a.origin += a.axis * (anchor - a.origin).dot(a.axis);
        }
        self.doc = app.session.doc.clone();
    }
}

/// A new selection or changed constraints must not leave handles for a stale part or pose.
pub(crate) fn sync(app: &mut SolveApp) {
    if !app.preferences.assembly_move_handles {
        close(app);
        return;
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
    if begin(app, occurrence) {
        return;
    }
    let jointed = app.session.doc.assembly.joints.iter().any(|j| !j.suppressed && (j.a.occurrence == occurrence || j.b.occurrence == occurrence));
    if (!app.preferences.assembly_move_handles || !jointed)
        && let Some(path) = selected_path(app)
        && let Some(item) = crate::context_menu::items(app, &crate::context_menu::Target::Occurrence { path })
            .into_iter()
            .find(|i| i.id == "ui.moveOccurrence" && i.enabled)
    {
        crate::context_menu::run_item(app, &item, Pos2::ZERO);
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
        && !app.home.open
}

pub(crate) fn active(app: &SolveApp) -> bool {
    app.viewport.joint_handles.as_ref().is_some_and(|m| m.drag.is_some())
}

/// Replacing the tool or disabling handles finishes motion at the last reached pose.
pub(crate) fn close(app: &mut SolveApp) {
    app.menu.joint_move_warning = None;
    if active(app) {
        end_drag(app);
    }
    app.viewport.joint_handles = None;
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
            Frames::Shown(_) => {}
            Frames::Applied { step, checkpoint } => {
                // Never restore a checkpoint over a replacement design or
                // undo somebody else's edit after our last live frame.
                let owned = Arc::ptr_eq(&mode.doc, &app.session.doc)
                    && step.as_ref().is_none_or(|doc| app.session.undo.last().is_some_and(|s| Arc::ptr_eq(&s.doc, doc)));
                if let Some(checkpoint) = checkpoint {
                    let _ = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint":checkpoint,"forget":!owned}));
                } else if owned && step.is_some() {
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

fn sample(proj: &Proj, p: Pos2) -> Sample {
    let (eye, dir) = proj.ray(p);
    Sample::Ray { origin: eye.into(), direction: dir.into() }
}

/// Resolve signed travel from the grab. This displacement of an allowed
/// degree of freedom is independent of the joint's rest offsets.
fn drive(a: &joints::MotionAxis, proj: &Proj, at: Pos2) -> Option<Resolver> {
    let ray = sample(proj, at);
    let pivot = a.origin.into();
    let axis = a.axis.into();
    let reference = NodeId::new(format!("joint/j_{}/axis_{}", a.joint, a.index)).ok()?;
    let datum = Datum::joint(reference, pivot);
    let id = NodeId::new("joint/drive").ok()?;
    let field = NodeId::new("joint/travel").ok()?;
    let (motion, binding, initial) = if a.angular {
        if ray.turn_radius(pivot, axis)? < mm_per_px(proj, a.origin)? * 6. {
            return None;
        }
        (Motion::Turn { angle: field.clone(), axis, domain: TurnDomain::Accumulated }, Binding::angle(field), Candidate::Turn(0.))
    } else {
        (Motion::Span { length: field.clone(), direction: axis }, Binding::length(field), Candidate::Span(0.))
    };
    let set = ManipulationSet::new(vec![binding], vec![Operation { id: id.clone(), datum, motion }]);
    Resolver::begin(&set, &id, initial, ray).ok()
}

/// Starts a drag when `p` is on a handle: keeps the joint's value, where the part stands and
/// where on the handle the pointer took hold, with a checkpoint for `cancel` to go back to.
/// False when no drag starts.
pub(crate) fn start_drag(app: &mut SolveApp, proj: &Proj, p: Pos2) -> bool {
    let view = app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id);
    if active(app) || view != crate::view_windows::focused_view(app) {
        return false;
    }
    let Some(axis) = hit(app, proj, p) else { return false };
    let initial = joints::joint_values(&app.session.doc.active_assembly().assembly).get(&axis.joint).and_then(|q| q.get(axis.index)).copied();
    let Some(initial) = initial else { return false };
    let Some(travel) = drive(&axis, proj, p) else { return false };
    let frames = if on_the_design(app) {
        let checkpoint = app.session.execute("edit.checkpoint", &json!({})).ok().and_then(|v| v["checkpoint"].as_u64());
        Frames::Applied { step: None, checkpoint }
    } else {
        let s = &app.session;
        Frames::Shown(Box::new(Shown {
            design: s.doc.clone(),
            world: crate::open_meshing::session_world(s),
            pending: s.pending_moves.clone(),
            pose: (*s.doc).clone(),
            last_value: None,
        }))
    };
    app.viewport.hover = None;
    let Some(mode) = app.viewport.joint_handles.as_mut() else { return false };
    let world = placed_world(&app.session.doc, mode.occurrence, &mode.path);
    mode.drag = Some(Drag {
        axis,
        initial,
        world,
        last_world: world,
        view,
        projection: *proj,
        travel,
        anchor_raw: 0.0,
        anchor_value: 0.0,
        fine: false,
        actual: 0.0,
        frames,
    });
    true
}

impl Drag {
    fn amount(&mut self, point: Pos2, coarse: f64, fine: f64) -> Option<f64> {
        let ray = sample(&self.projection, point);
        if !self.axis.angular {
            let Candidate::Span(n) = self.travel.resolve(ray, Snap::Free).ok()? else { return None };
            return Some(n);
        }
        let distance = ray.turn_radius(self.axis.origin.into(), self.axis.axis.into())?;
        let radius = radius(&self.projection, &self.axis)?;
        if distance < mm_per_px(&self.projection, self.axis.origin)? * 6. {
            return None;
        }
        let Candidate::Turn(raw) = self.travel.resolve(ray, Snap::Free).ok()? else { return None };
        // Rebase at the pose reached by the solver when precision changes,
        // even at a limit where that differs from the requested travel.
        let next = if self.fine { distance > radius * 1.85 } else { distance > radius * 2.15 };
        if next != self.fine {
            self.fine = next;
            self.anchor_raw = raw;
            self.anchor_value = self.actual;
        }
        let step = if self.fine { fine } else { coarse }.to_radians();
        Snap::Step(step).apply(self.anchor_value, raw - self.anchor_raw, None)
    }
}

/// The pointer is at `p` during a drag: drives the handle's joint to the value that follows it,
/// inside the joint's limits. The whole drag stays one undo step however often the joint is
/// driven, and it ends when that step is no longer the last one made.
pub(crate) fn to(app: &mut SolveApp, _proj: &Proj, p: Pos2) {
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
        Frames::Applied { step, .. }
            if !Arc::ptr_eq(&mode.doc, &app.session.doc)
                || step.as_ref().is_some_and(|doc| !app.session.undo.last().is_some_and(|s| Arc::ptr_eq(&s.doc, doc))) =>
        {
            mode.drag = Some(d);
            app.viewport.joint_handles = Some(mode);
            end_drag(app);
            return;
        }
        _ => {}
    }
    let amount = d.amount(p, app.preferences.joint_rotation_coarse, app.preferences.joint_rotation_fine);
    if let Some(amount) = amount.filter(|v| v.is_finite() && v.abs() < 1e8) {
        let mut wanted = d.initial + amount / d.axis.scale;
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
                        let own = if step.is_some() { app.session.undo.pop() } else { None };
                        let before = app.session.doc.clone();
                        let reply =
                            app.run("joint.drive", json!({"joint":d.axis.joint,"index":d.axis.index,"value":value,"quiet":true,"continuous":true}));
                        let pushed = reply.is_ok() && !Arc::ptr_eq(&before, &app.session.doc);
                        if pushed {
                            mode.doc = app.session.doc.clone();
                        }
                        if let Some(own_step) = own {
                            if pushed {
                                app.session.undo.pop();
                            }
                            app.session.undo.push(own_step);
                        } else if pushed {
                            *step = app.session.undo.last().map(|s| s.doc.clone());
                        }
                        if let Ok(reply) = reply
                            && let Some(why) = crate::dialogs_assembly::drive_stop(&reply)
                        {
                            app.set_status(why, false);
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

/// Only sample a release that belongs to the capturing viewport. An interruption
/// keeps the pose already reached, even if the platform synthesizes a button-up.
pub(crate) fn update_drag(app: &mut SolveApp, ui: &egui::Ui, resp: &egui::Response, proj: &Proj) {
    let Some(view) = app.viewport.joint_handles.as_ref().and_then(|mode| mode.drag.as_ref()).map(|d| d.view) else { return };
    if view != crate::view_windows::focused_view(app) || !visible(app) {
        end_drag(app);
        return;
    }
    if view != app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id) {
        return;
    }
    let frame = app.pointers.frame();
    let lost = frame.lost || frame.dropped != 0 || frame.events.iter().any(|e| e.phase == crate::input_sources::Phase::Cancel);
    let primary = egui::PointerButton::Primary;
    let (focused, down, released, point) = ui.input(|i| {
        let released = i.events.iter().find_map(|e| match e {
            egui::Event::PointerButton { pos, button, pressed: false, .. } if *button == primary => Some(*pos),
            _ => None,
        });
        (i.focused, i.pointer.primary_down(), released, i.pointer.interact_pos())
    });
    let owned = if released.is_some() { resp.drag_stopped_by(primary) } else { down && resp.dragged_by(primary) };
    if lost || !focused || !owned {
        end_drag(app);
        return;
    }
    if let Some(p) = released.or(point).filter(|p| p.is_finite()) {
        to(app, proj, p);
        crate::viewport::joint_motions::follow(app);
    }
    if released.is_some() {
        end_drag(app);
    }
}

fn end_drag(app: &mut SolveApp) {
    let Some(mut mode) = app.viewport.joint_handles.take() else { return };
    if let Some(d) = mode.drag.take() {
        app.session.drag_preview = None;
        app.viewport.joint_motions = None;
        match d.frames {
            Frames::Shown(sh) => {
                if Arc::ptr_eq(&sh.design, &app.session.doc)
                    && let Some(reached) = sh.last_value
                    && (reached - d.initial).abs() > 1e-10
                    && let Some(joint) = app.session.doc.assembly.joints.iter().find(|j| j.id == d.axis.joint)
                {
                    let value = if joint.kind.is_angle(d.axis.index) { reached.to_degrees() } else { reached };
                    let reply =
                        app.run("joint.drive", json!({"joint":d.axis.joint,"index":d.axis.index,"value":value,"quiet":true,"continuous":true}));
                    if let Ok(reply) = reply
                        && let Some(why) = crate::dialogs_assembly::drive_stop(&reply)
                    {
                        app.set_status(why, false);
                    }
                }
            }
            Frames::Applied { checkpoint, .. } => {
                if let Some(checkpoint) = checkpoint {
                    let _ = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint":checkpoint,"forget":true}));
                }
            }
        }
        mode.refresh(app);
    }
    app.viewport.joint_handles = Some(mode);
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
            let pose_doc = match &d.frames {
                Frames::Shown(sh) => &sh.pose,
                Frames::Applied { .. } => &*app.session.doc,
            };
            let delta = mat_mul(&placed_world(pose_doc, mode.occurrence, &mode.path), &inverse);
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
        end_drag(app);
        close(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{scenario::Harness, test_support::play};
    use cad_geom::det::DetMath;

    fn assembly(kind: &str, axis: Vec3, reverse: bool) -> (Harness, u64) {
        let mut h = Harness::new();
        h.app.home.open = false;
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

    /// Idle Joint Move handles brighten under the pointer, which only a frame draws: pointer
    /// motion onto a handle needs one, though what lights up under it stays the same.
    #[test]
    fn moving_onto_an_idle_handle_needs_a_frame() {
        let (mut h, _) = assembly("slider", Vec3::X, false);
        h.app.start("occurrence.move");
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
        assert_eq!(item.label, "Move");
        crate::context_menu::run_item(&mut h.app, &item, Pos2::ZERO);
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
        h.app.start("occurrence.move");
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
    fn hinge_offset_grip_over_empty_space_keeps_the_press_from_orbit() {
        use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
        for (mods, touch, batched) in [
            (egui::Modifiers::CTRL, false, false),
            (egui::Modifiers::CTRL, false, true),
            (egui::Modifiers::NONE, false, false),
            (egui::Modifiers::NONE, false, true),
            (egui::Modifiers::NONE, true, false),
        ] {
            let (mut h, id) = assembly("revolute", Vec3::Z, false);
            if mods.is_none() {
                h.app.preferences.nav = crate::prefs::OPENSCAD_NAV.into();
            }
            h.app.dialog = crate::dialogs_assembly::edit_joint(&h.app, id);
            let crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Joint(form)) = &mut h.app.dialog.as_mut().unwrap().kind else {
                panic!("joint dialog")
            };
            // Move the draft endpoint clear of both bodies in the unchanged design.
            form.offset[1] = "25 mm".into();
            h.frames(5);
            let mut grip = crate::scenario::handle_at("tool/rest_y").unwrap();
            if touch {
                h.app.preferences.pencil_mode = false;
                let tokens = Tokens::get();
                grip += vec2((tokens.space_10 + tokens.space_24) * 0.5, 0.);
            }
            assert!(crate::viewport::pick(&h.app, &projection(&h), grip).is_empty());
            h.frame_with(vec![egui::Event::PointerMoved(grip)]);
            let down = egui::Event::PointerButton { pos: grip, button: egui::PointerButton::Primary, pressed: true, modifiers: mods };
            if touch {
                let event = PointerEvent::new(Source::Touch, 7, Phase::Down, grip, 0.);
                h.frame_with_input(vec![down], PointerFrame { events: vec![event], ..Default::default() });
            } else if batched {
                let empty = grip + vec2(50., 0.);
                assert!(crate::viewport::pick(&h.app, &projection(&h), empty).is_empty());
                h.frame_with_modifiers(vec![down, egui::Event::PointerMoved(empty)], mods);
            } else {
                h.frame_with_modifiers(vec![down], mods);
            }
            assert!(h.app.viewport.primary_nav.is_none());
            assert!(offsets::cancel(&mut h.app), "the grip owns this press with {mods:?}");
        }
    }

    #[test]
    fn linked_joint_offset_keeps_its_passive_direction_cue() {
        let (mut h, id) = assembly("revolute", Vec3::Z, false);
        h.app.run("parameters.add", json!({"name":"gap","expression":"5 mm"})).unwrap();
        h.app.dialog = crate::dialogs_assembly::edit_joint(&h.app, id);
        let crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Joint(form)) = &mut h.app.dialog.as_mut().unwrap().kind else {
            panic!("joint dialog")
        };
        form.offset[0] = "gap".into();
        form.offset[1] = "10 mm".into();
        h.frames(5);
        assert_eq!(offsets::lateral_grips(&h.app), [false, true]);
    }

    #[test]
    fn hinge_offsets_one_frame_drag_keeps_one_dialog_undo() {
        let (mut h, id) = assembly("revolute", Vec3::Z, false);
        h.app.run("joint.edit", json!({"joint":id,"offset_x":"5 mm","angle":"35 deg"})).unwrap();
        h.app.dialog = crate::dialogs_assembly::edit_joint(&h.app, id);
        h.frames(5);
        let text = |h: &Harness| {
            let crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Joint(form)) = &h.app.dialog.as_ref().unwrap().kind else { panic!() };
            form.offset[0].clone()
        };
        let before = text(&h);
        let undo = h.app.session.undo.len();
        let grip = crate::scenario::handle_at("tool/rest_x").unwrap();
        let to = grip + vec2(60., 0.);
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        h.frame_with(vec![egui::Event::PointerMoved(grip)]);
        h.frame_with(vec![button(grip, true), egui::Event::PointerMoved(to), button(to, false)]);
        h.frames(3);
        assert_ne!(before, text(&h));
        h.step(&json!({"key":"z","cmd":true})).unwrap();
        h.frames(3);
        assert_eq!(before, text(&h));
        assert_eq!(h.app.session.undo.len(), undo);
    }

    #[test]
    fn hinge_offset_interruption_restores_the_typed_draft() {
        for lose_focus in [false, true] {
            let (mut h, id) = assembly("revolute", Vec3::Z, false);
            h.app.run("joint.edit", json!({"joint":id,"offset_x":"5 mm","angle":"35 deg"})).unwrap();
            h.app.dialog = crate::dialogs_assembly::edit_joint(&h.app, id);
            h.frames(5);
            let text = |h: &Harness| {
                let crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Joint(form)) = &h.app.dialog.as_ref().unwrap().kind else {
                    panic!("joint dialog")
                };
                form.offset[0].clone()
            };
            let before = text(&h);
            let undo = h.app.session.undo.len();
            let joint = h.app.session.doc.assembly.joints[0].clone();
            let grip = crate::scenario::handle_at("tool/rest_x").unwrap();
            let to = grip + vec2(60., 0.);
            pointer(&mut h, grip, true);
            move_to(&mut h, to);
            assert_ne!(before, text(&h));
            if lose_focus {
                h.window_unfocused = true;
            } else {
                assert!(offsets::cancel(&mut h.app));
            }
            pointer(&mut h, to, false);
            h.frames(2);
            assert_eq!(before, text(&h));
            assert_eq!(h.app.session.doc.assembly.joints[0], joint);
            assert_eq!(h.app.session.undo.len(), undo);
        }
    }

    #[test]
    fn hinge_drive_crosses_zero_without_rewriting_rest_fields() {
        let (mut h, id) = assembly("revolute", Vec3::Z, false);
        let picked = h.app.session.selection.clone();
        h.app.run("joint.edit", json!({"joint":id,"offset":"3 mm","angle":"15 deg"})).unwrap();
        h.app.session.selection = picked;
        let joint = |h: &Harness| h.app.session.doc.assembly.joints.iter().find(|j| j.id == id).unwrap().clone();
        let before = joint(&h);
        let undo = h.app.session.undo.len();
        h.app.start("occurrence.move");
        h.frames(3);
        let axis = h.app.viewport.joint_handles.as_ref().unwrap().axes[0].clone();
        let r = radius(&projection(&h), &axis).unwrap();
        let from = angle_point(&h, &axis, r, 180.);
        let first = angle_point(&h, &axis, r, 210.);
        let back = angle_point(&h, &axis, r, 150.);
        pointer(&mut h, from, true);
        move_to(&mut h, first);
        let ahead = drag_data(&h).actual;
        move_to(&mut h, back);
        assert!(ahead * drag_data(&h).actual < 0.);
        pointer(&mut h, back, false);
        let after = joint(&h);
        assert_ne!(before.values, after.values);
        assert_eq!(before.offset_xy, after.offset_xy);
        assert_eq!(before.offset, after.offset);
        assert_eq!(before.angle, after.angle);
        assert_eq!(before.exprs.angle, after.exprs.angle);
        assert_eq!(before.exprs.offset, after.exprs.offset);
        assert_eq!(h.app.session.undo.len(), undo + 1);
    }

    #[test]
    fn radial_rotation_switches_precision_without_jumps_and_escape_restores() {
        for (coarse, fine) in [(10., 0.1), (15., 0.25)] {
            let (mut h, _) = assembly("revolute", Vec3::Z, false);
            crate::prefs::set(&mut h.app, &json!({"joint_rotation_coarse":coarse,"joint_rotation_fine":fine})).unwrap();
            h.app.start("occurrence.move");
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
        h.app.start("occurrence.move");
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
            h.app.preferences.nav = preset.id.into();
            // Anchor at the far face so the outward arrow lies beyond the long arm.
            if let Some(Sel::Face { point, .. }) = h.app.session.selection.first_mut() {
                *point = Vec3::new(60., 0., 10.);
            }
            h.app.start("occurrence.move");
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
        h.app.start("occurrence.move");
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
            h.app.start("occurrence.move");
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
            h.app.start("occurrence.move");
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

    #[test]
    fn disabling_handles_restores_the_previous_move_panel_from_both_entry_points() {
        let (mut h, _) = assembly("revolute", Vec3::Z, false);
        let before = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        h.app.start("occurrence.move");
        h.frames(2);
        assert!(visible(&h.app));
        crate::prefs::set(&mut h.app, &json!({"assembly_move_handles":false})).unwrap();
        h.frames(2);
        assert!(h.app.viewport.joint_handles.is_none());
        // Move/Copy takes the selection into its own picks, so the placement is read first.
        let selected = selected_path(&h.app).unwrap();
        for context in [false, true] {
            crate::dialogs::cancel(&mut h.app);
            if context {
                let path = selected.clone();
                let item = crate::context_menu::items(&h.app, &crate::context_menu::Target::Occurrence { path })
                    .into_iter()
                    .find(|item| item.id == "ui.moveOccurrence" && item.enabled)
                    .unwrap();
                crate::context_menu::run_item(&mut h.app, &item, Pos2::ZERO);
            } else {
                h.app.start("occurrence.move");
            }
            h.frames(2);
            assert!(h.app.viewport.joint_handles.is_none());
            assert!(crate::dialogs_move::moving(&h.app).is_some(), "Move/Copy opens on the component");
            assert_eq!(h.app.session.doc.to_json(), before);
            assert_eq!(h.app.session.undo.len(), undo);
        }
        crate::dialogs::cancel(&mut h.app);
        crate::prefs::set(&mut h.app, &json!({"assembly_move_handles":true})).unwrap();
        crate::dialogs::cancel(&mut h.app);
        h.app.run("select.set", json!({"items": [{"type": "occurrence", "path": selected}]})).unwrap();
        h.app.start("occurrence.move");
        h.frames(2);
        assert!(visible(&h.app));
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

    #[test]
    fn precision_settings_persist_validate_and_read_old_preferences() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        for key in ["joint_rotation_coarse", "joint_rotation_fine"] {
            for bad in [json!(0), json!(-1), json!(181), json!("broken"), json!(null)] {
                assert!(crate::prefs::set(&mut app, &json!({key:bad})).is_err());
            }
        }
        crate::prefs::set(&mut app, &json!({"joint_rotation_coarse":12.5,"joint_rotation_fine":0.25})).unwrap();
        crate::prefs::set(&mut app, &json!({"assembly_move_handles":false})).unwrap();
        let stored = serde_json::to_value(&app.preferences).unwrap();
        let read = crate::prefs::lenient(&stored);
        assert_eq!((read.joint_rotation_coarse, read.joint_rotation_fine), (12.5, 0.25));
        assert!(!read.assembly_move_handles);
        let old = crate::prefs::lenient(&json!({}));
        assert_eq!((old.joint_rotation_coarse, old.joint_rotation_fine), (10., 0.1));
        assert!(old.assembly_move_handles);
        let invalid = crate::prefs::lenient(&json!({"joint_rotation_coarse":0,"joint_rotation_fine":-3}));
        assert_eq!((invalid.joint_rotation_coarse, invalid.joint_rotation_fine), (10., 0.1));
    }
    /// Two boards held by two planar joints whose faces can never meet (the yellow front against
    /// the red top, #10331): the second joint can't close its loop, so Move names it instead of
    /// saying the part has no movable axis.
    #[test]
    fn blocked_move_names_a_conflicting_joint_of_the_part() {
        let mut h = Harness::new();
        h.app.home.open = false;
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
        let blocked = h.app.menu.joint_move_warning.clone().expect("Move must be blocked");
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
        h.step(&json!({"click":{"handle":"button:occurrence.move"}})).unwrap();
        h.frames(3);
        assert!(h.app.menu.joint_move_warning.is_none());
        assert!(visible(&h.app));
    }

    #[test]
    fn blocked_move_warns_from_both_entry_points_and_dismisses_without_editing() {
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
            let selection = h.app.session.selection.clone();
            let undo = h.app.session.undo.len();
            h.step(&json!({"click":{"handle":"tab:ASSEMBLE"}})).unwrap();
            h.step(&json!({"click":{"handle":"button:occurrence.move"}})).unwrap();
            h.frames(3);
            assert_eq!(h.app.menu.joint_move_warning.as_ref().map(|b| (b.part.as_str(), b.conflicts.len())), Some(("Arm:1", 0)), "{reason}");
            assert!(crate::scenario::rect_of("dialog:window").is_some(), "a modal must be visible: {reason}");
            assert!(!visible(&h.app));
            h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
            h.frames(2);
            assert!(h.app.menu.joint_move_warning.is_none());
            let item =
                crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport).into_iter().find(|i| i.id == "occurrence.move").unwrap();
            crate::context_menu::run_item(&mut h.app, &item, Pos2::ZERO);
            h.frames(3);
            assert!(h.app.menu.joint_move_warning.is_some(), "context Move: {reason}");
            h.step(&json!({"key":"Escape"})).unwrap();
            h.frames(2);
            assert!(h.app.menu.joint_move_warning.is_none());
            assert_eq!(h.app.session.doc.to_json(), before);
            assert_eq!(h.app.session.selection, selection);
            assert_eq!(h.app.session.undo.len(), undo);
        }
    }

    #[test]
    fn interrupted_hinge_drive_keeps_position_and_one_undo() {
        for interruption in ["focus", "dropped", "replacement"] {
            let (mut h, joint) = assembly("revolute", Vec3::Z, false);
            h.app.start("occurrence.move");
            h.frames(3);
            let axis = h.app.viewport.joint_handles.as_ref().unwrap().axes[0].clone();
            let r = radius(&projection(&h), &axis).unwrap();
            let from = angle_point(&h, &axis, r, 180.);
            let first = angle_point(&h, &axis, r, 210.);
            let last = angle_point(&h, &axis, r, 225.);
            let synthetic_release = angle_point(&h, &axis, r, 250.);
            let before = h.app.session.doc.to_json();
            let undo = h.app.session.undo.len();
            pointer(&mut h, from, true);
            move_to(&mut h, first);
            move_to(&mut h, last);
            assert!(h.app.session.drag_preview.is_some());
            let reached = drag_data(&h).actual;
            assert!(reached.abs() > 0.1);
            if interruption == "replacement" {
                h.app.start("inspect.measure");
            } else {
                let events = vec![egui::Event::PointerButton {
                    pos: synthetic_release,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }];
                let mut frame = crate::input_sources::PointerFrame::default();
                if interruption == "focus" {
                    h.window_unfocused = true;
                } else {
                    frame.dropped = 1;
                }
                h.frame_with_input(events, frame);
            }
            assert!(!active(&h.app));
            assert!(h.app.session.drag_preview.is_none());
            let values = joints::joint_values(&h.app.session.doc.active_assembly().assembly);
            assert!((values[&joint][axis.index] - reached / axis.scale).abs() < 1e-6, "{interruption}");
            assert_eq!(h.app.session.undo.len(), undo + 1);
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(h.app.session.doc.to_json(), before);
            assert_eq!(h.app.session.undo.len(), undo);
        }
    }

    #[test]
    fn joint_drive_resumes_after_an_unavailable_sample_and_releases_at_last_pose() {
        for kind in ["slider", "revolute"] {
            let (mut h, joint) = assembly(kind, Vec3::Z, false);
            if kind == "slider" {
                // The center ray is parallel to the slide. Offset the camera so the
                // slide projects beside it and remains pickable in perspective.
                h.app.cam.fov = 40f64.to_radians();
                h.app.cam.target = Vec3::new(65., 0., 5.);
            }
            h.app.start("occurrence.move");
            h.frames(3);
            let axis = h.app.viewport.joint_handles.as_ref().unwrap().axes[0].clone();
            let proj = projection(&h);
            let r = radius(&proj, &axis).unwrap();
            let (from, first, last, unavailable) = if axis.angular {
                (
                    angle_point(&h, &axis, r, 180.),
                    angle_point(&h, &axis, r, 210.),
                    angle_point(&h, &axis, r, 225.),
                    proj.to_screen(axis.origin).unwrap(),
                )
            } else {
                let at = |travel| proj.to_screen(axis.origin + axis.axis * travel).unwrap();
                let grab = r * 0.7;
                (at(grab), at(grab + 20.), at(grab + 40.), proj.rect.center())
            };
            let before = h.app.session.doc.to_json();
            let undo = h.app.session.undo.len();
            pointer(&mut h, from, true);
            move_to(&mut h, first);
            let first = drag_data(&h).actual;
            assert!(first.abs() > 0.1, "{kind}");
            assert!(drag_data(&h).clone().amount(unavailable, 5., 0.1).is_none(), "{kind}");
            move_to(&mut h, unavailable);
            assert_eq!(drag_data(&h).actual, first, "{kind}");
            move_to(&mut h, last);
            let reached = drag_data(&h).actual;
            assert!((reached - first).abs() > 0.1, "{kind}");
            pointer(&mut h, unavailable, false);
            assert!(!active(&h.app));
            let values = joints::joint_values(&h.app.session.doc.active_assembly().assembly);
            assert!((values[&joint][axis.index] - reached / axis.scale).abs() < 1e-6, "{kind}");
            assert_eq!(h.app.session.undo.len(), undo + 1);
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(h.app.session.doc.to_json(), before);
        }
    }

    #[test]
    fn handle_drag_uses_drag_preview_and_applies_one_drive_on_release() {
        let (mut h, _) = assembly("slider", Vec3::X, false);
        h.app.start("occurrence.move");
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
        let mut h = Harness::new();
        h.app.home.open = false;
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
        h.app.start("occurrence.move");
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

    #[test]
    fn rotation_handles_stay_the_same_size_off_centre() {
        let (mut h, _, two, arm, folder) = two_hinges("radius");
        h.app.session.selection = vec![Sel::Body { name: body_at(&h, &[two, arm]) }];
        h.call("ui.view", json!({"view":"top"}));
        h.app.start("occurrence.move");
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

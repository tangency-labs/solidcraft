//! Turning a free part in Assemble mode (#28099; outside it parts turn through select + M): Alt +
//! left drag on a part turns its placement about one steady axis, as plain left drag moves it
//! (`occurrence_drag`). The axis is fixed when the drag starts:
//! - Alt alone: the world axis that points most at the viewer, through the centre of the part's
//!   box, so from a standard view the part turns in the screen's plane.
//! - Shift + Alt: the grabbed face's own axis, from its exact shape (`solidcraft_engine::snap`): a
//!   flat face's normal through the centre of its exact outline (`FlatOutline::centre`, the middle
//!   of the box its edges and round edges cover), a round face's axis through its end's centre. A
//!   face with neither turns about the part's axis as with Alt alone.
//!
//! The pointer drives the turn ring of the placement gizmo (`place_gizmo::turn_cue`): the angle is
//! the pointer's way round the ring, and it sticks to multiples of 5° within a degree of them
//! (`gizmo::sticky_angle`, the triad rings' rule). The part to turn is found as a plain drag finds
//! the one it moves, and the same parts are refused (grounded, held by joints to something fixed,
//! in a rigid group). Each frame runs `occurrence.drag` with `rotate`; the whole drag is one undo
//! step, and Escape puts everything back as it was.
//!
//! A preset whose camera takes Alt + left drag (Maya, HFSS; Alias with Shift + Alt) keeps it: the
//! camera reads the press first (`navigation::handle`), so no turn starts there.

use solidcraft_engine::geom::prelude::*;
use std::sync::Arc;

use cad_values::Vec3;
use egui::Pos2;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::Document;
use solidcraft_engine::snap::SnapKind;

use crate::SolveApp;
use crate::viewport::Proj;

/// A part being turned.
#[derive(Clone, Debug)]
pub struct Turn {
    /// The placement turned: its exact occurrence path.
    path: Vec<u64>,
    /// The point and the unit axis turned about, in the world. Both stay put as the part turns
    /// about them.
    pivot: Vec3,
    axis: Vec3,
    /// The pointer's angle round the ring when the drag started, and last frame.
    grip: f64,
    pointer: f64,
    /// How far the pointer has gone round the ring, unwrapped, and how far the part has turned
    /// (the pointer's way with the sticky angles).
    swept: f64,
    turned: f64,
    /// What Escape goes back to (`edit.checkpoint`).
    checkpoint: Option<u64>,
    /// The turn's undo step on top of the history, as [`crate::occurrence_drag`] keeps one.
    step: Option<Arc<Document>>,
    /// The document the turn began in: switching documents (Ctrl+Tab) stops it.
    document: String,
    /// The bodies that turn, drawn see-through while the turn lasts.
    ghost: Arc<Vec<String>>,
    /// Its frames are only shown ([`crate::weld_drag`]) since the part had turned so far.
    held: Option<f64>,
    /// The turn has stopped (Finish, Esc, undo, a document switch) while the button is still
    /// down: the drag stays the turn's until it is let go, so nothing else takes it.
    spent: bool,
}

/// The keys that make a left drag on a part turn it: Alt, without Ctrl or Cmd. `Some(true)` with
/// Shift too: about the grabbed face's axis.
pub(crate) fn keys(mods: egui::Modifiers) -> Option<bool> {
    (mods.alt && !mods.ctrl && !mods.command && !mods.mac_cmd).then_some(mods.shift)
}

/// Whether a left drag belongs to a turn, still running or stopped with the button held.
pub fn holds(app: &SolveApp) -> bool {
    app.viewport.occurrence_turn.is_some()
}

/// Whether a part is turning.
pub fn active(app: &SolveApp) -> bool {
    app.viewport.occurrence_turn.as_ref().is_some_and(|t| !t.spent)
}

/// The centre of the box around the bodies the placement `path` places (and those of the
/// placements inside it), in world coordinates.
fn centre_of(app: &SolveApp, path: &[u64]) -> Option<Vec3> {
    let s = &app.session;
    let model = s.model.state();
    let world = crate::open_meshing::session_world(s);
    let mut bb = solidcraft_engine::geom::Aabb3::default();
    for (name, _, body_path, _) in s.doc.body_frames(&model) {
        if body_path.starts_with(path)
            && let Some(b) = world.body(&name)
        {
            bb = bb.union(&b.mesh().bounds());
        }
    }
    let c = bb.center();
    (!bb.is_empty() && c.is_finite()).then_some(c)
}

/// The grabbed face's own axis from its exact shape: a flat face's normal through the centre of
/// its exact outline, or a round face's axis through the centre of one of its ends.
fn face_axis(app: &SolveApp, body: &str, index: usize, point: Vec3) -> Option<(Vec3, Vec3)> {
    let face = Sel::Face { body: body.to_string(), index, point };
    let found = solidcraft_engine::snap::snap_points_from(&app.session, &face);
    let picked = match crate::assemble_snap::flat_outline(&found) {
        // The snap points' normal is a unit vector already.
        Some(flat) => flat.centre().map(|c| (c, flat.normal)),
        None => found
            .into_iter()
            .filter(|(p, _)| p.kind == SnapKind::Centre)
            .find_map(|(p, from)| from.normal.and_then(Vec3::normalized).map(|n| (p.at, n))),
    };
    picked.filter(|(at, n)| at.is_finite() && n.is_finite())
}

/// The world axis nearest the view direction at `at`.
fn view_axis(proj: &Proj, at: Vec3) -> Option<Vec3> {
    let (_, dir) = proj.ray(proj.to_screen(at)?);
    solidcraft_viewport::nearest_axis(dir)
}

/// Begin turning the part under `a`, about its grabbed face's axis when `about_face`. True when
/// the press is on a part that turns; a part that can't is left to `occurrence_drag::refuse`.
pub fn start(app: &mut SolveApp, proj: &Proj, a: Pos2, about_face: bool) -> bool {
    if !app.session.assembling() || holds(app) || !crate::drag_scope::moves_parts(app) {
        return false;
    }
    let Some((body, face, at)) = crate::occurrence_drag::grabbed(app, proj, a) else { return false };
    let Ok((path, group)) = crate::occurrence_drag::scoped_placement_of(app, &body) else { return false };
    let picked = about_face.then(|| face_axis(app, &body, face, at)).flatten();
    let Some((pivot, axis)) = picked.or_else(|| centre_of(app, &path).and_then(|c| view_axis(proj, c).map(|n| (c, n)))) else {
        return false;
    };
    let Some(grip) = crate::place_gizmo::ring_angle(proj, a, pivot, axis, 0.0) else { return false };
    let begin = crate::weld_drag::begin(app, "occurrence.drag", true);
    if begin == crate::weld_drag::Begin::Refused {
        return true;
    }
    let held = (begin == crate::weld_drag::Begin::Shown).then_some(0.0);
    let checkpoint = app.session.execute("edit.checkpoint", &json!({})).ok().and_then(|r| r["checkpoint"].as_u64());
    let document = app.session.document_id.clone();
    let ghost = Arc::new(crate::occurrence_drag::moving_bodies(app, &path, &group));
    app.viewport.occurrence_turn =
        Some(Turn { path, pivot, axis, grip, pointer: grip, swept: 0.0, turned: 0.0, checkpoint, step: None, document, ghost, held, spent: false });
    true
}

/// Turn the part as far round the ring as the pointer at `p` has gone.
pub fn to(app: &mut SolveApp, proj: &Proj, p: Pos2) {
    let Some(t) = app.viewport.occurrence_turn.clone().filter(|t| !t.spent) else { return };
    // Another document came up without `leave`, Assemble mode ended, or undo took the turn's
    // step mid-turn: the turn stops where it is.
    if app.session.document_id != t.document
        || !app.session.assembling()
        || t.step.as_ref().is_some_and(|doc| !app.session.undo.last().is_some_and(|step| Arc::ptr_eq(&step.doc, doc)))
    {
        stop(app);
        return;
    }
    let Some(now) = crate::place_gizmo::ring_angle(proj, p, t.pivot, t.axis, t.pointer) else { return };
    // The way round since last frame, the short way, so a full turn and more keeps counting.
    let step = (now - t.pointer + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    let swept = t.swept + step;
    let target = crate::gizmo::sticky_angle(swept);
    // (as in [`crate::occurrence_drag::to`]; shown frames turn the part from where the first of them found it)
    let begins = t.held.is_none() && crate::weld_drag::begin(app, "occurrence.drag", true) == crate::weld_drag::Begin::Shown;
    let held = t.held.or_else(|| begins.then_some(t.turned));
    let by = target - held.unwrap_or(t.turned);
    let (pivot, axis) = (t.pivot, t.axis);
    let mut undo = t.step.clone();
    let mut turned = t.turned;
    if by.is_finite() && (held.is_some() || by.abs() > 1e-9) {
        let params = json!({
            "path": t.path,
            "rotate": {"origin": [pivot.x, pivot.y, pivot.z], "axis": [axis.x, axis.y, axis.z], "angle": by},
            "continuous": true
        });
        if held.is_some() {
            crate::weld_drag::frame(app, params);
        } else {
            undo = crate::occurrence_drag::run_frame(app, params, t.step.clone());
        }
        turned = target;
    }
    if let Some(t) = app.viewport.occurrence_turn.as_mut() {
        t.pointer = now;
        t.swept = swept;
        t.turned = turned;
        t.held = held;
        t.step = undo;
    }
}

/// The bodies drawn see-through while the turn runs.
pub(crate) fn ghost(t: &Turn) -> Option<&[String]> {
    (!t.spent).then_some(t.ghost.as_slice())
}

/// The turn ring about the axis while a part turns, its grip under the pointer.
pub(crate) fn paint(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let Some(t) = app.viewport.occurrence_turn.as_ref().filter(|t| !t.spent) else { return };
    crate::place_gizmo::turn_cue(painter, proj, t.pivot, t.axis, t.grip + t.turned, t.turned);
}

/// Let go: the part stays as it was turned, its position captured.
pub fn end(app: &mut SolveApp) {
    stop(app);
    app.viewport.occurrence_turn = None;
}

/// The turn stops where it is, its position captured, and its checkpoint is let go. The drag
/// keeps the button until it is let go. The documents call it before another one comes up.
pub fn stop(app: &mut SolveApp) {
    let Some(t) = app.viewport.occurrence_turn.as_mut() else { return };
    t.spent = true;
    let (held, checkpoint) = (t.held.take(), t.checkpoint.take());
    if held.is_some() {
        crate::weld_drag::let_go(app, "occurrence.drag");
    }
    if let Some(checkpoint) = checkpoint {
        let _ = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint": checkpoint, "forget": true}));
    }
}

/// Escape: the part turns back, and the turn leaves no undo step. True when a turn was cancelled.
pub fn cancel(app: &mut SolveApp) -> bool {
    let Some(t) = app.viewport.occurrence_turn.as_mut() else { return false };
    if t.spent {
        return false;
    }
    t.spent = true;
    let (checkpoint, step) = (t.checkpoint.take(), t.step.is_some());
    if t.held.take().is_some() {
        crate::weld_drag::cancel(app);
    }
    match checkpoint {
        Some(checkpoint) => drop(app.session.execute("edit.restore_checkpoint", &json!({"checkpoint": checkpoint}))),
        None if step => drop(app.session.execute("edit.undo", &json!({}))),
        None => {}
    }
    true
}

#[cfg(test)]
#[path = "occurrence_rotate_tests.rs"]
mod tests;

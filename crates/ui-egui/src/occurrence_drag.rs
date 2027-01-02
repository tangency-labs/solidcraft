//! Dragging a free part puts it somewhere else (#2804), in Assemble mode (#28099): with the design
//! (or the assembly holding it) active, a left-button drag on a part moves its placement in that assembly, the one on the
//! picked body's exact path just inside the active placement. The point grabbed follows the
//! pointer in the plane through it that faces the view. Each frame runs `occurrence.drag`; the
//! whole drag is one undo step, and Escape puts everything back as it was.
//!
//! In Assemble mode the part that moves does not depend on the active component: it is the
//! outermost placement on the grabbed body's path from the design root that is not grounded
//! ([`assemble_placement_of`]). Only with Drag set to Active component's parts is that path taken
//! from the active placement on ([`active_placement_of`]). A press on a part that can't move (grounded all the way down, or
//! a plain body that is in no component) says why in the status line and draws no selection box.
//!
//! Floating chains move together whichever member is grabbed. Parts held by joints to something
//! fixed go to `joint_drag`. Both drags grab the part [`grabbed_face`] finds: a selected part
//! under the pointer comes first, even behind another part (#15648).

use solidcraft_engine::geom::prelude::*;
use std::sync::Arc;

use cad_values::Vec3;
use egui::Pos2;
use serde_json::json;
use solidcraft_engine::doc::{Document, apply_point, mat_inverse};

use crate::SolveApp;
use crate::viewport::{Hit, Proj};

/// A drag under way.
#[derive(Clone, Debug)]
pub struct Drag {
    /// The placement moved: its exact occurrence path.
    path: Vec<u64>,
    /// The point grabbed, in the placement's own coordinates.
    local: Vec3,
    /// The plane the pointer moves the point in: through where it was grabbed, facing the view.
    origin: Vec3,
    normal: Vec3,
    /// What Escape goes back to (`edit.checkpoint`).
    checkpoint: Option<u64>,
    /// The drag's undo step is on top of the history (it went in with the first frame that
    /// moved); the design it holds tells it from a step that replaced it.
    step: Option<Arc<Document>>,
    /// In Assemble mode: the points the drag snaps with, read when it began.
    snap: Option<Arc<crate::assemble_snap::Points>>,
    /// The point the part snapped to in the last frame, drawn while the drag lasts.
    pub(crate) snapped: Option<crate::assemble_snap::Snapped>,
    /// The faces the part came flush with in the last frame, lit while the drag lasts.
    pub(crate) flush: Option<crate::assemble_snap::Flush>,
    /// The bodies that move with the drag, drawn see-through while it lasts so the faces behind
    /// them show (`viewport::assemble_ghosted`).
    pub(crate) ghost: Arc<Vec<String>>,
    /// Its frames are only shown: a weld's bead its command needs is being built ([`crate::weld_drag`]).
    held: bool,
}

/// Why a press in Assemble mode on a body moves nothing.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Stuck {
    /// The body is in no component: only a component's placement moves.
    PlainBody,
    /// Every placement on the body's path is grounded; the innermost one's name.
    Grounded(String),
    /// The first placement that is not grounded can't be dragged: the engine's reason (held by
    /// joints, a rigid group or a linked subassembly).
    Held(String),
    /// Drag is set to Active component's parts and the body is not inside a component placed in
    /// the active one; the name of the part it is in.
    OutsideActive(String),
    /// Drag is set to Active component's parts and joints would carry along this part, which is
    /// not inside the active component.
    JoinedOutside(String),
}

/// The placement an Assemble-mode drag on `body` moves, with the placements that move with it
/// (`Session::drag_group`): the outermost one on the body's path from the design root that is
/// not grounded, whichever component is active. A part inside a grounded assembly moves inside
/// it; a free assembly moves whole.
pub(crate) fn assemble_placement_of(app: &SolveApp, body: &str) -> Result<(Vec<u64>, Vec<Vec<u64>>), Stuck> {
    outermost_free(app, &body_path(app, body), 0)
}

/// The exact path of the placement `body` sits in, from the design root; empty for a body in no
/// component.
fn body_path(app: &SolveApp, body: &str) -> Vec<u64> {
    let s = &app.session;
    s.doc.body_frames(&s.model.state()).into_iter().find(|f| f.0 == body).map(|f| f.2).unwrap_or_default()
}

/// The outermost placement of `path` below its first `inside` ones that is not grounded, with the
/// placements that move with it.
fn outermost_free(app: &SolveApp, path: &[u64], inside: usize) -> Result<(Vec<u64>, Vec<Vec<u64>>), Stuck> {
    let s = &app.session;
    let mut grounded = None;
    for end in inside + 1..=path.len() {
        let Some(prefix) = path.get(..end) else { break };
        let Ok(placement) = s.occurrence_placement(prefix) else { continue };
        if placement.grounded {
            grounded = Some(placement.name);
            continue;
        }
        return s.drag_group(prefix).map(|group| (prefix.to_vec(), group)).map_err(|why| Stuck::Held(why.to_string()));
    }
    Err(grounded.map_or(Stuck::PlainBody, Stuck::Grounded))
}

/// The placement a drag on `body` moves with Drag set to Active component's parts: the outermost
/// one inside the active placement that is not grounded, so a subassembly placed in the active
/// component moves as one group whichever of its parts is grabbed. With the design itself active
/// it is [`assemble_placement_of`]'s.
fn active_placement_of(app: &SolveApp, body: &str) -> Result<(Vec<u64>, Vec<Vec<u64>>), Stuck> {
    let (path, active) = (body_path(app, body), active_path(app));
    if !active.is_empty() && (path.len() <= active.len() || !path.starts_with(&active)) {
        let part = app.session.occurrence_placement(&path).map_or_else(|_| body.to_string(), |placement| placement.name);
        return Err(Stuck::OutsideActive(part));
    }
    let (found, group) = outermost_free(app, &path, active.len())?;
    // Joints can carry along parts outside the active component, or that component itself: those
    // stay, so what hangs on them does.
    // By component, not by path: a group names its other members by their first placement, which is
    // in another copy when a later copy of the active component is the active one.
    let doc = &app.session.doc;
    let component = app.session.active_component;
    let is_inside = |member: &[u64]| {
        let placed = member.last().and_then(|id| doc.occurrences.iter().find(|o| o.id == *id));
        component == 0 || placed.is_some_and(|o| doc.inside_component(o.parent, component))
    };
    if let Some(outside) = group.iter().find(|g| !is_inside(g)) {
        let name = app.session.occurrence_placement(outside).map_or_else(|_| body.to_string(), |placement| placement.name);
        return Err(Stuck::JoinedOutside(name));
    }
    Ok((found, group))
}

/// The part of `path`, the placement of a pressed body, that joints may move with Drag set to
/// Active component's parts: down to the outermost placement inside the active one that is not
/// grounded. `None` when there is none, which leaves the body where it is.
pub(crate) fn within_active(app: &SolveApp, path: &[u64]) -> Option<Vec<u64>> {
    let active = active_path(app);
    if !path.starts_with(&active) {
        return None;
    }
    (active.len() + 1..=path.len())
        .filter_map(|end| path.get(..end))
        .find(|prefix| app.session.occurrence_placement(prefix).is_ok_and(|placement| !placement.grounded))
        .map(<[u64]>::to_vec)
}

/// [`assemble_placement_of`] under the window's Drag choice, for a drag or an Alt-turn on a part.
/// Whole assembly takes it as it is. Subassembly and Local joint keep the subassembly the part
/// sits in where it is: where that placement is one above the part's own (a free subassembly
/// around it), the part's own placement moves instead, with what its joints carry along
/// (`Session::drag_group`); held there, the press is left to `joint_drag` and [`refuse`], as any
/// held part's is. Active component's parts looks inside the active placement alone
/// ([`active_placement_of`]).
pub(crate) fn scoped_placement_of(app: &SolveApp, body: &str) -> Result<(Vec<u64>, Vec<Vec<u64>>), Stuck> {
    if crate::drag_scope::follows_active(app) {
        return active_placement_of(app, body);
    }
    let found = assemble_placement_of(app, body)?;
    if crate::drag_scope::reach_scope(app) == solidcraft_engine::doc::joints::ReachScope::Chain {
        return Ok(found);
    }
    let s = &app.session;
    let own = body_path(app, body);
    if found.0.len() >= own.len() {
        return Ok(found);
    }
    s.drag_group(&own).map(|group| (own, group)).map_err(|why| Stuck::Held(why.to_string()))
}

/// The active component's exact placement path: the one activated, or its first; empty with the
/// design itself active.
pub(crate) fn active_path(app: &SolveApp) -> Vec<u64> {
    let s = &app.session;
    if s.active_component == 0 {
        return Vec::new();
    }
    s.active_occurrence_path
        .clone()
        .filter(|p| s.occurrence_placement(p).is_ok_and(|x| x.component == s.active_component))
        .unwrap_or_else(|| s.doc.first_path(s.active_component))
}

/// The placement a drag on `body` moves outside Assemble mode (and what Ground acts on): the one
/// on its path just inside the active placement.
pub(crate) fn placement_of(app: &SolveApp, body: &str) -> Option<Vec<u64>> {
    let s = &app.session;
    let (_, _, path, _) = s.doc.body_frames(&s.model.state()).into_iter().find(|f| f.0 == body)?;
    let active = active_path(app);
    if path.len() <= active.len() || !path.starts_with(&active) {
        return None;
    }
    path.get(..active.len() + 1).map(<[u64]>::to_vec)
}

/// The face a drag that starts at `p` grabs, and the point on it: the nearest face under the
/// pointer, past the parts' own edges and vertices (not past sketches or construction geometry in
/// front of it). When the selection holds a part under the pointer, its nearest face instead,
/// even where another part is in front (#15648): one of two copies placed on top of each other.
pub(crate) fn grabbed_face(app: &SolveApp, proj: &Proj, p: Pos2) -> Option<(String, Vec3)> {
    grabbed(app, proj, p).map(|(body, _, point)| (body, point))
}

/// [`grabbed_face`] with the face's index on its body.
pub(crate) fn grabbed(app: &SolveApp, proj: &Proj, p: Pos2) -> Option<(String, usize, Vec3)> {
    let faces = |hits: Vec<Hit>| {
        hits.into_iter().take_while(|h| matches!(h, Hit::Face { .. } | Hit::Edge { .. } | Hit::Vertex { .. })).filter_map(|h| match h {
            Hit::Face { body, index, point } => Some((body, index, point)),
            _ => None,
        })
    };
    let front = faces(crate::viewport::pick(app, proj, p)).next()?;
    let s = &app.session;
    if s.selection.is_empty() || crate::selection::holds_body(s, &front.0) {
        return Some(front);
    }
    // Every body's nearest face along the ray, nearest first: only when a selected part may be
    // behind the front one, so a plain drag picks once.
    faces(crate::viewport::pick_all(app, proj, p)).find(|(body, ..)| crate::selection::holds_body(s, body)).or(Some(front))
}

/// The bodies a drag of the placement `path` moves: those placed under it, or under a placement
/// of `group` that moves with it. Sorted.
pub(crate) fn moving_bodies(app: &SolveApp, path: &[u64], group: &[Vec<u64>]) -> Vec<String> {
    let s = &app.session;
    let mut bodies: Vec<String> = s
        .doc
        .body_frames(&s.model.state())
        .into_iter()
        .filter(|(_, _, at, _)| at.starts_with(path) || group.iter().any(|g| at.starts_with(g)))
        .map(|(name, ..)| name)
        .collect();
    bodies.sort();
    bodies
}

/// The bodies drawn see-through while a part is dragged or turned in Assemble mode.
pub(crate) fn ghosted(app: &SolveApp) -> Option<&[String]> {
    app.viewport
        .occurrence_drag
        .as_ref()
        .map(|d| d.ghost.as_slice())
        .or_else(|| app.viewport.occurrence_turn.as_ref().and_then(crate::occurrence_rotate::ghost))
        .or_else(|| crate::weld_drag::marked(app))
}

/// Begin a drag on the part under `p` when nothing holds it in place. True when the press is on
/// such a part. Parts move loosely only in Assemble mode (#28099): outside it the press starts no
/// drag, and the part stays where it is (Move, Align and Joints still place it).
pub fn start(app: &mut SolveApp, proj: &Proj, p: Pos2) -> bool {
    // Drag set to Nothing (the Navigation Bar): no part moves, the drag draws a selection box.
    if !crate::drag_scope::moves_parts(app) {
        return false;
    }
    let Some((body, face, at)) = grabbed(app, proj, p) else { return false };
    if !app.session.assembling() {
        return placement_of(app, &body).is_some_and(|path| app.session.drag_group(&path).is_ok());
    }
    // A part that can't move is left to `joint_drag` (held by joints) and then to `refuse`.
    let Ok((path, group)) = scoped_placement_of(app, &body) else { return false };
    let Some(local) = app.session.shown_occurrence_placement(&path).ok().and_then(|x| mat_inverse(&x.world)).map(|inv| apply_point(&inv, at)) else {
        return false;
    };
    // In Joint, move only the grabbed placement (the first member of the group).
    // A picked point must stay put even in another copy that shares this placement.
    if let Some(d) = &app.dialog {
        let Some(id) = path.last() else { return false };
        let mut picked = d.inputs.iter().flat_map(|i| &i.items).filter_map(|sel| crate::dialogs_assembly::joint_pick_path(&app.session, sel));
        if group.len() != 1 || picked.any(|path| path.contains(id)) {
            return false;
        }
    }
    let begin = crate::weld_drag::begin(app, "occurrence.drag", true);
    if begin == crate::weld_drag::Begin::Refused {
        return true;
    }
    let held = begin == crate::weld_drag::Begin::Shown;
    // In Assemble mode the grabbed face's points snap to the other parts' (`assemble_snap`).
    let snap = Some(Arc::new(crate::assemble_snap::gather(app, &path, &group, &body, face, at)));
    let ghost = Arc::new(moving_bodies(app, &path, &group));
    let checkpoint = app.session.execute("edit.checkpoint", &json!({})).ok().and_then(|r| r["checkpoint"].as_u64());
    app.viewport.occurrence_drag =
        Some(Drag { path, local, origin: at, normal: proj.ray(p).1, checkpoint, step: None, snap, snapped: None, flush: None, ghost, held });
    true
}

/// In Assemble mode, a press on a part that neither drag took: the status line says why it stays,
/// and the press draws no selection box (`Viewport::refused_press`). False outside the mode or
/// off the parts.
/// With Drag set to Nothing, whether the press at `p` is on a part, jointed or free: its drag is
/// a selection box, so nothing else that takes a press on a face (a face pull) may take it. A
/// body that sits in no component still pulls.
pub fn left_to_the_box(app: &SolveApp, proj: &Proj, p: Pos2) -> bool {
    !crate::drag_scope::moves_parts(app) && grabbed(app, proj, p).is_some_and(|(body, ..)| placement_of(app, &body).is_some())
}

pub fn refuse(app: &mut SolveApp, proj: &Proj, p: Pos2) -> bool {
    if !app.session.assembling() || !crate::drag_scope::moves_parts(app) {
        return false;
    }
    let Some((body, ..)) = grabbed(app, proj, p) else { return false };
    let text = match scoped_placement_of(app, &body) {
        Ok(_) => return false,
        Err(Stuck::PlainBody) => tr!(app, "ui.assemble_drag_plain_body", name = &body),
        Err(Stuck::Grounded(name)) => tr!(app, "ui.assemble_drag_grounded", name = &name),
        Err(Stuck::Held(why)) => tr!(app, "ui.assemble_drag_held", why = &crate::i18n::tr_diagnostic(&why)),
        Err(Stuck::JoinedOutside(name)) => tr!(app, "ui.drag_scope_joined_outside", name = &name),
        Err(Stuck::OutsideActive(name)) => tr!(app, "ui.drag_scope_outside_active", name = &name),
    };
    app.set_localized_status(text, false);
    app.viewport.refused_press = true;
    true
}

pub fn active(app: &SolveApp) -> bool {
    app.viewport.occurrence_drag.is_some()
}

/// Whether a drag has moved something and its undo step is still on top of the history: every
/// change since the drag began is then a frame of this drag, which only places components (#35177).
pub(crate) fn owns_design(app: &SolveApp) -> bool {
    app.viewport
        .occurrence_drag
        .as_ref()
        .and_then(|d| d.step.as_ref())
        .is_some_and(|step| app.session.undo.last().is_some_and(|top| Arc::ptr_eq(&top.doc, step)))
}

/// Bring the grabbed point to the pointer at `p`.
pub fn to(app: &mut SolveApp, proj: &Proj, p: Pos2) {
    let Some(mut d) = app.viewport.occurrence_drag.clone() else { return };
    // Something else took the drag's undo step (undo pressed mid-drag): the drag ends there.
    if let Some(doc) = &d.step
        && !app.session.undo.last().is_some_and(|step| Arc::ptr_eq(&step.doc, doc))
    {
        end(app);
        return;
    }
    let (o, dir) = proj.ray(p);
    let facing = dir.dot(d.normal);
    if facing.abs() < 1e-9 {
        return;
    }
    let mut target = o + dir * ((d.origin - o).dot(d.normal) / facing);
    // The part came near a weld, whose bead is built again now: from here on the frames are only shown.
    if !d.held && crate::weld_drag::begin(app, "occurrence.drag", true) == crate::weld_drag::Begin::Shown {
        d.held = true;
        if let Some(drag) = app.viewport.occurrence_drag.as_mut() {
            drag.held = true;
        }
    }
    let Ok(placement) = crate::weld_drag::placement(app, &d.path) else {
        end(app);
        return;
    };
    let at = apply_point(&placement.world, d.local);
    let snapped =
        d.snap.as_ref().and_then(|points| crate::assemble_snap::snap(points, app.viewport.assemble_snap, proj, dir, &placement.world, target - at));
    if let Some(snapped) = snapped {
        target = at + snapped.delta;
    }
    // A flat face that comes near a flat face it faces goes on until the two are flush.
    let flush =
        d.snap.as_ref().and_then(|points| crate::assemble_snap::flush(points, app.viewport.assemble_snap, proj, dir, &placement.world, target - at));
    if let Some(flush) = &flush {
        target = at + flush.delta;
    }
    if let Some(d) = app.viewport.occurrence_drag.as_mut() {
        d.snapped = snapped;
        d.flush = flush;
    }
    if !target.is_finite() || !at.is_finite() || (!d.held && target.dist(at) < 1e-9) {
        return;
    }
    let params = json!({"path": d.path, "at": [at.x, at.y, at.z], "point": [target.x, target.y, target.z], "continuous": true});
    if d.held {
        crate::weld_drag::frame(app, params);
        return;
    }
    let step = run_frame(app, params, d.step);
    // The bodies' boxes of this step come from the drag's motion. Asked for first by the picking
    // or the camera, they would be worked out from every moved mesh again.
    crate::viewport::follow_drag(app);
    if let Some(d) = app.viewport.occurrence_drag.as_mut() {
        d.step = step;
    }
}

/// One frame of a drag: `occurrence.drag` with `params`, keeping the whole drag to one undo
/// step, the first frame's, kept on top while the others run. `step` is the drag's step so far
/// (none before the first frame that moved anything); the step after this frame is returned.
pub(crate) fn run_frame(app: &mut SolveApp, params: serde_json::Value, step: Option<Arc<Document>>) -> Option<Arc<Document>> {
    let own = if step.is_some() { app.session.undo.pop() } else { None };
    let before = app.session.doc.clone();
    let pushed = app.run_now("occurrence.drag", params).is_ok() && !Arc::ptr_eq(&before, &app.session.doc);
    match own {
        Some(own) => {
            if pushed {
                app.session.undo.pop();
            }
            app.session.undo.push(own);
            step
        }
        None if pushed => app.session.undo.last().map(|step| step.doc.clone()),
        None => None,
    }
}

/// Let go: the part stays where it was dragged.
pub fn end(app: &mut SolveApp) {
    let Some(d) = app.viewport.occurrence_drag.take() else { return };
    if d.held {
        crate::weld_drag::let_go(app, "occurrence.drag");
    }
    if let Some(checkpoint) = d.checkpoint {
        let _ = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint": checkpoint, "forget": true}));
    }
}

/// Escape: the part goes back, and the drag leaves no undo step. True when a drag was cancelled.
pub fn cancel(app: &mut SolveApp) -> bool {
    let Some(d) = app.viewport.occurrence_drag.take() else { return false };
    if d.held {
        crate::weld_drag::cancel(app);
    }
    match d.checkpoint {
        Some(checkpoint) => drop(app.session.execute("edit.restore_checkpoint", &json!({"checkpoint": checkpoint}))),
        // Without a checkpoint the drag's own step takes it back.
        None if d.step.is_some() => drop(app.session.execute("edit.undo", &json!({}))),
        None => {}
    }
    true
}

#[cfg(test)]
#[path = "occurrence_drag_tests.rs"]
mod tests;

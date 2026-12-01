//! Dragging a free part puts it somewhere else (#2804): with the design (or the assembly holding
//! it) active, a left-button drag on a part moves its placement in that assembly, the one on the
//! picked body's exact path just inside the active placement. The point grabbed follows the
//! pointer in the plane through it that faces the view. Each frame runs `occurrence.drag`; the
//! whole drag is one undo step, and Escape puts everything back as it was.
//!
//! Floating chains move together whichever member is grabbed. Parts held
//! by joints to something fixed go to `joint_drag`; grounded parts and the active component's
//! own bodies are left to the selection box. Both drags grab the part [`grabbed_face`] finds: a
//! selected part under the pointer comes first, even behind another part (#15648).

use solidcraft_engine::geom::prelude::*;
use std::sync::Arc;

use egui::Pos2;
use serde_json::json;
use solidcore_record::Vec3;
use solidcraft_engine::doc::{Document, IDENTITY, Mat, apply_point, mat_inverse, mat_mul, rigid};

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
    /// Present while the right mouse button rotates the placement.
    rotate_from: Option<Pos2>,
    /// A warmed, one-body placement can be previewed on cached edges instead of remeshing it.
    visual: Option<VisualDrag>,
}

#[derive(Clone, Debug)]
struct VisualDrag {
    doc: Arc<Document>,
    lines: Arc<Vec<[Vec3; 2]>>,
    delta: Mat,
}

/// Make a cheap wireframe preview only when the selected placement is one warmed body and
/// does not share its child placement with another copy.
fn visual_drag(app: &SolveApp, body: &str, path: &[u64], group: &[Vec<u64>]) -> Option<VisualDrag> {
    if group.len() != 1 {
        return None;
    }
    let state = app.session.cached_world_state()?;
    let frames = app.session.doc.body_frames(&app.session.model.state());
    let mut bodies = frames.iter().filter(|(_, _, body_path, _)| body_path.starts_with(path));
    let (name, _, _, _) = bodies.next()?;
    if name != body || bodies.next().is_some() || app.session.occurrence_scope_count(path).ok()? != 1 {
        return None;
    }
    let (mesh, placement) = state.body(body)?.cached_mesh_in_place()?;
    let lines: Vec<_> = mesh
        .edges
        .iter()
        .enumerate()
        .filter(|(index, _)| mesh.edge_pickable(*index))
        .flat_map(|(_, edge)| edge.windows(2))
        .take(2048)
        .map(|segment| [apply_point(&placement, segment[0]), apply_point(&placement, segment[1])])
        .collect();
    if lines.is_empty() {
        return None;
    }
    Some(VisualDrag { doc: app.session.doc.clone(), lines: Arc::new(lines), delta: IDENTITY })
}

/// Draw a dragged single-body placement from its warm reference edges; no per-frame B-rep or
/// display mesh is built while the user moves or rotates it.
pub(crate) fn paint(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let Some(visual) = app.viewport.occurrence_drag.as_ref().and_then(|drag| drag.visual.as_ref()) else { return };
    if visual.delta == IDENTITY {
        return;
    }
    let stroke = egui::Stroke::new(2.0, crate::ui_kit::Tokens::get().manipulator);
    for [a, b] in visual.lines.iter() {
        if let (Some(a), Some(b)) = (
            proj.to_screen(apply_point(&visual.delta, *a)),
            proj.to_screen(apply_point(&visual.delta, *b)),
        ) {
            painter.line_segment([a, b], stroke);
        }
    }
}

/// The placement a drag on `body` moves: the one on its path just inside the active placement.
pub(crate) fn placement_of(app: &SolveApp, body: &str) -> Option<Vec<u64>> {
    let s = &app.session;
    let (_, _, path, _) = s.doc.body_frames(&s.model.state()).into_iter().find(|f| f.0 == body)?;
    let active = if s.active_component == 0 {
        Vec::new()
    } else {
        s.active_occurrence_path
            .clone()
            .filter(|p| s.occurrence_placement(p).is_ok_and(|x| x.component == s.active_component))
            .unwrap_or_else(|| s.doc.first_path(s.active_component))
    };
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
    let faces = |hits: Vec<Hit>| {
        hits.into_iter().take_while(|h| matches!(h, Hit::Face { .. } | Hit::Edge { .. } | Hit::Vertex { .. })).filter_map(|h| match h {
            Hit::Face { body, point, .. } => Some((body, point)),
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
    faces(crate::viewport::pick_all(app, proj, p)).find(|(body, _)| crate::selection::holds_body(s, body)).or(Some(front))
}

/// Begin a drag on the part under `p` when nothing holds it in place. True when one began.
pub fn start(app: &mut SolveApp, proj: &Proj, p: Pos2) -> bool {
    let Some((body, at)) = grabbed_face(app, proj, p) else { return false };
    let Some(path) = placement_of(app, &body) else { return false };
    let s = &app.session;
    let Ok(group) = s.drag_group(&path) else { return false };
    let Some(local) = s.occurrence_placement(&path).ok().and_then(|x| mat_inverse(&x.world)).map(|inv| apply_point(&inv, at)) else {
        return false;
    };
    let visual = visual_drag(app, &body, &path, &group);
    let checkpoint = if visual.is_none() {
        app.session.execute("edit.checkpoint", &json!({})).ok().and_then(|r| r["checkpoint"].as_u64())
    } else {
        None
    };
    app.viewport.occurrence_drag = Some(Drag {
        path, local, origin: at, normal: proj.ray(p).1, checkpoint, step: None, rotate_from: None, visual,
    });
    true
}

/// Copy the picked placement at its current transform, then drag only the new occurrence.
pub(crate) fn start_copy(app: &mut SolveApp, proj: &Proj, p: Pos2) -> bool {
    if active(app) {
        return false;
    }
    let Some((body, at)) = grabbed_face(app, proj, p) else { return false };
    let Some(mut path) = placement_of(app, &body) else { return false };
    let Some(&occurrence) = path.last() else { return false };
    let Ok(placement) = app.session.occurrence_placement(&path) else { return false };
    let Some(inverse) = mat_inverse(&placement.world) else { return false };
    let local = apply_point(&inverse, at);
    let checkpoint = app.session.execute("edit.checkpoint", &json!({})).ok().and_then(|r| r["checkpoint"].as_u64());
    let copied = app.run("occurrence.copy", json!({"occurrence": occurrence, "path": path}))
        .ok().and_then(|reply| reply["occurrence"].as_u64());
    let Some(copied) = copied else {
        if let Some(checkpoint) = checkpoint {
            let _ = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint": checkpoint, "forget": true}));
        }
        return false;
    };
    path.pop();
    path.push(copied);
    let step = app.session.undo.last().map(|step| step.doc.clone());
    app.viewport.occurrence_drag = Some(Drag {
        path, local, origin: at, normal: proj.ray(p).1, checkpoint, step, rotate_from: None, visual: None,
    });
    true
}

/// Whether a right-button placement rotation currently owns the pointer.
pub(crate) fn rotating(app: &SolveApp) -> bool {
    app.viewport.occurrence_drag.as_ref().is_some_and(|drag| drag.rotate_from.is_some())
}

/// Reserve a free single placement on right press. A click without a drag leaves it in place.
pub(crate) fn start_rotate(app: &mut SolveApp, proj: &Proj, p: Pos2) {
    if active(app) {
        return;
    }
    let Some((body, _)) = grabbed_face(app, proj, p) else { return };
    let Some(path) = placement_of(app, &body) else { return };
    let Ok(group) = app.session.drag_group(&path) else { return };
    if group.len() != 1 {
        return;
    }
    let Ok(placement) = app.session.occurrence_placement(&path) else { return };
    let origin = apply_point(&placement.world, Vec3::ZERO);
    let visual = visual_drag(app, &body, &path, &group);
    app.viewport.occurrence_drag = Some(Drag {
        path, local: Vec3::ZERO, origin, normal: Vec3::ZERO, checkpoint: None, step: None,
        rotate_from: Some(p), visual,
    });
}

/// Apply the right-drag motion as incremental world-space rotations, using the view axes.
pub(crate) fn rotate_to(app: &mut SolveApp, proj: &Proj, p: Pos2) {
    let Some(drag) = app.viewport.occurrence_drag.clone() else { return };
    let Some(last) = drag.rotate_from else { return };
    let delta = p - last;
    if delta.length_sq() < 0.01 {
        return;
    }
    if drag.step.as_ref().is_some_and(|doc| !app.session.undo.last().is_some_and(|step| Arc::ptr_eq(&step.doc, doc))) {
        end(app);
        return;
    }
    let Some(&occurrence) = drag.path.last() else { return };
    let (right, up, _) = proj.cam.basis();
    let axis = up * delta.x as f64 + right * delta.y as f64;
    if let Some(current) = app.viewport.occurrence_drag.as_mut()
        && let Some(visual) = current.visual.as_mut()
    {
        let turn = rigid(Vec3::ZERO, drag.origin, axis, delta.length() as f64 * 0.009);
        visual.delta = mat_mul(&turn, &visual.delta);
        current.rotate_from = Some(p);
        return;
    }
    let checkpoint = drag.checkpoint.or_else(|| {
        app.session.execute("edit.checkpoint", &json!({})).ok().and_then(|reply| reply["checkpoint"].as_u64())
    });
    if let Some(current) = app.viewport.occurrence_drag.as_mut() {
        current.rotate_from = Some(p);
        current.checkpoint = checkpoint;
    }
    let origin = drag.origin;
    run_drag_step(
        app,
        &drag,
        "occurrence.move",
        json!({
            "occurrence": occurrence,
            "path": drag.path,
            "space": "world",
            "axis": [axis.x, axis.y, axis.z],
            "angle": delta.length() as f64 * 0.009,
            "origin": [origin.x, origin.y, origin.z]
        }),
    );
}

pub fn active(app: &SolveApp) -> bool {
    app.viewport.occurrence_drag.is_some()
}

/// Bring the grabbed point to the pointer at `p`.
pub fn to(app: &mut SolveApp, proj: &Proj, p: Pos2) {
    if rotating(app) {
        return;
    }
    let Some(d) = app.viewport.occurrence_drag.clone() else { return };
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
    let target = o + dir * ((d.origin - o).dot(d.normal) / facing);
    let Ok(placement) = app.session.occurrence_placement(&d.path) else {
        end(app);
        return;
    };
    let at = apply_point(&placement.world, d.local);
    if !target.is_finite() || !at.is_finite() || target.dist(at) < 1e-9 {
        return;
    }
    if let Some(visual) = app.viewport.occurrence_drag.as_mut().and_then(|drag| drag.visual.as_mut()) {
        if target.is_finite() {
            visual.delta = rigid(target - d.origin, Vec3::ZERO, Vec3::Z, 0.0);
        }
        return;
    }
    let params = json!({"path": d.path, "at": [at.x, at.y, at.z], "point": [target.x, target.y, target.z], "continuous": true});
    run_drag_step(app, &d, "occurrence.drag", params);
}

/// Keep each frame of a drag under its initial history entry, so the full gesture is one undo step.
fn run_drag_step(app: &mut SolveApp, drag: &Drag, command: &str, params: serde_json::Value) {
    let own = if drag.step.is_some() { app.session.undo.pop() } else { None };
    let before = app.session.doc.clone();
    let pushed = app.run(command, params).is_ok() && !Arc::ptr_eq(&before, &app.session.doc);
    match own {
        Some(step) => {
            if pushed {
                app.session.undo.pop();
            }
            app.session.undo.push(step);
        }
        None if pushed => {
            let step = app.session.undo.last().map(|step| step.doc.clone());
            if let Some(current) = app.viewport.occurrence_drag.as_mut() {
                current.step = step;
            }
        }
        None => {}
    }
}

/// Let go: the part stays where it was dragged.
pub fn end(app: &mut SolveApp) {
    let Some(drag) = app.viewport.occurrence_drag.take() else { return };
    if let Some(visual) = drag.visual {
        if visual.delta == IDENTITY || !Arc::ptr_eq(&visual.doc, &app.session.doc) {
            return;
        }
        if let Some(occurrence) = drag.path.last() {
            // Internal matrices are column-major; the command takes its world matrix by rows.
            let matrix: [[f64; 4]; 3] = std::array::from_fn(|row| std::array::from_fn(|column| visual.delta[column][row]));
            let _ = app.run("occurrence.move", json!({
                "occurrence": occurrence, "path": drag.path, "space": "world", "matrix": matrix
            }));
        }
    } else if let Some(checkpoint) = drag.checkpoint {
        let _ = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint": checkpoint, "forget": true}));
    }
}

/// Escape: the part goes back, and the drag leaves no undo step. True when a drag was cancelled.
pub fn cancel(app: &mut SolveApp) -> bool {
    let Some(d) = app.viewport.occurrence_drag.take() else { return false };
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

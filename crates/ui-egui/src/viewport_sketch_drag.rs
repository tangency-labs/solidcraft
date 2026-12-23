//! Dragging the geometry of the sketch being edited: its points, curves and dimension text, with
//! its text's handles and 3D points. One frame of the drag from the press to the release, called by
//! the view's own frame (`show_view`) while nothing else owns the pointer.

use cad_values::Vec2;
use egui::Pos2;
use serde_json::json;

use super::{
    Hit, Proj, SolveApp, active_sketch_point, dragged_with, pick, point_at_midpoint, point_drag_mapping, preview_handle_at, sketch_dragging,
    store_preview_handle,
};
use crate::sketch_view::{InHand, in_hand};

/// Start, follow and end a drag of the open sketch's geometry on this frame's input. `drag_at` is
/// where the pointer drags to, also over a panel inside the view; `hover` is `None` there.
pub(super) fn drag(
    app: &mut SolveApp,
    ui: &egui::Ui,
    resp: &egui::Response,
    proj: &Proj,
    drag_at: Option<Pos2>,
    hover: Option<Pos2>,
    mods: egui::Modifiers,
) {
    // Undo, or any other change, took away the working copy the drag shows on a sheet: the drag is
    // over, and the pointer moves nothing more until it is pressed again.
    if app.viewport.point_drag.is_some() && app.viewport.sheet_drag_live && app.session.sheet_sketch_drag().is_none() {
        app.viewport.point_drag = None;
        crate::drag_snap::reset_drag();
        crate::sketch_text_move::end_drag(app);
        ui.ctx().stop_dragging();
        return;
    }
    let on_plane = |app: &SolveApp, p: Pos2| active_sketch_point(app, proj, p);
    // What a drag starts on: a drawn 3D point, then a dimension's text, then sketch geometry
    // (before the dimension's lines, which end on the geometry they measure), as for clicks.
    let grabbed = resp
        .drag_started_by(egui::PointerButton::Primary)
        .then(|| ui.input(|i| i.pointer.press_origin()))
        .flatten()
        .filter(|a| !crate::sketch_text_handles::drag_start(app, proj, *a) && !crate::sketch3d::drag_start(app, proj, *a))
        .map(|a| (a, pick(app, proj, a).into_iter().next()));
    // A drag from a tangent handle a selected spline only shows stores its handles first,
    // in the drag's undo step (#6502).
    let undo_before = app.session.undo.len();
    let mut stored_handle = false;
    let grabbed = grabbed.map(|(a, hit)| match preview_handle_at(app, proj, a) {
        Some((curve, k, mirrored)) => match store_preview_handle(app, &curve, k, mirrored) {
            Some(handle) => {
                stored_handle = true;
                (a, Some(handle))
            }
            None => (a, hit),
        },
        None => (a, hit),
    });
    if let Some((a, hit)) = &grabbed
        && !crate::sketch_text_handles::dragging(app)
        && let Some(q) = on_plane(app, *a)
    {
        let on_geometry = matches!(hit, Some(Hit::SketchPoint { .. } | Hit::SketchMidpoint { .. } | Hit::SketchCurve { .. }));
        crate::dim_view::drag_start(app, (ui.ctx().viewport_id(), proj.rect), *a, q, on_geometry);
    }
    if sketch_dragging(app) {
        app.viewport.hover = None;
    }
    if crate::sketch3d::dragging()
        && (resp.dragged_by(egui::PointerButton::Primary) || resp.drag_stopped())
        && let Some(p) = drag_at
    {
        crate::sketch3d::drag_to(app, proj, p);
    }
    if crate::sketch_text_handles::dragging(app)
        && (resp.dragged_by(egui::PointerButton::Primary) || resp.drag_stopped())
        && let Some(p) = drag_at
    {
        crate::sketch_text_handles::drag_to(app, proj, p, mods.shift);
    }
    if crate::dim_view::dragging()
        && (resp.dragged_by(egui::PointerButton::Primary) || resp.drag_stopped())
        && let Some(q) = drag_at.and_then(|p| on_plane(app, p))
    {
        crate::dim_view::drag_to(app, q);
    }
    // A point or a curve of the sketch being edited follows a drag that starts on it.
    if let Some((a, hit)) = grabbed
        && !crate::dim_view::dragging()
        && !crate::sketch3d::dragging()
        && !crate::sketch_text_handles::dragging(app)
    {
        let active = in_hand(app).map(InHand::id);
        // Off the sketch's own geometry, a drag from inside the selected text's frame moves
        // the text, also from the space between its letters (#8835).
        let own = matches!(&hit, Some(Hit::SketchPoint { sketch, .. } | Hit::SketchMidpoint { sketch, .. } | Hit::SketchCurve { sketch, .. }) if Some(*sketch) == active);
        let hit = if own { hit } else { crate::sketch_text_handles::grab_inside(app, proj, a).or(hit) };
        let hit = hit.map(|hit| point_at_midpoint(app, hit));
        match hit {
            Some(Hit::SketchPoint { sketch, id, at }) if Some(sketch) == active => {
                // A point dragged with the rest of a selection slides with it, from where it
                // was grabbed, rather than going to the cursor.
                let pointer_at = on_plane(app, a).unwrap_or(at);
                let grab = (!dragged_with(app, &id).is_empty()).then_some(pointer_at);
                // The mirrored end of a guide moves opposite to its stored handle point.
                // From the sketch as shown: projected geometry may have moved a fit point.
                let (offset, mirrored) = in_hand(app)
                    .and_then(|hand| {
                        let st = hand.shown_world(app);
                        st.sketch(sketch).map(|ss| point_drag_mapping(&ss.sketch, &id, at, pointer_at, &app.session.selection))
                    })
                    .unwrap_or((Vec2::ZERO, false));
                let depth = if stored_handle { undo_before } else { app.session.undo.len() };
                app.viewport.point_drag = Some((id, depth, grab, offset, mirrored))
            }
            Some(Hit::SketchCurve { sketch, id, ink_frame: None, .. } | Hit::SketchMidpoint { sketch, id, .. }) if Some(sketch) == active => {
                app.viewport.point_drag = on_plane(app, a).map(|q| (id, app.session.undo.len(), Some(q), Vec2::ZERO, false));
            }
            _ => {}
        }
        if let Some((id, _, _, _, _)) = &app.viewport.point_drag {
            app.viewport.hover = None;
            app.viewport.sheet_drag_live = false;
            crate::drag_snap::reset_drag();
            let link = in_hand(app).and_then(|hand| hand.record(&app.session)).and_then(|sk| {
                let link = sk
                    .curve_index(id)
                    .and_then(|i| sk.curves.get(i))
                    .and_then(|c| c.link.as_deref())
                    .or_else(|| sk.resolve_point(id).and_then(|i| sk.points.get(i)).and_then(|p| p.link.as_deref()))?;
                sk.link(link).filter(|l| l.kind == solidcraft_engine::sketch::LinkKind::Text).map(|l| l.id.clone())
            });
            if let Some(link) = link
                && let Some(q) = on_plane(app, a)
            {
                if let Some((_, _, grab, _, _)) = &mut app.viewport.point_drag {
                    *grab = Some(q);
                }
                if let Ok(result) = app.session.execute("edit.checkpoint", &json!({}))
                    && let Some(checkpoint) = result["checkpoint"].as_u64()
                {
                    app.viewport.text_drag = Some((checkpoint, link));
                }
            }
        }
    }
    if let Some((id, depth, grab, offset, mirrored)) = app.viewport.point_drag.clone()
        && (resp.dragged_by(egui::PointerButton::Primary) || resp.drag_stopped())
        && let Some(mut q) = drag_at.and_then(|p| on_plane(app, p))
    {
        q = if mirrored { offset - q } else { q + offset };
        let from = grab.map_or(q, |point| if mirrored { offset - point } else { point + offset });
        let with = dragged_with(app, &id);
        let q_raw = q;
        // Snap the dragged point (or the line's ends / curve tangency) near the cursor.
        // Over a panel the geometry under the pointer is hidden: nothing snaps there, and no
        // snap found earlier is kept for the release.
        let (snap, snap_mm_px) = if hover.is_none() {
            crate::drag_snap::clear();
            (None, 0.0)
        } else {
            let found = in_hand(app).and_then(|hand| {
                let st = hand.shown_world(app);
                let ss = st.sketch(hand.id())?;
                let sk = &ss.sketch;
                let (own, exclude) = crate::drag_snap::moving_points(sk, std::iter::once(id.as_str()).chain(with.iter().map(String::as_str)));
                if own.iter().any(|&p| sk.point_locked(p)) {
                    return Some((crate::drag_snap::find(sk, &[], &[], 0.0), 0.0));
                }
                let px_per_mm = crate::sketch_tools::sketch_px_per_mm(&ss.plane, proj, q_raw)?;
                let mm_px = 1.0 / (px_per_mm as f64).max(1e-9);
                let d = q_raw - from;
                let moving: Vec<(usize, Vec2)> =
                    own.iter().filter_map(|&p| if grab.is_some() { sk.point(p).map(|x| (p, x + d)) } else { Some((p, q_raw)) }).collect();
                Some((crate::drag_snap::find_for_drag(sk, &id, q_raw, d, &moving, &exclude, mm_px), mm_px))
            });
            found.unwrap_or((None, 0.0))
        };
        if let Some(s) = &snap {
            q += s.offset;
        }
        // Each frame re-solves the sketch only (`live`); the model follows when the drag ends.
        let run_drag = |app: &mut SolveApp, drag_from: Vec2, target: Vec2| -> Vec2 {
            let params = json!({"entity": id, "with": with, "from": [drag_from.x, drag_from.y], "to": [target.x, target.y], "live": true});
            match app.session.execute("sketch.drag", &params) {
                Ok(r) => {
                    app.session.undo.truncate(depth + 1);
                    app.viewport.sheet_drag_live = app.session.sheet_sketch_drag().is_some();
                    // Budget-limited progress continues even when the mouse stops. A stalled
                    // search asks for no more frames; release gets one bounded final attempt.
                    if r.get("retry").and_then(serde_json::Value::as_bool) == Some(true) && !resp.drag_stopped() {
                        ui.ctx().request_repaint();
                    }
                    r.get("at").and_then(solidcraft_engine::params::vec2).unwrap_or(target)
                }
                Err(_) => drag_from,
            }
        };
        let before_pts: Vec<Vec2> = in_hand(app)
            .and_then(|hand| hand.shown_world(app).sketch(hand.id()).map(|ss| ss.sketch.points.iter().map(|p| p.pos).collect()))
            .unwrap_or_default();
        let mut at = run_drag(app, from, q);
        if let Some(ss) = in_hand(app).and_then(|hand| hand.solved(&app.session)) {
            crate::drag_snap::record_moved(&before_pts, &ss.sketch);
        }
        // If an existing constraint prevented the geometry from reaching the snap target,
        // fall back to the unsnapped drag position and drop the snap so it never flickers.
        if let Some(s) = &snap {
            let satisfied = in_hand(app)
                .and_then(|hand| hand.solved(&app.session))
                .is_some_and(|ss| crate::drag_snap::satisfied_after_drag(&ss.sketch, s, snap_mm_px));
            if !satisfied {
                crate::drag_snap::clear();
                at = run_drag(app, at, q_raw);
            }
        }
        // The grab stays on the geometry: what it could not follow this frame it catches up
        // with on the next one instead of lagging the cursor for the rest of the drag.
        // `grab` is where the pointer is, `at` where the point got to: back through the offset
        // (or the handle mirror) to the pointer.
        if grab.is_some() {
            let pointer = if mirrored { offset - at } else { at - offset };
            app.viewport.point_drag = Some((id, depth, Some(pointer), offset, mirrored));
        }
    }
    if resp.drag_stopped() {
        crate::sketch_text_handles::drag_end(app);
        if let Some((_, depth, _, _, _)) = app.viewport.point_drag.clone() {
            // Letting go on a point, midpoint or curve adds the matching constraint, then the
            // whole model follows the drag, all in the drag's undo step.
            super::save_sketch_drag(app, &json!({ "constraint": crate::drag_snap::release() }));
            app.session.undo.truncate(depth + 1);
        }
        crate::drag_snap::reset_drag();
        app.viewport.point_drag = None;
        crate::sketch_text_move::end_drag(app);
        crate::dim_view::drag_end();
        crate::sketch3d::drag_end();
    }
}

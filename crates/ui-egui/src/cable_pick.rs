//! Cable draft input and feedback on the model canvas. The view owns navigation;
//! these gestures only change the draft. A pull uses the *solved* spans that were
//! visible at the press, not a straight chord between their anchors.

use crate::SolveApp;
use crate::assemble_snap::REACH;
use crate::cable_route::{CableDraft, Pick, Pull, point};
use crate::viewport::exact_pick::{self, EdgeSite, Snap, Target};
use crate::viewport::{Hit, Proj, primary_released_at, tool_click_at};
use cad_geom::lean_geom::GuideProfile;
use cad_values::{Plane, Vec3};
use egui::{Color32, CursorIcon, Painter, PointerButton, Pos2, Stroke};
use serde_json::Value;
use solidcraft_engine::geom::PlaneGeom as _;
use solidcraft_theme::Tokens;

#[derive(Clone, Copy, Debug)]
enum Grip {
    Anchor(usize),
    Span { span: usize, fraction: f64 },
}

/// Keep both the material point and its original depth fixed as preview solves
/// arrive. Keeping the cursor offset avoids a jump when grabbing near a handle.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CableDrag {
    grip: Grip,
    scripted: bool,
    plane: Plane,
    offset: egui::Vec2,
    press: Pos2,
    at: Vec3,
}

fn screen(proj: &Proj, point: Vec3) -> Option<Pos2> {
    proj.to_screen(point).filter(|p| p.is_finite())
}

impl CableDrag {
    fn grab(draft: &CableDraft, proj: &Proj, press: Pos2, scripted: bool) -> Option<Self> {
        if !matches!(draft.pick, Pick::Point | Pick::None) {
            return None;
        }
        let handles = draft.anchors.iter().enumerate().filter_map(|(i, a)| {
            let point = a.point?;
            Some(((Grip::Anchor(i), point), screen(proj, point)?))
        });
        let (grip, at) = if let Some((anchor, _)) = crate::selection::nearest_glyph(handles, press, REACH) {
            if draft.inherited_start && matches!(anchor.0, Grip::Anchor(0)) {
                return None;
            }
            anchor
        } else {
            if draft.busy || !draft.flexible || draft.spans.len() != draft.anchors.len().saturating_sub(1) {
                return None;
            }
            let p = press - proj.rect.min;
            let hit = solidcraft_viewport::nearest_drawn_point(
                &proj.cam,
                f64::from(proj.rect.width()),
                f64::from(proj.rect.height()),
                (f64::from(p.x), f64::from(p.y)),
                draft.spans.iter().map(Vec::as_slice).enumerate(),
            )?;
            if hit.gap > f64::from(REACH) {
                return None;
            }
            let fraction = cad_geom::polyline::polyline_fraction_at(draft.spans.get(hit.line)?, hit.point)?;
            if !(0.0 < fraction && fraction < 1.0) {
                return None;
            }
            (Grip::Span { span: hit.line, fraction }, hit.point)
        };
        let (x, y, _) = proj.cam.basis();
        Some(Self { grip, scripted, plane: Plane { origin: at, x, y }, offset: screen(proj, at)? - press, press, at })
    }

    fn target(&self, proj: &Proj, pos: Pos2) -> Option<Vec3> {
        let (origin, direction) = proj.ray(pos + self.offset);
        self.plane.intersect_ray(origin, direction).filter(|p| p.is_finite())
    }

    fn follow(mut self, draft: &mut CableDraft, ui: &egui::Ui, proj: &Proj) -> bool {
        let release = primary_released_at(ui);
        let pointer = release.or_else(|| ui.input(|i| i.pointer.interact_pos()));
        let Some(pos) = pointer.filter(|p| p.is_finite() && (release.is_some() || ui.input(|i| i.pointer.primary_down()))) else {
            draft.cancel_drag();
            ui.ctx().request_repaint();
            return true;
        };
        let xy = |p: Pos2| (f64::from(p.x), f64::from(p.y));
        let slop = ui.ctx().options(|o| f64::from(o.input_options.max_click_dist));
        if !draft.dragging && !solidcraft_viewport::moved_past(xy(pos), xy(self.press), slop) {
            if release.is_some() {
                draft.drag = None;
            }
            return false;
        }
        if let Some(at) = self.target(proj, pos)
            && at != self.at
        {
            self.at = at;
            draft.drag = Some(self);
            match self.grip {
                Grip::Anchor(i) => draft.drag_anchor(i, at),
                Grip::Span { span, fraction } => draft.drag_span(Pull { span, fraction, point: at }),
            }
            ui.ctx().request_repaint();
        }
        if release.is_some() {
            draft.release();
            ui.ctx().request_repaint();
        } else {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }
        true
    }
}

/// A failed path lookup on an assembly part must not silently turn into a root pin.
fn placement(session: &solidcraft_engine::Session, body: &str) -> Option<(Vec<u64>, String)> {
    if let Some(path) = crate::dialogs::body_placement_path(session, body) {
        let placement = session.shown_occurrence_placement(&path).ok()?;
        Some((path, placement.name))
    } else {
        let world = session.world_state().ok()?;
        (session.doc.model_body_component(world.body(body)?) == 0).then(|| (Vec::new(), body.to_owned()))
    }
}

/// A midpoint keeps an ordinary hover stable and avoids picking a vertex. But a
/// neighbour can share only the middle of this edge. If the preview refused it,
/// retry the exact hit, keeping that witness only while hovering this placed edge.
fn guide_witness(draft: &CableDraft, previous: Option<&Hit>, snap: &Snap, click: bool, ctx: &egui::Context) -> Option<Vec3> {
    let Hit::Edge { mid, point, .. } = snap.hit else { return None };
    let last = draft.hover_edge.filter(|_| previous.is_some_and(|hit| crate::viewport::same_target(hit, &snap.hit)));
    let site = snap.edge_site?;
    if matches!(site, EdgeSite::End) {
        return Some(last.filter(|_| draft.hover.is_some()).unwrap_or(mid));
    }
    // Even a hidden copy may share the clicked point. Let route.guide decide
    // uniqueness there, never at a different station chosen to avoid that copy.
    if click {
        return Some(point);
    }
    if matches!(site, EdgeSite::Shared) || last.is_some_and(|at| at != mid || draft.error.is_some()) {
        // Don't launch a job per pixel as the pointer moves along an invalid edge.
        if last.is_some() && previous != Some(&snap.hit) {
            ctx.request_repaint();
            return last;
        }
        return Some(point);
    }
    Some(last.unwrap_or(mid))
}

pub(crate) fn input(
    app: &mut SolveApp,
    ui: &egui::Ui,
    resp: &egui::Response,
    proj: &Proj,
    hover: Option<Pos2>,
    pressed_here: bool,
    blocked: bool,
) -> Option<Snap> {
    let draft = app.cable_route.as_mut()?;
    // Only a physical drag can lose its release to another window. The control
    // channel can click and drag in a background window, just as in Form mode.
    let lost_drag = draft.drag.is_some_and(|drag| !drag.scripted) && !ui.input(|i| i.focused);
    if blocked || draft.applying || lost_drag {
        if draft.drag.is_some() {
            draft.cancel_drag();
            ui.ctx().request_repaint();
        }
        if draft.hover_edge(None) {
            ui.ctx().request_repaint();
        }
        return None;
    }
    if pressed_here
        && (app.synthetic_primary_press || ui.input(|i| i.focused))
        && let Some(press) = app.viewport.press_at.filter(|p| proj.rect.contains(*p))
    {
        draft.drag = CableDrag::grab(draft, proj, press, app.synthetic_primary_press);
    }
    if let Some(drag) = draft.drag
        && drag.follow(draft, ui, proj)
    {
        return None;
    }
    let Some(pos) = hover else {
        if draft.hover_edge(None) {
            ui.ctx().request_repaint();
        }
        return None;
    };
    if CableDrag::grab(draft, proj, pos, false).is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    } else if draft.pick != Pick::None {
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
    }
    let target = match draft.pick {
        Pick::Point | Pick::Replace(_) => Target::Point,
        Pick::Guide => Target::Edge,
        Pick::None => return None,
    };
    let click = resp.clicked_by(PointerButton::Primary);
    let pos = if click { tool_click_at(app, ui.ctx(), proj.rect, primary_released_at(ui).unwrap_or(pos)) } else { pos };
    let snap = exact_pick::nearest(app, proj, pos, target);
    let draft = app.cable_route.as_mut()?;
    let edge = snap.as_ref().and_then(|s| guide_witness(draft, app.viewport.hover.as_ref(), s, click, ui.ctx()));
    if draft.pick == Pick::Guide && draft.hover_edge(edge) {
        ui.ctx().request_repaint();
    }
    if click && let Some(snap) = &snap {
        match &snap.hit {
            Hit::Edge { .. } => draft.pick_edge(edge?),
            Hit::Vertex { body, point } => {
                let (path, label) = placement(&app.session, body)?;
                draft.pick_point(path, label, *point);
            }
            _ => return None,
        }
        ui.ctx().request_repaint();
    }
    snap
}

fn profile(guide: &Value) -> Option<GuideProfile> {
    GuideProfile::over_edge(
        point(guide.get("point").or_else(|| guide.get("at"))?)?,
        point(guide.get("along")?)?,
        point(guide.get("normal")?)?,
        guide.get("radius")?.as_f64()?,
        0.0,
    )
}

/// Close grips can leave room beside them but not above or below. Don't put
/// the connector's number on the far side of its clip, or vice versa.
fn anchor_number(p: Pos2, digits: usize, view: egui::Rect, grips: &[Option<Pos2>], chips: &[egui::Rect]) -> Option<egui::Rect> {
    crate::tools::chip_spot(p, digits, view, &|spot| {
        let centre = spot.center();
        chips.iter().any(|chip| chip.intersects(spot))
            || grips.iter().flatten().any(|&q| q != p && (spot.distance_to_pos(q) < 7.0 || centre.distance_sq(q) < centre.distance_sq(p)))
    })
}

pub(crate) fn paint(draft: &CableDraft, painter: &Painter, proj: &Proj, snap: Option<&Snap>) {
    let t = Tokens::view();
    let mut segments = Vec::new();
    let mut stroke = |a, b, width, color: Color32| {
        if let (Some(p), Some(q)) = (screen(proj, a), screen(proj, b)) {
            segments.push(([p, q], Stroke::new(width, color)));
        }
    };
    for span in &draft.spans {
        for pair in span.windows(2) {
            let px = f64::from(proj.rect.height()) * draft.od.unwrap_or_default() / (2.0 * proj.cam.half_height_at(pair[0]));
            let width = if px.is_finite() { px.clamp(2.5, 14.0) as f32 } else { 2.5 };
            stroke(pair[0], pair[1], width, t.sel_edge);
        }
    }
    if draft.spans.is_empty() && draft.error.is_none() {
        // A construction line, not a solved cable. Do not bridge a broken anchor.
        for pair in draft.anchors.windows(2) {
            if let (Some(a), Some(b)) = (pair[0].point, pair[1].point) {
                stroke(a, b, 1.0, t.sketch_centerline);
            }
        }
    }
    // Draw the actual or virtual *material* corner, not the centreline displaced
    // by half the cable diameter. Show both tangents to make the chosen side clear.
    let guide = draft.guide.as_ref().filter(|_| draft.flexible);
    let hover = draft.hover.as_ref().filter(|_| draft.pick == Pick::Guide);
    for (guide, color) in [(guide, t.manipulator), (hover, t.hover_edge)] {
        let Some(round) = guide.and_then(profile) else { continue };
        let turn = round.radius * std::f64::consts::FRAC_PI_2;
        let mut prev = round.point(-round.radius);
        for i in 0..=24 {
            let next = round.point(turn * f64::from(i) / 24.0);
            stroke(prev, next, 3.0, color);
            prev = next;
        }
        stroke(prev, round.point(turn + round.radius), 3.0, color);
    }
    // Lay down all the outlines first so the rim at each segment's cap doesn't
    // leave a cross-bar through the previous segment.
    for (ends, fill) in &segments {
        painter.line_segment(*ends, Stroke::new(fill.width + 2.0, t.sel_edge_rim));
    }
    for (ends, fill) in segments {
        painter.line_segment(ends, fill);
    }
    // A clip can be only a few pixels from its connector. Keep the numbers
    // off each other and the other grips without moving any pick target.
    let grips: Vec<_> = draft.anchors.iter().map(|a| a.point.and_then(|at| screen(proj, at))).collect();
    let mut chips: Vec<egui::Rect> = Vec::new();
    for (i, grip) in grips.iter().enumerate() {
        let Some(p) = *grip else { continue };
        let edge = if draft.pick == Pick::Replace(i) { t.hover_edge } else { t.sel_edge };
        painter.circle(p, 6.0, t.sel_vertex, Stroke::new(2.0, edge));
        let number = (i + 1).to_string();
        if let Some(spot) = anchor_number(p, number.len(), proj.rect, &grips, &chips) {
            chips.push(crate::icons::markers::pick_number(painter, &t, spot.center(), &number));
        }
    }
    if draft.dragging
        && let Some(p) = draft.drag.and_then(|drag| screen(proj, drag.at))
    {
        painter.circle(p, 6.0, t.hover_edge_halo, Stroke::new(2.0, t.hover_edge));
    }
    for p in draft.risks.iter().filter_map(|at| screen(proj, *at)) {
        painter.circle_stroke(p, REACH, Stroke::new(5.0, t.sketch_halo));
        painter.circle_stroke(p, REACH, Stroke::new(3.0, t.warning));
    }
    if let Some(Snap { hit: Hit::Vertex { point, .. }, kind: Some(kind), .. }) = snap
        && let Some(p) = screen(proj, *point)
    {
        crate::snap_wake::glyph(painter, p, *kind);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::vec2;
    use solidcraft_engine::geom::Vec3Geom as _;

    #[test]
    fn cable_numbers_do_not_swap_at_a_close_connector_and_clip() {
        let view = egui::Rect::from_min_size(Pos2::ZERO, vec2(960.0, 600.0));
        let (a, b) = (egui::pos2(309.0, 326.0), egui::pos2(312.0, 326.0));
        for (p, q) in [(a, b), (b, a)] {
            let grips = [Some(p), None, Some(q)];
            let first = anchor_number(p, 1, view, &grips, &[]).unwrap();
            let second = anchor_number(q, 1, view, &grips, &[first]).unwrap();
            assert!(!first.intersects(second));
            assert!(first.center().distance(p) < first.center().distance(q));
            assert!(second.center().distance(q) < second.center().distance(p));
        }
    }

    #[test]
    fn cable_pull_keeps_world_arc_fraction_depth_and_grab_offset_in_perspective() {
        let mut cam = solidcraft_viewport::Camera { distance: 160.0, fov: 0.6, ..Default::default() };
        cam.set_view(solidcraft_viewport::StandardView::Top);
        let rect = egui::Rect::from_min_size(egui::pos2(32.0, 80.0), vec2(800.0, 600.0));
        let proj = Proj { cam, rect, vp: cam.view_proj(4.0 / 3.0, 100.0), bounds: None };
        let (a, b, c) = (Vec3::new(-20.0, -20.0, 0.0), Vec3::new(-20.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 30.0));
        let mut draft = CableDraft::default();
        for at in [a, c] {
            draft.pick_point(Vec::new(), String::new(), at);
        }
        draft.spans = vec![vec![a, b, c]];
        // AB is 20, BC is 50. Halfway along BC is (20 + 25) / 70 of the span.
        let held = Vec3::new(0.0, 0.0, 15.0);
        let offset = vec2(0.0, 3.0);
        let press = proj.to_screen(held).unwrap() + offset;
        let drag = CableDrag::grab(&draft, &proj, press, false).unwrap();
        assert!(matches!(drag.grip, Grip::Span { span: 0, fraction } if (fraction - 45.0/70.0).abs() < 1e-6));
        let to = Vec3::new(5.0, 7.0, 15.0);
        assert!(drag.target(&proj, proj.to_screen(to).unwrap() + offset).unwrap().dist(to) < 1e-4);
        draft.flexible = false;
        assert!(CableDrag::grab(&draft, &proj, press, false).is_none());
        assert!(matches!(CableDrag::grab(&draft, &proj, proj.to_screen(a).unwrap(), false).unwrap().grip, Grip::Anchor(0)));
    }
}

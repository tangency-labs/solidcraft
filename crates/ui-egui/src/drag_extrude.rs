//! Extrude by dragging: press on a planar face (or a sketch profile) and pull. Once the pointer
//! has moved far enough upward, or along the surface's normal on screen, Extrude starts on the
//! pick; the distance follows the pointer along the normal in steps. Moving the pointer sideways
//! while pulling sets the step: to the right it grows, to the left it shrinks. The step
//! follows the design's units (0.01 mm or 0.001 in at the fine end). The initial
//! ladder position still follows camera zoom and the nested viewport grid. The step and distance show beside the pointer. Letting go
//! leaves the Extrude window open to adjust and confirm with OK. A press that goes any other
//! way stays a box selection.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use egui::Pos2;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::view::{GridDrawContext, GridLadder, manipulator_snap_step};

use crate::SolveApp;
use crate::dialogs::{Kind, planar_face};
use crate::viewport::{Hit, Proj};

/// Screen distance the pointer must travel before a press counts as a pull.
const START_PX: f32 = 6.0;
/// How closely (cosine) a drag must follow the normal's screen direction to start a pull.
const ALIGNED: f32 = 0.8;
/// Screen distance the pointer travels sideways for one step of the ladder.
const PX_PER_STEP: f32 = 44.0;

/// Sideways step ladder in design units from the nested grid (fine and minor at each level).
fn grid_step_ladder(ladder: GridLadder, scale: f64) -> Vec<f64> {
    let n = f64::from(ladder.uniform_factor().max(2));
    let mut out: Vec<f64> = Vec::new();
    for k in -4..=6 {
        let minor = ladder.minor_at_level(k);
        let fine = minor / n;
        for mm in [fine, minor] {
            let u = mm / scale;
            if u.is_finite() && u > 0.0 && !out.iter().any(|s| (*s - u).abs() < u * 1e-9) {
                out.push(u);
            }
        }
    }
    out.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// One ladder unit expressed in model millimetres. Camera zoom changes travel per pixel,
/// not the increments written to the model (#9035).
fn step_scale(doc: &solidcraft_engine::doc::Document) -> f64 {
    let unit = crate::length_input::unit(doc);
    let mm_per_unit = solidcraft_engine::doc::expr::unit_info(unit).map_or(1.0, |(_, scale)| scale);
    if matches!(unit, "in" | "inch") { mm_per_unit / 10.0 } else { mm_per_unit }
}

/// The ladder position nearest to `step`, in the ladder's units.
fn nearest_step(steps: &[f64], step: f64) -> usize {
    if steps.is_empty() {
        return 0;
    }
    steps.iter().enumerate().min_by(|(_, a), (_, b)| (*a / step).det_ln().abs().total_cmp(&(*b / step).det_ln().abs())).map(|(i, _)| i).unwrap_or(0)
}

/// The ladder position `dx` screen points sideways from `base`, clamped to the ladder.
fn step_index(steps: &[f64], base: usize, dx: f32) -> usize {
    let moved = (dx / PX_PER_STEP).round() as i64;
    (base as i64 + moved).clamp(0, steps.len().saturating_sub(1) as i64) as usize
}

/// A press on a surface that may turn into a pull.
#[derive(Clone, Debug)]
pub struct Gesture {
    press: Pos2,
    sel: Sel,
    /// A point on the surface where it was pressed, and its unit normal.
    base: Vec3,
    normal: Vec3,
    /// Where along the normal the press was: the distance is measured from here.
    grab: f64,
    /// Extrude has started (the window is open and follows the pointer).
    started: bool,
    /// The step at the start (a ladder position) and the pointer's x there: sideways moves
    /// from it change the step.
    step0: usize,
    x0: f32,
    /// Ladder rungs in design units for this pull.
    steps: Vec<f64>,
    /// The step now, and where the pointer is, for the label.
    step: f64,
    at: Pos2,
}

#[derive(Debug, Default)]
pub struct State {
    gesture: Option<Gesture>,
    /// The step of the last pull, shown in the window until it closes.
    last_step: Option<f64>,
}

/// A pull has started: the box selection stays out of it.
pub fn started(app: &SolveApp) -> bool {
    app.viewport.drag_extrude.gesture.as_ref().is_some_and(|g| g.started)
}

/// Note a press at `at` when it is on a planar face or a profile.
pub fn press(app: &mut SolveApp, proj: &Proj, at: Pos2) {
    app.viewport.drag_extrude.gesture = None;
    if !app.preferences.direct_interaction {
        return;
    }
    let hits = crate::viewport::pick(app, proj, at);
    let Some((hit, Some(sel))) = crate::viewport::candidate(app, &hits).map(|(h, s)| (h, Some(s))) else { return };
    let (o, d) = proj.ray(at);
    let (base, normal) = match (&hit, &sel) {
        (Hit::Face { point, .. }, Sel::Face { body, index, .. }) => match planar_face(&app.session, body, *index) {
            Some((_, n)) => (*point, n),
            None => return,
        },
        (Hit::Profile { sketch, .. }, Sel::Profile { .. }) => {
            let Some(plane) = crate::canvas::profile_plane(app, *sketch) else { return };
            match plane.intersect_ray(o, d) {
                Some(p) => (p, plane.normal()),
                None => return,
            }
        }
        _ => return,
    };
    let Some(grab) = crate::canvas::along(proj, at, base, normal) else { return };
    let ladder = crate::prefs::grid_ladder(&app.preferences, &app.session.doc.units);
    let scale = step_scale(&app.session.doc);
    let steps = grid_step_ladder(ladder, scale);
    let viewport_px = f64::from(proj.rect.height().max(1.0)) * f64::from(app.viewport.pixels_per_point());
    let grid_ctx = GridDrawContext { ladder, viewport_height_px: viewport_px };
    let snap_mm = manipulator_snap_step(app.cam.half_height(), grid_ctx);
    app.viewport.drag_extrude.gesture = Some(Gesture {
        press: at,
        sel,
        base,
        normal,
        grab,
        started: false,
        step0: nearest_step(&steps, snap_mm / scale),
        x0: at.x,
        steps,
        step: 0.0,
        at,
    });
}

/// Whether the move from the press to `p` is a pull: upward, or along the normal on screen.
fn pulls(proj: &Proj, g: &Gesture, p: Pos2) -> bool {
    let delta = p - g.press;
    if delta.length() < START_PX {
        return false;
    }
    let unit = delta / delta.length();
    let upward = delta.y < 0.0 && -unit.y > ALIGNED;
    let along_normal = proj
        .to_screen(g.base)
        .zip(proj.to_screen(g.base + g.normal))
        .map(|(a, b)| b - a)
        .filter(|n| n.length() > 1e-3)
        .is_some_and(|n| (n / n.length()).dot(unit).abs() > ALIGNED);
    upward || along_normal
}

/// The pointer is at `p` with the button down.
pub fn to(app: &mut SolveApp, proj: &Proj, p: Pos2) {
    let Some(mut g) = app.viewport.drag_extrude.gesture.clone() else { return };
    if !g.started {
        if app.dialog.is_some() || !pulls(proj, &g, p) {
            return;
        }
        crate::viewport::select(app, Some(g.sel.clone()), false, false);
        app.start("solid.press_pull");
        if !matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Extrude { .. })) {
            app.viewport.drag_extrude.gesture = None;
            return;
        }
        g = Gesture { started: true, x0: p.x, ..g };
    }
    g.at = p;
    let scale = step_scale(&app.session.doc);
    let chosen = g.steps[step_index(&g.steps, g.step0, p.x - g.x0)] * scale;
    let zoom = g.steps[g.step0] * scale;
    let Some(v) = crate::canvas::along(proj, p, g.base, g.normal) else {
        g.step = chosen;
        app.viewport.drag_extrude.gesture = Some(g);
        return;
    };
    let free = crate::tool_modifiers::manipulator_free();
    let travelled = v - g.grab;
    // Sideways motion walks a radix ladder, so a short move can ask for a rung coarser than the
    // pull. Quantizing with that rung rounds the pull to 0. Keep the zoom rung until the pull
    // reaches half of the coarser one.
    let step = if chosen > zoom && travelled.abs() < chosen * 0.5 { zoom } else { chosen };
    g.step = step;
    let travelled = if free { travelled } else { (travelled / g.step).round() * g.step };
    app.viewport.drag_extrude.last_step = Some(g.step);
    let step = g.step;
    app.viewport.drag_extrude.gesture = Some(g);
    let Some(Kind::Extrude { distance, direction, .. }) = app.dialog.as_mut().map(|d| &mut d.kind) else { return };
    // A reversed extrude measures its distance against the normal.
    let sign = if matches!(*direction, 1 | crate::dialogs::TWO_SIDES_REVERSED) { -1.0 } else { 1.0 };
    let mm = travelled * sign;
    *distance = if free {
        crate::canvas::format_len(&app.session.doc, mm)
    } else {
        crate::canvas::format_len_drag(&app.session.doc, mm, step, app.preferences.length_decimals)
    };
}

/// The button is up: the window stays open for the user to adjust and confirm.
pub fn end(app: &mut SolveApp) {
    app.viewport.drag_extrude.gesture = None;
}

/// Forget the last pull's step once the window is gone.
pub fn tick(app: &mut SolveApp) {
    if app.dialog.is_none() {
        app.viewport.drag_extrude.last_step = None;
    }
}

/// The step of the last pull, for the value box next to the distance.
pub fn step_note(app: &SolveApp) -> Option<String> {
    let step = app.viewport.drag_extrude.last_step?;
    Some(format!("Step {}", crate::length_input::shown(&app.session.doc, step)))
}

/// The ladder of steps beside the pointer while pulling: the one in use between its neighbours.
/// It sits below the pointer, clear of the distance box at the arrow tip.
pub fn show(app: &SolveApp, painter: &egui::Painter) {
    let Some(g) = app.viewport.drag_extrude.gesture.as_ref().filter(|g| g.started) else { return };
    let t = solidcraft_theme::Tokens::get();
    let scale = step_scale(&app.session.doc);
    let now = nearest_step(&g.steps, g.step / scale);
    let galley = |i: usize, current: bool| {
        let size = if current { t.font_body * 1.25 } else { t.font_body };
        let color = if current { t.accent } else { t.text_dim };
        let text = g.steps.get(i).map(|s| crate::length_input::shown(&app.session.doc, *s * scale)).unwrap_or_default();
        painter.layout_no_wrap(text, egui::FontId::proportional(size), color)
    };
    let cells: Vec<_> = (now.saturating_sub(2)..=(now + 2).min(g.steps.len().saturating_sub(1))).map(|i| (galley(i, i == now), i == now)).collect();
    let gap = 12.0;
    let width = cells.iter().map(|(g, _)| g.size().x).sum::<f32>() + gap * cells.len().saturating_sub(1) as f32;
    let height = cells.iter().map(|(g, _)| g.size().y).fold(0.0, f32::max);
    let pos = g.at + egui::vec2(18.0, 22.0);
    let rect = egui::Rect::from_min_size(pos, egui::vec2(width, height)).expand(5.0);
    painter.rect_filled(rect, 4.0, t.overlay);
    painter.rect_stroke(rect, 4.0, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    let mut x = pos.x;
    for (g, _) in cells {
        let w = g.size().x;
        let y = pos.y + (height - g.size().y) / 2.0;
        painter.galley(egui::pos2(x, y), g, t.text);
        x += w + gap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_engine::view::GridDrawContext;

    #[test]
    fn drag_steps_follow_design_units() {
        let mut session = solidcraft_engine::Session::default();
        assert_eq!(crate::length_input::unit(&session.doc), "mm");
        let ladder = GridLadder::DEFAULT;
        let steps = grid_step_ladder(ladder, step_scale(&session.doc));
        // Level -4's fine rung: base 1 mm / 10^5.
        let finest_mm = 1e-5;
        assert!((steps[0] * step_scale(&session.doc) - finest_mm).abs() < 1e-12);
        let ctx = GridDrawContext::default();
        let near = nearest_step(&steps, manipulator_snap_step(40.0, ctx) / step_scale(&session.doc));
        let far = nearest_step(&steps, manipulator_snap_step(400.0, ctx) / step_scale(&session.doc));
        assert_ne!(near, far, "zoom changes the initial ladder rung");

        session.doc_mut().units = "in".to_string();
        let scale = step_scale(&session.doc);
        let steps_in = grid_step_ladder(ladder, scale);
        assert!(!steps_in.is_empty());
        assert_ne!(
            nearest_step(&steps_in, manipulator_snap_step(40.0, ctx) / scale),
            nearest_step(&steps_in, manipulator_snap_step(400.0, ctx) / scale),
            "inch designs still change rung with zoom"
        );

        session.doc_mut().units = "cm".to_string();
        let scale_cm = step_scale(&session.doc);
        let steps_cm = grid_step_ladder(ladder, scale_cm);
        assert!((steps_cm[0] * scale_cm - 1e-5).abs() < 1e-12, "the finest rung is still 1e-5 mm");
    }

    #[test]
    fn grid_ladder_sidesteps_use_nested_spacing_not_one_two_five() {
        let ladder = GridLadder::DEFAULT;
        let steps = grid_step_ladder(ladder, 1.0);
        assert!(steps.windows(2).all(|w| {
            let ratio = w[1] / w[0];
            (ratio - 10.0).abs() < 1e-9 || (ratio - 1.0).abs() < 1e-9
        }));
        assert!(!steps.contains(&2.0));
        assert!(!steps.contains(&5.0));
    }

    #[test]
    fn sideways_moves_walk_the_step_ladder() {
        let ladder = GridLadder::DEFAULT;
        let steps = grid_step_ladder(ladder, 1.0);
        let one = nearest_step(&steps, 1.0);
        assert!((steps[one] - 1.0).abs() < 1e-9);
        let next = step_index(&steps, one, PX_PER_STEP);
        assert!(steps[next] > steps[one]);
        assert_eq!(step_index(&steps, one, -1e6), 0);
        assert_eq!(step_index(&steps, one, 1e6), steps.len() - 1);
    }
}

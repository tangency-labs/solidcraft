//! Extrude by dragging: press on a planar face (or a sketch profile) and pull. Once the pointer
//! has moved far enough upward, or along the surface's normal on screen, Extrude starts on the
//! pick; the distance follows the pointer along the normal in steps. Moving the pointer sideways
//! while pulling sets the step: to the right it grows, to the left it shrinks. The step
//! follows the design's units (0.01 mm or 0.001 in at the fine end). The initial
//! ladder position still follows camera zoom. The step and distance show beside the pointer. Letting go
//! leaves the Extrude window open to adjust and confirm with OK. A press that goes any other
//! way stays a box selection.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use egui::Pos2;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

use crate::SolveApp;
use crate::dialogs::{Kind, planar_face};
use crate::viewport::{Hit, Proj};

/// Screen distance the pointer must travel before a press counts as a pull.
const START_PX: f32 = 6.0;
/// How closely (cosine) a drag must follow the normal's screen direction to start a pull.
const ALIGNED: f32 = 0.8;
/// Screen distance the pointer travels sideways for one step of the ladder.
const PX_PER_STEP: f32 = 44.0;
/// The step ladder in design units, finest first. Inch designs use one tenth of
/// each number, starting at 0.001 in rather than 0.01 in.
const STEPS: [f64; 25] =
    [0.01, 0.02, 0.05, 0.1, 0.2, 0.3, 0.4, 0.5, 0.65, 0.7, 0.8, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0];

/// One ladder unit expressed in model millimetres. Camera zoom changes travel per pixel,
/// not the increments written to the model (#9035).
fn step_scale(doc: &solidcraft_engine::doc::Document) -> f64 {
    let unit = crate::length_input::unit(doc);
    let mm_per_unit = solidcraft_engine::doc::expr::unit_info(unit).map_or(1.0, |(_, scale)| scale);
    if matches!(unit, "in" | "inch") { mm_per_unit / 10.0 } else { mm_per_unit }
}

/// The ladder position nearest to `step`, in the ladder's units.
fn nearest_step(step: f64) -> usize {
    (0..STEPS.len()).min_by(|a, b| (STEPS[*a] / step).det_ln().abs().total_cmp(&(STEPS[*b] / step).det_ln().abs())).unwrap_or(0)
}

/// The ladder position `dx` screen points sideways from `base`, clamped to the ladder.
fn step_index(base: usize, dx: f32) -> usize {
    let moved = (dx / PX_PER_STEP).round() as i64;
    (base as i64 + moved).clamp(0, STEPS.len() as i64 - 1) as usize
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
    /// The step now, and where the pointer is, for the label.
    step: f64,
    at: Pos2,
    /// The token of the Extrude window this pull opened (`Dialog::gesture`), once started.
    window: u64,
}

#[derive(Debug, Default)]
pub struct State {
    gesture: Option<Gesture>,
    /// The step of the last pull, shown in the window until it closes.
    last_step: Option<f64>,
}

/// A new gesture token, for the window a pull or an edge drag opens.
pub(crate) fn token() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Whether the open window is the one the gesture with `token` opened.
pub(crate) fn owns(app: &SolveApp, token: u64) -> bool {
    app.dialog.as_ref().is_some_and(|d| d.gesture == Some(token))
}

/// A pull has started: the box selection stays out of it.
pub fn started(app: &SolveApp) -> bool {
    app.viewport.drag_extrude.gesture.as_ref().is_some_and(|g| g.started)
}

/// Drop a press that has not turned into a pull yet, as when an edge drag claims it.
pub fn forget(app: &mut SolveApp) {
    if !started(app) {
        app.viewport.drag_extrude.gesture = None;
    }
}

/// Note a press at `at` when it is on a planar face or a profile.
pub fn press(app: &mut SolveApp, proj: &Proj, at: Pos2) {
    app.viewport.drag_extrude.gesture = None;
    if !app.preferences.direct_interaction && !crate::creative_mode::on(app) {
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
    app.viewport.drag_extrude.gesture = Some(Gesture {
        press: at,
        sel,
        base,
        normal,
        grab,
        started: false,
        step0: nearest_step(crate::canvas::snap_step(app.cam.half_height()) / step_scale(&app.session.doc)),
        x0: at.x,
        step: 0.0,
        at,
        window: 0,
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
    // The window it opened is gone (closed, or replaced by another one): the pull is over.
    if g.started && !owns(app, g.window) {
        app.viewport.drag_extrude.gesture = None;
        return;
    }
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
        let window = token();
        if let Some(d) = app.dialog.as_mut() {
            d.gesture = Some(window);
        }
        g = Gesture { started: true, x0: p.x, window, ..g };
    }
    g.at = p;
    g.step = STEPS[step_index(g.step0, p.x - g.x0)] * step_scale(&app.session.doc);
    let Some(v) = crate::canvas::along(proj, p, g.base, g.normal) else {
        app.viewport.drag_extrude.gesture = Some(g);
        return;
    };
    let free = crate::tool_modifiers::manipulator_free();
    let travelled = v - g.grab;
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

/// The button is up: the window stays open for the user to adjust and confirm, or, in Creative
/// Mode, the release applies the pull as OK would. `release` is where the pointer was let go,
/// when it is known: a pull already under way takes it first, so the last movement counts (a
/// press let go in the same frame starts nothing).
pub fn end(app: &mut SolveApp, release: Option<(&Proj, Pos2)>) {
    if let Some((proj, p)) = release
        && started(app)
    {
        to(app, proj, p);
    }
    let Some(g) = app.viewport.drag_extrude.gesture.take().filter(|g| g.started) else { return };
    if crate::creative_mode::on(app)
        && owns(app, g.window)
        && let Some(d) = app.dialog.as_mut().filter(|d| matches!(d.kind, Kind::Extrude { .. }))
    {
        d.confirm = true;
    }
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
    let now = nearest_step(g.step / scale);
    let galley = |i: usize, current: bool| {
        let size = if current { t.font_body * 1.25 } else { t.font_body };
        let color = if current { t.accent } else { t.text_dim };
        let text = STEPS.get(i).map(|s| crate::length_input::shown(&app.session.doc, *s * scale)).unwrap_or_default();
        painter.layout_no_wrap(text, egui::FontId::proportional(size), color)
    };
    let cells: Vec<_> = (now.saturating_sub(2)..=(now + 2).min(STEPS.len() - 1)).map(|i| (galley(i, i == now), i == now)).collect();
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

    /// A pull ends with the window it opened: in Creative Mode the release applies that window,
    /// and leaves another Extrude window that replaced it waiting for OK.
    #[test]
    fn a_pull_applies_only_the_window_it_opened() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.creative_mode = true;
        h.app.run("solid.box", serde_json::json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0]})).unwrap();
        h.settle();
        let at = Vec3::new(10.0, 10.0, 10.0);
        let st = h.app.session.model.state();
        let top = st.body("Body1").unwrap().body.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.z > 0.5)).unwrap().index;
        drop(st);
        let sel = Sel::Face { body: "Body1".into(), index: top, point: at };
        for (owned, applies) in [(true, true), (false, false)] {
            h.app.dialog = None;
            h.app.session.selection = vec![sel.clone()];
            h.app.start("solid.press_pull");
            assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Extrude { .. })));
            let window = token();
            // The window is this pull's, or another one that replaced it.
            h.app.dialog.as_mut().unwrap().gesture = owned.then_some(window);
            h.app.viewport.drag_extrude.gesture = Some(Gesture {
                press: Pos2::ZERO,
                sel: sel.clone(),
                base: at,
                normal: Vec3::Z,
                grab: 0.0,
                started: true,
                step0: 0,
                x0: 0.0,
                step: 1.0,
                at: Pos2::ZERO,
                window,
            });
            end(&mut h.app, None);
            assert_eq!(h.app.dialog.as_ref().map(|d| d.confirm), Some(applies), "owned {owned}");
            assert!(!started(&h.app));
        }
    }

    #[test]
    fn drag_steps_follow_design_units() {
        let mut session = solidcraft_engine::Session::default();
        assert_eq!(crate::length_input::unit(&session.doc), "mm");
        assert!((STEPS[0] * step_scale(&session.doc) - 0.01).abs() < 1e-12);
        // The first rung still follows the viewport's zoom-dependent snap step.
        // Unit conversion affects which rung that world-space step corresponds to.
        let near = nearest_step(crate::canvas::snap_step(40.0) / step_scale(&session.doc));
        let far = nearest_step(crate::canvas::snap_step(100.0) / step_scale(&session.doc));
        assert_ne!(near, far, "zoom changes the initial ladder rung");

        assert_eq!(crate::length_input::shown(&session.doc, STEPS[0] * step_scale(&session.doc)), "0.01 mm");

        session.doc_mut().units = "in".to_string();
        let scale = step_scale(&session.doc);
        assert!((STEPS[0] * scale - 0.0254).abs() < 1e-12);
        assert_ne!(
            nearest_step(crate::canvas::snap_step(40.0) / scale),
            nearest_step(crate::canvas::snap_step(100.0) / scale),
            "inch-unit starts still change with zoom"
        );

        assert_eq!(crate::length_input::shown(&session.doc, STEPS[0] * scale), "0.001 in");
        assert!((STEPS[nearest_step(0.1)] * scale - 0.254).abs() < 1e-12);
        session.doc_mut().units = "inch".to_string();
        let long_scale = step_scale(&session.doc);
        assert!((long_scale - scale).abs() < 1e-12, "inch and in use identical ladder steps");
        assert!((STEPS[0] * long_scale - 0.0254).abs() < 1e-12);
    }

    #[test]
    fn sideways_moves_walk_the_step_ladder() {
        let one = nearest_step(1.0);
        assert_eq!(STEPS[one], 1.0);
        assert_eq!(STEPS[step_index(one, PX_PER_STEP)], 2.0);
        assert_eq!(STEPS[step_index(one, -PX_PER_STEP)], 0.8);
        assert_eq!(STEPS[step_index(one, -8.0 * PX_PER_STEP)], 0.1);
        assert_eq!(step_index(one, -1e6), 0);
        assert_eq!(step_index(one, 1e6), STEPS.len() - 1);
    }
}

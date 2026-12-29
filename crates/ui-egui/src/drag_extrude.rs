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

use crate::dialogs::{Kind, planar_face};
use crate::viewport::{Hit, Proj};
use crate::{SolveApp, extrude_fields as fields, extrude_session as session};
use solidcraft_manipulation::{ResolveError, Resolver, Sample, Snap};
use solidcraft_ui_intent::{
    InstanceEpoch, NodeId, NodeKind,
    manipulation::{Candidate, Capture, Edit, ManipulationSet},
};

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
    view: u64,
    press: Pos2,
    sel: Sel,
    /// A point on the surface where it was pressed, and its unit normal.
    base: Vec3,
    normal: Vec3,
    /// Hold the camera that admitted the press, even before crossing the threshold.
    projection: Proj,
    /// Extrude has started (the window is open and follows the pointer).
    started: bool,
    /// The step at the start (a ladder position) and the pointer's x there: sideways moves
    /// from it change the step.
    step0: usize,
    x0: f32,
    /// The step now, and where the pointer is, for the label.
    step: f64,
    at: Pos2,
}

#[derive(Default)]
pub struct State {
    gesture: Option<Gesture>,
    pull: Option<Pull>,
    pub(crate) controls: Option<crate::canvas::extrude::Controls>,
    pub(crate) draft_face: Option<crate::canvas::extrude::DraftFace>,
    pub(crate) draft_wall: Option<crate::canvas::extrude::DraftWall>,
    /// Surface Extrude has no smart-distance state to cache its profile limits.
    pub(crate) surface_radii: Option<(Vec<cad_values::Region2>, (f64, f64))>,
    /// The step of the last pull, shown in the window until it closes.
    last_step: Option<f64>,
}

/// A pull has started: the box selection stays out of it.
pub fn started(app: &SolveApp) -> bool {
    app.viewport.drag_extrude.gesture.as_ref().is_some_and(|g| g.started)
}

fn view(app: &SolveApp) -> u64 {
    app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id)
}

/// Unfocused tiles see neutral input before the focused tile sees Up.
/// Only the capturing view can settle its pull on an ordinary release.
pub(crate) fn release(app: &mut SolveApp, released: bool) {
    if let Some(g) = &app.viewport.drag_extrude.gesture {
        if g.view == view(app) {
            end(app, released);
        } else if app.docs.views.get(g.view).is_none() {
            end(app, false);
        }
    }
}

/// Note a press at `at` when it is on a planar face or a profile.
pub fn press(app: &mut SolveApp, proj: &Proj, at: Pos2) {
    end(app, false);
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
    let Some(_) = crate::canvas::along(proj, at, base, normal) else { return };
    app.viewport.drag_extrude.gesture = Some(Gesture {
        view: view(app),
        press: at,
        sel,
        base,
        normal,
        projection: *proj,
        started: false,
        step0: nearest_step(crate::canvas::snap_step(app.cam.half_height()) / step_scale(&app.session.doc)),
        x0: at.x,
        step: 0.0,
        at,
    });
}

/// Whether the move from the press to `p` is a pull: upward, or along the normal on screen.
fn pulls(g: &Gesture, p: Pos2) -> bool {
    let proj = &g.projection;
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
pub fn to(app: &mut SolveApp, p: Pos2) {
    let Some(mut g) = app.viewport.drag_extrude.gesture.as_ref().filter(|g| g.view == view(app)).cloned() else { return };
    if !g.started {
        if app.dialog.is_some() || !pulls(&g, p) {
            return;
        }
        crate::viewport::select(app, Some(g.sel.clone()), false, false);
        app.start("solid.press_pull");
        if !matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Extrude { .. })) {
            app.viewport.drag_extrude.gesture = None;
            return;
        }
        let Ok(pull) = Pull::begin(app, &g) else {
            session::cancel(app);
            app.viewport.drag_extrude.gesture = None;
            return;
        };
        app.viewport.drag_extrude.pull = Some(pull);
        g = Gesture { started: true, x0: p.x, ..g };
    }
    g.at = p;
    let rung = STEPS[step_index(g.step0, p.x - g.x0)] * step_scale(&app.session.doc);
    let step = (!crate::tool_modifiers::manipulator_free()).then_some(rung);
    let Some(mut pull) = app.viewport.drag_extrude.pull.take() else { return };
    match pull.update(app, g.projection, p, step) {
        Ok(true) => {
            g.step = rung;
            app.viewport.drag_extrude.last_step = Some(rung);
        }
        Ok(false) => {
            if pull.sequence == 0 {
                g.step = rung;
            }
        }
        Err(_) => {
            session::cancel(app);
            app.viewport.drag_extrude.gesture = None;
            return;
        }
    }
    app.viewport.drag_extrude.gesture = Some(g);
    app.viewport.drag_extrude.pull = Some(pull);
}

// A press on a face isn't a grip. Start the same transaction with a
// zero-based span only after the viewport has classified it as a pull.
struct Pull {
    instance: InstanceEpoch,
    canvas: NodeId,
    capture: Capture,
    resolver: Resolver,
    sequence: u64,
    last: Candidate,
    step: Option<f64>,
}

fn ray(proj: Proj, at: Pos2) -> Sample {
    let (o, d) = proj.ray(at);
    Sample::Ray { origin: [o.x, o.y, o.z], direction: [d.x, d.y, d.z] }
}

impl Pull {
    fn begin(app: &mut SolveApp, g: &Gesture) -> Result<Self, String> {
        let d = app.dialog.as_ref().ok_or("missing extrude")?;
        let Kind::Extrude { direction, .. } = &d.kind else { return Err("missing extrude".into()) };
        if fields::Slot::Distance.source(d).is_none() {
            return Err("direct pull needs an editable distance".into());
        }
        let n = if matches!(*direction, 1 | crate::dialogs::TWO_SIDES_REVERSED) { -g.normal } else { g.normal };
        let revision = session::revision(app);
        let datum = fields::datum([g.base.x, g.base.y, g.base.z])?;
        let node = fields::direct(revision, datum, [n.x, n.y, n.z])?;
        let NodeKind::Canvas { data, fallback, .. } = &node.kind else { return Err("missing pull canvas".into()) };
        let set = ManipulationSet::decode_canvas(&node.id, data, fallback)?;
        let operation = fields::Slot::Distance.operation()?;
        let last = Candidate::Span(0.);
        let resolver = Resolver::begin(&set, &operation, last.clone(), ray(g.projection, g.press)).map_err(|e| e.to_string())?;
        let instance = session::open(app, &node)?;
        let capture = Capture { id: instance.instance, revision };
        let pull = Self { instance, canvas: node.id, capture, resolver, sequence: 0, last, step: None };
        pull.send(app, Edit::Begin { operation, capture })?;
        Ok(pull)
    }

    fn send(&self, app: &mut SolveApp, edit: Edit) -> Result<(), String> {
        if session::instance(app).as_ref() != Some(&self.instance) {
            return Err("pull expired".into());
        }
        session::sink(app).post(edit.intent(self.instance.clone(), self.canvas.clone())?).map_err(|e| e.to_string())?;
        session::flush(app, self.step)
    }

    fn update(&mut self, app: &mut SolveApp, projection: Proj, p: Pos2, step: Option<f64>) -> Result<bool, String> {
        let value = match self.resolver.resolve(ray(projection, p), step.map_or(Snap::Free, Snap::Step)) {
            Ok(value) => value,
            Err(ResolveError::Unavailable) => {
                // Check the target even when the ray has no point in front of the camera.
                session::flush(app, self.step)?;
                return Ok(false);
            }
            Err(error) => return Err(error.to_string()),
        };
        self.sequence = self.sequence.checked_add(1).ok_or("pull sequence overflow")?;
        self.step = step;
        self.last = value.clone();
        self.send(app, Edit::Update { capture: self.capture, sequence: self.sequence, value })?;
        Ok(true)
    }
}

/// Release settles just the input. Only OK applies the feature.
pub fn end(app: &mut SolveApp, released: bool) {
    app.viewport.drag_extrude.gesture = None;
    let Some(pull) = app.viewport.drag_extrude.pull.take() else { return };
    let edit = match pull.sequence.checked_add(1) {
        Some(sequence) if released && pull.sequence != 0 => Edit::Commit { capture: pull.capture, sequence, value: pull.last.clone() },
        _ => Edit::Cancel { capture: pull.capture },
    };
    if pull.send(app, edit).is_err() {
        session::cancel(app);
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
    let Some(g) = app.viewport.drag_extrude.gesture.as_ref().filter(|g| g.started && g.view == view(app)) else { return };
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

    #[test]
    fn direct_pull_crosses_the_threshold_once_and_measures_from_the_press() {
        check_direct_pull(false);
    }

    #[test]
    fn direct_pull_perspective_keeps_the_last_value_across_the_vanishing_point() {
        check_direct_pull(true);
    }

    fn check_direct_pull(perspective: bool) {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", serde_json::json!({"plane":"XY","name":"Base"})).unwrap();
        h.app.run("sketch.rectangle.two_point", serde_json::json!({"p0":[0,0],"p1":[10,10]})).unwrap();
        h.app.run("sketch.finish", serde_json::json!({})).unwrap();
        h.frames(4);
        let sketch = h.app.session.doc.find_feature("Base").unwrap().id;
        let base = Vec3::new(5., 5., 0.);
        let mut camera = h.app.cam.looking_from(Vec3::new(0., -1., if perspective { 3. } else { 1. }));
        if perspective {
            camera.target = base;
        }
        camera.distance = if perspective { 45. } else { 100. };
        camera.fov = if perspective { 1.4 } else { 0. };
        h.app.cam = camera;
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let at = proj.to_screen(base).unwrap();
        let normal = Vec3::new(0., 0., 1.);
        let invalid = perspective.then(|| {
            let (eye, _) = proj.ray(at);
            let vanishing = proj.to_screen(eye - normal * 100.).unwrap();
            vanishing + (vanishing - at)
        });
        h.app.viewport.drag_extrude.gesture = Some(Gesture {
            view: view(&h.app),
            press: at,
            sel: Sel::Profile { sketch, index: 0 },
            base,
            normal,
            projection: proj,
            started: false,
            step0: nearest_step(1.),
            x0: at.x,
            step: 0.,
            at,
        });
        let depth = h.app.session.undo.len();
        let press = h.app.viewport.drag_extrude.gesture.clone().unwrap();
        to(&mut h.app, at - egui::vec2(0., START_PX - 1.));
        assert!(h.app.dialog.is_none());
        // The live camera now looks down the normal. A downward move
        // qualifies only in the frame that saw the press.
        h.app.cam = camera.looking_from(Vec3::Z);
        let below = proj.to_screen(base - normal * 12.).unwrap();
        assert!(below.y > at.y);
        to(&mut h.app, below);
        assert!(started(&h.app));
        assert_eq!(fields::Slot::Distance.value(h.app.dialog.as_ref().unwrap(), &h.app).unwrap(), -12.);
        // A ray parallel to the axis has no location, but the next
        // resolvable sample must continue this very same pull.
        let parallel = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        h.app.viewport.drag_extrude.gesture.as_mut().unwrap().projection = parallel;
        let sequence = h.app.viewport.drag_extrude.pull.as_ref().unwrap().sequence;
        to(&mut h.app, below);
        assert!(started(&h.app));
        assert_eq!(h.app.viewport.drag_extrude.pull.as_ref().unwrap().sequence, sequence);
        assert_eq!(fields::Slot::Distance.value(h.app.dialog.as_ref().unwrap(), &h.app).unwrap(), -12.);
        h.app.viewport.drag_extrude.gesture.as_mut().unwrap().projection = proj;
        for mm in [12., 18.] {
            to(&mut h.app, proj.to_screen(base + normal * mm).unwrap());
            assert!(started(&h.app));
            let d = h.app.dialog.as_ref().unwrap();
            assert!(!session::can_apply(&h.app, d));
            assert_eq!(fields::Slot::Distance.value(d, &h.app).unwrap(), mm);
            if let Some(invalid) = invalid {
                let live = session::preview(&h.app).unwrap().clone();
                to(&mut h.app, invalid);
                assert!(started(&h.app));
                let d = h.app.dialog.as_ref().unwrap();
                assert_eq!(fields::Slot::Distance.value(d, &h.app).unwrap(), mm);
                assert_eq!(session::preview(&h.app), Some(&live));
            }
        }
        let owner = view(&h.app);
        h.app.viewport.compass_view = Some(owner.wrapping_add(1));
        to(&mut h.app, below);
        release(&mut h.app, false);
        assert!(started(&h.app));
        assert_eq!(fields::Slot::Distance.value(h.app.dialog.as_ref().unwrap(), &h.app).unwrap(), 18.);
        h.app.viewport.compass_view = Some(owner);
        release(&mut h.app, true);
        assert!(!started(&h.app));
        let d = h.app.dialog.as_ref().unwrap();
        assert!(session::can_apply(&h.app, d));
        assert_eq!(fields::Slot::Distance.value(d, &h.app).unwrap(), 18.);
        assert_eq!(h.app.session.undo.len(), depth);
        let Kind::Extrude { all, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!() };
        *all = true;
        assert!(Pull::begin(&mut h.app, &press).is_err());
        let d = h.app.dialog.as_mut().unwrap();
        let Kind::Extrude { all, .. } = &mut d.kind else { panic!() };
        *all = false;
        d.extra.insert("to_next".into(), serde_json::json!(true));
        assert!(Pull::begin(&mut h.app, &press).is_err());
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.remove("to_next");
        crate::dialogs::set_to_object(&mut d.inputs, &mut d.active, true);
        assert!(Pull::begin(&mut h.app, &press).is_err());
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

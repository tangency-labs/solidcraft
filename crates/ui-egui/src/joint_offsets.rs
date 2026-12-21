//! A picked joint's offsets and angle edited in the view (#27919 follow-up). While exactly one
//! joint is picked, the view draws a handle for each: Offset X and Offset Y across the face side
//! A was picked on, Offset Z along the joint's axis from there, and the Angle as an arc about the
//! axis. Each handle sits at the end of its dimension, with the value beside it.
//!
//! Dragging a handle moves the value along its axis or round its arc, snapped to the dimension
//! steps (Preferences › Sketch), or free with Alt; letting go changes the joint as Edit Joint does
//! (`joint.edit`), one undo step. A click on a handle or its value opens a box there that takes a
//! number, a unit, an expression or a parameter name; Enter changes the joint, Escape leaves it
//! as it was.

use std::cell::RefCell;
use std::f64::consts::PI;

use cad_geom::det::DetMath;
use cad_values::Vec3;
use egui::{Align2, CursorIcon, Painter, Pos2, Stroke, vec2};
use serde_json::json;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::ui_kit::{Container, Surface};
use crate::viewport::Proj;

/// How near the pointer must be to a handle or a value to take it (screen points).
const GRAB_PX: f32 = 9.0;
/// The least a handle stands off where its offset starts, so a zero offset still has one to grab
/// (screen points).
const STUB_PX: f32 = 34.0;
/// The angle arc's radius (screen points, on the face).
const ARC_PX: f32 = 58.0;
/// How far a handle keeps from the joint's symbol (screen points): past a badge's rim.
const CLEAR_PX: f32 = 26.0;
/// The arrowhead at a dimension's moving end, which is the handle: the shared dimension arrow
/// (`icons::markers::dimension_arrow`), this long (screen points).
const ARROW_PX: f32 = 9.0;

/// One of a joint's offsets, or its angle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    X,
    Y,
    Z,
    Angle,
}

impl Axis {
    /// `joint.edit`'s parameter for this value.
    fn key(self) -> &'static str {
        match self {
            Axis::X => "offset_x",
            Axis::Y => "offset_y",
            Axis::Z => "offset",
            Axis::Angle => "angle",
        }
    }

    fn letter(self) -> &'static str {
        match self {
            Axis::X => "X",
            Axis::Y => "Y",
            Axis::Z => "Z",
            Axis::Angle => "∠",
        }
    }
}

/// A handle as drawn. An offset starts at `base` and runs `value` mm along `u` (unit length); the
/// angle turns `value` radians about `n` at `base`, from `u` toward `w`.
#[derive(Clone, Debug)]
struct Handle {
    axis: Axis,
    base: Vec3,
    u: Vec3,
    w: Vec3,
    n: Vec3,
    value: f64,
    /// The dimension as drawn (a segment, or the arc's points), and the stub out to a handle that
    /// stands off a short offset.
    line: Vec<Pos2>,
    stub: Option<[Pos2; 2]>,
    /// The tip of the arrow that is the handle, and which way it points on screen (out along the
    /// offset, or along the arc).
    at: Pos2,
    toward: egui::Vec2,
    /// Where its value is written.
    label: Pos2,
}

#[derive(Clone, Debug)]
struct Drag {
    joint: u64,
    axis: Axis,
    base: Vec3,
    u: Vec3,
    w: Vec3,
    n: Vec3,
    start: f64,
    /// Where the pointer took the handle: along the axis from `base` (mm), or round the arc (radians).
    press: f64,
    step: f64,
    live: f64,
    /// `live` was dragged free of the step (Alt): the joint takes it at full precision.
    free: bool,
    /// The view the drag started in (`ViewportState::tile`; None: the one viewport). Only that
    /// view moves it and ends it: another view drawn first in the release frame would map the
    /// release point through its own projection.
    view: Option<u64>,
}

/// The box a click opened to type a value in.
#[derive(Clone, Debug)]
struct Edit {
    joint: u64,
    axis: Axis,
    text: String,
    at: Pos2,
    focused: bool,
}

thread_local! {
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
    static EDIT: RefCell<Option<Edit>> = const { RefCell::new(None) };
}

fn unit(v: Vec3) -> Option<Vec3> {
    cad_geom::vector::unit(v.into()).map(Vec3::from)
}

/// Where along the line through `base` in direction `dir` the pointer ray `(o, d)` passes
/// nearest, as the distance from `base`. `None` when the ray runs along the line.
fn along(o: Vec3, d: Vec3, base: Vec3, dir: Vec3) -> Option<f64> {
    cad_geom::view_handle::ray_line_param(o.into(), d.into(), base.into(), dir.into())
}

/// The turn about `n` at `base` where the pointer ray `(o, d)` meets the plane square to `n`,
/// from `u` toward `w`. `None` when the ray runs along the plane.
fn turn(o: Vec3, d: Vec3, base: Vec3, u: Vec3, w: Vec3, n: Vec3) -> Option<f64> {
    cad_geom::view_handle::ray_turn(o.into(), d.into(), base.into(), u.into(), w.into(), n.into())
}

/// The distance between two screen points.
fn apart(a: Pos2, b: Pos2) -> f32 {
    cad_geom::view_handle::screen_distance(a.into(), b.into())
}

/// `v` made length 1 on screen.
fn screen_unit(v: egui::Vec2) -> egui::Vec2 {
    cad_geom::view_handle::screen_unit(v.into()).into()
}

/// `a` brought into (-π, π].
fn wrapped(a: f64) -> f64 {
    let r = (a + PI).rem_euclid(2.0 * PI) - PI;
    if r <= -PI { r + 2.0 * PI } else { r }
}

/// The joint whose values get handles: the only one picked, with no dialog, tool or sketch open.
fn target(app: &SolveApp) -> Option<u64> {
    if app.dialog.is_some() || app.tool.is_some() || app.session.active_sketch.is_some() {
        return None;
    }
    let [id] = app.tree.picked_joints.as_slice() else { return None };
    app.session.doc.assembly.joints.iter().any(|j| j.id == *id && !j.suppressed).then_some(*id)
}

/// The picked joint's handles, with a dragged one where the drag has it.
fn handles(app: &SolveApp, proj: &Proj) -> Option<(u64, Vec<Handle>)> {
    let id = target(app)?;
    let j = app.session.doc.assembly.joints.iter().find(|j| j.id == id)?;
    let frames = crate::dialogs_assembly::joint_frames_world(&app.session);
    let (_, m) = frames.iter().find(|(f, _)| *f == id)?;
    let at = |x: f64, y: f64, z: f64| solidcraft_engine::doc::apply_point(m, Vec3::new(x, y, z));
    let o = at(0.0, 0.0, 0.0);
    let (ex, ey, ez) = (unit(at(1.0, 0.0, 0.0) - o)?, unit(at(0.0, 1.0, 0.0) - o)?, unit(at(0.0, 0.0, 1.0) - o)?);
    let live = DRAG.with(|d| d.borrow().as_ref().filter(|d| d.joint == id).map(|d| (d.axis, d.live)));
    let value = |axis: Axis, stored: f64| live.filter(|(a, _)| *a == axis).map_or(stored, |(_, v)| v);
    let (ox, oy, oz) = (value(Axis::X, j.offset_xy[0]), value(Axis::Y, j.offset_xy[1]), value(Axis::Z, j.offset));
    let angle = value(Axis::Angle, j.angle);
    // The frame is drawn with the offsets the joint has; its face point is where X starts.
    let face = o - ex * j.offset_xy[0] - ey * j.offset_xy[1];
    let centre = face + ex * ox + ey * oy;
    // Where the joint's symbol is drawn (the frame's origin).
    let glyph = proj.to_screen(o)?;
    // How many screen points one mm along `dir` spans at `p`.
    let per_mm = |p: Vec3, dir: Vec3| -> Option<f32> {
        let s = proj.to_screen(p)?;
        proj.to_screen(p + dir).map(|q| apart(q, s)).filter(|v| v.is_finite() && *v > 1e-4)
    };
    let label_by = |from: Pos2, to: Pos2| {
        let side = screen_unit(to - from);
        to + side * 16.0 + vec2(-side.y, side.x) * 8.0
    };
    // Only the values someone set get a handle: an offset that isn't 0, or one typed as an
    // expression; an angle that is neither 0° nor a half turn (a joint made on two faces gets
    // one of those by itself, 180° for faces that meet), or one typed as an expression. A plain
    // number typed is kept as the value alone, so the value is what tells. The one being dragged
    // always stays.
    let dragged = live.map(|(a, _)| a);
    let set = |axis: Axis, value: f64, expr: &Option<String>| {
        let own = if axis == Axis::Angle {
            let a = wrapped(value).abs();
            a > 1e-6 && (a - PI).abs() > 1e-6
        } else {
            value.abs() > 1e-9
        };
        dragged == Some(axis) || expr.is_some() || own
    };
    let offset_handle = |axis: Axis, base: Vec3, dir: Vec3, value: f64| -> Option<Handle> {
        let step = per_mm(base, dir)?;
        let start = proj.to_screen(base)?;
        let end = proj.to_screen(base + dir * value)?;
        // A handle never sits closer to the start than STUB_PX, so a zero offset still has one.
        let sign = if value < 0.0 { -1.0 } else { 1.0 };
        let (mut handle_at, mut stub) = if apart(start, end) >= STUB_PX {
            (end, None)
        } else {
            let p = proj.to_screen(base + dir * (sign * f64::from(STUB_PX / step)))?;
            (p, Some([end, p]))
        };
        // Nor on the joint's symbol, which sits where the offsets X and Y end: it stands off
        // along its own axis, so the symbol and the handle each keep their click.
        // The handle's arrow points out along the offset, the way the value grows.
        let toward = screen_unit(proj.to_screen(base + dir)? - start) * sign as f32;
        if apart(handle_at, glyph) < CLEAR_PX {
            handle_at = glyph + toward * CLEAR_PX;
            stub = Some([end, handle_at]);
        }
        let label = label_by(start, handle_at);
        Some(Handle { axis, base, u: dir, w: dir, n: dir, value, line: vec![start, end], stub, at: handle_at, toward, label })
    };
    let mut out = Vec::new();
    for (axis, base, dir, value, expr) in
        [(Axis::X, face, ex, ox, &j.exprs.offset_x), (Axis::Y, face + ex * ox, ey, oy, &j.exprs.offset_y), (Axis::Z, centre, ez, oz, &j.exprs.offset)]
    {
        if !set(axis, value, expr) {
            continue;
        }
        // An offset whose axis points along the view can't be drawn or dragged here: it alone
        // gets no handle, the others keep theirs.
        if let Some(h) = offset_handle(axis, base, dir, value) {
            out.push(h);
        }
    }
    // The angle: an arc on the face about the axis, from the frame's x toward its y.
    if !set(Axis::Angle, angle, &j.exprs.angle) {
        return Some((id, out));
    }
    // Its radius from whichever of the frame's x and y shows on screen; seen edge-on (both
    // along the view) the arc can't be drawn, and the offsets keep their handles.
    let Some(spans) = [per_mm(centre, ex), per_mm(centre, ey)].into_iter().flatten().reduce(f32::max) else {
        return Some((id, out));
    };
    let r = f64::from(ARC_PX / spans);
    let arc_at = |a: f64| centre + (ex * a.det_cos() + ey * a.det_sin()) * r;
    let steps = ((angle.abs() / (PI / 32.0)).ceil() as usize).clamp(1, 64);
    let mut line = Vec::with_capacity(steps + 2);
    line.push(proj.to_screen(centre)?);
    for k in 0..=steps {
        line.push(proj.to_screen(arc_at(angle * k as f64 / steps as f64))?);
    }
    let handle_at = proj.to_screen(arc_at(angle))?;
    // The arrow points along the arc where it ends, the way the angle grows.
    let sign = if angle < 0.0 { -1.0 } else { 1.0 };
    let toward = screen_unit(handle_at - proj.to_screen(arc_at(angle - sign * 0.05))?);
    let label = label_by(proj.to_screen(centre)?, handle_at);
    out.push(Handle { axis: Axis::Angle, base: centre, u: ex, w: ey, n: ez, value: angle, line, stub: None, at: handle_at, toward, label });
    Some((id, out))
}

/// The middle of a handle's arrow: where it is grabbed.
fn grip(h: &Handle) -> Pos2 {
    h.at - h.toward * (ARROW_PX * 0.5)
}

fn hit(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<Handle> {
    let (_, hs) = handles(app, proj)?;
    hs.into_iter()
        .filter(|h| apart(grip(h), pos) <= GRAB_PX || apart(h.at, pos) <= GRAB_PX || apart(h.label, pos) <= GRAB_PX * 2.0)
        .min_by(|a, b| apart(grip(a), pos).total_cmp(&apart(grip(b), pos)))
}

/// Where the pointer ray is for handle `h`: along its axis, or round its arc.
fn place(h_axis: Axis, base: Vec3, u: Vec3, w: Vec3, n: Vec3, o: Vec3, d: Vec3) -> Option<f64> {
    if h_axis == Axis::Angle { turn(o, d, base, u, w, n) } else { along(o, d, base, u) }
}

/// A drag starting on a handle (true: the handles took it).
pub(crate) fn drag_start(app: &SolveApp, proj: &Proj, press: Pos2) -> bool {
    let Some(h) = hit(app, proj, press) else { return false };
    let Some(joint) = target(app) else { return false };
    let (o, d) = proj.ray(press);
    let Some(t) = place(h.axis, h.base, h.u, h.w, h.n, o, d) else { return false };
    let step = if h.axis == Axis::Angle { app.preferences.dimension_step_deg.to_radians() } else { app.preferences.dimension_step_mm };
    EDIT.with(|e| *e.borrow_mut() = None);
    DRAG.with(|d| {
        *d.borrow_mut() = Some(Drag {
            joint,
            axis: h.axis,
            base: h.base,
            u: h.u,
            w: h.w,
            n: h.n,
            start: h.value,
            press: t,
            step,
            live: h.value,
            free: false,
            view: app.viewport.tile,
        })
    });
    true
}

pub(crate) fn dragging() -> bool {
    DRAG.with(|d| d.borrow().is_some())
}

/// A drag under way that started in the view `view` (`ViewportState::tile`): only that view moves
/// and ends it.
pub(crate) fn dragging_in(view: Option<u64>) -> bool {
    DRAG.with(|d| d.borrow().as_ref().is_some_and(|d| d.view == view))
}

/// `value` on the dimension step, or as it is when `free` or the step is not a step.
fn snapped(value: f64, step: f64, free: bool) -> f64 {
    if free || !step.is_finite() || step <= 0.0 { value } else { (value / step).round() * step }
}

/// Follow the pointer along the handle's axis or round its arc (shown at once; kept when the
/// drag ends). Alt drags free of the dimension step.
pub(crate) fn drag_to(proj: &Proj, pos: Pos2, free: bool) {
    DRAG.with(|d| {
        let mut d = d.borrow_mut();
        let Some(d) = d.as_mut() else { return };
        let (o, dir) = proj.ray(pos);
        if let Some(t) = place(d.axis, d.base, d.u, d.w, d.n, o, dir) {
            let moved = if d.axis == Axis::Angle { wrapped(t - d.press) } else { t - d.press };
            let v = snapped(d.start + moved, d.step, free);
            if v.is_finite() {
                d.live = v;
                d.free = free;
            }
        }
    });
}

/// An angle in degrees, as a field takes it: "30 deg".
fn degrees(radians: f64, decimals: u8) -> String {
    let text = format!("{:.*}", usize::from(decimals.min(8)), radians.to_degrees());
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    format!("{} deg", if text == "-0" { "0" } else { text })
}

/// The text `joint.edit` is sent for a dragged value. A free (Alt) length keeps full precision
/// (`length_input::model`), so the joint takes exactly what the drag showed.
fn dragged_text(app: &SolveApp, axis: Axis, value: f64, step: f64, free: bool) -> String {
    if axis == Axis::Angle {
        degrees(value, app.preferences.angle_decimals.max(3))
    } else if free {
        crate::length_input::model(&app.session.doc, value)
    } else {
        crate::length_input::model_drag(&app.session.doc, value, step, app.preferences.length_decimals)
    }
}

/// The drag is over: the joint takes the dragged value, as one undo step.
pub(crate) fn drag_end(app: &mut SolveApp) {
    let Some(d) = DRAG.with(|d| d.borrow_mut().take()) else { return };
    if d.live != d.start {
        let text = dragged_text(app, d.axis, d.live, d.step, d.free);
        let _ = app.run("joint.edit", json!({"joint": d.joint, d.axis.key(): text}));
    }
}

/// A drag given up (the pick or the mode changed under it): the value stays as it was.
pub(crate) fn cancel() {
    DRAG.with(|d| *d.borrow_mut() = None);
}

/// A click on a handle or its value opens the box to type the value in (true: it took the click).
pub(crate) fn click(app: &SolveApp, proj: &Proj, pos: Pos2) -> bool {
    let Some(h) = hit(app, proj, pos) else { return false };
    let Some(joint) = target(app) else { return false };
    let text = stored_text(app, joint, h.axis).unwrap_or_else(|| {
        if h.axis == Axis::Angle {
            degrees(h.value, app.preferences.angle_decimals.max(3))
        } else {
            crate::length_input::model(&app.session.doc, h.value)
        }
    });
    EDIT.with(|e| *e.borrow_mut() = Some(Edit { joint, axis: h.axis, text, at: h.label, focused: false }));
    true
}

/// The value as it was typed (an expression or a parameter), when it was.
fn stored_text(app: &SolveApp, joint: u64, axis: Axis) -> Option<String> {
    let j = app.session.doc.assembly.joints.iter().find(|j| j.id == joint)?;
    match axis {
        Axis::X => j.exprs.offset_x.clone(),
        Axis::Y => j.exprs.offset_y.clone(),
        Axis::Z => j.exprs.offset.clone(),
        Axis::Angle => j.exprs.angle.clone(),
    }
}

/// What a typed value is sent as: a bare number is millimetres for an offset, degrees for the angle.
fn typed_text(app: &SolveApp, axis: Axis, text: &str) -> String {
    let text = text.trim();
    if axis == Axis::Angle {
        if text.replace(',', ".").parse::<f64>().is_ok() { format!("{text} deg") } else { text.to_string() }
    } else {
        crate::length_input::stored(&app.session.doc, text)
    }
}

/// Is the box to type a value in open?
#[cfg(test)]
fn editing() -> bool {
    EDIT.with(|e| e.borrow().is_some())
}

/// The handles, the dimensions and values, and the box a click opened.
pub(crate) fn show(app: &mut SolveApp, ui: &egui::Ui, painter: &Painter, proj: &Proj, hover: Option<Pos2>) {
    let Some((joint, hs)) = handles(app, proj) else {
        cancel();
        EDIT.with(|e| *e.borrow_mut() = None);
        return;
    };
    let tk = Tokens::get();
    let drag = DRAG.with(|d| d.borrow().as_ref().map(|d| d.axis));
    let under = hover.and_then(|p| hit(app, proj, p)).map(|h| h.axis);
    let doc = &app.session.doc;
    for h in &hs {
        let lit = drag == Some(h.axis) || (drag.is_none() && under == Some(h.axis));
        // Drawn as every dimension over the model is (`feature_dims`, `browser::sketch_dims`): the
        // sketch dimensions' colour (the theme's, or the one Preferences sets), the accent while
        // hovered or dragged, thin lines, the shared arrow and value box; no rim.
        let colour = if lit { tk.accent } else { crate::prefs::dimension_colour(&app.preferences, false) };
        // The dimension: its line out to the handle (an offset's from where it starts, the
        // angle's arc after the spoke from the axis) and the arrowhead at the moving end, which
        // is the handle.
        let mut run = h.line.clone();
        if let Some([a, b]) = h.stub.filter(|[a, b]| apart(*a, *b) > 0.5) {
            if run.last().is_some_and(|l| apart(*l, a) < 0.5) {
                run.push(b);
            } else {
                painter.line_segment([a, b], Stroke::new(crate::dim_view::MODEL_LINE_PX, colour));
            }
        }
        if run.len() >= 2 && run.windows(2).any(|w| apart(w[0], w[1]) > 0.5) {
            painter.add(egui::Shape::line(run, Stroke::new(crate::dim_view::MODEL_LINE_PX, colour)));
        }
        crate::icons::markers::dimension_arrow(painter, h.at, h.at - h.toward * ARROW_PX, colour);
        let value = if h.axis == Axis::Angle { degrees(h.value, app.preferences.angle_decimals) } else { crate::length_input::shown(doc, h.value) };
        let galley = painter.layout_no_wrap(format!("{} {value}", h.axis.letter()), crate::dim_view::model_value_font(app), colour);
        let rect = Align2::LEFT_CENTER.anchor_size(h.label, crate::dim_view::model_value_size(&galley));
        crate::dim_view::paint_model_value(painter, rect, galley, colour, 1.0);
        crate::scenario::publish_handle(&format!("joint_offset_{}", h.axis.key()), grip(h));
    }
    if drag.or(under).is_some() {
        ui.ctx().set_cursor_icon(if drag.is_some() { CursorIcon::Grabbing } else { CursorIcon::Grab });
    }
    edit_box(app, ui, joint);
}

/// A filled arrowhead `len` long with its tip at `tip`, pointing along `dir` (screen points).
/// The box a click opened: Enter changes the joint, Escape or a click elsewhere closes it.
fn edit_box(app: &mut SolveApp, ui: &egui::Ui, joint: u64) {
    let Some(mut edit) = EDIT.with(|e| e.borrow().clone()) else { return };
    if edit.joint != joint {
        EDIT.with(|e| *e.borrow_mut() = None);
        return;
    }
    let mut apply = false;
    let mut close = false;
    let area = Container::new(ui.ctx(), Surface::Canvas).area(egui::Id::unique("joint_offset_edit"));
    area.fixed_pos(edit.at).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
        Container::popup_frame(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(edit.axis.letter());
                let height = ui.spacing().interact_size.y;
                let r = ui.allocate_ui(vec2(110.0, height), |ui| crate::ui_kit::text_field_reserving(ui, &mut edit.text, "", 0.0).1).inner;
                crate::scenario::publish_handle("joint_offset_edit", r.rect.center());
                if !edit.focused {
                    r.request_focus();
                    edit.focused = true;
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close = true;
                } else if r.lost_focus() {
                    // Enter applies; focus going elsewhere (a click outside) leaves the joint as it was.
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        apply = true;
                    }
                    close = true;
                }
            });
        });
    });
    if close {
        app.esc_handled = true;
        EDIT.with(|e| *e.borrow_mut() = None);
    } else {
        EDIT.with(|e| *e.borrow_mut() = Some(edit.clone()));
    }
    if apply {
        let text = typed_text(app, edit.axis, &edit.text);
        if let Err(e) = app.run("joint.edit", json!({"joint": edit.joint, edit.axis.key(): text})) {
            app.set_status(e.to_string(), true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_snaps_to_the_step_unless_free() {
        assert_eq!(snapped(12.34, 1.0, false), 12.0);
        assert_eq!(snapped(12.34, 0.5, false), 12.5);
        assert_eq!(snapped(12.34, 1.0, true), 12.34);
        assert_eq!(snapped(12.34, 0.0, false), 12.34, "no step: as dragged");
        assert_eq!(snapped(-3.6, 1.0, false), -4.0);
    }

    #[test]
    fn an_angle_reads_and_wraps_in_degrees() {
        assert_eq!(degrees(PI / 6.0, 3), "30 deg");
        assert_eq!(degrees(-PI / 2.0, 1), "-90 deg");
        assert_eq!(degrees(0.0, 2), "0 deg");
        assert!((wrapped(3.0 * PI / 2.0) - (-PI / 2.0)).abs() < 1e-12);
        assert!((wrapped(-3.0 * PI / 2.0) - (PI / 2.0)).abs() < 1e-12);
        // The pointer straight above (0, 1) on the XY plane is a quarter turn from X.
        let t = turn(
            Vec3::new(0.0, 5.0, 10.0),
            Vec3::new(0.0, 0.0, -1.0),
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        assert!(t.is_some_and(|t| (t - PI / 2.0).abs() < 1e-9), "{t:?}");
    }

    /// A plate and a block on a revolute joint, Hinge, picked, with its handles drawn.
    fn picked_hinge() -> (crate::scenario::Harness, u64) {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let mut run = |id: &str, p: serde_json::Value| h.app.run(id, p).unwrap();
        run("component.create", json!({"name": "Plate"}));
        run("solid.box", json!({"length": 60, "width": 40, "height": 5, "corner": [0, 0, 0]}));
        run("component.activate", json!({"component": "root"}));
        run("component.create", json!({"name": "Block"}));
        run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [80, 0, 0]}));
        run("component.activate", json!({"component": "root"}));
        run("occurrence.ground", json!({"occurrence": "Plate:1", "grounded": true}));
        let joint = run(
            "joint.create",
            json!({"type": "revolute", "name": "Hinge", "a": {"occurrence": "Plate:1", "face": [30, 20, 5]}, "b": {"occurrence": "Block:1", "face": [90, 10, 0]}}),
        )["joint"]
            .as_u64()
            .unwrap();
        // Someone sets an Offset Z and an angle; Offset X and Y stay as they were made.
        run("joint.edit", json!({"joint": joint, "offset": "5 mm", "angle": "30 deg"}));
        h.app.tree.picked_joints = vec![joint];
        h.call("ui.view", json!({"view": "iso"}));
        h.frames(3);
        (h, joint)
    }

    fn joint_of(h: &crate::scenario::Harness, joint: u64) -> solidcraft_engine::doc::joints::Joint {
        h.app.session.doc.assembly.joints.iter().find(|j| j.id == joint).cloned().unwrap()
    }

    /// Press on `handle`, move by `(dx, dy)` in two steps and let go.
    fn drag(h: &mut crate::scenario::Harness, handle: &str, dx: f64, dy: f64) {
        let at = h.at(&json!({ "handle": handle })).unwrap_or_else(|e| panic!("{handle}: {e}"));
        let pos = |f: f64| egui::pos2((at[0] + dx * f) as f32, (at[1] + dy * f) as f32);
        let button = |f: f64, pressed: bool| egui::Event::PointerButton {
            pos: pos(f),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        h.frame_with(vec![egui::Event::PointerMoved(pos(0.0))]);
        h.frame_with(vec![button(0.0, true)]);
        h.frame_with(vec![egui::Event::PointerMoved(pos(0.3))]);
        h.frame_with(vec![egui::Event::PointerMoved(pos(1.0))]);
        h.frame_with(vec![button(1.0, false)]);
        h.frames(2);
    }

    /// With two Model views side by side, a drag ends only in the view it started in: the other
    /// view, drawn first in the release frame, used to map the release point through its own
    /// projection and commit that (the drag showed 16, the joint took -122). The joint takes the
    /// value the drag showed.
    #[test]
    fn a_drag_in_one_of_two_views_commits_the_value_it_showed() {
        let (mut h, joint) = picked_hinge();
        h.app.run("joint.edit", json!({"joint": joint, "offset_x": "10 mm"})).unwrap();
        assert_eq!(crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::SideBySide), 2);
        h.frames(3);
        let at = h.at(&json!({"handle": "joint_offset_offset_x"})).unwrap_or_else(|e| panic!("Offset X handle: {e}"));
        let pos = |f: f64| egui::pos2((at[0] + 40.0 * f) as f32, (at[1] + 10.0 * f) as f32);
        let button = |f: f64, pressed: bool| egui::Event::PointerButton {
            pos: pos(f),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        h.frame_with(vec![egui::Event::PointerMoved(pos(0.0))]);
        h.frame_with(vec![button(0.0, true)]);
        h.frame_with(vec![egui::Event::PointerMoved(pos(0.3))]);
        h.frame_with(vec![egui::Event::PointerMoved(pos(1.0))]);
        let shown = DRAG.with(|d| d.borrow().as_ref().map(|d| d.live)).expect("the drag is under way");
        assert!((shown - 10.0).abs() > 0.5, "the drag moved the value: {shown}");
        h.frame_with(vec![button(1.0, false)]);
        h.frames(2);
        assert!(!dragging());
        let taken = joint_of(&h, joint).offset_xy[0];
        assert!((taken - shown).abs() < 1e-9, "the joint takes what the drag showed: shown {shown}, took {taken}");
    }

    /// An Alt (free) drag of a length offset commits exactly the value it showed, not one rounded
    /// to Preferences › Length decimals: a drag that showed 5.437 mm used to commit "5.44 mm".
    #[test]
    fn a_free_drag_commits_the_length_it_showed_at_full_precision() {
        let (mut h, joint) = picked_hinge();
        h.app.preferences.length_decimals = 2;
        let at = h.at(&json!({"handle": "joint_offset_offset"})).unwrap_or_else(|e| panic!("Offset Z handle: {e}"));
        let pos = |f: f64| egui::pos2(at[0] as f32, (at[1] - 37.0 * f) as f32);
        let button = |f: f64, pressed: bool| egui::Event::PointerButton {
            pos: pos(f),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: if pressed { Default::default() } else { egui::Modifiers::ALT },
        };
        // The drag starts with no key held (a modified press is not a handle drag); Alt is held
        // once it is under way.
        h.frame_with(vec![egui::Event::PointerMoved(pos(0.0))]);
        h.frame_with(vec![button(0.0, true)]);
        h.frame_with(vec![egui::Event::PointerMoved(pos(0.3))]);
        h.frame_with_modifiers(vec![egui::Event::PointerMoved(pos(0.7))], egui::Modifiers::ALT);
        h.frame_with_modifiers(vec![egui::Event::PointerMoved(pos(1.0))], egui::Modifiers::ALT);
        let shown = DRAG.with(|d| d.borrow().as_ref().map(|d| d.live)).expect("the drag is under way");
        assert!(((shown * 100.0).round() / 100.0 - shown).abs() > 1e-6, "the drag shows more places than the 2 length decimals: {shown}");
        h.frame_with_modifiers(vec![button(1.0, false)], egui::Modifiers::ALT);
        h.frames(2);
        assert!(!dragging());
        let taken = joint_of(&h, joint).offset;
        assert!((taken - shown).abs() < 1e-9, "the joint takes what the free drag showed: shown {shown}, took {taken}");
    }

    /// Dragging the Offset Z handle changes the joint's offset by about as far as it went, in
    /// whole steps, as one undo step; clicking it opens a box whose value Enter applies.
    #[test]
    fn a_picked_joints_offset_is_dragged_or_typed_in_the_view() {
        let (mut h, joint) = picked_hinge();
        assert_eq!(joint_of(&h, joint).offset, 5.0);
        // Only what was set gets a handle: Offset Z and the angle, not the untouched X and Y.
        assert!(crate::scenario::handle_at("joint_offset_offset").is_some() && crate::scenario::handle_at("joint_offset_angle").is_some());
        assert!(crate::scenario::handle_at("joint_offset_offset_x").is_none() && crate::scenario::handle_at("joint_offset_offset_y").is_none());
        let undo = h.app.session.undo.len();
        drag(&mut h, "joint_offset_offset", 0.0, -60.0);
        let dragged = joint_of(&h, joint).offset;
        assert!(dragged > 5.5, "dragging the handle up its axis lifts the block further: {dragged}");
        assert_eq!(dragged, dragged.round(), "in whole steps of the 1 mm dimension step");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
        assert_eq!(h.app.tree.picked_joints, [joint], "the joint stays picked");

        // A click on the handle opens the box; Enter applies what is typed.
        let at = h.at(&json!({"handle": "joint_offset_offset"})).unwrap();
        h.step(&json!({"click": [at[0], at[1]]})).unwrap();
        h.frames(2);
        assert!(editing(), "the click opens the box to type the value in");
        EDIT.with(|e| e.borrow_mut().as_mut().unwrap().text = "12".into());
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(!editing());
        assert!((joint_of(&h, joint).offset - 12.0).abs() < 1e-9, "a bare number is millimetres: {}", joint_of(&h, joint).offset);
        assert_eq!(h.app.tree.picked_joints, [joint]);

        // Unpicked, the handles go.
        h.app.tree.picked_joints.clear();
        h.frames(2);
        assert!(crate::scenario::handle_at("joint_offset_offset").is_none(), "no handles without a picked joint");
    }

    /// Dragging the angle's handle round its arc turns the joint in whole degrees; a typed bare
    /// number is degrees.
    #[test]
    fn a_picked_joints_angle_is_dragged_or_typed_in_the_view() {
        let (mut h, joint) = picked_hinge();
        // A joint made on two faces that meet starts at whatever angle its faces gave it.
        let before = joint_of(&h, joint).angle.to_degrees();
        drag(&mut h, "joint_offset_angle", -40.0, -40.0);
        let turned = joint_of(&h, joint).angle.to_degrees();
        assert!((turned - before).abs() > 1.0, "dragging the handle round the arc turns the joint: {before}° to {turned}°");
        assert!((turned - turned.round()).abs() < 1e-6, "in whole steps of the 1° dimension step: {turned}");

        let at = h.at(&json!({"handle": "joint_offset_angle"})).unwrap();
        h.step(&json!({"click": [at[0], at[1]]})).unwrap();
        h.frames(2);
        assert!(editing());
        EDIT.with(|e| e.borrow_mut().as_mut().unwrap().text = "45".into());
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!((joint_of(&h, joint).angle.to_degrees() - 45.0).abs() < 1e-9, "a bare number is degrees: {}", joint_of(&h, joint).angle.to_degrees());
    }

    /// In a standard view a value whose axis points along the view gets no handle, and the
    /// others keep theirs: from the Top the angle's arc shows but not Offset Z, from the Front
    /// Offset Z shows and drags.
    #[test]
    fn a_standard_view_drops_only_the_handle_it_looks_along() {
        let (mut h, joint) = picked_hinge();
        h.call("ui.view", json!({"view": "top"}));
        h.frames(3);
        assert!(crate::scenario::handle_at("joint_offset_angle").is_some(), "the angle's arc lies in the Top view");
        assert!(crate::scenario::handle_at("joint_offset_offset").is_none(), "Offset Z points along the Top view");

        h.call("ui.view", json!({"view": "front"}));
        h.frames(3);
        assert!(crate::scenario::handle_at("joint_offset_offset").is_some(), "Offset Z lies in the Front view");
        drag(&mut h, "joint_offset_offset", 0.0, -60.0);
        let dragged = joint_of(&h, joint).offset;
        assert!(dragged > 5.5, "dragging the handle up lifts the block further: {dragged}");
    }

    #[test]
    fn the_pointer_ray_finds_its_place_along_the_axis() {
        // A ray straight down through x = 7 meets the X axis at 7.
        let t = along(Vec3::new(7.0, 0.0, 50.0), Vec3::new(0.0, 0.0, -1.0), Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0));
        assert!(t.is_some_and(|t| (t - 7.0).abs() < 1e-9), "{t:?}");
        // A ray along the axis has no one place.
        assert_eq!(along(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0)), None);
    }
}

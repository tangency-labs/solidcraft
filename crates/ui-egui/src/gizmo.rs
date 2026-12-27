//! The move/rotate triad shared by Move/Copy and occurrence moves: X/Y/Z arrows, XY/YZ/XZ plane
//! squares, X/Y/Z rotation rings and a centre ball for a free drag in the view plane. It is a
//! constant size on screen. It works along the world axes or a frame of its own (a sketch's x, y
//! and normal), and can show only some of its handles (a flat sketch's X, Y, XY square and the
//! ring about its normal). An arrow pointing at the viewer is drawn up and to the left, and a drag
//! on it reads its length at the view's scale. A drag reports its change since the drag began (distances snap to
//! round steps at the current zoom, angles to 5°; hold Alt or Ctrl for a free drag), so the caller
//! applies it to the values it had when the drag started: [`ring_order`] says how a turn goes on
//! top of the angles.

use cad_geom::det::DetMath;
use solidcraft_engine::geom::prelude::*;
use std::cell::RefCell;

use cad_values::Vec3;
use egui::{Color32, Pos2, Rect, Sense, Shape, Stroke, vec2};
use solidcraft_engine::geom::Ring;

use crate::viewport::{Proj, projected_polygon};
use solidcraft_theme::Tokens;

/// A part of the triad.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Handle {
    /// Arrow along X, Y or Z (0, 1, 2).
    Axis(usize),
    /// Square in the plane across that axis (Plane(2) is XY).
    Plane(usize),
    /// Ring turning about that axis.
    Ring(usize),
    /// Centre ball: free drag in the view plane.
    Ball,
}

/// What a drag has done so far.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Translate(Vec3),
    /// About X, Y or Z through the centre, in radians.
    Rotate {
        axis: usize,
        angle: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drag {
    pub handle: Handle,
    pub change: Change,
    /// The first frame of the drag (take a snapshot of the values now).
    pub started: bool,
    /// The drag ended this frame.
    pub done: bool,
}

/// Where the triad is and which handles it shows.
#[derive(Clone, Copy, Debug)]
pub struct Triad {
    pub center: Vec3,
    pub translate: bool,
    pub rotate: bool,
    /// Its X, Y and Z directions (unit, right-handed).
    pub frame: [Vec3; 3],
    /// Which arrows show (a plane square shows when both its arrows do).
    pub axes: [bool; 3],
    /// Which rings show (with `rotate`).
    pub rings: [bool; 3],
}

impl Triad {
    pub fn world(center: Vec3, translate: bool, rotate: bool) -> Triad {
        Triad { center, translate, rotate, frame: DIRS, axes: [true; 3], rings: [true; 3] }
    }

    /// In-plane directions of the ring about axis `i` (right-handed: e1 × e2 = axis).
    fn basis(&self, i: usize) -> (Vec3, Vec3) {
        let [x, y, z] = self.frame;
        match i {
            0 => (y, z),
            1 => (z, x),
            _ => (x, y),
        }
    }

    fn plane_axes(i: usize) -> (usize, usize) {
        match i {
            0 => (1, 2),
            1 => (2, 0),
            _ => (0, 1),
        }
    }

    /// A free drag on the ball: in the plane of the shown arrows (a flat sketch), else the view plane.
    fn ball_normal(&self, view: Vec3) -> Vec3 {
        match self.axes.iter().position(|on| !on) {
            Some(i) if self.axes.iter().filter(|on| **on).count() == 2 => self.frame[i],
            _ => view,
        }
    }
}

/// Where an arrow pointing (nearly) at the viewer is drawn: up and to the left.
const HEAD_ON: egui::Vec2 = egui::Vec2::new(-std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2);

#[derive(Clone, Copy, Debug)]
struct State {
    handle: Handle,
    center: Vec3,
    /// Grab point on the plane (planes, ball) or parameter along the axis.
    grab: Vec3,
    t0: f64,
    /// Ring: last angle seen and the angle turned so far.
    last: f64,
    turned: f64,
    /// A head-on arrow: where the press was, the arrow's screen direction and mm per pixel.
    head_on: Option<(Pos2, egui::Vec2, f64)>,
}

const DIRS: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];

/// The default order of a move's angles, left to right in the product (see [`turn_of`]): about
/// X first, then Y, then Z.
pub const ANGLE_ORDER: [usize; 3] = [2, 1, 0];

/// Arrow length on screen (px).
pub const LEN_PX: f64 = 110.0;

/// How near a handle a press still takes it (px): the widest, the centre ball.
pub const HIT_TOLERANCE: f32 = 9.0;

thread_local! {
    /// The last triad drawn: centre, arrow length in mm and frame (for scenarios and tests).
    static LAST: RefCell<Option<(Vec3, f64, [Vec3; 3])>> = const { RefCell::new(None) };
    /// The next triad drawn leaves a press it is not already dragging to what lies under it.
    static YIELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Make the next [`show`] give way: a press goes to what lies under it; a drag carries on.
pub fn give_way(on: bool) {
    YIELD.with(|y| y.set(on));
}

/// A world point on a handle of the last triad drawn: "x"/"y"/"z" on an arrow, "xy"/"yz"/"xz"
/// in a square, "rx"/"ry"/"rz" on a ring, "ball". `by` moves it, `turn` (degrees) turns a ring
/// point about its axis.
pub fn handle_point(name: &str, by: Vec3, turn: f64) -> Option<Vec3> {
    let (c, l, frame) = LAST.with(|x| *x.borrow())?;
    let [fx, fy, fz] = frame;
    let axis = |s: &str| match s {
        "x" => Some(0),
        "y" => Some(1),
        "z" => Some(2),
        _ => None,
    };
    let p = match name {
        "ball" => c,
        "xy" => c + (fx + fy) * (0.35 * l),
        "yz" => c + (fy + fz) * (0.35 * l),
        "xz" => c + (fx + fz) * (0.35 * l),
        r if r.starts_with('r') => {
            let i = axis(&r[1..])?;
            let (e1, e2) = Triad { center: c, translate: true, rotate: true, frame, axes: [true; 3], rings: [true; 3] }.basis(i);
            let th = turn.to_radians();
            return Some(c + (e1 * th.det_cos() + e2 * th.det_sin()) * (RING * l) + by);
        }
        a => c + frame[axis(a)?] * (0.75 * l),
    };
    Some(p + by)
}

/// Ring radius as a share of the arrow length.
const RING: f64 = 0.62;

/// Resting and highlighted stroke widths (px) and plane fill opacities for triad handles (#23225).
const AXIS_STROKE: f32 = 2.0;
const AXIS_HOT_STROKE: f32 = 3.5;
const RING_STROKE: f32 = 1.8;
const RING_HOT_STROKE: f32 = 3.2;
const PLANE_STROKE: f32 = 1.0;
const PLANE_HOT_STROKE: f32 = 1.8;
const PLANE_ALPHA: f32 = 0.35;
const PLANE_HOT_ALPHA: f32 = 0.72;

fn axis_color(tk: &Tokens, axis: usize, hot: bool) -> Color32 {
    if hot { tk.axis_highlight(axis) } else { tk.axes()[axis.min(2)] }
}

fn axis_stroke(tk: &Tokens, axis: usize, hot: bool) -> Stroke {
    Stroke::new(if hot { AXIS_HOT_STROKE } else { AXIS_STROKE }, axis_color(tk, axis, hot))
}

fn ring_stroke(tk: &Tokens, axis: usize, hot: bool) -> Stroke {
    Stroke::new(if hot { RING_HOT_STROKE } else { RING_STROKE }, axis_color(tk, axis, hot))
}

fn plane_paint(tk: &Tokens, axis: usize, hot: bool) -> (Color32, Stroke) {
    let col = axis_color(tk, axis, hot);
    let alpha = if hot { PLANE_HOT_ALPHA } else { PLANE_ALPHA };
    (col.gamma_multiply(alpha), Stroke::new(if hot { PLANE_HOT_STROKE } else { PLANE_STROKE }, col))
}

/// Where round a ring (degrees) a press takes that ring, clear of the handles over it.
#[cfg(test)]
pub(crate) fn ring_grip(proj: &Proj, t: &Triad, ring: usize) -> Option<f64> {
    let l = mm_per_px(proj, t.center)? * LEN_PX;
    let sh = shapes(proj, t, l)?;
    let (e1, e2) = t.basis(ring);
    (0..72).map(|k| f64::from(k) * 5.0).find(|a| {
        let th = a.to_radians();
        proj.to_screen(t.center + (e1 * th.det_cos() + e2 * th.det_sin()) * (RING * l)).is_some_and(|p| hit(&sh, p) == Some(Handle::Ring(ring)))
    })
}

/// Distance from `p` to the screen segment a–b.
fn seg_dist(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
    (a + ab * t).distance(p)
}

fn in_quad(p: Pos2, q: &Ring<Pos2>) -> bool {
    if q.len() < 3 {
        return false;
    }
    let mut sign = 0.0f32;
    for (&a, &b) in q.edges() {
        let c = (b - a).x * (p - a).y - (b - a).y * (p - a).x;
        if c.abs() < 1e-6 {
            continue;
        }
        if sign == 0.0 {
            sign = c.signum();
        } else if c.signum() != sign {
            return false;
        }
    }
    true
}

/// Where the view ray through `pos` meets the plane through `o` with normal `n`.
pub(crate) fn on_plane(proj: &Proj, pos: Pos2, o: Vec3, n: Vec3) -> Option<Vec3> {
    let (ro, rd) = proj.ray(pos);
    let den = rd.dot(n);
    if den.abs() < 1e-9 {
        return None;
    }
    Some(ro + rd * ((o - ro).dot(n) / den))
}

/// Parameter along the line `o + d t` closest to the view ray through `pos`.
fn along(proj: &Proj, pos: Pos2, o: Vec3, d: Vec3) -> Option<f64> {
    let (ro, r) = proj.ray(pos);
    let w0 = o - ro;
    let (b, dd, e) = (d.dot(r), d.dot(w0), r.dot(w0));
    let den = 1.0 - b * b;
    if den.abs() < 1e-6 {
        return None;
    }
    Some((b * e - dd) / den)
}

/// The triad's shapes: (handle, screen polygon or polyline, is it a filled area).
struct Shapes {
    /// (axis, base, tip, head-on screen direction).
    arrows: Vec<(usize, Pos2, Pos2, Option<egui::Vec2>)>,
    planes: Vec<(usize, Ring<Pos2>)>,
    rings: Vec<(usize, Vec<Pos2>)>,
    ball: Pos2,
}

fn shapes(proj: &Proj, t: &Triad, l: f64) -> Option<Shapes> {
    let c = t.center;
    let ball = proj.to_screen(c)?;
    let mut s = Shapes { arrows: Vec::new(), planes: Vec::new(), rings: Vec::new(), ball };
    if t.translate {
        for (i, d) in t.frame.iter().enumerate().filter(|(i, _)| t.axes[*i]) {
            if let (Some(a), Some(b)) = (proj.to_screen(c + *d * (0.18 * l)), proj.to_screen(c + *d * l)) {
                // Shorter than a sixth of its length on screen: it points at the viewer.
                if f64::from(a.distance(b)) < LEN_PX * 0.82 / 6.0 {
                    let px = LEN_PX as f32;
                    s.arrows.push((i, ball + HEAD_ON * (0.18 * px), ball + HEAD_ON * px, Some(HEAD_ON)));
                } else {
                    s.arrows.push((i, a, b, None));
                }
            }
        }
        for i in (0..3).filter(|i| {
            let (a, b) = Triad::plane_axes(*i);
            t.axes[a] && t.axes[b]
        }) {
            let (e1, e2) = t.basis(i);
            let q: Ring<Pos2> = [(0.25, 0.25), (0.45, 0.25), (0.45, 0.45), (0.25, 0.45)]
                .iter()
                .filter_map(|(a, b)| proj.to_screen(c + e1 * (a * l) + e2 * (b * l)))
                .collect();
            if q.len() == 4 {
                s.planes.push((i, q));
            }
        }
    }
    if t.rotate {
        for i in (0..3).filter(|i| t.rings[*i]) {
            let (e1, e2) = t.basis(i);
            let pts: Vec<Pos2> = (0..=64)
                .map(|k| k as f64 / 64.0 * std::f64::consts::TAU)
                .filter_map(|th| proj.to_screen(c + (e1 * th.det_cos() + e2 * th.det_sin()) * (RING * l)))
                .collect();
            if pts.len() > 2 {
                s.rings.push((i, pts));
            }
        }
    }
    Some(s)
}

fn hit(s: &Shapes, p: Pos2) -> Option<Handle> {
    if s.ball.distance(p) < HIT_TOLERANCE {
        return Some(Handle::Ball);
    }
    if let Some((i, ..)) = s.arrows.iter().find(|(_, a, b, _)| seg_dist(p, *a, *b) < 6.0) {
        return Some(Handle::Axis(*i));
    }
    if let Some((i, _)) = s.planes.iter().find(|(_, q)| in_quad(p, q)) {
        return Some(Handle::Plane(*i));
    }
    // From some views two rings lie almost on top of each other: the nearest takes the press.
    let near = |pts: &Vec<Pos2>| pts.windows(2).map(|w| seg_dist(p, w[0], w[1])).fold(f32::MAX, f32::min);
    s.rings.iter().map(|(i, pts)| (*i, near(pts))).filter(|r| r.1 < 5.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| Handle::Ring(i))
}

/// Millimetres per screen pixel at a point.
pub(crate) fn mm_per_px(proj: &Proj, c: Vec3) -> Option<f64> {
    let (_, view) = proj.ray(proj.to_screen(c)?);
    let u = view.any_perp().normalized()?;
    let (a, b) = (proj.to_screen(c)?, proj.to_screen(c + u)?);
    let px = f64::from(a.distance(b));
    (px > 1e-9).then(|| 1.0 / px)
}

/// Radius shared by the triad rings and the selected-axis Rotate handle.
pub(crate) fn ring_radius(proj: &Proj, centre: Vec3) -> Option<f64> {
    Some(mm_per_px(proj, centre)? * LEN_PX * RING)
}

/// Free to a tenth of a degree, but within a degree of a multiple of 5° it takes that multiple:
/// any angle can be set and the round ones are easy to hit.
pub(crate) fn sticky_angle(v: f64) -> f64 {
    let five = snap(v, 5f64.to_radians(), false);
    if (v - five).abs() <= 1f64.to_radians() { five } else { snap(v, 0.1f64.to_radians(), false) }
}

fn snap(v: f64, step: f64, free: bool) -> f64 {
    if free || step <= 0.0 { v } else { (v / step).round() * step }
}

/// Screen-aligned axes in the plane normal to the gizmo's view ray.
pub(crate) fn view_plane_basis(proj: &Proj, at: Pos2) -> Option<[Vec3; 2]> {
    let (right, _, _) = proj.cam.basis();
    solidcraft_kernel::form_maths::view_plane_basis(proj.ray(at).1, right)
}

fn snap_plane(delta: Vec3, basis: [Vec3; 2], step: f64, free: bool) -> Vec3 {
    if free || step <= 0.0 {
        return delta;
    }
    solidcraft_kernel::form_maths::SnapFrame::plane(basis).and_then(|frame| frame.quantise(delta, step)).unwrap_or(delta)
}

/// Discard a suspended pointer gesture without reporting a final model change.
pub(crate) fn cancel(ctx: &egui::Context, id: egui::Id) {
    ctx.data_mut(|d| d.remove::<State>(id));
}

/// The centre ball's fill and rim.
const BALL: Color32 = Color32::from_gray(235);
const BALL_RIM: Color32 = Color32::from_gray(60);

/// The triad drawn but not live: where it would go, before anything is picked. It takes no
/// pointer input, so a click goes to the model under it.
pub(crate) fn paint_preview(painter: &egui::Painter, proj: &Proj, t: &Triad) {
    let Some(sh) = mm_per_px(proj, t.center).and_then(|mm| shapes(proj, t, mm * LEN_PX)) else { return };
    let tk = Tokens::get();
    let col = |i: usize| tk.axes()[i.min(2)].gamma_multiply(0.7);
    for (i, pts) in &sh.rings {
        painter.add(Shape::line(pts.clone(), Stroke::new(1.8, col(*i))));
    }
    for (i, q) in &sh.planes {
        painter.extend(projected_polygon(q, col(*i).gamma_multiply(0.35), Stroke::new(1.0, col(*i))));
    }
    for (i, a, b, _) in &sh.arrows {
        arrow(painter, *a, *b, Stroke::new(AXIS_STROKE, col(*i)), false);
    }
    painter.circle(sh.ball, 6.0, BALL, Stroke::new(1.5, BALL_RIM));
}

/// Hit-test before registering the dynamic egui drag widget or changing the camera.
pub(crate) fn contains_pointer(proj: &Proj, t: &Triad, p: Pos2) -> bool {
    mm_per_px(proj, t.center).and_then(|scale| shapes(proj, t, scale * LEN_PX)).is_some_and(|sh| hit(&sh, p).is_some())
}

/// The region the triad's handles occupy on screen: where a press takes one of them. A value
/// box over it takes the press before the gizmo sees it (#6608).
pub fn handles_region(proj: &Proj, t: &Triad) -> Option<egui::Rect> {
    let l = mm_per_px(proj, t.center)? * LEN_PX;
    let sh = shapes(proj, t, l)?;
    let mut pts = vec![sh.ball];
    for (_, a, b, _) in &sh.arrows {
        pts.push(*a);
        pts.push(*b);
    }
    for (_, ring) in &sh.rings {
        pts.extend(ring.iter().copied());
    }
    for (_, q) in &sh.planes {
        for (&a, &b) in q.edges() {
            pts.push(a);
            pts.push(b);
        }
    }
    let mut min = sh.ball;
    let mut max = sh.ball;
    for p in pts {
        min.x = min.x.min(p.x);
        min.y = min.y.min(p.y);
        max.x = max.x.max(p.x);
        max.y = max.y.max(p.y);
    }
    Some(egui::Rect::from_min_max(min, max).expand(HIT_TOLERANCE))
}

/// The handle a press landed on this frame without starting a drag, if any: a click, or a press
/// and release that arrived in one frame, which no drag ever begins from. Read it once per frame
/// after [`show`], with the same `id`; it moves nothing.
pub fn take_click(ui: &egui::Ui, id: egui::Id) -> Option<Handle> {
    ui.data_mut(|d| {
        let key = id.with("click");
        let handle = d.get_temp::<Handle>(key);
        d.remove::<Handle>(key);
        handle
    })
}

/// Draw the triad and run a drag on it. `step` is the distance snap step in millimetres.
pub fn show(ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, id: egui::Id, t: &Triad, step: f64) -> Option<Drag> {
    show_mode(ui, painter, proj, id, t, step, false)
}

/// Run a move drag with the caller's snap setting. `None` skips distance and angle snapping.
pub(crate) fn show_with_snap(ui: &egui::Ui, painter: &egui::Painter, proj: &Proj, id: egui::Id, t: &Triad, step: Option<f64>) -> Option<Drag> {
    show_with(ui, painter, proj, id, t, step, false, 5f64.to_radians())
}

pub(crate) fn show_mode(ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, id: egui::Id, t: &Triad, step: f64, scale: bool) -> Option<Drag> {
    // Form can omit distance snapping while keeping the five-degree angle steps.
    show_with(ui, painter, proj, id, t, Some(step), scale, 5f64.to_radians())
}

/// As [`show`], with rings that report the turn unsnapped, for the caller to hold its own
/// angle at the round ones ([`sticky_angle`]).
pub(crate) fn show_sticky_rings(ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, id: egui::Id, t: &Triad, step: f64) -> Option<Drag> {
    show_with(ui, painter, proj, id, t, Some(step), false, 0.0)
}

/// The current Move/Copy only. The shared free-drag modifier still bypasses both steps.
pub(crate) fn show_move(ui: &egui::Ui, painter: &egui::Painter, proj: &Proj, id: egui::Id, t: &Triad, step: f64, angle_step: f64) -> Option<Drag> {
    show_with(ui, painter, proj, id, t, Some(step), false, angle_step)
}

#[allow(clippy::too_many_arguments)]
fn show_with(
    ui: &egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    id: egui::Id,
    t: &Triad,
    step: Option<f64>,
    scale: bool,
    angle_step: f64,
) -> Option<Drag> {
    let tk = Tokens::get();
    ui.data_mut(|d| d.remove::<Handle>(id.with("click")));
    let l = mm_per_px(proj, t.center)? * LEN_PX;
    LAST.with(|x| *x.borrow_mut() = Some((t.center, l, t.frame)));
    let sh = shapes(proj, t, l)?;
    // Handles by name for scenarios ("move_x", "move_rz", "move_ball"…), as drawn.
    let shown = |n: &str| match n {
        "rx" => t.rotate && t.rings[0],
        "ry" => t.rotate && t.rings[1],
        "rz" => t.rotate && t.rings[2],
        "ball" => true,
        _ => {
            t.translate
                && n.chars().all(|c| match c {
                    'x' => t.axes[0],
                    'y' => t.axes[1],
                    _ => t.axes[2],
                })
        }
    };
    for n in ["x", "y", "z", "xy", "yz", "xz", "rx", "ry", "rz", "ball"].into_iter().filter(|n| shown(n)) {
        let arrow =
            ["x", "y", "z"].iter().position(|a| *a == n).and_then(|i| sh.arrows.iter().find(|a| a.0 == i)).map(|(_, a, b, _)| *a + (*b - *a) * 0.75);
        if let Some(q) = arrow.or_else(|| handle_point(n, Vec3::ZERO, 60.0).and_then(|p| proj.to_screen(p))) {
            crate::scenario::publish_handle(&format!("move_{n}"), q);
        }
    }
    let state: Option<State> = ui.data(|d| d.get_temp(id));
    let (pointer, press) = ui.input(|i| {
        let press = i.pointer.primary_down().then(|| i.pointer.press_origin()).flatten();
        (i.pointer.hover_pos(), press)
    });
    // egui starts a drag after the pointer has moved. Pick the handle under the
    // original press so that a fast first move cannot switch the constraint.
    let yielding = YIELD.with(|y| y.replace(false));
    let hovered =
        if state.is_none() && !yielding { press.or(pointer).filter(|_| ui.rect_contains_pointer(proj.rect)).and_then(|p| hit(&sh, p)) } else { None };
    let active = state.map(|s| s.handle).or(hovered);
    let hot = |h: Handle| active == Some(h);
    // Draw all resting handles first so a hovered or active handle always sits crisply on top.
    for pass in [false, true] {
        for (i, pts) in sh.rings.iter().filter(|(i, _)| hot(Handle::Ring(*i)) == pass) {
            painter.add(Shape::line(pts.clone(), ring_stroke(&tk, *i, pass)));
        }
        for (i, q) in sh.planes.iter().filter(|(i, _)| hot(Handle::Plane(*i)) == pass) {
            let (fill, stroke) = plane_paint(&tk, *i, pass);
            painter.extend(projected_polygon(q, fill, stroke));
        }
        for (i, a, b, _) in sh.arrows.iter().filter(|(i, ..)| hot(Handle::Axis(*i)) == pass) {
            let stroke = axis_stroke(&tk, *i, pass);
            if scale {
                painter.line_segment([*a, *b], stroke);
                painter.rect_filled(Rect::from_center_size(*b, vec2(10.0, 10.0)), 1.0, stroke.color);
            } else {
                arrow(painter, *a, *b, stroke, pass);
            }
        }
    }
    let bc = if hot(Handle::Ball) { tk.accent } else { BALL };
    if scale {
        painter.rect_filled(Rect::from_center_size(sh.ball, vec2(12.0, 12.0)), 1.0, bc);
    } else {
        painter.circle(sh.ball, 6.0, bc, Stroke::new(1.5, BALL_RIM));
    }
    // The handle under the press itself, owned as `hovered` is (this layer, inside the view): a
    // press and release in one frame can end with the pointer somewhere else, even off the triad.
    let pressed = || {
        let at = ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: true, pos, .. } => Some(*pos),
                _ => None,
            })
        })?;
        let owned = ui.clip_rect().intersect(proj.rect).contains(at) && ui.ctx().layer_id_at(at) == Some(ui.layer_id());
        owned.then(|| hit(&sh, at)).flatten()
    };
    let click = |h: Option<Handle>| {
        if let Some(h) = h {
            ui.data_mut(|d| d.insert_temp(id.with("click"), h));
        }
    };
    let (Some(p), Some(_)) = (pointer, active) else {
        if state.is_none() {
            click(pressed());
        }
        return None;
    };
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    let r = crate::motion::handle(ui, Rect::from_center_size(p, vec2(24.0, 24.0)), id.with("hit"), Sense::drag());
    // Free drag is driven by the per-frame thread-local set from prefs::manipulator_free_held.
    let free = crate::tool_modifiers::manipulator_free() || step.is_none();
    let step = step.unwrap_or(0.0);
    if state.is_some() || r.dragged() || r.drag_started() {
        crate::tool_modifiers::set_manipulator_dragging(true);
    }
    let view = proj.ray(sh.ball).1;
    let plane_normal = |h: Handle| match h {
        Handle::Plane(i) | Handle::Ring(i) => t.frame[i],
        _ => t.ball_normal(view),
    };
    let mut started = false;
    let mut st = match state {
        Some(s) => s,
        None => {
            if !r.drag_started() {
                click(pressed());
                return None;
            }
            let h = hovered?;
            let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(p);
            let c = t.center;
            let mut s = State { handle: h, center: c, grab: c, t0: 0.0, last: 0.0, turned: 0.0, head_on: None };
            match h {
                Handle::Axis(i) => match sh.arrows.iter().find(|a| a.0 == i).and_then(|a| a.3) {
                    Some(dir) => s.head_on = Some((from, dir, mm_per_px(proj, c)?)),
                    None => s.t0 = along(proj, from, c, t.frame[i])?,
                },
                Handle::Ring(i) => {
                    let q = on_plane(proj, from, c, t.frame[i])? - c;
                    let (e1, e2) = t.basis(i);
                    s.last = solidcraft_kernel::form_maths::ring_angle(q, e1, e2);
                }
                _ => s.grab = on_plane(proj, from, c, plane_normal(h))?,
            }
            started = true;
            s
        }
    };
    let done = r.drag_stopped() || !r.dragged() && !started;
    // The frame's events can hold the release and further movement — the hand keeps moving as
    // the button goes up, or input queued during a busy frame — and `p` is already past the
    // release then. The release event itself carries where the button was let go (#8265): take
    // the final change from there, so the drag ends where the button was released, not where
    // the mouse has since got to.
    let p = if done {
        ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::PointerButton { pos, pressed: false, .. } => Some(*pos),
                _ => None,
            })
        })
        .unwrap_or(p)
    } else {
        p
    };
    let change = match st.handle {
        Handle::Axis(i) => {
            let v = match st.head_on {
                Some((from, dir, scale)) => f64::from(solidcraft_kernel::form_maths::pixel_component((p - from).into(), dir.into())) * scale,
                None => along(proj, p, st.center, t.frame[i]).map(|v| v - st.t0).unwrap_or(0.0),
            };
            Change::Translate(t.frame[i] * snap(v, step, free))
        }
        Handle::Ring(i) => {
            if let Some(q) = on_plane(proj, p, st.center, t.frame[i]).map(|q| q - st.center) {
                let (e1, e2) = t.basis(i);
                let th = solidcraft_kernel::form_maths::ring_angle(q, e1, e2);
                let mut d = th - st.last;
                while d > std::f64::consts::PI {
                    d -= std::f64::consts::TAU;
                }
                while d < -std::f64::consts::PI {
                    d += std::f64::consts::TAU;
                }
                st.turned += d;
                st.last = th;
            }
            let angle = snap(st.turned, angle_step, free);
            Change::Rotate { axis: i, angle }
        }
        h => {
            let d = on_plane(proj, p, st.center, plane_normal(h)).map(|q| q - st.grab).unwrap_or(Vec3::ZERO);
            let basis = match h {
                Handle::Plane(i) => Some([t.frame[(i + 1) % 3], t.frame[(i + 2) % 3]]),
                Handle::Ball if t.axes.iter().filter(|on| **on).count() == 2 => {
                    t.axes.iter().position(|on| !on).map(|i| [t.frame[(i + 1) % 3], t.frame[(i + 2) % 3]])
                }
                Handle::Ball => view_plane_basis(proj, sh.ball),
                _ => None,
            };
            Change::Translate(basis.map_or(d, |basis| snap_plane(d, basis, step, free)))
        }
    };
    if done {
        ui.data_mut(|d| d.remove::<State>(id));
    } else {
        ui.data_mut(|d| d.insert_temp(id, st));
    }
    Some(Drag { handle: st.handle, change, started, done })
}

fn arrow(painter: &egui::Painter, a: Pos2, b: Pos2, stroke: Stroke, hot: bool) {
    let v = b - a;
    let len = v.length();
    if len < 1.0 {
        return;
    }
    let u = v / len;
    let n = vec2(-u.y, u.x);
    painter.line_segment([a, b], stroke);
    let head = (if hot { 13.5f32 } else { 12.0f32 }).min(len * 0.5);
    painter.add(Shape::convex_polygon(vec![b + u * 2.0, b - u * head + n * head * 0.4, b - u * head - n * head * 0.4], stroke.color, Stroke::NONE));
}

/// A 3×3 rotation (rows) about a unit axis.
pub fn rotation(axis: Vec3, angle: f64) -> [[f64; 3]; 3] {
    let (c, s) = (angle.det_cos(), angle.det_sin());
    let t = 1.0 - c;
    let (x, y, z) = (axis.x, axis.y, axis.z);
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ]
}

pub fn mul(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut m = [[0.0; 3]; 3];
    for (i, row) in m.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    m
}

pub fn apply(m: &[[f64; 3]; 3], p: Vec3) -> Vec3 {
    Vec3::new(
        m[0][0] * p.x + m[0][1] * p.y + m[0][2] * p.z,
        m[1][0] * p.x + m[1][1] * p.y + m[1][2] * p.z,
        m[2][0] * p.x + m[2][1] * p.y + m[2][2] * p.z,
    )
}

/// The turn three angles about X, Y and Z make, as the product in `order`: the rightmost goes
/// first. Read the other way round, each turns about the axes the ones left of it leave.
pub fn turn_of(a: [f64; 3], order: [usize; 3]) -> [[f64; 3]; 3] {
    let none = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    order.iter().fold(none, |m, i| mul(&m, &rotation(DIRS[(*i).min(2)], a[(*i).min(2)])))
}

/// An angle within one turn of zero, keeping its sign; a full turn is 0.
pub fn within_turn(a: f64) -> f64 {
    let r = a % std::f64::consts::TAU;
    if std::f64::consts::TAU - r.abs() < 1e-6 { 0.0 } else { r }
}

/// The order that lets a drag on `ring` add to its own angle, so every angle stays what was
/// dragged. The rings hold still on the world's axes, so a ring's turn goes on top of the turns
/// made: its angle has to sit at the left end of the product. A ring whose angle is still zero
/// can go there; `None` when it has an angle and a later turn lies on top of it, and no sum of
/// angles makes the turn: the turns so far have to be kept and its angle start again.
pub fn ring_order(angles: [f64; 3], order: [usize; 3], ring: usize) -> Option<[usize; 3]> {
    let i = ring.min(2);
    let at = order.iter().position(|o| *o == i)?;
    if order[..at].iter().all(|o| angles[(*o).min(2)].abs() < 1e-12) {
        return Some(order);
    }
    if angles[i].abs() >= 1e-12 {
        return None;
    }
    let mut rest = order.into_iter().filter(|o| *o != i);
    let [a, b] = [rest.next()?, rest.next()?];
    Some([i, a, b])
}

/// The axis and angle of a rotation (angle 0 for none).
pub fn axis_angle(m: &[[f64; 3]; 3]) -> (Vec3, f64) {
    let tr = m[0][0] + m[1][1] + m[2][2];
    let angle = ((tr - 1.0) / 2.0).clamp(-1.0, 1.0).det_acos();
    if angle < 1e-12 {
        return (Vec3::Z, 0.0);
    }
    let v = Vec3::new(m[2][1] - m[1][2], m[0][2] - m[2][0], m[1][0] - m[0][1]);
    if let Some(a) = v.normalized().filter(|_| v.len() > 1e-6) {
        return (a, angle);
    }
    // Half a turn: the axis from the diagonal.
    let d = [((m[0][0] + 1.0) / 2.0).max(0.0).sqrt(), ((m[1][1] + 1.0) / 2.0).max(0.0).sqrt(), ((m[2][2] + 1.0) / 2.0).max(0.0).sqrt()];
    let (x, mut y, mut z) = (d[0], d[1], d[2]);
    if m[0][1] + m[1][0] < 0.0 && x > 1e-6 {
        y = -y;
    }
    if m[0][2] + m[2][0] < 0.0 && x > 1e-6 {
        z = -z;
    }
    if x <= 1e-6 && m[1][2] + m[2][1] < 0.0 {
        z = -z;
    }
    (Vec3::new(x, y, z).normalized().unwrap_or(Vec3::Z), angle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapped_drag_stays_in_an_oriented_plane() {
        let normal = Vec3::new(0.6, 0.8, 0.0);
        let along = Vec3::new(0.8, -0.6, 0.0);
        let delta = along * 1.4 + Vec3::Z * 0.6;
        let snapped = snap_plane(delta, [along, Vec3::Z], 1.0, false);
        assert!(snapped.dot(normal).abs() < 1e-12);
        assert!(snapped.dist(along + Vec3::Z) < 1e-12);
        assert_eq!(snap_plane(delta, [along, Vec3::Z], 1.0, true), delta);
    }

    #[test]
    fn sticky_angles_hold_the_multiples_of_five_degrees_and_take_any_other() {
        let deg = |d: f64| (sticky_angle(d.to_radians()).to_degrees() * 1e6).round() / 1e6;
        assert_eq!(deg(2.0), 2.0);
        assert_eq!(deg(2.04), 2.0);
        assert_eq!(deg(4.2), 5.0);
        assert_eq!(deg(5.9), 5.0);
        assert_eq!(deg(6.3), 6.3);
        assert_eq!(deg(-29.1), -30.0);
    }

    #[test]
    fn plane_squares_stay_within_the_triad() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let t = Triad::world(Vec3::ZERO, true, false);
        // The squares reach 0.45 √2 of the arrow length from the centre, plus stroke and feathering.
        let limit = (0.45 * 2f64.sqrt() * LEN_PX) as f32 + 3.0;
        let mut worst = 0.0f32;
        for dir in crate::viewport::orbit_directions() {
            let cam = solidcraft_viewport::Camera::default().looking_from(dir);
            let proj = Proj { cam, vp: cam.view_proj(4.0 / 3.0, 100.0), rect, bounds: None };
            let l = mm_per_px(&proj, t.center).unwrap() * LEN_PX;
            let sh = shapes(&proj, &t, l).unwrap();
            for (_, q) in &sh.planes {
                for p in crate::viewport::drawn_points(projected_polygon(q, Color32::GRAY, Stroke::new(1.0, Color32::BLACK))) {
                    worst = worst.max(p.distance(sh.ball));
                }
            }
        }
        assert!(worst <= limit, "a vertex {worst} px from the centre (limit {limit})");
    }

    /// An angle adds to what it was exactly when the product can take it at the left end, and
    /// then the turn is about the world's axis, the one the ring shows.
    #[test]
    fn a_drag_adds_to_its_own_angle_and_turns_about_the_ring_shown() {
        let on = |m: &[[f64; 3]; 3], o: &[[f64; 3]; 3]| m.iter().flatten().zip(o.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9);
        for (a, order) in
            [([0.3, 0.0, 0.0], ANGLE_ORDER), ([0.0, 0.0, 1.5], ANGLE_ORDER), ([0.3, 0.7, 0.0], [2, 0, 1]), ([0.3, 0.7, 1.1], ANGLE_ORDER)]
        {
            for ring in 0..3 {
                let Some(next) = ring_order(a, order, ring) else { continue };
                let mut after = a;
                after[ring] += 0.4;
                let want = mul(&rotation(DIRS[ring], 0.4), &turn_of(a, order));
                assert!(on(&turn_of(after, next), &want), "{a:?} {order:?} ring {ring}");
            }
        }
        let (rx, ry, rz) = (0.3, -0.7, 1.1);
        let zyx = mul(&mul(&rotation(Vec3::Z, rz), &rotation(Vec3::Y, ry)), &rotation(Vec3::X, rx));
        assert!(on(&turn_of([rx, ry, rz], ANGLE_ORDER), &zyx), "the default order turns about X, then Y, then Z");
    }

    /// The second angle dragged reads what was dragged, whichever came first. Only going back to
    /// an angle with a later one on top has to start over.
    #[test]
    fn only_going_back_under_a_later_turn_starts_an_angle_over() {
        for (first, second) in [(0, 1), (1, 0), (2, 1), (1, 2), (0, 2), (2, 0)] {
            let mut a = [0.0; 3];
            a[first] = 1.5;
            let order = ring_order(a, ANGLE_ORDER, second).unwrap();
            a[second] = 0.4;
            assert!(ring_order(a, order, second).is_some(), "the last ring turned goes on adding");
            assert!(ring_order(a, order, first).is_none(), "{first} lies under {second}");
        }
    }

    #[test]
    fn an_angle_wraps_within_one_turn() {
        let tau = std::f64::consts::TAU;
        for (a, want) in [(tau, 0.0), (-tau, 0.0), (tau + 0.3, 0.3), (-tau - 0.3, -0.3), (1.0, 1.0), (-1.0, -1.0)] {
            assert!((within_turn(a) - want).abs() < 1e-12, "{a} -> {}", within_turn(a));
        }
    }

    #[test]
    fn rotations_compose_to_one_axis_angle() {
        let r = mul(&rotation(Vec3::Z, 0.7), &rotation(Vec3::X, 0.4));
        let (a, ang) = axis_angle(&r);
        let back = rotation(a, ang);
        for i in 0..3 {
            for j in 0..3 {
                assert!((back[i][j] - r[i][j]).abs() < 1e-9);
            }
        }
        let h = rotation(Vec3::Y, std::f64::consts::PI);
        let (a, ang) = axis_angle(&h);
        assert!((ang - std::f64::consts::PI).abs() < 1e-9 && (a.y.abs() - 1.0).abs() < 1e-9);
        assert!((apply(&rotation(Vec3::Z, std::f64::consts::FRAC_PI_2), Vec3::X) - Vec3::Y).len() < 1e-12);
    }

    struct RestoreTheme {
        dark: bool,
        vision: solidcraft_theme::ColorVision,
    }

    impl RestoreTheme {
        fn set(dark: bool) -> Self {
            let saved = Self { dark: solidcraft_theme::is_dark(), vision: solidcraft_theme::vision() };
            solidcraft_theme::set_dark(dark);
            solidcraft_theme::set_vision(solidcraft_theme::ColorVision::Off);
            saved
        }
    }

    impl Drop for RestoreTheme {
        fn drop(&mut self) {
            solidcraft_theme::set_dark(self.dark);
            solidcraft_theme::set_vision(self.vision);
        }
    }

    fn luminance(c: Color32) -> f64 {
        let [r, g, b, _] = c.to_srgba_unmultiplied();
        let d = solidcraft_color::srgb::decode8;
        0.2126 * d(r) + 0.7152 * d(g) + 0.0722 * d(b)
    }

    fn assert_axis_family(axis: usize, c: Color32, accent: Color32, context: &str) {
        let [r, g, b, _] = c.to_srgba_unmultiplied();
        let opaque = Color32::from_rgb(r, g, b);
        assert_ne!(opaque, accent, "{context}: must not use generic accent highlight");
        match axis {
            0 => assert!(r > g && r > b, "{context}: X keeps red family, got {opaque:?}"),
            1 => assert!(g > r && g > b, "{context}: Y keeps green family, got {opaque:?}"),
            _ => assert!(b > r && b > g, "{context}: Z keeps blue family, got {opaque:?}"),
        }
    }

    fn collect_shapes(clipped: &[egui::epaint::ClippedShape]) -> Vec<&Shape> {
        fn walk<'a>(s: &'a Shape, out: &mut Vec<&'a Shape>) {
            match s {
                Shape::Vec(v) => v.iter().for_each(|c| walk(c, out)),
                other => out.push(other),
            }
        }
        let mut out = Vec::new();
        for c in clipped {
            walk(&c.shape, &mut out);
        }
        out
    }

    fn run_triad_frame(
        ctx: &egui::Context,
        rect: Rect,
        proj: &Proj,
        id: egui::Id,
        triad: &Triad,
        events: Vec<egui::Event>,
    ) -> Vec<egui::epaint::ClippedShape> {
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), events, ..Default::default() }, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let painter = ui.painter().clone();
                show(ui, &painter, proj, id, triad, 1.0);
            });
        });
        out.textures_delta.clear();
        out.shapes
    }

    /// #23225: Hovering or dragging an axis arrow or rotation ring keeps its own RGB axis color
    /// (brighter tint + thicker stroke) instead of replacing it with the generic accent highlight.
    #[test]
    fn hovered_and_active_axes_and_rings_keep_their_own_color_and_thicken() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let cam = solidcraft_viewport::Camera::default();
        let proj = Proj { cam, vp: cam.view_proj(4.0 / 3.0, 100.0), rect, bounds: None };
        let triad = Triad::world(Vec3::ZERO, true, true);
        let l = mm_per_px(&proj, triad.center).unwrap() * LEN_PX;
        let sh = shapes(&proj, &triad, l).unwrap();

        for dark in [false, true] {
            let _restore = RestoreTheme::set(dark);
            let tk = Tokens::get();
            for axis in 0..3 {
                let rest_axis = axis_stroke(&tk, axis, false);
                let hot_axis = axis_stroke(&tk, axis, true);
                assert!(hot_axis.width > rest_axis.width, "dark={dark} axis {axis}: stroke thickens");
                assert!(luminance(hot_axis.color) > luminance(rest_axis.color), "dark={dark} axis {axis}: color brightens");
                assert_axis_family(axis, hot_axis.color, tk.accent, &format!("dark={dark} axis {axis}"));

                let rest_ring = ring_stroke(&tk, axis, false);
                let hot_ring = ring_stroke(&tk, axis, true);
                assert!(hot_ring.width > rest_ring.width, "dark={dark} ring {axis}: stroke thickens");
                assert!(luminance(hot_ring.color) > luminance(rest_ring.color), "dark={dark} ring {axis}: color brightens");
                assert_axis_family(axis, hot_ring.color, tk.accent, &format!("dark={dark} ring {axis}"));

                // Rendered axis hover and active drag.
                let ctx = crate::fonts::test_context();
                let id = egui::Id::unique(("axis_highlight", dark, axis));
                let (_, a, b, _) = *sh.arrows.iter().find(|(i, ..)| *i == axis).unwrap();
                let grip = a.lerp(b, 0.75);
                assert_eq!(hit(&sh, grip), Some(Handle::Axis(axis)));
                let _ = run_triad_frame(&ctx, rect, &proj, id, &triad, vec![]);
                let hovered_clipped = run_triad_frame(&ctx, rect, &proj, id, &triad, vec![egui::Event::PointerMoved(grip)]);
                let hovered_stroke = collect_shapes(&hovered_clipped)
                    .into_iter()
                    .find_map(|s| match s {
                        Shape::LineSegment { points, stroke } if *points == [a, b] => Some(*stroke),
                        _ => None,
                    })
                    .expect("axis shaft drawn on hover");
                assert_eq!(hovered_stroke, hot_axis, "dark={dark} hovered axis {axis}");

                // Press and drag away from the handle: active state keeps the brighter own color and width.
                let _ = run_triad_frame(
                    &ctx,
                    rect,
                    &proj,
                    id,
                    &triad,
                    vec![egui::Event::PointerButton {
                        pos: grip,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
                let dragged_clipped = run_triad_frame(&ctx, rect, &proj, id, &triad, vec![egui::Event::PointerMoved(grip + vec2(30.0, 20.0))]);
                let dragged_stroke = collect_shapes(&dragged_clipped)
                    .into_iter()
                    .find_map(|s| match s {
                        Shape::LineSegment { points, stroke } if *points == [a, b] => Some(*stroke),
                        _ => None,
                    })
                    .expect("axis shaft drawn while dragging");
                assert_eq!(dragged_stroke, hot_axis, "dark={dark} dragged axis {axis}");

                // Rendered rotation ring hover.
                let ring_ctx = crate::fonts::test_context();
                let ring_id = egui::Id::unique(("ring_highlight", dark, axis));
                let (_, pts) = sh.rings.iter().find(|(i, _)| *i == axis).unwrap();
                let deg = ring_grip(&proj, &triad, axis).expect("visible ring grip");
                let (e1, e2) = triad.basis(axis);
                let th = deg.to_radians();
                let ring_pt = proj.to_screen(triad.center + (e1 * th.det_cos() + e2 * th.det_sin()) * (RING * l)).unwrap();
                assert_eq!(hit(&sh, ring_pt), Some(Handle::Ring(axis)));
                let _ = run_triad_frame(&ring_ctx, rect, &proj, ring_id, &triad, vec![]);
                let ring_clipped = run_triad_frame(&ring_ctx, rect, &proj, ring_id, &triad, vec![egui::Event::PointerMoved(ring_pt)]);
                let drawn_ring = collect_shapes(&ring_clipped)
                    .into_iter()
                    .find_map(|s| match s {
                        Shape::Path(p) if p.points == *pts => match p.stroke.color {
                            egui::epaint::ColorMode::Solid(c) => Some(Stroke::new(p.stroke.width, c)),
                            _ => None,
                        },
                        _ => None,
                    })
                    .expect("ring drawn on hover");
                assert_eq!(drawn_ring, hot_ring, "dark={dark} hovered ring {axis}");
            }
        }
    }

    /// #23225: Hovering or dragging a plane square (YZ=0/red, XZ=1/green, XY=2/blue) keeps its
    /// own axis color in a brighter tint with higher fill opacity (lower transparency).
    #[test]
    fn hovered_and_active_planes_keep_their_own_color_and_raise_opacity() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let cam = solidcraft_viewport::Camera::default();
        let proj = Proj { cam, vp: cam.view_proj(4.0 / 3.0, 100.0), rect, bounds: None };
        let triad = Triad::world(Vec3::ZERO, true, true);
        let l = mm_per_px(&proj, triad.center).unwrap() * LEN_PX;
        let sh = shapes(&proj, &triad, l).unwrap();

        for dark in [false, true] {
            let _restore = RestoreTheme::set(dark);
            let tk = Tokens::get();
            for (plane, name) in [(0, "YZ"), (1, "XZ"), (2, "XY")] {
                let (rest_fill, rest_stroke) = plane_paint(&tk, plane, false);
                let (hot_fill, hot_stroke) = plane_paint(&tk, plane, true);
                assert!(hot_fill.a() > rest_fill.a(), "dark={dark} {name}: fill opacity increases ({} -> {})", rest_fill.a(), hot_fill.a());
                assert!(hot_stroke.width > rest_stroke.width, "dark={dark} {name}: border thickens");
                assert!(luminance(hot_fill) > luminance(rest_fill), "dark={dark} {name}: fill brightens");
                assert_axis_family(plane, hot_fill, tk.accent, &format!("dark={dark} {name} fill"));
                assert_axis_family(plane, hot_stroke.color, tk.accent, &format!("dark={dark} {name} border"));

                let ctx = crate::fonts::test_context();
                let id = egui::Id::unique(("plane_highlight", dark, plane));
                let (_, q) = sh.planes.iter().find(|(i, _)| *i == plane).unwrap();
                let center = [0.5_f32, 0.25, 0.75, 0.15, 0.85]
                    .into_iter()
                    .flat_map(|u| [0.5_f32, 0.25, 0.75, 0.15, 0.85].into_iter().map(move |v| (u, v)))
                    .map(|(u, v)| {
                        let a = q[0].lerp(q[1], u);
                        let b = q[3].lerp(q[2], u);
                        a.lerp(b, v)
                    })
                    .find(|&p| hit(&sh, p) == Some(Handle::Plane(plane)))
                    .unwrap_or_else(|| panic!("no unobstructed hit point on plane {name}"));
                assert_eq!(hit(&sh, center), Some(Handle::Plane(plane)));
                let _ = run_triad_frame(&ctx, rect, &proj, id, &triad, vec![]);
                let clipped = run_triad_frame(&ctx, rect, &proj, id, &triad, vec![egui::Event::PointerMoved(center)]);
                let painted = collect_shapes(&clipped);
                let mesh_color = painted
                    .iter()
                    .find_map(|s| match s {
                        Shape::Mesh(m) if m.vertices.len() == q.len() && m.vertices.iter().zip(q.iter()).all(|(v, p)| v.pos == *p) => {
                            Some(m.vertices[0].color)
                        }
                        _ => None,
                    })
                    .expect("plane fill mesh drawn on hover");
                let edge_stroke = painted
                    .iter()
                    .find_map(|s| match s {
                        Shape::LineSegment { points, stroke } if *points == [q[0], q[1]] => Some(*stroke),
                        _ => None,
                    })
                    .expect("plane outline drawn on hover");
                assert_eq!(mesh_color, hot_fill, "dark={dark} hovered {name} fill");
                assert_eq!(edge_stroke, hot_stroke, "dark={dark} hovered {name} outline");

                // Press and drag away from the square: active plane keeps higher opacity and own brighter color.
                let _ = run_triad_frame(
                    &ctx,
                    rect,
                    &proj,
                    id,
                    &triad,
                    vec![egui::Event::PointerButton {
                        pos: center,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
                let dragged_clipped = run_triad_frame(&ctx, rect, &proj, id, &triad, vec![egui::Event::PointerMoved(center + vec2(40.0, 25.0))]);
                let dragged = collect_shapes(&dragged_clipped);
                let dragged_fill = dragged
                    .iter()
                    .find_map(|s| match s {
                        Shape::Mesh(m) if m.vertices.len() == q.len() && m.vertices.iter().zip(q.iter()).all(|(v, p)| v.pos == *p) => {
                            Some(m.vertices[0].color)
                        }
                        _ => None,
                    })
                    .expect("plane fill mesh drawn while dragging");
                assert_eq!(dragged_fill, hot_fill, "dark={dark} dragged {name} fill");
            }
        }
    }
}

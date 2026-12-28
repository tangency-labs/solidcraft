//! The move/rotate triad shared by Move/Copy and occurrence moves: X/Y/Z arrows, XY/YZ/XZ plane
//! squares, X/Y/Z rotation rings and a centre ball for a free drag in the view plane. It is a
//! constant size on screen. It works along the world axes or a frame of its own (a sketch's x, y
//! and normal), and can show only some of its handles (a flat sketch's X, Y, XY square and the
//! ring about its normal). An arrow pointing at the viewer is drawn up and to the left, and a drag
//! on it reads its length at the view's scale. A drag reports its change since the drag began (distances snap to
//! round steps at the current zoom, angles to 5°; hold Alt or Ctrl for a free drag), so the caller
//! applies it to the values it had when the drag started: [`ring_order`] says how a turn goes on
//! top of the angles.

mod controls;
use cad_geom::{affine, det::DetMath};
pub(crate) use controls::{Controls, Dial, ViewDrag, change, show_controls, take_cancel};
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

    pub(crate) fn plane_axes(i: usize) -> (usize, usize) {
        match i {
            0 => (1, 2),
            1 => (2, 0),
            _ => (0, 1),
        }
    }

    /// The centre grip follows a two-axis support. Only fully free
    /// translation uses the view plane.
    pub(crate) fn ball_plane(&self) -> Option<usize> {
        if self.translate && self.axes.iter().filter(|on| **on).count() == 2 { self.axes.iter().position(|on| !on) } else { None }
    }

    /// A free drag on the ball: in the plane of the shown arrows (a flat sketch), else the view plane.
    fn ball_normal(&self, view: Vec3) -> Vec3 {
        self.ball_plane().map_or(view, |i| self.frame[i])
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
    disc: bool,
}

fn shapes(proj: &Proj, t: &Triad, l: f64) -> Option<Shapes> {
    let c = t.center;
    let ball = proj.to_screen(c)?;
    let mut s = Shapes { arrows: Vec::new(), planes: Vec::new(), rings: Vec::new(), ball, disc: true };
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

/// The pivot and any overlapping widget must agree on who owns the press.
pub(crate) fn ball_hit(center: Pos2, p: Pos2) -> bool {
    let screen = |v: Pos2| [f64::from(v.x), f64::from(v.y)];
    cad_geom::dimension::screen_distance(screen(center), screen(p)) < f64::from(HIT_TOLERANCE)
}

fn hit(s: &Shapes, p: Pos2) -> Option<Handle> {
    if s.disc && ball_hit(s.ball, p) {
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
    controls::cancel(ctx, id);
}

/// Hit-test before registering the dynamic egui drag widget or changing the camera.
pub(crate) fn contains_pointer(proj: &Proj, t: &Triad, p: Pos2) -> bool {
    mm_per_px(proj, t.center).and_then(|scale| shapes(proj, t, scale * LEN_PX)).is_some_and(|sh| hit(&sh, p).is_some())
}

fn declared_shapes(proj: &Proj, t: &Triad, l: f64) -> Option<Shapes> {
    let mut sh = shapes(proj, t, l)?;
    let view = controls::xyz(proj.ray(sh.ball).1);
    // Only the declared plane resolver needs a nonsingular projected
    // basis. Sketch triads keep their original axes and plane patches,
    // including the two planes incident to a head-on lift arrow.
    sh.planes.retain(|(axis, _)| {
        let (a, b) = Triad::plane_axes(*axis);
        let (x, y) = t.basis(*axis);
        affine::direction_cosine(view, controls::xyz(t.frame[*axis])).is_some_and(|cos| cos.abs() >= 0.1)
            && affine::direction_cosine(controls::xyz(x), controls::xyz(y)).is_some_and(|cos| cos.abs() < 0.999)
            && sh.arrows.iter().filter(|(j, _, _, head)| (*j == a || *j == b) && head.is_none()).count() == 2
    });
    // The legacy Section centre edits its pivot even with translation disabled.
    // Declared controls require a writable plane or view pair for the disc.
    sh.disc = t.translate && t.axes.iter().filter(|a| **a).count() >= 2;
    if let Some(axis) = t.ball_plane() {
        sh.disc = on_plane(proj, sh.ball, t.center, t.frame[axis]).is_some();
    }
    // A collapsed ring has no unique angular coordinate at the press.
    // The standalone dial, in contrast, has an explicit initial grip.
    sh.rings.retain(|(axis, _)| affine::direction_cosine(view, controls::xyz(t.frame[*axis])).is_some_and(|cos| cos.abs() > 0.05));
    Some(sh)
}

pub(crate) fn controls_contain_pointer(proj: &Proj, t: &Triad, p: Pos2) -> bool {
    mm_per_px(proj, t.center).and_then(|scale| declared_shapes(proj, t, scale * LEN_PX)).is_some_and(|sh| hit(&sh, p).is_some())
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

enum Style {
    Move,
    Scale,
    Declared,
}

fn interact(
    ui: &egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    id: egui::Id,
    t: &Triad,
    state: Option<Handle>,
    style: Style,
) -> Option<(egui::Response, Handle, Pos2, Shapes)> {
    let tk = Tokens::get();
    ui.data_mut(|d| d.remove::<Handle>(id.with("click")));
    let l = mm_per_px(proj, t.center)? * LEN_PX;
    LAST.with(|x| *x.borrow_mut() = Some((t.center, l, t.frame)));
    let sh = if matches!(style, Style::Declared) { declared_shapes(proj, t, l)? } else { shapes(proj, t, l)? };
    let scale = matches!(style, Style::Scale);
    // Handles by name for scenarios ("move_x", "move_rz", "move_ball"…), as drawn.
    let shown = |n: &str| match n {
        "rx" => sh.rings.iter().any(|(i, _)| *i == 0),
        "ry" => sh.rings.iter().any(|(i, _)| *i == 1),
        "rz" => sh.rings.iter().any(|(i, _)| *i == 2),
        "ball" => sh.disc,
        "xy" => sh.planes.iter().any(|(i, _)| *i == 2),
        "yz" => sh.planes.iter().any(|(i, _)| *i == 0),
        "xz" => sh.planes.iter().any(|(i, _)| *i == 1),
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
    let (pointer, press) = ui.input(|i| {
        let press = i.pointer.primary_down().then(|| i.pointer.press_origin()).flatten();
        (i.pointer.hover_pos(), press)
    });
    // egui starts a drag after the pointer has moved. Pick the handle under the
    // original press so that a fast first move cannot switch the constraint.
    let yielding = YIELD.with(|y| y.replace(false));
    let hovered =
        if state.is_none() && !yielding { press.or(pointer).filter(|_| ui.rect_contains_pointer(proj.rect)).and_then(|p| hit(&sh, p)) } else { None };
    let active = state.or(hovered);
    let hot = |h: Handle| active == Some(h) || matches!((active,h),(Some(Handle::Plane(i)),Handle::Axis(j)) if i!=j);
    if matches!(style, Style::Declared)
        && let Some(Handle::Axis(i)) = hovered
        && let Some((_, a, b, _)) = sh.arrows.iter().find(|(j, ..)| *j == i)
    {
        controls::guide(painter, proj, *a, *b);
    }
    let col = |h: Handle, i: usize| if hot(h) { tk.accent } else { tk.axes()[i.min(2)] };
    for (i, pts) in &sh.rings {
        painter.add(Shape::line(pts.clone(), Stroke::new(if hot(Handle::Ring(*i)) { 3.0 } else { 1.8 }, col(Handle::Ring(*i), *i))));
    }
    for (i, q) in &sh.planes {
        let c = col(Handle::Plane(*i), *i);
        painter.extend(projected_polygon(q, c.gamma_multiply(if hot(Handle::Plane(*i)) { 0.7 } else { 0.35 }), Stroke::new(1.0, c)));
    }
    for (i, a, b, _) in &sh.arrows {
        if scale {
            let color = col(Handle::Axis(*i), *i);
            painter.line_segment([*a, *b], Stroke::new(2.0, color));
            painter.rect_filled(Rect::from_center_size(*b, vec2(10.0, 10.0)), 1.0, color);
        } else {
            arrow(painter, *a, *b, col(Handle::Axis(*i), *i), hot(Handle::Axis(*i)));
        }
    }
    if sh.disc {
        let bc = if hot(Handle::Ball) { tk.accent } else { tk.manipulator };
        if scale {
            painter.rect_filled(Rect::from_center_size(sh.ball, vec2(12.0, 12.0)), 1.0, bc);
        } else {
            painter.circle(sh.ball, 6.0, bc, Stroke::new(1.5, tk.overlay));
        }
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
    let pointer = pointer.or_else(|| state.and_then(|_| controls::edge(ui.ctx(), false)));
    let (Some(p), Some(h)) = (pointer, active) else {
        if state.is_none() {
            click(pressed());
        }
        return None;
    };
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    let r = crate::motion::handle(ui, Rect::from_center_size(p, vec2(24.0, 24.0)), id.with("hit"), Sense::drag());
    if state.is_none() && !r.drag_started() {
        click(pressed());
        return None;
    }
    Some((r, h, p, sh))
}

#[cfg(test)]
pub(crate) fn plane_patch(proj: &Proj, t: &Triad, axis: usize) -> Option<Vec<Pos2>> {
    shapes(proj, t, mm_per_px(proj, t.center)? * LEN_PX)?.planes.into_iter().find(|(i, _)| *i == axis).map(|(_, q)| q.to_vec())
}

#[cfg(test)]
pub(crate) fn supports(proj: &Proj, t: &Triad, handle: Handle) -> bool {
    let Some(s) = mm_per_px(proj, t.center).and_then(|scale| declared_shapes(proj, t, scale * LEN_PX)) else { return false };
    match handle {
        Handle::Axis(i) => s.arrows.iter().any(|(j, ..)| *j == i),
        Handle::Plane(i) => s.planes.iter().any(|(j, _)| *j == i),
        Handle::Ring(i) => s.rings.iter().any(|(j, _)| *j == i),
        Handle::Ball => s.disc,
    }
}

/// Draw the triad and run a drag on it. `step` is the distance snap step in millimetres.
pub fn show(ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, id: egui::Id, t: &Triad, step: f64) -> Option<Drag> {
    show_mode(ui, painter, proj, id, t, step, false)
}

/// Run a move drag with the caller's snap setting. `None` skips distance and angle snapping.
pub(crate) fn show_with_snap(ui: &egui::Ui, painter: &egui::Painter, proj: &Proj, id: egui::Id, t: &Triad, step: Option<f64>) -> Option<Drag> {
    show_with(ui, painter, proj, id, t, step, false, false)
}

pub(crate) fn show_mode(ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, id: egui::Id, t: &Triad, step: f64, scale: bool) -> Option<Drag> {
    // Form can omit distance snapping while keeping the five-degree angle steps.
    show_with(ui, painter, proj, id, t, Some(step), scale, false)
}

/// As [`show`], with rings that report the turn unsnapped, for the caller to hold its own
/// angle at the round ones ([`sticky_angle`]).
pub(crate) fn show_sticky_rings(ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, id: egui::Id, t: &Triad, step: f64) -> Option<Drag> {
    show_with(ui, painter, proj, id, t, Some(step), false, true)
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
    sticky: bool,
) -> Option<Drag> {
    let state: Option<State> = ui.data(|d| d.get_temp(id));
    let style = if scale { Style::Scale } else { Style::Move };
    let (r, h, p, sh) = interact(ui, painter, proj, id, t, state.map(|s| s.handle), style)?;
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
            let angle = snap(st.turned, 5f64.to_radians(), free || sticky);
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

fn arrow(painter: &egui::Painter, a: Pos2, b: Pos2, col: Color32, hot: bool) {
    let v = b - a;
    let len = v.length();
    if len < 1.0 {
        return;
    }
    let u = v / len;
    let n = vec2(-u.y, u.x);
    let head = 12.0f32.min(len * 0.5);
    painter.line_segment([a, b - u * (head * 0.75)], Stroke::new(if hot { 3.0 } else { 2.0 }, col));
    painter.add(Shape::convex_polygon(vec![b + u * 2.0, b - u * head + n * head * 0.4, b - u * head - n * head * 0.4], col, Stroke::NONE));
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
}

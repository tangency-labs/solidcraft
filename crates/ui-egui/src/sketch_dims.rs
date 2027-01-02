//! Inline dimensions while drawing in a sketch. Once a shape's first point is down, value
//! boxes (line length and angle, rectangle width and height, circle diameter…) sit next to the
//! segment they measure and follow the cursor. Typing goes straight into the first box and
//! locks that value; Tab moves to the next box; Enter places the shape with the typed values,
//! which become dimension constraints. Values are expressions ("25", "1 in", "d1 * 2"), or
//! `name = expression`, which also defines the user parameter `name` (#7567).

use crate::ui_kit::{Container, Surface};
use cad_geom::det::DetMath;
use cad_geom::sketch::{corner_at_width, width_across};
use cad_values::Vec2;
use egui::{Pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::expr::{Kind as ValueKind, definition};
use solidcraft_engine::geom::prelude::*;
use solidcraft_kernel::planar as arcs;

use crate::SolveApp;
use crate::tools::Tool;
use crate::viewport::Proj;
use solidcraft_theme::Tokens;

/// The placeholder an untyped construction line Length box shows: the line stays infinite.
/// It is not a value in the box: the box holds the user's own expression, empty until they
/// type one (#17052).
const INFINITE: &str = "\u{221e}";

/// One value box.
#[derive(Clone, Debug)]
pub struct DimBox {
    pub label: &'static str,
    pub kind: ValueKind,
    /// The expression shown (the live value while not locked).
    pub value: String,
    /// Typed by the user: the value no longer follows the cursor.
    pub locked: bool,
}

impl DimBox {
    fn new(label: &'static str, kind: ValueKind) -> DimBox {
        DimBox { label, kind, value: String::new(), locked: false }
    }
}

/// The boxes a tool shows after `n` points.
pub fn boxes_for(cmd: &str, n: usize) -> Vec<DimBox> {
    use ValueKind::*;
    let b = DimBox::new;
    match (cmd, n) {
        // Length boxes start empty: an empty box keeps the infinite line (#10258). Offset is the
        // distance from the reference, beside that length.
        ("sketch.construction_line.angle", 1) => vec![b("Angle", Angle), b("Length", Length)],
        // Horizontal and vertical lines are placed by coordinates, in X, Y order (#15618): Offset is
        // the one across the line (Y for a horizontal line), Along the one along it, which only a
        // segment's start uses.
        ("sketch.construction_line.horizontal", 0 | 1) => vec![b("Length", Length), b("Along", Length), b("Offset", Length)],
        ("sketch.construction_line.vertical", 0 | 1) => vec![b("Length", Length), b("Offset", Length), b("Along", Length)],
        ("sketch.construction_line.parallel", 0 | 1) => vec![b("Length", Length), b("Offset", Length)],
        ("sketch.construction_line.perpendicular", 0 | 1) => vec![b("Length", Length)],
        ("sketch.line" | "sketch.line.midpoint", n) if n >= 1 => vec![b("Length", Length), b("Angle", Angle)],
        ("sketch.rectangle.two_point" | "sketch.rectangle.center", 1) => vec![b("Width", Length), b("Height", Length)],
        ("sketch.rectangle.rounded", 1) => vec![b("Width", Length), b("Height", Length), b("Radius", Length)],
        ("sketch.circle.center", 1) => vec![b("Diameter", Length)],
        // The two points are a diameter's ends (#3278).
        ("sketch.circle.two_point", 1) => vec![b("Diameter", Length)],
        ("sketch.circle.two_tangent", 2) => vec![b("Radius", Length)],
        ("sketch.ellipse", 1) => vec![b("Major radius", Length)],
        ("sketch.ellipse", 2) => vec![b("Minor radius", Length)],
        ("sketch.arc.center_point" | "sketch.slot.arc_center", 1) => vec![b("Radius", Length)],
        ("sketch.arc.center_point" | "sketch.slot.arc_center", 2) => vec![b("Sweep", Angle)],
        // The third point of a 3-Point Arc gives its radius and sweep (#20719).
        ("sketch.arc.three_point", 2) => vec![b("Radius", Length), b("Sweep", Angle)],
        ("sketch.polygon.inscribed" | "sketch.polygon.circumscribed", 1) => vec![b("Radius", Length), b("Sides", Unitless)],
        // By side: the side from the first click to the second (#11271).
        ("sketch.polygon.edge", 1) => vec![b("Length", Length), b("Sides", Unitless)],
        ("sketch.slot.center_to_center" | "sketch.slot.overall" | "sketch.slot.center_point", 1) => vec![b("Length", Length)],
        // The whole first edge, then the width across from it (#4798).
        ("sketch.rectangle.edge_center", 1) => vec![b("Length", Length)],
        ("sketch.rectangle.edge_center", 2) => vec![b("Width", Length)],
        // The first edge by its length and angle, then the width across from it (#29733).
        ("sketch.rectangle.three_point", 1) => vec![b("Length", Length), b("Angle", Angle)],
        ("sketch.rectangle.three_point", 2) => vec![b("Width", Length)],
        ("sketch.conic", 2) => vec![b("Rho", Unitless)],
        ("sketch.slot.center_to_center" | "sketch.slot.overall" | "sketch.slot.center_point", 2)
        | ("sketch.slot.arc_center" | "sketch.slot.arc_three_point", 3) => vec![b("Width", Length)],
        _ => Vec::new(),
    }
}

/// A locked box's value (mm or radians).
/// Whether a value box holds a typed expression rather than a cursor preview or an emptied field (#28157).
pub(crate) fn is_typed(b: &DimBox) -> bool {
    b.locked && !b.value.trim().is_empty()
}

fn locked(app: &SolveApp, t: &Tool, label: &str) -> Option<f64> {
    let b = t.dims.iter().chain(&t.dim_history).find(|b| b.label == label && is_typed(b))?;
    crate::length_input::eval_optional(&app.session.doc, definition(&b.value).map_or(b.value.as_str(), |(_, rhs)| rhs), b.kind)?
        .ok()
        .filter(|v| v.is_finite())
}

/// The radius a typed Radius or Diameter box gives a circle or arc.
fn radius_of(app: &SolveApp, t: &Tool) -> Option<f64> {
    locked(app, t, "Radius").or_else(|| locked(app, t, "Diameter").map(|d| d * 0.5))
}

/// The tools whose size box is a radius or a diameter that the right-click menu can switch.
fn has_radial_box(cmd: &str) -> bool {
    matches!(cmd, "sketch.circle.center" | "sketch.circle.two_point" | "sketch.arc.center_point" | "sketch.arc.three_point")
}

/// Whether the tool's size box reads a diameter (`Some(true)`) or a radius, once a point is
/// placed; `None` when the tool has no such box now.
pub(crate) fn radial_box(t: &Tool) -> Option<bool> {
    if !matches!(t.kind, crate::tools::Kind::Draw(_)) || t.pts.is_empty() || !has_radial_box(t.cmd) {
        return None;
    }
    t.dims.iter().find_map(|b| match b.label {
        "Diameter" => Some(true),
        "Radius" => Some(false),
        _ => None,
    })
}

/// Whether the shape with a size box that is being drawn is an arc (`Some(true)`) or a circle.
pub(crate) fn radial_shape_is_arc(t: &Tool) -> Option<bool> {
    radial_box(t).map(|_| t.cmd.starts_with("sketch.arc."))
}

/// Swap the size box between Radius and Diameter; what was typed stays as typed.
pub(crate) fn toggle_radial(t: &mut Tool) -> bool {
    let Some(diameter) = radial_box(t) else { return false };
    t.radial = Some(!diameter);
    for b in t.dims.iter_mut().filter(|b| matches!(b.label, "Diameter" | "Radius")) {
        b.label = if diameter { "Radius" } else { "Diameter" };
    }
    true
}

/// `live` measures a circle's size as a diameter and an arc's as a radius: the box shows the one its label names.
fn radial_live(t: &Tool, mut lv: Vec<(f64, Vec2)>) -> Vec<(f64, Vec2)> {
    if t.radial.is_none() || !has_radial_box(t.cmd) {
        return lv;
    }
    let circle = t.cmd.starts_with("sketch.circle.");
    for (b, v) in t.dims.iter().zip(&mut lv) {
        match (b.label, circle) {
            ("Radius", true) => v.0 *= 0.5,
            ("Diameter", false) => v.0 *= 2.0,
            _ => {}
        }
    }
    lv
}

/// A box value's size. `name = expression` is the right-hand side's: the size the parameter
/// `name` will hold once the shape is placed.
fn eval(doc: &Document, text: &str, kind: ValueKind) -> solidcraft_engine::doc::Result<f64> {
    crate::length_input::eval(doc, definition(text).map_or(text, |(_, rhs)| rhs), kind)
}

/// Whether a box becomes one of the shape's dimensions. A rounded rectangle's radius is its own
/// parameter (sent with the shape); sides and rho are counts and shape factors.
fn is_dimension(t: &Tool, label: &str) -> bool {
    if solidcraft_engine::cmd::construction_line_mode(t.cmd).is_some() {
        return matches!(
            (t.cmd, label),
            ("sketch.construction_line.angle", "Angle")
                | ("sketch.construction_line.parallel" | "sketch.construction_line.horizontal" | "sketch.construction_line.vertical", "Offset")
        ) || label == "Length";
    }
    !matches!(label, "Sides" | "Rho") && !(t.cmd == "sketch.rectangle.rounded" && label == "Radius")
}

fn dir_or_x(v: Vec2) -> Vec2 {
    v.normalized().unwrap_or(Vec2::X)
}

fn sign(x: f64) -> f64 {
    if x < 0.0 { -1.0 } else { 1.0 }
}

/// The circle through `s`, `e` and `t`: its centre, radius and the sweep (radians) of the arc from
/// `s` to `e` that passes through `t`. None for points on one line.
pub(crate) fn three_point_circle(s: Vec2, e: Vec2, t: Vec2) -> Option<(Vec2, f64, f64)> {
    let (centre, r, sweep) = arcs::three_point_circle(s.into(), e.into(), t.into())?;
    Some((centre.into(), r, sweep))
}

/// The dotted guides of a 3-Point Arc whose centre is `centre`: one from the centre to each end
/// that it is level with (the same height) or plumb with (the same place across), within `tol`.
/// Display only; the centre itself sits at the arc's own centre, not on the guide's line (#20719).
pub(crate) fn centre_guides(centre: Vec2, ends: [Vec2; 2], tol: f64) -> Vec<(Vec2, Vec2)> {
    ends.into_iter()
        .filter(|e| e.dist(centre) > tol && ((e.y - centre.y).abs() <= tol || (e.x - centre.x).abs() <= tol))
        .map(|e| (centre, e))
        .collect()
}

/// The third point of the 3-Point Arc from `s` to `e` for the cursor `h` with a typed radius or
/// sweep (radians; the sweep wins when both are typed): on the arc of that size whose middle is
/// nearest the cursor. A radius picks among the minor and major arcs on either side of the chord;
/// a sweep takes the cursor's side. None: no such arc (a radius under half the chord).
fn arc_through(s: Vec2, e: Vec2, h: Vec2, radius: Option<f64>, sweep: Option<f64>) -> Option<Vec2> {
    arcs::arc_third_point(s.into(), e.into(), h.into(), radius, sweep).map(Vec2::from)
}

/// The shared modifier or a size typed while it was held keeps a rectangle square. Two typed
/// sides define their own rectangle, so no Equal constraint should compete with them.
pub(crate) fn square_rectangle(t: &Tool) -> bool {
    (t.square || crate::tool_modifiers::square_rectangle())
        && matches!(t.cmd, "sketch.rectangle.two_point" | "sketch.rectangle.center" | "sketch.rectangle.rounded" | "sketch.rectangle.three_point")
        && !(has_locked(t, "Width") && has_locked(t, "Height"))
        // A 3-Point Rectangle has no Height box: a typed Width already fixes the shape (#29733).
        && !(t.cmd == "sketch.rectangle.three_point" && has_locked(t, "Width"))
}

/// The next point the tool would place for the cursor at `h`, honouring locked values.
pub fn effective(app: &SolveApp, t: &Tool, h: Vec2) -> Vec2 {
    if let Some(at) = construction_offset_at(app, t, h) {
        return at;
    }
    let Some(a) = t.pts.last().map(|p| p.0) else { return h };
    let lk = |l: &str| locked(app, t, l);
    match (t.cmd, t.pts.len()) {
        ("sketch.construction_line.angle", 1) => a + Vec2::from_angle(lk("Angle").unwrap_or_else(|| (h - a).angle())) * (h - a).len().max(1.0),
        // The first edge of a 3-Point Rectangle is drawn like a line (#29733).
        ("sketch.line", _) | ("sketch.slot.center_to_center" | "sketch.slot.overall", 1) | ("sketch.rectangle.three_point", 1) => {
            line_end(app, a, h, lk("Length"), lk("Angle"))
        }
        // A midpoint line runs from the end's mirror image through the midpoint to the end, so
        // the midpoint is the middle of the line: a typed length is half of it on each side.
        ("sketch.line.midpoint", 1) => {
            let v = h - a;
            let half = lk("Length").map_or(v.len(), |length| length * 0.5);
            let ang = lk("Angle").unwrap_or_else(|| v.angle());
            a + Vec2::from_angle(ang) * half
        }
        ("sketch.rectangle.two_point" | "sketch.rectangle.rounded" | "sketch.rectangle.center", 1) => {
            solidcraft_engine::kernel::affine::rectangle_corner(
                [a.x, a.y],
                [h.x, h.y],
                t.cmd == "sketch.rectangle.center",
                square_rectangle(t),
                lk("Width"),
                lk("Height"),
            )
            .map_or(h, |[x, y]| Vec2::new(x, y))
        }
        // The third click sets the rectangle's width across the first edge (#29733): a typed
        // Width keeps the cursor's place along the edge and fixes its distance across, on the
        // cursor's side. Without one, the square modifier keeps the first edge's length.
        ("sketch.rectangle.three_point", 2) => match lk("Width") {
            Some(w) => {
                let first = t.pts.first().map_or(a, |p| p.0);
                corner_at_width(first, a, h, w)
            }
            None if square_rectangle(t) => {
                let first = t.pts.first().map_or(a, |p| p.0);
                solidcraft_engine::kernel::affine::rectangle_three_point([first.x, first.y], [a.x, a.y], [h.x, h.y], true)
                    .map_or(h, |corners| Vec2::new(corners[2][0], corners[2][1]))
            }
            None => h,
        },
        // The edge's end: its box is the whole edge, centred on the first point.
        ("sketch.rectangle.edge_center", 1) => {
            let v = h - a;
            let ang = if t.hover.as_ref().is_some_and(|x| x.1.is_some()) { v.angle() } else { snap_axis(v.angle()) };
            a + Vec2::from_angle(ang) * lk("Length").map_or(v.len(), |l| l * 0.5)
        }
        ("sketch.rectangle.edge_center", 2) => match lk("Width") {
            Some(w) => {
                let c0 = t.pts.first().map(|p| p.0).unwrap_or(a);
                let n = dir_or_x(a - c0).perp();
                c0 + n * (w * sign(n.dot(h - c0)))
            }
            None => h,
        },
        ("sketch.circle.center", 1) => a + dir_or_x(h - a) * radius_of(app, t).unwrap_or((h - a).len()),
        ("sketch.circle.two_point", 1) => a + dir_or_x(h - a) * radius_of(app, t).map_or((h - a).len(), |r| r * 2.0),
        ("sketch.slot.center_point", 1) => a + dir_or_x(h - a) * lk("Length").map_or((h - a).len(), |l| l * 0.5),
        ("sketch.arc.center_point", 1) => a + dir_or_x(h - a) * radius_of(app, t).unwrap_or((h - a).len()),
        ("sketch.slot.arc_center", 1) => a + dir_or_x(h - a) * lk("Radius").unwrap_or((h - a).len()),
        ("sketch.ellipse", 1) => a + dir_or_x(h - a) * lk("Major radius").unwrap_or((h - a).len()),
        // A typed minor radius puts the third point on the minor axis, on the cursor's side.
        ("sketch.ellipse", 2) => lk("Minor radius").map_or(h, |r| {
            let c = t.pts.first().map(|p| p.0).unwrap_or(a);
            let n = dir_or_x(a - c).perp();
            c + n * (r * sign(n.dot(h - c)))
        }),
        ("sketch.arc.center_point" | "sketch.slot.arc_center", 2) => {
            let c = t.pts.first().map(|p| p.0).unwrap_or(a);
            let r = (a - c).len();
            let a0 = (a - c).angle();
            let sweep = lk("Sweep").unwrap_or_else(|| ((h - c).angle() - a0).rem_euclid(std::f64::consts::TAU));
            c + Vec2::from_angle(a0 + sweep) * r
        }
        ("sketch.polygon.inscribed" | "sketch.polygon.circumscribed", 1) => a + dir_or_x(h - a) * lk("Radius").unwrap_or((h - a).len()),
        // A typed radius or sweep puts the third point on the arc of that size nearest the cursor.
        ("sketch.arc.three_point", 2) => {
            let Some(start) = t.pts.first().map(|p| p.0) else { return h };
            if radius_of(app, t).is_none() && lk("Sweep").is_none() {
                return h;
            }
            arc_through(start, a, h, radius_of(app, t), lk("Sweep")).unwrap_or(h)
        }
        ("sketch.polygon.edge", 1) => a + dir_or_x(h - a) * lk("Length").unwrap_or((h - a).len()),
        ("sketch.slot.center_to_center" | "sketch.slot.overall" | "sketch.slot.center_point", 2) => match lk("Width") {
            Some(w) => {
                let c0 = t.pts.first().map(|p| p.0).unwrap_or(a);
                let dir = dir_or_x(a - c0);
                let n = dir.perp();
                let side = sign(n.dot(h - c0));
                c0 + (a - c0) * 0.5 + n * (w * 0.5 * side)
            }
            None => h,
        },
        ("sketch.slot.arc_center", 3) => {
            let Some(c) = t.pts.first().map(|p| p.0) else { return h };
            let Some(start) = t.pts.get(1).map(|p| p.0) else { return h };
            lk("Width").map_or(h, |w| c + dir_or_x(h - c) * (c.dist(start) + w * 0.5))
        }
        ("sketch.slot.arc_three_point", 3) => lk("Width").map_or(h, |w| a + dir_or_x(h - a) * (w * 0.5)),
        _ => h,
    }
}

/// The point a click places for the hover `p` (the preview draws this one): typed values win
/// over the cursor and drop its snap; a line's free end snaps to horizontal/vertical, one on
/// sketch geometry stays there, and one on a curve slides along it to where the axis crosses.
pub fn placed(app: &SolveApp, t: &Tool, p: &(Vec2, Option<String>)) -> (Vec2, Option<String>) {
    let line = t.cmd == "sketch.line";
    // A typed length or angle wins over every snap. A construction line's length leaves its
    // start where it snapped: the length runs from there.
    if t.dims.iter().any(|b| is_typed(b) && !construction_length(t, b)) {
        return (effective(app, t, p.0), None);
    }
    if square_rectangle(t) {
        let point = effective(app, t, p.0);
        return if point == p.0 { p.clone() } else { (point, None) };
    }
    // A line snapped through a circle's centre stays on that radial line. The axis snap would
    // pull a near-horizontal diameter off the centre.
    if line
        && let Some(i) = crate::inference::current()
        && i.kind == crate::inference::Kind::Center
        && i.at.dist(p.0) < 1e-9
    {
        return p.clone();
    }
    // A line end on a point-cloud sample's projection goes there: the axis snap would move it
    // off the sample the view marks (#14352).
    if line && p.1.is_none() && crate::sketch_tools::is_cloud_snap_point(p.0) {
        return p.clone();
    }
    if line && p.1.is_none() {
        return (effective(app, t, p.0), None);
    }
    if line && let Some(q) = on_curve_axis(app, t, p) {
        return q;
    }
    p.clone()
}

/// The Length box of a construction line tool, which is empty for an infinite line.
fn construction_length(t: &Tool, b: &DimBox) -> bool {
    b.label == "Length" && solidcraft_engine::cmd::construction_line_mode(t.cmd).is_some()
}

/// The id of the `i`th value box of the tool being drawn.
pub(crate) fn box_id(i: usize) -> egui::Id {
    egui::Id::unique(("sc_dim", i))
}

/// Whether the active tool has an unlocked live value box focused (typing replaces its
/// cursor-driven preview). Design Undo/Redo must reach the model rather than `TextEdit`'s empty
/// local history.
pub(crate) fn unlocked_box_focused(app: &SolveApp, ctx: &egui::Context) -> bool {
    let Some(t) = app.tool.as_ref() else { return false };
    (0..t.dims.len()).any(|i| !t.dims[i].locked && ctx.memory(|m| m.has_focus(box_id(i))))
}

/// Where the preview and the value boxes put the tool's next point for the hover `p`: for a
/// line, exactly what a click places.
pub fn shown(app: &SolveApp, t: &Tool, p: &(Vec2, Option<String>)) -> Vec2 {
    if t.cmd == "sketch.line" { placed(app, t, p).0 } else { effective(app, t, p.0) }
}

/// A line end snapped onto a curve (`on:<curve>:x,y`) within the axis snap: the point where the
/// horizontal/vertical line from the start crosses that curve near the cursor (from a circle's
/// centre, its quadrant point), still on the curve. None: no axis snap there, or the axis misses
/// the curve close by (the curve snap wins as it is).
fn on_curve_axis(app: &SolveApp, t: &Tool, p: &(Vec2, Option<String>)) -> Option<(Vec2, Option<String>)> {
    let a = t.pts.last()?.0;
    let (curve, _) = p.1.as_deref()?.strip_prefix("on:")?.rsplit_once(':')?;
    let v = p.0 - a;
    let ang = snap_axis(v.angle());
    if ang == v.angle() {
        return None;
    }
    let st = crate::open_meshing::session_world(&app.session);
    let sk = &st.sketch(app.session.active_sketch?)?.sketch;
    let shape = sk.shape(sk.curve_index(curve)?)?;
    let dir = Vec2::from_angle(ang);
    let horizontal = dir.y.abs() < dir.x.abs();
    let axis = solidcraft_engine::sketch::Shape::Line { a, b: a + dir };
    let tol = 1e-9 * (1.0 + v.len());
    let q = solidcraft_engine::sketch::intersections(&axis, &shape)
        .into_iter()
        // Exactly on the axis, so the command infers the horizontal/vertical constraint.
        .map(|q| if horizontal { Vec2::new(q.x, a.y) } else { Vec2::new(a.x, q.y) })
        .filter(|q| (*q - a).dot(dir) > tol && shape.dist(*q) <= tol && q.dist(p.0) <= v.len() * 0.1)
        .min_by(|x, y| x.dist(p.0).total_cmp(&y.dist(p.0)))?;
    Some((q, Some(format!("on:{curve}:{},{}", q.x, q.y))))
}

/// Angles within a few degrees of horizontal or vertical snap to it (the line is drawn
/// horizontal or vertical, and the command infers the constraint).
pub fn snap_axis(ang: f64) -> f64 {
    let q = std::f64::consts::FRAC_PI_2;
    let k = (ang / q).round();
    if (ang - k * q).abs() < 2.5f64.to_radians() { k * q } else { ang }
}

/// Where the end of a line from `a` goes for the cursor at `h`: on the horizontal or the vertical
/// when the line is near it, but only while the end stays within the pointer's reach, the reach
/// every other snap uses (#16994). A typed length or a typed angle wins over the cursor.
fn line_end(app: &SolveApp, a: Vec2, h: Vec2, length: Option<f64>, angle: Option<f64>) -> Vec2 {
    let v = h - a;
    let len = length.unwrap_or(v.len());
    if let Some(ang) = angle {
        return a + Vec2::from_angle(ang) * len;
    }
    let at = a + Vec2::from_angle(snap_axis(v.angle())) * len;
    // A typed length says how long the line is: the end goes there, on the axis or not.
    if length.is_some() || (at - h).len() <= reach_mm(app) { at } else { h }
}

/// How far (screen points) a snap may move the point it places from the pointer: the reach the
/// other snaps use (#16994).
const SNAP_REACH: f64 = 7.0;

/// The pointer's reach in the sketch's own millimetres: how far a snap may move the point it
/// places, in the view's scale.
fn reach_mm(app: &SolveApp) -> f64 {
    let Some(rect) = app.viewport.rect else { return f64::INFINITY };
    let fov = app.view_fov();
    let half = if fov > 0.0 { app.cam.distance * (fov * 0.5).det_tan() } else { app.cam.distance * 0.4 };
    let per_point = 2.0 * half / f64::from(rect.height().max(1.0));
    if per_point.is_finite() && per_point > 0.0 { SNAP_REACH * per_point } else { f64::INFINITY }
}

/// Is the segment exactly horizontal or vertical (an inferred constraint)?
pub fn axis_aligned(a: Vec2, b: Vec2) -> Option<bool> {
    let d = b - a;
    if d.len() < 1e-9 {
        return None;
    }
    if d.y.abs() < 1e-9 * d.len() {
        Some(true)
    } else if d.x.abs() < 1e-9 * d.len() {
        Some(false)
    } else {
        None
    }
}

/// The Length and Angle boxes of a line from `a` to `e`: the length at the segment's middle,
/// the angle along it, both a little off the line so they don't cover it.
fn line_boxes(a: Vec2, e: Vec2, px: f64, off: f64) -> Vec<(f64, Vec2)> {
    let v = e - a;
    let d = dir_or_x(v);
    let n = d.perp();
    vec![(v.len(), (a + e) * 0.5 + n * off), (v.angle(), a + d * (v.len() * 0.3).min(60.0 * px) - n * off)]
}

/// The value each box shows while it follows the cursor, and where it sits (sketch coordinates).
/// `px` is the size of a screen pixel in sketch units: boxes sit a little off the segment they
/// measure so they don't cover it.
fn live(app: &SolveApp, t: &Tool, e: Vec2, px: f64) -> Vec<(f64, Vec2)> {
    let off = 20.0 * px;
    // A one-click construction line's Offset box waits above and right of the pointer before any
    // click, clear of the grey coordinates below it (#15618). A bare digit goes there.
    // The classic tools (`construction_line_classic`): the Length box waits beside the pointer, and
    // Offset further along, as before #15618.
    if t.classic && t.pts.is_empty() && t.dims.iter().any(|b| construction_length(t, b)) {
        let length_at = e + Vec2::new(2.5 * off, -1.5 * off);
        let distance = construction_offset_live(app, t, e, px).map(|v| v[0].0.abs()).unwrap_or(0.0);
        return t
            .dims
            .iter()
            .map(|b| if b.label == "Offset" { (distance, length_at + Vec2::new(6.0 * off, 0.0)) } else { (0.0, length_at) })
            .collect();
    }
    if t.pts.is_empty() && solidcraft_engine::cmd::construction_line_mode(t.cmd).is_some() && t.dims.iter().any(|b| b.label == "Offset") {
        let distance = construction_offset_live(app, t, e, px).map(|v| v[0].0).unwrap_or(0.0);
        let along = if t.cmd == "sketch.construction_line.vertical" { e.y } else { e.x };
        return t.dims.iter().map(|b| (if b.label == "Along" { along } else { distance }, e + Vec2::new(2.5 * off, 1.5 * off))).collect();
    }
    let Some(a) = t.pts.last().map(|p| p.0) else { return Vec::new() };
    let first = t.pts.first().map(|p| p.0).unwrap_or(a);
    match (t.cmd, t.pts.len()) {
        // As for a line: the angle near the start, the length at the middle of the segment being
        // drawn (#10258, #15618).
        ("sketch.construction_line.angle", 1) if t.classic => line_boxes(a, e, px, off).into_iter().rev().collect(),
        ("sketch.construction_line.angle", 1) => {
            line_boxes(a, crate::sketch_construction::segment_end(app, t, e).unwrap_or(e), px, off).into_iter().rev().collect()
        }
        // Classic: behind the start, away from the pointer, as before #15618.
        (
            "sketch.construction_line.horizontal"
            | "sketch.construction_line.vertical"
            | "sketch.construction_line.parallel"
            | "sketch.construction_line.perpendicular",
            1,
        ) if t.classic => vec![(0.0, a - dir_or_x(e - a) * (2.5 * off))],
        // The length at the middle of the segment being drawn, a little off it, as the Line tool
        // shows it (#15618).
        (
            "sketch.construction_line.horizontal"
            | "sketch.construction_line.vertical"
            | "sketch.construction_line.parallel"
            | "sketch.construction_line.perpendicular",
            1,
        ) => line_boxes(a, crate::sketch_construction::segment_end(app, t, e).unwrap_or(e), px, off).into_iter().take(1).collect(),
        ("sketch.line", _) | ("sketch.slot.center_to_center" | "sketch.slot.overall", 1) => line_boxes(a, e, px, off),
        // A 3-Point Rectangle's first edge shows its length and angle as a line does (#29733).
        ("sketch.rectangle.three_point", 1) => line_boxes(a, e, px, off),
        // The midpoint line runs from the end's mirror image through the midpoint to the end,
        // so its length is the whole line: twice the distance from the midpoint to the cursor.
        ("sketch.line.midpoint", 1) => line_boxes(a * 2.0 - e, e, px, off),
        ("sketch.slot.center_point", 1) => vec![(2.0 * (e - a).len(), (a + e) * 0.5 + dir_or_x(e - a).perp() * off)],
        ("sketch.rectangle.two_point", 1) => {
            let (sx, sy) = (sign(e.x - a.x), sign(e.y - a.y));
            vec![
                ((e.x - a.x).abs(), Vec2::new((a.x + e.x) * 0.5, a.y - sy * off)),
                ((e.y - a.y).abs(), Vec2::new(e.x + sx * 2.0 * off, (a.y + e.y) * 0.5)),
            ]
        }
        ("sketch.rectangle.rounded", 1) => {
            let (sx, sy) = (sign(e.x - a.x), sign(e.y - a.y));
            let r = rounded_radius(app, t, a, e);
            vec![
                ((e.x - a.x).abs(), Vec2::new((a.x + e.x) * 0.5, a.y - sy * off)),
                ((e.y - a.y).abs(), Vec2::new(e.x + sx * 2.0 * off, (a.y + e.y) * 0.5)),
                // Outside the first corner, away from the cursor (a box there would take the click).
                (r, Vec2::new(a.x - sx * 2.0 * off, a.y - sy * off)),
            ]
        }
        ("sketch.rectangle.center", 1) => {
            let d = e - a;
            let (sx, sy) = (sign(d.x), sign(d.y));
            vec![(2.0 * d.x.abs(), Vec2::new(a.x, a.y - d.y - sy * off)), (2.0 * d.y.abs(), Vec2::new(a.x + d.x + sx * 2.0 * off, a.y))]
        }
        ("sketch.rectangle.edge_center", 1) => {
            let n = dir_or_x(e - a).perp();
            vec![(2.0 * (e - a).len(), (a + e) * 0.5 + n * off)]
        }
        ("sketch.rectangle.edge_center", 2) => {
            let n = dir_or_x(a - first).perp();
            let w = n.dot(e - first);
            vec![(w.abs(), e + n * (sign(w) * 2.5 * off))]
        }
        // A 3-Point Rectangle's width box waits beside the cursor, across the first edge
        // (#29733), as the Edge-Center Rectangle shows it.
        ("sketch.rectangle.three_point", 2) => {
            let n = dir_or_x(a - first).perp();
            let w = width_across(first, a, e);
            vec![(w.abs(), e + n * (sign(w) * 2.5 * off))]
        }
        ("sketch.circle.center", 1) => vec![(2.0 * (e - a).len(), (a + e) * 0.5 + dir_or_x(e - a).perp() * off)],
        ("sketch.circle.two_point", 1) => vec![((e - a).len(), (a + e) * 0.5 + dir_or_x(e - a).perp() * off)],
        ("sketch.ellipse", 1) => vec![((e - a).len(), (a + e) * 0.5 + dir_or_x(e - a).perp() * off)],
        ("sketch.ellipse", 2) => {
            // The minor radius of the ellipse through the cursor, as the preview draws it; the box
            // sits beyond the cursor, away from the major axis (#2201).
            let u = dir_or_x(a - first);
            let d = e - first;
            let y = u.cross(d).abs();
            let k = 1.0 - (d.dot(u) / first.dist(a).max(1e-12)).det_powi(2);
            let r = if k > 1e-12 { y / k.sqrt() } else { y };
            vec![(r, e + u.perp() * (sign(u.perp().dot(d)) * 2.5 * off))]
        }
        ("sketch.circle.two_tangent", 2) => {
            vec![(crate::sketch_tools::two_tangent_default_radius(app, t), (first + a) * 0.5 + dir_or_x(a - first).perp() * off)]
        }
        // Out along the radius, beyond the cursor, as the sweep box: at the radius's middle the
        // box covered the cursor of a short radius and took the click meant for the start point,
        // so the arc waited for Enter (#12208).
        ("sketch.arc.center_point" | "sketch.slot.arc_center", 1) => vec![((e - a).len(), e + dir_or_x(e - a) * (2.5 * off))],
        ("sketch.polygon.inscribed" | "sketch.polygon.circumscribed" | "sketch.polygon.edge", 1) => {
            vec![((e - a).len(), (a + e) * 0.5), (6.0, a + (e - a) * 0.5 + (e - a).perp() * 0.3)]
        }
        ("sketch.arc.center_point" | "sketch.slot.arc_center", 2) => {
            let a0 = (a - first).angle();
            // Out along the radius, clear of the cursor: a box on it would take the hover and
            // the click meant for a point there (#2201).
            // A centre-point arc runs the way the cursor went round (#6645): its sweep is signed.
            let sweep = match t.cmd {
                "sketch.arc.center_point" => crate::tools::center_arc_sweep(t, e),
                _ => ((e - first).angle() - a0).rem_euclid(std::f64::consts::TAU),
            };
            vec![(sweep, e + dir_or_x(e - first) * (2.5 * off))]
        }
        // Beyond the cursor, away from the centre, clear of the pointer (#2201).
        ("sketch.arc.three_point", 2) => {
            let (r, sweep, out) = match three_point_circle(first, a, e) {
                Some((centre, r, sweep)) => (r, sweep, dir_or_x(e - centre)),
                None => (0.0, 0.0, Vec2::X),
            };
            vec![(r, e + out * (2.5 * off)), (sweep, e + out * (4.5 * off))]
        }
        ("sketch.conic", 2) => {
            // `rho` is the curve's fullness, not a distance: the conic passes through
            // `chord midpoint + rho * (apex - chord midpoint)`, so the box sits on that point
            // (the part of the curve the value moves) with the default parabola's 0.5 shown
            // until a value is typed.
            let rho = locked(app, t, "Rho").unwrap_or(0.5);
            let mid = (first + a) * 0.5;
            let d = e - mid;
            vec![(rho, mid + d * rho + dir_or_x(d).perp() * off)]
        }
        ("sketch.slot.center_to_center" | "sketch.slot.overall" | "sketch.slot.center_point", 2) => {
            let dir = dir_or_x(a - first);
            let side = if dir.cross(e - first) < 0.0 { -1.0 } else { 1.0 };
            // Beyond the cursor, away from the centre line, as for the arc (#2201).
            vec![(2.0 * dir.cross(e - first).abs(), e + dir.perp() * (side * 2.5 * off))]
        }
        ("sketch.slot.arc_center", 3) => {
            let Some(start) = t.pts.get(1).map(|p| p.0) else { return Vec::new() };
            vec![(2.0 * (e.dist(first) - start.dist(first)).abs(), e + dir_or_x(e - first) * (2.5 * off))]
        }
        ("sketch.slot.arc_three_point", 3) => vec![(2.0 * e.dist(a), e + dir_or_x(e - a) * (2.5 * off))],
        _ => Vec::new(),
    }
}

fn fmt(app: &SolveApp, label: &str, kind: ValueKind, v: f64) -> String {
    match kind {
        ValueKind::Angle => format!("{:.1} deg", v.to_degrees()),
        // A count rounds to a whole number; a ratio keeps its decimals (0.5, not 1).
        ValueKind::Unitless if label == "Rho" => {
            let text = format!("{v:.3}");
            let text = text.trim_end_matches('0').trim_end_matches('.');
            if text.is_empty() { "0".to_string() } else { text.to_string() }
        }
        ValueKind::Unitless => format!("{}", v.round()),
        ValueKind::Length => crate::prefs::show_mm_bare(app, v),
        // Sketch tools size lengths, angles and counts; anything else shows as the number it is.
        ValueKind::Mass | ValueKind::Volume | ValueKind::Area => format!("{v}"),
    }
}

/// How far a construction line is into the input that shows its offset box. Other tools use the
/// point count, which is also the stage those boxes are keyed by.
fn input_stage(t: &Tool) -> usize {
    match t.cmd {
        "sketch.construction_line.horizontal" | "sketch.construction_line.vertical" => 1,
        "sketch.construction_line.parallel" => usize::from(!t.picks.is_empty()),
        _ => t.pts.len(),
    }
}

/// The straight line a parallel construction offset is measured from.
fn reference_line(app: &SolveApp, id: &str) -> Option<(Vec2, Vec2)> {
    let state = crate::open_meshing::session_world(&app.session);
    let sketch = &state.sketch(app.session.active_sketch?)?.sketch;
    let index = sketch.curve_index(id)?;
    let solidcraft_engine::sketch::CurveKind::Line { a, b } = sketch.curves.get(index)?.kind else { return None };
    Some((sketch.point(a)?, sketch.point(b)?))
}

/// Where typed values put the line. Horizontal and vertical lines take the typed coordinates
/// (#15618); a parallel line goes on the cursor's side of the reference, at the typed distance.
fn construction_offset_at(app: &SolveApp, t: &Tool, h: Vec2) -> Option<Vec2> {
    let (across, along) = (locked(app, t, "Offset"), locked(app, t, "Along"));
    let typed = across.is_some() || along.is_some();
    match t.cmd {
        // Classic: a distance on the cursor's side, as before #15618.
        "sketch.construction_line.horizontal" if t.classic => Some(Vec2::new(h.x, sign(h.y) * across?)),
        "sketch.construction_line.vertical" if t.classic => Some(Vec2::new(sign(h.x) * across?, h.y)),
        "sketch.construction_line.horizontal" if typed => Some(Vec2::new(along.unwrap_or(h.x), across.unwrap_or(h.y))),
        "sketch.construction_line.vertical" if typed => Some(Vec2::new(across.unwrap_or(h.x), along.unwrap_or(h.y))),
        "sketch.construction_line.parallel" => {
            let distance = across?;
            let (a, b) = reference_line(app, t.picks.first()?)?;
            let dir = (b - a).normalized()?;
            let normal = dir.perp();
            let foot = a + dir * ((h - a).dot(dir));
            Some(foot + normal * (sign(normal.dot(h - a)) * distance))
        }
        _ => None,
    }
}

/// The offset box: the distance from the reference, beside that measurement.
fn construction_offset_live(app: &SolveApp, t: &Tool, e: Vec2, px: f64) -> Option<Vec<(f64, Vec2)>> {
    let off = 20.0 * px;
    match t.cmd {
        "sketch.construction_line.horizontal" => Some(vec![(e.y, Vec2::new(e.x + off, e.y * 0.5))]),
        "sketch.construction_line.vertical" => Some(vec![(e.x, Vec2::new(e.x * 0.5, e.y + off))]),
        "sketch.construction_line.parallel" => {
            let (a, b) = reference_line(app, t.picks.first()?)?;
            let dir = (b - a).normalized()?;
            let foot = a + dir * ((e - a).dot(dir));
            Some(vec![((e - foot).len(), (foot + e) * 0.5 + dir * off)])
        }
        _ => None,
    }
}

/// Length, and Offset once that distance has a reference. A parallel offset waits for the picked
/// line. After the start of a typed length, the offset box steps aside: the next click picks the
/// side, and a box on that click would take it.
fn boxes_now(t: &Tool) -> Vec<DimBox> {
    let mut boxes = boxes_for(t.cmd, t.pts.len());
    if let (Some(diameter), true) = (t.radial, has_radial_box(t.cmd)) {
        for b in boxes.iter_mut().filter(|b| matches!(b.label, "Diameter" | "Radius")) {
            b.label = if diameter { "Diameter" } else { "Radius" };
        }
    }
    // The 3-Point Arc's Radius and Sweep boxes belong to its tangent mode (#20719).
    if t.cmd == "sketch.arc.three_point" && !t.arc_modes {
        boxes.clear();
    }
    if t.cmd == "sketch.construction_line.parallel" && input_stage(t) == 0 || !t.pts.is_empty() {
        boxes.retain(|b| b.label != "Offset");
    }
    // The classic tools keep the Length box from the start and have no Along box.
    if t.classic {
        boxes.retain(|b| b.label != "Along");
        return boxes;
    }
    // A construction line has a Length box only while a segment is drawn, after its first click:
    // the Sketch Palette says whether it is infinite (#15618).
    if solidcraft_engine::cmd::construction_line_mode(t.cmd).is_some() && (t.pts.is_empty() || !crate::sketch_construction::segment(t)) {
        boxes.retain(|b| b.label != "Length");
    }
    // Where along the line it starts matters only to a segment, before its first click.
    if !t.pts.is_empty() || !crate::sketch_construction::segment(t) {
        boxes.retain(|b| b.label != "Along");
    }
    boxes
}

/// Make the tool's boxes match its stage (new boxes when a point was placed, or a reference was picked).
pub fn sync(t: &mut Tool) {
    let stage = t.pts.len();
    let want = boxes_now(t);
    let labels_differ = t.dims.len() != want.len() || t.dims.iter().zip(&want).any(|(a, b)| a.label != b.label);
    if t.dims_stage != stage || labels_differ {
        if t.pts.len() == t.dims_stage.saturating_add(1)
            && matches!(
                t.cmd,
                "sketch.arc.center_point"
                    | "sketch.ellipse"
                    | "sketch.rectangle.edge_center"
                    | "sketch.rectangle.three_point"
                    | "sketch.slot.center_to_center"
                    | "sketch.slot.overall"
                    | "sketch.slot.center_point"
                    | "sketch.slot.arc_center"
            )
        {
            t.dim_history.extend(t.dims.iter().filter(|dimension| is_typed(dimension)).cloned());
        } else if t.pts.len() <= t.dims_stage || t.cmd == "sketch.line" {
            t.dim_history.clear();
        }
        let before = std::mem::replace(&mut t.dims, want);
        let construction = solidcraft_engine::cmd::construction_line_mode(t.cmd).is_some();
        if construction && (t.pts.len() == t.dims_stage.saturating_add(1) || before.iter().any(|b| b.locked)) {
            // A length or offset typed before the start click is still that value after it.
            for b in &mut t.dims {
                if let Some(kept) = before.iter().find(|old| old.label == b.label && old.locked) {
                    *b = kept.clone();
                }
            }
            // The offset box steps aside while a length waits for its side click, so that click
            // is not swallowed. The typed distance still shifts the segment.
            for old in before.iter().filter(|b| b.locked && b.label == "Offset") {
                if t.dims.iter().all(|b| b.label != "Offset") && t.dim_history.iter().all(|b| b.label != "Offset") {
                    t.dim_history.push(old.clone());
                }
            }
        }
        t.dims_stage = t.pts.len();
        // Before the first click, the box waits for a digit: letters stay tool shortcuts.
        t.dims_focus = !t.dims.is_empty() && !(construction && t.pts.is_empty());
    }
}

/// Clear a shape's input immediately, including when another first point arrives before redraw.
pub fn reset(t: &mut Tool) {
    t.dims.clear();
    t.dim_history.clear();
    t.dims_stage = usize::MAX;
    t.dims_focus = false;
    t.square = false;
    t.radial = None;
}

/// After a draw-drag press that only placed the first point, a short release (or one that lands
/// on the same sketch point, #8899) must keep the stage-1 value boxes rather than wiping them
/// with [`reset`] and waiting for the next frame to rebuild them.
pub fn keep_stage_one(t: &mut Tool) {
    if t.pts.len() != 1 {
        return;
    }
    if t.dims_stage != 1 || t.dims.is_empty() {
        t.dim_history.clear();
        t.dims = boxes_for(t.cmd, 1);
        t.dims_stage = 1;
    }
    t.dims_focus = !t.dims.is_empty();
}

pub fn has_locked(t: &Tool, label: &str) -> bool {
    t.dims.iter().chain(&t.dim_history).any(|dimension| is_typed(dimension) && dimension.label == label)
}

/// Original expressions, rather than sampled numbers, become the shape's permanent dimensions.
pub fn dimensions(t: &Tool) -> Value {
    let values = t
        .dim_history
        .iter()
        .chain(&t.dims)
        // An empty box means "not typed": draw freely with no permanent dimension (#28157, #17052).
        .filter(|dimension| is_typed(dimension) && is_dimension(t, dimension.label))
        .map(|dimension| (dimension.label.to_ascii_lowercase().replace(' ', "_"), json!(dimension.value)))
        .collect::<serde_json::Map<_, _>>();
    Value::Object(values)
}

/// Invalid values stay in the current field, so users can correct them before another stage.
pub fn validate(app: &SolveApp, t: &Tool) -> Result<(), String> {
    for dimension in t.dim_history.iter().chain(&t.dims).filter(|dimension| is_typed(dimension)) {
        if dimension.value.len() > 4096 {
            return Err(format!("{} expression is too long", dimension.label));
        }
        if let Some((name, rhs)) = definition(&dimension.value) {
            if !is_dimension(t, dimension.label) {
                return Err(format!("{}: only a box that becomes a dimension can define `{name}`; type the value alone", dimension.label));
            }
            if rhs.is_empty() {
                return Err(format!("{}: `{name} =` needs a value after the `=`", dimension.label));
            }
        }
        let value = eval(&app.session.doc, &dimension.value, dimension.kind).map_err(|error| format!("{}: {error}", dimension.label))?;
        if !value.is_finite() || value.abs() > 1e9 {
            return Err(format!("{} must be finite and within the model's size limits", dimension.label));
        }
        match dimension.label {
            "Angle" => {}
            // A horizontal or vertical construction line's X and Y are coordinates: zero is on the
            // axis, a negative value on its other side (#15618).
            "Along" | "Offset" if !t.classic && matches!(t.cmd, "sketch.construction_line.horizontal" | "sketch.construction_line.vertical") => {}
            "Sweep" if t.cmd == "sketch.slot.arc_center" && value <= 0.0 => {
                return Err("Arc slot Sweep must be greater than zero and less than 360 degrees".into());
            }
            "Sweep" if value.abs() > 1e-9 && value.abs() < std::f64::consts::TAU - 1e-9 => {}
            "Sweep" => return Err("Sweep must lie strictly between -360 and 360 degrees, and cannot be zero".into()),
            "Sides" if (3.0..=200.0).contains(&value) && value.fract() == 0.0 => {}
            "Sides" => return Err("Sides must be an integer from 3 to 200".into()),
            "Rho" if value > 1e-6 && value < 1.0 - 1e-6 => {}
            "Rho" => return Err("Rho must lie strictly between 0 and 1 (below 0.5 an ellipse, 0.5 a parabola, above 0.5 a hyperbola)".into()),
            _ if value > 1e-9 => {}
            _ => return Err(format!("{} must be positive", dimension.label)),
        }
    }
    if t.cmd == "sketch.arc.three_point"
        && let (Some(start), Some(end)) = (t.pts.first(), t.pts.get(1))
    {
        let chord = start.0.dist(end.0);
        let (radius, sweep) = (radius_of(app, t), locked(app, t, "Sweep"));
        if radius.is_some_and(|r| r * 2.0 < chord - 1e-9) {
            return Err("Radius must be at least half the distance between the arc's ends".into());
        }
        if sweep.is_some_and(|sw| !(sw > 1e-9 && sw < std::f64::consts::TAU - 1e-9)) {
            return Err("Sweep must be greater than zero and less than 360 degrees".into());
        }
        if let (Some(r), Some(sw)) = (radius, sweep)
            && (2.0 * r * (sw * 0.5).det_sin() - chord).abs() > 1e-6 * (1.0 + chord)
        {
            return Err("Radius and Sweep do not fit the distance between the arc's ends: type one of them".into());
        }
    }
    if t.cmd == "sketch.slot.overall"
        && let (Some(length), Some(width)) = (locked(app, t, "Length"), locked(app, t, "Width"))
        && length <= width
    {
        return Err("Overall slot Length must exceed Width".into());
    }
    Ok(())
}

/// The corner radius a rounded rectangle from `a` to `b` gets: the typed Radius, or a fifth of
/// the shorter side.
pub fn rounded_radius(app: &SolveApp, t: &Tool, a: Vec2, b: Vec2) -> f64 {
    locked(app, t, "Radius").unwrap_or_else(|| 0.2 * (b.x - a.x).abs().min((b.y - a.y).abs()))
}

/// The radius to send with the rounded rectangle: the typed expression (it becomes the radius
/// parameter as written, "d1 / 2" included), or the default as a number.
///
/// The command reads a text without a unit in mm; typed here it is in the design's unit, as the
/// preview draws it.
pub fn rounded_radius_value(app: &SolveApp, t: &Tool, a: Vec2, b: Vec2) -> Value {
    match t.dims.iter().chain(&t.dim_history).find(|d| d.label == "Radius" && is_typed(d)) {
        Some(d) => json!(sent_length(app, &d.value)),
        None => json!(rounded_radius(app, t, a, b)),
    }
}

/// A length typed in a box as its command takes it: `1/4` as `(1/4) * 1 in` in an inch design. One
/// beside a parameter goes as typed: the command reads that in the design's unit. So does any on a
/// drawing sheet, which is in mm.
pub(crate) fn sent_length(app: &SolveApp, text: &str) -> String {
    if app.session.sheet_sketching() { text.to_string() } else { crate::length_input::expression(&app.session.doc, text, ValueKind::Length) }
}

/// A locked box value by label (for the polygon side count).
pub fn locked_value(app: &SolveApp, t: &Tool, label: &str) -> Option<f64> {
    locked(app, t, label)
}

/// The expression typed into a locked value box, kept verbatim for a command parameter.
pub(crate) fn locked_expression<'a>(t: &'a Tool, label: &str) -> Option<&'a str> {
    t.dims.iter().chain(&t.dim_history).find(|dimension| dimension.label == label && is_typed(dimension)).map(|dimension| dimension.value.as_str())
}

/// Give the keyboard back to the box it was in, after a click in another panel took it (#2927).
/// The box that owned the keyboard is still the one that had it last frame; the active tool must
/// still show its boxes, so a finished or restarted shape is left alone.
pub fn restore_box_focus(app: &SolveApp, ctx: &egui::Context) {
    let Some(count) = app.tool.as_ref().map(|t| t.dims.len()) else { return };
    let holder = ctx.memory(|memory| (0..count).map(|i| egui::Id::unique(("sc_dim", i))).find(|id| memory.had_focus_last_frame(*id)));
    if let Some(id) = holder {
        ctx.memory_mut(|memory| memory.request_focus(id));
    }
}

/// Draw the boxes of the active tool next to what they measure. Enter places the point.
pub fn show(app: &mut SolveApp, ui: &mut egui::Ui, proj: &Proj) {
    // Esc in a box ends the shape (the box had the keyboard, so the shortcut didn't see it).
    let in_box =
        app.tool.as_ref().is_some_and(|t| (0..t.dims.len()).any(|i| ui.ctx().memory(|m| m.had_focus_last_frame(egui::Id::unique(("sc_dim", i))))));
    if in_box && app.viewport.context_menu.is_none() && !app.esc_handled && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.esc_handled = true;
        if !crate::snap_cycle::release(app) {
            crate::tools::finish(app);
            return;
        }
        // Only the held snap is let go: the box keeps the keyboard Esc took from it.
        if let Some(t) = app.tool.as_mut() {
            t.dims_focus = true;
        }
    }
    let Some(mut t) = app.tool.take() else { return };
    // Undo/Redo triggered outside the viewport (for example the Undo button) still leaves a line
    // or tangent arc chain pointing at the removed curve's end until `rejoin` updates `pts`.
    crate::sketch_line_arc::rejoin(app, &mut t);
    // A pick whose curve the Undo button took away goes before the boxes are decided (#23086).
    if crate::sketch_tools::drop_gone_picks(app, &mut t) {
        app.set_tool_hint(crate::tools::hint(t.cmd));
    }
    t.classic = app.preferences.construction_line_classic;
    t.arc_modes = app.preferences.sketch_arc_tangent_snap;
    sync(&mut t);
    let place = if t.dims.is_empty() { None } else { boxes(app, ui, proj, &mut t) };
    let fixed = fixed(app);
    if t.classic {
        crate::sketch_construction::line_type_switch(ui, &mut t, fixed);
    }
    rectangle_switch(ui, &mut t, fixed);
    app.tool = Some(t);
    if let Some(p) = place {
        crate::tools::place(app, (p, None));
        crate::snap_cycle::release(app);
    }
}

thread_local! {
    static LAST_RECTANGLE_ROTATABLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a rectangle tool starts drawing rectangles that can be turned: the choice last made on
/// its switch while the app runs, else Fixed.
pub(crate) fn last_rectangle_rotatable() -> bool {
    LAST_RECTANGLE_ROTATABLE.with(std::cell::Cell::get)
}

/// The value boxes stand in one fixed place instead of beside the shape (Preferences › Sketch ›
/// Dimension values: In a window, #20014).
fn fixed(app: &SolveApp) -> bool {
    app.preferences.dimension_input == crate::prefs::DimensionInput::Window
}

/// The value box a tool's switch goes under: the one labelled `label`, or the last one while the
/// boxes stand under each other in their fixed place (`fixed`).
pub(crate) fn switch_box(ctx: &egui::Context, t: &Tool, label: &str, fixed: bool) -> Option<egui::Rect> {
    let own = t.dims.iter().position(|b| b.label == label)?;
    let i = if fixed { t.dims.len().saturating_sub(1) } else { own };
    ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", i))))
}

/// The 2-Point and Center Rectangle tools' Fixed/Can turn switch under the Width box (#21467). Can
/// turn holds the sides parallel and perpendicular with only the bottom one horizontal, so
/// deleting that constraint turns the rectangle; Fixed keeps each side horizontal or vertical. It
/// belongs to the tool alone, as the construction line tools' Construction/Normal switch does.
fn rectangle_switch(ui: &mut egui::Ui, t: &mut Tool, fixed: bool) {
    if !matches!(t.cmd, "sketch.rectangle.two_point" | "sketch.rectangle.center") {
        return;
    }
    let Some(width_box) = switch_box(ui.ctx(), t, "Width", fixed) else { return };
    let tokens = Tokens::get();
    let options = [tr!("sketch.rectangle.fixed"), tr!("sketch.rectangle.can_turn")];
    let mut selected = usize::from(t.rotatable);
    let frame = crate::ui_kit::Container::popup_frame(ui.style()).inner_margin(egui::Margin::same(1)).fill(tokens.panel);
    crate::ui_kit::Container::new(ui.ctx(), crate::ui_kit::Surface::Canvas)
        .area(egui::Id::unique("sc_rectangle_switch"))
        .fixed_pos(width_box.left_bottom() + egui::vec2(0.0, tokens.space_2))
        .order(egui::Order::Background)
        .show(ui.ctx(), |ui| {
            crate::ui_kit::Container::show_backing(ui, frame, |ui| {
                let segments = crate::ui_kit::Segments {
                    targets: &["rectangle_switch:fixed", "rectangle_switch:can_turn"],
                    small: true,
                    intrinsic: true,
                    compact: true,
                    ..Default::default()
                };
                if crate::ui_kit::segmented(ui, &mut selected, &options, segments) {
                    t.rotatable = selected == 1;
                    LAST_RECTANGLE_ROTATABLE.with(|last| last.set(t.rotatable));
                }
            });
        });
}

fn boxes(app: &SolveApp, ui: &mut egui::Ui, proj: &Proj, t: &mut Tool) -> Option<Vec2> {
    let tk = Tokens::get();
    let sid = app.session.active_sketch?;
    let st = crate::open_meshing::session_world(&app.session);
    let plane = st.sketch(sid)?.plane;
    // When the pointer is over the value box itself after releasing on a shared centre (#8899),
    // the tool may have no hover for a frame: still show the boxes from the first point.
    let hover = t.hover.clone().or_else(|| t.pts.last().map(|(p, id)| (*p + Vec2::X, id.clone())));
    let e = shown(app, t, hover.as_ref()?);
    let px = 2.0 * app.cam.half_height() / f64::from(proj.rect.height().max(1.0));
    let lv = radial_live(t, live(app, t, e, px));
    // The 3-Point Arc's centre, a small cross while its third point is placed, in the arc's
    // tangent mode only. Only a marker: no geometry is added (#20719).
    if t.cmd == "sketch.arc.three_point"
        && t.arc_modes
        && let (Some(start), Some(end)) = (t.pts.first(), t.pts.get(1))
        && let Some((centre, _, _)) = three_point_circle(start.0, end.0, e)
        && let Some(at) = proj.to_screen(plane.to_world(centre))
        && at.is_finite()
    {
        let stroke = egui::Stroke::new(1.5, tk.rubber_band);
        let arm = 5.0;
        ui.painter().line_segment([at - vec2(arm, 0.0), at + vec2(arm, 0.0)], stroke);
        ui.painter().line_segment([at - vec2(0.0, arm), at + vec2(0.0, arm)], stroke);
        crate::scenario::publish_count("arc_centre_marker", 1.0);
        // Dotted lines from the centre to the ends it lines up with.
        let guides = centre_guides(centre, [start.0, end.0], 3.0 * px);
        for (from, to) in &guides {
            if let (Some(a), Some(b)) = (proj.to_screen(plane.to_world(*from)), proj.to_screen(plane.to_world(*to))) {
                ui.painter().extend(crate::ui_kit::dashed_line(&[a, b], ui.painter().clip_rect(), egui::Stroke::new(1.0, tk.rubber_band), 2.0, 3.0));
            }
        }
        crate::scenario::publish_count("arc_centre_guides", guides.len() as f64);
    }
    let focus = std::mem::take(&mut t.dims_focus);
    // Egui processes ordinary Tab navigation before these floating text edits are drawn.
    // Remember the box that owned the keyboard and restore a focus within this tool after
    // drawing, so the last dimension wraps to the first rather than reaching the panels.
    let tab = ui.input(|input| {
        input.raw.events.iter().find_map(|event| match event {
            egui::Event::Key { key: egui::Key::Tab, pressed: true, modifiers, .. } if !modifiers.ctrl && !modifiers.alt && !modifiers.command => {
                Some(modifiers.shift)
            }
            _ => None,
        })
    });
    let source = tab.and_then(|_| {
        ui.ctx().memory(|memory| {
            (0..t.dims.len())
                .find(|i| memory.had_focus_last_frame(egui::Id::unique(("sc_dim", i))))
                .or_else(|| (0..t.dims.len()).find(|i| memory.has_focus(egui::Id::unique(("sc_dim", i)))))
        })
    });
    if source.is_some() {
        // Also cancel navigation on the first focused frame, before the text edit's focus
        // filter has been installed (e.g. immediately repeated keyboard input).
        ui.ctx().memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    }
    // A box shown for the first time is laid out once unseen, and loses the keyboard it was just
    // given there (a digit that turns grey coordinates into boxes, #15618): give it back now.
    let refocus = egui::Id::unique("sc_dim_refocus");
    if let Some(id) = ui.ctx().data_mut(|d| d.remove_temp::<Option<egui::Id>>(refocus)).flatten() {
        ui.ctx().memory_mut(|m| m.request_focus(id));
    }
    let mut completed = false;
    let mut any_focused = false;
    let layout = app.viewport.layout.as_ref();
    let view =
        layout.map(|l| l.drawable).filter(|r| r.is_finite() && r.is_positive()).map(|view| Room::new(view, layout.and_then(|l| l.usable.as_ref())));
    let field_frame = Container::popup_frame(ui.style()).inner_margin(egui::Margin::symmetric(tk.space_3 as i8, 1));
    let construction = solidcraft_engine::cmd::construction_line_mode(t.cmd).is_some();
    // A construction line's untyped length is infinite, unless it is a segment drawn to the
    // pointer (#15066).
    let segment_length = if construction { hover.as_ref().and_then(|h| crate::sketch_construction::pointer_segment_length(app, t, h)) } else { None };
    for (b, (v, _)) in t.dims.iter_mut().zip(&lv) {
        if !b.locked {
            // A construction line's Length box holds no value until the user types one: an
            // unset length keeps the line infinite, and the box shows the ∞ as its placeholder
            // (#17052), so a typed size is the whole value. A segment drawn to the pointer
            // shows the length a click would give it (#15066).
            b.value = match (construction && b.label == "Length", segment_length) {
                (true, Some(length)) => fmt(app, b.label, b.kind, length),
                (true, None) => String::new(),
                _ => fmt(app, b.label, b.kind, *v),
            };
        }
    }
    let sizes: Vec<_> = t
        .dims
        .iter()
        .map(|b| crate::ui_kit::placement_field_content_size(ui, &b.value) + vec2(2.0 * tk.form_inset, 0.0) + field_frame.total_margin().sum())
        .collect();
    // In their fixed place the boxes stand under each other, each with its name before it: away
    // from the shape nothing else says which value is which (#20014).
    let names: Option<Vec<_>> = fixed(app).then(|| {
        let font = egui::FontId::proportional(tk.font_small);
        t.dims.iter().map(|b| ui.painter().layout_no_wrap(solidcraft_ui_text::tr_label(b.label).to_string(), font.clone(), tk.dialog_label)).collect()
    });
    let name_width = names.iter().flatten().map(|name| name.size().x).fold(0.0, f32::max);
    let fixed_positions = names.as_ref().map(|_| fixed_input_positions(&sizes, name_width + tk.space_4, view, proj.rect, tk.space_12));
    // Rectangle dimensions belong to their edges, not to the pointer. Keep them near
    // those anchors when a border or panel leaves no room at the preferred position.
    let rectangle_positions = if matches!(t.cmd, "sketch.rectangle.two_point" | "sketch.rectangle.center" | "sketch.rectangle.rounded") {
        let anchors: Option<Vec<_>> = lv.iter().map(|(_, at)| proj.to_screen(plane.to_world(*at)).map(|p| p + vec2(-34.0, -11.0))).collect();
        anchors.map(|anchors| rectangle_input_positions(&anchors, &sizes, view, ui.ctx().pointer_latest_pos()))
    } else {
        None
    };
    // Polygon values used to sit inside the radius, so both boxes covered a small polygon
    // and each other. Place them together outside its projected outline, in screen space:
    // their separation must not shrink with the shape or a tilted sketch plane.
    let polygon_positions = if matches!(t.cmd, "sketch.polygon.inscribed" | "sketch.polygon.circumscribed" | "sketch.polygon.edge") {
        let corners = crate::tools::polygon_outline(t, e, locked(app, t, "Sides").unwrap_or(6.0))
            .unwrap_or_else(|| t.pts.iter().map(|p| p.0).chain(std::iter::once(e)).collect());
        let points: Vec<_> = corners.iter().filter_map(|p| proj.to_screen(plane.to_world(*p))).collect();
        let bounds = egui::Rect::from_points(&points);
        bounds.is_finite().then(|| polygon_input_positions(bounds, &sizes, view, tk.space_8, ui.ctx().pointer_latest_pos()))
    } else {
        None
    };
    // Where each box would sit, then moved apart in screen space: a tilted view pulls boxes that
    // are apart in the sketch together on the screen (#10543).
    let anchored: Vec<Option<Pos2>> = (0..t.dims.len())
        .map(|i| {
            let (_, at) = lv.get(i).copied()?;
            let sp = proj.to_screen(plane.to_world(at))?;
            Some(in_view(sp + vec2(-34.0, -11.0), view, ui.ctx().pointer_latest_pos()))
        })
        .collect();
    let apart = apart(&anchored, view);
    // Line inputs need screen-space clearance: a fixed sketch-space offset can leave a
    // wide field over a vertical line, especially when the whole preview is short.
    let line_positions = if matches!(t.cmd, "sketch.line" | "sketch.line.midpoint") {
        t.pts.last().and_then(|(point, _)| {
            let start = if t.cmd == "sketch.line.midpoint" { *point * 2.0 - e } else { *point };
            let start = proj.to_screen(plane.to_world(start))?;
            let end = proj.to_screen(plane.to_world(e))?;
            if !start.is_finite() || !end.is_finite() || !(end - start).length().is_finite() {
                return None;
            }
            Some(line_inputs_off_pointer([start, end], &sizes, view, tk.space_8, ui.ctx().pointer_latest_pos()))
        })
    } else {
        None
    };
    // Before a horizontal or vertical construction line's first click, its coordinates sit where
    // the Line tool shows the pointer's, in grey (#15618). A typed digit turns the ones that place
    // the line into boxes there, in X, Y order; one that does not (along an infinite line) stays
    // grey.
    let coords = construction
        && !t.classic
        && t.pts.is_empty()
        && matches!(t.cmd, "sketch.construction_line.horizontal" | "sketch.construction_line.vertical");
    let mut coord_pos: Vec<Option<egui::Pos2>> = vec![None; t.dims.len()];
    let mut quiet = false;
    let active = (0..t.dims.len()).any(|i| t.dims[i].locked || ui.ctx().memory(|m| m.has_focus(box_id(i))));
    if coords
        && let Some(h) = hover.as_ref()
        && let Some(sp) = proj.to_screen(plane.to_world(h.0))
    {
        let start = crate::tool_cursor::readout_at(ui.painter(), proj.rect, sp);
        let point = effective(app, t, h.0);
        let font = egui::FontId::proportional(tk.font_small);
        let grey = Tokens::view().text_dim;
        if active {
            let roles = if t.cmd == "sketch.construction_line.vertical" {
                [("X", "Offset", point.x), ("Y", "Along", point.y)]
            } else {
                [("X", "Along", point.x), ("Y", "Offset", point.y)]
            };
            let mut x = start.x;
            // Letters and grey values centred on the boxes' height.
            let mid = start.y + (crate::ui_kit::placement_field_content_size(ui, "0") + field_frame.total_margin().sum()).y * 0.5;
            // Keep editable dimension fields, but hide passive coordinates when disabled. With the
            // fields in one place only the passive coordinate stays beside the pointer.
            let show_passive = app.preferences.sketch_cursor_coordinates;
            let stays = |label: &str| if t.dims.iter().any(|b| b.label == label) { fixed_positions.is_none() } else { show_passive };
            for (k, (axis, label, value)) in roles.into_iter().filter(|(_, label, _)| stays(label)).enumerate() {
                if k > 0 {
                    x += tk.space_8;
                }
                // Each value with its axis letter before it, as X, Y value pairs are named in the
                // app's dialogs (`value_pair`).
                let letter = ui.painter().text(egui::pos2(x, mid), egui::Align2::LEFT_CENTER, axis, font.clone(), tk.dialog_label);
                x = letter.right() + tk.space_3;
                match t.dims.iter().position(|b| b.label == label) {
                    Some(i) => {
                        coord_pos[i] = Some(egui::pos2(x, start.y));
                        let size = crate::ui_kit::placement_field_content_size(ui, &t.dims[i].value)
                            + vec2(2.0 * tk.form_inset, 0.0)
                            + field_frame.total_margin().sum();
                        x += size.x + tk.space_2;
                    }
                    None => {
                        let text = crate::prefs::show_mm(app, value, 1);
                        let shown = ui.painter().text(egui::pos2(x, mid), egui::Align2::LEFT_CENTER, text, font.clone(), grey);
                        crate::scenario::publish_rect("viewport:readout", shown);
                        x = shown.right();
                    }
                }
            }
        } else {
            if app.preferences.sketch_cursor_coordinates {
                let shown = crate::sketch_cursor_readout::paint(ui.painter(), start, crate::sketch_cursor_readout::text(app, point));
                crate::scenario::publish_rect("viewport:readout", shown);
            }
            quiet = true;
        }
    }
    // Restore keyboard focus to the primary box if a stage > 0 tool lost focus without a dialog,
    // menu, or another widget claiming it (for example after Undo, a toolbar button, or Enter on
    // an invalid expression).
    let unclaimed_stage_focus = !t.pts.is_empty()
        && !t.dims.is_empty()
        && source.is_none()
        && ui.ctx().memory(|m| m.focused().is_none())
        // A save hands the keyboard back to the box it took it from.
        && !crate::ui_kit::typed_left(ui.ctx())
        && !egui::Popup::is_any_open(ui.ctx())
        && !crate::ui_kit::Menu::any_open(ui.ctx())
        && app.viewport.context_menu.is_none()
        && app.dialog.is_none()
        && !app.ui.palette_open
        && !app.prefs_window.shell.open
        && ui.ctx().memory(|m| m.top_modal_layer().is_none());
    let focus = focus || unclaimed_stage_focus;
    for (i, b) in t.dims.iter_mut().enumerate() {
        if quiet {
            continue;
        }
        let Some((_, at)) = lv.get(i).copied() else { continue };
        let Some(sp) = proj.to_screen(plane.to_world(at)) else { continue };
        let id = egui::Id::unique(("sc_dim", i));
        let has_focus = ui.ctx().memory(|m| m.has_focus(id));
        // What the box shows: the expression the user typed, or the ∞ of an untouched
        // construction line's Length. The ∞ is a placeholder, not a value in the box (#17052).
        let mut text = b.value.clone();
        if construction && b.label == "Length" && text.is_empty() {
            text = INFINITE.to_owned();
        }
        // A key that moves the caret (Left, Right, Home, End) in a box that follows the cursor
        // keeps its value where it is, so the caret can move into it and the user can add to
        // it (`50.00` then `-5`); otherwise the next frame selects the whole text again and
        // typing replaces it (#20607).
        if has_focus
            && !b.locked
            && !b.value.is_empty()
            && ui.input(|input| {
                [egui::Key::ArrowLeft, egui::Key::ArrowRight, egui::Key::Home, egui::Key::End].into_iter().any(|key| input.key_pressed(key))
            })
        {
            b.locked = true;
        }
        // While a box follows the cursor its whole text is selected, so typing replaces it.
        if (has_focus || (focus && i == 0)) && !b.locked {
            let mut s = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
            let n = text.chars().count();
            s.cursor.set_char_range(Some(egui::text_selection::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
            s.store(ui.ctx(), id);
        }
        let pos = coord_pos[i].unwrap_or_else(|| {
            fixed_positions
                .as_ref()
                .or(line_positions.as_ref())
                .or(polygon_positions.as_ref())
                .or(rectangle_positions.as_ref())
                .and_then(|positions| positions.get(i).copied())
                .or(apart.get(i).copied().flatten())
                .unwrap_or_else(|| in_view(sp + vec2(-34.0, -11.0), view, ui.ctx().pointer_latest_pos()))
        });
        // Background: under Preferences and Report a bug (#9016), like canvas value boxes.
        Container::new(ui.ctx(), Surface::Canvas).area(egui::Id::unique(("sc_dim_area", i))).fixed_pos(pos).order(egui::Order::Background).show(
            ui.ctx(),
            |ui| {
                let fill = if is_typed(b) { tk.accent_soft } else { tk.panel };
                Container::show_backing(ui, field_frame.fill(fill), |ui| {
                    let r = match names.as_ref().and_then(|names| names.get(i)) {
                        Some(name) => {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = tk.space_4;
                                let height = crate::ui_kit::placement_field_content_size(ui, &text).y;
                                let (at, _) = ui.allocate_exact_size(vec2(name_width, height), egui::Sense::hover());
                                let at = egui::Align2::LEFT_CENTER.anchor_size(at.left_center(), name.size());
                                ui.painter().galley(at.min, name.clone(), tk.dialog_label);
                                crate::ui_kit::placement_field(ui, id, &mut text, b.label)
                            })
                            .inner
                        }
                        None => crate::ui_kit::placement_field(ui, id, &mut text, b.label),
                    };
                    // A completion gets first use of forward Tab. Shift+Tab always moves back;
                    // the box reached by egui's generic traversal must not complete its text.
                    let changed = (source.is_none() || (source == Some(i) && tab != Some(true))) && crate::params_dialog::complete(ui, &r, &mut text);
                    completed |= changed && source == Some(i);
                    if r.changed() || changed {
                        // The ∞ is a placeholder: what the user typed is the whole value, and a
                        // cleared box is the infinite length again (#17052).
                        b.value = text.replace(INFINITE, "");
                        b.locked = true;
                        if !b.value.trim().is_empty() && matches!(b.label, "Width" | "Height") && crate::tool_modifiers::square_rectangle() {
                            t.square = true;
                        }
                    }
                    crate::ui_kit::note_typed_expression(&r, &b.value);
                    // Leaving a cleared box returns it to following the cursor, except for a
                    // construction Length where empty means infinite (#17052, #28157).
                    if r.lost_focus() && b.locked && b.value.trim().is_empty() && !(construction && b.label == "Length") {
                        b.locked = false;
                    }
                    if focus && i == 0 {
                        r.request_focus();
                    }
                    // `Response::has_focus` is false while the window is not the focused one, which
                    // would drop a script's Enter (`ui.key`) sent from another window.
                    any_focused |= ui.memory(|m| m.has_focus(r.id)) || r.has_focus() || r.lost_focus() || focus;
                    // A newly activated field receives focus inside this sizing pass too.
                    // Preserve that request until the area becomes visible.
                    if (has_focus || (focus && i == 0)) && ui.is_sizing_pass() {
                        ui.ctx().data_mut(|d| d.insert_temp(refocus, Some(id)));
                    }
                });
            },
        );
    }
    if let Some(source) = source
        && !completed
    {
        let next = if tab == Some(true) { (source + t.dims.len() - 1) % t.dims.len() } else { (source + 1) % t.dims.len() };
        let id = egui::Id::unique(("sc_dim", next));
        if let Some(dimension) = t.dims.get(next) {
            let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(dimension.value.chars().count()),
            )));
            state.store(ui.ctx(), id);
        }
        ui.ctx().memory_mut(|memory| memory.request_focus(id));
    }
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    // A box waiting before the first click only places on Enter once it has the keyboard.
    let nothing = ui.ctx().memory(|m| m.focused().is_none()) && !(construction && t.pts.is_empty());
    let other_focused = ui.ctx().memory(|m| m.focused().is_some_and(|id| !(0..t.dims.len()).any(|i| id == egui::Id::unique(("sc_dim", i)))));
    let eligible = any_focused || nothing || (!t.pts.is_empty() && !other_focused);
    if enter && eligible {
        let hover = t.hover.clone().or_else(|| t.pts.last().map(|(p, id)| (*p + Vec2::X, id.clone())));
        hover.map(|h| shown(app, t, &h))
    } else {
        None
    }
}

/// The boxes under each other at the top left of the room (`canvas` without one), `gap` off
/// its edges, each `sizes` with `name` more width for the name before its field. They keep this
/// place while the shape is drawn, wherever the pointer goes (#20014).
fn fixed_input_positions(sizes: &[egui::Vec2], name: f32, view: Option<Room>, canvas: egui::Rect, gap: f32) -> Vec<Pos2> {
    const APART: f32 = 2.0;
    let corner = view.map_or(canvas, |room| room.view).min + vec2(gap, gap);
    let width = sizes.iter().map(|size| size.x).fold(0.0, f32::max) + name;
    let height = sizes.iter().map(|size| size.y + APART).sum::<f32>();
    let column = egui::Rect::from_min_size(corner, vec2(width, height));
    let top = view.map_or(column, |room| room.inset(gap).clamp(column)).min;
    let mut down = 0.0;
    sizes
        .iter()
        .map(|size| {
            let pos = top + vec2(0.0, down);
            down += size.y + APART;
            pos
        })
        .collect()
}

/// Place measured rectangle fields nearest their edge anchors, keeping the pointer and
/// earlier fields clear. Use the full free region, including space beside floating panels.
fn rectangle_input_positions(anchors: &[Pos2], sizes: &[egui::Vec2], view: Option<Room>, pointer: Option<Pos2>) -> Vec<Pos2> {
    use crate::panel_runtime::{egui_rect, logical_rect, resolve_usable_region};
    use solidcraft_engine::panels::{Point, Size};

    let Some(view) = view else { return anchors.to_vec() };
    let domain = view.free.map_or_else(|| logical_rect(view.view), |free| free.domain);
    let mut obstacles = view.free.map_or_else(Vec::new, |free| free.obstacles.clone());
    if let Some(pointer) = pointer {
        obstacles.push(logical_rect(egui::Rect::from_center_size(pointer, vec2(2.0 * POINTER_GAP, 2.0 * POINTER_GAP))));
    }
    anchors
        .iter()
        .zip(sizes)
        .map(|(&anchor, &size)| {
            let wanted = egui::Rect::from_min_size(anchor, size);
            let center = wanted.center();
            let placed = resolve_usable_region(domain, &obstacles)
                .ok()
                .and_then(|free| free.place_footprint(Size { width: size.x, height: size.y }, Point { x: center.x, y: center.y }, 0.0))
                .map(egui_rect)
                .unwrap_or_else(|| view.clamp(wanted));
            obstacles.push(logical_rect(placed.expand(2.0)));
            placed.min
        })
        .collect()
}

/// Where the Line tool's measured Length and Angle fields go: [`line_input_positions`], with the
/// fields also kept off `pointer`. While the pointer rests on a field the tool has no hover and
/// the preview stays at the last point, so a field left there would take the click meant for the
/// next point (#22769). Where no placement clears the pointer, the fields go where they would
/// without one.
fn line_inputs_off_pointer(segment: [Pos2; 2], sizes: &[egui::Vec2], view: Option<Room>, gap: f32, pointer: Option<Pos2>) -> Vec<Pos2> {
    let under = |positions: &[Pos2]| {
        pointer.is_some_and(|pointer| {
            positions.iter().zip(sizes).any(|(pos, size)| egui::Rect::from_min_size(*pos, *size).expand(2.0).contains(pointer))
        })
    };
    let placed = line_input_positions(segment, sizes, view, gap, pointer);
    if under(&placed) { line_input_positions(segment, sizes, view, gap, None) } else { placed }
}

/// Keep measured Length and Angle fields clear of the projected line, each other and `pointer`
/// (when given). Opposite sides are preferred; drawing-area edges may require both fields on one
/// side. Retry first-field candidates when the second field cannot fit. Candidate count is bounded
/// for the two fields. Only if the original candidates fail, also try axis-aligned neighbors and
/// slides away from the line. An area too small to fit them can only clamp.
fn line_input_positions(segment: [Pos2; 2], sizes: &[egui::Vec2], view: Option<Room>, gap: f32, pointer: Option<Pos2>) -> Vec<Pos2> {
    let [start, end] = segment;
    let delta = end - start;
    let length = delta.length();
    let direction = if length > 0.0 { delta / length } else { vec2(1.0, 0.0) };
    let normal = vec2(-direction.y, direction.x);
    let reach = |size: egui::Vec2, axis: egui::Vec2| 0.5 * (size.x * axis.x.abs() + size.y * axis.y.abs());
    let bounds = egui::Rect::from_two_pos(start, end);
    // Segment/rectangle separation: the two screen axes and the segment's normal.
    let clear = |rect: egui::Rect| {
        let rect = rect.expand(gap * 0.5);
        !rect.intersects(bounds) || (rect.center() - start).dot(normal).abs() > reach(rect.size(), normal)
    };
    let inside = |size: egui::Vec2, center: Pos2| {
        let pos = center - size * 0.5;
        let pos = view.map_or(pos, |view| view.inset(gap * 0.5).clamp(egui::Rect::from_min_size(pos, size)).min);
        egui::Rect::from_min_size(pos, size)
    };
    // Keep the existing 60-pixel cap on the Angle input's distance from the start.
    let anchor = |i| if i == 0 { start + delta * 0.5 } else { start + direction * (length * 0.3).min(60.0) };
    let candidates = |i, size: egui::Vec2, previous: Option<egui::Rect>, repair: bool| {
        let preferred = if i == 0 { -1.0 } else { 1.0 };
        let offset = |side: f32| normal * (side * (reach(size, normal) + gap));
        let mut candidates = Vec::new();
        for side in [preferred, -preferred] {
            candidates.push(anchor(i) + offset(side));
        }
        for side in [preferred, -preferred] {
            let off = offset(side);
            candidates.push(start - direction * (reach(size, direction) + gap) + off);
            candidates.push(end + direction * (reach(size, direction) + gap) + off);
            if let Some(previous) = previous {
                let along = (previous.center() - start).dot(direction);
                let separation = reach(previous.size(), direction) + reach(size, direction) + gap;
                for distance in [-separation, separation] {
                    candidates.push(start + direction * (along + distance) + off);
                }
            }
        }
        if let Some(view) = view {
            let view = view.view;
            candidates.extend([view.left_top(), view.right_top(), view.left_bottom(), view.right_bottom()]);
        }
        let mut rects = candidates.into_iter().map(|center| inside(size, center)).collect::<Vec<_>>();
        if !repair {
            return rects;
        }
        // Clamping can move a preferred box back onto the line. Add bounded repairs
        // only after the original search fails, preserving its successful placements.
        let mut repair_seeds = rects.clone();
        if let Some(previous) = previous {
            for axis in [vec2(1.0, 0.0), vec2(0.0, 1.0)] {
                let separation = reach(previous.size(), axis) + reach(size, axis) + gap;
                for side in [-1.0, 1.0] {
                    let rect = inside(size, previous.center() + axis * (side * separation));
                    rects.push(rect);
                    repair_seeds.push(rect);
                }
            }
        }
        for rect in repair_seeds {
            // Move the box slightly instead of relaxing the clearance predicate when
            // f32 cancellation places a clamped edge exactly on the line.
            for nudge in [vec2(0.01, 0.0), vec2(-0.01, 0.0), vec2(0.0, 0.01), vec2(0.0, -0.01)] {
                rects.push(inside(size, rect.center() + nudge));
            }
            // Match clear()'s expanded-box reach; the preferred offset can rule out a feasible pair.
            for side in [-1.0, 1.0] {
                let correction =
                    side * (reach(size, normal) + gap * 0.5 * (normal.x.abs() + normal.y.abs()) + 0.01) - (rect.center() - start).dot(normal);
                for axis in [vec2(1.0, 0.0), vec2(0.0, 1.0)] {
                    let projection = axis.dot(normal);
                    if projection.abs() > 0.0001 {
                        rects.push(inside(size, rect.center() + axis * (correction / projection)));
                    }
                }
            }
        }
        rects
    };
    let usable = |rect: egui::Rect| {
        view.is_none_or(|view| view.fits(rect)) && clear(rect) && pointer.is_none_or(|pointer| !rect.expand(2.0).contains(pointer))
    };
    let mut placed: Vec<egui::Rect> = Vec::new();
    for (i, &size) in sizes.iter().enumerate() {
        let mut position = candidates(i, size, placed.last().copied(), false)
            .into_iter()
            .find(|rect| usable(*rect) && placed.iter().all(|previous| !rect.intersects(previous.expand(gap * 0.5))));
        // A good first position can block every second position in a shallow view.
        // For this two-field tool, retry the bounded first/second candidate pairs.
        if (position.is_none() || placed.iter().any(|rect| !usable(*rect)))
            && i == 1
            && let Some(&first_size) = sizes.first()
        {
            for repair in [false, true] {
                for first in candidates(0, first_size, None, repair).into_iter().filter(|rect| usable(*rect)) {
                    if let Some(second) =
                        candidates(1, size, Some(first), repair).into_iter().find(|rect| usable(*rect) && !rect.intersects(first.expand(gap * 0.5)))
                        && let Some(previous) = placed.first_mut()
                    {
                        *previous = first;
                        position = Some(second);
                        break;
                    }
                }
                if position.is_some() && placed.iter().all(|rect| usable(*rect)) {
                    break;
                }
            }
        }
        let position = position.unwrap_or_else(|| {
            let side = if i == 0 { -1.0 } else { 1.0 };
            inside(size, anchor(i) + normal * (side * (reach(size, normal) + gap)))
        });
        placed.push(position);
    }
    placed.into_iter().map(|rect| rect.min).collect()
}

/// Stack the polygon inputs beside its screen bounds. Try each side before falling back to
/// the drawing area's edge when the polygon fills the view; keep the boxes separate even then.
/// The stack also keeps off `pointer` (when given): while the pointer rests on a box the tool has
/// no hover and the preview stays tiny at the first point, so a box left there would take the
/// click meant for the polygon. Where no side clears both, the pointer is not considered.
fn polygon_input_positions(bounds: egui::Rect, sizes: &[egui::Vec2], view: Option<Room>, gap: f32, pointer: Option<Pos2>) -> Vec<Pos2> {
    let size =
        vec2(sizes.iter().map(|s| s.x).fold(0.0, f32::max), sizes.iter().map(|s| s.y).sum::<f32>() + gap * sizes.len().saturating_sub(1) as f32);
    let candidates = [
        egui::pos2(bounds.center().x - size.x * 0.5, bounds.top() - gap - size.y),
        egui::pos2(bounds.center().x - size.x * 0.5, bounds.bottom() + gap),
        egui::pos2(bounds.left() - gap - size.x, bounds.center().y - size.y * 0.5),
        egui::pos2(bounds.right() + gap, bounds.center().y - size.y * 0.5),
    ];
    let inside = |pos: Pos2| view.map_or(pos, |view| view.clamp(egui::Rect::from_min_size(pos, size)).min);
    let clear = |pos: &Pos2| !egui::Rect::from_min_size(*pos, size).intersects(bounds.expand(gap * 0.5));
    let off_pointer = |pos: &Pos2| pointer.is_none_or(|pointer| !egui::Rect::from_min_size(*pos, size).expand(2.0).contains(pointer));
    let start = candidates
        .into_iter()
        .map(inside)
        .find(|pos| clear(pos) && off_pointer(pos))
        .or_else(|| candidates.into_iter().map(inside).find(clear))
        .unwrap_or_else(|| inside(candidates[0]));
    let mut y = start.y;
    sizes
        .iter()
        .map(|size| {
            let pos = egui::pos2(start.x, y);
            y += size.y + gap;
            pos
        })
        .collect()
}

/// About the size of a value box, for keeping it in view.
pub(crate) const BOX: egui::Vec2 = egui::vec2(76.0, 24.0);

/// Whether `p` is over the active tool's own floating boxes: a value box or, with
/// `construction_line_classic`, the construction line's Construction/Normal switch. #10600: these
/// must not swallow a click that lands on a sketch point, so the viewport asks before letting one
/// take the click.
pub(crate) fn over_tool_boxes(app: &SolveApp, ctx: &egui::Context, p: egui::Pos2) -> bool {
    let Some(t) = app.tool.as_ref() else { return false };
    // Boxes in their fixed place don't come to the pointer: a click there is meant for them.
    (!fixed(app) && (0..t.dims.len()).any(|i| ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dim_area", i)))).is_some_and(|r| r.contains(p))))
        || (t.classic && ctx.memory(|m| m.area_rect(egui::Id::unique("sc_construction_switch"))).is_some_and(|r| r.contains(p)))
}

/// The boxes at `positions` (top left, `None` for one not shown) with none covering another: a
/// box that overlaps an earlier one moves below it, or above it when that leaves `view`. The
/// first box of an overlap keeps its place, so the one that follows the cursor does not jump.
fn apart(positions: &[Option<Pos2>], view: Option<Room>) -> Vec<Option<Pos2>> {
    const GAP: f32 = 2.0;
    let mut out = positions.to_vec();
    let rect = |p: Pos2| egui::Rect::from_min_size(p, BOX);
    for j in 1..out.len() {
        for i in 0..j {
            let (Some(a), Some(b)) = (out[i], out[j]) else { continue };
            if !rect(a).intersects(rect(b)) {
                continue;
            }
            let below = Pos2::new(b.x, a.y + BOX.y + GAP);
            let above = Pos2::new(b.x, a.y - BOX.y - GAP);
            let fits = |p: Pos2| view.is_none_or(|v| v.fits(rect(p)));
            out[j] = Some(if fits(below) || !fits(above) { below } else { above });
        }
    }
    out
}

/// Where a tool's value boxes may go: the drawing area, or with the panel layout its whole free
/// region. The drawing area alone is the region's largest rectangle, which can leave out open
/// space beside a panel: a box there counted as off screen and was moved away from its shape
/// (#17992).
#[derive(Clone, Copy)]
struct Room<'a> {
    view: egui::Rect,
    free: Option<&'a crate::panel_runtime::HostUsableRegion>,
    /// Kept clear around a box.
    margin: f32,
}

impl<'a> Room<'a> {
    fn new(view: egui::Rect, free: Option<&'a crate::panel_runtime::HostUsableRegion>) -> Self {
        Room { view, free, margin: 0.0 }
    }

    /// The same room with `margin` kept clear around each box.
    fn inset(self, margin: f32) -> Self {
        Room { margin, ..self }
    }

    /// Whether the box `r` is in the room.
    fn fits(&self, r: egui::Rect) -> bool {
        match self.free {
            Some(free) => free.contains_rect(crate::panel_runtime::logical_rect(r.expand(self.margin))),
            None => self.view.shrink(self.margin).contains_rect(r),
        }
    }

    /// `r` when it is in the room, else the nearest place of its size that is; pushed into the
    /// drawing area when the room has none.
    fn clamp(&self, r: egui::Rect) -> egui::Rect {
        if self.fits(r) {
            return r;
        }
        let size = solidcraft_engine::panels::Size { width: r.width(), height: r.height() };
        let centre = solidcraft_engine::panels::Point { x: r.center().x, y: r.center().y };
        if let Some(placed) = self.free.and_then(|free| free.place_footprint(size, centre, self.margin)) {
            // Already set in by the margin, at the box's own size.
            return crate::panel_runtime::egui_rect(placed);
        }
        let inner = self.view.shrink(self.margin);
        egui::Rect::from_min_size(r.min.clamp(inner.min, (inner.max - r.size()).max(inner.min)), r.size())
    }
}

/// Where a value box whose top left would be `pos` goes so it stays in the room `view`:
/// as it is when it fits; else mirrored through the pointer (a box set off the cursor, past the
/// view's edge, goes to the cursor's other side, still clear of it, #2201); else pushed inside.
/// A box that would still sit on the pointer moves beside it: there it would take the click meant
/// for the next point, and the shape would wait for Enter (#12208).
fn in_view(pos: Pos2, view: Option<Room>, pointer: Option<Pos2>) -> Pos2 {
    let Some(view) = view else { return pos };
    let fits = |p: Pos2| view.fits(egui::Rect::from_min_size(p, BOX));
    let placed = if fits(pos) {
        pos
    } else if let Some(mirrored) = pointer.map(|c| c + (c - (pos + BOX * 0.5)) - BOX * 0.5).filter(|p| fits(*p)) {
        mirrored
    } else {
        view.clamp(egui::Rect::from_min_size(pos, BOX)).min
    };
    off_pointer(placed, pointer, fits)
}

/// Gap between the pointer and a value box moved off it.
const POINTER_GAP: f32 = 12.0;

/// The most a value box spans from its top left: wider than `BOX`, as a box grows with its label
/// and value ("Radius 12.345").
const REACH: egui::Vec2 = egui::vec2(110.0, BOX.y);

/// `pos` when the box there is clear of the pointer; else the box beside the pointer (right,
/// left, below, above, the first that `fits`), keeping its other coordinate.
fn off_pointer(pos: Pos2, pointer: Option<Pos2>, fits: impl Fn(Pos2) -> bool) -> Pos2 {
    let Some(c) = pointer else { return pos };
    if !egui::Rect::from_min_size(pos, REACH).expand(2.0).contains(c) {
        return pos;
    }
    [
        egui::pos2(c.x + POINTER_GAP, pos.y),
        egui::pos2(c.x - POINTER_GAP - REACH.x, pos.y),
        egui::pos2(pos.x, c.y + POINTER_GAP),
        egui::pos2(pos.x, c.y - POINTER_GAP - REACH.y),
    ]
    .into_iter()
    .find(|p| fits(*p))
    .unwrap_or(pos)
}

#[cfg(test)]
#[path = "sketch_dims_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "sketch_typed_intent_tests.rs"]
mod typed_intent_tests;

#[cfg(test)]
#[path = "sketch_clover_ui_tests.rs"]
mod clover_ui_tests;

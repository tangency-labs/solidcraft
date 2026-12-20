//! A point cloud's trim box (#8809), dragged in the view: while the Edit Point Cloud card of a
//! cloud with a trim box is open, the box is drawn with a handle in the middle of each face.
//! Dragging a handle moves that face along its axis (Shift moves the opposite face the other
//! way, keeping the middle); the cloud is drawn trimmed as it moves, and letting go keeps the box
//! (`pointcloud.edit` with `trim`, joined to the card's one undo step).

use std::cell::RefCell;

use cad_values::Vec3;
use egui::{CursorIcon, Painter, Pos2, Stroke};
use serde_json::json;
use solidcraft_engine::doc::Mat;
use solidcraft_engine::doc::apply_point;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::point_cloud::TrimBox;
use solidcraft_engine::geom::prelude::*;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::viewport::Proj;

/// How near the pointer must be to a handle to take it (screen points).
const GRAB_PX: f32 = 8.0;
/// The thinnest a face is dragged to from the opposite one, mm.
const MIN_SIDE: f64 = 0.1;

/// A handle: the cloud's own axis (0 to 2) whose face it moves, and which face (-1 the least
/// side, 1 the greatest).
type Face = (usize, i8);

const FACES: [Face; 6] = [(0, -1), (0, 1), (1, -1), (1, 1), (2, -1), (2, 1)];

#[derive(Clone, Debug)]
struct Drag {
    /// The design the drag is in (its session's uid): cloud ids repeat across designs.
    doc: u64,
    cloud: ObjectId,
    face: Face,
    start: TrimBox,
    /// Where the handle was taken, in the design, and its axis there.
    from: Vec3,
    axis: Vec3,
    /// How far along the axis the pointer was from the handle when it took it.
    offset: f64,
    live: TrimBox,
}

thread_local! {
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
}

/// The box a drag has cloud `id`'s trim box at now, while one does.
pub(crate) fn live(id: ObjectId) -> Option<TrimBox> {
    DRAG.with(|d| d.borrow().as_ref().filter(|d| d.cloud == id).map(|d| d.live))
}

/// The cloud whose box shows handles: the one the Edit Point Cloud card is open on, when it is
/// shown and trimmed, with no dialog, tool or sketch edit. Its id, placement and box as drawn.
fn target(app: &SolveApp) -> Option<(ObjectId, Mat, TrimBox)> {
    if app.dialog.is_some() || app.tool.is_some() || app.session.active_sketch.is_some() {
        return None;
    }
    let id = app.tree.cloud_panel.as_ref()?.cloud;
    let c = solidcraft_engine::view::shown_point_clouds(&app.session).find(|c| c.id == id)?;
    let trim = live(id).or(c.trim)?;
    Some((id, c.transform, trim))
}

/// The cloud's own axis `k` in the design.
fn axis_of(m: &Mat, k: usize) -> Vec3 {
    Vec3::new(m[k][0], m[k][1], m[k][2])
}

/// The middle of `face` of the box, in the cloud's placement.
fn face_middle(t: &TrimBox, (k, side): Face) -> Vec3 {
    let mut p: [f64; 3] = std::array::from_fn(|j| (t.min[j] + t.max[j]) * 0.5);
    p[k] = if side < 0 { t.min[k] } else { t.max[k] };
    Vec3::new(p[0], p[1], p[2])
}

fn handles(app: &SolveApp, proj: &Proj) -> Option<(ObjectId, Mat, TrimBox, Vec<(Face, Pos2)>)> {
    let (id, m, t) = target(app)?;
    let at = FACES.iter().filter_map(|f| proj.to_screen(apply_point(&m, face_middle(&t, *f))).map(|p| (*f, p))).collect();
    Some((id, m, t, at))
}

fn hit(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<Face> {
    let (_, _, _, at) = handles(app, proj)?;
    crate::selection::nearest_glyph(at, pos, GRAB_PX).map(|(f, _)| f)
}

/// Is a handle under the pointer? (A click there does not change the selection.)
pub(crate) fn over(app: &SolveApp, proj: &Proj, pos: Pos2) -> bool {
    hit(app, proj, pos).is_some()
}

/// How far along the line through `from` in the direction `axis` (a unit vector) lies the point
/// nearest the pointer's ray at `pos`; `None` when the line runs along the view.
fn along(proj: &Proj, pos: Pos2, from: Vec3, axis: Vec3) -> Option<f64> {
    let (o, d) = proj.ray(pos);
    let d = d.normalized()?;
    let b = axis.dot(d);
    let square = 1.0 - b * b;
    if square.is_nan() || square <= 1e-6 {
        return None;
    }
    let w = from - o;
    let s = (b * d.dot(w) - axis.dot(w)) / square;
    s.is_finite().then_some(s)
}

/// A drag starting on a handle (true: the handles took it).
pub(crate) fn drag_start(app: &SolveApp, proj: &Proj, press: Pos2) -> bool {
    let Some(face) = hit(app, proj, press) else { return false };
    let Some((cloud, m, t, _)) = handles(app, proj) else { return false };
    let (from, axis) = (apply_point(&m, face_middle(&t, face)), axis_of(&m, face.0));
    // Taken looking straight along its axis, the handle can't be moved, but it holds the press.
    let offset = along(proj, press, from, axis).unwrap_or(0.0);
    DRAG.with(|d| *d.borrow_mut() = Some(Drag { doc: app.session.uid, cloud, face, start: t, from, axis, offset, live: t }));
    true
}

pub(crate) fn dragging() -> bool {
    DRAG.with(|d| d.borrow().is_some())
}

/// `t` with `face` moved by `by` along its axis, staying at least [`MIN_SIDE`] from the
/// opposite face; `symmetric` moves the opposite face the other way, keeping the middle.
fn follow(t: TrimBox, (k, side): Face, by: f64, symmetric: bool) -> TrimBox {
    let mut out = t;
    let middle = (t.min[k] + t.max[k]) * 0.5;
    if side < 0 {
        out.min[k] = if symmetric { (t.min[k] + by).min(middle - MIN_SIDE * 0.5) } else { (t.min[k] + by).min(t.max[k] - MIN_SIDE) };
        if symmetric {
            out.max[k] = 2.0 * middle - out.min[k];
        }
    } else {
        out.max[k] = if symmetric { (t.max[k] + by).max(middle + MIN_SIDE * 0.5) } else { (t.max[k] + by).max(t.min[k] + MIN_SIDE) };
        if symmetric {
            out.min[k] = 2.0 * middle - out.max[k];
        }
    }
    out
}

/// Follow the pointer (drawn at once; kept when the drag ends). Shift moves both faces.
pub(crate) fn drag_to(proj: &Proj, pos: Pos2, symmetric: bool) {
    DRAG.with(|d| {
        let mut d = d.borrow_mut();
        let Some(d) = d.as_mut() else { return };
        let Some(s) = along(proj, pos, d.from, d.axis) else { return };
        d.live = follow(d.start, d.face, s - d.offset, symmetric);
    });
}

/// The drag is over: the cloud keeps the box it was dragged to, in the card's one undo step. A
/// drag whose card closed, or whose design is no longer the one shown, is given up instead.
pub(crate) fn drag_end(app: &mut SolveApp) {
    let Some(d) = DRAG.with(|d| d.borrow_mut().take()) else { return };
    if d.live == d.start || d.doc != app.session.uid {
        return;
    }
    let Some(depth) = app.tree.cloud_panel.as_ref().filter(|m| m.cloud == d.cloud).map(|m| m.depth) else { return };
    if app.run("pointcloud.edit", json!({"cloud": d.cloud, "trim": [d.live.min, d.live.max]})).is_ok() && app.session.undo.len() > depth + 1 {
        let keep = app.session.undo.get(depth).cloned();
        app.session.undo.truncate(depth);
        app.session.undo.extend(keep);
    }
}

/// A drag given up (the card closed, the mode changed under it or another design came in): the
/// box goes back.
pub(crate) fn cancel() {
    DRAG.with(|d| *d.borrow_mut() = None);
}

/// The box's edges and its handles.
pub(crate) fn show(app: &SolveApp, ui: &egui::Ui, painter: &Painter, proj: &Proj, hover: Option<Pos2>) {
    let Some((_, m, t, at)) = handles(app, proj) else {
        if dragging() {
            cancel();
        }
        return;
    };
    let tk = Tokens::get();
    let corner = |i: usize| {
        let p: [f64; 3] = std::array::from_fn(|k| if i >> k & 1 == 0 { t.min[k] } else { t.max[k] });
        proj.to_screen(apply_point(&m, Vec3::new(p[0], p[1], p[2])))
    };
    // Each edge joins two corners one axis apart.
    for i in 0..8usize {
        for k in 0..3 {
            if i >> k & 1 == 0
                && let (Some(a), Some(b)) = (corner(i), corner(i | 1 << k))
            {
                painter.line_segment([a, b], Stroke::new(1.0, tk.accent));
            }
        }
    }
    let drag = DRAG.with(|d| d.borrow().as_ref().map(|d| d.face));
    let under = hover.and_then(|p| hit(app, proj, p));
    for (face, p) in &at {
        let lit = drag == Some(*face) || (drag.is_none() && under == Some(*face));
        crate::plane_resize::paint_handle(painter, *p, lit);
        crate::scenario::publish_handle(&format!("cloud_trim_{}_{}", face.0, face.1), *p);
    }
    // The cursor shows the way the face moves on screen.
    if let Some(face) = drag.or(under)
        && let Some(from) = at.iter().find(|(f, _)| *f == face).map(|(_, p)| *p)
        && let Some(to) = proj.to_screen(apply_point(&m, face_middle(&t, face)) + axis_of(&m, face.0))
    {
        let v = to - from;
        ui.ctx().set_cursor_icon(if v.x.abs() >= v.y.abs() { CursorIcon::ResizeHorizontal } else { CursorIcon::ResizeVertical });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit() -> TrimBox {
        TrimBox { min: [-10.0; 3], max: [10.0; 3] }
    }

    #[test]
    fn a_handle_moves_its_face_and_keeps_a_least_thickness() {
        assert_eq!(follow(unit(), (0, 1), 5.0, false), TrimBox { min: [-10.0; 3], max: [15.0, 10.0, 10.0] });
        assert_eq!(follow(unit(), (2, -1), 3.0, false), TrimBox { min: [-10.0, -10.0, -7.0], max: [10.0; 3] });
        assert_eq!(follow(unit(), (1, -1), 50.0, false), TrimBox { min: [-10.0, 10.0 - MIN_SIDE, -10.0], max: [10.0; 3] });
        assert_eq!(follow(unit(), (0, 1), -4.0, true), TrimBox { min: [-6.0, -10.0, -10.0], max: [6.0, 10.0, 10.0] });
    }

    /// With the Edit Point Cloud card open, a face's handle drags that face alone; letting go
    /// keeps the box, in the card's one undo step.
    #[test]
    fn dragging_a_face_handle_moves_that_face_and_the_cards_edits_undo_together() {
        let mut h = crate::scenario::Harness::new();
        let dir = std::env::temp_dir().join(format!("solidcraft-ui-cloud-trim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("box.xyz");
        std::fs::write(&path, "0 0 0\n20 0 0\n0 20 0\n0 0 20\n20 20 20\n").unwrap();
        let id = h.app.run("pointcloud.insert", json!({"path": path.to_string_lossy()})).unwrap()["cloud"].as_u64().unwrap();
        let cloud = ObjectId::numbered(id);
        h.app.tree.cloud_panel = Some(crate::browser::CloudPanel::new(&h.app, cloud));
        h.app.run("pointcloud.edit", json!({"cloud": id, "trim": true})).unwrap();
        let whole = TrimBox { min: [0.0; 3], max: [20.0; 3] };
        assert_eq!(h.app.session.doc.point_clouds[0].trim, Some(whole));
        h.frames(3);
        let at = h.at(&json!({"handle": "cloud_trim_0_1"})).expect("the +X face's handle is drawn");
        let back = h.at(&json!({"handle": "cloud_trim_0_-1"})).expect("the -X face's handle is drawn");
        // Outward along X as the screen shows it: from the -X face's handle to the +X face's.
        let (dx, dy) = (at[0] - back[0], at[1] - back[1]);
        let pos = |k: f64| egui::pos2((at[0] + dx * k) as f32, (at[1] + dy * k) as f32);
        let button = |p: Pos2, pressed: bool| egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        h.frame_with(vec![egui::Event::PointerMoved(pos(0.0))]);
        h.frame_with(vec![button(pos(0.0), true)]);
        h.frame_with(vec![egui::Event::PointerMoved(pos(0.25))]);
        h.frame_with(vec![egui::Event::PointerMoved(pos(0.5))]);
        h.frame_with(vec![button(pos(0.5), false)]);
        h.frames(2);
        let t = h.app.session.doc.point_clouds[0].trim.expect("the box is kept");
        assert!(t.max[0] > 22.0, "the +X face moved out, about half the box again: {t:?}");
        assert_eq!((t.min, [t.max[1], t.max[2]]), ([0.0; 3], [20.0, 20.0]), "only the +X face moved: {t:?}");
        // A drag taken with Shift held moves the opposite face too, keeping the middle: inward
        // from the +Y face by a fifth of the box, both Y faces come in by about 4 mm.
        let shift = egui::Modifiers::SHIFT;
        let at = h.at(&json!({"handle": "cloud_trim_1_1"})).expect("the +Y face's handle is drawn");
        let back = h.at(&json!({"handle": "cloud_trim_1_-1"})).expect("the -Y face's handle is drawn");
        let (dx, dy) = (at[0] - back[0], at[1] - back[1]);
        let pos = |k: f64| egui::pos2((at[0] + dx * k) as f32, (at[1] + dy * k) as f32);
        let button = |p: Pos2, pressed: bool| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: shift };
        h.frame_with_modifiers(vec![egui::Event::PointerMoved(pos(0.0))], shift);
        h.frame_with_modifiers(vec![button(pos(0.0), true)], shift);
        h.frame_with_modifiers(vec![egui::Event::PointerMoved(pos(-0.1))], shift);
        h.frame_with_modifiers(vec![egui::Event::PointerMoved(pos(-0.2))], shift);
        h.frame_with_modifiers(vec![button(pos(-0.2), false)], shift);
        h.frames(2);
        let t = h.app.session.doc.point_clouds[0].trim.expect("the box is kept");
        assert!(t.max[1] < 18.0 && (t.min[1] + t.max[1] - 20.0).abs() < 1e-9, "both Y faces came in about the middle: {t:?}");
        // Turning the box on and dragging it were one opening of the card: one undo takes both back.
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.point_clouds[0].trim, None);
        let _ = std::fs::remove_dir_all(dir);
    }
}

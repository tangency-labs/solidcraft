//! A point cloud's trim box (#8809), dragged in the view: while the Edit Point Cloud card of a
//! cloud with a trim box is open, the box is drawn with an arrow out of the middle of each face.
//! Dragging an arrow moves that face along its axis (Shift moves the opposite face the other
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
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::viewport::Proj;

/// How near the pointer must be to an arrow to take it (screen points).
const GRAB_PX: f32 = 8.0;
/// How long a face's arrow is drawn (screen points).
const ARROW_PX: f32 = 40.0;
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
    /// The window it was taken in: another window's view (a popped-out Model view of another
    /// design) neither moves, ends nor gives it up.
    window: egui::ViewportId,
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

/// The box a drag has the trim box of cloud `id` in the design `doc` (its session's uid) at now,
/// while one does. Another design's cloud with the same id is not being dragged.
pub(crate) fn live(doc: u64, id: ObjectId) -> Option<TrimBox> {
    DRAG.with(|d| d.borrow().as_ref().filter(|d| d.doc == doc && d.cloud == id).map(|d| d.live))
}

/// The cloud whose box shows handles: the one the Edit Point Cloud card is open on, when it is
/// shown and trimmed, with no dialog, tool or sketch edit. Its id, placement and box as drawn.
fn target(app: &SolveApp) -> Option<(ObjectId, Mat, TrimBox)> {
    if app.dialog.is_some() || app.tool.is_some() || app.session.active_sketch.is_some() {
        return None;
    }
    let id = app.tree.cloud_panel.as_ref()?.cloud;
    let c = solidcraft_engine::view::shown_point_clouds(&app.session).find(|c| c.id == id)?;
    let trim = live(app.session.uid, id).or(c.trim)?;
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

/// Each face's arrow on screen, (tail, tip): out of the middle of the face along its axis,
/// [`ARROW_PX`] long. A face whose arrow can't be placed on screen has none.
fn handles(app: &SolveApp, proj: &Proj) -> Option<(ObjectId, Mat, TrimBox, Vec<(Face, Pos2, Pos2)>)> {
    let (id, m, t) = target(app)?;
    let arrow = |f: Face| {
        let middle = apply_point(&m, face_middle(&t, f));
        let tail = proj.to_screen(middle)?;
        let v = proj.to_screen(middle + axis_of(&m, f.0) * f64::from(f.1))? - tail;
        let out = cad_geom::dimension::screen_unit([f64::from(v.x), f64::from(v.y)])?;
        let base = [f64::from(tail.x), f64::from(tail.y)];
        let [x, y] = cad_geom::dimension::handle_end(base, base, out, f64::from(ARROW_PX));
        Some((f, tail, Pos2::new(x as f32, y as f32)))
    };
    Some((id, m, t, FACES.iter().filter_map(|f| arrow(*f)).collect()))
}

/// The arrow under `pos`: the nearest whose shaft or head lies within [`GRAB_PX`].
fn hit(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<Face> {
    let (_, _, _, at) = handles(app, proj)?;
    at.iter()
        .map(|(f, tail, tip)| (*f, crate::canvas::to_segment(pos, *tail, *tip)))
        .filter(|(_, d)| *d <= GRAB_PX)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(f, _)| f)
}

/// Is a handle under the pointer? (A click there does not change the selection.)
pub(crate) fn over(app: &SolveApp, proj: &Proj, pos: Pos2) -> bool {
    hit(app, proj, pos).is_some()
}

/// How far along the line through `from` in the direction `axis` (a unit vector) lies the point
/// nearest the pointer's ray at `pos`; `None` when the line runs along the view.
fn along(proj: &Proj, pos: Pos2, from: Vec3, axis: Vec3) -> Option<f64> {
    let (o, d) = proj.ray(pos);
    cad_geom::vector::line_parameter_nearest_ray(from.into(), axis.into(), o.into(), d.into())
}

/// A drag starting on a handle (true: the handles took it).
pub(crate) fn drag_start(app: &SolveApp, proj: &Proj, press: Pos2, window: egui::ViewportId) -> bool {
    let Some(face) = hit(app, proj, press) else { return false };
    let Some((cloud, m, t, _)) = handles(app, proj) else { return false };
    let (from, axis) = (apply_point(&m, face_middle(&t, face)), axis_of(&m, face.0));
    // Taken looking straight along its axis, the handle can't be moved, but it holds the press.
    let offset = along(proj, press, from, axis).unwrap_or(0.0);
    DRAG.with(|d| *d.borrow_mut() = Some(Drag { doc: app.session.uid, window, cloud, face, start: t, from, axis, offset, live: t }));
    true
}

pub(crate) fn dragging() -> bool {
    DRAG.with(|d| d.borrow().is_some())
}

/// Is a drag going on that this window took, in the design it shows?
pub(crate) fn dragging_in(app: &SolveApp, window: egui::ViewportId) -> bool {
    DRAG.with(|d| d.borrow().as_ref().is_some_and(|d| d.doc == app.session.uid && d.window == window))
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
/// drag whose card closed is given up instead. Another window's drag, or one in another design,
/// is left as it is: only its own window ends it.
pub(crate) fn drag_end(app: &mut SolveApp, window: egui::ViewportId) {
    if !dragging_in(app, window) {
        return;
    }
    let Some(d) = DRAG.with(|d| d.borrow_mut().take()) else { return };
    if d.live == d.start {
        return;
    }
    let Some(m) = app.tree.cloud_panel.as_mut().filter(|m| m.cloud == d.cloud) else { return };
    m.start.follow_undo(&app.session.undo);
    let start = m.start.clone();
    if app.run("pointcloud.edit", json!({"cloud": d.cloud, "trim": [d.live.min, d.live.max]})).is_ok() {
        // One undo step for everything done while the card is open.
        start.fold(&mut app.session.undo);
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
        // Only this window's drag in this design is given up: painting another design's view
        // leaves a drag going on elsewhere alone.
        if dragging_in(app, ui.ctx().viewport_id()) {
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
    for (face, tail, tip) in &at {
        // As a window's drag arrows: the manipulator colour, the accent with a ring at the tip
        // while hovered or dragged.
        let lit = drag == Some(*face) || (drag.is_none() && under == Some(*face));
        let col = if lit { tk.accent } else { tk.manipulator };
        crate::canvas::arrow_wide(painter, *tail, *tip, col, 2.0);
        if lit {
            painter.circle_stroke(*tip, 8.0, Stroke::new(1.5, col));
        }
        crate::scenario::publish_handle(&format!("cloud_trim_{}_{}", face.0, face.1), *tail + (*tip - *tail) * 0.5);
    }
    if drag.is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    } else if under.is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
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
        // The box follows the drag in this design alone: cloud ids repeat across designs.
        let doc = h.app.session.uid;
        assert!(live(doc, cloud).is_some_and(|t| t.max[0] > 22.0), "{:?}", live(doc, cloud));
        assert_eq!(live(doc.wrapping_add(1), cloud), None, "another design's cloud with the same id is not trimmed");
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

    /// Two drags while the card is open are one undo step, also once the undo history is full and
    /// no longer grows (#37132).
    #[test]
    fn two_trim_drags_are_one_undo_step_with_a_full_history() {
        let mut h = crate::scenario::Harness::new();
        let dir = std::env::temp_dir().join(format!("solidcraft-ui-cloud-trim-full-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("box.xyz");
        std::fs::write(&path, "0 0 0\n20 0 0\n0 20 0\n0 0 20\n20 20 20\n").unwrap();
        let id = h.app.run("pointcloud.insert", json!({"path": path.to_string_lossy()})).unwrap()["cloud"].as_u64().unwrap();
        h.app.run("pointcloud.edit", json!({"cloud": id, "trim": true})).unwrap();
        h.fill_undo_history();
        h.app.tree.cloud_panel = Some(crate::browser::CloudPanel::new(&h.app, ObjectId::numbered(id)));
        h.frames(3);
        let trim = |h: &crate::scenario::Harness| h.app.session.doc.point_clouds[0].trim.expect("the cloud is trimmed");
        let whole = TrimBox { min: [0.0; 3], max: [20.0; 3] };
        assert_eq!(trim(&h), whole);
        let last = h.app.session.undo.last().unwrap().id;
        // The greatest face of axis `k`, dragged along it by `by` of the box's side.
        let drag = |h: &mut crate::scenario::Harness, k: usize, by: f64| {
            let at = h.at(&json!({"handle": format!("cloud_trim_{k}_1")})).expect("the greatest face's handle is drawn");
            let back = h.at(&json!({"handle": format!("cloud_trim_{k}_-1")})).expect("the least face's handle is drawn");
            let pos = |t: f64| egui::pos2((at[0] + (at[0] - back[0]) * t) as f32, (at[1] + (at[1] - back[1]) * t) as f32);
            let button = |p: Pos2, pressed: bool| egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            h.frame_with(vec![egui::Event::PointerMoved(pos(0.0))]);
            h.frame_with(vec![button(pos(0.0), true)]);
            h.frame_with(vec![egui::Event::PointerMoved(pos(by * 0.5))]);
            h.frame_with(vec![egui::Event::PointerMoved(pos(by))]);
            h.frame_with(vec![button(pos(by), false)]);
            h.frames(2);
        };
        drag(&mut h, 0, 0.5);
        let first = trim(&h);
        assert!(first.max[0] > 22.0, "the first drag moved the +X face out: {first:?}");
        drag(&mut h, 1, -0.2);
        let second = trim(&h);
        assert!(second.max[0] == first.max[0] && second.max[1] < 18.0, "the second drag moved the +Y face in: {second:?}");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(trim(&h), whole, "one undo takes back both drags");
        assert_eq!(h.app.session.undo.last().unwrap().id, last, "the step under the drags is the one made before them");
        let _ = std::fs::remove_dir_all(dir);
    }
}

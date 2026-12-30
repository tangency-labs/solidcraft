//! Fillet and chamfer drag arrows on outside and inside edges (#1384): the arrow points where
//! the value grows (into the body on an outside edge, into the open corner on an inside one),
//! and dragging out along it increases the value.

use crate::canvas::{anchor, blend_grow_dir};
use crate::dialogs::Kind;
use crate::scenario::Harness;
use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

/// A 40 x 30 x 20 block with a 20 x 30 x 10 step on its left half: the edge along y at x 20,
/// z 20 is inside (concave); the block's right top edge (x 40, z 20) and the step's top right
/// edge (x 20, z 30) are outside (convex).
fn l_step() -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 30, "height": 10, "corner": [0, 0, 20], "operation": "join"})).unwrap();
    h.frames(2);
    h
}

fn edge(h: &Harness, p: Vec3) -> Sel {
    let st = h.app.session.world_state().unwrap();
    let m = st.body("Body1").unwrap().mesh();
    let i = m.edges.iter().position(|e| e.windows(2).any(|w| p.dist_to_segment(w[0], w[1]) < 1e-9)).expect("an edge there");
    Sel::Edge { body: "Body1".into(), index: i, point: p }
}

fn grow(h: &Harness, s: &Sel) -> Vec3 {
    let Sel::Edge { body, index, point } = s else { panic!("an edge") };
    blend_grow_dir(&h.app.session.world_state().unwrap().body(body).unwrap().mesh(), *index, *point).unwrap()
}

fn close(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-6
}

const INSIDE: Vec3 = Vec3::new(20.0, 15.0, 20.0);
const OUTSIDE: Vec3 = Vec3::new(40.0, 15.0, 20.0);
const STEP_TOP: Vec3 = Vec3::new(20.0, 15.0, 30.0);

/// The direction function on its own: the corner's open side on the inside edge, into the
/// material on the outside ones, each edge of a mixed chain on its own.
#[test]
fn grow_direction_follows_each_edges_convexity() {
    let h = l_step();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let open = Vec3::new(s, 0.0, s);
    assert!(close(grow(&h, &edge(&h, INSIDE)), open), "inside: {:?}", grow(&h, &edge(&h, INSIDE)));
    assert!(close(grow(&h, &edge(&h, OUTSIDE)), Vec3::new(-s, 0.0, -s)), "outside: {:?}", grow(&h, &edge(&h, OUTSIDE)));
    // Same face normals as the inside edge, but outside: the opposite way.
    assert!(close(grow(&h, &edge(&h, STEP_TOP)), -open), "step top: {:?}", grow(&h, &edge(&h, STEP_TOP)));
}

/// A plain box's outside edge keeps its fillet's arrow into the body.
#[test]
fn box_fillet_arrow_still_points_into_the_body() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.session.selection = vec![edge(&h, Vec3::new(20.0, 0.0, 20.0))];
    h.app.start("solid.fillet");
    let dir = anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().1.unwrap();
    assert!(dir.y > 0.5 && dir.z < -0.5, "{dir:?}");
}

/// A 40 x 30 x 20 plate with a 10 mm hole through it at (10, 10): the hole's rim at the top is
/// the circle of radius 5 around (10, 10) at z 20.
fn plate_with_hole() -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("solid.hole", json!({"position": [10, 10, 20], "diameter": 10, "name": "Bore"})).unwrap();
    h.frames(2);
    h
}

/// The hole's top rim: the edge of the mesh on the circle of radius 5 around (10, 10) at z 20.
fn hole_rim(h: &Harness) -> Sel {
    let st = h.app.session.world_state().unwrap();
    let m = st.body("Body1").unwrap().mesh();
    let on_rim = |p: &Vec3| (p.z - 20.0).abs() < 1e-6 && (((p.x - 10.0).det_powi(2) + (p.y - 10.0).det_powi(2)).sqrt() - 5.0).abs() < 0.05;
    let (index, rim) = m.edges.iter().enumerate().find(|(_, e)| e.iter().all(on_rim)).expect("the hole's top rim");
    Sel::Edge { body: "Body1".into(), index, point: rim[0] }
}

/// #13527: the arrow of a chamfer on a hole's rim runs along the top face, so its tip is the
/// upper edge the distance sets. It used to run at 45 degrees along the chamfer's face, into
/// the material, past that edge.
#[test]
fn chamfer_arrow_on_a_hole_rim_points_at_the_upper_edge() {
    let mut h = plate_with_hole();
    h.app.session.selection = vec![hole_rim(&h)];
    h.app.start("solid.chamfer");
    let Some(Kind::Fillet { radius, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a chamfer window") };
    *radius = "8 mm".into();
    h.frames(2);
    let (at, dir) = anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let dir = dir.expect("the chamfer's arrow");
    // The arrow lies in the top face's plane: it does not go down into the material.
    assert!(dir.z.abs() < 1e-9, "the arrow runs along the top face: {dir:?}");
    // It points away from the hole, into the top face's material, where the upper edge is.
    let out = Vec3::new(at.x - 10.0, at.y - 10.0, 0.0).normalized().unwrap();
    assert!(dir.dot(out) > 0.99, "the arrow points away from the hole: {dir:?} vs {out:?}");
    // Its tip is the edge the distance sets: on the top face, one distance out from the rim.
    let d = value(&h);
    let tip = at + dir * d;
    assert!((tip.z - 20.0).abs() < 1e-9, "the tip is on the top face: {tip:?}");
    let rim = ((at.x - 10.0).det_powi(2) + (at.y - 10.0).det_powi(2)).sqrt();
    let radius = ((tip.x - 10.0).det_powi(2) + (tip.y - 10.0).det_powi(2)).sqrt();
    assert!((radius - (rim + d)).abs() < 0.05, "the tip is one distance out from the rim: {radius} vs {}", rim + d);
}

/// A chamfer's arrow runs along one of the edge's two faces, where its distance is measured: the
/// face that faces up most, or the other one with Flip (#13527). A fillet's arrow stays on the
/// bisector, where the centre of the round is.
#[test]
fn chamfer_arrow_runs_along_the_up_face_of_its_edge() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.session.selection = vec![edge(&h, Vec3::new(20.0, 0.0, 20.0))];
    h.app.start("solid.chamfer");
    let (_, dir) = anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let dir = dir.expect("the chamfer's arrow");
    assert!(close(dir, Vec3::new(0.0, 1.0, 0.0)), "the arrow runs along the top face: {dir:?}");
}

/// The value of the open fillet or chamfer window.
fn value(h: &Harness) -> f64 {
    let Some(Kind::Fillet { radius, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("a fillet window") };
    h.app.session.doc.eval(radius, solidcraft_engine::doc::expr::Kind::Length).unwrap()
}

/// On an inside edge (and on an outside one, a mixed chain's first edge either way), the arrow
/// points where the value grows and dragging outward along it increases the value. A fillet's
/// arrow runs along the bisector of the two faces, where the centre of the round is; a chamfer's
/// runs along one of the faces, where its distance is measured (#13527).
#[test]
fn dragging_out_along_the_arrow_grows_fillet_and_chamfer_on_both_kinds_of_edge() {
    for first in [INSIDE, OUTSIDE] {
        for id in ["solid.fillet", "solid.chamfer"] {
            let mut h = l_step();
            h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
            h.step(&json!({"call": "ui.view", "params": {"view": "fit"}})).unwrap();
            let chain = if first == INSIDE { vec![edge(&h, INSIDE), edge(&h, OUTSIDE)] } else { vec![edge(&h, OUTSIDE), edge(&h, INSIDE)] };
            h.app.session.selection = chain;
            h.app.start(id);
            h.frames(3);
            let shown = h.app.dialog.as_ref().unwrap().inputs[0].items[0].clone();
            assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 2);
            let want = grow(&h, &shown);
            assert!(close(want, grow(&h, &edge(&h, first))) || matches!(&shown, Sel::Edge { point, .. } if *point != first));
            let (at, dir) = anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            let dir = dir.unwrap();
            if id == "solid.fillet" {
                assert!(close(dir, want), "{id} at {first:?}: {dir:?} vs {want:?}");
            }
            let before = value(&h);
            let to = at + dir * 6.0;
            h.step(&json!({"drag": [{"handle": "arrow"}, {"world": [to.x, to.y, to.z]}], "ctrl": true})).unwrap();
            let after = value(&h);
            assert!(after > before && (after - 6.0).abs() < 0.3, "{id} at {first:?}: {before} -> {after}");
        }
    }
}

/// Only the primary button drags a fillet's or a chamfer's arrow (owner, 12-04: a right click on
/// a handle must never move it). A right drag and a middle drag along the arrow leave the value
/// as it was; the middle one pans the view instead. A left drag after them still sets it.
#[test]
fn only_the_primary_button_drags_a_blend_arrow() {
    for id in ["solid.fillet", "solid.chamfer"] {
        let mut h = l_step();
        h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "fit"}})).unwrap();
        h.app.session.selection = vec![edge(&h, INSIDE), edge(&h, OUTSIDE)];
        h.app.start(id);
        h.frames(3);
        let before = value(&h);
        for button in ["right", "middle"] {
            let cam = h.app.cam;
            let (at, dir) = anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            let to = at + dir.unwrap() * 6.0;
            h.step(&json!({"drag": [{"handle": "arrow"}, {"world": [to.x, to.y, to.z]}], "button": button})).unwrap();
            h.frames(2);
            h.app.viewport.context_menu = None;
            assert_eq!(value(&h), before, "{id}: a {button} drag moved the arrow");
            if button == "middle" {
                assert_ne!(h.app.cam, cam, "{id}: the middle drag pans the view");
            }
        }
        let (at, dir) = anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let to = at + dir.unwrap() * 6.0;
        h.step(&json!({"drag": [{"handle": "arrow"}, {"world": [to.x, to.y, to.z]}], "ctrl": true})).unwrap();
        let after = value(&h);
        assert!((after - 6.0).abs() < 0.3, "{id}: a left drag still sets it: {before} -> {after}");
    }
}

/// Whether `p` is outside the 40 x 30 x 20 box at the origin.
fn outside_box(p: Vec3) -> bool {
    p.x < 0.0 || p.x > 40.0 || p.y < 0.0 || p.y > 30.0 || p.z < 0.0 || p.z > 20.0
}

/// A fillet's or chamfer's default size draws shorter than an arrow's shortest length. The arrow
/// then ends on the size's point, the edge plus the size along the arrow, where a press takes it,
/// as an extrude's head sits on its end face; its stub stands behind that point, out of the part.
/// It used to start on the edge, so the stub ran into the part and the head stood a stub's length
/// past the size it sets.
#[test]
fn a_short_fillet_or_chamfer_arrow_ends_on_its_size_with_the_stub_out_of_the_part() {
    for id in ["solid.fillet", "solid.chamfer"] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.call("ui.view", json!({"view": "iso"}));
        h.call("ui.view", json!({"view": "fit"}));
        h.app.session.selection = vec![edge(&h, Vec3::new(20.0, 0.0, 20.0))];
        h.step(&json!({"start": id})).unwrap();
        h.frames(4);
        let (at, dir) = anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let dir = dir.expect("the arrow");
        let size = value(&h);
        let on_size = at + dir * size;
        let [x, y] = h.at(&json!({"world": [on_size.x, on_size.y, on_size.z]})).unwrap();
        let [bx, by] = h.at(&json!({"world": [at.x, at.y, at.z]})).unwrap();
        let head = crate::scenario::handle_at("arrow").expect("the drawn arrow");
        let (x, y, bx, by) = (x as f32, y as f32, bx as f32, by as f32);
        assert!(head.distance(egui::pos2(bx, by)) < 39.0, "{id}: the default size must draw shorter than the stub here");
        assert!(head.distance(egui::pos2(x, y)) < 1.0, "{id}: the head {head:?} is on the size's point ({x}, {y})");
        // The head is on the size's point, on the part's face or round; the stub behind it is
        // out of the part, the way an extrude's arrow stands out of its face.
        let (tail, head) = crate::canvas::arrow_ends(at, dir, size, 10.0, true);
        assert!(close(head, on_size), "{id}: {head:?} vs {on_size:?}");
        assert!(outside_box(tail), "{id}: the stub's tail {tail:?} is out of the part");
        assert!((head.dist(tail) - 10.0).abs() < 1e-9, "{id}: the stub keeps its length");
        // Other arrows, and sizes longer than the stub, still run from the edge.
        assert!(close(crate::canvas::arrow_ends(at, dir, size, 10.0, false).0, at), "{id}");
        assert!(close(crate::canvas::arrow_ends(at, dir, 12.0, 10.0, true).0, at), "{id}");
    }
}

/// Chamfer Type "Two Distances" (#2711): Distance 1 runs along the face that faces up most (the
/// other one with Flip) and Distance 2 along the remaining face, so the window shows an arrow
/// for each, from the edge into its face.
#[test]
fn two_distances_chamfer_has_an_arrow_along_each_face() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    // The top front edge: between the top face (up) and the front face (facing -y).
    let top_front = Vec3::new(20.0, 0.0, 20.0);
    let (along_top, along_front) = (Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, -1.0));
    for (flip, expected) in [(false, (along_top, along_front)), (true, (along_front, along_top))] {
        h.app.session.selection = vec![edge(&h, top_front)];
        h.app.start("solid.chamfer");
        // Equal distances: the arrow runs along the face that faces up most (#13527), and there
        // is no second one.
        let d = h.app.dialog.as_ref().unwrap();
        let (t1, _) = crate::canvas::chamfer_face_dirs(&h.app, d, top_front).expect("the first face");
        assert!(close(t1, along_top), "equal distances: {t1:?}");
        let Some(Kind::Fillet { ctype, flip: f, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a chamfer window") };
        (*ctype, *f) = (1, flip);
        let d = h.app.dialog.as_ref().unwrap();
        let (t1, t2) = crate::canvas::chamfer_face_dirs(&h.app, d, top_front).expect("both faces");
        assert!(close(t1, expected.0) && close(t2, expected.1), "flip {flip}: {t1:?} {t2:?}");
        // Distance 1's arrow is the first one.
        let dir = anchor(&h.app, d).unwrap().1.unwrap();
        assert!(close(dir, expected.0), "flip {flip}: arrow {dir:?}");
        h.app.dialog = None;
    }
}

/// Whether the last frame painted a text that reads `text`.
fn painted(h: &Harness, text: &str) -> bool {
    let mut found = false;
    for clipped in &h.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Text(t) = shape {
                found |= t.galley.text() == text;
            }
        });
    }
    found
}

/// The texts painted in the main value box in the view, left to right.
fn value_box_texts(h: &Harness) -> Vec<String> {
    fn walk(shape: &egui::Shape, area: egui::Rect, out: &mut Vec<(f32, String)>) {
        match shape {
            egui::Shape::Text(t) if area.contains(t.pos) && !t.galley.job.text.trim().is_empty() => {
                out.push((t.pos.x, t.galley.job.text.trim().to_string()));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, area, out)),
            _ => {}
        }
    }
    let area = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the value box in the view");
    let mut texts = Vec::new();
    h.shapes.iter().for_each(|s| walk(&s.shape, area, &mut texts));
    texts.sort_by(|a, b| a.0.total_cmp(&b.0));
    texts.into_iter().map(|(_, text)| text).collect()
}

/// The arrow that goes with the distance being edited is the active one and the other is dimmed;
/// with neither edited, both are as before. Which face each arrow runs along (Flip swaps them)
/// is `chamfer_face_dirs`' business, so the pairing of distance and arrow never changes.
#[test]
fn two_distances_chamfer_highlights_the_arrow_of_the_distance_being_edited() {
    use crate::canvas::{ArrowLook::*, chamfer_arrow_looks};
    assert_eq!(chamfer_arrow_looks(None), [Plain, Plain]);
    assert_eq!(chamfer_arrow_looks(Some(0)), [Active, Dimmed]);
    assert_eq!(chamfer_arrow_looks(Some(1)), [Dimmed, Active]);
    assert_eq!(chamfer_arrow_looks(Some(5)), [Plain, Plain]);
}

/// The value box in the view shows and edits the distance being edited, and names it, with the
/// distances unequal and Flip either way.
#[test]
fn two_distances_chamfer_box_shows_the_distance_being_edited() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    for flip in [false, true] {
        h.app.session.selection = vec![edge(&h, Vec3::new(20.0, 0.0, 20.0))];
        h.app.start("solid.chamfer");
        let Some(Kind::Fillet { ctype, radius, distance2, flip: f, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else {
            panic!("a chamfer window")
        };
        (*ctype, *radius, *distance2, *f) = (1, "3 mm".into(), "7 mm".into(), flip);
        h.frames(3);
        let first = value_box_texts(&h);
        assert!(first.iter().any(|t| t == "Distance 1") && first.iter().any(|t| t == "3 mm"), "flip {flip}: {first:?}");
        // The keyboard goes to Distance 2.
        crate::canvas::set_chamfer_editing(h.app.dialog.as_mut().unwrap(), 1);
        h.frames(3);
        let second = value_box_texts(&h);
        assert!(second.iter().any(|t| t == "Distance 2") && second.iter().any(|t| t == "7 mm"), "flip {flip}: {second:?}");
        assert!(!second.iter().any(|t| t == "3 mm"), "flip {flip}: {second:?}");
        // The box's text is Distance 2's, so what it holds when edited goes to Distance 2.
        let Some(Kind::Fillet { radius, distance2, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("a chamfer window") };
        assert_eq!((radius.as_str(), distance2.as_str()), ("3 mm", "7 mm"), "flip {flip}");
        h.app.dialog = None;
    }
}

/// Open the real blend form and move its window just to the right of a drawn arrow.
/// This is where clearing the window can move the value field back across that arrow.
fn blend_beside_its_arrow(command: &str, two_distances: bool, flip: bool, secondary: bool) -> (Harness, Vec3) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width":1600,"height":1200}));
    h.call("ui.prefs", json!({"language":"en","look_at_anim":false}));
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.call("ui.view", json!({"view":"iso"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(4);
    let selected = edge(&h, Vec3::new(20.0, 0.0, 20.0));
    h.app.session.selection = vec![selected];
    h.step(&json!({"start":command})).unwrap();
    h.frames(4);
    if two_distances {
        h.step(&json!({"click":{"handle":"dialog:Chamfer Type"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:Chamfer Type:Two Distances"}})).unwrap();
        h.frames(4);
        if flip {
            let target = crate::scenario::handle_at("dialog:Flip").expect("the actual Flip checkbox control");
            let window = h.app.viewport.dialog_rect.expect("the actual Chamfer window");
            assert!(window.contains(target), "the Flip checkbox must be inside its command window: {window:?}, {target:?}");
            h.step(&json!({"click":{"handle":"dialog:Flip"}})).unwrap();
            h.frames(4);
        }
        let actual = h.app.dialog.as_ref().and_then(|d| match &d.kind {
            Kind::Fillet { ctype, flip, .. } => Some((*ctype, *flip)),
            _ => None,
        });
        assert_eq!(actual, Some((1, flip)), "actual Chamfer Type/Flip controls, secondary={secondary}, requested Flip={flip}");
    }
    // Render the fields again after an orbit and a pan, rather than testing fixed placement.
    h.app.cam = h.app.cam.looking_from(Vec3::new(1.0, -1.0, 0.8));
    h.app.cam.target += Vec3::new(3.0, -2.0, 0.0);
    h.frames(4);
    let handle = if secondary { "arrow2" } else { "arrow" };
    let tip = crate::scenario::handle_at(handle).expect("the actual drawn blend arrow");
    let window = h.app.viewport.dialog_rect.expect("the actual command window");
    let title = crate::scenario::handle_at("dialog:title").expect("the actual window title");
    let delta = egui::vec2(tip.x + 30.0 - window.left(), tip.y - 80.0 - window.top());
    h.call("ui.drag", json!({"x0":title.x,"y0":title.y,"x1":title.x+delta.x,"y1":title.y+delta.y,"steps":8}));
    // Pointer input drains one event a frame; wait for the entire title drag and layout.
    h.frames(24);
    let tip = crate::scenario::handle_at(handle).expect("the arrow after moving the window");
    let window = h.app.viewport.dialog_rect.unwrap();
    assert!(
        (window.left() - tip.x - 30.0).abs() < 3.0 && window.y_range().contains(tip.y),
        "fixture must put the window beside the arrow: {window:?}, {tip:?}"
    );
    assert!(!window.contains(tip), "the command window itself must leave the arrow exposed");
    let dialog = h.app.dialog.as_ref().unwrap();
    let (base, primary) = anchor(&h.app, dialog).unwrap();
    let direction = if secondary {
        crate::canvas::chamfer_face_dirs(&h.app, dialog, base).expect("both actual chamfer face directions").1
    } else {
        primary.expect("the actual primary arrow direction")
    };
    (h, base + direction * 6.0)
}

fn blend_distance(h: &Harness, secondary: bool) -> f64 {
    let Some(Kind::Fillet { radius, distance2, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the blend form") };
    h.app.session.doc.eval(if secondary { distance2 } else { radius }, solidcraft_engine::doc::expr::Kind::Length).unwrap()
}

fn check_blend_value_field_and_drag(command: &str, two_distances: bool, flip: bool, secondary: bool) {
    let (mut h, to) = blend_beside_its_arrow(command, two_distances, flip, secondary);
    let design = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    // This is the real drawn egui Area, not a guessed native control handle.
    let field = h.ctx.memory(|memory| memory.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the actual value field area");
    let handles = if two_distances { vec!["arrow", "arrow2"] } else { vec!["arrow"] };
    let grabs: Vec<_> = handles
        .iter()
        .map(|name| {
            let tip = crate::scenario::handle_at(name).expect("the actual arrow handle");
            // drag_arrow_to accepts a press in this 20x20-point region around its published tip.
            (*name, egui::Rect::from_center_size(tip, egui::vec2(20.0, 20.0)))
        })
        .collect();
    let before = blend_distance(&h, secondary);
    let other_before = blend_distance(&h, !secondary);
    // Attempt the real drag even when the field covers it, retaining its observed outcome.
    let handle = if secondary { "arrow2" } else { "arrow" };
    h.step(&json!({"drag":[{"handle":handle},{"world":[to.x,to.y,to.z]}],"ctrl":true})).unwrap();
    h.frames(4);
    let after = blend_distance(&h, secondary);
    for (name, grab) in &grabs {
        assert!(
            !field.intersects(*grab),
            "{command}, two={two_distances}, flip={flip}, dragged={handle}: field {field:?} covers {name} grab {grab:?}; actual distance {before} -> {after}"
        );
    }
    assert!(
        after > before && (after - 6.0).abs() < 0.3,
        "{command}, two={two_distances}, flip={flip}, {handle}: real drag should set6mm, {before} -> {after}"
    );
    if two_distances {
        assert!((blend_distance(&h, !secondary) - other_before).abs() < 1e-9, "dragging one chamfer arrow must keep the other distance");
    }
    assert_eq!(h.app.session.doc.to_json(), design, "editing a preview must not commit the feature");
    assert_eq!(h.app.session.undo.len(), undo);
}

#[test]
fn floating_fillet_and_chamfer_fields_leave_their_arrow_draggable_beside_the_window() {
    for command in ["solid.fillet", "solid.chamfer"] {
        check_blend_value_field_and_drag(command, false, false, false);
    }
}

#[test]
fn two_distance_chamfer_field_leaves_both_arrows_draggable_beside_the_window() {
    for flip in [false, true] {
        for secondary in [false, true] {
            check_blend_value_field_and_drag("solid.chamfer", true, flip, secondary);
        }
    }
}

/// A value field stays under the pointer while the opt-in wheel stepping changes its
/// distance, even when a diagonal arrow grows into the field's old rectangle.
#[test]
fn a_hovered_blend_value_field_keeps_wheel_steps_from_reaching_the_camera() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width":1600,"height":1200}));
    h.call("ui.prefs", json!({"language":"en","look_at_anim":false,"step_values":true}));
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.call("ui.view", json!({"view":"iso"}));
    h.call("ui.camera", json!({"target":[20,0,20],"distance":40}));
    h.app.session.selection = vec![edge(&h, Vec3::new(20.0, 0.0, 20.0))];
    h.step(&json!({"start":"solid.fillet"})).unwrap();
    h.frames(4);
    let area = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the floating field");
    let field = h.ctx.read_response(egui::Id::unique("sc_canvas_value")).expect("the Radius field").rect;
    h.step(&json!({"click":[field.center().x,field.center().y]})).unwrap();
    let before = value(&h);
    let camera = h.app.cam;
    let mut stepped_tips = Vec::new();
    for _ in 0..4 {
        h.call("ui.scroll", json!({"x":field.center().x,"y":field.center().y,"delta":40.0}));
        h.frames(2);
        stepped_tips.push(crate::scenario::handle_at("arrow").expect("the actual arrow after this wheel notch"));
    }
    assert!((value(&h) - before - 4.0).abs() < 1e-9, "all four notches must step the Radius field");
    assert_eq!(h.app.cam, camera, "no wheel notch may escape to camera zoom");
    assert!(
        stepped_tips.iter().any(|tip| area.intersects(egui::Rect::from_center_size(*tip, egui::vec2(20.0, 20.0)))),
        "the diagonal arrow must cross the held field's original area during wheel stepping: {area:?}, {stepped_tips:?}"
    );
    let kept = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).unwrap();
    assert!(kept.contains(field.center()), "the field stays under its wheel-stepping pointer");
}

/// A real arrow drag gives its distance the keyboard even when the other form row held it.
/// Keep the unequal 3/7 mm values, so a label following the old focus cannot pass by coincidence.
#[test]
fn dragging_either_chamfer_arrow_takes_focus_from_the_other_distance() {
    for flip in [false, true] {
        for secondary in [false, true] {
            let (mut h, _) = blend_beside_its_arrow("solid.chamfer", true, flip, secondary);
            for (label, text) in [("dialog:Distance 1", "3 mm"), ("dialog:Distance 2", "7 mm")] {
                h.step(&json!({"click":{"handle":label}})).unwrap();
                h.step(&json!({"key":"A","cmd":true})).unwrap();
                h.step(&json!({"text":text})).unwrap();
            }
            h.frames(4);
            assert!((blend_distance(&h, false) - 3.0).abs() < 1e-9);
            assert!((blend_distance(&h, true) - 7.0).abs() < 1e-9);
            let handle = if secondary { "arrow2" } else { "arrow" };
            // Keep the actual arrow exposed after entering the unequal distances.
            let tip = crate::scenario::handle_at(handle).unwrap();
            let window = h.app.viewport.dialog_rect.unwrap();
            let title = crate::scenario::handle_at("dialog:title").unwrap();
            let delta = egui::vec2(tip.x + 30.0 - window.left(), tip.y - 80.0 - window.top());
            h.call("ui.drag", json!({"x0":title.x,"y0":title.y,"x1":title.x+delta.x,"y1":title.y+delta.y,"steps":8}));
            h.frames(24);
            let opposite = if secondary { "dialog:Distance 1" } else { "dialog:Distance 2" };
            h.step(&json!({"click":{"handle":opposite}})).unwrap();
            h.frames(4);
            let canvas_id = egui::Id::unique("sc_canvas_value");
            let focused = h.ctx.memory(|m| m.focused()).expect("the opposite form field has the keyboard");
            assert_ne!(focused, canvas_id);
            assert!(h.ctx.read_response(focused).unwrap().rect.contains(crate::scenario::handle_at(opposite).unwrap()));
            assert_eq!(crate::canvas::chamfer_editing(h.app.dialog.as_ref().unwrap()), Some(usize::from(!secondary)));
            let design = h.app.session.doc.to_json();
            let undo = h.app.session.undo.len();
            let sibling = blend_distance(&h, !secondary);
            let d = h.app.dialog.as_ref().unwrap();
            let (base, _) = anchor(&h.app, d).unwrap();
            let (first, second) = crate::canvas::chamfer_face_dirs(&h.app, d, base).unwrap();
            // The primary's longer text also catches selecting the old "7 mm" range.
            let distance = if secondary { 8.0 } else { 12.125 };
            let target = base + (if secondary { second } else { first }) * distance;
            // No Tab, title click or other focus change between the drag and its observations.
            h.step(&json!({"drag":[{"handle":handle},{"world":[target.x,target.y,target.z]}],"ctrl":true})).unwrap();
            h.frames(8);
            assert!(
                (blend_distance(&h, secondary) - distance).abs() < 0.3,
                "the actual arrow sets its own distance, flip={flip}, secondary={secondary}"
            );
            assert!((blend_distance(&h, !secondary) - sibling).abs() < 1e-9);
            assert_eq!(crate::canvas::chamfer_editing(h.app.dialog.as_ref().unwrap()), Some(usize::from(secondary)));
            assert!(h.ctx.memory(|m| m.has_focus(canvas_id)), "the dragged distance must keep the floating field's keyboard after settling");
            let label = if secondary { "Distance 2" } else { "Distance 1" };
            let Some(Kind::Fillet { radius, distance2, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the chamfer form") };
            let shown = if secondary { distance2 } else { radius };
            let texts = value_box_texts(&h);
            assert!(
                texts.iter().any(|text| text == label) && texts.iter().any(|text| text == shown),
                "the floating label and value must belong to the dragged arrow: {texts:?}"
            );
            // Type directly into the drag-selected text: Ctrl+A here would hide a stale range.
            h.step(&json!({"text":"9 mm"})).unwrap();
            h.frames(4);
            assert!((blend_distance(&h, secondary) - 9.0).abs() < 1e-9, "typing keeps the dragged distance's target");
            assert!((blend_distance(&h, !secondary) - sibling).abs() < 1e-9);
            assert_eq!(crate::canvas::chamfer_editing(h.app.dialog.as_ref().unwrap()), Some(usize::from(secondary)));
            let texts = value_box_texts(&h);
            assert!(texts.iter().any(|text| text == label) && texts.iter().any(|text| text == "9 mm"));
            assert_eq!(h.app.session.doc.to_json(), design, "arrow and text edits must not commit the preview");
            assert_eq!(h.app.session.undo.len(), undo);
        }
    }
}

/// Drag ownership, not a changed number, chooses the text target inside a snap interval.
#[test]
fn an_unchanged_snapped_chamfer_drag_takes_focus_from_the_other_distance() {
    for flip in [false, true] {
        for secondary in [false, true] {
            let (mut h, _) = blend_beside_its_arrow("solid.chamfer", true, flip, secondary);
            let step = crate::canvas::snap_step(h.app.cam.half_height(), solidcraft_engine::view::GridDrawContext::default());
            let decimals = h.app.preferences.length_decimals;
            let first = crate::canvas::format_len_drag(&h.app.session.doc, 3.0, step, decimals);
            let second = crate::canvas::format_len_drag(&h.app.session.doc, 7.0, step, decimals);
            for (label, text) in [("dialog:Distance 1", &first), ("dialog:Distance 2", &second)] {
                h.step(&json!({"click":{"handle":label}})).unwrap();
                h.step(&json!({"key":"A","cmd":true})).unwrap();
                h.step(&json!({"text":text})).unwrap();
            }
            h.frames(4);
            let handle = if secondary { "arrow2" } else { "arrow" };
            let tip = crate::scenario::handle_at(handle).unwrap();
            let window = h.app.viewport.dialog_rect.unwrap();
            let title = crate::scenario::handle_at("dialog:title").unwrap();
            let delta = egui::vec2(tip.x + 30.0 - window.left(), tip.y - 80.0 - window.top());
            h.call("ui.drag", json!({"x0":title.x,"y0":title.y,"x1":title.x+delta.x,"y1":title.y+delta.y,"steps":8}));
            h.frames(24);
            let opposite = if secondary { "dialog:Distance 1" } else { "dialog:Distance 2" };
            h.step(&json!({"click":{"handle":opposite}})).unwrap();
            h.frames(4);
            let canvas_id = egui::Id::unique("sc_canvas_value");
            let focused = h.ctx.memory(|m| m.focused()).unwrap();
            assert_ne!(focused, canvas_id);
            assert!(h.ctx.read_response(focused).unwrap().rect.contains(crate::scenario::handle_at(opposite).unwrap()));
            assert_eq!(crate::canvas::chamfer_editing(h.app.dialog.as_ref().unwrap()), Some(usize::from(!secondary)));
            let raw_values = |h: &Harness| {
                let Some(Kind::Fillet { radius, distance2, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the chamfer form") };
                (radius.clone(), distance2.clone())
            };
            let before = raw_values(&h);
            let design = h.app.session.doc.to_json();
            let undo = h.app.session.undo.len();
            let camera = h.app.cam;
            let sibling = blend_distance(&h, !secondary);
            let tip = crate::scenario::handle_at(handle).unwrap();
            assert!(!h.app.viewport.dialog_rect.unwrap().contains(tip), "the actual arrow must remain exposed");
            let (base, _) = anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            let [bx, by] = h.at(&json!({"world":[base.x,base.y,base.z]})).unwrap();
            let direction = (tip - egui::pos2(bx as f32, by as f32)).normalized();
            let across = tip + egui::vec2(-direction.y, direction.x) * 12.0;
            let arrow_id = egui::Id::unique(if secondary { "sc_manipulator2" } else { "sc_manipulator" });
            // Cross the drag threshold transversely, staying at the same snapped length.
            // Inspect every frame so a transient number change cannot mask the focus bug.
            h.frame_with_modifiers(vec![egui::Event::PointerMoved(tip)], egui::Modifiers::NONE);
            assert_eq!(raw_values(&h), before);
            h.frame_with_modifiers(
                vec![egui::Event::PointerButton { pos: tip, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }],
                egui::Modifiers::NONE,
            );
            assert_eq!(raw_values(&h), before);
            for at in [across, tip] {
                h.frame_with_modifiers(vec![egui::Event::PointerMoved(at)], egui::Modifiers::NONE);
                assert!(h.ctx.is_being_dragged(arrow_id), "the real arrow must own the drag");
                assert_eq!(raw_values(&h), before, "the drag must never leave its original snapped value");
            }
            h.frame_with_modifiers(
                vec![egui::Event::PointerButton { pos: tip, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }],
                egui::Modifiers::NONE,
            );
            h.frames(4);
            assert_eq!(raw_values(&h), before);
            assert_eq!(crate::canvas::chamfer_editing(h.app.dialog.as_ref().unwrap()), Some(usize::from(secondary)));
            assert!(h.ctx.memory(|m| m.has_focus(canvas_id)), "the unchanged snapped drag must select its own floating text");
            // No Ctrl+A: this must replace the drag-selected text, not the opposite row.
            h.step(&json!({"text":"9 mm"})).unwrap();
            h.frames(4);
            assert!((blend_distance(&h, secondary) - 9.0).abs() < 1e-9);
            assert!((blend_distance(&h, !secondary) - sibling).abs() < 1e-9);
            let label = if secondary { "Distance 2" } else { "Distance 1" };
            let texts = value_box_texts(&h);
            assert!(texts.iter().any(|text| text == label) && texts.iter().any(|text| text == "9 mm"), "{texts:?}");
            assert_eq!(h.app.cam, camera);
            assert_eq!(h.app.session.doc.to_json(), design);
            assert_eq!(h.app.session.undo.len(), undo);
        }
    }
}

/// Frames until the fillet window's preview has settled after a drag: no preview running, and
/// the radius and the size the preview names as the largest that fits unchanged by one more frame.
/// A refused preview can name a larger size than the next one does, and a slow worker only answers
/// a frame later, so one frame after the drag may show an earlier answer. Bounded, so a preview
/// that never settles fails the test instead of hanging it.
fn settle_blend_preview(h: &mut Harness) {
    let mut last = None;
    for _ in 0..60 {
        h.frames_after_preview(1);
        let now = (value(h).to_bits(), h.app.preview.largest_fit().and_then(solidcraft_engine::kernel::BlendFit::length_mm).map(f64::to_bits));
        if !h.app.preview.busy && last == Some(now) {
            return;
        }
        last = Some(now);
    }
    panic!("the preview did not settle: {} mm, {:?}", value(h), h.app.preview.error);
}

/// #18722: a fillet's radius arrow dragged far past what the faces beside its edge allow stops at
/// the largest radius that fits, as the preview's refusal names it, not at the size under the
/// pointer. The first drag comes back to it once the preview names it; a later drag stops there
/// at once. A typed radius is not limited: the window names the size that fits instead.
#[test]
fn a_fillet_arrow_dragged_past_the_largest_radius_that_fits_stops_there() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "fit"}})).unwrap();
    h.app.session.selection = vec![edge(&h, Vec3::new(20.0, 0.0, 20.0))];
    h.app.start("solid.fillet");
    h.frames_after_preview(3);
    let (at, dir) = anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let dir = dir.unwrap();
    // 1000 mm along the arrow, far off the window: no round of that radius fits a 40 x 30 x 20
    // box.
    let far = at + dir * 1000.0;
    h.step(&json!({"drag": [{"handle": "arrow"}, {"world": [far.x, far.y, far.z]}], "ctrl": true})).unwrap();
    settle_blend_preview(&mut h);
    let Some(fit) = h.app.preview.largest_fit().and_then(solidcraft_engine::kernel::BlendFit::length_mm) else {
        panic!("the preview names the largest radius that fits: {} mm, {:?}", value(&h), h.app.preview.error)
    };
    assert!(fit > 2.0 && fit < 900.0, "the largest radius that fits: {fit}");
    assert!((value(&h) - fit).abs() < 1e-9, "the drag ends at the largest radius that fits: {} vs {fit}", value(&h));
    h.frames_after_preview(3);
    assert!(h.app.preview.error.is_none(), "the radius it stopped at builds: {:?}", h.app.preview.error);
    // A second drag past it stops there at once, without waiting for a preview.
    let (at, dir) = anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let far = at + dir.unwrap() * 1000.0;
    h.step(&json!({"drag": [{"handle": "arrow"}, {"world": [far.x, far.y, far.z]}], "ctrl": true})).unwrap();
    assert!((value(&h) - fit).abs() < 1e-9, "the second drag stops at the fit: {} vs {fit}", value(&h));
    // A typed radius stays as typed.
    let Some(Kind::Fillet { radius, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a fillet window") };
    *radius = "950 mm".into();
    h.frames_after_preview(4);
    assert!((value(&h) - 950.0).abs() < 1e-9, "a typed radius is not limited: {}", value(&h));
}

/// A 40 x 30 x 20 box seen from the front right above, with a blend's window on its top front
/// edge (or on its corner, for a Vertex Chamfer): a new one filled in by `fill`, or with `edit` the
/// one `params` make, opened again. With it the volume one Undo after OK gives back.
fn blend_of_sizes(edit: bool, command: &str, mut params: serde_json::Value, fill: impl Fn(&mut crate::dialogs::Dialog)) -> (Harness, f64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.call("ui.view", json!({"view": "iso"}));
    h.call("ui.camera", json!({"target": [20, 0, 15], "distance": 90}));
    let corner = command == "solid.vertex_chamfer";
    let mut back = BOX;
    if edit {
        params["name"] = json!("Blend");
        if corner {
            params["vertices"] = json!([[40, 0, 20]]);
        } else {
            params["edges"] = json!([[20, 0, 20]]);
        }
        h.app.run(command, params).unwrap();
        back = body_volume(&h);
        h.call("ui.editFeature", json!({"feature": "Blend"}));
    } else {
        let pick = if corner { Sel::Vertex { body: "Body1".into(), point: CORNER } } else { edge(&h, Vec3::new(20.0, 0.0, 20.0)) };
        h.app.session.selection = vec![pick];
        h.app.start(command);
        fill(h.app.dialog.as_mut().expect("the blend's window"));
    }
    settle_preview(&mut h);
    (h, back)
}

const CORNER: Vec3 = Vec3::new(40.0, 0.0, 20.0);

fn settle_preview(h: &mut Harness) {
    h.settle();
    for _ in 0..200 {
        h.frames_after_preview(2);
        if !h.app.preview.busy {
            return;
        }
    }
    panic!("the preview did not settle: {:?}", h.app.preview.error);
}

fn pointer(h: &mut Harness, at: egui::Pos2, press: Option<bool>) {
    let mut events = vec![egui::Event::PointerMoved(at)];
    if let Some(pressed) = press {
        events.push(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
    }
    h.frame_with(events);
    h.frame();
}

fn escape(h: &mut Harness) {
    let key = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![key(true)]);
    h.frame_with(vec![key(false)]);
}

fn on_screen(h: &mut Harness, p: Vec3) -> egui::Pos2 {
    let [x, y] = h.at(&json!({"world": [p.x, p.y, p.z]})).unwrap();
    egui::pos2(x as f32, y as f32)
}

/// Take the handle `name`, which must be free to be taken, and pull it to the point `to` in small
/// steps. The button stays down.
fn pull(h: &mut Harness, name: &str, to: Vec3) {
    let from = crate::scenario::handle_at(name).unwrap_or_else(|| panic!("no {name}: {:?}", h.app.preview.error));
    assert!(!crate::shell::covered(&h.app, from), "{name} at {from:?} is under a panel");
    pointer(h, from, None);
    pointer(h, from, Some(true));
    let to = on_screen(h, to);
    for k in 1..=8 {
        pointer(h, from + (to - from) * (k as f32 / 8.0), None);
    }
}

fn release(h: &mut Harness) {
    let at = h.ctx.input(|i| i.pointer.latest_pos()).unwrap_or_default();
    pointer(h, at, Some(false));
    settle_preview(h);
}

fn ok(h: &mut Harness) {
    crate::dialogs::confirm(&mut h.app);
    h.settle();
    assert!(h.app.dialog.is_none(), "OK: {:?} {:?}", h.app.status, h.app.dialog.as_ref().map(|d| &d.error));
}

fn body_volume(h: &Harness) -> f64 {
    solidcraft_engine::kernel::measure(&h.app.session.world_state().unwrap().body("Body1").unwrap().body).unwrap().volume
}

const BOX: f64 = 40.0 * 30.0 * 20.0;

/// One Undo takes a new blend away, and gives an edited one its sizes back.
fn undone(h: &mut Harness, back: f64) {
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((body_volume(h) - back).abs() < 1e-6, "one Undo: {} vs {back}", body_volume(h));
}

fn mm(h: &Harness, text: &str) -> f64 {
    h.app.session.doc.eval(text, solidcraft_engine::doc::expr::Kind::Length).unwrap()
}

/// The open window's radius at the start, at its middle points (each with its place) and at the end.
fn radii(h: &Harness) -> (f64, Vec<(f64, f64)>, f64) {
    let d = h.app.dialog.as_ref().expect("the fillet's window");
    let mids = crate::dialogs::mid_points(&d.extra).into_iter().map(|(t, r)| (t, mm(h, &r))).collect();
    (value(h), mids, mm(h, d.extra["radius2"].as_str().unwrap()))
}

fn variable(edit: bool, radii: [&str; 2], mid: serde_json::Value) -> (Harness, f64) {
    let params = json!({"type": "variable", "radius": radii[0], "radius2": radii[1], "mid": mid, "start": [0, 0, 20]});
    let extra = params.clone();
    let (h, back) = blend_of_sizes(edit, "solid.fillet", params, |d| {
        for key in ["type", "radius2", "mid"] {
            d.extra.insert(key.into(), extra[key].clone());
        }
        let Kind::Fillet { radius, .. } = &mut d.kind else { panic!("a fillet window") };
        *radius = radii[0].into();
    });
    assert!(h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
    (h, back)
}

/// The point `size` along a variable fillet's arrow at `t` of the box's top front edge.
fn round_centre(t: f64, size: f64) -> Vec3 {
    let s = std::f64::consts::FRAC_1_SQRT_2 * size;
    Vec3::new(40.0 * t, s, 20.0 - s)
}

/// #41264: a variable fillet has an arrow at its start, its middle and its end, each at its place
/// on the edge, and each changes its own radius alone.
#[test]
fn each_radius_of_a_variable_fillet_has_its_own_arrow() {
    for edit in [false, true] {
        let (mut h, back) = variable(edit, ["2 mm", "2 mm"], json!([[0.5, "3 mm"]]));
        assert_eq!(radii(&h), (2.0, vec![(0.5, 3.0)], 2.0), "edit {edit}");
        for (name, t, size) in [("arrow", 0.0, 2.0), ("blend_mid0", 0.5, 3.0), ("arrow2", 1.0, 2.0)] {
            let (tip, at) = (crate::scenario::handle_at(name).expect(name), on_screen(&mut h, round_centre(t, size)));
            assert!(tip.distance(at) < 1.0, "edit {edit}: {name} ends on its radius: {tip:?} {at:?}");
        }
        pull(&mut h, "arrow2", round_centre(1.0, 5.0));
        release(&mut h);
        assert_eq!(radii(&h), (2.0, vec![(0.5, 3.0)], 5.0), "edit {edit}: the end alone");
        pull(&mut h, "blend_mid0", round_centre(0.5, 4.0));
        release(&mut h);
        assert_eq!(radii(&h), (2.0, vec![(0.5, 4.0)], 5.0), "edit {edit}: the middle alone");
        pull(&mut h, "arrow", round_centre(0.0, 1.0));
        release(&mut h);
        assert_eq!(radii(&h), (1.0, vec![(0.5, 4.0)], 5.0), "edit {edit}: the start alone");
        assert!(h.app.preview.error.is_none(), "edit {edit}: {:?}", h.app.preview.error);
        ok(&mut h);
        assert!(body_volume(&h) < back, "edit {edit}: more is rounded off");
        undone(&mut h, back);
    }
}

/// #41264: Esc while an arrow is pulled gives its value back and leaves the window open, and the
/// arrow rests until the button comes up.
#[test]
fn escape_gives_back_the_value_a_blends_arrow_had() {
    let (mut h, _) = variable(true, ["2 mm", "2 mm"], json!([]));
    pull(&mut h, "arrow2", round_centre(1.0, 5.0));
    assert_eq!(radii(&h).2, 5.0);
    escape(&mut h);
    assert_eq!(radii(&h), (2.0, vec![], 2.0));
    let on = on_screen(&mut h, round_centre(1.0, 4.0));
    pointer(&mut h, on, None);
    assert_eq!(radii(&h).2, 2.0, "the arrow rests until the button comes up");
    release(&mut h);
    assert!(h.app.dialog.is_some(), "Esc takes the pull back, not the window");
    pull(&mut h, "arrow2", round_centre(1.0, 4.0));
    release(&mut h);
    assert_eq!(radii(&h).2, 4.0, "the next pull works");
    escape(&mut h);
    assert!(h.app.dialog.is_none(), "with no pull Esc closes the window");
}

/// #41264: a middle radius slides along the edge by its diamond, between its neighbours, and its
/// radius stays.
#[test]
fn a_middle_radius_slides_between_its_neighbours() {
    for edit in [false, true] {
        let (mut h, back) = variable(edit, ["2 mm", "2 mm"], json!([[0.3, "3 mm"], [0.7, "4 mm"]]));
        let slide = |h: &mut Harness, name: &str, by: f64| {
            // From the diamond, which stands beside the edge, as far as the point on the edge moves.
            let grip = crate::scenario::handle_at(name).unwrap_or_else(|| panic!("no {name}"));
            let (a, b) = (on_screen(h, round_centre(0.0, 0.0)), on_screen(h, round_centre(1.0, 0.0)));
            assert!(!crate::shell::covered(&h.app, grip), "{name} at {grip:?} is under a panel");
            pointer(h, grip, None);
            pointer(h, grip, Some(true));
            for k in 1..=8 {
                pointer(h, grip + (b - a) * (by * f64::from(k) / 8.0) as f32, None);
            }
        };
        slide(&mut h, "blend_place0", 0.2);
        release(&mut h);
        let (_, mids, _) = radii(&h);
        assert!((mids[0].0 - 0.5).abs() < 0.011, "edit {edit}: {mids:?}");
        assert_eq!((mids[0].1, mids[1]), (3.0, (0.7, 4.0)), "edit {edit}: only its place changes");
        // Past its neighbour it stops beside it.
        slide(&mut h, "blend_place0", 0.45);
        assert_eq!(radii(&h).1, [(0.69, 3.0), (0.7, 4.0)], "edit {edit}: the order stays");
        escape(&mut h);
        release(&mut h);
        assert_eq!(radii(&h).1, mids, "edit {edit}: Esc puts it back");
        assert!(h.app.preview.error.is_none(), "edit {edit}: {:?}", h.app.preview.error);
        ok(&mut h);
        undone(&mut h, back);
    }
}

/// #41264: a pull past what fits comes back to the largest size that builds, also where the refusal
/// names none: here a fillet of two distances, whose second runs down the box's 20 mm front face.
/// The next pull stops there at once.
#[test]
fn a_two_distance_fillets_arrow_stops_at_the_largest_distance_that_builds() {
    let params = json!({"type": "two_distance", "distance": 3, "distance2": 3, "flip": false});
    let (mut h, _) = blend_of_sizes(false, "solid.fillet", params, |d| {
        d.extra.insert("type".into(), json!("two_distance"));
        let Kind::Fillet { radius, distance2, flip, .. } = &mut d.kind else { panic!("a fillet window") };
        (*radius, *distance2, *flip) = ("3 mm".into(), "3 mm".into(), false);
    });
    let sizes = |h: &Harness| {
        let Some(Kind::Fillet { radius, distance2, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("its window") };
        (mm(h, radius), mm(h, distance2))
    };
    let down = |size: f64| Vec3::new(20.0, 0.0, 20.0 - size);
    let mut stops = Vec::new();
    for _ in 0..2 {
        pull(&mut h, "arrow2", down(32.0));
        if !stops.is_empty() {
            assert_eq!(sizes(&h).1, stops[0], "held");
        }
        release(&mut h);
        for _ in 0..30 {
            settle_preview(&mut h);
        }
        assert!(h.app.preview.error.is_none(), "{:?} {:?}", sizes(&h), h.app.preview.error);
        assert_eq!(sizes(&h).0, 3.0, "the other stays");
        stops.push(sizes(&h).1);
    }
    assert!(stops[0] > 19.0 && stops[0] <= 20.0 && stops[0] == stops[1], "{stops:?}");
}

/// #41264: with Tangent Chain a variable fillet's arrows stand along the whole chain it rounds, not
/// along the picked edge alone. The box's corner at x 40, y 0 is rounded by 10 mm, so the chain of
/// the top front edge runs 30 mm, a quarter circle and 20 mm more, to x 40, y 30.
#[test]
fn a_variable_fillets_arrows_stand_along_its_tangent_chain() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("solid.fillet", json!({"edges": [[40, 0, 10]], "radius": 10})).unwrap();
    h.call("ui.view", json!({"view": "iso"}));
    h.call("ui.camera", json!({"target": [20, 10, 15], "distance": 110}));
    let sizes =
        json!({"edges": [[15, 0, 20]], "type": "variable", "radius": 2, "radius2": 3, "mid": [[0.5, 4]], "start": [0, 0, 20], "name": "Blend"});
    h.app.run("solid.fillet", sizes).unwrap();
    let rounded = body_volume(&h);
    h.call("ui.editFeature", json!({"feature": "Blend"}));
    settle_preview(&mut h);
    let s = std::f64::consts::FRAC_1_SQRT_2;
    // Half the chain is as far into the quarter circle as half of what the second line is shorter.
    let turned = (0.5 * (50.0 + 10.0 * std::f64::consts::FRAC_PI_2) - 30.0) / 10.0;
    let (sin, cos) = turned.det_sin_cos();
    let mid = Vec3::new(30.0 + 10.0 * sin, 10.0 - 10.0 * cos, 20.0) + (Vec3::new(-sin, cos, 0.0) + Vec3::new(0.0, 0.0, -1.0)) * (s * 4.0);
    let end = |r: f64| Vec3::new(40.0 - s * r, 30.0, 20.0 - s * r);
    for (name, at) in [("arrow", Vec3::new(0.0, s * 2.0, 20.0 - s * 2.0)), ("blend_mid0", mid), ("arrow2", end(3.0))] {
        let (tip, at) = (crate::scenario::handle_at(name).expect(name), on_screen(&mut h, at));
        assert!(tip.distance(at) < 2.0, "{name}: {tip:?} {at:?}");
    }
    pull(&mut h, "arrow2", end(5.0));
    release(&mut h);
    assert_eq!(radii(&h), (2.0, vec![(0.5, 4.0)], 5.0));
    ok(&mut h);
    assert!(body_volume(&h) < rounded, "more is rounded off");
}

/// #41264: a radius that is a parameter's name pulls the parameter, which OK sets with the fillet in
/// one step; the next pull goes on from there. A formula is not replaced: it has no arrow.
#[test]
fn an_arrow_pulls_the_parameter_its_field_names() {
    for edit in [false, true] {
        let mut h = blend_with_parameters(edit, "rim");
        pull(&mut h, "arrow2", round_centre(1.0, 4.0));
        release(&mut h);
        assert_eq!(h.app.session.doc.param("rim").unwrap().expr, "2 mm", "edit {edit}: nothing changes before OK");
        pull(&mut h, "arrow2", round_centre(1.0, 5.0));
        release(&mut h);
        ok(&mut h);
        assert_eq!(h.app.session.doc.param("rim").unwrap().expr, "5.00 mm", "edit {edit}");
        let kind = serde_json::to_string(&h.app.session.doc.features.last().unwrap().kind).unwrap();
        assert!(kind.contains("rim"), "edit {edit}: the field keeps the name: {kind}");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.param("rim").unwrap().expr, "2 mm", "edit {edit}: one Undo for both");
    }
    let _h = blend_with_parameters(true, "rim * 1.5");
    assert!(crate::scenario::handle_at("arrow").is_some());
    assert!(crate::scenario::handle_at("arrow2").is_none(), "a formula has no arrow");
}

/// A variable fillet from 1 mm to `end`, with a parameter `rim` of 2 mm.
fn blend_with_parameters(edit: bool, end: &str) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.app.run("parameters.add", json!({"name": "rim", "expression": "2 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.call("ui.view", json!({"view": "iso"}));
    h.call("ui.camera", json!({"target": [20, 0, 15], "distance": 90}));
    if edit {
        let params = json!({"edges": [[20, 0, 20]], "type": "variable", "radius": 1, "radius2": end, "start": [0, 0, 20], "name": "Blend"});
        h.app.run("solid.fillet", params).unwrap();
        h.call("ui.editFeature", json!({"feature": "Blend"}));
    } else {
        h.app.session.selection = vec![edge(&h, Vec3::new(20.0, 0.0, 20.0))];
        h.app.start("solid.fillet");
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("type".into(), json!("variable"));
        d.extra.insert("radius2".into(), json!(end));
        let Kind::Fillet { radius, .. } = &mut d.kind else { panic!("a fillet window") };
        *radius = "1 mm".into();
    }
    settle_preview(&mut h);
    h
}

/// #41264: every grip of a variable fillet with a start, a middle and an end can be reached at
/// 1280 x 720 and at 960 x 600, and where the edge is too short on screen for them all the start and
/// the end keep theirs.
#[test]
fn the_grips_of_a_variable_fillet_can_be_reached_in_small_windows() {
    let (mut h, _) = variable(true, ["2 mm", "3 mm"], json!([[0.5, "4 mm"]]));
    let names = ["arrow", "blend_mid0", "blend_place0", "arrow2"];
    for (width, height, yaw) in [(1280, 720, None), (960, 600, None), (960, 600, Some(0.35))] {
        h.call("ui.resize", json!({"width": width, "height": height}));
        if let Some(yaw) = yaw {
            // The end's arrow beside the window, with the middle point's handles on its other side.
            h.call("ui.camera", json!({"target": [20, 8, 12], "distance": 95, "yaw": yaw, "pitch": 0.5}));
        }
        settle_preview(&mut h);
        let at: Vec<egui::Pos2> = names.iter().map(|n| crate::scenario::handle_at(n).unwrap_or_else(|| panic!("{width}: no {n}"))).collect();
        for tag in ["Mid Radius 4 mm", "End Radius 3 mm"] {
            assert!(painted(&h, tag), "{width}: {tag}");
        }
        let field = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the value box");
        for (i, p) in at.iter().enumerate() {
            assert!(!crate::shell::covered(&h.app, *p), "{width}: {} at {p:?} is under a panel", names[i]);
            assert!(!field.contains(*p), "{width}: the value box {field:?} covers {} at {p:?}", names[i]);
            for (j, q) in at.iter().enumerate().skip(i + 1) {
                assert!(p.distance(*q) > 12.0, "{width}: {} and {} are at one place: {p:?} {q:?}", names[i], names[j]);
            }
        }
    }
    h.call("ui.camera", json!({"target": [20, 0, 15], "distance": 3000}));
    settle_preview(&mut h);
    let shown = names.map(|n| crate::scenario::handle_at(n).is_some());
    assert_eq!(shown, [true, false, false, true], "far away");
}

/// #41264: a fillet of two distances has an arrow along each face, as a chamfer has, and swapping
/// the sides swaps the arrows.
#[test]
fn a_two_distance_fillet_has_an_arrow_along_each_face() {
    let (top, front) = (Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, -1.0));
    let at = Vec3::new(20.0, 0.0, 20.0);
    for (edit, flip) in [(false, false), (false, true), (true, false), (true, true)] {
        let params = json!({"type": "two_distance", "distance": 3, "distance2": 3, "flip": flip});
        let (mut h, back) = blend_of_sizes(edit, "solid.fillet", params, |d| {
            d.extra.insert("type".into(), json!("two_distance"));
            let Kind::Fillet { radius, distance2, flip: f, .. } = &mut d.kind else { panic!("a fillet window") };
            (*radius, *distance2, *f) = ("3 mm".into(), "3 mm".into(), flip);
        });
        let (first, second) = if flip { (front, top) } else { (top, front) };
        for (name, dir) in [("arrow", first), ("arrow2", second)] {
            let (tip, end) = (crate::scenario::handle_at(name).expect(name), on_screen(&mut h, at + dir * 3.0));
            assert!(tip.distance(end) < 1.0, "edit {edit}, flip {flip}: {name} {tip:?} {end:?}");
        }
        pull(&mut h, "arrow2", at + second * 5.0);
        release(&mut h);
        assert_eq!((blend_distance(&h, false), blend_distance(&h, true)), (3.0, 5.0), "edit {edit}, flip {flip}");
        assert!(h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
        ok(&mut h);
        // The round reaches 5 mm along the second face and 3 mm along the first.
        let (lo, hi) = (at + second * 4.5, at + second * 5.1);
        let st = h.app.session.world_state().unwrap();
        let body = &st.body("Body1").unwrap().body;
        let away = |p: Vec3| body.contains(p + (first + second) * 1e-3);
        assert!(!away(lo) && away(hi), "edit {edit}, flip {flip}: Distance 2 runs along its arrow");
        undone(&mut h, back);
    }
}

/// #41264: a chamfer's angle turns by its grip, from its first face, and the distance stays.
/// 4 mm at 45 degrees takes 320 mm³ from a 40 mm edge, at 30 degrees 184.8 mm³.
#[test]
fn turning_a_chamfers_angle_keeps_its_distance() {
    for edit in [false, true] {
        let (mut h, back) = blend_of_sizes(edit, "solid.chamfer", json!({"distance": 4, "angle": 45}), |d| {
            let Kind::Fillet { radius, ctype, angle, .. } = &mut d.kind else { panic!("a chamfer window") };
            (*radius, *ctype, *angle) = ("4 mm".into(), 2, "45 deg".into());
        });
        // The angle turns about the chamfer's point on the top face, from the edge down.
        let turned = |angle: f64| Vec3::new(20.0, 4.0 - 10.0 * angle.to_radians().det_cos(), 20.0 - 10.0 * angle.to_radians().det_sin());
        let grip = crate::scenario::handle_at("blend_angle").expect("the angle's grip");
        let (centre, on) = (on_screen(&mut h, Vec3::new(20.0, 4.0, 20.0)), on_screen(&mut h, turned(45.0)));
        let off = (grip - centre).normalized() - (on - centre).normalized();
        assert!(off.length() < 0.02, "edit {edit}: the grip is at the angle: {grip:?} {on:?}");
        assert!(painted(&h, "Angle 45 deg"), "edit {edit}: the angle's name and value beside its grip");
        pull(&mut h, "blend_angle", turned(30.0));
        let read = |h: &Harness| {
            let Some(Kind::Fillet { radius, angle, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("a chamfer window") };
            (mm(h, radius), h.app.session.doc.eval(angle, solidcraft_engine::doc::expr::Kind::Angle).unwrap().to_degrees())
        };
        let (distance, angle) = read(&h);
        assert!(distance == 4.0 && (angle - 30.0).abs() < 1e-9, "edit {edit}: {distance} {angle}");
        escape(&mut h);
        assert!((read(&h).1 - 45.0).abs() < 1e-9, "edit {edit}: Esc");
        release(&mut h);
        pull(&mut h, "blend_angle", turned(30.0));
        release(&mut h);
        ok(&mut h);
        let removed = BOX - body_volume(&h);
        assert!((removed - 0.5 * 4.0 * 4.0 * 30f64.to_radians().det_tan() * 40.0).abs() < 1e-3, "edit {edit}: {removed}");
        undone(&mut h, back);
    }
}

/// #41264: a Vertex Chamfer's arrow runs along an edge of the corner and moves all three distances
/// while the others are empty; each distance given has its own, along its own edge. 5 mm takes
/// 20.83 mm³ from a box's corner and 8 mm 85.33 mm³.
#[test]
fn a_vertex_chamfer_has_an_arrow_for_each_distance() {
    let along = [Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, -1.0)];
    let set = |texts: [&'static str; 3]| {
        move |d: &mut crate::dialogs::Dialog| {
            let Kind::VertexChamfer { distance, distance2, distance3 } = &mut d.kind else { panic!("its window") };
            (*distance, *distance2, *distance3) = (texts[0].into(), texts[1].into(), texts[2].into());
        }
    };
    for edit in [false, true] {
        let (mut h, back) = blend_of_sizes(edit, "solid.vertex_chamfer", json!({"distance": 5}), set(["5 mm", "", ""]));
        assert!(crate::scenario::handle_at("arrow2").is_none() && crate::scenario::handle_at("arrow3").is_none(), "edit {edit}");
        pull(&mut h, "arrow", CORNER + along[0] * 8.0);
        release(&mut h);
        ok(&mut h);
        let removed = BOX - body_volume(&h);
        assert!((removed - 512.0 / 6.0).abs() < 1e-6, "edit {edit}: {removed}");
        undone(&mut h, back);

        let sizes = json!({"distance": 5, "distance2": 4, "distance3": 3});
        let (mut h, _) = blend_of_sizes(edit, "solid.vertex_chamfer", sizes, set(["5 mm", "4 mm", "3 mm"]));
        for ((name, dir), size) in ["arrow", "arrow2", "arrow3"].into_iter().zip(along).zip([5.0, 4.0, 3.0]) {
            let (tip, end) = (crate::scenario::handle_at(name).expect(name), on_screen(&mut h, CORNER + dir * size));
            assert!(tip.distance(end) < 1.0, "edit {edit}: {name} {tip:?} {end:?}");
        }
        for tag in ["Distance 2 4 mm", "Distance 3 3 mm"] {
            assert!(painted(&h, tag), "edit {edit}: {tag}");
        }
        pull(&mut h, "arrow3", CORNER + along[2] * 6.0);
        release(&mut h);
        ok(&mut h);
        let removed = BOX - body_volume(&h);
        assert!((removed - 5.0 * 4.0 * 6.0 / 6.0).abs() < 1e-6, "edit {edit}: {removed}");
        // Each size was cut along its own arrow's edge.
        let st = h.app.session.world_state().unwrap();
        let body = &st.body("Body1").unwrap().body;
        for (dir, size) in along.into_iter().zip([5.0, 4.0, 6.0]) {
            let kept = [size - 0.1, size + 0.1].map(|at| body.contains(CORNER + dir * at));
            assert_eq!(kept, [false, true], "edit {edit}: {size} mm along {dir:?}");
        }
    }
    // The cut ends at the end of the shortest edge it runs along, 20 mm.
    let (mut h, _) = blend_of_sizes(false, "solid.vertex_chamfer", json!({}), set(["5 mm", "", ""]));
    pull(&mut h, "arrow", CORNER + along[0] * 30.0);
    release(&mut h);
    assert!(h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
    let Some(Kind::VertexChamfer { distance, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("its window") };
    assert_eq!(mm(&h, distance), 20.0);
}

/// A floor 40 x 30 and a wall 40 long and 20 high standing on it 15 mm in, from 5 mm below it, with
/// the window of a blend between the wall and the 15 mm of floor before it: a new one filled in by
/// `fill`, or with `edit` the one `params` make, opened again. The two are in a component moved by
/// `moved` along x. With it the area one Undo after OK gives back.
fn surface_blend(
    edit: bool,
    moved: f64,
    command: &str,
    mut params: serde_json::Value,
    fill: impl Fn(&mut crate::dialogs_surface::Surf),
) -> (Harness, f64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    for (name, plane, from, to) in
        [("Floor", json!("XY"), [0, 0], [40, 30]), ("Wall", json!({"origin": [0, 15, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}), [0, -5], [40, 20])]
    {
        h.app.run("sketch.create", json!({"plane": plane, "name": name})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": from, "p1": to})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("surface.patch", json!({"sketch": name, "body_name": name})).unwrap();
    }
    if moved != 0.0 {
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": "Part:1", "space": "world", "translate": [moved, 0, 0]})).unwrap();
    }
    h.call("ui.view", json!({"view": "iso"}));
    h.call("ui.camera", json!({"target": [moved + 20.0, 15, 5], "distance": 90}));
    let (floor, wall) = (Vec3::new(moved + 20.0, 7.0, 0.0), Vec3::new(moved + 20.0, 15.0, 15.0));
    let mut back = 40.0 * 30.0 + 40.0 * 25.0;
    if edit {
        params["name"] = json!("Blend");
        params["a"] = json!({"body": "Floor", "point": [floor.x, floor.y, floor.z]});
        params["b"] = json!({"body": "Wall", "point": [wall.x, wall.y, wall.z]});
        h.app.run(command, params).unwrap();
        back = surface_area(&h);
        h.call("ui.editFeature", json!({"feature": "Blend"}));
    } else {
        let face = |body: &str, point| Sel::Face { body: body.into(), index: 0, point };
        h.app.session.selection = vec![face("Floor", floor), face("Wall", wall)];
        h.app.start(command);
        let Some(Kind::Surface(surf)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a surface blend's window") };
        fill(surf);
    }
    settle_preview(&mut h);
    assert!(h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
    (h, back)
}

fn surface_area(h: &Harness) -> f64 {
    let st = h.app.session.world_state().unwrap();
    st.bodies.iter().map(|b| solidcraft_engine::kernel::measure(&b.body).unwrap().area).sum()
}

/// #41264: a Surface Fillet's arrow stands at the middle of the seam of its surfaces and sets the
/// radius, also where the surfaces are in a component that has moved.
#[test]
fn a_surface_fillets_arrow_sets_its_radius_at_the_seam() {
    let area = |r: f64| 40.0 * (15.0 - r) + 40.0 * (20.0 - r) + 40.0 * std::f64::consts::FRAC_PI_2 * r;
    for (edit, moved) in [(false, 0.0), (true, 0.0), (false, 60.0), (true, 60.0)] {
        let (mut h, back) = surface_blend(edit, moved, "surface.fillet", json!({"radius": 2}), |surf| {
            let crate::dialogs_surface::Surf::Fillet { radius, .. } = surf else { panic!("its window") };
            *radius = "2 mm".into();
        });
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let centre = |r: f64| Vec3::new(moved + 20.0, 15.0 - s * r, s * r);
        let (tip, end) = (crate::scenario::handle_at("arrow").expect("its arrow"), on_screen(&mut h, centre(2.0)));
        assert!(tip.distance(end) < 1.0, "edit {edit}, moved {moved}: {tip:?} {end:?}");
        pull(&mut h, "arrow", centre(6.0));
        escape(&mut h);
        release(&mut h);
        let read = |h: &Harness| {
            let Some(Kind::Surface(crate::dialogs_surface::Surf::Fillet { radius, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else {
                panic!("its window")
            };
            mm(h, radius)
        };
        assert_eq!(read(&h), 2.0, "edit {edit}, moved {moved}: Esc");
        pull(&mut h, "arrow", centre(5.0));
        release(&mut h);
        assert_eq!(read(&h), 5.0, "edit {edit}, moved {moved}");
        ok(&mut h);
        assert!((surface_area(&h) - area(5.0)).abs() < 1e-3, "edit {edit}, moved {moved}: {} vs {}", surface_area(&h), area(5.0));
        h.app.run("edit.undo", json!({})).unwrap();
        assert!((surface_area(&h) - back).abs() < 1e-3, "edit {edit}, moved {moved}: one Undo: {} vs {back}", surface_area(&h));
    }
}

/// #41264: a Surface Chamfer has its arrows and its angle's grip there too, the first distance along
/// the floor, which faces up most, and with Flip along the wall.
#[test]
fn a_surface_chamfers_handles_set_its_distances_and_angle() {
    use crate::dialogs_surface::Surf;
    let (floor, wall) = (Vec3::new(0.0, -1.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
    let at = Vec3::new(20.0, 15.0, 0.0);
    let sizes = |h: &Harness| {
        let Some(Kind::Surface(Surf::Chamfer { distance, distance2, angle, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else {
            panic!("its window")
        };
        let angle = h.app.session.doc.eval(angle, solidcraft_engine::doc::expr::Kind::Angle).unwrap().to_degrees();
        (mm(h, distance), mm(h, distance2), angle.round())
    };
    let area = |on_floor: f64, on_wall: f64| 40.0 * (15.0 - on_floor + 20.0 - on_wall + on_floor.det_hypot(on_wall));
    for (edit, flip) in [(false, false), (true, false), (true, true)] {
        let (first, second) = if flip { (wall, floor) } else { (floor, wall) };
        let (mut h, _) = surface_blend(edit, 0.0, "surface.chamfer", json!({"distance": 3, "distance2": 3, "flip": flip}), |surf| {
            let Surf::Chamfer { distance, ctype, distance2, .. } = surf else { panic!("its window") };
            (*distance, *ctype, *distance2) = ("3 mm".into(), 1, "3 mm".into());
        });
        pull(&mut h, "arrow2", at + second * 5.0);
        release(&mut h);
        pull(&mut h, "arrow", at + first * 2.0);
        release(&mut h);
        assert_eq!((sizes(&h).0, sizes(&h).1), (2.0, 5.0), "edit {edit}, flip {flip}");
        ok(&mut h);
        let want = if flip { area(5.0, 2.0) } else { area(2.0, 5.0) };
        assert!((surface_area(&h) - want).abs() < 1e-3, "edit {edit}, flip {flip}: {} vs {want}", surface_area(&h));
    }
    for edit in [false, true] {
        let (mut h, _) = surface_blend(edit, 0.0, "surface.chamfer", json!({"distance": 4, "angle": 45}), |surf| {
            let Surf::Chamfer { distance, ctype, angle, .. } = surf else { panic!("its window") };
            (*distance, *ctype, *angle) = ("4 mm".into(), 2, "45 deg".into());
        });
        assert!(crate::scenario::handle_at("arrow").is_some(), "edit {edit}: the distance's arrow");
        let (sin, cos) = 30f64.to_radians().det_sin_cos();
        pull(&mut h, "blend_angle", at + floor * (4.0 - 10.0 * cos) + wall * (10.0 * sin));
        release(&mut h);
        assert_eq!((sizes(&h).0, sizes(&h).2), (4.0, 30.0), "edit {edit}");
        ok(&mut h);
        let want = area(4.0, 4.0 * 30f64.to_radians().det_tan());
        assert!((surface_area(&h) - want).abs() < 1e-3, "edit {edit}: {} vs {want}", surface_area(&h));
    }
}

fn undo_key(h: &mut Harness, back: bool) {
    let modifiers = egui::Modifiers { ctrl: true, command: true, shift: !back, ..Default::default() };
    for pressed in [true, false] {
        h.frame_with(vec![egui::Event::Key { key: egui::Key::Z, physical_key: None, pressed, repeat: false, modifiers }]);
    }
}

/// #41264: two arrows pull two parameters, and OK sets both with the fillet in one step. Undo, Redo
/// and Esc in the window bring back which parameters its arrows had set with the fields' texts, so
/// a value typed for one afterwards is refused as it is without a pull.
#[test]
fn two_arrows_pull_two_parameters() {
    for edit in [false, true] {
        let mut h = blend_with_parameters(false, "rim");
        h.app.run("parameters.add", json!({"name": "start", "expression": "1 mm"})).unwrap();
        if edit {
            escape(&mut h);
            let params =
                json!({"edges": [[20, 0, 20]], "type": "variable", "radius": "start", "radius2": "rim", "start": [0, 0, 20], "name": "Blend"});
            h.app.run("solid.fillet", params).unwrap();
            h.call("ui.editFeature", json!({"feature": "Blend"}));
        } else {
            let Some(Kind::Fillet { radius, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a fillet window") };
            *radius = "start".into();
        }
        settle_preview(&mut h);
        let pulled = |h: &Harness| h.app.dialog.as_ref().unwrap().pulled_parameters.iter().cloned().collect::<Vec<_>>();
        pull(&mut h, "arrow2", round_centre(1.0, 4.0));
        release(&mut h);
        pull(&mut h, "arrow", round_centre(0.0, 3.0));
        assert_eq!(pulled(&h), ["rim", "start"], "edit {edit}");
        escape(&mut h);
        assert_eq!(pulled(&h), ["rim"], "edit {edit}: Esc");
        release(&mut h);
        pull(&mut h, "arrow", round_centre(0.0, 3.0));
        release(&mut h);
        undo_key(&mut h, true);
        assert_eq!(pulled(&h), ["rim"], "edit {edit}: Undo");
        undo_key(&mut h, true);
        assert!(pulled(&h).is_empty(), "edit {edit}: Undo of both");
        undo_key(&mut h, false);
        undo_key(&mut h, false);
        assert_eq!(pulled(&h), ["rim", "start"], "edit {edit}: Redo");
        settle_preview(&mut h);
        assert!(h.app.preview.error.is_none(), "edit {edit}: {:?}", h.app.preview.error);
        ok(&mut h);
        let values = |h: &Harness| ["start", "rim"].map(|name| h.app.session.doc.param(name).unwrap().expr.clone());
        assert_eq!(values(&h), ["3.00 mm", "4.00 mm"], "edit {edit}");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(values(&h), ["1 mm", "2 mm"], "edit {edit}: one Undo for both");
    }
}

/// #41264: Esc on an arrow gives back a size typed past the largest that fits as it was typed. The
/// answer of the preview, which comes after it, does not bring the size down to the largest, as it
/// does for one that was pulled there.
#[test]
fn a_size_escape_gave_back_is_not_limited_by_a_later_answer() {
    // Pressed and not moved, and pulled away: either way the value comes back.
    for (angle, by) in [(false, 0.0), (false, 30.0), (true, 0.0), (true, 30.0)] {
        let command = if angle { "solid.chamfer" } else { "solid.fillet" };
        let (mut h, _) = blend_of_sizes(false, command, json!({}), |d| {
            let Kind::Fillet { ctype, .. } = &mut d.kind else { panic!("its window") };
            if angle {
                *ctype = 2;
            }
        });
        h.call("ui.camera", json!({"target": [20, 0, 0], "distance": 250}));
        settle_preview(&mut h);
        let Some(Kind::Fillet { radius, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("its window") };
        *radius = "102 mm".into();
        h.frame();
        let tip = crate::scenario::handle_at("arrow").expect("its arrow");
        pointer(&mut h, tip, None);
        pointer(&mut h, tip, Some(true));
        pointer(&mut h, tip + egui::vec2(by, by), None);
        escape(&mut h);
        assert_eq!(value(&h), 102.0, "angle {angle}, moved {by}: Esc");
        settle_preview(&mut h);
        release(&mut h);
        assert!(h.app.preview.largest_fit().is_some(), "angle {angle}: 102 mm does not fit");
        assert_eq!(value(&h), 102.0, "angle {angle}, moved {by}");
    }
}

/// #41264: a vertex chamfer's arrows run along the edges its distances are cut along also where the
/// box's component is turned, here by 90 degrees about Z: the cut goes by the box's own axes.
#[test]
fn a_vertex_chamfers_arrows_follow_a_turned_component() {
    // The box's corner (40, 0, 20), and its own -X, +Y and -Z there, turned.
    let corner = Vec3::new(0.0, 40.0, 20.0);
    let along = [Vec3::new(0.0, -1.0, 0.0), Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, -1.0)];
    for edit in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": "Part:1", "rotate_axis": [0, 0, 1], "angle": "90 deg"})).unwrap();
        h.call("ui.view", json!({"view": "iso"}));
        h.call("ui.camera", json!({"target": [corner.x, corner.y, corner.z], "distance": 90}));
        let body = h.app.session.world_state().unwrap().bodies[0].name.clone();
        if edit {
            let vertices = json!([[corner.x, corner.y, corner.z]]);
            h.app
                .run(
                    "solid.vertex_chamfer",
                    json!({"vertices": vertices, "body": body, "distance": 7, "distance2": 5, "distance3": 3, "name": "Blend"}),
                )
                .unwrap();
            h.call("ui.editFeature", json!({"feature": "Blend"}));
        } else {
            h.app.session.selection = vec![Sel::Vertex { body: body.clone(), point: corner }];
            h.app.start("solid.vertex_chamfer");
            let Some(Kind::VertexChamfer { distance, distance2, distance3 }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else {
                panic!("its window")
            };
            (*distance, *distance2, *distance3) = ("7 mm".into(), "5 mm".into(), "3 mm".into());
        }
        settle_preview(&mut h);
        assert!(h.app.preview.error.is_none(), "edit {edit}: {:?}", h.app.preview.error);
        for ((name, dir), size) in ["arrow", "arrow2", "arrow3"].into_iter().zip(along).zip([7.0, 5.0, 3.0]) {
            let (tip, end) = (crate::scenario::handle_at(name).expect(name), on_screen(&mut h, corner + dir * size));
            assert!(tip.distance(end) < 1.0, "edit {edit}: {name} {tip:?} {end:?}");
        }
        ok(&mut h);
        let st = h.app.session.world_state().unwrap();
        for (dir, size) in along.into_iter().zip([7.0, 5.0, 3.0]) {
            let kept = [size - 0.1, size + 0.1].map(|at| st.bodies[0].body.contains(corner + dir * at));
            assert_eq!(kept, [false, true], "edit {edit}: {size} mm along {dir:?}");
        }
    }
}

/// #41264: with the design in two views of a window, which both draw the arrows, a pull past what
/// fits comes back to the largest distance that builds too: a size counts as built only once the
/// preview has built it, not when one view has pulled it and the other is drawn after.
#[test]
fn a_pull_in_one_of_two_views_stops_at_the_largest_distance_that_builds() {
    let (mut h, _) = blend_of_sizes(false, "solid.fillet", json!({}), |d| {
        d.extra.insert("type".into(), json!("two_distance"));
        let Kind::Fillet { radius, distance2, flip, .. } = &mut d.kind else { panic!("a fillet window") };
        (*radius, *distance2, *flip) = ("3 mm".into(), "12 mm".into(), false);
    });
    assert_eq!(crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::SideBySide), 2);
    settle_preview(&mut h);
    let sizes = |h: &Harness| {
        let Some(Kind::Fillet { radius, distance2, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("its window") };
        (mm(h, radius), mm(h, distance2))
    };
    // Down the front face in the view that has the focus, by the arrow's stem.
    let mut at = on_screen(&mut h, Vec3::new(20.0, 0.0, 14.0));
    let along = (crate::scenario::handle_at("arrow2").expect("its arrow") - at).normalized();
    pointer(&mut h, at, None);
    pointer(&mut h, at, Some(true));
    for _ in 0..60 {
        if sizes(&h).1 > 30.0 {
            break;
        }
        at += along * 8.0;
        pointer(&mut h, at, None);
    }
    assert!(sizes(&h).1 > 30.0, "pulled past the 20 mm face: {:?}", sizes(&h));
    release(&mut h);
    for _ in 0..30 {
        settle_preview(&mut h);
    }
    let left = sizes(&h);
    assert!(h.app.preview.error.is_none(), "{left:?} {:?}", h.app.preview.error);
    assert!(left.0 == 3.0 && left.1 > 19.0 && left.1 <= 20.0, "{left:?}");
}

/// #41264: Edit Feature shows a Surface Fillet's and a Surface Chamfer's handles in a design just
/// opened, before anything is changed.
#[test]
fn a_surface_blend_has_its_handles_in_a_design_just_opened() {
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-41264-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (command, params) in [("surface.fillet", json!({"radius": 2})), ("surface.chamfer", json!({"distance": 3, "distance2": 4}))] {
        let (mut h, _) = surface_blend(true, 0.0, command, params, |_| {});
        let handles = || ["arrow", "arrow2"].map(crate::scenario::handle_at);
        let before = handles();
        assert!(before[0].is_some(), "{command}");
        escape(&mut h);
        assert!(h.app.dialog.is_none(), "{command}");
        let path = dir.join(format!("{command}.sc"));
        h.app.run("file.save", json!({"path": path})).unwrap();
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        h.app.run("doc.open", json!({"path": path})).unwrap();
        h.settle();
        // As the app opens a design it saved itself: with the model in the file. A test does not know
        // which build it is, so the open above has evaluated the design instead.
        let bytes = std::fs::read(&path).unwrap();
        let mut file = solidcraft_engine::io::DesignContainerReader::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
        let (saved, _) = file.geometry_any_build().expect("the file has the model");
        h.app.session.model = solidcraft_engine::doc::Model::adopt(&h.app.session.doc, &saved).unwrap();
        assert!(h.app.session.model.results.iter().all(|r| r.time_ms().is_none()), "taken from the file, not evaluated");
        h.call("ui.view", json!({"view": "iso"}));
        h.call("ui.camera", json!({"target": [20, 15, 5], "distance": 90}));
        h.call("ui.editFeature", json!({"feature": "Blend"}));
        settle_preview(&mut h);
        for (then, now) in before.into_iter().zip(handles()) {
            assert_eq!(then.is_some(), now.is_some(), "{command}");
            assert!(then.zip(now).is_none_or(|(then, now)| then.distance(now) < 1.0), "{command}: {then:?} {now:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #41264: where the radius is a parameter that the surfaces are made with too, here ten times as
/// long as it, a refused radius shows no arrow at the seam as it was with another: where the seam is
/// now is not known. A pull past what fits still comes back to the radius the refusal names. A parameter
/// the fillet alone reads leaves the arrow where it is.
#[test]
fn a_surface_fillets_arrow_leaves_a_seam_its_parameter_has_moved() {
    for (edit, long) in [(false, "size * 10"), (true, "size * 10"), (false, "30 mm")] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        h.app.run("parameters.add", json!({"name": "size", "expression": "3 mm"})).unwrap();
        for (name, from, to) in [("Floor", [0, 0], [30, 0]), ("Wall", [15, -5], [15, 20])] {
            h.app.run("sketch.create", json!({"plane": "YZ", "name": name})).unwrap();
            h.app.run("sketch.line", json!({"points": [from, to], "ids": ["line"]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.run("surface.extrude", json!({"sketch": name, "curves": ["line"], "distance": long, "body_name": name})).unwrap();
        }
        h.call("ui.view", json!({"view": "iso"}));
        h.call("ui.camera", json!({"target": [15, 15, 5], "distance": 110}));
        let (floor, wall) = (Vec3::new(15.0, 7.0, 0.0), Vec3::new(15.0, 15.0, 15.0));
        if edit {
            let at = |body: &str, p: Vec3| json!({"body": body, "point": [p.x, p.y, p.z]});
            h.app.run("surface.fillet", json!({"a": at("Floor", floor), "b": at("Wall", wall), "radius": "size", "name": "Blend"})).unwrap();
            h.call("ui.editFeature", json!({"feature": "Blend"}));
        } else {
            let face = |body: &str, point| Sel::Face { body: body.into(), index: 0, point };
            h.app.session.selection = vec![face("Floor", floor), face("Wall", wall)];
            h.app.start("surface.fillet");
        }
        let set = |h: &mut Harness, text: &str| {
            let Some(Kind::Surface(crate::dialogs_surface::Surf::Fillet { radius, .. })) = h.app.dialog.as_mut().map(|d| &mut d.kind) else {
                panic!("its window")
            };
            *radius = text.into();
            settle_preview(h);
        };
        let shown = |h: &Harness| {
            let Some(Kind::Surface(crate::dialogs_surface::Surf::Fillet { radius, .. })) = h.app.dialog.as_ref().map(|d| &d.kind) else {
                panic!("its window")
            };
            mm(h, radius.trim_start_matches("size = "))
        };
        let moves = long != "30 mm";
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let centre = |r: f64, with: f64| Vec3::new(if moves { 5.0 * with } else { 15.0 }, 15.0 - s * r, s * r);
        set(&mut h, "size");
        assert!(h.app.preview.error.is_none(), "edit {edit}, {long}: {:?}", h.app.preview.error);
        pull(&mut h, "arrow", centre(4.0, 3.0));
        release(&mut h);
        assert!(shown(&h) > 3.0, "edit {edit}, {long}: {}", shown(&h));
        set(&mut h, "size = 4 mm");
        assert!(h.app.preview.error.is_none(), "edit {edit}, {long}: {:?}", h.app.preview.error);
        for (text, r) in [("size = 18 mm", 18.0), ("size = 5 mm", 5.0)] {
            set(&mut h, text);
            let refused = h.app.preview.error.is_some();
            assert_eq!(refused, r > 15.0, "edit {edit}, {long}, {text}: {:?}", h.app.preview.error);
            let (tip, end) = (crate::scenario::handle_at("arrow"), on_screen(&mut h, centre(r, r)));
            if refused && moves {
                assert!(tip.is_none(), "edit {edit}, {long}, {text}: the seam with 4 mm");
            } else {
                assert!(tip.expect("its arrow").distance(end) < 1.0, "edit {edit}, {long}, {text}: {tip:?} {end:?}");
            }
        }
        pull(&mut h, "arrow", centre(24.0, 5.0));
        release(&mut h);
        for _ in 0..10 {
            settle_preview(&mut h);
        }
        let left = shown(&h);
        assert!(left > 5.0 && left < 15.0, "edit {edit}, {long}: back to what fits the 15 mm of floor, not {left}");
    }
}

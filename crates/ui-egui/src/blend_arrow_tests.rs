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

#[test]
fn variable_chamfer_dialog_round_trips_profile_without_leaking_into_constant_mode() {
    use crate::dialogs::apply_commands;
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    let pick = edge(&h, Vec3::new(20.0, 0.0, 20.0));
    let (_, last) = crate::dialogs::chamfer_edge_ends(&h.app.session, &pick).unwrap();
    h.app.session.selection = vec![pick];
    h.app.start("solid.chamfer");
    let d = h.app.dialog.as_mut().unwrap();
    let Kind::Fillet { ctype, radius, distance2, chain, .. } = &mut d.kind else { panic!("a chamfer dialog") };
    *ctype = 3;
    *radius = "2 mm".into();
    *distance2 = "1 mm".into();
    assert!(*chain, "the constant-mode default stays on");
    d.extra.extend(serde_json::Map::from_iter([
        ("swap_ends".into(), json!(true)),
        ("two_distances".into(), json!(true)),
        ("end_distance".into(), json!("6 mm")),
        ("end_distance2".into(), json!("3 mm")),
        ("mid".into(), json!([[0.5, "4 mm"]])),
        ("mid2".into(), json!(["2 mm"])),
        ("_chamfer_ids".into(), json!([2])),
    ]));
    let variable = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0).1;
    assert_eq!(variable["start"], json!([last.x, last.y, last.z]));
    assert_eq!(variable["mid"], json!([[0.5, "4 mm", "2 mm"]]));
    assert_eq!(variable["tangent_chain"], false);
    let extent_keys = ["start_offset", "end_offset", "transition_length"];
    for key in ["swap_ends", "two_distances", "mid2", "_chamfer_ids"].into_iter().chain(extent_keys) {
        assert!(variable.get(key).is_none(), "{key}");
    }

    let mut equal = h.app.dialog.as_ref().unwrap().clone();
    equal.extra.insert("two_distances".into(), json!(false));
    equal.extra.insert("start_offset".into(), json!("7 mm"));
    equal.extra.insert("end_offset".into(), json!("5 mm"));
    equal.extra.insert("transition_length".into(), json!("2 mm"));
    assert!(close(anchor(&h.app, &equal).unwrap().0, last));
    let full_length = apply_commands(&h.app, &equal).unwrap().remove(0).1;
    assert_eq!(full_length["mid"], json!([[0.5, "4 mm"]]));
    assert!(full_length.get("distance2").is_none() && full_length.get("end_distance2").is_none());
    for key in extent_keys {
        assert!(full_length.get(key).is_none(), "{key}");
    }

    let mut constant = equal;
    if let Kind::Fillet { ctype, .. } = &mut constant.kind {
        *ctype = 0;
    }
    let constant = apply_commands(&h.app, &constant).unwrap().remove(0).1;
    for key in ["type", "start", "end_distance", "end_distance2", "mid", "tangent_chain"].into_iter().chain(extent_keys) {
        assert!(constant.get(key).is_none(), "{key}");
    }
    h.app.dialog = None;
    h.app.run("solid.chamfer", variable.clone()).unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    h.app.edit_feature(id);
    h.frames(3);
    let edited = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0).1;
    let edited = &edited["params"];
    for key in ["type", "start", "distance", "distance2", "end_distance", "end_distance2", "mid", "tangent_chain"] {
        assert_eq!(edited[key], variable[key], "{key}");
    }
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

/// `drag_arrow_scale` (Preferences › Tools › Drag arrow size) makes the arrow easier to take: a
/// press 16 points beside its tip misses it at the usual size, whose square reaches 10 points,
/// and takes it at 200%, where it reaches 20 (#38924).
#[test]
fn a_larger_drag_arrow_is_taken_from_farther_away() {
    for (scale, taken) in [(1.0, false), (2.0, true)] {
        let mut h = Harness::new();
        h.app.preferences.drag_arrow_scale = scale;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "fit"}})).unwrap();
        h.app.session.selection = vec![edge(&h, Vec3::new(20.0, 0.0, 20.0))];
        h.app.start("solid.fillet");
        h.frames_after_preview(3);
        let before = value(&h);
        let (at, dir) = anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let mut seen = |p: Vec3| h.at(&json!({"world": [p.x, p.y, p.z]})).map(|p| egui::pos2(p[0] as f32, p[1] as f32)).unwrap();
        let (from, to) = (seen(at), seen(at + dir.unwrap() * 10.0));
        let along = (to - from).normalized();
        let tip = crate::scenario::handle_at("arrow").expect("the radius arrow");
        // Ahead of the tip and to its side: 16 along the wider of the two screen axes.
        let ahead = if along.x.abs() > along.y.abs() { egui::vec2(16.0 * along.x.signum(), 0.0) } else { egui::vec2(0.0, 16.0 * along.y.signum()) };
        let press = tip + ahead;
        let end = press + along * 40.0;
        h.step(&json!({"drag": [[press.x, press.y], [end.x, end.y]]})).unwrap();
        h.frames_after_preview(3);
        assert_eq!(value(&h) > before + 1e-6, taken, "at {scale}: {before} to {}", value(&h));
    }
}

/// The shortest arrow, drawn for a value too small to show, grows with the setting as its head
/// does (#38924): at 200 % the wall of a 0.1 mm shell has an arrow twice as long.
#[test]
fn a_larger_drag_arrow_is_longer_on_a_small_value() {
    let [usual, large] = [1.0, 2.0].map(|scale| {
        let mut h = Harness::new();
        h.app.preferences.drag_arrow_scale = scale;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "fit"}})).unwrap();
        let picked = crate::dialogs::face_sel_on(&h.app.session, Some("Body1"), Vec3::new(20.0, 15.0, 20.0)).unwrap();
        h.app.session.selection = vec![picked];
        h.app.start("solid.shell");
        if let Some(Kind::Shell { thickness }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *thickness = "0.1 mm".into();
        }
        h.frames_after_preview(3);
        let tip = crate::scenario::handle_at("arrow").expect("the wall's arrow");
        // The head stands on the wall's face, 0.1 mm from the old one, and the rest of the arrow
        // sticks out behind (#41260): its length is the painted line's, not from the old face on.
        let lengths: Vec<f32> = h
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::LineSegment { points: [tail, head], stroke }
                    if head.distance(tip) < 0.1 && (stroke.width - 2.0 * scale).abs() < 1e-3 =>
                {
                    Some(tail.distance(*head))
                }
                _ => None,
            })
            .collect();
        assert_eq!(lengths.len(), 1, "one line ends at the arrow's head: {lengths:?}");
        lengths[0]
    });
    assert!(usual > 5.0 && (large - 2.0 * usual).abs() < 1.0, "{usual} and {large}");
}

/// Where the larger reach of two arrows overlaps, the arrow under the pointer is taken, whichever
/// was drawn last (#38924): 10 points out from the corner two Chamfer arrows share, a press on one
/// arrow's line lies within the 12 points the other reaches at 200 %.
#[test]
fn a_larger_drag_arrow_leaves_a_press_to_the_arrow_under_the_pointer() {
    for secondary in [false, true] {
        let mut h = Harness::new();
        h.app.preferences.drag_arrow_scale = 2.0;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "fit"}})).unwrap();
        h.app.session.selection = vec![edge(&h, Vec3::new(20.0, 0.0, 20.0))];
        h.app.start("solid.chamfer");
        if let Some(Kind::Fillet { ctype, radius, distance2, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *ctype = 1;
            *radius = "8 mm".into();
            *distance2 = "8 mm".into();
        }
        h.frames_after_preview(3);
        let (at, _) = anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let base = h.at(&json!({"world": [at.x, at.y, at.z]})).map(|p| egui::pos2(p[0] as f32, p[1] as f32)).unwrap();
        let tips = ["arrow", "arrow2"].map(|name| crate::scenario::handle_at(name).expect("both arrows"));
        let (own, other) = if secondary { (tips[1], tips[0]) } else { (tips[0], tips[1]) };
        let along = (own - base).normalized();
        let press = base + along * 10.0;
        let across = crate::canvas::to_segment(press, base, other);
        assert!(across > 6.0 && across < 12.0, "the press must lie in the other arrow's larger reach only: {across}");
        let before = [false, true].map(|second| blend_distance(&h, second));
        let end = press + along * 30.0;
        h.step(&json!({"drag": [[press.x, press.y], [end.x, end.y]]})).unwrap();
        h.frames_after_preview(3);
        let after = [false, true].map(|second| blend_distance(&h, second));
        let moved = [0, 1].map(|i| (after[i] - before[i]).abs() > 1e-6);
        assert_eq!(moved, [!secondary, secondary], "second arrow {secondary}: {before:?} to {after:?}");
    }
}

/// The reach of the handles at 200 % with the pointer at `p` (#38924), one per handle: twice the
/// usual, or the usual where another handle is to take the press.
fn larger_reaches<const N: usize>(p: egui::Pos2, handles: [crate::motion::Reach; N]) -> [f32; N] {
    let ctx = egui::Context::default();
    let mut scales = [0.0; N];
    // The first pass shows the handles, the second knows them all.
    for _ in 0..2 {
        let mut out = ctx.run_ui(egui::RawInput { events: vec![egui::Event::PointerMoved(p)], ..Default::default() }, |ui| {
            for (k, (scale, reach)) in scales.iter_mut().zip(handles).enumerate() {
                *scale = crate::motion::reach_scale(ui.ctx(), egui::Id::unique(("larger_reaches", k)), reach, 2.0);
            }
        });
        out.textures_delta.clear();
    }
    scales
}

/// A handle gives its larger reach up only to a nearer one that takes the press, so a press in the
/// larger reach of some handle always takes one. The sizes are the arrows': 6 beside the stem and
/// 10 round the tip, at 200 % 12 and 20.
#[test]
fn a_larger_reach_gives_way_only_to_a_nearer_handle_that_takes_the_press() {
    use crate::motion::Reach;
    let at = egui::pos2;
    let arrow = |to: egui::Pos2| Reach::Arrow { from: at(0.0, 0.0), to, stem: 6.0, tip: 10.0 };
    let square = |c: egui::Pos2| Reach::Area(egui::Rect::from_center_size(c, egui::Vec2::splat(20.0)));
    // In the first arrow's tip square alone (16 of 20): the second one's line is nearer
    // (20.8 against 22.6 from the tip), but reaches 12.
    assert_eq!(larger_reaches(at(96.0, 16.0), [arrow(at(80.0, 0.0)), arrow(at(200.0, 80.0))]), [2.0, 2.0]);
    // Between two tips 30 apart, in both larger squares and neither usual one: 17.8 from the
    // first and 19.4 from the second, in either order.
    let (near, far) = (square(at(0.0, 0.0)), square(at(30.0, 0.0)));
    assert_eq!(larger_reaches(at(14.0, 11.0), [near, far]), [2.0, 1.0]);
    assert_eq!(larger_reaches(at(14.0, 11.0), [far, near]), [1.0, 2.0]);
}

/// The shortest strength arrow of a Loft, drawn for a small strength, grows with the setting
/// (#38924): 16 points at 100 % and 32 at 200 %, where strength 1 is 80.
#[test]
fn the_shortest_loft_arrow_grows_with_the_drag_arrow_size() {
    let steps: serde_json::Value = serde_json::from_str(include_str!("../tests/scenarios/loft_end_arrows_set_leave.json")).unwrap();
    let mut h = Harness::new();
    let strength = || crate::scenario::handle_at("loft.strength.0").expect("the strength arrow");
    let mut full = None;
    for step in steps.as_array().unwrap().iter().filter(|s| s.get("note").is_none()) {
        if step.get("drag").is_some() {
            full = Some(strength());
        }
        h.step(step).unwrap();
        if full.is_some() {
            break;
        }
    }
    h.frames(5);
    let (full, usual) = (full.expect("the strength arrow is dragged to its least strength"), strength());
    h.app.preferences.drag_arrow_scale = 2.0;
    h.frames(3);
    let grown = (strength() - usual).length();
    let left = (full - usual).length();
    assert!(left > 5.0 && (grown - left * 16.0 / 64.0).abs() < 1.0, "grew by {grown} of {left} to strength 1");
}

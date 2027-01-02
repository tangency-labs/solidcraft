//! Moving a part its rigid joints hold, with the joints kept (#24112): `occurrence.move`'s
//! `keep_joints`, `joint.edit`'s `translate_world` and the `offset_axis_world` of `joint.list`.

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::apply_point;
use solidcraft_doc::joints;

use crate::Session;
use cad_values::Vec3;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn part(s: &mut Session, name: &str, grounded: bool) -> u64 {
    let made = run(s, "component.create", json!({"name": name, "grounded": grounded}));
    run(s, "component.activate", json!({"component": "root"}));
    made["occurrence"].as_u64().unwrap()
}

/// Side `o` of a joint: a frame at the origin with z along `z` and x along the X axis.
fn frame(o: u64, z: [f64; 3]) -> Value {
    json!({"occurrence": o, "frame": {"origin": [0, 0, 0], "z": z, "x": [1, 0, 0]}})
}

/// A grounded part and a free one, held by the rigid joint `Hold` whose frames have z along `z`.
/// The ids of the grounded part (side a) and the free one (side b).
fn held(z: [f64; 3]) -> (Session, u64, u64) {
    let mut s = crate::session();
    let a = part(&mut s, "HoldA", true);
    let b = part(&mut s, "HoldB", false);
    let r = run(&mut s, "joint.create", json!({"type": "rigid", "name": "Hold", "a": frame(a, z), "b": frame(b, z), "flip": true}));
    assert_eq!(r["conflicts"].as_array().map(Vec::len), Some(0), "{r}");
    (s, a, b)
}

fn at(s: &Session, occurrence: u64) -> Vec3 {
    apply_point(&joints::occurrence_world(&s.doc, occurrence), Vec3::ZERO)
}

fn near(got: Vec3, want: [f64; 3]) -> bool {
    [got.x - want[0], got.y - want[1], got.z - want[2]].iter().all(|d| d.abs() < 1e-6)
}

fn shifted(from: Vec3, by: [f64; 3]) -> [f64; 3] {
    [from.x + by[0], from.y + by[1], from.z + by[2]]
}

fn listed(s: &mut Session) -> Vec<Value> {
    run(s, "joint.list", json!({}))["joints"].as_array().unwrap().clone()
}

fn number(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

/// The joint's `offset` and `offset_xy`.
fn pose(joint: &Value) -> [f64; 3] {
    [number(&joint["offset_xy"][0]), number(&joint["offset_xy"][1]), number(&joint["offset"])]
}

fn reverted(r: &Value) -> bool {
    r.get("reverted").and_then(Value::as_bool) == Some(true)
}

/// A pending move of a part that a joint holds is shown, but no capture can keep it: the move says so,
/// and so does Capture Position, which names the part. Before, both answered as if it had worked.
#[test]
fn a_pending_move_the_joints_will_not_keep_is_said_by_the_move_and_the_capture() {
    let (mut s, _, b) = held([0.0, 0.0, 1.0]);
    let free = part(&mut s, "Free", false);
    let from = at(&s, b);
    let r = run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 0, 25], "capture": false}));
    assert_eq!(r["pending"], true, "{r}");
    assert!(r["warning"].as_str().is_some_and(|w| w.contains("Hold holds HoldB") && w.contains("capture_position")), "{r}");
    let r = run(&mut s, "occurrence.move", json!({"occurrence": free, "translate": [0, 7, 0], "capture": false}));
    assert!(r.get("warning").is_none(), "nothing holds this one: {r}");

    let r = run(&mut s, "component.capture_position", json!({}));
    assert_eq!((&r["captured"], &r["reverted"]), (&json!(2), &json!(["HoldB:1"])), "{r}");
    assert!(r["warning"].as_str().is_some_and(|w| w.contains("joint.edit")), "{r}");
    assert!(near(at(&s, b), shifted(from, [0.0; 3])) && near(at(&s, free), [0.0, 7.0, 0.0]), "{:?} {:?}", at(&s, b), at(&s, free));

    run(&mut s, "occurrence.move", json!({"occurrence": free, "translate": [0, 1, 0], "capture": false}));
    let r = run(&mut s, "component.capture_position", json!({}));
    assert!(r["captured"] == json!(1) && r.get("reverted").is_none() && r.get("warning").is_none(), "{r}");
    assert!(near(at(&s, free), [0.0, 8.0, 0.0]), "{:?}", at(&s, free));

    // Moves given to Capture Position itself are told of in the same way.
    let given = json!({"moves": [{"occurrence": b, "translate": ["5 mm", "0", "0"]}, {"occurrence": free, "translate": ["0", "2 mm", "0"]}]});
    let r = run(&mut s, "component.capture_position", given);
    assert_eq!(r["reverted"], json!(["HoldB:1"]), "{r}");
    assert!(near(at(&s, free), [0.0, 10.0, 0.0]), "{:?}", at(&s, free));

    // Where a drag shows the part at each step is not told of.
    let identity = [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]];
    let r = run(&mut s, "occurrence.move", json!({"occurrence": b, "base_transform": identity, "translate": [3, 0, 0], "capture": false}));
    assert!(r["pending"] == json!(true) && r.get("warning").is_none(), "{r}");

    // Nor is a move that leaves the part where the design has it: none at all, or a pending one taken back.
    let (mut s, a, b) = held([0.0, 0.0, 1.0]);
    let from = at(&s, b);
    let r = run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 0, 0], "capture": false}));
    assert!(r.get("warning").is_none(), "{r}");
    let r = run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 0, 25], "capture": false}));
    assert!(r["warning"].is_string(), "{r}");
    let r = run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 0, -25], "capture": false}));
    assert!(r.get("warning").is_none(), "{r}");
    let r = run(&mut s, "component.capture_position", json!({}));
    assert!(r.get("reverted").is_none() && near(at(&s, b), shifted(from, [0.0; 3])), "{r}");

    // A grounded part stays where it is placed, whatever joint holds it to another grounded one.
    run(&mut s, "occurrence.ground", json!({"occurrence": b, "grounded": true}));
    let r = run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 0, 25], "capture": false, "move_grounded": true}));
    assert!(r["pending"] == json!(true) && r.get("warning").is_none(), "{r}");
    let r = run(&mut s, "component.capture_position", json!({}));
    assert!(r.get("reverted").is_none() && r.get("warning").is_none(), "{r}");
    assert!(near(at(&s, b), shifted(from, [0.0, 0.0, 25.0])) && near(at(&s, a), [0.0; 3]), "{:?} {:?}", at(&s, a), at(&s, b));
}

const VECTORS: [[f64; 3]; 3] = [[0.0, 0.0, 25.0], [10.0, 0.0, 0.0], [3.0, -4.0, 5.0]];
const AXES: [[f64; 3]; 2] = [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0]];

#[test]
fn keep_joints_moves_the_part_and_keeps_the_joint_whole() {
    for z in AXES {
        for by in VECTORS {
            let (mut s, a, b) = held(z);
            let before = at(&s, b);
            let was = listed(&mut s);
            let dof = run(&mut s, "joint.solve", json!({}))["dof"].clone();
            let r = run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": by, "space": "world", "keep_joints": true}));
            assert!(!reverted(&r), "{r}");
            assert!(near(at(&s, b), shifted(before, by)), "z {z:?} by {by:?}: {:?}", at(&s, b));
            let now = listed(&mut s);
            assert_eq!(now.len(), 1);
            for key in ["id", "name", "type", "a", "b"] {
                assert_eq!(now[0][key], was[0][key], "{key}");
            }
            assert_eq!((now[0]["a"].as_u64(), now[0]["b"].as_u64()), (Some(a), Some(b)));
            let solved = run(&mut s, "joint.solve", json!({}));
            assert_eq!(solved["conflicts"].as_array().map(Vec::len), Some(0), "{solved}");
            assert_eq!(solved["errors"].as_array().map(Vec::len), Some(0), "{solved}");
            assert_eq!(solved["dof"], dof);
            // The joint, not a pending move, holds it there.
            assert!(near(at(&s, b), shifted(before, by)));
            assert_ne!(pose(&now[0]), pose(&was[0]), "the joint's pose encodes the move");
        }
    }
}

#[test]
fn a_move_along_the_offset_axis_changes_the_offset_alone() {
    let (mut s, _, b) = held([0.0, 1.0, 0.0]);
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 0, 25], "space": "world", "keep_joints": true}));
    let off_axis = pose(&listed(&mut s)[0]);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 25, 0], "space": "world", "keep_joints": true}));
    let along = listed(&mut s)[0].clone();
    let axis = &along["offset_axis_world"];
    assert!((number(&axis[1]) - 1.0).abs() < 1e-9, "{axis}");
    // Along the axis only the offset changes; off it the lateral offsets change.
    assert!((number(&along["offset"]).abs() - 25.0).abs() < 1e-6 && along["offset_xy"] == json!([0.0, 0.0]), "{along}");
    assert!(off_axis[2].abs() < 1e-6 && (off_axis[0].abs() + off_axis[1].abs() - 25.0).abs() < 1e-6, "{off_axis:?}");
}

#[test]
fn without_keep_joints_the_joints_still_put_the_part_back() {
    let (mut s, _, b) = held([0.0, 0.0, 1.0]);
    let before = at(&s, b);
    let was = listed(&mut s);
    for key in [json!({}), json!({"keep_joints": false})] {
        let mut p = json!({"occurrence": b, "translate": [0, 0, 25], "space": "world"});
        p.as_object_mut().unwrap().extend(key.as_object().unwrap().clone());
        let r = run(&mut s, "occurrence.move", p);
        assert!(reverted(&r), "{r}");
        assert!(near(at(&s, b), shifted(before, [0.0; 3])));
        assert_eq!(listed(&mut s), was);
    }
}

#[test]
fn a_part_on_the_a_side_moves_and_its_joint_follows() {
    let mut s = crate::session();
    let a = part(&mut s, "Free", false);
    let b = part(&mut s, "Fixed", true);
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "Hold", "a": frame(a, [0.0, 1.0, 0.0]), "b": frame(b, [0.0, 1.0, 0.0]), "flip": true}),
    );
    let before = at(&s, a);
    let by = [7.0, 8.0, 9.0];
    let r = run(&mut s, "occurrence.move", json!({"occurrence": a, "translate": by, "space": "world", "keep_joints": true}));
    assert!(!reverted(&r), "{r}");
    assert!(near(at(&s, a), shifted(before, by)), "{:?}", at(&s, a));
    let now = listed(&mut s);
    assert_eq!((now[0]["name"].as_str(), now[0]["a"].as_u64(), now[0]["b"].as_u64()), (Some("Hold"), Some(a), Some(b)));
    let solved = run(&mut s, "joint.solve", json!({}));
    assert_eq!(solved["conflicts"].as_array().map(Vec::len), Some(0), "{solved}");
    assert!(near(at(&s, a), shifted(before, by)));
}

#[test]
fn translate_world_shifts_the_joint_as_the_move_does() {
    for z in AXES {
        for by in VECTORS {
            let (mut moved, _, b) = held(z);
            let (mut edited, _, eb) = held(z);
            let before = at(&edited, eb);
            run(&mut moved, "occurrence.move", json!({"occurrence": b, "translate": by, "space": "world", "keep_joints": true}));
            run(&mut edited, "joint.edit", json!({"joint": "Hold", "translate_world": by}));
            assert!(near(at(&edited, eb), shifted(before, by)), "z {z:?} by {by:?}: {:?}", at(&edited, eb));
            let (m, e) = (listed(&mut moved), listed(&mut edited));
            let (pm, pe) = (pose(&m[0]), pose(&e[0]));
            assert!(pm.iter().zip(pe).all(|(x, y)| (x - y).abs() < 1e-9), "{pm:?} {pe:?}");
            assert_eq!(m[0]["name"], e[0]["name"]);
        }
    }
}

#[test]
fn one_undo_reverts_each_operation() {
    let (mut s, _, b) = held([0.0, 1.0, 0.0]);
    let before = at(&s, b);
    let was = listed(&mut s);
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [3, -4, 5], "space": "world", "keep_joints": true}));
    run(&mut s, "edit.undo", json!({}));
    assert!(near(at(&s, b), shifted(before, [0.0; 3])), "{:?}", at(&s, b));
    assert_eq!(listed(&mut s), was);
    run(&mut s, "joint.edit", json!({"joint": "Hold", "translate_world": [3, -4, 5]}));
    assert!(near(at(&s, b), shifted(before, [3.0, -4.0, 5.0])));
    run(&mut s, "edit.undo", json!({}));
    assert!(near(at(&s, b), shifted(before, [0.0; 3])));
    assert_eq!(listed(&mut s), was);
}

#[test]
fn only_plain_rigid_joints_can_be_kept_or_shifted() {
    let mut s = crate::session();
    let a = part(&mut s, "Base", true);
    let b = part(&mut s, "Knob", false);
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "name": "Hinge", "a": frame(a, [0.0, 0.0, 1.0]), "b": frame(b, [0.0, 0.0, 1.0]), "flip": true}),
    );
    let before = s.doc.clone();
    let e = s.execute("occurrence.move", &json!({"occurrence": b, "translate": [1, 0, 0], "space": "world", "keep_joints": true})).unwrap_err();
    assert!(e.to_string().contains("plain rigid"), "{e}");
    let e = s.execute("joint.edit", &json!({"joint": "Hinge", "translate_world": [1, 0, 0]})).unwrap_err();
    assert!(e.to_string().contains("plain rigid"), "{e}");
    assert_eq!(s.doc, before, "a refused call changes nothing");
}

#[test]
fn translate_world_is_refused_with_the_offsets_it_would_fight() {
    let (mut s, _, _) = held([0.0, 0.0, 1.0]);
    for key in ["offset", "offset_x", "offset_y"] {
        let e = s.execute("joint.edit", &json!({"joint": "Hold", "translate_world": [1, 2, 3], key: 4})).unwrap_err();
        assert!(e.to_string().contains("translate_world"), "{e}");
    }
}

#[test]
fn offset_axis_world_gives_the_direction_and_sign_of_the_offset() {
    let (mut s, _, b) = held([0.0, 1.0, 0.0]);
    let before = at(&s, b);
    let joint = listed(&mut s)[0].clone();
    let axis = [number(&joint["offset_axis_world"][0]), number(&joint["offset_axis_world"][1]), number(&joint["offset_axis_world"][2])];
    assert!(axis[0].abs() < 1e-9 && (axis[1] - 1.0).abs() < 1e-9 && axis[2].abs() < 1e-9, "{axis:?}");
    assert_eq!(joint["offset_axis_world"], joint["frame_a"]["z"]);
    run(&mut s, "joint.edit", json!({"joint": "Hold", "offset": 5}));
    assert!(near(at(&s, b), shifted(before, [axis[0] * 5.0, axis[1] * 5.0, axis[2] * 5.0])), "{:?}", at(&s, b));
    let inspected = run(&mut s, "joint.inspect", json!({"joint": "Hold"}));
    assert_eq!(inspected["joints"][0]["offset_axis_world"], joint["offset_axis_world"]);
}

/// A plate held to the ground, a screw rigidly jointed to it and a lid hinged on it.
fn plate_with_carried_parts() -> (Session, [u64; 3]) {
    let mut s = crate::session();
    let ground = part(&mut s, "Ground", true);
    let plate = part(&mut s, "Plate", false);
    let screw = part(&mut s, "Screw", false);
    let lid = part(&mut s, "Lid", false);
    let z = [0.0, 0.0, 1.0];
    for (kind, name, a, b) in [("rigid", "Hold", ground, plate), ("rigid", "Fix", plate, screw), ("revolute", "Hinge", plate, lid)] {
        let r = run(&mut s, "joint.create", json!({"type": kind, "name": name, "a": frame(a, z), "b": frame(b, z), "flip": true}));
        assert_eq!(r["conflicts"].as_array().map(Vec::len), Some(0), "{r}");
    }
    (s, [plate, screw, lid])
}

fn joint<'a>(joints: &'a [Value], name: &str) -> &'a Value {
    joints.iter().find(|j| j["name"] == name).unwrap()
}

#[test]
fn parts_the_moved_part_carries_follow_it_and_keep_their_joints() {
    let (mut s, [plate, screw, lid]) = plate_with_carried_parts();
    let (p0, s0, l0) = (at(&s, plate), at(&s, screw), at(&s, lid));
    let was = listed(&mut s);
    let by = [4.0, 5.0, 6.0];
    let r = run(&mut s, "occurrence.move", json!({"occurrence": plate, "translate": by, "space": "world", "keep_joints": true}));
    assert!(!reverted(&r), "{r}");
    assert!(near(at(&s, plate), shifted(p0, by)));
    assert!(near(at(&s, screw), shifted(s0, by)), "{:?}", at(&s, screw));
    assert!(near(at(&s, lid), shifted(l0, by)), "{:?}", at(&s, lid));
    let now = listed(&mut s);
    for name in ["Fix", "Hinge"] {
        assert_eq!(joint(&now, name)["offset"], joint(&was, name)["offset"], "{name}");
        assert_eq!(joint(&now, name)["offset_xy"], joint(&was, name)["offset_xy"], "{name}");
        assert_eq!(joint(&now, name)["a"], joint(&was, name)["a"], "{name}");
        assert_eq!(joint(&now, name)["b"], joint(&was, name)["b"], "{name}");
    }
    assert_ne!(pose(joint(&now, "Hold")), pose(joint(&was, "Hold")));
    let solved = run(&mut s, "joint.solve", json!({}));
    assert_eq!(solved["conflicts"].as_array().map(Vec::len), Some(0), "{solved}");
}

#[test]
fn a_pair_with_nothing_grounded_keeps_its_joint_as_the_solver_fixes_side_a() {
    let mut s = crate::session();
    let a = part(&mut s, "LooseA", false);
    let b = part(&mut s, "LooseB", false);
    for o in [a, b] {
        run(&mut s, "occurrence.ground", json!({"occurrence": o, "grounded": false}));
    }
    let z = [0.0, 0.0, 1.0];
    run(&mut s, "joint.create", json!({"type": "rigid", "name": "Hold", "a": frame(a, z), "b": frame(b, z), "flip": true}));
    let (a0, b0) = (at(&s, a), at(&s, b));
    let by = [0.0, 0.0, 25.0];
    let r = run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": by, "space": "world", "keep_joints": true}));
    assert!(!reverted(&r), "{r}");
    assert!(near(at(&s, b), shifted(b0, by)), "{:?}", at(&s, b));
    assert!(near(at(&s, a), shifted(a0, [0.0; 3])), "{:?}", at(&s, a));
    assert_ne!(pose(&listed(&mut s)[0]), [0.0; 3]);
}

/// A free part held by a rigid joint whose offsets follow the parameter `span`: `offset_x` is
/// `x`, `offset` is `span / 2`.
fn held_by_a_parameter_as(x: &str) -> (Session, u64) {
    let mut s = crate::session();
    let a = part(&mut s, "HoldA", true);
    let b = part(&mut s, "HoldB", false);
    run(&mut s, "parameters.add", json!({"name": "span", "expression": "12 mm"}));
    let z = [0.0, 0.0, 1.0];
    let r = run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "Hold", "a": frame(a, z), "b": frame(b, z), "flip": true, "offset_x": x, "offset": "span / 2"}),
    );
    assert_eq!(r["conflicts"].as_array().map(Vec::len), Some(0), "{r}");
    (s, b)
}

fn held_by_a_parameter() -> (Session, u64) {
    held_by_a_parameter_as("span")
}

#[test]
fn a_kept_joint_keeps_the_expressions_its_offsets_follow() {
    let (mut s, b) = held_by_a_parameter();
    let before = at(&s, b);
    let by = [3.0, -4.0, 25.0];
    let r = run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": by, "space": "world", "keep_joints": true}));
    assert!(!reverted(&r), "{r}");
    assert!(near(at(&s, b), shifted(before, by)), "{:?}", at(&s, b));
    let exprs = s.doc.assembly.joints[0].exprs.clone();
    assert!(exprs.offset_x.as_deref().is_some_and(|e| e.contains("span")), "{exprs:?}");
    assert!(exprs.offset_y.is_none(), "{exprs:?}");
    assert!(exprs.offset.as_deref().is_some_and(|e| e.contains("span")), "{exprs:?}");
    // The part still follows the parameter, from where the move put it: it goes as far as it
    // goes when the part was not moved.
    let (mut control, cb) = held_by_a_parameter();
    let control_before = at(&control, cb);
    for session in [&mut s, &mut control] {
        run(session, "parameters.change", json!({"name": "span", "expression": "20 mm"}));
    }
    // Both started at the same place: the control is where the parameter alone takes the part.
    assert!(near(control_before, [before.x, before.y, before.z]));
    let want = shifted(at(&control, cb), by);
    assert!(near(at(&s, b), want), "{:?} {want:?}", at(&s, b));
    // The same shift by `joint.edit`.
    let (mut edited, eb) = held_by_a_parameter();
    run(&mut edited, "joint.edit", json!({"joint": "Hold", "translate_world": by}));
    let exprs = edited.doc.assembly.joints[0].exprs.clone();
    assert!(exprs.offset_x.as_deref().is_some_and(|e| e.contains("span")), "{exprs:?}");
    assert!(near(at(&edited, eb), shifted(control_before, by)), "{:?}", at(&edited, eb));
}

#[test]
fn a_formula_marker_is_not_carried_into_the_shifted_expression() {
    let (mut s, b) = held_by_a_parameter_as("=span");
    let before = at(&s, b);
    let by = [3.0, 0.0, 25.0];
    let r = run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": by, "space": "world", "keep_joints": true}));
    assert!(!reverted(&r), "{r}");
    assert!(near(at(&s, b), shifted(before, by)), "{:?}", at(&s, b));
    let solved = run(&mut s, "joint.solve", json!({}));
    assert_eq!(solved["errors"].as_array().map(Vec::len), Some(0), "{solved}");
    let exprs = s.doc.assembly.joints[0].exprs.clone();
    assert!(exprs.offset_x.as_deref().is_some_and(|e| e.contains("span") && !e.contains('=')), "{exprs:?}");
    let (mut control, cb) = held_by_a_parameter_as("=span");
    for session in [&mut s, &mut control] {
        run(session, "parameters.change", json!({"name": "span", "expression": "20 mm"}));
    }
    let want = shifted(at(&control, cb), by);
    assert!(near(at(&s, b), want), "{:?} {want:?}", at(&s, b));
}

#[test]
fn many_moves_fold_into_one_shift_and_a_total_of_nothing_gives_the_expression_back() {
    let (mut s, b) = held_by_a_parameter();
    let before = at(&s, b);
    let step = [0.5, 0.0, 0.0];
    for _ in 0..70 {
        let r = run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": step, "space": "world", "keep_joints": true}));
        assert!(!reverted(&r), "{r}");
    }
    let exprs = s.doc.assembly.joints[0].exprs.clone();
    assert!(exprs.offset_x.as_deref().is_some_and(|e| e.matches('(').count() == 1), "{exprs:?}");
    let net = [35.0, 0.0, 0.0];
    assert!(near(at(&s, b), shifted(before, net)), "{:?}", at(&s, b));
    let (mut control, cb) = held_by_a_parameter();
    for session in [&mut s, &mut control] {
        run(session, "parameters.change", json!({"name": "span", "expression": "20 mm"}));
    }
    let want = shifted(at(&control, cb), net);
    assert!(near(at(&s, b), want), "{:?} {want:?}", at(&s, b));
    for _ in 0..70 {
        run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [-0.5, 0.0, 0.0], "space": "world", "keep_joints": true}));
    }
    assert_eq!(s.doc.assembly.joints[0].exprs.offset_x.as_deref(), Some("span"));
    assert!(near(at(&s, b), shifted(at(&control, cb), [0.0; 3])), "{:?}", at(&s, b));
}

#[test]
fn an_expression_written_with_its_own_trailing_term_is_not_taken_for_a_shift() {
    // `(span) + (span) + 5 mm`: the first bracket does not close at the last one.
    let (mut s, b) = held_by_a_parameter_as("(span) + (span) + 5 mm");
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [2.0, 0.0, 0.0], "space": "world", "keep_joints": true}));
    let x = s.doc.assembly.joints[0].exprs.offset_x.clone().unwrap_or_default();
    assert!(x.starts_with("((span) + (span) + 5 mm)"), "{x}");
}

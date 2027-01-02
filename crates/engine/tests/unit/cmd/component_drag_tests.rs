//! The design's first part is grounded; dragging a free part moves it (#2804).
use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, command: &str, p: Value) -> Value {
    s.execute(command, &p).unwrap_or_else(|e| panic!("{command} {p}: {e}"))
}

/// A new top-level part holding a 10 mm cube at `corner` (activates the design first, so the
/// part goes into it): (component, occurrence).
fn part(s: &mut Session, name: &str, corner: [f64; 3]) -> (u64, u64) {
    run(s, "component.activate", json!({"component": "root"}));
    let c = run(s, "component.create", json!({"name": name}));
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner}));
    run(s, "component.activate", json!({"component": "root"}));
    (c["component"].as_u64().unwrap(), c["occurrence"].as_u64().unwrap())
}

fn grounded(s: &Session, occurrence: u64) -> bool {
    s.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().grounded
}

/// Where the placement `path` puts its origin, in world coordinates (pending moves included).
fn origin(s: &Session, path: &[u64]) -> [f64; 3] {
    let w = s.occurrence_placement(path).unwrap().world;
    [w[3][0], w[3][1], w[3][2]]
}

fn arr(v: cad_values::Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn near(a: [f64; 3], b: [f64; 3]) {
    assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9), "{a:?} != {b:?}");
}

#[test]
fn the_first_top_level_part_is_grounded_and_later_parts_and_copies_are_free() {
    let mut s = crate::session();
    let (a, first) = part(&mut s, "A", [0.0, 0.0, 0.0]);
    let created = s.doc.occurrences.iter().find(|o| o.id == first).cloned().unwrap();
    assert!(created.grounded, "the first part is grounded");
    let (_, second) = part(&mut s, "B", [20.0, 0.0, 0.0]);
    assert!(!grounded(&s, second), "a later part starts free");
    let instance = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [0, 20, 0]}))["occurrence"].as_u64().unwrap();
    assert!(!grounded(&s, instance), "Paste (Instance) of the grounded part is free");
    let copy = run(&mut s, "component.paste_new", json!({"component": a, "translate": [0, 40, 0]}));
    let copy = s.doc.occurrence_of(copy["component"].as_u64().unwrap()).unwrap().id;
    assert!(!grounded(&s, copy), "Paste New of the grounded part is free");
    // A part made inside another one is placed in it, not in the design: free.
    run(&mut s, "component.activate", json!({"component": a}));
    let nested = run(&mut s, "component.create", json!({"name": "Inner"}))["occurrence"].as_u64().unwrap();
    assert!(!grounded(&s, nested));
    // Several parts may be grounded, or none.
    run(&mut s, "occurrence.ground", json!({"occurrence": second, "grounded": true}));
    assert!(grounded(&s, first) && grounded(&s, second));
    for o in [first, second] {
        run(&mut s, "occurrence.ground", json!({"occurrence": o, "grounded": false}));
    }
    assert!(!s.doc.occurrences.iter().any(|o| o.grounded));
}

#[test]
fn components_from_bodies_ground_only_the_first_part() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "One"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Two", "operation": "new"}));
    let made = run(&mut s, "component.from_bodies", json!({"bodies": ["One", "Two"]}));
    let occurrence = |i: usize| s.doc.occurrence_of(made["components"][i]["component"].as_u64().unwrap()).unwrap().id;
    let (one, two) = (occurrence(0), occurrence(1));
    assert!(grounded(&s, one) && !grounded(&s, two));
}

#[test]
fn ungrounded_designs_stay_ungrounded_through_new_parts_and_reopening() {
    let mut s = crate::session();
    let (_, first) = part(&mut s, "A", [0.0, 0.0, 0.0]);
    run(&mut s, "occurrence.ground", json!({"occurrence": first, "grounded": false}));
    let (_, second) = part(&mut s, "B", [20.0, 0.0, 0.0]);
    assert!(!grounded(&s, first) && !grounded(&s, second), "a part added later grounds nothing");
    let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert!(!back.occurrences.iter().any(|o| o.grounded), "opening a design grounds nothing");
    // With every part gone, the next one is the design's first part again.
    for c in ["A", "B"] {
        run(&mut s, "component.delete", json!({"component": c}));
    }
    let (_, again) = part(&mut s, "C", [0.0, 0.0, 0.0]);
    assert!(grounded(&s, again));
}

/// Assemble mode (#28099): `assemble.begin` enters it and changes nothing in the design; a move and
/// a spin in it are one undo step each while it is open, with the part's position captured;
/// `assemble.finish` leaves it, keeps the parts where they went, and folds the steps into one
/// "Assemble" step that one Undo takes back. Create Sketch and a sheet sketch leave it too.
#[test]
fn assemble_mode_captures_each_drag_and_spin_and_finish_keeps_them_as_one_step() {
    let mut s = crate::session();
    part(&mut s, "A", [0.0, 0.0, 0.0]);
    let (_, b) = part(&mut s, "B", [20.0, 0.0, 0.0]);
    assert!(s.execute("assemble.finish", &json!({})).is_err(), "Finish needs the mode");
    let (doc, undo) = (s.doc.clone(), s.undo.len());
    assert_eq!(run(&mut s, "assemble.begin", json!({}))["assembling"], json!(true));
    assert!(s.assembling());
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc) && s.undo.len() == undo, "entering changes nothing");
    run(&mut s, "occurrence.drag", json!({"occurrence": b, "at": [25, 5, 10], "point": [25, 35, 10], "continuous": true}));
    near(origin(&s, &[b]), [0.0, 30.0, 0.0]);
    // A half turn about the vertical line through B's centre (25, 35, 5): its origin (0, 30, 0)
    // goes to the other side of that line, (50, 40, 0).
    let turn = json!({"origin": [25, 35, 5], "axis": [0, 0, 1], "angle": std::f64::consts::PI});
    run(&mut s, "occurrence.drag", json!({"occurrence": b, "rotate": turn, "continuous": true}));
    near(origin(&s, &[b]), [50.0, 40.0, 0.0]);
    assert_eq!(s.undo.len(), undo + 2, "one step per drag while the mode is open");
    assert!(s.pending_moves.is_empty(), "each position is captured");
    let finished = run(&mut s, "assemble.finish", json!({}));
    assert_eq!((finished["assembling"].clone(), finished["steps"].clone()), (json!(false), json!(2)));
    near(origin(&s, &[b]), [50.0, 40.0, 0.0]);
    assert_eq!(s.undo.len(), undo + 1, "Finish folds the drag and the spin into one step");
    assert_eq!(s.undo.last().map(|step| step.label.as_str()), Some("Assemble"));
    run(&mut s, "edit.undo", json!({}));
    near(origin(&s, &[b]), [0.0, 0.0, 0.0]);
    run(&mut s, "assemble.begin", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    assert!(!s.assembling(), "Create Sketch leaves Assemble mode");
    // So does a sketch on a drawing's sheet.
    run(&mut s, "assemble.begin", json!({}));
    let drawing = run(&mut s, "drawing.create", json!({}));
    assert!(s.assembling());
    run(&mut s, "drawing.sketch.create", json!({"owner": drawing["sheets"][0]["id"]}));
    assert!(!s.assembling(), "a sheet sketch leaves Assemble mode");
}

/// A checkpoint keeps Assemble mode as it was: restoring one taken outside the mode leaves it,
/// and restoring one taken in it comes back to it.
#[test]
fn restoring_a_checkpoint_restores_assemble_mode() {
    let mut s = crate::session();
    part(&mut s, "A", [0.0, 0.0, 0.0]);
    let outside = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    run(&mut s, "assemble.begin", json!({}));
    let inside = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    run(&mut s, "assemble.finish", json!({}));
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": inside}));
    assert!(s.assembling(), "taken in the mode");
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": outside}));
    assert!(!s.assembling(), "taken outside the mode");
}

#[test]
fn rotate_turns_a_free_part_about_a_world_line_and_refuses_bad_turns() {
    let mut s = crate::session();
    let (_, first) = part(&mut s, "A", [0.0, 0.0, 0.0]);
    let (_, b) = part(&mut s, "B", [20.0, 0.0, 0.0]);
    // A quarter turn about the vertical line through B's centre (25, 5, 5): its origin (0, 0, 0)
    // is 25 mm left of and 5 mm in front of that line, and goes to 5 mm right and 25 mm behind.
    let turn = json!({"origin": [25, 5, 5], "axis": [0, 0, 1], "angle": std::f64::consts::FRAC_PI_2});
    let r = run(&mut s, "occurrence.drag", json!({"occurrence": b, "rotate": turn, "continuous": true}));
    assert_eq!(r["moved"], json!([b]));
    assert_eq!(r["translate"], json!([0.0, 0.0, 0.0]));
    assert_eq!(r["rotate"]["origin"], json!([25.0, 5.0, 5.0]));
    near(origin(&s, &[b]), [30.0, -20.0, 0.0]);
    // The centre stays where it was.
    let w = s.occurrence_placement(&[b]).unwrap().world;
    near(arr(solidcraft_doc::apply_point(&w, cad_values::Vec3::new(25.0, 5.0, 5.0))), [25.0, 5.0, 5.0]);
    // Turning back puts it back.
    let back = json!({"origin": [25, 5, 5], "axis": [0, 0, 1], "angle": -std::f64::consts::FRAC_PI_2});
    run(&mut s, "occurrence.drag", json!({"occurrence": b, "rotate": back}));
    near(origin(&s, &[b]), [0.0, 0.0, 0.0]);
    // Grounded A, and turns that aren't, are refused.
    assert!(s.execute("occurrence.drag", &json!({"occurrence": first, "rotate": turn})).is_err());
    for bad in [
        json!({"occurrence": b, "rotate": {"origin": [0, 0, 0], "axis": [0, 0, 0], "angle": 1}}),
        // Too short to give a direction: it would have turned about Z.
        json!({"occurrence": b, "rotate": {"origin": [0, 0, 0], "axis": [1e-300, 0, 0], "angle": 1}}),
        json!({"occurrence": b, "rotate": null}),
        json!({"occurrence": b, "rotate": {"origin": [0, 0, 0], "axis": [0, 0, 1]}}),
        json!({"occurrence": b, "rotate": {"origin": [0, 0, 0], "axis": [0, 0, 1], "angle": 1, "spin": 2}}),
        json!({"occurrence": b, "rotate": [0, 0, 1]}),
        json!({"occurrence": b, "rotate": turn, "at": [0, 0, 0], "point": [1, 0, 0]}),
    ] {
        assert!(s.execute("occurrence.drag", &bad).is_err(), "{bad}");
    }
}

#[test]
fn rotate_in_a_turned_subassembly_turns_about_the_world_line() {
    let mut s = crate::session();
    part(&mut s, "Ground", [0.0, 0.0, 0.0]);
    // A subassembly turned a quarter about X, holding free part P.
    run(&mut s, "component.activate", json!({"component": "root"}));
    let sub = run(&mut s, "component.create", json!({"name": "Sub"}));
    let sub_occ = sub["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": sub_occ, "axis": [1, 0, 0], "angle": std::f64::consts::FRAC_PI_2, "move_grounded": true}));
    run(&mut s, "component.activate", json!({"component": sub["component"]}));
    let p = run(&mut s, "component.create", json!({"name": "P"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]}));
    let p_occ = p["occurrence"].as_u64().unwrap();
    let path = vec![sub_occ, p_occ];
    let world_of = |s: &Session, local: [f64; 3]| -> [f64; 3] {
        let w = s.occurrence_placement(&path).unwrap().world;
        arr(solidcraft_doc::apply_point(&w, cad_values::Vec3::new(local[0], local[1], local[2])))
    };
    let centre = world_of(&s, [25.0, 5.0, 5.0]);
    let corner = world_of(&s, [20.0, 0.0, 0.0]);
    run(&mut s, "component.activate", json!({"component": sub["component"]}));
    let turn = json!({"origin": centre, "axis": [0, 0, 1], "angle": std::f64::consts::PI});
    run(&mut s, "occurrence.drag", json!({"path": path, "rotate": turn}));
    // A half turn about the world vertical through the centre: the centre stays, and the corner
    // goes to the other side of it in world X and Y, its height unchanged.
    near(world_of(&s, [25.0, 5.0, 5.0]), centre);
    near(world_of(&s, [20.0, 0.0, 0.0]), [2.0 * centre[0] - corner[0], 2.0 * centre[1] - corner[1], corner[2]]);
}

#[test]
fn dragging_moves_a_free_part_by_the_grabbed_point_in_one_undo_step() {
    let mut s = crate::session();
    let (_, base) = part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (_, free) = part(&mut s, "Free", [20.0, 0.0, 0.0]);
    let undo = s.undo.len();
    let r = run(&mut s, "occurrence.drag", json!({"occurrence": free, "at": [25, 5, 10], "point": [35, 10, 10]}));
    assert_eq!(r["moved"], json!([free]));
    near(origin(&s, &[free]), [10.0, 5.0, 0.0]);
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(s.undo.last().map(|u| u.label.as_str()), Some("Drag Occurrence"));
    // Saved and opened again, it is where it was dragged.
    let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let t = back.occurrences.iter().find(|o| o.id == free).unwrap().transform;
    near([t[3][0], t[3][1], t[3][2]], [10.0, 5.0, 0.0]);
    run(&mut s, "edit.undo", json!({}));
    near(origin(&s, &[free]), [0.0, 0.0, 0.0]);
    // A grounded part stays where it is.
    let e = s.execute("occurrence.drag", &json!({"occurrence": base, "at": [0, 0, 0], "point": [5, 0, 0]})).unwrap_err().to_string();
    assert!(e.contains("grounded"), "{e}");
    near(origin(&s, &[base]), [0.0, 0.0, 0.0]);
}

#[test]
fn a_drag_captures_its_part_and_leaves_other_pending_moves_pending() {
    let mut s = crate::session();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (_, a) = part(&mut s, "A", [20.0, 0.0, 0.0]);
    let (_, b) = part(&mut s, "B", [40.0, 0.0, 0.0]);
    run(&mut s, "occurrence.move", json!({"occurrence": a, "translate": [0, 7, 0], "capture": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 9, 0], "capture": false}));
    run(&mut s, "occurrence.drag", json!({"occurrence": a, "at": [0, 0, 0], "point": [3, 0, 0]}));
    assert!(!s.pending_moves.contains_key(&a), "the dragged part's position is captured");
    let t = s.doc.occurrences.iter().find(|o| o.id == a).unwrap().transform;
    near([t[3][0], t[3][1], t[3][2]], [3.0, 7.0, 0.0]);
    assert!(s.pending_moves.contains_key(&b), "another part's move stays pending");
    near(origin(&s, &[b]), [0.0, 9.0, 0.0]);
    run(&mut s, "edit.undo", json!({}));
    near(origin(&s, &[a]), [0.0, 7.0, 0.0]);
    assert!(s.pending_moves.contains_key(&a), "undo gives the pending move back");
}

#[test]
fn dragging_uses_the_exact_path_of_a_repeated_placement() {
    let mut s = crate::session();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (asm, first) = part(&mut s, "Asm", [0.0, 0.0, 0.0]);
    run(&mut s, "occurrence.move", json!({"occurrence": first, "axis": [0, 0, 1], "angle": "90 deg"}));
    run(&mut s, "component.activate", json!({"component": asm}));
    let leaf = run(&mut s, "component.create", json!({"name": "Leaf"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    // The second instance of the assembly moves alone.
    run(&mut s, "occurrence.drag", json!({"path": [second], "at": [100, 0, 0], "point": [100, 30, 0]}));
    near(origin(&s, &[second]), [100.0, 30.0, 0.0]);
    near(origin(&s, &[first]), [0.0, 0.0, 0.0]);
    // Its leaf, a definition shared by both instances, moves in world X through that path's
    // rotated frame, and so in both.
    let before = origin(&s, &[first, leaf]);
    run(&mut s, "occurrence.drag", json!({"path": [second, leaf], "at": [100, 30, 0], "point": [110, 30, 0]}));
    near(origin(&s, &[second, leaf]), [110.0, 30.0, 0.0]);
    near(origin(&s, &[first, leaf]), [before[0] + 10.0, before[1], before[2]]);
    // The leaf alone, without the path of the instance it is in, is ambiguous.
    let e = s.execute("occurrence.drag", &json!({"occurrence": leaf, "at": [0, 0, 0], "point": [1, 0, 0]})).unwrap_err().to_string();
    assert!(e.contains("path"), "{e}");
}

#[test]
fn joints_hold_a_part_to_something_grounded_and_carry_a_free_chain_along() {
    let mut s = crate::session();
    let (_, base) = part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (_, arm) = part(&mut s, "Arm", [0.0, 0.0, 10.0]);
    let at = |o: u64, z: f64| json!({"occurrence": o, "point": [0, 0, z], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(base, 10.0), "b": at(arm, 10.0), "flip": true, "name": "Hinge"}));
    let e = s.execute("occurrence.drag", &json!({"occurrence": arm, "at": [0, 0, 0], "point": [5, 0, 0]})).unwrap_err().to_string();
    assert!(e.contains("grounded") && e.contains("Hinge"), "{e}");
    // Two parts jointed to each other and to nothing grounded move together.
    let (_, x) = part(&mut s, "X", [50.0, 0.0, 0.0]);
    let (_, y) = part(&mut s, "Y", [50.0, 0.0, 10.0]);
    run(&mut s, "joint.create", json!({"type": "rigid", "a": at(x, 10.0), "b": at(y, 10.0), "flip": true, "name": "Weld"}));
    let (x0, y0) = (origin(&s, &[x]), origin(&s, &[y]));
    let r = run(&mut s, "occurrence.drag", json!({"occurrence": y, "at": [0, 0, 0], "point": [0, 25, 0]}));
    assert_eq!(r["moved"].as_array().map(Vec::len), Some(2), "{r}");
    near(origin(&s, &[x]), [x0[0], x0[1] + 25.0, x0[2]]);
    near(origin(&s, &[y]), [y0[0], y0[1] + 25.0, y0[2]]);
    // Suppressed, the joint holds nothing.
    run(&mut s, "joint.edit", json!({"joint": "Hinge", "suppressed": true}));
    run(&mut s, "occurrence.drag", json!({"occurrence": arm, "at": [0, 0, 0], "point": [5, 0, 0]}));
}

#[test]
fn a_drag_and_a_world_move_leave_the_same_design() {
    // Whatever follows a moved part (projections, joints, Properties) follows a dragged one.
    let build = || {
        let mut s = crate::session();
        part(&mut s, "Base", [0.0, 0.0, 0.0]);
        let (_, free) = part(&mut s, "Free", [20.0, 0.0, 0.0]);
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.project", json!({"refs": [{"edge": [25, 0, 0]}]}));
        run(&mut s, "sketch.finish", json!({}));
        (s, free)
    };
    let (mut dragged, free) = build();
    let (mut moved, _) = build();
    run(&mut dragged, "occurrence.drag", json!({"occurrence": free, "at": [25, 0, 0], "point": [25, 15, 0]}));
    run(&mut moved, "occurrence.move", json!({"occurrence": free, "space": "world", "translate": [0, 15, 0]}));
    assert_eq!(dragged.doc.to_json(), moved.doc.to_json());
    let shown = |s: &Session| format!("{:?}", s.world_state().unwrap().sketches.iter().map(|k| &k.sketch.points).collect::<Vec<_>>());
    assert_eq!(shown(&dragged), shown(&moved));
}

#[test]
fn bad_drag_parameters_are_refused() {
    let mut s = crate::session();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (_, free) = part(&mut s, "Free", [20.0, 0.0, 0.0]);
    for p in [
        json!({}),
        json!({"occurrence": free}),
        json!({"occurrence": free, "at": [0, 0, 0]}),
        json!({"occurrence": free, "at": [0, 0, 0], "point": [1e300, 0, 0]}),
        json!({"occurrence": free, "at": [0, 0, "x"], "point": [0, 0, 0]}),
        json!({"path": [], "at": [0, 0, 0], "point": [1, 0, 0]}),
        json!({"path": [free, free], "at": [0, 0, 0], "point": [1, 0, 0]}),
        json!({"path": [999_999], "at": [0, 0, 0], "point": [1, 0, 0]}),
        json!({"occurrence": "nothing", "at": [0, 0, 0], "point": [1, 0, 0]}),
    ] {
        assert!(s.execute("occurrence.drag", &p).is_err(), "{p}");
    }
    near(origin(&s, &[free]), [0.0, 0.0, 0.0]);
}

#[test]
fn moving_a_grounded_part_needs_saying_so_and_it_stays_grounded() {
    let mut s = crate::session();
    let (_, base) = part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let e = s.execute("occurrence.move", &json!({"occurrence": base, "translate": [5, 0, 0]})).unwrap_err().to_string();
    assert!(e.contains("is grounded") && e.contains("occurrence.ground"), "{e}");
    run(&mut s, "occurrence.move", json!({"occurrence": base, "translate": [5, 0, 0], "move_grounded": true}));
    near(origin(&s, &[base]), [5.0, 0.0, 0.0]);
    assert!(grounded(&s, base));
}

/// The solver uses definitions' first paths; a drag through a rotated instance must carry
/// that local change to its jointed peers, including peers that are themselves shared.
#[test]
fn shared_joint_chains_follow_the_selected_frame_and_survive_solving() {
    let mut s = crate::session();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let asm = run(&mut s, "component.create", json!({"name": "Assembly"}));
    let first = asm["occurrence"].as_u64().unwrap();
    let a = run(&mut s, "component.create", json!({"name": "A"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4}));
    run(&mut s, "component.activate", json!({"component": asm["component"]}));
    let b = run(&mut s, "component.create", json!({"name": "B"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [10, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let at = |o| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a), "b": at(b), "flip": true}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": second, "angle": std::f64::consts::FRAC_PI_2, "origin": [100, 0, 0]}));
    run(&mut s, "occurrence.ground", json!({"occurrence": first, "grounded": true}));
    let undo = s.undo.len();
    let before = s.doc.to_json();
    let values = s.doc.assembly.joints[0].values.clone();
    // Drag the non-root side, through the second assembly's rotated frame.
    run(&mut s, "occurrence.drag", json!({"path": [second, b], "at": [100, 0, 0], "point": [110, 0, 0]}));
    near(origin(&s, &[second, a]), [110.0, 0.0, 0.0]);
    near(origin(&s, &[second, b]), [110.0, 0.0, 0.0]);
    near(origin(&s, &[first, a]), [0.0, -10.0, 0.0]);
    near(origin(&s, &[first, b]), [0.0, -10.0, 0.0]);
    let dragged = s.doc.to_json();
    let solution = run(&mut s, "joint.solve", json!({}));
    assert_eq!(solution["conflicts"], json!([]));
    assert_eq!(s.doc.to_json(), dragged, "solving preserves the dragged pose");
    assert_eq!(s.doc.assembly.joints[0].values, values);
    assert_eq!(s.undo.len(), undo + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_unique_part_can_drag_a_chain_through_a_shared_peer() {
    let mut s = crate::session();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (_, free) = part(&mut s, "Free", [20.0, 0.0, 0.0]);
    let asm = run(&mut s, "component.create", json!({"name": "Assembly"}));
    let first = asm["occurrence"].as_u64().unwrap();
    let peer = run(&mut s, "component.create", json!({"name": "Peer"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    let at = |o| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "rigid", "a": at(free), "b": at(peer), "flip": true}));
    run(&mut s, "occurrence.drag", json!({"occurrence": free, "at": [0, 0, 0], "point": [0, 15, 0]}));
    near(origin(&s, &[free]), [0.0, 15.0, 0.0]);
    near(origin(&s, &[first, peer]), [0.0, 15.0, 0.0]);
    near(origin(&s, &[second, peer]), [100.0, 15.0, 0.0]);
    let before = s.doc.to_json();
    run(&mut s, "joint.solve", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

/// #11723: Move Occurrence on a part that rigid joints hold to something grounded is put back by
/// the joint solve after it. The move still succeeds, but its reply says it was put back, gives
/// where the part is, and names the joint. A free chain follows the move, as before, and says
/// nothing.
#[test]
fn a_move_its_joints_undo_says_so() {
    let setups: [(&str, fn(&mut Session, u64, u64, u64)); 4] = [
        ("free chain", |_, _, _, _| {}),
        ("plate held to base", |s, base, plate, _| {
            run(s, "joint.as_built", json!({"type": "rigid", "a": base, "b": plate, "name": "Mount"}));
        }),
        ("motor held to base", |s, base, _, motor| {
            run(s, "joint.as_built", json!({"type": "rigid", "a": base, "b": motor, "name": "Mount"}));
        }),
        ("motor grounded", |s, _, _, motor| {
            run(s, "occurrence.ground", json!({"occurrence": motor, "grounded": true}));
        }),
    ];
    for (case, setup) in setups {
        let mut s = crate::session();
        let (_, base) = part(&mut s, "Base", [0.0, 0.0, 0.0]);
        let (_, plate) = part(&mut s, "Plate", [20.0, 0.0, 0.0]);
        let (_, motor) = part(&mut s, "Motor", [20.0, 0.0, 10.0]);
        run(&mut s, "joint.as_built", json!({"type": "rigid", "a": plate, "b": motor, "name": "Bolted"}));
        setup(&mut s, base, plate, motor);
        let (plate_at, motor_at) = (origin(&s, &[plate]), origin(&s, &[motor]));
        let r = run(&mut s, "occurrence.move", json!({"occurrence": plate, "space": "world", "translate": [0, 0, 30]}));
        let reply_at = [r["transform"][3][0].as_f64().unwrap(), r["transform"][3][1].as_f64().unwrap(), r["transform"][3][2].as_f64().unwrap()];
        near(reply_at, origin(&s, &[plate]));
        if case == "free chain" {
            near(origin(&s, &[plate]), [plate_at[0], plate_at[1], plate_at[2] + 30.0]);
            near(origin(&s, &[motor]), [motor_at[0], motor_at[1], motor_at[2] + 30.0]);
            assert!(r.get("reverted").is_none() && r.get("warning").is_none(), "{case}: {r}");
            continue;
        }
        near(origin(&s, &[plate]), plate_at);
        assert_eq!(r["reverted"], json!(true), "{case}: {r}");
        let warning = r["warning"].as_str().unwrap_or_default();
        let holder = if case == "motor grounded" { "Bolted" } else { "Mount" };
        assert!(warning.contains(holder) && warning.contains("joint.reach") && warning.contains("joint.edit"), "{case}: {warning}");
    }
}

/// #11723: a part inside an assembly placed twice has no path of its own. When its joints put it
/// back, the warning still names the joint that holds it.
#[test]
fn a_move_its_joints_undo_names_the_joint_in_a_repeated_assembly() {
    let mut s = crate::session();
    let (_, base) = part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let arm = run(&mut s, "component.create", json!({"name": "Arm"}));
    let (arm_component, arm_at) = (arm["component"].as_u64().unwrap(), arm["occurrence"].as_u64().unwrap());
    run(&mut s, "component.activate", json!({"component": arm_component}));
    let plate = run(&mut s, "component.create", json!({"name": "Plate"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": base, "b": plate, "name": "Mount"}));
    run(&mut s, "occurrence.copy", json!({"occurrence": arm_at, "translate": [0, 50, 0]}));
    let r = run(&mut s, "occurrence.move", json!({"occurrence": plate, "translate": [0, 0, 30]}));
    assert_eq!(r["reverted"], json!(true), "{r}");
    let warning = r["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("Mount"), "the warning names the joint: {warning}");
}

/// #8197: `file.insert_step` names a component `cap` and its occurrence `cap:1`; a script that
/// gives the component's name to an occurrence command gets that one occurrence.
#[test]
fn an_occurrence_command_takes_the_name_of_a_component_with_one_occurrence() {
    let mut s = crate::session();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (_, cap) = part(&mut s, "cap", [20.0, 0.0, 0.0]);
    run(&mut s, "occurrence.move", json!({"occurrence": "cap", "translate": [0, 10, 0]}));
    near(origin(&s, &[cap]), [0.0, 10.0, 0.0]);
}

#[test]
fn a_component_with_several_occurrences_is_refused_by_name_and_the_error_lists_them() {
    let mut s = crate::session();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (component, first) = part(&mut s, "cap", [20.0, 0.0, 0.0]);
    run(&mut s, "occurrence.copy", json!({"component": "cap", "translate": [0, 30, 0]}));
    let names: Vec<String> = s.doc.occurrences.iter().filter(|o| o.component == component).map(|o| o.name.clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    let e = s.execute("occurrence.move", &json!({"occurrence": "cap", "translate": [0, 10, 0]})).unwrap_err().to_string();
    assert!(e.contains("no occurrence `cap`") && names.iter().all(|n| e.contains(&format!("`{n}`"))), "{e}");
    near(origin(&s, &[first]), [0.0, 0.0, 0.0]);
}

#[test]
fn an_unknown_name_or_a_number_that_is_no_occurrence_stays_a_plain_refusal() {
    let mut s = crate::session();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (component, _) = part(&mut s, "cap", [20.0, 0.0, 0.0]);
    let missing = 90_000 + component;
    for (given, want) in [(json!("nothing"), "no occurrence `nothing`"), (json!(missing), &format!("no occurrence `{missing}`"))] {
        let e = s.execute("occurrence.move", &json!({"occurrence": given, "translate": [0, 10, 0]})).unwrap_err().to_string();
        assert!(e.ends_with(want), "{e}");
    }
}

/// #27640: when a nested subassembly (whose definition parent is root, not the outer parent)
/// holds a jointed child inside it, `drag_group` on the outer parent must keep the nested
/// grandchild inside the parent's subtree rather than emitting a separate move for it (2x move).
#[test]
fn moving_parent_with_reparented_jointed_nested_child_and_capture_position_moves_once() {
    let mut s = crate::session();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (parent_comp, parent_occ) = part(&mut s, "OuterParent", [0.0, 0.0, 0.0]);

    // Build Child (whose Component::parent == 0) holding Grandchild (Component::parent == child_comp).
    let (child_comp, nested_child) = part(&mut s, "InnerChild", [20.0, 0.0, 0.0]);
    run(&mut s, "component.activate", json!({"component": child_comp}));
    let grandchild_occ = run(&mut s, "component.create", json!({"name": "Grandchild"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    // Reparent one instance of InnerChild into OuterParent while keeping another instance outside
    // so InnerChild's definition parent remains root, then rigid-joint Grandchild to nested_child.
    run(&mut s, "occurrence.copy", json!({"component": child_comp, "translate": [0, 80, 0]}));
    run(&mut s, "occurrence.reparent", json!({"occurrence": nested_child, "parent": parent_comp}));

    let child_path = [parent_occ, nested_child];
    let grand_path = [parent_occ, nested_child, grandchild_occ];
    let at = |path: &[u64]| json!({"path": path, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "rigid", "a": at(&child_path), "b": at(&grand_path), "flip": true}));

    // Earlier Move + Capture Position inside the nested assembly.
    run(&mut s, "component.activate", json!({"component": parent_comp, "occurrence": parent_occ, "path": [parent_occ]}));
    run(&mut s, "occurrence.move", json!({"occurrence": nested_child, "path": child_path, "translate": [0, 15, 0], "capture": false}));
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    assert_eq!(s.drag_group(&[parent_occ]).unwrap(), vec![vec![parent_occ]]);

    let p0 = origin(&s, &[parent_occ]);
    let c0 = origin(&s, &child_path);
    let g0 = origin(&s, &grand_path);

    // Drag and Move + Capture All Position must both translate every nested level by 1x.
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": parent_occ, "path": [parent_occ], "space": "world", "translate": [100, 0, 0], "capture": false}),
    );
    run(&mut s, "component.capture_position", json!({}));
    near(origin(&s, &[parent_occ]), [p0[0] + 100.0, p0[1], p0[2]]);
    near(origin(&s, &child_path), [c0[0] + 100.0, c0[1], c0[2]]);
    near(origin(&s, &grand_path), [g0[0] + 100.0, g0[1], g0[2]]);

    // Undo restores the pending move; re-capturing and then dragging both move every level 1x.
    run(&mut s, "edit.undo", json!({}));
    assert!(s.pending_moves.contains_key(&parent_occ));
    near(origin(&s, &grand_path), [g0[0] + 100.0, g0[1], g0[2]]);
    run(&mut s, "component.capture_position", json!({}));
    near(origin(&s, &[parent_occ]), [p0[0] + 100.0, p0[1], p0[2]]);
    near(origin(&s, &child_path), [c0[0] + 100.0, c0[1], c0[2]]);
    near(origin(&s, &grand_path), [g0[0] + 100.0, g0[1], g0[2]]);
    run(&mut s, "occurrence.drag", json!({"path": [parent_occ], "at": [0, 0, 0], "point": [50, 25, 0]}));
    near(origin(&s, &[parent_occ]), [p0[0] + 150.0, p0[1] + 25.0, p0[2]]);
    near(origin(&s, &child_path), [c0[0] + 150.0, c0[1] + 25.0, c0[2]]);
    near(origin(&s, &grand_path), [g0[0] + 150.0, g0[1] + 25.0, g0[2]]);
}

/// #26617: in Assemble mode a drag is captured where it is made. A slot cut into both boxes from A
/// stays in B when B is dragged away, and a run of drags records one Capture Position marker with
/// one move of B.
#[test]
fn assemble_mode_drags_are_captured_and_keep_earlier_cuts_on_the_part() {
    let mut s = crate::session();
    for (command, params) in [
        ("component.create", json!({"name": "A", "parent": "root", "activate": true})),
        ("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "name": "BoxA", "body_name": "CubeA"})),
        ("component.activate", json!({"component": "root"})),
        ("component.create", json!({"name": "B", "parent": "root", "activate": true})),
        ("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [30, 0, 0], "name": "BoxB", "body_name": "CubeB"})),
        ("component.activate", json!({"component": "A"})),
        ("sketch.create", json!({"plane": {"x_dir": [1, 0, 0], "y_dir": [0, 1, 0], "origin": [0, 0, 20]}, "name": "CutSketch"})),
        ("sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [45, 15]})),
        ("sketch.finish", json!({})),
        (
            "solid.extrude",
            json!({"sketch": "CutSketch", "distance": 5, "direction": "negative", "operation": "cut", "targets": ["CubeA", "CubeB"], "name": "CutBoth"}),
        ),
        ("component.activate", json!({"component": "root"})),
        ("assemble.begin", json!({})),
        ("occurrence.drag", json!({"occurrence": "B:1", "at": [40, 10, 20], "point": [45, 10, 20], "continuous": true})),
        ("occurrence.drag", json!({"occurrence": "B:1", "at": [45, 10, 20], "point": [50, 10, 20], "continuous": true})),
        ("assemble.finish", json!({})),
    ] {
        run(&mut s, command, params);
    }
    let m = run(&mut s, "inspect.measure", json!({"bodies": ["CubeB"]}));
    let (volume, x) = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["bbox"]["min"][0].as_f64().unwrap());
    assert!((volume - 7250.0).abs() < 1e-6 && (x - 40.0).abs() < 1e-6, "B keeps its slot and moves 10 mm: {volume} {x}");
    let markers: Vec<_> = s
        .doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::CapturePosition { moves, .. } => Some(moves.len()),
            _ => None,
        })
        .collect();
    assert_eq!(markers, vec![1], "one marker with one move of B");
    assert!(s.pending_moves.is_empty() && !s.has_uncaptured_positions());
}

/// #42112, #23730: `timeline: false` keeps every pending move as the placement and adds no entry; one Undo step takes
/// it back. A move that follows a parameter is left pending, because only an entry keeps what it follows. The fields
/// that describe an entry are refused with it.
#[test]
fn a_position_is_captured_without_a_timeline_entry() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "7 mm"}));
    let (_, a) = part(&mut s, "A", [0.0, 0.0, 0.0]);
    let (_, b) = part(&mut s, "B", [20.0, 0.0, 0.0]);
    let (_, c) = part(&mut s, "C", [40.0, 0.0, 0.0]);
    for (id, by) in [(a, json!([5, 0, 0])), (b, json!([0, 6, 0])), (c, json!([0, 0, "gap"]))] {
        run(&mut s, "occurrence.move", json!({"occurrence": id, "translate": by, "capture": false, "move_grounded": true}));
    }
    let features = s.doc.features.len();
    let stored = |s: &Session, id: u64| {
        let m = s.doc.occurrences.iter().find(|o| o.id == id).unwrap().transform;
        [m[3][0], m[3][1], m[3][2]]
    };
    for wrong in [json!({"timeline": false, "name": "Here"}), json!({"timeline": false, "moves": [{"occurrence": a, "translate": [1, 0, 0]}]})] {
        assert!(s.execute("component.capture_position", &wrong).is_err(), "{wrong}");
    }
    assert_eq!(s.pending_moves.len(), 3, "a refused call changes nothing");

    let out = run(&mut s, "component.capture_position", json!({"timeline": false}));
    assert_eq!((&out["captured"], &out["pending"], out.get("feature")), (&json!(2), &json!(1), None), "{out}");
    assert_eq!(s.doc.features.len(), features, "no entry");
    assert_eq!((stored(&s, a), stored(&s, b), stored(&s, c)), ([5.0, 0.0, 0.0], [0.0, 6.0, 0.0], [0.0; 3]));
    assert_eq!(s.pending_moves.keys().copied().collect::<Vec<_>>(), [c], "it waits for an entry");
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "9 mm"}));
    assert_eq!(origin(&s, &[c]), [0.0, 0.0, 9.0], "and still follows");

    // An entry for the one that is left takes nothing from the other two.
    let entry = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    assert_eq!((origin(&s, &[a]), origin(&s, &[b]), origin(&s, &[c])), ([5.0, 0.0, 0.0], [0.0, 6.0, 0.0], [0.0, 0.0, 9.0]));
    run(&mut s, "timeline.delete", json!({"feature": entry}));
    assert_eq!((origin(&s, &[a]), origin(&s, &[b]), origin(&s, &[c])), ([5.0, 0.0, 0.0], [0.0, 6.0, 0.0], [0.0; 3]));
}

/// #42112: a part placed again after a Capture Position entry stays where it was put when that entry is deleted. The
/// entry holds a move of 50 mm in X and not a place, so before, the part jumped back by it. A part that was not placed
/// again goes back as before, and with two entries only the ones before the placing lose their hold.
#[test]
fn deleting_a_capture_leaves_a_part_that_was_placed_again() {
    let mut s = Session::default();
    let (_, held) = part(&mut s, "Held", [0.0, 0.0, 0.0]);
    let (_, again) = part(&mut s, "Again", [20.0, 0.0, 0.0]);
    let capture = |s: &mut Session, by: [f64; 3]| {
        for id in [held, again] {
            run(s, "occurrence.move", json!({"occurrence": id, "translate": by, "capture": false, "move_grounded": true}));
        }
        run(s, "component.capture_position", json!({}))["feature"].as_u64().unwrap()
    };
    let first = capture(&mut s, [50.0, 0.0, 0.0]);
    let second = capture(&mut s, [0.0, 0.0, 4.0]);
    // Placed again, turned a quarter as well: 30 mm in Y.
    run(&mut s, "occurrence.move", json!({"occurrence": again, "translate": [0, 30, 0], "axis": [0, 0, 1], "angle": "90 deg", "origin": [50, 0, 0]}));
    let place = s.occurrence_placement(&[again]).unwrap().world;
    let stands = |s: &Session, why: &str| {
        let now = s.occurrence_placement(&[again]).unwrap().world;
        assert!(now.iter().flatten().zip(place.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9), "{why}: {now:?} for {place:?}");
    };
    assert!((origin(&s, &[again])[1] - 30.0).abs() < 1e-9);

    let text = s.doc.to_json();
    assert!(text.contains("placed_after"), "a saved design keeps what is needed");
    run(&mut s, "timeline.delete", json!({"feature": first}));
    stands(&s, "the first entry deleted");
    assert_eq!(origin(&s, &[held]), [0.0, 0.0, 4.0], "not placed again: it goes back by the 50 mm");
    run(&mut s, "timeline.delete", json!({"feature": second}));
    stands(&s, "and the second");
    assert_eq!(origin(&s, &[held]), [0.0; 3]);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    stands(&s, "both back");
    assert_eq!(origin(&s, &[held]), [50.0, 0.0, 4.0]);

    // An entry made after the placing moves the part from there, and goes with its own move alone.
    let third = capture(&mut s, [1.0, 2.0, 3.0]);
    run(&mut s, "timeline.delete", json!({"feature": third}));
    stands(&s, "an entry after the placing deleted");
}

/// #42112: three more ways a deletion could move a part that was placed again. An entry made after the placing and
/// deleted together with an earlier one takes its own move along. A deletion while the timeline is rolled back to
/// before the entry the placing followed holds after rolling forward. And a move that would pass the range of
/// placements if it started from the old base does not stop the deletion.
#[test]
fn a_part_placed_again_stays_where_entries_go_together_or_behind_the_marker() {
    let scene = |by: [f64; 3], place: [f64; 3], later: [f64; 3]| {
        let mut s = Session::default();
        let (_, id) = part(&mut s, "P", [0.0, 0.0, 0.0]);
        let capture = |s: &mut Session, by: [f64; 3]| {
            run(s, "occurrence.move", json!({"occurrence": id, "translate": by, "capture": false, "move_grounded": true}));
            run(s, "component.capture_position", json!({}))["feature"].as_u64().unwrap()
        };
        let first = capture(&mut s, by);
        let second = capture(&mut s, [0.0, 0.0, 4.0]);
        run(&mut s, "occurrence.move", json!({"occurrence": id, "translate": place, "move_grounded": true}));
        let third = capture(&mut s, later);
        (s, id, [first, second, third])
    };

    let (mut s, id, [first, _, third]) = scene([50.0, 0.0, 0.0], [0.0, 30.0, 0.0], [1.0, 2.0, 3.0]);
    near(origin(&s, &[id]), [51.0, 32.0, 7.0]);
    let script = run(&mut s, "timeline.export_script", json!({}));
    assert!(script["omitted"].to_string().contains("stay in place"), "a script says what it leaves out: {}", script["omitted"]);
    run(&mut s, "timeline.delete", json!({"features": [first, third]}));
    near(origin(&s, &[id]), [50.0, 30.0, 4.0]);

    // The timeline is rolled back to between the first two entries.
    let (mut s, id, [first, second, _]) = scene([50.0, 0.0, 0.0], [0.0, 30.0, 0.0], [1.0, 2.0, 3.0]);
    let at = s.doc.features.iter().position(|f| f.id == second).unwrap();
    run(&mut s, "timeline.roll_to", json!({"position": at}));
    run(&mut s, "timeline.delete", json!({"feature": second}));
    let end = s.doc.features.len();
    run(&mut s, "timeline.roll_to", json!({"position": end}));
    near(origin(&s, &[id]), [51.0, 32.0, 7.0]);
    run(&mut s, "timeline.delete", json!({"feature": first}));
    near(origin(&s, &[id]), [51.0, 32.0, 7.0]);

    // From the new base the last entry alone would pass 1,000,000,000 mm on its way.
    let (mut s, id, [first, ..]) = scene([-9e8, 0.0, 0.0], [2e8, 0.0, 0.0], [9e8, 0.0, 0.0]);
    let stood = origin(&s, &[id]);
    run(&mut s, "timeline.delete", json!({"feature": first}));
    assert!((origin(&s, &[id])[0] - stood[0]).abs() < 1e-6, "{:?} for {stood:?}", origin(&s, &[id]));
}

/// #42112: a joint's value kept without an entry stays when the entry that set it before is suppressed or deleted, and
/// is in the saved design.
#[test]
fn a_joint_kept_without_an_entry_does_not_depend_on_the_entry_before() {
    for suppressed in [false, true] {
        let mut s = crate::session();
        let (_, base) = part(&mut s, "Base", [0.0, 0.0, 0.0]);
        let (_, arm) = part(&mut s, "Arm", [0.0, 0.0, 10.0]);
        let at = |o: u64| json!({"occurrence": o, "point": [0, 0, 10], "z": [0, 0, 1]});
        run(&mut s, "joint.create", json!({"type": "revolute", "a": at(base), "b": at(arm), "flip": true, "name": "Hinge"}));
        let value = |s: &Session| {
            let id = s.doc.assembly.joints[0].id;
            solidcraft_doc::joints::joint_values(&s.doc.assembly)[&id][0]
        };
        run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 20}));
        let entry = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
        if suppressed {
            run(&mut s, "timeline.suppress", json!({"feature": entry, "suppressed": true}));
        }
        run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 50}));
        let kept = value(&s);
        run(&mut s, "component.capture_position", json!({"timeline": false}));
        let again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!((value(&again) - kept).abs() < 1e-9, "suppressed {suppressed}: {} for {kept} after a reopen", value(&again));
        run(&mut s, "timeline.delete", json!({"feature": entry}));
        assert!((value(&s) - kept).abs() < 1e-9, "suppressed {suppressed}: {} for {kept} after the delete", value(&s));
    }
}

/// #42112: a part kept without an entry leaves the joints alone that stand as they were captured. A hinge captured at
/// two values keeps both, so the first is back once the second entry is deleted, while a hinge driven since then is
/// kept at its new value.
#[test]
fn a_part_kept_without_an_entry_leaves_the_captured_values_of_the_joints() {
    for other_driven in [false, true] {
        let mut s = crate::session();
        let [(_, base), (_, arm), (_, other), (_, free)] =
            [("Base", 0.0), ("Arm", 10.0), ("Other", 20.0), ("Free", 60.0)].map(|(n, z)| part(&mut s, n, [0.0, 0.0, z]));
        let hinge = |s: &mut Session, name: &str, to: u64, z: f64| {
            let at = |o: u64| json!({"occurrence": o, "point": [0, 0, z], "z": [0, 0, 1]});
            run(s, "joint.create", json!({"type": "revolute", "a": at(base), "b": at(to), "flip": true, "name": name}));
        };
        hinge(&mut s, "Hinge", arm, 10.0);
        hinge(&mut s, "Second", other, 20.0);
        let value = |s: &Session, k: usize| solidcraft_doc::joints::joint_values(&s.doc.assembly)[&s.doc.assembly.joints[k].id][0];
        let captured = |s: &mut Session, degrees: f64| {
            run(s, "joint.drive", json!({"joint": "Hinge", "value": degrees}));
            (value(s, 0), run(s, "component.capture_position", json!({}))["feature"].as_u64().unwrap())
        };
        let ((first, _), (second, entry)) = (captured(&mut s, 30.0), captured(&mut s, 60.0));
        assert!((second - first).abs() > 0.1, "{first} and {second}");

        run(&mut s, "occurrence.move", json!({"occurrence": free, "translate": [5, 0, 0], "capture": false}));
        if other_driven {
            run(&mut s, "joint.drive", json!({"joint": "Second", "value": 40}));
        }
        let driven = value(&s, 1);
        run(&mut s, "component.capture_position", json!({"timeline": false}));
        assert!(!s.has_uncaptured_positions() && (value(&s, 0) - second).abs() < 1e-9, "{}", value(&s, 0));
        near(origin(&s, &[free]), [5.0, 0.0, 0.0]);

        run(&mut s, "timeline.delete", json!({"feature": entry}));
        assert!((value(&s, 0) - first).abs() < 1e-9, "other driven {other_driven}: {} for {first}", value(&s, 0));
        assert!((value(&s, 1) - driven).abs() < 1e-9, "other driven {other_driven}: {} for {driven}", value(&s, 1));
        near(origin(&s, &[free]), [5.0, 0.0, 0.0]);
    }
}

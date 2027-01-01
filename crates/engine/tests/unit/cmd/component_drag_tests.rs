//! The design's first part is grounded; dragging a free part moves it (#2804).
use cad_geom::det::DetMath;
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

/// Two 20 mm boxes, A and B, with one slot cut across both, then a pin on A and a hinge that
/// holds B on it: on the pin's round edge, which is built after the slot, or on a fixed point.
/// The slot takes 15 x 10 x 5 mm out of B's 8,000 mm³ (#43507).
fn slotted_boxes_on_a_hinge(on_the_pin: bool) -> Session {
    let mut s = crate::session();
    let at = if on_the_pin {
        json!({"occurrence": "A:1", "circle": [25, 10, 4]})
    } else {
        json!({"occurrence": "A:1", "point": [25, 10, 4], "z": [0, 0, 1]})
    };
    for (command, params) in [
        ("component.create", json!({"name": "A", "parent": "root", "activate": true})),
        ("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "CubeA"})),
        ("component.activate", json!({"component": "root"})),
        ("component.create", json!({"name": "B", "parent": "root", "activate": true})),
        ("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [30, 0, 0], "body_name": "CubeB"})),
        ("component.activate", json!({"component": "A"})),
        ("sketch.create", json!({"plane": {"x_dir": [1, 0, 0], "y_dir": [0, 1, 0], "origin": [0, 0, 20]}, "name": "CutSketch"})),
        ("sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [45, 15]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "CutSketch", "distance": 5, "direction": "negative", "operation": "cut", "targets": ["CubeA", "CubeB"]})),
        ("component.activate", json!({"component": "A"})),
        ("solid.cylinder", json!({"base": [25, 10, 0], "radius": 2, "height": 4, "axis": [0, 0, 1], "body_name": "Pin", "operation": "new"})),
        ("component.activate", json!({"component": "root"})),
        ("joint.as_built", json!({"type": "revolute", "name": "Hinge", "a": "A:1", "b": "B:1", "at": at})),
    ] {
        run(&mut s, command, params);
    }
    assert!((volume_of_b(&mut s) - 7250.0).abs() < 1e-6, "the slot is in B before the drag");
    s
}

fn volume_of_b(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({"bodies": ["CubeB"]}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// A quarter turn of B about the hinge, as a drag of it along its joint asks for.
fn quarter_turn(s: &mut Session) {
    run(s, "joint.reach", json!({"occurrence": "B:1", "at": [40, 10, 10], "point": [25, 25, 10]}));
}

/// A joint drag in Assemble mode keeps the cuts made before it, as a drag of a free part does.
#[test]
fn assemble_mode_joint_drags_keep_earlier_cuts_on_the_part() {
    for on_the_pin in [true, false] {
        let mut s = slotted_boxes_on_a_hinge(on_the_pin);
        run(&mut s, "assemble.begin", json!({}));
        quarter_turn(&mut s);
        run(&mut s, "assemble.finish", json!({}));
        let volume = volume_of_b(&mut s);
        assert!((volume - 7250.0).abs() < 1e-6, "on the pin {on_the_pin}: B keeps its slot, {volume}");
        assert_turned(&mut s);
        assert_eq!(captures(&s), 1);
        assert!(!s.has_uncaptured_positions(), "on the pin {on_the_pin}: nothing is left to capture");
        run(&mut s, "component.capture_position", json!({}));
        assert!((volume_of_b(&mut s) - 7250.0).abs() < 1e-6 && captures(&s) == 1, "on the pin {on_the_pin}: captured already");
    }
}

/// Capture Position after a joint drag brings the cuts made before it back, also where the joint
/// sits on a face that is built after them.
#[test]
fn capture_position_after_a_joint_drag_brings_earlier_cuts_back() {
    for on_the_pin in [false, true] {
        let mut s = slotted_boxes_on_a_hinge(on_the_pin);
        quarter_turn(&mut s);
        run(&mut s, "component.capture_position", json!({}));
        let volume = volume_of_b(&mut s);
        assert!((volume - 7250.0).abs() < 1e-6, "on the pin {on_the_pin}: B has its slot again, {volume}");
        assert_turned(&mut s);
    }
}

/// The same for a joint driven to a value.
#[test]
fn capture_position_after_a_driven_joint_brings_earlier_cuts_back() {
    for on_the_pin in [false, true] {
        let mut s = slotted_boxes_on_a_hinge(on_the_pin);
        run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
        run(&mut s, "component.capture_position", json!({}));
        let volume = volume_of_b(&mut s);
        assert!((volume - 7250.0).abs() < 1e-6, "on the pin {on_the_pin}: B has its slot again, {volume}");
        assert_turned(&mut s);
    }
}

/// B stands a quarter turn about the hinge from where it was: from x 30..50, y 0..20 to
/// x 15..35, y 15..35.
fn assert_turned(s: &mut Session) {
    let m = run(s, "inspect.measure", json!({"bodies": ["CubeB"]}));
    let min = |k: usize| m["bodies"][0]["bbox"]["min"][k].as_f64().unwrap();
    assert!((min(0) - 15.0).abs() < 1e-6 && (min(1) - 15.0).abs() < 1e-6, "B is turned: {m}");
}

/// The Capture Position steps in the timeline.
fn captures(s: &Session) -> usize {
    s.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::CapturePosition { .. })).count()
}

/// A run of joint drags and drives in Assemble mode makes one step, and Undo takes the last of
/// them back together with what it added to the step.
#[test]
fn assemble_mode_joint_moves_share_one_step_and_undo() {
    let mut s = slotted_boxes_on_a_hinge(true);
    run(&mut s, "assemble.begin", json!({}));
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 30}));
    assert!((volume_of_b(&mut s) - 7250.0).abs() < 1e-6 && captures(&s) == 1, "driven");
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    assert!((volume_of_b(&mut s) - 7250.0).abs() < 1e-6 && captures(&s) == 1, "driven again");
    assert_turned(&mut s);
    run(&mut s, "edit.undo", json!({}));
    assert!((s.doc.assembly.joints[0].values[0].to_degrees() - 30.0).abs() < 1e-6, "{:?}", s.doc.assembly.joints[0].values);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(captures(&s), 0);
    assert!(s.doc.occurrences.iter().all(|o| o.base_transform.is_none()));
    assert!((volume_of_b(&mut s) - 7250.0).abs() < 1e-6 && s.doc.assembly.joints[0].values[0].abs() < 1e-9, "as before the drives");
}

/// A joint dragged outside Assemble mode first, and again in it: the slot comes back, and
/// deleting the step puts B where it stood before both.
#[test]
fn a_drag_in_assemble_mode_keeps_where_an_uncaptured_one_started() {
    let mut s = slotted_boxes_on_a_hinge(true);
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 30}));
    run(&mut s, "assemble.begin", json!({}));
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    run(&mut s, "assemble.finish", json!({}));
    assert!((volume_of_b(&mut s) - 7250.0).abs() < 1e-6, "{}", volume_of_b(&mut s));
    assert_turned(&mut s);
    let step = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::CapturePosition { .. })).unwrap().id;
    run(&mut s, "timeline.delete", json!({"feature": step}));
    let m = run(&mut s, "inspect.measure", json!({"bodies": ["CubeB"]}));
    assert!((m["bodies"][0]["bbox"]["min"][0].as_f64().unwrap() - 30.0).abs() < 1e-6, "B is back: {m}");
    assert!((volume_of_b(&mut s) - 7250.0).abs() < 1e-6);
}

/// The middle of B in x and y: 15 mm from the hinge at (25, 10), `degrees` round from +x. Returns B's volume.
fn assert_stands(s: &mut Session, degrees: f64) -> f64 {
    let m = run(s, "inspect.measure", json!({"bodies": ["CubeB"]}));
    let middle = |k: usize| (m["bodies"][0]["bbox"]["min"][k].as_f64().unwrap() + m["bodies"][0]["bbox"]["max"][k].as_f64().unwrap()) * 0.5;
    let (sin, cos) = degrees.to_radians().det_sin_cos();
    assert!((middle(0) - 25.0 - 15.0 * cos).abs() < 1e-6 && (middle(1) - 10.0 - 15.0 * sin).abs() < 1e-6, "B is at {degrees}°: {m}");
    m["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// [`assert_stands`], with the slot in B.
fn assert_at(s: &mut Session, degrees: f64) {
    let volume = assert_stands(s, degrees);
    assert!((volume - 7250.0).abs() < 1e-6, "B at {degrees}° has its slot: {volume}");
}

fn drive(s: &mut Session, degrees: f64) {
    run(s, "joint.drive", json!({"joint": "Hinge", "value": degrees}));
}

fn steps(s: &Session) -> Vec<u64> {
    s.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::CapturePosition { .. })).map(|f| f.id).collect()
}

fn reopened(s: &Session) -> Session {
    Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())
}

/// Every Capture Position records how far the joints moved a part since the one before, so the
/// part stays where it is when the joint is deleted, also in a design saved and opened again.
#[test]
fn later_captures_record_the_parts_a_joint_moved() {
    for on_the_pin in [true, false] {
        let mut s = slotted_boxes_on_a_hinge(on_the_pin);
        drive(&mut s, 90.0);
        run(&mut s, "component.capture_position", json!({}));
        drive(&mut s, 120.0);
        run(&mut s, "component.capture_position", json!({}));
        assert_eq!(captures(&s), 2);
        assert_at(&mut s, 120.0);
        assert_at(&mut reopened(&s), 120.0);
        run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
        assert_at(&mut s, 120.0);
        assert_at(&mut reopened(&s), 120.0);
    }
}

/// With the first of two Capture Position steps deleted, B keeps where the timeline starts it.
#[test]
fn deleting_the_first_of_two_captures_keeps_earlier_cuts() {
    let mut s = slotted_boxes_on_a_hinge(true);
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    drive(&mut s, 120.0);
    run(&mut s, "component.capture_position", json!({}));
    let first = steps(&s)[0];
    run(&mut s, "timeline.delete", json!({"feature": first}));
    assert_at(&mut s, 120.0);
    assert_at(&mut reopened(&s), 120.0);
}

/// #42112: a joint move kept without a timeline entry, after one that has an entry. B keeps its slot and its place,
/// also when the joint goes. With the entry deleted the joint still has its value, and B stands there.
#[test]
fn a_joint_move_kept_without_an_entry_keeps_earlier_cuts() {
    let moved = || {
        let mut s = slotted_boxes_on_a_hinge(true);
        drive(&mut s, 90.0);
        run(&mut s, "component.capture_position", json!({}));
        drive(&mut s, 120.0);
        run(&mut s, "component.capture_position", json!({"timeline": false}));
        assert_eq!(captures(&s), 1);
        assert!(!s.has_uncaptured_positions());
        s
    };
    let mut s = moved();
    assert_at(&mut s, 120.0);
    let mut again = reopened(&s);
    assert_at(&mut again, 120.0);
    for s in [&mut s, &mut again] {
        run(s, "joint.delete", json!({"joint": "Hinge"}));
        assert_at(s, 120.0);
        assert_at(&mut reopened(s), 120.0);
    }
    let mut s = moved();
    let step = steps(&s)[0];
    run(&mut s, "timeline.delete", json!({"feature": step}));
    assert_stands(&mut s, 120.0);
}

/// #42112: a move that the joints put back is not a place to keep. Kept without a timeline entry, it leaves B where it
/// stands, its slot in it and its start in the timeline as they were.
#[test]
fn a_move_the_joints_put_back_changes_no_earlier_cut() {
    let mut s = slotted_boxes_on_a_hinge(true);
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    let start = |s: &Session| s.doc.occurrences.iter().find(|o| o.name == "B:1").unwrap().base_transform.unwrap();
    let before = start(&s);
    run(&mut s, "occurrence.move", json!({"occurrence": "B:1", "translate": [0, 0, 30], "capture": false}));
    let out = run(&mut s, "component.capture_position", json!({"timeline": false}));
    assert_eq!(out["reverted"], json!(["B:1"]), "{out}");
    assert!(before.iter().flatten().zip(start(&s).iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9), "{:?}", start(&s));
    assert!(s.doc.placed_after.is_empty(), "it was not placed");
    assert_at(&mut s, 90.0);
    assert_at(&mut reopened(&s), 90.0);
}

/// #43617 moves a loose part without solving the joints where nothing else can move. What the joints hold is noted in
/// the same pass where an entry keeps a part's place, so B stays where a second joint has it when that one goes.
#[test]
fn a_part_stays_when_its_joint_goes_after_a_loose_part_was_dragged() {
    let mut s = slotted_boxes_on_a_hinge(true);
    let (_, c) = part(&mut s, "C", [100.0, 0.0, 0.0]);
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
    let side = |o: &str, z: f64| json!({"occurrence": o, "point": [0, 0, z], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": side("A:1", 20.0), "b": side("B:1", 0.0), "flip": true, "name": "Second"}));
    let place = |s: &Session| s.doc.occurrences.iter().find(|o| o.name == "B:1").unwrap().transform;
    let held = place(&s);
    run(&mut s, "assemble.begin", json!({}));
    for y in [30.0, 40.0] {
        run(&mut s, "occurrence.drag", json!({"occurrence": c, "at": [105, 5, 10], "point": [105, y, 10]}));
    }
    run(&mut s, "assemble.finish", json!({}));
    run(&mut s, "joint.delete", json!({"joint": "Second"}));
    for (s, what) in [(&s, "at once"), (&reopened(&s), "opened again")] {
        assert!(held.iter().flatten().zip(place(s).iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-6), "{what}: {:?} for {held:?}", place(s));
    }
}

/// #42112 for a part that a joint placed: put somewhere else once the joint is gone, it stays there when the entry that
/// keeps where the joint had it is deleted.
#[test]
fn a_part_placed_again_after_its_joint_went_stays_when_its_entry_goes() {
    for later in [false, true] {
        let mut s = slotted_boxes_on_a_hinge(true);
        drive(&mut s, 90.0);
        run(&mut s, "component.capture_position", json!({}));
        run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
        let b = s.doc.occurrences.iter().find(|o| o.name == "B:1").unwrap().id;
        run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [1, 2, 30], "axis": [0, 1, 0], "angle": "30 deg"}));
        let place = |s: &Session| s.occurrence_placement(&[b]).unwrap().world;
        let put = place(&s);
        let stands = |s: &Session, by: f64, what: &str| {
            let apart = |k: usize, i: usize| (place(s)[k][i] - put[k][i] - if (k, i) == (3, 2) { by } else { 0.0 }).abs();
            assert!((0..4).all(|k| (0..4).all(|i| apart(k, i) < 1e-9)), "later {later}, {what}: {:?}", place(s));
        };
        let first = steps(&s)[0];
        if later {
            // An entry made after that moves it on from there, and keeps its own move.
            run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 0, 5], "capture": false}));
            run(&mut s, "component.capture_position", json!({}));
        }
        let up = if later { 5.0 } else { 0.0 };
        stands(&s, up, "placed");
        run(&mut s, "timeline.delete", json!({"feature": first}));
        stands(&s, up, "the entry deleted");
        stands(&reopened(&s), up, "opened again");
        run(&mut s, "edit.undo", json!({}));
        stands(&s, up, "undone");
    }
}

/// Captured, driven on without a capture, then moved in Assemble mode: the step takes in both.
#[test]
fn an_assemble_mode_move_takes_in_an_uncaptured_one_after_a_capture() {
    let mut s = slotted_boxes_on_a_hinge(true);
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    drive(&mut s, 120.0);
    run(&mut s, "assemble.begin", json!({}));
    drive(&mut s, 150.0);
    run(&mut s, "assemble.finish", json!({}));
    assert_at(&mut s, 150.0);
    run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
    assert_at(&mut s, 150.0);
}

/// Capture Position given the joints keeps the earlier cuts as the one without parameters does.
#[test]
fn capture_position_of_a_given_joint_brings_earlier_cuts_back() {
    let mut s = slotted_boxes_on_a_hinge(true);
    drive(&mut s, 90.0);
    let hinge = s.doc.assembly.joints[0].id;
    let values = s.doc.assembly.joints[0].values.clone();
    run(&mut s, "component.capture_position", json!({"joints": [{"joint": hinge, "values": values}]}));
    assert_at(&mut s, 90.0);
    assert_at(&mut reopened(&s), 90.0);
}

/// The same with a move of the part given beside the joint, which moves it by nothing.
#[test]
fn capture_position_of_a_given_joint_and_move_brings_earlier_cuts_back() {
    for on_the_pin in [true, false] {
        let mut s = slotted_boxes_on_a_hinge(on_the_pin);
        drive(&mut s, 90.0);
        let hinge = s.doc.assembly.joints[0].id;
        let values = s.doc.assembly.joints[0].values.clone();
        let b = s.doc.occurrences.iter().find(|o| o.name == "B:1").unwrap().id;
        let given = json!({"joints": [{"joint": hinge, "values": values}], "moves": [{"occurrence": b, "translate": [0, 0, 0]}]});
        run(&mut s, "component.capture_position", given);
        assert_at(&mut s, 90.0);
        assert_at(&mut reopened(&s), 90.0);
        run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
        assert_at(&mut s, 90.0);
    }
}

/// A drive kept without a timeline entry together with a move that the joints put back: the entry
/// before has the part where the drive alone puts it.
#[test]
fn a_move_the_joints_put_back_is_not_kept_with_a_drive() {
    let kept = |moved: bool| {
        let mut s = slotted_boxes_on_a_hinge(true);
        drive(&mut s, 90.0);
        run(&mut s, "component.capture_position", json!({}));
        drive(&mut s, 120.0);
        if moved {
            run(&mut s, "occurrence.move", json!({"occurrence": "B:1", "translate": [30, 5, 0], "capture": false}));
        }
        let out = run(&mut s, "component.capture_position", json!({"timeline": false}));
        assert_eq!(out.get("reverted").is_some(), moved, "{out}");
        let b = s.doc.occurrences.iter().find(|o| o.name == "B:1").unwrap();
        (b.base_transform.unwrap(), *s.doc.placed_by_joints(b.id).unwrap(), s)
    };
    let (start, by, _) = kept(false);
    let (moved_start, moved_by, mut s) = kept(true);
    for (a, b) in [(start, moved_start), (by, moved_by)] {
        assert!(a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-9), "{b:?} for {a:?}");
    }
    run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
    assert_at(&mut s, 120.0);
    assert_at(&mut reopened(&s), 120.0);
}

/// A captured move that follows a measured dimension is part of where a later capture's places are
/// measured from: B stays where the joint had it when that goes, and goes on from there.
#[test]
fn a_part_moved_by_a_driven_dimension_stays_when_its_joint_goes() {
    let mut s = slotted_boxes_on_a_hinge(false);
    run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 50], [10, 50]], "ids": ["l"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l"], "driven": true, "name": "run"}));
    run(&mut s, "sketch.finish", json!({}));
    let b = s.doc.occurrences.iter().find(|o| o.name == "B:1").unwrap().id;
    run(&mut s, "component.capture_position", json!({"moves": [{"occurrence": b, "translate": ["0", "0", "run"]}]}));
    run(
        &mut s,
        "joint.as_built",
        json!({"type": "revolute", "name": "Hinge", "a": "A:1", "b": "B:1", "at": {"occurrence": "A:1", "point": [25, 10, 4], "z": [0, 0, 1]}}),
    );
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    let up = |s: &Session| s.doc.occurrences.iter().find(|o| o.id == b).unwrap().transform[3][2];
    assert!((up(&s) - 10.0).abs() < 1e-9, "moved by the dimension: {}", up(&s));
    run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
    for (s, what) in [(&mut reopened(&s), "opened again"), (&mut s, "at once")] {
        assert!((up(s) - 10.0).abs() < 1e-9, "{what}: {}", up(s));
        assert_at(s, 90.0);
    }
    // Moved on by hand, its place is measured again.
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 0, 5], "capture": false}));
    run(&mut s, "component.capture_position", json!({}));
    for (s, what) in [(&mut reopened(&s), "moved on, opened again"), (&mut s, "moved on")] {
        assert!((up(s) - 15.0).abs() < 1e-9, "{what}: {}", up(s));
        assert_at(s, 90.0);
    }
}

/// What a step keeps is checked when it is edited or opened, so a design can always be saved.
#[test]
fn a_capture_with_bad_places_is_refused() {
    let mut s = slotted_boxes_on_a_hinge(true);
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    let step = steps(&s)[0];
    run(&mut s, "timeline.suppress", json!({"feature": step, "suppressed": true}));
    let b = s.doc.occurrences.iter().find(|o| o.name == "B:1").unwrap().id;
    let by = |scale: f64| json!([[scale, 0, 0, 0], [0, scale, 0, 0], [0, 0, scale, 0], [0, 0, 0, 1]]);
    let twice = json!([{"occurrence": b, "by": by(1.0)}, {"occurrence": b, "by": by(1.0)}]);
    for (placed, why) in [(json!([{"occurrence": b, "by": by(2.0)}]), "invalid captured placement"), (twice.clone(), "two captured placements")] {
        let before = s.doc.clone();
        let e = s.execute("timeline.edit", &json!({"feature": step, "set": {"placed": placed}})).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
        assert_eq!(*s.doc, *before);
    }
    let mut doc = (*s.doc).clone();
    if let solidcraft_doc::FeatureKind::CapturePosition { placed, .. } = &mut doc.feature_mut(step).unwrap().kind {
        placed.push(placed[0].clone());
    }
    let e = solidcraft_doc::Document::from_json(&doc.to_json()).unwrap_err().to_string();
    assert!(e.contains("two captured placements"), "{e}");
}

/// B turned by its joint and then moved by hand, both not captured yet.
#[test]
fn capture_position_of_a_driven_and_moved_part_brings_earlier_cuts_back() {
    let mut s = slotted_boxes_on_a_hinge(true);
    drive(&mut s, 90.0);
    run(&mut s, "occurrence.move", json!({"occurrence": "B:1", "translate": [0, 0, 7], "capture": false}));
    run(&mut s, "component.capture_position", json!({}));
    assert_at(&mut s, 90.0);
    assert_at(&mut reopened(&s), 90.0);
}

/// A design saved before the parts' timeline starts were kept has only the joint's: its next move
/// in Assemble mode brings the slot back.
#[test]
fn a_joint_captured_by_an_older_version_brings_earlier_cuts_back_when_moved() {
    let mut s = slotted_boxes_on_a_hinge(true);
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    let mut doc = (*s.doc).clone();
    for o in &mut doc.occurrences {
        o.base_transform = None;
    }
    for f in &mut doc.features {
        if let solidcraft_doc::FeatureKind::CapturePosition { placed, .. } = &mut f.kind {
            placed.clear();
        }
    }
    let mut old = Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
    assert!((volume_of_b(&mut old) - 8000.0).abs() < 1e-6, "as the older version left it");
    run(&mut old, "assemble.begin", json!({}));
    drive(&mut old, 120.0);
    run(&mut old, "assemble.finish", json!({}));
    assert_at(&mut old, 120.0);
}

/// Undo of a joint drag in Assemble mode takes the drag and its step back at once, and Redo makes
/// them again.
#[test]
fn undo_takes_back_an_assemble_mode_joint_drag_and_its_step() {
    let mut s = slotted_boxes_on_a_hinge(true);
    run(&mut s, "assemble.begin", json!({}));
    quarter_turn(&mut s);
    run(&mut s, "assemble.finish", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(captures(&s), 0);
    assert_at(&mut s, 0.0);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(captures(&s), 1);
    assert_at(&mut s, 90.0);
}

/// A joint that follows another through a motion link is captured with it: nothing is left to
/// capture after a drive in Assemble mode.
#[test]
fn a_linked_joint_is_captured_with_the_one_it_follows() {
    let mut s = crate::session();
    for (name, y) in [("Base", 0), ("Left", 30), ("Right", 60)] {
        part(&mut s, name, [0.0, f64::from(y), 0.0]);
    }
    for (name, b, y) in [("Drives", "Left:1", 30), ("Follows", "Right:1", 60)] {
        run(
            &mut s,
            "joint.as_built",
            json!({"type": "slider", "name": name, "a": "Base:1", "b": b, "at": {"occurrence": "Base:1", "point": [0, y, 0], "z": [1, 0, 0]}}),
        );
    }
    run(&mut s, "joint.motion_link", json!({"a": "Drives", "b": "Follows", "ratio": 1}));
    run(&mut s, "joint.drive", json!({"joint": "Drives", "value": 5}));
    run(&mut s, "component.capture_position", json!({}));
    assert!(!s.has_uncaptured_positions());
    run(&mut s, "assemble.begin", json!({}));
    run(&mut s, "joint.drive", json!({"joint": "Drives", "value": 12}));
    run(&mut s, "assemble.finish", json!({}));
    assert!(!s.has_uncaptured_positions(), "the follower is captured too");
    let x = |s: &Session, name: &str| s.doc.occurrences.iter().find(|o| o.name == name).unwrap().transform[3][0];
    assert!((x(&s, "Left:1") - 12.0).abs() < 1e-6 && (x(&s, "Right:1") - 12.0).abs() < 1e-6);
}

/// [`slotted_boxes_on_a_hinge`] with B turned and captured, then a box C beside it, one slot across
/// both (750 mm³ of C's 8,000), and C hinged to B on a pin that C got after the slot.
fn a_part_joined_after_a_capture() -> Session {
    a_part_joined_after_a_drive(true)
}

fn a_part_joined_after_a_drive(captured: bool) -> Session {
    let mut s = slotted_boxes_on_a_hinge(false);
    drive(&mut s, 90.0);
    if captured {
        run(&mut s, "component.capture_position", json!({}));
    }
    for (command, params) in [
        ("component.create", json!({"name": "C", "parent": "root", "activate": true})),
        ("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [40, 15, 0], "body_name": "CubeC"})),
        ("sketch.create", json!({"plane": {"x_dir": [1, 0, 0], "y_dir": [0, 1, 0], "origin": [0, 0, 20]}, "name": "SecondCut"})),
        ("sketch.rectangle.two_point", json!({"p0": [25, 20], "p1": [55, 30]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "SecondCut", "distance": 5, "direction": "negative", "operation": "cut", "targets": ["CubeB", "CubeC"]})),
        ("solid.cylinder", json!({"base": [37.5, 25, 0], "radius": 2, "height": 4, "axis": [0, 0, 1], "body_name": "PinC", "operation": "new"})),
        ("component.activate", json!({"component": "root"})),
        (
            "joint.as_built",
            json!({"type": "revolute", "name": "Second", "a": "B:1", "b": "C:1", "at": {"occurrence": "C:1", "circle": [37.5, 25, 4]}}),
        ),
    ] {
        run(&mut s, command, params);
    }
    s
}

fn assert_c_has_its_slot(s: &mut Session, when: &str) {
    let volume = run(s, "inspect.measure", json!({"bodies": ["CubeC"]}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 7250.0).abs() < 1e-6, "{when}: {volume}");
}

/// A part joined to one that a capture had moved already starts where it was made, not where that
/// joint would have had it before.
#[test]
fn a_part_joined_after_a_capture_keeps_its_cut() {
    let c_start = |s: &Session| s.doc.occurrences.iter().find(|o| o.name == "C:1").unwrap().base_transform;
    let mut s = a_part_joined_after_a_capture();
    assert_c_has_its_slot(&mut s, "as built");
    run(&mut s, "component.capture_position", json!({}));
    assert_eq!(c_start(&s), None, "nothing moved C");
    assert_c_has_its_slot(&mut s, "captured with nothing moved");
    assert_c_has_its_slot(&mut reopened(&s), "opened again");
    // Its own joint, and the one it is carried along by, in Assemble mode; the second capture above
    // holds both joints, so it must not be taken for one of an older version.
    for joint in ["Second", "Hinge"] {
        for captured in [true, false] {
            let mut s = a_part_joined_after_a_capture();
            if captured {
                run(&mut s, "component.capture_position", json!({}));
            }
            run(&mut s, "assemble.begin", json!({}));
            run(&mut s, "joint.drive", json!({"joint": joint, "value": 100}));
            run(&mut s, "assemble.finish", json!({}));
            assert_c_has_its_slot(&mut s, joint);
            assert_c_has_its_slot(&mut reopened(&s), joint);
        }
    }
}

/// A grounded part and two others, each on a slider of its own along x: `First` and `Other`.
fn two_sliders() -> Session {
    let mut s = crate::session();
    for (name, y) in [("Base", 0), ("Left", 30), ("Right", 60)] {
        part(&mut s, name, [0.0, f64::from(y), 0.0]);
    }
    for (name, b, y) in [("First", "Left:1", 30), ("Other", "Right:1", 60)] {
        run(
            &mut s,
            "joint.as_built",
            json!({"type": "slider", "name": name, "a": "Base:1", "b": b, "at": {"occurrence": "Base:1", "point": [0, y, 0], "z": [1, 0, 0]}}),
        );
    }
    s
}

/// Capture Position given one joint records only what that joint moved: the next one records the
/// other's move, once.
#[test]
fn capture_position_of_a_given_joint_leaves_the_others_moves_for_the_next() {
    let x = |s: &Session, name: &str| s.doc.occurrences.iter().find(|o| o.name == name).unwrap().transform[3][0];
    let mut s = two_sliders();
    for joint in ["First", "Other"] {
        run(&mut s, "joint.drive", json!({"joint": joint, "value": 5}));
    }
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "joint.drive", json!({"joint": "Other", "value": 12}));
    let first = s.doc.assembly.joints[0].clone();
    run(&mut s, "component.capture_position", json!({"joints": [{"joint": first.id, "values": first.values}]}));
    run(&mut s, "component.capture_position", json!({}));
    assert!((x(&s, "Left:1") - 5.0).abs() < 1e-6 && (x(&s, "Right:1") - 12.0).abs() < 1e-6);
    run(&mut s, "joint.delete", json!({"joint": "Other"}));
    assert!((x(&s, "Left:1") - 5.0).abs() < 1e-6 && (x(&s, "Right:1") - 12.0).abs() < 1e-6, "{}", x(&s, "Right:1"));
}

/// Capture Position given a joint's value moves the part there and keeps its earlier cuts.
#[test]
fn capture_position_of_a_joint_at_another_value_keeps_earlier_cuts() {
    let mut s = slotted_boxes_on_a_hinge(true);
    let hinge = s.doc.assembly.joints[0].id;
    run(&mut s, "component.capture_position", json!({"joints": [{"joint": hinge, "values": [std::f64::consts::FRAC_PI_2]}]}));
    assert_at(&mut s, 90.0);
    assert_at(&mut reopened(&s), 90.0);
}

/// A part joined to one that a drive had moved, before any capture, did not move with it: Capture
/// Position, also of the given joint, and a drag of some other part in Assemble mode leave it be.
#[test]
fn a_part_joined_after_an_uncaptured_drive_keeps_its_cut() {
    for how in ["capture", "given joint", "another part in Assemble mode"] {
        let mut s = a_part_joined_after_a_drive(false);
        assert_c_has_its_slot(&mut s, "as built");
        match how {
            "capture" => {
                run(&mut s, "component.capture_position", json!({}));
            }
            "given joint" => {
                let hinge = s.doc.assembly.joints[0].clone();
                run(&mut s, "component.capture_position", json!({"joints": [{"joint": hinge.id, "values": hinge.values}]}));
            }
            _ => {
                part(&mut s, "D", [0.0, 60.0, 0.0]);
                run(
                    &mut s,
                    "joint.as_built",
                    json!({"type": "slider", "name": "Apart", "a": "A:1", "b": "D:1", "at": {"occurrence": "A:1", "point": [0, 0, 0], "z": [1, 0, 0]}}),
                );
                run(&mut s, "assemble.begin", json!({}));
                run(&mut s, "joint.drive", json!({"joint": "Apart", "value": 5}));
                run(&mut s, "assemble.finish", json!({}));
            }
        }
        assert_c_has_its_slot(&mut s, how);
        assert_c_has_its_slot(&mut reopened(&s), how);
        assert_eq!(s.doc.occurrences.iter().find(|o| o.name == "C:1").unwrap().base_transform, None, "{how}: nothing moved C");
        assert!(s.doc.occurrences.iter().find(|o| o.name == "B:1").unwrap().base_transform.is_some(), "{how}: the drive moved B");
    }
}

/// A drive that was not captured stays when its joint is deleted or suppressed after an earlier
/// capture, as it does without one.
#[test]
fn an_uncaptured_drive_stays_when_its_joint_goes() {
    for on_the_pin in [true, false] {
        for (command, params) in [
            ("joint.delete", json!({"joint": "Hinge"})),
            ("joint.edit", json!({"joint": "Hinge", "suppressed": true})),
            ("selection.delete", json!({})),
        ] {
            let mut s = slotted_boxes_on_a_hinge(on_the_pin);
            drive(&mut s, 90.0);
            run(&mut s, "component.capture_position", json!({}));
            drive(&mut s, 120.0);
            let params = if command == "selection.delete" { json!({"joints": [s.doc.assembly.joints[0].id]}) } else { params };
            run(&mut s, command, params);
            assert_at(&mut s, 120.0);
            assert_at(&mut reopened(&s), 120.0);
            run(&mut s, "edit.undo", json!({}));
            assert_at(&mut s, 120.0);
            assert_eq!((s.doc.assembly.joints.len(), captures(&s)), (1, 1), "one Undo takes it all back");
        }
    }
}

/// The same where the session's history moved between the drive and the joint's end without the model
/// being evaluated again: an item hidden and shown, a colour, an unchanged checkpoint.
#[test]
fn an_uncaptured_drive_stays_when_its_joint_goes_after_a_step_that_changed_no_part() {
    type Between = fn(&mut Session);
    let betweens: [(&str, Between); 4] = [
        ("a hide undone", |s| {
            run(s, "browser.visibility", json!({"items": ["CubeA"], "visible": false}));
            run(s, "edit.undo", json!({}));
        }),
        ("a colour undone", |s| {
            run(s, "appearance.assign", json!({"bodies": ["CubeA"], "name": "Red", "color": [255, 0, 0]}));
            run(s, "edit.undo", json!({}));
        }),
        ("Assemble mode cancelled", |s| {
            run(s, "assemble.begin", json!({}));
            run(s, "browser.visibility", json!({"items": ["CubeA"], "visible": false}));
            run(s, "assemble.cancel", json!({}));
        }),
        ("an unchanged checkpoint restored", |s| {
            let checkpoint = s.checkpoint();
            s.restore_checkpoint(checkpoint).unwrap();
        }),
    ];
    for (what, between) in betweens {
        let mut s = slotted_boxes_on_a_hinge(true);
        drive(&mut s, 90.0);
        run(&mut s, "component.capture_position", json!({}));
        drive(&mut s, 120.0);
        between(&mut s);
        assert!((s.doc.assembly.joints[0].values[0].to_degrees() - 120.0).abs() < 1e-6, "{what}");
        run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
        assert_at(&mut s, 120.0);
        assert_at(&mut reopened(&s), 120.0);
    }
    // Undo of the joint itself is no end of it: nothing is kept for the design before.
    let mut s = slotted_boxes_on_a_hinge(true);
    run(&mut s, "browser.visibility", json!({"items": ["CubeA"], "visible": false}));
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(captures(&s), 0);
    assert_at(&mut s, 0.0);
}

/// [`slotted_boxes_on_a_hinge`] with B turning on a post instead, which is fixed to A and has no part
/// in the slot.
fn slotted_boxes_hinged_on_a_post() -> Session {
    let mut s = slotted_boxes_on_a_hinge(false);
    run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
    part(&mut s, "Post", [0.0, 60.0, 0.0]);
    for (kind, name, a, b, at) in [("revolute", "Hinge", "Post:1", "B:1", [25, 10, 4]), ("rigid", "Hold", "A:1", "Post:1", [0, 0, 0])] {
        run(&mut s, "joint.as_built", json!({"type": kind, "name": name, "a": a, "b": b, "at": {"occurrence": a, "point": at, "z": [0, 0, 1]}}));
    }
    s
}

/// The same where the joint goes with the other part it is on.
#[test]
fn an_uncaptured_drive_stays_when_the_part_its_joint_is_on_goes() {
    for command in ["component.delete", "selection.delete"] {
        let mut s = slotted_boxes_hinged_on_a_post();
        drive(&mut s, 90.0);
        run(&mut s, "component.capture_position", json!({}));
        drive(&mut s, 120.0);
        let params = if command == "component.delete" { json!({"component": "Post"}) } else { json!({"components": ["Post"]}) };
        run(&mut s, command, params);
        assert_at(&mut s, 120.0);
        assert_at(&mut reopened(&s), 120.0);
    }
}

/// A mirrored part follows the part it mirrors: it gets no timeline start or move of its own.
#[test]
fn a_joint_drive_in_assemble_mode_records_no_move_of_a_mirrored_part() {
    let mut s = two_sliders();
    run(&mut s, "component.mirror", json!({"components": ["Left:1"], "plane": "YZ"}));
    let mirrored = s.doc.assembly.mirrors[0].occurrence;
    let at = |s: &Session| s.doc.occurrences.iter().find(|o| o.id == mirrored).unwrap().clone();
    let before = at(&s).transform[3][0];
    run(&mut s, "assemble.begin", json!({}));
    run(&mut s, "joint.drive", json!({"joint": "First", "value": 10}));
    run(&mut s, "assemble.finish", json!({}));
    assert!((at(&s).transform[3][0] - before).abs() > 9.0, "the mirrored part follows");
    assert_eq!(at(&s).base_transform, None);
    assert_eq!(captures(&s), 1);
}

/// The part's start is known only while the joints that a drive moved it by are there: once B stands
/// free, a cut made across it is not moved by a later capture of something else.
#[test]
fn a_drive_whose_joint_went_is_not_captured_later() {
    for (command, params) in [
        ("joint.delete", json!({"joint": "Hinge"})),
        ("joint.edit", json!({"joint": "Hinge", "suppressed": true})),
        ("joint.edit", json!({"joint": "Hinge", "offset": 0, "flip": false})),
    ] {
        for assembling in [true, false] {
            let mut s = slotted_boxes_on_a_hinge(false);
            drive(&mut s, 90.0);
            run(&mut s, command, params.clone());
            for (command, params) in [
                ("component.activate", json!({"component": "A"})),
                ("sketch.create", json!({"plane": {"x_dir": [1, 0, 0], "y_dir": [0, 1, 0], "origin": [0, 0, 20]}, "name": "LaterCut"})),
                ("sketch.rectangle.two_point", json!({"p0": [10, 27], "p1": [40, 31]})),
                ("sketch.finish", json!({})),
                ("solid.extrude", json!({"sketch": "LaterCut", "distance": 5, "direction": "negative", "operation": "cut", "targets": ["CubeB"]})),
                ("component.activate", json!({"component": "root"})),
            ] {
                run(&mut s, command, params);
            }
            let cut = volume_of_b(&mut s);
            part(&mut s, "D", [0.0, 60.0, 0.0]);
            run(
                &mut s,
                "joint.as_built",
                json!({"type": "slider", "name": "Apart", "a": "A:1", "b": "D:1", "at": {"occurrence": "A:1", "point": [0, 0, 0], "z": [1, 0, 0]}}),
            );
            if assembling {
                run(&mut s, "assemble.begin", json!({}));
            }
            run(&mut s, "joint.drive", json!({"joint": "Apart", "value": 5}));
            run(&mut s, if assembling { "assemble.finish" } else { "component.capture_position" }, json!({}));
            let b = s.doc.occurrences.iter().find(|o| o.name == "B:1").unwrap().base_transform;
            assert_eq!(b, None, "{command} {params}, assembling {assembling}");
            assert!((volume_of_b(&mut s) - cut).abs() < 1e-6, "{command}: {} for {cut}", volume_of_b(&mut s));
        }
    }
}

/// A drive after a capture, whose step is then deleted, leaves no start behind (#43507).
#[test]
fn a_drive_whose_step_was_deleted_is_not_captured_later() {
    for (first, second) in [(30.0, 90.0), (90.0, 0.0)] {
        let mut s = slotted_boxes_on_a_hinge(true);
        drive(&mut s, first);
        run(&mut s, "component.capture_position", json!({}));
        drive(&mut s, second);
        let step = steps(&s)[0];
        run(&mut s, "timeline.delete", json!({"feature": step}));
        assert_at(&mut s, 0.0);
        run(&mut s, "component.capture_position", json!({}));
        assert_at(&mut s, 0.0);
        assert_at(&mut reopened(&s), 0.0);
        drive(&mut s, 90.0);
        run(&mut s, "component.capture_position", json!({}));
        assert_at(&mut s, 90.0);
    }
}

/// Limits that turn the joint back after a drive turn the part with it: it has not moved.
#[test]
fn a_drive_undone_by_limits_is_not_captured() {
    let mut s = slotted_boxes_on_a_hinge(true);
    drive(&mut s, 90.0);
    run(&mut s, "joint.limits", json!({"joint": "Hinge", "min": -10, "max": 0}));
    run(&mut s, "component.capture_position", json!({}));
    assert_at(&mut s, 0.0);
}

/// Two placements of one chain deleted together record an uncaptured drive once.
#[test]
fn two_placements_deleted_together_record_a_drive_once() {
    let mut s = slotted_boxes_hinged_on_a_post();
    let first = s.doc.occurrences.iter().find(|o| o.name == "Post:1").unwrap().clone();
    let copy = |s: &mut Session, y: i32| {
        run(s, "occurrence.copy", json!({"component": first.component, "translate": [0, y, 0]}))["occurrence"].as_u64().unwrap()
    };
    let (second, _third) = (copy(&mut s, 30), copy(&mut s, 60));
    run(
        &mut s,
        "joint.as_built",
        json!({"type": "rigid", "name": "Rides", "a": "B:1", "b": second, "at": {"occurrence": "B:1", "point": [40, 10, 0], "z": [0, 0, 1]}}),
    );
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    assert_at(&mut s, 90.0);
    drive(&mut s, 120.0);
    run(&mut s, "selection.delete", json!({"occurrences": [first.id, second]}));
    assert_at(&mut s, 120.0);
    assert_at(&mut reopened(&s), 120.0);
}

/// A step made while a part was active stays when that part is deleted, for the parts that stay.
#[test]
fn deleting_the_part_that_was_active_at_a_capture_keeps_the_others_placed() {
    for (assembling, driven_on) in [(false, false), (false, true), (true, false)] {
        let mut s = slotted_boxes_hinged_on_a_post();
        run(&mut s, "component.activate", json!({"component": "Post"}));
        if assembling {
            run(&mut s, "assemble.begin", json!({}));
        }
        drive(&mut s, 90.0);
        run(&mut s, if assembling { "assemble.finish" } else { "component.capture_position" }, json!({}));
        assert_at(&mut s, 90.0);
        if driven_on {
            drive(&mut s, 120.0);
        }
        run(&mut s, "component.delete", json!({"component": "Post"}));
        let at = if driven_on { 120.0 } else { 90.0 };
        assert_at(&mut s, at);
        assert_at(&mut reopened(&s), at);
    }
}

/// Cancel of Assemble mode goes back to a drive made before it and not captured.
#[test]
fn cancel_of_assemble_mode_keeps_an_uncaptured_drive_from_before() {
    let mut s = slotted_boxes_on_a_hinge(true);
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    drive(&mut s, 120.0);
    run(&mut s, "assemble.begin", json!({}));
    drive(&mut s, 150.0);
    run(&mut s, "assemble.cancel", json!({}));
    assert_at(&mut s, 120.0);
    assert!((s.doc.assembly.joints[0].values[0].to_degrees() - 120.0).abs() < 1e-6);
}

/// A joint and the first of its steps deleted together leave the part where it started.
#[test]
fn a_joint_deleted_with_its_step_records_nothing_on_top_of_it() {
    let mut s = slotted_boxes_on_a_hinge(false);
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    part(&mut s, "D", [0.0, 60.0, 0.0]);
    drive(&mut s, 120.0);
    let (joint, step) = (s.doc.assembly.joints[0].id, steps(&s)[0]);
    run(&mut s, "selection.delete", json!({"joints": [joint], "items": [{"type": "feature", "id": step}]}));
    assert_eq!(captures(&s), 0);
    assert_at(&mut s, 0.0);
}

/// What a joint carried its part on by since the capture, without a drive, stays too when the joint
/// goes: here its captured value follows a parameter. Cuts made since the capture stay as they are.
#[test]
fn a_part_its_joint_carried_on_stays_when_the_joint_goes() {
    for on_the_pin in [true, false] {
        for (command, params) in [("joint.delete", json!({"joint": "Hinge"})), ("joint.edit", json!({"joint": "Hinge", "suppressed": true}))] {
            for driven_on in [false, true] {
                let mut s = slotted_boxes_on_a_hinge(on_the_pin);
                run(&mut s, "parameters.add", json!({"name": "ang", "expression": "90 deg"}));
                let hinge = s.doc.assembly.joints[0].id;
                run(&mut s, "component.capture_position", json!({"joints": [{"joint": hinge, "values": [0], "exprs": ["ang"]}]}));
                assert_at(&mut s, 90.0);
                run(&mut s, "parameters.change", json!({"name": "ang", "expression": "60 deg"}));
                assert_at(&mut s, 60.0);
                for (command, params) in [
                    ("component.activate", json!({"component": "A"})),
                    ("sketch.create", json!({"plane": {"x_dir": [1, 0, 0], "y_dir": [0, 1, 0], "origin": [0, 0, 5]}, "name": "LaterCut"})),
                    ("sketch.rectangle.two_point", json!({"p0": [25, 20], "p1": [35, 28]})),
                    ("sketch.finish", json!({})),
                    (
                        "solid.extrude",
                        json!({"sketch": "LaterCut", "distance": 5, "direction": "negative", "operation": "cut", "targets": ["CubeB"]}),
                    ),
                    ("component.activate", json!({"component": "root"})),
                ] {
                    run(&mut s, command, params);
                }
                if driven_on {
                    drive(&mut s, 100.0);
                }
                let shape = |s: &mut Session| {
                    let m = run(s, "inspect.measure", json!({"bodies": ["CubeB"]}));
                    let at = |key: &str, k: usize| m["bodies"][0]["bbox"][key][k].as_f64().unwrap();
                    [m["bodies"][0]["volume_mm3"].as_f64().unwrap(), at("min", 0), at("min", 1), at("max", 0), at("max", 1)]
                };
                // Driven on without a capture, the cuts are only right again once the move is recorded.
                let volume = 7250.0 - 400.0;
                let before = shape(&mut s);
                if !driven_on {
                    assert!((before[0] - volume).abs() < 1e-6, "{before:?}");
                }
                run(&mut s, command, params.clone());
                for (when, after) in [("at once", shape(&mut s)), ("opened again", shape(&mut reopened(&s)))] {
                    let same = after[1..].iter().zip(&before[1..]).all(|(a, b)| (a - b).abs() < 1e-6) && (after[0] - volume).abs() < 1e-6;
                    assert!(same, "{command}, pin {on_the_pin}, driven on {driven_on}, {when}: {after:?} for {before:?}");
                }
            }
        }
    }
}

/// The same for a joint made after the part got its start by another one: its drive is not a move
/// that the capture sees, but the part stays where it was driven to.
#[test]
fn a_part_driven_by_a_second_joint_stays_when_that_goes() {
    let mut s = slotted_boxes_on_a_hinge(false);
    part(&mut s, "D", [0.0, 60.0, 0.0]);
    run(
        &mut s,
        "joint.as_built",
        json!({"type": "slider", "name": "Apart", "a": "A:1", "b": "D:1", "at": {"occurrence": "A:1", "point": [0, 0, 0], "z": [1, 0, 0]}}),
    );
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
    run(
        &mut s,
        "joint.as_built",
        json!({"type": "revolute", "name": "Again", "a": "A:1", "b": "B:1", "at": {"occurrence": "A:1", "point": [25, 10, 4], "z": [0, 0, 1]}}),
    );
    run(&mut s, "joint.drive", json!({"joint": "Again", "value": 30}));
    run(&mut s, "component.capture_position", json!({}));
    // A joint made as built at a fixed point holds the part from the start of the timeline, so the slot
    // misses it while that joint is there.
    let place = |s: &Session| s.doc.occurrences.iter().find(|o| o.name == "B:1").unwrap().transform;
    let driven = place(&s);
    run(&mut s, "joint.delete", json!({"joint": "Again"}));
    assert!(!solidcraft_doc::joints::placement_moved(&driven, &place(&s)), "{driven:?} {:?}", place(&s));
    assert_at(&mut s, 120.0);
    assert_at(&mut reopened(&s), 120.0);
}

/// A slot cut after B was moved by hand, and before a hinge whose captured angle follows a
/// parameter: it stays in B when that angle changes and when the hinge goes.
#[test]
fn a_cut_after_an_older_move_stays_when_a_parameter_turned_the_joint() {
    let mut s = crate::session();
    part(&mut s, "A", [0.0, 0.0, 0.0]);
    run(&mut s, "component.create", json!({"name": "B", "parent": "root", "activate": true}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [22, 0, 0], "body_name": "CubeB"}));
    for (command, params) in [
        ("component.activate", json!({"component": "root"})),
        ("occurrence.move", json!({"occurrence": "B:1", "translate": [8, 0, 0], "capture": false})),
        ("component.capture_position", json!({})),
        ("component.activate", json!({"component": "A"})),
        ("sketch.create", json!({"plane": {"x_dir": [1, 0, 0], "y_dir": [0, 1, 0], "origin": [0, 0, 20]}, "name": "CutSketch"})),
        ("sketch.rectangle.two_point", json!({"p0": [25, 5], "p1": [45, 15]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "CutSketch", "distance": 5, "direction": "negative", "operation": "cut", "targets": ["CubeB"]})),
        ("component.activate", json!({"component": "root"})),
        ("parameters.add", json!({"name": "ang", "expression": "0 deg"})),
        (
            "joint.as_built",
            json!({"type": "revolute", "name": "Hinge", "a": "A:1", "b": "B:1", "at": {"occurrence": "A:1", "point": [25, 10, 4], "z": [0, 0, 1]}}),
        ),
    ] {
        run(&mut s, command, params);
    }
    assert_at(&mut s, 0.0);
    let hinge = s.doc.assembly.joints[0].id;
    run(&mut s, "component.capture_position", json!({"joints": [{"joint": hinge, "values": [0], "exprs": ["ang"]}]}));
    run(&mut s, "parameters.change", json!({"name": "ang", "expression": "60 deg"}));
    assert_at(&mut s, 60.0);
    run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
    assert_at(&mut s, 60.0);
    assert_at(&mut reopened(&s), 60.0);
}

/// With the history rolled back before the capture, the joint is driven elsewhere and deleted: at
/// the end B stands at one of the two places the joint had it, not turned by both.
#[test]
fn a_joint_deleted_before_its_capture_turns_the_part_once() {
    let mut s = slotted_boxes_on_a_hinge(false);
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "timeline.step_back", json!({}));
    drive(&mut s, 30.0);
    run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
    run(&mut s, "timeline.roll_to_end", json!({}));
    assert_at(&mut s, 90.0);
    assert_at(&mut reopened(&s), 90.0);
}

/// B follows the parameter that moved it before the hinge was driven, also once the hinge is gone.
#[test]
fn a_part_moved_by_a_parameter_and_driven_still_follows_it() {
    let mut s = crate::session();
    part(&mut s, "A", [0.0, 0.0, 0.0]);
    part(&mut s, "B", [30.0, 0.0, 0.0]);
    let b = s.doc.occurrences[1].id;
    run(&mut s, "parameters.add", json!({"name": "len", "expression": "50 mm"}));
    run(&mut s, "component.capture_position", json!({"moves": [{"occurrence": b, "translate": [0, 0, "len"]}]}));
    run(
        &mut s,
        "joint.as_built",
        json!({"type": "revolute", "name": "Hinge", "a": "A:1", "b": "B:1", "at": {"occurrence": "A:1", "point": [25, 10, 4], "z": [0, 0, 1]}}),
    );
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    drive(&mut s, 120.0);
    let place = |s: &Session| s.doc.occurrences.iter().find(|o| o.id == b).unwrap().transform;
    let before = place(&s);
    run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
    assert!(!solidcraft_doc::joints::placement_moved(&before, &place(&s)), "{before:?} {:?}", place(&s));
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "70 mm"}));
    let mut wanted = before;
    wanted[3][2] += 20.0;
    for (when, now) in [("at once", place(&s)), ("opened again", place(&reopened(&s)))] {
        assert!(!solidcraft_doc::joints::placement_moved(&wanted, &now), "{when}: {wanted:?} {now:?}");
    }
}

/// The joint is suppressed by another configuration: B stays there, and is back on its joint in the first.
#[test]
fn a_part_stays_in_a_configuration_without_its_joint() {
    let mut s = slotted_boxes_on_a_hinge(true);
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "config.configure", json!({"joints": ["Hinge"]}));
    run(&mut s, "config.row", json!({"name": "Loose"}));
    run(&mut s, "config.row", json!({"name": "Loose", "values": {"suppress_joint:Hinge": "true"}}));
    for driven_on in [90.0, 120.0] {
        drive(&mut s, driven_on);
        run(&mut s, "config.activate", json!({"row": "Loose"}));
        assert!(s.doc.assembly.joints[0].suppressed);
        assert_at(&mut s, driven_on);
        assert_at(&mut reopened(&s), driven_on);
        run(&mut s, "config.activate", json!({"row": "Default"}));
        assert!(!s.doc.assembly.joints[0].suppressed);
        let turned = s.doc.assembly.joints[0].values[0].to_degrees();
        assert_at(&mut s, turned);
    }
}

/// The joint is on a copy that a pattern of components made, and the pattern is deleted.
#[test]
fn a_part_stays_when_the_pattern_whose_copy_holds_it_goes() {
    for command in ["timeline.delete", "timeline.suppress"] {
        let mut s = crate::session();
        part(&mut s, "A", [0.0, 0.0, 0.0]);
        part(&mut s, "B", [30.0, 0.0, 0.0]);
        part(&mut s, "Post", [0.0, 60.0, 0.0]);
        run(&mut s, "solid.pattern.rectangular", json!({"components": ["Post"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 40, "name": "Posts"}));
        let copy = s.doc.occurrences.iter().filter(|o| o.name.starts_with("Post")).nth(1).unwrap().id;
        run(
            &mut s,
            "joint.as_built",
            json!({"type": "revolute", "name": "Hinge", "a": copy, "b": "B:1", "at": {"occurrence": copy, "point": [25, 10, 4], "z": [0, 0, 1]}}),
        );
        drive(&mut s, 90.0);
        run(&mut s, "component.capture_position", json!({}));
        drive(&mut s, 120.0);
        let place = |s: &Session| s.doc.occurrences.iter().find(|o| o.name == "B:1").unwrap().transform;
        let before = place(&s);
        let params = if command == "timeline.delete" { json!({"feature": "Posts"}) } else { json!({"feature": "Posts", "suppressed": true}) };
        run(&mut s, command, params);
        for (when, now) in [("at once", place(&s)), ("opened again", place(&reopened(&s)))] {
            assert!(!solidcraft_doc::joints::placement_moved(&before, &now), "{command}, {when}: {before:?} {now:?}");
        }
    }
}

/// The pin that the hinge is on goes: the hinge has lost its face and holds nothing, and B stays.
#[test]
fn a_part_stays_when_the_face_its_joint_is_on_goes() {
    for driven_on in [90.0, 120.0] {
        for (command, params) in
            [("timeline.suppress", json!({"feature": "Pin", "suppressed": true})), ("timeline.delete", json!({"feature": "Pin"}))]
        {
            let mut s = slotted_boxes_on_a_hinge(true);
            let pin = s.doc.features.last().unwrap().id;
            drive(&mut s, 90.0);
            run(&mut s, "component.capture_position", json!({}));
            drive(&mut s, driven_on);
            let mut params = params.clone();
            params["feature"] = json!(pin);
            run(&mut s, command, params);
            assert_at(&mut s, driven_on);
            assert_at(&mut reopened(&s), driven_on);
        }
    }
}

/// B is grounded where the hinge has it, and the hinge then deleted.
#[test]
fn a_grounded_part_stays_where_its_joint_had_it() {
    let mut s = slotted_boxes_on_a_hinge(true);
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    drive(&mut s, 120.0);
    run(&mut s, "occurrence.ground", json!({"occurrence": "B:1", "grounded": true}));
    assert_at(&mut s, 120.0);
    assert_at(&mut reopened(&s), 120.0);
    run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
    assert_at(&mut s, 120.0);
}

/// A captured angle that is changed by editing the step turns B there and leaves its slot, also where
/// the step had B where it was made.
#[test]
fn an_edited_capture_keeps_earlier_cuts() {
    for first in [0.0_f64, 30.0] {
        let mut s = slotted_boxes_on_a_hinge(true);
        let hinge = s.doc.assembly.joints[0].id;
        let at = |degrees: f64| json!({"joints": [{"joint": hinge, "values": [degrees.to_radians()]}]});
        run(&mut s, "component.capture_position", at(first));
        assert_at(&mut s, first);
        let step = steps(&s)[0];
        run(&mut s, "timeline.redefine", json!({"feature": step, "command": "component.capture_position", "params": at(90.0)}));
        assert_at(&mut s, 90.0);
        assert_at(&mut reopened(&s), 90.0);
        run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
        assert_at(&mut s, 90.0);
    }
}

/// A design of a version that kept no parts, driven outside Assemble mode and captured.
#[test]
fn a_capture_brings_back_the_cuts_an_older_version_lost() {
    let mut s = slotted_boxes_on_a_hinge(true);
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    let mut doc = (*s.doc).clone();
    for o in &mut doc.occurrences {
        o.base_transform = None;
    }
    for f in &mut doc.features {
        if let solidcraft_doc::FeatureKind::CapturePosition { placed, .. } = &mut f.kind {
            placed.clear();
        }
    }
    let mut old = Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
    drive(&mut old, 120.0);
    run(&mut old, "component.capture_position", json!({}));
    assert_at(&mut old, 120.0);
    run(&mut old, "joint.delete", json!({"joint": "Hinge"}));
    assert_at(&mut old, 120.0);
    assert_at(&mut reopened(&old), 120.0);
}

/// An independent copy of an assembly whose hinge turned a part after a cut: the copy's part has the
/// cut and the place, and keeps both without its hinge.
#[test]
fn a_copied_assembly_keeps_the_cuts_and_places_of_its_jointed_parts() {
    let mut s = crate::session();
    let kit = run(&mut s, "component.create", json!({"name": "Kit", "parent": "root", "activate": true}))["component"].clone();
    for (name, x) in [("A", 0), ("B", 30)] {
        run(&mut s, "component.create", json!({"name": name, "parent": kit, "activate": true}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [x, 0, 0], "body_name": format!("Cube{name}")}));
    }
    for (command, params) in [
        ("component.activate", json!({"component": "B"})),
        ("sketch.create", json!({"plane": {"x_dir": [1, 0, 0], "y_dir": [0, 1, 0], "origin": [0, 0, 20]}, "name": "CutSketch"})),
        ("sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [45, 15]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "CutSketch", "distance": 5, "direction": "negative", "operation": "cut", "targets": ["CubeB"]})),
        ("component.activate", json!({"component": kit})),
        (
            "joint.as_built",
            json!({"type": "revolute", "name": "Hinge", "a": "A:1", "b": "B:1", "at": {"occurrence": "A:1", "point": [25, 10, 4], "z": [0, 0, 1]}}),
        ),
        ("occurrence.ground", json!({"occurrence": "A:1", "grounded": true})),
    ] {
        run(&mut s, command, params);
    }
    drive(&mut s, 90.0);
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let shape = |s: &mut Session, body: &str| {
        let m = run(s, "inspect.measure", json!({"bodies": [body]}));
        let of = |k: &str, i: usize| m["bodies"][0]["bbox"][k][i].as_f64().unwrap();
        (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), [of("min", 0), of("min", 1), of("max", 0), of("max", 1)])
    };
    let original = shape(&mut s, "CubeB");
    assert!((original.0 - 7250.0).abs() < 1e-6, "{original:?}");
    let pasted = run(&mut s, "component.paste_new", json!({"component": kit}))["component"].as_u64().unwrap();
    let copy = s.doc.occurrences.iter().filter(|o| o.parent == pasted).nth(1).unwrap().clone();
    let body = s.model.state().bodies.iter().find(|b| b.component == copy.component).unwrap().name.clone();
    let check = |s: &mut Session, when: &str| {
        let (volume, at) = shape(s, &body);
        let same = at.iter().zip(original.1).all(|(a, b)| (a - b).abs() < 1e-6);
        assert!((volume - 7250.0).abs() < 1e-6 && same, "{when}: {volume} at {at:?} for {original:?}");
    };
    check(&mut s, "copied");
    check(&mut reopened(&s), "opened again");
    let hinge = s.doc.assembly.joints.iter().find(|j| j.b.occurrence == copy.id).expect("the copy has its hinge").id;
    run(&mut s, "joint.delete", json!({"joint": hinge}));
    check(&mut s, "without its hinge");
    check(&mut reopened(&s), "opened again without its hinge");
}

/// One Undo takes a joint drag in Assemble mode back with all it kept, and the design is as before.
#[test]
fn undo_of_a_captured_joint_drag_leaves_the_design_as_it_was() {
    let mut s = slotted_boxes_on_a_hinge(true);
    let before = s.doc.to_json();
    run(&mut s, "assemble.begin", json!({}));
    quarter_turn(&mut s);
    let kept = s.doc.features.iter().any(|f| matches!(&f.kind, solidcraft_doc::FeatureKind::CapturePosition { placed, .. } if placed.len() == 1));
    assert!(kept, "the step has B's place");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

/// A joint that goes moves nothing: every part stays where the joint left it, after a Capture
/// Position too (#43507).
mod joint_goes {
    use super::*;

    /// A component holding a 20 mm box at `corner`, in the component that is active: (component, occurrence).
    fn boxed(s: &mut Session, name: &str, parent: Value, corner: [f64; 3]) -> (u64, u64) {
        let c = run(s, "component.create", json!({"name": name, "parent": parent, "activate": true}));
        run(s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": corner, "body_name": name}));
        run(s, "component.activate", json!({"component": "root"}));
        (c["component"].as_u64().unwrap(), c["occurrence"].as_u64().unwrap())
    }

    /// Base, grounded, and beside it the assembly Kit of two boxes, Near and Far, with one slot cut from
    /// Base into Near before anything moves. `held`: Kit's parts are one rigid group, as an imported
    /// assembly's are. Kit's occurrence and Near's.
    fn base_and_kit(held: bool) -> (Session, u64, u64) {
        let mut s = crate::session();
        boxed(&mut s, "Base", json!("root"), [0.0, 0.0, 0.0]);
        let kit = run(&mut s, "component.create", json!({"name": "Kit", "parent": "root"}));
        let (component, occurrence) = (kit["component"].as_u64().unwrap(), kit["occurrence"].as_u64().unwrap());
        let (_, near) = boxed(&mut s, "Near", json!(component), [30.0, 0.0, 0.0]);
        let (_, far) = boxed(&mut s, "Far", json!(component), [60.0, 0.0, 0.0]);
        if held {
            let doc = std::sync::Arc::make_mut(&mut s.doc);
            let id = doc.allocate_id().unwrap();
            doc.assembly.rigid_groups.push(solidcraft_doc::joints::RigidGroup { id, name: "Kit".into(), component, members: vec![near, far] });
        }
        for (command, params) in [
            ("component.activate", json!({"component": "Base"})),
            ("sketch.create", json!({"plane": {"x_dir": [1, 0, 0], "y_dir": [0, 1, 0], "origin": [0, 0, 20]}, "name": "CutSketch"})),
            ("sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [45, 15]})),
            ("sketch.finish", json!({})),
            (
                "solid.extrude",
                json!({"sketch": "CutSketch", "distance": 5, "direction": "negative", "operation": "cut", "targets": ["Base", "Near"]}),
            ),
            ("component.activate", json!({"component": "root"})),
        ] {
            run(&mut s, command, params);
        }
        (s, occurrence, near)
    }

    /// A hinge at a fixed point of Base that holds `b`.
    fn hinge(s: &mut Session, b: Value) {
        let at = json!({"occurrence": "Base:1", "point": [25, 10, 4], "z": [0, 0, 1]});
        run(s, "joint.as_built", json!({"type": "revolute", "name": "Hinge", "a": "Base:1", "b": b, "at": at}));
    }

    fn drive(s: &mut Session, degrees: f64) {
        run(s, "joint.drive", json!({"joint": "Hinge", "value": degrees}));
    }

    /// Each occurrence's name and placement in its parent.
    fn places(s: &Session) -> Vec<(String, solidcraft_doc::Mat)> {
        s.doc.occurrences.iter().map(|o| (o.name.clone(), o.transform)).collect()
    }

    fn assert_stays(before: &[(String, solidcraft_doc::Mat)], s: &Session, what: &str) {
        let after = places(s);
        assert_eq!(before.len(), after.len(), "{what}");
        for ((name, was), (_, now)) in before.iter().zip(&after) {
            assert!(!solidcraft_doc::joints::placement_moved(was, now), "{what}: {name} was at {was:?} and is at {now:?}");
        }
    }

    /// The ways to take the hinge away, each on the design that `made` makes: nothing moves, the design
    /// opens again the same, and one Undo brings the hinge back.
    fn assert_the_hinge_goes_and_nothing_moves(what: &str, made: impl Fn() -> Session) {
        let mut failed = Vec::new();
        for way in ["joint.delete", "joint.edit", "selection.delete"] {
            let mut s = made();
            let params = match way {
                "joint.edit" => json!({"joint": "Hinge", "suppressed": true}),
                "selection.delete" => json!({"joints": [s.doc.assembly.joints.iter().find(|j| j.name == "Hinge").unwrap().id]}),
                _ => json!({"joint": "Hinge"}),
            };
            let before = places(&s);
            let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run(&mut s, way, params);
                assert_stays(&before, &s, "at once");
                assert_stays(&before, &reopened(&s), "opened again");
                run(&mut s, "edit.undo", json!({}));
                assert_stays(&before, &s, "after Undo");
                assert!(s.doc.assembly.joints.iter().any(|j| j.name == "Hinge" && !j.suppressed), "one Undo brings the hinge back");
            }));
            if let Err(why) = checked {
                failed.push(format!("{way}: {}", why.downcast_ref::<String>().map_or("?", String::as_str)));
            }
        }
        assert!(failed.is_empty(), "{what}:\n{}", failed.join("\n"));
    }

    /// The hinge is on a part of a rigid group, so it turns the whole assembly.
    #[test]
    fn a_hinge_on_a_part_of_a_rigid_group_goes_and_the_assembly_stays() {
        assert_the_hinge_goes_and_nothing_moves("rigid group", || {
            let (mut s, kit, near) = base_and_kit(true);
            let start = places(&s);
            hinge(&mut s, json!(near));
            drive(&mut s, 90.0);
            run(&mut s, "component.capture_position", json!({}));
            drive(&mut s, 120.0);
            let at = |places: &[(String, solidcraft_doc::Mat)], id: u64| places[s.doc.occurrences.iter().position(|o| o.id == id).unwrap()].1;
            let now = places(&s);
            assert!(solidcraft_doc::joints::placement_moved(&at(&start, kit), &at(&now, kit)), "the hinge turned the assembly");
            assert!(!solidcraft_doc::joints::placement_moved(&at(&start, near), &at(&now, near)), "Near keeps its place in it");
            s
        });
    }

    /// The same assembly turned on by a parameter since its capture, not by a drive.
    #[test]
    fn a_rigid_group_that_a_parameter_turned_on_stays_when_the_hinge_goes() {
        assert_the_hinge_goes_and_nothing_moves("rigid group and parameter", || {
            let (mut s, _, near) = base_and_kit(true);
            hinge(&mut s, json!(near));
            run(&mut s, "parameters.add", json!({"name": "ang", "expression": "90 deg"}));
            let id = s.doc.assembly.joints[0].id;
            run(&mut s, "component.capture_position", json!({"joints": [{"joint": id, "values": [0], "exprs": ["ang"]}]}));
            let captured = places(&s);
            run(&mut s, "parameters.change", json!({"name": "ang", "expression": "60 deg"}));
            assert!(captured.iter().zip(places(&s)).any(|(was, now)| solidcraft_doc::joints::placement_moved(&was.1, &now.1)), "it turned on");
            s
        });
    }

    /// The hinge is on a part inside a sub-assembly that nothing holds together: only that part turns.
    #[test]
    fn a_hinge_on_a_part_inside_an_assembly_goes_and_the_part_stays() {
        assert_the_hinge_goes_and_nothing_moves("nested part", || {
            let (mut s, _, near) = base_and_kit(false);
            hinge(&mut s, json!(near));
            drive(&mut s, 90.0);
            run(&mut s, "component.capture_position", json!({}));
            drive(&mut s, 120.0);
            s
        });
    }

    /// The hinge is on a part of the second copy of an assembly, so it turns that copy.
    #[test]
    fn a_hinge_on_a_part_of_a_second_copy_goes_and_the_copy_stays() {
        assert_the_hinge_goes_and_nothing_moves("second copy", || {
            let (mut s, kit, near) = base_and_kit(true);
            let copy = run(&mut s, "occurrence.copy", json!({"occurrence": kit, "translate": [0, 60, 0]}))["occurrence"].as_u64().unwrap();
            let a = json!({"occurrence": "Base:1", "point": [25, 70, 4], "z": [0, 0, 1]});
            let b = json!({"path": [copy, near], "point": [25, 70, 4], "z": [0, 0, 1]});
            run(&mut s, "joint.create", json!({"type": "revolute", "name": "Hinge", "a": a, "b": b, "flip": true}));
            let start = places(&s);
            drive(&mut s, 90.0);
            run(&mut s, "component.capture_position", json!({}));
            drive(&mut s, 120.0);
            let turned = |id: u64| {
                let at = s.doc.occurrences.iter().position(|o| o.id == id).unwrap();
                solidcraft_doc::joints::placement_moved(&start[at].1, &places(&s)[at].1)
            };
            assert!(turned(copy) && !turned(kit), "the hinge turns the copy alone");
            s
        });
    }

    /// The only step that moves the assembly is suppressed, and the hinge has carried it on since.
    #[test]
    fn a_part_whose_capture_is_suppressed_stays_when_the_hinge_goes() {
        for held in [true, false] {
            assert_the_hinge_goes_and_nothing_moves(&format!("suppressed step, held {held}"), || {
                let (mut s, _, near) = base_and_kit(held);
                hinge(&mut s, json!(near));
                drive(&mut s, 90.0);
                run(&mut s, "component.capture_position", json!({}));
                let step = s.doc.features.last().unwrap().id;
                run(&mut s, "timeline.suppress", json!({"feature": step, "suppressed": true}));
                run(&mut s, "joint.edit", json!({"joint": "Hinge", "offset": 10}));
                s
            });
        }
    }

    /// Unlock Contents takes the rigid group away and leaves the hinge: the hinge then holds Near alone,
    /// and the assembly it had turned stays, Far with it.
    #[test]
    fn an_assembly_stays_when_its_contents_are_unlocked() {
        let (mut s, _, near) = base_and_kit(true);
        hinge(&mut s, json!(near));
        drive(&mut s, 90.0);
        run(&mut s, "component.capture_position", json!({}));
        drive(&mut s, 120.0);
        let before = places(&s);
        run(&mut s, "component.unlock", json!({"component": "Kit"}));
        assert!(s.doc.assembly.rigid_groups.is_empty());
        assert_stays(&before, &s, "at once");
        assert_stays(&before, &reopened(&s), "opened again");
        run(&mut s, "edit.undo", json!({}));
        assert_stays(&before, &s, "after Undo");
        assert_eq!(s.doc.assembly.rigid_groups.len(), 1, "one Undo locks it again");
    }

    /// A slot cut across A and B after B was moved into place, and before the hinge was made, stays in B
    /// when the hinge goes: 15 x 10 x 5 mm out of B's 8,000 mm³.
    #[test]
    fn a_cut_between_a_parts_older_move_and_its_joint_stays_when_the_joint_goes() {
        let mut failed = Vec::new();
        for captured in [false, true] {
            let mut s = crate::session();
            boxed(&mut s, "A", json!("root"), [0.0, 0.0, 0.0]);
            boxed(&mut s, "B", json!("root"), [25.0, 0.0, 0.0]);
            for (command, params) in [
                ("assemble.begin", json!({})),
                ("occurrence.drag", json!({"occurrence": "B:1", "at": [35, 10, 20], "point": [40, 10, 20]})),
                ("assemble.finish", json!({})),
                ("component.activate", json!({"component": "A"})),
                ("sketch.create", json!({"plane": {"x_dir": [1, 0, 0], "y_dir": [0, 1, 0], "origin": [0, 0, 20]}, "name": "CutSketch"})),
                ("sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [45, 15]})),
                ("sketch.finish", json!({})),
                ("solid.extrude", json!({"sketch": "CutSketch", "distance": 5, "direction": "negative", "operation": "cut", "targets": ["A", "B"]})),
                ("solid.cylinder", json!({"base": [25, 10, 0], "radius": 2, "height": 4, "axis": [0, 0, 1], "body_name": "Pin", "operation": "new"})),
                ("component.activate", json!({"component": "root"})),
            ] {
                run(&mut s, command, params);
            }
            let volume = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["B"]}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
            assert!((volume(&mut s) - 7250.0).abs() < 1e-6, "the slot is in B: {}", volume(&mut s));
            let at = json!({"occurrence": "A:1", "circle": [25, 10, 4]});
            run(&mut s, "joint.as_built", json!({"type": "revolute", "name": "Hinge", "a": "A:1", "b": "B:1", "at": at}));
            drive(&mut s, 90.0);
            if captured {
                run(&mut s, "component.capture_position", json!({}));
            }
            let before = volume(&mut s);
            run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
            let after = volume(&mut s);
            if (before - 7250.0).abs() > 1e-6 || (after - 7250.0).abs() > 1e-6 {
                failed.push(format!("captured {captured}: B had {before} and has {after} mm³"));
            }
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
    }

    /// The assembly was turned on by a parameter since its capture; Unlock Contents moves nothing.
    #[test]
    fn an_assembly_that_a_parameter_turned_on_stays_when_its_contents_are_unlocked() {
        let (mut s, _, near) = base_and_kit(true);
        hinge(&mut s, json!(near));
        run(&mut s, "parameters.add", json!({"name": "ang", "expression": "90 deg"}));
        let id = s.doc.assembly.joints[0].id;
        run(&mut s, "component.capture_position", json!({"joints": [{"joint": id, "values": [0], "exprs": ["ang"]}]}));
        run(&mut s, "parameters.change", json!({"name": "ang", "expression": "60 deg"}));
        let before = places(&s);
        run(&mut s, "component.unlock", json!({"component": "Kit"}));
        assert_stays(&before, &s, "at once");
    }

    /// Nor does the next command after Unlock Contents that adds to the timeline.
    #[test]
    fn an_unlocked_assembly_stays_when_another_component_is_made() {
        let (mut s, _, near) = base_and_kit(true);
        hinge(&mut s, json!(near));
        drive(&mut s, 90.0);
        run(&mut s, "component.capture_position", json!({}));
        drive(&mut s, 120.0);
        let before = places(&s);
        run(&mut s, "component.unlock", json!({"component": "Kit"}));
        boxed(&mut s, "New", json!("root"), [200.0, 0.0, 0.0]);
        let after = places(&s);
        for (name, was) in &before {
            let now = after.iter().find(|(n, _)| n == name).unwrap().1;
            assert!(!solidcraft_doc::joints::placement_moved(was, &now), "{name} was at {was:?} and is at {now:?}");
        }
    }

    /// The hinge goes in one command with a Capture Position step that moves another part: the hinge's part
    /// stays, and the step's part goes back.
    #[test]
    fn a_part_stays_when_its_joint_goes_with_another_parts_step() {
        let mut failed = Vec::new();
        for way in ["selection", "folder deleted", "folder suppressed"] {
            let (mut s, _, near) = base_and_kit(false);
            boxed(&mut s, "Other", json!("root"), [200.0, 0.0, 0.0]);
            hinge(&mut s, json!(near));
            drive(&mut s, 90.0);
            run(&mut s, "component.capture_position", json!({}));
            boxed(&mut s, "Last", json!("root"), [300.0, 0.0, 0.0]);
            let place = |s: &Session, name: &str| s.doc.occurrences.iter().find(|o| o.name == name).unwrap().transform;
            let start = place(&s, "Other:1");
            run(&mut s, "occurrence.move", json!({"occurrence": "Other:1", "translate": [0, 50, 0], "capture": false}));
            run(&mut s, "component.capture_position", json!({}));
            let last = s.doc.features.last().unwrap();
            assert!(matches!(last.kind, solidcraft_doc::FeatureKind::CapturePosition { .. }), "the move made a step of its own");
            let step = last.id;
            drive(&mut s, 120.0);
            let (before, joint) = (place(&s, "Near:1"), s.doc.assembly.joints[0].id);
            if way == "selection" {
                run(&mut s, "selection.delete", json!({"joints": [joint], "items": [{"type": "feature", "id": step}]}));
            } else {
                let folder = run(&mut s, "timeline.group", json!({"name": "Both", "features": [step], "joints": [joint]}))["group"].clone();
                let command = if way == "folder deleted" { "timeline.delete" } else { "timeline.suppress" };
                run(&mut s, command, json!({"groups": [folder]}));
            }
            assert!(s.doc.assembly.joints.iter().all(|j| j.suppressed) && s.doc.feature(step).is_none_or(|f| f.suppressed), "{way}: both go");
            for (when, s) in [("at once", &s), ("opened again", &reopened(&s))] {
                for (name, wanted) in [("Near:1", &before), ("Other:1", &start)] {
                    let is = place(s, name);
                    if solidcraft_doc::joints::placement_moved(wanted, &is) {
                        failed.push(format!("{way}, {when}: {name} was at {wanted:?} and is at {is:?}"));
                    }
                }
            }
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
    }

    /// Plate, turned by the hinge, and Stem welded to it: when the weld goes, Stem stays where the plate
    /// has carried it since the capture, by a drive or by a parameter.
    #[test]
    fn a_welded_part_stays_when_its_weld_goes() {
        let mut failed = Vec::new();
        for (way, by) in [("weld.delete", "drive"), ("weld.suppress", "drive"), ("weld.delete", "parameter"), ("weld.suppress", "parameter")] {
            let mut s = crate::session();
            boxed(&mut s, "Base", json!("root"), [0.0, 0.0, 0.0]);
            for (name, size, corner) in [("Plate", [100, 60, 8], [30, -30, 0]), ("Stem", [100, 8, 40], [30, -4, 8])] {
                run(&mut s, "component.create", json!({"name": name, "parent": "root", "activate": true, "grounded": false}));
                let [length, width, height] = size;
                run(&mut s, "solid.box", json!({"length": length, "width": width, "height": height, "corner": corner, "body_name": name}));
                run(&mut s, "component.activate", json!({"component": "root"}));
            }
            let world = s.world_state().unwrap();
            let face = |name: &str, n: [f64; 3], p: [f64; 3]| {
                let body = &world.body(name).unwrap().body;
                let level = |f: usize| body.face_square_level(f, n.into(), p.into()).unwrap();
                let index = (0..body.face_count()).find(|&f| level(f).is_some_and(|l| l.level.abs() < 1e-9)).unwrap();
                json!({"face": p, "body": name, "index": index})
            };
            let line = [face("Plate", [0.0, 0.0, 1.0], [80.0, -20.0, 8.0]), face("Stem", [0.0, -1.0, 0.0], [80.0, -4.0, 28.0])];
            run(&mut s, "weld.create", json!({"weld_type": "fillet", "size": {"a": 4}, "picks": {"line": line}}));
            hinge(&mut s, json!("Plate:1"));
            let place = |s: &Session| s.doc.occurrences.iter().find(|o| o.name == "Stem:1").unwrap().transform;
            let start = place(&s);
            if by == "drive" {
                drive(&mut s, 90.0);
                run(&mut s, "component.capture_position", json!({}));
            } else {
                run(&mut s, "parameters.add", json!({"name": "turn", "expression": "90 deg"}));
                let id = s.doc.assembly.joints[0].id;
                run(&mut s, "component.capture_position", json!({"joints": [{"joint": id, "values": [0], "exprs": ["turn"]}]}));
            }
            let captured = place(&s);
            assert!(solidcraft_doc::joints::placement_moved(&start, &captured), "{by}: the weld carries Stem");
            if by == "drive" {
                drive(&mut s, 120.0);
            } else {
                run(&mut s, "parameters.change", json!({"name": "turn", "expression": "120 deg"}));
            }
            let before = places(&s);
            assert!(solidcraft_doc::joints::placement_moved(&captured, &place(&s)), "{by}: and carries it on");
            let weld = s.doc.welds[0].id;
            let params = if way == "weld.delete" { json!({"id": weld}) } else { json!({"ids": [weld], "suppressed": true}) };
            run(&mut s, way, params);
            let mut check = |s: &Session, when: &str| {
                for ((name, was), (_, now)) in before.iter().zip(places(s)) {
                    if solidcraft_doc::joints::placement_moved(was, &now) {
                        failed.push(format!("{way}, {by}, {when}: {name} was at {was:?} and is at {now:?}"));
                    }
                }
            };
            check(&s, "at once");
            check(&reopened(&s), "opened again");
            run(&mut s, "edit.undo", json!({}));
            check(&s, "after Undo");
            assert!(s.doc.welds.iter().any(|w| !w.suppressed), "one Undo brings the weld back");
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
    }

    /// B was moved by `len` before the hinge took it, and a parameter has turned it on since: when the
    /// hinge goes, B stays, and still follows `len`.
    #[test]
    fn a_part_moved_by_a_parameter_still_follows_it_when_its_joint_goes() {
        let mut s = crate::session();
        boxed(&mut s, "Base", json!("root"), [0.0, 0.0, 0.0]);
        let (_, b) = boxed(&mut s, "B", json!("root"), [30.0, 0.0, 0.0]);
        run(&mut s, "parameters.add", json!({"name": "len", "expression": "50 mm"}));
        run(&mut s, "component.capture_position", json!({"moves": [{"occurrence": b, "translate": [0, 0, "len"]}]}));
        let step = s.doc.features.last().unwrap().id;
        let height = |s: &Session| s.doc.occurrences.iter().find(|o| o.id == b).unwrap().transform[3][2];
        assert!((height(&s) - 50.0).abs() < 1e-6, "B is moved by len: {}", height(&s));
        hinge(&mut s, json!(b));
        run(&mut s, "parameters.add", json!({"name": "turn", "expression": "0 deg"}));
        let id = s.doc.assembly.joints[0].id;
        run(&mut s, "component.capture_position", json!({"joints": [{"joint": id, "values": [0], "exprs": ["turn"]}]}));
        run(&mut s, "parameters.change", json!({"name": "turn", "expression": "60 deg"}));
        let before = places(&s);
        run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
        assert_stays(&before, &s, "at once");
        assert_stays(&before, &reopened(&s), "opened again");
        let Some(solidcraft_doc::FeatureKind::CapturePosition { moves, .. }) = s.doc.feature(step).map(|f| &f.kind) else {
            panic!("the step is there")
        };
        assert!(moves.iter().any(|m| m.translate.iter().any(|e| e.contains("len"))), "the move by len is kept: {moves:?}");
        run(&mut s, "parameters.change", json!({"name": "len", "expression": "70 mm"}));
        assert!((height(&s) - 70.0).abs() < 1e-6, "B follows len: {}", height(&s));
    }
}

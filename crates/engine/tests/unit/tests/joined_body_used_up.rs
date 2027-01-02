//! A joint on a part that a Combine used up (#41925). The result has the face the joint holds the part by,
//! but it is built with the part where the joint puts it: found there, each rebuild moved the part again.

use solidcraft_derive::json;

use super::run;
use crate::*;
use serde_json::Value;

type Step = (&'static str, Value);

/// The extent of body `name` where the design shows it, to 1 µm.
fn extent(s: &Session, name: &str) -> [f64; 6] {
    let state = s.world_state().unwrap();
    let b = state.body(name).unwrap_or_else(|| panic!("no {name}")).body.exact_bounds().unwrap();
    [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z].map(|v| (v * 1e3).round() / 1e3 + 0.0)
}

fn joint_errors(s: &mut Session) -> Vec<String> {
    run(s, "joint.list", json!({}))["errors"].as_array().unwrap().iter().map(|e| e["why"].as_str().unwrap().to_string()).collect()
}

fn block(name: &str, corner: [i32; 3], size: [i32; 3]) -> Step {
    let [length, width, height] = size;
    let feature = format!("{name} box");
    let params =
        json!({"length": length, "width": width, "height": height, "corner": corner, "body_name": name, "operation": "new", "name": feature});
    ("solid.box", params)
}

/// `Frame`, `size` at `corner`, and the parts `Base`, 30 x 30 x 10 mm at y = 100, and `Arm`, 20 x 20 x 10 mm, which
/// is drawn at x = 100 and held in the middle of the top of `Base` by a rigid joint.
fn arm_on_base(corner: [i32; 3], size: [i32; 3]) -> Session {
    let mut s = crate::session();
    let part = |name| ("component.create", json!({"name": name, "activate": true}));
    let root = || ("component.activate", json!({"component": 0}));
    let steps = [
        block("Frame", corner, size),
        part("Base"),
        block("Base", [0, 100, 0], [30, 30, 10]),
        root(),
        part("Arm"),
        block("Arm", [100, 0, 0], [20, 20, 10]),
        root(),
        (
            "joint.create",
            json!({"type": "rigid", "a": {"occurrence": "Arm:1", "face": [110, 10, 0]}, "b": {"occurrence": "Base:1", "face": [15, 115, 10]}}),
        ),
    ];
    for (command, params) in steps {
        run(&mut s, command, params);
    }
    assert_eq!(extent(&s, "Arm"), ARM);
    s
}

/// Where the joint holds `Arm`.
const ARM: [f64; 6] = [5.0, 105.0, 10.0, 25.0, 125.0, 20.0];
/// `Frame`, 60 x 60 x 10 mm, with `Arm` there.
const FRAME_AND_ARM: [f64; 6] = [0.0, 0.0, 0.0, 60.0, 125.0, 20.0];

fn combine(s: &mut Session, tool: &str, operation: &str, keep: bool) {
    run(s, "solid.combine", json!({"target": "Frame", "tools": [tool], "operation": operation, "keep_tools": keep, "name": "Combined"}));
}

/// `Frame` stays `want` through Compute All, edits that have nothing to do with it, and saving and opening.
fn stays(s: &mut Session, want: [f64; 6], what: &str) {
    assert_eq!(extent(s, "Frame"), want, "{what}");
    let edits = [
        ("timeline.compute_all", json!({})),
        ("timeline.compute_all", json!({})),
        ("timeline.compute_all", json!({})),
        ("parameters.add", json!({"name": "zz", "expression": "5 mm"})),
        ("solid.box", json!({"length": 5, "width": 5, "height": "zz", "corner": [0, 300, 0], "body_name": "Other", "operation": "new"})),
        ("parameters.change", json!({"name": "zz", "expression": "6 mm"})),
        ("timeline.compute_all", json!({})),
        ("parameters.change", json!({"name": "zz", "expression": "7 mm"})),
    ];
    for (command, params) in &edits {
        run(s, command, params.clone());
        assert_eq!(extent(s, "Frame"), want, "{what}, after {command} {params}");
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("combined.sc");
    run(s, "file.save", json!({"path": path}));
    let mut opened = crate::session();
    run(&mut opened, "doc.open", json!({"path": path}));
    assert_eq!(extent(&opened, "Frame"), want, "{what}, opened");
    for z in ["8 mm", "9 mm"] {
        run(&mut opened, "parameters.change", json!({"name": "zz", "expression": z}));
        assert_eq!(extent(&opened, "Frame"), want, "{what}, opened and {z}");
        run(&mut opened, "timeline.compute_all", json!({}));
        assert_eq!(extent(&opened, "Frame"), want, "{what}, opened, {z} and computed");
    }
}

/// The part is used up where the joint held it, and the joint says that its face is gone.
#[test]
fn a_part_used_up_by_a_combine_is_used_where_its_joint_held_it() {
    let joined = ([0, 0, 0], [60, 60, 10], "join", FRAME_AND_ARM);
    // The slab ends 3 mm above the bottom of `Arm`: that much of it is left.
    let common = ([0, 0, -2], [130, 130, 15], "intersect", [5.0, 105.0, 10.0, 25.0, 125.0, 13.0]);
    for (corner, size, operation, want) in [joined, common] {
        let mut s = arm_on_base(corner, size);
        combine(&mut s, "Arm", operation, false);
        let errors = joint_errors(&mut s);
        assert!(errors.len() == 1 && errors[0].contains("no longer exists"), "{operation}: {errors:?}");
        stays(&mut s, want, operation);
    }
}

/// While the Combine is suppressed or rolled back the part is there again, held by its joint.
#[test]
fn a_joint_finds_its_part_again_when_the_combine_is_out() {
    let mut s = arm_on_base([0, 0, 0], [60, 60, 10]);
    combine(&mut s, "Arm", "join", false);
    let before = s.doc.features.iter().position(|f| f.name == "Combined").unwrap();
    let out_and_back = [
        ("timeline.suppress", json!({"feature": "Combined", "suppressed": true}), json!({"feature": "Combined", "suppressed": false})),
        ("timeline.roll_to", json!({"position": before}), json!({"position": before + 1})),
    ];
    for (command, out, back) in out_and_back {
        run(&mut s, command, out);
        assert_eq!((extent(&s, "Arm"), joint_errors(&mut s)), (ARM, Vec::new()), "{command}");
        run(&mut s, command, back);
        assert_eq!((extent(&s, "Frame"), joint_errors(&mut s).len()), (FRAME_AND_ARM, 1), "{command}, back");
    }
    stays(&mut s, FRAME_AND_ARM, "brought back");
}

/// The result given to another component, and a mirrored copy of the part, are not the part either.
#[test]
fn neither_the_moved_result_nor_a_copy_of_the_part_stands_for_it() {
    let mut s = arm_on_base([0, 0, 0], [60, 60, 10]);
    combine(&mut s, "Arm", "join", false);
    run(&mut s, "component.create", json!({"name": "Goal"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Frame"], "component": "Goal"}));
    assert_eq!(joint_errors(&mut s).len(), 1);
    stays(&mut s, FRAME_AND_ARM, "the result moved");

    let mut s = arm_on_base([0, 0, 0], [60, 60, 10]);
    run(&mut s, "solid.mirror", json!({"bodies": ["Arm"], "plane": {"origin": [60, 0, 0], "normal": [1, 0, 0]}}));
    combine(&mut s, "Arm", "join", false);
    assert_eq!(joint_errors(&mut s).len(), 1);
    stays(&mut s, FRAME_AND_ARM, "mirrored before");
}

/// With Keep Tools the part is still there, and the joint holds it.
#[test]
fn a_part_kept_by_the_combine_keeps_its_joint() {
    let mut s = arm_on_base([0, 0, 0], [60, 60, 10]);
    combine(&mut s, "Arm", "join", true);
    assert_eq!((extent(&s, "Arm"), joint_errors(&mut s)), (ARM, Vec::new()));
    stays(&mut s, FRAME_AND_ARM, "kept");
}

/// The part the other one stands on is used up. Grounded, as the first part of a design is, it stands where the
/// Combine took it from: the part on it stays joined to the result, and follows its height.
#[test]
fn a_part_follows_a_grounded_one_that_is_used_up() {
    let mut s = arm_on_base([0, 0, 0], [60, 60, 10]);
    combine(&mut s, "Base", "join", false);
    let follows = |s: &mut Session, bottom: f64, what: &str| {
        assert_eq!((extent(s, "Arm")[2], joint_errors(s)), (bottom, Vec::new()), "{what}");
    };
    follows(&mut s, 10.0, "combined");
    for height in [15.0, 12.0] {
        run(&mut s, "timeline.edit", json!({"feature": "Base box", "set": {"height": height}}));
        for what in ["the edit", "Compute All", "Compute All again", "Compute All a third time"] {
            if what != "the edit" {
                run(&mut s, "timeline.compute_all", json!({}));
            }
            follows(&mut s, height, &format!("{height} mm high, after {what}"));
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("grounded.sc");
    run(&mut s, "file.save", json!({"path": path}));
    let mut opened = crate::session();
    run(&mut opened, "doc.open", json!({"path": path}));
    follows(&mut opened, 12.0, "opened");
    run(&mut opened, "timeline.edit", json!({"feature": "Base box", "set": {"height": 9}}));
    follows(&mut opened, 9.0, "opened and edited");
}

/// A part a joint can move loses its face when it is used up, and the one on it stays. Grounding it, and letting it
/// go again, is seen at once.
#[test]
fn a_part_stays_when_a_loose_one_it_stands_on_is_used_up() {
    let mut s = arm_on_base([0, 0, 0], [60, 60, 10]);
    run(&mut s, "occurrence.ground", json!({"occurrence": "Base:1", "grounded": false}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Arm:1", "grounded": true}));
    combine(&mut s, "Base", "join", false);
    let base = |s: &Session| s.doc.occurrences.iter().find(|o| o.name == "Base:1").unwrap().transform;
    let stood = base(&s);
    assert_eq!(joint_errors(&mut s).len(), 1);
    for (grounded, errors) in [(true, 0), (false, 1), (true, 0)] {
        run(&mut s, "occurrence.ground", json!({"occurrence": "Base:1", "grounded": grounded}));
        assert_eq!((joint_errors(&mut s).len(), extent(&s, "Arm"), base(&s)), (errors, ARM, stood), "grounded: {grounded}");
    }
}

/// `Base` and `Arm` as loose parts, `Arm` drawn at `corner`, with its underside, side a of the joint `Hold`, on the
/// top of `Base`. Nothing is grounded: the solve keeps `Arm`, and moves `Base` to it.
fn loose_arm_on_base(corner: [i32; 3]) -> Session {
    loose_arm_in("root", corner)
}

/// [`loose_arm_on_base`], with `Arm` a part of `parent`.
fn loose_arm_in(parent: &str, corner: [i32; 3]) -> Session {
    let mut s = crate::session();
    let part = |name, parent: &str| ("component.create", json!({"name": name, "parent": parent, "activate": true, "grounded": false}));
    let root = || ("component.activate", json!({"component": 0}));
    let [x, y, z] = corner;
    let steps = [
        block("Frame", [0, 0, 0], [60, 60, 10]),
        part("Base", "root"),
        block("Base", [0, 100, 0], [30, 30, 10]),
        root(),
        part("Arm", parent),
        block("Arm", corner, [20, 20, 10]),
        root(),
        (
            "joint.create",
            json!({"type": "rigid", "name": "Hold", "a": {"occurrence": "Arm:1", "face": [x + 10, y + 10, z]}, "b": {"occurrence": "Base:1", "face": [15, 115, 10]}}),
        ),
    ];
    for (command, params) in steps {
        run(&mut s, command, params);
    }
    s
}

/// The lowest and highest z of `Base`, and how many joints are in error.
fn base_heights(s: &mut Session) -> ([f64; 2], usize) {
    let base = extent(s, "Base");
    ([base[2], base[5]], joint_errors(s).len())
}

fn set_height(s: &mut Session, height: i32) {
    run(s, "timeline.edit", json!({"feature": "Base box", "set": {"height": height}}));
}

/// The part that a solve with nothing grounded keeps still can't be moved by its joint, so it keeps the joint
/// when it is used up, as a grounded one does: the other part still follows.
#[test]
fn the_part_a_solve_keeps_still_keeps_its_joint_when_it_is_used_up() {
    for (corner, want) in [([5, 105, 10], FRAME_AND_ARM), ([100, 0, 0], [0.0, 0.0, 0.0, 120.0, 60.0, 10.0])] {
        let mut s = loose_arm_on_base(corner);
        let bottom = f64::from(corner[2]);
        combine(&mut s, "Arm", "join", false);
        for height in [10, 14, 8] {
            set_height(&mut s, height);
            assert_eq!(base_heights(&mut s), ([bottom - f64::from(height), bottom], 0), "Arm at {corner:?}, {height} mm high");
        }
        stays(&mut s, want, &format!("Arm kept at {corner:?}"));
        assert_eq!(base_heights(&mut s), ([bottom - 8.0, bottom], 0), "Arm at {corner:?}, after the edits");
    }
}

/// A part joined to the component it sits in is not the one kept, though it is the joint's side a: its component
/// is. Used up, it loses its joint, and neither of them moves for that.
#[test]
fn a_used_up_part_inside_the_part_that_is_kept_loses_its_joint_and_moves_nothing() {
    let mut s = loose_arm_in("Base", [100, 0, 0]);
    assert_eq!((extent(&s, "Arm"), base_heights(&mut s)), (ARM, ([0.0, 10.0], 0)));
    combine(&mut s, "Arm", "join", false);
    for height in [10, 14, 8] {
        set_height(&mut s, height);
        assert_eq!(base_heights(&mut s), ([0.0, f64::from(height)], 1), "{height} mm high");
    }
    stays(&mut s, FRAME_AND_ARM, "Arm inside Base");
    assert_eq!(base_heights(&mut s), ([0.0, 8.0], 1), "after the edits");
}

/// Which part is kept changes with what is grounded and which joints there are. The joint finds its face while the
/// used-up part is the one kept, and no part moves for losing it.
#[test]
fn a_used_up_part_keeps_its_joint_only_while_it_is_the_one_kept() {
    let mut s = loose_arm_on_base([5, 105, 10]);
    combine(&mut s, "Arm", "join", false);
    let mut check = |command: &str, params: Value, want: ([f64; 2], usize)| {
        run(&mut s, command, params.clone());
        for computed in [false, true] {
            if computed {
                // Not between an undo and its redo.
                if command == "edit.undo" {
                    break;
                }
                run(&mut s, "timeline.compute_all", json!({}));
            }
            assert_eq!((base_heights(&mut s), extent(&s, "Frame")), (want, FRAME_AND_ARM), "{command} {params}, computed: {computed}");
        }
    };
    let height = |height: i32| json!({"feature": "Base box", "set": {"height": height}});
    let ground = |part: &str, grounded: bool| json!({"occurrence": part, "grounded": grounded});
    let hold = |suppressed: bool| json!({"joint": "Hold", "suppressed": suppressed});
    check("timeline.edit", height(14), ([-4.0, 10.0], 0));
    // `Base` is the one kept now, and `Arm` loses its face.
    check("occurrence.ground", ground("Base:1", true), ([-4.0, 10.0], 1));
    check("timeline.edit", height(12), ([-4.0, 8.0], 1));
    check("occurrence.ground", ground("Base:1", false), ([-2.0, 10.0], 0));
    check("occurrence.ground", ground("Arm:1", true), ([-2.0, 10.0], 0));
    check("occurrence.ground", ground("Arm:1", false), ([-2.0, 10.0], 0));
    check("joint.edit", hold(true), ([-2.0, 10.0], 0));
    check("timeline.edit", height(14), ([-2.0, 12.0], 0));
    check("joint.edit", hold(false), ([-4.0, 10.0], 0));
    check("timeline.edit", height(13), ([-3.0, 10.0], 0));
    check("edit.undo", json!({}), ([-4.0, 10.0], 0));
    check("edit.redo", json!({}), ([-3.0, 10.0], 0));
}

/// A part that was drawn where the joint holds it. The result has only a piece of its face, with another centre:
/// found there, the part went back and forth by less and less, 5 mm at first.
#[test]
fn a_part_drawn_in_its_place_stays_there() {
    let mut s = crate::session();
    let part = |name| ("component.create", json!({"name": name, "activate": true}));
    let root = || ("component.activate", json!({"component": 0}));
    let steps = [
        // Overlaps the arm: only part of its bottom face is left in the result, with another centre.
        block("Frame", [15, 90, 5], [60, 60, 10]),
        part("Base"),
        block("Base", [0, 100, 0], [30, 30, 10]),
        root(),
        part("Arm"),
        block("Arm", [5, 105, 10], [20, 20, 10]),
        root(),
        (
            "joint.create",
            json!({"type": "rigid", "a": {"occurrence": "Arm:1", "face": [15, 115, 10]}, "b": {"occurrence": "Base:1", "face": [15, 115, 10]}}),
        ),
    ];
    for (command, params) in steps {
        run(&mut s, command, params);
    }
    assert_eq!(extent(&s, "Arm"), ARM);
    combine(&mut s, "Arm", "join", false);
    stays(&mut s, [5.0, 90.0, 5.0, 75.0, 150.0, 20.0], "drawn in its place");
}

/// A body given to another component is still the joint's, however it got there: the part on it follows its
/// height.
#[test]
fn a_part_follows_a_body_that_went_to_another_component() {
    let ways: [Step; 2] = [
        ("component.move_features", json!({"features": ["Base box"], "component": "Goal"})),
        ("component.move_bodies", json!({"bodies": ["Base"], "component": "Goal"})),
    ];
    for (command, params) in ways {
        let mut s = arm_on_base([0, 0, 0], [60, 60, 10]);
        run(&mut s, "component.create", json!({"name": "Goal"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, command, params);
        for height in [15.0, 12.0] {
            run(&mut s, "timeline.edit", json!({"feature": "Base box", "set": {"height": height}}));
            assert_eq!((extent(&s, "Arm")[2], joint_errors(&mut s)), (height, Vec::new()), "{command}, {height} mm high");
        }
    }
}

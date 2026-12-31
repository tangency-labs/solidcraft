//! A joint on a face whose body was made a part after the joint (#41805). The face is found by its
//! name wherever its body is, and the part joined to it follows it as it did before.

use solidcraft_derive::json;

use super::run;
use crate::*;

/// The lowest and highest z of body `name` where the design shows it.
fn heights(s: &Session, name: &str) -> [f64; 2] {
    let state = s.world_state().unwrap();
    let bounds = state.body(name).unwrap().body.exact_bounds().unwrap();
    [bounds.min.z, bounds.max.z]
}

/// `Cap` stands on `Post`, which is `height` high.
fn assert_follows(s: &Session, height: f64, what: &str) {
    let (post, cap) = (heights(s, "Post"), heights(s, "Cap"));
    assert!((post[1] - height).abs() < 1e-6, "{what}: the post ends at {post:?}, not {height}");
    assert!((cap[0] - height).abs() < 1e-6, "{what}: the cap is at {cap:?}, not on the post's top at {height}");
}

/// `Post` (`h` high; in the design, or in component `from`) with the part `Cap` joined to its top,
/// the post on side b, or a when `flipped`. A round post is joined by its top's circle.
fn joined(from: Option<&str>, round: bool, flipped: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    if let Some(name) = from {
        run(&mut s, "component.create", json!({"name": name, "grounded": true}));
    }
    if round {
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": "h", "base": [10, 10, 0], "body_name": "Post", "name": "Post tool"}));
    } else {
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": "h", "body_name": "Post", "name": "Post tool"}));
    }
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Cap", "operation": "new"}));
    run(&mut s, "component.from_bodies", json!({"bodies": ["Cap"]}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Cap:1", "grounded": false}));
    let cap = json!({"occurrence": "Cap:1", "face": [45, 5, 0], "x": [1, 0, 0]});
    let on = from.map_or(json!(0), |name| json!(format!("{name}:1")));
    let post = json!({"occurrence": on, "face": [10, 10, 10], "x": [1, 0, 0]});
    let (a, b) = if flipped { (post, cap) } else { (cap, post) };
    run(&mut s, "joint.create", json!({"type": "rigid", "a": a, "b": b}));
    s
}

/// New Component from Bodies and Move to Component, from the design and from another component,
/// with the post on either side of the joint: the cap follows a parameter and a size, also after
/// saving and opening, and Compute All changes nothing.
#[test]
fn a_part_follows_the_body_it_is_joined_to_after_that_was_made_a_part() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("joined.sc");
    for (from, command) in [(None, "component.from_bodies"), (None, "component.move_bodies"), (Some("Start"), "component.move_bodies")] {
        for (round, flipped) in [(false, false), (false, true), (true, false)] {
            let what = format!("{command} from {from:?}, round {round}, flipped {flipped}");
            let mut s = joined(from, round, flipped);
            assert_follows(&s, 10.0, &format!("{what}: joined"));
            if command == "component.from_bodies" {
                run(&mut s, command, json!({"bodies": ["Post"]}));
            } else {
                run(&mut s, "component.create", json!({"name": "Goal"}));
                run(&mut s, "component.activate", json!({"component": 0}));
                run(&mut s, command, json!({"bodies": ["Post"], "component": "Goal"}));
            }
            assert_follows(&s, 10.0, &format!("{what}: made a part"));
            run(&mut s, "parameters.change", json!({"name": "h", "expression": "12 mm"}));
            assert_follows(&s, 12.0, &format!("{what}: a parameter"));
            run(&mut s, "timeline.edit", json!({"feature": "Post tool", "set": {"height": "15 mm"}}));
            assert_follows(&s, 15.0, &format!("{what}: a size"));
            run(&mut s, "edit.undo", json!({}));
            assert_follows(&s, 12.0, &format!("{what}: undone"));
            run(&mut s, "timeline.compute_all", json!({}));
            assert_follows(&s, 12.0, &format!("{what}: all computed"));
            run(&mut s, "file.save", json!({"path": path, "overwrite": true}));
            let mut opened = Session::default();
            run(&mut opened, "doc.open", json!({"path": path}));
            assert_follows(&opened, 12.0, &format!("{what}: opened"));
            run(&mut opened, "parameters.change", json!({"name": "h", "expression": "8 mm"}));
            assert_follows(&opened, 8.0, &format!("{what}: opened, a parameter"));
            run(&mut opened, "parameters.change", json!({"name": "h", "expression": "9 mm"}));
            assert_follows(&opened, 9.0, &format!("{what}: opened, a parameter again"));
        }
    }
}

/// The lower corner of body `name` where the design shows it, to 1 µm.
fn corner(s: &Session, name: &str) -> [f64; 3] {
    let state = s.world_state().unwrap();
    let min = state.body(name).unwrap().body.exact_bounds().unwrap().min;
    [min.x, min.y, min.z].map(|v| (v * 1e3).round() / 1e3 + 0.0)
}

fn assert_corners(s: &Session, post: [f64; 3], cap: [f64; 3], what: &str) {
    assert_eq!((corner(s, "Post"), corner(s, "Cap")), (post, cap), "{what}");
}

/// The body goes into a component that stands elsewhere, or out of one (#41827): it stays where it is, and
/// so does the part joined to it, which was thrown off by as much as the one component stands from the
/// other. `Cap`, 10 mm wide, is on the middle of the top of `Post`, 20 mm wide and 10 mm high.
#[test]
fn a_part_stays_on_its_body_when_that_goes_to_a_component_that_stands_elsewhere() {
    let raised = json!({"translate": [0, 0, 50]});
    let shifted = json!({"translate": [30, 0, 0]});
    let turned = json!({"axis": [0, 0, 1], "angle": "90 deg"});
    let still = json!({"translate": [0, 0, 0]});
    let cases = [
        (None, &still, &raised, 0.0),
        (None, &still, &shifted, 0.0),
        (None, &still, &turned, 0.0),
        (Some("Start"), &raised, &still, 50.0),
        (Some("Start"), &raised, &turned, 50.0),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("moved.sc");
    for (from, from_at, to_at, z) in cases {
        for (round, flipped) in [(false, false), (false, true), (true, false)] {
            let what = format!("from {from:?} at {from_at} to {to_at}, round {round}, flipped {flipped}");
            let place = |s: &mut Session, occurrence: &str, at: &Value| {
                let mut params = at.clone();
                params["occurrence"] = json!(occurrence);
                params["move_grounded"] = json!(true);
                run(s, "occurrence.move", params);
            };
            let mut s = joined(from, round, flipped);
            if from.is_some() {
                place(&mut s, "Start:1", from_at);
            }
            run(&mut s, "component.create", json!({"name": "Goal", "grounded": true}));
            run(&mut s, "component.activate", json!({"component": 0}));
            place(&mut s, "Goal:1", to_at);
            let (post, cap) = ([0.0, 0.0, z], [5.0, 5.0, z + 10.0]);
            assert_corners(&s, post, cap, &format!("{what}: joined"));
            run(&mut s, "component.move_bodies", json!({"bodies": ["Post"], "component": "Goal"}));
            assert_corners(&s, post, cap, &format!("{what}: given away"));
            run(&mut s, "timeline.compute_all", json!({}));
            assert_corners(&s, post, cap, &format!("{what}: all computed"));
            run(&mut s, "file.save", json!({"path": path, "overwrite": true}));
            let mut opened = Session::default();
            run(&mut opened, "doc.open", json!({"path": path}));
            assert_corners(&opened, post, cap, &format!("{what}: opened"));
            run(&mut opened, "parameters.change", json!({"name": "h", "expression": "12 mm"}));
            assert_corners(&opened, post, [5.0, 5.0, z + 12.0], &format!("{what}: a parameter"));
        }
    }
}

/// The component the body went to is moved afterwards: the part joined to the body goes with it.
#[test]
fn a_part_follows_its_body_when_the_component_that_got_it_is_moved() {
    let mut s = joined(None, false, false);
    run(&mut s, "component.from_bodies", json!({"bodies": ["Post"]}));
    for (step, z) in [(50, 50.0), (-20, 30.0)] {
        run(&mut s, "occurrence.move", json!({"occurrence": "Post:1", "translate": [0, 0, step], "move_grounded": true}));
        assert_corners(&s, [0.0, 0.0, z], [5.0, 5.0, z + 10.0], &format!("moved by {step}"));
    }
}

/// The component the body went to slides on the design: driven, it takes the part joined to the body along
/// in the same solve, and solving again changes nothing.
#[test]
fn a_part_follows_its_body_when_a_joint_moves_the_component_that_got_it() {
    let mut s = joined(None, false, false);
    slide_post(&mut s, json!({"occurrence": 0, "frame": {"origin": [80, 0, 50], "z": [0, 0, 1], "x": [1, 0, 0]}}));
    for z in [7.0, 20.0] {
        run(&mut s, "joint.drive", json!({"joint": "Slide", "values": [z]}));
        assert_corners(&s, [0.0, 0.0, z], [5.0, 5.0, z + 10.0], &format!("driven to {z}"));
        run(&mut s, "joint.solve", json!({}));
        assert_corners(&s, [0.0, 0.0, z], [5.0, 5.0, z + 10.0], &format!("driven to {z} and solved"));
    }
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "12 mm"}));
    assert_corners(&s, [0.0, 0.0, 20.0], [5.0, 5.0, 32.0], "a parameter");
}

/// The component the body went to is joined to the very part that stands on the body: whatever changes, a
/// solve settles at once, where each one moved both parts further.
#[test]
fn parts_that_hang_on_each_other_through_a_moved_body_stay_put() {
    let mut s = joined(None, false, false);
    slide_post(&mut s, json!({"occurrence": "Cap:1", "face": [45, 5, 10], "x": [1, 0, 0]}));
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "12 mm"}));
    let settled = (corner(&s, "Post"), corner(&s, "Cap"));
    assert!((settled.1[2] - settled.0[2] - 12.0).abs() < 1e-6, "the cap is not on the post: {settled:?}");
    for _ in 0..3 {
        run(&mut s, "joint.solve", json!({}));
        assert_eq!((corner(&s, "Post"), corner(&s, "Cap")), settled);
    }
}

/// In a design with a body moved to another component, a solve looks for no face again that an earlier one
/// found on the side's own part.
#[test]
fn a_second_solve_with_a_moved_body_looks_for_no_face_again() {
    let mut s = joined(None, false, false);
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [80, 0, 0], "body_name": "Spare", "operation": "new"}));
    run(&mut s, "component.create", json!({"name": "Goal"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Spare"], "component": "Goal"}));
    run(&mut s, "joint.solve", json!({}));
    let looked = s.model.state().origin_resolutions();
    assert!(looked > 0, "the joint's faces were never looked for");
    for _ in 0..2 {
        run(&mut s, "joint.solve", json!({}));
        assert_eq!(s.model.state().origin_resolutions(), looked, "a face was looked for again");
    }
    assert_follows(&s, 10.0, "solved again");
}

/// Cap leaves its part while Knob stays; the part must follow Post once per geometry change, not on
/// every rebuild (#45205).
#[test]
fn a_part_stays_put_when_a_joined_body_leaves_and_nothing_geometry_changes() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": "h", "body_name": "Post", "name": "FPost", "operation": "new"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Cap", "name": "FCap", "operation": "new"}),
    );
    run(&mut s, "component.from_bodies", json!({"bodies": ["Cap"]}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Cap:1", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": "Cap"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 4, "width": 4, "height": 6, "corner": [42, 2, 10], "body_name": "Knob", "name": "FKnob", "operation": "new"}),
    );
    run(&mut s, "component.activate", json!({"component": 0}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "Seat", "a": {"occurrence": "Cap:1", "face": [45, 5, 0], "x": [1, 0, 0]}, "b": {"occurrence": 0, "face": [10, 10, 10], "x": [1, 0, 0]}}),
    );
    run(&mut s, "component.move_bodies", json!({"bodies": ["Cap"], "component": 0}));
    let seated = corner(&s, "Knob");
    assert!((seated[2] - 20.0).abs() < 1e-3, "Knob should sit on the post after Cap leaves: {seated:?}");
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "12 mm"}));
    let after_h = corner(&s, "Knob");
    assert!((after_h[2] - 22.0).abs() < 1e-3, "h=12 should lift Knob once: {after_h:?}");
    run(&mut s, "parameters.add", json!({"name": "p", "expression": "1"}));
    assert_eq!(corner(&s, "Knob"), after_h, "an unused parameter must not move Knob again");
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(corner(&s, "Knob"), after_h, "Compute All must not creep Knob further");
}

/// Deleting the step that put Cap into its part must not throw Knob off the joint, then creep on
/// later rebuilds (#45205 case B).
#[test]
fn a_part_stays_put_when_the_step_that_made_it_is_deleted() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Post", "name": "FPost", "operation": "new"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Cap", "name": "FCap", "operation": "new"}),
    );
    run(&mut s, "component.from_bodies", json!({"bodies": ["Cap"]}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Cap:1", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": "Cap"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 4, "width": 4, "height": 6, "corner": [42, 2, 10], "body_name": "Knob", "name": "FKnob", "operation": "new"}),
    );
    run(&mut s, "component.activate", json!({"component": 0}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "Seat", "a": {"occurrence": "Cap:1", "face": [45, 5, 0], "x": [1, 0, 0]}, "b": {"occurrence": 0, "face": [10, 10, 10], "x": [1, 0, 0]}}),
    );
    let seated = corner(&s, "Knob");
    assert!((seated[0] - 7.0).abs() < 1e-3 && (seated[1] - 7.0).abs() < 1e-3 && (seated[2] - 20.0).abs() < 1e-3, "joined: {seated:?}");
    run(&mut s, "timeline.delete", json!({"features": ["BodyTransfer1"]}));
    let after_delete = corner(&s, "Knob");
    assert_eq!(after_delete, seated, "deleting the body transfer must leave Knob on the joint");
    run(&mut s, "parameters.add", json!({"name": "p", "expression": "1"}));
    assert_eq!(corner(&s, "Knob"), after_delete, "an unused parameter must not move Knob");
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(corner(&s, "Knob"), after_delete, "Compute All must not creep Knob");
}

/// After Cap is moved to the design, turning the body-transfer step off and on again must put Knob
/// back where it was seated, not leave it stuck wrong (#45205 follow-up in the issue).
#[test]
fn a_part_returns_after_body_transfer_is_switched_off_and_on_again() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Post", "name": "FPost", "operation": "new"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Cap", "name": "FCap", "operation": "new"}),
    );
    run(&mut s, "component.from_bodies", json!({"bodies": ["Cap"]}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Cap:1", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": "Cap"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 4, "width": 4, "height": 6, "corner": [42, 2, 10], "body_name": "Knob", "name": "FKnob", "operation": "new"}),
    );
    run(&mut s, "component.activate", json!({"component": 0}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "name": "Seat", "a": {"occurrence": "Cap:1", "face": [45, 5, 0], "x": [1, 0, 0]}, "b": {"occurrence": 0, "face": [10, 10, 10], "x": [1, 0, 0]}}),
    );
    run(&mut s, "component.move_bodies", json!({"bodies": ["Cap"], "component": 0}));
    let seated = corner(&s, "Knob");
    assert!((seated[0] - 7.0).abs() < 1e-3 && (seated[1] - 7.0).abs() < 1e-3 && (seated[2] - 20.0).abs() < 1e-3, "after Cap leaves: {seated:?}");
    run(&mut s, "timeline.suppress", json!({"features": ["BodyTransfer1"], "suppressed": true}));
    run(&mut s, "timeline.suppress", json!({"features": ["BodyTransfer1"], "suppressed": false}));
    assert_eq!(corner(&s, "Knob"), seated, "Knob must return after the transfer step is on again");
    run(&mut s, "parameters.add", json!({"name": "p", "expression": "1"}));
    assert_eq!(corner(&s, "Knob"), seated, "an unused parameter must not move Knob");
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(corner(&s, "Knob"), seated, "Compute All must not creep Knob");
}

/// `Post` goes into the component `Goal`, which stands 50 mm up and slides along z on `on`.
fn slide_post(s: &mut Session, on: Value) {
    run(s, "component.create", json!({"name": "Goal", "grounded": false}));
    run(s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [80, 0, 0], "body_name": "Shoe", "operation": "new"}));
    run(s, "component.activate", json!({"component": 0}));
    run(s, "occurrence.move", json!({"occurrence": "Goal:1", "translate": [0, 0, 50]}));
    let shoe = json!({"occurrence": "Goal:1", "face": [82.5, 2.5, 0], "x": [1, 0, 0]});
    run(s, "joint.create", json!({"type": "slider", "name": "Slide", "a": shoe, "b": on}));
    run(s, "component.move_bodies", json!({"bodies": ["Post"], "component": "Goal"}));
    assert_corners(s, [0.0, 0.0, 0.0], [5.0, 5.0, 10.0], "given away");
}

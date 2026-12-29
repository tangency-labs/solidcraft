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

use super::*;

/// Each body's name and volume, in the order of the names.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let mut got: Vec<(&str, f64)> =
        m["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap())).collect();
    got.sort_by_key(|b| b.0);
    let same = got.len() == want.len() && got.iter().zip(want).all(|(g, w)| g.0 == w.0 && rel(g.1, w.1) < 1e-9);
    assert!(same, "{when}: {got:?} against {want:?}");
}

const PIN: f64 = std::f64::consts::PI * 4.0 * 10.0;

/// #40668: `split-passed-by-copy-removed-0.72.0.sc`, saved by SolidCraft 0.72.0, is a body of two
/// parts that do not touch, 20 x 10 x 10 and 30 x 10 x 10, split by a ring of radius 2 in the longer
/// one. 0.72.0 gave the shorter part twice, as `Two` and `Two (2)`, and a Remove took `Two (2)`
/// away. Built again, and after an edit of the split, the design still has its three pieces.
#[test]
fn a_design_saved_by_0_72_0_with_the_second_copy_removed_keeps_its_three_pieces() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-passed-by-copy-removed-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Two", 2000.0), ("Two (1)", 3000.0 - PIN), ("Two (3)", PIN)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty() && !s.is_dirty(), "{said}");
    holds(&mut s, "built again", &saved);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": 4, "command": "solid.split_body", "params": {"body": "Two", "sketch": 3, "line": "ring", "extend": false}}),
    );
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "after an edit of the split", &saved);
}

/// The same design with a line added to its ring split (#28993), across the longer part only: the
/// Remove still takes the copy, not a piece of the body.
#[test]
fn a_line_added_to_a_split_saved_with_a_copy_leaves_the_copy_to_its_remove() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-passed-by-copy-removed-0.72.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "sketch.edit", json!({"sketch": 3}));
    run(&mut s, "sketch.line", json!({"points": [[25, 15], [25, 35]], "ids": ["across the longer"]}));
    run(&mut s, "sketch.finish", json!({}));
    let params = json!({"body": "Two", "sketch": 3, "line": "ring", "curves": ["across the longer"], "extend": false});
    run(&mut s, "timeline.redefine", json!({"feature": 4, "command": "solid.split_body", "params": params}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let got = volumes_of(&s, "Two");
    assert!(got.len() == 4 && got.iter().zip([PIN, 500.0, 2000.0, 2500.0 - PIN]).all(|(a, b)| rel(*a, b) < 1e-9), "{got:?}");
}

/// A split by a plane has no copy to keep, so one saved before and now given a ring gives the part
/// the ring passes by once: a plane, one straight sketch line, and the plane of a face.
#[test]
fn a_plane_split_saved_before_and_given_a_ring_gives_the_part_passed_by_once() {
    for tool in [
        json!({"plane": {"origin": [0, 0, 5], "normal": [0, 0, 1]}}),
        json!({"sketch": 3, "line": "across"}),
        json!({"tool": {"body": "Block", "point": [40, 5, 5]}, "tool_plane": true}),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Two"}));
        run(&mut s, "solid.box", json!({"length": 30, "width": 10, "height": 10, "corner": [0, 20, 0], "operation": "join", "targets": ["Two"]}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.circle.center", json!({"center": [15, 25], "radius": 2, "id": "ring"}));
        run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 35]], "ids": ["across"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [35, 0, 0], "operation": "new", "body_name": "Block"}));
        let mut params = tool.clone();
        params["body"] = json!("Two");
        let split = run(&mut s, "solid.split_body", params)["feature"].as_u64().unwrap();
        let solidcraft_doc::FeatureKind::Split { passed_by_once, .. } = &mut s.doc_mut().feature_mut(split).unwrap().kind else { panic!("a split") };
        *passed_by_once = false;
        run(
            &mut s,
            "timeline.redefine",
            json!({"feature": split, "command": "solid.split_body", "params": {"body": "Two", "sketch": 3, "line": "ring"}}),
        );
        let got = volumes_of(&s, "Two");
        assert!(got.len() == 3 && got.iter().zip([PIN, 2000.0, 3000.0 - PIN]).all(|(a, b)| rel(*a, b) < 1e-9), "{tool}: {got:?}");
    }
}

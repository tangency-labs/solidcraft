use super::*;

/// The area of body `name`, where it is shown.
fn area_of(s: &Session, name: &str) -> f64 {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().area
}

fn is(s: &Session, name: &str, want: f64, when: &str) {
    let got = area_of(s, name);
    assert!(rel(got, want) < 1e-6, "{when}: {name} {got}, not {want}");
}

fn opened(fixture: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

fn errors(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| r.error.as_ref().map(ToString::to_string)).collect()
}

/// `s` computed again from its own history alone, nothing taken from the file.
fn cold(s: &Session) -> Session {
    Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())
}

/// The rule that a flat tool of a scaled body cuts as far as it reaches, as a feature saves it.
const RULE: &str = "flat_tool_reach";

/// Whether each feature that can cut by a face saves [`RULE`], in order.
fn marks(s: &Session) -> Vec<bool> {
    let new = |f: &&solidcraft_doc::Feature| solidcraft_doc::saved_rules::of_new(&f.kind).iter().any(|r| r == RULE);
    s.doc.features.iter().filter(new).map(|f| f.rules.iter().any(|r| r == RULE)).collect()
}

/// #41906: `scaled-wall-mutual-trim-0.75.0.sc`, saved by SolidCraft 0.75.0. A square Floor 100 × 100
/// and a Wall 100 × 40 through its middle, made ten times as large and scaled by 0.1, trim each
/// other: the Floor keeps 100 × 50, the Wall 100 × 20. The Wall reached a tenth as far as a tool, so
/// 0.75.0 trimmed the Wall and left the Floor whole, saying nothing. Beside them a square Side 100 ×
/// 100 is trimmed in half by a Plate made a tenth as large and scaled by 10, which reached too far,
/// and that changes nothing.
///
/// The saved trim keeps what 0.75.0 made of it, opened, rebuilt, undone and edited (0.75.0 gives the
/// same areas after either edit). The same trim made now cuts both.
#[test]
fn a_mutual_trim_with_a_scaled_wall_saved_by_0_75_0_stays_as_it_was_and_a_new_one_trims_both() {
    let mut s = opened("scaled-wall-mutual-trim-0.75.0.sc");
    let sheets = |s: &Session, floor: f64, when: &str| {
        assert!(errors(s).is_empty(), "{when}: {:?}", errors(s));
        for (name, want) in [("Floor", floor), ("Wall", 2000.0), ("Side", 5000.0), ("Plate", 80.0)] {
            is(s, name, want, when);
        }
    };
    sheets(&s, 10000.0, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    sheets(&s, 10000.0, "rechecked");
    sheets(&cold(&s), 10000.0, "computed again");
    let again = |keep: [f64; 3]| json!({"body": "Floor", "with": "Wall", "keep": keep, "keep_with": [50, 40, 12], "extend": false, "stitch": false});
    run(&mut s, "timeline.redefine", json!({"feature": "Trim1", "command": "surface.trim", "params": again([20.0, 30.0, 0.0])}));
    sheets(&s, 10000.0, "picked again");
    sheets(&cold(&s), 10000.0, "picked again, computed again");
    run(&mut s, "timeline.edit", json!({"feature": "Trim1", "set": {"keep": [10, 60, 0]}}));
    run(&mut s, "timeline.edit", json!({"feature": "Trim2", "set": {"keep": [220, 30, 0]}}));
    sheets(&s, 10000.0, "points moved");
    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
        sheets(&s, 10000.0, "undone");
    }
    assert_eq!(marks(&s), [false, false], "saved as it was");

    run(&mut s, "timeline.delete", json!({"features": ["Trim1"]}));
    run(&mut s, "surface.trim", again([10.0, 50.0, 0.0]));
    sheets(&s, 5000.0, "made now");
    sheets(&cold(&s), 5000.0, "made now, computed again");
    assert_eq!(marks(&s).iter().filter(|m| **m).count(), 1);
}

/// #41906: `scaled-wall-extend-0.75.0.sc`, saved by SolidCraft 0.75.0. The square 0…2 × 0…2 is
/// extended from its side x = 2 up to a Wall from (3, 0.5) to (3.4, 0.4), made ten times as large and
/// scaled by 0.1. The Wall's plane, y = 0.5 − (x − 3) / 4, runs back through the square (y = 1 at x =
/// 1), so there is no right sheet up to it, and the same Wall drawn at its size is refused. As it
/// reached a tenth as far, 0.75.0 didn't see that and cut along the plane: the triangle (0, 0), (5, 0),
/// (0, 1.25), 3.125, which has lost 2 of the square's 4.
///
/// The saved one keeps that, opened, rebuilt, undone and edited (0.75.0 gives 3.125 after the edit
/// too). The same extension made now is refused.
#[test]
fn an_extension_up_to_a_scaled_wall_that_cuts_the_sheet_saved_by_0_75_0_stays_as_it_was() {
    let mut s = opened("scaled-wall-extend-0.75.0.sc");
    let flap = |s: &Session, when: &str| {
        assert!(errors(s).is_empty(), "{when}: {:?}", errors(s));
        is(s, "Flap", 3.125, when);
    };
    flap(&s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    flap(&s, "rechecked");
    flap(&cold(&s), "computed again");
    let extend = |y: f64| json!({"body": "Flap", "edges": [[2.0, y, 0.0]], "mode": "natural", "up_to": {"body": "Wall"}});
    run(&mut s, "timeline.redefine", json!({"feature": "Extend1", "command": "surface.extend", "params": extend(0.5)}));
    flap(&s, "picked again");
    flap(&cold(&s), "picked again, computed again");
    run(&mut s, "edit.undo", json!({}));
    flap(&s, "undone");
    assert_eq!(marks(&s), [false], "saved as it was");

    run(&mut s, "timeline.delete", json!({"features": ["Extend1"]}));
    is(&s, "Flap", 4.0, "the square as drawn");
    let refused = s.execute("surface.extend", &extend(1.0)).unwrap_err().to_string();
    assert!(refused.contains("cuts the surface itself"), "{refused}");
}

/// #41906: `scaled-wall-extend-past-a-leg-0.75.0.sc`, saved by SolidCraft 0.75.0. An L of 92 (a leg −4…0
/// × −20…2 and the square 0…2 × 0…2) is extended from its side x = 2 up to a wall from (2.85, 0.7) to
/// (3.15, 1.3), made 500 times as large and scaled by 0.002. The wall's plane, y = 1 + 2 (x − 3), bounds
/// the 2 added beside the square and meets the leg too, 7 away. As a tool it stopped short of the leg in
/// 0.75.0, which built 94. Made now it reaches the leg, but only what the extension adds is cut
/// (#41921), so that is 94 too.
#[test]
fn an_extension_up_to_a_scaled_wall_whose_plane_meets_a_far_leg_is_the_same_saved_and_new() {
    let mut s = opened("scaled-wall-extend-past-a-leg-0.75.0.sc");
    is(&s, "P", 94.0, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    is(&s, "P", 94.0, "rechecked");
    let again = cold(&s);
    assert!(errors(&again).is_empty(), "{:?}", errors(&again));
    is(&again, "P", 94.0, "computed again");
    run(&mut s, "timeline.delete", json!({"features": ["Extend1"]}));
    is(&s, "P", 92.0, "the L as drawn");
    run(&mut s, "surface.extend", json!({"body": "P", "edges": [[2, 1, 0]], "mode": "natural", "up_to": {"body": "B"}}));
    is(&s, "P", 94.0, "made now");
    assert_eq!(marks(&s), [true]);
}

/// The issue's steps (#41906): a wall sheet x = 500, y 400…600, scaled by 0.1 about the origin, trims
/// the square 0…100 × 0…100 to half, 5000, and splits a 100 mm cube into two of 500000.
#[test]
fn a_wall_scaled_down_trims_a_sheet_and_splits_a_body() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0], [100, 100], [0, 100]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "Square"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "W"}));
    run(&mut s, "sketch.line", json!({"points": [[500, 400], [500, 600]], "ids": ["w"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "W", "curves": ["w"], "distance": 40, "direction": "symmetric", "body_name": "Wall"}));
    run(&mut s, "solid.scale", json!({"bodies": ["Wall"], "factor": 0.1, "origin": [0, 0, 0]}));
    run(&mut s, "surface.trim", json!({"body": "Square", "tool": {"body": "Wall", "point": [50, 50, 0]}, "keep": [10, 50, 0]}));
    is(&s, "Square", 5000.0, "trimmed");
    run(&mut s, "solid.box", json!({"corner": [0, 0, -50], "length": 100, "width": 100, "height": 100, "operation": "new", "body_name": "Cube"}));
    run(&mut s, "solid.split_body", json!({"body": "Cube", "tool": {"body": "Wall", "point": [50, 50, 0]}}));
    let state = s.world_state().unwrap();
    let halves: Vec<f64> = state.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).filter(|v| *v > 1.0).collect();
    assert!(halves.len() == 2 && halves.iter().all(|v| rel(*v, 500_000.0) < 1e-9), "{halves:?}");
}

/// A trim of a new design that an edit gives a face as its tool is as new: it cuts by the whole plane
/// of a wall scaled by 0.1. One saved without the mark is refused as the release refuses it, and an
/// edit of it is judged the same way; a copy of either is as its original.
#[test]
fn an_edit_and_a_copy_keep_how_far_a_flat_tool_reaches() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0], [100, 100], [0, 100]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "Square"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "W"}));
    run(&mut s, "sketch.line", json!({"points": [[500, 400], [500, 600]], "ids": ["w"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "W", "curves": ["w"], "distance": 40, "direction": "symmetric", "body_name": "Wall"}));
    run(&mut s, "solid.scale", json!({"bodies": ["Wall"], "factor": 0.1, "origin": [0, 0, 0]}));
    let plane = json!({"origin": [30, 0, 0], "normal": [1, 0, 0]});
    run(&mut s, "surface.trim", json!({"name": "Cut", "body": "Square", "plane": plane, "keep": [10, 50, 0]}));
    is(&s, "Square", 3000.0, "by a plane");
    assert!(marks(&s).is_empty() && s.doc.features.iter().all(|f| f.rules.is_empty()));
    let by_wall = json!({"body": "Square", "tool": {"body": "Wall", "point": [50, 50, 0]}, "keep": [10, 50, 0]});
    let edit = json!({"feature": "Cut", "command": "surface.trim", "params": by_wall});
    run(&mut s, "timeline.redefine", edit.clone());
    is(&s, "Square", 5000.0, "by the wall");
    assert_eq!(marks(&s), [true]);

    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    for f in saved["features"].as_array_mut().unwrap() {
        f.as_object_mut().unwrap().remove("rules");
    }
    let mut older = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    let short = |why: &str| assert!(why.contains("ends inside the surface"), "{why}");
    short(&errors(&older).join(" "));
    short(&older.execute("timeline.redefine", &edit).unwrap_err().to_string());
    assert_eq!(marks(&older), [false]);

    // Given a plane and then the wall again, it is still as the release has it.
    let mut back = cold(&older);
    let by_plane = json!({"feature": "Cut", "command": "surface.trim", "params": {"body": "Square", "plane": plane, "keep": [10, 50, 0]}});
    run(&mut back, "timeline.redefine", by_plane);
    is(&back, "Square", 3000.0, "by a plane again");
    short(&back.execute("timeline.redefine", &edit).unwrap_err().to_string());

    for (s, mark) in [(&mut s, true), (&mut older, false)] {
        run(s, "timeline.copy", json!({"features": ["Cut"]}));
        run(s, "timeline.paste", json!({}));
        assert_eq!(marks(s), [mark, mark]);
    }
}

/// Copies reach as far as the feature they copy (#41906), whatever they are copied by and beside. New
/// is a square 10 × 10 extruded to a slope at 45° above it, a sheet drawn a hundred times as large and
/// scaled by 0.01 that covers only its middle: 10 · 10 · 60 = 6000 up to the slope's plane, which
/// 0.75.0 refuses. Older, saved without the rule, is one extruded to a sheet drawn at its size: 3000.
/// 0.75.0 makes the same copies where the slope is drawn at its size.
#[test]
fn copies_of_an_extrude_to_a_scaled_face_reach_as_far_as_it_does() {
    let mut s = Session::default();
    let (h, k) = (0.5f64.sqrt(), 0.01);
    let low = [(5.0 - 2.0 * h) / k, 3.0 / k, (60.0 - 2.0 * h) / k];
    for (name, plane, at) in [
        ("Slope", json!({"origin": low, "x_dir": [h, 0, h], "y_dir": [0, 1, 0]}), 4.0 / k),
        ("Roof", json!({"origin": [190, -10, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}), 30.0),
    ] {
        let sketch = format!("S{name}");
        run(&mut s, "sketch.create", json!({"plane": plane, "name": sketch}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [at, 0], [at, at], [0, at]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": sketch, "body_name": name}));
    }
    run(&mut s, "solid.scale", json!({"bodies": ["Slope"], "factor": k, "origin": [0, 0, 0]}));
    for (name, x, to) in [("Older", 200, [205, 5, 30]), ("New", 0, [5, 5, 60])] {
        let sketch = format!("S{name}");
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": sketch}));
        run(&mut s, "sketch.line", json!({"points": [[x, 0], [x + 10, 0], [x + 10, 10], [x, 10]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"name": name, "sketch": sketch, "to": to, "extend_to_face": true, "operation": "new"}));
    }
    assert_eq!(marks(&s), [true, true]);
    let older = s.doc.features.iter().find(|f| f.name == "Older").unwrap().id;
    s.doc_mut().feature_mut(older).unwrap().rules.clear();
    let mut s = cold(&s);
    assert_eq!(marks(&s), [false, true]);

    let solids = |s: &Session, older: usize, new: usize, when: &str| {
        for (s, how) in [(s, ""), (&cold(s), ", computed again")] {
            assert!(errors(s).is_empty(), "{when}{how}: {:?}", errors(s));
            let state = s.world_state().unwrap();
            let solid = state.bodies.iter().filter(|b| b.body.open_edge_count().unwrap() == 0);
            let mut volumes: Vec<f64> = solid.map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
            volumes.sort_by(f64::total_cmp);
            let want = [vec![3000.0; older], vec![6000.0; new]].concat();
            assert!(volumes.len() == want.len() && volumes.iter().zip(&want).all(|(a, b)| rel(*a, *b) < 1e-6), "{when}{how}: {volumes:?}");
        }
    };
    solids(&s, 1, 1, "extruded");
    let pattern = |name: &str, of: &[&str], y: i32| json!({"name": name, "features": of, "dir1": [0, 1, 0], "count1": 2, "spacing1": y});
    let mirror = |name: &str, of: &[&str], x: i32| json!({"name": name, "features": of, "plane": {"origin": [x, 0, 0], "normal": [1, 0, 0]}});
    run(&mut s, "solid.pattern.rectangular", pattern("P", &["Older", "New"], 50));
    solids(&s, 2, 2, "a pattern of an older and a new one");
    run(&mut s, "solid.mirror", mirror("M", &["Older", "New"], -50));
    solids(&s, 3, 3, "a mirror of them");
    run(&mut s, "solid.pattern.rectangular", pattern("PP", &["P"], 200));
    solids(&s, 4, 4, "a pattern of the pattern");
    run(&mut s, "solid.mirror", mirror("MP", &["P"], -1000));
    solids(&s, 5, 5, "a mirror of the pattern");
    run(&mut s, "solid.pattern.rectangular", pattern("PM", &["M"], 1000));
    solids(&s, 6, 6, "a pattern of the mirror");
    run(&mut s, "timeline.suppress", json!({"feature": "Older", "suppressed": true}));
    solids(&s, 0, 6, "the older one suppressed");
}

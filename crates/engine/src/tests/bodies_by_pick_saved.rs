use super::*;

/// The bodies' names with their area and where they start along x, in the order the model holds them.
fn shown(s: &mut Session) -> Vec<(String, f64, f64)> {
    let m = run(s, "inspect.measure", json!({}));
    let round = |v: &Value| (v.as_f64().unwrap() * 1e3).round() / 1e3;
    let bodies = m["bodies"].as_array().unwrap().iter();
    bodies.map(|b| (b["name"].as_str().unwrap().to_string(), round(&b["area_mm2"]), round(&b["bbox"]["min"][0]))).collect()
}

/// The names of the bodies there are with where each starts along x.
fn at(s: &mut Session) -> Vec<(String, f64)> {
    shown(s).into_iter().map(|(name, _, x)| (name, x)).collect()
}

fn are(want: &[(&str, f64)]) -> Vec<(String, f64)> {
    want.iter().map(|(name, x)| (name.to_string(), *x)).collect()
}

fn marked(s: &Session) -> Vec<&str> {
    s.doc.features.iter().filter(|f| f.names_by_pick).map(|f| f.name.as_str()).collect()
}

fn failing(s: &Session) -> Vec<(String, String)> {
    s.model.results.iter().filter_map(|r| Some((r.name.clone(), r.error.clone()?))).collect()
}

/// Three circles of radius 5 at x = 0, 20 and 40 in sketch `Layout`, the profile of each picked.
fn three_circles(s: &mut Session) -> Value {
    run(s, "sketch.create", json!({"name": "Layout", "plane": "XY"}));
    for (id, x) in [("a", 0), ("b", 20), ("c", 40)] {
        run(s, "sketch.circle.center", json!({"center": [x, 0], "radius": 5, "id": id, "sketch": "Layout"}));
    }
    run(s, "sketch.finish", json!({}));
    json!([{"point": [0, 0]}, {"point": [20, 0]}, {"point": [40, 0]}])
}

/// `bodies-by-pick-0.74.0.sc`, saved by SolidCraft 0.74.0, holds
/// - `PinPad`, three circles picked and the second deleted since, with a step that lifts `Pin (2)`,
///   the third pin;
/// - `PadPad`, three rectangles picked of which two touch, with a step that lifts `Pad (2)`;
/// - `Tops`, three faces picked of which two are one face since, with a step that lifts `Top (2)`;
/// - `PostPad`, three circles picked, with nothing missing.
///
/// #42077: the first three name their bodies as they did there, whatever is built again. Opening
/// marks nothing. The first command marks the last one alone, and undo takes the mark back.
#[test]
fn a_design_with_a_body_missing_since_0_74_0_keeps_its_names() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/bodies-by-pick-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.settle_recheck(true), Vec::<String>::new());
    assert!(!s.is_dirty());
    assert_eq!(marked(&s), Vec::<&str>::new());
    let saved = shown(&mut s);
    let names: Vec<&str> = saved.iter().map(|(name, ..)| name.as_str()).collect();
    for name in ["Pin", "Pin (2)", "Pad", "Pad (2)", "Top", "Top (2)", "Post", "Post (2)", "Post (3)"] {
        assert!(names.contains(&name), "{names:?}");
    }
    assert!(!names.iter().any(|n| ["Pin (3)", "Pad (3)", "Top (3)"].contains(n)), "{names:?}");

    let file = s.doc.features.clone();
    run(&mut s, "parameters.add", json!({"name": "spare", "expression": "1 mm"}));
    assert_eq!(marked(&s), ["PostPad"]);
    assert_eq!(shown(&mut s), saved);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(marked(&s), Vec::<&str>::new());
    assert_eq!(s.doc.features, file, "undo leaves the design as its file has it");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(marked(&s), ["PostPad"]);

    // Every feature built from nothing.
    let mut afresh = solidcraft_doc::Model::new();
    afresh.evaluate(&s.doc);
    assert!(afresh.results.iter().all(|r| r.error.is_none()));
    let built: Vec<String> = afresh.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(built, names);

    // An edit of each leaves the names, and the later steps on the bodies they lifted.
    for pad in ["PinPad", "PadPad"] {
        run(&mut s, "timeline.edit", json!({"feature": pad, "set": {"extent.distance": "9 mm"}}));
    }
    assert_eq!(marked(&s), ["PostPad"]);
    assert_eq!(failing(&s), []);
    let places: Vec<(String, f64)> = saved.iter().map(|(name, _, x)| (name.clone(), *x)).collect();
    assert_eq!(at(&mut s), places);
    let low = |s: &Session, name: &str| s.model.state().body(name).unwrap().body.exact_bounds().unwrap().min.z;
    for (name, z) in [("Pin", 0.0), ("Pin (2)", 10.0), ("Pad", 0.0), ("Pad (2)", 10.0), ("Top", 10.0), ("Top (2)", 50.0)] {
        assert!((low(&s, name) - z).abs() < 1e-6, "{name}: {}", low(&s, name));
    }

    // The one with nothing missing keeps its names from now on.
    run(&mut s, "sketch.delete", json!({"sketch": "Posts", "entities": ["b"]}));
    let posts: Vec<(String, f64)> = at(&mut s).into_iter().filter(|(name, _)| name.starts_with("Post")).collect();
    assert_eq!(posts, are(&[("Post", -3.0), ("Post (3)", 44.0)]));
}

/// The same design, where the first edit is made in the edit window, also with a parameter added while
/// it is open: OK takes it, and undo gives back the design without the mark.
#[test]
fn the_first_edit_of_a_design_of_0_74_0_may_be_in_the_edit_window() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/bodies-by-pick-0.74.0.sc");
    for feature in ["PinPad", "PostPad"] {
        for parameter in [false, true] {
            let mut s = Session::default();
            run(&mut s, "doc.open", json!({"path": path}));
            assert_eq!(s.settle_recheck(true), Vec::<String>::new());
            let saved = at(&mut s);
            // As the window opens: a copy, and a roll back to before the feature without an undo step.
            let original = s.scratch();
            let undo = std::mem::take(&mut s.undo);
            let position = s.doc.feature_index(s.doc.find_feature(feature).unwrap().id).unwrap();
            run(&mut s, "timeline.roll_to", json!({"position": position}));
            s.undo = undo;
            let source = s.scratch();
            if parameter {
                run(&mut s, "parameters.add", json!({"name": "spare", "expression": "1 mm"}));
            }
            let edit = ("timeline.edit".to_string(), json!({"feature": feature, "set": {"extent.distance": "9 mm"}}));
            let done = s.scratch().compute_editor_commands(&[edit], &source, original).unwrap();
            s.accept_commands(done).unwrap();
            assert_eq!(s.doc.marker, None);
            assert_eq!(marked(&s), ["PostPad"], "{feature}");
            assert_eq!(failing(&s), []);
            assert_eq!(at(&mut s), saved, "{feature}");
            for _ in 0..=usize::from(parameter) {
                run(&mut s, "edit.undo", json!({}));
            }
            assert_eq!(marked(&s), Vec::<&str>::new(), "{feature}");
            assert_eq!(at(&mut s), saved, "{feature}");
        }
    }
}

/// The same design, where the first command is the one that drops a body: the set with nothing missing
/// keeps its names, the others count theirs, and undo takes the mark back.
#[test]
fn the_first_command_on_a_design_of_0_74_0_may_drop_a_body() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/bodies-by-pick-0.74.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let (file, saved) = (s.doc.features.clone(), at(&mut s));
    run(&mut s, "sketch.delete", json!({"sketch": "Posts", "entities": ["b"]}));
    assert_eq!(marked(&s), ["PostPad"]);
    let left: Vec<(String, f64)> = saved.iter().filter(|(name, _)| name != "Post (2)").cloned().collect();
    assert_eq!(at(&mut s), left);
    assert_eq!(s.doc.find_feature("PostPad").unwrap().body_names, ["Post", "Post (2)", "Post (3)"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.features, file);
    assert_eq!(at(&mut s), saved);
}

/// The same with the sketch opened for it, as in the window: while it is open the Extrude after it is
/// not built.
#[test]
fn a_circle_deleted_in_the_open_sketch_of_a_design_of_0_74_0_leaves_the_names() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/bodies-by-pick-0.74.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let (file, saved) = (s.doc.features.clone(), at(&mut s));
    // Opened and left without a change: nothing to undo, no mark.
    run(&mut s, "sketch.edit", json!({"sketch": "Posts"}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!((s.doc.features.clone(), s.undo.len()), (file.clone(), 0));

    run(&mut s, "sketch.edit", json!({"sketch": "Posts"}));
    run(&mut s, "sketch.delete", json!({"entities": ["b"]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(marked(&s), ["PostPad"]);
    let left: Vec<(String, f64)> = saved.iter().filter(|(name, _)| name != "Post (2)").cloned().collect();
    assert_eq!(at(&mut s), left);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.features, file);
    assert_eq!(at(&mut s), saved);
}

/// Cancel puts the design back without the mark, and the next edit sets it.
#[test]
fn a_cancelled_sketch_leaves_a_design_of_0_74_0_unmarked() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/bodies-by-pick-0.74.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let (file, saved) = (s.doc.features.clone(), at(&mut s));
    run(&mut s, "sketch.edit", json!({"sketch": "Posts"}));
    run(&mut s, "sketch.delete", json!({"entities": ["b"]}));
    run(&mut s, "sketch.cancel", json!({}));
    assert_eq!(s.doc.features, file);
    assert_eq!(at(&mut s), saved);
    run(&mut s, "sketch.delete", json!({"sketch": "Posts", "entities": ["b"]}));
    let left: Vec<(String, f64)> = saved.iter().filter(|(name, _)| name != "Post (2)").cloned().collect();
    assert_eq!(at(&mut s), left);
}

/// A new sketch in such a design can be cancelled, and an edit that sets a value to what it is leaves
/// the design as its file has it, without an undo step.
#[test]
fn a_command_that_changes_nothing_leaves_a_design_of_0_74_0_unmarked() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/bodies-by-pick-0.74.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let (file, saved) = (s.doc.clone(), at(&mut s));
    run(&mut s, "timeline.suppress", json!({"feature": "PostPad", "suppressed": false}));
    assert_eq!((marked(&s), s.undo.len()), (Vec::new(), 0));
    assert!(!s.is_dirty());
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [90, 90], "radius": 1}));
    run(&mut s, "sketch.cancel", json!({}));
    assert_eq!(s.doc.features.len(), file.features.len());
    assert_eq!(at(&mut s), saved);
    while !s.undo.is_empty() {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(s.doc.features, file.features);
}

/// A body renamed by the first command of such a design stays hidden.
#[test]
fn a_hidden_body_of_a_design_of_0_74_0_stays_hidden_under_its_new_name() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/bodies-by-pick-0.74.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "browser.visibility", json!({"items": ["Pin (2)", "Post (2)"], "visible": false}));
    assert_eq!(marked(&s), Vec::<&str>::new());
    // A later step lifts the first body by its name, none is on the second.
    for (body, name) in [("Pin (2)", "Bolt"), ("Post (2)", "Stud")] {
        run(&mut s, "body.rename", json!({"body": body, "name": name}));
        assert_eq!(marked(&s), ["PostPad"]);
        assert!(s.visibility.hidden_bodies.iter().any(|b| b == name), "{:?}", s.visibility);
        assert_eq!(failing(&s), []);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(marked(&s), Vec::<&str>::new());
        assert!(s.visibility.hidden_bodies.iter().any(|b| b == body), "{:?}", s.visibility);
    }
}

/// The first command of an older design that drops a body tells which steps fail for it: the one on the
/// body that is gone, not the one on a later body.
#[test]
fn the_first_edit_of_an_older_design_names_the_step_that_lost_its_body() {
    let mut s = Session::default();
    let profiles = three_circles(&mut s);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Layout", "profiles": profiles, "distance": 10, "operation": "new", "body_name": "Pin", "name": "Pins"}),
    );
    run(&mut s, "solid.move", json!({"bodies": ["Pin (2)"], "translate": [0, 0, 7], "name": "Second"}));
    run(&mut s, "solid.move", json!({"bodies": ["Pin (3)"], "translate": [0, 0, 7], "name": "Third"}));
    // As a release without the mark saved it.
    let pins = s.doc.find_feature("Pins").unwrap().id;
    s.doc_mut().feature_mut(pins).unwrap().names_by_pick = false;
    s.refresh();
    run(&mut s, "sketch.edit", json!({"sketch": "Layout"}));
    run(&mut s, "sketch.delete", json!({"entities": ["b"]}));
    let reply = run(&mut s, "sketch.finish", json!({}));
    let named: Vec<&str> = reply["failing"].as_array().unwrap().iter().map(|f| f["feature"].as_str().unwrap()).collect();
    assert_eq!(named, ["Second"]);
    assert_eq!(at(&mut s), are(&[("Pin", -5.0), ("Pin (3)", 35.0)]));
}

/// The design of #42077: three pins of one Extrude, the middle one removed, then its circle deleted.
/// The pin at x = 40 stays `Pin (3)`, and the Remove says that it has nothing to remove.
#[test]
fn a_pin_whose_circle_is_deleted_leaves_the_others_their_names() {
    let mut s = Session::default();
    let profiles = three_circles(&mut s);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Layout", "profiles": profiles, "distance": 10, "operation": "new", "body_name": "Pin", "name": "Pins"}),
    );
    assert_eq!(marked(&s), ["Pins"]);
    run(&mut s, "solid.remove", json!({"bodies": ["Pin (2)"], "name": "Gone"}));
    let before = are(&[("Pin", -5.0), ("Pin (3)", 35.0)]);
    assert_eq!(at(&mut s), before);
    run(&mut s, "sketch.delete", json!({"sketch": "Layout", "entities": ["b"]}));
    assert_eq!(at(&mut s), before);
    let errors = failing(&s);
    assert!(matches!(errors.as_slice(), [(name, why)] if name == "Gone" && why.contains("Pin (2)")), "{errors:?}");
    // The names stored are still those of the picks.
    let stored = |s: &Session| s.doc.find_feature("Pins").unwrap().body_names.clone();
    assert_eq!(stored(&s), ["Pin", "Pin (2)", "Pin (3)"]);
    // A body renamed while another is missing takes the name in its own place.
    run(&mut s, "body.rename", json!({"body": "Pin (3)", "name": "Last"}));
    assert_eq!(stored(&s), ["Pin", "Pin (2)", "Last"]);
    assert_eq!(at(&mut s), are(&[("Pin", -5.0), ("Last", 35.0)]));
    for _ in 0..2 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(at(&mut s), before);
    assert_eq!(failing(&s), []);
}

/// The same for a Patch.
#[test]
fn a_fill_whose_circle_is_deleted_leaves_the_others_their_names() {
    let mut s = Session::default();
    let profiles = three_circles(&mut s);
    run(&mut s, "surface.patch", json!({"sketch": "Layout", "profiles": profiles, "body_name": "Fill", "name": "Fills"}));
    assert_eq!(marked(&s), ["Fills"]);
    run(&mut s, "sketch.delete", json!({"sketch": "Layout", "entities": ["b"]}));
    assert_eq!(at(&mut s), are(&[("Fill", -5.0), ("Fill (3)", 35.0)]));
}

/// The same for an Extract Faces, where a parameter makes two of the faces one, and back.
#[test]
fn a_face_that_joins_another_leaves_the_later_ones_their_names() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "step", "expression": "2 mm"}));
    for (x, height, name) in [(0, "10 mm", "Stair"), (10, "10 mm + step", "Middle"), (20, "20 mm", "Right")] {
        run(&mut s, "solid.box", json!({"corner": [x, 0, 0], "length": 10, "width": 10, "height": height, "body_name": name}));
    }
    run(&mut s, "solid.combine", json!({"target": "Stair", "tools": ["Middle", "Right"], "operation": "join"}));
    let faces = json!([[5, 5, 10], [15, 5, 12], [25, 5, 20]]);
    run(&mut s, "surface.unstitch", json!({"body": "Stair", "faces": faces, "body_name": "Top", "name": "Tops"}));
    assert_eq!(marked(&s), ["Tops"]);
    let tops = |s: &mut Session| -> Vec<(String, f64)> { at(s).into_iter().filter(|(name, _)| name.starts_with("Top")).collect() };
    let three = are(&[("Top", 0.0), ("Top (2)", 10.0), ("Top (3)", 20.0)]);
    assert_eq!(tops(&mut s), three);
    run(&mut s, "parameters.change", json!({"name": "step", "expression": "0 mm"}));
    assert_eq!(tops(&mut s), are(&[("Top", 0.0), ("Top (3)", 20.0)]));
    run(&mut s, "parameters.change", json!({"name": "step", "expression": "2 mm"}));
    assert_eq!(tops(&mut s), three);
}

/// Three rectangles along x, from 3 to `3 + wide`, from 10 to 20 and from 40 to 50, each picked: with
/// `wide` at 7 mm the first two touch and are one body.
fn three_pads(wide: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "wide", "expression": wide}));
    run(&mut s, "sketch.create", json!({"name": "Layout", "plane": "XY"}));
    for (from, to) in [(3, 8), (10, 20), (40, 50)] {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [from, 3], "p1": [to, 13]}));
    }
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "horizontal", "value": "3"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "vertical", "value": "3"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "length", "value": "wide"}));
    run(&mut s, "sketch.finish", json!({}));
    let profiles = json!([{"point": [5, 5]}, {"point": [15, 5]}, {"point": [45, 5]}]);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Layout", "profiles": profiles, "distance": 5, "operation": "new", "body_name": "Pad", "name": "Pads"}),
    );
    s
}

/// A pick that comes to touch another leaves the third body its name, and has its own again when the
/// two part.
#[test]
fn a_pad_that_grows_into_another_leaves_the_third_its_name() {
    let mut s = three_pads("5 mm");
    assert_eq!(marked(&s), ["Pads"]);
    let apart = are(&[("Pad", 3.0), ("Pad (2)", 10.0), ("Pad (3)", 40.0)]);
    assert_eq!(at(&mut s), apart);
    run(&mut s, "parameters.change", json!({"name": "wide", "expression": "7 mm"}));
    assert_eq!(at(&mut s), are(&[("Pad", 3.0), ("Pad (3)", 40.0)]));
    run(&mut s, "parameters.change", json!({"name": "wide", "expression": "5 mm"}));
    assert_eq!(at(&mut s), apart);
}

/// In a design with configurations a feature that counts its bodies goes on counting: another row may
/// have merged two of its picks, with later steps on the names it has there. One made now is marked.
#[test]
fn a_design_with_configurations_marks_only_what_is_made_in_it() {
    let mut s = three_pads("5 mm");
    run(&mut s, "config.configure", json!({"params": ["wide"]}));
    run(&mut s, "config.row", json!({"name": "Apart", "values": {"param:wide": "5 mm"}}));
    run(&mut s, "config.row", json!({"name": "Joined", "values": {"param:wide": "7 mm"}}));
    // As a release without the mark saved it.
    let pads = s.doc.find_feature("Pads").unwrap().id;
    s.doc_mut().feature_mut(pads).unwrap().names_by_pick = false;
    s.refresh();
    run(&mut s, "parameters.add", json!({"name": "spare", "expression": "1 mm"}));
    assert_eq!(marked(&s), Vec::<&str>::new());
    run(&mut s, "config.activate", json!({"row": "Joined"}));
    assert_eq!(marked(&s), Vec::<&str>::new());
    assert_eq!(at(&mut s), are(&[("Pad", 3.0), ("Pad (2)", 40.0)]));
    run(&mut s, "config.activate", json!({"row": "Apart"}));
    let profiles = json!([{"point": [5, 5]}, {"point": [15, 5]}, {"point": [45, 5]}]);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Layout", "profiles": profiles, "distance": -5, "operation": "new", "body_name": "Foot", "name": "Feet"}),
    );
    assert_eq!(marked(&s), ["Feet"]);
}

/// A feature marked in a design with configurations keeps its mark when a lost pick is taken off the list.
#[test]
fn a_marked_feature_keeps_its_mark_in_a_design_with_configurations() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "wide", "expression": "5 mm"}));
    let profiles = three_circles(&mut s);
    run(&mut s, "config.configure", json!({"params": ["wide"]}));
    run(&mut s, "config.row", json!({"name": "Other", "values": {"param:wide": "7 mm"}}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Layout", "profiles": profiles, "distance": 10, "operation": "new", "body_name": "Pin", "name": "Pins"}),
    );
    assert_eq!(marked(&s), ["Pins"]);
    run(&mut s, "sketch.delete", json!({"sketch": "Layout", "entities": ["b"]}));
    run(&mut s, "timeline.edit", json!({"feature": "Pins", "set": {"profiles": [{"point": [0, 0]}, {"point": [40, 0]}]}}));
    assert_eq!(marked(&s), ["Pins"]);
    run(&mut s, "sketch.delete", json!({"sketch": "Layout", "entities": ["a"]}));
    assert_eq!(at(&mut s), are(&[("Pin (3)", 35.0)]));
}

/// Picks that touch from the start are one body, and the bodies are counted as before.
#[test]
fn pads_that_touch_from_the_start_are_counted() {
    let mut s = three_pads("7 mm");
    assert_eq!(marked(&s), Vec::<&str>::new());
    assert_eq!(at(&mut s), are(&[("Pad", 3.0), ("Pad (2)", 40.0)]));
}

/// With one pin missing, an edit that takes its lost pick off the list leaves the others their names.
#[test]
fn taking_the_lost_pick_off_the_list_leaves_the_others_their_names() {
    let mut s = Session::default();
    let profiles = three_circles(&mut s);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Layout", "profiles": profiles, "distance": 10, "operation": "new", "body_name": "Pin", "name": "Pins"}),
    );
    run(&mut s, "sketch.delete", json!({"sketch": "Layout", "entities": ["b"]}));
    let two = are(&[("Pin", -5.0), ("Pin (3)", 35.0)]);
    assert_eq!(at(&mut s), two);
    run(&mut s, "timeline.edit", json!({"feature": "Pins", "set": {"profiles": [{"point": [0, 0]}, {"point": [40, 0]}]}}));
    assert_eq!(at(&mut s), two);
    assert_eq!(marked(&s), ["Pins"]);
}

/// A copy of an Extrude with a pin missing, and of a step on a later pin: the copied step is on the
/// copy of that pin.
#[test]
fn a_pasted_step_stays_on_its_pin_while_another_is_missing() {
    let mut s = Session::default();
    let profiles = three_circles(&mut s);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Layout", "profiles": profiles, "distance": 10, "operation": "new", "body_name": "Pin", "name": "Pins"}),
    );
    run(&mut s, "solid.move", json!({"bodies": ["Pin (3)"], "translate": [0, 0, 7], "name": "Lift"}));
    run(&mut s, "sketch.delete", json!({"sketch": "Layout", "entities": ["b"]}));
    run(&mut s, "timeline.copy", json!({"features": ["Layout", "Pins", "Lift"]}));
    run(&mut s, "timeline.paste", json!({}));
    assert_eq!(failing(&s), []);
    let boxes: Vec<_> = s.model.state().bodies.iter().map(|b| b.body.exact_bounds().unwrap().min).collect();
    assert_eq!(boxes.len(), 4);
    // The pins at one end are on the ground and those at the other lifted, the copies as the others.
    let lifted: Vec<bool> = boxes.iter().map(|low| low.z > 6.9).collect();
    assert_eq!(lifted, [false, true, false, true], "{boxes:?}");
}

/// Names given with an edit that takes a lost pick off the list are kept.
#[test]
fn names_given_with_new_picks_are_kept() {
    let mut s = Session::default();
    let profiles = three_circles(&mut s);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Layout", "profiles": profiles, "distance": 10, "operation": "new", "body_name": "Pin", "name": "Pins"}),
    );
    run(&mut s, "sketch.delete", json!({"sketch": "Layout", "entities": ["b"]}));
    // Also where one is the name the lost pin had.
    for last in ["Last", "Pin (2)"] {
        let set = json!({"profiles": [{"point": [0, 0]}, {"point": [40, 0]}], "body_names": ["First", last]});
        run(&mut s, "timeline.edit", json!({"feature": "Pins", "set": set}));
        assert_eq!(at(&mut s), are(&[("First", -5.0), (last, 35.0)]));
        run(&mut s, "edit.undo", json!({}));
    }
}

/// In a run of edits that evaluates once, an edit of the picks reads which of them the edits before it
/// left without a body.
#[test]
fn an_edit_of_the_picks_reads_the_edits_left_before_it() {
    let mut s = Session::default();
    for (x, height, name) in [(0, 10, "Stair"), (10, 12, "Middle"), (20, 20, "Right")] {
        run(&mut s, "solid.box", json!({"corner": [x, 0, 0], "length": 10, "width": 10, "height": height, "body_name": name, "name": name}));
    }
    run(&mut s, "solid.combine", json!({"target": "Stair", "tools": ["Middle", "Right"], "operation": "join"}));
    let faces = json!([[5, 5, 10], [15, 5, 12], [25, 5, 20]]);
    run(&mut s, "surface.unstitch", json!({"body": "Stair", "faces": faces, "body_name": "Top", "name": "Tops"}));
    s.set_defer_edit_refreshes(true);
    run(&mut s, "timeline.edit", json!({"feature": "Middle", "set": {"height": "10 mm"}}));
    s.set_defer_edit_refreshes(false);
    run(&mut s, "timeline.edit", json!({"feature": "Tops", "set": {"faces": [[5, 5, 10], [25, 5, 20]]}}));
    let tops: Vec<(String, f64)> = at(&mut s).into_iter().filter(|(name, _)| name.starts_with("Top")).collect();
    assert_eq!(tops, are(&[("Top", 0.0), ("Top (3)", 20.0)]));
}

/// The edit window sends the picks still there, and with a changed Body Name the stored names of all
/// the old ones: the lost pin's name goes to no other pin.
#[test]
fn a_new_name_in_the_edit_window_leaves_the_lost_name_out() {
    let mut s = Session::default();
    let profiles = three_circles(&mut s);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "Layout", "profiles": profiles, "distance": 10, "operation": "new", "body_name": "Pin", "name": "Pins"}),
    );
    run(&mut s, "sketch.delete", json!({"sketch": "Layout", "entities": ["b"]}));
    // With a fourth pin picked in the same edit too.
    run(&mut s, "sketch.circle.center", json!({"center": [60, 0], "radius": 5, "id": "d", "sketch": "Layout"}));
    let places = [0, 40, 60];
    for (count, want) in [(2, vec![("First", -5.0), ("Pin (3)", 35.0)]), (3, vec![("First", -5.0), ("Pin (3)", 35.0), ("First (3)", 55.0)])] {
        let picks: Vec<Value> = places[..count].iter().map(|x| json!({"point": [x, 0]})).collect();
        let params = json!({
            "sketch": "Layout", "profiles": picks, "distance": 10, "operation": "new",
            "body_name": "First", "body_names": ["Pin (2)", "Pin (3)"],
        });
        run(&mut s, "timeline.redefine", json!({"feature": "Pins", "command": "solid.extrude", "params": params}));
        assert_eq!(at(&mut s), are(&want), "{count}");
        run(&mut s, "edit.undo", json!({}));
    }
}

/// With the first pin lost, a name given for the first body goes to the first pin there is.
#[test]
fn a_new_first_name_goes_to_the_first_pin_left() {
    for (picks, names, want) in
        [(vec![20, 40], json!(["Pin (2)", "Pin (3)"]), vec![("First", 15.0), ("Pin (3)", 35.0)]), (vec![40], Value::Null, vec![("First", 35.0)])]
    {
        let mut s = Session::default();
        let profiles = three_circles(&mut s);
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "Layout", "profiles": profiles, "distance": 10, "operation": "new", "body_name": "Pin", "name": "Pins"}),
        );
        run(&mut s, "sketch.delete", json!({"sketch": "Layout", "entities": ["a"]}));
        let picks: Vec<Value> = picks.iter().map(|x| json!({"point": [x, 0]})).collect();
        let mut params = json!({"sketch": "Layout", "profiles": picks, "distance": 10, "operation": "new", "body_name": "First"});
        if !names.is_null() {
            params["body_names"] = names;
        }
        run(&mut s, "timeline.redefine", json!({"feature": "Pins", "command": "solid.extrude", "params": params}));
        assert_eq!(at(&mut s), are(&want));
    }
}

/// With the first pin lost, the pins left keep their names, their material and the step on one of them
/// when the edit window takes one out, swaps them or adds one, without a new name.
#[test]
fn pins_picked_in_another_order_keep_their_names_while_one_is_missing() {
    for picks in [vec![40], vec![40, 20], vec![20, 40], vec![40, 20, 60]] {
        let mut s = Session::default();
        let profiles = three_circles(&mut s);
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "Layout", "profiles": profiles, "distance": 10, "operation": "new", "body_name": "Pin", "name": "Pins"}),
        );
        run(&mut s, "material.assign", json!({"bodies": ["Pin (2)"], "material": "Steel"}));
        run(&mut s, "material.assign", json!({"bodies": ["Pin (3)"], "material": "Brass"}));
        run(&mut s, "solid.move", json!({"bodies": ["Pin (3)"], "translate": [0, 0, 7], "name": "Lift"}));
        run(&mut s, "sketch.delete", json!({"sketch": "Layout", "entities": ["a"]}));
        run(&mut s, "sketch.circle.center", json!({"center": [60, 0], "radius": 5, "id": "d", "sketch": "Layout"}));
        assert_eq!(at(&mut s), are(&[("Pin (2)", 15.0), ("Pin (3)", 35.0)]));
        let profiles: Vec<Value> = picks.iter().map(|x| json!({"point": [x, 0]})).collect();
        let params = json!({"sketch": "Layout", "profiles": profiles, "distance": 10, "operation": "new"});
        run(&mut s, "timeline.redefine", json!({"feature": "Pins", "command": "solid.extrude", "params": params}));
        let bodies = at(&mut s);
        assert_eq!(bodies.len(), picks.len(), "{picks:?}: {bodies:?}");
        for (name, x) in &bodies {
            let low = s.model.state().body(name).unwrap().body.exact_bounds().unwrap().min.z;
            let material = s.doc.body_material(name);
            match *x {
                15.0 => assert_eq!((name.as_str(), material.as_str(), low > 6.9), ("Pin (2)", "Steel", false), "{picks:?}"),
                35.0 => assert_eq!((name.as_str(), material.as_str(), low > 6.9), ("Pin (3)", "Brass", true), "{picks:?}"),
                // The new pin has a name none of the others had.
                _ => assert!(!["Pin", "Pin (2)", "Pin (3)"].contains(&name.as_str()), "{picks:?}: {name}"),
            }
        }
        assert_eq!(failing(&s), [], "{picks:?}");
    }
}

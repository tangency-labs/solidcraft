#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use crate::{Sel, Session};
use cad_geom::det::DetMath;
use serde_json::{Value, json};

#[track_caller]
fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

/// Three placed components and a body in the design; the placements' ids.
fn parts(s: &mut Session) -> Vec<u64> {
    let mut placed = Vec::new();
    for (k, name) in ["LED1", "LED2", "USB"].into_iter().enumerate() {
        placed.push(run(s, "component.create", json!({"name": name}))["occurrence"].as_u64().unwrap());
        run(s, "solid.box", json!({"length": 5, "width": 5, "height": 2, "corner": [10.0 * k as f64, 0, 0]}));
        run(s, "component.activate", json!({"component": 0}));
    }
    run(s, "solid.box", json!({"length": 40, "width": 30, "height": 2, "corner": [0, 20, 0], "body_name": "Board"}));
    placed
}

/// #18716: several components and a body, selected, are kept under a name that says what it
/// holds; applying it selects them all again, with a component deleted since skipped.
#[test]
fn a_saved_selection_selects_its_items_again() {
    let mut s = crate::session();
    let placed = parts(&mut s);
    s.selection = placed.iter().map(|o| Sel::Occurrence { path: vec![*o] }).chain([Sel::Body { name: "Board".into() }]).collect();
    let saved = run(&mut s, "named_selection.save", json!({}));
    assert_eq!(saved["selection"], "Selection1 – 3 components, 1 body");
    assert_eq!(saved["count"], 4);
    let wanted = s.selection.clone();
    run(&mut s, "select.clear", json!({}));
    let applied = run(&mut s, "named_selection.apply", json!({"selection": "Selection1 – 3 components, 1 body"}));
    assert_eq!((applied["selected"].as_u64(), applied["skipped"].as_u64()), (Some(4), Some(0)));
    assert_eq!(s.selection, wanted);
    // A component deleted since is skipped; the rest are still selected.
    run(&mut s, "selection.delete", json!({"items": [{"type": "occurrence", "path": [placed[2]]}]}));
    let applied = run(&mut s, "named_selection.apply", json!({"selection": "Selection1 – 3 components, 1 body"}));
    assert_eq!((applied["selected"].as_u64(), applied["skipped"].as_u64()), (Some(3), Some(1)));
}

/// Update, rename and delete change the design and undo; the selections survive a save and
/// reopen; names are checked.
#[test]
fn named_selections_update_rename_delete_undo_and_are_saved() {
    let mut s = crate::session();
    let placed = parts(&mut s);
    let two: Vec<Value> = placed[..2].iter().map(|o| json!({"type": "occurrence", "path": [o]})).collect();
    run(&mut s, "named_selection.save", json!({"name": "LEDs", "items": two}));
    assert!(s.execute("named_selection.save", &json!({"name": "LEDs", "items": [{"type": "body", "name": "Board"}]})).is_err(), "names are unique");
    assert!(s.execute("named_selection.save", &json!({})).is_err(), "nothing selected, nothing to keep");
    s.selection = placed.iter().map(|o| Sel::Occurrence { path: vec![*o] }).collect();
    assert_eq!(run(&mut s, "named_selection.update", json!({"selection": "LEDs"}))["count"], 3);
    run(&mut s, "named_selection.rename", json!({"selection": "LEDs", "name": "  Front panel  "}));
    assert_eq!(s.doc.named_selections[0].name, "Front panel");
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.named_selections, s.doc.named_selections);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.named_selections[0].name, "LEDs", "rename undoes");
    run(&mut s, "named_selection.delete", json!({"selection": "LEDs"}));
    assert!(s.doc.named_selections.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.named_selections.len(), 1, "delete undoes");
    let listed = run(&mut s, "named_selection.list", json!({}));
    assert_eq!(listed["selections"][0]["items"].as_array().map(Vec::len), Some(3));
    assert!(s.execute("named_selection.apply", &json!({"selection": "nope"})).is_err());
}

/// An item is kept as it is given, so one a design file can't hold (a number past the file's
/// range, values nested too deep) is refused with why: kept, it left a design that could not be
/// saved. Undoing the refusal is not needed: nothing was kept.
#[test]
fn an_item_a_design_file_cannot_hold_is_refused() {
    let mut s = crate::session();
    parts(&mut s);
    let mut deep = json!(1);
    for _ in 0..70 {
        deep = json!([deep]);
    }
    for (item, why) in [
        (json!({"type": "face", "body": "Board", "index": 0, "point": [2e9, 0, 0]}), "1e9"),
        (json!({"type": "body", "name": "Board", "note": -1e300}), "1e9"),
        (json!({"type": "body", "name": "Board", "note": deep}), "nested"),
    ] {
        for command in ["named_selection.save", "named_selection.update"] {
            let p = if command == "named_selection.update" {
                run(&mut s, "named_selection.save", json!({"name": "Kept", "items": [{"type": "body", "name": "Board"}]}));
                json!({"selection": "Kept", "items": [item.clone()]})
            } else {
                json!({"name": "Far", "items": [item.clone()]})
            };
            let done = s.execute(command, &p);
            let saved = solidcraft_io::write_design(&s.doc);
            assert!(saved.is_ok(), "{command} {item}: the design still saves: {:?}", saved.err());
            let e = done.unwrap_err().to_string();
            assert!(e.contains(why), "{command} {item}: {e}");
            s.doc_mut().named_selections.clear();
        }
    }
    let near = json!({"type": "face", "body": "Board", "index": 0, "point": [1e9, 0, 0]});
    run(&mut s, "named_selection.save", json!({"name": "Near", "items": [near]}));
    assert!(solidcraft_io::write_design(&s.doc).is_ok(), "a number at the file's limit is kept");
}

/// A default name says what the selection holds, faces and edges included, and follows an
/// update; a typed name stays.
#[test]
fn default_names_count_faces_and_edges_and_follow_an_update() {
    let mut s = crate::session();
    let placed = parts(&mut s);
    let faces = json!([
        {"type": "face", "body": "Board", "index": 0},
        {"type": "face", "body": "Board", "index": 1},
        {"type": "edge", "body": "Board", "index": 0}
    ]);
    assert_eq!(run(&mut s, "named_selection.save", json!({"items": faces}))["selection"], "Selection1 – 2 faces, 1 edge");
    let two = json!([{"type": "occurrence", "path": [placed[0]]}, {"type": "occurrence", "path": [placed[1]]}]);
    let updated = run(&mut s, "named_selection.update", json!({"selection": "Selection1 – 2 faces, 1 edge", "items": two}));
    assert_eq!(updated["selection"], "Selection1 – 2 components");
    run(&mut s, "named_selection.rename", json!({"selection": "Selection1 – 2 components", "name": "LEDs"}));
    let body = json!([{"type": "body", "name": "Board"}]);
    assert_eq!(run(&mut s, "named_selection.update", json!({"selection": "LEDs", "items": body}))["selection"], "LEDs");
}

/// A saved face is found again by its persistent name after a fillet renumbers the body's faces,
/// and a renamed body keeps its place in a saved selection; a typed name survives an update.
#[test]
fn saved_faces_follow_edits_and_bodies_follow_renames() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "select.set", json!({"items": [{"type": "face", "body": "Block", "point": [5.0, 5.0, 10.0]}, {"type": "body", "name": "Block"}]}));
    let saved = run(&mut s, "named_selection.save", json!({"name": "Selection7 – Top"}));
    assert_eq!(saved["count"], 2);
    let kept = s.doc.named_selections[0].items[0].clone();
    let top = kept["name"].as_str().expect("the face keeps its name").to_string();
    let index_before = kept["index"].as_u64();
    let face_name = |s: &Session| -> Option<String> {
        let st = s.world_state().ok()?;
        s.selection.iter().find_map(|x| match x {
            Sel::Face { body, index, .. } => st.body(body).and_then(|b| solidcraft_doc::naming::face_names(b).get(*index).cloned()),
            _ => None,
        })
    };
    // Fillet all four vertical edges: the body gains faces and its faces are numbered anew.
    let edges: Vec<Value> = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]].iter().map(|[x, y]| json!([x, y, 5.0])).collect();
    run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 1.0, "body": "Block"}));
    let applied = run(&mut s, "named_selection.apply", json!({"selection": "Selection7 – Top"}));
    assert_eq!((applied["selected"].as_u64(), applied["skipped"].as_u64()), (Some(2), Some(0)), "{applied}");
    assert_eq!(face_name(&s).as_deref(), Some(top.as_str()), "the same face, saved index {index_before:?}");
    // The body renamed, then its old name given to another body: the selection follows the
    // renamed one.
    run(&mut s, "body.rename", json!({"body": "Block", "name": "Housing"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [30, 0, 0], "body_name": "Block"}));
    let applied = run(&mut s, "named_selection.apply", json!({"selection": "Selection7 – Top"}));
    assert_eq!((applied["selected"].as_u64(), applied["skipped"].as_u64()), (Some(2), Some(0)), "{applied}");
    assert!(s.selection.contains(&Sel::Body { name: "Housing".into() }), "{:?}", s.selection);
    assert!(!s.selection.contains(&Sel::Body { name: "Block".into() }), "{:?}", s.selection);
    assert_eq!(face_name(&s).as_deref(), Some(top.as_str()));
    // A typed name in the default's shape is not a default name: an update keeps it.
    let updated = run(&mut s, "named_selection.update", json!({"selection": "Selection7 – Top", "items": [{"type": "body", "name": "Housing"}]}));
    assert_eq!(updated["selection"], "Selection7 – Top");
}

/// A name typed in the exact shape of a default name ("Selection7 – 2 faces", saved holding two
/// faces) is still the user's: an update keeps it. A name SolidCraft made follows the update, and
/// stops following once the user renames the selection.
#[test]
fn a_typed_name_that_looks_like_a_default_stays_on_update() {
    let mut s = crate::session();
    parts(&mut s);
    let faces = json!([{"type": "face", "body": "Board", "index": 0}, {"type": "face", "body": "Board", "index": 1}]);
    run(&mut s, "named_selection.save", json!({"name": "Selection7 – 2 faces", "items": faces}));
    let body = json!([{"type": "body", "name": "Board"}]);
    assert_eq!(
        run(&mut s, "named_selection.update", json!({"selection": "Selection7 – 2 faces", "items": body}))["selection"],
        "Selection7 – 2 faces"
    );
    assert!(!s.doc.named_selections[0].generated);
    let made = run(&mut s, "named_selection.save", json!({"items": faces}))["selection"].as_str().unwrap().to_string();
    assert!(s.doc.named_selections[1].generated, "{made}");
    let followed = run(&mut s, "named_selection.update", json!({"selection": made, "items": body}))["selection"].as_str().unwrap().to_string();
    assert!(followed.ends_with("– 1 body"), "{followed}");
    run(&mut s, "named_selection.rename", json!({"selection": followed, "name": "Selection2 – 1 body!"}));
    run(&mut s, "named_selection.rename", json!({"selection": "Selection2 – 1 body!", "name": followed}));
    assert_eq!(run(&mut s, "named_selection.update", json!({"selection": followed, "items": faces}))["selection"], followed, "renamed by the user");
}

/// A face or edge given by only its index or only a point is completed and named when saved, so
/// after a fillet renumbers the body's faces the same ones are selected again.
#[test]
fn partial_face_and_edge_picks_follow_edits() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "select.set", json!({"items": [{"type": "face", "body": "Block", "point": [5.0, 5.0, 0.0]}]}));
    let Some(Sel::Face { index: bottom, .. }) = s.selection.first().cloned() else { panic!("{:?}", s.selection) };
    let items = json!([
        {"type": "face", "body": "Block", "point": [5.0, 5.0, 10.0]},
        {"type": "face", "body": "Block", "index": bottom},
        {"type": "edge", "body": "Block", "point": [5.0, 0.0, 10.0]}
    ]);
    run(&mut s, "named_selection.save", json!({"name": "Picks", "items": items}));
    let names: Vec<Option<String>> = s.doc.named_selections[0].items.iter().map(|it| it["name"].as_str().map(str::to_string)).collect();
    assert!(names.iter().all(Option::is_some), "each pick keeps its name: {names:?}");
    let edges: Vec<Value> = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]].iter().map(|[x, y]| json!([x, y, 5.0])).collect();
    run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 1.0, "body": "Block"}));
    let applied = run(&mut s, "named_selection.apply", json!({"selection": "Picks"}));
    assert_eq!((applied["selected"].as_u64(), applied["skipped"].as_u64()), (Some(3), Some(0)), "{applied}");
    let st = s.world_state().unwrap();
    let b = st.body("Block").unwrap();
    let (faces, edge_names) = (solidcraft_doc::naming::face_names(b), solidcraft_doc::naming::edge_names(b));
    let now: Vec<Option<String>> = s
        .selection
        .iter()
        .map(|x| match x {
            Sel::Face { index, .. } => faces.get(*index).cloned(),
            Sel::Edge { index, .. } => edge_names.get(*index).cloned(),
            _ => None,
        })
        .collect();
    assert_eq!(now, names, "the same faces and edge after the fillet");
    assert!(s.execute("named_selection.save", &json!({"items": [{"type": "face", "body": "Block", "index": 999}]})).is_err(), "no such face");
}

/// A saved face that an edit moved off its saved point is selected with a point that picks it
/// again by itself. The block 10 x 10 x 10, its length `L`: each face across it (top, bottom,
/// front, back) saved at x = 8, then `L` made 5. Each face now ends at x = 5, where it meets the
/// +x side; its nearest point to the saved one, (5, y, z), is on that shared edge, where a pick
/// finds either face. The point selected lies inside the face, and picking it alone selects the
/// same face.
#[test]
fn a_saved_face_moved_off_its_point_is_selected_by_a_point_that_picks_it_again() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": "L", "width": 10, "height": 10, "body_name": "Block"}));
    let faces = [("top", [8.0, 5.0, 10.0]), ("bottom", [8.0, 5.0, 0.0]), ("front", [8.0, 0.0, 5.0]), ("back", [8.0, 10.0, 5.0])];
    for (what, at) in faces {
        let items = json!([{"type": "face", "body": "Block", "point": at}]);
        run(&mut s, "named_selection.save", json!({"name": what, "items": items}));
    }
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "5 mm"}));
    let face_name = |s: &Session| -> Option<(String, [f64; 3])> {
        let st = s.world_state().ok()?;
        s.selection.iter().find_map(|x| match x {
            Sel::Face { body, index, point } => {
                st.body(body).and_then(|b| solidcraft_doc::naming::face_names(b).get(*index).cloned()).map(|n| (n, [point.x, point.y, point.z]))
            }
            _ => None,
        })
    };
    for (what, _) in faces {
        let saved = s.doc.named_selections.iter().find(|x| x.name == what).and_then(|x| x.items[0]["name"].as_str()).unwrap().to_string();
        let applied = run(&mut s, "named_selection.apply", json!({"selection": what}));
        assert_eq!(applied["selected"].as_u64(), Some(1), "{what}: {applied}");
        let (name, point) = face_name(&s).unwrap();
        assert_eq!(name, saved, "{what}");
        assert!(point[0] < 5.0 - 1e-3, "{what}: the point {point:?} is on the edge at x = 5");
        run(&mut s, "select.set", json!({"items": [{"type": "face", "body": "Block", "point": point}]}));
        assert_eq!(face_name(&s).map(|(n, _)| n), Some(saved), "{what}: picked again at {point:?}");
    }
}

/// A saved body that is deleted (the feature that made it removed from the timeline), its name
/// then given to another body: applying skips it rather than selecting the other body.
#[test]
fn a_deleted_body_is_not_replaced_by_one_given_its_name() {
    let mut s = crate::session();
    parts(&mut s);
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [60, 0, 0], "body_name": "Spare"}));
    let items = json!([{"type": "body", "name": "Board"}, {"type": "face", "body": "Board", "point": [20.0, 35.0, 2.0]}]);
    run(&mut s, "named_selection.save", json!({"name": "Board", "items": items}));
    let made_by = s.world_state().unwrap().body("Board").unwrap().feature;
    run(&mut s, "timeline.delete", json!({"feature": made_by.to_string()}));
    run(&mut s, "body.rename", json!({"body": "Spare", "name": "Board"}));
    let applied = run(&mut s, "named_selection.apply", json!({"selection": "Board"}));
    assert_eq!((applied["selected"].as_u64(), applied["skipped"].as_u64()), (Some(0), Some(2)), "{applied} {:?}", s.selection);
    // Undo brings the body back, and with it the selection.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    let applied = run(&mut s, "named_selection.apply", json!({"selection": "Board"}));
    assert_eq!((applied["selected"].as_u64(), applied["skipped"].as_u64()), (Some(2), Some(0)), "{applied}");
}

/// A saved pattern copy that a lower count removes, its name then given to another copy of the
/// same pattern (made by the same feature): applying skips it rather than selecting that copy.
/// Undo brings the copy back, and with it the selection.
#[test]
fn a_removed_pattern_copy_is_not_replaced_by_a_copy_given_its_name() {
    let mut s = crate::session();
    let names = |s: &Session| -> Vec<String> { s.model.state().bodies.iter().map(|b| b.name.clone()).collect() };
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "3", "unit": ""}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Base"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 30}));
    assert_eq!(names(&s), ["Base", "Base (2)", "Base (3)"]);
    run(&mut s, "named_selection.save", json!({"name": "Third", "items": [{"type": "body", "name": "Base (3)"}]}));
    run(&mut s, "parameters.change", json!({"name": "n", "expression": "2"}));
    run(&mut s, "body.rename", json!({"body": "Base (2)", "name": "Base (3)"}));
    let applied = run(&mut s, "named_selection.apply", json!({"selection": "Third"}));
    assert_eq!((applied["selected"].as_u64(), applied["skipped"].as_u64()), (Some(0), Some(1)), "{applied} {:?}", s.selection);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    let applied = run(&mut s, "named_selection.apply", json!({"selection": "Third"}));
    assert_eq!((applied["selected"].as_u64(), applied["skipped"].as_u64()), (Some(1), Some(0)), "{applied}");
    assert_eq!(s.selection, [Sel::Body { name: "Base (3)".into() }]);
}

/// A saved feature or construction plane whose feature is deleted: applying skips it and reports
/// it, rather than counting a selection of something that is not in the design.
#[test]
fn a_deleted_feature_is_skipped_not_selected() {
    let mut s = crate::session();
    parts(&mut s);
    let made_by = s.world_state().unwrap().body("Board").unwrap().feature;
    let items = json!([{"type": "feature", "id": made_by}, {"type": "body", "name": "Board"}]);
    run(&mut s, "named_selection.save", json!({"name": "Both", "items": items}));
    let applied = run(&mut s, "named_selection.apply", json!({"selection": "Both"}));
    assert_eq!((applied["selected"].as_u64(), applied["skipped"].as_u64()), (Some(2), Some(0)), "{applied}");
    run(&mut s, "timeline.delete", json!({"feature": made_by.to_string()}));
    let applied = run(&mut s, "named_selection.apply", json!({"selection": "Both"}));
    assert_eq!((applied["selected"].as_u64(), applied["skipped"].as_u64()), (Some(0), Some(2)), "{applied} {:?}", s.selection);
}

/// Applying a selection whose items are all gone leaves nothing selected, also in the Select All scope:
/// the whole-body scope that command sets does not stay in force behind a reply of 0 selected.
#[test]
fn applying_a_selection_of_gone_items_ends_the_select_all_scope() {
    let mut s = crate::session();
    parts(&mut s);
    let made_by = s.world_state().unwrap().body("Board").unwrap().feature;
    run(&mut s, "named_selection.save", json!({"name": "Gone soon", "items": [{"type": "feature", "id": made_by}]}));
    run(&mut s, "timeline.delete", json!({"feature": made_by.to_string()}));
    // The scope Select All sets on a design too large to list its bodies.
    s.selection_all_bodies = true;
    assert!(s.all_bodies_selected());
    let applied = run(&mut s, "named_selection.apply", json!({"selection": "Gone soon"}));
    assert_eq!((applied["selected"].as_u64(), applied["skipped"].as_u64()), (Some(0), Some(1)), "{applied}");
    assert!(!s.all_bodies_selected() && !s.has_selection());
}

/// A selection can be saved only from items `named_selection.apply` can select again.
#[test]
fn a_selection_is_saved_only_from_items_that_can_be_selected() {
    let mut s = crate::session();
    parts(&mut s);
    for item in [json!({"type": "nonsense"}), json!({"type": "body", "name": "NoSuchBody"}), json!({"type": "occurrence", "path": [999_999]})] {
        let saved = s.execute("named_selection.save", &json!({"name": "Bad", "items": [item]}));
        assert!(saved.is_err(), "saved {item}: {saved:?}");
    }
    assert!(s.doc.named_selections.is_empty());
    // Update keeps the same rule, and a refused update leaves the stored items alone.
    run(&mut s, "named_selection.save", json!({"name": "Good", "items": [{"type": "body", "name": "Board"}]}));
    let kept = s.doc.named_selections[0].items.clone();
    let updated = s.execute("named_selection.update", &json!({"selection": "Good", "items": [{"type": "body", "name": "NoSuchBody"}]}));
    assert!(updated.is_err(), "updated to {updated:?}");
    assert_eq!(s.doc.named_selections[0].items, kept);
}

/// A drawing item is kept only while `select.set` would take it, as every other item is: one of
/// a drawing that is not open, or an object it has not got, is refused on save and update. It was
/// stored, and applying it then skipped it.
#[test]
fn a_drawing_item_is_saved_only_when_its_object_is_in_the_open_drawing() {
    let mut s = crate::session();
    let item = json!({"type": "drawing", "drawing": solidcraft_doc::ids::encode(1), "object": solidcraft_doc::ids::encode(1)});
    let saved = s.execute("named_selection.save", &json!({"name": "Sheet", "items": [item]}));
    assert!(saved.is_err(), "saved {item} with no drawing open: {saved:?}");
    assert!(s.doc.named_selections.is_empty());
    // With a drawing open, its own object is kept, and a number that is no object of it is not.
    run(&mut s, "solid.box", json!({"length": 100, "width": 80, "height": 20, "body_name": "Plate"}));
    run(&mut s, "drawing.create", json!({}));
    let front = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [140, 180]}))["view"].clone();
    let drawing = s.open_drawing.unwrap();
    let front = solidcraft_doc::ids::decode(front.as_str().unwrap()).unwrap();
    let item =
        |object: u64| json!({"type": "drawing", "drawing": solidcraft_doc::ids::encode(drawing), "object": solidcraft_doc::ids::encode(object)});
    run(&mut s, "named_selection.save", json!({"name": "Sheet", "items": [item(front)]}));
    let refused = s.execute("named_selection.save", &json!({"name": "Other", "items": [item(front + 100_000)]}));
    assert!(refused.is_err(), "saved an object the drawing has not got: {refused:?}");
    let updated = s.execute("named_selection.update", &json!({"selection": "Sheet", "items": [item(front + 100_000)]}));
    assert!(updated.is_err(), "updated to an object the drawing has not got: {updated:?}");
    assert_eq!(s.doc.named_selections.len(), 1);
}

/// A block 40 x 30 x 20 and the middles of its four top edges: front and back 40 mm long, left
/// and right 30 mm.
const FRONT: [f64; 3] = [20.0, 0.0, 20.0];
const BACK: [f64; 3] = [20.0, 30.0, 20.0];
const LEFT: [f64; 3] = [0.0, 15.0, 20.0];

fn block() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    s
}

fn edges(points: &[[f64; 3]]) -> Value {
    points.iter().map(|p| json!({"type": "edge", "body": "Block", "point": p})).collect()
}

/// The volume of `body` is `expected`, to the last digits of a double. A chamfer of 2 mm on a
/// square edge of length `l` takes a prism off, ½ · 2 · 2 · l.
fn has_volume(s: &Session, body: &str, expected: f64) {
    let volume = s.model.state().body(body).unwrap().volume().unwrap();
    assert!((volume - expected).abs() < 1e-6, "{volume}, not {expected}");
}

/// A chamfer of 2 mm that takes its edges from "Rim"; its reply.
fn chamfer_rim(s: &mut Session) -> Value {
    run(s, "solid.chamfer", json!({"edges": {"selection": "Rim"}, "distance": 2, "name": "Bevel"}))
}

fn link(s: &Session) -> Option<&str> {
    s.doc.find_feature("Bevel").unwrap().pick_selection.as_deref()
}

/// The table of #40203: a chamfer follows its named selection. 40 · 30 · 20 = 24,000; one 40 mm
/// edge takes 80 off, the opposite one 80 more. The change of the selection and the rebuild are
/// one undo step, and the link is saved.
#[test]
fn a_chamfer_follows_its_named_selection_in_one_undo_step() {
    let mut s = block();
    has_volume(&s, "Block", 24_000.0);
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": edges(&[FRONT])}));
    chamfer_rim(&mut s);
    has_volume(&s, "Block", 23_920.0);
    let updated = run(&mut s, "named_selection.update", json!({"selection": "Rim", "items": edges(&[BACK]), "add": true}));
    assert_eq!(updated["count"], 2, "the edge the chamfer cut away stays: {updated}");
    assert_eq!(updated["rebuilt"][0]["name"], "Bevel", "{updated}");
    assert!(updated.get("warnings").is_none(), "{updated}");
    has_volume(&s, "Block", 23_840.0);
    run(&mut s, "edit.undo", json!({}));
    has_volume(&s, "Block", 23_920.0);
    assert_eq!(s.doc.named_selections[0].items.len(), 1);
    run(&mut s, "edit.redo", json!({}));
    has_volume(&s, "Block", 23_840.0);
    // Saved, opened and built again: the same body, and the link still works.
    let mut again = crate::session();
    *again.doc_mut() = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    again.refresh();
    has_volume(&again, "Block", 23_840.0);
    assert_eq!(link(&again), Some("Rim"));
    let front = s.doc.named_selections[0].items[0].clone();
    run(&mut again, "named_selection.update", json!({"selection": "Rim", "items": [front.clone()]}));
    has_volume(&again, "Block", 23_920.0);
    // The same edge added again changes nothing.
    let same = run(&mut again, "named_selection.update", json!({"selection": "Rim", "items": [front], "add": true}));
    assert!(same.get("rebuilt").is_none(), "{same}");
    assert_eq!(same["count"], 1);
    has_volume(&again, "Block", 23_920.0);
}

/// Every feature that uses the selection is rebuilt, a later one on the model the earlier one
/// left. Two blocks' worth of rounds: a fillet of radius 2 takes (4 − π) off each millimetre.
#[test]
fn a_fillet_follows_its_named_selection_and_every_user_is_rebuilt() {
    let mut s = block();
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": edges(&[FRONT])}));
    run(&mut s, "solid.fillet", json!({"edges": {"selection": "Rim"}, "radius": 2, "name": "Round"}));
    let per_mm = 4.0 - std::f64::consts::PI;
    has_volume(&s, "Block", 24_000.0 - 40.0 * per_mm);
    run(&mut s, "timeline.suppress", json!({"feature": "Round", "suppressed": true}));
    chamfer_rim(&mut s);
    let updated = run(&mut s, "named_selection.update", json!({"selection": "Rim", "items": edges(&[BACK]), "add": true}));
    let rebuilt: Vec<&str> = updated["rebuilt"].as_array().unwrap().iter().filter_map(|f| f["name"].as_str()).collect();
    assert_eq!(rebuilt, ["Round", "Bevel"], "{updated}");
    has_volume(&s, "Block", 23_840.0);
    run(&mut s, "timeline.suppress", json!({"feature": "Bevel", "suppressed": true}));
    run(&mut s, "timeline.suppress", json!({"feature": "Round", "suppressed": false}));
    has_volume(&s, "Block", 24_000.0 - 80.0 * per_mm);
}

/// Renaming a selection keeps the link and rebuilds nothing. Deleting it turns the edges into
/// normal picks and says which feature had them.
#[test]
fn a_renamed_selection_stays_linked_and_a_deleted_one_leaves_normal_picks() {
    let mut s = block();
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": edges(&[FRONT, BACK])}));
    chamfer_rim(&mut s);
    let listed = run(&mut s, "named_selection.list", json!({}));
    assert_eq!(listed["selections"][0]["used_by"][0]["name"], "Bevel", "{listed}");
    s.refresh();
    run(&mut s, "named_selection.rename", json!({"selection": "Rim", "name": "Top rim"}));
    assert_eq!(link(&s), Some("Top rim"));
    assert_eq!(s.model.last_recomputed, 0, "a new name builds nothing anew");
    s.refresh();
    assert_eq!(s.model.last_recomputed, 0, "nor does the next evaluation");
    let deleted = run(&mut s, "named_selection.delete", json!({"selection": "Top rim"}));
    assert_eq!(deleted["unlinked"][0]["name"], "Bevel", "{deleted}");
    assert_eq!(link(&s), None);
    has_volume(&s, "Block", 23_840.0);
    run(&mut s, "timeline.edit", json!({"feature": "Bevel", "set": {"distance": "1 mm"}}));
    // ½ · 1 · 1 · 40 off each edge.
    has_volume(&s, "Block", 23_960.0);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(link(&s), Some("Top rim"), "undo links it again");
}

/// An edge of a feature that comes after the one using the selection is refused with the item
/// and that feature named, and nothing changes; so is the chamfer moved before the feature that
/// makes one of its edges.
#[test]
fn an_edge_made_later_in_the_timeline_is_refused_with_why() {
    let mut s = block();
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": edges(&[FRONT])}));
    chamfer_rim(&mut s);
    // Rounds the upright edge at the back left corner: the round's top edge is new.
    run(&mut s, "solid.fillet", json!({"edges": [[0, 30, 10]], "radius": 5, "name": "Corner"}));
    let before = s.doc.clone();
    let r = 5.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let refused = s.execute("named_selection.update", &json!({"selection": "Rim", "items": edges(&[[r, 30.0 - r, 20.0]]), "add": true}));
    let why = refused.unwrap_err().to_string();
    assert!(why.contains("`Bevel`") && why.contains("item 2") && why.contains("`Corner`"), "{why}");
    assert_eq!(s.doc.named_selections, before.named_selections);
    assert_eq!(s.doc.features, before.features);
    // A new chamfer, after the round, may use it.
    run(&mut s, "named_selection.save", json!({"name": "Arc", "items": edges(&[[r, 30.0 - r, 20.0]])}));
    run(&mut s, "solid.chamfer", json!({"edges": {"selection": "Arc"}, "distance": 1, "tangent_chain": false, "name": "Late"}));
    let error = |s: &Session, name: &str| s.model.result(s.doc.find_feature(name).unwrap().id).unwrap().error.clone();
    assert_eq!(error(&s, "Late"), None);
    let corner = s.doc.feature_index(s.doc.find_feature("Corner").unwrap().id).unwrap();
    let moved = s.execute("timeline.reorder", &json!({"feature": "Late", "position": corner}));
    let why = moved.map_or_else(|e| e.to_string(), |_| error(&s, "Late").unwrap_or_default());
    assert!(why.contains("`Corner`"), "{why}");
}

/// Edges of the selection that are gone are skipped, with a warning that counts them. A step cut
/// along the back, 10 x 10 x 40 = 4,000, takes the back top edge away: 20,000 with the front
/// edge's 80 off. Without the step both edges are there again.
#[test]
fn lost_edges_of_a_selection_are_skipped_and_counted() {
    let mut s = block();
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 20, 10], "operation": "cut", "name": "Step"}));
    run(&mut s, "timeline.suppress", json!({"feature": "Step", "suppressed": true}));
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": edges(&[FRONT, BACK])}));
    run(&mut s, "named_selection.save", json!({"name": "Rear", "items": edges(&[BACK])}));
    chamfer_rim(&mut s);
    has_volume(&s, "Block", 23_840.0);
    let result = |s: &Session, name: &str| {
        let r = s.model.result(s.doc.find_feature(name).unwrap().id).unwrap();
        (r.error.clone(), r.warning.clone().unwrap_or_default())
    };
    run(&mut s, "timeline.suppress", json!({"feature": "Step", "suppressed": false}));
    has_volume(&s, "Block", 19_920.0);
    let (error, warning) = result(&s, "Bevel");
    assert_eq!(error, None);
    assert!(warning.contains("1 of the 2 edges"), "{warning}");
    // A new feature takes what is left, and says so; one with nothing left is refused.
    let rear = s.execute("solid.chamfer", &json!({"edges": {"selection": "Rear"}, "distance": 1})).unwrap_err().to_string();
    assert!(rear.contains("none of the 1 edge"), "{rear}");
    run(&mut s, "timeline.suppress", json!({"feature": "Step", "suppressed": true}));
    has_volume(&s, "Block", 23_840.0);
    assert_eq!(result(&s, "Bevel"), (None, String::new()));
    // All of them gone: the body is as it was before the feature.
    let back = s.doc.named_selections[1].items.clone();
    run(&mut s, "named_selection.update", json!({"selection": "Rim", "items": back}));
    has_volume(&s, "Block", 23_920.0);
    run(&mut s, "timeline.suppress", json!({"feature": "Step", "suppressed": false}));
    has_volume(&s, "Block", 20_000.0);
    let (error, warning) = result(&s, "Bevel");
    assert_eq!(error, None);
    assert!(warning.contains("none of the 1 edge"), "{warning}");
}

/// Unlinked while one of its edges is gone, a chamfer keeps its body: the picks it is left with
/// are the edges that are there.
#[test]
fn deleting_a_selection_with_a_lost_edge_keeps_the_body() {
    let mut s = block();
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 20, 10], "operation": "cut", "name": "Step"}));
    run(&mut s, "timeline.suppress", json!({"feature": "Step", "suppressed": true}));
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": edges(&[FRONT, BACK])}));
    chamfer_rim(&mut s);
    run(&mut s, "timeline.suppress", json!({"feature": "Step", "suppressed": false}));
    // Also with the history rolled back before the chamfer.
    for marker in [json!({}), json!({"position": 2})] {
        run(&mut s, "timeline.rollback", marker);
        run(&mut s, "named_selection.delete", json!({"selection": "Rim"}));
        run(&mut s, "timeline.rollback", json!({}));
        has_volume(&s, "Block", 19_920.0);
        let r = s.model.result(s.doc.find_feature("Bevel").unwrap().id).unwrap();
        assert_eq!((r.error.clone(), r.warning.clone()), (None, None));
        while s.doc.named_selections.is_empty() {
            run(&mut s, "edit.undo", json!({}));
        }
        run(&mut s, "timeline.rollback", json!({}));
    }
}

/// What a fillet or chamfer can't take from a selection is refused with why.
#[test]
fn a_selection_a_blend_cannot_use_is_refused_with_why() {
    let mut s = block();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "body_name": "Other"}));
    let face = json!({"type": "face", "body": "Block", "point": [20, 15, 20]});
    let other = json!({"type": "edge", "body": "Other", "point": [62.5, 0, 5]});
    let front = edges(&[FRONT])[0].clone();
    run(&mut s, "named_selection.save", json!({"name": "Mixed", "items": [front, face]}));
    run(&mut s, "named_selection.save", json!({"name": "Two", "items": [front, other]}));
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": [front]}));
    for (params, why) in [
        (json!({"edges": {"selection": "Mixed"}, "radius": 1}), "item 2 of named selection `Mixed` is a face"),
        (json!({"edges": {"selection": "Two"}, "radius": 1}), "on 2 bodies, `Block`, `Other`"),
        (json!({"edges": {"selection": "Nope"}, "radius": 1}), "no named selection `Nope`"),
        (json!({"edges": {"selection": 5}, "radius": 1}), "must be the name"),
        (json!({"edges": {"selection": "Rim"}, "radius": 1, "body": "Other"}), "`body` is `Other`"),
        (json!({"edges": {"selection": "Rim"}, "radius": 1, "edge_radii": [1], "tangent_chain": false}), "`edge_radii`"),
    ] {
        let e = s.execute("solid.fillet", &params).unwrap_err().to_string();
        assert!(e.contains(why), "{params}: {e}");
    }
    assert_eq!(s.doc.features.len(), 2);
}

/// Editing the feature keeps the link while its edges are the selection's; picks in their place,
/// or `pick_selection: null`, end it. The stored fields don't make a link.
#[test]
fn an_edit_keeps_the_link_until_other_edges_are_given() {
    let mut s = block();
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": edges(&[FRONT])}));
    chamfer_rim(&mut s);
    let redefine =
        |s: &mut Session, params: Value| run(s, "timeline.redefine", json!({"feature": "Bevel", "command": "solid.chamfer", "params": params}));
    redefine(&mut s, json!({"edges": {"selection": "Rim"}, "distance": 1}));
    has_volume(&s, "Block", 23_980.0);
    run(&mut s, "timeline.edit", json!({"feature": "Bevel", "set": {"distance": "2 mm"}}));
    has_volume(&s, "Block", 23_920.0);
    assert_eq!(link(&s), Some("Rim"));
    for (set, why) in [(json!({"edges": {"selection": "Rim"}}), "timeline.redefine"), (json!({"pick_selection": "Other"}), "timeline.redefine")] {
        let e = s.execute("timeline.edit", &json!({"feature": "Bevel", "set": set})).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
    }
    run(&mut s, "timeline.edit", json!({"feature": "Bevel", "set": {"pick_selection": null}}));
    assert_eq!(link(&s), None);
    has_volume(&s, "Block", 23_920.0);
    // Linked again, by a redefine with the selection, then given picks.
    redefine(&mut s, json!({"edges": {"selection": "Rim"}, "distance": 2}));
    assert_eq!(link(&s), Some("Rim"));
    redefine(&mut s, json!({"edges": [LEFT], "distance": 2}));
    assert_eq!(link(&s), None);
    // ½ · 2 · 2 · 30 off the left edge.
    has_volume(&s, "Block", 23_940.0);
}

/// A selection made in the world works for a feature in a component that is moved and turned,
/// and a copy of the component has the edges as normal picks.
#[test]
fn a_linked_chamfer_works_in_a_placed_component() {
    let mut s = crate::session();
    let made = run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    // A quarter turn about Z, then 100 along X: (x, y, z) shows at (100 − y, x, z).
    let matrix = [0.0, -1.0, 0.0, 100.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    run(&mut s, "occurrence.ground", json!({"occurrence": made["occurrence"], "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": made["occurrence"], "space": "local", "to_matrix": matrix}));
    let shown = |[x, y, z]: [f64; 3]| [100.0 - y, x, z];
    let body = s.world_state().unwrap().bodies[0].name.clone();
    let item = |p| json!({"type": "edge", "body": body, "point": shown(p)});
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": [item(FRONT)]}));
    chamfer_rim(&mut s);
    has_volume(&s, "Block", 23_920.0);
    run(&mut s, "named_selection.update", json!({"selection": "Rim", "items": [item(BACK)], "add": true}));
    has_volume(&s, "Block", 23_840.0);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.paste_new", json!({"component": made["component"]}));
    let links: Vec<_> = s.doc.features.iter().filter(|f| f.kind.kind_key() == "chamfer").map(|f| f.pick_selection.as_deref()).collect();
    assert_eq!(links, [Some("Rim"), None]);
}

/// A selection changed while the history is rolled back before the feature that uses it still
/// reaches it: rolled forward, the feature has the new edges.
#[test]
fn a_change_behind_the_history_marker_reaches_the_feature() {
    let mut s = block();
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": edges(&[FRONT])}));
    chamfer_rim(&mut s);
    run(&mut s, "timeline.rollback", json!({"position": 1}));
    run(&mut s, "named_selection.update", json!({"selection": "Rim", "items": edges(&[FRONT, BACK])}));
    has_volume(&s, "Block", 24_000.0);
    run(&mut s, "timeline.rollback", json!({}));
    has_volume(&s, "Block", 23_840.0);
}

const TOP: [f64; 3] = [20.0, 15.0, 20.0];
const RIGHT: [f64; 3] = [40.0, 15.0, 10.0];
const FACE_LEFT: [f64; 3] = [0.0, 15.0, 10.0];
const FACE_FRONT: [f64; 3] = [20.0, 0.0, 10.0];

fn items(kind: &str, body: &str, points: &[[f64; 3]]) -> Value {
    points.iter().map(|p| json!({"type": kind, "body": body, "point": p})).collect()
}

fn faces(points: &[[f64; 3]]) -> Value {
    items("face", "Block", points)
}

/// `command` makes "User" with the first item of selection "Set" as its `field`; the second then
/// joins the selection. `size` reads `one` after the first, `two` after both, `one` again after
/// the undo, and `two` after the redo and after the design is saved, opened and built again.
fn follows(s: &mut Session, command: &str, field: &str, set: &[Value; 2], params: Value, size: &dyn Fn(&Session) -> f64, one: f64, two: f64) {
    let is = |s: &Session, expected: f64, when: &str| {
        let got = size(s);
        assert!((got - expected).abs() < 1e-6 * expected.max(1.0), "{command} {when}: {got}, not {expected}");
    };
    run(s, "named_selection.save", json!({"name": "Set", "items": [set[0]]}));
    let mut params = params;
    params[field] = json!({"selection": "Set"});
    params["name"] = json!("User");
    run(s, command, params);
    is(s, one, "with one");
    let updated = run(s, "named_selection.update", json!({"selection": "Set", "items": [set[1]], "add": true}));
    assert_eq!(updated["rebuilt"][0]["name"], "User", "{command}: {updated}");
    assert!(updated.get("warnings").is_none(), "{command}: {updated}");
    is(s, two, "with two");
    run(s, "edit.undo", json!({}));
    is(s, one, "after the undo");
    run(s, "edit.redo", json!({}));
    run(s, "named_selection.rename", json!({"selection": "Set", "name": "Renamed"}));
    let mut again = crate::session();
    *again.doc_mut() = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    again.refresh();
    is(&again, two, "opened again");
    assert_eq!(again.doc.find_feature("User").unwrap().pick_selection.as_deref(), Some("Renamed"), "{command}");
    let deleted = run(s, "named_selection.delete", json!({"selection": "Renamed"}));
    assert_eq!(deleted["unlinked"][0]["name"], "User", "{command}: {deleted}");
    assert_eq!(s.doc.find_feature("User").unwrap().pick_selection, None);
    is(s, two, "with normal picks");
}

fn volume(body: &'static str) -> impl Fn(&Session) -> f64 {
    move |s| s.model.state().body(body).unwrap().volume().unwrap()
}

/// The area of the sheet `body`.
fn area(body: &'static str) -> impl Fn(&Session) -> f64 {
    move |s| solidcraft_kernel::measure(&s.model.state().body(body).unwrap().body).unwrap().area
}

fn pair(kind: &str, body: &str, points: [[f64; 3]; 2]) -> [Value; 2] {
    points.map(|p| json!({"type": kind, "body": body, "point": p}))
}

/// Shell 2 mm: open at the top, 24,000 − 36 · 26 · 18 = 7,152; at the front too, the hollow is
/// 28 deep: 24,000 − 36 · 28 · 18 = 5,856.
#[test]
fn a_shell_follows_a_selection_of_faces() {
    follows(
        &mut block(),
        "solid.shell",
        "faces",
        &pair("face", "Block", [TOP, FACE_FRONT]),
        json!({"thickness": 2}),
        &volume("Block"),
        7_152.0,
        5_856.0,
    );
}

/// 2 mm out of the top: 40 · 30 · 22 = 26,400; out of the right side too: 42 · 30 · 22 = 27,720.
#[test]
fn an_offset_face_follows_a_selection_of_faces() {
    follows(
        &mut block(),
        "solid.offset_face",
        "faces",
        &pair("face", "Block", [TOP, RIGHT]),
        json!({"distance": 2}),
        &volume("Block"),
        26_400.0,
        27_720.0,
    );
}

/// A side drafted by 10° about the ground adds or takes a prism, ½ · 20² · tan 10° · 30; the
/// opposite side the same again.
#[test]
fn a_draft_follows_a_selection_of_faces() {
    let prism = 6_000.0 * 10f64.to_radians().det_tan();
    let mut s = block();
    let one = run(&mut s, "solid.draft", json!({"faces": [RIGHT], "angle": 10, "neutral": "XY"}));
    let sign = if volume("Block")(&s) > 24_000.0 { 1.0 } else { -1.0 };
    assert!(one["feature"].is_u64(), "{one}");
    run(&mut s, "edit.undo", json!({}));
    let set = pair("face", "Block", [RIGHT, FACE_LEFT]);
    let expected = |n: f64| 24_000.0 + sign * n * prism;
    follows(&mut s, "solid.draft", "faces", &set, json!({"angle": 10, "neutral": "XY"}), &volume("Block"), expected(1.0), expected(2.0));
}

/// The faces of two chamfers, 80 mm³ each, deleted one after the other.
#[test]
fn a_delete_face_follows_a_selection_of_faces() {
    let mut s = block();
    run(&mut s, "solid.chamfer", json!({"edges": [FRONT, BACK], "distance": 2}));
    has_volume(&s, "Block", 23_840.0);
    let set = pair("face", "Block", [[20.0, 1.0, 19.0], [20.0, 29.0, 19.0]]);
    follows(&mut s, "face.delete", "faces", &set, json!({}), &volume("Block"), 23_920.0, 24_000.0);
}

/// A second block 20 long and 10 high joined to the right: the block's top at 25 makes
/// 40 · 30 · 25 + 20 · 30 · 10 = 36,000, both tops there 60 · 30 · 25 = 45,000.
#[test]
fn a_replace_face_follows_a_selection_of_faces() {
    let mut s = block();
    run(&mut s, "solid.box", json!({"length": 20, "width": 30, "height": 10, "corner": [40, 0, 0], "operation": "join"}));
    let set = pair("face", "Block", [TOP, [50.0, 15.0, 10.0]]);
    let target = json!({"target": {"origin": [0, 0, 25], "normal": [0, 0, 1]}});
    follows(&mut s, "solid.replace_face", "faces", &set, target, &volume("Block"), 36_000.0, 45_000.0);
}

/// A block's six faces: the plane through its middle makes seven, then eight, and takes nothing.
#[test]
fn a_split_face_follows_a_selection_of_faces() {
    let count = |s: &Session| solidcraft_doc::naming::face_names(s.model.state().body("Block").unwrap()).len() as f64;
    let mut s = block();
    let set = pair("face", "Block", [TOP, [20.0, 15.0, 0.0]]);
    let plane = json!({"plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}});
    follows(&mut s, "solid.split_face", "faces", &set, plane, &count, 7.0, 8.0);
    has_volume(&s, "Block", 24_000.0);
}

/// Copies of the block's faces: the top 40 · 30, then the right side's 30 · 20 with it.
#[test]
fn a_surface_offset_follows_a_selection_of_faces() {
    let set = pair("face", "Block", [TOP, RIGHT]);
    follows(&mut block(), "surface.offset", "faces", &set, json!({"distance": 0, "body_name": "Skin"}), &area("Skin"), 1_200.0, 1_800.0);
}

/// A copy of the block's top, 40 · 30, made 5 mm longer at the front, then at the back too.
#[test]
fn an_extend_follows_a_selection_of_edges() {
    let mut s = block();
    run(&mut s, "surface.offset", json!({"faces": [TOP], "distance": 0, "body_name": "Skin"}));
    let set = pair("edge", "Skin", [FRONT, BACK]);
    follows(&mut s, "surface.extend", "edges", &set, json!({"distance": 5}), &area("Skin"), 1_400.0, 1_600.0);
}

/// A bit of radius r at a square corner cuts beyond the corner the half disc on the far side of
/// the chord between the two walls, without the triangle at the corner: r²(π/2 − 1). The pocket,
/// 20 · 10, is 10 deep.
#[test]
fn a_dogbone_follows_a_selection_of_edges() {
    let mut s = block();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [10, 10, 10], "operation": "cut"}));
    has_volume(&s, "Block", 22_000.0);
    let relief = 9.0 * (std::f64::consts::FRAC_PI_2 - 1.0) * 10.0;
    let set = pair("edge", "Block", [[10.0, 10.0, 15.0], [30.0, 20.0, 15.0]]);
    follows(&mut s, "solid.dogbone", "edges", &set, json!({"diameter": 6}), &volume("Block"), 22_000.0 - relief, 22_000.0 - 2.0 * relief);
}

/// A patch on the loop round the top, 40 · 30, then on the loop round the right side, 30 · 20:
/// the items are replaced, not added.
#[test]
fn a_patch_follows_a_selection_of_edges() {
    let mut s = block();
    let top = edges(&[FRONT, BACK, LEFT, [40.0, 15.0, 20.0]]);
    let right = edges(&[[40.0, 15.0, 20.0], [40.0, 15.0, 0.0], [40.0, 0.0, 10.0], [40.0, 30.0, 10.0]]);
    run(&mut s, "named_selection.save", json!({"name": "Loop", "items": top}));
    run(&mut s, "surface.patch", json!({"edges": {"selection": "Loop"}, "body_name": "Lid"}));
    let size = |s: &Session| (area("Lid")(s) * 1e6).round() / 1e6;
    assert_eq!(size(&s), 1_200.0);
    run(&mut s, "named_selection.update", json!({"selection": "Loop", "items": right}));
    assert_eq!(size(&s), 600.0);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(size(&s), 1_200.0);
}

/// Faces of the selection that are gone are skipped and counted, and found again when they come
/// back. A boss, 10 · 10 · 5, is on the block's top.
#[test]
fn lost_faces_of_a_selection_are_skipped_and_counted() {
    let mut s = block();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [15, 10, 20], "operation": "join", "name": "Boss"}));
    run(&mut s, "named_selection.save", json!({"name": "Tops", "items": faces(&[[20.0, 15.0, 25.0], RIGHT])}));
    run(&mut s, "solid.offset_face", json!({"faces": {"selection": "Tops"}, "distance": 2, "name": "Grow"}));
    // The boss 7 high, and the block 42 long.
    has_volume(&s, "Block", 42.0 * 600.0 + 700.0);
    run(&mut s, "timeline.suppress", json!({"feature": "Boss", "suppressed": true}));
    has_volume(&s, "Block", 42.0 * 600.0);
    let result = |s: &Session| {
        let r = s.model.result(s.doc.find_feature("Grow").unwrap().id).unwrap();
        (r.error.clone(), r.warning.clone().unwrap_or_default())
    };
    let (error, warning) = result(&s);
    assert_eq!(error, None);
    assert!(warning.contains("1 of the 2 faces"), "{warning}");
    // A new feature takes what is left and says so.
    let made = run(&mut s, "solid.offset_face", json!({"faces": {"selection": "Tops"}, "distance": 1, "name": "More"}));
    assert!(made["warning"].as_str().is_some_and(|w| w.contains("1 of the 2 faces")), "{made}");
    has_volume(&s, "Block", 43.0 * 600.0);
    run(&mut s, "timeline.delete", json!({"feature": "More"}));
    run(&mut s, "timeline.suppress", json!({"feature": "Boss", "suppressed": false}));
    has_volume(&s, "Block", 42.0 * 600.0 + 700.0);
    assert_eq!(result(&s), (None, String::new()));
}

/// A face made by a later feature is refused with the item and that feature named.
#[test]
fn a_face_made_later_in_the_timeline_is_refused_with_why() {
    let mut s = block();
    run(&mut s, "named_selection.save", json!({"name": "Set", "items": faces(&[TOP])}));
    run(&mut s, "solid.offset_face", json!({"faces": {"selection": "Set"}, "distance": 2, "name": "Grow"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [15, 10, 22], "operation": "join", "name": "Boss"}));
    let before = s.doc.clone();
    let refused = s.execute("named_selection.update", &json!({"selection": "Set", "items": faces(&[[20.0, 15.0, 27.0]]), "add": true}));
    let why = refused.unwrap_err().to_string();
    assert!(why.contains("`Grow`") && why.contains("item 2") && why.contains("`Boss`"), "{why}");
    assert_eq!((&s.doc.named_selections, &s.doc.features), (&before.named_selections, &before.features));
}

/// What a feature can't take from a selection is refused with why, and nothing is made.
#[test]
fn a_selection_a_face_feature_cannot_use_is_refused_with_why() {
    let mut s = block();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "body_name": "Other"}));
    let [top, other] = [faces(&[TOP])[0].clone(), items("face", "Other", &[[62.5, 2.5, 5.0]])[0].clone()];
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": edges(&[FRONT])}));
    run(&mut s, "named_selection.save", json!({"name": "Two", "items": [top, other]}));
    run(&mut s, "named_selection.save", json!({"name": "Top", "items": [top]}));
    for (params, why) in [
        (json!({"faces": {"selection": "Rim"}}), "item 1 of named selection `Rim` is an edge, not a face"),
        (json!({"faces": {"selection": "Two"}}), "on 2 bodies, `Block`, `Other`"),
        (json!({"faces": {"selection": "Nope"}}), "no named selection `Nope`"),
        (json!({"faces": {"selection": 5}}), "must be the name"),
        (json!({"faces": {"selection": "Top"}, "body": "Other"}), "`body` is `Other`"),
    ] {
        let mut params = params;
        params["distance"] = json!(1);
        let e = s.execute("solid.offset_face", &params).unwrap_err().to_string();
        assert!(e.contains(why), "{params}: {e}");
    }
    assert_eq!(s.doc.features.len(), 2);
}

/// A linked feature edited with the selection stays linked, with picks or `pick_selection: null`
/// it is not, and other parameters leave the link alone.
#[test]
fn an_edit_of_a_face_feature_keeps_the_link_until_other_faces_are_given() {
    let mut s = block();
    run(&mut s, "named_selection.save", json!({"name": "Set", "items": faces(&[TOP])}));
    run(&mut s, "solid.offset_face", json!({"faces": {"selection": "Set"}, "distance": 2, "name": "Grow"}));
    let link = |s: &Session| s.doc.find_feature("Grow").unwrap().pick_selection.clone();
    let redefine = |s: &mut Session, picks: Value| {
        run(s, "timeline.redefine", json!({"feature": "Grow", "command": "solid.offset_face", "params": {"faces": picks, "distance": 3}}));
    };
    redefine(&mut s, json!({"selection": "Set"}));
    has_volume(&s, "Block", 1_200.0 * 23.0);
    run(&mut s, "timeline.edit", json!({"feature": "Grow", "set": {"distance": "1 mm"}}));
    has_volume(&s, "Block", 1_200.0 * 21.0);
    assert_eq!(link(&s).as_deref(), Some("Set"));
    run(&mut s, "timeline.edit", json!({"feature": "Grow", "set": {"pick_selection": null}}));
    assert_eq!(link(&s), None);
    redefine(&mut s, json!({"selection": "Set"}));
    assert_eq!(link(&s).as_deref(), Some("Set"));
    redefine(&mut s, json!([RIGHT]));
    assert_eq!(link(&s), None);
    has_volume(&s, "Block", 43.0 * 600.0);
}

/// Faces and edges picked in the world work for features of a component that is moved and turned:
/// a quarter turn about Z, then 100 along X, shows (x, y, z) at (100 − y, x, z).
#[test]
fn linked_features_work_in_a_placed_component() {
    let mut s = crate::session();
    let made = run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    let matrix = [0.0, -1.0, 0.0, 100.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    run(&mut s, "occurrence.ground", json!({"occurrence": made["occurrence"], "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": made["occurrence"], "space": "local", "to_matrix": matrix}));
    let shown = |[x, y, z]: [f64; 3]| [100.0 - y, x, z];
    let body = s.world_state().unwrap().bodies[0].name.clone();
    let item = |kind: &str, p| json!({"type": kind, "body": body, "point": shown(p)});
    let size = |s: &Session, name| (area(name)(s) * 1e6).round() / 1e6;
    // A lid in the component and one outside it, on the same loop.
    let top = [FRONT, BACK, LEFT, [40.0, 15.0, 20.0]].map(|p| item("edge", p));
    let right = [[40.0, 15.0, 20.0], [40.0, 15.0, 0.0], [40.0, 0.0, 10.0], [40.0, 30.0, 10.0]].map(|p| item("edge", p));
    run(&mut s, "named_selection.save", json!({"name": "Loop", "items": top}));
    run(&mut s, "surface.patch", json!({"edges": {"selection": "Loop"}, "body_name": "Inner"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "surface.patch", json!({"edges": {"selection": "Loop"}, "body_name": "Outer"}));
    assert_eq!((size(&s, "Inner"), size(&s, "Outer")), (1_200.0, 1_200.0));
    run(&mut s, "named_selection.update", json!({"selection": "Loop", "items": right}));
    assert_eq!((size(&s, "Inner"), size(&s, "Outer")), (600.0, 600.0));
    run(&mut s, "named_selection.save", json!({"name": "Set", "items": [item("face", TOP)]}));
    run(&mut s, "solid.offset_face", json!({"faces": {"selection": "Set"}, "distance": 2}));
    has_volume(&s, "Block", 26_400.0);
    run(&mut s, "named_selection.update", json!({"selection": "Set", "items": [item("face", RIGHT)], "add": true}));
    has_volume(&s, "Block", 27_720.0);
}

/// A box cut out of the block's back from half its height up, 40 · 10 · 10 = 4,000, which takes the
/// top's back edge away. It is made before the feature that follows a selection and is suppressed.
fn block_with_step() -> Session {
    let mut s = block();
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 20, 10], "operation": "cut", "name": "Step"}));
    suppress(&mut s, "Step", true);
    s
}

/// "Round", which takes its edge from selection "Lost", an edge of a boss that is deleted then.
fn round_a_lost_edge(s: &mut Session, body: &str) {
    run(s, "named_selection.save", json!({"name": "Lost", "items": items("edge", body, &[[20.0, 5.0, 25.0]])}));
    run(s, "solid.fillet", json!({"edges": {"selection": "Lost"}, "radius": 1, "name": "Round"}));
    run(s, "timeline.delete", json!({"feature": "Boss"}));
}

/// A boss, 10 · 10 · 5, on the block's top, clear of its edges.
fn boss(s: &mut Session) {
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [15, 5, 20], "operation": "join", "name": "Boss"}));
}

fn suppress(s: &mut Session, feature: &str, on: bool) {
    run(s, "timeline.suppress", json!({"feature": feature, "suppressed": on}));
}

/// `feature`'s error and warning.
#[track_caller]
fn said(s: &Session, feature: &str) -> (Option<String>, String) {
    let r = s.model.result(s.doc.find_feature(feature).unwrap().id).unwrap();
    (r.error.clone(), r.warning.clone().unwrap_or_default())
}

/// The design saved, opened and built again.
fn reopened(s: &Session) -> Session {
    let mut again = crate::session();
    *again.doc_mut() = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    again.refresh();
    again
}

/// A feature whose body an earlier step takes away has none of its selection's edges or faces: it
/// changes nothing and says so, and has them again when the body is back.
#[test]
fn a_linked_feature_without_its_body_changes_nothing_and_warns() {
    let mut s = block();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "body_name": "Other"}));
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": edges(&[FRONT, BACK])}));
    run(&mut s, "named_selection.save", json!({"name": "Set", "items": faces(&[RIGHT])}));
    chamfer_rim(&mut s);
    run(&mut s, "solid.offset_face", json!({"faces": {"selection": "Set"}, "distance": 1, "name": "Grow"}));
    // One more slice of the chamfered block, 30 · 20 less two corners of 2.
    has_volume(&s, "Block", 23_840.0 + 596.0);
    run(&mut s, "timeline.rollback", json!({"position": 2}));
    run(&mut s, "solid.remove", json!({"bodies": ["Block"], "name": "Gone"}));
    run(&mut s, "timeline.rollback", json!({}));
    for (feature, what) in [("Bevel", "none of the 2 edges"), ("Grow", "nothing is changed")] {
        let (error, warning) = said(&s, feature);
        assert_eq!(error, None, "{feature}");
        assert!(warning.contains(what), "{feature}: {warning}");
    }
    has_volume(&s, "Other", 1_000.0);
    suppress(&mut s, "Gone", true);
    has_volume(&s, "Block", 23_840.0 + 596.0);
}

/// A dogbone too, whose edges are found another way: also after its selection is deleted.
#[test]
fn a_linked_dogbone_without_its_body_changes_nothing_and_warns() {
    let mut s = block();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [10, 10, 10], "operation": "cut"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "body_name": "Other"}));
    run(&mut s, "named_selection.save", json!({"name": "Corners", "items": edges(&[[10.0, 10.0, 15.0], [30.0, 20.0, 15.0]])}));
    run(&mut s, "solid.dogbone", json!({"edges": {"selection": "Corners"}, "diameter": 6, "name": "Relief"}));
    let relieved = 22_000.0 - 2.0 * 9.0 * (std::f64::consts::FRAC_PI_2 - 1.0) * 10.0;
    has_volume(&s, "Block", relieved);
    run(&mut s, "timeline.rollback", json!({"position": 3}));
    run(&mut s, "solid.remove", json!({"bodies": ["Block"], "name": "Gone"}));
    run(&mut s, "timeline.rollback", json!({}));
    let nothing_changed = |s: &Session| {
        let (error, warning) = said(s, "Relief");
        assert_eq!(error, None);
        assert!(warning.contains("none of the 2 edges"), "{warning}");
        has_volume(s, "Other", 1_000.0);
    };
    nothing_changed(&s);
    run(&mut s, "named_selection.delete", json!({"selection": "Corners"}));
    nothing_changed(&s);
    suppress(&mut s, "Gone", true);
    has_volume(&s, "Block", relieved);
}

/// A linked feature whose edges are all a suppressed feature's changes nothing and says so, as one
/// on faces does, and has them again with it. One with picked edges fails and names the feature.
#[test]
fn a_linked_feature_whose_edges_are_suppressed_changes_nothing_and_warns() {
    for (command, sizes) in
        [("solid.fillet", json!({"radius": 1})), ("solid.chamfer", json!({"distance": 1})), ("solid.dogbone", json!({"diameter": 2}))]
    {
        let mut s = block();
        let corner = if command == "solid.dogbone" {
            // A pocket's upright corner; the others round the top of a boss.
            run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [10, 10, 10], "operation": "cut", "name": "Boss"}));
            [10.0, 10.0, 15.0]
        } else {
            boss(&mut s);
            [20.0, 5.0, 25.0]
        };
        run(&mut s, "named_selection.save", json!({"name": "Rim", "items": edges(&[corner])}));
        let with = |picks: Value, name: &str| {
            let mut p = sizes.clone();
            p["edges"] = picks;
            p["name"] = name.into();
            p
        };
        run(&mut s, command, with(json!({"selection": "Rim"}), "Follows"));
        let built = volume("Block")(&s);
        suppress(&mut s, "Boss", true);
        let (error, warning) = said(&s, "Follows");
        assert_eq!(error, None, "{command}");
        assert!(warning.contains("nothing is changed"), "{command}: {warning}");
        has_volume(&s, "Block", 24_000.0);
        suppress(&mut s, "Boss", false);
        has_volume(&s, "Block", built);
        assert_eq!(said(&s, "Follows"), (None, String::new()), "{command}");
        if command == "solid.dogbone" {
            continue;
        }
        run(&mut s, "timeline.delete", json!({"feature": "Follows"}));
        let mut picked = with(json!([corner]), "Picked");
        picked["body"] = "Block".into();
        run(&mut s, command, picked);
        suppress(&mut s, "Boss", true);
        let error = said(&s, "Picked").0.unwrap_or_default();
        assert!(error.contains("nothing to blend") && error.contains("`Boss`"), "{command}: {error}");
    }
}

/// A selection deleted while a chamfer has none of its edges leaves the chamfer as it was: it
/// changes nothing, also opened again, has its edge back when the edge is, and takes other picks.
#[test]
fn deleting_a_selection_with_every_edge_lost_changes_nothing() {
    let mut s = block_with_step();
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": edges(&[BACK])}));
    chamfer_rim(&mut s);
    suppress(&mut s, "Step", false);
    has_volume(&s, "Block", 20_000.0);
    run(&mut s, "named_selection.delete", json!({"selection": "Rim"}));
    let mut again = reopened(&s);
    for s in [&mut s, &mut again] {
        has_volume(s, "Block", 20_000.0);
        let (error, warning) = said(s, "Bevel");
        assert_eq!(error, None);
        assert!(warning.contains("edge"), "{warning}");
        suppress(s, "Step", true);
        has_volume(s, "Block", 23_920.0);
        suppress(s, "Step", false);
        run(s, "timeline.edit", json!({"feature": "Bevel", "set": {"edges": [FRONT]}}));
        assert_eq!(link(s), None);
        has_volume(s, "Block", 19_920.0);
        assert_eq!(said(s, "Bevel"), (None, String::new()));
    }
}

/// A 90 · 68 · 6 plate joined to its mirror image, whose long side is two lines each (#35622). The
/// side is picked at x = 30, where the plate's right piece and the image's left piece lie on each
/// other. A corner moved up by 3 takes the plate's piece away, and the feature finds the image's:
/// ending the link keeps it. That side and the top moved out by 1 make 90 · 69 · 7 = 43,470.
#[test]
fn ending_a_link_keeps_the_faces_the_feature_finds() {
    let joint = -44.000000038;
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let outline = json!([[45, -44], [10, joint], [-45, -44], [-45, 24], [10, 24], [45, 24]]);
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "sketch.line", json!({"points": [[10, joint], [10, 24]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": "all", "distance": 6, "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Plate"], "plane": "YZ", "combine": true}));
    let set = items("face", "Plate", &[[30.0, -44.0, 3.0], [0.0, 0.0, 6.0]]);
    run(&mut s, "named_selection.save", json!({"name": "Set", "items": set}));
    run(&mut s, "solid.offset_face", json!({"faces": {"selection": "Set"}, "distance": 1, "name": "Grow"}));
    let near = |s: &Session| {
        let got = volume("Plate")(s);
        assert!((got - 43_470.0).abs() < 2e-3, "{got}, {:?}", said(s, "Grow"));
        assert_eq!(said(s, "Grow").0, None);
    };
    near(&s);
    run(&mut s, "sketch.move_point", json!({"sketch": "S", "point": "l1.start", "to": [45, -41]}));
    near(&s);
    run(&mut s, "named_selection.delete", json!({"selection": "Set"}));
    assert_eq!(s.doc.find_feature("Grow").unwrap().pick_selection, None);
    near(&s);
}

/// A mirrored copy of a cap whose Offset Face lost one of its selection's faces lowers the other as
/// the original does. The face inside the round groove has the top's own name, so the picks name
/// one piece of a split face. A layer of 1 mm inside the groove (torus 15 / 2) is
/// π · (229 − 1/3 − 30 · (√3 + 4 · asin ½) / 2).
#[test]
fn a_copy_of_an_offset_face_with_a_lost_face_moves_the_others() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 30, "height": 20, "operation": "new", "body_name": "Cap", "name": "Round"}));
    run(&mut s, "solid.torus", json!({"center": [0, 0, 20], "major": 15, "minor": 2, "operation": "cut", "name": "Groove"}));
    let cap = volume("Cap")(&s);
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 3, "corner": [22, -2, 20], "operation": "join", "name": "Boss"}));
    run(&mut s, "named_selection.save", json!({"name": "Set", "items": items("face", "Cap", &[[1.0, 1.0, 20.0], [24.0, 0.0, 23.0]])}));
    run(&mut s, "solid.offset_face", json!({"faces": {"selection": "Set"}, "distance": -1, "name": "Lower"}));
    suppress(&mut s, "Boss", true);
    let root = (3f64.sqrt() + 4.0 * 0.5f64.det_asin()) / 2.0;
    let left = cap - std::f64::consts::PI * (229.0 - 1.0 / 3.0 - 30.0 * root);
    let (error, warning) = said(&s, "Lower");
    assert_eq!(error, None);
    assert!(warning.contains("1 of the 2 faces"), "{warning}");
    assert!(s.doc.find_feature("Lower").unwrap().piece_face_names);
    assert!((volume("Cap")(&s) - left).abs() < 1e-3, "{}, not {left}", volume("Cap")(&s));
    run(
        &mut s,
        "solid.mirror",
        json!({"features": ["Round", "Groove", "Lower"], "plane": {"origin": [40, 0, 0], "normal": [1, 0, 0]}, "name": "Copy"}),
    );
    assert_eq!(said(&s, "Copy").0, None);
    let total: f64 = s.model.state().bodies.iter().map(|b| b.volume().unwrap()).sum();
    assert!((total - 2.0 * left).abs() < 2e-3, "{total}, not {}", 2.0 * left);
}

/// A pattern or mirror of a feature that has none of its selection's edges or faces changes nothing,
/// as the feature itself: the block stays 24,000 without the boss they were on.
#[test]
fn copies_of_a_linked_feature_without_its_picks_change_nothing() {
    let boss: Vec<[f64; 3]> = vec![[15.0, 15.0, 22.5], [25.0, 15.0, 22.5], [20.0, 10.0, 22.5], [20.0, 20.0, 22.5], [20.0, 15.0, 25.0]];
    let top = &boss[4..];
    let cases = [
        ("face.delete", "faces", items("face", "Block", &boss), json!({})),
        ("solid.draft", "faces", items("face", "Block", &boss[1..2]), json!({"angle": 5, "neutral": "XY"})),
        ("solid.offset_face", "faces", items("face", "Block", top), json!({"distance": 1})),
        ("solid.replace_face", "faces", items("face", "Block", top), json!({"target": {"origin": [0, 0, 24], "normal": [0, 0, 1]}})),
        ("solid.shell", "faces", items("face", "Block", top), json!({"thickness": 1})),
        ("solid.fillet", "edges", items("edge", "Block", &[[20.0, 10.0, 25.0]]), json!({"radius": 1})),
        ("solid.chamfer", "edges", items("edge", "Block", &[[20.0, 10.0, 25.0]]), json!({"distance": 1})),
    ];
    let copies = [
        ("solid.mirror", json!({"plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}})),
        ("solid.pattern.rectangular", json!({"dir1": [1, 0, 0], "count1": 2, "spacing1": 5})),
    ];
    for (command, field, picks, mut params) in cases {
        for (copy, mut how) in copies.clone() {
            let mut s = block();
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [15, 10, 20], "operation": "join", "name": "Boss"}));
            run(&mut s, "named_selection.save", json!({"name": "Set", "items": picks}));
            params[field] = json!({"selection": "Set"});
            params["name"] = json!("User");
            run(&mut s, command, params.clone());
            run(&mut s, "timeline.delete", json!({"feature": "Boss"}));
            assert_eq!(said(&s, "User").0, None, "{command}");
            has_volume(&s, "Block", 24_000.0);
            how["features"] = json!(["User"]);
            how["name"] = json!("Copies");
            if let Err(e) = s.execute(copy, &how) {
                // A feature that is no tool of a pattern is refused whatever its picks are.
                assert!(command == "solid.shell", "{copy} of {command}: {e}");
                continue;
            }
            assert_eq!(said(&s, "Copies").0, None, "{copy} of {command}");
            has_volume(&s, "Block", 24_000.0);
        }
    }
}

/// A copy of a component has a linked chamfer's edges as normal picks, without those that are gone;
/// one that has none of them left changes nothing there too. Block and copy: 20,000 less one 40 mm
/// edge, 80.
#[test]
fn a_copied_component_leaves_the_lost_edges_out() {
    let mut s = crate::session();
    let made = run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 20, 10], "operation": "cut", "name": "Step"}));
    suppress(&mut s, "Step", true);
    boss(&mut s);
    let body = s.world_state().unwrap().bodies[0].name.clone();
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": items("edge", &body, &[FRONT, BACK])}));
    chamfer_rim(&mut s);
    round_a_lost_edge(&mut s, &body);
    suppress(&mut s, "Step", false);
    has_volume(&s, "Block", 19_920.0);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.paste_new", json!({"component": made["component"]}));
    let volumes: Vec<f64> = s.model.state().bodies.iter().map(|b| b.volume().unwrap().round()).collect();
    assert_eq!(volumes, [19_920.0, 19_920.0]);
    let of = |kind: &str| -> Vec<(Option<&str>, usize)> {
        let features = s.doc.features.iter().filter(|f| f.kind.kind_key() == kind);
        features.map(|f| (f.pick_selection.as_deref(), f.kind.linkable_picks().unwrap().1.len())).collect()
    };
    assert_eq!(of("chamfer"), [(Some("Rim"), 2), (None, 1)]);
    assert_eq!(of("fillet"), [(Some("Lost"), 1), (Some(""), 1)]);
    let errors: Vec<_> = s.doc.features.iter().filter_map(|f| s.model.result(f.id)?.error.clone()).collect();
    assert_eq!(errors, Vec::<String>::new());
}

/// A script of a design with linked features builds the same bodies: it has the edges as normal
/// picks, as it makes no named selection. A feature added to a design that has the selection
/// follows it.
#[test]
fn a_script_rebuilds_linked_features() {
    let mut s = block_with_step();
    boss(&mut s);
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": edges(&[FRONT, BACK])}));
    chamfer_rim(&mut s);
    round_a_lost_edge(&mut s, "Block");
    suppress(&mut s, "Step", false);
    has_volume(&s, "Block", 19_920.0);
    let script = run(&mut s, "timeline.export_script", json!({}))["script"].clone();
    let mut replay = crate::session();
    replay.run_script(&script).unwrap();
    has_volume(&replay, "Block", 19_920.0);
    assert_eq!(said(&replay, "Bevel"), (None, String::new()));
    assert_eq!(said(&replay, "Round").0, None);

    let definition = serde_json::to_value(s.doc.find_feature("Bevel").unwrap()).unwrap();
    let mut added = block();
    run(&mut added, "named_selection.save", json!({"name": "Rim", "items": edges(&[FRONT])}));
    run(&mut added, "timeline.add", json!({"feature": definition.clone()}));
    assert_eq!(link(&added), Some("Rim"));
    let mut without = block();
    run(&mut without, "timeline.add", json!({"feature": definition}));
    assert_eq!(link(&without), None);
}

/// An edit of a fillet's other fields keeps its link, the empty list of its faces with them.
#[test]
fn an_edit_of_other_fields_keeps_the_link() {
    let mut s = block();
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": edges(&[FRONT])}));
    run(&mut s, "solid.fillet", json!({"edges": {"selection": "Rim"}, "radius": 2, "name": "Bevel"}));
    run(&mut s, "timeline.edit", json!({"feature": "Bevel", "set": {"radius": "3", "faces": []}}));
    assert_eq!(link(&s), Some("Rim"));
    run(&mut s, "timeline.edit", json!({"feature": "Bevel", "set": {"edges": [BACK]}}));
    assert_eq!(link(&s), None);
}

/// A feature is looked up by name in the active component first, as the rest of the command does:
/// each of two components has a shell "Hollow". 3 mm: 24,000 − 34 · 24 · 17 = 10,128.
#[test]
fn a_redefined_feature_is_the_active_components() {
    let mut s = crate::session();
    for (part, at) in [("A", 0.0), ("B", 100.0)] {
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": part}));
        let body = format!("Block{part}");
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [at, 0, 0], "body_name": body}));
        let shown = s.world_state().unwrap().bodies.last().unwrap().name.clone();
        run(&mut s, "named_selection.save", json!({"name": format!("Top{part}"), "items": items("face", &shown, &[[at + 20.0, 15.0, 20.0]])}));
        run(&mut s, "solid.shell", json!({"faces": {"selection": format!("Top{part}")}, "thickness": 2, "name": "Hollow"}));
    }
    has_volume(&s, "BlockB", 7_152.0);
    let to = json!({"feature": "Hollow", "command": "solid.shell", "params": {"faces": {"selection": "TopB"}, "thickness": 3}});
    run(&mut s, "timeline.redefine", to);
    has_volume(&s, "BlockA", 7_152.0);
    has_volume(&s, "BlockB", 10_128.0);
    let links: Vec<_> = s.doc.features.iter().filter_map(|f| f.pick_selection.as_deref()).collect();
    assert_eq!(links, ["TopA", "TopB"]);
}

/// Only an item marked `"gone": true` is gone: one that says `false` is there, and adding it again
/// adds nothing.
#[test]
fn an_item_that_says_it_is_not_gone_is_there() {
    let mut s = block();
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": edges(&[FRONT])}));
    s.doc_mut().named_selections[0].items[0]["gone"] = json!(false);
    let updated = run(&mut s, "named_selection.update", json!({"selection": "Rim", "items": edges(&[FRONT, BACK]), "add": true}));
    assert_eq!(updated["count"], 2, "{updated}");
}

/// Unlink with one item of the selection gone leaves the others as normal picks, with the same
/// result and no warning, and for good: the item that comes back is not taken up again.
#[test]
fn unlinking_with_a_lost_item_keeps_the_others() {
    let unlink = |s: &mut Session, feature: &str| {
        run(s, "timeline.edit", json!({"feature": feature, "set": {"pick_selection": null}}));
        assert_eq!(s.doc.find_feature(feature).unwrap().pick_selection, None);
        assert_eq!(said(s, feature), (None, String::new()));
    };
    let mut s = block_with_step();
    run(&mut s, "named_selection.save", json!({"name": "Rim", "items": edges(&[FRONT, BACK])}));
    chamfer_rim(&mut s);
    suppress(&mut s, "Step", false);
    // The block less the step, 20,000, and one chamfer, 80.
    has_volume(&s, "Block", 19_920.0);
    unlink(&mut s, "Bevel");
    has_volume(&s, "Block", 19_920.0);
    suppress(&mut s, "Step", true);
    has_volume(&s, "Block", 23_920.0);

    let mut s = block();
    boss(&mut s);
    run(&mut s, "named_selection.save", json!({"name": "Tops", "items": faces(&[[20.0, 10.0, 25.0], RIGHT])}));
    run(&mut s, "solid.offset_face", json!({"faces": {"selection": "Tops"}, "distance": 2, "name": "Grow"}));
    suppress(&mut s, "Boss", true);
    has_volume(&s, "Block", 42.0 * 600.0);
    unlink(&mut s, "Grow");
    has_volume(&s, "Block", 42.0 * 600.0);
    // The boss as it was made, 5 high.
    suppress(&mut s, "Boss", false);
    has_volume(&s, "Block", 42.0 * 600.0 + 500.0);
}

/// The strict check of a command's parameters takes a named selection where faces or edges go, and
/// still finds what is wrong beside it.
#[test]
fn the_parameter_check_takes_a_named_selection() {
    let issues = |id: &str, p: Value| crate::schema::issues(id, &p).into_iter().map(|i| i.message).collect::<Vec<_>>();
    assert_eq!(issues("solid.shell", json!({"faces": {"selection": "Set"}, "thickness": 2})), Vec::<String>::new());
    assert_eq!(issues("solid.dogbone", json!({"edges": {"selection": "Set"}, "diameter": 6})), Vec::<String>::new());
    assert_ne!(issues("solid.shell", json!({"faces": {"selection": 3}, "thickness": 2})), Vec::<String>::new());
    assert_ne!(issues("solid.shell", json!({"faces": {"selection": "Set"}, "thickness": [2]})), Vec::<String>::new());
    let mut s = block();
    s.param_check = crate::schema::ParamCheck::Strict;
    run(&mut s, "named_selection.save", json!({"name": "Set", "items": faces(&[TOP])}));
    run(&mut s, "solid.shell", json!({"faces": {"selection": "Set"}, "thickness": 2}));
    // Walls and floor of 2: the hollow is 36 · 26 · 18.
    has_volume(&s, "Block", 24_000.0 - 16_848.0);
}

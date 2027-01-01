use super::*;

/// The bodies' names and volumes, in the order the model holds them.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64)> =
        m["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap())).collect();
    let same = got.len() == want.len() && got.iter().zip(want).all(|((n, g), (name, v))| n == name && (g - v).abs() < 1e-3);
    assert!(same, "{when}: {got:?} against {want:?}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
}

fn opened(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

fn wider(s: &mut Session, width: &str) {
    run(s, "timeline.edit", json!({"feature": "PlateBox", "set": {"width": width}}));
}

/// #40123: while Row is past the marker, the longer seed would join copies 1 and 2,
/// and 3 and 4. Once apart again, Lift must still act on copy 2.
fn lift_after_reopening(name: &str, [length, width, height]: [u32; 3], spacing: [u32; 3], longer: u32, lift: u32, want: [(f64, f64); 4]) {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": length.to_string()}));
    run(&mut s, "solid.box", json!({"length": "L", "width": width, "height": height, "corner": [0, 0, 0], "name": "Seed", "body_name": name}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({
            "bodies": [name], "dir1": [1, 0, 0], "distance1": "count_list", "count1": 4, "spacing_list1": spacing, "join": true, "name": "Row"
        }),
    );
    run(&mut s, "solid.move", json!({"bodies": [format!("{name} (2)")], "translate": [0, 0, lift], "name": "Lift"}));
    run(&mut s, "timeline.rollback", json!({"feature": "Seed"}));
    run(&mut s, "parameters.change", json!({"name": "L", "expression": longer.to_string()}));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("row.sc");
    run(&mut s, "file.save_as", json!({"path": path}));
    drop(s);

    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(!s.is_dirty());
    assert_eq!(s.model.recomputed, 0);
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    // Copy 2 is part of the seed. Lift must miss its body until the copies separate.
    let joined = s.model.state();
    assert_eq!(joined.bodies.len(), 2);
    assert!(joined.body(&format!("{name} (3)")).is_some());
    let error = s.model.results.last().unwrap().error.as_deref().unwrap();
    assert!(error.contains(&format!("unknown body `{name} (2)`")), "{error}");
    run(&mut s, "parameters.change", json!({"name": "L", "expression": length.to_string()}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let measured = run(&mut s, "inspect.measure", json!({}));
    let bodies = measured["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 4);
    for (i, (x, z)) in want.into_iter().enumerate() {
        let copy = if i == 0 { name.to_string() } else { format!("{name} ({})", i + 1) };
        let body = bodies.iter().find(|b| b["name"] == copy).unwrap();
        let center = &body["center_of_mass"];
        assert!(
            (center[0].as_f64().unwrap() - x).abs() < 1e-6 && (center[2].as_f64().unwrap() - z).abs() < 1e-6,
            "{copy}: {body}, expected ({x}, {z})"
        );
        if i == 1 {
            assert!((body["bbox"]["min"][0].as_f64().unwrap() - f64::from(spacing[0])).abs() < 1e-6, "{body}");
        }
    }
}

#[test]
fn joined_block_lift_after_reopening_before_the_pattern() {
    lift_after_reopening("Block", [10, 10, 10], [15, 25, 15], 16, 30, [(5.0, 5.0), (20.0, 35.0), (45.0, 5.0), (60.0, 5.0)]);
}

#[test]
fn joined_peg_lift_after_reopening_before_the_pattern() {
    lift_after_reopening("Peg", [12, 8, 6], [18, 30, 18], 20, 25, [(6.0, 3.0), (24.0, 28.0), (54.0, 3.0), (72.0, 3.0)]);
}

/// The reverse change behind a suppressed Pattern. The names are already stored in
/// joined order when suppressed, so treating the saved list as separate copies would
/// give the renamed piece to copy 2.
#[test]
fn a_suppressed_pattern_reopens_with_its_last_joined_pieces() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "name": "Seed", "body_name": "Block"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({
            "bodies": ["Block"], "dir1": [1, 0, 0], "distance1": "count_list", "count1": 4, "spacing_list1": [15, 25, 15], "join": true, "name": "Row"
        }),
    );
    run(&mut s, "body.rename", json!({"body": "Block (3)", "name": "Far"}));
    let apart = pieces(&mut s);
    assert_eq!(apart[2], ("Far".to_string(), 40, 1000));
    run(&mut s, "timeline.edit", json!({"feature": "Seed", "set": {"length": "16"}}));
    assert_eq!(pieces(&mut s)[1], ("Far".to_string(), 40, 3100));
    run(&mut s, "timeline.suppress", json!({"feature": "Row", "suppressed": true}));
    run(&mut s, "timeline.edit", json!({"feature": "Seed", "set": {"length": "10"}}));
    let doc = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut reopened = Session::opened(doc, None);
    run(&mut reopened, "timeline.suppress", json!({"feature": "Row", "suppressed": false}));
    assert_eq!(pieces(&mut reopened), apart);
    assert!(reopened.doc.features.iter().all(|f| f.inactive_pattern_pieces.is_none()));
}

fn row_params() -> Value {
    json!({"bodies": ["Block"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20, "join": true, "name": "Row"})
}

fn add_row(s: &mut Session) {
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    let mut params = row_params();
    params["body_names"] = json!(["One", "Two", "Three"]);
    run(s, "solid.pattern.rectangular", params);
}

fn row(s: &Session) -> &solidcraft_doc::Feature {
    s.doc.features.iter().find(|f| f.name == "Row").unwrap()
}

fn suppress_row(s: &mut Session) {
    run(s, "timeline.suppress", json!({"feature": "Row", "suppressed": true}));
    assert!(row(s).inactive_pattern_pieces.is_some());
}

fn edit_row(s: &mut Session, redefine: bool, changes: Value) {
    if redefine {
        let mut params = row_params();
        params.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
        run(s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": params}));
    } else {
        run(s, "timeline.edit", json!({"feature": "Row", "set": changes}));
    }
}

/// Skipping copy 2 would ordinarily carry Two over to the first piece. A name
/// given while suppressed takes precedence, both in memory and after reopening.
#[test]
fn explicit_names_replace_the_suppressed_patterns_pieces() {
    for redefine in [false, true] {
        for names in [json!({"body_names": ["First", "Last"]}), json!({"body_name": "First"})] {
            let mut s = Session::default();
            add_row(&mut s);
            suppress_row(&mut s);
            let mut changes = names.clone();
            changes[if redefine { "skip" } else { "pattern.skip" }] = json!([2]);
            edit_row(&mut s, redefine, changes);
            assert!(row(&s).inactive_pattern_pieces.is_none());
            assert!(!s.noted_patterns.contains_key(&row(&s).id));
            let mut reopened = Session::opened(solidcraft_doc::format::read(&s.doc.to_json()).unwrap(), None);
            for session in [&mut s, &mut reopened] {
                run(session, "timeline.suppress", json!({"feature": "Row", "suppressed": false}));
                let made = pieces(session);
                assert_eq!(made[1], ("First".to_string(), 40, 1000), "{redefine} {names}");
                if names.get("body_names").is_some() {
                    assert_eq!(made[2], ("Last".to_string(), 60, 1000));
                }
            }
        }
    }
}

#[test]
fn leaving_and_returning_to_a_single_joined_source_discards_the_old_pieces() {
    for redefine in [false, true] {
        for change in [json!({"join": false}), json!({"bodies": ["Block", "Other"]})] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 30, 0], "body_name": "Other"}));
            add_row(&mut s);
            let before = pieces(&mut s);
            suppress_row(&mut s);
            edit_row(&mut s, redefine, change.clone());
            assert!(!solidcraft_doc::names_follow_copies(row(&s)));
            assert!(row(&s).inactive_pattern_pieces.is_none(), "{redefine} {change}");
            edit_row(&mut s, redefine, json!({"join": true, "bodies": ["Block"]}));
            assert!(solidcraft_doc::names_follow_copies(row(&s)));
            assert!(row(&s).inactive_pattern_pieces.is_none());
            run(&mut s, "timeline.suppress", json!({"feature": "Row", "suppressed": false}));
            assert_eq!(pieces(&mut s), before, "{redefine} {change}");
        }
    }
}

#[test]
fn stale_pieces_are_discarded_on_edit_without_dirtying_the_opened_design() {
    let mut s = Session::default();
    add_row(&mut s);
    suppress_row(&mut s);
    let dir = tempfile::tempdir().unwrap();
    for active in [true, false] {
        // Simulate a file saved with pieces on a built Pattern or one without Join.
        let mut design: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let pattern = design["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Row").unwrap();
        pattern["suppressed"] = json!(!active);
        pattern["join"] = json!(active);
        let path = dir.path().join(format!("stale-{active}.json"));
        std::fs::write(&path, design.to_string()).unwrap();
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": path}));
        assert!(!opened.is_dirty());
        assert!(row(&opened).inactive_pattern_pieces.is_some());
        run(&mut opened, "parameters.add", json!({"name": "gap", "expression": "10 mm"}));
        assert!(row(&opened).inactive_pattern_pieces.is_none());
    }
}

#[test]
fn saving_during_sketch_edit_only_keeps_pieces_for_patterns_that_stay_inactive() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("editing.sc");
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Earlier"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    add_row(&mut s);
    let mut hidden = row_params();
    hidden["name"] = json!("Hidden");
    hidden["dir1"] = json!([0, 1, 0]);
    run(&mut s, "solid.pattern.rectangular", hidden);
    run(&mut s, "timeline.suppress", json!({"feature": "Hidden", "suppressed": true}));
    run(&mut s, "sketch.edit", json!({"sketch": "Earlier"}));
    assert!(row(&s).inactive_pattern_pieces.is_some());
    run(&mut s, "file.save_as", json!({"path": path}));
    let (saved, _) = solidcraft_io::read_design_with_model(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(saved.marker, None);
    assert!(saved.feature(row(&s).id).unwrap().inactive_pattern_pieces.is_none());
    assert!(saved.features.iter().find(|f| f.name == "Hidden").unwrap().inactive_pattern_pieces.is_some());
    assert!(row(&s).inactive_pattern_pieces.is_some());
}

#[test]
fn paste_new_gives_a_suppressed_pattern_its_own_source_and_piece_names() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Rack"}));
    add_row(&mut s);
    suppress_row(&mut s);
    run(&mut s, "component.activate", json!({"component": "root"}));
    let copy = run(&mut s, "component.paste_new", json!({"component": "Rack", "translate": [0, 50, 0]}))["component"].as_u64().unwrap();
    let cloned = s.doc.features.iter().find(|f| f.component == copy && f.suppressed).unwrap();
    let saved = serde_json::to_value(&cloned.inactive_pattern_pieces).unwrap();
    assert_eq!(saved["source"], "Block (2)");
    assert_eq!(saved["names"], json!(["One (2)", "Two (2)", "Three (2)"]));
    let original = serde_json::to_value(&row(&s).inactive_pattern_pieces).unwrap();
    assert_eq!(original["source"], "Block");
    assert_eq!(original["names"], json!(["One", "Two", "Three"]));
    let id = cloned.id;
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"pattern.skip": [2]}}));
    run(&mut s, "timeline.suppress", json!({"feature": id, "suppressed": false}));
    assert_eq!(s.model.state().body("Two (2)").unwrap().feature, id);
    assert!(row(&s).suppressed);
}

#[test]
fn read_inactive_rejects_invalid_copy_places_and_piece_counts() {
    let mut s = Session::default();
    add_row(&mut s);
    suppress_row(&mut s);
    let valid = serde_json::to_value(row(&s)).unwrap();
    let copy = valid["inactive_pattern_pieces"]["copies"][0].clone();
    assert!(serde_json::from_value::<solidcraft_doc::Feature>(valid.clone()).is_ok());
    for (field, value) in [
        ("copies", Value::Array(vec![copy; solidcraft_doc::MAX_PATTERN_INSTANCES + 1])),
        ("made", json!([0, 1, 2, u64::MAX])),
        ("made", json!([0, 1, 2, 3])),
        ("made", json!([0, 1, 2, 2])),
        ("pieces", json!([[0], [0], [2]])),
        ("pieces", json!([[0], [1], [3]])),
        ("pieces", json!([[0], [], [2]])),
        ("names", json!(["One", "Two"])),
    ] {
        let mut invalid = valid.clone();
        invalid["inactive_pattern_pieces"][field] = value;
        let error = serde_json::from_value::<solidcraft_doc::Feature>(invalid).unwrap_err();
        assert!(error.to_string().contains("invalid copy places"), "{field}: {error}");
    }
}

/// #36370: `joined-pattern-skipping-a-copy-0.69.0.sc`, saved by SolidCraft 0.69.0, holds a
/// 40 x 40 x 5 plate, a pattern of it with Join on, four copies 100 apart and copy 2 skipped, and
/// a step that raises the top of Plate (3) by 1. The copies touch nothing, so each is a piece of
/// its own. 0.69.0 stored their names by place but read them one after another, so an edit there
/// renamed Plate (3) to `Plate (2) (2)` and the later step lost it. It opens as saved, with
/// nothing to say, and the names hold through edits.
#[test]
fn pieces_of_a_joined_pattern_saved_by_0_69_0_keep_their_names_through_edits() {
    let mut s = opened("joined-pattern-skipping-a-copy-0.69.0.sc");
    let bodies = |width: f64| [("Plate", 200.0 * width), ("Plate (2)", 200.0 * width), ("Plate (3)", 240.0 * width)];
    holds(&mut s, "shown as saved", &bodies(40.0));
    assert_eq!(s.settle_recheck(true), Vec::<String>::new());
    assert!(!s.is_dirty());
    for width in ["41", "42"] {
        wider(&mut s, width);
        holds(&mut s, width, &bodies(width.parse().unwrap()));
    }
}

/// `joined-pattern-with-a-renamed-piece-0.69.0.sc` is the same pattern (the plate 41 long) after
/// 0.69.0 had renamed the piece, the later step made on `Plate (2) (2)`. The name it was saved
/// with stays.
#[test]
fn a_piece_0_69_0_had_renamed_keeps_the_name_it_was_saved_with() {
    let mut s = opened("joined-pattern-with-a-renamed-piece-0.69.0.sc");
    let bodies = |width: f64| [("Plate", 205.0 * width), ("Plate (2)", 205.0 * width), ("Plate (2) (2)", 246.0 * width)];
    holds(&mut s, "shown as saved", &bodies(40.0));
    assert_eq!(s.settle_recheck(true), Vec::<String>::new());
    assert!(!s.is_dirty());
    wider(&mut s, "42");
    holds(&mut s, "after an edit", &bodies(42.0));
}

/// The same for a pattern of a picked body, for one with two copies skipped apart, for a piece
/// the user renamed, and for a skip added to a pattern made without one.
#[test]
fn pieces_of_a_joined_pattern_keep_their_names_whatever_is_skipped() {
    let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let of = |source: Value, count: u32, skip: Value| {
        let mut p = json!({"dir1": [1, 0, 0], "count1": count, "spacing1": 100, "join": true, "skip": skip, "name": "Row"});
        p.as_object_mut().unwrap().extend(source.as_object().unwrap().clone());
        p
    };
    let features = json!({"features": ["PlateBox"]});
    let plate = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "name": "PlateBox", "body_name": "Plate"}));
        s
    };
    let twice = |s: &mut Session, what: &str| {
        let made = names(s);
        for width in ["41", "42"] {
            wider(s, width);
            assert_eq!(names(s), made, "{what}, {width} wide");
        }
    };
    let cases = [
        ("a feature", of(features.clone(), 4, json!([2])), vec!["Plate", "Plate (2)", "Plate (3)"]),
        ("a body", of(json!({"bodies": ["Plate"]}), 4, json!([2])), vec!["Plate", "Plate (2)", "Plate (3)"]),
        ("two skips", of(features.clone(), 6, json!([2, 4])), vec!["Plate", "Plate (2)", "Plate (3)", "Plate (4)"]),
    ];
    for (what, params, made) in cases {
        let mut s = plate();
        run(&mut s, "solid.pattern.rectangular", params);
        assert_eq!(names(&s), made, "{what}");
        twice(&mut s, what);
        run(&mut s, "body.rename", json!({"body": "Plate (3)", "name": "End"}));
        assert_eq!(names(&s)[2], "End", "{what}");
        twice(&mut s, &format!("{what}, renamed"));
    }
    let mut s = plate();
    run(&mut s, "solid.pattern.rectangular", of(features.clone(), 5, json!([])));
    let skipped = of(features, 5, json!([3]));
    run(&mut s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": skipped}));
    assert_eq!(names(&s).len(), 4);
    twice(&mut s, "a skip added");
    let third = names(&s)[2].clone();
    run(&mut s, "body.rename", json!({"body": third, "name": "End"}));
    twice(&mut s, "a skip added, renamed");
}

/// Every piece's name, place along x and volume, in order along x.
fn pieces(s: &mut Session) -> Vec<(String, i64, i64)> {
    let m = run(s, "inspect.measure", json!({}));
    let of = |b: &Value| {
        let x = b["bbox"]["min"][0].as_f64().unwrap().round() as i64;
        (b["name"].as_str().unwrap().to_string(), x, b["volume_mm3"].as_f64().unwrap().round() as i64)
    };
    let mut all: Vec<_> = m["bodies"].as_array().unwrap().iter().map(of).collect();
    all.sort_by_key(|p| p.1);
    all
}

/// Five 40 x 40 x 5 plates 100 apart, one renamed to End and its top raised by 1 (9600 mm³ where
/// the others have 8000). While copies are skipped every other piece keeps its name, and once they
/// are back End is the same piece and is raised again.
#[test]
fn a_skipped_copy_of_a_joined_pattern_has_its_name_again_when_it_is_back() {
    for (named, x, skip, left) in [
        ("Plate (3)", 200, json!([3]), vec![("Plate", 0), ("Plate (2)", 100), ("Plate (4)", 300), ("Plate (5)", 400)]),
        ("Plate (4)", 300, json!([2, 3, 4]), vec![("Plate", 0), ("Plate (5)", 400)]),
    ] {
        for source in [json!({"features": ["PlateBox"]}), json!({"bodies": ["Plate"]})] {
            let row = |skip: &Value| {
                let mut p = json!({"dir1": [1, 0, 0], "count1": 5, "spacing1": 100, "join": true, "skip": skip, "name": "Row"});
                p.as_object_mut().unwrap().extend(source.as_object().unwrap().clone());
                p
            };
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "name": "PlateBox", "body_name": "Plate"}));
            run(&mut s, "solid.pattern.rectangular", row(&json!([])));
            run(&mut s, "body.rename", json!({"body": named, "name": "End"}));
            run(&mut s, "solid.offset_face", json!({"body": "End", "faces": [[x + 5, 5, 5]], "distance": 1, "name": "Raise"}));
            let whole = pieces(&mut s);
            assert!(whole.contains(&("End".to_string(), x, 9600)), "{whole:?}");
            let again = |s: &mut Session, skip: &Value| {
                run(s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": row(skip)}));
            };
            again(&mut s, &skip);
            let left: Vec<_> = left.iter().map(|(name, x)| (name.to_string(), *x, 8000)).collect();
            assert_eq!(pieces(&mut s), left, "{named} skipped, {source}");
            again(&mut s, &json!([]));
            assert_eq!(pieces(&mut s), whole, "{named} back, {source}");
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        }
    }
}

/// Five plates again, with copy 2 or 3 skipped from the start and a step on the piece after it.
/// The copy that comes back has no name stored, so it takes a number no other piece has, and the
/// step stays on its piece with the skip off and on again.
#[test]
fn a_copy_skipped_from_the_start_takes_no_other_pieces_name_when_it_is_back() {
    for (skip, named, x, with_skip, without) in [
        (
            2,
            "Plate (2)",
            200,
            vec![("Plate", 0), ("Plate (2)", 200), ("Plate (3)", 300), ("Plate (4)", 400)],
            vec![("Plate", 0), ("Plate (5)", 100), ("Plate (2)", 200), ("Plate (3)", 300), ("Plate (4)", 400)],
        ),
        (
            3,
            "Plate (3)",
            300,
            vec![("Plate", 0), ("Plate (2)", 100), ("Plate (3)", 300), ("Plate (4)", 400)],
            vec![("Plate", 0), ("Plate (2)", 100), ("Plate (5)", 200), ("Plate (3)", 300), ("Plate (4)", 400)],
        ),
    ] {
        for source in [json!({"features": ["PlateBox"]}), json!({"bodies": ["Plate"]})] {
            let row = |skip: Value| {
                let mut p = json!({"dir1": [1, 0, 0], "count1": 5, "spacing1": 100, "join": true, "skip": skip, "name": "Row"});
                p.as_object_mut().unwrap().extend(source.as_object().unwrap().clone());
                p
            };
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "name": "PlateBox", "body_name": "Plate"}));
            run(&mut s, "solid.pattern.rectangular", row(json!([skip])));
            run(&mut s, "solid.offset_face", json!({"body": named, "faces": [[x + 5, 5, 5]], "distance": 1, "name": "Raise"}));
            let want = |all: &[(&str, i64)]| -> Vec<(String, i64, i64)> {
                all.iter().map(|(name, at)| (name.to_string(), *at, if *at == x { 9600 } else { 8000 })).collect()
            };
            assert_eq!(pieces(&mut s), want(&with_skip), "copy {skip} skipped, {source}");
            for (skipped, all) in [(json!([]), &without), (json!([skip]), &with_skip), (json!([]), &without)] {
                run(&mut s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": row(skipped.clone())}));
                assert_eq!(pieces(&mut s), want(all), "copy {skip}, then {skipped} skipped, {source}");
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
            }
        }
    }
}

/// With copy 2 skipped and a step on the piece after it, the copies are moved together until they
/// touch and apart again. Every name waits in its copy's place, so the step is on its piece again,
/// with the skip off and on too.
#[test]
fn pieces_of_a_joined_pattern_have_their_names_again_after_the_copies_touched() {
    let row = |skip: Value, spacing: u32| json!({"features": ["PlateBox"], "dir1": [1, 0, 0], "count1": 5, "spacing1": spacing, "join": true, "skip": skip, "name": "Row"});
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "name": "PlateBox", "body_name": "Plate"}));
    run(&mut s, "solid.pattern.rectangular", row(json!([2]), 100));
    run(&mut s, "solid.offset_face", json!({"body": "Plate (2)", "faces": [[205, 5, 5]], "distance": 1, "name": "Raise"}));
    let apart = pieces(&mut s);
    assert_eq!(apart[1], ("Plate (2)".to_string(), 200, 9600));
    let again = |s: &mut Session, skip: Value, spacing: u32| {
        run(s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": row(skip, spacing)}));
        pieces(s)
    };
    // Copies 3 to 5 are one piece, 120 x 40 x 5, called Plate (2), so the step raises all of its top.
    let touching: Vec<_> = again(&mut s, json!([2]), 40).into_iter().map(|p| (p.1, p.2)).collect();
    assert_eq!(touching, [(0, 8000), (80, 28800)]);
    assert_eq!(again(&mut s, json!([2]), 100), apart);
    let mut back = apart.clone();
    back.insert(1, ("Plate (5)".to_string(), 100, 8000));
    assert_eq!(again(&mut s, json!([]), 100), back);
    assert_eq!(again(&mut s, json!([2]), 100), apart);

    // The same for copies that touch when the pattern is made.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "name": "PlateBox", "body_name": "Plate"}));
    run(&mut s, "solid.pattern.rectangular", row(json!([2]), 40));
    again(&mut s, json!([2]), 100);
    run(&mut s, "solid.offset_face", json!({"body": "Plate (2)", "faces": [[205, 5, 5]], "distance": 1, "name": "Raise"}));
    assert_eq!(pieces(&mut s), apart);
    assert_eq!(again(&mut s, json!([]), 100), back);
    assert_eq!(again(&mut s, json!([2]), 100), apart);
}

/// The copies are moved together until they touch, and the piece is renamed to End.
/// Apart again, the name is on the first copy made and stays there with the skip off and on: it is
/// stored in that copy's place, not in the skipped one's. The other copies have the names they had,
/// also after another body is renamed while they touch. With copy 2 skipped the piece is copies 3
/// to 5 and is raised by 1, and the step stays with the name. With copy 3 skipped it is copies 4 and
/// 5, as copy 2 touches the plate itself: it is `Plate (3)` like copy 4, and the name goes to copy 4.
#[test]
fn a_piece_renamed_while_the_copies_touch_keeps_its_name_when_they_are_apart() {
    let row = |skip: Value, spacing: u32| json!({"features": ["PlateBox"], "dir1": [1, 0, 0], "count1": 5, "spacing1": spacing, "join": true, "skip": skip, "name": "Row"});
    // The skipped copy, where the piece renamed lies while the copies touch, and where it lies apart.
    for (skip, touching, apart) in [(2, 80, 200), (3, 120, 300)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "name": "PlateBox", "body_name": "Plate"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 200, 0], "name": "OtherBox", "body_name": "Other"}));
        run(&mut s, "solid.pattern.rectangular", row(json!([skip]), 100));
        let again = |s: &mut Session, skip: Value, spacing: u32| {
            run(s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": row(skip, spacing)}));
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        };
        let copies = |s: &mut Session| pieces(s).into_iter().filter(|p| p.0 != "Plate" && !p.0.starts_with("Other")).collect::<Vec<_>>();
        let before = copies(&mut s);
        again(&mut s, json!([skip]), 40);
        run(&mut s, "body.rename", json!({"body": format!("Plate ({skip})"), "name": "End"}));
        // How many copies the piece is, and what each of them holds.
        let (touch, each) = if skip == 2 { (3, 9600) } else { (2, 8000) };
        if skip == 2 {
            run(&mut s, "solid.offset_face", json!({"body": "End", "faces": [[touching + 5, 5, 5]], "distance": 1, "name": "Raise"}));
        }
        run(&mut s, "body.rename", json!({"body": "Other", "name": "Other one"}));
        assert_eq!(copies(&mut s), [("End".to_string(), touching, touch * each)], "copy {skip} skipped, touching");
        again(&mut s, json!([skip]), 100);
        let mut want = before;
        want[skip - 2] = ("End".to_string(), apart, each);
        assert_eq!(copies(&mut s), want, "copy {skip} skipped, apart");
        let mut all = want.clone();
        all.insert(skip - 2, ("Plate (5)".to_string(), 100 * (skip as i64 - 1), 8000));
        for (skipped, want) in [(json!([]), &all), (json!([skip]), &want)] {
            again(&mut s, skipped.clone(), 100);
            assert_eq!(&copies(&mut s), want, "copy {skip}, then {skipped} skipped");
        }
    }
}

/// Five 40 x 40 x 5 plates, copy 2 skipped, moved together until copies 3 to 5 are one piece, which
/// is moved up by 20. The piece keeps its name and the move when its first copy is skipped too, or
/// skipped in place of copy 2, and once the skip is off again. Apart, name and move stay with the
/// copy that has them. The same with the piece renamed first.
#[test]
fn a_piece_keeps_its_name_and_move_when_its_first_copy_is_skipped_while_the_copies_touch() {
    let row = |skip: Value, spacing: u32| json!({"features": ["PlateBox"], "dir1": [1, 0, 0], "count1": 5, "spacing1": spacing, "join": true, "skip": skip, "name": "Row"});
    for name in ["Plate (2)", "End"] {
        let start = || {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "name": "PlateBox", "body_name": "Plate"}));
            run(&mut s, "solid.pattern.rectangular", row(json!([2]), 100));
            run(&mut s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": row(json!([2]), 40)}));
            if name != "Plate (2)" {
                run(&mut s, "body.rename", json!({"body": "Plate (2)", "name": name}));
            }
            run(&mut s, "solid.move", json!({"bodies": [name], "translate": [0, 0, 20], "name": "Lift"}));
            s
        };
        // The piece moved up: its name and its two ends along x.
        let lifted = |s: &mut Session, skip: Value, spacing: u32| {
            run(s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": row(skip, spacing)}));
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
            let m = run(s, "inspect.measure", json!({}));
            let at = |b: &Value, end: &str, axis: usize| b["bbox"][end][axis].as_f64().unwrap().round() as i64;
            let up: Vec<_> = m["bodies"].as_array().unwrap().iter().filter(|b| at(b, "min", 2) == 20).collect();
            up.iter().map(|b| (b["name"].as_str().unwrap().to_string(), at(b, "min", 0), at(b, "max", 0))).collect::<Vec<_>>()
        };
        let is = |from: i64, to: i64| vec![(name.to_string(), from, to)];
        // Copy 3 skipped too, the copies apart, then copy 3 back.
        let mut s = start();
        assert_eq!(lifted(&mut s, json!([2, 3]), 40), is(120, 200), "copy 3 skipped");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(lifted(&mut s, json!([2]), 100), is(200, 240), "undone and apart");
        let mut s = start();
        assert_eq!(lifted(&mut s, json!([2, 3]), 40), is(120, 200), "copy 3 skipped");
        assert_eq!(lifted(&mut s, json!([2, 3]), 100), is(300, 340), "copy 3 skipped, apart");
        assert_eq!(lifted(&mut s, json!([2]), 100), is(300, 340), "copy 3 back, apart");
        // The skip on copy 3 off again while the copies touch, or moved there from copy 2 and back.
        for (skip, to) in [(json!([2, 3]), is(120, 200)), (json!([3]), is(120, 200))] {
            let mut s = start();
            assert_eq!(lifted(&mut s, skip.clone(), 40), to, "{skip}");
            assert_eq!(lifted(&mut s, json!([2]), 40), is(80, 200), "{skip}, then copy 3 back");
            assert_eq!(lifted(&mut s, json!([2]), 100), is(200, 240), "{skip}, then copy 3 back, apart");
        }
    }
}

/// Plates of 40 x 40 x 5 moved together until they are two pieces beside the first plate, each moved
/// up by its own height. Whichever copies are skipped then, each piece keeps its own name and move,
/// or, when all its copies are skipped, its move fails and says which body it misses: it never
/// lands on the other piece. The skip off again, both are as they were.
#[test]
fn the_moves_of_two_pieces_never_land_on_each_other_when_copies_are_skipped() {
    type Up = Vec<(String, i64, i64, i64)>;
    // The pieces moved up: name, both ends along x, and height.
    let up = |s: &mut Session| -> Up {
        let m = run(s, "inspect.measure", json!({}));
        let at = |b: &Value, end: &str, axis: usize| b["bbox"][end][axis].as_f64().unwrap().round() as i64;
        let all = m["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| (b["name"].as_str().unwrap().to_string(), at(b, "min", 0), at(b, "max", 0), at(b, "min", 2)));
        all.filter(|b| b.3 != 0).collect()
    };
    let row = |count: u32, skip: &[u32], spacing: u32| json!({"features": ["PlateBox"], "dir1": [1, 0, 0], "count1": count, "spacing1": spacing, "join": true, "skip": skip, "name": "Row"});
    let again = |s: &mut Session, count: u32, skip: &[u32], spacing: u32| {
        run(s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": row(count, skip, spacing)}));
    };
    let start = |count: u32, skip: &[u32]| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "name": "PlateBox", "body_name": "Plate"}));
        run(&mut s, "solid.pattern.rectangular", row(count, skip, 100));
        again(&mut s, count, skip, 40);
        let made: Vec<String> = pieces(&mut s).into_iter().map(|p| p.0).filter(|name| name != "Plate").collect();
        for (made, name, height) in [(&made[0], "A", 20), (&made[1], "B", 50)] {
            run(&mut s, "body.rename", json!({"body": made, "name": name}));
            run(&mut s, "solid.move", json!({"bodies": [name], "translate": [0, 0, height], "name": format!("Lift {name}")}));
        }
        s
    };
    let is = |a: Option<(i64, i64)>, b: Option<(i64, i64)>| -> Up {
        let one = |name: &str, x: Option<(i64, i64)>, z: i64| x.map(|(from, to)| (name.to_string(), from, to, z));
        one("A", a, 20).into_iter().chain(one("B", b, 50)).collect()
    };
    // Copies, the ones skipped, and where A and B are; then the ones skipped by the edit, and where
    // A and B are after it. The last two take all of A, and all of B.
    let nine = (Some((80, 200)), Some((240, 360)));
    let cases: [(u32, &[u32], _, &[u32], _, _); 7] = [
        (9, &[2, 6], nine, &[2, 3, 6], Some((120, 200)), Some((240, 360))),
        (9, &[2, 6], nine, &[2, 3, 6, 7], Some((120, 200)), Some((280, 360))),
        (9, &[2, 6], nine, &[2, 6, 7], Some((80, 200)), Some((280, 360))),
        (9, &[2, 6], nine, &[2, 5, 6], Some((80, 160)), Some((240, 360))),
        (9, &[2, 6], nine, &[2, 6, 9], Some((80, 200)), Some((240, 320))),
        (6, &[2, 4], (Some((80, 120)), Some((160, 240))), &[2, 3, 4], None, Some((160, 240))),
        (6, &[2, 5], (Some((80, 160)), Some((200, 240))), &[2, 5, 6], Some((80, 160)), None),
    ];
    for (count, from, (a, b), to, a_after, b_after) in cases {
        let mut s = start(count, from);
        assert_eq!(up(&mut s), is(a, b), "{count} copies, {from:?} skipped");
        again(&mut s, count, to, 40);
        assert_eq!(up(&mut s), is(a_after, b_after), "{from:?} to {to:?}");
        for (name, there) in [("A", a_after), ("B", b_after)] {
            let lift = s.doc.features.iter().find(|f| f.name == format!("Lift {name}")).unwrap().id;
            let said = s.model.result(lift).unwrap().error.as_ref().map(|e| e.to_string());
            assert_eq!(said.is_none(), there.is_some(), "Lift {name}, {from:?} to {to:?}: {said:?}");
            assert!(said.is_none_or(|e| e.contains(&format!("`{name}`"))), "Lift {name} names the body it misses");
        }
        again(&mut s, count, from, 40);
        assert_eq!(up(&mut s), is(a, b), "{to:?} back to {from:?}");
        // Apart, each move is on one copy of its own piece, also with other copies skipped then; and
        // back together, on the piece.
        let own = |s: &mut Session, held: Option<(i64, i64)>, name: &str| {
            let there: Vec<i64> = up(s).iter().filter(|b| b.0 == name).map(|b| b.1 / 100 * 40).collect();
            assert!(there.len() < 2 && there.iter().all(|x| held.is_some_and(|(from, to)| (from..to).contains(x))), "{name} at {there:?}, {held:?}");
            there.len()
        };
        again(&mut s, count, from, 100);
        assert_eq!((own(&mut s, a, "A"), own(&mut s, b, "B")), (1, 1), "{from:?} apart");
        again(&mut s, count, to, 100);
        own(&mut s, a, "A");
        own(&mut s, b, "B");
        again(&mut s, count, to, 40);
        let left = up(&mut s);
        assert!(left.iter().all(|piece| is(a_after, b_after).contains(piece)), "{to:?} together again: {left:?}");
    }
    // A move on each copy: one that lost its copy's name isn't given another copy's either, also when
    // that copy had no name yet and is numbered now.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "name": "PlateBox", "body_name": "Plate"}));
    run(&mut s, "solid.pattern.rectangular", row(6, &[4], 100));
    for (name, copy) in [("Plate (2)", 2), ("Plate (3)", 3), ("Plate (4)", 5), ("Plate (5)", 6)] {
        run(&mut s, "solid.move", json!({"bodies": [name], "translate": [0, 0, 10 * copy]}));
    }
    again(&mut s, 6, &[2, 4], 40);
    assert_eq!(up(&mut s), [("Plate (3)".to_string(), 80, 120, 30), ("Plate (4)".to_string(), 160, 240, 50)]);
    again(&mut s, 6, &[2, 5], 100);
    let moved: Vec<_> = up(&mut s).into_iter().map(|b| (b.1, b.3)).collect();
    assert_eq!(moved, [(200, 30), (500, 50)], "copy 5's move went on with copy 6 of its piece, copy 4 has none");
    // Three rows of three, each row one piece: the row of the plate itself and two more, moved up.
    // With the middle copy of the second row skipped, its first copy keeps the move, and the third
    // row, a later piece whose first copy is an earlier one, its own.
    let rows = |skip: &[u32]| json!({"features": ["PlateBox"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 40, "dir2": [0, 1, 0], "count2": 3, "spacing2": 100, "join": true, "skip": skip, "name": "Row"});
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "name": "PlateBox", "body_name": "Plate"}));
    run(&mut s, "solid.pattern.rectangular", rows(&[]));
    for (name, y, height) in [("Plate (2)", 100, 20), ("Plate (3)", 200, 50)] {
        run(&mut s, "solid.move", json!({"bodies": [name], "translate": [0, 0, height]}));
        let m = run(&mut s, "inspect.measure", json!({}));
        assert!(
            m["bodies"].as_array().unwrap().iter().any(|b| b["name"] == name && b["bbox"]["min"][1].as_f64().unwrap().round() as i64 == y),
            "{name} is the row at {y}"
        );
    }
    let whole = [("Plate (2)".to_string(), 0, 120, 20), ("Plate (3)".to_string(), 0, 120, 50)];
    for (skip, second) in [(vec![5], 40), (vec![], 120)] {
        run(&mut s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": rows(&skip)}));
        let mut now = up(&mut s);
        now.sort_by_key(|b| b.3);
        assert_eq!(now, [("Plate (2)".to_string(), 0, second, 20), whole[1].clone()], "{skip:?} skipped");
    }
    // The skip and the spacing in one edit: A goes on with the next copy of its piece, copy 4.
    let mut one = Session::default();
    run(&mut one, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "name": "PlateBox", "body_name": "Plate"}));
    run(&mut one, "solid.pattern.rectangular", row(5, &[2], 100));
    again(&mut one, 5, &[2], 40);
    run(&mut one, "body.rename", json!({"body": "Plate (2)", "name": "A"}));
    run(&mut one, "solid.move", json!({"bodies": ["A"], "translate": [0, 0, 20], "name": "Lift A"}));
    again(&mut one, 5, &[2, 3], 100);
    assert_eq!(up(&mut one), is(Some((300, 340)), None), "copy 3 skipped and the copies apart");
}

/// Nine plates 40 apart with copies 2 and 6 skipped are the pieces A (copies 3 to 5, moved up by 20)
/// and B (copies 7 to 9, by 50): once saved by 0.69.0, and once made here with the copies touching
/// from the start. Both have the pieces' names one after another. Spread apart, each move is on the
/// first copy left of its own piece, and with the copies together again on the piece. 0.69.0 moves
/// B's to copy 4.
#[test]
fn the_moves_of_two_pieces_whose_names_are_stored_in_order_stay_with_their_copies() {
    let row = |skip: &[u32], spacing: u32| json!({"features": ["PlateBox"], "dir1": [1, 0, 0], "count1": 9, "spacing1": spacing, "join": true, "skip": skip, "name": "Row"});
    let made = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "name": "PlateBox", "body_name": "Plate"}));
        run(&mut s, "solid.pattern.rectangular", row(&[2, 6], 40));
        let names: Vec<String> = pieces(&mut s).into_iter().map(|p| p.0).filter(|name| name != "Plate").collect();
        for (old, name, height) in [(&names[0], "A", 20), (&names[1], "B", 50)] {
            run(&mut s, "body.rename", json!({"body": old, "name": name}));
            run(&mut s, "solid.move", json!({"bodies": [name], "translate": [0, 0, height]}));
        }
        s
    };
    // Name, x and height of the bodies moved up.
    let up = |s: &mut Session| -> Vec<(String, i64, i64)> {
        let m = run(s, "inspect.measure", json!({}));
        let at = |b: &Value, axis: usize| b["bbox"]["min"][axis].as_f64().unwrap().round() as i64;
        let mut all: Vec<_> = m["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| (b["name"].as_str().unwrap().to_string(), at(b, 0), at(b, 2)))
            .filter(|b| b.2 != 0)
            .collect();
        all.sort_by_key(|b| b.2);
        all
    };
    let is = |a: i64, b: i64| [("A".to_string(), a, 20), ("B".to_string(), b, 50)];
    for start in [&(|| opened("joined-pattern-two-moved-pieces-0.69.0.sc")) as &dyn Fn() -> Session, &made] {
        for (skip, a, b) in [(&[2, 6][..], 3, 7), (&[2, 3, 6], 4, 7), (&[2, 3, 6, 7], 4, 8), (&[2, 6, 8], 3, 7)] {
            let mut s = start();
            s.settle_recheck(true);
            assert_eq!(up(&mut s), is(80, 240), "as it was");
            for (skip, spacing, a, b) in [(skip, 100, (a - 1) * 100, (b - 1) * 100), (skip, 40, (a - 1) * 40, (b - 1) * 40), (&[2, 6], 40, 80, 240)] {
                run(&mut s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": row(skip, spacing)}));
                assert_eq!(up(&mut s), is(a, b), "{skip:?} skipped, {spacing} apart");
            }
            for _ in 0..3 {
                run(&mut s, "edit.undo", json!({}));
            }
            assert_eq!(up(&mut s), is(80, 240), "undone");
        }
    }
}

/// Six plates 100 apart, each copy moved up by ten times its number. However the pattern is changed
/// (its count with its skips, `timeline.edit`, a parameter, or a longer plate), each move is on a
/// piece with its own copy, or on what is left of the piece it was on, or fails and says which body
/// it misses.
#[test]
fn moves_stay_with_their_copies_whichever_command_changes_the_pattern() {
    let row = |count: u32, skip: &[u32], spacing: &str| json!({"features": ["PlateBox"], "dir1": [1, 0, 0], "count1": count, "spacing1": spacing, "join": true, "skip": skip, "name": "Row"});
    let start = |skip: &[u32]| {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "sp", "expression": "100 mm"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "name": "PlateBox", "body_name": "Plate"}));
        run(&mut s, "solid.pattern.rectangular", row(6, skip, "sp"));
        for (name, x, _) in pieces(&mut s).into_iter().skip(1) {
            run(&mut s, "solid.move", json!({"bodies": [name], "translate": [0, 0, (x / 100 + 1) * 10], "name": format!("Lift {}", x / 100 + 1)}));
        }
        s
    };
    // The bodies moved up: both ends along x, and height.
    let up = |s: &mut Session| -> Vec<(i64, i64, i64)> {
        let m = run(s, "inspect.measure", json!({}));
        let at = |b: &Value, end: &str, axis: usize| b["bbox"][end][axis].as_f64().unwrap().round() as i64;
        let mut all: Vec<_> =
            m["bodies"].as_array().unwrap().iter().map(|b| (at(b, "min", 0), at(b, "max", 0), at(b, "min", 2))).filter(|b| b.2 != 0).collect();
        all.sort_unstable();
        all
    };
    // The moves that failed; each names the body it misses.
    let lost = |s: &Session| -> Vec<String> {
        let lifts = s.doc.features.iter().filter(|f| f.name.starts_with("Lift"));
        let failed = lifts.filter_map(|f| s.model.result(f.id).unwrap().error.as_ref().map(|e| (f.name.clone(), e.to_string())));
        failed.map(|(name, e)| if e.contains("unknown body `Plate (") { name } else { panic!("{name}: {e}") }).collect()
    };
    let redefine = |s: &mut Session, count: u32, skip: &[u32], spacing: &str| {
        run(s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": row(count, skip, spacing)}));
    };
    let lifts = |copies: &[u32]| copies.iter().map(|k| format!("Lift {k}")).collect::<Vec<_>>();

    // Two more copies, others skipped, and 40 apart: copy 4 alone, and copies 6 to 8.
    let mut s = start(&[2]);
    assert_eq!(up(&mut s), [(200, 240, 30), (300, 340, 40), (400, 440, 50), (500, 540, 60)]);
    redefine(&mut s, 8, &[3, 5], "40 mm");
    assert_eq!((up(&mut s), lost(&s)), (vec![(120, 160, 40), (200, 320, 60)], lifts(&[3, 5])), "count 8");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((up(&mut s).len(), lost(&s).len()), (4, 0), "undone");

    // The same with the count as it was, by `timeline.edit`.
    let mut s = start(&[2]);
    run(&mut s, "timeline.edit", json!({"feature": "Row", "set": {"pattern.skip": [3, 5], "pattern.spacing1": "40 mm"}}));
    assert_eq!((up(&mut s), lost(&s)), (vec![(120, 160, 40), (200, 240, 60)], lifts(&[3, 5])), "timeline.edit");

    // Fewer copies, and as many as before again.
    let mut s = start(&[2]);
    redefine(&mut s, 4, &[2], "sp");
    assert_eq!((up(&mut s), lost(&s)), (vec![(200, 240, 30), (300, 340, 40)], lifts(&[5, 6])), "count 4");
    redefine(&mut s, 6, &[2], "sp");
    assert_eq!((up(&mut s).len(), lost(&s).len()), (4, 0), "count 6 again");

    // Together by the parameter: copies 5 and 6 are one piece, moved with copy 5. With copy 5
    // skipped too, its move stays on what is left of the piece; copy 4 never had one.
    let mut s = start(&[2, 4]);
    run(&mut s, "parameters.change", json!({"name": "sp", "expression": "40 mm"}));
    assert_eq!((up(&mut s), lost(&s)), (vec![(80, 120, 30), (160, 240, 50)], lifts(&[6])), "together");
    redefine(&mut s, 6, &[3, 5], "sp");
    assert_eq!((up(&mut s), lost(&s)), (vec![(200, 240, 50)], lifts(&[3, 6])), "copies 3 and 5 skipped");

    // Other copies skipped while apart, then together by the parameter alone: copy 4 is a piece of
    // its own both times, and its move doesn't go to copy 6.
    let mut s = start(&[2, 5]);
    redefine(&mut s, 6, &[3, 5], "sp");
    assert_eq!((up(&mut s), lost(&s)), (vec![(300, 340, 40), (500, 540, 60)], lifts(&[3])), "copies 3 and 5 skipped, apart");
    run(&mut s, "parameters.change", json!({"name": "sp", "expression": "40 mm"}));
    assert_eq!((up(&mut s), lost(&s)), (vec![(120, 160, 40), (200, 240, 60)], lifts(&[3])), "then 40 apart");

    // Together and apart again, by the parameter and by the length of the plate.
    for (command, there, back) in [
        ("parameters.change", json!({"name": "sp", "expression": "40 mm"}), json!({"name": "sp", "expression": "100 mm"})),
        ("timeline.edit", json!({"feature": "PlateBox", "set": {"length": "100"}}), json!({"feature": "PlateBox", "set": {"length": "40"}})),
    ] {
        let mut s = start(&[2, 5]);
        let apart = up(&mut s);
        run(&mut s, command, there);
        assert_eq!((up(&mut s).iter().map(|b| b.2).collect::<Vec<_>>(), lost(&s)), (vec![30, 60], lifts(&[4])), "{command}: copies 3 and 4 are one");
        run(&mut s, command, back);
        assert_eq!((up(&mut s), lost(&s)), (apart, vec![]), "{command}: apart again");
    }
}

/// A move whose piece is gone says so, names the pattern and asks for the piece again: with a
/// default name, and with a name given to the piece. A piece that a step in between used up, and a
/// name no pattern gives, have the plain message.
#[test]
fn a_move_whose_piece_is_gone_says_why() {
    let row =
        |skip: &[u32]| json!({"features": ["PlateBox"], "dir1": [1, 0, 0], "count1": 4, "spacing1": 100, "join": true, "skip": skip, "name": "Row"});
    let start = |moved: &str| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0], "name": "PlateBox", "body_name": "Plate"}));
        run(&mut s, "solid.pattern.rectangular", row(&[]));
        if moved == "End" {
            run(&mut s, "body.rename", json!({"body": "Plate (4)", "name": "End"}));
        }
        run(&mut s, "solid.move", json!({"bodies": [moved], "translate": [0, 0, 10], "name": "Lift"}));
        s
    };
    let error = |s: &Session| {
        let lift = s.doc.features.iter().find(|f| f.name == "Lift").unwrap().id;
        s.model.result(lift).unwrap().error.as_ref().map(|e| e.to_string())
    };
    for name in ["Plate (4)", "End"] {
        let mut s = start(name);
        assert_eq!(error(&s), None);
        run(&mut s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": row(&[4])}));
        let said = error(&s).unwrap();
        assert!(said.contains(&format!("unknown body `{name}`: none of the pieces of Row has this name now; pick the piece again")), "{said}");
        run(&mut s, "timeline.redefine", json!({"feature": "Row", "command": "solid.pattern.rectangular", "params": row(&[])}));
        assert_eq!(error(&s), None, "{name} is back");
    }
    let mut s = start("Plate (4)");
    run(&mut s, "solid.remove", json!({"bodies": ["Plate (3)"]}));
    for name in ["Plate (3)", "Nope"] {
        let said = s.execute("solid.move", &json!({"bodies": [name], "translate": [0, 0, 1]})).unwrap_err().to_string();
        assert!(!said.contains("pieces of"), "{name}: {said}");
    }
}

/// Renaming the seed body while rolled back before an initially touching joined pattern remaps
/// the saved piece names as well as `body_names`, so changing the count, reopening, and rolling
/// forward keeps the renamed copy (`Plate (2)`) instead of reverting to the pre-rename `Block (2)`.
#[test]
fn renaming_a_rolled_back_seed_remaps_saved_inactive_pattern_pieces() {
    for reopen in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "name": "Seed", "body_name": "Block"}));
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"bodies": ["Block"], "dir1": [1, 0, 0], "count1": 5, "spacing1": 10, "join": true, "skip": [2], "name": "Row"}),
        );
        assert_eq!(pieces(&mut s), vec![("Block".to_string(), 0, 1000), ("Block (2)".to_string(), 20, 3000)], "reopen={reopen}");
        assert!(!row(&s).pattern_names_by_place, "initial touching row stores names without by_place");

        run(&mut s, "timeline.rollback", json!({"feature": "Seed"}));
        run(&mut s, "body.rename", json!({"body": "Block", "name": "Plate"}));
        run(&mut s, "timeline.edit", json!({"feature": "Row", "set": {"pattern.count1": 6}}));
        let saved = row(&s).inactive_pattern_pieces.as_ref().expect("rolled-back pattern keeps saved pieces");
        assert_eq!(saved.source(), "Plate", "reopen={reopen}");
        assert_eq!(saved.names(), ["Plate (2)"], "reopen={reopen}");

        if reopen {
            let file = tempfile::NamedTempFile::new().unwrap();
            let path = file.path().to_str().unwrap().to_string();
            run(&mut s, "file.save", json!({"path": path}));
            let mut reopened = Session::default();
            run(&mut reopened, "doc.open", json!({"path": path}));
            s = reopened;
        }
        run(&mut s, "timeline.roll_to_end", json!({}));
        assert_eq!(pieces(&mut s), vec![("Plate".to_string(), 0, 1000), ("Plate (2)".to_string(), 20, 4000)], "reopen={reopen}");
        assert!(row(&s).inactive_pattern_pieces.is_none(), "reopen={reopen}");
    }
}

/// A 10 mm cube, a Grid of it with 2 along X at `along` and 2 along Y at 30, and a joined Row of both,
/// 2 along X at 200 (#43608). Each copy of Row makes several pieces.
fn joined_grid(along: u32) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "name": "Post"}));
    add_grid_and_row(&mut s, along);
    s
}

/// The Grid and the Row of [`joined_grid`], of the feature Post.
fn add_grid_and_row(s: &mut Session, along: u32) {
    let grid = json!({"features": ["Post"], "dir1": [1, 0, 0], "count1": 2, "spacing1": along, "dir2": [0, 1, 0], "count2": 2, "spacing2": 30, "name": "Grid"});
    run(s, "solid.pattern.rectangular", grid);
    let row = json!({"features": ["Post", "Grid"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 200, "join": true, "name": "Row"});
    run(s, "solid.pattern.rectangular", row);
}

fn lay_out_grid(s: &mut Session, count1: u32, count2: u32) {
    run(s, "timeline.edit", json!({"feature": "Grid", "set": {"pattern.count1": count1, "pattern.count2": count2}}));
}

/// The corner nearest the origin of every body, in x and y, and its volume in mm³, by its name.
fn corners(s: &mut Session) -> std::collections::BTreeMap<String, (i64, i64, i64)> {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap().iter().map(|b| {
        let (min, volume) = (&b["bbox"]["min"], b["volume_mm3"].as_f64().unwrap());
        let [x, y] = [0, 1].map(|axis| min[axis].as_f64().unwrap().round() as i64);
        (b["name"].as_str().unwrap().to_string(), (x, y, volume.round() as i64))
    });
    bodies.collect()
}

/// The bodies more than 4 mm above the lowest one: those a Move by 5 mm up is on.
fn raised(s: &mut Session) -> Vec<String> {
    let m = run(s, "inspect.measure", json!({}));
    let bottoms: Vec<(String, f64)> =
        m["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap().to_string(), b["bbox"]["min"][2].as_f64().unwrap())).collect();
    let lowest = bottoms.iter().map(|(_, z)| *z).fold(f64::INFINITY, f64::min);
    bottoms.into_iter().filter(|(_, z)| z - lowest > 4.0).map(|(name, _)| name).collect()
}

/// The pieces of [`joined_grid`] 40 mm apart with 2 by 2: their names and corners.
const GRID_OF_FOUR: [(&str, i64, i64); 8] = [
    ("Body1", 0, 0),
    ("Body1 (2)", 0, 30),
    ("Body1 (3)", 40, 0),
    ("Body1 (4)", 40, 30),
    ("Body1 (5)", 200, 0),
    ("Body1 (6)", 200, 30),
    ("Body1 (7)", 240, 0),
    ("Body1 (8)", 240, 30),
];

/// Lay out Grid again and again: no cube of the first four and their copies ever moves, so each keeps
/// its name, and every new one has another. The 1 mm chamfer on `Body1 (7)` takes
/// 1 x 1 / 2 x 10 = 5 mm³ off it and stays there.
#[track_caller]
fn grid_keeps_its_names(s: &mut Session) {
    for (count1, count2) in [(2, 3), (3, 2), (3, 3), (2, 2), (4, 2), (2, 2)] {
        lay_out_grid(s, count1, count2);
        let now = corners(s);
        let when = format!("{count1} by {count2}: {now:?}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
        assert_eq!(now.len() as u32, 2 * count1 * count2, "{when}");
        for (name, x, y) in GRID_OF_FOUR {
            let volume = if name == "Body1 (7)" { 995 } else { 1000 };
            assert_eq!(now.get(name), Some(&(x, y, volume)), "{name}, {when}");
        }
    }
}

/// #43608: the copies of a pattern's copies are pieces of their own, several to each copy of Row.
#[test]
fn pieces_of_a_joined_pattern_of_a_pattern_keep_their_names_when_a_count_changes() {
    let mut s = joined_grid(40);
    let first: Vec<_> = GRID_OF_FOUR.iter().map(|(name, x, y)| (name.to_string(), (*x, *y, 1000))).collect();
    assert_eq!(corners(&mut s).into_iter().collect::<Vec<_>>(), first);
    run(&mut s, "solid.chamfer", json!({"edges": [[245, 0, 10]], "distance": 1, "name": "Chamfer"}));
    grid_keeps_its_names(&mut s);

    // Saved with a third row and opened again, the names are the same and hold through the next change.
    lay_out_grid(&mut s, 2, 3);
    let saved = corners(&mut s);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("grid.sc");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(corners(&mut s), saved);
    grid_keeps_its_names(&mut s);

    // With one row the copy at (240, 30) is gone. A step on it says so and goes to no other piece.
    let mut s = joined_grid(40);
    run(&mut s, "solid.move", json!({"bodies": ["Body1 (8)"], "translate": [0, 0, 5], "name": "Lift"}));
    lay_out_grid(&mut s, 2, 1);
    let error = s.model.results.last().unwrap().error.as_deref().unwrap().to_string();
    assert!(error.contains("unknown body `Body1 (8)`: none of the pieces of Row has this name now"), "{error}");
    let left = [("Body1", 0), ("Body1 (3)", 40), ("Body1 (5)", 200), ("Body1 (7)", 240)];
    assert_eq!(corners(&mut s).into_iter().collect::<Vec<_>>(), left.map(|(name, x)| (name.to_string(), (x, 0, 1000))));
}

/// `joined-grid-0.70.0.sc` is the same design with the chamfer, saved by SolidCraft 0.70.0, which
/// stored no places for the copies. It opens as it was saved, unchanged, and keeps its names from
/// the first edit on.
#[test]
fn pieces_of_a_joined_pattern_of_a_pattern_saved_by_0_70_0_keep_their_names() {
    let mut s = opened("joined-grid-0.70.0.sc");
    assert!(!s.is_dirty());
    let saved = GRID_OF_FOUR.map(|(name, x, y)| (name.to_string(), (x, y, if name == "Body1 (7)" { 995 } else { 1000 })));
    assert_eq!(corners(&mut s).into_iter().collect::<Vec<_>>(), saved);
    grid_keeps_its_names(&mut s);
}

/// 10 mm apart the two cubes of each row are one piece of 20 x 10 x 10 = 2000 mm³. A third row adds
/// two pieces, and the others keep their names.
#[test]
fn touching_pieces_of_a_joined_pattern_of_a_pattern_keep_their_names_when_a_count_changes() {
    let mut s = joined_grid(10);
    let two_rows = [("Body1", 0, 0), ("Body1 (2)", 0, 30), ("Body1 (3)", 200, 0), ("Body1 (4)", 200, 30)].map(|(n, x, y)| (n.to_string(), (x, y)));
    let places = |s: &mut Session| corners(s).into_iter().map(|(name, (x, y, _))| (name, (x, y))).collect::<Vec<_>>();
    assert_eq!(places(&mut s), two_rows);
    run(&mut s, "solid.move", json!({"bodies": ["Body1 (4)"], "translate": [0, 0, 5], "name": "Lift"}));
    for rows in [3, 2, 4, 2] {
        lay_out_grid(&mut s, 2, rows);
        let now = corners(&mut s);
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{rows} rows: {:?}", s.model.results);
        assert_eq!(now.len() as u32, 2 * rows, "{now:?}");
        assert!(now.values().all(|(_, _, volume)| *volume == 2000), "{now:?}");
        for (name, (x, y)) in &two_rows {
            assert_eq!(now.get(name), Some(&(*x, *y, 2000)), "{name}, {rows} rows: {now:?}");
        }
    }
    // The Move is still on the piece at (200, 30).
    assert_eq!(raised(&mut s), ["Body1 (4)"]);
}

/// Post is a ring turned all the way round, so only the lines of its profile name its faces, and each
/// of them is new once the profile is drawn anew. The copies are the same, so the names stay, and so
/// does the Move on the piece at 240 - 5 = 235 mm. The ring is π x (5² - 2²) x 10 = 659.7 mm³, and
/// π x (6² - 2²) x 10 = 1005.3 mm³ once it is 6 mm in radius.
#[test]
fn pieces_of_a_joined_pattern_of_a_pattern_keep_their_names_when_the_profile_is_drawn_anew() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 0], "p1": [5, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": "y", "name": "Post"}));
    add_grid_and_row(&mut s, 40);
    run(&mut s, "solid.move", json!({"bodies": ["Body1 (7)"], "translate": [0, 0, 5], "name": "Lift"}));
    let rings = |radius: i64, volume: i64| GRID_OF_FOUR.map(|(name, x, y)| (name.to_string(), (x - radius, y - radius, volume)));
    assert_eq!(corners(&mut s).into_iter().collect::<Vec<_>>(), rings(5, 660));

    run(&mut s, "sketch.edit", json!({"sketch": "Profile"}));
    run(&mut s, "sketch.delete", json!({"entities": ["l1", "l2", "l3", "l4"]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2, 0], "p1": [6, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(corners(&mut s).into_iter().collect::<Vec<_>>(), rings(6, 1005));
    assert_eq!(raised(&mut s), ["Body1 (7)"]);
}

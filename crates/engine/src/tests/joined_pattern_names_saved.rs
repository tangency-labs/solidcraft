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

/// The copies are moved together until they touch, and the piece `Plate (2)` is renamed to End.
/// Apart again, the name is on the first copy made and stays there with the skip off and on: it is
/// stored in that copy's place, not in the skipped one's. The other copies have the names they had,
/// also after another body is renamed while they touch. With copy 2 skipped the piece is copies 3
/// to 5 and is raised by 1, and the step stays with the name. With copy 3 skipped it is copies 4 and
/// 5, as copy 2 touches the plate itself, and the name goes to copy 2, as in 0.69.0.
#[test]
fn a_piece_renamed_while_the_copies_touch_keeps_its_name_when_they_are_apart() {
    let row = |skip: Value, spacing: u32| json!({"features": ["PlateBox"], "dir1": [1, 0, 0], "count1": 5, "spacing1": spacing, "join": true, "skip": skip, "name": "Row"});
    // The skipped copy, where the piece renamed lies while the copies touch, and where it lies apart.
    for (skip, touching, apart) in [(2, 80, 200), (3, 120, 100)] {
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
        run(&mut s, "body.rename", json!({"body": "Plate (2)", "name": "End"}));
        // How many copies the piece is, and what each of them holds.
        let (touch, each) = if skip == 2 { (3, 9600) } else { (2, 8000) };
        if skip == 2 {
            run(&mut s, "solid.offset_face", json!({"body": "End", "faces": [[touching + 5, 5, 5]], "distance": 1, "name": "Raise"}));
        }
        run(&mut s, "body.rename", json!({"body": "Other", "name": "Other one"}));
        assert_eq!(copies(&mut s), [("End".to_string(), touching, touch * each)], "copy {skip} skipped, touching");
        again(&mut s, json!([skip]), 100);
        let mut want = before;
        want[0] = ("End".to_string(), apart, each);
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

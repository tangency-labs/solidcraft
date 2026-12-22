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

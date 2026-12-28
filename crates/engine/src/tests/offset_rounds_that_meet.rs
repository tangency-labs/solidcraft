//! Offset Face on a step or a plate whose rounds at the two ends of one wall run into each other
//! (#42399).

use super::*;
use std::f64::consts::PI;

fn names(s: &mut Session) -> Vec<String> {
    let faces = run(s, "model.faces", json!({"body": "P"}));
    let mut names: Vec<String> = faces["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_owned()).collect();
    names.sort();
    names
}

/// #42399: a step lowered until the round on its top edge runs into the one at its foot. The foot's
/// rolls on over the top one, as Fillet makes it on the step drawn at that height, and only the wall
/// between them goes: no face comes or changes its name. It stayed where it was, and the top one came
/// down on it with a ledge, 131653.884. By hand: with `m = 9 + 12` the foot's centre lies
/// `sqrt(m^2 - (15 - m)^2) - 12` in front of the wall, and the two rounds take 18.8994235162 mm² off
/// the step's section of 80 x 20 + 40 x 15.
#[test]
fn a_step_lowered_onto_its_foot_round_is_the_step_drawn_that_high() {
    let step = |high: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 80, "height": 20, "body_name": "P"}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [0, 40, 0], "length": 60, "width": 40, "height": 20.0 + high, "operation": "join", "targets": ["P"]}),
        );
        run(&mut s, "solid.fillet", json!({"body": "P", "radius": 12, "edges": [[30, 40, 20.0 + high]]}));
        run(&mut s, "solid.fillet", json!({"body": "P", "radius": 9, "edges": [[30, 40, 20]]}));
        s
    };
    let want = 60.0 * (80.0 * 20.0 + 40.0 * 15.0 - 18.899_423_516_207_6);
    let drawn = volume(&mut step(15.0));
    assert!(rel(drawn, want) < 1e-9, "drawn: {drawn}, want {want}");
    let mut s = step(40.0);
    let before = names(&mut s);
    run(&mut s, "solid.offset_face", json!({"body": "P", "faces": [[30, 79, 60]], "distance": -25}));
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-9, "moved: {got}, want {want}");
    let after = names(&mut s);
    assert!(after.iter().all(|n| before.contains(n)), "{after:?}, before {before:?}");
    assert_eq!(after.len() + 1, before.len(), "{after:?}, before {before:?}");
}

/// #42399: two designs 0.75.0 saved wrong open as saved. The rebuild says what changed, and Undo
/// shows it: the step above, right, and a plate 120 x 120 x 30 with rounds of 7 and 11 on the edges of
/// one side, made 16 thick. Its side is too low for both, so the move is refused now and the plate is
/// as it was before it; the message says how to get there.
#[test]
fn steps_and_plates_saved_with_rounds_past_each_other_say_what_changed() {
    let step = 60.0 * (80.0 * 20.0 + 40.0 * 15.0 - 18.899_423_516_207_6);
    let plate = 120.0 * (120.0 * 30.0 - (1.0 - PI / 4.0) * (7.0 * 7.0 + 11.0 * 11.0));
    for (file, saved, says, rebuilt) in [
        ("offset-face-rounds-meet-0.75.0.sc", 131_653.883_971, "came out differently", step),
        ("offset-face-rounds-past-each-other-0.75.0.sc", 225_534.328_986, "can't be rebuilt in this version", plate),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        assert!((volume(&mut s) - saved).abs() < 1e-5, "{file}: {}", volume(&mut s));
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains(says) && said.contains("Undo"), "{file}: {said}");
        assert_eq!(said.contains("then make smaller rounds that fit the wall together"), says.starts_with("can't"), "{file}: {said}");
        assert!((volume(&mut s) - saved).abs() < 1e-5, "{file}, kept as saved: {}", volume(&mut s));
        run(&mut s, "edit.undo", json!({}));
        assert!(rel(volume(&mut s), rebuilt) < 1e-9, "{file}: {} for {rebuilt}", volume(&mut s));
    }
}

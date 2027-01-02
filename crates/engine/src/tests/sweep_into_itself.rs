use super::*;
use solidcraft_derive::json;

/// The design of `sweep-leaning-into-itself-0.67.1.sc` (#33632): a disc of radius 1 on a plane
/// leaning 60° from square to the path, swept along a path in XY that comes back past its start
/// (up 10, over a half turn of radius 5, down 6.1, a quarter turn of radius 5, back 15 at
/// y = -1.1). The disc's rim at the start passes through the tube coming back: no solid.
fn leaning_disc(s: &mut Session) -> Value {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [0, 10]]}));
    run(s, "sketch.arc.center_point", json!({"center": [5, 10], "start": [0, 10], "end": [10, 10], "clockwise": true}));
    run(s, "sketch.line", json!({"points": [[10, 10], [10, 3.9]]}));
    run(s, "sketch.arc.center_point", json!({"center": [5, 3.9], "start": [10, 3.9], "end": [5, -1.1], "clockwise": true}));
    run(s, "sketch.line", json!({"points": [[5, -1.1], [-10, -1.1]]}));
    run(s, "sketch.finish", json!({}));
    let lean = json!({"origin": [0, 0, 0], "x_dir": [0, 0, 1], "y_dir": [0.5, -0.866_025_403_784_438_6, 0]});
    run(s, "sketch.create", json!({"plane": lean, "name": "Disc"}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 1}));
    run(s, "sketch.finish", json!({}));
    json!({"sketch": "Disc", "path_sketch": "Path", "path": ["l1", "a1", "l2", "a2", "l3"], "body_name": "Tube", "name": "Lean"})
}

/// The feature `name`'s error, if it failed.
fn error_of(s: &Session, name: &str) -> Option<String> {
    let id = s.doc.find_feature(name)?.id;
    s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone())
}

/// Swept now, the leaning disc's sweep is refused: its walls cross where the path comes back.
#[test]
fn a_disc_swept_leaning_into_its_own_return_is_refused() {
    let mut s = Session::default();
    let sweep = leaning_disc(&mut s);
    let e = s.execute("solid.sweep", &sweep).expect_err("the self-crossing sweep is refused").to_string();
    assert!(e.contains("runs into itself"), "{e}");
}

/// `sweep-leaning-into-itself-0.67.1.sc` was saved by SolidCraft 0.67.1 from the design above,
/// when the sweep built the self-crossing tube: its volume the disc's area square to the path
/// (π · 1² · cos 60°) times the path's length (10 + 5π + 6.1 + 2.5π + 15), as though nothing
/// crossed. Opened now, the saved model is shown as it was, the rebuild beside the window says
/// the tube came out differently and is no longer built, keeps it as saved (`Tube Saved Model`)
/// with the sweep's refusal reported on its feature, and Undo shows the rebuild: the sweep
/// refused, no tube.
#[test]
fn a_sweep_into_itself_saved_by_0_67_1_is_kept_and_its_refusal_said_when_opened() {
    let pi = std::f64::consts::PI;
    let saved_volume = pi * 0.5 * (31.1 + 7.5 * pi);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sweep-leaning-into-itself-0.67.1.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    assert!(s.rechecking());
    assert_eq!(error_of(&s, "Lean"), None, "0.67.1 built it");
    assert!(rel(volume(&mut s), saved_volume) < 1e-6, "shown as 0.67.1 saved it: {}", volume(&mut s));
    let refused = |s: &Session| error_of(s, "Lean").is_some_and(|e| e.contains("runs into itself"));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Tube came out differently") && said.contains("no longer built"), "{said}");
    assert!(s.doc.find_feature("Tube Saved Model").is_some(), "{said}");
    assert!(refused(&s), "the rebuild's refusal is reported: {:?}", error_of(&s, "Lean"));
    assert!(rel(volume(&mut s), saved_volume) < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(refused(&s), "{:?}", error_of(&s, "Lean"));
    assert_eq!(run(&mut s, "inspect.measure", json!({}))["body_count"], json!(0), "the rebuild makes no tube");
}

/// #32362: `sweep-touching-round-centre-0.69.0.sc`, saved with its model by the unmodified 0.69.0
/// CLI (`run --in groove.sc --allow-errors --save`): a 100 x 100 x 20 block with one upright edge
/// rounded 2, and a 2 x 2 square swept as a cut along the top edges round it, reaching exactly to
/// the round's axis. 0.69.0 refused that sweep ("a profile curve runs along the path") and saved
/// the block uncut, `200000 - 20 (4 - π)`. This version makes the cut: less two straight 98 mm
/// prisms of 2² and a quarter cylinder of radius 2 and height 2, `199136 + 18 π`. Opened, the block is
/// shown as saved, then cut, the note naming the sweep, and Undo shows it as saved.
#[test]
fn a_sweep_touching_a_round_saved_by_0_69_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sweep-touching-round-centre-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let old = 200_000.0 - 20.0 * (4.0 - std::f64::consts::PI);
    let want = 199_136.0 + 18.0 * std::f64::consts::PI;
    assert_eq!(opened.model.recomputed, 0, "shown as saved at once");
    assert!((volume(&mut opened) - old).abs() < 1e-5, "the uncut block");
    assert!(error_of(&opened, "Groove").is_some_and(|e| e.contains("a profile curve runs along the path")), "{:?}", error_of(&opened, "Groove"));
    let said = opened.settle_recheck(true).join(" ");
    assert_eq!(error_of(&opened, "Groove"), None, "the rebuilt sweep succeeds");
    crate::tests::rebuilt_then_undone(&mut opened, &said, "Base");
    assert!((volume(&mut opened) - old).abs() < 1e-5, "Undo: as saved");
    run(&mut opened, "edit.redo", json!({}));
    assert!((volume(&mut opened) - want).abs() < 1e-5, "Redo shows the rebuilt cut");
}

/// `sweep-self-crossing-profile-0.69.0.sc` was saved by the released SolidCraft 0.69.0: a cubic
/// with control points (0,0), (12,12), (-4,12), (8,0), closed by the line y = 0 and swept 30 along
/// a straight path. The wall takes the whole cubic, which crosses itself at t = (1 ± √(3/7)) / 2,
/// and 0.69.0 built it.
///
/// Both volumes come from x(t) = 4(14t³ - 21t² + 9t), y(t) = 36t(1 - t). The signed area
/// ∫ y x' dt over 0..1 is 16 · 0.9, so 0.69.0 gave 16 · 0.9 · 30 = 432. The loop above the
/// crossing turns the other way and has area 16 · a · 27/35 with a = √(3/28), so the region
/// below the crossing, the one picked, is 16 · (0.9 + a · 27/35), and 30 deep it holds 553.204.
///
/// Opened now, the saved model is shown as it was, then the rebuild sweeps the region below the
/// crossing and says that the body came out differently. It is kept as saved; Undo shows the rebuilt one.
#[test]
fn a_self_crossing_profile_sweep_saved_by_0_69_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sweep-self-crossing-profile-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    assert!(s.rechecking());
    assert_eq!(error_of(&s, "Swept"), None, "0.69.0 built it");
    assert!(rel(volume(&mut s), 432.0) < 1e-6, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Loop came out differently"), "{said}");
    assert!(s.doc.find_feature("Loop Saved Model").is_some(), "{said}");
    assert_eq!(error_of(&s, "Swept"), None, "the rebuilt sweep succeeds");
    assert!(rel(volume(&mut s), 432.0) < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(error_of(&s, "Swept"), None, "the rebuilt sweep succeeds");
    let want = 480.0 * (0.9 + (3.0_f64 / 28.0).sqrt() * 27.0 / 35.0);
    assert!(rel(volume(&mut s), want) < 1e-6, "Undo shows the region below the crossing: {}", volume(&mut s));
    assert_eq!(run(&mut s, "inspect.measure", json!({}))["body_count"], json!(1), "one body");
}

/// `sweep-legs-touching-rounds-0.70.0.sc` was saved by SolidCraft 0.70.0: a bar 18 wide and 10
/// high swept along a leg of 20, a half turn of radius 10 and a second leg of 20, so that the two
/// legs touch along y < 0, and two rounds of radius `r` = 1 on the outside rims, the first picked at
/// the bottom of the first leg, the second at the top of the second. 0.70.0 made the bottom and
/// the top in pieces, one to a leg, and named the picked edges after them; each is one face now,
/// and the rounds must find their edges again, at the saved size and at another (#6065).
///
/// By hand (Pappus): the bar is 180 · (40 + 9π), its middle 9 from the turn's centre. A round of
/// radius r takes the corner (1 - π/4) r² along both legs, and round the turn at 18 - c from the
/// centre, c = r (10 - 3π) / (12 - 3π) being how far the corner's centroid lies from the edge.
#[test]
fn rounds_on_a_sweep_with_touching_legs_saved_by_0_70_0_find_their_edges_again() {
    use std::f64::consts::PI;
    let want = |r: f64| {
        let corner = (1.0 - PI / 4.0) * r * r;
        let c = r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI);
        180.0 * (40.0 + 9.0 * PI) - 2.0 * corner * (40.0 + PI * (18.0 - c))
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sweep-legs-touching-rounds-0.70.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    let errors = |s: &Session| s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>();
    assert_eq!(errors(&s), Vec::<String>::new(), "{said}");
    assert!(rel(volume(&mut s), want(1.0)) < 1e-6, "opened ({said}): {} vs {}", volume(&mut s), want(1.0));
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "2 mm"}));
    assert_eq!(errors(&s), Vec::<String>::new(), "at radius 2");
    assert!(rel(volume(&mut s), want(2.0)) < 1e-6, "at radius 2: {} vs {}", volume(&mut s), want(2.0));
}

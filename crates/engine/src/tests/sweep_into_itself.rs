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

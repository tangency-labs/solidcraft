use super::*;

/// The volume of the block the cut leaves: 13.4 x 2 x 3.
const BLOCK: f64 = 80.4;

/// Each body's name, volume and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    let got: Vec<(&str, f64, u64)> =
        bodies.iter().map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap())).collect();
    let same = got.len() == want.len() && got.iter().zip(want).all(|(g, w)| g.0 == w.0 && g.2 == w.2 && (g.1 - w.1).abs() < 1e-7);
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// The design of `coincident-pair-crumb-cut-0.69.0.sc` with `top` = [-3e-5, 2e-6, -6e-6] and a cut:
/// a block of 14.4 x 2 x 3 along x (`A`), y in [0, 2], z in [-3, 0], combined by `operation` over its
/// first millimetre with a prism whose top is two planes beside the block's, through z = `top` at
/// y = 2.5, 1.4 and -0.6.
fn beside_the_top(s: &mut Session, operation: &str, top: [f64; 3]) -> std::result::Result<Value, String> {
    run(s, "sketch.create", json!({"plane": "YZ", "offset": 0, "name": "Sa"}));
    run(s, "sketch.line", json!({"points": [[0, -3], [2, -3], [2, 0], [0, 0], [0, -3]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Sa", "distance": 14.4, "operation": "new", "body_name": "A"}));
    run(s, "sketch.create", json!({"plane": "YZ", "offset": -13.6, "name": "Sb"}));
    run(s, "sketch.line", json!({"points": [[-0.6, -3.5], [2.5, -3.5], [2.5, top[0]], [1.4, top[1]], [-0.6, top[2]], [-0.6, -3.5]]}));
    run(s, "sketch.finish", json!({}));
    s.execute("solid.extrude", &json!({"sketch": "Sb", "distance": 14.6, "operation": operation, "targets": ["A"]})).map_err(|e| e.to_string())
}

/// #35697: the cut is the block, one solid of 80.4 mm³, without the crumb of 4e-6 mm³ that 0.69.0
/// left beside it. (Exactly, the cut also leaves two wedges of 5.7e-6 mm³ together, both thinner
/// than the tolerance.)
#[test]
fn a_cut_that_would_leave_a_crumb_is_one_solid() {
    let mut s = Session::default();
    beside_the_top(&mut s, "cut", [-3e-5, 2e-6, -6e-6]).unwrap();
    holds(&mut s, "built", &[("A", BLOCK, 6)]);
    assert!(s.model.state().body("A").unwrap().body.is_manifold_solid().unwrap_or(false), "one closed solid");
}

/// `coincident-pair-crumb-cut-0.69.0.sc`, that cut saved by the 0.69.0 release CLI with its crumb
/// as a second body, `A (1)`: a two-faced lens over y from 1.4 to 2, between the block's top and
/// the tool's plane, of 0.6 x (1.5454...e-5 - 2e-6) / 2 mm³. Opened, both bodies are shown as saved;
/// the rebuild says that `A (1)` is no longer built, nothing of the block, and keeps the saved
/// body; Undo shows the block alone, and no feature fails.
#[test]
fn a_cut_with_a_crumb_saved_by_0_69_0_opens_and_loses_only_the_crumb() {
    let edge = 2e-6 - 0.6 * 3.2e-5 / 1.1;
    let crumb = 0.6 * (-edge - 2e-6) / 2.0;
    let saved = [("A", BLOCK, 6), ("A (1)", crumb, 2)];
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/coincident-pair-crumb-cut-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({ "path": path }));
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("A (1) came out differently") && said[0].contains("it is no longer built"), "{said:?}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &saved[..1]);
}

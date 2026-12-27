use cad_geom::det::DetMath;

use super::*;

/// The design of `shelled-hole-wall-0.69.0.sc`, built here from the points it was picked at: a
/// block of 40 x 40 x 20 with a blind hole and a through hole that cut into each other, one
/// corner rounded, shelled 0.5 with the bottom open. The shell's inner wall round the blind
/// hole is in two pieces: one is moved by 0.1, the other by `second`, and its lower edge is
/// chamfered 0.1.
fn picked(second: f64) -> Session {
    let mut s = Session::default();
    // a point of the wall round the blind hole, `turn` round it, on a radius of `r`
    let wall = |turn: f64, r: f64, z: f64| [11.73 + r * turn.det_cos(), 21.09 + r * turn.det_sin(), z];
    let (beside, away) = ((-0.4304_f64).det_atan2(3.8866), PI / 2.0);
    for (command, params) in [
        ("solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 40, "height": 20, "body_name": "A"})),
        ("solid.cylinder", json!({"base": [11.73, 21.09, 0.05], "axis": [0, 0, 1], "height": 11.31, "radius": 3.41, "body_name": "T0"})),
        ("solid.combine", json!({"target": "A", "tools": ["T0"], "operation": "cut"})),
        ("solid.cylinder", json!({"base": [20.88, 16.47, -1], "axis": [0, 0, 1], "height": 30, "radius": 5.91, "body_name": "T1"})),
        ("solid.combine", json!({"target": "A", "tools": ["T1"], "operation": "cut"})),
        ("solid.fillet", json!({"body": "A", "edges": [[0, 0, 10]], "radius": 1})),
        ("solid.shell", json!({"body": "A", "faces": [[3, 3, 0]], "thickness": 0.5})),
        ("solid.offset_face", json!({"body": "A", "faces": [wall(away, 3.91, 1.0)], "distance": 0.1})),
        ("solid.offset_face", json!({"body": "A", "faces": [wall(beside, 4.01, 0.38)], "distance": second})),
        ("solid.chamfer", json!({"body": "A", "edges": [wall(beside, 4.01 + second, 0.0)], "distance": 0.1})),
    ] {
        run(&mut s, command, params);
    }
    s
}

/// #30903: 0.69.0 named one piece of the shell's inner wall after the block's top, whose label it
/// had taken by mistake, and the other piece as if it were the whole wall. Both are named as the
/// pieces of one wall now. A design that 0.69.0 saved with picks of both pieces, and of an edge
/// between two such names, still finds them: it rebuilds as saved, and follows an edit as the
/// same picks made now do.
#[test]
fn picks_of_a_shelled_wall_saved_by_0_69_0_under_other_names_are_found() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shelled-hole-wall-0.69.0.sc");
    let saved = 2_857.025_859_710_496;
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-7, "shown as saved");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "the same body: {said:?}");
    assert!(rel(volume(&mut s), saved) < 1e-7, "rebuilt");
    assert!(rel(volume(&mut picked(0.05)), saved) < 1e-7, "picked now");
    run(&mut s, "parameters.change", json!({"name": "d11", "expression": "0.08 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (edited, now) = (volume(&mut s), volume(&mut picked(0.08)));
    assert!(rel(edited, now) < 1e-7 && edited > saved + 1.0, "{edited} against {now}");
}

/// `file`, a design one of our releases saved, opened and rebuilt: every step is still there and
/// the part has the volume `saved` that release gave it.
fn reopened(file: &str, saved: f64) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session::default();
    let said = run(&mut s, "doc.open", json!({"path": path}))["warnings"].to_string();
    assert!(!said.contains("can't be rebuilt"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(s.doc.features.iter().all(|f| !f.name.contains("Saved Model")), "no step keeps the saved body");
    let now = volume(&mut s);
    assert!(rel(now, saved) < 1e-7, "{now} against {saved}");
    s
}

/// #30903: 0.72.0 named the rim round a shell's opening, on the block's bottom, after the block's
/// side `F1:-x`. An edge between that rim and the wall of a pocket, rounded 0.1, is found under
/// that name. Then the 40 x 40 block, its wall 1 thick, is made 0.5 higher. What it gains is 0.5 of
/// its ring, 40^2 - (1 - pi / 4) - 38^2 (one upright corner is rounded 1), and of the tube round
/// the through hole, pi (5.28^2 - 4.28^2).
#[test]
fn a_shells_rim_saved_by_0_72_0_under_a_sides_name_is_found() {
    let saved = 5_401.389_870_369_801;
    let mut s = reopened("shelled-rim-0.72.0.sc", saved);
    run(&mut s, "parameters.change", json!({"name": "d3", "expression": "20.5 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let ring = 1600.0 - (1.0 - PI / 4.0) - 38.0 * 38.0;
    let tube = PI * (5.28 * 5.28 - 4.28 * 4.28);
    let grown = volume(&mut s) - saved;
    assert!((grown - 0.5 * (ring + tube)).abs() < 1e-3, "{grown}");
}

/// #30903: one Offset Faces on both pieces of a shell's inner wall. 0.72.0 saved the one under the
/// whole wall's name and the other under another wall's. Both are found, and both follow the
/// distance: at -0.05, 0.72.0 gives the same part, picked anew, 2822.4444795874733 mm^3.
#[test]
fn both_pieces_of_a_shelled_wall_saved_by_0_72_0_in_one_offset_are_found() {
    let mut s = reopened("shelled-wall-both-pieces-0.72.0.sc", 2_804.705_853_799_932_4);
    run(&mut s, "parameters.change", json!({"name": "d10", "expression": "-0.05 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let now = volume(&mut s);
    assert!(rel(now, 2_822.444_479_587_473_3) < 1e-7, "{now}");
}

/// An Offset Faces on the inner wall of a hole, saved by 0.71.0. With that hole suppressed its wall
/// is gone, and the step says so: it doesn't move the wall of the hole beside it.
#[test]
fn a_shelled_wall_whose_hole_is_suppressed_is_not_another_holes_wall() {
    let mut s = reopened("shelled-hole-gone-0.71.0.sc", 4_464.983_575_340_843);
    run(&mut s, "timeline.suppress", json!({"features": ["C1"], "suppressed": true}));
    run(&mut s, "timeline.compute_all", json!({}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| e.to_string())).collect();
    assert!(matches!(errors.as_slice(), [one] if one.contains("no longer exists as it was picked; reselect it")), "{errors:?}");
}

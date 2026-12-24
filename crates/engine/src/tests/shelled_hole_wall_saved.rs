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

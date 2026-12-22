use super::*;

/// The design of `delete-ball-corner-rounds-0.69.0.sc`: the 20 mm cube `[0, 20]^3` (Cube), its
/// three edges at the corner `(20, 20, 20)` rounded 2 (Corner), which joins the three rounds there
/// with a three-sided ball patch, and Delete Face of the three rounds and the ball (Unround).
fn cube_corner_rounds_deleted(s: &mut Session) {
    let (a, b) = (18.0 + 2.0 / 2f64.sqrt(), 18.0 + 2.0 / 3f64.sqrt());
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "name": "Cube"}));
    run(s, "solid.fillet", json!({"edges": [[20, 20, 10], [20, 10, 20], [10, 20, 20]], "radius": 2, "name": "Corner"}));
    run(s, "face.delete", json!({"faces": [[a, a, 10], [a, 10, a], [10, a, a], [b, b, b]], "name": "Unround"}));
}

/// The body's volume and face count.
fn cube(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let body = &m["bodies"][0];
    assert_eq!(m["body_count"], 1, "{m}");
    (body["volume_mm3"].as_f64().unwrap(), body["faces"].as_u64().unwrap())
}

/// #33449: SolidCraft 0.69.0 saved `delete-ball-corner-rounds-0.69.0.sc` from the design above.
/// As #33449 describes, 0.69.0's chain removal refused the corner (its ball patch is not a
/// four-sided strip), and Delete Face fell back to healing by extending the neighbours, which met
/// at the sharp corner: the cube, 8000 and 6 faces (its CLI measured both when saving the
/// fixture). This build's chain removal takes the ball corner itself (the offset family's
/// pending result version, `offset-round-removal-ball-corners.txt`), so the saved Delete Face
/// is rebuilt once on open.
/// Both paths give the sharp cube `20^3 = 8000` with its 6 faces, so the open says nothing,
/// leaves nothing unsaved, and the design built fresh here is the same cube.
#[test]
fn deleting_ball_corner_rounds_saved_by_0_69_0_reopens_as_the_sharp_cube() {
    let near = |(v, faces): (f64, u64), what: &str| assert!(rel(v, 8000.0) < 1e-9 && faces == 6, "{what}: {v} with {faces} faces");
    let mut fresh = Session::default();
    cube_corner_rounds_deleted(&mut fresh);
    near(cube(&mut fresh), "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-ball-corner-rounds-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(cube(&mut opened), "shown as 0.69.0 saved it");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same cube: {said:?}");
    near(cube(&mut opened), "rebuilt");
}

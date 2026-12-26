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

/// The design of `delete-rim-over-a-sharp-upright-0.73.0.sc`: the 60 x 40 x 25 block (Block), its
/// upright edge at (0, 0) rounded 4 (Upright), its top edges rounded 2 all the way round (Rim), and
/// Delete Face of the rim's five rounds (Unround): the four straight ones and the one round the
/// rounded corner. Each is picked at the middle of its arc, `sqrt(2)` in from both of its rails.
fn block_rim_deleted(s: &mut Session) {
    let h = 2f64.sqrt();
    let (low, z) = (2.0 - h, 23.0 + h);
    let corner = 4.0 - (2.0 + h) / h;
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 25, "name": "Block"}));
    run(s, "solid.fillet", json!({"edges": [[0, 0, 12.5]], "radius": 4, "name": "Upright"}));
    run(s, "solid.fillet", json!({"edges": [[30, 0, 25], [30, 40, 25], [0, 20, 25], [60, 20, 25], [1.6, 0.8, 25]], "radius": 2, "name": "Rim"}));
    let picks = json!([[30, low, z], [30, 40.0 - low, z], [low, 20, z], [60.0 - low, 20, z], [corner, corner, z]]);
    run(s, "face.delete", json!({"faces": picks, "name": "Unround"}));
}

/// #41139: SolidCraft 0.73.0 saved `delete-rim-over-a-sharp-upright-0.73.0.sc` from the design
/// above. Over the three sharp upright edges the rim's rounds meet at mitres, edges where they are
/// not tangent. 0.73.0's chain removal refused a chain with such a join, and Delete Face fell back
/// to healing by extending the neighbours: the block with its one upright round,
/// `60000 - (1 - pi/4) 4^2 25`, and 7 faces (its CLI measured both when saving the fixture). This
/// build's chain removal takes the mitres itself (the offset family's pending result version,
/// `offset-round-chain-across-a-mitre.txt`), so the saved Delete Face is rebuilt once on open.
/// Both paths give that block, so the open says nothing, leaves nothing unsaved, and the design
/// built fresh here is the same block.
#[test]
fn deleting_a_rim_mitred_over_sharp_uprights_saved_by_0_73_0_reopens_as_the_same_block() {
    let block = 60_000.0 - (1.0 - std::f64::consts::PI / 4.0) * 16.0 * 25.0;
    let near = |(v, faces): (f64, u64), what: &str| assert!(rel(v, block) < 1e-9 && faces == 7, "{what}: {v} with {faces} faces");
    let mut fresh = Session::default();
    block_rim_deleted(&mut fresh);
    near(cube(&mut fresh), "built here");
    // The chain removal leaves the upright round the cylinder it was. The heal by extending the
    // neighbours gave that face as a cone, so this tells which of the two built the block.
    let m = run(&mut fresh, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["face_types"], json!({"cylinder": 1, "plane": 6}), "{m}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-rim-over-a-sharp-upright-0.73.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(cube(&mut opened), "shown as 0.73.0 saved it");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same block: {said:?}");
    near(cube(&mut opened), "rebuilt");
}

/// Box (0, 0, -10) to (20, 20, 0), the triangle (0, 0), (12, 8), (0, 18) extruded 5 on it (Rib),
/// the rib's foot edges through (6, 13, 0) and then (6, 4, 0) rounded 1, and Delete Face of the
/// first round.
fn rib_round_beside_a_round_deleted(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 10, "operation": "new", "direction": "negative", "body_name": "M"}));
    run(s, "sketch.create", json!({"plane": "XY"}));
    run(s, "sketch.line", json!({"points": [[0, 0], [12, 8], [0, 18], [0, 0]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 5, "operation": "join"}));
    run(s, "solid.fillet", json!({"edges": [[6, 13, 0]], "radius": 1}));
    run(s, "solid.fillet", json!({"edges": [[6, 4, 0]], "radius": 1}));
    run(s, "face.delete", json!({"faces": [[6.1875, 13.225, 0.2929]]}));
}

/// The volume left by [`rib_round_beside_a_round_deleted`]: the box 4000, the rib 108 * 5 = 540
/// and the round left along the edge from (0, 0) to (12, 8), now running on to the other wall.
/// At `d` out from its wall its section is `1 - sqrt(1 - (1 - d)^2)` high, of area `1 - pi/4`
/// and first moment about the wall `5/6 - pi/4`. The face `y = 0` cuts it `3d/2` along the edge
/// from (0, 0), and the other wall, `5x + 6y = 108`, at `4 sqrt(13) + 8d/27`: its length at `d`
/// is `4 sqrt(13) - 65d/54`.
#[allow(clippy::disallowed_methods, reason = "a test's expected value")]
fn rib_volume() -> f64 {
    use std::f64::consts::PI;
    4540.0 + 4.0 * 13f64.sqrt() * (1.0 - PI / 4.0) - 65.0 / 54.0 * (5.0 / 6.0 - PI / 4.0)
}

/// Cuts a hole of radius 1/2 down through the rib (5 high) and the box (10 deep) at (3, 10),
/// which removes `15 pi / 4`.
fn drill_the_rib(s: &mut Session) {
    let before = volume(s);
    run(s, "solid.cylinder", json!({"radius": 0.5, "height": 20, "base": [3, 10, -12], "operation": "cut"}));
    let removed = before - volume(s);
    assert!((removed - 15.0 * std::f64::consts::PI / 4.0).abs() < 1e-3, "removed {removed}");
}

/// #37613: the new edge between the other wall and the round left must run from the wall's
/// corner down to the floor, past the wall face's old extent.
#[test]
fn deleting_one_of_two_rounds_that_meet_leaves_a_body_a_hole_cuts() {
    let mut s = Session::default();
    rib_round_beside_a_round_deleted(&mut s);
    assert!((volume(&mut s) - rib_volume()).abs() < 1e-3, "{} vs {}", volume(&mut s), rib_volume());
    drill_the_rib(&mut s);
}

/// `delete-face-round-beside-a-round-0.70.0.sc`, saved by SolidCraft 0.70.0 from the design
/// above, where that edge stopped 0.001 down from the wall's corner. Opened, the rebuild says
/// the body came out differently and keeps the saved one, and Undo shows the closed one.
#[test]
fn a_round_deleted_beside_a_round_by_0_70_0_rebuilds_closed() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/delete-face-round-beside-a-round-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - rib_volume()).abs() < 1e-3, "{} vs {}", volume(&mut s), rib_volume());
    drill_the_rib(&mut s);
}
